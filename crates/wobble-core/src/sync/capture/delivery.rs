//! Remote envelope/snapshot application, peer acknowledgments, and F_ack compaction.

use super::*;
use crate::sync::crypto::is_newer;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

/// Outcome of applying a remote `DataEnvelope` to a Worksite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyDataOutcome {
    Duplicate,
    AppliedIncremental {
        envelope_id: [u8; 32],
        workers_updated: usize,
    },
    AppliedFull {
        envelope_id: [u8; 32],
    },
    /// Held until what it follows arrives, or until Wobble is updated to read it; offered
    /// again by the retry after each apply and after an unlock.
    Deferred {
        envelope_id: [u8; 32],
    },
}

/// Bounds on deltas held back until what they follow arrives. An epoch is read from an
/// unverified header, so one too far ahead is refused rather than held forever.
const MAX_EPOCHS_AHEAD: u64 = 16;
const MAX_PENDING_ENVELOPES: i64 = 1024;
const MAX_PENDING_BYTES: i64 = 32 * 1024 * 1024;

/// Keeps a delta that cannot apply yet. It is not marked seen. When the buffer is full the
/// delta is refused, so the transport keeps it and offers it again.
fn hold_envelope(
    conn: &Connection,
    worksite_id: &str,
    envelope_id: [u8; 32],
    epoch: u64,
    serialized: &[u8],
) -> Result<ApplyDataOutcome> {
    let held: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sync_pending_envelopes WHERE worksite_id = ?1 AND envelope_id = ?2",
            params![worksite_id, envelope_id.as_slice()],
            |r| r.get(0),
        )
        .optional()?;
    if held.is_none() {
        let (count, bytes): (i64, i64) = conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(LENGTH(envelope_bytes)), 0) \
             FROM sync_pending_envelopes WHERE worksite_id = ?1",
            params![worksite_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if count >= MAX_PENDING_ENVELOPES || bytes + serialized.len() as i64 > MAX_PENDING_BYTES {
            return Err(Error::coded(
                "sync_pending_full",
                "Too many changes are waiting for earlier ones.",
            ));
        }
        conn.execute(
            "INSERT INTO sync_pending_envelopes (worksite_id, envelope_id, epoch, envelope_bytes) \
             VALUES (?1, ?2, ?3, ?4)",
            params![
                worksite_id,
                envelope_id.as_slice(),
                i64::try_from(epoch).unwrap_or(i64::MAX),
                serialized
            ],
        )?;
    }
    Ok(ApplyDataOutcome::Deferred { envelope_id })
}

fn drop_held(conn: &Connection, worksite_id: &str, envelope_id: &[u8]) -> Result<()> {
    conn.execute(
        "DELETE FROM sync_pending_envelopes WHERE worksite_id = ?1 AND envelope_id = ?2",
        params![worksite_id, envelope_id],
    )?;
    Ok(())
}

/// Keeps an envelope only a newer Wobble can read. A Dropbox file is fetched once, so each is
/// kept. A Direct peer sends everything unconfirmed again, in new bytes every round, so only its
/// latest is kept.
fn hold_newer(
    conn: &Connection,
    worksite_id: &str,
    envelope_id: [u8; 32],
    epoch: u64,
    author: &str,
    serialized: &[u8],
) -> Result<ApplyDataOutcome> {
    let mut slot = envelope_id;
    if crate::sync::lifecycle::worksite_sync_status(conn, worksite_id)?.0 == SyncMode::DirectArti {
        slot = blake3::derive_key("Wobble newer Direct envelope v1", author.as_bytes());
        conn.execute(
            "DELETE FROM sync_pending_envelopes \
             WHERE worksite_id = ?1 AND envelope_id = ?2 AND envelope_bytes != ?3",
            params![worksite_id, slot.as_slice(), serialized],
        )?;
    }
    hold_envelope(conn, worksite_id, slot, epoch, serialized)
}

/// What the held envelopes wait for, worked out by reading them.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct HeldState {
    /// A later Wobble has to read at least one of them.
    pub needs_update: bool,
    /// None needs an update, so what is held waits for changes that have not arrived.
    pub missing_history: bool,
}

