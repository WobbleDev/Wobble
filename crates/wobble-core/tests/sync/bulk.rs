//! A bulk change is one request: saved for every Worker or for none, sent to Sync as one
//! envelope, and undone for every Worker except those changed since.

use serde_json::{json, Value};

use wobble_core::actions::fixtures::dispatch;
use wobble_core::handle::Response;
use wobble_core::id::RandomId;

use crate::peers::{exchange, request, Peer};
use crate::record::{fixture, patch, record, Fixture};

fn post(peer: &Peer, path: &str, body: Value) -> Response {
    let request = request("POST", path, &peer.ws, Some(body));
    dispatch(&peer.db, &request, &RandomId)
}

fn batch(peer: &Peer, patches: &[Value]) -> Response {
    post(peer, "/api/workers/batch", json!({ "patches": patches }))
}

/// Saves a bulk change and answers the edit's number.
fn saved(peer: &Peer, patches: &[Value]) -> u64 {
    let response = batch(peer, patches);
    assert_eq!(response.status, 200, "{}", response.body);
    let number = response.headers.iter().find(|(n, _)| n == "x-wobble-edit");
    number.expect("the edit's number").1.parse().unwrap()
}

fn undone(peer: &Peer, edit: u64) -> Value {
    let response = post(peer, "/api/undo", json!({ "edit": edit }));
    assert_eq!(response.status, 200, "{}", response.body);
    response.body
}

/// One entry for each Worker, each the same change.
fn each(f: &Fixture, change: &Value) -> [Value; 2] {
    [&f.worker, &f.other].map(|id| {
        let mut entry = change.clone();
        entry["id"] = json!(id);
        entry
    })
}

fn shows(f: &Fixture, peer: &Peer) -> Value {
    json!([record(peer, &f.worker), record(peer, &f.other)])
}

/// Sends what A queued to B, checking that it is one envelope.
fn one_envelope(f: &Fixture, what: &str) {
    let sent = f.a.drain();
    assert_eq!(sent.len(), 1, "{what}: envelopes");
    f.b.receive_all(&sent);
    assert_eq!(f.b.drain().len(), 0, "{what}: sent back");
}

#[test]
fn every_bulk_change_is_one_envelope_and_one_undo() {
    let f = fixture();
    let [tagalog, french] = &f.languages;
    let languages = |ids: &[&String]| json!({ "field": "languages", "value": ids });
    let department = json!({ "attributeId": "dept", "value": "d-foh" });
    let tags = |ids: &[&str]| json!({ "attributeId": "skills", "value": ids });
    let check = |what: &str, change: Value| {
        let before = shows(&f, &f.a);
        let edit = saved(&f.a, &each(&f, &change));
        one_envelope(&f, what);
        assert_eq!(shows(&f, &f.b), shows(&f, &f.a), "{what}: on B");
        assert_ne!(shows(&f, &f.a), before, "{what} changed nothing");

        assert_eq!(undone(&f.a, edit), json!({ "restored": 2, "kept": 0 }));
        assert_eq!(shows(&f, &f.a), before, "{what}: undone on A");
        one_envelope(&f, what);
        assert_eq!(shows(&f, &f.b), before, "{what}: undone on B");
    };
    // Makes the change stay, so the next one has something to take away.
    let keep = |change: Value| {
        saved(&f.a, &each(&f, &change));
        exchange(&f.a, &f.b);
    };

    check(
        "set Assessment",
        json!({ "field": "assessment", "value": "Leader" }),
    );
    check("add a Language", languages(&[tagalog, french]));
    keep(languages(&[tagalog, french]));
    check("remove a Language", languages(&[french]));
    check("set a Category", department);
    check("add Tags", tags(&["s-bar", "s-grill"]));
    keep(tags(&["s-bar", "s-grill"]));
    check("remove a Tag", tags(&["s-grill"]));
    check("clear Tags", tags(&[]));
}

