//! Crafting optimization report models and human-readable text formatting.

use std::collections::HashMap;

use engine::{BuildResult, TargetType};

use crate::craft_affixes::{CraftCandidate, hit_chance_in_rolls};
use crate::craft_recipes::{CraftFamily, CraftRecipe, CraftSlot, OwnedCraftMats};
use crate::palette::Palette;

/// One evaluated craft target (either the easiest upgrade or the best realistic upgrade).
#[derive(Debug, Clone)]
pub struct CraftTargetEval {
    pub candidate: CraftCandidate,
    pub result: BuildResult,
    pub unlocked_feasibility: bool,
    pub score_key: [i64; 11],
    pub extra_key: [i64; 9],
}

/// Evaluation result for a single crafting recipe within a build preset.
#[derive(Debug, Clone)]
pub struct RecipeUpgradeResult {
    pub recipe: &'static CraftRecipe,
    pub baseline: Option<BuildResult>,
    /// Easiest (highest-probability) roll on this recipe that beats baseline.
    pub min_upgrade: CraftTargetEval,
    /// Best-scoring roll on this recipe achievable within the roll/confidence budget.
    pub realistic_target: CraftTargetEval,
    /// Analytical inclusion-exclusion lower bound on hitting *any* winning roll on this recipe's base.
    pub any_upgrade_prob: f64,
    /// Number of minimal winning affix paths contributing to `any_upgrade_prob`.
    pub upgrade_path_count: usize,
    /// Optional owned material status (present in default scan mode, `None` in `--theoretical`).
    pub owned_status: Option<String>,
}

/// Crafting evaluation results for a single build preset.
#[derive(Debug, Clone)]
pub struct PresetCraftReport {
    pub title: String,
    pub mode: String,
    pub offense: String,
    pub target_type: TargetType,
    pub diff_name: String,
    pub baseline: Option<BuildResult>,
    pub upgrades: Vec<RecipeUpgradeResult>,
}

/// Full crafting optimization report across all evaluated presets.
#[derive(Debug, Clone)]
pub struct CraftReport {
    pub char_name: String,
    pub char_class_name: String,
    pub char_level: i32,
    pub crafter_level: i32,
    pub gambler_level: i32,
    pub diff_name: String,
    pub rolls: usize,
    pub confidence_pct: f64,
    pub min_prob_per_roll: f64,
    pub theoretical: bool,
    pub is_merc: bool,
    pub evaluated_recipe_count: usize,
    pub evaluated_families: Vec<CraftFamily>,
    pub owned_mats: Option<OwnedCraftMats>,
    pub presets: Vec<PresetCraftReport>,
}

fn format_build_brief(
    res: &BuildResult,
    diff_name: &str,
    offense: &str,
    target_type: TargetType,
    palette: &Palette,
) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(8);
    if res.dps > 0.0 {
        parts.push(format!("DPS: {:.0}", res.dps));
    }
    parts.push(format!(
        "{} +{}",
        palette.paint(palette.skill, "Skills:"),
        res.skills
    ));
    if offense == "caster" {
        parts.push(format!("FCR: {}% (BP {}%)", res.fcr, res.fcr_bp));
    }
    if offense != "caster" && (res.ias != 0 || res.cb != 0) {
        parts.push(format!(
            "IAS: {}% (BP {}%) | CB: {}%",
            res.ias, res.ias_bp, res.cb
        ));
    }
    if offense == "jab" && (res.life_leech != 0 || res.pdr_pct != 0) {
        if res.leech_hps >= 1.0 {
            parts.push(format!(
                "LL: {}% (~{:.0} HP/s) | PDR: {}%",
                res.life_leech, res.leech_hps, res.pdr_pct
            ));
        } else {
            parts.push(format!("LL: {}% | PDR: {}%", res.life_leech, res.pdr_pct));
        }
    }
    if offense == "jab" && res.slow_target_pct > 0 {
        let slow_cap = target_type.slow_target_cap();
        if res.slow_target_pct > slow_cap {
            parts.push(format!("Slow: {}%({}%)", slow_cap, res.slow_target_pct));
        } else {
            parts.push(format!("Slow: {}%", res.slow_target_pct));
        }
    }
    parts.push(format!("FHR: {}% (BP {}%)", res.fhr, res.fhr_bp));
    if res.mf != 0 {
        parts.push(format!("MF: {}%", res.mf));
    }
    if palette.enabled {
        parts.push(format!(
            "{diff_name} Res: {}:{} {}:{} {}:{} {}:{}",
            palette.paint(palette.res_fire, "F"),
            res.fr,
            palette.paint(palette.res_light, "L"),
            res.lr,
            palette.paint(palette.res_cold, "C"),
            res.cr,
            palette.paint(palette.res_poison, "P"),
            res.pr
        ));
    } else {
        parts.push(format!(
            "{diff_name} Res: F:{} L:{} C:{} P:{}",
            res.fr, res.lr, res.cr, res.pr
        ));
    }
    parts.push(format!(
        "{} {}",
        palette.paint(palette.life, "Life:"),
        res.life_bo
    ));
    parts.join(" | ")
}

