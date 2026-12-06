use std::collections::BTreeSet;

use elench_core::{EdgeKind, EvidenceGraph, GraphError, NodeId};

use super::{Engine, EngineError};
use crate::oracle::{Dependency, System1Oracle, System2Oracle};
use crate::retrieval::CandidateRetriever;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecomputeReport {
    /// `None` if no node was dirty: then nothing is written.
    pub generation: Option<u64>,
    /// No dependency changed. The node became clean with no oracle call.
    pub unchanged: Vec<NodeId>,
    /// Early cutoff: the new text means the same, so the node keeps its id.
    pub kept: Vec<NodeId>,
    /// The meaning changed: `(old, new)`, and `new` supersedes `old`.
    pub replaced: Vec<(NodeId, NodeId)>,
}

impl<S1, S2, R> Engine<S1, S2, R>
where
    S1: System1Oracle,
    S2: System2Oracle,
    R: CandidateRetriever,
{
    /// Rebuilds the dirty derived memories, each one after the nodes that it depends on.
    ///
    /// ponytail: one node at a time. The nodes of one level can run at the same time.
    pub async fn recompute(&mut self, now: i64) -> Result<RecomputeReport, EngineError> {
        let mut next = self.graph.clone();
        let mut report = RecomputeReport::default();

        for id in next.recompute_order() {
            let manifest: BTreeSet<NodeId> = next.manifest(id)?.into_iter().collect();
            let mut updated = BTreeSet::new();
            for &dependency in &manifest {
                updated.extend(next.latest(dependency)?);
            }
            // A dependency that was rebuilt with the same meaning kept its id. If this is
            // true for all dependencies, the cascade stops here.
            if updated == manifest {
                next.clear_dirty(id)?;
                report.unchanged.push(id);
                continue;
            }

            let old_text = text_of(&next, id);
            let dependencies: Vec<Dependency> = updated
                .iter()
                .map(|&id| Dependency {
                    id,
                    text: text_of(&next, id),
                })
                .collect();
            let context = change_context(&next, &manifest)?;
            let rebuilt = self
                .system2
                .recompute_derived(&context, &old_text, &dependencies)
                .await?;

            let cited: BTreeSet<NodeId> = rebuilt.cited_ids.iter().copied().collect();
            if let Some(&cited) = cited.iter().find(|cited| !updated.contains(cited)) {
                return Err(EngineError::UnknownCitation { node: id, cited });
            }
            if cited.is_empty() {
                return Err(EngineError::NoCitation(id));
            }
            let cited: Vec<NodeId> = cited.into_iter().collect();

            let same_meaning = rebuilt.text == old_text
                || self
                    .system1
                    .semantic_equivalent(&old_text, &rebuilt.text)
                    .await?
                    >= self.config.early_cutoff_threshold;
            if same_meaning {
                next.replace_manifest(id, &cited)?;
                next.clear_dirty(id)?;
                report.kept.push(id);
            } else {
                let new = match next.insert_derived(rebuilt.text, now, &cited) {
                    Ok(new) => new,
                    // The id of a derived memory is its text and its time, so a node
                    // with the new text can be in the graph already.
                    Err(GraphError::DuplicateNode(existing)) => {
                        // An old version of the node: an edge from it makes a cycle,
                        // or gives the node a replacement that is out of date.
                        if next.is_superseded(existing)? {
                            return Err(EngineError::SupersededReplacement { node: id, existing });
                        }
                        // A second dirty node got the same new text in this pass. The
                        // one replacement depends on the dependencies of the two.
                        let mut manifest = next.manifest(existing)?;
                        manifest.extend(&cited);
                        next.replace_manifest(existing, &manifest)?;
                        existing
                    }
                    Err(error) => return Err(error.into()),
                };
                next.add_edge(new, id, EdgeKind::Supersedes)?;
                report.replaced.push((id, new));
            }
        }

        if report != RecomputeReport::default() {
            report.generation = Some(self.commit(next, now)?);
        }
        Ok(report)
    }
}

fn text_of(graph: &EvidenceGraph, id: NodeId) -> String {
    graph.get(id).expect("an id from the graph").text.clone()
}

/// Tells the model which dependencies were replaced, as plain text.
fn change_context(
    graph: &EvidenceGraph,
    manifest: &BTreeSet<NodeId>,
) -> Result<String, GraphError> {
    let mut lines = Vec::new();
    for &dependency in manifest {
        let latest = graph.latest(dependency)?;
        if latest == [dependency] {
            continue;
        }
        lines.push(format!("Replaced: {}", text_of(graph, dependency)));
        for newer in latest {
            lines.push(format!("By: {}", text_of(graph, newer)));
        }
    }
    Ok(lines.join("\n"))
}
