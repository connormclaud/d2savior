//! Full, summary, list, and search text formatting for Diablo II character saves.

use std::collections::HashMap;
use std::fmt::Write as _;

use jiff::Timestamp;

use crate::constants::{
    CLASS_SKILL_BASES, Difficulty, QUESTS_BY_ACT, WAYPOINTS_BY_ACT, quest_reward,
};
use crate::d2s_struct::{CharStatus, D2SStruct, HeaderVariant};
use crate::enums::{EquipSlot, ItemLocation, SkillId};
use crate::item::{CategorizedItems, D2Item};
use crate::item_formatter::{format_item_summary, item_matches_normalized, write_item_info_to};
use crate::localized_data::LocTable;
use crate::resolver::GameDataResolver;
use crate::stats::{
    AdvancedStats, calculate_advanced_stats, calculate_mercenary_stats, current_difficulty,
    difficulty_resist_penalty,
};
use crate::versions::SaveVersion;

/// Format [`CharStatus`] bitflags into a `" | "`-separated label (or `"Normal"` if none set).
#[must_use]
pub fn format_char_type_name(status: CharStatus) -> String {
    let mut flags = Vec::new();
    if status.contains(CharStatus::HARDCORE) {
        flags.push("Hardcore");
    }
    if status.contains(CharStatus::DIED) {
        flags.push("Died");
    }
    if status.contains(CharStatus::EXPANSION) {
        flags.push("Expansion");
    }
    if status.contains(CharStatus::LADDER) {
        flags.push("Ladder");
    }
    if flags.is_empty() {
        "Normal".to_owned()
    } else {
        flags.join(" | ")
    }
}

/// Format character mode summary (`Ladder | Hardcore/Softcore | Died before`).
#[must_use]
pub fn format_char_status_summary(char_data: &D2SStruct) -> String {
    let mut parts = Vec::with_capacity(3);
    if char_data.is_ladder() {
        parts.push("Ladder");
    }
    parts.push(if char_data.is_hardcore() {
        "Hardcore"
    } else {
        "Softcore"
    });
    if char_data.is_died_before() {
        parts.push("Died before");
    }
    parts.join(" | ")
}

/// Format a Unix timestamp (`u32` seconds) as `"YYYY-MM-DD HH:MM:SS UTC"`, or `"N/A"` if unset.
#[must_use]
pub fn format_timestamp(ts: u32) -> String {
    if ts == 0 || ts == u32::MAX {
        return "N/A".to_owned();
    }
    match Timestamp::from_second(i64::from(ts)) {
        Ok(t) => t.strftime("%Y-%m-%d %H:%M:%S UTC").to_string(),
        Err(_) => format!("Unknown({ts})"),
    }
}

/// Format a play-time duration in seconds (e.g. `"2d 3h 15m 4s"`), or `"N/A"` if unset.
#[must_use]
pub fn format_duration(seconds: u32) -> String {
    if seconds == u32::MAX {
        return "N/A".to_owned();
    }
    if seconds == 0 {
        return "0s".to_owned();
    }
    let days = seconds / 86_400;
    let rem = seconds % 86_400;
    let hours = rem / 3_600;
    let rem = rem % 3_600;
    let minutes = rem / 60;
    let secs = rem % 60;

    let mut parts = Vec::with_capacity(4);
    if days > 0 {
        parts.push(format!("{days}d"));
    }
    if hours > 0 {
        parts.push(format!("{hours}h"));
    }
    if minutes > 0 {
        parts.push(format!("{minutes}m"));
    }
    if secs > 0 || parts.is_empty() {
        parts.push(format!("{secs}s"));
    }
    parts.join(" ")
}

fn format_skill_level(base_level: u8, effective_level: i32) -> String {
    if effective_level != i32::from(base_level) {
        format!("{base_level} ({effective_level})")
    } else {
        base_level.to_string()
    }
}

fn equipped_slot(item: &D2Item) -> Option<EquipSlot> {
    if item.location != ItemLocation::Equipped {
        return None;
    }
    let slot = EquipSlot::from(item.position);
    (!matches!(slot, EquipSlot::Unknown(_))).then_some(slot)
}

fn collect_character_skills<'a>(
    char_data: &D2SStruct,
    resolver: &'a GameDataResolver<'_>,
    adv_stats: Option<&AdvancedStats>,
) -> Vec<(usize, &'a str, u8, i32)> {
    if !char_data.skills.is_valid() {
        return Vec::new();
    }
    let char_class = char_data.char_class();
    let class_idx = usize::from(char_class.raw());
    let mut skills = Vec::new();

    for (i, &level) in char_data.skills.skill_levels.iter().enumerate() {
        if level == 0 {
            continue;
        }
        let skill_name = CLASS_SKILL_BASES
            .get(class_idx)
            .zip(u16::try_from(i).ok())
            .map_or("", |(&base, off)| {
                resolver.get_skill_name(SkillId(base + off))
            });
        let bonus = adv_stats.map_or(0, |adv| adv.skill_bonus_for(char_class, i, Some(resolver)));
        skills.push((i, skill_name, level, i32::from(level) + bonus));
    }
    skills
}

