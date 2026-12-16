//! The shell and sync workers share one unlocked App. The outer async barrier
//! drains workers before any operation that can close or replace its connection.
use crate::quit::{QuitHost, QUIT_REQUESTED_EVENT};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::Duration;
use tauri::Emitter;
use wobble_core::{
    db::Db,
    handle::{App, Request, Response},
    id::RandomId,
};
use wobble_sync::{Host, SyncCoordinator};

#[derive(Clone)]
struct Core {
    app: Arc<Mutex<Option<App>>>,
    handle: Arc<std::sync::OnceLock<tauri::AppHandle>>,
    retrying: Arc<Mutex<std::collections::BTreeSet<String>>>,
    reachable: Arc<Mutex<std::collections::BTreeMap<String, std::collections::BTreeSet<String>>>>,
}
mod actions;
impl Host for Core {
    fn retrying(&self, ws: &str, retry: bool) {
        let changed = {
            let mut set = self
                .retrying
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if retry {
                set.insert(ws.to_owned())
            } else {
                set.remove(ws)
            }
        };
        if changed {
            self.delivery_updated(ws)
        }
    }
    fn delivery_updated(&self, ws: &str) {
        if let Some(app) = self.handle.get() {
            let _ = app.emit(
                "wobble://sync-delivery",
                serde_json::json!({"worksiteId":ws}),
            );
        }
    }
    fn peer_reachable(&self, ws: &str, peer: &str, reachable: bool) {
        let changed = {
            let mut all = self
                .reachable
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let set = all.entry(ws.to_owned()).or_default();
            if reachable {
                set.insert(peer.to_owned())
            } else {
                set.remove(peer)
            }
        };
        if changed {
            self.delivery_updated(ws)
        }
    }
    fn sync_updated(&self, ws: &str) {
        if let Some(app) = self.handle.get() {
            let Ok((_, life)) = self
                .with_db(|db| wobble_core::sync::lifecycle::worksite_sync_status(db.conn(), ws))
            else {
                return;
            };
            let _ = app.emit(
                "wobble://sync-updated",
                serde_json::json!({"worksiteId":ws,"lifecycleState":life}),
            );
        }
    }
    fn with_db<T>(
        &self,
        work: impl FnOnce(&Db) -> wobble_core::Result<T>,
    ) -> wobble_sync::Result<T> {
        let app = self
            .app
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(app
            .as_ref()
            .ok_or(wobble_sync::Error::Inactive)?
            .with_sync_db(work)?)
    }
}

pub struct Desktop {
    core: Core,
    coordinator: SyncCoordinator<Core>,
    exiting: AtomicBool,
    cancel_actions: tokio::sync::Notify,
}
impl Desktop {
    pub fn new(app: App) -> Arc<Self> {
        let state = std::path::Path::new(app.db_path()).with_file_name("arti-state");
        let core = Core {
            app: Arc::new(Mutex::new(Some(app))),
            handle: Arc::default(),
            retrying: Arc::default(),
            reachable: Arc::default(),
        };
        // Public application key only. An unconfigured build cannot contact Dropbox.
        let key = option_env!("WOBBLE_DROPBOX_CLIENT_ID").unwrap_or_default();
        let coordinator = SyncCoordinator::dropbox(core.clone(), key.to_owned()).with_direct(state);
        Arc::new(Self {
            core,
            coordinator,
            exiting: AtomicBool::new(false),
            cancel_actions: Default::default(),
        })
    }

