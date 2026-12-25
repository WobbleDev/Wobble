//! The stored Sync document of a Worksite: one snapshot in `sync_worksite_state.crdt_doc_blob`
//! and the changes made since, in `sync_doc_changes`. Nothing else reads or writes either, so no
//! reader can miss a change.
//!
//! Writing the snapshot takes about 0.3 s at 5,000 Workers once a joined device is 256 operations
//! past its starting point, so an edit only adds its change. Folding the changes into the snapshot
//! waits for the Sync worker ([`fold_sync_changes`]); past the hard limit the edit does it.

use super::*;

/// The Sync worker folds from here on.
const FOLD_WHEN_IDLE: (i64, i64) = (128, 256 * 1024);
/// Whoever adds a change folds from here on. Every load replays what is below it.
pub(super) const FOLD_AT_ONCE: (i64, i64) = (256, 1024 * 1024);

/// The Sync document of a Worksite as it now stands.
pub fn load_crdt(conn: &Connection, worksite_id: &str) -> Result<WorksiteCrdt> {
    let blob: Vec<u8> = conn.query_row(
        "SELECT crdt_doc_blob FROM sync_worksite_state WHERE worksite_id = ?1",
        params![worksite_id],
        |r| r.get(0),
    )?;
    let crdt = WorksiteCrdt::from_bytes(&blob)?;
    let changes: Vec<Vec<u8>> = conn
        .prepare_cached(
            "SELECT change_bytes FROM sync_doc_changes WHERE worksite_id = ?1 ORDER BY id",
        )?
        .query_map([worksite_id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    crdt.import_changes(&changes)?;
    Ok(crdt)
}

/// Stores `snapshot`, which must hold every stored change, as the whole document. Both
/// statements or neither, so a change can be neither lost nor left to be applied again.
pub(super) fn replace_document(
    conn: &Connection,
    worksite_id: &str,
    snapshot: &[u8],
) -> Result<()> {
    atomically(conn, |conn| {
        conn.execute(
            "UPDATE sync_worksite_state SET crdt_doc_blob = ?1 WHERE worksite_id = ?2",
            params![snapshot, worksite_id],
        )?;
        conn.execute(
            "DELETE FROM sync_doc_changes WHERE worksite_id = ?1",
            [worksite_id],
        )?;
        Ok(())
    })
}

pub(super) fn store_crdt(conn: &Connection, worksite_id: &str, crdt: &WorksiteCrdt) -> Result<()> {
    replace_document(conn, worksite_id, &crdt.export_full_snapshot()?)
}

pub(super) fn add_change(conn: &Connection, worksite_id: &str, change: &[u8]) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO sync_doc_changes (worksite_id, change_bytes) VALUES (?1, ?2)",
    )?
    .execute(params![worksite_id, change])?;
    Ok(())
}

/// Whether the stored changes have reached a count or a size in bytes.
pub(super) fn changes_reach(
    conn: &Connection,
    worksite_id: &str,
    (count, bytes): (i64, i64),
) -> Result<bool> {
    Ok(conn
        .prepare_cached(
            "SELECT COUNT(*) >= ?2 OR COALESCE(SUM(LENGTH(change_bytes)), 0) >= ?3 \
             FROM sync_doc_changes WHERE worksite_id = ?1",
        )?
        .query_row(params![worksite_id, count, bytes], |r| r.get(0))?)
}

/// Writes the stored changes into the snapshot if enough have gathered. For the Sync worker,
/// before each pass, so that edits rarely wait for the write. Says whether it did.
pub fn fold_sync_changes(db: &Db, worksite_id: &str) -> Result<bool> {
    let tx = Transaction::new_unchecked(db.conn(), TransactionBehavior::Immediate)?;
    if !changes_reach(&tx, worksite_id, FOLD_WHEN_IDLE)? {
        return Ok(false);
    }
    store_crdt(&tx, worksite_id, &load_crdt(&tx, worksite_id)?)?;
    tx.commit()?;
    Ok(true)
}
