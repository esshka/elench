//! A delta contains new or edited nodes and all outgoing edges of each.
//! A node that has no outgoing edge in the patch loses its previous edges.

use std::collections::{BTreeMap, BTreeSet};

use elench_core::{GraphSnapshot, Node, NodeId};
use redb::ReadableTable;

use super::{FORMAT_VERSION, StoreError, Stored, lift};

// A checkpoint has the original v2 bytes. The second byte of a v3 delta
// is its distance from the checkpoint, including on a branch after rollback.
pub(super) const FULL: u8 = 2;
pub(super) const MAX_DEPTH: u8 = 31;

fn damaged(generation: u64) -> StoreError {
    StoreError::Decode {
        generation,
        source: postcard::Error::SerdeDeCustom,
    }
}

pub(super) fn encode(
    stored: &Stored<impl serde::Serialize>,
    depth: u8,
) -> Result<Vec<u8>, StoreError> {
    let prefix = if depth == 0 {
        vec![FULL]
    } else {
        vec![FORMAT_VERSION, depth]
    };
    let mut bytes = postcard::to_extend(stored, prefix).map_err(StoreError::Encode)?;
    if depth != 0 {
        let digest = blake3::hash(&bytes);
        bytes.extend_from_slice(digest.as_bytes());
    }
    Ok(bytes)
}

pub(super) fn read(
    table: &impl ReadableTable<u64, &'static [u8]>,
    id: u64,
    strict: bool,
) -> Result<(Stored, u8), StoreError> {
    let value = lift(table.get(id))?.ok_or(StoreError::UnknownGeneration(id))?;
    let bytes = if strict {
        super::strict::unwrap(value.value())?
    } else {
        value.value()
    };
    let (body, depth) = match bytes {
        [FULL, body @ ..] => (body, 0),
        [FORMAT_VERSION, depth @ 1..=MAX_DEPTH, rest @ ..] if rest.len() >= 32 => {
            let (payload, digest) = bytes.split_at(bytes.len() - 32);
            if blake3::hash(payload).as_bytes() != digest {
                return Err(damaged(id));
            }
            (&payload[2..], *depth)
        }
        [] | [FORMAT_VERSION, ..] => return Err(damaged(id)),
        [found, ..] => {
            return Err(StoreError::FormatVersion {
                generation: id,
                found: *found,
            });
        }
    };
    let (record, tail) = postcard::take_from_bytes(body).map_err(|source| StoreError::Decode {
        generation: id,
        source,
    })?;
    if !tail.is_empty() {
        return Err(damaged(id));
    }
    Ok((record, depth))
}

/// Walk toward the checkpoint. Keep only the newest version of each patched
/// node. Scan the large checkpoint once, regardless of the number of edits.
pub(super) fn load(
    table: &impl ReadableTable<u64, &'static [u8]>,
    id: u64,
    strict: bool,
) -> Result<(Stored, u8), StoreError> {
    let (mut layer, depth) = read(table, id, strict)?;
    if depth == 0 {
        return Ok((layer, 0));
    }
    let parent = layer.parent;
    let timestamp = layer.timestamp;
    let lock = layer.lock.take();
    let mut nodes = BTreeMap::new();
    let mut edges = Vec::new();
    let mut current = id;
    for distance in (1..=depth).rev() {
        let prev = layer
            .parent
            .filter(|&p| p < current)
            .ok_or_else(|| damaged(current))?;
        let mut edited = BTreeSet::new();
        for node in layer.graph.nodes {
            let key = node.id();
            if !edited.insert(key) {
                return Err(damaged(current));
            }
            nodes.entry(key).or_insert((distance, node));
        }
        for edge in layer.graph.edges {
            if !edited.contains(&edge.0) {
                return Err(damaged(current));
            }
            if nodes[&edge.0].0 == distance {
                edges.push(edge);
            }
        }
        let (prior, prior_depth) = read(table, prev, strict)?;
        if prior_depth + 1 != distance {
            return Err(damaged(current));
        }
        layer = prior;
        current = prev;
    }
    let mut graph = layer.graph;
    if !nodes.is_empty() {
        graph.edges.retain(|edge| !nodes.contains_key(&edge.0));
        // Both inputs are sorted by id. Merge once without hashing the
        // checkpoint nodes in a sort comparator.
        let base = std::mem::take(&mut graph.nodes);
        graph.nodes.reserve(base.len() + nodes.len());
        let mut edits = nodes.into_iter().peekable();
        for node in base {
            let id = node.id();
            while let Some((_, (_, added))) = edits.next_if(|(key, _)| *key < id) {
                graph.nodes.push(added);
            }
            graph
                .nodes
                .push(match edits.next_if(|(key, _)| *key == id) {
                    Some((_, (_, replacement))) => replacement,
                    None => node,
                });
        }
        graph.nodes.extend(edits.map(|(_, (_, node))| node));
        graph.edges.extend(edges);
        graph.edges.sort_unstable();
    }
    Ok((
        Stored {
            graph,
            lock,
            parent,
            timestamp,
        },
        depth,
    ))
}

/// The public store API also accepts a new graph with no change log.
/// Compare it with the persisted parent. A removal needs a checkpoint.
pub(super) fn compare(base: &GraphSnapshot, next: &mut GraphSnapshot) -> Result<bool, StoreError> {
    let prior: BTreeMap<NodeId, &Node> = base.nodes.iter().map(|n| (n.id(), n)).collect();
    let mut unchanged = BTreeSet::new();
    let mut matched = 0;
    for node in &next.nodes {
        let id = node.id();
        if let Some(old) = prior.get(&id) {
            matched += 1;
            // Preserve differences such as negative zero in stored statistics.
            if postcard::to_stdvec(old).map_err(StoreError::Encode)?
                == postcard::to_stdvec(node).map_err(StoreError::Encode)?
            {
                unchanged.insert(id);
            }
        }
    }
    if matched != prior.len() {
        return Ok(false);
    }
    let old: BTreeSet<_> = base.edges.iter().collect();
    let new: BTreeSet<_> = next.edges.iter().collect();
    for edge in old.symmetric_difference(&new) {
        unchanged.remove(&edge.0);
    }
    next.nodes.retain(|n| !unchanged.contains(&n.id()));
    next.edges.retain(|edge| !unchanged.contains(&edge.0));
    Ok(true)
}
