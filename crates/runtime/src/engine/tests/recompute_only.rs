use super::*;

const PLAN: &str = "Book a train to Paris for the team.";
const SEATS: &str = "Reserve seats on the Paris train.";
const HOTEL: &str = "Reserve a hotel in Paris.";
const ROME: &str = "The office is in Rome.";

struct Office {
    _dir: TempDir,
    engine: TestEngine,
    paris: NodeId,
    plan: NodeId,
    seats: NodeId,
    hotel: NodeId,
}

/// `seats` depends on `plan`. `plan` and `hotel` depend on Paris, which Berlin replaced.
async fn office(system2: MockSystem2) -> Office {
    let system1 = MockSystem1::default()
        .edge(BERLIN, PARIS, EdgeClass::Supersedes)
        .edge(ROME, BERLIN, EdgeClass::Supersedes);
    let (dir, mut engine) = engine(system1, system2);
    let paris = engine.ingest_fact(PARIS, "user", 1, 1.0, 1).await;
    let paris = paris.unwrap().id;
    let (plan, _) = engine.add_derived(PLAN, &[paris], 2, 2).unwrap();
    let (seats, _) = engine.add_derived(SEATS, &[plan], 3, 3).unwrap();
    let (hotel, _) = engine.add_derived(HOTEL, &[paris], 3, 3).unwrap();
    engine.ingest_fact(BERLIN, "user", 4, 1.0, 4).await.unwrap();
    assert_eq!(engine.graph().dirty(), sorted(vec![plan, seats, hotel]));
    Office {
        _dir: dir,
        engine,
        paris,
        plan,
        seats,
        hotel,
    }
}

/// Each rebuild gives a text with a different meaning.
fn rewrites() -> MockSystem2 {
    MockSystem2::default()
        .rewrite(PLAN, "Book a train to Berlin.")
        .rewrite(SEATS, "Reserve seats on the Berlin train.")
        .rewrite(HOTEL, "Reserve a hotel in Berlin.")
}

fn rebuilds(engine: &TestEngine) -> usize {
    engine.system2.calls("recompute_derived")
}

fn waiting(engine: &TestEngine) -> Vec<NodeId> {
    sorted(engine.graph().recompute_order())
}

#[tokio::test]
async fn only_the_named_conclusion_is_rebuilt() {
    let mut office = office(rewrites()).await;
    let report = office.engine.recompute_only(&[office.hotel], 5).await;
    let report = report.unwrap();

    assert_eq!(report.replaced.len(), 1);
    assert_eq!(report.replaced[0].0, office.hotel);
    assert!(report.blocked.is_empty());
    assert_eq!(rebuilds(&office.engine), 1);
    assert_eq!(
        waiting(&office.engine),
        sorted(vec![office.plan, office.seats])
    );
    assert_graph_is_the_head(&office.engine);
}

#[tokio::test]
async fn a_dirty_dependency_is_rebuilt_first() {
    let mut office = office(rewrites()).await;
    let report = office.engine.recompute_only(&[office.seats], 5).await;
    let old: Vec<NodeId> = report.unwrap().replaced.iter().map(|pair| pair.0).collect();
    assert_eq!(old, [office.plan, office.seats]);
    assert_eq!(waiting(&office.engine), [office.hotel]);
}

#[tokio::test]
async fn a_dependency_that_an_earlier_pass_replaced_is_found() {
    let mut office = office(rewrites()).await;
    office
        .engine
        .recompute_only(&[office.plan], 5)
        .await
        .unwrap();
    // `seats` still depends on the first plan, and the second plan becomes dirty.
    let rome = office.engine.ingest_fact(ROME, "user", 6, 1.0, 6).await;
    rome.unwrap();

    let report = office.engine.recompute_only(&[office.seats], 7).await;
    let report = report.unwrap();

    assert!(report.blocked.is_empty(), "{report:?}");
    assert!(report.replaced.iter().any(|pair| pair.0 == office.seats));
    assert_eq!(waiting(&office.engine), [office.hotel]);
}

#[tokio::test]
async fn a_conclusion_outside_the_list_becomes_clean_only_with_no_call() {
    // The new plan has the same text, so `seats` needs no rebuild.
    let mut office = office(MockSystem2::default().rewrite(PLAN, PLAN)).await;
    let report = office.engine.recompute_only(&[office.plan], 5).await;
    let report = report.unwrap();
    assert_eq!(
        (report.kept, report.unchanged),
        (vec![office.plan], vec![office.seats])
    );
    assert_eq!(rebuilds(&office.engine), 1);
    assert_eq!(waiting(&office.engine), [office.hotel]);
}

