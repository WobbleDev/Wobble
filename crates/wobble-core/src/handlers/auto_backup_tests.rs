use super::*;
use crate::db::open_seeded_keyed;
use crate::id::CounterId;
use crate::router::dispatch_keyed;
use crate::test_support::{request, seeded, temp_db_path};

fn key() -> crate::key::Secret {
    crate::key::Secret::from_passphrase("auto backup fixture").unwrap()
}

fn file_db(name: &str) -> (Db, CounterId, String) {
    let path = temp_db_path(name);
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{path}{suffix}"));
    }
    let ids = CounterId::new();
    let db = open_seeded_keyed(&path, Some(&key()), &ids).expect("an encrypted database");
    (db, ids, path)
}

fn call(db: &Db, ids: &CounterId, method: &str, path: &str, body: Option<Value>) -> Response {
    let key = key();
    dispatch_keyed(db, &request(method, path, body), ids, Some(&key))
}

fn copies(path: &str) -> Vec<String> {
    let name = std::path::Path::new(path)
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let mut found: Vec<String> = std::fs::read_dir(std::path::Path::new(path).parent().unwrap())
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|file| file.starts_with(&format!("{name}.pre-auto-")))
        .collect();
    found.sort();
    found
}

#[test]
fn it_is_off_by_default_and_a_run_does_nothing_until_it_is_turned_on() {
    let (db, ids, path) = file_db("auto-off.sqlite");

    let status = call(&db, &ids, "GET", "/api/auto-backup", None);
    assert_eq!(status.status, 200);
    assert_eq!(status.body["autoBackup"]["enabled"], json!(false));
    assert_eq!(status.body["autoBackup"]["frequency"], json!("daily"));
    assert_eq!(status.body["autoBackup"]["lastBackupAt"], Value::Null);

    let run = call(&db, &ids, "POST", "/api/auto-backup/run", None);
    assert_eq!(run.body["ran"], json!(false));
    assert!(copies(&path).is_empty());
}

#[test]
fn turning_it_on_writes_one_copy_that_opens_and_is_not_repeated_within_the_interval() {
    let (db, ids, path) = file_db("auto-on.sqlite");
    let on = call(
        &db,
        &ids,
        "PUT",
        "/api/auto-backup",
        Some(json!({ "enabled": true })),
    );
    assert_eq!(on.body["autoBackup"]["enabled"], json!(true));

    let first = call(&db, &ids, "POST", "/api/auto-backup/run", None);
    assert_eq!(first.body["ran"], json!(true));
    assert_eq!(first.body["autoBackup"]["failure"], Value::Null);
    assert!(first.body["autoBackup"]["lastBackupAt"].is_string());
    let written = copies(&path);
    assert_eq!(written.len(), 1);

    // The copy is a real, keyed database holding the same Worksite.
    let copy = std::path::Path::new(&path).with_file_name(&written[0]);
    let conn = crate::key::open_keyed_readonly(&copy, Some(&key())).expect("copy opens");
    let rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM worksites", [], |row| row.get(0))
        .unwrap();
    assert!(rows >= 1);

    let again = call(&db, &ids, "POST", "/api/auto-backup/run", None);
    assert_eq!(again.body["ran"], json!(false));
    assert_eq!(copies(&path).len(), 1);
}

