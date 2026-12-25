//! One cancellable worker per active enrollment. A listener is polled in the
//! worker itself, so draining the JoinSet also closes every outstanding request.
use super::*;
use std::{collections::BTreeSet, sync::Arc, time::Duration};
use tokio::{
    sync::{watch, Mutex, MutexGuard},
    task::JoinSet,
    time::{interval_at, sleep, sleep_until, Instant, MissedTickBehavior},
};
use wobble_core::sync::{capture::*, crypto::*, SyncMode};

type Transport = Arc<dyn SyncTransport>;
type Factory<H> = dyn Fn(&H, &SyncedWorksite) -> Result<Option<Transport>> + Send + Sync;
#[derive(Default)]
struct Running {
    unlocked: bool,
    stopped: bool,
    tasks: JoinSet<()>,
    /// The retry of held changes. Apart from `tasks`, which counts the workers.
    retry: JoinSet<()>,
    /// Worksites that held changes when the workers were stopped. Whatever stopped them may
    /// apply those itself, so the app is still to be told.
    unreported: Unreported,
}
type Unreported = Arc<std::sync::Mutex<BTreeSet<String>>>;
pub struct SyncCoordinator<H> {
    host: H,
    factory: Box<Factory<H>>,
    tor: Option<Arc<arti::adapter::SharedTor>>,
    running: Mutex<Running>,
}
#[must_use]
pub struct Quiesced<'a, H: Host> {
    owner: &'a SyncCoordinator<H>,
    state: MutexGuard<'a, Running>,
    resumed: bool,
}
impl<H: Host> SyncCoordinator<H> {
    pub fn new(
        host: H,
        factory: impl Fn(&H, &SyncedWorksite) -> Result<Option<Transport>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            host,
            factory: Box::new(factory),
            tor: None,
            running: Mutex::default(),
        }
    }
    pub fn dropbox(host: H, client_id: String) -> Self {
        Self::new(host, move |host, site| {
            if site.mode != SyncMode::AlwaysAvailableDropbox
                || site.dropbox_shared_folder_id.is_none()
                || client_id.is_empty()
                || !host.with_db(|db| Ok(load_dropbox_account(db.conn())?.is_some()))?
            {
                return Ok(None);
            }
            Ok(Some(Arc::new(DropboxApiTransport::new(
                host.clone(),
                &client_id,
            )?)))
        })
    }
    pub fn with_direct(mut self, root: std::path::PathBuf) -> Self {
        self.tor = Some(Arc::new(arti::adapter::SharedTor::new(root)));
        self
    }
    pub fn tor(&self) -> Option<Arc<arti::adapter::SharedTor>> {
        self.tor.clone()
    }
    pub async fn purge_if_unused(&self) -> Result<()> {
        if let Some(tor) = &self.tor {
            let active = self.host.with_db(|db| {
                Ok(list_synced_worksites(db.conn())?
                    .iter()
                    .any(|s| s.mode == SyncMode::DirectArti)
                    || has_pending_direct_join_attempts(db.conn())?)
            })?;
            if !active {
                tor.purge().await?
            }
        }
        Ok(())
    }
    pub async fn start_after_unlock(&self) -> Result<()> {
        let mut guard = self.quiesce().await;
        guard.state.unlocked = true;
        guard.resume()
    }
    pub async fn quiesce(&self) -> Quiesced<'_, H> {
        let mut state = self.running.lock().await;
        // The workers first, so none starts when the retry it waits for is stopped.
        state.tasks.abort_all();
        state.retry.shutdown().await;
        state.tasks.shutdown().await;
        // Nothing to note while the app is locked: the unlock retry reports what it applies.
        let holding = self.host.with_db(|db| {
            let mut holding = vec![];
            for site in list_synced_worksites(db.conn())? {
                if holds_envelopes(db.conn(), &site.worksite_id)? {
                    holding.push(site.worksite_id);
                }
            }
            Ok(holding)
        });
        lock(&state.unreported).extend(holding.unwrap_or_default());
        if let Some(tor) = &self.tor {
            let _ = tor.drain().await;
        }
        Quiesced {
            owner: self,
            state,
            resumed: false,
        }
    }
    pub async fn worker_count(&self) -> usize {
        self.running.lock().await.tasks.len()
    }
    /// The caller bounds the entire operation, including waiting for the barrier.
    /// Cancellation drops the flush futures and their zeroizing token stores.
    pub async fn shutdown(&self) -> Result<()> {
        let mut guard = self.quiesce().await;
        if guard.state.stopped || !guard.state.unlocked {
            guard.state.stopped = true;
            return Ok(());
        }
        guard.state.stopped = true;
        if let Some(tor) = &self.tor {
            tor.stop().await;
        }
        let mut failure = None;
        for worker in self.workers()? {
            if let Err(e) = worker.flush(true).await {
                failure = Some(e)
            }
        }
        failure.map_or(Ok(()), Err)
    }
    fn workers(&self) -> Result<Vec<Worker<H>>> {
        let mut workers = vec![];
        for site in self.host.with_db(|db| list_synced_worksites(db.conn()))? {
            if let Some(transport) = (self.factory)(&self.host, &site)? {
                workers.push(Worker {
                    host: self.host.clone(),
                    ws: site.worksite_id,
                    transport,
                });
            }
        }
        Ok(workers)
    }
}
impl<H: Host> Quiesced<'_, H> {
    fn spawn_workers(&mut self) -> Result<()> {
        if self.state.unlocked && !self.state.stopped {
            // An update may let this build read what an earlier one had to hold. Apart from
            // the workers, so it happens for a Worksite with none. A task, because it can take
            // seconds and the caller may be an unlock waiting to reply. The workers wait for
            // it: a change they applied would retry everything held in one go.
            let host = self.owner.host.clone();
            let sites = host.with_db(|db| list_synced_worksites(db.conn()))?;
            let (retried, held) = watch::channel(false);
            let unreported = self.state.unreported.clone();
            self.state.retry.spawn(async move {
                for site in sites {
                    retry_held(&host, &site.worksite_id, &unreported).await;
                }
                let _ = retried.send(true);
            });
            if let Some(tor) = &self.owner.tor {
                for site in self
                    .owner
                    .host
                    .with_db(|db| list_synced_worksites(db.conn()))?
                    .into_iter()
                    .filter(|s| s.mode == SyncMode::DirectArti)
                {
                    let worker = arti::ArtiTransport {
                        host: self.owner.host.clone(),
                        ws: site.worksite_id,
                        tor: tor.clone(),
                    };
                    self.state.tasks.spawn(after(held.clone(), worker.run()));
                }
            }
            for worker in self.owner.workers()? {
                self.state.tasks.spawn(after(held.clone(), worker.run()));
            }
        }
        Ok(())
    }
    pub fn stop(&mut self) {
        self.state.stopped = true;
        self.resumed = true;
    }
    pub fn resume(mut self) -> Result<()> {
        self.resumed = true;
        self.spawn_workers()
    }
}
impl<H: Host> Drop for Quiesced<'_, H> {
    fn drop(&mut self) {
        if !self.resumed && tokio::runtime::Handle::try_current().is_ok() {
            let _ = self.spawn_workers();
        }
    }
}

