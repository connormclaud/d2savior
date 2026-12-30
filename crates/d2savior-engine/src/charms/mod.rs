mod dp;
mod dps;
mod exact;
mod greedy;
mod lk;
mod solver;

pub(crate) use dps::{DpsBest, DpsLeafInput};
pub(crate) use solver::{CharmSolver, LIFE_LAGRANGE_WEIGHTS, LifeRefineIndex, SharedCharmCaches};

#[cfg(test)]
use crate::dps::HandWeapon;
#[cfg(test)]
use crate::eval::eval_build_summary;
#[cfg(test)]
use crate::objective::score_eval_summary;
#[cfg(test)]
use crate::stats::Stats;
#[cfg(test)]
use crate::types::{BuildConstraints, CharmSpec, ItemSpec, SearchMode};
#[cfg(test)]
use greedy::{charm_stat_ub, greedy_charms, greedy_charms_pass, shrink_charm_pool};

#[cfg(test)]
mod tests;
