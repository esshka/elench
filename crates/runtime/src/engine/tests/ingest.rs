use super::*;
use crate::oracle::EdgeClassification;

#[tokio::test]
async fn the_first_fact_gives_generation_one() {
    let (_dir, mut engine) = engine(MockSystem1::default(), MockSystem2::default());

    let report = engine.ingest_fact(PARIS, "user", 1, 1.0, 1).await.unwrap();

    assert_eq!(report.generation, 1);
    assert!(report.edges.is_empty());
    assert!(report.dirtied.is_empty());
    assert_eq!(engine.graph().get(report.id).unwrap().text, PARIS);
    assert_eq!(head(&engine), Some(1));
    assert_eq!(engine.system1.calls("classify_edge"), 0);
    assert_graph_is_the_head(&engine);
}

#[tokio::test]
async fn a_contradiction_adds_an_edge_and_marks_nothing() {
    let system1 = MockSystem1::default().edge(BERLIN, PARIS, EdgeClass::Contradicts);
    let (_dir, mut engine) = engine(system1, MockSystem2::default());
    let paris = engine
        .ingest_fact(PARIS, "user", 1, 1.0, 1)
        .await
        .unwrap()
        .id;
    let (plan, _) = engine
        .add_derived("Book a train to Paris.", &[paris], 2, 2)
        .unwrap();

    let report = engine.ingest_fact(BERLIN, "user", 3, 1.0, 3).await.unwrap();

    assert_eq!(
        report.edges,
        vec![(report.id, paris, EdgeKind::Contradicts)]
    );
    assert!(report.dirtied.is_empty());
    assert!(engine.graph().dirty().is_empty());
    assert!(
        engine
            .graph()
            .has_edge(report.id, paris, EdgeKind::Contradicts)
    );
    assert!(engine.graph().get(plan).is_some());
    assert_graph_is_the_head(&engine);
}

#[tokio::test]
async fn a_supersession_marks_all_dependents_dirty() {
    let system1 = MockSystem1::default().edge(BERLIN, PARIS, EdgeClass::Supersedes);
    let (_dir, mut engine) = engine(system1, MockSystem2::default());
    let paris = engine
        .ingest_fact(PARIS, "user", 1, 1.0, 1)
        .await
        .unwrap()
        .id;
    let (plan, _) = engine
        .add_derived("Book a train to Paris.", &[paris], 2, 2)
        .unwrap();
    let (seats, _) = engine
        .add_derived("Reserve seats on the train.", &[plan], 3, 3)
        .unwrap();

    let report = engine.ingest_fact(BERLIN, "user", 4, 1.0, 4).await.unwrap();

    assert_eq!(report.edges, vec![(report.id, paris, EdgeKind::Supersedes)]);
    assert_eq!(report.dirtied, sorted(vec![plan, seats]));
    assert_eq!(engine.graph().dirty(), sorted(vec![plan, seats]));
    assert_eq!(engine.graph().is_superseded(paris), Ok(true));
    assert_eq!(report.generation, 4);
    assert_graph_is_the_head(&engine);
}

#[tokio::test]
async fn a_class_below_the_threshold_adds_no_edge() {
    let unsure = EdgeClassification {
        supports: 0.2,
        contradicts: 0.2,
        supersedes: 0.4,
        unrelated: 0.2,
    };
    let system1 = MockSystem1::default().edge_with(BERLIN, PARIS, unsure);
    let (_dir, mut engine) = engine(system1, MockSystem2::default());
    engine.ingest_fact(PARIS, "user", 1, 1.0, 1).await.unwrap();

    let report = engine.ingest_fact(BERLIN, "user", 2, 1.0, 2).await.unwrap();

    assert_eq!(engine.system1.calls("classify_edge"), 1);
    assert!(report.edges.is_empty());
}

fn answer(supersedes: f64, contradicts: f64) -> EdgeClassification {
    EdgeClassification {
        supports: 0.0,
        contradicts,
        supersedes,
        unrelated: 1.0 - supersedes - contradicts,
    }
}

/// The edges of a new fact with event time `new_time` to the Paris fact of time 5.
async fn edges_to_paris(classification: EdgeClassification, new_time: i64) -> Vec<EdgeKind> {
    let system1 = MockSystem1::default().edge_with(BERLIN, PARIS, classification);
    let (_dir, mut engine) = engine(system1, MockSystem2::default());
    engine.ingest_fact(PARIS, "user", 5, 1.0, 1).await.unwrap();
    let berlin = engine
        .ingest_fact(BERLIN, "user", new_time, 1.0, 2)
        .await
        .unwrap();
    berlin.edges.iter().map(|&(_, _, kind)| kind).collect()
}

