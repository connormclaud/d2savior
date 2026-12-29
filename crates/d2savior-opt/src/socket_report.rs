//! Socket Quest report models and human-readable text formatting.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use d2savior_core::constants::Difficulty;
use engine::{BuildResult, TargetType};

use crate::common::{OptClass, ReportClass};
use crate::palette::{DeltaSign, Palette};
use crate::report::format_build_brief;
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
    pub char_level: i32,
    pub ele_res_penalty: i32,
    pub uber_mc_boss: crate::uber_mc::UberMcBoss,
    pub baseline: Option<BuildResult>,
    pub candidates: Vec<SocketUpgradeResult>,
}

/// Full socket quest optimization report across all evaluated presets.
#[derive(Debug, Clone)]
pub struct SocketQuestReport {
    pub char_name: String,
    pub char_class: ReportClass,
    pub char_level: i32,
    pub diff_name: String,
    pub quest_status: [(Difficulty, SocketQuestStatus); 3],
    pub other_unclaimed: Vec<(String, Difficulty)>,
    pub owned_rune_types: usize,
    pub owned_gem_types: usize,
    pub owned_jewel_count: usize,
    pub theoretical: bool,
    pub theoretical_base_count: usize,
    pub theoretical_unique_count: usize,
    pub eligible_item_count: usize,
    pub presets: Vec<PresetSocketReport>,
    pub no_quest: bool,
}

