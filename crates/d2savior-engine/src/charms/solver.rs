use std::collections::{BTreeMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, RwLock};

use super::dp::{
    CharmCacheKey, CharmGroup, FastHashMap, FxHasher, GroupJointUb, JOINT_W, PureAxisDp,
    PureDpsSolver, ResUbGroup, StatTotals, SuffixUbTable, UbGroupEntry, div_floor_charm_size,
    eval_sorted_ub, eval_sorted_ub_capped, res_density_mul, sorted_ub_entries,
};
use super::greedy::{
    GreedyFillerIndex, charm_eff_life, charm_eff_mana, charm_stat_ub, is_res_mode,
    shrink_charm_pool, shrink_sunder_pool,
};
use crate::stats::Stats;
use crate::types::{BuildConstraints, CharClass, CharmSpec, Half, SearchMode};

const SHARED_CACHE_SHARDS: usize = 64;

#[derive(Default)]
struct SharedCacheShard {
    cache: FastHashMap<CharmCacheKey, Option<(i32, Vec<usize>)>>,
    failed_floor: FastHashMap<CharmCacheKey, i32>,
}

/// Thread-safe sharded second-level cache for `CharmSolver` results across parallel workers.
pub(crate) struct SharedCharmCache {
    shards: [RwLock<SharedCacheShard>; SHARED_CACHE_SHARDS],
}

/// Shared L2 caches for an outer `CharmSolver` and its optional inner DPS / Salvation solvers.
pub(crate) struct SharedCharmCaches {
    outer: Arc<SharedCharmCache>,
    dps: Option<Arc<SharedCharmCache>>,
    salv: Option<Arc<SharedCharmCache>>,
}

impl SharedCharmCaches {
    pub(crate) fn for_solver(template: &CharmSolver<'_>) -> Self {
        Self {
            outer: Arc::new(SharedCharmCache::new()),
            dps: template
                .dps
                .as_ref()
                .map(|_| Arc::new(SharedCharmCache::new())),
            salv: template
                .salv_split
                .as_ref()
                .map(|_| Arc::new(SharedCharmCache::new())),
        }
    }
}

impl SharedCharmCache {
    pub(crate) fn new() -> Self {
        Self {
            shards: std::array::from_fn(|_| RwLock::new(SharedCacheShard::default())),
        }
    }

    #[inline]
    fn shard(&self, key: &CharmCacheKey) -> &RwLock<SharedCacheShard> {
        let mut h = FxHasher::default();
        key.hash(&mut h);
        let h = h.finish();
        &self.shards[((h ^ (h >> 32)) as usize) & (SHARED_CACHE_SHARDS - 1)]
    }

    pub(super) fn get_cache(&self, key: &CharmCacheKey) -> Option<Option<(i32, Vec<usize>)>> {
        self.shard(key).read().ok()?.cache.get(key).cloned()
    }

    pub(super) fn insert_cache(&self, key: CharmCacheKey, val: Option<(i32, Vec<usize>)>) {
        if let Ok(mut guard) = self.shard(&key).write() {
            guard.cache.entry(key).or_insert(val);
        }
    }

    pub(super) fn get_failed_floor(&self, key: &CharmCacheKey) -> Option<i32> {
        self.shard(key).read().ok()?.failed_floor.get(key).copied()
    }

    pub(super) fn record_failed_floor(&self, key: CharmCacheKey, floor: i32) {
        if let Ok(mut guard) = self.shard(&key).write() {
            guard
                .failed_floor
                .entry(key)
                .and_modify(|f| *f = (*f).min(floor))
                .or_insert(floor);
        }
    }
}

pub(super) struct SalvSkillSplit<'a> {
    pub(super) groups: Arc<Vec<CharmGroup>>,
    pub(super) rest_solver: CharmSolver<'a>,
}

pub(crate) struct LifeRefineIndex {
    ptr_to_idx: Option<FastHashMap<usize, usize>>,
    pub(crate) candidates: Vec<usize>,
}

impl LifeRefineIndex {
    pub(crate) fn map_chosen_into(
        &self,
        pool: &[&CharmSpec],
        charms_sel: &[&CharmSpec],
        chosen_pool_idx: &mut Vec<Option<usize>>,
        in_chosen: &mut Vec<bool>,
    ) {
        chosen_pool_idx.clear();
        chosen_pool_idx.reserve(charms_sel.len());
        in_chosen.clear();
        in_chosen.resize(pool.len(), false);
        if let Some(ptr_map) = &self.ptr_to_idx {
            for &ch in charms_sel {
                let p_idx = ptr_map
                    .get(&(std::ptr::from_ref(ch) as usize))
                    .copied()
                    .filter(|&i| !in_chosen[i]);
                if let Some(i) = p_idx {
                    in_chosen[i] = true;
                }
                chosen_pool_idx.push(p_idx);
            }
        } else {
            for &ch in charms_sel {
                let p_idx = pool
                    .iter()
                    .enumerate()
                    .find(|&(i, &p)| !in_chosen[i] && std::ptr::eq(p, ch))
                    .map(|(i, _)| i);
                if let Some(i) = p_idx {
                    in_chosen[i] = true;
                }
                chosen_pool_idx.push(p_idx);
            }
        }
    }

    fn build(pool: &[&CharmSpec], c: &BuildConstraints) -> Self {
        let mut ptr_to_idx = FastHashMap::default();
        ptr_to_idx.reserve(pool.len());
        let mut unique_ptrs = true;
        for (i, &ch) in pool.iter().enumerate() {
            if ptr_to_idx
                .insert(std::ptr::from_ref(ch) as usize, i)
                .is_some()
            {
                unique_ptrs = false;
                break;
            }
        }
        let is_respec = c.character.is_respec();
        let class = c.character.char_class;
        let mut candidates: Vec<usize> = pool
            .iter()
            .enumerate()
            .filter_map(|(i, ch)| {
                let can_improve = ch.life > 0
                    || ch.vit > 0
                    || ch.all_skills > 0
                    || (is_respec && (ch.str_bonus > 0 || ch.dex_bonus > 0));
                can_improve.then_some(i)
            })
            .collect();
        candidates.sort_by(|&a, &b| {
            let ca = pool[a];
            let cb = pool[b];
            let key = |ch: &CharmSpec| {
                (
                    ch.life + class.life_per_vit(ch.vit),
                    ch.all_skills,
                    ch.str_bonus + ch.dex_bonus,
                )
            };
            key(cb).cmp(&key(ca)).then_with(|| a.cmp(&b))
        });
        Self {
            ptr_to_idx: unique_ptrs.then_some(ptr_to_idx),
            candidates,
        }
    }
}

pub(crate) struct CharmSolver<'a> {
    pub(crate) pool: Arc<Vec<&'a CharmSpec>>,
    pub(crate) life_refine_index: Arc<LifeRefineIndex>,
    pub(super) sunder_opts: Arc<Vec<&'a CharmSpec>>,
    pub(super) c: &'a BuildConstraints,
    pub(super) mode: SearchMode,
    pub(super) raw_max_slots: i32,
    pub(super) max_slots: i32,
    pub(super) sum_neg: [i32; 4],
    pub(super) ub: StatTotals,
    pub(super) life_lagrange_ub: [i32; 8],
    pub(super) life_lagrange_no_stat_ub: [i32; 8],
    pub(super) non_dps: Arc<NonDpsIndex>,
    pub(super) greedy_filler: Arc<GreedyFillerIndex>,
    pub(super) cache: FastHashMap<CharmCacheKey, Option<(i32, Vec<usize>)>>,
    pub(super) failed_floor: FastHashMap<CharmCacheKey, i32>,
    pub(super) shared_cache: Option<Arc<SharedCharmCache>>,
    pub(super) dps: Option<Box<DpsRefiner<'a>>>,
    pub(super) lk: Option<Arc<super::lk::LkIndex>>,
    pub(super) mf_speed_caster_frontier: Option<Arc<Vec<(i32, i32, i32)>>>,
    pub(super) apply_salv_res: bool,
    pub(super) salv_split: Option<Box<SalvSkillSplit<'a>>>,
    pub(super) filler_rem: Vec<bool>,
    pub(super) filler_idxs: Vec<usize>,
    pub(super) exact_memo: FastHashMap<super::exact::DfsMemoKey, i32>,
    pub(super) tail_infeas_cache: FastHashMap<super::exact::TailFeasKey, u8>,
}

impl<'a> CharmSolver<'a> {
    pub(crate) fn has_cold_sunder(&self) -> bool {
        !self.sunder_opts.is_empty()
    }

    /// Sound upper bound on `SearchMode::MfSpeed` score for a caster gear upper bound,
    /// using the precomputed joint `(add_sk, add_mf, add_frw)` charm Pareto frontier so
    /// skillers, MF charms, and FRW charms cannot simultaneously claim all `max_slots`.
    pub(crate) fn mf_speed_caster_score_ub(&self, gear_ub: &Stats, sunder_ub: i32) -> i32 {
        let Some(frontier) = self.mf_speed_caster_frontier.as_deref() else {
            let mut ub_ch = *gear_ub;
            ub_ch.add_assign(&self.charm_ub_stats());
            let ub_dps = self.c.offense.compute_caster_dps(ub_ch, self.c);
            return crate::objective::mf_speed_score_ub(
                ub_ch.mf,
                ub_dps,
                ub_ch.fcr,
                ub_ch.frw,
                ub_ch.gear_flags,
                self.c,
            );
        };
        let cold_sunder = gear_ub.cold_sunder.max(sunder_ub);
        let dps_pre = self
            .c
            .offense
            .prepare_caster_dps(gear_ub, cold_sunder, self.c);
        let score_pre =
            crate::objective::MfSpeedUbPrecomp::new(gear_ub.fcr, gear_ub.gear_flags, self.c);
        let mut best_raw = 0.0_f64;
        for &(add_sk, add_mf, add_frw) in frontier {
            let dps = dps_pre.eval(add_sk);
            let raw = score_pre.eval_raw(gear_ub.mf + add_mf, dps, gear_ub.frw + add_frw);
            if !raw.is_finite() {
                return i32::MAX;
            }
            if raw > best_raw {
                best_raw = raw;
            }
        }
        score_pre.finalize(best_raw)
    }

