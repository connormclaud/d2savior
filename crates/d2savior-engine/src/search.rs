use std::cell::Cell;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};

thread_local! {
    static SEQUENTIAL_SEARCH_DEPTH: Cell<usize> = const { Cell::new(0) };
}

/// RAII guard that suppresses nested parallel search fan-out on the current thread.
pub struct SequentialSearchGuard;

impl Drop for SequentialSearchGuard {
    fn drop(&mut self) {
        SEQUENTIAL_SEARCH_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

/// Suppress nested parallel search fan-out on the current thread while the returned guard lives.
#[must_use]
pub fn sequential_search_guard() -> SequentialSearchGuard {
    SEQUENTIAL_SEARCH_DEPTH.with(|d| d.set(d.get() + 1));
    SequentialSearchGuard
}

#[inline]
fn is_sequential_search() -> bool {
    SEQUENTIAL_SEARCH_DEPTH.with(Cell::get) > 0
}

use crate::charms::{
    CharmSolver, DpsBest, DpsLeafInput, LIFE_LAGRANGE_WEIGHTS, LifeRefineIndex, SharedCharmCaches,
};
use crate::dps::{HandWeapon, OffenseProfile, WeaponClass};
#[cfg(test)]
use crate::eval::eval_build_summary;
use crate::eval::{
    CharmTotals, EvalSummary, compute_block_pct, compute_holy_shield, compute_life_no_bo_and_bo,
    eval_build_summary_with_reqs, eval_build_summary_with_totals, eval_summary_non_dps_charm_swap,
    is_non_dps_charm_swap, min_dex_for_block, res_caps,
};
use crate::objective::{
    BuildScore, ScoreTuple, score_eval_summary, uber_ele_res_ub, uses_uber_death_cost,
};
use crate::stats::{
    SetBonusSig, Stats, combine_dual_wield_hand, combine_dual_wield_raw,
    compute_effective_gear_stats_and_reqs, eff_req, equipped_hand_weapon,
};
use crate::types::{
    BuildConstraints, BuildResult, CharClass, CharmSpec, EngineError, HARD_MAX_FIRE_ABS_PCT,
    HARD_MAX_PDR_PCT, ItemSpec, SearchMode, SetId, Slot,
};

const SINGLE_SLOTS: [Slot; 6] = [
    Slot::Helm,
    Slot::Armor,
    Slot::Amulet,
    Slot::Belt,
    Slot::Gloves,
    Slot::Boots,
];
const LEAF_ITEM_COUNT: usize = 2 + SINGLE_SLOTS.len() + 2;

type ItemSetSig = Option<Vec<(SetId, i32, SetBonusSig)>>;

fn single_set_sig(it: &ItemSpec) -> ItemSetSig {
    it.set_group
        .map(|g| vec![(g, it.set_item_id, it.set_bonus_sig())])
}

fn pair_set_sig(a: &ItemSpec, b: &ItemSpec) -> ItemSetSig {
    let mut out = Vec::new();
    if let Some(g) = a.set_group {
        out.push((g, a.set_item_id, a.set_bonus_sig()));
    }
    if let Some(g) = b.set_group {
        out.push((g, b.set_item_id, b.set_bonus_sig()));
    }
    if out.is_empty() {
        None
    } else {
        out.sort_by_key(|(g, id, _)| (*g, *id));
        Some(out)
    }
}

fn item_eff_reqs(item: &ItemSpec) -> (i32, i32) {
    (
        eff_req(item.req_str, item.stats.str_bonus),
        eff_req(item.req_dex, item.stats.dex_bonus),
    )
}

fn item_max_eff_reqs(item: &ItemSpec) -> (i32, i32) {
    let max_s = item.max_total_stats();
    (
        eff_req(item.req_str, max_s.str_bonus),
        eff_req(item.req_dex, max_s.dex_bonus),
    )
}

fn normalize_reqs(reqs: (i32, i32), base_str: i32, base_dex: i32) -> (i32, i32) {
    (
        if reqs.0 <= base_str { 0 } else { reqs.0 },
        if reqs.1 <= base_dex { 0 } else { reqs.1 },
    )
}

fn item_prune_reqs(item: &ItemSpec, base_str: i32, base_dex: i32) -> (i32, i32) {
    normalize_reqs(item_eff_reqs(item), base_str, base_dex)
}

fn merge_reqs(cur: (i32, i32), next: (i32, i32)) -> (i32, i32) {
    (cur.0.max(next.0), cur.1.max(next.1))
}

fn item_locality_score(loc: &str) -> i32 {
    if loc.is_empty() {
        0
    } else if loc.starts_with("Stash Tab ") || loc.eq_ignore_ascii_case("Shared Stash") {
        2
    } else if (loc.len() >= 4 && loc[..4].eq_ignore_ascii_case("mule"))
        || loc.ends_with(" Merc Equipped")
    {
        1
    } else if loc.ends_with(" Equipped") || loc.eq_ignore_ascii_case("Equipped") {
        6
    } else if loc.ends_with(" Swap") || loc.eq_ignore_ascii_case("Swap") {
        5
    } else if loc.ends_with(" Inv") || loc.eq_ignore_ascii_case("Inv") {
        4
    } else if loc.ends_with(" Stash") || loc.eq_ignore_ascii_case("Stash") {
        3
    } else {
        1
    }
}

type BuildSig = (i32, i32, i32, i32, Vec<String>);

fn build_sig(res: &BuildResult, offense: OffenseProfile) -> BuildSig {
    (
        res.skills,
        if offense.uses_fcr() { res.fcr_bp } else { 0 },
        res.fhr_bp,
        res.mf,
        res.items
            .iter()
            .map(|i| i.canonical_key().to_string())
            .collect(),
    )
}

type LeafOrder = [usize; 2 + SINGLE_SLOTS.len()];

/// Deduplicating result collector bounded to `limit` distinct signatures when `limit > 0`.
struct TopResults {
    limit: usize,
    score_floor: Option<BuildScore>,
    entries: Vec<(BuildScore, LeafOrder, BuildSig, BuildResult)>,
}

impl TopResults {
    fn with_floor(limit: usize, score_floor: Option<BuildScore>) -> Self {
        Self {
            limit,
            score_floor,
            entries: Vec::new(),
        }
    }

    fn would_accept(&self, score: BuildScore, order: LeafOrder) -> bool {
        if self.score_floor.is_some_and(|floor| score < floor) {
            return false;
        }
        self.limit == 0
            || self.entries.len() < self.limit
            || self
                .entries
                .last()
                .is_some_and(|worst| (Reverse(score), order) < (Reverse(worst.0), worst.1))
    }

    fn kth_cutoff(&self) -> Option<BuildScore> {
        let entry_cut = if self.limit > 0 && self.entries.len() >= self.limit {
            self.entries.last().map(|e| e.0)
        } else {
            None
        };
        entry_cut.max(self.score_floor)
    }

    fn push(
        &mut self,
        score: BuildScore,
        order: LeafOrder,
        res: BuildResult,
        offense: OffenseProfile,
    ) {
        if !self.would_accept(score, order) {
            return;
        }
        let sig = build_sig(&res, offense);
        self.push_with_sig(score, order, sig, res);
    }

    fn push_with_sig(
        &mut self,
        score: BuildScore,
        order: LeafOrder,
        sig: BuildSig,
        res: BuildResult,
    ) {
        if !self.would_accept(score, order) {
            return;
        }

        if let Some(pos) = self.entries.iter().position(|e| e.2 == sig) {
            if (Reverse(score), order) < (Reverse(self.entries[pos].0), self.entries[pos].1) {
                self.entries[pos] = (score, order, sig, res);
                self.entries.sort_by_key(|e| (Reverse(e.0), e.1));
            }
            return;
        }

        self.entries.push((score, order, sig, res));
        self.entries.sort_by_key(|e| (Reverse(e.0), e.1));
        if self.limit > 0 {
            self.entries.truncate(self.limit);
        }
    }

    fn finish(self, total_evals: usize) -> Vec<BuildResult> {
        self.entries
            .into_iter()
            .map(|(_, _, _, mut res)| {
                res.evaluated_candidates = total_evals;
                res
            })
            .collect()
    }
}

/// Lightweight shared top-K cutoff tracker storing only `(score, sig)` (no `BuildResult` clones).
struct SharedCutoff {
    limit: usize,
    score_floor: Option<BuildScore>,
    entries: Vec<(BuildScore, BuildSig)>,
}

impl SharedCutoff {
    fn new(limit: usize, score_floor: Option<BuildScore>) -> Self {
        Self {
            limit,
            score_floor,
            entries: Vec::with_capacity(limit.saturating_add(1)),
        }
    }

    fn kth_cutoff(&self) -> Option<BuildScore> {
        let entry_cut = if self.limit > 0 && self.entries.len() >= self.limit {
            self.entries.last().map(|e| e.0)
        } else {
            None
        };
        entry_cut.max(self.score_floor)
    }

    /// Record `(score, sig)` and return `true` if `kth_cutoff()` changed.
    fn push(&mut self, score: BuildScore, sig: BuildSig) -> bool {
        if self.score_floor.is_some_and(|floor| score < floor) {
            return false;
        }
        if self.limit > 0
            && self.entries.len() >= self.limit
            && self.entries.last().is_some_and(|worst| score <= worst.0)
        {
            return false;
        }
        let before = self.kth_cutoff();
        if let Some(pos) = self.entries.iter().position(|e| e.1 == sig) {
            if score > self.entries[pos].0 {
                self.entries[pos].0 = score;
                self.entries.sort_by_key(|e| Reverse(e.0));
            }
        } else {
            self.entries.push((score, sig));
            self.entries.sort_by_key(|e| Reverse(e.0));
            if self.limit > 0 {
                self.entries.truncate(self.limit);
            }
        }
        self.kth_cutoff() != before
    }
}

#[derive(Clone)]
struct ItemPair {
    combined: ItemSpec,
    first: ItemSpec,
    second: ItemSpec,
    reqs: (i32, i32),
    max_reqs: (i32, i32),
    max_stats: Stats,
    set_sig: ItemSetSig,
    locality: i32,
}

impl ItemPair {
    fn from_pair(first: &ItemSpec, second: &ItemSpec) -> Self {
        let reqs = merge_reqs(item_eff_reqs(first), item_eff_reqs(second));
        let max_reqs = merge_reqs(item_max_eff_reqs(first), item_max_eff_reqs(second));
        let comb_stats = first.stats().add(second.stats());
        let locality = item_locality_score(&first.loc) + item_locality_score(&second.loc);
        let loc = match (first.loc.is_empty(), second.loc.is_empty()) {
            (true, true) => String::new(),
            (false, true) => first.loc.clone(),
            (true, false) => second.loc.clone(),
            (false, false) => format!("{} / {}", first.loc, second.loc),
        };
        let mut combined = ItemSpec::from_stats(
            format!("{} + {}", first.name, second.name),
            first.slot,
            loc,
            comb_stats,
            reqs.0,
            reqs.1,
        );
        combined.canonical_name = format!("{} + {}", first.canonical_key(), second.canonical_key());
        combined.wsm = first.wsm;
        combined.wclass = first.wclass;
        combined.wep_phys_2x = first.wep_phys_2x;
        combined.wep_str_pct = first.wep_str_pct;
        combined.wep_dex_pct = first.wep_dex_pct;
        combined.can_zeal = first.can_zeal;
        combined.splash_fire = first.splash_fire;
        combined.splash_fire_2x = first.splash_fire_2x;
        Self {
            combined,
            first: first.clone(),
            second: second.clone(),
            reqs,
            max_reqs,
            max_stats: first.max_total_stats().add(second.max_total_stats()),
            set_sig: pair_set_sig(first, second),
            locality,
        }
    }

    fn from_dual_wield(first: &ItemSpec, second: &ItemSpec) -> Self {
        if second.is_empty() {
            return Self::from_pair(first, second);
        }
        let reqs = merge_reqs(item_eff_reqs(first), item_eff_reqs(second));
        let max_reqs = merge_reqs(item_max_eff_reqs(first), item_max_eff_reqs(second));
        let comb_stats = combine_dual_wield_raw(
            first.stats(),
            second.stats(),
            first.wep_phys_2x,
            second.wep_phys_2x,
        );
        let max_stats = combine_dual_wield_raw(
            first.max_total_stats(),
            second.max_total_stats(),
            first.wep_phys_2x,
            second.wep_phys_2x,
        );
        let hw = combine_dual_wield_hand(first, second);
        let locality = item_locality_score(&first.loc) + item_locality_score(&second.loc);
        let loc = match (first.loc.is_empty(), second.loc.is_empty()) {
            (true, true) => String::new(),
            (false, true) => first.loc.clone(),
            (true, false) => second.loc.clone(),
            (false, false) => format!("{} / {}", first.loc, second.loc),
        };
        let mut combined = ItemSpec::from_stats(
            format!("{} + {}", first.name, second.name),
            first.slot,
            loc,
            comb_stats,
            reqs.0,
            reqs.1,
        );
        combined.canonical_name = format!("{} + {}", first.canonical_key(), second.canonical_key());
        combined.wsm = hw.wsm;
        combined.wclass = Some(hw.wclass);
        combined.wep_phys_2x = hw.phys_2x;
        combined.wep_str_pct = hw.str_pct;
        combined.wep_dex_pct = hw.dex_pct;
        combined.can_zeal = hw.can_zeal;
        combined.splash_fire = hw.splash_fire;
        combined.splash_fire_2x = hw.splash_fire_2x;
        Self {
            combined,
            first: first.clone(),
            second: second.clone(),
            reqs,
            max_reqs,
            max_stats,
            set_sig: pair_set_sig(first, second),
            locality,
        }
    }

    fn single_2h(w2h: ItemSpec) -> Self {
        let reqs = item_eff_reqs(&w2h);
        let max_reqs = item_max_eff_reqs(&w2h);
        let max_stats = w2h.max_total_stats();
        let set_sig = single_set_sig(&w2h);
        let locality = item_locality_score(&w2h.loc);
        let combined = w2h.clone();
        Self {
            combined,
            first: w2h,
            second: ItemSpec::empty(Slot::Shield),
            reqs,
            max_reqs,
            max_stats,
            set_sig,
            locality,
        }
    }
}

fn dominates_empty(stats: Stats, norm_reqs: (i32, i32)) -> bool {
    stats.dominates(Stats::default()) && norm_reqs == (0, 0) && stats != Stats::default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct ItemSortKey {
    k0: i32,
    k1: i32,
    k2: i32,
    k3: i32,
    k4: i32,
    raw_def: i32,
    locality: i32,
}

fn item_sort_key(
    mode: SearchMode,
    offense: OffenseProfile,
    s: &Stats,
    locality: i32,
    raw_def: i32,
) -> ItemSortKey {
    let eff_fcr = if offense.uses_fcr() { s.fcr } else { 0 };
    let (k0, k1, k2, k3, k4) = match mode {
        SearchMode::Mf => (
            s.mf,
            s.primary_power_skills(),
            eff_fcr,
            s.fr + s.lr,
            s.belt_slots,
        ),
        SearchMode::MfSpeed => {
            let tele_bonus = if (s.gear_flags & crate::types::gear_flag::TELEPORT) != 0 {
                20
            } else {
                0
            };
            (
                s.primary_power_skills() * 6
                    + (s.cold_dmg_pct + s.cold_pierce) / 3
                    + s.mf / 10
                    + s.frw / 10
                    + tele_bonus,
                s.mf,
                eff_fcr,
                s.fr + s.lr,
                s.belt_slots,
            )
        }
        SearchMode::Power => (
            s.primary_power_skills() * 10 + (s.cold_dmg_pct + s.cold_pierce) / 5,
            s.total_skills(),
            eff_fcr,
            s.fhr,
            s.belt_slots,
        ),
        SearchMode::MaxLife => (
            s.life + s.life_per_lvl + s.vit * 2 + s.pct_life * 10 + s.all_skills * 15,
            s.primary_power_skills(),
            eff_fcr,
            s.fhr,
            s.res_sum(),
        ),
        SearchMode::MaxRes => (
            s.max_res_sum(),
            s.res_sum(),
            s.primary_power_skills(),
            eff_fcr,
            s.belt_slots,
        ),
        SearchMode::Speed => (eff_fcr, s.frw, s.fhr, s.pdr_pct, s.res_sum()),
        SearchMode::Lk => (
            eff_fcr.min(35) / 10,
            s.pdr_pct * 4 + s.dr_flat + s.life / 10 + s.all_skills * 15,
            s.defense / 10,
            s.fhr,
            s.res_sum(),
        ),
        SearchMode::Leveling => (
            offense.score_stats(*s)
                + if offense == OffenseProfile::Smite {
                    s.ctc_lifetap_pct * 25 + (s.max_fr + s.max_lr + s.max_cr) * 4
                } else {
                    0
                },
            s.res_sum(),
            s.cbf,
            if offense == OffenseProfile::Smite {
                s.pdr_pct
            } else {
                s.frw
            },
            s.belt_slots,
        ),
        SearchMode::LevelingRes => (
            s.res_sum(),
            offense.score_stats(*s),
            s.cbf,
            s.fhr,
            s.belt_slots,
        ),
        SearchMode::Survival => (
            s.pdr_pct * 3 + s.clr_pct / 2 + s.life_leech.clamp(0, 15) * 2 + s.slow_target_pct / 5,
            s.res_sum(),
            s.defense / 10,
            s.life,
            s.fhr,
        ),
    };
    ItemSortKey {
        k0,
        k1,
        k2,
        k3,
        k4,
        raw_def,
        locality,
    }
}

fn respec_req_eq_flags(c: &BuildConstraints) -> (bool, bool) {
    if c.character.is_respec() && c.mode == SearchMode::Lk {
        (false, true)
    } else if c.character.is_respec()
        && (matches!(
            c.mode,
            SearchMode::Leveling
                | SearchMode::LevelingRes
                | SearchMode::Survival
                | SearchMode::MfSpeed
        ) || c.min_dps > 0)
        && c.offense.uses_dps_tables(c)
    {
        // Higher req_str can force higher Str (and thus off-weapon ED) in respec mode;
        // Smite never uses Dex for damage or AR, so req_dex dominance stays valid for Smite.
        (true, c.offense != OffenseProfile::Smite)
    } else {
        (false, false)
    }
}

fn prune_candidates<T, S: Eq + std::hash::Hash + Clone>(
    items: Vec<T>,
    limit: usize,
    is_ring: bool,
    base_str: i32,
    base_dex: i32,
    req_eq_only: (bool, bool),
    meta: impl Fn(&T) -> (&str, Stats, (i32, i32), S),
) -> Vec<T> {
    if limit == 0 {
        return items;
    }
    let dom_threshold = if is_ring { limit + 1 } else { limit };
    let same_name_cap = if is_ring { 2 } else { 1 };

    let mut stat_counts: HashMap<(Stats, i32, i32, S), HashSet<String>> = HashMap::new();
    let mut name_stat_counts: HashMap<(String, Stats, i32, i32, S), usize> = HashMap::new();
    let mut deduped = Vec::with_capacity(items.len());
    for it in items {
        let (name, s, eff_reqs, set_sig) = meta(&it);
        let (rs, rd) = normalize_reqs(eff_reqs, base_str, base_dex);
        let name_str = name.to_string();
        let ns_entry = name_stat_counts
            .entry((name_str.clone(), s, rs, rd, set_sig.clone()))
            .or_insert(0);
        if *ns_entry >= same_name_cap {
            continue;
        }
        let s_names = stat_counts.entry((s, rs, rd, set_sig)).or_default();
        if !s_names.contains(&name_str) && s_names.len() >= dom_threshold {
            continue;
        }
        *ns_entry += 1;
        s_names.insert(name_str);
        deduped.push(it);
    }

    // Keep every candidate strictly dominated by fewer than `same_name_cap` same-named
    // items AND fewer than `dom_threshold` distinct dominator names (`limit` for single
    // slots, `limit + 1` for rings because one dominator may be the candidate's partner).
    // Counting distinct dominator names prevents multiple rolls of the same item name
    // (which collapse to one `BuildSig` in `TopResults`) from crowding out distinct items.
    // Only compare within equal `set_sig` so items participating in set bonuses are preserved.
    let metas: Vec<(String, Stats, (i32, i32), S)> = deduped
        .iter()
        .map(|it| {
            let (name, s, eff_reqs, set_sig) = meta(it);
            (
                name.to_string(),
                s,
                normalize_reqs(eff_reqs, base_str, base_dex),
                set_sig,
            )
        })
        .collect();
    let dominates = |a: usize, b: usize| {
        let (_, sa, ra, ref sig_a) = metas[a];
        let (_, sb, rb, ref sig_b) = metas[b];
        let str_ok = if req_eq_only.0 {
            ra.0 == rb.0
        } else {
            ra.0 <= rb.0
        };
        let dex_ok = if req_eq_only.1 {
            ra.1 == rb.1
        } else {
            ra.1 <= rb.1
        };
        let reqs_ok = str_ok && dex_ok;
        sig_a == sig_b && sa.dominates(sb) && reqs_ok && (sa != sb || ra != rb)
    };

    deduped
        .into_iter()
        .enumerate()
        .filter(|&(i, _)| {
            let mut same_name_doms = 0usize;
            let mut dom_names: HashSet<&str> = HashSet::new();
            for j in 0..metas.len() {
                if j != i && dominates(j, i) {
                    if metas[j].0 == metas[i].0 {
                        same_name_doms += 1;
                        if same_name_doms >= same_name_cap {
                            return false;
                        }
                    }
                    dom_names.insert(metas[j].0.as_str());
                    if dom_names.len() >= dom_threshold {
                        return false;
                    }
                }
            }
            true
        })
        .map(|(_, it)| it)
        .collect()
}

fn prune_slot_items(items: Vec<ItemSpec>, is_ring: bool, c: &BuildConstraints) -> Vec<ItemSpec> {
    prune_candidates(
        items,
        c.limit,
        is_ring,
        c.character.eff_init_str(),
        c.character.eff_init_dex(),
        respec_req_eq_flags(c),
        |it| {
            (
                it.canonical_key(),
                it.stats().for_mode(c),
                item_eff_reqs(it),
                single_set_sig(it),
            )
        },
    )
}

fn empty_dominators(items: &[ItemSpec], c: &BuildConstraints) -> usize {
    items
        .iter()
        .filter(|it| {
            it.set_group.is_none()
                && it.weapon_class() == WeaponClass::OneHandSwing
                && it.wsm == 0
                && dominates_empty(
                    it.stats().for_mode(c),
                    item_prune_reqs(it, c.character.eff_init_str(), c.character.eff_init_dex()),
                )
        })
        .count()
}

fn build_hands(
    items: &[ItemSpec],
    valid_item: &impl Fn(&ItemSpec) -> bool,
    c: &BuildConstraints,
) -> Vec<ItemPair> {
    let mode = c.mode;
    let offense = c.offense;
    let require_shield = offense.requires_shield() || c.min_block > 0;
    let weapon_fixed = c.is_weapon_fixed();
    let shield_fixed = c.is_shield_fixed();
    let require_melee = offense.requires_melee() && !weapon_fixed;
    let mut weapons_1h: Vec<ItemSpec> = items
        .iter()
        .filter(|i| {
            i.slot == Slot::Weapon && valid_item(i) && (!require_melee || i.hand_weapon().can_zeal)
        })
        .cloned()
        .collect();
    let mut shields: Vec<ItemSpec> = items
        .iter()
        .filter(|i| i.slot == Slot::Shield && valid_item(i))
        .cloned()
        .collect();
    let must_keep_shield = shield_fixed && !shields.is_empty();
    let mut weapons_2h: Vec<ItemSpec> = if require_shield || must_keep_shield {
        Vec::new()
    } else {
        items
            .iter()
            .filter(|i| {
                i.slot == Slot::Weapon2h
                    && valid_item(i)
                    && (!require_melee || i.hand_weapon().can_zeal)
            })
            .cloned()
            .collect()
    };
    let must_keep_2h = weapon_fixed && !weapons_2h.is_empty();

    if weapon_fixed {
        if !must_keep_2h && weapons_1h.is_empty() && !shields.is_empty() {
            weapons_1h.push(ItemSpec::empty(Slot::Weapon));
        }
    } else if !shields.is_empty() && empty_dominators(&weapons_1h, c) == 0 {
        weapons_1h.push(ItemSpec::empty(Slot::Weapon));
    }

    if shield_fixed {
        if !require_shield && shields.is_empty() && !weapons_1h.is_empty() {
            shields.push(ItemSpec::empty(Slot::Shield));
        }
    } else if !require_shield && !weapons_1h.is_empty() && empty_dominators(&shields, c) == 0 {
        shields.push(ItemSpec::empty(Slot::Shield));
    }

    weapons_1h.sort_by_key(|it| {
        let max_s = it.max_total_stats();
        Reverse(item_sort_key(
            mode,
            offense,
            &max_s.for_mode(c),
            item_locality_score(&it.loc),
            max_s.defense,
        ))
    });
    shields.sort_by_key(|it| {
        let max_s = it.max_total_stats();
        Reverse(item_sort_key(
            mode,
            offense,
            &max_s.for_mode(c),
            item_locality_score(&it.loc),
            max_s.defense,
        ))
    });
    weapons_2h.sort_by_key(|it| {
        let max_s = it.max_total_stats();
        Reverse(item_sort_key(
            mode,
            offense,
            &max_s.for_mode(c),
            item_locality_score(&it.loc),
            max_s.defense,
        ))
    });

    let empty_hand = ItemSpec::empty(Slot::Weapon).hand_weapon();
    let empty_anim = offense.weapon_anim_key(mode, c.min_dps, empty_hand);
    let fold_wep_phys = matches!(
        offense,
        OffenseProfile::Melee
            | OffenseProfile::Zeal
            | OffenseProfile::Jab
            | OffenseProfile::Frenzy
            | OffenseProfile::Bash
    ) && (matches!(
        mode,
        SearchMode::Leveling | SearchMode::LevelingRes | SearchMode::Survival | SearchMode::MfSpeed
    ) || c.min_dps > 0);
    let wep_prune_stats = |it: &ItemSpec| {
        let mut s = it.stats().for_mode(c);
        if fold_wep_phys {
            s.flat_phys_2x += it.wep_phys_2x;
        }
        s
    };
    let req_eq_only = respec_req_eq_flags(c);
    let is_dual_wield = c.character.char_class.is_dual_wield();
    let weapons_1h = prune_candidates(
        weapons_1h,
        c.limit,
        is_dual_wield,
        c.character.eff_init_str(),
        c.character.eff_init_dex(),
        req_eq_only,
        |it| {
            (
                it.canonical_key(),
                wep_prune_stats(it),
                item_eff_reqs(it),
                (
                    offense.weapon_anim_key(mode, c.min_dps, it.hand_weapon()),
                    single_set_sig(it),
                ),
            )
        },
    );
    let shields = prune_slot_items(shields, false, c);
    let weapons_2h = prune_candidates(
        weapons_2h,
        c.limit,
        false,
        c.character.eff_init_str(),
        c.character.eff_init_dex(),
        req_eq_only,
        |it| {
            (
                it.canonical_key(),
                wep_prune_stats(it),
                item_eff_reqs(it),
                (
                    offense.weapon_anim_key(mode, c.min_dps, it.hand_weapon()),
                    single_set_sig(it),
                ),
            )
        },
    );

    let mut hands = if c.character.char_class.is_dual_wield() {
        let mut dw_hands = Vec::with_capacity((weapons_1h.len() * (weapons_1h.len() + 1)) / 2 + 1);
        for i in 0..weapons_1h.len() {
            if weapons_1h[i].is_empty() {
                continue;
            }
            // Allow equipping two copies of the same synthetic/theoretical weapon (guid == 0),
            // while preventing duplicating a single owned saved item (guid != 0).
            let start_j = if weapons_1h[i].guid == 0 { i } else { i + 1 };
            for j in start_j..weapons_1h.len() {
                if weapons_1h[j].is_empty() {
                    continue;
                }
                dw_hands.push(ItemPair::from_dual_wield(&weapons_1h[i], &weapons_1h[j]));
            }
        }
        let init_str = c.character.eff_init_str();
        let init_dex = c.character.eff_init_dex();
        let has_feasible_pair = dw_hands
            .iter()
            .any(|h| h.reqs.0 <= init_str && h.reqs.1 <= init_dex);
        if dw_hands.is_empty() || !has_feasible_pair {
            for w in &weapons_1h {
                if !w.is_empty() {
                    dw_hands.push(ItemPair::from_dual_wield(w, &ItemSpec::empty(Slot::Weapon)));
                }
            }
        }
        dw_hands
    } else {
        let mut single_hands =
            Vec::with_capacity(weapons_1h.len() * shields.len() + weapons_2h.len() + 1);
        for w in &weapons_1h {
            for s in &shields {
                single_hands.push(ItemPair::from_pair(w, s));
            }
        }
        for w2h in weapons_2h {
            single_hands.push(ItemPair::single_2h(w2h));
        }
        single_hands
    };

    let has_kept_hand_item =
        must_keep_shield || must_keep_2h || (weapon_fixed && !weapons_1h.is_empty());
    if !require_shield && !has_kept_hand_item {
        if weapon_fixed && shield_fixed {
            if hands.is_empty() {
                hands.push(ItemPair::from_pair(
                    &ItemSpec::empty(Slot::Weapon),
                    &ItemSpec::empty(Slot::Shield),
                ));
            }
        } else {
            let has_empty_dom = hands.iter().any(|h| {
                h.set_sig.is_none()
                    && offense.weapon_anim_key(mode, c.min_dps, h.combined.hand_weapon())
                        == empty_anim
                    && dominates_empty(
                        wep_prune_stats(&h.combined),
                        normalize_reqs(
                            h.reqs,
                            c.character.eff_init_str(),
                            c.character.eff_init_dex(),
                        ),
                    )
            });
            if !has_empty_dom {
                hands.push(ItemPair::from_pair(
                    &ItemSpec::empty(Slot::Weapon),
                    &ItemSpec::empty(Slot::Shield),
                ));
            }
        }
    }

    hands.sort_by_key(|h| {
        Reverse(item_sort_key(
            mode,
            offense,
            &h.max_stats.for_mode(c),
            h.locality,
            h.max_stats.defense,
        ))
    });
    prune_candidates(
        hands,
        c.limit,
        false,
        c.character.eff_init_str(),
        c.character.eff_init_dex(),
        req_eq_only,
        |h| {
            (
                h.combined.canonical_key(),
                wep_prune_stats(&h.combined),
                h.reqs,
                (
                    offense.weapon_anim_key(mode, c.min_dps, h.combined.hand_weapon()),
                    h.set_sig.clone(),
                ),
            )
        },
    )
}

pub(crate) fn normalize_set_items(
    items: &[ItemSpec],
    c: &BuildConstraints,
    require_shield: bool,
    require_melee: bool,
) -> Vec<ItemSpec> {
    let excluded = |it: &ItemSpec| {
        !c.allows_item(it)
            || (require_shield && it.slot == Slot::Weapon2h)
            || (require_melee && it.slot.is_weapon() && !it.hand_weapon().can_zeal)
    };
    let mut group_seen: HashMap<SetId, HashSet<i32>> = HashMap::new();
    for (idx, it) in items.iter().enumerate() {
        if excluded(it) {
            continue;
        }
        let Some(group) = it.set_group else {
            continue;
        };
        let eid = if it.set_item_id != 0 {
            it.set_item_id
        } else {
            -(idx as i32 + 1)
        };
        group_seen.entry(group).or_default().insert(eid);
    }

    let mut active_groups: HashSet<SetId> = HashSet::new();
    for it in items {
        if excluded(it) {
            continue;
        }
        let Some(group) = it.set_group else {
            continue;
        };
        let max_pcs = group_seen.get(&group).map_or(0, |s| s.len() as i32);
        if max_pcs >= 2
            && it
                .set_bonuses
                .iter()
                .chain(it.global_set_bonuses.iter())
                .any(|(req, b)| *req >= 2 && *req <= max_pcs && *b != Stats::default())
        {
            active_groups.insert(group);
        }
    }

    let mut out = Vec::with_capacity(items.len());
    for (idx, it) in items.iter().enumerate() {
        let mut cloned = it.clone();
        let was_set = cloned.set_group.is_some();
        if let Some(group) = cloned.set_group {
            if !active_groups.contains(&group) {
                cloned.set_group = None;
                cloned.set_item_id = 0;
                cloned.set_bonuses.clear();
                cloned.global_set_bonuses.clear();
            } else {
                if cloned.set_item_id == 0 {
                    cloned.set_item_id = -(idx as i32 + 1);
                }
                let max_pcs = group_seen.get(&group).map_or(0, |s| s.len() as i32);
                cloned
                    .set_bonuses
                    .retain(|(req, b)| *req >= 2 && *req <= max_pcs && *b != Stats::default());
                cloned
                    .global_set_bonuses
                    .retain(|(req, b)| *req >= 2 && *req <= max_pcs && *b != Stats::default());
            }
        }
        if !c.is_slot_fixed(cloned.slot)
            && was_set
            && cloned.set_group.is_none()
            && cloned.stats() == Stats::default()
        {
            continue;
        }
        out.push(cloned);
    }
    out
}

const RELAXED_MIN_CR: i32 = -1_000_000;
type RingPairDedupKey = (Stats, i32, i32, ItemSetSig);
type RingPairNames = HashSet<(String, String)>;

struct GlobalSetBounds {
    bonuses: Vec<Stats>,
    overflow_ub: Stats,
    hand_masks: Vec<(u64, u64)>,
    group_masks: Vec<Vec<u64>>,
    ring_pair_masks: Vec<(u64, u64)>,
    suf_one: Vec<u64>,
    suf_two: Vec<u64>,
}

impl GlobalSetBounds {
    fn build(hands: &[ItemPair], groups: &[Vec<ItemSpec>], ring_pairs: &[ItemPair]) -> Self {
        let mut group_to_idx: HashMap<SetId, usize> = HashMap::new();
        let mut bonuses: Vec<Stats> = Vec::new();
        let mut overflow_groups: HashMap<SetId, Stats> = HashMap::new();

        let mut register = |it: &ItemSpec| {
            let Some(group) = it.set_group else {
                return;
            };
            if it.global_set_bonuses.is_empty() {
                return;
            }
            let max_b = it.max_possible_global_set_bonus_stats();
            if max_b == Stats::default() {
                return;
            }
            if let Some(&idx) = group_to_idx.get(&group) {
                bonuses[idx] = bonuses[idx].max_each(max_b);
            } else if let Some(prev) = overflow_groups.get_mut(&group) {
                *prev = prev.max_each(max_b);
            } else if bonuses.len() < 64 {
                let idx = bonuses.len();
                group_to_idx.insert(group, idx);
                bonuses.push(max_b);
            } else {
                overflow_groups.insert(group, max_b);
            }
        };

        for h in hands {
            register(&h.first);
            register(&h.second);
        }
        for grp in groups {
            for it in grp {
                register(it);
            }
        }
        for rp in ring_pairs {
            register(&rp.first);
            register(&rp.second);
        }

        let overflow_ub = overflow_groups
            .into_values()
            .fold(Stats::default(), |acc, s| acc.add(s));

        let bit_of = |it: &ItemSpec| -> u64 {
            it.set_group
                .and_then(|g| group_to_idx.get(&g))
                .map_or(0, |&idx| 1u64 << idx)
        };
        let pair_mask = |p: &ItemPair| -> (u64, u64) {
            let b1 = bit_of(&p.first);
            let b2 = bit_of(&p.second);
            (b1 | b2, b1 & b2)
        };

        let hand_masks: Vec<(u64, u64)> = hands.iter().map(&pair_mask).collect();
        let group_masks: Vec<Vec<u64>> = groups
            .iter()
            .map(|grp| grp.iter().map(&bit_of).collect())
            .collect();
        let ring_pair_masks: Vec<(u64, u64)> = ring_pairs.iter().map(&pair_mask).collect();

        let n = 1 + groups.len() + 1;
        let mut slot_one = vec![0u64; n];
        let mut slot_two = vec![0u64; n];
        for &(m1, m2) in &hand_masks {
            slot_one[0] |= m1;
            slot_two[0] |= m2;
        }
        for (k, gm) in group_masks.iter().enumerate() {
            for &m in gm {
                slot_one[k + 1] |= m;
            }
        }
        for &(m1, m2) in &ring_pair_masks {
            slot_one[n - 1] |= m1;
            slot_two[n - 1] |= m2;
        }

        let mut suf_one = vec![0u64; n + 1];
        let mut suf_two = vec![0u64; n + 1];
        for i in (0..n).rev() {
            suf_two[i] = suf_two[i + 1] | slot_two[i] | (suf_one[i + 1] & slot_one[i]);
            suf_one[i] = suf_one[i + 1] | slot_one[i];
        }

        Self {
            bonuses,
            overflow_ub,
            hand_masks,
            group_masks,
            ring_pair_masks,
            suf_one,
            suf_two,
        }
    }

    #[inline]
    fn add_ub_for_mask(&self, acc: &mut Stats, mut mask: u64, has_overflow: bool) {
        if has_overflow {
            acc.add_assign(&self.overflow_ub);
        }
        while mask != 0 {
            let b = mask.trailing_zeros() as usize;
            acc.add_assign(&self.bonuses[b]);
            mask &= mask - 1;
        }
    }
}

const INTERRUPT_CHECK_MASK: u64 = 0x7FF;
const LEAF_INTERRUPT_CHECK_MASK: usize = 0x3F;

struct SearchPool<'a> {
    hands: &'a [ItemPair],
    groups: &'a [Vec<ItemSpec>],
    ring_pairs: &'a [ItemPair],
    suf: &'a [Stats],
    suf_life_lagrange: &'a [[i32; 8]],
    min_bo_mult: f64,
    suf_max_reqs: &'a [(i32, i32)],
    min_non_hand_block: i32,
    global_sets: &'a GlobalSetBounds,
    raw_pool: &'a [&'a CharmSpec],
}

#[derive(Clone, Copy)]
struct DfsNode {
    acc: Stats,
    reqs: (i32, i32),
    max_reqs: (i32, i32),
    g_one: u64,
    g_two: u64,
    non_wep_all_sk: i32,
    has_set: bool,
}

#[derive(Default)]
struct LifeRefineScratch {
    chosen_pool_idx: Vec<Option<usize>>,
    in_chosen: Vec<bool>,
}

#[allow(clippy::too_many_arguments)]
fn refine_charms_for_life<'a>(
    pool: &[&'a CharmSpec],
    life_idx: &LifeRefineIndex,
    gear: Stats,
    all_sk_non_wep: i32,
    hw: HandWeapon,
    has_shield: bool,
    leaf: Stats,
    reqs: (i32, i32),
    c: &BuildConstraints,
    cutoff: Option<BuildScore>,
    scratch: &mut LifeRefineScratch,
    charms_sel: &mut [&'a CharmSpec],
    sum: &mut EvalSummary,
    score: &mut BuildScore,
) {
    if charms_sel.is_empty() || pool.is_empty() || life_idx.candidates.is_empty() {
        return;
    }
    let chosen_pool_idx = &mut scratch.chosen_pool_idx;
    let in_chosen = &mut scratch.in_chosen;
    let mut cur_totals = CharmTotals::from_charms(charms_sel);
    life_idx.map_chosen_into(pool, charms_sel, chosen_pool_idx, in_chosen);

    let is_respec = c.character.is_respec();
    let power_cutoff = if c.mode == SearchMode::Power {
        cutoff.map(|cut| (cut.primary, cut.secondary))
    } else {
        None
    };
    let mut min_life = i32::MAX;
    let mut min_vit = i32::MAX;
    let mut min_all_sk = i32::MAX;
    let mut min_str = i32::MAX;
    let mut min_dex = i32::MAX;
    let mut has_unused_power_life_charm = if power_cutoff.is_some() && sum.life_bo < c.min_life {
        for (pos, &ch) in charms_sel.iter().enumerate() {
            if chosen_pool_idx[pos].is_some() {
                min_life = min_life.min(ch.life);
                min_vit = min_vit.min(ch.vit);
                min_all_sk = min_all_sk.min(ch.all_skills);
                min_str = min_str.min(ch.str_bonus);
                min_dex = min_dex.min(ch.dex_bonus);
            }
        }
        life_idx.candidates.iter().any(|&i| {
            let ch = pool[i];
            if in_chosen[i] || (ch.skills_total() <= 0 && !ch.cold_sunder) {
                return false;
            }
            if let Some(uid) = ch.unique_id
                && let Some(&eq) = charms_sel.iter().find(|c| c.unique_id == Some(uid))
                && ch.all_skills <= eq.all_skills
                && ch.skills <= eq.skills
                && ch.action_skills <= eq.action_skills
                && ch.aura_skills <= eq.aura_skills
                && (!ch.cold_sunder || eq.cold_sunder)
            {
                return false;
            }
            ch.life > min_life
                || ch.vit > min_vit
                || ch.all_skills > min_all_sk
                || (is_respec && (ch.str_bonus > min_str || ch.dex_bonus > min_dex))
        })
    } else {
        true
    };
    if let Some((cut_p, cut_s)) = power_cutoff
        && sum.life_bo < c.min_life
        && !has_unused_power_life_charm
    {
        let raw_score = score_eval_summary(sum, c);
        if (raw_score.primary, raw_score.secondary) < (cut_p, cut_s) {
            return;
        }
    }

    let min_pr = c.effective_min_pr();
    let has_aura_ele_res = c.skills.has_aura_ele_res();
    let min_dps_f = f64::from(c.min_dps);
    let uses_caster_dps = c.offense.uses_caster_dps(c);
    let max_passes = charms_sel.len().max(1);

    for _ in 0..max_passes {
        let mut best_swap: Option<(usize, usize, EvalSummary, BuildScore)> = None;
        let life_ok = sum.life_bo >= c.min_life;
        let caster_dps_pre = if power_cutoff.is_some()
            && !life_ok
            && !has_unused_power_life_charm
            && uses_caster_dps
        {
            let cur_stats = Stats {
                all_skills: gear.all_skills + cur_totals.all_skills,
                class_skills: gear.class_skills + (cur_totals.skills - cur_totals.all_skills),
                action_skill_bonus: gear.action_skill_bonus + cur_totals.action_skills,
                aura_skill_bonus: gear.aura_skill_bonus + cur_totals.aura_skills,
                cold_sunder: gear
                    .cold_sunder
                    .max(i32::from(cur_totals.cold_sunder_count > 0)),
                ..gear
            };
            Some(
                c.offense
                    .prepare_caster_dps(&cur_stats, cur_stats.cold_sunder, c),
            )
        } else {
            None
        };
        let cur_non_caster_primary = if power_cutoff.is_some()
            && !life_ok
            && !has_unused_power_life_charm
            && !uses_caster_dps
        {
            Some(score_eval_summary(sum, c).primary)
        } else {
            None
        };

        for pos in 0..charms_sel.len() {
            if chosen_pool_idx[pos].is_none() {
                continue;
            }
            let out = charms_sel[pos];
            let base_slots = cur_totals.charm_slots - out.size;
            let base_str = leaf.str_bonus + cur_totals.str_bonus - out.str_bonus;
            let base_dex = leaf.dex_bonus + cur_totals.dex_bonus - out.dex_bonus;
            let base_fhr = leaf.fhr + cur_totals.fhr - out.fhr;
            let base_frw = leaf.frw + cur_totals.frw - out.frw;
            let base_mf = leaf.mf + cur_totals.mf - out.mf;
            let base_fr = leaf.fr + cur_totals.fr - out.fr;
            let base_lr = leaf.lr + cur_totals.lr - out.lr;
            let base_cr = leaf.cr + cur_totals.cr - out.cr;
            let base_pr = leaf.pr + cur_totals.pr - out.pr;

            for &in_idx in &life_idx.candidates {
                let cand = pool[in_idx];
                if in_chosen[in_idx] {
                    continue;
                }
                if base_slots + cand.size > c.max_charm_slots {
                    continue;
                }
                if out.cold_sunder && !cand.cold_sunder {
                    continue;
                }
                if !c.allow_mf && cand.mf > 0 {
                    continue;
                }
                let may_improve_life = cand.life > out.life
                    || cand.vit > out.vit
                    || cand.all_skills > out.all_skills
                    || (is_respec
                        && (cand.str_bonus > out.str_bonus || cand.dex_bonus > out.dex_bonus));
                if !may_improve_life {
                    continue;
                }
                if life_ok {
                    match c.mode {
                        SearchMode::Power
                            if cand.general_skills() < out.general_skills()
                                && cand.action_skills <= out.action_skills
                                && cand.aura_skills <= out.aura_skills
                                && (!cand.cold_sunder || out.cold_sunder) =>
                        {
                            continue;
                        }
                        SearchMode::Mf if cand.mf < out.mf => continue,
                        _ => {}
                    }
                } else if let Some((cut_p, cut_s)) = power_cutoff
                    && !has_unused_power_life_charm
                    && cand.action_skills == out.action_skills
                    && cand.aura_skills == out.aura_skills
                    && cand.cold_sunder == out.cold_sunder
                {
                    let sk_delta = cand.general_skills() - out.general_skills();
                    if sk_delta < 0 {
                        if let Some(pre) = &caster_dps_pre {
                            let cand_p = pre.eval(sk_delta).floor() as i32;
                            if (cand_p, sum.skills + sk_delta) < (cut_p, cut_s) {
                                continue;
                            }
                        } else if let Some(cur_p) = cur_non_caster_primary
                            && (cur_p + sk_delta, sum.skills + sk_delta) < (cut_p, cut_s)
                        {
                            continue;
                        }
                    }
                }
                if (!has_aura_ele_res
                    && (base_fr + cand.fr < c.min_fr
                        || base_lr + cand.lr < c.min_lr
                        || base_cr + cand.cr < c.min_cr))
                    || base_pr + cand.pr < min_pr
                    || base_fhr + cand.fhr < c.min_fhr
                    || base_frw + cand.frw < c.min_frw
                    || base_mf + cand.mf < c.min_mf
                {
                    continue;
                }
                if !is_respec
                    && (base_str + cand.str_bonus < reqs.0 || base_dex + cand.dex_bonus < reqs.1)
                {
                    continue;
                }
                if let Some(uid) = cand.unique_id
                    && out.unique_id != Some(uid)
                    && charms_sel
                        .iter()
                        .enumerate()
                        .any(|(j, ch)| j != pos && ch.unique_id == Some(uid))
                {
                    continue;
                }

                let cand_totals = cur_totals.replaced(out, cand);
                if !life_ok && !is_respec {
                    let class = c.character.char_class;
                    let bo_able_life = c.character.base_life + gear.life + cand_totals.life;
                    let vit_life = class.life_per_vit(gear.vit + cand_totals.vit);
                    let bo_lvl =
                        c.character.bo_base_bonus + all_sk_non_wep + cand_totals.all_skills;
                    let (_, cand_life_bo) = compute_life_no_bo_and_bo(
                        bo_able_life,
                        vit_life,
                        gear,
                        c.character.use_bo,
                        bo_lvl,
                    );
                    if cand_life_bo <= sum.life_bo {
                        continue;
                    }
                    if let Some((_, _, b_sum, _)) = &best_swap {
                        if b_sum.life_bo >= c.min_life {
                            if cand_life_bo < c.min_life {
                                continue;
                            }
                        } else if cand_life_bo < b_sum.life_bo {
                            continue;
                        }
                    }
                }
                let cand_sum = if is_non_dps_charm_swap(out, cand, c) {
                    let fast =
                        eval_summary_non_dps_charm_swap(sum, gear, cand_totals, out, cand, c);
                    #[cfg(test)]
                    {
                        let full = eval_build_summary_with_totals(
                            gear,
                            all_sk_non_wep,
                            hw,
                            has_shield,
                            cand_totals,
                            reqs,
                            c,
                        );
                        debug_assert_eq!(fast.life_bo, full.life_bo);
                        debug_assert_eq!(fast.life_no_bo, full.life_no_bo);
                        debug_assert_eq!(fast.mana_bo, full.mana_bo);
                        debug_assert_eq!(fast.fhr, full.fhr);
                        debug_assert_eq!(fast.fhr_bp, full.fhr_bp);
                        debug_assert_eq!(fast.fr, full.fr);
                        debug_assert_eq!(fast.lr, full.lr);
                        debug_assert_eq!(fast.cr, full.cr);
                        debug_assert_eq!(fast.pr, full.pr);
                        debug_assert_eq!(fast.fr_raw, full.fr_raw);
                        debug_assert_eq!(fast.lr_raw, full.lr_raw);
                        debug_assert_eq!(fast.cr_raw, full.cr_raw);
                        debug_assert_eq!(fast.pr_raw, full.pr_raw);
                        debug_assert_eq!(fast.mf, full.mf);
                        debug_assert_eq!(fast.frw, full.frw);
                        debug_assert_eq!(fast.charm_slots, full.charm_slots);
                        debug_assert_eq!(fast.charm_str, full.charm_str);
                        debug_assert_eq!(fast.dps.to_bits(), full.dps.to_bits());
                        debug_assert_eq!(fast.raw_dps.to_bits(), full.raw_dps.to_bits());
                        debug_assert_eq!(fast.phys_dps.to_bits(), full.phys_dps.to_bits());
                        debug_assert_eq!(fast.leech_hps.to_bits(), full.leech_hps.to_bits());
                    }
                    fast
                } else {
                    eval_build_summary_with_totals(
                        gear,
                        all_sk_non_wep,
                        hw,
                        has_shield,
                        cand_totals,
                        reqs,
                        c,
                    )
                };

                if !cand_sum.respec_feasible
                    || (!c.allow_mf && cand_sum.mf > 0)
                    || cand_sum.fcr < c.min_fcr
                    || cand_sum.fhr < c.min_fhr
                    || (c.require_cbf && !cand_sum.cbf)
                    || cand_sum.ias < c.min_ias
                    || cand_sum.cb < c.min_cb
                    || cand_sum.ow < c.min_ow
                    || (cand_sum.life_leech + cand_sum.ctc_lifetap_pct.clamp(0, 100) / 2) < c.min_ll
                    || cand_sum.ctc_lifetap_pct < c.min_lifetap_ctc
                    || cand_sum.pdr_pct < c.min_pdr
                    || cand_sum.fire_abs_pct < c.min_fire_abs
                    || (cand_sum.aura_mask & c.required_auras) != c.required_auras
                    || (cand_sum.gear_flags & c.required_flags) != c.required_flags
                    || cand_sum.frw < c.min_frw
                    || cand_sum.mf < c.min_mf
                    || cand_sum.fr < c.min_fr
                    || cand_sum.lr < c.min_lr
                    || cand_sum.cr < c.min_cr
                    || cand_sum.pr < min_pr
                    || cand_sum.block_pct < c.min_block
                    || (c.min_dps > 0 && cand_sum.dps < min_dps_f)
                {
                    continue;
                }

                let mut cand_score = score_eval_summary(&cand_sum, c);
                cand_score.locality = score.locality;
                if let Some((cut_p, cut_s)) = power_cutoff
                    && !life_ok
                    && !has_unused_power_life_charm
                    && (cand_score.primary, cand_score.secondary) < (cut_p, cut_s)
                {
                    continue;
                }
                let is_improvement = if !life_ok {
                    if cand_sum.life_bo >= c.min_life {
                        true
                    } else {
                        cand_sum.life_bo > sum.life_bo
                    }
                } else {
                    cand_sum.life_bo >= c.min_life && cand_score > *score
                };
                if !is_improvement {
                    continue;
                }
                let beats_best = match &best_swap {
                    None => true,
                    Some((b_pos, b_in_idx, b_sum, b_score)) => {
                        // Pool is ordered by locality (primary inventory first, then stash/mules):
                        // on equal-score swaps, prefer evicting the lower-locality (higher pool
                        // index) charm and bringing in the higher-locality (lower pool index) one.
                        let locality_tie = (chosen_pool_idx[pos], std::cmp::Reverse(in_idx))
                            .cmp(&(chosen_pool_idx[*b_pos], std::cmp::Reverse(*b_in_idx)));
                        if !life_ok && cand_sum.life_bo < c.min_life && b_sum.life_bo < c.min_life {
                            (cand_sum.life_bo, cand_score)
                                .cmp(&(b_sum.life_bo, *b_score))
                                .then(locality_tie)
                                .is_gt()
                        } else if b_sum.life_bo < c.min_life && cand_sum.life_bo >= c.min_life {
                            true
                        } else if b_sum.life_bo >= c.min_life && cand_sum.life_bo < c.min_life {
                            false
                        } else {
                            cand_score.cmp(b_score).then(locality_tie).is_gt()
                        }
                    }
                };
                if beats_best {
                    best_swap = Some((pos, in_idx, cand_sum, cand_score));
                }
            }
        }

        let Some((pos, in_idx, next_sum, next_score)) = best_swap else {
            break;
        };
        let out = charms_sel[pos];
        let cand = pool[in_idx];
        if let Some(old_idx) = chosen_pool_idx[pos] {
            in_chosen[old_idx] = false;
            if !has_unused_power_life_charm
                && (out.skills_total() > 0
                    || out.cold_sunder
                    || cand.life < min_life
                    || cand.vit < min_vit
                    || cand.all_skills < min_all_sk
                    || (is_respec && (cand.str_bonus < min_str || cand.dex_bonus < min_dex)))
            {
                has_unused_power_life_charm = true;
            }
        }
        min_life = min_life.min(cand.life);
        min_vit = min_vit.min(cand.vit);
        min_all_sk = min_all_sk.min(cand.all_skills);
        min_str = min_str.min(cand.str_bonus);
        min_dex = min_dex.min(cand.dex_bonus);
        in_chosen[in_idx] = true;
        chosen_pool_idx[pos] = Some(in_idx);
        charms_sel[pos] = cand;
        cur_totals = cur_totals.replaced(out, cand);
        *sum = next_sum;
        *score = next_score;
    }
}

fn leaf_items_ref<'a>(
    hand: &'a ItemPair,
    groups: &'a [Vec<ItemSpec>],
    chosen_slots: &[usize],
    rp: &'a ItemPair,
) -> [&'a ItemSpec; LEAF_ITEM_COUNT] {
    std::array::from_fn(|i| match i {
        0 => &hand.first,
        1 => &hand.second,
        k if k < 2 + SINGLE_SLOTS.len() => {
            let slot_idx = k - 2;
            &groups[slot_idx][chosen_slots[slot_idx]]
        }
        k if k == 2 + SINGLE_SLOTS.len() => &rp.first,
        _ => &rp.second,
    })
}

struct SearchState<'a, 'b, 's> {
    hands: &'a [ItemPair],
    hand_order: Vec<usize>,
    max_hand_ub_dps: i32,
    max_hand_ub_phys_dps: f64,
    groups: &'a [Vec<ItemSpec>],
    ring_pairs: &'a [ItemPair],
    suf: &'a [Stats],
    suf_life_lagrange: &'a [[i32; 8]],
    min_bo_mult: f64,
    suf_max_reqs: &'a [(i32, i32)],
    min_non_hand_block: i32,
    global_sets: &'a GlobalSetBounds,
    has_overflow_set_ub: bool,
    ch: Stats,
    ch_ele_res_total: i32,
    ch_all_res_total: i32,
    charm_solver: CharmSolver<'a>,
    c: &'a BuildConstraints,
    chosen_hand: usize,
    chosen_hand_pos: usize,
    chosen_slots: Vec<usize>,
    evals: usize,
    visits: u64,
    interrupted: bool,
    stop_on_first_hit: bool,
    score_floor: Option<BuildScore>,
    found_first: bool,
    should_stop: Option<&'b mut (dyn FnMut() -> bool + 's)>,
    shared_top: Option<&'b Mutex<SharedCutoff>>,
    shared_cut_ver: Option<&'b AtomicU64>,
    local_cut_ver: u64,
    work_queue: Option<&'b WorkQueue>,
    top_results: TopResults,
    life_refine_scratch: LifeRefineScratch,
}

