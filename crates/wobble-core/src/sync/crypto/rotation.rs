use std::collections::BTreeSet;

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret as X25519StaticSecret};
use zeroize::Zeroizing;

use crate::error::{Error, Result};

use super::keys::{contributory_dh, random_bytes, verify_ed25519, DeviceIdentity, EpochKey};
use super::registry::MemberRegistry;
use super::{decode_canonical, malformed, ENVELOPE_FORMAT_VERSION};

pub const KEY_ROTATION_MAGIC: [u8; 4] = *b"WBLK";

pub(super) const MEMBERSHIP_DOMAIN: &str = "Wobble rotation membership v2";
const KEY_ROTATION_SIG_DOMAIN: &[u8] = b"wobble-key-rotation-sig-v1";
const SEALED_BOX_KDF_CONTEXT: &str = "Wobble rotation key box v2";
const SEALED_BOX_PURPOSE: &[u8] = b"worksite-epoch-key";

/// Largest `KeyRotationEnvelope` accepted from a peer.
pub const MAX_ROTATION_BYTES: usize = 1024 * 1024;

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

pub(super) fn seal_box(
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

pub(super) fn open_box(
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
