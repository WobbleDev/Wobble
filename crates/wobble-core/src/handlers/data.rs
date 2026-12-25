//! The data-control routes: where the database file is, and erasing every Worksite while
//! keeping the settings and the schema. Restore runs through the database lifecycle owner in
//! `handle.rs`.

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
struct EraseReceipt {
    safety_copy_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    unstripped_safety_copies: Option<Vec<String>>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct DataFileInfo {
    pub path: String,
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub size_bytes: Option<u64>,
    pub modified_at: Option<String>,
}
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde_json::Value;

use crate::db::Db;
use crate::edits;
use crate::error::Result;
use crate::handle::{Request, Response};
use crate::router::{coded_message_response, json_response, read_payload};

// The stable codes the data controls answer with (ADR-0024). Settings maps each one to its
// own copy and keeps the core's message behind a Show details disclosure.
const DATA_FILE_NO_PATH_CODE: &str = "data_file_no_path";
const ERASE_CONFIRMATION_REQUIRED_CODE: &str = "erase_confirmation_required";
const ERASE_FAILED_CODE: &str = "erase_failed";

const DATA_FILE_PATH_MISSING_MESSAGE: &str = "The database has no file path.";
const ERASE_CONFIRMATION_MESSAGE: &str = "Type erase to confirm.";

/// `GET /api/data-file` — the path this installation's database was opened with, with the
/// main file's size and the latest write time across the main file and its WAL. It names no
/// Worksite, so it answers the same whichever Worksite a request carries (or none).
pub(crate) fn get_data_file(db: &Db) -> Result<Response> {
    match db.path() {
        Some(path) => {
            let (size_bytes, modified_at) = database_file_metadata(db.conn(), path);
            Ok(json_response(
                200,
                serde_json::to_value(DataFileInfo {
                    path: path.to_string_lossy().into_owned(),
                    size_bytes,
                    modified_at,
                })?,
            ))
        }
        None => Ok(coded_message_response(
            400,
            DATA_FILE_NO_PATH_CODE,
            DATA_FILE_PATH_MISSING_MESSAGE,
        )),
    }
}

/// The live database file's size and latest write time across the main SQLite file and its
/// WAL, so recent writes are represented while SQLite uses WAL. A field is `None` when the
/// path or its metadata cannot be read; no plausible-looking default is invented.
fn database_file_metadata(conn: &Connection, path: &Path) -> (Option<u64>, Option<String>) {
    let main = std::fs::metadata(path).ok();
    let size_bytes = main.as_ref().map(std::fs::Metadata::len);

    let wal_path = PathBuf::from(format!("{}-wal", path.to_string_lossy()));
    let wal = std::fs::metadata(&wal_path).ok();

    let latest_write = [main.as_ref(), wal.as_ref()]
        .into_iter()
        .flatten()
        .filter_map(|metadata| metadata.modified().ok())
        .max();

    (
        size_bytes,
        latest_write.and_then(|time| iso_utc(conn, time)),
    )
}

/// The timestamp shape `toISOString()` writes. SQLite formats the instant, so this module
/// needs no date library; a failed conversion leaves the value unavailable.
fn iso_utc(conn: &Connection, time: std::time::SystemTime) -> Option<String> {
    let seconds = time
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs_f64();
    conn.query_row(
        "SELECT strftime('%Y-%m-%dT%H:%M:%fZ', ?1, 'unixepoch')",
        [seconds],
        |row| row.get::<_, String>(0),
    )
    .ok()
}

/// `POST /api/erase` — wipe every Worksite (foreign keys cascade every Worksite-scoped
/// row) after copying the database beside itself. Settings and schema stay; the caller
/// must spell out the confirmation.
pub(crate) fn post_erase_keyed(
    db: &Db,
    request: &Request,
    secret: Option<&crate::key::Secret>,
) -> Result<Response> {
    let payload = match read_payload(request) {
        Ok(payload) => payload,
        Err(response) => return Ok(response),
    };
    if payload.get("confirm").and_then(Value::as_str) != Some("erase") {
        return Ok(coded_message_response(
            400,
            ERASE_CONFIRMATION_REQUIRED_CODE,
            ERASE_CONFIRMATION_MESSAGE,
        ));
    }
    let Some(target) = db.path() else {
        return Ok(coded_message_response(
            400,
            DATA_FILE_NO_PATH_CODE,
            DATA_FILE_PATH_MISSING_MESSAGE,
        ));
    };

    let safety_copy = match write_safety_copy(db, target, "pre-erase", ERASE_FAILED_CODE, secret) {
        Ok(path) => path,
        Err(response) => return Ok(response),
    };
    let erase_result = (|| -> Result<()> {
        let _exempt = edits::exempt(db.conn(), edits::Exempt::Erase);
        // Before the transaction, so the cascade from `worksites` overwrites what it frees.
        db.conn().execute_batch("PRAGMA secure_delete = ON;")?;
        let tx = db.conn().unchecked_transaction()?;
        tx.execute("DELETE FROM worksites", [])?;
        crate::sync::lifecycle::wipe_all_sync_tables(&tx)?;
        tx.commit()?;
        Ok(())
    })();
    if let Err(error) = erase_result {
        return Ok(coded_message_response(
            500,
            ERASE_FAILED_CODE,
            &format!(
                "The data could not be erased: {error}. The data that was there is saved at {}.",
                safety_copy.display()
            ),
        ));
    }

    let unstripped = crate::safety_copies::strip_sync_data(target, secret, &safety_copy);

    if let Err(error) = compact_after_erase(db.conn()) {
        return Ok(coded_message_response(
            500,
            ERASE_FAILED_CODE,
            &format!(
                "The data was erased, but the database file could not be compacted: {error}. \
                 The data that was there is saved at {}.",
                safety_copy.display()
            ),
        ));
    }

    Ok(json_response(
        200,
        serde_json::to_value(EraseReceipt {
            safety_copy_path: safety_copy.to_string_lossy().into_owned(),
            unstripped_safety_copies: (!unstripped.is_empty()).then(|| {
                unstripped
                    .iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect()
            }),
        })?,
    ))
}

/// Rebuilds the database without freed pages, then empties the write-ahead log that still
/// holds earlier page images. `VACUUM` writes through the log, so the checkpoint comes last.
fn compact_after_erase(conn: &Connection) -> Result<()> {
    conn.execute_batch("VACUUM;")?;
    let busy: i64 = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE);", [], |row| row.get(0))?;
    if busy != 0 {
        return Err(crate::Error::Message(
            "another connection is holding the write-ahead log".to_owned(),
        ));
    }
    Ok(())
}

