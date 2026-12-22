use super::*;
use crate::worker_persistence::insert_bare_worker;

use crate::attribute_migration::StoredAnswer;
use crate::db::{open_seeded, Db};
use crate::id::{counter_id, CounterId};
use crate::worksite_persistence::resolve_active_worksite;

fn seeded() -> (Db, CounterId, Worksite) {
    let ids = CounterId::new();
    let db = open_seeded(":memory:", &ids).unwrap();
    let worksite = resolve_active_worksite(db.conn(), None).unwrap().unwrap();
    (db, ids, worksite)
}

fn attribute(id: &str, name: &str, kind: &str, options: &[&str]) -> WorkerAttributeDefinition {
    WorkerAttributeDefinition {
        id: id.to_owned(),
        name: name.to_owned(),
        kind: kind.to_owned(),
        options: options
            .iter()
            .map(|option| StoredAnswer {
                id: format!("{id}:{option}"),
                value: (*option).to_owned(),
                parent_id: None,
                mode: None,
                abbreviation: None,
                abbreviation_origin: None,
                merged_into: None,
            })
            .collect(),
    }
}

/// The Seed ships attributes without options; tests that store values need some.
fn give_department_options(conn: &Connection) {
    conn.execute(
        "UPDATE worker_attributes SET options = '[{\"id\":\"dept-front\",\"value\":\"Front of House\"},{\"id\":\"dept-back\",\"value\":\"Back of House\"},{\"id\":\"dept-middle\",\"value\":\"Middle of House\"}]' WHERE name = 'Department'",
        [],
    )
    .unwrap();
}

fn add_worker(conn: &Connection, worksite_id: &str, id: &str) {
    insert_bare_worker(conn, worksite_id, id, "W", "");
}

fn set_value(conn: &Connection, worker_id: &str, attribute_id: &str, value: &Value) {
    conn.execute(
        "INSERT INTO worker_attribute_values (worker_id, attribute_id, value) VALUES (?1, ?2, ?3)",
        params![
            worker_id,
            attribute_id,
            serde_json::to_string(value).unwrap()
        ],
    )
    .unwrap();
}

fn total_changes(conn: &Connection) -> i64 {
    conn.query_row("SELECT total_changes()", [], |row| row.get(0))
        .unwrap()
}

fn stored_name(conn: &Connection, id: &str) -> Option<String> {
    conn.query_row(
        "SELECT name FROM worker_attributes WHERE id = ?1",
        params![id],
        |row| row.get(0),
    )
    .optional()
    .unwrap()
}

