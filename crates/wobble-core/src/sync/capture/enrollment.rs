//! Worksite sync enablement, join bootstrap, restore relink, and disablement.
use super::*;
use crate::sync::lifecycle::worksite_sync_status;

/// Returned when enabling sync on a Worksite.
#[derive(Debug, Clone)]
pub struct EnabledSyncInfo {
    pub worksite_id: String,
    pub mode: SyncMode,
    pub epoch: u64,
    pub epoch_id: [u8; 32],
    pub worksite_tag: [u8; 16],
    pub initial_envelope_id: [u8; 32],
    pub arti_hs_nickname: Option<String>,
}

/// A fresh random id for one enable, join or bootstrap of a Worksite on this device.
pub(super) fn new_enrollment_id() -> Result<[u8; 16]> {
    let mut id = [0u8; 16];
    getrandom::fill(&mut id)
        .map_err(|e| Error::Message(format!("OS randomness unavailable: {e}")))?;
    Ok(id)
}

/// A restored copy starts an independent group under a fresh Worksite ID. Move
/// all v29 dependents before discarding the disconnected shell, in one commit.
pub fn found_from_restore(
    db: &Db,
    ws: &str,
    mode: SyncMode,
    folder: Option<String>,
) -> Result<Option<String>> {
    crate::edits::exempt(db.conn(), crate::edits::Exempt::Restore, || {
        atomically(db.conn(), |conn| {
            if crate::sync::lifecycle::worksite_sync_status(conn, ws)?.1
                != LifecycleState::DisconnectedAfterRestore
            {
                return Ok(None);
            }
            let id = move_worksite(conn, ws)?;
            enable_in_transaction(conn, &id, mode, folder)?;
            Ok(Some(id))
        })
    })
}

/// Enables sync on a Worksite: seeds its Loro CRDT from SQLite, initializes epoch 1,
/// writes `sync_worksite_state`, and queues the initial encrypted snapshot into `sync_outbox`.
pub fn enable_worksite_sync(
    conn: &Connection,
    worksite_id: &str,
    mode: SyncMode,
    dropbox_shared_folder_id: Option<String>,
) -> Result<EnabledSyncInfo> {
    atomically(conn, |conn| {
        enable_in_transaction(conn, worksite_id, mode, dropbox_shared_folder_id)
    })
}

/// [`enable_worksite_sync`] for the live `Db`.
pub fn enable_worksite_sync_on_db(
    db: &Db,
    worksite_id: &str,
    mode: SyncMode,
    dropbox_shared_folder_id: Option<String>,
) -> Result<EnabledSyncInfo> {
    enable_worksite_sync(db.conn(), worksite_id, mode, dropbox_shared_folder_id)
}