pub fn held_state(conn: &Connection, worksite_id: &str) -> Result<HeldState> {
    let held: Vec<Vec<u8>> = conn
        .prepare("SELECT envelope_bytes FROM sync_pending_envelopes WHERE worksite_id = ?1")?
        .query_map(params![worksite_id], |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    let mut state = HeldState::default();
    if held.is_empty() {
        return Ok(state);
    }
    let store = load_key_store(conn, worksite_id)?;
    state.needs_update = held.iter().any(|bytes| {
        let Ok(envelope) = DataEnvelope::decode(bytes) else {
            return false;
        };
        let header = envelope.header;
        // One from an epoch whose key has not arrived cannot be read yet.
        store
            .epochs
            .get(&header.epoch)
            .filter(|entry| entry.epoch_id == header.epoch_id)
            .is_some_and(|entry| {
                DataEnvelope::open_any_version(
                    bytes,
                    worksite_id,
                    header.epoch,
                    &entry.epoch_id,
                    &EpochKey::from_bytes(*entry.epoch_key),
                    &entry.registry,
                )
                .is_ok_and(|(_, body, _)| is_newer(body.sync_schema_version))
            })
    });
    state.missing_history = !state.needs_update;
    Ok(state)
}

/// Errors that mean the envelope itself can never be accepted.
fn rejects_envelope(error: &Error) -> bool {
    matches!(
        error.code(),
        Some(
            "sync_malformed_envelope"
                | "sync_invalid_signature"
                | "sync_unauthorized_author"
                | "sync_decrypt_failed"
                | "sync_epoch_mismatch"
                | "sync_worksite_mismatch"
                | "sync_zip_bomb"
                | "sync_payload_too_large"
                | "sync_unexpected_snapshot"
        )
    )
}

/// Retries held envelopes until a pass applies none, and says whether any was applied. Those
/// that turn out to be unacceptable, such as from a revoked device or an epoch this device never
/// held, are dropped.
pub(super) fn drain_pending(conn: &Connection, worksite_id: &str) -> Result<bool> {
    let mut retry = HeldRetry::default();
    retry.batch(conn, worksite_id, Duration::MAX)?;
    Ok(retry.applied)
}

/// The Sync document, kept open while several deltas apply in one transaction, so that it is
/// loaded once and what they changed is stored once. `save` stores what was applied.
#[derive(Default)]
struct OpenDoc {
    /// None until needed, and again after an import that did not end in an applied delta.
    crdt: Option<WorksiteCrdt>,
    /// The deltas applied since the document was last written.
    unsaved: Vec<Vec<u8>>,
    /// What they changed, not stored yet.
    touched: Touched,
}

impl OpenDoc {
    /// Takes the document out. A caller that changed it without applying it leaves it out.
    fn take(&mut self, conn: &Connection, worksite_id: &str) -> Result<WorksiteCrdt> {
        if let Some(crdt) = self.crdt.take() {
            return Ok(crdt);
        }
        let crdt = load_crdt(conn, worksite_id)?;
        for delta in &self.unsaved {
            crdt.import_bytes(delta)?;
        }
        Ok(crdt)
    }

    fn save(&mut self, conn: &Connection, worksite_id: &str) -> Result<()> {
        if !self.unsaved.is_empty() {
            // It holds them all already, unless it was dropped.
            let crdt = self.take(conn, worksite_id)?;
            project(conn, worksite_id, &crdt, std::mem::take(&mut self.touched))?;
            for delta in &self.unsaved {
                add_change(conn, worksite_id, delta)?;
            }
            if changes_reach(conn, worksite_id, FOLD_AT_ONCE)? {
                store_crdt(conn, worksite_id, &crdt)?;
            }
            self.unsaved.clear();
        }
        // Whatever comes next may write it too.
        self.crdt = None;
        Ok(())
    }
}

/// Stores what the document holds of what changed.
fn project(conn: &Connection, ws: &str, crdt: &WorksiteCrdt, touched: Touched) -> Result<()> {
    let raw = match touched {
        Touched::Everyone => crdt.extract_raw_state()?,
        Touched::Around(ids) => crdt.extract_raw_state_around(&ids)?,
        Touched::Fields(ids) => {
            let workers = ids.iter().filter_map(|id| crdt.extract_raw_worker(id));
            let workers: Vec<_> = workers.collect();
            if project_workers_incremental(conn, ws, &workers, &crdt.answer_merges())? {
                return Ok(());
            }
            crdt.extract_raw_state_around(&ids)?
        }
    };
    project_to_sqlite(conn, ws, &canonicalize(&raw)?)
}

/// Whether anything is held for this Worksite, whatever it waits for.
pub fn holds_envelopes(conn: &Connection, worksite_id: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_pending_envelopes WHERE worksite_id = ?1)",
        [worksite_id],
        |r| r.get(0),
    )?)
}

/// [`drain_pending`] one envelope at a time, so that it can be left and taken up again. Each
/// pass takes what was held when it began, oldest epoch and arrival first.
#[derive(Default)]
pub struct HeldRetry {
    pass: std::collections::VecDeque<Vec<u8>>,
    progressed: bool,
    applied: bool,
    /// Each is stored by itself, because a batch could not be.
    singly: bool,
}

impl HeldRetry {
    /// Whether anything was applied so far.
    pub fn applied(&self) -> bool {
        self.applied
    }

    /// Retries held envelopes for about `budget`, and at least one, in one transaction. Says
    /// whether any are left to try. The database is free between calls, and stopping there
    /// leaves the rest held.
    pub fn step(&mut self, db: &Db, worksite_id: &str, budget: Duration) -> Result<bool> {
        self.batch(db.conn(), worksite_id, budget)
    }

    /// Stores what a batch changed once. If that fails, it takes them one at a time, so that
    /// only the one at fault, and what builds on it, stays held.
    fn batch(&mut self, conn: &Connection, worksite_id: &str, budget: Duration) -> Result<bool> {
        let started = Instant::now();
        let applied = self.applied;
        loop {
            let more = atomically(conn, |conn| {
                let mut doc = OpenDoc::default();
                let mut more = self.next(conn, worksite_id, &mut doc)?;
                while more && started.elapsed() < budget {
                    more = self.next(conn, worksite_id, &mut doc)?;
                }
                doc.save(conn, worksite_id)?;
                Ok(more)
            });
            if more.is_ok() {
                return more;
            }
            self.applied = applied;
            if std::mem::replace(&mut self.singly, true) {
                return more;
            }
            self.pass.clear();
        }
    }