    /// Precomputed 0/1 knapsack charm Lagrangian upper bounds for `LIFE_LAGRANGE_WEIGHTS`:
    /// `max_{slots <= max_slots} (2 * charm_life_ub + w_res * charm_res_pos + w_fhr * charm_fhr)`.
    #[inline]
    pub(crate) fn life_lagrange_charm_ub(&self, include_stat_vit: bool) -> &[i32; 8] {
        if include_stat_vit {
            &self.life_lagrange_ub
        } else {
            &self.life_lagrange_no_stat_ub
        }
    }

    pub(crate) fn charm_ub_stats(&self) -> Stats {
        let base = self
            .sunder_opts
            .iter()
            .map(|s| s.to_stats())
            .reduce(|acc, s| acc.max_each(s))
            .unwrap_or_default();
        let mut s = self.ub.add_to_stats(base);
        s.life += charm_stat_ub(&self.pool, self.max_slots, |ch| ch.life);
        s.vit += charm_stat_ub(&self.pool, self.max_slots, |ch| ch.vit);
        s
    }

    /// Sound upper bound on the sum of positive elemental resists (`fr+ + lr+ + cr+`)
    /// obtainable from up to `max_slots` charms (including optional sunder).
    pub(crate) fn charm_ele_res_total_ub(&self) -> i32 {
        let sunder_ele = self
            .sunder_opts
            .iter()
            .map(|s| s.fr.max(0) + s.lr.max(0) + s.cr.max(0))
            .max()
            .unwrap_or(0);
        sunder_ele
            + charm_stat_ub(&self.pool, self.max_slots, |ch| {
                ch.fr.max(0) + ch.lr.max(0) + ch.cr.max(0)
            })
    }

    /// Sound upper bound on the sum of positive active resists (`fr+ + lr+ + cr+ [+ pr+]`)
    /// obtainable from up to `max_slots` charms (including optional sunder).
    pub(crate) fn charm_all_res_total_ub(&self) -> i32 {
        let active_pr = !self.c.ignore_pr;
        let sunder_res = self
            .sunder_opts
            .iter()
            .map(|s| {
                s.fr.max(0) + s.lr.max(0) + s.cr.max(0) + if active_pr { s.pr.max(0) } else { 0 }
            })
            .max()
            .unwrap_or(0);
        sunder_res
            + charm_stat_ub(&self.pool, self.max_slots, |ch| {
                ch.fr.max(0)
                    + ch.lr.max(0)
                    + ch.cr.max(0)
                    + if active_pr { ch.pr.max(0) } else { 0 }
            })
    }

