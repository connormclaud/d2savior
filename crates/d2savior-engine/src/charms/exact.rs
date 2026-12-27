use super::dp::{CharmCacheKey, CharmGroup, FastHashMap, eval_sorted_ub, eval_sorted_ub_capped};
use super::greedy::{
    CharmState, GreedyCharmOpts, GreedyFillerIndex, charm_eff_life, charm_eff_mana,
    greedy_charms_indices, greedy_fill_remaining, is_res_mode, res_opt_caps,
};
use super::solver::CharmSolver;
use crate::eval::{base_res_caps, res_caps};
use crate::stats::Stats;
#[cfg(test)]
use crate::types::ItemSpec;
use crate::types::{BuildConstraints, CharClass, CharmSpec, SearchMode};

const RES_DENSITY_BUCKETS: usize = 512;
const RES_MASK_WORDS: usize = RES_DENSITY_BUCKETS / 64;

pub(super) struct ResUbScratch {
    buckets: [i32; RES_DENSITY_BUCKETS],
    mask: [u64; RES_MASK_WORDS],
    fallback: Vec<(i32, i32, i32)>,
}

impl ResUbScratch {
    pub(super) fn new(fallback_cap: usize) -> Self {
        Self {
            buckets: [0; RES_DENSITY_BUCKETS],
            mask: [0; RES_MASK_WORDS],
            fallback: Vec::with_capacity(fallback_cap),
        }
    }

    #[inline]
    fn clear_buckets(&mut self) {
        for w in 0..RES_MASK_WORDS {
            let mut bits = self.mask[w];
            while bits != 0 {
                let bit = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                self.buckets[(w << 6) | bit] = 0;
            }
            self.mask[w] = 0;
        }
    }
}

#[derive(Clone, Copy)]
struct SunderSolveReq<'a> {
    leaf: Stats,
    caps: [i32; 4],
    reqs: (i32, i32),
    sunder_idx: usize,
    slot_budget: i32,
    prepicked: Option<&'a CharmSpec>,
    min_main_needed: i32,
}

#[allow(clippy::too_many_arguments)]
fn top_off_filler_into<'a>(
    pool: &[&'a CharmSpec],
    c: &BuildConstraints,
    mode: SearchMode,
    core: &[usize],
    leaf: Stats,
    caps: [i32; 4],
    slot_budget: i32,
    forbidden_uid: Option<i32>,
    filler: &GreedyFillerIndex,
    rem_buf: &mut Vec<bool>,
    idxs_buf: &mut Vec<usize>,
    out: &mut Vec<&'a CharmSpec>,
) {
    out.clear();
    let max_slots = slot_budget.max(0);
    if !filler.has_zero_size {
        let core_used: i32 = core.iter().map(|&idx| pool[idx].size).sum();
        if core_used >= max_slots {
            out.extend(core.iter().map(|&idx| pool[idx]));
            return;
        }
    }
    let mut state = CharmState::from_buffers(
        pool,
        max_slots,
        leaf,
        std::mem::take(rem_buf),
        std::mem::take(idxs_buf),
    );
    if let Some(uid) = forbidden_uid {
        state.forbid_unique_id(uid);
    }
    for &idx in core {
        state.pick(idx);
    }
    let res_targets = [c.min_fr, c.min_lr, c.min_cr, c.effective_min_pr()];
    greedy_fill_remaining(&mut state, c, mode, caps, res_targets, true, filler);
    out.extend(state.chosen_indices.iter().map(|&idx| pool[idx]));
    let (rem, idxs) = state.into_buffers();
    *rem_buf = rem;
    *idxs_buf = idxs;
}

#[allow(clippy::too_many_arguments)]
fn top_off_filler_with(
    pool: &[&CharmSpec],
    c: &BuildConstraints,
    mode: SearchMode,
    core: &[usize],
    leaf: Stats,
    caps: [i32; 4],
    slot_budget: i32,
    forbidden_uid: Option<i32>,
    filler: &GreedyFillerIndex,
) -> Vec<usize> {
    let max_slots = slot_budget.max(0);
    if !filler.has_zero_size {
        let core_used: i32 = core.iter().map(|&idx| pool[idx].size).sum();
        if core_used >= max_slots {
            return core.to_vec();
        }
    }
    let mut state = CharmState::new(pool, max_slots, leaf);
    if let Some(uid) = forbidden_uid {
        state.forbid_unique_id(uid);
    }
    for &idx in core {
        state.pick(idx);
    }
    let res_targets = [c.min_fr, c.min_lr, c.min_cr, c.effective_min_pr()];
    greedy_fill_remaining(&mut state, c, mode, caps, res_targets, true, filler);
    state.chosen_indices
}

impl<'a> CharmSolver<'a> {
    #[inline]
    fn res_main_axes(&self) -> usize {
        if self.c.ignore_pr && is_res_mode(self.mode) {
            3
        } else {
            4
        }
    }

    fn main_score_of_indices(&self, idxs: &[usize], room: [i32; 4]) -> i32 {
        match self.mode {
            SearchMode::Power | SearchMode::Leveling => {
                idxs.iter().map(|&i| self.pool[i].skills_total()).sum()
            }
            SearchMode::Mf | SearchMode::MfSpeed => idxs.iter().map(|&i| self.pool[i].mf).sum(),
            SearchMode::Speed => idxs.iter().map(|&i| self.pool[i].frw).sum(),
            SearchMode::Lk | SearchMode::MaxLife => 0,
            SearchMode::MaxRes | SearchMode::LevelingRes | SearchMode::Survival => {
                let mut sum_r = [0i32; 4];
                for &i in idxs {
                    let ch = self.pool[i];
                    sum_r[0] += ch.fr;
                    sum_r[1] += ch.lr;
                    sum_r[2] += ch.cr;
                    sum_r[3] += ch.pr;
                }
                (0..self.res_main_axes())
                    .map(|r| sum_r[r].min(room[r]) - room[r].min(0))
                    .sum()
            }
        }
    }