fn write_waypoints_section(
    out: &mut String,
    char_data: &D2SStruct,
    resolver: &GameDataResolver<'_>,
) {
    let loc = resolver.loc();
    let _ = writeln!(out, "=== Waypoints ===");
    if !char_data.waypoints.is_valid() {
        return;
    }

    for (diff_idx, diff) in Difficulty::ALL.iter().enumerate() {
        let Some(wp_data) = char_data.waypoints.wp.get(diff_idx) else {
            break;
        };
        let mut global_idx = 0usize;
        let mut total_unlocked = 0usize;
        let mut act_stats: Vec<(&str, usize, usize, Vec<&str>)> = Vec::with_capacity(5);

        for &(act_name, wp_names) in &WAYPOINTS_BY_ACT {
            let mut unlocked_in_act = 0usize;
            let mut missing = Vec::new();
            for &name in wp_names {
                let b = wp_data.waypoints.get(global_idx / 8).copied().unwrap_or(0);
                if (b & (1 << (global_idx % 8))) != 0 {
                    total_unlocked += 1;
                    unlocked_in_act += 1;
                } else {
                    let loc_wp = loc.map_or(name, |l| l.get_or_key(LocTable::Levels, name));
                    missing.push(loc_wp);
                }
                global_idx += 1;
            }
            act_stats.push((act_name, wp_names.len(), unlocked_in_act, missing));
        }

        let has_wp_progress =
            (wp_data.waypoints[0] & !1) != 0 || wp_data.waypoints[1..].iter().any(|&b| b != 0);
        let has_quest_progress = char_data.quests.is_valid()
            && char_data.quests.qi_data.get(diff_idx).is_some_and(|qd| {
                qd.act_1
                    .iter()
                    .chain(qd.act_2.iter())
                    .chain(qd.act_3.iter())
                    .chain(qd.act_4.iter())
                    .chain(qd.act_5.iter())
                    .any(|&w| w != 0)
            });

        if !has_wp_progress && !has_quest_progress {
            let _ = writeln!(out, "{diff}: Not started");
            continue;
        }

        let total_missing = 39usize.saturating_sub(total_unlocked);
        if total_unlocked == 39 {
            let _ = writeln!(out, "{diff} (39/39 unlocked): All unlocked");
        } else {
            let _ = writeln!(
                out,
                "{diff} ({total_unlocked}/39 unlocked, {total_missing} missing):"
            );
            for (act_name, total_act, unlocked_act, missing) in act_stats {
                if unlocked_act == total_act {
                    let _ = writeln!(out, "  {act_name} ({total_act}/{total_act}): All unlocked");
                } else if unlocked_act == 0 {
                    let _ = writeln!(out, "  {act_name} (0/{total_act}): None unlocked");
                } else {
                    let _ = writeln!(
                        out,
                        "  {act_name} ({unlocked_act}/{total_act}): Missing {}",
                        missing.join(", ")
                    );
                }
            }
        }
    }
}

/// Format the standalone Waypoints section.
#[must_use]
pub fn format_waypoints_info(char_data: &D2SStruct, resolver: &GameDataResolver<'_>) -> String {
    let mut out = String::new();
    write_waypoints_section(&mut out, char_data, resolver);
    out.truncate(out.trim_end_matches('\n').len());
    out
}

fn write_quests_section(out: &mut String, char_data: &D2SStruct, resolver: &GameDataResolver<'_>) {
    let loc = resolver.loc();
    let _ = writeln!(out, "=== Quests ===");
    if !char_data.quests.is_valid() {
        return;
    }

    for (diff_idx, diff) in Difficulty::ALL.iter().enumerate() {
        let Some(qd) = char_data.quests.qi_data.get(diff_idx) else {
            break;
        };
        let act_words: [&[u16]; 5] = [&qd.act_1, &qd.act_2, &qd.act_3, &qd.act_4, &qd.act_5];
        let has_quest_progress = act_words.iter().any(|words| words.iter().any(|&w| w != 0));
        if !has_quest_progress && qd.reset_stats == 0 {
            let _ = writeln!(out, "{diff}: Not started");
            continue;
        }

        let reset_status = match qd.reset_stats {
            2 => "Available",
            1 => "Used",
            _ => "Locked",
        };
        let total_completed: usize = act_words
            .iter()
            .flat_map(|w| w.iter())
            .filter(|&&w| (w & 1) != 0 || (w & 2) != 0)
            .count();
        let rewards_unclaimed: usize = act_words
            .iter()
            .flat_map(|w| w.iter())
            .filter(|&&w| (w & 2) != 0 && (w & 1) == 0)
            .count();
        let reward_str = if rewards_unclaimed > 1 {
            format!(", {rewards_unclaimed} rewards unclaimed")
        } else if rewards_unclaimed == 1 {
            ", 1 reward unclaimed".to_owned()
        } else {
            String::new()
        };

        let _ = writeln!(
            out,
            "{diff} ({total_completed}/27 completed{reward_str}) — Akara Reset: {reset_status}"
        );

        for (&(act_name, quest_defs), &words) in QUESTS_BY_ACT.iter().zip(act_words.iter()) {
            let words_ordered: Vec<u16> = quest_defs
                .iter()
                .map(|&(_, idx)| words.get(idx).copied().unwrap_or(0))
                .collect();
            if words_ordered.iter().all(|&w| (w & 1) != 0) {
                let boxes: Vec<&str> = vec!["[x]"; quest_defs.len()];
                let _ = writeln!(out, "  {act_name}: {}", boxes.join(" "));
            } else if words_ordered.iter().all(|&w| (w & 1) == 0 && (w & 2) == 0) {
                let boxes: Vec<&str> = vec!["[ ]"; quest_defs.len()];
                let _ = writeln!(out, "  {act_name}: {}", boxes.join(" "));
            } else {
                let mut parts = Vec::with_capacity(quest_defs.len());
                for (&(name, _), &w) in quest_defs.iter().zip(words_ordered.iter()) {
                    let loc_qname = loc.map_or(name, |l| l.get_or_key(LocTable::Quests, name));
                    if (w & 1) != 0 {
                        parts.push("[x]".to_owned());
                    } else if (w & 2) != 0 {
                        let reward = quest_reward(name).unwrap_or("reward");
                        parts.push(format!("[!] {loc_qname} ({reward} unclaimed)"));
                    } else {
                        parts.push(format!("[ ] {loc_qname}"));
                    }
                }
                let _ = writeln!(out, "  {act_name}: {}", parts.join(" "));
            }
        }
    }
}