    /// Retries one envelope, starting another pass if the last one got anywhere.
    fn next(&mut self, conn: &Connection, worksite_id: &str, doc: &mut OpenDoc) -> Result<bool> {
        if self.pass.is_empty() {
            self.pass = conn
                .prepare(
                    "SELECT envelope_id FROM sync_pending_envelopes \
                     WHERE worksite_id = ?1 ORDER BY epoch, rowid",
                )?
                .query_map(params![worksite_id], |r| r.get(0))?
                .collect::<std::result::Result<_, _>>()?;
            self.progressed = false;
        }
        let Some(envelope_id) = self.pass.pop_front() else {
            return Ok(false);
        };
        let held: Option<(i64, Vec<u8>)> = conn
            .query_row(
                "SELECT epoch, envelope_bytes FROM sync_pending_envelopes \
                 WHERE worksite_id = ?1 AND envelope_id = ?2",
                params![worksite_id, envelope_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        // Gone if something else applied it since the pass began.
        if let Some((epoch, bytes)) = held {
            let (current, _, _, _) = load_current_epoch_material(conn, worksite_id)?;
            if epoch <= current as i64 {
                let snapshot = DataEnvelope::decode(&bytes)
                    .is_ok_and(|e| e.header.kind == DataEnvelopeKind::Snapshot);
                if snapshot {
                    // It reads and writes the stored document. Outside the savepoint, so that a
                    // refused snapshot does not take back what was applied before it.
                    doc.save(conn, worksite_id)?;
                }
                let retried = atomically(conn, |conn| {
                    if snapshot {
                        apply_snapshot(conn, worksite_id, &bytes)
                    } else {
                        let outcome = apply_delta(conn, worksite_id, &bytes, doc)?;
                        if self.singly {
                            doc.save(conn, worksite_id)?;
                        }
                        Ok(outcome)
                    }
                });
                if self.singly {
                    *doc = OpenDoc::default();
                }
                match retried {
                    Ok(ApplyDataOutcome::Deferred { .. }) => {}
                    Ok(outcome) => {
                        drop_held(conn, worksite_id, &envelope_id)?;
                        self.applied |= outcome != ApplyDataOutcome::Duplicate;
                        self.progressed = true;
                    }
                    Err(error) if rejects_envelope(&error) => {
                        drop_held(conn, worksite_id, &envelope_id)?;
                    }
                    // Kept: a held delta must never undo the apply that triggered this retry.
                    Err(_) => {}
                }
            }
        }
        Ok(!self.pass.is_empty() || self.progressed)
    }
}

/// The retry after an unlock, all at once: an update may have taught this Wobble to read what
/// an earlier one had to hold. Says whether anything was applied.
pub fn retry_held_envelopes_on_db(db: &Db, worksite_id: &str) -> Result<bool> {
    let mut retry = HeldRetry::default();
    while retry.step(db, worksite_id, Duration::MAX)? {}
    Ok(retry.applied)
}

/// Verifies, decrypts, imports, canonicalizes, and atomically projects a remote `DataEnvelope`
/// onto `worksite_id` inside the caller's SQLite transaction, then retries any held deltas.
///
/// A delta from a later epoch, or one that follows operations not yet received, is held and
/// reported as `Deferred`. Nothing is marked seen until it has been projected.
pub fn apply_remote_data_envelope(
    conn: &Connection,
    worksite_id: &str,
    serialized: &[u8],
) -> Result<ApplyDataOutcome> {
    atomically(conn, |conn| {
        let outcome = apply_one(conn, worksite_id, serialized)?;
        if matches!(
            outcome,
            ApplyDataOutcome::AppliedIncremental { .. } | ApplyDataOutcome::AppliedFull { .. }
        ) {
            drain_pending(conn, worksite_id)?;
        }
        Ok(outcome)
    })
}

/// Opens a delta a rotation overtook. Its epoch's key must still be held, under the same
/// `epoch_id` (a branch this device never adopted stays unreadable), and its author must have
/// been a member then and not have been revoked since.
fn open_earlier(
    conn: &Connection,
    worksite_id: &str,
    serialized: &[u8],
    claimed: &DataEnvelopeHeader,
    current: &MemberRegistry,
) -> Result<(DataEnvelopeHeader, InnerBody, [u8; 32])> {
    let store = load_key_store(conn, worksite_id)?;
    let entry = store
        .epochs
        .get(&claimed.epoch)
        .filter(|entry| entry.epoch_id == claimed.epoch_id)
        .ok_or_else(|| {
            Error::coded(
                "sync_epoch_mismatch",
                "DataEnvelope belongs to an epoch this device does not hold.",
            )
        })?;
    let opened = DataEnvelope::open_any_version(
        serialized,
        worksite_id,
        claimed.epoch,
        &entry.epoch_id,
        &EpochKey::from_bytes(*entry.epoch_key),
        &entry.registry,
    )?;
    // What a newer Wobble wrote is judged against the cutoff once this one can read it.
    if !is_newer(opened.1.sync_schema_version)
        && current.active_peer(&opened.1.author_device_id).is_none()
    {
        let cutoff = current
            .cutoffs
            .get(&opened.1.author_device_id)
            .and_then(|v| VersionVector::decode(v).ok());
        let meta = loro::LoroDoc::decode_import_blob_meta(&opened.1.crdt_bytes, true).ok();
        if !cutoff
            .zip(meta)
            .is_some_and(|(vv, m)| covers_vv(&vv, &m.partial_end_vv))
        {
            return Err(Error::coded(
                "sync_unauthorized_author",
                "Delta exceeds the revocation cutoff.",
            ));
        }
    }
    Ok(opened)
}

fn apply_one(conn: &Connection, worksite_id: &str, serialized: &[u8]) -> Result<ApplyDataOutcome> {
    let mut doc = OpenDoc::default();
    let outcome = apply_delta(conn, worksite_id, serialized, &mut doc)?;
    doc.save(conn, worksite_id)?;
    Ok(outcome)
}

/// Applies one delta to the database and to `doc`, which the caller saves in the same
/// transaction.
fn apply_delta(
    conn: &Connection,
    worksite_id: &str,
    serialized: &[u8],
    doc: &mut OpenDoc,
) -> Result<ApplyDataOutcome> {
    if serialized.len() > DataEnvelopeKind::Delta.max_serialized_bytes() {
        return Err(Error::coded(
            "sync_payload_too_large",
            "Delta envelope exceeds the size limit.",
        ));
    }
    let envelope_id = *blake3::hash(serialized).as_bytes();
    let seen: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sync_envelopes_seen WHERE worksite_id = ?1 AND envelope_id = ?2",
            params![worksite_id, envelope_id.as_slice()],
            |r| r.get(0),
        )
        .optional()?;
    if seen.is_some() {
        return Ok(ApplyDataOutcome::Duplicate);
    }

    let lifecycle_str: String = conn.query_row(
        "SELECT lifecycle_state FROM sync_worksite_state WHERE worksite_id = ?1",
        params![worksite_id],
        |r| r.get(0),
    )?;
    if LifecycleState::parse(&lifecycle_str) != Some(LifecycleState::Active) {
        return Err(Error::coded(
            "sync_worksite_not_active",
            "Cannot apply remote deltas while Worksite sync is not active.",
        ));
    }

    let (epoch, epoch_id, epoch_key, registry) = load_current_epoch_material(conn, worksite_id)?;
    // Its key has not arrived yet, so it can only be held unread.
    let claimed = DataEnvelope::decode(serialized)?.header;
    if claimed.epoch > epoch
        && claimed.epoch - epoch <= MAX_EPOCHS_AHEAD
        && claimed.kind == DataEnvelopeKind::Delta
    {
        return hold_envelope(conn, worksite_id, envelope_id, claimed.epoch, serialized);
    }
    let (header, body, verified_id) = if claimed.epoch < epoch {
        open_earlier(conn, worksite_id, serialized, &claimed, &registry)?
    } else {
        DataEnvelope::open_any_version(
            serialized,
            worksite_id,
            epoch,
            &epoch_id,
            &epoch_key,
            &registry,
        )?
    };
    // Snapshots are only for joining and catching up.
    if header.kind != DataEnvelopeKind::Delta {
        return Err(Error::coded(
            "sync_unexpected_snapshot",
            "Only a delta can be applied as a delta.",
        ));
    }
    if is_newer(body.sync_schema_version) {
        return hold_newer(
            conn,
            worksite_id,
            envelope_id,
            header.epoch,
            &body.author_device_id,
            serialized,
        );
    }

    let crdt = doc.take(conn, worksite_id)?;
    if crdt.is_missing_any(&body.parents)? {
        doc.crdt = Some(crdt);
        return hold_envelope(conn, worksite_id, envelope_id, header.epoch, serialized);
    }
    let before = crdt.oplog_vv();
    let imported = crdt.import_delta(&body.crdt_bytes)?;
    if imported.pending {
        return hold_envelope(conn, worksite_id, envelope_id, header.epoch, serialized);
    }

    let outcome = match &imported.touched {
        Touched::Fields(ids) | Touched::Around(ids) => ApplyDataOutcome::AppliedIncremental {
            envelope_id: verified_id,
            workers_updated: ids.len(),
        },
        Touched::Everyone => ApplyDataOutcome::AppliedFull {
            envelope_id: verified_id,
        },
    };

    record_change(conn, worksite_id, &verified_id)?;
    record_peer_activity(conn, worksite_id, &body.author_device_id)?;
    author_has(conn, worksite_id, &body.author_device_id, &body.crdt_bytes)?;
    drop_held(conn, worksite_id, &verified_id)?;
    if header.epoch < epoch {
        owe_snapshot(conn, worksite_id, &verified_id, header.epoch)?;
    }

    // Direct sends what is unconfirmed again, sealed anew each time.
    if crdt.oplog_vv() != before {
        doc.unsaved.push(body.crdt_bytes);
        doc.touched = std::mem::take(&mut doc.touched).and(imported.touched);
    }
    doc.crdt = Some(crdt);
    Ok(outcome)
}

/// Applies a remote `DataEnvelope` atomically via `Db::transaction` and invalidates any
/// in-memory `worker_merge` undo snapshot so a remote merge never collides with a stale undo.
pub fn apply_remote_data_envelope_on_db(
    db: &Db,
    worksite_id: &str,
    serialized: &[u8],
) -> Result<ApplyDataOutcome> {
    let tx = Transaction::new_unchecked(db.conn(), TransactionBehavior::Immediate)?;
    let outcome = apply_remote_data_envelope(&tx, worksite_id, serialized)?;
    tx.commit()?;
    Ok(outcome)
}

/// This device's signed, encrypted statement of the version it holds, for its peers.
pub fn seal_peer_ack(conn: &Connection, worksite_id: &str) -> Result<Vec<u8>> {
    require_active(conn, worksite_id)?;
    let identity = load_device_identity(conn)?
        .ok_or_else(|| Error::Message("Missing sync_device_identity.".to_owned()))?;
    let (epoch, epoch_id, epoch_key, _) = load_current_epoch_material(conn, worksite_id)?;
    let (_, serialized, _) = DataEnvelope::seal(
        DataEnvelopeKind::Ack,
        epoch,
        epoch_id,
        &epoch_key,
        &identity,
        worksite_id,
        Vec::new(),
        load_crdt(conn, worksite_id)?.oplog_vv().encode(),
    )?;
    Ok(serialized)
}

pub fn confirmed_devices(conn: &Connection, ws: &str) -> Result<Vec<String>> {
    let blob: Vec<u8> = conn.query_row(
        "SELECT peer_ack_frontiers_blob FROM sync_worksite_state WHERE worksite_id=?1",
        [ws],
        |r| r.get(0),
    )?;
    let local = load_crdt(conn, ws)?.oplog_vv();
    let me = device(conn)?.device_id;
    Ok(PeerAckFrontiers::decode(&blob)?
        .vvs
        .into_iter()
        .filter_map(|(peer, b)| {
            (peer != me && covers_vv(&VersionVector::decode(&b).ok()?, &local)).then_some(peer)
        })
        .collect())
}

/// Verify the signed receipt against this connection's authenticated peer
/// and the exact version sent before retiring its batch.
pub fn accept_direct_ack(
    conn: &Connection,
    ws: &str,
    peer: &str,
    sent: &[u8],
    ack: &[u8],
) -> Result<bool> {
    let (epoch, id, key, registry) = load_current_epoch_material(conn, ws)?;
    let (_, body, _) = DataEnvelope::open(ack, ws, epoch, &id, &key, &registry)?;
    let invalid = || Error::coded("sync_invalid_ack", "Invalid delivery acknowledgment.");
    if body.author_device_id != peer
        || !covers_vv(
            &VersionVector::decode(&body.crdt_bytes).map_err(|_| invalid())?,
            &VersionVector::decode(sent).map_err(|_| invalid())?,
        )
    {
        return Err(invalid());
    }
    record_peer_ack(conn, ws, ack)
}

/// Whoever wrote a change has it, and sends no ack for it.
fn author_has(conn: &Connection, ws: &str, author: &str, delta: &[u8]) -> Result<()> {
    let Ok(meta) = loro::LoroDoc::decode_import_blob_meta(delta, true) else {
        return Ok(());
    };
    let blob: Vec<u8> = conn.query_row(
        "SELECT peer_ack_frontiers_blob FROM sync_worksite_state WHERE worksite_id=?1",
        [ws],
        |r| r.get(0),
    )?;
    let mut acks = PeerAckFrontiers::decode(&blob)?;
    let mut held = match acks.vvs.get(author) {
        Some(bytes) => VersionVector::decode(bytes)
            .map_err(|e| Error::Message(format!("Corrupt peer VersionVector: {e}")))?,
        None => VersionVector::default(),
    };
    held.merge(&meta.partial_end_vv);
    acks.vvs.insert(author.to_owned(), held.encode());
    conn.execute(
        "UPDATE sync_worksite_state SET peer_ack_frontiers_blob=?1 WHERE worksite_id=?2",
        params![acks.encode()?, ws],
    )?;
    Ok(())
}

/// Records a peer's ack. Only an active peer can have signed it, an ack never lowers what
/// that peer already acknowledged, and it cannot claim more than this device holds.
pub fn apply_peer_ack(conn: &Connection, worksite_id: &str, serialized: &[u8]) -> Result<()> {
    record_peer_ack(conn, worksite_id, serialized).map(|_| ())
}

fn record_peer_ack(conn: &Connection, worksite_id: &str, serialized: &[u8]) -> Result<bool> {
    if serialized.len() > DataEnvelopeKind::Ack.max_serialized_bytes() {
        return Err(Error::coded(
            "sync_payload_too_large",
            "Ack envelope exceeds the size limit.",
        ));
    }
    atomically(conn, |conn| {
        require_active(conn, worksite_id)?;
        let (epoch, epoch_id, epoch_key, registry) =
            load_current_epoch_material(conn, worksite_id)?;
        let (header, body, _) = DataEnvelope::open(
            serialized,
            worksite_id,
            epoch,
            &epoch_id,
            &epoch_key,
            &registry,
        )?;
        let claimed = (header.kind == DataEnvelopeKind::Ack)
            .then(|| VersionVector::decode(&body.crdt_bytes).ok())
            .flatten()
            .ok_or_else(|| Error::coded("sync_malformed_envelope", "Not a peer ack."))?;

        let blob: Vec<u8> = conn.query_row(
            "SELECT peer_ack_frontiers_blob FROM sync_worksite_state WHERE worksite_id = ?1",
            params![worksite_id],
            |r| r.get(0),
        )?;
        let mut acks = PeerAckFrontiers::decode(&blob)?;
        let mut held = match acks.vvs.get(&body.author_device_id) {
            Some(bytes) => VersionVector::decode(bytes)
                .map_err(|e| Error::Message(format!("Corrupt peer VersionVector: {e}")))?,
            None => VersionVector::default(),
        };
        let local = load_crdt(conn, worksite_id)?.oplog_vv();
        for (peer, &counter) in claimed.iter() {
            let Some(&ours) = local.get(peer) else {
                continue;
            };
            let counter = counter.min(ours).max(held.get(peer).copied().unwrap_or(0));
            held.insert(*peer, counter);
        }
        let id = blake3::hash(serialized);
        let me = device(conn)?.device_id;
        if body.author_device_id != me
            && covers_vv(&held, &local)
            && !acks
                .vvs
                .get(&body.author_device_id)
                .and_then(|b| VersionVector::decode(b).ok())
                .is_some_and(|vv| covers_vv(&vv, &local))
            && registry
                .active_peers
                .keys()
                .filter(|other| **other != me && **other != body.author_device_id)
                .all(|other| {
                    acks.vvs
                        .get(other)
                        .and_then(|b| VersionVector::decode(b).ok())
                        .is_some_and(|vv| covers_vv(&vv, &local))
                })
        {
            conn.execute("INSERT INTO sync_delivery(worksite_id,confirmed_at) VALUES(?1,unixepoch()) ON CONFLICT(worksite_id) DO UPDATE SET confirmed_at=excluded.confirmed_at",[worksite_id])?;
        }
        if acks
            .vvs
            .get(&body.author_device_id)
            .and_then(|b| VersionVector::decode(b).ok())
            .as_ref()
            == Some(&held)
            && crate::sync::lifecycle::worksite_sync_status(conn, worksite_id)?.0
                == SyncMode::DirectArti
        {
            return Ok(false);
        }
        record_seen(conn, worksite_id, id.as_bytes())?;
        if covers_vv(&claimed, &held) {
            // Keep the newest useful ack per peer for replicas still catching up.
            conn.execute(
                "UPDATE sync_envelopes_seen SET auxiliary_for_gc=1, latest_ack_author=NULL
                WHERE worksite_id=?1 AND latest_ack_author=?2",
                params![worksite_id, body.author_device_id],
            )?;
            conn.execute(
                "UPDATE sync_envelopes_seen SET auxiliary_for_gc=0, latest_ack_author=?3
                WHERE worksite_id=?1 AND envelope_id=?2",
                params![worksite_id, id.as_bytes(), body.author_device_id],
            )?;
        } else {
            conn.execute(
                "UPDATE sync_envelopes_seen SET auxiliary_for_gc=1
                WHERE worksite_id=?1 AND envelope_id=?2 AND latest_ack_author IS NULL",
                params![worksite_id, id.as_bytes()],
            )?;
        }
        acks.vvs.insert(body.author_device_id, held.encode());
        conn.execute(
            "UPDATE sync_worksite_state SET peer_ack_frontiers_blob = ?1 WHERE worksite_id = ?2",
            params![acks.encode()?, worksite_id],
        )?;
        Ok(true)
    })
}

/// Attempts `F_ack`-gated active-peer local history compaction.
///
/// Returns `Ok(false)` (refusing compaction) unless **every** other active device has
/// acknowledged a `VersionVector` covering `f_ack`, and when `f_ack` is behind the last
/// compaction.
pub fn try_compact_local_history_at_f_ack(
    conn: &Connection,
    worksite_id: &str,
    f_ack: &Frontiers,
) -> Result<bool> {
    compact(conn, worksite_id, &load_crdt(conn, worksite_id)?, f_ack)
}

fn compact(
    conn: &Connection,
    worksite_id: &str,
    crdt: &WorksiteCrdt,
    f_ack: &Frontiers,
) -> Result<bool> {
    let (acks_blob, last): (Vec<u8>, Vec<u8>) = conn.query_row(
        "SELECT peer_ack_frontiers_blob, last_compacted_frontier \
         FROM sync_worksite_state WHERE worksite_id = ?1",
        params![worksite_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if !last.is_empty() {
        let last = Frontiers::decode(&last)
            .map_err(|e| Error::Message(format!("Corrupt last_compacted_frontier: {e}")))?;
        if !crdt.covers(f_ack, &last) {
            return Ok(false);
        }
    }
    let (_, _, _, registry) = load_current_epoch_material(conn, worksite_id)?;
    let acks = PeerAckFrontiers::decode(&acks_blob)?;
    let identity = load_device_identity(conn)?
        .ok_or_else(|| Error::Message("Missing sync_device_identity.".to_owned()))?;

    let mut peer_vvs: Vec<VersionVector> = Vec::with_capacity(registry.active_peers.len());
    for peer_id in registry.active_peers.keys() {
        if peer_id == &identity.device_id {
            peer_vvs.push(crdt.oplog_vv());
            continue;
        }
        let Some(encoded_vv) = acks.vvs.get(peer_id) else {
            return Ok(false);
        };
        let vv = VersionVector::decode(encoded_vv)
            .map_err(|e| Error::Message(format!("Corrupt peer VersionVector: {e}")))?;
        peer_vvs.push(vv);
    }

    let Some(compacted) = crdt.compact_at_acknowledged_frontier(f_ack, &peer_vvs)? else {
        return Ok(false);
    };
    conn.execute(
        "UPDATE sync_worksite_state SET last_compacted_frontier = ?1 WHERE worksite_id = ?2",
        params![f_ack.encode(), worksite_id],
    )?;
    replace_document(conn, worksite_id, &compacted)?;
    Ok(true)
}

pub fn seal_snapshot(conn: &Connection, ws: &str) -> Result<Vec<u8>> {
    seal_replacement(conn, ws, &[])
}

/// A snapshot that names the files it replaces, which may then be deleted.
pub fn seal_replacement(conn: &Connection, ws: &str, replaced: &[[u8; 32]]) -> Result<Vec<u8>> {
    require_active(conn, ws)?;
    let (epoch, id, key, _) = load_current_epoch_material(conn, ws)?;
    let snapshot = load_crdt(conn, ws)?.export_full_snapshot()?;
    let (_, bytes, hash) = DataEnvelope::seal(
        DataEnvelopeKind::Snapshot,
        epoch,
        id,
        &key,
        &device(conn)?,
        ws,
        replaced.to_vec(),
        snapshot,
    )?;
    record_seen(conn, ws, &hash)?;
    note_replaced(conn, ws, replaced)?;
    Ok(bytes)
}

pub(super) fn snapshot(body: &InnerBody, kind: DataEnvelopeKind) -> Result<WorksiteCrdt> {
    if kind != DataEnvelopeKind::Snapshot
        || !matches!(
            loro::LoroDoc::decode_import_blob_meta(&body.crdt_bytes, true).map(|m| m.mode),
            Ok(loro::EncodedBlobMode::ShallowSnapshot | loro::EncodedBlobMode::Snapshot)
        )
    {
        return Err(Error::coded(
            "sync_expected_snapshot",
            "Expected a complete snapshot.",
        ));
    }
    WorksiteCrdt::from_bytes(&body.crdt_bytes)
}
pub(super) fn covers_vv(a: &VersionVector, b: &VersionVector) -> bool {
    b.iter()
        .all(|(id, n)| a.get(id).copied().unwrap_or_default() >= *n)
}
pub fn apply_remote_snapshot_on_db(db: &Db, ws: &str, bytes: &[u8]) -> Result<ApplyDataOutcome> {
    let outcome = atomically(db.conn(), |conn| {
        let outcome = apply_snapshot(conn, ws, bytes)?;
        if matches!(outcome, ApplyDataOutcome::AppliedFull { .. }) {
            drain_pending(conn, ws)?;
        }
        Ok(outcome)
    })?;
    Ok(outcome)
}

/// Merges one snapshot. A rotation may have overtaken it, in the folder or while it was held.
fn apply_snapshot(conn: &Connection, ws: &str, bytes: &[u8]) -> Result<ApplyDataOutcome> {
    require_active(conn, ws)?;
    let hash = *blake3::hash(bytes).as_bytes();
    if envelope_seen(conn, ws, &hash)? {
        note_snapshot(conn, ws, &hash)?;
        return Ok(ApplyDataOutcome::Duplicate);
    }
    let (epoch, id, key, registry) = load_current_epoch_material(conn, ws)?;
    let claimed = DataEnvelope::decode(bytes)?.header;
    let (header, body, _) = if claimed.epoch < epoch {
        open_earlier(conn, ws, bytes, &claimed, &registry)?
    } else {
        DataEnvelope::open_any_version(bytes, ws, epoch, &id, &key, &registry)?
    };
    let author = body.author_device_id.clone();
    if header.kind == DataEnvelopeKind::Snapshot && is_newer(body.sync_schema_version) {
        return hold_newer(conn, ws, hash, header.epoch, &author, bytes);
    }
    let incoming = snapshot(&body, header.kind)?;
    let local = load_crdt(conn, ws)?;
    let ours = local.oplog_vv();
    let theirs = incoming.oplog_vv();
    let news = !covers_vv(&ours, &theirs);
    if news {
        // Preserve concurrent offline edits. Refuse replacement if shallow history
        // makes it impossible to prove the result covers both replicas.
        if !covers_vv(&theirs, &ours) {
            incoming.import_bytes(&local.export_delta_since(&theirs)?)?;
            if !covers_vv(&incoming.oplog_vv(), &ours) {
                return Err(Error::coded("sync_needs_snapshot", "Unmerged local edits."));
            }
        }
        project_to_sqlite(conn, ws, &canonicalize(&incoming.extract_raw_state()?)?)?;
        store_crdt(conn, ws, &incoming)?;
    }
    if news {
        record_change(conn, ws, &hash)?;
    } else {
        record_seen(conn, ws, &hash)?;
    }
    note_replaced(conn, ws, &body.parents)?;
    note_snapshot(conn, ws, &hash)?;
    record_peer_activity(conn, ws, &author)?;
    // One sealed at this epoch with all we have already gives a new member what we owed it.
    if header.epoch == epoch && covers_vv(&theirs, &ours) {
        snapshot_published(conn, ws)?;
    } else if news && header.epoch < epoch {
        owe_snapshot(conn, ws, &hash, header.epoch)?;
    }
    Ok(ApplyDataOutcome::AppliedFull { envelope_id: hash })
}

/// A device that joined after `sent_in` started from a copy that may lack this change, and
/// cannot open what was sent before it joined. Over Dropbox, only a snapshot gets it there, so
/// mark the change as owing one. Direct sends whatever the other side lacks.
fn owe_snapshot(conn: &Connection, ws: &str, id: &[u8; 32], sent_in: u64) -> Result<()> {
    if crate::sync::lifecycle::worksite_sync_status(conn, ws)?.0 != SyncMode::AlwaysAvailableDropbox
    {
        return Ok(());
    }
    let (epoch, _, _, registry) = load_current_epoch_material(conn, ws)?;
    let store = load_key_store(conn, ws)?;
    let joined_since = registry.active_peers.keys().any(|peer| {
        store
            .epochs
            .range(sent_in..epoch)
            .any(|(_, earlier)| earlier.registry.active_peer(peer).is_none())
    });
    if joined_since {
        conn.execute(
            "UPDATE sync_envelopes_seen SET delta_for_gc=2 WHERE worksite_id=?1 AND envelope_id=?2",
            params![ws, id],
        )?;
    }
    Ok(())
}

/// Whether a change applied here still has to reach a newer member in a snapshot.
pub fn owes_snapshot(conn: &Connection, ws: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_envelopes_seen WHERE worksite_id=?1 AND delta_for_gc=2)",
        [ws],
        |r| r.get(0),
    )?)
}

