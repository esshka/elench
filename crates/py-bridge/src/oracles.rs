//! One type for each oracle role, so that one engine type serves the HTTP clients and
//! the mocks.

use elench_runtime::mock::{MockSystem1, MockSystem2};
use elench_runtime::{
    Cached, Decoding, Dependency, EdgeClassification, OpenAiCompatClient, OpenAiSystem1Client,
    OracleError, RecomputedDerived, RejectedEdits, RuleEdit, RuleView, System1Oracle,
    System2Oracle, TaskResult, TypeSafeJevClient,
};

pub enum AnySystem1 {
    Jev(Cached<TypeSafeJevClient>),
    OpenAi(Cached<OpenAiSystem1Client>),
    Mock(MockSystem1),
}

pub enum AnySystem2 {
    Http(Cached<OpenAiCompatClient>),
    Mock(MockSystem2),
}

impl System1Oracle for AnySystem1 {
    fn version(&self) -> &str {
        match self {
            Self::Jev(oracle) => oracle.version(),
            Self::OpenAi(oracle) => oracle.version(),
            Self::Mock(oracle) => oracle.version(),
        }
    }

    async fn classify_edges(
        &self,
        new_fact: &str,
        candidates: &[String],
    ) -> Result<Vec<EdgeClassification>, OracleError> {
        match self {
            Self::Jev(oracle) => oracle.classify_edges(new_fact, candidates).await,
            Self::OpenAi(oracle) => oracle.classify_edges(new_fact, candidates).await,
            Self::Mock(oracle) => oracle.classify_edges(new_fact, candidates).await,
        }
    }

    async fn semantic_equivalent(
        &self,
        old_text: &str,
        new_text: &str,
    ) -> Result<f64, OracleError> {
        match self {
            Self::Jev(oracle) => oracle.semantic_equivalent(old_text, new_text).await,
            Self::OpenAi(oracle) => oracle.semantic_equivalent(old_text, new_text).await,
            Self::Mock(oracle) => oracle.semantic_equivalent(old_text, new_text).await,
        }
    }

    async fn route_rules(
        &self,
        compact_state: &str,
        rule_texts: &[String],
    ) -> Result<Vec<f64>, OracleError> {
        match self {
            Self::Jev(oracle) => oracle.route_rules(compact_state, rule_texts).await,
            Self::OpenAi(oracle) => oracle.route_rules(compact_state, rule_texts).await,
            Self::Mock(oracle) => oracle.route_rules(compact_state, rule_texts).await,
        }
    }

    async fn score_steps(&self, goal: &str, steps: &[String]) -> Result<Vec<f64>, OracleError> {
        match self {
            Self::Jev(oracle) => oracle.score_steps(goal, steps).await,
            Self::OpenAi(oracle) => oracle.score_steps(goal, steps).await,
            Self::Mock(oracle) => oracle.score_steps(goal, steps).await,
        }
    }
}

impl System2Oracle for AnySystem2 {
    fn version(&self) -> &str {
        match self {
            Self::Http(oracle) => oracle.version(),
            Self::Mock(oracle) => oracle.version(),
        }
    }

    async fn recompute_from_reads(
        &self,
        context: &str,
        old_derived: &str,
        used: &[Dependency],
        only_read: &[Dependency],
    ) -> Result<RecomputedDerived, OracleError> {
        match self {
            Self::Http(oracle) => {
                oracle
                    .recompute_from_reads(context, old_derived, used, only_read)
                    .await
            }
            Self::Mock(oracle) => {
                oracle
                    .recompute_from_reads(context, old_derived, used, only_read)
                    .await
            }
        }
    }

    async fn recompute_derived(
        &self,
        context: &str,
        old_derived: &str,
        updated_deps: &[Dependency],
    ) -> Result<RecomputedDerived, OracleError> {
        match self {
            Self::Http(oracle) => {
                oracle
                    .recompute_derived(context, old_derived, updated_deps)
                    .await
            }
            Self::Mock(oracle) => {
                oracle
                    .recompute_derived(context, old_derived, updated_deps)
                    .await
            }
        }
    }

    async fn execute_task(
        &self,
        context_prompt: &str,
        query: &str,
        decoding: Decoding,
    ) -> Result<TaskResult, OracleError> {
        match self {
            Self::Http(oracle) => oracle.execute_task(context_prompt, query, decoding).await,
            Self::Mock(oracle) => oracle.execute_task(context_prompt, query, decoding).await,
        }
    }

    async fn curate_rules(
        &self,
        evidence: &str,
        rules: &[RuleView],
        rejected: &[RejectedEdits],
    ) -> Result<Vec<RuleEdit>, OracleError> {
        match self {
            Self::Http(oracle) => oracle.curate_rules(evidence, rules, rejected).await,
            Self::Mock(oracle) => oracle.curate_rules(evidence, rules, rejected).await,
        }
    }
}