impl<'a, 'b, 's> SearchState<'a, 'b, 's> {
    #[inline]
    fn cur_leaf_order(&self, rp_idx: usize) -> LeafOrder {
        let mut order = [0usize; 2 + SINGLE_SLOTS.len()];
        order[0] = self.chosen_hand_pos;
        let n = self.chosen_slots.len().min(SINGLE_SLOTS.len());
        order[1..1 + n].copy_from_slice(&self.chosen_slots[..n]);
        order[1 + SINGLE_SLOTS.len()] = rp_idx;
        order
    }

    #[inline]
    fn poll_interrupt(&mut self) -> bool {
        if self.interrupted {
            return true;
        }
        if self.should_stop.as_mut().is_some_and(|f| f()) {
            self.interrupted = true;
            return true;
        }
        false
    }

    #[inline]
    fn refresh_shared_cutoff(&mut self) {
        let (Some(ver_atom), Some(shared)) = (self.shared_cut_ver, self.shared_top) else {
            return;
        };
        let cur_ver = ver_atom.load(Ordering::Acquire);
        if cur_ver != self.local_cut_ver {
            if let Ok(g) = shared.lock() {
                let global_cut = g.kth_cutoff();
                self.top_results.score_floor = self.top_results.score_floor.max(global_cut);
            }
            self.local_cut_ver = cur_ver;
        }
    }

