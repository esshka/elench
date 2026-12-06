use super::*;
use crate::bandit::RewardEstimator::{Ema, SampleMean};

#[test]
fn insert_fact_stores_the_node() {
    let mut graph = EvidenceGraph::new();
    let id = graph.insert_fact("sky is blue", "user", 42, 0.8).unwrap();

    let node = graph.get(id).unwrap();
    assert_eq!(node.text, "sky is blue");
    assert_eq!(node.id(), id);
    assert_eq!(graph.len(), 1);
}

#[test]
fn insert_of_the_same_content_twice_is_an_error() {
    let mut graph = EvidenceGraph::new();
    let id = fact(&mut graph, "a");

    assert_eq!(
        graph.insert_fact("a", "test", 0, 0.2),
        Err(GraphError::DuplicateNode(id))
    );
    assert_eq!(graph.len(), 1);
}

#[test]
fn the_same_fact_at_a_later_time_is_a_new_node() {
    let mut graph = EvidenceGraph::new();
    let first = graph.insert_fact("CEO is Alice", "hr", 1, 1.0).unwrap();
    let again = graph.insert_fact("CEO is Alice", "hr", 3, 1.0).unwrap();

    assert_ne!(first, again);
    assert_eq!(graph.len(), 2);
}

#[test]
fn the_same_rule_text_is_one_node() {
    let mut graph = EvidenceGraph::new();
    let rule = graph.insert_rule("cite the source", 5).unwrap();

    assert_eq!(
        graph.insert_rule("cite the source", 9),
        Err(GraphError::DuplicateNode(rule))
    );
}

#[test]
fn insert_fact_rejects_trust_outside_the_unit_interval() {
    let mut graph = EvidenceGraph::new();
    for bad in [-0.1, 1.1, f64::INFINITY] {
        assert_eq!(
            graph.insert_fact("a", "test", 0, bad),
            Err(GraphError::InvalidTrust(bad))
        );
    }
    assert!(graph.insert_fact("a", "test", 0, f64::NAN).is_err());
    assert!(graph.is_empty());
}

#[test]
fn insert_derived_must_have_a_manifest() {
    let mut graph = EvidenceGraph::new();
    assert_eq!(
        graph.insert_derived("d", 0, &[]),
        Err(GraphError::EmptyManifest)
    );
    assert!(graph.is_empty());
}

#[test]
fn insert_derived_with_an_unknown_dependency_changes_nothing() {
    let mut graph = EvidenceGraph::new();
    let known = fact(&mut graph, "a");

    assert_eq!(
        graph.insert_derived("d", 0, &[known, UNKNOWN]),
        Err(GraphError::UnknownNode(UNKNOWN))
    );
    assert_eq!(graph.len(), 1);
    assert!(graph.edges().is_empty());
}

#[test]
fn manifest_is_sorted_and_has_no_duplicates() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let b = fact(&mut graph, "b");
    let c = fact(&mut graph, "c");
    let d = derived(&mut graph, "d", &[c, a, b, a]);

    assert_eq!(graph.manifest(d), Ok(sorted(vec![a, b, c])));
    assert_eq!(graph.edges().len(), 3);
}

#[test]
fn manifest_of_a_fact_is_empty() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    assert_eq!(graph.manifest(a), Ok(vec![]));
}

#[test]
fn a_new_derived_memory_is_clean() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let d = derived(&mut graph, "d", &[a]);

    assert!(!is_dirty(&graph, d));
    assert!(graph.has_edge(d, a, EdgeKind::DependsOn));
}

#[test]
fn record_reward_updates_the_rule() {
    let mut graph = EvidenceGraph::new();
    let rule = graph.insert_rule("cite the source", 12).unwrap();

    graph.record_reward(rule, 1.0, SampleMean).unwrap();
    graph.record_reward(rule, 0.5, SampleMean).unwrap();

    let stats = graph.rule_stats()[&rule];
    assert_eq!(stats.trials, 2);
    assert!((stats.mean - 0.75).abs() < 1e-12);
}

#[test]
fn record_reward_uses_the_given_estimator() {
    let mut graph = EvidenceGraph::new();
    let rule = graph.insert_rule("r", 1).unwrap();

    // The first reward sets the mean. The second reward moves it by alpha.
    graph.record_reward(rule, 1.0, Ema { alpha: 0.2 }).unwrap();
    graph.record_reward(rule, 0.0, Ema { alpha: 0.2 }).unwrap();
    assert!((graph.rule_stats()[&rule].mean - 0.8).abs() < 1e-12);
}

#[test]
fn record_reward_with_a_bad_reward_changes_nothing() {
    let mut graph = EvidenceGraph::new();
    let rule = graph.insert_rule("r", 1).unwrap();

    assert_eq!(
        graph.record_reward(rule, 1.5, SampleMean),
        Err(GraphError::Bandit(BanditError::InvalidReward(1.5)))
    );
    assert_eq!(graph.rule_stats()[&rule], RuleStats::default());
}

#[test]
fn record_reward_rejects_nodes_that_are_not_rules() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    assert_eq!(
        graph.record_reward(a, 0.5, SampleMean),
        Err(GraphError::NotRule(a))
    );
}

#[test]
fn rule_stats_lists_only_rules() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    derived(&mut graph, "d", &[a]);
    let r1 = graph.insert_rule("r1", 1).unwrap();
    let r2 = graph.insert_rule("r2", 2).unwrap();

    let stats = graph.rule_stats();
    assert_eq!(
        stats.keys().copied().collect::<Vec<_>>(),
        sorted(vec![r1, r2])
    );
}

#[test]
fn a_retired_rule_keeps_its_id_and_its_statistics() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let rule = graph.insert_rule("r", 3).unwrap();
    graph.record_reward(rule, 1.0, SampleMean).unwrap();
    let stats = graph.rule_stats()[&rule];

    graph.retire_rule(rule).unwrap();
    graph.retire_rule(rule).unwrap();

    let node = graph.get(rule).unwrap();
    assert!(matches!(node.kind, NodeKind::Rule { retired: true, .. }));
    assert_eq!(node.id(), rule);
    assert_eq!(graph.rule_stats()[&rule], stats);
    // The text of a retired rule cannot come back as a new rule.
    assert_eq!(
        graph.insert_rule("r", 3),
        Err(GraphError::DuplicateNode(rule))
    );
    assert_eq!(graph.retire_rule(a), Err(GraphError::NotRule(a)));

    let restored = EvidenceGraph::restore(&graph.snapshot()).unwrap();
    assert_eq!(restored.get(rule), graph.get(rule));
}

#[test]
fn the_same_derived_text_at_a_later_time_is_a_new_node() {
    let mut graph = EvidenceGraph::new();
    let a = fact(&mut graph, "a");
    let first = graph.insert_derived("plan", 1, &[a]).unwrap();
    let again = graph.insert_derived("plan", 2, &[a]).unwrap();

    assert_ne!(first, again);
    assert_eq!(
        graph.insert_derived("plan", 2, &[a]),
        Err(GraphError::DuplicateNode(again))
    );
}