fn push_delta(
    deltas: &mut Vec<String>,
    has_loss: &mut bool,
    palette: &Palette,
    text: &str,
    sign: DeltaSign,
) {
    if sign == DeltaSign::Negative {
        *has_loss = true;
    }
    deltas.push(format!("{}", palette.signed_delta(text, sign)));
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

fn format_delta_summary(
    cand: &SocketUpgradeResult,
    diff_name: &str,
    offense: &str,
    palette: &Palette,
) -> (String, bool) {
    let Some(b) = &cand.baseline else {
        return ("Unlocks feasible build!".to_owned(), false);
    };
    if cand.unlocked_feasibility {
        return ("Unlocks feasible build!".to_owned(), false);
    }
    let r = &cand.result;
    let mut deltas: Vec<String> = Vec::new();
    let mut has_loss = false;
    if r.skills != b.skills {
        let t = format!("Skills {:+}->{:+}", b.skills, r.skills);
        push_delta(
            &mut deltas,
            &mut has_loss,
            palette,
            &t,
            sign_cmp(b.skills, r.skills),
        );
    }
    if r.dps > 0.0 && (r.dps - b.dps).abs() >= 1.0 {
        let t = format!("DPS {:.0}->{:.0}", b.dps, r.dps);
        push_delta(
            &mut deltas,
            &mut has_loss,
            palette,
            &t,
            sign_cmp_f64(b.dps, r.dps),
        );
    }
    if offense == "caster" && r.fcr_bp != b.fcr_bp {
        let t = format!("FCR BP {}%->{}%", b.fcr_bp, r.fcr_bp);
        push_delta(
            &mut deltas,
            &mut has_loss,
            palette,
            &t,
            sign_cmp(b.fcr_bp, r.fcr_bp),
        );
    }
    if r.fhr_bp != b.fhr_bp {
        let t = format!("FHR BP {}%->{}%", b.fhr_bp, r.fhr_bp);
        push_delta(
            &mut deltas,
            &mut has_loss,
            palette,
            &t,
            sign_cmp(b.fhr_bp, r.fhr_bp),
        );
    }
    if offense != "caster" && r.ias_bp != b.ias_bp {
        let t = format!("IAS BP {}%->{}%", b.ias_bp, r.ias_bp);
        push_delta(
            &mut deltas,
            &mut has_loss,
            palette,
            &t,
            sign_cmp(b.ias_bp, r.ias_bp),
        );
    }
    if (offense == "jab" || offense == "smite") && r.pdr_pct != b.pdr_pct {
        let t = format!("PDR {}%->{}%", b.pdr_pct, r.pdr_pct);
        push_delta(
            &mut deltas,
            &mut has_loss,
            palette,
            &t,
            sign_cmp(b.pdr_pct, r.pdr_pct),
        );
    }
    if offense == "smite" {
        let b_lt: i32 = b.items.iter().map(|it| it.stats.ctc_lifetap_pct).sum();
        let r_lt: i32 = r.items.iter().map(|it| it.stats.ctc_lifetap_pct).sum();
        if r_lt != b_lt {
            let t = format!("LT {}%->{}%", b_lt, r_lt);
            push_delta(
                &mut deltas,
                &mut has_loss,
                palette,
                &t,
                sign_cmp(b_lt, r_lt),
            );
        }
    }
    if offense == "jab" {
        if r.life_leech != b.life_leech {
            let t = format!("LL {}%->{}%", b.life_leech, r.life_leech);
            push_delta(
                &mut deltas,
                &mut has_loss,
                palette,
                &t,
                sign_cmp(b.life_leech, r.life_leech),
            );
        } else if (r.leech_hps - b.leech_hps).abs() >= 1.0 {
            let t = format!("Leech {:.0}->{:.0} HP/s", b.leech_hps, r.leech_hps);
            push_delta(
                &mut deltas,
                &mut has_loss,
                palette,
                &t,
                sign_cmp_f64(b.leech_hps, r.leech_hps),
            );
        }
        if (r.regen_hps - b.regen_hps).abs() >= 0.5 {
            let t = format!("Regen {:.0}->{:.0} HP/s", b.regen_hps, r.regen_hps);
            push_delta(
                &mut deltas,
                &mut has_loss,
                palette,
                &t,
                sign_cmp_f64(b.regen_hps, r.regen_hps),
            );
        }
        if r.slow_target_pct != b.slow_target_pct {
            let t = format!("Slow {}%->{}%", b.slow_target_pct, r.slow_target_pct);
            push_delta(
                &mut deltas,
                &mut has_loss,
                palette,
                &t,
                sign_cmp(b.slow_target_pct, r.slow_target_pct),
            );
        }
    }
    if r.cbf != b.cbf {
        let (t, s) = if r.cbf {
            ("CBF gained", DeltaSign::Positive)
        } else {
            ("CBF lost", DeltaSign::Negative)
        };
        push_delta(&mut deltas, &mut has_loss, palette, t, s);
    }
    let gained_flags = r.gear_flags & !b.gear_flags;
    let lost_flags = b.gear_flags & !r.gear_flags;
    for name in engine::gear_flag::format_mask(gained_flags) {
        let t = format!("{name} gained");
        push_delta(&mut deltas, &mut has_loss, palette, &t, DeltaSign::Positive);
    }
    for name in engine::gear_flag::format_mask(lost_flags) {
        let t = format!("{name} lost");
        push_delta(&mut deltas, &mut has_loss, palette, &t, DeltaSign::Negative);
    }
    if r.mf != b.mf {
        let t = format!("MF {}%->{}%", b.mf, r.mf);
        push_delta(
            &mut deltas,
            &mut has_loss,
            palette,
            &t,
            sign_cmp(b.mf, r.mf),
        );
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
            has_loss = true;
        }
        let t = format!("{lbl}:{bv}->{rv}");
        format!("{}", palette.signed_delta(&t, s))
    })
    .collect();
    if !res_changes.is_empty() {
        deltas.push(format!("{diff_name} Res {}", res_changes.join(" ")));
    }
    if r.life_bo != b.life_bo {
        let t = format!("Life {}->{}", b.life_bo, r.life_bo);
        push_delta(
            &mut deltas,
            &mut has_loss,
            palette,
            &t,
            sign_cmp(b.life_bo, r.life_bo),
        );
    }
    if r.defense != b.defense && (r.defense - b.defense).abs() >= 100 {
        let t = format!("Def {}->{}", b.defense, r.defense);
        push_delta(
            &mut deltas,
            &mut has_loss,
            palette,
            &t,
            sign_cmp(b.defense, r.defense),
        );
    }
    if deltas.is_empty() {
        let raw_res_b = b.fr_raw + b.lr_raw + b.cr_raw + b.pr_raw;
        let raw_res_r = r.fr_raw + r.lr_raw + r.cr_raw + r.pr_raw;
        if raw_res_r != raw_res_b {
            let t = format!("Overcap Res {:+}%", raw_res_r - raw_res_b);
            push_delta(
                &mut deltas,
                &mut has_loss,
                palette,
                &t,
                sign_cmp(raw_res_b, raw_res_r),
            );
        }
        if r.fhr != b.fhr {
            let t = format!("FHR {}%->{}%", b.fhr, r.fhr);
            push_delta(
                &mut deltas,
                &mut has_loss,
                palette,
                &t,
                sign_cmp(b.fhr, r.fhr),
            );
        }
        if r.mana_bo != b.mana_bo {
            let t = format!("Mana {}->{}", b.mana_bo, r.mana_bo);
            push_delta(
                &mut deltas,
                &mut has_loss,
                palette,
                &t,
                sign_cmp(b.mana_bo, r.mana_bo),
            );
        }
        if r.defense != b.defense {
            let t = format!("Def {}->{}", b.defense, r.defense);
            push_delta(
                &mut deltas,
                &mut has_loss,
                palette,
                &t,
                sign_cmp(b.defense, r.defense),
            );
        }
    }
    if deltas.is_empty() {
        ("Tiebreak improvement".to_owned(), false)
    } else {
        (deltas.join(", "), has_loss)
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
                if prev_name != target_item_display_name(&cand.variant) {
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

fn target_item_display_name(v: &SocketCandidateVariant) -> Cow<'_, str> {
    if v.spec.is_ethereal && !v.item_name.ends_with(" (eth)") {
        Cow::Owned(format!("{} (eth)", v.item_name))
    } else {
        Cow::Borrowed(v.item_name.as_str())
    }
}

fn format_target_item_name(v: &SocketCandidateVariant, palette: &Palette) -> String {
    let rarity = if v.kind == SocketVariantKind::Runeword {
        engine::ItemRarity::Normal
    } else {
        v.spec.rarity
    };
    let is_runeword = v.kind != SocketVariantKind::Runeword && v.spec.is_runeword;
    let display_name = target_item_display_name(v);
    palette.item_name(&display_name, rarity, is_runeword, v.spec.is_ethereal)
}

/// Format a [`SocketQuestReport`] into a concise, actionable human-readable report.
#[must_use]
pub fn format_socket_report(report: &SocketQuestReport) -> String {
    format_socket_report_styled(report, &Palette::plain())
}

/// Format a [`SocketQuestReport`] with optional ANSI styling from `palette`.
#[must_use]
pub fn format_socket_report_styled(report: &SocketQuestReport, palette: &Palette) -> String {
    format_socket_report_with_options(report, palette, false, 0)
}

/// Format a [`SocketQuestReport`] with optional ANSI styling, item GUIDs, and Uber MC trials.
#[must_use]
pub fn format_socket_report_with_options(
    report: &SocketQuestReport,
    palette: &Palette,
    show_id: bool,
    monte_carlo_trials: usize,
) -> String {
    let header_title = if report.no_quest {
        "Socket Filler Optimizer"
    } else {
        "Socket Quest Optimizer"
    };
    let banner = format!(
        "=== {header_title}: {} ({} lvl {}, {}) ===",
        report.char_name, report.char_class, report.char_level, report.diff_name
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
        let th_lvl = if report.char_class.is_merc() {
            98
        } else {
            THEORETICAL_CHAR_LEVEL
        };
        format!("owned + theoretical, lvl {th_lvl} unbound Str/Dex")
    } else {
        "owned only".to_owned()
    };
    let mut synth_parts: Vec<String> = Vec::new();
    if report.theoretical_base_count > 0 {
        synth_parts.push(format!(
            "{} theoretical bases",
            report.theoretical_base_count
        ));
    }
    if report.theoretical_unique_count > 0 {
        synth_parts.push(format!(
            "{} theoretical uniques",
            report.theoretical_unique_count
        ));
    }
    let bases_suffix = if synth_parts.is_empty() {
        String::new()
    } else {
        format!(" (+ {})", synth_parts.join(", "))
    };
    lines.push(format!(
        "Socketables ({mode_tag}): {} runes, {} gem types, {} jewels | Eligible items: {}{bases_suffix}",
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
        let run_mc =
            monte_carlo_trials > 0 && report.char_class == ReportClass::Player(OptClass::Paladin);
        let extra_conv_pen = match p.uber_mc_boss {
            crate::uber_mc::UberMcBoss::Mephisto => (-125 - p.ele_res_penalty).min(0),
            crate::uber_mc::UberMcBoss::Lilith => 0,
        };
        let push_mc_lines = |lines: &mut Vec<String>, res: &BuildResult, indent: &str| {
            if run_mc && (res.raw_dps > 0.0 || res.dps > 0.0) {
                let mc_inp = crate::uber_mc::UberMcInput::from_build_result(
                    res,
                    p.char_level,
                    extra_conv_pen,
                );
                let mc_rep =
                    crate::uber_mc::simulate_uber_boss(p.uber_mc_boss, &mc_inp, monte_carlo_trials);
                for mc_line in crate::uber_mc::format_uber_mc_report(&mc_rep, palette).lines() {
                    lines.push(format!("{indent}{mc_line}"));
                }
            }
        };
        match &p.baseline {
            None => lines.push("Baseline: No loadout found matching all constraints.".to_owned()),
            Some(base) => {
                lines.push(format!(
                    "Baseline: {}",
                    format_build_brief(
                        base,
                        &p.diff_name,
                        &p.offense,
                        p.target_type,
                        true,
                        palette
                    )
                ));
                push_mc_lines(&mut lines, base, "");
            }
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
            let missing_note = if let Some(cube_note) = &v.cube_note
                && !cube_note.is_empty()
            {
                let txt = format!("[cube: {cube_note}]");
                format!(" {}", palette.paint(palette.muted, &txt))
            } else if !v.missing_runes.is_empty() {
                let txt = format!("[need: {}]", v.missing_runes.join(", "));
                format!(" {}", palette.paint(palette.warn, &txt))
            } else if !v.owned {
                let tag = if v.item_loc.starts_with("Theoretical Unique") {
                    "[theoretical unique]"
                } else if v.item_loc.starts_with("Theoretical") {
                    "[theoretical base]"
                } else {
                    "[theoretical]"
                };
                format!(" {}", palette.paint(palette.warn, tag))
            } else {
                String::new()
            };
            let rank = format!("#{}", idx + 1);
            let id_suffix = if show_id && v.spec.guid != 0 {
                let tag = format!("[{}]", crate::common::format_item_id(v.spec.guid));
                format!(" {}", palette.paint(palette.muted, &tag))
            } else {
                String::new()
            };
            if v.kind == SocketVariantKind::Standalone {
                lines.push(format!(
                    "  {} {} {}{id_suffix} {}",
                    palette.paint(palette.option_header, &rank),
                    format_target_item_name(v, palette),
                    palette.loc_brackets(&v.item_loc),
                    palette.paint(palette.muted, &format!("({})", v.slot)),
                ));
            } else {
                let sock_tag = format_socket_tag(v, report.no_quest);
                let arrow = match v.kind {
                    SocketVariantKind::Runeword => "->",
                    SocketVariantKind::Socket | SocketVariantKind::Standalone => "+",
                };
                lines.push(format!(
                    "  {} {} {}{id_suffix} {} {arrow} {}{missing_note}",
                    palette.paint(palette.option_header, &rank),
                    format_target_item_name(v, palette),
                    palette.loc_brackets(&v.item_loc),
                    palette.paint(palette.muted, &format!("({}, {sock_tag})", v.slot)),
                    format_socket_action(v, palette)
                ));
            }
            let (delta_str, has_loss) =
                format_delta_summary(cand, &p.diff_name, &p.offense, palette);
            let delta_styled = if cand.unlocked_feasibility || cand.baseline.is_none() {
                format!("{}", palette.paint(palette.good, &delta_str))
            } else {
                delta_str
            };
            let gain_style = if has_loss { palette.warn } else { palette.good };
            lines.push(format!(
                "     {}  : {delta_styled}",
                palette.paint(gain_style, "Gain")
            ));
            lines.push(format!(
                "     Result: {}",
                format_build_brief(
                    &cand.result,
                    &p.diff_name,
                    &p.offense,
                    p.target_type,
                    true,
                    palette
                )
            ));
            if let Some(diff_note) = format_gear_diff_note(cand) {
                lines.push(format!("     {}", palette.paint(palette.muted, &diff_note)));
            }
            push_mc_lines(&mut lines, &cand.result, "   ");
        }
    }

    if report.presets.len() > 1 {
        type TargetKey<'a> = (&'a str, &'a str, &'a str, bool);
        type TargetStats<'a> = (usize, usize, &'a SocketCandidateVariant);
        let mut target_stats: HashMap<TargetKey<'_>, TargetStats<'_>> = HashMap::new();
        for p in &report.presets {
            let mut seen_in_preset: HashSet<TargetKey<'_>> = HashSet::new();
            for (idx, cand) in p.candidates.iter().enumerate() {
                let rank = idx + 1;
                let v = &cand.variant;
                let key = (
                    v.item_name.as_str(),
                    v.item_loc.as_str(),
                    v.slot,
                    v.spec.is_ethereal,
                );
                if !seen_in_preset.insert(key) {
                    continue;
                }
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
            for ((_item_name, item_loc, slot, _is_eth), (count, best_rank, best_var)) in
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

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_variant(
        item_name: &str,
        kind: SocketVariantKind,
        action_label: &str,
    ) -> SocketCandidateVariant {
        SocketCandidateVariant {
            item_name: item_name.to_owned(),
            item_loc: "Stash Tab 1".to_owned(),
            slot: "shield",
            kind,
            action_label: action_label.to_owned(),
            action_parts: Vec::new(),
            sockets_range: (4, 4),
            owned: false,
            missing_runes: Vec::new(),
            cube_note: None,
            spec: engine::ItemSpec::default(),
            total_sockets: 4,
        }
    }

    fn dummy_upgrade(variant: SocketCandidateVariant) -> SocketUpgradeResult {
        SocketUpgradeResult {
            variant,
            baseline: None,
            result: BuildResult {
                skills: 0,
                primary_skill_bonus: 0,
                action_skill_bonus: 0,
                aura_skill_bonus: 0,
                dps: 0.0,
                used_zeal: false,
                blizz_avg: 0.0,
                cm_pierce: 0,
                fcr: 0,
                fcr_bp: 0,
                fhr: 0,
                fhr_bp: 0,
                frw: 0,
                ias: 0,
                ias_bp: 0,
                ias_frames: 0,
                ias_last_frames: 0,
                cb: 0,
                ow: 0,
                cbf: false,
                gear_flags: 0,
                slow_target_pct: 0,
                pdr_pct: 0,
                dr_flat: 0,
                fire_abs_pct: 0,
                life_leech: 0,
                mf: 0,
                fr: 0,
                fr_raw: 0,
                max_fr: 75,
                lr: 0,
                lr_raw: 0,
                max_lr: 75,
                cr: 0,
                cr_raw: 0,
                max_cr: 75,
                pr: 0,
                pr_raw: 0,
                max_pr: 75,
                life_no_bo: 0,
                life_bo: 0,
                mana_bo: 0,
                bo_lvl: 0,
                charm_slots: 0,
                ar: 0,
                cth: 0,
                raw_dps: 0.0,
                phys_dps: 0.0,
                leech_hps: 0.0,
                regen_hps: 0.0,
                gear_defense: 0,
                defense: 0,
                enemy_cth: 0,
                block_pct: 0,
                fbr: 0,
                fbr_bp: 0,
                fbr_frames: 0,
                has_shield: false,
                hs_active: false,
                alloc_str: 0,
                alloc_dex: 0,
                alloc_vit: 0,
                alloc_ene: 0,
                gear_str: 0,
                gear_dex: 0,
                charm_str: 0,
                charm_dex: 0,
                respec_stat_budget: 0,
                items: Vec::new(),
                charms: Vec::new(),
                evaluated_candidates: 0,
            },
            unlocked_feasibility: true,
            score_key: [0; 11],
            extra_key: [0; 9],
        }
    }

    #[test]
    fn cross_preset_summary_counts_each_base_once_per_preset() {
        let exile = dummy_variant(
            "Sacred Rondache",
            SocketVariantKind::Runeword,
            "Exile (Vex+Ohm+Ist+Dol)",
        );
        let um4 = dummy_variant(
            "Sacred Rondache",
            SocketVariantKind::Socket,
            "4x Um Rune [Stash Tab 6]",
        );
        let report = SocketQuestReport {
            char_name: "smite".to_owned(),
            char_class: ReportClass::Player(OptClass::Paladin),
            char_level: 89,
            diff_name: "Hell".to_owned(),
            quest_status: [
                (Difficulty::Normal, SocketQuestStatus::Used),
                (Difficulty::Nightmare, SocketQuestStatus::Used),
                (Difficulty::Hell, SocketQuestStatus::Used),
            ],
            other_unclaimed: Vec::new(),
            owned_rune_types: 0,
            owned_gem_types: 0,
            owned_jewel_count: 0,
            theoretical: true,
            theoretical_base_count: 0,
            theoretical_unique_count: 0,
            eligible_item_count: 1,
            presets: vec![
                PresetSocketReport {
                    title: "Preset A".to_owned(),
                    mode: "leveling".to_owned(),
                    offense: "smite".to_owned(),
                    target_type: TargetType::Boss,
                    has_aura: true,
                    diff_name: "Hell".to_owned(),
                    char_level: 89,
                    ele_res_penalty: -125,
                    uber_mc_boss: crate::uber_mc::UberMcBoss::Mephisto,
                    baseline: None,
                    candidates: vec![dummy_upgrade(exile), dummy_upgrade(um4)],
                },
                PresetSocketReport {
                    title: "Preset B".to_owned(),
                    mode: "leveling".to_owned(),
                    offense: "smite".to_owned(),
                    target_type: TargetType::Boss,
                    has_aura: true,
                    diff_name: "Hell".to_owned(),
                    char_level: 89,
                    ele_res_penalty: -125,
                    uber_mc_boss: crate::uber_mc::UberMcBoss::Mephisto,
                    baseline: None,
                    candidates: Vec::new(),
                },
            ],
            no_quest: true,
        };

        let text = format_socket_report(&report);
        assert!(
            text.contains(
                "Sacred Rondache [Stash Tab 1] (shield): top-2 in 1/2 presets (best #1 with Exile (Vex+Ohm+Ist+Dol))"
            ),
            "expected base to be counted once per preset, got:\n{text}"
        );
    }

    #[test]
    fn socket_report_formats_uber_mc_for_baseline_and_candidates() {
        let variant = dummy_variant(
            "Sacred Rondache",
            SocketVariantKind::Runeword,
            "Phoenix (Vex+Vex+Lo+Jah)",
        );
        let mut upg = dummy_upgrade(variant);
        let base = &mut upg.result;
        base.dps = 60_000.0;
        base.phys_dps = 20_000.0;
        base.life_bo = 1900;
        base.fr = 75;
        base.lr = 75;
        base.cr = 75;
        base.pr = 75;
        base.fr_raw = 300;
        base.lr_raw = 300;
        base.cr_raw = 300;
        base.pr_raw = 250;
        base.block_pct = 75;
        base.defense = 3500;
        base.pdr_pct = 15;
        base.fbr_frames = 2;
        let base_res = base.clone();

        upg.baseline = Some(base_res.clone());
        upg.result.dps = 70_000.0;
        upg.result.lr = 85;
        upg.result.lr_raw = 310;
        upg.result.max_lr = 85;
        upg.unlocked_feasibility = false;

        let report = SocketQuestReport {
            char_name: "smite".to_owned(),
            char_class: ReportClass::Player(OptClass::Paladin),
            char_level: 89,
            diff_name: "Hell".to_owned(),
            quest_status: [
                (Difficulty::Normal, SocketQuestStatus::Used),
                (Difficulty::Nightmare, SocketQuestStatus::Used),
                (Difficulty::Hell, SocketQuestStatus::Used),
            ],
            other_unclaimed: Vec::new(),
            owned_rune_types: 0,
            owned_gem_types: 0,
            owned_jewel_count: 0,
            theoretical: true,
            theoretical_base_count: 0,
            theoretical_unique_count: 0,
            eligible_item_count: 1,
            presets: vec![PresetSocketReport {
                title: "Uber Mephisto".to_owned(),
                mode: "leveling".to_owned(),
                offense: "smite".to_owned(),
                target_type: TargetType::Boss,
                has_aura: true,
                diff_name: "Hell (Conviction Lv20, Fade Lv15)".to_owned(),
                char_level: 89,
                ele_res_penalty: -125,
                uber_mc_boss: crate::uber_mc::UberMcBoss::Mephisto,
                baseline: Some(base_res),
                candidates: vec![upg],
            }],
            no_quest: true,
        };

        let text = format_socket_report_with_options(&report, &Palette::plain(), false, 200);
        let mc_count = text.matches("Uber MC (200x):").count();
        assert_eq!(
            mc_count, 2,
            "expected Uber MC block for baseline + candidate, got:\n{text}"
        );
        assert!(text.contains("\n  Uber MC (200x):"));
        assert!(text.contains("\n     Uber MC (200x):"));
    }

    #[test]
    fn socket_report_displays_eth_suffix_and_keeps_eth_separate_in_summary() {
        let non_eth = dummy_variant(
            "Sacred Rondache",
            SocketVariantKind::Runeword,
            "Exile (Vex+Ohm+Ist+Dol)",
        );
        let mut eth = dummy_variant(
            "Sacred Rondache",
            SocketVariantKind::Runeword,
            "Exile (Vex+Ohm+Ist+Dol)",
        );
        eth.spec.is_ethereal = true;

        let report = SocketQuestReport {
            char_name: "smite".to_owned(),
            char_class: ReportClass::Player(OptClass::Paladin),
            char_level: 89,
            diff_name: "Hell".to_owned(),
            quest_status: [
                (Difficulty::Normal, SocketQuestStatus::Used),
                (Difficulty::Nightmare, SocketQuestStatus::Used),
                (Difficulty::Hell, SocketQuestStatus::Used),
            ],
            other_unclaimed: Vec::new(),
            owned_rune_types: 0,
            owned_gem_types: 0,
            owned_jewel_count: 0,
            theoretical: false,
            theoretical_base_count: 0,
            theoretical_unique_count: 0,
            eligible_item_count: 2,
            presets: vec![
                PresetSocketReport {
                    title: "Preset A".to_owned(),
                    mode: "leveling".to_owned(),
                    offense: "smite".to_owned(),
                    target_type: TargetType::Boss,
                    has_aura: true,
                    diff_name: "Hell".to_owned(),
                    char_level: 89,
                    ele_res_penalty: -100,
                    uber_mc_boss: crate::uber_mc::UberMcBoss::Mephisto,
                    baseline: None,
                    candidates: vec![dummy_upgrade(non_eth), dummy_upgrade(eth.clone())],
                },
                PresetSocketReport {
                    title: "Preset B".to_owned(),
                    mode: "leveling".to_owned(),
                    offense: "smite".to_owned(),
                    target_type: TargetType::Boss,
                    has_aura: true,
                    diff_name: "Hell".to_owned(),
                    char_level: 89,
                    ele_res_penalty: -100,
                    uber_mc_boss: crate::uber_mc::UberMcBoss::Mephisto,
                    baseline: None,
                    candidates: vec![dummy_upgrade(eth)],
                },
            ],
            no_quest: true,
        };

        let plain = format_socket_report(&report);
        assert!(
            plain.contains("#1 Sacred Rondache [Stash Tab 1]"),
            "non-eth base should not have (eth), got:\n{plain}"
        );
        assert!(
            plain.contains("#2 Sacred Rondache (eth) [Stash Tab 1]"),
            "eth base should display (eth), got:\n{plain}"
        );
        assert!(
            plain.contains(
                "- Sacred Rondache (eth) [Stash Tab 1] (shield): top-2 in 2/2 presets (best #1 with Exile (Vex+Ohm+Ist+Dol))"
            ),
            "eth base should be tracked separately in overall summary, got:\n{plain}"
        );
        assert!(
            plain.contains(
                "- Sacred Rondache [Stash Tab 1] (shield): top-2 in 1/2 presets (best #1 with Exile (Vex+Ohm+Ist+Dol))"
            ),
            "non-eth base should be tracked separately in overall summary, got:\n{plain}"
        );

        let p = Palette::d2();
        let styled = format_socket_report_styled(&report, &p);
        assert!(
            styled.contains(&format!("{} (eth){:#}", p.ethereal, p.ethereal)),
            "styled report should highlight (eth) with ethereal style, got:\n{styled}"
        );
    }
}
