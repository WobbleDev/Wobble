//! Spike 1 verification suite & 2,000-worker benchmark for `wobble-core::sync`.
//!
//! Covers:
//! 1. Concurrent offline edits (attribute delete/move, Single<->Multi flip, colliding
//!    agitation/language names, concurrent `worker_merge` cycles + `undo_merge`, active
//!    `worker_drafts` preservation) merging cleanly and passing `GET /api/dataset` without 500.
//! 2. Streaming zstd zip-bomb rejection, selective sealed-box stripping rejection, benign
//!    concurrent rotation merge (`n + 2` ordered by `signer_device_id`), mutual/cross-branch
//!    revocation halt (`peer_conflict_halted`), MAC-bound `JoinRequest` + signed `JoinApproval`,
//!    and `F_ack`-gated active-peer compaction.
//! 3. Freelist byte-scan confirming stripped secrets do not appear anywhere in raw exported
//!    backup SQLite bytes after `PRAGMA secure_delete = ON` + `VACUUM`, `.pre-rotation-*.sqlite`
//!    retaining sync tables intact, and `Restore...` setting `disconnected_after_restore`.
//! 4. 2,000-worker benchmark measuring incremental delta projection latency, full
//!    canonicalization + commit latency, and compressed shallow bootstrap snapshot size.

use std::path::PathBuf;
use std::time::Instant;

use rusqlite::{params, Transaction, TransactionBehavior};
use serde_json::{json, Value};

use wobble_core::db::{open_seeded, Db};
use wobble_core::handle::Request;
use wobble_core::id::{CounterId, RandomId};
use wobble_core::key::{copy_db_keyed, Secret};
use wobble_core::open_database::OpenDatabase;
use wobble_core::router::dispatch;
use wobble_core::sync::canonicalize::{canonicalize, project_to_sqlite};
use wobble_core::sync::capture::{
    apply_remote_data_envelope_on_db, apply_remote_key_rotation, bootstrap_joined_worksite,
    enable_worksite_sync, export_joiner_bootstrap_snapshot, load_current_epoch_material,
    load_or_create_device_identity, record_peer_ack_vv, save_device_identity,
    try_compact_local_history_at_f_ack, update_member_registry, ApplyDataOutcome,
    ApplyRotationOutcome,
};
use wobble_core::sync::crdt::WorksiteCrdt;
use wobble_core::sync::crypto::{
    BootstrapSecret, DataEnvelope, DataEnvelopeKind, DeviceIdentity, EpochKey, JoinApproval,
    JoinRequest, KeyRotationEnvelope,
};
use wobble_core::sync::lifecycle::worksite_sync_status;
use wobble_core::sync::{LifecycleState, SyncMode};
use wobble_core::worker_draft_persistence::{get_worker_draft, NEW_WORKER_DRAFT_ID};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "wobble-sync-spike1-{label}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn req(method: &str, path: &str, worksite_id: &str, body: Option<Value>) -> Request {
    let mut headers = vec![("x-wobble-worksite".to_owned(), worksite_id.to_owned())];
    if body.is_some() {
        headers.push(("content-type".to_owned(), "application/json".to_owned()));
    }
    Request {
        method: method.to_owned(),
        path: path.to_owned(),
        query: String::new(),
        headers,
        body: body.map(|b| b.to_string()),
    }
}

fn first_worksite_id(db: &Db) -> String {
    db.conn()
        .query_row("SELECT id FROM worksites LIMIT 1", [], |r| r.get(0))
        .unwrap()
}