fn enable_in_transaction(
    conn: &Connection,
    worksite_id: &str,
    mode: SyncMode,
    dropbox_shared_folder_id: Option<String>,
) -> Result<EnabledSyncInfo> {
    if !mode.is_enabled() {
        return Err(Error::coded(
            "sync_invalid_mode",
            "Cannot enable sync with mode 'off'.",
        ));
    }
    // A paused enrollment still captures edits, but can be explicitly re-founded.
    let (previous, life) = crate::sync::lifecycle::worksite_sync_status(conn, worksite_id)?;
    guard_edits(Some(life))?;
    if previous.is_enabled() && life == LifecycleState::Active {
        return Err(Error::coded(
            "sync_already_active",
            "Disable sync before founding another group.",
        ));
    }
    let identity = load_or_create_device_identity(conn)?;
    let enrollment_id = new_enrollment_id()?;
    let crdt = WorksiteCrdt::seed_from_sqlite_as(
        conn,
        worksite_id,
        stable_peer_id(&identity.device_id, worksite_id, &enrollment_id),
    )?;
    let full_crdt = crdt.export_full_snapshot()?;

    let epoch: u64 = 1;
    let epoch_key = EpochKey::generate()?;
    let worksite_tag = epoch_key.worksite_tag();
    let mut genesis_hasher = blake3::Hasher::new();
    genesis_hasher.update(b"wobble-genesis-epoch-v1");
    genesis_hasher.update(worksite_id.as_bytes());
    genesis_hasher.update(&worksite_tag);
    let epoch_id = *genesis_hasher.finalize().as_bytes();

    let (arti_hs_nickname, arti_onion_sk, arti_client_auth_sk, arti_client_auth_pk) =
        if mode == SyncMode::DirectArti {
            let nick = generate_opaque_hs_nickname()?;
            let onion_sk = random_32()?;
            let ca_sk = random_32()?;
            let x_sk = x25519_dalek::StaticSecret::from(*ca_sk);
            let ca_pk = x25519_dalek::PublicKey::from(&x_sk).to_bytes();
            (Some(nick), Some(onion_sk), Some(ca_sk), Some(ca_pk))
        } else {
            (None, None, None, None)
        };

    let account = if mode == SyncMode::AlwaysAvailableDropbox {
        load_dropbox_account(conn)?.map(|a| a.account_id)
    } else {
        None
    };
    let peer = identity.peer_record(
        account,
        arti_onion_sk.as_deref().map(onion_address),
        arti_client_auth_pk,
    );
    let registry = MemberRegistry::with_peer(peer);
    let mut key_store = EpochKeyStore::default();
    key_store.epochs.insert(
        epoch,
        StoredEpochEntry {
            epoch_id,
            epoch_key: Zeroizing::new(*epoch_key.as_bytes()),
            registry: registry.clone(),
            parents: Vec::new(),
        },
    );
    let epoch_keys_blob = key_store.encode()?;
    let registry_blob = postcard::to_allocvec(&registry)
        .map_err(|e| Error::Message(format!("Failed to encode member_registry: {e}")))?;

    let (_, serialized_snapshot, initial_envelope_id) = DataEnvelope::seal(
        DataEnvelopeKind::Snapshot,
        epoch,
        epoch_id,
        &epoch_key,
        &identity,
        worksite_id,
        Vec::new(),
        full_crdt.clone(),
    )?;

    reset_worksite_sync_rows(conn, worksite_id)?;
    conn.execute(
        "INSERT INTO sync_worksite_state ( \
           worksite_id, sync_mode, lifecycle_state, crdt_doc_blob, current_epoch, \
           current_epoch_id, epoch_keys_blob, member_registry_blob, \
           dropbox_shared_folder_id, arti_hs_nickname, arti_onion_secret_key, \
           arti_client_auth_secret_key, enrollment_id \
         ) VALUES (?1, ?2, 'active', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            worksite_id,
            mode.as_str(),
            full_crdt,
            epoch as i64,
            epoch_id.as_slice(),
            epoch_keys_blob.as_slice(),
            registry_blob,
            dropbox_shared_folder_id,
            arti_hs_nickname,
            arti_onion_sk.as_ref().map(|k| k.as_slice()),
            arti_client_auth_sk.as_ref().map(|k| k.as_slice()),
            enrollment_id.as_slice(),
        ],
    )?;

    conn.execute(
        "INSERT OR REPLACE INTO sync_outbox \
           (envelope_id, worksite_id, envelope_bytes, pending_transports) \
         VALUES (?1, ?2, ?3, ?4)",
        params![
            initial_envelope_id.as_slice(),
            worksite_id,
            serialized_snapshot,
            pending_transports_json(mode),
        ],
    )?;

    record_seen(conn, worksite_id, &initial_envelope_id)?;
    Ok(EnabledSyncInfo {
        worksite_id: worksite_id.to_owned(),
        mode,
        epoch,
        epoch_id,
        worksite_tag,
        initial_envelope_id,
        arti_hs_nickname,
    })
}

/// The joiner's Arti keys, generated before its `JoinRequest` so that the public halves are
/// already in the member registry.
pub struct EnrolledArtiKeys {
    pub client_auth_secret_key: Zeroizing<[u8; 32]>,
    pub onion_secret_key: Option<Zeroizing<[u8; 32]>>,
}

