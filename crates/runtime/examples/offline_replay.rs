//! Save a task receipt and repeat it in a different process with no source store.
use elench_runtime::{
    Bm25Retriever, Cached, Engine, EngineConfig, EvalTask,
    mock::{MockSystem1, MockSystem2},
    replay::Receipt,
};
use elench_store::Store;
use std::{env, path::Path, sync::Arc};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("capture") if args.len() == 3 => {
            let source = tempfile::tempdir()?;
            let store = Arc::new(Store::open(source.path().join("source.redb"))?);
            let mut engine = Engine::open(
                store.clone(),
                Cached::new(MockSystem1::default(), store.clone()),
                Cached::new(
                    MockSystem2::default().task(|context, _, _| elench_runtime::TaskResult {
                        steps: vec!["Read the stored fee.".into()],
                        answer: context.to_owned(),
                    }),
                    store,
                ),
                Bm25Retriever::default(),
                EngineConfig::default(),
            )?;
            engine
                .ingest_fact("The order fee is 5 EUR.", "orders", 1, 1., 1)
                .await?;
            let task = EvalTask {
                query: "order fee".into(),
                ..EvalTask::default()
            };
            let execution = engine
                .run_with_receipt(&task, None, 2, Path::new(&args[2]))
                .await?;
            execution.outcome?;
            println!("{}", execution.id);
        }
        Some("replay") if args.len() == 4 => {
            let execution = Receipt::replay(&args[2], &args[3]).await?;
            println!("{}", execution.outcome?.answer);
        }
        _ => return Err("use capture NEW_DIRECTORY or replay DIRECTORY RECEIPT_ID".into()),
    }
    Ok(())
}
