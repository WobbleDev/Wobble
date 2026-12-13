//! Equal-peer ("No Admins") cryptography, wire envelopes, key rotation, concurrent
//! rotation resolution, and invite authentication.
//!
//! All secret keys are wrapped in `zeroize::Zeroizing` and scrubbed on drop.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret as X25519StaticSecret};
use zeroize::Zeroizing;

use crate::error::{Error, Result};

pub const DATA_ENVELOPE_MAGIC: [u8; 4] = *b"WBLD";
pub const KEY_ROTATION_MAGIC: [u8; 4] = *b"WBLK";
pub const ENVELOPE_FORMAT_VERSION: u8 = 1;
pub const SYNC_SCHEMA_VERSION: u32 = 1;

/// Streaming zstd decompression hard caps (zip-bomb defense).
pub const MAX_DELTA_DECOMPRESSED_BYTES: usize = 2 * 1024 * 1024; // 2 MiB
pub const MAX_SNAPSHOT_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024; // 64 MiB

const TAG_DOMAIN: &[u8] = b"wobble-tag-v1";
const DATA_SIG_DOMAIN: &[u8] = b"wobble-data-envelope-sig-v1";
const KEY_ROTATION_SIG_DOMAIN: &[u8] = b"wobble-key-rotation-sig-v1";
const SEALED_BOX_KDF_CONTEXT: &str = "wobble-sealed-box-v1";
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

    /// `worksite_tag[n] = BLAKE3_keyed(epoch_key[n], b"wobble-tag-v1")[0..16]`.
    pub fn worksite_tag(&self) -> [u8; 16] {
        let hash = blake3::keyed_hash(&self.0, TAG_DOMAIN);
        let mut tag = [0u8; 16];
        tag.copy_from_slice(&hash.as_bytes()[..16]);
        tag
    }
}

/// 32-byte single-use invite bootstrap secret (never the Worksite `epoch_key`), scrubbed on drop.
#[derive(Clone)]
pub struct BootstrapSecret(Zeroizing<[u8; 32]>);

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
    ed25519_secret: Zeroizing<[u8; 32]>,
    x25519_secret: Zeroizing<[u8; 32]>,
}

impl DeviceIdentity {
    pub fn generate(device_id: String) -> Result<Self> {
        Ok(Self {
            device_id,
            ed25519_secret: Zeroizing::new(random_bytes::<32>()?),
            x25519_secret: Zeroizing::new(random_bytes::<32>()?),
        })
    }

    pub fn from_raw(device_id: String, ed25519_secret: [u8; 32], x25519_secret: [u8; 32]) -> Self {
        Self {
            device_id,
            ed25519_secret: Zeroizing::new(ed25519_secret),
            x25519_secret: Zeroizing::new(x25519_secret),
        }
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
            ed25519_public_key: self.ed25519_public_key(),
            x25519_public_key: self.x25519_public_key(),
            dropbox_account_id,
            arti_onion_address,
            arti_client_auth_public_key,
        }
    }

    fn sign(&self, message: &[u8]) -> [u8; 64] {
        let sk = SigningKey::from_bytes(&self.ed25519_secret);
        sk.sign(message).to_bytes()
    }

    fn dh_x25519(&self, peer_public: &[u8; 32]) -> Zeroizing<[u8; 32]> {
        let sk = X25519StaticSecret::from(*self.x25519_secret);
        let pk = X25519PublicKey::from(*peer_public);
        Zeroizing::new(sk.diffie_hellman(&pk).to_bytes())
    }
}

/// Equal peer record inside `MemberRegistry` (no Admin/Member role split).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerRecord {
    pub device_id: String,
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
}

impl MemberRegistry {
    pub fn with_peer(peer: PeerRecord) -> Self {
        let mut active_peers = BTreeMap::new();
        active_peers.insert(peer.device_id.clone(), peer);
        Self {
            active_peers,
            revoked_device_ids: BTreeSet::new(),
        }
    }

    pub fn active_peer(&self, device_id: &str) -> Option<&PeerRecord> {
        if self.revoked_device_ids.contains(device_id) {
            return None;
        }
        self.active_peers.get(device_id)
    }

