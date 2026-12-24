//! A merge of two Workers reaches the other device as one envelope, and so does its Undo, which
//! is refused once either device has changed one of the two.

use serde_json::{json, Value};

use crate::peers::{exchange, Peer};
use crate::record::{fixture, patch, record, Fixture};
use crate::record_workers::{call, kept, number, one_envelope, restored, undo};

/// A kept Worker, a duplicate that holds everything a merge moves, and a third they know.
struct Duplicates {
    a: Peer,
    b: Peer,
    keep: String,
    fold: String,
    third: String,
}

fn duplicates() -> Duplicates {
    let Fixture {
        a,
        b,
        worker: keep,
        other: fold,
        agitations,
        languages,
    } = fixture();
    let third = a.add_worker("Cy Example");
    for body in [
        json!({ "attributeId": "skills", "value": ["s-grill"] }),
        json!({ "field": "agitations", "action": "assign", "value": { "id": agitations[0] } }),
        json!({ "field": "languages", "value": [languages[0]] }),
        json!({ "field": "phone", "value": "555-010-0100" }),
        json!({ "field": "relationships", "action": "add", "value": { "id": third } }),
        json!({ "field": "relationships", "action": "add", "value": { "id": keep } }),
        // Older than the kept Worker's Note, and merged after it.
        json!({ "field": "notes", "action": "add", "value": { "text": "First" } }),
    ] {
        patch(&a, &fold, body);
    }
    std::thread::sleep(std::time::Duration::from_millis(5));
    for body in [
        json!({ "attributeId": "skills", "value": ["s-bar"] }),
        json!({ "field": "notes", "action": "add", "value": { "text": "Second" } }),
    ] {
        patch(&a, &keep, body);
    }
    exchange(&a, &b);
    Duplicates {
        a,
        b,
        keep,
        fold,
        third,
    }
}

/// Merges `fold` into `keep`, taking the kept Worker's side of every conflict, and answers the
/// edit's number.
fn merge(peer: &Peer, keep: &str, fold: &str) -> u64 {
    let pair = json!({ "survivorId": keep, "absorbedId": fold });
    let preview = peer.call("POST", "/api/worker-merge/preview", Some(pair));
    let survivor = |conflicts: &Value, key: &str| -> Value {
        let conflicts = conflicts.as_array().unwrap().iter();
        conflicts
            .map(|c| (c[key].as_str().unwrap().to_owned(), json!("survivor")))
            .collect::<serde_json::Map<_, _>>()
            .into()
    };
    let body = json!({
        "survivorId": keep, "absorbedId": fold, "readSet": preview["readSet"],
        "decisions": {
            "scalars": survivor(&preview["scalarConflicts"], "field"),
            "attributes": survivor(&preview["attributeConflicts"], "attributeId"),
        },
    });
    number(&call(peer, "POST", "/api/worker-merge", Some(body)))
}