/// Format the standalone Quests section.
#[must_use]
pub fn format_quests_info(char_data: &D2SStruct, resolver: &GameDataResolver<'_>) -> String {
    let mut out = String::new();
    write_quests_section(&mut out, char_data, resolver);
    out.truncate(out.trim_end_matches('\n').len());
    out
}

fn write_advanced_stats_section(
    out: &mut String,
    char_data: &D2SStruct,
    char_resolver: &GameDataResolver<'_>,
    adv_stats: &AdvancedStats,
    diff: Difficulty,
    resist_penalty: i32,
) {
    let char_class = char_data.char_class();
    let class_name = char_resolver.get_localized_class_name(char_class);
    let mut skill_parts = vec![
        format!("All Skills: {:+}", adv_stats.all_skills),
        format!("{class_name} Skills: {:+}", adv_stats.class_skills),
    ];

    let mut tabs: Vec<(u8, i32)> = adv_stats
        .skill_tab_bonuses
        .iter()
        .map(|(&k, &v)| (k, v))
        .collect();
    tabs.sort_unstable_by_key(|&(k, _)| k);
    for (tab_idx, bonus) in tabs {
        if bonus != 0 {
            let tab_name = char_resolver.get_localized_skill_tab_name(tab_idx, char_class);
            if tab_name.is_empty() {
                skill_parts.push(format!("Skill Tab {tab_idx}: {bonus:+}"));
            } else {
                skill_parts.push(format!("{tab_name}: {bonus:+}"));
            }
        }
    }
    if adv_stats.fire_skills != 0 {
        skill_parts.push(format!("Fire Skills: {:+}", adv_stats.fire_skills));
    }

    let _ = writeln!(out, "=== Advanced Stats ===");
    let _ = writeln!(
        out,
        "Resistances ({diff}): {}",
        adv_stats
            .resistances
            .format_summary(Some(resist_penalty), Some(adv_stats.max_resistances))
    );
    let _ = writeln!(out, "{}", skill_parts.join(" | "));
    let _ = writeln!(
        out,
        "Faster Hit Recovery: +{}% | Faster Cast Rate: +{}% | Faster Run/Walk: +{}% | Increased Attack Speed: +{}% | Magic Find: +{}%",
        adv_stats.fhr, adv_stats.fcr, adv_stats.frw, adv_stats.ias, adv_stats.mf
    );
}

fn format_mercenary_header(
    char_data: &D2SStruct,
    resolver: &GameDataResolver<'_>,
    summary: bool,
) -> String {
    let name_id = char_data.merc_name_id();
    let type_id = char_data.merc_type_id();
    let details = resolver.get_localized_mercenary_details(type_id);
    let merc_name = if details.is_empty() {
        ""
    } else {
        resolver.get_localized_mercenary_name(type_id, usize::from(name_id))
    };

    if summary {
        let dead_suffix = if char_data.merc_is_dead() {
            " (Dead)"
        } else {
            ""
        };
        if details.is_empty() {
            format!("Mercenary: Name Index {name_id}, Type {type_id}{dead_suffix}")
        } else if !merc_name.is_empty() {
            format!("Mercenary: {merc_name} ({details}){dead_suffix}")
        } else {
            format!("Mercenary: {details}{dead_suffix}")
        }
    } else if details.is_empty() {
        format!("Has mercenary (Name: {name_id}, Type: {type_id})")
    } else if !merc_name.is_empty() {
        format!("Has mercenary: {merc_name} ({details}; Name: {name_id}, Type: {type_id})")
    } else {
        format!("Has mercenary: {details} (Name: {name_id}, Type: {type_id})")
    }
}

fn write_info_header_section(
    out: &mut String,
    char_data: &D2SStruct,
    char_resolver: &GameDataResolver<'_>,
) {
    let char_name = char_data.char_name();
    let flags = char_data.char_flags();
    let char_type_name = format_char_type_name(flags);
    let char_title = char_data.char_title();
    let last_save_time = char_data.last_save_time();
    let create_time = match &char_data.header {
        HeaderVariant::V69(h) => h.create_time,
        HeaderVariant::Common(_) => 0,
    };
    let play_time = match &char_data.header {
        HeaderVariant::V69(h) => h.play_time,
        HeaderVariant::Common(_) => 0,
    };
    let yes_no = |b: bool| if b { "Yes" } else { "No" };

    let _ = writeln!(out, "=== Diablo II Character Info ===");
    let _ = writeln!(out, "Name: {char_name}");
    let _ = writeln!(
        out,
        "Class: {}",
        char_resolver.get_localized_class_name(char_data.char_class())
    );
    let _ = writeln!(out, "Level: {}", char_data.char_level());
    let _ = writeln!(out, "Version: 0x{:X}", char_data.version.raw());
    let _ = writeln!(out, "Hardcore: {}", yes_no(char_data.is_hardcore()));
    let _ = writeln!(out, "Ladder: {}", yes_no(char_data.is_ladder()));
    let _ = writeln!(out, "Expansion: {}", yes_no(char_data.is_expansion()));
    let _ = writeln!(out, "Died before: {}", yes_no(char_data.is_died_before()));
    let _ = writeln!(
        out,
        "Character Flags: 0x{:X} ({char_type_name})",
        flags.bits()
    );
    let _ = writeln!(
        out,
        "Character Title: 0x{char_title:X} ({})",
        char_data.char_title_name()
    );
    let _ = writeln!(
        out,
        "Weapon Set: {}",
        if char_data.weapon_set == 0 { "I" } else { "II" }
    );
    let _ = writeln!(out, "Create Time: {}", format_timestamp(create_time));
    let _ = writeln!(out, "Last Save Time: {}", format_timestamp(last_save_time));
    let _ = writeln!(out, "Play Time: {}", format_duration(play_time));

    match &char_data.header {
        HeaderVariant::V69(_) => {
            let _ = writeln!(out, "Game Version: {}", char_data.game_version());
        }
        HeaderVariant::Common(h) => {
            let _ = writeln!(out, "NumStats/NumSkills: 0x{:04X}", h.num_stats_num_skills);
            let _ = writeln!(out, "Merc Dead: {}", yes_no(h.merc_dead != 0));
            let _ = writeln!(
                out,
                "Merc Flags: 0x{:04X}{:02X}",
                h.merc_flags_low, h.merc_flags_high
            );
        }
    }
}

