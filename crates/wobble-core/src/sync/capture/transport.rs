//! Synchronous transport boundary. Callers supply the host's existing connection.
use super::*;
use crate::sync::{
    crypto::{decode_canonical, KEY_ROTATION_MAGIC},
    lifecycle::worksite_sync_status,
};

pub struct DropboxAccount {
    pub account_id: String,
    pub refresh_token: Zeroizing<String>,
    pub email: Option<String>,
}
pub fn save_dropbox_account(conn: &Connection, account: &DropboxAccount) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO sync_dropbox_account(id,account_id,refresh_token,email) VALUES(1,?1,?2,?3)",
        params![account.account_id, account.refresh_token.as_str(), account.email],
    )?;
    Ok(())
}
pub fn load_dropbox_account(conn: &Connection) -> Result<Option<DropboxAccount>> {
    Ok(conn
        .query_row(
            "SELECT account_id,refresh_token,email FROM sync_dropbox_account WHERE id=1",
            [],
            |r| {
                Ok(DropboxAccount {
                    account_id: r.get(0)?,
                    refresh_token: Zeroizing::new(r.get(1)?),
                    email: r.get(2)?,
                })
            },
        )
        .optional()?)
}
pub fn clear_dropbox_account(conn: &Connection) -> Result<()> {
    conn.execute("DELETE FROM sync_dropbox_account", [])?;
    Ok(())
}
pub(super) fn folder(conn: &Connection, ws: &str) -> Result<Option<String>> {
    Ok(conn.query_row(
        "SELECT dropbox_shared_folder_id FROM sync_worksite_state WHERE worksite_id=?1",
        [ws],
        |r| r.get(0),
    )?)
}
pub fn update_dropbox_sync_metadata(
    conn: &Connection,
    ws: &str,
    folder: Option<&str>,
    cursor: Option<&str>,
) -> Result<()> {
    require_active(conn, ws)?;
    if conn.execute("UPDATE sync_worksite_state SET dropbox_shared_folder_id=?2,dropbox_cursor=?3 WHERE worksite_id=?1 AND sync_mode='always_available_dropbox'",params![ws,folder,cursor])?!=1{
        return Err(Error::coded("sync_invalid_mode","Dropbox is off."));
    }
    Ok(())
}
/// Marks the moment this device completed a successful sync round for a Worksite.
pub fn record_last_synced(conn: &Connection, ws: &str) -> Result<()> {
    conn.execute(
        "UPDATE sync_worksite_state SET last_synced_at = unixepoch() WHERE worksite_id = ?1",
        [ws],
    )?;
    Ok(())
}