#[test]
fn a_copy_older_than_the_interval_is_due_and_a_weekly_one_waits_longer() {
    let (db, ids, path) = file_db("auto-due.sqlite");
    call(
        &db,
        &ids,
        "PUT",
        "/api/auto-backup",
        Some(json!({ "enabled": true })),
    );
    // Two days old: due when daily, not when weekly.
    let stamp: String = db
        .conn()
        .query_row(
            "SELECT strftime('%Y%m%dT%H%M%S', 'now', '-2 days')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    std::fs::write(format!("{path}.pre-auto-{stamp}.sqlite"), b"old").unwrap();

    call(
        &db,
        &ids,
        "PUT",
        "/api/auto-backup",
        Some(json!({ "frequency": "weekly" })),
    );
    let weekly = call(&db, &ids, "POST", "/api/auto-backup/run", None);
    assert_eq!(weekly.body["ran"], json!(false));

    call(
        &db,
        &ids,
        "PUT",
        "/api/auto-backup",
        Some(json!({ "frequency": "daily" })),
    );
    let daily = call(&db, &ids, "POST", "/api/auto-backup/run", None);
    assert_eq!(daily.body["ran"], json!(true));
    assert_eq!(copies(&path).len(), 2);
}

#[test]
fn back_up_now_ignores_the_schedule_and_only_the_newest_three_copies_stay() {
    let (db, ids, path) = file_db("auto-keep.sqlite");
    for day in 1..=4 {
        std::fs::write(
            format!("{path}.pre-auto-2026010{day}T000000.sqlite"),
            b"old",
        )
        .unwrap();
    }
    // Off, but "Back up now" still copies.
    let run = call(
        &db,
        &ids,
        "POST",
        "/api/auto-backup/run",
        Some(json!({ "force": true })),
    );
    assert_eq!(run.body["ran"], json!(true));
    let left = copies(&path);
    assert_eq!(left.len(), 3, "{left:?}");
    assert!(!left.iter().any(|name| name.contains("20260101")));
    assert!(!left.iter().any(|name| name.contains("20260102")));
}

#[test]
fn two_copies_in_the_same_second_both_succeed_and_read_back_as_one_instant() {
    let (db, _ids, path) = file_db("auto-twice.sqlite");
    let first = run_at(&db, true, Some(&key()), Some("20990101T000000")).unwrap();
    let second = run_at(&db, true, Some(&key()), Some("20990101T000000")).unwrap();
    assert_eq!(first.body["autoBackup"]["failure"], Value::Null);
    assert_eq!(second.body["autoBackup"]["failure"], Value::Null);
    assert_eq!(copies(&path).len(), 2);
    assert_eq!(
        second.body["autoBackup"]["lastBackupAt"],
        json!("2099-01-01T00:00:00Z")
    );
}

#[test]
fn a_failed_copy_is_reported_with_fixed_copy_and_is_not_retried_at_once() {
    let (db, ids, path) = file_db("auto-fail.sqlite");
    call(
        &db,
        &ids,
        "PUT",
        "/api/auto-backup",
        Some(json!({ "enabled": true })),
    );
    // A stamp that names a folder that does not exist makes the copy impossible to write,
    // whatever the platform's permissions.
    let failed = run_at(&db, true, Some(&key()), Some("no-such-folder/stamp")).unwrap();
    let failure = &failed.body["autoBackup"]["failure"];
    assert_eq!(failure["code"], json!(FAILURE_CODE));
    assert_eq!(failure["message"], json!(FAILURE_MESSAGE));
    assert!(failure["at"].is_string());
    // No path and no OS text anywhere in the answer.
    let text = failed.body.to_string();
    assert!(!text.contains("pre-auto"), "{text}");
    assert!(!text.contains("auto-fail"), "{text}");
    assert!(!text.contains("no-such-folder"), "{text}");
    assert!(copies(&path).is_empty());

    // Not due again straight away.
    let soon = call(&db, &ids, "POST", "/api/auto-backup/run", None);
    assert_eq!(soon.body["ran"], json!(false));
    assert!(soon.body["autoBackup"]["failure"].is_object());

    // A forced copy that works clears the failure.
    let ok = call(
        &db,
        &ids,
        "POST",
        "/api/auto-backup/run",
        Some(json!({ "force": true })),
    );
    assert_eq!(ok.body["ran"], json!(true));
    assert_eq!(ok.body["autoBackup"]["failure"], Value::Null);
}

#[test]
fn invalid_changes_are_refused_and_a_memory_database_has_nowhere_to_copy() {
    let (db, ids) = seeded();
    for body in [
        json!({}),
        json!({ "enabled": "yes" }),
        json!({ "frequency": "hourly" }),
        json!({ "enabled": true, "extra": 1 }),
        json!([]),
    ] {
        let response = dispatch_keyed(
            &db,
            &request("PUT", "/api/auto-backup", Some(body.clone())),
            &ids,
            None,
        );
        assert_eq!(response.status, 400, "{body}");
    }
    let status = dispatch_keyed(&db, &request("GET", "/api/auto-backup", None), &ids, None);
    assert_eq!(status.body["autoBackup"]["available"], json!(false));
    let run = dispatch_keyed(
        &db,
        &request(
            "POST",
            "/api/auto-backup/run",
            Some(json!({ "force": true })),
        ),
        &ids,
        None,
    );
    assert_eq!(run.status, 200);
    assert_eq!(run.body["ran"], json!(false));
}

#[test]
fn the_settings_wire_never_carries_the_backup_keys() {
    let (db, ids, _path) = file_db("auto-wire.sqlite");
    call(
        &db,
        &ids,
        "PUT",
        "/api/auto-backup",
        Some(json!({ "enabled": true })),
    );
    let settings = call(&db, &ids, "GET", "/api/settings", None);
    let text = settings.body.to_string();
    assert!(!text.contains("autoBackup"), "{text}");
}

#[test]
fn stamps_read_back_as_utc_timestamps_and_only_exact_stamps() {
    assert_eq!(
        stamp_to_iso("20261122T160014").as_deref(),
        Some("2026-11-22T16:00:14Z")
    );
    assert_eq!(stamp_to_iso("v3-20261122T160014"), None);
    assert_eq!(stamp_to_iso("2026112T1600140"), None);
}
