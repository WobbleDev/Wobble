//! Shared wire contract. The desktop handles network commands after validation.
//! The shim may opt into local simulation. Neither path serializes key material.
use super::{
    capture::*, crypto::JoinRequest, lifecycle::worksite_sync_status, LifecycleState as Life,
    SyncMode as Mode,
};
use crate::{
    db::Db,
    handle::{Request, Response},
    request_worksite::resolve_request_worksite,
    router::{coded_message_response, json_response},
    Error, Result,
};
use serde::{Deserialize, Serialize};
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
    Enable { mode: Mode },
    Disable,
    Invite { target: String },
    Cancel { invite_id: String },
    Decline { invite_id: String },
    Approve { invite_id: String },
    Join { ticket: String, replace: bool },
    Revoke { device_id: String },
    Adopt { branch: String },
    LocalOnly,
    Acknowledge,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
struct SyncAccount {
    configured: bool,
    account_id: Option<String>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
struct SyncInvitation {
    invite_id: String,
    target: Option<String>,
    requester: Option<String>,
    expires_at: f64,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
struct SyncStatus {
    worksite_id: String,
    mode: Mode,
    lifecycle_state: Life,
    device_id: Option<String>,
    active: Vec<String>,
    revoked: Vec<String>,
    invites: Vec<SyncInvitation>,
    branches: Vec<String>,
    pending: bool,
    retrying: bool,
}
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct SyncReply {
    pub ticket: Option<String>,
    pub expires_at: Option<f64>,
    pub pending: bool,
    pub worksite_id: Option<String>,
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
fn site(db: &Db, r: &Request) -> Result<String> {
    let ws = resolve_request_worksite(db.conn(), r)?
        .map(|w| w.id)
        .unwrap_or_default();
    if r.headers
        .iter()
        .any(|(name, value)| name.eq_ignore_ascii_case("x-wobble-worksite") && value != &ws)
    {
        return Err(invalid());
    }
    Ok(ws)
}
fn status(db: &Db, ws: String) -> Result<SyncStatus> {
    let c = db.conn();
    let (mode, life) = worksite_sync_status(c, &ws)?;
    let mut s = SyncStatus {
        worksite_id: ws.clone(),
        mode,
        lifecycle_state: life,
        device_id: None,
        active: vec![],
        revoked: vec![],
        invites: vec![],
        branches: vec![],
        pending: false,
        retrying: false,
    };
    if !mode.is_enabled() || matches!(life, Life::Revoked | Life::DisconnectedAfterRestore) {
        return Ok(s);
    }
    s.device_id = load_device_identity(c)?.map(|d| d.device_id.clone());
    let registry = load_current_epoch_material(c, &ws)?.3;
    s.active = registry.active_peers.into_keys().collect();
    s.revoked = registry.revoked_device_ids.into_iter().collect();
    (s.pending, s.retrying) = c.query_row(
        "SELECT count(*)>0,coalesce(max(retry_count),0)>0 FROM sync_outbox WHERE worksite_id=?1",
        [&ws],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let mut q=c.prepare("SELECT lower(hex(invite_id)),dropbox_target,request_bytes,unixepoch(created_at)+CASE WHEN dropbox_target IS NULL THEN 1800 ELSE 172800 END FROM sync_pending_invites WHERE worksite_id=?1 ORDER BY created_at")?;
    let mut rows = q.query([&ws])?;
    while let Some(r) = rows.next()? {
        s.invites.push(SyncInvitation {
            invite_id: r.get(0)?,
            target: r.get(1)?,
            requester: r
                .get::<_, Option<Vec<u8>>>(2)?
                .map(|b| JoinRequest::decode(&b))
                .transpose()?
                .map(|j| j.joiner_device_id),
            expires_at: r.get(3)?,
        });
    }
    if life == Life::PeerConflictHalted {
        s.branches=c.prepare("SELECT lower(hex(epoch_id)) FROM sync_key_rotations WHERE worksite_id=?1 AND epoch=(SELECT max(epoch) FROM sync_key_rotations WHERE worksite_id=?1)")?.query_map([&ws],|r|r.get(0))?.collect::<rusqlite::Result<_>>()?;
    }
    Ok(s)
}
pub struct Action {
    pub ws: String,
    pub mode: Mode,
    pub command: SyncCommand,
}
pub fn parse(db: &Db, r: &Request) -> Result<Action> {
    use SyncCommand::*;
    let ws = site(db, r)?;
    let (mode, life) = worksite_sync_status(db.conn(), &ws)?;
    let body = r
        .body
        .as_deref()
        .filter(|b| b.len() < 16384)
        .ok_or_else(invalid)?;
    let command: SyncCommand = serde_json::from_str(body).map_err(|_| invalid())?;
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
        Link | Unlink => true,
        Join { replace, .. } => !replace || life == Life::DisconnectedAfterRestore,
        Enable { mode: new } => {
            !ws.is_empty()
                && new.is_enabled()
                && (life == Life::DisconnectedAfterRestore
                    || (mode == Mode::Off && life == Life::Active))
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
                },
            )?;
            relinked(db)?;
        }
        Unlink => {
            c.execute("UPDATE sync_worksite_state SET lifecycle_state='needs_relink' WHERE sync_mode='always_available_dropbox' AND lifecycle_state='active'",[])?;
            clear_dropbox_account(c)?;
        }
        Disable | Acknowledge | LocalOnly => {
            disable_worksite_sync_on_db(db, ws)?;
        }
        Adopt { branch } => {
            resolve_peer_conflict_on_db(db, ws, ConflictResolution::Adopt(parse_id(&branch)?))?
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
        Join { ticket, replace } if fixture => {
            let t = super::capture::Invite::decode(&Zeroizing::new(ticket))?;
            t.check_submission(c.query_row("SELECT unixepoch()", [], |r| r.get(0))?)?;
            let source:String=c.query_row("SELECT worksite_id FROM sync_pending_invites WHERE invite_id=?1 AND bootstrap_secret=?2",rusqlite::params![t.invite_id,t.bootstrap_secret.as_bytes()],|r|r.get(0))?;
            let id = if replace {
                ws.clone()
            } else {
                crate::worksite_persistence::create_worksite(c, &crate::id::RandomId)?.id
            };
            enable_worksite_sync_on_db(db, &id, t.mode, t.endpoint)?;
            cancel_join_invite(c, &source, &t.invite_id)?;
            reply.worksite_id = Some(id);
        }
        Cancel { invite_id } | Decline { invite_id } if fixture || a.mode == Mode::DirectArti => {
            cancel_join_invite(c, ws, &parse_id(&invite_id)?)?;
        }
        Approve { invite_id } if fixture || a.mode == Mode::DirectArti => {
            let id = parse_id::<16>(&invite_id)?;
            let bytes:Vec<u8>=c.query_row("SELECT request_bytes FROM sync_pending_invites WHERE worksite_id=?1 AND invite_id=?2",rusqlite::params![ws,id],|r|r.get(0))?;
            approve_join_request(c, ws, id, &JoinRequest::decode(&bytes)?)?;
        }
        Revoke { device_id } if fixture || a.mode == Mode::DirectArti => {
            revoke_peer_and_rotate_on_db(db, ws, &device_id, None)?;
        }
        _ => return Err(invalid()),
    }
    Ok(reply)
}
pub fn relinked(db: &Db) -> Result<()> {
    db.conn().execute("UPDATE sync_worksite_state SET lifecycle_state='active' WHERE sync_mode='always_available_dropbox' AND lifecycle_state='needs_relink'",[])?;
    Ok(())
}
pub fn dispatch(db: &Db, r: &Request, fixture: bool, configured: bool) -> Result<Response> {
    match (r.method.as_str(), r.path.as_str()) {
        ("GET", "/api/sync/account") => Ok(json_response(
            200,
            serde_json::to_value(SyncAccount {
                configured,
                account_id: load_dropbox_account(db.conn())?.map(|a| a.account_id),
            })?,
        )),
        ("GET", "/api/sync/status") => Ok(json_response(
            200,
            serde_json::to_value(status(db, site(db, r)?)?)?,
        )),
        ("POST", "/api/sync") => Ok(local(db, parse(db, r)?, fixture)?.response()),
        _ => Err(invalid()),
    }
}

/// Resume the same nonce and ephemeral identity even after restarting the app.
pub type Attempt = (JoinRequest, Option<EnrolledArtiKeys>);
pub fn save_attempt(db: &Db, id: &[u8; 16], (request, keys): &Attempt) -> Result<()> {
    db.conn().execute(
        "INSERT INTO sync_join_attempts VALUES (?1,?2,?3,?4,NULL)",
        rusqlite::params![
            id,
            request.encode()?,
            keys.as_ref().map(|k| k.client_auth_secret_key.as_slice()),
            keys.as_ref()
                .and_then(|k| k.onion_secret_key.as_ref())
                .map(|k| k.as_slice())
        ],
    )?;
    Ok(())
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

pub fn confirm_destination(db: &Db, id: &[u8; 16], destination: Option<&str>) -> Result<()> {
    db.conn().execute(
        "UPDATE sync_join_attempts SET replace_worksite=?2 WHERE invite_id=?1",
        rusqlite::params![id, destination],
    )?;
    Ok(())
}
