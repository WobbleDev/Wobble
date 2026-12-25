//! Single-use join invites, tickets, pending access, and approvals.
use super::*;
use crate::sync::crypto::decode_canonical;

/// What a joiner needs out of band. The secret never travels over the shared transport.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Invite {
    pub mode: SyncMode,
    pub endpoint: Option<String>,
    pub worksite_name: String,
    pub inviter_name: String,
    pub epoch: u64,
    pub submit_by: i64,
    pub invite_id: [u8; 16],
    #[serde(with = "ticket_secret")]
    pub bootstrap_secret: BootstrapSecret,
    pub worksite_tag: [u8; 16],
    pub inviter_ed25519_pk: [u8; 32],
}

/// A new device starts from this device's copy and cannot open what was sent before it joined,
/// so it would never get a change held here for an update. After the update, the key rotation
/// in an approval applies what was held before that copy is made.
fn require_up_to_date(conn: &Connection, worksite_id: &str) -> Result<()> {
    if held_state(conn, worksite_id)?.needs_update {
        return Err(Error::coded(
            "sync_unsupported_schema_version",
            "Update Wobble on this device first.",
        ));
    }
    Ok(())
}

/// Records a single-use invite, with this device's signed list of who may approve it.
pub fn create_join_invite(conn: &Connection, worksite_id: &str) -> Result<Invite> {
    atomically(conn, |conn| {
        require_active(conn, worksite_id)?;
        require_up_to_date(conn, worksite_id)?;
        let identity = load_device_identity(conn)?
            .ok_or_else(|| Error::Message("Missing sync_device_identity.".to_owned()))?;
        let (epoch, _, epoch_key, registry) = load_current_epoch_material(conn, worksite_id)?;
        let (mode, _) = crate::sync::lifecycle::worksite_sync_status(conn, worksite_id)?;
        let endpoint = if mode == SyncMode::DirectArti {
            registry
                .active_peer(&identity.device_id)
                .and_then(|peer| peer.arti_onion_address.clone())
        } else {
            folder(conn, worksite_id)?
        };
        let bootstrap_secret = BootstrapSecret::generate()?;
        let worksite_tag = epoch_key.worksite_tag();
        let delegation = InviterDelegation::sign(
            worksite_id,
            worksite_tag,
            &bootstrap_secret,
            &registry,
            &identity,
        )?;
        let mut invite_id = [0u8; 16];
        getrandom::fill(&mut invite_id)
            .map_err(|e| Error::Message(format!("OS randomness unavailable: {e}")))?;
        let worksite_name: String = conn
            .query_row(
                "SELECT name FROM worksites WHERE id = ?1",
                params![worksite_id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_default();
        let inviter_name = sanitize_or_default_device_name(&identity.device_name);
        conn.execute(
            "INSERT INTO sync_pending_invites \
               (worksite_id, invite_id, bootstrap_secret, delegation) VALUES (?1, ?2, ?3, ?4)",
            params![
                worksite_id,
                invite_id.as_slice(),
                bootstrap_secret.as_bytes().as_slice(),
                postcard::to_allocvec(&delegation)
                    .map_err(|e| Error::Message(format!("Failed to encode delegation: {e}")))?,
            ],
        )?;
        let created:i64=conn.query_row("SELECT unixepoch(created_at) FROM sync_pending_invites WHERE worksite_id=?1 AND invite_id=?2",params![worksite_id,invite_id.as_slice()],|r|r.get(0))?;
        let invite = Invite {
            mode,
            endpoint,
            worksite_name,
            inviter_name,
            epoch,
            submit_by: created
                + if mode == SyncMode::DirectArti {
                    1800
                } else {
                    172800
                },
            invite_id,
            bootstrap_secret,
            worksite_tag,
            inviter_ed25519_pk: identity.ed25519_public_key(),
        };
        let ticket_text = invite.encode()?;
        conn.execute(
            "UPDATE sync_pending_invites SET ticket_text = ?3 WHERE worksite_id = ?1 AND invite_id = ?2",
            params![worksite_id, invite_id.as_slice(), ticket_text.as_str()],
        )?;
        Ok(invite)
    })
}

/// Approves a join: enrolls the joiner and burns the invite in one transaction, so the same
/// secret never admits a second device.
pub fn approve_join_request(
    conn: &Connection,
    worksite_id: &str,
    invite_id: [u8; 16],
    request: &JoinRequest,
) -> Result<JoinApproval> {
    atomically(conn, |conn| {
        require_active(conn, worksite_id)?;
        require_up_to_date(conn, worksite_id)?;
        let row = conn
            .query_row(
                "SELECT bootstrap_secret, delegation FROM sync_pending_invites \
                 WHERE worksite_id = ?1 AND invite_id = ?2",
                params![worksite_id, invite_id.as_slice()],
                |r| {
                    let secret = r.get::<_, Vec<u8>>(0).map(Zeroizing::new)?;
                    Ok((secret, r.get::<_, Vec<u8>>(1)?))
                },
            )
            .optional()?;
        let Some((secret_bytes, delegation_bytes)) = row else {
            return Err(Error::coded(
                "sync_invite_unknown",
                "This invite was already used or does not exist.",
            ));
        };
        let secret = BootstrapSecret::from_bytes(
            secret_bytes
                .as_slice()
                .try_into()
                .map_err(|_| Error::Message("Invalid bootstrap_secret length.".to_owned()))?,
        );
        let delegation: InviterDelegation = postcard::from_bytes(&delegation_bytes)
            .map_err(|e| Error::Message(format!("Corrupt delegation: {e}")))?;
        let identity = load_device_identity(conn)?
            .ok_or_else(|| Error::Message("Missing sync_device_identity.".to_owned()))?;
        let (_, _, epoch_key, mut registry) = load_current_epoch_material(conn, worksite_id)?;
        request.verify(&epoch_key.worksite_tag(), &secret)?;
        registry.add_peer(request.peer_record())?;
        let key = EpochKey::generate()?;
        rotate(
            conn,
            worksite_id,
            &registry,
            &[],
            folder(conn, worksite_id)?,
            &key,
        )?;
        let (epoch, epoch_id, epoch_key, _) = load_current_epoch_material(conn, worksite_id)?;
        // With the history kept here: another device's offline edit may build on what was there
        // before the latest change, and the new device could not apply it otherwise.
        let snapshot = load_crdt(conn, worksite_id)?.export_full_snapshot()?;
        let approval = JoinApproval::approve(
            request,
            worksite_id,
            epoch,
            epoch_id,
            &epoch_key,
            &secret,
            &identity,
            &delegation,
            &registry,
            snapshot,
        )?;
        // Persist the exact signed bytes before burning the single-use secret.
        conn.execute(
            "INSERT INTO sync_pending_approvals
               (worksite_id, invite_id, invite_folder, dropbox_target, approval_bytes)
             SELECT worksite_id, invite_id, COALESCE(invite_folder, ?3), dropbox_target, ?4
             FROM sync_pending_invites WHERE worksite_id=?1 AND invite_id=?2",
            params![
                worksite_id,
                invite_id,
                folder(conn, worksite_id)?,
                approval.encode()?
            ],
        )?;
        if request.arti_onion_address.is_some() {
            conn.execute("UPDATE sync_pending_approvals SET direct_request_hash=?3,direct_auth_public=?4 WHERE worksite_id=?1 AND invite_id=?2",params![worksite_id,invite_id,blake3::hash(&request.encode()?).as_bytes(),direct::auth_public(&ticket_access(secret.as_bytes()))])?;
        }
        record_seen(
            conn,
            worksite_id,
            blake3::hash(&approval.payload.encrypted_snapshot).as_bytes(),
        )?;
        conn.execute(
            "DELETE FROM sync_pending_invites WHERE worksite_id = ?1 AND invite_id = ?2",
            params![worksite_id, invite_id.as_slice()],
        )?;
        Ok(approval)
    })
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
pub(super) fn bad_ticket() -> Error {
    Error::coded("sync_invalid_ticket", "Invalid invite.")
}
pub fn cancel_join_invite(conn: &Connection, ws: &str, id: &[u8; 16]) -> Result<bool> {
    Ok(conn.execute(
        "DELETE FROM sync_pending_invites WHERE worksite_id=?1 AND invite_id=?2",
        params![ws, id],
    )? == 1)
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
