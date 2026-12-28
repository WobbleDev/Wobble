use super::{Core, Desktop};
use wobble_core::{
    actions::{Call, Reply},
    sync::{
        api::{self, Action, SyncCommand, SyncReply},
        capture::{self, list_synced_worksites},
        SyncMode,
    },
};
use wobble_sync::{
    arti::protocol,
    oauth::{validate_browser_url, PendingOAuth},
    DropboxApiTransport, Error, Host, Result,
};
use zeroize::Zeroizing;
const KEY: &str = match option_env!("WOBBLE_DROPBOX_CLIENT_ID") {
    Some(k) => k,
    None => "",
};

fn code(e: Error) -> &'static str {
    match e {
        Error::Core(c) => c,
        Error::UnverifiedEmail => "email_unverified",
        Error::EmailMismatch => "email_mismatch",
        Error::RevokedDuringInvite | Error::NotMember => "sync_invite_revoked",
        Error::Expired => "sync_invite_expired",
        Error::MissingAccount | Error::OAuth => "sync_missing_account",
        _ => "sync_unavailable",
    }
}
fn done<T: serde::Serialize>(value: T) -> Reply {
    match serde_json::to_value(value) {
        Ok(value) => Reply::Done { value, edit: None },
        Err(_) => failed("sync_invalid"),
    }
}

fn failed(code: &'static str) -> Reply {
    Reply::Failed(api::sync_failure(code))
}

