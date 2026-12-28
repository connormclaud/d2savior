use std::collections::{BTreeMap, HashSet};

use crate::eval::{base_res_caps, res_caps};
use crate::stats::Stats;
#[cfg(test)]
use crate::stats::compute_effective_gear_stats;
#[cfg(test)]
use crate::types::ItemSpec;
use crate::types::{BuildConstraints, CharClass, CharmSpec, SearchMode};

pub(super) fn is_res_mode(mode: SearchMode) -> bool {
    matches!(
        mode,
        SearchMode::MaxRes | SearchMode::LevelingRes | SearchMode::Survival
    )
}

pub(super) fn res_opt_caps(caps: [i32; 4], mode: SearchMode, c: &BuildConstraints) -> [i32; 4] {
    match mode {
        SearchMode::MaxRes => [
            caps[0],
            caps[1],
            caps[2],
            if c.ignore_pr { -10_000 } else { caps[3] },
        ],
        SearchMode::LevelingRes | SearchMode::Leveling | SearchMode::Survival => {
            let bc = base_res_caps(c);
            [
                caps[0].min(bc.0),
                caps[1].min(bc.1),
                caps[2].min(bc.2),
                if c.ignore_pr {
                    -10_000
                } else {
                    caps[3].min(bc.3)
                },
            ]
        }
        _ => [0; 4],
    }
}

pub(super) struct CharmState<'a, 'b> {
    pool: &'b [&'a CharmSpec],
    rem: Vec<bool>,
    used: i32,
    max_slots: i32,
    cur_fhr: i32,
    cur_res: [i32; 4],
    cur_str: i32,
    cur_dex: i32,
    cur_frw: i32,
    cur_mf: i32,
    pub(super) chosen_indices: Vec<usize>,
    unique_ids: [i32; 16],
    unique_len: usize,
    unique_overflow: Vec<i32>,
}

impl<'a, 'b> CharmState<'a, 'b> {
    pub(super) fn new(pool: &'b [&'a CharmSpec], max_slots: i32, leaf: Stats) -> Self {
        Self {
            pool,
            rem: vec![true; pool.len()],
            used: 0,
            max_slots,
            cur_fhr: leaf.fhr,
            cur_res: [leaf.fr, leaf.lr, leaf.cr, leaf.pr],
            cur_str: leaf.str_bonus,
            cur_dex: leaf.dex_bonus,
            cur_frw: leaf.frw,
            cur_mf: leaf.mf,
            chosen_indices: Vec::with_capacity(max_slots.max(0) as usize),
            unique_ids: [0; 16],
            unique_len: 0,
            unique_overflow: Vec::new(),
        }
    }

    pub(super) fn from_buffers(
        pool: &'b [&'a CharmSpec],
        max_slots: i32,
        leaf: Stats,
        mut rem: Vec<bool>,
        mut chosen_indices: Vec<usize>,
    ) -> Self {
        rem.clear();
        rem.resize(pool.len(), true);
        chosen_indices.clear();
        let cap = max_slots.max(0) as usize;
        if chosen_indices.capacity() < cap {
            chosen_indices.reserve(cap - chosen_indices.len());
        }
        Self {
            pool,
            rem,
            used: 0,
            max_slots,
            cur_fhr: leaf.fhr,
            cur_res: [leaf.fr, leaf.lr, leaf.cr, leaf.pr],
            cur_str: leaf.str_bonus,
            cur_dex: leaf.dex_bonus,
            cur_frw: leaf.frw,
            cur_mf: leaf.mf,
            chosen_indices,
            unique_ids: [0; 16],
            unique_len: 0,
            unique_overflow: Vec::new(),
        }
    }

    pub(super) fn into_buffers(self) -> (Vec<bool>, Vec<usize>) {
        (self.rem, self.chosen_indices)
    }

    #[inline]
    pub(super) fn forbid_unique_id(&mut self, uid: i32) {
        if self.has_unique_id(uid) {
            return;
        }
        if self.unique_len < self.unique_ids.len() {
            self.unique_ids[self.unique_len] = uid;
            self.unique_len += 1;
        } else {
            self.unique_overflow.push(uid);
        }
    }

    #[inline]
    fn has_unique_id(&self, uid: i32) -> bool {
        self.unique_ids[..self.unique_len].contains(&uid)
            || (!self.unique_overflow.is_empty() && self.unique_overflow.contains(&uid))
    }

    #[inline]
    fn can_pick(&self, idx: usize) -> bool {
        let c = self.pool[idx];
        self.rem[idx]
            && self.used + c.size <= self.max_slots
            && !matches!(c.unique_id, Some(uid) if self.has_unique_id(uid))
    }

    #[inline]
    fn preserves_res_targets(&self, idx: usize, targets: [i32; 4]) -> bool {
        let c = self.pool[idx];
        let deltas = [c.fr, c.lr, c.cr, c.pr];
        (0..4).all(|i| self.cur_res[i] < targets[i] || self.cur_res[i] + deltas[i] >= targets[i])
    }

    #[inline]
    fn preserves_res_sum(&self, idx: usize, caps: [i32; 4]) -> bool {
        let c = self.pool[idx];
        let deltas = [c.fr, c.lr, c.cr, c.pr];
        let before: i32 = (0..4).map(|i| self.cur_res[i].min(caps[i])).sum();
        let after: i32 = (0..4)
            .map(|i| (self.cur_res[i] + deltas[i]).min(caps[i]))
            .sum();
        after >= before
    }

    #[inline]
    pub(super) fn pick(&mut self, idx: usize) {
        let c = self.pool[idx];
        self.rem[idx] = false;
        self.used += c.size;
        self.cur_str += c.str_bonus;
        self.cur_dex += c.dex_bonus;
        self.cur_fhr += c.fhr;
        self.cur_frw += c.frw;
        self.cur_mf += c.mf;
        self.cur_res[0] += c.fr;
        self.cur_res[1] += c.lr;
        self.cur_res[2] += c.cr;
        self.cur_res[3] += c.pr;
        if let Some(uid) = c.unique_id {
            self.forbid_unique_id(uid);
        }
        self.chosen_indices.push(idx);
    }
}

