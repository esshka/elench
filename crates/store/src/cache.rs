use std::fmt;

// A change to this string or to the bytes hashed below makes all cache entries
// unreachable: it needs a FORMAT changelog entry.
const DOMAIN: &str = "elench api cache key v1";

/// The key of one stored model answer. It is a different type from `NodeId`, so the two
/// 32-byte hashes cannot be mixed.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CacheKey([u8; 32]);

impl CacheKey {
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Display for CacheKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&blake3::Hash::from_bytes(self.0).to_hex())
    }
}

impl fmt::Debug for CacheKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CacheKey({:.8})", self.to_string())
    }
}

/// `canonical_payload` must be the same bytes for the same request: the caller makes
/// them from sorted data.
#[must_use]
pub fn cache_key(model_version: &str, canonical_payload: &[u8]) -> CacheKey {
    let mut hasher = blake3::Hasher::new_derive_key(DOMAIN);
    // The length prefix keeps ("ab", "c") and ("a", "bc") apart.
    hasher.update(&(model_version.len() as u64).to_le_bytes());
    hasher.update(model_version.as_bytes());
    hasher.update(canonical_payload);
    CacheKey(*hasher.finalize().as_bytes())
}
