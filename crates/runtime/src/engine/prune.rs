use elench_core::NodeId;

use super::{Engine, EngineError, active_rules};
use crate::oracle::{System1Oracle, System2Oracle};
use crate::retrieval::CandidateRetriever;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PruneReport {
    /// The retired rules, the lowest LCB first.
    pub retired: Vec<NodeId>,
    /// `None` if no rule was retired: then nothing is written.
    pub generation: Option<u64>,
}

impl<S1, S2, R> Engine<S1, S2, R>
where
    S1: System1Oracle,
    S2: System2Oracle,
    R: CandidateRetriever,
{
    /// Retires the active rules with the lowest LCB, `max_rules` at most.
    ///
    /// The RACE paper removes the group of rules with the lowest final LCB from a
    /// playbook after the training, and calls the LCB a coarse guide for that. The two
    /// limits below are not from the paper:
    ///
    /// - A rule with fewer than `min_trials` trials stays: its LCB is low only because
    ///   it was not measured.
    /// - A rule with a mean at or above the neutral reward stays. A neutral mean is no
    ///   evidence against a rule: it is also the result when each run failed.
    pub fn retire_lowest_lcb_rules(
        &mut self,
        max_rules: usize,
        min_trials: u32,
        now: i64,
    ) -> Result<PruneReport, EngineError> {
        let rules = active_rules(&self.graph);
        let total_trials: u32 = rules.iter().map(|rule| rule.stats.trials).sum();
        let mut candidates: Vec<(f64, NodeId)> = rules
            .iter()
            .filter(|rule| rule.stats.trials >= min_trials)
            .filter(|rule| rule.stats.mean < elench_core::NEUTRAL_REWARD)
            .map(|rule| (rule.stats.lcb(total_trials, self.config.ucb_beta), rule.id))
            .collect();
        candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let retired: Vec<NodeId> = candidates
            .into_iter()
            .take(max_rules)
            .map(|(_, id)| id)
            .collect();

        if retired.is_empty() {
            return Ok(PruneReport {
                retired,
                generation: None,
            });
        }
        let mut next = self.graph.clone();
        for &rule in &retired {
            next.retire_rule(rule)?;
        }
        let generation = Some(self.commit(next, now)?);
        Ok(PruneReport {
            retired,
            generation,
        })
    }
}
