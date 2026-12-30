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
    actions::{action_effect, Call, Effect, Reply},
    db::Db,
    handle::App,
    id::RandomId,
};
use wobble_sync::{Host, SyncCoordinator};

#[derive(Clone)]
struct Core {
    app: Arc<Mutex<Option<App>>>,
    handle: Arc<std::sync::OnceLock<tauri::AppHandle>>,
    retrying: Arc<Mutex<std::collections::BTreeSet<String>>>,
    reachable: Arc<Mutex<std::collections::BTreeMap<String, std::collections::BTreeSet<String>>>>,
    /// The Worksites the page was told to read delivery again, for tests to see.
    #[cfg(test)]
    woken: Arc<Mutex<Vec<String>>>,
}
mod actions;
impl Core {
    pub(super) fn is_app_locked(&self) -> bool {
        self.app
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .is_some_and(App::is_app_locked)
    }
}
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
        #[cfg(test)]
        self.woken
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(ws.to_owned());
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
    launch_store: crate::touch_id_launch::TouchIdLaunchStore,
    exiting: AtomicBool,
    cancel_actions: tokio::sync::Notify,
}
impl Desktop {
    pub fn new(app: App) -> Arc<Self> {
        let launch_store = crate::touch_id_launch::TouchIdLaunchStore::platform(app.db_path());
        Self::build(app, launch_store)
    }

    #[cfg(test)]
    pub fn new_with_launch_cipher(
        app: App,
        cipher: Arc<dyn crate::touch_id_launch::LaunchCipher>,
    ) -> Arc<Self> {
        let launch_store = crate::touch_id_launch::TouchIdLaunchStore::new(app.db_path(), cipher);
        Self::build(app, launch_store)
    }

    fn build(app: App, launch_store: crate::touch_id_launch::TouchIdLaunchStore) -> Arc<Self> {
        let state = std::path::Path::new(app.db_path()).with_file_name("arti-state");
        let core = Core {
            app: Arc::new(Mutex::new(Some(app))),
            handle: Arc::default(),
            retrying: Arc::default(),
            reachable: Arc::default(),
            #[cfg(test)]
            woken: Arc::default(),
        };
        // Public application key only. An unconfigured build cannot contact Dropbox.
        let key = option_env!("WOBBLE_DROPBOX_CLIENT_ID").unwrap_or_default();
        let coordinator = SyncCoordinator::dropbox(core.clone(), key.to_owned()).with_direct(state);
        Arc::new(Self {
            core,
            coordinator,
            launch_store,
            exiting: AtomicBool::new(false),
            cancel_actions: Default::default(),
        })
    }

    pub fn emit_to(&self, app: tauri::AppHandle) {
        let _ = self.core.handle.set(app);
    }
    /// Locks the core on a system sleep/session/screen-lock notice if `lockOnSleep` is enabled.
    /// Returns true if the core locked.
    #[allow(dead_code)]
    pub fn handle_system_notice(&self, notice: crate::system_lock::SystemNotice) -> bool {
        if !crate::system_lock::should_lock_for_notice(notice, true) {
            return false;
        }
        let state = self
            .core
            .app
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.as_ref().is_some_and(App::lock_if_sleep_enabled)
    }

    /// Returns the current app-lock generation if the core is locked while running.
    pub fn app_lock_generation(&self) -> Option<u64> {
        let state = self
            .core
            .app
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.as_ref().and_then(App::app_lock_generation)
    }

    /// Whether the user has enabled Touch ID unlock in Settings -> Security.
    pub fn touch_id_unlock_enabled(&self) -> bool {
        let state = self
            .core
            .app
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.as_ref().is_some_and(App::touch_id_unlock_enabled)
    }

    /// Host-only unlock after a verified Touch ID prompt. Refuses if the core is no longer
    /// locked at `expected_generation` or if Touch ID unlock is disabled.
    pub fn unlock_from_host(&self, expected_generation: u64) -> bool {
        let state = self
            .core
            .app
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state
            .as_ref()
            .is_some_and(|app| app.unlock_from_host(expected_generation))
    }

