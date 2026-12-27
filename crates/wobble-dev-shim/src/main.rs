//! The dev/test-only HTTP shim (D01/D02): serves `POST /call` and the static SPA on one
//! origin, so the client's relative `fetch('/call')` reaches the Rust core and the browser
//! suites can drive the real UI without the Tauri shell.
//!
//! It is glue: it only touches `App::open`, `App::call` and `RandomId`. `WOBBLE_DB_PATH`, `WOBBLE_SHIM_PORT` and
//! `WOBBLE_STATIC_DIR` mirror `database.ts`'s default path, the dev server's port, and
//! `adapter-static`'s output directory.
//!
//! `WOBBLE_DB_PATH=:memory:` serves the `ui` browser tests: one unencrypted in-memory core for
//! each value of the `x-wobble-shim-database` header, so that tests running at once never see
//! each other's data. `DELETE /shim/database` drops the one its header names.

mod http;

use std::collections::HashMap;
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use http::{Request, Response};
use wobble_core::actions::{Call, Failure, Reply};
use wobble_core::handle::App;
use wobble_core::id::{CounterId, IdSource, RandomId};

/// A test names its Worksite in this header, so a call that names none takes that one.
const WORKSITE_HEADER_NAME: &str = "x-wobble-worksite";

/// The `WOBBLE_DB_PATH` that keeps every database in memory.
const MEMORY_DB_PATH: &str = ":memory:";

/// With `:memory:`, the request header that picks which core answers.
const DATABASE_HEADER_NAME: &str = "x-wobble-shim-database";

/// With `:memory:`, `DELETE` here drops the core the header names.
const DATABASE_PATH: &str = "/shim/database";

/// `POST` here puts the Sync fixture's Worksite in the state the query names.
const SYNC_FIXTURE_PATH: &str = "/shim/sync-fixture";

/// Where the page sends an action.
const ACTION_PATH: &str = "/call";

/// What the shim answers calls from.
enum Cores {
    /// The database at `WOBBLE_DB_PATH`, locked until the boot API opens it, as the app's is.
    File(Box<App>),
    /// One core for each database name, made at its first request.
    Memory(HashMap<String, App>),
}

/// The default database path, the same one `database.ts:6-7` falls back to.
const DEFAULT_DB_PATH: &str = ".data/workers.sqlite";

/// The dev server's port, which the Playwright suites point at.
const DEFAULT_PORT: &str = "4173";

/// The static build's output directory, where `adapter-static` writes the SPA.
const DEFAULT_STATIC_DIR: &str = "build";

/// The SPA shell every deep link falls back to.
const SPA_FALLBACK: &str = "index.html";

/// Optional deterministic IDs for repeatable isolated browser captures.
enum ShimIds {
    Counter(CounterId),
    Random,
}

impl IdSource for ShimIds {
    fn next_id(&self) -> String {
        match self {
            Self::Counter(ids) => ids.next_id(),
            Self::Random => RandomId.next_id(),
        }
    }
}

fn main() -> ExitCode {
    let path = std::env::var("WOBBLE_DB_PATH").unwrap_or_else(|_| DEFAULT_DB_PATH.to_owned());
    let port = std::env::var("WOBBLE_SHIM_PORT").unwrap_or_else(|_| DEFAULT_PORT.to_owned());
    let static_dir = PathBuf::from(
        std::env::var("WOBBLE_STATIC_DIR").unwrap_or_else(|_| DEFAULT_STATIC_DIR.to_owned()),
    );
    let ids = if std::env::var("WOBBLE_TEST_COUNTER_IDS").as_deref() == Ok("1") {
        ShimIds::Counter(CounterId::new())
    } else {
        ShimIds::Random
    };
    let address = format!("127.0.0.1:{port}");

    let listener = match TcpListener::bind(&address) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("wobble-dev-shim: cannot listen on {address}: {error}");
            return ExitCode::FAILURE;
        }
    };

    let mut cores = if path == MEMORY_DB_PATH {
        Cores::Memory(HashMap::new())
    } else {
        // Match native startup: key establishment is explicit through the boot API.
        let mut app = App::locked(&path);
        // The diagnostics log sits beside the database unless `WOBBLE_LOG_DIR` names a folder.
        app.set_event_log(
            std::env::var_os("WOBBLE_LOG_DIR")
                .map_or_else(|| PathBuf::from(format!("{path}-logs")), PathBuf::from),
        );
        Cores::File(Box::new(app))
    };
    eprintln!(
        "wobble-dev-shim: listening on http://{address} (WOBBLE_DB_PATH={path}, \
         WOBBLE_STATIC_DIR={})",
        static_dir.display()
    );

    // Connections are read on their own threads; the core is still answered one request at
    // a time, here.
    for (request, reply) in http::listen(listener) {
        let _ = reply.send(serve(&mut cores, &static_dir, &ids, request));
    }

    ExitCode::SUCCESS
}

