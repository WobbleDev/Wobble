//! The D1 entry point handle(method, path, query, headers, body) -> (status, json).
//! Route matching lives in router.rs; until a route is ported it answers 501.

use serde::Serialize;
use serde_json::{json, Value};

use crate::actions;
use crate::db::Db;
use crate::id::IdSource;
use crate::Error;

/// Success body for `GET /api/logs`: whether a log file is active and its newest lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct RecentLogs {
    pub available: bool,
    pub lines: Vec<String>,
}

/// A request as the dev shim forwards it. body is the raw JSON text (None when absent).
pub struct Request {
    pub method: String,
    pub path: String,
    pub query: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
}

impl Drop for Request {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        if let Some(body) = &mut self.body {
            body.zeroize();
        }
    }
}

/// A response: an HTTP status, its headers, and a canonical JSON body.
///
/// `Serialize` exists for the Tauri shell, whose `api_request` command returns this type
/// over IPC; it changes nothing about how the routes build or compare responses.
#[derive(serde::Serialize)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Value,
}

/// One mutable lifecycle, serialized by the host request mutex. Interior mutability
/// preserves the existing request API without adding a second mutex or split state.
pub(crate) enum AppState {
    Unavailable(crate::key::BootState),
    /// Explicit compatibility constructor for ephemeral tests and intentional legacy
    /// fixtures. Native/shim startup use `locked` once 03–05 activate together.
    Legacy(Result<Db, Error>),
    Encrypted(crate::open_database::OpenDatabase),
}

impl AppState {
    /// Whether a passphrase opened this app. Its database can still be closed, after an operation
    /// that failed part-way.
    pub(crate) fn is_unlocked(&self) -> bool {
        matches!(self, AppState::Encrypted(_))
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
            AppState::Encrypted(opened) => Ok((opened.db()?, Some(opened.secret()))),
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
    conversion: Option<crate::key::ConversionReceipt>,
) -> crate::key::BootStatus {
    match App::status(state) {
        crate::key::BootState::Open => crate::key::BootStatus::Open {
            encrypted: matches!(state, AppState::Encrypted(_)),
            conversion,
        },
        crate::key::BootState::Locked {
            first_run,
            legacy_plaintext,
            marker_pending,
            ..
        } => crate::key::BootStatus::Locked {
            first_run,
            legacy_plaintext,
            marker_pending,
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
        AppState::Encrypted(open) => open.retained_recovery().map(std::path::Path::to_owned),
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
    Ok(status_output(ctx.state, None))
}

pub(crate) fn create_data(
    ctx: &mut actions::AppCtx,
    input: CreateData,
) -> actions::Answer<crate::key::BootStatus> {
    let result = (|| -> crate::Result<crate::key::BootStatus> {
        let status = App::status(ctx.state);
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
        *ctx.state = AppState::Encrypted(opened);
        Ok(status_output(ctx.state, None))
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
        let status = App::status(ctx.state);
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
        *ctx.state = AppState::Encrypted(opened);
        Ok(status_output(ctx.state, receipt))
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
    let AppState::Encrypted(opened) = ctx.state else {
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
    let AppState::Encrypted(opened) = ctx.state else {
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
                    Ok(open) => AppState::Encrypted(open),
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
    fn status(state: &AppState) -> crate::key::BootState {
        match state {
            AppState::Unavailable(status) => status.clone(),
            AppState::Legacy(Ok(_)) => crate::key::BootState::Open,
            AppState::Legacy(Err(error)) => crate::key::BootState::Failed {
                reason: error.to_string(),
                recovery_path: None,
            },
            AppState::Encrypted(open) if open.db().is_ok() => crate::key::BootState::Open,
            AppState::Encrypted(_) => crate::key::BootState::Failed {
                reason: "Database recovery is required.".to_owned(),
                recovery_path: None,
            },
        }
    }
    pub fn boot_state(&self) -> crate::key::BootState {
        Self::status(&self.state.borrow())
    }
    /// Run synchronous sync work on the unlocked SQLCipher connection, never a legacy DB.
    pub fn with_sync_db<T>(&self, work: impl FnOnce(&Db) -> crate::Result<T>) -> crate::Result<T> {
        match &*self.state.borrow() {
            AppState::Encrypted(open) => work(open.db()?),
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
            AppState::Encrypted(open) => Ok(Some(
                crate::app_settings::get_app_settings(open.db()?.conn())?.remember_window,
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

    /// `GET /api/logs`: the newest lines of the diagnostics log (`?lines=`, default 200).
    /// Answered in any boot state, since a locked or failed database is when the log matters.
    fn recent_log(&self, request: &Request) -> Response {
        let count = request
            .query
            .trim_start_matches('?')
            .split('&')
            .find_map(|pair| pair.strip_prefix("lines="))
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(200);
        let lines = self
            .log
            .as_ref()
            .map(|log| log.recent(count))
            .unwrap_or_default();
        let body = serde_json::to_value(RecentLogs {
            available: self.log.is_some(),
            lines,
        })
        .expect("RecentLogs serializes");
        Response {
            status: 200,
            headers: crate::router::no_store_headers(),
            body,
        }
    }

    /// Runs one action. The log names the action and the failure's code, never the input.
    pub fn call(&self, call: actions::Call, id_source: &dyn IdSource) -> actions::Reply {
        let name = actions::listed_name(&call.action);
        let effect = actions::action_effect(&call.action);
        let saves = effect.is_some_and(|effect| effect != actions::Effect::Read);
        let reply = actions::call_app(&mut self.state.borrow_mut(), &self.path, call, id_source);
        if let Some(log) = &self.log {
            crate::handlers::diagnostics::log_action(log, name, saves, &reply);
        }
        reply
    }

    pub fn handle(&self, request: &Request, id_source: &impl IdSource) -> Response {
        if request.method == "GET" && request.path == "/api/logs" {
            return self.recent_log(request);
        }
        let response = self.handle_request(request, id_source);
        if let Some(log) = &self.log {
            crate::handlers::diagnostics::log_exchange(log, request, &response);
        }
        response
    }

    fn handle_request(&self, request: &Request, id_source: &impl IdSource) -> Response {
        let state = self.state.borrow();
        match &*state {
            AppState::Unavailable(crate::key::BootState::Locked { .. }) => {
                let (status, code, message) = crate::key::locked_rejection();
                crate::router::coded_message_response(status, code, message)
            }
            AppState::Unavailable(_) => crate::router::coded_message_response(
                500,
                "database_recovery_required",
                "Database recovery is required.",
            ),
            AppState::Legacy(Err(error)) => crate::router::error_response(error),
            AppState::Legacy(Ok(db)) => crate::router::dispatch(db, request, id_source),
            AppState::Encrypted(opened) => match opened.db() {
                Ok(db) => {
                    crate::router::dispatch_keyed(db, request, id_source, Some(opened.secret()))
                }
                Err(_) => crate::router::coded_message_response(
                    500,
                    "database_recovery_required",
                    "Database recovery is required.",
                ),
            },
        }
    }
}

#[cfg(test)]
#[path = "handle_tests.rs"]
mod tests;
