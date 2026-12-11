//! Small deterministic helpers shared by the generator and the model.

use sha2::{Digest, Sha256};
use ulid::Ulid;

/// Fixed millisecond timestamp used by every deterministic ULID.
///
/// A data pack must be reproducible, so identifiers never read the wall clock.
pub(crate) const FIXED_TIMESTAMP_MS: u64 = 1_767_225_600_000;

/// Lowercase hexadecimal encoding of a byte slice.
pub(crate) fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);

    for &byte in bytes {
        output.push(HEX[usize::from(byte >> 4)] as char);
        output.push(HEX[usize::from(byte & 0x0f)] as char);
    }

    output
}

/// `sha256:<hex>` fingerprint of a byte slice.
pub(crate) fn sha256_fingerprint(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    format!("sha256:{}", to_hex(&digest))
}

/// Deterministic 64-bit hash of a seed, kind and natural key.
///
/// Used for stable, seed-dependent estimates (reputation, ability, wages) that
/// must not depend on row order.
pub(crate) fn stable_hash(seed: u64, kind: &str, key: &str) -> u64 {
    let mut hasher = Sha256::new();
    hasher.update(seed.to_le_bytes());
    hasher.update(kind.as_bytes());
    hasher.update([0]);
    hasher.update(key.as_bytes());

    let digest = hasher.finalize();
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&digest[..8]);
    u64::from_be_bytes(bytes)
}

/// Deterministic ULID derived from a seed, row kind and natural key.
///
/// Identifiers are stable when rows are reordered and change only when the seed
/// or the natural key changes, which keeps real-data packs reproducible.
pub(crate) fn deterministic_ulid(seed: u64, kind: &str, key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(seed.to_le_bytes());
    hasher.update(kind.as_bytes());
    hasher.update([0]);
    hasher.update(key.as_bytes());

    let digest = hasher.finalize();
    let mut random = 0u128;
    for byte in &digest[..10] {
        random = (random << 8) | u128::from(*byte);
    }

    Ulid::from_parts(FIXED_TIMESTAMP_MS, random).to_string()
}