/// Splits a request target into the path and the query.
fn split_url(url: &str) -> (&str, &str) {
    match url.split_once('?') {
        Some((path, query)) => (path, query),
        None => (url, ""),
    }
}

fn json_response(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: vec![("Content-Type".to_owned(), "application/json".to_owned())],
        body: body.as_bytes().to_vec(),
    }
}

/// The answer for a static path that is neither a file nor the SPA shell.
fn not_found_response() -> Response {
    json_response(404, r#"{"message":"Not found."}"#)
}

/// The content type for a static file, from its extension.
fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript",
        Some("css") => "text/css",
        Some("json" | "map") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("txt") => "text/plain; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("webmanifest") => "application/manifest+json",
        _ => "application/octet-stream",
    }
}

/// A file as a response, with its content type and its length from the file itself.
///
/// A directory is reported as missing rather than opened: `/` resolves to the static
/// directory itself, and streaming a directory would abort the browser's navigation
/// instead of falling back to the SPA shell.
fn file_response(path: &Path) -> std::io::Result<Response> {
    if !fs::metadata(path)?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "not a file",
        ));
    }

    Ok(Response {
        status: 200,
        headers: vec![("Content-Type".to_owned(), content_type(path).to_owned())],
        body: fs::read(path)?,
    })
}

/// True when the request path tries to climb out of the static directory.
fn climbs_out(path: &str) -> bool {
    path.split('/').any(|segment| segment == "..")
}

/// Serves one static asset: the requested file when it exists, else the SPA shell, else a
/// 404. Every failure is a response, never a panic.
fn serve_static(static_dir: &Path, path: &str) -> Response {
    let requested = static_dir.join(path.trim_start_matches('/'));
    if !climbs_out(path) {
        if let Ok(response) = file_response(&requested) {
            return response;
        }
    }

    // The adapter-static fallback: `/workers`, `/settings`, … all get the shell back.
    let fallback = static_dir.join(SPA_FALLBACK);
    match file_response(&fallback) {
        Ok(response) => response,
        Err(error) => {
            eprintln!(
                "wobble-dev-shim: cannot read {}: {error}",
                fallback.display()
            );
            not_found_response()
        }
    }
}

