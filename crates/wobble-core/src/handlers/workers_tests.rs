use rusqlite::params;
use serde_json::{json, Value};

use crate::actions::fixtures::dispatch;
use crate::actions::{call, Call, Failure, Reply};
use crate::db::Db;
use crate::id::IdSource;
use crate::test_support::{first_worksite, request, seeded};
use crate::worker_persistence::insert_bare_worker;
use crate::worksite_persistence::{create_worksite, delete_worksite};

fn run(db: &Db, ids: &impl IdSource, worksite: Option<&str>, action: &str, input: Value) -> Reply {
    call(
        db,
        Call {
            action: action.to_owned(),
            input,
            worksite: worksite.map(str::to_owned),
            locale: None,
        },
        ids,
    )
}

fn ok(reply: Reply) -> (Value, Option<u64>) {
    match reply {
        Reply::Done { value, edit } => (value, edit),
        Reply::Failed(failure) => panic!(
            "expected success, got {}: {}",
            failure.code, failure.message
        ),
    }
}

fn err(reply: Reply) -> Failure {
    match reply {
        Reply::Failed(failure) => failure,
        Reply::Done { value, .. } => panic!("expected failure, got {value}"),
    }
}

/// Creates one Worker through `createWorker` and answers its minted id.
fn create_worker_id(db: &Db, ids: &impl IdSource, name: &str) -> String {
    let dataset = dispatch(db, &request("GET", "/api/dataset", None), ids);
    let mut attributes = serde_json::Map::new();
    for attribute in dataset.body["attributes"]
        .as_array()
        .expect("the Worksite's attributes")
    {
        let id = attribute["id"].as_str().expect("an attribute id");
        let empty = if attribute["kind"].as_str() == Some("tag") {
            json!([])
        } else {
            json!("")
        };
        attributes.insert(id.to_owned(), empty);
    }

    let (worker, _) = ok(run(
        db,
        ids,
        None,
        "createWorker",
        json!({
            "name": name,
            "email": "",
            "phone": "",
            "assessment": "Unassessed",
            "attributes": Value::Object(attributes),
            "agitations": [],
            "languages": [],
            "relationships": [],
            "notes": []
        }),
    ));
    worker["id"]
        .as_str()
        .expect("a minted worker id")
        .to_owned()
}

fn empty_attributes(db: &Db, ids: &impl IdSource) -> Value {
    let dataset = dispatch(db, &request("GET", "/api/dataset", None), ids);
    let mut attributes = serde_json::Map::new();
    for attribute in dataset.body["attributes"]
        .as_array()
        .expect("the Worksite's attributes")
    {
        let id = attribute["id"].as_str().expect("an attribute id");
        let empty = if attribute["kind"].as_str() == Some("tag") {
            json!([])
        } else {
            json!("")
        };
        attributes.insert(id.to_owned(), empty);
    }
    Value::Object(attributes)
}

#[test]
fn worker_saves_refuse_when_there_is_no_active_worksite() {
    let (db, ids) = seeded();
    let id = first_worksite(&db);
    delete_worksite(db.conn(), &id).unwrap();

    for (action, input) in [
        ("createWorker", json!({ "name": "Rosalind" })),
        (
            "saveWorker",
            json!({
                "id": "ghost",
                "name": "Ghost",
                "email": "",
                "phone": "",
                "assessment": "Unassessed",
                "attributes": {},
                "agitations": [],
                "languages": [],
                "relationships": [],
                "notes": []
            }),
        ),
        (
            "editWorker",
            json!({
                "id": "ghost",
                "change": { "kind": "assessment", "value": "Leader" }
            }),
        ),
        ("deleteWorker", json!({ "id": "ghost" })),
    ] {
        let failure = err(run(&db, &ids, None, action, input));
        assert_eq!(failure.code, "no_active_worksite", "{action}");
        assert_eq!(failure.message, "There is no Active Worksite.", "{action}");
    }
}

