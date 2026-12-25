//! The backup action: copy the open database to a path the caller chose.

use serde::Deserialize;

use crate::actions::{Answer, Ctx, Failure};
use crate::error::Error;

const BACKUP_PATH_REQUIRED_MESSAGE: &str = "A backup path is required.";

const BACKUP_DESTINATION_INVALID_CODE: &str = "backup_destination_invalid";
const BACKUP_DESTINATION_INVALID_MESSAGE: &str =
    "The backup cannot be written there. Choose a different folder.";
const BACKUP_SAME_FILE_CODE: &str = "backup_same_file";
const BACKUP_SAME_FILE_MESSAGE: &str = "The backup must use a different destination.";
const BACKUP_FAILED_CODE: &str = "backup_failed";
const BACKUP_FAILED_MESSAGE: &str = "The backup could not be written.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub(crate) struct BackUp {
    pub path: String,
}

/// The failure for a destination that can never work: a folder that is missing or unwritable, a
/// symlink or a file with SQLite sidecars beside it, or the live database itself. Checked
/// before any write, with copy that carries no path and no OS text.
fn refuse_destination(
    conn: &rusqlite::Connection,
    destination: &std::path::Path,
) -> Option<Failure> {
    let invalid = || {
        Some(Failure::new(
            BACKUP_DESTINATION_INVALID_CODE,
            BACKUP_DESTINATION_INVALID_MESSAGE,
        ))
    };
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(std::path::Path::new("."));
    let Ok(parent) = std::fs::canonicalize(parent) else {
        return invalid();
    };
    let Some(name) = destination.file_name() else {
        return invalid();
    };
    let target = parent.join(name);
    if target
        .symlink_metadata()
        .is_ok_and(|metadata| metadata.file_type().is_symlink())
        || crate::key::sidecars_present(&target)
    {
        return invalid();
    }
    let live: String = conn
        .query_row(
            "SELECT file FROM pragma_database_list WHERE name = 'main'",
            [],
            |row| row.get(0),
        )
        .unwrap_or_default();
    if !live.is_empty()
        && target.exists()
        && same_file::is_same_file(std::path::Path::new(&live), &target).unwrap_or(false)
    {
        return Some(Failure::new(
            BACKUP_SAME_FILE_CODE,
            BACKUP_SAME_FILE_MESSAGE,
        ));
    }
    None
}