    #[inline]
    fn check_interrupted(&mut self) -> bool {
        if self.interrupted {
            return true;
        }
        self.visits = self.visits.wrapping_add(1);
        if (self.visits & INTERRUPT_CHECK_MASK) == 0 {
            return self.poll_interrupt();
        }
        false
    }

    fn can_prune_by_score(
        &self,
        ub_ch: Stats,
        hand: Option<HandWeapon>,
        caps: (i32, i32, i32, i32),
        max_inv_vit: i32,
        uber_res_ub: Option<(i32, i32, i32)>,
    ) -> bool {
        self.top_results.kth_cutoff().is_some_and(|cutoff| {
            self.c.mode.score_upper_bound(
                ub_ch,
                hand,
                (self.max_hand_ub_dps, self.max_hand_ub_phys_dps),
                caps,
                max_inv_vit,
                uber_res_ub,
                self.c,
            ) < cutoff
        })
    }

    #[inline]
    fn can_prune_ub(
        &self,
        ub: &Stats,
        reqs: (i32, i32),
        max_reqs: (i32, i32),
        hand: Option<(HandWeapon, i32, bool)>,
    ) -> bool {
        if ub.fcr < self.c.min_fcr
            || (self.c.require_cbf && ub.cbf <= 0)
            || ub.ias < self.c.min_ias
            || ub.cb < self.c.min_cb
            || ub.ow < self.c.min_ow
            || (ub.life_leech + ub.ctc_lifetap_pct.clamp(0, 100) / 2) < self.c.min_ll
            || ub.ctc_lifetap_pct < self.c.min_lifetap_ctc
            || ub.pdr_pct.min(HARD_MAX_PDR_PCT) < self.c.min_pdr
            || ub.fire_abs_pct.min(HARD_MAX_FIRE_ABS_PCT) < self.c.min_fire_abs
            || (ub.aura_mask & self.c.required_auras) != self.c.required_auras
            || (ub.gear_flags & self.c.required_flags) != self.c.required_flags
        {
            return true;
        }
        let aura_ele = if self.c.skills.has_aura_ele_res() {
            self.c.skills.aura_ele_res(
                ub.all_skills
                    + self.ch.all_skills
                    + ub.class_skills
                    + self.ch.class_skills
                    + ub.aura_skill_bonus
                    + self.ch.aura_skill_bonus,
            )
        } else {
            0
        };
        let min_pr = self.c.effective_min_pr();
        if ub.fhr + self.ch.fhr < self.c.min_fhr
            || ub.fr + self.ch.fr + aura_ele < self.c.min_fr
            || ub.lr + self.ch.lr + aura_ele < self.c.min_lr
            || ub.cr + self.ch.cr + aura_ele < self.c.min_cr
            || ub.pr + self.ch.pr < min_pr
            || ub.frw + self.ch.frw < self.c.min_frw
            || ub.mf + self.ch.mf < self.c.min_mf
        {
            return true;
        }
        let caps_ub = res_caps(*ub, self.c);
        if caps_ub.0 < self.c.min_fr
            || caps_ub.1 < self.c.min_lr
            || caps_ub.2 < self.c.min_cr
            || caps_ub.3 < min_pr
        {
            return true;
        }
        let g_fr = ub.fr + aura_ele;
        let g_lr = ub.lr + aura_ele;
        let g_cr = ub.cr + aura_ele;
        let ele_def = (self.c.min_fr - g_fr).max(0)
            + (self.c.min_lr - g_lr).max(0)
            + (self.c.min_cr - g_cr).max(0);
        if ele_def > self.ch_ele_res_total {
            return true;
        }
        if !self.c.ignore_pr && ele_def + (min_pr - ub.pr).max(0) > self.ch_all_res_total {
            return true;
        }
        if !self.c.character.is_respec()
            && (ub.str_bonus + self.ch.str_bonus < reqs.0
                || ub.dex_bonus + self.ch.dex_bonus < reqs.1)
        {
            return true;
        }
        if self.c.min_life == 0
            && !self.c.character.is_respec()
            && self.c.min_block == 0
            && self.c.min_dps == 0
            && self.c.mode == SearchMode::MfSpeed
            && self.c.offense.uses_caster_dps(self.c)
        {
            if let Some(cutoff) = self.top_results.kth_cutoff() {
                let ub_score = self
                    .charm_solver
                    .mf_speed_caster_score_ub(ub, self.ch.cold_sunder);
                return ub_score < cutoff.primary;
            }
            return false;
        }
        let total_res_def = ele_def
            + if self.c.ignore_pr {
                0
            } else {
                (min_pr - ub.pr).max(0)
            };
        let mut ub_ch = *ub;
        ub_ch.add_assign(&self.ch);
        if self.c.min_life > 0 {
            let life_ub = self.tight_life_bo_ub(ub, reqs, 0, hand, total_res_def);
            if life_ub < self.c.min_life {
                return true;
            }
        }
        let mut ub_ch_score = ub_ch;
        let mut max_inv_vit = 0i32;
        let mut min_tdex_ub_for_life = 0i32;
        if self.c.character.is_respec() {
            if self.c.min_block > 0 {
                let (hs_base, def_base) = (
                    self.c.skills.holy_shield_base_lvl(),
                    self.c.skills.defiance_base_lvl(),
                );
                let hs_bonus_ub = ub_ch.total_skills()
                    + ub_ch.def_skill
                    + if self.c.character.char_class == CharClass::Paladin {
                        ub_ch.action_skill_bonus
                    } else {
                        0
                    };
                let (_, _, hs_block_ub) = compute_holy_shield(
                    self.c.character.char_class,
                    true,
                    hs_base,
                    def_base,
                    hs_bonus_ub,
                );
                let shield_block_ub = (ub_ch.block_pct
                    + self.c.character.char_class.class_block_bonus()
                    + hs_block_ub)
                    .max(0);
                let Some(min_tdex_ub) = min_dex_for_block(
                    self.c.min_block,
                    shield_block_ub,
                    self.c.character.char_level,
                ) else {
                    return true;
                };
                min_tdex_ub_for_life = min_tdex_ub;
            }
            let alloc = self.c.character.respec_budget(
                ub_ch.str_bonus,
                ub_ch.dex_bonus,
                reqs.0,
                reqs.1.max(min_tdex_ub_for_life),
            );
            if !alloc.feasible() {
                return true;
            }
            max_inv_vit = alloc.inv_vit();
            let budget = self.c.character.respec_stat_budget;
            ub_ch_score.str_bonus = ub_ch
                .str_bonus
                .max(max_reqs.0)
                .min(ub_ch.str_bonus + budget);
            let max_block_dex = if self.c.min_block > 0 {
                if let Some((_, shield_block_pct, has_shield)) = hand {
                    if !has_shield {
                        return true;
                    }
                    let (hs_base, def_base) = (
                        self.c.skills.holy_shield_base_lvl(),
                        self.c.skills.defiance_base_lvl(),
                    );
                    let (_, _, hs_block_min) = compute_holy_shield(
                        self.c.character.char_class,
                        true,
                        hs_base,
                        def_base,
                        0,
                    );
                    let shield_block_min = (shield_block_pct
                        + self.min_non_hand_block
                        + self.c.character.char_class.class_block_bonus()
                        + hs_block_min)
                        .max(0);
                    min_dex_for_block(
                        self.c.min_block,
                        shield_block_min,
                        self.c.character.char_level,
                    )
                    .unwrap_or(ub_ch.dex_bonus + budget)
                } else {
                    ub_ch.dex_bonus + budget
                }
            } else {
                0
            };
            ub_ch_score.dex_bonus = ub_ch
                .dex_bonus
                .max(max_reqs.1)
                .max(max_block_dex)
                .min(ub_ch.dex_bonus + budget);
        } else {
            if ub_ch.str_bonus < reqs.0 || ub_ch.dex_bonus < reqs.1 {
                return true;
            }
            if self.c.min_block > 0 {
                let (hs_base, def_base) = (
                    self.c.skills.holy_shield_base_lvl(),
                    self.c.skills.defiance_base_lvl(),
                );
                let hs_bonus_ub = ub_ch.total_skills()
                    + ub_ch.def_skill
                    + if self.c.character.char_class == CharClass::Paladin {
                        ub_ch.action_skill_bonus
                    } else {
                        0
                    };
                let (_, _, hs_block_ub) = compute_holy_shield(
                    self.c.character.char_class,
                    true,
                    hs_base,
                    def_base,
                    hs_bonus_ub,
                );
                let shield_block_ub = (ub_ch.block_pct
                    + self.c.character.char_class.class_block_bonus()
                    + hs_block_ub)
                    .max(0);
                let block_ub = compute_block_pct(
                    shield_block_ub,
                    ub_ch.dex_bonus,
                    self.c.character.char_level,
                );
                if block_ub < self.c.min_block {
                    return true;
                }
            }
        }
        let hw_opt = hand.map(|(hw, _, _)| hw);
        if self.c.min_dps > 0 {
            let min_dps_f = f64::from(self.c.min_dps) - 1e-6;
            if self.c.offense.uses_dps_tables(self.c) {
                if let Some(hw) = hw_opt
                    && self.c.offense.compute_eff_dps(hw, ub_ch_score, self.c) < min_dps_f
                {
                    return true;
                }
            } else if self.c.offense.uses_caster_dps(self.c) {
                if self.c.offense.compute_caster_dps(ub_ch_score, self.c) < min_dps_f {
                    return true;
                }
            } else {
                return true;
            }
        }
        if self.c.mode == SearchMode::MaxLife {
            if let Some(cutoff) = self.top_results.kth_cutoff() {
                let life_ub =
                    self.tight_life_bo_ub(ub, reqs, min_tdex_ub_for_life, hand, total_res_def);
                return life_ub < cutoff.primary;
            }
            return false;
        }
        if self.c.mode == SearchMode::Lk {
            if let Some(cutoff) = self.top_results.kth_cutoff() {
                let has_shield = hand.is_none_or(|(_, _, hs)| hs);
                let bo_all_sk_ub = if hand.is_some() {
                    let h = &self.hands[self.chosen_hand];
                    let wep_shield_all = h.first.stats.all_skills + h.second.stats.all_skills;
                    (ub.all_skills - wep_shield_all).max(0)
                } else {
                    ub.all_skills
                };
                let mut gear_ub_score = *ub;
                if self.c.character.is_respec() {
                    gear_ub_score.dex_bonus = ub_ch_score.dex_bonus;
                }
                return self.charm_solver.lk_gear_score_ub(
                    gear_ub_score,
                    bo_all_sk_ub,
                    has_shield,
                    max_inv_vit,
                ) < cutoff;
            }
            return false;
        }
        if self.c.mode == SearchMode::MfSpeed && self.c.offense.uses_caster_dps(self.c) {
            if let Some(cutoff) = self.top_results.kth_cutoff() {
                let ub_score = self
                    .charm_solver
                    .mf_speed_caster_score_ub(ub, self.ch.cold_sunder);
                return ub_score < cutoff.primary;
            }
            return false;
        }
        let uber_res_ub = (matches!(self.c.mode, SearchMode::Leveling | SearchMode::LevelingRes)
            && uses_uber_death_cost(self.c))
        .then(|| {
            uber_ele_res_ub(
                (g_fr, g_lr, g_cr),
                (self.ch.fr.max(0), self.ch.lr.max(0), self.ch.cr.max(0)),
                self.ch_ele_res_total,
                (caps_ub.0, caps_ub.1, caps_ub.2),
                self.c,
            )
        });
        self.can_prune_by_score(ub_ch_score, hw_opt, caps_ub, max_inv_vit, uber_res_ub)
    }

