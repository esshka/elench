use super::*;

const PLAN: &str = "Book a train to Paris for the team.";
const PLAN_REWORDED: &str = "Book a train for the team to Paris.";
const SEATS: &str = "Reserve seats on the Paris train.";

struct Chain {
    _dir: TempDir,
    engine: TestEngine,
    berlin: NodeId,
    plan: NodeId,
    seats: NodeId,
}

/// Paris is superseded by Berlin. `plan` depends on Paris and `seats` depends on `plan`,
/// so the two derived memories are dirty.
async fn stale_chain(system1: MockSystem1, system2: MockSystem2) -> Chain {
    let system1 = system1.edge(BERLIN, PARIS, EdgeClass::Supersedes);
    let (dir, mut engine) = engine(system1, system2);
    let paris = engine
        .ingest_fact(PARIS, "user", 1, 1.0, 1)
        .await
        .unwrap()
        .id;
    let (plan, _) = engine.add_derived(PLAN, &[paris], 2, 2).unwrap();
    let (seats, _) = engine.add_derived(SEATS, &[plan], 3, 3).unwrap();
    let berlin = engine
        .ingest_fact(BERLIN, "user", 4, 1.0, 4)
        .await
        .unwrap()
        .id;
    assert_eq!(engine.graph().dirty(), sorted(vec![plan, seats]));
    Chain {
        _dir: dir,
        engine,
        berlin,
        plan,
        seats,
    }
}

#[tokio::test]
async fn a_clean_graph_makes_no_call_and_no_generation() {
    let (_dir, mut engine) = engine(MockSystem1::default(), MockSystem2::default());
    engine.ingest_fact(PARIS, "user", 1, 1.0, 1).await.unwrap();

    let report = engine.recompute(5).await.unwrap();

    assert_eq!(report, RecomputeReport::default());
    assert_eq!(head(&engine), Some(1));
    assert_eq!(engine.system2.total_calls(), 0);
}

#[tokio::test]
async fn early_cutoff_keeps_the_id_and_stops_the_cascade() {
    let system1 = MockSystem1::default().equivalent(PLAN, PLAN_REWORDED, 0.9);
    let system2 = MockSystem2::default().rewrite(PLAN, PLAN_REWORDED);
    let mut chain = stale_chain(system1, system2).await;
    let calls_before = chain.engine.system1.calls("semantic_equivalent");

    let report = chain.engine.recompute(5).await.unwrap();

    assert_eq!(report.kept, vec![chain.plan]);
    assert_eq!(report.unchanged, vec![chain.seats]);
    assert!(report.replaced.is_empty());
    assert_eq!(report.generation, Some(5));

    let graph = chain.engine.graph();
    assert!(graph.dirty().is_empty());
    assert_eq!(graph.get(chain.plan).unwrap().text, PLAN);
    assert_eq!(graph.manifest(chain.plan), Ok(vec![chain.berlin]));
    assert_eq!(graph.manifest(chain.seats), Ok(vec![chain.plan]));
    // One rebuild and one comparison: `seats` cost no oracle call.
    assert_eq!(chain.engine.system2.calls("recompute_derived"), 1);
    assert_eq!(
        chain.engine.system1.calls("semantic_equivalent") - calls_before,
        1
    );
    assert_graph_is_the_head(&chain.engine);
}

#[tokio::test]
async fn a_changed_meaning_makes_a_new_node_and_the_child_uses_it() {
    let system1 = MockSystem1::default().equivalent(PLAN, "Book a train to Berlin.", 0.2);
    let system2 = MockSystem2::default().rewrite(PLAN, "Book a train to Berlin.");
    let mut chain = stale_chain(system1, system2).await;

    let report = chain.engine.recompute(5).await.unwrap();

    assert!(report.kept.is_empty());
    assert!(report.unchanged.is_empty());
    let [(old_plan, new_plan), (old_seats, new_seats)] = report.replaced[..] else {
        panic!("two nodes must be replaced: {report:?}");
    };
    assert_eq!((old_plan, old_seats), (chain.plan, chain.seats));

    let graph = chain.engine.graph();
    assert_eq!(graph.get(new_plan).unwrap().text, "Book a train to Berlin.");
    assert!(graph.has_edge(new_plan, chain.plan, EdgeKind::Supersedes));
    assert_eq!(graph.manifest(new_plan), Ok(vec![chain.berlin]));
    // The child was rebuilt from the new plan, not from the old one.
    assert_eq!(graph.manifest(new_seats), Ok(vec![new_plan]));
    assert_eq!(graph.latest(chain.seats), Ok(vec![new_seats]));
    assert!(graph.recompute_order().is_empty());
    assert_eq!(chain.engine.system2.calls("recompute_derived"), 2);
    assert_graph_is_the_head(&chain.engine);
}