fn write_info_player_stats_section(out: &mut String, char_data: &D2SStruct) {
    let _ = writeln!(out, "=== Player Stats ===");
    let stats = &char_data.player_stats;
    if stats.is_valid() {
        let _ = writeln!(out, "Strength: {}", stats.strength());
        let _ = writeln!(out, "Energy: {}", stats.energy());
        let _ = writeln!(out, "Dexterity: {}", stats.dexterity());
        let _ = writeln!(out, "Vitality: {}", stats.vitality());
        let _ = writeln!(
            out,
            "Stat Points Remaining: {}",
            stats.stat_points_remaining()
        );
        let _ = writeln!(
            out,
            "Skill Points Remaining: {}",
            stats.skill_points_remaining()
        );
        let _ = writeln!(out, "Current Life: {}", stats.current_life());
        let _ = writeln!(out, "Maximum Life: {}", stats.max_life());
        let _ = writeln!(out, "Current Mana: {}", stats.current_mana());
        let _ = writeln!(out, "Maximum Mana: {}", stats.max_mana());
        let _ = writeln!(out, "Current Stamina: {}", stats.current_stamina());
        let _ = writeln!(out, "Maximum Stamina: {}", stats.max_stamina());
        let _ = writeln!(out, "Level: {}", stats.level());
        let _ = writeln!(out, "Experience: {}", stats.experience());
        let _ = writeln!(out, "Gold on Person: {}", stats.gold());
        let _ = writeln!(out, "Gold in Stash: {}", stats.gold_stash());
    }
}

fn write_info_skills_section(
    out: &mut String,
    char_data: &D2SStruct,
    char_resolver: &GameDataResolver<'_>,
    adv_stats: &AdvancedStats,
) {
    let _ = writeln!(out, "=== Skills ===");
    let skills = collect_character_skills(char_data, char_resolver, Some(adv_stats));
    if !skills.is_empty() {
        let _ = writeln!(out, "Skill levels:");
        for (i, skill_name, level, effective) in skills {
            let lvl_str = format_skill_level(level, effective);
            if skill_name.is_empty() {
                let _ = writeln!(out, "Skill {i}: {lvl_str}");
            } else {
                let _ = writeln!(out, "Skill {i} ({skill_name}): {lvl_str}");
            }
        }
    }
}

fn write_info_items_section(
    out: &mut String,
    char_data: &D2SStruct,
    char_resolver: &GameDataResolver<'_>,
) {
    let _ = writeln!(out, "=== Items ===");
    if char_data.item_list.magic == crate::enums::ITEM_LIST_MAGIC {
        let items = &char_data.item_list.items;
        let _ = writeln!(out, "Total items: {}", items.len());
        let char_level = Some(u32::from(char_data.char_level()));
        let version = char_data.version.or_default_d2r();
        for (i, item) in items.iter().enumerate() {
            let _ = writeln!(out, "--- Item {i} ---");
            write_item_info_to(out, item, char_resolver, "  ", Some(version), char_level);
        }
    }
}

fn write_info_corpse_section(out: &mut String, char_data: &D2SStruct) {
    let _ = writeln!(out, "=== Corpse ===");
    if char_data.corpse.has_corpse() {
        let _ = writeln!(out, "Has corpse");
        if let Some(cd) = &char_data.corpse.corpse_data {
            let _ = writeln!(out, "Corpse items: {}", cd.items.items.len());
        }
    } else {
        let _ = writeln!(out, "No corpse");
    }
}

fn write_info_mercenary_section(
    out: &mut String,
    char_data: &D2SStruct,
    char_resolver: &GameDataResolver<'_>,
    diff: Difficulty,
    resist_penalty: i32,
) {
    let _ = writeln!(out, "=== Mercenary ===");
    if !char_data.is_expansion() {
        let _ = writeln!(out, "Not expansion character");
        return;
    }
    if !char_data.has_mercenary() {
        let _ = writeln!(out, "No mercenary");
        return;
    }

    let _ = writeln!(
        out,
        "{}",
        format_mercenary_header(char_data, char_resolver, false)
    );
    match &char_data.header {
        HeaderVariant::V69(h) => {
            let _ = writeln!(out, "Mercenary Seed: 0x{:08X}", h.merc_seed);
            let _ = writeln!(out, "Mercenary Exp: {}", h.merc_experience);
            let _ = writeln!(out, "Mercenary Flags: 0x{:08X}", h.merc_flags);
        }
        HeaderVariant::Common(h) => {
            let _ = writeln!(out, "Mercenary Exp: {}", h.merc_exp);
            let _ = writeln!(
                out,
                "Merc Dead: {}",
                if char_data.merc_is_dead() {
                    "Yes"
                } else {
                    "No"
                }
            );
        }
    }

    let merc_stats = calculate_mercenary_stats(char_data, char_resolver);
    if let Some(ms) = merc_stats {
        let _ = writeln!(out, "Mercenary Level: {}", ms.level);
        let _ = writeln!(out, "Mercenary Strength: {}", ms.strength);
        let _ = writeln!(out, "Mercenary Dexterity: {}", ms.dexterity);
        let _ = writeln!(
            out,
            "Mercenary Resistances ({diff}): {}",
            ms.resistances
                .format_summary(Some(resist_penalty), Some(ms.max_resistances))
        );
    }

    if let Some(merc_items) = &char_data.mercenary.items {
        let merc_level = merc_stats.and_then(|ms| u32::try_from(ms.level).ok());
        let version = char_data.version.or_default_d2r();
        let _ = writeln!(out, "Mercenary items: {}", merc_items.items.len());
        for (i, item) in merc_items.items.iter().enumerate() {
            let _ = writeln!(out, "--- Mercenary Item {i} ---");
            write_item_info_to(out, item, char_resolver, "  ", Some(version), merc_level);
        }
    }
}

