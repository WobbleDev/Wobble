//! A save of the Attributes reaches the other device as one envelope, made from the record of
//! the rows it changed.

use serde_json::{json, Value};

use wobble_core::actions::fixtures::dispatch;
use wobble_core::id::RandomId;

use crate::peers::{exchange, pair_after, request, Peer};

const JOB: &str = "job";
const SKILLS: &str = "skills";
const AREA: &str = "area";

fn answer(id: &str) -> Value {
    json!({ "id": id, "value": format!("The {id}") })
}

fn under(id: &str, parent: &str) -> Value {
    json!({ "id": id, "value": format!("The {id}"), "parentId": parent })
}

fn definition(id: &str, kind: &str, options: &[Value]) -> Value {
    json!({ "id": id, "name": format!("The {id}"), "kind": kind, "options": options })
}

struct Fixture {
    a: Peer,
    b: Peer,
    /// Ada holds Cashier and Lift, Bea holds Sales, Cam holds nothing.
    workers: [String; 3],
}

fn attributes(peer: &Peer) -> Vec<Value> {
    let dataset = peer.call("loadDataset", "", None);
    dataset["attributes"].as_array().unwrap().clone()
}

/// The stored configuration with `change` made to the Attributes of this test.
fn changed(peer: &Peer, change: impl FnOnce(&mut Vec<Value>)) -> Value {
    let mut all = attributes(peer);
    change(&mut all);
    Value::Array(all)
}

fn at(all: &[Value], id: &str) -> usize {
    all.iter().position(|one| one["id"] == id).unwrap()
}

fn options<'a>(all: &'a mut [Value], id: &str) -> &'a mut Vec<Value> {
    let index = at(all, id);
    all[index]["options"].as_array_mut().unwrap()
}

fn save(peer: &Peer, definitions: Value) {
    peer.call("saveAttributes", "", Some(definitions));
}

/// The save a lossy change takes: the preview's base and what becomes of each holder.
fn reviewed_save(peer: &Peer, definitions: Value, resolutions: Value) -> Value {
    let preview = peer.call(
        "previewConfiguration",
        "",
        Some(json!({ "attributes": definitions, "agitations": [], "languages": [] })),
    );
    peer.call(
        "saveConfiguration",
        "",
        Some(json!({
            "attributes": definitions, "base": preview["base"], "resolutions": resolutions
        })),
    )
}

fn choose(peer: &Peer, worker: &str, attribute: &str, value: Value) {
    peer.call(
        "editWorker",
        worker,
        Some(json!({ "attributeId": attribute, "value": value })),
    );
}

fn fixture() -> Fixture {
    let mut workers = <[String; 3]>::default();
    let (a, b) = pair_after(|a| {
        let mut all = attributes(a);
        all.push(definition(
            JOB,
            "category",
            &[
                answer("cashier"),
                answer("sales"),
                answer("floor"),
                under("aisle", "floor"),
            ],
        ));
        all.push(definition(
            SKILLS,
            "tag",
            &[answer("lift"), answer("first")],
        ));
        all.push(definition(AREA, "tag", &[answer("north")]));
        save(a, Value::Array(all));
        workers = ["Ada Example", "Bea Example", "Cam Example"].map(|name| a.add_worker(name));
        choose(a, &workers[0], JOB, json!("cashier"));
        choose(a, &workers[0], SKILLS, json!(["lift"]));
        choose(a, &workers[1], JOB, json!("sales"));
    });
    Fixture { a, b, workers }
}

/// The Attributes and what each Worker holds, in an order that does not depend on the device.
fn shown(peer: &Peer) -> Value {
    let dataset = peer.call("loadDataset", "", None);
    let mut workers: Vec<Value> = dataset["workers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|worker| {
            let mut held = worker["attributes"].clone();
            for value in held.as_object_mut().unwrap().values_mut() {
                if let Some(several) = value.as_array_mut() {
                    several.sort_by_key(Value::to_string);
                }
            }
            json!([worker["name"], held])
        })
        .collect();
    workers.sort_by_key(Value::to_string);
    json!({ "attributes": dataset["attributes"], "workers": workers })
}

