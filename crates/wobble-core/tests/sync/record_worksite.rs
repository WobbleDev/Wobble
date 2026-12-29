//! Saved views and a Worksite's name and committee goal are sent to Sync from the record of
//! what changed: one envelope with only the changed parts, or nothing at all.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use wobble_core::actions::fixtures::dispatch;
use wobble_core::id::RandomId;

use crate::peers::{exchange, pair_after, request, Peer};

fn snapshot(hidden: &[&str]) -> Value {
    json!({
        "version": 1,
        "kind": "workers",
        "workers": {
            "filters": {
                "population": { "answers": {}, "exactAnswers": {}, "missing": [] },
                "agitations": [],
                "languages": [],
                "assessments": []
            },
            "sort": [{ "column": "name", "descending": false }],
            "hiddenColumns": hidden,
            "order": []
        }
    })
}

/// The saved views and the Worksite as a device shows them.
fn shown(peer: &Peer) -> Value {
    json!([
        peer.call("listViews", "", None)["views"],
        peer.call("activeWorksite", "", None)["worksite"],
    ])
}

fn save_view(peer: &Peer, name: &str) -> String {
    let body = json!({ "name": name, "snapshot": snapshot(&[]) });
    let saved = peer.call("createView", "", Some(body));
    saved["view"]["id"].as_str().unwrap().to_owned()
}

/// Makes one edit on A, and checks that B gets it as one envelope and sends nothing back.
fn reaches_b_once(a: &Peer, b: &Peer, action: &str, id: &str, body: Option<Value>) {
    let what = format!("{action} {id} {body:?}");
    let before = shown(a);
    a.call(action, id, body);
    assert_ne!(shown(a), before, "{what} changed nothing");

    let sent = a.drain();
    assert_eq!(sent.len(), 1, "{what}: envelopes");
    b.receive_all(&sent);
    assert_eq!(shown(b), shown(a), "{what}");
    assert_eq!(b.drain().len(), 0, "{what}: sent back");
}

#[test]
fn every_change_to_a_view_or_the_worksite_reaches_the_other_device_in_one_envelope() {
    let (a, b) = pair_after(|_| {});
    let edit =
        |action: &str, id: &str, body: Option<Value>| reaches_b_once(&a, &b, action, id, body);

    let body = json!({ "name": "Mornings", "snapshot": snapshot(&[]) });
    edit("createView", "", Some(body));
    let id = shown(&a)[0][0]["id"].as_str().unwrap().to_owned();
    let view = id;
    edit("changeView", &view, Some(json!({ "name": "Evenings" })));
    edit(
        "changeView",
        &view,
        Some(json!({ "snapshot": snapshot(&["email"]) })),
    );
    let both = json!({ "name": "Nights", "snapshot": snapshot(&["phone"]) });
    edit("changeView", &view, Some(both));
    edit("deleteView", &view, None);

    edit(
        "changeWorksite",
        "",
        Some(json!({ "name": "Example Works" })),
    );
    edit("changeWorksite", "", Some(json!({ "committeeGoal": 12 })));
    let both = json!({ "name": "Example Depot", "committeeGoal": 20 });
    edit("changeWorksite", "", Some(both));

    a.call(
        "changeWorksite",
        "",
        Some(json!({ "name": "Example Depot" })),
    );
    assert_eq!(a.drain().len(), 0, "the name it already has");
}

#[test]
fn two_devices_that_change_different_parts_offline_both_keep_their_change() {
    for b_first in [false, true] {
        let mut view = String::new();
        let (a, b) = pair_after(|a| view = save_view(a, "Mornings"));
        a.call("changeView", &view, Some(json!({ "name": "Evenings" })));
        a.call(
            "changeWorksite",
            "",
            Some(json!({ "name": "Example Works" })),
        );
        let changed = json!({ "snapshot": snapshot(&["email"]) });
        b.call("changeView", &view, Some(changed));
        b.call("changeWorksite", "", Some(json!({ "committeeGoal": 12 })));

        if b_first {
            let (from_a, from_b) = (a.drain(), b.drain());
            a.receive_all(&from_b);
            b.receive_all(&from_a);
        } else {
            exchange(&a, &b);
        }

        let merged = shown(&a);
        assert_eq!(shown(&b), merged, "b_first={b_first}");
        assert_eq!(merged[0][0]["name"], "Evenings");
        assert_eq!(
            merged[0][0]["snapshot"]["workers"]["hiddenColumns"],
            json!(["email"])
        );
        assert_eq!(merged[1]["name"], "Example Works");
        assert_eq!(merged[1]["committeeGoal"], 12);
    }
}

/// Telling Sync fails after the rows were written.
#[test]
fn a_change_that_cannot_be_sent_is_not_saved() {
    let mut view = String::new();
    let (a, _b) = pair_after(|a| view = save_view(a, "Mornings"));
    let before = shown(&a);
    a.db.conn()
        .execute_batch(
            "CREATE TEMP TRIGGER refuse BEFORE INSERT ON sync_outbox \
             BEGIN SELECT RAISE(ABORT, 'refused'); END",
        )
        .unwrap();

    let new = json!({ "name": "Nights", "snapshot": snapshot(&[]) });
    for (action, id, body) in [
        ("createView", "", Some(new)),
        (
            "changeView",
            view.as_str(),
            Some(json!({ "name": "Evenings" })),
        ),
        ("deleteView", view.as_str(), None),
        (
            "changeWorksite",
            "",
            Some(json!({ "name": "Example Works", "committeeGoal": 12 })),
        ),
    ] {
        let response = dispatch(&a.db, &request(action, id, &a.ws, body), &RandomId);
        assert_eq!(response.status, 500, "{action} {id}");
        assert_eq!(shown(&a), before, "{action} {id}");
        assert_eq!(a.drain().len(), 0, "{action} {id}");
    }
}

