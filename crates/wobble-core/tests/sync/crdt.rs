//! Spike 1.5 regressions for CRDT semantics and projection: Worksite isolation (B6),
//! out-of-order delivery (B7), per-field mutations (C1), the fast path (C2), name parking (C3),
//! answer order and hierarchy (C6), delta sizes (C7), acks (H6) and Loro peer ids (H10).

use rusqlite::{params, Transaction, TransactionBehavior};
use serde_json::{json, Value};

use wobble_core::db::{open_seeded, Db};
use wobble_core::handle::Request;
use wobble_core::id::{CounterId, RandomId};
use wobble_core::router::dispatch;
use wobble_core::sync::canonicalize::{canonicalize, project_to_sqlite};
use wobble_core::sync::capture::{
    apply_peer_ack, apply_remote_data_envelope_on_db, apply_remote_key_rotation,
    bootstrap_joined_worksite, capture_worksite_mutation, enable_worksite_sync,
    load_current_epoch_material, save_device_identity, seal_peer_ack,
    try_compact_local_history_at_f_ack, update_member_registry, ApplyDataOutcome,
};
use wobble_core::sync::crdt::WorksiteCrdt;
use wobble_core::sync::crypto::{
    DataEnvelope, DataEnvelopeKind, DeviceIdentity, EpochKey, KeyRotationEnvelope,
};
use wobble_core::sync::SyncMode;

