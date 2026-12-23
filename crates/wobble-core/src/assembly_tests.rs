use super::*;
use crate::worker_persistence::insert_bare_worker;

use crate::agitation_persistence::create_agitation;
use crate::db::{open_seeded, Db};
use crate::id::{counter_id, CounterId};
use crate::relationship_persistence::replace_relationships;
use crate::worksite_persistence::resolve_active_worksite;
use serde_json::json;

fn seeded() -> (Db, CounterId, Worksite) {
    let ids = CounterId::new();
    let db = open_seeded(":memory:", &ids).unwrap();
    let worksite = resolve_active_worksite(db.conn(), None).unwrap().unwrap();
    (db, ids, worksite)
}

/// The spec's `makeWorker`: a worker row plus one attribute value per seeded
/// attribute, holding that kind's empty value.
fn add_worker(conn: &Connection, worksite: &Worksite, id: &str, name: &str) {
    insert_bare_worker(conn, &worksite.id, id, name, "test@example.com");

    for attribute in get_worker_attributes(conn, &Some(worksite.clone())).unwrap() {
        let empty = if attribute.kind == "category" {
            json!("")
        } else {
            json!([])
        };
        conn.execute(
            "INSERT INTO worker_attribute_values (worker_id, attribute_id, value) \
                 VALUES (?1, ?2, ?3)",
            params![id, attribute.id, serde_json::to_string(&empty).unwrap()],
        )
        .unwrap();
    }
}

fn set_value(conn: &Connection, worker_id: &str, attribute_id: &str, value: &Value) {
    conn.execute(
        "UPDATE worker_attribute_values SET value = ?1 WHERE worker_id = ?2 AND attribute_id = ?3",
        params![
            serde_json::to_string(value).unwrap(),
            worker_id,
            attribute_id
        ],
    )
    .unwrap();
}

fn attributes_of(conn: &Connection, worksite: &Worksite) -> Vec<WorkerAttributeDefinition> {
    get_worker_attributes(conn, &Some(worksite.clone())).unwrap()
}

fn read_one(db: &Db, worksite: &Worksite, worker_id: &str) -> Worker {
    read_worker(db.conn(), &Some(worksite.clone()), worker_id)
        .unwrap()
        .unwrap()
}

#[test]
fn reads_the_same_worker_through_both_paths() {
    let (db, _ids, worksite) = seeded();
    add_worker(db.conn(), &worksite, "w1", "Rosalind Franklin");

    let bulk = read_workers(db.conn(), &Some(worksite.clone())).unwrap();

    assert_eq!(bulk, [read_one(&db, &worksite, "w1")]);
    assert_eq!(bulk.len(), 1);
}

#[test]
fn reads_a_missing_worker_as_none() {
    let (db, _ids, worksite) = seeded();

    assert_eq!(
        read_worker(db.conn(), &Some(worksite.clone()), "nobody").unwrap(),
        None
    );
}

#[test]
fn reads_nothing_when_there_is_no_active_worksite() {
    let (db, _ids, worksite) = seeded();
    add_worker(db.conn(), &worksite, "w1", "Rosalind Franklin");

    assert_eq!(read_workers(db.conn(), &None).unwrap(), Vec::new());
    assert_eq!(read_worker(db.conn(), &None, "w1").unwrap(), None);
}

#[test]
fn orders_agitations_ascending_by_id_on_both_paths() {
    let (db, ids, worksite) = seeded();
    let first = create_agitation(db.conn(), &worksite, "First", &ids)
        .unwrap()
        .agitation;
    let second = create_agitation(db.conn(), &worksite, "Second", &ids)
        .unwrap()
        .agitation;
    add_worker(db.conn(), &worksite, "w1", "Rosalind Franklin");
    // Linked in the reverse of the id order, so the decode has to sort.
    for id in [&second.id, &first.id] {
        db.conn()
            .execute(
                "INSERT INTO worker_agitations (worker_id, agitation_id) VALUES (?1, ?2)",
                params!["w1", id],
            )
            .unwrap();
    }

    let sorted = [counter_id(5), counter_id(6)];
    assert_eq!(first.id, sorted[0]);
    assert_eq!(second.id, sorted[1]);
    assert_eq!(read_one(&db, &worksite, "w1").agitations, sorted);
    assert_eq!(
        read_workers(db.conn(), &Some(worksite.clone())).unwrap()[0].agitations,
        sorted
    );
}

