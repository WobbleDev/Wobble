//! Worker edits that nothing else shows to reach a second device. Each case creates its
//! data on peer A, shares it, makes one edit through the router, shares again and reads
//! what both peers stored.

use serde_json::{json, Value};

use crate::peers::{exchange, pair, Peer};

struct Case {
    /// Creates the data on A and returns the ids the request and the check need.
    setup: fn(&Peer) -> Vec<String>,
    /// The method, path and body of the one edit.
    request: fn(&Peer, &[String]) -> (&'static str, String, Value),
    /// The stored values the edit changes, as one peer holds them.
    check: fn(&Peer, &[String]) -> Value,
    before: Value,
    after: Value,
}

fn run(case: Case) {
    let (a, b) = pair();
    let ids = (case.setup)(&a);
    exchange(&a, &b);

    assert_ne!(case.before, case.after);
    assert_eq!((case.check)(&a, &ids), case.before, "A before the edit");
    assert_eq!((case.check)(&b, &ids), case.before, "B before the edit");

    let (method, path, body) = (case.request)(&a, &ids);
    a.call(method, &path, Some(body));
    exchange(&a, &b);

    assert_eq!((case.check)(&a, &ids), case.after, "A after the edit");
    assert_eq!((case.check)(&b, &ids), case.after, "B after the edit");
}

/// One test per row, named for the function in `service.rs` whose edit it protects.
macro_rules! cases {
    ($($name:ident: $case:expr,)*) => {$(
        #[test]
        fn $name() {
            run($case);
        }
    )*};
}

cases! {
    update_worker: Case {
        setup: |a| vec![a.add_worker("Ada Example")],
        request: |a, ids| {
            // The whole record as A holds it, with its contact details and Assessment changed.
            let mut record = a.call("GET", "/api/dataset", None)["workers"]
                .as_array()
                .unwrap()
                .iter()
                .find(|worker| worker["id"] == ids[0].as_str())
                .unwrap()
                .clone();
            record.as_object_mut().unwrap().remove("id");
            record["name"] = json!("Ada Renamed");
            record["email"] = json!("ada@example.test");
            record["phone"] = json!("(555) 010-0101");
            record["assessment"] = json!("Supporter");
            ("PUT", format!("/api/workers/{}", ids[0]), record)
        },
        check: |peer, ids| {
            json!(["name", "email", "phone", "assessment"]
                .map(|column| peer.worker(&ids[0], column)))
        },
        before: json!(["Ada Example", "", "", "Unassessed"]),
        after: json!(["Ada Renamed", "ada@example.test", "(555) 010-0101", "Supporter"]),
    },
    update_worker_assessment: Case {
        setup: |a| vec![a.add_worker("Ada Example")],
        request: |_, ids| patch(&ids[0], json!({ "field": "assessment", "value": "Leader" })),
        check: |peer, ids| json!(peer.worker(&ids[0], "assessment")),
        before: json!("Unassessed"),
        after: json!("Leader"),
    },
    save_worker_notes: Case {
        setup: |a| vec![a.add_worker("Ada Example")],
        request: |_, ids| {
            let note = json!({ "text": "Asked about the schedule" });
            patch(&ids[0], json!({ "field": "notes", "action": "add", "value": note }))
        },
        check: |peer, ids| {
            strings(
                peer,
                "SELECT json_extract(note.value, '$.text') \
                 FROM workers, json_each(workers.notes) AS note WHERE workers.id = ?1",
                &ids[0],
            )
        },
        before: json!([]),
        after: json!(["Asked about the schedule"]),
    },
    update_worker_agitations: Case {
        setup: |a| {
            let worker = a.add_worker("Ada Example");
            let agitation = a.call("POST", "/api/agitations", Some(json!({ "text": "Pay" })));
            let agitation = agitation["agitation"]["id"].as_str().unwrap().to_owned();
            vec![worker, agitation]
        },
        request: |_, ids| patch(&ids[0], json!({ "field": "agitations", "value": [ids[1]] })),
        check: |peer, ids| {
            strings(
                peer,
                "SELECT text FROM worker_agitations JOIN agitations ON id = agitation_id \
                 WHERE worker_id = ?1",
                &ids[0],
            )
        },
        before: json!([]),
        after: json!(["Pay"]),
    },
    add_worker_relationship: Case {
        setup: |a| vec![a.add_worker("Ada Example"), a.add_worker("Bea Example")],
        request: |_, ids| relationship(&ids[0], "add", &ids[1]),
        check: |peer, ids| json!([related(peer, &ids[0]), related(peer, &ids[1])]),
        before: json!([[], []]),
        after: json!([["Bea Example"], ["Ada Example"]]),
    },
    remove_worker_relationship: Case {
        setup: |a| {
            let ids = vec![a.add_worker("Ada Example"), a.add_worker("Bea Example")];
            let (method, path, body) = relationship(&ids[0], "add", &ids[1]);
            a.call(method, &path, Some(body));
            ids
        },
        request: |_, ids| relationship(&ids[0], "remove", &ids[1]),
        check: |peer, ids| json!([related(peer, &ids[0]), related(peer, &ids[1])]),
        before: json!([["Bea Example"], ["Ada Example"]]),
        after: json!([[], []]),
    },
    import_reviewed_rows: Case {
        setup: |_| Vec::new(),
        request: |_, _| {
            let contacts = json!([
                { "name": "Cam Example", "email": "cam@example.test", "phone": "555-010-0102" },
                { "name": "Dee Example", "email": "dee@example.test", "phone": "555-010-0103" },
            ]);
            ("POST", "/api/workers".to_owned(), json!({ "contacts": contacts }))
        },
        // The import chooses the ids, so the two Workers are found by name.
        check: |peer, _| {
            json!(["Cam Example", "Dee Example"].map(|name| {
                strings(
                    peer,
                    "SELECT name || ', ' || email || ', ' || phone FROM workers WHERE name = ?1",
                    name,
                )
            }))
        },
        before: json!([[], []]),
        after: json!([
            ["Cam Example, cam@example.test, (555) 010-0102"],
            ["Dee Example, dee@example.test, (555) 010-0103"],
        ]),
    },
}

fn patch(worker: &str, body: Value) -> (&'static str, String, Value) {
    ("PATCH", format!("/api/workers/{worker}"), body)
}

fn relationship(worker: &str, action: &str, other: &str) -> (&'static str, String, Value) {
    let value = json!({ "id": other });
    patch(
        worker,
        json!({ "field": "relationships", "action": action, "value": value }),
    )
}

/// The first column of every row `sql` finds for `key`.
fn strings(peer: &Peer, sql: &str, key: &str) -> Value {
    let conn = peer.db.conn();
    let mut statement = conn.prepare(sql).unwrap();
    let rows = statement
        .query_map([key], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    json!(rows)
}

/// The names of the Workers this one has a Relationship with, whichever side it is stored on.
fn related(peer: &Peer, worker: &str) -> Value {
    strings(
        peer,
        "SELECT workers.name FROM worker_relationships AS pair JOIN workers ON workers.id = \
         CASE ?1 WHEN pair.worker_a_id THEN pair.worker_b_id ELSE pair.worker_a_id END \
         WHERE ?1 IN (pair.worker_a_id, pair.worker_b_id) ORDER BY workers.name",
        worker,
    )
}