fn request(method: &str, path: &str, worksite_id: &str, body: Option<Value>) -> Request {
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

/// One installation holding the shared Worksite.
struct Peer {
    db: Db,
    ws: String,
    identity: DeviceIdentity,
}

impl Peer {
    fn call(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        let response = dispatch(&self.db, &request(method, path, &self.ws, body), &RandomId);
        assert!(
            response.status < 300,
            "{method} {path}: {} {}",
            response.status,
            response.body
        );
        response.body
    }

    fn add_worker(&self, name: &str) -> String {
        self.call("POST", "/api/workers", Some(json!({ "name": name })))["worker"]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn patch(&self, worker: &str, field: &str, value: Value) {
        self.call(
            "PATCH",
            &format!("/api/workers/{worker}"),
            Some(json!({ "field": field, "value": value })),
        );
    }

    fn text(&self, sql: &str, id: &str) -> Option<String> {
        self.db
            .conn()
            .query_row(sql, params![id], |r| r.get(0))
            .ok()
    }

    fn worker(&self, id: &str, column: &str) -> Option<String> {
        self.text(&format!("SELECT {column} FROM workers WHERE id = ?1"), id)
    }

    fn drain(&self) -> Vec<Vec<u8>> {
        let conn = self.db.conn();
        let out = conn
            .prepare("SELECT envelope_bytes FROM sync_outbox ORDER BY rowid")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        conn.execute("DELETE FROM sync_outbox", []).unwrap();
        out
    }

    fn receive(&self, bytes: &[u8]) -> wobble_core::Result<ApplyDataOutcome> {
        apply_remote_data_envelope_on_db(&self.db, &self.ws, bytes)
    }

    fn receive_all(&self, envelopes: &[Vec<u8>]) {
        for bytes in envelopes {
            self.receive(bytes).unwrap();
        }
    }

    fn crdt(&self) -> WorksiteCrdt {
        let blob: Vec<u8> = self
            .db
            .conn()
            .query_row(
                "SELECT crdt_doc_blob FROM sync_worksite_state WHERE worksite_id = ?1",
                params![self.ws],
                |r| r.get(0),
            )
            .unwrap();
        WorksiteCrdt::from_bytes(&blob).unwrap()
    }

    fn capture(&self, mutate: impl FnOnce(&WorksiteCrdt) -> wobble_core::Result<()>) {
        let tx =
            Transaction::new_unchecked(self.db.conn(), TransactionBehavior::Immediate).unwrap();
        capture_worksite_mutation(&tx, &self.ws, mutate).unwrap();
        tx.commit().unwrap();
    }
}

fn exchange(a: &Peer, b: &Peer) {
    let (from_a, from_b) = (a.drain(), b.drain());
    b.receive_all(&from_a);
    a.receive_all(&from_b);
}

fn first_worksite(db: &Db) -> String {
    db.conn()
        .query_row("SELECT id FROM worksites LIMIT 1", [], |r| r.get(0))
        .unwrap()
}

/// Peer A sets the Worksite up with `prepare`, then Peer B joins it.
fn pair_after(prepare: impl FnOnce(&Peer)) -> (Peer, Peer) {
    let db = open_seeded(":memory:", &CounterId::new()).unwrap();
    let ws = first_worksite(&db);
    let identity = DeviceIdentity::generate("dev-a".to_owned()).unwrap();
    save_device_identity(db.conn(), &identity).unwrap();
    let a = Peer { db, ws, identity };
    prepare(&a);
    enable_worksite_sync(a.db.conn(), &a.ws, SyncMode::AlwaysAvailableDropbox, None).unwrap();

    let db = open_seeded(":memory:", &RandomId).unwrap();
    let identity = DeviceIdentity::generate("dev-b".to_owned()).unwrap();
    save_device_identity(db.conn(), &identity).unwrap();
    let b = Peer {
        db,
        ws: a.ws.clone(),
        identity,
    };
    let (epoch, epoch_id, key, mut registry) =
        load_current_epoch_material(a.db.conn(), &a.ws).unwrap();
    registry
        .add_peer(b.identity.peer_record(None, None, None))
        .unwrap();
    update_member_registry(a.db.conn(), &a.ws, &registry).unwrap();
    let snapshot =
        a.db.conn()
            .query_row("SELECT crdt_doc_blob FROM sync_worksite_state", [], |r| {
                r.get::<_, Vec<u8>>(0)
            })
            .unwrap();
    bootstrap_joined_worksite(
        b.db.conn(),
        &b.ws,
        SyncMode::AlwaysAvailableDropbox,
        epoch,
        epoch_id,
        &key,
        &registry,
        &snapshot,
        None,
        None,
    )
    .unwrap();
    a.drain();
    b.drain();
    (a, b)
}

fn pair() -> (Peer, Peer) {
    pair_after(|_| {})
}

fn rename_state(ws_name: &str, workers: &[(&str, &str)]) -> WorksiteCrdt {
    let crdt = WorksiteCrdt::new().unwrap();
    crdt.set_worksite_meta(ws_name, 3).unwrap();
    for (id, name) in workers {
        crdt.upsert_worker(
            id,
            &wobble_core::service::WorkerUpdate {
                name: (*name).to_owned(),
                email: String::new(),
                phone: String::new(),
                assessment: "Unassessed".to_owned(),
                attributes: json!({}),
                agitations: Vec::new(),
                languages: Vec::new(),
                relationships: Vec::new(),
                notes: json!([]),
            },
        )
        .unwrap();
    }
    crdt
}

fn project(db: &Db, ws: &str, crdt: &WorksiteCrdt) {
    let canonical = canonicalize(&crdt.extract_raw_state().unwrap());
    let tx = Transaction::new_unchecked(db.conn(), TransactionBehavior::Immediate).unwrap();
    project_to_sqlite(&tx, ws, &canonical).unwrap();
    tx.commit().unwrap();
}

/// A database with two Worksites of its own, `one` and `two`.
fn two_worksites() -> (Db, String, &'static str) {
    let db = open_seeded(":memory:", &CounterId::new()).unwrap();
    let one = first_worksite(&db);
    db.conn()
        .execute(
            "INSERT INTO worksites (id, name, committee_goal) VALUES ('ws-two', 'Two', 1)",
            [],
        )
        .unwrap();
    (db, one, "ws-two")
}

fn draft_count(db: &Db, ws: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COUNT(*) FROM worker_drafts WHERE worksite_id = ?1",
            params![ws],
            |r| r.get(0),
        )
        .unwrap()
}

// ---- B6 ----

#[test]
fn b6_a_projection_cannot_take_over_another_worksites_rows() {
    let (db, one, two) = two_worksites();
    db.conn()
        .execute_batch(&format!(
            "INSERT INTO workers (id, worksite_id, name, email, phone, assessment, notes) \
             VALUES ('shared-w', '{one}', 'Mine', '', '', 'Unassessed', '[]'); \
             INSERT INTO agitations (id, worksite_id, text) VALUES ('shared-g', '{one}', 'Pay'); \
             INSERT INTO languages (id, worksite_id, name) VALUES ('shared-l', '{one}', 'English');"
        ))
        .unwrap();
    let crdt = rename_state("Two", &[("shared-w", "Theirs"), ("own-w", "Own")]);
    crdt.upsert_agitation("shared-g", "Hijacked").unwrap();
    crdt.upsert_language("shared-l", "Hijacked").unwrap();
    project(&db, two, &crdt);

    for (sql, expected) in [
        (
            "SELECT name || '@' || worksite_id FROM workers WHERE id = 'shared-w'",
            "Mine",
        ),
        (
            "SELECT text || '@' || worksite_id FROM agitations WHERE id = 'shared-g'",
            "Pay",
        ),
        (
            "SELECT name || '@' || worksite_id FROM languages WHERE id = 'shared-l'",
            "English",
        ),
    ] {
        let found: String = db.conn().query_row(sql, [], |r| r.get(0)).unwrap();
        assert_eq!(found, format!("{expected}@{one}"));
    }
    let own: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM workers WHERE id = 'own-w'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(own, 1, "the rest of the Worksite still projects");
}

#[test]
fn b6_deleting_a_worker_spares_other_worksites_drafts() {
    let (db, one, two) = two_worksites();
    db.conn()
        .execute_batch(&format!(
            "INSERT INTO worker_drafts (worksite_id, worker_id, payload, updated_at) \
             VALUES ('{one}', 'new', '{{}}', ''); \
             INSERT INTO workers (id, worksite_id, name, email, phone, assessment, notes) \
             VALUES ('new', '{two}', 'Sentinel', '', '', 'Unassessed', '[]'); \
             DELETE FROM workers WHERE id = 'new';"
        ))
        .unwrap();
    assert_eq!(draft_count(&db, &one), 1);
}

#[test]
fn b6_reserved_and_untrimmed_ids_are_never_projected() {
    let crdt = rename_state("W", &[("new", "A"), (" padded ", "B"), ("fine", "C")]);
    let canonical = canonicalize(&crdt.extract_raw_state().unwrap());
    let ids: Vec<&str> = canonical.workers.iter().map(|w| w.id.as_str()).collect();
    assert_eq!(ids, ["fine"]);
}

#[test]
fn b6_the_fast_path_refuses_a_reserved_id() {
    let (a, b) = pair();
    a.capture(|crdt| crdt.upsert_worker("new", &update("Sentinel")));
    b.receive_all(&a.drain());
    assert_eq!(b.worker("new", "name"), None);
}

fn update(name: &str) -> wobble_core::service::WorkerUpdate {
    wobble_core::service::WorkerUpdate {
        name: name.to_owned(),
        email: String::new(),
        phone: String::new(),
        assessment: "Unassessed".to_owned(),
        attributes: json!({}),
        agitations: Vec::new(),
        languages: Vec::new(),
        relationships: Vec::new(),
        notes: json!([]),
    }
}

#[test]
fn b6_joining_a_worksite_that_reuses_a_local_id_is_refused() {
    let (a, b) = pair();
    let local: String =
        b.db.conn()
            .query_row(
                "SELECT id FROM worksites WHERE id <> ?1",
                params![b.ws],
                |r| r.get(0),
            )
            .unwrap();
    b.db.conn()
        .execute(
            "INSERT INTO workers (id, worksite_id, name, email, phone, assessment, notes) \
             VALUES ('clash', ?1, 'Mine', '', '', 'Unassessed', '[]')",
            params![local],
        )
        .unwrap();
    a.capture(|crdt| crdt.upsert_worker("clash", &update("Theirs")));
    let snapshot: Vec<u8> =
        a.db.conn()
            .query_row("SELECT crdt_doc_blob FROM sync_worksite_state", [], |r| {
                r.get(0)
            })
            .unwrap();
    let (epoch, epoch_id, key, registry) = load_current_epoch_material(a.db.conn(), &a.ws).unwrap();
    b.db.conn()
        .execute("DELETE FROM worksites WHERE id = ?1", params![b.ws])
        .unwrap();
    let error = bootstrap_joined_worksite(
        b.db.conn(),
        &b.ws,
        SyncMode::AlwaysAvailableDropbox,
        epoch,
        epoch_id,
        &key,
        &registry,
        &snapshot,
        None,
        None,
    )
    .unwrap_err();
    assert_eq!(error.code(), Some("sync_id_collision"));
}

#[test]
fn b6_a_worker_without_a_name_yet_is_not_projected() {
    let crdt = rename_state("W", &[("named", "A"), ("pending", "")]);
    let canonical = canonicalize(&crdt.extract_raw_state().unwrap());
    let ids: Vec<&str> = canonical.workers.iter().map(|w| w.id.as_str()).collect();
    assert_eq!(ids, ["named"]);
}

// ---- B7 ----

#[test]
fn b7_delta_two_before_delta_one_loses_nothing() {
    let (a, b) = pair();
    let one = a.add_worker("One");
    let first = a.drain();
    let two = a.add_worker("Two");
    let second = a.drain();

    b.receive_all(&second);
    b.receive_all(&first);
    assert_eq!(b.worker(&one, "name").as_deref(), Some("One"));
    assert_eq!(b.worker(&two, "name").as_deref(), Some("Two"));
}

#[test]
fn b7_a_delta_from_the_next_epoch_waits_for_its_rotation() {
    let (a, b) = pair();
    let (_, epoch_id, _, registry) = load_current_epoch_material(a.db.conn(), &a.ws).unwrap();
    let (_, rotation, _) = KeyRotationEnvelope::seal(
        &a.ws,
        1,
        vec![epoch_id],
        2,
        &a.identity,
        &EpochKey::generate().unwrap(),
        &registry,
        &[],
        Vec::new(),
        None,
    )
    .unwrap();
    apply_remote_key_rotation(a.db.conn(), &a.ws, &rotation).unwrap();
    let id = a.add_worker("After Rotation");

    // The delta overtakes the rotation.
    for bytes in a.drain() {
        let _ = b.receive(&bytes);
    }
    apply_remote_key_rotation(b.db.conn(), &b.ws, &rotation).unwrap();
    assert_eq!(b.worker(&id, "name").as_deref(), Some("After Rotation"));
}

fn held(peer: &Peer) -> i64 {
    peer.db
        .conn()
        .query_row("SELECT COUNT(*) FROM sync_pending_envelopes", [], |r| {
            r.get(0)
        })
        .unwrap()
}

#[test]
fn b7_a_held_delta_is_not_marked_seen_and_leaves_the_buffer_once_applied() {
    let (a, b) = pair();
    a.add_worker("One");
    let first = a.drain();
    a.add_worker("Two");
    let second = a.drain();

    let outcome = b.receive(&second[0]).unwrap();
    assert!(
        matches!(outcome, ApplyDataOutcome::Deferred { .. }),
        "{outcome:?}"
    );
    assert_eq!(held(&b), 1);
    let seen: i64 =
        b.db.conn()
            .query_row("SELECT COUNT(*) FROM sync_envelopes_seen", [], |r| r.get(0))
            .unwrap();
    assert_eq!(seen, 0);
    b.receive_all(&first);
    assert_eq!(held(&b), 0);
}

#[test]
fn b7_a_delta_claiming_a_far_future_epoch_is_refused_not_held() {
    let (a, b) = pair();
    let (_, epoch_id, key, _) = load_current_epoch_material(a.db.conn(), &a.ws).unwrap();
    let (_, junk, _) = DataEnvelope::seal(
        DataEnvelopeKind::Delta,
        u64::MAX,
        epoch_id,
        &key,
        &a.identity,
        &a.ws,
        Vec::new(),
        Vec::new(),
    )
    .unwrap();
    assert!(b.receive(&junk).is_err());
    assert_eq!(held(&b), 0);
}

/// A rotation of the current epoch by `signer`, applied on every `peers`.
fn rotate_on(signer: &Peer, revoked: &[&str], peers: &[&Peer]) {
    let (epoch, epoch_id, _, mut registry) =
        load_current_epoch_material(signer.db.conn(), &signer.ws).unwrap();
    let revoked: Vec<String> = revoked.iter().map(|id| (*id).to_owned()).collect();
    for id in &revoked {
        registry.revoke_peer(id);
    }
    let (_, rotation, _) = KeyRotationEnvelope::seal(
        &signer.ws,
        epoch,
        vec![epoch_id],
        epoch + 1,
        &signer.identity,
        &EpochKey::generate().unwrap(),
        &registry,
        &revoked,
        Vec::new(),
        None,
    )
    .unwrap();
    for peer in peers {
        apply_remote_key_rotation(peer.db.conn(), &peer.ws, &rotation).unwrap();
    }
}

#[test]
fn b7_a_delta_that_a_rotation_overtakes_still_lands() {
    let (a, b) = pair();
    let id = a.add_worker("Before Rotation");
    let delta = a.drain();
    rotate_on(&a, &[], &[&a, &b]);
    b.receive_all(&delta);
    assert_eq!(b.worker(&id, "name").as_deref(), Some("Before Rotation"));
}

#[test]
fn b7_an_overtaken_delta_still_waits_for_what_it_follows() {
    let (a, b) = pair();
    let one = a.add_worker("One");
    let first = a.drain();
    let two = a.add_worker("Two");
    let second = a.drain();
    rotate_on(&a, &[], &[&a, &b]);
    b.receive_all(&second);
    assert_eq!(held(&b), 1);
    b.receive_all(&first);
    assert_eq!(held(&b), 0);
    assert_eq!(b.worker(&one, "name").as_deref(), Some("One"));
    assert_eq!(b.worker(&two, "name").as_deref(), Some("Two"));
}

#[test]
fn b7_an_old_delta_from_a_since_revoked_peer_is_refused() {
    let (a, b) = pair();
    let id = b.add_worker("From B");
    let delta = b.drain();
    rotate_on(&a, &["dev-b"], &[&a]);
    let error = a.receive(&delta[0]).unwrap_err();
    assert_eq!(error.code(), Some("sync_unauthorized_author"), "{error}");
    assert_eq!(a.worker(&id, "name"), None);
}

// ---- C1 ----

#[test]
fn c1_offline_edits_to_different_fields_both_survive() {
    let mut id = String::new();
    let (a, b) = pair_after(|a| id = a.add_worker("Ada"));
    a.patch(&id, "email", json!("ada@example.test"));
    b.patch(&id, "phone", json!("5550100100"));
    exchange(&a, &b);
    for peer in [&a, &b] {
        assert_eq!(
            peer.worker(&id, "email").as_deref(),
            Some("ada@example.test")
        );
        assert!(!peer.worker(&id, "phone").unwrap().is_empty());
    }
}

#[test]
fn c1_an_offline_edit_does_not_resurrect_a_deleted_worker() {
    let mut id = String::new();
    let (a, b) = pair_after(|a| id = a.add_worker("Ada"));
    a.call("DELETE", &format!("/api/workers/{id}"), None);
    b.patch(&id, "name", json!("Ada King"));
    exchange(&a, &b);
    assert_eq!(a.worker(&id, "name"), None);
    assert_eq!(b.worker(&id, "name"), None);
}

/// Both peers add "Pay" offline, so SQLite shows one of them as "Pay (2)" while the CRDT still
/// holds "Pay". Returns that agitation's id and the pair.
fn pair_with_a_suffixed_agitation() -> (Peer, Peer, String) {
    let (a, b) = pair();
    a.call("POST", "/api/agitations", Some(json!({ "text": "Pay" })));
    b.call("POST", "/api/agitations", Some(json!({ "text": "Pay" })));
    exchange(&a, &b);
    let suffixed =
        a.db.conn()
            .query_row(
                "SELECT id FROM agitations WHERE text = 'Pay (2)'",
                [],
                |r| r.get::<_, String>(0),
            )
            .unwrap();
    (a, b, suffixed)
}

fn agitations(peer: &Peer) -> Vec<Value> {
    peer.call("GET", "/api/agitations", None)["agitations"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn c1_saving_a_list_does_not_overwrite_a_rename_made_elsewhere() {
    let (a, b, suffixed) = pair_with_a_suffixed_agitation();
    // Peer A's clock runs ahead, so a write of its own would win.
    for name in ["x", "y", "z"] {
        a.add_worker(name);
    }
    let mut mine = agitations(&a);
    mine.push(json!({ "id": "added-by-a", "text": "Hours" }));
    a.call("PUT", "/api/agitations", Some(json!(mine)));

    let renamed: Vec<Value> = agitations(&b)
        .into_iter()
        .map(|mut entry| {
            if entry["id"] == json!(suffixed) {
                entry["text"] = json!("Scheduling");
            }
            entry
        })
        .collect();
    b.call("PUT", "/api/agitations", Some(json!(renamed)));
    exchange(&a, &b);
    for peer in [&a, &b] {
        assert_eq!(
            peer.text("SELECT text FROM agitations WHERE id = ?1", &suffixed)
                .as_deref(),
            Some("Scheduling")
        );
    }
}

// ---- C2 ----

fn department(a: &Peer) {
    a.call(
        "PUT",
        "/api/attributes",
        Some(json!([{
            "id": "dept", "name": "Department", "kind": "category",
            "options": [ { "id": "d1", "value": "Front" }, { "id": "d2", "value": "Back" } ]
        }])),
    );
}

#[test]
fn c2_the_fast_path_remaps_an_answer_folded_here() {
    let mut id = String::new();
    let (a, b) = pair_after(|a| {
        department(a);
        id = a.add_worker("Ada");
    });
    b.call(
        "PATCH",
        &format!("/api/workers/{id}"),
        Some(json!({ "attributeId": "dept", "value": "d2" })),
    );
    a.call(
        "PUT",
        "/api/attributes",
        Some(json!([{
            "id": "dept", "name": "Department", "kind": "category",
            "options": [
                { "id": "d1", "value": "Front" },
                { "id": "d2", "value": "Back", "mergedInto": "d1" }
            ]
        }])),
    );
    a.receive_all(&b.drain());
    let value = a.text(
        "SELECT value FROM worker_attribute_values WHERE worker_id = ?1 AND attribute_id = 'dept'",
        &id,
    );
    assert_eq!(value.as_deref(), Some("\"d1\""));
}

// ---- C3 ----

#[test]
fn c3_names_and_ids_that_resemble_parking_names_project_twice() {
    let (db, one, _) = two_worksites();
    let crdt = rename_state("W", &[]);
    crdt.upsert_agitation("case", "lower").unwrap();
    crdt.upsert_agitation("CASE", "upper").unwrap();
    crdt.upsert_language("l1", "__sync_tmp_l2").unwrap();
    crdt.upsert_language("l2", "English").unwrap();
    project(&db, &one, &crdt);
    project(&db, &one, &crdt);
}

// ---- C6 ----

fn answer(id: &str, parent: Option<&str>) -> wobble_core::attribute_migration::StoredAnswer {
    wobble_core::attribute_migration::StoredAnswer {
        id: id.to_owned(),
        value: id.to_owned(),
        parent_id: parent.map(str::to_owned),
        mode: None,
        abbreviation: None,
        abbreviation_origin: None,
        merged_into: None,
    }
}

/// `(answer, parent)` in the order the tree holds them.
type Shape = Vec<(String, Option<String>)>;

fn tree_shape(crdt: &WorksiteCrdt) -> Shape {
    crdt.extract_raw_state()
        .unwrap()
        .answers
        .into_iter()
        .map(|a| (a.answer_id, a.parent_answer_id))
        .collect()
}

fn reshaped(before: &[(&str, Option<&str>)], after: &[(&str, Option<&str>)]) -> (Shape, Shape) {
    let answers = |list: &[(&str, Option<&str>)]| -> Vec<_> {
        list.iter()
            .map(|(id, parent)| answer(id, *parent))
            .collect()
    };
    let crdt = WorksiteCrdt::new().unwrap();
    crdt.insert_attribute_answers("attr", &answers(before))
        .unwrap();
    crdt.insert_attribute_answers("attr", &answers(after))
        .unwrap();
    let expected = after
        .iter()
        .map(|(id, parent)| ((*id).to_owned(), parent.map(str::to_owned)))
        .collect();
    (tree_shape(&crdt), expected)
}

#[test]
fn c6_a_reorder_is_kept() {
    let (got, want) = reshaped(
        &[("a", None), ("b", None), ("c", None)],
        &[("c", None), ("a", None), ("b", None)],
    );
    assert_eq!(got, want);
}

#[test]
fn c6_an_insert_at_the_front_is_kept() {
    let (got, want) = reshaped(
        &[("a", None), ("b", None)],
        &[("first", None), ("a", None), ("b", None)],
    );
    assert_eq!(got, want);
}

#[test]
fn c6_a_parent_and_child_can_trade_places() {
    let (got, want) = reshaped(
        &[("a", None), ("b", Some("a"))],
        &[("b", None), ("a", Some("b"))],
    );
    assert_eq!(got, want);
}

#[test]
fn c6_a_trade_listed_child_first_is_kept() {
    let (got, _) = reshaped(
        &[("a", None), ("b", Some("a"))],
        &[("a", Some("b")), ("b", None)],
    );
    let parent = |id: &str| {
        got.iter()
            .find(|(answer, _)| answer == id)
            .and_then(|(_, parent)| parent.clone())
    };
    assert_eq!((parent("a"), parent("b")), (Some("b".to_owned()), None));
}

// ---- C7 ----

#[test]
fn c7_a_bulk_change_is_sent_as_deltas_a_peer_can_open() {
    let (a, b) = pair();
    a.capture(|crdt| {
        for i in 0..600 {
            let mut worker = update(&format!("Bulk {i}"));
            worker.email = format!("{i}-{}@example.test", "x".repeat(5_000));
            crdt.upsert_worker(&format!("bulk-{i}"), &worker)?;
        }
        Ok(())
    });
    b.receive_all(&a.drain());
    let count: i64 =
        b.db.conn()
            .query_row("SELECT COUNT(*) FROM workers", [], |r| r.get(0))
            .unwrap();
    assert_eq!(count, 600);
}

#[test]
fn c7_sealing_refuses_what_no_peer_could_open() {
    let author = DeviceIdentity::generate("dev-a".to_owned()).unwrap();
    let sealed = DataEnvelope::seal(
        DataEnvelopeKind::Delta,
        1,
        [1; 32],
        &EpochKey::generate().unwrap(),
        &author,
        "ws",
        Vec::new(),
        vec![0; 3 * 1024 * 1024],
    );
    assert!(sealed.is_err());
}

// ---- H6 ----

fn ack_from(peer: &Peer, to: &Peer) -> wobble_core::Result<()> {
    apply_peer_ack(
        to.db.conn(),
        &to.ws,
        &seal_peer_ack(peer.db.conn(), &peer.ws).unwrap(),
    )
}

/// An ack signed by `author` claiming the whole of `of`'s version.
fn forged_claim(author: &DeviceIdentity, of: &Peer) -> Vec<u8> {
    let (epoch, epoch_id, key, _) = load_current_epoch_material(of.db.conn(), &of.ws).unwrap();
    DataEnvelope::seal(
        DataEnvelopeKind::Ack,
        epoch,
        epoch_id,
        &key,
        author,
        &of.ws,
        Vec::new(),
        of.crdt().oplog_vv().encode(),
    )
    .unwrap()
    .1
}

fn compact(peer: &Peer, at: &loro::Frontiers) -> bool {
    try_compact_local_history_at_f_ack(peer.db.conn(), &peer.ws, at).unwrap()
}

#[test]
fn h6_only_a_member_can_ack_and_compaction_waits_for_it() {
    let (a, b) = pair();
    a.add_worker("One");
    let at = a.crdt().oplog_frontiers();
    let stranger = DeviceIdentity::generate("dev-nobody".to_owned()).unwrap();
    let error = apply_peer_ack(a.db.conn(), &a.ws, &forged_claim(&stranger, &a)).unwrap_err();
    assert_eq!(error.code(), Some("sync_unauthorized_author"));

    ack_from(&b, &a).unwrap();
    assert!(!compact(&a, &at), "B has not received the Worker yet");
    b.receive_all(&a.drain());
    ack_from(&b, &a).unwrap();
    assert!(compact(&a, &at));
}

#[test]
fn h6_compacting_behind_the_last_compaction_is_refused_quietly() {
    let (a, b) = pair();
    let early = a.crdt().oplog_frontiers();
    a.add_worker("One");
    b.receive_all(&a.drain());
    ack_from(&b, &a).unwrap();
    let now = a.crdt().oplog_frontiers();
    assert!(compact(&a, &now));
    assert!(!compact(&a, &early));
}

#[test]
fn h6_a_delta_older_than_the_compacted_history_asks_for_a_snapshot() {
    let mut id = String::new();
    let (a, b) = pair_after(|a| id = a.add_worker("Ada"));
    b.patch(&id, "name", json!("Ada King"));
    let stale = b.drain();
    for name in ["x", "y", "z"] {
        a.add_worker(name);
    }
    a.drain();
    // B vouches for history it does not have, so A compacts past what B's edit follows.
    apply_peer_ack(a.db.conn(), &a.ws, &forged_claim(&b.identity, &a)).unwrap();
    assert!(compact(&a, &a.crdt().oplog_frontiers()));
    let error = a.receive(&stale[0]).unwrap_err();
    assert_eq!(error.code(), Some("sync_needs_snapshot"), "{error}");
}

// ---- H10 ----

#[test]
fn h10_one_device_writes_under_one_peer_id() {
    let (a, b) = pair();
    for name in ["one", "two", "three"] {
        a.add_worker(name);
    }
    b.receive_all(&a.drain());
    for name in ["four", "five"] {
        b.add_worker(name);
    }
    a.receive_all(&b.drain());
    assert_eq!(a.crdt().oplog_vv().len(), 2, "one entry per device");
}

#[test]
fn h10_rejoining_writes_under_a_new_peer_id() {
    let (a, b) = pair();
    b.add_worker("First stay");
    a.receive_all(&b.drain());
    b.db.conn()
        .execute("DELETE FROM worksites WHERE id = ?1", params![b.ws])
        .unwrap();
    let (epoch, epoch_id, key, registry) = load_current_epoch_material(a.db.conn(), &a.ws).unwrap();
    let snapshot: Vec<u8> =
        a.db.conn()
            .query_row("SELECT crdt_doc_blob FROM sync_worksite_state", [], |r| {
                r.get(0)
            })
            .unwrap();
    bootstrap_joined_worksite(
        b.db.conn(),
        &b.ws,
        SyncMode::AlwaysAvailableDropbox,
        epoch,
        epoch_id,
        &key,
        &registry,
        &snapshot,
        None,
        None,
    )
    .unwrap();
    b.add_worker("Second stay");
    b.add_worker("Still the second stay");
    a.receive_all(&b.drain());
    assert_eq!(
        a.crdt().oplog_vv().len(),
        3,
        "A, B's first stay, B's second"
    );
}

#[test]
fn receipt_must_cover_the_latest_edit() {
    use wobble_core::sync::capture::confirmed_devices;
    let (a, b) = pair();
    let ack = seal_peer_ack(b.db.conn(), &b.ws).unwrap();
    apply_peer_ack(a.db.conn(), &a.ws, &ack).unwrap();
    assert_eq!(confirmed_devices(a.db.conn(), &a.ws).unwrap(), ["dev-b"]);
    a.add_worker("Later");
    apply_peer_ack(a.db.conn(), &a.ws, &ack).unwrap();
    assert!(confirmed_devices(a.db.conn(), &a.ws).unwrap().is_empty());
    exchange(&a, &b);
    apply_peer_ack(
        a.db.conn(),
        &a.ws,
        &seal_peer_ack(b.db.conn(), &b.ws).unwrap(),
    )
    .unwrap();
    assert_eq!(confirmed_devices(a.db.conn(), &a.ws).unwrap(), ["dev-b"]);
}

#[test]
fn concurrent_new_holder_follows_vocabulary_merge() {
    let (a, b) = pair_after(|p| {
        for label in ["First", "Second"] {
            p.call("POST", "/api/agitations", Some(json!({"text":label})));
            p.call("POST", "/api/languages", Some(json!({"name":label})));
        }
    });
    let mut ag = agitations(&a);
    let mut lang = a.call("GET", "/api/languages", None)["languages"]
        .as_array()
        .unwrap()
        .clone();
    for items in [&mut ag, &mut lang] {
        items[0]["mergedInto"] = items[1]["id"].clone();
    }
    a.call("PUT", "/api/agitations", Some(json!(&ag)));
    a.call("PUT", "/api/languages", Some(json!(&lang)));
    let id = b.add_worker("Offline");
    b.call(
        "PATCH",
        &format!("/api/workers/{id}"),
        Some(json!({
            "field":"agitations","action":"assign","value":{"id":ag[0]["id"]}
        })),
    );
    b.patch(&id, "languages", json!([lang[0]["id"]]));
    exchange(&a, &b);
    for peer in [&a, &b] {
        assert_eq!(
            peer.text(
                "SELECT agitation_id FROM worker_agitations WHERE worker_id=?1",
                &id
            )
            .as_deref(),
            ag[1]["id"].as_str()
        );
        assert_eq!(
            peer.text(
                "SELECT language_id FROM worker_languages WHERE worker_id=?1",
                &id
            )
            .as_deref(),
            lang[1]["id"].as_str()
        );
    }
}

#[test]
fn paused_review_cannot_send_later_edits_and_detach_preserves_drafts() {
    let (a, _) = pair();
    let one = a.add_worker("One");
    let two = a.add_worker("Two");
    let conn = a.db.conn();
    let draft = json!({"update":{"name":"Edited","email":"","phone":"","assessment":"Unassessed","attributes":{},"agitations":[],"languages":[],"relationships":[two],"notes":[]},"pendingNote":{"text":"Private"},"base":null});
    conn.execute(
        "INSERT INTO worker_drafts VALUES(?1,?2,?3,CURRENT_TIMESTAMP)",
        params![a.ws, one, draft.to_string()],
    )
    .unwrap();
    conn.execute(
        "UPDATE sync_worksite_state SET lifecycle_state='peer_conflict_halted'",
        [],
    )
    .unwrap();
    let before = a.call("GET", "/api/sync/status", None);
    a.add_worker("Private");
    let response = dispatch(
        &a.db,
        &request(
            "POST",
            "/api/sync",
            &a.ws,
            Some(
                json!({"action":"adopt","branch":before["branches"][0],"review":before["review"]}),
            ),
        ),
        &RandomId,
    );
    assert_eq!(response.status, 409);
    assert!(wobble_core::sync::capture::list_synced_worksites(conn)
        .unwrap()
        .is_empty());
    let copy = a.call("POST", "/api/sync", Some(json!({"action":"localOnly"})));
    let new_ws = copy["worksiteId"].as_str().unwrap();
    assert_ne!(new_ws, a.ws);
    for (name, path) in [
        ("One", "worker_id"),
        ("Two", "json_extract(payload,'$.update.relationships[0]')"),
    ] {
        let sql=format!("SELECT w.name FROM workers w JOIN worker_drafts d ON w.id={path} WHERE w.worksite_id=?1 AND json_extract(payload,'$.pendingNote.text')='Private'");
        assert_eq!(a.text(&sql, new_ws).as_deref(), Some(name));
    }
    assert!(a.drain().is_empty());
}