/// Settles what [`owes_snapshot`] reports, leaving those changes to compaction again.
pub fn snapshot_published(conn: &Connection, ws: &str) -> Result<()> {
    conn.execute(
        "UPDATE sync_envelopes_seen SET delta_for_gc=1 WHERE worksite_id=?1 AND delta_for_gc=2",
        [ws],
    )?;
    Ok(())
}

pub fn compute_f_ack(conn: &Connection, ws: &str) -> Result<Option<Frontiers>> {
    require_active(conn, ws)?;
    f_ack(conn, ws, &load_crdt(conn, ws)?)
}

fn f_ack(conn: &Connection, ws: &str, crdt: &WorksiteCrdt) -> Result<Option<Frontiers>> {
    let (_, _, _, registry) = load_current_epoch_material(conn, ws)?;
    let blob: Vec<u8> = conn.query_row(
        "SELECT peer_ack_frontiers_blob FROM sync_worksite_state WHERE worksite_id=?1",
        [ws],
        |r| r.get(0),
    )?;
    let acks = PeerAckFrontiers::decode(&blob)?;
    let local = device(conn)?;
    let mut common = crdt.oplog_vv();
    for id in registry
        .active_peers
        .keys()
        .filter(|id| **id != local.device_id)
    {
        let Some(bytes) = acks.vvs.get(id) else {
            return Ok(None);
        };
        let vv = VersionVector::decode(bytes)
            .map_err(|_| Error::coded("sync_invalid_ack", "Invalid ack."))?;
        common = common.intersection(&vv);
    }
    let f = crdt.acknowledged_frontiers(&common);
    Ok((!f.is_empty()).then_some(f))
}