#[test]
fn sorts_relationships_read_from_both_union_branches() {
    let (db, _ids, worksite) = seeded();
    for (id, name) in [("aaa", "A"), ("mmm", "M"), ("zzz", "Z")] {
        add_worker(db.conn(), &worksite, id, name);
    }
    // `mmm` is the a-side of one pair and the b-side of the other.
    for (a, b) in [("mmm", "zzz"), ("aaa", "mmm")] {
        db.conn()
            .execute(
                "INSERT INTO worker_relationships (worker_a_id, worker_b_id) VALUES (?1, ?2)",
                params![a, b],
            )
            .unwrap();
    }

    // The projection's own relationship subquery, b-side row first: the raw value
    // is not sorted, so the decoded one below proves the sort runs.
    let raw: String = db
        .conn()
        .query_row(
            "SELECT COALESCE((
                   SELECT json_group_array(related.related_id)
                   FROM (
                     SELECT worker_relationships.worker_b_id AS related_id
                     FROM worker_relationships
                     JOIN workers AS other ON other.id = worker_relationships.worker_b_id
                     WHERE worker_relationships.worker_a_id = 'mmm'
                       AND other.worksite_id = ?1
                     UNION ALL
                     SELECT worker_relationships.worker_a_id AS related_id
                     FROM worker_relationships
                     JOIN workers AS other ON other.id = worker_relationships.worker_a_id
                     WHERE worker_relationships.worker_b_id = 'mmm'
                       AND other.worksite_id = ?1
                   ) AS related
                 ), '[]')",
            [&worksite.id],
            |row| row.get(0),
        )
        .unwrap();

    assert_eq!(raw, r#"["zzz","aaa"]"#);
    assert_eq!(
        read_one(&db, &worksite, "mmm").relationships,
        ["aaa", "zzz"]
    );
}

#[test]
fn decodes_relationships_and_attribute_values() {
    let (db, _ids, worksite) = seeded();
    db.conn()
        .execute(
            "UPDATE worker_attributes SET options = json_array(json_object('id', id || '-one', 'value', 'One'), json_object('id', id || '-two', 'value', 'Two')) WHERE kind IN ('category', 'tag')",
            [],
        )
        .unwrap();
    add_worker(db.conn(), &worksite, "w1", "First");
    add_worker(db.conn(), &worksite, "w2", "Second");
    let attributes = attributes_of(db.conn(), &worksite);
    let category = attributes
        .iter()
        .find(|attribute| attribute.kind == "category")
        .unwrap();
    let tag = attributes
        .iter()
        .find(|attribute| attribute.kind == "tag")
        .unwrap();

    replace_relationships(db.conn(), &worksite, "w1", &["w2".to_owned()]).unwrap();
    set_value(
        db.conn(),
        "w1",
        &category.id,
        &json!(format!("{}-one", category.id)),
    );
    set_value(
        db.conn(),
        "w1",
        &tag.id,
        &json!([format!("{}-one", tag.id)]),
    );

    let worker = read_one(&db, &worksite, "w1");

    assert_eq!(worker.relationships, ["w2"]);
    assert_eq!(
        worker.attributes.get(&category.id),
        Some(&json!(format!("{}-one", category.id)))
    );
    assert_eq!(
        worker.attributes.get(&tag.id),
        Some(&json!([format!("{}-one", tag.id)]))
    );
}

#[test]
fn decodes_assessment_and_notes() {
    let (db, _ids, worksite) = seeded();
    let notes = json!([{
        "id": "n1",
        "text": "Prefers mornings",
        "timestamp": "2026-09-02T10:00:00.000Z"
    }]);
    add_worker(db.conn(), &worksite, "w1", "Assessed");
    db.conn()
        .execute(
            "UPDATE workers SET assessment = 'Supporter', notes = ?1 WHERE id = 'w1'",
            params![serde_json::to_string(&notes).unwrap()],
        )
        .unwrap();

    let worker = read_one(&db, &worksite, "w1");

    assert_eq!(worker.assessment, "Supporter");
    assert_eq!(worker.notes, notes);
    assert_eq!(
        read_workers(db.conn(), &Some(worksite.clone())).unwrap(),
        [worker]
    );
}

#[test]
fn reports_a_stored_attribute_value_outside_the_vocabulary() {
    let (db, _ids, worksite) = seeded();
    add_worker(db.conn(), &worksite, "w1", "Corrupt");
    let category = attributes_of(db.conn(), &worksite)
        .into_iter()
        .find(|attribute| attribute.kind == "category")
        .unwrap();
    set_value(db.conn(), "w1", &category.id, &json!("Not an option"));

    let error = read_worker(db.conn(), &Some(worksite.clone()), "w1").unwrap_err();

    assert!(
        matches!(error, Error::Message(message) if message == "Invalid attribute values stored for worker w1.")
    );
}

