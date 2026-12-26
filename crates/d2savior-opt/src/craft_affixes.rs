//! D2R crafting affix pools, exact hit-probability math, and candidate `ItemSpec` synthesis.

use std::collections::{BTreeMap, HashMap};

use d2savior_core::enums::StatId;
use d2savior_core::models::{ItemTypeInfo, MagicAffixInfo, SetBonusMod};
use d2savior_core::property_list::ParsedProperty;
use d2savior_core::resolver::GameDataResolver;
use engine::{ItemSpec, Stats};

use crate::craft_recipes::{CraftRecipe, CraftSlot, CraftThresholds};
use crate::extract_props::{ExtractionContext, ItemSpecMeta, PropAcc, apply_props_to_acc};
use crate::skill_tables::SkillFormulas;

/// Compute D2R affix level (`alvl`) from item level (`ilvl`), base quality level (`qlvl`),
/// and base `magic_lvl`.
#[must_use]
pub fn compute_alvl(ilvl: i32, qlvl: i32, magic_lvl: i32) -> i32 {
    let ilvl = ilvl.clamp(1, 99);
    let eff = ilvl.max(qlvl);
    if magic_lvl > 0 {
        (eff + magic_lvl).min(99)
    } else if eff < 99 - qlvl / 2 {
        (eff - qlvl / 2).max(1)
    } else {
        (2 * eff - 99).min(99)
    }
}

/// Distribution of `(crafted_ilvl, weight)` for a crafter of level `crafter_level` and a
/// base gambler of level `gambler_level`.
///
/// - Normal mode: bases are gambled at `gambler_level` (`base_ilvl` uniform in
///   `[gambler_level - 5, gambler_level + 4]` clamped to `1..=99`), giving
///   `crafted_ilvl = floor(crafter_level / 2) + floor(base_ilvl / 2)`.
/// - Theoretical mode: assumes optimal dropped base `base_ilvl = 99` while keeping `crafter_level`.
#[must_use]
pub fn crafted_ilvl_distribution(
    crafter_level: i32,
    gambler_level: i32,
    theoretical: bool,
) -> Vec<(i32, f64)> {
    let crafter_level = crafter_level.clamp(1, 99);
    let gambler_level = gambler_level.clamp(1, 99);
    if theoretical {
        let cilvl = (crafter_level / 2 + 99 / 2).clamp(1, 99);
        return vec![(cilvl, 1.0)];
    }
    let mut counts: BTreeMap<i32, usize> = BTreeMap::new();
    for delta in -5..=4 {
        let base_ilvl = (gambler_level + delta).clamp(1, 99);
        let cilvl = (crafter_level / 2 + base_ilvl / 2).clamp(1, 99);
        *counts.entry(cilvl).or_insert(0) += 1;
    }
    counts
        .into_iter()
        .map(|(ilvl, c)| (ilvl, c as f64 / 10.0))
        .collect()
}

/// D2R crafted item random-affix count distribution `(num_affixes, prob)` for `crafted_ilvl`.
#[must_use]
pub fn affix_count_dist(crafted_ilvl: i32) -> &'static [(usize, f64)] {
    if crafted_ilvl >= 71 {
        &[(4, 1.0)]
    } else if crafted_ilvl >= 51 {
        &[(3, 0.8), (4, 0.2)]
    } else if crafted_ilvl >= 31 {
        &[(2, 0.6), (3, 0.2), (4, 0.2)]
    } else {
        &[(1, 0.4), (2, 0.2), (3, 0.2), (4, 0.2)]
    }
}

/// D2R `(num_prefixes, num_suffixes, prob)` split for `k` random affixes (each flip 50/50,
/// capped at 3 prefixes and 3 suffixes).
#[must_use]
pub fn prefix_suffix_split(k: usize) -> &'static [(usize, usize, f64)] {
    match k {
        1 => &[(1, 0, 0.5), (0, 1, 0.5)],
        2 => &[(2, 0, 0.25), (1, 1, 0.5), (0, 2, 0.25)],
        3 => &[(3, 0, 0.125), (2, 1, 0.375), (1, 2, 0.375), (0, 3, 0.125)],
        4 => &[(3, 1, 0.3125), (2, 2, 0.375), (1, 3, 0.3125)],
        _ => &[(0, 0, 1.0)],
    }
}

/// Required per-roll probability `p_min` to achieve at least `confidence` (in `0..1`) within `rolls`.
#[must_use]
pub fn required_prob_per_roll(rolls: usize, confidence: f64) -> f64 {
    let n = rolls.max(1) as f64;
    let c = confidence.clamp(0.001, 0.9999);
    1.0 - (1.0 - c).powf(1.0 / n)
}

/// Probability of hitting at least once in `rolls` attempts given per-roll probability `p`.
#[must_use]
pub fn hit_chance_in_rolls(p: f64, rolls: usize) -> f64 {
    let p = p.clamp(0.0, 1.0);
    1.0 - (1.0 - p).powf(rolls as f64)
}

/// D2R crafted item required level given base `levelreq`, highest random affix `levelreq`,
/// and number of random affixes `k`.
#[must_use]
pub fn crafted_req_level(base_levelreq: i32, max_affix_levelreq: i32, k: usize) -> i32 {
    let base = base_levelreq.max(max_affix_levelreq);
    (base + 10 + 3 * (k as i32)).min(98)
}

/// Check whether `affix` can spawn on a rare/crafted item of base `base_item` at `alvl`.
#[must_use]
pub fn affix_matches_base(
    affix: &MagicAffixInfo,
    base_item: &ItemTypeInfo,
    alvl: i32,
    resolver: &GameDataResolver<'_>,
) -> bool {
    if affix.version < 1 || !affix.spawnable || !affix.rare || affix.frequency <= 0 {
        return false;
    }
    if affix.level > alvl || (affix.maxlevel > 0 && alvl > affix.maxlevel) {
        return false;
    }
    let ic1 = base_item.item_class.as_str();
    let ic2 = base_item.item_class2.as_str();
    let matches_type = |t: &str| -> bool {
        (!ic1.is_empty() && (ic1.eq_ignore_ascii_case(t) || resolver.is_descendant(ic1, t)))
            || (!ic2.is_empty() && (ic2.eq_ignore_ascii_case(t) || resolver.is_descendant(ic2, t)))
    };
    if !affix.itypes.iter().any(|t| matches_type(t)) {
        return false;
    }
    if affix.etypes.iter().any(|t| matches_type(t)) {
        return false;
    }
    true
}

/// Precomputed affix pool for one side (prefixes or suffixes) at a specific `alvl`.
#[derive(Debug, Clone)]
pub struct SidePool<'a> {
    pub affixes: Vec<&'a MagicAffixInfo>,
    pub group_weights: HashMap<i32, f64>,
    pub total_weight: f64,
    pub avg_group_weight: f64,
}

impl<'a> SidePool<'a> {
    #[must_use]
    pub fn build(
        all_affixes: &'a HashMap<u16, MagicAffixInfo>,
        base_item: &ItemTypeInfo,
        alvl: i32,
        resolver: &GameDataResolver<'_>,
    ) -> Self {
        let mut affixes: Vec<&'a MagicAffixInfo> = all_affixes
            .values()
            .filter(|a| affix_matches_base(a, base_item, alvl, resolver))
            .collect();
        affixes.sort_by_key(|a| a.affix_id);
        let mut group_weights: HashMap<i32, f64> = HashMap::new();
        let mut total_weight = 0.0;
        for a in &affixes {
            let w = f64::from(a.frequency);
            *group_weights.entry(a.group).or_insert(0.0) += w;
            total_weight += w;
        }
        let avg_group_weight = if group_weights.is_empty() {
            0.0
        } else {
            total_weight / group_weights.len() as f64
        };
        Self {
            affixes,
            group_weights,
            total_weight,
            avg_group_weight,
        }
    }

    /// Probability of hitting all `targets` (distinct `(group, qualifying_weight)` pairs)
    /// in `n_draws` (`0..=3`) draws without replacement by group.
    #[must_use]
    pub fn prob_hit_targets(&self, targets: &[(i32, f64)], n_draws: usize) -> f64 {
        let k = targets.len();
        if k == 0 {
            return 1.0;
        }
        if n_draws < k || self.total_weight <= 0.0 {
            return 0.0;
        }
        let w = self.total_weight;
        match k {
            1 => {
                let (g1, q1) = targets[0];
                if q1 <= 0.0 {
                    return 0.0;
                }
                match n_draws {
                    1 => (q1 / w).min(1.0),
                    2 => {
                        let p1 = q1 / w;
                        let mut p2 = 0.0;
                        for (&gh, &wh) in &self.group_weights {
                            if gh == g1 {
                                continue;
                            }
                            let rem = w - wh;
                            if rem > 0.0 {
                                p2 += (wh / w) * (q1 / rem);
                            }
                        }
                        (p1 + p2).min(1.0)
                    }
                    3 => {
                        let p1 = q1 / w;
                        let mut p2 = 0.0;
                        let mut p3 = 0.0;
                        for (&gh1, &wh1) in &self.group_weights {
                            if gh1 == g1 {
                                continue;
                            }
                            let rem1 = w - wh1;
                            if rem1 <= 0.0 {
                                continue;
                            }
                            let prob1 = wh1 / w;
                            p2 += prob1 * (q1 / rem1);
                            for (&gh2, &wh2) in &self.group_weights {
                                if gh2 == g1 || gh2 == gh1 {
                                    continue;
                                }
                                let rem2 = rem1 - wh2;
                                if rem2 > 0.0 {
                                    p3 += prob1 * (wh2 / rem1) * (q1 / rem2);
                                }
                            }
                        }
                        (p1 + p2 + p3).min(1.0)
                    }
                    _ => 0.0,
                }
            }
            2 => {
                let (g1, q1) = targets[0];
                let (g2, q2) = targets[1];
                if q1 <= 0.0 || q2 <= 0.0 || g1 == g2 {
                    return 0.0;
                }
                let big_g1 = self.group_weights.get(&g1).copied().unwrap_or(q1);
                let big_g2 = self.group_weights.get(&g2).copied().unwrap_or(q2);
                let p_12 = if w > big_g1 {
                    (q1 / w) * (q2 / (w - big_g1))
                } else {
                    0.0
                };
                let p_21 = if w > big_g2 {
                    (q2 / w) * (q1 / (w - big_g2))
                } else {
                    0.0
                };
                if n_draws == 2 {
                    return (p_12 + p_21).min(1.0);
                }
                // n_draws == 3: exact sum over all 6 orderings of (g1, g2, other).
                let mut total = p_12 + p_21;
                for (&gh, &wh) in &self.group_weights {
                    if gh == g1 || gh == g2 || wh <= 0.0 {
                        continue;
                    }
                    // (g1, gh, g2)
                    let rem1_g1 = w - big_g1;
                    let rem2_g1 = rem1_g1 - wh;
                    if rem1_g1 > 0.0 && rem2_g1 > 0.0 {
                        total += (q1 / w) * (wh / rem1_g1) * (q2 / rem2_g1);
                    }
                    // (g2, gh, g1)
                    let rem1_g2 = w - big_g2;
                    let rem2_g2 = rem1_g2 - wh;
                    if rem1_g2 > 0.0 && rem2_g2 > 0.0 {
                        total += (q2 / w) * (wh / rem1_g2) * (q1 / rem2_g2);
                    }
                    // (gh, g1, g2) and (gh, g2, g1)
                    let rem1_gh = w - wh;
                    if rem1_gh > 0.0 {
                        let rem2_gh1 = rem1_gh - big_g1;
                        if rem2_gh1 > 0.0 {
                            total += (wh / w) * (q1 / rem1_gh) * (q2 / rem2_gh1);
                        }
                        let rem2_gh2 = rem1_gh - big_g2;
                        if rem2_gh2 > 0.0 {
                            total += (wh / w) * (q2 / rem1_gh) * (q1 / rem2_gh2);
                        }
                    }
                }
                total.min(1.0)
            }
            3 => {
                if n_draws < 3 {
                    return 0.0;
                }
                let perms = [
                    [0, 1, 2],
                    [0, 2, 1],
                    [1, 0, 2],
                    [1, 2, 0],
                    [2, 0, 1],
                    [2, 1, 0],
                ];
                let mut total = 0.0;
                for [a, b, c] in perms {
                    let (ga, qa) = targets[a];
                    let (gb, qb) = targets[b];
                    let (gc, qc) = targets[c];
                    if ga == gb || ga == gc || gb == gc || qa <= 0.0 || qb <= 0.0 || qc <= 0.0 {
                        return 0.0;
                    }
                    let big_a = self.group_weights.get(&ga).copied().unwrap_or(qa);
                    let big_b = self.group_weights.get(&gb).copied().unwrap_or(qb);
                    if w > big_a && w > big_a + big_b {
                        total += (qa / w) * (qb / (w - big_a)) * (qc / (w - big_a - big_b));
                    }
                }
                total.min(1.0)
            }
            _ => 0.0,
        }
    }