const SCORE_TIE_EPS: f64 = 1e-9;

#[inline]
fn score_better(score: f64, size: i32, best_score: f64, best_size: i32) -> bool {
    if score > best_score + SCORE_TIE_EPS {
        true
    } else if best_size != i32::MAX && (score - best_score).abs() <= SCORE_TIE_EPS {
        size < best_size
    } else {
        false
    }
}

#[derive(Clone, Copy)]
struct BaseFillerEntry {
    idx: usize,
    score: f64,
    size: i32,
    has_neg_res: bool,
}

#[derive(Clone, Copy)]
struct ResFillerEntry {
    idx: usize,
    base_num: f64,
    size: i32,
    size_f: f64,
    has_neg_res: bool,
}

#[derive(Clone, Copy)]
struct PosResEntry {
    idx: usize,
    fr: i32,
    lr: i32,
    cr: i32,
    pr: i32,
    size: i32,
    size_f: f64,
    mf: f64,
    skills: f64,
    life_bonus: f64,
}

/// Pre-sorted immutable filler indices built once per `CharmSolver` and shared across workers.
pub(super) struct GreedyFillerIndex {
    mf_order: Vec<usize>,
    sk_order: Vec<usize>,
    frw_order: Vec<usize>,
    pr_filler_weight: f64,
    pub(super) has_zero_size: bool,
    pure_base_order: Vec<BaseFillerEntry>,
    all_base_order: Vec<BaseFillerEntry>,
    res_affecting: Vec<ResFillerEntry>,
    pos_res_entries: Vec<PosResEntry>,
}

