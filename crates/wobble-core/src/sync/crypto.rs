//! Equal-peer ("No Admins") cryptography, wire envelopes, key rotation, concurrent
//! rotation resolution, and invite authentication.
//!
//! All secret keys are wrapped in `zeroize::Zeroizing` and scrubbed on drop.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret as X25519StaticSecret};
use zeroize::{ZeroizeOnDrop, Zeroizing};

use crate::error::{Error, Result};

pub const DATA_ENVELOPE_MAGIC: [u8; 4] = *b"WBLD";
pub const KEY_ROTATION_MAGIC: [u8; 4] = *b"WBLK";
pub const ENVELOPE_FORMAT_VERSION: u8 = 2;
pub const SYNC_SCHEMA_VERSION: u32 = 1;

/// Streaming zstd decompression hard caps (zip-bomb defense).
pub const MAX_DELTA_DECOMPRESSED_BYTES: usize = 2 * 1024 * 1024; // 2 MiB
pub const MAX_SNAPSHOT_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024; // 64 MiB
pub const MAX_ACK_DECOMPRESSED_BYTES: usize = 64 * 1024; // 64 KiB

const TAG_DOMAIN: &str = "Wobble worksite tag v2";
const DATA_DOMAIN: &str = "Wobble data envelope v2";
const MEMBERSHIP_DOMAIN: &str = "Wobble rotation membership v2";
const REGISTRY_DOMAIN: &str = "Wobble join registry v2";
const JOIN_BOX: &str = "Wobble join key box v2";
const DATA_SIG_DOMAIN: &[u8] = b"wobble-data-envelope-sig-v1";
const KEY_ROTATION_SIG_DOMAIN: &[u8] = b"wobble-key-rotation-sig-v1";
const SEALED_BOX_KDF_CONTEXT: &str = "Wobble rotation key box v2";
const SEALED_BOX_PURPOSE: &[u8] = b"worksite-epoch-key";
const DELEGATION_SIG_DOMAIN: &[u8] = b"wobble-invite-delegation-sig-v1";
const DELEGATION_SECRET_CONTEXT: &str = "wobble-invite-delegation-v1";

/// Largest `KeyRotationEnvelope` accepted from a peer.
pub const MAX_ROTATION_BYTES: usize = 1024 * 1024;
/// Largest `JoinRequest` accepted from a peer.
pub const MAX_JOIN_REQUEST_BYTES: usize = 4 * 1024;

fn check_schema(version: u32) -> Result<()> {
    if version > SYNC_SCHEMA_VERSION {
        return Err(Error::coded(
            "sync_unsupported_schema_version",
            "Upgrade Wobble to receive this data.",
        ));
    }
    Ok(())
}

fn malformed(message: &str) -> Error {
    Error::coded("sync_malformed_envelope", message)
}

/// Decodes untrusted postcard bytes, accepting only the one canonical encoding of the value:
/// postcard itself ignores trailing bytes and accepts overlong varints, either of which would
/// give the same message a second content hash.
pub fn decode_canonical<T: Serialize + DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    let (value, rest) =
        postcard::take_from_bytes::<T>(bytes).map_err(|_| malformed("Undecodable sync bytes."))?;
    let encoded = Zeroizing::new(
        postcard::to_allocvec(&value).map_err(|_| malformed("Unencodable sync value."))?,
    );
    if !rest.is_empty() || encoded.as_slice() != bytes {
        return Err(malformed("Sync bytes are not in canonical form."));
    }
    Ok(value)
}
const JOIN_SAFETY_DOMAIN: &str = "Wobble join safety number v1";
const BRANCH_SAFETY_DOMAIN: &str = "Wobble branch safety number v1";
/// Maximum number of Unicode grapheme clusters kept in a device name.
pub const MAX_DEVICE_NAME_GRAPHEMES: usize = 64;
/// Fallback device name when the computer name is unavailable or blank.
pub const DEFAULT_DEVICE_NAME: &str = "This computer";

/// Trims a device name, strips control characters, and caps it at 64 graphemes.
pub fn sanitize_device_name(raw: &str) -> String {
    let cleaned: String = raw.chars().filter(|ch| !ch.is_control()).collect();
    let trimmed = cleaned.trim();
    let mut out: String = trimmed
        .graphemes(true)
        .take(MAX_DEVICE_NAME_GRAPHEMES)
        .collect();
    let trimmed_end = out.trim_end().len();
    out.truncate(trimmed_end);
    out
}

/// Sanitizes a device name and falls back to `DEFAULT_DEVICE_NAME` when empty.
pub fn sanitize_or_default_device_name(raw: &str) -> String {
    let clean = sanitize_device_name(raw);
    if clean.is_empty() {
        DEFAULT_DEVICE_NAME.to_owned()
    } else {
        clean
    }
}

/// Enforces the canonical wire shape of a device name: non-empty, trimmed, no control
/// characters, and at most 64 graphemes.
pub fn validate_device_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.trim() != name
        || name.chars().any(char::is_control)
        || name.graphemes(true).count() > MAX_DEVICE_NAME_GRAPHEMES
        || sanitize_device_name(name) != name
    {
        return Err(Error::coded(
            "sync_invalid_device_name",
            "Invalid device name.",
        ));
    }
    Ok(())
}

/// The local computer's name when the OS exposes one, sanitized, or `This computer`.
pub fn default_device_name() -> String {
    for key in ["COMPUTERNAME", "HOSTNAME"] {
        if let Ok(value) = std::env::var(key) {
            let name = sanitize_device_name(&value);
            if !name.is_empty() {
                return name;
            }
        }
    }
    DEFAULT_DEVICE_NAME.to_owned()
}

fn safety_number_for(domain: &str, bytes: &[u8]) -> String {
    let mut hasher = blake3::Hasher::new_derive_key(domain);
    hasher.update(bytes);
    let hash = hasher.finalize();
    let value = u32::from_be_bytes([
        hash.as_bytes()[0],
        hash.as_bytes()[1],
        hash.as_bytes()[2],
        hash.as_bytes()[3],
    ]) % 1_000_000;
    format!("{:03} {:03}", value / 1000, value % 1000)
}

/// Deterministic six-digit Conflict Branch Safety Number (`NNN NNN`) from the 32-byte epoch id.
pub fn branch_safety_number(epoch_id: &[u8; 32]) -> String {
    safety_number_for(BRANCH_SAFETY_DOMAIN, epoch_id)
}

const JOIN_REQUEST_MAC_DOMAIN: &[u8] = b"wobble-join-request-mac-v1";
const JOIN_APPROVAL_MAC_DOMAIN: &[u8] = b"wobble-join-approval-mac-v1";
const JOIN_APPROVAL_SIG_DOMAIN: &[u8] = b"wobble-join-approval-sig-v1";

fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    let mut out = [0u8; N];
    getrandom::fill(&mut out)
        .map_err(|e| Error::Message(format!("OS randomness unavailable: {e}")))?;
    Ok(out)
}

/// 32-byte symmetric Worksite epoch key, scrubbed on drop.
#[derive(Clone)]
pub struct EpochKey(Zeroizing<[u8; 32]>);

impl std::fmt::Debug for EpochKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EpochKey([REDACTED])")
    }
}

impl EpochKey {
    pub fn generate() -> Result<Self> {
        Ok(Self(Zeroizing::new(random_bytes::<32>()?)))
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    fn derive(&self, context: &str) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(blake3::derive_key(context, self.as_bytes()))
    }
    fn cipher(&self, context: &str) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new((&*self.derive(context)).into())
    }
    pub fn worksite_tag(&self) -> [u8; 16] {
        let hash = self.derive(TAG_DOMAIN);
        let mut tag = [0u8; 16];
        tag.copy_from_slice(&hash[..16]);
        tag
    }
}

/// 32-byte single-use invite bootstrap secret (never the Worksite `epoch_key`), scrubbed on drop.
#[derive(Clone)]
pub struct BootstrapSecret(Zeroizing<[u8; 32]>);

impl std::fmt::Debug for BootstrapSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BootstrapSecret([REDACTED])")
    }
}

// The bytes live in `Zeroizing`, which wipes them on drop.
impl ZeroizeOnDrop for BootstrapSecret {}
impl ZeroizeOnDrop for EpochKey {}
impl ZeroizeOnDrop for DeviceIdentity {}

impl std::fmt::Debug for DeviceIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceIdentity")
            .field("device_id", &self.device_id)
            .field("secrets", &"[REDACTED]")
            .finish()
    }
}

