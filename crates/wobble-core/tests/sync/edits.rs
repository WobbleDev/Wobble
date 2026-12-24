//! Every Worker edit that is captured for Sync. Each case creates its data on peer A,
//! shares it, makes one edit through the router, shares again and reads what both peers
//! stored. The tests after the table cover an edit that must queue nothing, one whose capture
//! fails and a value from a peer that a request would be refused for.

use rusqlite::params;
use serde_json::{json, Value};

use wobble_core::actions::fixtures::dispatch;
use wobble_core::db::open_seeded;
use wobble_core::id::{CounterId, RandomId};
use wobble_core::service::WorkerUpdate;
use wobble_core::sync::crypto::DeviceIdentity;

use crate::peers::{exchange, first_worksite, pair, request, Peer};

struct Case {
    /// Creates the data on A and returns the ids the request and the check need.
    setup: fn(&Peer) -> Vec<String>,
    /// The method, path and body of the one edit.
    request: fn(&Peer, &[String]) -> (&'static str, String, Value),
    /// The stored values the edit changes, as one peer holds them.
    check: fn(&Peer, &[String]) -> Value,
    before: Value,
    after: Value,
}

fn run(case: Case) {
    let (a, b) = pair();
    let ids = (case.setup)(&a);
    exchange(&a, &b);

    assert_ne!(case.before, case.after);
    assert_eq!((case.check)(&a, &ids), case.before, "A before the edit");
    assert_eq!((case.check)(&b, &ids), case.before, "B before the edit");

    let (method, path, body) = (case.request)(&a, &ids);
    a.call(method, &path, Some(body).filter(|body| !body.is_null()));
    exchange(&a, &b);

    assert_eq!((case.check)(&a, &ids), case.after, "A after the edit");
    assert_eq!((case.check)(&b, &ids), case.after, "B after the edit");
}

/// Every text a Worker record holds reaches the other device when it changes. The fields come
/// from the record itself, so a new one is covered without being named here.
#[test]
fn every_text_field_of_a_worker_reaches_the_other_device() {
    let (a, b) = pair();
    let id = a.add_worker("Ada Example");
    exchange(&a, &b);

    let mut edited = record(&a, &id);
    for (field, value) in edited.as_object_mut().unwrap() {
        if value.is_string() && field != "assessment" {
            *value = match field.as_str() {
                "email" => json!("ada@example.test"),
                "phone" => json!("(555) 010-0101"),
                _ => json!(format!("New {field}")),
            };
        }
    }
    a.call("PUT", &format!("/api/workers/{id}"), Some(edited.clone()));
    exchange(&a, &b);

    assert_eq!(record(&a, &id), edited, "A after the edit");
    assert_eq!(record(&b, &id), edited, "B after the edit");
}

/// One test per row, named for the function in `service.rs` whose edit it protects. The
/// Assessment, Name, Email and Phone rows are named for their field, as
/// `operations/workers/edit.rs` makes those edits.
macro_rules! cases {
    ($($name:ident: $case:expr,)*) => {$(
        #[test]
        fn $name() {
            run($case);
        }
    )*};
}

cases! {
    create_worker: Case {
        // Imported, so that only the edit below goes through `create_worker`.
        setup: |a| {
            let contacts = json!([{ "name": "Ada Example" }]);
            let imported = a.call("POST", "/api/workers", Some(json!({ "contacts": contacts })));
            vec![imported["created"][0]["id"].as_str().unwrap().to_owned()]
        },
        request: |a, ids| {
            let mut record = record(a, &ids[0]);
            record["name"] = json!("Bea Example");
            record["email"] = json!("bea@example.test");
            record["phone"] = json!("(555) 010-0104");
            record["assessment"] = json!("Supporter");
            record["relationships"] = json!([ids[0]]);
            ("POST", "/api/workers".to_owned(), record)
        },
        // The core chooses the id, so the new Worker is found by name.
        check: |peer, ids| {
            json!([
                strings(
                    peer,
                    "SELECT name || ', ' || email || ', ' || phone || ', ' || assessment \
                     FROM workers WHERE name = ?1",
                    "Bea Example",
                ),
                related(peer, &ids[0]),
            ])
        },
        before: json!([[], []]),
        after: json!([
            ["Bea Example, bea@example.test, (555) 010-0104, Supporter"],
            ["Bea Example"],
        ]),
    },
    update_worker: Case {
        setup: |a| vec![a.add_worker("Ada Example")],
        request: |a, ids| {
            // The whole record as A holds it, with its contact details and Assessment changed.
            let mut record = record(a, &ids[0]);
            record["name"] = json!("Ada Renamed");
            record["email"] = json!("ada@example.test");
            record["phone"] = json!("(555) 010-0101");
            record["assessment"] = json!("Supporter");
            ("PUT", format!("/api/workers/{}", ids[0]), record)
        },
        check: |peer, ids| {
            json!(["name", "email", "phone", "assessment"]
                .map(|column| peer.worker(&ids[0], column)))
        },
        before: json!(["Ada Example", "", "", "Unassessed"]),
        after: json!(["Ada Renamed", "ada@example.test", "(555) 010-0101", "Supporter"]),
    },
    delete_worker: Case {
        setup: |a| vec![a.add_worker("Ada Example"), a.add_worker("Bea Example")],
        request: |_, ids| ("DELETE", format!("/api/workers/{}", ids[0]), Value::Null),
        check: |peer, ids| json!([peer.worker(&ids[0], "name"), peer.worker(&ids[1], "name")]),
        before: json!(["Ada Example", "Bea Example"]),
        after: json!([null, "Bea Example"]),
    },
    update_worker_assessment: Case {
        setup: |a| vec![a.add_worker("Ada Example")],
        request: |_, ids| patch(&ids[0], json!({ "field": "assessment", "value": "Leader" })),
        check: |peer, ids| json!(peer.worker(&ids[0], "assessment")),
        before: json!("Unassessed"),
        after: json!("Leader"),
    },
    update_worker_email: Case {
        setup: |a| vec![a.add_worker("Ada Example")],
        request: |_, ids| {
            patch(&ids[0], json!({ "field": "email", "value": "ada@example.test" }))
        },
        check: |peer, ids| {
            json!(["name", "email", "phone"].map(|column| peer.worker(&ids[0], column)))
        },
        before: json!(["Ada Example", "", ""]),
        after: json!(["Ada Example", "ada@example.test", ""]),
    },
    update_worker_phone: Case {
        setup: |a| vec![a.add_worker("Ada Example")],
        request: |_, ids| patch(&ids[0], json!({ "field": "phone", "value": "555-010-0101" })),
        check: |peer, ids| {
            json!(["name", "email", "phone"].map(|column| peer.worker(&ids[0], column)))
        },
        before: json!(["Ada Example", "", ""]),
        after: json!(["Ada Example", "", "(555) 010-0101"]),
    },
    update_worker_name: Case {
        setup: |a| vec![a.add_worker("Ada Example")],
        request: |_, ids| patch(&ids[0], json!({ "field": "name", "value": " Ada Renamed " })),
        check: |peer, ids| json!(peer.worker(&ids[0], "name")),
        before: json!("Ada Example"),
        after: json!("Ada Renamed"),
    },
    save_worker_notes: Case {
        setup: |a| vec![a.add_worker("Ada Example")],
        request: |_, ids| {
            let note = json!({ "text": "Asked about the schedule" });
            patch(&ids[0], json!({ "field": "notes", "action": "add", "value": note }))
        },
        check: |peer, ids| {
            strings(
                peer,
                "SELECT json_extract(note.value, '$.text') \
                 FROM workers, json_each(workers.notes) AS note WHERE workers.id = ?1",
                &ids[0],
            )
        },
        before: json!([]),
        after: json!(["Asked about the schedule"]),
    },
    update_worker_agitations: Case {
        setup: worker_and_agitation,
        request: |_, ids| patch(&ids[0], json!({ "field": "agitations", "value": [ids[1]] })),
        check: |peer, ids| agitations(peer, &ids[0]),
        before: json!([]),
        after: json!(["Pay"]),
    },
    change_worker_agitation: Case {
        setup: worker_and_agitation,
        request: |_, ids| {
            let value = json!({ "id": ids[1] });
            patch(&ids[0], json!({ "field": "agitations", "action": "assign", "value": value }))
        },
        check: |peer, ids| agitations(peer, &ids[0]),
        before: json!([]),
        after: json!(["Pay"]),
    },
    update_worker_languages: Case {
        setup: |a| {
            let worker = a.add_worker("Ada Example");
            let language = a.call("POST", "/api/languages", Some(json!({ "name": "Tagalog" })));
            let language = language["language"]["id"].as_str().unwrap().to_owned();
            vec![worker, language]
        },
        request: |_, ids| patch(&ids[0], json!({ "field": "languages", "value": [ids[1]] })),
        check: |peer, ids| {
            strings(
                peer,
                "SELECT name FROM worker_languages JOIN languages ON id = language_id \
                 WHERE worker_id = ?1",
                &ids[0],
            )
        },
        before: json!([]),
        after: json!(["Tagalog"]),
    },
    add_worker_relationship: Case {
        setup: |a| vec![a.add_worker("Ada Example"), a.add_worker("Bea Example")],
        request: |_, ids| relationship(&ids[0], "add", &ids[1]),
        check: |peer, ids| json!([related(peer, &ids[0]), related(peer, &ids[1])]),
        before: json!([[], []]),
        after: json!([["Bea Example"], ["Ada Example"]]),
    },
    remove_worker_relationship: Case {
        setup: |a| {
            let ids = vec![a.add_worker("Ada Example"), a.add_worker("Bea Example")];
            let (method, path, body) = relationship(&ids[0], "add", &ids[1]);
            a.call(method, &path, Some(body));
            ids
        },
        request: |_, ids| relationship(&ids[0], "remove", &ids[1]),
        check: |peer, ids| json!([related(peer, &ids[0]), related(peer, &ids[1])]),
        before: json!([["Bea Example"], ["Ada Example"]]),
        after: json!([[], []]),
    },
    update_worker_attribute: Case {
        // The starter Attributes have no answers to choose, so A saves one that does.
        setup: |a| {
            let answers = json!([{ "id": "d-foh", "value": "Front of House" }]);
            let department = json!([
                { "id": "dept", "name": "Department", "kind": "category", "options": answers }
            ]);
            a.call("PUT", "/api/attributes", Some(department));
            vec![a.add_worker("Ada Example")]
        },
        request: |_, ids| patch(&ids[0], json!({ "attributeId": "dept", "value": "d-foh" })),
        check: |peer, ids| {
            strings(
                peer,
                "SELECT json_extract(value, '$') FROM worker_attribute_values \
                 WHERE worker_id = ?1 AND attribute_id = 'dept'",
                &ids[0],
            )
        },
        before: json!([""]),
        after: json!(["d-foh"]),
    },
    import_reviewed_rows: Case {
        setup: |_| Vec::new(),
        request: |_, _| {
            let contacts = json!([
                { "name": "Cam Example", "email": "cam@example.test", "phone": "555-010-0102" },
                { "name": "Dee Example", "email": "dee@example.test", "phone": "555-010-0103" },
            ]);
            ("POST", "/api/workers".to_owned(), json!({ "contacts": contacts }))
        },
        // The import chooses the ids, so the two Workers are found by name.
        check: |peer, _| {
            json!(["Cam Example", "Dee Example"].map(|name| {
                strings(
                    peer,
                    "SELECT name || ', ' || email || ', ' || phone FROM workers WHERE name = ?1",
                    name,
                )
            }))
        },
        before: json!([[], []]),
        after: json!([
            ["Cam Example, cam@example.test, (555) 010-0102"],
            ["Dee Example, dee@example.test, (555) 010-0103"],
        ]),
    },
}

#[test]
fn an_edit_in_a_local_only_worksite_queues_nothing() {
    let db = open_seeded(":memory:", &CounterId::new()).unwrap();
    let ws = first_worksite(&db);
    let identity = DeviceIdentity::generate("dev-a".to_owned()).unwrap();
    let local = Peer { db, ws, identity };

    let worker = local.add_worker("Ada Example");
    local.patch(&worker, "assessment", json!("Leader"));

    assert_eq!(local.worker(&worker, "assessment").unwrap(), "Leader");
    assert_eq!(rows(&local, "sync_outbox"), 0);
    // The Sync document is a column of this table, so no row means no document.
    assert_eq!(rows(&local, "sync_worksite_state"), 0);
}

#[test]
fn an_edit_whose_capture_fails_is_not_saved() {
    let (a, _) = pair();
    let worker = a.add_worker("Ada Example");
    a.drain();
    a.db.conn()
        .execute(
            "UPDATE sync_worksite_state SET crdt_doc_blob = X'00' WHERE worksite_id = ?1",
            params![a.ws],
        )
        .unwrap();

    let body = json!({ "field": "assessment", "value": "Leader" });
    let response = dispatch(
        &a.db,
        &request(
            "PATCH",
            &format!("/api/workers/{worker}"),
            &a.ws,
            Some(body),
        ),
        &RandomId,
    );

    assert_eq!(response.status, 500, "{}", response.body);
    assert_eq!(a.worker(&worker, "assessment").unwrap(), "Unassessed");
    let document: Vec<u8> =
        a.db.conn()
            .query_row(
                "SELECT crdt_doc_blob FROM sync_worksite_state WHERE worksite_id = ?1",
                params![a.ws],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(document, [0]);
    assert_eq!(rows(&a, "sync_outbox"), 0);
}

/// Merged Sync data is not refused as a request is: the Assessment is read as Unassessed.
#[test]
fn an_unknown_assessment_from_a_peer_is_stored_as_unassessed() {
    let (a, b) = pair();
    let worker = a.add_worker("Ada Example");
    a.patch(&worker, "assessment", json!("Leader"));
    exchange(&a, &b);
    assert_eq!(b.worker(&worker, "assessment").unwrap(), "Leader");

    let before: WorkerUpdate = serde_json::from_value(record(&a, &worker)).unwrap();
    let mut after = before.clone();
    after.assessment = "Champion".to_owned();
    a.capture(|crdt| crdt.apply_worker_changes(&worker, &before, &after));
    exchange(&a, &b);

    assert_eq!(b.worker(&worker, "assessment").unwrap(), "Unassessed");
    b.call("GET", "/api/dataset", None);
}

/// A Worker the other peer has never held takes the whole-document projection, which has a
/// check of its own.
#[test]
fn a_new_worker_with_an_unknown_assessment_from_a_peer_is_stored_as_unassessed() {
    let (a, b) = pair();
    let existing = a.add_worker("Ada Example");
    exchange(&a, &b);

    let mut update: WorkerUpdate = serde_json::from_value(record(&a, &existing)).unwrap();
    update.name = "Bea Example".to_owned();
    update.assessment = "Champion".to_owned();
    a.capture(|crdt| crdt.upsert_worker("w-new", &update));
    exchange(&a, &b);

    assert_eq!(b.worker("w-new", "name").unwrap(), "Bea Example");
    assert_eq!(b.worker("w-new", "assessment").unwrap(), "Unassessed");
}

fn rows(peer: &Peer, table: &str) -> i64 {
    peer.db
        .conn()
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

/// One Worker's whole record as the peer holds it, without its id: the body of a create or
/// a replace.
fn record(peer: &Peer, id: &str) -> Value {
    let mut record = peer.call("GET", "/api/dataset", None)["workers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|worker| worker["id"] == id)
        .unwrap()
        .clone();
    record.as_object_mut().unwrap().remove("id");
    record
}

/// A Worker and an Agitation not yet linked to them.
fn worker_and_agitation(a: &Peer) -> Vec<String> {
    let worker = a.add_worker("Ada Example");
    let agitation = a.call("POST", "/api/agitations", Some(json!({ "text": "Pay" })));
    let agitation = agitation["agitation"]["id"].as_str().unwrap().to_owned();
    vec![worker, agitation]
}

fn agitations(peer: &Peer, worker: &str) -> Value {
    strings(
        peer,
        "SELECT text FROM worker_agitations JOIN agitations ON id = agitation_id \
         WHERE worker_id = ?1",
        worker,
    )
}

fn patch(worker: &str, body: Value) -> (&'static str, String, Value) {
    ("PATCH", format!("/api/workers/{worker}"), body)
}

fn relationship(worker: &str, action: &str, other: &str) -> (&'static str, String, Value) {
    let value = json!({ "id": other });
    patch(
        worker,
        json!({ "field": "relationships", "action": action, "value": value }),
    )
}

/// The first column of every row `sql` finds for `key`.
fn strings(peer: &Peer, sql: &str, key: &str) -> Value {
    let conn = peer.db.conn();
    let mut statement = conn.prepare(sql).unwrap();
    let rows = statement
        .query_map([key], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    json!(rows)
}

/// The names of the Workers this one has a Relationship with, whichever side it is stored on.
fn related(peer: &Peer, worker: &str) -> Value {
    strings(
        peer,
        "SELECT workers.name FROM worker_relationships AS pair JOIN workers ON workers.id = \
         CASE ?1 WHEN pair.worker_a_id THEN pair.worker_b_id ELSE pair.worker_a_id END \
         WHERE ?1 IN (pair.worker_a_id, pair.worker_b_id) ORDER BY workers.name",
        worker,
    )
}