    pub fn emit_to(&self, app: tauri::AppHandle) {
        let _ = self.core.handle.set(app);
    }
    pub async fn dispatch(
        &self,
        request: Request,
    ) -> Result<(Response, Option<bool>), &'static str> {
        if matches!(
            request.path.as_str(),
            "/api/sync" | "/api/sync/account" | "/api/sync/status"
        ) {
            return Ok((self.sync_route(request).await, None));
        }
        self.dispatch_with(request, |app, request| app.handle(request, &RandomId))
            .await
    }

    async fn dispatch_with(
        &self,
        request: Request,
        handle: impl FnOnce(&App, &Request) -> Response + Send + 'static,
    ) -> Result<(Response, Option<bool>), &'static str> {
        let route = (request.method.as_str(), request.path.as_str());
        let unlock = matches!(route, ("POST", "/api/boot-unlock" | "/api/boot-create"));
        let destructive = matches!(
            route,
            (
                "POST",
                "/api/restore" | "/api/boot-change-passphrase" | "/api/erase"
            ) | ("DELETE", "/api/worksite")
        );
        let changed = if !unlock && !destructive && request.method != "GET" {
            request
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("x-wobble-worksite"))
                .map(|(_, v)| v.clone())
        } else {
            None
        };
        let barrier = if destructive || unlock {
            Some(self.coordinator.quiesce().await)
        } else {
            None
        };
        let core = self.core.clone();
        let result = tokio::task::spawn_blocking(move || {
            let state = core
                .app
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let app = state.as_ref().ok_or("Wobble is closing.")?;
            let response = handle(app, &request);
            let preference = if unlock {
                app.unlocked_window_preference().ok().flatten()
            } else {
                None
            };
            Ok((response, preference))
        })
        .await
        // A JoinError (including a panicking handler) must also pass the barrier below.
        .unwrap_or(Err("The database request could not complete."));
        if let Some(ws) = changed {
            self.core.delivery_updated(&ws);
        }
        // A failed lifecycle request may have left the original database open.
        // Re-read active enrollments in either case. Local deletion has no remote action.
        if let Some(guard) = barrier {
            if destructive
                && matches!(&result,Ok((r,_)) if r.status==200)
                && self.coordinator.purge_if_unused().await.is_err()
            {
                eprintln!("Wobble could not clean up the Direct Sync cache.");
            }
            let resumed = if unlock && matches!(&result,Ok((r,_)) if r.status==200) {
                drop(guard);
                self.coordinator.start_after_unlock().await
            } else {
                guard.resume()
            };
            if resumed.is_err() {
                eprintln!("Wobble could not resume sync.");
            }
        }
        result
    }

    async fn drain_and_scrub(&self) {
        // Dropping the timed-out future discards all in-flight requests and
        // zeroizing access tokens. Undelivered envelopes remain in SQLCipher.
        let _ =
            tokio::time::timeout(Duration::from_millis(2200), self.coordinator.shutdown()).await;
        let mut barrier = self.coordinator.quiesce().await;
        barrier.stop();
        // Closing the sole App drops OpenDatabase and its Zeroizing credential.
        let core = self.core.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let app = core
                .app
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            drop(app);
        })
        .await;
    }
}

pub trait Shell: Clone + Send + Sync + 'static {
    fn request_quit(&self);
    fn exit_now(&self);
}
impl Shell for tauri::AppHandle {
    fn request_quit(&self) {
        let _ = self.emit(QUIT_REQUESTED_EVENT, ());
    }
    fn exit_now(&self) {
        self.exit(0);
    }
}

pub struct TauriHost<S = tauri::AppHandle> {
    pub shell: S,
    pub desktop: Arc<Desktop>,
}
impl<S: Shell> QuitHost for TauriHost<S> {
    fn emit_quit_requested(&self) {
        self.shell.request_quit();
    }
    fn exit(&self) {
        if self.desktop.exiting.swap(true, Ordering::AcqRel) {
            return;
        }
        self.desktop.cancel_actions.notify_one();
        let desktop = self.desktop.clone();
        let shell = self.shell.clone();
        // Both QuitGate paths can call this, including from the macOS main thread.
        tauri::async_runtime::spawn(async move {
            let mut cleanup = tokio::spawn(async move { desktop.drain_and_scrub().await });
            // Also bound a blocked filesystem or an already-running restore.
            if tokio::time::timeout(Duration::from_millis(2700), &mut cleanup)
                .await
                .is_err()
            {
                cleanup.abort();
            }
            shell.exit_now();
        });
    }
}

#[cfg(test)]
mod tests;
