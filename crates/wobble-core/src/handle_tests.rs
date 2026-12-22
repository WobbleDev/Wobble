use super::*;
use crate::id::CounterId;

fn req(method: &str, path: &str) -> Request {
    Request {
        method: method.to_owned(),
        path: path.to_owned(),
        query: String::new(),
        headers: Vec::new(),
        body: None,
    }
}

#[test]
fn locked_app_rejects_datasets_with_stable_code_and_answers_boot_status() {
    let app = App::locked("/tmp/wobble-keyed-test-locked.sqlite");
    assert_eq!(app.db_path(), "/tmp/wobble-keyed-test-locked.sqlite");
    let ids = CounterId::new();
    let rejected = app.handle(&req("GET", "/api/dataset"), &ids);
    assert_eq!(rejected.status, 423);
    assert_eq!(
        rejected.body["code"],
        serde_json::json!(crate::key::BOOT_LOCKED_CODE)
    );
    let message = rejected.body["message"].as_str().unwrap_or_default();
    assert!(message.to_lowercase().contains("unlock"), "{message}");
    assert!(!message.to_lowercase().contains("passphrase"));
    assert!(!message.to_lowercase().contains("key"));
    let status = app.handle(&req("GET", "/api/boot-status"), &ids);
    assert_eq!(status.status, 200);
    assert_eq!(status.body["state"], serde_json::json!("locked"));
}

