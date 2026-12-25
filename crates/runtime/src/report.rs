//! The results as JSON values, for a caller that is not Rust: the Python binding and the
//! MCP server give these values. A node id is its hexadecimal text.

use std::collections::BTreeSet;

use elench_core::{ContextLock, EdgeKind, EvidenceGraph, NodeId, NodeKind, RuleStats};
use elench_store::CacheStats;
use serde_json::{Value, json};

use crate::{
    EditOutcome, EvolveReport, IngestBatchReport, LlmUsage, PruneReport, RecomputeReport, RuleEdit,
    TaskRun,
};

pub(crate) mod numbers;

fn ids(ids: &[NodeId]) -> Vec<String> {
    ids.iter().map(ToString::to_string).collect()
}

fn kind_name(kind: &NodeKind) -> &'static str {
    match kind {
        NodeKind::SourceFact { .. } => "fact",
        NodeKind::DerivedMemory { .. } => "derived",
        NodeKind::Rule { .. } => "rule",
    }
}

fn edge_name(kind: EdgeKind) -> &'static str {
    match kind {
        EdgeKind::Supports => "supports",
        EdgeKind::Contradicts => "contradicts",
        EdgeKind::DependsOn => "depends_on",
        EdgeKind::Supersedes => "supersedes",
        EdgeKind::Cites => "cites",
    }
}

#[must_use]
pub fn added(id: NodeId, generation: u64) -> Value {
    json!({ "id": id.to_string(), "generation": generation })
}

/// The new derived memory with the sources that the engine recorded for it.
#[must_use]
pub fn conclusion(graph: &EvidenceGraph, id: NodeId, generation: u64) -> Value {
    let mut value = added(id, generation);
    value["dirty"] = json!(is_dirty(graph, id));
    value["manifest_ids"] = json!(ids(&graph.manifest(id).unwrap_or_default()));
    value["cited_ids"] = json!(ids(&graph.citations(id).unwrap_or_default()));
    value
}

/// The items that a search found. A dirty derived memory has an old text, so the result
/// gives only its id.
#[must_use]
pub fn search(found: &[NodeId], graph: &EvidenceGraph) -> Value {
    let (dirty, current): (Vec<NodeId>, Vec<NodeId>) =
        found.iter().partition(|&&id| is_dirty(graph, id));
    let items: Vec<Value> = current
        .into_iter()
        .filter_map(|id| brief(graph, id))
        .collect();
    json!({ "items": items, "dirty_ids": ids(&dirty) })
}

fn is_dirty(graph: &EvidenceGraph, id: NodeId) -> bool {
    let kind = graph.get(id).map(|node| &node.kind);
    matches!(kind, Some(NodeKind::DerivedMemory { dirty: true, .. }))
}

fn edges(edges: &[(NodeId, NodeId, EdgeKind)]) -> Vec<Value> {
    edges
        .iter()
        .map(|&(from, to, kind)| {
            json!({ "from": from.to_string(), "to": to.to_string(), "kind": edge_name(kind) })
        })
        .collect()
}

/// The report of a batch of one fact, in the form of a single ingest.
#[must_use]
pub fn ingest_one(report: &IngestBatchReport) -> Value {
    let fact = &report.facts[0];
    json!({
        "id": fact.id.to_string(),
        "generation": report.generation,
        "edges": edges(&fact.edges),
        "dirtied": ids(&fact.dirtied),
    })
}

#[must_use]
pub fn ingest_batch(report: &IngestBatchReport) -> Value {
    let facts: Vec<Value> = report
        .facts
        .iter()
        .map(|fact| {
            json!({
                "id": fact.id.to_string(),
                "edges": edges(&fact.edges),
                "dirtied": ids(&fact.dirtied),
            })
        })
        .collect();
    json!({ "generation": report.generation, "facts": facts })
}

