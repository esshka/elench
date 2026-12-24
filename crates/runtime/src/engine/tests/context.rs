use std::collections::BTreeSet;

use super::*;

const CITE: &str = "Cite the source of each claim.";
const METRIC: &str = "Use metric units.";
const ROME: &str = "The office is in Rome.";
const QUESTION: &str = "Where is the office?";

fn set(ids: &[NodeId]) -> BTreeSet<NodeId> {
    ids.iter().copied().collect()
}

#[tokio::test]
async fn an_empty_graph_gives_an_empty_lock() {
    let (_dir, engine) = engine(MockSystem1::default(), MockSystem2::default());

    let lock = engine
        .build_context_lock(QUESTION, QUESTION, None, 10)
        .await
        .unwrap();

    assert_eq!(lock.generation, 0);
    assert!(lock.active_nodes.is_empty());
}

#[tokio::test]
async fn a_rule_below_the_routing_threshold_is_not_selected() {
    let system1 = MockSystem1::default().route(CITE, 0.9).route(METRIC, 0.1);
    let (_dir, mut engine) = engine(system1, MockSystem2::default());
    let (cite, _) = engine.add_rule(CITE, 5, 1).unwrap();
    engine.add_rule(METRIC, 5, 2).unwrap();

    let lock = engine
        .build_context_lock(QUESTION, QUESTION, None, 10)
        .await
        .unwrap();

    assert_eq!(lock.active_nodes, set(&[cite]));
    assert_eq!(lock.generation, 2);
    assert_eq!(engine.system1.calls("route_rule"), 2);
}

#[tokio::test]
async fn the_rule_with_the_higher_routing_probability_wins_the_budget() {
    let system1 = MockSystem1::default().route(CITE, 0.6).route(METRIC, 0.9);
    let (_dir, mut engine) = engine(system1, MockSystem2::default());
    engine.add_rule(CITE, 5, 1).unwrap();
    let (metric, _) = engine.add_rule(METRIC, 5, 2).unwrap();

    let lock = engine
        .build_context_lock(QUESTION, QUESTION, Some(6), 10)
        .await
        .unwrap();

    assert_eq!(lock.active_nodes, set(&[metric]));
}

#[tokio::test]
async fn a_retrieved_derived_memory_brings_its_dependencies() {
    let (_dir, mut engine) = engine(MockSystem1::default(), MockSystem2::default());
    let fact = engine
        .ingest_fact("Alpha beta gamma.", "user", 1, 1.0, 1)
        .await
        .unwrap()
        .id;
    let (middle, _) = engine.add_derived("Delta epsilon.", &[fact], 2, 2).unwrap();
    let (report, _) = engine
        .add_derived("The quarterly report is late.", &[middle], 3, 3)
        .unwrap();

    let lock = engine
        .build_context_lock("quarterly report", "quarterly report", None, 10)
        .await
        .unwrap();

    // Only `report` has words of the query. The other two come as its dependencies.
    assert_eq!(lock.active_nodes, set(&[fact, middle, report]));
}

#[tokio::test]
async fn a_node_with_no_query_word_is_not_selected() {
    let (_dir, mut engine) = engine(MockSystem1::default(), MockSystem2::default());
    engine
        .ingest_fact("A cat sleeps.", "user", 1, 1.0, 1)
        .await
        .unwrap();

    let lock = engine
        .build_context_lock(QUESTION, QUESTION, None, 10)
        .await
        .unwrap();
    assert!(lock.active_nodes.is_empty());
}

#[tokio::test]
async fn the_fact_with_more_trust_wins_a_contradiction() {
    let system1 = MockSystem1::default().edge(ROME, PARIS, EdgeClass::Contradicts);
    let (_dir, mut engine) = engine(system1, MockSystem2::default());
    let paris = engine
        .ingest_fact(PARIS, "user", 1, 0.9, 1)
        .await
        .unwrap()
        .id;
    let rome = engine.ingest_fact(ROME, "web", 2, 0.4, 2).await.unwrap().id;

    let lock = engine
        .build_context_lock(QUESTION, QUESTION, None, 10)
        .await
        .unwrap();

    assert_eq!(lock.active_nodes, set(&[paris]));
    assert_eq!(lock.dropped_conflicts, BTreeSet::from([(paris, rome)]));
}