    pub(super) fn max_res_gain_ub(
        &self,
        min_g_idx: usize,
        rem_slots: i32,
        rem_room: [i32; 4],
        min_needed: i32,
        scratch: &mut ResUbScratch,
    ) -> i32 {
        debug_assert!(rem_room.iter().all(|&r| r >= 0));
        debug_assert!(min_needed >= 1);
        if rem_slots <= 0 {
            return 0;
        }
        let room_sum: i32 = rem_room.iter().sum();
        if room_sum < min_needed || room_sum == 0 {
            return room_sum;
        }
        let total_ub = eval_sorted_ub_capped(
            &self.non_dps.order_res_total_all,
            min_g_idx,
            rem_slots,
            min_needed,
        );
        if total_ub < min_needed || total_ub == 0 {
            return total_ub;
        }
        let mut active_axes = 0usize;
        let mut per_res_ub = 0i32;
        for (r, &room) in rem_room.iter().enumerate() {
            if room > 0 {
                active_axes += 1;
                per_res_ub +=
                    eval_sorted_ub_capped(&self.non_dps.order_res[r], min_g_idx, rem_slots, room);
            }
        }
        if per_res_ub < min_needed || per_res_ub == 0 || active_axes <= 1 {
            return per_res_ub;
        }

        // Fast exact integer-density bucketed fractional knapsack for D2 charm sizes {1, 2, 3}.
        // Density d = val * (6 / sz) avoids sorting and preserves exact value/slot ordering.
        // Uses compact `res_ub_groups` (only groups with res > 0, `mul`/`cap` precomputed)
        // and tracks `max_w` to touch only populated 64-bit mask words.
        let mut max_w: usize = 0;
        let buckets = &mut scratch.buckets;
        let mask = &mut scratch.mask;
        let res_start = self.non_dps.res_ub_start[min_g_idx];
        let res_groups = &self.non_dps.res_ub_groups[res_start..];
        let overflow = 'bucket: {
            for rg in res_groups {
                let val = rg.res[0].min(rem_room[0])
                    + rg.res[1].min(rem_room[1])
                    + rg.res[2].min(rem_room[2])
                    + rg.res[3].min(rem_room[3]);
                if val > 0 {
                    if rg.mul == 0 || (val as usize) > (RES_DENSITY_BUCKETS - 1) / rg.mul {
                        break 'bucket true;
                    }
                    let d = (val as usize) * rg.mul;
                    let w = d >> 6;
                    if w > max_w {
                        max_w = w;
                    }
                    buckets[d] += rg.cap;
                    mask[w] |= 1u64 << (d & 63);
                }
            }
            false
        };

        if !overflow {
            let mut rem = rem_slots;
            let mut acc6: i64 = 0;
            let mut joint_ub = 0i32;
            let mut done = false;
            for w in (0..=max_w).rev() {
                let mut bits = mask[w];
                if bits == 0 {
                    continue;
                }
                mask[w] = 0;
                while bits != 0 {
                    let bit = 63 - bits.leading_zeros() as usize;
                    bits &= !(1u64 << bit);
                    let d = (w << 6) | bit;
                    let cap = buckets[d];
                    buckets[d] = 0;
                    if !done && cap > 0 {
                        let take = rem.min(cap);
                        acc6 += i64::from(take) * d as i64;
                        rem -= take;
                        if rem == 0 {
                            joint_ub = (acc6 / 6) as i32;
                            done = true;
                        }
                    }
                }
            }
            if !done {
                joint_ub = (acc6 / 6) as i32;
            }
            return per_res_ub.min(joint_ub);
        }

