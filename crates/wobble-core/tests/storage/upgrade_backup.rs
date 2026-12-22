//! ADR-0040: verified pre-upgrade backups.
//!
//! Pre-release v12–v30 migrations were squashed into the v31 bootstrap, so the 6 tests that
//! drove real v20→v31 upgrades (WAL backup, unwritable-dir abort, failed restore staging,
//! reopen no-second-backup, successful restore no-staging-backup, and keyed upgrade backup)
//! need a synthetic upgrade test seam in `upgrade_backup.rs` / `schema.rs` to run against a
//! fake pre-v31 source version.

use std::path::PathBuf;

use crate::common::{remove_database, temp_db_path, upgrade_backups_beside};
use rusqlite::Connection;
use wobble_core::db::Db;
use wobble_core::schema::CURRENT_SCHEMA_VERSION;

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
