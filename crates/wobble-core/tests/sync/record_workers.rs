//! A new, deleted or imported Worker reaches the other device as one envelope. Undo of a new
//! Worker is refused once either device has given them anything, and Undo of a deleted one
//! brings back what the Sync document holds.

use serde_json::{json, Value};

use wobble_core::actions::fixtures::dispatch;
use wobble_core::handle::Response;
use wobble_core::id::RandomId;

use crate::peers::{exchange, request, Peer};
use crate::record::{fixture, patch, record, Fixture};

pub(crate) fn call(peer: &Peer, method: &str, path: &str, body: Option<Value>) -> Response {
    let response = dispatch(&peer.db, &request(method, path, &peer.ws, body), &RandomId);
    assert!(response.status < 300, "{path}: {}", response.body);
    response
}

pub(crate) fn number(response: &Response) -> u64 {
    let found = response
        .headers
        .iter()
        .find(|(name, _)| name == "x-wobble-edit");
    found.expect("an edit number").1.parse().unwrap()
}

/// Adds a Worker with these answers, and answers their id and the edit's number.
fn create(peer: &Peer, name: &str, answers: Value) -> (String, u64) {
    let body = json!({
        "name": name, "email": "", "phone": "", "assessment": "Unassessed",
        "attributes": answers, "agitations": [], "languages": [], "relationships": [], "notes": [],
    });
    let response = call(peer, "POST", "/api/workers", Some(body));
    let id = response.body["worker"]["id"].as_str().unwrap().to_owned();
    (id, number(&response))
}

fn unanswered() -> Value {
    json!({ "dept": "", "skills": [] })
}

fn delete(peer: &Peer, worker: &str) -> u64 {
    let path = format!("/api/workers/{worker}");
    number(&call(peer, "DELETE", &path, None))
}

pub(crate) fn undo(peer: &Peer, edit: u64) -> Value {
    call(peer, "POST", "/api/undo", Some(json!({ "edit": edit }))).body
}

pub(crate) fn restored() -> Value {
    json!({ "restored": 1, "kept": 0 })
}

pub(crate) fn kept() -> Value {
    json!({ "restored": 0, "kept": 1 })
}

fn names(peer: &Peer) -> Vec<String> {
    let dataset = peer.call("GET", "/api/dataset", None);
    let workers = dataset["workers"].as_array().unwrap().iter();
    let mut names: Vec<String> = workers
        .map(|worker| worker["name"].as_str().unwrap().to_owned())
        .collect();
    names.sort();
    names
}

/// Sends what A queued, which has to be one envelope, to B.
pub(crate) fn one_envelope(a: &Peer, b: &Peer, what: &str) {
    let sent = a.drain();
    assert_eq!(sent.len(), 1, "{what}: envelopes");
    b.receive_all(&sent);
    assert_eq!(b.drain().len(), 0, "{what}: sent back");
}

#[test]
fn a_new_a_deleted_and_an_imported_worker_each_reach_the_other_device_in_one_envelope() {
    let f = fixture();

    let answers = json!({ "dept": "d-foh", "skills": ["s-grill", "s-bar"] });
    let (cam, _) = create(&f.a, "Cam Example", answers);
    one_envelope(&f.a, &f.b, "a new Worker");
    assert_eq!(record(&f.b, &cam), record(&f.a, &cam));

    patch(
        &f.a,
        &f.worker,
        json!({ "field": "relationships", "action": "add", "value": { "id": f.other } }),
    );
    exchange(&f.a, &f.b);
    delete(&f.a, &f.worker);
    one_envelope(&f.a, &f.b, "a deleted Worker");
    assert_eq!(names(&f.a), ["Bea Example", "Cam Example"]);
    assert_eq!(names(&f.b), ["Bea Example", "Cam Example"]);
    assert_eq!(record(&f.b, &f.other)["relationships"], json!([]));

    let contacts = json!([{ "name": "Dee Example" }, { "name": "Eli Example" }]);
    call(
        &f.a,
        "POST",
        "/api/workers",
        Some(json!({ "contacts": contacts })),
    );
    one_envelope(&f.a, &f.b, "an import");
    let all = ["Bea Example", "Cam Example", "Dee Example", "Eli Example"];
    assert_eq!(names(&f.a), all);
    assert_eq!(names(&f.b), all);
}