impl BootstrapSecret {
    pub fn generate() -> Result<Self> {
        Ok(Self(Zeroizing::new(random_bytes::<32>()?)))
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

/// Installation-specific device identity keypairs, all secret bytes wrapped in `Zeroizing`.
#[derive(Clone)]
pub struct DeviceIdentity {
    pub device_id: String,
    pub device_name: String,
    ed25519_secret: Zeroizing<[u8; 32]>,
    x25519_secret: Zeroizing<[u8; 32]>,
}

impl DeviceIdentity {
    pub fn generate(device_id: String) -> Result<Self> {
        Self::generate_named(device_id, DEFAULT_DEVICE_NAME.to_owned())
    }

    pub fn generate_named(device_id: String, device_name: String) -> Result<Self> {
        Ok(Self {
            device_id,
            device_name: sanitize_or_default_device_name(&device_name),
            ed25519_secret: Zeroizing::new(random_bytes::<32>()?),
            x25519_secret: Zeroizing::new(random_bytes::<32>()?),
        })
    }

    pub fn from_raw(device_id: String, ed25519_secret: [u8; 32], x25519_secret: [u8; 32]) -> Self {
        Self {
            device_id,
            device_name: DEFAULT_DEVICE_NAME.to_owned(),
            ed25519_secret: Zeroizing::new(ed25519_secret),
            x25519_secret: Zeroizing::new(x25519_secret),
        }
    }

    pub fn with_device_name(mut self, name: &str) -> Self {
        self.device_name = sanitize_or_default_device_name(name);
        self
    }

    pub fn ed25519_secret_bytes(&self) -> &[u8; 32] {
        &self.ed25519_secret
    }

    pub fn x25519_secret_bytes(&self) -> &[u8; 32] {
        &self.x25519_secret
    }

    pub fn ed25519_public_key(&self) -> [u8; 32] {
        let sk = SigningKey::from_bytes(&self.ed25519_secret);
        sk.verifying_key().to_bytes()
    }

    pub fn x25519_public_key(&self) -> [u8; 32] {
        let sk = X25519StaticSecret::from(*self.x25519_secret);
        X25519PublicKey::from(&sk).to_bytes()
    }

    pub fn peer_record(
        &self,
        dropbox_account_id: Option<String>,
        arti_onion_address: Option<String>,
        arti_client_auth_public_key: Option<[u8; 32]>,
    ) -> PeerRecord {
        PeerRecord {
            device_id: self.device_id.clone(),
            device_name: self.device_name.clone(),
            ed25519_public_key: self.ed25519_public_key(),
            x25519_public_key: self.x25519_public_key(),
            dropbox_account_id,
            arti_onion_address,
            arti_client_auth_public_key,
        }
    }

    pub(super) fn sign(&self, message: &[u8]) -> [u8; 64] {
        let sk = SigningKey::from_bytes(&self.ed25519_secret);
        sk.sign(message).to_bytes()
    }

    fn dh_x25519(&self, peer_public: &[u8; 32]) -> Result<Zeroizing<[u8; 32]>> {
        contributory_dh(&X25519StaticSecret::from(*self.x25519_secret), peer_public)
    }
}

/// Equal peer record inside `MemberRegistry` (no Admin/Member role split).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerRecord {
    pub device_id: String,
    pub device_name: String,
    pub ed25519_public_key: [u8; 32],
    pub x25519_public_key: [u8; 32],
    pub dropbox_account_id: Option<String>,
    pub arti_onion_address: Option<String>,
    pub arti_client_auth_public_key: Option<[u8; 32]>,
}

/// Equal-peer membership registry for one Worksite epoch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberRegistry {
    pub active_peers: BTreeMap<String, PeerRecord>,
    pub revoked_device_ids: BTreeSet<String>,
    pub cutoffs: BTreeMap<String, Vec<u8>>,
    #[serde(default)]
    pub revoked_peer_names: BTreeMap<String, String>,
}

impl MemberRegistry {
    pub fn with_peer(peer: PeerRecord) -> Self {
        let mut active_peers = BTreeMap::new();
        active_peers.insert(peer.device_id.clone(), peer);
        Self {
            active_peers,
            revoked_device_ids: BTreeSet::new(),
            cutoffs: BTreeMap::new(),
            revoked_peer_names: BTreeMap::new(),
        }
    }

    pub fn active_peer(&self, device_id: &str) -> Option<&PeerRecord> {
        if self.revoked_device_ids.contains(device_id) {
            return None;
        }
        self.active_peers.get(device_id)
    }

    /// Adds a new device. An id already active or revoked is refused, never overwritten.
    pub fn add_peer(&mut self, peer: PeerRecord) -> Result<()> {
        if self.revoked_device_ids.contains(&peer.device_id) {
            return Err(Error::coded(
                "sync_peer_revoked",
                "A revoked device cannot be re-added with the same device id.",
            ));
        }
        if self.active_peers.contains_key(&peer.device_id) {
            return Err(Error::coded(
                "sync_peer_exists",
                "A device with this id is already a member.",
            ));
        }
        validate_device_id(&peer.device_id)?;
        if !peer.device_name.is_empty() {
            validate_device_name(&peer.device_name)?;
        }
        validate_peer_keys(&peer.ed25519_public_key, &peer.x25519_public_key)?;
        self.active_peers.insert(peer.device_id.clone(), peer);
        Ok(())
    }

    /// The invariants every stored or received registry satisfies.
    pub fn validate(&self) -> Result<()> {
        for (id, peer) in &self.active_peers {
            if id != &peer.device_id || self.revoked_device_ids.contains(id) {
                return Err(Error::coded(
                    "sync_invalid_registry",
                    "Member registry entries are inconsistent.",
                ));
            }
            validate_device_id(id)?;
            if !peer.device_name.is_empty() {
                validate_device_name(&peer.device_name)?;
            }
            validate_peer_keys(&peer.ed25519_public_key, &peer.x25519_public_key)?;
        }
        for name in self.revoked_peer_names.values() {
            if !name.is_empty() {
                validate_device_name(name)?;
            }
        }
        Ok(())
    }

    /// `next` may follow `self` only by adding devices and revoking exactly `revoked`:
    /// revocations are permanent, nobody is dropped silently and keys never change.
    pub fn validate_successor(&self, next: &Self, revoked: &[String]) -> Result<()> {
        next.validate()?;
        let mut expected = self.revoked_device_ids.clone();
        expected.extend(revoked.iter().cloned());
        let kept = self.active_peers.iter().all(|(id, peer)| {
            expected.contains(id)
                || next.active_peers.get(id).is_some_and(|kept| {
                    kept.ed25519_public_key == peer.ed25519_public_key
                        && kept.x25519_public_key == peer.x25519_public_key
                })
        });
        let preserved = self
            .cutoffs
            .iter()
            .all(|(id, vv)| next.cutoffs.get(id) == Some(vv));
        if next.revoked_device_ids != expected
            || !kept
            || !preserved
            || next
                .cutoffs
                .iter()
                .any(|(id, vv)| !expected.contains(id) || loro::VersionVector::decode(vv).is_err())
        {
            return Err(Error::coded(
                "sync_invalid_registry",
                "Member registry change is not allowed.",
            ));
        }
        Ok(())
    }

    pub fn revoke_peer(&mut self, device_id: &str) {
        if let Some(peer) = self.active_peers.remove(device_id) {
            if !peer.device_name.is_empty() {
                self.revoked_peer_names
                    .insert(device_id.to_owned(), peer.device_name);
            }
        }
        self.revoked_device_ids.insert(device_id.to_owned());
    }

    /// Human-readable name for a peer that is no longer active, falling back to its id.
    pub fn revoked_name(&self, device_id: &str) -> String {
        self.revoked_peer_names
            .get(device_id)
            .filter(|name| !name.is_empty())
            .cloned()
            .unwrap_or_else(|| device_id.to_owned())
    }
}

fn validate_device_id(device_id: &str) -> Result<()> {
    if device_id.is_empty()
        || device_id.len() > 128
        || device_id.trim() != device_id
        || device_id == "new"
        || device_id.chars().any(char::is_control)
    {
        return Err(Error::coded("sync_invalid_device_id", "Invalid device id."));
    }
    Ok(())
}

/// X25519 agreement that refuses low-order points, whose shared secret anyone can compute.
fn contributory_dh(secret: &X25519StaticSecret, public: &[u8; 32]) -> Result<Zeroizing<[u8; 32]>> {
    let shared = secret.diffie_hellman(&X25519PublicKey::from(*public));
    if !shared.was_contributory() {
        return Err(Error::coded(
            "sync_low_order_point",
            "Unusable X25519 public key.",
        ));
    }
    Ok(Zeroizing::new(shared.to_bytes()))
}

/// Refuses peer keys that cannot authenticate or seal anything.
pub fn validate_peer_keys(ed25519: &[u8; 32], x25519: &[u8; 32]) -> Result<()> {
    if VerifyingKey::from_bytes(ed25519).map_or(true, |key| key.is_weak()) {
        return Err(Error::coded(
            "sync_invalid_peer_key",
            "Unusable Ed25519 public key.",
        ));
    }
    // Any clamped scalar is a multiple of the cofactor, so a low-order point yields zero.
    contributory_dh(&X25519StaticSecret::from([1u8; 32]), x25519).map(|_| ())
}

pub(super) fn verify_ed25519(
    public_key: &[u8; 32],
    message: &[u8],
    signature: &[u8; 64],
) -> Result<()> {
    let vk = VerifyingKey::from_bytes(public_key)
        .map_err(|_| Error::coded("sync_invalid_signature", "Invalid Ed25519 public key."))?;
    let sig = Signature::from_bytes(signature);
    vk.verify_strict(message, &sig).map_err(|_| {
        Error::coded(
            "sync_invalid_signature",
            "Envelope signature verification failed.",
        )
    })
}

/// Fixed-bucket padding: 1 KiB / 4 KiB / 16 KiB, and power-of-two buckets above 16 KiB.
pub fn padded_bucket_size(unpadded_len: usize) -> usize {
    let needed = unpadded_len.saturating_add(4); // 4-byte u32 LE length prefix
    if needed <= 1024 {
        1024
    } else if needed <= 4096 {
        4096
    } else if needed <= 16384 {
        16384
    } else {
        needed.next_power_of_two()
    }
}

