//! A solver input and exact output without executable build records.
use super::{Bundle, INVALID, Manifest, Result, Selection, describe, pack};
use crate::selection::Scope;
use elench_core::{EdgeKind, EvidenceGraph, NodeKind};
use elench_solver::Disposition;
use std::{collections::BTreeSet, path::Path};

pub(super) const FORMAT: &str = "elench.selection.decision.v1";

fn project(selection: &mut Selection, graph: &EvidenceGraph) -> Result<()> {
    if selection.graph.nodes.len() == selection.decision.candidates.len() {
        return Ok(());
    }
    let mut keep: BTreeSet<_> = selection.decision.candidates.iter().map(|c| c.id).collect();
    for &(a, b, _) in &selection.decision.edges {
        keep.extend([a, b]);
    }
    // The routing bound also counts omitted rules.
    for (id, node) in graph.nodes() {
        if matches!(node.kind, NodeKind::Rule { retired: false, .. }) && !graph.is_superseded(id)? {
            keep.insert(id);
        }
    }
    let mut pending: Vec<_> = keep.iter().copied().collect();
    while let Some(id) = pending.pop() {
        for (a, b, kind) in graph.edges_of(id)? {
            let needed = match kind {
                EdgeKind::DependsOn if a == id => b,
                EdgeKind::Supersedes if b == id => a,
                _ => continue,
            };
            if keep.insert(needed) {
                pending.push(needed);
            }
        }
    }
    selection.graph.nodes.retain(|n| keep.contains(&n.id()));
    selection
        .graph
        .edges
        .retain(|(a, b, _)| keep.contains(a) && keep.contains(b));
    Ok(())
}

impl Selection {
    /// Save the frozen decision and its byte boundary. No local evaluator
    /// can run from this package. Candidate text can still be private.
    pub fn save_decision(mut self, path: impl AsRef<Path>) -> Result<String> {
        let graph = self.validate()?;
        project(&mut self, &graph)?;
        drop(graph);
        save(self, path.as_ref())
    }
}

impl crate::LocalEngine {
    /// Capture a fresh local decision without exporting local build evidence.
    pub fn capture_decision(&self, path: impl AsRef<Path>) -> Result<String> {
        let mut selection = self.trace_context()?;
        project(&mut selection, self.graph())?;
        save(selection, path.as_ref())
    }
}

fn save(mut selection: Selection, path: &Path) -> Result<String> {
    let mut body = describe(&selection, &[]);
    body.format = FORMAT.into();
    // Edges occur in the graph. The candidate dispositions give the final set.
    let decision = &mut selection.decision;
    decision.edges.clear();
    let same = decision.optimum.iter().eq(&decision.lock.active_nodes);
    if same {
        decision.optimum.clear();
    }
    decision.lock.active_nodes.clear();
    pack::save_payload(path, body, &selection, &(&selection, same))
}

pub(super) fn open(path: &Path, manifest: Manifest) -> Result<Bundle> {
    let (mut selection, same): (Selection, bool) = pack::read(path, &manifest.body)?;
    let decision = &mut selection.decision;
    if !decision.edges.is_empty()
        || !decision.lock.active_nodes.is_empty()
        || same && !decision.optimum.is_empty()
    {
        return Err(INVALID);
    }
    decision.lock.active_nodes = decision
        .candidates
        .iter()
        .filter(|c| c.disposition == Disposition::Selected)
        .map(|c| c.id)
        .collect();
    if same {
        decision.optimum = decision.lock.active_nodes.iter().copied().collect();
    } else if decision.optimum.iter().eq(&decision.lock.active_nodes) {
        return Err(INVALID);
    }
    let all = selection.graph.nodes.len() == decision.candidates.len();
    let incident = |id: &elench_core::NodeId| {
        all || decision
            .candidates
            .binary_search_by_key(id, |c| c.id)
            .is_ok()
    };
    decision.edges = selection
        .graph
        .edges
        .iter()
        .copied()
        .filter(|(a, b, _)| incident(a) || incident(b))
        .collect();
    let mut expected = describe(&selection, &[]);
    expected.format = FORMAT.into();
    expected.chunks.clone_from(&manifest.body.chunks);
    if expected != manifest.body {
        return Err(INVALID);
    }
    selection.validate()?;
    Ok(Bundle {
        id: manifest.id,
        selection,
        proof: None,
        compact: None,
        decision_only: true,
    })
}

impl Bundle {
    #[must_use]
    pub const fn decision_only(&self) -> bool {
        self.decision_only
    }

    pub(super) fn check_scope(&self, scope: Scope) -> Result<()> {
        if self.decision_only && scope == Scope::Full {
            return Err(crate::local::LocalError::Invalid(
                "decision package has no full rebuild evidence",
            ));
        }
        Ok(())
    }
}