/// The value of the named header.
fn header<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
    request
        .headers
        .iter()
        .find(|(header, _)| header.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

/// Runs one action. An unknown action answers 501, which every browser test fails on.
fn serve_action(app: &App, request: &Request, ids: &ShimIds, memory: bool) -> Response {
    let reply = match serde_json::from_slice::<Call>(&request.body) {
        Ok(mut call) => {
            if call.worksite.is_none() {
                call.worksite = header(request, WORKSITE_HEADER_NAME).map(str::to_owned);
            }
            if memory && call.action == "bootStatus" {
                // The core calls an in-memory database unencrypted, which Settings would show.
                Reply::Done {
                    value: serde_json::json!({ "state": "open", "encrypted": true }),
                    edit: None,
                }
            } else if !memory
                && std::env::var("WOBBLE_SYNC_FIXTURE").as_deref() == Ok("1")
                && matches!(call.action.as_str(), "syncAccount" | "syncStatus" | "sync")
            {
                use wobble_core::sync::api;
                app.with_sync_db(|db| {
                    Ok(api::call_fixture(
                        db,
                        &call.action,
                        &call.input,
                        call.worksite.as_deref(),
                    ))
                })
                .unwrap_or_else(|e| {
                    Reply::Failed(api::sync_failure(e.code().unwrap_or("sync_invalid")))
                })
            } else {
                app.call(call, ids)
            }
        }
        Err(_) => Reply::Failed(Failure {
            code: "invalid_input",
            message: "The request is not valid.".to_owned(),
            details: None,
        }),
    };
    let status = if matches!(&reply, Reply::Failed(failure) if failure.code == "unknown_action") {
        501
    } else {
        200
    };
    let body = serde_json::to_string(&reply).expect("a reply serializes");
    json_response(status, &body)
}

/// Stands in for a lifecycle change made elsewhere, on the disposable Playwright store.
fn serve_sync_fixture(app: &App, request: &Request, state: &str) -> Response {
    use wobble_core::{
        request_worksite::resolve_named_worksite,
        sync::{api, lifecycle::worksite_sync_status, LifecycleState},
    };
    let done = app.with_sync_db(|db| {
        let preferred = header(request, WORKSITE_HEADER_NAME);
        let Some(site) = resolve_named_worksite(db.conn(), preferred, false)? else {
            return Ok(false);
        };
        let Some(state) = LifecycleState::parse(state) else {
            return Ok(false);
        };
        if state == LifecycleState::PeerConflictHalted {
            let current = worksite_sync_status(db.conn(), &site.id)?;
            if current.0.is_enabled() && current.1 == LifecycleState::Active {
                api::seed_fixture_conflict(db, &site.id)?;
                return Ok(true);
            }
        }
        let changed = db.conn().execute(
            "UPDATE sync_worksite_state SET lifecycle_state=?1 \
             WHERE worksite_id=?2 AND lifecycle_state='active'",
            [state.as_str(), &site.id],
        )?;
        Ok(changed > 0)
    });
    if done.unwrap_or(false) {
        json_response(200, "{}")
    } else {
        json_response(409, r#"{"code":"sync_invalid"}"#)
    }
}

/// Answers from the in-memory core the request names, or drops it.
fn serve_memory(
    cores: &mut HashMap<String, App>,
    request: &Request,
    path: &str,
    ids: &ShimIds,
) -> Response {
    let Some(name) = header(request, DATABASE_HEADER_NAME) else {
        // A shared fallback would let tests see each other's data without failing.
        return json_response(
            400,
            r#"{"message":"Name a database in the x-wobble-shim-database header."}"#,
        );
    };
    if request.method == "DELETE" && path == DATABASE_PATH {
        cores.remove(name);
        return json_response(200, "{}");
    }
    let app = cores
        .entry(name.to_owned())
        .or_insert_with(|| App::open(MEMORY_DB_PATH));
    serve_action(app, request, ids, true)
}

/// Answers one request: a call or one of the shim's own through a core, everything else from
/// the static build. Nothing in here can panic: a missing file is a response.
fn serve(cores: &mut Cores, static_dir: &Path, ids: &ShimIds, request: Request) -> Response {
    let (path, query) = split_url(&request.url);
    let action = request.method == "POST" && path == ACTION_PATH;
    let own = path == DATABASE_PATH || path == SYNC_FIXTURE_PATH;
    if !action && !own {
        return serve_static(static_dir, path);
    }

    match cores {
        Cores::Memory(cores) => serve_memory(cores, &request, path, ids),
        Cores::File(app) if action => serve_action(app, &request, ids, false),
        Cores::File(app)
            if path == SYNC_FIXTURE_PATH
                && std::env::var("WOBBLE_SYNC_FIXTURE").as_deref() == Ok("1") =>
        {
            serve_sync_fixture(app, &request, query)
        }
        Cores::File(_) => not_found_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::http::{listen, Request, Response};
    use super::{
        not_found_response, serve, Cores, IdSource, ShimIds, DATABASE_HEADER_NAME, DATABASE_PATH,
    };
    use std::collections::HashMap;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::path::Path;
    use std::sync::{Arc, Barrier};
    use std::time::Duration;
    use wobble_core::id::CounterId;

    /// Opens `clients` connections at once, as a browser does for a page's assets, `rounds`
    /// times on one server, closing each burst before the next. Returns how many connections
    /// were never answered.
    fn unanswered_in_bursts(clients: usize, rounds: usize) -> usize {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = listen(listener);
        std::thread::spawn(move || {
            for (_, reply) in requests {
                let _ = reply.send(Response {
                    status: 200,
                    headers: vec![],
                    body: b"ok".to_vec(),
                });
            }
        });
        let mut unanswered = 0;
        for _ in 0..rounds {
            let start = Arc::new(Barrier::new(clients));
            let handles: Vec<_> = (0..clients)
                .map(|_| {
                    let start = start.clone();
                    std::thread::spawn(move || {
                        start.wait();
                        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
                        stream
                            .set_read_timeout(Some(Duration::from_millis(1500)))
                            .unwrap();
                        stream
                            .write_all(b"GET / HTTP/1.1\r\nHost: shim\r\n\r\n")
                            .unwrap();
                        stream.read(&mut [0u8; 64]).is_ok_and(|n| n > 0)
                    })
                })
                .collect();
            unanswered += handles
                .into_iter()
                .map(|handle| handle.join().unwrap())
                .filter(|answered| !answered)
                .count();
        }
        unanswered
    }

    #[test]
    fn bursts_of_connections_are_always_answered_even_after_earlier_ones_closed() {
        let lost: usize = (0..20).map(|_| unanswered_in_bursts(7, 3)).sum();
        assert_eq!(lost, 0, "connections never answered");
    }

    #[test]
    fn not_found_is_a_json_404() {
        let response = not_found_response();
        assert_eq!(response.status, 404);
    }

    /// One request to the in-memory cores, as `(status, body)`.
    fn ask(
        cores: &mut Cores,
        database: Option<&str>,
        method: &str,
        path: &str,
        body: &str,
    ) -> (u16, String) {
        let request = Request {
            method: method.to_owned(),
            url: path.to_owned(),
            headers: database
                .map(|name| (DATABASE_HEADER_NAME.to_owned(), name.to_owned()))
                .into_iter()
                .collect(),
            body: body.as_bytes().to_vec(),
        };
        let response = serve(cores, Path::new("unused"), &ShimIds::Random, request);
        (response.status, String::from_utf8(response.body).unwrap())
    }

    #[test]
    fn two_tests_at_once_never_see_each_others_workers() {
        let cores = &mut Cores::Memory(HashMap::new());
        for name in ["first", "second"] {
            let (status, _) = ask(
                cores,
                Some(name),
                "POST",
                "/call",
                r#"{"action":"createWorksite","input":null}"#,
            );
            assert_eq!(status, 200);
        }
        for (name, worker) in [("first", "Ada Lovelace"), ("second", "Grace Hopper")] {
            let body = format!(r#"{{"action":"createWorker","input":{{"name":"{worker}"}}}}"#);
            let (status, reply) = ask(cores, Some(name), "POST", super::ACTION_PATH, &body);
            assert_eq!(status, 200, "{reply}");
            assert!(reply.contains(r#""value""#), "{reply}");
        }

        let (_, first) = ask(
            cores,
            Some("first"),
            "POST",
            "/call",
            r#"{"action":"loadDataset","input":null}"#,
        );
        assert!(first.contains("Ada Lovelace") && !first.contains("Grace Hopper"));
        let (_, second) = ask(
            cores,
            Some("second"),
            "POST",
            "/call",
            r#"{"action":"loadDataset","input":null}"#,
        );
        assert!(second.contains("Grace Hopper") && !second.contains("Ada Lovelace"));

        // A dropped database starts again empty, and the other keeps its data.
        let (status, _) = ask(cores, Some("first"), "DELETE", DATABASE_PATH, "");
        assert_eq!(status, 200);
        let (_, first) = ask(
            cores,
            Some("first"),
            "POST",
            "/call",
            r#"{"action":"loadDataset","input":null}"#,
        );
        assert!(!first.contains("Ada Lovelace"));
        let (_, second) = ask(
            cores,
            Some("second"),
            "POST",
            "/call",
            r#"{"action":"loadDataset","input":null}"#,
        );
        assert!(second.contains("Grace Hopper"));
    }

    #[test]
    fn a_memory_database_boots_open_and_must_be_named() {
        let cores = &mut Cores::Memory(HashMap::new());
        let (status, boot) = ask(
            cores,
            Some("only"),
            "POST",
            "/call",
            r#"{"action":"bootStatus"}"#,
        );
        assert_eq!(status, 200);
        assert!(boot.contains(r#""state":"open""#) && boot.contains(r#""encrypted":true"#));
        let (status, _) = ask(
            cores,
            None,
            "POST",
            "/call",
            r#"{"action":"loadDataset","input":null}"#,
        );
        assert_eq!(status, 400);
    }

    #[test]
    fn an_action_the_core_does_not_have_answers_501() {
        let cores = &mut Cores::Memory(HashMap::new());
        let body = r#"{"action":"noSuchAction","input":null}"#;
        let (status, _) = ask(cores, Some("only"), "POST", super::ACTION_PATH, body);
        assert_eq!(status, 501);
    }

    #[test]
    fn counter_mode_makes_isolated_capture_ids_repeatable() {
        let ids = ShimIds::Counter(CounterId::new());
        assert_eq!(ids.next_id(), "00000000-0000-4000-8000-000000000001");
        assert_eq!(ids.next_id(), "00000000-0000-4000-8000-000000000002");
    }
}