#[tokio::test]
async fn an_update_is_the_sum_of_supersedes_and_contradicts() {
    // The oracle gets no dates, so it divides an update between the two classes.
    let update = vec![EdgeKind::Supersedes];
    assert_eq!(edges_to_paris(answer(0.55, 0.40), 6).await, update);
    assert_eq!(edges_to_paris(answer(0.50, 0.40), 6).await, update);
    // The sum is below `conflict_threshold` (0.9).
    assert!(edges_to_paris(answer(0.74, 0.10), 6).await.is_empty());
    // `Supersedes` is below `supersedes_min` (0.5): the best class gives the edge, if
    // it has its own threshold.
    let contradicts = vec![EdgeKind::Contradicts];
    assert_eq!(edges_to_paris(answer(0.15, 0.80), 6).await, contradicts);
    assert!(edges_to_paris(answer(0.45, 0.50), 6).await.is_empty());
}

#[tokio::test]
async fn a_contradicts_edge_has_a_higher_threshold_than_a_supports_edge() {
    let of = |supports: f64, contradicts: f64| EdgeClassification {
        supports,
        contradicts,
        supersedes: 0.0,
        unrelated: 1.0 - supports - contradicts,
    };
    // `contradicts_threshold` is 0.8.
    assert!(edges_to_paris(of(0.0, 0.79), 6).await.is_empty());
    let contradicts = vec![EdgeKind::Contradicts];
    assert_eq!(edges_to_paris(of(0.0, 0.80), 6).await, contradicts);
    // `edge_threshold` is 0.5, for `Supports` only.
    assert!(edges_to_paris(of(0.49, 0.0), 6).await.is_empty());
    assert_eq!(
        edges_to_paris(of(0.51, 0.0), 6).await,
        vec![EdgeKind::Supports]
    );
}

#[tokio::test]
async fn two_facts_of_the_same_time_get_no_supersedes_edge() {
    // No fact is the newer one. The answer does not become a `Contradicts` edge.
    assert!(edges_to_paris(answer(1.0, 0.0), 5).await.is_empty());
    assert!(edges_to_paris(answer(0.6, 0.4), 5).await.is_empty());
    // A contradiction of two facts of the same time is an edge as before.
    let contradicts = vec![EdgeKind::Contradicts];
    assert_eq!(edges_to_paris(answer(0.1, 0.8), 5).await, contradicts);
}

#[tokio::test]
async fn a_late_fact_is_superseded_by_the_newer_fact() {
    // The Paris fact comes after the Berlin fact, but its timestamp is earlier.
    let system1 = MockSystem1::default().edge(PARIS, BERLIN, EdgeClass::Supersedes);
    let (_dir, mut engine) = engine(system1, MockSystem2::default());
    let berlin = engine
        .ingest_fact(BERLIN, "user", 10, 1.0, 10)
        .await
        .unwrap()
        .id;

    let report = engine.ingest_fact(PARIS, "user", 5, 1.0, 5).await.unwrap();

    assert_eq!(
        report.edges,
        vec![(berlin, report.id, EdgeKind::Supersedes)]
    );
    assert_eq!(engine.graph().is_superseded(report.id), Ok(true));
    assert_eq!(engine.graph().is_superseded(berlin), Ok(false));
}

#[tokio::test]
async fn an_oracle_error_changes_nothing() {
    let (_dir, mut engine) = engine(MockSystem1::default(), MockSystem2::default());
    engine.ingest_fact(PARIS, "user", 1, 1.0, 1).await.unwrap();
    let before = engine.graph().snapshot();
    engine.system1.fail_after(0);

    let result = engine.ingest_fact(BERLIN, "user", 2, 1.0, 2).await;

    assert!(matches!(result, Err(EngineError::Oracle(_))));
    assert_eq!(engine.graph().snapshot(), before);
    assert_eq!(head(&engine), Some(1));
}

#[tokio::test]
async fn the_same_fact_twice_is_an_error_before_an_oracle_call() {
    let (_dir, mut engine) = engine(MockSystem1::default(), MockSystem2::default());
    engine.ingest_fact(PARIS, "user", 1, 1.0, 1).await.unwrap();

    let result = engine.ingest_fact(PARIS, "user", 1, 0.3, 1).await;

    assert!(matches!(
        result,
        Err(EngineError::Graph(GraphError::DuplicateNode(_)))
    ));
    assert_eq!(engine.system1.total_calls(), 0);
    assert_eq!(head(&engine), Some(1));
}