impl GreedyFillerIndex {
    pub(super) fn build(pool: &[&CharmSpec], c: &BuildConstraints, mode: SearchMode) -> Self {
        let class = c.character.char_class;
        let uses_ar = c.offense.uses_ar();

        let mf_order = if matches!(mode, SearchMode::Mf | SearchMode::MfSpeed) {
            let mut v: Vec<usize> = (0..pool.len()).filter(|&i| pool[i].mf > 0).collect();
            v.sort_by(|&a, &b| {
                let ka = (
                    pool[a].mf * 100 / pool[a].size.max(1),
                    pool[a].skills_total(),
                    pool[a].lr,
                );
                let kb = (
                    pool[b].mf * 100 / pool[b].size.max(1),
                    pool[b].skills_total(),
                    pool[b].lr,
                );
                kb.cmp(&ka)
            });
            v
        } else {
            Vec::new()
        };

        let sk_order = if !matches!(
            mode,
            SearchMode::Speed | SearchMode::Lk | SearchMode::MaxLife
        ) {
            let mut v: Vec<usize> = (0..pool.len())
                .filter(|&i| pool[i].skills_total() > 0)
                .collect();
            v.sort_by(|&a, &b| {
                let ca = pool[a];
                let cb = pool[b];
                let eff =
                    (cb.skills_total() * ca.size.max(1)).cmp(&(ca.skills_total() * cb.size.max(1)));
                eff.then_with(|| {
                    (
                        cb.skills_total(),
                        cb.all_skills,
                        charm_eff_life(cb, class),
                        cb.fr + cb.lr + cb.cr,
                        charm_eff_mana(cb, class),
                    )
                        .cmp(&(
                            ca.skills_total(),
                            ca.all_skills,
                            charm_eff_life(ca, class),
                            ca.fr + ca.lr + ca.cr,
                            charm_eff_mana(ca, class),
                        ))
                })
            });
            v
        } else {
            Vec::new()
        };

        let frw_order = if mode == SearchMode::Speed {
            let mut v: Vec<usize> = (0..pool.len()).filter(|&i| pool[i].frw > 0).collect();
            v.sort_by(|&a, &b| {
                let ca = pool[a];
                let cb = pool[b];
                let eff = (cb.frw * ca.size.max(1)).cmp(&(ca.frw * cb.size.max(1)));
                eff.then_with(|| {
                    (
                        cb.frw,
                        charm_eff_life(cb, class),
                        cb.all_skills,
                        cb.fr + cb.lr + cb.cr,
                    )
                        .cmp(&(
                            ca.frw,
                            charm_eff_life(ca, class),
                            ca.all_skills,
                            ca.fr + ca.lr + ca.cr,
                        ))
                })
            });
            v
        } else {
            Vec::new()
        };

        let pr_filler_weight = if c.ignore_pr {
            0.0
        } else if mode == SearchMode::Power && c.min_pr < base_res_caps(c).3 {
            1e-4
        } else {
            1.2
        };

        let mut pure_base_order = Vec::new();
        let mut all_base_order = Vec::new();
        let mut res_affecting = Vec::new();
        let mut pos_res_entries = Vec::new();
        let mut has_zero_size = false;
        for (idx, &ch) in pool.iter().enumerate() {
            if ch.size <= 0 {
                has_zero_size = true;
            }
            let mut base_num =
                f64::from(charm_eff_life(ch, class)) + f64::from(charm_eff_mana(ch, class)) * 0.4;
            if matches!(mode, SearchMode::Lk | SearchMode::MaxLife) {
                base_num += f64::from(ch.all_skills) * 40.0
                    + f64::from(ch.fhr) * 2.0
                    + f64::from(ch.frw) * 0.1;
            }
            if matches!(mode, SearchMode::Leveling | SearchMode::LevelingRes) {
                base_num += f64::from(ch.frw) * 1.5;
                if uses_ar {
                    base_num += f64::from(ch.ar + ch.dex_bonus * 5) * 1e-4;
                }
            }
            let size_f = f64::from(ch.size.max(1));
            let base_score = base_num / size_f;
            // When `pr_filler_weight > 0.0`, negative PR still penalizes the charm even after
            // `cur_res[3] >= caps[3]` (`0.min(ch.pr) == ch.pr < 0`), matching Phase A.
            let capped_num = if pr_filler_weight > 0.0 && ch.pr < 0 {
                base_num + f64::from(ch.pr) * pr_filler_weight
            } else {
                base_num
            };
            let capped_score = capped_num / size_f;
            let has_neg_res = ch.fr < 0 || ch.lr < 0 || ch.cr < 0 || ch.pr < 0;
            let affects_res =
                ch.fr != 0 || ch.lr != 0 || ch.cr != 0 || (pr_filler_weight > 0.0 && ch.pr != 0);
            if capped_score > 0.0 {
                all_base_order.push(BaseFillerEntry {
                    idx,
                    score: capped_score,
                    size: ch.size,
                    has_neg_res,
                });
            }
            if !affects_res && base_score > 0.0 {
                pure_base_order.push(BaseFillerEntry {
                    idx,
                    score: base_score,
                    size: ch.size,
                    has_neg_res,
                });
            }
            if affects_res {
                res_affecting.push(ResFillerEntry {
                    idx,
                    base_num,
                    size: ch.size,
                    size_f,
                    has_neg_res,
                });
            }
            if ch.fr > 0 || ch.lr > 0 || ch.cr > 0 || ch.pr > 0 {
                pos_res_entries.push(PosResEntry {
                    idx,
                    fr: ch.fr,
                    lr: ch.lr,
                    cr: ch.cr,
                    pr: ch.pr,
                    size: ch.size,
                    size_f,
                    mf: f64::from(ch.mf),
                    skills: f64::from(ch.skills_total()),
                    life_bonus: f64::from(charm_eff_life(ch, class)) * 0.02,
                });
            }
        }
        let sort_base = |a: &BaseFillerEntry, b: &BaseFillerEntry| {
            let qa = (a.score * 1e9).round() as i64;
            let qb = (b.score * 1e9).round() as i64;
            qb.cmp(&qa)
                .then_with(|| a.size.cmp(&b.size))
                .then_with(|| a.idx.cmp(&b.idx))
        };
        pure_base_order.sort_by(sort_base);
        all_base_order.sort_by(sort_base);

        Self {
            mf_order,
            sk_order,
            frw_order,
            pr_filler_weight,
            has_zero_size,
            pure_base_order,
            all_base_order,
            res_affecting,
            pos_res_entries,
        }
    }
}

