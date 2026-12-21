use tempfile::TempDir;

use super::*;
use crate::mock::{MockSystem1, MockSystem2};
use crate::oracle::{Decoding, EdgeClass};

fn store() -> (TempDir, Arc<Store>) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("elench.redb")).unwrap();
    (dir, Arc::new(store))
}

fn items(texts: &[&str]) -> Vec<String> {
    texts.iter().map(ToString::to_string).collect()
}

async fn edge(oracle: &Cached<MockSystem1>, new_fact: &str, candidate: &str) -> EdgeClassification {
    let mut answers = oracle
        .classify_edges(new_fact, &items(&[candidate]))
        .await
        .unwrap();
    answers.remove(0)
}

async fn route(oracle: &Cached<MockSystem1>, state: &str, rule: &str) -> Result<f64, OracleError> {
    let mut answers = oracle.route_rules(state, &items(&[rule])).await?;
    Ok(answers.remove(0))
}

#[tokio::test]
async fn the_second_equal_call_does_not_call_the_oracle() {
    let (_dir, store) = store();
    let oracle = Cached::new(
        MockSystem1::default().edge("new", "old", EdgeClass::Supersedes),
        store,
    );

    let first = edge(&oracle, "new", "old").await;
    assert_eq!(oracle.inner().calls("classify_edge"), 1);

    let second = edge(&oracle, "new", "old").await;
    assert_eq!(oracle.inner().calls("classify_edge"), 1);
    assert_eq!(first, second);
    assert_eq!(first.best().0, EdgeClass::Supersedes);
}

#[tokio::test]
async fn each_system_1_method_is_cached() {
    let (_dir, store) = store();
    let oracle = Cached::new(MockSystem1::default(), store);

    for _ in 0..2 {
        edge(&oracle, "a", "b").await;
        oracle.semantic_equivalent("a", "b").await.unwrap();
        route(&oracle, "a", "b").await.unwrap();
        oracle.score_steps("a", &items(&["b"])).await.unwrap();
    }
    assert_eq!(oracle.inner().total_calls(), 4);
}

#[tokio::test]
async fn different_arguments_are_different_entries() {
    let (_dir, store) = store();
    let oracle = Cached::new(MockSystem1::default(), store);

    edge(&oracle, "a", "b").await;
    edge(&oracle, "b", "a").await;
    edge(&oracle, "a", "c").await;
    assert_eq!(oracle.inner().calls("classify_edge"), 3);
}

#[tokio::test]
async fn two_methods_with_equal_arguments_do_not_share_an_entry() {
    let (_dir, store) = store();
    let oracle = Cached::new(
        MockSystem1::default()
            .equivalent("state", "rule", 0.2)
            .route("rule", 0.9),
        store,
    );

    let equivalent = oracle.semantic_equivalent("state", "rule").await.unwrap();
    let routed = route(&oracle, "state", "rule").await.unwrap();

    assert!((equivalent - 0.2).abs() < 1e-12);
    assert!((routed - 0.9).abs() < 1e-12);
    assert_eq!(oracle.inner().total_calls(), 2);
}

#[tokio::test]
async fn a_different_oracle_version_is_a_cache_miss() {
    let (_dir, store) = store();
    let first = Cached::new(MockSystem1::default(), Arc::clone(&store));
    let second = Cached::new(MockSystem1::default().versioned("mock-s1-next"), store);

    route(&first, "state", "rule").await.unwrap();
    route(&second, "state", "rule").await.unwrap();
    assert_eq!(second.inner().calls("route_rule"), 1);
}

#[tokio::test]
async fn a_new_wrapper_on_the_same_store_reads_the_stored_answer() {
    let (_dir, store) = store();
    let first = Cached::new(
        MockSystem1::default().route("rule", 0.3),
        Arc::clone(&store),
    );
    route(&first, "state", "rule").await.unwrap();

    // The second mock would answer 0.8, but the stored answer is 0.3.
    let second = Cached::new(MockSystem1::default().route("rule", 0.8), store);
    let answer = route(&second, "state", "rule").await.unwrap();

    assert!((answer - 0.3).abs() < 1e-12);
    assert_eq!(second.inner().total_calls(), 0);
}