/// Drops the history that every active device has from this device's copy. Says whether it did:
/// only then are the deltas in `ids`, all applied here, no longer needed by anyone.
pub fn compact_for_gc(conn: &Connection, ws: &str, ids: &[[u8; 32]]) -> Result<bool> {
    atomically(conn, |conn| {
        // What is held may build on history that compaction would drop.
        if has_outbox(conn, ws)? || holds_envelopes(conn, ws)? {
            return Ok(false);
        }
        require_active(conn, ws)?;
        let doc = load_crdt(conn, ws)?;
        let Some(f) = f_ack(conn, ws, &doc)? else {
            return Ok(false);
        };
        if !doc.covers(&f, &doc.oplog_frontiers()) {
            return Ok(false);
        }
        for id in ids {
            if !envelope_seen(conn, ws, id)? {
                return Ok(false);
            }
        }
        compact(conn, ws, &doc, &f)
    })
}

/// Whether this device is the one that tidies the shared folder: the longest-standing one still
/// in the Worksite, which could read every file in it. Those in the first registry this device
/// held were there before it, as an id never joins twice. The folder waits while that device is
/// away, as compaction does, and removing a device starts a new folder.
pub fn tidies_folder(conn: &Connection, ws: &str) -> Result<bool> {
    let (_, _, _, registry) = load_current_epoch_material(conn, ws)?;
    let me = device(conn)?.device_id;
    let store = load_key_store(conn, ws)?;
    let first = store.epochs.values().next();
    Ok(first.is_some_and(|first| {
        let mut there = first.registry.active_peers.keys();
        !there.any(|peer| *peer != me && registry.active_peer(peer).is_some())
    }))
}