fn pad_to_bucket(compressed: &[u8]) -> Result<Vec<u8>> {
    let len = u32::try_from(compressed.len())
        .map_err(|_| Error::coded("sync_payload_too_large", "Compressed payload exceeds u32."))?;
    let bucket = padded_bucket_size(compressed.len());
    let mut out = vec![0u8; bucket];
    out[..4].copy_from_slice(&len.to_le_bytes());
    out[4..4 + compressed.len()].copy_from_slice(compressed);
    Ok(out)
}

fn unpad_from_bucket(padded: &[u8]) -> Result<&[u8]> {
    if padded.len() < 4 {
        return Err(Error::coded(
            "sync_malformed_envelope",
            "Truncated padded payload.",
        ));
    }
    let len = u32::from_le_bytes([padded[0], padded[1], padded[2], padded[3]]) as usize;
    if 4 + len > padded.len() {
        return Err(Error::coded(
            "sync_malformed_envelope",
            "Invalid padded payload length.",
        ));
    }
    Ok(&padded[4..4 + len])
}

/// Decompresses exactly one zstd frame and nothing after it, with the output and the decoder's
/// window both capped (zip-bomb defense).
pub fn decompress_zstd_capped(compressed: &[u8], max_bytes: usize) -> Result<Vec<u8>> {
    let too_big = || {
        Error::coded(
            "sync_zip_bomb",
            "Decompressed envelope payload exceeded the safety limit.",
        )
    };
    let failed = || malformed("Failed to decompress zstd stream.");
    let declared = zstd::zstd_safe::get_frame_content_size(compressed)
        .map_err(|_| failed())?
        .map(|size| usize::try_from(size).unwrap_or(usize::MAX));
    if declared.is_some_and(|size| size > max_bytes) {
        return Err(too_big());
    }
    let mut decoder = zstd::stream::read::Decoder::with_buffer(compressed)
        .map_err(|_| failed())?
        .single_frame();
    // 2 MiB for a delta, 64 MiB for a snapshot.
    let window_log = if max_bytes <= MAX_DELTA_DECOMPRESSED_BYTES {
        21
    } else {
        26
    };
    decoder.window_log_max(window_log).map_err(|_| failed())?;

    let mut out = Vec::with_capacity(declared.unwrap_or(0));
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let read = decoder.read(&mut chunk).map_err(|_| failed())?;
        if read == 0 {
            break;
        }
        let needed = out.len().saturating_add(read);
        if needed > max_bytes {
            return Err(too_big());
        }
        if needed > out.capacity() {
            let target = needed.saturating_mul(2).min(max_bytes);
            out.reserve_exact(target - out.len());
        }
        out.extend_from_slice(&chunk[..read]);
    }
    if !decoder.finish().is_empty() {
        return Err(malformed("Unexpected bytes after the zstd frame."));
    }
    Ok(out)
}

fn compress_zstd(data: &[u8]) -> Result<Vec<u8>> {
    zstd::bulk::compress(data, 3)
        .map_err(|e| Error::Message(format!("Failed to compress sync payload: {e}")))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum DataEnvelopeKind {
    Delta = 1,
    Snapshot = 2,
    /// A peer's signed statement of the version it holds.
    Ack = 3,
}

impl DataEnvelopeKind {
    pub fn max_decompressed_bytes(self) -> usize {
        match self {
            Self::Delta => MAX_DELTA_DECOMPRESSED_BYTES,
            Self::Snapshot => MAX_SNAPSHOT_DECOMPRESSED_BYTES,
            Self::Ack => MAX_ACK_DECOMPRESSED_BYTES,
        }
    }

    /// Largest serialized envelope of this kind: the padded bucket of an incompressible
    /// payload, plus room for the AEAD tag and header.
    pub fn max_serialized_bytes(self) -> usize {
        padded_bucket_size(zstd::zstd_safe::compress_bound(
            self.max_decompressed_bytes(),
        )) + 512
    }
}

/// Header fields bound as AEAD AAD on every `DataEnvelope`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataEnvelopeHeader {
    pub magic: [u8; 4],
    pub format_version: u8,
    pub kind: DataEnvelopeKind,
    pub worksite_tag: [u8; 16],
    pub epoch: u64,
    pub epoch_id: [u8; 32],
    pub nonce: [u8; 24],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InnerBody {
    pub worksite_id: String,
    pub author_device_id: String,
    pub sync_schema_version: u32,
    pub parents: Vec<[u8; 32]>,
    pub crdt_bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SignedInner {
    body: InnerBody,
    signature: Vec<u8>, // exactly 64 bytes
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataEnvelope {
    pub header: DataEnvelopeHeader,
    pub ciphertext: Vec<u8>,
}

fn data_signature_transcript(
    worksite_id: &str,
    epoch: u64,
    epoch_id: &[u8; 32],
    kind: DataEnvelopeKind,
    body_bytes: &[u8],
) -> Vec<u8> {
    let mut buf = Vec::with_capacity(
        DATA_SIG_DOMAIN.len() + worksite_id.len() + 8 + 32 + 1 + body_bytes.len() + 4,
    );
    buf.extend_from_slice(DATA_SIG_DOMAIN);
    buf.extend_from_slice(&(worksite_id.len() as u32).to_le_bytes());
    buf.extend_from_slice(worksite_id.as_bytes());
    buf.extend_from_slice(&epoch.to_le_bytes());
    buf.extend_from_slice(epoch_id);
    buf.push(kind as u8);
    buf.extend_from_slice(body_bytes);
    buf
}

impl DataEnvelope {
    /// Size-capped canonical decoding of the outer envelope. Verifies and decrypts nothing.
    pub fn decode(serialized: &[u8]) -> Result<Self> {
        if serialized.len() > DataEnvelopeKind::Snapshot.max_serialized_bytes() {
            return Err(Error::coded(
                "sync_payload_too_large",
                "DataEnvelope exceeds the size limit.",
            ));
        }
        decode_canonical(serialized)
    }

    /// Seals, zstd-compresses, fixed-bucket-pads, signs, and AEAD-encrypts a `DataEnvelope`.
    #[allow(clippy::too_many_arguments)]
    pub fn seal(
        kind: DataEnvelopeKind,
        epoch: u64,
        epoch_id: [u8; 32],
        epoch_key: &EpochKey,
        author: &DeviceIdentity,
        worksite_id: &str,
        parents: Vec<[u8; 32]>,
        crdt_bytes: Vec<u8>,
    ) -> Result<(Self, Vec<u8>, [u8; 32])> {
        let body = InnerBody {
            worksite_id: worksite_id.to_owned(),
            author_device_id: author.device_id.clone(),
            sync_schema_version: SYNC_SCHEMA_VERSION,
            parents,
            crdt_bytes,
        };
        let body_bytes = postcard::to_allocvec(&body)
            .map_err(|e| Error::Message(format!("Failed to encode sync body: {e}")))?;
        let transcript =
            data_signature_transcript(worksite_id, epoch, &epoch_id, kind, &body_bytes);
        let signature = author.sign(&transcript).to_vec();

        let signed_inner = SignedInner { body, signature };
        let inner_bytes = postcard::to_allocvec(&signed_inner)
            .map_err(|e| Error::Message(format!("Failed to encode signed inner: {e}")))?;
        if inner_bytes.len() > kind.max_decompressed_bytes() {
            return Err(Error::coded(
                "sync_payload_too_large",
                "The payload is larger than any peer would open.",
            ));
        }
        let compressed = compress_zstd(&inner_bytes)?;
        let padded = pad_to_bucket(&compressed)?;

        let header = DataEnvelopeHeader {
            magic: DATA_ENVELOPE_MAGIC,
            format_version: ENVELOPE_FORMAT_VERSION,
            kind,
            worksite_tag: epoch_key.worksite_tag(),
            epoch,
            epoch_id,
            nonce: random_bytes::<24>()?,
        };
        let aad = postcard::to_allocvec(&(DATA_DOMAIN, &header))
            .map_err(|e| Error::Message(format!("Failed to encode envelope header: {e}")))?;

        let cipher = epoch_key.cipher(DATA_DOMAIN);
        let ciphertext = cipher
            .encrypt(
                &XNonce::from(header.nonce),
                Payload {
                    msg: &padded,
                    aad: &aad,
                },
            )
            .map_err(|_| Error::Message("Failed to encrypt DataEnvelope.".to_owned()))?;

        let envelope = Self { header, ciphertext };
        let serialized = postcard::to_allocvec(&envelope)
            .map_err(|e| Error::Message(format!("Failed to serialize DataEnvelope: {e}")))?;
        let envelope_id = *blake3::hash(&serialized).as_bytes();
        Ok((envelope, serialized, envelope_id))
    }

    /// Decrypts, enforces streaming zstd cap, verifies `worksite_tag`, AAD, active membership,
    /// and strict Ed25519 author signature.
    pub fn open(
        serialized: &[u8],
        expected_worksite_id: &str,
        expected_epoch: u64,
        expected_epoch_id: &[u8; 32],
        epoch_key: &EpochKey,
        registry: &MemberRegistry,
    ) -> Result<(DataEnvelopeHeader, InnerBody, [u8; 32])> {
        if serialized.len() > DataEnvelopeKind::Snapshot.max_serialized_bytes() {
            return Err(Error::coded(
                "sync_payload_too_large",
                "DataEnvelope exceeds the size limit.",
            ));
        }
        let envelope_id = *blake3::hash(serialized).as_bytes();
        let envelope: Self = decode_canonical(serialized)?;
        let header = envelope.header;
        if serialized.len() > header.kind.max_serialized_bytes() {
            return Err(Error::coded(
                "sync_payload_too_large",
                "DataEnvelope exceeds the size limit for its kind.",
            ));
        }
        if header.magic != DATA_ENVELOPE_MAGIC || header.format_version != ENVELOPE_FORMAT_VERSION {
            return Err(Error::coded(
                "sync_malformed_envelope",
                "Unsupported DataEnvelope magic or version.",
            ));
        }
        if header.epoch != expected_epoch
            || &header.epoch_id != expected_epoch_id
            || header.worksite_tag != epoch_key.worksite_tag()
        {
            return Err(Error::coded(
                "sync_epoch_mismatch",
                "DataEnvelope does not match the expected epoch.",
            ));
        }

        let aad = postcard::to_allocvec(&(DATA_DOMAIN, &header))
            .map_err(|_| Error::coded("sync_malformed_envelope", "Failed to encode header AAD."))?;
        let cipher = epoch_key.cipher(DATA_DOMAIN);
        let padded = Zeroizing::new(
            cipher
                .decrypt(
                    &XNonce::from(header.nonce),
                    Payload {
                        msg: &envelope.ciphertext,
                        aad: &aad,
                    },
                )
                .map_err(|_| {
                    Error::coded(
                        "sync_decrypt_failed",
                        "DataEnvelope AEAD decryption failed.",
                    )
                })?,
        );

        let compressed = unpad_from_bucket(&padded)?;
        let inner_bytes = Zeroizing::new(decompress_zstd_capped(
            compressed,
            header.kind.max_decompressed_bytes(),
        )?);
        let signed: SignedInner = decode_canonical(&inner_bytes)?;

        if signed.body.worksite_id != expected_worksite_id {
            return Err(Error::coded(
                "sync_worksite_mismatch",
                "DataEnvelope belongs to a different Worksite.",
            ));
        }
        let Some(author) = registry.active_peer(&signed.body.author_device_id) else {
            return Err(Error::coded(
                "sync_unauthorized_author",
                "DataEnvelope author is unknown or revoked.",
            ));
        };
        let sig_bytes: [u8; 64] = signed.signature.as_slice().try_into().map_err(|_| {
            Error::coded(
                "sync_invalid_signature",
                "Invalid Ed25519 signature length.",
            )
        })?;
        let body_bytes = postcard::to_allocvec(&signed.body)
            .map_err(|_| Error::coded("sync_malformed_envelope", "Failed to re-encode body."))?;
        let transcript = data_signature_transcript(
            &signed.body.worksite_id,
            header.epoch,
            &header.epoch_id,
            header.kind,
            &body_bytes,
        );
        verify_ed25519(&author.ed25519_public_key, &transcript, &sig_bytes)?;

        check_schema(signed.body.sync_schema_version)?;
        Ok((header, signed.body, envelope_id))
    }
}

/// Per-recipient X25519 + XChaCha20-Poly1305 sealed box wrapping `epoch_key[new_epoch]`,
/// with `(worksite_id, new_epoch, prev_epoch_ids, recipient_device_id, recipient_x25519_pk)` as AAD.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SealedEpochKeyBox {
    pub recipient_device_id: String,
    pub ephemeral_x25519_pk: [u8; 32],
    pub nonce: [u8; 24],
    pub ciphertext: Vec<u8>,
}

fn sealed_box_key(
    domain: &str,
    shared: &[u8; 32],
    ephemeral_pk: &[u8; 32],
    recipient_pk: &[u8; 32],
) -> Zeroizing<[u8; 32]> {
    let mut kdf = blake3::Hasher::new_derive_key(domain);
    kdf.update(SEALED_BOX_PURPOSE);
    kdf.update(shared);
    kdf.update(ephemeral_pk);
    kdf.update(recipient_pk);
    Zeroizing::new(*kdf.finalize().as_bytes())
}

fn sealed_box_aad(
    domain: &str,
    worksite_id: &str,
    new_epoch: u64,
    prev_epoch_ids: &[[u8; 32]],
    recipient_device_id: &str,
    recipient_x25519_pk: &[u8; 32],
) -> Result<Vec<u8>> {
    postcard::to_allocvec(&(
        domain,
        worksite_id,
        new_epoch,
        prev_epoch_ids,
        recipient_device_id,
        recipient_x25519_pk,
    ))
    .map_err(|e| Error::Message(format!("Failed to encode sealed-box AAD: {e}")))
}

pub fn seal_epoch_key_for_recipient(
    worksite_id: &str,
    new_epoch: u64,
    prev_epoch_ids: &[[u8; 32]],
    recipient_device_id: &str,
    recipient_x25519_pk: &[u8; 32],
    new_epoch_key: &EpochKey,
) -> Result<SealedEpochKeyBox> {
    seal_box(
        SEALED_BOX_KDF_CONTEXT,
        worksite_id,
        new_epoch,
        prev_epoch_ids,
        recipient_device_id,
        recipient_x25519_pk,
        new_epoch_key,
    )
}
fn seal_box(
    domain: &str,
    worksite_id: &str,
    new_epoch: u64,
    prev_epoch_ids: &[[u8; 32]],
    recipient_device_id: &str,
    recipient_x25519_pk: &[u8; 32],
    new_epoch_key: &EpochKey,
) -> Result<SealedEpochKeyBox> {
    let eph_secret_bytes = Zeroizing::new(random_bytes::<32>()?);
    let eph_secret = X25519StaticSecret::from(*eph_secret_bytes);
    let eph_public = X25519PublicKey::from(&eph_secret).to_bytes();
    let shared = contributory_dh(&eph_secret, recipient_x25519_pk)?;
    let wrap_key = sealed_box_key(domain, &shared, &eph_public, recipient_x25519_pk);
    let nonce = random_bytes::<24>()?;
    let aad = sealed_box_aad(
        domain,
        worksite_id,
        new_epoch,
        prev_epoch_ids,
        recipient_device_id,
        recipient_x25519_pk,
    )?;

    let cipher = XChaCha20Poly1305::new((&*wrap_key).into());
    let ciphertext = cipher
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: new_epoch_key.as_bytes().as_slice(),
                aad: &aad,
            },
        )
        .map_err(|_| Error::Message("Failed to seal epoch key box.".to_owned()))?;

    Ok(SealedEpochKeyBox {
        recipient_device_id: recipient_device_id.to_owned(),
        ephemeral_x25519_pk: eph_public,
        nonce,
        ciphertext,
    })
}

