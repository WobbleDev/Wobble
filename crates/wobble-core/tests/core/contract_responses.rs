//! Canonical 2xx response fixtures for the frontend contract decoders.
//!
//! Run `cargo test -p wobble-core --test core contract_responses::regenerate_responses_fixture -- --ignored`
//! after intentional response-shape changes to rewrite `contract/fixtures/responses.json`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use wobble_core::db::open_seeded_legacy_fixture;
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
    let worksite_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM worksites ORDER BY rowid LIMIT 1",
            [],
            |row| row.get(0),
        )
        .expect("seeded worksite exists");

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
    record(
        "POST",
        "/api/agitations",
        Some(&worksite_id),
        Some(json!({ "text": "Scheduling" })),
    );
    record(
        "POST",
        "/api/languages",
        Some(&worksite_id),
        Some(json!({ "name": "Spanish" })),
    );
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
    record(
        "POST",
        "/api/erase",
        None,
        Some(json!({ "confirm": "erase" })),
    );

    drop(db);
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
