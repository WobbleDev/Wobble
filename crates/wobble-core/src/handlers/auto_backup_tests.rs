use super::*;
use crate::actions::{call_with_secret, Call};
use crate::db::open_seeded_keyed;
use crate::id::CounterId;
use crate::test_support::{seeded, temp_db_path};
use serde_json::{json, Value};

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

fn send(db: &Db, ids: &CounterId, action: &str, input: Value) -> Value {
    let secret = db.path().map(|_| key());
    serde_json::to_value(call_with_secret(
        db,
        secret.as_ref(),
        Call {
            action: action.to_owned(),
            input,
            worksite: None,
            locale: None,
        },
        ids,
    ))
    .unwrap()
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

    let status = send(&db, &ids, "readAutoBackup", Value::Null);
    assert_eq!(status["value"]["enabled"], json!(false));
    assert_eq!(status["value"]["frequency"], json!("daily"));
    assert_eq!(status["value"]["lastBackupAt"], Value::Null);
    assert_eq!(status["edit"], Value::Null);

    let run = send(&db, &ids, "runAutoBackup", json!({ "force": false }));
    assert_eq!(run["value"]["ran"], json!(false));
    assert!(copies(&path).is_empty());
}

#[test]
fn turning_it_on_writes_one_copy_that_opens_and_is_not_repeated_within_the_interval() {
    let (db, ids, path) = file_db("auto-on.sqlite");
    let on = send(&db, &ids, "changeAutoBackup", json!({ "enabled": true }));
    assert_eq!(on["value"]["enabled"], json!(true));

    let first = send(&db, &ids, "runAutoBackup", json!({ "force": false }));
    assert_eq!(first["value"]["ran"], json!(true));
    assert_eq!(first["value"]["autoBackup"]["failure"], Value::Null);
    assert!(first["value"]["autoBackup"]["lastBackupAt"].is_string());
    let written = copies(&path);
    assert_eq!(written.len(), 1);

    // The copy is a real, keyed database holding the same Worksite.
    let copy = std::path::Path::new(&path).with_file_name(&written[0]);
    let conn = crate::key::open_keyed_readonly(&copy, Some(&key())).expect("copy opens");
    let rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM worksites", [], |row| row.get(0))
        .unwrap();
    assert!(rows >= 1);

    let again = send(&db, &ids, "runAutoBackup", json!({ "force": false }));
    assert_eq!(again["value"]["ran"], json!(false));
    assert_eq!(copies(&path).len(), 1);

    let off = send(&db, &ids, "changeAutoBackup", json!({ "enabled": false }));
    assert_eq!(off["value"]["enabled"], json!(false));
}

#[test]
fn a_copy_older_than_the_interval_is_due_and_a_weekly_one_waits_longer() {
    let (db, ids, path) = file_db("auto-due.sqlite");
    send(&db, &ids, "changeAutoBackup", json!({ "enabled": true }));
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

    send(
        &db,
        &ids,
        "changeAutoBackup",
        json!({ "frequency": "weekly" }),
    );
    let weekly = send(&db, &ids, "runAutoBackup", json!({ "force": false }));
    assert_eq!(weekly["value"]["ran"], json!(false));

    send(
        &db,
        &ids,
        "changeAutoBackup",
        json!({ "frequency": "daily" }),
    );
    let daily = send(&db, &ids, "runAutoBackup", json!({ "force": false }));
    assert_eq!(daily["value"]["ran"], json!(true));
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
    let run = send(&db, &ids, "runAutoBackup", json!({ "force": true }));
    assert_eq!(run["value"]["ran"], json!(true));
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
    assert_eq!(first.auto_backup.failure, None);
    assert_eq!(second.auto_backup.failure, None);
    assert_eq!(copies(&path).len(), 2);
    assert_eq!(
        second.auto_backup.last_backup_at.as_deref(),
        Some("2099-01-01T00:00:00Z")
    );
}