#[tokio::test]
async fn an_equal_new_text_is_a_cutoff_with_no_comparison() {
    let system2 = MockSystem2::default().rewrite(PLAN, PLAN);
    let mut chain = stale_chain(MockSystem1::default(), system2).await;

    let report = chain.engine.recompute(5).await.unwrap();

    assert_eq!(report.kept, vec![chain.plan]);
    assert_eq!(chain.engine.system1.calls("semantic_equivalent"), 0);
}

#[tokio::test]
async fn a_second_pass_does_nothing() {
    let mut chain = stale_chain(MockSystem1::default(), MockSystem2::default()).await;
    chain.engine.recompute(5).await.unwrap();
    let calls = chain.engine.system2.total_calls();
    let generation = head(&chain.engine);

    let report = chain.engine.recompute(6).await.unwrap();

    assert_eq!(report, RecomputeReport::default());
    assert_eq!(chain.engine.system2.total_calls(), calls);
    assert_eq!(head(&chain.engine), generation);
}

#[tokio::test]
async fn a_child_with_one_changed_parent_is_rebuilt() {
    const HOTEL: &str = "Reserve the cheap hotel.";
    const TRIP: &str = "The trip uses the train and the cheap hotel.";

    let system1 = MockSystem1::default()
        .edge(BERLIN, PARIS, EdgeClass::Supersedes)
        .edge(BUDGET_NEW, BUDGET, EdgeClass::Supersedes)
        .equivalent(PLAN, PLAN_REWORDED, 0.9)
        .equivalent(HOTEL, "Reserve the good hotel.", 0.1);
    let system2 = MockSystem2::default()
        .rewrite(PLAN, PLAN_REWORDED)
        .rewrite(HOTEL, "Reserve the good hotel.");
    let (_dir, mut engine) = engine(system1, system2);
    let paris = engine
        .ingest_fact(PARIS, "user", 1, 1.0, 1)
        .await
        .unwrap()
        .id;
    let budget = engine
        .ingest_fact(BUDGET, "user", 2, 1.0, 2)
        .await
        .unwrap()
        .id;
    let (plan, _) = engine.add_derived(PLAN, &[paris], 3, 3).unwrap();
    let (hotel, _) = engine.add_derived(HOTEL, &[budget], 4, 4).unwrap();
    let (trip, _) = engine.add_derived(TRIP, &[plan, hotel], 5, 5).unwrap();
    engine.ingest_fact(BERLIN, "user", 6, 1.0, 6).await.unwrap();
    engine
        .ingest_fact(BUDGET_NEW, "user", 7, 1.0, 7)
        .await
        .unwrap();

    let report = engine.recompute(8).await.unwrap();

    // `plan` kept its id, `hotel` did not. Thus `trip` has one changed parent.
    assert_eq!(report.kept, vec![plan]);
    assert_eq!(report.replaced.len(), 2);
    assert!(report.unchanged.is_empty());
    let new_hotel = engine.graph().latest(hotel).unwrap()[0];
    let new_trip = engine.graph().latest(trip).unwrap()[0];
    assert_eq!(
        engine.graph().manifest(new_trip),
        Ok(sorted(vec![plan, new_hotel]))
    );
    assert_eq!(engine.system2.calls("recompute_derived"), 3);
}

