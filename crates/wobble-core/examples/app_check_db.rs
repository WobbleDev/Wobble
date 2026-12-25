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
use wobble_core::handle::App;
use wobble_core::id::RandomId;
use wobble_core::sync::capture::enable_worksite_sync_on_db;
use wobble_core::sync::SyncMode;

/// Runs an action that must succeed.
fn call(app: &App, action: &str, input: Value, worksite: Option<&str>) -> Reply {
    let call = Call {
        action: action.to_owned(),
        input,
        worksite: worksite.map(str::to_owned),
        locale: None,
    };
    let reply = app.call(call, &RandomId);
    assert!(
        matches!(reply, Reply::Done { .. }),
        "{action} failed: {reply:?}"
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
    call(&app, "unlock", json!({ "passphrase": passphrase }), None);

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
            let Reply::Done { value: dataset, .. } = call(&app, "loadDataset", Value::Null, None)
            else {
                unreachable!("`call` checks this");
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
                let input = json!({
                    "id": worker_id,
                    "change": { "kind": "assessment", "value": assessment }
                });
                let start = Instant::now();
                call(&app, "editWorker", input, Some(&worksite));
                edit_ms.push(start.elapsed().as_secs_f64() * 1000.0);

                let start = Instant::now();
                let response = call(&app, "loadDataset", Value::Null, Some(&worksite));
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
