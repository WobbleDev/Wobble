use std::io::Read;

use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::XNonce;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::error::{Error, Result};

use super::keys::{random_bytes, verify_ed25519, DeviceIdentity, EpochKey};
use super::registry::MemberRegistry;
use super::{
    check_schema, decode_canonical, malformed, ENVELOPE_FORMAT_VERSION, SYNC_SCHEMA_VERSION,
};

pub const DATA_ENVELOPE_MAGIC: [u8; 4] = *b"WBLD";

/// Streaming zstd decompression hard caps (zip-bomb defense).
pub const MAX_DELTA_DECOMPRESSED_BYTES: usize = 2 * 1024 * 1024; // 2 MiB
pub const MAX_SNAPSHOT_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024; // 64 MiB
pub const MAX_ACK_DECOMPRESSED_BYTES: usize = 64 * 1024; // 64 KiB

pub(super) const DATA_DOMAIN: &str = "Wobble data envelope v2";
const DATA_SIG_DOMAIN: &[u8] = b"wobble-data-envelope-sig-v1";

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
        Self::seal_version(
            SYNC_SCHEMA_VERSION,
            kind,
            epoch,
            epoch_id,
            epoch_key,
            author,
            worksite_id,
            parents,
            crdt_bytes,
        )
    }

    /// What a Wobble with another sync version would send, for tests of how this one takes it.
    #[cfg(any(test, feature = "test-fixtures"))]
    #[allow(clippy::too_many_arguments)]
    pub fn seal_as_version(
        version: u32,
        kind: DataEnvelopeKind,
        epoch: u64,
        epoch_id: [u8; 32],
        epoch_key: &EpochKey,
        author: &DeviceIdentity,
        worksite_id: &str,
        parents: Vec<[u8; 32]>,
        crdt_bytes: Vec<u8>,
    ) -> Result<(Self, Vec<u8>, [u8; 32])> {
        Self::seal_version(
            version,
            kind,
            epoch,
            epoch_id,
            epoch_key,
            author,
            worksite_id,
            parents,
            crdt_bytes,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn seal_version(
        sync_schema_version: u32,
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
            sync_schema_version,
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

    /// [`Self::open_any_version`], refusing data only a newer Wobble can read. An ack is a
    /// receipt that carries no data, so it is read whatever version sent it.
    pub fn open(
        serialized: &[u8],
        expected_worksite_id: &str,
        expected_epoch: u64,
        expected_epoch_id: &[u8; 32],
        epoch_key: &EpochKey,
        registry: &MemberRegistry,
    ) -> Result<(DataEnvelopeHeader, InnerBody, [u8; 32])> {
        let opened = Self::open_any_version(
            serialized,
            expected_worksite_id,
            expected_epoch,
            expected_epoch_id,
            epoch_key,
            registry,
        )?;
        if opened.0.kind != DataEnvelopeKind::Ack {
            check_schema(opened.1.sync_schema_version)?;
        }
        Ok(opened)
    }

    /// Decrypts, enforces streaming zstd cap, verifies `worksite_tag`, AAD, active membership,
    /// and strict Ed25519 author signature. The caller has to look at `sync_schema_version`.
    pub(crate) fn open_any_version(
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
        Ok((header, signed.body, envelope_id))
    }
}
