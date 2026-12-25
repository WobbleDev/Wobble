//! Undo puts back exactly what one edit changed, on both devices, and leaves alone anything
//! newer.

use serde_json::{json, Value};

use wobble_core::actions::fixtures::dispatch;
use wobble_core::actions::fixtures::Response;
use wobble_core::id::RandomId;

use crate::peers::{exchange, request, Peer};
use crate::record::{fixture, note, patch, record, send, Fixture};

/// Saves one change on `peer` and answers the edit's number, if the save gave one.
fn edit(peer: &Peer, method: &str, worker: &str, body: Value) -> Option<u64> {
    save(peer, method, worker, body)
}

fn save(peer: &Peer, method: &str, id: &str, body: Value) -> Option<u64> {
    let response = dispatch(
        &peer.db,
        &request(method, id, &peer.ws, Some(body.clone())),
        &RandomId,
    );
    assert_eq!(response.status, 200, "{body}: {}", response.body);
    response.edit
}

fn undo(peer: &Peer, edit: u64) -> Response {
    let body = json!({ "edit": edit });
    let request = request("undo", "", &peer.ws, Some(body));
    dispatch(&peer.db, &request, &RandomId)
}

fn restored(peer: &Peer, edit: u64) -> bool {
    let response = undo(peer, edit);
    assert_eq!(response.status, 200, "{}", response.body);
    response.body == json!({ "restored": 1, "kept": 0 })
}

fn field(field: &str, value: Value) -> Value {
    json!({ "field": field, "value": value })
}

fn action(field: &str, action: &str, value: Value) -> Value {
    json!({ "field": field, "action": action, "value": value })
}

/// Makes one edit on A, lets B have it, undoes it on A and checks that both show the Worker as
/// it was before, the other Worker included.
fn undoes_on_both(f: &Fixture, what: &str, method: &str, body: Value) {
    let shows = |peer: &Peer| json!([record(peer, &f.worker), record(peer, &f.other)]);
    let before = shows(&f.a);
    assert_eq!(shows(&f.b), before, "{what}: before");

    let id = edit(&f.a, method, &f.worker, body).unwrap_or_else(|| panic!("{what}: no number"));
    exchange(&f.a, &f.b);
    assert_ne!(shows(&f.a), before, "{what} changed nothing");

    assert!(restored(&f.a, id), "{what}");
    assert_eq!(shows(&f.a), before, "{what}: on A");
    let sent = f.a.drain();
    assert_eq!(sent.len(), 1, "{what}: envelopes");
    f.b.receive_all(&sent);
    assert_eq!(shows(&f.b), before, "{what}: on B");
}

#[test]
fn every_kind_of_change_is_undone_on_both_devices() {
    let f = fixture();
    let [pay, breaks] = &f.agitations;
    let [tagalog, french] = &f.languages;
    let undoes = |what: &str, body: Value| undoes_on_both(&f, what, "editWorker", body);
    // Makes a change that stays, so the next Undo has something to put back.
    let keep = |body: Value| {
        patch(&f.a, &f.worker, body);
        exchange(&f.a, &f.b);
    };

    undoes("name", field("name", json!("Ada Renamed")));
    undoes("email", field("email", json!("ada@example.test")));
    undoes("phone", field("phone", json!("555-010-0101")));
    undoes("assessment", field("assessment", json!("Supporter")));
    let dept = json!({ "attributeId": "dept", "value": "d-foh" });
    let skills = json!({ "attributeId": "skills", "value": ["s-bar", "s-grill"] });
    undoes("a first category answer", dept.clone());
    undoes("first tag answers", skills.clone());
    keep(skills);
    undoes(
        "fewer tag answers",
        json!({ "attributeId": "skills", "value": [] }),
    );

    let add = action("notes", "add", json!({ "text": "Asked about the rota" }));
    undoes("a new note", add.clone());
    keep(add);
    let id = note(&f.a, &f.worker)["id"].clone();
    let change = |text: &str| action("notes", "edit", json!({ "id": id, "text": text }));
    // Never edited, so Undo takes `editedAt` off again.
    undoes("a first note edit", change("Asked twice"));
    keep(change("Asked twice"));
    undoes("a later note edit", change("Asked three times"));
    undoes(
        "a deleted note",
        action("notes", "delete", json!({ "id": id })),
    );

    undoes("agitations", field("agitations", json!([pay])));
    keep(field("agitations", json!([pay])));
    let assign = |id: &str| action("agitations", "assign", json!({ "id": id }));
    let unassign = |id: &str| action("agitations", "unassign", json!({ "id": id }));
    undoes("an assigned agitation", assign(breaks));
    undoes("an unassigned agitation", unassign(pay));
    undoes("languages", field("languages", json!([tagalog, french])));
    keep(field("languages", json!([french])));
    undoes("fewer languages", field("languages", json!([])));
    let related = json!({ "id": f.other });
    let add = action("relationships", "add", related.clone());
    undoes("a relationship", add.clone());
    keep(add);
    undoes(
        "a removed relationship",
        action("relationships", "remove", related),
    );

    let mut replaced = record(&f.a, &f.worker);
    replaced["name"] = json!("Ada Replaced");
    replaced["agitations"] = json!([breaks]);
    replaced["relationships"] = json!([]);
    replaced["notes"] = json!([]);
    undoes_on_both(&f, "a replaced record", "saveWorker", replaced);
}

