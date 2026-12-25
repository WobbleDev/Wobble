//! ADR-0040: verified pre-upgrade backups.
//!
//!
//! The source is `contract/fixtures/workplace-v28.sql`, a database a v28 build wrote.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::common::http::{load_dataset, run};
use crate::common::{remove_database, temp_db_path, upgrade_backups_beside};
use rusqlite::types::Value as Cell;
use rusqlite::Connection;
use serde_json::{json, Value};
use wobble_core::actions::{Call, Reply};
use wobble_core::db::Db;
use wobble_core::handle::App;
use wobble_core::id::RandomId;
use wobble_core::key;
use wobble_core::schema::CURRENT_SCHEMA_VERSION;

const WORKSITE: &str = "worksite-fixture";

fn installation_key() -> wobble_core::key::Secret {
    wobble_core::key::Secret::from_passphrase("upgrade backup installation fixture").unwrap()
}

fn current_db(path: &str) -> wobble_core::Result<Db> {
    Db::open_keyed(path, Some(&installation_key()))
}

fn raw_version(conn: &Connection) -> Option<i64> {
    conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
        row.get(0)
    })
    .ok()
    .flatten()
}

#[test]
fn a_backup_name_that_is_taken_is_never_overwritten() {
    let database = PathBuf::from(temp_db_path("upgrade-backup-collision.sqlite"));
    let stamp = "20260102T030405";
    let first = wobble_core::upgrade_backup::reserve_backup_file(&database, 20, stamp)
        .expect("the bare name is free");
    std::fs::write(&first, b"an existing file").expect("fills the first name");

    let second = wobble_core::upgrade_backup::reserve_backup_file(&database, 20, stamp)
        .expect("a fresh name is chosen");

    assert_ne!(first, second);
    assert_eq!(
        first.file_name().unwrap().to_string_lossy(),
        "upgrade-backup-collision.sqlite.pre-upgrade-v20-20260102T030405.sqlite"
    );
    assert_eq!(
        second.file_name().unwrap().to_string_lossy(),
        "upgrade-backup-collision.sqlite.pre-upgrade-v20-20260102T030405-2.sqlite"
    );
    assert_eq!(
        std::fs::read(&first).expect("the taken name still exists"),
        b"an existing file",
        "the file already at the first name was not overwritten"
    );
    assert_eq!(
        std::fs::read(&second).expect("the reserved name exists"),
        b"",
        "the fresh name is reserved empty for the caller"
    );

    remove_database(&database.to_string_lossy());
    remove_database(&first.to_string_lossy());
    remove_database(&second.to_string_lossy());
}

#[test]
fn current_fresh_and_in_memory_databases_get_no_upgrade_backup() {
    let current = temp_db_path("upgrade-backup-current.sqlite");
    remove_database(&current);
    {
        wobble_core::db::open_seeded_keyed(
            &current,
            Some(&installation_key()),
            &wobble_core::id::CounterId::new(),
        )
        .expect("a current database");
    }
    assert_eq!(upgrade_backups_beside(&current), Vec::<PathBuf>::new());
    {
        let db = current_db(&current).expect("the current database opens");
        assert_eq!(raw_version(db.conn()), Some(CURRENT_SCHEMA_VERSION));
    }
    assert_eq!(
        upgrade_backups_beside(&current),
        Vec::<PathBuf>::new(),
        "reopening a current database writes no backup"
    );

    let fresh = temp_db_path("upgrade-backup-fresh.sqlite");
    remove_database(&fresh);
    {
        let db = current_db(&fresh).expect("a fresh database bootstraps");
        assert_eq!(raw_version(db.conn()), Some(CURRENT_SCHEMA_VERSION));
    }
    assert_eq!(
        upgrade_backups_beside(&fresh),
        Vec::<PathBuf>::new(),
        "bootstrapping a fresh database writes no backup"
    );

    let memory = Db::open(":memory:").expect("an in-memory database opens");
    assert!(memory.path().is_none());
    assert_eq!(raw_version(memory.conn()), Some(CURRENT_SCHEMA_VERSION));

    remove_database(&current);
    remove_database(&fresh);
}

