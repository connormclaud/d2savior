use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasherDefault, Hasher};

#[derive(Default)]
pub(super) struct FxHasher(u64);

impl Hasher for FxHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        const K: u64 = 0x517c_c1b7_2722_0a95;
        let mut h = self.0;
        let (chunks, rem) = bytes.as_chunks::<8>();
        for &chunk in chunks {
            let word = u64::from_ne_bytes(chunk);
            h = (h.rotate_left(5) ^ word).wrapping_mul(K);
        }
        if !rem.is_empty() {
            let mut tail = 0u64;
            for &b in rem {
                tail = (tail << 8) | u64::from(b);
            }
            h = (h.rotate_left(5) ^ tail).wrapping_mul(K);
        }
        self.0 = h;
    }

    #[inline]
    fn write_i32(&mut self, i: i32) {
        const K: u64 = 0x517c_c1b7_2722_0a95;
        self.0 = (self.0.rotate_left(5) ^ u64::from(i as u32)).wrapping_mul(K);
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        const K: u64 = 0x517c_c1b7_2722_0a95;
        self.0 = (self.0.rotate_left(5) ^ (i as u64)).wrapping_mul(K);
    }
}

pub(super) type FastHashMap<K, V> = HashMap<K, V, BuildHasherDefault<FxHasher>>;

use super::greedy::{charm_eff_life, charm_eff_mana, charm_stat_ub};
use crate::dps::{CthEval, FastLeafDps};
use crate::stats::Stats;
use crate::types::{CharClass, CharmSpec, Half};

macro_rules! with_stat_totals_scalars {
    ($mac:ident) => {
        $mac!(
            str_bonus: i32,
            dex_bonus: i32,
            fhr: i32,
            frw: i32,
            skills: i32,
            all_skills: i32,
            class_skills: i32,
            general_skills: i32,
            action_skills: i32,
            aura_skills: i32,
            mf: i32,
            ar: i32,
            flat_phys_2x: Half,
            flat_fire_2x: Half,
            flat_elem_2x: Half,
            psn_dps_2x: Half,
        );
    };
}