/// How long the database is left free between batches of held changes.
const HELD_PAUSE: Duration = Duration::from_millis(10);

/// Stopping this between batches leaves the rest held for the next unlock or resume.
async fn retry_held<H: Host>(host: &H, ws: &str, unreported: &Unreported) {
    let mut retry = HeldRetry::default();
    // A failure leaves them held for the next apply or unlock.
    while host
        .with_db(|db| retry.step(db, ws, host.held_batch()))
        .unwrap_or(false)
    {
        sleep(HELD_PAUSE).await;
    }
    let stopped_earlier = lock(unreported).remove(ws);
    if retry.applied() || stopped_earlier {
        host.sync_updated(ws);
    }
}

fn lock(unreported: &Unreported) -> std::sync::MutexGuard<'_, BTreeSet<String>> {
    unreported
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

async fn after(mut held: watch::Receiver<bool>, work: impl std::future::Future<Output = ()>) {
    // An error means the retry ended without saying so; sync goes on either way.
    let _ = held.wait_for(|done| *done).await;
    work.await
}

struct Worker<H> {
    host: H,
    ws: String,
    transport: Transport,
}
// Keep signed successors across namespace changes so a returning peer can
// drain each intermediate folder, even when its old pointer was wiped.
#[derive(Default)]
struct CatchUp {
    discover: bool,
    acknowledged: Option<u64>,
    rotations: std::collections::BTreeMap<(u64, [u8; 32]), Vec<u8>>,
    gc_at: Option<Instant>,
}

