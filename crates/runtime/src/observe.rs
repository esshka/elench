//! What a person must know about a memory: which conclusions are out of date and why, what
//! each generation changed, and where an item comes from. The values are JSON for a page.

use std::collections::{BTreeMap, BTreeSet};

use elench_core::{EdgeKind, EvidenceGraph, NodeId, NodeKind};
use serde_json::{Value, json};

use crate::engine::stale_reason;
use crate::local::{SOURCE, label, links};
use crate::report::numbers;

mod change;
#[cfg(test)]
mod tests;

/// The most characters of a text in a list. `MemoryView::item` gives the full text.
const SHORT: usize = 400;
/// The most items of one group, for example the conclusions that one change made stale.
const GROUP: usize = 8;
const GROUPS: usize = 20;
const LINKS: usize = 50;

/// One generation of a memory, ready for questions.
pub struct MemoryView {
    graph: EvidenceGraph,
    /// The graph is from a local store: its texts are records, and its times are counters.
    local: bool,
    /// The conclusions that a newer fact contradicts, with this fact.
    contradicted: BTreeMap<NodeId, NodeId>,
    /// The titles of the notes with a changed source, and these changes.
    notes: BTreeMap<NodeId, Vec<Value>>,
}

/// A filter for `MemoryView::items`. An empty value permits all items.
#[derive(Clone, Copy, Debug, Default)]
pub struct Filter<'a> {
    pub query: &'a str,
    pub kind: &'a str,
    /// A state of an item. With no state, the replaced items are not in the list.
    pub state: &'a str,
}

struct Item<'a> {
    kind: &'static str,
    title: Option<String>,
    cell: Option<[String; 3]>,
    text: std::borrow::Cow<'a, str>,
    state: &'static str,
}

fn time(kind: &NodeKind) -> Option<i64> {
    match kind {
        NodeKind::SourceFact { timestamp, .. } | NodeKind::DerivedMemory { timestamp, .. } => {
            Some(*timestamp)
        }
        NodeKind::Rule { .. } => None,
    }
}

fn short(text: &str) -> String {
    match text.char_indices().nth(SHORT) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.into(),
    }
}

impl MemoryView {
    #[must_use]
    pub fn new(graph: EvidenceGraph) -> Self {
        let local = graph.nodes().any(
            |(_, node)| matches!(&node.kind, NodeKind::SourceFact { source, .. } if source == SOURCE),
        );
        let contradicted = if local {
            BTreeMap::new()
        } else {
            graph
                .nodes()
                .filter(|(id, node)| {
                    matches!(node.kind, NodeKind::DerivedMemory { dirty: false, .. })
                        && !graph.is_superseded(*id).unwrap_or(true)
                })
                .filter_map(|(id, _)| Some((id, stale_reason(&graph, id).ok()??)))
                // A dirty source is a different problem, and it has its own group.
                .filter(|(_, reason)| {
                    matches!(
                        graph.get(*reason).map(|node| &node.kind),
                        Some(NodeKind::SourceFact { .. })
                    )
                })
                .collect()
        };
        let notes = if local {
            links::stale_titles(&graph).unwrap_or_default()
        } else {
            BTreeMap::new()
        };
        Self {
            graph,
            local,
            contradicted,
            notes,
        }
    }

    #[must_use]
    pub fn is_local(&self) -> bool {
        self.local
    }

    fn replaced(&self, id: NodeId) -> bool {
        self.graph.is_superseded(id).unwrap_or(false)
    }