fn drain_outbox(db: &Db, worksite_id: &str) -> Vec<Vec<u8>> {
    let envelopes: Vec<Vec<u8>> = {
        let mut stmt = db
            .conn()
            .prepare("SELECT envelope_bytes FROM sync_outbox WHERE worksite_id = ?1 ORDER BY rowid")
            .unwrap();
        let rows = stmt
            .query_map(params![worksite_id], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        rows
    };
    db.conn()
        .execute(
            "DELETE FROM sync_outbox WHERE worksite_id = ?1",
            params![worksite_id],
        )
        .unwrap();
    envelopes
}

fn read_crdt(db: &Db, worksite_id: &str) -> WorksiteCrdt {
    let blob: Vec<u8> = db
        .conn()
        .query_row(
            "SELECT crdt_doc_blob FROM sync_worksite_state WHERE worksite_id = ?1",
            params![worksite_id],
            |r| r.get(0),
        )
        .unwrap();
    WorksiteCrdt::from_bytes(&blob).unwrap()
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn concurrent_offline_edits_merge_cleanly_and_pass_dataset_without_500() {
    let ids_a = CounterId::new();
    let db_a = open_seeded(":memory:", &ids_a).unwrap();
    let worksite_id = first_worksite_id(&db_a);

    // Configure starting schema with nested answers, Single-Select dept, Multi-Select shifts,
    // plus an extra attribute `extra` that Peer A will later remove offline.
    let init_attrs = dispatch(
        &db_a,
        &req(
            "PUT",
            "/api/attributes",
            &worksite_id,
            Some(json!([
                {
                    "id": "dept",
                    "name": "Department",
                    "kind": "category",
                    "options": [
                        { "id": "d-foh", "value": "Front of House" },
                        { "id": "d-server", "value": "Server", "parentId": "d-foh" },
                        { "id": "d-boh", "value": "Back of House" }
                    ]
                },
                {
                    "id": "shifts",
                    "name": "Shifts",
                    "kind": "tag",
                    "options": [
                        { "id": "s-am", "value": "Morning" },
                        { "id": "s-pm", "value": "Evening" }
                    ]
                },
                {
                    "id": "extra",
                    "name": "Zone",
                    "kind": "category",
                    "options": [
                        { "id": "z-north", "value": "North" }
                    ]
                }
            ])),
        ),
        &ids_a,
    );
    assert_eq!(init_attrs.status, 200, "{:?}", init_attrs.body);

    // Create shared initial agitation + language + 4 workers + relationships + saved view.
    let ag_pay = dispatch(
        &db_a,
        &req(
            "POST",
            "/api/agitations",
            &worksite_id,
            Some(json!({ "text": "Pay" })),
        ),
        &ids_a,
    )
    .body["agitation"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let lang_en = dispatch(
        &db_a,
        &req(
            "POST",
            "/api/languages",
            &worksite_id,
            Some(json!({ "name": "English" })),
        ),
        &ids_a,
    )
    .body["language"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let create_worker = |name: &str, dept: &str, shifts: Value, extra: &str| -> String {
        let resp = dispatch(
            &db_a,
            &req(
                "POST",
                "/api/workers",
                &worksite_id,
                Some(json!({
                    "name": name,
                    "email": "",
                    "phone": "",
                    "assessment": "Supporter",
                    "attributes": { "dept": dept, "shifts": shifts, "extra": extra },
                    "agitations": [&ag_pay],
                    "languages": [&lang_en],
                    "relationships": [],
                    "notes": []
                })),
            ),
            &ids_a,
        );
        assert_eq!(resp.status, 201, "{:?}", resp.body);
        resp.body["worker"]["id"].as_str().unwrap().to_owned()
    };

    let w1 = create_worker("Worker One", "d-server", json!(["s-am", "s-pm"]), "z-north");
    let w2 = create_worker("Worker Two", "d-boh", json!(["s-pm"]), "z-north");
    let w3 = create_worker("Worker Three", "d-foh", json!(["s-am"]), "");
    let w4 = create_worker("Worker Four", "d-boh", json!(["s-pm"]), "");

    // Link w3 <-> w4 and w1 <-> w2.
    assert_eq!(
        dispatch(
            &db_a,
            &req(
                "PATCH",
                &format!("/api/workers/{w3}"),
                &worksite_id,
                Some(json!({ "field": "relationships", "action": "add", "value": { "id": w4 } })),
            ),
            &ids_a,
        )
        .status,
        200
    );
    assert_eq!(
        dispatch(
            &db_a,
            &req(
                "PATCH",
                &format!("/api/workers/{w1}"),
                &worksite_id,
                Some(json!({ "field": "relationships", "action": "add", "value": { "id": w2 } })),
            ),
            &ids_a,
        )
        .status,
        200
    );

    // Save a Workers view referencing `extra` and `z-north` so we prove stale filter pruning.
    let view_resp = dispatch(
        &db_a,
        &req(
            "POST",
            "/api/views",
            &worksite_id,
            Some(json!({
                "name": "Zone Watch",
                "snapshot": {
                    "version": 1,
                    "kind": "workers",
                    "workers": {
                        "filters": {
                            "population": {
                                "answers": { "extra": ["z-north"], "dept": ["d-server"] },
                                "exactAnswers": {},
                                "missing": ["extra"]
                            },
                            "agitations": [&ag_pay],
                            "languages": [&lang_en],
                            "assessments": ["Supporter"]
                        },
                        "sort": [{ "column": "extra", "descending": false }, { "column": "name", "descending": false }],
                        "hiddenColumns": ["extra"],
                        "order": ["name", "extra", "dept"]
                    }
                }
            })),
        ),
        &ids_a,
    );
    assert_eq!(view_resp.status, 201, "{:?}", view_resp.body);

    // Enable sync on Peer A, create Peer B with its own identity, and bootstrap Peer B.
    let dev_a = DeviceIdentity::generate("dev-peer-a".to_owned()).unwrap();
    save_device_identity(db_a.conn(), &dev_a).unwrap();
    let enabled = enable_worksite_sync(
        db_a.conn(),
        &worksite_id,
        SyncMode::AlwaysAvailableDropbox,
        Some("ns-folder-1".to_owned()),
    )
    .unwrap();

    let ids_b = RandomId;
    let db_b = open_seeded(":memory:", &ids_b).unwrap();
    let dev_b = DeviceIdentity::generate("dev-peer-b".to_owned()).unwrap();
    save_device_identity(db_b.conn(), &dev_b).unwrap();

    let (epoch, epoch_id, epoch_key, mut registry) =
        load_current_epoch_material(db_a.conn(), &worksite_id).unwrap();
    registry
        .add_peer(dev_b.peer_record(None, None, None))
        .unwrap();
    update_member_registry(db_a.conn(), &worksite_id, &registry).unwrap();

    let snapshot_blob: Vec<u8> = db_a
        .conn()
        .query_row(
            "SELECT crdt_doc_blob FROM sync_worksite_state WHERE worksite_id = ?1",
            params![worksite_id],
            |r| r.get(0),
        )
        .unwrap();
    bootstrap_joined_worksite(
        db_b.conn(),
        &worksite_id,
        SyncMode::AlwaysAvailableDropbox,
        epoch,
        epoch_id,
        &epoch_key,
        &registry,
        &snapshot_blob,
        Some("ns-folder-1".to_owned()),
    )
    .unwrap();
    // Clear initial outbox on A so we only exchange offline deltas below.
    let _ = drain_outbox(&db_a, &worksite_id);
    assert_eq!(enabled.epoch, 1);

    // === OFFLINE ON PEER B ===
    // 1. Hold an open local draft on w1 referencing `extra`/`z-north`, multi-select `shifts`,
    //    `ag_pay`, `lang_en`, and `w2` (which Peer A will merge away!).
    let draft_resp = dispatch(
        &db_b,
        &req(
            "PUT",
            &format!("/api/worker-drafts/{w1}"),
            &worksite_id,
            Some(json!({
                "update": {
                    "name": "Worker One (Local Unsaved Draft)",
                    "email": "worker1@example.test",
                    "phone": "",
                    "assessment": "Leader",
                    "attributes": {
                        "dept": "d-server",
                        "shifts": ["s-am", "s-pm"],
                        "extra": "z-north"
                    },
                    "agitations": [&ag_pay],
                    "languages": [&lang_en],
                    "relationships": [&w2],
                    "notes": []
                },
                "pendingNote": { "text": "unsaved breakroom note" },
                "base": null
            })),
        ),
        &ids_b,
    );
    assert_eq!(draft_resp.status, 200, "{:?}", draft_resp.body);

    // 2. Also hold a "new" worker draft on Peer B.
    assert_eq!(
        dispatch(
            &db_b,
            &req(
                "PUT",
                &format!("/api/worker-drafts/{NEW_WORKER_DRAFT_ID}"),
                &worksite_id,
                Some(json!({
                    "update": {
                        "name": "New Hire Draft",
                        "email": "",
                        "phone": "",
                        "assessment": "Unassessed",
                        "attributes": { "dept": "", "shifts": ["s-am", "s-pm"], "extra": "z-north" },
                        "agitations": [],
                        "languages": [],
                        "relationships": [],
                        "notes": []
                    },
                    "pendingNote": { "text": "" },
                    "base": null
                })),
            ),
            &ids_b,
        )
        .status,
        200
    );

    // 3. Peer B adds colliding agitation "Scheduling" and language "Spanish", adds a note on w1,
    //    and merges w4 <- w3 (creating half of a concurrent merge cycle with Peer A's w3 <- w4!).
    let ag_b = dispatch(
        &db_b,
        &req(
            "POST",
            "/api/agitations",
            &worksite_id,
            Some(json!({ "text": "Scheduling" })),
        ),
        &ids_b,
    )
    .body["agitation"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let lang_b = dispatch(
        &db_b,
        &req(
            "POST",
            "/api/languages",
            &worksite_id,
            Some(json!({ "name": "Spanish" })),
        ),
        &ids_b,
    )
    .body["language"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    assert_eq!(
        dispatch(
            &db_b,
            &req(
                "PATCH",
                &format!("/api/workers/{w1}"),
                &worksite_id,
                Some(json!({ "field": "notes", "action": "add", "value": { "text": "Talked on break" } })),
            ),
            &ids_b,
        )
        .status,
        200
    );

    // Peer B merges w4 (survivor) <- w3 (absorbed).
    let prev_b = dispatch(
        &db_b,
        &req(
            "POST",
            "/api/worker-merge/preview",
            &worksite_id,
            Some(json!({ "survivorId": w4, "absorbedId": w3 })),
        ),
        &ids_b,
    );
    assert_eq!(prev_b.status, 200, "{:?}", prev_b.body);
    let commit_b = dispatch(
        &db_b,
        &req(
            "POST",
            "/api/worker-merge",
            &worksite_id,
            Some(json!({
                "survivorId": w4,
                "absorbedId": w3,
                "readSet": prev_b.body["readSet"],
                "decisions": {
                    "scalars": { "name": "survivor" },
                    "attributes": { "dept": "survivor" }
                }
            })),
        ),
        &ids_b,
    );
    assert_eq!(commit_b.status, 200, "{:?}", commit_b.body);

    // === OFFLINE ON PEER A ===
    // 1. Peer A updates Worksite title & goal, adds colliding "scheduling" + "SPANISH" with different IDs.
    assert_eq!(
        dispatch(
            &db_a,
            &req(
                "PUT",
                "/api/worksite",
                &worksite_id,
                Some(json!({ "name": "Warehouse Local 42", "committeeGoal": 15 })),
            ),
            &ids_a,
        )
        .status,
        200
    );
    let ag_a = dispatch(
        &db_a,
        &req(
            "POST",
            "/api/agitations",
            &worksite_id,
            Some(json!({ "text": "scheduling" })),
        ),
        &ids_a,
    )
    .body["agitation"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let lang_a = dispatch(
        &db_a,
        &req(
            "POST",
            "/api/languages",
            &worksite_id,
            Some(json!({ "name": "SPANISH" })),
        ),
        &ids_a,
    )
    .body["language"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(ag_a, ag_b);
    assert_ne!(lang_a, lang_b);

    // 2. Peer A merges w1 (survivor) <- w2 (absorbed), AND merges w3 (survivor) <- w4 (absorbed)!
    //    Together with Peer B's w4 <- w3, this forms a concurrent merge cycle w3 <-> w4!
    let prev_a1 = dispatch(
        &db_a,
        &req(
            "POST",
            "/api/worker-merge/preview",
            &worksite_id,
            Some(json!({ "survivorId": w1, "absorbedId": w2 })),
        ),
        &ids_a,
    );
    assert_eq!(prev_a1.status, 200);
    let commit_a1 = dispatch(
        &db_a,
        &req(
            "POST",
            "/api/worker-merge",
            &worksite_id,
            Some(json!({
                "survivorId": w1,
                "absorbedId": w2,
                "readSet": prev_a1.body["readSet"],
                "decisions": {
                    "scalars": { "name": "survivor" },
                    "attributes": { "dept": "survivor" }
                }
            })),
        ),
        &ids_a,
    );
    assert_eq!(commit_a1.status, 200, "{:?}", commit_a1.body);

    let prev_a2 = dispatch(
        &db_a,
        &req(
            "POST",
            "/api/worker-merge/preview",
            &worksite_id,
            Some(json!({ "survivorId": w3, "absorbedId": w4 })),
        ),
        &ids_a,
    );
    assert_eq!(prev_a2.status, 200);
    let commit_a2 = dispatch(
        &db_a,
        &req(
            "POST",
            "/api/worker-merge",
            &worksite_id,
            Some(json!({
                "survivorId": w3,
                "absorbedId": w4,
                "readSet": prev_a2.body["readSet"],
                "decisions": {
                    "scalars": { "name": "survivor" },
                    "attributes": { "dept": "survivor" }
                }
            })),
        ),
        &ids_a,
    );
    assert_eq!(commit_a2.status, 200, "{:?}", commit_a2.body);

    // 3. Peer A removes `extra` attribute AND flips `shifts` from Multi-Select (`tag`) to
    //    Single-Select (`category`) via resolved save!
    let next_attrs_payload = json!([
        {
            "id": "dept",
            "name": "Department",
            "kind": "category",
            "options": [
                { "id": "d-foh", "value": "Front of House" },
                { "id": "d-server", "value": "Server", "parentId": "d-foh" },
                { "id": "d-boh", "value": "Back of House" }
            ]
        },
        {
            "id": "shifts",
            "name": "Shifts",
            "kind": "category",
            "options": [
                { "id": "s-am", "value": "Morning" },
                { "id": "s-pm", "value": "Evening" }
            ]
        }
    ]);
    let current_a_ds = dispatch(
        &db_a,
        &req("GET", "/api/dataset", &worksite_id, None),
        &ids_a,
    );
    let preview_cfg = dispatch(
        &db_a,
        &req(
            "POST",
            "/api/configuration/preview",
            &worksite_id,
            Some(json!({
                "attributes": next_attrs_payload,
                "agitations": current_a_ds.body["agitations"],
                "languages": current_a_ds.body["languages"]
            })),
        ),
        &ids_a,
    );
    assert_eq!(preview_cfg.status, 200, "{:?}", preview_cfg.body);
    let mut cardinality_resolutions = Vec::new();
    if let Some(cards) = preview_cfg.body["cardinality"].as_array() {
        for c in cards {
            let mut holder_choices = Vec::new();
            for h in c["holders"].as_array().unwrap() {
                holder_choices.push(json!({
                    "workerId": h["workerId"],
                    "surface": h["surface"],
                    "retained": h["heldAnswerIds"][0]
                }));
            }
            cardinality_resolutions.push(json!({
                "attributeId": c["attributeId"],
                "holders": holder_choices
            }));
        }
    }
    let save_cfg = dispatch(
        &db_a,
        &req(
            "PUT",
            "/api/attributes",
            &worksite_id,
            Some(json!({
                "attributes": next_attrs_payload,
                "base": preview_cfg.body["base"],
                "resolutions": {
                    "removedAnswers": [],
                    "removedAttributes": [{ "attributeId": "extra" }],
                    "cardinality": cardinality_resolutions,
                    "attributeMoves": [],
                    "modeChanges": []
                }
            })),
        ),
        &ids_a,
    );
    assert_eq!(save_cfg.status, 200, "{:?}", save_cfg.body);

    // === EXCHANGE ENCRYPTED DELTAS BETWEEN PEER A AND PEER B ===
    let a_envelopes = drain_outbox(&db_a, &worksite_id);
    let b_envelopes = drain_outbox(&db_b, &worksite_id);
    assert!(!a_envelopes.is_empty());
    assert!(!b_envelopes.is_empty());

    for env in &a_envelopes {
        apply_remote_data_envelope_on_db(&db_b, &worksite_id, env).unwrap();
    }
    for env in &b_envelopes {
        apply_remote_data_envelope_on_db(&db_a, &worksite_id, env).unwrap();
    }

    // Replaying an already-seen envelope must be an idempotent Duplicate no-op.
    assert_eq!(
        apply_remote_data_envelope_on_db(&db_b, &worksite_id, &a_envelopes[0]).unwrap(),
        ApplyDataOutcome::Duplicate
    );

    // === VERIFY ZERO HTTP 500s ON GET /api/dataset ON BOTH PEERS ===
    let dataset_a = dispatch(
        &db_a,
        &req("GET", "/api/dataset", &worksite_id, None),
        &ids_a,
    );
    let dataset_b = dispatch(
        &db_b,
        &req("GET", "/api/dataset", &worksite_id, None),
        &ids_b,
    );
    assert_eq!(
        dataset_a.status, 200,
        "Peer A dataset 500: {:?}",
        dataset_a.body
    );
    assert_eq!(
        dataset_b.status, 200,
        "Peer B dataset 500: {:?}",
        dataset_b.body
    );

    // Both peers converge on the same Worksite metadata, attributes, agitations, languages, and workers!
    assert_eq!(dataset_a.body["worksite"]["name"], "Warehouse Local 42");
    assert_eq!(dataset_b.body["worksite"]["name"], "Warehouse Local 42");
    assert_eq!(dataset_a.body["worksite"]["committeeGoal"], 15);
    assert_eq!(dataset_b.body["worksite"]["committeeGoal"], 15);

    // Colliding agitations & languages preserved their distinct stable IDs and disambiguated labels!
    let ags_b = dataset_b.body["agitations"].as_array().unwrap();
    assert!(ags_b.iter().any(|a| a["id"] == ag_a));
    assert!(ags_b.iter().any(|a| a["id"] == ag_b));
    let ag_texts: Vec<&str> = ags_b.iter().map(|a| a["text"].as_str().unwrap()).collect();
    assert!(
        ag_texts.iter().any(|t| t.contains("(2)")),
        "expected disambiguated colliding agitation label: {ag_texts:?}"
    );
    let langs_b = dataset_b.body["languages"].as_array().unwrap();
    assert!(langs_b.iter().any(|l| l["id"] == lang_a));
    assert!(langs_b.iter().any(|l| l["id"] == lang_b));

    // Concurrent merge cycle (w3 <-> w4) resolved deterministically: lexicographically smaller survives!
    let cycle_survivor = if w3 < w4 { &w3 } else { &w4 };
    let workers_a = dataset_a.body["workers"].as_array().unwrap();
    let workers_b = dataset_b.body["workers"].as_array().unwrap();
    assert_eq!(workers_a.len(), workers_b.len());
    assert!(workers_a.iter().any(|w| w["id"] == w1.as_str()));
    assert!(workers_b.iter().any(|w| w["id"] == w1.as_str()));
    assert!(
        workers_b.iter().any(|w| w["id"] == cycle_survivor.as_str()),
        "cycle survivor must not vanish"
    );

    // Local worker_drafts on Peer B survived and reconciled cleanly against deleted `extra`,
    // Single-Select flip of `shifts`, and merged-away `w2`!
    let surviving_draft = get_worker_draft(db_b.conn(), &worksite_id, &w1)
        .unwrap()
        .expect("worker_draft for surviving worker w1 must never be cascaded on remote update");
    assert_eq!(
        surviving_draft.update.name,
        "Worker One (Local Unsaved Draft)"
    );
    assert_eq!(surviving_draft.pending_note.text, "unsaved breakroom note");
    assert!(
        surviving_draft.update.attributes.get("extra").is_none(),
        "deleted attribute must be pruned from draft"
    );
    assert!(
        surviving_draft.update.attributes["shifts"].is_string(),
        "shifts flipped to Single-Select category must reshape draft value to string: {:?}",
        surviving_draft.update.attributes
    );
    assert!(
        !surviving_draft.update.relationships.contains(&w1),
        "draft must not self-reference after w2 merged into w1"
    );

    // Saving the reconciled local draft via PUT /api/workers/{w1} succeeds cleanly with HTTP 200!
    let save_draft_resp = dispatch(
        &db_b,
        &req(
            "PUT",
            &format!("/api/workers/{w1}"),
            &worksite_id,
            Some(serde_json::to_value(&surviving_draft.update).unwrap()),
        ),
        &ids_b,
    );
    assert_eq!(
        save_draft_resp.status, 200,
        "saving reconciled draft must succeed: {:?}",
        save_draft_resp.body
    );

    // Verify reversible `worker_merge::undo_merge` resurrects an absorbed worker across peers!
    let undo_a = dispatch(
        &db_a,
        &req(
            "POST",
            "/api/worker-merge/undo",
            &worksite_id,
            Some(json!({ "token": commit_a2.body["undoToken"] })),
        ),
        &ids_a,
    );
    // Note: commit_a2's undo token was invalidated on Peer A when apply_remote_data_envelope_on_db ran
    // (preserving session safety). Demonstrate a fresh merge + undo sync cleanly:
    assert_eq!(undo_a.status, 409);

    let extra_w = dispatch(
        &db_a,
        &req(
            "POST",
            "/api/workers",
            &worksite_id,
            Some(json!({ "name": "Temp Merge Target" })),
        ),
        &ids_a,
    )
    .body["worker"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let prev_undo = dispatch(
        &db_a,
        &req(
            "POST",
            "/api/worker-merge/preview",
            &worksite_id,
            Some(json!({ "survivorId": w1, "absorbedId": extra_w })),
        ),
        &ids_a,
    );
    let mut undo_scalars = serde_json::Map::new();
    if let Some(arr) = prev_undo.body["scalarConflicts"].as_array() {
        for c in arr {
            if let Some(f) = c["field"].as_str() {
                undo_scalars.insert(f.to_owned(), json!("survivor"));
            }
        }
    }
    let mut undo_attrs = serde_json::Map::new();
    if let Some(arr) = prev_undo.body["attributeConflicts"].as_array() {
        for c in arr {
            if let Some(a) = c["attributeId"].as_str() {
                undo_attrs.insert(a.to_owned(), json!("survivor"));
            }
        }
    }
    let merged_for_undo = dispatch(
        &db_a,
        &req(
            "POST",
            "/api/worker-merge",
            &worksite_id,
            Some(json!({
                "survivorId": w1,
                "absorbedId": extra_w,
                "readSet": prev_undo.body["readSet"],
                "decisions": { "scalars": undo_scalars, "attributes": undo_attrs }
            })),
        ),
        &ids_a,
    );
    assert_eq!(merged_for_undo.status, 200, "{:?}", merged_for_undo.body);
    let undo_ok = dispatch(
        &db_a,
        &req(
            "POST",
            "/api/worker-merge/undo",
            &worksite_id,
            Some(json!({ "token": merged_for_undo.body["undoToken"] })),
        ),
        &ids_a,
    );
    assert_eq!(undo_ok.status, 200, "{:?}", undo_ok.body);

    for env in drain_outbox(&db_a, &worksite_id) {
        apply_remote_data_envelope_on_db(&db_b, &worksite_id, &env).unwrap();
    }
    let dataset_b_after_undo = dispatch(
        &db_b,
        &req("GET", "/api/dataset", &worksite_id, None),
        &ids_b,
    );
    assert_eq!(dataset_b_after_undo.status, 200);
    assert!(
        dataset_b_after_undo.body["workers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["id"] == extra_w.as_str()),
        "undo_merge must resurrect absorbed worker on remote peer"
    );
}

#[test]
fn crypto_zip_bomb_box_stripping_concurrent_rotations_and_join_auth() {
    let dev_a = DeviceIdentity::generate("dev-alpha".to_owned()).unwrap();
    let dev_b = DeviceIdentity::generate("dev-beta".to_owned()).unwrap();
    let dev_c = DeviceIdentity::generate("dev-charlie".to_owned()).unwrap();
    let dev_d = DeviceIdentity::generate("dev-delta".to_owned()).unwrap();

    let epoch_key_1 = EpochKey::generate().unwrap();
    let epoch_id_1 = *blake3::hash(b"epoch-1").as_bytes();
    let mut reg_1 =
        wobble_core::sync::crypto::MemberRegistry::with_peer(dev_a.peer_record(None, None, None));
    reg_1.add_peer(dev_b.peer_record(None, None, None)).unwrap();
    reg_1.add_peer(dev_c.peer_record(None, None, None)).unwrap();
    reg_1.add_peer(dev_d.peer_record(None, None, None)).unwrap();

    // 1. Streaming zstd zip-bomb rejection (5 MiB of zeros compresses to < 1 KiB, exceeds 2 MiB Delta cap).
    let bomb_payload = vec![0u8; 5 * 1024 * 1024];
    let (_, serialized_bomb, _) = DataEnvelope::seal(
        DataEnvelopeKind::Delta,
        1,
        epoch_id_1,
        &epoch_key_1,
        &dev_a,
        "ws-1",
        Vec::new(),
        bomb_payload,
    )
    .unwrap();
    assert!(
        serialized_bomb.len() < 32 * 1024,
        "zip bomb should compress dramatically"
    );
    let bomb_err = DataEnvelope::open(
        &serialized_bomb,
        "ws-1",
        1,
        &epoch_id_1,
        &epoch_key_1,
        &reg_1,
    )
    .unwrap_err();
    assert_eq!(bomb_err.code(), Some("sync_zip_bomb"));

    // 2. Selective sealed-box stripping rejection on KeyRotationEnvelope.
    let epoch_key_2a = EpochKey::generate().unwrap();
    let mut reg_2a = reg_1.clone();
    reg_2a.revoke_peer(&dev_d.device_id);
    let (mut rot_2a, rot_2a_bytes, _) = KeyRotationEnvelope::seal(
        "ws-1",
        1,
        vec![epoch_id_1],
        2,
        &dev_a,
        &epoch_key_2a,
        &reg_2a,
        std::slice::from_ref(&dev_d.device_id),
        Vec::new(),
        Some("ns-2a".to_owned()),
    )
    .unwrap();
    // Tamper: strip dev_c's sealed box without re-signing.
    rot_2a
        .payload
        .sealed_boxes
        .retain(|b| b.recipient_device_id != dev_c.device_id);
    let tampered_bytes = postcard::to_allocvec(&rot_2a).unwrap();
    let strip_err =
        KeyRotationEnvelope::verify_and_open(&tampered_bytes, "ws-1", &reg_1, &dev_a).unwrap_err();
    assert_eq!(strip_err.code(), Some("sync_invalid_signature"));

    // 3. Benign concurrent rotation merge (`n + 2` ordered by non-grindable `signer_device_id`).
    let ids = CounterId::new();
    let db = open_seeded(":memory:", &ids).unwrap();
    let ws = first_worksite_id(&db);
    save_device_identity(db.conn(), &dev_a).unwrap();
    enable_worksite_sync(
        db.conn(),
        &ws,
        SyncMode::AlwaysAvailableDropbox,
        Some("ns-1".to_owned()),
    )
    .unwrap();
    let (_, ws_epoch_id_1, _, _) = load_current_epoch_material(db.conn(), &ws).unwrap();
    update_member_registry(db.conn(), &ws, &reg_1).unwrap();

    // Branch A (dev-alpha) revokes dev-delta; Branch B (dev-beta) concurrently revokes dev-charlie.
    let key_a2 = EpochKey::generate().unwrap();
    let mut reg_a2 = reg_1.clone();
    reg_a2.revoke_peer(&dev_d.device_id);
    let (_, bytes_a2, id_a2) = KeyRotationEnvelope::seal(
        &ws,
        1,
        vec![ws_epoch_id_1],
        2,
        &dev_a,
        &key_a2,
        &reg_a2,
        std::slice::from_ref(&dev_d.device_id),
        Vec::new(),
        Some("ns-2a".to_owned()),
    )
    .unwrap();

    let key_b2 = EpochKey::generate().unwrap();
    let mut reg_b2 = reg_1.clone();
    reg_b2.revoke_peer(&dev_c.device_id);
    let (_, bytes_b2, id_b2) = KeyRotationEnvelope::seal(
        &ws,
        1,
        vec![ws_epoch_id_1],
        2,
        &dev_b,
        &key_b2,
        &reg_b2,
        std::slice::from_ref(&dev_c.device_id),
        Vec::new(),
        Some("ns-2b".to_owned()),
    )
    .unwrap();

    assert_eq!(
        apply_remote_key_rotation(db.conn(), &ws, &bytes_a2).unwrap(),
        ApplyRotationOutcome::Advanced {
            new_epoch: 2,
            epoch_id: id_a2,
        }
    );
    let merged_outcome = apply_remote_key_rotation(db.conn(), &ws, &bytes_b2).unwrap();
    match merged_outcome {
        ApplyRotationOutcome::MergedConcurrent {
            new_epoch,
            ordered_signers,
            ..
        } => {
            assert_eq!(
                new_epoch, 3,
                "benign concurrent rotations must merge into n + 2"
            );
            assert_eq!(
                ordered_signers,
                ("dev-alpha".to_owned(), "dev-beta".to_owned())
            );
        }
        other => panic!("expected MergedConcurrent, got {other:?}"),
    }
    let (final_epoch, _, _, final_reg) = load_current_epoch_material(db.conn(), &ws).unwrap();
    assert_eq!(final_epoch, 3);
    assert!(final_reg.revoked_device_ids.contains(&dev_c.device_id));
    assert!(final_reg.revoked_device_ids.contains(&dev_d.device_id));
    assert!(final_reg.active_peer(&dev_a.device_id).is_some());
    assert!(final_reg.active_peer(&dev_b.device_id).is_some());
    assert_ne!(id_a2, id_b2);
    assert!(!rot_2a_bytes.is_empty());

    // 4. Mutual / cross-branch revocation halts auto-merge into `peer_conflict_halted`.
    let db_conflict = open_seeded(":memory:", &ids).unwrap();
    let ws_c = first_worksite_id(&db_conflict);
    save_device_identity(db_conflict.conn(), &dev_c).unwrap();
    enable_worksite_sync(
        db_conflict.conn(),
        &ws_c,
        SyncMode::AlwaysAvailableDropbox,
        Some("ns-c1".to_owned()),
    )
    .unwrap();
    let (_, c_epoch_id_1, _, _) = load_current_epoch_material(db_conflict.conn(), &ws_c).unwrap();
    update_member_registry(db_conflict.conn(), &ws_c, &reg_1).unwrap();

    // Branch 1: dev-alpha revokes dev-beta.
    let key_m1 = EpochKey::generate().unwrap();
    let mut reg_m1 = reg_1.clone();
    reg_m1.revoke_peer(&dev_b.device_id);
    let (_, bytes_m1, _) = KeyRotationEnvelope::seal(
        &ws_c,
        1,
        vec![c_epoch_id_1],
        2,
        &dev_a,
        &key_m1,
        &reg_m1,
        std::slice::from_ref(&dev_b.device_id),
        Vec::new(),
        None,
    )
    .unwrap();
    // Branch 2: dev-beta concurrently revokes dev-alpha!
    let key_m2 = EpochKey::generate().unwrap();
    let mut reg_m2 = reg_1.clone();
    reg_m2.revoke_peer(&dev_a.device_id);
    let (_, bytes_m2, _) = KeyRotationEnvelope::seal(
        &ws_c,
        1,
        vec![c_epoch_id_1],
        2,
        &dev_b,
        &key_m2,
        &reg_m2,
        std::slice::from_ref(&dev_a.device_id),
        Vec::new(),
        None,
    )
    .unwrap();

    apply_remote_key_rotation(db_conflict.conn(), &ws_c, &bytes_m1).unwrap();
    let conflict = apply_remote_key_rotation(db_conflict.conn(), &ws_c, &bytes_m2).unwrap();
    assert!(matches!(
        conflict,
        ApplyRotationOutcome::ConflictHalted {
            reason: "mutual_peer_revocation",
            ..
        }
    ));
    let (_, lc_state) = worksite_sync_status(db_conflict.conn(), &ws_c).unwrap();
    assert_eq!(lc_state, LifecycleState::PeerConflictHalted);

    // 5. MAC-bound JoinRequest & signed JoinApproval.
    let bootstrap = BootstrapSecret::generate().unwrap();
    let tag = epoch_key_1.worksite_tag();
    let mut join_req = JoinRequest::create(tag, &dev_d, &bootstrap).unwrap();
    assert!(join_req.verify(&tag, &bootstrap).is_ok());

    let approval = JoinApproval::approve(
        &join_req,
        "ws-1",
        1,
        epoch_id_1,
        &epoch_key_1,
        &bootstrap,
        &dev_a,
        b"encrypted-snap".to_vec(),
    )
    .unwrap();
    let unwrapped_key = approval
        .verify_and_unwrap(
            &dev_a.ed25519_public_key(),
            &tag,
            &join_req.joiner_nonce,
            &bootstrap,
            &dev_d,
        )
        .unwrap();
    assert_eq!(unwrapped_key.as_bytes(), epoch_key_1.as_bytes());

    // Tampering with JoinRequest's X25519 key breaks MAC verification.
    join_req.joiner_x25519_pk[0] ^= 0xFF;
    assert_eq!(
        join_req.verify(&tag, &bootstrap).unwrap_err().code(),
        Some("sync_invalid_join_mac")
    );

    // 6. `F_ack`-gated active-peer compaction refuses until all active peers acknowledge `F_ack`.
    let crdt_now = read_crdt(&db, &ws);
    let f_ack = crdt_now.oplog_frontiers();
    let vv_now = crdt_now.oplog_vv();
    record_peer_ack_vv(db.conn(), &ws, &dev_a.device_id, &vv_now).unwrap();
    assert!(
        !try_compact_local_history_at_f_ack(db.conn(), &ws, &f_ack).unwrap(),
        "must refuse compaction before dev-beta acknowledges F_ack"
    );
    record_peer_ack_vv(db.conn(), &ws, &dev_b.device_id, &vv_now).unwrap();
    assert!(
        try_compact_local_history_at_f_ack(db.conn(), &ws, &f_ack).unwrap(),
        "must compact once every active peer acknowledges F_ack"
    );
}

#[test]
fn export_backup_scrubs_freelist_while_rotation_preserves_and_restore_disconnects() {
    let dir = TempDir::new("lifecycle");
    let live_path = dir.0.join("workers.sqlite");
    let pass_old_str = "passphrase-alpha-sync-test";
    let pass_new_str = "passphrase-beta-sync-test";
    let pass_old = Secret::from_passphrase(pass_old_str).unwrap();

    // Create a fresh encrypted live database through OpenDatabase (real production path).
    let open_db =
        OpenDatabase::create(&live_path, Secret::from_passphrase(pass_old_str).unwrap()).unwrap();
    let ids = CounterId::new();
    let ws = dispatch(
        open_db.db().unwrap(),
        &Request {
            method: "POST".to_owned(),
            path: "/api/worksite".to_owned(),
            query: String::new(),
            headers: Vec::new(),
            body: None,
        },
        &ids,
    )
    .body["worksite"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Enable DirectArti sync and inject distinctive canary byte sequences into every
    // device-private sync table/column so we can byte-scan raw SQLite pages after export.
    let ed_canary = *b"ED25519_SECRET_CANARY_DO_NOT_LEK";
    let x_canary = *b"X25519__SECRET_CANARY_DO_NOT_LEK";
    let dropbox_refresh_canary = "DROPBOX_REFRESH_TOKEN_CANARY_9876543210";
    let arti_onion_canary = b"ARTI_ONION_SECRET_CANARY_KEY_001";
    let arti_ca_canary = b"ARTI_CA____SECRET_CANARY_KEY_002";
    let outbox_canary = b"SYNC_OUTBOX_ENVELOPE_CANARY_BYTES_XYZ";

    let identity = DeviceIdentity::from_raw("dev-canary-01".to_owned(), ed_canary, x_canary);
    save_device_identity(open_db.db().unwrap().conn(), &identity).unwrap();
    enable_worksite_sync(
        open_db.db().unwrap().conn(),
        &ws,
        SyncMode::DirectArti,
        None,
    )
    .unwrap();

    open_db
        .db()
        .unwrap()
        .conn()
        .execute(
            "INSERT INTO sync_dropbox_account (id, account_id, refresh_token) \
             VALUES (1, 'dbid:CANARY_ACCOUNT', ?1)",
            params![dropbox_refresh_canary],
        )
        .unwrap();
    open_db
        .db()
        .unwrap()
        .conn()
        .execute(
            "UPDATE sync_worksite_state \
             SET arti_onion_secret_key = ?1, arti_client_auth_secret_key = ?2 \
             WHERE worksite_id = ?3",
            params![arti_onion_canary.as_slice(), arti_ca_canary.as_slice(), ws],
        )
        .unwrap();
    open_db
        .db()
        .unwrap()
        .conn()
        .execute(
            "INSERT INTO sync_outbox (envelope_id, worksite_id, envelope_bytes, pending_transports) \
             VALUES (X'DEADBEEF', ?1, ?2, '[\"arti\"]')",
            params![ws, outbox_canary.as_slice()],
        )
        .unwrap();

    // 1. Export backup through the real encrypted App POST /api/backup route.
    drop(open_db);
    let backup_path = dir.0.join("exported-backup.sqlite");
    {
        let app = wobble_core::handle::App::locked(live_path.to_str().unwrap());
        let unlock = app.handle(
            &Request {
                method: "POST".to_owned(),
                path: "/api/boot-unlock".to_owned(),
                query: String::new(),
                headers: vec![("content-type".to_owned(), "application/json".to_owned())],
                body: Some(json!({ "passphrase": pass_old_str }).to_string()),
            },
            &ids,
        );
        assert_eq!(unlock.status, 200, "{:?}", unlock.body);

        let backup_resp = app.handle(
            &Request {
                method: "POST".to_owned(),
                path: "/api/backup".to_owned(),
                query: String::new(),
                headers: vec![("content-type".to_owned(), "application/json".to_owned())],
                body: Some(json!({ "path": backup_path.to_str().unwrap() }).to_string()),
            },
            &ids,
        );
        assert_eq!(backup_resp.status, 200, "{:?}", backup_resp.body);
    }

    // Decrypt the exported backup to plaintext via `copy_db_keyed` and raw byte-scan EVERY
    // single byte (including freelist / unallocated pages) to prove zero secret remnants!
    let decrypted_export_path = dir.0.join("decrypted-export.sqlite");
    copy_db_keyed(&backup_path, Some(&pass_old), &decrypted_export_path, None).unwrap();
    let raw_export_bytes = std::fs::read(&decrypted_export_path).unwrap();
    for (label, needle) in [
        ("ed25519_secret_key", ed_canary.as_slice()),
        ("x25519_secret_key", x_canary.as_slice()),
        ("dropbox_refresh_token", dropbox_refresh_canary.as_bytes()),
        ("arti_onion_secret_key", arti_onion_canary.as_slice()),
        ("arti_client_auth_secret_key", arti_ca_canary.as_slice()),
        ("sync_outbox", outbox_canary.as_slice()),
    ] {
        assert!(
            !contains_subslice(&raw_export_bytes, needle),
            "FREELIST LEAK: {label} canary found in exported backup bytes!"
        );
    }

    // 2. Passphrase rotation (`OpenDatabase::rotate`) MUST preserve all sync tables in
    //    both the rotated live DB AND the `.pre-rotation-*.sqlite` recovery copy!
    let mut open_db =
        OpenDatabase::open(&live_path, Secret::from_passphrase(pass_old_str).unwrap()).unwrap();
    let pre_rotation_path = open_db
        .rotate(&pass_old, Secret::from_passphrase(pass_new_str).unwrap())
        .unwrap();
    assert!(
        load_or_create_device_identity(open_db.db().unwrap().conn())
            .unwrap()
            .device_id
            == "dev-canary-01"
    );
    let pre_rot_conn = wobble_core::key::open_keyed(&pre_rotation_path, Some(&pass_old)).unwrap();
    let preserved_dev_id: String = pre_rot_conn
        .query_row(
            "SELECT device_id FROM sync_device_identity WHERE id = 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(preserved_dev_id, "dev-canary-01");
    let preserved_refresh: String = pre_rot_conn
        .query_row(
            "SELECT refresh_token FROM sync_dropbox_account WHERE id = 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(preserved_refresh, dropbox_refresh_canary);
    drop(pre_rot_conn);

    // 3. Restore from the `.pre-rotation-*.sqlite` (which STILL contains live sync secrets!)
    //    via `OpenDatabase::restore`: `replacement::prepare()` MUST sanitize all device-private
    //    sync keys BEFORE `dst_hash` and transition the synced Worksite into
    //    `lifecycle_state = 'disconnected_after_restore'`!
    open_db
        .restore(&pre_rotation_path, Some(&pass_old), false)
        .unwrap();
    let (restored_mode, restored_lifecycle) =
        worksite_sync_status(open_db.db().unwrap().conn(), &ws).unwrap();
    assert_eq!(restored_mode, SyncMode::DirectArti);
    assert_eq!(restored_lifecycle, LifecycleState::DisconnectedAfterRestore);
    let dev_count: i64 = open_db
        .db()
        .unwrap()
        .conn()
        .query_row("SELECT COUNT(*) FROM sync_device_identity", [], |r| {
            r.get(0)
        })
        .unwrap();
    let dropbox_count: i64 = open_db
        .db()
        .unwrap()
        .conn()
        .query_row("SELECT COUNT(*) FROM sync_dropbox_account", [], |r| {
            r.get(0)
        })
        .unwrap();
    let outbox_count: i64 = open_db
        .db()
        .unwrap()
        .conn()
        .query_row("SELECT COUNT(*) FROM sync_outbox", [], |r| r.get(0))
        .unwrap();
    assert_eq!(dev_count, 0);
    assert_eq!(dropbox_count, 0);
    assert_eq!(outbox_count, 0);
}

#[test]
fn benchmark_2000_workers_projection_and_snapshot() {
    let ids = CounterId::new();
    let db_a = open_seeded(":memory:", &ids).unwrap();
    let ws = first_worksite_id(&db_a);

    // Configure 3 realistic Attributes, 2 Agitations, 2 Languages.
    assert_eq!(
        dispatch(
            &db_a,
            &req(
                "PUT",
                "/api/attributes",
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
        &db_a,
        &req(
            "POST",
            "/api/agitations",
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
        &db_a,
        &req(
            "POST",
            "/api/agitations",
            &ws,
            Some(json!({ "text": "Safety" })),
        ),
        &ids,
    )
    .body["agitation"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let lang1 = dispatch(
        &db_a,
        &req(
            "POST",
            "/api/languages",
            &ws,
            Some(json!({ "name": "English" })),
        ),
        &ids,
    )
    .body["language"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let lang2 = dispatch(
        &db_a,
        &req(
            "POST",
            "/api/languages",
            &ws,
            Some(json!({ "name": "Spanish" })),
        ),
        &ids,
    )
    .body["language"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Seed 2,000 realistic workers in one transaction.
    {
        let tx = Transaction::new_unchecked(db_a.conn(), TransactionBehavior::Immediate).unwrap();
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

        for i in 0..2000usize {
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

    // Enable sync on Peer A and bootstrap Peer B on the 2,000-worker fixture.
    let dev_a = DeviceIdentity::generate("dev-bench-a".to_owned()).unwrap();
    save_device_identity(db_a.conn(), &dev_a).unwrap();
    enable_worksite_sync(
        db_a.conn(),
        &ws,
        SyncMode::AlwaysAvailableDropbox,
        Some("ns-bench".to_owned()),
    )
    .unwrap();
    let (epoch, epoch_id, epoch_key, mut reg) =
        load_current_epoch_material(db_a.conn(), &ws).unwrap();

    let db_b = open_seeded(":memory:", &ids).unwrap();
    let dev_b = DeviceIdentity::generate("dev-bench-b".to_owned()).unwrap();
    save_device_identity(db_b.conn(), &dev_b).unwrap();
    reg.add_peer(dev_b.peer_record(None, None, None)).unwrap();
    update_member_registry(db_a.conn(), &ws, &reg).unwrap();

    // (c) Measure compressed shallow bootstrap snapshot size.
    let (shallow_raw, shallow_zstd) = export_joiner_bootstrap_snapshot(db_a.conn(), &ws).unwrap();

    // Bootstrap Peer B from the shallow snapshot!
    bootstrap_joined_worksite(
        db_b.conn(),
        &ws,
        SyncMode::AlwaysAvailableDropbox,
        epoch,
        epoch_id,
        &epoch_key,
        &reg,
        &shallow_raw,
        Some("ns-bench".to_owned()),
    )
    .unwrap();
    let _ = drain_outbox(&db_a, &ws);

    // (a) Measure incremental single-worker delta projection latency on 2,000-worker DB.
    let patch_resp = dispatch(
        &db_a,
        &req(
            "PATCH",
            "/api/workers/w-0500",
            &ws,
            Some(json!({ "field": "assessment", "value": "Leader" })),
        ),
        &ids,
    );
    assert_eq!(patch_resp.status, 200);
    let delta_envelopes = drain_outbox(&db_a, &ws);
    assert_eq!(delta_envelopes.len(), 1);

    let t_inc_start = Instant::now();
    let inc_outcome = apply_remote_data_envelope_on_db(&db_b, &ws, &delta_envelopes[0]).unwrap();
    let inc_elapsed = t_inc_start.elapsed();
    assert!(
        matches!(
            inc_outcome,
            ApplyDataOutcome::AppliedIncremental {
                workers_updated: 1,
                ..
            }
        ),
        "expected incremental projection path, got {inc_outcome:?}"
    );

    // Also measure pure incremental SQLite projection latency (with in-memory CRDT doc).
    let crdt_b = read_crdt(&db_b, &ws);
    let raw_w500 = crdt_b.extract_raw_worker("w-0500").unwrap();
    let t_proj_only = Instant::now();
    {
        let tx = Transaction::new_unchecked(db_b.conn(), TransactionBehavior::Immediate).unwrap();
        wobble_core::sync::canonicalize::project_single_worker_incremental(&tx, &ws, &raw_w500)
            .unwrap();
        tx.commit().unwrap();
    }
    let proj_only_elapsed = t_proj_only.elapsed();

    // (b) Measure full canonicalization + SQLite commit latency across all 2,000 workers.
    let t_full_start = Instant::now();
    let raw = crdt_b.extract_raw_state().unwrap();
    let canonical = canonicalize(&raw);
    let tx = Transaction::new_unchecked(db_b.conn(), TransactionBehavior::Immediate).unwrap();
    project_to_sqlite(&tx, &ws, &canonical).unwrap();
    tx.commit().unwrap();
    let full_elapsed = t_full_start.elapsed();

    assert_eq!(canonical.workers.len(), 2000);
    let dataset_b = dispatch(&db_b, &req("GET", "/api/dataset", &ws, None), &ids);
    assert_eq!(dataset_b.status, 200);
    assert_eq!(dataset_b.body["workers"].as_array().unwrap().len(), 2000);

    println!(
        "BENCHMARK_2000_WORKERS: incremental_envelope_end_to_end_ms={:.2} | incremental_sqlite_projection_only_ms={:.2} | full_canonicalize_and_commit_ms={:.2} | shallow_snapshot_raw_bytes={} | shallow_snapshot_zstd_bytes={}",
        inc_elapsed.as_secs_f64() * 1000.0,
        proj_only_elapsed.as_secs_f64() * 1000.0,
        full_elapsed.as_secs_f64() * 1000.0,
        shallow_raw.len(),
        shallow_zstd.len(),
    );
}