#[must_use]
pub fn recompute(report: &RecomputeReport) -> Value {
    let replaced: Vec<Value> = report
        .replaced
        .iter()
        .map(|(old, new)| json!({ "old": old.to_string(), "new": new.to_string() }))
        .collect();
    let failed: Vec<Value> = report
        .failed
        .iter()
        .map(|(id, error)| json!({ "id": id.to_string(), "error": error }))
        .collect();
    json!({
        "generation": report.generation,
        "unchanged": ids(&report.unchanged),
        "kept": ids(&report.kept),
        "replaced": replaced,
        "failed": failed,
        "blocked": ids(&report.blocked),
    })
}

/// The report with the numbers of each rebuilt conclusion that none of its sources has.
/// `graph` is the graph after the pass.
#[must_use]
pub fn rebuild(report: &RecomputeReport, graph: &EvidenceGraph) -> Value {
    let new = report.replaced.iter().map(|&(_, new)| new);
    // Two old nodes can have one replacement.
    let rebuilt: BTreeSet<NodeId> = report.kept.iter().copied().chain(new).collect();
    let unsourced: Vec<Value> = rebuilt
        .into_iter()
        .map(|id| (id, numbers::unsourced(graph, id)))
        .filter(|(_, numbers)| !numbers.is_empty())
        .map(|(id, numbers)| json!({ "id": id.to_string(), "numbers": numbers }))
        .collect();
    let mut value = recompute(report);
    value["unsourced_numbers"] = json!(unsourced);
    value
}

fn brief(graph: &EvidenceGraph, id: NodeId) -> Option<Value> {
    let node = graph.get(id)?;
    Some(json!({
        "id": id.to_string(),
        "kind": kind_name(&node.kind),
        "text": node.text,
        "timestamp": timestamp(&node.kind),
    }))
}

/// The nodes that `id` superseded, through `history_depth` levels.
fn replaced(graph: &EvidenceGraph, id: NodeId, history_depth: usize) -> Option<Vec<Value>> {
    let replaced = graph.replaces(id, history_depth).ok()?;
    Some(
        replaced
            .into_iter()
            .filter_map(|old| brief(graph, old))
            .collect(),
    )
}

/// `history_depth` is the number of `Supersedes` levels in the `replaces` list of a node.
#[must_use]
pub fn lock(lock: &ContextLock, graph: &EvidenceGraph, history_depth: usize) -> Value {
    let active_nodes: Vec<Value> = lock
        .active_nodes
        .iter()
        .filter_map(|&id| {
            let mut active = brief(graph, id)?;
            active["replaces"] = Value::Array(replaced(graph, id, history_depth)?);
            Some(active)
        })
        .collect();
    let dropped_conflicts: Vec<Value> = lock
        .dropped_conflicts
        .iter()
        .map(|(kept, dropped)| json!({ "kept": kept.to_string(), "dropped": dropped.to_string() }))
        .collect();
    json!({
        "generation": lock.generation,
        "active_nodes": active_nodes,
        "dropped_conflicts": dropped_conflicts,
    })
}

/// The lock with the derived memories of `Engine::stale_matches`, which it leaves out.
#[must_use]
pub fn context(
    context: &ContextLock,
    stale: &[NodeId],
    graph: &EvidenceGraph,
    history_depth: usize,
) -> Value {
    let (dirty, contradicted): (Vec<NodeId>, Vec<NodeId>) =
        stale.iter().partition(|&&id| is_dirty(graph, id));
    let mut value = lock(context, graph, history_depth);
    value["dirty_ids"] = json!(ids(&dirty));
    value["contradicted_ids"] = json!(ids(&contradicted));
    value
}

#[must_use]
pub fn task_run(run: &TaskRun, graph: &EvidenceGraph, history_depth: usize) -> Value {
    json!({
        "answer": run.result.answer,
        "steps": run.result.steps,
        "lock": lock(&run.lock, graph, history_depth),
    })
}

