use std::collections::BTreeSet;

use elench_core::{EdgeKind, EvidenceGraph, GraphError, NodeId};

use super::{Engine, EngineError};
use crate::oracle::{Dependency, System1Oracle, System2Oracle};
use crate::retrieval::CandidateRetriever;

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
        let (next, mut report) = plan(
            &self.graph,
            &self.system1,
            &self.system2,
            self.config.early_cutoff_threshold,
            now,
        )
        .await?;
        if report != RecomputeReport::default() {
            report.generation = Some(self.commit(next, now)?);
        }
        Ok(report)
    }
}

async fn plan(
    graph: &EvidenceGraph,
    system1: &impl System1Oracle,
    system2: &impl System2Oracle,
    threshold: f64,
    now: i64,
) -> Result<(EvidenceGraph, RecomputeReport), EngineError> {
    let mut next = graph.clone();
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
        // The current versions of the dependencies that the old text uses.
        let mut used = BTreeSet::new();
        for dependency in next.citations(id)? {
            used.extend(next.latest(dependency)?);
        }
        let (used, only_read): (Vec<Dependency>, Vec<Dependency>) = updated
            .iter()
            .map(|&id| Dependency {
                id,
                text: text_of(&next, id),
            })
            .partition(|dependency| used.contains(&dependency.id));
        let context = change_context(&next, &manifest)?;
        let rebuilt = if only_read.is_empty() {
            system2
                .recompute_derived(&context, &old_text, &used)
                .await?
        } else {
            system2
                .recompute_from_reads(&context, &old_text, &used, &only_read)
                .await?
        };

        let cited: BTreeSet<NodeId> = rebuilt.cited_ids.iter().copied().collect();
        if let Some(&cited) = cited.iter().find(|cited| !updated.contains(cited)) {
            return Err(EngineError::UnknownCitation { node: id, cited });
        }
        if cited.is_empty() {
            return Err(EngineError::NoCitation(id));
        }
        // The model read each dependency, and its citations can be incomplete. Thus the
        // manifest keeps all of them: a dependency that is lost here never makes the
        // node dirty again. The citations only make the context smaller.
        let read: Vec<NodeId> = updated.into_iter().collect();
        let cited: Vec<NodeId> = cited.into_iter().collect();

        let same_meaning = rebuilt.text == old_text
            || system1
                .semantic_equivalent(&old_text, &rebuilt.text)
                .await?
                >= threshold;
        if same_meaning {
            next.replace_manifest(id, &read)?;
            next.cite(id, &cited)?;
            next.clear_dirty(id)?;
            report.kept.push(id);
        } else {
            let new = match next.insert_derived(rebuilt.text, now, &read) {
                Ok(new) => {
                    next.cite(new, &cited)?;
                    new
                }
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
                    manifest.extend(without(&next, existing, read, EvidenceGraph::manifest)?);
                    let mut citations = next.citations(existing)?;
                    citations.extend(without(&next, existing, cited, EvidenceGraph::citations)?);
                    next.replace_manifest(existing, &manifest)?;
                    next.cite(existing, &citations)?;
                    existing
                }
                Err(error) => return Err(error.into()),
            };
            next.add_edge(new, id, EdgeKind::Supersedes)?;
            report.replaced.push((id, new));
        }
    }

    Ok((next, report))
}

/// The nodes in `sources`, but a node that depends on `target` gives its own sources in
/// its place. Thus `target` can depend on the result, and no fact is lost.
fn without(
    graph: &EvidenceGraph,
    target: NodeId,
    sources: Vec<NodeId>,
    sources_of: fn(&EvidenceGraph, NodeId) -> Result<Vec<NodeId>, GraphError>,
) -> Result<BTreeSet<NodeId>, GraphError> {
    let above = graph.dependents(target)?;
    let mut result = BTreeSet::new();
    let mut seen = BTreeSet::from([target]);
    let mut open = sources;
    while let Some(id) = open.pop() {
        if !seen.insert(id) {
            continue;
        }
        if above.contains(&id) {
            open.extend(sources_of(graph, id)?);
        } else {
            result.insert(id);
        }
    }
    Ok(result)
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

use crate::replay::{Recorder, Transcript, invalid, storage};
use elench_core::GraphSnapshot;
use std::path::Path;

/// A read-only recompute plan. Proposed text is in the System 2 calls.
/// The result graph records the retained value, including early cutoff.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct RecomputeReceipt {
    before: GraphSnapshot,
    after: GraphSnapshot,
    report: RecomputeReport,
    now: i64,
    threshold: f64,
    s1: String,
    s2: String,
    calls: Transcript,
}

impl RecomputeReceipt {
    pub async fn capture(
        graph: &EvidenceGraph,
        s1: &impl System1Oracle,
        s2: &impl System2Oracle,
        threshold: f64,
        now: i64,
    ) -> Result<Self, EngineError> {
        if !(0.0..=1.0).contains(&threshold) {
            return Err(invalid("invalid cutoff threshold").into());
        }
        let rec = Recorder::new("recompute");
        let (next, report) = plan(graph, &rec.wrap(s1), &rec.wrap(s2), threshold, now).await?;
        Ok(Self {
            before: graph.snapshot(),
            after: next.snapshot(),
            report,
            now,
            threshold,
            s1: s1.version().into(),
            s2: s2.version().into(),
            calls: rec.finish()?,
        })
    }

    #[must_use]
    pub fn report(&self) -> &RecomputeReport {
        &self.report
    }
    #[must_use]
    pub fn observations(&self) -> &Transcript {
        &self.calls
    }

    pub fn save(&self, path: impl AsRef<Path>) -> Result<String, EngineError> {
        Ok(storage::save(path.as_ref(), "recompute-v1", self)?)
    }
    pub fn open(path: impl AsRef<Path>, expected: &str) -> Result<Self, EngineError> {
        Ok(storage::open(path.as_ref(), "recompute-v1", expected)?)
    }

    pub async fn replay(&self) -> Result<EvidenceGraph, EngineError> {
        let graph = EvidenceGraph::restore(&self.before)?;
        let replay = self.calls.replay()?;
        let (next, report) = plan(
            &graph,
            &replay.adapter(&self.s1),
            &replay.adapter(&self.s2),
            self.threshold,
            self.now,
        )
        .await?;
        replay.finish()?;
        if report != self.report || next.snapshot() != self.after {
            return Err(invalid("recompute decision mismatch").into());
        }
        Ok(next)
    }
}