fn format_delta_summary(
    baseline: Option<&BuildResult>,
    eval: &CraftTargetEval,
    diff_name: &str,
    offense: &str,
) -> String {
    let Some(b) = baseline else {
        return "Unlocks feasible build!".to_owned();
    };
    if eval.unlocked_feasibility {
        return "Unlocks feasible build!".to_owned();
    }
    let r = &eval.result;
    let mut deltas: Vec<String> = Vec::new();
    if r.skills != b.skills {
        deltas.push(format!("Skills {:+}->{:+}", b.skills, r.skills));
    }
    if r.dps > 0.0 && (r.dps - b.dps).abs() >= 1.0 {
        deltas.push(format!("DPS {:.0}->{:.0}", b.dps, r.dps));
    }
    if r.mf != b.mf {
        deltas.push(format!("MF {}%->{}%", b.mf, r.mf));
    }
    if offense == "caster" && r.fcr_bp != b.fcr_bp {
        deltas.push(format!("FCR BP {}%->{}%", b.fcr_bp, r.fcr_bp));
    } else if offense == "caster" && r.fcr != b.fcr {
        deltas.push(format!("FCR {}%->{}%", b.fcr, r.fcr));
    }
    if offense != "caster" && r.ias_bp != b.ias_bp {
        deltas.push(format!("IAS BP {}%->{}%", b.ias_bp, r.ias_bp));
    }
    if offense != "caster" && r.cb != b.cb {
        deltas.push(format!("CB {}%->{}%", b.cb, r.cb));
    }
    if r.life_leech != b.life_leech {
        deltas.push(format!("LL {}%->{}%", b.life_leech, r.life_leech));
    }
    if r.pdr_pct != b.pdr_pct {
        deltas.push(format!("PDR {}%->{}%", b.pdr_pct, r.pdr_pct));
    }
    if r.fhr_bp != b.fhr_bp {
        deltas.push(format!("FHR BP {}%->{}%", b.fhr_bp, r.fhr_bp));
    }
    if r.frw != b.frw {
        deltas.push(format!("FRW {}%->{}%", b.frw, r.frw));
    }
    if (r.fr, r.lr, r.cr, r.pr) != (b.fr, b.lr, b.cr, b.pr) {
        deltas.push(format!(
            "{diff_name} Res F:{}/L:{}/C:{}/P:{} -> F:{}/L:{}/C:{}/P:{}",
            b.fr, b.lr, b.cr, b.pr, r.fr, r.lr, r.cr, r.pr
        ));
    }
    if (r.life_bo - b.life_bo).abs() >= 5 {
        deltas.push(format!("Life {}->{}", b.life_bo, r.life_bo));
    }
    if (r.mana_bo - b.mana_bo).abs() >= 10 {
        deltas.push(format!("Mana {}->{}", b.mana_bo, r.mana_bo));
    }
    if deltas.is_empty() {
        deltas.push("Tiebreaker improvement".to_owned());
    }
    deltas.join(" | ")
}

fn format_odds(prob_per_roll: f64, rolls: usize) -> String {
    let pct = prob_per_roll * 100.0;
    let chance_n = hit_chance_in_rolls(prob_per_roll, rolls) * 100.0;
    if prob_per_roll >= 0.9999 {
        format!("100% / roll (~1 roll, 100% chance in {rolls})")
    } else {
        let exp = (1.0 / prob_per_roll).round().max(1.0);
        let pct_str = if pct < 0.1 {
            format!("{pct:.3}%")
        } else if pct < 1.0 {
            format!("{pct:.2}%")
        } else {
            format!("{pct:.1}%")
        };
        format!("{pct_str} / roll (~{exp:.0} rolls, {chance_n:.0}% chance in {rolls})")
    }
}