#[test]
fn undo_of_a_new_worker_removes_them_from_both_devices() {
    for b_heard in [true, false] {
        let f = fixture();
        let (_, added) = create(&f.a, "Cam Example", unanswered());
        let creation = f.a.drain();
        if b_heard {
            f.b.receive_all(&creation);
        }

        assert_eq!(undo(&f.a, added), restored(), "B heard: {b_heard}");

        if !b_heard {
            f.b.receive_all(&creation);
        }
        one_envelope(&f.a, &f.b, "the Undo");
        assert_eq!(names(&f.a), ["Ada Example", "Bea Example"]);
        assert_eq!(names(&f.b), ["Ada Example", "Bea Example"], "{b_heard}");
    }
}

/// What the other device does elsewhere rewrites this device's rows, which is no change to the
/// new Worker.
#[test]
fn a_change_to_someone_else_does_not_stop_the_undo_of_a_new_worker() {
    let f = fixture();
    let answers = json!({ "dept": "d-foh", "skills": ["s-grill", "s-bar"] });
    let (_, added) = create(&f.a, "Cam Example", answers);
    exchange(&f.a, &f.b);

    f.b.call("POST", "/api/agitations", Some(json!({ "text": "Heat" })));
    f.b.add_worker("Dee Example");
    exchange(&f.a, &f.b);

    assert_eq!(undo(&f.a, added), restored());
}

