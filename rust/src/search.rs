use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

#[cfg(feature = "python")]
use pyo3::exceptions::PyValueError;
#[cfg(feature = "python")]
use pyo3::prelude::*;

use crate::charms::CharmSolver;
use crate::dps::{HandWeapon, OffenseProfile, WeaponClass};
#[cfg(test)]
use crate::eval::eval_build_summary;
use crate::eval::{
    compute_block_pct, compute_holy_shield, eval_build_summary_with_reqs, min_dex_for_block,
    res_caps,
};
use crate::objective::{score_eval_summary, BuildScore, ScoreTuple};
use crate::stats::{
    compute_effective_gear_stats_and_reqs, eff_req, equipped_hand_weapon, SetBonusSig, Stats,
};
use crate::types::{
    BuildConstraints, BuildResult, CharClass, CharmSpec, ItemSpec, ResolvedConstraints, SearchMode,
    HARD_MAX_PDR_PCT,
};

const SINGLE_SLOTS: [&str; 6] = ["helm", "armor", "amulet", "belt", "gloves", "boots"];
const LEAF_ITEM_COUNT: usize = 2 + SINGLE_SLOTS.len() + 2;

type ItemSetSig = Option<Vec<(i32, i32, SetBonusSig)>>;

fn single_set_sig(it: &ItemSpec) -> ItemSetSig {
    if it.set_group == 0 {
        None
    } else {
        Some(vec![(it.set_group, it.set_item_id, it.set_bonus_sig())])
    }
}

fn pair_set_sig(a: &ItemSpec, b: &ItemSpec) -> ItemSetSig {
    let mut out = Vec::new();
    if a.set_group != 0 {
        out.push((a.set_group, a.set_item_id, a.set_bonus_sig()));
    }
    if b.set_group != 0 {
        out.push((b.set_group, b.set_item_id, b.set_bonus_sig()));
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
        eff_req(item.req_str, item.str_bonus),
        eff_req(item.req_dex, item.dex_bonus),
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
    } else if loc.len() >= 4 && loc[..4].eq_ignore_ascii_case("mule") {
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
        res.items.iter().map(|i| i.name.clone()).collect(),
    )
}

/// Deduplicating result collector bounded to `limit` distinct signatures when `limit > 0`.
struct TopResults {
    limit: usize,
    seq: usize,
    score_floor: Option<BuildScore>,
    entries: Vec<(BuildScore, usize, BuildSig, BuildResult)>,
}

impl TopResults {
    fn with_floor(limit: usize, score_floor: Option<BuildScore>) -> Self {
        Self {
            limit,
            seq: 0,
            score_floor,
            entries: Vec::new(),
        }
    }

    fn would_accept(&self, score: BuildScore) -> bool {
        if self.score_floor.is_some_and(|floor| score < floor) {
            return false;
        }
        self.limit == 0
            || self.entries.len() < self.limit
            || self.entries.last().is_some_and(|worst| score > worst.0)
    }

    fn kth_cutoff(&self) -> Option<BuildScore> {
        let entry_cut = if self.limit > 0 && self.entries.len() >= self.limit {
            self.entries.last().map(|e| e.0)
        } else {
            None
        };
        entry_cut.max(self.score_floor)
    }

