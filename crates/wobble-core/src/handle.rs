//! The app: the database's lifecycle, and the one way in, [`App::call`].

use serde::Serialize;
use serde_json::json;

use crate::actions;
use crate::db::Db;
use crate::id::IdSource;
use crate::Error;

/// Success body for `readLogs`: whether a log file is active and its newest lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct RecentLogs {
    pub available: bool,
    pub lines: Vec<String>,
}

/// One mutable lifecycle, serialized by the host request mutex. Interior mutability
/// preserves the app's `&self` API without adding a second mutex or split state.
pub(crate) enum AppState {
    Unavailable(crate::key::BootState),
    /// Explicit compatibility constructor for ephemeral tests and intentional legacy
    /// fixtures. Native/shim startup use `locked` once 03–05 activate together.
    Legacy(Result<Db, Error>),
    Encrypted {
        opened: crate::open_database::OpenDatabase,
        locked: bool,
        lock_generation: u64,
    },
}

impl AppState {
    /// Whether a passphrase opened this app. Its database can still be closed, after an operation
    /// that failed part-way.
    pub(crate) fn is_unlocked(&self) -> bool {
        matches!(self, AppState::Encrypted { .. })
    }

    /// Whether the open app is covered by the app lock.
    pub(crate) fn is_app_locked(&self) -> bool {
        matches!(self, AppState::Encrypted { locked: true, .. })
    }

    /// The open database with its passphrase, or why there is none.
    pub(crate) fn open_db(&self) -> actions::Answer<(&Db, Option<&crate::key::Secret>)> {
        match self {
            AppState::Unavailable(crate::key::BootState::Locked { .. }) => Err(
                actions::Failure::new(crate::key::BOOT_LOCKED_CODE, crate::key::LOCKED_MESSAGE),
            ),
            AppState::Unavailable(_) => Err(actions::Failure::new(
                "database_recovery_required",
                "Database recovery is required.",
            )),
            AppState::Legacy(Ok(db)) => Ok((db, None)),
            AppState::Legacy(Err(error)) => Err(actions::Failure::new(
                error.code().unwrap_or("unexpected"),
                &error.to_string(),
            )),
            AppState::Encrypted { opened, .. } => Ok((opened.db()?, Some(opened.secret()))),
        }
    }
}

pub struct App {
    state: std::cell::RefCell<AppState>,
    path: String,
    log: Option<crate::event_log::EventLog>,
}