#[tokio::test]
async fn a_conclusion_has_the_trust_of_its_weakest_fact() {
    // Shorter than `ROME`, so the retriever gives it the higher score.
    const MEET: &str = "The office is Paris.";
    let system1 = MockSystem1::default().edge(ROME, MEET, EdgeClass::Contradicts);
    let (_dir, mut engine) = engine(system1, MockSystem2::default());
    let paris = engine
        .ingest_fact(PARIS, "web", 1, 0.1, 1)
        .await
        .unwrap()
        .id;
    let (meet, _) = engine.add_derived(MEET, &[paris], 2, 2).unwrap();
    let rome = engine
        // Not newer than the conclusion, so the weights decide.
        .ingest_fact(ROME, "user", 1, 0.9, 3)
        .await
        .unwrap()
        .id;

    let lock = engine
        .build_context_lock(QUESTION, QUESTION, None, 10)
        .await
        .unwrap();

    // With a trust of 1 for the conclusion, the conclusion wins against `rome`.
    assert_eq!(lock.active_nodes, set(&[paris, rome]));
    assert_eq!(lock.dropped_conflicts, BTreeSet::from([(rome, meet)]));
}

#[tokio::test]
async fn the_newer_fact_wins_a_contradiction_when_age_counts() {
    let system1 = MockSystem1::default().edge(ROME, PARIS, EdgeClass::Contradicts);
    let config = EngineConfig {
        recency_half_life: Some(100),
        ..EngineConfig::default()
    };
    let (_dir, mut engine) = engine_with(system1, MockSystem2::default(), config);
    engine.ingest_fact(PARIS, "user", 0, 1.0, 0).await.unwrap();
    let rome = engine
        .ingest_fact(ROME, "user", 1000, 1.0, 1000)
        .await
        .unwrap()
        .id;

    let lock = engine
        .build_context_lock(QUESTION, QUESTION, None, 1000)
        .await
        .unwrap();

    assert_eq!(lock.active_nodes, set(&[rome]));
}

#[tokio::test]
async fn superseded_and_dirty_nodes_are_not_selected() {
    let system1 = MockSystem1::default().edge(BERLIN, PARIS, EdgeClass::Supersedes);
    let (_dir, mut engine) = engine(system1, MockSystem2::default());
    let paris = engine
        .ingest_fact(PARIS, "user", 1, 1.0, 1)
        .await
        .unwrap()
        .id;
    let (plan, _) = engine
        .add_derived("The office team travels by train.", &[paris], 2, 2)
        .unwrap();
    let berlin = engine
        .ingest_fact(BERLIN, "user", 3, 1.0, 3)
        .await
        .unwrap()
        .id;

    let lock = engine
        .build_context_lock(QUESTION, QUESTION, None, 10)
        .await
        .unwrap();

    assert_eq!(lock.active_nodes, set(&[berlin]));
    assert!(!lock.active_nodes.contains(&plan));
}

#[tokio::test]
async fn the_lock_is_the_same_for_the_same_state() {
    let system1 = MockSystem1::default().edge(ROME, PARIS, EdgeClass::Contradicts);
    let (_dir, mut engine) = engine(system1, MockSystem2::default());
    engine.ingest_fact(PARIS, "user", 1, 0.5, 1).await.unwrap();
    engine.ingest_fact(ROME, "user", 2, 0.5, 2).await.unwrap();
    engine.add_rule(CITE, 5, 3).unwrap();

    let first = engine
        .build_context_lock(QUESTION, QUESTION, None, 10)
        .await
        .unwrap();
    for _ in 0..3 {
        assert_eq!(
            engine
                .build_context_lock(QUESTION, QUESTION, None, 10)
                .await
                .unwrap(),
            first
        );
    }
    assert_eq!(first.active_nodes.len(), 2);
}

#[tokio::test]
async fn an_oracle_error_is_an_error() {
    let (_dir, mut engine) = engine(MockSystem1::default(), MockSystem2::default());
    engine.add_rule(CITE, 5, 1).unwrap();
    engine.system1.fail_after(0);

    let result = engine
        .build_context_lock(QUESTION, QUESTION, None, 10)
        .await;
    assert!(matches!(result, Err(EngineError::Oracle(_))));
}

#[tokio::test]
async fn the_state_routes_the_rules_and_the_query_retrieves_the_facts() {
    let (_dir, mut engine) = engine(MockSystem1::default(), MockSystem2::default());
    let paris = engine
        .ingest_fact(PARIS, "user", 1, 1.0, 1)
        .await
        .unwrap()
        .id;
    let (cite, _) = engine.add_rule(CITE, 5, 2).unwrap();

    // The state has no word of the fact. Only the query finds it.
    let lock = engine
        .build_context_lock("A user plans one trip.", QUESTION, None, 10)
        .await
        .unwrap();
    assert_eq!(lock.active_nodes, set(&[paris, cite]));

    let lock = engine
        .build_context_lock(QUESTION, "A user plans one trip.", None, 10)
        .await
        .unwrap();
    assert_eq!(lock.active_nodes, set(&[cite]));
}