/// Format complete, detailed multi-section character information.
#[must_use]
pub fn format_char_info(char_data: &D2SStruct, resolver: &GameDataResolver<'_>) -> String {
    let char_resolver = resolver.for_version(char_data.version.or_default_d2r());
    let diff = current_difficulty(char_data);
    let resist_penalty = difficulty_resist_penalty(char_data, Some(diff));
    let adv_stats = calculate_advanced_stats(char_data, resolver);

    let mut out = String::new();
    write_info_header_section(&mut out, char_data, &char_resolver);
    out.push('\n');
    write_info_player_stats_section(&mut out, char_data);
    out.push('\n');
    write_info_skills_section(&mut out, char_data, &char_resolver, &adv_stats);
    out.push('\n');
    write_waypoints_section(&mut out, char_data, &char_resolver);
    out.push('\n');
    write_quests_section(&mut out, char_data, &char_resolver);
    out.push('\n');
    write_advanced_stats_section(
        &mut out,
        char_data,
        &char_resolver,
        &adv_stats,
        diff,
        resist_penalty,
    );
    out.push('\n');
    write_info_items_section(&mut out, char_data, &char_resolver);
    out.push('\n');
    write_info_corpse_section(&mut out, char_data);
    out.push('\n');
    write_info_mercenary_section(&mut out, char_data, &char_resolver, diff, resist_penalty);
    out.push('\n');

    let _ = writeln!(out, "=== Golem ===");
    if char_data.is_expansion() {
        let _ = writeln!(
            out,
            "{}",
            if char_data.golem.has_golem != 0 {
                "Has golem"
            } else {
                "No golem"
            }
        );
    } else {
        let _ = writeln!(out, "Not expansion character");
    }
    out.push('\n');

    let _ = writeln!(out, "=== Demon ===");
    if char_data.demon.has_demon {
        let _ = writeln!(out, "Has demon (Magic: 0x{:X})", char_data.demon.magic);
    } else {
        let _ = writeln!(out, "No demon");
    }

    out.truncate(out.trim_end_matches('\n').len());
    out
}

fn write_summary_header_section(
    out: &mut String,
    char_data: &D2SStruct,
    char_resolver: &GameDataResolver<'_>,
) {
    let char_name = char_data.char_name();
    let char_class = char_resolver.get_localized_class_name(char_data.char_class());
    let flags_str = format_char_status_summary(char_data);
    let title_str = char_data.char_title_name();
    let weapon_set = if char_data.weapon_set == 0 { "I" } else { "II" };

    let _ = writeln!(out, "=== Diablo II Character Summary ===");
    let _ = writeln!(
        out,
        "Name: {char_name} | Class: {char_class} | Level: {} | Title: {title_str}",
        char_data.char_level()
    );
    let _ = writeln!(out, "Status: {flags_str} | Weapon Set: {weapon_set}");

    let last_save_time = char_data.last_save_time();
    let play_time = match &char_data.header {
        HeaderVariant::V69(h) => h.play_time,
        HeaderVariant::Common(_) => 0,
    };
    let mut time_parts = Vec::new();
    if last_save_time != 0 {
        time_parts.push(format!("Last Saved: {}", format_timestamp(last_save_time)));
    }
    if play_time > 0 && play_time < u32::MAX {
        time_parts.push(format!("Play Time: {}", format_duration(play_time)));
    }
    if !time_parts.is_empty() {
        let _ = writeln!(out, "{}", time_parts.join(" | "));
    }

    let stats = &char_data.player_stats;
    if stats.is_valid() {
        let _ = writeln!(
            out,
            "Attributes: Str: {}, Dex: {}, Vit: {}, Ene: {}",
            stats.strength(),
            stats.dexterity(),
            stats.vitality(),
            stats.energy()
        );
        let _ = writeln!(
            out,
            "Life: {}/{} | Mana: {}/{} | Gold: {} (Person), {} (Stash)",
            stats.current_life(),
            stats.max_life(),
            stats.current_mana(),
            stats.max_mana(),
            stats.gold(),
            stats.gold_stash()
        );
        if stats.stat_points_remaining() > 0 || stats.skill_points_remaining() > 0 {
            let _ = writeln!(
                out,
                "Remaining Points: {} Stat, {} Skill",
                stats.stat_points_remaining(),
                stats.skill_points_remaining()
            );
        }
    }
}

fn write_summary_skills_section(
    out: &mut String,
    char_data: &D2SStruct,
    char_resolver: &GameDataResolver<'_>,
    adv_stats: &AdvancedStats,
) {
    let _ = writeln!(out, "=== Skills ===");
    let skills = collect_character_skills(char_data, char_resolver, Some(adv_stats));
    if skills.is_empty() {
        let _ = writeln!(out, "None");
        return;
    }
    let active: Vec<String> = skills
        .into_iter()
        .map(|(i, name, level, effective)| {
            let lvl = format_skill_level(level, effective);
            if name.is_empty() {
                format!("Skill {i}: {lvl}")
            } else {
                format!("{name}: {lvl}")
            }
        })
        .collect();
    let _ = writeln!(out, "{}", active.join(", "));
}