/// Makes one edit on A, and checks that B gets it as one envelope and sends nothing back.
fn reaches_b_once(f: &Fixture, what: &str, edit: impl FnOnce(&Peer)) {
    let before = shown(&f.a);
    edit(&f.a);
    assert_ne!(shown(&f.a), before, "{what} changed nothing");

    let sent = f.a.drain();
    assert_eq!(sent.len(), 1, "{what}: envelopes");
    f.b.receive_all(&sent);
    assert_eq!(shown(&f.b), shown(&f.a), "{what}");
    assert_eq!(f.b.drain().len(), 0, "{what}: sent back");
}

#[test]
fn every_kind_of_attribute_change_reaches_the_other_device_in_one_envelope() {
    let f = fixture();
    let edit = |what: &str, change: &dyn Fn(&mut Vec<Value>)| {
        reaches_b_once(&f, what, |a| save(a, changed(a, change)));
    };

    edit("add an Attribute", &|all| {
        all.push(definition("shift", "category", &[answer("early")]));
    });
    edit("rename an Attribute", &|all| {
        let job = at(all, JOB);
        all[job]["name"] = json!("Post");
    });
    edit("a change of case", &|all| {
        let job = at(all, JOB);
        all[job]["name"] = json!("POST");
    });
    edit("reorder Attributes", &|all| {
        let (job, skills) = (at(all, JOB), at(all, SKILLS));
        all.swap(job, skills);
    });
    edit("add an answer", &|all| {
        options(all, JOB).push(answer("stock"))
    });
    edit("rename an answer", &|all| {
        options(all, JOB)[0]["value"] = json!("Till");
    });
    edit("reorder answers", &|all| options(all, JOB).swap(0, 1));
    edit("move an answer under another", &|all| {
        let answers = options(all, JOB);
        let stock = answers.iter().position(|one| one["id"] == "stock").unwrap();
        answers[stock]["parentId"] = json!("floor");
    });
    edit("move an answer to another Attribute", &|all| {
        let north = options(all, AREA).remove(0);
        options(all, SKILLS).push(north);
    });
    edit("delete an answer", &|all| {
        options(all, JOB).retain(|one| one["id"] != "stock")
    });
    edit(
        "move an answer and its child to another Attribute",
        &|all| {
            let job = options(all, JOB);
            let (branch, rest) = job
                .drain(..)
                .partition(|one| one["id"] == "floor" || one["id"] == "aisle");
            *job = rest;
            let branch: Vec<Value> = branch;
            options(all, SKILLS).extend(branch);
        },
    );
    edit("merge answers nobody holds", &|all| {
        let answers = options(all, SKILLS);
        let first = answers.iter().position(|one| one["id"] == "first").unwrap();
        answers[first]["mergedInto"] = json!("north");
    });
    assert_eq!(
        f.b.crdt().answer_merges().get("first").map(String::as_str),
        Some("north")
    );
    edit("change an Attribute's kind", &|all| {
        let job = at(all, JOB);
        all[job]["kind"] = json!("tag");
    });

    reaches_b_once(&f, "merge answers a Worker holds", |a| {
        let merged = changed(a, |all| {
            options(all, JOB)
                .iter_mut()
                .find(|one| one["id"] == "cashier")
                .unwrap()["mergedInto"] = json!("sales");
        });
        reviewed_save(
            a,
            merged,
            json!({ "removedAnswers": [{
                "attributeId": JOB, "answerId": "cashier",
                "holders": [{ "workerId": f.workers[0], "replacement": "sales" }]
            }] }),
        );
    });
    reaches_b_once(&f, "remove an Attribute", |a| {
        let without = changed(a, |all| all.retain(|one| one["id"] != SKILLS));
        reviewed_save(
            a,
            without,
            json!({ "removedAttributes": [{ "attributeId": SKILLS }] }),
        );
    });
}