    pub fn touch_id_launch_available(&self) -> bool {
        self.launch_store.is_available()
    }

    pub fn touch_id_launch_ready(&self) -> bool {
        self.launch_store.has_sealed_file()
    }

    /// Whether the database is open and not covered by the app lock.
    pub fn is_unlocked_and_active(&self) -> bool {
        let state = self
            .core
            .app
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.as_ref().is_some_and(|app| {
            !app.is_app_locked() && matches!(app.boot_state(), wobble_core::key::BootState::Open)
        })
    }

    /// Writes a verified `pre-update` safety copy beside the live database on a blocking thread.
    pub async fn write_update_safety_copy(&self) -> Result<std::path::PathBuf, &'static str> {
        let core = self.core.clone();
        tokio::task::spawn_blocking(move || {
            let state = core
                .app
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let app = state.as_ref().ok_or("update_safety_copy_failed")?;
            app.write_update_safety_copy()
                .map_err(|_| "update_safety_copy_failed")
        })
        .await
        .unwrap_or(Err("update_safety_copy_failed"))
    }

    /// Claims the one-shot shutdown slot. Returns `false` if shutdown is already underway.
    pub fn begin_shutdown(&self) -> bool {
        if self.exiting.swap(true, Ordering::AcqRel) {
            return false;
        }
        self.cancel_actions.notify_one();
        true
    }

    /// Drains Sync, closes the database, and wipes in-memory credentials. Shared between normal
    /// quit and step 4 of installing an update so both follow the exact same shutdown path.
    pub async fn finish_shutdown(self: &Arc<Self>) {
        let desktop = self.clone();
        let mut cleanup = tokio::spawn(async move { desktop.drain_and_scrub().await });
        // Also bound a blocked filesystem or an already-running restore.
        if tokio::time::timeout(Duration::from_millis(2700), &mut cleanup)
            .await
            .is_err()
        {
            cleanup.abort();
        }
    }

    pub async fn shutdown_for_exit(self: &Arc<Self>) {
        if self.begin_shutdown() {
            self.finish_shutdown().await;
        }
    }

    /// Verifies `passphrase` against the open, unlocked encrypted database and seals it with a
    /// Secure Enclave key beside the database. Writes no file if the passphrase is wrong.
    pub fn enable_touch_id_launch(
        &self,
        passphrase: zeroize::Zeroizing<String>,
    ) -> crate::touch_id_launch::TouchIdLaunchEnableOutcome {
        if !self.launch_store.is_available() {
            return crate::touch_id_launch::TouchIdLaunchEnableOutcome::Unavailable;
        }
        let verified = {
            let state = self
                .core
                .app
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state
                .as_ref()
                .is_some_and(|app| app.verify_open_passphrase(&passphrase))
        };
        if !verified {
            return crate::touch_id_launch::TouchIdLaunchEnableOutcome::WrongPassphrase;
        }
        match self.launch_store.seal_and_write(&passphrase) {
            Ok(()) => crate::touch_id_launch::TouchIdLaunchEnableOutcome::Enabled,
            Err(_) => crate::touch_id_launch::TouchIdLaunchEnableOutcome::Unavailable,
        }
    }

    pub fn disable_touch_id_launch(&self) {
        self.launch_store.delete_file();
    }

    /// Opens the sealed passphrase via Touch ID and runs the core's ordinary `unlock` action so
    /// Sync starts and window restoration runs. The passphrase never reaches the page.
    pub async fn unlock_at_launch_with_touch_id(
        &self,
        reason: String,
    ) -> (
        crate::touch_id_launch::TouchIdLaunchUnlockResult,
        Option<bool>,
    ) {
        use crate::touch_id::TouchIdOutcome;
        use crate::touch_id_launch::TouchIdLaunchUnlockResult;

        let store = self.launch_store.clone();
        let opened = tokio::task::spawn_blocking(move || store.open_secret(&reason))
            .await
            .unwrap_or(Err(TouchIdOutcome::Unavailable));
        let passphrase = match opened {
            Ok(secret) => secret,
            Err(outcome) => {
                return (
                    TouchIdLaunchUnlockResult {
                        outcome,
                        status: None,
                    },
                    None,
                );
            }
        };

        let unlock_call = Call {
            action: "unlock".to_owned(),
            input: serde_json::json!({ "passphrase": passphrase.as_str() }),
            worksite: None,
            locale: None,
        };
        let reply = self.call(unlock_call).await;
        drop(passphrase);

        match reply {
            Ok((Reply::Done { value, .. }, preference)) => (
                TouchIdLaunchUnlockResult {
                    outcome: TouchIdOutcome::Unlocked,
                    status: Some(value),
                },
                preference,
            ),
            Ok((Reply::Failed(failure), _)) => {
                if failure.code == wobble_core::key::WRONG_KEY_CODE {
                    self.launch_store.delete_file();
                }
                (
                    TouchIdLaunchUnlockResult {
                        outcome: TouchIdOutcome::Unavailable,
                        status: None,
                    },
                    None,
                )
            }
            Err(_) => (
                TouchIdLaunchUnlockResult {
                    outcome: TouchIdOutcome::Unavailable,
                    status: None,
                },
                None,
            ),
        }
    }

    /// Runs one action, with the care for Sync that its effect asks.
    pub async fn call(&self, call: Call) -> Result<(Reply, Option<bool>), &'static str> {
        if matches!(call.action.as_str(), "syncAccount" | "syncStatus" | "sync") {
            return Ok((self.sync_call(call).await, None));
        }
        let delete_launch = crate::touch_id_launch::should_delete_launch_file_after_action(
            &call.action,
            &call.input,
        );
        let result = self
            .call_with(call, |app, call| app.call(call, &RandomId))
            .await;
        if delete_launch && matches!(&result, Ok((Reply::Done { .. }, _))) {
            self.launch_store.delete_file();
        }
        result
    }

    async fn call_with(
        &self,
        call: Call,
        run: impl FnOnce(&App, Call) -> Reply + Send + 'static,
    ) -> Result<(Reply, Option<bool>), &'static str> {
        let effect = action_effect(&call.action).unwrap_or(Effect::Read);
        let worksite = call.worksite.clone();
        let done = |reply: &Reply| matches!(reply, Reply::Done { .. });
        self.with_app(effect, worksite, move |app| run(app, call), done)
            .await
    }

    /// Does `work` on the app, around what its effect asks of Sync.
    async fn with_app<R: Send + 'static>(
        &self,
        effect: Effect,
        worksite: Option<String>,
        work: impl FnOnce(&App) -> R + Send + 'static,
        succeeded: impl Fn(&R) -> bool,
    ) -> Result<(R, Option<bool>), &'static str> {
        let unlock = effect == Effect::Unlocks;
        let destructive = effect == Effect::ReplacesData;
        let changed = worksite.filter(|_| effect == Effect::Save);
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
            let response = work(app);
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
                && matches!(&result,Ok((r,_)) if succeeded(r))
                && self.coordinator.purge_if_unused().await.is_err()
            {
                eprintln!("Wobble could not clean up the Direct Sync cache.");
            }
            let resumed = if unlock && matches!(&result,Ok((r,_)) if succeeded(r)) {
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
        if !self.desktop.begin_shutdown() {
            return;
        }
        let desktop = self.desktop.clone();
        let shell = self.shell.clone();
        // Both QuitGate paths can call this, including from the macOS main thread.
        tauri::async_runtime::spawn(async move {
            desktop.finish_shutdown().await;
            shell.exit_now();
        });
    }
}

#[cfg(test)]
mod tests;