#[derive(Clone)]
pub struct SyncedWorksite {
    pub worksite_id: String,
    pub mode: SyncMode,
    pub epoch: u64,
    pub dropbox_shared_folder_id: Option<String>,
    pub dropbox_cursor: Option<String>,
}
/// Only active opt-ins can start a worker.
pub fn list_synced_worksites(conn: &Connection) -> Result<Vec<SyncedWorksite>> {
    let mut stmt=conn.prepare("SELECT worksite_id,sync_mode,current_epoch,dropbox_shared_folder_id,dropbox_cursor FROM sync_worksite_state WHERE sync_mode!='off' AND lifecycle_state='active' ORDER BY worksite_id")?;
    let rows = stmt.query_map([], |r| {
        Ok(SyncedWorksite {
            worksite_id: r.get(0)?,
            mode: SyncMode::parse(&r.get::<_, String>(1)?).ok_or(rusqlite::Error::InvalidQuery)?,
            epoch: r.get::<_, i64>(2)? as u64,
            dropbox_shared_folder_id: r.get(3)?,
            dropbox_cursor: r.get(4)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub struct OutboxEntry {
    pub envelope_id: [u8; 32],
    pub bytes: Vec<u8>,
    pub retry_count: u32,
    pub next_retry_at: Option<i64>,
}
/// Unix seconds. A bounded page, with rotations ahead of data.
pub fn list_pending_outbox(conn: &Connection, ws: &str, limit: u32) -> Result<Vec<OutboxEntry>> {
    let mut stmt=conn.prepare("SELECT envelope_id,envelope_bytes,retry_count,CAST(next_retry_at AS INTEGER) FROM sync_outbox WHERE worksite_id=?1 ORDER BY substr(envelope_bytes,1,4)=X'57424C4B' DESC,rowid LIMIT ?2")?;
    let rows = stmt.query_map(params![ws, limit.min(64)], |r| {
        Ok(OutboxEntry {
            envelope_id: r.get(0)?,
            bytes: r.get(1)?,
            retry_count: r.get(2)?,
            next_retry_at: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
pub fn mark_outbox_delivered(conn: &Connection, ws: &str, id: &[u8; 32]) -> Result<()> {
    atomically(conn, |conn| {
        let bytes: Option<Vec<u8>> = conn
            .query_row(
                "SELECT envelope_bytes FROM sync_outbox WHERE worksite_id=?1 AND envelope_id=?2",
                params![ws, id],
                |r| r.get(0),
            )
            .optional()?;
        if bytes.is_some() {
            conn.execute("INSERT INTO sync_delivery(worksite_id,uploaded_at) VALUES(?1,unixepoch()) ON CONFLICT(worksite_id) DO UPDATE SET uploaded_at=excluded.uploaded_at",[ws])?;
        }
        if bytes.is_some_and(|bytes| {
            DataEnvelope::decode(&bytes).is_ok_and(|env| env.header.kind == DataEnvelopeKind::Delta)
        }) {
            conn.execute("UPDATE sync_envelopes_seen SET delta_for_gc=1 WHERE worksite_id=?1 AND envelope_id=?2",params![ws,id])?;
        }
        conn.execute(
            "DELETE FROM sync_outbox WHERE worksite_id=?1 AND envelope_id=?2",
            params![ws, id],
        )?;
        Ok(())
    })
}
pub fn record_outbox_retry(
    conn: &Connection,
    ws: &str,
    id: &[u8; 32],
    retry_at: i64,
) -> Result<()> {
    conn.execute("UPDATE sync_outbox SET retry_count=retry_count+1,next_retry_at=?3 WHERE worksite_id=?1 AND envelope_id=?2",params![ws,id,retry_at])?;
    Ok(())
}
pub(super) fn record_seen(conn: &Connection, ws: &str, id: &[u8; 32]) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO sync_envelopes_seen(worksite_id,envelope_id) VALUES(?1,?2)",
        params![ws, id],
    )?;
    Ok(())
}
pub fn envelope_seen(conn: &Connection, ws: &str, id: &[u8; 32]) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_envelopes_seen WHERE worksite_id=?1 AND envelope_id=?2)",
        params![ws, id],
        |r| r.get(0),
    )?)
}
pub(super) fn guard_edits(state: Option<LifecycleState>) -> Result<()> {
    if state == Some(LifecycleState::PeerConflictHalted) {
        return Err(Error::coded(
            "sync_worksite_not_active",
            "Resolve the peer conflict before editing.",
        ));
    }
    Ok(())
}
pub(super) fn device(conn: &Connection) -> Result<DeviceIdentity> {
    load_device_identity(conn)?
        .ok_or_else(|| Error::coded("sync_missing_identity", "No device identity."))
}
pub(super) mod ticket_secret {
    use super::*;
    pub fn serialize<S: serde::Serializer>(
        secret: &BootstrapSecret,
        s: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        secret.as_bytes().serialize(s)
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        d: D,
    ) -> std::result::Result<BootstrapSecret, D::Error> {
        Ok(BootstrapSecret::from_bytes(<[u8; 32]>::deserialize(d)?))
    }
}
impl Invite {
    pub fn encode(&self) -> Result<Zeroizing<String>> {
        use std::fmt::Write;
        let bytes = Zeroizing::new(postcard::to_allocvec(self).map_err(|_| bad_ticket())?);
        let mut ticket = Zeroizing::new(String::with_capacity(16 + 2 * bytes.len()));
        ticket.push_str("wobble-invite://");
        for b in bytes.iter() {
            write!(ticket, "{b:02x}").map_err(|_| bad_ticket())?;
        }
        Ok(ticket)
    }
    pub fn decode(ticket: &str) -> Result<Self> {
        let hex = ticket
            .strip_prefix("wobble-invite://")
            .ok_or_else(bad_ticket)?;
        if hex.len() > 8192
            || !hex.len().is_multiple_of(2)
            || !hex
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return Err(bad_ticket());
        }
        let mut bytes = Zeroizing::new(Vec::with_capacity(hex.len() / 2));
        for i in (0..hex.len()).step_by(2) {
            bytes.push(u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| bad_ticket())?);
        }
        decode_canonical(&bytes)
    }
    pub fn check_submission(&self, now: i64) -> Result<()> {
        if now >= self.submit_by {
            return Err(Error::coded(
                "sync_invite_expired",
                "Request a fresh invite.",
            ));
        }
        Ok(())
    }
}
fn bad_ticket() -> Error {
    Error::coded("sync_invalid_ticket", "Invalid invite.")
}
pub fn cancel_join_invite(conn: &Connection, ws: &str, id: &[u8; 16]) -> Result<bool> {
    Ok(conn.execute(
        "DELETE FROM sync_pending_invites WHERE worksite_id=?1 AND invite_id=?2",
        params![ws, id],
    )? == 1)
}

impl RotationContext<'_> {
    pub(super) fn self_revoked(&self) -> Result<ApplyRotationOutcome> {
        self.conn.execute("UPDATE sync_worksite_state SET lifecycle_state='revoked',dropbox_cursor=NULL WHERE worksite_id=?1",[self.worksite_id])?;
        for table in [
            "sync_outbox",
            "sync_pending_approvals",
            "sync_pending_invites",
            "sync_pending_envelopes",
        ] {
            self.conn.execute(
                &format!("DELETE FROM {table} WHERE worksite_id=?1"),
                [self.worksite_id],
            )?;
        }
        Ok(ApplyRotationOutcome::SelfRevoked)
    }

    /// Drop revoked peers (and self) from Direct Sync outbox rows on rotation so
    /// envelopes waiting only on a revoked device do not stick `pending` forever.
    pub(super) fn prune_direct_outbox(&self, registry: &MemberRegistry) -> Result<()> {
        let mut stmt = self
            .conn
            .prepare("SELECT rowid, pending_transports FROM sync_outbox WHERE worksite_id = ?1")?;
        let rows: Vec<(i64, String)> = stmt
            .query_map([self.worksite_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (rowid, raw) in rows {
            let mut pending: Vec<String> = serde_json::from_str(&raw).map_err(|_| {
                Error::coded("sync_invalid_direct", "Invalid direct outbox transports.")
            })?;
            if pending == ["arti"] {
                pending = registry
                    .active_peers
                    .keys()
                    .filter(|id| id.as_str() != self.identity.device_id)
                    .map(|id| format!("device:{id}"))
                    .collect();
            } else {
                pending.retain(|item| {
                    item.strip_prefix("device:").is_some_and(|id| {
                        id != self.identity.device_id && registry.active_peer(id).is_some()
                    })
                });
            }
            if pending.is_empty() {
                self.conn
                    .execute("DELETE FROM sync_outbox WHERE rowid = ?1", [rowid])?;
            } else {
                self.conn.execute(
                    "UPDATE sync_outbox SET pending_transports = ?1 WHERE rowid = ?2",
                    params![serde_json::to_string(&pending)?, rowid],
                )?;
            }
        }
        Ok(())
    }

    /// Update rows in place, preserving causal order. Never reinterpret a signed rotation.
    pub(super) fn reseal_pending(&self, next: &OpenedKeyRotation) -> Result<()> {
        let mut stmt=self.conn.prepare("SELECT rowid,envelope_bytes FROM sync_outbox WHERE worksite_id=?1 AND substr(envelope_bytes,1,4)!=?2 ORDER BY rowid")?;
        let mut rows = stmt.query(params![self.worksite_id, KEY_ROTATION_MAGIC])?;
        while let Some(row) = rows.next()? {
            let bytes: Vec<u8> = row.get(1)?;
            let header = DataEnvelope::decode(&bytes)?.header;
            let entry = self.entry(header.epoch)?;
            let (_, body, _) = DataEnvelope::open(
                &bytes,
                self.worksite_id,
                header.epoch,
                &entry.epoch_id,
                &EpochKey::from_bytes(*entry.epoch_key),
                &entry.registry,
            )?;
            if body.author_device_id != self.identity.device_id {
                return Err(Error::coded(
                    "sync_unauthorized_author",
                    "Outbox author mismatch.",
                ));
            }
            let (_, sealed, id) = DataEnvelope::seal(
                header.kind,
                next.payload.new_epoch,
                next.epoch_id,
                &next.new_epoch_key,
                &self.identity,
                self.worksite_id,
                body.parents,
                body.crdt_bytes,
            )?;
            self.conn.execute("UPDATE sync_outbox SET envelope_id=?1,envelope_bytes=?2,retry_count=0,next_retry_at=NULL WHERE rowid=?3",params![id,sealed,row.get::<_,i64>(0)?])?;
            record_seen(self.conn, self.worksite_id, &id)?;
        }
        Ok(())
    }
}

pub(super) fn rotate(
    conn: &Connection,
    ws: &str,
    registry: &MemberRegistry,
    revoked: &[String],
    folder: Option<String>,
    key: &EpochKey,
) -> Result<Vec<u8>> {
    let (mode, _) = worksite_sync_status(conn, ws)?;
    let (epoch, id, _, _) = load_current_epoch_material(conn, ws)?;
    let (_, bytes, new_id) = KeyRotationEnvelope::seal(
        ws,
        epoch,
        vec![id],
        epoch + 1,
        &device(conn)?,
        key,
        registry,
        revoked,
        load_crdt(conn, ws)?.oplog_vv().encode(),
        folder,
    )?;
    if !matches!(
        apply_remote_key_rotation(conn, ws, &bytes)?,
        ApplyRotationOutcome::Advanced { .. }
    ) {
        return Err(Error::coded(
            "sync_stale_rotation",
            "Could not advance epoch.",
        ));
    }
    let local_id = device(conn)?.device_id;
    let transports = if mode == SyncMode::DirectArti {
        let recipients: Vec<String> = registry
            .active_peers
            .keys()
            .filter(|id| id.as_str() != local_id)
            .map(|id| format!("device:{id}"))
            .collect();
        if recipients.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&recipients)?)
        }
    } else {
        Some(pending_transports_json(mode).to_owned())
    };
    if let Some(transports) = transports {
        conn.execute("INSERT INTO sync_outbox(envelope_id,worksite_id,envelope_bytes,pending_transports) VALUES(?1,?2,?3,?4)",params![new_id,ws,bytes,transports])?;
    }
    Ok(bytes)
}
/// Reserve the key before creating the tag-named folder. Reject stale ACL plans.
pub fn revoke_peer_with_key_on_db(
    db: &Db,
    ws: &str,
    peer: &str,
    new_folder: Option<String>,
    expected_head: [u8; 32],
    key: &EpochKey,
) -> Result<Vec<u8>> {
    let bytes = atomically(db.conn(), |conn| {
        require_active(conn, ws)?;
        let (_, head, old, mut registry) = load_current_epoch_material(conn, ws)?;
        if head != expected_head || old.as_bytes() == key.as_bytes() {
            return Err(Error::coded("sync_stale_rotation", "Refresh membership."));
        }
        if peer == device(conn)?.device_id || registry.active_peer(peer).is_none() {
            return Err(Error::coded(
                "sync_invalid_peer",
                "Select another active device.",
            ));
        }
        if worksite_sync_status(conn, ws)?.0 == SyncMode::DirectArti {
            let seed = random_32()?;
            let me = device(conn)?.device_id;
            registry
                .active_peers
                .get_mut(&me)
                .ok_or_else(bad_ticket)?
                .arti_onion_address = Some(onion_address(&seed));
            conn.execute(
                "UPDATE sync_worksite_state SET arti_onion_secret_key=?2,arti_hs_nickname=?3 WHERE worksite_id=?1",
                params![ws, seed.as_slice(),generate_opaque_hs_nickname()?],
            )?;
        }
        registry.revoke_peer(peer);
        registry
            .cutoffs
            .insert(peer.into(), load_crdt(conn, ws)?.oplog_vv().encode());
        rotate(
            conn,
            ws,
            &registry,
            &[peer.to_string()],
            new_folder.or(folder(conn, ws)?),
            key,
        )
    })?;
    db.set_merge_snapshot(None);
    Ok(bytes)
}
pub fn revoke_peer_and_rotate_on_db(
    db: &Db,
    ws: &str,
    peer: &str,
    new_folder: Option<String>,
) -> Result<Vec<u8>> {
    let (_, head, _, _) = load_current_epoch_material(db.conn(), ws)?;
    revoke_peer_with_key_on_db(db, ws, peer, new_folder, head, &EpochKey::generate()?)
}
pub fn disable_worksite_sync_on_db(db: &Db, ws: &str) -> Result<bool> {
    atomically(db.conn(), |conn| {
        reset_worksite_sync_rows(conn, ws)?;
        Ok(list_synced_worksites(conn)?
            .iter()
            .any(|w| w.mode == SyncMode::DirectArti))
    })
}
pub fn seal_snapshot(conn: &Connection, ws: &str) -> Result<Vec<u8>> {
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
        vec![],
        snapshot,
    )?;
    record_seen(conn, ws, &hash)?;
    Ok(bytes)
}

