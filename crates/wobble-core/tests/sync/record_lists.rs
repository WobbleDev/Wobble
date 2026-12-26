//! A change to the Agitation or Language list reaches the other device as one envelope, made
//! from the record of the rows it changed.

use serde_json::{json, Value};

use wobble_core::actions::fixtures::dispatch;
use wobble_core::id::RandomId;

use crate::peers::{exchange, pair_after, request, Peer};
use crate::record::record;

struct List {
    part: &'static str,
    add: &'static str,
    save: &'static str,
    /// The field an entry's words are in.
    words: &'static str,
    /// The field of the answer to adding one entry.
    made: &'static str,
}

const LISTS: [List; 2] = [
    List {
        part: "agitations",
        add: "addAgitation",
        save: "saveAgitations",
        words: "text",
        made: "agitation",
    },
    List {
        part: "languages",
        add: "addLanguage",
        save: "saveLanguages",
        words: "name",
        made: "language",
    },
];

impl List {
    /// The part of a Worker, and of the dataset, that holds this list.
    fn part(&self) -> &'static str {
        self.part
    }

    fn add(&self, peer: &Peer, words: &str) -> String {
        let made = peer.call(self.add, "", Some(json!({ self.words: words })));
        made[self.made]["id"].as_str().unwrap().to_owned()
    }

    fn entry(&self, id: &str, words: &str) -> Value {
        json!({ "id": id, self.words: words })
    }

    fn merged(&self, id: &str, words: &str, into: &str) -> Value {
        json!({ "id": id, self.words: words, "mergedInto": into })
    }

    fn save(&self, peer: &Peer, entries: &[Value]) {
        peer.call(self.save, "", Some(json!(entries)));
    }

    /// Sets all the Worker holds of this list.
    fn assign(&self, peer: &Peer, worker: &str, ids: &[&str]) {
        peer.patch(worker, self.part(), json!(ids));
    }
}