#[test]
fn create_worker_with_only_a_name_creates_an_unassessed_worker_with_empty_answers() {
    let (db, ids) = seeded();

    let (worker, edit) = ok(run(
        &db,
        &ids,
        None,
        "createWorker",
        json!({ "name": "  Ada Test  " }),
    ));
    assert!(edit.is_some());
    assert_eq!(worker["name"], json!("Ada Test"));
    assert_eq!(worker["assessment"], json!("Unassessed"));
    assert_eq!(worker["email"], json!(""));
    assert_eq!(worker["phone"], json!(""));

    let dataset = dispatch(&db, &request("GET", "/api/dataset", None), &ids);
    for attribute in dataset.body["attributes"]
        .as_array()
        .expect("the Worksite's attributes")
    {
        let id = attribute["id"].as_str().expect("an attribute id");
        let empty = if attribute["kind"].as_str() == Some("tag") {
            json!([])
        } else {
            json!("")
        };
        assert_eq!(worker["attributes"][id], empty, "the answer for {id}");
    }

    assert_eq!(worker["agitations"], json!([]));
    assert_eq!(worker["languages"], json!([]));
    assert_eq!(worker["relationships"], json!([]));
    assert_eq!(worker["notes"], json!([]));
}

#[test]
fn create_worker_with_a_blank_name_only_is_refused() {
    let (db, ids) = seeded();

    let failure = err(run(
        &db,
        &ids,
        None,
        "createWorker",
        json!({ "name": "   " }),
    ));
    assert_eq!(failure.code, "invalid_worker");
    assert_eq!(failure.message, "Contact name is required.");
}

#[test]
fn save_worker_refuses_when_name_email_or_phone_is_missing() {
    let (db, ids) = seeded();
    let worker_id = create_worker_id(&db, &ids, "Ada Lovelace");
    let attributes = empty_attributes(&db, &ids);

    for missing in ["name", "email", "phone"] {
        let mut input = json!({
            "id": worker_id,
            "name": "Ada Lovelace",
            "email": "ada@example.test",
            "phone": "(555) 010-0100",
            "assessment": "Unassessed",
            "attributes": attributes,
            "agitations": [],
            "languages": [],
            "relationships": [],
            "notes": []
        });
        input.as_object_mut().unwrap().remove(missing);
        let failure = err(run(&db, &ids, None, "saveWorker", input));
        assert_eq!(failure.code, "invalid_input", "missing {missing}");
    }
}

#[test]
fn edit_worker_text_field_writes_that_field_alone_and_trims_it() {
    let (db, ids) = seeded();
    let worker_id = create_worker_id(&db, &ids, "Ada Lovelace");

    let (worker, _) = ok(run(
        &db,
        &ids,
        None,
        "editWorker",
        json!({
            "id": worker_id,
            "change": { "kind": "text", "field": "email", "value": "  ada@example.test  " }
        }),
    ));
    assert_eq!(worker["email"], json!("ada@example.test"));
    assert_eq!(worker["name"], json!("Ada Lovelace"));
    assert_eq!(worker["phone"], json!(""));

    let (worker, _) = ok(run(
        &db,
        &ids,
        None,
        "editWorker",
        json!({
            "id": worker_id,
            "change": { "kind": "text", "field": "phone", "value": " 555.010.0100 " }
        }),
    ));
    assert_eq!(worker["phone"], json!("(555) 010-0100"));
    assert_eq!(worker["email"], json!("ada@example.test"));

    let (worker, _) = ok(run(
        &db,
        &ids,
        None,
        "editWorker",
        json!({
            "id": worker_id,
            "change": { "kind": "text", "field": "name", "value": "Ada King" }
        }),
    ));
    assert_eq!(worker["name"], json!("Ada King"));
    assert_eq!(worker["phone"], json!("(555) 010-0100"));

    let response = dispatch(&db, &request("GET", "/api/dataset", None), &ids);
    assert_eq!(response.body["workers"][0]["name"], json!("Ada King"));
    assert_eq!(
        response.body["workers"][0]["email"],
        json!("ada@example.test")
    );
    assert_eq!(
        response.body["workers"][0]["phone"],
        json!("(555) 010-0100")
    );
}