    /// Convert into owned group weights for intersection probability evaluation.
    #[must_use]
    pub fn to_weights(&self) -> SidePoolWeights {
        SidePoolWeights {
            group_weights: self.group_weights.clone(),
            total_weight: self.total_weight,
            avg_group_weight: self.avg_group_weight,
        }
    }
}

/// Owned affix-group weights for one side (prefixes or suffixes) at a specific `alvl`.
#[derive(Debug, Clone)]
pub struct SidePoolWeights {
    pub group_weights: HashMap<i32, f64>,
    pub total_weight: f64,
    pub avg_group_weight: f64,
}

impl SidePoolWeights {
    #[must_use]
    pub fn prob_hit_targets(&self, targets: &[(i32, f64)], n_draws: usize) -> f64 {
        let pool = SidePool {
            affixes: Vec::new(),
            group_weights: self.group_weights.clone(),
            total_weight: self.total_weight,
            avg_group_weight: self.avg_group_weight,
        };
        pool.prob_hit_targets(targets, n_draws)
    }
}

/// Owned affix-pool distribution for a single crafted base item (used for exact pairwise
/// event intersections in inclusion-exclusion union probability).
#[derive(Debug, Clone)]
pub struct BaseCraftPool {
    pub base_code: String,
    pub base_levelreq: i32,
    pub char_level: i32,
    pub ilvl_pools: Vec<(i32, f64, SidePoolWeights, SidePoolWeights)>,
}

/// Exact stat + requirement-reduction signature for affix dominance and deduplication.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AffixSig {
    pub stats: Stats,
    /// Negative percentage requirement modifier (e.g. `-20`, `-30` for `-Req%`).
    pub req_pct: i32,
}

impl AffixSig {
    #[must_use]
    pub fn is_zero(&self) -> bool {
        self.stats == Stats::default() && self.req_pct == 0
    }

    #[must_use]
    pub fn dominates(&self, other: &Self) -> bool {
        self.stats.dominates(other.stats) && self.req_pct <= other.req_pct
    }
}

/// A single random affix option (representing "this affix tier or better" in its group).
#[derive(Debug, Clone)]
pub struct AffixTargetOption {
    pub is_suffix: bool,
    pub group: i32,
    pub min_levelreq: i32,
    pub label: String,
    pub props: Vec<ParsedProperty>,
    pub stats_sig: AffixSig,
    /// Per-`crafted_ilvl` qualifying weight in the pool (for rolling this stat or better).
    pub qual_weight_by_ilvl: Vec<(i32, f64)>,
    /// Standalone per-roll probability across the `crafted_ilvl` distribution.
    pub standalone_prob: f64,
}

/// Single prefix or suffix target inside a [`CraftEvent`].
#[derive(Debug, Clone)]
pub struct CraftEventTarget {
    pub group: i32,
    pub min_levelreq: i32,
    pub stats_sig: AffixSig,
    pub qual_weight_by_ilvl: Vec<(i32, f64)>,
}

/// Exact craft roll event (fixed-mod minimums + prefix/suffix targets) for a [`CraftCandidate`],
/// used for analytical inclusion-exclusion union probability across multiple winning candidates.
#[derive(Debug, Clone, Default)]
pub struct CraftEvent {
    pub fixed_mins: Vec<i32>,
    pub prefixes: Vec<CraftEventTarget>,
    pub suffixes: Vec<CraftEventTarget>,
}

/// A concrete synthesized crafted item candidate ready for optimizer evaluation.
#[derive(Debug, Clone)]
pub struct CraftCandidate {
    pub recipe_name: &'static str,
    pub base_name: String,
    pub base_code: String,
    pub slot: &'static str,
    /// Human-readable description of the target mods (e.g. `"≥8% FCR + +2 Cold Skills + ≥20% FR"`).
    pub mods_label: String,
    /// Per-roll probability of hitting this roll or better.
    pub prob_per_roll: f64,
    /// Resulting item required level.
    pub req_level: i32,
    /// Exact roll event for inclusion-exclusion union probability.
    pub event: CraftEvent,
    /// Synthesized optimizer `ItemSpec`.
    pub spec: ItemSpec,
}

/// Resolve a `SetBonusMod` at a specific rolled value `val` into `ParsedProperty` entries.
fn resolve_mod_at_val(
    code: &str,
    param: &str,
    val: i32,
    resolver: &GameDataResolver<'_>,
) -> Vec<ParsedProperty> {
    let sm = SetBonusMod {
        code: code.to_owned(),
        param: param.to_owned(),
        min_val: val,
        max_val: val,
    };
    resolver.set_mod_to_properties(&sm)
}

fn format_affix_label(
    affix: &MagicAffixInfo,
    chosen_vals: &[i32],
    resolver: &GameDataResolver<'_>,
) -> String {
    let mut parts = Vec::new();
    for (m, &val) in affix.mods.iter().zip(chosen_vals.iter()) {
        if val == 0 {
            continue;
        }
        let part = match m.code.as_str() {
            "cast1" | "cast2" | "cast3" => format!("+{val}% FCR"),
            "swing1" | "swing2" | "swing3" => format!("+{val}% IAS"),
            "balance1" | "balance2" | "balance3" => format!("+{val}% FHR"),
            "move1" | "move2" | "move3" => format!("+{val}% FRW"),
            "res-all" => format!("+{val}% All Res"),
            "res-fire" => format!("+{val}% FR"),
            "res-ltng" => format!("+{val}% LR"),
            "res-cold" => format!("+{val}% CR"),
            "res-pois" => format!("+{val}% PR"),
            "hp" => format!("+{val} Life"),
            "mana" => format!("+{val} Mana"),
            "str" => format!("+{val} Str"),
            "dex" => format!("+{val} Dex"),
            "vit" => format!("+{val} Vit"),
            "enr" => format!("+{val} Energy"),
            "mag%" => format!("+{val}% MF"),
            "lifesteal" => format!("+{val}% LL"),
            "manasteal" => format!("+{val}% ML"),
            "dmg%" => format!("+{val}% ED"),
            "dmg-min" => format!("+{val} Min Dmg"),
            "dmg-max" => format!("+{val} Max Dmg"),
            "att" => format!("+{val} AR"),
            "att%" => format!("+{val}% AR"),
            "ac" => format!("+{val} Def"),
            "ac%" => format!("+{val}% EDef"),
            "block" => format!("+{val}% Block"),
            "red-dmg" => format!("DR {val}"),
            "red-mag" => format!("MDR {val}"),
            "sor" => format!("+{val} Sorc Skills"),
            "pal" => format!("+{val} Pal Skills"),
            "allskills" => format!("+{val} All Skills"),
            "skilltab" => {
                let tab_id = m.param.trim().parse::<i32>().unwrap_or(-1);
                let tab_name = match tab_id {
                    3 => "Fire Skills",
                    4 => "Light Skills",
                    5 => "Cold Skills",
                    9 => "Pal Combat",
                    10 => "Off Auras",
                    11 => "Def Auras",
                    _ => "Skill Tab",
                };
                format!("+{val} {tab_name}")
            }
            "ease" => format!("Req {val}%"),
            _ => {
                let props = resolve_mod_at_val(&m.code, &m.param, val, resolver);
                if props.is_empty() {
                    continue;
                }
                format!("{} ({val})", affix.name)
            }
        };
        parts.push(part);
    }
    if parts.is_empty() {
        affix.name.clone()
    } else {
        parts.join(", ")
    }
}

/// Shared synthesis environment for generating crafted item candidates.
pub struct CraftSynthEnv<'a> {
    pub resolver: &'a GameDataResolver<'a>,
    pub formulas: &'a SkillFormulas,
    pub ctx: &'a ExtractionContext,
    pub thresholds: &'a CraftThresholds,
    /// Target character (or merc) level used for `rlvl` equippability checks.
    pub char_level: i32,
    /// Character level used for Horadric Cube crafting (`floor(crafter_level/2)`).
    pub crafter_level: i32,
    /// Character level used for gambling magic bases (`[gambler_level - 5, gambler_level + 4]`).
    pub gambler_level: i32,
    pub theoretical: bool,
    pub p_min: f64,
}