/// The list and what each Worker holds of it, in an order that does not depend on the device.
fn shown(peer: &Peer, list: &List) -> Value {
    let dataset = peer.call("loadDataset", "", None);
    let sorted = |values: &Value| {
        let mut values = values.as_array().unwrap().clone();
        values.sort_by_key(Value::to_string);
        values
    };
    let mut workers: Vec<Value> = dataset["workers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|worker| json!([worker["name"], sorted(&worker[list.part()])]))
        .collect();
    workers.sort_by_key(Value::to_string);
    json!({ "list": sorted(&dataset[list.part()]), "workers": workers })
}

struct Fixture {
    a: Peer,
    b: Peer,
    workers: [String; 3],
    /// Two entries of the list under test: Ada holds the first, Bea both.
    pay: String,
    wages: String,
}

fn fixture(list: &List) -> Fixture {
    let mut workers = <[String; 3]>::default();
    let (mut pay, mut wages) = (String::new(), String::new());
    let (a, b) = pair_after(|a| {
        workers = ["Ada Example", "Bea Example", "Cam Example"].map(|name| a.add_worker(name));
        pay = list.add(a, "Pay");
        wages = list.add(a, "Wages");
        list.assign(a, &workers[0], &[&pay]);
        list.assign(a, &workers[1], &[&pay, &wages]);
    });
    Fixture {
        a,
        b,
        workers,
        pay,
        wages,
    }
}

/// Makes one edit on A, and checks that B gets it as one envelope and sends nothing back.
fn reaches_b_once(f: &Fixture, list: &List, what: &str, edit: impl FnOnce()) {
    let before = shown(&f.a, list);
    edit();
    assert_ne!(shown(&f.a, list), before, "{what} changed nothing");

    let sent = f.a.drain();
    assert_eq!(sent.len(), 1, "{what}: envelopes");
    f.b.receive_all(&sent);
    assert_eq!(shown(&f.b, list), shown(&f.a, list), "{what}");
    assert_eq!(f.b.drain().len(), 0, "{what}: sent back");
}

#[test]
fn every_kind_of_list_change_reaches_the_other_device_in_one_envelope() {
    for list in &LISTS {
        let f = fixture(list);
        let (pay, wages) = (&f.pay, &f.wages);
        let what = |kind: &str| format!("{}: {kind}", list.part());

        let mut breaks = String::new();
        reaches_b_once(&f, list, &what("add"), || breaks = list.add(&f.a, "Breaks"));
        let save = |kind: &str, entries: &[Value]| {
            reaches_b_once(&f, list, &what(kind), || list.save(&f.a, entries));
        };
        let kept = [list.entry(wages, "Wages"), list.entry(&breaks, "Breaks")];
        let with = |first: Value| [&[first][..], &kept].concat();

        save("rename", &with(list.entry(pay, "Hourly pay")));
        // The column compares without case, so this is a change only the record can lose.
        save("a change of case", &with(list.entry(pay, "Hourly Pay")));
        save(
            "a swap",
            &[
                list.entry(pay, "Wages"),
                list.entry(wages, "Hourly Pay"),
                list.entry(&breaks, "Breaks"),
            ],
        );
        save("delete", &with(list.entry(pay, "Hourly pay"))[..2]);
        save(
            "merge",
            &[list.entry(pay, "Pay"), list.merged(wages, "Wages", pay)],
        );
    }
}

#[test]
fn an_assignment_made_offline_to_a_merged_entry_ends_on_the_kept_one() {
    for list in &LISTS {
        for b_first in [false, true] {
            let f = fixture(list);
            let (pay, wages) = (&f.pay, &f.wages);
            // Neither device has heard of what the other does.
            list.assign(&f.b, &f.workers[2], &[wages]);
            list.save(
                &f.a,
                &[list.entry(pay, "Pay"), list.merged(wages, "Wages", pay)],
            );

            if b_first {
                let (from_a, from_b) = (f.a.drain(), f.b.drain());
                f.a.receive_all(&from_b);
                f.b.receive_all(&from_a);
            } else {
                exchange(&f.a, &f.b);
            }

            let merged = shown(&f.a, list);
            let at = format!("{} b_first={b_first}", list.part());
            assert_eq!(shown(&f.b, list), merged, "{at}");
            assert_eq!(merged["list"], json!([list.entry(pay, "Pay")]), "{at}");
            for worker in merged["workers"].as_array().unwrap() {
                assert_eq!(worker[1], json!([pay]), "{at}: {}", worker[0]);
            }
        }
    }
}

/// The Sync document still names the merged entry on the Worker who was given it offline.
#[test]
fn an_entry_a_worker_got_through_a_merge_stays_removed() {
    for list in &LISTS {
        let f = fixture(list);
        let (pay, wages) = (&f.pay, &f.wages);
        let breaks = list.add(&f.a, "Breaks");
        exchange(&f.a, &f.b);
        // Neither device has heard of what the other does.
        list.assign(&f.b, &f.workers[2], &[wages, &breaks]);
        let entries = [
            list.entry(pay, "Pay"),
            list.merged(wages, "Wages", pay),
            list.entry(&breaks, "Breaks"),
        ];
        list.save(&f.a, &entries);
        exchange(&f.a, &f.b);
        assert_eq!(held(&f.a, list, &f.workers[2]), sorted([pay, &breaks]));

        list.assign(&f.a, &f.workers[2], &[&breaks]);
        exchange(&f.a, &f.b);
        // A new entry makes the whole Worksite be stored again from the document.
        list.add(&f.b, "Parking");
        exchange(&f.a, &f.b);

        for peer in [&f.a, &f.b] {
            let at = list.part();
            assert_eq!(held(peer, list, &f.workers[2]), sorted([&breaks]), "{at}");
            // Someone else's is not taken off.
            assert_eq!(held(peer, list, &f.workers[0]), sorted([pay]), "{at}");
        }
    }
}

/// What one Worker holds of the list, in order.
fn held(peer: &Peer, list: &List, worker: &str) -> Vec<String> {
    let mut ids: Vec<String> =
        serde_json::from_value(record(peer, worker)[list.part()].clone()).unwrap();
    ids.sort();
    ids
}

fn sorted<const N: usize>(ids: [&String; N]) -> Vec<String> {
    let mut ids = ids.map(String::clone).to_vec();
    ids.sort();
    ids
}

/// The write of an entry fails after a merge has moved assignments, and telling Sync fails
/// after every row was written.
#[test]
fn a_list_save_that_fails_leaves_everything_and_sends_nothing() {
    for list in &LISTS {
        for (refused, event) in [(list.part(), "UPDATE"), ("sync_outbox", "INSERT")] {
            let f = fixture(list);
            let (pay, wages) = (&f.pay, &f.wages);
            let at = format!("{} refusing {refused}", list.part());
            let before = shown(&f.a, list);
            f.a.db
                .conn()
                .execute_batch(&format!(
                    "CREATE TEMP TRIGGER refuse BEFORE {event} ON {refused} \
                     BEGIN SELECT RAISE(ABORT, 'refused'); END"
                ))
                .unwrap();
            let entries = json!([
                list.entry(pay, "Hourly pay"),
                list.merged(wages, "Wages", pay)
            ]);
            let save = request(list.save, "", &f.a.ws, Some(entries));

            assert_eq!(dispatch(&f.a.db, &save, &RandomId).status, 500, "{at}");
            assert_eq!(shown(&f.a, list), before, "{at}");
            assert_eq!(f.a.drain().len(), 0, "{at}");

            // Nothing of the refused save, its merge included, rides along with the next one.
            f.a.db.conn().execute_batch("DROP TRIGGER refuse").unwrap();
            reaches_b_once(&f, list, &at, || {
                list.add(&f.a, "Breaks");
            });
        }
    }
}

#[test]
fn a_list_save_that_changes_nothing_sends_nothing() {
    for list in &LISTS {
        let f = fixture(list);
        let before = shown(&f.a, list);
        // Already listed, so the stored spelling stays.
        list.add(&f.a, "PAY");
        list.save(
            &f.a,
            &[list.entry(&f.pay, "Pay"), list.entry(&f.wages, "Wages")],
        );

        assert_eq!(shown(&f.a, list), before, "{}", list.part());
        assert_eq!(f.a.drain().len(), 0, "{}", list.part());
    }
}