        scratch.clear_buckets();
        let fb = &mut scratch.fallback;
        fb.clear();
        for rg in res_groups {
            let val = rg.res[0].min(rem_room[0])
                + rg.res[1].min(rem_room[1])
                + rg.res[2].min(rem_room[2])
                + rg.res[3].min(rem_room[3]);
            if val > 0 {
                fb.push((val, rg.size, rg.count));
            }
        }
        fb.sort_unstable_by(|a, b| {
            (i64::from(b.0) * i64::from(a.1)).cmp(&(i64::from(a.0) * i64::from(b.1)))
        });
        let mut rem = rem_slots;
        let mut joint_ub = 0;
        for &(val, sz, cnt) in fb.iter() {
            let take = (rem / sz).min(cnt);
            if take > 0 {
                joint_ub += val * take;
                rem -= take * sz;
            }
            if rem > 0 && take < cnt {
                joint_ub += ((i64::from(val) * i64::from(rem)) / i64::from(sz)) as i32;
                break;
            }
            if rem == 0 {
                break;
            }
        }
        per_res_ub.min(joint_ub)
    }

    fn solve_exact(
        &self,
        mut init_delta: [i32; 9], // [str, dex, fhr, fr, lr, cr, pr, frw, mf] (signed: >=0 means met, <0 means shortfall)
        room: [i32; 4],
        slot_budget: i32,
        forbidden_uid: Option<i32>,
        incumbent: Option<(i32, Vec<usize>)>,
        min_main_needed: i32,
    ) -> Option<Vec<usize>> {
        if is_res_mode(self.mode) && min_main_needed > 0 {
            let room_sum: i32 = (0..4).map(|r| room[r].max(0)).sum();
            let slack = room_sum - min_main_needed;
            if slack < 0 {
                return None;
            }
            for r in 0..4 {
                if room[r] > slack {
                    init_delta[3 + r] = init_delta[3 + r].min(-(room[r] - slack));
                }
            }
        }

        #[derive(Clone, Copy, PartialEq, Eq, Hash)]
        struct DfsMemoKey {
            g_idx: u16,
            rem_slots: u16,
            delta: [i16; 9],
        }

        const DFS_MEMO_START_NODES: u32 = 32;
        const DFS_MEMO_MAX_ENTRIES: usize = 16_384;

        struct ExactCtx<'b, 'a> {
            solver: &'b CharmSolver<'a>,
            room: [i32; 4],
            forbidden_uid: Option<i32>,
            best_main: Option<i32>,
            best_indices: Option<Vec<usize>>,
            cur_indices: Vec<usize>,
            scratch: Option<ResUbScratch>,
            dp_prev: Vec<i32>,
            dp_next: Vec<i32>,
            dp_choice: [Vec<usize>; 4],
            nodes: u32,
            memo: FastHashMap<DfsMemoKey, i32>,
        }

        fn dfs_charms(
            ctx: &mut ExactCtx<'_, '_>,
            g_idx: usize,
            rem_slots: i32,
            delta: [i32; 9],
            cur_res_added: [i32; 4],
            cur_scalar: i32,
        ) {
            let s = ctx.solver;
            let nd = &s.non_dps;
            let cur_main = match s.mode {
                SearchMode::Power
                | SearchMode::Leveling
                | SearchMode::Mf
                | SearchMode::MfSpeed
                | SearchMode::Speed
                | SearchMode::Lk
                | SearchMode::MaxLife => cur_scalar,
                SearchMode::MaxRes | SearchMode::LevelingRes | SearchMode::Survival => (0..s
                    .res_main_axes())
                    .map(|r| cur_res_added[r].min(ctx.room[r]) - ctx.room[r].min(0))
                    .sum(),
            };

            let is_res = is_res_mode(s.mode);
            let res_axes = s.res_main_axes();
            let node_can_improve = if is_res {
                let rem_u = rem_slots.max(0) as usize;
                let max_node_main: i32 = (0..res_axes)
                    .map(|r| {
                        let pa = &nd.pure_axes[3 + r];
                        let max_r = pa.best_gain[rem_u.min(pa.best_gain.len() - 1)];
                        (cur_res_added[r] + max_r).min(ctx.room[r]) - ctx.room[r].min(0)
                    })
                    .sum();
                ctx.best_main.is_none_or(|b| max_node_main > b)
            } else {
                ctx.best_main.is_none_or(|b| cur_main > b)
            };

            if node_can_improve {
                let mut axis_slots = [0usize; 9];
                let mut total_pure_slots = 0usize;
                let mut feasible = true;
                for d in 0..9 {
                    if delta[d] < 0 {
                        let Some(need_s) = nd.pure_axes[d].min_slots_for(-delta[d]) else {
                            feasible = false;
                            break;
                        };
                        axis_slots[d] = need_s;
                        total_pure_slots += need_s;
                        if total_pure_slots as i32 > rem_slots {
                            feasible = false;
                            break;
                        }
                    }
                }
                if feasible {
                    let final_main = if is_res {
                        let extra = (rem_slots - total_pure_slots as i32) as usize;
                        if extra == 0 {
                            (0..res_axes)
                                .map(|r| {
                                    let pa = &nd.pure_axes[3 + r];
                                    (cur_res_added[r] + pa.best_gain[axis_slots[3 + r]])
                                        .min(ctx.room[r])
                                        - ctx.room[r].min(0)
                                })
                                .sum()
                        } else {
                            // Exact 1D DP distributing `extra` leftover slots across pure
                            // single-res axes `0..res_axes` to maximize capped res gain,
                            // tracing back from the smallest slot count achieving `best_res_main`.
                            let cap = extra + 1;
                            ctx.dp_prev[..cap].fill(0);
                            for r in 0..res_axes {
                                let base_s = axis_slots[3 + r];
                                let pa = &nd.pure_axes[3 + r];
                                let max_add =
                                    extra.min(pa.best_gain.len().saturating_sub(1 + base_s));
                                let room_r = ctx.room[r];
                                let room_floor = room_r.min(0);
                                ctx.dp_next[..cap].fill(i32::MIN / 4);
                                for add in 0..=max_add {
                                    let gain_r = (cur_res_added[r] + pa.best_gain[base_s + add])
                                        .min(room_r)
                                        - room_floor;
                                    for e in add..cap {
                                        let cand = ctx.dp_prev[e - add] + gain_r;
                                        if cand > ctx.dp_next[e] {
                                            ctx.dp_next[e] = cand;
                                            ctx.dp_choice[r][e] = add;
                                        }
                                    }
                                    if cur_res_added[r] + pa.best_gain[base_s + add] >= room_r {
                                        break;
                                    }
                                }
                                std::mem::swap(&mut ctx.dp_prev, &mut ctx.dp_next);
                            }
                            let best_res_main = ctx.dp_prev[extra];
                            if ctx.best_main.is_none_or(|b| best_res_main > b) {
                                let mut rem_e = (0..=extra)
                                    .find(|&e| ctx.dp_prev[e] == best_res_main)
                                    .unwrap_or(extra);
                                for r in (0..res_axes).rev() {
                                    let add = ctx.dp_choice[r][rem_e];
                                    axis_slots[3 + r] += add;
                                    rem_e -= add;
                                }
                            }
                            best_res_main
                        }
                    } else {
                        cur_main
                    };
                    if ctx.best_main.is_none_or(|b| final_main > b) {
                        ctx.best_main = Some(final_main);
                        let mut next_indices = ctx.cur_indices.clone();
                        for (d, &need_s) in axis_slots.iter().enumerate() {
                            if need_s > 0 {
                                next_indices.extend_from_slice(&nd.pure_axes[d].best_picks[need_s]);
                            }
                        }
                        ctx.best_indices = Some(next_indices);
                    }
                }
            }

            if g_idx == nd.groups.len() || rem_slots == 0 {
                return;
            }

            // O(1) suffix feasibility and joint multi-axis pure-slot checks.
            let sp = nd.suf_pos[g_idx];
            let suf_vals = [
                sp.str_bonus,
                sp.dex_bonus,
                sp.fhr,
                sp.res[0],
                sp.res[1],
                sp.res[2],
                sp.res[3],
                sp.frw,
                sp.mf,
            ];
            for d in 0..9 {
                if delta[d] + suf_vals[d] + nd.pure_axes[d].max_gain < 0 {
                    return;
                }
            }
            let mut must_pure_slots = 0usize;
            let mut must_pure_non_res_slots = 0usize;
            for d in 0..9 {
                if delta[d] < 0 {
                    let must_pure = -delta[d] - suf_vals[d];
                    if must_pure > 0 {
                        let Some(need_s) = nd.pure_axes[d].min_slots_for(must_pure) else {
                            return;
                        };
                        must_pure_slots += need_s;
                        if !(3..7).contains(&d) {
                            must_pure_non_res_slots += need_s;
                        }
                        if must_pure_slots as i32 > rem_slots {
                            return;
                        }
                    }
                }
            }

            // Objective upper-bound pruning once an incumbent or floor exists.
            let rem_dfs_slots = rem_slots - must_pure_slots as i32;
            let rem_res_ub_slots = rem_slots - must_pure_non_res_slots as i32;
            if let Some(best) = ctx.best_main {
                let can_beat = match s.mode {
                    SearchMode::Power | SearchMode::Leveling => {
                        let need = best - cur_scalar + 1;
                        need <= 0
                            || eval_sorted_ub_capped(&nd.order_skills, g_idx, rem_dfs_slots, need)
                                >= need
                    }
                    SearchMode::Mf | SearchMode::MfSpeed => {
                        let need = best - cur_scalar + 1;
                        need <= 0
                            || eval_sorted_ub_capped(&nd.order_mf, g_idx, rem_dfs_slots, need)
                                >= need
                    }
                    SearchMode::Speed => {
                        let need = best - cur_scalar + 1;
                        need <= 0
                            || eval_sorted_ub_capped(&nd.order_frw, g_idx, rem_dfs_slots, need)
                                >= need
                    }
                    SearchMode::Lk | SearchMode::MaxLife => best < cur_scalar,
                    SearchMode::MaxRes | SearchMode::LevelingRes | SearchMode::Survival => {
                        let cur_gain = cur_main;
                        let min_needed = best - cur_gain + 1;
                        if min_needed <= 0 {
                            true
                        } else {
                            let rem_room = [
                                (ctx.room[0] - cur_res_added[0]).max(0),
                                (ctx.room[1] - cur_res_added[1]).max(0),
                                (ctx.room[2] - cur_res_added[2]).max(0),
                                if s.res_main_axes() == 4 {
                                    (ctx.room[3] - cur_res_added[3]).max(0)
                                } else {
                                    0
                                },
                            ];
                            let scratch = ctx
                                .scratch
                                .get_or_insert_with(|| ResUbScratch::new(nd.res_ub_groups.len()));
                            cur_gain
                                + s.max_res_gain_ub(
                                    g_idx,
                                    rem_res_ub_slots,
                                    rem_room,
                                    min_needed,
                                    scratch,
                                )
                                > best
                        }
                    }
                };
                if !can_beat {
                    return;
                }
            }

            // Joint multi-axis slot lower bound: any pure charm contributes at most JOINT_W/slot,
            // so total weighted deficit can exceed JOINT_W * rem_slots only via positive surplus
            // from remaining multi-axis groups.
            if !nd.joint_feasible(g_idx, rem_slots, delta) {
                return;
            }

            // Slot-constrained feasibility upper bounds for any currently unmet shortfalls.
            if delta[0] < 0
                && eval_sorted_ub_capped(&nd.order_str, g_idx, rem_slots, -delta[0]) < -delta[0]
            {
                return;
            }
            if delta[1] < 0
                && eval_sorted_ub_capped(&nd.order_dex, g_idx, rem_slots, -delta[1]) < -delta[1]
            {
                return;
            }
            if delta[2] < 0
                && eval_sorted_ub_capped(&nd.order_fhr, g_idx, rem_slots, -delta[2]) < -delta[2]
            {
                return;
            }
            for r in 0..4 {
                if r == 3 && s.c.ignore_pr {
                    continue;
                }
                if delta[3 + r] < 0 {
                    let d = -delta[3 + r];
                    if eval_sorted_ub_capped(&nd.order_res[r], g_idx, rem_slots, d) < d {
                        return;
                    }
                }
            }
            if delta[7] < 0
                && eval_sorted_ub_capped(&nd.order_frw, g_idx, rem_slots, -delta[7]) < -delta[7]
            {
                return;
            }
            if delta[8] < 0
                && eval_sorted_ub_capped(&nd.order_mf, g_idx, rem_slots, -delta[8]) < -delta[8]
            {
                return;
            }

            // Per-call dominance memoization for scalar modes: if we already explored this exact
            // `(g_idx, rem_slots, clamped_delta)` state with `seen_scalar >= cur_scalar`, no
            // completion of `g_idx..` can strictly beat `ctx.best_main`.
            if !is_res {
                ctx.nodes = ctx.nodes.saturating_add(1);
                if ctx.nodes >= DFS_MEMO_START_NODES
                    && g_idx <= usize::from(u16::MAX)
                    && rem_slots >= 0
                    && rem_slots <= i32::from(u16::MAX)
                {
                    let suf_neg = nd.suf_neg_res[g_idx];
                    let clamped = [
                        delta[0].min(0),
                        delta[1].min(0),
                        delta[2].min(0),
                        delta[3].min(-suf_neg[0]),
                        delta[4].min(-suf_neg[1]),
                        delta[5].min(-suf_neg[2]),
                        delta[6].min(-suf_neg[3]),
                        delta[7].min(0),
                        delta[8].min(0),
                    ];
                    if clamped
                        .iter()
                        .all(|&v| v >= i32::from(i16::MIN) && v <= i32::from(i16::MAX))
                    {
                        let mkey = DfsMemoKey {
                            g_idx: g_idx as u16,
                            rem_slots: rem_slots as u16,
                            delta: clamped.map(|v| v as i16),
                        };
                        if ctx.memo.len() < DFS_MEMO_MAX_ENTRIES {
                            match ctx.memo.entry(mkey) {
                                std::collections::hash_map::Entry::Occupied(mut e) => {
                                    if *e.get() >= cur_scalar {
                                        return;
                                    }
                                    *e.get_mut() = cur_scalar;
                                }
                                std::collections::hash_map::Entry::Vacant(e) => {
                                    e.insert(cur_scalar);
                                }
                            }
                        } else if let Some(seen) = ctx.memo.get_mut(&mkey) {
                            if *seen >= cur_scalar {
                                return;
                            }
                            *seen = cur_scalar;
                        }
                    }
                }
            }

            match &nd.groups[g_idx] {
                CharmGroup::Unique { options, .. } => {
                    for &opt_idx in options {
                        let ch = s.pool[opt_idx];
                        if ch.size > rem_slots
                            || (ctx.forbidden_uid.is_some() && ch.unique_id == ctx.forbidden_uid)
                        {
                            continue;
                        }
                        let ch_scalar = match s.mode {
                            SearchMode::Power | SearchMode::Leveling => ch.skills_total(),
                            SearchMode::Mf | SearchMode::MfSpeed => ch.mf,
                            SearchMode::Speed => ch.frw,
                            SearchMode::Lk
                            | SearchMode::MaxLife
                            | SearchMode::MaxRes
                            | SearchMode::LevelingRes
                            | SearchMode::Survival => 0,
                        };
                        let ch_pr = if s.c.ignore_pr { 0 } else { ch.pr };
                        ctx.cur_indices.push(opt_idx);
                        dfs_charms(
                            ctx,
                            g_idx + 1,
                            rem_slots - ch.size,
                            [
                                delta[0] + ch.str_bonus,
                                delta[1] + ch.dex_bonus,
                                delta[2] + ch.fhr,
                                delta[3] + ch.fr,
                                delta[4] + ch.lr,
                                delta[5] + ch.cr,
                                delta[6] + ch_pr,
                                delta[7] + ch.frw,
                                delta[8] + ch.mf,
                            ],
                            [
                                cur_res_added[0] + ch.fr,
                                cur_res_added[1] + ch.lr,
                                cur_res_added[2] + ch.cr,
                                cur_res_added[3] + ch_pr,
                            ],
                            cur_scalar + ch_scalar,
                        );
                        ctx.cur_indices.pop();
                    }
                    dfs_charms(ctx, g_idx + 1, rem_slots, delta, cur_res_added, cur_scalar);
                }
                CharmGroup::Multi {
                    members,
                    size,
                    stats,
                } => {
                    let max_k = ((rem_slots / *size).min(members.len() as i32)).max(0);
                    let has_main = match s.mode {
                        SearchMode::Power | SearchMode::Leveling => stats.skills > 0,
                        SearchMode::Mf | SearchMode::MfSpeed => stats.mf > 0,
                        SearchMode::Speed => stats.frw > 0,
                        SearchMode::Lk | SearchMode::MaxLife => false,
                        SearchMode::MaxRes | SearchMode::LevelingRes | SearchMode::Survival => {
                            let neg_next = nd.suf_neg_res[g_idx + 1];
                            (0..s.res_main_axes()).any(|r| {
                                stats.res[r] > 0 && cur_res_added[r] + neg_next[r] < ctx.room[r]
                            })
                        }
                    };
                    let max_useful = if has_main {
                        max_k
                    } else {
                        let neg_next = nd.suf_neg_res[g_idx + 1];
                        let deficits = [
                            (-delta[0]).max(0),
                            (-delta[1]).max(0),
                            (-delta[2]).max(0),
                            (-(delta[3] + neg_next[0])).max(0),
                            (-(delta[4] + neg_next[1])).max(0),
                            (-(delta[5] + neg_next[2])).max(0),
                            (-(delta[6] + neg_next[3])).max(0),
                            (-delta[7]).max(0),
                            (-delta[8]).max(0),
                        ];
                        let gains = [
                            stats.str_bonus,
                            stats.dex_bonus,
                            stats.fhr,
                            stats.res[0],
                            stats.res[1],
                            stats.res[2],
                            stats.res[3],
                            stats.frw,
                            stats.mf,
                        ];
                        let mut cap = 0i32;
                        for i in 0..9 {
                            if deficits[i] > 0 && gains[i] > 0 {
                                cap = cap.max((deficits[i] + gains[i] - 1) / gains[i]);
                            }
                        }
                        cap.min(max_k)
                    };

                    let group_scalar = match s.mode {
                        SearchMode::Power | SearchMode::Leveling => stats.skills,
                        SearchMode::Mf | SearchMode::MfSpeed => stats.mf,
                        SearchMode::Speed => stats.frw,
                        SearchMode::Lk
                        | SearchMode::MaxLife
                        | SearchMode::MaxRes
                        | SearchMode::LevelingRes
                        | SearchMode::Survival => 0,
                    };
                    for k in (1..=max_useful).rev() {
                        let ku = k as usize;
                        ctx.cur_indices.extend_from_slice(&members[..ku]);
                        dfs_charms(
                            ctx,
                            g_idx + 1,
                            rem_slots - k * *size,
                            [
                                delta[0] + stats.str_bonus * k,
                                delta[1] + stats.dex_bonus * k,
                                delta[2] + stats.fhr * k,
                                delta[3] + stats.res[0] * k,
                                delta[4] + stats.res[1] * k,
                                delta[5] + stats.res[2] * k,
                                delta[6] + stats.res[3] * k,
                                delta[7] + stats.frw * k,
                                delta[8] + stats.mf * k,
                            ],
                            [
                                cur_res_added[0] + stats.res[0] * k,
                                cur_res_added[1] + stats.res[1] * k,
                                cur_res_added[2] + stats.res[2] * k,
                                cur_res_added[3] + stats.res[3] * k,
                            ],
                            cur_scalar + group_scalar * k,
                        );
                        let new_len = ctx.cur_indices.len() - ku;
                        ctx.cur_indices.truncate(new_len);
                    }
                    dfs_charms(ctx, g_idx + 1, rem_slots, delta, cur_res_added, cur_scalar);
                }
            }
        }

        let floor_main = (min_main_needed > 0).then_some(min_main_needed - 1);
        let (best_main, best_indices) = match incumbent {
            Some((m, idxs)) if m >= min_main_needed => (Some(m), Some(idxs)),
            Some((m, _)) => (Some(m.max(min_main_needed - 1)), None),
            None => (floor_main, None),
        };
        let dp_cap = if is_res_mode(self.mode) {
            slot_budget.max(0) as usize + 1
        } else {
            0
        };
        let mut ctx = ExactCtx {
            solver: self,
            room,
            forbidden_uid,
            best_main,
            best_indices,
            cur_indices: Vec::new(),
            scratch: is_res_mode(self.mode)
                .then(|| ResUbScratch::new(self.non_dps.res_ub_groups.len())),
            dp_prev: vec![0; dp_cap],
            dp_next: vec![0; dp_cap],
            dp_choice: std::array::from_fn(|_| vec![0; dp_cap]),
            nodes: 0,
            memo: FastHashMap::default(),
        };
        dfs_charms(&mut ctx, 0, slot_budget.max(0), init_delta, [0; 4], 0);
        ctx.best_indices
    }

    #[cfg(test)]
    pub(crate) fn solve(
        &mut self,
        _items: &[&ItemSpec],
        leaf: Stats,
        reqs: (i32, i32),
    ) -> Option<Vec<&'a CharmSpec>> {
        self.solve_with_min_main(leaf, reqs, 0)
    }

    pub(crate) fn solve_with_min_main(
        &mut self,
        leaf: Stats,
        reqs: (i32, i32),
        min_main_needed: i32,
    ) -> Option<Vec<&'a CharmSpec>> {
        self.solve_with_budget(leaf, reqs, self.max_slots, min_main_needed)
    }

    pub(crate) fn solve_with_budget_into(
        &mut self,
        leaf: Stats,
        reqs: (i32, i32),
        slot_budget: i32,
        min_main_needed: i32,
        out: &mut Vec<&'a CharmSpec>,
    ) -> bool {
        out.clear();
        if self.apply_salv_res && self.salv_split.is_some() {
            if let Some(v) = self.solve_with_salv_skill_split(leaf, reqs, slot_budget) {
                out.extend(v);
                return true;
            }
            return false;
        }
        if !self.sunder_opts.is_empty() {
            if let Some(v) = self.solve_with_budget(leaf, reqs, slot_budget, min_main_needed) {
                out.extend(v);
                return true;
            }
            return false;
        }
        let leaf = if self.apply_salv_res {
            leaf.with_aura_ele_res(&self.c.skills)
        } else {
            leaf
        };
        let caps_t = res_caps(leaf, self.c);
        let caps = [caps_t.0, caps_t.1, caps_t.2, caps_t.3];
        if self.c.min_fr > caps[0]
            || self.c.min_lr > caps[1]
            || self.c.min_cr > caps[2]
            || self.c.effective_min_pr() > caps[3]
        {
            return false;
        }
        self.solve_for_sunder_into(
            SunderSolveReq {
                leaf,
                caps,
                reqs,
                sunder_idx: 0,
                slot_budget: slot_budget.max(0),
                prepicked: None,
                min_main_needed,
            },
            out,
        )
    }

    pub(crate) fn solve_with_budget(
        &mut self,
        leaf: Stats,
        reqs: (i32, i32),
        slot_budget: i32,
        min_main_needed: i32,
    ) -> Option<Vec<&'a CharmSpec>> {
        if self.apply_salv_res && self.salv_split.is_some() {
            return self.solve_with_salv_skill_split(leaf, reqs, slot_budget);
        }
        let leaf = if self.apply_salv_res {
            leaf.with_aura_ele_res(&self.c.skills)
        } else {
            leaf
        };
        let caps_t = res_caps(leaf, self.c);
        let caps = [caps_t.0, caps_t.1, caps_t.2, caps_t.3];
        if self.c.min_fr > caps[0]
            || self.c.min_lr > caps[1]
            || self.c.min_cr > caps[2]
            || self.c.effective_min_pr() > caps[3]
        {
            return None;
        }

        if self.sunder_opts.is_empty() {
            return self
                .solve_for_sunder(SunderSolveReq {
                    leaf,
                    caps,
                    reqs,
                    sunder_idx: 0,
                    slot_budget: slot_budget.max(0),
                    prepicked: None,
                    min_main_needed,
                })
                .map(|idxs| idxs.into_iter().map(|i| self.pool[i]).collect());
        }

        let mode = self.mode;
        let sunder_main = |ch: &CharmSpec| -> i32 {
            match mode {
                SearchMode::Power | SearchMode::Leveling => ch.skills_total(),
                SearchMode::Mf | SearchMode::MfSpeed => ch.mf,
                SearchMode::Speed => ch.frw,
                SearchMode::Lk
                | SearchMode::MaxLife
                | SearchMode::MaxRes
                | SearchMode::LevelingRes
                | SearchMode::Survival => 0,
            }
        };

        if self.sunder_opts.len() == 1 {
            let sunder = self.sunder_opts[0];
            let slot_budget = (self.raw_max_slots - sunder.size).max(0);
            let leaf_s = leaf.add(sunder.to_stats());
            let rem_min = (min_main_needed - sunder_main(sunder)).max(0);
            return self
                .solve_for_sunder(SunderSolveReq {
                    leaf: leaf_s,
                    caps,
                    reqs,
                    sunder_idx: 0,
                    slot_budget,
                    prepicked: Some(sunder),
                    min_main_needed: rem_min,
                })
                .map(|idxs| {
                    std::iter::once(sunder)
                        .chain(idxs.into_iter().map(|i| self.pool[i]))
                        .collect()
                });
        }

        struct SunderCandidate<'a> {
            score: (i32, i32, i32, i32, i32, i32),
            sunder: &'a CharmSpec,
            idxs: Vec<usize>,
        }
        let mut best: Option<SunderCandidate<'a>> = None;
        for s_idx in 0..self.sunder_opts.len() {
            let sunder = self.sunder_opts[s_idx];
            let s_main = sunder_main(sunder);
            let target_main = best
                .as_ref()
                .map_or(min_main_needed, |b| b.score.0.max(min_main_needed));
            let rem_min = (target_main - s_main).max(0);
            let slot_budget = (self.raw_max_slots - sunder.size).max(0);
            let leaf_s = leaf.add(sunder.to_stats());
            let Some(idxs) = self.solve_for_sunder(SunderSolveReq {
                leaf: leaf_s,
                caps,
                reqs,
                sunder_idx: s_idx,
                slot_budget,
                prepicked: Some(sunder),
                min_main_needed: rem_min,
            }) else {
                continue;
            };
            let rem_main = self.main_score_of_indices(&idxs, [0; 4]);
            let total_cr = leaf_s.cr + idxs.iter().map(|&i| self.pool[i].cr).sum::<i32>();
            let total_life = charm_eff_life(sunder, self.c.character.char_class)
                + idxs
                    .iter()
                    .map(|&i| charm_eff_life(self.pool[i], self.c.character.char_class))
                    .sum::<i32>();
            let total_mana = charm_eff_mana(sunder, self.c.character.char_class)
                + idxs
                    .iter()
                    .map(|&i| charm_eff_mana(self.pool[i], self.c.character.char_class))
                    .sum::<i32>();
            let total_fhr = leaf_s.fhr + idxs.iter().map(|&i| self.pool[i].fhr).sum::<i32>();
            let total_slots = sunder.size + idxs.iter().map(|&i| self.pool[i].size).sum::<i32>();
            let score = (
                s_main + rem_main,
                total_cr,
                total_life,
                total_mana,
                total_fhr,
                -total_slots,
            );
            if best.as_ref().is_none_or(|b| score > b.score) {
                best = Some(SunderCandidate {
                    score,
                    sunder,
                    idxs,
                });
            }
        }
        best.map(|b| {
            std::iter::once(b.sunder)
                .chain(b.idxs.into_iter().map(|i| self.pool[i]))
                .collect()
        })
    }

    fn solve_for_sunder_into(
        &mut self,
        req: SunderSolveReq<'a>,
        out: &mut Vec<&'a CharmSpec>,
    ) -> bool {
        let SunderSolveReq {
            leaf,
            caps,
            reqs,
            sunder_idx,
            slot_budget,
            prepicked,
            min_main_needed,
        } = req;
        let need_str = (reqs.0 - leaf.str_bonus).max(0);
        let need_dex = (reqs.1 - leaf.dex_bonus).max(0);
        let need_fhr = (self.c.min_fhr - leaf.fhr).max(0);
        let need_frw = (self.c.min_frw - leaf.frw).max(0);
        let need_mf = (self.c.min_mf - leaf.mf).max(0);
        let leaf_res = [leaf.fr, leaf.lr, leaf.cr, leaf.pr];
        let mins = [
            self.c.min_fr,
            self.c.min_lr,
            self.c.min_cr,
            self.c.effective_min_pr(),
        ];
        let delta_res = [
            leaf_res[0].saturating_sub(mins[0]).min(-self.sum_neg[0]),
            leaf_res[1].saturating_sub(mins[1]).min(-self.sum_neg[1]),
            leaf_res[2].saturating_sub(mins[2]).min(-self.sum_neg[2]),
            if self.c.ignore_pr {
                0
            } else {
                leaf_res[3].saturating_sub(mins[3]).min(-self.sum_neg[3])
            },
        ];
        let room = if is_res_mode(self.mode) {
            let opt_caps = res_opt_caps(caps, self.mode, self.c);
            [
                (opt_caps[0] - leaf.fr).max(self.sum_neg[0]),
                (opt_caps[1] - leaf.lr).max(self.sum_neg[1]),
                (opt_caps[2] - leaf.cr).max(self.sum_neg[2]),
                if self.res_main_axes() == 4 {
                    (opt_caps[3] - leaf.pr).max(self.sum_neg[3])
                } else {
                    0
                },
            ]
        } else {
            [0; 4]
        };

        let key = CharmCacheKey {
            sunder_idx,
            slot_budget,
            need_str,
            need_dex,
            need_fhr,
            need_frw,
            need_mf,
            delta_res,
            room,
        };
        let forbidden_uid = prepicked.and_then(|s| s.unique_id);
        if let Some(cached) = self.cache.get(&key) {
            return match cached {
                None => false,
                Some((cached_main, idxs)) if *cached_main < min_main_needed => false,
                Some((_, idxs)) => {
                    top_off_filler_into(
                        &self.pool,
                        self.c,
                        self.mode,
                        idxs,
                        leaf,
                        caps,
                        slot_budget,
                        forbidden_uid,
                        &self.greedy_filler,
                        &mut self.filler_rem,
                        &mut self.filler_idxs,
                        out,
                    );
                    true
                }
            };
        }
        if let Some(shared) = self.shared_cache.as_ref()
            && let Some(cached) = shared.get_cache(&key)
        {
            let ok = match &cached {
                None => false,
                Some((cached_main, _)) if *cached_main < min_main_needed => false,
                Some((_, idxs)) => {
                    top_off_filler_into(
                        &self.pool,
                        self.c,
                        self.mode,
                        idxs,
                        leaf,
                        caps,
                        slot_budget,
                        forbidden_uid,
                        &self.greedy_filler,
                        &mut self.filler_rem,
                        &mut self.filler_idxs,
                        out,
                    );
                    true
                }
            };
            self.cache.insert(key, cached);
            return ok;
        }
        self.solve_for_sunder(req).is_some_and(|idxs| {
            out.extend(idxs.into_iter().map(|i| self.pool[i]));
            true
        })
    }

    fn solve_for_sunder(&mut self, req: SunderSolveReq<'a>) -> Option<Vec<usize>> {
        let SunderSolveReq {
            leaf,
            caps,
            reqs,
            sunder_idx,
            slot_budget,
            prepicked,
            min_main_needed,
        } = req;
        // `leaf` already includes base_str, base_dex, base_hell_res, and any prepicked sunder.
        let need_str = (reqs.0 - leaf.str_bonus).max(0);
        let need_dex = (reqs.1 - leaf.dex_bonus).max(0);
        let need_fhr = (self.c.min_fhr - leaf.fhr).max(0);
        let need_frw = (self.c.min_frw - leaf.frw).max(0);
        let need_mf = (self.c.min_mf - leaf.mf).max(0);
        let leaf_res = [leaf.fr, leaf.lr, leaf.cr, leaf.pr];
        let mins = [
            self.c.min_fr,
            self.c.min_lr,
            self.c.min_cr,
            self.c.effective_min_pr(),
        ];
        let delta_res = [
            leaf_res[0].saturating_sub(mins[0]).min(-self.sum_neg[0]),
            leaf_res[1].saturating_sub(mins[1]).min(-self.sum_neg[1]),
            leaf_res[2].saturating_sub(mins[2]).min(-self.sum_neg[2]),
            if self.c.ignore_pr {
                0
            } else {
                leaf_res[3].saturating_sub(mins[3]).min(-self.sum_neg[3])
            },
        ];
        let room = if is_res_mode(self.mode) {
            let opt_caps = res_opt_caps(caps, self.mode, self.c);
            [
                (opt_caps[0] - leaf.fr).max(self.sum_neg[0]),
                (opt_caps[1] - leaf.lr).max(self.sum_neg[1]),
                (opt_caps[2] - leaf.cr).max(self.sum_neg[2]),
                if self.res_main_axes() == 4 {
                    (opt_caps[3] - leaf.pr).max(self.sum_neg[3])
                } else {
                    0
                },
            ]
        } else {
            [0; 4]
        };

        let key = CharmCacheKey {
            sunder_idx,
            slot_budget,
            need_str,
            need_dex,
            need_fhr,
            need_frw,
            need_mf,
            delta_res,
            room,
        };
        let forbidden_uid = prepicked.and_then(|s| s.unique_id);
        let finish_cached =
            |pool: &[&'a CharmSpec],
             c: &'a BuildConstraints,
             mode: SearchMode,
             filler: &GreedyFillerIndex,
             cached: &Option<(i32, Vec<usize>)>| match cached {
                None => None,
                Some((cached_main, idxs)) => {
                    if *cached_main < min_main_needed {
                        None
                    } else {
                        Some(top_off_filler_with(
                            pool,
                            c,
                            mode,
                            idxs,
                            leaf,
                            caps,
                            slot_budget,
                            forbidden_uid,
                            filler,
                        ))
                    }
                }
            };
        if let Some(cached) = self.cache.get(&key) {
            return finish_cached(&self.pool, self.c, self.mode, &self.greedy_filler, cached);
        }
        if let Some(shared) = self.shared_cache.as_ref()
            && let Some(cached) = shared.get_cache(&key)
        {
            let out = finish_cached(&self.pool, self.c, self.mode, &self.greedy_filler, &cached);
            self.cache.insert(key, cached);
            return out;
        }
        if min_main_needed > 0 {
            if self
                .failed_floor
                .get(&key)
                .is_some_and(|&f| min_main_needed >= f)
            {
                return None;
            }
            if let Some(shared) = self.shared_cache.as_ref()
                && let Some(f) = shared.get_failed_floor(&key)
            {
                self.failed_floor
                    .entry(key)
                    .and_modify(|cur| *cur = (*cur).min(f))
                    .or_insert(f);
                if min_main_needed >= f {
                    return None;
                }
            }
        }

        let insert_cache = |this: &mut Self, val: Option<(i32, Vec<usize>)>| {
            if let Some(shared) = this.shared_cache.as_ref() {
                shared.insert_cache(key, val.clone());
            }
            this.cache.insert(key, val);
        };

        if need_str > self.ub.str_bonus
            || need_dex > self.ub.dex_bonus
            || need_fhr > self.ub.fhr
            || need_frw > self.ub.frw
            || need_mf > self.ub.mf
            || -delta_res[0] > self.ub.res[0]
            || -delta_res[1] > self.ub.res[1]
            || -delta_res[2] > self.ub.res[2]
            || -delta_res[3] > self.ub.res[3]
        {
            insert_cache(self, None);
            return None;
        }

        let init_delta = [
            -need_str,
            -need_dex,
            -need_fhr,
            delta_res[0],
            delta_res[1],
            delta_res[2],
            delta_res[3],
            -need_frw,
            -need_mf,
        ];
        if !self.non_dps.joint_feasible(0, slot_budget, init_delta) {
            insert_cache(self, None);
            return None;
        }

        let record_failed_floor = |this: &mut Self| {
            this.failed_floor
                .entry(key)
                .and_modify(|f| *f = (*f).min(min_main_needed))
                .or_insert(min_main_needed);
            if let Some(shared) = this.shared_cache.as_ref() {
                shared.record_failed_floor(key, min_main_needed);
            }
        };

        let ub_main = match self.mode {
            SearchMode::Power | SearchMode::Leveling => {
                eval_sorted_ub(&self.non_dps.order_skills, 0, slot_budget)
            }
            SearchMode::Mf | SearchMode::MfSpeed => {
                eval_sorted_ub(&self.non_dps.order_mf, 0, slot_budget)
            }
            SearchMode::Speed => eval_sorted_ub(&self.non_dps.order_frw, 0, slot_budget),
            SearchMode::Lk | SearchMode::MaxLife => 0,
            SearchMode::MaxRes | SearchMode::LevelingRes | SearchMode::Survival => (0..self
                .res_main_axes())
                .map(|r| room[r].max(0).min(self.ub.res[r]))
                .sum(),
        };
        if ub_main < min_main_needed {
            record_failed_floor(self);
            return None;
        }

        if is_res_mode(self.mode) && min_main_needed > 0 {
            let rem_room_init = [
                room[0].max(0),
                room[1].max(0),
                room[2].max(0),
                if self.res_main_axes() == 4 {
                    room[3].max(0)
                } else {
                    0
                },
            ];
            let mut scratch = ResUbScratch::new(self.non_dps.res_ub_groups.len());
            if self.max_res_gain_ub(0, slot_budget, rem_room_init, min_main_needed, &mut scratch)
                < min_main_needed
            {
                record_failed_floor(self);
                return None;
            }
        }

        let greedy_scored = greedy_charms_indices(
            leaf,
            &self.pool,
            self.c,
            self.mode,
            GreedyCharmOpts {
                reqs,
                slot_budget,
                forbidden_uid,
                include_stats_tail: false,
            },
            &self.greedy_filler,
        )
        .map(|idxs| (self.main_score_of_indices(&idxs, room), idxs));

        let incumbent = if let Some((g_main, ref g_idxs)) = greedy_scored {
            if g_main >= ub_main {
                let filled = self.top_off_filler(g_idxs, leaf, caps, slot_budget, forbidden_uid);
                insert_cache(self, Some((g_main, g_idxs.clone())));
                return Some(filled);
            }
            Some((g_main, g_idxs.clone()))
        } else {
            None
        };

        let best_exact = self
            .solve_exact(
                init_delta,
                room,
                slot_budget,
                forbidden_uid,
                incumbent,
                min_main_needed,
            )
            .map(|idxs| (self.main_score_of_indices(&idxs, room), idxs));

        let winner = match (greedy_scored, best_exact) {
            (Some((g_main, _)), Some((e_main, e_idxs))) if e_main > g_main => {
                Some((e_main, e_idxs))
            }
            (Some((g_main, g_idxs)), _) if min_main_needed == 0 || g_main >= min_main_needed => {
                Some((g_main, g_idxs))
            }
            (_, Some((e_main, e_idxs))) if e_main >= min_main_needed => Some((e_main, e_idxs)),
            _ => None,
        };

        match winner {
            Some((win_main, win_idxs)) => {
                let filled = self.top_off_filler(&win_idxs, leaf, caps, slot_budget, forbidden_uid);
                insert_cache(self, Some((win_main, win_idxs)));
                Some(filled)
            }
            None => {
                if min_main_needed <= 0 {
                    insert_cache(self, None);
                } else {
                    record_failed_floor(self);
                }
                None
            }
        }
    }

    fn top_off_filler(
        &self,
        core: &[usize],
        leaf: Stats,
        caps: [i32; 4],
        slot_budget: i32,
        forbidden_uid: Option<i32>,
    ) -> Vec<usize> {
        top_off_filler_with(
            &self.pool,
            self.c,
            self.mode,
            core,
            leaf,
            caps,
            slot_budget,
            forbidden_uid,
            &self.greedy_filler,
        )
    }

    fn solve_with_salv_skill_split(
        &mut self,
        leaf: Stats,
        reqs: (i32, i32),
        slot_budget: i32,
    ) -> Option<Vec<&'a CharmSpec>> {
        let caps_t = res_caps(leaf, self.c);
        let caps = [caps_t.0, caps_t.1, caps_t.2, caps_t.3];
        if self.c.min_fr > caps[0]
            || self.c.min_lr > caps[1]
            || self.c.min_cr > caps[2]
            || self.c.effective_min_pr() > caps[3]
        {
            return None;
        }
        let bc_t = base_res_caps(self.c);
        let base_caps = [
            caps[0].min(bc_t.0),
            caps[1].min(bc_t.1),
            caps[2].min(bc_t.2),
            caps[3].min(bc_t.3),
        ];
        let res_axes = if self.c.ignore_pr { 3 } else { 4 };
        let c = self.c;
        let mode = self.mode;
        let class = c.character.char_class;
        let pool = &self.pool;
        let split = self.salv_split.as_deref_mut()?;
        let groups = &split.groups;
        let rest_solver = &mut split.rest_solver;

        type SalvBest<'b> = Option<([i32; 4], Vec<&'b CharmSpec>)>;

        let mut chosen: Vec<&'a CharmSpec> = Vec::new();
        let mut best: SalvBest<'a> = None;

        #[allow(clippy::too_many_arguments)]
        fn dfs<'a>(
            g_idx: usize,
            rem_slots: i32,
            leaf_acc: Stats,
            chosen: &mut Vec<&'a CharmSpec>,
            groups: &[CharmGroup],
            pool: &[&'a CharmSpec],
            rest_solver: &mut CharmSolver<'a>,
            reqs: (i32, i32),
            caps: [i32; 4],
            base_caps: [i32; 4],
            res_axes: usize,
            c: &BuildConstraints,
            mode: SearchMode,
            class: CharClass,
            best: &mut SalvBest<'a>,
        ) {
            if g_idx == groups.len() {
                let leaf_d = leaf_acc.with_aura_ele_res(&c.skills);
                let Some(mut rest) =
                    rest_solver.solve_with_budget(leaf_d, reqs, rem_slots.max(0), 0)
                else {
                    return;
                };
                let mut fr = leaf_d.fr;
                let mut lr = leaf_d.lr;
                let mut cr = leaf_d.cr;
                let mut pr = leaf_d.pr;
                let mut tot_sk = 0i32;
                let mut tot_mf = 0i32;
                let mut tot_frw = 0i32;
                let mut tot_life = 0i32;
                for &ch in chosen.iter() {
                    tot_sk += ch.skills_total();
                    tot_mf += ch.mf;
                    tot_frw += ch.frw;
                    tot_life += charm_eff_life(ch, class);
                }
                for &ch in &rest {
                    fr += ch.fr;
                    lr += ch.lr;
                    cr += ch.cr;
                    pr += ch.pr;
                    tot_sk += ch.skills_total();
                    tot_mf += ch.mf;
                    tot_frw += ch.frw;
                    tot_life += charm_eff_life(ch, class);
                }
                let res_vals = [fr, lr, cr, pr];
                let sum_caps =
                    |cs: [i32; 4]| -> i32 { (0..res_axes).map(|r| res_vals[r].min(cs[r])).sum() };
                let score = match mode {
                    SearchMode::MaxRes => [sum_caps(caps), tot_sk, tot_life, 0],
                    SearchMode::LevelingRes | SearchMode::Survival => {
                        [sum_caps(base_caps), tot_sk, tot_life, 0]
                    }
                    SearchMode::Power | SearchMode::Leveling => {
                        [tot_sk, sum_caps(base_caps), tot_life, 0]
                    }
                    SearchMode::Mf | SearchMode::MfSpeed => {
                        [tot_mf, tot_sk, sum_caps(base_caps), tot_life]
                    }
                    SearchMode::Speed => [tot_frw, tot_sk, sum_caps(base_caps), tot_life],
                    SearchMode::Lk | SearchMode::MaxLife => {
                        [tot_life, tot_sk, sum_caps(base_caps), 0]
                    }
                };
                if best.as_ref().is_none_or(|(bs, _)| score > *bs) {
                    rest.extend_from_slice(chosen);
                    *best = Some((score, rest));
                }
                return;
            }

            // Branch 0: take none from this group.
            dfs(
                g_idx + 1,
                rem_slots,
                leaf_acc,
                chosen,
                groups,
                pool,
                rest_solver,
                reqs,
                caps,
                base_caps,
                res_axes,
                c,
                mode,
                class,
                best,
            );

            match &groups[g_idx] {
                CharmGroup::Unique { options, .. } => {
                    for &idx in options {
                        let ch = pool[idx];
                        if ch.size <= rem_slots {
                            chosen.push(ch);
                            dfs(
                                g_idx + 1,
                                rem_slots - ch.size,
                                leaf_acc.add(ch.to_stats()),
                                chosen,
                                groups,
                                pool,
                                rest_solver,
                                reqs,
                                caps,
                                base_caps,
                                res_axes,
                                c,
                                mode,
                                class,
                                best,
                            );
                            chosen.pop();
                        }
                    }
                }
                CharmGroup::Multi { members, size, .. } => {
                    let max_take =
                        ((rem_slots / (*size).max(1)).max(0) as usize).min(members.len());
                    let mut cur_acc = leaf_acc;
                    for (k, &idx) in members.iter().take(max_take).enumerate() {
                        let ch = pool[idx];
                        chosen.push(ch);
                        cur_acc = cur_acc.add(ch.to_stats());
                        dfs(
                            g_idx + 1,
                            rem_slots - *size * (k as i32 + 1),
                            cur_acc,
                            chosen,
                            groups,
                            pool,
                            rest_solver,
                            reqs,
                            caps,
                            base_caps,
                            res_axes,
                            c,
                            mode,
                            class,
                            best,
                        );
                    }
                    chosen.truncate(chosen.len() - max_take);
                }
            }
        }

        dfs(
            0,
            slot_budget.max(0),
            leaf,
            &mut chosen,
            groups,
            pool,
            rest_solver,
            reqs,
            caps,
            base_caps,
            res_axes,
            c,
            mode,
            class,
            &mut best,
        );
        best.map(|(_, charms)| charms)
    }
}
