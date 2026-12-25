use super::*;

/// FNV-1a over the canonical state: a short deterministic token with no dependency and no
/// id consumption.
pub(super) fn fingerprint(input: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in input.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// A stale, incomplete or invalid plan. The caller's transaction rolls back, so nothing is saved.
pub(super) fn stale() -> Error {
    Error::coded(
        "stale_configuration_preview",
        "This Configuration preview is stale; nothing was saved. Review the changes again.",
    )
}

pub(super) fn missing_resolution(message: impl Into<String>) -> Error {
    Error::coded("configuration_resolution_required", message)
}

pub(super) fn invalid_replacement(message: impl Into<String>) -> Error {
    Error::coded("configuration_replacement_invalid", message)
}
