use std::collections::BTreeSet;

use elench_core::{EdgeKind, EvidenceGraph, GraphError, NodeId, NodeKind};

use super::{Engine, EngineError};
use crate::oracle::{Dependency, OracleError, System1Oracle, System2Oracle};
use crate::retrieval::CandidateRetriever;

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RecomputeReport {
    /// `None` if no node changed: then nothing is written.
    pub generation: Option<u64>,
    /// No dependency changed. The node became clean with no oracle call.
    pub unchanged: Vec<NodeId>,
    /// Early cutoff: the new text means the same, so the node keeps its id.
    pub kept: Vec<NodeId>,
    /// The meaning changed: `(old, new)`, and `new` supersedes `old`.
    pub replaced: Vec<(NodeId, NodeId)>,
    /// The rebuild gave no usable answer, for the reason in the text. The node stays
    /// dirty, and the next pass tries it again.
    pub failed: Vec<(NodeId, String)>,
    /// The node still has a dirty dependency, so it stays dirty with no oracle call.
    pub blocked: Vec<NodeId>,
}

impl RecomputeReport {
    fn has_changes(&self) -> bool {
        !(self.unchanged.is_empty() && self.kept.is_empty() && self.replaced.is_empty())
    }
}

/// An error of one answer: the rebuilds of the other nodes can still work. An error of
/// the service, such as a bad key, a rate limit or no connection, is an error for each
/// node, so it stops the pass.
fn concerns_one_node(error: &EngineError) -> bool {
    match error {
        EngineError::Oracle(OracleError::InvalidAnswer(_))
        | EngineError::UnknownCitation { .. }
        | EngineError::NoCitation(_)
        | EngineError::SupersededReplacement { .. } => true,
        // The service refuses this request, for example because it is too long.
        EngineError::Oracle(OracleError::Status { status, .. }) => {
            matches!(status, 400 | 413 | 422)
        }
        _ => false,
    }
}

/// What the rebuild of one node did.
enum Rebuilt {
    Kept,
    Replaced(NodeId),
}

impl<S1, S2, R> Engine<S1, S2, R>
where
    S1: System1Oracle,
    S2: System2Oracle,
    R: CandidateRetriever,
{
    /// Rebuilds the dirty derived memories, each one after the nodes that it depends on.
    /// A node with no usable answer stays dirty, and so do the nodes that depend on it.
    /// The other nodes are rebuilt. An error of the service changes nothing.
    ///
    /// ponytail: one node at a time. The nodes of one level can run at the same time.
    pub async fn recompute(&mut self, now: i64) -> Result<RecomputeReport, EngineError> {
        self.pass(None, now).await
    }

    /// Rebuilds only the dirty derived memories of `ids` and the dirty ones that they
    /// depend on, through all levels. An id that is replaced stands for its latest
    /// version, and a clean one needs no work.
    ///
    /// The others stay dirty and are not in the report, but a node whose dependencies did
    /// not change becomes clean, because this needs no oracle call.
    pub async fn recompute_only(
        &mut self,
        ids: &[NodeId],
        now: i64,
    ) -> Result<RecomputeReport, EngineError> {
        let needed = needed(&self.graph, ids)?;
        self.pass(Some(&needed), now).await
    }

    async fn pass(
        &mut self,
        only: Option<&BTreeSet<NodeId>>,
        now: i64,
    ) -> Result<RecomputeReport, EngineError> {
        let (next, mut report) = plan(
            &self.graph,
            only,
            &self.system1,
            &self.system2,
            self.config.early_cutoff_threshold,
            now,
        )
        .await?;
        if report.has_changes() {
            report.generation = Some(self.commit(next, now)?);
        }
        Ok(report)
    }
}

fn needed(graph: &EvidenceGraph, ids: &[NodeId]) -> Result<BTreeSet<NodeId>, GraphError> {
    let mut open = Vec::new();
    for &id in ids {
        match graph.get(id).map(|node| &node.kind) {
            None => return Err(GraphError::UnknownNode(id)),
            Some(NodeKind::DerivedMemory { .. }) => open.extend(graph.latest(id)?),
            Some(_) => return Err(GraphError::NotDerived(id)),
        }
    }
    let mut needed = BTreeSet::new();
    while let Some(id) = open.pop() {
        if is_dirty(graph, id) && needed.insert(id) {
            // An earlier pass can have replaced a dependency of a node that it did not
            // rebuild. Then the manifest still has the old version.
            for dependency in graph.manifest(id)? {
                open.extend(graph.latest(dependency)?);
            }
        }
    }
    Ok(needed)
}