const DEBOUNCE: Duration = Duration::from_millis(1500);
/// How long each later-ranked device waits before stepping in to clean up.
const GC_TURN: Duration = Duration::from_secs(4);
const MAX_GC_RANK: u32 = 8;

async fn wait_gc(at: Option<Instant>) {
    match at {
        Some(at) => sleep_until(at).await,
        None => std::future::pending().await,
    }
}
fn retry_delay(failures: u32) -> Duration {
    let mut jitter = [0];
    let _ = getrandom::fill(&mut jitter);
    let base = 500u64 << failures.min(7);
    Duration::from_millis((base + base * u64::from(jitter[0]) / 1024).min(60_000))
}

// Only permanent, per-file failures are safe to checkpoint. Storage, transport
// and missing predecessor errors must remain retryable.
fn rejected(e: &Error) -> bool {
    matches!(
        e,
        Error::Core(
            "sync_malformed_envelope"
                | "sync_invalid_signature"
                | "sync_unauthorized_author"
                | "sync_unauthorized_signer"
                | "sync_decrypt_failed"
                | "sync_worksite_mismatch"
                | "sync_zip_bomb"
                | "sync_payload_too_large"
                | "sync_invalid_registry"
                | "sync_recipient_mismatch"
                | "sync_invalid_device_id"
                | "sync_invalid_peer_key"
                | "sync_low_order_point"
                | "sync_expected_snapshot"
                | "sync_unexpected_snapshot"
                | "sync_recipient_revoked_or_missing"
                | "sync_lineage_mismatch"
                | "sync_stale_rotation"
        )
    )
}