    fn eval_ring_pairs(&mut self, cur: DfsNode) {
        let offense = self.c.offense;
        let mode = self.c.mode;
        let hand = &self.hands[self.chosen_hand];
        let hw = hand.combined.hand_weapon();
        let has_shield = hand.second.slot == Slot::Shield && !hand.second.is_empty();
        let hand_ctx = Some((hw, hand.second.stats.block_pct, has_shield));
        for rp_idx in 0..self.ring_pairs.len() {
            if self.check_interrupted() {
                return;
            }
            self.refresh_shared_cutoff();
            let rp = &self.ring_pairs[rp_idx];
            let (rp_one, rp_two) = self.global_sets.ring_pair_masks[rp_idx];
            let leaf_possible_g = cur.g_two | rp_two | (cur.g_one & rp_one);
            let ub_has_set = leaf_possible_g != 0 || self.has_overflow_set_ub;
            let ub_reqs = merge_reqs(cur.reqs, rp.reqs);
            if !ub_has_set {
                let rs = &rp.max_stats;
                if cur.acc.fcr + rs.fcr < self.c.min_fcr
                    || cur.acc.fhr + rs.fhr + self.ch.fhr < self.c.min_fhr
                    || (self.c.require_cbf && (cur.acc.cbf + rs.cbf) <= 0)
                    || cur.acc.ias + rs.ias < self.c.min_ias
                    || cur.acc.cb + rs.cb < self.c.min_cb
                    || cur.acc.ow + rs.ow < self.c.min_ow
                    || cur.acc.frw + rs.frw + self.ch.frw < self.c.min_frw
                    || cur.acc.mf + rs.mf + self.ch.mf < self.c.min_mf
                    || (!self.c.character.is_respec()
                        && (cur.acc.str_bonus + rs.str_bonus + self.ch.str_bonus < ub_reqs.0
                            || cur.acc.dex_bonus + rs.dex_bonus + self.ch.dex_bonus < ub_reqs.1))
                {
                    continue;
                }
                if !self.c.skills.has_aura_ele_res() {
                    let g_fr = cur.acc.fr + rs.fr;
                    let g_lr = cur.acc.lr + rs.lr;
                    let g_cr = cur.acc.cr + rs.cr;
                    if g_fr + self.ch.fr < self.c.min_fr
                        || g_lr + self.ch.lr < self.c.min_lr
                        || g_cr + self.ch.cr < self.c.min_cr
                        || cur.acc.pr + rs.pr + self.ch.pr < self.c.effective_min_pr()
                    {
                        continue;
                    }
                    let ele_def = (self.c.min_fr - g_fr).max(0)
                        + (self.c.min_lr - g_lr).max(0)
                        + (self.c.min_cr - g_cr).max(0);
                    if ele_def > self.ch_ele_res_total {
                        continue;
                    }
                }
            }
            let mut leaf_ub = cur.acc;
            leaf_ub.add_assign(&rp.max_stats);
            if ub_has_set {
                self.global_sets.add_ub_for_mask(
                    &mut leaf_ub,
                    leaf_possible_g,
                    self.has_overflow_set_ub,
                );
            }
            let ub_max_reqs = merge_reqs(cur.max_reqs, rp.max_reqs);
            if self.can_prune_ub(&leaf_ub, ub_reqs, ub_max_reqs, hand_ctx) {
                continue;
            }

            let leaf_has_set = cur.has_set || rp.set_sig.is_some();
            let rp_max_stats = rp.max_stats;
            let rp_all_skills = rp.combined.stats.all_skills;
            let (items_ref_opt, gear, leaf, all_sk_non_wep, (final_req_str, final_req_dex)) =
                if leaf_has_set {
                    let items_ref = leaf_items_ref(hand, self.groups, &self.chosen_slots, rp);
                    let (gear, all_sk_non_wep, reqs_exact) =
                        compute_effective_gear_stats_and_reqs(&items_ref);
                    let leaf = self.c.character.add_baseline(gear);
                    (Some(items_ref), gear, leaf, all_sk_non_wep, reqs_exact)
                } else {
                    // With no set pieces anywhere on the leaf, `cur.acc.add(rp.max_stats)` is exact.
                    let leaf = if ub_has_set {
                        let mut l = cur.acc;
                        l.add_assign(&rp_max_stats);
                        l
                    } else {
                        leaf_ub
                    };
                    let gear = self.c.character.sub_baseline(leaf);
                    (
                        None,
                        gear,
                        leaf,
                        cur.non_wep_all_sk + rp_all_skills,
                        ub_reqs,
                    )
                };
            if leaf_has_set || self.has_overflow_set_ub {
                if !self.c.allow_mf && leaf.mf > 0 {
                    continue;
                }
                if self.can_prune_ub(
                    &leaf,
                    (final_req_str, final_req_dex),
                    (final_req_str, final_req_dex),
                    hand_ctx,
                ) {
                    continue;
                }
            }
            self.evals += 1;
            if (self.evals & LEAF_INTERRUPT_CHECK_MASK) == 0 && self.poll_interrupt() {
                return;
            }

            let min_main_needed = self.top_results.kth_cutoff().map_or(0, |cut| {
                mode.min_charm_main_needed(leaf, self.ch, cut.primary, cut.secondary, self.c)
            });
            let is_respec = self.c.character.is_respec();
            let charm_reqs = if is_respec {
                (0, 0)
            } else {
                (final_req_str, final_req_dex)
            };
            let Some(mut charms_sel) =
                self.charm_solver
                    .solve_with_min_main(leaf, charm_reqs, min_main_needed)
            else {
                continue;
            };
            let mut sum = eval_build_summary_with_reqs(
                gear,
                all_sk_non_wep,
                hw,
                has_shield,
                &charms_sel,
                (final_req_str, final_req_dex),
                self.c,
            );
            let mut eff_req_dex = final_req_dex;
            if is_respec {
                if !sum.respec_feasible {
                    let block_dex_target = if self.c.min_block > 0 && has_shield {
                        min_dex_for_block(
                            self.c.min_block,
                            sum.shield_block,
                            self.c.character.char_level,
                        )
                        .unwrap_or(0)
                    } else {
                        0
                    };
                    let alloc = self.c.character.respec_budget(
                        leaf.str_bonus,
                        leaf.dex_bonus,
                        final_req_str,
                        final_req_dex.max(block_dex_target),
                    );
                    let over = alloc.over_budget();
                    let max_c_str = self.ch.str_bonus.min(alloc.inv_str);
                    let max_c_dex = self.ch.dex_bonus.min(alloc.inv_dex);
                    if over > 0 && max_c_str + max_c_dex >= over {
                        let s_first = over.min(max_c_str);
                        let d_after_s = (over - s_first).min(max_c_dex);
                        let d_first = over.min(max_c_dex);
                        let s_after_d = (over - d_first).min(max_c_str);
                        let attempts = [
                            (leaf.str_bonus + s_first, leaf.dex_bonus + d_after_s),
                            (leaf.str_bonus + s_after_d, leaf.dex_bonus + d_first),
                        ];
                        for retry_reqs in attempts {
                            if let Some(retry_charms) = self.charm_solver.solve_with_min_main(
                                leaf,
                                retry_reqs,
                                min_main_needed,
                            ) {
                                let retry_sum = eval_build_summary_with_reqs(
                                    gear,
                                    all_sk_non_wep,
                                    hw,
                                    has_shield,
                                    &retry_charms,
                                    (final_req_str, final_req_dex),
                                    self.c,
                                );
                                if retry_sum.respec_feasible
                                    && retry_sum.block_pct >= self.c.min_block
                                {
                                    charms_sel = retry_charms;
                                    sum = retry_sum;
                                    break;
                                }
                            }
                        }
                    }
                }
                if !sum.respec_feasible || sum.block_pct < self.c.min_block {
                    continue;
                }
            } else if self.c.min_block > 0 && sum.block_pct < self.c.min_block {
                let Some(block_dex) = min_dex_for_block(
                    self.c.min_block,
                    sum.shield_block,
                    self.c.character.char_level,
                ) else {
                    continue;
                };
                if block_dex > eff_req_dex {
                    eff_req_dex = block_dex;
                    let Some(retry_charms) = self.charm_solver.solve_with_min_main(
                        leaf,
                        (final_req_str, eff_req_dex),
                        min_main_needed,
                    ) else {
                        continue;
                    };
                    charms_sel = retry_charms;
                    sum = eval_build_summary_with_reqs(
                        gear,
                        all_sk_non_wep,
                        hw,
                        has_shield,
                        &charms_sel,
                        (final_req_str, final_req_dex),
                        self.c,
                    );
                }
                if sum.block_pct < self.c.min_block {
                    continue;
                }
            }
            if (!self.c.allow_mf && sum.mf > 0)
                || sum.fcr < self.c.min_fcr
                || sum.fhr < self.c.min_fhr
                || (self.c.require_cbf && !sum.cbf)
                || sum.ias < self.c.min_ias
                || sum.cb < self.c.min_cb
                || sum.ow < self.c.min_ow
                || (sum.life_leech + sum.ctc_lifetap_pct.clamp(0, 100) / 2) < self.c.min_ll
                || sum.ctc_lifetap_pct < self.c.min_lifetap_ctc
                || sum.pdr_pct < self.c.min_pdr
                || sum.fire_abs_pct < self.c.min_fire_abs
                || (sum.aura_mask & self.c.required_auras) != self.c.required_auras
                || (sum.gear_flags & self.c.required_flags) != self.c.required_flags
                || sum.frw < self.c.min_frw
                || sum.mf < self.c.min_mf
            {
                continue;
            }
            if sum.fr < self.c.min_fr
                || sum.lr < self.c.min_lr
                || sum.cr < self.c.min_cr
                || sum.pr < self.c.effective_min_pr()
            {
                continue;
            }
            let mut score = score_eval_summary(&sum, self.c);
            let items_ref = items_ref_opt
                .unwrap_or_else(|| leaf_items_ref(hand, self.groups, &self.chosen_slots, rp));
            score.locality = items_ref
                .iter()
                .map(|it| item_locality_score(&it.loc))
                .sum();
            let min_dps_f = f64::from(self.c.min_dps);
            let need_dps_refine = if offense.uses_dps_tables(self.c) {
                matches!(
                    mode,
                    SearchMode::Leveling | SearchMode::LevelingRes | SearchMode::MfSpeed
                ) || (self.c.min_dps > 0 && sum.dps < min_dps_f)
                    || (self.c.min_life > 0 && sum.life_bo < self.c.min_life)
            } else if offense.uses_caster_dps(self.c) {
                matches!(
                    mode,
                    SearchMode::Leveling
                        | SearchMode::LevelingRes
                        | SearchMode::Power
                        | SearchMode::MfSpeed
                ) || (self.c.min_dps > 0 && sum.dps < min_dps_f)
                    || (self.c.min_life > 0 && sum.life_bo < self.c.min_life)
            } else {
                false
            };
            if need_dps_refine {
                if (self.c.min_dps > 0 && sum.dps < min_dps_f) || sum.life_bo < self.c.min_life {
                    score = BuildScore::min_sentinel(score.locality);
                }
                let dps_req_dex = if !sum.hs_active && self.c.min_block > 0 {
                    eff_req_dex
                } else {
                    final_req_dex
                };
                let mut best = DpsBest {
                    charms: charms_sel,
                    sum,
                    score,
                };
                self.charm_solver.improve_for_dps(
                    DpsLeafInput {
                        gear,
                        all_sk_non_wep,
                        hw,
                        has_shield,
                        leaf,
                        reqs: (final_req_str, dps_req_dex),
                        cutoff: self.top_results.kth_cutoff().map(BuildScore::top3),
                    },
                    &mut best,
                );
                charms_sel = best.charms;
                sum = best.sum;
                score = best.score;
            } else if mode == SearchMode::Lk {
                let mut best = DpsBest {
                    charms: charms_sel,
                    sum,
                    score,
                };
                self.charm_solver.improve_for_lk(
                    DpsLeafInput {
                        gear,
                        all_sk_non_wep,
                        hw,
                        has_shield,
                        leaf,
                        reqs: (final_req_str, eff_req_dex),
                        cutoff: self.top_results.kth_cutoff().map(BuildScore::top3),
                    },
                    &mut best,
                );
                charms_sel = best.charms;
                sum = best.sum;
                score = best.score;
            }
            let allow_life_refine = mode != SearchMode::Lk
                && !charms_sel.is_empty()
                && (sum.life_bo < self.c.min_life
                    || self.top_results.kth_cutoff().is_none_or(|cut| match mode {
                        SearchMode::MaxLife | SearchMode::Survival => true,
                        SearchMode::Leveling | SearchMode::LevelingRes
                            if uses_uber_death_cost(self.c) =>
                        {
                            true
                        }
                        SearchMode::Speed => {
                            (score.primary, score.secondary) >= (cut.primary, cut.secondary)
                        }
                        SearchMode::Power
                        | SearchMode::Mf
                        | SearchMode::MfSpeed
                        | SearchMode::MaxRes
                        | SearchMode::Leveling
                        | SearchMode::LevelingRes => score.top3() >= cut.top3(),
                        SearchMode::Lk => false,
                    }));
            if allow_life_refine {
                refine_charms_for_life(
                    &self.charm_solver.pool,
                    &self.charm_solver.life_refine_index,
                    gear,
                    all_sk_non_wep,
                    hw,
                    has_shield,
                    leaf,
                    (final_req_str, final_req_dex),
                    self.c,
                    self.top_results.kth_cutoff(),
                    &mut self.life_refine_scratch,
                    &mut charms_sel,
                    &mut sum,
                    &mut score,
                );
            }
            if !sum.respec_feasible
                || (self.c.min_dps > 0 && sum.dps < min_dps_f)
                || sum.life_bo < self.c.min_life
                || sum.block_pct < self.c.min_block
            {
                continue;
            }
            let leaf_order = self.cur_leaf_order(rp_idx);
            if !self.top_results.would_accept(score, leaf_order) {
                continue;
            }
            let res = sum.into_result(&items_ref, &charms_sel, 0);
            if let Some(shared) = self.shared_top {
                let sig = build_sig(&res, offense);
                if let Ok(mut g) = shared.lock()
                    && g.push(score, sig.clone())
                    && let Some(ver_atom) = self.shared_cut_ver
                {
                    ver_atom.fetch_add(1, Ordering::Release);
                }
                self.top_results.push_with_sig(score, leaf_order, sig, res);
            } else {
                self.top_results.push(score, leaf_order, res, offense);
            }
            if self.stop_on_first_hit
                && self
                    .score_floor
                    .is_none_or(|fl| score.without_locality_tuple() > fl.without_locality_tuple())
            {
                self.found_first = true;
                return;
            }
        }
    }