    pub(crate) fn new(raw_pool: &[&'a CharmSpec], c: &'a BuildConstraints) -> Self {
        Self::new_inner(raw_pool, c, c.mode, true)
    }

    /// Fork a worker-local `CharmSolver` that shares all immutable pools and DP indices via `Arc`
    /// while using fresh thread-local L1 caches and attaching shared L2 caches.
    pub(crate) fn fork(&self, caches: &SharedCharmCaches) -> Self {
        self.fork_inner(
            Arc::clone(&caches.outer),
            caches.dps.as_ref(),
            caches.salv.as_ref(),
        )
    }

    fn fork_inner(
        &self,
        outer_cache: Arc<SharedCharmCache>,
        dps_cache: Option<&Arc<SharedCharmCache>>,
        salv_cache: Option<&Arc<SharedCharmCache>>,
    ) -> Self {
        let dps = self.dps.as_ref().zip(dps_cache).map(|(d, inner)| {
            Box::new(DpsRefiner {
                index: Arc::clone(&d.index),
                non_dps_solver: d.non_dps_solver.fork_inner(Arc::clone(inner), None, None),
            })
        });
        let salv_split = self.salv_split.as_ref().zip(salv_cache).map(|(s, inner)| {
            Box::new(SalvSkillSplit {
                groups: Arc::clone(&s.groups),
                rest_solver: s.rest_solver.fork_inner(Arc::clone(inner), None, None),
            })
        });
        Self {
            pool: Arc::clone(&self.pool),
            life_refine_index: Arc::clone(&self.life_refine_index),
            sunder_opts: Arc::clone(&self.sunder_opts),
            c: self.c,
            mode: self.mode,
            raw_max_slots: self.raw_max_slots,
            max_slots: self.max_slots,
            sum_neg: self.sum_neg,
            ub: self.ub,
            life_lagrange_ub: self.life_lagrange_ub,
            life_lagrange_no_stat_ub: self.life_lagrange_no_stat_ub,
            non_dps: Arc::clone(&self.non_dps),
            greedy_filler: Arc::clone(&self.greedy_filler),
            cache: FastHashMap::default(),
            failed_floor: FastHashMap::default(),
            shared_cache: Some(outer_cache),
            dps,
            lk: self.lk.as_ref().map(Arc::clone),
            mf_speed_caster_frontier: self.mf_speed_caster_frontier.as_ref().map(Arc::clone),
            apply_salv_res: self.apply_salv_res,
            salv_split,
            filler_rem: Vec::new(),
            filler_idxs: Vec::new(),
            exact_memo: FastHashMap::default(),
            tail_infeas_cache: FastHashMap::default(),
        }
    }

    #[cfg(test)]
    pub(super) fn new_with_mode(
        raw_pool: &[&'a CharmSpec],
        c: &'a BuildConstraints,
        mode: SearchMode,
    ) -> Self {
        Self::new_inner(raw_pool, c, mode, true)
    }

    fn new_inner(
        raw_pool: &[&'a CharmSpec],
        c: &'a BuildConstraints,
        mode: SearchMode,
        build_dps_refiner_flag: bool,
    ) -> Self {
        let class = c.character.char_class;
        let raw_max_slots = c.max_charm_slots.max(0);
        let allow_max_life_sunder = c.min_dps > 0
            && c.offense.uses_caster_dps(c)
            && (c.target.cold_immune_pct > 0 || c.target.target_cold_res >= 100);
        let (sunder_opts, max_slots, pool) =
            partition_sunder_pool(raw_pool, class, mode, raw_max_slots, allow_max_life_sunder);

        let mut sum_neg = [0i32; 4];
        for &ch in &pool {
            sum_neg[0] += ch.fr.min(0);
            sum_neg[1] += ch.lr.min(0);
            sum_neg[2] += ch.cr.min(0);
            if !c.ignore_pr {
                sum_neg[3] += ch.pr.min(0);
            }
        }

        let ub = StatTotals::from_pool_ub(&pool, max_slots);
        let life_lagrange_no_stat_ub =
            build_life_lagrange_charm_ub(&pool, &sunder_opts, c, max_slots, false);
        let life_lagrange_ub = if c.character.is_respec() {
            build_life_lagrange_charm_ub(&pool, &sunder_opts, c, max_slots, true)
        } else {
            life_lagrange_no_stat_ub
        };

        let non_dps = build_non_dps_index(&pool, c, mode, max_slots);
        let greedy_filler = GreedyFillerIndex::build(&pool, c, mode);
        let need_dps_refiner = ((matches!(
            mode,
            SearchMode::Leveling | SearchMode::LevelingRes | SearchMode::MfSpeed
        ) || c.min_dps > 0
            || c.min_life > 0)
            && c.offense.uses_dps_tables(c))
            || ((matches!(
                mode,
                SearchMode::Leveling
                    | SearchMode::LevelingRes
                    | SearchMode::Power
                    | SearchMode::MfSpeed
            ) || c.min_dps > 0
                || c.min_life > 0)
                && c.offense.uses_caster_dps(c));
        let dps = if build_dps_refiner_flag && need_dps_refiner {
            Some(Box::new(build_dps_refiner(&pool, c, max_slots)))
        } else {
            None
        };
        let lk = if build_dps_refiner_flag && mode == SearchMode::Lk {
            Some(Arc::new(super::lk::build_lk_index(&pool, c)))
        } else {
            None
        };
        let mf_speed_caster_frontier = if build_dps_refiner_flag
            && mode == SearchMode::MfSpeed
            && c.offense.uses_caster_dps(c)
        {
            Some(Arc::new(build_mf_speed_caster_frontier(
                &pool,
                &sunder_opts,
                max_slots,
            )))
        } else {
            None
        };
        let apply_salv_res = build_dps_refiner_flag && c.skills.has_aura_ele_res();
        let salv_split = if apply_salv_res {
            build_salv_skill_split(&pool, c, mode, max_slots).map(Box::new)
        } else {
            None
        };

        let life_refine_index = if build_dps_refiner_flag {
            LifeRefineIndex::build(&pool, c)
        } else {
            LifeRefineIndex {
                ptr_to_idx: None,
                candidates: Vec::new(),
            }
        };

        Self {
            pool: Arc::new(pool),
            life_refine_index: Arc::new(life_refine_index),
            sunder_opts: Arc::new(sunder_opts),
            c,
            mode,
            raw_max_slots,
            max_slots,
            sum_neg,
            ub,
            life_lagrange_ub,
            life_lagrange_no_stat_ub,
            non_dps: Arc::new(non_dps),
            greedy_filler: Arc::new(greedy_filler),
            cache: FastHashMap::default(),
            failed_floor: FastHashMap::default(),
            shared_cache: None,
            dps,
            lk,
            mf_speed_caster_frontier,
            apply_salv_res,
            salv_split,
            filler_rem: Vec::new(),
            filler_idxs: Vec::new(),
            exact_memo: FastHashMap::default(),
            tail_infeas_cache: FastHashMap::default(),
        }
    }
}

fn build_mf_speed_caster_frontier(
    pool: &[&CharmSpec],
    sunder_opts: &[&CharmSpec],
    max_slots: i32,
) -> Vec<(i32, i32, i32)> {
    let ch_sk = |ch: &CharmSpec| {
        (ch.all_skills + ch.skills + ch.action_skills.max(ch.aura_skills).max(0)).max(0)
    };
    let sunder_sk = sunder_opts.iter().map(|s| ch_sk(s)).max().unwrap_or(0);
    let sunder_mf = sunder_opts.iter().map(|s| s.mf.max(0)).max().unwrap_or(0);
    let sunder_frw = sunder_opts.iter().map(|s| s.frw.max(0)).max().unwrap_or(0);

    // Group unique charms so at most one per `unique_id` can be chosen; non-unique charms are
    // single-option groups. Handle any zero-size charms as unconditional base bonuses.
    let mut base_sk = sunder_sk;
    let mut base_mf = sunder_mf;
    let mut base_frw = sunder_frw;
    let mut unique_groups: BTreeMap<i32, Vec<(usize, i32, i32, i32)>> = BTreeMap::new();
    let mut singles: Vec<(usize, i32, i32, i32)> = Vec::new();
    for &ch in pool {
        let sk = ch_sk(ch);
        let mf = ch.mf.max(0);
        let frw = ch.frw.max(0);
        if sk == 0 && mf == 0 && frw == 0 {
            continue;
        }
        let sz = ch.size.max(0) as usize;
        if let Some(uid) = ch.unique_id {
            unique_groups
                .entry(uid)
                .or_default()
                .push((sz, sk, mf, frw));
        } else if sz == 0 {
            base_sk += sk;
            base_mf += mf;
            base_frw += frw;
        } else {
            singles.push((sz, sk, mf, frw));
        }
    }

    let cap = max_slots.max(0) as usize;
    let max_sk: usize = {
        let s_sk: i32 = singles.iter().map(|x| x.1).sum();
        let u_sk: i32 = unique_groups
            .values()
            .map(|opts| opts.iter().map(|x| x.1).max().unwrap_or(0))
            .sum();
        (s_sk + u_sk).max(0) as usize
    };
    let sk_len = max_sk + 1;
    let neg_inf = i32::MIN / 4;
    let mut dp_mf = vec![neg_inf; (cap + 1) * sk_len];
    let mut dp_frw = vec![neg_inf; (cap + 1) * sk_len];
    dp_mf[0] = 0;
    dp_frw[0] = 0;

    // 0/1 knapsack for non-unique charms.
    for (sz, sk, mf, frw) in singles {
        if sz > cap {
            continue;
        }
        let sku = sk as usize;
        for s in (sz..=cap).rev() {
            let src_row = (s - sz) * sk_len;
            let dst_row = s * sk_len;
            for k in (sku..=max_sk).rev() {
                let pm = dp_mf[src_row + k - sku];
                if pm > neg_inf {
                    let cand = pm + mf;
                    if cand > dp_mf[dst_row + k] {
                        dp_mf[dst_row + k] = cand;
                    }
                }
                let pf = dp_frw[src_row + k - sku];
                if pf > neg_inf {
                    let cand = pf + frw;
                    if cand > dp_frw[dst_row + k] {
                        dp_frw[dst_row + k] = cand;
                    }
                }
            }
        }
    }

    // Multi-choice knapsack for unique charm groups (at most 1 per `unique_id`).
    if !unique_groups.is_empty() {
        let mut next_mf = vec![neg_inf; (cap + 1) * sk_len];
        let mut next_frw = vec![neg_inf; (cap + 1) * sk_len];
        for opts in unique_groups.values() {
            next_mf.copy_from_slice(&dp_mf);
            next_frw.copy_from_slice(&dp_frw);
            for &(sz, sk, mf, frw) in opts {
                if sz > cap {
                    continue;
                }
                let sku = sk as usize;
                for s in sz..=cap {
                    let src_row = (s - sz) * sk_len;
                    let dst_row = s * sk_len;
                    for k in sku..=max_sk {
                        let pm = dp_mf[src_row + k - sku];
                        if pm > neg_inf {
                            let cand = pm + mf;
                            if cand > next_mf[dst_row + k] {
                                next_mf[dst_row + k] = cand;
                            }
                        }
                        let pf = dp_frw[src_row + k - sku];
                        if pf > neg_inf {
                            let cand = pf + frw;
                            if cand > next_frw[dst_row + k] {
                                next_frw[dst_row + k] = cand;
                            }
                        }
                    }
                }
            }
            std::mem::swap(&mut dp_mf, &mut next_mf);
            std::mem::swap(&mut dp_frw, &mut next_frw);
        }
    }

    // Collapse across `s in 0..=cap` for each `k` and drop Pareto-dominated points.
    let mut raw: Vec<(i32, i32, i32)> = Vec::with_capacity(sk_len);
    for k in 0..=max_sk {
        let mut best_mf = neg_inf;
        let mut best_frw = neg_inf;
        for s in 0..=cap {
            let idx = s * sk_len + k;
            best_mf = best_mf.max(dp_mf[idx]);
            best_frw = best_frw.max(dp_frw[idx]);
        }
        if best_mf > neg_inf {
            raw.push((base_sk + k as i32, base_mf + best_mf, base_frw + best_frw));
        }
    }
    let mut frontier: Vec<(i32, i32, i32)> = Vec::with_capacity(raw.len());
    for &(sk, mf, frw) in &raw {
        let dominated = raw.iter().any(|&(sk2, mf2, frw2)| {
            sk2 >= sk && mf2 >= mf && frw2 >= frw && (sk2 > sk || mf2 > mf || frw2 > frw)
        });
        if !dominated {
            frontier.push((sk, mf, frw));
        }
    }
    if frontier.is_empty() {
        frontier.push((base_sk, base_mf, base_frw));
    }
    frontier
}

/// Shared `(w_res, w_fcr, w_fhr)` Lagrangian multiplier weights (scaled by 2 relative to BO life)
/// used jointly across gear slots and charms to bound `life_bo` under resist/FCR/FHR constraints.
pub(crate) const LIFE_LAGRANGE_WEIGHTS: [(i32, i32, i32); 8] = [
    (0, 0, 0),
    (2, 0, 0),
    (4, 0, 0),
    (0, 6, 0),
    (0, 12, 0),
    (2, 6, 4),
    (4, 10, 6),
    (6, 16, 10),
];

fn build_life_lagrange_charm_ub(
    pool: &[&CharmSpec],
    sunder_opts: &[&CharmSpec],
    c: &BuildConstraints,
    max_slots: i32,
    include_stat_vit: bool,
) -> [i32; 8] {
    let class = c.character.char_class;
    let active_pr = !c.ignore_pr;
    let cap = max_slots.max(0) as usize;

    let charm_val = |ch: &CharmSpec, w_res: i32, w_fhr: i32| -> i32 {
        let stat_vit = if include_stat_vit {
            class.life_per_vit(ch.str_bonus.max(0) + ch.dex_bonus.max(0))
        } else {
            0
        };
        let life_v = ch.life.max(0) + class.life_per_vit(ch.vit.max(0)) + stat_vit;
        let res_v =
            ch.fr.max(0) + ch.lr.max(0) + ch.cr.max(0) + if active_pr { ch.pr.max(0) } else { 0 };
        let fhr_v = ch.fhr.max(0);
        // Scale charm BO-able life by 2 (caller multiplies by max_bo_mult? No, caller scales
        // charm life by m_node; store raw 2 * life_v + w_res * res_v + w_fhr * fhr_v, where
        // w_res/w_fhr are in raw BO-able life units).
        2 * life_v + w_res * res_v + w_fhr * fhr_v
    };

    let mut out = [0i32; 8];
    for (idx, &(w_res, _w_fcr, w_fhr)) in LIFE_LAGRANGE_WEIGHTS.iter().enumerate() {
        let sunder_add = sunder_opts
            .iter()
            .map(|ch| charm_val(ch, w_res, w_fhr))
            .max()
            .unwrap_or(0);
        let mut dp = vec![0i32; cap + 1];
        let mut unique_groups: BTreeMap<i32, Vec<(usize, i32)>> = BTreeMap::new();
        for &ch in pool {
            let sz = ch.size.max(1) as usize;
            if sz > cap {
                continue;
            }
            let v = charm_val(ch, w_res, w_fhr);
            if v <= 0 {
                continue;
            }
            if let Some(uid) = ch.unique_id {
                unique_groups.entry(uid).or_default().push((sz, v));
            } else {
                for s in (sz..=cap).rev() {
                    let cand = dp[s - sz] + v;
                    if cand > dp[s] {
                        dp[s] = cand;
                    }
                }
            }
        }
        for group in unique_groups.values() {
            let prev = dp.clone();
            for &(sz, v) in group {
                for s in sz..=cap {
                    let cand = prev[s - sz] + v;
                    if cand > dp[s] {
                        dp[s] = cand;
                    }
                }
            }
        }
        out[idx] = dp[cap] + sunder_add;
    }
    out
}

fn build_salv_skill_split<'a>(
    pool: &[&'a CharmSpec],
    c: &'a BuildConstraints,
    mode: SearchMode,
    max_slots: i32,
) -> Option<SalvSkillSplit<'a>> {
    let class = c.character.char_class;
    let is_salv_skill = |ch: &CharmSpec| ch.all_skills > 0 || ch.skills > 0 || ch.aura_skills > 0;
    if !pool.iter().any(|ch| is_salv_skill(ch)) {
        return None;
    }
    let mut unique_map: BTreeMap<i32, Vec<usize>> = BTreeMap::new();
    let mut multi_map: BTreeMap<[i32; 14], Vec<usize>> = BTreeMap::new();
    let mut rest_pool: Vec<&'a CharmSpec> = Vec::new();
    let active_pr = !c.ignore_pr;
    for (idx, &ch) in pool.iter().enumerate() {
        if !is_salv_skill(ch) {
            rest_pool.push(ch);
            continue;
        }
        if let Some(uid) = ch.unique_id {
            unique_map.entry(uid).or_default().push(idx);
        } else {
            let key = [
                ch.size,
                ch.all_skills,
                ch.skills,
                ch.action_skills,
                ch.aura_skills,
                ch.str_bonus,
                ch.dex_bonus,
                ch.fhr,
                ch.frw,
                ch.mf,
                ch.fr,
                ch.lr,
                ch.cr,
                if active_pr { ch.pr } else { 0 },
            ];
            multi_map.entry(key).or_default().push(idx);
        }
    }
    let mut groups: Vec<CharmGroup> = Vec::new();
    for (_, mut opts) in unique_map {
        opts.sort_by(|&a, &b| {
            let key_of = |ch: &CharmSpec| {
                (
                    ch.all_skills + ch.skills + ch.aura_skills,
                    ch.fr + ch.lr + ch.cr + if active_pr { ch.pr } else { 0 },
                    charm_eff_life(ch, class),
                    charm_eff_mana(ch, class),
                )
            };
            key_of(pool[b]).cmp(&key_of(pool[a]))
        });
        let mut max_pos = StatTotals::default();
        let mut min_neg_res = [0i32; 4];
        let mut min_size = i32::MAX;
        for &i in &opts {
            let ch = pool[i];
            max_pos = max_pos.max_each(StatTotals::from_charm(ch).clamp_non_neg());
            min_neg_res[0] = min_neg_res[0].min(ch.fr.min(0));
            min_neg_res[1] = min_neg_res[1].min(ch.lr.min(0));
            min_neg_res[2] = min_neg_res[2].min(ch.cr.min(0));
            min_neg_res[3] = min_neg_res[3].min(ch.pr.min(0));
            min_size = min_size.min(ch.size.max(1));
        }
        groups.push(CharmGroup::Unique {
            options: opts,
            max_pos,
            min_size,
            min_neg_res,
        });
    }
    for (_, mut members) in multi_map {
        members.sort_by(|&a, &b| {
            (
                charm_eff_life(pool[b], class),
                charm_eff_mana(pool[b], class),
            )
                .cmp(&(
                    charm_eff_life(pool[a], class),
                    charm_eff_mana(pool[a], class),
                ))
        });
        let rep = pool[members[0]];
        let size = rep.size.max(1);
        let max_copies = (max_slots / size).max(0) as usize;
        members.truncate(max_copies);
        if !members.is_empty() {
            groups.push(CharmGroup::Multi {
                members,
                size,
                stats: StatTotals::from_charm(rep),
            });
        }
    }
    let rest_solver = CharmSolver::new_inner(&rest_pool, c, mode, false);
    Some(SalvSkillSplit {
        groups: Arc::new(groups),
        rest_solver,
    })
}

fn main_val_for_mode(ch: &CharmSpec, mode: SearchMode) -> i32 {
    match mode {
        SearchMode::Power | SearchMode::Leveling => ch.skills_total().max(0),
        SearchMode::Mf | SearchMode::MfSpeed => ch.mf.max(0),
        SearchMode::Speed => ch.frw.max(0),
        SearchMode::Lk | SearchMode::MaxLife | SearchMode::Survival => 0,
        SearchMode::MaxRes | SearchMode::LevelingRes => {
            ch.fr.max(0) + ch.lr.max(0) + ch.cr.max(0) + ch.pr.max(0)
        }
    }
}

fn partition_sunder_pool<'a>(
    raw_pool: &[&'a CharmSpec],
    class: CharClass,
    mode: SearchMode,
    raw_max_slots: i32,
    allow_max_life_sunder: bool,
) -> (Vec<&'a CharmSpec>, i32, Vec<&'a CharmSpec>) {
    let main_val_of = |ch: &CharmSpec| main_val_for_mode(ch, mode);
    let raw_sunders: Vec<&'a CharmSpec> = if class.forces_cold_sunder()
        && !is_res_mode(mode)
        && !matches!(mode, SearchMode::Speed | SearchMode::Lk)
        && (mode != SearchMode::MaxLife || allow_max_life_sunder)
    {
        raw_pool
            .iter()
            .copied()
            .filter(|ch| ch.cold_sunder && ch.size <= raw_max_slots)
            .collect()
    } else {
        Vec::new()
    };

    let (sunder_opts, max_slots, pool) = if !raw_sunders.is_empty() {
        let raw_non_sunders: Vec<&'a CharmSpec> = raw_pool
            .iter()
            .copied()
            .filter(|ch| !ch.cold_sunder)
            .collect();
        let non_sunder_uids: HashSet<i32> = raw_non_sunders
            .iter()
            .filter_map(|ch| ch.unique_id)
            .collect();
        let mut sunder_opts = shrink_sunder_pool(&raw_sunders, &non_sunder_uids);
        sunder_opts.sort_by_key(|s| {
            std::cmp::Reverse((
                main_val_of(s),
                s.cr,
                s.fhr,
                s.fr + s.lr + s.pr,
                s.str_bonus + s.dex_bonus,
                charm_eff_life(s, class),
                charm_eff_mana(s, class),
                -s.size,
            ))
        });
        let min_sunder_size = sunder_opts.iter().map(|s| s.size.max(0)).min().unwrap_or(0);
        let rem_slots = (raw_max_slots - min_sunder_size).max(0);
        let single_uid = if sunder_opts.len() == 1 {
            sunder_opts[0].unique_id
        } else {
            None
        };
        let filtered_non_sunders: Vec<&'a CharmSpec> = if let Some(uid) = single_uid {
            raw_non_sunders
                .into_iter()
                .filter(|ch| ch.unique_id != Some(uid))
                .collect()
        } else {
            raw_non_sunders
        };
        let pool = shrink_charm_pool(&filtered_non_sunders, rem_slots);
        (sunder_opts, rem_slots, pool)
    } else {
        (
            Vec::new(),
            raw_max_slots,
            shrink_charm_pool(raw_pool, raw_max_slots),
        )
    };

    (sunder_opts, max_slots, pool)
}

pub(super) struct NonDpsIndex {
    pub(super) groups: Vec<CharmGroup>,
    pub(super) tail_start: usize,
    pub(super) pure_axes: [PureAxisDp; 9],
    pub(super) axis_w: [i64; 9],
    pub(super) joint_surplus_groups: Vec<GroupJointUb>,
    pub(super) joint_surplus_start: Vec<usize>,
    pub(super) joint_surplus_suf_max: Vec<i64>,
    pub(super) joint_w_overflow: bool,
    pub(super) res_ub_groups: Vec<ResUbGroup>,
    pub(super) res_ub_start: Vec<usize>,
    pub(super) suf_pos_axes: Vec<[i32; 9]>,
    pub(super) suf_neg_res: Vec<[i32; 4]>,
    pub(super) ub_axes: [SuffixUbTable; 9],
    pub(super) ub_skills: SuffixUbTable,
    pub(super) order_str: Vec<UbGroupEntry>,
    pub(super) order_dex: Vec<UbGroupEntry>,
    pub(super) order_fhr: Vec<UbGroupEntry>,
    pub(super) order_frw: Vec<UbGroupEntry>,
    pub(super) order_res: [Vec<UbGroupEntry>; 4],
    pub(super) order_res_total_all: Vec<UbGroupEntry>,
    #[cfg(test)]
    pub(super) pure_res_ub_items: [Vec<(i32, i32, i32)>; 4],
    pub(super) order_skills: Vec<UbGroupEntry>,
    pub(super) order_mf: Vec<UbGroupEntry>,
}

impl NonDpsIndex {
    #[inline(always)]
    pub(super) fn ub_axis(&self, d: usize, g_idx: usize, rem_slots: i32) -> i32 {
        if let Some(v) = self.ub_axes[d].get_checked(g_idx, rem_slots) {
            return v;
        }
        let order: &[UbGroupEntry] = match d {
            0 => &self.order_str,
            1 => &self.order_dex,
            2 => &self.order_fhr,
            3 => &self.order_res[0],
            4 => &self.order_res[1],
            5 => &self.order_res[2],
            6 => &self.order_res[3],
            7 => &self.order_frw,
            _ => &self.order_mf,
        };
        eval_sorted_ub_capped(order, g_idx, rem_slots, i32::MAX)
    }