/// The rules are built once for the whole read, so every Worker after the first must still
/// be held to them.
#[test]
fn refuses_a_later_workers_value_that_breaks_its_attributes_rules() {
    let (db, _ids, worksite) = seeded();
    add_worker(db.conn(), &worksite, "w1", "Valid");
    add_worker(db.conn(), &worksite, "w2", "Corrupt");
    let attributes = attributes_of(db.conn(), &worksite);
    let categories: Vec<&str> = attributes
        .iter()
        .filter(|attribute| attribute.kind == "category")
        .map(|attribute| attribute.id.as_str())
        .collect();
    let (category, multi) = (categories[0], categories[1]);
    let tag = attributes
        .iter()
        .find(|attribute| attribute.kind == "tag")
        .unwrap()
        .id
        .as_str();
    let answers = [
        (category, json!([{ "id": "kitchen", "value": "Kitchen" }])),
        (tag, json!([{ "id": "dinner", "value": "Dinner" }])),
        (
            multi,
            json!([
                { "id": "floor", "value": "Floor", "mode": "multi" },
                { "id": "host", "value": "Host", "parentId": "floor" },
                { "id": "server", "value": "Server", "parentId": "floor" },
                { "id": "office", "value": "Office" }
            ]),
        ),
    ];
    for (attribute_id, options) in &answers {
        db.conn()
            .execute(
                "UPDATE worker_attributes SET options = ?1 WHERE id = ?2",
                params![serde_json::to_string(options).unwrap(), attribute_id],
            )
            .unwrap();
    }

    for (attribute_id, valid, invalid) in [
        (category, json!("kitchen"), json!("dinner")),
        (tag, json!(["dinner"]), json!(["kitchen"])),
        (multi, json!(["host", "server"]), json!(["host", "office"])),
    ] {
        set_value(db.conn(), "w1", attribute_id, &valid);
        set_value(db.conn(), "w2", attribute_id, &valid);
        let read = read_workers(db.conn(), &Some(worksite.clone())).unwrap();
        assert_eq!(read.len(), 2);

        set_value(db.conn(), "w2", attribute_id, &invalid);
        let error = read_workers(db.conn(), &Some(worksite.clone())).unwrap_err();
        assert!(
            matches!(&error, Error::Message(message) if message == "Invalid attribute values stored for worker w2."),
            "{invalid} was not refused: {error:?}"
        );
        set_value(db.conn(), "w2", attribute_id, &valid);
    }
}

#[test]
fn reports_a_worker_missing_one_attribute_value() {
    let (db, _ids, worksite) = seeded();
    add_worker(db.conn(), &worksite, "w1", "Incomplete");
    let tag = attributes_of(db.conn(), &worksite)
        .into_iter()
        .find(|attribute| attribute.kind == "tag")
        .unwrap();
    db.conn()
        .execute(
            "DELETE FROM worker_attribute_values WHERE worker_id = 'w1' AND attribute_id = ?1",
            params![tag.id],
        )
        .unwrap();

    let error = read_worker(db.conn(), &Some(worksite.clone()), "w1").unwrap_err();

    assert!(
        matches!(error, Error::Message(message) if message == "Invalid attribute values stored for worker w1.")
    );
}

#[test]
fn reports_stored_notes_that_fail_the_guard() {
    let (db, _ids, worksite) = seeded();
    add_worker(db.conn(), &worksite, "w1", "Odd notes");
    db.conn()
        .execute("UPDATE workers SET notes = '{}' WHERE id = 'w1'", [])
        .unwrap();

    let error = read_worker(db.conn(), &Some(worksite.clone()), "w1").unwrap_err();

    assert!(
        matches!(error, Error::Message(message) if message == "Invalid notes stored for worker w1.")
    );
}

#[test]
fn reports_a_stored_assessment_outside_the_vocabulary() {
    let (db, _ids, worksite) = seeded();
    add_worker(db.conn(), &worksite, "w1", "Misassessed");
    db.conn()
        .execute("UPDATE workers SET assessment = 'Nope' WHERE id = 'w1'", [])
        .unwrap();

    let error = read_worker(db.conn(), &Some(worksite.clone()), "w1").unwrap_err();

    assert!(
        matches!(error, Error::Message(message) if message == "Invalid assessment stored for worker w1.")
    );
}

#[test]
fn decoders_report_their_own_message_for_a_corrupt_column() {
    // The id-list columns come from `json_group_array`, so their parse and shape
    // failures are unreachable through the projection; the decoders are tested
    // directly instead.
    for corrupt in ["{", "{}", "[1]", r#"[["a"]]"#] {
        let error = decode_id_list(corrupt, "w1").unwrap_err();
        assert!(
            matches!(error, Error::Message(message) if message == "Invalid stored id list for worker w1."),
            "{corrupt} reported the wrong message"
        );
    }
    assert_eq!(
        decode_id_list(r#"["b","a","a"]"#, "w1").unwrap(),
        ["a", "a", "b"]
    );
    assert_eq!(decode_id_list("[]", "w1").unwrap(), Vec::<String>::new());

    let error = decode_notes("{", "w1").unwrap_err();
    assert!(
        matches!(error, Error::Message(message) if message == "Invalid notes JSON for worker w1.")
    );
    assert_eq!(
        decode_notes(
            r#"[{"id":"n1","text":"t","timestamp":"2026-09-02T10:00:00.000Z"}]"#,
            "w1"
        )
        .unwrap(),
        json!([{ "id": "n1", "text": "t", "timestamp": "2026-09-02T10:00:00.000Z" }])
    );

    let error = decode_assessment("Nope", "w1").unwrap_err();
    assert!(
        matches!(error, Error::Message(message) if message == "Invalid assessment stored for worker w1.")
    );
    assert_eq!(decode_assessment("Hostile", "w1").unwrap(), "Hostile");

    let error = decode_attributes("[]", "w1", &AttributeValueRules::new(&[])).unwrap_err();
    assert!(
        matches!(error, Error::Message(message) if message == "Invalid attribute values stored for worker w1.")
    );
}
