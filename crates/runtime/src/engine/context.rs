use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use elench_core::{ContextLock, EdgeKind, EvidenceGraph, GraphError, NodeId, NodeKind};
use elench_solver::{TokenBudget, solve};

use super::{Engine, EngineError, active_rules, estimate_tokens, timestamp_of};
use crate::oracle::{System1Oracle, System2Oracle};
use crate::retrieval::CandidateRetriever;

// The solver rounds a weight to this step. A smaller difference has no effect.
const WEIGHT_STEP: f64 = 0.0001;

use crate::retrieval::Scored;
pub(super) use crate::selection::RuleBound;
use crate::selection::{ModelSelection, Policy, Ranking, Request, Selection, Source};

pub(super) struct LockRequest<'a> {
    pub graph: &'a EvidenceGraph,
    /// Routes the rules.
    pub compact_state: &'a str,
    /// Retrieves the facts and the derived memories.
    pub query: &'a str,
    pub max_tokens: Option<usize>,
    pub now: i64,
    pub bound: RuleBound,
    /// Rules that are not candidates: the leave-out run of the rule bandit.
    pub without: &'a [NodeId],
}

impl<S1, S2, R> Engine<S1, S2, R>
where
    S1: System1Oracle,
    S2: System2Oracle,
    R: CandidateRetriever,
{
    /// Solves the context for one state of the agent. It changes nothing.
    ///
    /// `compact_state` routes the rules. `query` retrieves the facts and the derived
    /// memories. `max_tokens` is a hard limit on the token cost of the context.
    ///
    /// - A rule has the weight `lcb * routing probability`.
    /// - A fact or a derived memory has the weight `relevance * trust * recency`. The
    ///   trust of a derived memory is the lowest trust of the facts that it depends on.
    /// - The dependencies of a candidate are candidates too, with weight 0, because the
    ///   solver selects a derived memory only together with its dependencies.
    pub async fn build_context_lock(
        &self,
        compact_state: &str,
        query: &str,
        max_tokens: Option<usize>,
        now: i64,
    ) -> Result<ContextLock, EngineError> {
        self.solve_lock(LockRequest {
            graph: &self.graph,
            compact_state,
            query,
            max_tokens,
            now,
            bound: RuleBound::Lower,
            without: &[],
        })
        .await
    }

    pub(super) async fn solve_lock(
        &self,
        request: LockRequest<'_>,
    ) -> Result<ContextLock, EngineError> {
        let (weights, costs) = self.prepare(&request, None).await?;
        let budget = request.max_tokens.map(|max_tokens| TokenBudget {
            max_tokens,
            costs: &costs,
        });
        Ok(solve(
            request.graph,
            self.store.head_generation()?.unwrap_or(0),
            &weights,
            budget,
        )?)
    }

    /// The derived memories that `query` finds and that a context leaves out, best first:
    /// each one is dirty, or a newer fact contradicts it or one of its sources.
    pub async fn stale_matches(&self, query: &str) -> Result<Vec<NodeId>, EngineError> {
        Ok(self.retrieve(&self.graph, query).await?.1)
    }

    /// The candidates of a context, and the stale derived memories that came before the
    /// last candidate. A stale one must not use a place of a current node.
    async fn retrieve(
        &self,
        graph: &EvidenceGraph,
        query: &str,
    ) -> Result<(Vec<Scored>, Vec<NodeId>), EngineError> {
        let top_k = self.config.context_top_k;
        let mut limit = top_k;
        loop {
            let found = self.retriever.top_k(graph, query, limit).await?;
            let is_last = found.len() < limit;
            let (current, stale) = split_stale(graph, found, top_k)?;
            if is_last || current.len() == top_k {
                return Ok((current, stale));
            }
            limit = limit.saturating_mul(2);
        }
    }

    fn policy(&self) -> Policy {
        let cfg = &self.config;
        Policy {
            context_top_k: cfg.context_top_k,
            recency_half_life: cfg.recency_half_life,
            ucb_beta: cfg.ucb_beta,
            rule_routing_threshold: cfg.rule_routing_threshold,
            conflict_recency_margin: cfg.conflict_recency_margin,
        }
    }

    async fn prepare(
        &self,
        request: &LockRequest<'_>,
        log: Option<&mut Ranking>,
    ) -> Result<Inputs, EngineError> {
        let graph = request.graph;
        let pool = Pool::new(graph, request.without);
        let texts: Vec<_> = pool.rules.iter().map(|r| r.text.clone()).collect();
        let routing = self
            .system1
            .route_rules(request.compact_state, &texts)
            .await?;
        let (found, _) = self.retrieve(graph, request.query).await?;
        Ok(self
            .policy()
            .assemble(request, pool, &routing, &found, log)?)
    }

    /// Freeze both inputs and the exact text that the runner receives.
    pub async fn trace_context(&self, query: Request) -> Result<Selection, EngineError> {
        let selection = self.trace_on(&self.graph, query).await?;
        if self.store.head_generation()? != self.head {
            return Err(elench_store::StoreError::StaleRevision.into());
        }
        Ok(selection)
    }

    pub(super) async fn trace_on(
        &self,
        graph: &EvidenceGraph,
        query: Request,
    ) -> Result<Selection, EngineError> {
        let mut ranking = Ranking::default();
        let request = query.borrow(graph);
        let (weights, costs) = self.prepare(&request, Some(&mut ranking)).await?;
        if ranking.routes.len() != ranking.rules.len()
            || ranking.routes.iter().any(|p| !(0.0..=1.0).contains(p))
        {
            return Err(crate::oracle::OracleError::InvalidAnswer(
                "invalid rule routing vector".into(),
            )
            .into());
        }
        let budget = query.max_tokens.map(|max_tokens| TokenBudget {
            max_tokens,
            costs: &costs,
        });
        let decision =
            elench_solver::solve_traced(graph, self.head.unwrap_or_default(), &weights, budget)?;
        let render = super::run::render(graph, &decision.lock);
        Ok(Selection {
            source: Source::Model(Box::new(ModelSelection {
                request: query,
                policy: self.policy(),
                router: self.system1.version().into(),
                bm25: self.retriever.bm25_policy(),
                ranking,
            })),
            graph: graph.snapshot(),
            decision,
            render,
        })
    }
}