#[tokio::test]
async fn a_fact_is_compared_with_at_most_top_k_nodes() {
    let config = EngineConfig {
        ingest_top_k: 3,
        ..EngineConfig::default()
    };
    let (_dir, mut engine) = engine_with(MockSystem1::default(), MockSystem2::default(), config);
    for index in 0..6 {
        let text = format!("office note number {index}");
        engine
            .ingest_fact(&text, "user", index, 1.0, index)
            .await
            .unwrap();
    }
    let before = engine.system1.calls("classify_edge");

    engine
        .ingest_fact("one more office note", "user", 9, 1.0, 9)
        .await
        .unwrap();

    assert_eq!(engine.system1.calls("classify_edge") - before, 3);
}

#[tokio::test]
async fn a_new_engine_on_the_same_store_has_the_same_graph() {
    let system1 = MockSystem1::default().edge(BERLIN, PARIS, EdgeClass::Supersedes);
    let (_dir, mut engine) = engine(system1, MockSystem2::default());
    engine.ingest_fact(PARIS, "user", 1, 1.0, 1).await.unwrap();
    engine.ingest_fact(BERLIN, "user", 2, 1.0, 2).await.unwrap();
    engine.add_rule("Cite the source.", 4, 3).unwrap();

    let opened = Engine::open(
        Arc::clone(&engine.store),
        MockSystem1::default(),
        MockSystem2::default(),
        Bm25Retriever::default(),
        EngineConfig::default(),
    )
    .unwrap();

    assert_eq!(opened.graph().snapshot(), engine.graph().snapshot());
    assert_eq!(opened.graph().len(), 3);
}

#[tokio::test]
async fn a_fact_and_a_derived_memory_with_a_later_time_get_no_supersedes_edge() {
    const PLAN: &str = "The office team plans a move.";
    let system1 = MockSystem1::default().edge(BERLIN, PLAN, EdgeClass::Supersedes);
    let (_dir, mut engine) = engine(system1, MockSystem2::default());
    let paris = engine
        .ingest_fact(PARIS, "user", 1, 1.0, 1)
        .await
        .unwrap()
        .id;
    // The build time of the plan is 50. The event time of the new fact is 10.
    let (plan, _) = engine.add_derived(PLAN, &[paris], 50, 50).unwrap();

    let report = engine
        .ingest_fact(BERLIN, "user", 10, 1.0, 10)
        .await
        .unwrap();

    // The time of the plan is a build time, so the two nodes have no order in time.
    assert!(report.edges.is_empty());
    assert_eq!(engine.graph().is_superseded(report.id), Ok(false));
    assert_eq!(engine.graph().is_superseded(plan), Ok(false));
}

#[tokio::test]
async fn the_generation_has_the_time_of_the_ingest_not_of_the_event() {
    let (_dir, mut engine) = engine(MockSystem1::default(), MockSystem2::default());

    let report = engine
        .ingest_fact(PARIS, "user", 5, 1.0, 900)
        .await
        .unwrap();

    let generation = engine.store().generation(report.generation).unwrap();
    assert_eq!(generation.timestamp, 900);
}

#[tokio::test]
async fn rollback_loads_the_graph_of_the_earlier_generation() {
    let (_dir, mut engine) = engine(MockSystem1::default(), MockSystem2::default());
    engine.ingest_fact(PARIS, "user", 1, 1.0, 1).await.unwrap();
    let first = engine.graph().snapshot();
    engine.ingest_fact(BERLIN, "user", 2, 1.0, 2).await.unwrap();

    engine.rollback(1).unwrap();

    assert_eq!(engine.graph().snapshot(), first);
    assert_eq!(head(&engine), Some(1));
    assert_graph_is_the_head(&engine);

    // The next generation gets a new number, and its parent is the head.
    let (_, generation) = engine.add_rule("Cite the source.", 4, 3).unwrap();
    assert_eq!(generation, 3);
    assert_eq!(engine.store().generation(3).unwrap().parent, Some(1));
    assert_eq!(engine.graph().len(), 2);
}