pub fn open_sealed_epoch_key_box(
    sealed: &SealedEpochKeyBox,
    worksite_id: &str,
    new_epoch: u64,
    prev_epoch_ids: &[[u8; 32]],
    recipient: &DeviceIdentity,
) -> Result<EpochKey> {
    open_box(
        SEALED_BOX_KDF_CONTEXT,
        sealed,
        worksite_id,
        new_epoch,
        prev_epoch_ids,
        recipient,
    )
}
fn open_box(
    domain: &str,
    sealed: &SealedEpochKeyBox,
    worksite_id: &str,
    new_epoch: u64,
    prev_epoch_ids: &[[u8; 32]],
    recipient: &DeviceIdentity,
) -> Result<EpochKey> {
    if sealed.recipient_device_id != recipient.device_id {
        return Err(Error::coded(
            "sync_recipient_mismatch",
            "Sealed epoch key box is addressed to a different device.",
        ));
    }
    let shared = recipient.dh_x25519(&sealed.ephemeral_x25519_pk)?;
    let wrap_key = sealed_box_key(
        domain,
        &shared,
        &sealed.ephemeral_x25519_pk,
        &recipient.x25519_public_key(),
    );
    let aad = sealed_box_aad(
        domain,
        worksite_id,
        new_epoch,
        prev_epoch_ids,
        &recipient.device_id,
        &recipient.x25519_public_key(),
    )?;
    let cipher = XChaCha20Poly1305::new((&*wrap_key).into());
    let raw = Zeroizing::new(
        cipher
            .decrypt(
                &XNonce::from(sealed.nonce),
                Payload {
                    msg: &sealed.ciphertext,
                    aad: &aad,
                },
            )
            .map_err(|_| Error::coded("sync_decrypt_failed", "Sealed box decryption failed."))?,
    );
    let bytes: [u8; 32] = raw
        .as_slice()
        .try_into()
        .map_err(|_| Error::coded("sync_malformed_envelope", "Invalid epoch key length."))?;
    Ok(EpochKey::from_bytes(bytes))
}

/// Encrypted strictly under `epoch_key[new_epoch]` inside `KeyRotationEnvelope` so revoked
/// devices cannot inspect updated membership, new Dropbox folder IDs, or rotated `.onion` keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncryptedMembershipPayload {
    pub member_registry: MemberRegistry,
    pub revocation_cutoff_frontier: Vec<u8>,
    pub dropbox_shared_folder_id: Option<String>,
}

/// Canonical payload covered in full by the signer's whole-envelope Ed25519 signature
/// (including every recipient's sealed box).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyRotationPayload {
    pub magic: [u8; 4],
    pub format_version: u8,
    pub worksite_id: String,
    pub prev_epoch: u64,
    pub prev_epoch_ids: Vec<[u8; 32]>,
    pub new_epoch: u64,
    pub signer_device_id: String,
    pub revoked_device_ids: Vec<String>,
    pub encrypted_membership_nonce: [u8; 24],
    pub encrypted_membership_ciphertext: Vec<u8>,
    pub sealed_boxes: Vec<SealedEpochKeyBox>,
}