#[tokio::test]
async fn an_error_is_not_cached() {
    let (_dir, store) = store();
    let oracle = Cached::new(MockSystem1::default(), store);
    oracle.inner().fail_after(0);
    assert!(route(&oracle, "state", "rule").await.is_err());

    oracle.inner().fail_after(usize::MAX);
    assert!(route(&oracle, "state", "rule").await.is_ok());
    assert_eq!(oracle.inner().calls("route_rule"), 1);
}

#[tokio::test]
async fn equal_calls_at_the_same_time_get_the_same_answer() {
    let (_dir, store) = store();
    let oracle = Cached::new(MockSystem1::default(), store);

    let answers = futures::future::join_all((0..4).map(|_| oracle.semantic_equivalent("a", "b")))
        .await
        .into_iter()
        .collect::<Result<Vec<f64>, _>>()
        .unwrap();
    assert!(
        answers
            .iter()
            .all(|answer| (answer - answers[0]).abs() < 1e-12)
    );
}

#[tokio::test]
async fn system_2_calls_are_cached() {
    let (_dir, store) = store();
    let oracle = Cached::new(MockSystem2::default().rewrite("old", "new"), store);
    let deps = [Dependency {
        id: elench_core::NodeId::from_bytes([1; 32]),
        text: "fact".into(),
    }];

    for _ in 0..2 {
        let rebuilt = oracle
            .recompute_derived("context", "old", &deps)
            .await
            .unwrap();
        assert_eq!(rebuilt.text, "new");
        assert_eq!(rebuilt.cited_ids, vec![deps[0].id]);
        oracle.curate_rules("evidence", &[], &[]).await.unwrap();
    }
    assert_eq!(oracle.inner().total_calls(), 2);

    // The place of a dependency in the two lists is a part of the key.
    for (used, only_read) in [(&deps[..], &[][..]), (&[][..], &deps[..])] {
        for _ in 0..2 {
            let rebuilt = oracle.recompute_from_reads("context", "old", used, only_read);
            assert_eq!(rebuilt.await.unwrap().text, "new");
        }
    }
    assert_eq!(oracle.inner().reads().len(), 2);
}

#[tokio::test]
async fn the_branch_is_part_of_the_task_key() {
    let (_dir, store) = store();
    let oracle = Cached::new(MockSystem2::default(), store);

    let run = |decoding| oracle.execute_task("context", "query", decoding);
    let first = run(Decoding::Sample(0)).await.unwrap();
    let again = run(Decoding::Sample(0)).await.unwrap();
    let other = run(Decoding::Sample(1)).await.unwrap();
    let measured = run(Decoding::Deterministic).await.unwrap();

    assert_eq!(first, again);
    assert_ne!(first, other);
    assert_ne!(first, measured);
    assert_eq!(oracle.inner().calls("execute_task"), 3);
}

#[tokio::test]
async fn a_batch_asks_the_oracle_only_for_the_items_that_are_not_stored() {
    let (_dir, store) = store();
    let mock = MockSystem1::default().route("b", 0.2).route("c", 0.7);
    let oracle = Cached::new(mock, store);

    let first = oracle
        .route_rules("state", &items(&["a", "b"]))
        .await
        .unwrap();
    assert_eq!(first, vec![1.0, 0.2]);
    assert_eq!(oracle.inner().calls("route_rule"), 2);

    // Only `c` is new. The answers come back in the order of the items.
    let second = oracle
        .route_rules("state", &items(&["c", "b", "a"]))
        .await
        .unwrap();
    assert_eq!(second, vec![0.7, 0.2, 1.0]);
    assert_eq!(oracle.inner().calls("route_rule"), 3);

    // A call with stored items only, and a call with no item, do not call the oracle.
    oracle.inner().fail_after(0);
    let stored = oracle.route_rules("state", &items(&["b"])).await.unwrap();
    assert_eq!(stored, vec![0.2]);
    assert!(oracle.route_rules("state", &[]).await.unwrap().is_empty());
    assert!(oracle.classify_edges("new", &[]).await.unwrap().is_empty());
}