    pub fn add_peer(&mut self, peer: PeerRecord) -> Result<()> {
        if self.revoked_device_ids.contains(&peer.device_id) {
            return Err(Error::coded(
                "sync_peer_revoked",
                "A revoked device cannot be re-added with the same device id.",
            ));
        }
        self.active_peers.insert(peer.device_id.clone(), peer);
        Ok(())
    }

    pub fn revoke_peer(&mut self, device_id: &str) {
        self.active_peers.remove(device_id);
        self.revoked_device_ids.insert(device_id.to_owned());
    }
}

fn verify_ed25519(public_key: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> Result<()> {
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

/// Streaming zstd decompression enforcing a hard upper byte bound (zip-bomb defense).
pub fn decompress_zstd_capped(compressed: &[u8], max_bytes: usize) -> Result<Vec<u8>> {
    let decoder = zstd::stream::read::Decoder::new(compressed)
        .map_err(|_| Error::coded("sync_malformed_envelope", "Invalid zstd stream."))?;
    let mut limited = decoder.take((max_bytes as u64).saturating_add(1));
    let mut out = Vec::new();
    limited.read_to_end(&mut out).map_err(|_| {
        Error::coded(
            "sync_malformed_envelope",
            "Failed to decompress zstd stream.",
        )
    })?;
    if out.len() > max_bytes {
        return Err(Error::coded(
            "sync_zip_bomb",
            "Decompressed envelope payload exceeded the safety limit.",
        ));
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
}

impl DataEnvelopeKind {
    pub fn max_decompressed_bytes(self) -> usize {
        match self {
            Self::Delta => MAX_DELTA_DECOMPRESSED_BYTES,
            Self::Snapshot => MAX_SNAPSHOT_DECOMPRESSED_BYTES,
        }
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
        let aad = postcard::to_allocvec(&header)
            .map_err(|e| Error::Message(format!("Failed to encode envelope header: {e}")))?;

        let cipher = XChaCha20Poly1305::new(epoch_key.as_bytes().into());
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
        let envelope_id = *blake3::hash(serialized).as_bytes();
        let envelope: Self = postcard::from_bytes(serialized)
            .map_err(|_| Error::coded("sync_malformed_envelope", "Invalid DataEnvelope bytes."))?;
        let header = envelope.header;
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

        let aad = postcard::to_allocvec(&header)
            .map_err(|_| Error::coded("sync_malformed_envelope", "Failed to encode header AAD."))?;
        let cipher = XChaCha20Poly1305::new(epoch_key.as_bytes().into());
        let padded = cipher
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
            })?;

        let compressed = unpad_from_bucket(&padded)?;
        let inner_bytes = decompress_zstd_capped(compressed, header.kind.max_decompressed_bytes())?;
        let signed: SignedInner = postcard::from_bytes(&inner_bytes).map_err(|_| {
            Error::coded("sync_malformed_envelope", "Malformed SignedInner payload.")
        })?;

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

fn sealed_box_aad(
    worksite_id: &str,
    new_epoch: u64,
    prev_epoch_ids: &[[u8; 32]],
    recipient_device_id: &str,
    recipient_x25519_pk: &[u8; 32],
) -> Result<Vec<u8>> {
    postcard::to_allocvec(&(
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
    let eph_secret_bytes = Zeroizing::new(random_bytes::<32>()?);
    let eph_secret = X25519StaticSecret::from(*eph_secret_bytes);
    let eph_public = X25519PublicKey::from(&eph_secret).to_bytes();
    let shared = Zeroizing::new(
        eph_secret
            .diffie_hellman(&X25519PublicKey::from(*recipient_x25519_pk))
            .to_bytes(),
    );
    let wrap_key = Zeroizing::new(blake3::derive_key(
        SEALED_BOX_KDF_CONTEXT,
        shared.as_slice(),
    ));
    let nonce = random_bytes::<24>()?;
    let aad = sealed_box_aad(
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
    if sealed.recipient_device_id != recipient.device_id {
        return Err(Error::coded(
            "sync_recipient_mismatch",
            "Sealed epoch key box is addressed to a different device.",
        ));
    }
    let shared = recipient.dh_x25519(&sealed.ephemeral_x25519_pk);
    let wrap_key = Zeroizing::new(blake3::derive_key(
        SEALED_BOX_KDF_CONTEXT,
        shared.as_slice(),
    ));
    let aad = sealed_box_aad(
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
        let membership_aad = postcard::to_allocvec(&(worksite_id, new_epoch, &prev_epoch_ids))
            .map_err(|e| Error::Message(format!("Failed to encode membership AAD: {e}")))?;
        let cipher = XChaCha20Poly1305::new(new_epoch_key.as_bytes().into());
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

    /// Verifies the whole-envelope Ed25519 signature (covering every sealed box) against the
    /// prior epoch's active `MemberRegistry`, unwraps this recipient's sealed box, and decrypts
    /// the updated `EncryptedMembershipPayload` under `epoch_key[new_epoch]`.
    pub fn verify_and_open(
        serialized: &[u8],
        expected_worksite_id: &str,
        prev_registry: &MemberRegistry,
        recipient: &DeviceIdentity,
    ) -> Result<OpenedKeyRotation> {
        let epoch_id = *blake3::hash(serialized).as_bytes();
        let envelope: Self = postcard::from_bytes(serialized)
            .map_err(|_| Error::coded("sync_malformed_envelope", "Invalid KeyRotationEnvelope."))?;
        let payload = envelope.payload;
        if payload.magic != KEY_ROTATION_MAGIC || payload.format_version != ENVELOPE_FORMAT_VERSION
        {
            return Err(Error::coded(
                "sync_malformed_envelope",
                "Unsupported KeyRotationEnvelope magic or version.",
            ));
        }
        if payload.worksite_id != expected_worksite_id {
            return Err(Error::coded(
                "sync_worksite_mismatch",
                "KeyRotationEnvelope belongs to a different Worksite.",
            ));
        }
        let Some(signer) = prev_registry.active_peer(&payload.signer_device_id) else {
            return Err(Error::coded(
                "sync_unauthorized_signer",
                "KeyRotationEnvelope signer is not an active peer in the previous epoch.",
            ));
        };
        let sig_bytes: [u8; 64] = envelope.signature.as_slice().try_into().map_err(|_| {
            Error::coded(
                "sync_invalid_signature",
                "Invalid Ed25519 signature length.",
            )
        })?;
        let payload_bytes = postcard::to_allocvec(&payload)
            .map_err(|_| Error::coded("sync_malformed_envelope", "Failed to re-encode payload."))?;
        let transcript = key_rotation_transcript(&payload_bytes);
        verify_ed25519(&signer.ed25519_public_key, &transcript, &sig_bytes)?;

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
            &payload.worksite_id,
            payload.new_epoch,
            &payload.prev_epoch_ids,
        ))
        .map_err(|_| {
            Error::coded(
                "sync_malformed_envelope",
                "Failed to encode membership AAD.",
            )
        })?;
        let cipher = XChaCha20Poly1305::new(new_epoch_key.as_bytes().into());
        let membership_bytes = cipher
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
            })?;
        let membership: EncryptedMembershipPayload = postcard::from_bytes(&membership_bytes)
            .map_err(|_| {
                Error::coded(
                    "sync_malformed_envelope",
                    "Malformed EncryptedMembershipPayload.",
                )
            })?;

        Ok(OpenedKeyRotation {
            epoch_id,
            payload,
            new_epoch_key,
            membership,
        })
    }

    pub fn revokes(&self, device_id: &str) -> bool {
        self.payload
            .revoked_device_ids
            .iter()
            .any(|id| id == device_id)
    }
}

/// Outcome of resolving two concurrent verified rotations from the same `prev_epoch`.
#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
pub enum ConcurrentRotationOutcome {
    /// Benign concurrent rotations: ordered deterministically by non-grindable `signer_device_id`
    /// and merged into a fresh `epoch = prev_epoch + 2` referencing both branch `epoch_id`s.
    Merged {
        ordered_signers: (String, String),
        merged_envelope: KeyRotationEnvelope,
        serialized: Vec<u8>,
        merged_epoch_id: [u8; 32],
        merged_epoch_key: EpochKey,
        merged_registry: MemberRegistry,
    },
    /// Mutual or cross-branch peer revocation detected: halt auto-merge (`peer_conflict_halted`).
    ConflictHalted {
        branch_a_signer: String,
        branch_b_signer: String,
        reason: &'static str,
    },
}

/// Resolves two verified concurrent rotations `branch_a` and `branch_b` that share `prev_epoch`.
///
/// - Never breaks ties using `epoch_id` (hash of ciphertext is grindable).
/// - If either branch revokes the other branch's signer (mutual or cross-branch revocation),
///   returns `ConflictHalted` so the Worksite enters `lifecycle_state = 'peer_conflict_halted'`.
/// - Otherwise orders deterministically by lexicographically smallest `signer_device_id` and
///   emits a merged `epoch = max(new_epoch) + 1` (`n + 2`) combining both branches' membership
///   additions and revocations.
pub fn resolve_concurrent_rotations(
    branch_a: &OpenedKeyRotation,
    branch_b: &OpenedKeyRotation,
    merger: &DeviceIdentity,
    merged_dropbox_folder_id: Option<String>,
) -> Result<ConcurrentRotationOutcome> {
    if branch_a.payload.worksite_id != branch_b.payload.worksite_id
        || branch_a.payload.prev_epoch != branch_b.payload.prev_epoch
    {
        return Err(Error::coded(
            "sync_epoch_mismatch",
            "Concurrent rotations must share worksite_id and prev_epoch.",
        ));
    }

    let signer_a = &branch_a.payload.signer_device_id;
    let signer_b = &branch_b.payload.signer_device_id;

    let a_revokes_b = branch_a.payload.revoked_device_ids.contains(signer_b)
        || branch_a
            .membership
            .member_registry
            .revoked_device_ids
            .contains(signer_b);
    let b_revokes_a = branch_b.payload.revoked_device_ids.contains(signer_a)
        || branch_b
            .membership
            .member_registry
            .revoked_device_ids
            .contains(signer_a);

    if a_revokes_b || b_revokes_a {
        return Ok(ConcurrentRotationOutcome::ConflictHalted {
            branch_a_signer: signer_a.clone(),
            branch_b_signer: signer_b.clone(),
            reason: if a_revokes_b && b_revokes_a {
                "mutual_peer_revocation"
            } else {
                "cross_branch_signer_revocation"
            },
        });
    }

    // Order deterministically by non-grindable `signer_device_id` (NEVER by `epoch_id`).
    let (first, second) = if signer_a <= signer_b {
        (branch_a, branch_b)
    } else {
        (branch_b, branch_a)
    };

    let mut merged_registry = MemberRegistry::default();
    for id in &first.membership.member_registry.revoked_device_ids {
        merged_registry.revoked_device_ids.insert(id.clone());
    }
    for id in &second.membership.member_registry.revoked_device_ids {
        merged_registry.revoked_device_ids.insert(id.clone());
    }
    for id in &first.payload.revoked_device_ids {
        merged_registry.revoked_device_ids.insert(id.clone());
    }
    for id in &second.payload.revoked_device_ids {
        merged_registry.revoked_device_ids.insert(id.clone());
    }
    for (id, peer) in &first.membership.member_registry.active_peers {
        if !merged_registry.revoked_device_ids.contains(id) {
            merged_registry
                .active_peers
                .insert(id.clone(), peer.clone());
        }
    }
    for (id, peer) in &second.membership.member_registry.active_peers {
        if !merged_registry.revoked_device_ids.contains(id) {
            merged_registry
                .active_peers
                .insert(id.clone(), peer.clone());
        }
    }

    let mut union_revoked: BTreeSet<String> = BTreeSet::new();
    union_revoked.extend(first.payload.revoked_device_ids.iter().cloned());
    union_revoked.extend(second.payload.revoked_device_ids.iter().cloned());
    let revoked_vec: Vec<String> = union_revoked.into_iter().collect();

    let new_epoch = first
        .payload
        .new_epoch
        .max(second.payload.new_epoch)
        .saturating_add(1);
    let merged_epoch_key = EpochKey::generate()?;
    let (merged_envelope, serialized, merged_epoch_id) = KeyRotationEnvelope::seal(
        &first.payload.worksite_id,
        first.payload.new_epoch.max(second.payload.new_epoch),
        vec![first.epoch_id, second.epoch_id],
        new_epoch,
        merger,
        &merged_epoch_key,
        &merged_registry,
        &revoked_vec,
        Vec::new(),
        merged_dropbox_folder_id,
    )?;

    Ok(ConcurrentRotationOutcome::Merged {
        ordered_signers: (
            first.payload.signer_device_id.clone(),
            second.payload.signer_device_id.clone(),
        ),
        merged_envelope,
        serialized,
        merged_epoch_id,
        merged_epoch_key,
        merged_registry,
    })
}

/// MAC-bound JoinRequest binding `(worksite_tag, joiner_device_id, joiner_ed25519_pk,
/// joiner_x25519_pk, joiner_nonce)` under `bootstrap_secret`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinRequest {
    pub worksite_tag: [u8; 16],
    pub joiner_device_id: String,
    pub joiner_ed25519_pk: [u8; 32],
    pub joiner_x25519_pk: [u8; 32],
    pub joiner_nonce: [u8; 32],
    pub mac: [u8; 32],
}

fn join_request_mac(
    bootstrap_secret: &BootstrapSecret,
    worksite_tag: &[u8; 16],
    joiner_device_id: &str,
    joiner_ed25519_pk: &[u8; 32],
    joiner_x25519_pk: &[u8; 32],
    joiner_nonce: &[u8; 32],
) -> Result<blake3::Hash> {
    let encoded = postcard::to_allocvec(&(
        worksite_tag,
        joiner_device_id,
        joiner_ed25519_pk,
        joiner_x25519_pk,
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
        let joiner_nonce = random_bytes::<32>()?;
        let joiner_ed25519_pk = joiner.ed25519_public_key();
        let joiner_x25519_pk = joiner.x25519_public_key();
        let mac = join_request_mac(
            bootstrap_secret,
            &worksite_tag,
            &joiner.device_id,
            &joiner_ed25519_pk,
            &joiner_x25519_pk,
            &joiner_nonce,
        )?;
        Ok(Self {
            worksite_tag,
            joiner_device_id: joiner.device_id.clone(),
            joiner_ed25519_pk,
            joiner_x25519_pk,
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
            &self.joiner_ed25519_pk,
            &self.joiner_x25519_pk,
            &self.joiner_nonce,
        )?;
        // `blake3::Hash::eq` compares in constant time.
        if expected != blake3::Hash::from_bytes(self.mac) {
            return Err(Error::coded(
                "sync_invalid_join_mac",
                "JoinRequest MAC verification failed.",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinApprovalPayload {
    pub worksite_id: String,
    pub worksite_tag: [u8; 16],
    pub epoch: u64,
    pub epoch_id: [u8; 32],
    pub approver_device_id: String,
    pub joiner_device_id: String,
    pub joiner_nonce: [u8; 32],
    pub sealed_epoch_key: SealedEpochKeyBox,
    pub encrypted_snapshot: Vec<u8>,
    pub binding_mac: [u8; 32],
}

/// Signed equal-peer `JoinApproval` binding `bootstrap_secret` and `joiner_nonce`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinApproval {
    pub payload: JoinApprovalPayload,
    pub signature: Vec<u8>,
}

#[allow(clippy::too_many_arguments)]
fn join_approval_mac(
    bootstrap_secret: &BootstrapSecret,
    worksite_id: &str,
    worksite_tag: &[u8; 16],
    epoch: u64,
    epoch_id: &[u8; 32],
    joiner_device_id: &str,
    joiner_nonce: &[u8; 32],
    sealed_epoch_key: &SealedEpochKeyBox,
) -> Result<blake3::Hash> {
    let encoded = postcard::to_allocvec(&(
        worksite_id,
        worksite_tag,
        epoch,
        epoch_id,
        joiner_device_id,
        joiner_nonce,
        sealed_epoch_key,
    ))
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

impl JoinApproval {
    #[allow(clippy::too_many_arguments)]
    pub fn approve(
        request: &JoinRequest,
        worksite_id: &str,
        epoch: u64,
        epoch_id: [u8; 32],
        epoch_key: &EpochKey,
        bootstrap_secret: &BootstrapSecret,
        approver: &DeviceIdentity,
        encrypted_snapshot: Vec<u8>,
    ) -> Result<Self> {
        let worksite_tag = epoch_key.worksite_tag();
        request.verify(&worksite_tag, bootstrap_secret)?;

        let sealed_epoch_key = seal_epoch_key_for_recipient(
            worksite_id,
            epoch,
            &[epoch_id],
            &request.joiner_device_id,
            &request.joiner_x25519_pk,
            epoch_key,
        )?;
        let binding_mac = *join_approval_mac(
            bootstrap_secret,
            worksite_id,
            &worksite_tag,
            epoch,
            &epoch_id,
            &request.joiner_device_id,
            &request.joiner_nonce,
            &sealed_epoch_key,
        )?
        .as_bytes();

        let payload = JoinApprovalPayload {
            worksite_id: worksite_id.to_owned(),
            worksite_tag,
            epoch,
            epoch_id,
            approver_device_id: approver.device_id.clone(),
            joiner_device_id: request.joiner_device_id.clone(),
            joiner_nonce: request.joiner_nonce,
            sealed_epoch_key,
            encrypted_snapshot,
            binding_mac,
        };
        let payload_bytes = postcard::to_allocvec(&payload)
            .map_err(|e| Error::Message(format!("Failed to encode JoinApproval: {e}")))?;
        let signature = approver
            .sign(&join_approval_transcript(&payload_bytes))
            .to_vec();
        Ok(Self { payload, signature })
    }

    pub fn verify_and_unwrap(
        &self,
        expected_inviter_ed25519_pk: &[u8; 32],
        expected_worksite_tag: &[u8; 16],
        expected_joiner_nonce: &[u8; 32],
        bootstrap_secret: &BootstrapSecret,
        joiner: &DeviceIdentity,
    ) -> Result<EpochKey> {
        let p = &self.payload;
        if &p.worksite_tag != expected_worksite_tag
            || &p.joiner_nonce != expected_joiner_nonce
            || p.joiner_device_id != joiner.device_id
        {
            return Err(Error::coded(
                "sync_invite_mismatch",
                "JoinApproval does not match the invite or joiner nonce.",
            ));
        }
        let expected_mac = join_approval_mac(
            bootstrap_secret,
            &p.worksite_id,
            &p.worksite_tag,
            p.epoch,
            &p.epoch_id,
            &p.joiner_device_id,
            &p.joiner_nonce,
            &p.sealed_epoch_key,
        )?;
        if expected_mac != blake3::Hash::from_bytes(p.binding_mac) {
            return Err(Error::coded(
                "sync_invalid_join_mac",
                "JoinApproval bootstrap binding MAC verification failed.",
            ));
        }
        let sig_bytes: [u8; 64] = self.signature.as_slice().try_into().map_err(|_| {
            Error::coded(
                "sync_invalid_signature",
                "Invalid Ed25519 signature length.",
            )
        })?;
        let payload_bytes = postcard::to_allocvec(p).map_err(|_| {
            Error::coded("sync_malformed_envelope", "Failed to re-encode approval.")
        })?;
        verify_ed25519(
            expected_inviter_ed25519_pk,
            &join_approval_transcript(&payload_bytes),
            &sig_bytes,
        )?;
        open_sealed_epoch_key_box(
            &p.sealed_epoch_key,
            &p.worksite_id,
            p.epoch,
            &[p.epoch_id],
            joiner,
        )
    }
}
