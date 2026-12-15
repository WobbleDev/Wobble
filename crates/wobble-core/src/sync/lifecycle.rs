//! Schema v29 sync tables and safe lifecycle helpers (export stripping, restore sanitization,
//! erase cleanup, and store validation).

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::{Error, Result};
use crate::sync::{LifecycleState, SyncMode};

/// Schema v29 addition: sync tables encrypted at rest inside SQLCipher.
pub(crate) const SYNC_DDL: &str = r#"
CREATE TABLE IF NOT EXISTS sync_device_identity (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  device_id TEXT NOT NULL,
  device_name TEXT NOT NULL DEFAULT '',
  ed25519_secret_key BLOB NOT NULL,
  x25519_secret_key BLOB NOT NULL,
  created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE TABLE IF NOT EXISTS sync_dropbox_account (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  account_id TEXT NOT NULL,
  refresh_token TEXT NOT NULL,
  email TEXT,
  access_token TEXT,
  access_token_expires_at TEXT,
  updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE TABLE IF NOT EXISTS sync_worksite_state (
  worksite_id TEXT PRIMARY KEY NOT NULL REFERENCES worksites(id) ON DELETE CASCADE,
  sync_mode TEXT NOT NULL DEFAULT 'off' CHECK (sync_mode IN ('off', 'direct_arti', 'always_available_dropbox')),
  lifecycle_state TEXT NOT NULL DEFAULT 'active' CHECK (lifecycle_state IN ('active', 'disconnected_after_restore', 'needs_relink', 'peer_conflict_halted', 'revoked')),
  crdt_doc_blob BLOB NOT NULL DEFAULT X'',
  current_epoch INTEGER NOT NULL DEFAULT 0,
  current_epoch_id BLOB NOT NULL DEFAULT X'',
  epoch_keys_blob BLOB NOT NULL DEFAULT X'',
  member_registry_blob BLOB NOT NULL DEFAULT X'',
  dropbox_shared_folder_id TEXT,
  dropbox_cursor TEXT,
  arti_hs_nickname TEXT,
  arti_onion_secret_key BLOB,
  arti_client_auth_secret_key BLOB,
  peer_ack_frontiers_blob BLOB NOT NULL DEFAULT X'',
  last_compacted_frontier BLOB NOT NULL DEFAULT X'',
  enrollment_id BLOB NOT NULL DEFAULT X'',
  last_synced_at INTEGER
);
CREATE TABLE IF NOT EXISTS sync_key_rotations (
  worksite_id TEXT NOT NULL REFERENCES worksites(id) ON DELETE CASCADE,
  epoch INTEGER NOT NULL,
  epoch_id BLOB NOT NULL,
  prev_epoch_id BLOB NOT NULL,
  previous_folder TEXT,
  envelope_bytes BLOB NOT NULL,
  PRIMARY KEY (worksite_id, epoch, epoch_id)
);
CREATE TABLE IF NOT EXISTS sync_envelopes_seen (
  worksite_id TEXT NOT NULL REFERENCES worksites(id) ON DELETE CASCADE,
  envelope_id BLOB NOT NULL,
  delta_for_gc INTEGER NOT NULL DEFAULT 0,
  auxiliary_for_gc INTEGER NOT NULL DEFAULT 0,
  latest_ack_author TEXT,
  received_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (worksite_id, envelope_id)
);
CREATE TABLE IF NOT EXISTS sync_outbox (
  envelope_id BLOB PRIMARY KEY NOT NULL,
  worksite_id TEXT NOT NULL REFERENCES worksites(id) ON DELETE CASCADE,
  envelope_bytes BLOB NOT NULL,
  pending_transports TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(pending_transports)),
  retry_count INTEGER NOT NULL DEFAULT 0,
  next_retry_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_sync_outbox_worksite_id ON sync_outbox(worksite_id);
CREATE TABLE IF NOT EXISTS sync_join_attempts (
  invite_id BLOB PRIMARY KEY NOT NULL,
  request_bytes BLOB NOT NULL,
  client_key BLOB,
  onion_key BLOB,
  replace_worksite TEXT REFERENCES worksites(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS sync_pending_invites (
  worksite_id TEXT NOT NULL REFERENCES worksites(id) ON DELETE CASCADE,
  invite_id BLOB NOT NULL,
  bootstrap_secret BLOB NOT NULL,
  dropbox_target TEXT,
  invite_folder TEXT,
  request_bytes BLOB,
  submitted INTEGER NOT NULL DEFAULT 0,
  delegation BLOB NOT NULL DEFAULT X'',
  ticket_text TEXT,
  created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (worksite_id, invite_id)
);
CREATE TABLE IF NOT EXISTS sync_pending_approvals (
  worksite_id TEXT NOT NULL REFERENCES worksites(id) ON DELETE CASCADE,
  invite_id BLOB NOT NULL,
  invite_folder TEXT,
  dropbox_target TEXT,
  direct_request_hash BLOB,
  direct_auth_public BLOB,
  approval_bytes BLOB NOT NULL,
  created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (worksite_id, invite_id)
);
CREATE TABLE IF NOT EXISTS sync_pending_envelopes (
  worksite_id TEXT NOT NULL REFERENCES worksites(id) ON DELETE CASCADE,
  envelope_id BLOB NOT NULL,
  epoch INTEGER NOT NULL,
  envelope_bytes BLOB NOT NULL,
  PRIMARY KEY (worksite_id, envelope_id)
);
CREATE TABLE IF NOT EXISTS sync_peer_activity (
  worksite_id TEXT NOT NULL REFERENCES worksites(id) ON DELETE CASCADE,
  device_id TEXT NOT NULL,
  last_seen_at INTEGER NOT NULL,
  PRIMARY KEY (worksite_id, device_id)
);
DROP TRIGGER IF EXISTS worker_drafts_cascade_worker;
CREATE TRIGGER worker_drafts_cascade_worker
AFTER DELETE ON workers
BEGIN
  DELETE FROM worker_drafts WHERE worker_id = OLD.id AND worksite_id = OLD.worksite_id;
END;
"#;

/// Tables holding keys, credentials or transport state. They are emptied in every exported copy
/// (`Export backup`, `.pre-auto-*`, `.pre-erase-*`), on Restore and on `Erase all data`.
pub(crate) const DEVICE_PRIVATE_SYNC_TABLES: [&str; 10] = [
    "sync_device_identity",
    "sync_dropbox_account",
    "sync_outbox",
    "sync_key_rotations",
    "sync_envelopes_seen",
    "sync_pending_approvals",
    "sync_pending_invites",
    "sync_join_attempts",
    "sync_pending_envelopes",
    "sync_peer_activity",
];

/// `sync_worksite_state` columns reset in an exported or restored copy, with the SQL value
/// each is reset to. Only `worksite_id`, `sync_mode` and `lifecycle_state` travel.
pub(crate) const CLEARED_WORKSITE_COLUMNS: [(&str, &str); 14] = [
    ("crdt_doc_blob", "X''"),
    ("current_epoch", "0"),
    ("current_epoch_id", "X''"),
    ("epoch_keys_blob", "X''"),
    ("member_registry_blob", "X''"),
    ("dropbox_shared_folder_id", "NULL"),
    ("dropbox_cursor", "NULL"),
    ("arti_hs_nickname", "NULL"),
    ("arti_onion_secret_key", "NULL"),
    ("arti_client_auth_secret_key", "NULL"),
    ("peer_ack_frontiers_blob", "X''"),
    ("last_compacted_frontier", "X''"),
    ("enrollment_id", "X''"),
    ("last_synced_at", "NULL"),
];

/// A synced Worksite in a copy is disconnected; an unsynced one is simply active.
const COPIED_LIFECYCLE: &str =
    "CASE WHEN sync_mode <> 'off' THEN 'disconnected_after_restore' ELSE 'active' END";

fn table_columns(conn: &Connection, table: &str) -> Result<Vec<String>> {
    let mut statement = conn.prepare(&format!("PRAGMA table_info('{table}')"))?;
    let columns = statement
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(columns)
}

/// Schema v29 -> v30: device names, Dropbox account email, timestamps, open invite tickets,
/// and device-local peer activity. Idempotent for schemas already created at v30.
pub(crate) fn upgrade_v29_to_v30(conn: &Connection) -> Result<()> {
    if has_table(conn, "sync_device_identity")
        && !table_columns(conn, "sync_device_identity")?
            .iter()
            .any(|c| c == "device_name")
    {
        conn.execute_batch(
            "ALTER TABLE sync_device_identity ADD COLUMN device_name TEXT NOT NULL DEFAULT '';",
        )?;
    }
    if has_table(conn, "sync_dropbox_account")
        && !table_columns(conn, "sync_dropbox_account")?
            .iter()
            .any(|c| c == "email")
    {
        conn.execute_batch("ALTER TABLE sync_dropbox_account ADD COLUMN email TEXT;")?;
    }
    if has_table(conn, "sync_worksite_state")
        && !table_columns(conn, "sync_worksite_state")?
            .iter()
            .any(|c| c == "last_synced_at")
    {
        conn.execute_batch("ALTER TABLE sync_worksite_state ADD COLUMN last_synced_at INTEGER;")?;
    }
    if has_table(conn, "sync_pending_invites")
        && !table_columns(conn, "sync_pending_invites")?
            .iter()
            .any(|c| c == "ticket_text")
    {
        conn.execute_batch("ALTER TABLE sync_pending_invites ADD COLUMN ticket_text TEXT;")?;
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS sync_peer_activity ( \
           worksite_id TEXT NOT NULL REFERENCES worksites(id) ON DELETE CASCADE, \
           device_id TEXT NOT NULL, \
           last_seen_at INTEGER NOT NULL, \
           PRIMARY KEY (worksite_id, device_id) \
         );",
    )?;
    crate::sync::capture::migrate_v29_registry_blobs(conn)?;
    Ok(())
}

fn has_table(conn: &Connection, name: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
        params![name],
        |_| Ok(()),
    )
    .is_ok()
}

/// Deletes the private rows and resets the private columns. Returns whether anything changed.
fn clear_device_private_rows(conn: &Connection) -> Result<bool> {
    let mut changed = 0;
    for table in DEVICE_PRIVATE_SYNC_TABLES {
        if has_table(conn, table) {
            changed += conn.execute(&format!("DELETE FROM {table}"), [])?;
        }
    }
    if has_table(conn, "sync_worksite_state") {
        let mut resets = vec![format!("lifecycle_state = {COPIED_LIFECYCLE}")];
        let mut stale = vec![format!("lifecycle_state IS NOT {COPIED_LIFECYCLE}")];
        for (column, value) in CLEARED_WORKSITE_COLUMNS {
            resets.push(format!("{column} = {value}"));
            stale.push(format!("{column} IS NOT {value}"));
        }
        changed += conn.execute(
            &format!(
                "UPDATE sync_worksite_state SET {} WHERE {}",
                resets.join(", "),
                stale.join(" OR ")
            ),
            [],
        )?;
    }
    Ok(changed > 0)
}

/// SQLCipher cannot `VACUUM` an unencrypted file whose pages reserve bytes (Apple's SQLite
/// writes such files): `VACUUM` attaches its scratch database without a key, SQLCipher then
/// borrows the main database's empty key because of the reserved bytes, and rejects it with
/// `SQLITE_MISUSE` ("unable to open database"). Encrypted files are unaffected.
fn sqlcipher_cannot_vacuum(conn: &Connection) -> bool {
    let mut header = [0u8; 21];
    conn.path()
        .filter(|path| !path.is_empty())
        .and_then(|path| std::fs::File::open(path).ok())
        .is_some_and(|mut file| {
            std::io::Read::read_exact(&mut file, &mut header).is_ok()
                && header.starts_with(b"SQLite format 3\0")
                && header[20] != 0
        })
}

/// Strips all device-private sync data from a staged copy, then `VACUUM`s with
/// `secure_delete` on so keys and tokens cannot survive in freed SQLite pages. Only a file
/// that SQLCipher cannot vacuum, and that held nothing to strip, is left unvacuumed. Must run
/// outside a transaction.
pub(crate) fn strip_device_private_sync_data(conn: &Connection) -> Result<()> {
    conn.execute_batch("PRAGMA secure_delete = ON; PRAGMA temp_store = MEMORY;")?;
    if clear_device_private_rows(conn)? || !sqlcipher_cannot_vacuum(conn) {
        conn.execute_batch("VACUUM;")?;
    }
    Ok(())
}

/// Fails unless `conn` holds no device-private sync data.
pub(crate) fn assert_device_private_sync_data_stripped(conn: &Connection) -> Result<()> {
    let remaining = |sql: String| -> Result<()> {
        let rows: i64 = conn.query_row(&sql, [], |row| row.get(0))?;
        if rows == 0 {
            Ok(())
        } else {
            Err(Error::Message(format!(
                "The copy still holds device-private sync data ({sql})."
            )))
        }
    };
    for table in DEVICE_PRIVATE_SYNC_TABLES {
        if has_table(conn, table) {
            remaining(format!("SELECT COUNT(*) FROM {table}"))?;
        }
    }
    if has_table(conn, "sync_worksite_state") {
        for (column, value) in CLEARED_WORKSITE_COLUMNS {
            remaining(format!(
                "SELECT COUNT(*) FROM sync_worksite_state WHERE {column} IS NOT {value}"
            ))?;
        }
        remaining(format!(
            "SELECT COUNT(*) FROM sync_worksite_state \
             WHERE lifecycle_state IS NOT {COPIED_LIFECYCLE}"
        ))?;
    }
    Ok(())
}

/// Runs on the staged file of a Restore, before `dst_hash` is computed: a restored database
/// never brings another moment's keys, registry or CRDT history back to life.
pub(crate) fn sanitize_restored_database(conn: &Connection) -> Result<()> {
    strip_device_private_sync_data(conn)
}

/// Wipes all sync tables during `POST /api/erase`. The caller turns `secure_delete` on before
/// opening the erase transaction.
pub(crate) fn wipe_all_sync_tables(conn: &Connection) -> Result<()> {
    for table in DEVICE_PRIVATE_SYNC_TABLES
        .iter()
        .chain(&["sync_worksite_state"])
    {
        if has_table(conn, table) {
            conn.execute(&format!("DELETE FROM {table}"), [])?;
        }
    }
    Ok(())
}

/// Validates sync tables inside `store_validation::validate`.
pub(crate) fn validate_sync_tables(conn: &Connection) -> Result<()> {
    for table in [
        "sync_device_identity",
        "sync_dropbox_account",
        "sync_worksite_state",
        "sync_key_rotations",
        "sync_envelopes_seen",
        "sync_outbox",
        "sync_pending_approvals",
        "sync_pending_invites",
        "sync_join_attempts",
        "sync_pending_envelopes",
        "sync_peer_activity",
    ] {
        if !has_table(conn, table) {
            return Err(Error::Message(format!(
                "The staged database is missing sync table \"{table}\"."
            )));
        }
    }

    let mut stmt =
        conn.prepare("SELECT worksite_id, sync_mode, lifecycle_state FROM sync_worksite_state")?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    for row in rows {
        let (worksite_id, sync_mode, lifecycle_state) = row?;
        if SyncMode::parse(&sync_mode).is_none() {
            return Err(Error::Message(format!(
                "Invalid sync_mode \"{sync_mode}\" for worksite {worksite_id}."
            )));
        }
        if LifecycleState::parse(&lifecycle_state).is_none() {
            return Err(Error::Message(format!(
                "Invalid lifecycle_state \"{lifecycle_state}\" for worksite {worksite_id}."
            )));
        }
    }

    let mut outbox = conn.prepare("SELECT pending_transports FROM sync_outbox")?;
    for row in outbox.query_map([], |row| row.get::<_, String>(0))? {
        let raw = row?;
        let parsed: serde_json::Value = serde_json::from_str(&raw).map_err(|_| {
            Error::Message("Invalid sync_outbox pending_transports JSON.".to_owned())
        })?;
        if !parsed.is_array() {
            return Err(Error::Message(
                "Invalid sync_outbox pending_transports JSON.".to_owned(),
            ));
        }
    }
    Ok(())
}

/// Reads the `(sync_mode, lifecycle_state)` of a Worksite, defaulting to `(Off, Active)` when
/// no `sync_worksite_state` row exists yet.
pub fn worksite_sync_status(
    conn: &Connection,
    worksite_id: &str,
) -> Result<(SyncMode, LifecycleState)> {
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT sync_mode, lifecycle_state FROM sync_worksite_state WHERE worksite_id = ?1",
            params![worksite_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    match row {
        None => Ok((SyncMode::Off, LifecycleState::Active)),
        Some((mode, state)) => Ok((
            SyncMode::parse(&mode).ok_or_else(|| {
                Error::Message(format!(
                    "Invalid sync_mode \"{mode}\" for worksite {worksite_id}."
                ))
            })?,
            LifecycleState::parse(&state).ok_or_else(|| {
                Error::Message(format!(
                    "Invalid lifecycle_state \"{state}\" for worksite {worksite_id}."
                ))
            })?,
        )),
    }
}

/// Generates an opaque random slug suitable for `arti_hs_nickname` (`wobble-<24 hex chars>`),
/// never derived from Worksite title or `worksite_id`.
pub fn generate_opaque_hs_nickname() -> Result<String> {
    let mut bytes = [0u8; 12];
    getrandom::fill(&mut bytes)
        .map_err(|e| Error::Message(format!("OS randomness unavailable: {e}")))?;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("wobble-{hex}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    const CANARY: &[u8] = b"FREELIST_EPOCH_KEY_CANARY_7f3a9c";

    /// Writes several pages of canary into a plaintext file (SQLCipher encrypts the same page
    /// layout), strips it, and reports whether the bytes are still anywhere in the raw file.
    fn canary_survives(strip: fn(&Connection) -> Result<()>) -> bool {
        let dir = std::env::temp_dir().join(format!("wobble-freelist-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("copy.sqlite");
        let found = |bytes: Vec<u8>| bytes.windows(CANARY.len()).any(|w| w == CANARY);
        {
            let db = Db::open_legacy_fixture(path.to_str().unwrap()).unwrap();
            let conn = db.conn();
            conn.execute_batch(
                "PRAGMA journal_mode = DELETE; PRAGMA secure_delete = OFF; \
                 INSERT INTO worksites (id, name, committee_goal) VALUES ('ws', 'W', 1); \
                 INSERT INTO sync_worksite_state (worksite_id, sync_mode) \
                 VALUES ('ws', 'direct_arti');",
            )
            .unwrap();
            conn.execute(
                "UPDATE sync_worksite_state SET epoch_keys_blob = ?1",
                params![CANARY.repeat(2000)],
            )
            .unwrap();
            conn.execute("INSERT INTO sync_pending_approvals(worksite_id,invite_id,approval_bytes) VALUES ('ws',X'01',?1)", params![CANARY.repeat(1000)]).unwrap();
            assert!(found(std::fs::read(&path).unwrap()), "canary never written");
            strip(conn).unwrap();
        }
        let survives = found(std::fs::read(&path).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
        survives
    }

    #[test]
    fn h8_stripping_leaves_no_secret_in_freed_pages() {
        // Control: the same deletes without `secure_delete` and `VACUUM` leave the bytes on disk.
        assert!(canary_survives(|conn| {
            clear_device_private_rows(conn).map(|_| ())
        }));
        assert!(!canary_survives(strip_device_private_sync_data));
    }
}