/// What one device gives a Worker.
type Gives = (&'static str, fn(&Fixture, &str) -> Value);

#[test]
fn undo_of_a_new_worker_is_refused_once_the_other_device_has_given_them_something() {
    let changes: [Gives; 6] = [
        (
            "a name",
            |_, _| json!({ "field": "name", "value": "Cam Renamed" }),
        ),
        (
            "a note",
            |_, _| json!({ "field": "notes", "action": "add", "value": { "text": "From B" } }),
        ),
        (
            "an answer",
            |_, _| json!({ "attributeId": "dept", "value": "d-foh" }),
        ),
        (
            "an agitation",
            |f, _| json!({ "field": "agitations", "action": "assign", "value": { "id": f.agitations[0] } }),
        ),
        (
            "a language",
            |f, _| json!({ "field": "languages", "value": [f.languages[0]] }),
        ),
        (
            "a relationship",
            |f, _| json!({ "field": "relationships", "action": "add", "value": { "id": f.worker } }),
        ),
    ];
    for (what, change) in changes {
        let f = fixture();
        let (cam, added) = create(&f.a, "Cam Example", unanswered());
        exchange(&f.a, &f.b);
        patch(&f.b, &cam, change(&f, &cam));
        exchange(&f.a, &f.b);
        let held = record(&f.b, &cam);

        assert_eq!(undo(&f.a, added), kept(), "{what}");

        assert_eq!(f.a.drain().len(), 0, "{what}: sent");
        assert_eq!(record(&f.a, &cam), held, "{what}: on A");
        assert_eq!(record(&f.b, &cam), held, "{what}: on B");
    }
}

/// Gives Ada one of everything a Worker can hold.
fn filled(f: &Fixture) {
    for body in [
        json!({ "field": "email", "value": "ada@example.test" }),
        json!({ "field": "notes", "action": "add", "value": { "text": "Asked about the rota" } }),
        json!({ "attributeId": "dept", "value": "d-foh" }),
        json!({ "attributeId": "skills", "value": ["s-bar"] }),
        json!({ "field": "agitations", "value": [f.agitations[0]] }),
        json!({ "field": "languages", "value": [f.languages[0]] }),
        json!({ "field": "relationships", "action": "add", "value": { "id": f.other } }),
    ] {
        patch(&f.a, &f.worker, body);
    }
    exchange(&f.a, &f.b);
}

#[test]
fn undo_of_a_delete_brings_back_everything_the_worker_held() {
    let f = fixture();
    filled(&f);
    let held = record(&f.a, &f.worker);
    let other = record(&f.a, &f.other);

    let deleted = delete(&f.a, &f.worker);
    one_envelope(&f.a, &f.b, "the delete");
    assert_eq!(undo(&f.a, deleted), restored());
    one_envelope(&f.a, &f.b, "the Undo");

    for peer in [&f.a, &f.b] {
        assert_eq!(record(peer, &f.worker), held);
        assert_eq!(record(peer, &f.other), other);
    }
}

#[test]
fn undo_of_a_delete_keeps_an_edit_the_deleting_device_never_saw() {
    // B's edit arrives at A either before the Undo or after it. A Relationship is stored once,
    // under whichever id sorts first, and ids are random: deleting each of its two Workers in
    // turn, picked by that order, covers both ends every time.
    let cases = [(true, 0), (true, 1), (false, 0), (false, 1)];
    for (before_the_undo, end) in cases {
        let f = fixture();
        filled(&f);

        patch(
            &f.b,
            &f.worker,
            json!({ "field": "phone", "value": "555-010-0107" }),
        );
        patch(
            &f.b,
            &f.worker,
            json!({ "field": "languages", "value": [] }),
        );
        patch(
            &f.b,
            &f.worker,
            json!({ "field": "agitations", "action": "assign", "value": { "id": f.agitations[1] } }),
        );
        patch(
            &f.b,
            &f.worker,
            json!({ "field": "relationships", "action": "remove", "value": { "id": f.other } }),
        );
        let held = record(&f.b, &f.worker);
        let other = record(&f.b, &f.other);
        let from_b = f.b.drain();

        let mut ends = [&f.worker, &f.other];
        ends.sort();
        let deleted = delete(&f.a, ends[end]);
        let delete_sent = f.a.drain();
        if before_the_undo {
            f.a.receive_all(&from_b);
        }
        assert_eq!(undo(&f.a, deleted), restored());
        if !before_the_undo {
            f.a.receive_all(&from_b);
        }
        f.b.receive_all(&delete_sent);
        exchange(&f.a, &f.b);

        for peer in [&f.a, &f.b] {
            let case = (before_the_undo, end);
            assert_eq!(record(peer, &f.worker), held, "{case:?}");
            assert_eq!(record(peer, &f.other), other, "{case:?}");
        }
    }
}

#[test]
fn undo_of_a_new_worker_the_other_device_deleted_says_it_was_kept() {
    let f = fixture();
    let (cam, added) = create(&f.a, "Cam Example", unanswered());
    exchange(&f.a, &f.b);
    delete(&f.b, &cam);
    exchange(&f.a, &f.b);

    assert_eq!(undo(&f.a, added), kept());
}

#[test]
fn undo_of_an_added_agitation_merged_on_the_other_device_says_it_was_kept() {
    let f = fixture();
    let [pay, _] = &f.agitations;
    let body = json!({ "text": "Heat" });
    let response = call(&f.a, "POST", "/api/agitations", Some(body));
    let added = number(&response);
    let heat = response.body["agitation"]["id"].clone();
    exchange(&f.a, &f.b);
    f.b.call(
        "PUT",
        "/api/agitations",
        Some(json!([
            { "id": pay, "text": "Pay" },
            { "id": f.agitations[1], "text": "Breaks" },
            { "id": heat, "text": "Heat", "mergedInto": pay },
        ])),
    );
    exchange(&f.a, &f.b);

    assert_eq!(undo(&f.a, added), kept());
    assert_eq!(f.a.drain().len(), 0);
}

/// Nothing of the older Worker is left but the merge, so the new one is stored as it was added.
#[test]
fn undo_of_a_new_worker_is_refused_once_the_other_device_merged_someone_into_them() {
    let f = fixture();
    let (ada, added) = create(&f.a, "Ada Example", unanswered());
    exchange(&f.a, &f.b);
    let pair = json!({ "survivorId": ada, "absorbedId": f.worker });
    let preview = f.b.call("POST", "/api/worker-merge/preview", Some(pair));
    let merge = json!({
        "survivorId": ada, "absorbedId": f.worker, "readSet": preview["readSet"],
        "decisions": { "scalars": {}, "attributes": {} },
    });
    f.b.call("POST", "/api/worker-merge", Some(merge));
    exchange(&f.a, &f.b);

    assert_eq!(undo(&f.a, added), kept());
    assert_eq!(f.a.drain().len(), 0);
    assert_eq!(names(&f.a), ["Ada Example", "Bea Example"]);
}