/// The files another device may still need: changes and snapshots this device read or sent that
/// no snapshot said it replaces. One that is not in the folder went missing.
pub fn needed_files(conn: &Connection, ws: &str) -> Result<BTreeSet<[u8; 32]>> {
    let mut stmt = conn.prepare(
        "SELECT envelope_id FROM sync_envelopes_seen WHERE worksite_id=?1
           AND (auxiliary_for_gc=2 OR delta_for_gc!=0 AND auxiliary_for_gc!=3)",
    )?;
    let rows = stmt.query_map([ws], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn gc_candidates(conn: &Connection, ws: &str) -> Result<Vec<[u8; 32]>> {
    let mut stmt=conn.prepare("SELECT envelope_id FROM sync_envelopes_seen WHERE worksite_id=?1 AND delta_for_gc=1 LIMIT 100")?;
    let rows = stmt.query_map([ws], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
/// Marks a snapshot in the folder. It is superseded, like an old ack, which has 1.
fn note_snapshot(conn: &Connection, ws: &str, id: &[u8; 32]) -> Result<()> {
    conn.execute(
        "UPDATE sync_envelopes_seen SET auxiliary_for_gc=2 WHERE worksite_id=?1 AND envelope_id=?2",
        params![ws, id],
    )?;
    Ok(())
}
/// Marks files that a snapshot said it replaces, so that nobody takes them for lost.
pub(super) fn note_replaced(conn: &Connection, ws: &str, ids: &[[u8; 32]]) -> Result<()> {
    let mut stmt = conn.prepare(
        "UPDATE sync_envelopes_seen SET auxiliary_for_gc=3 WHERE worksite_id=?1 AND envelope_id=?2",
    )?;
    for id in ids {
        stmt.execute(params![ws, id])?;
    }
    Ok(())
}
/// Only include these in a successful delta compaction, after publishing its replacement.
pub fn superseded_files(conn: &Connection, ws: &str) -> Result<Vec<[u8; 32]>> {
    let mut stmt=conn.prepare("SELECT envelope_id FROM sync_envelopes_seen WHERE worksite_id=?1 AND auxiliary_for_gc!=0 LIMIT 400")?;
    let rows = stmt.query_map([ws], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
pub fn finish_gc(conn: &Connection, ws: &str, ids: &[[u8; 32]]) -> Result<()> {
    atomically(conn, |conn| {
        for id in ids {
            conn.execute("UPDATE sync_envelopes_seen SET delta_for_gc=0,auxiliary_for_gc=0 WHERE worksite_id=?1 AND envelope_id=?2",params![ws,id])?;
        }
        Ok(())
    })
}