pub(super) fn charm_eff_life(ch: &CharmSpec, class: CharClass) -> i32 {
    ch.life + class.life_per_vit(ch.vit)
}

pub(super) fn charm_eff_mana(ch: &CharmSpec, class: CharClass) -> i32 {
    ch.mana + class.mana_per_ene(ch.ene)
}

fn greedy_res_loop(
    state: &mut CharmState<'_, '_>,
    targets: [i32; 4],
    weights: [f64; 4],
    mf_weight: f64,
    skill_weight: f64,
    filler: &GreedyFillerIndex,
) {
    loop {
        if !filler.has_zero_size && state.used >= state.max_slots {
            break;
        }
        let deficits = [
            targets[0].saturating_sub(state.cur_res[0]).max(0),
            targets[1].saturating_sub(state.cur_res[1]).max(0),
            targets[2].saturating_sub(state.cur_res[2]).max(0),
            targets[3].saturating_sub(state.cur_res[3]).max(0),
        ];
        if (deficits[0] | deficits[1] | deficits[2] | deficits[3]) == 0 {
            break;
        }
        let mut best_idx = None;
        let mut best_score = 0.0_f64;
        let mut best_size = i32::MAX;
        for e in &filler.pos_res_entries {
            if !state.can_pick(e.idx) {
                continue;
            }
            let gain = f64::from(deficits[0].min(e.fr)) * weights[0]
                + f64::from(deficits[1].min(e.lr)) * weights[1]
                + f64::from(deficits[2].min(e.cr)) * weights[2]
                + f64::from(deficits[3].min(e.pr)) * weights[3];
            if gain > 0.0 {
                let tie_bonus = e.mf * mf_weight + e.skills * skill_weight;
                let score = (gain + tie_bonus + e.life_bonus) / e.size_f;
                if score_better(score, e.size, best_score, best_size) {
                    best_score = score;
                    best_size = e.size;
                    best_idx = Some(e.idx);
                }
            }
        }
        match best_idx {
            Some(idx) => state.pick(idx),
            None => break,
        }
    }
}

pub(crate) fn charm_stat_ub(
    pool: &[&CharmSpec],
    max_slots: i32,
    extract: impl Fn(&CharmSpec) -> i32,
) -> i32 {
    let mut rem_slots = max_slots.max(0);
    if rem_slots == 0 {
        return 0;
    }
    let mut best_unique: BTreeMap<i32, (i32, i32)> = BTreeMap::new();
    let mut entries: Vec<(i32, i32)> = Vec::new();
    let mut ub = 0;
    let mut push_entry = |val: i32, size: i32| {
        if size <= 0 {
            ub += val;
        } else {
            entries.push((val, size));
        }
    };
    for &ch in pool {
        let val = extract(ch);
        if val <= 0 {
            continue;
        }
        if let Some(uid) = ch.unique_id {
            best_unique
                .entry(uid)
                .and_modify(|e| {
                    e.0 = e.0.max(val);
                    e.1 = e.1.min(ch.size);
                })
                .or_insert((val, ch.size));
        } else {
            push_entry(val, ch.size);
        }
    }
    for (val, size) in best_unique.into_values() {
        push_entry(val, size);
    }
    entries
        .sort_by(|a, b| (i64::from(b.0) * i64::from(a.1)).cmp(&(i64::from(a.0) * i64::from(b.1))));
    for (val, sz) in entries {
        if sz <= rem_slots {
            ub += val;
            rem_slots -= sz;
        } else if rem_slots > 0 {
            ub += (val * rem_slots + sz - 1) / sz;
            break;
        }
    }
    ub
}

