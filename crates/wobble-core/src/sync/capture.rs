//! Explicit mutation capture, Worksite sync state persistence, remote envelope verification
//! and atomic projection, equal-peer key rotation application, and `F_ack`-gated compaction.
//!
//! All database operations execute synchronously on `wobble-core`'s single SQLCipher connection.

mod direct;
pub use direct::*;
mod transport;
pub use transport::*;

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
struct EpochKeyStore {
    epochs: BTreeMap<u64, StoredEpochEntry>,
}

#[derive(Clone, Serialize, Deserialize)]
struct StoredEpochEntry {
    epoch_id: [u8; 32],
    #[serde(with = "zeroizing_key")]
    epoch_key: Zeroizing<[u8; 32]>,
    registry: MemberRegistry,
    /// `prev_epoch_ids` of the rotation that made this epoch; empty at genesis and for a
    /// joiner, which never saw it.
    parents: Vec<[u8; 32]>,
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
    fn decode(blob: &[u8]) -> Result<Self> {
        if blob.is_empty() {
            return Ok(Self::default());
        }
        postcard::from_bytes(blob)
            .map_err(|e| Error::Message(format!("Corrupt sync epoch_keys_blob: {e}")))
    }

    fn encode(&self) -> Result<Zeroizing<Vec<u8>>> {
        let bytes = postcard::to_allocvec(self)
            .map_err(|e| Error::Message(format!("Failed to serialize epoch_keys_blob: {e}")))?;
        Ok(Zeroizing::new(bytes))
    }
}

/// Stored per-peer acknowledged VersionVector bytes for `F_ack` compaction gating.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PeerAckFrontiers {
    /// `device_id -> VersionVector::encode()`
    vvs: BTreeMap<String, Vec<u8>>,
}

impl PeerAckFrontiers {
    fn decode(blob: &[u8]) -> Result<Self> {
        if blob.is_empty() {
            return Ok(Self::default());
        }
        postcard::from_bytes(blob)
            .map_err(|e| Error::Message(format!("Corrupt peer_ack_frontiers_blob: {e}")))
    }

    fn encode(&self) -> Result<Vec<u8>> {
        postcard::to_allocvec(self)
            .map_err(|e| Error::Message(format!("Failed to encode peer_ack_frontiers_blob: {e}")))
    }
}

/// Returned when enabling sync on a Worksite.
#[derive(Debug, Clone)]
pub struct EnabledSyncInfo {
    pub worksite_id: String,
    pub mode: SyncMode,
    pub epoch: u64,
    pub epoch_id: [u8; 32],
    pub worksite_tag: [u8; 16],
    pub initial_envelope_id: [u8; 32],
    pub arti_hs_nickname: Option<String>,
}

/// Outcome of applying a remote `DataEnvelope` to a Worksite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyDataOutcome {
    Duplicate,
    AppliedIncremental {
        envelope_id: [u8; 32],
        workers_updated: usize,
    },
    AppliedFull {
        envelope_id: [u8; 32],
    },
    /// Held until what it follows arrives; offered again by the retry after each apply.
    Deferred {
        envelope_id: [u8; 32],
    },
}

/// Outcome of applying a remote `KeyRotationEnvelope` to a Worksite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyRotationOutcome {
    SelfRevoked,
    Duplicate,
    Advanced {
        new_epoch: u64,
        epoch_id: [u8; 32],
    },
    /// Another branch is stored; the named device mints the merge.
    ForkPending {
        merger_device_id: String,
    },
    /// A late branch whose changes the merged head already holds.
    Superseded,
    MergedConcurrent {
        new_epoch: u64,
        merged_epoch_id: [u8; 32],
        ordered_signers: Vec<String>,
    },
    ConflictHalted {
        branch_a_signer: String,
        branch_b_signer: String,
        reason: &'static str,
    },
}

fn random_32() -> Result<Zeroizing<[u8; 32]>> {
    let mut out = Zeroizing::new([0u8; 32]);
    getrandom::fill(out.as_mut())
        .map_err(|e| Error::Message(format!("OS randomness unavailable: {e}")))?;
    Ok(out)
}

fn pending_transports_json(mode: SyncMode) -> &'static str {
    match mode {
        SyncMode::AlwaysAvailableDropbox => r#"["dropbox"]"#,
        SyncMode::DirectArti => r#"["arti"]"#,
        SyncMode::Off => "[]",
    }
}

/// Loads the installation's `DeviceIdentity` from `sync_device_identity` if present.
pub fn load_device_identity(conn: &Connection) -> Result<Option<DeviceIdentity>> {
    type Secrets = (String, String, Zeroizing<Vec<u8>>, Zeroizing<Vec<u8>>);
    let row: Option<Secrets> = conn
        .query_row(
            "SELECT device_id, device_name, ed25519_secret_key, x25519_secret_key \
             FROM sync_device_identity WHERE id = 1",
            [],
            |r| {
                let ed = r.get::<_, Vec<u8>>(2).map(Zeroizing::new)?;
                let x = r.get::<_, Vec<u8>>(3).map(Zeroizing::new)?;
                Ok((r.get(0)?, r.get(1)?, ed, x))
            },
        )
        .optional()?;
    let Some((device_id, device_name, ed_vec, x_vec)) = row else {
        return Ok(None);
    };
    let ed: [u8; 32] = ed_vec
        .as_slice()
        .try_into()
        .map_err(|_| Error::Message("Invalid ed25519_secret_key length.".to_owned()))?;
    let x: [u8; 32] = x_vec
        .as_slice()
        .try_into()
        .map_err(|_| Error::Message("Invalid x25519_secret_key length.".to_owned()))?;
    Ok(Some(
        DeviceIdentity::from_raw(device_id, ed, x).with_device_name(&device_name),
    ))
}

/// Loads or creates the installation's `DeviceIdentity` inside `sync_device_identity`.
pub fn load_or_create_device_identity(conn: &Connection) -> Result<DeviceIdentity> {
    if let Some(existing) = load_device_identity(conn)? {
        return Ok(existing);
    }
    let device_id = format!("dev-{}", uuid::Uuid::new_v4());
    let identity = DeviceIdentity::generate_named(device_id, default_device_name())?;
    save_device_identity(conn, &identity)?;
    Ok(identity)
}

/// Persists a specific `DeviceIdentity` (replacing any prior row `id = 1`).
pub fn save_device_identity(conn: &Connection, identity: &DeviceIdentity) -> Result<()> {
    let name = sanitize_or_default_device_name(&identity.device_name);
    conn.execute(
        "INSERT INTO sync_device_identity (id, device_id, device_name, ed25519_secret_key, x25519_secret_key) \
         VALUES (1, ?1, ?2, ?3, ?4) \
         ON CONFLICT(id) DO UPDATE SET \
           device_id = excluded.device_id, \
           device_name = excluded.device_name, \
           ed25519_secret_key = excluded.ed25519_secret_key, \
           x25519_secret_key = excluded.x25519_secret_key",
        params![
            identity.device_id,
            name,
            identity.ed25519_secret_bytes().as_slice(),
            identity.x25519_secret_bytes().as_slice(),
        ],
    )?;
    Ok(())
}