#[tokio::test]
async fn two_nodes_with_the_same_new_text_get_one_replacement() {
    const CAR: &str = "Rent a car in Paris.";
    let system1 = MockSystem1::default().edge(BERLIN, PARIS, EdgeClass::Supersedes);
    let system2 = MockSystem2::default()
        .rewrite(PLAN, "Go to Berlin.")
        .rewrite(CAR, "Go to Berlin.");
    let (_dir, mut engine) = engine(system1, system2);
    let paris = engine
        .ingest_fact(PARIS, "user", 1, 1.0, 1)
        .await
        .unwrap()
        .id;
    let (plan, _) = engine.add_derived(PLAN, &[paris], 2, 2).unwrap();
    let (car, _) = engine.add_derived(CAR, &[paris], 3, 3).unwrap();
    engine.ingest_fact(BERLIN, "user", 4, 1.0, 4).await.unwrap();

    let report = engine.recompute(5).await.unwrap();

    assert_eq!(report.replaced.len(), 2);
    assert_eq!(report.replaced[0].1, report.replaced[1].1);
    assert_eq!(engine.graph().latest(plan), engine.graph().latest(car));
    assert!(engine.graph().recompute_order().is_empty());
}

#[tokio::test]
async fn one_replacement_for_two_nodes_depends_on_the_facts_of_the_two() {
    const ROME: &str = "The shop is in Rome.";
    const MILAN: &str = "The shop moved to Milan.";
    const CAR: &str = "Rent a car in Rome.";
    let system1 = MockSystem1::default()
        .edge(BERLIN, PARIS, EdgeClass::Supersedes)
        .edge(MILAN, ROME, EdgeClass::Supersedes);
    let system2 = MockSystem2::default()
        .rewrite(PLAN, "Go north.")
        .rewrite(CAR, "Go north.");
    let (_dir, mut engine) = engine(system1, system2);
    let paris = engine
        .ingest_fact(PARIS, "user", 1, 1.0, 1)
        .await
        .unwrap()
        .id;
    let rome = engine
        .ingest_fact(ROME, "user", 2, 1.0, 2)
        .await
        .unwrap()
        .id;
    engine.add_derived(PLAN, &[paris], 3, 3).unwrap();
    engine.add_derived(CAR, &[rome], 4, 4).unwrap();
    let berlin = engine
        .ingest_fact(BERLIN, "user", 5, 1.0, 5)
        .await
        .unwrap()
        .id;
    let milan = engine
        .ingest_fact(MILAN, "user", 6, 1.0, 6)
        .await
        .unwrap()
        .id;

    let report = engine.recompute(7).await.unwrap();

    let new = report.replaced[0].1;
    assert_eq!(report.replaced[1].1, new);
    // A later change of `milan` must make the replacement dirty too.
    assert_eq!(
        engine.graph().manifest(new),
        Ok(sorted(vec![berlin, milan]))
    );
}

#[tokio::test]
async fn a_rebuild_that_gives_the_text_of_a_superseded_node_fails() {
    const ROME: &str = "The office moved to Rome.";
    const BACK: &str = "Book a train to Rome for the team.";
    let system1 = MockSystem1::default()
        .edge(BERLIN, PARIS, EdgeClass::Supersedes)
        .edge(ROME, BERLIN, EdgeClass::Supersedes);
    // The second rebuild gives the first text again, and the time is the same.
    let system2 = MockSystem2::default()
        .rewrite(PLAN, BACK)
        .rewrite(BACK, PLAN);
    let (_dir, mut engine) = engine(system1, system2);
    let paris = engine
        .ingest_fact(PARIS, "user", 1, 1.0, 1)
        .await
        .unwrap()
        .id;
    let (plan, _) = engine.add_derived(PLAN, &[paris], 9, 2).unwrap();
    engine.ingest_fact(BERLIN, "user", 3, 1.0, 3).await.unwrap();
    let back = engine.recompute(9).await.unwrap().replaced[0].1;
    engine.ingest_fact(ROME, "user", 4, 1.0, 4).await.unwrap();
    let before = engine.graph().snapshot();
    let generation = head(&engine);

    let report = engine.recompute(9).await.unwrap();

    let error = EngineError::SupersededReplacement {
        node: back,
        existing: plan,
    };
    assert_eq!(report.failed, [(back, error.to_string())]);
    assert_eq!(report.generation, None);
    assert_eq!(engine.graph().snapshot(), before);
    assert_eq!(head(&engine), generation);
}

