use super::*;
use crate::id::CounterId;

fn assert_index_columns(conn: &Connection, index: &str, expected: &[&str]) {
    let columns: Vec<String> = conn
        .prepare(&format!("PRAGMA index_info('{index}')"))
        .unwrap()
        .query_map([], |row| row.get(2))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(columns, expected, "{index} columns and order");
}

fn assert_no_assignment_schema(conn: &Connection) {
    for table in [
        "work_assignments",
        "work_assignment_answers",
        "work_assignment_drafts",
    ] {
        assert!(!has_table(conn, table), "{table} is gone");
    }
    let columns: Vec<String> = conn
        .prepare("PRAGMA table_info(worker_attributes)")
        .unwrap()
        .query_map([], |row| row.get(1))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert!(!columns.contains(&"scope".to_owned()));
    assert!(!columns.contains(&"inference_eligible".to_owned()));
}

#[test]
fn fresh_database_has_lookup_indexes() {
    let conn = Connection::open_in_memory().unwrap();

    apply_migrations(&conn).unwrap();

    for index in [
        "idx_workers_worksite_id",
        "idx_worker_relationships_worker_b_id",
    ] {
        let found: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
                [index],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(found, 1, "{index} exists on a fresh database");
    }
    assert_index_columns(&conn, "idx_workers_worksite_id", &["worksite_id"]);
    assert_index_columns(
        &conn,
        "idx_worker_relationships_worker_b_id",
        &["worker_b_id", "worker_a_id"],
    );
}