/// Synthesize an [`ItemSpec`] from a base item, fixed + random `ParsedProperty` list, and context.
#[must_use]
pub fn build_crafted_item_spec(
    name: String,
    base: &ItemTypeInfo,
    slot: CraftSlot,
    props: &[ParsedProperty],
    env: &CraftSynthEnv<'_>,
) -> ItemSpec {
    let resolver = env.resolver;
    let formulas = env.formulas;
    let ctx = env.ctx;
    let ignore_reqs = env.theoretical;
    let is_weapon = slot == CraftSlot::Weapon;
    let engine_slot = if is_weapon && (base.two_handed || ctx.is_act2_merc) {
        "weapon2h"
    } else {
        slot.engine_slot()
    };

    let mut acc = PropAcc::default();
    let include_def = !is_weapon && base.maxac > 0;
    apply_props_to_acc(
        &mut acc,
        props,
        resolver,
        formulas,
        ctx,
        is_weapon,
        include_def,
    );

    // Base armor defense + %EDef scaling.
    if include_def {
        let edef: i32 = props
            .iter()
            .filter(|p| p.stat_id == StatId::ARMOR_PERCENT)
            .map(|p| p.params.first().copied().unwrap_or(p.value) as i32)
            .sum();
        let base_def = if edef > 0 {
            ((base.maxac + 1) * (100 + edef)) / 100
        } else {
            (base.minac + base.maxac) / 2
        };
        acc.defense += base_def;
    }

    // Base shield block chance (raw Armor.txt value; engine adds class_block_bonus).
    if slot == CraftSlot::Shield {
        acc.block_pct += base.block;
    }

    // Weapon physical damage scaling.
    let mut wep_phys_2x = 0i32;
    let mut wsm = 0i32;
    let mut wclass = String::new();
    let mut wep_str_pct = 0i32;
    let mut wep_dex_pct = 0i32;
    let mut can_zeal = false;
    if is_weapon {
        wsm = base.speed;
        wclass = if !base.two_handed_wclass.is_empty() && (base.two_handed || ctx.is_act2_merc) {
            base.two_handed_wclass.clone()
        } else {
            base.wclass.clone()
        };
        wep_str_pct = base.str_bonus;
        wep_dex_pct = base.dex_bonus;
        can_zeal = true;

        let (bmin, bmax) = if (base.two_handed || ctx.is_act2_merc) && base.two_hand_maxdam > 0 {
            (base.two_hand_mindam, base.two_hand_maxdam)
        } else {
            (base.mindam, base.maxdam)
        };
        let ed_pct: i32 = props
            .iter()
            .filter(|p| p.stat_id == StatId::MAX_DAMAGE_PERCENT)
            .map(|p| p.params.first().copied().unwrap_or(p.value) as i32)
            .sum();
        let flat_min: i32 = props
            .iter()
            .filter(|p| matches!(p.stat_id, StatId::MIN_DAMAGE | StatId::SECONDARY_MIN_DAMAGE))
            .map(|p| p.params.first().copied().unwrap_or(p.value) as i32)
            .sum();
        let flat_max: i32 = props
            .iter()
            .filter(|p| matches!(p.stat_id, StatId::MAX_DAMAGE | StatId::SECONDARY_MAX_DAMAGE))
            .map(|p| p.params.first().copied().unwrap_or(p.value) as i32)
            .sum();
        let scaled_min = (bmin * (100 + ed_pct)) / 100 + flat_min;
        let scaled_max = (bmax * (100 + ed_pct)) / 100 + flat_max;
        wep_phys_2x = scaled_min + scaled_max;
        // Clear off-weapon flat phys since it is already baked into weapon damage.
        acc.flat_phys_2x = 0;
        acc.off_ed = 0;
    }

    let req_mult = (100 + acc.req_pct).max(0);
    let req_str = if ignore_reqs {
        0
    } else {
        (base.reqstr * req_mult) / 100
    };
    let req_dex = if ignore_reqs {
        0
    } else {
        (base.reqdex * req_mult) / 100
    };

    let belt_slots = if slot == CraftSlot::Belt {
        i32::from(base.belt_rows) * 4
    } else {
        0
    };

    acc.to_item_spec(ItemSpecMeta {
        name: name.clone(),
        canonical_name: name,
        slot: engine_slot.to_owned(),
        loc: "Crafted".to_owned(),
        req_str,
        req_dex,
        rarity: engine::ItemRarity::Crafted,
        belt_slots,
        wsm,
        wclass,
        wep_phys_2x,
        wep_str_pct,
        wep_dex_pct,
        can_zeal,
        ..ItemSpecMeta::default()
    })
}

/// Return `true` if roll event `inner` is contained in `outer` (every roll satisfying `inner`
/// also satisfies `outer`), meaning `inner` adds no probability to `outer ∪ inner`.
#[must_use]
pub fn event_contains(outer: &CraftEvent, inner: &CraftEvent) -> bool {
    if outer.fixed_mins.len() != inner.fixed_mins.len() {
        return false;
    }
    if !outer
        .fixed_mins
        .iter()
        .zip(inner.fixed_mins.iter())
        .all(|(&o, &i)| i >= o)
    {
        return false;
    }
    let side_contains = |o_side: &[CraftEventTarget], i_side: &[CraftEventTarget]| -> bool {
        o_side.iter().all(|ot| {
            i_side
                .iter()
                .any(|it| it.group == ot.group && it.stats_sig.dominates(&ot.stats_sig))
        })
    };
    side_contains(&outer.prefixes, &inner.prefixes)
        && side_contains(&outer.suffixes, &inner.suffixes)
}

fn merge_event_side<'a>(
    a: &'a [CraftEventTarget],
    b: &'a [CraftEventTarget],
) -> Option<Vec<&'a CraftEventTarget>> {
    let mut merged: Vec<&'a CraftEventTarget> = a.iter().collect();
    for tb in b {
        if let Some(pos) = merged.iter().position(|ta| ta.group == tb.group) {
            let ta = merged[pos];
            if ta.stats_sig.dominates(&tb.stats_sig) {
                // `ta` is already stricter or equal.
            } else if tb.stats_sig.dominates(&ta.stats_sig) {
                merged[pos] = tb;
            } else {
                // Mutually exclusive tiers in the same affix group -> empty intersection.
                return None;
            }
        } else {
            merged.push(tb);
        }
    }
    if merged.len() > 3 {
        return None;
    }
    Some(merged)
}

/// Exact per-roll probability of hitting BOTH craft events `a` and `b` on `pool`.
#[must_use]
pub fn compute_intersection_prob(
    recipe: &CraftRecipe,
    pool: &BaseCraftPool,
    a: &CraftEvent,
    b: &CraftEvent,
) -> f64 {
    if a.fixed_mins.len() != recipe.fixed_mods.len()
        || b.fixed_mins.len() != recipe.fixed_mods.len()
    {
        return 0.0;
    }
    let mut p_fixed = 1.0;
    for (i, m) in recipe.fixed_mods.iter().enumerate() {
        let req = a.fixed_mins[i].max(b.fixed_mins[i]);
        if req > m.max {
            return 0.0;
        }
        if req > m.min && m.max > m.min {
            let span = m.max - m.min + 1;
            p_fixed *= f64::from(m.max - req + 1) / f64::from(span);
        }
    }
    let Some(merged_p) = merge_event_side(&a.prefixes, &b.prefixes) else {
        return 0.0;
    };
    let Some(merged_s) = merge_event_side(&a.suffixes, &b.suffixes) else {
        return 0.0;
    };
    if merged_p.len() + merged_s.len() > 4 {
        return 0.0;
    }

    let max_affix_rlvl = merged_p
        .iter()
        .chain(merged_s.iter())
        .map(|t| t.min_levelreq)
        .max()
        .unwrap_or(0);

    let mut total_p = 0.0;
    for (ilvl_idx, &(cilvl, ilvl_w, ref ppool, ref spool)) in pool.ilvl_pools.iter().enumerate() {
        let p_vec: Vec<(i32, f64)> = merged_p
            .iter()
            .map(|t| (t.group, t.qual_weight_by_ilvl[ilvl_idx].1))
            .collect();
        let s_vec: Vec<(i32, f64)> = merged_s
            .iter()
            .map(|t| (t.group, t.qual_weight_by_ilvl[ilvl_idx].1))
            .collect();
        if p_vec.iter().any(|&(_, q)| q <= 0.0) || s_vec.iter().any(|&(_, q)| q <= 0.0) {
            continue;
        }
        let mut p_at_ilvl = 0.0;
        for &(k, k_prob) in affix_count_dist(cilvl) {
            if k < p_vec.len() + s_vec.len() {
                continue;
            }
            if crafted_req_level(pool.base_levelreq, max_affix_rlvl, k) > pool.char_level {
                continue;
            }
            for &(np, ns, split_prob) in prefix_suffix_split(k) {
                if np < p_vec.len() || ns < s_vec.len() {
                    continue;
                }
                let pp = ppool.prob_hit_targets(&p_vec, np);
                let ps = spool.prob_hit_targets(&s_vec, ns);
                p_at_ilvl += k_prob * split_prob * pp * ps;
            }
        }
        total_p += ilvl_w * p_at_ilvl;
    }
    (total_p * p_fixed).clamp(0.0, 1.0)
}

/// Analytical sequential inclusion-exclusion lower bound on `P(⋃_i E_i)` across winning craft
/// events on the same base. Exact for 1 or 2 minimal events, provably `>= max_i P(E_i)` for all `m`.
/// Returns `(union_prob, minimal_path_count)`.
#[must_use]
pub fn union_prob_for_events(
    recipe: &CraftRecipe,
    pool: &BaseCraftPool,
    events: &[(&CraftEvent, f64)],
) -> (f64, usize) {
    if events.is_empty() {
        return (0.0, 0);
    }
    let mut sorted: Vec<(&CraftEvent, f64)> = events.to_vec();
    sorted.sort_by(|a, b| b.1.total_cmp(&a.1));

    let mut minimal: Vec<(&CraftEvent, f64)> = Vec::new();
    for (ev, p) in sorted {
        if minimal.iter().any(|&(k, _)| event_contains(k, ev)) {
            continue;
        }
        minimal.retain(|&(k, _)| !event_contains(ev, k));
        minimal.push((ev, p));
        if minimal.len() >= 16 {
            break;
        }
    }

    let mut total = 0.0;
    for i in 0..minimal.len() {
        let (ei, pi) = minimal[i];
        let mut overlap = 0.0;
        for &(ej, _) in &minimal[..i] {
            overlap += compute_intersection_prob(recipe, pool, ei, ej);
            if overlap >= pi {
                break;
            }
        }
        total += (pi - overlap).max(0.0);
    }
    (total.clamp(0.0, 1.0), minimal.len())
}