#[must_use]
pub fn evolve(report: &EvolveReport) -> Value {
    let probe = report.probe.as_ref().map(
        |probe| json!({ "rules": ids(&probe.rules), "v_sub": probe.v_sub, "reward": probe.reward }),
    );
    let edits: Vec<Value> = report
        .edits
        .iter()
        .map(|edit| match edit {
            RuleEdit::Add { text } => json!({ "op": "add", "text": text }),
            RuleEdit::Replace { rule, text } => {
                json!({ "op": "replace", "rule": rule.to_string(), "text": text })
            }
            RuleEdit::Retire { rule } => json!({ "op": "retire", "rule": rule.to_string() }),
        })
        .collect();
    let outcome = match &report.outcome {
        EditOutcome::NoEdit => json!({ "status": "no_edit" }),
        EditOutcome::Accepted { v_post } => json!({ "status": "accepted", "v_post": v_post }),
        EditOutcome::NotBetter { v_post } => json!({ "status": "not_better", "v_post": v_post }),
        EditOutcome::Invalid { reason } => json!({ "status": "invalid", "reason": reason }),
        EditOutcome::Ungated => json!({ "status": "ungated" }),
    };
    json!({
        "v_pre": report.v_pre,
        "probe": probe,
        "evidence": report.evidence,
        "edits": edits,
        "outcome": outcome,
        "tries": report.tries,
        "generation": report.generation,
    })
}

/// The rules that are not superseded and not retired, sorted by id.
fn active_rules(graph: &EvidenceGraph) -> Vec<(NodeId, &str, RuleStats, usize)> {
    graph
        .nodes()
        .filter(|&(id, _)| !graph.is_superseded(id).unwrap_or(true))
        .filter_map(|(id, node)| match node.kind {
            NodeKind::Rule {
                stats,
                token_cost,
                retired: false,
            } => Some((id, node.text.as_str(), stats, token_cost)),
            _ => None,
        })
        .collect()
}

/// The bounds of each rule use the trials of the active rules.
fn total_trials(graph: &EvidenceGraph) -> u32 {
    active_rules(graph)
        .iter()
        .map(|(_, _, stats, _)| stats.trials)
        .sum()
}

/// The active rules of the playbook with their values, sorted by id.
#[must_use]
pub fn rules(graph: &EvidenceGraph, beta: f64) -> Value {
    let total_trials = total_trials(graph);
    active_rules(graph)
        .iter()
        .map(|&(id, text, stats, token_cost)| {
            json!({
                "id": id.to_string(),
                "text": text,
                "trials": stats.trials,
                "mean": stats.mean,
                "lcb": stats.lcb(total_trials, beta),
                "token_cost": token_cost,
            })
        })
        .collect()
}

fn timestamp(kind: &NodeKind) -> Option<i64> {
    match kind {
        NodeKind::SourceFact { timestamp, .. } | NodeKind::DerivedMemory { timestamp, .. } => {
            Some(*timestamp)
        }
        NodeKind::Rule { .. } => None,
    }
}

/// The derived memories that wait for a rebuild, sorted by id. Each one shows which
/// nodes of its manifest are superseded or dirty.
#[must_use]
pub fn dirty(graph: &EvidenceGraph) -> Value {
    // The same set as the count `dirty` of `stats`.
    let mut waiting = graph.recompute_order();
    waiting.sort_unstable();
    waiting
        .into_iter()
        .filter_map(|id| {
            let node = graph.get(id)?;
            let manifest = graph.manifest(id).ok()?;
            let superseded: Vec<NodeId> = manifest
                .iter()
                .copied()
                .filter(|&dependency| graph.is_superseded(dependency).unwrap_or(false))
                .collect();
            let stale: Vec<NodeId> = manifest
                .iter()
                .copied()
                .filter(|&id| is_dirty(graph, id))
                .collect();
            Some(json!({
                "id": id.to_string(),
                "text": node.text,
                "timestamp": timestamp(&node.kind),
                "manifest_ids": ids(&manifest),
                "superseded_dependencies": ids(&superseded),
                "dirty_dependencies": ids(&stale),
            }))
        })
        .collect()
}

