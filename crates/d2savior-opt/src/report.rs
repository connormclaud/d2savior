//! Human-readable optimizer report formatters.

use std::collections::HashMap;
use std::fmt::Write as _;

use engine::{BuildResult, CharmSpec, LkSurvivalProfile, lk_metrics};

use crate::common::{OptClass, format_item_id};
use crate::paladin::{PALADIN_FCR_FRAMES, PALADIN_FHR_FRAMES};
use crate::palette::{DeltaSign, Palette};
use crate::respec::class_stat_growth;
use crate::sorc::{SORCERESS_FCR_FRAMES, SORCERESS_FHR_FRAMES};

/// Optional Lower Kurast summary context attached to `SearchMode::Lk` reports.
#[derive(Debug, Clone, Copy)]
pub struct LkReportContext<'a> {
    pub char_level: i32,
    pub profile: &'a LkSurvivalProfile,
}

/// Context for formatting build optimizer reports.
#[derive(Debug, Clone, Copy)]
pub struct ReportContext<'a> {
    pub char_class: OptClass,
    pub diff_name: &'a str,
    pub resist_penalty: Option<i32>,
    pub ele_res_penalty: i32,
    pub primary_skill_name: Option<&'a str>,
    pub primary_skill_base: i32,
    pub primary_inv_loc: Option<&'a str>,
    pub filler_skill_name: Option<&'a str>,
    pub has_aura: Option<bool>,
    pub required_flags: u32,
    pub lk_report: Option<LkReportContext<'a>>,
    pub palette: Palette,
    pub show_id: bool,
    pub monte_carlo_trials: usize,
    pub uber_mc_boss: crate::uber_mc::UberMcBoss,
    pub char_level: i32,
}