/// Signed equal-peer key rotation envelope. `epoch_id = BLAKE3(serialized_envelope)` is a
/// content-addressed parent pointer and is NEVER used as a tie-breaker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyRotationEnvelope {
    pub payload: KeyRotationPayload,
    pub signature: Vec<u8>, // 64-byte Ed25519 signature over KEY_ROTATION_SIG_DOMAIN || postcard(payload)
}

/// A rotation whose signature and signed, unencrypted fields have been checked. It needs no
/// sealed box, so a device a branch revokes can still see the conflict.
#[derive(Debug, Clone)]
pub struct VerifiedRotation {
    pub epoch_id: [u8; 32],
    pub payload: KeyRotationPayload,
}

#[derive(Debug, Clone)]
pub struct OpenedKeyRotation {
    pub epoch_id: [u8; 32],
    pub payload: KeyRotationPayload,
    pub new_epoch_key: EpochKey,
    pub membership: EncryptedMembershipPayload,
}

fn key_rotation_transcript(payload_bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(KEY_ROTATION_SIG_DOMAIN.len() + payload_bytes.len());
    out.extend_from_slice(KEY_ROTATION_SIG_DOMAIN);
    out.extend_from_slice(payload_bytes);
    out
}

impl KeyRotationEnvelope {
    #[allow(clippy::too_many_arguments)]
    pub fn seal(
        worksite_id: &str,
        prev_epoch: u64,
        mut prev_epoch_ids: Vec<[u8; 32]>,
        new_epoch: u64,
        signer: &DeviceIdentity,
        new_epoch_key: &EpochKey,
        new_registry: &MemberRegistry,
        revoked_in_this_step: &[String],
        revocation_cutoff_frontier: Vec<u8>,
        dropbox_shared_folder_id: Option<String>,
    ) -> Result<(Self, Vec<u8>, [u8; 32])> {
        prev_epoch_ids.sort();
        prev_epoch_ids.dedup();

        let mut revoked_device_ids: Vec<String> = revoked_in_this_step.to_vec();
        revoked_device_ids.sort();
        revoked_device_ids.dedup();

        let membership = EncryptedMembershipPayload {
            member_registry: new_registry.clone(),
            revocation_cutoff_frontier,
            dropbox_shared_folder_id,
        };
        let membership_bytes = postcard::to_allocvec(&membership)
            .map_err(|e| Error::Message(format!("Failed to encode membership payload: {e}")))?;
        let membership_nonce = random_bytes::<24>()?;
        let membership_aad =
            postcard::to_allocvec(&(MEMBERSHIP_DOMAIN, worksite_id, new_epoch, &prev_epoch_ids))
                .map_err(|e| Error::Message(format!("Failed to encode membership AAD: {e}")))?;
        let cipher = new_epoch_key.cipher(MEMBERSHIP_DOMAIN);
        let encrypted_membership_ciphertext = cipher
            .encrypt(
                &XNonce::from(membership_nonce),
                Payload {
                    msg: &membership_bytes,
                    aad: &membership_aad,
                },
            )
            .map_err(|_| Error::Message("Failed to encrypt membership payload.".to_owned()))?;

        // Build per-recipient sealed boxes for every remaining active peer in deterministic order.
        let mut sealed_boxes = Vec::with_capacity(new_registry.active_peers.len());
        for peer in new_registry.active_peers.values() {
            if new_registry.revoked_device_ids.contains(&peer.device_id) {
                continue;
            }
            sealed_boxes.push(seal_epoch_key_for_recipient(
                worksite_id,
                new_epoch,
                &prev_epoch_ids,
                &peer.device_id,
                &peer.x25519_public_key,
                new_epoch_key,
            )?);
        }

        let payload = KeyRotationPayload {
            magic: KEY_ROTATION_MAGIC,
            format_version: ENVELOPE_FORMAT_VERSION,
            worksite_id: worksite_id.to_owned(),
            prev_epoch,
            prev_epoch_ids,
            new_epoch,
            signer_device_id: signer.device_id.clone(),
            revoked_device_ids,
            encrypted_membership_nonce: membership_nonce,
            encrypted_membership_ciphertext,
            sealed_boxes,
        };
        let payload_bytes = postcard::to_allocvec(&payload)
            .map_err(|e| Error::Message(format!("Failed to encode rotation payload: {e}")))?;
        let transcript = key_rotation_transcript(&payload_bytes);
        let signature = signer.sign(&transcript).to_vec();

        let envelope = Self { payload, signature };
        let serialized = postcard::to_allocvec(&envelope)
            .map_err(|e| Error::Message(format!("Failed to serialize KeyRotationEnvelope: {e}")))?;
        let epoch_id = *blake3::hash(&serialized).as_bytes();
        Ok((envelope, serialized, epoch_id))
    }

    /// Checks everything that is signed in the clear: canonical encoding, lineage shape, the
    /// signer (an active peer of `signers`), its signature, and that every surviving member of
    /// `signers` was sent a sealed box while no revoked device was.
    pub fn verify_outer(
        serialized: &[u8],
        expected_worksite_id: &str,
        signers: &MemberRegistry,
    ) -> Result<VerifiedRotation> {
        let envelope = Self::decode(serialized)?;
        let payload = envelope.payload;
        if payload.magic != KEY_ROTATION_MAGIC || payload.format_version != ENVELOPE_FORMAT_VERSION
        {
            return Err(malformed(
                "Unsupported KeyRotationEnvelope magic or version.",
            ));
        }
        if payload.worksite_id != expected_worksite_id {
            return Err(Error::coded(
                "sync_worksite_mismatch",
                "KeyRotationEnvelope belongs to a different Worksite.",
            ));
        }
        let Some(signer) = signers.active_peer(&payload.signer_device_id) else {
            return Err(Error::coded(
                "sync_unauthorized_signer",
                "KeyRotationEnvelope signer is not an active peer of the epoch it follows.",
            ));
        };
        let sig_bytes: [u8; 64] = envelope.signature.as_slice().try_into().map_err(|_| {
            Error::coded(
                "sync_invalid_signature",
                "Invalid Ed25519 signature length.",
            )
        })?;
        let payload_bytes = postcard::to_allocvec(&payload)
            .map_err(|_| malformed("Failed to re-encode payload."))?;
        let transcript = key_rotation_transcript(&payload_bytes);
        verify_ed25519(&signer.ed25519_public_key, &transcript, &sig_bytes)?;

        // Epochs are stored as SQLite integers.
        if payload.new_epoch > i64::MAX as u64
            || Some(payload.new_epoch) != payload.prev_epoch.checked_add(1)
        {
            return Err(Error::coded(
                "sync_lineage_mismatch",
                "A rotation must advance exactly one epoch.",
            ));
        }
        let strictly_sorted = payload.prev_epoch_ids.windows(2).all(|w| w[0] < w[1])
            && payload.revoked_device_ids.windows(2).all(|w| w[0] < w[1]);
        let mut recipients = BTreeSet::new();
        let recipients_ok = payload.sealed_boxes.iter().all(|sealed| {
            let id = &sealed.recipient_device_id;
            recipients.insert(id.clone())
                && !payload.revoked_device_ids.contains(id)
                && !signers.revoked_device_ids.contains(id)
        });
        let nobody_dropped = signers
            .active_peers
            .keys()
            .all(|id| payload.revoked_device_ids.contains(id) || recipients.contains(id));
        if payload.prev_epoch_ids.is_empty()
            || !strictly_sorted
            || !recipients_ok
            || !nobody_dropped
        {
            return Err(Error::coded(
                "sync_invalid_registry",
                "Rotation recipients or revocations are inconsistent.",
            ));
        }

        Ok(VerifiedRotation {
            epoch_id: *blake3::hash(serialized).as_bytes(),
            payload,
        })
    }

    /// Unwraps this device's sealed box and decrypts the new membership, whose active peers
    /// must be exactly the sealed-box recipients.
    pub fn unwrap_for_self(
        verified: VerifiedRotation,
        recipient: &DeviceIdentity,
    ) -> Result<OpenedKeyRotation> {
        let VerifiedRotation { epoch_id, payload } = verified;
        let sealed = payload
            .sealed_boxes
            .iter()
            .find(|b| b.recipient_device_id == recipient.device_id)
            .ok_or_else(|| {
                Error::coded(
                    "sync_recipient_revoked_or_missing",
                    "This device has no sealed box in the key rotation envelope.",
                )
            })?;

        let new_epoch_key = open_sealed_epoch_key_box(
            sealed,
            &payload.worksite_id,
            payload.new_epoch,
            &payload.prev_epoch_ids,
            recipient,
        )?;

        let membership_aad = postcard::to_allocvec(&(
            MEMBERSHIP_DOMAIN,
            &payload.worksite_id,
            payload.new_epoch,
            &payload.prev_epoch_ids,
        ))
        .map_err(|_| malformed("Failed to encode membership AAD."))?;
        let cipher = new_epoch_key.cipher(MEMBERSHIP_DOMAIN);
        let membership_bytes = Zeroizing::new(
            cipher
                .decrypt(
                    &XNonce::from(payload.encrypted_membership_nonce),
                    Payload {
                        msg: &payload.encrypted_membership_ciphertext,
                        aad: &membership_aad,
                    },
                )
                .map_err(|_| {
                    Error::coded(
                        "sync_decrypt_failed",
                        "Encrypted membership decryption failed.",
                    )
                })?,
        );
        let membership: EncryptedMembershipPayload = decode_canonical(&membership_bytes)?;
        membership.member_registry.validate()?;
        let recipients: BTreeSet<&String> = payload
            .sealed_boxes
            .iter()
            .map(|b| &b.recipient_device_id)
            .collect();
        if !recipients
            .into_iter()
            .eq(membership.member_registry.active_peers.keys())
        {
            return Err(Error::coded(
                "sync_invalid_registry",
                "Sealed boxes do not match the new membership.",
            ));
        }

        Ok(OpenedKeyRotation {
            epoch_id,
            payload,
            new_epoch_key,
            membership,
        })
    }

