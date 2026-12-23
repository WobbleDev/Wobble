//! A change to one Worker is saved and sent to Sync from one record of what changed: one
//! envelope with only the changed parts, or nothing at all.

use serde_json::{json, Value};

use wobble_core::id::RandomId;
use wobble_core::router::dispatch;

use crate::peers::{exchange, pair_after, request, Peer};

struct Fixture {
    a: Peer,
    b: Peer,
    worker: String,
    other: String,
    agitations: [String; 2],
    languages: [String; 2],
}

/// Two Workers, two Agitations, two Languages and two Attributes, on both devices.
fn fixture() -> Fixture {
    let (mut worker, mut other) = (String::new(), String::new());
    let (mut agitations, mut languages) = <([String; 2], [String; 2])>::default();
    let (a, b) = pair_after(|a| {
        let answers = json!([{ "id": "d-foh", "value": "Front of House" }]);
        let skills =
            json!([{ "id": "s-bar", "value": "Bar" }, { "id": "s-grill", "value": "Grill" }]);
        a.call(
            "PUT",
            "/api/attributes",
            Some(json!([
                { "id": "dept", "name": "Department", "kind": "category", "options": answers },
                { "id": "skills", "name": "Skills", "kind": "tag", "options": skills },
            ])),
        );
        worker = a.add_worker("Ada Example");
        other = a.add_worker("Bea Example");
        agitations = ["Pay", "Breaks"].map(|text| {
            let made = a.call("POST", "/api/agitations", Some(json!({ "text": text })));
            made["agitation"]["id"].as_str().unwrap().to_owned()
        });
        languages = ["Tagalog", "French"].map(|name| {
            let made = a.call("POST", "/api/languages", Some(json!({ "name": name })));
            made["language"]["id"].as_str().unwrap().to_owned()
        });
    });
    Fixture {
        a,
        b,
        worker,
        other,
        agitations,
        languages,
    }
}

