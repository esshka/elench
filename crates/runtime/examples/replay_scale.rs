//! A separate load of N routing items. These are batch items, not graph nodes.
use elench_runtime::{
    System1Oracle,
    mock::MockSystem1,
    replay::{Effect, Recorder, Tool, Transcript},
};
use serde_json::json;
use std::time::Instant;

fn elapsed(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.
}

async fn route(client: &impl System1Oracle, items: &[String]) -> String {
    let mut digest = blake3::Hasher::new();
    for batch in items.chunks(250) {
        let values = client.route_rules("state", batch).await.unwrap();
        assert_eq!(values.len(), batch.len());
        for score in values {
            digest.update(&score.to_le_bytes());
        }
    }
    digest.finalize().to_string()
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let n: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let items: Vec<_> = (0..n).map(|i| format!("item{:04}", i % 100)).collect();
    let model = MockSystem1::default().route("item0001", 0.75);
    let start = Instant::now();
    let expected = route(&model, &items).await;
    let normal_ms = elapsed(start);
    let recorder = Recorder::new("scale");
    let start = Instant::now();
    let digest = route(&recorder.wrap(&model), &items).await;
    assert_eq!(digest, expected);
    let tool = Tool {
        name: "submit".into(),
        version: "v1".into(),
        schema: "bytes".into(),
        effect: Effect::Write,
    };
    let response = recorder
        .tool(&tool, b"test", || async { Ok(vec![42]) })
        .await
        .unwrap();
    let tape = recorder.finish().unwrap();
    let capture_ms = elapsed(start);
    assert_eq!(tape.events().len(), n.div_ceil(250) + 1);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("transfer");
    let start = Instant::now();
    let id = tape.save(&path).unwrap();
    let save_ms = elapsed(start);
    drop(tape);
    drop(model);
    let bytes = std::fs::metadata(path.join("objects.pack")).unwrap().len()
        + std::fs::metadata(path.join("context.lock")).unwrap().len();
    let start = Instant::now();
    let copy = Transcript::open(&path, &id).unwrap();
    let open_ms = elapsed(start);
    let start = Instant::now();
    let replay = copy.replay().unwrap();
    assert_eq!(route(&replay.adapter("mock-s1"), &items).await, expected);
    assert_eq!(replay.tool(&tool, b"test").unwrap(), response);
    replay.finish().unwrap();
    println!(
        "{}",
        json!({"items":n,"id":id,"digest":digest,"bytes":bytes,"normal_ms":normal_ms,
    "capture_ms":capture_ms,"save_ms":save_ms,"open_ms":open_ms,"replay_ms":elapsed(start)})
    );
}