#[test]
fn undo_restores_every_worker_except_one_changed_since() {
    for remote in [false, true] {
        let f = fixture();
        let change = json!({ "field": "assessment", "value": "Leader" });
        let edit = saved(&f.a, &each(&f, &change));
        exchange(&f.a, &f.b);
        let newer = if remote { &f.b } else { &f.a };
        newer.patch(&f.other, "assessment", json!("Hostile"));
        exchange(&f.a, &f.b);
        f.a.drain();

        assert_eq!(undone(&f.a, edit), json!({ "restored": 1, "kept": 1 }));
        one_envelope(&f, "undo");
        for peer in [&f.a, &f.b] {
            assert_eq!(record(peer, &f.worker)["assessment"], "Unassessed");
            assert_eq!(record(peer, &f.other)["assessment"], "Hostile");
        }
    }
}

/// The first Worker's Undo takes one Language link off before it finds that the other cannot
/// be put back, so that half must be taken back too.
#[test]
fn a_worker_who_can_only_be_half_restored_is_left_alone() {
    let f = fixture();
    let [tagalog, french] = &f.languages;
    patch(
        &f.a,
        &f.worker,
        json!({ "field": "languages", "value": [tagalog] }),
    );
    let change = json!({ "field": "languages", "value": [french] });
    let edit = saved(&f.a, &each(&f, &change));
    // Tagalog leaves the Worksite.
    f.a.call(
        "PUT",
        "/api/languages",
        Some(json!([{ "id": french, "name": "French" }])),
    );
    exchange(&f.a, &f.b);

    assert_eq!(undone(&f.a, edit), json!({ "restored": 1, "kept": 1 }));
    one_envelope(&f, "undo");
    for peer in [&f.a, &f.b] {
        assert_eq!(record(peer, &f.worker)["languages"], json!([french]));
        assert_eq!(record(peer, &f.other)["languages"], json!([]));
    }
}

#[test]
fn one_refused_entry_saves_and_sends_nothing() {
    let f = fixture();
    let before = shows(&f, &f.a);
    let good = json!({ "id": f.worker, "field": "assessment", "value": "Leader" });
    let gone = json!({ "id": f.other, "delete": true });
    let refused = [
        (
            404,
            json!({ "id": "nobody", "field": "assessment", "value": "Leader" }),
        ),
        (404, json!({ "id": "nobody", "delete": true })),
        (
            400,
            json!({ "id": f.other, "field": "assessment", "value": "leader" }),
        ),
        (400, json!({ "field": "assessment", "value": "Leader" })),
    ];
    for (status, bad) in refused {
        for patches in [[good.clone(), bad.clone()], [gone.clone(), bad.clone()]] {
            assert_eq!(batch(&f.a, &patches).status, status, "{bad}");
            assert_eq!(shows(&f, &f.a), before, "{bad}");
            assert_eq!(f.a.drain().len(), 0, "{bad}");
        }
    }
    assert_eq!(post(&f.a, "/api/workers/batch", json!({})).status, 400);
}

#[test]
fn a_bulk_delete_is_one_envelope() {
    let f = fixture();
    patch(
        &f.a,
        &f.worker,
        json!({ "field": "relationships", "action": "add", "value": { "id": f.other } }),
    );
    exchange(&f.a, &f.b);

    let before = shows(&f, &f.a);
    let edit = saved(&f.a, &each(&f, &json!({ "delete": true })));
    one_envelope(&f, "delete");
    for peer in [&f.a, &f.b] {
        let dataset = peer.call("GET", "/api/dataset", None);
        assert_eq!(dataset["workers"], json!([]));
    }

    // The page offers no Undo yet. The first one deleted took the Relationship along, so the
    // last one deleted has to come back first.
    assert_eq!(undone(&f.a, edit), json!({ "restored": 2, "kept": 0 }));
    one_envelope(&f, "undo");
    for peer in [&f.a, &f.b] {
        assert_eq!(shows(&f, peer), before);
    }
}