    fn push(&mut self, score: BuildScore, res: BuildResult, offense: OffenseProfile) {
        if !self.would_accept(score) {
            return;
        }

        let sig = build_sig(&res, offense);
        let seq = self.seq;
        self.seq += 1;

        if let Some(pos) = self.entries.iter().position(|e| e.2 == sig) {
            if score > self.entries[pos].0 {
                self.entries[pos] = (score, seq, sig, res);
                self.entries.sort_by_key(|e| (Reverse(e.0), e.1));
            }
            return;
        }

        self.entries.push((score, seq, sig, res));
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
    fn from_pair(first: &ItemSpec, second: &ItemSpec, slot: &str) -> Self {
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
            slot.to_string(),
            loc,
            comb_stats,
            reqs.0,
            reqs.1,
        );
        combined.wsm = first.wsm;
        combined.wclass = first.wclass.clone();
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

    fn single_2h(w2h: ItemSpec) -> Self {
        let reqs = item_eff_reqs(&w2h);
        let max_reqs = item_max_eff_reqs(&w2h);
        let max_stats = w2h.max_total_stats();
        let set_sig = single_set_sig(&w2h);
        let locality = item_locality_score(&w2h.loc);
        let mut combined = w2h.clone();
        combined.slot = "hands".to_string();
        Self {
            combined,
            first: w2h,
            second: ItemSpec::empty("shield"),
            reqs,
            max_reqs,
            max_stats,
            set_sig,
            locality,
        }
    }
}

fn dominates_empty(stats: Stats, norm_reqs: (i32, i32)) -> bool {
    stats.dominates(Stats::default())
        && norm_reqs == (0, 0)
        && stats != Stats::default()
}

fn item_sort_key(
    mode: SearchMode,
    offense: OffenseProfile,
    s: &Stats,
    locality: i32,
    raw_def: i32,
) -> (i32, i32, i32, i32, i32, i32, i32) {
    let eff_fcr = if offense.uses_fcr() { s.fcr } else { 0 };
    match mode {
        SearchMode::Mf => (
            s.mf,
            s.primary_power_skills(),
            eff_fcr,
            s.fr + s.lr,
            s.belt_slots,
            raw_def,
            locality,
        ),
        SearchMode::Power => (
            s.primary_power_skills() * 10 + s.cold_dmg_pct / 5,
            s.total_skills(),
            eff_fcr,
            s.fhr,
            s.belt_slots,
            raw_def,
            locality,
        ),
        SearchMode::MaxRes => (
            s.max_res_sum(),
            s.res_sum(),
            s.primary_power_skills(),
            eff_fcr,
            s.belt_slots,
            raw_def,
            locality,
        ),
        SearchMode::Leveling => (
            offense.score_stats(*s),
            s.res_sum(),
            s.cbf,
            if offense == OffenseProfile::Smite {
                s.pdr_pct
            } else {
                s.frw
            },
            s.belt_slots,
            raw_def,
            locality,
        ),
        SearchMode::LevelingRes => (
            s.res_sum(),
            offense.score_stats(*s),
            s.cbf,
            s.fhr,
            s.belt_slots,
            raw_def,
            locality,
        ),
    }
}

fn respec_req_eq_flags(c: &ResolvedConstraints<'_>) -> (bool, bool) {
    if c.character.is_respec()
        && (matches!(c.mode, SearchMode::Leveling | SearchMode::LevelingRes) || c.min_dps > 0)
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

fn prune_slot_items(
    items: Vec<ItemSpec>,
    is_ring: bool,
    c: &ResolvedConstraints<'_>,
) -> Vec<ItemSpec> {
    prune_candidates(
        items,
        c.limit,
        is_ring,
        c.character.eff_init_str(),
        c.character.eff_init_dex(),
        respec_req_eq_flags(c),
        |it| {
            (
                &it.name,
                it.stats().for_mode(c),
                item_eff_reqs(it),
                single_set_sig(it),
            )
        },
    )
}

fn empty_dominators(items: &[ItemSpec], c: &ResolvedConstraints<'_>) -> usize {
    items
        .iter()
        .filter(|it| {
            it.set_group == 0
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
    c: &ResolvedConstraints<'_>,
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
            i.slot == "weapon" && valid_item(i) && (!require_melee || i.hand_weapon().can_zeal)
        })
        .cloned()
        .collect();
    let mut shields: Vec<ItemSpec> = items
        .iter()
        .filter(|i| i.slot == "shield" && valid_item(i))
        .cloned()
        .collect();
    let must_keep_shield = shield_fixed && !shields.is_empty();
    let mut weapons_2h: Vec<ItemSpec> = if require_shield || must_keep_shield {
        Vec::new()
    } else {
        items
            .iter()
            .filter(|i| {
                i.slot == "weapon2h"
                    && valid_item(i)
                    && (!require_melee || i.hand_weapon().can_zeal)
            })
            .cloned()
            .collect()
    };
    let must_keep_2h = weapon_fixed && !weapons_2h.is_empty();

    if weapon_fixed {
        if !must_keep_2h && weapons_1h.is_empty() && !shields.is_empty() {
            weapons_1h.push(ItemSpec::empty("weapon"));
        }
    } else if !shields.is_empty() && empty_dominators(&weapons_1h, c) == 0 {
        weapons_1h.push(ItemSpec::empty("weapon"));
    }

    if shield_fixed {
        if !require_shield && shields.is_empty() && !weapons_1h.is_empty() {
            shields.push(ItemSpec::empty("shield"));
        }
    } else if !require_shield && !weapons_1h.is_empty() && empty_dominators(&shields, c) == 0 {
        shields.push(ItemSpec::empty("shield"));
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

    let empty_hand = ItemSpec::empty("weapon").hand_weapon();
    let empty_anim = offense.weapon_anim_key(mode, c.min_dps, empty_hand);
    let fold_wep_phys = matches!(offense, OffenseProfile::Melee | OffenseProfile::Zeal)
        && (matches!(mode, SearchMode::Leveling | SearchMode::LevelingRes) || c.min_dps > 0);
    let wep_prune_stats = |it: &ItemSpec| {
        let mut s = it.stats().for_mode(c);
        if fold_wep_phys {
            s.flat_phys_2x += it.wep_phys_2x;
        }
        s
    };
    let req_eq_only = respec_req_eq_flags(c);
    let weapons_1h = prune_candidates(
        weapons_1h,
        c.limit,
        false,
        c.character.eff_init_str(),
        c.character.eff_init_dex(),
        req_eq_only,
        |it| {
            (
                &it.name,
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
                &it.name,
                wep_prune_stats(it),
                item_eff_reqs(it),
                (
                    offense.weapon_anim_key(mode, c.min_dps, it.hand_weapon()),
                    single_set_sig(it),
                ),
            )
        },
    );

    let mut hands = Vec::with_capacity(weapons_1h.len() * shields.len() + weapons_2h.len() + 1);
    for w in &weapons_1h {
        for s in &shields {
            hands.push(ItemPair::from_pair(w, s, "hands"));
        }
    }
    for w2h in weapons_2h {
        hands.push(ItemPair::single_2h(w2h));
    }

    let has_kept_hand_item =
        must_keep_shield || must_keep_2h || (weapon_fixed && !weapons_1h.is_empty());
    if !require_shield && !has_kept_hand_item {
        if weapon_fixed && shield_fixed {
            if hands.is_empty() {
                hands.push(ItemPair::from_pair(
                    &ItemSpec::empty("weapon"),
                    &ItemSpec::empty("shield"),
                    "hands",
                ));
            }
        } else {
            let has_empty_dom = hands.iter().any(|h| {
                h.set_sig.is_none()
                    && offense.weapon_anim_key(mode, c.min_dps, h.first.hand_weapon()) == empty_anim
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
                    &ItemSpec::empty("weapon"),
                    &ItemSpec::empty("shield"),
                    "hands",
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
                &h.combined.name,
                wep_prune_stats(&h.combined),
                h.reqs,
                (
                    offense.weapon_anim_key(mode, c.min_dps, h.first.hand_weapon()),
                    h.set_sig.clone(),
                ),
            )
        },
    )
}

pub(crate) fn normalize_set_items(
    items: &[ItemSpec],
    allow_mf: bool,
    require_shield: bool,
    require_melee: bool,
    is_slot_fixed: impl Fn(&str) -> bool,
) -> Vec<ItemSpec> {
    let excluded = |it: &ItemSpec| {
        (!allow_mf && it.mf != 0)
            || (require_shield && it.slot == "weapon2h")
            || (require_melee
                && matches!(it.slot.as_str(), "weapon" | "weapon2h")
                && !it.hand_weapon().can_zeal)
    };
    let mut group_seen: HashMap<i32, HashSet<i32>> = HashMap::new();
    for (idx, it) in items.iter().enumerate() {
        if excluded(it) || it.set_group == 0 {
            continue;
        }
        let eid = if it.set_item_id != 0 {
            it.set_item_id
        } else {
            -(idx as i32 + 1)
        };
        group_seen.entry(it.set_group).or_default().insert(eid);
    }

    let mut active_groups: HashSet<i32> = HashSet::new();
    for it in items {
        if excluded(it) || it.set_group == 0 {
            continue;
        }
        let max_pcs = group_seen.get(&it.set_group).map_or(0, |s| s.len() as i32);
        if max_pcs >= 2
            && it
                .set_bonuses
                .iter()
                .chain(it.global_set_bonuses.iter())
                .any(|(req, b)| *req >= 2 && *req <= max_pcs && b.stats() != Stats::default())
        {
            active_groups.insert(it.set_group);
        }
    }

    let mut out = Vec::with_capacity(items.len());
    for (idx, it) in items.iter().enumerate() {
        let mut cloned = it.clone();
        let was_set = cloned.set_group != 0;
        if was_set {
            if !active_groups.contains(&cloned.set_group) {
                cloned.set_group = 0;
                cloned.set_item_id = 0;
                cloned.set_bonuses.clear();
                cloned.global_set_bonuses.clear();
            } else {
                if cloned.set_item_id == 0 {
                    cloned.set_item_id = -(idx as i32 + 1);
                }
                let max_pcs = group_seen
                    .get(&cloned.set_group)
                    .map_or(0, |s| s.len() as i32);
                cloned
                    .set_bonuses
                    .retain(|(req, b)| *req >= 2 && *req <= max_pcs && b.stats() != Stats::default());
                cloned
                    .global_set_bonuses
                    .retain(|(req, b)| *req >= 2 && *req <= max_pcs && b.stats() != Stats::default());
            }
        }
        if !is_slot_fixed(&cloned.slot)
            && was_set
            && cloned.set_group == 0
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
        let mut group_to_idx: HashMap<i32, usize> = HashMap::new();
        let mut bonuses: Vec<Stats> = Vec::new();
        let mut overflow_groups: HashMap<i32, Stats> = HashMap::new();

        let mut register = |it: &ItemSpec| {
            if it.set_group == 0 || it.global_set_bonuses.is_empty() {
                return;
            }
            let max_b = it.max_possible_global_set_bonus_stats();
            if max_b == Stats::default() {
                return;
            }
            if let Some(&idx) = group_to_idx.get(&it.set_group) {
                bonuses[idx] = bonuses[idx].max_each(max_b);
            } else if let Some(prev) = overflow_groups.get_mut(&it.set_group) {
                *prev = prev.max_each(max_b);
            } else if bonuses.len() < 64 {
                let idx = bonuses.len();
                group_to_idx.insert(it.set_group, idx);
                bonuses.push(max_b);
            } else {
                overflow_groups.insert(it.set_group, max_b);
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
            if it.set_group == 0 {
                0
            } else {
                group_to_idx
                    .get(&it.set_group)
                    .map_or(0, |&idx| 1u64 << idx)
            }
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
    fn ub_for_mask(&self, mut mask: u64) -> Stats {
        let mut acc = self.overflow_ub;
        while mask != 0 {
            let b = mask.trailing_zeros() as usize;
            acc = acc.add(self.bonuses[b]);
            mask &= mask - 1;
        }
        acc
    }
}

const INTERRUPT_CHECK_MASK: u64 = 0x7FF;
const LEAF_INTERRUPT_CHECK_MASK: usize = 0x3F;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SearchError {
    InvalidConstraints(String),
    Interrupted,
}

struct SearchPool<'a> {
    hands: &'a [ItemPair],
    groups: &'a [Vec<ItemSpec>],
    ring_pairs: &'a [ItemPair],
    suf: &'a [Stats],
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
    groups: &'a [Vec<ItemSpec>],
    ring_pairs: &'a [ItemPair],
    suf: &'a [Stats],
    suf_max_reqs: &'a [(i32, i32)],
    min_non_hand_block: i32,
    global_sets: &'a GlobalSetBounds,
    has_overflow_set_ub: bool,
    ch: Stats,
    charm_solver: CharmSolver<'a>,
    c: ResolvedConstraints<'a>,
    chosen_hand: usize,
    chosen_slots: Vec<usize>,
    evals: usize,
    visits: u64,
    interrupted: bool,
    should_stop: Option<&'b mut (dyn FnMut() -> bool + 's)>,
    top_results: TopResults,
}

impl<'a, 'b, 's> SearchState<'a, 'b, 's> {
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
    ) -> bool {
        self.top_results.kth_cutoff().is_some_and(|cutoff| {
            self.c.mode.score_upper_bound(
                ub_ch,
                hand,
                self.max_hand_ub_dps,
                caps,
                max_inv_vit,
                &self.c,
            ) < cutoff
        })
    }

    #[inline]
    fn can_prune_ub(
        &self,
        ub: Stats,
        reqs: (i32, i32),
        max_reqs: (i32, i32),
        hand: Option<(HandWeapon, i32, bool)>,
    ) -> bool {
        if ub.fcr < self.c.min_fcr
            || (self.c.require_cbf && ub.cbf <= 0)
            || ub.ias < self.c.min_ias
            || ub.cb < self.c.min_cb
            || (ub.life_leech + ub.ctc_lifetap_pct.clamp(0, 100) / 2) < self.c.min_ll
            || ub.pdr_pct.min(HARD_MAX_PDR_PCT) < self.c.min_pdr
        {
            return true;
        }
        let ub_ch = ub.add(self.ch);
        if ub_ch.fhr < self.c.min_fhr
            || ub_ch.fr < self.c.min_fr
            || ub_ch.lr < self.c.min_lr
            || ub_ch.cr < self.c.min_cr
            || ub_ch.pr < self.c.min_pr
            || ub_ch.frw < self.c.min_frw
            || ub_ch.mf < self.c.min_mf
        {
            return true;
        }
        let caps_ub = res_caps(ub, &self.c);
        if caps_ub.0 < self.c.min_fr
            || caps_ub.1 < self.c.min_lr
            || caps_ub.2 < self.c.min_cr
            || caps_ub.3 < self.c.min_pr
        {
            return true;
        }
        let mut ub_ch_score = ub_ch;
        let mut max_inv_vit = 0i32;
        if self.c.character.is_respec() {
            let min_inv_str = (reqs.0 - ub_ch.str_bonus).max(0);
            let mut min_inv_dex = (reqs.1 - ub_ch.dex_bonus).max(0);
            if self.c.min_block > 0 {
                let (hs_base, def_base) = (
                    self.c.skills.holy_shield_base_lvl(),
                    self.c.skills.defiance_base_lvl(),
                );
                let hs_bonus_ub = ub_ch.total_skills()
                    + ub_ch.def_skill
                    + if self.c.class == CharClass::Paladin {
                        ub_ch.action_skill_bonus
                    } else {
                        0
                    };
                let (_, _, hs_block_ub) =
                    compute_holy_shield(self.c.class, true, hs_base, def_base, hs_bonus_ub);
                let shield_block_ub =
                    (ub_ch.block_pct + self.c.class.class_block_bonus() + hs_block_ub).max(0);
                let Some(min_tdex_ub) = min_dex_for_block(
                    self.c.min_block,
                    shield_block_ub,
                    self.c.character.char_level,
                ) else {
                    return true;
                };
                min_inv_dex = min_inv_dex.max((min_tdex_ub - ub_ch.dex_bonus).max(0));
            }
            if min_inv_str + min_inv_dex > self.c.character.respec_stat_budget {
                return true;
            }
            max_inv_vit = self.c.character.respec_stat_budget - min_inv_str - min_inv_dex;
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
                    let (_, _, hs_block_min) =
                        compute_holy_shield(self.c.class, true, hs_base, def_base, 0);
                    let shield_block_min = (shield_block_pct
                        + self.min_non_hand_block
                        + self.c.class.class_block_bonus()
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
                    + if self.c.class == CharClass::Paladin {
                        ub_ch.action_skill_bonus
                    } else {
                        0
                    };
                let (_, _, hs_block_ub) =
                    compute_holy_shield(self.c.class, true, hs_base, def_base, hs_bonus_ub);
                let shield_block_ub =
                    (ub_ch.block_pct + self.c.class.class_block_bonus() + hs_block_ub).max(0);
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
            let min_dps_f = self.c.min_dps as f64 - 1e-6;
            if self.c.offense.uses_dps_tables(&self.c) {
                if let Some(hw) = hw_opt
                    && self.c.offense.compute_eff_dps(hw, ub_ch_score, &self.c) < min_dps_f
                {
                    return true;
                }
            } else if self.c.offense.uses_caster_dps(&self.c) {
                if self.c.offense.compute_caster_dps(ub_ch_score, &self.c) < min_dps_f {
                    return true;
                }
            } else {
                return true;
            }
        }
        self.can_prune_by_score(ub_ch_score, hw_opt, caps_ub, max_inv_vit)
    }

    fn eval_ring_pairs(&mut self, cur: DfsNode) {
        let offense = self.c.offense;
        let mode = self.c.mode;
        let hand = &self.hands[self.chosen_hand];
        let hw = hand.first.hand_weapon();
        let has_shield = hand.second.slot == "shield" && hand.second.name != "(empty)";
        let hand_ctx = Some((hw, hand.second.block_pct, has_shield));
        for rp_idx in 0..self.ring_pairs.len() {
            if self.check_interrupted() {
                return;
            }
            let rp = &self.ring_pairs[rp_idx];
            let (rp_one, rp_two) = self.global_sets.ring_pair_masks[rp_idx];
            let leaf_possible_g = cur.g_two | rp_two | (cur.g_one & rp_one);
            let leaf_ub = cur
                .acc
                .add(rp.max_stats)
                .add(self.global_sets.ub_for_mask(leaf_possible_g));
            let ub_reqs = merge_reqs(cur.reqs, rp.reqs);
            let ub_max_reqs = merge_reqs(cur.max_reqs, rp.max_reqs);
            if self.can_prune_ub(leaf_ub, ub_reqs, ub_max_reqs, hand_ctx) {
                continue;
            }

            let leaf_has_set = cur.has_set || rp.set_sig.is_some();
            let rp_max_stats = rp.max_stats;
            let rp_all_skills = rp.combined.all_skills;
            let (items_ref_opt, gear, leaf, all_sk_non_wep, (final_req_str, final_req_dex)) =
                if leaf_has_set {
                    let items_ref = leaf_items_ref(hand, self.groups, &self.chosen_slots, rp);
                    let (gear, all_sk_non_wep, reqs_exact) =
                        compute_effective_gear_stats_and_reqs(&items_ref);
                    let leaf = Stats {
                        fr: gear.fr + self.c.character.base_ele_res(),
                        lr: gear.lr + self.c.character.base_ele_res(),
                        cr: gear.cr + self.c.character.base_ele_res(),
                        pr: gear.pr + self.c.character.base_hell_res,
                        str_bonus: gear.str_bonus + self.c.character.eff_init_str(),
                        dex_bonus: gear.dex_bonus + self.c.character.eff_init_dex(),
                        ..gear
                    };
                    (Some(items_ref), gear, leaf, all_sk_non_wep, reqs_exact)
                } else {
                    // With no set pieces anywhere on the leaf, `cur.acc.add(rp.max_stats)` is exact.
                    let leaf = cur.acc.add(rp_max_stats);
                    let gear = Stats {
                        fr: leaf.fr - self.c.character.base_ele_res(),
                        lr: leaf.lr - self.c.character.base_ele_res(),
                        cr: leaf.cr - self.c.character.base_ele_res(),
                        pr: leaf.pr - self.c.character.base_hell_res,
                        str_bonus: leaf.str_bonus - self.c.character.eff_init_str(),
                        dex_bonus: leaf.dex_bonus - self.c.character.eff_init_dex(),
                        ..leaf
                    };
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
                    leaf,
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
                mode.min_charm_main_needed(leaf, self.ch, cut.primary, &self.c)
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
                &self.c,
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
                    let base_inv_str = (final_req_str - leaf.str_bonus).max(0);
                    let base_inv_dex = (final_req_dex.max(block_dex_target) - leaf.dex_bonus).max(0);
                    let over = base_inv_str + base_inv_dex - self.c.character.respec_stat_budget;
                    let max_c_str = self.ch.str_bonus.min(base_inv_str);
                    let max_c_dex = self.ch.dex_bonus.min(base_inv_dex);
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
                                    &self.c,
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
                        &self.c,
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
                || (sum.life_leech + sum.ctc_lifetap_pct.clamp(0, 100) / 2) < self.c.min_ll
                || sum.pdr_pct < self.c.min_pdr
                || sum.frw < self.c.min_frw
                || sum.mf < self.c.min_mf
            {
                continue;
            }
            if sum.fr < self.c.min_fr
                || sum.lr < self.c.min_lr
                || sum.cr < self.c.min_cr
                || sum.pr < self.c.min_pr
            {
                continue;
            }
            let mut score = score_eval_summary(&sum, &self.c);
            let items_ref = items_ref_opt
                .unwrap_or_else(|| leaf_items_ref(hand, self.groups, &self.chosen_slots, rp));
            score.locality = items_ref.iter().map(|it| item_locality_score(&it.loc)).sum();
            let min_dps_f = self.c.min_dps as f64;
            let need_dps_refine = if offense.uses_dps_tables(&self.c) {
                matches!(mode, SearchMode::Leveling | SearchMode::LevelingRes)
                    || (self.c.min_dps > 0 && sum.dps < min_dps_f)
            } else if offense.uses_caster_dps(&self.c) {
                matches!(
                    mode,
                    SearchMode::Leveling | SearchMode::LevelingRes | SearchMode::Power
                ) || (self.c.min_dps > 0 && sum.dps < min_dps_f)
            } else {
                false
            };
            if need_dps_refine {
                if self.c.min_dps > 0 && sum.dps < min_dps_f {
                    score = BuildScore::min_sentinel(score.locality);
                }
                let dps_req_dex = if !sum.hs_active && self.c.min_block > 0 {
                    eff_req_dex
                } else {
                    final_req_dex
                };
                self.charm_solver.improve_for_dps(
                    gear,
                    all_sk_non_wep,
                    hw,
                    has_shield,
                    leaf,
                    (final_req_str, dps_req_dex),
                    self.top_results.kth_cutoff().map(BuildScore::top3),
                    &mut charms_sel,
                    &mut sum,
                    &mut score,
                );
            }
            if !sum.respec_feasible
                || (self.c.min_dps > 0 && sum.dps < min_dps_f)
                || sum.block_pct < self.c.min_block
            {
                continue;
            }
            if !self.top_results.would_accept(score) {
                continue;
            }
            let res = sum.into_result(&items_ref, &charms_sel, 0);
            self.top_results.push(score, res, offense);
        }
    }

    fn dfs(&mut self, idx: usize, cur: DfsNode) {
        if self.check_interrupted() {
            return;
        }
        let possible_g = cur.g_two
            | (cur.g_one & self.global_sets.suf_one[idx])
            | self.global_sets.suf_two[idx];
        let ub = cur
            .acc
            .add(self.suf[idx])
            .add(self.global_sets.ub_for_mask(possible_g));
        let hand_opt = (idx > 0).then(|| {
            let h = &self.hands[self.chosen_hand];
            let has_shield = h.second.slot == "shield" && h.second.name != "(empty)";
            (h.first.hand_weapon(), h.second.block_pct, has_shield)
        });
        let ub_max_reqs = merge_reqs(cur.max_reqs, self.suf_max_reqs[idx]);
        if self.can_prune_ub(ub, cur.reqs, ub_max_reqs, hand_opt) {
            return;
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
        for i in 0..self.groups[g].len() {
            if self.interrupted {
                return;
            }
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
                    non_wep_all_sk: cur.non_wep_all_sk + it.all_skills,
                    has_set: cur.has_set || it.set_group != 0,
                },
            );
            self.chosen_slots.pop();
        }
    }
}

fn build_score_of_result(res: &BuildResult, c: &ResolvedConstraints<'_>) -> BuildScore {
    let item_refs: Vec<&ItemSpec> = res.items.iter().collect();
    let charm_refs: Vec<&CharmSpec> = res.charms.iter().collect();
    let (gear, all_sk_non_wep, reqs) = compute_effective_gear_stats_and_reqs(&item_refs);
    let hw = equipped_hand_weapon(&item_refs);
    let has_shield = item_refs
        .iter()
        .any(|it| it.slot == "shield" && it.name != "(empty)");
    let sum = eval_build_summary_with_reqs(gear, all_sk_non_wep, hw, has_shield, &charm_refs, reqs, c);
    let mut score = score_eval_summary(&sum, c);
    score.locality = item_refs
        .iter()
        .map(|it| item_locality_score(&it.loc))
        .sum();
    score
}

/// Compute the comparable Rust score tuple (without locality) for an evaluated `BuildResult`.
pub fn score_of_result_core(res: &BuildResult, c: &BuildConstraints) -> Result<ScoreTuple, String> {
    let rc = ResolvedConstraints::resolve(c)?;
    Ok(build_score_of_result(res, &rc).without_locality_tuple())
}

fn run_search_pass<'b, 's>(
    pool: &SearchPool<'_>,
    c: ResolvedConstraints<'_>,
    score_floor: Option<BuildScore>,
    should_stop: Option<&'b mut (dyn FnMut() -> bool + 's)>,
) -> Result<(Vec<BuildResult>, bool), SearchError> {
    let charm_solver = CharmSolver::new(pool.raw_pool, c);
    let has_cold_sunder = charm_solver.has_cold_sunder();
    let ch = charm_solver.charm_ub_stats();

    let init_acc = Stats {
        fr: c.character.base_ele_res(),
        lr: c.character.base_ele_res(),
        cr: c.character.base_ele_res(),
        pr: c.character.base_hell_res,
        str_bonus: c.character.eff_init_str(),
        dex_bonus: c.character.eff_init_dex(),
        ..Default::default()
    };

    let mut hand_order: Vec<usize> = (0..pool.hands.len()).collect();
    let max_hand_ub_dps = if c.offense.uses_dps_tables(&c) {
        let tail_ub = init_acc.add(pool.suf[1]).add(ch);
        let hand_ubs: Vec<i32> = pool
            .hands
            .iter()
            .enumerate()
            .map(|(h_idx, h)| {
                let (h_one, h_two) = pool.global_sets.hand_masks[h_idx];
                let possible_h = h_two
                    | (h_one & pool.global_sets.suf_one[1])
                    | pool.global_sets.suf_two[1];
                let mut ub_h = tail_ub
                    .add(h.max_stats)
                    .add(pool.global_sets.ub_for_mask(possible_h));
                if c.character.is_respec() {
                    let budget = c.character.respec_stat_budget;
                    let max_reqs = merge_reqs(h.max_reqs, pool.suf_max_reqs[1]);
                    ub_h.str_bonus = ub_h
                        .str_bonus
                        .max(max_reqs.0)
                        .min(ub_h.str_bonus + budget);
                    let max_block_dex = if c.min_block > 0 {
                        let has_shield =
                            h.second.slot == "shield" && h.second.name != "(empty)";
                        if has_shield {
                            let (_, _, hs_block_min) = compute_holy_shield(
                                c.class,
                                true,
                                c.skills.holy_shield_base_lvl(),
                                c.skills.defiance_base_lvl(),
                                0,
                            );
                            let shield_block_min = (h.second.block_pct
                                + pool.min_non_hand_block
                                + c.class.class_block_bonus()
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
                OffenseProfile::dps_bucket(
                    c.offense.compute_dps(h.first.hand_weapon(), ub_h, &c).0,
                )
            })
            .collect();
        if matches!(c.mode, SearchMode::Leveling | SearchMode::LevelingRes) {
            hand_order.sort_by_key(|&i| Reverse(hand_ubs[i]));
        }
        hand_ubs.into_iter().max().unwrap_or(0)
    } else {
        0
    };

    let has_overflow_set_ub = pool.global_sets.overflow_ub != Stats::default();
    let mut state = SearchState {
        hands: pool.hands,
        hand_order,
        max_hand_ub_dps,
        groups: pool.groups,
        ring_pairs: pool.ring_pairs,
        suf: pool.suf,
        suf_max_reqs: pool.suf_max_reqs,
        min_non_hand_block: pool.min_non_hand_block,
        global_sets: pool.global_sets,
        has_overflow_set_ub,
        ch,
        charm_solver,
        c,
        chosen_hand: 0,
        chosen_slots: Vec::with_capacity(pool.groups.len()),
        evals: 0,
        visits: 0,
        interrupted: false,
        should_stop,
        top_results: TopResults::with_floor(c.limit, score_floor),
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
        return Err(SearchError::Interrupted);
    }
    let total_evals = state.evals;
    Ok((state.top_results.finish(total_evals), has_cold_sunder))
}

pub fn optimize_builds_core(
    items: &[ItemSpec],
    charms: &[CharmSpec],
    c: &BuildConstraints,
) -> Result<Vec<BuildResult>, String> {
    optimize_builds_with_baseline(items, charms, c, None)
}

pub fn optimize_builds_with_baseline(
    items: &[ItemSpec],
    charms: &[CharmSpec],
    c: &BuildConstraints,
    baseline: Option<&BuildResult>,
) -> Result<Vec<BuildResult>, String> {
    optimize_builds_with_baseline_interruptible(items, charms, c, baseline, None).map_err(|err| {
        match err {
            SearchError::InvalidConstraints(msg) => msg,
            SearchError::Interrupted => "search interrupted".to_string(),
        }
    })
}

pub(crate) fn optimize_builds_with_baseline_interruptible<'s>(
    items: &[ItemSpec],
    charms: &[CharmSpec],
    c: &BuildConstraints,
    baseline: Option<&BuildResult>,
    mut should_stop: Option<&mut (dyn FnMut() -> bool + 's)>,
) -> Result<Vec<BuildResult>, SearchError> {
    let rc = ResolvedConstraints::resolve(c).map_err(SearchError::InvalidConstraints)?;
    let class = rc.class;
    let offense = rc.offense;
    let mode = rc.mode;

    let valid_item = |i: &ItemSpec| rc.allow_mf || i.mf == 0;
    let norm_items = normalize_set_items(
        items,
        rc.allow_mf,
        offense.requires_shield(),
        offense.requires_melee() && !rc.is_weapon_fixed(),
        |slot| rc.is_slot_fixed(slot),
    );

    let hands = build_hands(&norm_items, &valid_item, &rc);

    let mut groups: Vec<Vec<ItemSpec>> = Vec::with_capacity(SINGLE_SLOTS.len());
    for slot in SINGLE_SLOTS {
        let mut slot_items: Vec<ItemSpec> = norm_items
            .iter()
            .filter(|i| i.slot == slot && valid_item(i))
            .cloned()
            .collect();
        let need_empty = if rc.is_slot_fixed(slot) {
            slot_items.is_empty()
        } else {
            empty_dominators(&slot_items, &rc) == 0
        };
        if need_empty {
            slot_items.push(ItemSpec::empty(slot));
        }
        slot_items.sort_by_key(|it| {
            let max_s = it.max_total_stats();
            Reverse(item_sort_key(
                mode,
                offense,
                &max_s.for_mode(&rc),
                item_locality_score(&it.loc),
                max_s.defense,
            ))
        });
        groups.push(prune_slot_items(slot_items, false, &rc));
    }

    let mut rngs: Vec<ItemSpec> = norm_items
        .iter()
        .filter(|i| i.slot == "ring" && valid_item(i))
        .cloned()
        .collect();
    let empty_rings_needed = if rc.is_slot_fixed("ring") {
        2usize.saturating_sub(rngs.len())
    } else {
        2usize.saturating_sub(empty_dominators(&rngs, &rc))
    };
    for _ in 0..empty_rings_needed {
        rngs.push(ItemSpec::empty("ring"));
    }
    rngs.sort_by_key(|it| {
        let max_s = it.max_total_stats();
        Reverse(item_sort_key(
            mode,
            offense,
            &max_s.for_mode(&rc),
            item_locality_score(&it.loc),
            max_s.defense,
        ))
    });
    let rngs = prune_slot_items(rngs, true, &rc);

    let mut all_pairs: Vec<ItemPair> = Vec::with_capacity(rngs.len() * rngs.len() / 2);
    for i in 0..rngs.len() {
        for j in (i + 1)..rngs.len() {
            all_pairs.push(ItemPair::from_pair(&rngs[i], &rngs[j], "rings"));
        }
    }
    all_pairs.sort_by_key(|rp| {
        Reverse(item_sort_key(
            mode,
            offense,
            &rp.max_stats.for_mode(&rc),
            rp.locality,
            rp.max_stats.defense,
        ))
    });
    let mut ring_pairs: Vec<ItemPair> = Vec::with_capacity(all_pairs.len());
    let mut seen_rp: HashMap<RingPairDedupKey, RingPairNames> = HashMap::new();
    for rp in all_pairs {
        let comb_stats = rp.combined.stats().for_mode(&rc);
        let name_pair = if rp.first.name <= rp.second.name {
            (rp.first.name.clone(), rp.second.name.clone())
        } else {
            (rp.second.name.clone(), rp.first.name.clone())
        };
        let names = seen_rp
            .entry((comb_stats, rp.reqs.0, rp.reqs.1, rp.set_sig.clone()))
            .or_default();
        if names.contains(&name_pair) || (rc.limit > 0 && names.len() >= rc.limit) {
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
        .map(|rp| rp.combined.block_pct)
        .min()
        .unwrap_or(0)
        .min(0);
    for k in (0..groups.len()).rev() {
        let slot_max = groups[k]
            .iter()
            .fold(Stats::default(), |acc, it| acc.max_each(it.max_total_stats()));
        let slot_max_reqs = groups[k]
            .iter()
            .fold((0, 0), |acc, it| merge_reqs(acc, item_max_eff_reqs(it)));
        let slot_min_block = groups[k]
            .iter()
            .map(|it| it.block_pct)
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
            (rc.allow_mf || ch.mf == 0)
                && (!class.excludes_light_skill_charms() || ch.light_skills == 0)
        })
        .collect();
    let pool = SearchPool {
        hands: &hands,
        groups: &groups,
        ring_pairs: &ring_pairs,
        suf: &suf,
        suf_max_reqs: &suf_max_reqs,
        min_non_hand_block,
        global_sets: &global_sets,
        raw_pool: &raw_pool,
    };
    let strict_floor = baseline
        .filter(|b| {
            b.cr >= rc.min_cr
                && b.block_pct >= rc.min_block
                && (rc.min_dps <= 0 || b.dps >= rc.min_dps as f64)
        })
        .map(|b| build_score_of_result(b, &rc));
    let (results, has_cold_sunder) = run_search_pass(
        &pool,
        rc,
        strict_floor,
        should_stop.as_mut().map(|f| &mut **f),
    )?;
    if results.is_empty()
        && strict_floor.is_none()
        && has_cold_sunder
        && rc.min_cr > RELAXED_MIN_CR
    {
        let mut relaxed = c.clone();
        relaxed.min_cr = RELAXED_MIN_CR;
        let relaxed_rc = rc.with_raw(&relaxed);
        let relaxed_floor = baseline.map(|b| build_score_of_result(b, &relaxed_rc));
        return Ok(run_search_pass(
            &pool,
            relaxed_rc,
            relaxed_floor,
            should_stop.as_mut().map(|f| &mut **f),
        )?
        .0);
    }
    Ok(results)
}

/// Compute the Rust build score tuple (excluding locality) for a `BuildResult`.
#[cfg(feature = "python")]
#[pyfunction]
pub fn score_of_result(res: &BuildResult, constraints: &BuildConstraints) -> PyResult<ScoreTuple> {
    score_of_result_core(res, constraints).map_err(PyValueError::new_err)
}

/// Find top-ranked builds satisfying `constraints` using branch-and-bound DFS in Rust.
#[cfg(feature = "python")]
#[pyfunction]
#[pyo3(signature = (items, charms, constraints, baseline = None))]
pub fn optimize_builds(
    py: Python<'_>,
    items: Vec<ItemSpec>,
    charms: Vec<CharmSpec>,
    constraints: BuildConstraints,
    baseline: Option<BuildResult>,
) -> PyResult<Vec<BuildResult>> {
    let mut signal_err: Option<PyErr> = None;
    let res = py.allow_threads(|| {
        let mut check_signals = || {
            Python::with_gil(|py| match py.check_signals() {
                Ok(()) => false,
                Err(err) => {
                    signal_err = Some(err);
                    true
                }
            })
        };
        optimize_builds_with_baseline_interruptible(
            &items,
            &charms,
            &constraints,
            baseline.as_ref(),
            Some(&mut check_signals),
        )
    });
    match res {
        Ok(builds) => Ok(builds),
        Err(SearchError::InvalidConstraints(msg)) => Err(PyValueError::new_err(msg)),
        Err(SearchError::Interrupted) => Err(signal_err.unwrap_or_else(|| {
            pyo3::exceptions::PyKeyboardInterrupt::new_err("search interrupted")
        })),
    }
}

#[cfg(test)]
#[path = "search_tests.rs"]
mod tests;