macro_rules! define_stat_totals {
    ($( $field:ident : $ty:ty ),* $(,)?) => {
        #[derive(Clone, Copy, Default)]
        pub(super) struct StatTotals {
            $( pub(super) $field: $ty, )*
            pub(super) res: [i32; 4],
        }

        impl StatTotals {
            pub(super) fn from_charm(c: &CharmSpec) -> Self {
                Self {
                    str_bonus: c.str_bonus,
                    dex_bonus: c.dex_bonus,
                    fhr: c.fhr,
                    frw: c.frw,
                    res: [c.fr, c.lr, c.cr, c.pr],
                    skills: c.skills_total(),
                    all_skills: c.all_skills,
                    class_skills: c.skills,
                    general_skills: c.general_skills(),
                    action_skills: c.action_skills,
                    aura_skills: c.aura_skills,
                    mf: c.mf,
                    ar: c.ar,
                    flat_phys_2x: c.flat_phys_2x,
                    flat_fire_2x: c.flat_fire_2x,
                    flat_elem_2x: c.flat_elem_2x,
                    psn_dps_2x: c.psn_dps_2x,
                }
            }

            pub(super) fn from_pool_ub(pool: &[&CharmSpec], max_slots: i32) -> Self {
                Self {
                    str_bonus: charm_stat_ub(pool, max_slots, |ch| ch.str_bonus),
                    dex_bonus: charm_stat_ub(pool, max_slots, |ch| ch.dex_bonus),
                    fhr: charm_stat_ub(pool, max_slots, |ch| ch.fhr),
                    frw: charm_stat_ub(pool, max_slots, |ch| ch.frw),
                    res: [
                        charm_stat_ub(pool, max_slots, |ch| ch.fr),
                        charm_stat_ub(pool, max_slots, |ch| ch.lr),
                        charm_stat_ub(pool, max_slots, |ch| ch.cr),
                        charm_stat_ub(pool, max_slots, |ch| ch.pr),
                    ],
                    skills: charm_stat_ub(pool, max_slots, |ch| ch.skills_total()),
                    all_skills: charm_stat_ub(pool, max_slots, |ch| ch.all_skills),
                    class_skills: charm_stat_ub(pool, max_slots, |ch| ch.skills),
                    general_skills: charm_stat_ub(pool, max_slots, |ch| ch.general_skills()),
                    action_skills: charm_stat_ub(pool, max_slots, |ch| ch.action_skills),
                    aura_skills: charm_stat_ub(pool, max_slots, |ch| ch.aura_skills),
                    mf: charm_stat_ub(pool, max_slots, |ch| ch.mf),
                    ar: charm_stat_ub(pool, max_slots, |ch| ch.ar),
                    flat_phys_2x: Half::from_raw(charm_stat_ub(pool, max_slots, |ch| {
                        ch.flat_phys_2x.raw()
                    })),
                    flat_fire_2x: Half::from_raw(charm_stat_ub(pool, max_slots, |ch| {
                        ch.flat_fire_2x.raw()
                    })),
                    flat_elem_2x: Half::from_raw(charm_stat_ub(pool, max_slots, |ch| {
                        ch.flat_elem_2x.raw()
                    })),
                    psn_dps_2x: Half::from_raw(charm_stat_ub(pool, max_slots, |ch| {
                        ch.psn_dps_2x.raw()
                    })),
                }
            }

            pub(super) fn max_each(self, o: Self) -> Self {
                Self {
                    $( $field: self.$field.max(o.$field), )*
                    res: [
                        self.res[0].max(o.res[0]),
                        self.res[1].max(o.res[1]),
                        self.res[2].max(o.res[2]),
                        self.res[3].max(o.res[3]),
                    ],
                }
            }

            pub(super) fn clamp_non_neg(self) -> Self {
                Self {
                    $( $field: self.$field.max(<$ty>::default()), )*
                    res: [
                        self.res[0].max(0),
                        self.res[1].max(0),
                        self.res[2].max(0),
                        self.res[3].max(0),
                    ],
                }
            }

            pub(super) fn add_scaled(self, o: Self, k: i32) -> Self {
                Self {
                    $( $field: self.$field + o.$field * k, )*
                    res: [
                        self.res[0] + o.res[0] * k,
                        self.res[1] + o.res[1] * k,
                        self.res[2] + o.res[2] * k,
                        self.res[3] + o.res[3] * k,
                    ],
                }
            }

            pub(super) fn add_to_stats(self, leaf: Stats) -> Stats {
                Stats {
                    all_skills: leaf.all_skills + self.all_skills,
                    class_skills: leaf.class_skills + self.class_skills,
                    action_skill_bonus: leaf.action_skill_bonus + self.action_skills,
                    aura_skill_bonus: leaf.aura_skill_bonus + self.aura_skills,
                    def_skill: leaf.def_skill + self.action_skills,
                    str_bonus: leaf.str_bonus + self.str_bonus,
                    dex_bonus: leaf.dex_bonus + self.dex_bonus,
                    fhr: leaf.fhr + self.fhr,
                    frw: leaf.frw + self.frw,
                    mf: leaf.mf + self.mf,
                    fr: leaf.fr + self.res[0],
                    lr: leaf.lr + self.res[1],
                    cr: leaf.cr + self.res[2],
                    pr: leaf.pr + self.res[3],
                    ar: leaf.ar + self.ar,
                    flat_phys_2x: leaf.flat_phys_2x + self.flat_phys_2x,
                    flat_fire_2x: leaf.flat_fire_2x + self.flat_fire_2x,
                    flat_elem_2x: leaf.flat_elem_2x + self.flat_elem_2x,
                    psn_dps_2x: leaf.psn_dps_2x + self.psn_dps_2x,
                    ..leaf
                }
            }
        }
    };
}

with_stat_totals_scalars!(define_stat_totals);

#[derive(Clone)]
pub(super) enum CharmGroup {
    Unique {
        options: Vec<usize>,
        max_pos: StatTotals,
        min_size: i32,
        min_neg_res: [i32; 4],
    },
    Multi {
        members: Vec<usize>,
        size: i32,
        stats: StatTotals,
    },
}

impl CharmGroup {
    pub(super) fn max_pos_total(&self) -> StatTotals {
        match self {
            Self::Unique { max_pos, .. } => *max_pos,
            Self::Multi { members, stats, .. } => {
                StatTotals::default().add_scaled(stats.clamp_non_neg(), members.len() as i32)
            }
        }
    }