type Inputs = (BTreeMap<NodeId, f64>, BTreeMap<NodeId, usize>);

impl Request {
    fn borrow<'a>(&'a self, graph: &'a EvidenceGraph) -> LockRequest<'a> {
        LockRequest {
            graph,
            query: &self.query,
            compact_state: &self.compact_state,
            max_tokens: self.max_tokens,
            now: self.now,
            bound: self.bound,
            without: &self.without,
        }
    }
}

struct Pool {
    rules: Vec<super::ActiveRule>,
    total_trials: u32,
}

impl Pool {
    fn new(graph: &EvidenceGraph, without: &[NodeId]) -> Self {
        let mut rules = active_rules(graph);
        let total_trials = rules
            .iter()
            .fold(0u32, |n, rule| n.saturating_add(rule.stats.trials));
        rules.retain(|rule| !without.contains(&rule.id));
        Self {
            rules,
            total_trials,
        }
    }
}

impl Policy {
    fn assemble(
        &self,
        request: &LockRequest<'_>,
        pool: Pool,
        routing: &[f64],
        found: &[Scored],
        mut log: Option<&mut Ranking>,
    ) -> Result<Inputs, GraphError> {
        let graph = request.graph;
        let Pool {
            rules,
            total_trials,
        } = pool;
        let mut weights = BTreeMap::new();
        let mut costs = BTreeMap::new();
        if let Some(r) = log.as_deref_mut() {
            r.total_trials = total_trials;
            r.rules = rules.iter().map(|rule| rule.id).collect();
            r.routes = routing.to_vec();
            r.hits = found.to_vec();
        }
        for (rule, &probability) in rules.iter().zip(routing) {
            let weight = if probability < self.rule_routing_threshold {
                0.0
            } else {
                let value = match request.bound {
                    RuleBound::Lower => rule.stats.lcb(total_trials, self.ucb_beta),
                    RuleBound::Upper => rule.stats.ucb(total_trials, self.ucb_beta),
                };
                value.clamp(0.0, 1.0) * probability
            };
            weights.insert(rule.id, weight);
            costs.insert(rule.id, rule.token_cost);
        }

        let best_score = found.first().map_or(1.0, |best| best.score);
        let mut pending = Vec::new();
        for scored in found {
            let trust = trust_of(graph, scored.id)?;
            let recency = self.recency(graph, scored.id, request.now);
            if let Some(r) = log.as_deref_mut() {
                r.trust_and_recency.push((scored.id, trust, recency));
            }
            weights.insert(scored.id, scored.score / best_score * trust * recency);
            pending.push(scored.id);
        }
        while let Some(id) = pending.pop() {
            for dependency in graph.citations(id)? {
                if let Entry::Vacant(entry) = weights.entry(dependency) {
                    entry.insert(0.0);
                    if let Some(r) = log.as_deref_mut() {
                        r.expanded.push(dependency);
                    }
                    pending.push(dependency);
                }
            }
        }

        if let Some(r) = log.as_deref_mut() {
            r.before_preference = weights.iter().map(|(&id, w)| (id, w.to_bits())).collect();
        }
        self.prefer_newer_in_conflicts(graph, &mut weights, log.as_deref_mut());
        if request.max_tokens.is_some() || log.is_some() {
            for &id in weights.keys() {
                let text = &graph.get(id).ok_or(GraphError::UnknownNode(id))?.text;
                costs.entry(id).or_insert_with(|| estimate_tokens(text));
            }
        }
        if let Some(r) = log {
            r.costs = costs.iter().map(|(&id, &cost)| (id, cost)).collect();
        }
        Ok((weights, costs))
    }