/// All data of one node, or `None` for an id that is not in the graph. `history_depth`
/// is the number of `Supersedes` levels in its `replaces` list.
#[must_use]
pub fn node(graph: &EvidenceGraph, id: NodeId, history_depth: usize, beta: f64) -> Option<Value> {
    let node = graph.get(id)?;
    let mut value = brief(graph, id)?;
    match &node.kind {
        NodeKind::SourceFact { source, trust, .. } => {
            value["source"] = json!(source);
            value["trust"] = json!(trust);
        }
        NodeKind::DerivedMemory { dirty, .. } => {
            value["dirty"] = json!(dirty);
            value["manifest_ids"] = json!(ids(&graph.manifest(id).ok()?));
        }
        NodeKind::Rule {
            stats,
            token_cost,
            retired,
        } => {
            value["trials"] = json!(stats.trials);
            value["mean"] = json!(stats.mean);
            value["lcb"] = json!(stats.lcb(total_trials(graph), beta));
            value["token_cost"] = json!(token_cost);
            value["retired"] = json!(retired);
        }
    }
    value["superseded"] = json!(graph.is_superseded(id).ok()?);
    value["edges"] = json!(edges(&graph.edges_of(id).ok()?));
    value["replaces"] = Value::Array(replaced(graph, id, history_depth)?);
    Some(value)
}