    #[inline]
    fn tight_life_bo_ub(
        &self,
        ub: &Stats,
        reqs: (i32, i32),
        min_tdex_ub: i32,
        hand: Option<(HandWeapon, i32, bool)>,
        total_res_def: i32,
    ) -> i32 {
        let bo_all_sk = if hand.is_some() {
            let h = &self.hands[self.chosen_hand];
            let wep_shield_all = h.first.stats.all_skills + h.second.stats.all_skills;
            (ub.all_skills - wep_shield_all).max(0) + self.ch.all_skills
        } else {
            ub.all_skills + self.ch.all_skills
        };
        let class = self.c.character.char_class;
        let (eff_base_life, include_stat_vit) = if self.c.character.is_respec() {
            let alloc = self.c.character.respec_budget(
                ub.str_bonus,
                ub.dex_bonus,
                reqs.0,
                reqs.1.max(min_tdex_ub),
            );
            (
                self.c.character.respec_base_life(alloc.remaining),
                alloc.inv_str > 0 || alloc.inv_dex > 0,
            )
        } else {
            (self.c.character.base_life, false)
        };
        let charm_lag = self.charm_solver.life_lagrange_charm_ub(include_stat_vit);
        let mut charm_life = i32::MAX;
        for (i, &(w_res, _w_fcr, w_fhr)) in LIFE_LAGRANGE_WEIGHTS.iter().enumerate() {
            let fhr_def = (self.c.min_fhr - ub.fhr).max(0);
            let b = (charm_lag[i] - w_res * total_res_def - w_fhr * fhr_def + 1)
                .div_euclid(2)
                .max(0);
            if b < charm_life {
                charm_life = b;
            }
        }
        let bo_able_life = eff_base_life + ub.life + charm_life;
        let vit_life = class.life_per_vit(ub.vit);
        if self.c.character.use_bo {
            let bo_lvl = self.c.character.bo_base_bonus + bo_all_sk;
            let bo_pct = 32 + 3 * bo_lvl;
            (f64::from(bo_able_life) * (1.0 + f64::from(bo_pct + ub.pct_life) / 100.0)) as i32
                + vit_life
                + ub.life_per_lvl
        } else {
            (f64::from(bo_able_life) * (1.0 + f64::from(ub.pct_life) / 100.0)) as i32
                + vit_life
                + ub.life_per_lvl
        }
    }

