//! Manual timing test for live and held Worksite name changes at 5,000 Workers with Sync on.

use std::time::Instant;

use rusqlite::{params, Transaction, TransactionBehavior};
use serde_json::json;

use wobble_core::sync::capture::ApplyDataOutcome;

use crate::peers::{pair_after, Peer};

const WORKER_COUNT: usize = 5_000;
const HELD_COUNT: usize = 100;

fn seed_5000_workers(peer: &Peer) {
    peer.call(
        "saveAttributes",
        "",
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
    );

    let ag1 = peer.call("addAgitation", "", Some(json!({ "text": "Scheduling" })))["agitation"]
        ["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let ag2 = peer.call("addAgitation", "", Some(json!({ "text": "Safety" })))["agitation"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let lang1 = peer.call("addLanguage", "", Some(json!({ "name": "English" })))["language"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let lang2 = peer.call("addLanguage", "", Some(json!({ "name": "Spanish" })))["language"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Seed 5,000 made-up Workers in one transaction, matching the bulk-seed pattern in
    // `undo_timing::undo_timing_at_5000_workers`.
    let tx = Transaction::new_unchecked(peer.db.conn(), TransactionBehavior::Immediate).unwrap();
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
            .execute(params![wid, peer.ws, name, email, phone, assessment, notes])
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

fn held_count(peer: &Peer) -> i64 {
    peer.db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM sync_pending_envelopes WHERE worksite_id = ?1",
            params![peer.ws],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
#[ignore = "manual timing: run with --ignored --nocapture"]
fn worksite_change_timing_at_5000_workers() {
    let (a, b) = pair_after(seed_5000_workers);

    let count_b: i64 =
        b.db.conn()
            .query_row(
                "SELECT COUNT(*) FROM workers WHERE worksite_id = ?1",
                params![b.ws],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(count_b, WORKER_COUNT as i64);

    // (a) Time one live Worksite name change from another device.
    a.call(
        "changeWorksite",
        "",
        Some(json!({ "name": "Example Works Live" })),
    );
    let live_ws_envelopes = a.drain();
    assert_eq!(live_ws_envelopes.len(), 1);

    let live_ws_start = Instant::now();
    let live_ws_outcome = b.receive(&live_ws_envelopes[0]).unwrap();
    let live_ws_elapsed = live_ws_start.elapsed();
    assert!(
        matches!(
            live_ws_outcome,
            ApplyDataOutcome::AppliedIncremental { .. } | ApplyDataOutcome::AppliedFull { .. }
        ),
        "unexpected live worksite outcome: {live_ws_outcome:?}"
    );
    assert_eq!(
        b.call("activeWorksite", "", None)["worksite"]["name"],
        "Example Works Live"
    );

    // (b) Time one live Worker name change from another device.
    a.patch("w-0500", "name", json!("Worker 0500 Renamed"));
    let live_worker_envelopes = a.drain();
    assert_eq!(live_worker_envelopes.len(), 1);

    let live_worker_start = Instant::now();
    let live_worker_outcome = b.receive(&live_worker_envelopes[0]).unwrap();
    let live_worker_elapsed = live_worker_start.elapsed();
    assert!(
        matches!(
            live_worker_outcome,
            ApplyDataOutcome::AppliedIncremental {
                workers_updated: 1,
                ..
            }
        ),
        "unexpected live worker outcome: {live_worker_outcome:?}"
    );
    assert_eq!(
        b.worker("w-0500", "name").as_deref(),
        Some("Worker 0500 Renamed")
    );

    // (c) Time 100 held Worksite name changes applied together.
    // Hold 100 Worksite name changes behind one missing predecessor (matching the held-delta
    // path in `crdt::b7_a_held_delta_is_not_marked_seen_and_leaves_the_buffer_once_applied`),
    // then deliver that predecessor so `apply_remote_data_envelope` drains all 100 together.
    a.patch("w-0501", "name", json!("Worker 0501 Gate"));
    let gate = a.drain();
    assert_eq!(gate.len(), 1);

    for i in 1..=HELD_COUNT {
        a.call(
            "changeWorksite",
            "",
            Some(json!({ "name": format!("Example Held {i:03}") })),
        );
    }
    let held_envelopes = a.drain();
    assert_eq!(held_envelopes.len(), HELD_COUNT);

    for envelope in &held_envelopes {
        let outcome = b.receive(envelope).unwrap();
        assert!(
            matches!(outcome, ApplyDataOutcome::Deferred { .. }),
            "expected held envelope to defer: {outcome:?}"
        );
    }
    assert_eq!(held_count(&b), HELD_COUNT as i64);

    let held_start = Instant::now();
    let gate_outcome = b.receive(&gate[0]).unwrap();
    let held_elapsed = held_start.elapsed();
    assert!(
        matches!(
            gate_outcome,
            ApplyDataOutcome::AppliedIncremental {
                workers_updated: 1,
                ..
            }
        ),
        "unexpected gate outcome: {gate_outcome:?}"
    );
    assert_eq!(held_count(&b), 0);
    assert_eq!(
        b.call("activeWorksite", "", None)["worksite"]["name"],
        "Example Held 100"
    );

    eprintln!(
        "live-worksite-name-ms={:.1}",
        live_ws_elapsed.as_secs_f64() * 1000.0
    );
    eprintln!(
        "live-worker-name-ms={:.1}",
        live_worker_elapsed.as_secs_f64() * 1000.0
    );
    eprintln!(
        "held-worksite-100-ms={:.1}",
        held_elapsed.as_secs_f64() * 1000.0
    );
}