/// Export backup: handle-to-handle copy streams from the open connection into an open handle,
/// so the source is never moved, renamed or deleted. The destination is opened first, keyed
/// when the generation is encrypted, and the copy runs handle-to-handle.
pub(crate) fn back_up(ctx: &Ctx, input: BackUp) -> Answer<()> {
    if input.path.trim().is_empty() {
        return Err(Failure::new("invalid_input", BACKUP_PATH_REQUIRED_MESSAGE));
    }
    let destination = std::path::Path::new(&input.path);
    if let Some(refusal) = refuse_destination(ctx.db.conn(), destination) {
        return Err(refusal);
    }
    match crate::replacement::export_connection(ctx.db.conn(), destination, ctx.secret, true) {
        Ok(()) => Ok(()),
        // A plain message here is raw OS or SQLite text, paths included: the page gets
        // fixed copy and a code instead.
        Err(Error::Message(_)) => Err(Failure::new(BACKUP_FAILED_CODE, BACKUP_FAILED_MESSAGE)),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;
    use crate::actions::{call, Call};
    use crate::db::Db;
    use crate::id::CounterId;
    use crate::test_support::seeded;
    use crate::worksite_persistence::list_worksites;

    fn send(db: &Db, ids: &CounterId, input: Value) -> Value {
        serde_json::to_value(call(
            db,
            Call {
                action: "backUp".to_owned(),
                input,
                worksite: None,
                locale: None,
            },
            ids,
        ))
        .unwrap()
    }

    /// The source is `:memory:`, so this also pins that `backup()` needs no source path:
    /// it streams whatever the open connection holds into a standalone v12 file.
    #[test]
    fn back_up_copies_the_database_and_never_moves_it() {
        let (db, ids) = seeded();
        let target = std::path::PathBuf::from(crate::test_support::temp_db_path(
            "wobble-backup-test.sqlite",
        ));
        let remove_target = || {
            for suffix in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{suffix}", target.display()));
            }
        };
        remove_target();

        let reply = send(
            &db,
            &ids,
            json!({ "path": target.to_str().unwrap_or_default() }),
        );
        assert_eq!(reply, json!({ "value": null, "edit": null }));

        // The copy opens on its own and holds the seeded Worksite.
        let source_worksites = list_worksites(db.conn()).unwrap();
        let copy = Db::open_legacy_fixture(target.to_str().unwrap_or_default())
            .expect("the copy opens as v12");
        let copied = list_worksites(copy.conn()).unwrap();
        assert_eq!(copied.len(), source_worksites.len());
        assert_eq!(copied[0].id, source_worksites[0].id);
        assert_eq!(copied[0].name, source_worksites[0].name);

        // The original still holds the same Worksite, unmoved.
        let remaining = list_worksites(db.conn()).unwrap();
        assert_eq!(remaining[0].id, source_worksites[0].id);

        remove_target();
    }

    #[test]
    fn back_up_requires_a_non_empty_path() {
        let (db, ids) = seeded();

        for input in [
            json!({}),
            json!({ "path": "" }),
            json!({ "path": "   " }),
            json!({ "path": 42 }),
            json!({ "path": null }),
            json!([]),
            json!({ "path": "/tmp/a.sqlite", "extra": true }),
        ] {
            let reply = send(&db, &ids, input.clone());
            assert_eq!(reply["code"], json!("invalid_input"), "{input}: {reply}");
            assert!(reply.get("value").is_none(), "{input}");
        }
    }

    /// A destination that can never work is refused with fixed copy: no path, no OS text.
    #[test]
    fn back_up_refuses_a_missing_folder_with_a_coded_failure() {
        let (db, ids) = seeded();

        let reply = send(
            &db,
            &ids,
            json!({ "path": "/wobble-no-such-directory/backup.sqlite" }),
        );

        assert_eq!(
            reply,
            json!({
                "message": "The backup cannot be written there. Choose a different folder.",
                "code": "backup_destination_invalid"
            })
        );
    }

    /// A copy that fails while it is written answers fixed copy too.
    #[test]
    fn a_backup_that_cannot_be_written_carries_no_path_or_os_text() {
        let (db, ids) = seeded();
        let name = format!("{}.sqlite", "long".repeat(100));

        let reply = send(
            &db,
            &ids,
            json!({ "path": std::env::temp_dir().join(name) }),
        );

        assert_eq!(
            reply,
            json!({ "message": BACKUP_FAILED_MESSAGE, "code": BACKUP_FAILED_CODE })
        );
    }

    #[test]
    fn back_up_refuses_the_live_database_file() {
        let path = crate::test_support::temp_db_path("wobble-backup-same-file.sqlite");
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{path}{suffix}"));
        }
        let ids = CounterId::new();
        let db = crate::db::open_seeded_legacy_fixture(&path, &ids).unwrap();
        // Leave WAL mode so sidecars do not trip `backup_destination_invalid` first.
        let _: String = db
            .conn()
            .query_row("PRAGMA journal_mode = DELETE;", [], |row| row.get(0))
            .unwrap();

        let reply = send(&db, &ids, json!({ "path": path }));
        assert_eq!(reply["code"], json!(BACKUP_SAME_FILE_CODE));
        assert_eq!(reply["message"], json!(BACKUP_SAME_FILE_MESSAGE));

        drop(db);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{path}{suffix}"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn back_up_refuses_a_symlink_destination() {
        let (db, ids) = seeded();
        let target = std::path::PathBuf::from(crate::test_support::temp_db_path(
            "wobble-backup-link-target.sqlite",
        ));
        let link = std::path::PathBuf::from(crate::test_support::temp_db_path(
            "wobble-backup-link.sqlite",
        ));
        let _ = std::fs::remove_file(&link);
        std::fs::write(&target, b"x").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let reply = send(
            &db,
            &ids,
            json!({ "path": link.to_str().unwrap_or_default() }),
        );

        let _ = std::fs::remove_file(&link);
        let _ = std::fs::remove_file(&target);
        assert_eq!(reply["code"], json!("backup_destination_invalid"));
    }
}
