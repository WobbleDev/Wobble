//! Shared wire contract. The desktop handles network commands after validation.
//! The shim may opt into local simulation. Neither path serializes key material.
use std::collections::BTreeMap;

use super::{
    capture::*,
    crypto::{
        branch_safety_number, join_safety_number, JoinRequest, KeyRotationEnvelope, MemberRegistry,
        DEFAULT_DEVICE_NAME,
    },
    lifecycle::worksite_sync_status,
    LifecycleState as Life, SyncMode as Mode,
};
use crate::{
    actions::{Answer, Ctx, Failure, Reply},
    db::Db,
    handle::Response,
    request_worksite::resolve_named_worksite,
    router::{coded_message_response, json_response},
    worksite_persistence::{create_worksite, list_worksites},
    Error, Result,
};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use zeroize::Zeroizing;

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
#[cfg_attr(
    feature = "ts",
    derive(ts_rs::TS),
    ts(export, rename_all_fields = "camelCase")
)]
pub enum SyncCommand {
    Link,
    Unlink,
    Enable {
        mode: Mode,
    },
    Disable,
    Invite {
        target: String,
    },
    Cancel {
        invite_id: String,
    },
    Decline {
        invite_id: String,
    },
    Approve {
        invite_id: String,
    },
    Join {
        ticket: String,
        replace: bool,
        consent: Mode,
    },
    CheckEvidence {
        proof: String,
    },
    ExportEvidence,
    Revoke {
        device_id: String,
    },
    Adopt {
        branch: String,
        review: String,
    },
    LocalOnly,
    Acknowledge,
    Inspect {
        ticket: String,
    },
    RenameDevice {
        name: String,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct WorksiteSyncSummary {
    pub worksite_id: String,
    pub mode: Mode,
    pub lifecycle_state: Life,
    pub active_count: u32,
    pub pending_requests: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct SyncAccount {
    configured: bool,
    account_id: Option<String>,
    email: Option<String>,
    device_name: Option<String>,
    worksites: Vec<WorksiteSyncSummary>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct SyncInvitation {
    invite_id: String,
    target: Option<String>,
    requester: Option<String>,
    requester_name: Option<String>,
    safety_number: Option<String>,
    ticket: Option<String>,
    expires_at: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct SyncPeer {
    pub device_id: String,
    device_name: String,
    this_computer: bool,
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    last_seen_at: Option<i64>,
    pub reachable: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct SyncRevokedPeer {
    device_id: String,
    device_name: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct SyncConflictBranch {
    can_adopt: bool,
    branch_id: String,
    safety_number: String,
    signer_device_id: String,
    signer_device_name: String,
    revoked_device_ids: Vec<String>,
    revoked_device_names: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct SyncInvitePreview {
    mode: Mode,
    worksite_name: String,
    inviter_name: String,
    expires_at: f64,
    expired: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct SyncStatus {
    pub worksite_id: String,
    pub mode: Mode,
    lifecycle_state: Life,
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    epoch: u64,
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    last_synced_at: Option<i64>,
    device_id: Option<String>,
    device_name: Option<String>,
    pub peers: Vec<SyncPeer>,
    revoked_peers: Vec<SyncRevokedPeer>,
    invites: Vec<SyncInvitation>,
    conflict_branches: Vec<SyncConflictBranch>,
    pending: bool,
    pub retrying: bool,
    confirmed: Vec<String>,
    queued: u32,
    missing_history: bool,
    confirmed_at: Option<f64>,
    uploaded_at: Option<f64>,
    review: Option<String>,
    needs_setup: bool,
    /// A newer Wobble sent changes this one is holding until it is updated.
    needs_update: bool,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct SyncReply {
    pub ticket: Option<String>,
    pub expires_at: Option<f64>,
    pub pending: bool,
    pub worksite_id: Option<String>,
    pub safety_number: Option<String>,
    pub preview: Option<SyncInvitePreview>,
}
impl SyncReply {
    pub fn invitation(ticket: Invite) -> Result<Self> {
        Ok(Self {
            ticket: Some(ticket.encode()?.to_string()),
            expires_at: Some(ticket.submit_by as f64),
            ..Self::default()
        })
    }
    pub fn response(self) -> Response {
        json_response(200, serde_json::json!(self))
    }
}
pub fn failure(code: &str) -> Response {
    coded_message_response(409, code, "Sync request could not complete.")
}
pub fn sync_failure(code: &'static str) -> Failure {
    Failure::new(code, "Sync request could not complete.")
}
fn invalid() -> Error {
    Error::coded("sync_invalid", "Invalid sync action.")
}
pub fn parse_id<const N: usize>(s: &str) -> Result<[u8; N]> {
    if s.len() != N * 2 || !s.is_ascii() {
        return Err(invalid());
    }
    let mut id = [0; N];
    for (i, b) in id.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).map_err(|_| invalid())?;
    }
    Ok(id)
}

fn display_identity_name(identity: &crate::sync::crypto::DeviceIdentity) -> String {
    if identity.device_name.is_empty() {
        DEFAULT_DEVICE_NAME.to_owned()
    } else {
        identity.device_name.clone()
    }
}

fn peer_name(registry: &MemberRegistry, device_id: &str) -> String {
    if let Some(peer) = registry.active_peers.get(device_id) {
        if !peer.device_name.is_empty() {
            return peer.device_name.clone();
        }
    }
    if let Some(name) = registry
        .revoked_peer_names
        .get(device_id)
        .filter(|name| !name.is_empty())
    {
        return name.clone();
    }
    device_id.to_owned()
}

fn conflict_branches(
    conn: &rusqlite::Connection,
    ws: &str,
    head: &[u8; 32],
) -> Result<Vec<SyncConflictBranch>> {
    let mut query = conn.prepare(
        "SELECT lower(hex(epoch_id)), epoch_id, envelope_bytes FROM sync_key_rotations \
         WHERE worksite_id = ?1 AND (epoch_id=?2 OR epoch = (SELECT max(epoch) FROM sync_key_rotations WHERE worksite_id = ?1)) \
         ORDER BY epoch_id=?2 DESC, epoch_id",
    )?;
    let rows = query
        .query_map(params![ws, head], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, Vec<u8>>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut branches = Vec::with_capacity(rows.len());
    for (branch_id, raw_id, bytes) in rows {
        let epoch_id: [u8; 32] = raw_id
            .as_slice()
            .try_into()
            .map_err(|_| Error::Message("Invalid stored rotation epoch_id.".to_owned()))?;
        let payload = KeyRotationEnvelope::decode(&bytes)?.payload;
        let fork = registry_at_epoch(conn, ws, payload.prev_epoch)?.unwrap_or_default();
        let signer_device_name = peer_name(&fork, &payload.signer_device_id);
        let revoked_device_ids = payload.revoked_device_ids.clone();
        let revoked_device_names = revoked_device_ids
            .iter()
            .map(|id| peer_name(&fork, id))
            .collect();
        branches.push(SyncConflictBranch {
            can_adopt: &epoch_id == head,
            branch_id,
            safety_number: branch_safety_number(&epoch_id),
            signer_device_id: payload.signer_device_id,
            signer_device_name,
            revoked_device_ids,
            revoked_device_names,
        });
    }
    Ok(branches)
}

fn status(db: &Db, ws: String) -> Result<SyncStatus> {
    let c = db.conn();
    let (mode, life) = worksite_sync_status(c, &ws)?;
    let state: Option<(i64, Option<i64>)> = c
        .query_row(
            "SELECT current_epoch, last_synced_at FROM sync_worksite_state WHERE worksite_id = ?1",
            [&ws],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let epoch = state
        .as_ref()
        .map(|(epoch, _)| (*epoch).max(0) as u64)
        .unwrap_or(0);
    let last_synced_at = state.and_then(|(_, last)| last);
    let mut s = SyncStatus {
        worksite_id: ws.clone(),
        mode,
        lifecycle_state: life,
        epoch,
        last_synced_at,
        device_id: None,
        device_name: None,
        peers: vec![],
        revoked_peers: vec![],
        invites: vec![],
        conflict_branches: vec![],
        pending: false,
        retrying: false,
        confirmed: vec![],
        queued: 0,
        missing_history: false,
        confirmed_at: None,
        uploaded_at: None,
        review: None,
        needs_setup: false,
        needs_update: false,
    };
    if !mode.is_enabled() || matches!(life, Life::Revoked | Life::DisconnectedAfterRestore) {
        return Ok(s);
    }
    let (_, head, _, registry) = load_current_epoch_material(c, &ws)?;
    s.confirmed = confirmed_devices(c, &ws)?;
    let held = held_state(c, &ws)?;
    (s.needs_update, s.missing_history) = (held.needs_update, held.missing_history);
    (s.queued,s.confirmed_at,s.uploaded_at,s.needs_setup)=c.query_row(
    "SELECT (SELECT count(*) FROM sync_outbox WHERE worksite_id=?1),
    d.confirmed_at,d.uploaded_at,w.sync_mode='always_available_dropbox' AND w.dropbox_shared_folder_id IS NULL
    FROM sync_worksite_state w LEFT JOIN sync_delivery d USING(worksite_id) WHERE w.worksite_id=?1",
    [&ws],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
    let identity = load_device_identity(c)?;
    s.device_id = identity.as_ref().map(|d| d.device_id.clone());
    s.device_name = identity.as_ref().map(display_identity_name);

    let activity: BTreeMap<String, i64> = c
        .prepare("SELECT device_id, last_seen_at FROM sync_peer_activity WHERE worksite_id = ?1")?
        .query_map([&ws], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for peer in registry.active_peers.values() {
        let this = identity
            .as_ref()
            .is_some_and(|me| me.device_id == peer.device_id);
        let device_name = if !peer.device_name.is_empty() {
            peer.device_name.clone()
        } else if this {
            DEFAULT_DEVICE_NAME.to_owned()
        } else {
            peer.device_id.clone()
        };
        s.peers.push(SyncPeer {
            device_id: peer.device_id.clone(),
            device_name,
            this_computer: this,
            last_seen_at: activity.get(&peer.device_id).copied(),
            reachable: false,
        });
    }
    for id in &registry.revoked_device_ids {
        s.revoked_peers.push(SyncRevokedPeer {
            device_id: id.clone(),
            device_name: registry.revoked_name(id),
        });
    }
    (s.pending, s.retrying) = c.query_row(
        "SELECT count(*)>0,coalesce(max(retry_count),0)>0 FROM sync_outbox WHERE worksite_id=?1",
        [&ws],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let mut q = c.prepare(
        "SELECT lower(hex(invite_id)), dropbox_target, request_bytes, ticket_text, \
                unixepoch(created_at) + CASE WHEN dropbox_target IS NULL THEN 1800 ELSE 172800 END \
         FROM sync_pending_invites WHERE worksite_id = ?1 ORDER BY created_at",
    )?;
    let mut rows = q.query([&ws])?;
    while let Some(r) = rows.next()? {
        let request = r
            .get::<_, Option<Vec<u8>>>(2)?
            .map(|bytes| JoinRequest::decode(&bytes))
            .transpose()?;
        let requester = request.as_ref().map(|j| j.joiner_device_id.clone());
        let requester_name = request
            .as_ref()
            .map(|j| j.joiner_device_name.clone())
            .filter(|name| !name.is_empty());
        let safety_number = request.as_ref().map(join_safety_number).transpose()?;
        s.invites.push(SyncInvitation {
            invite_id: r.get(0)?,
            target: r.get(1)?,
            requester,
            requester_name,
            safety_number,
            ticket: r.get(3)?,
            expires_at: r.get(4)?,
        });
    }
    if life == Life::PeerConflictHalted {
        s.conflict_branches = conflict_branches(c, &ws, &head)?;
        s.review = Some(review_id(db, &ws)?);
    }
    Ok(s)
}
fn review_id(db: &Db, ws: &str) -> Result<String> {
    let (head, doc): (Vec<u8>, Vec<u8>) = db.conn().query_row(
        "SELECT current_epoch_id,crdt_doc_blob FROM sync_worksite_state WHERE worksite_id=?1",
        [ws],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(blake3::Hasher::new()
        .update(ws.as_bytes())
        .update(&head)
        .update(&doc)
        .finalize()
        .to_hex()
        .to_string())
}
fn account(c: &rusqlite::Connection, configured: bool) -> Result<SyncAccount> {
    let account = load_dropbox_account(c)?;
    let identity = load_device_identity(c)?;
    let mut worksites = Vec::new();
    for worksite in list_worksites(c)? {
        let (mode, lifecycle_state) = worksite_sync_status(c, &worksite.id)?;
        let active_count = if mode.is_enabled()
            && !matches!(
                lifecycle_state,
                Life::Revoked | Life::DisconnectedAfterRestore
            ) {
            load_registry(c, &worksite.id)?
                .map(|registry| registry.active_peers.len() as u32)
                .unwrap_or(0)
        } else {
            0
        };
        let pending_requests: u32 = c.query_row(
            "SELECT COUNT(*) FROM sync_pending_invites WHERE worksite_id = ?1 AND request_bytes IS NOT NULL",
            [&worksite.id],
            |r| r.get::<_, i64>(0),
        )? as u32;
        worksites.push(WorksiteSyncSummary {
            worksite_id: worksite.id,
            mode,
            lifecycle_state,
            active_count,
            pending_requests,
        });
    }
    Ok(SyncAccount {
        configured,
        account_id: account.as_ref().map(|a| a.account_id.clone()),
        email: account.and_then(|a| a.email),
        device_name: identity.as_ref().map(display_identity_name),
        worksites,
    })
}

pub struct Action {
    pub ws: String,
    pub mode: Mode,
    pub command: SyncCommand,
}
pub fn parse(db: &Db, worksite: Option<&str>, command: SyncCommand) -> Result<Action> {
    use SyncCommand::*;
    let ws = resolve_named_worksite(db.conn(), worksite, false)?
        .map(|w| w.id)
        .unwrap_or_default();
    if worksite.is_some_and(|named| !named.is_empty() && named != ws) {
        return Err(invalid());
    }
    let (mode, life) = worksite_sync_status(db.conn(), &ws)?;
    if let Join {
        ticket, consent, ..
    } = &command
    {
        if !consent.is_enabled() || super::capture::Invite::decode(ticket)?.mode != *consent {
            return Err(invalid());
        }
    }
    let active = mode.is_enabled() && life == Life::Active;
    if matches!(
        command,
        Enable {
            mode: Mode::AlwaysAvailableDropbox
        }
    ) && load_dropbox_account(db.conn())?.is_none()
    {
        return Err(Error::coded("sync_missing_account", "Connect Dropbox."));
    }
    let valid = match &command {
        Link | Unlink | Inspect { .. } | RenameDevice { .. } => true,
        ExportEvidence => mode == Mode::DirectArti && (active || life == Life::PeerConflictHalted),
        CheckEvidence { .. } => active && mode == Mode::DirectArti,
        Join { replace, .. } => !replace || life == Life::DisconnectedAfterRestore,
        Enable { mode: new } => {
            !ws.is_empty()
                && new.is_enabled()
                && (life == Life::DisconnectedAfterRestore
                    || (mode == Mode::Off && life == Life::Active)
                    || (*new==Mode::AlwaysAvailableDropbox && mode==*new && active && db.conn().query_row("SELECT dropbox_shared_folder_id IS NULL FROM sync_worksite_state WHERE worksite_id=?1",[&ws],|r|r.get::<_,bool>(0))?))
        }
        Disable => mode.is_enabled() && matches!(life, Life::Active | Life::NeedsRelink),
        LocalOnly => matches!(
            life,
            Life::DisconnectedAfterRestore | Life::PeerConflictHalted
        ),
        Acknowledge => life == Life::Revoked,
        Adopt { .. } => life == Life::PeerConflictHalted,
        Invite { target } => {
            active
                && (mode == Mode::DirectArti || (!target.trim().is_empty() && target.len() <= 320))
        }
        _ => active,
    };
    if !valid {
        return Err(invalid());
    }
    Ok(Action { ws, mode, command })
}
pub fn local(db: &Db, a: Action, fixture: bool) -> Result<SyncReply> {
    use SyncCommand::*;
    let c = db.conn();
    let ws = &a.ws;
    let mut reply = SyncReply::default();
    match a.command {
        Link if fixture => {
            save_dropbox_account(
                c,
                &DropboxAccount {
                    account_id: "fixture".into(),
                    refresh_token: Zeroizing::new("fixture".into()),
                    email: Some("fixture@example.test".into()),
                },
            )?;
            relinked(db)?;
        }
        Unlink => {
            c.execute("UPDATE sync_worksite_state SET lifecycle_state='needs_relink' WHERE sync_mode='always_available_dropbox' AND lifecycle_state='active'",[])?;
            clear_dropbox_account(c)?;
        }
        LocalOnly if worksite_sync_status(c, ws)?.1 == Life::PeerConflictHalted => {
            reply.worksite_id = Some(keep_private_copy(db, ws)?);
        }
        Disable | Acknowledge | LocalOnly => {
            disable_worksite_sync_on_db(db, ws)?;
        }
        ExportEvidence => {
            let proof:Vec<u8>=c.query_row("SELECT envelope_bytes FROM sync_key_rotations WHERE worksite_id=?1 AND epoch_id=(SELECT current_epoch_id FROM sync_worksite_state WHERE worksite_id=?1)",[ws],|r|r.get(0))?;
            reply.ticket = Some(format!(
                "wobble-proof://{}",
                data_encoding::BASE32_NOPAD.encode(&proof)
            ));
        }
        CheckEvidence { proof } => {
            if proof.len()
                > "wobble-proof://".len()
                    + data_encoding::BASE32_NOPAD.encode_len(super::crypto::MAX_ROTATION_BYTES)
            {
                return Err(invalid());
            }
            let bytes = data_encoding::BASE32_NOPAD
                .decode(
                    proof
                        .strip_prefix("wobble-proof://")
                        .ok_or_else(invalid)?
                        .as_bytes(),
                )
                .map_err(|_| invalid())?;
            let (_, head, _, _) = load_current_epoch_material(c, ws)?;
            let mine:Vec<u8>=c.query_row("SELECT envelope_bytes FROM sync_key_rotations WHERE worksite_id=?1 AND epoch_id=?2",rusqlite::params![ws,head],|r|r.get(0))?;
            let own = super::crypto::KeyRotationEnvelope::decode(&mine)?.payload;
            let other = verify_rotation_candidate(c, ws, &bytes)?;
            if other.epoch_id == head
                || own.prev_epoch_ids.len() != 1
                || own.prev_epoch_ids != other.payload.prev_epoch_ids
                || own.new_epoch != other.payload.new_epoch
                || super::crypto::rotation_conflict(&own, &other.payload).is_none()
            {
                return Err(invalid());
            }
            apply_remote_key_rotation_on_db(db, ws, &bytes)?;
        }
        Adopt { branch, review } => {
            if review != review_id(db, ws)?
                || parse_id::<32>(&branch)? != load_current_epoch_material(c, ws)?.1
            {
                return Err(invalid());
            }
            resolve_peer_conflict_on_db(db, ws, ConflictResolution::Adopt(parse_id(&branch)?))?
        }
        Inspect { ticket } => {
            let invite = super::capture::Invite::decode(&Zeroizing::new(ticket))?;
            let now: i64 = c.query_row("SELECT unixepoch()", [], |r| r.get(0))?;
            reply.preview = Some(SyncInvitePreview {
                mode: invite.mode,
                worksite_name: invite.worksite_name,
                inviter_name: invite.inviter_name,
                expires_at: invite.submit_by as f64,
                expired: now >= invite.submit_by,
            });
        }
        RenameDevice { name } => {
            crate::sync::capture::rename_device_on_db(db, &name)?;
        }
        Enable { mode } if mode == Mode::DirectArti || fixture => {
            let folder = (mode == Mode::AlwaysAvailableDropbox).then(|| "1".to_string());
            reply.worksite_id = found_from_restore(db, ws, mode, folder.clone())?;
            if reply.worksite_id.is_none() {
                enable_worksite_sync_on_db(db, ws, mode, folder)?;
            }
        }
        Invite { target } => {
            return SyncReply::invitation(if a.mode == Mode::DirectArti {
                create_direct_invite(c, ws)?
            } else if fixture {
                create_dropbox_invite(c, ws, &target)?
            } else {
                return Err(invalid());
            })
        }
        Join {
            ticket, replace, ..
        } if fixture => {
            let t = super::capture::Invite::decode(&Zeroizing::new(ticket))?;
            let now: i64 = c.query_row("SELECT unixepoch()", [], |r| r.get(0))?;
            t.check_submission(now)?;
            let retry = attempt(db, &t.invite_id)?.is_some();
            let (request, _) = prepare_join(db, &t, replace.then_some(ws.as_str()))?;
            if retry {
                clear_attempt(db, &t.invite_id)?;
                let source: Option<String> = c
                    .query_row(
                        "SELECT worksite_id FROM sync_pending_invites WHERE invite_id=?1 AND bootstrap_secret=?2",
                        params![t.invite_id, t.bootstrap_secret.as_bytes()],
                        |r| r.get(0),
                    )
                    .optional()?;
                let id = if replace {
                    ws.clone()
                } else {
                    create_worksite(c, &crate::id::RandomId)?.id
                };
                enable_worksite_sync_on_db(db, &id, t.mode, t.endpoint.clone())?;
                if let Some(source) = source {
                    cancel_join_invite(c, &source, &t.invite_id)?;
                }
                reply.worksite_id = Some(id);
                let _ = request;
            } else {
                c.execute(
                    "UPDATE sync_pending_invites SET submitted=1, request_bytes=?3, ticket_text=NULL \
                     WHERE invite_id=?1 AND bootstrap_secret=?2",
                    params![
                        t.invite_id,
                        t.bootstrap_secret.as_bytes(),
                        request.encode()?
                    ],
                )?;
                reply.pending = true;
                reply.safety_number = Some(join_safety_number(&request)?);
            }
        }
        Cancel { invite_id } | Decline { invite_id } if fixture || a.mode == Mode::DirectArti => {
            cancel_join_invite(c, ws, &parse_id(&invite_id)?)?;
        }
        Approve { invite_id } if fixture || a.mode == Mode::DirectArti => {
            let id = parse_id::<16>(&invite_id)?;
            let bytes: Vec<u8> = c.query_row(
                "SELECT request_bytes FROM sync_pending_invites WHERE worksite_id=?1 AND invite_id=?2",
                params![ws, id],
                |r| r.get(0),
            )?;
            approve_join_request(c, ws, id, &JoinRequest::decode(&bytes)?)?;
        }
        Revoke { device_id } if fixture || a.mode == Mode::DirectArti => {
            revoke_peer_and_rotate_on_db(db, ws, &device_id, None)?;
        }
        _ => return Err(invalid()),
    }
    if fixture {
        // The offline browser fixture simulates a delivered sync round so status
        // settles on a readable active state instead of a forever-pending outbox.
        let target = reply.worksite_id.as_deref().unwrap_or(ws);
        if c.execute("DELETE FROM sync_outbox WHERE worksite_id = ?1", [target])
            .is_ok()
        {
            let _ = record_last_synced(c, target);
        }
    }
    Ok(reply)
}
pub fn relinked(db: &Db) -> Result<()> {
    db.conn().execute("UPDATE sync_worksite_state SET lifecycle_state='active' WHERE sync_mode='always_available_dropbox' AND lifecycle_state='needs_relink'",[])?;
    Ok(())
}

pub fn account_value(db: &Db, configured: bool) -> Result<SyncAccount> {
    account(db.conn(), configured)
}

pub fn status_value(db: &Db, worksite: Option<&str>) -> Result<SyncStatus> {
    let ws = resolve_named_worksite(db.conn(), worksite, true)?
        .map(|w| w.id)
        .unwrap_or_default();
    status(db, ws)
}

fn to_failure(error: Error) -> Failure {
    sync_failure(error.code().unwrap_or("sync_invalid"))
}

pub(crate) fn read_account(ctx: &Ctx, _: ()) -> Answer<SyncAccount> {
    account(ctx.db.conn(), false).map_err(to_failure)
}

pub(crate) fn read_status(ctx: &Ctx, _: ()) -> Answer<SyncStatus> {
    let ws = ctx
        .worksite
        .as_ref()
        .map(|w| w.id.clone())
        .unwrap_or_default();
    status(ctx.db, ws).map_err(to_failure)
}

pub(crate) fn run_command(ctx: &Ctx, command: SyncCommand) -> Answer<SyncReply> {
    if ctx.worksite.is_none()
        && resolve_named_worksite(ctx.db.conn(), None, false)
            .map_err(to_failure)?
            .is_some()
    {
        return Err(sync_failure("sync_invalid"));
    }
    let ws = ctx.worksite.as_ref().map(|w| w.id.as_str());
    let action = parse(ctx.db, ws, command).map_err(to_failure)?;
    local(ctx.db, action, false).map_err(to_failure)
}

/// Dispatches one of the three Sync actions against the offline browser fixture.
pub fn call_fixture(db: &Db, action: &str, input: &Value, worksite: Option<&str>) -> Reply {
    let result: Result<Value> = (|| match action {
        "syncAccount" => Ok(serde_json::to_value(account(db.conn(), true)?)?),
        "syncStatus" => Ok(serde_json::to_value(status_value(db, worksite)?)?),
        "sync" => {
            let command = SyncCommand::deserialize(input).map_err(|_| invalid())?;
            let action = parse(db, worksite, command)?;
            Ok(serde_json::to_value(local(db, action, true)?)?)
        }
        _ => Err(invalid()),
    })();
    match result {
        Ok(value) => Reply::Done { value, edit: None },
        Err(error) => Reply::Failed(to_failure(error)),
    }
}

/// Resume the same nonce and ephemeral identity even after restarting the app.
pub type Attempt = (JoinRequest, Option<EnrolledArtiKeys>);
fn insert_attempt(
    db: &Db,
    id: &[u8; 16],
    (request, keys): (&JoinRequest, &Option<EnrolledArtiKeys>),
    consent: &[u8; 32],
    destination: Option<&str>,
) -> Result<()> {
    db.conn().execute(
        "INSERT INTO sync_join_attempts(invite_id,request_bytes,client_key,onion_key,consent_hash,replace_worksite) VALUES (?1,?2,?3,?4,?5,?6)",
        rusqlite::params![
            id,
            request.encode()?,
            keys.as_ref().map(|k| k.client_auth_secret_key.as_slice()),
            keys.as_ref()
                .and_then(|k| k.onion_secret_key.as_ref())
                .map(|k| k.as_slice()),consent,destination
        ],
    )?;
    Ok(())
}

/// Bind retries to the entire invite (including endpoint), account and replacement target.
pub fn prepare_join(db: &Db, t: &Invite, destination: Option<&str>) -> Result<Attempt> {
    let hash = blake3::hash(t.encode()?.as_bytes());
    let account = if t.mode == Mode::AlwaysAvailableDropbox {
        Some(
            load_dropbox_account(db.conn())?
                .ok_or_else(|| Error::coded("sync_missing_account", "Connect Dropbox."))?
                .account_id
                .clone(),
        )
    } else {
        None
    };
    if let Some(pair) = attempt(db, &t.invite_id)? {
        if pair.0.dropbox_account_id != account {
            return Err(Error::coded("email_mismatch", "Check the Dropbox account."));
        }
        let matches:bool=db.conn().query_row("SELECT consent_hash IS ?2 AND replace_worksite IS ?3 FROM sync_join_attempts WHERE invite_id=?1",rusqlite::params![t.invite_id,hash.as_bytes(),destination],|r|r.get(0))?;
        if !matches {
            return Err(invalid());
        }
        return Ok(pair);
    }
    t.check_submission(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64,
    )?;
    let pair = match t.mode {
        Mode::DirectArti => {
            let (r, k) = direct_request(db.conn(), t)?;
            (r, Some(k))
        }
        Mode::AlwaysAvailableDropbox => {
            let identity = load_or_create_device_identity(db.conn())?;
            (
                JoinRequest::create_with_transport(
                    t.worksite_tag,
                    &identity,
                    &t.bootstrap_secret,
                    None,
                    account,
                )?,
                None,
            )
        }
        _ => return Err(invalid()),
    };
    insert_attempt(
        db,
        &t.invite_id,
        (&pair.0, &pair.1),
        hash.as_bytes(),
        destination,
    )?;
    Ok(pair)
}
pub fn attempt(db: &Db, id: &[u8; 16]) -> Result<Option<Attempt>> {
    let mut q = db.conn().prepare(
        "SELECT request_bytes,client_key,onion_key FROM sync_join_attempts WHERE invite_id=?1",
    )?;
    let mut rows = q.query([id])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let keys = if let Some(secret) = row.get::<_, Option<[u8; 32]>>(1)? {
        Some(EnrolledArtiKeys {
            client_auth_secret_key: Zeroizing::new(secret),
            onion_secret_key: Some(Zeroizing::new(row.get(2)?)),
        })
    } else {
        None
    };
    Ok(Some((
        JoinRequest::decode(&row.get::<_, Vec<u8>>(0)?)?,
        keys,
    )))
}
pub fn clear_attempt(db: &Db, id: &[u8; 16]) -> Result<()> {
    db.conn()
        .execute("DELETE FROM sync_join_attempts WHERE invite_id=?1", [id])?;
    Ok(())
}

pub fn needs_relink(db: &Db, ws: &str) -> Result<()> {
    db.conn().execute("UPDATE sync_worksite_state SET lifecycle_state='needs_relink' WHERE worksite_id=?1 AND sync_mode='always_available_dropbox' AND lifecycle_state='active'",[ws])?;
    Ok(())
}
/// Seeds a deterministic peer_conflict_halted fixture for browser tests.
#[cfg(feature = "test-fixtures")]
pub fn seed_fixture_conflict(db: &Db, ws: &str) -> Result<()> {
    use crate::sync::crypto::{DeviceIdentity, EpochKey, KeyRotationEnvelope};
    let c = db.conn();
    let (epoch, epoch_id, _epoch_key, mut registry) = load_current_epoch_material(c, ws)?;
    let local = load_or_create_device_identity(c)?;
    let peer = DeviceIdentity::generate_named("dev-fixture-peer".into(), "Mateo's laptop".into())?;
    if registry.active_peer(&local.device_id).is_none() {
        return Err(Error::coded("sync_invalid", "No local peer."));
    }
    if registry.active_peer(&peer.device_id).is_none() {
        registry.add_peer(peer.peer_record(None, None, None))?;
        update_member_registry(c, ws, &registry)?;
    }
    let mut branch_a = registry.clone();
    branch_a.revoke_peer(&peer.device_id);
    branch_a.cutoffs.insert(
        peer.device_id.clone(),
        loro::VersionVector::default().encode(),
    );
    let mut branch_b = registry.clone();
    branch_b.revoke_peer(&local.device_id);
    branch_b.cutoffs.insert(
        local.device_id.clone(),
        loro::VersionVector::default().encode(),
    );
    let (_, bytes_a, _) = KeyRotationEnvelope::seal(
        ws,
        epoch,
        vec![epoch_id],
        epoch + 1,
        &local,
        &EpochKey::generate()?,
        &branch_a,
        std::slice::from_ref(&peer.device_id),
        Vec::new(),
        None,
    )?;
    let (_, bytes_b, _) = KeyRotationEnvelope::seal(
        ws,
        epoch,
        vec![epoch_id],
        epoch + 1,
        &peer,
        &EpochKey::generate()?,
        &branch_b,
        std::slice::from_ref(&local.device_id),
        Vec::new(),
        None,
    )?;
    apply_remote_key_rotation_on_db(db, ws, &bytes_a)?;
    apply_remote_key_rotation_on_db(db, ws, &bytes_b)?;
    Ok(())
}