#[tokio::test]
async fn a_retired_rule_is_not_routed_and_not_in_the_context() {
    let (_dir, mut engine) = engine(MockSystem1::default(), MockSystem2::default());
    let (cite, _) = engine.add_rule(CITE, 5, 1).unwrap();
    let (metric, _) = engine.add_rule(METRIC, 5, 2).unwrap();
    engine.graph.retire_rule(metric).unwrap();

    let lock = engine
        .build_context_lock(QUESTION, QUESTION, None, 10)
        .await
        .unwrap();

    assert_eq!(lock.active_nodes, set(&[cite]));
    assert_eq!(engine.system1.calls("route_rule"), 1);
}

const OLD_CITY: &str = "The office city is Paris.";
const NEW_CITY: &str = "After the move last year, the city of the new office is Berlin, far away.";

/// The old fact and the new fact contradict. The old fact is shorter, so the retriever
/// gives it the higher score for the query `office city`.
async fn conflict_engine(margin: f64) -> (tempfile::TempDir, TestEngine, NodeId, NodeId) {
    let system1 = MockSystem1::default().edge(NEW_CITY, OLD_CITY, EdgeClass::Contradicts);
    let config = EngineConfig {
        conflict_recency_margin: margin,
        ..EngineConfig::default()
    };
    let (dir, mut engine) = engine_with(system1, MockSystem2::default(), config);
    let old = engine
        .ingest_fact(OLD_CITY, "user", 1, 1.0, 1)
        .await
        .unwrap();
    let new = engine
        .ingest_fact(NEW_CITY, "user", 2, 1.0, 2)
        .await
        .unwrap();
    assert_eq!(new.edges, vec![(new.id, old.id, EdgeKind::Contradicts)]);
    (dir, engine, old.id, new.id)
}

#[tokio::test]
async fn in_a_conflict_with_close_weights_the_newer_fact_is_kept() {
    // A margin of 1 makes each pair of weights close.
    let (_dir, engine, old, new) = conflict_engine(1.0).await;

    let lock = engine
        .build_context_lock("state", "office city", None, 3)
        .await
        .unwrap();

    assert_eq!(lock.active_nodes, set(&[new]));
    assert_eq!(lock.dropped_conflicts, [(new, old)].into_iter().collect());
}

#[tokio::test]
async fn in_a_conflict_with_weights_that_are_not_close_the_more_relevant_fact_is_kept() {
    let (_dir, engine, old, new) = conflict_engine(0.0).await;

    let lock = engine
        .build_context_lock("state", "office city", None, 3)
        .await
        .unwrap();

    assert_eq!(lock.active_nodes, set(&[old]));
    assert_eq!(lock.dropped_conflicts, [(old, new)].into_iter().collect());
}

#[tokio::test]
async fn two_facts_of_the_same_time_keep_their_weights_in_a_conflict() {
    let system1 = MockSystem1::default().edge(NEW_CITY, OLD_CITY, EdgeClass::Contradicts);
    let config = EngineConfig {
        conflict_recency_margin: 1.0,
        ..EngineConfig::default()
    };
    let (_dir, mut engine) = engine_with(system1, MockSystem2::default(), config);
    let old = engine
        .ingest_fact(OLD_CITY, "user", 7, 1.0, 1)
        .await
        .unwrap();
    engine
        .ingest_fact(NEW_CITY, "user", 7, 1.0, 2)
        .await
        .unwrap();

    let lock = engine
        .build_context_lock("state", "office city", None, 3)
        .await
        .unwrap();

    // No fact is the newer one, so the more relevant fact is kept.
    assert_eq!(lock.active_nodes, set(&[old.id]));
}

const PLAN: &str = "The office rent plan is 1200 euros.";
const RENT: &str = "The office rent is 100 euros.";
const NEW_RENT: &str = "The office rent is now 200 euros each month, from May.";

async fn context(engine: &TestEngine, query: &str) -> (BTreeSet<NodeId>, Vec<NodeId>) {
    let lock = engine.build_context_lock("state", query, None, 10).await;
    let stale = engine.stale_matches(query).await.unwrap();
    (lock.unwrap().active_nodes, stale)
}

