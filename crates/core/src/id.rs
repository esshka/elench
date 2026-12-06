use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

// A change to this string or to the bytes hashed below changes every id: it needs a FORMAT changelog entry.
const DOMAIN: &str = "elench node id v1";

/// BLAKE3 hash of the immutable content of a node.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct NodeId([u8; 32]);

impl NodeId {
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    // Each field has a length prefix, so ("ab", "c") and ("a", "bc") give different ids.
    pub(crate) fn of_content(kind_tag: u8, fields: &[&[u8]]) -> Self {
        let mut hasher = blake3::Hasher::new_derive_key(DOMAIN);
        hasher.update(&[kind_tag]);
        for field in fields {
            hasher.update(&(field.len() as u64).to_le_bytes());
            hasher.update(field);
        }
        Self(*hasher.finalize().as_bytes())
    }
}

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&blake3::Hash::from_bytes(self.0).to_hex())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
#[error("a node id is 64 hexadecimal characters")]
pub struct ParseNodeIdError;

/// Reads the text that `Display` writes.
impl FromStr for NodeId {
    type Err = ParseNodeIdError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        blake3::Hash::from_hex(text)
            .map(|hash| Self(*hash.as_bytes()))
            .map_err(|_| ParseNodeIdError)
    }
}

impl fmt::Debug for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NodeId({:.8})", self.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_boundaries_are_part_of_the_hash() {
        let split_early = NodeId::of_content(0, &[b"a", b"bc"]);
        let split_late = NodeId::of_content(0, &[b"ab", b"c"]);
        assert_ne!(split_early, split_late);
    }

    #[test]
    fn kind_tag_is_part_of_the_hash() {
        assert_ne!(
            NodeId::of_content(1, &[b"same"]),
            NodeId::of_content(2, &[b"same"])
        );
    }

    #[test]
    fn display_is_full_hex_and_debug_is_short() {
        let id = NodeId::from_bytes([0xab; 32]);
        assert_eq!(id.to_string(), "ab".repeat(32));
        assert_eq!(format!("{id:?}"), "NodeId(abababab)");
    }

    #[test]
    fn an_id_is_read_back_from_its_text() {
        let id = NodeId::of_content(0, &[b"a fact"]);
        assert_eq!(id.to_string().parse(), Ok(id));
        assert_eq!(id.to_string().to_uppercase().parse(), Ok(id));
    }

    #[test]
    fn a_text_that_is_not_an_id_is_an_error() {
        for bad in ["", "abc", &"g".repeat(64), &"ab".repeat(33)] {
            assert_eq!(bad.parse::<NodeId>(), Err(ParseNodeIdError));
        }
    }
}
