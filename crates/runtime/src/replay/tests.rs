use super::*;
use crate::{
    Cached, CachedRunner, Decoding, Dependency, EmbeddingOracle, RunStep, System1Oracle,
    System2Oracle, TaskRunner, Trajectory,
    mock::{MockEmbedder, MockSystem1, MockSystem2},
};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Agent(AtomicUsize);
impl TaskRunner for Agent {
    fn version(&self) -> &str {
        "agent-1"
    }
    async fn run(
        &self,
        context: &str,
        task: &str,
        _: Decoding,
        prefix: &[RunStep],
    ) -> Result<Trajectory> {
        assert_eq!(self.0.fetch_add(1, Ordering::SeqCst), 0);
        Ok(Trajectory {
            steps: prefix.to_vec(),
            answer: format!("{context} {task}"),
        })
    }
}
fn action() -> Tool {
    Tool {
        name: "charge".into(),
        schema: "cents-v1".into(),
        version: "1".into(),
        effect: Effect::Write,
    }
}
async fn calls(
    s1: &impl System1Oracle,
    s2: &impl System2Oracle,
    embed: &impl EmbeddingOracle,
    agent: &impl TaskRunner,
) -> Result<Vec<Vec<u8>>> {
    let batch = ["a", "b", "a"].map(str::to_owned);
    let deps = [Dependency {
        id: elench_core::NodeId::from_bytes([7; 32]),
        text: "updated".into(),
    }];
    let prefix = [RunStep {
        text: "step".into(),
        state: "private".into(),
    }];
    let vectors = embed.embed(&batch).await?;
    assert_eq!(vectors, vec![vec![1., 2.], vec![0., 0.], vec![1., 2.]]);
    Ok(vec![
        encode(&vectors)?,
        encode(&s1.classify_edges("x", &batch).await?)?,
        encode(&s1.semantic_equivalent("x", "x").await?)?,
        encode(&s1.route_rules("q", &batch).await?)?,
        encode(&s1.score_steps("goal", &batch).await?)?,
        encode(&s2.recompute_derived("ctx", "old", &deps).await?)?,
        encode(&s2.execute_task("ctx", "q", Decoding::Repeat(3)).await?)?,
        encode(&s2.curate_rules("e", &[], &[]).await?)?,
        encode(
            &agent
                .run("ctx", "task", Decoding::Sample(1), &prefix)
                .await?,
        )?,
    ])
}

#[tokio::test]
async fn e06_cold_warm_and_deleted_source() {
    let dest = tempfile::tempdir().unwrap();
    let mut saved = vec![];
    {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(elench_store::Store::open(dir.path().join("cache")).unwrap());
        let a = Cached::new(MockSystem1::default(), store.clone());
        let b = Cached::new(MockSystem2::default(), store.clone());
        let e = Cached::new(
            MockEmbedder::default().vector("a", &[1., 2.]),
            store.clone(),
        );
        let agent = CachedRunner::new(Agent(AtomicUsize::new(0)), store);
        for pass in ["cold", "warm"] {
            let rec = Recorder::new("owner-1");
            let result = calls(
                &rec.wrap(&a),
                &rec.wrap(&b),
                &rec.wrap(&e),
                &rec.wrap(&agent),
            )
            .await
            .unwrap();
            let tape = rec.finish().unwrap();
            assert_eq!(tape.events().len(), 9);
            let path = dest.path().join(pass);
            let id = tape.save(&path).unwrap();
            assert!(tape.save(&path).is_err());
            saved.push((path, id, result));
            a.inner().fail_after(0);
            b.inner().fail_after(0);
            e.inner().fail_after(0);
        }
    }
    assert_eq!(saved[0].1, saved[1].1);
    for (path, id, expected) in saved {
        assert!(Transcript::open(&path, "other").is_err());
        let tape = Transcript::open(&path, &id).unwrap();
        for _ in 0..2 {
            let replay = tape.replay().unwrap();
            let got = calls(
                &replay.adapter("mock-s1"),
                &replay.adapter("mock-s2"),
                &replay.adapter("mock-embed"),
                &replay.adapter("agent-1"),
            )
            .await
            .unwrap();
            assert_eq!(got, expected);
            replay.finish().unwrap();
        }
        let pack = path.join("objects.pack");
        let mut bytes = std::fs::read(&pack).unwrap();
        bytes[7] ^= 1;
        std::fs::write(pack, bytes).unwrap();
        assert!(Transcript::open(path, &id).is_err());
    }
}

#[tokio::test]
async fn e06_never_repeat_an_action_or_skip_a_call() {
    let count = AtomicUsize::new(0);
    let rec = Recorder::new("bill");
    let spec = action();
    let result = rec
        .tool(&spec, b"15", || async {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(b"ok".to_vec())
        })
        .await
        .unwrap();
    let failed = rec
        .tool(&spec, b"42", || async {
            Err(OracleError::Http("declined".into()))
        })
        .await;
    let tape = rec.finish().unwrap();
    for _ in 0..30 {
        let r = tape.replay().unwrap();
        assert_eq!(r.tool(&spec, b"15").unwrap(), result);
        assert_eq!(r.tool(&spec, b"42"), failed);
        r.finish().unwrap();
    }
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert!(tape.replay().unwrap().finish().is_err());
    for args in [b"42", b"16"] {
        let r = tape.replay().unwrap();
        assert!(
            r.tool(&spec, args)
                .unwrap_err()
                .to_string()
                .contains("bill call 0")
        );
        assert!(r.tool(&spec, b"15").is_err());
    }
    let mut other = spec.clone();
    other.version = "2".into();
    assert!(tape.replay().unwrap().tool(&other, b"15").is_err());
    for i in 0..3 {
        let mut bad = tape.clone();
        match i {
            0 => {
                bad.events.remove(0);
            }
            1 => bad.events.swap(0, 1),
            _ => bad.events[0].outcome = Ok(vec![8]),
        }
        assert!(bad.replay().is_err());
    }
    let mut missing = tape;
    missing.events.pop();
    let r = missing.replay().unwrap();
    r.tool(&spec, b"15").unwrap();
    assert!(r.tool(&spec, b"42").is_err());
    assert!(r.finish().is_err());
}

struct Competing(AtomicUsize, tokio::sync::Barrier);
impl TaskRunner for Competing {
    fn version(&self) -> &str {
        "race-1"
    }
    async fn run(&self, _: &str, _: &str, _: Decoding, _: &[RunStep]) -> Result<Trajectory> {
        let n = self.0.fetch_add(1, Ordering::SeqCst);
        self.1.wait().await;
        Ok(Trajectory {
            steps: vec![],
            answer: n.to_string(),
        })
    }
}

#[tokio::test]
async fn e06_concurrent_misses_record_the_winner() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(elench_store::Store::open(dir.path().join("cache")).unwrap());
    let live = CachedRunner::new(
        Competing(AtomicUsize::new(0), tokio::sync::Barrier::new(2)),
        store,
    );
    let recorder = Recorder::new("race");
    let runner = recorder.wrap(&live);
    let call = || runner.run("p", "q", Decoding::Deterministic, &[]);
    let (a, b) = tokio::join!(call(), call());
    assert_eq!(a, b);
    let tape = recorder.finish().unwrap();
    let replay = tape.replay().unwrap();
    for _ in 0..2 {
        assert_eq!(
            replay
                .adapter("race-1")
                .run("p", "q", Decoding::Deterministic, &[])
                .await,
            a
        );
    }
    replay.finish().unwrap();
}