fn greedy_stat_loop(
    state: &mut CharmState<'_, '_>,
    target: i32,
    cur_of: impl Fn(&CharmState<'_, '_>) -> i32,
    stat_of: impl Fn(&CharmSpec) -> i32,
) {
    while cur_of(state) < target {
        let need = target - cur_of(state);
        let mut best_idx = None;
        let mut best_eff = -1_i32;
        let mut best_sz = 1_i32;
        let mut best_sk = -1_i32;
        let mut best_raw_size = i32::MAX;
        let mut best_val = -1_i32;
        for (idx, c) in state.pool.iter().enumerate() {
            let val = stat_of(c);
            if state.can_pick(idx) && val > 0 {
                let eff = val.min(need);
                let sz = c.size.max(1);
                let better = best_idx.is_none()
                    || (i64::from(eff) * i64::from(best_sz))
                        .cmp(&(i64::from(best_eff) * i64::from(sz)))
                        .then_with(|| c.skills_total().cmp(&best_sk))
                        .then_with(|| best_raw_size.cmp(&c.size))
                        .then_with(|| val.cmp(&best_val))
                        .is_gt();
                if better {
                    best_eff = eff;
                    best_sz = sz;
                    best_sk = c.skills_total();
                    best_raw_size = c.size;
                    best_val = val;
                    best_idx = Some(idx);
                }
            }
        }
        match best_idx {
            Some(idx) => state.pick(idx),
            None => break,
        }
    }
}