/// Initializes a joining peer's local `sync_worksite_state` from an approved epoch + snapshot.
/// The Worksite must not exist on this device yet.
#[allow(clippy::too_many_arguments)]
pub fn bootstrap_joined_worksite(
    conn: &Connection,
    worksite_id: &str,
    mode: SyncMode,
    epoch: u64,
    epoch_id: [u8; 32],
    epoch_key: &EpochKey,
    registry: &MemberRegistry,
    crdt_snapshot: &[u8],
    dropbox_shared_folder_id: Option<String>,
    arti_keys: Option<&EnrolledArtiKeys>,
) -> Result<()> {
    atomically(conn, |conn| {
        bootstrap_in_transaction(
            conn,
            worksite_id,
            mode,
            epoch,
            epoch_id,
            epoch_key,
            registry,
            crdt_snapshot,
            dropbox_shared_folder_id,
            arti_keys,
            false,
        )
    })
}

/// [`bootstrap_joined_worksite`] for the live `Db`; drops any in-memory merge undo snapshot.
#[allow(clippy::too_many_arguments)]
pub fn bootstrap_joined_worksite_on_db(
    db: &Db,
    worksite_id: &str,
    mode: SyncMode,
    epoch: u64,
    epoch_id: [u8; 32],
    epoch_key: &EpochKey,
    registry: &MemberRegistry,
    crdt_snapshot: &[u8],
    dropbox_shared_folder_id: Option<String>,
    arti_keys: Option<&EnrolledArtiKeys>,
) -> Result<()> {
    bootstrap_joined_worksite(
        db.conn(),
        worksite_id,
        mode,
        epoch,
        epoch_id,
        epoch_key,
        registry,
        crdt_snapshot,
        dropbox_shared_folder_id,
        arti_keys,
    )?;
    Ok(())
}

