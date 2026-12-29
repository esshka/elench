//! The async engine of Elench: oracle clients, the answer cache, and the workflows that
//! change the evidence graph.

mod cache;
mod engine;
mod http;
mod jev;
mod llm;
pub mod local;
pub mod mock;
pub mod observe;
mod oracle;
pub mod redact;
pub mod replay;
pub mod report;
mod retrieval;
mod runner;
pub mod selection;

pub use cache::{Cached, CachedRunner};
pub use engine::{
    EditOutcome, Engine, EngineConfig, EngineError, EvalTask, Evaluator, EvolutionReceipt,
    EvolveReport, IngestBatchReport, IngestReport, IngestedFact, NewFact, Probe, PruneReport,
    RecomputeReceipt, RecomputeReport, RuleVersions, TaskRun, Trial,
};
pub use jev::{JevConfig, TypeSafeJevClient};
pub use llm::{LlmConfig, LlmUsage, OpenAiCompatClient, OpenAiSystem1Client};
pub use local::LocalEngine;
pub use oracle::{
    Decoding, Dependency, EdgeClass, EdgeClassification, OracleError, RecomputedDerived,
    RejectedEdits, RuleEdit, RuleView, System1Oracle, System2Oracle, TaskResult,
};
pub use retrieval::{
    AnyRetriever, Bm25Retriever, CandidateRetriever, EmbedConfig, EmbeddingOracle, HybridRetriever,
    OpenAiEmbeddingClient, Scored,
};
pub use runner::{RunStep, TaskRunner, Trajectory};