fn write_summary_equipped_section(
    out: &mut String,
    equipped: &HashMap<EquipSlot, &D2Item>,
    char_resolver: &GameDataResolver<'_>,
    version: SaveVersion,
    char_level: Option<u32>,
) {
    let _ = writeln!(out, "=== Equipped Gear ===");
    let mut any = false;
    for slot in EquipSlot::ALL {
        if let Some(&item) = equipped.get(&slot) {
            any = true;
            let _ = writeln!(
                out,
                "- {slot}: {}",
                format_item_summary(item, char_resolver, version, true, char_level)
            );
        }
    }
    if !any {
        let _ = writeln!(out, "None");
    }
}

fn write_summary_mercenary_section(
    out: &mut String,
    char_data: &D2SStruct,
    char_resolver: &GameDataResolver<'_>,
    version: SaveVersion,
    diff: Difficulty,
    resist_penalty: i32,
) {
    let _ = writeln!(out, "=== Mercenary ===");
    if !(char_data.is_expansion() && char_data.has_mercenary()) {
        let _ = writeln!(out, "No mercenary");
        return;
    }
    let _ = writeln!(
        out,
        "{}",
        format_mercenary_header(char_data, char_resolver, true)
    );
    let merc_stats = calculate_mercenary_stats(char_data, char_resolver);
    if let Some(ms) = merc_stats {
        let _ = writeln!(
            out,
            "Level: {} | Attributes: Str: {}, Dex: {}",
            ms.level, ms.strength, ms.dexterity
        );
        let _ = writeln!(
            out,
            "Resistances ({diff}): {}",
            ms.resistances
                .format_summary(Some(resist_penalty), Some(ms.max_resistances))
        );
    }
    if let Some(merc_items) = &char_data.mercenary.items
        && !merc_items.items.is_empty()
    {
        let merc_level = merc_stats.and_then(|ms| u32::try_from(ms.level).ok());
        let _ = writeln!(out, "Equipped:");
        for m_item in &merc_items.items {
            out.push_str("  - ");
            if let Some(slot) = equipped_slot(m_item) {
                let _ = write!(out, "{slot}: ");
            }
            let _ = writeln!(
                out,
                "{}",
                format_item_summary(m_item, char_resolver, version, true, merc_level)
            );
        }
    } else {
        let _ = writeln!(out, "Equipped: None");
    }
}

fn write_summary_stored_section(
    out: &mut String,
    cats: &CategorizedItems<'_>,
    char_resolver: &GameDataResolver<'_>,
    version: SaveVersion,
    char_level: Option<u32>,
) {
    let _ = writeln!(out, "=== Inventory & Stash ===");
    let mut any = false;
    for (label, bucket) in [
        ("[Inventory]", &cats.inventory),
        ("[Stash]", &cats.stash),
        ("[Cube]", &cats.cube),
    ] {
        for &it in bucket {
            any = true;
            let _ = writeln!(
                out,
                "- {label} {}",
                format_item_summary(it, char_resolver, version, true, char_level)
            );
        }
    }
    if !cats.belt.is_empty() {
        let mut belt_counts: HashMap<String, usize> = HashMap::new();
        let mut belt_order: Vec<String> = Vec::new();
        for &it in &cats.belt {
            let summary = format_item_summary(it, char_resolver, version, true, char_level);
            if let Some(c) = belt_counts.get_mut(&summary) {
                *c += 1;
            } else {
                belt_order.push(summary.clone());
                belt_counts.insert(summary, 1);
            }
        }
        for summary in belt_order {
            any = true;
            let count = belt_counts[&summary];
            if count > 1 {
                let _ = writeln!(out, "- [Belt] {summary} (x{count})");
            } else {
                let _ = writeln!(out, "- [Belt] {summary}");
            }
        }
    }
    for &it in &cats.cursor {
        any = true;
        let _ = writeln!(
            out,
            "- [Cursor] {}",
            format_item_summary(it, char_resolver, version, true, char_level)
        );
    }
    if !any {
        let _ = writeln!(out, "No stored items");
    }
}

/// Format compact multi-section character summary.
#[must_use]
pub fn format_char_summary(char_data: &D2SStruct, resolver: &GameDataResolver<'_>) -> String {
    let version = char_data.version.or_default_d2r();
    let char_resolver = resolver.for_version(version);
    let diff = current_difficulty(char_data);
    let resist_penalty = difficulty_resist_penalty(char_data, Some(diff));
    let adv_stats = calculate_advanced_stats(char_data, resolver);
    let cats = char_data.item_list.categorize();
    let char_level = Some(u32::from(char_data.char_level()));

    let mut out = String::new();
    write_summary_header_section(&mut out, char_data, &char_resolver);
    out.push('\n');
    write_summary_skills_section(&mut out, char_data, &char_resolver, &adv_stats);
    out.push('\n');
    write_waypoints_section(&mut out, char_data, &char_resolver);
    out.push('\n');
    write_quests_section(&mut out, char_data, &char_resolver);
    out.push('\n');
    write_advanced_stats_section(
        &mut out,
        char_data,
        &char_resolver,
        &adv_stats,
        diff,
        resist_penalty,
    );
    out.push('\n');
    write_summary_equipped_section(
        &mut out,
        &cats.equipped,
        &char_resolver,
        version,
        char_level,
    );
    out.push('\n');
    write_summary_mercenary_section(
        &mut out,
        char_data,
        &char_resolver,
        version,
        diff,
        resist_penalty,
    );
    out.push('\n');
    write_summary_stored_section(&mut out, &cats, &char_resolver, version, char_level);

    out.truncate(out.trim_end_matches('\n').len());
    out
}

/// Row data for [`format_char_list`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharListRow {
    pub name: String,
    pub class_name: String,
    pub level: u8,
    pub mode: String,
    pub last_played: String,
    pub sort_ts: u32,
}

