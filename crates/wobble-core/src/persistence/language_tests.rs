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

fn language(id: &str, name: &str) -> Language {
    Language {
        id: id.to_owned(),
        name: name.to_owned(),
    }
}

fn names(languages: &[Language]) -> Vec<&str> {
    languages
        .iter()
        .map(|language| language.name.as_str())
        .collect()
}

fn assigned_language_ids(conn: &Connection) -> Vec<String> {
    let mut statement = conn
        .prepare("SELECT language_id FROM worker_languages WHERE worker_id = ?1")
        .unwrap();
    statement
        .query_map([WORKER], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<String>>>()
        .unwrap()
}

#[test]
fn a_failed_insert_keeps_the_workers_existing_languages() {
    let (db, ids, worksite) = seeded();
    let first = create_language(db.conn(), &worksite, "Alpha", &ids)
        .unwrap()
        .language;
    let second = create_language(db.conn(), &worksite, "Beta", &ids)
        .unwrap()
        .language;
    save_worker_languages(
        db.conn(),
        &worksite,
        WORKER,
        std::slice::from_ref(&first.id),
    )
    .unwrap();
    // Stands in for an I/O or disk-full error part-way through the INSERTs.
    db.conn()
        .execute_batch(
            "CREATE TRIGGER fail_insert BEFORE INSERT ON worker_languages \
                 BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
        )
        .unwrap();

    let response = dispatch(
        &db,
        &request(
            "PATCH",
            &format!("/api/workers/{WORKER}"),
            Some(json!({ "field": "languages", "value": [second.id] })),
        ),
        &ids,
    );

    assert_eq!(response.status, 500);
    assert_eq!(assigned_language_ids(db.conn()), vec![first.id]);
}

#[test]
fn get_languages_reads_nothing_without_a_worksite() {
    let (db, _ids, worksite) = seeded();
    create_language(db.conn(), &worksite, "Spanish", &CounterId::new()).unwrap();

    assert_eq!(get_languages(db.conn(), &None).unwrap(), Vec::new());
}

#[test]
fn creates_a_language_and_reports_it_as_created() {
    let (db, ids, worksite) = seeded();

    let result = create_language(db.conn(), &worksite, "Spanish", &ids).unwrap();

    assert!(result.created);
    assert_eq!(result.language.name, "Spanish");
    assert_eq!(result.language.id, counter_id(5));
    assert_eq!(
        get_languages(db.conn(), &Some(worksite.clone())).unwrap(),
        [result.language]
    );
}

#[test]
fn returns_the_existing_language_when_the_worksite_already_lists_the_name() {
    let (db, ids, worksite) = seeded();
    let first = create_language(db.conn(), &worksite, "Spanish", &ids).unwrap();

    let second = create_language(db.conn(), &worksite, "spanish", &ids).unwrap();

    assert!(!second.created);
    assert_eq!(second.language.id, first.language.id);
    // The stored spelling wins: the match did not overwrite it.
    assert_eq!(second.language.name, "Spanish");
    assert_eq!(
        get_languages(db.conn(), &Some(worksite.clone()))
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

    let saved = replace_languages(
        db.conn(),
        &worksite,
        &[
            language("client-generated-1", "Spanish"),
            language("client-generated-2", "Polish"),
        ],
        &CounterId::new(),
    )
    .unwrap();

    assert_eq!(names(&saved), ["Polish", "Spanish"]);
    assert_eq!(
        get_languages(db.conn(), &Some(worksite.clone()))
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn mixes_new_and_existing_languages_in_one_save() {
    let (db, ids, worksite) = seeded();
    let existing = create_language(db.conn(), &worksite, "Spanish", &ids)
        .unwrap()
        .language;

    let saved = replace_languages(
        db.conn(),
        &worksite,
        &[existing, language("client-generated", "Polish")],
        &ids,
    )
    .unwrap();

    assert_eq!(saved.len(), 2);
    assert!(names(&saved).contains(&"Spanish"));
    assert!(names(&saved).contains(&"Polish"));
}

#[test]
fn renames_a_language_in_place_keeping_its_id_and_assignments() {
    let (db, ids, worksite) = seeded();
    let existing = create_language(db.conn(), &worksite, "Spanish", &ids)
        .unwrap()
        .language;
    db.conn()
        .execute(
            "INSERT INTO worker_languages (worker_id, language_id) VALUES (?1, ?2)",
            params![WORKER, existing.id],
        )
        .unwrap();

    replace_languages(
        db.conn(),
        &worksite,
        &[language(&existing.id, "Castilian")],
        &ids,
    )
    .unwrap();

    assert_eq!(
        get_languages(db.conn(), &Some(worksite.clone())).unwrap(),
        [language(&existing.id, "Castilian")]
    );
    assert_eq!(assigned_language_ids(db.conn()), [existing.id]);
}

#[test]
fn swaps_two_names_in_one_save_without_tripping_the_unique_constraint() {
    let (db, ids, worksite) = seeded();
    let alpha = create_language(db.conn(), &worksite, "Alpha", &ids)
        .unwrap()
        .language;
    let beta = create_language(db.conn(), &worksite, "Beta", &ids)
        .unwrap()
        .language;

    let saved = replace_languages(
        db.conn(),
        &worksite,
        &[language(&alpha.id, "Beta"), language(&beta.id, "Alpha")],
        &ids,
    )
    .unwrap();

    assert_eq!(names(&saved), ["Alpha", "Beta"]);
    assert_eq!(
        find_language_by_name(db.conn(), &worksite, "Alpha")
            .unwrap()
            .map(|language| language.id),
        Some(beta.id)
    );
}

#[test]
fn parks_every_kept_id_on_one_minted_id_each() {
    let (db, ids, worksite) = seeded();
    let alpha = create_language(db.conn(), &worksite, "Alpha", &ids)
        .unwrap()
        .language;
    let beta = create_language(db.conn(), &worksite, "Beta", &ids)
        .unwrap()
        .language;

    replace_languages(db.conn(), &worksite, &[alpha, beta], &ids).unwrap();

    // 1-4 were the seed, 5 and 6 the two creates, 7 and 8 the two parked rows.
    assert_eq!(ids.next_id(), counter_id(9));
}

#[test]
fn deletes_an_omitted_language_and_the_assignments_that_pointed_at_it() {
    let (db, ids, worksite) = seeded();
    let kept = create_language(db.conn(), &worksite, "Kept", &ids)
        .unwrap()
        .language;
    let dropped = create_language(db.conn(), &worksite, "Dropped", &ids)
        .unwrap()
        .language;
    for id in [&kept.id, &dropped.id] {
        db.conn()
            .execute(
                "INSERT INTO worker_languages (worker_id, language_id) VALUES (?1, ?2)",
                params![WORKER, id],
            )
            .unwrap();
    }

    replace_languages(db.conn(), &worksite, std::slice::from_ref(&kept), &ids).unwrap();

    assert_eq!(
        get_languages(db.conn(), &Some(worksite.clone())).unwrap(),
        std::slice::from_ref(&kept)
    );
    assert_eq!(assigned_language_ids(db.conn()), [kept.id]);
}

#[test]
fn can_empty_the_list() {
    let (db, ids, worksite) = seeded();
    create_language(db.conn(), &worksite, "Spanish", &ids).unwrap();

    assert_eq!(
        replace_languages(db.conn(), &worksite, &[], &ids).unwrap(),
        Vec::new()
    );
}

#[test]
fn orders_by_name_ignoring_case() {
    let (db, ids, worksite) = seeded();
    for name in ["zulu", "Alpha", "polish"] {
        create_language(db.conn(), &worksite, name, &ids).unwrap();
    }

    assert_eq!(
        names(&get_languages(db.conn(), &Some(worksite.clone())).unwrap()),
        ["Alpha", "polish", "zulu"]
    );
}

#[test]
fn rejects_a_language_owned_by_another_worksite() {
    let (db, _ids, worksite) = seeded();
    db.conn()
        .execute(
            "INSERT INTO worksites (id, name, committee_goal) VALUES ('other', 'Other', 5)",
            [],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO languages (id, worksite_id, name) VALUES ('shared', 'other', 'Polish')",
            [],
        )
        .unwrap();

    let error = replace_languages(
        db.conn(),
        &worksite,
        &[language("shared", "Polish")],
        &CounterId::new(),
    )
    .unwrap_err();

    assert!(
        matches!(error, Error::Message(message) if message == "Language \"shared\" belongs to another Worksite.")
    );
    assert_eq!(
        get_languages(db.conn(), &Some(worksite.clone())).unwrap(),
        Vec::new()
    );
}