impl Default for ReportContext<'_> {
    fn default() -> Self {
        Self {
            char_class: OptClass::Sorceress,
            diff_name: "Hell",
            resist_penalty: None,
            ele_res_penalty: 0,
            primary_skill_name: None,
            primary_skill_base: 0,
            primary_inv_loc: None,
            filler_skill_name: None,
            has_aura: None,
            required_flags: 0,
            lk_report: None,
            palette: Palette::plain(),
            show_id: false,
            monte_carlo_trials: 0,
            uber_mc_boss: crate::uber_mc::UberMcBoss::Mephisto,
            char_level: 89,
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
    let p = &ctx.palette;
    let _ = writeln!(
        out,
        "  {} Res: {} {} {} {}",
        ctx.diff_name,
        p.res_token('F', p.res_fire, res.fr, res.fr_raw - ele_penalty),
        p.res_token('L', p.res_light, res.lr, res.lr_raw - ele_penalty),
        p.res_token('C', p.res_cold, res.cr, res.cr_raw - ele_penalty),
        p.res_token('P', p.res_poison, res.pr, res.pr_raw - penalty),
    );
}

fn write_respec_stats_lines(out: &mut String, res: &BuildResult, char_class: OptClass) {
    let budget = res.respec_stat_budget;
    if budget < 0 {
        return;
    }
    let growth = class_stat_growth(char_class);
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

/// Effective single-hit physical HP from BO Life and `% Damage Reduced` (D2R 50% hard cap).
fn physical_ehp(life_bo: i32, pdr_pct: i32) -> i32 {
    let pdr = pdr_pct.clamp(0, 50);
    (f64::from(life_bo.max(0)) / (1.0 - f64::from(pdr) / 100.0)).round() as i32
}

fn write_def_line(out: &mut String, res: &BuildResult) {
    let has_def = res.defense > 0 || res.enemy_cth > 0;
    let has_pdr = res.pdr_pct > 0;
    if !has_def && !res.has_shield && !has_pdr {
        return;
    }
    out.push_str("  ");
    let mut need_sep = false;
    if has_def || res.has_shield {
        let _ = write!(out, "Def: {}", res.defense);
        if res.enemy_cth > 0 {
            let _ = write!(out, " ({}% hit)", res.enemy_cth);
        }
        need_sep = true;
    }
    if res.has_shield {
        let hs_suffix = if res.hs_active { " w/ HS" } else { "" };
        let _ = write!(
            out,
            " | Block: {}% (FBR {}%, {}f{hs_suffix})",
            res.block_pct, res.fbr, res.fbr_frames
        );
        need_sep = true;
    }
    if has_pdr {
        if need_sep {
            out.push_str(" | ");
        }
        if res.life_bo > 0 {
            let ehp = physical_ehp(res.life_bo, res.pdr_pct);
            let _ = write!(out, "DR: {}% (Phys EHP: {ehp})", res.pdr_pct);
        } else {
            let _ = write!(out, "DR: {}%", res.pdr_pct);
        }
    }
    out.push('\n');
}

fn is_inv_loc(loc: &str) -> bool {
    loc == "inv" || loc.ends_with(" Inv")
}

fn format_id_suffix(guid: u32, show_id: bool, palette: &Palette) -> String {
    if !show_id || guid == 0 {
        return String::new();
    }
    let tag = format!("[{}]", format_item_id(guid));
    format!(" {}", palette.paint(palette.muted, &tag))
}

fn format_charm_styled(c: &CharmSpec, show_id: bool, palette: &Palette) -> String {
    let styled = palette.item_name(&c.name, c.rarity, false, false);
    let id_suffix = format_id_suffix(c.guid, show_id, palette);
    format!("{styled}{id_suffix}")
}

fn format_charm_plain(c: &CharmSpec, show_id: bool) -> String {
    if show_id && c.guid != 0 {
        format!("{} [{}]", c.name, format_item_id(c.guid))
    } else {
        c.name.clone()
    }
}

fn write_wrapped_charm_names(
    out: &mut String,
    charms: &[&CharmSpec],
    indent: &str,
    palette: &Palette,
    show_id: bool,
) {
    // Collapse identical consecutive/repeated names within the group with a `Nx ` prefix
    // (unless `show_id` is enabled and items have distinct non-zero GUIDs).
    let mut order: Vec<(&str, engine::ItemRarity, u32, usize)> = Vec::new();
    let mut seen: HashMap<(&str, engine::ItemRarity, u32), usize> = HashMap::new();
    for c in charms {
        let guid_key = if show_id { c.guid } else { 0 };
        let key = (c.name.as_str(), c.rarity, guid_key);
        if let Some(&idx) = seen.get(&key) {
            order[idx].3 += 1;
        } else {
            seen.insert(key, order.len());
            order.push((c.name.as_str(), c.rarity, guid_key, 1));
        }
    }

    const MAX_LINE_COLS: usize = 96;
    let mut col = indent.len();
    out.push_str(indent);
    for (i, (name, rarity, guid, count)) in order.into_iter().enumerate() {
        let id_plain_len = if show_id && guid != 0 { 13 } else { 0 }; // " [0xXXXXXXXX]"
        let plain_len = if count > 1 {
            format!("{count}x {name}").len() + id_plain_len
        } else {
            name.len() + id_plain_len
        };
        let sep_len = if i > 0 { 2 } else { 0 };
        if i > 0 && col + sep_len + plain_len > MAX_LINE_COLS {
            out.push_str(",\n");
            out.push_str(indent);
            col = indent.len();
        } else if i > 0 {
            out.push_str(", ");
            col += 2;
        }
        if count > 1 {
            let qty = format!("{count}x ");
            let _ = write!(out, "{qty}");
            col += qty.len();
        }
        out.push_str(&palette.item_name(name, rarity, false, false));
        out.push_str(&format_id_suffix(guid, show_id, palette));
        col += name.len() + id_plain_len;
    }
    out.push('\n');
}

fn write_styled_charm_diff(
    out: &mut String,
    remove: &[&CharmSpec],
    keep: &[&CharmSpec],
    add: &[&CharmSpec],
    palette: &Palette,
    show_id: bool,
) {
    let _ = writeln!(out, "    - Charms  :");
    let _ = write!(out, "      {} ", palette.paint(palette.bad, "- remove:"));
    if remove.is_empty() {
        let _ = writeln!(out, "{}", palette.paint(palette.muted, "none"));
    } else if remove.len() == 1 {
        let _ = writeln!(out, "{}", format_charm_styled(remove[0], show_id, palette));
    } else {
        out.push('\n');
        write_wrapped_charm_names(out, remove, "        ", palette, show_id);
    }

    let _ = write!(out, "      {} ", palette.paint(palette.muted, "= keep  :"));
    if keep.is_empty() {
        let _ = writeln!(out, "{}", palette.paint(palette.muted, "none"));
    } else if keep.len() == 1 {
        let _ = writeln!(out, "{}", format_charm_styled(keep[0], show_id, palette));
    } else {
        out.push('\n');
        write_wrapped_charm_names(out, keep, "        ", palette, show_id);
    }

    let _ = write!(out, "      {} ", palette.paint(palette.good, "+ add   :"));
    if add.is_empty() {
        let _ = writeln!(out, "{}", palette.paint(palette.muted, "none"));
    } else {
        let mut groups: Vec<(&str, Vec<&CharmSpec>)> = Vec::new();
        let mut group_idx: HashMap<&str, usize> = HashMap::new();
        for &c in add {
            let loc = c.loc.as_str();
            if let Some(&idx) = group_idx.get(loc) {
                groups[idx].1.push(c);
            } else {
                group_idx.insert(loc, groups.len());
                groups.push((loc, vec![c]));
            }
        }
        out.push('\n');
        for (loc, list) in groups {
            if loc.is_empty() {
                write_wrapped_charm_names(out, &list, "        ", palette, show_id);
            } else {
                let _ = writeln!(out, "        {}", palette.loc_brackets(loc));
                write_wrapped_charm_names(out, &list, "          ", palette, show_id);
            }
        }
    }
}

fn write_charm_diff_lines(
    out: &mut String,
    res_charms: &[CharmSpec],
    pool_charms: &[CharmSpec],
    primary_inv_loc: Option<&str>,
    palette: &Palette,
    show_id: bool,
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

    if palette.enabled {
        write_styled_charm_diff(out, &remove, &keep, &add, palette, show_id);
        return;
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
            out.push_str(&format_charm_plain(c, show_id));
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
            out.push_str(&format_charm_plain(c, show_id));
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
            let name_with_id = format_charm_plain(c, show_id);
            if c.loc.is_empty() {
                out.push_str(&name_with_id);
            } else {
                let _ = write!(out, "{name_with_id} [{}]", c.loc);
            }
        }
        out.push('\n');
    }
}

fn write_gear_lines(
    out: &mut String,
    items: &[engine::ItemSpec],
    primary_inv_loc: Option<&str>,
    palette: &Palette,
    show_id: bool,
) {
    let primary_eq_loc = primary_inv_loc
        .and_then(|s| s.strip_suffix(" Inv"))
        .map(|name| format!("{name} Equipped"));
    for it in items {
        let styled_name = palette.item_name(&it.name, it.rarity, it.is_runeword, it.is_ethereal);
        let id_suffix = format_id_suffix(it.guid, show_id, palette);
        if it.loc.is_empty() {
            let _ = writeln!(out, "    - {:<8}: {styled_name}{id_suffix}", it.slot);
        } else if palette.enabled
            && let Some(eq_loc) = primary_eq_loc.as_deref()
        {
            if it.loc == eq_loc {
                let prefix = format!("= {:<8}:", it.slot);
                let _ = writeln!(
                    out,
                    "    {} {styled_name} {}{id_suffix}",
                    palette.paint(palette.muted, &prefix),
                    palette.loc_parens(&it.loc)
                );
            } else {
                let prefix = format!("+ {:<8}:", it.slot);
                let loc_tag = format!("({})", it.loc);
                let _ = writeln!(
                    out,
                    "    {} {styled_name} {}{id_suffix}",
                    palette.paint(palette.good, &prefix),
                    palette.paint(palette.good, &loc_tag)
                );
            }
        } else {
            let _ = writeln!(
                out,
                "    - {:<8}: {styled_name} {}{id_suffix}",
                it.slot,
                palette.loc_parens(&it.loc)
            );
        }
    }
}

fn write_common_option_body(
    out: &mut String,
    res: &BuildResult,
    charms: &[CharmSpec],
    ctx: &ReportContext<'_>,
) {
    let p = &ctx.palette;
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
            "  {} {} (BO lvl {}: {}) | {} {} | Charm slots: {}",
            p.paint(p.life, "Life:"),
            res.life_no_bo,
            res.bo_lvl,
            res.life_bo,
            p.paint(p.mana, "Mana (BO):"),
            res.mana_bo,
            res.charm_slots
        );
    } else {
        let _ = writeln!(
            out,
            "  {} {} | {} {} | Charm slots: {}",
            p.paint(p.life, "Life:"),
            res.life_no_bo,
            p.paint(p.mana, "Mana:"),
            res.mana_bo,
            res.charm_slots
        );
    }
    write_gear_lines(out, &res.items, ctx.primary_inv_loc, p, ctx.show_id);
    write_charm_diff_lines(
        out,
        &res.charms,
        charms,
        ctx.primary_inv_loc,
        p,
        ctx.show_id,
    );
    if ctx.monte_carlo_trials > 0
        && ctx.char_class == OptClass::Paladin
        && (res.raw_dps > 0.0 || res.dps > 0.0)
    {
        // Uber Mephisto has Lv20 Conviction (-125% F/L/C res); apply any missing portion when
        // running --monte-carlo on a non-Conviction preset (e.g. -b uber or -b max-res).
        // Uber Lilith has no Conviction aura, so keep resistances unmodified.
        let extra_conv_pen = match ctx.uber_mc_boss {
            crate::uber_mc::UberMcBoss::Mephisto => (-125 - ctx.ele_res_penalty).min(0),
            crate::uber_mc::UberMcBoss::Lilith => 0,
        };
        let mc_inp =
            crate::uber_mc::UberMcInput::from_build_result(res, ctx.char_level, extra_conv_pen);
        let mc_rep =
            crate::uber_mc::simulate_uber_boss(ctx.uber_mc_boss, &mc_inp, ctx.monte_carlo_trials);
        out.push_str(&crate::uber_mc::format_uber_mc_report(&mc_rep, p));
    }
}