/// A list of nodes: the newest first, then in id order. A rule has no time, so the
/// rules come last. `kind` is `fact`, `derived` or `rule`: a different text is an error.
pub fn nodes(
    graph: &EvidenceGraph,
    kind: Option<&str>,
    include_superseded: bool,
    limit: usize,
) -> Result<Value, String> {
    if let Some(kind) = kind
        && !["fact", "derived", "rule"].contains(&kind)
    {
        return Err(format!(
            "`{kind}` is not a node kind: use `fact`, `derived` or `rule`"
        ));
    }
    let mut found: Vec<(Option<i64>, NodeId, Value)> = graph
        .nodes()
        .filter(|(_, node)| kind.is_none_or(|kind| kind_name(&node.kind) == kind))
        .filter_map(|(id, node)| {
            let superseded = graph.is_superseded(id).ok()?;
            let mut entry = brief(graph, id)?;
            entry["superseded"] = json!(superseded);
            (include_superseded || !superseded).then_some((timestamp(&node.kind), id, entry))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    Ok(found
        .into_iter()
        .take(limit)
        .map(|(_, _, entry)| entry)
        .collect())
}

#[must_use]
pub fn prune(report: &PruneReport) -> Value {
    json!({ "retired": ids(&report.retired), "generation": report.generation })
}

#[must_use]
pub fn llm_usage(usage: LlmUsage) -> Value {
    json!({
        "calls": usage.calls,
        "prompt_tokens": usage.prompt_tokens,
        "completion_tokens": usage.completion_tokens,
        "reasoning_tokens": usage.reasoning_tokens,
        "cost": usage.cost,
    })
}

#[must_use]
pub fn cache(stats: CacheStats) -> Value {
    json!({ "hits": stats.hits, "misses": stats.misses })
}

#[must_use]
pub fn stats(graph: &EvidenceGraph, head_generation: Option<u64>) -> Value {
    let count = |name: &str| {
        graph
            .nodes()
            .filter(|(_, node)| kind_name(&node.kind) == name)
            .count()
    };
    let superseded = graph
        .nodes()
        .filter(|&(id, _)| graph.is_superseded(id).unwrap_or(false))
        .count();
    let retired = graph
        .nodes()
        .filter(|(_, node)| matches!(node.kind, NodeKind::Rule { retired: true, .. }))
        .count();
    json!({
        "head_generation": head_generation,
        "nodes": graph.len(),
        "facts": count("fact"),
        "derived": count("derived"),
        "rules": count("rule"),
        "retired": retired,
        "edges": graph.edges().len(),
        // A replaced node stays dirty in the graph. Only the nodes that wait for a rebuild
        // are in this count, so that a loop "until dirty is 0" stops.
        "dirty": graph.recompute_order().len(),
        "superseded": superseded,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two facts, a plan made from the first fact, and a rule. `reverse` changes the
    /// order of the inserts and not the content.
    fn graph(reverse: bool) -> (EvidenceGraph, [NodeId; 4]) {
        let mut graph = EvidenceGraph::new();
        let rule = |graph: &mut EvidenceGraph| graph.insert_rule("Cite the source.", 4).unwrap();
        let fact = |graph: &mut EvidenceGraph, text: &str, time| {
            graph.insert_fact(text, "user", time, 0.5).unwrap()
        };
        let (paris, team, rule) = if reverse {
            let rule = rule(&mut graph);
            let team = fact(&mut graph, "The team has ten persons.", 5);
            (fact(&mut graph, "The office is in Paris.", 1), team, rule)
        } else {
            let paris = fact(&mut graph, "The office is in Paris.", 1);
            let team = fact(&mut graph, "The team has ten persons.", 5);
            (paris, team, rule(&mut graph))
        };
        let plan = graph.insert_derived("Book a train.", 3, &[paris]).unwrap();
        (graph, [paris, team, plan, rule])
    }

    #[test]
    fn the_node_lists_do_not_change_with_the_insertion_order() {
        let (first, [paris, team, plan, rule]) = graph(false);
        let (second, _) = graph(true);

        let list = nodes(&first, None, false, 50).unwrap();
        assert_eq!(list, nodes(&second, None, false, 50).unwrap());
        // The newest first. The rule has no time, so it is last.
        let listed: Vec<&str> = list
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["id"].as_str().unwrap())
            .collect();
        let expected = [team, plan, paris, rule].map(|id| id.to_string());
        assert_eq!(listed, expected);
        assert_eq!(list[3]["timestamp"], Value::Null);
        assert_eq!(
            nodes(&first, Some("rule"), false, 50).unwrap()[0]["id"],
            rule.to_string()
        );
        assert!(nodes(&first, Some("plan"), false, 50).is_err());

        for id in [paris, team, plan, rule] {
            assert_eq!(node(&first, id, 1, 1.0), node(&second, id, 1, 1.0));
        }
        assert_eq!(
            node(&first, plan, 1, 1.0).unwrap()["manifest_ids"],
            json!([paris.to_string()])
        );
        assert_eq!(node(&first, NodeId::from_bytes([0; 32]), 1, 1.0), None);
    }

    #[test]
    fn a_dirty_node_shows_its_stale_dependencies() {
        let (mut graph, [paris, team, plan, _]) = graph(false);
        assert_eq!(dirty(&graph), json!([]));
        let seats = graph
            .insert_derived("Reserve seats.", 4, &[plan, team])
            .unwrap();
        let berlin = graph
            .insert_fact("The office moved to Berlin.", "user", 6, 1.0)
            .unwrap();
        graph.add_edge(berlin, paris, EdgeKind::Supersedes).unwrap();

        let mut expected = [
            json!({
                "id": plan.to_string(), "text": "Book a train.", "timestamp": 3,
                "manifest_ids": [paris.to_string()],
                "superseded_dependencies": [paris.to_string()], "dirty_dependencies": [],
            }),
            json!({
                "id": seats.to_string(), "text": "Reserve seats.", "timestamp": 4,
                "manifest_ids": ids(&graph.manifest(seats).unwrap()),
                "superseded_dependencies": [], "dirty_dependencies": [plan.to_string()],
            }),
        ];
        expected.sort_by_key(|entry| entry["id"].as_str().unwrap().to_string());
        assert_eq!(dirty(&graph), json!(expected));
        assert_eq!(stats(&graph, None)["dirty"], 2);
    }
}