#[tokio::test]
async fn a_citation_of_an_unknown_node_fails_and_changes_nothing() {
    let unknown = NodeId::from_bytes([9; 32]);
    let system2 = MockSystem2::default().cite(&[unknown]);
    let mut chain = stale_chain(MockSystem1::default(), system2).await;
    let before = chain.engine.graph().snapshot();
    let generation = head(&chain.engine);

    let report = chain.engine.recompute(5).await.unwrap();

    let error = EngineError::UnknownCitation {
        node: chain.plan,
        cited: unknown,
    };
    assert_eq!(report.failed, [(chain.plan, error.to_string())]);
    assert_eq!(report.blocked, [chain.seats]);
    assert_eq!(report.generation, None);
    assert_eq!(chain.engine.graph().snapshot(), before);
    assert_eq!(head(&chain.engine), generation);
}

#[tokio::test]
async fn a_rebuild_with_no_citation_fails() {
    let system2 = MockSystem2::default().cite(&[]);
    let mut chain = stale_chain(MockSystem1::default(), system2).await;

    let report = chain.engine.recompute(5).await.unwrap();

    let error = EngineError::NoCitation(chain.plan).to_string();
    assert_eq!(report.failed, [(chain.plan, error)]);
}

#[tokio::test]
async fn an_oracle_error_in_the_middle_of_a_pass_changes_nothing() {
    let mut chain = stale_chain(MockSystem1::default(), MockSystem2::default()).await;
    let before = chain.engine.graph().snapshot();
    let generation = head(&chain.engine);
    // The rebuild of `plan` works. The rebuild of `seats` gives an error.
    chain.engine.system2.fail_after(1);

    let result = chain.engine.recompute(5).await;

    assert!(matches!(result, Err(EngineError::Oracle(_))));
    assert_eq!(chain.engine.system2.calls("recompute_derived"), 1);
    assert_eq!(chain.engine.graph().snapshot(), before);
    assert_eq!(
        chain.engine.graph().dirty(),
        sorted(vec![chain.plan, chain.seats])
    );
    assert_eq!(head(&chain.engine), generation);
}

const BUDGET: &str = "The budget is ten thousand euros.";
const BUDGET_NEW: &str = "The budget is twenty thousand euros.";

/// The plan depends on two facts, and the rebuild cites only the first one.
async fn rebuild_that_cites_one_of_two(meaning: f64) -> (TempDir, TestEngine, [NodeId; 3]) {
    let system1 = MockSystem1::default()
        .edge(BERLIN, PARIS, EdgeClass::Supersedes)
        .edge(BUDGET_NEW, BUDGET, EdgeClass::Supersedes)
        .equivalent(PLAN, PLAN_REWORDED, meaning);
    let system2 = MockSystem2::default().rewrite(PLAN, PLAN_REWORDED);
    let (dir, mut engine) = engine(system1, system2);
    let mut ids = Vec::new();
    for (time, text) in [(1, PARIS), (2, BUDGET)] {
        let fact = engine.ingest_fact(text, "user", time, 1.0, time).await;
        ids.push(fact.unwrap().id);
    }
    let (plan, _) = engine.add_derived(PLAN, &ids, 3, 3).unwrap();
    let berlin = engine.ingest_fact(BERLIN, "user", 4, 1.0, 4).await;
    let berlin = berlin.unwrap().id;
    engine.system2.cited = Some(vec![berlin]);
    engine.recompute(5).await.unwrap();
    (dir, engine, [plan, berlin, ids[1]])
}

#[tokio::test]
async fn a_kept_node_keeps_the_dependencies_that_the_rebuild_does_not_cite() {
    let (_dir, mut engine, [plan, berlin, budget]) = rebuild_that_cites_one_of_two(0.9).await;

    assert_eq!(
        engine.graph().manifest(plan),
        Ok(sorted(vec![berlin, budget]))
    );
    assert_eq!(engine.graph().citations(plan), Ok(vec![berlin]));
    assert_graph_is_the_head(&engine);
    // A later change of the fact with no citation makes the plan dirty.
    let change = engine.ingest_fact(BUDGET_NEW, "user", 6, 1.0, 6).await;
    assert_eq!(change.unwrap().dirtied, vec![plan]);
}

