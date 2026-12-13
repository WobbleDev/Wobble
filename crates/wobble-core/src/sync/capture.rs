//! Explicit mutation capture, Worksite sync state persistence, remote envelope verification
//! and atomic projection, equal-peer key rotation application, and `F_ack`-gated compaction.
//!
//! All database operations execute synchronously on `wobble-core`'s single SQLCipher connection.

use std::collections::BTreeMap;

use loro::{Frontiers, VersionVector};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::db::Db;
use crate::error::{Error, Result};
use crate::sync::canonicalize::{
    canonicalize, project_single_worker_incremental, project_to_sqlite,
};
use crate::sync::crdt::WorksiteCrdt;
use crate::sync::crypto::{
    resolve_concurrent_rotations, ConcurrentRotationOutcome, DataEnvelope, DataEnvelopeKind,
    DeviceIdentity, EpochKey, KeyRotationEnvelope, MemberRegistry, OpenedKeyRotation,
};
use crate::sync::lifecycle::generate_opaque_hs_nickname;
use crate::sync::{LifecycleState, SyncMode};

/// Per-epoch secret key + registry history persisted inside `sync_worksite_state.epoch_keys_blob`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct EpochKeyStore {
    epochs: BTreeMap<u64, StoredEpochEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredEpochEntry {
    epoch_id: [u8; 32],
    epoch_key: [u8; 32],
    registry: MemberRegistry,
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
}

/// Outcome of applying a remote `KeyRotationEnvelope` to a Worksite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyRotationOutcome {
    Duplicate,
    Advanced {
        new_epoch: u64,
        epoch_id: [u8; 32],
    },
    MergedConcurrent {
        new_epoch: u64,
        merged_epoch_id: [u8; 32],
        ordered_signers: (String, String),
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
    let row: Option<(String, Vec<u8>, Vec<u8>)> = conn
        .query_row(
            "SELECT device_id, ed25519_secret_key, x25519_secret_key \
             FROM sync_device_identity WHERE id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((device_id, ed_vec, x_vec)) = row else {
        return Ok(None);
    };
    let ed_vec = Zeroizing::new(ed_vec);
    let x_vec = Zeroizing::new(x_vec);
    let ed: [u8; 32] = ed_vec
        .as_slice()
        .try_into()
        .map_err(|_| Error::Message("Invalid ed25519_secret_key length.".to_owned()))?;
    let x: [u8; 32] = x_vec
        .as_slice()
        .try_into()
        .map_err(|_| Error::Message("Invalid x25519_secret_key length.".to_owned()))?;
    Ok(Some(DeviceIdentity::from_raw(device_id, ed, x)))
}

/// Loads or creates the installation's `DeviceIdentity` inside `sync_device_identity`.
pub fn load_or_create_device_identity(conn: &Connection) -> Result<DeviceIdentity> {
    if let Some(existing) = load_device_identity(conn)? {
        return Ok(existing);
    }
    let device_id = format!("dev-{}", uuid::Uuid::new_v4());
    let identity = DeviceIdentity::generate(device_id)?;
    save_device_identity(conn, &identity)?;
    Ok(identity)
}

