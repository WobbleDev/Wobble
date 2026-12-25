//! Synchronous transport boundary. Callers supply the host's existing connection.
use super::*;
use crate::sync::lifecycle::worksite_sync_status;

pub struct DropboxAccount {
    pub account_id: String,
    pub refresh_token: Zeroizing<String>,
    pub email: Option<String>,
}
pub fn save_dropbox_account(conn: &Connection, account: &DropboxAccount) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO sync_dropbox_account(id,account_id,refresh_token,email) VALUES(1,?1,?2,?3)",
        params![account.account_id, account.refresh_token.as_str(), account.email],
    )?;
    Ok(())
}
pub fn load_dropbox_account(conn: &Connection) -> Result<Option<DropboxAccount>> {
    Ok(conn
        .query_row(
            "SELECT account_id,refresh_token,email FROM sync_dropbox_account WHERE id=1",
            [],
            |r| {
                Ok(DropboxAccount {
                    account_id: r.get(0)?,
                    refresh_token: Zeroizing::new(r.get(1)?),
                    email: r.get(2)?,
                })
            },
        )
        .optional()?)
}
pub fn clear_dropbox_account(conn: &Connection) -> Result<()> {
    conn.execute("DELETE FROM sync_dropbox_account", [])?;
    Ok(())
}
pub(super) fn folder(conn: &Connection, ws: &str) -> Result<Option<String>> {
    Ok(conn.query_row(
        "SELECT dropbox_shared_folder_id FROM sync_worksite_state WHERE worksite_id=?1",
        [ws],
        |r| r.get(0),
    )?)
}
pub fn update_dropbox_sync_metadata(
    conn: &Connection,
    ws: &str,
    folder: Option<&str>,
    cursor: Option<&str>,
) -> Result<()> {
    require_active(conn, ws)?;
    if conn.execute("UPDATE sync_worksite_state SET dropbox_shared_folder_id=?2,dropbox_cursor=?3 WHERE worksite_id=?1 AND sync_mode='always_available_dropbox'",params![ws,folder,cursor])?!=1{
        return Err(Error::coded("sync_invalid_mode","Dropbox is off."));
    }
    Ok(())
}
/// Marks the moment this device completed a successful sync round for a Worksite.
pub fn record_last_synced(conn: &Connection, ws: &str) -> Result<()> {
    conn.execute(
        "UPDATE sync_worksite_state SET last_synced_at = unixepoch() WHERE worksite_id = ?1",
        [ws],
    )?;
    Ok(())
}

