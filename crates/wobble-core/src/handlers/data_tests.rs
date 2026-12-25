use super::*;
use crate::app_settings::get_app_settings;
use crate::db::open_seeded_keyed;
use crate::id::CounterId;
use crate::schema::CURRENT_SCHEMA_VERSION;
use serde_json::json;

use crate::actions::{self, Call, Reply};
use crate::handle::Request;
use crate::test_support::{request, seeded, temp_db_path};
use crate::worksite_persistence::list_worksites;
use std::time::{Duration, SystemTime};

fn call_erase(db: &Db, input: serde_json::Value, ids: &CounterId) -> Reply {
    let key = fixture_key();
    let secret = db.path().is_some().then_some(&key);
    actions::call_with_secret(
        db,
        secret,
        Call {
            action: "erase".to_owned(),
            input,
            worksite: None,
            locale: None,
        },
        ids,
    )
}

fn remove_database(path: &str) {
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{path}{suffix}"));
    }
}

fn fixture_key() -> crate::key::Secret {
    crate::key::Secret::from_passphrase("current data-handler fixture").unwrap()
}

fn file_database(name: &str) -> (Db, CounterId, String) {
    let path = temp_db_path(name);
    remove_database(&path);
    let ids = CounterId::new();
    let db =
        open_seeded_keyed(&path, Some(&fixture_key()), &ids).expect("a current encrypted database");
    (db, ids, path)
}

fn dispatch(db: &Db, request: &Request, ids: &CounterId) -> Response {
    let key = fixture_key();
    crate::router::dispatch_keyed(
        db,
        request,
        ids,
        if db.path().is_some() {
            Some(&key)
        } else {
            None
        },
    )
}

fn schema_version(conn: &Connection) -> i64 {
    conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
        row.get(0)
    })
    .unwrap()
}

fn row_count(db: &Db, table: &str) -> i64 {
    db.conn()
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

fn has_table(db: &Db, table: &str) -> bool {
    db.conn()
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [table],
            |_| Ok(()),
        )
        .is_ok()
}

fn insert_worker(db: &Db, worksite_id: &str, id: &str, name: &str) {
    db.conn()
        .execute(
            "INSERT INTO workers (id, worksite_id, name, email, phone, assessment, notes) \
                 VALUES (?1, ?2, ?3, '', '', 'Unassessed', '[]')",
            [id, worksite_id, name],
        )
        .unwrap();
}

#[test]
fn data_file_answers_the_path_the_database_was_opened_with() {
    let (memory, ids) = seeded();
    let response = dispatch(&memory, &request("GET", "/api/data-file", None), &ids);
    assert_eq!(response.status, 400);
    assert_eq!(
        response.body,
        json!({
            "message": DATA_FILE_PATH_MISSING_MESSAGE,
            "code": DATA_FILE_NO_PATH_CODE
        })
    );

    let (db, ids, path) = file_database("wobble-data-file.sqlite");
    let response = dispatch(&db, &request("GET", "/api/data-file", None), &ids);
    assert_eq!(response.status, 200);
    // The core stores an absolute canonical path, so a relative WOBBLE_DB_PATH and a
    // symlinked temp directory both surface the file the person actually has.
    let canonical = std::fs::canonicalize(&path).unwrap();
    assert_eq!(response.body["path"], json!(canonical.to_string_lossy()));
    // The live file's details ride along; a value the core cannot read stays null.
    assert!(response.body["sizeBytes"].as_u64().unwrap() > 0);
    assert!(response.body["modifiedAt"].as_str().unwrap().ends_with('Z'));
    assert!(response.headers.is_empty());

    drop(db);
    remove_database(&path);
}

#[test]
fn a_failed_erase_answers_erase_failed_and_names_the_safety_copy() {
    let (db, ids, target) = file_database("wobble-erase-failed.sqlite");
    db.conn()
        .execute_batch(
            "CREATE TRIGGER refuse_erase BEFORE DELETE ON worksites \
                 BEGIN SELECT RAISE(ABORT, 'no'); END;",
        )
        .unwrap();

    let reply = call_erase(&db, json!({ "confirm": "erase" }), &ids);

    let Reply::Failed(failure) = reply else {
        panic!("expected erase failure, got {reply:?}");
    };
    assert_eq!(failure.code, ERASE_FAILED_CODE);
    assert_eq!(row_count(&db, "worksites"), 1, "nothing was erased");
    let message = failure.message;
    assert!(message.contains("could not be erased"), "{message}");
    let safety = message
        .split("saved at ")
        .nth(1)
        .expect("the message names the safety copy")
        .trim_end_matches('.')
        .to_owned();
    assert!(Path::new(&safety).is_file(), "{safety} exists");

    drop(db);
    for path in [&target, &safety] {
        remove_database(path);
    }
}

#[test]
fn erase_requires_the_exact_confirmation_and_a_file_path() {
    let (db, ids, target) = file_database("wobble-erase-confirm.sqlite");

    for body in [
        json!({ "confirm": "" }),
        json!({ "confirm": "Erase" }),
        json!({ "confirm": "erase " }),
        json!({ "confirm": "erase everything" }),
    ] {
        let reply = call_erase(&db, body.clone(), &ids);
        let Reply::Failed(failure) = reply else {
            panic!("expected confirmation refusal for {body}, got {reply:?}");
        };
        assert_eq!(failure.code, ERASE_CONFIRMATION_REQUIRED_CODE, "{body}");
        assert_eq!(failure.message, ERASE_CONFIRMATION_MESSAGE, "{body}");
    }
    for body in [json!({}), json!({ "confirm": true }), json!([])] {
        let reply = call_erase(&db, body.clone(), &ids);
        assert!(
            matches!(reply, Reply::Failed(ref f) if f.code == "invalid_input"),
            "{body}: {reply:?}"
        );
    }
    assert_eq!(row_count(&db, "worksites"), 1, "nothing was erased");

    let (memory, ids) = seeded();
    let reply = call_erase(&memory, json!({ "confirm": "erase" }), &ids);
    let Reply::Failed(failure) = reply else {
        panic!("expected no-path refusal, got {reply:?}");
    };
    assert_eq!(failure.code, DATA_FILE_NO_PATH_CODE);
    assert_eq!(failure.message, DATA_FILE_PATH_MISSING_MESSAGE);

    drop(db);
    remove_database(&target);
}

