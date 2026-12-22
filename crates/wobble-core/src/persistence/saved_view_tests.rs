use super::*;
use crate::db::open_seeded;
use crate::id::CounterId;
use serde_json::json;

pub(crate) fn workers_snapshot() -> Value {
    json!({
        "version": 1,
        "kind": "workers",
        "workers": {
            "filters": {
                "population": { "answers": { "attr-a": ["ans-1"] }, "exactAnswers": {}, "missing": [] },
                "agitations": [],
                "languages": [],
                "assessments": []
            },
            "sort": [{ "column": "name", "descending": false }],
            "hiddenColumns": [],
            "order": []
        }
    })
}

pub(crate) fn mapping_snapshot() -> Value {
    json!({
        "version": 1,
        "kind": "mapping",
        "mapping": {
            "grouping": { "group": "attr-a", "subGroup": "" },
            "detail": { "expanded": [], "expandedSub": [] },
            "layout": "grouped",
            "population": { "answers": {}, "exactAnswers": {}, "missing": [] },
            "visibility": { "assessments": [], "values": {}, "languages": [] },
            "highlight": { "query": "" }
        }
    })
}

fn seeded() -> crate::db::Db {
    open_seeded(":memory:", &CounterId::new()).unwrap()
}

fn worksite_id(conn: &Connection) -> String {
    conn.query_row("SELECT id FROM worksites LIMIT 1", [], |row| row.get(0))
        .unwrap()
}

#[test]
fn accepts_both_kinds() {
    assert!(parse_snapshot(&workers_snapshot()).is_ok());
    assert!(parse_snapshot(&mapping_snapshot()).is_ok());
}

#[test]
fn refuses_a_bad_version_unknown_kind_unknown_field_and_a_mismatched_body() {
    let mut bad_version = workers_snapshot();
    bad_version["version"] = json!(2);
    assert!(parse_snapshot(&bad_version)
        .unwrap_err()
        .contains("not supported"));
    let mut no_version = workers_snapshot();
    no_version.as_object_mut().unwrap().remove("version");
    assert!(parse_snapshot(&no_version).is_err());

    let mut unknown_kind = workers_snapshot();
    unknown_kind["kind"] = json!("overview");
    assert!(parse_snapshot(&unknown_kind).is_err());

    let mut unknown_field = workers_snapshot();
    unknown_field["workers"]["search"] = json!("ada");
    assert!(parse_snapshot(&unknown_field).is_err());
    let mut unknown_top = mapping_snapshot();
    unknown_top["selection"] = json!("w1");
    assert!(parse_snapshot(&unknown_top).is_err());
    let mut unknown_nested = mapping_snapshot();
    unknown_nested["mapping"]["highlight"]["camera"] = json!(1);
    assert!(parse_snapshot(&unknown_nested).is_err());

    let mut bad_enum = mapping_snapshot();
    bad_enum["mapping"]["layout"] = json!("isolated");
    assert!(parse_snapshot(&bad_enum).is_err());

    let mut mismatched = workers_snapshot();
    mismatched["kind"] = json!("mapping");
    assert!(parse_snapshot(&mismatched).is_err());
    let mut both = workers_snapshot();
    both["mapping"] = mapping_snapshot()["mapping"].clone();
    assert!(parse_snapshot(&both).is_err());
}