#[derive(Clone)]
pub struct SyncedWorksite {
    pub worksite_id: String,
    pub mode: SyncMode,
    pub epoch: u64,
    pub dropbox_shared_folder_id: Option<String>,
    pub dropbox_cursor: Option<String>,
}
/// Only active opt-ins can start a worker.
pub fn list_synced_worksites(conn: &Connection) -> Result<Vec<SyncedWorksite>> {
    let mut stmt=conn.prepare("SELECT worksite_id,sync_mode,current_epoch,dropbox_shared_folder_id,dropbox_cursor FROM sync_worksite_state WHERE sync_mode!='off' AND lifecycle_state='active' ORDER BY worksite_id")?;
    let rows = stmt.query_map([], |r| {
        Ok(SyncedWorksite {
            worksite_id: r.get(0)?,
            mode: SyncMode::parse(&r.get::<_, String>(1)?).ok_or(rusqlite::Error::InvalidQuery)?,
            epoch: r.get::<_, i64>(2)? as u64,
            dropbox_shared_folder_id: r.get(3)?,
            dropbox_cursor: r.get(4)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub struct OutboxEntry {
    pub envelope_id: [u8; 32],
    pub bytes: Vec<u8>,
    pub retry_count: u32,
    pub next_retry_at: Option<i64>,
}
/// Unix seconds. A bounded page, with rotations ahead of data.
pub fn list_pending_outbox(conn: &Connection, ws: &str, limit: u32) -> Result<Vec<OutboxEntry>> {
    let mut stmt=conn.prepare("SELECT envelope_id,envelope_bytes,retry_count,CAST(next_retry_at AS INTEGER) FROM sync_outbox WHERE worksite_id=?1 ORDER BY substr(envelope_bytes,1,4)=X'57424C4B' DESC,rowid LIMIT ?2")?;
    let rows = stmt.query_map(params![ws, limit.min(64)], |r| {
        Ok(OutboxEntry {
            envelope_id: r.get(0)?,
            bytes: r.get(1)?,
            retry_count: r.get(2)?,
            next_retry_at: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
pub fn mark_outbox_delivered(conn: &Connection, ws: &str, id: &[u8; 32]) -> Result<()> {
    atomically(conn, |conn| {
        let bytes: Option<Vec<u8>> = conn
            .query_row(
                "SELECT envelope_bytes FROM sync_outbox WHERE worksite_id=?1 AND envelope_id=?2",
                params![ws, id],
                |r| r.get(0),
            )
            .optional()?;
        if bytes.is_some() {
            conn.execute("INSERT INTO sync_delivery(worksite_id,uploaded_at) VALUES(?1,unixepoch()) ON CONFLICT(worksite_id) DO UPDATE SET uploaded_at=excluded.uploaded_at",[ws])?;
        }
        if bytes.is_some_and(|bytes| {
            DataEnvelope::decode(&bytes).is_ok_and(|env| env.header.kind == DataEnvelopeKind::Delta)
        }) {
            conn.execute("UPDATE sync_envelopes_seen SET delta_for_gc=1 WHERE worksite_id=?1 AND envelope_id=?2",params![ws,id])?;
        }
        conn.execute(
            "DELETE FROM sync_outbox WHERE worksite_id=?1 AND envelope_id=?2",
            params![ws, id],
        )?;
        Ok(())
    })
}
pub fn record_outbox_retry(
    conn: &Connection,
    ws: &str,
    id: &[u8; 32],
    retry_at: i64,
) -> Result<()> {
    conn.execute("UPDATE sync_outbox SET retry_count=retry_count+1,next_retry_at=?3 WHERE worksite_id=?1 AND envelope_id=?2",params![ws,id,retry_at])?;
    Ok(())
}
pub(super) fn record_seen(conn: &Connection, ws: &str, id: &[u8; 32]) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO sync_envelopes_seen(worksite_id,envelope_id) VALUES(?1,?2)",
        params![ws, id],
    )?;
    Ok(())
}
/// Records an envelope this device skips for good (for example, one from an earlier epoch
/// whose key it will never hold), so a peer's later clean-up is not taken for a lost file.
pub fn record_skipped_envelope(conn: &Connection, ws: &str, id: &[u8; 32]) -> Result<()> {
    record_seen(conn, ws, id)
}
pub fn envelope_seen(conn: &Connection, ws: &str, id: &[u8; 32]) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_envelopes_seen WHERE worksite_id=?1 AND envelope_id=?2)",
        params![ws, id],
        |r| r.get(0),
    )?)
}
pub(super) fn guard_edits(state: Option<LifecycleState>) -> Result<()> {
    if state == Some(LifecycleState::PeerConflictHalted) {
        return Err(Error::coded(
            "sync_worksite_not_active",
            "Resolve the peer conflict before editing.",
        ));
    }
    Ok(())
}

pub(super) fn has_outbox(conn: &Connection, ws: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_outbox WHERE worksite_id=?1)",
        [ws],
        |r| r.get(0),
    )?)
}
/// Check and seal under the same host lock. An edit may have landed during the last upload.
pub fn seal_ack_if_drained(conn: &Connection, ws: &str) -> Result<Option<Vec<u8>>> {
    if has_outbox(conn, ws)? {
        return Ok(None);
    }
    seal_peer_ack(conn, ws).map(Some)
}
pub(super) fn queue_full_snapshot(conn: &Connection, ws: &str) -> Result<()> {
    let bytes = seal_snapshot(conn, ws)?;
    let id = *blake3::hash(&bytes).as_bytes();
    let (mode, _) = worksite_sync_status(conn, ws)?;
    conn.execute(
        "INSERT INTO sync_outbox(envelope_id,worksite_id,envelope_bytes,pending_transports)
                  VALUES(?1,?2,?3,?4)",
        params![id, ws, bytes, pending_transports_json(mode)],
    )?;
    Ok(())
}
