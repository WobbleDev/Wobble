//! Outbound explicit CRDT mutation capture hooks.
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
        crdt_blob: Vec<u8>,
        epoch_i64: i64,
        epoch_id_vec: Vec<u8>,
        epoch_keys_vec: Zeroizing<Vec<u8>>,
        enrollment_id: Vec<u8>,
    }
    let state: Option<ActiveCaptureState> = conn
        .query_row(
            "SELECT sync_mode, lifecycle_state, crdt_doc_blob, current_epoch, \
                    current_epoch_id, epoch_keys_blob, enrollment_id \
             FROM sync_worksite_state WHERE worksite_id = ?1",
            params![worksite_id],
            |r| {
                Ok(ActiveCaptureState {
                    mode_str: r.get(0)?,
                    lifecycle_str: r.get(1)?,
                    crdt_blob: r.get(2)?,
                    epoch_i64: r.get(3)?,
                    epoch_id_vec: r.get(4)?,
                    epoch_keys_vec: r.get::<_, Vec<u8>>(5).map(Zeroizing::new)?,
                    enrollment_id: r.get(6)?,
                })
            },
        )
        .optional()?;

    let Some(ActiveCaptureState {
        mode_str,
        lifecycle_str,
        crdt_blob,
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

    let crdt = WorksiteCrdt::from_bytes_with_peer_id(
        &crdt_blob,
        stable_peer_id(&identity.device_id, worksite_id, &enrollment_id),
    )?;
    let before_vv = crdt.oplog_vv();
    let before_parents = crdt.parents();
    mutate(&crdt)?;
    let chunks = crdt.export_delta_chunks(&before_vv, before_parents, MAX_DELTA_CRDT_BYTES)?;
    if chunks.is_empty() {
        return Ok(None);
    }

    let mut last = None;
    for chunk in chunks {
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

    conn.execute(
        "UPDATE sync_worksite_state SET crdt_doc_blob = ?1 WHERE worksite_id = ?2",
        params![crdt.export_full_snapshot()?, worksite_id],
    )?;

    Ok(last)
}

/// CRDT bytes per delta, leaving room under the envelope cap for parents and the signature.
const MAX_DELTA_CRDT_BYTES: usize = 1536 * 1024;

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

/// Whether edits to this Worksite are being captured, so a caller knows to read the state
/// its edit is about to change.
pub(crate) fn sync_active(conn: &Connection, worksite_id: &str) -> Result<bool> {
    let (mode, state) = crate::sync::lifecycle::worksite_sync_status(conn, worksite_id)?;

    Ok(mode.is_enabled()
        && matches!(
            state,
            LifecycleState::Active
                | LifecycleState::NeedsRelink
                | LifecycleState::PeerConflictHalted
        ))
}

/// Every Worker of the Worksite if edits are being captured, for diffing a bulk save.
pub(crate) fn workers_before(
    conn: &Connection,
    worksite: &crate::schema::Worksite,
) -> Result<Vec<crate::assembly::Worker>> {
    if !sync_active(conn, &worksite.id)? {
        return Ok(Vec::new());
    }
    crate::assembly::read_workers(conn, &Some(worksite.clone()))
}

/// Emits the fields one edit changed on one Worker, inside the caller's transaction.
pub(crate) fn capture_worker_change(
    tx: &Connection,
    worksite_id: &str,
    before: &crate::assembly::Worker,
    after: &crate::assembly::Worker,
) -> Result<()> {
    capture_worksite_mutation(tx, worksite_id, |crdt| {
        crdt.apply_worker_changes(
            &after.id,
            &worker_to_update(before),
            &worker_to_update(after),
        )?;
        crdt.replace_worker_relationships(&after.id, &before.relationships, &after.relationships)
    })?;
    Ok(())
}

/// The changes a bulk save made to Workers. Call inside [`capture_worksite_mutation`].
fn apply_worker_diffs(
    crdt: &WorksiteCrdt,
    before: &[crate::assembly::Worker],
    after: &[crate::assembly::Worker],
) -> Result<()> {
    let before: std::collections::HashMap<&str, &crate::assembly::Worker> =
        before.iter().map(|w| (w.id.as_str(), w)).collect();
    for worker in after {
        if let Some(prior) = before.get(worker.id.as_str()) {
            crdt.apply_worker_changes(
                &worker.id,
                &worker_to_update(prior),
                &worker_to_update(worker),
            )?;
        }
    }
    Ok(())
}

/// Emits the changes of a `PUT /api/attributes` save (both legacy and resolved) inside the
/// caller's active transaction, recording `mergedInto` pointers on folded answers.
pub(crate) fn capture_attributes_save(
    locale: &str,
    tx: &Connection,
    worksite: &crate::schema::Worksite,
    previous: &[crate::attribute_migration::PositionedWorkerAttributeDefinition],
    submitted: &[crate::attribute_migration::WorkerAttributeDefinition],
    workers_before: &[crate::assembly::Worker],
) -> Result<()> {
    if !sync_active(tx, &worksite.id)? {
        return Ok(());
    }
    let next =
        crate::attribute_persistence::get_stored_worker_attributes(tx, &Some(worksite.clone()))?;
    let merged_into_by_answer: BTreeMap<&str, &str> = submitted
        .iter()
        .flat_map(|def| def.options.iter())
        .filter_map(|opt| Some((opt.id.as_str(), opt.merged_into.as_deref()?)))
        .collect();
    let workers = crate::assembly::read_workers(tx, &Some(worksite.clone()))?;
    capture_worksite_mutation(tx, &worksite.id, |crdt| {
        crdt.set_locale(locale)?;
        crdt.apply_attributes_configuration(previous, &next)?;
        for (folded, target) in &merged_into_by_answer {
            crdt.delete_answer(folded, Some(target))?;
        }
        apply_worker_diffs(crdt, workers_before, &workers)
    })?;
    Ok(())
}

/// Emits the changes of `PUT /api/agitations` (including merges) inside `tx`.
pub(crate) fn capture_agitations_replace(
    tx: &Connection,
    worksite: &crate::schema::Worksite,
    previous: &[crate::agitation_persistence::Agitation],
    kept: &[crate::agitation_persistence::Agitation],
    merges: &[crate::agitation_persistence::AgitationMerge],
    workers_before: &[crate::assembly::Worker],
) -> Result<()> {
    if !sync_active(tx, &worksite.id)? {
        return Ok(());
    }
    let workers = crate::assembly::read_workers(tx, &Some(worksite.clone()))?;
    capture_worksite_mutation(tx, &worksite.id, |crdt| {
        for m in merges {
            crdt.record_fold("agitation_merges", &m.folded_id, &m.survivor_id)?;
        }
        for ag in kept {
            if !previous
                .iter()
                .any(|old| old.id == ag.id && old.text == ag.text)
            {
                crdt.upsert_agitation(&ag.id, &ag.text)?;
            }
        }
        for old in previous {
            if !kept.iter().any(|ag| ag.id == old.id) {
                crdt.delete_agitation(&old.id)?;
            }
        }
        apply_worker_diffs(crdt, workers_before, &workers)
    })?;
    Ok(())
}

/// Emits the changes of `PUT /api/languages` (including merges) inside `tx`.
pub(crate) fn capture_languages_replace(
    tx: &Connection,
    worksite: &crate::schema::Worksite,
    previous: &[crate::language_persistence::Language],
    kept: &[crate::language_persistence::Language],
    merges: &[crate::language_persistence::LanguageMerge],
    workers_before: &[crate::assembly::Worker],
) -> Result<()> {
    if !sync_active(tx, &worksite.id)? {
        return Ok(());
    }
    let workers = crate::assembly::read_workers(tx, &Some(worksite.clone()))?;
    capture_worksite_mutation(tx, &worksite.id, |crdt| {
        for m in merges {
            crdt.record_fold("language_merges", &m.folded_id, &m.survivor_id)?;
        }
        for lang in kept {
            if !previous
                .iter()
                .any(|old| old.id == lang.id && old.name == lang.name)
            {
                crdt.upsert_language(&lang.id, &lang.name)?;
            }
        }
        for old in previous {
            if !kept.iter().any(|lang| lang.id == old.id) {
                crdt.delete_language(&old.id)?;
            }
        }
        apply_worker_diffs(crdt, workers_before, &workers)
    })?;
    Ok(())
}