    /// Verifies and opens a rotation that follows `prev_registry`.
    pub fn verify_and_open(
        serialized: &[u8],
        expected_worksite_id: &str,
        prev_registry: &MemberRegistry,
        recipient: &DeviceIdentity,
    ) -> Result<OpenedKeyRotation> {
        let verified = Self::verify_outer(serialized, expected_worksite_id, prev_registry)?;
        let opened = Self::unwrap_for_self(verified, recipient)?;
        prev_registry.validate_successor(
            &opened.membership.member_registry,
            &opened.payload.revoked_device_ids,
        )?;
        Ok(opened)
    }

    /// Size-capped canonical decoding of untrusted bytes. Verifies nothing.
    pub fn decode(serialized: &[u8]) -> Result<Self> {
        if serialized.len() > MAX_ROTATION_BYTES {
            return Err(Error::coded(
                "sync_payload_too_large",
                "KeyRotationEnvelope exceeds the size limit.",
            ));
        }
        decode_canonical(serialized)
    }

    pub fn revokes(&self, device_id: &str) -> bool {
        self.payload
            .revoked_device_ids
            .iter()
            .any(|id| id == device_id)
    }
}

/// Why two branches from the same parent cannot be merged automatically, if they cannot.
/// Ties are never broken on `epoch_id`, which is grindable.
pub fn rotation_conflict(a: &KeyRotationPayload, b: &KeyRotationPayload) -> Option<&'static str> {
    if a.signer_device_id == b.signer_device_id {
        return Some("signer_equivocation");
    }
    let a_revokes_b = a.revoked_device_ids.contains(&b.signer_device_id);
    let b_revokes_a = b.revoked_device_ids.contains(&a.signer_device_id);
    match (a_revokes_b, b_revokes_a) {
        (true, true) => Some("mutual_peer_revocation"),
        (false, false) => None,
        _ => Some("cross_branch_signer_revocation"),
    }
}

/// Every device revoked by any of the branches.
pub fn revoked_by_any(branches: &[&KeyRotationPayload]) -> Vec<String> {
    branches
        .iter()
        .flat_map(|branch| branch.revoked_device_ids.iter().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// The one device that mints the merge: the smallest id among the members of the fork point
/// that no branch revokes. Every such device holds a sealed box in every branch.
pub fn elected_merger(fork: &MemberRegistry, branches: &[&KeyRotationPayload]) -> Option<String> {
    let revoked = revoked_by_any(branches);
    fork.active_peers
        .keys()
        .find(|id| !revoked.contains(id))
        .cloned()
}

/// The membership after merging `branches`: the fork point plus every branch's additions,
/// minus every revocation. A record one branch changed keeps the change; if several did, the
/// branch with the smallest signer id wins.
pub fn merged_registry(
    fork: &MemberRegistry,
    branches: &[OpenedKeyRotation],
) -> Result<MemberRegistry> {
    let mut ordered: Vec<&OpenedKeyRotation> = branches.iter().collect();
    ordered.sort_by(|a, b| a.payload.signer_device_id.cmp(&b.payload.signer_device_id));
    let mut merged = fork.clone();
    for branch in &ordered {
        for (id, name) in &branch.membership.member_registry.revoked_peer_names {
            if !name.is_empty() {
                merged
                    .revoked_peer_names
                    .entry(id.clone())
                    .or_insert_with(|| name.clone());
            }
        }
        for (id, peer) in &branch.membership.member_registry.active_peers {
            match merged.active_peers.get(id) {
                None => {
                    merged.active_peers.insert(id.clone(), peer.clone());
                }
                Some(current) => {
                    if current.ed25519_public_key != peer.ed25519_public_key
                        || current.x25519_public_key != peer.x25519_public_key
                    {
                        return Err(Error::coded(
                            "sync_invalid_registry",
                            "Two branches enrolled different keys under one device id.",
                        ));
                    }
                    if fork.active_peers.get(id) == Some(current) && current != peer {
                        merged.active_peers.insert(id.clone(), peer.clone());
                    }
                }
            }
        }
    }
    let payloads: Vec<&KeyRotationPayload> = branches.iter().map(|b| &b.payload).collect();
    for id in revoked_by_any(&payloads) {
        merged.revoke_peer(&id);
        // Only operations covered by every removing branch survive.
        let mut limit: Option<loro::VersionVector> = None;
        for branch in branches
            .iter()
            .filter(|b| b.payload.revoked_device_ids.contains(&id))
        {
            let vv = branch
                .membership
                .member_registry
                .cutoffs
                .get(&id)
                .map(|bytes| {
                    loro::VersionVector::decode(bytes).map_err(|_| malformed("Invalid cutoff."))
                })
                .transpose()?
                .unwrap_or_default();
            limit = Some(limit.map_or_else(|| vv.clone(), |previous| previous.intersection(&vv)));
        }
        if let Some(vv) = limit {
            merged.cutoffs.insert(id, vv.encode());
        }
    }
    Ok(merged)
}

/// MAC-bound JoinRequest binding `(worksite_tag, joiner_device_id, joiner_ed25519_pk,
/// joiner_x25519_pk, joiner_nonce)` under `bootstrap_secret`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinRequest {
    pub worksite_tag: [u8; 16],
    pub joiner_device_id: String,
    pub joiner_device_name: String,
    pub joiner_ed25519_pk: [u8; 32],
    pub joiner_x25519_pk: [u8; 32],
    pub arti_client_auth_public_key: Option<[u8; 32]>,
    pub dropbox_account_id: Option<String>,
    pub arti_onion_address: Option<String>,
    pub joiner_nonce: [u8; 32],
    pub mac: [u8; 32],
}

#[allow(clippy::too_many_arguments)]
fn join_request_mac(
    bootstrap_secret: &BootstrapSecret,
    worksite_tag: &[u8; 16],
    joiner_device_id: &str,
    joiner_device_name: &str,
    joiner_ed25519_pk: &[u8; 32],
    joiner_x25519_pk: &[u8; 32],
    enrollment: (Option<[u8; 32]>, Option<&str>, Option<&str>),
    joiner_nonce: &[u8; 32],
) -> Result<blake3::Hash> {
    let encoded = postcard::to_allocvec(&(
        worksite_tag,
        joiner_device_id,
        joiner_device_name,
        joiner_ed25519_pk,
        joiner_x25519_pk,
        enrollment,
        joiner_nonce,
    ))
    .map_err(|e| Error::Message(format!("Failed to encode JoinRequest MAC input: {e}")))?;
    let mut hasher = blake3::Hasher::new_keyed(bootstrap_secret.as_bytes());
    hasher.update(JOIN_REQUEST_MAC_DOMAIN);
    hasher.update(&encoded);
    Ok(hasher.finalize())
}

impl JoinRequest {
    pub fn create(
        worksite_tag: [u8; 16],
        joiner: &DeviceIdentity,
        bootstrap_secret: &BootstrapSecret,
    ) -> Result<Self> {
        Self::create_with_transport(worksite_tag, joiner, bootstrap_secret, None, None)
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        let bytes = postcard::to_allocvec(self).map_err(|_| malformed("Invalid request."))?;
        Self::decode(&bytes)?;
        Ok(bytes)
    }

    pub fn create_with_transport(
        worksite_tag: [u8; 16],
        joiner: &DeviceIdentity,
        bootstrap_secret: &BootstrapSecret,
        arti_client_auth_public_key: Option<[u8; 32]>,
        dropbox_account_id: Option<String>,
    ) -> Result<Self> {
        Self::with_endpoint(
            worksite_tag,
            joiner,
            bootstrap_secret,
            arti_client_auth_public_key,
            dropbox_account_id,
            None,
        )
    }
    pub fn with_endpoint(
        worksite_tag: [u8; 16],
        joiner: &DeviceIdentity,
        bootstrap_secret: &BootstrapSecret,
        arti_client_auth_public_key: Option<[u8; 32]>,
        dropbox_account_id: Option<String>,
        arti_onion_address: Option<String>,
    ) -> Result<Self> {
        let joiner_nonce = random_bytes::<32>()?;
        let joiner_ed25519_pk = joiner.ed25519_public_key();
        let joiner_x25519_pk = joiner.x25519_public_key();
        let joiner_device_name = sanitize_or_default_device_name(&joiner.device_name);
        let mac = join_request_mac(
            bootstrap_secret,
            &worksite_tag,
            &joiner.device_id,
            &joiner_device_name,
            &joiner_ed25519_pk,
            &joiner_x25519_pk,
            (
                arti_client_auth_public_key,
                dropbox_account_id.as_deref(),
                arti_onion_address.as_deref(),
            ),
            &joiner_nonce,
        )?;
        Ok(Self {
            worksite_tag,
            joiner_device_id: joiner.device_id.clone(),
            joiner_device_name,
            joiner_ed25519_pk,
            joiner_x25519_pk,
            arti_client_auth_public_key,
            dropbox_account_id,
            arti_onion_address,
            joiner_nonce,
            mac: *mac.as_bytes(),
        })
    }

    pub fn verify(
        &self,
        expected_worksite_tag: &[u8; 16],
        bootstrap_secret: &BootstrapSecret,
    ) -> Result<()> {
        if &self.worksite_tag != expected_worksite_tag {
            return Err(Error::coded(
                "sync_invite_mismatch",
                "JoinRequest worksite_tag does not match the invite.",
            ));
        }
        let expected = join_request_mac(
            bootstrap_secret,
            &self.worksite_tag,
            &self.joiner_device_id,
            &self.joiner_device_name,
            &self.joiner_ed25519_pk,
            &self.joiner_x25519_pk,
            (
                self.arti_client_auth_public_key,
                self.dropbox_account_id.as_deref(),
                self.arti_onion_address.as_deref(),
            ),
            &self.joiner_nonce,
        )?;
        // `blake3::Hash::eq` compares in constant time.
        if expected != blake3::Hash::from_bytes(self.mac) {
            return Err(Error::coded(
                "sync_invalid_join_mac",
                "JoinRequest MAC verification failed.",
            ));
        }
        // The MAC only proves possession of the invite; the holder chose these freely.
        validate_device_id(&self.joiner_device_id)?;
        validate_device_name(&self.joiner_device_name)?;
        if let Some(key) = self.arti_client_auth_public_key {
            validate_peer_keys(&self.joiner_ed25519_pk, &key)?;
        }
        validate_peer_keys(&self.joiner_ed25519_pk, &self.joiner_x25519_pk)
    }

    /// Size-capped canonical decoding of untrusted bytes. Verifies nothing.
    pub fn decode(serialized: &[u8]) -> Result<Self> {
        if serialized.len() > MAX_JOIN_REQUEST_BYTES {
            return Err(Error::coded(
                "sync_payload_too_large",
                "JoinRequest exceeds the size limit.",
            ));
        }
        decode_canonical(serialized)
    }

    /// The registry record this request asks for.
    pub fn peer_record(&self) -> PeerRecord {
        PeerRecord {
            device_id: self.joiner_device_id.clone(),
            device_name: self.joiner_device_name.clone(),
            ed25519_public_key: self.joiner_ed25519_pk,
            x25519_public_key: self.joiner_x25519_pk,
            dropbox_account_id: self.dropbox_account_id.clone(),
            arti_onion_address: self.arti_onion_address.clone(),
            arti_client_auth_public_key: self.arti_client_auth_public_key,
        }
    }
}

/// Deterministic six-digit Join Safety Number (`NNN NNN`) shared by the joiner and inviter.
pub fn join_safety_number(request: &JoinRequest) -> Result<String> {
    let encoded = postcard::to_allocvec(&(
        request.worksite_tag,
        &request.joiner_device_id,
        &request.joiner_ed25519_pk,
        &request.joiner_x25519_pk,
        &request.joiner_nonce,
    ))
    .map_err(|e| Error::Message(format!("Failed to encode join safety input: {e}")))?;
    Ok(safety_number_for(JOIN_SAFETY_DOMAIN, &encoded))
}

/// The inviter's signed list of who may approve one invite: every member at invite time, so
/// approval does not depend on the inviter staying online. Holding the invite alone is not
/// enough to forge it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviterDelegation {
    pub worksite_id: String,
    pub worksite_tag: [u8; 16],
    pub secret_commitment: [u8; 32],
    pub approvers: BTreeMap<String, [u8; 32]>,
    pub signature: Vec<u8>,
}