#[test]
fn edit_worker_text_field_refuses_an_empty_name_and_a_malformed_email() {
    let (db, ids) = seeded();
    let worker_id = create_worker_id(&db, &ids, "Ada Lovelace");

    for (field, value, message) in [
        ("name", "   ", "Worker name cannot be empty."),
        (
            "email",
            "not-an-address",
            "Worker email must look like an email address.",
        ),
    ] {
        let failure = err(run(
            &db,
            &ids,
            None,
            "editWorker",
            json!({
                "id": worker_id,
                "change": { "kind": "text", "field": field, "value": value }
            }),
        ));
        assert_eq!(failure.code, "invalid_worker", "{field}");
        assert_eq!(failure.message, message, "{field}");
    }

    let response = dispatch(&db, &request("GET", "/api/dataset", None), &ids);
    assert_eq!(response.body["workers"][0]["name"], json!("Ada Lovelace"));
    assert_eq!(response.body["workers"][0]["email"], json!(""));
}

#[test]
fn edit_worker_text_field_is_not_found_for_an_unknown_worker_and_another_worksite() {
    let (db, ids) = seeded();
    let worker_id = create_worker_id(&db, &ids, "Ada Lovelace");
    let other = dispatch(&db, &request("POST", "/api/worksite", None), &ids);
    let other_id = other.body["worksite"]["id"]
        .as_str()
        .expect("the second worksite's id")
        .to_owned();

    let ghost = err(run(
        &db,
        &ids,
        None,
        "editWorker",
        json!({
            "id": "ghost",
            "change": { "kind": "text", "field": "name", "value": "Ghost" }
        }),
    ));
    assert_eq!(ghost.code, "worker_not_found");
    assert_eq!(ghost.message, "Worker not found.");

    let elsewhere = err(run(
        &db,
        &ids,
        Some(&other_id),
        "editWorker",
        json!({
            "id": worker_id,
            "change": { "kind": "text", "field": "name", "value": "Ada King" }
        }),
    ));
    assert_eq!(elsewhere.code, "worker_not_found");
    assert_eq!(elsewhere.message, "Worker not found.");
}

fn notes_of(worker: &Value) -> Vec<Value> {
    worker["notes"].as_array().cloned().unwrap_or_default()
}

fn relationships_of(worker: &Value) -> Vec<String> {
    worker["relationships"]
        .as_array()
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn agitations_of(worker: &Value) -> Vec<String> {
    worker["agitations"]
        .as_array()
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn edit_worker_note_add_keeps_the_text_and_mints_the_rest() {
    let (db, ids) = seeded();
    let worker_id = create_worker_id(&db, &ids, "Ada Lovelace");

    let (worker, _) = ok(run(
        &db,
        &ids,
        None,
        "editWorker",
        json!({
            "id": worker_id,
            "change": { "kind": "addNote", "text": "  Upset about the rota.  " }
        }),
    ));

    let notes = notes_of(&worker);
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0]["text"], json!("Upset about the rota."));
    assert!(!notes[0]["id"].as_str().unwrap_or_default().is_empty());
    assert!(notes[0].get("editedAt").is_none());
    let timestamp = notes[0]["timestamp"].as_str().expect("a timestamp");
    assert!(
        timestamp.ends_with('Z') && timestamp.len() >= 20,
        "{timestamp}"
    );

    let (worker, _) = ok(run(
        &db,
        &ids,
        None,
        "editWorker",
        json!({
            "id": worker_id,
            "change": { "kind": "addNote", "text": "Mentioned Priya." }
        }),
    ));
    let notes = notes_of(&worker);
    assert_eq!(notes.len(), 2);
    assert_eq!(notes[1]["text"], json!("Mentioned Priya."));
    assert_ne!(notes[0]["id"], notes[1]["id"]);
}