#[test]
fn an_answer_picked_offline_that_the_other_device_merged_away_ends_on_the_kept_one() {
    for b_first in [false, true] {
        let f = fixture();
        // Neither device has heard of what the other does.
        choose(&f.b, &f.workers[2], JOB, json!("cashier"));
        let merged = changed(&f.a, |all| {
            options(all, JOB)
                .iter_mut()
                .find(|one| one["id"] == "cashier")
                .unwrap()["mergedInto"] = json!("sales");
        });
        reviewed_save(
            &f.a,
            merged,
            json!({ "removedAnswers": [{
                "attributeId": JOB, "answerId": "cashier",
                "holders": [{ "workerId": f.workers[0], "replacement": "sales" }]
            }] }),
        );

        if b_first {
            let (from_a, from_b) = (f.a.drain(), f.b.drain());
            f.a.receive_all(&from_b);
            f.b.receive_all(&from_a);
        } else {
            exchange(&f.a, &f.b);
        }

        assert_eq!(shown(&f.b), shown(&f.a), "b_first={b_first}");
        for worker in shown(&f.a)["workers"].as_array().unwrap() {
            assert_eq!(worker[1][JOB], "sales", "b_first={b_first}: {}", worker[0]);
        }
    }
}

/// One save deletes or merges an answer a Worker holds and moves another one they hold away.
#[test]
fn a_held_answer_removed_and_another_moved_in_one_save_leave_the_worker_readable() {
    for merge in [false, true] {
        let f = fixture();
        let [ada, ..] = &f.workers;
        save(
            &f.a,
            changed(&f.a, |all| options(all, SKILLS).push(answer("keys"))),
        );
        choose(&f.a, ada, SKILLS, json!(["lift", "first", "keys"]));
        exchange(&f.a, &f.b);

        reaches_b_once(&f, "remove one and move one", |a| {
            let next = changed(a, |all| {
                let lift = options(all, SKILLS).remove(0);
                options(all, AREA).push(lift);
                if merge {
                    options(all, SKILLS)[0]["mergedInto"] = json!("keys");
                } else {
                    options(all, SKILLS).remove(0);
                }
            });
            let replacement = if merge { json!("keys") } else { Value::Null };
            reviewed_save(
                a,
                next,
                json!({
                    "removedAnswers": [{
                        "attributeId": SKILLS, "answerId": "first",
                        "holders": [{ "workerId": ada, "replacement": replacement }]
                    }],
                    "attributeMoves": [{ "sourceAttributeId": SKILLS, "answerId": "lift" }]
                }),
            );
        });
        let held = &shown(&f.a)["workers"][0];
        assert_eq!(held[1][SKILLS], json!(["keys"]), "merge={merge}");
    }
}

/// A Single-Select Attribute stores a list only while one of its groups is Multi-Select.
#[test]
fn removing_the_last_answer_of_a_multi_select_group_leaves_the_worker_readable() {
    let f = fixture();
    let [ada, ..] = &f.workers;
    save(
        &f.a,
        changed(&f.a, |all| options(all, JOB)[2]["mode"] = json!("multi")),
    );
    choose(&f.a, ada, JOB, json!(["aisle"]));
    exchange(&f.a, &f.b);

    reaches_b_once(&f, "remove the last sub-value", |a| {
        let next = changed(a, |all| {
            options(all, JOB).retain(|one| one["id"] != "aisle")
        });
        reviewed_save(
            a,
            next,
            json!({ "removedAnswers": [{
                "attributeId": JOB, "answerId": "aisle",
                "holders": [{ "workerId": ada, "replacement": "floor" }]
            }] }),
        );
    });
    assert_eq!(shown(&f.a)["workers"][0][1][JOB], "floor");
}

