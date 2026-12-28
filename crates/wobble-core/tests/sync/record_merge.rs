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
    merge_taking(peer, keep, fold, "")
}

/// The same, taking the duplicate's side of the `absorbed` field.
fn merge_taking(peer: &Peer, keep: &str, fold: &str, absorbed: &str) -> u64 {
    let pair = json!({ "survivorId": keep, "absorbedId": fold });
    let preview = peer.call("previewMerge", "", Some(pair));
    let sides = |conflicts: &Value, key: &str| -> Value {
        let conflicts = conflicts.as_array().unwrap().iter();
        conflicts
            .map(|c| c[key].as_str().unwrap().to_owned())
            .map(|name| {
                let side = if name == absorbed {
                    "absorbed"
                } else {
                    "survivor"
                };
                (name, json!(side))
            })
            .collect::<serde_json::Map<_, _>>()
            .into()
    };
    let body = json!({
        "survivorId": keep, "absorbedId": fold, "readSet": preview["readSet"],
        "decisions": {
            "scalars": sides(&preview["scalarConflicts"], "field"),
            "attributes": sides(&preview["attributeConflicts"], "attributeId"),
        },
    });
    number(&call(peer, "mergeWorkers", "", Some(body)))
}

/// Every Worker a device shows, by id.
fn shown(peer: &Peer) -> Vec<(String, Value)> {
    let dataset = peer.call("loadDataset", "", None);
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

/// The document still names the duplicate, so a tie left on them there would come back.
#[test]
fn a_relationship_that_came_with_the_duplicate_stays_removed() {
    let d = duplicates();
    merge(&d.a, &d.keep, &d.fold);
    let tie = json!({ "field": "relationships", "action": "remove", "value": { "id": d.third } });
    patch(&d.a, &d.keep, tie);
    exchange(&d.a, &d.b);
    // A new Worker makes the whole Worksite be stored again from the document.
    d.b.add_worker("Di Example");
    settle(&d.a, &d.b);

    for peer in [&d.a, &d.b] {
        assert_eq!(record(peer, &d.keep)["relationships"], json!([]));
    }
}

/// The other device has not heard of the merge when it edits the duplicate, so the merging
/// device could not copy that edit. The duplicate comes back with it, to be merged again.
#[test]
fn an_edit_to_the_duplicate_that_the_merging_device_never_saw_brings_it_back() {
    for change in [
        "notes",
        "agitations",
        "languages",
        "phone",
        "email",
        "assessment",
        "answer",
    ] {
        for merger_hears_first in [true, false] {
            let d = duplicates();
            let case = format!("{change}, merging device hears first: {merger_hears_first}");
            let merged = merge(&d.a, &d.keep, &d.fold);
            edit_duplicate(&d, change);
            let edited = record(&d.b, &d.fold);
            if merger_hears_first {
                settle(&d.b, &d.a);
            } else {
                settle(&d.a, &d.b);
            }

            assert_eq!(shown(&d.a), shown(&d.b), "{case}");
            assert_eq!(shown(&d.a).len(), 3, "{case}");
            let back = record(&d.a, &d.fold);
            for (field, value) in edited.as_object().unwrap() {
                // The merge moved the Relationships to the kept Worker.
                if field != "relationships" {
                    assert_eq!(&back[field], value, "{case}: {field}");
                }
            }
            assert_eq!(undo(&d.a, merged), kept(), "{case}");
        }
    }
}

/// One edit to the duplicate, on the device that has not merged it.
fn edit_duplicate(d: &Duplicates, change: &str) {
    let (b, fold) = (&d.b, d.fold.as_str());
    let dataset = b.call("loadDataset", "", None);
    let other = |list: &str| -> Value {
        let held = record(b, fold)[list].clone();
        let mut entries = dataset[list].as_array().unwrap().iter();
        let entry = entries.find(|entry| !held.as_array().unwrap().contains(&entry["id"]));
        entry.unwrap()["id"].clone()
    };
    let body = match change {
        "notes" => json!({ "field": "notes", "action": "add", "value": { "text": "Offline" } }),
        "agitations" => json!({
            "field": "agitations", "action": "assign", "value": { "id": other("agitations") },
        }),
        "languages" => json!({ "field": "languages", "value": [other("languages")] }),
        "phone" => json!({ "field": "phone", "value": "555-010-0199" }),
        "email" => json!({ "field": "email", "value": "dup@example.test" }),
        "assessment" => json!({ "field": "assessment", "value": "Leader" }),
        _ => json!({ "attributeId": "skills", "value": ["s-bar"] }),
    };
    patch(b, fold, body);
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
                d.b.call("deleteWorker", &d.fold, None);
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

#[test]
fn merging_a_duplicate_that_came_back_keeps_the_picked_edits_on_both_devices() {
    let d = duplicates();
    merge(&d.a, &d.keep, &d.fold);
    edit_duplicate(&d, "phone");
    edit_duplicate(&d, "notes");
    settle(&d.a, &d.b);

    merge_taking(&d.a, &d.keep, &d.fold, "phone");
    settle(&d.a, &d.b);

    assert_eq!(shown(&d.a), shown(&d.b));
    assert_eq!(shown(&d.a).len(), 2);
    let both = record(&d.b, &d.keep);
    assert_eq!(both["phone"], "(555) 010-0199");
    let notes = both["notes"].as_array().unwrap().iter();
    let mut texts: Vec<&str> = notes.map(|note| note["text"].as_str().unwrap()).collect();
    texts.sort_unstable();
    // What the first merge copied is not copied a second time.
    assert_eq!(texts, ["First", "Offline", "Second"]);
}

/// Saves the Agitation or Language list with `change` made to the first entry.
fn change_list(peer: &Peer, list: &str, ids: &[String; 2], change: &str) {
    let mut entries = peer.call("loadDataset", "", None)[list]
        .as_array()
        .unwrap()
        .clone();
    let words = if list == "agitations" { "text" } else { "name" };
    let at = entries.iter().position(|one| one["id"] == ids[0]).unwrap();
    match change {
        "rename" => entries[at][words] = json!("Renamed"),
        "merge" => entries[at]["mergedInto"] = json!(ids[1]),
        _ => {
            entries.remove(at);
        }
    }
    let action = if list == "agitations" {
        "saveAgitations"
    } else {
        "saveLanguages"
    };
    peer.call(action, "", Some(json!(entries)));
}

/// Saves the Attributes with `change` made to the answer the duplicate holds.
fn change_answer(peer: &Peer, change: &str) {
    let mut attributes = peer.call("loadDataset", "", None)["attributes"].clone();
    let skills = attributes.as_array_mut().unwrap().iter_mut();
    let skills = skills
        .into_iter()
        .find(|one| one["id"] == "skills")
        .unwrap();
    let answers = skills["options"].as_array_mut().unwrap();
    let at = answers
        .iter()
        .position(|one| one["id"] == "s-grill")
        .unwrap();
    match change {
        "rename" => answers[at]["value"] = json!("Griddle"),
        "merge" => answers[at]["mergedInto"] = json!("s-bar"),
        _ => {
            answers.remove(at);
        }
    }
    peer.call("saveAttributes", "", Some(attributes));
}

#[test]
fn a_duplicate_nobody_edited_stays_merged_when_what_they_held_changes() {
    for change in ["rename", "merge", "delete"] {
        let d = duplicates();
        merge(&d.a, &d.keep, &d.fold);
        for list in ["agitations", "languages"] {
            let dataset = d.b.call("loadDataset", "", None);
            let held = record(&d.b, &d.fold)[list][0].as_str().unwrap().to_owned();
            let mut all = dataset[list].as_array().unwrap().iter();
            let other = all.find(|one| one["id"] != held.as_str()).unwrap();
            let ids = [held, other["id"].as_str().unwrap().to_owned()];
            change_list(&d.b, list, &ids, change);
        }
        change_answer(&d.b, change);
        settle(&d.a, &d.b);

        assert_eq!(shown(&d.a), shown(&d.b), "{change}");
        assert_eq!(shown(&d.a).len(), 2, "{change}");
    }
}

#[test]
fn a_duplicate_that_came_back_stays_when_the_edit_is_taken_out_again() {
    let d = duplicates();
    let phone = record(&d.a, &d.fold)["phone"].clone();
    merge(&d.a, &d.keep, &d.fold);
    edit_duplicate(&d, "phone");
    settle(&d.a, &d.b);
    d.a.patch(&d.fold, "phone", phone);
    settle(&d.a, &d.b);

    assert_eq!(shown(&d.a), shown(&d.b));
    assert_eq!(shown(&d.a).len(), 3);
}

/// A pointer left on the one who came back would make the two look merged into each other.
#[test]
fn the_kept_worker_can_be_merged_into_a_duplicate_that_came_back() {
    let d = duplicates();
    // Of two Workers merged into each other the smaller id is shown, so take the larger.
    let (small, large) = if d.keep < d.fold {
        (&d.keep, &d.fold)
    } else {
        (&d.fold, &d.keep)
    };
    merge(&d.a, small, large);
    d.b.patch(large, "email", json!("dup@example.test"));
    settle(&d.a, &d.b);

    merge(&d.a, large, small);
    settle(&d.a, &d.b);

    assert_eq!(shown(&d.a), shown(&d.b));
    assert_eq!(shown(&d.a).len(), 2);
    assert_eq!(record(&d.b, large)["email"], "dup@example.test");
}

#[test]
fn two_devices_that_merge_the_same_pair_end_with_one_worker() {
    for opposite in [false, true] {
        for edited in [false, true] {
            let d = duplicates();
            let case = format!("opposite: {opposite}, edited first: {edited}");
            if edited {
                edit_duplicate(&d, "phone");
            }
            // Later by the document's clock, so this device's copy would win a single slot.
            for name in ["Cy One", "Cy Two", "Cy Three", "Cy Four", "Cy Five"] {
                d.a.patch(&d.third, "name", json!(name));
            }
            merge(&d.a, &d.keep, &d.fold);
            if opposite {
                merge(&d.b, &d.fold, &d.keep);
            } else {
                merge(&d.b, &d.keep, &d.fold);
            }
            settle(&d.a, &d.b);

            assert_eq!(shown(&d.a), shown(&d.b), "{case}");
            assert_eq!(shown(&d.a).len(), 2, "{case}");
        }
    }
}

/// Merged into each other, each holds more than it did when the other device copied it, so a
/// plain comparison would bring the hidden one back once the one shown is gone.
#[test]
fn two_workers_merged_into_each_other_stay_one_when_the_one_shown_goes() {
    for deleted in [true, false] {
        let d = duplicates();
        // Not heard of by the first device, so only the hidden Worker may hold it.
        edit_duplicate(&d, "email");
        merge(&d.a, &d.keep, &d.fold);
        merge(&d.b, &d.fold, &d.keep);
        settle(&d.a, &d.b);
        let before = shown(&d.a);
        let one = before.iter().map(|(id, _)| id).find(|id| **id != d.third);
        let one = one.unwrap();

        let gone = |peer: &Peer| {
            if deleted {
                number(&call(peer, "deleteWorker", one, None))
            } else {
                merge(peer, &d.third, one)
            }
        };
        let edit = gone(&d.a);
        settle(&d.a, &d.b);
        for peer in [&d.a, &d.b] {
            assert_eq!(shown(peer).len(), 1, "deleted: {deleted}");
        }

        assert_eq!(undo(&d.a, edit), restored(), "deleted: {deleted}");
        settle(&d.a, &d.b);
        for peer in [&d.a, &d.b] {
            assert_eq!(shown(peer), before, "deleted: {deleted}");
        }
    }
}

/// The first device's merge never heard of the edit, and taking back the second's removed it
/// from the kept Worker, so the duplicate is the only one left who holds it.
#[test]
fn an_edit_whose_merge_was_taken_back_survives_the_other_devices_merge() {
    let d = duplicates();
    edit_duplicate(&d, "notes");
    let merged = merge(&d.b, &d.keep, &d.fold);
    assert_eq!(undo(&d.b, merged), restored());
    // Later by the document's clock, so this device's merge outlasts the Undo.
    for n in 0..40 {
        d.a.patch(&d.third, "name", json!(format!("Cy {n}")));
    }
    merge(&d.a, &d.keep, &d.fold);
    settle(&d.a, &d.b);

    for peer in [&d.a, &d.b] {
        assert_eq!(shown(peer).len(), 3);
        let notes = record(peer, &d.fold)["notes"].clone();
        let mut notes = notes.as_array().unwrap().iter();
        assert!(notes.any(|note| note["text"] == "Offline"));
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

fn tie(peer: &Peer, a: &str, b: &str, action: &str) {
    let change = json!({ "field": "relationships", "action": action, "value": { "id": b } });
    patch(peer, a, change);
}

fn knows(peer: &Peer, id: &str) -> Vec<String> {
    let mut ids: Vec<String> =
        serde_json::from_value(record(peer, id)["relationships"].clone()).unwrap();
    ids.sort();
    ids
}

fn sorted<const N: usize>(ids: [&String; N]) -> Vec<String> {
    let mut ids = ids.map(String::clone).to_vec();
    ids.sort();
    ids
}

/// An Undo stores only the Workers it brings back, so what the document says of the people they
/// know has to be read too. The other device stores everyone, which shows what is right.
#[test]
fn undo_of_a_delete_brings_back_the_relationships_as_they_now_are() {
    let d = duplicates();
    let [di, eve, fay] =
        ["Di", "Eve", "Fay"].map(|name| d.a.add_worker(&format!("{name} Example")));
    tie(&d.a, &eve, &fay, "add");
    settle(&d.a, &d.b);
    merge(&d.a, &eve, &di);
    let mut typed = d.a.call("loadDataset", "", None)["workers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|worker| worker["id"] == json!(d.keep))
        .unwrap()
        .clone();
    typed.as_object_mut().unwrap().remove("id");
    let mut draft = json!({ "update": typed, "base": typed, "pendingNote": { "text": "" } });
    draft["update"]["relationships"] = json!([fay]);
    d.a.call("saveDraft", &d.keep, Some(draft));
    let deleted = number(&call(&d.a, "deleteWorker", &d.third, None));
    // Not having heard of either.
    tie(&d.b, &d.third, &di, "add");
    tie(&d.b, &d.third, &d.fold, "remove");
    tie(&d.b, &d.third, &d.keep, "add");
    settle(&d.a, &d.b);

    assert_eq!(undo(&d.a, deleted), restored());
    // An unsaved Relationship with someone the Undo has nothing to do with.
    let draft = d.a.call("readDraft", &d.keep, None)["draft"].clone();
    assert_eq!(draft["update"]["relationships"], json!([fay]));
    settle(&d.a, &d.b);

    assert_eq!(shown(&d.a), shown(&d.b));
    assert_eq!(knows(&d.a, &d.third), sorted([&d.keep, &eve]));
    assert_eq!(knows(&d.a, &eve), sorted([&d.third, &fay]));
}

/// Each was merged into the next, so the last holds what another device gave the first.
#[test]
fn undo_of_a_delete_brings_back_what_came_with_everyone_merged_into_them() {
    let d = duplicates();
    let names = ["Di", "Eve", "Fay", "Gus", "Hal"];
    let chain = names.map(|name| d.a.add_worker(&format!("{name} Example")));
    let [first, .., last] = &chain;
    settle(&d.a, &d.b);
    for pair in chain.windows(2) {
        merge(&d.a, &pair[1], &pair[0]);
    }
    let deleted = number(&call(&d.a, "deleteWorker", last, None));
    tie(&d.b, first, &d.keep, "add");
    settle(&d.a, &d.b);

    assert_eq!(undo(&d.a, deleted), restored());
    settle(&d.a, &d.b);

    assert_eq!(shown(&d.a), shown(&d.b));
    assert_eq!(knows(&d.a, last), sorted([&d.keep]));
}

/// They come back merged away, and what only they held shows under the Worker who took them over.
#[test]
fn undo_of_a_delete_of_someone_since_merged_away_stores_who_took_them_over() {
    let d = duplicates();
    let di = d.a.add_worker("Di Example");
    settle(&d.a, &d.b);
    tie(&d.a, &d.fold, &di, "add");
    let deleted = number(&call(&d.a, "deleteWorker", &d.fold, None));
    // Not having heard of either.
    merge(&d.b, &d.keep, &d.fold);
    settle(&d.a, &d.b);

    undo(&d.a, deleted);
    settle(&d.a, &d.b);

    assert_eq!(shown(&d.a), shown(&d.b));
    assert_eq!(knows(&d.a, &d.keep), sorted([&d.third, &di]));
}

/// Each arrives on its own, so the Worker who took them over has to be stored again too.
#[test]
fn a_relationship_shown_through_a_merge_goes_when_the_merge_or_the_duplicate_does() {
    for deleted in [false, true] {
        let d = duplicates();
        let di = d.a.add_worker("Di Example");
        settle(&d.a, &d.b);
        let merged = merge(&d.a, &d.keep, &d.fold);
        // Not having heard of the merge.
        tie(&d.b, &d.fold, &di, "add");
        if deleted {
            d.b.call("deleteWorker", &d.fold, None);
        } else {
            assert_eq!(undo(&d.a, merged), restored());
        }
        let (from, to) = if deleted { (&d.b, &d.a) } else { (&d.a, &d.b) };
        let [first, last] = &from.drain()[..] else {
            panic!("two changes");
        };
        to.receive(first).unwrap();
        assert_eq!(knows(to, &d.keep), sorted([&d.third, &di]), "{deleted}");
        to.receive(last).unwrap();

        let left = if deleted { &d.third } else { &d.fold };
        assert_eq!(knows(to, &d.keep), sorted([left]), "{deleted}");
        settle(&d.a, &d.b);
        assert_eq!(shown(&d.a), shown(&d.b), "{deleted}");
    }
}

#[test]
fn a_relationship_shown_through_a_merge_moves_when_another_device_merged_them_elsewhere() {
    let Fixture { a, b, .. } = fixture();
    let [one, two, twice, di, ed] = ["Al", "Bo", "Cy", "Di", "Ed"].map(|n| a.add_worker(n));
    settle(&a, &b);
    merge(&a, &one, &twice);
    // As a third device adds it, which has not heard of the merge.
    a.capture(|doc| doc.set_relationship(&twice, &di, true));
    tie(&b, &di, &ed, "add");
    merge(&b, &two, &twice);
    let [first, last] = &b.drain()[..] else {
        panic!("two changes");
    };
    a.receive(first).unwrap();
    assert_eq!(knows(&a, &one), [di.as_str()]);

    a.receive(last).unwrap();

    assert_eq!(knows(&a, &one), [""; 0]);
    assert_eq!(knows(&a, &two), [di]);
}

/// The Sync document names the duplicate in it, who is not shown.
#[test]
fn a_relationship_another_device_gave_the_duplicate_stays_removed() {
    let d = duplicates();
    let [di, eve] = ["Di", "Eve"].map(|name| d.a.add_worker(&format!("{name} Example")));
    settle(&d.a, &d.b);
    merge(&d.a, &d.keep, &d.fold);
    // Not having heard of the merge.
    tie(&d.b, &d.fold, &di, "add");
    tie(&d.b, &d.fold, &eve, "add");
    settle(&d.a, &d.b);
    assert_eq!(knows(&d.a, &d.keep), sorted([&d.third, &di, &eve]));

    tie(&d.a, &d.keep, &di, "remove");
    settle(&d.a, &d.b);
    // A new Agitation makes the whole Worksite be stored again from the document.
    d.b.call("addAgitation", "", Some(json!({ "text": "Parking" })));
    settle(&d.a, &d.b);

    for peer in [&d.a, &d.b] {
        assert_eq!(knows(peer, &d.keep), sorted([&d.third, &eve]));
    }
}

/// They are two people again, so each keeps their own.
#[test]
fn removing_a_relationship_leaves_the_one_of_a_duplicate_that_came_back() {
    let d = duplicates();
    merge(&d.a, &d.keep, &d.fold);
    edit_duplicate(&d, "phone");
    tie(&d.b, &d.keep, &d.third, "add");
    settle(&d.a, &d.b);
    tie(&d.a, &d.fold, &d.third, "add");
    settle(&d.a, &d.b);
    assert_eq!(knows(&d.a, &d.fold), sorted([&d.third]));

    tie(&d.a, &d.keep, &d.third, "remove");
    settle(&d.a, &d.b);

    for peer in [&d.a, &d.b] {
        assert_eq!(knows(peer, &d.keep), [""; 0]);
        assert_eq!(knows(peer, &d.fold), sorted([&d.third]));
    }
}

/// Two devices merged the same pair into each other. One of the two is shown, with what only the
/// other holds.
#[test]
fn what_is_removed_after_opposite_merges_stays_removed() {
    for change in [
        "agitations",
        "languages",
        "notes",
        "phone",
        "email",
        "assessment",
        "attributes",
    ] {
        let d = duplicates();
        // Of two Workers merged into each other the smaller id is shown.
        let (small, large) = if d.keep < d.fold {
            (&d.keep, &d.fold)
        } else {
            (&d.fold, &d.keep)
        };
        let dataset = d.a.call("loadDataset", "", None);
        let first = |list: &str| dataset[list][0]["id"].clone();
        for body in [
            json!({ "field": "phone", "value": "555-010-0177" }),
            json!({ "field": "email", "value": "both@example.test" }),
            json!({ "field": "assessment", "value": "Leader" }),
            json!({ "attributeId": "skills", "value": ["s-bar"] }),
            json!({ "field": "agitations", "value": [first("agitations")] }),
            json!({ "field": "languages", "value": [first("languages")] }),
        ] {
            patch(&d.a, large, body);
        }
        settle(&d.a, &d.b);
        merge(&d.a, small, large);
        // Not heard of by the first device, so only the hidden Worker holds it.
        patch(
            &d.b,
            large,
            json!({ "field": "notes", "action": "add", "value": { "text": "Offline" } }),
        );
        merge(&d.b, large, small);
        settle(&d.a, &d.b);
        assert_eq!(shown(&d.a), shown(&d.b), "{change}");
        let before = record(&d.a, small);

        let note = before["notes"][0]["id"].clone();
        let body = match change {
            "notes" => json!({ "field": "notes", "action": "delete", "value": { "id": note } }),
            "attributes" => json!({ "attributeId": "skills", "value": [] }),
            "agitations" | "languages" => json!({ "field": change, "value": [] }),
            "assessment" => json!({ "field": change, "value": "Unassessed" }),
            _ => json!({ "field": change, "value": "" }),
        };
        patch(&d.a, small, body);
        let after = record(&d.a, small);
        assert_ne!(after[change], before[change], "{change}");
        settle(&d.a, &d.b);

        // Only this went. What the hidden Worker brought along is still there.
        for peer in [&d.a, &d.b] {
            assert_eq!(shown(peer).len(), 2, "{change}");
            assert_eq!(record(peer, small), after, "{change}");
        }
        for (field, value) in before.as_object().unwrap() {
            if field != change {
                assert_eq!(&after[field], value, "{change}: {field}");
            }
        }
    }
}

/// The one shown is known through the hidden one, so they need that Relationship themselves once
/// the two are apart.
#[test]
fn undo_after_opposite_merges_leaves_both_devices_with_the_same_relationships() {
    let d = duplicates();
    let mut pair = ["Di", "Eve"].map(|name| d.a.add_worker(&format!("{name} Example")));
    // Of two Workers merged into each other the smaller id is shown.
    pair.sort();
    let [small, large] = &pair;
    tie(&d.a, small, &d.third, "add");
    d.a.patch(large, "phone", json!("555-010-0144"));
    settle(&d.a, &d.b);
    merge(&d.a, large, small);
    let on_b = merge(&d.b, small, large);
    settle(&d.a, &d.b);

    assert_eq!(undo(&d.b, on_b), restored());
    settle(&d.a, &d.b);

    assert_eq!(shown(&d.a), shown(&d.b));
    for peer in [&d.a, &d.b] {
        assert_eq!(knows(peer, small), sorted([&d.third]));
    }
}

/// Someone else merged into the shown one of the two brought a phone number, which was emptied.
#[test]
fn opposite_merges_do_not_bring_back_what_a_third_worker_gave() {
    let d = duplicates();
    let (small, large) = if d.keep < d.fold {
        (&d.keep, &d.fold)
    } else {
        (&d.fold, &d.keep)
    };
    d.a.patch(&d.fold, "phone", json!(""));
    d.a.patch(&d.third, "phone", json!("555-010-0133"));
    settle(&d.a, &d.b);
    // Not having heard of what the other does.
    merge(&d.a, small, &d.third);
    d.a.patch(small, "phone", json!(""));
    merge(&d.a, small, large);
    d.b.patch(large, "email", json!("offline@example.test"));
    merge(&d.b, large, small);
    settle(&d.a, &d.b);

    for peer in [&d.a, &d.b] {
        assert_eq!(shown(peer).len(), 1);
        assert_eq!(record(peer, small)["phone"], "");
        // What only the other of the two holds is still filled in.
        assert_eq!(record(peer, small)["email"], "offline@example.test");
    }
}