pub(super) fn greedy_fill_remaining(
    state: &mut CharmState<'_, '_>,
    c: &BuildConstraints,
    mode: SearchMode,
    caps: [i32; 4],
    res_targets: [i32; 4],
    include_stats_tail: bool,
    filler: &GreedyFillerIndex,
) {
    let is_full = |s: &CharmState<'_, '_>| !filler.has_zero_size && s.used >= s.max_slots;
    if is_full(state) {
        return;
    }
    let pool = state.pool;
    let opt_caps = res_opt_caps(caps, mode, c);
    let pick_ordered = |state: &mut CharmState<'_, '_>, indices: &[usize]| {
        for &idx in indices {
            if is_full(state) {
                break;
            }
            if state.can_pick(idx)
                && state.preserves_res_targets(idx, res_targets)
                && (!is_res_mode(mode) || state.preserves_res_sum(idx, opt_caps))
            {
                state.pick(idx);
            }
        }
    };

    if matches!(mode, SearchMode::Mf | SearchMode::MfSpeed) {
        pick_ordered(state, &filler.mf_order);
        pick_ordered(state, &filler.sk_order);
    } else if mode == SearchMode::Speed {
        pick_ordered(state, &filler.frw_order);
    } else if !matches!(mode, SearchMode::Lk | SearchMode::MaxLife) {
        pick_ordered(state, &filler.sk_order);
    }

    if !include_stats_tail || is_full(state) {
        return;
    }

    if mode == SearchMode::Leveling {
        greedy_res_loop(state, opt_caps, [1.0, 1.0, 1.0, 1.0], 0.0, 0.2, filler);
        if is_full(state) {
            return;
        }
    }

    let preserve_res_caps = is_res_mode(mode) || mode == SearchMode::Leveling;
    let pr_filler_weight = filler.pr_filler_weight;
    let needs_any_cap = |s: &CharmState<'_, '_>| {
        s.cur_res[0] < caps[0]
            || s.cur_res[1] < caps[1]
            || s.cur_res[2] < caps[2]
            || (pr_filler_weight > 0.0 && s.cur_res[3] < caps[3])
    };

    let mut pure_cursor = 0usize;
    'outer: loop {
        // Phase A: while any active resistance is below `caps`, dynamically score res-affecting
        // charms against the best available pure-base filler charm.
        while !is_full(state) && needs_any_cap(state) {
            let mut best_idx = None;
            let mut best_score = 0.0_f64;
            let mut best_size = i32::MAX;

            // Advance past permanently unavailable pure-base charms.
            while pure_cursor < filler.pure_base_order.len()
                && !state.rem[filler.pure_base_order[pure_cursor].idx]
            {
                pure_cursor += 1;
            }
            for e in &filler.pure_base_order[pure_cursor..] {
                if !state.can_pick(e.idx) {
                    continue;
                }
                if e.has_neg_res
                    && (!state.preserves_res_targets(e.idx, res_targets)
                        || (preserve_res_caps && !state.preserves_res_sum(e.idx, opt_caps)))
                {
                    continue;
                }
                best_idx = Some(e.idx);
                best_score = e.score;
                best_size = e.size;
                break;
            }

            let need_fr = (caps[0] - state.cur_res[0]).max(0);
            let need_lr = (caps[1] - state.cur_res[1]).max(0);
            let need_cr = (caps[2] - state.cur_res[2]).max(0);
            let need_pr = (caps[3] - state.cur_res[3]).max(0);
            for e in &filler.res_affecting {
                if !state.can_pick(e.idx) {
                    continue;
                }
                if e.has_neg_res
                    && (!state.preserves_res_targets(e.idx, res_targets)
                        || (preserve_res_caps && !state.preserves_res_sum(e.idx, opt_caps)))
                {
                    continue;
                }
                let ch = pool[e.idx];
                let mut s = e.base_num;
                if pr_filler_weight > 0.0 {
                    s += f64::from(need_pr.min(ch.pr)) * pr_filler_weight;
                }
                if need_fr > 0 {
                    s += f64::from(need_fr.min(ch.fr)) * 2.0;
                }
                if need_lr > 0 {
                    s += f64::from(need_lr.min(ch.lr)) * 2.0;
                }
                if need_cr > 0 {
                    s += f64::from(need_cr.min(ch.cr)) * 1.5;
                }
                s /= e.size_f;
                let better = if s > best_score + SCORE_TIE_EPS {
                    true
                } else if (s - best_score).abs() <= SCORE_TIE_EPS {
                    best_idx.is_some_and(|bi| (e.size, e.idx) < (best_size, bi))
                } else {
                    false
                };
                if better {
                    best_score = s;
                    best_size = e.size;
                    best_idx = Some(e.idx);
                }
            }
            match best_idx {
                Some(idx) => state.pick(idx),
                None => return,
            }
        }

        // Phase B: all active resistances are at or above `caps`; scores are purely static, so a
        // linear scan of `all_base_order` suffices. If a negative-res pick drops a res below
        // `caps`, or a positive-res pick unblocks an earlier skipped `has_neg_res` charm, restart
        // `'outer` to maintain exact parity with the naive loop.
        if is_full(state) {
            break 'outer;
        }
        let mut skipped_neg_res = false;
        for e in &filler.all_base_order {
            if is_full(state) {
                break 'outer;
            }
            if !state.can_pick(e.idx) {
                continue;
            }
            if e.has_neg_res
                && (!state.preserves_res_targets(e.idx, res_targets)
                    || (preserve_res_caps && !state.preserves_res_sum(e.idx, opt_caps)))
            {
                skipped_neg_res = true;
                continue;
            }
            state.pick(e.idx);
            let ch = pool[e.idx];
            if (e.has_neg_res && needs_any_cap(state))
                || (skipped_neg_res && (ch.fr > 0 || ch.lr > 0 || ch.cr > 0 || ch.pr > 0))
            {
                continue 'outer;
            }
        }
        break 'outer;
    }
}

#[derive(Clone, Copy)]
pub(super) struct GreedyCharmOpts {
    pub(super) reqs: (i32, i32),
    pub(super) slot_budget: i32,
    pub(super) forbidden_uid: Option<i32>,
    pub(super) include_stats_tail: bool,
}