/// A Phone stored before today's format, which no patch could write back.
#[test]
fn an_old_format_phone_is_put_back_on_both_devices() {
    let f = fixture();
    let mut old = record(&f.a, &f.worker);
    old["phone"] = json!("555-0100");
    assert_eq!(send(&f.a, "saveWorker", &f.worker, old), 200);
    exchange(&f.a, &f.b);
    assert_eq!(record(&f.b, &f.worker)["phone"], "555-0100");

    undoes_on_both(
        &f,
        "phone",
        "editWorker",
        field("phone", json!("555-010-0101")),
    );
}

/// A newer value of what the edit changed, saved here or arrived from the other device.
#[test]
fn undo_leaves_a_newer_value_and_sends_nothing() {
    let cases = [
        (
            field("name", json!("Ada First")),
            field("name", json!("Ada Later")),
        ),
        (
            json!({ "attributeId": "skills", "value": ["s-bar"] }),
            json!({ "attributeId": "skills", "value": ["s-grill"] }),
        ),
        // The Notes are stored together, so a later Note keeps an earlier one.
        (
            action("notes", "add", json!({ "text": "First" })),
            action("notes", "add", json!({ "text": "Later" })),
        ),
    ];
    for (first, later) in cases {
        for remote in [false, true] {
            let f = fixture();
            let id = edit(&f.a, "editWorker", &f.worker, first.clone()).unwrap();
            exchange(&f.a, &f.b);
            let newer = if remote { &f.b } else { &f.a };
            patch(newer, &f.worker, later.clone());
            if remote {
                exchange(&f.a, &f.b);
            }
            f.a.drain();
            let stored = record(&f.a, &f.worker);

            assert!(!restored(&f.a, id), "{later} remote={remote}");
            assert_eq!(record(&f.a, &f.worker), stored);
            assert_eq!(f.a.drain().len(), 0);
        }
    }
}

#[test]
fn a_newer_change_to_something_else_does_not_stop_undo() {
    let other_change = field("email", json!("ada@example.test"));
    let edits = [
        field("name", json!("Ada Renamed")),
        action("notes", "add", json!({ "text": "Asked about the rota" })),
        json!({ "attributeId": "dept", "value": "d-foh" }),
    ];
    for first in edits {
        for remote in [false, true] {
            let f = fixture();
            let mut expected = record(&f.a, &f.worker);
            let id = edit(&f.a, "editWorker", &f.worker, first.clone()).unwrap();
            exchange(&f.a, &f.b);
            let newer = if remote { &f.b } else { &f.a };
            patch(newer, &f.worker, other_change.clone());
            exchange(&f.a, &f.b);

            assert!(restored(&f.a, id), "{first} remote={remote}");
            exchange(&f.a, &f.b);
            expected["email"] = json!("ada@example.test");
            // An answer that was never given reads as an empty one once it has been taken back.
            let shown = record(&f.a, &f.worker);
            assert_eq!(record(&f.b, &f.worker), shown);
            assert_eq!(shown["name"], expected["name"]);
            assert_eq!(shown["notes"], expected["notes"]);
            assert_eq!(shown["email"], expected["email"]);
        }
    }
}