fn write_paladin_option(
    out: &mut String,
    header: &str,
    res: &BuildResult,
    charms: &[CharmSpec],
    ctx: &ReportContext<'_>,
) {
    let _ = writeln!(out, "{header}");
    let p = &ctx.palette;
    let skill_str = ctx.primary_skill_name.map_or_else(
        || format!("{} +{}", p.paint(p.skill, "Skills:"), res.skills),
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
            format!(
                "{} +{} ({pname} lvl {total_lvl})",
                p.paint(p.skill, "Skills:"),
                res.skills
            )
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
        char_class: OptClass::Paladin,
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
        let primary = ctx.primary_skill_name.unwrap_or("Blizz");
        match ctx.filler_skill_name {
            Some(filler) => {
                let _ = write!(out, "DPS: {:.0} ({primary} + {filler}) | ", res.dps);
            }
            None => {
                let _ = write!(out, "DPS: {:.0} ({primary}) | ", res.dps);
            }
        }
    }
    let p = &ctx.palette;
    let _ = write!(out, "{} +{}", p.paint(p.skill, "Skills:"), res.skills);
    if res.blizz_avg > 0.0 {
        let _ = write!(
            out,
            " | Blizz Avg: {:.0} | CM: {}%",
            res.blizz_avg, res.cm_pierce
        );
    } else if res.cm_pierce != 0 {
        let _ = write!(out, " | CM: {}%", res.cm_pierce);
    }
    out.push('\n');

    let fcr_f = lookup_frames(&SORCERESS_FCR_FRAMES, res.fcr_bp, 13);
    let fhr_f = lookup_frames(&SORCERESS_FHR_FRAMES, res.fhr_bp, 15);
    let _ = writeln!(
        out,
        "  FCR: {}% (BP {}%, {fcr_f}f) | FHR: {}% (BP {}%, {fhr_f}f) | FRW: {}% | MF: {}%",
        res.fcr, res.fcr_bp, res.fhr, res.fhr_bp, res.frw, res.mf
    );

    if let Some(lk) = ctx.lk_report {
        let efrw = (150 * res.frw.max(0)) / (150 + res.frw.max(0));
        let ref_efrw = (150 * 56) / (150 + 56);
        let t_walk = 3.0 * (1.0 + (2.0 / 3.0) * f64::from(ref_efrw) / 100.0)
            / (1.0 + (2.0 / 3.0) * f64::from(efrw) / 100.0);
        let t_tele = 7.0 * (f64::from(fcr_f) / 7.0);
        let t_run = 5.2 + 4.0 + t_tele + t_walk;
        let runs_hr = 3600.0 / t_run;
        let chests_hr = runs_hr * 6.0;
        let m = lk_metrics(
            res.life_bo,
            res.dr_flat,
            res.pdr_pct,
            res.defense,
            res.block_pct,
            res.fhr,
            lk.char_level,
            engine::CharClass::Sorceress,
            lk.profile,
        );
        let doom_ape_pct = m
            .stun_probs
            .iter()
            .find(|(n, _)| n == "DoomApe")
            .map_or(0.0, |(_, p)| p * 100.0);
        let hulk_pct = m
            .stun_probs
            .iter()
            .find(|(n, _)| n == "Hulk")
            .map_or(0.0, |(_, p)| p * 100.0);
        let _ = writeln!(
            out,
            "  LK Est: ~{runs_hr:.0} runs/hr (~{chests_hr:.0} chests/hr, {t_run:.1}s/run) | Stun (1/12 thr {:.0}): DoomApe {doom_ape_pct:.0}% | Hulk {hulk_pct:.0}% | HTD: Fanat+ES {:.1} | Might+Amp {:.1}",
            m.stun_threshold, m.fanat_es_htd, m.might_amp_htd
        );
    }

    let sorc_ctx = ReportContext {
        char_class: OptClass::Sorceress,
        ..*ctx
    };
    write_common_option_body(out, res, charms, &sorc_ctx);
}

