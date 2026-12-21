use super::{Offline, Recorded, Result, Role, encode};
use crate::{
    Decoding, Dependency, EdgeClassification, EmbeddingOracle, RecomputedDerived, RejectedEdits,
    RuleEdit, RuleView, RunStep, System1Oracle, System2Oracle, TaskResult, TaskRunner, Trajectory,
};

// A tuple fixes the field order and preserves duplicate batch entries and float bits.
macro_rules! adapters {
    ($interface:ident,$role:ident, $( $name:ident ($($key:ident : $ty:ty),+) -> $ret:ty; )+) => {
        impl<T:$interface> $interface for Recorded<'_,T>{
            fn version(&self)->&str{self.inner.version()}
            $(async fn $name(&self,$($key:$ty),+)->Result<$ret>{
                self.recorder.call(Role::$role,stringify!($name),self.inner.version(),
                    encode(&($($key,)+))?,async {self.inner.$name($($key),+).await}).await
            })+
        }
        impl $interface for Offline<'_>{
            fn version(&self)->&str{self.version}
            $(async fn $name(&self,$($key:$ty),+)->Result<$ret>{
                self.replay.get(Role::$role,stringify!($name),self.version,&encode(&($($key,)+))?)
            })+
        }
    }
}

adapters!(System1Oracle,System1,
    classify_edges(fact:&str,candidates:&[String])->Vec<EdgeClassification>;
    semantic_equivalent(old:&str,new:&str)->f64;
    route_rules(state:&str,rules:&[String])->Vec<f64>;
    score_steps(goal:&str,steps:&[String])->Vec<f64>;
);
adapters!(System2Oracle,System2,
    recompute_derived(context:&str,old:&str,deps:&[Dependency])->RecomputedDerived;
    recompute_from_reads(context:&str,old:&str,used:&[Dependency],only_read:&[Dependency])->RecomputedDerived;
    execute_task(prompt:&str,query:&str,decoding:Decoding)->TaskResult;
    curate_rules(evidence:&str,rules:&[RuleView],rejected:&[RejectedEdits])->Vec<RuleEdit>;
);
adapters!(EmbeddingOracle,Embedding,
    embed(texts:&[String])->Vec<Vec<f32>>;
);
adapters!(TaskRunner,Runner,
    run(context:&str,task:&str,decoding:Decoding,prefix:&[RunStep])->Trajectory;
);

use crate::{Bm25Retriever, CandidateRetriever, Scored};
use elench_core::EvidenceGraph;

fn lookup(graph: &EvidenceGraph, query: &str, k: usize) -> Result<Vec<u8>> {
    let id = elench_store::bundle::digest(&encode(&graph.snapshot())?);
    encode(&(id, query, k))
}

impl<R: CandidateRetriever> CandidateRetriever for Recorded<'_, R> {
    fn bm25_policy(&self) -> Option<Bm25Retriever> {
        self.inner.bm25_policy()
    }
    async fn top_k(&self, graph: &EvidenceGraph, query: &str, k: usize) -> Result<Vec<Scored>> {
        self.recorder
            .call(
                Role::Retrieval,
                "top_k",
                "ranked-hits-v1",
                lookup(graph, query, k)?,
                async { self.inner.top_k(graph, query, k).await },
            )
            .await
    }
}
impl CandidateRetriever for Offline<'_> {
    async fn top_k(&self, graph: &EvidenceGraph, query: &str, k: usize) -> Result<Vec<Scored>> {
        self.replay.get(
            Role::Retrieval,
            "top_k",
            "ranked-hits-v1",
            &lookup(graph, query, k)?,
        )
    }
}