fn format_gear_diff(baseline: &BuildResult, result: &BuildResult) -> Option<String> {
    let mut base_by_slot: HashMap<&str, Vec<&str>> = HashMap::new();
    for it in &baseline.items {
        base_by_slot
            .entry(it.slot.as_str())
            .or_default()
            .push(it.name.as_str());
    }
    let mut new_by_slot: HashMap<&str, Vec<&str>> = HashMap::new();
    for it in &result.items {
        new_by_slot
            .entry(it.slot.as_str())
            .or_default()
            .push(it.name.as_str());
    }

    let mut swaps: Vec<String> = Vec::new();
    let slots = [
        "weapon", "weapon2h", "shield", "helm", "armor", "gloves", "boots", "belt", "amulet",
        "ring",
    ];
    for slot in slots {
        let mut b = base_by_slot.remove(slot).unwrap_or_default();
        let mut n = new_by_slot.remove(slot).unwrap_or_default();
        b.sort_unstable();
        n.sort_unstable();
        if b != n {
            let b_str = if b.is_empty() {
                "(none)".to_owned()
            } else {
                b.join(", ")
            };
            let n_str = if n.is_empty() {
                "(none)".to_owned()
            } else {
                n.join(", ")
            };
            swaps.push(format!("{slot}: {b_str} -> {n_str}"));
        }
    }
    if swaps.is_empty() {
        None
    } else {
        Some(swaps.join("; "))
    }
}

fn format_confidence_pct(pct: f64) -> String {
    if pct < 1.0 {
        format!("{pct:.1}%")
    } else {
        format!("{pct:.0}%")
    }
}

/// Format a [`CraftReport`] into a human-readable CLI report.
#[must_use]
pub fn format_craft_report(report: &CraftReport) -> String {
    format_craft_report_styled(report, &Palette::plain())
}