fn format_option_header(
    idx: usize,
    label: Option<&str>,
    evaluated: usize,
    palette: &Palette,
) -> String {
    let head = label.map_or_else(
        || format!("Option #{}", idx + 1),
        |lbl| format!("Option #{}: {lbl}", idx + 1),
    );
    let eval_txt = format!("(evaluated {evaluated} pruned sets):");
    format!(
        "{} {}",
        palette.paint(palette.option_header, &head),
        palette.paint(palette.muted, &eval_txt)
    )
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
    let banner = format!("=== {title} ===");
    let _ = writeln!(out, "{}", ctx.palette.paint(ctx.palette.header, &banner));
    if results.is_empty() {
        let msg = "  No loadout found matching all constraints.";
        let _ = write!(out, "{}", ctx.palette.paint(ctx.palette.warn, msg));
        return out;
    }

    for (idx, res) in results.iter().enumerate() {
        let header = format_option_header(idx, None, res.evaluated_candidates, &ctx.palette);
        match ctx.char_class {
            OptClass::Paladin => write_paladin_option(&mut out, &header, res, charms, ctx),
            OptClass::Sorceress => write_sorc_option(&mut out, &header, res, charms, ctx),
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
    let banner = format!("=== {title} ===");
    let _ = writeln!(out, "{}", ctx.palette.paint(ctx.palette.header, &banner));
    if options.is_empty() {
        let msg = "  No loadout found matching all constraints.";
        let _ = write!(out, "{}", ctx.palette.paint(ctx.palette.warn, msg));
        return out;
    }

    for (idx, (label, res)) in options.iter().enumerate() {
        let header = format_option_header(idx, Some(label), res.evaluated_candidates, &ctx.palette);
        match ctx.char_class {
            OptClass::Paladin => write_paladin_option(&mut out, &header, res, charms, ctx),
            OptClass::Sorceress => write_sorc_option(&mut out, &header, res, charms, ctx),
        }
    }

    out.truncate(out.trim_end_matches('\n').len());
    out
}

/// Compact one-line build summary shared by socket and craft reports.
#[must_use]
pub(crate) fn format_build_brief(
    res: &BuildResult,
    diff_name: &str,
    offense: &str,
    target_type: engine::TargetType,
    show_regen: bool,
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
    if show_regen && offense == "jab" && res.regen_hps > 0.0 {
        parts.push(format!("Regen: {:.0} HP/s", res.regen_hps));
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
    parts.push(format!(
        "{diff_name} Res: {} {} {} {}",
        palette.res_token_short('F', palette.res_fire, res.fr),
        palette.res_token_short('L', palette.res_light, res.lr),
        palette.res_token_short('C', palette.res_cold, res.cr),
        palette.res_token_short('P', palette.res_poison, res.pr),
    ));
    parts.push(format!(
        "{} {}",
        palette.paint(palette.life, "Life:"),
        res.life_bo
    ));
    if res.defense > 0 {
        parts.push(format!("Def: {}", res.defense));
    }
    parts.join(" | ")
}

/// Output style selector for [`format_delta_summary`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeltaSummaryStyle {
    Craft,
    Socket,
}

const fn sign_cmp(before: i32, after: i32) -> DeltaSign {
    if after > before {
        DeltaSign::Positive
    } else if after < before {
        DeltaSign::Negative
    } else {
        DeltaSign::Neutral
    }
}

fn sign_cmp_f64(before: f64, after: f64) -> DeltaSign {
    if after > before {
        DeltaSign::Positive
    } else if after < before {
        DeltaSign::Negative
    } else {
        DeltaSign::Neutral
    }
}

struct DeltaCollector<'a> {
    deltas: Vec<String>,
    has_loss: bool,
    palette: &'a Palette,
}

impl<'a> DeltaCollector<'a> {
    fn new(palette: &'a Palette) -> Self {
        Self {
            deltas: Vec::new(),
            has_loss: false,
            palette,
        }
    }

    fn push(&mut self, text: &str, sign: DeltaSign) {
        if sign == DeltaSign::Negative {
            self.has_loss = true;
        }
        self.deltas
            .push(format!("{}", self.palette.signed_delta(text, sign)));
    }

    fn push_i32(&mut self, text: impl AsRef<str>, before: i32, after: i32) {
        self.push(text.as_ref(), sign_cmp(before, after));
    }

    fn push_f64(&mut self, text: impl AsRef<str>, before: f64, after: f64) {
        self.push(text.as_ref(), sign_cmp_f64(before, after));
    }
}

/// Format a compact before/after stat delta summary shared by craft and socket reports.
///
/// Returns `(formatted_delta, has_loss)` where `has_loss` is `true` if any metric regressed.
#[must_use]
pub(crate) fn format_delta_summary(
    baseline: Option<&BuildResult>,
    result: &BuildResult,
    unlocked_feasibility: bool,
    diff_name: &str,
    offense: &str,
    style: DeltaSummaryStyle,
    palette: &Palette,
) -> (String, bool) {
    let Some(b) = baseline else {
        let msg = match style {
            DeltaSummaryStyle::Craft => {
                format!("{}", palette.paint(palette.good, "Unlocks feasible build!"))
            }
            DeltaSummaryStyle::Socket => "Unlocks feasible build!".to_owned(),
        };
        return (msg, false);
    };
    if unlocked_feasibility {
        let msg = match style {
            DeltaSummaryStyle::Craft => {
                format!("{}", palette.paint(palette.good, "Unlocks feasible build!"))
            }
            DeltaSummaryStyle::Socket => "Unlocks feasible build!".to_owned(),
        };
        return (msg, false);
    }

    let r = result;
    let mut out = DeltaCollector::new(palette);

    if r.skills != b.skills {
        out.push_i32(
            format!("Skills {:+}->{:+}", b.skills, r.skills),
            b.skills,
            r.skills,
        );
    }
    if r.dps > 0.0 && (r.dps - b.dps).abs() >= 1.0 {
        out.push_f64(format!("DPS {:.0}->{:.0}", b.dps, r.dps), b.dps, r.dps);
    }

    match style {
        DeltaSummaryStyle::Craft => {
            if r.mf != b.mf {
                out.push_i32(format!("MF {}%->{}%", b.mf, r.mf), b.mf, r.mf);
            }
            if offense == "caster" && r.fcr_bp != b.fcr_bp {
                out.push_i32(
                    format!("FCR BP {}%->{}%", b.fcr_bp, r.fcr_bp),
                    b.fcr_bp,
                    r.fcr_bp,
                );
            } else if offense == "caster" && r.fcr != b.fcr {
                out.push_i32(format!("FCR {}%->{}%", b.fcr, r.fcr), b.fcr, r.fcr);
            }
            if offense != "caster" && r.ias_bp != b.ias_bp {
                out.push_i32(
                    format!("IAS BP {}%->{}%", b.ias_bp, r.ias_bp),
                    b.ias_bp,
                    r.ias_bp,
                );
            }
            if offense != "caster" && r.cb != b.cb {
                out.push_i32(format!("CB {}%->{}%", b.cb, r.cb), b.cb, r.cb);
            }
            if r.life_leech != b.life_leech {
                out.push_i32(
                    format!("LL {}%->{}%", b.life_leech, r.life_leech),
                    b.life_leech,
                    r.life_leech,
                );
            }
            if r.pdr_pct != b.pdr_pct {
                out.push_i32(
                    format!("PDR {}%->{}%", b.pdr_pct, r.pdr_pct),
                    b.pdr_pct,
                    r.pdr_pct,
                );
            }
            if r.fhr_bp != b.fhr_bp {
                out.push_i32(
                    format!("FHR BP {}%->{}%", b.fhr_bp, r.fhr_bp),
                    b.fhr_bp,
                    r.fhr_bp,
                );
            }
            if r.frw != b.frw {
                out.push_i32(format!("FRW {}%->{}%", b.frw, r.frw), b.frw, r.frw);
            }
            if (r.fr, r.lr, r.cr, r.pr) != (b.fr, b.lr, b.cr, b.pr) {
                let sum_b = b.fr + b.lr + b.cr + b.pr;
                let sum_r = r.fr + r.lr + r.cr + r.pr;
                out.push_i32(
                    format!(
                        "{diff_name} Res F:{}/L:{}/C:{}/P:{} -> F:{}/L:{}/C:{}/P:{}",
                        b.fr, b.lr, b.cr, b.pr, r.fr, r.lr, r.cr, r.pr
                    ),
                    sum_b,
                    sum_r,
                );
            }
            if (r.life_bo - b.life_bo).abs() >= 5 {
                out.push_i32(
                    format!("Life {}->{}", b.life_bo, r.life_bo),
                    b.life_bo,
                    r.life_bo,
                );
            }
            if (r.mana_bo - b.mana_bo).abs() >= 10 {
                out.push_i32(
                    format!("Mana {}->{}", b.mana_bo, r.mana_bo),
                    b.mana_bo,
                    r.mana_bo,
                );
            }
            if out.deltas.is_empty() {
                out.deltas.push(format!(
                    "{}",
                    palette.paint(palette.muted, "Tiebreaker improvement")
                ));
            }
            (out.deltas.join(" | "), out.has_loss)
        }
        DeltaSummaryStyle::Socket => {
            if offense == "caster" && r.fcr_bp != b.fcr_bp {
                out.push_i32(
                    format!("FCR BP {}%->{}%", b.fcr_bp, r.fcr_bp),
                    b.fcr_bp,
                    r.fcr_bp,
                );
            }
            if r.fhr_bp != b.fhr_bp {
                out.push_i32(
                    format!("FHR BP {}%->{}%", b.fhr_bp, r.fhr_bp),
                    b.fhr_bp,
                    r.fhr_bp,
                );
            }
            if offense != "caster" && r.ias_bp != b.ias_bp {
                out.push_i32(
                    format!("IAS BP {}%->{}%", b.ias_bp, r.ias_bp),
                    b.ias_bp,
                    r.ias_bp,
                );
            }
            if (offense == "jab" || offense == "smite") && r.pdr_pct != b.pdr_pct {
                out.push_i32(
                    format!("PDR {}%->{}%", b.pdr_pct, r.pdr_pct),
                    b.pdr_pct,
                    r.pdr_pct,
                );
            }
            if offense == "smite" {
                let b_lt: i32 = b.items.iter().map(|it| it.stats.ctc_lifetap_pct).sum();
                let r_lt: i32 = r.items.iter().map(|it| it.stats.ctc_lifetap_pct).sum();
                if r_lt != b_lt {
                    out.push_i32(format!("LT {}%->{}%", b_lt, r_lt), b_lt, r_lt);
                }
            }
            if offense == "jab" {
                if r.life_leech != b.life_leech {
                    out.push_i32(
                        format!("LL {}%->{}%", b.life_leech, r.life_leech),
                        b.life_leech,
                        r.life_leech,
                    );
                } else if (r.leech_hps - b.leech_hps).abs() >= 1.0 {
                    out.push_f64(
                        format!("Leech {:.0}->{:.0} HP/s", b.leech_hps, r.leech_hps),
                        b.leech_hps,
                        r.leech_hps,
                    );
                }
                if (r.regen_hps - b.regen_hps).abs() >= 0.5 {
                    out.push_f64(
                        format!("Regen {:.0}->{:.0} HP/s", b.regen_hps, r.regen_hps),
                        b.regen_hps,
                        r.regen_hps,
                    );
                }
                if r.slow_target_pct != b.slow_target_pct {
                    out.push_i32(
                        format!("Slow {}%->{}%", b.slow_target_pct, r.slow_target_pct),
                        b.slow_target_pct,
                        r.slow_target_pct,
                    );
                }
            }
            if r.cbf != b.cbf {
                let (t, s) = if r.cbf {
                    ("CBF gained", DeltaSign::Positive)
                } else {
                    ("CBF lost", DeltaSign::Negative)
                };
                out.push(t, s);
            }
            let gained_flags = r.gear_flags & !b.gear_flags;
            let lost_flags = b.gear_flags & !r.gear_flags;
            for name in engine::gear_flag::format_mask(gained_flags) {
                out.push(&format!("{name} gained"), DeltaSign::Positive);
            }
            for name in engine::gear_flag::format_mask(lost_flags) {
                out.push(&format!("{name} lost"), DeltaSign::Negative);
            }
            if r.mf != b.mf {
                out.push_i32(format!("MF {}%->{}%", b.mf, r.mf), b.mf, r.mf);
            }
            let res_changes: Vec<String> = [
                ("F", b.fr, r.fr),
                ("L", b.lr, r.lr),
                ("C", b.cr, r.cr),
                ("P", b.pr, r.pr),
            ]
            .into_iter()
            .filter(|&(_, bv, rv)| bv != rv)
            .map(|(lbl, bv, rv)| {
                let s = sign_cmp(bv, rv);
                if s == DeltaSign::Negative {
                    out.has_loss = true;
                }
                let t = format!("{lbl}:{bv}->{rv}");
                format!("{}", palette.signed_delta(&t, s))
            })
            .collect();
            if !res_changes.is_empty() {
                out.deltas
                    .push(format!("{diff_name} Res {}", res_changes.join(" ")));
            }
            if r.life_bo != b.life_bo {
                out.push_i32(
                    format!("Life {}->{}", b.life_bo, r.life_bo),
                    b.life_bo,
                    r.life_bo,
                );
            }
            if r.defense != b.defense && (r.defense - b.defense).abs() >= 100 {
                out.push_i32(
                    format!("Def {}->{}", b.defense, r.defense),
                    b.defense,
                    r.defense,
                );
            }
            if out.deltas.is_empty() {
                let raw_res_b = b.fr_raw + b.lr_raw + b.cr_raw + b.pr_raw;
                let raw_res_r = r.fr_raw + r.lr_raw + r.cr_raw + r.pr_raw;
                if raw_res_r != raw_res_b {
                    out.push_i32(
                        format!("Overcap Res {:+}%", raw_res_r - raw_res_b),
                        raw_res_b,
                        raw_res_r,
                    );
                }
                if r.fhr != b.fhr {
                    out.push_i32(format!("FHR {}%->{}%", b.fhr, r.fhr), b.fhr, r.fhr);
                }
                if r.mana_bo != b.mana_bo {
                    out.push_i32(
                        format!("Mana {}->{}", b.mana_bo, r.mana_bo),
                        b.mana_bo,
                        r.mana_bo,
                    );
                }
                if r.defense != b.defense {
                    out.push_i32(
                        format!("Def {}->{}", b.defense, r.defense),
                        b.defense,
                        r.defense,
                    );
                }
            }
            if out.deltas.is_empty() {
                ("Tiebreak improvement".to_owned(), false)
            } else {
                (out.deltas.join(", "), out.has_loss)
            }
        }
    }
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

#[cfg(test)]
mod tests {
    use engine::ItemRarity;

    use super::*;

    fn mk_charm(name: &str, loc: &str, rarity: ItemRarity) -> CharmSpec {
        CharmSpec {
            name: name.to_owned(),
            loc: loc.to_owned(),
            size: 1,
            rarity,
            ..CharmSpec::default()
        }
    }

    #[test]
    fn charm_diff_plain_is_single_line_and_styled_groups_by_loc() {
        let c_rem = mk_charm("Azure Small Charm", "sork Inv", ItemRarity::Magic);
        let c_keep = mk_charm("Jade Small Charm", "sork Inv", ItemRarity::Magic);
        let c_add1 = mk_charm("Ruby Small Charm", "Stash Tab 5", ItemRarity::Magic);
        let c_add2 = mk_charm("Ruby Small Charm", "Stash Tab 5", ItemRarity::Magic);
        let c_add3 = mk_charm(
            "Gheed's Fortune (Grand Charm)",
            "smite Inv",
            ItemRarity::Unique,
        );
        let pool = vec![
            c_rem,
            c_keep.clone(),
            c_add1.clone(),
            c_add2.clone(),
            c_add3.clone(),
        ];
        let res_charms = vec![c_keep, c_add1, c_add2, c_add3];

        let mut plain = String::new();
        write_charm_diff_lines(
            &mut plain,
            &res_charms,
            &pool,
            Some("sork Inv"),
            &Palette::plain(),
            false,
        );
        assert!(!plain.contains('\x1b'));
        assert!(plain.contains("      - remove: Azure Small Charm\n"));
        assert!(plain.contains("      - keep  : Jade Small Charm\n"));
        assert!(plain.contains(
            "      - add   : Ruby Small Charm [Stash Tab 5], Ruby Small Charm [Stash Tab 5], Gheed's Fortune (Grand Charm) [smite Inv]\n"
        ));

        let mut styled = String::new();
        let pal = Palette::d2();
        write_charm_diff_lines(
            &mut styled,
            &res_charms,
            &pool,
            Some("sork Inv"),
            &pal,
            false,
        );
        assert!(styled.contains("- remove:"));
        assert!(styled.contains("= keep  :"));
        assert!(styled.contains("+ add   :"));
        assert!(styled.contains("2x "));
        assert!(styled.contains(&pal.loc_brackets("Stash Tab 5")));
        assert!(styled.contains(&pal.loc_brackets("smite Inv")));
        assert!(styled.contains(&format!("{}Gheed's Fortune{:#}", pal.unique, pal.unique)));
    }

    #[test]
    fn gear_list_styles_kept_and_swapped_items_distinctly() {
        let items = vec![
            engine::ItemSpec {
                slot: engine::Slot::Helm,
                name: "Coven (Tiara)".to_owned(),
                loc: "smite Equipped".to_owned(),
                rarity: ItemRarity::Normal,
                is_runeword: true,
                ..engine::ItemSpec::default()
            },
            engine::ItemSpec {
                slot: engine::Slot::Belt,
                name: "Goldwrap (Battle Belt)".to_owned(),
                loc: "mule_armor Stash".to_owned(),
                rarity: ItemRarity::Unique,
                ..engine::ItemSpec::default()
            },
        ];

        let mut plain = String::new();
        write_gear_lines(
            &mut plain,
            &items,
            Some("smite Inv"),
            &Palette::plain(),
            false,
        );
        assert!(!plain.contains('\x1b'));
        assert!(plain.contains("    - helm    : Coven (Tiara) (smite Equipped)\n"));
        assert!(plain.contains("    - belt    : Goldwrap (Battle Belt) (mule_armor Stash)\n"));

        let pal = Palette::d2();
        let mut styled = String::new();
        write_gear_lines(&mut styled, &items, Some("smite Inv"), &pal, false);
        assert!(styled.contains(&format!("{}", pal.paint(pal.muted, "= helm    :"))));
        assert!(styled.contains(&format!("{} (Tiara){:#}", pal.muted, pal.muted)));
        assert!(styled.contains(&pal.loc_parens("smite Equipped")));
        assert!(styled.contains(&format!("{}", pal.paint(pal.good, "+ belt    :"))));
        assert!(styled.contains(&format!("{}", pal.paint(pal.good, "(mule_armor Stash)"))));

        let mut no_primary = String::new();
        write_gear_lines(&mut no_primary, &items, None, &pal, false);
        assert!(no_primary.contains("    - helm    : "));
        assert!(no_primary.contains("    - belt    : "));
        assert!(no_primary.contains(&pal.loc_parens("smite Equipped")));
        assert!(no_primary.contains(&pal.loc_parens("mule_armor Stash")));
    }

    #[test]
    fn show_id_appends_guids_to_gear_and_charms() {
        let items = vec![
            engine::ItemSpec {
                slot: engine::Slot::Weapon,
                name: "Grief (Phase Blade)".to_owned(),
                loc: "smite Equipped".to_owned(),
                guid: 0x0A1B_2C3D,
                rarity: ItemRarity::Normal,
                is_runeword: true,
                ..engine::ItemSpec::default()
            },
            engine::ItemSpec {
                slot: engine::Slot::Belt,
                name: "Goldwrap".to_owned(),
                loc: String::new(),
                guid: 0,
                rarity: ItemRarity::Unique,
                ..engine::ItemSpec::default()
            },
        ];

        let mut gear_plain = String::new();
        write_gear_lines(
            &mut gear_plain,
            &items,
            Some("smite Inv"),
            &Palette::plain(),
            true,
        );
        assert!(
            gear_plain
                .contains("    - weapon  : Grief (Phase Blade) (smite Equipped) [0x0A1B2C3D]\n")
        );
        assert!(gear_plain.contains("    - belt    : Goldwrap\n"));

        let mut c1 = mk_charm("Ruby Small Charm", "Stash Tab 5", ItemRarity::Magic);
        c1.guid = 0x1111_2222;
        let mut c2 = mk_charm("Ruby Small Charm", "Stash Tab 5", ItemRarity::Magic);
        c2.guid = 0x3333_4444;
        let pool = vec![c1.clone(), c2.clone()];
        let res = vec![c1, c2];

        let mut charm_plain = String::new();
        write_charm_diff_lines(
            &mut charm_plain,
            &res,
            &pool,
            Some("sork Inv"),
            &Palette::plain(),
            true,
        );
        assert!(charm_plain.contains("Ruby Small Charm [0x11112222] [Stash Tab 5]"));
        assert!(charm_plain.contains("Ruby Small Charm [0x33334444] [Stash Tab 5]"));

        let mut charm_styled = String::new();
        write_charm_diff_lines(
            &mut charm_styled,
            &res,
            &pool,
            Some("sork Inv"),
            &Palette::d2(),
            true,
        );
        assert!(!charm_styled.contains("2x "));
        assert!(charm_styled.contains("[0x11112222]"));
        assert!(charm_styled.contains("[0x33334444]"));
    }

    #[test]
    fn physical_ehp_clamps_pdr_at_50_and_handles_zero() {
        assert_eq!(physical_ehp(2000, 0), 2000);
        assert_eq!(physical_ehp(2018, 10), 2242);
        assert_eq!(physical_ehp(2181, 18), 2660);
        assert_eq!(physical_ehp(1800, 50), 3600);
        // Capped at D2R's 50% hard cap.
        assert_eq!(physical_ehp(1800, 75), 3600);
    }
}
