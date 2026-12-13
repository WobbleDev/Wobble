//! One cancellable worker per active enrollment. A listener is polled in the
//! worker itself, so draining the JoinSet also closes every outstanding request.
use super::*;
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::{Mutex, MutexGuard},
    task::JoinSet,
    time::{interval_at, sleep, Instant, MissedTickBehavior},
};
use wobble_core::sync::{capture::*, crypto::*, SyncMode};

type Transport = Arc<dyn SyncTransport>;
type Factory<H> = dyn Fn(&H, &SyncedWorksite) -> Result<Option<Transport>> + Send + Sync;
#[derive(Default)]
struct Running {
    unlocked: bool,
    stopped: bool,
    tasks: JoinSet<()>,
}
pub struct SyncCoordinator<H> {
    host: H,
    factory: Box<Factory<H>>,
    running: Mutex<Running>,
}
#[must_use]
pub struct Quiesced<'a, H: Host> {
    owner: &'a SyncCoordinator<H>,
    state: MutexGuard<'a, Running>,
}
impl<H: Host> SyncCoordinator<H> {
    pub fn new(
        host: H,
        factory: impl Fn(&H, &SyncedWorksite) -> Result<Option<Transport>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            host,
            factory: Box::new(factory),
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
    pub async fn start_after_unlock(&self) -> Result<()> {
        let mut guard = self.quiesce().await;
        guard.state.unlocked = true;
        guard.resume()
    }
    pub async fn quiesce(&self) -> Quiesced<'_, H> {
        let mut state = self.running.lock().await;
        state.tasks.shutdown().await;
        Quiesced { owner: self, state }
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
    pub fn resume(mut self) -> Result<()> {
        if self.state.unlocked && !self.state.stopped {
            for worker in self.owner.workers()? {
                self.state.tasks.spawn(worker.run());
            }
        }
        Ok(())
    }
}

struct Worker<H> {
    host: H,
    ws: String,
    transport: Transport,
}
const DEBOUNCE: Duration = Duration::from_millis(1500);
impl<H: Host> Worker<H> {
    fn site(&self) -> Result<SyncedWorksite> {
        self.host
            .with_db(|db| list_synced_worksites(db.conn()))?
            .into_iter()
            .find(|s| s.worksite_id == self.ws)
            .ok_or(Error::Inactive)
    }
    async fn run(self) {
        let mut activate = true;
        let mut acknowledged = None;
        let mut ticks = interval_at(Instant::now() + DEBOUNCE, DEBOUNCE);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            let Ok(site) = self.site() else { return };
            match self
                .watch(&site, activate, &mut acknowledged, &mut ticks)
                .await
            {
                Err(Error::Inactive) => return,
                Err(Error::Reset) => {
                    if self.cursor(&site, None).is_ok() {
                        let _ = self.heal(&site).await;
                    }
                    activate = true;
                }
                Err(Error::NotFound | Error::AccessDenied) => {
                    let _ = self.recover(&site).await;
                    sleep(DEBOUNCE).await;
                    activate = true;
                }
                Err(_) => {
                    sleep(DEBOUNCE).await;
                    activate = true;
                }
                Ok(()) => {
                    activate = false;
                }
            }
        }
    }
    async fn watch(
        &self,
        site: &SyncedWorksite,
        activate: bool,
        acknowledged: &mut Option<u64>,
        ticks: &mut tokio::time::Interval,
    ) -> Result<()> {
        let mut listener = self.transport.subscribe(site).await?;
        let catchup = self.catch_up(site, activate, acknowledged);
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
        let current = self.site()?;
        if current.dropbox_shared_folder_id != site.dropbox_shared_folder_id {
            return Ok(());
        }
        loop {
            tokio::select! {
                event=&mut listener=>return event,
                _=ticks.tick()=>self.flush(false).await?,
            }
        }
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
    fn rotate(&self, bytes: &[u8]) -> Result<()> {
        let rotation = KeyRotationEnvelope::decode(bytes)?;
        let (epoch, head, _, _) = self
            .host
            .with_db(|db| load_current_epoch_material(db.conn(), &self.ws))?;
        if *blake3::hash(bytes).as_bytes() == head {
            return Ok(());
        }
        match self
            .host
            .with_db(|db| apply_remote_key_rotation_on_db(db, &self.ws, bytes))
        {
            Ok(ApplyRotationOutcome::SelfRevoked | ApplyRotationOutcome::ConflictHalted { .. }) => {
                Err(Error::Inactive)
            }
            Err(Error::Core("sync_stale_rotation" | "sync_lineage_mismatch"))
                if rotation.payload.new_epoch <= epoch =>
            {
                Ok(())
            }
            Ok(_) => Ok(()),
            Err(e) => Err(e),
        }
    }
    async fn recover(&self, site: &SyncedWorksite) -> Result<()> {
        for bytes in self.transport.fetch_rotations_since(site).await? {
            self.rotate(&bytes)?;
        }
        Ok(())
    }
    async fn catch_up(
        &self,
        site: &SyncedWorksite,
        activate: bool,
        acknowledged: &mut Option<u64>,
    ) -> Result<()> {
        if activate {
            self.recover(site).await?;
        }
        let mut cur = self.site()?;
        if cur.dropbox_shared_folder_id != site.dropbox_shared_folder_id {
            return Ok(());
        }
        let mut changed = false;
        let mut heal = false;
        loop {
            let mut page = self.transport.fetch_unseen(&cur).await?;
            heal |= page.deleted;
            page.envelopes.sort_by_cached_key(|bytes| {
                if bytes.starts_with(&KEY_ROTATION_MAGIC) {
                    (
                        0,
                        KeyRotationEnvelope::decode(bytes)
                            .map(|r| r.payload.new_epoch)
                            .unwrap_or_default(),
                    )
                } else {
                    (1, 0)
                }
            });
            for bytes in page.envelopes {
                if bytes.starts_with(&KEY_ROTATION_MAGIC) {
                    self.rotate(&bytes)?;
                    if self.site()?.dropbox_shared_folder_id != cur.dropbox_shared_folder_id {
                        return Ok(());
                    }
                    continue;
                }
                match DataEnvelope::decode(&bytes)?.header.kind {
                    DataEnvelopeKind::Ack => match self
                        .host
                        .with_db(|db| apply_peer_ack(db.conn(), &self.ws, &bytes))
                    {
                        Ok(()) | Err(Error::Core("sync_epoch_mismatch")) => {}
                        Err(e) => return Err(e),
                    },
                    DataEnvelopeKind::Snapshot => {
                        match self
                            .host
                            .with_db(|db| apply_remote_snapshot_on_db(db, &self.ws, &bytes))
                        {
                            Ok(ApplyDataOutcome::Duplicate)
                            | Err(Error::Core("sync_epoch_mismatch")) => {}
                            Ok(_) => changed = true,
                            Err(e) => return Err(e),
                        }
                    }
                    DataEnvelopeKind::Delta => {
                        match self
                            .host
                            .with_db(|db| apply_remote_data_envelope_on_db(db, &self.ws, &bytes))
                        {
                            Ok(ApplyDataOutcome::Duplicate | ApplyDataOutcome::Deferred { .. }) => {
                            }
                            Ok(_) => changed = true,
                            Err(Error::Core("sync_needs_snapshot")) => {
                                self.recover_snapshot(&cur).await?;
                                changed = true;
                            }
                            Err(e) => return Err(e),
                        }
                    }
                }
            }
            self.cursor(&cur, page.cursor.as_deref())?;
            cur = self.site()?;
            if !page.more {
                break;
            }
        }
        if heal {
            self.heal(&cur).await?;
        }
        self.transport.maintain(&cur).await?;
        if changed || *acknowledged != Some(cur.epoch) {
            let ack = self.host.with_db(|db| seal_peer_ack(db.conn(), &self.ws))?;
            self.transport.publish(&cur, &ack).await?;
            *acknowledged = Some(cur.epoch);
        }
        let ids = self.host.with_db(|db| gc_candidates(db.conn(), &self.ws))?;
        if !ids.is_empty() {
            if let Some(snapshot) = self
                .host
                .with_db(|db| compact_for_gc(db.conn(), &self.ws, &ids))?
            {
                self.transport.publish(&cur, &snapshot).await?;
                self.transport.delete_pruned_deltas(&cur, &ids).await?;
                self.host
                    .with_db(|db| finish_gc(db.conn(), &self.ws, &ids))?;
            }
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
                    self.host
                        .with_db(|db| apply_remote_snapshot_on_db(db, &self.ws, &bytes))?;
                    found = true;
                }
            }
            if !page.more {
                break;
            }
            scan.dropbox_cursor = page.cursor;
        }
        if !found {
            return Err(Error::Core("sync_needs_snapshot"));
        }
        Ok(())
    }
    async fn flush(&self, force: bool) -> Result<()> {
        let site = self.site()?;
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
                    return Err(e);
                }
                self.host
                    .with_db(|db| mark_outbox_delivered(db.conn(), &self.ws, &row.envelope_id))?;
            }
            if !force || !full {
                return Ok(());
            }
        }
    }
}
