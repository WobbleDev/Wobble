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
enum AppState {
    Unavailable(crate::key::BootState),
    /// Explicit compatibility constructor for ephemeral tests and intentional legacy
    /// fixtures. Native/shim startup use `locked` once 03–05 activate together.
    Legacy(Result<Db, Error>),
    Encrypted(crate::open_database::OpenDatabase),
}

pub struct App {
    state: std::cell::RefCell<AppState>,
    path: String,
    log: Option<crate::event_log::EventLog>,
}

#[derive(serde::Deserialize)]
#[serde(transparent)]
struct SecretText(String);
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

#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Credentials {
    passphrase: Option<SecretText>,
    confirm: Option<SecretText>,
    current: Option<SecretText>,
    next: Option<SecretText>,
    path: Option<String>,
    source_passphrase: Option<SecretText>,
    #[serde(default)]
    legacy: bool,
}

fn credentials(request: &Request) -> crate::Result<Credentials> {
    serde_json::from_str(request.body.as_deref().unwrap_or("{}"))
        .map_err(|_| Error::coded("boot_invalid_request", "The credential request is invalid."))
}
fn required(value: &Option<SecretText>) -> crate::Result<&str> {
    value
        .as_deref()
        .ok_or_else(|| Error::coded("boot_invalid_request", "A passphrase is required."))
}
fn secret(value: &Option<SecretText>) -> crate::Result<crate::key::Secret> {
    crate::key::Secret::from_passphrase(required(value)?)
        .map_err(|message| Error::coded("boot_invalid_request", message))
}
fn new_secret(
    value: &Option<SecretText>,
    confirm: &Option<SecretText>,
) -> crate::Result<crate::key::Secret> {
    crate::key::Secret::validate_new(required(value)?, required(confirm)?)
        .map_err(|message| Error::coded("boot_invalid_request", message))
}
fn lifecycle_error(error: &Error) -> Response {
    let status = match error.code() {
        Some(crate::key::WRONG_KEY_CODE) => 401,
        Some(
            "boot_invalid_request"
            | "restore_source_credential_required"
            | "restore_same_file"
            | "restore_legacy_required",
        ) => 400,
        Some("database_locked") => 423,
        Some("boot_state_conflict" | "database_version_too_old" | "database_version_too_new") => {
            409
        }
        Some(code) if code.starts_with("restore_") && code != "restore_failed" => 400,
        _ => 500,
    };
    Response {
        status,
        headers: Vec::new(),
        body: json!({ "message": error.to_string(), "code": error.code() }),
    }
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
    fn status_value(state: &AppState) -> Value {
        let mut value = crate::key::boot_status_value(&Self::status(state));
        if matches!(Self::status(state), crate::key::BootState::Open) {
            value["encrypted"] = Value::Bool(matches!(state, AppState::Encrypted(_)));
        }
        value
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

    fn boot(&self, state: &mut AppState, request: &Request) -> crate::Result<Response> {
        let status = Self::status(state);
        let payload = credentials(request)?;
        let path = std::path::Path::new(&self.path);
        match request.path.as_str() {
            "/api/boot-create" => {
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
                    path,
                    new_secret(&payload.passphrase, &payload.confirm)?,
                )?;
                *state = AppState::Encrypted(opened);
                Ok(crate::router::json_response(200, Self::status_value(state)))
            }
            "/api/boot-unlock" => {
                if matches!(status, crate::key::BootState::Open) {
                    return Err(Error::coded(
                        "boot_state_conflict",
                        "Storage is already unlocked.",
                    ));
                }
                let legacy = matches!(
                    crate::key::describe_boot_state(&self.path),
                    crate::key::BootState::Locked {
                        legacy_plaintext: true,
                        ..
                    }
                );
                let conversion = legacy
                    || crate::key::read_marker(path)?
                        .is_some_and(|marker| marker.op == "conversion");
                let opened = if legacy {
                    crate::open_database::OpenDatabase::convert(
                        path,
                        new_secret(&payload.passphrase, &payload.confirm)?,
                    )?
                } else {
                    crate::open_database::OpenDatabase::open(path, secret(&payload.passphrase)?)?
                };
                let receipt = if conversion {
                    opened.retained_recovery().zip(opened.db()?.path()).map(|(recovery, database)| json!({ "databasePath": database, "recoveryPath": recovery }))
                } else {
                    None
                };
                *state = AppState::Encrypted(opened);
                let mut value = Self::status_value(state);
                if let Some(receipt) = receipt {
                    value["conversion"] = receipt;
                }
                Ok(crate::router::json_response(200, value))
            }
            "/api/boot-change-passphrase" => {
                let AppState::Encrypted(opened) = state else {
                    return Err(Error::coded("database_locked", crate::key::LOCKED_MESSAGE));
                };
                let recovery = opened.rotate(
                    &secret(&payload.current)?,
                    new_secret(&payload.next, &payload.confirm)?,
                )?;
                Ok(crate::router::json_response(
                    200,
                    json!({ "safetyCopyPath": recovery }),
                ))
            }
            _ => Err(Error::coded(
                "boot_invalid_request",
                "The boot action is unavailable.",
            )),
        }
    }

    fn operation_error(&self, state: &AppState, error: &Error) -> Response {
        let mut response = lifecycle_error(error);
        if matches!(
            error.code(),
            Some("boot_invalid_request" | "boot_state_conflict" | crate::key::WRONG_KEY_CODE)
        ) {
            return response;
        }
        let path = match state {
            AppState::Encrypted(open) => open.retained_recovery().map(std::path::Path::to_owned),
            _ => crate::key::read_marker(std::path::Path::new(&self.path))
                .ok()
                .flatten()
                .and_then(|marker| {
                    let path = std::path::PathBuf::from(marker.recovery_path);
                    if crate::key::file_hash_hex(&path).ok().as_ref()
                        == marker.recovery_hash.as_ref()
                        && marker.recovery_hash.is_some()
                    {
                        Some(path)
                    } else {
                        None
                    }
                }),
        };
        if let Some(path) = path {
            response.body["recoveryPath"] = json!(path);
        }
        response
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
        let reply = self.run_action(call, id_source);
        if let Some(log) = &self.log {
            crate::handlers::diagnostics::log_action(log, name, saves, &reply);
        }
        reply
    }

    /// [`Self::call`] for a host that holds the call as JSON text, and answers in JSON.
    pub fn call_json(&self, call: &str, id_source: &dyn IdSource) -> Value {
        let reply = match serde_json::from_str(call) {
            Ok(call) => self.call(call, id_source),
            Err(_) => actions::Reply::Failed(actions::Failure::new(
                "invalid_input",
                "The request is not valid.",
            )),
        };
        serde_json::to_value(reply).expect("a reply serializes")
    }

    fn run_action(&self, call: actions::Call, id_source: &dyn IdSource) -> actions::Reply {
        let failed = |code, message| actions::Reply::Failed(actions::Failure::new(code, message));
        let recovery = || {
            failed(
                "database_recovery_required",
                "Database recovery is required.",
            )
        };
        match &*self.state.borrow() {
            AppState::Unavailable(crate::key::BootState::Locked { .. }) => {
                let (_, code, message) = crate::key::locked_rejection();
                failed(code, message)
            }
            AppState::Unavailable(_) => recovery(),
            AppState::Legacy(Err(error)) => {
                failed(error.code().unwrap_or("unexpected"), &error.to_string())
            }
            AppState::Legacy(Ok(db)) => actions::call(db, call, id_source),
            AppState::Encrypted(opened) => match opened.db() {
                Ok(db) => actions::call(db, call, id_source),
                Err(_) => recovery(),
            },
        }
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
        let mut state = self.state.borrow_mut();
        if request.method == "GET" && request.path == crate::key::BOOT_STATUS_PATH {
            return crate::router::json_response(200, Self::status_value(&state));
        }
        if request.method == "POST" && crate::key::is_boot_route(&request.method, &request.path) {
            let result = self.boot(&mut state, request);
            if let Err(error) = &result {
                if matches!(&*state, AppState::Unavailable(_)) {
                    let status = if error.code() == Some("database_recovery_required") {
                        let marker = crate::key::marker_path(std::path::Path::new(&self.path));
                        crate::key::BootState::Failed {
                            reason: "Database recovery is required.".to_owned(),
                            recovery_path: Some(
                                if marker.exists() {
                                    marker
                                } else {
                                    std::path::PathBuf::from(&self.path)
                                }
                                .to_string_lossy()
                                .into_owned(),
                            ),
                        }
                    } else {
                        crate::key::describe_boot_state(&self.path)
                    };
                    *state = AppState::Unavailable(status);
                }
            }
            return result.unwrap_or_else(|error| self.operation_error(&state, &error));
        }
        match &mut *state {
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
            AppState::Encrypted(opened) => {
                if opened.db().is_err() {
                    return crate::router::coded_message_response(
                        500,
                        "database_recovery_required",
                        "Database recovery is required.",
                    );
                }
                if request.method == "POST" && request.path == "/api/restore" {
                    let result = (|| -> crate::Result<Response> {
                        let payload = credentials(request)?;
                        let path = payload
                            .path
                            .as_deref()
                            .filter(|p| !p.trim().is_empty())
                            .ok_or_else(|| {
                                Error::coded("boot_invalid_request", "A backup path is required.")
                            })?;
                        let source_secret = payload
                            .source_passphrase
                            .as_ref()
                            .map(|_| secret(&payload.source_passphrase))
                            .transpose()?;
                        let restored = opened.restore(
                            std::path::Path::new(path),
                            source_secret.as_ref(),
                            payload.legacy,
                        );
                        // Whatever the restore did, a remembered merge or edit no longer describes
                        // the data.
                        if let Ok(db) = opened.db() {
                            db.set_merge_snapshot(None);
                            db.history().borrow_mut().clear();
                        }
                        let recovery = restored?;
                        Ok(crate::router::json_response(
                            200,
                            json!({ "safetyCopyPath": recovery }),
                        ))
                    })();
                    return result.unwrap_or_else(|error| {
                        let mut response = lifecycle_error(&error);
                        if let Some(path) = opened.retained_recovery() {
                            response.body["recoveryPath"] = json!(path);
                        }
                        response
                    });
                }
                match opened.db() {
                    Ok(db) => {
                        crate::router::dispatch_keyed(db, request, id_source, Some(opened.secret()))
                    }
                    Err(error) => lifecycle_error(&error),
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "handle_tests.rs"]
mod tests;
