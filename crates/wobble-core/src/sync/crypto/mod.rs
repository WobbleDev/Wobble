//! Equal-peer ("No Admins") cryptography, wire envelopes, key rotation, concurrent
//! rotation resolution, and invite authentication.
//!
//! All secret keys are wrapped in `zeroize::Zeroizing` and scrubbed on drop.

mod envelope;
mod join;
mod keys;
mod registry;
mod rotation;

#[cfg(test)]
mod tests;

use serde::de::DeserializeOwned;
use serde::Serialize;
use zeroize::Zeroizing;

use crate::error::{Error, Result};

pub const ENVELOPE_FORMAT_VERSION: u8 = 2;
pub const SYNC_SCHEMA_VERSION: u32 = 1;

pub(super) fn check_schema(version: u32) -> Result<()> {
    if version > SYNC_SCHEMA_VERSION {
        return Err(Error::coded(
            "sync_unsupported_schema_version",
            "Upgrade Wobble to receive this data.",
        ));
    }
    Ok(())
}

pub(super) fn malformed(message: &str) -> Error {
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

pub use envelope::{
    decompress_zstd_capped, padded_bucket_size, DataEnvelope, DataEnvelopeHeader, DataEnvelopeKind,
    InnerBody, DATA_ENVELOPE_MAGIC, MAX_ACK_DECOMPRESSED_BYTES, MAX_DELTA_DECOMPRESSED_BYTES,
    MAX_SNAPSHOT_DECOMPRESSED_BYTES,
};
pub use join::{
    join_safety_number, InviterDelegation, JoinApproval, JoinApprovalPayload, JoinRequest,
    UnwrappedApproval, MAX_JOIN_REQUEST_BYTES,
};
pub(crate) use keys::verify_ed25519;
pub use keys::{
    branch_safety_number, default_device_name, sanitize_device_name,
    sanitize_or_default_device_name, validate_device_name, validate_peer_keys, BootstrapSecret,
    DeviceIdentity, EpochKey, DEFAULT_DEVICE_NAME, MAX_DEVICE_NAME_GRAPHEMES,
};
pub use registry::{MemberRegistry, PeerRecord};
pub use rotation::{
    elected_merger, merged_registry, open_sealed_epoch_key_box, revoked_by_any, rotation_conflict,
    seal_epoch_key_for_recipient, EncryptedMembershipPayload, KeyRotationEnvelope,
    KeyRotationPayload, OpenedKeyRotation, SealedEpochKeyBox, VerifiedRotation, KEY_ROTATION_MAGIC,
    MAX_ROTATION_BYTES,
};

#[cfg(test)]
use envelope::DATA_DOMAIN;
#[cfg(test)]
use join::{join_approval_mac, join_approval_transcript, JOIN_BOX, REGISTRY_DOMAIN};
#[cfg(test)]
use keys::TAG_DOMAIN;
#[cfg(test)]
use rotation::{open_box, seal_box, MEMBERSHIP_DOMAIN};
