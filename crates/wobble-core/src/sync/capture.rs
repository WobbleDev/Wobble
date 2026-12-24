//! Explicit mutation capture, Worksite sync state persistence, remote envelope verification
//! and atomic projection, equal-peer key rotation application, and `F_ack`-gated compaction.
//!
//! All database operations execute synchronously on `wobble-core`'s single SQLCipher connection.

mod detach;
pub use detach::keep_private_copy;
mod direct;
pub use direct::*;
mod transport;
pub use transport::*;
mod device;
pub use device::*;
mod enrollment;
pub use enrollment::*;
mod invite;
pub use invite::*;
mod hooks;
pub use hooks::*;
mod rotation;
pub use rotation::*;
mod delivery;
pub use delivery::*;
#[cfg(test)]
mod newer_tests;

use std::collections::BTreeMap;

use loro::{Frontiers, VersionVector};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use zeroize::{ZeroizeOnDrop, Zeroizing};

use crate::db::Db;
use crate::error::{Error, Result};
use crate::sync::canonicalize::{
    canonicalize, foreign_ids, project_to_sqlite, project_workers_incremental,
};
use crate::sync::crdt::{stable_peer_id, WorksiteCrdt};
use crate::sync::crypto::{
    default_device_name, elected_merger, merged_registry, revoked_by_any, rotation_conflict,
    sanitize_device_name, sanitize_or_default_device_name, BootstrapSecret, DataEnvelope,
    DataEnvelopeHeader, DataEnvelopeKind, DeviceIdentity, EpochKey, InnerBody, InviterDelegation,
    JoinApproval, JoinRequest, KeyRotationEnvelope, KeyRotationPayload, MemberRegistry,
    OpenedKeyRotation, VerifiedRotation,
};
use crate::sync::lifecycle::generate_opaque_hs_nickname;
use crate::sync::{LifecycleState, SyncMode};

/// Per-epoch secret key + registry history persisted inside `sync_worksite_state.epoch_keys_blob`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct EpochKeyStore {
    pub(super) epochs: BTreeMap<u64, StoredEpochEntry>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct StoredEpochEntry {
    pub(super) epoch_id: [u8; 32],
    #[serde(with = "zeroizing_key")]
    pub(super) epoch_key: Zeroizing<[u8; 32]>,
    pub(super) registry: MemberRegistry,
    /// `prev_epoch_ids` of the rotation that made this epoch; empty at genesis and for a
    /// joiner, which never saw it.
    pub(super) parents: Vec<[u8; 32]>,
}

impl std::fmt::Debug for StoredEpochEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredEpochEntry")
            .field("epoch_id", &self.epoch_id)
            .field("epoch_key", &"[REDACTED]")
            .field("registry", &self.registry)
            .field("parents", &self.parents)
            .finish()
    }
}

// The key lives in `Zeroizing`, which wipes it on drop.
impl ZeroizeOnDrop for StoredEpochEntry {}

mod zeroizing_key {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use zeroize::Zeroizing;

    pub fn serialize<S: Serializer>(
        key: &Zeroizing<[u8; 32]>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let bytes: &[u8; 32] = key;
        bytes.serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Zeroizing<[u8; 32]>, D::Error> {
        <[u8; 32]>::deserialize(deserializer).map(Zeroizing::new)
    }
}

impl EpochKeyStore {
    pub(super) fn decode(blob: &[u8]) -> Result<Self> {
        if blob.is_empty() {
            return Ok(Self::default());
        }
        postcard::from_bytes(blob)
            .map_err(|e| Error::Message(format!("Corrupt sync epoch_keys_blob: {e}")))
    }

    pub(super) fn encode(&self) -> Result<Zeroizing<Vec<u8>>> {
        let bytes = postcard::to_allocvec(self)
            .map_err(|e| Error::Message(format!("Failed to serialize epoch_keys_blob: {e}")))?;
        Ok(Zeroizing::new(bytes))
    }
}

/// Stored per-peer acknowledged VersionVector bytes for `F_ack` compaction gating.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct PeerAckFrontiers {
    /// `device_id -> VersionVector::encode()`
    pub(super) vvs: BTreeMap<String, Vec<u8>>,
}

impl PeerAckFrontiers {
    pub(super) fn decode(blob: &[u8]) -> Result<Self> {
        if blob.is_empty() {
            return Ok(Self::default());
        }
        postcard::from_bytes(blob)
            .map_err(|e| Error::Message(format!("Corrupt peer_ack_frontiers_blob: {e}")))
    }