impl<H: Host> Worker<H> {
    fn site(&self) -> Result<SyncedWorksite> {
        self.host
            .with_db(|db| list_synced_worksites(db.conn()))?
            .into_iter()
            .find(|s| s.worksite_id == self.ws)
            .ok_or(Error::Inactive)
    }
    async fn run(self) {
        let mut progress = CatchUp {
            discover: true,
            ..Default::default()
        };
        let mut failures = 0u32;
        let mut ticks = interval_at(Instant::now() + DEBOUNCE, DEBOUNCE);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            let Ok(site) = self.site() else { return };
            match self.watch(&site, &mut progress, &mut ticks).await {
                Err(Error::OAuth | Error::MissingAccount) => {
                    let _ = self
                        .host
                        .with_db(|db| wobble_core::sync::api::needs_relink(db, &self.ws));
                    self.host.sync_updated(&self.ws);
                    return;
                }
                Err(Error::Inactive) => return,
                Err(Error::Reset) => {
                    if self.cursor(&site, None).is_ok() {
                        let _ = self.heal(&site).await;
                    }
                    progress.discover = true;
                }
                Err(Error::NotFound | Error::AccessDenied) => {
                    if self.recover(&site, &mut progress).await.is_ok()
                        && self.site().is_ok_and(|s| s.epoch > site.epoch)
                    {
                        failures = 0;
                        continue;
                    }
                }
                Err(_) => {}
                Ok(()) => {
                    failures = 0;
                    continue;
                }
            }
            self.host.retrying(&self.ws, true);
            // Offline, edits go on gathering.
            self.fold();
            sleep(retry_delay(failures)).await;
            failures = failures.saturating_add(1);
        }
    }
    async fn watch(
        &self,
        site: &SyncedWorksite,
        progress: &mut CatchUp,
        ticks: &mut tokio::time::Interval,
    ) -> Result<()> {
        let mut listener = self.transport.subscribe(site).await?;
        {
            let catchup = self.catch_up(site, progress);
            tokio::pin!(catchup);
            // Poll the live listener first. If it fires during catch-up, remember
            // one wakeup and finish applying the current page before listing again.
            tokio::select! {
                biased;
                event=&mut listener=>{
                        event?;
                        catchup.await?;
                        tokio::select! { biased; _=ticks.tick()=>self.flush(false).await?, _=std::future::ready(())=>{} }
                        return Ok(())
                    }
                result=&mut catchup=>{result?;}
            }
        }
        let current = self.site()?;
        if current.epoch != site.epoch
            || current.dropbox_shared_folder_id != site.dropbox_shared_folder_id
        {
            return Ok(());
        }
        loop {
            tokio::select! {
                event=&mut listener=>return event,
                _=ticks.tick()=>self.flush(false).await?,
                _=wait_gc(progress.gc_at)=>{
                    let current = self.site()?;
                    self.try_gc(&current, progress).await?;
                }
            }
        }
    }
    /// Before each pass, so that edits rarely pay for it. A failure leaves the changes stored,
    /// and the edit that reaches the limit reports it.
    fn fold(&self) {
        let _ = self.host.with_db(|db| fold_sync_changes(db, &self.ws));
    }
    fn cursor(&self, site: &SyncedWorksite, cursor: Option<&str>) -> Result<()> {
        if site.mode == SyncMode::AlwaysAvailableDropbox {
            self.host.with_db(|db| {
                update_dropbox_sync_metadata(
                    db.conn(),
                    &self.ws,
                    site.dropbox_shared_folder_id.as_deref(),
                    cursor,
                )
            })?;
        }
        Ok(())
    }
    async fn heal(&self, site: &SyncedWorksite) -> Result<()> {
        let snapshot = self.host.with_db(|db| seal_snapshot(db.conn(), &self.ws))?;
        self.transport.publish(site, &snapshot).await
    }
    async fn rotate(&self, bytes: &[u8]) -> Result<()> {
        let (epoch, head, _, _) = self
            .host
            .with_db(|db| load_current_epoch_material(db.conn(), &self.ws))?;
        if *blake3::hash(bytes).as_bytes() == head {
            return Ok(());
        }
        let mut reserved = None;
        if self.site()?.mode == SyncMode::AlwaysAvailableDropbox
            && KeyRotationEnvelope::decode(bytes).is_ok_and(|r| {
                r.payload.new_epoch == epoch && !r.payload.revoked_device_ids.is_empty()
            })
        {
            match self
                .host
                .with_db(|db| preview_merge_accounts(db.conn(), &self.ws, bytes))
            {
                Ok(Some(accounts)) => reserved = self.transport.prepare_merge(&accounts).await?,
                Ok(None) => {}
                Err(e) if rejected(&e) => return Ok(()),
                Err(e) => return Err(e),
            }
        }
        match self
            .host
            .with_db(|db| apply_rotation_with_folder(db, &self.ws, bytes, reserved))
        {
            Ok(ApplyRotationOutcome::SelfRevoked | ApplyRotationOutcome::ConflictHalted { .. }) => {
                self.host.sync_updated(&self.ws);
                Err(Error::Inactive)
            }
            Err(e) if rejected(&e) => Ok(()),
            Ok(ApplyRotationOutcome::Duplicate | ApplyRotationOutcome::Superseded) => Ok(()),
            Ok(_) => {
                self.host.sync_updated(&self.ws);
                Ok(())
            }
            Err(e) => Err(e),
        }
    }
    async fn recover(&self, site: &SyncedWorksite, progress: &mut CatchUp) -> Result<()> {
        for bytes in self.transport.fetch_rotations_since(site).await? {
            if let Ok(r) = KeyRotationEnvelope::decode(&bytes) {
                progress.rotations.insert(
                    (r.payload.new_epoch, *blake3::hash(&bytes).as_bytes()),
                    bytes,
                );
            }
        }
        progress.discover = false;
        self.advance(site, progress).await
    }
    async fn advance(&self, site: &SyncedWorksite, progress: &mut CatchUp) -> Result<()> {
        while let Some((&key, bytes)) = progress.rotations.first_key_value() {
            self.rotate(bytes).await?;
            progress.rotations.remove(&key);
            if self.site()?.dropbox_shared_folder_id != site.dropbox_shared_folder_id {
                break;
            }
        }
        Ok(())
    }
    async fn catch_up(&self, site: &SyncedWorksite, progress: &mut CatchUp) -> Result<()> {
        let mut cur = site.clone();
        let mut heal = false;
        let mut recover = false;
        let mut full = false;
        let mut skipped = Vec::new();
        // Hold only verified rotations, never the whole folder. Drain data
        // through the final page before changing keys or resetting the cursor.
        'pages: loop {
            let page = self.transport.fetch_unseen(&cur).await?;
            heal |= page.deleted;
            let mut delivery_changed = false;
            let mut page_skipped = Vec::new();
            for bytes in page.envelopes {
                if bytes.starts_with(&KEY_ROTATION_MAGIC) {
                    match self
                        .host
                        .with_db(|db| verify_rotation_candidate(db.conn(), &self.ws, &bytes))
                    {
                        Ok(r) if r.payload.new_epoch >= site.epoch.saturating_sub(1) => {
                            if progress.rotations.len() >= 128 {
                                return Err(Error::TooLarge);
                            }
                            progress
                                .rotations
                                .insert((r.payload.new_epoch, r.epoch_id), bytes);
                        }
                        Ok(_) => {}
                        Err(e) if rejected(&e) => {}
                        Err(e) => return Err(e),
                    }
                    continue;
                }
                let Ok(env) = DataEnvelope::decode(&bytes) else {
                    continue;
                };
                let header = env.header;
                let result = self.host.with_db(|db| match header.kind {
                    DataEnvelopeKind::Ack => apply_peer_ack(db.conn(), &self.ws, &bytes)
                        .map(|_| ApplyDataOutcome::Duplicate),
                    DataEnvelopeKind::Snapshot => apply_remote_snapshot_on_db(db, &self.ws, &bytes),
                    DataEnvelopeKind::Delta => {
                        apply_remote_data_envelope_on_db(db, &self.ws, &bytes)
                    }
                });
                match result {
                    Ok(ApplyDataOutcome::Duplicate) => {
                        delivery_changed |= header.kind == DataEnvelopeKind::Ack
                    }
                    Ok(ApplyDataOutcome::Deferred { .. }) => delivery_changed = true,
                    Ok(_) => {
                        self.host.sync_updated(&self.ws);
                        progress.acknowledged = None
                    }
                    Err(Error::Core("sync_epoch_mismatch")) => {
                        if header.epoch < site.epoch {
                            // Pre-join or older-key envelopes are unreadable for good.
                            page_skipped.push(*blake3::hash(&bytes).as_bytes());
                        } else if header.kind == DataEnvelopeKind::Delta
                            && header.epoch == site.epoch
                        {
                            // A sibling at our own epoch needs a snapshot from the
                            // branch we actually hold.
                            let (_, head, _, _) = self
                                .host
                                .with_db(|db| load_current_epoch_material(db.conn(), &self.ws))?;
                            recover |= header.epoch_id != head;
                        }
                    }
                    Err(Error::Core("sync_needs_snapshot")) => recover = true,
                    // Nowhere left to keep it, so this page stays unread.
                    Err(Error::Core("sync_pending_full")) => {
                        full = true;
                        break 'pages;
                    }
                    Err(e) if rejected(&e) => {}
                    Err(e) => return Err(e),
                }
            }
            if delivery_changed {
                self.host.delivery_updated(&self.ws);
            }
            cur.dropbox_cursor = page.cursor;
            skipped.extend(page_skipped);
            if !page.more {
                break;
            }
        }
        if progress.discover {
            self.recover(&cur, progress).await?;
        } else {
            self.advance(&cur, progress).await?;
        }
        let current = self.site()?;
        if current.dropbox_shared_folder_id != cur.dropbox_shared_folder_id {
            progress.discover = true;
            progress.gc_at = None;
            // The rotation transaction queued our full snapshot and cleared
            // the old cursor. Subscribe in the new namespace before flushing.
            return Ok(());
        }
        // The old cursor is the durable retry point for snapshots, acks and
        // signers unknown until this pass installed their parent registry.
        if current.epoch != site.epoch {
            progress.discover = true;
            progress.gc_at = None;
            return Ok(());
        }
        // Full, a snapshot has nowhere to go either; the unread page asks for it again.
        if recover && !full {
            self.recover_snapshot(&current).await?;
            progress.acknowledged = None;
        }
        // Read after the last apply, under the same lock as the snapshot, which therefore
        // holds every change that owes it.
        let owed = self.host.with_db(|db| {
            if !heal && !owes_snapshot(db.conn(), &self.ws)? {
                return Ok(None);
            }
            seal_snapshot(db.conn(), &self.ws).map(Some)
        })?;
        if let Some(snapshot) = owed {
            self.transport.publish(&current, &snapshot).await?;
            self.host
                .with_db(|db| snapshot_published(db.conn(), &self.ws))?;
        }
        if !skipped.is_empty() {
            self.host.with_db(|db| {
                for id in &skipped {
                    record_skipped_envelope(db.conn(), &self.ws, id)?;
                }
                Ok(())
            })?;
        }
        self.cursor(&current, cur.dropbox_cursor.as_deref())?;
        self.flush(false).await?;
        if full {
            // This device's own changes have gone out; the rest waits, with a pause.
            return Err(Error::Core("sync_pending_full"));
        }
        self.transport.maintain(&current).await?;
        self.host.retrying(&self.ws, false);
        if progress.acknowledged != Some(current.epoch) {
            let ack = self
                .host
                .with_db(|db| seal_ack_if_drained(db.conn(), &self.ws))?
                .ok_or(Error::Core("sync_outbox_pending"))?;
            self.transport.publish(&current, &ack).await?;
            progress.acknowledged = Some(current.epoch);
        }
        self.try_gc(&current, progress).await?;
        self.host
            .with_db(|db| record_last_synced(db.conn(), &self.ws))?;
        Ok(())
    }
    async fn try_gc(&self, current: &SyncedWorksite, progress: &mut CatchUp) -> Result<()> {
        let mut ids = self.host.with_db(|db| gc_candidates(db.conn(), &self.ws))?;
        if ids.is_empty() {
            progress.gc_at = None;
            return Ok(());
        }
        let Some(rank) = self
            .host
            .with_db(|db| gc_turn(db.conn(), &self.ws, &ids))?
        else {
            progress.gc_at = None;
            return Ok(());
        };
        if rank > 0 {
            let delay = GC_TURN * u32::try_from(rank).unwrap_or(MAX_GC_RANK).min(MAX_GC_RANK);
            let clock = Instant::now();
            let capped = clock + delay;
            let deadline = match progress.gc_at {
                Some(at) => at.min(capped),
                None => capped,
            };
            progress.gc_at = Some(deadline);
            if clock < deadline {
                return Ok(());
            }
        }
        progress.gc_at = None;
        if let Some(snapshot) = self
            .host
            .with_db(|db| compact_for_gc(db.conn(), &self.ws, &ids))?
        {
            ids.extend(
                self.host
                    .with_db(|db| superseded_files(db.conn(), &self.ws))?,
            );
            self.transport.publish(current, &snapshot).await?;
            self.transport.delete_pruned_deltas(current, &ids).await?;
            self.host
                .with_db(|db| finish_gc(db.conn(), &self.ws, &ids))?;
        }
        Ok(())
    }
    async fn recover_snapshot(&self, site: &SyncedWorksite) -> Result<()> {
        let mut scan = site.clone();
        scan.dropbox_cursor = None;
        let mut found = false;
        loop {
            let page = self.transport.fetch_unseen(&scan).await?;
            for bytes in page.envelopes {
                if DataEnvelope::decode(&bytes).is_ok_and(|e| {
                    e.header.kind == DataEnvelopeKind::Snapshot && e.header.epoch == site.epoch
                }) {
                    match self
                        .host
                        .with_db(|db| apply_remote_snapshot_on_db(db, &self.ws, &bytes))
                    {
                        // Held for an update, so this device still has none to use.
                        Ok(ApplyDataOutcome::Deferred { .. }) => {
                            self.host.delivery_updated(&self.ws)
                        }
                        Ok(_) => {
                            self.host.sync_updated(&self.ws);
                            found = true
                        }
                        Err(Error::Core("sync_epoch_mismatch" | "sync_needs_snapshot")) => {}
                        Err(e) if rejected(&e) => {}
                        Err(e) => return Err(e),
                    }
                }
            }
            if !page.more {
                break;
            }
            scan.dropbox_cursor = page.cursor;
        }
        if !found {
            self.heal(site).await?;
        }
        Ok(())
    }
    async fn flush(&self, force: bool) -> Result<()> {
        // Not while the app waits for the last changes to go.
        if !force {
            self.fold();
        }
        let site = self.site()?;
        self.transport.flush_approvals(&site).await?;
        loop {
            let batch = self
                .host
                .with_db(|db| list_pending_outbox(db.conn(), &self.ws, 8))?;
            let full = batch.len() == 8;
            for row in batch {
                if !force && row.next_retry_at.is_some_and(|at| at > now()) {
                    return Ok(());
                }
                let mut plan = None;
                if row.bytes.starts_with(&KEY_ROTATION_MAGIC)
                    && site.mode == SyncMode::AlwaysAvailableDropbox
                {
                    plan = self
                        .host
                        .with_db(|db| folder_rotations(db.conn(), &self.ws))?
                        .into_iter()
                        .find(|p| p.bytes == row.bytes);
                }
                let result = if let Some(plan) = plan {
                    if Some(&plan.new_folder) != site.dropbox_shared_folder_id.as_ref() {
                        return Err(Error::Inactive);
                    }
                    let snapshot = self.host.with_db(|db| seal_snapshot(db.conn(), &self.ws))?;
                    self.transport
                        .publish_rotation(&site, &plan, &snapshot)
                        .await
                } else {
                    self.transport.publish(&site, &row.bytes).await
                };
                if let Err(e) = result {
                    self.host.with_db(|db| {
                        record_outbox_retry(
                            db.conn(),
                            &self.ws,
                            &row.envelope_id,
                            now() + (1 << row.retry_count.min(8)),
                        )
                    })?;
                    self.host.sync_updated(&self.ws);
                    return Err(e);
                }
                self.host
                    .with_db(|db| mark_outbox_delivered(db.conn(), &self.ws, &row.envelope_id))?;
                self.host.delivery_updated(&self.ws);
            }
            if !force || !full {
                return Ok(());
            }
        }
    }
}