#[test]
fn a_save_that_changes_nothing_has_no_number() {
    let f = fixture();
    let same = field("name", json!("Ada Example"));
    assert_eq!(edit(&f.a, "editWorker", &f.worker, same), None);
}

#[test]
fn undo_is_refused_when_what_it_would_put_back_is_gone() {
    let f = fixture();
    let [pay, _] = &f.agitations;
    let answer = |value: &str| json!({ "attributeId": "dept", "value": value });
    let two = json!([{ "id": "d-foh", "value": "Front of House" }, { "id": "d-boh", "value": "Back of House" }]);
    let skills = json!([{ "id": "s-bar", "value": "Bar" }, { "id": "s-grill", "value": "Grill" }]);
    let attributes = |options: &Value| {
        json!([
            { "id": "dept", "name": "Department", "kind": "category", "options": options },
            { "id": "skills", "name": "Skills", "kind": "tag", "options": skills },
        ])
    };
    f.a.call("saveAttributes", "", Some(attributes(&two)));
    patch(&f.a, &f.worker, answer("d-foh"));
    let answered = edit(&f.a, "editWorker", &f.worker, answer("d-boh")).unwrap();
    f.a.call(
        "saveAttributes",
        "",
        Some(attributes(
            &json!([{ "id": "d-boh", "value": "Back of House" }]),
        )),
    );

    let assign = action("agitations", "assign", json!({ "id": pay }));
    patch(&f.a, &f.worker, assign);
    let unassign = action("agitations", "unassign", json!({ "id": pay }));
    let unassigned = edit(&f.a, "editWorker", &f.worker, unassign).unwrap();
    let kept = f.a.call("listAgitations", "", None)["agitations"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|agitation| agitation["id"] != **pay)
        .cloned()
        .collect::<Vec<_>>();
    f.a.call("saveAgitations", "", Some(json!(kept)));
    f.a.drain();
    let stored = record(&f.a, &f.worker);

    assert!(!restored(&f.a, answered), "a deleted answer");
    assert!(!restored(&f.a, unassigned), "a deleted Agitation");
    // `record` reads the whole dataset, so the Worker list still loads.
    assert_eq!(record(&f.a, &f.worker), stored);
    assert_eq!(f.a.drain().len(), 0);
}

fn expired(peer: &Peer, edit: u64) {
    let response = undo(peer, edit);
    assert_eq!(response.status, 409, "{}", response.body);
    assert_eq!(response.body["code"], "undo_expired");
}

#[test]
fn an_edit_is_undone_once_and_only_the_newest_fifty_are_remembered() {
    let f = fixture();
    let rename = |n: u32| {
        let body = field("name", json!(format!("Ada {n}")));
        edit(&f.a, "editWorker", &f.worker, body).unwrap()
    };
    let first = rename(0);
    let second = rename(1);
    for n in 2..51 {
        rename(n);
    }
    expired(&f.a, first);
    // Remembered, though a later name keeps it from going back.
    assert!(!restored(&f.a, second));
    expired(&f.a, second);

    let last = rename(51);
    assert!(restored(&f.a, last));
    expired(&f.a, last);
    expired(&f.a, u64::MAX);
}

#[test]
fn deleting_a_worksite_forgets_the_edits() {
    let f = fixture();
    let id = edit(
        &f.a,
        "editWorker",
        &f.worker,
        field("name", json!("Ada Renamed")),
    )
    .unwrap();
    f.a.call("createWorksite", "", None);
    f.a.call("deleteWorksite", "", None);
    expired(&f.a, id);
}

