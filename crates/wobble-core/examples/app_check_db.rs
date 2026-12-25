//! Prepares and times the synthetic databases `npm run check:app -- edit-timing` uses.
//!
//! `app_check_db enable-sync <database> <passphrase>` turns on Dropbox mode for the first
//! Worksite with no account connected, so edits are captured for Sync and nothing is sent.
//!
//! `app_check_db time <database> <passphrase> <runs> <reply-file>` changes one Assessment and
//! reads the dataset `runs` times, as the app does after an edit. It writes the last dataset
//! reply to `reply-file` and prints the times in milliseconds.

use std::time::Instant;

use serde_json::{json, Value};
use wobble_core::actions::{Call, Reply};
use wobble_core::handle::{App, Request, Response};
use wobble_core::id::RandomId;
use wobble_core::sync::capture::enable_worksite_sync_on_db;
use wobble_core::sync::SyncMode;

fn call(app: &App, method: &str, path: &str, worksite: Option<&str>, body: Value) -> Response {
    let mut headers = vec![("content-type".to_owned(), "application/json".to_owned())];
    if let Some(worksite) = worksite {
        headers.push(("x-wobble-worksite".to_owned(), worksite.to_owned()));
    }
    let request = Request {
        method: method.to_owned(),
        path: path.to_owned(),
        query: String::new(),
        headers,
        body: (!body.is_null()).then(|| body.to_string()),
    };
    let response = app.handle(&request, &RandomId);
    assert!(
        response.status < 300,
        "{method} {path} answered {}: {}",
        response.status,
        response.body
    );
    response
}

fn load_dataset(app: &App, worksite: Option<&str>) -> Reply {
    let reply = app.call(
        Call {
            action: "loadDataset".to_owned(),
            input: Value::Null,
            worksite: worksite.map(str::to_owned),
            locale: None,
        },
        &RandomId,
    );
    assert!(
        matches!(reply, Reply::Done { .. }),
        "loadDataset failed: {reply:?}"
    );
    reply
}

fn text(value: &Value) -> &str {
    value.as_str().expect("a string in the reply")
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [command, path, passphrase, rest @ ..] = args.as_slice() else {
        return Err("usage: app_check_db <enable-sync|time> <database> <passphrase> [...]".into());
    };

    let mut app = App::locked(path);
    // The app logs each request, so the timing does too.
    app.set_event_log(format!("{path}.logs"));
    call(
        &app,
        "POST",
        "/api/boot-unlock",
        None,
        json!({ "passphrase": passphrase }),
    );

    match (command.as_str(), rest) {
        ("enable-sync", []) => {
            app.with_sync_db(|db| {
                let worksite: String =
                    db.conn()
                        .query_row("SELECT id FROM worksites LIMIT 1", [], |row| row.get(0))?;
                enable_worksite_sync_on_db(db, &worksite, SyncMode::AlwaysAvailableDropbox, None)?;
                Ok(())
            })?;
            println!("{}", json!({ "sync": "on" }));
        }
        ("time", [runs, reply_file]) => {
            let dataset = match load_dataset(&app, None) {
                Reply::Done { value, .. } => value,
                Reply::Failed(failure) => panic!("loadDataset failed: {failure:?}"),
            };
            let worksite = text(&dataset["worksite"]["id"]).to_owned();
            let worker_id = text(&dataset["workers"][0]["id"]).to_owned();
            let queued = || {
                app.with_sync_db(|db| {
                    Ok(db
                        .conn()
                        .query_row("SELECT count(*) FROM sync_outbox", [], |row| {
                            row.get::<_, i64>(0)
                        })?)
                })
            };
            let queued_before = queued()?;

            let mut edit_ms = Vec::new();
            let mut dataset_ms = Vec::new();
            let mut reply = None;
            for run in 0..runs.parse::<u32>()? {
                let assessment = if run % 2 == 0 { "Leader" } else { "Supporter" };
                let edit = Call {
                    action: "editWorker".to_owned(),
                    input: json!({
                        "id": worker_id,
                        "change": { "kind": "assessment", "value": assessment }
                    }),
                    worksite: Some(worksite.clone()),
                    locale: None,
                };
                let start = Instant::now();
                match app.call(edit, &RandomId) {
                    Reply::Done { .. } => {}
                    Reply::Failed(failure) => {
                        panic!("editWorker failed ({}): {}", failure.code, failure.message)
                    }
                }
                edit_ms.push(start.elapsed().as_secs_f64() * 1000.0);

                let start = Instant::now();
                let response = load_dataset(&app, Some(&worksite));
                dataset_ms.push(start.elapsed().as_secs_f64() * 1000.0);
                reply = Some(response);
            }
            std::fs::write(reply_file, serde_json::to_string(&reply)?)?;

            let (mode, lifecycle) = app.with_sync_db(|db| {
                wobble_core::sync::lifecycle::worksite_sync_status(db.conn(), &worksite)
            })?;
            let sync = json!({
                "mode": mode.as_str(),
                "lifecycle": lifecycle.as_str(),
                "envelopesQueuedWhileTiming": queued()? - queued_before,
            });
            println!(
                "{}",
                json!({ "editMs": edit_ms, "datasetMs": dataset_ms, "sync": sync })
            );
        }
        _ => return Err(format!("unknown command: {command}").into()),
    }
    Ok(())
}