#[tokio::test]
async fn an_edge_batch_has_one_entry_for_each_candidate() {
    let (_dir, store) = store();
    let mock = MockSystem1::default().edge("new", "old", EdgeClass::Supersedes);
    let oracle = Cached::new(mock, store);

    let answers = oracle
        .classify_edges("new", &items(&["other", "old"]))
        .await
        .unwrap();
    assert_eq!(answers[0].best().0, EdgeClass::Unrelated);
    assert_eq!(answers[1].best().0, EdgeClass::Supersedes);

    assert_eq!(edge(&oracle, "new", "old").await, answers[1]);
    assert_eq!(oracle.inner().calls("classify_edge"), 2);
}

/// Gives one answer too few for each batch.
struct ShortAnswers(&'static str);

impl System1Oracle for ShortAnswers {
    fn version(&self) -> &str {
        self.0
    }

    async fn classify_edges(
        &self,
        _new_fact: &str,
        candidates: &[String],
    ) -> Result<Vec<EdgeClassification>, OracleError> {
        let unrelated = EdgeClassification::certain(EdgeClass::Unrelated);
        Ok(vec![unrelated; candidates.len() - 1])
    }

    async fn semantic_equivalent(&self, _old: &str, _new: &str) -> Result<f64, OracleError> {
        Ok(1.0)
    }

    async fn route_rules(&self, _state: &str, rules: &[String]) -> Result<Vec<f64>, OracleError> {
        Ok(vec![0.4; rules.len() - 1])
    }

    async fn score_steps(&self, _goal: &str, steps: &[String]) -> Result<Vec<f64>, OracleError> {
        Ok(vec![1.0; steps.len() - 1])
    }
}

#[tokio::test]
async fn a_batch_with_too_few_answers_is_an_error_and_stores_nothing() {
    let (_dir, store) = store();
    let short = Cached::new(ShortAnswers("short"), Arc::clone(&store));

    let routed = short.route_rules("state", &items(&["a", "b"])).await;
    assert!(matches!(routed, Err(OracleError::InvalidAnswer(_))));
    let edges = short.classify_edges("new", &items(&["a", "b"])).await;
    assert!(matches!(edges, Err(OracleError::InvalidAnswer(_))));
    let scores = short.score_steps("goal", &items(&["a", "b"])).await;
    assert!(matches!(scores, Err(OracleError::InvalidAnswer(_))));

    // A good oracle with the same version finds no stored answer.
    let good = Cached::new(MockSystem1::default().versioned("short"), store);
    good.route_rules("state", &items(&["a", "b"]))
        .await
        .unwrap();
    assert_eq!(good.inner().calls("route_rule"), 2);
}

#[tokio::test]
async fn the_store_counts_one_lookup_for_each_item() {
    let (_dir, store) = store();
    let oracle = Cached::new(MockSystem1::default(), Arc::clone(&store));

    oracle
        .route_rules("state", &items(&["a", "b"]))
        .await
        .unwrap();
    oracle
        .route_rules("state", &items(&["a", "b", "c"]))
        .await
        .unwrap();
    let steps = items(&["step"]);
    oracle.score_steps("goal", &steps).await.unwrap();
    oracle.score_steps("goal", &steps).await.unwrap();

    let stats = store.cache_stats();
    assert_eq!((stats.hits, stats.misses), (3, 4));
}

#[tokio::test]
async fn two_equal_items_of_a_batch_are_asked_one_time() {
    let (_dir, store) = store();
    let oracle = Cached::new(MockSystem1::default().route("b", 0.2), Arc::clone(&store));

    let answers = oracle
        .route_rules("state", &items(&["a", "b", "a", "b", "a"]))
        .await
        .unwrap();

    assert_eq!(answers, vec![1.0, 0.2, 1.0, 0.2, 1.0]);
    assert_eq!(oracle.inner().calls("route_rule"), 2);
    // A second call reads each of the five items from the store.
    oracle
        .route_rules("state", &items(&["a", "b", "a", "b", "a"]))
        .await
        .unwrap();
    assert_eq!(oracle.inner().calls("route_rule"), 2);
}