const fn u8_decimal_len(n: u8) -> usize {
    if n >= 100 {
        3
    } else if n >= 10 {
        2
    } else {
        1
    }
}

fn push_padded_left(out: &mut String, s: &str, width: usize) {
    out.push_str(s);
    let pad = width.saturating_sub(s.chars().count());
    out.extend(std::iter::repeat_n(' ', pad));
}

fn push_padded_right(out: &mut String, s: &str, width: usize) {
    let pad = width.saturating_sub(s.chars().count());
    out.extend(std::iter::repeat_n(' ', pad));
    out.push_str(s);
}

/// Format a list of character records into a column-aligned table.
#[must_use]
pub fn format_char_list(records: &[CharListRow]) -> String {
    if records.is_empty() {
        return String::new();
    }
    const HEADERS: [&str; 5] = ["NAME", "CLASS", "LEVEL", "MODE", "LAST PLAYED"];

    let col_name = records
        .iter()
        .map(|r| r.name.chars().count())
        .max()
        .unwrap_or(0)
        .max(HEADERS[0].len());
    let col_class = records
        .iter()
        .map(|r| r.class_name.chars().count())
        .max()
        .unwrap_or(0)
        .max(HEADERS[1].len());
    let col_level = records
        .iter()
        .map(|r| u8_decimal_len(r.level))
        .max()
        .unwrap_or(0)
        .max(HEADERS[2].len());
    let col_mode = records
        .iter()
        .map(|r| r.mode.chars().count())
        .max()
        .unwrap_or(0)
        .max(HEADERS[3].len());
    let col_last = records
        .iter()
        .map(|r| r.last_played.chars().count())
        .max()
        .unwrap_or(0)
        .max(HEADERS[4].len());

    let mut out = String::new();
    let mut line = String::new();

    push_padded_left(&mut line, HEADERS[0], col_name);
    line.push_str("  ");
    push_padded_left(&mut line, HEADERS[1], col_class);
    line.push_str("  ");
    push_padded_right(&mut line, HEADERS[2], col_level);
    line.push_str("  ");
    push_padded_left(&mut line, HEADERS[3], col_mode);
    line.push_str("  ");
    push_padded_left(&mut line, HEADERS[4], col_last);
    out.push_str(line.trim_end());

    for r in records {
        out.push('\n');
        line.clear();
        let lvl_s = r.level.to_string();
        push_padded_left(&mut line, &r.name, col_name);
        line.push_str("  ");
        push_padded_left(&mut line, &r.class_name, col_class);
        line.push_str("  ");
        push_padded_right(&mut line, &lvl_s, col_level);
        line.push_str("  ");
        push_padded_left(&mut line, &r.mode, col_mode);
        line.push_str("  ");
        push_padded_left(&mut line, &r.last_played, col_last);
        out.push_str(line.trim_end());
    }

    out
}

struct CharFindMatches<'a> {
    equipped: Vec<(EquipSlot, &'a D2Item)>,
    merc: Vec<(Option<EquipSlot>, &'a D2Item)>,
    corpse: Vec<&'a D2Item>,
    stored: Vec<(&'static str, &'a D2Item)>,
}

impl CharFindMatches<'_> {
    fn is_empty(&self) -> bool {
        self.equipped.is_empty()
            && self.merc.is_empty()
            && self.corpse.is_empty()
            && self.stored.is_empty()
    }
}

fn collect_char_find_matches<'a>(
    char_data: &'a D2SStruct,
    norm_pattern: &str,
    char_resolver: &GameDataResolver<'_>,
) -> CharFindMatches<'a> {
    let cats = char_data.item_list.categorize();

    let mut equipped = Vec::new();
    for slot in EquipSlot::ALL {
        if let Some(&it) = cats.equipped.get(&slot)
            && item_matches_normalized(it, norm_pattern, char_resolver)
        {
            equipped.push((slot, it));
        }
    }

    let mut stored = Vec::new();
    for (label, bucket) in [
        ("[Inventory]", &cats.inventory),
        ("[Stash]", &cats.stash),
        ("[Cube]", &cats.cube),
        ("[Belt]", &cats.belt),
        ("[Cursor]", &cats.cursor),
    ] {
        for &it in bucket {
            if item_matches_normalized(it, norm_pattern, char_resolver) {
                stored.push((label, it));
            }
        }
    }

    let mut merc = Vec::new();
    if char_data.is_expansion()
        && char_data.has_mercenary()
        && let Some(merc_items) = &char_data.mercenary.items
    {
        for m_item in &merc_items.items {
            if item_matches_normalized(m_item, norm_pattern, char_resolver) {
                merc.push((equipped_slot(m_item), m_item));
            }
        }
    }

    let mut corpse = Vec::new();
    if char_data.corpse.has_corpse()
        && let Some(cd) = &char_data.corpse.corpse_data
    {
        for c_item in &cd.items.items {
            if item_matches_normalized(c_item, norm_pattern, char_resolver) {
                corpse.push(c_item);
            }
        }
    }

    CharFindMatches {
        equipped,
        merc,
        corpse,
        stored,
    }
}

