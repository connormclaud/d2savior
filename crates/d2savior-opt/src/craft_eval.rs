//! Multi-threaded evaluation and preset orchestration for Horadric Cube crafting optimization.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use d2savior_core::d2s_struct::D2SStruct;
use d2savior_core::resolver::GameDataResolver;
use d2savior_core::stash::SharedStash;
use d2savior_core::stats::current_difficulty;
use engine::{
    BuildConstraints, BuildResult, CharmSpec, EngineError, ItemSpec, evaluate_build_core,
    optimize_builds_core, optimize_builds_first_improvement,
    optimize_builds_first_improvement_until, optimize_builds_with_baseline, score_of_result_core,
};

use crate::common::{
    KeepGearSpec, TargetType, effective_char_level, parse_keep_gear, validate_supported_class,
};
use crate::craft_affixes::{
    BaseCraftPool, CraftCandidate, CraftEvent, CraftSynthEnv, event_contains,
    generate_craft_candidates_with_pool, required_prob_per_roll, union_prob_for_events,
};
use crate::craft_recipes::{
    ALL_CRAFT_RECIPES, CraftFamily, CraftRecipe, CraftSlot, CraftThresholds, OwnedCraftMats,
    resolve_recipe_bases,
};
use crate::craft_report::{CraftReport, CraftTargetEval, PresetCraftReport, RecipeUpgradeResult};
use crate::extract::{ExtractPoolOptions, extract_pool_with_context, resolve_extraction_context};
use crate::merc::{
    MercOptimizeOptions, MercTarget, drop_unowned_auto_infinity, filter_items_for_merc_preset,
    merc_extraction_context, resolve_merc_presets, validate_act2_merc,
};
use crate::monsters::MonsterTable;
use crate::presets::ConstraintOverrides;
use crate::profiles::{
    OptimizeInputs, ProfileError, SocketPresetOptions, engine_class, resolve_socket_presets,
};
use crate::skill_tables::{SkillFormulas, SkillOverride};

/// Default number of craft rolls in the probability budget.
pub const DEFAULT_CRAFT_ROLLS: usize = 50;
/// Default confidence level (0..1) for hitting a target roll within `DEFAULT_CRAFT_ROLLS`.
pub const DEFAULT_CRAFT_CONFIDENCE: f64 = 0.65;

/// Options for [`optimize_crafts`].
#[derive(Debug, Clone)]
pub struct CraftOptimizeOptions<'a> {
    pub build: &'a str,
    pub max_charm_slots: i32,
    pub limit: usize,
    pub keep_equipped: KeepGearSpec,
    pub targets: Option<i32>,
    pub target_type: Option<TargetType>,
    pub monsters: Option<&'a MonsterTable>,
    pub merc_target: Option<MercTarget>,
    pub left_skill: Option<SkillOverride>,
    pub right_skill: Option<SkillOverride>,
    pub overrides: Option<&'a ConstraintOverrides>,
    pub theoretical: bool,
    pub level: Option<i32>,
    /// Override character level used for Horadric Cube crafting (`floor(clvl/2)`).
    pub crafter_level: Option<i32>,
    /// Override character level used for gambling magic bases (`[glvl-5, glvl+4]`).
    pub gambler_level: Option<i32>,
    pub rolls: usize,
    pub confidence: f64,
    pub families: &'a [CraftFamily],
    pub slots: &'a [CraftSlot],
    pub merc: bool,
    pub required_auras: u32,
    pub include_merc_procs: bool,
    pub exclude_equipped: &'a [String],
    pub include_merc_equipped: bool,
    pub ignore_ids: &'a [u32],
    pub user_presets_dir: Option<&'a Path>,
    pub craft_config_path: Option<&'a Path>,
}

impl Default for CraftOptimizeOptions<'_> {
    fn default() -> Self {
        Self {
            build: "all",
            max_charm_slots: 23,
            limit: 5,
            keep_equipped: KeepGearSpec::None,
            targets: None,
            target_type: None,
            monsters: None,
            merc_target: None,
            left_skill: None,
            right_skill: None,
            overrides: None,
            theoretical: false,
            level: None,
            crafter_level: None,
            gambler_level: None,
            rolls: DEFAULT_CRAFT_ROLLS,
            confidence: DEFAULT_CRAFT_CONFIDENCE,
            families: &[],
            slots: &[],
            merc: false,
            required_auras: 0,
            include_merc_procs: true,
            exclude_equipped: &[],
            include_merc_equipped: true,
            ignore_ids: &[],
            user_presets_dir: None,
            craft_config_path: None,
        }
    }
}

const fn score_tuple_to_array(
    t: (i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32),
) -> [i64; 11] {
    [
        t.0 as i64,
        t.1 as i64,
        t.2 as i64,
        t.3 as i64,
        t.4 as i64,
        t.5 as i64,
        t.6 as i64,
        t.7 as i64,
        t.8 as i64,
        t.9 as i64,
        t.10 as i64,
    ]
}

fn extra_improvement_key(res: &BuildResult) -> [i64; 9] {
    [
        res.dps.round() as i64,
        i64::from(res.mf),
        i64::from(res.fr_raw + res.lr_raw + res.cr_raw + res.pr_raw),
        i64::from(res.life_bo),
        i64::from(res.mana_bo),
        i64::from(res.fhr_bp),
        i64::from(res.fcr_bp),
        i64::from(res.ias_bp),
        i64::from(res.gear_defense),
    ]
}

fn slot_excluded_for_craft(craft_slot: CraftSlot, item_slot: &str) -> bool {
    match craft_slot {
        CraftSlot::Weapon => matches!(item_slot, "weapon" | "weapon2h"),
        CraftSlot::Shield => matches!(item_slot, "shield" | "weapon2h"),
        CraftSlot::Ring => false, // Keep existing rings so 1 crafted ring pairs with 1 existing ring.
        other => item_slot == other.engine_slot(),
    }
}

fn merge_into_super_item(sup: &mut ItemSpec, s: &ItemSpec) {
    sup.stats = sup.stats.max_each(s.stats);
    sup.req_str = sup.req_str.min(s.req_str);
    sup.req_dex = sup.req_dex.min(s.req_dex);
    sup.wep_phys_2x = sup.wep_phys_2x.max(s.wep_phys_2x);
    sup.wsm = sup.wsm.min(s.wsm);
    sup.wep_str_pct = sup.wep_str_pct.max(s.wep_str_pct);
    sup.wep_dex_pct = sup.wep_dex_pct.max(s.wep_dex_pct);
    sup.can_zeal = sup.can_zeal || s.can_zeal;
    sup.splash_fire = sup.splash_fire || s.splash_fire;
    sup.splash_fire_2x = sup.splash_fire_2x.max(s.splash_fire_2x);
}

/// Build synthetic "super-item(s)" that component-wise dominate every candidate in
/// `eligible_indices` (maximum of every positive stat, minimum Str/Dex/WSM, maximum weapon damage).
///
/// For weapons, candidates are partitioned by `(slot, wclass)` so 1H vs 2H and distinct IAS frame
/// tables are never unsafely merged into a single super-item.
fn build_super_items(
    slot: CraftSlot,
    cands: &[CraftCandidate],
    eligible_indices: &[usize],
) -> Vec<ItemSpec> {
    if eligible_indices.is_empty() {
        return Vec::new();
    }
    if slot != CraftSlot::Weapon {
        let mut sup = cands[eligible_indices[0]].spec.clone();
        sup.name = "__craft_super_item__".to_owned();
        sup.canonical_name = sup.name.clone();
        sup.loc = "Crafted".to_owned();
        for &idx in &eligible_indices[1..] {
            merge_into_super_item(&mut sup, &cands[idx].spec);
        }
        return vec![sup];
    }

    let mut buckets: std::collections::BTreeMap<(String, String), ItemSpec> =
        std::collections::BTreeMap::new();
    for &idx in eligible_indices {
        let s = &cands[idx].spec;
        let key = (s.slot.as_str().to_owned(), format!("{:?}", s.wclass));
        match buckets.get_mut(&key) {
            Some(sup) => merge_into_super_item(sup, s),
            None => {
                let mut sup = s.clone();
                sup.name = format!("__craft_super_{}_{}__", key.0, key.1);
                sup.canonical_name = sup.name.clone();
                sup.loc = "Crafted".to_owned();
                buckets.insert(key, sup);
            }
        }
    }
    buckets.into_values().collect()
}