    pub(super) fn encode(&self) -> Result<Vec<u8>> {
        postcard::to_allocvec(self)
            .map_err(|e| Error::Message(format!("Failed to encode peer_ack_frontiers_blob: {e}")))
    }
}

pub(super) fn random_32() -> Result<Zeroizing<[u8; 32]>> {
    let mut out = Zeroizing::new([0u8; 32]);
    getrandom::fill(out.as_mut())
        .map_err(|e| Error::Message(format!("OS randomness unavailable: {e}")))?;
    Ok(out)
}

pub(super) fn pending_transports_json(mode: SyncMode) -> &'static str {
    match mode {
        SyncMode::AlwaysAvailableDropbox => r#"["dropbox"]"#,
        SyncMode::DirectArti => r#"["arti"]"#,
        SyncMode::Off => "[]",
    }
}

/// Runs `body` so that it commits whole or not at all: in its own `IMMEDIATE` transaction, or
/// in a savepoint when the caller already holds one.
pub(super) fn atomically<T>(
    conn: &Connection,
    body: impl FnOnce(&Connection) -> Result<T>,
) -> Result<T> {
    if conn.is_autocommit() {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        let value = body(&tx)?;
        tx.commit()?;
        return Ok(value);
    }
    conn.execute_batch("SAVEPOINT wobble_sync")?;
    match body(conn) {
        Ok(value) => {
            conn.execute_batch("RELEASE wobble_sync")?;
            Ok(value)
        }
        Err(error) => {
            conn.execute_batch("ROLLBACK TO wobble_sync; RELEASE wobble_sync")?;
            Err(error)
        }
    }
}

/// Drops every sync row of one Worksite, so a new enrollment inherits no cursor, ack,
/// rotation, queued envelope or invite.
pub(super) fn reset_worksite_sync_rows(conn: &Connection, worksite_id: &str) -> Result<()> {
    for table in [
        "sync_delivery",
        "sync_worksite_state",
        "sync_key_rotations",
        "sync_outbox",
        "sync_envelopes_seen",
        "sync_pending_approvals",
        "sync_pending_invites",
        "sync_pending_envelopes",
        "sync_peer_activity",
    ] {
        conn.execute(
            &format!("DELETE FROM {table} WHERE worksite_id = ?1"),
            params![worksite_id],
        )?;
    }
    conn.execute(
        "DELETE FROM sync_join_attempts WHERE replace_worksite = ?1",
        params![worksite_id],
    )?;
    Ok(())
}

/// Reads the current `(epoch, epoch_id, EpochKey, MemberRegistry)` for a synced Worksite.
pub fn load_current_epoch_material(
    conn: &Connection,
    worksite_id: &str,
) -> Result<(u64, [u8; 32], EpochKey, MemberRegistry)> {
    let row: (i64, Vec<u8>, Zeroizing<Vec<u8>>, Vec<u8>) = conn.query_row(
        "SELECT current_epoch, current_epoch_id, epoch_keys_blob, member_registry_blob \
         FROM sync_worksite_state WHERE worksite_id = ?1",
        params![worksite_id],
        |r| {
            let keys = r.get::<_, Vec<u8>>(2).map(Zeroizing::new)?;
            Ok((r.get(0)?, r.get(1)?, keys, r.get(3)?))
        },
    )?;
    let epoch = u64::try_from(row.0)
        .map_err(|_| Error::Message("Invalid negative sync epoch.".to_owned()))?;
    let epoch_id: [u8; 32] = row
        .1
        .as_slice()
        .try_into()
        .map_err(|_| Error::Message("Invalid current_epoch_id length.".to_owned()))?;
    let key_store = EpochKeyStore::decode(&row.2)?;
    let entry = key_store
        .epochs
        .get(&epoch)
        .ok_or_else(|| Error::Message(format!("Missing epoch_key for epoch {epoch}.")))?;
    let registry: MemberRegistry = if row.3.is_empty() {
        entry.registry.clone()
    } else {
        postcard::from_bytes(&row.3)
            .map_err(|e| Error::Message(format!("Corrupt member_registry_blob: {e}")))?
    };
    Ok((
        epoch,
        epoch_id,
        EpochKey::from_bytes(*entry.epoch_key),
        registry,
    ))
}