/// Refuses keys that do not match what the registry enrolled for this device, and refuses to
/// mint replacements for an enrolled key that was not handed over.
fn check_enrolled_arti_keys(
    conn: &Connection,
    mode: SyncMode,
    registry: &MemberRegistry,
    arti_keys: Option<&EnrolledArtiKeys>,
) -> Result<()> {
    if mode != SyncMode::DirectArti {
        return Ok(());
    }
    let Some(enrolled) = load_device_identity(conn)?
        .and_then(|identity| registry.active_peer(&identity.device_id).cloned())
        .and_then(|peer| peer.arti_client_auth_public_key)
    else {
        return Ok(());
    };
    let supplied = arti_keys.map(|keys| {
        x25519_dalek::PublicKey::from(&x25519_dalek::StaticSecret::from(
            *keys.client_auth_secret_key,
        ))
        .to_bytes()
    });
    if supplied != Some(enrolled) {
        return Err(Error::coded(
            "sync_arti_key_mismatch",
            "The Arti client key enrolled for this device was not supplied.",
        ));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn bootstrap_in_transaction(
    conn: &Connection,
    worksite_id: &str,
    mode: SyncMode,
    epoch: u64,
    epoch_id: [u8; 32],
    epoch_key: &EpochKey,
    registry: &MemberRegistry,
    crdt_snapshot: &[u8],
    dropbox_shared_folder_id: Option<String>,
    arti_keys: Option<&EnrolledArtiKeys>,
    replace: bool,
) -> Result<()> {
    crate::edits::exempt(conn, crate::edits::Exempt::SyncApply, || {
        bootstrap_in_transaction_inner(
            conn,
            worksite_id,
            mode,
            epoch,
            epoch_id,
            epoch_key,
            registry,
            crdt_snapshot,
            dropbox_shared_folder_id,
            arti_keys,
            replace,
        )
    })
}

#[allow(clippy::too_many_arguments)]
fn bootstrap_in_transaction_inner(
    conn: &Connection,
    worksite_id: &str,
    mode: SyncMode,
    epoch: u64,
    epoch_id: [u8; 32],
    epoch_key: &EpochKey,
    registry: &MemberRegistry,
    crdt_snapshot: &[u8],
    dropbox_shared_folder_id: Option<String>,
    arti_keys: Option<&EnrolledArtiKeys>,
    replace: bool,
) -> Result<()> {
    if !mode.is_enabled() {
        return Err(Error::coded(
            "sync_invalid_mode",
            "Cannot join a Worksite with sync mode 'off'.",
        ));
    }
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM worksites WHERE id = ?1",
            params![worksite_id],
            |r| r.get(0),
        )
        .optional()?;
    if exists.is_some() && !replace {
        return Err(Error::coded(
            "sync_worksite_exists",
            "This Worksite already exists on this device.",
        ));
    }
    check_enrolled_arti_keys(conn, mode, registry, arti_keys)?;
    let crdt = WorksiteCrdt::from_bytes(crdt_snapshot)?;
    let canonical = canonicalize(&crdt.extract_raw_state()?);

    // Ensure the worksites row exists before projecting into it.
    conn.execute(
        "INSERT INTO worksites (id, name, committee_goal) VALUES (?1, ?2, ?3) ON CONFLICT(id) DO NOTHING",
        params![worksite_id, canonical.name, canonical.committee_goal],
    )?;
    if !foreign_ids(conn, worksite_id, &canonical)?.is_empty() {
        return Err(Error::coded(
            "sync_id_collision",
            "This Worksite reuses ids that another Worksite on this device already holds.",
        ));
    }
    project_to_sqlite(conn, worksite_id, &canonical)?;

    let mut key_store = EpochKeyStore::default();
    key_store.epochs.insert(
        epoch,
        StoredEpochEntry {
            epoch_id,
            epoch_key: Zeroizing::new(*epoch_key.as_bytes()),
            registry: registry.clone(),
            parents: Vec::new(),
        },
    );
    let epoch_keys_blob = key_store.encode()?;
    let registry_blob = postcard::to_allocvec(registry)
        .map_err(|e| Error::Message(format!("Failed to encode member_registry: {e}")))?;
    let full_crdt = crdt.export_full_snapshot()?;

    let arti = mode == SyncMode::DirectArti;
    let arti_hs_nickname = arti.then(generate_opaque_hs_nickname).transpose()?;
    let arti_onion_sk = match arti_keys.and_then(|keys| keys.onion_secret_key.clone()) {
        Some(key) => Some(key),
        None => arti.then(random_32).transpose()?,
    };
    let arti_client_auth_sk = match arti_keys {
        Some(keys) => Some(keys.client_auth_secret_key.clone()),
        None => arti.then(random_32).transpose()?,
    };

    reset_worksite_sync_rows(conn, worksite_id)?;
    conn.execute(
        "INSERT INTO sync_worksite_state ( \
           worksite_id, sync_mode, lifecycle_state, crdt_doc_blob, current_epoch, \
           current_epoch_id, epoch_keys_blob, member_registry_blob, \
           dropbox_shared_folder_id, arti_hs_nickname, arti_onion_secret_key, \
           arti_client_auth_secret_key, enrollment_id \
         ) VALUES (?1, ?2, 'active', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            worksite_id,
            mode.as_str(),
            full_crdt,
            epoch as i64,
            epoch_id.as_slice(),
            epoch_keys_blob.as_slice(),
            registry_blob,
            dropbox_shared_folder_id,
            arti_hs_nickname,
            arti_onion_sk.as_ref().map(|k| k.as_slice()),
            arti_client_auth_sk.as_ref().map(|k| k.as_slice()),
            new_enrollment_id()?.as_slice(),
        ],
    )?;

    Ok(())
}