/// One device merges an answer and moves its sub-answer under the kept one; the other renames
/// that sub-answer. Sent the other way round, the merge would take the sub-answer's entry with
/// it, and the rename would be lost.
#[test]
fn a_rename_made_offline_survives_a_merge_of_the_answer_above_it() {
    let f = fixture();
    let merged = changed(&f.a, |all| {
        let job = options(all, JOB);
        job[2]["mergedInto"] = json!("sales");
        job[3]["parentId"] = json!("sales");
    });
    save(&f.a, merged);
    save(
        &f.b,
        changed(&f.b, |all| {
            options(all, JOB)[3]["value"] = json!("Back aisle")
        }),
    );
    exchange(&f.a, &f.b);

    assert_eq!(shown(&f.b), shown(&f.a));
    let mut all = attributes(&f.a);
    let aisle = options(&mut all, JOB)
        .iter()
        .find(|one| one["id"] == "aisle")
        .unwrap();
    assert_eq!(aisle["value"], "Back aisle");
    assert_eq!(aisle["parentId"], "sales");
}

/// The other device generates Short forms under the lists of the language the change was
/// written in.
#[test]
fn an_attribute_save_sends_the_language_it_was_written_in() {
    let f = fixture();
    let added = changed(&f.a, |all| options(all, JOB).push(answer("stock")));
    let mut put = request("saveAttributes", "", &f.a.ws, Some(added));
    put.locale = Some("es-419".to_owned());
    assert_eq!(dispatch(&f.a.db, &put, &RandomId).status, 200);
    f.b.receive_all(&f.a.drain());

    assert_eq!(f.b.crdt().extract_raw_state().unwrap().locale, "es-419");
}

/// The write of an Attribute fails, and telling Sync fails after every row was written.
#[test]
fn an_attribute_save_that_fails_leaves_everything_and_sends_nothing() {
    for (refused, event) in [
        ("worker_attribute_values", "UPDATE"),
        ("sync_outbox", "INSERT"),
    ] {
        let f = fixture();
        let before = shown(&f.a);
        f.a.db
            .conn()
            .execute_batch(&format!(
                "CREATE TEMP TRIGGER refuse BEFORE {event} ON {refused} \
                 BEGIN SELECT RAISE(ABORT, 'refused'); END"
            ))
            .unwrap();
        let retyped = changed(&f.a, |all| {
            let job = at(all, JOB);
            all[job]["kind"] = json!("tag");
        });
        let put = request("saveAttributes", "", &f.a.ws, Some(retyped));

        assert_eq!(dispatch(&f.a.db, &put, &RandomId).status, 500, "{refused}");
        assert_eq!(shown(&f.a), before, "{refused}");
        assert_eq!(f.a.drain().len(), 0, "{refused}");

        // Nothing of the refused save rides along with the next one.
        f.a.db.conn().execute_batch("DROP TRIGGER refuse").unwrap();
        reaches_b_once(&f, refused, |a| {
            save(a, changed(a, |all| options(all, JOB).push(answer("stock"))));
        });
    }
}

#[test]
fn an_attribute_save_that_changes_nothing_sends_nothing() {
    let f = fixture();
    let before = shown(&f.a);
    save(&f.a, Value::Array(attributes(&f.a)));

    assert_eq!(shown(&f.a), before);
    assert_eq!(f.a.drain().len(), 0);
}

/// Two devices whose Sync document has a gap in the order, which the stored Attributes do not:
/// each removed another Attribute before hearing of what the other did.
fn after_two_removals() -> (Peer, Peer) {
    let (a, b) = pair_after(|a| {
        let all = ["one", "two", "three", "four", "five"];
        save(a, all.map(|id| definition(id, "category", &[])).into());
    });
    for (peer, id) in [(&a, "one"), (&b, "two")] {
        save(peer, changed(peer, |all| all.retain(|one| one["id"] != id)));
    }
    exchange(&a, &b);
    (a, b)
}