fn snapshot(body: &InnerBody, kind: DataEnvelopeKind) -> Result<WorksiteCrdt> {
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
        require_active(conn, ws)?;
        let hash = *blake3::hash(bytes).as_bytes();
        if envelope_seen(conn, ws, &hash)? {
            note_snapshot(conn, ws, &hash)?;
            return Ok(ApplyDataOutcome::Duplicate);
        }
        let (epoch, id, key, registry) = load_current_epoch_material(conn, ws)?;
        let (header, body, _) = DataEnvelope::open(bytes, ws, epoch, &id, &key, &registry)?;
        let author = body.author_device_id.clone();
        let incoming = snapshot(&body, header.kind)?;
        let local = load_crdt(conn, ws)?;
        let ours = local.oplog_vv();
        let theirs = incoming.oplog_vv();
        if !covers_vv(&ours, &theirs) {
            // Preserve concurrent offline edits. Refuse replacement if shallow history
            // makes it impossible to prove the result covers both replicas.
            if !covers_vv(&theirs, &ours) {
                incoming.import_bytes(&local.export_delta_since(&theirs)?)?;
                if !covers_vv(&incoming.oplog_vv(), &ours) {
                    return Err(Error::coded("sync_needs_snapshot", "Unmerged local edits."));
                }
            }
            project_to_sqlite(conn, ws, &canonicalize(&incoming.extract_raw_state()?))?;
            conn.execute(
                "UPDATE sync_worksite_state SET crdt_doc_blob=?2 WHERE worksite_id=?1",
                params![ws, incoming.export_full_snapshot()?],
            )?;
        }
        record_seen(conn, ws, &hash)?;
        note_snapshot(conn, ws, &hash)?;
        record_peer_activity(conn, ws, &author)?;
        drain_pending(conn, ws)?;
        Ok(ApplyDataOutcome::AppliedFull { envelope_id: hash })
    })?;
    db.set_merge_snapshot(None);
    Ok(outcome)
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
    install_approval(db, ticket, request, approval, arti, true)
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
    db.set_merge_snapshot(None);
    Ok(())
}