/// Persists a specific `DeviceIdentity` (replacing any prior row `id = 1`).
pub fn save_device_identity(conn: &Connection, identity: &DeviceIdentity) -> Result<()> {
    conn.execute(
        "INSERT INTO sync_device_identity (id, device_id, ed25519_secret_key, x25519_secret_key) \
         VALUES (1, ?1, ?2, ?3) \
         ON CONFLICT(id) DO UPDATE SET \
           device_id = excluded.device_id, \
           ed25519_secret_key = excluded.ed25519_secret_key, \
           x25519_secret_key = excluded.x25519_secret_key",
        params![
            identity.device_id,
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
        "sync_pending_invites",
    ] {
        conn.execute(
            &format!("DELETE FROM {table} WHERE worksite_id = ?1"),
            params![worksite_id],
        )?;
    }
    Ok(())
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
    let identity = load_or_create_device_identity(conn)?;
    let crdt = WorksiteCrdt::seed_from_sqlite(conn, worksite_id)?;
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

    let peer = identity.peer_record(None, None, arti_client_auth_pk);
    let registry = MemberRegistry::with_peer(peer);
    let mut key_store = EpochKeyStore::default();
    key_store.epochs.insert(
        epoch,
        StoredEpochEntry {
            epoch_id,
            epoch_key: *epoch_key.as_bytes(),
            registry: registry.clone(),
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
           arti_client_auth_secret_key \
         ) VALUES (?1, ?2, 'active', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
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
    if exists.is_some() {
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
        "INSERT INTO worksites (id, name, committee_goal) VALUES (?1, ?2, ?3)",
        params![worksite_id, canonical.name, canonical.committee_goal],
    )?;
    project_to_sqlite(conn, worksite_id, &canonical)?;

    let mut key_store = EpochKeyStore::default();
    key_store.epochs.insert(
        epoch,
        StoredEpochEntry {
            epoch_id,
            epoch_key: *epoch_key.as_bytes(),
            registry: registry.clone(),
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
           arti_client_auth_secret_key \
         ) VALUES (?1, ?2, 'active', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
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
        ],
    )?;

    Ok(())
}

/// Reads the current `(epoch, epoch_id, EpochKey, MemberRegistry)` for a synced Worksite.
pub fn load_current_epoch_material(
    conn: &Connection,
    worksite_id: &str,
) -> Result<(u64, [u8; 32], EpochKey, MemberRegistry)> {
    let row: (i64, Vec<u8>, Vec<u8>, Vec<u8>) = conn.query_row(
        "SELECT current_epoch, current_epoch_id, epoch_keys_blob, member_registry_blob \
         FROM sync_worksite_state WHERE worksite_id = ?1",
        params![worksite_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let epoch = u64::try_from(row.0)
        .map_err(|_| Error::Message("Invalid negative sync epoch.".to_owned()))?;
    let epoch_id: [u8; 32] = row
        .1
        .as_slice()
        .try_into()
        .map_err(|_| Error::Message("Invalid current_epoch_id length.".to_owned()))?;
    let key_store = EpochKeyStore::decode(&Zeroizing::new(row.2))?;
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
        EpochKey::from_bytes(entry.epoch_key),
        registry,
    ))
}

/// Updates `member_registry_blob` (and current epoch entry's registry) in `sync_worksite_state`.
pub fn update_member_registry(
    conn: &Connection,
    worksite_id: &str,
    registry: &MemberRegistry,
) -> Result<()> {
    let (epoch_i64, keys_blob): (i64, Vec<u8>) = conn.query_row(
        "SELECT current_epoch, epoch_keys_blob FROM sync_worksite_state WHERE worksite_id = ?1",
        params![worksite_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let epoch = u64::try_from(epoch_i64)
        .map_err(|_| Error::Message("Invalid negative sync epoch.".to_owned()))?;
    let mut store = EpochKeyStore::decode(&Zeroizing::new(keys_blob))?;
    if let Some(entry) = store.epochs.get_mut(&epoch) {
        entry.registry = registry.clone();
    }
    let encoded_keys = store.encode()?;
    let encoded_reg = postcard::to_allocvec(registry)
        .map_err(|e| Error::Message(format!("Failed to encode member_registry: {e}")))?;
    conn.execute(
        "UPDATE sync_worksite_state SET epoch_keys_blob = ?1, member_registry_blob = ?2 \
         WHERE worksite_id = ?3",
        params![encoded_keys.as_slice(), encoded_reg, worksite_id],
    )?;
    Ok(())
}

/// Emits an explicit semantic CRDT mutation inside the caller's SQLite transaction when sync
/// is active for `worksite_id`, sealing the incremental delta and inserting it into `sync_outbox`.
///
/// Fast-path no-op (`Ok(None)`) whenever `sync_mode == 'off'` or `lifecycle_state != 'active'`.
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
        epoch_keys_vec: Vec<u8>,
    }
    let state: Option<ActiveCaptureState> = conn
        .query_row(
            "SELECT sync_mode, lifecycle_state, crdt_doc_blob, current_epoch, \
                    current_epoch_id, epoch_keys_blob \
             FROM sync_worksite_state WHERE worksite_id = ?1",
            params![worksite_id],
            |r| {
                Ok(ActiveCaptureState {
                    mode_str: r.get(0)?,
                    lifecycle_str: r.get(1)?,
                    crdt_blob: r.get(2)?,
                    epoch_i64: r.get(3)?,
                    epoch_id_vec: r.get(4)?,
                    epoch_keys_vec: r.get(5)?,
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
    }) = state
    else {
        return Ok(None);
    };
    let Some(mode) = SyncMode::parse(&mode_str) else {
        return Ok(None);
    };
    if !mode.is_enabled() || LifecycleState::parse(&lifecycle_str) != Some(LifecycleState::Active) {
        return Ok(None);
    }

    let epoch = u64::try_from(epoch_i64)
        .map_err(|_| Error::Message("Invalid negative sync epoch.".to_owned()))?;
    let epoch_id: [u8; 32] = epoch_id_vec
        .as_slice()
        .try_into()
        .map_err(|_| Error::Message("Invalid current_epoch_id length.".to_owned()))?;
    let key_store = EpochKeyStore::decode(&Zeroizing::new(epoch_keys_vec))?;
    let entry = key_store
        .epochs
        .get(&epoch)
        .ok_or_else(|| Error::Message(format!("Missing epoch_key for epoch {epoch}.")))?;
    let epoch_key = EpochKey::from_bytes(entry.epoch_key);
    let identity = load_device_identity(conn)?.ok_or_else(|| {
        Error::Message("Missing sync_device_identity for active sync.".to_owned())
    })?;

    let crdt = WorksiteCrdt::from_bytes(&crdt_blob)?;
    let before_vv = crdt.oplog_vv();
    mutate(&crdt)?;
    let delta_bytes = crdt.export_delta_since(&before_vv)?;
    if delta_bytes.is_empty() {
        return Ok(None);
    }

    let (_, serialized, envelope_id) = DataEnvelope::seal(
        DataEnvelopeKind::Delta,
        epoch,
        epoch_id,
        &epoch_key,
        &identity,
        worksite_id,
        Vec::new(),
        delta_bytes,
    )?;

    let updated_crdt = crdt.export_full_snapshot()?;
    conn.execute(
        "UPDATE sync_worksite_state SET crdt_doc_blob = ?1 WHERE worksite_id = ?2",
        params![updated_crdt, worksite_id],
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

    Ok(Some(envelope_id))
}

/// Verifies, decrypts, imports, canonicalizes, and atomically projects a remote `DataEnvelope`
/// onto `worksite_id` inside the caller's SQLite transaction.
///
/// Never inserts into `sync_envelopes_seen` until AEAD decryption, streaming zstd cap, Ed25519
/// signature verification, canonicalization, and SQLite projection all succeed.
pub fn apply_remote_data_envelope(
    conn: &Connection,
    worksite_id: &str,
    serialized: &[u8],
) -> Result<ApplyDataOutcome> {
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
    let (_header, body, verified_id) = DataEnvelope::open(
        serialized,
        worksite_id,
        epoch,
        &epoch_id,
        &epoch_key,
        &registry,
    )?;

    let crdt = WorksiteCrdt::from_bytes(&crdt_blob)?;
    let incremental_workers = crdt.import_bytes_inspect_scope(&body.crdt_bytes)?;

    let outcome = if let Some(worker_ids) = incremental_workers {
        for wid in &worker_ids {
            if let Some(raw_worker) = crdt.extract_raw_worker(wid) {
                project_single_worker_incremental(conn, worksite_id, &raw_worker)?;
            }
        }
        ApplyDataOutcome::AppliedIncremental {
            envelope_id: verified_id,
            workers_updated: worker_ids.len(),
        }
    } else {
        let raw = crdt.extract_raw_state()?;
        let canonical = canonicalize(&raw);
        project_to_sqlite(conn, worksite_id, &canonical)?;
        ApplyDataOutcome::AppliedFull {
            envelope_id: verified_id,
        }
    };

    let updated_crdt = crdt.export_full_snapshot()?;
    conn.execute(
        "UPDATE sync_worksite_state SET crdt_doc_blob = ?1 WHERE worksite_id = ?2",
        params![updated_crdt, worksite_id],
    )?;
    conn.execute(
        "INSERT INTO sync_envelopes_seen (worksite_id, envelope_id) VALUES (?1, ?2)",
        params![worksite_id, verified_id.as_slice()],
    )?;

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
    if !matches!(outcome, ApplyDataOutcome::Duplicate) {
        db.set_merge_snapshot(None);
    }
    Ok(outcome)
}

/// Applies a verified remote `KeyRotationEnvelope` to `worksite_id`, persisting the chain in
/// `sync_key_rotations`.
///
/// If a concurrent sibling rotation from the same `prev_epoch` already exists:
/// - Mutual or cross-branch signer revocation sets `lifecycle_state = 'peer_conflict_halted'`.
/// - Benign concurrent rotations merge deterministically into `n + 2` ordered by
///   non-grindable `signer_device_id`, persist the merged envelope, and queue it in `sync_outbox`.
pub fn apply_remote_key_rotation(
    conn: &Connection,
    worksite_id: &str,
    serialized: &[u8],
) -> Result<ApplyRotationOutcome> {
    atomically(conn, |conn| {
        apply_rotation_in_transaction(conn, worksite_id, serialized)
    })
}

/// [`apply_remote_key_rotation`] for the live `Db`.
pub fn apply_remote_key_rotation_on_db(
    db: &Db,
    worksite_id: &str,
    serialized: &[u8],
) -> Result<ApplyRotationOutcome> {
    apply_remote_key_rotation(db.conn(), worksite_id, serialized)
}

fn apply_rotation_in_transaction(
    conn: &Connection,
    worksite_id: &str,
    serialized: &[u8],
) -> Result<ApplyRotationOutcome> {
    let identity = load_device_identity(conn)?
        .ok_or_else(|| Error::Message("Missing sync_device_identity.".to_owned()))?;
    let (mode_str, current_epoch_i64, epoch_keys_vec): (String, i64, Vec<u8>) = conn.query_row(
        "SELECT sync_mode, current_epoch, epoch_keys_blob \
         FROM sync_worksite_state WHERE worksite_id = ?1",
        params![worksite_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let mode = SyncMode::parse(&mode_str).unwrap_or(SyncMode::Off);
    let current_epoch = u64::try_from(current_epoch_i64)
        .map_err(|_| Error::Message("Invalid negative sync epoch.".to_owned()))?;
    let mut key_store = EpochKeyStore::decode(&Zeroizing::new(epoch_keys_vec))?;

    let envelope_id = *blake3::hash(serialized).as_bytes();
    let envelope: KeyRotationEnvelope = postcard::from_bytes(serialized)
        .map_err(|_| Error::coded("sync_malformed_envelope", "Invalid KeyRotationEnvelope."))?;
    let prev_epoch = envelope.payload.prev_epoch;
    let new_epoch = envelope.payload.new_epoch;

    let already_stored: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sync_key_rotations \
             WHERE worksite_id = ?1 AND epoch = ?2 AND epoch_id = ?3",
            params![worksite_id, new_epoch as i64, envelope_id.as_slice()],
            |r| r.get(0),
        )
        .optional()?;
    if already_stored.is_some() {
        return Ok(ApplyRotationOutcome::Duplicate);
    }

    let prev_registry = key_store
        .epochs
        .get(&prev_epoch)
        .map(|e| e.registry.clone())
        .ok_or_else(|| {
            Error::coded(
                "sync_missing_prev_epoch",
                "Previous epoch registry not found for KeyRotationEnvelope.",
            )
        })?;

    let opened =
        KeyRotationEnvelope::verify_and_open(serialized, worksite_id, &prev_registry, &identity)?;

    let prev_epoch_id_blob = opened
        .payload
        .prev_epoch_ids
        .first()
        .copied()
        .unwrap_or([0u8; 32]);
    conn.execute(
        "INSERT INTO sync_key_rotations (worksite_id, epoch, epoch_id, prev_epoch_id, envelope_bytes) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            worksite_id,
            new_epoch as i64,
            opened.epoch_id.as_slice(),
            prev_epoch_id_blob.as_slice(),
            serialized,
        ],
    )?;

    // Check for any concurrent sibling rotation targeting the same `new_epoch` from `prev_epoch`.
    let siblings: Vec<Vec<u8>> = {
        let mut stmt = conn.prepare(
            "SELECT envelope_bytes FROM sync_key_rotations \
             WHERE worksite_id = ?1 AND epoch = ?2 AND epoch_id <> ?3",
        )?;
        let out = stmt
            .query_map(
                params![worksite_id, new_epoch as i64, opened.epoch_id.as_slice()],
                |r| r.get(0),
            )?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        out
    };

    for sibling_bytes in siblings {
        let sibling_opened: OpenedKeyRotation = KeyRotationEnvelope::verify_and_open(
            &sibling_bytes,
            worksite_id,
            &prev_registry,
            &identity,
        )?;
        if sibling_opened.payload.prev_epoch != prev_epoch {
            continue;
        }
        match resolve_concurrent_rotations(
            &sibling_opened,
            &opened,
            &identity,
            opened.membership.dropbox_shared_folder_id.clone(),
        )? {
            ConcurrentRotationOutcome::ConflictHalted {
                branch_a_signer,
                branch_b_signer,
                reason,
            } => {
                conn.execute(
                    "UPDATE sync_worksite_state SET lifecycle_state = 'peer_conflict_halted' \
                     WHERE worksite_id = ?1",
                    params![worksite_id],
                )?;
                return Ok(ApplyRotationOutcome::ConflictHalted {
                    branch_a_signer,
                    branch_b_signer,
                    reason,
                });
            }
            ConcurrentRotationOutcome::Merged {
                ordered_signers,
                merged_envelope,
                serialized: merged_bytes,
                merged_epoch_id,
                merged_epoch_key,
                merged_registry,
            } => {
                let merged_epoch = merged_envelope.payload.new_epoch;
                let merged_prev_id = merged_envelope
                    .payload
                    .prev_epoch_ids
                    .first()
                    .copied()
                    .unwrap_or([0u8; 32]);
                conn.execute(
                    "INSERT OR IGNORE INTO sync_key_rotations \
                       (worksite_id, epoch, epoch_id, prev_epoch_id, envelope_bytes) \
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        worksite_id,
                        merged_epoch as i64,
                        merged_epoch_id.as_slice(),
                        merged_prev_id.as_slice(),
                        merged_bytes,
                    ],
                )?;
                key_store.epochs.insert(
                    merged_epoch,
                    StoredEpochEntry {
                        epoch_id: merged_epoch_id,
                        epoch_key: *merged_epoch_key.as_bytes(),
                        registry: merged_registry.clone(),
                    },
                );
                let encoded_keys = key_store.encode()?;
                let encoded_reg = postcard::to_allocvec(&merged_registry)
                    .map_err(|e| Error::Message(format!("Failed to encode registry: {e}")))?;
                conn.execute(
                    "UPDATE sync_worksite_state \
                     SET current_epoch = ?1, current_epoch_id = ?2, \
                         epoch_keys_blob = ?3, member_registry_blob = ?4 \
                     WHERE worksite_id = ?5",
                    params![
                        merged_epoch as i64,
                        merged_epoch_id.as_slice(),
                        encoded_keys.as_slice(),
                        encoded_reg,
                        worksite_id,
                    ],
                )?;
                conn.execute(
                    "INSERT OR REPLACE INTO sync_outbox \
                       (envelope_id, worksite_id, envelope_bytes, pending_transports) \
                     VALUES (?1, ?2, ?3, ?4)",
                    params![
                        merged_epoch_id.as_slice(),
                        worksite_id,
                        merged_bytes,
                        pending_transports_json(mode),
                    ],
                )?;
                return Ok(ApplyRotationOutcome::MergedConcurrent {
                    new_epoch: merged_epoch,
                    merged_epoch_id,
                    ordered_signers,
                });
            }
        }
    }

    // No conflict: store and advance if `new_epoch >= current_epoch`.
    key_store.epochs.insert(
        new_epoch,
        StoredEpochEntry {
            epoch_id: opened.epoch_id,
            epoch_key: *opened.new_epoch_key.as_bytes(),
            registry: opened.membership.member_registry.clone(),
        },
    );
    let encoded_keys = key_store.encode()?;
    if new_epoch > current_epoch {
        let encoded_reg = postcard::to_allocvec(&opened.membership.member_registry)
            .map_err(|e| Error::Message(format!("Failed to encode registry: {e}")))?;
        conn.execute(
            "UPDATE sync_worksite_state \
             SET current_epoch = ?1, current_epoch_id = ?2, \
                 epoch_keys_blob = ?3, member_registry_blob = ?4, \
                 dropbox_shared_folder_id = COALESCE(?5, dropbox_shared_folder_id) \
             WHERE worksite_id = ?6",
            params![
                new_epoch as i64,
                opened.epoch_id.as_slice(),
                encoded_keys.as_slice(),
                encoded_reg,
                opened.membership.dropbox_shared_folder_id,
                worksite_id,
            ],
        )?;
    } else {
        conn.execute(
            "UPDATE sync_worksite_state SET epoch_keys_blob = ?1 WHERE worksite_id = ?2",
            params![encoded_keys.as_slice(), worksite_id],
        )?;
    }

    Ok(ApplyRotationOutcome::Advanced {
        new_epoch,
        epoch_id: opened.epoch_id,
    })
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

/// Records an active peer's acknowledged `VersionVector` in `peer_ack_frontiers_blob`.
pub fn record_peer_ack_vv(
    conn: &Connection,
    worksite_id: &str,
    peer_device_id: &str,
    vv: &VersionVector,
) -> Result<()> {
    let blob: Vec<u8> = conn.query_row(
        "SELECT peer_ack_frontiers_blob FROM sync_worksite_state WHERE worksite_id = ?1",
        params![worksite_id],
        |r| r.get(0),
    )?;
    let mut acks = PeerAckFrontiers::decode(&blob)?;
    acks.vvs.insert(peer_device_id.to_owned(), vv.encode());
    let encoded = acks.encode()?;
    conn.execute(
        "UPDATE sync_worksite_state SET peer_ack_frontiers_blob = ?1 WHERE worksite_id = ?2",
        params![encoded, worksite_id],
    )?;
    Ok(())
}

/// Attempts `F_ack`-gated active-peer local history compaction.
///
/// Returns `Ok(false)` (refusing compaction) unless **every** active device in
/// `member_registry` has recorded an acknowledged `VersionVector` covering `f_ack`.
pub fn try_compact_local_history_at_f_ack(
    conn: &Connection,
    worksite_id: &str,
    f_ack: &Frontiers,
) -> Result<bool> {
    let (crdt_blob, acks_blob): (Vec<u8>, Vec<u8>) = conn.query_row(
        "SELECT crdt_doc_blob, peer_ack_frontiers_blob \
         FROM sync_worksite_state WHERE worksite_id = ?1",
        params![worksite_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let (_, _, _, registry) = load_current_epoch_material(conn, worksite_id)?;
    let acks = PeerAckFrontiers::decode(&acks_blob)?;

    let mut peer_vvs: Vec<VersionVector> = Vec::with_capacity(registry.active_peers.len());
    for peer_id in registry.active_peers.keys() {
        let Some(encoded_vv) = acks.vvs.get(peer_id) else {
            return Ok(false);
        };
        let vv = VersionVector::decode(encoded_vv)
            .map_err(|e| Error::Message(format!("Corrupt peer VersionVector: {e}")))?;
        peer_vvs.push(vv);
    }

    let crdt = WorksiteCrdt::from_bytes(&crdt_blob)?;
    let Some(compacted) = crdt.compact_at_acknowledged_frontier(f_ack, &peer_vvs)? else {
        return Ok(false);
    };
    let frontier_bytes = f_ack.encode();
    conn.execute(
        "UPDATE sync_worksite_state \
         SET crdt_doc_blob = ?1, last_compacted_frontier = ?2 \
         WHERE worksite_id = ?3",
        params![compacted, frontier_bytes, worksite_id],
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

/// Emits explicit CRDT mutations for a `PUT /api/attributes` save (both legacy and resolved)
/// inside the caller's active transaction, recording `mergedInto` pointers on folded answers
/// and updating affected worker attribute values.
pub(crate) fn capture_attributes_save(
    tx: &Connection,
    worksite: &crate::schema::Worksite,
    previous: &[crate::attribute_migration::PositionedWorkerAttributeDefinition],
    submitted: &[crate::attribute_migration::WorkerAttributeDefinition],
) -> Result<()> {
    // Fast-path check before reading updated definitions/workers.
    let (mode, state) = crate::sync::lifecycle::worksite_sync_status(tx, &worksite.id)?;
    if !mode.is_enabled() || state != LifecycleState::Active {
        return Ok(());
    }
    let next =
        crate::attribute_persistence::get_stored_worker_attributes(tx, &Some(worksite.clone()))?;
    let mut merged_into_by_answer: BTreeMap<String, String> = BTreeMap::new();
    for def in submitted {
        for opt in &def.options {
            if let Some(target) = opt.merged_into.as_deref() {
                merged_into_by_answer.insert(opt.id.clone(), target.to_owned());
            }
        }
    }
    let workers = crate::assembly::read_workers(tx, &Some(worksite.clone()))?;
    capture_worksite_mutation(tx, &worksite.id, |crdt| {
        crdt.apply_attributes_configuration(previous, &next)?;
        for (folded, target) in &merged_into_by_answer {
            crdt.delete_answer(folded, Some(target))?;
        }
        for w in &workers {
            if let Some(obj) = w.attributes.as_object() {
                for (attr_id, val) in obj {
                    crdt.set_worker_attribute_value(&w.id, attr_id, val)?;
                }
            }
        }
        Ok(())
    })?;
    Ok(())
}

/// Emits explicit CRDT mutations for `PUT /api/agitations` (including merges) inside `tx`.
pub(crate) fn capture_agitations_replace(
    tx: &Connection,
    worksite: &crate::schema::Worksite,
    previous_ids: &[String],
    kept: &[crate::agitation_persistence::Agitation],
    had_merges: bool,
) -> Result<()> {
    let (mode, state) = crate::sync::lifecycle::worksite_sync_status(tx, &worksite.id)?;
    if !mode.is_enabled() || state != LifecycleState::Active {
        return Ok(());
    }
    let kept_ids: std::collections::HashSet<&str> = kept.iter().map(|a| a.id.as_str()).collect();
    let workers = if had_merges {
        crate::assembly::read_workers(tx, &Some(worksite.clone()))?
    } else {
        Vec::new()
    };
    capture_worksite_mutation(tx, &worksite.id, |crdt| {
        for ag in kept {
            crdt.upsert_agitation(&ag.id, &ag.text)?;
        }
        for old_id in previous_ids {
            if !kept_ids.contains(old_id.as_str()) {
                crdt.delete_agitation(old_id)?;
            }
        }
        for w in &workers {
            crdt.upsert_worker(&w.id, &worker_to_update(w))?;
        }
        Ok(())
    })?;
    Ok(())
}

/// Emits explicit CRDT mutations for `PUT /api/languages` (including merges) inside `tx`.
pub(crate) fn capture_languages_replace(
    tx: &Connection,
    worksite: &crate::schema::Worksite,
    previous_ids: &[String],
    kept: &[crate::language_persistence::Language],
    had_merges: bool,
) -> Result<()> {
    let (mode, state) = crate::sync::lifecycle::worksite_sync_status(tx, &worksite.id)?;
    if !mode.is_enabled() || state != LifecycleState::Active {
        return Ok(());
    }
    let kept_ids: std::collections::HashSet<&str> = kept.iter().map(|l| l.id.as_str()).collect();
    let workers = if had_merges {
        crate::assembly::read_workers(tx, &Some(worksite.clone()))?
    } else {
        Vec::new()
    };
    capture_worksite_mutation(tx, &worksite.id, |crdt| {
        for lang in kept {
            crdt.upsert_language(&lang.id, &lang.name)?;
        }
        for old_id in previous_ids {
            if !kept_ids.contains(old_id.as_str()) {
                crdt.delete_language(old_id)?;
            }
        }
        for w in &workers {
            crdt.upsert_worker(&w.id, &worker_to_update(w))?;
        }
        Ok(())
    })?;
    Ok(())
}