/// Format a [`CraftReport`] with optional ANSI styling from `palette`.
#[must_use]
pub fn format_craft_report_styled(report: &CraftReport, palette: &Palette) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mode_tag = if report.theoretical {
        if report.crafter_level != report.char_level {
            format!(
                "Theoretical (ilvl 99 base, Crafter Lv {}, ignoring Str/Dex & mats)",
                report.crafter_level
            )
        } else {
            "Theoretical (best base, ignoring Str/Dex & mats)".to_owned()
        }
    } else if report.gambler_level != report.char_level || report.crafter_level != report.char_level
    {
        format!(
            "Gambled Lv {} / Crafted Lv {}",
            report.gambler_level, report.crafter_level
        )
    } else {
        "Gambled bases by character".to_owned()
    };
    let target_label = format!("{} ({})", report.char_name, report.char_class_name);
    let conf_str = format_confidence_pct(report.confidence_pct);
    let banner = format!(
        "=== Craft Optimization: {target_label} | Lv {} | {} ===",
        report.char_level, report.diff_name
    );
    lines.push(format!("{}", palette.paint(palette.header, &banner)));
    lines.push(format!(
        "Budget: {} rolls @ {conf_str} confidence (min {:.2}% / roll) | Mode: {mode_tag} | Recipes evaluated: {}",
        report.rolls,
        report.min_prob_per_roll * 100.0,
        report.evaluated_recipe_count
    ));
    if let Some(mats) = &report.owned_mats {
        let pgem_summary = format_pgem_summary(mats);
        lines.push(format!(
            "Owned mats: {} Jewels | {pgem_summary}",
            mats.jewels
        ));
    }

    for preset in &report.presets {
        lines.push(String::new());
        let phead = format!("--- {} [{}] ---", preset.title, preset.mode);
        lines.push(format!("{}", palette.paint(palette.option_header, &phead)));
        match &preset.baseline {
            Some(base) => lines.push(format!(
                "Baseline: {}",
                format_build_brief(
                    base,
                    &preset.diff_name,
                    &preset.offense,
                    preset.target_type,
                    palette
                )
            )),
            None => lines.push("Baseline: No feasible build found".to_owned()),
        }

        if preset.upgrades.is_empty() {
            let msg = format!(
                "No crafted upgrades achievable within {} rolls @ {conf_str} confidence.",
                report.rolls
            );
            lines.push(format!("{}", palette.paint(palette.muted, &msg)));
            continue;
        }

        for (idx, up) in preset.upgrades.iter().enumerate() {
            let owned_suffix = up
                .owned_status
                .as_deref()
                .map(|s| format!(" | {}", palette.paint(palette.muted, s)))
                .unwrap_or_default();
            lines.push(format!(
                "  {}. {} {} — {}{owned_suffix}",
                idx + 1,
                palette.paint(palette.crafted, up.recipe.name),
                palette.paint(palette.muted, &format!("[{}]", up.recipe.slot)),
                up.recipe.formula_label()
            ));
            if up.upgrade_path_count > 1
                && up.any_upgrade_prob > up.min_upgrade.candidate.prob_per_roll * 1.02
            {
                lines.push(format!(
                    "     Any upgrade ({} paths): {}",
                    up.upgrade_path_count,
                    format_odds(up.any_upgrade_prob, report.rolls)
                ));
            }

            let same_target = up.min_upgrade.candidate.mods_label
                == up.realistic_target.candidate.mods_label
                && up.min_upgrade.candidate.base_code == up.realistic_target.candidate.base_code;

            if same_target {
                let c = &up.min_upgrade.candidate;
                lines.push(format!(
                    "     Upgrade ({}, rlvl {}): {} | {}",
                    c.base_name,
                    c.req_level,
                    c.mods_label,
                    format_odds(c.prob_per_roll, report.rolls)
                ));
                let delta = format_delta_summary(
                    up.baseline.as_ref(),
                    &up.min_upgrade,
                    &preset.diff_name,
                    &preset.offense,
                );
                lines.push(format!(
                    "     {}: {delta}",
                    palette.paint(palette.good, "Delta")
                ));
                if let Some(base) = &up.baseline
                    && let Some(diff) = format_gear_diff(base, &up.min_upgrade.result)
                {
                    lines.push(format!(
                        "     Swaps: {}",
                        palette.paint(palette.muted, &diff)
                    ));
                }
            } else {
                let c_min = &up.min_upgrade.candidate;
                lines.push(format!(
                    "     Min upgrade ({}, rlvl {}): {} | {}",
                    c_min.base_name,
                    c_min.req_level,
                    c_min.mods_label,
                    format_odds(c_min.prob_per_roll, report.rolls)
                ));
                let d_min = format_delta_summary(
                    up.baseline.as_ref(),
                    &up.min_upgrade,
                    &preset.diff_name,
                    &preset.offense,
                );
                lines.push(format!(
                    "       {}: {d_min}",
                    palette.paint(palette.good, "Delta")
                ));

                let c_best = &up.realistic_target.candidate;
                lines.push(format!(
                    "     Realistic target ({}, rlvl {}): {} | {}",
                    c_best.base_name,
                    c_best.req_level,
                    c_best.mods_label,
                    format_odds(c_best.prob_per_roll, report.rolls)
                ));
                let d_best = format_delta_summary(
                    up.baseline.as_ref(),
                    &up.realistic_target,
                    &preset.diff_name,
                    &preset.offense,
                );
                lines.push(format!(
                    "       {}: {d_best}",
                    palette.paint(palette.good, "Delta")
                ));
                if let Some(base) = &up.baseline
                    && let Some(diff) = format_gear_diff(base, &up.realistic_target.result)
                {
                    lines.push(format!(
                        "       Swaps: {}",
                        palette.paint(palette.muted, &diff)
                    ));
                }
            }
        }
    }

    lines.join("\n")
}

/// Return `true` if `eval` only beats `baseline` on minor tiebreakers (no meaningful gain in
/// feasibility, DPS, Skills, MF, breakpoints, FRW, CB, sustain, capped resistances, or Life).
fn is_tiebreaker_only(baseline: Option<&BuildResult>, eval: &CraftTargetEval) -> bool {
    if eval.unlocked_feasibility {
        return false;
    }
    let Some(base) = baseline else {
        return false;
    };
    let r = &eval.result;
    let dps_gain = (base.dps <= 0.0 && r.dps > 0.0)
        || (base.dps > 0.0 && (r.dps - base.dps) / base.dps >= 0.01);
    let skills_gain = r.skills > base.skills;
    let mf_gain = r.mf > base.mf;
    let bp_gain = r.fcr_bp > base.fcr_bp || r.ias_bp > base.ias_bp || r.fhr_bp > base.fhr_bp;
    let combat_gain = r.frw > base.frw
        || r.cb > base.cb
        || r.life_leech > base.life_leech
        || r.pdr_pct > base.pdr_pct;
    let res_gain = (r.fr + r.lr + r.cr + r.pr) > (base.fr + base.lr + base.cr + base.pr);
    let life_gain = r.life_bo > base.life_bo + 5;
    !(dps_gain || skills_gain || mf_gain || bp_gain || combat_gain || res_gain || life_gain)
}