/// One Worker as a device shows them, with every list in an order that does not depend on the
/// device.
fn record(peer: &Peer, id: &str) -> Value {
    let dataset = peer.call("GET", "/api/dataset", None);
    let mut worker = dataset["workers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|worker| worker["id"] == id)
        .unwrap()
        .clone();
    for part in ["agitations", "languages", "relationships", "notes"] {
        worker[part]
            .as_array_mut()
            .unwrap()
            .sort_by_key(Value::to_string);
    }
    worker.as_object_mut().unwrap().remove("id");
    worker
}

fn send(peer: &Peer, method: &str, worker: &str, body: Value) -> u16 {
    let path = format!("/api/workers/{worker}");
    dispatch(
        &peer.db,
        &request(method, &path, &peer.ws, Some(body)),
        &RandomId,
    )
    .status
}

fn patch(peer: &Peer, worker: &str, body: Value) {
    assert_eq!(send(peer, "PATCH", worker, body.clone()), 200, "{body}");
}

/// Makes one edit on A, and checks that B gets it as one envelope and sends nothing back.
fn reaches_b_once(f: &Fixture, what: &str, method: &str, body: Value) {
    let before = record(&f.a, &f.worker);
    assert_eq!(send(&f.a, method, &f.worker, body), 200, "{what}");
    assert_ne!(record(&f.a, &f.worker), before, "{what} changed nothing");

    let sent = f.a.drain();
    assert_eq!(sent.len(), 1, "{what}: envelopes");
    f.b.receive_all(&sent);
    assert_eq!(record(&f.b, &f.worker), record(&f.a, &f.worker), "{what}");
    assert_eq!(f.b.drain().len(), 0, "{what}: sent back");
}

fn note(peer: &Peer, worker: &str) -> Value {
    record(peer, worker)["notes"][0].clone()
}

#[test]
fn every_kind_of_change_reaches_the_other_device_in_one_envelope() {
    let f = fixture();
    let [pay, breaks] = &f.agitations;
    let [tagalog, french] = &f.languages;
    let field = |field: &str, value: Value| json!({ "field": field, "value": value });
    let action = |field: &str, action: &str, value: Value| json!({ "field": field, "action": action, "value": value });

    let patch = |what: &str, body: Value| reaches_b_once(&f, what, "PATCH", body);
    patch("name", field("name", json!("Ada Renamed")));
    patch("email", field("email", json!("ada@example.test")));
    patch("phone", field("phone", json!("555-010-0101")));
    patch("assessment", field("assessment", json!("Supporter")));
    patch(
        "a category answer",
        json!({ "attributeId": "dept", "value": "d-foh" }),
    );
    patch(
        "tag answers",
        json!({ "attributeId": "skills", "value": ["s-bar", "s-grill"] }),
    );
    patch(
        "a new note",
        action("notes", "add", json!({ "text": "Asked about the rota" })),
    );
    let id = note(&f.a, &f.worker)["id"].clone();
    patch(
        "an edited note",
        action("notes", "edit", json!({ "id": id, "text": "Asked twice" })),
    );
    let deleted = note(&f.a, &f.worker);
    patch(
        "a deleted note",
        action("notes", "delete", json!({ "id": id })),
    );
    patch("a restored note", action("notes", "restore", deleted));
    patch("agitations", field("agitations", json!([pay])));
    patch(
        "an assigned agitation",
        action("agitations", "assign", json!({ "id": breaks })),
    );
    patch(
        "an unassigned agitation",
        action("agitations", "unassign", json!({ "id": pay })),
    );
    patch("languages", field("languages", json!([tagalog, french])));
    patch("fewer languages", field("languages", json!([french])));
    patch(
        "a relationship",
        action("relationships", "add", json!({ "id": f.other })),
    );
    patch(
        "a removed relationship",
        action("relationships", "remove", json!({ "id": f.other })),
    );

    let mut replaced = record(&f.a, &f.worker);
    replaced["name"] = json!("Ada Replaced");
    replaced["attributes"] = json!({ "dept": "", "skills": ["s-grill"] });
    replaced["agitations"] = json!([pay]);
    replaced["languages"] = json!([tagalog]);
    replaced["relationships"] = json!([f.other]);
    replaced["notes"] = json!([]);
    reaches_b_once(&f, "a replaced record", "PUT", replaced);
}

#[test]
fn only_what_changed_is_sent() {
    let field = |field: &str, value: Value| json!({ "field": field, "value": value });
    let assign =
        |id: &str| json!({ "field": "agitations", "action": "assign", "value": { "id": id } });
    let note = |text: &str| json!({ "field": "notes", "action": "add", "value": { "text": text } });

    for b_first in [false, true] {
        let f = fixture();
        let [pay, breaks] = &f.agitations;
        // B has seen none of what A does, nor A of what B does.
        patch(&f.b, &f.worker, field("email", json!("ada@example.test")));
        patch(&f.b, &f.worker, assign(breaks));
        patch(&f.b, &f.worker, note("From B"));
        patch(
            &f.b,
            &f.worker,
            json!({ "attributeId": "skills", "value": ["s-bar"] }),
        );

        // A replaces the whole record, changing only the name and the phone.
        let mut replaced = record(&f.a, &f.worker);
        replaced["name"] = json!("Ada Renamed");
        replaced["phone"] = json!("555-010-0102");
        assert_eq!(send(&f.a, "PUT", &f.worker, replaced), 200);
        patch(&f.a, &f.worker, assign(pay));
        patch(&f.a, &f.worker, note("From A"));
        patch(
            &f.a,
            &f.worker,
            json!({ "attributeId": "dept", "value": "d-foh" }),
        );

        if b_first {
            let (from_a, from_b) = (f.a.drain(), f.b.drain());
            f.a.receive_all(&from_b);
            f.b.receive_all(&from_a);
        } else {
            exchange(&f.a, &f.b);
        }

        let merged = record(&f.a, &f.worker);
        assert_eq!(record(&f.b, &f.worker), merged, "b_first={b_first}");
        assert_eq!(merged["name"], "Ada Renamed");
        assert_eq!(merged["phone"], "(555) 010-0102");
        assert_eq!(merged["email"], "ada@example.test");
        assert_eq!(merged["agitations"].as_array().unwrap().len(), 2);
        assert_eq!(merged["notes"].as_array().unwrap().len(), 2);
        assert_eq!(merged["attributes"]["dept"], "d-foh");
        assert_eq!(merged["attributes"]["skills"], json!(["s-bar"]));
    }
}

/// What A holds that a refused change could have touched.
fn everything(f: &Fixture) -> Value {
    json!([record(&f.a, &f.worker), record(&f.a, &f.other)])
}

#[test]
fn a_refused_change_saves_and_sends_nothing() {
    let f = fixture();
    patch(
        &f.a,
        &f.worker,
        json!({ "field": "relationships", "action": "add", "value": { "id": f.other } }),
    );
    f.a.drain();
    let before = everything(&f);
    let mut unknown_language = record(&f.a, &f.worker);
    unknown_language["name"] = json!("Ada Renamed");
    unknown_language["languages"] = json!(["nope"]);

    for (status, method, worker, body) in [
        (
            400,
            "PATCH",
            &f.worker,
            json!({ "field": "name", "value": "" }),
        ),
        (
            404,
            "PATCH",
            &"nobody".to_owned(),
            json!({ "field": "name", "value": "New" }),
        ),
        (
            409,
            "PATCH",
            &f.worker,
            json!({ "field": "assessment", "value": "Leader", "expected": "Hostile" }),
        ),
        (
            400,
            "PATCH",
            &f.worker,
            json!({ "field": "relationships", "action": "add", "value": { "id": f.other } }),
        ),
        (400, "PUT", &f.worker, unknown_language),
    ] {
        assert_eq!(send(&f.a, method, worker, body.clone()), status, "{body}");
        assert_eq!(everything(&f), before, "{body}");
        assert_eq!(f.a.drain().len(), 0, "{body}");
    }
}

/// The write of a Language fails after the Worker's other rows were written, and telling Sync
/// fails after every row was.
#[test]
fn a_change_that_fails_part_way_saves_and_sends_nothing() {
    for refused in ["worker_languages", "sync_outbox"] {
        let f = fixture();
        let before = everything(&f);
        f.a.db
            .conn()
            .execute_batch(&format!(
                "CREATE TEMP TRIGGER refuse BEFORE INSERT ON {refused} \
                 BEGIN SELECT RAISE(ABORT, 'refused'); END"
            ))
            .unwrap();
        let mut replaced = record(&f.a, &f.worker);
        replaced["name"] = json!("Ada Renamed");
        replaced["languages"] = json!([f.languages[0]]);

        assert_eq!(send(&f.a, "PUT", &f.worker, replaced), 500, "{refused}");
        assert_eq!(everything(&f), before, "{refused}");
        assert_eq!(f.a.drain().len(), 0, "{refused}");

        // Nothing of the refused change is left to ride along with the next one.
        f.a.db.conn().execute_batch("DROP TRIGGER refuse").unwrap();
        reaches_b_once(
            &f,
            refused,
            "PATCH",
            json!({ "field": "email", "value": "ada@example.test" }),
        );
    }
}

#[test]
fn a_save_that_changes_nothing_sends_nothing() {
    let f = fixture();
    let [pay, _] = &f.agitations;
    let assign = json!({ "field": "agitations", "action": "assign", "value": { "id": pay } });
    patch(&f.a, &f.worker, assign.clone());
    patch(
        &f.a,
        &f.worker,
        json!({ "attributeId": "skills", "value": ["s-bar", "s-grill"] }),
    );
    // The same answers, written another way than a save writes them.
    f.a.db
        .conn()
        .execute(
            "UPDATE worker_attribute_values SET value = '[ \"s-bar\", \"s-grill\" ]' \
             WHERE worker_id = ?1 AND attribute_id = 'skills'",
            [&f.worker],
        )
        .unwrap();
    f.a.drain();

    patch(&f.a, &f.worker, assign);
    patch(
        &f.a,
        &f.worker,
        json!({ "field": "name", "value": "Ada Example" }),
    );
    let unchanged = record(&f.a, &f.worker);
    assert_eq!(send(&f.a, "PUT", &f.worker, unchanged), 200);

    assert_eq!(f.a.drain().len(), 0);
}

/// Sending only the changed field would leave the other device with a Worker made of it alone.
#[test]
fn a_worker_the_sync_document_has_never_held_is_sent_whole() {
    let f = fixture();
    let conn = f.a.db.conn();
    conn.execute(
        "INSERT INTO workers (id, worksite_id, name, email, phone, assessment, notes) \
         VALUES ('w-unsent', ?1, 'Cam Example', 'cam@example.test', '', 'Leader', '[]')",
        [&f.a.ws],
    )
    .unwrap();
    conn.execute_batch(
        "INSERT INTO worker_attribute_values (worker_id, attribute_id, value) \
         VALUES ('w-unsent', 'dept', '\"\"'), ('w-unsent', 'skills', '[]')",
    )
    .unwrap();

    patch(
        &f.a,
        "w-unsent",
        json!({ "field": "name", "value": "Cam Renamed" }),
    );
    exchange(&f.a, &f.b);

    for (column, value) in [
        ("name", "Cam Renamed"),
        ("email", "cam@example.test"),
        ("assessment", "Leader"),
    ] {
        assert_eq!(f.b.worker("w-unsent", column).as_deref(), Some(value));
    }
}