fn stats_sort_sum(s: engine::Stats) -> i64 {
    let skills = i64::from(s.all_skills)
        + i64::from(s.class_skills)
        + i64::from(s.blizz_skills)
        + i64::from(s.cm_skills)
        + i64::from(s.primary_skill)
        + i64::from(s.action_skill_bonus)
        + i64::from(s.aura_skill_bonus);
    let key_mods = i64::from(s.fcr)
        + i64::from(s.fhr)
        + i64::from(s.frw)
        + i64::from(s.ias)
        + i64::from(s.cb)
        + i64::from(s.ds)
        + i64::from(s.ow)
        + i64::from(s.pdr_pct)
        + i64::from(s.life_leech)
        + i64::from(s.block_pct)
        + i64::from(s.cold_dmg_pct)
        + i64::from(s.cold_pierce);
    let res = i64::from(s.fr) + i64::from(s.lr) + i64::from(s.cr) + i64::from(s.pr);
    let life_stats = i64::from(s.life)
        + i64::from(s.vit) * 2
        + i64::from(s.str_bonus) * 2
        + i64::from(s.dex_bonus) * 2;
    let dmg = i64::from(s.off_ed)
        + i64::from(s.flat_phys_2x.raw())
        + i64::from(s.flat_fire_2x.raw())
        + i64::from(s.flat_elem_2x.raw());
    let misc = i64::from(s.mana)
        + i64::from(s.ene)
        + i64::from(s.ar) / 10
        + i64::from(s.ar_pct)
        + i64::from(s.defense) / 10
        + i64::from(s.dr_flat)
        + i64::from(s.mdr)
        + i64::from(s.belt_slots)
        + i64::from(s.full_class_skills);
    skills * 1000 + key_mods * 20 + i64::from(s.mf) * 10 + res * 3 + life_stats * 2 + dmg * 2 + misc
}

/// Prune `eligible_indices` to the mode-aware stat-Pareto frontier for `c1`, capped to
/// `MAX_CRAFT_FRONTIER`. Returns `(frontier_indices, was_truncated)`.
fn stat_pareto_prune_indices(
    cands: &[CraftCandidate],
    eligible_indices: &[usize],
    c1: &BuildConstraints,
) -> (Vec<usize>, bool) {
    if eligible_indices.len() <= 1 {
        return (eligible_indices.to_vec(), false);
    }
    let projected: Vec<engine::Stats> = eligible_indices
        .iter()
        .map(|&i| cands[i].spec.stats.for_mode(c1))
        .collect();
    let sums: Vec<i64> = projected.iter().map(|&s| stats_sort_sum(s)).collect();
    let tie_scores: Vec<(i32, i32)> = eligible_indices
        .iter()
        .map(|&i| {
            let r = cands[i].spec.stats;
            (r.life + r.vit * 2, r.mana + r.ene * 2)
        })
        .collect();
    let mut order: Vec<usize> = (0..eligible_indices.len()).collect();
    order.sort_by(|&a, &b| {
        let ia = eligible_indices[a];
        let ib = eligible_indices[b];
        sums[b]
            .cmp(&sums[a])
            .then_with(|| cands[ib].spec.wep_phys_2x.cmp(&cands[ia].spec.wep_phys_2x))
            .then_with(|| cands[ia].spec.req_str.cmp(&cands[ib].spec.req_str))
            .then_with(|| cands[ia].spec.req_dex.cmp(&cands[ib].spec.req_dex))
            .then_with(|| tie_scores[b].cmp(&tie_scores[a]))
            .then_with(|| cands[ib].prob_per_roll.total_cmp(&cands[ia].prob_per_roll))
    });

    let mut kept_pos: Vec<usize> = Vec::new();
    for pos in order {
        let idx = eligible_indices[pos];
        let c = &cands[idx];
        let st = projected[pos];
        let has_mf = c.spec.stats.mf > 0;
        let dominated = kept_pos.iter().any(|&k_pos| {
            let k_idx = eligible_indices[k_pos];
            let k = &cands[k_idx];
            let k_mf = k.spec.stats.mf > 0;
            k_mf == has_mf
                && k.spec.slot == c.spec.slot
                && k.spec.wclass == c.spec.wclass
                && k.spec.req_str <= c.spec.req_str
                && k.spec.req_dex <= c.spec.req_dex
                && k.spec.wep_phys_2x >= c.spec.wep_phys_2x
                && k.spec.wsm <= c.spec.wsm
                && k.spec.wep_str_pct >= c.spec.wep_str_pct
                && k.spec.wep_dex_pct >= c.spec.wep_dex_pct
                && k.spec.stats.belt_slots >= c.spec.stats.belt_slots
                && projected[k_pos].dominates(st)
        });
        if !dominated {
            kept_pos.push(pos);
        }
    }
    const MAX_CRAFT_FRONTIER: usize = 64;
    let was_truncated = kept_pos.len() > MAX_CRAFT_FRONTIER;
    if was_truncated {
        kept_pos.truncate(MAX_CRAFT_FRONTIER);
    }
    (
        kept_pos.into_iter().map(|p| eligible_indices[p]).collect(),
        was_truncated,
    )
}

/// Shared preset-level inputs for evaluating craft recipes.
struct PresetEvalContext<'a> {
    base_items: &'a [ItemSpec],
    charms: &'a [CharmSpec],
    c1: &'a BuildConstraints,
    baseline: Option<&'a BuildResult>,
    base_keys: Option<([i64; 11], [i64; 9])>,
    inner_workers: usize,
}

/// Evaluate a slice of crafted candidates for one recipe against `baseline`.
///
/// Returns `Ok(Some(eval))` if a single crafted candidate strictly improves upon `baseline`
/// (or unlocks feasibility when `baseline` is `None`).
/// Check whether any synthetic `super_item` strictly beats `baseline` (or unlocks feasibility),
/// returning its winning [`BuildResult`] so downstream steps can reuse its partner gear loadout.
fn super_items_beat_baseline(
    slot: CraftSlot,
    super_items: Vec<ItemSpec>,
    eval_ctx: &PresetEvalContext<'_>,
) -> Result<Option<BuildResult>, ProfileError> {
    if super_items.is_empty() {
        return Ok(None);
    }
    let base_without_slot: Vec<ItemSpec> = eval_ctx
        .base_items
        .iter()
        .filter(|it| !slot_excluded_for_craft(slot, it.slot.as_str()))
        .cloned()
        .collect();

    for super_item in super_items {
        let mut combined = base_without_slot.clone();
        combined.push(super_item);

        let res_list = optimize_builds_first_improvement(
            &combined,
            eval_ctx.charms,
            eval_ctx.c1,
            eval_ctx.baseline,
        )
        .map_err(ProfileError::Engine)?;
        if let Some(res) = res_list.into_iter().next()
            && res.items.iter().any(|it| it.loc == "Crafted")
        {
            let score_key = score_tuple_to_array(
                score_of_result_core(&res, eval_ctx.c1).map_err(ProfileError::Engine)?,
            );
            let extra_key = extra_improvement_key(&res);
            if eval_ctx
                .base_keys
                .is_none_or(|(b_score, b_extra)| (score_key, extra_key) > (b_score, b_extra))
            {
                return Ok(Some(res));
            }
        }
    }
    Ok(None)
}

/// Fast check whether a `BuildResult` from `evaluate_build_core` satisfies hard constraints in `c`.
fn result_meets_hard_constraints(res: &BuildResult, c: &BuildConstraints) -> bool {
    let total_str = c.character.base_str + res.gear_str + res.charm_str;
    let total_dex = c.character.base_dex + res.gear_dex + res.charm_dex;
    let reqs_ok = if c.character.respec_stat_budget > 0 {
        true
    } else {
        res.items.iter().all(|it| {
            let eff_s = if it.req_str > 0 {
                it.req_str + it.stats.str_bonus.max(0)
            } else {
                0
            };
            let eff_d = if it.req_dex > 0 {
                it.req_dex + it.stats.dex_bonus.max(0)
            } else {
                0
            };
            eff_s <= total_str && eff_d <= total_dex
        })
    };
    let aura_mask = res
        .items
        .iter()
        .fold(0u32, |acc, it| acc | it.stats.aura_mask);
    let ctc_lifetap_pct: i32 = res.items.iter().map(|it| it.stats.ctc_lifetap_pct).sum();
    reqs_ok
        && (aura_mask & c.required_auras) == c.required_auras
        && (res.gear_flags & c.required_flags) == c.required_flags
        && res.fcr >= c.min_fcr
        && res.fhr >= c.min_fhr
        && res.frw >= c.min_frw
        && res.ias >= c.min_ias
        && res.cb >= c.min_cb
        && res.ow >= c.min_ow
        && res.life_leech >= c.min_ll
        && ctc_lifetap_pct >= c.min_lifetap_ctc
        && res.pdr_pct >= c.min_pdr
        && res.fire_abs_pct >= c.min_fire_abs
        && res.mf >= c.min_mf
        && res.fr >= c.min_fr
        && res.lr >= c.min_lr
        && res.cr >= c.min_cr
        && res.pr >= c.effective_min_pr()
        && (!c.require_cbf || res.cbf)
        && res.block_pct >= c.min_block
        && (c.min_dps <= 0 || res.dps >= f64::from(c.min_dps))
}

