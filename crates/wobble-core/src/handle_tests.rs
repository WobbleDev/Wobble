use super::*;
use crate::actions::fixtures::{Request, Response};
use crate::id::CounterId;
use serde_json::Value;

fn call_action(
    app: &App,
    action: &str,
    input: Value,
    worksite: Option<&str>,
    ids: &CounterId,
) -> actions::Reply {
    app.call(
        actions::Call {
            action: action.to_owned(),
            input,
            worksite: worksite.map(str::to_owned),
            locale: None,
        },
        ids,
    )
}

/// What an action that must succeed answers.
fn run(app: &App, action: &str, input: Value, ids: &CounterId) -> Value {
    match call_action(app, action, input, None, ids) {
        actions::Reply::Done { value, .. } => value,
        actions::Reply::Failed(failure) => panic!("{action} failed: {failure:?}"),
    }
}

fn load_dataset(app: &App, ids: &CounterId) -> actions::Reply {
    call_action(app, "loadDataset", Value::Null, None, ids)
}

/// [`call_action`] with no Worksite named, answered as JSON.
fn call_app(app: &App, action: &str, input: Value, ids: &CounterId) -> Value {
    serde_json::to_value(call_action(app, action, input, None, ids)).unwrap()
}

fn is_done(reply: &Value) -> bool {
    reply.get("value").is_some()
}

#[test]
fn locked_app_rejects_datasets_with_stable_code_and_answers_boot_status() {
    let app = App::locked("/tmp/wobble-keyed-test-locked.sqlite");
    assert_eq!(app.db_path(), "/tmp/wobble-keyed-test-locked.sqlite");
    let ids = CounterId::new();
    let rejected = match load_dataset(&app, &ids) {
        actions::Reply::Failed(failure) => failure,
        actions::Reply::Done { .. } => panic!("expected locked rejection"),
    };
    assert_eq!(rejected.code, crate::key::BOOT_LOCKED_CODE);
    let message = rejected.message;
    assert!(message.to_lowercase().contains("unlock"), "{message}");
    assert!(!message.to_lowercase().contains("passphrase"));
    assert!(!message.to_lowercase().contains("key"));
    let status = call_app(&app, "bootStatus", Value::Null, &ids);
    assert!(is_done(&status), "{status}");
    assert_eq!(status["value"]["state"], serde_json::json!("locked"));
}