/// Every row of every table a v28 build knew, as text. The migration log is left out because an
/// upgrade adds to it.
fn v28_rows(conn: &Connection) -> Vec<String> {
    let mut rows = Vec::new();
    for table in [
        "agitations",
        "app_settings",
        "languages",
        "saved_views",
        "worker_agitations",
        "worker_attribute_values",
        "worker_attributes",
        "worker_drafts",
        "worker_languages",
        "worker_relationships",
        "workers",
        "worksites",
    ] {
        let mut statement = conn
            .prepare(&format!("SELECT * FROM {table} ORDER BY 1, 2"))
            .expect("a v28 table");
        let columns: Vec<String> = statement.column_names().map(str::to_owned).collect();
        let found = statement
            .query_map([], |row| {
                (0..columns.len())
                    .map(|index| {
                        Ok(format!(
                            "{}={:?}",
                            columns[index],
                            row.get::<_, Cell>(index)?
                        ))
                    })
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .expect("reads the table")
            .map(|row| format!("{table}: {}", row.expect("a row").join(", ")));
        rows.extend(found);
    }
    rows
}

/// A folder of its own, so permissions and file scans cannot disturb another test.
struct Folder(PathBuf);
impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "wobble-core-test-{}-v28-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a private test folder");
        Self(dir)
    }
    fn file(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
    fn names(&self) -> Vec<String> {
        std::fs::read_dir(&self.0)
            .expect("reads the folder")
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Writes the v28 fixture as a database encrypted with the installation key.
fn write_v28(path: &str) -> Vec<String> {
    let plain = format!("{path}.plain");
    // LEGACY-PLAINTEXT-FIXTURE: a synthetic source, encrypted below and removed.
    let conn = Connection::open(&plain).expect("a scratch database");
    conn.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();
    conn.execute_batch(include_str!(
        "../../../../contract/fixtures/workplace-v28.sql"
    ))
    .expect("loads the v28 fixture");
    assert_eq!(raw_version(&conn), Some(28));
    let rows = v28_rows(&conn);
    assert_eq!(rows.len(), 21, "every fixture row: {rows:#?}");
    drop(conn);
    key::copy_db_keyed(
        Path::new(&plain),
        None,
        Path::new(path),
        Some(&installation_key()),
    )
    .expect("encrypts the fixture");
    remove_database(&plain);
    rows
}

#[test]
fn a_v28_database_upgrades_without_losing_a_row_and_keeps_a_verified_backup() {
    let folder = Folder::new("upgrade");
    let path = folder.file("workers.sqlite");
    let before = write_v28(&path);

    let db = current_db(&path).expect("the v28 database upgrades");
    assert_eq!(raw_version(db.conn()), Some(CURRENT_SCHEMA_VERSION));
    assert_eq!(v28_rows(db.conn()), before, "every v28 row is unchanged");
    drop(db);

    // The one backup is the incoming database, and only the installation key opens it.
    let backups = upgrade_backups_beside(&path);
    assert_eq!(backups.len(), 1, "{backups:?}");
    let backup = key::open_keyed_readonly(&backups[0], Some(&installation_key()))
        .expect("the backup opens under the same key");
    assert_eq!(raw_version(&backup), Some(28));
    assert_eq!(v28_rows(&backup), before);
    drop(backup);
    let other = key::Secret::from_passphrase("a different installation fixture").unwrap();
    assert!(key::verify_copy_keyed(&backups[0], Some(&other)).is_err());

    // The app reads it all back, with sync off, and reopening writes no second backup.
    let app = App::open_keyed(&path, Some(&installation_key()));
    let dataset = load_dataset(&app, Some(WORKSITE), &RandomId);
    assert_eq!(dataset["workers"].as_array().unwrap().len(), 2);
    assert_eq!(dataset["worksite"]["name"], json!("Upgrade Fixture"));
    let views = run(&app, "listViews", Value::Null, Some(WORKSITE), &RandomId);
    assert_eq!(views[0]["name"], json!("By name"));
    let id = json!({ "id": "worker-rosalind" });
    let draft = run(&app, "readDraft", id, Some(WORKSITE), &RandomId);
    assert_eq!(draft["pendingNote"]["text"], json!("half a note"));
    let sync = run(&app, "syncStatus", Value::Null, Some(WORKSITE), &RandomId);
    assert_eq!(sync["mode"], json!("off"));
    drop(app);
    assert_eq!(upgrade_backups_beside(&path), backups);
}

/// Puts the database back as a build before text Attributes left it, at `version`.
fn as_before_text_attributes(conn: &Connection, version: i64) {
    let sql: String = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE name = 'worker_attributes'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let old = sql.replace(
        "kind TEXT NOT NULL,",
        "kind TEXT NOT NULL CHECK (kind IN ('category', 'tag')),",
    );
    assert_ne!(old, sql);
    conn.execute_batch(&format!(
        "PRAGMA foreign_keys = OFF;
         CREATE TEMP TABLE kept AS SELECT * FROM worker_attributes;
         DROP TABLE worker_attributes;
         {old};
         INSERT INTO worker_attributes SELECT * FROM kept;
         DROP TABLE temp.kept;
         DELETE FROM schema_migrations;
         INSERT INTO schema_migrations (version, name) VALUES ({version}, 'fixture');
         PRAGMA foreign_keys = ON;"
    ))
    .expect("goes back to the old layout");
}

#[test]
fn a_v29_v30_or_v31_database_keeps_every_row_and_a_backup() {
    for version in [29, 30, 31] {
        let folder = Folder::new(&format!("from-{version}"));
        let path = folder.file("workers.sqlite");
        write_v28(&path);
        let db = current_db(&path).expect("upgrades the fixture");
        as_before_text_attributes(db.conn(), version);
        let before = v28_rows(db.conn());
        drop(db);
        for backup in upgrade_backups_beside(&path) {
            std::fs::remove_file(backup).unwrap();
        }

        let db = current_db(&path).expect("the old database upgrades");
        assert_eq!(raw_version(db.conn()), Some(CURRENT_SCHEMA_VERSION));
        assert_eq!(v28_rows(db.conn()), before, "from v{version}");
        drop(db);
        let backups = upgrade_backups_beside(&path);
        assert_eq!(backups.len(), 1, "{backups:?}");
        let backup = key::open_keyed_readonly(&backups[0], Some(&installation_key())).unwrap();
        assert_eq!(raw_version(&backup), Some(version));
        assert_eq!(v28_rows(&backup), before);
    }
}

/// The answers are taken out and put back, so a failure in between must leave them all there.
#[test]
fn an_upgrade_that_fails_halfway_changes_nothing_and_runs_again() {
    let folder = Folder::new("halfway");
    let path = folder.file("workers.sqlite");
    write_v28(&path);
    let db = current_db(&path).expect("upgrades the fixture");
    as_before_text_attributes(db.conn(), 31);
    let before = v28_rows(db.conn());
    db.conn()
        .execute_batch(
            "CREATE TRIGGER fail_put_back BEFORE INSERT ON worker_attribute_values
             BEGIN SELECT RAISE(ABORT, 'no room'); END;",
        )
        .unwrap();
    drop(db);

    assert!(current_db(&path).is_err());
    let conn = key::open_keyed(Path::new(&path), Some(&installation_key())).unwrap();
    assert_eq!(raw_version(&conn), Some(31));
    assert_eq!(v28_rows(&conn), before);
    conn.execute_batch("DROP TRIGGER fail_put_back;").unwrap();
    drop(conn);

    let db = current_db(&path).expect("the next start upgrades it");
    assert_eq!(raw_version(db.conn()), Some(CURRENT_SCHEMA_VERSION));
    assert_eq!(v28_rows(db.conn()), before);
}

#[test]
fn an_upgraded_database_has_the_same_schema_as_a_fresh_one() {
    let folder = Folder::new("schema");
    let (upgraded, fresh) = (folder.file("upgraded.sqlite"), folder.file("fresh.sqlite"));
    write_v28(&upgraded);
    let schema = |path: &str| -> Vec<(String, String)> {
        let db = current_db(path).expect("the database opens");
        let mut statement = db
            .conn()
            .prepare("SELECT name, sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name")
            .unwrap();
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
        rows.unwrap().collect::<rusqlite::Result<_>>().unwrap()
    };
    assert_eq!(schema(&upgraded), schema(&fresh));
}

#[cfg(unix)]
#[test]
fn a_backup_that_cannot_be_written_stops_the_upgrade_and_leaves_the_database_alone() {
    use std::os::unix::fs::PermissionsExt;
    let folder = Folder::new("unwritable");
    let path = folder.file("workers.sqlite");
    let before = write_v28(&path);
    let set_mode = |mode| {
        std::fs::set_permissions(&folder.0, std::fs::Permissions::from_mode(mode)).unwrap();
    };

    set_mode(0o555);
    if std::fs::write(folder.0.join("probe"), b"").is_ok() {
        // Root ignores folder permissions, so there is no failure to provoke.
        return;
    }
    let error = current_db(&path).err().map(|error| error.to_string());
    set_mode(0o755);

    let message = error.expect("a failed backup must stop the open");
    assert!(message.contains("pre-upgrade backup"), "{message}");
    assert!(message.contains("left unchanged"), "{message}");
    assert_eq!(upgrade_backups_beside(&path), Vec::<PathBuf>::new());
    let live = key::open_keyed_readonly(Path::new(&path), Some(&installation_key())).unwrap();
    assert_eq!(raw_version(&live), Some(28));
    assert_eq!(v28_rows(&live), before);
}

fn call(app: &App, action: &str, input: Value) -> Reply {
    let call = Call {
        action: action.to_owned(),
        input,
        worksite: None,
        locale: None,
    };
    app.call(call, &RandomId)
}

fn restore(app: &App, source: &str) -> Reply {
    call(
        app,
        "restore",
        json!({ "path": source, "sourcePassphrase": "upgrade backup installation fixture" }),
    )
}

#[test]
fn restoring_a_v28_or_v31_backup_upgrades_it() {
    for version in [28, 31] {
        let folder = Folder::new(&format!("restore-{version}"));
        let (live, source) = (folder.file("workers.sqlite"), folder.file("backup.sqlite"));
        let before = write_v28(&source);
        if version == 31 {
            let db = current_db(&source).expect("upgrades the fixture");
            as_before_text_attributes(db.conn(), version);
            drop(db);
            for backup in upgrade_backups_beside(&source) {
                std::fs::remove_file(backup).unwrap();
            }
        }
        wobble_core::db::open_seeded_keyed(&live, Some(&installation_key()), &RandomId)
            .expect("a current live database");
        let selected = std::fs::read(&source).unwrap();

        let app = App::open_keyed(&live, Some(&installation_key()));
        let reply = restore(&app, &source);
        assert!(matches!(reply, Reply::Done { .. }), "{reply:?}");
        assert_eq!(
            std::fs::read(&source).unwrap(),
            selected,
            "the backup is only read"
        );
        drop(app);
        let db = current_db(&live).expect("the restored database opens");
        assert_eq!(raw_version(db.conn()), Some(CURRENT_SCHEMA_VERSION));
        assert_eq!(v28_rows(db.conn()), before);
        drop(db);
        assert!(folder.names().iter().all(|n| !n.contains(".pre-upgrade-")));
    }
}

/// Every file in the folder with its bytes, so a refusal can be shown to have left no trace.
fn contents(folder: &Folder) -> BTreeMap<String, Vec<u8>> {
    folder
        .names()
        .into_iter()
        .map(|name| {
            let bytes = std::fs::read(folder.file(&name)).expect("reads a file");
            (name, bytes)
        })
        .collect()
}

/// Rewrites the recorded version of the v28 fixture. The refusal reads nothing else.
fn set_version(path: &str, secret: Option<&key::Secret>, version: i64) {
    let conn = key::open_keyed(Path::new(path), secret).unwrap();
    conn.execute_batch("DELETE FROM schema_migrations WHERE version > 11;")
        .unwrap();
    conn.execute(
        "INSERT INTO schema_migrations (version, name) VALUES (?1, 'fixture')",
        [version],
    )
    .unwrap();
}

/// A database this app cannot open must stay exactly as the older or newer app left it, with
/// nothing beside it, or that app could no longer open it either.
#[test]
fn an_unsupported_database_is_named_as_such_and_left_byte_for_byte() {
    let phrase = "upgrade backup installation fixture";
    for (version, code) in [
        (12, "database_version_too_old"),
        (27, "database_version_too_old"),
        (CURRENT_SCHEMA_VERSION + 1, "database_version_too_new"),
    ] {
        for plaintext in [false, true] {
            let case = format!("v{version}, plaintext {plaintext}");
            let folder = Folder::new(&format!("refused-{version}-{plaintext}"));
            let path = folder.file("workers.sqlite");
            write_v28(&path);
            set_version(&path, Some(&installation_key()), version);
            if plaintext {
                // LEGACY-PLAINTEXT-FIXTURE: a synthetic database from before encryption.
                let keyed = folder.file("keyed.sqlite");
                std::fs::rename(&path, &keyed).unwrap();
                key::copy_db_keyed(
                    Path::new(&keyed),
                    Some(&installation_key()),
                    Path::new(&path),
                    None,
                )
                .unwrap();
                remove_database(&keyed);
            }
            let before = contents(&folder);

            let app = App::locked(&path);
            let body = if plaintext {
                json!({ "passphrase": phrase, "confirm": phrase })
            } else {
                json!({ "passphrase": phrase })
            };
            // A second try gets the same answer: the first one left nothing half done.
            for _ in 0..2 {
                let reply = call(&app, "unlock", body.clone());
                let Reply::Failed(failure) = reply else {
                    panic!("{case}: expected failure, got {reply:?}");
                };
                assert_eq!(failure.code, code, "{case}: {}", failure.message);
                assert_eq!(failure.details, None, "{case}");
                let status = call(&app, "bootStatus", Value::Null);
                let Reply::Done { value: status, .. } = status else {
                    panic!("{case}: bootStatus failed: {status:?}");
                };
                assert_eq!(status["state"], json!("locked"), "{case}");
                assert_eq!(status["markerPending"], json!(false), "{case}");
            }
            drop(app);
            let after = contents(&folder);
            assert_eq!(
                after.keys().collect::<Vec<_>>(),
                before.keys().collect::<Vec<_>>(),
                "{case}"
            );
            assert!(after == before, "{case}: the database bytes changed");
        }
    }
}

#[test]
fn an_unsupported_backup_is_named_as_such_and_changes_nothing() {
    for (version, code) in [
        (12, "restore_version_too_old"),
        (27, "restore_version_too_old"),
        (CURRENT_SCHEMA_VERSION + 1, "restore_unsupported_schema"),
    ] {
        let folder = Folder::new(&format!("refused-backup-{version}"));
        let (live, source) = (folder.file("workers.sqlite"), folder.file("backup.sqlite"));
        write_v28(&source);
        set_version(&source, Some(&installation_key()), version);
        drop(
            wobble_core::db::open_seeded_keyed(&live, Some(&installation_key()), &RandomId)
                .expect("a current live database"),
        );
        let before = contents(&folder);

        let app = App::open_keyed(&live, Some(&installation_key()));
        let reply = restore(&app, &source);
        assert!(
            matches!(&reply, Reply::Failed(failure) if failure.code == code),
            "v{version}: {reply:?}"
        );
        load_dataset(&app, Some(WORKSITE), &RandomId);
        drop(app);
        assert!(contents(&folder) == before, "v{version}: a file changed");
    }
}