pub(super) fn move_worksite(conn: &Connection, ws: &str) -> Result<String> {
    crate::edits::exempt(conn, crate::edits::Exempt::SyncApply, || {
        let id = crate::id::random_id();
        conn.execute("INSERT INTO worksites(id,name,committee_goal) SELECT ?1,name,committee_goal FROM worksites WHERE id=?2",[id.as_str(),ws])?;
        for table in [
            "workers",
            "worker_attributes",
            "agitations",
            "languages",
            "worker_drafts",
            "saved_views",
        ] {
            conn.execute(
                &format!("UPDATE {table} SET worksite_id=?1 WHERE worksite_id=?2"),
                [id.as_str(), ws],
            )?;
        }
        conn.execute(
            "UPDATE app_settings SET key=?1 WHERE key=?2",
            [
                crate::abbreviation_revision::revision_key(&id),
                crate::abbreviation_revision::revision_key(ws),
            ],
        )?;
        conn.execute("DELETE FROM worksites WHERE id=?1", [ws])?;
        Ok(id)
    })
}

pub fn disable_worksite_sync_on_db(db: &Db, ws: &str) -> Result<bool> {
    atomically(db.conn(), |conn| {
        reset_worksite_sync_rows(conn, ws)?;
        Ok(list_synced_worksites(conn)?
            .iter()
            .any(|w| w.mode == SyncMode::DirectArti))
    })
}

pub fn join_from_approval_on_db(
    db: &Db,
    ticket: &Invite,
    request: &JoinRequest,
    approval: &JoinApproval,
    arti: Option<&EnrolledArtiKeys>,
) -> Result<()> {
    install_approval(db, ticket, request, approval, arti, false)
}
pub fn relink_restored_worksite_on_db(
    db: &Db,
    ticket: &Invite,
    request: &JoinRequest,
    approval: &JoinApproval,
    arti: Option<&EnrolledArtiKeys>,
) -> Result<()> {
    crate::edits::exempt(db.conn(), crate::edits::Exempt::Restore, || {
        install_approval(db, ticket, request, approval, arti, true)
    })
}
fn install_approval(
    db: &Db,
    ticket: &Invite,
    request: &JoinRequest,
    approval: &JoinApproval,
    arti: Option<&EnrolledArtiKeys>,
    replace: bool,
) -> Result<()> {
    atomically(db.conn(), |conn| {
        let p = &approval.payload;
        let ws = &p.worksite_id;
        if replace && conn.query_row("SELECT EXISTS(SELECT 1 FROM sync_join_attempts WHERE invite_id=?1 AND replace_worksite IS NOT ?2)",params![ticket.invite_id,ws],|r|r.get::<_,bool>(0))?{
            return Err(bad_ticket())
        }
        if replace && worksite_sync_status(conn, ws)?.1 != LifecycleState::DisconnectedAfterRestore
        {
            return Err(Error::coded(
                "sync_not_restored",
                "Only a disconnected restore can be replaced.",
            ));
        }
        request.verify(&ticket.worksite_tag, &ticket.bootstrap_secret)?;
        let opened = approval.verify_and_unwrap(
            &ticket.inviter_ed25519_pk,
            &ticket.worksite_tag,
            &request.joiner_nonce,
            &ticket.bootstrap_secret,
            &device(conn)?,
        )?;
        if opened.registry.active_peer(&p.joiner_device_id) != Some(&request.peer_record())
            || ticket.epoch.checked_add(1) != Some(p.epoch)
        {
            return Err(bad_ticket());
        }
        let (header, body, hash) = DataEnvelope::open(
            &p.encrypted_snapshot,
            ws,
            p.epoch,
            &p.epoch_id,
            &opened.epoch_key,
            &opened.registry,
        )?;
        if body.author_device_id != p.approver_device_id {
            return Err(bad_ticket());
        }
        snapshot(&body, header.kind)?;
        let folder = if ticket.mode == SyncMode::AlwaysAvailableDropbox {
            ticket.endpoint.clone()
        } else {
            None
        };
        bootstrap_in_transaction(
            conn,
            ws,
            ticket.mode,
            p.epoch,
            p.epoch_id,
            &opened.epoch_key,
            &opened.registry,
            &body.crdt_bytes,
            folder,
            arti,
            replace,
        )?;
        record_seen(conn, ws, &hash)
    })?;
    Ok(())
}
