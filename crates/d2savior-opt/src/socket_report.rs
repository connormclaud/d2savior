//! Socket Quest report models and human-readable text formatting.

use std::collections::HashMap;

use d2savior_core::constants::Difficulty;
use engine::{BuildResult, TargetType};

use crate::palette::Palette;
use crate::socket_candidates::{SocketQuestStatus, SocketableKind, THEORETICAL_CHAR_LEVEL};
use crate::socket_variants::{SocketActionPart, SocketCandidateVariant, SocketVariantKind};

/// Evaluated socket-quest candidate for one preset.
#[derive(Debug, Clone)]
pub struct SocketUpgradeResult {
    pub variant: SocketCandidateVariant,
    pub baseline: Option<BuildResult>,
    pub result: BuildResult,
    pub unlocked_feasibility: bool,
    pub score_key: [i64; 11],
    pub extra_key: [i64; 9],
}

/// Socket quest evaluation results for a single build preset.
#[derive(Debug, Clone)]
pub struct PresetSocketReport {
    pub title: String,
    pub mode: String,
    pub offense: String,
    pub target_type: TargetType,
    pub has_aura: bool,
    pub diff_name: String,
    pub baseline: Option<BuildResult>,
    pub candidates: Vec<SocketUpgradeResult>,
}

/// Full socket quest optimization report across all evaluated presets.
#[derive(Debug, Clone)]
pub struct SocketQuestReport {
    pub char_name: String,
    pub char_class_name: String,
    pub char_level: i32,
    pub diff_name: String,
    pub quest_status: [(Difficulty, SocketQuestStatus); 3],
    pub other_unclaimed: Vec<(String, Difficulty)>,
    pub owned_rune_types: usize,
    pub owned_gem_types: usize,
    pub owned_jewel_count: usize,
    pub theoretical: bool,
    pub eligible_item_count: usize,
    pub presets: Vec<PresetSocketReport>,
    pub no_quest: bool,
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
    if offense == "jab" && res.regen_hps > 0.0 {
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

fn format_delta_summary(cand: &SocketUpgradeResult, diff_name: &str, offense: &str) -> String {
    let Some(b) = &cand.baseline else {
        return "Unlocks feasible build!".to_owned();
    };
    if cand.unlocked_feasibility {
        return "Unlocks feasible build!".to_owned();
    }
    let r = &cand.result;
    let mut deltas: Vec<String> = Vec::new();
    if r.skills != b.skills {
        deltas.push(format!("Skills {:+}->{:+}", b.skills, r.skills));
    }
    if r.dps > 0.0 && (r.dps - b.dps).abs() >= 1.0 {
        deltas.push(format!("DPS {:.0}->{:.0}", b.dps, r.dps));
    }
    if offense == "caster" && r.fcr_bp != b.fcr_bp {
        deltas.push(format!("FCR BP {}%->{}%", b.fcr_bp, r.fcr_bp));
    }
    if r.fhr_bp != b.fhr_bp {
        deltas.push(format!("FHR BP {}%->{}%", b.fhr_bp, r.fhr_bp));
    }
    if offense != "caster" && r.ias_bp != b.ias_bp {
        deltas.push(format!("IAS BP {}%->{}%", b.ias_bp, r.ias_bp));
    }
    if offense == "jab" {
        if r.pdr_pct != b.pdr_pct {
            deltas.push(format!("PDR {}%->{}%", b.pdr_pct, r.pdr_pct));
        }
        if r.life_leech != b.life_leech {
            deltas.push(format!("LL {}%->{}%", b.life_leech, r.life_leech));
        } else if (r.leech_hps - b.leech_hps).abs() >= 1.0 {
            deltas.push(format!("Leech {:.0}->{:.0} HP/s", b.leech_hps, r.leech_hps));
        }
        if (r.regen_hps - b.regen_hps).abs() >= 0.5 {
            deltas.push(format!("Regen {:.0}->{:.0} HP/s", b.regen_hps, r.regen_hps));
        }
        if r.slow_target_pct != b.slow_target_pct {
            deltas.push(format!(
                "Slow {}%->{}%",
                b.slow_target_pct, r.slow_target_pct
            ));
        }
    }
    if r.cbf != b.cbf {
        deltas.push(if r.cbf { "CBF gained" } else { "CBF lost" }.to_owned());
    }
    let gained_flags = r.gear_flags & !b.gear_flags;
    let lost_flags = b.gear_flags & !r.gear_flags;
    for name in engine::gear_flag::format_mask(gained_flags) {
        deltas.push(format!("{name} gained"));
    }
    for name in engine::gear_flag::format_mask(lost_flags) {
        deltas.push(format!("{name} lost"));
    }
    if r.mf != b.mf {
        deltas.push(format!("MF {}%->{}%", b.mf, r.mf));
    }
    let res_changes: Vec<String> = [
        ("F", b.fr, r.fr),
        ("L", b.lr, r.lr),
        ("C", b.cr, r.cr),
        ("P", b.pr, r.pr),
    ]
    .into_iter()
    .filter(|&(_, bv, rv)| bv != rv)
    .map(|(lbl, bv, rv)| format!("{lbl}:{bv}->{rv}"))
    .collect();
    if !res_changes.is_empty() {
        deltas.push(format!("{diff_name} Res {}", res_changes.join(" ")));
    }
    if r.life_bo != b.life_bo {
        deltas.push(format!("Life {}->{}", b.life_bo, r.life_bo));
    }
    if deltas.is_empty() {
        let raw_res_b = b.fr_raw + b.lr_raw + b.cr_raw + b.pr_raw;
        let raw_res_r = r.fr_raw + r.lr_raw + r.cr_raw + r.pr_raw;
        if raw_res_r != raw_res_b {
            deltas.push(format!("Overcap Res {:+}%", raw_res_r - raw_res_b));
        }
        if r.fhr != b.fhr {
            deltas.push(format!("FHR {}%->{}%", b.fhr, r.fhr));
        }
        if r.mana_bo != b.mana_bo {
            deltas.push(format!("Mana {}->{}", b.mana_bo, r.mana_bo));
        }
    }
    if deltas.is_empty() {
        "Tiebreak improvement".to_owned()
    } else {
        deltas.join(", ")
    }
}

fn format_gear_diff_note(cand: &SocketUpgradeResult) -> Option<String> {
    let baseline = cand.baseline.as_ref()?;
    let b_map: HashMap<&str, &str> = baseline
        .items
        .iter()
        .map(|it| (it.slot.as_str(), it.name.as_str()))
        .collect();
    if !cand
        .result
        .items
        .iter()
        .any(|it| it.slot.as_str() == cand.variant.slot)
    {
        return None;
    }

    let mut swaps: Vec<String> = Vec::new();
    for it in &cand.result.items {
        if it.slot == engine::Slot::Ring {
            continue;
        }
        let is_target = it.name == cand.variant.spec.name && it.loc == cand.variant.spec.loc;
        if is_target {
            if it.slot == engine::Slot::Weapon2h && !b_map.contains_key("weapon2h") {
                let replaced: Vec<&str> = ["weapon", "shield"]
                    .into_iter()
                    .filter_map(|s| b_map.get(s).copied())
                    .collect();
                let prev_desc = if replaced.is_empty() {
                    "(empty)".to_owned()
                } else {
                    replaced.join(" + ")
                };
                swaps.push(format!("weapon2h: replaces {prev_desc}"));
            } else {
                let prev_name = b_map.get(it.slot.as_str()).copied().unwrap_or("(empty)");
                if prev_name != cand.variant.item_name {
                    swaps.push(format!("{}: replaces {prev_name}", it.slot));
                }
            }
            continue;
        }
        let prev_name = b_map.get(it.slot.as_str()).copied();
        if prev_name != Some(it.name.as_str()) {
            swaps.push(format!(
                "{}: {} -> {}",
                it.slot,
                prev_name.unwrap_or("(empty)"),
                it.name
            ));
        }
    }

    if swaps.is_empty() {
        None
    } else {
        Some(format!("Gear changes: {}", swaps.join("; ")))
    }
}

fn format_socket_tag(v: &SocketCandidateVariant, no_quest: bool) -> String {
    let (min_s, max_s) = v.sockets_range;
    if no_quest {
        if v.total_sockets > min_s {
            return format!("{min_s}/{} open", v.total_sockets);
        }
        return if min_s == 1 {
            "1 open socket".to_owned()
        } else {
            format!("{min_s} open sockets")
        };
    }
    if min_s == 1 && max_s == 1 {
        return "1 socket".to_owned();
    }
    if min_s != max_s {
        return format!("Magic: {min_s}-{max_s} sockets");
    }
    format!("{max_s} sockets")
}

fn format_socket_action(v: &SocketCandidateVariant, palette: &Palette) -> String {
    if !palette.enabled || v.action_parts.is_empty() {
        return v.action_label.clone();
    }
    let parts: Vec<String> = v
        .action_parts
        .iter()
        .map(|part| match part {
            SocketActionPart::Runeword { name, runes } => {
                format!(
                    "{} {}",
                    palette.paint(palette.runeword, name),
                    palette.paint(palette.muted, &format!("({runes})"))
                )
            }
            SocketActionPart::Socketable {
                qty,
                label,
                loc,
                kind,
            } => {
                let prefix = if *qty > 1 {
                    format!("{qty}x ")
                } else {
                    String::new()
                };
                let styled_lbl = match kind {
                    SocketableKind::Rune => format!("{}", palette.paint(palette.rune, label)),
                    SocketableKind::Gem => label.clone(),
                    SocketableKind::Jewel(rarity) => {
                        let style = palette.rarity_style(*rarity, false);
                        label.find(" (").map_or_else(
                            || format!("{}", palette.paint(style, label)),
                            |idx| {
                                format!(
                                    "{}{}",
                                    palette.paint(style, &label[..idx]),
                                    palette.paint(palette.muted, &label[idx..])
                                )
                            },
                        )
                    }
                };
                if loc.is_empty() {
                    format!("{prefix}{styled_lbl}")
                } else {
                    format!("{prefix}{styled_lbl} {}", palette.loc_brackets(loc))
                }
            }
        })
        .collect();
    parts.join(" + ")
}

fn format_target_item_name(v: &SocketCandidateVariant, palette: &Palette) -> String {
    let rarity = if v.kind == SocketVariantKind::Runeword {
        engine::ItemRarity::Normal
    } else {
        v.spec.rarity
    };
    let is_runeword = v.kind != SocketVariantKind::Runeword && v.spec.is_runeword;
    palette.item_name(&v.item_name, rarity, is_runeword, v.spec.is_ethereal)
}

/// Format a [`SocketQuestReport`] into a concise, actionable human-readable report.
#[must_use]
pub fn format_socket_report(report: &SocketQuestReport) -> String {
    format_socket_report_styled(report, &Palette::plain())
}

/// Format a [`SocketQuestReport`] with optional ANSI styling from `palette`.
#[must_use]
pub fn format_socket_report_styled(report: &SocketQuestReport, palette: &Palette) -> String {
    let header_title = if report.no_quest {
        "Socket Filler Optimizer"
    } else {
        "Socket Quest Optimizer"
    };
    let banner = format!(
        "=== {header_title}: {} ({} lvl {}, {}) ===",
        report.char_name, report.char_class_name, report.char_level, report.diff_name
    );
    let mut lines: Vec<String> = vec![format!("{}", palette.paint(palette.header, &banner))];

    if !report.no_quest {
        let quest_parts: Vec<String> = report
            .quest_status
            .iter()
            .map(|(d, s)| {
                let s_txt = s.to_string();
                let st = match s {
                    SocketQuestStatus::Unclaimed => palette.good,
                    SocketQuestStatus::Locked | SocketQuestStatus::Used => palette.muted,
                };
                format!("{d}: {}", palette.paint(st, &s_txt))
            })
            .collect();
        lines.push(format!(
            "Socket Quests ({}): {}",
            report.char_name,
            quest_parts.join(" | ")
        ));
        if !report.other_unclaimed.is_empty() {
            let other_str: Vec<String> = report
                .other_unclaimed
                .iter()
                .map(|(name, diff)| format!("{name} ({diff})"))
                .collect();
            lines.push(format!(
                "Other unclaimed Socket Quests: {}",
                other_str.join(", ")
            ));
        }
    }

    let mode_tag = if report.theoretical {
        let th_lvl = if report.char_class_name.starts_with("Act 2 Mercenary") {
            98
        } else {
            THEORETICAL_CHAR_LEVEL
        };
        format!("owned + theoretical, lvl {th_lvl} unbound Str/Dex")
    } else {
        "owned only".to_owned()
    };
    lines.push(format!(
        "Socketables ({mode_tag}): {} runes, {} gem types, {} jewels | Eligible items: {}",
        report.owned_rune_types,
        report.owned_gem_types,
        report.owned_jewel_count,
        report.eligible_item_count
    ));

    for p in &report.presets {
        lines.push(String::new());
        let preset_head = format!("--- {} ---", p.title);
        lines.push(format!(
            "{}",
            palette.paint(palette.option_header, &preset_head)
        ));
        match &p.baseline {
            None => lines.push("Baseline: No loadout found matching all constraints.".to_owned()),
            Some(base) => lines.push(format!(
                "Baseline: {}",
                format_build_brief(base, &p.diff_name, &p.offense, p.target_type, palette)
            )),
        }
        if p.candidates.is_empty() {
            let empty_msg = if report.no_quest {
                "  No open-socket fill improves this build."
            } else {
                "  No socket quest candidate improves this build."
            };
            lines.push(format!("{}", palette.paint(palette.muted, empty_msg)));
            continue;
        }

        for (idx, cand) in p.candidates.iter().enumerate() {
            let v = &cand.variant;
            let sock_tag = format_socket_tag(v, report.no_quest);
            let arrow = match v.kind {
                SocketVariantKind::Runeword => "->",
                SocketVariantKind::Socket => "+",
            };
            let missing_note = if let Some(cube_note) = &v.cube_note
                && !cube_note.is_empty()
            {
                let txt = format!("[cube: {cube_note}]");
                format!(" {}", palette.paint(palette.muted, &txt))
            } else if !v.missing_runes.is_empty() {
                let txt = format!("[need: {}]", v.missing_runes.join(", "));
                format!(" {}", palette.paint(palette.warn, &txt))
            } else if !v.owned {
                format!(" {}", palette.paint(palette.warn, "[theoretical]"))
            } else {
                String::new()
            };
            let rank = format!("#{}", idx + 1);
            lines.push(format!(
                "  {} {} {} {} {arrow} {}{missing_note}",
                palette.paint(palette.option_header, &rank),
                format_target_item_name(v, palette),
                palette.loc_brackets(&v.item_loc),
                palette.paint(palette.muted, &format!("({}, {sock_tag})", v.slot)),
                format_socket_action(v, palette)
            ));
            let delta_str = format_delta_summary(cand, &p.diff_name, &p.offense);
            let delta_styled = if cand.unlocked_feasibility || cand.baseline.is_none() {
                format!("{}", palette.paint(palette.good, &delta_str))
            } else {
                delta_str
            };
            lines.push(format!(
                "     {}  : {delta_styled}",
                palette.paint(palette.good, "Gain")
            ));
            lines.push(format!(
                "     Result: {}",
                format_build_brief(
                    &cand.result,
                    &p.diff_name,
                    &p.offense,
                    p.target_type,
                    palette
                )
            ));
            if let Some(diff_note) = format_gear_diff_note(cand) {
                lines.push(format!("     {}", palette.paint(palette.muted, &diff_note)));
            }
        }
    }

    if report.presets.len() > 1 {
        let mut target_stats: HashMap<(&str, &str, &str), (usize, usize, &SocketCandidateVariant)> =
            HashMap::new();
        for p in &report.presets {
            for (idx, cand) in p.candidates.iter().enumerate() {
                let rank = idx + 1;
                let v = &cand.variant;
                let key = (v.item_name.as_str(), v.item_loc.as_str(), v.slot);
                target_stats
                    .entry(key)
                    .and_modify(|(count, best_rank, best_var)| {
                        *count += 1;
                        if rank < *best_rank {
                            *best_rank = rank;
                            *best_var = v;
                        }
                    })
                    .or_insert((1, rank, v));
            }
        }
        if !target_stats.is_empty() {
            lines.push(String::new());
            let summary_title = if report.no_quest {
                "=== Overall Best Open-Socket Targets ==="
            } else {
                "=== Overall Best Socket Quest Targets ==="
            };
            lines.push(format!("{}", palette.paint(palette.header, summary_title)));
            type TargetKey<'a> = (&'a str, &'a str, &'a str);
            type TargetStats<'a> = (usize, usize, &'a SocketCandidateVariant);
            let mut ranked_targets: Vec<(TargetKey<'_>, TargetStats<'_>)> =
                target_stats.into_iter().collect();
            ranked_targets.sort_by(|a, b| {
                b.1.0
                    .cmp(&a.1.0)
                    .then_with(|| a.1.1.cmp(&b.1.1))
                    .then_with(|| a.0.cmp(&b.0))
            });
            let top_k = report
                .presets
                .iter()
                .map(|p| p.candidates.len())
                .max()
                .unwrap_or(0);
            for ((_item_name, item_loc, slot), (count, best_rank, best_var)) in
                ranked_targets.into_iter().take(5)
            {
                lines.push(format!(
                    "  - {} {} ({slot}): top-{top_k} in {count}/{} presets (best #{best_rank} with {})",
                    format_target_item_name(best_var, palette),
                    palette.loc_brackets(item_loc),
                    report.presets.len(),
                    format_socket_action(best_var, palette)
                ));
            }
        }
    }

    lines.join("\n")
}