#[tokio::test]
async fn a_dirty_conclusion_takes_no_place_of_a_current_node() {
    let system1 = MockSystem1::default().edge(NEW_RENT, RENT, EdgeClass::Supersedes);
    let config = EngineConfig {
        context_top_k: 1,
        ..EngineConfig::default()
    };
    let (_dir, mut engine) = engine_with(system1, MockSystem2::default(), config);
    let rent = engine.ingest_fact(RENT, "user", 1, 1.0, 1).await.unwrap();
    let mut plans = BTreeSet::new();
    for time in 2..5 {
        plans.insert(engine.add_derived(PLAN, &[rent.id], time, time).unwrap().0);
    }
    let new = engine.ingest_fact(NEW_RENT, "user", 6, 1.0, 6).await;

    let (active, stale) = context(&engine, "office rent plan").await;

    assert_eq!(active, set(&[new.unwrap().id]));
    assert_eq!(set(&stale), plans);

    let selection = engine
        .trace_context(crate::selection::Request {
            compact_state: "state".into(),
            query: "office rent plan".into(),
            now: 10,
            max_tokens: None,
            bound: crate::selection::RuleBound::Lower,
            without: vec![],
        })
        .await
        .unwrap();
    assert!(selection.reselect(crate::selection::Scope::Full).is_ok());
}

#[tokio::test]
async fn a_newer_fact_takes_the_conclusion_that_it_contradicts_out_of_the_context() {
    let system1 = MockSystem1::default().edge(NEW_RENT, PLAN, EdgeClass::Contradicts);
    let (_dir, mut engine) = engine(system1, MockSystem2::default());
    let year = engine
        .ingest_fact("A year has 12 months.", "user", 1, 1.0, 1)
        .await
        .unwrap()
        .id;
    let (plan, _) = engine.add_derived(PLAN, &[year], 2, 2).unwrap();
    let (child, _) = engine
        .add_derived("The plan for the rent is safe.", &[plan], 3, 3)
        .unwrap();
    assert_eq!(context(&engine, "office rent plan").await.1, []);
    let new = engine.ingest_fact(NEW_RENT, "user", 4, 1.0, 4).await;

    let (active, stale) = context(&engine, "office rent plan").await;

    assert_eq!(active, set(&[new.unwrap().id]));
    assert_eq!(set(&stale), set(&[plan, child]));
}

#[tokio::test]
async fn a_fact_that_a_rebuild_used_does_not_make_the_conclusion_stale() {
    let system1 = MockSystem1::default()
        .edge(NEW_RENT, RENT, EdgeClass::Supersedes)
        .edge(NEW_RENT, PLAN, EdgeClass::Contradicts);
    let system2 = MockSystem2::default().rewrite(PLAN, PLAN);
    let (_dir, mut engine) = engine(system1, system2);
    let rent = engine.ingest_fact(RENT, "user", 1, 1.0, 1).await.unwrap();
    let (plan, _) = engine.add_derived(PLAN, &[rent.id], 2, 2).unwrap();
    engine
        .ingest_fact(NEW_RENT, "user", 3, 1.0, 3)
        .await
        .unwrap();
    assert_eq!(context(&engine, "office rent plan").await.1, [plan]);

    engine.recompute(4).await.unwrap();

    assert_eq!(context(&engine, "office rent plan").await.1, []);
}

#[tokio::test]
async fn in_a_conflict_with_close_weights_a_newer_fact_with_less_trust_is_not_preferred() {
    let system1 = MockSystem1::default().edge(NEW_CITY, OLD_CITY, EdgeClass::Contradicts);
    let config = EngineConfig {
        conflict_recency_margin: 1.0,
        ..EngineConfig::default()
    };
    let (_dir, mut engine) = engine_with(system1, MockSystem2::default(), config);
    let old = engine.ingest_fact(OLD_CITY, "user", 1, 1.0, 1).await;
    engine
        .ingest_fact(NEW_CITY, "web", 2, 0.9, 2)
        .await
        .unwrap();

    let (active, _) = context(&engine, "office city").await;

    assert_eq!(active, set(&[old.unwrap().id]));
}

#[tokio::test]
async fn a_newer_fact_with_less_trust_does_not_make_a_conclusion_stale() {
    let system1 = MockSystem1::default().edge(NEW_RENT, PLAN, EdgeClass::Contradicts);
    let (_dir, mut engine) = engine(system1, MockSystem2::default());
    let year = engine
        .ingest_fact("A year has 12 months.", "user", 1, 0.9, 1)
        .await
        .unwrap()
        .id;
    let (plan, _) = engine.add_derived(PLAN, &[year], 2, 2).unwrap();
    engine
        .ingest_fact(NEW_RENT, "web", 4, 0.2, 4)
        .await
        .unwrap();

    let (active, stale) = context(&engine, "office rent plan").await;

    assert_eq!(active, set(&[year, plan]));
    assert_eq!(stale, []);
}