/// Every Worker a device shows, by id.
fn shown(peer: &Peer) -> Vec<(String, Value)> {
    let dataset = peer.call("GET", "/api/dataset", None);
    let mut ids: Vec<String> = dataset["workers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|worker| worker["id"].as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    ids.into_iter()
        .map(|id| (id.clone(), record(peer, &id)))
        .collect()
}

/// Sends everything both ways until neither has more to say.
fn settle(a: &Peer, b: &Peer) {
    exchange(a, b);
    exchange(a, b);
}

#[test]
fn a_merge_and_its_undo_each_reach_the_other_device_in_one_envelope() {
    let d = duplicates();
    let before = shown(&d.a);

    let merged = merge(&d.a, &d.keep, &d.fold);
    one_envelope(&d.a, &d.b, "a merge");
    assert_eq!(shown(&d.b), shown(&d.a));
    assert_eq!(shown(&d.b).len(), 2);
    // Merged, not deleted: another device's edits to the duplicate are still its own.
    let held = d.b.crdt().extract_raw_worker(&d.fold).unwrap();
    assert!(!held.deleted);
    assert_eq!(held.merged_into.as_deref(), Some(d.keep.as_str()));

    assert_eq!(undo(&d.a, merged), restored());
    one_envelope(&d.a, &d.b, "its Undo");
    assert_eq!(shown(&d.a), before);
    assert_eq!(shown(&d.b), before);
}

#[test]
fn undo_stays_after_an_unrelated_change_arrives() {
    for heard_of_the_merge in [true, false] {
        let d = duplicates();
        let merged = merge(&d.a, &d.keep, &d.fold);
        if heard_of_the_merge {
            exchange(&d.a, &d.b);
        }
        d.b.patch(&d.third, "email", json!("cy@example.test"));
        // A new Worker makes the other device's whole Worksite be stored again.
        d.b.add_worker("Di Example");
        settle(&d.a, &d.b);

        assert_eq!(undo(&d.a, merged), restored(), "{heard_of_the_merge}");
        settle(&d.a, &d.b);
        assert_eq!(shown(&d.a), shown(&d.b), "{heard_of_the_merge}");
        assert_eq!(shown(&d.a).len(), 4);
        assert_eq!(record(&d.b, &d.third)["email"], "cy@example.test");
        assert_eq!(record(&d.b, &d.fold)["phone"], "(555) 010-0100");
    }
}

#[test]
fn undo_is_refused_once_the_other_device_changed_either_worker() {
    for change in [
        "the kept Worker, after the merge",
        "the kept Worker, before hearing of it",
        "a Relationship of the duplicate",
        "the duplicate is deleted",
        "the duplicate is merged elsewhere",
    ] {
        let d = duplicates();
        let fourth = d.a.add_worker("Di Example");
        exchange(&d.a, &d.b);
        let merged = merge(&d.a, &d.keep, &d.fold);
        match change {
            "the kept Worker, after the merge" => {
                exchange(&d.a, &d.b);
                d.b.patch(&d.keep, "email", json!("ada@example.test"));
            }
            "the kept Worker, before hearing of it" => {
                d.b.patch(&d.keep, "email", json!("ada@example.test"));
            }
            "a Relationship of the duplicate" => patch(
                &d.b,
                &d.fold,
                json!({ "field": "relationships", "action": "add", "value": { "id": fourth } }),
            ),
            "the duplicate is deleted" => {
                d.b.call("DELETE", &format!("/api/workers/{}", d.fold), None);
            }
            _ => {
                merge(&d.b, &fourth, &d.fold);
            }
        }
        settle(&d.a, &d.b);
        let before = shown(&d.a);

        assert_eq!(undo(&d.a, merged), kept(), "{change}");
        assert_eq!(d.a.drain().len(), 0, "{change}: sent");
        assert_eq!(shown(&d.a), before, "{change}");
    }
}

#[test]
fn undo_keeps_an_edit_to_the_duplicate_that_the_merging_device_never_saw() {
    let d = duplicates();
    let merged = merge(&d.a, &d.keep, &d.fold);
    d.b.patch(&d.fold, "email", json!("dup@example.test"));
    settle(&d.a, &d.b);

    assert_eq!(undo(&d.a, merged), restored());
    settle(&d.a, &d.b);
    assert_eq!(shown(&d.a), shown(&d.b));
    assert_eq!(record(&d.a, &d.fold)["email"], "dup@example.test");
}

#[test]
fn undo_after_both_devices_merged_the_same_two_workers_leaves_the_devices_agreeing() {
    for opposite in [false, true] {
        let d = duplicates();
        let on_a = merge(&d.a, &d.keep, &d.fold);
        let on_b = if opposite {
            merge(&d.b, &d.fold, &d.keep)
        } else {
            merge(&d.b, &d.keep, &d.fold)
        };
        settle(&d.a, &d.b);

        let first = undo(&d.a, on_a);
        settle(&d.a, &d.b);
        undo(&d.b, on_b);
        settle(&d.a, &d.b);

        assert_eq!(shown(&d.a), shown(&d.b), "opposite: {opposite}");
        let workers = shown(&d.a).len();
        if first == restored() {
            assert_eq!(workers, 3, "opposite: {opposite}");
        } else {
            assert!(workers >= 2, "opposite: {opposite}");
        }
    }
}

/// The duplicate had only a name, so only the Sync document says where else it went.
#[test]
fn undo_does_not_take_back_another_devices_merge_of_the_same_duplicate() {
    let Fixture {
        a,
        b,
        worker: keep,
        other: elsewhere,
        ..
    } = fixture();
    let fold = a.add_worker("Ada Exmple");
    exchange(&a, &b);
    let merged = merge(&a, &keep, &fold);
    // Later by the document's clock, so this merge is the one that holds.
    for name in ["Bea One", "Bea Two", "Bea Three"] {
        b.patch(&elsewhere, "name", json!(name));
    }
    merge(&b, &elsewhere, &fold);
    settle(&a, &b);
    let held = a.crdt().extract_raw_worker(&fold).unwrap();
    assert_eq!(held.merged_into.as_deref(), Some(elsewhere.as_str()));

    assert_eq!(undo(&a, merged), kept());
    assert_eq!(a.drain().len(), 0);
}