    #[inline]
    fn item_bo_able_life_ub(&self, s: Stats) -> i32 {
        let class = self.c.character.char_class;
        let bo_part = s.life.max(0)
            + if self.c.character.is_respec() {
                class.life_per_vit(s.str_bonus.max(0) + s.dex_bonus.max(0))
            } else {
                0
            };
        let flat_part = class.life_per_vit(s.vit.max(0)) + s.life_per_lvl.max(0);
        bo_part + (f64::from(flat_part) / self.min_bo_mult).ceil() as i32
    }

    #[inline]
    fn dfs_slot_life_bo_ub(
        &self,
        cur: &DfsNode,
        ub: &Stats,
        set_ub: Stats,
        idx: usize,
        hand: Option<(HandWeapon, i32, bool)>,
    ) -> i32 {
        let res_def = (self.c.min_fr - cur.acc.fr - set_ub.fr).max(0)
            + (self.c.min_lr - cur.acc.lr - set_ub.lr).max(0)
            + (self.c.min_cr - cur.acc.cr - set_ub.cr).max(0)
            + if self.c.ignore_pr {
                0
            } else {
                (self.c.min_pr - cur.acc.pr - set_ub.pr).max(0)
            };
        let fcr_def = (self.c.min_fcr - cur.acc.fcr - set_ub.fcr).max(0);
        let fhr_def = (self.c.min_fhr - cur.acc.fhr - set_ub.fhr).max(0);
        let bo_all_sk = if hand.is_some() {
            let h = &self.hands[self.chosen_hand];
            let wep_shield_all = h.first.stats.all_skills + h.second.stats.all_skills;
            (ub.all_skills - wep_shield_all).max(0) + self.ch.all_skills
        } else {
            ub.all_skills + self.ch.all_skills
        };
        let class = self.c.character.char_class;
        let (eff_base_life, include_stat_vit) = if self.c.character.is_respec() {
            let alloc = self.c.character.respec_budget(
                cur.acc.str_bonus,
                cur.acc.dex_bonus,
                cur.reqs.0,
                cur.reqs.1,
            );
            (
                self.c.character.respec_base_life(alloc.remaining),
                alloc.inv_str > 0 || alloc.inv_dex > 0,
            )
        } else {
            (self.c.character.base_life, false)
        };
        let gear_lag = &self.suf_life_lagrange[idx];
        let charm_lag = self.charm_solver.life_lagrange_charm_ub(include_stat_vit);
        let mut rem_plus_charm_bo_able = i32::MAX;
        for (i, &(w_res, w_fcr, w_fhr)) in LIFE_LAGRANGE_WEIGHTS.iter().enumerate() {
            let b =
                (gear_lag[i] + charm_lag[i] - w_res * res_def - w_fcr * fcr_def - w_fhr * fhr_def
                    + 1)
                .div_euclid(2);
            if b < rem_plus_charm_bo_able {
                rem_plus_charm_bo_able = b;
            }
        }
        let bo_able_life = eff_base_life
            + cur.acc.life
            + rem_plus_charm_bo_able
            + self.item_bo_able_life_ub(set_ub);
        let m_node = if self.c.character.use_bo {
            let bo_lvl = self.c.character.bo_base_bonus + bo_all_sk;
            let bo_pct = 32 + 3 * bo_lvl;
            1.0 + f64::from(bo_pct + ub.pct_life) / 100.0
        } else {
            1.0 + f64::from(ub.pct_life) / 100.0
        };
        (f64::from(bo_able_life) * m_node) as i32
            + class.life_per_vit(cur.acc.vit)
            + cur.acc.life_per_lvl
    }

    fn dfs(&mut self, idx: usize, cur: DfsNode) {
        if self.found_first || self.check_interrupted() {
            return;
        }
        self.refresh_shared_cutoff();
        let possible_g =
            cur.g_two | (cur.g_one & self.global_sets.suf_one[idx]) | self.global_sets.suf_two[idx];
        let mut set_ub = Stats::default();
        if possible_g != 0 || self.has_overflow_set_ub {
            self.global_sets
                .add_ub_for_mask(&mut set_ub, possible_g, self.has_overflow_set_ub);
        }
        let mut ub = cur.acc;
        ub.add_assign(&self.suf[idx]);
        ub.add_assign(&set_ub);
        let hand_opt = (idx > 0).then(|| {
            let h = &self.hands[self.chosen_hand];
            let has_shield = h.second.slot == Slot::Shield && !h.second.is_empty();
            (
                h.combined.hand_weapon(),
                h.second.stats.block_pct,
                has_shield,
            )
        });
        let ub_max_reqs = merge_reqs(cur.max_reqs, self.suf_max_reqs[idx]);
        if self.can_prune_ub(&ub, cur.reqs, ub_max_reqs, hand_opt) {
            return;
        }
        if self.c.min_life > 0 || self.c.mode == SearchMode::MaxLife {
            let life_floor = if self.c.mode == SearchMode::MaxLife {
                self.top_results
                    .kth_cutoff()
                    .map_or(self.c.min_life, |cut| self.c.min_life.max(cut.primary))
            } else {
                self.c.min_life
            };
            if life_floor > 0
                && self.dfs_slot_life_bo_ub(&cur, &ub, set_ub, idx, hand_opt) < life_floor
            {
                return;
            }
        }

        if idx == self.groups.len() + 1 {
            self.eval_ring_pairs(cur);
            return;
        }

        if idx == 0 {
            for pos in 0..self.hand_order.len() {
                if self.interrupted {
                    return;
                }
                let i = self.hand_order[pos];
                let h = &self.hands[i];
                let (h_one, h_two) = self.global_sets.hand_masks[i];
                self.chosen_hand = i;
                self.chosen_hand_pos = pos;
                self.dfs(
                    1,
                    DfsNode {
                        acc: cur.acc.add(h.max_stats),
                        reqs: merge_reqs(cur.reqs, h.reqs),
                        max_reqs: merge_reqs(cur.max_reqs, h.max_reqs),
                        g_one: h_one,
                        g_two: h_two,
                        non_wep_all_sk: 0,
                        has_set: h.set_sig.is_some(),
                    },
                );
            }
            return;
        }

        let g = idx - 1;
        let grp_len = self.groups[g].len();
        let can_split =
            self.work_queue.is_some() && (g + 1 < self.groups.len() || self.ring_pairs.len() >= 16);
        for i in 0..grp_len {
            if self.interrupted {
                return;
            }
            let did_split = if can_split
                && i + 1 < grp_len
                && let Some(wq) = self.work_queue
                && wq.wants_work()
            {
                wq.try_push_front_with(|| {
                    let mut batch = Vec::with_capacity(grp_len - (i + 1));
                    for j in (i + 1)..grp_len {
                        let sib = &self.groups[g][j];
                        let sib_bit = self.global_sets.group_masks[g][j];
                        let mut prefix_slots = [0usize; SINGLE_SLOTS.len()];
                        prefix_slots[..g].copy_from_slice(&self.chosen_slots[..g]);
                        prefix_slots[g] = j;
                        batch.push(SearchTask {
                            hand_idx: self.chosen_hand,
                            hand_pos: self.chosen_hand_pos,
                            prefix_len: g + 1,
                            prefix_slots,
                            node: DfsNode {
                                acc: cur.acc.add(sib.max_total_stats()),
                                reqs: merge_reqs(cur.reqs, item_eff_reqs(sib)),
                                max_reqs: merge_reqs(cur.max_reqs, item_max_eff_reqs(sib)),
                                g_one: cur.g_one | sib_bit,
                                g_two: cur.g_two | (cur.g_one & sib_bit),
                                non_wep_all_sk: cur.non_wep_all_sk + sib.stats.all_skills,
                                has_set: cur.has_set || sib.set_group.is_some(),
                            },
                        });
                    }
                    batch
                })
            } else {
                false
            };
            let it = &self.groups[g][i];
            let bit = self.global_sets.group_masks[g][i];
            self.chosen_slots.push(i);
            self.dfs(
                idx + 1,
                DfsNode {
                    acc: cur.acc.add(it.max_total_stats()),
                    reqs: merge_reqs(cur.reqs, item_eff_reqs(it)),
                    max_reqs: merge_reqs(cur.max_reqs, item_max_eff_reqs(it)),
                    g_one: cur.g_one | bit,
                    g_two: cur.g_two | (cur.g_one & bit),
                    non_wep_all_sk: cur.non_wep_all_sk + it.stats.all_skills,
                    has_set: cur.has_set || it.set_group.is_some(),
                },
            );
            self.chosen_slots.pop();
            if did_split {
                return;
            }
        }
    }
}

fn build_score_of_result(res: &BuildResult, c: &BuildConstraints) -> BuildScore {
    let item_refs: Vec<&ItemSpec> = res.items.iter().collect();
    let charm_refs: Vec<&CharmSpec> = res.charms.iter().collect();
    let (gear, all_sk_non_wep, reqs) = compute_effective_gear_stats_and_reqs(&item_refs);
    let hw = equipped_hand_weapon(&item_refs);
    let has_shield = item_refs
        .iter()
        .any(|it| it.slot == Slot::Shield && !it.is_empty());
    let sum =
        eval_build_summary_with_reqs(gear, all_sk_non_wep, hw, has_shield, &charm_refs, reqs, c);
    let mut score = score_eval_summary(&sum, c);
    score.locality = item_refs
        .iter()
        .map(|it| item_locality_score(&it.loc))
        .sum();
    score
}

/// Compute the comparable Rust score tuple (without locality) for an evaluated `BuildResult`.
pub fn score_of_result_core(
    res: &BuildResult,
    c: &BuildConstraints,
) -> Result<ScoreTuple, EngineError> {
    c.validate()?;
    Ok(build_score_of_result(res, c).without_locality_tuple())
}

