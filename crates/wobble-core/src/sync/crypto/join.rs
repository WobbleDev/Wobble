use std::collections::BTreeMap;

use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::XNonce;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::error::{Error, Result};

use super::envelope::{DataEnvelope, DataEnvelopeKind};
use super::keys::{
    random_bytes, safety_number_for, sanitize_or_default_device_name, validate_device_name,
    validate_peer_keys, verify_ed25519, BootstrapSecret, DeviceIdentity, EpochKey,
};
use super::registry::{validate_device_id, MemberRegistry, PeerRecord};
use super::rotation::{open_box, seal_box, SealedEpochKeyBox};
use super::{decode_canonical, malformed};

pub(super) const REGISTRY_DOMAIN: &str = "Wobble join registry v2";
pub(super) const JOIN_BOX: &str = "Wobble join key box v2";
const DELEGATION_SIG_DOMAIN: &[u8] = b"wobble-invite-delegation-sig-v1";
const DELEGATION_SECRET_CONTEXT: &str = "wobble-invite-delegation-v1";
const JOIN_SAFETY_DOMAIN: &str = "Wobble join safety number v1";
const JOIN_REQUEST_MAC_DOMAIN: &[u8] = b"wobble-join-request-mac-v1";
const JOIN_APPROVAL_MAC_DOMAIN: &[u8] = b"wobble-join-approval-mac-v1";
const JOIN_APPROVAL_SIG_DOMAIN: &[u8] = b"wobble-join-approval-sig-v1";

/// Largest `JoinRequest` accepted from a peer.
pub const MAX_JOIN_REQUEST_BYTES: usize = 4 * 1024;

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

pub(super) fn join_approval_mac(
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

pub(super) fn join_approval_transcript(payload_bytes: &[u8]) -> Vec<u8> {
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