    #[inline(always)]
    pub(super) fn ub_skills(&self, g_idx: usize, rem_slots: i32) -> i32 {
        if let Some(v) = self.ub_skills.get_checked(g_idx, rem_slots) {
            return v;
        }
        eval_sorted_ub_capped(&self.order_skills, g_idx, rem_slots, i32::MAX)
    }

    #[inline(always)]
    pub(super) fn ub_scalar_main(&self, mode: SearchMode, g_idx: usize, rem_slots: i32) -> i32 {
        match mode {
            SearchMode::Power | SearchMode::Leveling => self.ub_skills(g_idx, rem_slots),
            SearchMode::Mf | SearchMode::MfSpeed => self.ub_axis(8, g_idx, rem_slots),
            SearchMode::Speed => self.ub_axis(7, g_idx, rem_slots),
            SearchMode::Lk
            | SearchMode::MaxLife
            | SearchMode::MaxRes
            | SearchMode::LevelingRes
            | SearchMode::Survival => 0,
        }
    }

    /// Sound joint multi-axis feasibility check: any pure charm contributes at most
    /// `JOINT_W` weighted units per slot, so total weighted deficit across unmet axes
    /// can exceed `JOINT_W * rem_slots` only via positive surplus from remaining groups.
    #[inline]
    pub(super) fn joint_feasible(&self, g_idx: usize, rem_slots: i32, delta: [i32; 9]) -> bool {
        let mut unmet_mask: u16 = 0;
        for (d, &v) in delta.iter().enumerate() {
            if v < 0 {
                unmet_mask |= 1 << d;
            }
        }
        self.joint_feasible_masked(g_idx, rem_slots, delta, unmet_mask)
    }