struct FixedProfile {
    labels: Vec<String>,
    props: Vec<ParsedProperty>,
    mins: Vec<i32>,
    prob: f64,
}

/// Generate fixed-mod roll profiles for a recipe, respecting configured minimum keep thresholds
/// in `thresholds`.
fn build_fixed_profiles(
    recipe: &CraftRecipe,
    resolver: &GameDataResolver<'_>,
    thresholds: &CraftThresholds,
    p_min: f64,
) -> Vec<FixedProfile> {
    let mut profiles: Vec<FixedProfile> = Vec::new();

    // Effective minimum for each fixed mod (raised by craft.toml thresholds if configured).
    let eff_mins: Vec<i32> = recipe
        .fixed_mods
        .iter()
        .map(|m| thresholds.min_for_mod(recipe, m))
        .collect();

    let mut base_p_fixed = 1.0;
    let mut base_labels: Vec<String> = Vec::new();
    for (m, &emin) in recipe.fixed_mods.iter().zip(eff_mins.iter()) {
        if emin > m.min && m.max > m.min {
            let span = m.max - m.min + 1;
            base_p_fixed *= f64::from(m.max - emin + 1) / f64::from(span);
            let pct = if m.is_pct { "%" } else { "" };
            let cmp = if emin == m.max { "" } else { "≥" };
            base_labels.push(format!("{cmp}{emin}{pct} {}", m.label));
        }
    }
    if base_p_fixed < p_min {
        return profiles;
    }

    let min_props: Vec<ParsedProperty> = recipe
        .fixed_mods
        .iter()
        .zip(eff_mins.iter())
        .flat_map(|(m, &emin)| resolve_mod_at_val(m.code, m.param, emin, resolver))
        .collect();
    let base_profile_labels = if base_labels.is_empty() {
        vec!["min fixed".to_owned()]
    } else {
        base_labels.clone()
    };
    profiles.push(FixedProfile {
        labels: base_profile_labels,
        props: min_props,
        mins: eff_mins.clone(),
        prob: base_p_fixed,
    });

    // Identify key variable fixed mods that still have headroom above their configured minimum.
    let key_mod_idx = recipe.fixed_mods.iter().enumerate().position(|(i, m)| {
        m.max > eff_mins[i]
            && matches!(
                m.code,
                "cast1"
                    | "crush"
                    | "deadly"
                    | "openwounds"
                    | "lifesteal"
                    | "manasteal"
                    | "block"
                    | "balance2"
                    | "move1"
                    | "dmg%"
                    | "str"
                    | "dex"
                    | "vit"
                    | "res-fire"
                    | "res-ltng"
                    | "res-cold"
                    | "res-pois"
            )
    });

    if let Some(idx) = key_mod_idx {
        let km = &recipe.fixed_mods[idx];
        let km_min = eff_mins[idx];
        let full_span = km.max - km.min + 1;
        let base_km_prob = f64::from(km.max - km_min + 1) / f64::from(full_span);
        let other_base_prob = base_p_fixed / base_km_prob;
        let rem_span = km.max - km_min + 1;

        let mut thresholds_vals: Vec<i32> = if rem_span <= 6 {
            ((km_min + 1)..=km.max).collect()
        } else {
            let mid = km_min + (km.max - km_min) / 2;
            let hi = km_min + (3 * (km.max - km_min)) / 4;
            vec![mid, hi, km.max]
        };
        thresholds_vals.sort_unstable();
        thresholds_vals.dedup();
        for t in thresholds_vals {
            let p_fixed = other_base_prob * (f64::from(km.max - t + 1) / f64::from(full_span));
            if p_fixed < p_min {
                continue;
            }
            let props: Vec<ParsedProperty> = recipe
                .fixed_mods
                .iter()
                .enumerate()
                .flat_map(|(i, m)| {
                    let v = if i == idx { t } else { eff_mins[i] };
                    resolve_mod_at_val(m.code, m.param, v, resolver)
                })
                .collect();
            let mut lbls = Vec::new();
            for (i, m) in recipe.fixed_mods.iter().enumerate() {
                let v = if i == idx { t } else { eff_mins[i] };
                if v > m.min {
                    let pct = if m.is_pct { "%" } else { "" };
                    let cmp = if v == m.max { "" } else { "≥" };
                    lbls.push(format!("{cmp}{v}{pct} {}", m.label));
                }
            }
            let mut mins = eff_mins.clone();
            mins[idx] = t;
            profiles.push(FixedProfile {
                labels: lbls,
                props,
                mins,
                prob: p_fixed,
            });
        }
    }

    // Also include a "mid fixed" profile if multiple fixed mods still vary above eff_mins.
    let varying_count = recipe
        .fixed_mods
        .iter()
        .enumerate()
        .filter(|(i, m)| m.max > eff_mins[*i])
        .count();
    if varying_count >= 2 {
        let mut p_mid = 1.0;
        let mut props = Vec::new();
        let mut lbls = Vec::new();
        let mut mid_mins = Vec::with_capacity(recipe.fixed_mods.len());
        for (i, m) in recipe.fixed_mods.iter().enumerate() {
            let emin = eff_mins[i];
            let v = emin + (m.max - emin) / 2;
            mid_mins.push(v);
            if m.max > m.min && v > m.min {
                let span = m.max - m.min + 1;
                p_mid *= f64::from(m.max - v + 1) / f64::from(span);
                let pct = if m.is_pct { "%" } else { "" };
                let cmp = if v == m.max { "" } else { "≥" };
                lbls.push(format!("{cmp}{v}{pct} {}", m.label));
            }
            props.extend(resolve_mod_at_val(m.code, m.param, v, resolver));
        }
        if p_mid >= p_min {
            profiles.push(FixedProfile {
                labels: lbls,
                props,
                mins: mid_mins,
                prob: p_mid,
            });
        }
    }

    profiles
}

/// Evaluate exact per-roll probability of hitting `prefix_targets` + `suffix_targets` + `p_fixed`
/// across the `ilvl_dist`, enforcing `crafted_req_level <= char_level`.
fn compute_combo_prob(
    ilvl_pools: &[(i32, f64, SidePool<'_>, SidePool<'_>)],
    prefix_targets: &[&AffixTargetOption],
    suffix_targets: &[&AffixTargetOption],
    base_levelreq: i32,
    char_level: i32,
    p_fixed: f64,
) -> f64 {
    let max_affix_rlvl = prefix_targets
        .iter()
        .chain(suffix_targets.iter())
        .map(|a| a.min_levelreq)
        .max()
        .unwrap_or(0);

    let mut total_p = 0.0;
    for (ilvl_idx, &(cilvl, ilvl_w, ref ppool, ref spool)) in ilvl_pools.iter().enumerate() {
        let p_vec: Vec<(i32, f64)> = prefix_targets
            .iter()
            .map(|a| (a.group, a.qual_weight_by_ilvl[ilvl_idx].1))
            .collect();
        let s_vec: Vec<(i32, f64)> = suffix_targets
            .iter()
            .map(|a| (a.group, a.qual_weight_by_ilvl[ilvl_idx].1))
            .collect();
        if p_vec.iter().any(|&(_, q)| q <= 0.0) || s_vec.iter().any(|&(_, q)| q <= 0.0) {
            continue;
        }
        let mut p_at_ilvl = 0.0;
        for &(k, k_prob) in affix_count_dist(cilvl) {
            if k < p_vec.len() + s_vec.len() {
                continue;
            }
            if crafted_req_level(base_levelreq, max_affix_rlvl, k) > char_level {
                continue;
            }
            for &(np, ns, split_prob) in prefix_suffix_split(k) {
                if np < p_vec.len() || ns < s_vec.len() {
                    continue;
                }
                let pp = ppool.prob_hit_targets(&p_vec, np);
                let ps = spool.prob_hit_targets(&s_vec, ns);
                p_at_ilvl += k_prob * split_prob * pp * ps;
            }
        }
        total_p += ilvl_w * p_at_ilvl;
    }
    (total_p * p_fixed).clamp(0.0, 1.0)
}