impl Desktop {
    pub(super) async fn sync_call(&self, call: Call) -> Reply {
        if self.core.is_app_locked() {
            return wobble_core::actions::app_locked_reply();
        }
        match call.action.as_str() {
            "syncAccount" => match self
                .core
                .with_db(|db| api::account(db.conn(), !KEY.is_empty()))
            {
                Ok(account) => done(account),
                Err(e) => failed(code(e)),
            },
            "syncStatus" => {
                let mut status = match self
                    .core
                    .with_db(|db| api::status_value(db, call.worksite.as_deref()))
                {
                    Ok(status) => status,
                    Err(e) => return failed(code(e)),
                };
                if status.mode != SyncMode::Off
                    && self
                        .core
                        .retrying
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .contains(&status.worksite_id)
                {
                    status.retrying = true;
                }
                let reachable = self
                    .core
                    .reachable
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get(&status.worksite_id)
                    .cloned()
                    .unwrap_or_default();
                for peer in &mut status.peers {
                    peer.reachable = reachable.contains(&peer.device_id);
                }
                done(status)
            }
            "sync" => {
                let command: SyncCommand = match serde::Deserialize::deserialize(&call.input) {
                    Ok(command) => command,
                    Err(_) => return failed("sync_invalid"),
                };
                let worksite = call.worksite.as_deref();
                if matches!(command, SyncCommand::Inspect { .. }) {
                    let reply = self.core.with_db(|db| {
                        let action = api::parse(db, worksite, command)?;
                        api::local(db, action, false)
                    });
                    return match reply {
                        Ok(reply) => done(reply),
                        Err(e) => failed(code(e)),
                    };
                }
                let mut guard = self.coordinator.quiesce().await;
                if self.exiting.load(std::sync::atomic::Ordering::Acquire) {
                    guard.stop();
                    return failed("sync_unavailable");
                }
                let result = match self.core.with_db(|db| api::parse(db, worksite, command)) {
                    Ok(action) => {
                        tokio::select! {
                            _ = self.cancel_actions.notified() => {
                                guard.stop();
                                return failed("sync_unavailable");
                            }
                            result = tokio::time::timeout(
                                std::time::Duration::from_secs(180),
                                self.execute(action),
                            ) => result.unwrap_or(Err(Error::Timeout)),
                        }
                    }
                    Err(e) => Err(e),
                };
                let cleanup = self.coordinator.purge_if_unused().await;
                let resumed = guard.resume();
                match result.and_then(|reply| {
                    cleanup?;
                    resumed?;
                    Ok(reply)
                }) {
                    Ok(reply) => done(reply),
                    Err(e) => failed(code(e)),
                }
            }
            _ => failed("sync_invalid"),
        }
    }
    fn dropbox(&self) -> Result<DropboxApiTransport<Core>> {
        if KEY.is_empty() {
            return Err(Error::MissingAccount);
        }
        DropboxApiTransport::new(self.core.clone(), KEY)
    }
    async fn execute(&self, a: Action) -> Result<SyncReply> {
        use SyncCommand::*;
        let ws = &a.ws;
        let dropbox = a.mode == SyncMode::AlwaysAvailableDropbox;
        match a.command {
            Link => {
                let transport = self.dropbox()?;
                let pending = PendingOAuth::bind(KEY).await?;
                let url = pending.browser_url()?;
                validate_browser_url(&url)?;
                #[cfg(target_os = "macos")]
                let mut open = std::process::Command::new("/usr/bin/open");
                #[cfg(target_os = "windows")]
                let mut open = std::process::Command::new("explorer.exe");
                #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                let mut open = std::process::Command::new("xdg-open");
                let mut child = open.arg(url.as_str()).spawn().map_err(|_| Error::OAuth)?;
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                transport.authorize(pending).await?;
                self.core.with_db(api::relinked)?;
            }
            Enable {
                mode: SyncMode::AlwaysAvailableDropbox,
            } => {
                let transport = self.dropbox()?;
                if let Some(id) = self.core.with_db(|db| {
                    capture::found_from_restore(db, ws, SyncMode::AlwaysAvailableDropbox, None)
                })? {
                    transport.resume_enable(&id).await?;
                    return Ok(SyncReply {
                        worksite_id: Some(id),
                        ..Default::default()
                    });
                }
                transport.enable(ws).await?
            }
            Invite { target } if dropbox => {
                return Ok(SyncReply::invitation(
                    self.dropbox()?.invite(ws, &target).await?,
                )?)
            }
            Cancel { invite_id } if dropbox => {
                self.dropbox()?
                    .cancel(ws, &api::parse_id(&invite_id)?)
                    .await?
            }
            Decline { invite_id } if dropbox => {
                self.dropbox()?
                    .decline(ws, &api::parse_id(&invite_id)?)
                    .await?
            }
            Approve { invite_id } if dropbox => {
                self.dropbox()?
                    .approve_pending(ws, api::parse_id(&invite_id)?)
                    .await?
            }
            Revoke { device_id } if dropbox => self.dropbox()?.revoke(ws, &device_id).await?,
            Join {
                ticket, replace, ..
            } => {
                return self
                    .join(
                        capture::Invite::decode(&Zeroizing::new(ticket))?,
                        replace.then_some(ws.as_str()),
                    )
                    .await
            }
            _ => return self.core.with_db(|db| api::local(db, a, false)),
        }
        Ok(SyncReply::default())
    }
    async fn join(&self, t: capture::Invite, destination: Option<&str>) -> Result<SyncReply> {
        let id = &t.invite_id;
        let before = self.core.with_db(|db| list_synced_worksites(db.conn()))?;
        let (request, keys) = self
            .core
            .with_db(|db| api::prepare_join(db, &t, destination))?;
        request.verify(&t.worksite_tag, &t.bootstrap_secret)?;
        let replace = destination.is_some();
        let joined = if let Some(keys) = keys {
            let tor = self.coordinator.tor().ok_or(Error::Inactive)?;
            let auth = capture::ticket_access(t.bootstrap_secret.as_bytes());
            let mut stream = tor
                .connect(t.endpoint.as_deref().ok_or(Error::Protocol)?, &auth)
                .await?;
            protocol::join(&self.core, &mut *stream, &t, &request, &keys, replace).await?
        } else {
            let transport = self.dropbox()?;
            transport.ensure_mounted(&t).await?;
            match transport.receive_approval(&t, &request, replace).await {
                Ok(()) => true,
                Err(Error::NotFound) => false,
                Err(e) => return Err(e),
            }
        };
        let mut reply = SyncReply {
            pending: !joined,
            ..Default::default()
        };
        if joined {
            self.core.with_db(|db| api::clear_attempt(db, id))?;
            reply.worksite_id = self
                .core
                .with_db(|db| list_synced_worksites(db.conn()))?
                .into_iter()
                .find(|w| !before.iter().any(|s| s.worksite_id == w.worksite_id))
                .map(|w| w.worksite_id);
        } else {
            reply.safety_number = Some(wobble_core::sync::crypto::join_safety_number(&request)?);
        }
        Ok(reply)
    }
}
