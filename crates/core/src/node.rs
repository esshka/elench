use serde::{Deserialize, Serialize};

use crate::bandit::RuleStats;
use crate::id::NodeId;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub text: String,
    pub kind: NodeKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum NodeKind {
    SourceFact {
        source: String,
        timestamp: i64,
        trust: f64,
    },
    /// The manifest is not a field: it is the set of `DependsOn` edges in the graph.
    DerivedMemory { timestamp: i64, dirty: bool },
    Rule {
        stats: RuleStats,
        token_cost: usize,
        /// The curator removed the rule from the playbook. The node stays, so that the
        /// same text cannot come back as a new rule.
        retired: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum EdgeKind {
    Supports,
    Contradicts,
    DependsOn,
    Supersedes,
    /// A dependency that the text uses. A derived memory has these edges only if it uses
    /// a part of its manifest: with none of them, it uses the full manifest.
    /// The stored value is the position in this list, so a new kind goes to the end.
    Cites,
}

impl Node {
    /// Only immutable content goes into the id. Trust, the dirty flag, the manifest, the
    /// rule statistics and the retired flag are state: they change while the node keeps its identity.
    #[must_use]
    pub fn id(&self) -> NodeId {
        let text = self.text.as_bytes();
        match &self.kind {
            NodeKind::SourceFact {
                source, timestamp, ..
            } => NodeId::of_content(0, &[text, source.as_bytes(), &timestamp.to_le_bytes()]),
            NodeKind::DerivedMemory { timestamp, .. } => {
                NodeId::of_content(1, &[text, &timestamp.to_le_bytes()])
            }
            NodeKind::Rule { .. } => NodeId::of_content(2, &[text]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fact(text: &str, source: &str, timestamp: i64, trust: f64) -> Node {
        Node {
            text: text.into(),
            kind: NodeKind::SourceFact {
                source: source.into(),
                timestamp,
                trust,
            },
        }
    }

    fn derived(text: &str, dirty: bool) -> Node {
        Node {
            text: text.into(),
            kind: NodeKind::DerivedMemory {
                timestamp: 0,
                dirty,
            },
        }
    }

    fn rule(text: &str, stats: RuleStats, token_cost: usize) -> Node {
        Node {
            text: text.into(),
            kind: NodeKind::Rule {
                stats,
                token_cost,
                retired: false,
            },
        }
    }

    // If this fails, the id format changed: add a FORMAT entry to CHANGELOG.md, then update the hex.
    #[test]
    fn id_format_is_frozen() {
        let id = fact("The sky is blue.", "user", 1_700_000_000, 0.9).id();
        assert_eq!(
            id.to_string(),
            "11e132398886d82008d469918ad4adb2dd5b371cc34c83f75d030d0fbd5cf5f6"
        );
        assert_eq!(
            derived("The sky is blue.", false).id().to_string(),
            "745c1fe0065863be09bf1522b0d2a227b4879eb7b24d39e179fe6d25762adf09"
        );
        assert_eq!(
            rule("The sky is blue.", RuleStats::default(), 0)
                .id()
                .to_string(),
            "41714afc5b74cf613585917c29cb6c8868d7ab27cf17eba621e39f3e9b453370"
        );
    }

    #[test]
    fn same_content_gives_same_id() {
        assert_eq!(fact("a", "s", 1, 0.5).id(), fact("a", "s", 1, 0.5).id());
    }

    #[test]
    fn each_content_field_changes_the_id() {
        let base = fact("a", "s", 1, 0.5).id();
        assert_ne!(base, fact("b", "s", 1, 0.5).id());
        assert_ne!(base, fact("a", "t", 1, 0.5).id());
        assert_ne!(base, fact("a", "s", 2, 0.5).id());
    }

    #[test]
    fn text_and_source_do_not_run_together() {
        assert_ne!(fact("ab", "c", 1, 0.5).id(), fact("a", "bc", 1, 0.5).id());
    }

    #[test]
    fn same_text_under_different_kinds_gives_different_ids() {
        let ids = [
            fact("x", "", 0, 0.5).id(),
            derived("x", false).id(),
            rule("x", RuleStats::default(), 0).id(),
        ];
        assert_ne!(ids[0], ids[1]);
        assert_ne!(ids[0], ids[2]);
        assert_ne!(ids[1], ids[2]);
    }

    #[test]
    fn state_is_not_part_of_the_id() {
        assert_eq!(fact("a", "s", 1, 0.1).id(), fact("a", "s", 1, 0.9).id());
        assert_eq!(derived("d", false).id(), derived("d", true).id());

        let used = RuleStats {
            trials: 3,
            mean: 0.9,
        };
        assert_eq!(
            rule("r", RuleStats::default(), 10).id(),
            rule("r", used, 99).id()
        );
    }
}
