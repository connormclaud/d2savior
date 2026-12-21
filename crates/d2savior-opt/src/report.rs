//! Human-readable optimizer report formatters.

use std::collections::HashMap;
use std::fmt::Write as _;

use d2savior_core::enums::CharClass;
use engine::{BuildResult, CharmSpec};

use crate::paladin::{PALADIN_FCR_FRAMES, PALADIN_FHR_FRAMES};
use crate::respec::class_stat_growth;
use crate::sorc::{SORCERESS_FCR_FRAMES, SORCERESS_FHR_FRAMES};

/// Context for formatting build optimizer reports.
#[derive(Debug, Clone, Copy)]
pub struct ReportContext<'a> {
    pub char_class: CharClass,
    pub diff_name: &'a str,
    pub resist_penalty: Option<i32>,
    pub ele_res_penalty: i32,
    pub primary_skill_name: Option<&'a str>,
    pub primary_skill_base: i32,
    pub primary_inv_loc: Option<&'a str>,
    pub filler_skill_name: Option<&'a str>,
    pub has_aura: Option<bool>,
    pub required_flags: u32,
}

impl Default for ReportContext<'_> {
    fn default() -> Self {
        Self {
            char_class: CharClass::Sorceress,
            diff_name: "Hell",
            resist_penalty: None,
            ele_res_penalty: 0,
            primary_skill_name: None,
            primary_skill_base: 0,
            primary_inv_loc: None,
            filler_skill_name: None,
            has_aura: None,
            required_flags: 0,
        }
    }
}

fn default_difficulty_penalty(diff_name: &str) -> i32 {
    if diff_name.starts_with("Hell") {
        -100
    } else if diff_name.starts_with("Nightmare") {
        -40
    } else {
        0
    }
}

fn lookup_frames(table: &[(i32, i32)], bp: i32, fallback: i32) -> i32 {
    table
        .iter()
        .find(|&&(k, _)| k == bp)
        .map_or(fallback, |&(_, v)| v)
}

fn write_res_line(out: &mut String, res: &BuildResult, ctx: &ReportContext<'_>) {
    let penalty = ctx
        .resist_penalty
        .unwrap_or_else(|| default_difficulty_penalty(ctx.diff_name));
    let ele_penalty = penalty + ctx.ele_res_penalty;
    let _ = writeln!(
        out,
        "  {} Res: F:{}%({}) L:{}%({}) C:{}%({}) P:{}%({})",
        ctx.diff_name,
        res.fr,
        res.fr_raw - ele_penalty,
        res.lr,
        res.lr_raw - ele_penalty,
        res.cr,
        res.cr_raw - ele_penalty,
        res.pr,
        res.pr_raw - penalty,
    );
}

fn write_respec_stats_lines(out: &mut String, res: &BuildResult, char_class: CharClass) {
    let budget = res.respec_stat_budget;
    if budget < 0 {
        return;
    }
    let Ok(growth) = class_stat_growth(char_class) else {
        return;
    };
    let inv_str = res.alloc_str - growth.start_str;
    let inv_dex = res.alloc_dex - growth.start_dex;
    let inv_vit = res.alloc_vit - growth.start_vit;
    let inv_ene = res.alloc_ene - growth.start_ene;
    let total_str = res.alloc_str + res.gear_str + res.charm_str;
    let total_dex = res.alloc_dex + res.gear_dex + res.charm_dex;
    let _ = writeln!(
        out,
        "  Stats ({budget} pts): Str {} (+{inv_str}) | Dex {} (+{inv_dex}) | Vit {} (+{inv_vit}) | Ene {} (+{inv_ene})",
        res.alloc_str, res.alloc_dex, res.alloc_vit, res.alloc_ene
    );
    let _ = writeln!(
        out,
        "  Str/Dex from gear/inv: Str {:+} gear, {:+} inv (total {total_str}) | Dex {:+} gear, {:+} inv (total {total_dex})",
        res.gear_str, res.charm_str, res.gear_dex, res.charm_dex
    );
}