fn greedy_charms_pass_indices(
    leaf: Stats,
    pool: &[&CharmSpec],
    c: &BuildConstraints,
    mode: SearchMode,
    opts: GreedyCharmOpts,
    fhr_first: bool,
    filler: &GreedyFillerIndex,
) -> Option<Vec<usize>> {
    let (cap_fr, cap_lr, cap_cr, cap_pr) = res_caps(leaf, c);
    let min_pr = c.effective_min_pr();
    if c.min_fr > cap_fr || c.min_lr > cap_lr || c.min_cr > cap_cr || min_pr > cap_pr {
        return None;
    }
    let caps = [cap_fr, cap_lr, cap_cr, cap_pr];
    if opts.slot_budget < 0 {
        return None;
    }
    let mut state = CharmState::new(pool, opts.slot_budget, leaf);
    if let Some(uid) = opts.forbidden_uid {
        state.forbid_unique_id(uid);
    }

    let (req_str_target, req_dex_target) = opts.reqs;
    while state.cur_str < req_str_target || state.cur_dex < req_dex_target {
        let need_str = (req_str_target - state.cur_str).max(0);
        let need_dex = (req_dex_target - state.cur_dex).max(0);
        let mut best_idx = None;
        let mut best_key = 0.0_f64;
        let mut best_size = i32::MAX;
        for (idx, ch) in pool.iter().enumerate() {
            if !state.can_pick(idx) {
                continue;
            }
            let gain = need_str.min(ch.str_bonus) + need_dex.min(ch.dex_bonus);
            if gain > 0 {
                let score = (f64::from(gain) + f64::from(ch.skills_total()) * 0.1)
                    / f64::from(ch.size.max(1));
                if score_better(score, ch.size, best_key, best_size) {
                    best_key = score;
                    best_size = ch.size;
                    best_idx = Some(idx);
                }
            }
        }
        match best_idx {
            Some(idx) => state.pick(idx),
            None => break,
        }
    }
    if state.cur_str < req_str_target || state.cur_dex < req_dex_target {
        return None;
    }

    let (mf_w, sk_w) = match mode {
        SearchMode::Mf => (0.05, 0.02),
        SearchMode::MfSpeed => (0.05, 0.15),
        SearchMode::Speed => (0.0, 0.0),
        _ => (if c.min_mf > 0 { 0.05 } else { 0.0 }, 0.2),
    };
    let res_targets = [c.min_fr, c.min_lr, c.min_cr, min_pr];
    if fhr_first {
        greedy_stat_loop(&mut state, c.min_fhr, |s| s.cur_fhr, |ch| ch.fhr);
        greedy_res_loop(
            &mut state,
            res_targets,
            [1.5, 1.5, 1.2, 1.0],
            mf_w,
            sk_w,
            filler,
        );
    } else {
        greedy_res_loop(
            &mut state,
            res_targets,
            [1.5, 1.5, 1.2, 1.0],
            mf_w,
            sk_w,
            filler,
        );
        greedy_stat_loop(&mut state, c.min_fhr, |s| s.cur_fhr, |ch| ch.fhr);
    }
    if c.min_frw > 0 {
        greedy_stat_loop(&mut state, c.min_frw, |s| s.cur_frw, |ch| ch.frw);
    }
    if c.min_mf > 0 {
        greedy_stat_loop(&mut state, c.min_mf, |s| s.cur_mf, |ch| ch.mf);
    }

    if is_res_mode(mode) {
        greedy_res_loop(
            &mut state,
            res_opt_caps(caps, mode, c),
            [1.0, 1.0, 1.0, 1.0],
            0.0,
            0.2,
            filler,
        );
    }

    greedy_fill_remaining(
        &mut state,
        c,
        mode,
        caps,
        res_targets,
        opts.include_stats_tail,
        filler,
    );

    if state.cur_fhr < c.min_fhr
        || state.cur_frw < c.min_frw
        || state.cur_mf < c.min_mf
        || state.cur_res[0] < c.min_fr
        || state.cur_res[1] < c.min_lr
        || state.cur_res[2] < c.min_cr
        || state.cur_res[3] < min_pr
    {
        return None;
    }

    Some(state.chosen_indices)
}

#[cfg(test)]
pub(super) fn greedy_charms_pass<'a>(
    items: &[&ItemSpec],
    pool: &[&'a CharmSpec],
    c: &BuildConstraints,
    reqs: (i32, i32),
    mode: SearchMode,
    fhr_first: bool,
) -> Option<Vec<&'a CharmSpec>> {
    let (gear, _) = compute_effective_gear_stats(items);
    let leaf = c.character.add_baseline(gear);
    let filler = GreedyFillerIndex::build(pool, c, mode);
    greedy_charms_pass_indices(
        leaf,
        pool,
        c,
        mode,
        GreedyCharmOpts {
            reqs,
            slot_budget: c.max_charm_slots,
            forbidden_uid: None,
            include_stats_tail: true,
        },
        fhr_first,
        &filler,
    )
    .map(|idxs| idxs.into_iter().map(|i| pool[i]).collect())
}

