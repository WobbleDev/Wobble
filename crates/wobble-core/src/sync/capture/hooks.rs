//! Outbound explicit CRDT mutation capture hooks.
use std::collections::BTreeSet;

use super::*;

/// Emits an explicit semantic CRDT mutation inside the caller's SQLite transaction when sync
/// is active for `worksite_id`, sealing the incremental delta and inserting it into `sync_outbox`.
///
/// Fast-path no-op (`Ok(None)`) for local-only, disconnected and revoked Worksites. Relinking preserves queued edits.
pub fn capture_worksite_mutation<F>(
    conn: &Connection,
    worksite_id: &str,
    mutate: F,
) -> Result<Option<[u8; 32]>>
where
    F: FnOnce(&WorksiteCrdt) -> Result<()>,
{
    if conn.is_autocommit() {
        return Err(Error::coded(
            "sync_transaction_required",
            "Worksite sync capture must run inside the mutation's transaction.",
        ));
    }
    struct ActiveCaptureState {
        mode_str: String,
        lifecycle_str: String,
        epoch_i64: i64,
        epoch_id_vec: Vec<u8>,
        epoch_keys_vec: Zeroizing<Vec<u8>>,
        enrollment_id: Vec<u8>,
    }
    let state: Option<ActiveCaptureState> = conn
        .query_row(
            "SELECT sync_mode, lifecycle_state, current_epoch, \
                    current_epoch_id, epoch_keys_blob, enrollment_id \
             FROM sync_worksite_state WHERE worksite_id = ?1",
            params![worksite_id],
            |r| {
                Ok(ActiveCaptureState {
                    mode_str: r.get(0)?,
                    lifecycle_str: r.get(1)?,
                    epoch_i64: r.get(2)?,
                    epoch_id_vec: r.get(3)?,
                    epoch_keys_vec: r.get::<_, Vec<u8>>(4).map(Zeroizing::new)?,
                    enrollment_id: r.get(5)?,
                })
            },
        )
        .optional()?;

    let Some(ActiveCaptureState {
        mode_str,
        lifecycle_str,
        epoch_i64,
        epoch_id_vec,
        epoch_keys_vec,
        enrollment_id,
    }) = state
    else {
        return Ok(None);
    };
    let Some(mode) = SyncMode::parse(&mode_str) else {
        return Ok(None);
    };

    if !mode.is_enabled()
        || !matches!(
            LifecycleState::parse(&lifecycle_str),
            Some(
                LifecycleState::Active
                    | LifecycleState::NeedsRelink
                    | LifecycleState::PeerConflictHalted
            )
        )
    {
        return Ok(None);
    }

    let epoch = u64::try_from(epoch_i64)
        .map_err(|_| Error::Message("Invalid negative sync epoch.".to_owned()))?;
    let epoch_id: [u8; 32] = epoch_id_vec
        .as_slice()
        .try_into()
        .map_err(|_| Error::Message("Invalid current_epoch_id length.".to_owned()))?;
    let key_store = EpochKeyStore::decode(&epoch_keys_vec)?;
    let entry = key_store
        .epochs
        .get(&epoch)
        .ok_or_else(|| Error::Message(format!("Missing epoch_key for epoch {epoch}.")))?;
    let epoch_key = EpochKey::from_bytes(*entry.epoch_key);
    let identity = load_device_identity(conn)?.ok_or_else(|| {
        Error::Message("Missing sync_device_identity for active sync.".to_owned())
    })?;

    let crdt = load_crdt(conn, worksite_id)?;
    crdt.set_peer_id(stable_peer_id(
        &identity.device_id,
        worksite_id,
        &enrollment_id,
    ))?;
    let before_vv = crdt.oplog_vv();
    let before_parents = crdt.parents();
    mutate(&crdt)?;
    let chunks = crdt.export_delta_chunks(&before_vv, before_parents, MAX_DELTA_CRDT_BYTES)?;
    if chunks.is_empty() {
        return Ok(None);
    }

    let mut last = None;
    for chunk in chunks {
        add_change(conn, worksite_id, &chunk.bytes)?;
        let (_, serialized, envelope_id) = DataEnvelope::seal(
            DataEnvelopeKind::Delta,
            epoch,
            epoch_id,
            &epoch_key,
            &identity,
            worksite_id,
            chunk.parents,
            chunk.bytes,
        )?;
        conn.execute(
            "INSERT OR REPLACE INTO sync_outbox \
               (envelope_id, worksite_id, envelope_bytes, pending_transports) \
             VALUES (?1, ?2, ?3, ?4)",
            params![
                envelope_id.as_slice(),
                worksite_id,
                serialized,
                pending_transports_json(mode),
            ],
        )?;
        record_seen(conn, worksite_id, &envelope_id)?;
        last = Some(envelope_id);
    }

    if changes_reach(conn, worksite_id, FOLD_AT_ONCE)? {
        store_crdt(conn, worksite_id, &crdt)?;
    }

    Ok(last)
}

/// CRDT bytes per delta, leaving room under the envelope cap for parents and the signature.
const MAX_DELTA_CRDT_BYTES: usize = 1536 * 1024;

/// Stores what the Sync document holds for `worker_ids` (plus any Workers merged with them and
/// their Relationships), in the caller's transaction.
pub(crate) fn project_document_workers(
    conn: &Connection,
    worksite_id: &str,
    worker_ids: &BTreeSet<String>,
) -> Result<()> {
    let crdt = load_crdt(conn, worksite_id)?;
    project_workers(conn, worksite_id, &crdt, worker_ids)
}

/// The Workers that others were merged into, as the Sync document of a Worksite holds them. None
/// if it never synced.
pub(crate) fn merged_into(conn: &Connection, worksite_id: &str) -> Result<BTreeSet<String>> {
    let Some(document) = document(conn, worksite_id)? else {
        return Ok(BTreeSet::new());
    };
    let workers = document.extract_raw_state()?.workers;
    let merged = workers.into_iter().filter(|worker| !worker.deleted);
    Ok(merged.filter_map(|worker| worker.merged_into).collect())
}

/// Whom the Sync document of a Worksite holds this Worker as merged into.
pub(crate) fn merge_target(
    conn: &Connection,
    worksite_id: &str,
    worker_id: &str,
) -> Result<Option<String>> {
    let worker = document(conn, worksite_id)?.and_then(|held| held.extract_raw_worker(worker_id));
    Ok(worker.and_then(|worker| worker.merged_into))
}

/// The Sync document of a Worksite; none if it never synced.
fn document(conn: &Connection, worksite_id: &str) -> Result<Option<WorksiteCrdt>> {
    let synced = conn
        .prepare_cached("SELECT 1 FROM sync_worksite_state WHERE worksite_id = ?1")?
        .exists([worksite_id])?;
    synced.then(|| load_crdt(conn, worksite_id)).transpose()
}

/// Converts a read-model [`crate::assembly::Worker`] into a [`crate::service::WorkerUpdate`]
/// for emitting explicit CRDT worker mutations.
pub(crate) fn worker_to_update(worker: &crate::assembly::Worker) -> crate::service::WorkerUpdate {
    crate::service::WorkerUpdate {
        name: worker.name.clone(),
        email: worker.email.clone(),
        phone: worker.phone.clone(),
        assessment: worker.assessment.clone(),
        attributes: worker.attributes.clone(),
        agitations: worker.agitations.clone(),
        languages: worker.languages.clone(),
        relationships: worker.relationships.clone(),
        notes: worker.notes.clone(),
    }
}