/// Writes the safety copy beside the database and returns its path, or the coded 500 when
/// the copy cannot be named or written.
fn write_safety_copy(
    db: &Db,
    target: &Path,
    label: &str,
    failure_code: &str,
    secret: Option<&crate::key::Secret>,
) -> std::result::Result<PathBuf, Response> {
    let stamp = timestamp(db.conn()).map_err(|error| {
        coded_message_response(
            500,
            failure_code,
            &format!("The safety copy could not be named: {error}."),
        )
    })?;
    let path = safety_copy_path(target, label, &stamp);
    copy_open_to_path(db.conn(), &path, secret).map_err(|error| {
        coded_message_response(
            500,
            failure_code,
            &format!("The safety copy could not be written: {error}."),
        )
    })?;
    crate::safety_copies::prune(target);
    Ok(path)
}

/// Copies the open database into a safety-copy file through the replacement exporter.
fn copy_open_to_path(
    src: &Connection,
    dst_path: &Path,
    secret: Option<&crate::key::Secret>,
) -> std::result::Result<(), rusqlite::Error> {
    crate::replacement::export_connection(src, dst_path, secret, false)
        .map_err(|e| rusqlite::Error::InvalidPath(e.to_string().into()))
}

/// `<database>.pre-<label>-<yyyymmddThhmmss>.sqlite`, beside the database.
pub(crate) fn safety_copy_path(target: &Path, label: &str, stamp: &str) -> PathBuf {
    let mut path = target.as_os_str().to_owned();
    path.push(format!(".{label}-{stamp}.sqlite"));
    PathBuf::from(path)
}

/// The timestamp in the safety copy's name, in UTC, taken from SQLite so the core needs no
/// date library.
pub(crate) fn timestamp(conn: &Connection) -> Result<String> {
    Ok(
        conn.query_row("SELECT strftime('%Y%m%dT%H%M%S', 'now')", [], |row| {
            row.get(0)
        })?,
    )
}

#[cfg(test)]
#[path = "data_tests.rs"]
mod tests;
