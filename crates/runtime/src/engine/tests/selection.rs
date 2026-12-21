use super::*;
use crate::selection::{Request, RuleBound, Source};
use std::collections::BTreeSet;

fn query(text: &str) -> Request {
    Request {
        compact_state: "ready".into(),
        query: text.into(),
        now: 10,
        max_tokens: None,
        bound: RuleBound::Lower,
        without: vec![],
    }
}

// Ten hand-labeled motifs. Change the input bytes and IDs ten times.
fn fixture(i: usize) -> (EvidenceGraph, Request, Vec<NodeId>, String) {
    let mut graph = EvidenceGraph::new();
    let mut req = query("price");
    let fact = format!("price {i:02}");
    let text = format!("Facts:\n- {fact}");
    let a = graph.insert_fact(&fact, "orders", 2, 1.).unwrap();
    let (ids, bytes) = match i % 10 {
        0 => (vec![a], text),
        1 | 2 => {
            req.max_tokens = Some(if i % 10 == 1 { 2 } else { 1 });
            if i % 10 == 1 {
                (vec![a], text)
            } else {
                (vec![], String::new())
            }
        }
        3 => {
            let b = graph.insert_derived("bill €", 3, &[a]).unwrap();
            req.query = "bill".into();
            (vec![a, b], format!("{text}\n\nConclusions:\n- bill €"))
        }
        4 => {
            let b = graph.insert_fact("price new", "new", 3, 1.).unwrap();
            graph.add_edge(b, a, EdgeKind::Contradicts).unwrap();
            (vec![b], "Facts:\n- price new".into())
        }
        5 => {
            graph.insert_derived("bill", 3, &[a]).unwrap();
            let new = graph.insert_fact("changed", "new", 4, 1.).unwrap();
            graph.add_edge(new, a, EdgeKind::Supersedes).unwrap();
            req.query = "bill".into();
            (vec![], String::new())
        }
        6 | 7 => {
            let rule = graph.insert_rule("Check sums", 3).unwrap();
            if i % 10 == 6 {
                req.without.push(rule);
                (vec![a], text)
            } else {
                (vec![rule, a], format!("Rules:\n- Check sums\n\n{text}"))
            }
        }
        8 => {
            let b = graph.insert_fact("price old", "history", 1, 1.).unwrap();
            (vec![a, b], format!("Facts:\n- price old\n- {fact}"))
        }
        _ => {
            let b = graph.insert_fact("price new", "later", 3, 1.).unwrap();
            graph.add_edge(b, a, EdgeKind::Supersedes).unwrap();
            (vec![b], "Facts:\n- price new".into())
        }
    };
    (graph, req, ids, bytes)
}

#[tokio::test]
async fn e05_labeled_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path().join("test")).unwrap());
    for i in 0..100 {
        let (graph, req, ids, expected) = fixture(i);
        let generation = store.commit_generation(&graph, None, 10).unwrap();
        let engine = Engine::open(
            store.clone(),
            MockSystem1::default(),
            MockSystem2::default(),
            Bm25Retriever::default(),
            EngineConfig::default(),
        )
        .unwrap();
        let plain = engine
            .solve_lock(super::super::context::LockRequest {
                graph: &engine.graph,
                query: &req.query,
                compact_state: &req.compact_state,
                without: &req.without,
                max_tokens: req.max_tokens,
                now: req.now,
                bound: req.bound,
            })
            .await
            .unwrap();
        let captured = engine.trace_context(req.clone()).await.unwrap();
        assert_eq!(captured.decision.lock, plain);
        assert_eq!(
            plain.active_nodes,
            ids.into_iter().collect::<BTreeSet<_>>(),
            "case {i}"
        );
        assert_eq!(plain.generation, generation);
        assert_eq!(captured.render.bytes, expected.as_bytes());
        assert_eq!(super::super::run::context_prompt(&graph, &plain), expected);
        for span in &captured.render.spans {
            assert_eq!(
                &expected[span.start..span.end],
                graph.get(span.id).unwrap().text
            );
        }
        let repeated = engine.trace_context(req).await.unwrap();
        assert_eq!(repeated, captured);
        let path = dir.path().join(format!("case-{i}"));
        let id = captured.save_model(&path).unwrap();
        let again = repeated
            .save_model(dir.path().join(format!("copy-{i}")))
            .unwrap();
        assert_eq!(id, again);
        let routes = engine.system1.calls("route_rule");
        let lock = crate::selection::open(&path, Some(&id)).unwrap();
        assert_eq!(lock.replay(), expected.as_bytes());
        for scope in [
            crate::selection::Scope::Decision,
            crate::selection::Scope::Full,
        ] {
            assert_eq!(lock.rebuild(scope).unwrap(), expected.as_bytes());
        }
        assert_eq!(engine.system1.calls("route_rule"), routes);
        println!(
            "E05 {}",
            serde_json::json!({"case":i,"id":id,"nodes":graph.len(),"candidates":captured.decision.candidates.len(),"selected":plain.active_nodes.len(),"bytes":expected.len(),"generation":generation,"status":"pass"})
        );
        assert_eq!(
            captured.decision.resolve(&graph).unwrap(),
            captured.decision
        );
    }
}