fn write_def_line(out: &mut String, res: &BuildResult) {
    if res.defense <= 0 && res.enemy_cth <= 0 && !res.has_shield {
        return;
    }
    out.push_str("  Def: ");
    let _ = write!(out, "{}", res.defense);
    if res.enemy_cth > 0 {
        let _ = write!(out, " ({}% hit)", res.enemy_cth);
    }
    if res.has_shield {
        let hs_suffix = if res.hs_active { " w/ HS" } else { "" };
        let _ = write!(
            out,
            " | Block: {}% (FBR {}%, {}f{hs_suffix})",
            res.block_pct, res.fbr, res.fbr_frames
        );
    }
    out.push('\n');
}

fn is_inv_loc(loc: &str) -> bool {
    loc == "inv" || loc.ends_with(" Inv")
}

fn write_charm_diff_lines(
    out: &mut String,
    res_charms: &[CharmSpec],
    pool_charms: &[CharmSpec],
    primary_inv_loc: Option<&str>,
) {
    let inv_loc = primary_inv_loc.or_else(|| {
        pool_charms
            .iter()
            .chain(res_charms.iter())
            .find(|c| is_inv_loc(&c.loc))
            .map(|c| c.loc.as_str())
    });

    let inv_charms: Vec<&CharmSpec> = inv_loc.map_or_else(Vec::new, |loc| {
        pool_charms.iter().filter(|c| c.loc == loc).collect()
    });
    if res_charms.is_empty() && inv_charms.is_empty() {
        return;
    }

    let mut kept_counts: HashMap<&CharmSpec, usize> = HashMap::new();
    if let Some(loc) = inv_loc {
        for c in res_charms {
            if c.loc == loc {
                *kept_counts.entry(c).or_insert(0) += 1;
            }
        }
    }

    let mut remove: Vec<&CharmSpec> = Vec::new();
    let mut keep: Vec<&CharmSpec> = Vec::new();
    for &c in &inv_charms {
        if let Some(cnt) = kept_counts.get_mut(c)
            && *cnt > 0
        {
            *cnt -= 1;
            keep.push(c);
        } else {
            remove.push(c);
        }
    }
    if let Some(loc) = inv_loc {
        for c in res_charms {
            if c.loc == loc
                && let Some(cnt) = kept_counts.get_mut(c)
                && *cnt > 0
            {
                *cnt -= 1;
                keep.push(c);
            }
        }
    }

    let mut add_counts: HashMap<&CharmSpec, usize> = HashMap::new();
    for c in res_charms {
        if inv_loc != Some(c.loc.as_str()) {
            *add_counts.entry(c).or_insert(0) += 1;
        }
    }
    let mut add: Vec<&CharmSpec> = Vec::new();
    for c in pool_charms {
        if inv_loc != Some(c.loc.as_str())
            && let Some(cnt) = add_counts.get_mut(c)
            && *cnt > 0
        {
            *cnt -= 1;
            add.push(c);
        }
    }
    for c in res_charms {
        if inv_loc != Some(c.loc.as_str())
            && let Some(cnt) = add_counts.get_mut(c)
            && *cnt > 0
        {
            *cnt -= 1;
            add.push(c);
        }
    }

    let _ = writeln!(out, "    - Charms  :");
    out.push_str("      - remove: ");
    if remove.is_empty() {
        out.push_str("none\n");
    } else {
        for (i, c) in remove.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            out.push_str(&c.name);
        }
        out.push('\n');
    }

    out.push_str("      - keep  : ");
    if keep.is_empty() {
        out.push_str("none\n");
    } else {
        for (i, c) in keep.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            out.push_str(&c.name);
        }
        out.push('\n');
    }

    out.push_str("      - add   : ");
    if add.is_empty() {
        out.push_str("none\n");
    } else {
        for (i, c) in add.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            if c.loc.is_empty() {
                out.push_str(&c.name);
            } else {
                let _ = write!(out, "{} [{}]", c.name, c.loc);
            }
        }
        out.push('\n');
    }
}