#[tokio::test]
async fn a_replacement_keeps_the_dependencies_that_the_rebuild_does_not_cite() {
    let (_dir, mut engine, [plan, berlin, budget]) = rebuild_that_cites_one_of_two(0.1).await;

    let new = engine.graph().latest(plan).unwrap()[0];
    assert_ne!(new, plan);
    assert_eq!(
        engine.graph().manifest(new),
        Ok(sorted(vec![berlin, budget]))
    );
    assert_eq!(engine.graph().citations(new), Ok(vec![berlin]));

    // The context has the plan and its cited source, not the budget.
    let lock = engine
        .build_context_lock("train", "train", None, 5)
        .await
        .unwrap();
    assert_eq!(lock.active_nodes, [new, berlin].into());

    let change = engine.ingest_fact(BUDGET_NEW, "user", 6, 1.0, 6).await;
    assert!(change.unwrap().dirtied.contains(&new));
}

/// `seats` depends on `plan`, on a node between them, and on the budget. The rebuilds
/// of `plan` and of `seats` give the same text, so the first replacement is also the
/// replacement of a node that read it.
#[tokio::test]
async fn a_replacement_that_the_node_read_gets_the_other_dependencies() {
    const SAME: &str = "Go to Berlin.";
    const HOTEL: &str = "Reserve a hotel near the station.";
    let system1 = MockSystem1::default().edge(BERLIN, PARIS, EdgeClass::Supersedes);
    let system2 = MockSystem2::default()
        .rewrite(PLAN, SAME)
        .rewrite(SEATS, SAME);
    let (_dir, mut engine) = engine(system1, system2);
    let mut ids = Vec::new();
    for (time, text) in [(1, PARIS), (2, BUDGET)] {
        let fact = engine.ingest_fact(text, "user", time, 1.0, time).await;
        ids.push(fact.unwrap().id);
    }
    let (plan, _) = engine.add_derived(PLAN, &ids[..1], 3, 3).unwrap();
    let (hotel, _) = engine.add_derived(HOTEL, &[plan, ids[1]], 4, 4).unwrap();
    let (seats, _) = engine.add_derived(SEATS, &[plan, hotel], 5, 5).unwrap();
    let berlin = engine.ingest_fact(BERLIN, "user", 6, 1.0, 6).await;
    let berlin = berlin.unwrap().id;

    engine.recompute(7).await.unwrap();

    let new = engine.graph().latest(plan).unwrap()[0];
    assert_eq!(engine.graph().latest(seats), Ok(vec![new]));
    // Not `new` and not the new hotel: an edge to one of them makes a cycle.
    assert_eq!(
        engine.graph().manifest(new),
        Ok(sorted(vec![berlin, ids[1]]))
    );
    assert!(engine.graph().dirty().iter().all(|&id| id != new));
}

#[tokio::test]
async fn system_2_knows_which_dependencies_the_old_text_uses() {
    let system1 = MockSystem1::default()
        .edge(BERLIN, PARIS, EdgeClass::Supersedes)
        .edge(BUDGET_NEW, BUDGET, EdgeClass::Supersedes);
    let system2 = MockSystem2::default().rewrite(PLAN, PLAN);
    let (_dir, mut engine) = engine(system1, system2);
    let mut ids = Vec::new();
    for (time, text) in [(1, PARIS), (2, BUDGET)] {
        let fact = engine.ingest_fact(text, "user", time, 1.0, time).await;
        ids.push(fact.unwrap().id);
    }
    engine.add_conclusion(PLAN, &ids, &ids[..1], 3, 3).unwrap();
    let berlin = engine.ingest_fact(BERLIN, "user", 4, 1.0, 4).await;
    let berlin = berlin.unwrap().id;
    engine.system2.cited = Some(vec![berlin]);
    engine.recompute(5).await.unwrap();
    // The current version of the cited fact is a used one.
    assert_eq!(engine.system2.reads(), [(vec![berlin], vec![ids[1]])]);

    // A fact with no citation changes, and the old text stays.
    let budget = engine.ingest_fact(BUDGET_NEW, "user", 6, 1.0, 6).await;
    let budget = budget.unwrap().id;
    let report = engine.recompute(7).await.unwrap();
    assert_eq!(report.kept.len(), 1);
    assert_eq!(engine.system2.reads()[1], (vec![berlin], vec![budget]));
}