#[test]
fn open_app_answers_boot_status_as_open() {
    let app = App::open(":memory:");
    let ids = CounterId::new();
    let status = call_app(&app, "bootStatus", Value::Null, &ids);
    assert!(is_done(&status), "{status}");
    assert_eq!(status["value"]["state"], serde_json::json!("open"));
}
struct Files(std::path::PathBuf);
impl Files {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("wobble-boot-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> String {
        self.0.join("app.sqlite").to_str().unwrap().to_owned()
    }
}
impl Drop for Files {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
#[test]
fn create_requires_confirmed_credentials_and_initializes_no_worksite() {
    let files = Files::new();
    let path = files.path();
    let app = App::locked(&path);
    let ids = CounterId::new();
    for (passphrase, confirm) in [("", ""), ("   ", "   "), ("new", "different")] {
        let reply = call_app(
            &app,
            "createData",
            json!({"passphrase":passphrase,"confirm":confirm}),
            &ids,
        );
        assert_eq!(reply["code"], json!("boot_invalid_request"), "{reply}");
        assert!(!std::path::Path::new(&path).exists());
    }
    let created = call_app(
        &app,
        "createData",
        json!({"passphrase":"  exact á secret  ","confirm":"  exact á secret  "}),
        &ids,
    );
    assert!(is_done(&created), "{created}");
    let dataset = call_app(&app, "loadDataset", Value::Null, &ids);
    assert_eq!(dataset["value"]["worksites"], json!([]), "{dataset}");
    let conflict = call_app(
        &app,
        "createData",
        json!({"passphrase":"other","confirm":"other"}),
        &ids,
    );
    assert_eq!(conflict["code"], json!("boot_state_conflict"), "{conflict}");
}
#[test]
fn relaunch_locks_all_data_until_exact_passphrase_and_never_echoes_secret() {
    let files = Files::new();
    let path = files.path();
    let ids = CounterId::new();
    {
        let app = App::locked(&path);
        let created = call_app(
            &app,
            "createData",
            json!({"passphrase":"  private á credential  ","confirm":"  private á credential  "}),
            &ids,
        );
        assert!(is_done(&created), "{created}");
        let state = app.state.borrow();
        if let AppState::Encrypted { opened: open, .. } = &*state {
            open.db()
                .unwrap()
                .conn()
                .execute(
                    "INSERT INTO worksites (id, name) VALUES ('private', 'Private Worksite')",
                    [],
                )
                .unwrap();
        }
    }
    let app = App::locked(&path);
    for action in ["loadDataset", "readSettings", "readDataFile", "syncStatus"] {
        let refused = call_app(&app, action, Value::Null, &ids);
        assert_eq!(refused["code"], json!("database_locked"), "{refused}");
        assert!(!refused.to_string().contains("Private Worksite"));
    }
    let wrong = call_app(
        &app,
        "unlock",
        json!({"passphrase":"private á credential"}),
        &ids,
    );
    assert_eq!(wrong["code"], json!(crate::key::WRONG_KEY_CODE), "{wrong}");
    let reply = call_app(
        &app,
        "unlock",
        json!({"passphrase":"  private á credential  "}),
        &ids,
    );
    assert!(is_done(&reply), "{reply}");
    assert!(!reply.to_string().contains("credential"));
    let data = call_app(&app, "loadDataset", Value::Null, &ids);
    assert!(is_done(&data), "{data}");
    assert!(data.to_string().contains("Private Worksite"));
}
#[test]
fn boot_rotation_requires_current_and_confirmed_new_credentials() {
    let files = Files::new();
    let path = files.path();
    let ids = CounterId::new();
    let app = App::locked(&path);
    let created = call_app(
        &app,
        "createData",
        json!({"passphrase":"old","confirm":"old"}),
        &ids,
    );
    assert!(is_done(&created), "{created}");
    let wrong = call_app(
        &app,
        "changePassphrase",
        json!({"current":"wrong","next":"new","confirm":"new"}),
        &ids,
    );
    assert_eq!(wrong["code"], json!(crate::key::WRONG_KEY_CODE), "{wrong}");
    let mismatch = call_app(
        &app,
        "changePassphrase",
        json!({"current":"old","next":"new","confirm":"different"}),
        &ids,
    );
    assert_eq!(
        mismatch["code"],
        json!("boot_invalid_request"),
        "{mismatch}"
    );
    assert!(matches!(app.boot_state(), crate::key::BootState::Open));
    let reply = call_app(
        &app,
        "changePassphrase",
        json!({"current":"old","next":"new","confirm":"new"}),
        &ids,
    );
    assert!(is_done(&reply), "{reply}");
    assert!(std::path::Path::new(reply["value"]["safetyCopyPath"].as_str().unwrap()).exists());
    drop(app);
    let app = App::locked(&path);
    let old = call_app(&app, "unlock", json!({"passphrase":"old"}), &ids);
    assert_eq!(old["code"], json!(crate::key::WRONG_KEY_CODE), "{old}");
    let next = call_app(&app, "unlock", json!({"passphrase":"new"}), &ids);
    assert!(is_done(&next), "{next}");
}
#[test]
fn update_safety_copy_writes_verified_keyed_copy_prunes_to_three_and_refuses_when_locked() {
    let files = Files::new();
    let path = files.path();
    let ids = CounterId::new();
    let passphrase = "synthetic-update-copy-phrase";

    // Boot-locked app refuses.
    let app = App::locked(&path);
    assert_eq!(
        app.write_update_safety_copy().unwrap_err().code(),
        Some(crate::key::BOOT_LOCKED_CODE)
    );

    let created = call_app(
        &app,
        "createData",
        json!({"passphrase": passphrase, "confirm": passphrase}),
        &ids,
    );
    assert!(is_done(&created), "{created}");

    // App-locked refuses.
    let locked = call_app(&app, "lock", Value::Null, &ids);
    assert!(is_done(&locked), "{locked}");
    assert_eq!(
        app.write_update_safety_copy().unwrap_err().code(),
        Some(crate::key::APP_LOCKED_CODE)
    );
    let unlocked = call_app(&app, "unlockApp", json!({"passphrase": passphrase}), &ids);
    assert!(is_done(&unlocked), "{unlocked}");

    // Write 4 pre-update copies: newest 3 survive and open with the passphrase, with no WAL/SHM.
    let mut written = Vec::new();
    for _ in 0..4 {
        let dest = app.write_update_safety_copy().unwrap();
        assert!(dest.is_file());
        assert!(dest
            .file_name()
            .unwrap()
            .to_string_lossy()
            .contains(".pre-update-"));
        assert!(!std::path::PathBuf::from(format!("{}-wal", dest.display())).exists());
        assert!(!std::path::PathBuf::from(format!("{}-shm", dest.display())).exists());
        written.push(dest);
    }

    let surviving: Vec<_> = written.iter().filter(|p| p.exists()).collect();
    assert_eq!(surviving.len(), crate::safety_copies::KEEP_PER_KIND);

    // Verify surviving copy opens cleanly with the installation passphrase.
    let secret = crate::key::Secret::from_passphrase(passphrase).unwrap();
    let conn = crate::key::open_keyed(surviving[0], Some(&secret)).unwrap();
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM app_settings", [], |row| row.get(0))
        .unwrap();
    assert!(count >= 0);
}
#[test]
fn unrecognized_operation_marker_blocks_boot_and_preserves_all_evidence() {
    let files = Files::new();
    let path = files.path();
    let ids = CounterId::new();
    let app = App::locked(&path);
    let created = call_app(
        &app,
        "createData",
        json!({
            "passphrase":"marker credential", "confirm":"marker credential"
        }),
        &ids,
    );
    assert!(is_done(&created), "{created}");
    drop(app);
    let live_before = crate::key::file_hash_hex(std::path::Path::new(&path)).unwrap();
    let marker = crate::key::marker_path(std::path::Path::new(&path));
    let unknown = br#"{"version":999,"op":"unknown","phase":"unknown"}"#;
    std::fs::write(&marker, unknown).unwrap();
    let app = App::locked(&path);
    assert!(matches!(
        app.boot_state(),
        crate::key::BootState::Failed { .. }
    ));
    let refused = call_app(&app, "loadDataset", Value::Null, &ids);
    assert_eq!(
        refused["code"],
        json!("database_recovery_required"),
        "{refused}"
    );
    let unlock = call_app(
        &app,
        "unlock",
        json!({
            "passphrase":"marker credential"
        }),
        &ids,
    );
    assert!(!is_done(&unlock), "{unlock}");
    assert_eq!(std::fs::read(&marker).unwrap(), unknown);
    assert_eq!(
        crate::key::file_hash_hex(std::path::Path::new(&path)).unwrap(),
        live_before
    );
}

#[test]
fn window_preference_is_unavailable_until_authenticated() {
    let files = Files::new();
    let path = files.path();
    let app = App::locked(&path);
    let ids = CounterId::new();
    assert_eq!(app.unlocked_window_preference().unwrap(), None);
    assert!(!std::path::Path::new(&path).exists());
    let created = call_app(
        &app,
        "createData",
        json!({"passphrase":"window credential","confirm":"window credential"}),
        &ids,
    );
    assert!(is_done(&created), "{created}");
    assert_eq!(app.unlocked_window_preference().unwrap(), Some(true));
    run(
        &app,
        "saveSettings",
        json!({ "rememberWindow": false }),
        &ids,
    );
    assert_eq!(app.unlocked_window_preference().unwrap(), Some(false));
}
#[test]
fn conversion_reports_actual_encrypted_live_and_recovery_paths() {
    let files = Files::new();
    let path = files.path();
    let ids = CounterId::new();
    let fixture = files.0.join("plaintext-v31.sqlite");
    drop(crate::db::open_seeded_legacy_fixture(&fixture.to_string_lossy(), &ids).unwrap());
    std::fs::copy(&fixture, &path).unwrap(); // LEGACY-PLAINTEXT-FIXTURE: conversion input.
    let fixture_hash = crate::key::file_hash_hex(&fixture).unwrap();
    let app = App::locked(&path);
    let refused = call_app(&app, "loadDataset", Value::Null, &ids);
    assert_eq!(refused["code"], json!("database_locked"), "{refused}");
    let reply = call_app(
        &app,
        "unlock",
        json!({"passphrase":"converted credential","confirm":"converted credential"}),
        &ids,
    );
    assert!(is_done(&reply), "{reply}");
    assert_eq!(reply["value"]["encrypted"], true);
    let live = reply["value"]["conversion"]["databasePath"]
        .as_str()
        .unwrap();
    let recovery = reply["value"]["conversion"]["recoveryPath"]
        .as_str()
        .unwrap();
    assert_eq!(
        std::fs::canonicalize(live).unwrap(),
        std::fs::canonicalize(&path).unwrap()
    );
    let key = crate::key::Secret::from_passphrase("converted credential").unwrap();
    for value in [live, recovery] {
        assert!(crate::key::verify_copy_keyed(std::path::Path::new(value), Some(&key)).is_ok());
        assert!(crate::key::verify_copy_keyed(std::path::Path::new(value), None).is_err());
    }
    assert_eq!(crate::key::file_hash_hex(&fixture).unwrap(), fixture_hash);
    assert!(!reply.to_string().contains("converted credential"));
}

#[test]
fn failed_restore_reports_only_verified_pre_operation_recovery() {
    let files = Files::new();
    let path = files.path();
    let source = files.0.join("invalid-backup.sqlite");
    let ids = CounterId::new();
    let install = crate::key::Secret::from_passphrase("installation").unwrap();
    let backup = crate::key::Secret::from_passphrase("backup").unwrap();
    {
        let db = Db::open_keyed(&path, Some(&install)).unwrap();
        db.conn()
            .execute(
                "INSERT INTO worksites (id, name) VALUES ('original', 'Original Worksite')",
                [],
            )
            .unwrap();
        let source_db = Db::open_keyed(source.to_str().unwrap(), Some(&backup)).unwrap();
        source_db
            .conn()
            .execute_batch("DROP TABLE app_settings;")
            .unwrap();
    }
    let before = crate::key::file_hash_hex(&source).unwrap();
    let app = App::open_keyed(&path, Some(&install));
    let reply = call_app(
        &app,
        "restore",
        json!({"path":source,"sourcePassphrase":"backup"}),
        &ids,
    );
    assert!(!is_done(&reply), "{reply}");
    assert!(reply.get("value").is_none());
    let recovery = std::path::Path::new(reply["details"]["recoveryPath"].as_str().unwrap());
    assert!(crate::key::verify_copy_keyed(recovery, Some(&install)).is_ok());
    assert_eq!(
        crate::replacement::records(recovery, Some(&install)).unwrap(),
        crate::replacement::records(std::path::Path::new(&path), Some(&install)).unwrap()
    );
    assert_eq!(crate::key::file_hash_hex(&source).unwrap(), before);
    assert!(matches!(app.boot_state(), crate::key::BootState::Open));
    assert!(matches!(
        load_dataset(&app, &ids),
        actions::Reply::Done { value, .. } if value.to_string().contains("Original Worksite")
    ));
}
#[test]
fn no_key_persistent_constructors_never_bootstrap_or_serve_plaintext() {
    let files = Files::new();
    let path = files.path();
    let ids = CounterId::new();
    let error = match Db::open(&path) {
        Ok(_) => panic!("a persistent file requires a credential"),
        Err(error) => error,
    };
    assert_eq!(error.code(), Some("database_locked"));
    assert!(!std::path::Path::new(&path).exists());
    for app in [App::open(&path), App::open_keyed(&path, None)] {
        assert!(matches!(
            load_dataset(&app, &ids),
            actions::Reply::Failed(failure) if failure.code == "database_locked"
        ));
    }
    assert!(!std::path::Path::new(&path).exists());
    let key = crate::key::Secret::from_passphrase("required credential").unwrap();
    let encrypted = App::open_keyed(&path, Some(&key));
    assert!(matches!(
        load_dataset(&encrypted, &ids),
        actions::Reply::Done { .. }
    ));
    let before = crate::key::file_hash_hex(std::path::Path::new(&path)).unwrap();
    assert!(Db::open(&path).is_err());
    assert!(matches!(
        load_dataset(&App::open(&path), &ids),
        actions::Reply::Failed(failure) if failure.code == "database_locked"
    ));
    assert_eq!(
        crate::key::file_hash_hex(std::path::Path::new(&path)).unwrap(),
        before
    );
}
#[test]
fn a_locked_app_refuses_every_action() {
    let files = Files::new();
    let path = files.path();
    let key = crate::key::Secret::from_passphrase("synthetic").unwrap();
    drop(App::open_keyed(&path, Some(&key)));
    let app = App::locked(&path);
    for action in ["listLanguages", "addLanguage", "noSuchAction"] {
        let reply = call_app(&app, action, json!({ "name": "Welsh" }), &CounterId::new());
        assert_eq!(reply["code"], json!("database_locked"), "{action}");
    }
}

/// The diagnostics log holds events, action names and codes, and nothing a person
/// typed. Every call below carries a synthetic name, email, phone number, note and path;
/// none of them may appear anywhere in the log folder, and every line has the fixed shape.
#[test]
fn the_diagnostics_log_never_holds_names_emails_phone_numbers_notes_or_paths() {
    const SECRETS: [&str; 7] = [
        "Zed Testname",
        "zed.testname@example.test",
        "+1 555 010 0199",
        "Zed asked about the night shift",
        "zed-testname-folder",
        "passphrase for zed",
        "Zed Worksite",
    ];
    let files = Files::new();
    let path = files.path();
    let logs = files.0.join("logs");
    let ids = CounterId::new();
    let key = crate::key::Secret::from_passphrase("passphrase for zed").unwrap();
    let mut app = App::open_keyed(&path, Some(&key));
    app.set_event_log(&logs);

    let person = json!({
        "name": "Zed Testname",
        "email": "zed.testname@example.test",
        "phone": "+1 555 010 0199",
        "notes": [{ "text": "Zed asked about the night shift" }],
        "worksite": "Zed Worksite",
    });
    let _ = app.with_sync_db(|db| {
        crate::sync::capture::save_dropbox_account(
            db.conn(),
            &crate::sync::capture::DropboxAccount {
                account_id: "dbid:zed".to_owned(),
                email: Some("zed.testname@example.test".to_owned()),
                refresh_token: zeroize::Zeroizing::new("passphrase for zed".to_owned()),
            },
        )
    });
    let backup_path = files.0.join("zed-testname-folder").join("backup.sqlite");
    call_action(
        &app,
        "zed.testname@example.test",
        person.clone(),
        None,
        &ids,
    );

    call_action(&app, "createWorksite", Value::Null, None, &ids);
    let enabled = call_app(
        &app,
        "sync",
        json!({ "action": "enable", "mode": "direct_arti" }),
        &ids,
    );
    assert!(is_done(&enabled), "{enabled}");
    for (action, input) in [
        (
            "sync",
            json!({ "action": "renameDevice", "name": "Zed Testname" }),
        ),
        (
            "sync",
            json!({ "action": "invite", "target": "zed.testname@example.test" }),
        ),
        ("syncAccount", Value::Null),
        ("syncStatus", Value::Null),
        (
            "restore",
            json!({ "path": backup_path, "sourcePassphrase": "passphrase for zed" }),
        ),
        ("unlock", json!({ "passphrase": "passphrase for zed" })),
        ("erase", json!({ "confirm": "Zed Testname" })),
        ("addLanguage", json!({ "name": "Zed Testname" })),
        ("addLanguage", json!({ "name": "Zed Testname", "x": 1 })),
        ("saveSettings", person.clone()),
        ("backUp", json!({ "path": backup_path })),
        ("runAutoBackup", json!({ "force": true })),
        ("Zed Testname", person.clone()),
    ] {
        let reply = call_app(&app, action, input, &ids);
        if action == "sync" {
            if let Some(ticket) = reply["value"]["ticket"].as_str() {
                call_app(
                    &app,
                    "sync",
                    json!({ "action": "inspect", "ticket": ticket }),
                    &ids,
                );
            }
        }
    }
    let logged = std::fs::read_to_string(logs.join("wobble.log")).unwrap();
    for line in [
        "action name=addLanguage\n",
        "action name=addLanguage code=invalid_input\n",
        "action name=saveSettings code=invalid_input\n",
        "action name=backUp code=backup_destination_invalid\n",
        "action name=runAutoBackup\n",
        "action name=unknown code=unknown_action\n",
    ] {
        assert!(logged.contains(line), "{line} is not in the log:\n{logged}");
    }

    // Something was logged (the log works), and the reader sees it through the action.
    let served = run(&app, "readLogs", Value::Null, &ids);
    assert_eq!(served["available"], json!(true));
    let served_lines = served["lines"].as_array().unwrap();
    assert!(served_lines.len() >= 4, "{served_lines:?}");

    let mut seen = 0;
    for entry in std::fs::read_dir(&logs).unwrap().flatten() {
        let text = std::fs::read_to_string(entry.path()).unwrap();
        for secret in SECRETS {
            assert!(!text.contains(secret), "{secret} reached the log:\n{text}");
            assert!(
                !text.to_lowercase().contains(&secret.to_lowercase()),
                "{secret} reached the log"
            );
        }
        for line in text.lines() {
            seen += 1;
            let mut parts = line.split(' ');
            let stamp = parts.next().unwrap();
            assert!(
                stamp.len() == 20 && stamp.ends_with('Z') && stamp.as_bytes()[10] == b'T',
                "{line}"
            );
            assert!(
                ["INFO", "WARN", "ERROR"].contains(&parts.next().unwrap()),
                "{line}"
            );
            let event = parts.next().unwrap();
            assert!(
                event.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'),
                "{line}"
            );
            for field in parts {
                let (key, value) = field.split_once('=').expect(line);
                assert!(key.bytes().all(|b| b.is_ascii_lowercase()), "{line}");
                assert!(
                    value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_.-/:".contains(&b)),
                    "{line}"
                );
            }
        }
    }
    assert!(seen >= 4);
    // The same holds for what the Copy button reads.
    let copied = served_lines
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("\n");
    for secret in SECRETS {
        assert!(!copied.contains(secret));
    }
}

/// One Worker to assess, in a Worksite that either stays on this device or is synced.
struct Assessed {
    app: App,
    ids: CounterId,
    worksite: String,
    worker: String,
}

/// Everything an Assessment edit may write.
#[derive(Debug, PartialEq)]
struct Stored {
    assessment: String,
    /// Changes waiting to be sent to other devices.
    queued: i64,
    /// The Sync document; a local-only Worksite has none.
    document: Option<Vec<u8>>,
}

impl Stored {
    fn document_assessment(&self, worker: &str) -> Option<String> {
        let document = crate::sync::crdt::WorksiteCrdt::from_bytes(self.document.as_ref()?);
        Some(document.unwrap().extract_raw_worker(worker)?.assessment)
    }
}

impl Assessed {
    fn new(synced: bool) -> Self {
        let app = App::open(":memory:");
        let ids = CounterId::new();
        let worksite = new_worksite(&app, &ids);
        let created = assessed_dispatch(
            &app,
            &in_worksite(
                "createWorker",
                "",
                &worksite,
                json!({ "name": "Ada Example" }),
            ),
            &ids,
        );
        let worker = created.body["worker"]["id"].as_str().unwrap().to_owned();
        let assessed = Self {
            app,
            ids,
            worksite,
            worker,
        };
        if synced {
            assessed.with_db(|db| {
                let identity =
                    crate::sync::crypto::DeviceIdentity::generate("dev-a".to_owned()).unwrap();
                crate::sync::capture::save_device_identity(db.conn(), &identity).unwrap();
                crate::sync::capture::enable_worksite_sync(
                    db.conn(),
                    &assessed.worksite,
                    crate::sync::SyncMode::AlwaysAvailableDropbox,
                    None,
                )
                .unwrap();
                // Turning Sync on queues the whole Worksite; only the edits are counted here.
                db.conn().execute("DELETE FROM sync_outbox", []).unwrap();
            });
        }
        assessed
    }