#[test]
fn erase_wipes_the_data_keeps_the_settings_and_schema_and_copies_first() {
    let (db, ids, target) = file_database("wobble-erase-success.sqlite");
    let worksite = list_worksites(db.conn()).unwrap().remove(0);
    insert_worker(&db, &worksite.id, "wiped-worker", "Wiped Worker");
    let saved = dispatch(
        &db,
        &request("PUT", "/api/settings", Some(json!({ "theme": "dark" }))),
        &ids,
    );
    assert_eq!(saved.status, 200);

    let reply = call_erase(&db, json!({ "confirm": "erase" }), &ids);
    let Reply::Done { value, edit } = reply else {
        panic!("expected erase success, got {reply:?}");
    };
    assert_eq!(edit, None);
    let safety = value["safetyCopyPath"]
        .as_str()
        .expect("a safety copy path")
        .to_owned();
    let canonical_target = std::fs::canonicalize(&target).unwrap();
    assert!(
        safety.starts_with(&format!("{}.pre-erase-", canonical_target.display())),
        "{safety} is beside the database"
    );
    assert!(safety.ends_with(".sqlite"), "{safety}");
    assert!(Path::new(&safety).is_file(), "{safety} exists");

    // Every Worksite-scoped row is gone through the cascade.
    assert_eq!(row_count(&db, "worksites"), 0);
    assert_eq!(row_count(&db, "workers"), 0);
    assert_eq!(row_count(&db, "worker_attributes"), 0);
    assert_eq!(row_count(&db, "worker_drafts"), 0);
    let response =
        crate::actions::fixtures::dispatch(&db, &request("GET", "/api/worksite", None), &ids);
    assert_eq!(response.status, 200);
    assert_eq!(response.body, json!({ "worksite": null }));

    // Settings and schema stay.
    assert_eq!(get_app_settings(db.conn()).unwrap().theme, "dark");
    assert_eq!(schema_version(db.conn()), CURRENT_SCHEMA_VERSION);
    assert!(has_table(&db, "app_settings"));
    assert!(has_table(&db, "schema_migrations"));

    // The safety copy opens with the data that was erased.
    let copy =
        Db::open_keyed(&safety, Some(&fixture_key())).expect("the encrypted safety copy opens");
    assert_eq!(row_count(&copy, "worksites"), 1);
    let copy_worker: String = copy
        .conn()
        .query_row(
            "SELECT name FROM workers WHERE id = 'wiped-worker'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(copy_worker, "Wiped Worker");
    assert_eq!(get_app_settings(copy.conn()).unwrap().theme, "dark");
    drop(copy);

    drop(db);
    for path in [&target, &safety] {
        remove_database(path);
    }
}

#[test]
fn product_gap_16_reports_the_main_file_size_and_the_latest_main_or_wal_write() {
    let (db, ids, path) = file_database("data-gap16-metadata");
    // A write lands in the WAL, so the WAL carries the newest write time.
    db.conn()
        .execute(
            "INSERT INTO app_settings (key, value) VALUES ('gap16', 'written')",
            [],
        )
        .unwrap();

    let response = dispatch(&db, &request("GET", "/api/data-file", None), &ids);
    assert_eq!(response.status, 200);
    let body = &response.body;
    assert_eq!(body["path"], json!(std::fs::canonicalize(&path).unwrap()));

    let main_size = std::fs::metadata(&path).unwrap().len();
    assert_eq!(body["sizeBytes"], json!(main_size));

    let main_modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    let wal_modified = std::fs::metadata(format!("{path}-wal"))
        .unwrap()
        .modified()
        .unwrap();
    let latest = main_modified.max(wal_modified);
    assert_eq!(
        body["modifiedAt"],
        json!(iso_utc(db.conn(), latest).unwrap())
    );
    assert!(body["modifiedAt"].as_str().unwrap().ends_with('Z'));

    drop(db);
    remove_database(&path);
}

#[test]
fn product_gap_16_takes_the_later_write_time_when_the_wal_is_newer() {
    let scratch = std::env::temp_dir().join(format!("wobble-gap16-wal-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).unwrap();
    let main_path = scratch.join("main.sqlite");
    let wal_path = scratch.join("main.sqlite-wal");
    std::fs::write(&main_path, b"main").unwrap();
    // The WAL is written after the main file, so it has the later modification.
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(&wal_path, b"wal").unwrap();

    let (db, _ids) = seeded();
    let (size, modified) = database_file_metadata(db.conn(), &main_path);
    assert_eq!(size, Some(4));

    let wal_modified = std::fs::metadata(&wal_path).unwrap().modified().unwrap();
    assert!(wal_modified >= SystemTime::now() - Duration::from_secs(60));
    assert_eq!(modified, iso_utc(db.conn(), wal_modified));

    drop(db);
    let _ = std::fs::remove_dir_all(&scratch);
}

#[test]
fn product_gap_16_leaves_unreadable_metadata_unavailable() {
    let (db, _ids) = seeded();
    let missing = Path::new("/definitely/not/a/wobble/database.sqlite");

    assert_eq!(database_file_metadata(db.conn(), missing), (None, None));
}
