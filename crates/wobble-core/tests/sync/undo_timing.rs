//! Manual timing test for Undo of a delete and Undo of a merge at 5,000 Workers with Sync on.

use std::time::Instant;

use rusqlite::{params, Transaction, TransactionBehavior};
use serde_json::{json, Value};

use wobble_core::actions::fixtures::dispatch;
use wobble_core::db::open_seeded;
use wobble_core::id::CounterId;
use wobble_core::sync::capture::{enable_worksite_sync, save_device_identity};
use wobble_core::sync::crypto::DeviceIdentity;
use wobble_core::sync::SyncMode;

use crate::peers::{first_worksite, request};

const WORKER_COUNT: usize = 5_000;

#[test]
#[ignore = "manual timing: run with --ignored --nocapture"]
fn undo_timing_at_5000_workers() {
    let ids = CounterId::new();
    let db = open_seeded(":memory:", &ids).unwrap();
    let ws = first_worksite(&db);

    assert_eq!(
        dispatch(
            &db,
            &request(
                "saveAttributes",
                "",
                &ws,
                Some(json!([
                    {
                        "id": "dept",
                        "name": "Department",
                        "kind": "category",
                        "options": [
                            { "id": "d-1", "value": "Warehouse" },
                            { "id": "d-2", "value": "Receiving", "parentId": "d-1" },
                            { "id": "d-3", "value": "Shipping", "parentId": "d-1" },
                            { "id": "d-4", "value": "Office" }
                        ]
                    },
                    {
                        "id": "shift",
                        "name": "Shifts",
                        "kind": "tag",
                        "options": [
                            { "id": "s-1", "value": "Day" },
                            { "id": "s-2", "value": "Swing" },
                            { "id": "s-3", "value": "Grave" }
                        ]
                    },
                    {
                        "id": "role",
                        "name": "Role",
                        "kind": "category",
                        "options": [
                            { "id": "r-1", "value": "Picker" },
                            { "id": "r-2", "value": "Driver" }
                        ]
                    }
                ])),
            ),
            &ids,
        )
        .status,
        200
    );

    let ag1 = dispatch(
        &db,
        &request(
            "addAgitation",
            "",
            &ws,
            Some(json!({ "text": "Scheduling" })),
        ),
        &ids,
    )
    .body["agitation"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let ag2 = dispatch(
        &db,
        &request("addAgitation", "", &ws, Some(json!({ "text": "Safety" }))),
        &ids,
    )
    .body["agitation"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let lang1 = dispatch(
        &db,
        &request("addLanguage", "", &ws, Some(json!({ "name": "English" }))),
        &ids,
    )
    .body["language"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let lang2 = dispatch(
        &db,
        &request("addLanguage", "", &ws, Some(json!({ "name": "Spanish" }))),
        &ids,
    )
    .body["language"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Seed 5,000 made-up Workers in one transaction, matching the bulk-seed pattern in
    // `convergence::benchmark_2000_workers_projection_and_snapshot`.
    {
        let tx = Transaction::new_unchecked(db.conn(), TransactionBehavior::Immediate).unwrap();
        let mut ins_w = tx
            .prepare(
                "INSERT INTO workers (id, worksite_id, name, email, phone, assessment, notes) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )
            .unwrap();
        let mut ins_val = tx
            .prepare(
                "INSERT INTO worker_attribute_values (worker_id, attribute_id, value) \
                 VALUES (?1, ?2, ?3)",
            )
            .unwrap();
        let mut ins_ag = tx
            .prepare("INSERT INTO worker_agitations (worker_id, agitation_id) VALUES (?1, ?2)")
            .unwrap();
        let mut ins_lang = tx
            .prepare("INSERT INTO worker_languages (worker_id, language_id) VALUES (?1, ?2)")
            .unwrap();
        let mut ins_rel = tx
            .prepare("INSERT INTO worker_relationships (worker_a_id, worker_b_id) VALUES (?1, ?2)")
            .unwrap();

        let assessments = [
            "Unassessed",
            "Leader",
            "Activist",
            "Supporter",
            "Disengaged",
        ];
        let depts = ["\"d-1\"", "\"d-2\"", "\"d-3\"", "\"d-4\""];
        let shifts = ["[\"s-1\"]", "[\"s-1\",\"s-2\"]", "[\"s-3\"]"];
        let roles = ["\"r-1\"", "\"r-2\""];

        for i in 0..WORKER_COUNT {
            let wid = format!("w-{i:04}");
            let name = format!("Worker {i:04}");
            let email = format!("worker{i:04}@example.test");
            let phone = format!("555-01{:02}-{:04}", i % 100, i);
            let assessment = assessments[i % assessments.len()];
            let notes = if i % 4 == 0 {
                format!(
                    "[{{\"id\":\"n-{i}\",\"text\":\"Floor check-in #{i}\",\"timestamp\":\"2026-10-01T12:00:00.000Z\"}}]"
                )
            } else {
                "[]".to_owned()
            };
            ins_w
                .execute(params![wid, ws, name, email, phone, assessment, notes])
                .unwrap();
            ins_val
                .execute(params![wid, "dept", depts[i % depts.len()]])
                .unwrap();
            ins_val
                .execute(params![wid, "shift", shifts[i % shifts.len()]])
                .unwrap();
            ins_val
                .execute(params![wid, "role", roles[i % roles.len()]])
                .unwrap();
            ins_ag
                .execute(params![wid, if i % 2 == 0 { &ag1 } else { &ag2 }])
                .unwrap();
            ins_lang
                .execute(params![wid, if i % 3 == 0 { &lang2 } else { &lang1 }])
                .unwrap();
            if i > 0 && i % 5 == 0 {
                let prev = format!("w-{:04}", i - 1);
                ins_rel.execute(params![prev, wid]).unwrap();
            }
        }
        drop(ins_w);
        drop(ins_val);
        drop(ins_ag);
        drop(ins_lang);
        drop(ins_rel);
        tx.commit().unwrap();
    }

    let dev = DeviceIdentity::generate("dev-undo-timing".to_owned()).unwrap();
    save_device_identity(db.conn(), &dev).unwrap();
    enable_worksite_sync(
        db.conn(),
        &ws,
        SyncMode::AlwaysAvailableDropbox,
        Some("ns-undo-timing".to_owned()),
    )
    .unwrap();

    // (a) Time one Undo of a single delete of one Worker.
    let del_resp = dispatch(&db, &request("deleteWorker", "w-0500", &ws, None), &ids);
    assert!(
        del_resp.status < 300,
        "deleteWorker failed: {:?}",
        del_resp.body
    );
    let del_edit = del_resp.edit.expect("deleteWorker edit number");

    let undo_del_req = request("undo", "", &ws, Some(json!({ "edit": del_edit })));
    let undo_del_start = Instant::now();
    let undo_del_resp = dispatch(&db, &undo_del_req, &ids);
    let undo_del_elapsed = undo_del_start.elapsed();
    assert_eq!(
        undo_del_resp.status, 200,
        "undo delete failed: {:?}",
        undo_del_resp.body
    );
    assert_eq!(undo_del_resp.body, json!({ "restored": 1, "kept": 0 }));

    // (b) Time one Undo of a merge of two Workers.
    let preview_resp = dispatch(
        &db,
        &request(
            "previewMerge",
            "",
            &ws,
            Some(json!({ "survivorId": "w-1000", "absorbedId": "w-1001" })),
        ),
        &ids,
    );
    assert_eq!(
        preview_resp.status, 200,
        "previewMerge failed: {:?}",
        preview_resp.body
    );
    let sides = |conflicts: &Value, key: &str| -> Value {
        conflicts
            .as_array()
            .unwrap()
            .iter()
            .map(|c| (c[key].as_str().unwrap().to_owned(), json!("survivor")))
            .collect::<serde_json::Map<_, _>>()
            .into()
    };
    let merge_body = json!({
        "survivorId": "w-1000",
        "absorbedId": "w-1001",
        "readSet": preview_resp.body["readSet"],
        "decisions": {
            "scalars": sides(&preview_resp.body["scalarConflicts"], "field"),
            "attributes": sides(&preview_resp.body["attributeConflicts"], "attributeId"),
        },
    });
    let merge_resp = dispatch(
        &db,
        &request("mergeWorkers", "", &ws, Some(merge_body)),
        &ids,
    );
    assert_eq!(
        merge_resp.status, 200,
        "mergeWorkers failed: {:?}",
        merge_resp.body
    );
    let merge_edit = merge_resp.edit.expect("mergeWorkers edit number");

    let undo_merge_req = request("undo", "", &ws, Some(json!({ "edit": merge_edit })));
    let undo_merge_start = Instant::now();
    let undo_merge_resp = dispatch(&db, &undo_merge_req, &ids);
    let undo_merge_elapsed = undo_merge_start.elapsed();
    assert_eq!(
        undo_merge_resp.status, 200,
        "undo merge failed: {:?}",
        undo_merge_resp.body
    );
    assert_eq!(undo_merge_resp.body, json!({ "restored": 1, "kept": 0 }));

    let count: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM workers WHERE worksite_id = ?1",
            params![ws],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, WORKER_COUNT as i64);

    eprintln!(
        "undo-delete-ms={:.1}",
        undo_del_elapsed.as_secs_f64() * 1000.0
    );
    eprintln!(
        "undo-merge-ms={:.1}",
        undo_merge_elapsed.as_secs_f64() * 1000.0
    );
}