fn stored_kind_and_options(conn: &Connection, id: &str) -> Option<(String, String)> {
    conn.query_row(
        "SELECT kind, options FROM worker_attributes WHERE id = ?1",
        params![id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .optional()
    .unwrap()
}

fn stored_value(conn: &Connection, worker_id: &str, attribute_id: &str) -> Option<Value> {
    conn.query_row(
        "SELECT value FROM worker_attribute_values WHERE worker_id = ?1 AND attribute_id = ?2",
        params![worker_id, attribute_id],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .unwrap()
    .map(|raw| serde_json::from_str(&raw).unwrap())
}

fn attribute_ids(conn: &Connection, worksite_id: &str) -> Vec<String> {
    let mut statement = conn
        .prepare("SELECT id FROM worker_attributes WHERE worksite_id = ?1 ORDER BY position, rowid")
        .unwrap();
    statement
        .query_map([worksite_id], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<String>>>()
        .unwrap()
}

#[test]
fn reads_the_seeded_configuration_and_nothing_for_no_worksite() {
    let (db, _ids, worksite) = seeded();

    let expected = vec![
        attribute(&counter_id(2), "Department", "category", &[]),
        attribute(&counter_id(3), "Role", "category", &[]),
        attribute(&counter_id(4), "Shifts", "tag", &[]),
    ];

    assert_eq!(
        get_worker_attributes(db.conn(), &Some(worksite.clone())).unwrap(),
        expected
    );
    assert_eq!(get_worker_attributes(db.conn(), &None).unwrap(), Vec::new());
}

#[test]
fn re_saves_an_unchanged_configuration_without_writing_anything() {
    let (db, _ids, worksite) = seeded();
    add_worker(db.conn(), &worksite.id, "w1");
    let before = total_changes(db.conn());

    let attributes = get_worker_attributes(db.conn(), &Some(worksite.clone())).unwrap();
    let replaced =
        replace_worker_attributes(db.conn(), &worksite, &attributes, &CounterId::new()).unwrap();

    assert_eq!(replaced, attributes);
    assert_eq!(total_changes(db.conn()), before);
}

#[test]
fn renames_an_attribute_without_touching_its_values() {
    let (db, _ids, worksite) = seeded();
    add_worker(db.conn(), &worksite.id, "w1");
    let department = counter_id(2);
    set_value(db.conn(), "w1", &department, &json!("dept-front"));

    let attributes = get_worker_attributes(db.conn(), &Some(worksite.clone())).unwrap();
    let renamed: Vec<WorkerAttributeDefinition> = attributes
        .into_iter()
        .map(|candidate| {
            if candidate.id == department {
                WorkerAttributeDefinition {
                    name: "Renamed".to_owned(),
                    ..candidate
                }
            } else {
                candidate
            }
        })
        .collect();

    let before = total_changes(db.conn());
    replace_worker_attributes(db.conn(), &worksite, &renamed, &CounterId::new()).unwrap();

    assert_eq!(stored_name(db.conn(), &department).unwrap(), "Renamed");
    assert_eq!(
        stored_value(db.conn(), "w1", &department),
        Some(json!("dept-front"))
    );
    // The blank-name parking update plus the definition upsert, and nothing else.
    assert_eq!(total_changes(db.conn()), before + 2);
}

#[test]
fn seeds_empty_values_for_a_new_attribute_on_every_worker() {
    let (db, _ids, worksite) = seeded();
    add_worker(db.conn(), &worksite.id, "w1");
    add_worker(db.conn(), &worksite.id, "w2");
    let mut incoming = get_worker_attributes(db.conn(), &Some(worksite.clone())).unwrap();
    incoming.push(attribute("new-attribute", "New Attribute", "tag", &["x"]));

    let before = total_changes(db.conn());
    replace_worker_attributes(db.conn(), &worksite, &incoming, &CounterId::new()).unwrap();

    assert!(attribute_ids(db.conn(), &worksite.id).contains(&"new-attribute".to_owned()));
    assert_eq!(
        stored_value(db.conn(), "w1", "new-attribute"),
        Some(json!([]))
    );
    assert_eq!(
        stored_value(db.conn(), "w2", "new-attribute"),
        Some(json!([]))
    );
    // One definition upsert plus one value upsert per worker.
    assert_eq!(total_changes(db.conn()), before + 3);
}

#[test]
fn deletes_a_definition_and_cascades_its_values_away() {
    let (db, _ids, worksite) = seeded();
    add_worker(db.conn(), &worksite.id, "w1");
    let department = counter_id(2);
    set_value(db.conn(), "w1", &department, &json!("dept-front"));

    let kept: Vec<WorkerAttributeDefinition> =
        get_worker_attributes(db.conn(), &Some(worksite.clone()))
            .unwrap()
            .into_iter()
            .filter(|candidate| candidate.id != department)
            .collect();
    replace_worker_attributes(db.conn(), &worksite, &kept, &CounterId::new()).unwrap();

    assert!(!attribute_ids(db.conn(), &worksite.id).contains(&department));
    assert_eq!(stored_value(db.conn(), "w1", &department), None);
}

#[test]
fn converts_a_category_value_to_a_tag_value_end_to_end() {
    let (db, _ids, worksite) = seeded();
    give_department_options(db.conn());
    add_worker(db.conn(), &worksite.id, "w1");
    let department = counter_id(2);
    set_value(db.conn(), "w1", &department, &json!("dept-front"));

    let converted: Vec<WorkerAttributeDefinition> =
        get_worker_attributes(db.conn(), &Some(worksite.clone()))
            .unwrap()
            .into_iter()
            .map(|candidate| {
                if candidate.id == department {
                    WorkerAttributeDefinition {
                        kind: "tag".to_owned(),
                        ..candidate
                    }
                } else {
                    candidate
                }
            })
            .collect();
    replace_worker_attributes(db.conn(), &worksite, &converted, &CounterId::new()).unwrap();

    assert_eq!(
        stored_value(db.conn(), "w1", &department),
        Some(json!(["dept-front"]))
    );
}

#[test]
fn rejects_a_definition_owned_by_another_worksite() {
    let (db, _ids, worksite) = seeded();
    db.conn()
        .execute(
            "INSERT INTO worksites (id, name, committee_goal) VALUES ('other', 'Other', 5)",
            [],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO worker_attributes (id, worksite_id, name, kind, options, position) \
                 VALUES ('shared', 'other', 'Shared', 'category', '[]', 0)",
            [],
        )
        .unwrap();

    let error = replace_worker_attributes(
        db.conn(),
        &worksite,
        &[attribute("shared", "Shared", "category", &[])],
        &CounterId::new(),
    )
    .unwrap_err();

    assert!(
        matches!(error, Error::Message(message) if message == "Worker attribute \"shared\" belongs to another Worksite.")
    );
    assert!(!attribute_ids(db.conn(), &worksite.id).contains(&"shared".to_owned()));
}

#[test]
fn aborts_the_replace_when_a_stored_value_is_invalid_for_its_previous_kind() {
    let (db, _ids, worksite) = seeded();
    give_department_options(db.conn());
    add_worker(db.conn(), &worksite.id, "w1");
    let department = counter_id(2);
    set_value(db.conn(), "w1", &department, &json!("INVALID"));

    let converted: Vec<WorkerAttributeDefinition> =
        get_worker_attributes(db.conn(), &Some(worksite.clone()))
            .unwrap()
            .into_iter()
            .map(|candidate| {
                if candidate.id == department {
                    WorkerAttributeDefinition {
                        kind: "tag".to_owned(),
                        ..candidate
                    }
                } else {
                    candidate
                }
            })
            .collect();

    let error =
        replace_worker_attributes(db.conn(), &worksite, &converted, &CounterId::new()).unwrap_err();

    assert!(
        matches!(error, Error::Message(message) if message == format!("Invalid value stored for worker attribute {department}."))
    );
    assert_eq!(
        stored_kind_and_options(db.conn(), &department),
        Some((
            "category".to_owned(),
            "[{\"id\":\"dept-front\",\"value\":\"Front of House\"},{\"id\":\"dept-back\",\"value\":\"Back of House\"},{\"id\":\"dept-middle\",\"value\":\"Middle of House\"}]".to_owned()
        ))
    );
}

#[test]
fn blanks_a_renamed_attribute_by_consuming_one_counter_id() {
    let (db, ids, worksite) = seeded();
    let renamed: Vec<WorkerAttributeDefinition> =
        get_worker_attributes(db.conn(), &Some(worksite.clone()))
            .unwrap()
            .into_iter()
            .enumerate()
            .map(|(index, candidate)| {
                if index == 0 {
                    WorkerAttributeDefinition {
                        name: "Renamed".to_owned(),
                        ..candidate
                    }
                } else {
                    candidate
                }
            })
            .collect();

    replace_worker_attributes(db.conn(), &worksite, &renamed, &ids).unwrap();

    // 1-4 were the seed; the blank-name parking name took 5, so the next is 6.
    assert_eq!(ids.next_id(), counter_id(6));
}

#[test]
fn rejects_a_stored_position_that_is_negative_duplicated_or_not_an_integer() {
    let department = counter_id(2);
    let role = counter_id(3);
    let statements = [
        format!("UPDATE worker_attributes SET position = -1 WHERE id = '{department}'"),
        format!("UPDATE worker_attributes SET position = 0 WHERE id = '{role}'"),
        format!("UPDATE worker_attributes SET position = 1.5 WHERE id = '{role}'"),
    ];

    for statement in statements {
        let (db, _ids, worksite) = seeded();
        db.conn().execute_batch(&statement).unwrap();

        let error = get_worker_attributes(db.conn(), &Some(worksite.clone())).unwrap_err();

        assert!(
            matches!(error, Error::Message(message) if message == "Invalid column positions stored for worker attributes."),
            "statement {statement} did not report invalid positions"
        );
    }
}

#[test]
fn reports_invalid_options_json_with_the_offending_id() {
    let (db, _ids, worksite) = seeded();
    let department = counter_id(2);
    // The v12 DDL's `CHECK (json_valid(options))` makes this unreachable in a
    // healthy database; the pragma is a test-only way to reach the guard.
    db.conn()
        .execute_batch("PRAGMA ignore_check_constraints = ON;")
        .unwrap();
    db.conn()
        .execute(
            "UPDATE worker_attributes SET options = '{' WHERE id = ?1",
            params![department],
        )
        .unwrap();

    let error = get_worker_attributes(db.conn(), &Some(worksite.clone())).unwrap_err();

    assert!(
        matches!(error, Error::Message(message) if message == format!("Invalid options JSON for worker attribute {department}."))
    );
}

#[test]
fn reports_a_stored_definition_the_guard_rejects() {
    let (db, _ids, worksite) = seeded();
    let department = counter_id(2);
    db.conn()
        .execute(
            "UPDATE worker_attributes SET name = '   ' WHERE id = ?1",
            params![department],
        )
        .unwrap();

    let error = get_worker_attributes(db.conn(), &Some(worksite.clone())).unwrap_err();

    assert!(
        matches!(error, Error::Message(message) if message == format!("Invalid worker attribute stored for {department}."))
    );
}

#[test]
fn reports_a_stored_configuration_whose_names_collide_once_trimmed() {
    let (db, _ids, worksite) = seeded();
    let role = counter_id(3);
    // `UNIQUE (worksite_id, name) COLLATE NOCASE` does not trim, so padding gets
    // this row past the constraint and into the configuration guard.
    db.conn()
        .execute(
            "UPDATE worker_attributes SET name = 'Department ' WHERE id = ?1",
            params![role],
        )
        .unwrap();

    let error = get_worker_attributes(db.conn(), &Some(worksite.clone())).unwrap_err();

    assert!(
        matches!(error, Error::Message(message) if message == "Invalid worker attribute configuration stored in the database.")
    );
}

#[test]
fn reports_invalid_attribute_value_json_before_planning() {
    let (db, _ids, worksite) = seeded();
    let department = counter_id(2);
    add_worker(db.conn(), &worksite.id, "w1");
    db.conn()
        .execute_batch("PRAGMA ignore_check_constraints = ON;")
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO worker_attribute_values (worker_id, attribute_id, value) VALUES ('w1', ?1, '{')",
            params![department],
        )
        .unwrap();

    let error = replace_worker_attributes(
        db.conn(),
        &worksite,
        &get_worker_attributes(db.conn(), &Some(worksite.clone())).unwrap(),
        &CounterId::new(),
    )
    .unwrap_err();

    assert!(
        matches!(error, Error::Message(message) if message == format!("Invalid attribute value JSON for worker w1, attribute {department}."))
    );
}