    fn with_db<T>(&self, work: impl FnOnce(&Db) -> T) -> T {
        match &*self.app.state.borrow() {
            AppState::Legacy(Ok(db)) => work(db),
            _ => panic!("an in-memory app has an open database"),
        }
    }

    fn patch(&self, worksite: &str, worker: &str, body: Value) -> Response {
        assessed_dispatch(
            &self.app,
            &in_worksite("editWorker", worker, worksite, body),
            &self.ids,
        )
    }

    fn assess(&self, value: &str) -> Response {
        let body = json!({ "field": "assessment", "value": value });
        self.patch(&self.worksite, &self.worker, body)
    }

    fn stored(&self) -> Stored {
        self.with_db(|db| {
            let conn = db.conn();
            Stored {
                assessment: conn
                    .query_row(
                        "SELECT assessment FROM workers WHERE id = ?1",
                        [&self.worker],
                        |row| row.get(0),
                    )
                    .unwrap(),
                queued: conn
                    .query_row("SELECT count(*) FROM sync_outbox", [], |row| row.get(0))
                    .unwrap(),
                document: conn
                    .query_row("SELECT worksite_id FROM sync_worksite_state", [], |row| {
                        row.get::<_, String>(0)
                    })
                    .ok()
                    .map(|ws| {
                        let document = crate::sync::capture::load_crdt(conn, &ws).unwrap();
                        document.export_full_snapshot().unwrap()
                    }),
            }
        })
    }
}

fn assessed_dispatch(app: &App, request: &Request, ids: &CounterId) -> Response {
    match &*app.state.borrow() {
        AppState::Legacy(Ok(db)) => crate::actions::fixtures::dispatch(db, request, ids),
        _ => panic!("an in-memory app has an open database"),
    }
}

fn new_worksite(app: &App, ids: &CounterId) -> String {
    match call_action(app, "createWorksite", Value::Null, None, ids) {
        actions::Reply::Done { value, .. } => value["id"].as_str().unwrap().to_owned(),
        actions::Reply::Failed(failure) => panic!("createWorksite failed: {failure:?}"),
    }
}

fn in_worksite(action: &str, id: &str, worksite: &str, body: Value) -> Request {
    crate::actions::fixtures::request(action, id, Some(worksite), Some(body))
}

#[test]
fn an_assessment_change_is_saved_and_so_is_changing_it_back() {
    for synced in [false, true] {
        let assessed = Assessed::new(synced);
        assert_eq!(assessed.stored().assessment, "Unassessed");
        assert_eq!(assessed.stored().document.is_some(), synced);

        for (edits, value) in [(1, "Leader"), (2, "Unassessed")] {
            let reply = assessed.assess(value);
            assert_eq!(reply.status, 200, "{}", reply.body);
            assert_eq!(reply.body["worker"]["id"], json!(assessed.worker));
            assert_eq!(reply.body["worker"]["assessment"], json!(value));

            let stored = assessed.stored();
            assert_eq!(stored.assessment, value);
            assert_eq!(stored.queued, if synced { edits } else { 0 });
            assert_eq!(
                stored.document_assessment(&assessed.worker),
                synced.then(|| value.to_owned())
            );
        }
    }
}

#[test]
fn an_unchanged_assessment_is_answered_and_queues_nothing() {
    for synced in [false, true] {
        let assessed = Assessed::new(synced);
        let before = assessed.stored();

        let reply = assessed.assess("Unassessed");

        assert_eq!(reply.status, 200, "{}", reply.body);
        assert_eq!(reply.body["worker"]["assessment"], json!("Unassessed"));
        assert_eq!(assessed.stored(), before);
    }
}

#[test]
fn an_invalid_assessment_is_refused_and_nothing_is_written() {
    let assessed = Assessed::new(true);
    let before = assessed.stored();

    for input in [
        json!({ "id": assessed.worker, "change": { "kind": "assessment", "value": "leader" } }),
        json!({ "id": assessed.worker, "change": { "kind": "assessment", "value": "Leader " } }),
        json!({ "id": assessed.worker, "change": { "kind": "assessment", "value": "" } }),
        json!({ "id": assessed.worker, "change": { "kind": "assessment", "value": 42 } }),
        json!({ "id": assessed.worker, "change": { "kind": "assessment", "value": null } }),
        json!({ "id": assessed.worker, "change": { "kind": "assessment" } }),
        json!({ "id": assessed.worker, "change": { "kind": "assessment", "value": "Leader", "note": "" } }),
    ] {
        let reply = assessed.app.call(
            crate::actions::Call {
                action: "editWorker".to_owned(),
                input: input.clone(),
                worksite: Some(assessed.worksite.clone()),
                locale: None,
            },
            &assessed.ids,
        );

        assert!(
            matches!(reply, crate::actions::Reply::Failed(f) if f.code == "invalid_input"),
            "{input}"
        );
        assert_eq!(assessed.stored(), before, "{input}");
    }
}

#[test]
fn an_assessment_for_a_missing_worker_or_another_worksite_is_not_found() {
    let assessed = Assessed::new(true);
    let other = new_worksite(&assessed.app, &assessed.ids);
    let before = assessed.stored();
    let body = json!({ "field": "assessment", "value": "Leader" });

    for (worksite, worker) in [
        (assessed.worksite.as_str(), "nobody"),
        (other.as_str(), assessed.worker.as_str()),
    ] {
        let reply = assessed.patch(worksite, worker, body.clone());

        assert_eq!(reply.status, 404, "{worksite} {worker}");
        assert_eq!(
            reply.body,
            json!({ "message": "Worker not found.", "code": "worker_not_found" })
        );
        assert_eq!(assessed.stored(), before);
    }
}

#[test]
fn a_failed_sync_capture_refuses_the_assessment_only_where_the_worksite_is_synced() {
    for synced in [false, true] {
        let assessed = Assessed::new(synced);
        let before = assessed.stored();
        // Every attempt to queue a change for other devices now fails.
        assessed.with_db(|db| {
            db.conn()
                .execute_batch(
                    "CREATE TRIGGER refuse_capture BEFORE INSERT ON sync_outbox \
                     BEGIN SELECT RAISE(ABORT, 'capture refused'); END",
                )
                .unwrap();
        });

        let reply = assessed.assess("Leader");

        if synced {
            assert_eq!(reply.status, 500, "{}", reply.body);
            assert_eq!(
                reply.body,
                json!({ "message": "capture refused", "code": "database" })
            );
            assert_eq!(assessed.stored(), before);
        } else {
            // A local-only Worksite captures nothing, so the same fault cannot stop its save.
            assert_eq!(reply.status, 200, "{}", reply.body);
            assert_eq!(assessed.stored().assessment, "Leader");
        }
    }
}

#[test]
fn a_restore_forgets_the_edits_made_before_it() {
    let files = Files::new();
    let path = files.path();
    let backup = files.0.join("backup.sqlite");
    let ids = CounterId::new();
    let key = crate::key::Secret::from_passphrase("installation").unwrap();
    let app = App::open_keyed(&path, Some(&key));
    let worksite = new_worksite(&app, &ids);
    let body = json!({ "name": "Ada Example" });
    let added = app
        .with_sync_db(|db| {
            Ok(crate::actions::fixtures::dispatch(
                db,
                &in_worksite("createWorker", "", &worksite, body),
                &ids,
            ))
        })
        .unwrap();
    let edit = added.edit.unwrap();
    run(&app, "backUp", json!({ "path": backup }), &ids);
    let restored = call_app(
        &app,
        "restore",
        json!({ "path": backup, "sourcePassphrase": "installation" }),
        &ids,
    );
    assert!(is_done(&restored), "{restored}");

    let body = json!({ "edit": edit });
    let response = app
        .with_sync_db(|db| {
            Ok(crate::actions::fixtures::dispatch(
                db,
                &in_worksite("undo", "", &worksite, body),
                &ids,
            ))
        })
        .unwrap();

    assert_eq!(response.body["code"], json!("undo_expired"));
}

/// A type that holds a [`SecretText`] cannot derive `Debug` either, so no message or log line can
/// print a passphrase by accident. This stops compiling, as ambiguous, once it has one.
#[test]
fn a_passphrase_has_no_debug_text() {
    trait NoDebug<Marker> {
        fn check() {}
    }
    impl<T> NoDebug<()> for T {}
    impl<T: std::fmt::Debug> NoDebug<u8> for T {}
    <SecretText as NoDebug<_>>::check();
}

/// After an operation that failed part-way the data can be closed under an unlocked app.
#[test]
fn an_unlocked_app_whose_data_is_closed_refuses_restore_and_can_still_change_the_passphrase() {
    let files = Files::new();
    let path = files.path();
    let ids = CounterId::new();
    let key = crate::key::Secret::from_passphrase("installation").unwrap();
    let app = App::open_keyed(&path, Some(&key));
    if let AppState::Encrypted { opened: open, .. } = &mut *app.state.borrow_mut() {
        open.close_for_test();
    }
    let status = call_app(&app, "bootStatus", Value::Null, &ids);
    assert_eq!(status["value"]["state"], json!("failed"), "{status}");
    for (action, input) in [
        ("restore", json!({ "path": "/nowhere", "legacy": true })),
        ("erase", json!({ "confirm": "erase" })),
        ("syncStatus", Value::Null),
    ] {
        let reply = call_app(&app, action, input, &ids);
        assert_eq!(
            reply["code"],
            json!("database_recovery_required"),
            "{action}: {reply}"
        );
    }
    let changed = call_app(
        &app,
        "changePassphrase",
        json!({ "current": "installation", "next": "next", "confirm": "next" }),
        &ids,
    );
    assert!(is_done(&changed), "{changed}");
    assert!(matches!(app.boot_state(), crate::key::BootState::Open));
}

/// Every refusal of a new passphrase leaves the file that is already there as it was.
#[test]
fn a_refused_create_or_conversion_leaves_the_existing_file_alone() {
    let files = Files::new();
    let path = files.path();
    let ids = CounterId::new();
    let key = crate::key::Secret::from_passphrase("installation").unwrap();
    let hash = || crate::key::file_hash_hex(std::path::Path::new(&path)).unwrap();

    drop(App::open_keyed(&path, Some(&key)));
    let before = hash();
    let app = App::locked(&path);
    let other = json!({ "passphrase": "other", "confirm": "other" });
    let created = call_app(&app, "createData", other, &ids);
    assert_eq!(created["code"], json!("boot_state_conflict"), "{created}");
    assert_eq!(hash(), before);

    std::fs::remove_file(&path).unwrap();
    drop(crate::db::open_seeded_legacy_fixture(&path, &ids).unwrap());
    let before = hash();
    let app = App::locked(&path);
    for input in [
        json!({ "passphrase": "new", "confirm": "different" }),
        json!({ "passphrase": "new" }),
    ] {
        let converted = call_app(&app, "unlock", input, &ids);
        assert_eq!(
            converted["code"],
            json!("boot_invalid_request"),
            "{converted}"
        );
        assert_eq!(hash(), before);
    }
}

#[test]
fn an_unlock_that_needs_recovery_says_so_from_then_on() {
    let files = Files::new();
    let path = files.path();
    let ids = CounterId::new();
    let key = crate::key::Secret::from_passphrase("installation").unwrap();
    drop(App::open_keyed(&path, Some(&key)));
    let app = App::locked(&path);
    let marker = crate::key::marker_path(std::path::Path::new(&path));
    std::fs::write(
        &marker,
        r#"{"version":999,"op":"unknown","phase":"unknown"}"#,
    )
    .unwrap();

    let unlock = call_app(
        &app,
        "unlock",
        json!({ "passphrase": "installation" }),
        &ids,
    );
    assert!(!is_done(&unlock), "{unlock}");
    let status = call_app(&app, "bootStatus", Value::Null, &ids);
    assert_eq!(status["value"]["state"], json!("failed"), "{status}");
    assert_eq!(status["value"]["recoveryPath"], json!(marker), "{status}");
}

#[test]
fn read_logs_answers_when_locked() {
    let files = Files::new();
    let mut app = App::locked(&files.path());
    let read = |app: &App| run(app, "readLogs", Value::Null, &CounterId::new());
    assert_eq!(read(&app), json!({ "available": false, "lines": [] }));

    app.set_event_log(files.0.join("logs"));

    let logs = read(&app);
    assert_eq!(logs["available"], json!(true));
    let lines = logs["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].as_str().unwrap().contains("app_started"));
}

/// Both kinds of copy are written with the installation's key, and each leaves a line in the log.
#[test]
fn every_copy_is_encrypted_and_logged() {
    let files = Files::new();
    let logs = files.0.join("logs");
    let mut app = App::locked(&files.path());
    app.set_event_log(&logs);
    let ids = CounterId::new();
    let passphrase = json!({ "passphrase": "installation", "confirm": "installation" });
    run(&app, "createData", passphrase, &ids);
    let copies = || -> Vec<std::path::PathBuf> {
        let entries = std::fs::read_dir(&files.0).unwrap();
        let paths = entries.map(|entry| entry.unwrap().path());
        paths
            .filter(|path| {
                let name = path.file_name().unwrap().to_string_lossy();
                name.contains(".pre-auto-") || name == "exported.sqlite"
            })
            .collect()
    };

    let copied = run(&app, "runAutoBackup", json!({ "force": true }), &ids);
    assert_eq!(copied["ran"], json!(true));
    assert_eq!(copied["autoBackup"]["failure"], Value::Null);
    run(
        &app,
        "backUp",
        json!({ "path": files.0.join("exported.sqlite") }),
        &ids,
    );

    assert_eq!(copies().len(), 2);
    for copy in copies() {
        let start = &std::fs::read(&copy).unwrap()[..16];
        assert_ne!(start, b"SQLite format 3\0", "{}", copy.display());
    }
    let logged = std::fs::read_to_string(logs.join("wobble.log")).unwrap();
    assert!(logged.contains("INFO action name=runAutoBackup\n"));
    assert!(logged.contains("INFO action name=backUp\n"));
    assert!(!logged.contains("auto_backup_failed"));
}

#[test]
fn successful_draft_writes_stay_out_of_the_log_while_failures_are_logged_without_content() {
    let files = Files::new();
    let path = files.path();
    let logs = files.0.join("logs");
    let ids = CounterId::new();
    let key = crate::key::Secret::from_passphrase("synthetic").unwrap();
    let mut app = App::open_keyed(&path, Some(&key));
    app.set_event_log(&logs);
    let worksite = new_worksite(&app, &ids);
    let actions::Reply::Done { value, .. } =
        call_action(&app, "loadDataset", Value::Null, Some(&worksite), &ids)
    else {
        panic!("loadDataset failed");
    };
    let attributes: serde_json::Map<String, Value> = value["attributes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|def| {
            let empty = if def["kind"] == "category" {
                json!("")
            } else {
                json!([])
            };
            (def["id"].as_str().unwrap().to_owned(), empty)
        })
        .collect();
    let secret = "Zed Draft Secret";
    let valid_update = json!({
        "name": secret,
        "email": "",
        "phone": "",
        "assessment": "Unassessed",
        "attributes": attributes,
        "agitations": [],
        "languages": [],
        "relationships": [],
        "notes": []
    });

    let log_file = logs.join("wobble.log");
    let before = std::fs::read_to_string(&log_file).unwrap();

    let draft = |update: &Value| json!({ "id": "new", "update": update, "pendingNote": { "text": secret }, "base": null });
    for (action, input) in [
        ("saveDraft", draft(&valid_update)),
        ("deleteDraft", json!({ "id": "new" })),
    ] {
        let reply = call_app(&app, action, input, &ids);
        assert!(is_done(&reply), "{reply}");
    }

    assert_eq!(
        std::fs::read_to_string(&log_file).unwrap(),
        before,
        "quiet draft writes should not log"
    );

    let mut invalid_update = valid_update;
    invalid_update["assessment"] = json!("Nonsense");
    let reply = call_app(&app, "saveDraft", draft(&invalid_update), &ids);
    assert_eq!(reply["code"], json!("invalid_worker"));

    let logged = std::fs::read_to_string(&log_file).unwrap();
    assert!(
        logged.contains("WARN action name=saveDraft code=invalid_worker\n"),
        "{logged}"
    );
    assert!(!logged.contains(secret), "{logged}");
}
