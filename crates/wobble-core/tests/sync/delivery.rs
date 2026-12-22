//! The same edits, delivered many times in many orders, end in the same place.
//!
//! Peer A makes `EDITS` edits. Each seed gives one order in which every change arrives
//! `REPEATS` times at a fresh copy of peer B, held as a database file. Single cases, such as
//! one change overtaking another, are covered in `crdt.rs` and `convergence.rs`.

use serde_json::{json, Value};

use wobble_core::db::Db;
use wobble_core::sync::capture::load_device_identity;

use crate::common::{remove_database, temp_db_path};
use crate::peers::{exchange, pair, Peer};

const EDITS: usize = 12;
const REPEATS: usize = 3;
const SEEDS: std::ops::RangeInclusive<u64> = 1..=50;

/// Whether peer B keeps its database open for a whole order, or closes it and opens it
/// again after every delivery, as it would between two runs of the app.
#[derive(Clone, Copy)]
enum Between {
    StayOpen,
    Reopen,
}

#[test]
fn every_delivery_order_ends_with_what_peer_a_holds() {
    run("delivery-open.sqlite", Between::StayOpen);
}

#[test]
fn every_delivery_order_ends_the_same_when_the_database_is_reopened_between_deliveries() {
    run("delivery-reopen.sqlite", Between::Reopen);
}

fn run(file: &str, between: Between) {
    let (a, b) = pair();
    // B's own unshared Worksite would be the one difference between the two datasets.
    b.db.conn()
        .execute("DELETE FROM worksites WHERE id != ?1", [&b.ws])
        .unwrap();
    let [ada, bea, cam] = shared_workers(&a);
    exchange(&a, &b);

    // B is in the middle of editing a Worker whom A changes but does not delete.
    let draft_path = format!("/api/worker-drafts/{ada}");
    let mut update = dataset(&b)["workers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|worker| worker["id"] == ada.as_str())
        .unwrap()
        .clone();
    update.as_object_mut().unwrap().remove("id");
    update["phone"] = json!("(555) 010-0105");
    let typed =
        json!({ "update": update, "pendingNote": { "text": "Not sent yet" }, "base": null });
    b.call("PUT", &draft_path, Some(typed));
    let draft = b.call("GET", &draft_path, None);
    assert_eq!(draft["draft"]["update"]["phone"], "(555) 010-0105");

    make_edits(&a, &ada, &bea, &cam);
    let changes = a.drain();
    assert_eq!(changes.len(), EDITS, "each edit sends one change");
    let want = dataset(&a);
    assert_ne!(dataset(&b), want, "B has yet to receive the edits");

    // B as it is now, saved to a file that every order starts from.
    let start = temp_db_path(file);
    remove_database(&start);
    b.db.conn().execute("VACUUM INTO ?1", [&start]).unwrap();

    let worksite_id = a.ws.as_str();
    let deliver = |seed: u64, copy: &str| {
        let order = shuffled(seed);
        let context = format!("seed {seed}, order of edits {order:?}");
        remove_database(copy);
        std::fs::copy(&start, copy).unwrap();

        let mut peer = open(copy, worksite_id);
        for &edit in &order {
            if let Err(error) = peer.receive(&changes[edit - 1]) {
                panic!("{context}: edit {edit} was refused: {error}");
            }
            if let Between::Reopen = between {
                drop(peer);
                peer = open(copy, worksite_id);
            }
        }

        assert_eq!(dataset(&peer), want, "{context}");
        assert_eq!(peer.call("GET", &draft_path, None), draft, "{context}");
        let waiting: i64 = peer
            .db
            .conn()
            .query_row("SELECT count(*) FROM sync_pending_envelopes", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(waiting, 0, "{context}: changes still held");
    };

    // Each order has its own copy of the file, so they can be delivered side by side.
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    std::thread::scope(|scope| {
        for thread in 0..threads {
            let copy = temp_db_path(&format!("copy-{thread}-of-{file}"));
            let deliver = &deliver;
            scope.spawn(move || {
                for seed in SEEDS.skip(thread).step_by(threads) {
                    deliver(seed, &copy);
                }
                remove_database(&copy);
            });
        }
    });

    remove_database(&start);
}

fn open(path: &str, worksite_id: &str) -> Peer {
    let db = Db::open_legacy_fixture(path).unwrap();
    let identity = load_device_identity(db.conn()).unwrap().unwrap();
    Peer {
        db,
        ws: worksite_id.to_owned(),
        identity,
    }
}

fn dataset(peer: &Peer) -> Value {
    peer.call("GET", "/api/dataset", None)
}

/// What both peers hold before the edits: three Workers, two of them related, and a
/// Department with an answer to choose.
fn shared_workers(a: &Peer) -> [String; 3] {
    let answers = json!([{ "id": "d-foh", "value": "Front of House" }]);
    let department = json!([
        { "id": "dept", "name": "Department", "kind": "category", "options": answers }
    ]);
    a.call("PUT", "/api/attributes", Some(department));
    let workers = ["Ada Example", "Bea Example", "Cam Example"].map(|name| a.add_worker(name));
    relationship(a, &workers[0], "add", &workers[1]);
    workers
}

/// `EDITS` requests of different kinds. Several only make sense after an earlier one: the
/// second Assessment, the edits of the new Worker and the use of the new list entries.
fn make_edits(a: &Peer, ada: &str, bea: &str, cam: &str) {
    a.patch(ada, "assessment", json!("Leader"));
    a.patch(ada, "assessment", json!("Supporter"));
    let dee = a.add_worker("Dee Example");
    a.patch(&dee, "email", json!("dee@example.test"));
    let agitation = a.call("POST", "/api/agitations", Some(json!({ "text": "Pay" })));
    let agitation = json!({ "id": agitation["agitation"]["id"] });
    let assign = json!({ "field": "agitations", "action": "assign", "value": agitation });
    a.call("PATCH", &format!("/api/workers/{ada}"), Some(assign));
    let language = a.call("POST", "/api/languages", Some(json!({ "name": "Tagalog" })));
    a.patch(&dee, "languages", json!([language["language"]["id"]]));
    let answer = json!({ "attributeId": "dept", "value": "d-foh" });
    a.call("PATCH", &format!("/api/workers/{ada}"), Some(answer));
    let note = json!({ "text": "Asked about the schedule" });
    let add_note = json!({ "field": "notes", "action": "add", "value": note });
    a.call("PATCH", &format!("/api/workers/{dee}"), Some(add_note));
    a.call("DELETE", &format!("/api/workers/{cam}"), None);
    relationship(a, ada, "remove", bea);
}

fn relationship(peer: &Peer, worker: &str, action: &str, other: &str) {
    let value = json!({ "id": other });
    let body = json!({ "field": "relationships", "action": action, "value": value });
    peer.call("PATCH", &format!("/api/workers/{worker}"), Some(body));
}

/// Every edit number `REPEATS` times, shuffled by `seed` (Fisher-Yates over SplitMix64,
/// written out so that a seed means the same order on every machine and library version).
fn shuffled(seed: u64) -> Vec<usize> {
    let mut order: Vec<usize> = (1..=EDITS).flat_map(|edit| [edit; REPEATS]).collect();
    let mut state = seed;
    for last in (1..order.len()).rev() {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut random = state;
        random = (random ^ (random >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        random = (random ^ (random >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        random ^= random >> 31;
        order.swap(last, (random % (last as u64 + 1)) as usize);
    }
    order
}