/// The goal is a number, which Undo has to bind as one.
#[test]
fn a_committee_goal_is_undone_on_both_devices() {
    let f = fixture();
    let goal =
        |peer: &Peer| peer.call("activeWorksite", "", None)["worksite"]["committeeGoal"].clone();
    let set = |peer: &Peer, to: u32| {
        let body = json!({ "committeeGoal": to });
        save(peer, "changeWorksite", "", body).expect("a number")
    };
    // Unset to a number, then one number to another.
    for to in [12, 20] {
        let before = goal(&f.a);
        let id = set(&f.a, to);
        exchange(&f.a, &f.b);
        assert_eq!(goal(&f.b), to);

        assert!(restored(&f.a, id), "{to}");
        exchange(&f.a, &f.b);
        assert_eq!(goal(&f.a), before);
        assert_eq!(goal(&f.b), before);
        set(&f.a, to);
        exchange(&f.a, &f.b);
    }

    let id = set(&f.a, 30);
    set(&f.a, 40);
    assert_eq!(undo(&f.a, id).body, json!({ "restored": 0, "kept": 1 }));
    assert_eq!(goal(&f.a), 40);
}

/// Putting a merge's rows back would leave the other device still folding the entry.
#[test]
fn a_merge_has_no_number() {
    let f = fixture();
    let [pay, breaks] = &f.agitations;
    let [tagalog, french] = &f.languages;
    for (part, words, kept, folded) in [
        ("agitations", "text", pay, breaks),
        ("languages", "name", tagalog, french),
    ] {
        let (change, list_of) = if part == "agitations" {
            ("saveAgitations", "listAgitations")
        } else {
            ("saveLanguages", "listLanguages")
        };
        patch(&f.a, &f.worker, field(part, json!([folded])));
        exchange(&f.a, &f.b);
        let entry = |id: &str, name: &str| json!({ "id": id, words: name });

        let renamed = json!([entry(kept, "Kept"), entry(folded, "Folded")]);
        assert!(save(&f.a, change, "", renamed).is_some(), "{part}");

        let mut merged = entry(folded, "Folded");
        merged["mergedInto"] = json!(kept);
        let merge = json!([entry(kept, "Kept"), merged]);
        assert_eq!(save(&f.a, change, "", merge), None, "{part}");

        exchange(&f.a, &f.b);
        assert_eq!(record(&f.a, &f.worker)[part], json!([kept]));
        assert_eq!(record(&f.b, &f.worker)[part], json!([kept]));
        let list = |peer: &Peer| peer.call(list_of, "", None);
        assert_eq!(list(&f.b), list(&f.a), "{part}");
    }
}

/// An Attribute save gets no number, and the Undo of an earlier Worker change still holds on
/// both devices, or keeps what the Attribute save made of the Worker.
#[test]
fn an_attribute_save_is_not_undoable_and_an_earlier_change_stays_safe_to_undo() {
    for (what, retype) in [("a rename", false), ("a change of kind", true)] {
        let f = fixture();
        let shows = |peer: &Peer| {
            let dataset = peer.call("loadDataset", "", None);
            json!([record(peer, &f.worker), dataset["attributes"]])
        };
        let body = json!({ "attributeId": "dept", "value": "d-foh" });
        let chosen = edit(&f.a, "editWorker", &f.worker, body).expect("a number");

        let mut attributes = f.a.call("loadDataset", "", None)["attributes"].clone();
        let dept = attributes
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|one| one["id"] == "dept")
            .unwrap();
        if retype {
            dept["kind"] = json!("tag");
        } else {
            dept["name"] = json!("Area worked");
        }
        let number = save(&f.a, "saveAttributes", "", attributes);
        assert_eq!(number, None, "{what}");
        exchange(&f.a, &f.b);
        let before = shows(&f.a);
        assert_eq!(shows(&f.b), before, "{what}: before");

        // The kind change rewrote the answer, so the Undo leaves it alone.
        assert_eq!(restored(&f.a, chosen), !retype, "{what}");
        let sent = f.a.drain();
        assert_eq!(sent.len(), usize::from(!retype), "{what}: envelopes");
        f.b.receive_all(&sent);
        assert_eq!(shows(&f.a) == before, retype, "{what}");
        assert_eq!(shows(&f.b), shows(&f.a), "{what}: on B");
    }
}