#[cfg(test)]
pub(crate) fn greedy_charms<'a>(
    items: &[&ItemSpec],
    pool: &[&'a CharmSpec],
    c: &BuildConstraints,
    reqs: (i32, i32),
    mode: SearchMode,
) -> Option<Vec<&'a CharmSpec>> {
    for fhr_first in [true, false] {
        if let Some(chosen) = greedy_charms_pass(items, pool, c, reqs, mode, fhr_first) {
            return Some(chosen);
        }
    }
    None
}

pub(super) fn greedy_charms_indices(
    leaf: Stats,
    pool: &[&CharmSpec],
    c: &BuildConstraints,
    mode: SearchMode,
    opts: GreedyCharmOpts,
    filler: &GreedyFillerIndex,
) -> Option<Vec<usize>> {
    for fhr_first in [true, false] {
        if let Some(chosen) =
            greedy_charms_pass_indices(leaf, pool, c, mode, opts, fhr_first, filler)
        {
            return Some(chosen);
        }
    }
    None
}

trait DomScalar {
    fn to_dom_i32(self) -> i32;
}

impl DomScalar for i32 {
    #[inline]
    fn to_dom_i32(self) -> i32 {
        self
    }
}

impl DomScalar for crate::types::Half {
    #[inline]
    fn to_dom_i32(self) -> i32 {
        self.raw()
    }
}

macro_rules! define_charm_dom_vector {
    ($( $field:ident : $ty:ty ),* $(,)?) => {
        const CHARM_DOM_LEN: usize = 5 $( + { let _ = stringify!($field); 1 } )*;

        fn charm_dom_vector(c: &CharmSpec) -> [i32; CHARM_DOM_LEN] {
            [
                i32::from(c.cold_sunder),
                -c.size,
                $( DomScalar::to_dom_i32(c.$field), )*
                c.general_skills(),
                c.action_skills,
                c.aura_skills,
            ]
        }
    };
}

crate::types::with_charm_direct_stats!(define_charm_dom_vector);

fn charm_dominates(a: &CharmSpec, b: &CharmSpec, a_idx: usize, b_idx: usize) -> bool {
    let va = charm_dom_vector(a);
    let vb = charm_dom_vector(b);
    let mut strictly_better = false;
    for (x, y) in va.into_iter().zip(vb) {
        if x < y {
            return false;
        }
        if x > y {
            strictly_better = true;
        }
    }
    strictly_better || a_idx < b_idx
}

pub(crate) fn shrink_charm_pool<'a>(pool: &[&'a CharmSpec], max_slots: i32) -> Vec<&'a CharmSpec> {
    let max_slots = max_slots.max(0);
    let mut kept = Vec::with_capacity(pool.len());
    for (bi, &b) in pool.iter().enumerate() {
        if b.size > max_slots {
            continue;
        }
        let dom_cap = match b.unique_id {
            Some(_) => 1,
            None => (max_slots / b.size.max(1)).max(1) as usize,
        };
        let dom_count = pool
            .iter()
            .enumerate()
            .filter(|&(ai, &a)| {
                ai != bi
                    && a.unique_id == b.unique_id
                    && a.size <= max_slots
                    && charm_dominates(a, b, ai, bi)
            })
            .take(dom_cap)
            .count();
        if dom_count < dom_cap {
            kept.push(b);
        }
    }
    kept
}

pub(super) fn shrink_sunder_pool<'a>(
    raw_sunders: &[&'a CharmSpec],
    non_sunder_uids: &HashSet<i32>,
) -> Vec<&'a CharmSpec> {
    let mut kept = Vec::with_capacity(raw_sunders.len());
    for (bi, &b) in raw_sunders.iter().enumerate() {
        let uid_isolated = !matches!(b.unique_id, Some(u) if non_sunder_uids.contains(&u));
        let dominated = raw_sunders.iter().enumerate().any(|(ai, &a)| {
            ai != bi
                && (a.unique_id == b.unique_id || uid_isolated)
                && charm_dominates(a, b, ai, bi)
        });
        if !dominated {
            kept.push(b);
        }
    }
    kept
}