fn write_common_option_body(
    out: &mut String,
    res: &BuildResult,
    charms: &[CharmSpec],
    ctx: &ReportContext<'_>,
) {
    write_res_line(out, res, ctx);
    write_respec_stats_lines(out, res, ctx.char_class);
    write_def_line(out, res);
    if ctx.required_flags != 0 && res.gear_flags != 0 {
        let names = engine::gear_flag::format_mask(res.gear_flags);
        if !names.is_empty() {
            let _ = writeln!(out, "  Flags: {}", names.join(", "));
        }
    }
    if res.bo_lvl > 0 {
        let _ = writeln!(
            out,
            "  Life: {} (BO lvl {}: {}) | Mana (BO): {} | Charm slots: {}",
            res.life_no_bo, res.bo_lvl, res.life_bo, res.mana_bo, res.charm_slots
        );
    } else {
        let _ = writeln!(
            out,
            "  Life: {} | Mana: {} | Charm slots: {}",
            res.life_no_bo, res.mana_bo, res.charm_slots
        );
    }
    for it in &res.items {
        if it.loc.is_empty() {
            let _ = writeln!(out, "    - {:<8}: {}", it.slot, it.name);
        } else {
            let _ = writeln!(out, "    - {:<8}: {} ({})", it.slot, it.name, it.loc);
        }
    }
    write_charm_diff_lines(out, &res.charms, charms, ctx.primary_inv_loc);
}

fn write_paladin_option(
    out: &mut String,
    header: &str,
    res: &BuildResult,
    charms: &[CharmSpec],
    ctx: &ReportContext<'_>,
) {
    let _ = writeln!(out, "{header}");
    let skill_str = ctx.primary_skill_name.map_or_else(
        || format!("Skills: +{}", res.skills),
        |pname| {
            let is_aura = ctx
                .has_aura
                .unwrap_or(matches!(pname, "Holy Fire" | "Holy Freeze" | "Holy Shock"));
            let extra = if is_aura {
                res.aura_skill_bonus
            } else {
                res.action_skill_bonus
            };
            let total_lvl = ctx.primary_skill_base + res.skills + res.primary_skill_bonus + extra;
            format!("Skills: +{} ({pname} lvl {total_lvl})", res.skills)
        },
    );

    out.push_str("  ");
    if res.dps > 0.0 {
        let shown_dps = if res.raw_dps > 0.0 {
            res.raw_dps
        } else {
            res.dps
        };
        let atk_label = if res.used_zeal {
            "Zeal"
        } else if let Some(pname) = ctx.primary_skill_name
            && matches!(
                pname,
                "Sacrifice"
                    | "Charge"
                    | "Vengeance"
                    | "Smite"
                    | "Blessed Hammer"
                    | "Fist of the Heavens"
                    | "Holy Bolt"
            )
        {
            pname
        } else if res.cth == 0 {
            "Smite"
        } else {
            "Attack"
        };
        let _ = write!(out, "DPS: {shown_dps:.0} ({atk_label}) | ");
        if res.cth > 0 {
            let _ = write!(out, "AR: {} ({}%) | ", res.ar, res.cth);
        }
    }

    let cbf = if res.cbf { "Yes" } else { "No" };
    let _ = write!(
        out,
        "{skill_str} | CBF: {cbf} | IAS: {}% (BP {}%, ",
        res.ias, res.ias_bp
    );
    if res.ias_last_frames > 0 {
        let _ = write!(out, "{}/{}f", res.ias_frames, res.ias_last_frames);
    } else {
        let _ = write!(out, "{}f", res.ias_frames);
    }
    let _ = write!(out, ") | CB: {}%", res.cb);
    if res.ow > 0 {
        let _ = write!(out, " | OW: {}%", res.ow);
    }
    if res.pdr_pct != 0 || res.life_leech != 0 {
        let _ = write!(out, " | DR: {}% | LL: {}%", res.pdr_pct, res.life_leech);
    }
    out.push('\n');

    let fhr_f = lookup_frames(&PALADIN_FHR_FRAMES, res.fhr_bp, 9);
    let fcr_f = lookup_frames(&PALADIN_FCR_FRAMES, res.fcr_bp, 15);
    let _ = writeln!(
        out,
        "  FHR: {}% (BP {}%, {fhr_f}f) | FCR: {}% (BP {}%, {fcr_f}f) | FRW: {}% | MF: {}%",
        res.fhr, res.fhr_bp, res.fcr, res.fcr_bp, res.frw, res.mf
    );

    let pal_ctx = ReportContext {
        char_class: CharClass::Paladin,
        ..*ctx
    };
    write_common_option_body(out, res, charms, &pal_ctx);
}