/// Updates `member_registry_blob` (and current epoch entry's registry) in `sync_worksite_state`.
/// The new registry may only add devices or revoke them.
pub fn update_member_registry(
    conn: &Connection,
    worksite_id: &str,
    registry: &MemberRegistry,
) -> Result<()> {
    atomically(conn, |conn| {
        let (epoch, _, _, current) = load_current_epoch_material(conn, worksite_id)?;
        let newly_revoked: Vec<String> = registry
            .revoked_device_ids
            .difference(&current.revoked_device_ids)
            .cloned()
            .collect();
        current.validate_successor(registry, &newly_revoked)?;

        let mut store = load_key_store(conn, worksite_id)?;
        if let Some(entry) = store.epochs.get_mut(&epoch) {
            entry.registry = registry.clone();
        }
        let encoded_keys = store.encode()?;
        let encoded_reg = encode_registry(registry)?;
        conn.execute(
            "UPDATE sync_worksite_state SET epoch_keys_blob = ?1, member_registry_blob = ?2 \
             WHERE worksite_id = ?3",
            params![encoded_keys.as_slice(), encoded_reg, worksite_id],
        )?;
        Ok(())
    })
}

pub(super) fn load_key_store(conn: &Connection, worksite_id: &str) -> Result<EpochKeyStore> {
    let blob = conn.query_row(
        "SELECT epoch_keys_blob FROM sync_worksite_state WHERE worksite_id = ?1",
        params![worksite_id],
        |r| r.get::<_, Vec<u8>>(0).map(Zeroizing::new),
    )?;
    EpochKeyStore::decode(&blob)
}

/// Upserts the last time a verified peer envelope was ingested for a Worksite.
pub fn record_peer_activity(conn: &Connection, worksite_id: &str, device_id: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO sync_peer_activity (worksite_id, device_id, last_seen_at) \
         VALUES (?1, ?2, unixepoch()) \
         ON CONFLICT(worksite_id, device_id) DO UPDATE SET \
           last_seen_at = MAX(last_seen_at, excluded.last_seen_at)",
        params![worksite_id, device_id],
    )?;
    Ok(())
}

/// Reads the registry stored for an epoch of a Worksite, if that epoch is held.
pub(crate) fn registry_at_epoch(
    conn: &Connection,
    worksite_id: &str,
    epoch: u64,
) -> Result<Option<MemberRegistry>> {
    let store = load_key_store(conn, worksite_id)?;
    Ok(store.epochs.get(&epoch).map(|entry| entry.registry.clone()))
}

/// Returns the current active registry for a synced Worksite, if material exists.
pub fn load_registry(conn: &Connection, worksite_id: &str) -> Result<Option<MemberRegistry>> {
    let registry = load_current_epoch_material(conn, worksite_id).map(|(_, _, _, r)| r);
    match registry {
        Ok(registry) => Ok(Some(registry)),
        Err(_) => Ok(None),
    }
}

pub(super) fn encode_registry(registry: &MemberRegistry) -> Result<Vec<u8>> {
    postcard::to_allocvec(registry)
        .map_err(|e| Error::Message(format!("Failed to encode member_registry: {e}")))
}

pub(super) fn require_active(conn: &Connection, worksite_id: &str) -> Result<()> {
    let (mode, state) = crate::sync::lifecycle::worksite_sync_status(conn, worksite_id)?;
    if mode.is_enabled() && state == LifecycleState::Active {
        Ok(())
    } else {
        Err(Error::coded(
            "sync_worksite_not_active",
            "Worksite sync is not active.",
        ))
    }
}

pub(super) fn load_crdt(conn: &Connection, worksite_id: &str) -> Result<WorksiteCrdt> {
    let blob: Vec<u8> = conn.query_row(
        "SELECT crdt_doc_blob FROM sync_worksite_state WHERE worksite_id = ?1",
        params![worksite_id],
        |r| r.get(0),
    )?;
    WorksiteCrdt::from_bytes(&blob)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn h7_a_stored_epoch_entry_wipes_on_drop_and_redacts_its_key() {
        fn wipes<T: ZeroizeOnDrop>() {}
        wipes::<StoredEpochEntry>();
        let entry = StoredEpochEntry {
            epoch_id: [0; 32],
            epoch_key: Zeroizing::new([171; 32]),
            registry: MemberRegistry::default(),
            parents: Vec::new(),
        };
        let shown = format!("{entry:?}");
        assert!(!shown.contains("171"), "{shown}");
    }
}
