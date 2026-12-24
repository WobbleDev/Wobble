//! Canonical response fixtures for the frontend contract: each route's 2xx reply, then a few
//! error replies, whose status and code the browser mock must match.
//!
//! Run `cargo test -p wobble-core --test core contract_responses::regenerate_responses_fixture -- --ignored`
//! after intentional response-shape changes to rewrite `contract/fixtures/responses.json`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use wobble_core::db::{open_seeded_legacy_fixture, Db};
use wobble_core::handle::{App, Response};
use wobble_core::id::CounterId;
use wobble_core::router::dispatch;

use crate::common::http::request;
use crate::common::{remove_database, temp_db_path};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResponseFixture {
    method: String,
    path: String,
    request_body: Value,
    status: u16,
    body: Value,
}

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../contract/fixtures/responses.json")
}

/// Replaces what differs between machines and runs (paths, clocks, build details), so the
/// committed fixture can be compared with a fresh capture.
fn settle(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(settle),
        Value::Object(fields) => {
            for (key, field) in fields {
                let settled = match key.as_str() {
                    "path" => json!("/fixture/workers.sqlite"),
                    "safetyCopyPath" => json!("/fixture/workers.sqlite.pre-erase.sqlite"),
                    "modifiedAt" | "lastBackupAt" => json!("2026-01-02T03:04:05Z"),
                    "sizeBytes" => json!(4096),
                    "build" => json!("wobble-core 0.0.1 (debug)"),
                    "platform" => json!("macOS · Apple silicon"),
                    _ => {
                        settle(field);
                        continue;
                    }
                };
                if !field.is_null() {
                    *field = settled;
                }
            }
        }
        _ => {}
    }
}

