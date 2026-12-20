use petgraph::algo::is_cyclic_directed;
use petgraph::graphmap::DiGraphMap;

use super::*;

mod dirty;
mod edges;
mod nodes;
mod queries;
mod snapshot;

const UNKNOWN: NodeId = NodeId::from_bytes([7; 32]);

fn fact(graph: &mut EvidenceGraph, text: &str) -> NodeId {
    graph.insert_fact(text, "test", 0, 1.0).unwrap()
}

fn derived(graph: &mut EvidenceGraph, text: &str, manifest: &[NodeId]) -> NodeId {
    graph.insert_derived(text, 0, manifest).unwrap()
}

fn supersede(graph: &mut EvidenceGraph, new: NodeId, old: NodeId) -> Vec<NodeId> {
    graph.add_edge(new, old, EdgeKind::Supersedes).unwrap()
}

fn sorted(mut ids: Vec<NodeId>) -> Vec<NodeId> {
    ids.sort_unstable();
    ids
}

fn is_dirty(graph: &EvidenceGraph, id: NodeId) -> bool {
    graph.dirty().contains(&id)
}

// A second, independent check of the invariant: the insert path uses its own reachability walk.
fn is_acyclic(graph: &EvidenceGraph, kind: EdgeKind) -> bool {
    let of_kind = DiGraphMap::<NodeId, ()>::from_edges(
        graph
            .edges()
            .into_iter()
            .filter_map(|(a, b, k)| (k == kind).then_some((a, b))),
    );
    !is_cyclic_directed(&of_kind)
}