#[test]
fn edit_worker_note_add_refuses_empty_text_and_an_unknown_worker() {
    let (db, ids) = seeded();
    let worker_id = create_worker_id(&db, &ids, "Ada Lovelace");

    let failure = err(run(
        &db,
        &ids,
        None,
        "editWorker",
        json!({
            "id": worker_id,
            "change": { "kind": "addNote", "text": "   " }
        }),
    ));
    assert_eq!(failure.code, "invalid_worker");
    assert_eq!(failure.message, "A note needs text.");

    let dataset = dispatch(&db, &request("GET", "/api/dataset", None), &ids);
    assert_eq!(dataset.body["workers"][0]["notes"], json!([]));

    let ghost = err(run(
        &db,
        &ids,
        None,
        "editWorker",
        json!({
            "id": "ghost",
            "change": { "kind": "addNote", "text": "Called back" }
        }),
    ));
    assert_eq!(ghost.code, "worker_not_found");
    assert_eq!(ghost.message, "Worker not found.");
}

#[test]
fn edit_worker_note_edit_keeps_the_written_time_and_marks_only_a_real_change() {
    let (db, ids) = seeded();
    let worker_id = create_worker_id(&db, &ids, "Ada Lovelace");
    let (added, _) = ok(run(
        &db,
        &ids,
        None,
        "editWorker",
        json!({
            "id": worker_id,
            "change": { "kind": "addNote", "text": "First" }
        }),
    ));
    let note = notes_of(&added)[0].clone();
    let id = note["id"].as_str().expect("note id").to_owned();

    let (same, _) = ok(run(
        &db,
        &ids,
        None,
        "editWorker",
        json!({
            "id": worker_id,
            "change": { "kind": "editNote", "noteId": id, "text": "First" }
        }),
    ));
    assert!(notes_of(&same)[0].get("editedAt").is_none());

    let (edited, _) = ok(run(
        &db,
        &ids,
        None,
        "editWorker",
        json!({
            "id": worker_id,
            "change": { "kind": "editNote", "noteId": id, "text": "Fixed" }
        }),
    ));
    let after = notes_of(&edited)[0].clone();
    assert_eq!(after["text"], "Fixed");
    assert_eq!(after["timestamp"], note["timestamp"]);
    assert!(after["editedAt"].is_string());
}

#[test]
fn edit_worker_note_delete_takes_one_note_off_and_leaves_the_rest() {
    let (db, ids) = seeded();
    let worker_id = create_worker_id(&db, &ids, "Ada Lovelace");

    for text in ["First", "Second"] {
        ok(run(
            &db,
            &ids,
            None,
            "editWorker",
            json!({
                "id": worker_id,
                "change": { "kind": "addNote", "text": text }
            }),
        ));
    }

    let kept = dispatch(&db, &request("GET", "/api/dataset", None), &ids).body["workers"][0]
        ["notes"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let first_id = kept[0]["id"]
        .as_str()
        .expect("the first note id")
        .to_owned();

    let (worker, _) = ok(run(
        &db,
        &ids,
        None,
        "editWorker",
        json!({
            "id": worker_id,
            "change": { "kind": "deleteNote", "noteId": first_id }
        }),
    ));
    let notes = notes_of(&worker);
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0]["text"], json!("Second"));

    let (worker, _) = ok(run(
        &db,
        &ids,
        None,
        "editWorker",
        json!({
            "id": worker_id,
            "change": { "kind": "deleteNote", "noteId": "not-a-note" }
        }),
    ));
    assert_eq!(notes_of(&worker).len(), 1);
}