#[test]
fn a_failed_copy_is_reported_with_fixed_copy_and_is_not_retried_at_once() {
    let (db, ids, path) = file_db("auto-fail.sqlite");
    send(&db, &ids, "changeAutoBackup", json!({ "enabled": true }));
    // A stamp that names a folder that does not exist makes the copy impossible to write,
    // whatever the platform's permissions.
    let failed = run_at(&db, true, Some(&key()), Some("no-such-folder/stamp")).unwrap();
    let failure = failed.auto_backup.failure.as_ref().expect("a failure");
    assert_eq!(failure.code, FAILURE_CODE);
    assert_eq!(failure.message, FAILURE_MESSAGE);
    assert!(!failure.at.is_empty());
    // No path and no OS text anywhere in the answer.
    let text = serde_json::to_string(&failed).unwrap();
    assert!(!text.contains("pre-auto"), "{text}");
    assert!(!text.contains("auto-fail"), "{text}");
    assert!(!text.contains("no-such-folder"), "{text}");
    assert!(copies(&path).is_empty());
    // It still leaves a line in the log, though the action itself worked.
    let logs = std::path::PathBuf::from(format!("{path}.logs"));
    let _ = std::fs::remove_dir_all(&logs);
    let log = crate::event_log::EventLog::new(&logs);
    let reply = crate::actions::answer(Ok((failed, None)));
    crate::handlers::diagnostics::log_action(&log, Some("runAutoBackup"), true, &reply);
    let logged = log.recent(2);
    std::fs::remove_dir_all(&logs).unwrap();
    assert!(
        logged[0].ends_with("INFO action name=runAutoBackup"),
        "{logged:?}"
    );
    assert!(logged[1].ends_with("WARN auto_backup_failed"), "{logged:?}");

    // Not due again straight away.
    let soon = send(&db, &ids, "runAutoBackup", json!({ "force": false }));
    assert_eq!(soon["value"]["ran"], json!(false));
    assert!(soon["value"]["autoBackup"]["failure"].is_object());

    // A forced copy that works clears the failure.
    let ok = send(&db, &ids, "runAutoBackup", json!({ "force": true }));
    assert_eq!(ok["value"]["ran"], json!(true));
    assert_eq!(ok["value"]["autoBackup"]["failure"], Value::Null);
}

#[test]
fn invalid_changes_are_refused_and_a_memory_database_has_nowhere_to_copy() {
    let (db, ids) = seeded();
    for input in [
        json!({}),
        json!({ "enabled": null }),
        json!({ "frequency": null }),
        json!({ "enabled": "yes" }),
        json!({ "frequency": "hourly" }),
        json!({ "enabled": true, "extra": 1 }),
        json!({ "extra": 1 }),
        json!([]),
        json!(null),
    ] {
        let reply = send(&db, &ids, "changeAutoBackup", input.clone());
        assert_eq!(reply["code"], json!("invalid_input"), "{input}: {reply}");
        assert!(reply.get("value").is_none(), "{input}");
    }
    for input in [
        json!({}),
        json!({ "force": "yes" }),
        json!({ "force": true, "extra": true }),
        json!([]),
    ] {
        let reply = send(&db, &ids, "runAutoBackup", input.clone());
        assert_eq!(reply["code"], json!("invalid_input"), "{input}: {reply}");
        assert!(reply.get("value").is_none(), "{input}");
    }
    let status = send(&db, &ids, "readAutoBackup", Value::Null);
    assert_eq!(status["value"]["available"], json!(false));
    let run = send(&db, &ids, "runAutoBackup", json!({ "force": true }));
    assert_eq!(run["value"]["ran"], json!(false));
}

#[test]
fn the_settings_wire_never_carries_the_backup_keys() {
    let (db, ids, _path) = file_db("auto-wire.sqlite");
    send(&db, &ids, "changeAutoBackup", json!({ "enabled": true }));
    let settings = send(&db, &ids, "readSettings", Value::Null);
    let text = settings.to_string();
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