fn capture_canonical_responses() -> Vec<ResponseFixture> {
    let db_path = temp_db_path("contract-responses.sqlite");
    remove_database(&db_path);

    let ids = CounterId::new();
    let db = open_seeded_legacy_fixture(&db_path, &ids).expect("seeded file-backed database opens");
    let worksite_id = first_worksite_id(&db);

    let mut fixtures = Vec::new();
    let mut record = |method: &str, path: &str, worksite: Option<&str>, body: Option<Value>| {
        let req = request(method, path, worksite, body.clone());
        let resp = dispatch(&db, &req, &ids);
        assert!(
            (200..=299).contains(&resp.status),
            "{method} {path} returned {}: {}",
            resp.status,
            resp.body
        );
        let mut reply = resp.body;
        settle(&mut reply);
        fixtures.push(ResponseFixture {
            method: method.to_owned(),
            path: path.to_owned(),
            request_body: body.unwrap_or(Value::Null),
            status: resp.status,
            body: reply.clone(),
        });
        reply
    };

    record("GET", "/api/worksite/counts", None, None);
    record("GET", "/api/worksite", Some(&worksite_id), None);
    record("POST", "/api/worksite", None, Some(json!({})));
    record("GET", "/api/views", Some(&worksite_id), None);
    record("GET", "/api/dataset", Some(&worksite_id), None);
    record("GET", "/api/settings", None, None);
    record(
        "PUT",
        "/api/settings",
        None,
        Some(json!({ "theme": "dark" })),
    );
    record("DELETE", "/api/settings", None, None);
    record("GET", "/api/auto-backup", None, None);
    record(
        "PUT",
        "/api/auto-backup",
        None,
        Some(json!({ "enabled": true, "frequency": "daily" })),
    );
    record(
        "POST",
        "/api/auto-backup/run",
        None,
        Some(json!({ "force": false })),
    );
    record("GET", "/api/runtime", None, None);
    record("GET", "/api/data-file", None, None);
    record("GET", "/api/sync/status", Some(&worksite_id), None);
    record("GET", "/api/sync/account", None, None);
    let added = record(
        "POST",
        "/api/workers",
        Some(&worksite_id),
        Some(json!({ "name": "Ada Lovelace" })),
    );
    record("GET", "/api/worker-drafts/new", Some(&worksite_id), None);
    // Setup, not examples: the Agitations and Languages are actions, which this file does not
    // record.
    for (path, body) in [
        ("/api/agitations", json!({ "text": "Scheduling" })),
        ("/api/languages", json!({ "name": "Spanish" })),
    ] {
        let request = request("POST", path, Some(&worksite_id), Some(body));
        wobble_core::actions::fixtures::dispatch(&db, &request, &ids);
    }
    record(
        "POST",
        "/api/configuration/preview",
        Some(&worksite_id),
        Some(json!({
            "attributes": [],
            "agitations": [],
            "languages": []
        })),
    );
    record(
        "POST",
        "/api/configuration/abbreviations",
        Some(&worksite_id),
        Some(json!({
            "attributes": [],
            "agitations": [],
            "languages": []
        })),
    );
    // The Attribute edit needs an answer to choose. Adding one is setup, not an example:
    // the frontend spec makes its own.
    let answer_id = "department-nursing";
    let mut attributes = dispatch(
        &db,
        &request("GET", "/api/dataset", Some(&worksite_id), None),
        &ids,
    )
    .body["attributes"]
        .take();
    attributes[0]["options"] = json!([{ "id": answer_id, "value": "Nursing" }]);
    let attribute_id = attributes[0]["id"].clone();
    let saved = dispatch(
        &db,
        &request(
            "PUT",
            "/api/attributes",
            Some(&worksite_id),
            Some(attributes),
        ),
        &ids,
    );
    assert_eq!(saved.status, 200, "{}", saved.body);

    let worker_path = format!(
        "/api/workers/{}",
        added["worker"]["id"].as_str().expect("the added Worker")
    );
    record(
        "PATCH",
        &worker_path,
        Some(&worksite_id),
        Some(json!({ "attributeId": attribute_id, "value": answer_id })),
    );
    record(
        "PATCH",
        &worker_path,
        Some(&worksite_id),
        Some(json!({ "field": "assessment", "value": "Supporter" })),
    );
    // The edit to undo is setup, not an example. Its number depends on what else the process
    // has saved, so the fixture names it 1, as a mock's first edit is.
    let renamed = dispatch(
        &db,
        &request(
            "PATCH",
            &worker_path,
            Some(&worksite_id),
            Some(json!({ "field": "name", "value": "Ada Byron" })),
        ),
        &ids,
    );
    let edit: u64 = renamed
        .headers
        .iter()
        .find(|(name, _)| name == "x-wobble-edit")
        .and_then(|(_, id)| id.parse().ok())
        .expect("the saved edit's number");
    record("POST", "/api/undo", None, Some(json!({ "edit": edit })));
    record(
        "POST",
        "/api/erase",
        None,
        Some(json!({ "confirm": "erase" })),
    );

    let undone = fixtures.iter_mut().find(|f| f.path == "/api/undo");
    undone.expect("the Undo example").request_body = json!({ "edit": 1 });

    drop(db);
    remove_database(&db_path);
    fixtures.extend(capture_refusals());
    fixtures
}

fn first_worksite_id(db: &Db) -> String {
    db.conn()
        .query_row(
            "SELECT id FROM worksites ORDER BY rowid LIMIT 1",
            [],
            |row| row.get(0),
        )
        .expect("seeded worksite exists")
}