    pub(super) fn min_neg_res(&self) -> [i32; 4] {
        match self {
            Self::Unique { min_neg_res, .. } => *min_neg_res,
            Self::Multi { members, stats, .. } => {
                let k = members.len() as i32;
                [
                    stats.res[0].min(0) * k,
                    stats.res[1].min(0) * k,
                    stats.res[2].min(0) * k,
                    stats.res[3].min(0) * k,
                ]
            }
        }
    }

    pub(super) fn ub_entry_with_pool(
        &self,
        pool: &[&CharmSpec],
        extract: impl Fn(&CharmSpec) -> i32,
    ) -> Option<(i32, i32, i32)> {
        match self {
            Self::Unique {
                options, min_size, ..
            } => {
                let max_val = options.iter().map(|&i| extract(pool[i])).max().unwrap_or(0);
                if max_val > 0 {
                    Some((max_val, *min_size, 1))
                } else {
                    None
                }
            }
            Self::Multi { members, size, .. } => {
                let max_val = members.iter().map(|&i| extract(pool[i])).max().unwrap_or(0);
                if max_val > 0 {
                    Some((max_val, *size, members.len() as i32))
                } else {
                    None
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct CharmCacheKey {
    pub(super) sunder_idx: usize,
    pub(super) slot_budget: i32,
    pub(super) need_str: i32,
    pub(super) need_dex: i32,
    pub(super) need_fhr: i32,
    pub(super) need_frw: i32,
    pub(super) need_mf: i32,
    pub(super) delta_res: [i32; 4],
    pub(super) room: [i32; 4],
}

const MAX_PURE_LUT: usize = 1024;

#[derive(Clone, Default)]
pub(super) struct PureAxisDp {
    pub(super) best_gain: Vec<i32>,
    pub(super) best_picks: Vec<Vec<usize>>,
    pub(super) min_slots_lut: Vec<u16>,
    pub(super) max_gain: i32,
}

impl PureAxisDp {
    pub(super) fn build(
        items: &[(usize, &CharmSpec, i32)],
        max_slots: i32,
        class: CharClass,
        uses_ar: bool,
    ) -> Self {
        if items.is_empty() {
            return Self {
                best_gain: vec![0],
                best_picks: vec![Vec::new()],
                min_slots_lut: Vec::new(),
                max_gain: 0,
            };
        }
        let cap = max_slots.max(0) as usize;
        let mut best_gain = vec![0i32; cap + 1];
        let mut best_tie = vec![(0i32, 0i32, 0i32, 0i32, 0i32, 0i32); cap + 1];
        let mut best_picks = vec![Vec::new(); cap + 1];

        for &(idx, ch, val) in items {
            let sz = ch.size as usize;
            if val <= 0 || sz == 0 || sz > cap {
                continue;
            }
            for s in (sz..=cap).rev() {
                let cand_gain = best_gain[s - sz] + val;
                let prev_tie = best_tie[s - sz];
                let cand_tie = (
                    prev_tie.0 + ch.skills_total(),
                    prev_tie.1 + ch.all_skills,
                    prev_tie.2 + charm_eff_life(ch, class),
                    prev_tie.3 + charm_eff_mana(ch, class),
                    prev_tie.4 + ch.frw,
                    prev_tie.5 + if uses_ar { ch.ar } else { 0 },
                );
                if (cand_gain, cand_tie) > (best_gain[s], best_tie[s]) {
                    best_gain[s] = cand_gain;
                    best_tie[s] = cand_tie;
                    let mut picks = best_picks[s - sz].clone();
                    picks.push(idx);
                    best_picks[s] = picks;
                }
            }
        }

        for s in 1..=cap {
            if (best_gain[s - 1], best_tie[s - 1]) > (best_gain[s], best_tie[s]) {
                best_gain[s] = best_gain[s - 1];
                best_tie[s] = best_tie[s - 1];
                best_picks[s] = best_picks[s - 1].clone();
            }
        }

        let max_gain = best_gain[cap];
        let min_slots_lut =
            if max_gain > 0 && (max_gain as usize) <= MAX_PURE_LUT && cap <= u16::MAX as usize {
                let mut lut = vec![0u16; max_gain as usize + 1];
                let mut s = 0usize;
                for (need, slot) in lut.iter_mut().enumerate().skip(1) {
                    while s < best_gain.len() && best_gain[s] < need as i32 {
                        s += 1;
                    }
                    *slot = s as u16;
                }
                lut
            } else {
                Vec::new()
            };
        Self {
            best_gain,
            best_picks,
            min_slots_lut,
            max_gain,
        }
    }

    #[inline]
    pub(super) fn min_slots_for(&self, need: i32) -> Option<usize> {
        if need <= 0 {
            return Some(0);
        }
        if need > self.max_gain {
            return None;
        }
        if let Some(&s) = self.min_slots_lut.get(need as usize) {
            return Some(usize::from(s));
        }
        Some(self.best_gain.partition_point(|&g| g < need))
    }
}

#[derive(Clone, Copy)]
pub(super) struct UbGroupEntry {
    pub(super) g_idx: u32,
    pub(super) val: i32,
    pub(super) size: i32,
    pub(super) count: i32,
}

#[inline(always)]
pub(super) fn div_floor_charm_size(rem: i32, size: i32) -> i32 {
    debug_assert!(rem >= 0 && size > 0);
    match size {
        1 => rem,
        2 => rem >> 1,
        3 => ((rem as u32) / 3) as i32,
        s => rem / s,
    }
}

#[inline(always)]
pub(super) fn div_ceil_charm_size(num: i32, size: i32) -> i32 {
    debug_assert!(num >= 0 && size > 0);
    match size {
        1 => num,
        2 => ((num as u32 + 1) >> 1) as i32,
        3 => (num as u32).div_ceil(3) as i32,
        s => (num + s - 1) / s,
    }
}

/// Scale factor for joint multi-axis feasibility pruning (`axis_w[d] * pure_val <= JOINT_W * pure_size`).
pub(super) const JOINT_W: i64 = 65_536;

/// Precomputed per-group upper-bound gains across the 9 feasibility axes
/// (`[str, dex, fhr, fr, lr, cr, pr, frw, mf]`) scaled by `axis_w[d]` for fast
/// multiply-free joint slot pruning in `dfs_charms`.
#[derive(Clone, Copy)]
pub(super) struct GroupJointUb {
    pub(super) w_gains: [u32; 9],
    pub(super) axis_mask: u16,
    pub(super) size: i32,
    pub(super) count: i32,
}

/// Compact precomputed resistance entry for fast bucketed fractional knapsack in `max_res_gain_ub`.
#[derive(Clone, Copy)]
pub(super) struct ResUbGroup {
    pub(super) res: [i32; 4],
    pub(super) size: i32,
    pub(super) count: i32,
    pub(super) cap: i32,
    pub(super) mul: usize,
}

#[inline]
pub(super) const fn res_density_mul(size: i32) -> usize {
    match size {
        1 => 6,
        2 => 3,
        3 => 2,
        _ => 0,
    }
}

pub(super) fn sorted_ub_entries(
    groups: &[CharmGroup],
    pool: &[&CharmSpec],
    pure_axis_items: &[(usize, &CharmSpec, i32)],
    extract: impl Fn(&CharmSpec) -> i32,
) -> Vec<UbGroupEntry> {
    let mut out = Vec::new();
    for (g_idx, g) in groups.iter().enumerate() {
        if let Some((val, size, count)) = g.ub_entry_with_pool(pool, &extract) {
            let g_idx = u32::try_from(g_idx).expect("group index fits in u32");
            out.push(UbGroupEntry {
                g_idx,
                val,
                size,
                count,
            });
        }
    }
    if !pure_axis_items.is_empty() {
        let mut by_val_size: BTreeMap<(i32, i32), i32> = BTreeMap::new();
        for &(idx, _, _) in pure_axis_items {
            let ch = pool[idx];
            let val = extract(ch);
            if val > 0 {
                *by_val_size.entry((val, ch.size.max(1))).or_insert(0) += 1;
            }
        }
        for ((val, size), count) in by_val_size {
            out.push(UbGroupEntry {
                g_idx: u32::MAX,
                val,
                size,
                count,
            });
        }
    }
    out.sort_by(|a, b| {
        (i64::from(b.val) * i64::from(a.size)).cmp(&(i64::from(a.val) * i64::from(b.size)))
    });
    out
}

#[derive(Clone, Copy, Default)]
pub(super) struct PureDpsState {
    pub(super) ar: i32,
    pub(super) phys_2x: Half,
    pub(super) elem_2x: Half,
    pub(super) fire_2x: Half,
    pub(super) psn_2x: Half,
    pub(super) picks: u64,
    pub(super) ar_idx: u16,
}

#[derive(Default, Clone)]
struct PureDpsGroup {
    size: i32,
    flat_phys_2x: Half,
    flat_fire_2x: Half,
    flat_elem_2x: Half,
    psn_dps_2x: Half,
    prefix_ar: Vec<i32>,
    prefix_mask: Vec<u64>,
}

#[derive(Default, Clone)]
pub(super) struct PureDpsSolver {
    pub(super) item_indices: Vec<usize>,
    pareto_by_slot: Vec<Vec<PureDpsState>>,
    unique_ars: Vec<i32>,
    max_stats_by_slot: Vec<(i32, Half, Half, Half, Half)>,
}

pub(super) struct PureDpsBuild<'a> {
    pub(super) solver: PureDpsSolver,
    pub(super) ub_items: Vec<(usize, &'a CharmSpec, i32)>,
    pub(super) overflow: Vec<usize>,
}

impl PureDpsSolver {
    pub(super) fn is_empty(&self) -> bool {
        self.item_indices.is_empty()
    }

    pub(super) fn build<'a>(
        pool: &[&'a CharmSpec],
        pure_indices: &[usize],
        max_slots: i32,
    ) -> PureDpsBuild<'a> {
        let mut by_key: BTreeMap<[i32; 5], Vec<usize>> = BTreeMap::new();
        for &idx in pure_indices {
            let ch = pool[idx];
            let key = [
                ch.size.max(1),
                ch.flat_phys_2x.raw(),
                ch.flat_fire_2x.raw(),
                ch.flat_elem_2x.raw(),
                ch.psn_dps_2x.raw(),
            ];
            by_key.entry(key).or_default().push(idx);
        }
        let mut by_key_sorted: Vec<([i32; 5], Vec<usize>)> = by_key.into_iter().collect();
        by_key_sorted.sort_by_key(|(k, _)| std::cmp::Reverse([k[1], k[2], k[3], k[4], k[0]]));

        let mut item_indices = Vec::new();
        let mut groups = Vec::new();
        let mut ub_items = Vec::new();
        let mut overflow = Vec::new();

        for (key, mut members) in by_key_sorted {
            let size = key[0];
            members.sort_by(|&a, &b| pool[b].ar.cmp(&pool[a].ar));
            let max_copies = (max_slots / size).max(0) as usize;
            members.truncate(max_copies);
            if members.is_empty() {
                continue;
            }
            let room = 64usize.saturating_sub(item_indices.len());
            if members.len() > room {
                overflow.extend_from_slice(&members[room..]);
                members.truncate(room);
            }
            if members.is_empty() {
                continue;
            }
            let mut prefix_ar = Vec::with_capacity(members.len() + 1);
            let mut prefix_mask = Vec::with_capacity(members.len() + 1);
            prefix_ar.push(0);
            prefix_mask.push(0);
            let mut acc_ar = 0i32;
            let mut acc_mask = 0u64;
            for &idx in &members {
                let bit = 1u64 << item_indices.len();
                item_indices.push(idx);
                ub_items.push((idx, pool[idx], 0));
                acc_ar += pool[idx].ar;
                acc_mask |= bit;
                prefix_ar.push(acc_ar);
                prefix_mask.push(acc_mask);
            }
            groups.push(PureDpsGroup {
                size,
                flat_phys_2x: Half::from_raw(key[1]),
                flat_fire_2x: Half::from_raw(key[2]),
                flat_elem_2x: Half::from_raw(key[3]),
                psn_dps_2x: Half::from_raw(key[4]),
                prefix_ar,
                prefix_mask,
            });
        }

        let pareto_by_slot = if groups.is_empty() || max_slots <= 0 {
            Vec::new()
        } else {
            let cap = max_slots as usize;
            let mut dp: Vec<Vec<PureDpsState>> = vec![Vec::new(); cap + 1];
            dp[0].push(PureDpsState::default());

            for g in &groups {
                let g_sz = g.size as usize;
                let max_k = g.prefix_ar.len() - 1;
                let mut touched = vec![false; cap + 1];
                for s in (0..=cap).rev() {
                    if dp[s].is_empty() {
                        continue;
                    }
                    let src_len = dp[s].len();
                    for k in 1..=max_k {
                        let ns = s + k * g_sz;
                        if ns > cap {
                            break;
                        }
                        touched[ns] = true;
                        let d_ar = g.prefix_ar[k];
                        let d_phys = (k as i32) * g.flat_phys_2x;
                        let d_fire = (k as i32) * g.flat_fire_2x;
                        let d_elem = (k as i32) * g.flat_elem_2x;
                        let d_psn = (k as i32) * g.psn_dps_2x;
                        let mask = g.prefix_mask[k];
                        for i in 0..src_len {
                            let st = dp[s][i];
                            dp[ns].push(PureDpsState {
                                ar: st.ar + d_ar,
                                phys_2x: st.phys_2x + d_phys,
                                elem_2x: st.elem_2x + d_elem,
                                fire_2x: st.fire_2x + d_fire,
                                psn_2x: st.psn_2x + d_psn,
                                picks: st.picks | mask,
                                ar_idx: 0,
                            });
                        }
                    }
                }

                for (ns, list) in dp.iter_mut().enumerate() {
                    if !touched[ns] || list.len() <= 1 {
                        continue;
                    }
                    list.sort_by(|a, b| {
                        b.ar.cmp(&a.ar)
                            .then_with(|| b.phys_2x.cmp(&a.phys_2x))
                            .then_with(|| b.elem_2x.cmp(&a.elem_2x))
                            .then_with(|| b.fire_2x.cmp(&a.fire_2x))
                            .then_with(|| b.psn_2x.cmp(&a.psn_2x))
                            .then_with(|| a.picks.cmp(&b.picks))
                    });
                    let mut kept: Vec<PureDpsState> = Vec::with_capacity(list.len());
                    'outer: for &cand in list.iter() {
                        for &prev in &kept {
                            if prev.ar >= cand.ar
                                && prev.phys_2x >= cand.phys_2x
                                && prev.elem_2x >= cand.elem_2x
                                && prev.fire_2x >= cand.fire_2x
                                && prev.psn_2x >= cand.psn_2x
                            {
                                continue 'outer;
                            }
                        }
                        kept.push(cand);
                    }
                    *list = kept;
                }
            }

            let mut frontier: Vec<PureDpsState> = vec![PureDpsState::default()];
            for list in dp.iter_mut().skip(1) {
                list.retain(|cand| {
                    !frontier.iter().any(|prev| {
                        prev.ar >= cand.ar
                            && prev.phys_2x >= cand.phys_2x
                            && prev.elem_2x >= cand.elem_2x
                            && prev.fire_2x >= cand.fire_2x
                            && prev.psn_2x >= cand.psn_2x
                    })
                });
                for &st in list.iter() {
                    frontier.retain(|f| {
                        !(st.ar >= f.ar
                            && st.phys_2x >= f.phys_2x
                            && st.elem_2x >= f.elem_2x
                            && st.fire_2x >= f.fire_2x
                            && st.psn_2x >= f.psn_2x)
                    });
                    frontier.push(st);
                }
            }
            dp
        };

        let mut unique_ars = Vec::new();
        let mut max_stats_by_slot = Vec::new();
        let mut pareto_by_slot = pareto_by_slot;
        if !pareto_by_slot.is_empty() {
            let mut ar_map: HashMap<i32, u16> = HashMap::new();
            max_stats_by_slot.reserve(pareto_by_slot.len());
            let mut run = (0i32, Half::ZERO, Half::ZERO, Half::ZERO, Half::ZERO);
            for (s, list) in pareto_by_slot.iter_mut().enumerate() {
                if s > 0 {
                    for st in list.iter_mut() {
                        run.0 = run.0.max(st.ar);
                        run.1 = run.1.max(st.phys_2x);
                        run.2 = run.2.max(st.elem_2x);
                        run.3 = run.3.max(st.fire_2x);
                        run.4 = run.4.max(st.psn_2x);
                        st.ar_idx = if let Some(&idx) = ar_map.get(&st.ar) {
                            idx
                        } else if unique_ars.len() < u16::MAX as usize {
                            let idx = unique_ars.len() as u16;
                            unique_ars.push(st.ar);
                            ar_map.insert(st.ar, idx);
                            idx
                        } else {
                            u16::MAX
                        };
                    }
                }
                max_stats_by_slot.push(run);
            }
        }

        PureDpsBuild {
            solver: Self {
                item_indices,
                pareto_by_slot,
                unique_ars,
                max_stats_by_slot,
            },
            ub_items,
            overflow,
        }
    }

    #[inline]
    pub(super) fn max_dps_ub(&self, fast: &FastLeafDps, max_s: usize) -> f64 {
        if self.max_stats_by_slot.is_empty() || max_s == 0 {
            return fast.eval_eff_dps();
        }
        let lim = max_s.min(self.max_stats_by_slot.len() - 1);
        let (ar, phys, elem, fire, psn) = self.max_stats_by_slot[lim];
        fast.eval_dps(ar, phys, elem, fire, psn)
    }

    pub(super) fn solve_for_leaf_into(
        &self,
        fast: &FastLeafDps,
        max_s: usize,
        cth_cache: &mut Vec<Option<CthEval>>,
        out: &mut Vec<(f64, u64)>,
    ) {
        out.clear();
        let base_dps = fast.eval_eff_dps();
        if self.pareto_by_slot.is_empty() || max_s == 0 {
            out.resize(max_s + 1, (base_dps, 0));
            return;
        }
        out.push((base_dps, 0));
        let lim = max_s.min(self.pareto_by_slot.len() - 1);
        if fast.cth_is_const {
            let mut cth = fast.const_cth_eval();
            for s in 1..=lim {
                let mut best = out[s - 1];
                for st in &self.pareto_by_slot[s] {
                    let v = fast
                        .eval_dps_with_cth(&mut cth, st.phys_2x, st.elem_2x, st.fire_2x, st.psn_2x);
                    if v > best.0 {
                        best = (v, st.picks);
                    }
                }
                out.push(best);
            }
        } else {
            cth_cache.clear();
            cth_cache.resize(self.unique_ars.len(), None);
            for s in 1..=lim {
                let mut best = out[s - 1];
                for st in &self.pareto_by_slot[s] {
                    let idx = st.ar_idx as usize;
                    let mut fallback;
                    let cth_ref = if idx < cth_cache.len() {
                        cth_cache[idx].get_or_insert_with(|| fast.eval_cth_no_psn(st.ar))
                    } else {
                        fallback = fast.eval_cth_no_psn(st.ar);
                        &mut fallback
                    };
                    let v = fast
                        .eval_dps_with_cth(cth_ref, st.phys_2x, st.elem_2x, st.fire_2x, st.psn_2x);
                    if v > best.0 {
                        best = (v, st.picks);
                    }
                }
                out.push(best);
            }
        }
        if max_s > lim {
            let last = *out.last().unwrap_or(&(base_dps, 0));
            out.resize(max_s + 1, last);
        }
    }

    #[cfg(test)]
    pub(super) fn solve_for_leaf(&self, fast: &FastLeafDps, max_s: usize) -> Vec<(f64, u64)> {
        let mut cth_cache = Vec::new();
        let mut out = Vec::with_capacity(max_s + 1);
        self.solve_for_leaf_into(fast, max_s, &mut cth_cache, &mut out);
        out
    }
}

#[inline]
pub(super) fn min_slots_for_val(table: &[i32], deficit: i32) -> i32 {
    if deficit <= 0 {
        return 0;
    }
    table
        .iter()
        .position(|&v| v >= deficit)
        .map_or(i32::MAX, |s| s as i32)
}

#[inline]
pub(super) fn min_slots_for_res_axis(table: &[[i32; 4]], axis: usize, deficit: i32) -> i32 {
    if deficit <= 0 {
        return 0;
    }
    table
        .iter()
        .position(|row| row[axis] >= deficit)
        .map_or(i32::MAX, |s| s as i32)
}

pub(super) fn eval_sorted_ub(entries: &[UbGroupEntry], min_g_idx: usize, rem_slots: i32) -> i32 {
    eval_sorted_ub_capped(entries, min_g_idx, rem_slots, i32::MAX)
}

#[inline]
pub(super) fn eval_sorted_ub_capped(
    entries: &[UbGroupEntry],
    min_g_idx: usize,
    mut rem_slots: i32,
    cap: i32,
) -> i32 {
    if rem_slots <= 0 || cap <= 0 {
        return 0;
    }
    let min_g = min_g_idx.min(u32::MAX as usize) as u32;
    let mut ub = 0;
    for e in entries {
        if e.g_idx < min_g {
            continue;
        }
        if e.size <= 0 {
            ub += e.val * e.count;
            if ub >= cap {
                return cap;
            }
            continue;
        }
        let max_take = div_floor_charm_size(rem_slots, e.size).min(e.count);
        if max_take > 0 {
            ub += e.val * max_take;
            if ub >= cap {
                return cap;
            }
            rem_slots -= max_take * e.size;
        }
        if rem_slots > 0 && max_take < e.count {
            ub += div_ceil_charm_size(e.val * rem_slots, e.size);
            return ub.min(cap);
        }
        if rem_slots == 0 {
            break;
        }
    }
    ub.min(cap)
}

/// Precomputed exact bounded-knapsack upper bound table indexed by `(g_idx, rem_slots)`.
///
/// For any `g_idx <= groups.len()` and `0 <= rem_slots < stride`, `get_checked(g_idx, rem_slots)`
/// returns the exact maximum value achievable in at most `rem_slots` slots from `groups[g_idx..]`
/// plus the axis's pure charms (`pure_best_gain`).
pub(super) struct SuffixUbTable {
    stride: usize,
    data: Vec<i32>,
}

impl SuffixUbTable {
    pub(super) fn build(
        groups: &[CharmGroup],
        pool: &[&CharmSpec],
        pure_best_gain: Option<&[i32]>,
        max_slots: i32,
        extract: impl Fn(&CharmSpec) -> i32,
    ) -> Self {
        let max_s = max_slots.max(0) as usize;
        let stride = max_s + 1;
        let n = groups.len();
        let mut data = vec![0i32; (n + 1) * stride];

        if let Some(pure) = pure_best_gain
            && !pure.is_empty()
        {
            let base_row = &mut data[n * stride..(n + 1) * stride];
            let last = pure.len() - 1;
            for (s, cell) in base_row.iter_mut().enumerate() {
                *cell = pure[s.min(last)];
            }
        }

        for g in (0..n).rev() {
            let split = (g + 1) * stride;
            let (head, tail) = data.split_at_mut(split);
            let row_g = &mut head[g * stride..split];
            let row_next = &tail[..stride];
            row_g.copy_from_slice(row_next);

            match &groups[g] {
                CharmGroup::Unique { options, .. } => {
                    for &opt_idx in options {
                        let ch = pool[opt_idx];
                        let val = extract(ch);
                        if val <= 0 {
                            continue;
                        }
                        let sz = ch.size.max(0) as usize;
                        if sz == 0 {
                            for s in 0..=max_s {
                                row_g[s] = row_g[s].max(row_next[s].saturating_add(val));
                            }
                        } else if sz <= max_s {
                            for s in sz..=max_s {
                                row_g[s] = row_g[s].max(row_next[s - sz].saturating_add(val));
                            }
                        }
                    }
                }
                CharmGroup::Multi { members, size, .. } => {
                    let Some(&rep_idx) = members.first() else {
                        continue;
                    };
                    let val = extract(pool[rep_idx]);
                    if val <= 0 {
                        continue;
                    }
                    let count = members.len();
                    let sz = (*size).max(0) as usize;
                    if sz == 0 {
                        let add = val.saturating_mul(count as i32);
                        for s in 0..=max_s {
                            row_g[s] = row_next[s].saturating_add(add);
                        }
                    } else if sz <= max_s {
                        for k in 1..=count {
                            let cost = k * sz;
                            if cost > max_s {
                                break;
                            }
                            let gain = val.saturating_mul(k as i32);
                            for s in cost..=max_s {
                                row_g[s] = row_g[s].max(row_next[s - cost].saturating_add(gain));
                            }
                        }
                    }
                }
            }
        }

        Self { stride, data }
    }

    #[inline(always)]
    pub(super) fn get_checked(&self, g_idx: usize, rem_slots: i32) -> Option<i32> {
        if rem_slots < 0 {
            return Some(0);
        }
        let s = rem_slots as usize;
        if s < self.stride {
            Some(self.data[g_idx * self.stride + s])
        } else {
            None
        }
    }
}