#[tokio::test]
async fn rollback_to_an_unknown_generation_changes_nothing() {
    let (_dir, mut engine) = engine(MockSystem1::default(), MockSystem2::default());
    engine.ingest_fact(PARIS, "user", 1, 1.0, 1).await.unwrap();
    let before = engine.graph().snapshot();

    assert!(matches!(engine.rollback(9), Err(EngineError::Store(_))));
    assert_eq!(engine.graph().snapshot(), before);
    assert_eq!(head(&engine), Some(1));
}

const ROME: &str = "The cafeteria in Rome sells pizza.";

fn new_fact(text: &str, timestamp: i64) -> NewFact {
    NewFact {
        text: text.into(),
        source: "user".into(),
        timestamp,
        trust: 1.0,
        relate: true,
    }
}

fn berlin_supersedes_paris() -> MockSystem1 {
    MockSystem1::default().edge(BERLIN, PARIS, EdgeClass::Supersedes)
}

#[tokio::test]
async fn a_batch_gives_the_same_graph_as_one_ingest_for_each_fact() {
    let (_dir, mut one_by_one) = engine(berlin_supersedes_paris(), MockSystem2::default());
    let (_dir, mut batched) = engine(berlin_supersedes_paris(), MockSystem2::default());
    for engine in [&mut one_by_one, &mut batched] {
        let paris = engine.ingest_fact(PARIS, "user", 1, 1.0, 1).await.unwrap();
        engine
            .add_derived("Book a train to Paris.", &[paris.id], 2, 2)
            .unwrap();
    }

    let berlin = one_by_one
        .ingest_fact(BERLIN, "user", 3, 1.0, 3)
        .await
        .unwrap();
    let rome = one_by_one
        .ingest_fact(ROME, "user", 4, 1.0, 4)
        .await
        .unwrap();
    let batch = batched
        .ingest_batch(&[new_fact(BERLIN, 3), new_fact(ROME, 4)], 3)
        .await
        .unwrap();

    assert_eq!(batched.graph().snapshot(), one_by_one.graph().snapshot());
    assert_eq!(batch.facts.len(), 2);
    for (in_batch, alone) in batch.facts.iter().zip([&berlin, &rome]) {
        assert_eq!(in_batch.id, alone.id);
        assert_eq!(in_batch.edges, alone.edges);
        assert_eq!(in_batch.dirtied, alone.dirtied);
    }
    assert_eq!(batch.facts[0].dirtied.len(), 1);
    // One generation for the batch, two for the two single calls.
    assert_eq!(batch.generation, Some(3));
    assert_eq!(head(&one_by_one), Some(4));
    assert_graph_is_the_head(&batched);
}

#[tokio::test]
async fn a_fact_of_a_batch_is_a_candidate_for_a_later_fact_of_the_batch() {
    let (_dir, mut engine) = engine(berlin_supersedes_paris(), MockSystem2::default());

    let batch = engine
        .ingest_batch(&[new_fact(PARIS, 1), new_fact(BERLIN, 2)], 5)
        .await
        .unwrap();

    let (paris, berlin) = (batch.facts[0].id, batch.facts[1].id);
    assert!(batch.facts[0].edges.is_empty());
    assert_eq!(
        batch.facts[1].edges,
        vec![(berlin, paris, EdgeKind::Supersedes)]
    );
    assert_eq!(batch.generation, Some(1));
    // The new fact is not a candidate for itself: one call for the pair only.
    assert_eq!(engine.system1.calls("classify_edge"), 1);
}

#[tokio::test]
async fn a_batch_with_an_error_adds_no_fact() {
    let (_dir, mut engine) = engine(MockSystem1::default(), MockSystem2::default());

    let twice = [new_fact(PARIS, 1), new_fact(ROME, 2), new_fact(PARIS, 1)];
    let result = engine.ingest_batch(&twice, 1).await;

    assert!(matches!(result, Err(EngineError::Graph(_))));
    assert!(engine.graph().is_empty());
    assert_eq!(head(&engine), None);

    // A batch with no fact writes nothing.
    let empty = engine.ingest_batch(&[], 1).await.unwrap();
    assert_eq!(empty.generation, None);
    assert_eq!(head(&engine), None);
}

