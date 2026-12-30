//! App updates: check once at launch or on demand from Settings, and install in a strict
//! safety-first order:
//!   1. Unsaved-changes question (handled by the page before calling `install_update`)
//!   2. Download and verify signature while Wobble stays usable
//!   3. Write a verified `pre-update` safety copy of the database (failure stops here)
//!   4. Stop Sync and close the database (identical to quit)
//!   5. Install and restart (a failed install leaves the old app in place and restarts it)
//!
//! All updater network, verification, and installation work lives in Rust behind these commands;
//! the webview gets zero updater permissions and no CSP changes.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

use serde::Serialize;
use tauri::Emitter;
use tauri_plugin_updater::UpdaterExt;

use crate::sync::Desktop;

pub const UPDATE_PROGRESS_EVENT: &str = "wobble://update-progress";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvailableUpdate {
    pub version: String,
    pub notes: String,
    pub pub_date: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum CheckReply {
    Disabled,
    Ignored,
    #[serde(rename_all = "camelCase")]
    UpToDate {
        current_version: String,
    },
    #[serde(rename_all = "camelCase")]
    Available {
        current_version: String,
        update: AvailableUpdate,
    },
    Failed {
        code: &'static str,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum InstallReply {
    Ignored,
    NoUpdate,
    DownloadFailed { code: &'static str },
    SafetyCopyFailed { code: &'static str },
    Installed,
    InstallFailedRestarted { code: &'static str },
}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub type CheckOutput<P> = Result<Option<(AvailableUpdate, P)>, &'static str>;

/// Host boundary for checking, downloading, backing up, shutting down, installing, and restarting.
/// Production uses [`TauriUpdateHost`]; unit tests inject a fake here.
pub trait UpdateHost: Send + Sync + 'static {
    type Pending: Send + 'static;

    fn is_enabled(&self) -> bool;
    fn is_unlocked_and_active(&self) -> bool;
    fn current_version(&self) -> String;
    fn check(&self) -> BoxFuture<'_, CheckOutput<Self::Pending>>;
    fn download<'a>(
        &'a self,
        pending: &'a Self::Pending,
    ) -> BoxFuture<'a, Result<Vec<u8>, &'static str>>;
    fn write_safety_copy(&self) -> BoxFuture<'_, Result<PathBuf, &'static str>>;
    fn shutdown_for_install(&self) -> BoxFuture<'_, ()>;
    fn apply_install<'a>(
        &'a self,
        pending: &'a Self::Pending,
        bytes: Vec<u8>,
    ) -> BoxFuture<'a, Result<(), &'static str>>;
    fn restart(&self);
}

struct InstallingGuard<'a>(&'a AtomicBool);
impl Drop for InstallingGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

pub struct UpdateController<H: UpdateHost> {
    host: H,
    pending: Mutex<Option<(AvailableUpdate, H::Pending)>>,
    installing: AtomicBool,
}

impl<H: UpdateHost> UpdateController<H> {
    pub fn new(host: H) -> Self {
        Self {
            host,
            pending: Mutex::new(None),
            installing: AtomicBool::new(false),
        }
    }

    /// Checks for a newer release without downloading it.
    pub async fn check(&self) -> CheckReply {
        if !self.host.is_enabled() {
            return CheckReply::Disabled;
        }
        if !self.host.is_unlocked_and_active() || self.installing.load(Ordering::Acquire) {
            return CheckReply::Ignored;
        }
        let current_version = self.host.current_version();
        let outcome = self.host.check().await;
        // Re-check lock after network I/O in case the app locked while checking.
        if !self.host.is_unlocked_and_active() {
            return CheckReply::Ignored;
        }
        match outcome {
            Ok(Some((info, pending))) => {
                *self
                    .pending
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) =
                    Some((info.clone(), pending));
                CheckReply::Available {
                    current_version,
                    update: info,
                }
            }
            Ok(None) => {
                *self
                    .pending
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                CheckReply::UpToDate { current_version }
            }
            Err(code) => CheckReply::Failed { code },
        }
    }

    /// Runs steps 2–5 of installing the checked update.
    pub async fn install(&self, expected_version: Option<String>) -> InstallReply {
        if !self.host.is_enabled() || !self.host.is_unlocked_and_active() {
            return InstallReply::Ignored;
        }
        if self.installing.swap(true, Ordering::AcqRel) {
            return InstallReply::Ignored;
        }
        let _guard = InstallingGuard(&self.installing);

        let entry = {
            let mut slot = self
                .pending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let matches = match (&*slot, &expected_version) {
                (Some((info, _)), Some(expected)) => info.version == *expected,
                (Some(_), None) => true,
                (None, _) => false,
            };
            if matches {
                slot.take()
            } else {
                None
            }
        };
        let Some((info, pending)) = entry else {
            return InstallReply::NoUpdate;
        };

        // Step 2: download & verify signature while Wobble stays usable.
        let bytes = match self.host.download(&pending).await {
            Ok(bytes) => bytes,
            Err(code) => {
                *self
                    .pending
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((info, pending));
                return InstallReply::DownloadFailed { code };
            }
        };

        // If the app locked while downloading, abort cleanly before touching the DB.
        if !self.host.is_unlocked_and_active() {
            *self
                .pending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((info, pending));
            return InstallReply::Ignored;
        }

        // Step 3: safety copy of the database. Any failure stops before closing anything.
        if let Err(code) = self.host.write_safety_copy().await {
            *self
                .pending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((info, pending));
            return InstallReply::SafetyCopyFailed { code };
        }

        // Step 4: stop Sync and close the database, identical to quit.
        self.host.shutdown_for_install().await;

        // Step 5: install and restart. A failed install leaves the old app in place and restarts it.
        match self.host.apply_install(&pending, bytes).await {
            Ok(()) => {
                self.host.restart();
                InstallReply::Installed
            }
            Err(code) => {
                self.host.restart();
                InstallReply::InstallFailedRestarted { code }
            }
        }
    }
}