    /// For two facts that contradict, the solver keeps the fact with the higher weight.
    /// If the two weights are close, the newer fact must be that fact: the old value of
    /// a fact is often as relevant to a query as the new value. A newer fact with less
    /// trust gets no such help.
    fn prefer_newer_in_conflicts(
        &self,
        graph: &EvidenceGraph,
        weights: &mut BTreeMap<NodeId, f64>,
        mut log: Option<&mut Ranking>,
    ) {
        // The time of a derived memory is its build time, so only facts are compared.
        let time_and_trust = |id: NodeId| match graph.get(id).map(|node| &node.kind) {
            Some(&NodeKind::SourceFact {
                timestamp, trust, ..
            }) => Some((timestamp, trust)),
            _ => None,
        };
        // Only the edges of the candidates, in a fixed order.
        let conflicts: BTreeSet<_> = weights
            .keys()
            .filter_map(|&id| graph.edges_of(id).ok())
            .flatten()
            .collect();
        for (a, b, kind) in conflicts {
            let (Some(of_a), Some(of_b)) = (time_and_trust(a), time_and_trust(b)) else {
                continue;
            };
            if kind != EdgeKind::Contradicts || of_a.0 == of_b.0 {
                continue;
            }
            let ((newer, new_trust), (older, old_trust)) = if of_a.0 > of_b.0 {
                ((a, of_a.1), (b, of_b.1))
            } else {
                ((b, of_b.1), (a, of_a.1))
            };
            if new_trust < old_trust {
                continue;
            }
            let (Some(&new_weight), Some(&old_weight)) = (weights.get(&newer), weights.get(&older))
            else {
                continue;
            };
            let close = old_weight - new_weight <= self.conflict_recency_margin;
            if new_weight > 0.0 && old_weight >= new_weight && close {
                if let Some(r) = log.as_deref_mut() {
                    r.preferences.push((newer, older));
                }
                weights.insert(newer, old_weight);
                // The older fact must be lower by one step of the solver or more.
                weights.insert(older, new_weight.min(old_weight - WEIGHT_STEP).max(0.0));
            }
        }
    }

    /// 1 for a new node, one half after one half-life.
    fn recency(&self, graph: &EvidenceGraph, id: NodeId, now: i64) -> f64 {
        let (Some(half_life), Some(timestamp)) = (self.recency_half_life, timestamp_of(graph, id))
        else {
            return 1.0;
        };
        let age = now.saturating_sub(timestamp).max(0);
        0.5_f64.powf(seconds(age) / seconds(half_life.max(1)))
    }
}

/// The first `top_k` current nodes, and the stale nodes before the last one of them.
fn split_stale(
    graph: &EvidenceGraph,
    found: Vec<Scored>,
    top_k: usize,
) -> Result<(Vec<Scored>, Vec<NodeId>), GraphError> {
    let mut current = Vec::new();
    let mut stale = Vec::new();
    for scored in found {
        if current.len() == top_k {
            break;
        }
        if is_stale(graph, scored.id)? {
            stale.push(scored.id);
        } else {
            current.push(scored);
        }
    }
    Ok((current, stale))
}