/// Extract useful, non-dominated random affix target options for one side (`is_suffix`).
fn extract_side_targets(
    is_suffix: bool,
    ilvl_pools: &[(i32, f64, SidePool<'_>, SidePool<'_>)],
    base: &ItemTypeInfo,
    recipe: &CraftRecipe,
    env: &CraftSynthEnv<'_>,
) -> Vec<AffixTargetOption> {
    let slot = recipe.slot;
    let resolver = env.resolver;
    let formulas = env.formulas;
    let ctx = env.ctx;
    let char_level = env.char_level;
    let p_min = env.p_min;
    let is_weapon = slot == CraftSlot::Weapon;
    let include_def = !is_weapon && base.maxac > 0;

    // Collect all unique affixes appearing in at least one ilvl pool, grouped by `group`.
    let mut by_group: BTreeMap<i32, Vec<&MagicAffixInfo>> = BTreeMap::new();
    let mut seen_ids: HashMap<u16, ()> = HashMap::new();
    for (_, _, ppool, spool) in ilvl_pools {
        let pool = if is_suffix { spool } else { ppool };
        for &affix in &pool.affixes {
            if seen_ids.insert(affix.affix_id, ()).is_none() {
                by_group.entry(affix.group).or_default().push(affix);
            }
        }
    }

    let mut out = Vec::new();
    for (group, group_affixes) in by_group {
        // Evaluate each affix tier at its min value (guaranteed if that tier rolls).
        struct TierEval<'a> {
            affix: &'a MagicAffixInfo,
            props: Vec<ParsedProperty>,
            sig: AffixSig,
            label: String,
        }

        let mut tiers: Vec<TierEval<'_>> = Vec::new();
        for &affix in &group_affixes {
            let vals: Vec<i32> = affix.mods.iter().map(|m| m.min_val).collect();
            let props: Vec<ParsedProperty> = affix
                .mods
                .iter()
                .zip(vals.iter())
                .flat_map(|(m, &v)| resolve_mod_at_val(&m.code, &m.param, v, resolver))
                .collect();
            if props.is_empty() {
                continue;
            }
            let mut acc = PropAcc::default();
            apply_props_to_acc(
                &mut acc,
                &props,
                resolver,
                formulas,
                ctx,
                is_weapon,
                include_def,
            );
            // Weapon ED% / min / max dmg don't land in PropAcc.off_ed when is_weapon == true,
            // so also reflect them in the signature for weapon bases.
            if is_weapon {
                for p in &props {
                    let v = p.params.first().copied().unwrap_or(p.value) as i32;
                    match p.stat_id {
                        StatId::MAX_DAMAGE_PERCENT => acc.off_ed += v,
                        StatId::MIN_DAMAGE
                        | StatId::MAX_DAMAGE
                        | StatId::SECONDARY_MIN_DAMAGE
                        | StatId::SECONDARY_MAX_DAMAGE => {
                            acc.flat_phys_2x += v;
                        }
                        _ => {}
                    }
                }
            }
            if include_def {
                for p in &props {
                    if p.stat_id == StatId::ARMOR_PERCENT {
                        acc.defense += p.params.first().copied().unwrap_or(p.value) as i32;
                    }
                }
            }
            let sig = AffixSig {
                stats: acc.to_stats(0),
                req_pct: acc.req_pct,
            };
            if sig.is_zero() {
                continue;
            }
            let label = format_affix_label(affix, &vals, resolver);
            tiers.push(TierEval {
                affix,
                props,
                sig,
                label,
            });
        }

        if tiers.is_empty() {
            continue;
        }

        // For each tier, compute its "this tier or better" qualifying weight at each ilvl
        // (summing frequencies of all equippable tiers in this group whose sig dominates this tier's sig).
        // Deduplicate identical signatures by keeping the lowest levelreq.
        let mut group_options: Vec<AffixTargetOption> = Vec::new();
        for t in &tiers {
            if crafted_req_level(base.levelreq, t.affix.levelreq, 4) > char_level
                && ilvl_pools.iter().all(|&(cilvl, _, _, _)| cilvl >= 71)
            {
                continue;
            }
            let qual_weight_by_ilvl: Vec<(i32, f64)> = ilvl_pools
                .iter()
                .map(|&(cilvl, _, ref ppool, ref spool)| {
                    let pool = if is_suffix { spool } else { ppool };
                    let min_k = affix_count_dist(cilvl)
                        .iter()
                        .map(|&(k, _)| k)
                        .min()
                        .unwrap_or(1);
                    let w: f64 = tiers
                        .iter()
                        .filter(|other| {
                            other.sig.dominates(&t.sig)
                                && crafted_req_level(base.levelreq, other.affix.levelreq, min_k)
                                    <= char_level
                                && pool
                                    .affixes
                                    .iter()
                                    .any(|a| a.affix_id == other.affix.affix_id)
                        })
                        .map(|other| f64::from(other.affix.frequency))
                        .sum();
                    (cilvl, w)
                })
                .collect();

            let mut opt = AffixTargetOption {
                is_suffix,
                group,
                min_levelreq: t.affix.levelreq,
                label: t.label.clone(),
                props: t.props.clone(),
                stats_sig: t.sig,
                qual_weight_by_ilvl,
                standalone_prob: 0.0,
            };

            let p = if is_suffix {
                compute_combo_prob(ilvl_pools, &[], &[&opt], base.levelreq, char_level, 1.0)
            } else {
                compute_combo_prob(ilvl_pools, &[&opt], &[], base.levelreq, char_level, 1.0)
            };
            if p < p_min {
                continue;
            }
            opt.standalone_prob = p;
            group_options.push(opt);
        }

        // Keep at most 2 representative tiers per group (highest prob, highest stat)
        // after removing dominated/duplicate signatures.
        group_options.sort_by(|a, b| {
            b.standalone_prob
                .total_cmp(&a.standalone_prob)
                .then_with(|| a.min_levelreq.cmp(&b.min_levelreq))
        });
        let mut deduped: Vec<AffixTargetOption> = Vec::new();
        for opt in group_options {
            if deduped
                .iter()
                .any(|k| k.stats_sig == opt.stats_sig && k.standalone_prob >= opt.standalone_prob)
            {
                continue;
            }
            deduped.push(opt);
        }
        if deduped.len() > 2 {
            let first = deduped.first().cloned();
            let last = deduped.last().cloned();
            // When the strongest tier is a full-class skill affix (e.g. +2 Sorc Skills),
            // also retain the easiest matching skill-tab tier (e.g. +2 Cold Skills) so both
            // min-upgrade (+2 Cold or +2 Sorc) and tiebreaker target (+2 Sorc) are represented.
            let matching_tab = last.as_ref().and_then(|l| {
                let s = l.stats_sig.stats;
                (s.full_class_skills > 0).then(|| {
                    deduped
                        .iter()
                        .find(|o| {
                            o.stats_sig.stats.class_skills == s.class_skills
                                && o.stats_sig.stats.full_class_skills == 0
                        })
                        .cloned()
                })?
            });
            // Also retain the highest-probability tier that satisfies an active stat floor
            // (e.g. +20% FRW when [blood-boots] has frw = 20 and tiers are 10/20/30%).
            let floor_match = deduped
                .iter()
                .find(|o| {
                    env.thresholds
                        .stats_meet_any_nonzero_floor(recipe, &o.stats_sig.stats)
                })
                .cloned();
            deduped.clear();
            for item in [first, matching_tab, floor_match, last]
                .into_iter()
                .flatten()
            {
                if !deduped.iter().any(|k| k.stats_sig == item.stats_sig) {
                    deduped.push(item);
                }
            }
        }
        out.extend(deduped);
    }

    out.sort_by(|a, b| b.standalone_prob.total_cmp(&a.standalone_prob));
    out
}