#[tokio::test]
async fn a_full_pass_after_a_partial_one_makes_no_call_two_times() {
    let mut full = office(rewrites()).await;
    full.engine.recompute(5).await.unwrap();

    let mut parts = office(rewrites()).await;
    let first = parts.engine.recompute_only(&[parts.plan], 5).await.unwrap();
    // `seats` is not in the report: it waits, and it is not blocked by a failure.
    assert_eq!((first.replaced.len(), first.blocked.len()), (1, 0));
    parts.engine.recompute(6).await.unwrap();

    assert_eq!(rebuilds(&parts.engine), rebuilds(&full.engine));
    let current = |engine: &TestEngine| -> BTreeSet<String> {
        let graph = engine.graph();
        let nodes = graph
            .nodes()
            .filter(|(id, _)| !graph.is_superseded(*id).unwrap());
        nodes.map(|(_, node)| node.text.clone()).collect()
    };
    assert_eq!(current(&parts.engine), current(&full.engine));
    assert!(waiting(&parts.engine).is_empty());
}

#[tokio::test]
async fn a_bad_id_stops_the_pass_before_the_first_call() {
    let mut office = office(rewrites()).await;
    let (rule, _) = office.engine.add_rule("Cite the source.", 4, 5).unwrap();
    let before = head(&office.engine);
    let unknown = NodeId::from_bytes([7; 32]);
    for (bad, error) in [
        (unknown, GraphError::UnknownNode(unknown)),
        (office.paris, GraphError::NotDerived(office.paris)),
        (rule, GraphError::NotDerived(rule)),
    ] {
        let result = office.engine.recompute_only(&[office.plan, bad], 6).await;
        assert!(matches!(result, Err(EngineError::Graph(found)) if found == error));
    }
    assert_eq!(
        (rebuilds(&office.engine), head(&office.engine)),
        (0, before)
    );
}

#[tokio::test]
async fn an_empty_list_and_a_repeated_call_do_no_work() {
    let mut office = office(rewrites()).await;
    let nothing = office.engine.recompute_only(&[], 5).await.unwrap();
    assert_eq!(nothing, RecomputeReport::default());
    assert_eq!(rebuilds(&office.engine), 0);

    let twice = [office.plan, office.plan];
    office.engine.recompute_only(&twice, 5).await.unwrap();
    // The old id stands for the new plan, which is clean.
    let again = office.engine.recompute_only(&twice, 6).await.unwrap();
    assert_eq!(again, RecomputeReport::default());
    assert_eq!(rebuilds(&office.engine), 1);
}

#[tokio::test]
async fn a_failure_blocks_only_the_named_conclusions() {
    for name_the_child in [false, true] {
        let mut system2 = rewrites();
        system2.broken.insert(PLAN.into());
        let mut office = office(system2).await;
        let ids = if name_the_child {
            vec![office.plan, office.seats]
        } else {
            vec![office.plan]
        };
        let report = office.engine.recompute_only(&ids, 5).await.unwrap();
        assert_eq!(report.failed[0].0, office.plan);
        let blocked = if name_the_child {
            vec![office.seats]
        } else {
            Vec::new()
        };
        assert_eq!((report.generation, report.blocked), (None, blocked));
    }
}

#[tokio::test]
async fn a_replacement_that_is_still_dirty_is_in_the_report() {
    const SAME: &str = "Travel to Berlin.";
    let system2 = MockSystem2::default()
        .rewrite(PLAN, SAME)
        .rewrite(HOTEL, SAME);
    let mut office = office(system2).await;
    let first = office.engine.recompute_only(&[office.plan], 5).await;
    let new = first.unwrap().replaced[0].1;
    // In the same second, the new plan becomes dirty and `hotel` gets an equal text.
    let rome = office.engine.ingest_fact(ROME, "user", 5, 1.0, 5).await;
    rome.unwrap();

    let report = office.engine.recompute_only(&[office.hotel], 5).await;
    let report = report.unwrap();
    assert_eq!(report.replaced, [(office.hotel, new)]);
    assert_eq!(report.blocked, [new]);

    // The old id stands for the replacement, so the same call completes the work.
    let report = office.engine.recompute_only(&[office.hotel], 6).await;
    assert!(report.unwrap().blocked.is_empty());
    let latest = office.engine.graph().latest(office.hotel).unwrap();
    assert!(!waiting(&office.engine).contains(&latest[0]));
}