/// Gives both Workers something of every kind, and ties them to each other.
fn fill(f: &Fixture) {
    let [pay, _] = &f.agitations;
    let [tagalog, _] = &f.languages;
    let changes = [
        json!({ "field": "assessment", "value": "Leader" }),
        json!({ "attributeId": "dept", "value": "d-foh" }),
        json!({ "attributeId": "skills", "value": ["s-bar"] }),
        json!({ "field": "languages", "value": [tagalog] }),
        json!({ "field": "agitations", "action": "assign", "value": { "id": pay } }),
        json!({ "field": "notes", "action": "add", "value": { "text": "Asked about the rota" } }),
    ];
    for change in changes {
        for id in [&f.worker, &f.other] {
            patch(&f.a, id, change.clone());
        }
    }
    patch(
        &f.a,
        &f.worker,
        json!({ "field": "relationships", "action": "add", "value": { "id": f.other } }),
    );
    exchange(&f.a, &f.b);
}

#[test]
fn undo_of_a_delete_restores_everything_on_both_devices() {
    let f = fixture();
    fill(&f);
    let before = shows(&f, &f.a);

    let path = format!("/api/workers/{}", f.worker);
    let response = dispatch(&f.a.db, &request("DELETE", &path, &f.a.ws, None), &RandomId);
    let number = response.headers.iter().find(|(n, _)| n == "x-wobble-edit");
    let edit = number.expect("the edit's number").1.parse().unwrap();
    one_envelope(&f, "delete");
    assert_eq!(undone(&f.a, edit), json!({ "restored": 1, "kept": 0 }));
    one_envelope(&f, "undo of a delete");
    for peer in [&f.a, &f.b] {
        assert_eq!(shows(&f, peer), before);
    }

    // Both at once, with the Relationship between them.
    let edit = saved(&f.a, &each(&f, &json!({ "delete": true })));
    one_envelope(&f, "bulk delete");
    assert_eq!(undone(&f.a, edit), json!({ "restored": 2, "kept": 0 }));
    one_envelope(&f, "undo of a bulk delete");
    for peer in [&f.a, &f.b] {
        assert_eq!(shows(&f, peer), before);
    }
}

#[test]
fn undo_of_a_delete_keeps_an_edit_the_other_device_had_made() {
    let f = fixture();
    fill(&f);
    f.b.patch(&f.worker, "name", json!("Ada Renamed"));

    let edit = saved(&f.a, &[json!({ "id": f.worker, "delete": true })]);
    exchange(&f.a, &f.b);
    assert_eq!(undone(&f.a, edit), json!({ "restored": 1, "kept": 0 }));
    exchange(&f.a, &f.b);
    for peer in [&f.a, &f.b] {
        assert_eq!(record(peer, &f.worker)["name"], "Ada Renamed");
    }
}

/// Only the Worker who cannot come back stays deleted, whichever of the two was deleted first.
#[test]
fn a_worker_tied_to_one_who_cannot_be_restored_still_comes_back() {
    for blocked_first in [true, false] {
        let f = fixture();
        fill(&f);
        let [_, breaks] = &f.agitations;
        patch(
            &f.a,
            &f.other,
            json!({ "field": "agitations", "action": "assign", "value": { "id": breaks } }),
        );
        let mut patches = each(&f, &json!({ "delete": true }));
        if blocked_first {
            patches.reverse();
        }
        let edit = saved(&f.a, &patches);
        exchange(&f.a, &f.b);
        // The Agitation that only the other Worker held leaves the Worksite.
        let mut left = f.b.call("GET", "/api/dataset", None)["agitations"].clone();
        left.as_array_mut()
            .unwrap()
            .retain(|entry| entry["id"] != json!(breaks));
        f.b.call("PUT", "/api/agitations", Some(left));
        exchange(&f.a, &f.b);

        assert_eq!(undone(&f.a, edit), json!({ "restored": 1, "kept": 1 }));
        one_envelope(&f, "undo");
        for peer in [&f.a, &f.b] {
            let back = record(peer, &f.worker);
            assert_eq!(back["assessment"], "Leader");
            assert_eq!(back["relationships"], json!([]));
            let dataset = peer.call("GET", "/api/dataset", None);
            assert_eq!(dataset["workers"].as_array().unwrap().len(), 1);
        }
    }
}
