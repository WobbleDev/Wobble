use chacha20poly1305::aead::KeyInit;
use chacha20poly1305::XChaCha20Poly1305;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use unicode_segmentation::UnicodeSegmentation;
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret as X25519StaticSecret};
use zeroize::{ZeroizeOnDrop, Zeroizing};

use crate::error::{Error, Result};

use super::registry::PeerRecord;

pub(super) const TAG_DOMAIN: &str = "Wobble worksite tag v2";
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

pub(super) fn safety_number_for(domain: &str, bytes: &[u8]) -> String {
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

pub(super) fn random_bytes<const N: usize>() -> Result<[u8; N]> {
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

    pub(super) fn derive(&self, context: &str) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(blake3::derive_key(context, self.as_bytes()))
    }
    pub(super) fn cipher(&self, context: &str) -> XChaCha20Poly1305 {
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

    pub(crate) fn sign(&self, message: &[u8]) -> [u8; 64] {
        let sk = SigningKey::from_bytes(&self.ed25519_secret);
        sk.sign(message).to_bytes()
    }

    pub(super) fn dh_x25519(&self, peer_public: &[u8; 32]) -> Result<Zeroizing<[u8; 32]>> {
        contributory_dh(&X25519StaticSecret::from(*self.x25519_secret), peer_public)
    }
}

/// X25519 agreement that refuses low-order points, whose shared secret anyone can compute.
pub(super) fn contributory_dh(
    secret: &X25519StaticSecret,
    public: &[u8; 32],
) -> Result<Zeroizing<[u8; 32]>> {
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

pub(crate) fn verify_ed25519(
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