/// Reusable prebuilt charm solver and shared L2 caches for evaluating many item pools against the
/// same `(charms, BuildConstraints)` (e.g. socket or craft candidate sweeps).
pub struct SharedCharmContext<'a> {
    solver: CharmSolver<'a>,
    caches: SharedCharmCaches,
}

impl<'a> SharedCharmContext<'a> {
    /// Build a reusable charm solver and shared L2 cache for `(charms, c)`.
    pub fn new(charms: &'a [CharmSpec], c: &'a BuildConstraints) -> Result<Self, EngineError> {
        c.validate()?;
        let class = c.character.char_class;
        let raw_pool: Vec<&CharmSpec> = charms
            .iter()
            .filter(|ch| {
                (c.allow_mf || ch.mf == 0)
                    && (!class.excludes_light_skill_charms() || ch.light_skills == 0)
            })
            .collect();
        let solver = CharmSolver::new(&raw_pool, c);
        let caches = SharedCharmCaches::for_solver(&solver);
        Ok(Self { solver, caches })
    }
}

fn run_search_pass<'a, 'b, 's>(
    pool: &SearchPool<'a>,
    c: &'a BuildConstraints,
    score_floor: Option<BuildScore>,
    stop_on_first_hit: bool,
    should_stop: Option<&'b mut (dyn FnMut() -> bool + 's)>,
    shared_charms: Option<&SharedCharmContext<'a>>,
) -> Result<(Vec<BuildResult>, bool), EngineError> {
    let owned_solver: Option<CharmSolver<'a>> = shared_charms
        .is_none()
        .then(|| CharmSolver::new(pool.raw_pool, c));
    let charm_solver_ref: &CharmSolver<'a> = match (shared_charms, owned_solver.as_ref()) {
        (Some(ctx), _) => &ctx.solver,
        (None, Some(s)) => s,
        (None, None) => unreachable!(),
    };
    let has_cold_sunder = charm_solver_ref.has_cold_sunder();
    let ch = charm_solver_ref.charm_ub_stats();
    let ch_ele_res_total = charm_solver_ref.charm_ele_res_total_ub();
    let ch_all_res_total = charm_solver_ref.charm_all_res_total_ub();

    let init_acc = c.character.init_acc();

    let mut hand_order: Vec<usize> = (0..pool.hands.len()).collect();
    let (max_hand_ub_dps, max_hand_ub_phys_dps) = if c.offense.uses_dps_tables(c) {
        let tail_ub = init_acc.add(pool.suf[1]).add(ch);
        let hand_ubs: Vec<(i32, f64)> = pool
            .hands
            .iter()
            .enumerate()
            .map(|(h_idx, h)| {
                let (h_one, h_two) = pool.global_sets.hand_masks[h_idx];
                let possible_h =
                    h_two | (h_one & pool.global_sets.suf_one[1]) | pool.global_sets.suf_two[1];
                let mut ub_h = tail_ub;
                ub_h.add_assign(&h.max_stats);
                pool.global_sets
                    .add_ub_for_mask(&mut ub_h, possible_h, true);
                if c.character.is_respec() {
                    let budget = c.character.respec_stat_budget;
                    let max_reqs = merge_reqs(h.max_reqs, pool.suf_max_reqs[1]);
                    ub_h.str_bonus = ub_h.str_bonus.max(max_reqs.0).min(ub_h.str_bonus + budget);
                    let max_block_dex = if c.min_block > 0 {
                        let has_shield = h.second.slot == Slot::Shield && !h.second.is_empty();
                        if has_shield {
                            let (_, _, hs_block_min) = compute_holy_shield(
                                c.character.char_class,
                                true,
                                c.skills.holy_shield_base_lvl(),
                                c.skills.defiance_base_lvl(),
                                0,
                            );
                            let shield_block_min = (h.second.stats.block_pct
                                + pool.min_non_hand_block
                                + c.character.char_class.class_block_bonus()
                                + hs_block_min)
                                .max(0);
                            min_dex_for_block(c.min_block, shield_block_min, c.character.char_level)
                                .unwrap_or(ub_h.dex_bonus + budget)
                        } else {
                            0
                        }
                    } else {
                        0
                    };
                    ub_h.dex_bonus = ub_h
                        .dex_bonus
                        .max(max_reqs.1)
                        .max(max_block_dex)
                        .min(ub_h.dex_bonus + budget);
                }
                let det = c
                    .offense
                    .compute_dps_detailed(h.combined.hand_weapon(), ub_h, c);
                (OffenseProfile::dps_score(det.eff_dps), det.phys_dps)
            })
            .collect();
        if matches!(c.mode, SearchMode::Leveling | SearchMode::LevelingRes) {
            hand_order.sort_by_key(|&i| Reverse(hand_ubs[i].0));
        }
        let max_b = hand_ubs.iter().map(|&(b, _)| b).max().unwrap_or(0);
        let max_p = hand_ubs.iter().map(|&(_, p)| p).fold(0.0_f64, f64::max);
        (max_b, max_p)
    } else {
        (0, 0.0)
    };

    let has_overflow_set_ub = pool.global_sets.overflow_ub != Stats::default();
    let max_workers = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1);
    let can_parallel =
        should_stop.is_none() && !stop_on_first_hit && !is_sequential_search() && max_workers > 1;

    if can_parallel
        && let Some(res) = run_parallel_search_pass(
            pool,
            charm_solver_ref,
            shared_charms.map(|ctx| &ctx.caches),
            &hand_order,
            max_hand_ub_dps,
            max_hand_ub_phys_dps,
            has_overflow_set_ub,
            ch,
            ch_ele_res_total,
            ch_all_res_total,
            init_acc,
            c,
            score_floor,
            max_workers,
        )
    {
        return Ok((res, has_cold_sunder));
    }

    let charm_solver = match (shared_charms, owned_solver) {
        (Some(ctx), _) => ctx.solver.fork(&ctx.caches),
        (None, Some(s)) => s,
        (None, None) => unreachable!(),
    };

    let mut state = SearchState {
        hands: pool.hands,
        hand_order,
        max_hand_ub_dps,
        max_hand_ub_phys_dps,
        groups: pool.groups,
        ring_pairs: pool.ring_pairs,
        suf: pool.suf,
        suf_life_lagrange: pool.suf_life_lagrange,
        min_bo_mult: pool.min_bo_mult,
        suf_max_reqs: pool.suf_max_reqs,
        min_non_hand_block: pool.min_non_hand_block,
        global_sets: pool.global_sets,
        has_overflow_set_ub,
        ch,
        ch_ele_res_total,
        ch_all_res_total,
        charm_solver,
        c,
        chosen_hand: 0,
        chosen_hand_pos: 0,
        chosen_slots: Vec::with_capacity(pool.groups.len()),
        evals: 0,
        visits: 0,
        interrupted: false,
        stop_on_first_hit,
        score_floor,
        found_first: false,
        should_stop,
        shared_top: None,
        shared_cut_ver: None,
        local_cut_ver: 0,
        work_queue: None,
        top_results: TopResults::with_floor(c.limit, score_floor),
        life_refine_scratch: LifeRefineScratch::default(),
    };

    state.dfs(
        0,
        DfsNode {
            acc: init_acc,
            reqs: (0, 0),
            max_reqs: (0, 0),
            g_one: 0,
            g_two: 0,
            non_wep_all_sk: 0,
            has_set: false,
        },
    );

    if state.interrupted {
        return Err(EngineError::Interrupted);
    }
    let total_evals = state.evals;
    Ok((state.top_results.finish(total_evals), has_cold_sunder))
}

struct SearchTask {
    hand_idx: usize,
    hand_pos: usize,
    prefix_len: usize,
    prefix_slots: [usize; SINGLE_SLOTS.len()],
    node: DfsNode,
}

struct WorkQueueInner {
    tasks: VecDeque<SearchTask>,
    idle_workers: usize,
    done: bool,
}

struct WorkQueue {
    inner: Mutex<WorkQueueInner>,
    cvar: Condvar,
    queued_count: AtomicUsize,
    low_watermark: usize,
    workers: usize,
}

impl WorkQueue {
    fn new(tasks: Vec<SearchTask>, workers: usize) -> Self {
        let len = tasks.len();
        Self {
            inner: Mutex::new(WorkQueueInner {
                tasks: VecDeque::from(tasks),
                idle_workers: 0,
                done: false,
            }),
            cvar: Condvar::new(),
            queued_count: AtomicUsize::new(len),
            low_watermark: workers.saturating_mul(2).max(1),
            workers,
        }
    }

    #[inline]
    fn wants_work(&self) -> bool {
        self.queued_count.load(Ordering::Relaxed) < self.low_watermark
    }

    fn try_push_front_with(&self, build: impl FnOnce() -> Vec<SearchTask>) -> bool {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.done || inner.tasks.len() >= self.low_watermark {
            return false;
        }
        let batch = build();
        if batch.is_empty() {
            return false;
        }
        let added = batch.len();
        for task in batch.into_iter().rev() {
            inner.tasks.push_front(task);
        }
        self.queued_count
            .store(inner.tasks.len(), Ordering::Relaxed);
        let idle = inner.idle_workers;
        drop(inner);
        if idle > 0 {
            if added >= idle {
                self.cvar.notify_all();
            } else {
                for _ in 0..added {
                    self.cvar.notify_one();
                }
            }
        }
        true
    }

    fn pop(&self) -> Option<SearchTask> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if inner.done {
                return None;
            }
            if let Some(task) = inner.tasks.pop_front() {
                self.queued_count
                    .store(inner.tasks.len(), Ordering::Relaxed);
                return Some(task);
            }
            inner.idle_workers += 1;
            if inner.idle_workers >= self.workers {
                inner.done = true;
                self.cvar.notify_all();
                return None;
            }
            inner = self.cvar.wait(inner).unwrap_or_else(|e| e.into_inner());
            inner.idle_workers -= 1;
        }
    }

    fn abort(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.done = true;
        drop(inner);
        self.cvar.notify_all();
    }
}

struct AbortQueueGuard<'a> {
    wq: &'a WorkQueue,
    active: bool,
}