pub enum ConflictResolution {
    Adopt([u8; 32]),
    LocalOnly,
}
pub fn resolve_peer_conflict_on_db(db: &Db, ws: &str, choice: ConflictResolution) -> Result<()> {
    atomically(db.conn(), |conn| {
        let (mode, state) = worksite_sync_status(conn, ws)?;
        if state != LifecycleState::PeerConflictHalted {
            return Err(Error::coded("sync_no_conflict", "No pending conflict."));
        }
        let ConflictResolution::Adopt(id) = choice else {
            return reset_worksite_sync_rows(conn, ws);
        };
        // A verified merged head can be retained without rewinding or opening it
        // as a single-parent branch.
        if load_current_epoch_material(conn, ws)?.1 == id {
            conn.execute("UPDATE sync_worksite_state SET lifecycle_state='active',dropbox_cursor=NULL WHERE worksite_id=?1",[ws])?;
            return Ok(());
        }
        let bytes: Vec<u8> = conn.query_row(
            "SELECT envelope_bytes FROM sync_key_rotations WHERE worksite_id=?1 AND epoch_id=?2",
            params![ws, id],
            |r| r.get(0),
        )?;
        let payload = KeyRotationEnvelope::decode(&bytes)?.payload;
        let store = load_key_store(conn, ws)?;
        let parent = store
            .epochs
            .get(&payload.prev_epoch)
            .filter(|e| payload.prev_epoch_ids == [e.epoch_id])
            .ok_or_else(|| Error::coded("sync_missing_prev_epoch", "Not a stored branch."))?;
        let identity = device(conn)?;
        let opened = KeyRotationEnvelope::verify_and_open(&bytes, ws, &parent.registry, &identity)?;
        if opened.epoch_id != id {
            return Err(Error::coded("sync_stale_rotation", "Head mismatch."));
        }
        let (epoch, _, _, _) = load_current_epoch_material(conn, ws)?;
        let mut ctx = RotationContext {
            reserved: None,
            conn,
            worksite_id: ws,
            mode,
            identity,
            epoch,
            store,
        };
        // Explicit choice is the only path allowed to replace a sibling at the same height.
        conn.execute("UPDATE sync_worksite_state SET current_epoch=?2,lifecycle_state='active',peer_ack_frontiers_blob=X'',dropbox_cursor=NULL WHERE worksite_id=?1",params![ws,payload.prev_epoch as i64])?;
        conn.execute("DELETE FROM sync_outbox WHERE worksite_id=?1 AND substr(envelope_bytes,1,4)=?2 AND envelope_id!=?3",params![ws,KEY_ROTATION_MAGIC,id])?;
        ctx.advance(&opened)?;
        ctx.store
            .epochs
            .retain(|epoch, _| *epoch <= payload.new_epoch);
        conn.execute(
            "UPDATE sync_worksite_state SET epoch_keys_blob=?2 WHERE worksite_id=?1",
            params![ws, ctx.store.encode()?.as_slice()],
        )?;
        Ok(())
    })?;
    db.set_merge_snapshot(None);
    Ok(())
}