#[derive(serde::Deserialize)]
#[serde(transparent)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(type = "string"))]
pub(crate) struct SecretText(String);
impl std::ops::Deref for SecretText {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}
impl Drop for SecretText {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.0.zeroize();
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct CreateData {
    passphrase: SecretText,
    confirm: SecretText,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct Unlock {
    passphrase: SecretText,
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(optional))]
    confirm: Option<SecretText>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct UnlockApp {
    passphrase: SecretText,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct ChangePassphrase {
    current: SecretText,
    next: SecretText,
    confirm: SecretText,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct Restore {
    path: String,
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(optional))]
    source_passphrase: Option<SecretText>,
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<bool>"))]
    legacy: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct SafetyCopyReceipt {
    pub safety_copy_path: String,
}

fn to_secret(value: &str) -> crate::Result<crate::key::Secret> {
    crate::key::Secret::from_passphrase(value)
        .map_err(|message| Error::coded("boot_invalid_request", message))
}

fn to_new_secret(value: &str, confirm: &str) -> crate::Result<crate::key::Secret> {
    crate::key::Secret::validate_new(value, confirm)
        .map_err(|message| Error::coded("boot_invalid_request", message))
}

fn status_output(
    state: &AppState,
    path: &str,
    conversion: Option<crate::key::ConversionReceipt>,
) -> crate::key::BootStatus {
    match App::status(state, path) {
        crate::key::BootState::Open => crate::key::BootStatus::Open {
            encrypted: matches!(state, AppState::Encrypted { .. }),
            conversion,
        },
        crate::key::BootState::Locked {
            first_run,
            legacy_plaintext,
            marker_pending,
            app_locked,
            ..
        } => crate::key::BootStatus::Locked {
            first_run,
            legacy_plaintext,
            marker_pending,
            app_locked,
        },
        crate::key::BootState::Failed {
            reason,
            recovery_path,
        } => crate::key::BootStatus::Failed {
            reason,
            recovery_path,
        },
    }
}

fn update_unavailable_on_boot_error(state: &mut AppState, path: &str, error: &Error) {
    if !matches!(state, AppState::Unavailable(_)) {
        return;
    }
    let status = if error.code() == Some("database_recovery_required") {
        let marker = crate::key::marker_path(std::path::Path::new(path));
        crate::key::BootState::Failed {
            reason: "Database recovery is required.".to_owned(),
            recovery_path: Some(
                if marker.exists() {
                    marker
                } else {
                    std::path::PathBuf::from(path)
                }
                .to_string_lossy()
                .into_owned(),
            ),
        }
    } else {
        crate::key::describe_boot_state(path)
    };
    *state = AppState::Unavailable(status);
}

fn operation_failure(state: &AppState, path: &str, error: &Error) -> actions::Failure {
    let code = error.code().unwrap_or("unexpected");
    let message = error.to_string();
    if matches!(
        error.code(),
        Some("boot_invalid_request" | "boot_state_conflict" | crate::key::WRONG_KEY_CODE)
    ) {
        return actions::Failure::new(code, &message);
    }
    let recovery = match state {
        AppState::Encrypted { opened, .. } => {
            opened.retained_recovery().map(std::path::Path::to_owned)
        }
        _ => crate::key::read_marker(std::path::Path::new(path))
            .ok()
            .flatten()
            .and_then(|marker| {
                let candidate = std::path::PathBuf::from(marker.recovery_path);
                if crate::key::file_hash_hex(&candidate).ok().as_ref()
                    == marker.recovery_hash.as_ref()
                    && marker.recovery_hash.is_some()
                {
                    Some(candidate)
                } else {
                    None
                }
            }),
    };
    match recovery {
        Some(recovery) => {
            actions::Failure::with_details(code, &message, json!({ "recoveryPath": recovery }))
        }
        None => actions::Failure::new(code, &message),
    }
}

pub(crate) fn boot_status(
    ctx: &mut actions::AppCtx,
    _: (),
) -> actions::Answer<crate::key::BootStatus> {
    Ok(status_output(ctx.state, ctx.path, None))
}

pub(crate) fn lock(ctx: &mut actions::AppCtx, _: ()) -> actions::Answer<crate::key::BootStatus> {
    match ctx.state {
        AppState::Encrypted {
            opened,
            locked,
            lock_generation,
        } => {
            if let Err(error) = opened.db() {
                return Err(operation_failure(ctx.state, ctx.path, &error));
            }
            *locked = true;
            *lock_generation = lock_generation.wrapping_add(1);
            Ok(status_output(ctx.state, ctx.path, None))
        }
        AppState::Unavailable(crate::key::BootState::Locked { .. }) => Err(actions::Failure::new(
            crate::key::BOOT_LOCKED_CODE,
            crate::key::LOCKED_MESSAGE,
        )),
        AppState::Unavailable(_) => Err(actions::Failure::new(
            "database_recovery_required",
            "Database recovery is required.",
        )),
        AppState::Legacy(_) => Err(actions::Failure::new(
            "boot_state_conflict",
            "Wobble cannot lock without an encrypted database.",
        )),
    }
}

pub(crate) fn unlock_app(
    ctx: &mut actions::AppCtx,
    input: UnlockApp,
) -> actions::Answer<crate::key::BootStatus> {
    if !ctx.state.is_app_locked() {
        return Err(actions::Failure::new(
            "boot_state_conflict",
            "Wobble is not locked.",
        ));
    }
    let candidate = to_secret(&input.passphrase)
        .map_err(|error| operation_failure(ctx.state, ctx.path, &error))?;
    let AppState::Encrypted { opened, locked, .. } = ctx.state else {
        return Err(actions::Failure::new(
            "boot_state_conflict",
            "Wobble is not locked.",
        ));
    };
    if !opened.secret().matches(&candidate) {
        return Err(actions::Failure::new(
            crate::key::WRONG_KEY_CODE,
            "That passphrase did not unlock Wobble.",
        ));
    }
    *locked = false;
    Ok(status_output(ctx.state, ctx.path, None))
}

pub(crate) fn create_data(
    ctx: &mut actions::AppCtx,
    input: CreateData,
) -> actions::Answer<crate::key::BootStatus> {
    let result = (|| -> crate::Result<crate::key::BootStatus> {
        let status = App::status(ctx.state, ctx.path);
        if !matches!(
            status,
            crate::key::BootState::Locked {
                first_run: true,
                ..
            }
        ) {
            return Err(Error::coded(
                "boot_state_conflict",
                "Storage already exists. Unlock it to continue.",
            ));
        }
        let opened = crate::open_database::OpenDatabase::create(
            std::path::Path::new(ctx.path),
            to_new_secret(&input.passphrase, &input.confirm)?,
        )?;
        *ctx.state = AppState::Encrypted {
            opened,
            locked: false,
            lock_generation: 0,
        };
        Ok(status_output(ctx.state, ctx.path, None))
    })();
    result.map_err(|error| {
        update_unavailable_on_boot_error(ctx.state, ctx.path, &error);
        operation_failure(ctx.state, ctx.path, &error)
    })
}

pub(crate) fn unlock(
    ctx: &mut actions::AppCtx,
    input: Unlock,
) -> actions::Answer<crate::key::BootStatus> {
    let result = (|| -> crate::Result<crate::key::BootStatus> {
        let status = App::status(ctx.state, ctx.path);
        if matches!(status, crate::key::BootState::Open) {
            return Err(Error::coded(
                "boot_state_conflict",
                "Storage is already unlocked.",
            ));
        }
        let path = std::path::Path::new(ctx.path);
        let legacy = matches!(
            crate::key::describe_boot_state(ctx.path),
            crate::key::BootState::Locked {
                legacy_plaintext: true,
                ..
            }
        );
        let conversion = legacy
            || crate::key::read_marker(path)?.is_some_and(|marker| marker.op == "conversion");
        let opened = if legacy {
            let confirm = input
                .confirm
                .as_deref()
                .ok_or_else(|| Error::coded("boot_invalid_request", "A passphrase is required."))?;
            crate::open_database::OpenDatabase::convert(
                path,
                to_new_secret(&input.passphrase, confirm)?,
            )?
        } else {
            crate::open_database::OpenDatabase::open(path, to_secret(&input.passphrase)?)?
        };
        let receipt = if conversion {
            opened
                .retained_recovery()
                .zip(opened.db()?.path())
                .map(|(recovery, database)| crate::key::ConversionReceipt {
                    database_path: database.to_string_lossy().into_owned(),
                    recovery_path: recovery.to_string_lossy().into_owned(),
                })
        } else {
            None
        };
        *ctx.state = AppState::Encrypted {
            opened,
            locked: false,
            lock_generation: 0,
        };
        Ok(status_output(ctx.state, ctx.path, receipt))
    })();
    result.map_err(|error| {
        update_unavailable_on_boot_error(ctx.state, ctx.path, &error);
        operation_failure(ctx.state, ctx.path, &error)
    })
}

pub(crate) fn change_passphrase(
    ctx: &mut actions::AppCtx,
    input: ChangePassphrase,
) -> actions::Answer<SafetyCopyReceipt> {
    let AppState::Encrypted { opened, .. } = ctx.state else {
        return Err(actions::Failure::new(
            crate::key::BOOT_LOCKED_CODE,
            crate::key::LOCKED_MESSAGE,
        ));
    };
    let result = (|| -> crate::Result<SafetyCopyReceipt> {
        let recovery = opened.rotate(
            &to_secret(&input.current)?,
            to_new_secret(&input.next, &input.confirm)?,
        )?;
        Ok(SafetyCopyReceipt {
            safety_copy_path: recovery.to_string_lossy().into_owned(),
        })
    })();
    result.map_err(|error| operation_failure(ctx.state, ctx.path, &error))
}

pub(crate) fn restore(
    ctx: &mut actions::AppCtx,
    input: Restore,
) -> actions::Answer<SafetyCopyReceipt> {
    let AppState::Encrypted { opened, .. } = ctx.state else {
        return Err(actions::Failure::new(
            crate::key::BOOT_LOCKED_CODE,
            crate::key::LOCKED_MESSAGE,
        ));
    };
    let result = (|| -> crate::Result<SafetyCopyReceipt> {
        // Restore copies the open data first, so it needs it open.
        opened.db()?;
        let path = input.path.as_str();
        if path.trim().is_empty() {
            return Err(Error::coded(
                "boot_invalid_request",
                "A backup path is required.",
            ));
        }
        let source_secret = input
            .source_passphrase
            .as_deref()
            .map(to_secret)
            .transpose()?;
        let restored = opened.restore(
            std::path::Path::new(path),
            source_secret.as_ref(),
            input.legacy,
        );
        // Whatever the restore did, a remembered edit no longer describes the data.
        if let Ok(db) = opened.db() {
            db.history().borrow_mut().clear();
        }
        let recovery = restored?;
        Ok(SafetyCopyReceipt {
            safety_copy_path: recovery.to_string_lossy().into_owned(),
        })
    })();
    result.map_err(|error| operation_failure(ctx.state, ctx.path, &error))
}
impl App {
    pub fn open(path: &str) -> App {
        if path != ":memory:" {
            return Self::locked(path);
        }
        Self {
            state: std::cell::RefCell::new(AppState::Legacy(Db::open(path))),
            path: path.to_owned(),
            log: None,
        }
    }
    /// LEGACY-PLAINTEXT-FIXTURE: explicit historical reader, excluded from production.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn open_legacy_fixture(path: &str) -> App {
        Self {
            state: std::cell::RefCell::new(AppState::Legacy(Db::open_legacy_fixture(path))),
            path: path.to_owned(),
            log: None,
        }
    }

    pub fn locked(path: &str) -> App {
        Self {
            state: std::cell::RefCell::new(AppState::Unavailable(crate::key::describe_boot_state(
                path,
            ))),
            path: path.to_owned(),
            log: None,
        }
    }
    pub fn open_keyed(path: &str, credential: Option<&crate::key::Secret>) -> App {
        match credential {
            None => Self::open(path),
            Some(credential) => {
                let result = if std::path::Path::new(path).exists() {
                    crate::open_database::OpenDatabase::open(
                        std::path::Path::new(path),
                        credential.duplicate(),
                    )
                } else {
                    crate::open_database::OpenDatabase::create(
                        std::path::Path::new(path),
                        credential.duplicate(),
                    )
                };
                let state = match result {
                    Ok(opened) => AppState::Encrypted {
                        opened,
                        locked: false,
                        lock_generation: 0,
                    },
                    Err(_) => AppState::Unavailable(crate::key::describe_boot_state(path)),
                };
                Self {
                    state: std::cell::RefCell::new(state),
                    path: path.to_owned(),
                    log: None,
                }
            }
        }
    }
    fn status(state: &AppState, path: &str) -> crate::key::BootState {
        match state {
            AppState::Unavailable(status) => status.clone(),
            AppState::Legacy(Ok(_)) => crate::key::BootState::Open,
            AppState::Legacy(Err(error)) => crate::key::BootState::Failed {
                reason: error.to_string(),
                recovery_path: None,
            },
            AppState::Encrypted { opened, locked, .. } if opened.db().is_ok() => {
                if *locked {
                    crate::key::BootState::Locked {
                        path: path.to_owned(),
                        first_run: false,
                        legacy_plaintext: false,
                        marker_pending: false,
                        app_locked: true,
                    }
                } else {
                    crate::key::BootState::Open
                }
            }
            AppState::Encrypted { .. } => crate::key::BootState::Failed {
                reason: "Database recovery is required.".to_owned(),
                recovery_path: None,
            },
        }
    }
    pub fn boot_state(&self) -> crate::key::BootState {
        Self::status(&self.state.borrow(), &self.path)
    }
    /// Whether the open app is currently locked behind the passphrase cover.
    pub fn is_app_locked(&self) -> bool {
        self.state.borrow().is_app_locked()
    }
    /// Current app-lock generation if the open encrypted app is currently locked.
    pub fn app_lock_generation(&self) -> Option<u64> {
        match &*self.state.borrow() {
            AppState::Encrypted {
                locked: true,
                lock_generation,
                ..
            } => Some(*lock_generation),
            _ => None,
        }
    }
    /// Whether `touchIdUnlock` is enabled in the open encrypted database.
    pub fn touch_id_unlock_enabled(&self) -> bool {
        let state = self.state.borrow();
        let AppState::Encrypted { opened, .. } = &*state else {
            return false;
        };
        let Ok(db) = opened.db() else {
            return false;
        };
        crate::app_settings::get_app_settings(db.conn()).is_ok_and(|s| s.touch_id_unlock)
    }
    /// Host-only check that `passphrase` matches the open, unlocked encrypted database.
    /// Never exposed as a core action.
    pub fn verify_open_passphrase(&self, passphrase: &str) -> bool {
        let state = self.state.borrow();
        let AppState::Encrypted {
            opened,
            locked: false,
            ..
        } = &*state
        else {
            return false;
        };
        let Ok(candidate) = to_secret(passphrase) else {
            return false;
        };
        opened.secret().matches(&candidate)
    }
    /// Host-only safety copy written right before an app update (`<db>.pre-update-<stamp>.sqlite`).
    /// Keeps the newest `KEEP_PER_KIND` (3) `pre-update` copies and leaves other kinds untouched.
    /// Refuses while locked, boot-locked, or when the database has no file path.
    pub fn write_update_safety_copy(&self) -> crate::Result<std::path::PathBuf> {
        let state = self.state.borrow();
        if state.is_app_locked() {
            return Err(Error::coded(
                crate::key::APP_LOCKED_CODE,
                "Wobble is locked.",
            ));
        }
        let AppState::Encrypted { opened, .. } = &*state else {
            return Err(Error::coded(
                crate::key::BOOT_LOCKED_CODE,
                crate::key::LOCKED_MESSAGE,
            ));
        };
        let db = opened.db()?;
        let Some(target) = db.path() else {
            return Err(Error::coded(
                "data_file_no_path",
                "This database has no file on disk.",
            ));
        };
        let stamp = crate::handlers::data::timestamp(db.conn())?;
        let destination =
            crate::safety_copies::free_copy_path(target, crate::safety_copies::UPDATE_KIND, &stamp);
        let result = crate::replacement::export_connection(
            db.conn(),
            &destination,
            Some(opened.secret()),
            false,
        );
        match result {
            Ok(()) => {
                crate::safety_copies::prune(target);
                if let Some(log) = &self.log {
                    log.record(
                        crate::event_log::Level::Info,
                        "update_safety_copy",
                        &[crate::event_log::Field::word("status", "ok")],
                    );
                }
                Ok(destination)
            }
            Err(error) => {
                if let Some(log) = &self.log {
                    log.record(
                        crate::event_log::Level::Warn,
                        "update_safety_copy_failed",
                        &[crate::event_log::Field::word("status", "failed")],
                    );
                }
                Err(error)
            }
        }
    }
    /// Host-only unlock (used by native Touch ID after biometric verification).
    /// Refuses if a newer lock happened in between (`expected_generation` mismatch) or if
    /// `touchIdUnlock` is off. Never exposed as a core action.
    pub fn unlock_from_host(&self, expected_generation: u64) -> bool {
        let mut state = self.state.borrow_mut();
        let AppState::Encrypted {
            opened,
            locked,
            lock_generation,
        } = &mut *state
        else {
            return false;
        };
        if !*locked || *lock_generation != expected_generation {
            return false;
        }
        let Ok(db) = opened.db() else {
            return false;
        };
        if !crate::app_settings::get_app_settings(db.conn()).is_ok_and(|s| s.touch_id_unlock) {
            return false;
        }
        *locked = false;
        true
    }
    /// Locks the open encrypted app if `lockOnSleep` is enabled. Returns true if the app is
    /// now locked because of this call (or was already locked with `lockOnSleep` enabled).
    pub fn lock_if_sleep_enabled(&self) -> bool {
        let mut state = self.state.borrow_mut();
        let AppState::Encrypted {
            opened,
            locked,
            lock_generation,
        } = &mut *state
        else {
            return false;
        };
        let Ok(db) = opened.db() else {
            return false;
        };
        let Ok(settings) = crate::app_settings::get_app_settings(db.conn()) else {
            return false;
        };
        if !settings.lock_on_sleep {
            return false;
        }
        *locked = true;
        *lock_generation = lock_generation.wrapping_add(1);
        true
    }
    /// Run synchronous sync work on the unlocked SQLCipher connection, never a legacy DB.
    pub fn with_sync_db<T>(&self, work: impl FnOnce(&Db) -> crate::Result<T>) -> crate::Result<T> {
        match &*self.state.borrow() {
            AppState::Encrypted { opened, .. } => work(opened.db()?),
            _ => Err(Error::coded(
                "sync_locked",
                "Unlock the database before syncing.",
            )),
        }
    }

    pub fn db_path(&self) -> &str {
        &self.path
    }

    /// Native window restoration can consult preferences only after authentication.
    pub fn unlocked_window_preference(&self) -> crate::Result<Option<bool>> {
        match &*self.state.borrow() {
            AppState::Encrypted { opened, .. } => Ok(Some(
                crate::app_settings::get_app_settings(opened.db()?.conn())?.remember_window,
            )),
            _ => Ok(None),
        }
    }

    /// Starts the diagnostics log in `dir` and records that the app started. See
    /// [`crate::event_log`] for what a log line can and cannot hold.
    pub fn set_event_log(&mut self, dir: impl Into<std::path::PathBuf>) {
        let log = crate::event_log::EventLog::new(dir);
        log.record(
            crate::event_log::Level::Info,
            "app_started",
            &[crate::event_log::Field::word(
                "version",
                env!("CARGO_PKG_VERSION"),
            )],
        );
        self.log = Some(log);
    }

    /// Runs one action. The log names the action and the failure's code, never the input.
    pub fn call(&self, call: actions::Call, id_source: &dyn IdSource) -> actions::Reply {
        let name = actions::listed_name(&call.action);
        let effect = actions::action_effect(&call.action);
        let saves = effect.is_some_and(|effect| effect != actions::Effect::Read);
        let reply = actions::call_app(
            &mut self.state.borrow_mut(),
            &self.path,
            self.log.as_ref(),
            call,
            id_source,
        );
        if let Some(log) = &self.log {
            crate::handlers::diagnostics::log_action(log, name, saves, &reply);
        }
        reply
    }
}

#[cfg(test)]
#[path = "handle_tests.rs"]
mod tests;
