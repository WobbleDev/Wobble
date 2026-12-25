use super::*;
use serde_json::json;

use crate::worker_persistence::insert_bare_worker;

use crate::actions::fixtures::dispatch;
use crate::db::{open_seeded, Db};
use crate::id::{counter_id, CounterId};
use crate::test_support::request;
use crate::worksite_persistence::resolve_active_worksite;

const WORKER: &str = "w01";

fn seeded() -> (Db, CounterId, Worksite) {
    let ids = CounterId::new();
    let db = open_seeded(":memory:", &ids).unwrap();
    let worksite = resolve_active_worksite(db.conn(), None).unwrap().unwrap();
    insert_bare_worker(db.conn(), &worksite.id, WORKER, "Test Worker", "");
    (db, ids, worksite)
}

fn agitation(id: &str, text: &str) -> Agitation {
    Agitation {
        id: id.to_owned(),
        text: text.to_owned(),
    }
}

fn texts(agitations: &[Agitation]) -> Vec<&str> {
    agitations
        .iter()
        .map(|agitation| agitation.text.as_str())
        .collect()
}

fn assigned_agitation_ids(conn: &Connection) -> Vec<String> {
    let mut statement = conn
        .prepare("SELECT agitation_id FROM worker_agitations WHERE worker_id = ?1")
        .unwrap();
    statement
        .query_map([WORKER], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<String>>>()
        .unwrap()
}

#[test]
fn a_failed_insert_keeps_the_workers_existing_agitations() {
    let (db, ids, worksite) = seeded();
    let pay = create_agitation(db.conn(), &worksite, "Pay", &ids)
        .unwrap()
        .agitation;
    let hours = create_agitation(db.conn(), &worksite, "Hours", &ids)
        .unwrap()
        .agitation;
    assign_agitation(db.conn(), WORKER, &pay.id).unwrap();
    // Stands in for an I/O or disk-full error part-way through the INSERTs.
    db.conn()
        .execute_batch(
            "CREATE TRIGGER fail_insert BEFORE INSERT ON worker_agitations \
                 BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
        )
        .unwrap();

    let response = dispatch(
        &db,
        &request(
            "PATCH",
            &format!("/api/workers/{WORKER}"),
            Some(json!({ "field": "agitations", "value": [hours.id] })),
        ),
        &ids,
    );

    assert_eq!(response.status, 500);
    assert_eq!(assigned_agitation_ids(db.conn()), vec![pay.id]);
}

#[test]
fn unassign_removes_only_this_workers_link() {
    let (db, ids, worksite) = seeded();
    insert_bare_worker(db.conn(), &worksite.id, "w02", "Other Worker", "");
    let pay = create_agitation(db.conn(), &worksite, "Pay", &ids)
        .unwrap()
        .agitation;
    assert!(assign_agitation(db.conn(), WORKER, &pay.id).unwrap());
    assert!(assign_agitation(db.conn(), "w02", &pay.id).unwrap());

    assert!(unassign_agitation(db.conn(), WORKER, &pay.id).unwrap());

    assert_eq!(assigned_agitation_ids(db.conn()), Vec::<String>::new());
    let other: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM worker_agitations WHERE worker_id = 'w02'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(other, 1);
    // The shared Agitation is still the Worksite's.
    assert_eq!(
        get_agitations(db.conn(), &Some(worksite.clone())).unwrap(),
        std::slice::from_ref(&pay)
    );
    // A second unassign has nothing left to take.
    assert!(!unassign_agitation(db.conn(), WORKER, &pay.id).unwrap());
}

#[test]
fn assign_is_a_no_op_for_a_link_that_is_already_there() {
    let (db, ids, worksite) = seeded();
    let pay = create_agitation(db.conn(), &worksite, "Pay", &ids)
        .unwrap()
        .agitation;

    assert!(assign_agitation(db.conn(), WORKER, &pay.id).unwrap());
    assert!(!assign_agitation(db.conn(), WORKER, &pay.id).unwrap());
    assert_eq!(assigned_agitation_ids(db.conn()), [pay.id]);
}

#[test]
fn get_agitations_reads_nothing_without_a_worksite() {
    let (db, _ids, worksite) = seeded();
    create_agitation(db.conn(), &worksite, "Pay", &CounterId::new()).unwrap();

    assert_eq!(get_agitations(db.conn(), &None).unwrap(), Vec::new());
}

#[test]
fn creates_an_agitation_and_reports_it_as_created() {
    let (db, ids, worksite) = seeded();

    let result = create_agitation(db.conn(), &worksite, "Unpaid overtime", &ids).unwrap();

    assert!(result.created);
    assert_eq!(result.agitation.text, "Unpaid overtime");
    assert_eq!(result.agitation.id, counter_id(5));
    assert_eq!(
        get_agitations(db.conn(), &Some(worksite.clone())).unwrap(),
        [result.agitation]
    );
}

#[test]
fn returns_the_existing_agitation_when_the_worksite_already_lists_the_text() {
    let (db, ids, worksite) = seeded();
    let first = create_agitation(db.conn(), &worksite, "Unpaid overtime", &ids).unwrap();

    let second = create_agitation(db.conn(), &worksite, "unpaid OVERTIME", &ids).unwrap();

    assert!(!second.created);
    assert_eq!(second.agitation.id, first.agitation.id);
    // The stored spelling wins: the match did not overwrite it.
    assert_eq!(second.agitation.text, "Unpaid overtime");
    assert_eq!(
        get_agitations(db.conn(), &Some(worksite.clone()))
            .unwrap()
            .len(),
        1
    );
    // A matched create mints no id.
    assert_eq!(ids.next_id(), counter_id(6));
}

#[test]
fn creates_ids_the_worksite_does_not_have_yet() {
    let (db, _ids, worksite) = seeded();

    let saved = replace_agitations(
        db.conn(),
        &worksite,
        &[
            agitation("client-generated-1", "Unpaid overtime"),
            agitation("client-generated-2", "Broken rota"),
        ],
        &CounterId::new(),
    )
    .unwrap();

    assert_eq!(texts(&saved), ["Broken rota", "Unpaid overtime"]);
    assert_eq!(
        get_agitations(db.conn(), &Some(worksite.clone()))
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn mixes_new_and_existing_agitations_in_one_save() {
    let (db, ids, worksite) = seeded();
    let existing = create_agitation(db.conn(), &worksite, "Unpaid overtime", &ids)
        .unwrap()
        .agitation;

    let saved = replace_agitations(
        db.conn(),
        &worksite,
        &[existing, agitation("client-generated", "Broken rota")],
        &ids,
    )
    .unwrap();

    assert_eq!(saved.len(), 2);
    assert!(texts(&saved).contains(&"Unpaid overtime"));
    assert!(texts(&saved).contains(&"Broken rota"));
}

#[test]
fn renames_an_agitation_in_place_keeping_its_id_and_assignments() {
    let (db, ids, worksite) = seeded();
    let existing = create_agitation(db.conn(), &worksite, "Unpaid overtime", &ids)
        .unwrap()
        .agitation;
    db.conn()
        .execute(
            "INSERT INTO worker_agitations (worker_id, agitation_id) VALUES (?1, ?2)",
            params![WORKER, existing.id],
        )
        .unwrap();

    replace_agitations(
        db.conn(),
        &worksite,
        &[agitation(&existing.id, "Overtime is unpaid")],
        &ids,
    )
    .unwrap();

    assert_eq!(
        get_agitations(db.conn(), &Some(worksite.clone())).unwrap(),
        [agitation(&existing.id, "Overtime is unpaid")]
    );
    assert_eq!(assigned_agitation_ids(db.conn()), [existing.id]);
}

#[test]
fn swaps_two_texts_in_one_save_without_tripping_the_unique_constraint() {
    let (db, ids, worksite) = seeded();
    let alpha = create_agitation(db.conn(), &worksite, "Alpha", &ids)
        .unwrap()
        .agitation;
    let beta = create_agitation(db.conn(), &worksite, "Beta", &ids)
        .unwrap()
        .agitation;

    let saved = replace_agitations(
        db.conn(),
        &worksite,
        &[agitation(&alpha.id, "Beta"), agitation(&beta.id, "Alpha")],
        &ids,
    )
    .unwrap();

    assert_eq!(texts(&saved), ["Alpha", "Beta"]);
    assert_eq!(
        find_agitation_by_text(db.conn(), &worksite, "Alpha")
            .unwrap()
            .map(|agitation| agitation.id),
        Some(beta.id)
    );
}

#[test]
fn parks_every_kept_id_on_one_minted_id_each() {
    let (db, ids, worksite) = seeded();
    let alpha = create_agitation(db.conn(), &worksite, "Alpha", &ids)
        .unwrap()
        .agitation;
    let beta = create_agitation(db.conn(), &worksite, "Beta", &ids)
        .unwrap()
        .agitation;

    replace_agitations(db.conn(), &worksite, &[alpha, beta], &ids).unwrap();

    // 1-4 were the seed, 5 and 6 the two creates, 7 and 8 the two parked rows.
    assert_eq!(ids.next_id(), counter_id(9));
}

#[test]
fn deletes_an_omitted_agitation_and_the_assignments_that_pointed_at_it() {
    let (db, ids, worksite) = seeded();
    let kept = create_agitation(db.conn(), &worksite, "Kept", &ids)
        .unwrap()
        .agitation;
    let dropped = create_agitation(db.conn(), &worksite, "Dropped", &ids)
        .unwrap()
        .agitation;
    for id in [&kept.id, &dropped.id] {
        db.conn()
            .execute(
                "INSERT INTO worker_agitations (worker_id, agitation_id) VALUES (?1, ?2)",
                params![WORKER, id],
            )
            .unwrap();
    }

    replace_agitations(db.conn(), &worksite, std::slice::from_ref(&kept), &ids).unwrap();

    assert_eq!(
        get_agitations(db.conn(), &Some(worksite.clone())).unwrap(),
        std::slice::from_ref(&kept)
    );
    assert_eq!(assigned_agitation_ids(db.conn()), [kept.id]);
}

#[test]
fn can_empty_the_list() {
    let (db, ids, worksite) = seeded();
    create_agitation(db.conn(), &worksite, "Unpaid overtime", &ids).unwrap();

    assert_eq!(
        replace_agitations(db.conn(), &worksite, &[], &ids).unwrap(),
        Vec::new()
    );
}

#[test]
fn orders_by_text_ignoring_case() {
    let (db, ids, worksite) = seeded();
    for text in ["zebra crossing", "Alpha", "broken rota"] {
        create_agitation(db.conn(), &worksite, text, &ids).unwrap();
    }

    assert_eq!(
        texts(&get_agitations(db.conn(), &Some(worksite.clone())).unwrap()),
        ["Alpha", "broken rota", "zebra crossing"]
    );
}

#[test]
fn rejects_an_agitation_owned_by_another_worksite() {
    let (db, _ids, worksite) = seeded();
    db.conn()
        .execute(
            "INSERT INTO worksites (id, name, committee_goal) VALUES ('other', 'Other', 5)",
            [],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO agitations (id, worksite_id, text) VALUES ('shared', 'other', 'Pay')",
            [],
        )
        .unwrap();

    let error = replace_agitations(
        db.conn(),
        &worksite,
        &[agitation("shared", "Pay")],
        &CounterId::new(),
    )
    .unwrap_err();

    assert!(
        matches!(error, Error::Message(message) if message == "Agitation \"shared\" belongs to another Worksite.")
    );
    assert_eq!(
        get_agitations(db.conn(), &Some(worksite.clone())).unwrap(),
        Vec::new()
    );
}