/// Fast microsecond backward pass: test `cands[0..upper_exclusive]` against known winning 9-slot
/// partner loadouts (`baseline`, `realistic_target`, `super_item`) using `evaluate_build_core`.
///
/// Returns the smallest (highest-probability) index `i < upper_exclusive` that beats `baseline`
/// on one of those partner loadouts, allowing the exact binary search to shrink `hi` to `i - 1`.
struct PreparedRecipe {
    recipe: &'static CraftRecipe,
    cands: Vec<CraftCandidate>,
    base_pools: HashMap<String, BaseCraftPool>,
    owned_status: Option<String>,
}

fn build_partner_templates<'a>(
    recipe: &CraftRecipe,
    partners: &[&'a BuildResult],
) -> Vec<(Vec<ItemSpec>, &'a [CharmSpec])> {
    let mut templates: Vec<(Vec<ItemSpec>, &'a [CharmSpec])> = Vec::new();
    for p in partners {
        if recipe.slot == CraftSlot::Ring {
            let ring_positions: Vec<usize> = p
                .items
                .iter()
                .enumerate()
                .filter(|(_, it)| it.slot.as_str() == "ring")
                .map(|(idx, _)| idx)
                .collect();
            for &r_pos in &ring_positions {
                let mut others: Vec<ItemSpec> = p
                    .items
                    .iter()
                    .enumerate()
                    .filter(|&(idx, _)| idx != r_pos)
                    .map(|(_, it)| it.clone())
                    .collect();
                others.reserve(1);
                templates.push((others, &p.charms));
            }
        } else {
            let mut others: Vec<ItemSpec> = p
                .items
                .iter()
                .filter(|it| !slot_excluded_for_craft(recipe.slot, it.slot.as_str()))
                .cloned()
                .collect();
            others.reserve(1);
            templates.push((others, &p.charms));
        }
    }
    templates
}

fn eval_cand_with_templates(
    cand: &CraftCandidate,
    templates: &[(Vec<ItemSpec>, &[CharmSpec])],
    eval_ctx: &PresetEvalContext<'_>,
) -> Option<CraftTargetEval> {
    let c1 = eval_ctx.c1;
    if !c1.allow_mf && cand.spec.stats.mf > 0 {
        return None;
    }
    for (others, charms) in templates {
        let mut trial = others.clone();
        if cand.spec.slot.as_str() == "weapon2h" {
            trial.retain(|it| it.slot.as_str() != "shield");
        }
        trial.push(cand.spec.clone());
        let Ok(res) = evaluate_build_core(&trial, charms, c1) else {
            continue;
        };
        if !result_meets_hard_constraints(&res, c1) {
            continue;
        }
        let Ok(sc) = score_of_result_core(&res, c1) else {
            continue;
        };
        let score_key = score_tuple_to_array(sc);
        let extra_key = extra_improvement_key(&res);
        if eval_ctx
            .base_keys
            .is_none_or(|(b_score, b_extra)| (score_key, extra_key) > (b_score, b_extra))
        {
            return Some(CraftTargetEval {
                candidate: cand.clone(),
                result: res,
                unlocked_feasibility: eval_ctx.baseline.is_none(),
                score_key,
                extra_key,
            });
        }
    }
    None
}

fn find_fast_partner_upgrade(
    recipe: &CraftRecipe,
    cands: &[CraftCandidate],
    upper_exclusive: usize,
    partners: &[&BuildResult],
    eval_ctx: &PresetEvalContext<'_>,
) -> Option<(usize, CraftTargetEval)> {
    if upper_exclusive == 0 || partners.is_empty() {
        return None;
    }
    let templates = build_partner_templates(recipe, partners);
    if templates.is_empty() {
        return None;
    }
    for (idx, cand) in cands.iter().enumerate().take(upper_exclusive) {
        if let Some(ev) = eval_cand_with_templates(cand, &templates, eval_ctx) {
            return Some((idx, ev));
        }
    }
    None
}

/// Compute analytical inclusion-exclusion union probability across minimal winning candidates
/// on `target_base_code`. Uses fast partner checks first, then a bounded number of early-exit
/// solver probes for remaining non-contained candidates.
#[allow(clippy::too_many_arguments)]
fn compute_any_upgrade_prob(
    recipe: &'static CraftRecipe,
    cands: &[CraftCandidate],
    base_pools: &HashMap<String, BaseCraftPool>,
    target_base_code: &str,
    initial_winner_idxs: &[usize],
    partners: &[&BuildResult],
    failed_cache: &std::collections::HashSet<usize>,
    p_min: f64,
    eval_ctx: &PresetEvalContext<'_>,
) -> Result<(f64, usize), ProfileError> {
    let Some(pool) = base_pools.get(target_base_code) else {
        let max_p = initial_winner_idxs
            .iter()
            .map(|&i| cands[i].prob_per_roll)
            .fold(0.0_f64, f64::max);
        return Ok((max_p, usize::from(!initial_winner_idxs.is_empty())));
    };

    let mut winner_idxs: Vec<usize> = Vec::new();
    for &idx in initial_winner_idxs {
        if cands[idx].base_code == target_base_code && !winner_idxs.contains(&idx) {
            winner_idxs.push(idx);
        }
    }

    let templates = build_partner_templates(recipe, partners);
    if !templates.is_empty() {
        for (idx, cand) in cands.iter().enumerate() {
            if cand.base_code != target_base_code
                || winner_idxs.contains(&idx)
                || failed_cache.contains(&idx)
            {
                continue;
            }
            if winner_idxs
                .iter()
                .any(|&w| event_contains(&cands[w].event, &cand.event))
            {
                continue;
            }
            if eval_cand_with_templates(cand, &templates, eval_ctx).is_some() {
                winner_idxs.push(idx);
            }
        }
    }

    let base_without_slot: Vec<ItemSpec> = eval_ctx
        .base_items
        .iter()
        .filter(|it| !slot_excluded_for_craft(recipe.slot, it.slot.as_str()))
        .cloned()
        .collect();
    let mut trial = Vec::with_capacity(base_without_slot.len() + 1);
    let mut extra_probes = 0usize;
    const MAX_UNION_PROBES: usize = 12;
    let probe_floor = p_min * 0.1;
    for (idx, cand) in cands.iter().enumerate() {
        if extra_probes >= MAX_UNION_PROBES || cand.prob_per_roll < probe_floor {
            break;
        }
        if cand.base_code != target_base_code
            || winner_idxs.contains(&idx)
            || failed_cache.contains(&idx)
            || (!eval_ctx.c1.allow_mf && cand.spec.stats.mf > 0)
        {
            continue;
        }
        if winner_idxs
            .iter()
            .any(|&w| event_contains(&cands[w].event, &cand.event))
        {
            continue;
        }
        extra_probes += 1;
        trial.clear();
        trial.extend_from_slice(&base_without_slot);
        trial.push(cand.spec.clone());
        let res_list = optimize_builds_first_improvement(
            &trial,
            eval_ctx.charms,
            eval_ctx.c1,
            eval_ctx.baseline,
        )
        .map_err(ProfileError::Engine)?;
        if eval_single_result(idx, cand, res_list.into_iter().next(), eval_ctx)?.is_some() {
            winner_idxs.push(idx);
        }
    }

    let events: Vec<(&CraftEvent, f64)> = winner_idxs
        .iter()
        .map(|&i| (&cands[i].event, cands[i].prob_per_roll))
        .collect();
    Ok(union_prob_for_events(recipe, pool, &events))
}

/// Evaluate a slice of crafted candidates for one recipe against `baseline`.
///
/// When `run_super_check` is `true`, first tests synthetic "super-item(s)" (component-wise
/// max of all eligible candidates, partitioned by `(slot, wclass)` for weapons) to reject
/// non-improving recipes quickly.
/// Returns `Ok((Some((chosen_cand_idx, eval, super_result)), was_truncated))` on improvement.
#[allow(clippy::type_complexity)]
fn eval_candidate_slice(
    recipe: &CraftRecipe,
    cands: &[CraftCandidate],
    eval_ctx: &PresetEvalContext<'_>,
    run_super_check: bool,
    first_improvement_only: bool,
    failed_cache: Option<&mut std::collections::HashSet<usize>>,
) -> Result<(Option<(usize, CraftTargetEval, Option<BuildResult>)>, bool), ProfileError> {
    if cands.is_empty() {
        return Ok((None, false));
    }

    let eligible_indices: Vec<usize> = (0..cands.len())
        .filter(|&i| {
            (eval_ctx.c1.allow_mf || cands[i].spec.stats.mf == 0)
                && failed_cache.as_ref().is_none_or(|fc| !fc.contains(&i))
        })
        .collect();
    if eligible_indices.is_empty() {
        return Ok((None, false));
    }

    let (frontier_indices, was_truncated) =
        stat_pareto_prune_indices(cands, &eligible_indices, eval_ctx.c1);
    let mut super_res = None;
    if run_super_check && frontier_indices.len() > 1 {
        let Some(sr) = super_items_beat_baseline(
            recipe.slot,
            build_super_items(recipe.slot, cands, &eligible_indices),
            eval_ctx,
        )?
        else {
            return Ok((None, false));
        };
        super_res = Some(sr);
    }

    let base_without_slot: Vec<ItemSpec> = eval_ctx
        .base_items
        .iter()
        .filter(|it| !slot_excluded_for_craft(recipe.slot, it.slot.as_str()))
        .cloned()
        .collect();

    let best_out = if frontier_indices.len() == 1 {
        let idx = frontier_indices[0];
        let mut combined = base_without_slot;
        combined.push(cands[idx].spec.clone());
        let res_list = if first_improvement_only {
            optimize_builds_first_improvement(
                &combined,
                eval_ctx.charms,
                eval_ctx.c1,
                eval_ctx.baseline,
            )
        } else {
            optimize_builds_with_baseline(
                &combined,
                eval_ctx.charms,
                eval_ctx.c1,
                eval_ctx.baseline,
            )
        }
        .map_err(ProfileError::Engine)?;
        let out = eval_single_result(idx, &cands[idx], res_list.into_iter().next(), eval_ctx)?;
        if out.is_none()
            && first_improvement_only
            && let Some(fc) = failed_cache
        {
            fc.insert(idx);
        }
        out
    } else if first_improvement_only {
        // Evaluate each frontier candidate individually (exact 1-item suffix bounds, no cross-item
        // FCR/Skills bloat) in ascending candidate-index order (highest probability first).
        // As soon as any thread hits at `cand_idx`, all higher-index candidates abort mid-DFS.
        let mut ordered = frontier_indices.clone();
        ordered.sort_unstable();
        let workers = eval_ctx.inner_workers.min(ordered.len()).max(1);
        let next_pos = AtomicUsize::new(0);
        let best_idx = AtomicUsize::new(usize::MAX);
        let best_eval: Mutex<Option<(usize, CraftTargetEval)>> = Mutex::new(None);
        let newly_failed: Mutex<Vec<usize>> = Mutex::new(Vec::new());
        let err_slot: Mutex<Option<ProfileError>> = Mutex::new(None);

        let run_worker = || {
            let _seq = engine::sequential_search_guard();
            let mut trial = Vec::with_capacity(base_without_slot.len() + 1);
            loop {
                let pos = next_pos.fetch_add(1, Ordering::Relaxed);
                if pos >= ordered.len() {
                    break;
                }
                let cand_idx = ordered[pos];
                if cand_idx >= best_idx.load(Ordering::Relaxed) {
                    break;
                }
                trial.clear();
                trial.extend_from_slice(&base_without_slot);
                trial.push(cands[cand_idx].spec.clone());
                let res_list = match optimize_builds_first_improvement_until(
                    &trial,
                    eval_ctx.charms,
                    eval_ctx.c1,
                    eval_ctx.baseline,
                    &mut || best_idx.load(Ordering::Relaxed) < cand_idx,
                ) {
                    Ok(r) => r,
                    Err(EngineError::Interrupted) => continue,
                    Err(e) => {
                        if let Ok(mut guard) = err_slot.lock()
                            && guard.is_none()
                        {
                            *guard = Some(ProfileError::Engine(e));
                        }
                        break;
                    }
                };
                match eval_single_result(
                    cand_idx,
                    &cands[cand_idx],
                    res_list.into_iter().next(),
                    eval_ctx,
                ) {
                    Ok(Some((idx, ev))) => {
                        best_idx.fetch_min(idx, Ordering::Relaxed);
                        if let Ok(mut guard) = best_eval.lock()
                            && guard.as_ref().is_none_or(|(prev, _)| idx < *prev)
                        {
                            *guard = Some((idx, ev));
                        }
                    }
                    Ok(None) => {
                        if let Ok(mut fg) = newly_failed.lock() {
                            fg.push(cand_idx);
                        }
                    }
                    Err(e) => {
                        if let Ok(mut guard) = err_slot.lock()
                            && guard.is_none()
                        {
                            *guard = Some(e);
                        }
                        break;
                    }
                }
            }
        };

        if workers == 1 {
            run_worker();
        } else {
            std::thread::scope(|scope| {
                for _ in 0..workers {
                    scope.spawn(run_worker);
                }
            });
        }
        if let Some(e) = err_slot.into_inner().unwrap_or(None) {
            return Err(e);
        }
        if let Some(fc) = failed_cache {
            for idx in newly_failed.into_inner().unwrap_or_default() {
                fc.insert(idx);
            }
        }
        best_eval.into_inner().unwrap_or(None)
    } else {
        // Evaluate each frontier candidate individually (exact 1-item suffix bounds) in parallel,
        // dynamically raising the shared baseline score floor as stronger builds are found.
        let workers = eval_ctx.inner_workers.min(frontier_indices.len()).max(1);
        let next_pos = AtomicUsize::new(0);
        let best_state: Mutex<Option<(usize, CraftTargetEval)>> = Mutex::new(None);
        let best_floor: Mutex<Option<BuildResult>> = Mutex::new(eval_ctx.baseline.cloned());
        let err_slot: Mutex<Option<ProfileError>> = Mutex::new(None);

        let run_worker = || {
            let _seq = engine::sequential_search_guard();
            let mut trial = Vec::with_capacity(base_without_slot.len() + 1);
            loop {
                let pos = next_pos.fetch_add(1, Ordering::Relaxed);
                if pos >= frontier_indices.len() {
                    break;
                }
                let cand_idx = frontier_indices[pos];
                let floor_snap = best_floor.lock().ok().and_then(|g| g.clone());
                trial.clear();
                trial.extend_from_slice(&base_without_slot);
                trial.push(cands[cand_idx].spec.clone());
                let res_list = match optimize_builds_with_baseline(
                    &trial,
                    eval_ctx.charms,
                    eval_ctx.c1,
                    floor_snap.as_ref(),
                ) {
                    Ok(r) => r,
                    Err(e) => {
                        if let Ok(mut guard) = err_slot.lock()
                            && guard.is_none()
                        {
                            *guard = Some(ProfileError::Engine(e));
                        }
                        break;
                    }
                };
                match eval_single_result(
                    cand_idx,
                    &cands[cand_idx],
                    res_list.into_iter().next(),
                    eval_ctx,
                ) {
                    Ok(Some((idx, ev))) => {
                        if let Ok(mut guard) = best_state.lock() {
                            let is_better = guard.as_ref().is_none_or(|(prev_idx, prev_ev)| {
                                (ev.score_key, ev.extra_key)
                                    > (prev_ev.score_key, prev_ev.extra_key)
                                    || ((ev.score_key, ev.extra_key)
                                        == (prev_ev.score_key, prev_ev.extra_key)
                                        && idx < *prev_idx)
                            });
                            if is_better {
                                if let Ok(mut fg) = best_floor.lock() {
                                    *fg = Some(ev.result.clone());
                                }
                                *guard = Some((idx, ev));
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        if let Ok(mut guard) = err_slot.lock()
                            && guard.is_none()
                        {
                            *guard = Some(e);
                        }
                        break;
                    }
                }
            }
        };

        if workers == 1 {
            run_worker();
        } else {
            std::thread::scope(|scope| {
                for _ in 0..workers {
                    scope.spawn(run_worker);
                }
            });
        }
        if let Some(e) = err_slot.into_inner().unwrap_or(None) {
            return Err(e);
        }
        best_state.into_inner().unwrap_or(None)
    };

    Ok((
        best_out.map(|(chosen_idx, ev)| (chosen_idx, ev, super_res)),
        was_truncated,
    ))
}

fn eval_single_result(
    cand_idx: usize,
    cand: &CraftCandidate,
    res_opt: Option<BuildResult>,
    eval_ctx: &PresetEvalContext<'_>,
) -> Result<Option<(usize, CraftTargetEval)>, ProfileError> {
    let Some(res) = res_opt else {
        return Ok(None);
    };
    if !res
        .items
        .iter()
        .any(|it| it.loc == "Crafted" && it.name == cand.spec.name)
    {
        return Ok(None);
    }
    let score_key = score_tuple_to_array(
        score_of_result_core(&res, eval_ctx.c1).map_err(ProfileError::Engine)?,
    );
    let extra_key = extra_improvement_key(&res);
    if let Some((b_score, b_extra)) = eval_ctx.base_keys
        && (score_key, extra_key) <= (b_score, b_extra)
    {
        return Ok(None);
    }
    Ok(Some((
        cand_idx,
        CraftTargetEval {
            candidate: cand.clone(),
            result: res,
            unlocked_feasibility: eval_ctx.baseline.is_none(),
            score_key,
            extra_key,
        },
    )))
}

/// Evaluate one recipe (candidates pre-sorted by descending `prob_per_roll`) for a preset.
#[allow(clippy::too_many_arguments)]
fn evaluate_recipe_for_preset(
    recipe: &'static CraftRecipe,
    cands: &[CraftCandidate],
    base_pools: &HashMap<String, BaseCraftPool>,
    eval_ctx: &PresetEvalContext<'_>,
    owned_status: Option<String>,
    run_super_check: bool,
    p_min: f64,
) -> Result<Option<RecipeUpgradeResult>, ProfileError> {
    if cands.is_empty() {
        return Ok(None);
    }

    // Candidates with prob_per_roll >= p_min are individually within the user's roll budget.
    // Candidates in [in_budget_end..] were generated at the relaxed floor (p_gen < p_min) so
    // multiple distinct sub-p_min upgrade paths can still clear p_min via their union probability.
    let in_budget_end = cands.partition_point(|c| c.prob_per_roll >= p_min);

    // Step 1: Prefer the best individually-in-budget realistic target; only fall back to
    // sub-p_min candidates if no single in-budget candidate beats baseline.
    let (realistic_idx, realistic_target, super_res) = if in_budget_end > 0 {
        if let (Some((idx, target, sr)), _) = eval_candidate_slice(
            recipe,
            &cands[..in_budget_end],
            eval_ctx,
            run_super_check,
            false,
            None,
        )? {
            (idx, target, sr)
        } else if in_budget_end < cands.len() {
            let (Some((rel_idx, target, sr)), _) =
                eval_candidate_slice(recipe, &cands[in_budget_end..], eval_ctx, true, false, None)?
            else {
                return Ok(None);
            };
            (in_budget_end + rel_idx, target, sr)
        } else {
            return Ok(None);
        }
    } else {
        let (Some((idx, target, sr)), _) =
            eval_candidate_slice(recipe, cands, eval_ctx, run_super_check, false, None)?
        else {
            return Ok(None);
        };
        (idx, target, sr)
    };

    // Only search for a strictly higher-probability min_upgrade than realistic_target.
    let realistic_prob = realistic_target.candidate.prob_per_roll;
    let mut search_upper = realistic_idx;
    while search_upper > 0 && cands[search_upper - 1].prob_per_roll <= realistic_prob * (1.0 + 1e-9)
    {
        search_upper -= 1;
    }

    // Step 2a: Fast microsecond backward pass against known winning partner loadouts
    // (baseline, realistic_target, super_item) to shrink the search upper bound without
    // spending a full solver call yet.
    let mut best_min: Option<(usize, CraftTargetEval, bool)> = None;
    let mut partners: Vec<&BuildResult> = Vec::with_capacity(4);
    if let Some(b) = eval_ctx.baseline {
        partners.push(b);
    }
    partners.push(&realistic_target.result);
    if let Some(sr) = &super_res {
        partners.push(sr);
    }
    if search_upper > 0
        && let Some((fast_idx, fast_ev)) =
            find_fast_partner_upgrade(recipe, cands, search_upper, &partners, eval_ctx)
    {
        best_min = Some((fast_idx, fast_ev, true));
        search_upper = fast_idx;
    }

    // Step 2b: Search remaining prefix cands[0..search_upper] for any strictly higher-probability
    // upgrade using fast early-exit-on-first-improvement.
    let mut failed_cache = std::collections::HashSet::new();
    if search_upper > 0 {
        let mut lo = 0usize;
        let mut hi = search_upper - 1;
        let mut direct_probes = 0usize;
        while lo <= hi {
            let mid = if direct_probes < 8 {
                direct_probes += 1;
                hi
            } else {
                lo + (hi - lo) / 2
            };
            let (hit_opt, was_truncated) = eval_candidate_slice(
                recipe,
                &cands[..=mid],
                eval_ctx,
                true,
                true,
                Some(&mut failed_cache),
            )?;
            if let Some((idx, ev, _)) = hit_opt {
                best_min = Some((idx, ev, false));
                if idx == 0 {
                    break;
                }
                hi = idx - 1;
            } else if mid == hi {
                if !was_truncated {
                    break;
                }
                direct_probes = usize::MAX;
            } else {
                lo = mid + 1;
            }
        }
    }

    // Refine the final winning min_upgrade candidate with a single-item full evaluation so its
    // reported swaps/deltas reflect the optimal build for that craft.
    let (min_idx, min_upgrade) = if let Some((idx, fallback_ev, from_fast_partner)) = best_min {
        let (refined, _) = eval_candidate_slice(
            recipe,
            std::slice::from_ref(&cands[idx]),
            eval_ctx,
            false,
            false,
            None,
        )?;
        match refined {
            Some((_, ev, _)) => (idx, ev),
            None if from_fast_partner => (realistic_idx, realistic_target.clone()),
            None => (idx, fallback_ev),
        }
    } else {
        (realistic_idx, realistic_target.clone())
    };

    // Step 3: Compute analytical inclusion-exclusion union probability across minimal winning
    // candidates on the winning base, and enforce the user's budget p_min on the union odds.
    partners.push(&min_upgrade.result);
    let target_base_code = min_upgrade.candidate.base_code.as_str();
    let initial_winners = if min_idx == realistic_idx {
        vec![min_idx]
    } else {
        vec![min_idx, realistic_idx]
    };
    let (any_upgrade_prob, upgrade_path_count) = compute_any_upgrade_prob(
        recipe,
        cands,
        base_pools,
        target_base_code,
        &initial_winners,
        &partners,
        &failed_cache,
        p_min,
        eval_ctx,
    )?;
    if any_upgrade_prob < p_min {
        return Ok(None);
    }

    Ok(Some(RecipeUpgradeResult {
        recipe,
        baseline: eval_ctx.baseline.cloned(),
        min_upgrade,
        realistic_target,
        any_upgrade_prob,
        upgrade_path_count,
        owned_status,
    }))
}

#[allow(clippy::too_many_arguments)]
fn evaluate_recipes_for_preset(
    title: String,
    constraints: &BuildConstraints,
    base_items: &[ItemSpec],
    charms: &[CharmSpec],
    recipe_candidates: &[PreparedRecipe],
    diff_name: String,
    limit: usize,
    p_min: f64,
) -> Result<PresetCraftReport, ProfileError> {
    let mut c1 = constraints.clone();
    c1.limit = 1;

    let base_res_list =
        optimize_builds_core(base_items, charms, &c1).map_err(ProfileError::Engine)?;
    let baseline = base_res_list.into_iter().next();

    let base_keys = match &baseline {
        Some(base) => Some((
            score_tuple_to_array(score_of_result_core(base, &c1).map_err(ProfileError::Engine)?),
            extra_improvement_key(base),
        )),
        None => None,
    };

    let active: Vec<&PreparedRecipe> = recipe_candidates
        .iter()
        .filter(|r| !r.cands.is_empty())
        .collect();

    let total_cpus = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(4);
    let eval_ctx = PresetEvalContext {
        base_items,
        charms,
        c1: &c1,
        baseline: baseline.as_ref(),
        base_keys,
        inner_workers: total_cpus,
    };

    // Slot-level super-item pre-filter: for any slot with >= 2 active recipes, test ONE combined
    // super-item across all families in that slot first. If it can't beat baseline, skip all
    // recipes in that slot in a single 1-item solver call.
    let mut slot_groups: std::collections::BTreeMap<CraftSlot, Vec<usize>> =
        std::collections::BTreeMap::new();
    for (idx, prep) in active.iter().enumerate() {
        slot_groups.entry(prep.recipe.slot).or_default().push(idx);
    }

    let multi_slots: Vec<(CraftSlot, Vec<usize>)> = slot_groups
        .into_iter()
        .filter(|(_, idxs)| idxs.len() >= 2)
        .collect();

    let mut eliminated_slots: std::collections::HashSet<CraftSlot> =
        std::collections::HashSet::new();
    if !multi_slots.is_empty() {
        let slot_workers = std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(4)
            .min(multi_slots.len());
        let next_slot = AtomicUsize::new(0);
        let mut slot_ok: Vec<Option<Result<bool, ProfileError>>> =
            (0..multi_slots.len()).map(|_| None).collect();
        let mut slot_panicked = false;

        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(slot_workers);
            for _ in 0..slot_workers {
                let next_ref = &next_slot;
                let multi_ref = &multi_slots;
                let active_ref = &active;
                let eval_ctx_ref = &eval_ctx;
                handles.push(scope.spawn(move || {
                    let _seq = engine::sequential_search_guard();
                    let mut local = Vec::new();
                    loop {
                        let s_idx = next_ref.fetch_add(1, Ordering::Relaxed);
                        if s_idx >= multi_ref.len() {
                            break;
                        }
                        let (slot, ref rec_idxs) = multi_ref[s_idx];
                        let mut combined_buckets: std::collections::BTreeMap<
                            (String, String),
                            ItemSpec,
                        > = std::collections::BTreeMap::new();
                        for &r_idx in rec_idxs {
                            let cands = &active_ref[r_idx].cands;
                            let elig: Vec<usize> = (0..cands.len())
                                .filter(|&i| {
                                    eval_ctx_ref.c1.allow_mf || cands[i].spec.stats.mf == 0
                                })
                                .collect();
                            if elig.is_empty() {
                                continue;
                            }
                            for sup in build_super_items(slot, cands, &elig) {
                                let key = if slot == CraftSlot::Weapon {
                                    (sup.slot.as_str().to_owned(), format!("{:?}", sup.wclass))
                                } else {
                                    (String::new(), String::new())
                                };
                                match combined_buckets.get_mut(&key) {
                                    Some(prev) => merge_into_super_item(prev, &sup),
                                    None => {
                                        combined_buckets.insert(key, sup);
                                    }
                                }
                            }
                        }
                        let sups: Vec<ItemSpec> = combined_buckets.into_values().collect();
                        let res = super_items_beat_baseline(slot, sups, eval_ctx_ref)
                            .map(|r| r.is_some());
                        local.push((s_idx, res));
                    }
                    local
                }));
            }
            for handle in handles {
                match handle.join() {
                    Ok(local) => {
                        for (s_idx, r) in local {
                            slot_ok[s_idx] = Some(r);
                        }
                    }
                    Err(_) => slot_panicked = true,
                }
            }
        });

        if slot_panicked {
            return Err(ProfileError::WorkerPanicked);
        }
        for (s_idx, res_opt) in slot_ok.into_iter().enumerate() {
            if !res_opt.ok_or(ProfileError::WorkerPanicked)?? {
                eliminated_slots.insert(multi_slots[s_idx].0);
            }
        }
    }

    let surviving_after_slot: Vec<&PreparedRecipe> = active
        .into_iter()
        .filter(|prep| !eliminated_slots.contains(&prep.recipe.slot))
        .collect();

    // Recipe-level super-item pre-filter: when multiple recipes remain, quickly reject
    // non-improving recipes in parallel so surviving recipes get full inner-thread parallelism.
    let (surviving, run_recipe_super) = if surviving_after_slot.len() > 1 {
        let pre_workers = total_cpus.min(surviving_after_slot.len());
        let next_pre = AtomicUsize::new(0);
        let mut pre_ok: Vec<Option<Result<bool, ProfileError>>> =
            (0..surviving_after_slot.len()).map(|_| None).collect();
        let mut pre_panicked = false;

        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(pre_workers);
            for _ in 0..pre_workers {
                let next_ref = &next_pre;
                let surv_ref = &surviving_after_slot;
                let eval_ctx_ref = &eval_ctx;
                handles.push(scope.spawn(move || {
                    let _seq = engine::sequential_search_guard();
                    let mut local = Vec::new();
                    loop {
                        let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                        if idx >= surv_ref.len() {
                            break;
                        }
                        let prep = surv_ref[idx];
                        let elig: Vec<usize> = (0..prep.cands.len())
                            .filter(|&i| {
                                eval_ctx_ref.c1.allow_mf || prep.cands[i].spec.stats.mf == 0
                            })
                            .collect();
                        let res = if elig.is_empty() {
                            Ok(false)
                        } else {
                            let sups = build_super_items(prep.recipe.slot, &prep.cands, &elig);
                            super_items_beat_baseline(prep.recipe.slot, sups, eval_ctx_ref)
                                .map(|r| r.is_some())
                        };
                        local.push((idx, res));
                    }
                    local
                }));
            }
            for handle in handles {
                match handle.join() {
                    Ok(local) => {
                        for (idx, r) in local {
                            pre_ok[idx] = Some(r);
                        }
                    }
                    Err(_) => pre_panicked = true,
                }
            }
        });
        if pre_panicked {
            return Err(ProfileError::WorkerPanicked);
        }
        let mut kept = Vec::new();
        for (idx, res_opt) in pre_ok.into_iter().enumerate() {
            if res_opt.ok_or(ProfileError::WorkerPanicked)?? {
                kept.push(surviving_after_slot[idx]);
            }
        }
        (kept, false)
    } else {
        (surviving_after_slot, true)
    };

    let mut upgrades: Vec<RecipeUpgradeResult> = if surviving.is_empty() {
        Vec::new()
    } else {
        let max_outer = (total_cpus / 4).max(1);
        let max_workers = max_outer.min(surviving.len());
        let recipe_eval_ctx = PresetEvalContext {
            inner_workers: (total_cpus / max_workers).max(1),
            ..eval_ctx
        };
        let next_idx = AtomicUsize::new(0);
        let mut results: Vec<Option<Result<Option<RecipeUpgradeResult>, ProfileError>>> =
            (0..surviving.len()).map(|_| None).collect();
        let mut panicked = false;

        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(max_workers);
            for _ in 0..max_workers {
                let next_ref = &next_idx;
                let active_ref = &surviving;
                let eval_ctx_ref = &recipe_eval_ctx;
                handles.push(scope.spawn(move || {
                    let _seq = engine::sequential_search_guard();
                    let mut local = Vec::new();
                    loop {
                        let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                        if idx >= active_ref.len() {
                            break;
                        }
                        let prep = active_ref[idx];
                        let r = evaluate_recipe_for_preset(
                            prep.recipe,
                            &prep.cands,
                            &prep.base_pools,
                            eval_ctx_ref,
                            prep.owned_status.clone(),
                            run_recipe_super,
                            p_min,
                        );
                        local.push((idx, r));
                    }
                    local
                }));
            }
            for handle in handles {
                match handle.join() {
                    Ok(local) => {
                        for (idx, r) in local {
                            results[idx] = Some(r);
                        }
                    }
                    Err(_) => panicked = true,
                }
            }
        });

        if panicked {
            return Err(ProfileError::WorkerPanicked);
        }

        let mut out = Vec::new();
        for slot in results {
            if let Some(up) = slot.ok_or(ProfileError::WorkerPanicked)?? {
                out.push(up);
            }
        }
        out
    };

    // Rank by realistic target improvement, then aggregate upgrade probability.
    upgrades.sort_by(|a, b| {
        b.realistic_target
            .unlocked_feasibility
            .cmp(&a.realistic_target.unlocked_feasibility)
            .then_with(|| {
                b.realistic_target
                    .score_key
                    .cmp(&a.realistic_target.score_key)
            })
            .then_with(|| {
                b.realistic_target
                    .extra_key
                    .cmp(&a.realistic_target.extra_key)
            })
            .then_with(|| b.any_upgrade_prob.total_cmp(&a.any_upgrade_prob))
            .then_with(|| a.recipe.name.cmp(b.recipe.name))
    });
    if limit > 0 {
        upgrades.truncate(limit);
    }

    Ok(PresetCraftReport {
        title,
        mode: c1.mode.as_str().to_owned(),
        offense: c1.offense.as_str().to_owned(),
        target_type: c1.target.target_type,
        diff_name,
        baseline,
        upgrades,
    })
}