pub struct TauriUpdateHost {
    app: tauri::AppHandle,
    desktop: Arc<Desktop>,
}

impl TauriUpdateHost {
    pub fn new(app: tauri::AppHandle, desktop: Arc<Desktop>) -> Self {
        Self { app, desktop }
    }
}

fn classify_download_error(error: &tauri_plugin_updater::Error) -> &'static str {
    let text = error.to_string().to_ascii_lowercase();
    if text.contains("signature") || text.contains("pubkey") || text.contains("minisign") {
        "update_signature_invalid"
    } else {
        "update_download_failed"
    }
}

impl UpdateHost for TauriUpdateHost {
    type Pending = tauri_plugin_updater::Update;

    fn is_enabled(&self) -> bool {
        !cfg!(debug_assertions)
    }

    fn is_unlocked_and_active(&self) -> bool {
        self.desktop.is_unlocked_and_active()
    }

    fn current_version(&self) -> String {
        self.app.package_info().version.to_string()
    }

    fn check(&self) -> BoxFuture<'_, CheckOutput<Self::Pending>> {
        Box::pin(async move {
            let updater = self.app.updater().map_err(|_| "update_check_failed")?;
            let found = updater.check().await.map_err(|_| "update_check_failed")?;
            Ok(found.map(|update| {
                let info = AvailableUpdate {
                    version: update.version.clone(),
                    notes: update.body.clone().unwrap_or_default(),
                    pub_date: update.date.map(|d| d.to_string()),
                };
                (info, update)
            }))
        })
    }

    fn download<'a>(
        &'a self,
        pending: &'a Self::Pending,
    ) -> BoxFuture<'a, Result<Vec<u8>, &'static str>> {
        Box::pin(async move {
            let app = self.app.clone();
            let downloaded = Arc::new(std::sync::atomic::AtomicU64::new(0));
            let progress_counter = downloaded.clone();
            pending
                .download(
                    move |chunk_length, content_length| {
                        let next = progress_counter
                            .fetch_add(chunk_length as u64, Ordering::Relaxed)
                            + chunk_length as u64;
                        let _ = app.emit(
                            UPDATE_PROGRESS_EVENT,
                            UpdateProgress {
                                downloaded: next,
                                total: content_length,
                            },
                        );
                    },
                    || {},
                )
                .await
                .map_err(|error| classify_download_error(&error))
        })
    }

    fn write_safety_copy(&self) -> BoxFuture<'_, Result<PathBuf, &'static str>> {
        Box::pin(async move { self.desktop.write_update_safety_copy().await })
    }

    fn shutdown_for_install(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.desktop.shutdown_for_exit().await;
        })
    }

    fn apply_install<'a>(
        &'a self,
        pending: &'a Self::Pending,
        bytes: Vec<u8>,
    ) -> BoxFuture<'a, Result<(), &'static str>> {
        Box::pin(async move {
            let pending = pending.clone();
            tokio::task::spawn_blocking(move || pending.install(&bytes))
                .await
                .map_err(|_| "update_install_failed")?
                .map_err(|_| "update_install_failed")
        })
    }

    fn restart(&self) {
        self.app.restart();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeHost {
        enabled: AtomicBool,
        unlocked: AtomicBool,
        next_update: Mutex<Result<Option<AvailableUpdate>, &'static str>>,
        download_result: Mutex<Result<Vec<u8>, &'static str>>,
        lock_during_download: AtomicBool,
        safety_copy_ok: AtomicBool,
        install_ok: AtomicBool,
        calls: Mutex<Vec<&'static str>>,
    }

    impl FakeHost {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                enabled: AtomicBool::new(true),
                unlocked: AtomicBool::new(true),
                next_update: Mutex::new(Ok(Some(AvailableUpdate {
                    version: "0.2.0".to_owned(),
                    notes: "Bug fixes.".to_owned(),
                    pub_date: Some("2026-12-29T00:00:00Z".to_owned()),
                }))),
                download_result: Mutex::new(Ok(b"signed-update-bytes".to_vec())),
                lock_during_download: AtomicBool::new(false),
                safety_copy_ok: AtomicBool::new(true),
                install_ok: AtomicBool::new(true),
                calls: Mutex::new(Vec::new()),
            })
        }

        fn calls(&self) -> Vec<&'static str> {
            self.calls.lock().unwrap().clone()
        }
    }

    struct SharedFake(Arc<FakeHost>);

    impl UpdateHost for SharedFake {
        type Pending = String;

        fn is_enabled(&self) -> bool {
            self.0.enabled.load(Ordering::Acquire)
        }

        fn is_unlocked_and_active(&self) -> bool {
            self.0.unlocked.load(Ordering::Acquire)
        }

        fn current_version(&self) -> String {
            "0.1.0".to_owned()
        }

        fn check(
            &self,
        ) -> BoxFuture<'_, Result<Option<(AvailableUpdate, Self::Pending)>, &'static str>> {
            Box::pin(async move {
                self.0.calls.lock().unwrap().push("check");
                let next = self.0.next_update.lock().unwrap().clone();
                next.map(|opt| opt.map(|info| (info.clone(), info.version)))
            })
        }

        fn download<'a>(
            &'a self,
            _pending: &'a Self::Pending,
        ) -> BoxFuture<'a, Result<Vec<u8>, &'static str>> {
            Box::pin(async move {
                self.0.calls.lock().unwrap().push("download");
                if self.0.lock_during_download.load(Ordering::Acquire) {
                    self.0.unlocked.store(false, Ordering::Release);
                }
                self.0.download_result.lock().unwrap().clone()
            })
        }

        fn write_safety_copy(&self) -> BoxFuture<'_, Result<PathBuf, &'static str>> {
            Box::pin(async move {
                self.0.calls.lock().unwrap().push("safety_copy");
                if self.0.safety_copy_ok.load(Ordering::Acquire) {
                    Ok(PathBuf::from("/tmp/wobble.sqlite.pre-update-test.sqlite"))
                } else {
                    Err("update_safety_copy_failed")
                }
            })
        }

        fn shutdown_for_install(&self) -> BoxFuture<'_, ()> {
            Box::pin(async move {
                self.0.calls.lock().unwrap().push("shutdown");
            })
        }

        fn apply_install<'a>(
            &'a self,
            _pending: &'a Self::Pending,
            _bytes: Vec<u8>,
        ) -> BoxFuture<'a, Result<(), &'static str>> {
            Box::pin(async move {
                self.0.calls.lock().unwrap().push("install");
                if self.0.install_ok.load(Ordering::Acquire) {
                    Ok(())
                } else {
                    Err("update_install_failed")
                }
            })
        }

        fn restart(&self) {
            self.0.calls.lock().unwrap().push("restart");
        }
    }

    #[tokio::test]
    async fn check_never_downloads_and_install_runs_strict_five_step_order() {
        let fake = FakeHost::new();
        let controller = UpdateController::new(SharedFake(fake.clone()));

        let checked = controller.check().await;
        assert!(matches!(checked, CheckReply::Available { .. }));
        assert_eq!(fake.calls(), vec!["check"]);

        let installed = controller.install(Some("0.2.0".to_owned())).await;
        assert_eq!(installed, InstallReply::Installed);
        assert_eq!(
            fake.calls(),
            vec![
                "check",
                "download",
                "safety_copy",
                "shutdown",
                "install",
                "restart"
            ]
        );
    }

    #[tokio::test]
    async fn failed_safety_copy_stops_before_shutdown_install_and_restart() {
        let fake = FakeHost::new();
        fake.safety_copy_ok.store(false, Ordering::Release);
        let controller = UpdateController::new(SharedFake(fake.clone()));

        assert!(matches!(
            controller.check().await,
            CheckReply::Available { .. }
        ));
        let reply = controller.install(Some("0.2.0".to_owned())).await;
        assert_eq!(
            reply,
            InstallReply::SafetyCopyFailed {
                code: "update_safety_copy_failed"
            }
        );
        assert_eq!(fake.calls(), vec!["check", "download", "safety_copy"]);
    }

    #[tokio::test]
    async fn locked_or_disabled_host_does_nothing_and_locking_mid_download_aborts() {
        let fake = FakeHost::new();
        fake.enabled.store(false, Ordering::Release);
        let controller = UpdateController::new(SharedFake(fake.clone()));
        assert_eq!(controller.check().await, CheckReply::Disabled);
        assert_eq!(controller.install(None).await, InstallReply::Ignored);
        assert!(fake.calls().is_empty());

        fake.enabled.store(true, Ordering::Release);
        fake.unlocked.store(false, Ordering::Release);
        assert_eq!(controller.check().await, CheckReply::Ignored);
        assert_eq!(controller.install(None).await, InstallReply::Ignored);
        assert!(fake.calls().is_empty());

        // Lock while downloading -> aborts cleanly before safety copy / shutdown / install.
        fake.unlocked.store(true, Ordering::Release);
        assert!(matches!(
            controller.check().await,
            CheckReply::Available { .. }
        ));
        fake.lock_during_download.store(true, Ordering::Release);
        assert_eq!(
            controller.install(Some("0.2.0".to_owned())).await,
            InstallReply::Ignored
        );
        assert_eq!(fake.calls(), vec!["check", "download"]);
    }

    #[tokio::test]
    async fn failed_download_preserves_pending_and_failed_install_restarts_old_app() {
        let fake = FakeHost::new();
        *fake.download_result.lock().unwrap() = Err("update_signature_invalid");
        let controller = UpdateController::new(SharedFake(fake.clone()));

        assert!(matches!(
            controller.check().await,
            CheckReply::Available { .. }
        ));
        assert_eq!(
            controller.install(Some("0.2.0".to_owned())).await,
            InstallReply::DownloadFailed {
                code: "update_signature_invalid"
            }
        );
        assert_eq!(fake.calls(), vec!["check", "download"]);

        // Pending update is still available for retry; if install fails after shutdown, restart runs.
        *fake.download_result.lock().unwrap() = Ok(b"signed-bytes".to_vec());
        fake.install_ok.store(false, Ordering::Release);
        assert_eq!(
            controller.install(Some("0.2.0".to_owned())).await,
            InstallReply::InstallFailedRestarted {
                code: "update_install_failed"
            }
        );
        assert_eq!(
            fake.calls(),
            vec![
                "check",
                "download",
                "download",
                "safety_copy",
                "shutdown",
                "install",
                "restart"
            ]
        );
    }
}