#[test]
fn edit_worker_relationship_adds_and_removes_one_symmetric_pair() {
    let (db, ids) = seeded();
    let ada = create_worker_id(&db, &ids, "Ada Lovelace");
    let grace = create_worker_id(&db, &ids, "Grace Hopper");

    let (added, _) = ok(run(
        &db,
        &ids,
        None,
        "editWorker",
        json!({
            "id": ada,
            "change": { "kind": "addRelationship", "otherWorkerId": grace }
        }),
    ));
    assert_eq!(relationships_of(&added), vec![grace.clone()]);

    let duplicate = err(run(
        &db,
        &ids,
        None,
        "editWorker",
        json!({
            "id": grace,
            "change": { "kind": "addRelationship", "otherWorkerId": ada }
        }),
    ));
    assert_eq!(duplicate.code, "relationship_already_exists");
    assert_eq!(duplicate.message, "These workers are already related.");

    let (removed, _) = ok(run(
        &db,
        &ids,
        None,
        "editWorker",
        json!({
            "id": grace,
            "change": { "kind": "removeRelationship", "otherWorkerId": ada }
        }),
    ));
    assert_eq!(relationships_of(&removed), Vec::<String>::new());

    let again = err(run(
        &db,
        &ids,
        None,
        "editWorker",
        json!({
            "id": ada,
            "change": { "kind": "removeRelationship", "otherWorkerId": grace }
        }),
    ));
    assert_eq!(again.code, "relationship_not_found");
    assert_eq!(again.message, "These workers are not related.");
}

#[test]
fn edit_worker_relationship_refuses_self_nobody_ghost_and_another_worksite() {
    let (db, ids) = seeded();
    let ada = create_worker_id(&db, &ids, "Ada Lovelace");

    for kind in ["addRelationship", "removeRelationship"] {
        let itself = err(run(
            &db,
            &ids,
            None,
            "editWorker",
            json!({ "id": ada, "change": { "kind": kind, "otherWorkerId": ada } }),
        ));
        assert_eq!(itself.code, "relationship_unknown_worker");

        let nobody = err(run(
            &db,
            &ids,
            None,
            "editWorker",
            json!({ "id": ada, "change": { "kind": kind, "otherWorkerId": "nobody" } }),
        ));
        assert_eq!(nobody.code, "relationship_unknown_worker");

        let ghost = err(run(
            &db,
            &ids,
            None,
            "editWorker",
            json!({ "id": "ghost", "change": { "kind": kind, "otherWorkerId": ada } }),
        ));
        assert_eq!(ghost.code, "worker_not_found");
    }

    let elsewhere = create_worksite(db.conn(), &ids).expect("a second Worksite for the refusal");
    insert_bare_worker(db.conn(), &elsewhere.id, "w-elsewhere", "Elsewhere", "");

    let foreign = err(run(
        &db,
        &ids,
        None,
        "editWorker",
        json!({
            "id": ada,
            "change": { "kind": "addRelationship", "otherWorkerId": "w-elsewhere" }
        }),
    ));
    assert_eq!(foreign.code, "relationship_unknown_worker");
}

#[test]
fn edit_worker_agitation_unassigns_one_worker_and_keeps_the_shared_agitation() {
    let (db, ids) = seeded();
    let ada = create_worker_id(&db, &ids, "Ada Lovelace");
    let grace = create_worker_id(&db, &ids, "Grace Hopper");
    let (created, _) = ok(run(
        &db,
        &ids,
        None,
        "addAgitation",
        json!({ "text": "Pay" }),
    ));
    let pay = created["id"].as_str().expect("an agitation id").to_owned();

    for worker in [&ada, &grace] {
        let (assigned, _) = ok(run(
            &db,
            &ids,
            None,
            "editWorker",
            json!({
                "id": worker,
                "change": { "kind": "assignAgitation", "agitationId": pay }
            }),
        ));
        assert_eq!(agitations_of(&assigned), vec![pay.clone()]);
    }
    let (again, _) = ok(run(
        &db,
        &ids,
        None,
        "editWorker",
        json!({
            "id": ada,
            "change": { "kind": "assignAgitation", "agitationId": pay }
        }),
    ));
    assert_eq!(agitations_of(&again), vec![pay.clone()]);

    let (removed, _) = ok(run(
        &db,
        &ids,
        None,
        "editWorker",
        json!({
            "id": ada,
            "change": { "kind": "unassignAgitation", "agitationId": pay }
        }),
    ));
    assert_eq!(agitations_of(&removed), Vec::<String>::new());

    let dataset = dispatch(&db, &request("GET", "/api/dataset", None), &ids);
    assert_eq!(dataset.body["agitations"].as_array().map(Vec::len), Some(1));
    let grace_row = dataset.body["workers"]
        .as_array()
        .and_then(|workers| {
            workers
                .iter()
                .find(|worker| worker["id"].as_str() == Some(grace.as_str()))
        })
        .expect("Grace");
    assert_eq!(grace_row["agitations"], json!([pay]));
}