#[tokio::test]
async fn a_fact_does_not_supersede_a_derived_memory() {
    let plan = "Book a train to Paris.";
    let system1 = MockSystem1::default()
        .edge(BERLIN, PARIS, EdgeClass::Supersedes)
        .edge(BERLIN, plan, EdgeClass::Supersedes);
    let (_dir, mut engine) = engine(system1, MockSystem2::default());
    let paris = engine.ingest_fact(PARIS, "user", 1, 1.0, 1).await.unwrap();
    let (plan, _) = engine.add_derived(plan, &[paris.id], 2, 2).unwrap();

    let berlin = engine.ingest_fact(BERLIN, "user", 3, 1.0, 3).await.unwrap();

    // The plan goes out of date through its dependency, so a rebuild can replace it.
    assert_eq!(
        berlin.edges,
        vec![(berlin.id, paris.id, EdgeKind::Supersedes)]
    );
    assert_eq!(berlin.dirtied, vec![plan]);
    assert_eq!(engine.graph().is_superseded(plan), Ok(false));
}

#[tokio::test]
async fn a_fact_with_no_edge_step_makes_no_oracle_call() {
    let system1 = MockSystem1::default()
        .edge(BERLIN, PARIS, EdgeClass::Supersedes)
        .edge(ROME, BERLIN, EdgeClass::Supports);
    let (_dir, mut engine) = engine(system1, MockSystem2::default());
    engine.ingest_fact(PARIS, "user", 1, 1.0, 1).await.unwrap();

    let stored_only = NewFact {
        relate: false,
        ..new_fact(BERLIN, 2)
    };
    let batch = engine
        .ingest_batch(&[stored_only, new_fact(ROME, 3)], 2)
        .await
        .unwrap();

    let (berlin, rome) = (&batch.facts[0], &batch.facts[1]);
    assert!(berlin.edges.is_empty());
    assert_eq!(engine.graph().is_superseded(batch.facts[0].id), Ok(false));
    // A later fact with the edge step can get an edge to it.
    assert_eq!(rome.edges, vec![(rome.id, berlin.id, EdgeKind::Supports)]);
    // The oracle was asked for the Rome fact only (two candidates).
    assert_eq!(engine.system1.calls("classify_edge"), 2);
}

/// The Paris fact of time `paris.0` and trust `paris.1`, then the Berlin fact as an
/// update of it. True if the Berlin fact is the current one.
async fn berlin_wins(paris: (i64, f64), berlin: (i64, f64)) -> bool {
    let (_dir, mut engine) = engine(berlin_supersedes_paris(), MockSystem2::default());
    let old = engine.ingest_fact(PARIS, "user", paris.0, paris.1, 1).await;
    let new = engine
        .ingest_fact(BERLIN, "tool", berlin.0, berlin.1, 2)
        .await;
    let (old, new) = (old.unwrap().id, new.unwrap().id);
    let superseded = [old, new].map(|id| engine.graph().is_superseded(id).unwrap());
    assert_ne!(superseded[0], superseded[1]);
    superseded[0]
}

#[tokio::test]
async fn a_fact_does_not_supersede_a_fact_with_more_trust() {
    assert!(!berlin_wins((1, 1.0), (2, 0.9)).await);
    assert!(berlin_wins((1, 0.9), (2, 1.0)).await);
    // The trust decides before the time.
    assert!(berlin_wins((2, 0.9), (1, 1.0)).await);
    // With equal trust, the time decides.
    assert!(berlin_wins((1, 0.5), (2, 0.5)).await);
    assert!(!berlin_wins((2, 0.5), (1, 0.5)).await);
}

#[tokio::test]
async fn a_fact_with_less_trust_makes_no_conclusion_dirty() {
    let (_dir, mut engine) = engine(berlin_supersedes_paris(), MockSystem2::default());
    let paris = engine.ingest_fact(PARIS, "user", 1, 1.0, 1).await.unwrap();
    let (plan, _) = engine
        .add_derived("Book a train to Paris.", &[paris.id], 2, 2)
        .unwrap();

    let berlin = engine.ingest_fact(BERLIN, "web", 3, 0.2, 3).await.unwrap();

    assert_eq!(
        berlin.edges,
        vec![(paris.id, berlin.id, EdgeKind::Supersedes)]
    );
    assert!(berlin.dirtied.is_empty());
    assert!(engine.graph().dirty().is_empty());
    let lock = engine
        .build_context_lock("state", "office train", None, 4)
        .await
        .unwrap();
    assert_eq!(lock.active_nodes, [paris.id, plan].into());

    // A source with the same trust as the first one can still change the fact.
    let moved = engine.ingest_fact(BERLIN, "user", 4, 1.0, 5).await.unwrap();
    assert_eq!(moved.dirtied, vec![plan]);
    assert_graph_is_the_head(&engine);
}