/// One error reply of each kind: a validation error, a missing record, a conflict, a locked
/// database and a database from a newer version.
fn capture_refusals() -> Vec<ResponseFixture> {
    let db_path = temp_db_path("contract-refusals.sqlite");
    remove_database(&db_path);

    let ids = CounterId::new();
    let db = open_seeded_legacy_fixture(&db_path, &ids).expect("seeded file-backed database opens");
    let worksite_id = first_worksite_id(&db);
    let send = |method: &str, path: &str, body: Value| {
        let req = request(method, path, Some(&worksite_id), Some(body));
        dispatch(&db, &req, &ids)
    };

    let mut fixtures = Vec::new();
    let mut keep = |method: &str, path: &str, body: Value, status: u16, resp: Response| {
        assert_eq!(resp.status, status, "{method} {path}: {}", resp.body);
        fixtures.push(ResponseFixture {
            method: method.to_owned(),
            path: path.to_owned(),
            request_body: body,
            status,
            body: resp.body,
        });
    };

    let added = send("POST", "/api/workers", json!({ "name": "Ada Lovelace" }));
    let worker_path = format!(
        "/api/workers/{}",
        added.body["worker"]["id"]
            .as_str()
            .expect("the added Worker")
    );
    let body = json!({ "field": "attribute", "attributeId": "department", "value": "" });
    let resp = send("PATCH", &worker_path, body.clone());
    keep("PATCH", &worker_path, body, 400, resp);

    // No edit is numbered 0.
    let body = json!({ "edit": 0 });
    let resp = send("POST", "/api/undo", body.clone());
    keep("POST", "/api/undo", body, 409, resp);

    let body = json!({ "field": "assessment", "value": "Supporter", "expected": "Leader" });
    let resp = send("PATCH", &worker_path, body.clone());
    keep("PATCH", &worker_path, body, 409, resp);

    let path = "/api/workers/no-such-worker";
    let body = json!({ "field": "assessment", "value": "Supporter" });
    let resp = send("PATCH", path, body.clone());
    keep("PATCH", path, body, 404, resp);

    let view = json!({
        "name": "Supporters",
        "snapshot": {
            "version": 1,
            "kind": "workers",
            "workers": {
                "filters": {
                    "population": { "answers": {}, "exactAnswers": {}, "missing": [] },
                    "agitations": [],
                    "languages": [],
                    "assessments": ["Supporter"]
                },
                "sort": [],
                "hiddenColumns": [],
                "order": []
            }
        }
    });
    let saved = send("POST", "/api/views", view.clone());
    assert_eq!(saved.status, 201, "{}", saved.body);
    let resp = send("POST", "/api/views", view.clone());
    keep("POST", "/api/views", view, 409, resp);

    // Mark the file as written by a newer version, then meet it as the app does at start-up.
    db.conn()
        .execute(
            "INSERT INTO schema_migrations (version, name) VALUES (999, 'from-the-future')",
            [],
        )
        .expect("records a newer version");
    drop(db);
    let app = App::locked(&db_path);

    let resp = app.handle(&request("GET", "/api/dataset", None, None), &ids);
    keep("GET", "/api/dataset", Value::Null, 423, resp);

    let passphrase = "synthetic contract passphrase";
    let body = json!({ "passphrase": passphrase, "confirm": passphrase });
    let req = request("POST", "/api/boot-unlock", None, Some(body.clone()));
    let resp = app.handle(&req, &ids);
    keep("POST", "/api/boot-unlock", body, 409, resp);

    remove_database(&db_path);
    fixtures
}

#[test]
#[ignore = "regenerates contract/fixtures/responses.json"]
fn regenerate_responses_fixture() {
    let fixtures = capture_canonical_responses();
    let json = serde_json::to_string_pretty(&fixtures).expect("serializes responses fixture");
    std::fs::write(fixture_path(), format!("{json}\n")).expect("writes responses.json");
}

#[test]
fn the_committed_fixture_matches_what_the_core_replies() {
    let committed: Vec<ResponseFixture> =
        serde_json::from_str(&std::fs::read_to_string(fixture_path()).expect("reads the fixture"))
            .expect("parses the fixture");
    let current = capture_canonical_responses();
    assert_eq!(committed.len(), current.len(), "regenerate responses.json");
    for (committed, current) in committed.iter().zip(&current) {
        assert_eq!(
            serde_json::to_value(committed).unwrap(),
            serde_json::to_value(current).unwrap(),
            "{} {} changed; regenerate responses.json if that is intended",
            current.method,
            current.path
        );
    }
}