/// `only` has the nodes that this pass can rebuild. `None` means all of them.
async fn plan(
    graph: &EvidenceGraph,
    only: Option<&BTreeSet<NodeId>>,
    system1: &impl System1Oracle,
    system2: &impl System2Oracle,
    threshold: f64,
    now: i64,
) -> Result<(EvidenceGraph, RecomputeReport), EngineError> {
    let mut next = graph.clone();
    let mut report = RecomputeReport::default();

    for id in next.recompute_order() {
        let selected = only.is_none_or(|only| only.contains(&id));
        let manifest: BTreeSet<NodeId> = next.manifest(id)?.into_iter().collect();
        let mut updated = BTreeSet::new();
        for &dependency in &manifest {
            updated.extend(next.latest(dependency)?);
        }
        if updated
            .iter()
            .any(|&dependency| is_dirty(&next, dependency))
        {
            if selected {
                report.blocked.push(id);
            }
            continue;
        }
        // A dependency that was rebuilt with the same meaning kept its id. If this is
        // true for all dependencies, the cascade stops here.
        if updated == manifest {
            next.clear_dirty(id)?;
            report.unchanged.push(id);
            continue;
        }
        if !selected {
            continue;
        }

        match rebuild(
            &mut next, id, &manifest, updated, system1, system2, threshold, now,
        )
        .await
        {
            Ok(Rebuilt::Kept) => report.kept.push(id),
            Ok(Rebuilt::Replaced(new)) => report.replaced.push((id, new)),
            Err(error) if concerns_one_node(&error) => report.failed.push((id, error.to_string())),
            Err(error) => return Err(error),
        }
    }

    // The new text and the time can be those of a dirty node that this pass did not select.
    // Then the replacement waits for its own rebuild.
    for &(_, new) in &report.replaced {
        if only.is_some_and(|only| !only.contains(&new))
            && is_dirty(&next, new)
            && !report.blocked.contains(&new)
        {
            report.blocked.push(new);
        }
    }

    Ok((next, report))
}

/// Changes the graph only if it gives no error of `concerns_one_node`.
#[allow(clippy::too_many_arguments, reason = "the state of one pass")]
async fn rebuild(
    next: &mut EvidenceGraph,
    id: NodeId,
    manifest: &BTreeSet<NodeId>,
    updated: BTreeSet<NodeId>,
    system1: &impl System1Oracle,
    system2: &impl System2Oracle,
    threshold: f64,
    now: i64,
) -> Result<Rebuilt, EngineError> {
    let old_text = text_of(next, id);
    // The current versions of the dependencies that the old text uses.
    let mut used = BTreeSet::new();
    for dependency in next.citations(id)? {
        used.extend(next.latest(dependency)?);
    }
    let (used, only_read): (Vec<Dependency>, Vec<Dependency>) = updated
        .iter()
        .map(|&id| Dependency {
            id,
            text: text_of(next, id),
        })
        .partition(|dependency| used.contains(&dependency.id));
    let context = change_context(next, manifest)?;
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
        Ok(Rebuilt::Kept)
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
                manifest.extend(without(next, existing, read, EvidenceGraph::manifest)?);
                let mut citations = next.citations(existing)?;
                citations.extend(without(next, existing, cited, EvidenceGraph::citations)?);
                next.replace_manifest(existing, &manifest)?;
                next.cite(existing, &citations)?;
                existing
            }
            Err(error) => return Err(error.into()),
        };
        next.add_edge(new, id, EdgeKind::Supersedes)?;
        Ok(Rebuilt::Replaced(new))
    }
}

fn is_dirty(graph: &EvidenceGraph, id: NodeId) -> bool {
    let kind = graph.get(id).map(|node| &node.kind);
    matches!(kind, Some(NodeKind::DerivedMemory { dirty: true, .. }))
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

/// The report as version 0.3.0 stored it: with no failed and no blocked node.
mod report_v1 {
    use super::{NodeId, RecomputeReport};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    struct Report {
        generation: Option<u64>,
        unchanged: Vec<NodeId>,
        kept: Vec<NodeId>,
        replaced: Vec<(NodeId, NodeId)>,
    }

    pub fn serialize<S: Serializer>(report: &RecomputeReport, to: S) -> Result<S::Ok, S::Error> {
        Report {
            generation: report.generation,
            unchanged: report.unchanged.clone(),
            kept: report.kept.clone(),
            replaced: report.replaced.clone(),
        }
        .serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<RecomputeReport, D::Error> {
        let report = Report::deserialize(from)?;
        Ok(RecomputeReport {
            generation: report.generation,
            unchanged: report.unchanged,
            kept: report.kept,
            replaced: report.replaced,
            ..RecomputeReport::default()
        })
    }
}

/// A read-only recompute plan. Proposed text is in the System 2 calls.
/// The result graph records the retained value, including early cutoff.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct RecomputeReceipt {
    before: GraphSnapshot,
    after: GraphSnapshot,
    #[serde(with = "report_v1")]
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
        let (next, report) =
            plan(graph, None, &rec.wrap(s1), &rec.wrap(s2), threshold, now).await?;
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
        let RecomputeReport {
            failed, blocked, ..
        } = &self.report;
        // A pass with no failure has the same bytes as in version 0.3.0.
        Ok(if failed.is_empty() && blocked.is_empty() {
            storage::save(path.as_ref(), "recompute-v1", self)?
        } else {
            storage::save(path.as_ref(), "recompute-v2", &(self, failed, blocked))?
        })
    }
    pub fn open(path: impl AsRef<Path>, expected: &str) -> Result<Self, EngineError> {
        if let Ok(receipt) = storage::open(path.as_ref(), "recompute-v1", expected) {
            return Ok(receipt);
        }
        let (mut receipt, failed, blocked): (Self, _, _) =
            storage::open(path.as_ref(), "recompute-v2", expected)?;
        receipt.report.failed = failed;
        receipt.report.blocked = blocked;
        Ok(receipt)
    }

    pub async fn replay(&self) -> Result<EvidenceGraph, EngineError> {
        let graph = EvidenceGraph::restore(&self.before)?;
        let replay = self.calls.replay()?;
        let (next, report) = plan(
            &graph,
            None,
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