#[test]
fn edit_worker_agitation_refuses_an_unknown_agitation_and_a_ghost_worker() {
    let (db, ids) = seeded();
    let ada = create_worker_id(&db, &ids, "Ada Lovelace");

    for kind in ["assignAgitation", "unassignAgitation"] {
        let unknown = err(run(
            &db,
            &ids,
            None,
            "editWorker",
            json!({ "id": ada, "change": { "kind": kind, "agitationId": "nope" } }),
        ));
        assert_eq!(unknown.code, "vocabulary_other_worksite");

        let ghost = err(run(
            &db,
            &ids,
            None,
            "editWorker",
            json!({ "id": "ghost", "change": { "kind": kind, "agitationId": "nope" } }),
        ));
        assert_eq!(ghost.code, "worker_not_found");
    }

    let elsewhere = create_worksite(db.conn(), &ids).expect("a second Worksite");
    db.conn()
        .execute(
            "INSERT INTO agitations (id, worksite_id, text) VALUES ('g-elsewhere', ?1, 'Pay')",
            params![elsewhere.id],
        )
        .expect("an Agitation in the second Worksite");
    let foreign = err(run(
        &db,
        &ids,
        None,
        "editWorker",
        json!({
            "id": ada,
            "change": { "kind": "assignAgitation", "agitationId": "g-elsewhere" }
        }),
    ));
    assert_eq!(foreign.code, "vocabulary_other_worksite");
}

#[test]
fn change_workers_rolls_back_all_entries_on_first_failure() {
    let (db, ids) = seeded();
    let ada = create_worker_id(&db, &ids, "Ada Lovelace");

    let failure = err(run(
        &db,
        &ids,
        None,
        "changeWorkers",
        json!({
            "changes": [
                {
                    "kind": "edit",
                    "id": ada,
                    "change": { "kind": "assessment", "value": "Leader" }
                },
                { "kind": "delete", "id": "ghost" }
            ]
        }),
    ));
    assert_eq!(failure.code, "worker_not_found");

    let dataset = dispatch(&db, &request("GET", "/api/dataset", None), &ids);
    assert_eq!(
        dataset.body["workers"][0]["assessment"],
        json!("Unassessed")
    );
}

#[test]
fn undo_restores_an_edit_and_reports_undo_expired_when_unknown() {
    let (db, ids) = seeded();
    let ada = create_worker_id(&db, &ids, "Ada Lovelace");

    let (_, edit) = ok(run(
        &db,
        &ids,
        None,
        "editWorker",
        json!({
            "id": ada,
            "change": { "kind": "text", "field": "name", "value": "Ada Byron" }
        }),
    ));
    let edit_id = edit.expect("an undoable edit id");

    let (undone, _) = ok(run(&db, &ids, None, "undo", json!({ "edit": edit_id })));
    assert_eq!(undone, json!({ "restored": 1, "kept": 0 }));

    let dataset = dispatch(&db, &request("GET", "/api/dataset", None), &ids);
    assert_eq!(dataset.body["workers"][0]["name"], json!("Ada Lovelace"));

    let expired = err(run(&db, &ids, None, "undo", json!({ "edit": edit_id })));
    assert_eq!(expired.code, "undo_expired");
    assert_eq!(expired.message, "This edit can no longer be undone.");
}