/// A derived memory that is dirty, or that a newer fact contradicts, directly or through
/// one of its sources. A fact in its manifest is no reason: the memory was built with it.
/// A fact with less trust than the memory is no reason too.
fn is_stale(graph: &EvidenceGraph, id: NodeId) -> Result<bool, GraphError> {
    Ok(stale_reason(graph, id)?.is_some())
}

/// Why `is_stale` is true: the dirty memory or the fact that contradicts.
pub(crate) fn stale_reason(
    graph: &EvidenceGraph,
    id: NodeId,
) -> Result<Option<NodeId>, GraphError> {
    let mut seen = BTreeSet::from([id]);
    let mut pending = vec![id];
    while let Some(id) = pending.pop() {
        let Some(NodeKind::DerivedMemory { timestamp, dirty }) =
            graph.get(id).map(|node| &node.kind)
        else {
            continue;
        };
        if *dirty {
            return Ok(Some(id));
        }
        let manifest = graph.manifest(id)?;
        for (from, to, kind) in graph.edges_of(id)? {
            let other = if from == id { to } else { from };
            let newer_fact_trust = match graph.get(other).map(|node| &node.kind) {
                Some(NodeKind::SourceFact {
                    timestamp: time,
                    trust,
                    ..
                }) if time >= timestamp => Some(*trust),
                _ => None,
            };
            if kind == EdgeKind::Contradicts
                && let Some(trust) = newer_fact_trust
                && !graph.is_superseded(other)?
                && !manifest.contains(&other)
                && trust >= trust_of(graph, id)?
            {
                return Ok(Some(other));
            }
        }
        pending.extend(manifest.into_iter().filter(|&source| seen.insert(source)));
    }
    Ok(None)
}

/// The lowest trust of the node and of all facts that it depends on, through all levels.
/// A conclusion from a doubtful source must not have more trust than the source. This
/// includes a source that the conclusion read and did not cite.
fn trust_of(graph: &EvidenceGraph, id: NodeId) -> Result<f64, GraphError> {
    let mut trust = 1.0_f64;
    let mut seen = BTreeSet::from([id]);
    let mut pending = vec![id];
    while let Some(id) = pending.pop() {
        if let Some(NodeKind::SourceFact { trust: own, .. }) = graph.get(id).map(|node| &node.kind)
        {
            trust = trust.min(*own);
        }
        for dependency in graph.manifest(id)? {
            if seen.insert(dependency) {
                pending.push(dependency);
            }
        }
    }
    Ok(trust)
}

#[allow(
    clippy::cast_precision_loss,
    reason = "an age in seconds is far below 2^52"
)]
fn seconds(value: i64) -> f64 {
    value as f64
}

impl ModelSelection {
    /// Replay recorded routing. Only the full request repeats retrieval.
    pub(crate) fn rerank(
        &self,
        graph: &EvidenceGraph,
        full: bool,
    ) -> Result<Inputs, crate::local::LocalError> {
        use crate::local::LocalError::Invalid;
        let request = self.request.borrow(graph);
        let hits;
        let found = if full {
            let bm25 = self.bm25.ok_or(Invalid("unsupported retrieval rebuild"))?;
            let top_k = self.policy.context_top_k;
            // Version 0.4.0 and earlier gave places to stale nodes.
            let mut has_stale = false;
            for hit in &self.ranking.hits {
                has_stale |= is_stale(graph, hit.id)?;
            }
            hits = if has_stale {
                bm25.rank(graph, &self.request.query, top_k)
            } else {
                let all = bm25.rank(graph, &self.request.query, usize::MAX);
                split_stale(graph, all, top_k)?.0
            };
            &hits
        } else {
            &self.ranking.hits
        };
        let pool = Pool::new(graph, &self.request.without);
        if pool.rules.len() != self.ranking.routes.len()
            || self.ranking.routes.iter().any(|p| !(0.0..=1.0).contains(p))
            || found.iter().any(|s| !s.score.is_finite() || s.score <= 0.0)
        {
            return Err(Invalid("invalid ranking"));
        }
        let mut log = Ranking::default();
        let inputs =
            self.policy
                .assemble(&request, pool, &self.ranking.routes, found, Some(&mut log))?;
        if log != self.ranking {
            return Err(Invalid("ranking mismatch"));
        }
        Ok(inputs)
    }
}