#[test]
fn round_trips_renames_updates_and_deletes() {
    let db = seeded();
    let conn = db.conn();
    let worksite = worksite_id(conn);
    let ids = CounterId::new();
    let workers = parse_snapshot(&workers_snapshot()).unwrap();

    let created = create_view(conn, &worksite, "  Quiet shift  ", &workers, &ids)
        .unwrap()
        .unwrap();
    assert_eq!(created.name, "Quiet shift");
    assert_eq!(created.snapshot, workers);

    let duplicate = create_view(conn, &worksite, "quiet SHIFT", &workers, &ids).unwrap();
    assert_eq!(duplicate, Err(Refusal::NameTaken));
    assert_eq!(
        create_view(conn, &worksite, "   ", &workers, &ids).unwrap(),
        Err(Refusal::InvalidName)
    );

    let renamed = update_view(conn, &worksite, &created.id, Some("Late shift"), None)
        .unwrap()
        .unwrap();
    assert_eq!(renamed.id, created.id);
    assert_eq!(renamed.name, "Late shift");
    assert_eq!(renamed.snapshot, workers);

    let mut changed = workers.clone();
    changed.workers.as_mut().unwrap().order = vec!["name".to_owned()];
    let updated = update_view(conn, &worksite, &created.id, None, Some(&changed))
        .unwrap()
        .unwrap();
    assert_eq!(updated.snapshot, changed);

    let mapping = parse_snapshot(&mapping_snapshot()).unwrap();
    assert_eq!(
        update_view(conn, &worksite, &created.id, None, Some(&mapping)).unwrap(),
        Err(Refusal::KindChanged)
    );
    assert_eq!(
        update_view(conn, &worksite, "missing", Some("x"), None).unwrap(),
        Err(Refusal::NotFound)
    );

    assert_eq!(list_views(conn, &worksite).unwrap().len(), 1);
    assert!(delete_view(conn, &worksite, &created.id).unwrap());
    assert!(!delete_view(conn, &worksite, &created.id).unwrap());
    assert!(list_views(conn, &worksite).unwrap().is_empty());
}

#[test]
fn cascades_with_its_worksite() {
    let db = seeded();
    let conn = db.conn();
    let worksite = worksite_id(conn);
    let ids = CounterId::new();
    let snapshot = parse_snapshot(&mapping_snapshot()).unwrap();
    create_view(conn, &worksite, "Map", &snapshot, &ids)
        .unwrap()
        .unwrap();
    conn.execute("DELETE FROM worksites WHERE id = ?1", params![worksite])
        .unwrap();
    let left: i64 = conn
        .query_row("SELECT COUNT(*) FROM saved_views", [], |row| row.get(0))
        .unwrap();
    assert_eq!(left, 0);
}

#[test]
fn staged_validation_stops_a_restore_over_an_invalid_stored_view() {
    let db = seeded();
    let conn = db.conn();
    let worksite = worksite_id(conn);
    let snapshot = parse_snapshot(&mapping_snapshot()).unwrap();
    create_view(conn, &worksite, "Fine", &snapshot, &CounterId::new())
        .unwrap()
        .unwrap();
    assert!(crate::store_validation::validate(conn).is_ok());

    let mut crafted = mapping_snapshot();
    crafted["mapping"]["layout"] = json!("isolated");
    conn.execute(
        "UPDATE saved_views SET snapshot = ?1",
        params![crafted.to_string()],
    )
    .unwrap();
    assert!(crate::store_validation::validate(conn).is_err());
}

#[test]
fn refuses_stored_rows_that_do_not_validate() {
    let db = seeded();
    let conn = db.conn();
    let worksite = worksite_id(conn);
    let mut future = workers_snapshot();
    future["version"] = json!(2);
    for (name, kind, payload) in [
        ("future", "workers", future.to_string()),
        ("wrong kind", "mapping", workers_snapshot().to_string()),
        ("not an object", "workers", "[]".to_owned()),
    ] {
        conn.execute("DELETE FROM saved_views", []).unwrap();
        conn.execute(
            "INSERT INTO saved_views (id, worksite_id, name, kind, snapshot, created_at, updated_at) \
                 VALUES ('v1', ?1, ?2, ?3, ?4, '2026-11-09T00:00:00.000Z', '2026-11-09T00:00:00.000Z')",
            params![worksite, name, kind, payload],
        )
        .unwrap();
        let error = list_views(conn, &worksite).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("Invalid saved view stored for v1."),
            "{name}: {error}"
        );
        assert!(validate_all(conn).is_err(), "{name}");
    }
}