/// Merge duplicate stat tokens (e.g. `10% FCR` + `+10% FCR` -> `20% FCR`,
/// `≥15 Life` + `+40 Life` -> `≥55 Life`) into a clean display string.
fn merge_mod_labels(parts: &[String]) -> String {
    fn parse_part(raw: &str) -> Option<(bool, i32, bool, &str)> {
        let s = raw.trim();
        let (is_gte, rest) = s
            .strip_prefix('≥')
            .map_or_else(|| (false, s.strip_prefix('+').unwrap_or(s)), |r| (true, r));
        let space = rest.find(' ')?;
        let num_part = &rest[..space];
        let stat_name = rest[space + 1..].trim();
        if stat_name.is_empty() {
            return None;
        }
        let (is_pct, digits) = num_part
            .strip_suffix('%')
            .map_or((false, num_part), |d| (true, d));
        let val = digits.parse::<i32>().ok()?;
        Some((is_gte, val, is_pct, stat_name))
    }

    struct Merged {
        stat_name: String,
        val: i32,
        is_pct: bool,
        is_gte: bool,
        had_plus: bool,
    }

    let mut ordered: Vec<Result<Merged, String>> = Vec::with_capacity(parts.len());
    for raw in parts {
        if let Some((is_gte, val, is_pct, stat_name)) = parse_part(raw) {
            if let Some(Ok(existing)) = ordered.iter_mut().find(
                |entry| matches!(entry, Ok(m) if m.stat_name == stat_name && m.is_pct == is_pct),
            ) {
                existing.val += val;
                existing.is_gte |= is_gte;
            } else {
                ordered.push(Ok(Merged {
                    stat_name: stat_name.to_owned(),
                    val,
                    is_pct,
                    is_gte,
                    had_plus: raw.trim_start().starts_with('+'),
                }));
            }
        } else {
            ordered.push(Err(raw.clone()));
        }
    }

    ordered
        .into_iter()
        .map(|entry| match entry {
            Ok(m) => {
                let prefix = if m.is_gte {
                    "≥"
                } else if m.had_plus {
                    "+"
                } else {
                    ""
                };
                let pct = if m.is_pct { "%" } else { "" };
                format!("{prefix}{}{pct} {}", m.val, m.stat_name)
            }
            Err(raw) => raw,
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Generate all probability-feasible crafted item candidates (`prob >= env.p_min`) for `recipe`
/// on `base`, using branch-and-bound on probability.
#[must_use]
pub fn generate_craft_candidates(
    recipe: &CraftRecipe,
    base: &ItemTypeInfo,
    env: &CraftSynthEnv<'_>,
) -> Vec<CraftCandidate> {
    generate_craft_candidates_with_pool(recipe, base, env).0
}

/// Generate all probability-feasible crafted item candidates (`prob >= env.p_min`) for `recipe`
/// on `base`, along with the owned [`BaseCraftPool`] for analytical inclusion-exclusion union odds.
#[must_use]
pub fn generate_craft_candidates_with_pool(
    recipe: &CraftRecipe,
    base: &ItemTypeInfo,
    env: &CraftSynthEnv<'_>,
) -> (Vec<CraftCandidate>, BaseCraftPool) {
    let resolver = env.resolver;
    let ctx = env.ctx;
    let char_level = env.char_level;
    let theoretical = env.theoretical;
    let p_min = env.p_min;

    let ilvl_dist = crafted_ilvl_distribution(env.crafter_level, env.gambler_level, theoretical);
    let ilvl_pools: Vec<(i32, f64, SidePool<'_>, SidePool<'_>)> = ilvl_dist
        .iter()
        .map(|&(cilvl, w)| {
            let alvl = compute_alvl(cilvl, base.level, base.magic_lvl);
            let ppool = SidePool::build(resolver.magic_prefixes(), base, alvl, resolver);
            let spool = SidePool::build(resolver.magic_suffixes(), base, alvl, resolver);
            (cilvl, w, ppool, spool)
        })
        .collect();
    let owned_pool = BaseCraftPool {
        base_code: base.code.clone(),
        base_levelreq: base.levelreq,
        char_level,
        ilvl_pools: ilvl_pools
            .iter()
            .map(|(cilvl, w, pp, sp)| (*cilvl, *w, pp.to_weights(), sp.to_weights()))
            .collect(),
    };

    let fixed_profiles = build_fixed_profiles(recipe, resolver, env.thresholds, p_min);
    let prefixes = extract_side_targets(false, &ilvl_pools, base, recipe, env);
    let suffixes = extract_side_targets(true, &ilvl_pools, base, recipe, env);

    let mut candidates: Vec<CraftCandidate> = Vec::new();
    let base_name = resolver
        .get_localized_item_name(&base.code, &base.name)
        .to_owned();

    let to_event_targets = |targets: &[&AffixTargetOption]| -> Vec<CraftEventTarget> {
        targets
            .iter()
            .map(|a| CraftEventTarget {
                group: a.group,
                min_levelreq: a.min_levelreq,
                stats_sig: a.stats_sig,
                qual_weight_by_ilvl: a.qual_weight_by_ilvl.clone(),
            })
            .collect()
    };

    let mut push_cand = |fixed_labels: &[String],
                         fixed_props: &[ParsedProperty],
                         fixed_mins: &[i32],
                         p_targets: &[&AffixTargetOption],
                         s_targets: &[&AffixTargetOption],
                         prob: f64| {
        if prob < p_min {
            return;
        }
        let max_affix_rlvl = p_targets
            .iter()
            .chain(s_targets.iter())
            .map(|a| a.min_levelreq)
            .max()
            .unwrap_or(0);
        let min_needed_k = p_targets.len() + s_targets.len();
        let eff_max_k = ilvl_pools
            .iter()
            .flat_map(|&(cilvl, _, _, _)| affix_count_dist(cilvl).iter().map(|&(k, _)| k))
            .filter(|&k| {
                k >= min_needed_k
                    && crafted_req_level(base.levelreq, max_affix_rlvl, k) <= char_level
            })
            .max()
            .unwrap_or_else(|| min_needed_k.max(1));
        let rlvl = crafted_req_level(base.levelreq, max_affix_rlvl, eff_max_k);

        let mut all_props = fixed_props.to_vec();
        for a in p_targets.iter().chain(s_targets.iter()) {
            all_props.extend(a.props.iter().cloned());
        }

        let mut label_parts: Vec<String> = Vec::new();
        if p_targets.is_empty() && s_targets.is_empty() {
            label_parts.extend(fixed_labels.iter().cloned());
        } else {
            for fl in fixed_labels {
                if fl != "min fixed" {
                    label_parts.push(fl.clone());
                }
            }
            for a in p_targets.iter().chain(s_targets.iter()) {
                label_parts.push(a.label.clone());
            }
        }
        let mods_label = merge_mod_labels(&label_parts);
        let item_name = format!("{} ({})", recipe.name, mods_label);

        let spec = build_crafted_item_spec(item_name, base, recipe.slot, &all_props, env);
        if !env.thresholds.stats_meet_floors(recipe, &spec.stats) {
            return;
        }
        let engine_slot =
            if recipe.slot == CraftSlot::Weapon && (base.two_handed || ctx.is_act2_merc) {
                "weapon2h"
            } else {
                recipe.slot.engine_slot()
            };

        candidates.push(CraftCandidate {
            recipe_name: recipe.name,
            base_name: base_name.clone(),
            base_code: base.code.clone(),
            slot: engine_slot,
            mods_label,
            prob_per_roll: prob,
            req_level: rlvl,
            event: CraftEvent {
                fixed_mins: fixed_mins.to_vec(),
                prefixes: to_event_targets(p_targets),
                suffixes: to_event_targets(s_targets),
            },
            spec,
        });
    };

    for (
        prof_idx,
        FixedProfile {
            labels: fixed_labels,
            props: fixed_props,
            mins: fixed_mins,
            prob: p_fixed,
        },
    ) in fixed_profiles.iter().enumerate()
    {
        // 0 random affixes (fixed mods only).
        let p0 = compute_combo_prob(&ilvl_pools, &[], &[], base.levelreq, char_level, *p_fixed);
        if p0 >= p_min {
            push_cand(fixed_labels, fixed_props, fixed_mins, &[], &[], p0);
        }

        // 1 random affix (1P or 1S).
        let mut feas_p: Vec<&AffixTargetOption> = Vec::new();
        for p in &prefixes {
            let prob =
                compute_combo_prob(&ilvl_pools, &[p], &[], base.levelreq, char_level, *p_fixed);
            if prob >= p_min {
                feas_p.push(p);
                push_cand(fixed_labels, fixed_props, fixed_mins, &[p], &[], prob);
            }
        }
        let mut feas_s: Vec<&AffixTargetOption> = Vec::new();
        for s in &suffixes {
            let prob =
                compute_combo_prob(&ilvl_pools, &[], &[s], base.levelreq, char_level, *p_fixed);
            if prob >= p_min {
                feas_s.push(s);
                push_cand(fixed_labels, fixed_props, fixed_mins, &[], &[s], prob);
            }
        }

        // 2 random affixes: 1P + 1S, 2P, 2S (0.08 slack allows up to 10x ilvl correlation).
        let mut feas_ps: Vec<(&AffixTargetOption, &AffixTargetOption)> = Vec::new();
        for &p in &feas_p {
            for &s in &feas_s {
                if p.standalone_prob * s.standalone_prob * *p_fixed < p_min * 0.08 {
                    continue;
                }
                let prob = compute_combo_prob(
                    &ilvl_pools,
                    &[p],
                    &[s],
                    base.levelreq,
                    char_level,
                    *p_fixed,
                );
                if prob >= p_min {
                    feas_ps.push((p, s));
                    push_cand(fixed_labels, fixed_props, fixed_mins, &[p], &[s], prob);
                }
            }
        }
        for i in 0..feas_p.len() {
            for j in (i + 1)..feas_p.len() {
                let (p1, p2) = (feas_p[i], feas_p[j]);
                if p1.group == p2.group {
                    continue;
                }
                if p1.standalone_prob * p2.standalone_prob * *p_fixed < p_min * 0.08 {
                    continue;
                }
                let prob = compute_combo_prob(
                    &ilvl_pools,
                    &[p1, p2],
                    &[],
                    base.levelreq,
                    char_level,
                    *p_fixed,
                );
                if prob >= p_min {
                    push_cand(fixed_labels, fixed_props, fixed_mins, &[p1, p2], &[], prob);
                }
            }
        }
        for i in 0..feas_s.len() {
            for j in (i + 1)..feas_s.len() {
                let (s1, s2) = (feas_s[i], feas_s[j]);
                if s1.group == s2.group {
                    continue;
                }
                if s1.standalone_prob * s2.standalone_prob * *p_fixed < p_min * 0.08 {
                    continue;
                }
                let prob = compute_combo_prob(
                    &ilvl_pools,
                    &[],
                    &[s1, s2],
                    base.levelreq,
                    char_level,
                    *p_fixed,
                );
                if prob >= p_min {
                    push_cand(fixed_labels, fixed_props, fixed_mins, &[], &[s1, s2], prob);
                }
            }
        }

        // 3 random affixes (2P+1S and 1P+2S) — only on the base fixed profile and top affixes
        // to avoid combinatorial blow-up at very low p_min (e.g. --rolls 1000 --confidence 5).
        if prof_idx == 0 && !feas_ps.is_empty() {
            let cap_p = feas_p.len().min(12);
            let cap_s = feas_s.len().min(12);
            let top_p = &feas_p[..cap_p];
            let top_s = &feas_s[..cap_s];
            for (i, &p1) in top_p.iter().enumerate() {
                for &p2 in &top_p[(i + 1)..] {
                    if p1.group == p2.group {
                        continue;
                    }
                    for &s1 in top_s {
                        if p1.standalone_prob * p2.standalone_prob * s1.standalone_prob * *p_fixed
                            < p_min * 0.02
                        {
                            continue;
                        }
                        let prob = compute_combo_prob(
                            &ilvl_pools,
                            &[p1, p2],
                            &[s1],
                            base.levelreq,
                            char_level,
                            *p_fixed,
                        );
                        if prob >= p_min {
                            push_cand(
                                fixed_labels,
                                fixed_props,
                                fixed_mins,
                                &[p1, p2],
                                &[s1],
                                prob,
                            );
                        }
                    }
                }
            }
            for &p1 in top_p {
                for (i, &s1) in top_s.iter().enumerate() {
                    for &s2 in &top_s[(i + 1)..] {
                        if s1.group == s2.group {
                            continue;
                        }
                        if p1.standalone_prob * s1.standalone_prob * s2.standalone_prob * *p_fixed
                            < p_min * 0.02
                        {
                            continue;
                        }
                        let prob = compute_combo_prob(
                            &ilvl_pools,
                            &[p1],
                            &[s1, s2],
                            base.levelreq,
                            char_level,
                            *p_fixed,
                        );
                        if prob >= p_min {
                            push_cand(
                                fixed_labels,
                                fixed_props,
                                fixed_mins,
                                &[p1],
                                &[s1, s2],
                                prob,
                            );
                        }
                    }
                }
            }
        }
    }

    // Pareto-prune candidates: drop any candidate dominated in BOTH exact stats and probability
    // (with same MF flag, weapon slot, and weapon class).
    (pareto_prune_craft_candidates(candidates), owned_pool)
}

fn pareto_prune_craft_candidates(mut candidates: Vec<CraftCandidate>) -> Vec<CraftCandidate> {
    if candidates.len() <= 1 {
        return candidates;
    }
    candidates.sort_by(|a, b| {
        b.prob_per_roll
            .total_cmp(&a.prob_per_roll)
            .then_with(|| a.spec.req_str.cmp(&b.spec.req_str))
            .then_with(|| a.spec.req_dex.cmp(&b.spec.req_dex))
    });

    let mut kept: Vec<(CraftCandidate, bool)> = Vec::new();
    for cand in candidates {
        let has_mf = cand.spec.stats.mf > 0;
        let dominated = kept.iter().any(|(k, k_mf)| {
            *k_mf == has_mf
                && k.prob_per_roll >= cand.prob_per_roll
                && k.spec.slot == cand.spec.slot
                && k.spec.wclass == cand.spec.wclass
                && k.spec.req_str <= cand.spec.req_str
                && k.spec.req_dex <= cand.spec.req_dex
                && k.spec.wep_phys_2x >= cand.spec.wep_phys_2x
                && k.spec.wsm <= cand.spec.wsm
                && k.spec.wep_str_pct >= cand.spec.wep_str_pct
                && k.spec.wep_dex_pct >= cand.spec.wep_dex_pct
                && k.spec.stats.belt_slots >= cand.spec.stats.belt_slots
                && k.spec.stats.dominates(cand.spec.stats)
        });
        if !dominated {
            kept.push((cand, has_mf));
        }
    }
    kept.into_iter().map(|(c, _)| c).collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use d2savior_core::enums::CharClass;
    use d2savior_core::loader::{FsDataSource, GameData};
    use d2savior_core::versions::SaveVersion;

    use super::*;
    use crate::craft_recipes::{ALL_CRAFT_RECIPES, CraftFamily};

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("workspace root")
    }

    #[test]
    fn alvl_and_rlvl_match_d2r_crafting_rules() {
        // Amulet (qlvl=1, magic_lvl=0) gambled at clvl 93 -> crafted ilvl 90..94 -> alvl 90..94.
        let dist = crafted_ilvl_distribution(93, 93, false);
        assert!(dist.iter().all(|&(ilvl, _)| ilvl >= 90));
        let sum_w: f64 = dist.iter().map(|&(_, w)| w).sum();
        assert!((sum_w - 1.0).abs() < 1e-9);
        assert_eq!(compute_alvl(90, 1, 0), 90);
        // +2 Class Skills (levelreq 67) on 4-affix craft -> rlvl 89.
        assert_eq!(crafted_req_level(0, 67, 4), 89);

        // Separate crafter (93) and gambler (80): base_ilvl in [75..84], cilvl = 46 + floor(base/2).
        let split = crafted_ilvl_distribution(93, 80, false);
        assert!(split.iter().all(|&(ilvl, _)| (83..=88).contains(&ilvl)));
        assert!((split.iter().map(|&(_, w)| w).sum::<f64>() - 1.0).abs() < 1e-9);

        // Theoretical mode keeps crafter_level (does not bump to 99) and uses base_ilvl = 99.
        let theo = crafted_ilvl_distribution(80, 70, true);
        assert_eq!(theo, vec![(89, 1.0)]);
    }

    #[test]
    fn side_pool_prob_hit_targets_handles_without_replacement_and_group_exclusion() {
        // Synthetic pool: group 1 (total weight 30, qualifying 10), group 2 (weight 20, qual 20),
        // group 3 (weight 50, qual 50). Total W = 100.
        let mut group_weights = HashMap::new();
        group_weights.insert(1, 30.0);
        group_weights.insert(2, 20.0);
        group_weights.insert(3, 50.0);
        let pool = SidePool {
            affixes: Vec::new(),
            group_weights,
            total_weight: 100.0,
            avg_group_weight: 100.0 / 3.0,
        };

        // 1 draw, 1 target: 10/100 = 0.1.
        assert!((pool.prob_hit_targets(&[(1, 10.0)], 1) - 0.1).abs() < 1e-9);
        // 2 draws, 1 target in group 1: draw1 hits (10/100) + draw1 misses outside group 1 (70/100)
        // and draw2 hits (10 / (100 - g_other)). Exact: 0.1 + (20/100)*(10/80) + (50/100)*(10/50) = 0.225.
        assert!((pool.prob_hit_targets(&[(1, 10.0)], 2) - 0.225).abs() < 1e-9);
        // 2 draws, 2 targets (group 1 qual=10, group 2 qual=20):
        // (10/100)*(20/70) + (20/100)*(10/80) = 2/70 + 2/80 = 0.053571428...
        let expected_2 = (10.0 / 100.0) * (20.0 / 70.0) + (20.0 / 100.0) * (10.0 / 80.0);
        assert!((pool.prob_hit_targets(&[(1, 10.0), (2, 20.0)], 2) - expected_2).abs() < 1e-9);
        // Duplicate group target is impossible -> 0.
        assert_eq!(pool.prob_hit_targets(&[(1, 10.0), (1, 10.0)], 2), 0.0);
        // More targets than draws -> 0.
        assert_eq!(pool.prob_hit_targets(&[(1, 10.0), (2, 20.0)], 1), 0.0);
    }

    #[test]
    fn pareto_prune_preserves_distinct_attributes_and_skilltab_resolves() {
        let root = workspace_root();
        let src = FsDataSource::new(root.join("data"));
        let game_data = GameData::load(&src).expect("load game data");
        let resolver = GameDataResolver::new(&game_data, None, SaveVersion::D2R_3X);

        // skilltab (func == 10): param "3" -> Sorceress (class 1), Cold Skills (tab 0).
        let props = resolve_mod_at_val("skilltab", "3", 2, &resolver);
        assert_eq!(props.len(), 1);
        assert_eq!(props[0].params, vec![0, 1, 2]);

        // AffixSig must not merge Str/Dex/Vit or Defense/Block.
        let vit_sig = AffixSig {
            stats: Stats {
                vit: 20,
                ..Stats::default()
            },
            req_pct: 0,
        };
        let str_sig = AffixSig {
            stats: Stats {
                str_bonus: 15,
                ..Stats::default()
            },
            req_pct: 0,
        };
        assert!(!vit_sig.dominates(&str_sig));
        assert!(!str_sig.dominates(&vit_sig));

        let ease_sig = AffixSig {
            stats: Stats::default(),
            req_pct: -30,
        };
        assert!(!ease_sig.is_zero());
    }

    #[test]
    fn roll_probability_threshold_round_trips() {
        let p = required_prob_per_roll(50, 0.65);
        assert!((p - 0.020776).abs() < 1e-4);
        let c = hit_chance_in_rolls(p, 50);
        assert!((c - 0.65).abs() < 1e-9);
    }

    #[test]
    fn all_36_recipes_resolve_valid_bases_and_fixed_mods() {
        let root = workspace_root();
        let src = FsDataSource::new(root.join("data"));
        let game_data = GameData::load(&src).expect("load game data");
        let resolver = GameDataResolver::new(&game_data, None, SaveVersion::D2R_3X);

        assert_eq!(ALL_CRAFT_RECIPES.len(), 36);
        for fam in CraftFamily::ALL {
            let count = ALL_CRAFT_RECIPES.iter().filter(|r| r.family == fam).count();
            assert_eq!(count, 9, "expected 9 recipes for {fam}");
        }

        for recipe in ALL_CRAFT_RECIPES {
            for &code in recipe.base_codes {
                assert!(
                    resolver.get_item(code).is_some(),
                    "missing base code '{code}' for {}",
                    recipe.name
                );
            }
            assert!(
                resolver.get_item(recipe.rune_code).is_some(),
                "missing rune '{}' for {}",
                recipe.rune_code,
                recipe.name
            );
            assert!(
                resolver.get_item(recipe.gem_code()).is_some(),
                "missing gem '{}' for {}",
                recipe.gem_code(),
                recipe.name
            );
            for fm in recipe.fixed_mods {
                let props = resolve_mod_at_val(fm.code, fm.param, fm.min, &resolver);
                assert!(
                    !props.is_empty(),
                    "fixed mod '{}' resolved empty for {}",
                    fm.code,
                    recipe.name
                );
            }
        }
    }

    #[test]
    fn craft_thresholds_validation_and_base_filtering() {
        let root = workspace_root();
        let src = FsDataSource::new(root.join("data"));
        let game_data = GameData::load(&src).expect("load game data");
        let resolver = GameDataResolver::new(&game_data, None, SaveVersion::D2R_3X);

        let mut thresholds = CraftThresholds::load(None).expect("load built-in craft.toml");
        let caster_belt = ALL_CRAFT_RECIPES
            .iter()
            .find(|r| r.slug() == "caster-belt")
            .expect("caster-belt");
        let fcr_mod = &caster_belt.fixed_mods[0];

        // User override can raise or disable (0 -> recipe min) a threshold.
        thresholds
            .merge_toml("[caster-belt]\nfcr = 10\n", "user override")
            .expect("merge raise");
        assert_eq!(thresholds.min_for_mod(caster_belt, fcr_mod), 10);
        thresholds
            .merge_toml("[caster-belt]\nfcr = 0\n", "user override")
            .expect("merge disable");
        assert_eq!(thresholds.min_for_mod(caster_belt, fcr_mod), 5);

        // Typos in recipe slug or mod key return clear errors.
        assert!(
            thresholds
                .merge_toml("[caster-ammy]\nfcr = 10\n", "typo")
                .is_err()
        );
        assert!(
            thresholds
                .merge_toml("[caster-belt]\nfaster_cast = 10\n", "typo")
                .is_err()
        );

        // At Lv 74, Caster Belt skips 2-row Light Belt and returns 4-row Sharkskin/Vampirefang Belt.
        let bases = crate::craft_recipes::resolve_recipe_bases(
            caster_belt,
            &resolver,
            74,
            false,
            false,
            Some("sor"),
        );
        assert!(!bases.is_empty());
        assert!(bases.iter().all(|b| b.belt_rows >= 4));

        // Safety Weapon excludes Amazon-only spears/javelins for Sorc and Act 2 Merc.
        let safety_wep = ALL_CRAFT_RECIPES
            .iter()
            .find(|r| r.slug() == "safety-weapon")
            .expect("safety-weapon");
        for (is_merc, cls) in [(true, None), (false, Some("sor"))] {
            let weps = crate::craft_recipes::resolve_recipe_bases(
                safety_wep, &resolver, 65, false, is_merc, cls,
            );
            assert!(!weps.is_empty());
            assert!(
                weps.iter()
                    .all(|w| resolver.item_type_class(&w.item_class).is_none()),
                "unexpected class-specific weapon base for merc={is_merc} cls={cls:?}"
            );
        }
    }

    #[test]
    fn merge_mod_labels_combines_duplicate_stats() {
        let parts = vec![
            "10% FCR".to_owned(),
            "+16% All Res".to_owned(),
            "+10% FCR".to_owned(),
        ];
        assert_eq!(merge_mod_labels(&parts), "20% FCR, +16% All Res");

        let gte_parts = vec![
            "≥15 Life".to_owned(),
            "≥2% LL".to_owned(),
            "+40 Life".to_owned(),
            "+5% LL".to_owned(),
        ];
        assert_eq!(merge_mod_labels(&gte_parts), "≥55 Life, ≥7% LL");
    }

    #[test]
    fn caster_amulet_keeps_both_cold_tab_and_full_sorc_skills() {
        let src = FsDataSource::new(workspace_root().join("data"));
        let game_data = GameData::load(&src).expect("load game data");
        let resolver = GameDataResolver::new(&game_data, None, SaveVersion::D2R_3X);
        let formulas = SkillFormulas::load(&src).expect("load skill formulas");
        let ctx = ExtractionContext {
            char_class: CharClass::Sorceress,
            char_level: 89,
            ..ExtractionContext::default()
        };
        let thresholds = CraftThresholds::default();
        let recipe = ALL_CRAFT_RECIPES
            .iter()
            .find(|r| r.slug() == "caster-amulet")
            .expect("caster-amulet");
        let base = resolver.get_item("amu").expect("amu");

        let env = CraftSynthEnv {
            resolver: &resolver,
            formulas: &formulas,
            ctx: &ctx,
            thresholds: &thresholds,
            char_level: 89,
            crafter_level: 89,
            gambler_level: 89,
            theoretical: true,
            p_min: 0.005,
        };
        let cands = generate_craft_candidates(recipe, base, &env);
        let cold2 = cands
            .iter()
            .find(|c| c.mods_label == "+2 Cold Skills")
            .expect("expected +2 Cold Skills candidate");
        let sorc2 = cands
            .iter()
            .find(|c| c.mods_label == "+2 Sorc Skills")
            .expect("expected +2 Sorc Skills candidate");

        assert_eq!(cold2.spec.stats.class_skills, 2);
        assert_eq!(cold2.spec.stats.full_class_skills, 0);
        assert_eq!(sorc2.spec.stats.class_skills, 2);
        assert_eq!(sorc2.spec.stats.full_class_skills, 2);
        // +2 Cold (either +2 Cold or +2 Sorc) is strictly easier to roll than +2 Sorc alone.
        assert!(cold2.prob_per_roll > sorc2.prob_per_roll);
        // +2 Sorc dominates +2 Cold in Stats (so it wins on tiebreaker).
        assert!(sorc2.spec.stats.dominates(cold2.spec.stats));
        assert!(!cold2.spec.stats.dominates(sorc2.spec.stats));
    }

    #[test]
    fn union_prob_deduplicates_nested_events_and_combines_distinct_paths() {
        let src = FsDataSource::new(workspace_root().join("data"));
        let game_data = GameData::load(&src).expect("load game data");
        let resolver = GameDataResolver::new(&game_data, None, SaveVersion::D2R_3X);
        let formulas = SkillFormulas::load(&src).expect("load skill formulas");
        let ctx = ExtractionContext {
            char_class: CharClass::Sorceress,
            char_level: 89,
            ..ExtractionContext::default()
        };
        let thresholds = CraftThresholds::default();
        let recipe = ALL_CRAFT_RECIPES
            .iter()
            .find(|r| r.slug() == "caster-amulet")
            .expect("caster-amulet");
        let base = resolver.get_item("amu").expect("amu");

        let env = CraftSynthEnv {
            resolver: &resolver,
            formulas: &formulas,
            ctx: &ctx,
            thresholds: &thresholds,
            char_level: 89,
            crafter_level: 89,
            gambler_level: 89,
            theoretical: true,
            p_min: 0.005,
        };
        let (cands, pool) = generate_craft_candidates_with_pool(recipe, base, &env);
        let cold2 = cands
            .iter()
            .find(|c| c.mods_label == "+2 Cold Skills")
            .expect("+2 Cold Skills");
        let sorc2 = cands
            .iter()
            .find(|c| c.mods_label == "+2 Sorc Skills")
            .expect("+2 Sorc Skills");

        // Nested events (+2 Sorc ⊆ +2 Cold): union must collapse to 1 path with cold2's probability.
        assert!(event_contains(&cold2.event, &sorc2.event));
        let (p_nested, n_nested) = union_prob_for_events(
            recipe,
            &pool,
            &[
                (&cold2.event, cold2.prob_per_roll),
                (&sorc2.event, sorc2.prob_per_roll),
            ],
        );
        assert_eq!(n_nested, 1);
        assert!((p_nested - cold2.prob_per_roll).abs() < 1e-12);

        // Distinct events (+2 Cold Skills vs +10% FCR): union must equal exact p1 + p2 - P(E1 ∩ E2).
        let fcr10 = cands
            .iter()
            .find(|c| c.mods_label == "+10% FCR" || c.mods_label == "10% FCR")
            .expect("+10% FCR");
        let p_inter = compute_intersection_prob(recipe, &pool, &cold2.event, &fcr10.event);
        assert!(p_inter > 0.0 && p_inter < cold2.prob_per_roll.min(fcr10.prob_per_roll));
        let (p_union, n_union) = union_prob_for_events(
            recipe,
            &pool,
            &[
                (&cold2.event, cold2.prob_per_roll),
                (&fcr10.event, fcr10.prob_per_roll),
            ],
        );
        assert_eq!(n_union, 2);
        let expected = cold2.prob_per_roll + fcr10.prob_per_roll - p_inter;
        assert!((p_union - expected).abs() < 1e-12);
        assert!(p_union > cold2.prob_per_roll.max(fcr10.prob_per_roll));
    }

    #[test]
    fn random_affix_floors_filter_blood_gloves_ias_and_boots_frw() {
        let src = FsDataSource::new(workspace_root().join("data"));
        let game_data = GameData::load(&src).expect("load game data");
        let resolver = GameDataResolver::new(&game_data, None, SaveVersion::D2R_3X);
        let formulas = SkillFormulas::load(&src).expect("load skill formulas");
        let ctx = ExtractionContext {
            char_class: CharClass::Paladin,
            char_level: 85,
            ..ExtractionContext::default()
        };

        // Built-in craft.toml enforces ias = 20 on [blood-gloves].
        let mut thresholds = CraftThresholds::load(None).expect("load built-in craft.toml");
        let blood_gloves = ALL_CRAFT_RECIPES
            .iter()
            .find(|r| r.slug() == "blood-gloves")
            .expect("blood-gloves");
        let base_gloves = resolver.get_item("uvg").expect("uvg");
        let env = CraftSynthEnv {
            resolver: &resolver,
            formulas: &formulas,
            ctx: &ctx,
            thresholds: &thresholds,
            char_level: 85,
            crafter_level: 85,
            gambler_level: 85,
            theoretical: true,
            p_min: 0.005,
        };
        let glove_cands = generate_craft_candidates(blood_gloves, base_gloves, &env);
        assert!(!glove_cands.is_empty());
        assert!(glove_cands.iter().all(|c| c.spec.stats.ias >= 20));

        // User overlay frw = 30 on [blood-boots] filters out <30% FRW candidates.
        thresholds
            .merge_toml("[blood-boots]\nfrw = 30\n", "user-test")
            .expect("valid frw floor");
        let blood_boots = ALL_CRAFT_RECIPES
            .iter()
            .find(|r| r.slug() == "blood-boots")
            .expect("blood-boots");
        let base_boots = resolver.get_item("xtb").expect("xtb");
        let env_boots = CraftSynthEnv {
            resolver: &resolver,
            formulas: &formulas,
            ctx: &ctx,
            thresholds: &thresholds,
            char_level: 85,
            crafter_level: 85,
            gambler_level: 85,
            theoretical: true,
            p_min: 0.005,
        };
        let boot_cands = generate_craft_candidates(blood_boots, base_boots, &env_boots);
        assert!(!boot_cands.is_empty());
        assert!(boot_cands.iter().all(|c| c.spec.stats.frw >= 30));

        // Middle-tier floor frw = 20 retains the +20% FRW tier alongside +30% FRW.
        thresholds
            .merge_toml("[blood-boots]\nfrw = 20\n", "user-test-20")
            .expect("valid frw 20 floor");
        let env_boots_20 = CraftSynthEnv {
            resolver: &resolver,
            formulas: &formulas,
            ctx: &ctx,
            thresholds: &thresholds,
            char_level: 85,
            crafter_level: 85,
            gambler_level: 85,
            theoretical: true,
            p_min: 0.005,
        };
        let boot_cands_20 = generate_craft_candidates(blood_boots, base_boots, &env_boots_20);
        assert!(boot_cands_20.iter().all(|c| c.spec.stats.frw >= 20));
        assert!(boot_cands_20.iter().any(|c| c.spec.stats.frw == 20));
    }

    #[test]
    fn crafted_paladin_shield_block_matches_raw_armor_txt_without_double_count() {
        let data_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data");
        let source = FsDataSource::new(&data_dir);
        let gd = GameData::load(&source).expect("game data");
        let resolver = GameDataResolver::new(&gd, None, SaveVersion::D2R_3X);
        let formulas = SkillFormulas::load(&source).expect("skill formulas");
        let thresholds = CraftThresholds::default();

        // Monarch (`uit`) has Armor.txt block = 22. Engine adds class_block_bonus (+30 Pal / +20 Sorc),
        // so build_crafted_item_spec must store raw base.block (22) without adding +10 for Paladin.
        let base_monarch = resolver.get_item("uit").expect("Monarch base");
        assert_eq!(base_monarch.block, 22);

        let pal_ctx = ExtractionContext {
            char_class: CharClass::Paladin,
            char_level: 85,
            ..Default::default()
        };
        let env = CraftSynthEnv {
            resolver: &resolver,
            formulas: &formulas,
            ctx: &pal_ctx,
            thresholds: &thresholds,
            char_level: 85,
            crafter_level: 85,
            gambler_level: 85,
            theoretical: true,
            p_min: 0.005,
        };
        let spec = build_crafted_item_spec(
            "Test Crafted Monarch".to_owned(),
            base_monarch,
            CraftSlot::Shield,
            &[],
            &env,
        );
        assert_eq!(spec.stats.block_pct, 22);
    }

    #[test]
    fn side_pool_prob_hit_targets_3_draws_matches_exact_enumeration() {
        // Skewed group weights where avg_group_weight approximation previously had ~2% error.
        let weights: [(i32, f64); 5] = [(1, 1.0), (2, 4.0), (3, 10.0), (4, 25.0), (5, 60.0)];
        let w: f64 = weights.iter().map(|&(_, v)| v).sum();
        let pool = SidePool {
            affixes: Vec::new(),
            group_weights: weights.into_iter().collect(),
            total_weight: w,
            avg_group_weight: w / weights.len() as f64,
        };

        // Brute-force enumerate all ordered 3-tuples of distinct groups.
        let mut exact_k1 = 0.0;
        let mut exact_k2 = 0.0;
        let q1 = 1.0; // full group 1
        let q2 = 2.0; // half of group 2 (weight 4.0)
        for &(ga, wa) in &weights {
            for &(gb, wb) in &weights {
                if gb == ga {
                    continue;
                }
                for &(gc, wc) in &weights {
                    if gc == ga || gc == gb {
                        continue;
                    }
                    let p_seq = (wa / w) * (wb / (w - wa)) * (wc / (w - wa - wb));
                    if ga == 1 || gb == 1 || gc == 1 {
                        exact_k1 += p_seq * (q1 / 1.0);
                    }
                    if (ga == 1 || gb == 1 || gc == 1) && (ga == 2 || gb == 2 || gc == 2) {
                        exact_k2 += p_seq * (q1 / 1.0) * (q2 / 4.0);
                    }
                }
            }
        }

        let got_k1 = pool.prob_hit_targets(&[(1, q1)], 3);
        let got_k2 = pool.prob_hit_targets(&[(1, q1), (2, q2)], 3);
        assert!(
            (got_k1 - exact_k1).abs() < 1e-12,
            "k=1 n=3 mismatch: got={got_k1}, exact={exact_k1}"
        );
        assert!(
            (got_k2 - exact_k2).abs() < 1e-12,
            "k=2 n=3 mismatch: got={got_k2}, exact={exact_k2}"
        );
    }
}