/// Format matching items found in a character save file (`--find`).
#[must_use]
pub fn format_char_find(
    char_data: &D2SStruct,
    pattern: &str,
    resolver: &GameDataResolver<'_>,
    summary: bool,
) -> Option<String> {
    let norm_pattern = pattern.trim().to_lowercase();
    if norm_pattern.is_empty() {
        return None;
    }

    let version = char_data.version.or_default_d2r();
    let char_resolver = resolver.for_version(version);
    let matches = collect_char_find_matches(char_data, &norm_pattern, &char_resolver);
    if matches.is_empty() {
        return None;
    }

    let merc_level = if matches.merc.is_empty() {
        None
    } else {
        calculate_mercenary_stats(char_data, &char_resolver)
            .and_then(|ms| u32::try_from(ms.level).ok())
    };
    let char_level = Some(u32::from(char_data.char_level()));

    let raw_name = char_data.char_name();
    let char_name = raw_name.trim();
    let char_name = if char_name.is_empty() {
        "Unknown"
    } else {
        char_name
    };
    let char_class = char_resolver.get_localized_class_name(char_data.char_class());
    let header_mode = if summary { "Summary" } else { "Info" };

    let mut out = String::new();
    let _ = writeln!(
        out,
        "=== Diablo II Character {header_mode}: {char_name} ({char_class}, Level {}) ===",
        char_data.char_level()
    );

    if summary {
        if !matches.equipped.is_empty() {
            let _ = writeln!(out, "=== Equipped Gear ===");
            for (slot, it) in &matches.equipped {
                let _ = writeln!(
                    out,
                    "- {slot}: {}",
                    format_item_summary(it, &char_resolver, version, true, char_level)
                );
            }
        }
        if !matches.merc.is_empty() {
            let _ = writeln!(out, "=== Mercenary ===");
            let _ = writeln!(out, "Equipped:");
            for &(slot, m_it) in &matches.merc {
                out.push_str("  - ");
                if let Some(s) = slot {
                    let _ = write!(out, "{s}: ");
                }
                let _ = writeln!(
                    out,
                    "{}",
                    format_item_summary(m_it, &char_resolver, version, true, merc_level)
                );
            }
        }
        if !matches.corpse.is_empty() {
            let _ = writeln!(out, "=== Corpse ===");
            for c_it in &matches.corpse {
                let _ = writeln!(
                    out,
                    "- [Corpse] {}",
                    format_item_summary(c_it, &char_resolver, version, true, char_level)
                );
            }
        }
        if !matches.stored.is_empty() {
            let _ = writeln!(out, "=== Inventory & Stash ===");
            for (label, it) in &matches.stored {
                let _ = writeln!(
                    out,
                    "- {label} {}",
                    format_item_summary(it, &char_resolver, version, true, char_level)
                );
            }
        }
    } else {
        if !matches.equipped.is_empty() {
            let _ = writeln!(out, "=== Equipped Gear ===");
            for (slot, it) in &matches.equipped {
                let _ = writeln!(out, "--- Equipped: {slot} ---");
                write_item_info_to(
                    &mut out,
                    it,
                    &char_resolver,
                    "  ",
                    Some(version),
                    char_level,
                );
            }
        }
        if !matches.merc.is_empty() {
            let _ = writeln!(out, "=== Mercenary ===");
            for &(slot, m_it) in &matches.merc {
                match slot {
                    Some(s) => {
                        let _ = writeln!(out, "--- Mercenary: {s} ---");
                    }
                    None => {
                        let _ = writeln!(out, "--- Mercenary: Item ---");
                    }
                }
                write_item_info_to(
                    &mut out,
                    m_it,
                    &char_resolver,
                    "  ",
                    Some(version),
                    merc_level,
                );
            }
        }
        if !matches.corpse.is_empty() {
            let _ = writeln!(out, "=== Corpse ===");
            for c_it in &matches.corpse {
                let _ = writeln!(out, "--- Corpse Item ---");
                write_item_info_to(
                    &mut out,
                    c_it,
                    &char_resolver,
                    "  ",
                    Some(version),
                    char_level,
                );
            }
        }
        if !matches.stored.is_empty() {
            let _ = writeln!(out, "=== Inventory & Stash ===");
            for (label, it) in &matches.stored {
                let _ = writeln!(out, "--- {label} ---");
                write_item_info_to(
                    &mut out,
                    it,
                    &char_resolver,
                    "  ",
                    Some(version),
                    char_level,
                );
            }
        }
    }

    out.truncate(out.trim_end_matches('\n').len());
    Some(out)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::io::load_d2s;
    use crate::resolver::GameDataContext;

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn timestamp_and_duration_formatting() {
        assert_eq!(format_timestamp(0), "N/A");
        assert_eq!(format_timestamp(u32::MAX), "N/A");
        assert_eq!(format_timestamp(1_700_000_000), "2023-11-14 22:13:20 UTC");
        assert_eq!(format_duration(0), "0s");
        assert_eq!(format_duration(u32::MAX), "N/A");
        assert_eq!(format_duration(90_061), "1d 1h 1m 1s");
    }

    #[test]
    fn formats_sorc_summary_info_find_and_list() {
        let root = repo_root();
        let ctx = GameDataContext::load_from_dir(root.join("data"), "enUS").unwrap();
        let (sorc, _) = load_d2s(root.join("tests/fixtures/Sorc.d2s"), &ctx.game_data).unwrap();
        let resolver = ctx.resolver(sorc.version);

        let summary = format_char_summary(&sorc, &resolver);
        assert!(summary.contains("=== Diablo II Character Summary ==="));
        assert!(summary.contains("=== Equipped Gear ==="));

        let info = format_char_info(&sorc, &resolver);
        assert!(info.contains("=== Diablo II Character Info ==="));
        assert!(info.contains("=== Demon ==="));

        let found = format_char_find(&sorc, "stealth", &resolver, true);
        assert!(found.is_some());

        let table = format_char_list(&[CharListRow {
            name: sorc.char_name().into_owned(),
            class_name: resolver
                .get_localized_class_name(sorc.char_class())
                .to_owned(),
            level: sorc.char_level(),
            mode: format_char_status_summary(&sorc),
            last_played: format_timestamp(sorc.last_save_time()),
            sort_ts: sorc.last_save_time(),
        }]);
        assert!(table.contains("NAME") && table.contains("LAST PLAYED"));
    }
}
