//! What every database table holds, and so what an exported, restored or erased copy may keep.
//! A new table or `sync_worksite_state` column must be listed here: the tests below read the
//! names from SQLite and fail on any that is missing or no longer exists.

#[derive(Debug, Clone, Copy)]
pub(crate) enum TableKind {
    /// Worksite records.
    Shared,
    /// Belongs to a Worksite but is this installation's own.
    WorksiteLocal,
    /// Belongs to the installation, not to any Worksite.
    Installation,
    /// Keys, credentials or transport state. Emptied in every exported copy (`Export backup`,
    /// `.pre-auto-*`, `.pre-erase-*`), on Restore and on `Erase all data`.
    SyncPrivate,
    /// A Worksite's sync settings, treated column by column (`SYNC_STATE_COLUMNS`).
    SyncState,
}

/// Every table. `SyncPrivate` tables are cleared in the order listed.
pub(crate) const TABLES: [(&str, TableKind); 26] = [
    ("worksites", TableKind::Shared),
    ("workers", TableKind::Shared),
    ("worker_relationships", TableKind::Shared),
    ("worker_attributes", TableKind::Shared),
    ("worker_attribute_values", TableKind::Shared),
    ("agitations", TableKind::Shared),
    ("worker_agitations", TableKind::Shared),
    ("languages", TableKind::Shared),
    ("worker_languages", TableKind::Shared),
    ("saved_views", TableKind::Shared),
    ("worker_drafts", TableKind::WorksiteLocal),
    ("app_settings", TableKind::Installation),
    ("schema_migrations", TableKind::Installation),
    ("sync_delivery", TableKind::SyncPrivate),
    ("sync_device_identity", TableKind::SyncPrivate),
    ("sync_dropbox_account", TableKind::SyncPrivate),
    ("sync_outbox", TableKind::SyncPrivate),
    ("sync_doc_changes", TableKind::SyncPrivate),
    ("sync_key_rotations", TableKind::SyncPrivate),
    ("sync_envelopes_seen", TableKind::SyncPrivate),
    ("sync_pending_approvals", TableKind::SyncPrivate),
    ("sync_pending_invites", TableKind::SyncPrivate),
    ("sync_join_attempts", TableKind::SyncPrivate),
    ("sync_pending_envelopes", TableKind::SyncPrivate),
    ("sync_peer_activity", TableKind::SyncPrivate),
    ("sync_worksite_state", TableKind::SyncState),
];

/// What happens to a `sync_worksite_state` column in an exported or restored copy.
#[derive(Debug, Clone, Copy)]
pub(crate) enum ColumnRule {
    /// Travels with the copy.
    Kept,
    /// Set from the other columns.
    Recomputed,
    /// Reset to this SQL value.
    ResetTo(&'static str),
}

/// Every `sync_worksite_state` column.
pub(crate) const SYNC_STATE_COLUMNS: [(&str, ColumnRule); 17] = [
    ("worksite_id", ColumnRule::Kept),
    ("sync_mode", ColumnRule::Kept),
    ("lifecycle_state", ColumnRule::Recomputed),
    ("crdt_doc_blob", ColumnRule::ResetTo("X''")),
    ("current_epoch", ColumnRule::ResetTo("0")),
    ("current_epoch_id", ColumnRule::ResetTo("X''")),
    ("epoch_keys_blob", ColumnRule::ResetTo("X''")),
    ("member_registry_blob", ColumnRule::ResetTo("X''")),
    ("dropbox_shared_folder_id", ColumnRule::ResetTo("NULL")),
    ("dropbox_cursor", ColumnRule::ResetTo("NULL")),
    ("arti_hs_nickname", ColumnRule::ResetTo("NULL")),
    ("arti_onion_secret_key", ColumnRule::ResetTo("NULL")),
    ("arti_client_auth_secret_key", ColumnRule::ResetTo("NULL")),
    ("peer_ack_frontiers_blob", ColumnRule::ResetTo("X''")),
    ("last_compacted_frontier", ColumnRule::ResetTo("X''")),
    ("enrollment_id", ColumnRule::ResetTo("X''")),
    ("last_synced_at", ColumnRule::ResetTo("NULL")),
];

/// The `SyncPrivate` tables.
pub(crate) fn sync_private_tables() -> impl Iterator<Item = &'static str> {
    TABLES
        .iter()
        .filter(|(_, kind)| matches!(kind, TableKind::SyncPrivate))
        .map(|&(table, _)| table)
}

/// The `sync_worksite_state` columns to reset, each with the SQL value it is reset to.
pub(crate) fn reset_columns() -> impl Iterator<Item = (&'static str, &'static str)> {
    SYNC_STATE_COLUMNS
        .iter()
        .filter_map(|&(column, rule)| match rule {
            ColumnRule::ResetTo(value) => Some((column, value)),
            ColumnRule::Kept | ColumnRule::Recomputed => None,
        })
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::*;
    use crate::schema::{apply_migrations, read_schema_version, CURRENT_SCHEMA_VERSION};

    /// The names the database and a list do not share, or `Ok` when they match exactly.
    fn compare<'a>(
        conn: &Connection,
        query: &str,
        listed: impl Iterator<Item = &'a str>,
    ) -> Result<(), String> {
        let mut actual: Vec<String> = conn
            .prepare(query)
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let mut listed: Vec<String> = listed.map(str::to_owned).collect();
        actual.sort();
        listed.sort();
        if actual == listed {
            return Ok(());
        }
        let unlisted: Vec<_> = actual.iter().filter(|n| !listed.contains(n)).collect();
        let absent: Vec<_> = listed.iter().filter(|n| !actual.contains(n)).collect();
        Err(format!(
            "not listed in storage_policy: {unlisted:?}; listed but not in the database: \
             {absent:?}; listed {} names for {}",
            listed.len(),
            actual.len()
        ))
    }

    fn check(conn: &Connection) -> Result<(), String> {
        compare(
            conn,
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
            TABLES.iter().map(|&(table, _)| table),
        )?;
        compare(
            conn,
            "SELECT name FROM pragma_table_info('sync_worksite_state')",
            SYNC_STATE_COLUMNS.iter().map(|&(column, _)| column),
        )
    }

    fn new_database() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        apply_migrations(&conn).unwrap();
        conn
    }

    #[test]
    fn every_table_and_sync_state_column_of_a_new_database_is_listed() {
        check(&new_database()).unwrap();
    }

    #[test]
    fn every_table_and_sync_state_column_of_an_upgraded_v28_database_is_listed() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = OFF;").unwrap();
        conn.execute_batch(include_str!("../../../contract/fixtures/workplace-v28.sql"))
            .unwrap();
        assert_eq!(read_schema_version(&conn).unwrap(), Some(28));
        apply_migrations(&conn).unwrap();
        assert_eq!(
            read_schema_version(&conn).unwrap(),
            Some(CURRENT_SCHEMA_VERSION)
        );
        check(&conn).unwrap();
    }

    #[test]
    fn an_unlisted_table_fails_the_check() {
        let conn = new_database();
        conn.execute_batch("CREATE TABLE made_up_table (id TEXT)")
            .unwrap();
        let message = check(&conn).unwrap_err();
        assert!(message.contains("made_up_table"), "{message}");
    }

    #[test]
    fn an_unlisted_sync_state_column_fails_the_check() {
        let conn = new_database();
        conn.execute_batch("ALTER TABLE sync_worksite_state ADD COLUMN made_up_column TEXT")
            .unwrap();
        let message = check(&conn).unwrap_err();
        assert!(message.contains("made_up_column"), "{message}");
    }
}