    #[inline]
    pub(super) fn joint_feasible_masked(
        &self,
        g_idx: usize,
        rem_slots: i32,
        delta: [i32; 9],
        unmet_mask: u16,
    ) -> bool {
        if self.joint_w_overflow || unmet_mask.count_ones() < 2 {
            return true;
        }
        let mut req_w: i64 = 0;
        let mut def_w = [0u32; 9];
        let mut active_d = [0usize; 9];
        let mut n_active = 0usize;
        let mut m = unmet_mask;
        while m != 0 {
            let d = m.trailing_zeros() as usize;
            m &= m - 1;
            let w = self.axis_w[d] * i64::from(-delta[d]);
            def_w[d] = w.min(i64::from(u32::MAX)) as u32;
            active_d[n_active] = d;
            n_active += 1;
            req_w += w;
        }
        let base_cap = JOINT_W * i64::from(rem_slots.max(0));
        if req_w <= base_cap {
            return true;
        }
        let needed_surplus = req_w - base_cap;
        let start = self.joint_surplus_start[g_idx];
        if self.joint_surplus_suf_max[start] < needed_surplus {
            return false;
        }
        let groups = &self.joint_surplus_groups[start..];
        let mut surplus_sum: i64 = 0;
        match n_active {
            2 => {
                let (d0, d1) = (active_d[0], active_d[1]);
                let (dw0, dw1) = (def_w[d0], def_w[d1]);
                for gu in groups {
                    if (gu.axis_mask & unmet_mask) == 0 || gu.size > rem_slots {
                        continue;
                    }
                    let v = i64::from(gu.w_gains[d0].min(dw0)) + i64::from(gu.w_gains[d1].min(dw1));
                    let base = JOINT_W * i64::from(gu.size);
                    if v > base {
                        let max_take = div_floor_charm_size(rem_slots, gu.size).min(gu.count);
                        surplus_sum += (v - base) * i64::from(max_take);
                        if surplus_sum >= needed_surplus {
                            return true;
                        }
                    }
                }
            }
            3 => {
                let (d0, d1, d2) = (active_d[0], active_d[1], active_d[2]);
                let (dw0, dw1, dw2) = (def_w[d0], def_w[d1], def_w[d2]);
                for gu in groups {
                    if (gu.axis_mask & unmet_mask) == 0 || gu.size > rem_slots {
                        continue;
                    }
                    let v = i64::from(gu.w_gains[d0].min(dw0))
                        + i64::from(gu.w_gains[d1].min(dw1))
                        + i64::from(gu.w_gains[d2].min(dw2));
                    let base = JOINT_W * i64::from(gu.size);
                    if v > base {
                        let max_take = div_floor_charm_size(rem_slots, gu.size).min(gu.count);
                        surplus_sum += (v - base) * i64::from(max_take);
                        if surplus_sum >= needed_surplus {
                            return true;
                        }
                    }
                }
            }
            4 => {
                let (d0, d1, d2, d3) = (active_d[0], active_d[1], active_d[2], active_d[3]);
                let (dw0, dw1, dw2, dw3) = (def_w[d0], def_w[d1], def_w[d2], def_w[d3]);
                for gu in groups {
                    if (gu.axis_mask & unmet_mask) == 0 || gu.size > rem_slots {
                        continue;
                    }
                    let v = i64::from(gu.w_gains[d0].min(dw0))
                        + i64::from(gu.w_gains[d1].min(dw1))
                        + i64::from(gu.w_gains[d2].min(dw2))
                        + i64::from(gu.w_gains[d3].min(dw3));
                    let base = JOINT_W * i64::from(gu.size);
                    if v > base {
                        let max_take = div_floor_charm_size(rem_slots, gu.size).min(gu.count);
                        surplus_sum += (v - base) * i64::from(max_take);
                        if surplus_sum >= needed_surplus {
                            return true;
                        }
                    }
                }
            }
            _ => {
                for gu in groups {
                    let overlap = gu.axis_mask & unmet_mask;
                    if overlap == 0 || gu.size > rem_slots {
                        continue;
                    }
                    let mut v: i64 = 0;
                    let mut m = overlap;
                    while m != 0 {
                        let d = m.trailing_zeros() as usize;
                        m &= m - 1;
                        v += i64::from(gu.w_gains[d].min(def_w[d]));
                    }
                    let base = JOINT_W * i64::from(gu.size);
                    if v > base {
                        let max_take = div_floor_charm_size(rem_slots, gu.size).min(gu.count);
                        surplus_sum += (v - base) * i64::from(max_take);
                        if surplus_sum >= needed_surplus {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }
}

fn build_non_dps_index(
    pool: &[&CharmSpec],
    c: &BuildConstraints,
    mode: SearchMode,
    max_slots: i32,
) -> NonDpsIndex {
    let class = c.character.char_class;
    let main_val_of = |ch: &CharmSpec| main_val_for_mode(ch, mode);
    let active_frw = c.min_frw > 0 || mode == SearchMode::Speed;
    let active_mf = c.min_mf > 0 || matches!(mode, SearchMode::Mf | SearchMode::MfSpeed);
    let active_pr = !c.ignore_pr;
    let is_relevant = |ch: &CharmSpec| {
        let helps_feas = ch.str_bonus > 0
            || ch.dex_bonus > 0
            || ch.fhr > 0
            || (c.min_frw > 0 && ch.frw > 0)
            || (c.min_mf > 0 && ch.mf > 0)
            || ch.fr > 0
            || ch.lr > 0
            || ch.cr > 0
            || (active_pr && ch.pr > 0);
        let helps_main = match mode {
            SearchMode::Power | SearchMode::Leveling => ch.skills_total() > 0,
            SearchMode::Mf | SearchMode::MfSpeed => ch.mf > 0,
            SearchMode::Speed => ch.frw > 0,
            SearchMode::Lk | SearchMode::MaxLife | SearchMode::Survival => false,
            SearchMode::MaxRes | SearchMode::LevelingRes => {
                ch.fr > 0 || ch.lr > 0 || ch.cr > 0 || (active_pr && ch.pr > 0)
            }
        };
        helps_feas || helps_main
    };

    let pure_axis_of = |ch: &CharmSpec| -> Option<(usize, i32)> {
        if ch.unique_id.is_some()
            || ch.size <= 0
            || ch.fr < 0
            || ch.lr < 0
            || ch.cr < 0
            || (active_pr && ch.pr < 0)
        {
            return None;
        }
        let zero_main = match mode {
            SearchMode::Power | SearchMode::Leveling => ch.skills_total() == 0,
            SearchMode::Mf | SearchMode::MfSpeed => ch.mf == 0 && ch.skills_total() == 0,
            SearchMode::Speed => ch.frw == 0,
            SearchMode::Lk
            | SearchMode::MaxLife
            | SearchMode::MaxRes
            | SearchMode::LevelingRes
            | SearchMode::Survival => true,
        };
        if !zero_main {
            return None;
        }
        let stats = [
            ch.str_bonus,
            ch.dex_bonus,
            ch.fhr,
            ch.fr,
            ch.lr,
            ch.cr,
            if active_pr { ch.pr } else { 0 },
            if active_frw { ch.frw } else { 0 },
            if active_mf { ch.mf } else { 0 },
        ];
        let mut found = None;
        for (d, &v) in stats.iter().enumerate() {
            if v < 0 {
                return None;
            }
            if v > 0 {
                if found.is_some() {
                    return None;
                }
                found = Some((d, v));
            }
        }
        found
    };

    let mut pure_items: [Vec<(usize, &CharmSpec, i32)>; 9] = std::array::from_fn(|_| Vec::new());
    let mut unique_map: BTreeMap<i32, Vec<usize>> = BTreeMap::new();
    type MultiKey = [i32; 14];
    let mut multi_map: BTreeMap<MultiKey, Vec<usize>> = BTreeMap::new();

    for (idx, &ch) in pool.iter().enumerate() {
        if !is_relevant(ch) {
            continue;
        }
        if let Some((axis, val)) = pure_axis_of(ch) {
            pure_items[axis].push((idx, ch, val));
        } else if let Some(uid) = ch.unique_id {
            unique_map.entry(uid).or_default().push(idx);
        } else {
            let key = [
                ch.size,
                ch.fhr,
                if active_frw { ch.frw } else { 0 },
                ch.fr,
                ch.lr,
                ch.cr,
                if active_pr { ch.pr } else { 0 },
                if active_mf { ch.mf } else { 0 },
                ch.str_bonus,
                ch.dex_bonus,
                ch.all_skills,
                ch.skills,
                ch.action_skills,
                ch.aura_skills,
            ];
            multi_map.entry(key).or_default().push(idx);
        }
    }
    let uses_ar = c.offense.uses_ar();
    let pure_axes: [PureAxisDp; 9] =
        std::array::from_fn(|d| PureAxisDp::build(&pure_items[d], max_slots, class, uses_ar));

    let mut groups: Vec<CharmGroup> = Vec::new();
    for (_, mut opts) in unique_map {
        opts.sort_by(|&a, &b| {
            let ca = pool[a];
            let cb = pool[b];
            let va = (
                main_val_of(ca),
                ca.skills_total(),
                ca.all_skills,
                charm_eff_life(ca, class),
                charm_eff_mana(ca, class),
            );
            let vb = (
                main_val_of(cb),
                cb.skills_total(),
                cb.all_skills,
                charm_eff_life(cb, class),
                charm_eff_mana(cb, class),
            );
            vb.cmp(&va)
        });
        let mut max_pos = StatTotals::default();
        let mut min_neg_res = [0i32; 4];
        let mut min_size = i32::MAX;
        for &i in &opts {
            let ch = pool[i];
            let mut st = StatTotals::from_charm(ch).clamp_non_neg();
            if !active_pr {
                st.res[3] = 0;
            }
            max_pos = max_pos.max_each(st);
            min_neg_res[0] = min_neg_res[0].min(ch.fr.min(0));
            min_neg_res[1] = min_neg_res[1].min(ch.lr.min(0));
            min_neg_res[2] = min_neg_res[2].min(ch.cr.min(0));
            if active_pr {
                min_neg_res[3] = min_neg_res[3].min(ch.pr.min(0));
            }
            min_size = min_size.min(ch.size.max(1));
        }
        groups.push(CharmGroup::Unique {
            options: opts,
            max_pos,
            min_size,
            min_neg_res,
        });
    }
    for (_, mut members) in multi_map {
        let member_tie = |ch: &CharmSpec| {
            (
                charm_eff_life(ch, class),
                ch.life,
                charm_eff_mana(ch, class),
                ch.mana,
                ch.frw,
                if uses_ar { ch.ar } else { 0 },
            )
        };
        members.sort_by(|&a, &b| member_tie(pool[b]).cmp(&member_tie(pool[a])));
        let rep = pool[members[0]];
        let size = rep.size.max(1);
        let max_copies = (max_slots / size).max(0) as usize;
        members.truncate(max_copies);
        if !members.is_empty() {
            let mut stats = StatTotals::from_charm(rep);
            if !active_pr {
                stats.res[3] = 0;
            }
            groups.push(CharmGroup::Multi {
                members,
                size,
                stats,
            });
        }
    }

    let group_sort_key = |g: &CharmGroup| -> (i64, i32, i32, i32, i32, i32, i32) {
        match g {
            CharmGroup::Unique { options, .. } => {
                let rep_idx = options[0];
                let ch = pool[rep_idx];
                let sz = i64::from(ch.size.max(1));
                let mv = i64::from(main_val_of(ch));
                let feas = ch.str_bonus.max(0)
                    + ch.dex_bonus.max(0)
                    + ch.fhr.max(0)
                    + ch.fr.max(0)
                    + ch.lr.max(0)
                    + ch.cr.max(0)
                    + if active_pr { ch.pr.max(0) } else { 0 };
                (
                    mv * 1000 / sz,
                    feas,
                    -ch.size,
                    charm_eff_life(ch, class),
                    charm_eff_mana(ch, class),
                    ch.frw,
                    -(rep_idx as i32),
                )
            }
            CharmGroup::Multi {
                members,
                size,
                stats,
            } => {
                let rep_idx = members[0];
                let ch = pool[rep_idx];
                let mv = i64::from(main_val_of(ch));
                let feas = stats.str_bonus.max(0)
                    + stats.dex_bonus.max(0)
                    + stats.fhr.max(0)
                    + stats.res.iter().map(|&r| r.max(0)).sum::<i32>();
                (
                    mv * 1000 / i64::from(*size),
                    feas,
                    -*size,
                    charm_eff_life(ch, class),
                    charm_eff_mana(ch, class),
                    ch.frw,
                    -(rep_idx as i32),
                )
            }
        }
    };
    groups.sort_by_key(|g| std::cmp::Reverse(group_sort_key(g)));

    let tail_start = if is_res_mode(mode)
        || matches!(
            mode,
            SearchMode::Lk | SearchMode::MaxLife | SearchMode::Survival
        ) {
        groups.len()
    } else {
        groups
            .iter()
            .rposition(|g| match g {
                CharmGroup::Unique { options, .. } => {
                    options.iter().any(|&i| main_val_of(pool[i]) > 0)
                }
                CharmGroup::Multi { members, .. } => {
                    members.first().is_some_and(|&i| main_val_of(pool[i]) > 0)
                }
            })
            .map_or(0, |last_main| last_main + 1)
    };

    let mut suf_pos_axes = vec![[0i32; 9]; groups.len() + 1];
    let mut suf_neg_res = vec![[0i32; 4]; groups.len() + 1];
    let mut suf_pos = StatTotals::default();
    for i in (0..groups.len()).rev() {
        let gp = groups[i].max_pos_total();
        suf_pos = suf_pos.add_scaled(gp, 1);
        suf_pos_axes[i] = [
            suf_pos.str_bonus,
            suf_pos.dex_bonus,
            suf_pos.fhr,
            suf_pos.res[0],
            suf_pos.res[1],
            suf_pos.res[2],
            suf_pos.res[3],
            suf_pos.frw,
            suf_pos.mf,
        ];
        let gn = groups[i].min_neg_res();
        for r in 0..4 {
            suf_neg_res[i][r] = suf_neg_res[i + 1][r] + gn[r];
        }
    }

    let ub_axes: [SuffixUbTable; 9] = [
        SuffixUbTable::build(
            &groups,
            pool,
            Some(&pure_axes[0].best_gain),
            max_slots,
            |ch| ch.str_bonus,
        ),
        SuffixUbTable::build(
            &groups,
            pool,
            Some(&pure_axes[1].best_gain),
            max_slots,
            |ch| ch.dex_bonus,
        ),
        SuffixUbTable::build(
            &groups,
            pool,
            Some(&pure_axes[2].best_gain),
            max_slots,
            |ch| ch.fhr,
        ),
        SuffixUbTable::build(
            &groups,
            pool,
            Some(&pure_axes[3].best_gain),
            max_slots,
            |ch| ch.fr,
        ),
        SuffixUbTable::build(
            &groups,
            pool,
            Some(&pure_axes[4].best_gain),
            max_slots,
            |ch| ch.lr,
        ),
        SuffixUbTable::build(
            &groups,
            pool,
            Some(&pure_axes[5].best_gain),
            max_slots,
            |ch| ch.cr,
        ),
        if active_pr {
            SuffixUbTable::build(
                &groups,
                pool,
                Some(&pure_axes[6].best_gain),
                max_slots,
                |ch| ch.pr,
            )
        } else {
            SuffixUbTable::build(&groups, pool, None, max_slots, |_| 0)
        },
        SuffixUbTable::build(
            &groups,
            pool,
            Some(&pure_axes[7].best_gain),
            max_slots,
            |ch| ch.frw,
        ),
        SuffixUbTable::build(
            &groups,
            pool,
            Some(&pure_axes[8].best_gain),
            max_slots,
            |ch| ch.mf,
        ),
    ];
    let ub_skills = SuffixUbTable::build(&groups, pool, None, max_slots, |ch| ch.skills_total());

    let order_str = sorted_ub_entries(&groups, pool, &pure_items[0], |ch| ch.str_bonus);
    let order_dex = sorted_ub_entries(&groups, pool, &pure_items[1], |ch| ch.dex_bonus);
    let order_fhr = sorted_ub_entries(&groups, pool, &pure_items[2], |ch| ch.fhr);
    let order_frw = sorted_ub_entries(&groups, pool, &pure_items[7], |ch| ch.frw);
    let order_res = [
        sorted_ub_entries(&groups, pool, &pure_items[3], |ch| ch.fr),
        sorted_ub_entries(&groups, pool, &pure_items[4], |ch| ch.lr),
        sorted_ub_entries(&groups, pool, &pure_items[5], |ch| ch.cr),
        if active_pr {
            sorted_ub_entries(&groups, pool, &pure_items[6], |ch| ch.pr)
        } else {
            Vec::new()
        },
    ];
    let mut pure_res_all: Vec<(usize, &CharmSpec, i32)> = Vec::new();
    #[cfg(test)]
    let mut pure_res_ub_items: [Vec<(i32, i32, i32)>; 4] = Default::default();
    for r in 0..4 {
        if r == 3 && !active_pr {
            continue;
        }
        #[cfg(test)]
        let mut by_val_size: BTreeMap<(i32, i32), i32> = BTreeMap::new();
        for &(idx, ch, val) in &pure_items[3 + r] {
            pure_res_all.push((idx, ch, val));
            #[cfg(test)]
            {
                *by_val_size.entry((val, ch.size.max(1))).or_insert(0) += 1;
            }
        }
        #[cfg(test)]
        {
            pure_res_ub_items[r] = by_val_size
                .into_iter()
                .map(|((val, sz), cnt)| (val, sz, cnt))
                .collect();
        }
    }
    let order_res_total_all = sorted_ub_entries(&groups, pool, &pure_res_all, |ch| {
        ch.fr.max(0) + ch.lr.max(0) + ch.cr.max(0) + if active_pr { ch.pr.max(0) } else { 0 }
    });
    let order_skills = sorted_ub_entries(&groups, pool, &[], |ch| ch.skills_total());
    let order_mf = sorted_ub_entries(&groups, pool, &pure_items[8], |ch| ch.mf);

    let axis_orders: [&[UbGroupEntry]; 9] = [
        &order_str,
        &order_dex,
        &order_fhr,
        &order_res[0],
        &order_res[1],
        &order_res[2],
        &order_res[3],
        &order_frw,
        &order_mf,
    ];
    let axis_w: [i64; 9] = std::array::from_fn(|d| {
        // Choose the largest integer weight w such that every pure charm (v, s) on axis d
        // satisfies w * v <= JOINT_W * s. When no pure charms exist on axis d, scale from
        // the best non-pure entry (invariant holds vacuously).
        let mut best_v = 0i64;
        let mut best_s = 1i64;
        for &(_, ch, val) in &pure_items[d] {
            let v = i64::from(val);
            let s = i64::from(ch.size.max(1));
            if v > 0 && v * best_s > best_v * s {
                best_v = v;
                best_s = s;
            }
        }
        if best_v == 0
            && let Some(e) = axis_orders[d].first()
            && e.val > 0
        {
            best_v = i64::from(e.val);
            best_s = i64::from(e.size.max(1));
        }
        if best_v > 0 {
            (JOINT_W * best_s) / best_v
        } else {
            JOINT_W
        }
    });

    let mut joint_surplus_groups: Vec<GroupJointUb> = Vec::new();
    let mut joint_surplus_start: Vec<usize> = Vec::with_capacity(groups.len() + 1);
    let mut joint_surplus_max_each: Vec<i64> = Vec::new();
    let mut joint_w_overflow = false;
    let mut res_ub_groups: Vec<ResUbGroup> = Vec::new();
    let mut res_ub_start: Vec<usize> = Vec::with_capacity(groups.len() + 1);
    for g in &groups {
        joint_surplus_start.push(joint_surplus_groups.len());
        res_ub_start.push(res_ub_groups.len());
        let (raw, size, count) = match g {
            CharmGroup::Unique {
                max_pos, min_size, ..
            } => (*max_pos, (*min_size).max(1), 1),
            CharmGroup::Multi {
                members,
                size,
                stats,
            } => (stats.clamp_non_neg(), (*size).max(1), members.len() as i32),
        };
        if raw.res[0] > 0 || raw.res[1] > 0 || raw.res[2] > 0 || raw.res[3] > 0 {
            res_ub_groups.push(ResUbGroup {
                res: raw.res,
                size,
                count,
                cap: size * count,
                mul: res_density_mul(size),
            });
        }
        let gains = [
            raw.str_bonus,
            raw.dex_bonus,
            raw.fhr,
            raw.res[0],
            raw.res[1],
            raw.res[2],
            raw.res[3],
            raw.frw,
            raw.mf,
        ];
        let mut axis_mask = 0u16;
        let mut v_max: i64 = 0;
        let mut w_gains = [0u32; 9];
        for (d, &val) in gains.iter().enumerate() {
            if val > 0 {
                axis_mask |= 1 << d;
                let wv = axis_w[d] * i64::from(val);
                if let Ok(wv_u32) = u32::try_from(wv) {
                    w_gains[d] = wv_u32;
                } else {
                    joint_w_overflow = true;
                }
                v_max += wv;
            }
        }
        let base = JOINT_W * i64::from(size);
        if v_max > base && count > 0 {
            joint_surplus_groups.push(GroupJointUb {
                w_gains,
                axis_mask,
                size,
                count,
            });
            joint_surplus_max_each.push((v_max - base) * i64::from(count));
        }
    }
    joint_surplus_start.push(joint_surplus_groups.len());
    res_ub_start.push(res_ub_groups.len());
    // Append grouped pure single-res charms at the tail so every `res_ub_start[min_g_idx]..`
    // slice includes them in `max_res_gain_ub`.
    for r in 0..4 {
        if r == 3 && !active_pr {
            continue;
        }
        let mut by_val_size: BTreeMap<(i32, i32), i32> = BTreeMap::new();
        for &(_, ch, val) in &pure_items[3 + r] {
            *by_val_size.entry((val, ch.size.max(1))).or_insert(0) += 1;
        }
        for ((val, size), count) in by_val_size {
            let mut res = [0i32; 4];
            res[r] = val;
            res_ub_groups.push(ResUbGroup {
                res,
                size,
                count,
                cap: size * count,
                mul: res_density_mul(size),
            });
        }
    }
    let mut joint_surplus_suf_max = vec![0i64; joint_surplus_groups.len() + 1];
    for i in (0..joint_surplus_groups.len()).rev() {
        joint_surplus_suf_max[i] = joint_surplus_suf_max[i + 1] + joint_surplus_max_each[i];
    }

    NonDpsIndex {
        groups,
        tail_start,
        pure_axes,
        axis_w,
        joint_surplus_groups,
        joint_surplus_start,
        joint_surplus_suf_max,
        joint_w_overflow,
        res_ub_groups,
        res_ub_start,
        suf_pos_axes,
        suf_neg_res,
        ub_axes,
        ub_skills,
        order_str,
        order_dex,
        order_fhr,
        order_frw,
        order_res,
        order_res_total_all,
        #[cfg(test)]
        pure_res_ub_items,
        order_skills,
        order_mf,
    }
}

pub(super) struct DpsIndex {
    pub(super) groups: Vec<CharmGroup>,
    pub(super) suf_pos: Vec<StatTotals>,
    pub(super) min_size: Vec<i32>,
    pub(super) order_all_skills: Vec<UbGroupEntry>,
    pub(super) order_class_skills: Vec<UbGroupEntry>,
    pub(super) order_action_skills: Vec<UbGroupEntry>,
    pub(super) order_aura_skills: Vec<UbGroupEntry>,
    pub(super) order_str: Vec<UbGroupEntry>,
    pub(super) order_dex: Vec<UbGroupEntry>,
    pub(super) order_ar: Vec<UbGroupEntry>,
    pub(super) order_phys: Vec<UbGroupEntry>,
    pub(super) order_fire: Vec<UbGroupEntry>,
    pub(super) order_elem: Vec<UbGroupEntry>,
    pub(super) order_psn: Vec<UbGroupEntry>,
    pub(super) order_res: [Vec<UbGroupEntry>; 4],
    pub(super) order_res_total: Vec<UbGroupEntry>,
    pub(super) order_ele_res_total: Vec<UbGroupEntry>,
    pub(super) order_life: Vec<UbGroupEntry>,
    pub(super) order_vit_life: Vec<UbGroupEntry>,
    pub(super) order_fhr: Vec<UbGroupEntry>,
    pub(super) order_frw: Vec<UbGroupEntry>,
    pub(super) order_mf: Vec<UbGroupEntry>,
    pub(super) group_has_util: Vec<bool>,
    pub(super) pure_dps: PureDpsSolver,
    pub(super) pure_str: PureAxisDp,
    pub(super) nd_res_at: Vec<[i32; 4]>,
    pub(super) nd_res_total_at: Vec<i32>,
    pub(super) nd_ele_res_total_at: Vec<i32>,
    pub(super) nd_life_at: Vec<i32>,
    pub(super) nd_vit_life_at: Vec<i32>,
    pub(super) nd_fhr_at: Vec<i32>,
    pub(super) nd_frw_at: Vec<i32>,
    pub(super) nd_mf_at: Vec<i32>,
}

pub(super) struct DpsRefiner<'a> {
    pub(super) index: Arc<DpsIndex>,
    pub(super) non_dps_solver: CharmSolver<'a>,
}

fn build_dps_refiner<'a>(
    pool: &[&'a CharmSpec],
    c: &'a BuildConstraints,
    max_slots: i32,
) -> DpsRefiner<'a> {
    let class = c.character.char_class;
    let caster_mode = c.offense.uses_caster_dps(c);
    let is_smite = c.offense == crate::dps::OffenseProfile::Smite;
    let is_pure_dps = |ch: &CharmSpec| {
        !caster_mode
            && !is_smite
            && (ch.ar > 0
                || ch.flat_phys_2x.is_positive()
                || ch.flat_fire_2x.is_positive()
                || ch.flat_elem_2x.is_positive()
                || ch.psn_dps_2x.is_positive())
            && ch.ar >= 0
            && ch.flat_phys_2x >= Half::ZERO
            && ch.flat_fire_2x >= Half::ZERO
            && ch.flat_elem_2x >= Half::ZERO
            && ch.psn_dps_2x >= Half::ZERO
            && ch.unique_id.is_none()
            && ch.size > 0
            && ch.fhr == 0
            && ch.fr == 0
            && ch.lr == 0
            && ch.cr == 0
            && ch.pr == 0
            && ch.mf == 0
            && ch.life == 0
            && ch.mana == 0
            && ch.vit == 0
            && ch.ene == 0
            && ch.frw == 0
            && ch.str_bonus == 0
            && ch.dex_bonus == 0
            && ch.skills_total() == 0
    };
    let is_pure_smite_str = |ch: &CharmSpec| {
        !caster_mode
            && is_smite
            && ch.str_bonus > 0
            && ch.dex_bonus == 0
            && ch.skills_total() == 0
            && ch.unique_id.is_none()
            && ch.size > 0
            && ch.fhr == 0
            && ch.fr == 0
            && ch.lr == 0
            && ch.cr == 0
            && ch.pr == 0
            && ch.mf == 0
            && ch.life == 0
            && ch.mana == 0
            && ch.vit == 0
            && ch.ene == 0
            && ch.frw == 0
    };
    let is_dps_stat = |ch: &CharmSpec| {
        if caster_mode {
            ch.skills_total() > 0
        } else {
            ch.dex_bonus > 0
                || ch.str_bonus > 0
                || ch.skills_total() > 0
                || (!is_smite
                    && (ch.ar > 0
                        || ch.flat_phys_2x.is_positive()
                        || ch.flat_fire_2x.is_positive()
                        || ch.flat_elem_2x.is_positive()
                        || ch.psn_dps_2x.is_positive()))
        }
    };
    let dps_uids: HashSet<i32> = pool
        .iter()
        .filter(|&&ch| is_dps_stat(ch))
        .filter_map(|ch| ch.unique_id)
        .collect();

    let mut pure_dps_indices: Vec<usize> = Vec::new();
    let mut pure_str_items: Vec<(usize, &'a CharmSpec, i32)> = Vec::new();
    let mut dps_unique_map: BTreeMap<i32, Vec<usize>> = BTreeMap::new();
    let mut dps_multi_map: BTreeMap<[i32; 19], Vec<usize>> = BTreeMap::new();
    let mut non_dps_pool: Vec<&'a CharmSpec> = Vec::new();

    let active_pr = !c.ignore_pr;
    let multi_key = |ch: &CharmSpec| {
        [
            ch.size,
            ch.fhr,
            ch.frw,
            ch.fr,
            ch.lr,
            ch.cr,
            if active_pr { ch.pr } else { 0 },
            ch.mf,
            ch.str_bonus,
            ch.dex_bonus,
            ch.all_skills,
            ch.skills,
            ch.action_skills,
            ch.aura_skills,
            if is_smite { 0 } else { ch.ar },
            if is_smite { 0 } else { ch.flat_phys_2x.raw() },
            if is_smite { 0 } else { ch.flat_fire_2x.raw() },
            if is_smite { 0 } else { ch.flat_elem_2x.raw() },
            if is_smite { 0 } else { ch.psn_dps_2x.raw() },
        ]
    };

    for (idx, &ch) in pool.iter().enumerate() {
        if is_pure_dps(ch) {
            pure_dps_indices.push(idx);
        } else if is_pure_smite_str(ch) {
            pure_str_items.push((idx, ch, ch.str_bonus));
        } else if is_dps_stat(ch) || matches!(ch.unique_id, Some(u) if dps_uids.contains(&u)) {
            if let Some(uid) = ch.unique_id {
                dps_unique_map.entry(uid).or_default().push(idx);
            } else {
                dps_multi_map.entry(multi_key(ch)).or_default().push(idx);
            }
        } else {
            non_dps_pool.push(ch);
        }
    }

    let super::dp::PureDpsBuild {
        solver: pure_dps,
        ub_items: pure_dps_ub_items,
        overflow,
    } = PureDpsSolver::build(pool, &pure_dps_indices, max_slots);
    let pure_str = PureAxisDp::build(&pure_str_items, max_slots, class, false);
    for idx in overflow {
        dps_multi_map
            .entry(multi_key(pool[idx]))
            .or_default()
            .push(idx);
    }
    let mut dps_groups: Vec<CharmGroup> = Vec::new();
    for (_, mut opts) in dps_unique_map {
        opts.sort_by(|&a, &b| {
            let key_of = |ch: &CharmSpec| {
                (
                    ch.skills_total(),
                    if is_smite { 0 } else { ch.ar },
                    ch.dex_bonus,
                    ch.str_bonus,
                    ch.fr + ch.lr + ch.cr + if active_pr { ch.pr } else { 0 },
                    charm_eff_life(ch, class),
                    charm_eff_mana(ch, class),
                )
            };
            key_of(pool[b]).cmp(&key_of(pool[a]))
        });
        let mut max_pos = StatTotals::default();
        let mut min_neg_res = [0i32; 4];
        let mut min_size = i32::MAX;
        for &i in &opts {
            let ch = pool[i];
            max_pos = max_pos.max_each(StatTotals::from_charm(ch).clamp_non_neg());
            min_neg_res[0] = min_neg_res[0].min(ch.fr.min(0));
            min_neg_res[1] = min_neg_res[1].min(ch.lr.min(0));
            min_neg_res[2] = min_neg_res[2].min(ch.cr.min(0));
            min_neg_res[3] = min_neg_res[3].min(ch.pr.min(0));
            min_size = min_size.min(ch.size.max(1));
        }
        dps_groups.push(CharmGroup::Unique {
            options: opts,
            max_pos,
            min_size,
            min_neg_res,
        });
    }
    for (_, mut members) in dps_multi_map {
        let member_tie = |ch: &CharmSpec| {
            (
                charm_eff_life(ch, class),
                ch.life,
                charm_eff_mana(ch, class),
                ch.mana,
            )
        };
        members.sort_by(|&a, &b| member_tie(pool[b]).cmp(&member_tie(pool[a])));
        let rep = pool[members[0]];
        let size = rep.size.max(1);
        let max_copies = (max_slots / size).max(0) as usize;
        members.truncate(max_copies);
        if !members.is_empty() {
            dps_groups.push(CharmGroup::Multi {
                members,
                size,
                stats: StatTotals::from_charm(rep),
            });
        }
    }
    dps_groups.sort_by_key(|g| {
        let (mv, sz, idx, st) = match g {
            CharmGroup::Unique {
                options,
                max_pos,
                min_size,
                ..
            } => {
                let ch = pool[options[0]];
                (
                    ch.skills_total() * 1000
                        + ch.dex_bonus * 10
                        + ch.str_bonus * 5
                        + if is_smite {
                            0
                        } else {
                            ch.ar
                                + ch.flat_phys_2x.raw() * 10
                                + ch.flat_fire_2x.raw() * 5
                                + ch.flat_elem_2x.raw() * 5
                                + ch.psn_dps_2x.raw() * 3
                        },
                    (*min_size).max(1),
                    options[0],
                    *max_pos,
                )
            }
            CharmGroup::Multi {
                members,
                size,
                stats,
            } => {
                let ch = pool[members[0]];
                (
                    ch.skills_total() * 1000
                        + ch.dex_bonus * 10
                        + ch.str_bonus * 5
                        + if is_smite {
                            0
                        } else {
                            ch.ar
                                + ch.flat_phys_2x.raw() * 10
                                + ch.flat_fire_2x.raw() * 5
                                + ch.flat_elem_2x.raw() * 5
                                + ch.psn_dps_2x.raw() * 3
                        },
                    (*size).max(1),
                    members[0],
                    *stats,
                )
            }
        };
        std::cmp::Reverse((
            mv * 1000 / sz,
            st.res.iter().map(|&r| r.max(0)).sum::<i32>() + st.fhr.max(0),
            -sz,
            -(idx as i32),
        ))
    });
    let has_util = |ch: &CharmSpec| {
        ch.life > 0
            || ch.mana > 0
            || ch.vit > 0
            || ch.ene > 0
            || ch.fhr > 0
            || ch.frw > 0
            || ch.mf > 0
            || ch.fr != 0
            || ch.lr != 0
            || ch.cr != 0
            || (active_pr && ch.pr != 0)
    };
    let mut dps_group_has_util = Vec::with_capacity(dps_groups.len());
    for g in &dps_groups {
        let indices: &[usize] = match g {
            CharmGroup::Unique { options, .. } => options,
            CharmGroup::Multi { members, .. } => members,
        };
        dps_group_has_util.push(indices.iter().any(|&i| has_util(pool[i])));
    }
    let mut suf_pos = vec![StatTotals::default(); dps_groups.len() + 1];
    let mut min_size = vec![i32::MAX; dps_groups.len() + 1];
    suf_pos[dps_groups.len()].str_bonus = pure_str.max_gain;
    for i in (0..dps_groups.len()).rev() {
        let gp = dps_groups[i].max_pos_total();
        suf_pos[i] = suf_pos[i + 1].add_scaled(gp, 1);
        let g_sz = match &dps_groups[i] {
            CharmGroup::Unique { min_size, .. } => *min_size,
            CharmGroup::Multi { size, .. } => *size,
        };
        min_size[i] = min_size[i + 1].min(g_sz);
    }
    let order_all_skills = sorted_ub_entries(&dps_groups, pool, &[], |ch| ch.all_skills);
    let order_class_skills = sorted_ub_entries(&dps_groups, pool, &[], |ch| ch.skills);
    let order_action_skills = sorted_ub_entries(&dps_groups, pool, &[], |ch| ch.action_skills);
    let order_aura_skills = sorted_ub_entries(&dps_groups, pool, &[], |ch| ch.aura_skills);
    let order_str = sorted_ub_entries(&dps_groups, pool, &pure_str_items, |ch| ch.str_bonus);
    let order_dex = sorted_ub_entries(&dps_groups, pool, &[], |ch| ch.dex_bonus);
    let order_ar = sorted_ub_entries(&dps_groups, pool, &pure_dps_ub_items, |ch| {
        if is_smite { 0 } else { ch.ar }
    });
    let order_phys = sorted_ub_entries(&dps_groups, pool, &pure_dps_ub_items, |ch| {
        if is_smite { 0 } else { ch.flat_phys_2x.raw() }
    });
    let order_fire = sorted_ub_entries(&dps_groups, pool, &pure_dps_ub_items, |ch| {
        if is_smite { 0 } else { ch.flat_fire_2x.raw() }
    });
    let order_elem = sorted_ub_entries(&dps_groups, pool, &pure_dps_ub_items, |ch| {
        if is_smite { 0 } else { ch.flat_elem_2x.raw() }
    });
    let order_psn = sorted_ub_entries(&dps_groups, pool, &pure_dps_ub_items, |ch| {
        if is_smite { 0 } else { ch.psn_dps_2x.raw() }
    });
    let order_res = [
        sorted_ub_entries(&dps_groups, pool, &[], |ch| ch.fr),
        sorted_ub_entries(&dps_groups, pool, &[], |ch| ch.lr),
        sorted_ub_entries(&dps_groups, pool, &[], |ch| ch.cr),
        sorted_ub_entries(&dps_groups, pool, &[], |ch| ch.pr),
    ];
    let order_res_total = sorted_ub_entries(&dps_groups, pool, &[], |ch| {
        ch.fr.max(0) + ch.lr.max(0) + ch.cr.max(0) + if active_pr { ch.pr.max(0) } else { 0 }
    });
    let order_ele_res_total = sorted_ub_entries(&dps_groups, pool, &[], |ch| {
        ch.fr.max(0) + ch.lr.max(0) + ch.cr.max(0)
    });
    let order_life = sorted_ub_entries(&dps_groups, pool, &[], |ch| ch.life.max(0));
    let order_vit_life = sorted_ub_entries(&dps_groups, pool, &[], |ch| {
        class.life_per_vit(ch.vit.max(0))
    });
    let order_fhr = sorted_ub_entries(&dps_groups, pool, &[], |ch| ch.fhr);
    let order_frw = sorted_ub_entries(&dps_groups, pool, &[], |ch| ch.frw);
    let order_mf = sorted_ub_entries(&dps_groups, pool, &[], |ch| ch.mf);
    let non_dps_mode = match c.mode {
        SearchMode::Leveling | SearchMode::LevelingRes | SearchMode::Survival => {
            if crate::objective::uses_uber_death_cost(c)
                && !crate::objective::is_phys_poison_uber(c)
            {
                SearchMode::MaxRes
            } else {
                SearchMode::LevelingRes
            }
        }
        SearchMode::MfSpeed => SearchMode::Mf,
        other => other,
    };
    let non_dps_solver = CharmSolver::new_inner(&non_dps_pool, c, non_dps_mode, false);
    let slots_len = (max_slots.max(0) as usize) + 1;
    let nd_res_at: Vec<[i32; 4]> = (0..slots_len)
        .map(|s| {
            let si = s as i32;
            [
                eval_sorted_ub(&non_dps_solver.non_dps.order_res[0], 0, si),
                eval_sorted_ub(&non_dps_solver.non_dps.order_res[1], 0, si),
                eval_sorted_ub(&non_dps_solver.non_dps.order_res[2], 0, si),
                eval_sorted_ub(&non_dps_solver.non_dps.order_res[3], 0, si),
            ]
        })
        .collect();
    let nd_res_total_at: Vec<i32> = (0..slots_len)
        .map(|s| eval_sorted_ub(&non_dps_solver.non_dps.order_res_total_all, 0, s as i32))
        .collect();
    let nd_ele_res_total_at: Vec<i32> = (0..slots_len)
        .map(|s| {
            super::greedy::charm_stat_ub(&non_dps_pool, s as i32, |ch| {
                ch.fr.max(0) + ch.lr.max(0) + ch.cr.max(0)
            })
        })
        .collect();
    let nd_life_at: Vec<i32> = (0..slots_len)
        .map(|s| super::greedy::charm_stat_ub(&non_dps_pool, s as i32, |ch| ch.life.max(0)))
        .collect();
    let nd_vit_life_at: Vec<i32> = (0..slots_len)
        .map(|s| {
            super::greedy::charm_stat_ub(&non_dps_pool, s as i32, |ch| {
                class.life_per_vit(ch.vit.max(0))
            })
        })
        .collect();
    let nd_fhr_at: Vec<i32> = (0..slots_len)
        .map(|s| eval_sorted_ub(&non_dps_solver.non_dps.order_fhr, 0, s as i32))
        .collect();
    let nd_frw_at: Vec<i32> = (0..slots_len)
        .map(|s| super::greedy::charm_stat_ub(&non_dps_pool, s as i32, |ch| ch.frw.max(0)))
        .collect();
    let nd_mf_at: Vec<i32> = (0..slots_len)
        .map(|s| eval_sorted_ub(&non_dps_solver.non_dps.order_mf, 0, s as i32))
        .collect();

    DpsRefiner {
        index: Arc::new(DpsIndex {
            groups: dps_groups,
            suf_pos,
            min_size,
            order_all_skills,
            order_class_skills,
            order_action_skills,
            order_aura_skills,
            order_str,
            order_dex,
            order_ar,
            order_phys,
            order_fire,
            order_elem,
            order_psn,
            order_res,
            order_res_total,
            order_ele_res_total,
            order_life,
            order_vit_life,
            order_fhr,
            order_frw,
            order_mf,
            group_has_util: dps_group_has_util,
            pure_dps,
            pure_str,
            nd_res_at,
            nd_res_total_at,
            nd_ele_res_total_at,
            nd_life_at,
            nd_vit_life_at,
            nd_fhr_at,
            nd_frw_at,
            nd_mf_at,
        }),
        non_dps_solver,
    }
}