/// Format a concise crafting recommendation summary grouped by gem type / craft family.
#[must_use]
pub fn format_craft_recommendations(report: &CraftReport) -> String {
    format_craft_recommendations_styled(report, &Palette::plain())
}

/// Format a concise crafting recommendation summary with optional ANSI styling from `palette`.
#[must_use]
pub fn format_craft_recommendations_styled(report: &CraftReport, palette: &Palette) -> String {
    let mut lines: Vec<String> = Vec::new();
    let target_label = format!("{} ({})", report.char_name, report.char_class_name);
    let conf_str = format_confidence_pct(report.confidence_pct);
    let banner = format!(
        "=== Craft Recommendations: {target_label} | Lv {} | {} ===",
        report.char_level, report.diff_name
    );
    lines.push(format!("{}", palette.paint(palette.header, &banner)));
    let mut header_meta = format!(
        "Budget: {} rolls @ {conf_str} confidence (min {:.2}% / roll)",
        report.rolls,
        report.min_prob_per_roll * 100.0
    );
    if let Some(mats) = &report.owned_mats {
        let pgem_summary = format_pgem_summary(mats);
        header_meta.push_str(&format!(" | Owned: {} Jewels, {pgem_summary}", mats.jewels));
    }
    lines.push(header_meta);

    // Group best upgrade per recipe across all evaluated presets.
    struct BestRecipeRec<'a> {
        recipe: &'static CraftRecipe,
        preset_title: &'a str,
        preset_diff: &'a str,
        preset_offense: &'a str,
        upgrade: &'a RecipeUpgradeResult,
        tiebreaker_only: bool,
        owned_crafts: usize,
        owned_hit_chance: f64,
    }

    let mut by_recipe: HashMap<&'static str, BestRecipeRec<'_>> = HashMap::new();
    for preset in &report.presets {
        for up in &preset.upgrades {
            let owned_crafts = report
                .owned_mats
                .as_ref()
                .map_or(0, |m| m.crafts_available(up.recipe));
            let owned_hit_chance = if owned_crafts > 0 {
                hit_chance_in_rolls(up.any_upgrade_prob, owned_crafts)
            } else {
                0.0
            };
            let tb_only = is_tiebreaker_only(up.baseline.as_ref(), &up.realistic_target);
            let candidate = BestRecipeRec {
                recipe: up.recipe,
                preset_title: &preset.title,
                preset_diff: &preset.diff_name,
                preset_offense: &preset.offense,
                upgrade: up,
                tiebreaker_only: tb_only,
                owned_crafts,
                owned_hit_chance,
            };
            let replace = by_recipe.get(up.recipe.name).is_none_or(|prev| {
                let c_unlock = candidate.upgrade.realistic_target.unlocked_feasibility;
                let p_unlock = prev.upgrade.realistic_target.unlocked_feasibility;
                (c_unlock && !p_unlock)
                    || (c_unlock == p_unlock
                        && ((!candidate.tiebreaker_only && prev.tiebreaker_only)
                            || (candidate.tiebreaker_only == prev.tiebreaker_only
                                && candidate.upgrade.any_upgrade_prob
                                    > prev.upgrade.any_upgrade_prob)))
            });
            if replace {
                by_recipe.insert(up.recipe.name, candidate);
            }
        }
    }

    let family_order = [
        CraftFamily::Caster,
        CraftFamily::Blood,
        CraftFamily::HitPower,
        CraftFamily::Safety,
    ];
    let amulet_needs_ilvl_tip = !report.theoretical
        && !report.is_merc
        && (report.crafter_level / 2 + (report.gambler_level - 5).max(1) / 2) < 90;

    let mut printed_any_family = false;
    for family in family_order {
        if !report.evaluated_families.is_empty() && !report.evaluated_families.contains(&family) {
            continue;
        }
        let owned_gems = report
            .owned_mats
            .as_ref()
            .map(|m| m.gem_count_with_cube_up(family.gem_code()))
            .unwrap_or(0);
        let mut recs: Vec<&BestRecipeRec<'_>> = by_recipe
            .values()
            .filter(|r| r.recipe.family == family)
            .collect();

        if recs.is_empty() && owned_gems == 0 {
            continue;
        }
        printed_any_family = true;

        recs.sort_by(|a, b| {
            b.upgrade
                .realistic_target
                .unlocked_feasibility
                .cmp(&a.upgrade.realistic_target.unlocked_feasibility)
                .then_with(|| a.tiebreaker_only.cmp(&b.tiebreaker_only))
                .then_with(|| b.owned_hit_chance.total_cmp(&a.owned_hit_chance))
                .then_with(|| {
                    b.upgrade
                        .any_upgrade_prob
                        .total_cmp(&a.upgrade.any_upgrade_prob)
                })
                .then_with(|| a.recipe.name.cmp(b.recipe.name))
        });

        lines.push(String::new());
        let fam_head = if report.owned_mats.is_some() {
            format!(
                "{} ({owned_gems} owned) — {}:",
                family.gem_name(),
                family.as_str()
            )
        } else {
            format!("{} ({}):", family.as_str(), family.gem_name())
        };
        lines.push(format!(
            "{}",
            palette.paint(palette.option_header, &fam_head)
        ));

        if recs.is_empty() {
            lines.push(format!(
                "{}",
                palette.paint(palette.muted, "  No upgrades within budget — save gems.")
            ));
            continue;
        }

        for rec in recs {
            let up = rec.upgrade;
            let p_roll = up.any_upgrade_prob;
            let pct_roll = if p_roll >= 0.01 {
                format!("{:.1}%", p_roll * 100.0)
            } else {
                format!("{:.3}%", p_roll * 100.0)
            };
            let exp_rolls = if p_roll > 0.0 {
                (1.0 / p_roll).round() as usize
            } else {
                0
            };
            let owned_part = if report.owned_mats.is_some() {
                if rec.owned_crafts > 0 {
                    let noun = if rec.owned_crafts == 1 {
                        "craft"
                    } else {
                        "crafts"
                    };
                    format!(
                        "{} {noun} owned, {:.0}% chance in {}; ",
                        rec.owned_crafts,
                        rec.owned_hit_chance * 100.0,
                        rec.owned_crafts
                    )
                } else {
                    "0 crafts owned; ".to_owned()
                }
            } else {
                String::new()
            };
            let mut tags = Vec::new();
            if rec.tiebreaker_only {
                tags.push(format!(
                    "{}",
                    palette.paint(palette.muted, "[tiebreaker only]")
                ));
            }
            if rec.recipe.slot == CraftSlot::Amulet && amulet_needs_ilvl_tip {
                tags.push(format!(
                    "{}",
                    palette.paint(palette.warn, "(TZ amulets or wait Lv 93)")
                ));
            }
            let tag_str = if tags.is_empty() {
                String::new()
            } else {
                format!(" {}", tags.join(" "))
            };
            lines.push(format!(
                "  - {} ({owned_part}{pct_roll} / roll any upgrade, ~{exp_rolls} rolls){tag_str}",
                palette.paint(palette.crafted, rec.recipe.name)
            ));

            let best_mods = &up.realistic_target.candidate.mods_label;
            let min_mods = &up.min_upgrade.candidate.mods_label;
            let target_str = if best_mods == min_mods {
                best_mods.clone()
            } else {
                format!("{best_mods} (min: {min_mods})")
            };
            let delta = format_delta_summary(
                up.baseline.as_ref(),
                &up.realistic_target,
                rec.preset_diff,
                rec.preset_offense,
            );
            lines.push(format!(
                "    Target: {target_str} | {}: {delta}",
                rec.preset_title
            ));
        }
    }

    if !printed_any_family {
        lines.push(String::new());
        lines.push(format!(
            "No crafted upgrades achievable within {} rolls @ {conf_str} confidence.",
            report.rolls
        ));
    }

    lines.join("\n")
}

fn format_pgem_summary(mats: &OwnedCraftMats) -> String {
    let total_pgems: usize = mats.pgems.values().sum();
    let fmt_one = |label: &str, code: &str| -> String {
        let direct = mats.pgems.get(code).copied().unwrap_or(0);
        let with_cube = mats.gem_count_with_cube_up(code);
        if with_cube > direct {
            format!("{label}:{direct}(+{})", with_cube - direct)
        } else {
            format!("{label}:{direct}")
        }
    };
    format!(
        "{total_pgems} PGems ({} {} {} {})",
        fmt_one("Ruby", "gpr"),
        fmt_one("Amethyst", "gpv"),
        fmt_one("Sapphire", "gpb"),
        fmt_one("Emerald", "gpg"),
    )
}