#[tokio::test]
async fn request_changes_and_pinned_view() {
    let (_dir, mut engine) = engine_with(
        MockSystem1::default(),
        MockSystem2::default(),
        EngineConfig {
            recency_half_life: Some(10),
            ..EngineConfig::default()
        },
    );
    engine.ingest_fact("red", "doc", 1, 1., 1).await.unwrap();
    engine.ingest_fact("blue", "doc", 2, 1., 2).await.unwrap();
    let a = engine.trace_context(query("red")).await.unwrap();
    let b = engine.trace_context(query("blue")).await.unwrap();
    assert_eq!(a.decision.lock.generation, b.decision.lock.generation);
    assert_ne!(a.render.bytes, b.render.bytes);
    let mut later = query("red");
    later.now += 10;
    let c = engine.trace_context(later).await.unwrap();
    assert!(a.decision.optimum_weight > c.decision.optimum_weight);
    let mut state = query("red");
    state.compact_state = "other".into();
    let d = engine.trace_context(state).await.unwrap();
    assert_ne!(a.source, d.source);
    assert_eq!(a.render, d.render);
    let ids = [&a, &b, &c, &d]
        .into_iter()
        .enumerate()
        .map(|(i, t)| t.save_model(_dir.path().join(i.to_string())).unwrap())
        .collect::<BTreeSet<_>>();
    assert_eq!(ids.len(), 4);
    let Source::Model(model) = a.source else {
        panic!()
    };
    assert_eq!(model.ranking.hits.len(), 1);
    engine.store.rollback(1).unwrap();
    assert!(matches!(
        engine.trace_context(query("red")).await,
        Err(EngineError::Store(StoreError::StaleRevision))
    ));
}

#[tokio::test]
async fn rule_bounds_and_head_change_between_solve_and_render() {
    let (_dir, mut engine) = engine(MockSystem1::default(), MockSystem2::default());
    let (rule, first) = engine.add_rule("apply", 3, 1).unwrap();
    let mut graph = engine.graph.clone();
    graph
        .record_reward(rule, 0.5, RewardEstimator::SampleMean)
        .unwrap();
    engine.commit(graph, 2).unwrap();
    let lower = engine.trace_context(query("")).await.unwrap();
    let mut upper = query("");
    upper.bound = RuleBound::Upper;
    let trace = engine.trace_context(upper).await.unwrap();
    assert!(lower.decision.lock.active_nodes.is_empty());
    assert!(trace.decision.lock.active_nodes.contains(&rule));
    let pinned = engine.graph.clone();
    let decision = trace.decision.resolve(&pinned).unwrap();
    engine.store.rollback(first).unwrap();
    assert_eq!(
        super::super::run::render(&pinned, &decision.lock),
        trace.render
    );
    assert_ne!(decision.lock.generation, first);
}

#[tokio::test]
async fn decision_rebuild_rejects_equal_alternative_and_renderer_changes() {
    use crate::selection::Scope;
    let (_dir, mut engine) = engine(MockSystem1::default(), MockSystem2::default());
    let mut graph = EvidenceGraph::new();
    let a = graph.insert_fact("tie", "one", 1, 1.).unwrap();
    let b = graph.insert_fact("tie", "two", 1, 1.).unwrap();
    graph.add_edge(a, b, EdgeKind::Contradicts).unwrap();
    engine.commit(graph, 1).unwrap();
    let mut trace = engine.trace_context(query("tie")).await.unwrap();
    assert!(trace.decision.tied);
    let saved = trace.decision.lock.clone();
    let alternative = if saved.active_nodes.contains(&a) {
        b
    } else {
        a
    };
    trace.decision.lock.active_nodes = BTreeSet::from([alternative]);
    assert!(trace.reselect(Scope::Decision).is_err());
    trace.decision.lock = saved;
    trace.render.renderer.push('2');
    assert!(trace.reselect(Scope::Full).is_err());
    trace.render.renderer.pop();
    let Source::Model(m) = &mut trace.source else {
        panic!()
    };
    m.bm25 = None;
    assert!(trace.reselect(Scope::Decision).is_ok());
    assert!(matches!(
        trace.reselect(Scope::Full),
        Err(crate::local::LocalError::Invalid(
            "unsupported retrieval rebuild"
        ))
    ));
}

#[tokio::test]
async fn decision_projection_drops_unrelated_facts_and_refuses_full_scope() {
    use crate::selection::{Scope, open};
    let (dir, mut engine) = engine(MockSystem1::default(), MockSystem2::default());
    engine.ingest_fact("red", "doc", 1, 1., 1).await.unwrap();
    engine.ingest_fact("blue", "doc", 2, 1., 2).await.unwrap();
    let selection = engine.trace_context(query("red")).await.unwrap();
    let expected = selection.render.bytes.clone();
    let path = dir.path().join("decision");
    let id = selection.save_decision(&path).unwrap();
    let b = open(path, Some(&id)).unwrap();
    assert!(b.decision_only());
    assert_eq!(b.selection().graph.nodes.len(), 1);
    assert_eq!(b.rebuild(Scope::Decision).unwrap(), expected);
    assert!(b.rebuild(Scope::Full).is_err());
}