fn order(peer: &Peer) -> Vec<String> {
    let id = |one: &Value| one["id"].as_str().unwrap().to_owned();
    attributes(peer).iter().map(id).collect()
}

#[test]
fn a_new_order_after_each_device_removed_an_attribute_is_the_same_on_both() {
    let (a, b) = after_two_removals();
    let extra = definition("extra", "category", &[]);
    save(&a, changed(&a, |all| all.insert(1, extra)));
    exchange(&a, &b);
    for peer in [&a, &b] {
        assert_eq!(order(peer), ["three", "extra", "four", "five"]);
    }

    let (a, b) = after_two_removals();
    save(&a, changed(&a, |all| all.swap(1, 2)));
    exchange(&a, &b);
    for peer in [&a, &b] {
        assert_eq!(order(peer), ["three", "five", "four"]);
    }
}

#[test]
fn a_rename_leaves_the_order_another_device_chose_meanwhile() {
    let (a, b) = after_two_removals();
    // More edits than B makes, so that whatever the rename says about the order would win.
    for name in ["Ada Example", "Bea Example", "Cam Example"] {
        a.add_worker(name);
    }
    save(&a, changed(&a, |all| all[0]["name"] = json!("Renamed")));
    save(&b, changed(&b, |all| all.swap(1, 2)));
    exchange(&a, &b);

    for peer in [&a, &b] {
        assert_eq!(order(peer), ["three", "five", "four"]);
        assert_eq!(attributes(peer)[0]["name"], "Renamed");
    }
}

/// Two devices that both show the answers "Stock" and "Stock (2)", with the ids of those two:
/// each device added one before hearing of the other's.
fn two_named_stock() -> (Fixture, [Value; 2]) {
    let f = fixture();
    for (peer, id) in [(&f.a, "from-a"), (&f.b, "from-b")] {
        let stock = json!({ "id": id, "value": "Stock" });
        save(peer, changed(peer, |all| options(all, JOB).push(stock)));
    }
    exchange(&f.a, &f.b);
    let ids = ["Stock", "Stock (2)"].map(|name| {
        let mut all = attributes(&f.a);
        let mut found = options(&mut all, JOB).iter();
        found.find(|one| one["value"] == name).unwrap()["id"].clone()
    });
    (f, ids)
}

fn answer_named(all: &mut [Value], id: &Value) -> Value {
    let mut found = options(all, JOB).iter();
    found.find(|one| one["id"] == *id).unwrap()["value"].clone()
}

#[test]
fn an_answer_named_like_a_removed_one_keeps_the_name_both_devices_show() {
    let (f, [first, second]) = two_named_stock();
    let without = |all: &mut Vec<Value>| options(all, JOB).retain(|one| one["id"] != first);
    save(&f.a, changed(&f.a, without));
    exchange(&f.a, &f.b);

    assert_eq!(answer_named(&mut attributes(&f.a), &second), "Stock (2)");
    assert_eq!(shown(&f.b), shown(&f.a));
}

#[test]
fn adding_an_answer_leaves_a_rename_of_the_second_of_two_named_like_each_other() {
    let (f, [_, second]) = two_named_stock();
    // More edits than B makes, so that whatever A says about the name would win.
    for name in ["Di Example", "Eve Example", "Flo Example"] {
        f.a.add_worker(name);
    }
    save(
        &f.a,
        changed(&f.a, |all| options(all, JOB).push(answer("till"))),
    );
    save(
        &f.b,
        changed(&f.b, |all| {
            let mut all = options(all, JOB).iter_mut();
            all.find(|one| one["id"] == second).unwrap()["value"] = json!("Back room");
        }),
    );
    exchange(&f.a, &f.b);

    for peer in [&f.a, &f.b] {
        assert_eq!(answer_named(&mut attributes(peer), &second), "Back room");
    }
}
