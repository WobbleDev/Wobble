use serde_json::{json, Value};

use super::*;
use crate::actions::fixtures::dispatch;
use crate::actions::{call, Call, Reply};
use crate::db::Db;
use crate::edits;
use crate::id::CounterId;
use crate::test_support::{first_worksite, request_for, seeded};
use crate::worksite_persistence::{find_worksite, list_worksites};

fn send(db: &Db, ids: &CounterId, action: &str, worksite: Option<&str>, input: Value) -> Reply {
    call(
        db,
        Call {
            action: action.to_owned(),
            input,
            worksite: worksite.map(str::to_owned),
            locale: None,
        },
        ids,
    )
}

fn done(reply: Reply) -> (Value, Option<u64>) {
    match reply {
        Reply::Done { value, edit } => (value, edit),
        Reply::Failed(failure) => panic!("expected success, got {failure:?}"),
    }
}

fn failed(reply: Reply) -> Failure {
    match reply {
        Reply::Done { value, .. } => panic!("expected failure, got {value}"),
        Reply::Failed(failure) => failure,
    }
}

fn attribute_names(db: &Db, worksite_id: &str) -> Vec<String> {
    let mut statement = db
        .conn()
        .prepare("SELECT name FROM worker_attributes WHERE worksite_id = ?1 ORDER BY position")
        .unwrap();
    statement
        .query_map([worksite_id], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<String>>>()
        .unwrap()
}

#[test]
fn counts_agree_with_each_worksites_workers() {
    let (db, ids) = seeded();
    let first = first_worksite(&db);
    let second = create_worksite_with_template(db.conn(), &ids, WorksiteTemplateLocale::En)
        .unwrap()
        .id;
    let empty = create_worksite_with_template(db.conn(), &ids, WorksiteTemplateLocale::En)
        .unwrap()
        .id;
    for (worksite, names) in [
        (&first, vec!["Worker 01"]),
        (&second, vec!["Worker 02", "Worker 03", "Worker 04"]),
    ] {
        for name in names {
            let response = dispatch(
                &db,
                &request_for(
                    "POST",
                    "/api/workers",
                    worksite,
                    Some(json!({ "name": name })),
                ),
                &ids,
            );
            assert_eq!(response.status, 201);
        }
    }

    let (value, edit) = done(send(&db, &ids, "countWorkers", None, Value::Null));
    assert_eq!(edit, None);
    let counts = value.as_array().unwrap();
    let listed: Vec<String> = list_worksites(db.conn())
        .unwrap()
        .into_iter()
        .map(|worksite| worksite.id)
        .collect();
    assert_eq!(counts.len(), 3);
    for (count, id) in counts.iter().zip(&listed) {
        assert_eq!(count["worksiteId"], json!(id));
        let (dataset, _) = done(send(&db, &ids, "loadDataset", Some(id), Value::Null));
        let workers = dataset["workers"].as_array().unwrap().len();
        assert_eq!(count["workers"], json!(workers), "worksite {id}");
    }
    assert_eq!(counts[0]["workers"], json!(1));
    assert_eq!(counts[1]["workers"], json!(3));
    assert_eq!(counts[2]["workers"], json!(0));
    assert_eq!(counts[2]["worksiteId"], json!(empty));
}

#[test]
fn load_dataset_answers_everything_in_the_named_worksite_or_the_first_when_it_is_gone() {
    let (db, ids) = seeded();
    let first = first_worksite(&db);
    let (second, _) = done(send(&db, &ids, "createWorksite", None, Value::Null));
    let second = second["id"].as_str().unwrap().to_owned();
    let save = |action: &str, input: Value| done(send(&db, &ids, action, Some(&second), input));
    save("addLanguage", json!({ "name": "Welsh" }));
    save("addAgitation", json!({ "text": "Unpaid breaks" }));
    let body = Some(json!({ "name": "Ada Lovelace" }));
    let added = dispatch(
        &db,
        &request_for("POST", "/api/workers", &second, body),
        &ids,
    );
    assert_eq!(added.status, 201);

    let load = |id: &str| done(send(&db, &ids, "loadDataset", Some(id), Value::Null)).0;
    let texts = |list: &Value, key: &str| -> Vec<String> {
        let text = |item: &Value| item[key].as_str().expect("a text").to_owned();
        list.as_array().expect("a list").iter().map(text).collect()
    };
    let dataset = load(&second);
    assert_eq!(dataset["worksite"]["id"], json!(second));
    assert_eq!(
        texts(&dataset["worksites"], "id"),
        [first.clone(), second.clone()]
    );
    assert_eq!(texts(&dataset["workers"], "name"), ["Ada Lovelace"]);
    assert_eq!(
        texts(&dataset["attributes"], "name"),
        ["Department", "Role", "Shifts"]
    );
    assert!(texts(&dataset["languages"], "name").contains(&"Welsh".to_owned()));
    assert!(texts(&dataset["agitations"], "text").contains(&"Unpaid breaks".to_owned()));

    let gone = load("no-such-worksite");
    assert_eq!(gone["worksite"]["id"], json!(first));
    assert_eq!(gone["workers"], json!([]));
    assert!(!texts(&gone["languages"], "name").contains(&"Welsh".to_owned()));
}

#[test]
fn create_worksite_uses_the_english_template_when_it_is_asked_for_or_none_is() {
    let (db, ids) = seeded();

    for (input, expected_name) in [
        (Value::Null, "My Worksite 2"),
        (json!({ "templateLocale": "en" }), "My Worksite 3"),
    ] {
        let (value, edit) = done(send(&db, &ids, "createWorksite", None, input));
        assert_eq!(edit, None);
        assert_eq!(value["name"], json!(expected_name));
        let id = value["id"].as_str().unwrap();
        assert_eq!(
            attribute_names(&db, id),
            vec!["Department", "Role", "Shifts"]
        );
    }
}

#[test]
fn create_worksite_uses_the_spanish_template_and_its_unique_name_suffix() {
    let (db, ids) = seeded();

    let (first, edit) = done(send(
        &db,
        &ids,
        "createWorksite",
        None,
        json!({ "templateLocale": "es-419" }),
    ));
    assert_eq!(edit, None);
    assert_eq!(first["name"], json!("Mi lugar de trabajo"));
    assert_eq!(first["committeeGoal"], json!(5));
    assert!(first.get("committeeTarget").is_none());
    let id = first["id"].as_str().unwrap();
    assert_eq!(
        attribute_names(&db, id),
        vec!["Departamento", "Puesto", "Turnos"]
    );

    let (second, _) = done(send(
        &db,
        &ids,
        "createWorksite",
        None,
        json!({ "templateLocale": "es-419" }),
    ));
    assert_eq!(second["name"], json!("Mi lugar de trabajo 2"));
}

#[test]
fn create_worksite_rejects_bad_template_payloads_without_creating_a_worksite() {
    let (db, ids) = seeded();
    let before = list_worksites(db.conn()).unwrap().len();

    for input in [
        json!({}),
        json!({ "templateLocale": "es" }),
        json!({ "templateLocale": "en-US" }),
        json!({ "templateLocale": 1 }),
        json!({ "templateLocale": null }),
        json!({ "templateLocale": "en", "name": "Extra" }),
        json!([]),
        json!("es-419"),
        json!(42),
    ] {
        let reply = send(&db, &ids, "createWorksite", None, input.clone());
        match reply {
            Reply::Done { value, .. } => {
                panic!("expected failure for {input:?}, got {value}");
            }
            Reply::Failed(failure) => {
                assert_eq!(failure.code, "invalid_input", "{input:?}");
            }
        }
    }

    assert_eq!(list_worksites(db.conn()).unwrap().len(), before);
}

#[test]
fn create_worksite_mints_the_next_name_and_seeds_its_attributes() {
    let (db, ids) = seeded();

    let (value, edit) = done(send(&db, &ids, "createWorksite", None, Value::Null));
    assert_eq!(edit, None);
    assert_eq!(value["name"], json!("My Worksite 2"));
    assert!(value.get("committeeTarget").is_none());
    assert_eq!(value["id"], json!("00000000-0000-4000-8000-000000000005"));
}

#[test]
fn delete_worksite_answers_the_survivor_clears_undo_and_refuses_when_empty_or_stale() {
    let (db, ids) = seeded();
    let first = first_worksite(&db);
    let (second, _) = done(send(&db, &ids, "createWorksite", None, Value::Null));
    let second = second["id"].as_str().unwrap().to_owned();

    // Save an edit so we can prove deleteWorksite ends Undo.
    let (_, edit) = done(send(
        &db,
        &ids,
        "changeWorksite",
        Some(&first),
        json!({ "name": "Before delete" }),
    ));
    let edit = edit.expect("an edit number");

    // Naming a missing worksite is refused without deleting the survivor.
    let failure = failed(send(
        &db,
        &ids,
        "deleteWorksite",
        Some("no-such-worksite"),
        Value::Null,
    ));
    assert_eq!(failure.code, "no_active_worksite");
    assert_eq!(failure.message, "There is no Active Worksite.");
    assert_eq!(list_worksites(db.conn()).unwrap().len(), 2);

    // Deleting second leaves first and clears Undo history.
    let (value, delete_edit) = done(send(
        &db,
        &ids,
        "deleteWorksite",
        Some(&second),
        Value::Null,
    ));
    assert_eq!(delete_edit, None);
    assert_eq!(value["id"], json!(first));
    assert_eq!(edits::undo(&db, "en", edit).unwrap(), None);

    // Deleting the last worksite returns null.
    let (value, _) = done(send(&db, &ids, "deleteWorksite", Some(&first), Value::Null));
    assert_eq!(value, Value::Null);

    // Deleting with none left is refused.
    let failure = failed(send(&db, &ids, "deleteWorksite", None, Value::Null));
    assert_eq!(failure.code, "no_active_worksite");
    assert_eq!(failure.message, "There is no Active Worksite.");
}

#[test]
fn change_worksite_renames_and_retargets_and_supports_undo() {
    let (db, ids) = seeded();
    let id = first_worksite(&db);

    let (value, edit) = done(send(
        &db,
        &ids,
        "changeWorksite",
        Some(&id),
        json!({ "name": "  Renamed  ", "committeeGoal": 12 }),
    ));
    assert_eq!(value["name"], json!("Renamed"));
    assert_eq!(value["committeeGoal"], json!(12));
    assert_eq!(
        find_worksite(db.conn(), &id).unwrap().unwrap().name,
        "Renamed"
    );

    edits::undo(&db, "en", edit.expect("an edit number")).unwrap();
    let restored = find_worksite(db.conn(), &id).unwrap().unwrap();
    assert_eq!(restored.name, "My Worksite");
    assert_eq!(restored.committee_goal, 5);
}

#[test]
fn change_worksite_saves_the_goal_and_answers_without_the_old_target_name() {
    let (db, ids) = seeded();
    let id = first_worksite(&db);

    let (value, _) = done(send(
        &db,
        &ids,
        "changeWorksite",
        Some(&id),
        json!({ "committeeGoal": 9 }),
    ));
    assert_eq!(value["committeeGoal"], json!(9));
    assert!(value.get("committeeTarget").is_none());
    let stored: i64 = db
        .conn()
        .query_row(
            "SELECT committee_goal FROM worksites WHERE id = ?1",
            [&id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored, 9);
}

#[test]
fn change_worksite_takes_the_lowest_and_the_highest_goal() {
    let (db, ids) = seeded();
    let id = first_worksite(&db);

    for goal in [1, 100] {
        let input = json!({ "committeeGoal": goal });
        let (value, _) = done(send(&db, &ids, "changeWorksite", Some(&id), input));
        assert_eq!(value["committeeGoal"], json!(goal));
        assert_eq!(value["name"], json!("My Worksite"));
    }
}

#[test]
fn change_worksite_refuses_unknown_fields_including_the_retired_target_name() {
    let (db, ids) = seeded();
    let id = first_worksite(&db);

    for input in [
        json!({ "committeeTarget": 7 }),
        json!({ "committeeGoal": 7, "committeeTarget": 7 }),
        json!({ "name": "Renamed", "committeeTarget": 7 }),
    ] {
        let failure = failed(send(&db, &ids, "changeWorksite", Some(&id), input));
        assert_eq!(failure.code, "invalid_input");
    }
    let stored: i64 = db
        .conn()
        .query_row(
            "SELECT committee_goal FROM worksites WHERE id = ?1",
            [&id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored, 5);
    assert_eq!(
        find_worksite(db.conn(), &id).unwrap().unwrap().name,
        "My Worksite"
    );
}

#[test]
fn change_worksite_rolls_back_the_name_when_the_goal_write_fails() {
    let (db, ids) = seeded();
    let id = first_worksite(&db);
    // Stands in for an I/O error on the second write.
    db.conn()
        .execute_batch(
            "CREATE TRIGGER fail_goal BEFORE UPDATE OF committee_goal ON worksites \
                 BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
        )
        .unwrap();

    let failure = failed(send(
        &db,
        &ids,
        "changeWorksite",
        Some(&id),
        json!({ "name": "Renamed", "committeeGoal": 12 }),
    ));
    assert_eq!(failure.code, "database");
    assert_eq!(
        find_worksite(db.conn(), &id).unwrap().unwrap().name,
        "My Worksite"
    );
}

#[test]
fn change_worksite_validates_every_field_before_writing_any_of_them() {
    let (db, ids) = seeded();
    let id = first_worksite(&db);

    let failure = failed(send(
        &db,
        &ids,
        "changeWorksite",
        Some(&id),
        json!({ "name": "Renamed", "committeeGoal": 0 }),
    ));
    assert_eq!(failure.code, "invalid_input");
    assert_eq!(failure.message, COMMITTEE_GOAL_MESSAGE);
    assert_eq!(
        find_worksite(db.conn(), &id).unwrap().unwrap().name,
        "My Worksite"
    );

    let failure = failed(send(
        &db,
        &ids,
        "changeWorksite",
        Some(&id),
        json!({ "name": "Renamed", "committeeGoal": 101 }),
    ));
    assert_eq!(failure.code, "invalid_input");
    assert_eq!(failure.message, COMMITTEE_GOAL_MESSAGE);

    let failure = failed(send(
        &db,
        &ids,
        "changeWorksite",
        Some(&id),
        json!({ "name": "   ", "committeeGoal": 0 }),
    ));
    assert_eq!(failure.code, "invalid_input");
    assert_eq!(failure.message, WORKSITE_NAME_REQUIRED_MESSAGE);
    assert_eq!(
        find_worksite(db.conn(), &id).unwrap().unwrap().name,
        "My Worksite"
    );
}

#[test]
fn change_worksite_rejects_missing_or_malformed_input() {
    let (db, ids) = seeded();
    let id = first_worksite(&db);

    let failure = failed(send(&db, &ids, "changeWorksite", Some(&id), json!({})));
    assert_eq!(failure.code, "invalid_input");
    assert_eq!(failure.message, PROVIDE_WORKSITE_FIELD_MESSAGE);

    for input in [
        Value::Null,
        json!(42),
        json!([]),
        json!({ "committeeGoal": 1.5 }),
    ] {
        let failure = failed(send(&db, &ids, "changeWorksite", Some(&id), input.clone()));
        assert_eq!(failure.code, "invalid_input", "{input:?}");
    }
}

#[test]
fn change_worksite_without_an_active_worksite_is_refused() {
    let (db, ids) = seeded();
    let id = first_worksite(&db);
    worksite_persistence::delete_worksite(db.conn(), &id).unwrap();

    let failure = failed(send(
        &db,
        &ids,
        "changeWorksite",
        Some(&id),
        json!({ "name": "X" }),
    ));
    assert_eq!(failure.code, "no_active_worksite");
    assert_eq!(failure.message, "There is no Active Worksite.");
}

#[test]
fn choose_worksite_validates_and_looks_up_the_requested_id() {
    let (db, ids) = seeded();
    let first = first_worksite(&db);
    let (second, _) = done(send(&db, &ids, "createWorksite", None, Value::Null));
    let second = second["id"].as_str().unwrap().to_owned();

    let (value, edit) = done(send(
        &db,
        &ids,
        "chooseWorksite",
        None,
        json!({ "id": second }),
    ));
    assert_eq!(edit, None);
    assert_eq!(value["id"], json!(second));

    let failure = failed(send(
        &db,
        &ids,
        "chooseWorksite",
        None,
        json!({ "id": "   " }),
    ));
    assert_eq!(failure.code, "invalid_input");
    assert_eq!(failure.message, WORKSITE_ID_REQUIRED_MESSAGE);

    for input in [
        json!({}),
        json!({ "id": 42 }),
        json!({ "id": "x", "extra": true }),
        json!([]),
        json!("ghost"),
    ] {
        let failure = failed(send(&db, &ids, "chooseWorksite", None, input.clone()));
        assert_eq!(failure.code, "invalid_input", "{input:?}");
    }

    let failure = failed(send(
        &db,
        &ids,
        "chooseWorksite",
        None,
        json!({ "id": "ghost" }),
    ));
    assert_eq!(failure.code, "worksite_not_found");
    assert_eq!(failure.message, "Worksite \"ghost\" does not exist.");
    assert!(find_worksite(db.conn(), &first).unwrap().is_some());
}