/// Runs `body` so that it commits whole or not at all: in its own `IMMEDIATE` transaction, or
/// in a savepoint when the caller already holds one.
fn atomically<T>(conn: &Connection, body: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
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
fn reset_worksite_sync_rows(conn: &Connection, worksite_id: &str) -> Result<()> {
    for table in [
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

/// A fresh random id for one enable, join or bootstrap of a Worksite on this device.
fn new_enrollment_id() -> Result<[u8; 16]> {
    let mut id = [0u8; 16];
    getrandom::fill(&mut id)
        .map_err(|e| Error::Message(format!("OS randomness unavailable: {e}")))?;
    Ok(id)
}

/// A restored copy starts an independent group under a fresh Worksite ID. Move
/// all v29 dependents before discarding the disconnected shell, in one commit.
pub fn found_from_restore(
    db: &Db,
    ws: &str,
    mode: SyncMode,
    folder: Option<String>,
) -> Result<Option<String>> {
    atomically(db.conn(), |conn| {
        if crate::sync::lifecycle::worksite_sync_status(conn, ws)?.1
            != LifecycleState::DisconnectedAfterRestore
        {
            return Ok(None);
        }
        let id = crate::id::random_id();
        conn.execute("INSERT INTO worksites(id,name,committee_goal) SELECT ?1,name,committee_goal FROM worksites WHERE id=?2",[id.as_str(),ws])?;
        for table in [
            "workers",
            "worker_attributes",
            "agitations",
            "languages",
            "worker_drafts",
            "saved_views",
        ] {
            conn.execute(
                &format!("UPDATE {table} SET worksite_id=?1 WHERE worksite_id=?2"),
                [id.as_str(), ws],
            )?;
        }
        conn.execute(
            "UPDATE app_settings SET key=?1 WHERE key=?2",
            [
                crate::abbreviation_revision::revision_key(&id),
                crate::abbreviation_revision::revision_key(ws),
            ],
        )?;
        conn.execute("DELETE FROM worksites WHERE id=?1", [ws])?;
        enable_in_transaction(conn, &id, mode, folder)?;
        Ok(Some(id))
    })
}

/// Enables sync on a Worksite: seeds its Loro CRDT from SQLite, initializes epoch 1,
/// writes `sync_worksite_state`, and queues the initial encrypted snapshot into `sync_outbox`.
pub fn enable_worksite_sync(
    conn: &Connection,
    worksite_id: &str,
    mode: SyncMode,
    dropbox_shared_folder_id: Option<String>,
) -> Result<EnabledSyncInfo> {
    atomically(conn, |conn| {
        enable_in_transaction(conn, worksite_id, mode, dropbox_shared_folder_id)
    })
}

/// [`enable_worksite_sync`] for the live `Db`.
pub fn enable_worksite_sync_on_db(
    db: &Db,
    worksite_id: &str,
    mode: SyncMode,
    dropbox_shared_folder_id: Option<String>,
) -> Result<EnabledSyncInfo> {
    enable_worksite_sync(db.conn(), worksite_id, mode, dropbox_shared_folder_id)
}

fn enable_in_transaction(
    conn: &Connection,
    worksite_id: &str,
    mode: SyncMode,
    dropbox_shared_folder_id: Option<String>,
) -> Result<EnabledSyncInfo> {
    if !mode.is_enabled() {
        return Err(Error::coded(
            "sync_invalid_mode",
            "Cannot enable sync with mode 'off'.",
        ));
    }
    // A paused enrollment still captures edits, but can be explicitly re-founded.
    let (previous, life) = crate::sync::lifecycle::worksite_sync_status(conn, worksite_id)?;
    guard_edits(Some(life))?;
    if previous.is_enabled() && life == LifecycleState::Active {
        return Err(Error::coded(
            "sync_already_active",
            "Disable sync before founding another group.",
        ));
    }
    let identity = load_or_create_device_identity(conn)?;
    let enrollment_id = new_enrollment_id()?;
    let crdt = WorksiteCrdt::seed_from_sqlite_as(
        conn,
        worksite_id,
        stable_peer_id(&identity.device_id, worksite_id, &enrollment_id),
    )?;
    let full_crdt = crdt.export_full_snapshot()?;

    let epoch: u64 = 1;
    let epoch_key = EpochKey::generate()?;
    let worksite_tag = epoch_key.worksite_tag();
    let mut genesis_hasher = blake3::Hasher::new();
    genesis_hasher.update(b"wobble-genesis-epoch-v1");
    genesis_hasher.update(worksite_id.as_bytes());
    genesis_hasher.update(&worksite_tag);
    let epoch_id = *genesis_hasher.finalize().as_bytes();

    let (arti_hs_nickname, arti_onion_sk, arti_client_auth_sk, arti_client_auth_pk) =
        if mode == SyncMode::DirectArti {
            let nick = generate_opaque_hs_nickname()?;
            let onion_sk = random_32()?;
            let ca_sk = random_32()?;
            let x_sk = x25519_dalek::StaticSecret::from(*ca_sk);
            let ca_pk = x25519_dalek::PublicKey::from(&x_sk).to_bytes();
            (Some(nick), Some(onion_sk), Some(ca_sk), Some(ca_pk))
        } else {
            (None, None, None, None)
        };

    let account = if mode == SyncMode::AlwaysAvailableDropbox {
        load_dropbox_account(conn)?.map(|a| a.account_id)
    } else {
        None
    };
    let peer = identity.peer_record(
        account,
        arti_onion_sk.as_deref().map(onion_address),
        arti_client_auth_pk,
    );
    let registry = MemberRegistry::with_peer(peer);
    let mut key_store = EpochKeyStore::default();
    key_store.epochs.insert(
        epoch,
        StoredEpochEntry {
            epoch_id,
            epoch_key: Zeroizing::new(*epoch_key.as_bytes()),
            registry: registry.clone(),
            parents: Vec::new(),
        },
    );
    let epoch_keys_blob = key_store.encode()?;
    let registry_blob = postcard::to_allocvec(&registry)
        .map_err(|e| Error::Message(format!("Failed to encode member_registry: {e}")))?;

    let (_, serialized_snapshot, initial_envelope_id) = DataEnvelope::seal(
        DataEnvelopeKind::Snapshot,
        epoch,
        epoch_id,
        &epoch_key,
        &identity,
        worksite_id,
        Vec::new(),
        full_crdt.clone(),
    )?;

    reset_worksite_sync_rows(conn, worksite_id)?;
    conn.execute(
        "INSERT INTO sync_worksite_state ( \
           worksite_id, sync_mode, lifecycle_state, crdt_doc_blob, current_epoch, \
           current_epoch_id, epoch_keys_blob, member_registry_blob, \
           dropbox_shared_folder_id, arti_hs_nickname, arti_onion_secret_key, \
           arti_client_auth_secret_key, enrollment_id \
         ) VALUES (?1, ?2, 'active', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            worksite_id,
            mode.as_str(),
            full_crdt,
            epoch as i64,
            epoch_id.as_slice(),
            epoch_keys_blob.as_slice(),
            registry_blob,
            dropbox_shared_folder_id,
            arti_hs_nickname,
            arti_onion_sk.as_ref().map(|k| k.as_slice()),
            arti_client_auth_sk.as_ref().map(|k| k.as_slice()),
            enrollment_id.as_slice(),
        ],
    )?;

    conn.execute(
        "INSERT OR REPLACE INTO sync_outbox \
           (envelope_id, worksite_id, envelope_bytes, pending_transports) \
         VALUES (?1, ?2, ?3, ?4)",
        params![
            initial_envelope_id.as_slice(),
            worksite_id,
            serialized_snapshot,
            pending_transports_json(mode),
        ],
    )?;

    record_seen(conn, worksite_id, &initial_envelope_id)?;
    Ok(EnabledSyncInfo {
        worksite_id: worksite_id.to_owned(),
        mode,
        epoch,
        epoch_id,
        worksite_tag,
        initial_envelope_id,
        arti_hs_nickname,
    })
}

/// The joiner's Arti keys, generated before its `JoinRequest` so that the public halves are
/// already in the member registry.
pub struct EnrolledArtiKeys {
    pub client_auth_secret_key: Zeroizing<[u8; 32]>,
    pub onion_secret_key: Option<Zeroizing<[u8; 32]>>,
}

/// Initializes a joining peer's local `sync_worksite_state` from an approved epoch + snapshot.
/// The Worksite must not exist on this device yet.
#[allow(clippy::too_many_arguments)]
pub fn bootstrap_joined_worksite(
    conn: &Connection,
    worksite_id: &str,
    mode: SyncMode,
    epoch: u64,
    epoch_id: [u8; 32],
    epoch_key: &EpochKey,
    registry: &MemberRegistry,
    crdt_snapshot: &[u8],
    dropbox_shared_folder_id: Option<String>,
    arti_keys: Option<&EnrolledArtiKeys>,
) -> Result<()> {
    atomically(conn, |conn| {
        bootstrap_in_transaction(
            conn,
            worksite_id,
            mode,
            epoch,
            epoch_id,
            epoch_key,
            registry,
            crdt_snapshot,
            dropbox_shared_folder_id,
            arti_keys,
            false,
        )
    })
}

/// [`bootstrap_joined_worksite`] for the live `Db`; drops any in-memory merge undo snapshot.
#[allow(clippy::too_many_arguments)]
pub fn bootstrap_joined_worksite_on_db(
    db: &Db,
    worksite_id: &str,
    mode: SyncMode,
    epoch: u64,
    epoch_id: [u8; 32],
    epoch_key: &EpochKey,
    registry: &MemberRegistry,
    crdt_snapshot: &[u8],
    dropbox_shared_folder_id: Option<String>,
    arti_keys: Option<&EnrolledArtiKeys>,
) -> Result<()> {
    bootstrap_joined_worksite(
        db.conn(),
        worksite_id,
        mode,
        epoch,
        epoch_id,
        epoch_key,
        registry,
        crdt_snapshot,
        dropbox_shared_folder_id,
        arti_keys,
    )?;
    db.set_merge_snapshot(None);
    Ok(())
}

/// Refuses keys that do not match what the registry enrolled for this device, and refuses to
/// mint replacements for an enrolled key that was not handed over.
fn check_enrolled_arti_keys(
    conn: &Connection,
    mode: SyncMode,
    registry: &MemberRegistry,
    arti_keys: Option<&EnrolledArtiKeys>,
) -> Result<()> {
    if mode != SyncMode::DirectArti {
        return Ok(());
    }
    let Some(enrolled) = load_device_identity(conn)?
        .and_then(|identity| registry.active_peer(&identity.device_id).cloned())
        .and_then(|peer| peer.arti_client_auth_public_key)
    else {
        return Ok(());
    };
    let supplied = arti_keys.map(|keys| {
        x25519_dalek::PublicKey::from(&x25519_dalek::StaticSecret::from(
            *keys.client_auth_secret_key,
        ))
        .to_bytes()
    });
    if supplied != Some(enrolled) {
        return Err(Error::coded(
            "sync_arti_key_mismatch",
            "The Arti client key enrolled for this device was not supplied.",
        ));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn bootstrap_in_transaction(
    conn: &Connection,
    worksite_id: &str,
    mode: SyncMode,
    epoch: u64,
    epoch_id: [u8; 32],
    epoch_key: &EpochKey,
    registry: &MemberRegistry,
    crdt_snapshot: &[u8],
    dropbox_shared_folder_id: Option<String>,
    arti_keys: Option<&EnrolledArtiKeys>,
    replace: bool,
) -> Result<()> {
    if !mode.is_enabled() {
        return Err(Error::coded(
            "sync_invalid_mode",
            "Cannot join a Worksite with sync mode 'off'.",
        ));
    }
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM worksites WHERE id = ?1",
            params![worksite_id],
            |r| r.get(0),
        )
        .optional()?;
    if exists.is_some() && !replace {
        return Err(Error::coded(
            "sync_worksite_exists",
            "This Worksite already exists on this device.",
        ));
    }
    check_enrolled_arti_keys(conn, mode, registry, arti_keys)?;
    let crdt = WorksiteCrdt::from_bytes(crdt_snapshot)?;
    let canonical = canonicalize(&crdt.extract_raw_state()?);

    // Ensure the worksites row exists before projecting into it.
    conn.execute(
        "INSERT INTO worksites (id, name, committee_goal) VALUES (?1, ?2, ?3) ON CONFLICT(id) DO NOTHING",
        params![worksite_id, canonical.name, canonical.committee_goal],
    )?;
    if !foreign_ids(conn, worksite_id, &canonical)?.is_empty() {
        return Err(Error::coded(
            "sync_id_collision",
            "This Worksite reuses ids that another Worksite on this device already holds.",
        ));
    }
    project_to_sqlite(conn, worksite_id, &canonical)?;

    let mut key_store = EpochKeyStore::default();
    key_store.epochs.insert(
        epoch,
        StoredEpochEntry {
            epoch_id,
            epoch_key: Zeroizing::new(*epoch_key.as_bytes()),
            registry: registry.clone(),
            parents: Vec::new(),
        },
    );
    let epoch_keys_blob = key_store.encode()?;
    let registry_blob = postcard::to_allocvec(registry)
        .map_err(|e| Error::Message(format!("Failed to encode member_registry: {e}")))?;
    let full_crdt = crdt.export_full_snapshot()?;

    let arti = mode == SyncMode::DirectArti;
    let arti_hs_nickname = arti.then(generate_opaque_hs_nickname).transpose()?;
    let arti_onion_sk = match arti_keys.and_then(|keys| keys.onion_secret_key.clone()) {
        Some(key) => Some(key),
        None => arti.then(random_32).transpose()?,
    };
    let arti_client_auth_sk = match arti_keys {
        Some(keys) => Some(keys.client_auth_secret_key.clone()),
        None => arti.then(random_32).transpose()?,
    };

    reset_worksite_sync_rows(conn, worksite_id)?;
    conn.execute(
        "INSERT INTO sync_worksite_state ( \
           worksite_id, sync_mode, lifecycle_state, crdt_doc_blob, current_epoch, \
           current_epoch_id, epoch_keys_blob, member_registry_blob, \
           dropbox_shared_folder_id, arti_hs_nickname, arti_onion_secret_key, \
           arti_client_auth_secret_key, enrollment_id \
         ) VALUES (?1, ?2, 'active', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            worksite_id,
            mode.as_str(),
            full_crdt,
            epoch as i64,
            epoch_id.as_slice(),
            epoch_keys_blob.as_slice(),
            registry_blob,
            dropbox_shared_folder_id,
            arti_hs_nickname,
            arti_onion_sk.as_ref().map(|k| k.as_slice()),
            arti_client_auth_sk.as_ref().map(|k| k.as_slice()),
            new_enrollment_id()?.as_slice(),
        ],
    )?;

    Ok(())
}

mod legacy_v29 {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    #[derive(Deserialize)]
    pub struct PeerRecord {
        pub device_id: String,
        pub ed25519_public_key: [u8; 32],
        pub x25519_public_key: [u8; 32],
        pub dropbox_account_id: Option<String>,
        pub arti_onion_address: Option<String>,
        pub arti_client_auth_public_key: Option<[u8; 32]>,
    }

    #[derive(Deserialize)]
    pub struct MemberRegistry {
        pub active_peers: BTreeMap<String, PeerRecord>,
        pub revoked_device_ids: BTreeSet<String>,
        pub cutoffs: BTreeMap<String, Vec<u8>>,
    }

    #[derive(Deserialize)]
    pub struct EpochStore {
        pub epochs: BTreeMap<u64, StoredEpochEntry>,
    }

    #[derive(Deserialize)]
    pub struct StoredEpochEntry {
        pub epoch_id: [u8; 32],
        #[serde(with = "crate::sync::capture::zeroizing_key")]
        pub epoch_key: Zeroizing<[u8; 32]>,
        pub registry: MemberRegistry,
        pub parents: Vec<[u8; 32]>,
    }

    impl MemberRegistry {
        pub fn into_current(self) -> crate::sync::crypto::MemberRegistry {
            let active_peers = self
                .active_peers
                .into_iter()
                .map(|(id, peer)| {
                    (
                        id,
                        PeerRecordCurrent {
                            device_id: peer.device_id,
                            device_name: String::new(),
                            ed25519_public_key: peer.ed25519_public_key,
                            x25519_public_key: peer.x25519_public_key,
                            dropbox_account_id: peer.dropbox_account_id,
                            arti_onion_address: peer.arti_onion_address,
                            arti_client_auth_public_key: peer.arti_client_auth_public_key,
                        },
                    )
                })
                .collect();
            crate::sync::crypto::MemberRegistry {
                active_peers,
                revoked_device_ids: self.revoked_device_ids,
                cutoffs: self.cutoffs,
                revoked_peer_names: BTreeMap::new(),
            }
        }
    }

    use crate::sync::crypto::PeerRecord as PeerRecordCurrent;
}

/// Re-encodes any non-empty v29 serialized member registry (and epoch key store) in the
/// v30 shape with empty device names and an empty revoked-peer-name map.
pub(crate) fn migrate_v29_registry_blobs(conn: &Connection) -> Result<()> {
    let rows: Vec<(String, Vec<u8>, Zeroizing<Vec<u8>>)> = conn
        .prepare(
            "SELECT worksite_id, member_registry_blob, epoch_keys_blob FROM sync_worksite_state",
        )?
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get::<_, Vec<u8>>(2).map(Zeroizing::new)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    for (worksite_id, registry_blob, epoch_blob) in rows {
        let mut new_registry_blob = registry_blob.clone();
        if !registry_blob.is_empty() {
            let legacy: legacy_v29::MemberRegistry = postcard::from_bytes(&registry_blob)
                .map_err(|e| Error::Message(format!("Corrupt v29 member_registry_blob: {e}")))?;
            new_registry_blob = encode_registry(&legacy.into_current())?;
        }
        let mut new_epoch_blob = epoch_blob.clone();
        if !epoch_blob.is_empty() {
            if let Ok(legacy) = postcard::from_bytes::<legacy_v29::EpochStore>(&epoch_blob) {
                let mut current = EpochKeyStore::default();
                for (epoch, entry) in legacy.epochs {
                    current.epochs.insert(
                        epoch,
                        StoredEpochEntry {
                            epoch_id: entry.epoch_id,
                            epoch_key: entry.epoch_key,
                            registry: entry.registry.into_current(),
                            parents: entry.parents,
                        },
                    );
                }
                new_epoch_blob = Zeroizing::new(current.encode()?.as_slice().to_vec());
            }
        }
        conn.execute(
            "UPDATE sync_worksite_state SET member_registry_blob = ?2, epoch_keys_blob = ?3 WHERE worksite_id = ?1",
            params![
                worksite_id,
                new_registry_blob,
                new_epoch_blob.as_slice()
            ],
        )?;
    }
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

fn load_key_store(conn: &Connection, worksite_id: &str) -> Result<EpochKeyStore> {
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

/// Renames the local device identity and refreshes its name in every active synced registry.
pub fn rename_device_on_db(db: &Db, raw_name: &str) -> Result<()> {
    let name = sanitize_device_name(raw_name);
    if name.is_empty() {
        return Err(Error::coded(
            "sync_invalid_device_name",
            "Enter a device name.",
        ));
    }
    crate::sync::crypto::validate_device_name(&name)?;
    atomically(db.conn(), |conn| {
        let identity = load_or_create_device_identity(conn)?;
        conn.execute(
            "UPDATE sync_device_identity SET device_name = ?1 WHERE id = 1",
            params![name],
        )?;
        let worksites: Vec<String> = conn
            .prepare("SELECT worksite_id FROM sync_worksite_state WHERE sync_mode != 'off'")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for worksite_id in worksites {
            let Ok((epoch, _, _, mut registry)) = load_current_epoch_material(conn, &worksite_id)
            else {
                continue;
            };
            let Some(peer) = registry.active_peers.get_mut(&identity.device_id) else {
                continue;
            };
            if peer.device_name == name {
                continue;
            }
            peer.device_name = name.clone();
            let encoded_registry = encode_registry(&registry)?;
            let mut store = load_key_store(conn, &worksite_id)?;
            if let Some(entry) = store.epochs.get_mut(&epoch) {
                entry.registry = registry;
            }
            conn.execute(
                "UPDATE sync_worksite_state SET epoch_keys_blob = ?1, member_registry_blob = ?2 WHERE worksite_id = ?3",
                params![store.encode()?.as_slice(), encoded_registry, worksite_id],
            )?;
        }
        Ok(())
    })
}

fn encode_registry(registry: &MemberRegistry) -> Result<Vec<u8>> {
    postcard::to_allocvec(registry)
        .map_err(|e| Error::Message(format!("Failed to encode member_registry: {e}")))
}

/// What a joiner needs out of band. The secret never travels over the shared transport.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Invite {
    pub mode: SyncMode,
    pub endpoint: Option<String>,
    pub worksite_name: String,
    pub inviter_name: String,
    pub epoch: u64,
    pub submit_by: i64,
    pub invite_id: [u8; 16],
    #[serde(with = "ticket_secret")]
    pub bootstrap_secret: BootstrapSecret,
    pub worksite_tag: [u8; 16],
    pub inviter_ed25519_pk: [u8; 32],
}

fn require_active(conn: &Connection, worksite_id: &str) -> Result<()> {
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

/// Records a single-use invite, with this device's signed list of who may approve it.
pub fn create_join_invite(conn: &Connection, worksite_id: &str) -> Result<Invite> {
    atomically(conn, |conn| {
        require_active(conn, worksite_id)?;
        let identity = load_device_identity(conn)?
            .ok_or_else(|| Error::Message("Missing sync_device_identity.".to_owned()))?;
        let (epoch, _, epoch_key, registry) = load_current_epoch_material(conn, worksite_id)?;
        let (mode, _) = crate::sync::lifecycle::worksite_sync_status(conn, worksite_id)?;
        let endpoint = if mode == SyncMode::DirectArti {
            registry
                .active_peer(&identity.device_id)
                .and_then(|peer| peer.arti_onion_address.clone())
        } else {
            folder(conn, worksite_id)?
        };
        let bootstrap_secret = BootstrapSecret::generate()?;
        let worksite_tag = epoch_key.worksite_tag();
        let delegation = InviterDelegation::sign(
            worksite_id,
            worksite_tag,
            &bootstrap_secret,
            &registry,
            &identity,
        )?;
        let mut invite_id = [0u8; 16];
        getrandom::fill(&mut invite_id)
            .map_err(|e| Error::Message(format!("OS randomness unavailable: {e}")))?;
        let worksite_name: String = conn
            .query_row(
                "SELECT name FROM worksites WHERE id = ?1",
                params![worksite_id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_default();
        let inviter_name = sanitize_or_default_device_name(&identity.device_name);
        conn.execute(
            "INSERT INTO sync_pending_invites \
               (worksite_id, invite_id, bootstrap_secret, delegation) VALUES (?1, ?2, ?3, ?4)",
            params![
                worksite_id,
                invite_id.as_slice(),
                bootstrap_secret.as_bytes().as_slice(),
                postcard::to_allocvec(&delegation)
                    .map_err(|e| Error::Message(format!("Failed to encode delegation: {e}")))?,
            ],
        )?;
        let created:i64=conn.query_row("SELECT unixepoch(created_at) FROM sync_pending_invites WHERE worksite_id=?1 AND invite_id=?2",params![worksite_id,invite_id.as_slice()],|r|r.get(0))?;
        let invite = Invite {
            mode,
            endpoint,
            worksite_name,
            inviter_name,
            epoch,
            submit_by: created
                + if mode == SyncMode::DirectArti {
                    1800
                } else {
                    172800
                },
            invite_id,
            bootstrap_secret,
            worksite_tag,
            inviter_ed25519_pk: identity.ed25519_public_key(),
        };
        let ticket_text = invite.encode()?;
        conn.execute(
            "UPDATE sync_pending_invites SET ticket_text = ?3 WHERE worksite_id = ?1 AND invite_id = ?2",
            params![worksite_id, invite_id.as_slice(), ticket_text.as_str()],
        )?;
        Ok(invite)
    })
}

/// Approves a join: enrolls the joiner and burns the invite in one transaction, so the same
/// secret never admits a second device.
pub fn approve_join_request(
    conn: &Connection,
    worksite_id: &str,
    invite_id: [u8; 16],
    request: &JoinRequest,
) -> Result<JoinApproval> {
    atomically(conn, |conn| {
        require_active(conn, worksite_id)?;
        let row = conn
            .query_row(
                "SELECT bootstrap_secret, delegation FROM sync_pending_invites \
                 WHERE worksite_id = ?1 AND invite_id = ?2",
                params![worksite_id, invite_id.as_slice()],
                |r| {
                    let secret = r.get::<_, Vec<u8>>(0).map(Zeroizing::new)?;
                    Ok((secret, r.get::<_, Vec<u8>>(1)?))
                },
            )
            .optional()?;
        let Some((secret_bytes, delegation_bytes)) = row else {
            return Err(Error::coded(
                "sync_invite_unknown",
                "This invite was already used or does not exist.",
            ));
        };
        let secret = BootstrapSecret::from_bytes(
            secret_bytes
                .as_slice()
                .try_into()
                .map_err(|_| Error::Message("Invalid bootstrap_secret length.".to_owned()))?,
        );
        let delegation: InviterDelegation = postcard::from_bytes(&delegation_bytes)
            .map_err(|e| Error::Message(format!("Corrupt delegation: {e}")))?;
        let identity = load_device_identity(conn)?
            .ok_or_else(|| Error::Message("Missing sync_device_identity.".to_owned()))?;
        let (_, _, epoch_key, mut registry) = load_current_epoch_material(conn, worksite_id)?;
        request.verify(&epoch_key.worksite_tag(), &secret)?;
        registry.add_peer(request.peer_record())?;
        let key = EpochKey::generate()?;
        rotate(
            conn,
            worksite_id,
            &registry,
            &[],
            folder(conn, worksite_id)?,
            &key,
        )?;
        let (epoch, epoch_id, epoch_key, _) = load_current_epoch_material(conn, worksite_id)?;
        let snapshot = load_crdt(conn, worksite_id)?.export_shallow_bootstrap_snapshot()?;
        let approval = JoinApproval::approve(
            request,
            worksite_id,
            epoch,
            epoch_id,
            &epoch_key,
            &secret,
            &identity,
            &delegation,
            &registry,
            snapshot,
        )?;
        // Persist the exact signed bytes before burning the single-use secret.
        conn.execute(
            "INSERT INTO sync_pending_approvals
               (worksite_id, invite_id, invite_folder, dropbox_target, approval_bytes)
             SELECT worksite_id, invite_id, COALESCE(invite_folder, ?3), dropbox_target, ?4
             FROM sync_pending_invites WHERE worksite_id=?1 AND invite_id=?2",
            params![
                worksite_id,
                invite_id,
                folder(conn, worksite_id)?,
                approval.encode()?
            ],
        )?;
        if request.arti_onion_address.is_some() {
            conn.execute("UPDATE sync_pending_approvals SET direct_request_hash=?3,direct_auth_public=?4 WHERE worksite_id=?1 AND invite_id=?2",params![worksite_id,invite_id,blake3::hash(&request.encode()?).as_bytes(),direct::auth_public(&ticket_access(secret.as_bytes()))])?;
        }
        record_seen(
            conn,
            worksite_id,
            blake3::hash(&approval.payload.encrypted_snapshot).as_bytes(),
        )?;
        conn.execute(
            "DELETE FROM sync_pending_invites WHERE worksite_id = ?1 AND invite_id = ?2",
            params![worksite_id, invite_id.as_slice()],
        )?;
        Ok(approval)
    })
}

/// Emits an explicit semantic CRDT mutation inside the caller's SQLite transaction when sync
/// is active for `worksite_id`, sealing the incremental delta and inserting it into `sync_outbox`.
///
/// Fast-path no-op (`Ok(None)`) for local-only, disconnected and revoked Worksites. Relinking preserves queued edits.
pub fn capture_worksite_mutation<F>(
    conn: &Connection,
    worksite_id: &str,
    mutate: F,
) -> Result<Option<[u8; 32]>>
where
    F: FnOnce(&WorksiteCrdt) -> Result<()>,
{
    if conn.is_autocommit() {
        return Err(Error::coded(
            "sync_transaction_required",
            "Worksite sync capture must run inside the mutation's transaction.",
        ));
    }
    struct ActiveCaptureState {
        mode_str: String,
        lifecycle_str: String,
        crdt_blob: Vec<u8>,
        epoch_i64: i64,
        epoch_id_vec: Vec<u8>,
        epoch_keys_vec: Zeroizing<Vec<u8>>,
        enrollment_id: Vec<u8>,
    }
    let state: Option<ActiveCaptureState> = conn
        .query_row(
            "SELECT sync_mode, lifecycle_state, crdt_doc_blob, current_epoch, \
                    current_epoch_id, epoch_keys_blob, enrollment_id \
             FROM sync_worksite_state WHERE worksite_id = ?1",
            params![worksite_id],
            |r| {
                Ok(ActiveCaptureState {
                    mode_str: r.get(0)?,
                    lifecycle_str: r.get(1)?,
                    crdt_blob: r.get(2)?,
                    epoch_i64: r.get(3)?,
                    epoch_id_vec: r.get(4)?,
                    epoch_keys_vec: r.get::<_, Vec<u8>>(5).map(Zeroizing::new)?,
                    enrollment_id: r.get(6)?,
                })
            },
        )
        .optional()?;

    let Some(ActiveCaptureState {
        mode_str,
        lifecycle_str,
        crdt_blob,
        epoch_i64,
        epoch_id_vec,
        epoch_keys_vec,
        enrollment_id,
    }) = state
    else {
        return Ok(None);
    };
    let Some(mode) = SyncMode::parse(&mode_str) else {
        return Ok(None);
    };
    guard_edits(LifecycleState::parse(&lifecycle_str))?;
    if !mode.is_enabled()
        || !matches!(
            LifecycleState::parse(&lifecycle_str),
            Some(LifecycleState::Active | LifecycleState::NeedsRelink)
        )
    {
        return Ok(None);
    }

    let epoch = u64::try_from(epoch_i64)
        .map_err(|_| Error::Message("Invalid negative sync epoch.".to_owned()))?;
    let epoch_id: [u8; 32] = epoch_id_vec
        .as_slice()
        .try_into()
        .map_err(|_| Error::Message("Invalid current_epoch_id length.".to_owned()))?;
    let key_store = EpochKeyStore::decode(&epoch_keys_vec)?;
    let entry = key_store
        .epochs
        .get(&epoch)
        .ok_or_else(|| Error::Message(format!("Missing epoch_key for epoch {epoch}.")))?;
    let epoch_key = EpochKey::from_bytes(*entry.epoch_key);
    let identity = load_device_identity(conn)?.ok_or_else(|| {
        Error::Message("Missing sync_device_identity for active sync.".to_owned())
    })?;

    let crdt = WorksiteCrdt::from_bytes_with_peer_id(
        &crdt_blob,
        stable_peer_id(&identity.device_id, worksite_id, &enrollment_id),
    )?;
    let before_vv = crdt.oplog_vv();
    let before_parents = crdt.parents();
    mutate(&crdt)?;
    let chunks = crdt.export_delta_chunks(&before_vv, before_parents, MAX_DELTA_CRDT_BYTES)?;
    if chunks.is_empty() {
        return Ok(None);
    }

    let mut last = None;
    for chunk in chunks {
        let (_, serialized, envelope_id) = DataEnvelope::seal(
            DataEnvelopeKind::Delta,
            epoch,
            epoch_id,
            &epoch_key,
            &identity,
            worksite_id,
            chunk.parents,
            chunk.bytes,
        )?;
        conn.execute(
            "INSERT OR REPLACE INTO sync_outbox \
               (envelope_id, worksite_id, envelope_bytes, pending_transports) \
             VALUES (?1, ?2, ?3, ?4)",
            params![
                envelope_id.as_slice(),
                worksite_id,
                serialized,
                pending_transports_json(mode),
            ],
        )?;
        record_seen(conn, worksite_id, &envelope_id)?;
        last = Some(envelope_id);
    }

    conn.execute(
        "UPDATE sync_worksite_state SET crdt_doc_blob = ?1 WHERE worksite_id = ?2",
        params![crdt.export_full_snapshot()?, worksite_id],
    )?;

    Ok(last)
}

/// CRDT bytes per delta, leaving room under the envelope cap for parents and the signature.
const MAX_DELTA_CRDT_BYTES: usize = 1536 * 1024;
/// Bounds on deltas held back until what they follow arrives. An epoch is read from an
/// unverified header, so one too far ahead is refused rather than held forever.
const MAX_EPOCHS_AHEAD: u64 = 16;
const MAX_PENDING_ENVELOPES: i64 = 1024;
const MAX_PENDING_BYTES: i64 = 32 * 1024 * 1024;

/// Keeps a delta that cannot apply yet. It is not marked seen. When the buffer is full the
/// delta is refused, so the transport keeps it and offers it again.
fn hold_envelope(
    conn: &Connection,
    worksite_id: &str,
    envelope_id: [u8; 32],
    epoch: u64,
    serialized: &[u8],
) -> Result<ApplyDataOutcome> {
    let held: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sync_pending_envelopes WHERE worksite_id = ?1 AND envelope_id = ?2",
            params![worksite_id, envelope_id.as_slice()],
            |r| r.get(0),
        )
        .optional()?;
    if held.is_none() {
        let (count, bytes): (i64, i64) = conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(LENGTH(envelope_bytes)), 0) \
             FROM sync_pending_envelopes WHERE worksite_id = ?1",
            params![worksite_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if count >= MAX_PENDING_ENVELOPES || bytes + serialized.len() as i64 > MAX_PENDING_BYTES {
            return Err(Error::coded(
                "sync_pending_full",
                "Too many changes are waiting for earlier ones.",
            ));
        }
        conn.execute(
            "INSERT INTO sync_pending_envelopes (worksite_id, envelope_id, epoch, envelope_bytes) \
             VALUES (?1, ?2, ?3, ?4)",
            params![
                worksite_id,
                envelope_id.as_slice(),
                i64::try_from(epoch).unwrap_or(i64::MAX),
                serialized
            ],
        )?;
    }
    Ok(ApplyDataOutcome::Deferred { envelope_id })
}

fn drop_held(conn: &Connection, worksite_id: &str, envelope_id: &[u8]) -> Result<()> {
    conn.execute(
        "DELETE FROM sync_pending_envelopes WHERE worksite_id = ?1 AND envelope_id = ?2",
        params![worksite_id, envelope_id],
    )?;
    Ok(())
}

/// Errors that mean the envelope itself can never be accepted.
fn rejects_envelope(error: &Error) -> bool {
    matches!(
        error.code(),
        Some(
            "sync_malformed_envelope"
                | "sync_invalid_signature"
                | "sync_unauthorized_author"
                | "sync_decrypt_failed"
                | "sync_epoch_mismatch"
                | "sync_worksite_mismatch"
                | "sync_zip_bomb"
                | "sync_payload_too_large"
                | "sync_unsupported_schema_version"
                | "sync_unexpected_snapshot"
        )
    )
}

/// Retries held deltas until a pass applies none. Those that turn out to be unacceptable,
/// such as from a revoked device or an epoch this device never held, are dropped.
fn drain_pending(conn: &Connection, worksite_id: &str) -> Result<()> {
    loop {
        let (current, _, _, _) = load_current_epoch_material(conn, worksite_id)?;
        let held: Vec<(Vec<u8>, i64, Vec<u8>)> = conn
            .prepare(
                "SELECT envelope_id, epoch, envelope_bytes FROM sync_pending_envelopes \
                 WHERE worksite_id = ?1 ORDER BY epoch, rowid",
            )?
            .query_map(params![worksite_id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .collect::<std::result::Result<_, _>>()?;
        let mut progressed = false;
        for (envelope_id, epoch, bytes) in held {
            if epoch <= current as i64 {
                match atomically(conn, |conn| apply_one(conn, worksite_id, &bytes)) {
                    Ok(ApplyDataOutcome::Deferred { .. }) => {}
                    Ok(_) => {
                        drop_held(conn, worksite_id, &envelope_id)?;
                        progressed = true;
                    }
                    Err(error) if rejects_envelope(&error) => {
                        drop_held(conn, worksite_id, &envelope_id)?;
                    }
                    // Kept: a held delta must never undo the apply that triggered this retry.
                    Err(_) => {}
                }
            }
        }
        if !progressed {
            return Ok(());
        }
    }
}

/// Verifies, decrypts, imports, canonicalizes, and atomically projects a remote `DataEnvelope`
/// onto `worksite_id` inside the caller's SQLite transaction, then retries any held deltas.
///
/// A delta from a later epoch, or one that follows operations not yet received, is held and
/// reported as `Deferred`. Nothing is marked seen until it has been projected.
pub fn apply_remote_data_envelope(
    conn: &Connection,
    worksite_id: &str,
    serialized: &[u8],
) -> Result<ApplyDataOutcome> {
    atomically(conn, |conn| {
        let outcome = apply_one(conn, worksite_id, serialized)?;
        if matches!(
            outcome,
            ApplyDataOutcome::AppliedIncremental { .. } | ApplyDataOutcome::AppliedFull { .. }
        ) {
            drain_pending(conn, worksite_id)?;
        }
        Ok(outcome)
    })
}

/// Opens a delta a rotation overtook. Its epoch's key must still be held, under the same
/// `epoch_id` (a branch this device never adopted stays unreadable), and its author must have
/// been a member then and not have been revoked since.
fn open_earlier(
    conn: &Connection,
    worksite_id: &str,
    serialized: &[u8],
    claimed: &DataEnvelopeHeader,
    current: &MemberRegistry,
) -> Result<(DataEnvelopeHeader, InnerBody, [u8; 32])> {
    let store = load_key_store(conn, worksite_id)?;
    let entry = store
        .epochs
        .get(&claimed.epoch)
        .filter(|entry| entry.epoch_id == claimed.epoch_id)
        .ok_or_else(|| {
            Error::coded(
                "sync_epoch_mismatch",
                "DataEnvelope belongs to an epoch this device does not hold.",
            )
        })?;
    let opened = DataEnvelope::open(
        serialized,
        worksite_id,
        claimed.epoch,
        &entry.epoch_id,
        &EpochKey::from_bytes(*entry.epoch_key),
        &entry.registry,
    )?;
    if current.active_peer(&opened.1.author_device_id).is_none() {
        let cutoff = current
            .cutoffs
            .get(&opened.1.author_device_id)
            .and_then(|v| VersionVector::decode(v).ok());
        let meta = loro::LoroDoc::decode_import_blob_meta(&opened.1.crdt_bytes, true).ok();
        if !cutoff
            .zip(meta)
            .is_some_and(|(vv, m)| covers_vv(&vv, &m.partial_end_vv))
        {
            return Err(Error::coded(
                "sync_unauthorized_author",
                "Delta exceeds the revocation cutoff.",
            ));
        }
    }
    Ok(opened)
}

fn apply_one(conn: &Connection, worksite_id: &str, serialized: &[u8]) -> Result<ApplyDataOutcome> {
    if serialized.len() > DataEnvelopeKind::Delta.max_serialized_bytes() {
        return Err(Error::coded(
            "sync_payload_too_large",
            "Delta envelope exceeds the size limit.",
        ));
    }
    let envelope_id = *blake3::hash(serialized).as_bytes();
    let seen: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sync_envelopes_seen WHERE worksite_id = ?1 AND envelope_id = ?2",
            params![worksite_id, envelope_id.as_slice()],
            |r| r.get(0),
        )
        .optional()?;
    if seen.is_some() {
        return Ok(ApplyDataOutcome::Duplicate);
    }

    let (lifecycle_str, crdt_blob): (String, Vec<u8>) = conn.query_row(
        "SELECT lifecycle_state, crdt_doc_blob FROM sync_worksite_state WHERE worksite_id = ?1",
        params![worksite_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if LifecycleState::parse(&lifecycle_str) != Some(LifecycleState::Active) {
        return Err(Error::coded(
            "sync_worksite_not_active",
            "Cannot apply remote deltas while Worksite sync is not active.",
        ));
    }

    let (epoch, epoch_id, epoch_key, registry) = load_current_epoch_material(conn, worksite_id)?;
    // Its key has not arrived yet, so it can only be held unread.
    let claimed = DataEnvelope::decode(serialized)?.header;
    if claimed.epoch > epoch
        && claimed.epoch - epoch <= MAX_EPOCHS_AHEAD
        && claimed.kind == DataEnvelopeKind::Delta
    {
        return hold_envelope(conn, worksite_id, envelope_id, claimed.epoch, serialized);
    }
    let (header, body, verified_id) = if claimed.epoch < epoch {
        open_earlier(conn, worksite_id, serialized, &claimed, &registry)?
    } else {
        DataEnvelope::open(
            serialized,
            worksite_id,
            epoch,
            &epoch_id,
            &epoch_key,
            &registry,
        )?
    };
    // Snapshots are only for joining and catching up.
    if header.kind != DataEnvelopeKind::Delta {
        return Err(Error::coded(
            "sync_unexpected_snapshot",
            "Only a delta can be applied as a delta.",
        ));
    }

    let crdt = WorksiteCrdt::from_bytes(&crdt_blob)?;
    if crdt.is_missing_any(&body.parents)? {
        return hold_envelope(conn, worksite_id, envelope_id, header.epoch, serialized);
    }
    let imported = crdt.import_delta(&body.crdt_bytes)?;
    if imported.pending {
        return hold_envelope(conn, worksite_id, envelope_id, header.epoch, serialized);
    }

    let mut outcome = None;
    if let Some(worker_ids) = imported.touched_workers {
        let workers: Vec<_> = worker_ids
            .iter()
            .filter_map(|id| crdt.extract_raw_worker(id))
            .collect();
        if project_workers_incremental(conn, worksite_id, &workers, &crdt.answer_merges())? {
            outcome = Some(ApplyDataOutcome::AppliedIncremental {
                envelope_id: verified_id,
                workers_updated: workers.len(),
            });
        }
    }
    let outcome = match outcome {
        Some(outcome) => outcome,
        None => {
            let raw = crdt.extract_raw_state()?;
            project_to_sqlite(conn, worksite_id, &canonicalize(&raw))?;
            ApplyDataOutcome::AppliedFull {
                envelope_id: verified_id,
            }
        }
    };

    let updated_crdt = crdt.export_full_snapshot()?;
    conn.execute(
        "UPDATE sync_worksite_state SET crdt_doc_blob = ?1 WHERE worksite_id = ?2",
        params![updated_crdt, worksite_id],
    )?;
    conn.execute(
        "INSERT INTO sync_envelopes_seen (worksite_id, envelope_id, delta_for_gc) VALUES (?1, ?2, 1)",
        params![worksite_id, verified_id.as_slice()],
    )?;
    record_peer_activity(conn, worksite_id, &body.author_device_id)?;
    drop_held(conn, worksite_id, &verified_id)?;

    Ok(outcome)
}

/// Applies a remote `DataEnvelope` atomically via `Db::transaction` and invalidates any
/// in-memory `worker_merge` undo snapshot so a remote merge never collides with a stale undo.
pub fn apply_remote_data_envelope_on_db(
    db: &Db,
    worksite_id: &str,
    serialized: &[u8],
) -> Result<ApplyDataOutcome> {
    let tx = Transaction::new_unchecked(db.conn(), TransactionBehavior::Immediate)?;
    let outcome = apply_remote_data_envelope(&tx, worksite_id, serialized)?;
    tx.commit()?;
    if matches!(
        outcome,
        ApplyDataOutcome::AppliedIncremental { .. } | ApplyDataOutcome::AppliedFull { .. }
    ) {
        db.set_merge_snapshot(None);
    }
    Ok(outcome)
}

/// Applies a verified remote `KeyRotationEnvelope` to `worksite_id`, persisting the chain in
/// `sync_key_rotations`. The head only ever moves forward, by one of:
///
/// - a rotation of the current head;
/// - a second branch from the head's parent: conflicts halt the Worksite
///   (`peer_conflict_halted`), otherwise the elected device merges and the others wait;
/// - that merge, naming every branch it joins.
///
/// A branch that arrives after its fork was merged halts the Worksite if it conflicts or
/// carries a revocation the merge lacks.
pub fn apply_remote_key_rotation(
    conn: &Connection,
    worksite_id: &str,
    serialized: &[u8],
) -> Result<ApplyRotationOutcome> {
    atomically(conn, |conn| {
        let outcome = apply_rotation_in_transaction(conn, worksite_id, serialized, None)?;
        if matches!(
            outcome,
            ApplyRotationOutcome::Advanced { .. } | ApplyRotationOutcome::MergedConcurrent { .. }
        ) {
            drain_pending(conn, worksite_id)?;
        }
        Ok(outcome)
    })
}

/// [`apply_remote_key_rotation`] for the live `Db`.
pub fn apply_remote_key_rotation_on_db(
    db: &Db,
    worksite_id: &str,
    serialized: &[u8],
) -> Result<ApplyRotationOutcome> {
    apply_rotation_with_folder(db, worksite_id, serialized, None)
}

pub struct MergeFolder {
    pub key: EpochKey,
    pub folder: String,
}

/// Simulate the exact signed merge before allocating a Dropbox namespace.
/// Never expose an intermediate registry or hold a transaction across I/O.
pub fn preview_merge_accounts(
    conn: &Connection,
    ws: &str,
    bytes: &[u8],
) -> Result<Option<Vec<String>>> {
    let tx = conn.unchecked_transaction()?;
    let mut accounts = None;
    if let ApplyRotationOutcome::MergedConcurrent {
        merged_epoch_id, ..
    } = apply_remote_key_rotation(&tx, ws, bytes)?
    {
        let merge: Vec<u8> = tx.query_row(
            "SELECT envelope_bytes FROM sync_key_rotations WHERE worksite_id=?1 AND epoch_id=?2",
            params![ws, merged_epoch_id],
            |r| r.get(0),
        )?;
        if KeyRotationEnvelope::decode(&merge)?
            .payload
            .revoked_device_ids
            .len()
            > 1
        {
            let (_, _, _, registry) = load_current_epoch_material(&tx, ws)?;
            let me = device(&tx)?.device_id;
            accounts = Some(
                registry
                    .active_peers
                    .values()
                    .filter(|p| p.device_id != me)
                    .map(|p| {
                        p.dropbox_account_id.clone().ok_or_else(|| {
                            Error::coded("sync_missing_account", "Missing Dropbox account.")
                        })
                    })
                    .collect::<Result<Vec<_>>>()?,
            );
        }
    }
    tx.rollback()?;
    Ok(accounts)
}

pub fn apply_rotation_with_folder(
    db: &Db,
    worksite_id: &str,
    serialized: &[u8],
    reserved: Option<MergeFolder>,
) -> Result<ApplyRotationOutcome> {
    let outcome = atomically(db.conn(), |conn| {
        let old = folder(conn, worksite_id)?;
        let outcome = apply_rotation_in_transaction(conn, worksite_id, serialized, reserved)?;
        if matches!(
            outcome,
            ApplyRotationOutcome::Advanced { .. } | ApplyRotationOutcome::MergedConcurrent { .. }
        ) {
            drain_pending(conn, worksite_id)?;
        }
        if matches!(
            outcome,
            ApplyRotationOutcome::Advanced { .. } | ApplyRotationOutcome::MergedConcurrent { .. }
        ) && old.is_some()
            && old != folder(conn, worksite_id)?
        {
            queue_full_snapshot(conn, worksite_id)?;
        }
        Ok(outcome)
    })?;
    db.set_merge_snapshot(None);
    Ok(outcome)
}

struct RotationContext<'a> {
    reserved: Option<MergeFolder>,
    conn: &'a Connection,
    worksite_id: &'a str,
    identity: DeviceIdentity,
    mode: SyncMode,
    epoch: u64,
    store: EpochKeyStore,
}

/// One stored or incoming branch of a fork.
struct Branch {
    verified: VerifiedRotation,
    bytes: Vec<u8>,
}

fn lineage_error(epoch: u64, payload: &KeyRotationPayload) -> Error {
    if payload.prev_epoch > epoch {
        Error::coded(
            "sync_missing_prev_epoch",
            "An earlier rotation has not arrived yet.",
        )
    } else if payload.new_epoch < epoch {
        Error::coded("sync_stale_rotation", "This rotation is out of date.")
    } else {
        Error::coded(
            "sync_lineage_mismatch",
            "This rotation does not follow the current epoch.",
        )
    }
}

impl RotationContext<'_> {
    fn entry(&self, epoch: u64) -> Result<&StoredEpochEntry> {
        self.store.epochs.get(&epoch).ok_or_else(|| {
            Error::coded(
                "sync_missing_prev_epoch",
                "Previous epoch registry not found for KeyRotationEnvelope.",
            )
        })
    }

    /// The stored rotations that fork from `parent_id` at `parent_epoch`, in a stable order.
    fn branches(&self, parent_epoch: u64, parent_id: &[u8; 32]) -> Result<Vec<Branch>> {
        let registry = &self.entry(parent_epoch)?.registry;
        let mut statement = self.conn.prepare(
            "SELECT envelope_bytes FROM sync_key_rotations \
             WHERE worksite_id = ?1 AND epoch = ?2 AND prev_epoch_id = ?3 ORDER BY epoch_id",
        )?;
        let rows = statement
            .query_map(
                params![
                    self.worksite_id,
                    (parent_epoch + 1) as i64,
                    parent_id.as_slice()
                ],
                |r| r.get::<_, Vec<u8>>(0),
            )?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|bytes| {
                let verified =
                    KeyRotationEnvelope::verify_outer(&bytes, self.worksite_id, registry)?;
                Ok(Branch { verified, bytes })
            })
            .collect()
    }

    fn store_rotation(&self, verified: &VerifiedRotation, bytes: &[u8]) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO sync_key_rotations \
               (worksite_id, epoch, epoch_id, prev_epoch_id, envelope_bytes, previous_folder) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                self.worksite_id,
                verified.payload.new_epoch as i64,
                verified.epoch_id.as_slice(),
                verified.payload.prev_epoch_ids[0].as_slice(),
                bytes,
                folder(self.conn, self.worksite_id)?,
            ],
        )?;
        if verified.payload.signer_device_id != self.identity.device_id {
            record_peer_activity(
                self.conn,
                self.worksite_id,
                &verified.payload.signer_device_id,
            )?;
        }
        Ok(())
    }

    fn halt(&self, a: &str, b: &str, reason: &'static str) -> Result<ApplyRotationOutcome> {
        self.conn.execute(
            "UPDATE sync_worksite_state SET lifecycle_state = 'peer_conflict_halted' \
             WHERE worksite_id = ?1",
            params![self.worksite_id],
        )?;
        Ok(ApplyRotationOutcome::ConflictHalted {
            branch_a_signer: a.to_owned(),
            branch_b_signer: b.to_owned(),
            reason,
        })
    }

    /// The first conflicting pair among `branches`.
    fn conflict(branches: &[&KeyRotationPayload]) -> Option<(String, String, &'static str)> {
        branches.iter().enumerate().find_map(|(i, a)| {
            branches[i + 1..].iter().find_map(|b| {
                rotation_conflict(a, b).map(|reason| {
                    (
                        a.signer_device_id.clone(),
                        b.signer_device_id.clone(),
                        reason,
                    )
                })
            })
        })
    }

    /// Makes `opened` the head. Refuses to move it anywhere but forward.
    fn advance(&mut self, opened: &OpenedKeyRotation) -> Result<()> {
        let new_epoch = opened.payload.new_epoch;
        let registry = &opened.membership.member_registry;
        if self.mode == SyncMode::DirectArti {
            self.prune_direct_outbox(registry)?;
        }
        self.reseal_pending(opened)?;
        if let Some(next) = &opened.membership.dropbox_shared_folder_id {
            if folder(self.conn, self.worksite_id)?.as_ref() != Some(next) {
                // Deletion candidates belong to the namespace we just left.
                self.conn.execute(
                    "UPDATE sync_envelopes_seen SET delta_for_gc=0,
                    auxiliary_for_gc=0, latest_ack_author=NULL WHERE worksite_id=?1",
                    [self.worksite_id],
                )?;
            }
        }
        self.store.epochs.insert(
            new_epoch,
            StoredEpochEntry {
                epoch_id: opened.epoch_id,
                epoch_key: Zeroizing::new(*opened.new_epoch_key.as_bytes()),
                registry: registry.clone(),
                parents: opened.payload.prev_epoch_ids.clone(),
            },
        );
        let encoded_keys = self.store.encode()?;
        let changed = self.conn.execute(
            "UPDATE sync_worksite_state \
             SET current_epoch = ?1, current_epoch_id = ?2, \
                 epoch_keys_blob = ?3, member_registry_blob = ?4, \
                 dropbox_cursor = CASE WHEN ?5 IS NOT NULL AND ?5 IS NOT dropbox_shared_folder_id THEN NULL ELSE dropbox_cursor END, \
                 dropbox_shared_folder_id = COALESCE(?5, dropbox_shared_folder_id) \
             WHERE worksite_id = ?6 AND current_epoch < ?1",
            params![
                new_epoch as i64,
                opened.epoch_id.as_slice(),
                encoded_keys.as_slice(),
                encode_registry(registry)?,
                opened.membership.dropbox_shared_folder_id,
                self.worksite_id,
            ],
        )?;
        if changed != 1 {
            return Err(Error::coded(
                "sync_stale_rotation",
                "This rotation would move the Worksite backwards.",
            ));
        }
        self.epoch = new_epoch;
        Ok(())
    }

    /// A rotation of the current head.
    fn extend(&mut self, bytes: &[u8]) -> Result<ApplyRotationOutcome> {
        let outer = KeyRotationEnvelope::verify_outer(
            bytes,
            self.worksite_id,
            &self.entry(self.epoch)?.registry,
        )?;
        if outer
            .payload
            .revoked_device_ids
            .contains(&self.identity.device_id)
        {
            self.store_rotation(&outer, bytes)?;
            return self.self_revoked();
        }
        let opened = KeyRotationEnvelope::verify_and_open(
            bytes,
            self.worksite_id,
            &self.entry(self.epoch)?.registry,
            &self.identity,
        )?;
        self.store_rotation(
            &VerifiedRotation {
                epoch_id: opened.epoch_id,
                payload: opened.payload.clone(),
            },
            bytes,
        )?;
        self.advance(&opened)?;
        Ok(ApplyRotationOutcome::Advanced {
            new_epoch: opened.payload.new_epoch,
            epoch_id: opened.epoch_id,
        })
    }

    /// A second (or later) branch beside the head.
    fn sibling(&mut self, bytes: &[u8], parent_id: [u8; 32]) -> Result<ApplyRotationOutcome> {
        let parent_epoch = self.epoch - 1;
        let fork = self.entry(parent_epoch)?.registry.clone();
        let incoming = KeyRotationEnvelope::verify_outer(bytes, self.worksite_id, &fork)?;
        // Check the membership now when this device can read it.
        let addressed = incoming
            .payload
            .sealed_boxes
            .iter()
            .any(|b| b.recipient_device_id == self.identity.device_id);
        if addressed {
            KeyRotationEnvelope::verify_and_open(bytes, self.worksite_id, &fork, &self.identity)?;
        }
        self.store_rotation(&incoming, bytes)?;

        let branches = self.branches(parent_epoch, &parent_id)?;
        let payloads: Vec<&KeyRotationPayload> =
            branches.iter().map(|b| &b.verified.payload).collect();
        if let Some((a, b, reason)) = Self::conflict(&payloads) {
            return self.halt(&a, &b, reason);
        }
        if incoming
            .payload
            .revoked_device_ids
            .contains(&self.identity.device_id)
        {
            return self.self_revoked();
        }
        let Some(merger) = elected_merger(&fork, &payloads) else {
            return self.halt("", "", "no_eligible_merger");
        };
        if merger != self.identity.device_id {
            return Ok(ApplyRotationOutcome::ForkPending {
                merger_device_id: merger,
            });
        }
        self.merge(&fork, &branches)
    }

    /// Mints the merge of `branches` as the elected device.
    fn merge(
        &mut self,
        fork: &MemberRegistry,
        branches: &[Branch],
    ) -> Result<ApplyRotationOutcome> {
        let mut opened = branches
            .iter()
            .map(|branch| {
                KeyRotationEnvelope::verify_and_open(
                    &branch.bytes,
                    self.worksite_id,
                    fork,
                    &self.identity,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        opened.sort_by(|a, b| a.payload.signer_device_id.cmp(&b.payload.signer_device_id));
        let Ok(registry) = merged_registry(fork, &opened) else {
            return self.halt(
                &opened[0].payload.signer_device_id,
                &opened[1].payload.signer_device_id,
                "conflicting_enrollment",
            );
        };
        let payloads: Vec<&KeyRotationPayload> = opened.iter().map(|b| &b.payload).collect();
        let revoked = revoked_by_any(&payloads);
        let branch_epoch = opened[0].payload.new_epoch;
        let (key, folder) = match self.reserved.take() {
            Some(plan) => (plan.key, Some(plan.folder)),
            None => (EpochKey::generate()?, None),
        };
        let (_, bytes, _) = KeyRotationEnvelope::seal(
            self.worksite_id,
            branch_epoch,
            opened.iter().map(|b| b.epoch_id).collect(),
            branch_epoch + 1,
            &self.identity,
            &key,
            &registry,
            &revoked,
            Vec::new(),
            // Prefer a revocation folder over the original namespace of a concurrent join.
            folder.or_else(|| {
                opened
                    .iter()
                    .filter(|b| !b.payload.revoked_device_ids.is_empty())
                    .chain(opened.iter())
                    .find_map(|b| b.membership.dropbox_shared_folder_id.clone())
            }),
        )?;
        // Open our own merge as every other peer will, so it meets the same rules.
        let merged =
            KeyRotationEnvelope::verify_and_open(&bytes, self.worksite_id, fork, &self.identity)?;
        self.store_rotation(
            &VerifiedRotation {
                epoch_id: merged.epoch_id,
                payload: merged.payload.clone(),
            },
            &bytes,
        )?;
        self.advance(&merged)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO sync_outbox \
               (envelope_id, worksite_id, envelope_bytes, pending_transports) \
             VALUES (?1, ?2, ?3, ?4)",
            params![
                merged.epoch_id.as_slice(),
                self.worksite_id,
                bytes,
                pending_transports_json(self.mode),
            ],
        )?;
        Ok(ApplyRotationOutcome::MergedConcurrent {
            new_epoch: merged.payload.new_epoch,
            merged_epoch_id: merged.epoch_id,
            ordered_signers: opened
                .iter()
                .map(|b| b.payload.signer_device_id.clone())
                .collect(),
        })
    }

    /// Another device's merge of branches that include the head.
    fn accept_merge(&mut self, bytes: &[u8], parent_id: [u8; 32]) -> Result<ApplyRotationOutcome> {
        let parent_epoch = self.epoch - 1;
        let fork = self.entry(parent_epoch)?.registry.clone();
        let incoming = KeyRotationEnvelope::verify_outer(bytes, self.worksite_id, &fork)?;
        let branches = self.branches(parent_epoch, &parent_id)?;
        let (joined, omitted): (Vec<Branch>, Vec<Branch>) = branches.into_iter().partition(|b| {
            incoming
                .payload
                .prev_epoch_ids
                .contains(&b.verified.epoch_id)
        });
        if joined.len() != incoming.payload.prev_epoch_ids.len() {
            return Err(Error::coded(
                "sync_missing_prev_epoch",
                "A merged branch has not arrived yet.",
            ));
        }
        let payloads: Vec<&KeyRotationPayload> =
            joined.iter().map(|b| &b.verified.payload).collect();
        if let Some((a, b, reason)) = Self::conflict(&payloads) {
            self.store_rotation(&incoming, bytes)?;
            return self.halt(&a, &b, reason);
        }
        if elected_merger(&fork, &payloads).as_ref() != Some(&incoming.payload.signer_device_id) {
            return Err(Error::coded(
                "sync_unauthorized_signer",
                "Only the elected device may merge these branches.",
            ));
        }
        if incoming.payload.revoked_device_ids != revoked_by_any(&payloads) {
            return Err(Error::coded(
                "sync_invalid_registry",
                "A merge revokes exactly what its branches revoke.",
            ));
        }
        if incoming
            .payload
            .revoked_device_ids
            .contains(&self.identity.device_id)
        {
            self.store_rotation(&incoming, bytes)?;
            return self.self_revoked();
        }
        let merged =
            KeyRotationEnvelope::verify_and_open(bytes, self.worksite_id, &fork, &self.identity)?;
        // Additions made by the branches this device can read must survive the merge.
        for branch in &joined {
            let readable = branch
                .verified
                .payload
                .sealed_boxes
                .iter()
                .any(|b| b.recipient_device_id == self.identity.device_id);
            if !readable {
                continue;
            }
            let opened = KeyRotationEnvelope::verify_and_open(
                &branch.bytes,
                self.worksite_id,
                &fork,
                &self.identity,
            )?;
            opened.membership.member_registry.validate_successor(
                &merged.membership.member_registry,
                &merged
                    .payload
                    .revoked_device_ids
                    .iter()
                    .filter(|id| {
                        !opened
                            .membership
                            .member_registry
                            .revoked_device_ids
                            .contains(*id)
                    })
                    .cloned()
                    .collect::<Vec<_>>(),
            )?;
        }
        self.store_rotation(&incoming, bytes)?;
        self.advance(&merged)?;
        let head = &merged.membership.member_registry;
        for late in &omitted {
            if let Some(outcome) = self.judge_late(late, &fork, &payloads, head)? {
                return Ok(outcome);
            }
        }
        Ok(ApplyRotationOutcome::Advanced {
            new_epoch: merged.payload.new_epoch,
            epoch_id: merged.epoch_id,
        })
    }

    /// Halts for a branch left out of a merge if it conflicts, revokes someone still in, or
    /// enrolls someone the head does not have.
    fn judge_late(
        &self,
        late: &Branch,
        fork: &MemberRegistry,
        merged_branches: &[&KeyRotationPayload],
        head: &MemberRegistry,
    ) -> Result<Option<ApplyRotationOutcome>> {
        let payload = &late.verified.payload;
        for branch in merged_branches {
            if let Some(reason) = rotation_conflict(payload, branch) {
                return self
                    .halt(&payload.signer_device_id, &branch.signer_device_id, reason)
                    .map(Some);
            }
        }
        let revokes = payload
            .revoked_device_ids
            .iter()
            .any(|id| !head.revoked_device_ids.contains(id));
        // A device a branch enrolls is only visible to a recipient of that branch.
        let enrolls = payload.sealed_boxes.iter().any(|sealed| {
            let id = &sealed.recipient_device_id;
            !fork.active_peers.contains_key(id)
                && !head.active_peers.contains_key(id)
                && !head.revoked_device_ids.contains(id)
        });
        if revokes || enrolls {
            let reason = if revokes {
                "late_concurrent_revocation"
            } else {
                "late_concurrent_enrollment"
            };
            return self.halt(&payload.signer_device_id, "", reason).map(Some);
        }
        Ok(None)
    }

    /// A branch of a fork that the head already merged.
    fn late_sibling(&mut self, bytes: &[u8], parent_id: [u8; 32]) -> Result<ApplyRotationOutcome> {
        let parent_epoch = self.epoch - 2;
        let fork = self.entry(parent_epoch)?.registry.clone();
        let incoming = KeyRotationEnvelope::verify_outer(bytes, self.worksite_id, &fork)?;
        let head = self.entry(self.epoch)?;
        let head_registry = head.registry.clone();
        let merged_ids = head.parents.clone();
        let branches = self.branches(parent_epoch, &parent_id)?;
        let payloads: Vec<&KeyRotationPayload> = branches
            .iter()
            .filter(|b| merged_ids.contains(&b.verified.epoch_id))
            .map(|b| &b.verified.payload)
            .collect();
        self.store_rotation(&incoming, bytes)?;
        let late = Branch {
            verified: incoming,
            bytes: bytes.to_vec(),
        };
        Ok(self
            .judge_late(&late, &fork, &payloads, &head_registry)?
            .unwrap_or(ApplyRotationOutcome::Superseded))
    }

    /// The `prev_epoch_id` of a stored rotation.
    fn parent_of(&self, epoch_id: &[u8; 32]) -> Result<Option<[u8; 32]>> {
        let parent: Option<Vec<u8>> = self
            .conn
            .query_row(
                "SELECT prev_epoch_id FROM sync_key_rotations \
                 WHERE worksite_id = ?1 AND epoch_id = ?2",
                params![self.worksite_id, epoch_id.as_slice()],
                |r| r.get(0),
            )
            .optional()?;
        Ok(parent.and_then(|bytes| bytes.try_into().ok()))
    }
}

fn apply_rotation_in_transaction(
    conn: &Connection,
    worksite_id: &str,
    serialized: &[u8],
    reserved: Option<MergeFolder>,
) -> Result<ApplyRotationOutcome> {
    require_active(conn, worksite_id)?;
    let payload = KeyRotationEnvelope::decode(serialized)?.payload;
    let envelope_id = *blake3::hash(serialized).as_bytes();
    let already_stored: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sync_key_rotations WHERE worksite_id = ?1 AND epoch_id = ?2",
            params![worksite_id, envelope_id.as_slice()],
            |r| r.get(0),
        )
        .optional()?;
    if already_stored.is_some() {
        return Ok(ApplyRotationOutcome::Duplicate);
    }

    let (mode, _) = crate::sync::lifecycle::worksite_sync_status(conn, worksite_id)?;
    let (epoch, head_id, _, _) = load_current_epoch_material(conn, worksite_id)?;
    let mut context = RotationContext {
        reserved,
        conn,
        worksite_id,
        identity: load_device_identity(conn)?
            .ok_or_else(|| Error::Message("Missing sync_device_identity.".to_owned()))?,
        mode,
        epoch,
        store: load_key_store(conn, worksite_id)?,
    };
    let parents = context.entry(epoch)?.parents.clone();
    let prev = payload.prev_epoch_ids.as_slice();

    if payload.prev_epoch == epoch && prev == [head_id] {
        return context.extend(serialized);
    }
    match parents.as_slice() {
        // The head is one branch of its parent.
        [parent] => {
            if payload.prev_epoch == epoch && prev.len() > 1 && prev.contains(&head_id) {
                return context.accept_merge(serialized, *parent);
            }
            if payload.new_epoch == epoch && prev == [*parent] {
                return context.sibling(serialized, *parent);
            }
        }
        // The head merged a fork.
        [first, _, ..] => {
            if let Some(fork_id) = context.parent_of(first)? {
                if payload.new_epoch.checked_add(1) == Some(epoch) && prev == [fork_id] {
                    return context.late_sibling(serialized, fork_id);
                }
            }
        }
        [] => {}
    }
    Err(lineage_error(epoch, &payload))
}

/// Exports a zstd-compressed shallow snapshot strictly for **initial joiner bootstrap**
/// (never used for active-peer local compaction without `F_ack`).
pub fn export_joiner_bootstrap_snapshot(
    conn: &Connection,
    worksite_id: &str,
) -> Result<(Vec<u8>, Vec<u8>)> {
    let crdt_blob: Vec<u8> = conn.query_row(
        "SELECT crdt_doc_blob FROM sync_worksite_state WHERE worksite_id = ?1",
        params![worksite_id],
        |r| r.get(0),
    )?;
    let crdt = WorksiteCrdt::from_bytes(&crdt_blob)?;
    let shallow_raw = crdt.export_shallow_bootstrap_snapshot()?;
    let shallow_zstd = zstd::bulk::compress(&shallow_raw, 3)
        .map_err(|e| Error::Message(format!("Failed to zstd-compress shallow snapshot: {e}")))?;
    Ok((shallow_raw, shallow_zstd))
}

/// This device's signed, encrypted statement of the version it holds, for its peers.
pub fn seal_peer_ack(conn: &Connection, worksite_id: &str) -> Result<Vec<u8>> {
    require_active(conn, worksite_id)?;
    let identity = load_device_identity(conn)?
        .ok_or_else(|| Error::Message("Missing sync_device_identity.".to_owned()))?;
    let (epoch, epoch_id, epoch_key, _) = load_current_epoch_material(conn, worksite_id)?;
    let (_, serialized, _) = DataEnvelope::seal(
        DataEnvelopeKind::Ack,
        epoch,
        epoch_id,
        &epoch_key,
        &identity,
        worksite_id,
        Vec::new(),
        load_crdt(conn, worksite_id)?.oplog_vv().encode(),
    )?;
    Ok(serialized)
}

/// Records a peer's ack. Only an active peer can have signed it, an ack never lowers what
/// that peer already acknowledged, and it cannot claim more than this device holds.
pub fn apply_peer_ack(conn: &Connection, worksite_id: &str, serialized: &[u8]) -> Result<()> {
    if serialized.len() > DataEnvelopeKind::Ack.max_serialized_bytes() {
        return Err(Error::coded(
            "sync_payload_too_large",
            "Ack envelope exceeds the size limit.",
        ));
    }
    atomically(conn, |conn| {
        require_active(conn, worksite_id)?;
        let (epoch, epoch_id, epoch_key, registry) =
            load_current_epoch_material(conn, worksite_id)?;
        let (header, body, _) = DataEnvelope::open(
            serialized,
            worksite_id,
            epoch,
            &epoch_id,
            &epoch_key,
            &registry,
        )?;
        let claimed = (header.kind == DataEnvelopeKind::Ack)
            .then(|| VersionVector::decode(&body.crdt_bytes).ok())
            .flatten()
            .ok_or_else(|| Error::coded("sync_malformed_envelope", "Not a peer ack."))?;

        let blob: Vec<u8> = conn.query_row(
            "SELECT peer_ack_frontiers_blob FROM sync_worksite_state WHERE worksite_id = ?1",
            params![worksite_id],
            |r| r.get(0),
        )?;
        let mut acks = PeerAckFrontiers::decode(&blob)?;
        let mut held = match acks.vvs.get(&body.author_device_id) {
            Some(bytes) => VersionVector::decode(bytes)
                .map_err(|e| Error::Message(format!("Corrupt peer VersionVector: {e}")))?,
            None => VersionVector::default(),
        };
        let local = load_crdt(conn, worksite_id)?.oplog_vv();
        for (peer, &counter) in claimed.iter() {
            let Some(&ours) = local.get(peer) else {
                continue;
            };
            let counter = counter.min(ours).max(held.get(peer).copied().unwrap_or(0));
            held.insert(*peer, counter);
        }
        let id = blake3::hash(serialized);
        record_seen(conn, worksite_id, id.as_bytes())?;
        if covers_vv(&claimed, &held) {
            // Keep the newest useful ack per peer for replicas still catching up.
            conn.execute(
                "UPDATE sync_envelopes_seen SET auxiliary_for_gc=1, latest_ack_author=NULL
                WHERE worksite_id=?1 AND latest_ack_author=?2",
                params![worksite_id, body.author_device_id],
            )?;
            conn.execute(
                "UPDATE sync_envelopes_seen SET auxiliary_for_gc=0, latest_ack_author=?3
                WHERE worksite_id=?1 AND envelope_id=?2",
                params![worksite_id, id.as_bytes(), body.author_device_id],
            )?;
        } else {
            conn.execute(
                "UPDATE sync_envelopes_seen SET auxiliary_for_gc=1
                WHERE worksite_id=?1 AND envelope_id=?2 AND latest_ack_author IS NULL",
                params![worksite_id, id.as_bytes()],
            )?;
        }
        acks.vvs.insert(body.author_device_id, held.encode());
        conn.execute(
            "UPDATE sync_worksite_state SET peer_ack_frontiers_blob = ?1 WHERE worksite_id = ?2",
            params![acks.encode()?, worksite_id],
        )?;
        Ok(())
    })
}

fn load_crdt(conn: &Connection, worksite_id: &str) -> Result<WorksiteCrdt> {
    let blob: Vec<u8> = conn.query_row(
        "SELECT crdt_doc_blob FROM sync_worksite_state WHERE worksite_id = ?1",
        params![worksite_id],
        |r| r.get(0),
    )?;
    WorksiteCrdt::from_bytes(&blob)
}

/// Attempts `F_ack`-gated active-peer local history compaction.
///
/// Returns `Ok(false)` (refusing compaction) unless **every** other active device has
/// acknowledged a `VersionVector` covering `f_ack`, and when `f_ack` is behind the last
/// compaction.
pub fn try_compact_local_history_at_f_ack(
    conn: &Connection,
    worksite_id: &str,
    f_ack: &Frontiers,
) -> Result<bool> {
    let (acks_blob, last): (Vec<u8>, Vec<u8>) = conn.query_row(
        "SELECT peer_ack_frontiers_blob, last_compacted_frontier \
         FROM sync_worksite_state WHERE worksite_id = ?1",
        params![worksite_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let crdt = load_crdt(conn, worksite_id)?;
    if !last.is_empty() {
        let last = Frontiers::decode(&last)
            .map_err(|e| Error::Message(format!("Corrupt last_compacted_frontier: {e}")))?;
        if !crdt.covers(f_ack, &last) {
            return Ok(false);
        }
    }
    let (_, _, _, registry) = load_current_epoch_material(conn, worksite_id)?;
    let acks = PeerAckFrontiers::decode(&acks_blob)?;
    let identity = load_device_identity(conn)?
        .ok_or_else(|| Error::Message("Missing sync_device_identity.".to_owned()))?;

    let mut peer_vvs: Vec<VersionVector> = Vec::with_capacity(registry.active_peers.len());
    for peer_id in registry.active_peers.keys() {
        if peer_id == &identity.device_id {
            peer_vvs.push(crdt.oplog_vv());
            continue;
        }
        let Some(encoded_vv) = acks.vvs.get(peer_id) else {
            return Ok(false);
        };
        let vv = VersionVector::decode(encoded_vv)
            .map_err(|e| Error::Message(format!("Corrupt peer VersionVector: {e}")))?;
        peer_vvs.push(vv);
    }

    let Some(compacted) = crdt.compact_at_acknowledged_frontier(f_ack, &peer_vvs)? else {
        return Ok(false);
    };
    conn.execute(
        "UPDATE sync_worksite_state \
         SET crdt_doc_blob = ?1, last_compacted_frontier = ?2 \
         WHERE worksite_id = ?3",
        params![compacted, f_ack.encode(), worksite_id],
    )?;
    Ok(true)
}

/// Converts a read-model [`crate::assembly::Worker`] into a [`crate::service::WorkerUpdate`]
/// for emitting explicit CRDT worker mutations.
pub(crate) fn worker_to_update(worker: &crate::assembly::Worker) -> crate::service::WorkerUpdate {
    crate::service::WorkerUpdate {
        name: worker.name.clone(),
        email: worker.email.clone(),
        phone: worker.phone.clone(),
        assessment: worker.assessment.clone(),
        attributes: worker.attributes.clone(),
        agitations: worker.agitations.clone(),
        languages: worker.languages.clone(),
        relationships: worker.relationships.clone(),
        notes: worker.notes.clone(),
    }
}

/// Whether edits to this Worksite are being captured, so a caller knows to read the state
/// its edit is about to change.
pub(crate) fn sync_active(conn: &Connection, worksite_id: &str) -> Result<bool> {
    let (mode, state) = crate::sync::lifecycle::worksite_sync_status(conn, worksite_id)?;
    guard_edits(Some(state))?;
    Ok(mode.is_enabled() && matches!(state, LifecycleState::Active | LifecycleState::NeedsRelink))
}

/// Every Worker of the Worksite if edits are being captured, for diffing a bulk save.
pub(crate) fn workers_before(
    conn: &Connection,
    worksite: &crate::schema::Worksite,
) -> Result<Vec<crate::assembly::Worker>> {
    if !sync_active(conn, &worksite.id)? {
        return Ok(Vec::new());
    }
    crate::assembly::read_workers(conn, &Some(worksite.clone()))
}

/// Emits the fields one edit changed on one Worker, inside the caller's transaction.
pub(crate) fn capture_worker_change(
    tx: &Connection,
    worksite_id: &str,
    before: &crate::assembly::Worker,
    after: &crate::assembly::Worker,
) -> Result<()> {
    capture_worksite_mutation(tx, worksite_id, |crdt| {
        crdt.apply_worker_changes(
            &after.id,
            &worker_to_update(before),
            &worker_to_update(after),
        )?;
        crdt.replace_worker_relationships(&after.id, &before.relationships, &after.relationships)
    })?;
    Ok(())
}

/// The changes a bulk save made to Workers. Call inside [`capture_worksite_mutation`].
fn apply_worker_diffs(
    crdt: &WorksiteCrdt,
    before: &[crate::assembly::Worker],
    after: &[crate::assembly::Worker],
) -> Result<()> {
    let before: std::collections::HashMap<&str, &crate::assembly::Worker> =
        before.iter().map(|w| (w.id.as_str(), w)).collect();
    for worker in after {
        if let Some(prior) = before.get(worker.id.as_str()) {
            crdt.apply_worker_changes(
                &worker.id,
                &worker_to_update(prior),
                &worker_to_update(worker),
            )?;
        }
    }
    Ok(())
}

/// Emits the changes of a `PUT /api/attributes` save (both legacy and resolved) inside the
/// caller's active transaction, recording `mergedInto` pointers on folded answers.
pub(crate) fn capture_attributes_save(
    locale: &str,
    tx: &Connection,
    worksite: &crate::schema::Worksite,
    previous: &[crate::attribute_migration::PositionedWorkerAttributeDefinition],
    submitted: &[crate::attribute_migration::WorkerAttributeDefinition],
    workers_before: &[crate::assembly::Worker],
) -> Result<()> {
    if !sync_active(tx, &worksite.id)? {
        return Ok(());
    }
    let next =
        crate::attribute_persistence::get_stored_worker_attributes(tx, &Some(worksite.clone()))?;
    let merged_into_by_answer: BTreeMap<&str, &str> = submitted
        .iter()
        .flat_map(|def| def.options.iter())
        .filter_map(|opt| Some((opt.id.as_str(), opt.merged_into.as_deref()?)))
        .collect();
    let workers = crate::assembly::read_workers(tx, &Some(worksite.clone()))?;
    capture_worksite_mutation(tx, &worksite.id, |crdt| {
        crdt.set_locale(locale)?;
        crdt.apply_attributes_configuration(previous, &next)?;
        for (folded, target) in &merged_into_by_answer {
            crdt.delete_answer(folded, Some(target))?;
        }
        apply_worker_diffs(crdt, workers_before, &workers)
    })?;
    Ok(())
}

/// Emits the changes of `PUT /api/agitations` (including merges) inside `tx`.
pub(crate) fn capture_agitations_replace(
    tx: &Connection,
    worksite: &crate::schema::Worksite,
    previous: &[crate::agitation_persistence::Agitation],
    kept: &[crate::agitation_persistence::Agitation],
    workers_before: &[crate::assembly::Worker],
) -> Result<()> {
    if !sync_active(tx, &worksite.id)? {
        return Ok(());
    }
    let workers = crate::assembly::read_workers(tx, &Some(worksite.clone()))?;
    capture_worksite_mutation(tx, &worksite.id, |crdt| {
        for ag in kept {
            if !previous
                .iter()
                .any(|old| old.id == ag.id && old.text == ag.text)
            {
                crdt.upsert_agitation(&ag.id, &ag.text)?;
            }
        }
        for old in previous {
            if !kept.iter().any(|ag| ag.id == old.id) {
                crdt.delete_agitation(&old.id)?;
            }
        }
        apply_worker_diffs(crdt, workers_before, &workers)
    })?;
    Ok(())
}

/// Emits the changes of `PUT /api/languages` (including merges) inside `tx`.
pub(crate) fn capture_languages_replace(
    tx: &Connection,
    worksite: &crate::schema::Worksite,
    previous: &[crate::language_persistence::Language],
    kept: &[crate::language_persistence::Language],
    workers_before: &[crate::assembly::Worker],
) -> Result<()> {
    if !sync_active(tx, &worksite.id)? {
        return Ok(());
    }
    let workers = crate::assembly::read_workers(tx, &Some(worksite.clone()))?;
    capture_worksite_mutation(tx, &worksite.id, |crdt| {
        for lang in kept {
            if !previous
                .iter()
                .any(|old| old.id == lang.id && old.name == lang.name)
            {
                crdt.upsert_language(&lang.id, &lang.name)?;
            }
        }
        for old in previous {
            if !kept.iter().any(|lang| lang.id == old.id) {
                crdt.delete_language(&old.id)?;
            }
        }
        apply_worker_diffs(crdt, workers_before, &workers)
    })?;
    Ok(())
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