#[test]
fn a_worksite_name_change_from_another_device_does_not_rewrite_workers() {
    let (a, b) = pair_after(|a| {
        for (name, email) in [
            ("Ana Example", "ana@example.test"),
            ("Ben Example", "ben@example.test"),
            ("Cam Example", "cam@example.test"),
            ("Dee Example", "dee@example.test"),
        ] {
            let id = a.add_worker(name);
            a.patch(&id, "email", json!(email));
        }
    });

    b.db.conn()
        .execute_batch(
            "CREATE TEMP TABLE test_worker_writes (id TEXT NOT NULL);
             CREATE TEMP TRIGGER test_worker_insert AFTER INSERT ON main.workers
             BEGIN INSERT INTO test_worker_writes (id) VALUES (NEW.id); END;
             CREATE TEMP TRIGGER test_worker_update AFTER UPDATE ON main.workers
             BEGIN INSERT INTO test_worker_writes (id) VALUES (NEW.id); END;
             CREATE TEMP TRIGGER test_worker_delete AFTER DELETE ON main.workers
             BEGIN INSERT INTO test_worker_writes (id) VALUES (OLD.id); END;",
        )
        .unwrap();

    a.call(
        "changeWorksite",
        "",
        Some(json!({ "name": "Example Depot" })),
    );
    let sent = a.drain();
    assert_eq!(sent.len(), 1, "expected one envelope for Worksite rename");
    b.receive(&sent[0]).unwrap();
    assert_eq!(shown(&b)[1]["name"], "Example Depot");

    let written: BTreeSet<String> =
        b.db.conn()
            .prepare("SELECT id FROM temp.test_worker_writes")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<BTreeSet<_>>>()
            .unwrap();

    assert!(
        written.is_empty(),
        "Worksite name change from another device rewrote Workers: {written:?}"
    );
}

/// What a device calls the entries of a list, by id.
fn names(peer: &Peer, list: &str) -> BTreeMap<String, String> {
    let all = match list {
        "views" => peer.call("listViews", "", None),
        _ => peer.call("loadDataset", "", None),
    };
    let word = if list == "agitations" { "text" } else { "name" };
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    all[list]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| (text(&one["id"]), text(&one[word])))
        .collect()
}

/// Saves the list as this device shows it, with `change` made to it.
fn save_list(peer: &Peer, list: &str, change: impl FnOnce(&mut Vec<Value>)) {
    let mut all = peer.call("loadDataset", "", None)[list].take();
    change(all.as_array_mut().unwrap());
    let action = match list {
        "agitations" => "saveAgitations",
        "languages" => "saveLanguages",
        _ => "saveAttributes",
    };
    peer.call(action, "", Some(all));
}

fn add_named(peer: &Peer, list: &str, id: &str, name: &str) {
    match list {
        "views" => drop(save_view(peer, name)),
        "attributes" => save_list(peer, list, |all| {
            all.push(json!({ "id": id, "name": name, "kind": "category", "options": [] }));
        }),
        _ => {
            let (action, word) = match list {
                "agitations" => ("addAgitation", "text"),
                _ => ("addLanguage", "name"),
            };
            peer.call(action, "", Some(json!({ word: name })));
        }
    }
}

/// Each device named a new entry alike before hearing of the other, so both show the second one
/// as "Mornings (2)". Nobody renamed that one, so it keeps the name once the first one is gone.
#[test]
fn an_entry_named_like_a_removed_or_renamed_one_keeps_the_name_both_devices_show() {
    for list in ["views", "agitations", "languages", "attributes"] {
        for removed in [true, false] {
            let what = format!("{list}, removed={removed}");
            let (a, b) = pair_after(|_| {});
            add_named(&a, list, "from-a", "Mornings");
            add_named(&b, list, "from-b", "Mornings");
            exchange(&a, &b);
            let before = names(&a, list);
            let called = |name: &str| before.iter().find(|(_, n)| *n == name).unwrap().0;
            let (first, second) = (called("Mornings"), called("Mornings (2)"));

            match (list, removed) {
                ("views", true) => drop(a.call("deleteView", first, None)),
                ("views", false) => {
                    a.call("changeView", first, Some(json!({ "name": "Evenings" })));
                }
                (_, true) => save_list(&a, list, |all| all.retain(|one| one["id"] != **first)),
                (_, false) => save_list(&a, list, |all| {
                    let one = all.iter_mut().find(|one| one["id"] == **first).unwrap();
                    let word = if list == "agitations" { "text" } else { "name" };
                    one[word] = json!("Evenings");
                }),
            }
            exchange(&a, &b);

            assert_eq!(names(&a, list)[second], "Mornings (2)", "{what}: A");
            assert_eq!(names(&b, list), names(&a, list), "{what}");
        }
    }
}