#[test]
fn lookup_queries_use_their_indexes() {
    let conn = Connection::open_in_memory().unwrap();
    apply_migrations(&conn).unwrap();

    let plan = |query: &str| -> Vec<String> {
        conn.prepare(query)
            .unwrap()
            .query_map(["ws-1"], |row| row.get(3))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    let workers =
        plan("EXPLAIN QUERY PLAN SELECT id FROM workers WHERE worksite_id = ?1 ORDER BY rowid");
    assert!(
        workers.iter().any(|line| line.contains("SEARCH")
            && line.contains("idx_workers_worksite_id")
            && line.contains("worksite_id=?")),
        "{workers:?}"
    );
    let relationships = plan(
        "EXPLAIN QUERY PLAN SELECT worker_a_id FROM worker_relationships WHERE worker_b_id = ?1",
    );
    assert!(
        relationships.iter().any(|line| line.contains("SEARCH")
            && line.contains("idx_worker_relationships_worker_b_id")
            && line.contains("worker_b_id=?")),
        "{relationships:?}"
    );
}

#[test]
fn a_fresh_database_bootstraps_at_v31_with_the_final_schema() {
    let conn = Connection::open_in_memory().unwrap();

    apply_migrations(&conn).unwrap();

    assert_eq!(read_schema_version(&conn).unwrap(), Some(31));
    assert_no_assignment_schema(&conn);
    let bootstrap: (i64, String) = conn
        .query_row("SELECT version, name FROM schema_migrations", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(bootstrap, (31, "current-schema-bootstrap".to_owned()));
}

#[test]
fn reopening_a_v31_database_is_a_no_op() {
    let conn = Connection::open_in_memory().unwrap();
    apply_migrations(&conn).unwrap();
    apply_migrations(&conn).unwrap();

    assert_eq!(
        read_schema_version(&conn).unwrap(),
        Some(CURRENT_SCHEMA_VERSION)
    );
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM schema_migrations", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(count, 1);
}

#[test]
fn both_experimental_v30_schemas_upgrade_without_rejoining() {
    for partial in [
           "DROP TABLE sync_peer_activity; ALTER TABLE sync_worksite_state DROP COLUMN last_synced_at; ALTER TABLE sync_device_identity DROP COLUMN device_name; ALTER TABLE sync_dropbox_account DROP COLUMN email; ALTER TABLE sync_pending_invites DROP COLUMN ticket_text;",
           "DROP TABLE sync_delivery; ALTER TABLE sync_join_attempts DROP COLUMN consent_hash;",
       ] {
           let c=Connection::open_in_memory().unwrap();
           apply_migrations(&c).unwrap();
           c.execute_batch("UPDATE schema_migrations SET version=30;
               INSERT INTO worksites(id,name,committee_goal) VALUES('experimental','Local',5);
               INSERT INTO sync_worksite_state(worksite_id,sync_mode,epoch_keys_blob) VALUES('experimental','direct_arti',X'01');").unwrap();
           c.execute_batch(partial).unwrap();
           apply_migrations(&c).unwrap();
           apply_migrations(&c).unwrap();
           assert_eq!(read_schema_version(&c).unwrap(),Some(31));
           crate::sync::lifecycle::validate_sync_tables(&c).unwrap();
           assert_eq!(c.query_row("SELECT name FROM worksites JOIN sync_worksite_state ON id=worksite_id WHERE lifecycle_state='disconnected_after_restore' AND length(epoch_keys_blob)=0 AND last_synced_at IS NULL",[],|r|r.get::<_,String>(0)).unwrap(),"Local");
           c.prepare("SELECT consent_hash FROM sync_join_attempts").unwrap();
       }
}
#[test]
fn experimental_upgrade_disconnects_without_losing_local_records() {
    let conn = Connection::open_in_memory().unwrap();
    apply_migrations(&conn).unwrap();
    conn.execute_batch("UPDATE schema_migrations SET version=29;
INSERT INTO worksites(id,name,committee_goal) VALUES('experimental','Local',5);
INSERT INTO sync_worksite_state(worksite_id,sync_mode,epoch_keys_blob) VALUES('experimental','direct_arti',X'01');
DROP TABLE sync_delivery; DROP TABLE sync_join_attempts;").unwrap();
    apply_migrations(&conn).unwrap();
    let state:(String,String,i64)=conn.query_row("SELECT name,lifecycle_state,length(epoch_keys_blob) FROM worksites JOIN sync_worksite_state ON id=worksite_id WHERE id='experimental'",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
    assert_eq!(
        state,
        ("Local".into(), "disconnected_after_restore".into(), 0)
    );
}

#[test]
fn refuses_a_version_it_does_not_upgrade_and_names_it() {
    for unsupported in [11_i64, 12, 20, 27, 32] {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(DDL).unwrap();
        record_migration(&conn, unsupported, "unsupported").unwrap();

        let error = apply_migrations(&conn).unwrap_err();
        let message = error.to_string();
        assert!(
            message.contains(&format!("schema version {unsupported} is unsupported")),
            "{message}"
        );
        assert!(
            message.contains("This app supports schema version 31 and upgrades version 28, version 29 and version 30 databases."),
            "{message}"
        );
    }
}

#[test]
fn seeds_default_worksite_attributes_for_supported_locales() {
    let conn = Connection::open_in_memory().unwrap();
    apply_migrations(&conn).unwrap();
    let ids = CounterId::new();

    let en = insert_worksite(&conn, "Kitchen", &ids).unwrap();
    assert_eq!(en.name, "Kitchen");
    assert_eq!(en.committee_goal, DEFAULT_COMMITTEE_GOAL);
    seed_default_worker_attributes(&conn, &en.id, &ids).unwrap();

    let en_names: Vec<(String, String)> = conn
        .prepare(
            "SELECT name, kind FROM worker_attributes WHERE worksite_id = ?1 ORDER BY position",
        )
        .unwrap()
        .query_map([&en.id], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(
        en_names,
        [
            ("Department".to_owned(), "category".to_owned()),
            ("Role".to_owned(), "category".to_owned()),
            ("Shifts".to_owned(), "tag".to_owned()),
        ]
    );

    let es = insert_worksite(&conn, WorksiteTemplateLocale::Es419.default_name(), &ids).unwrap();
    seed_default_worker_attributes_for(&conn, &es.id, &ids, WorksiteTemplateLocale::Es419).unwrap();
    let es_names: Vec<String> = conn
        .prepare("SELECT name FROM worker_attributes WHERE worksite_id = ?1 ORDER BY position")
        .unwrap()
        .query_map([&es.id], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(es_names, ["Departamento", "Puesto", "Turnos"]);
}