impl InviterDelegation {
    fn transcript(&self) -> Result<Vec<u8>> {
        let mut out = DELEGATION_SIG_DOMAIN.to_vec();
        out.extend(
            postcard::to_allocvec(&(
                &self.worksite_id,
                &self.worksite_tag,
                &self.secret_commitment,
                &self.approvers,
            ))
            .map_err(|e| Error::Message(format!("Failed to encode delegation: {e}")))?,
        );
        Ok(out)
    }

    pub fn sign(
        worksite_id: &str,
        worksite_tag: [u8; 16],
        bootstrap_secret: &BootstrapSecret,
        registry: &MemberRegistry,
        inviter: &DeviceIdentity,
    ) -> Result<Self> {
        let mut delegation = Self {
            worksite_id: worksite_id.to_owned(),
            worksite_tag,
            secret_commitment: blake3::derive_key(
                DELEGATION_SECRET_CONTEXT,
                bootstrap_secret.as_bytes(),
            ),
            approvers: registry
                .active_peers
                .iter()
                .map(|(id, peer)| (id.clone(), peer.ed25519_public_key))
                .collect(),
            signature: Vec::new(),
        };
        delegation.signature = inviter.sign(&delegation.transcript()?).to_vec();
        Ok(delegation)
    }

    fn verify(
        &self,
        inviter_ed25519_pk: &[u8; 32],
        bootstrap_secret: &BootstrapSecret,
    ) -> Result<()> {
        let signature: [u8; 64] = self.signature.as_slice().try_into().map_err(|_| {
            Error::coded(
                "sync_invalid_signature",
                "Invalid Ed25519 signature length.",
            )
        })?;
        verify_ed25519(inviter_ed25519_pk, &self.transcript()?, &signature)?;
        let commitment = blake3::derive_key(DELEGATION_SECRET_CONTEXT, bootstrap_secret.as_bytes());
        if blake3::Hash::from_bytes(commitment) != blake3::Hash::from_bytes(self.secret_commitment)
        {
            return Err(Error::coded(
                "sync_invite_mismatch",
                "The delegation belongs to another invite.",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinApprovalPayload {
    /// The signed starting epoch may differ from the invite epoch after enrollment.
    pub starting_tag: [u8; 16],
    pub worksite_id: String,
    pub worksite_tag: [u8; 16],
    pub epoch: u64,
    pub epoch_id: [u8; 32],
    pub approver_device_id: String,
    pub joiner_device_id: String,
    pub joiner_nonce: [u8; 32],
    pub sealed_epoch_key: SealedEpochKeyBox,
    pub delegation: InviterDelegation,
    pub registry_nonce: [u8; 24],
    /// The member registry, joiner included, encrypted under the epoch key.
    pub encrypted_registry: Vec<u8>,
    pub encrypted_snapshot: Vec<u8>,
    pub binding_mac: [u8; 32],
}

/// Signed equal-peer `JoinApproval` binding `bootstrap_secret` and `joiner_nonce`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinApproval {
    pub payload: JoinApprovalPayload,
    pub signature: Vec<u8>,
}

/// What a joiner learns from a verified approval.
#[derive(Debug, Clone)]
pub struct UnwrappedApproval {
    pub epoch_key: EpochKey,
    pub registry: MemberRegistry,
}

fn join_approval_mac(
    bootstrap_secret: &BootstrapSecret,
    payload: &JoinApprovalPayload,
) -> Result<blake3::Hash> {
    let mut unbound = payload.clone();
    unbound.binding_mac = [0u8; 32];
    let encoded = postcard::to_allocvec(&unbound)
        .map_err(|e| Error::Message(format!("Failed to encode JoinApproval MAC input: {e}")))?;
    let mut hasher = blake3::Hasher::new_keyed(bootstrap_secret.as_bytes());
    hasher.update(JOIN_APPROVAL_MAC_DOMAIN);
    hasher.update(&encoded);
    Ok(hasher.finalize())
}

fn join_approval_transcript(payload_bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(JOIN_APPROVAL_SIG_DOMAIN.len() + payload_bytes.len());
    out.extend_from_slice(JOIN_APPROVAL_SIG_DOMAIN);
    out.extend_from_slice(payload_bytes);
    out
}

fn registry_aad(worksite_id: &str, epoch: u64, joiner_device_id: &str) -> Result<Vec<u8>> {
    postcard::to_allocvec(&(REGISTRY_DOMAIN, worksite_id, epoch, joiner_device_id))
        .map_err(|e| Error::Message(format!("Failed to encode registry AAD: {e}")))
}

fn not_an_approver() -> Error {
    Error::coded(
        "sync_unauthorized_approver",
        "The approving device may not approve this invite.",
    )
}

impl JoinApproval {
    pub fn encode(&self) -> Result<Vec<u8>> {
        let bytes = postcard::to_allocvec(self).map_err(|_| malformed("Invalid approval."))?;
        Self::decode(&bytes)?;
        Ok(bytes)
    }

    /// Any active peer listed in `delegation` approves; `registry` already holds the joiner.
    #[allow(clippy::too_many_arguments)]
    pub fn approve(
        request: &JoinRequest,
        worksite_id: &str,
        epoch: u64,
        epoch_id: [u8; 32],
        epoch_key: &EpochKey,
        bootstrap_secret: &BootstrapSecret,
        approver: &DeviceIdentity,
        delegation: &InviterDelegation,
        registry: &MemberRegistry,
        snapshot: Vec<u8>,
    ) -> Result<Self> {
        let worksite_tag = delegation.worksite_tag;
        request.verify(&worksite_tag, bootstrap_secret)?;
        let listed = delegation.approvers.get(&approver.device_id);
        if listed != Some(&approver.ed25519_public_key())
            || registry.active_peer(&approver.device_id).is_none()
        {
            return Err(not_an_approver());
        }

        let sealed_epoch_key = seal_box(
            JOIN_BOX,
            worksite_id,
            epoch,
            &[epoch_id],
            &request.joiner_device_id,
            &request.joiner_x25519_pk,
            epoch_key,
        )?;
        let registry_nonce = random_bytes::<24>()?;
        let registry_bytes = postcard::to_allocvec(registry)
            .map_err(|e| Error::Message(format!("Failed to encode member_registry: {e}")))?;
        let encrypted_registry = epoch_key
            .cipher(REGISTRY_DOMAIN)
            .encrypt(
                &XNonce::from(registry_nonce),
                Payload {
                    msg: &registry_bytes,
                    aad: &registry_aad(worksite_id, epoch, &request.joiner_device_id)?,
                },
            )
            .map_err(|_| Error::Message("Failed to encrypt member registry.".to_owned()))?;

        let (_, encrypted_snapshot, _) = DataEnvelope::seal(
            DataEnvelopeKind::Snapshot,
            epoch,
            epoch_id,
            epoch_key,
            approver,
            worksite_id,
            vec![],
            snapshot,
        )?;
        let mut payload = JoinApprovalPayload {
            starting_tag: epoch_key.worksite_tag(),
            worksite_id: worksite_id.to_owned(),
            worksite_tag,
            epoch,
            epoch_id,
            approver_device_id: approver.device_id.clone(),
            joiner_device_id: request.joiner_device_id.clone(),
            joiner_nonce: request.joiner_nonce,
            sealed_epoch_key,
            delegation: delegation.clone(),
            registry_nonce,
            encrypted_registry,
            encrypted_snapshot,
            binding_mac: [0u8; 32],
        };
        payload.binding_mac = *join_approval_mac(bootstrap_secret, &payload)?.as_bytes();
        let payload_bytes = postcard::to_allocvec(&payload)
            .map_err(|e| Error::Message(format!("Failed to encode JoinApproval: {e}")))?;
        let signature = approver
            .sign(&join_approval_transcript(&payload_bytes))
            .to_vec();
        Ok(Self { payload, signature })
    }

    /// Size-capped canonical decoding of untrusted bytes. Verifies nothing.
    pub fn decode(serialized: &[u8]) -> Result<Self> {
        if serialized.len() > DataEnvelopeKind::Snapshot.max_serialized_bytes() {
            return Err(Error::coded(
                "sync_payload_too_large",
                "JoinApproval exceeds the size limit.",
            ));
        }
        decode_canonical(serialized)
    }

    pub fn verify_and_unwrap(
        &self,
        expected_inviter_ed25519_pk: &[u8; 32],
        expected_worksite_tag: &[u8; 16],
        expected_joiner_nonce: &[u8; 32],
        bootstrap_secret: &BootstrapSecret,
        joiner: &DeviceIdentity,
    ) -> Result<UnwrappedApproval> {
        let p = &self.payload;
        let mismatch = || {
            Error::coded(
                "sync_invite_mismatch",
                "JoinApproval does not match the invite or joiner nonce.",
            )
        };
        if &p.worksite_tag != expected_worksite_tag
            || &p.joiner_nonce != expected_joiner_nonce
            || p.joiner_device_id != joiner.device_id
            || p.delegation.worksite_tag != p.worksite_tag
            || p.delegation.worksite_id != p.worksite_id
        {
            return Err(mismatch());
        }
        if join_approval_mac(bootstrap_secret, p)? != blake3::Hash::from_bytes(p.binding_mac) {
            return Err(Error::coded(
                "sync_invalid_join_mac",
                "JoinApproval bootstrap binding MAC verification failed.",
            ));
        }
        p.delegation
            .verify(expected_inviter_ed25519_pk, bootstrap_secret)?;
        let approver_pk = p
            .delegation
            .approvers
            .get(&p.approver_device_id)
            .ok_or_else(not_an_approver)?;
        let sig_bytes: [u8; 64] = self.signature.as_slice().try_into().map_err(|_| {
            Error::coded(
                "sync_invalid_signature",
                "Invalid Ed25519 signature length.",
            )
        })?;
        let payload_bytes =
            postcard::to_allocvec(p).map_err(|_| malformed("Failed to re-encode approval."))?;
        verify_ed25519(
            approver_pk,
            &join_approval_transcript(&payload_bytes),
            &sig_bytes,
        )?;
        let epoch_key = open_box(
            JOIN_BOX,
            &p.sealed_epoch_key,
            &p.worksite_id,
            p.epoch,
            &[p.epoch_id],
            joiner,
        )?;
        if epoch_key.worksite_tag() != p.starting_tag {
            return Err(mismatch());
        }
        let registry_bytes = Zeroizing::new(
            epoch_key
                .cipher(REGISTRY_DOMAIN)
                .decrypt(
                    &XNonce::from(p.registry_nonce),
                    Payload {
                        msg: &p.encrypted_registry,
                        aad: &registry_aad(&p.worksite_id, p.epoch, &p.joiner_device_id)?,
                    },
                )
                .map_err(|_| {
                    Error::coded("sync_decrypt_failed", "Member registry decryption failed.")
                })?,
        );
        let registry: MemberRegistry = decode_canonical(&registry_bytes)?;
        registry.validate()?;
        let own_record_matches = registry.active_peer(&joiner.device_id).is_some_and(|peer| {
            peer.ed25519_public_key == joiner.ed25519_public_key()
                && peer.x25519_public_key == joiner.x25519_public_key()
        });
        if !own_record_matches
            || registry
                .active_peer(&p.approver_device_id)
                .map(|peer| &peer.ed25519_public_key)
                != Some(approver_pk)
        {
            return Err(Error::coded(
                "sync_invalid_registry",
                "The approval's registry does not list this device and its approver.",
            ));
        }
        Ok(UnwrappedApproval {
            epoch_key,
            registry,
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn purpose_keys_and_boxes_are_not_interchangeable() {
        let key = EpochKey::generate().unwrap();
        let keys: BTreeSet<_> = [DATA_DOMAIN, TAG_DOMAIN, REGISTRY_DOMAIN, MEMBERSHIP_DOMAIN]
            .map(|context| *key.derive(context))
            .into();
        assert_eq!(keys.len(), 4);
        let peer = DeviceIdentity::generate("peer".into()).unwrap();
        let sealed = seal_box(
            JOIN_BOX,
            "w",
            1,
            &[],
            "peer",
            &peer.x25519_public_key(),
            &key,
        )
        .unwrap();
        assert!(open_sealed_epoch_key_box(&sealed, "w", 1, &[], &peer).is_err());
        assert!(open_box(JOIN_BOX, &sealed, "w", 1, &[], &peer).is_ok());
    }

    use super::*;

    #[test]
    fn future_schema_is_refused() {
        assert_eq!(
            check_schema(SYNC_SCHEMA_VERSION + 1).unwrap_err().code(),
            Some("sync_unsupported_schema_version")
        );
    }

    /// A malicious approver seals a key that is not the invite's Worksite key.
    #[test]
    fn h5_the_unwrapped_key_must_match_the_invite_tag() {
        let inviter = DeviceIdentity::generate("dev-a".into()).unwrap();
        let joiner = DeviceIdentity::generate("dev-j".into()).unwrap();
        let secret = BootstrapSecret::generate().unwrap();
        let (real, other) = (EpochKey::generate().unwrap(), EpochKey::generate().unwrap());
        let tag = real.worksite_tag();
        let request = JoinRequest::create(tag, &joiner, &secret).unwrap();
        let mut registry = MemberRegistry::with_peer(inviter.peer_record(None, None, None));
        let delegation = InviterDelegation::sign("ws", tag, &secret, &registry, &inviter).unwrap();
        registry.add_peer(request.peer_record()).unwrap();
        let mut approval = JoinApproval::approve(
            &request,
            "ws",
            1,
            [1; 32],
            &real,
            &secret,
            &inviter,
            &delegation,
            &registry,
            Vec::new(),
        )
        .unwrap();
        approval.payload.sealed_epoch_key = seal_box(
            JOIN_BOX,
            "ws",
            1,
            &[[1; 32]],
            "dev-j",
            &joiner.x25519_public_key(),
            &other,
        )
        .unwrap();
        approval.payload.binding_mac = *join_approval_mac(&secret, &approval.payload)
            .unwrap()
            .as_bytes();
        let bytes = postcard::to_allocvec(&approval.payload).unwrap();
        approval.signature = inviter.sign(&join_approval_transcript(&bytes)).to_vec();
        let error = approval
            .verify_and_unwrap(
                &inviter.ed25519_public_key(),
                &tag,
                &request.joiner_nonce,
                &secret,
                &joiner,
            )
            .unwrap_err();
        assert_eq!(error.code(), Some("sync_invite_mismatch"));
    }

    /// A box sealed under an all-zero shared secret is refused, not opened.
    #[test]
    fn b4_opening_a_box_with_a_low_order_ephemeral_key_is_refused() {
        let recipient = DeviceIdentity::generate("dev-r".into()).unwrap();
        let sealed = SealedEpochKeyBox {
            recipient_device_id: "dev-r".into(),
            ephemeral_x25519_pk: [0; 32],
            nonce: [0; 24],
            ciphertext: vec![0; 48],
        };
        let error =
            open_sealed_epoch_key_box(&sealed, "ws", 2, &[[1; 32]], &recipient).unwrap_err();
        assert_eq!(error.code(), Some("sync_low_order_point"));
    }
}