/// Evaluate D2R Horadric Cube crafting recipes for `primary_char` (or their Act 2 mercenary).
pub fn optimize_crafts(
    primary_char: &D2SStruct,
    extra_chars: &[D2SStruct],
    stashes: &[SharedStash],
    resolver: GameDataResolver<'_>,
    formulas: &SkillFormulas,
    opts: &CraftOptimizeOptions<'_>,
) -> Result<CraftReport, ProfileError> {
    let ver = primary_char.version.or_default_d2r();
    let resolver = resolver.for_version(ver);

    let (char_class_name, char_level, ctx, merc_base_opt) = if opts.merc {
        let merc_base = validate_act2_merc(primary_char, &resolver, opts.level)?;
        let lvl = merc_base.level;
        let merc_name = resolver.get_localized_mercenary_name(
            primary_char.merc_type_id(),
            usize::from(primary_char.merc_name_id()),
        );
        let cls_name = format!("Act 2 Mercenary ({merc_name})");
        let mctx = merc_extraction_context(primary_char, lvl, opts.include_merc_procs);
        (cls_name, lvl, mctx, Some(merc_base))
    } else {
        validate_supported_class(primary_char)?;
        let lvl = opts
            .level
            .unwrap_or_else(|| effective_char_level(primary_char))
            .clamp(1, 99);
        let cctx = resolve_extraction_context(
            primary_char,
            None,
            opts.left_skill,
            opts.right_skill,
            opts.targets.unwrap_or(1),
            opts.level,
        );
        (cctx.char_class.to_string(), lvl, cctx, None)
    };

    let keep_slots = parse_keep_gear(&opts.keep_equipped)?;

    let pool = extract_pool_with_context(
        primary_char,
        extra_chars,
        stashes,
        resolver,
        formulas,
        &ExtractPoolOptions {
            ctx: Some(&ctx),
            keep_equipped: opts.keep_equipped.clone(),
            ignore_reqs: opts.theoretical,
            exclude_equipped: opts.exclude_equipped,
            include_merc_equipped: opts.include_merc_equipped,
            ignore_ids: opts.ignore_ids,
            ..ExtractPoolOptions::default()
        },
    )?;

    let owned_mats = (!opts.theoretical).then(|| {
        OwnedCraftMats::scan(
            primary_char,
            extra_chars,
            stashes,
            resolver,
            opts.exclude_equipped,
            ctx.is_act2_merc,
        )
    });

    let rolls = opts.rolls.max(1);
    let confidence = opts.confidence.clamp(0.01, 0.999);
    let p_min = required_prob_per_roll(rolls, confidence);

    // Select recipes matching family/slot/merc/keep_gear filters.
    let selected_recipes: Vec<&'static CraftRecipe> = ALL_CRAFT_RECIPES
        .iter()
        .filter(|r| !opts.merc || r.is_merc_eligible())
        .filter(|r| opts.families.is_empty() || opts.families.contains(&r.family))
        .filter(|r| opts.slots.is_empty() || opts.slots.contains(&r.slot))
        .filter(|r| !keep_slots.contains(r.slot.engine_slot()))
        .collect();

    let thresholds =
        CraftThresholds::load(opts.craft_config_path).map_err(ProfileError::CraftConfig)?;

    let player_level = if opts.merc {
        effective_char_level(primary_char).clamp(1, 99)
    } else {
        char_level
    };
    let crafter_level = opts.crafter_level.unwrap_or(player_level).clamp(1, 99);
    let gambler_level = opts.gambler_level.unwrap_or(player_level).clamp(1, 99);
    let char_class_code: Option<&str> = if opts.merc {
        None
    } else {
        match ctx.char_class {
            d2savior_core::enums::CharClass::Amazon => Some("ama"),
            d2savior_core::enums::CharClass::Sorceress => Some("sor"),
            d2savior_core::enums::CharClass::Necromancer => Some("nec"),
            d2savior_core::enums::CharClass::Paladin => Some("pal"),
            d2savior_core::enums::CharClass::Barbarian => Some("bar"),
            d2savior_core::enums::CharClass::Druid => Some("dru"),
            d2savior_core::enums::CharClass::Assassin => Some("ass"),
            d2savior_core::enums::CharClass::Warlock => Some("war"),
            d2savior_core::enums::CharClass::Unknown(_) => None,
        }
    };

    // Synthesize probability-feasible candidates for each selected recipe.
    // Relax the internal generation floor (down to 0.25x p_min, capped at 0.1%) so multiple
    // distinct sub-p_min upgrade paths can still clear p_min via analytical inclusion-exclusion.
    let p_gen = if p_min > 0.001 {
        (p_min * 0.25).max(0.001)
    } else {
        p_min
    };
    let synth_env = CraftSynthEnv {
        resolver: &resolver,
        formulas,
        ctx: &ctx,
        thresholds: &thresholds,
        char_level,
        crafter_level,
        gambler_level,
        theoretical: opts.theoretical,
        p_min: p_gen,
    };
    let mut recipe_candidates: Vec<PreparedRecipe> = Vec::with_capacity(selected_recipes.len());
    for &recipe in &selected_recipes {
        let bases = resolve_recipe_bases(
            recipe,
            &resolver,
            char_level,
            opts.theoretical,
            opts.merc,
            char_class_code,
        );
        let mut all_cands: Vec<CraftCandidate> = Vec::new();
        let mut base_pools: HashMap<String, BaseCraftPool> = HashMap::new();
        for base in bases {
            let (cands, pool) = generate_craft_candidates_with_pool(recipe, base, &synth_env);
            base_pools.insert(base.code.clone(), pool);
            all_cands.extend(cands);
        }
        // Sort by descending hit probability for the binary search in `evaluate_recipe_for_preset`.
        all_cands.sort_by(|a, b| {
            b.prob_per_roll
                .total_cmp(&a.prob_per_roll)
                .then_with(|| b.spec.stats.belt_slots.cmp(&a.spec.stats.belt_slots))
                .then_with(|| b.spec.stats.defense.cmp(&a.spec.stats.defense))
                .then_with(|| a.req_level.cmp(&b.req_level))
        });
        let owned_status = owned_mats.as_ref().map(|m| m.format_recipe_status(recipe));
        recipe_candidates.push(PreparedRecipe {
            recipe,
            cands: all_cands,
            base_pools,
            owned_status,
        });
    }

    let preset_specs = if let Some(merc_base) = &merc_base_opt {
        let mut presets = resolve_merc_presets(
            primary_char,
            &resolver,
            merc_base,
            &MercOptimizeOptions {
                build: opts.build,
                limit: opts.limit,
                keep_gear: opts.keep_equipped.clone(),
                targets: opts.targets,
                target_type: opts.target_type,
                target: opts.merc_target,
                required_auras: opts.required_auras,
                overrides: opts.overrides,
                level_override: opts.level,
                include_procs: opts.include_merc_procs,
                palette: crate::palette::Palette::plain(),
                show_id: false,
            },
        )?;
        drop_unowned_auto_infinity(&mut presets, opts.build, opts.required_auras, &pool.items);
        presets
    } else {
        let class = engine_class(primary_char.char_class())?;
        resolve_socket_presets(
            class,
            OptimizeInputs {
                primary: primary_char,
                extras: extra_chars,
                stashes,
                resolver,
                formulas,
            },
            &pool.items,
            &pool.charms,
            &SocketPresetOptions {
                build: Some(opts.build),
                max_charm_slots: opts.max_charm_slots,
                keep_equipped: opts.keep_equipped.clone(),
                targets: opts.targets.unwrap_or(1),
                target_type: opts.target_type,
                route: None,
                monsters: opts.monsters,
                left_skill: opts.left_skill,
                right_skill: opts.right_skill,
                overrides: opts.overrides,
                respec: None,
                char_level_override: opts.level,
                user_presets_dir: opts.user_presets_dir,
            },
        )?
    };

    let diff_name = preset_specs
        .first()
        .map(|p| p.diff_name.clone())
        .unwrap_or_else(|| current_difficulty(primary_char).to_string());

    let explicit_min_ll = opts.overrides.and_then(|ov| ov.min_ll).is_some();
    let mut preset_reports = Vec::with_capacity(preset_specs.len());
    for mut preset in preset_specs {
        let filtered_opt = if opts.merc {
            filter_items_for_merc_preset(&pool.items, primary_char, &preset, &opts.keep_equipped)
        } else {
            None
        };
        let preset_items = filtered_opt.as_deref().unwrap_or(&pool.items);
        let mut rep = evaluate_recipes_for_preset(
            preset.title.clone(),
            &preset.constraints,
            preset_items,
            &pool.charms,
            &recipe_candidates,
            preset.diff_name.clone(),
            opts.limit,
            p_min,
        )?;
        if opts.merc
            && rep.baseline.is_none()
            && rep.upgrades.is_empty()
            && !explicit_min_ll
            && preset.constraints.min_ll > 0
        {
            preset.constraints.min_ll = 0;
            rep = evaluate_recipes_for_preset(
                format!("{} [fallback: LL>=0%]", preset.title),
                &preset.constraints,
                preset_items,
                &pool.charms,
                &recipe_candidates,
                preset.diff_name,
                opts.limit,
                p_min,
            )?;
        }
        preset_reports.push(rep);
    }

    let mut evaluated_families: Vec<CraftFamily> =
        selected_recipes.iter().map(|r| r.family).collect();
    evaluated_families.sort_unstable();
    evaluated_families.dedup();

    Ok(CraftReport {
        char_name: primary_char.char_name().into_owned(),
        char_class_name,
        char_level,
        crafter_level,
        gambler_level,
        diff_name,
        rolls,
        confidence_pct: confidence * 100.0,
        min_prob_per_roll: p_min,
        theoretical: opts.theoretical,
        is_merc: opts.merc,
        evaluated_recipe_count: selected_recipes.len(),
        evaluated_families,
        owned_mats,
        presets: preset_reports,
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use d2savior_core::io::{D2iContent, load_d2i, load_d2s};
    use d2savior_core::loader::{FsDataSource, GameData};
    use d2savior_core::versions::SaveVersion;

    use super::*;
    use crate::craft_report::format_craft_report;

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("workspace root")
    }

    #[test]
    fn craft_eval_respects_theoretical_level_filters_and_merc() {
        let root = workspace_root();
        let src = FsDataSource::new(root.join("data"));
        let game_data = GameData::load(&src).expect("load game data");
        let formulas = SkillFormulas::load(&src).expect("load skill formulas");
        let resolver = GameDataResolver::new(&game_data, None, SaveVersion::D2R_3X);

        let (sork, _) =
            load_d2s(root.join("tests/fixtures/sork.d2s"), &game_data).expect("load sork.d2s");
        let stash = match load_d2i(
            root.join("tests/fixtures/ModernSharedStashSoftCoreV2.d2i"),
            &game_data,
        )
        .expect("load stash")
        .0
        {
            D2iContent::Stash(s) => s,
            D2iContent::Item(_) => panic!("expected shared stash"),
        };

        // Default scan mode with family+slot filter.
        let rep = optimize_crafts(
            &sork,
            &[],
            std::slice::from_ref(&stash),
            resolver,
            &formulas,
            &CraftOptimizeOptions {
                build: "mf",
                families: &[CraftFamily::Caster],
                slots: &[CraftSlot::Amulet, CraftSlot::Belt],
                ..CraftOptimizeOptions::default()
            },
        )
        .expect("optimize crafts");
        assert_eq!(rep.evaluated_recipe_count, 2);
        assert!(rep.owned_mats.is_some());
        assert_eq!(rep.char_level, 74);
        assert!(!rep.theoretical);
        let text = format_craft_report(&rep);
        assert!(text.contains("Craft Optimization: sork"));
        assert!(text.contains("Caster Amulet"));

        // Theoretical mode omits owned mats and preserves char level unless --level is set.
        let theo = optimize_crafts(
            &sork,
            &[],
            std::slice::from_ref(&stash),
            resolver,
            &formulas,
            &CraftOptimizeOptions {
                build: "mf",
                theoretical: true,
                families: &[CraftFamily::Caster],
                slots: &[CraftSlot::Amulet],
                ..CraftOptimizeOptions::default()
            },
        )
        .expect("theoretical optimize crafts");
        assert!(theo.owned_mats.is_none());
        assert_eq!(theo.char_level, 74);
        assert!(theo.theoretical);

        // --level overrides merc level while crafter/gambler default to player char level (74);
        // explicit crafter_level / gambler_level override them independently.
        let merc_rep = optimize_crafts(
            &sork,
            &[],
            &[stash],
            resolver,
            &formulas,
            &CraftOptimizeOptions {
                build: "survival",
                theoretical: true,
                level: Some(85),
                crafter_level: Some(93),
                gambler_level: Some(90),
                merc: true,
                ..CraftOptimizeOptions::default()
            },
        )
        .expect("merc optimize crafts");
        assert_eq!(merc_rep.evaluated_recipe_count, 9);
        assert_eq!(merc_rep.char_level, 85);
        assert_eq!(merc_rep.crafter_level, 93);
        assert_eq!(merc_rep.gambler_level, 90);
        assert!(merc_rep.is_merc);
        let merc_text = format_craft_report(&merc_rep);
        assert!(merc_text.contains("Act 2 Mercenary"));
        assert!(merc_text.contains("Crafter Lv 93"));
    }

    fn test_item(name: &str, slot: &str) -> ItemSpec {
        crate::extract_props::PropAcc::default().to_item_spec(crate::extract_props::ItemSpecMeta {
            name: name.to_owned(),
            canonical_name: name.to_owned(),
            slot: slot.to_owned(),
            loc: "Crafted".to_owned(),
            req_str: 0,
            req_dex: 0,
            wep_phys_2x: 0,
            wsm: 0,
            wclass: String::new(),
            wep_str_pct: 0,
            wep_dex_pct: 0,
            can_zeal: false,
            splash_fire: false,
            splash_fire_2x: 0,
            set_group: None,
            set_item_id: 0,
            set_bonuses: Vec::new(),
            global_set_bonuses: Vec::new(),
            belt_slots: 0,
            ..Default::default()
        })
    }

    #[test]
    fn hard_constraints_enforce_auras_and_non_self_referential_str() {
        let mut c = BuildConstraints::default();
        c.character.base_str = 100;
        c.character.base_hell_res = 0;
        c.min_fr = -100;
        c.min_lr = -100;
        c.min_cr = -100;
        c.min_pr = -100;
        c.min_fcr = 0;
        c.min_fhr = 0;
        c.required_auras = 0b10;

        let mut item = test_item("Test Armor", "armor");
        item.req_str = 110;
        item.stats.str_bonus = 15; // Cannot satisfy its own req_str = 110!
        item.stats.aura_mask = 0b10;

        let res = evaluate_build_core(std::slice::from_ref(&item), &[], &c).expect("eval build");
        assert!(
            !result_meets_hard_constraints(&res, &c),
            "item's own +Str must not satisfy its own req_str"
        );

        // Give enough base_str (110), now passes with required aura.
        c.character.base_str = 110;
        let res_ok = evaluate_build_core(std::slice::from_ref(&item), &[], &c).expect("eval build");
        assert!(result_meets_hard_constraints(&res_ok, &c));

        // Remove required aura -> must fail.
        item.stats.aura_mask = 0;
        let res_no_aura =
            evaluate_build_core(std::slice::from_ref(&item), &[], &c).expect("eval build");
        assert!(!result_meets_hard_constraints(&res_no_aura, &c));

        // Restore aura and require a gear flag -> must fail until flag is present.
        item.stats.aura_mask = 0b10;
        c.required_flags = engine::gear_flag::RIP;
        let res_no_flag =
            evaluate_build_core(std::slice::from_ref(&item), &[], &c).expect("eval build");
        assert!(!result_meets_hard_constraints(&res_no_flag, &c));

        item.stats.gear_flags = engine::gear_flag::RIP;
        let res_with_flag =
            evaluate_build_core(std::slice::from_ref(&item), &[], &c).expect("eval build");
        assert!(result_meets_hard_constraints(&res_with_flag, &c));
    }

    #[test]
    fn build_super_items_partitions_weapons_by_slot_and_wclass() {
        let mut s1 = test_item("1H", "weapon");
        s1.wclass = engine::WeaponClass::parse_code("1hs");
        let mut s2 = test_item("2H", "weapon2h");
        s2.wclass = engine::WeaponClass::parse_code("2hs");
        let mk = |spec: ItemSpec| CraftCandidate {
            recipe_name: "Blood Weapon",
            base_name: "Test".to_owned(),
            base_code: "tst".to_owned(),
            slot: "weapon",
            mods_label: "test".to_owned(),
            prob_per_roll: 0.5,
            req_level: 50,
            event: CraftEvent::default(),
            spec,
        };
        let cands = vec![mk(s1), mk(s2)];
        let sups = build_super_items(CraftSlot::Weapon, &cands, &[0, 1]);
        assert_eq!(sups.len(), 2);
    }
}
