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
  ed25519_secret_key BLOB NOT NULL,
  x25519_secret_key BLOB NOT NULL,
  created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE TABLE IF NOT EXISTS sync_dropbox_account (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  account_id TEXT NOT NULL,
  refresh_token TEXT NOT NULL,
  access_token TEXT,
  access_token_expires_at TEXT,
  updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE TABLE IF NOT EXISTS sync_worksite_state (
  worksite_id TEXT PRIMARY KEY NOT NULL REFERENCES worksites(id) ON DELETE CASCADE,
  sync_mode TEXT NOT NULL DEFAULT 'off' CHECK (sync_mode IN ('off', 'direct_arti', 'always_available_dropbox')),
  lifecycle_state TEXT NOT NULL DEFAULT 'active' CHECK (lifecycle_state IN ('active', 'disconnected_after_restore', 'needs_relink', 'peer_conflict_halted')),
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
  last_compacted_frontier BLOB NOT NULL DEFAULT X''
);
CREATE TABLE IF NOT EXISTS sync_key_rotations (
  worksite_id TEXT NOT NULL REFERENCES worksites(id) ON DELETE CASCADE,
  epoch INTEGER NOT NULL,
  epoch_id BLOB NOT NULL,
  prev_epoch_id BLOB NOT NULL,
  envelope_bytes BLOB NOT NULL,
  PRIMARY KEY (worksite_id, epoch, epoch_id)
);
CREATE TABLE IF NOT EXISTS sync_envelopes_seen (
  worksite_id TEXT NOT NULL REFERENCES worksites(id) ON DELETE CASCADE,
  envelope_id BLOB NOT NULL,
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
"#;

/// Tables that belong strictly to a single device installation and must be stripped on export
/// (Export backup, `.pre-auto-*`, `.pre-erase-*`) and wiped on Restore / Erase.
pub(crate) const DEVICE_PRIVATE_SYNC_TABLES: [&str; 3] = [
    "sync_device_identity",
    "sync_dropbox_account",
    "sync_outbox",
];

/// Columns on `sync_worksite_state` that hold device-private keys and must be nulled on export
/// and skipped in filtered export parity checks.
pub(crate) const DEVICE_PRIVATE_WORKSITE_COLUMNS: [&str; 2] =
    ["arti_onion_secret_key", "arti_client_auth_secret_key"];

fn has_table(conn: &Connection, name: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
        params![name],
        |_| Ok(()),
    )
    .is_ok()
}

/// Strips all device-private sync tables and secret key columns from an exported staging file
/// (`Export backup`, `.pre-auto-*`, `.pre-erase-*`), then enables `secure_delete` and runs
/// `VACUUM` so raw credentials and keys cannot survive in unallocated SQLite freelist pages.
pub(crate) fn strip_device_private_sync_data(conn: &Connection) -> Result<()> {
    let mut has_any_sync_table = false;
    conn.execute_batch("PRAGMA secure_delete = ON; PRAGMA temp_store = MEMORY;")?;
    for table in DEVICE_PRIVATE_SYNC_TABLES {
        if has_table(conn, table) {
            has_any_sync_table = true;
            conn.execute(&format!("DELETE FROM {table}"), [])?;
        }
    }
    if has_table(conn, "sync_worksite_state") {
        has_any_sync_table = true;
        conn.execute(
            "UPDATE sync_worksite_state \
             SET arti_onion_secret_key = NULL, arti_client_auth_secret_key = NULL",
            [],
        )?;
    }
    if has_any_sync_table {
        conn.execute_batch("VACUUM;")?;
    }
    Ok(())
}

/// Runs inside `replacement::prepare()` (when `operation == "restore"`) on `stage` BEFORE
/// `dst_hash` is computed. Wipes all device-private sync credentials/keys and transitions any
/// formerly synced Worksite into `lifecycle_state = 'disconnected_after_restore'`, then
/// runs `PRAGMA secure_delete = ON` + `VACUUM` so freed pages cannot leak old secrets.
pub(crate) fn sanitize_restored_database(conn: &Connection) -> Result<()> {
    let mut touched = false;
    conn.execute_batch("PRAGMA secure_delete = ON; PRAGMA temp_store = MEMORY;")?;
    for table in [
        "sync_device_identity",
        "sync_dropbox_account",
        "sync_outbox",
        "sync_envelopes_seen",
        "sync_key_rotations",
    ] {
        if has_table(conn, table) && conn.execute(&format!("DELETE FROM {table}"), [])? > 0 {
            touched = true;
        }
    }
    if has_table(conn, "sync_worksite_state")
        && conn.execute(
            "UPDATE sync_worksite_state \
             SET lifecycle_state = CASE \
                   WHEN sync_mode <> 'off' THEN 'disconnected_after_restore' \
                   ELSE lifecycle_state \
                 END, \
                 epoch_keys_blob = X'', \
                 dropbox_shared_folder_id = NULL, \
                 dropbox_cursor = NULL, \
                 arti_hs_nickname = NULL, \
                 arti_onion_secret_key = NULL, \
                 arti_client_auth_secret_key = NULL, \
                 peer_ack_frontiers_blob = X''",
            [],
        )? > 0
    {
        touched = true;
    }
    if touched {
        conn.execute_batch("VACUUM;")?;
    }
    Ok(())
}

/// Wipes all non-Worksite-scoped sync tables during `POST /api/erase` (Worksite-scoped sync
/// rows cascade automatically when `DELETE FROM worksites` runs).
pub(crate) fn wipe_all_sync_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch("PRAGMA secure_delete = ON;")?;
    for table in [
        "sync_device_identity",
        "sync_dropbox_account",
        "sync_outbox",
        "sync_envelopes_seen",
        "sync_key_rotations",
        "sync_worksite_state",
    ] {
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