    fn read(&self, id: NodeId) -> Option<Item<'_>> {
        let node = self.graph.get(id)?;
        let (mut kind, default) = match node.kind {
            NodeKind::SourceFact { .. } => ("fact", "current"),
            NodeKind::DerivedMemory { dirty: true, .. } => ("conclusion", "stale"),
            NodeKind::DerivedMemory { .. } => ("conclusion", "current"),
            NodeKind::Rule { retired: true, .. } => ("rule", "retired"),
            NodeKind::Rule { .. } => ("rule", "current"),
        };
        let mut state = default;
        let (mut title, mut cell, mut text) = (None, None, node.text.as_str().into());
        if self.local
            && let Some(label) = label::label(node)
        {
            let mut words = label.text;
            if label.absent && label.kind == "conclusion" {
                state = if state == "stale" { state } else { "no_value" };
            } else if label.absent && self.graph.replaces(id, 1).is_ok_and(|old| old.is_empty()) {
                // A formula read a field that no document had.
                (state, words) = ("absent", "no value".into());
            } else if label.absent {
                state = "removed";
            }
            (kind, title, text) = (label.kind, Some(label.title), words.into());
            cell = label.cell;
        }
        if self.contradicted.contains_key(&id) {
            state = "contradicted";
        }
        if self.notes.contains_key(&id) {
            state = "stale";
        }
        if self.replaced(id) {
            state = "replaced";
        }
        Some(Item {
            kind,
            title,
            cell,
            text,
            state,
        })
    }

    fn write(&self, id: NodeId, item: &Item<'_>, text: &str) -> Value {
        let mut value = json!({
            "id": id.to_string(),
            "kind": item.kind,
            "title": item.title,
            "text": text,
            "state": item.state,
        });
        match self.graph.get(id).map(|node| &node.kind) {
            Some(NodeKind::SourceFact { source, trust, .. }) if !self.local => {
                value["source"] = json!(source);
                value["trust"] = json!(trust);
            }
            Some(NodeKind::Rule { stats, .. }) => {
                value["trials"] = json!(stats.trials);
                value["mean"] = json!(stats.mean);
            }
            _ => {}
        }
        if let Some(cell) = &item.cell {
            value["cell"] = json!(cell);
        }
        // A local store has no clock: its time is a counter.
        if !self.local {
            value["time"] = json!(self.graph.get(id).and_then(|node| time(&node.kind)));
        }
        value
    }

    fn brief(&self, id: NodeId) -> Option<Value> {
        let item = self.read(id)?;
        Some(self.write(id, &item, &short(&item.text)))
    }

    fn briefs(&self, ids: impl IntoIterator<Item = NodeId>, limit: usize) -> Vec<Value> {
        ids.into_iter()
            .filter_map(|id| self.brief(id))
            .take(limit)
            .collect()
    }

    /// The replaced sources that made a conclusion stale, through all its stale sources.
    fn causes(&self, id: NodeId) -> BTreeSet<NodeId> {
        let mut causes = BTreeSet::new();
        let mut seen = BTreeSet::from([id]);
        let mut pending = vec![id];
        while let Some(id) = pending.pop() {
            for source in self.graph.manifest(id).unwrap_or_default() {
                if self.replaced(source) {
                    causes.insert(source);
                } else if self.is_dirty(source) && seen.insert(source) {
                    pending.push(source);
                }
            }
        }
        causes
    }

    fn is_dirty(&self, id: NodeId) -> bool {
        matches!(
            self.graph.get(id).map(|node| &node.kind),
            Some(NodeKind::DerivedMemory { dirty: true, .. })
        )
    }

    /// Each change with the conclusions that it made stale. A stale conclusion with no
    /// changed source is in the group `None`.
    fn stale(&self) -> Vec<(Option<NodeId>, Vec<NodeId>)> {
        let waiting: BTreeSet<NodeId> = self.graph.recompute_order().into_iter().collect();
        let changed: BTreeSet<NodeId> = waiting
            .iter()
            .flat_map(|&id| self.graph.manifest(id).unwrap_or_default())
            .filter(|&source| self.replaced(source))
            .collect();
        let mut unexplained = waiting.clone();
        let mut groups = Vec::new();
        for old in changed {
            let users = self.graph.dependents(old).unwrap_or_default();
            let users: Vec<NodeId> = users.intersection(&waiting).copied().collect();
            for id in &users {
                unexplained.remove(id);
            }
            groups.push((Some(old), users));
        }
        if !unexplained.is_empty() {
            groups.push((None, unexplained.into_iter().collect()));
        }
        groups.sort_by_key(|(_, ids)| std::cmp::Reverse(ids.len()));
        groups
    }

    fn replacement(&self, old: NodeId) -> Value {
        json!({
            "old": self.brief(old),
            "new": self.briefs(self.graph.latest(old).unwrap_or_default(), GROUP),
        })
    }

    /// The problems, the most important first. One change with many results is one problem.
    fn attention(&self) -> Vec<Value> {
        let stale = self.stale().into_iter().map(|(cause, ids)| {
            json!({
                "type": "stale",
                "cause": cause.map(|old| self.replacement(old)),
                "count": ids.len(),
                "items": self.briefs(ids, GROUP),
            })
        });

        let mut by_fact: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
        for (&id, &fact) in &self.contradicted {
            by_fact.entry(fact).or_default().push(id);
        }
        let contradicted = by_fact.into_iter().map(|(fact, ids)| {
            json!({
                "type": "contradicted",
                "fact": self.brief(fact),
                "count": ids.len(),
                "items": self.briefs(ids, GROUP),
            })
        });
        let mut found: Vec<Value> = stale.chain(contradicted).collect();

        let conclusions = || {
            self.graph
                .nodes()
                .filter(|(_, node)| matches!(node.kind, NodeKind::DerivedMemory { .. }))
                .map(|(id, _)| id)
        };
        if self.local {
            found.extend(self.notes.iter().map(|(&id, changes)| {
                let changes: Vec<Value> = changes
                    .iter()
                    .map(|change| {
                        let mut change = change.clone();
                        let source = serde_json::from_value(change["source"].take());
                        change["source"] = json!(source.map_or_else(|_| String::new(), |key| label::name_of(&key)));
                        change
                    })
                    .collect();
                json!({ "type": "note", "count": 1, "changes": changes, "items": self.briefs([id], 1) })
            }));
            let empty: Vec<NodeId> = conclusions()
                .filter(|&id| self.read(id).is_some_and(|item| item.state == "no_value"))
                .collect();
            if !empty.is_empty() {
                found.push(json!({
                    "type": "no_value",
                    "count": empty.len(),
                    "items": self.briefs(empty, GROUP),
                }));
            }
            return found;
        }
        found.extend(self.conflicts().into_iter().map(
            |(a, b)| json!({ "type": "conflict", "count": 2, "items": self.briefs([a, b], 2) }),
        ));
        found.extend(conclusions().filter_map(|id| {
            let item = self.read(id).filter(|item| item.state == "current")?;
            let numbers = numbers::unsourced(&self.graph, id);
            (!numbers.is_empty()).then(|| {
                json!({
                    "type": "number",
                    "count": 1,
                    "numbers": numbers,
                    "items": [self.write(id, &item, &short(&item.text))],
                })
            })
        }));
        found
    }

    /// Two current facts that contradict each other.
    fn conflicts(&self) -> BTreeSet<(NodeId, NodeId)> {
        let is_fact = |id| {
            matches!(
                self.graph.get(id).map(|node| &node.kind),
                Some(NodeKind::SourceFact { .. })
            ) && !self.replaced(id)
        };
        self.graph
            .edges()
            .into_iter()
            .filter(|&(a, b, kind)| kind == EdgeKind::Contradicts && is_fact(a) && is_fact(b))
            .map(|(a, b, _)| (a.min(b), a.max(b)))
            .collect()
    }

    #[must_use]
    pub fn overview(&self) -> Value {
        let mut counts: BTreeMap<&str, BTreeMap<&str, usize>> = BTreeMap::new();
        for item in self.graph.nodes().filter_map(|(id, _)| self.read(id)) {
            *counts
                .entry(item.kind)
                .or_default()
                .entry(item.state)
                .or_default() += 1;
        }
        let mut attention = self.attention();
        let total = attention.len();
        let of_type = |names: &[&str]| {
            let found = attention
                .iter()
                .filter(|p| names.iter().any(|name| p["type"] == *name));
            found.count()
        };
        let (changes, checks) = (
            of_type(&["stale"]),
            of_type(&["conflict", "number", "note"]),
        );
        attention.truncate(GROUPS);
        json!({
            "local": self.local,
            "counts": counts,
            "attention": attention,
            "attention_total": total,
            // The list can be shorter than these counts.
            "changes": changes,
            "checks": checks,
        })
    }

    /// The items that obey the filter, the newest first. In a local store, the outputs are
    /// first, and the fields of one document are together.
    #[must_use]
    pub fn items(&self, filter: Filter<'_>, limit: usize) -> Value {
        let query = filter.query.trim().to_lowercase();
        let has = |text: &str| text.to_lowercase().contains(&query);
        let mut found: Vec<_> = self
            .graph
            .nodes()
            .filter_map(|(id, node)| Some((time(&node.kind), id, self.read(id)?)))
            .filter(|(_, _, item)| match filter.kind {
                // Each output of a rule has a formula. They hide the values in a list.
                "" => {
                    !query.is_empty()
                        || !filter.state.is_empty()
                        || !matches!(item.kind, "formula" | "list")
                }
                kind => item.kind == kind,
            })
            .filter(|(_, _, item)| match filter.state {
                "" => !matches!(item.state, "replaced" | "removed" | "retired" | "absent"),
                state => item.state == state,
            })
            .filter(|(_, id, item)| {
                query.is_empty()
                    || has(&item.text)
                    || item.title.as_deref().is_some_and(has)
                    || id.to_string().starts_with(&query)
                    || matches!(
                        self.graph.get(*id).map(|node| &node.kind),
                        Some(NodeKind::SourceFact { source, .. }) if !self.local && has(source)
                    )
            })
            .collect();
        found.sort_by(|a, b| {
            let order = b.0.cmp(&a.0).then_with(|| a.2.title.cmp(&b.2.title));
            let order = order.then(a.1.cmp(&b.1));
            if self.local {
                let place = (a.2.kind, &a.2.cell).cmp(&(b.2.kind, &b.2.cell));
                place.then(order)
            } else {
                order
            }
        });
        let items: Vec<Value> = found
            .iter()
            .take(limit)
            .map(|(_, id, item)| self.write(*id, item, &short(&item.text)))
            .collect();
        json!({ "items": items, "total": found.len() })
    }

    /// One item with its sources, its users and its earlier versions. `None` for an id that
    /// is not in this generation.
    #[must_use]
    pub fn item(&self, id: NodeId) -> Option<Value> {
        let item = self.read(id)?;
        let mut value = self.write(id, &item, &item.text);
        let edges = self.graph.edges_of(id).ok()?;
        let sources = self.graph.manifest(id).ok()?;
        let cited = self.graph.citations(id).ok()?;
        let users: Vec<NodeId> = edges
            .iter()
            .filter(|&&(_, to, kind)| kind == EdgeKind::DependsOn && to == id)
            .map(|&(from, _, _)| from)
            // The old version of a user is history.
            .filter(|&user| !self.replaced(user))
            .collect();
        let conflicts: BTreeSet<NodeId> = edges
            .iter()
            .filter(|&&(_, _, kind)| kind == EdgeKind::Contradicts)
            .map(|&(from, to, _)| if from == id { to } else { from })
            .filter(|&other| !self.replaced(other))
            .collect();
        let mut earlier = self.graph.replaces(id, usize::MAX).ok()?;
        earlier.sort_by_key(|&old| {
            std::cmp::Reverse(self.graph.get(old).and_then(|node| time(&node.kind)))
        });
        let newer = if self.replaced(id) {
            self.graph.latest(id).ok()?
        } else {
            Vec::new()
        };
        value["source_count"] = json!(sources.len());
        value["sources"] = sources
            .iter()
            .take(LINKS)
            .filter_map(|&source| {
                let mut entry = self.brief(source)?;
                entry["cited"] = json!(cited.contains(&source));
                Some(entry)
            })
            .collect();
        value["user_count"] = json!(users.len());
        value["users"] = json!(self.briefs(users, LINKS));
        value["conflicts"] = json!(self.briefs(conflicts, LINKS));
        value["earlier"] = json!(self.briefs(earlier, LINKS));
        value["newer"] = json!(self.briefs(newer, LINKS));
        if item.state == "stale" {
            let causes = self.causes(id);
            value["cause_count"] = json!(causes.len());
            let shown = causes.iter().take(GROUPS);
            value["causes"] = shown.map(|&old| self.replacement(old)).collect();
        }
        if let Some(&fact) = self.contradicted.get(&id) {
            value["contradicted_by"] = json!(self.brief(fact));
        }
        Some(value)
    }
}
