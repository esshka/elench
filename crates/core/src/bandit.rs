use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::id::NodeId;

/// Mean of a rule with no trials: the reward when a leave-out probe changes nothing.
pub const NEUTRAL_REWARD: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RuleStats {
    pub trials: u32,
    pub mean: f64,
}

impl Default for RuleStats {
    fn default() -> Self {
        Self {
            trials: 0,
            mean: NEUTRAL_REWARD,
        }
    }
}

/// How a new reward changes the mean of a rule.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum RewardEstimator {
    #[default]
    SampleMean,
    /// Exponential moving average: `mean = (1 - alpha) * mean + alpha * reward`. The
    /// first reward of a rule sets the mean: the neutral start value is not a reward.
    Ema { alpha: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Error)]
pub enum BanditError {
    #[error("reward {0} is not in [0, 1]")]
    InvalidReward(f64),
    #[error("EMA alpha {0} is not in (0, 1]")]
    InvalidAlpha(f64),
}

/// Reward of a leave-out probe: `v_pre` is the score with the rule, `v_sub` the score without it.
#[must_use]
pub fn leave_out_reward(v_pre: f64, v_sub: f64) -> f64 {
    (0.5 + 0.5 * (v_pre - v_sub)).clamp(0.0, 1.0)
}

impl RuleStats {
    pub fn record(self, reward: f64, estimator: RewardEstimator) -> Result<Self, BanditError> {
        // `contains` is false for NaN, so NaN is rejected too.
        if !(0.0..=1.0).contains(&reward) {
            return Err(BanditError::InvalidReward(reward));
        }
        let trials = self.trials + 1;
        // The sample mean is the same update with a step of `1 / trials`.
        let step = match estimator {
            RewardEstimator::SampleMean => 1.0 / f64::from(trials),
            RewardEstimator::Ema { alpha } => {
                if alpha.is_nan() || alpha <= 0.0 || alpha > 1.0 {
                    return Err(BanditError::InvalidAlpha(alpha));
                }
                if self.trials == 0 { 1.0 } else { alpha }
            }
        };
        Ok(Self {
            trials,
            mean: (1.0 - step) * self.mean + step * reward,
        })
    }

    /// `total_trials` is the sum of trials over all rules in the pool.
    #[must_use]
    pub fn ucb(self, total_trials: u32, beta: f64) -> f64 {
        self.mean + self.bonus(total_trials, beta)
    }

    #[must_use]
    pub fn lcb(self, total_trials: u32, beta: f64) -> f64 {
        self.mean - self.bonus(total_trials, beta)
    }

    fn bonus(self, total_trials: u32, beta: f64) -> f64 {
        let trials = f64::from(self.trials.max(1));
        beta * ((f64::from(total_trials) + 1.0).ln() / trials).sqrt()
    }
}

/// The number of rules in one leave-out probe: `max(1, floor(sqrt(rules)))`, as in RACE.
#[must_use]
pub fn probe_group_size(rules: usize) -> usize {
    rules.isqrt().max(1)
}