#[tokio::test]
async fn a_node_that_cites_its_full_manifest_gets_the_normal_rebuild() {
    let mut chain = stale_chain(MockSystem1::default(), MockSystem2::default()).await;
    chain.engine.recompute(5).await.unwrap();
    assert_eq!(chain.engine.system2.calls("recompute_derived"), 2);
    assert!(chain.engine.system2.reads().is_empty());
}

/// `plan` and `hotel` depend on Paris, and `seats` depends on the two.
async fn one_broken_rebuild() -> (TempDir, TestEngine, [NodeId; 3]) {
    const HOTEL: &str = "Reserve a hotel in Paris.";
    let system1 = MockSystem1::default().edge(BERLIN, PARIS, EdgeClass::Supersedes);
    let mut system2 = MockSystem2::default().rewrite(HOTEL, "Reserve a hotel in Berlin.");
    system2.broken.insert(PLAN.into());
    let (dir, mut engine) = engine(system1, system2);
    let paris = engine.ingest_fact(PARIS, "user", 1, 1.0, 1).await;
    let paris = paris.unwrap().id;
    let (plan, _) = engine.add_derived(PLAN, &[paris], 2, 2).unwrap();
    let (hotel, _) = engine.add_derived(HOTEL, &[paris], 3, 3).unwrap();
    let (seats, _) = engine.add_derived(SEATS, &[plan, hotel], 4, 4).unwrap();
    engine.ingest_fact(BERLIN, "user", 5, 1.0, 5).await.unwrap();
    (dir, engine, [plan, hotel, seats])
}

#[tokio::test]
async fn a_failed_rebuild_does_not_stop_the_other_nodes() {
    let (_dir, mut engine, [plan, hotel, seats]) = one_broken_rebuild().await;

    let report = engine.recompute(6).await.unwrap();

    assert_eq!(report.replaced.len(), 1);
    assert_eq!(report.replaced[0].0, hotel);
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.failed[0].0, plan);
    assert!(report.failed[0].1.contains("no end"), "{report:?}");
    assert_eq!(report.blocked, [seats]);
    assert_eq!(engine.graph().recompute_order(), [plan, seats]);
    assert_graph_is_the_head(&engine);
    // The two rebuilds, and no call for the blocked node.
    assert_eq!(engine.system2.calls("recompute_derived"), 2);

    // The next pass tries only the nodes that are still dirty. It writes nothing if they
    // fail again.
    let generation = head(&engine);
    let again = engine.recompute(7).await.unwrap();
    assert_eq!((again.generation, again.failed.len()), (None, 1));
    assert_eq!(head(&engine), generation);
    engine.system2.broken.clear();
    let report = engine.recompute(8).await.unwrap();
    assert_eq!(report.replaced.len(), 2);
    assert!(engine.graph().recompute_order().is_empty());
}

#[tokio::test]
async fn a_receipt_keeps_the_failed_nodes() {
    use crate::engine::RecomputeReceipt;
    let (dir, engine, [plan, _, seats]) = one_broken_rebuild().await;
    let receipt =
        RecomputeReceipt::capture(engine.graph(), &engine.system1, &engine.system2, 0.85, 6)
            .await
            .unwrap();
    let path = dir.path().join("receipt");
    let id = receipt.save(&path).unwrap();

    let opened = RecomputeReceipt::open(&path, &id).unwrap();
    assert_eq!(opened.report(), receipt.report());
    assert_eq!(opened.report().failed[0].0, plan);
    let graph = opened.replay().await.unwrap();
    assert_eq!(graph.recompute_order(), [plan, seats]);
    let manifest = std::fs::read_dir(&path).unwrap().any(|file| {
        let bytes = std::fs::read(file.unwrap().path()).unwrap();
        bytes.windows(12).any(|part| part == b"recompute-v2")
    });
    assert!(manifest);
}