#[test]
fn open_app_answers_boot_status_as_open() {
    let app = App::open(":memory:");
    let ids = CounterId::new();
    let status = app.handle(&req("GET", "/api/boot-status"), &ids);
    assert_eq!(status.status, 200);
    assert_eq!(status.body["state"], serde_json::json!("open"));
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
fn post(path: &str, body: Value) -> Request {
    Request {
        method: "POST".to_owned(),
        path: path.to_owned(),
        query: String::new(),
        headers: vec![],
        body: Some(body.to_string()),
    }
}
#[test]
fn create_requires_confirmed_credentials_and_initializes_no_worksite() {
    let files = Files::new();
    let path = files.path();
    let app = App::locked(&path);
    let ids = CounterId::new();
    for (passphrase, confirm) in [("", ""), ("   ", "   "), ("new", "different")] {
        assert_eq!(
            app.handle(
                &post(
                    "/api/boot-create",
                    json!({"passphrase":passphrase,"confirm":confirm})
                ),
                &ids
            )
            .status,
            400
        );
        assert!(!std::path::Path::new(&path).exists());
    }
    assert_eq!(
        app.handle(
            &post(
                "/api/boot-create",
                json!({"passphrase":"  exact á secret  ","confirm":"  exact á secret  "})
            ),
            &ids
        )
        .status,
        200
    );
    let dataset = app.handle(&req("GET", "/api/dataset"), &ids);
    assert_eq!(dataset.status, 200);
    assert_eq!(dataset.body["worksites"], json!([]));
    assert_eq!(
        app.handle(
            &post(
                "/api/boot-create",
                json!({"passphrase":"other","confirm":"other"})
            ),
            &ids
        )
        .status,
        409
    );
}
#[test]
fn relaunch_locks_all_data_until_exact_passphrase_and_never_echoes_secret() {
    let files = Files::new();
    let path = files.path();
    let ids = CounterId::new();
    {
        let app = App::locked(&path);
        assert_eq!(app.handle(&post("/api/boot-create", json!({"passphrase":"  private á credential  ","confirm":"  private á credential  "})), &ids).status, 200);
        let state = app.state.borrow();
        if let AppState::Encrypted(open) = &*state {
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
    for route in [
        "/api/dataset",
        "/api/settings",
        "/api/worksite",
        "/api/data-file",
    ] {
        let response = app.handle(&req("GET", route), &ids);
        assert_eq!(response.status, 423);
        assert_eq!(response.body["code"], "database_locked");
        assert!(!response.body.to_string().contains("Private Worksite"));
    }
    assert_eq!(
        app.handle(
            &post(
                "/api/boot-unlock",
                json!({"passphrase":"private á credential"})
            ),
            &ids
        )
        .status,
        401
    );
    let response = app.handle(
        &post(
            "/api/boot-unlock",
            json!({"passphrase":"  private á credential  "}),
        ),
        &ids,
    );
    assert_eq!(response.status, 200);
    assert!(!response.body.to_string().contains("credential"));
    let data = app.handle(&req("GET", "/api/dataset"), &ids);
    assert_eq!(data.status, 200);
    assert!(data.body.to_string().contains("Private Worksite"));
}
#[test]
fn boot_rotation_requires_current_and_confirmed_new_credentials() {
    let files = Files::new();
    let path = files.path();
    let ids = CounterId::new();
    let app = App::locked(&path);
    assert_eq!(
        app.handle(
            &post(
                "/api/boot-create",
                json!({"passphrase":"old","confirm":"old"})
            ),
            &ids
        )
        .status,
        200
    );
    assert_eq!(
        app.handle(
            &post(
                "/api/boot-change-passphrase",
                json!({"current":"wrong","next":"new","confirm":"new"})
            ),
            &ids
        )
        .status,
        401
    );
    assert_eq!(
        app.handle(
            &post(
                "/api/boot-change-passphrase",
                json!({"current":"old","next":"new","confirm":"different"})
            ),
            &ids
        )
        .status,
        400
    );
    assert!(matches!(app.boot_state(), crate::key::BootState::Open));
    let response = app.handle(
        &post(
            "/api/boot-change-passphrase",
            json!({"current":"old","next":"new","confirm":"new"}),
        ),
        &ids,
    );
    assert_eq!(response.status, 200);
    assert!(std::path::Path::new(response.body["safetyCopyPath"].as_str().unwrap()).exists());
    drop(app);
    let app = App::locked(&path);
    assert_eq!(
        app.handle(&post("/api/boot-unlock", json!({"passphrase":"old"})), &ids)
            .status,
        401
    );
    assert_eq!(
        app.handle(&post("/api/boot-unlock", json!({"passphrase":"new"})), &ids)
            .status,
        200
    );
}
#[test]
fn unrecognized_operation_marker_blocks_boot_and_preserves_all_evidence() {
    let files = Files::new();
    let path = files.path();
    let ids = CounterId::new();
    let app = App::locked(&path);
    assert_eq!(
        app.handle(
            &post(
                "/api/boot-create",
                json!({
                    "passphrase":"marker credential", "confirm":"marker credential"
                })
            ),
            &ids
        )
        .status,
        200
    );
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
    assert_ne!(app.handle(&req("GET", "/api/dataset"), &ids).status, 200);
    assert_ne!(
        app.handle(
            &post(
                "/api/boot-unlock",
                json!({
                    "passphrase":"marker credential"
                })
            ),
            &ids
        )
        .status,
        200
    );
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
    assert_eq!(
        app.handle(
            &post(
                "/api/boot-create",
                json!({"passphrase":"window credential","confirm":"window credential"})
            ),
            &ids
        )
        .status,
        200
    );
    assert_eq!(app.unlocked_window_preference().unwrap(), Some(true));
    let response = app.handle(
        &Request {
            method: "PUT".to_owned(),
            path: "/api/settings".to_owned(),
            query: String::new(),
            headers: vec![],
            body: Some(json!({"rememberWindow":false}).to_string()),
        },
        &ids,
    );
    assert_eq!(response.status, 200);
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
    assert_eq!(app.handle(&req("GET", "/api/dataset"), &ids).status, 423);
    let response = app.handle(
        &post(
            "/api/boot-unlock",
            json!({"passphrase":"converted credential","confirm":"converted credential"}),
        ),
        &ids,
    );
    assert_eq!(response.status, 200, "{}", response.body);
    assert_eq!(response.body["encrypted"], true);
    let live = response.body["conversion"]["databasePath"]
        .as_str()
        .unwrap();
    let recovery = response.body["conversion"]["recoveryPath"]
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
    assert!(!response.body.to_string().contains("converted credential"));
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
    let response = app.handle(
        &post(
            "/api/restore",
            json!({"path":source,"sourcePassphrase":"backup"}),
        ),
        &ids,
    );
    assert_eq!(response.status, 500);
    assert!(response.body.get("safetyCopyPath").is_none());
    let recovery = std::path::Path::new(response.body["recoveryPath"].as_str().unwrap());
    assert!(crate::key::verify_copy_keyed(recovery, Some(&install)).is_ok());
    assert_eq!(
        crate::replacement::records(recovery, Some(&install)).unwrap(),
        crate::replacement::records(std::path::Path::new(&path), Some(&install)).unwrap()
    );
    assert_eq!(crate::key::file_hash_hex(&source).unwrap(), before);
    assert!(matches!(app.boot_state(), crate::key::BootState::Open));
    assert!(app
        .handle(&req("GET", "/api/dataset"), &ids)
        .body
        .to_string()
        .contains("Original Worksite"));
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
        assert_eq!(app.handle(&req("GET", "/api/dataset"), &ids).status, 423);
    }
    assert!(!std::path::Path::new(&path).exists());
    let key = crate::key::Secret::from_passphrase("required credential").unwrap();
    let encrypted = App::open_keyed(&path, Some(&key));
    assert_eq!(
        encrypted.handle(&req("GET", "/api/dataset"), &ids).status,
        200
    );
    let before = crate::key::file_hash_hex(std::path::Path::new(&path)).unwrap();
    assert!(Db::open(&path).is_err());
    assert_eq!(
        App::open(&path)
            .handle(&req("GET", "/api/dataset"), &ids)
            .status,
        423
    );
    assert_eq!(
        crate::key::file_hash_hex(std::path::Path::new(&path)).unwrap(),
        before
    );
}
/// The diagnostics log holds events, routes, statuses, codes and ids, and nothing a person
/// typed. Every request below carries a synthetic name, email, phone number, note and path;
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
    let requests = vec![
        post("/api/worksite", json!({ "name": "Zed Worksite" })),
        post("/api/workers", person.clone()),
        req("PUT", "/api/workers/Zed%20Testname"),
        req("DELETE", "/api/workers/zed.testname@example.test"),
        post("/api/zed.testname@example.test", person.clone()),
        post("/api/settings", person.clone()),
        post(
            "/api/sync",
            json!({ "action": "enable", "mode": "direct_arti" }),
        ),
        post(
            "/api/sync",
            json!({ "action": "renameDevice", "name": "Zed Testname" }),
        ),
        post(
            "/api/sync",
            json!({ "action": "invite", "target": "zed.testname@example.test" }),
        ),
        req("GET", "/api/sync/account"),
        req("GET", "/api/sync/status"),
        post(
            "/api/restore",
            json!({ "path": backup_path, "sourcePassphrase": "passphrase for zed" }),
        ),
        post("/api/backup", json!({ "path": backup_path })),
        post(
            "/api/boot-unlock",
            json!({ "passphrase": "passphrase for zed" }),
        ),
        post("/api/auto-backup/run", json!({ "force": true })),
        post("/api/erase", json!({ "confirm": "Zed Testname" })),
    ];
    for request in &requests {
        let reply = app.handle(request, &ids);
        if request.path == "/api/sync" {
            if let Some(ticket) = reply.body["ticket"].as_str() {
                app.handle(
                    &post(
                        "/api/sync",
                        json!({ "action": "inspect", "ticket": ticket }),
                    ),
                    &ids,
                );
            }
        }
    }

    // Something was logged (the log works), and the reader sees it through the route.
    let served = app.handle(&req("GET", "/api/logs"), &ids);
    assert_eq!(served.status, 200);
    assert_eq!(served.body["available"], json!(true));
    let served_lines = served.body["lines"].as_array().unwrap();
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