/// The rules to probe next, as one group: `count` rules of the pool, or all rules if the
/// pool is smaller. A rule with no trial comes first, then the highest UCB, and on a
/// tie the smallest id. The ids are sorted.
///
/// `total_trials` is the sum of the trials of all rules of the playbook. The pool can be
/// a part of the playbook.
#[must_use]
pub fn select_ucb(
    pool: &BTreeMap<NodeId, RuleStats>,
    total_trials: u32,
    beta: f64,
    count: usize,
) -> Vec<NodeId> {
    let mut ranked: Vec<(bool, f64, NodeId)> = pool
        .iter()
        .map(|(&id, stats)| (stats.trials > 0, stats.ucb(total_trials, beta), id))
        .collect();
    ranked.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)).then(a.2.cmp(&b.2)));
    let mut group: Vec<NodeId> = ranked
        .into_iter()
        .take(count)
        .map(|(_, _, id)| id)
        .collect();
    group.sort_unstable();
    group
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f64 = 1e-12;
    const SAMPLE: RewardEstimator = RewardEstimator::SampleMean;

    fn id(byte: u8) -> NodeId {
        NodeId::from_bytes([byte; 32])
    }

    fn stats(trials: u32, mean: f64) -> RuleStats {
        RuleStats { trials, mean }
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < EPS
    }

    fn record_all(rewards: &[f64], estimator: RewardEstimator) -> RuleStats {
        rewards.iter().fold(RuleStats::default(), |stats, &reward| {
            stats.record(reward, estimator).unwrap()
        })
    }

    #[test]
    fn leave_out_reward_is_neutral_when_the_rule_changes_nothing() {
        assert!(close(leave_out_reward(0.7, 0.7), NEUTRAL_REWARD));
    }

    #[test]
    fn leave_out_reward_obeys_the_formula() {
        assert!(close(leave_out_reward(0.8, 0.4), 0.7));
        assert!(close(leave_out_reward(0.4, 0.8), 0.3));
        assert!(close(leave_out_reward(1.0, 0.0), 1.0));
        assert!(close(leave_out_reward(0.0, 1.0), 0.0));
    }

    #[test]
    fn leave_out_reward_is_clipped() {
        assert!(close(leave_out_reward(3.0, 0.0), 1.0));
        assert!(close(leave_out_reward(0.0, 3.0), 0.0));
    }

    #[test]
    fn an_untried_rule_has_the_neutral_mean() {
        assert_eq!(RuleStats::default(), stats(0, NEUTRAL_REWARD));
    }

    #[test]
    fn the_default_estimator_is_the_sample_mean() {
        assert_eq!(RewardEstimator::default(), SAMPLE);
    }

    #[test]
    fn sample_mean_ignores_the_prior_after_the_first_trial() {
        let after = RuleStats::default().record(0.1, SAMPLE).unwrap();
        assert_eq!(after.trials, 1);
        assert!(close(after.mean, 0.1));
    }

    #[test]
    fn sample_mean_is_the_average_of_the_rewards() {
        let after = record_all(&[1.0, 0.5, 0.0, 1.0], SAMPLE);
        assert_eq!(after.trials, 4);
        assert!(close(after.mean, 0.625));
    }

    #[test]
    fn ema_takes_the_first_reward_and_then_moves_the_mean_by_alpha() {
        let ema = RewardEstimator::Ema { alpha: 0.2 };
        let first = RuleStats::default().record(1.0, ema).unwrap();
        assert!(close(first.mean, 1.0));

        let second = first.record(0.0, ema).unwrap();
        assert_eq!(second.trials, 2);
        assert!(close(second.mean, 0.8));
        assert!(close(second.record(0.0, ema).unwrap().mean, 0.64));
    }

    #[test]
    fn ema_gives_more_weight_to_new_rewards_than_the_sample_mean() {
        let rewards = [0.0, 0.0, 0.0, 0.0, 1.0];
        let ema = record_all(&rewards, RewardEstimator::Ema { alpha: 0.5 });
        let sample = record_all(&rewards, SAMPLE);
        assert!(ema.mean > sample.mean);
    }

    #[test]
    fn record_accepts_the_bounds() {
        assert!(RuleStats::default().record(0.0, SAMPLE).is_ok());
        assert!(RuleStats::default().record(1.0, SAMPLE).is_ok());
        let full_step = RewardEstimator::Ema { alpha: 1.0 };
        assert!(RuleStats::default().record(0.5, full_step).is_ok());
    }

    #[test]
    fn record_rejects_rewards_outside_the_unit_interval() {
        for bad in [-0.01, 1.01, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(
                RuleStats::default().record(bad, SAMPLE),
                Err(BanditError::InvalidReward(bad))
            );
        }
        assert!(RuleStats::default().record(f64::NAN, SAMPLE).is_err());
    }

    #[test]
    fn record_rejects_an_alpha_outside_its_interval() {
        for bad in [0.0, -0.1, 1.1, f64::INFINITY] {
            let ema = RewardEstimator::Ema { alpha: bad };
            assert_eq!(
                RuleStats::default().record(0.5, ema),
                Err(BanditError::InvalidAlpha(bad))
            );
        }
        let nan = RewardEstimator::Ema { alpha: f64::NAN };
        assert!(RuleStats::default().record(0.5, nan).is_err());
    }

    #[test]
    fn bounds_obey_the_formula() {
        // b = beta * sqrt(ln(T + 1) / max(1, n)) with beta = 2, T = 9, n = 4
        let bonus = 2.0 * (10.0_f64.ln() / 4.0).sqrt();
        let rule = stats(4, 0.75);
        assert!(close(rule.ucb(9, 2.0), 0.75 + bonus));
        assert!(close(rule.lcb(9, 2.0), 0.75 - bonus));
    }

    #[test]
    fn an_untried_rule_uses_one_trial_in_the_bonus() {
        let bonus = 10.0_f64.ln().sqrt();
        assert!(close(
            RuleStats::default().ucb(9, 1.0),
            NEUTRAL_REWARD + bonus
        ));
    }

    #[test]
    fn bounds_equal_the_mean_before_the_first_trial_in_the_pool() {
        let rule = RuleStats::default();
        assert!(close(rule.ucb(0, 5.0), NEUTRAL_REWARD));
        assert!(close(rule.lcb(0, 5.0), NEUTRAL_REWARD));
    }

    #[test]
    fn more_trials_make_the_bounds_tighter() {
        let few = stats(2, 0.5);
        let many = stats(20, 0.5);
        assert!(many.ucb(22, 1.0) < few.ucb(22, 1.0));
        assert!(many.lcb(22, 1.0) > few.lcb(22, 1.0));
    }

    #[test]
    fn the_probe_group_is_the_square_root_of_the_rules() {
        let sizes: Vec<usize> = [0, 1, 3, 4, 8, 9, 30].map(probe_group_size).to_vec();
        assert_eq!(sizes, [1, 1, 1, 2, 2, 3, 5]);
    }

    #[test]
    fn select_gives_no_rule_for_an_empty_pool() {
        assert!(select_ucb(&BTreeMap::new(), 0, 1.0, 3).is_empty());
    }

    #[test]
    fn select_breaks_a_tie_with_the_smallest_id() {
        let pool = BTreeMap::from([
            (id(3), RuleStats::default()),
            (id(1), RuleStats::default()),
            (id(2), RuleStats::default()),
        ]);
        assert_eq!(select_ucb(&pool, 0, 1.0, 1), [id(1)]);
        assert_eq!(select_ucb(&pool, 0, 1.0, 2), [id(1), id(2)]);
        // A group that is larger than the pool is the pool.
        assert_eq!(select_ucb(&pool, 0, 1.0, 9), [id(1), id(2), id(3)]);
    }

    #[test]
    fn select_prefers_the_higher_mean_without_exploration() {
        let pool = BTreeMap::from([(id(1), stats(10, 0.2)), (id(2), stats(10, 0.8))]);
        assert_eq!(select_ucb(&pool, 20, 0.0, 1), [id(2)]);
    }

    #[test]
    fn select_explores_a_rule_with_few_trials() {
        let pool = BTreeMap::from([(id(1), stats(100, 0.6)), (id(2), stats(1, 0.5))]);
        assert_eq!(select_ucb(&pool, 101, 1.0, 1), [id(2)]);
    }

    #[test]
    fn select_takes_a_rule_with_no_trial_first() {
        // The rule with trials has the higher UCB, but the other rule has no value yet.
        let pool = BTreeMap::from([(id(1), stats(5, 1.0)), (id(2), RuleStats::default())]);
        assert_eq!(select_ucb(&pool, 5, 0.0, 1), [id(2)]);
    }

    #[test]
    fn select_uses_the_trials_of_the_full_playbook() {
        // In the pool alone, the two rules have 4 trials. The playbook has many more,
        // so the bonus of the rule with one trial is larger.
        let pool = BTreeMap::from([(id(1), stats(3, 0.6)), (id(2), stats(1, 0.4))]);
        assert_eq!(select_ucb(&pool, 4, 0.2, 1), [id(1)]);
        assert_eq!(select_ucb(&pool, 4000, 0.2, 1), [id(2)]);
    }
}
