use std::io;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use elench_mcp::config::{self, Config, ConfigError, Oracles, Retrieval, System1};
use elench_mcp::{McpServer, open_store};
use elench_runtime::mock::{MockEmbedder, MockSystem1, MockSystem2};
use elench_runtime::{
    AnyRetriever, Bm25Retriever, Cached, Engine, HybridRetriever, OpenAiCompatClient,
    OpenAiEmbeddingClient, OpenAiSystem1Client, System1Oracle, System2Oracle, TypeSafeJevClient,
};
use elench_store::Store;

fn unix_seconds() -> i64 {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    i64::try_from(seconds).unwrap_or(i64::MAX)
}

// Stdout has the JSON-RPC answers only. Each other text goes to stderr.
fn serve<S1: System1Oracle, S2: System2Oracle>(
    store: Arc<Store>,
    cache: Option<Arc<Store>>,
    system1: S1,
    system2: S2,
    retriever: AnyRetriever,
    config: Config,
) -> Result<(), String> {
    let embeddings = retriever
        .embedder_version()
        .map(|version| format!(", embeddings {version}"));
    let description = format!(
        "store {}, System 1 {}, System 2 {}{}",
        config.store.display(),
        system1.version(),
        system2.version(),
        embeddings.unwrap_or_default()
    );
    let engine = Engine::open(store, system1, system2, retriever, config.engine)
        .map_err(|error| format!("cannot load the store: {error}"))?;
    let mut server = McpServer::new(engine, cache, unix_seconds).map_err(|e| e.to_string())?;
    eprintln!("elench-mcp: ready ({description})");
    server
        .serve(io::stdin().lock(), io::stdout().lock())
        .map_err(|error| error.to_string())
}

/// `answers` is the store for the answers of the embedding model.
fn retriever(retrieval: Retrieval, answers: &Arc<Store>) -> Result<AnyRetriever, String> {
    Ok(match retrieval {
        Retrieval::Bm25 => AnyRetriever::Bm25(Bm25Retriever::default()),
        Retrieval::MockHybrid => AnyRetriever::Mock(HybridRetriever::new(MockEmbedder::default())),
        Retrieval::Hybrid {
            embed,
            min_cosine,
            rrf_k,
        } => {
            let embedder = OpenAiEmbeddingClient::new(embed).map_err(|error| error.to_string())?;
            let mut retriever = HybridRetriever::new(Cached::new(embedder, Arc::clone(answers)));
            retriever.min_cosine = min_cosine.unwrap_or(retriever.min_cosine);
            retriever.rrf_k = rrf_k.unwrap_or(retriever.rrf_k);
            AnyRetriever::Hybrid(retriever)
        }
    })
}

fn run() -> Result<(), String> {
    let mut config = config::parse(std::env::args().skip(1), |name| std::env::var(name).ok())
        .map_err(|error| error.to_string())?;
    if matches!(config.oracles, Oracles::Local | Oracles::StrictLocal) {
        let mut server = elench_mcp::LocalServer::open_with_mode(
            &config.store,
            matches!(config.oracles, Oracles::StrictLocal),
        )?;
        eprintln!(
            "elench-mcp: ready (local, store {})",
            config.store.display()
        );
        return server
            .serve(io::stdin().lock(), io::stdout().lock())
            .map_err(|e| e.to_string());
    }
    let store = open_store(&config.store)?;
    let retrieval = std::mem::replace(&mut config.retrieval, Retrieval::Bm25);
    match std::mem::replace(&mut config.oracles, Oracles::Mock) {
        Oracles::Local | Oracles::StrictLocal => unreachable!(),
        Oracles::Mock => {
            let retriever = retriever(retrieval, &store)?;
            let (system1, system2) = (MockSystem1::default(), MockSystem2::default());
            serve(store, None, system1, system2, retriever, config)
        }
        Oracles::Http { system1, llm } => {
            let cache = config.cache.as_deref().map(open_store).transpose()?;
            let answers = cache.clone().unwrap_or_else(|| Arc::clone(&store));
            let retriever = retriever(retrieval, &answers)?;
            let llm = OpenAiCompatClient::new(llm).map_err(|error| error.to_string())?;
            let llm = Cached::new(llm, Arc::clone(&answers));
            match system1 {
                System1::Jev(jev) => {
                    let jev = TypeSafeJevClient::new(jev).map_err(|error| error.to_string())?;
                    let jev = Cached::new(jev, answers);
                    serve(store, cache, jev, llm, retriever, config)
                }
                System1::OpenAi(client) => {
                    let client =
                        OpenAiSystem1Client::new(client).map_err(|error| error.to_string())?;
                    let client = Cached::new(client, answers);
                    serve(store, cache, client, llm, retriever, config)
                }
            }
        }
    }
}

fn main() -> ExitCode {
    // The usage text is not an error, but stdout is for the protocol.
    let help = std::env::args().any(|argument| argument == "--help" || argument == "-h");
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) if help && message == ConfigError::Help.to_string() => {
            eprintln!("{message}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("elench-mcp: {message}");
            ExitCode::from(2)
        }
    }
}