fn write_sorc_option(
    out: &mut String,
    header: &str,
    res: &BuildResult,
    charms: &[CharmSpec],
    ctx: &ReportContext<'_>,
) {
    let _ = writeln!(out, "{header}");
    out.push_str("  ");
    if res.dps > 0.0 {
        match ctx.filler_skill_name {
            Some(filler) => {
                let _ = write!(out, "DPS: {:.0} (Blizz + {filler}) | ", res.dps);
            }
            None => {
                let _ = write!(out, "DPS: {:.0} (Blizz) | ", res.dps);
            }
        }
    }
    let _ = write!(out, "Skills: +{}", res.skills);
    if res.blizz_avg > 0.0 || res.cm_pierce != 0 {
        let _ = write!(
            out,
            " | Blizz Avg: {:.0} | CM: {}%",
            res.blizz_avg, res.cm_pierce
        );
    }
    out.push('\n');

    let fcr_f = lookup_frames(&SORCERESS_FCR_FRAMES, res.fcr_bp, 13);
    let fhr_f = lookup_frames(&SORCERESS_FHR_FRAMES, res.fhr_bp, 15);
    let _ = writeln!(
        out,
        "  FCR: {}% (BP {}%, {fcr_f}f) | FHR: {}% (BP {}%, {fhr_f}f) | FRW: {}% | MF: {}%",
        res.fcr, res.fcr_bp, res.fhr, res.fhr_bp, res.frw, res.mf
    );

    let sorc_ctx = ReportContext {
        char_class: CharClass::Sorceress,
        ..*ctx
    };
    write_common_option_body(out, res, charms, &sorc_ctx);
}

/// Format [`BuildResult`] options into a human-readable report.
#[must_use]
pub fn format_build_report(
    title: &str,
    results: &[BuildResult],
    charms: &[CharmSpec],
    ctx: &ReportContext<'_>,
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "=== {title} ===");
    if results.is_empty() {
        out.push_str("  No loadout found matching all constraints.");
        return out;
    }

    for (idx, res) in results.iter().enumerate() {
        let header = format!(
            "Option #{} (evaluated {} pruned sets):",
            idx + 1,
            res.evaluated_candidates
        );
        match ctx.char_class {
            CharClass::Paladin => write_paladin_option(&mut out, &header, res, charms, ctx),
            _ => write_sorc_option(&mut out, &header, res, charms, ctx),
        }
    }

    out.truncate(out.trim_end_matches('\n').len());
    out
}

/// Format labeled build trade-off options into a human-readable report.
#[must_use]
pub fn format_labeled_build_report(
    title: &str,
    options: &[(String, BuildResult)],
    charms: &[CharmSpec],
    ctx: &ReportContext<'_>,
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "=== {title} ===");
    if options.is_empty() {
        out.push_str("  No loadout found matching all constraints.");
        return out;
    }

    for (idx, (label, res)) in options.iter().enumerate() {
        let header = format!(
            "Option #{}: {label} (evaluated {} pruned sets):",
            idx + 1,
            res.evaluated_candidates
        );
        match ctx.char_class {
            CharClass::Paladin => write_paladin_option(&mut out, &header, res, charms, ctx),
            _ => write_sorc_option(&mut out, &header, res, charms, ctx),
        }
    }

    out.truncate(out.trim_end_matches('\n').len());
    out
}

/// Format Paladin leveling trade-off options into a human-readable report.
#[must_use]
pub fn format_paladin_leveling_report(
    title: &str,
    options: &[(String, BuildResult)],
    charms: &[CharmSpec],
    ctx: &ReportContext<'_>,
) -> String {
    format_labeled_build_report(title, options, charms, ctx)
}
