//! What one generation changed.

use std::collections::BTreeMap;

use elench_core::{NodeId, NodeKind};
use serde_json::{Value, json};

use super::MemoryView;

/// The most events of one type.
const EVENTS: usize = 6;

impl MemoryView {
    /// The event of the old item in the parent shows this item.
    fn is_new_version(&self, id: NodeId, parent: Option<&Self>) -> bool {
        let was_current = |old: &NodeId| {
            parent.is_some_and(|parent| parent.graph.get(*old).is_some() && !parent.replaced(*old))
        };
        let earlier = self.graph.replaces(id, usize::MAX).unwrap_or_default();
        earlier.iter().any(was_current)
    }

    /// The difference between this generation and its parent, as one event for each type and
    /// kind of item. An item of `replaced` and `rebuilt` has the old and the new version.
    #[must_use]
    pub fn change(&self, parent: Option<&Self>) -> Value {
        let mut events: BTreeMap<(&str, &str), (usize, Vec<Value>)> = BTreeMap::new();
        let mut add = |event, kind, value: &dyn Fn() -> Value| {
            let (count, shown) = events.entry((event, kind)).or_default();
            *count += 1;
            if shown.len() < EVENTS {
                shown.push(value());
            }
        };
        for (id, node) in self.graph.nodes() {
            let Some(item) = self
                .read(id)
                .filter(|item| item.kind != "list" && item.state != "absent")
            else {
                continue;
            };
            let before = parent.and_then(|parent| parent.read(id));
            let was = before.as_ref().map(|item| item.state);
            let brief = || json!(self.brief(id));
            match (was, item.state) {
                // A new version shows with the item that it replaced.
                (Some("replaced"), _) => {}
                (_, "replaced") if was.is_some() => {
                    let event = if item.kind == "conclusion" {
                        "rebuilt"
                    } else {
                        "replaced"
                    };
                    add(event, item.kind, &|| self.replacement(id));
                }
                (None, _) if self.is_new_version(id, parent) => {}
                (None, _) => add("added", item.kind, &brief),
                (Some(was), "stale") if was != "stale" => add("stale", item.kind, &brief),
                (Some(was), "contradicted") if was != "contradicted" => {
                    add("contradicted", item.kind, &brief);
                }
                (Some("stale"), "current" | "no_value") => add("confirmed", item.kind, &brief),
                (Some(was), "retired") if was != "retired" => add("retired", item.kind, &brief),
                _ => {
                    let trials = |view: &Self| match view.graph.get(id).map(|node| &node.kind) {
                        Some(NodeKind::Rule { stats, .. }) => Some(stats.trials),
                        _ => None,
                    };
                    if matches!(node.kind, NodeKind::Rule { .. })
                        && parent.is_some_and(|parent| trials(parent) != trials(self))
                    {
                        add("scored", item.kind, &brief);
                    }
                }
            }
        }
        events
            .into_iter()
            .map(|((event, kind), (count, items))| json!({ "type": event, "kind": kind, "count": count, "items": items }))
            .collect()
    }
}