pub fn compute_f_ack(conn: &Connection, ws: &str) -> Result<Option<Frontiers>> {
    require_active(conn, ws)?;
    let (_, _, _, registry) = load_current_epoch_material(conn, ws)?;
    let blob: Vec<u8> = conn.query_row(
        "SELECT peer_ack_frontiers_blob FROM sync_worksite_state WHERE worksite_id=?1",
        [ws],
        |r| r.get(0),
    )?;
    let acks = PeerAckFrontiers::decode(&blob)?;
    let local = device(conn)?;
    let crdt = load_crdt(conn, ws)?;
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

/// GC is conservative. Only previously verified deltas can be deleted, and only
/// when every active peer covers our entire local log at the time of compaction.
pub fn compact_for_gc(conn: &Connection, ws: &str, ids: &[[u8; 32]]) -> Result<Option<Vec<u8>>> {
    atomically(conn, |conn| {
        if has_outbox(conn, ws)? {
            return Ok(None);
        }
        let Some(f) = compute_f_ack(conn, ws)? else {
            return Ok(None);
        };
        let doc = load_crdt(conn, ws)?;
        if !doc.covers(&f, &doc.oplog_frontiers()) {
            return Ok(None);
        }
        for id in ids {
            if !envelope_seen(conn, ws, id)? {
                return Ok(None);
            }
        }
        if !try_compact_local_history_at_f_ack(conn, ws, &f)? {
            return Ok(None);
        }
        seal_snapshot(conn, ws).map(Some)
    })
}

pub fn gc_candidates(conn: &Connection, ws: &str) -> Result<Vec<[u8; 32]>> {
    let mut stmt=conn.prepare("SELECT envelope_id FROM sync_envelopes_seen WHERE worksite_id=?1 AND delta_for_gc=1 LIMIT 100")?;
    let rows = stmt.query_map([ws], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
fn note_snapshot(conn: &Connection, ws: &str, id: &[u8; 32]) -> Result<()> {
    conn.execute(
        "UPDATE sync_envelopes_seen SET auxiliary_for_gc=1 WHERE worksite_id=?1 AND envelope_id=?2",
        params![ws, id],
    )?;
    Ok(())
}
/// Only include these in a successful delta compaction, after publishing its replacement.
pub fn superseded_files(conn: &Connection, ws: &str) -> Result<Vec<[u8; 32]>> {
    let mut stmt=conn.prepare("SELECT envelope_id FROM sync_envelopes_seen WHERE worksite_id=?1 AND auxiliary_for_gc=1 LIMIT 400")?;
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

pub struct PendingAccess {
    pub invite_id: [u8; 16],
    pub target: String,
    pub folder: String,
    pub submit_by: i64,
    pub submitted: bool,
}
/// Persist the ACL intent before granting temporary access, so cleanup survives restart.
pub fn create_dropbox_invite(conn: &Connection, ws: &str, target: &str) -> Result<Invite> {
    if target.trim().is_empty() || target.len() > 320 {
        return Err(Error::coded(
            "sync_invalid",
            "Enter a Dropbox email or Dropbox ID.",
        ));
    }
    atomically(conn, |conn| {
        let invite = create_join_invite(conn, ws)?;
        if invite.mode != SyncMode::AlwaysAvailableDropbox || invite.endpoint.is_none() {
            return Err(bad_ticket());
        }
        conn.execute("UPDATE sync_pending_invites SET dropbox_target=?3,invite_folder=?4 WHERE worksite_id=?1 AND invite_id=?2",params![ws,invite.invite_id,target,invite.endpoint])?;
        Ok(invite)
    })
}
pub fn pending_access(conn: &Connection, ws: &str) -> Result<Vec<PendingAccess>> {
    let mut stmt=conn.prepare("SELECT invite_id,dropbox_target,invite_folder,unixepoch(created_at)+172800,submitted FROM sync_pending_invites WHERE worksite_id=?1 AND dropbox_target IS NOT NULL")?;
    let rows = stmt.query_map([ws], |r| {
        Ok(PendingAccess {
            invite_id: r.get(0)?,
            target: r.get(1)?,
            folder: r.get(2)?,
            submit_by: r.get(3)?,
            submitted: r.get(4)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
pub fn record_join_submission(
    conn: &Connection,
    ws: &str,
    id: &[u8; 16],
    request: &JoinRequest,
    submitted_at: i64,
) -> Result<()> {
    require_active(conn, ws)?;
    let (secret,deadline):(Zeroizing<[u8;32]>,i64)=conn.query_row("SELECT bootstrap_secret,unixepoch(created_at)+172800 FROM sync_pending_invites WHERE worksite_id=?1 AND invite_id=?2",params![ws,id],|r|Ok((Zeroizing::new(r.get(0)?),r.get(1)?)))?;
    if submitted_at >= deadline {
        return Err(Error::coded(
            "sync_invite_expired",
            "Request a fresh invite.",
        ));
    }
    let (_, _, key, _) = load_current_epoch_material(conn, ws)?;
    request.verify(&key.worksite_tag(), &BootstrapSecret::from_bytes(*secret))?;
    if conn.execute(
        "UPDATE sync_pending_invites SET submitted=1,request_bytes=?3,ticket_text=NULL WHERE worksite_id=?1 AND invite_id=?2 AND (request_bytes IS NULL OR request_bytes=?3)",
        params![ws, id,request.encode()?],
    )?!=1{return Err(bad_ticket())}
    Ok(())
}

pub struct FolderRotation {
    pub old_folder: String,
    pub new_folder: String,
    pub removed_account: String,
    pub bytes: Vec<u8>,
}
/// Replay the publication steps after an interrupted revocation using the persisted,
/// locally signed rotation and the registry that preceded it.
pub fn folder_rotations(conn: &Connection, ws: &str) -> Result<Vec<FolderRotation>> {
    let mut stmt=conn.prepare("SELECT previous_folder,envelope_bytes FROM sync_key_rotations WHERE worksite_id=?1 AND previous_folder IS NOT NULL ORDER BY epoch")?;
    let identity = device(conn)?;
    let store = load_key_store(conn, ws)?;
    let mut rows = stmt.query([ws])?;
    let mut plans = Vec::new();
    while let Some(row) = rows.next()? {
        let old_folder: String = row.get(0)?;
        let bytes: Vec<u8> = row.get(1)?;
        let payload = KeyRotationEnvelope::decode(&bytes)?.payload;
        if payload.signer_device_id != identity.device_id
            || payload.revoked_device_ids.len() != 1
            || payload.prev_epoch_ids.len() != 1
        {
            continue;
        }
        let Some(parent) = store.epochs.get(&payload.prev_epoch) else {
            continue;
        };
        let Some(removed_account) = parent
            .registry
            .active_peer(&payload.revoked_device_ids[0])
            .and_then(|p| p.dropbox_account_id.clone())
        else {
            continue;
        };
        let opened = KeyRotationEnvelope::verify_and_open(&bytes, ws, &parent.registry, &identity)?;
        if let Some(new_folder) = opened
            .membership
            .dropbox_shared_folder_id
            .filter(|f| f != &old_folder)
        {
            plans.push(FolderRotation {
                old_folder,
                new_folder,
                removed_account,
                bytes,
            });
        }
    }
    Ok(plans)
}

pub struct PendingApproval {
    pub invite_id: [u8; 16],
    pub folder: Option<String>,
    pub target: Option<String>,
    pub bytes: Vec<u8>,
}
pub fn list_pending_approvals(conn: &Connection, ws: &str) -> Result<Vec<PendingApproval>> {
    // Limit resident snapshots during a long outage.
    let mut stmt = conn.prepare(
        "SELECT invite_id,invite_folder,dropbox_target,approval_bytes
        FROM sync_pending_approvals WHERE worksite_id=?1 ORDER BY rowid LIMIT 4",
    )?;
    let rows = stmt.query_map([ws], |r| {
        Ok(PendingApproval {
            invite_id: r.get(0)?,
            folder: r.get(1)?,
            target: r.get(2)?,
            bytes: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
pub fn mark_approval_delivered(conn: &Connection, ws: &str, id: &[u8; 16]) -> Result<()> {
    conn.execute(
        "DELETE FROM sync_pending_approvals WHERE worksite_id=?1 AND invite_id=?2",
        params![ws, id],
    )?;
    Ok(())
}

fn has_outbox(conn: &Connection, ws: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_outbox WHERE worksite_id=?1)",
        [ws],
        |r| r.get(0),
    )?)
}
/// Check and seal under the same host lock. An edit may have landed during the last upload.
pub fn seal_ack_if_drained(conn: &Connection, ws: &str) -> Result<Option<Vec<u8>>> {
    if has_outbox(conn, ws)? {
        return Ok(None);
    }
    seal_peer_ack(conn, ws).map(Some)
}
pub(super) fn queue_full_snapshot(conn: &Connection, ws: &str) -> Result<()> {
    let bytes = seal_snapshot(conn, ws)?;
    let id = *blake3::hash(&bytes).as_bytes();
    let (mode, _) = worksite_sync_status(conn, ws)?;
    conn.execute(
        "INSERT INTO sync_outbox(envelope_id,worksite_id,envelope_bytes,pending_transports)
                  VALUES(?1,?2,?3,?4)",
        params![id, ws, bytes, pending_transports_json(mode)],
    )?;
    Ok(())
}

/// Verify discovery candidates against the fork registry where available. Full
/// lineage and membership validation still runs on application.
pub fn verify_rotation_candidate(
    conn: &Connection,
    ws: &str,
    bytes: &[u8],
) -> Result<VerifiedRotation> {
    let p = KeyRotationEnvelope::decode(bytes)?.payload;
    let parent = p
        .prev_epoch
        .saturating_sub(u64::from(p.prev_epoch_ids.len() > 1));
    let store = load_key_store(conn, ws)?;
    let signer = store
        .epochs
        .get(&parent)
        .or_else(|| store.epochs.values().next_back())
        .ok_or_else(|| Error::coded("sync_missing_prev_epoch", "No signing registry."))?;
    KeyRotationEnvelope::verify_outer(bytes, ws, &signer.registry)
}

/// The selected branch can still grant access to accounts removed only by
/// a sibling. Resolve *all* accounts from the common fork, before either removal.
pub struct MergeCleanup {
    pub selected: String,
    pub accounts: Vec<String>,
    pub branches: Vec<(String, Vec<u8>)>,
}
pub fn merge_cleanup(conn: &Connection, ws: &str, bytes: &[u8]) -> Result<Option<MergeCleanup>> {
    let p = KeyRotationEnvelope::decode(bytes)?.payload;
    if p.prev_epoch_ids.len() < 2 || p.revoked_device_ids.is_empty() {
        return Ok(None);
    }
    let identity = device(conn)?;
    let store = load_key_store(conn, ws)?;
    let fork = &store
        .epochs
        .get(&p.prev_epoch.saturating_sub(1))
        .ok_or_else(|| Error::coded("sync_missing_prev_epoch", "Missing fork."))?
        .registry;
    let opened = KeyRotationEnvelope::verify_and_open(bytes, ws, fork, &identity)?;
    let selected = opened
        .membership
        .dropbox_shared_folder_id
        .ok_or_else(bad_ticket)?;
    let mut accounts = Vec::new();
    for id in &p.revoked_device_ids {
        let account = fork
            .active_peer(id)
            .and_then(|peer| peer.dropbox_account_id.clone())
            .ok_or_else(|| Error::coded("sync_missing_account", "Missing revoked account."))?;
        if !accounts.contains(&account) {
            accounts.push(account);
        }
    }
    let mut branches = Vec::new();
    for id in p.prev_epoch_ids {
        let branch: Vec<u8> = conn.query_row(
            "SELECT envelope_bytes FROM sync_key_rotations WHERE worksite_id=?1 AND epoch_id=?2",
            params![ws, id],
            |r| r.get(0),
        )?;
        let parent = KeyRotationEnvelope::verify_and_open(&branch, ws, fork, &identity)?;
        branches.push((
            parent
                .membership
                .dropbox_shared_folder_id
                .ok_or_else(bad_ticket)?,
            branch,
        ));
    }
    Ok(Some(MergeCleanup {
        selected,
        accounts,
        branches,
    }))
}

pub fn matches_successor(
    conn: &Connection,
    ws: &str,
    matches: impl Fn(&EpochKey) -> bool,
) -> Result<bool> {
    let store = load_key_store(conn, ws)?;
    Ok(store
        .epochs
        .values()
        .rev()
        .take(2)
        .any(|e| matches(&EpochKey::from_bytes(*e.epoch_key))))
}