impl Drop for AbortQueueGuard<'_> {
    fn drop(&mut self) {
        if self.active {
            self.wq.abort();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_parallel_search_pass(
    pool: &SearchPool<'_>,
    template_solver: &CharmSolver<'_>,
    shared_caches_opt: Option<&SharedCharmCaches>,
    hand_order: &[usize],
    max_hand_ub_dps: i32,
    max_hand_ub_phys_dps: f64,
    has_overflow_set_ub: bool,
    ch: Stats,
    ch_ele_res_total: i32,
    ch_all_res_total: i32,
    init_acc: Stats,
    c: &BuildConstraints,
    score_floor: Option<BuildScore>,
    max_workers: usize,
) -> Option<Vec<BuildResult>> {
    debug_assert!(pool.groups.len() <= SINGLE_SLOTS.len());
    let mut tasks = Vec::new();
    let split_depth = pool.groups.len().min(2);
    for (h_pos, &h_idx) in hand_order.iter().enumerate() {
        let h = &pool.hands[h_idx];
        let (h_one, h_two) = pool.global_sets.hand_masks[h_idx];
        let n1 = DfsNode {
            acc: init_acc.add(h.max_stats),
            reqs: merge_reqs((0, 0), h.reqs),
            max_reqs: merge_reqs((0, 0), h.max_reqs),
            g_one: h_one,
            g_two: h_two,
            non_wep_all_sk: 0,
            has_set: h.set_sig.is_some(),
        };
        if split_depth == 0 {
            tasks.push(SearchTask {
                hand_idx: h_idx,
                hand_pos: h_pos,
                prefix_len: 0,
                prefix_slots: [0; SINGLE_SLOTS.len()],
                node: n1,
            });
            continue;
        }
        for (i0, it0) in pool.groups[0].iter().enumerate() {
            let bit0 = pool.global_sets.group_masks[0][i0];
            let n2 = DfsNode {
                acc: n1.acc.add(it0.max_total_stats()),
                reqs: merge_reqs(n1.reqs, item_eff_reqs(it0)),
                max_reqs: merge_reqs(n1.max_reqs, item_max_eff_reqs(it0)),
                g_one: n1.g_one | bit0,
                g_two: n1.g_two | (n1.g_one & bit0),
                non_wep_all_sk: n1.non_wep_all_sk + it0.stats.all_skills,
                has_set: n1.has_set || it0.set_group.is_some(),
            };
            if split_depth == 1 {
                let mut prefix_slots = [0usize; SINGLE_SLOTS.len()];
                prefix_slots[0] = i0;
                tasks.push(SearchTask {
                    hand_idx: h_idx,
                    hand_pos: h_pos,
                    prefix_len: 1,
                    prefix_slots,
                    node: n2,
                });
                continue;
            }
            for (i1, it1) in pool.groups[1].iter().enumerate() {
                let bit1 = pool.global_sets.group_masks[1][i1];
                let n3 = DfsNode {
                    acc: n2.acc.add(it1.max_total_stats()),
                    reqs: merge_reqs(n2.reqs, item_eff_reqs(it1)),
                    max_reqs: merge_reqs(n2.max_reqs, item_max_eff_reqs(it1)),
                    g_one: n2.g_one | bit1,
                    g_two: n2.g_two | (n2.g_one & bit1),
                    non_wep_all_sk: n2.non_wep_all_sk + it1.stats.all_skills,
                    has_set: n2.has_set || it1.set_group.is_some(),
                };
                let mut prefix_slots = [0usize; SINGLE_SLOTS.len()];
                prefix_slots[0] = i0;
                prefix_slots[1] = i1;
                tasks.push(SearchTask {
                    hand_idx: h_idx,
                    hand_pos: h_pos,
                    prefix_len: 2,
                    prefix_slots,
                    node: n3,
                });
            }
        }
    }

    if tasks.len() < 2 {
        return None;
    }

    let workers = max_workers.min(tasks.len());
    let work_queue = WorkQueue::new(tasks, workers);
    let shared_cutoff = (c.limit > 0).then(|| Mutex::new(SharedCutoff::new(c.limit, score_floor)));
    let shared_cut_ver = (c.limit > 0).then(|| AtomicU64::new(0));
    let owned_caches = shared_caches_opt
        .is_none()
        .then(|| SharedCharmCaches::for_solver(template_solver));
    let shared_caches = shared_caches_opt
        .or(owned_caches.as_ref())
        .expect("shared caches initialized");
    let mut worker_results: Vec<(usize, TopResults)> = Vec::with_capacity(workers);
    let mut panic_payload: Option<Box<dyn std::any::Any + Send>> = None;

    std::thread::scope(|scope| {
        let mut spawn_guard = AbortQueueGuard {
            wq: &work_queue,
            active: true,
        };
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            let wq_ref = &work_queue;
            let shared_ref = shared_cutoff.as_ref();
            let ver_ref = shared_cut_ver.as_ref();
            let caches_ref = shared_caches;
            handles.push(scope.spawn(move || {
                let mut abort_guard = AbortQueueGuard {
                    wq: wq_ref,
                    active: true,
                };
                let mut state = SearchState {
                    hands: pool.hands,
                    hand_order: Vec::new(),
                    max_hand_ub_dps,
                    max_hand_ub_phys_dps,
                    groups: pool.groups,
                    ring_pairs: pool.ring_pairs,
                    suf: pool.suf,
                    suf_life_lagrange: pool.suf_life_lagrange,
                    min_bo_mult: pool.min_bo_mult,
                    suf_max_reqs: pool.suf_max_reqs,
                    min_non_hand_block: pool.min_non_hand_block,
                    global_sets: pool.global_sets,
                    has_overflow_set_ub,
                    ch,
                    ch_ele_res_total,
                    ch_all_res_total,
                    charm_solver: template_solver.fork(caches_ref),
                    c,
                    chosen_hand: 0,
                    chosen_hand_pos: 0,
                    chosen_slots: Vec::with_capacity(pool.groups.len()),
                    evals: 0,
                    visits: 0,
                    interrupted: false,
                    stop_on_first_hit: false,
                    score_floor,
                    found_first: false,
                    should_stop: None,
                    shared_top: shared_ref,
                    shared_cut_ver: ver_ref,
                    local_cut_ver: 0,
                    work_queue: Some(wq_ref),
                    top_results: TopResults::with_floor(c.limit, score_floor),
                    life_refine_scratch: LifeRefineScratch::default(),
                };
                let mut worker_evals = 0usize;
                let mut worker_top = TopResults::with_floor(c.limit, score_floor);
                while let Some(task) = wq_ref.pop() {
                    let global_cut = if let (Some(sr), Some(vr)) = (shared_ref, ver_ref) {
                        state.local_cut_ver = vr.load(Ordering::Acquire);
                        sr.lock().ok().and_then(|g| g.kth_cutoff())
                    } else {
                        None
                    };
                    let task_floor = score_floor.max(global_cut).max(worker_top.kth_cutoff());
                    state.top_results = TopResults::with_floor(c.limit, task_floor);
                    state.chosen_hand = task.hand_idx;
                    state.chosen_hand_pos = task.hand_pos;
                    state.chosen_slots.clear();
                    state
                        .chosen_slots
                        .extend_from_slice(&task.prefix_slots[..task.prefix_len]);
                    state.evals = 0;
                    state.dfs(1 + task.prefix_len, task.node);
                    worker_evals += state.evals;
                    let top = std::mem::replace(
                        &mut state.top_results,
                        TopResults::with_floor(c.limit, score_floor),
                    );
                    for (score, order, sig, res) in top.entries {
                        worker_top.push_with_sig(score, order, sig, res);
                    }
                }
                abort_guard.active = false;
                (worker_evals, worker_top)
            }));
        }
        spawn_guard.active = false;
        for handle in handles {
            match handle.join() {
                Ok(res) => worker_results.push(res),
                Err(payload) => {
                    if panic_payload.is_none() {
                        panic_payload = Some(payload);
                    }
                }
            }
        }
    });

    if let Some(payload) = panic_payload {
        std::panic::resume_unwind(payload);
    }

    let mut total_evals = 0usize;
    let mut merged = TopResults::with_floor(c.limit, score_floor);
    for (evals, top) in worker_results {
        total_evals += evals;
        for (score, order, sig, res) in top.entries {
            merged.push_with_sig(score, order, sig, res);
        }
    }
    Some(merged.finish(total_evals))
}

pub fn optimize_builds_core(
    items: &[ItemSpec],
    charms: &[CharmSpec],
    c: &BuildConstraints,
) -> Result<Vec<BuildResult>, EngineError> {
    optimize_builds_with_baseline(items, charms, c, None)
}

pub fn optimize_builds_with_baseline(
    items: &[ItemSpec],
    charms: &[CharmSpec],
    c: &BuildConstraints,
    baseline: Option<&BuildResult>,
) -> Result<Vec<BuildResult>, EngineError> {
    optimize_builds_with_baseline_impl(items, charms, c, baseline, false, None, None)
}

/// Like [`optimize_builds_with_baseline`], reusing a prebuilt [`SharedCharmContext`] (and its
/// thread-safe L2 charm cache) across multiple candidate evaluations for the same constraints.
pub fn optimize_builds_with_baseline_and_charms(
    items: &[ItemSpec],
    charms: &[CharmSpec],
    c: &BuildConstraints,
    baseline: Option<&BuildResult>,
    shared_charms: &SharedCharmContext<'_>,
) -> Result<Vec<BuildResult>, EngineError> {
    optimize_builds_with_baseline_impl(items, charms, c, baseline, false, None, Some(shared_charms))
}

/// Like [`optimize_builds_with_baseline`], but exits the DFS immediately upon finding any single
/// feasible build that strictly beats `baseline` (ideal for fast upper-bound checks and binary search).
pub fn optimize_builds_first_improvement(
    items: &[ItemSpec],
    charms: &[CharmSpec],
    c: &BuildConstraints,
    baseline: Option<&BuildResult>,
) -> Result<Vec<BuildResult>, EngineError> {
    optimize_builds_with_baseline_impl(items, charms, c, baseline, true, None, None)
}

/// Like [`optimize_builds_first_improvement`], but periodically checks `should_stop` and returns
/// `Err(EngineError::Interrupted)` if it becomes `true`.
pub fn optimize_builds_first_improvement_until<'s>(
    items: &[ItemSpec],
    charms: &[CharmSpec],
    c: &BuildConstraints,
    baseline: Option<&BuildResult>,
    should_stop: &mut (dyn FnMut() -> bool + 's),
) -> Result<Vec<BuildResult>, EngineError> {
    optimize_builds_with_baseline_impl(items, charms, c, baseline, true, Some(should_stop), None)
}

#[cfg(test)]
pub(crate) fn optimize_builds_with_baseline_interruptible<'s>(
    items: &[ItemSpec],
    charms: &[CharmSpec],
    c: &BuildConstraints,
    baseline: Option<&BuildResult>,
    should_stop: Option<&mut (dyn FnMut() -> bool + 's)>,
) -> Result<Vec<BuildResult>, EngineError> {
    optimize_builds_with_baseline_impl(items, charms, c, baseline, false, should_stop, None)
}

fn optimize_builds_with_baseline_impl<'s>(
    items: &[ItemSpec],
    charms: &[CharmSpec],
    c: &BuildConstraints,
    baseline: Option<&BuildResult>,
    stop_on_first_hit: bool,
    mut should_stop: Option<&mut (dyn FnMut() -> bool + 's)>,
    shared_charms: Option<&SharedCharmContext<'_>>,
) -> Result<Vec<BuildResult>, EngineError> {
    c.validate()?;
    let class = c.character.char_class;
    let offense = c.offense;
    let mode = c.mode;

    let valid_item = |i: &ItemSpec| c.allows_item(i);
    let norm_items = normalize_set_items(
        items,
        c,
        offense.requires_shield(),
        offense.requires_melee() && !c.is_weapon_fixed(),
    );

    let hands = build_hands(&norm_items, &valid_item, c);

    let mut groups: Vec<Vec<ItemSpec>> = Vec::with_capacity(SINGLE_SLOTS.len());
    for slot in SINGLE_SLOTS {
        let mut slot_items: Vec<ItemSpec> = norm_items
            .iter()
            .filter(|i| i.slot == slot && valid_item(i))
            .cloned()
            .collect();
        let need_empty = if c.is_slot_fixed(slot) {
            slot_items.is_empty()
        } else {
            empty_dominators(&slot_items, c) == 0
        };
        if need_empty {
            slot_items.push(ItemSpec::empty(slot));
        }
        slot_items.sort_by_key(|it| {
            let max_s = it.max_total_stats();
            Reverse(item_sort_key(
                mode,
                offense,
                &max_s.for_mode(c),
                item_locality_score(&it.loc),
                max_s.defense,
            ))
        });
        groups.push(prune_slot_items(slot_items, false, c));
    }

    let mut rngs: Vec<ItemSpec> = norm_items
        .iter()
        .filter(|i| i.slot == Slot::Ring && valid_item(i))
        .cloned()
        .collect();
    let empty_rings_needed = if c.is_slot_fixed(Slot::Ring) {
        2usize.saturating_sub(rngs.len())
    } else {
        2usize.saturating_sub(empty_dominators(&rngs, c))
    };
    for _ in 0..empty_rings_needed {
        rngs.push(ItemSpec::empty(Slot::Ring));
    }
    rngs.sort_by_key(|it| {
        let max_s = it.max_total_stats();
        Reverse(item_sort_key(
            mode,
            offense,
            &max_s.for_mode(c),
            item_locality_score(&it.loc),
            max_s.defense,
        ))
    });
    let rngs = prune_slot_items(rngs, true, c);

    let mut all_pairs: Vec<ItemPair> = Vec::with_capacity(rngs.len() * rngs.len() / 2);
    for i in 0..rngs.len() {
        for j in (i + 1)..rngs.len() {
            // Hypothetical crafted ring candidates represent alternatives for a single ring craft;
            // never pair two crafted candidates together.
            if rngs[i].loc == "Crafted" && rngs[j].loc == "Crafted" {
                continue;
            }
            all_pairs.push(ItemPair::from_pair(&rngs[i], &rngs[j]));
        }
    }
    all_pairs.sort_by_key(|rp| {
        Reverse(item_sort_key(
            mode,
            offense,
            &rp.max_stats.for_mode(c),
            rp.locality,
            rp.max_stats.defense,
        ))
    });
    let mut ring_pairs: Vec<ItemPair> = Vec::with_capacity(all_pairs.len());
    let mut seen_rp: HashMap<RingPairDedupKey, RingPairNames> = HashMap::new();
    for rp in all_pairs {
        let comb_stats = rp.combined.stats().for_mode(c);
        let first_key = rp.first.canonical_key();
        let second_key = rp.second.canonical_key();
        let name_pair = if first_key <= second_key {
            (first_key.to_string(), second_key.to_string())
        } else {
            (second_key.to_string(), first_key.to_string())
        };
        let names = seen_rp
            .entry((comb_stats, rp.reqs.0, rp.reqs.1, rp.set_sig.clone()))
            .or_default();
        if names.contains(&name_pair) || (c.limit > 0 && names.len() >= c.limit) {
            continue;
        }
        names.insert(name_pair);
        ring_pairs.push(rp);
    }

    let n = 1 + groups.len() + 1;
    let mut suf = vec![Stats::default(); n + 1];
    let mut suf_max_reqs = vec![(0, 0); n + 1];
    suf[n - 1] = ring_pairs
        .iter()
        .fold(Stats::default(), |acc, rp| acc.max_each(rp.max_stats));
    suf_max_reqs[n - 1] = ring_pairs
        .iter()
        .fold((0, 0), |acc, rp| merge_reqs(acc, rp.max_reqs));
    let mut min_non_hand_block = ring_pairs
        .iter()
        .map(|rp| rp.combined.stats.block_pct)
        .min()
        .unwrap_or(0)
        .min(0);
    for k in (0..groups.len()).rev() {
        let slot_max = groups[k].iter().fold(Stats::default(), |acc, it| {
            acc.max_each(it.max_total_stats())
        });
        let slot_max_reqs = groups[k]
            .iter()
            .fold((0, 0), |acc, it| merge_reqs(acc, item_max_eff_reqs(it)));
        let slot_min_block = groups[k]
            .iter()
            .map(|it| it.stats.block_pct)
            .min()
            .unwrap_or(0)
            .min(0);
        min_non_hand_block += slot_min_block;
        suf[k + 1] = suf[k + 2].add(slot_max);
        suf_max_reqs[k + 1] = merge_reqs(suf_max_reqs[k + 2], slot_max_reqs);
    }
    let hands_max = hands
        .iter()
        .fold(Stats::default(), |acc, h| acc.max_each(h.max_stats));
    let hands_max_reqs = hands
        .iter()
        .fold((0, 0), |acc, h| merge_reqs(acc, h.max_reqs));
    suf[0] = suf[1].add(hands_max);
    suf_max_reqs[0] = merge_reqs(suf_max_reqs[1], hands_max_reqs);

    let global_sets = GlobalSetBounds::build(&hands, &groups, &ring_pairs);
    let raw_pool: Vec<&CharmSpec> = charms
        .iter()
        .filter(|ch| {
            (c.allow_mf || ch.mf == 0)
                && (!class.excludes_light_skill_charms() || ch.light_skills == 0)
        })
        .collect();
    let min_bo_mult = if c.character.use_bo {
        1.0 + f64::from(32 + 3 * c.character.bo_base_bonus) / 100.0
    } else {
        1.0
    };
    let active_pr = !c.ignore_pr;
    let slot_lag_vec = |s: Stats| -> [i32; 8] {
        let bo_part = s.life.max(0)
            + if c.character.is_respec() {
                class.life_per_vit(s.str_bonus.max(0) + s.dex_bonus.max(0))
            } else {
                0
            };
        let flat_part = class.life_per_vit(s.vit.max(0)) + s.life_per_lvl.max(0);
        let life_v = bo_part + (f64::from(flat_part) / min_bo_mult).ceil() as i32;
        let res_v =
            s.fr.max(0) + s.lr.max(0) + s.cr.max(0) + if active_pr { s.pr.max(0) } else { 0 };
        let fcr_v = s.fcr.max(0);
        let fhr_v = s.fhr.max(0);
        let mut v = [0i32; 8];
        for (i, &(w_res, w_fcr, w_fhr)) in LIFE_LAGRANGE_WEIGHTS.iter().enumerate() {
            v[i] = 2 * life_v + w_res * res_v + w_fcr * fcr_v + w_fhr * fhr_v;
        }
        v
    };
    let merge_max = |a: [i32; 8], b: [i32; 8]| -> [i32; 8] {
        let mut out = a;
        for i in 0..8 {
            if b[i] > out[i] {
                out[i] = b[i];
            }
        }
        out
    };
    let add_arr = |a: [i32; 8], b: [i32; 8]| -> [i32; 8] {
        let mut out = [0i32; 8];
        for i in 0..8 {
            out[i] = a[i] + b[i];
        }
        out
    };
    let mut suf_life_lagrange = vec![[0i32; 8]; n + 1];
    suf_life_lagrange[n - 1] = ring_pairs
        .iter()
        .map(|rp| slot_lag_vec(rp.max_stats))
        .reduce(merge_max)
        .unwrap_or([0; 8]);
    for k in (0..groups.len()).rev() {
        let slot_max = groups[k]
            .iter()
            .map(|it| slot_lag_vec(it.max_total_stats()))
            .reduce(merge_max)
            .unwrap_or([0; 8]);
        suf_life_lagrange[k + 1] = add_arr(suf_life_lagrange[k + 2], slot_max);
    }
    let hands_max = hands
        .iter()
        .map(|h| slot_lag_vec(h.max_stats))
        .reduce(merge_max)
        .unwrap_or([0; 8]);
    suf_life_lagrange[0] = add_arr(suf_life_lagrange[1], hands_max);

    let pool = SearchPool {
        hands: &hands,
        groups: &groups,
        ring_pairs: &ring_pairs,
        suf: &suf,
        suf_life_lagrange: &suf_life_lagrange,
        min_bo_mult,
        suf_max_reqs: &suf_max_reqs,
        min_non_hand_block,
        global_sets: &global_sets,
        raw_pool: &raw_pool,
    };
    let sunder_elem = c.skills.caster().map_or(0, |m| m.spell_element);
    let strict_floor = baseline
        .filter(|b| {
            let res_ok = match sunder_elem {
                2 => b.lr >= c.min_lr,
                3 => b.fr >= c.min_fr,
                _ => b.cr >= c.min_cr,
            };
            res_ok
                && b.block_pct >= c.min_block
                && (c.min_dps <= 0 || b.dps >= f64::from(c.min_dps))
        })
        .map(|b| build_score_of_result(b, c));
    let (results, has_cold_sunder) = run_search_pass(
        &pool,
        c,
        strict_floor,
        stop_on_first_hit,
        should_stop.as_deref_mut(),
        shared_charms,
    )?;
    let sunder_min_res = match sunder_elem {
        2 => c.min_lr,
        3 => c.min_fr,
        _ => c.min_cr,
    };
    if results.is_empty()
        && strict_floor.is_none()
        && has_cold_sunder
        && sunder_min_res > RELAXED_MIN_CR
    {
        let mut relaxed = c.clone();
        match sunder_elem {
            2 => relaxed.min_lr = RELAXED_MIN_CR,
            3 => relaxed.min_fr = RELAXED_MIN_CR,
            _ => relaxed.min_cr = RELAXED_MIN_CR,
        }
        let relaxed_floor = baseline.map(|b| build_score_of_result(b, &relaxed));
        return Ok(run_search_pass(
            &pool,
            &relaxed,
            relaxed_floor,
            stop_on_first_hit,
            should_stop,
            None,
        )?
        .0);
    }
    Ok(results)
}

#[cfg(test)]
mod tests;
