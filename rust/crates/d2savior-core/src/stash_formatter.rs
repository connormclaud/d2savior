//! Full, summary, and search text formatting for Diablo II shared stash files.

use std::collections::HashMap;
use std::fmt::Write as _;

use crate::constants::{
    GEM_SLOT_ORDER, GEM_TYPE_NAMES, GemTier, MATERIAL_SLOT_ORDER, RUNE_SLOT_ORDER, StashTabType,
    gem_info_for_code, is_material_code, is_rune_code,
};
use crate::item::D2Item;
use crate::item_formatter::{format_item_info, format_item_summary, item_matches_pattern};
use crate::models::ItemCode;
use crate::resolver::GameDataResolver;
use crate::stash::SharedStash;
use crate::versions::SaveVersion;

fn append_counted_summaries(
    out: &mut String,
    items: &[&D2Item],
    resolver: &GameDataResolver<'_>,
    version: SaveVersion,
    include_properties: bool,
) {
    let mut item_counts: HashMap<String, usize> = HashMap::new();
    let mut item_order: Vec<String> = Vec::new();
    for &it in items {
        let summary = format_item_summary(it, resolver, version, include_properties, None);
        if let Some(count) = item_counts.get_mut(&summary) {
            *count += 1;
        } else {
            item_order.push(summary.clone());
            item_counts.insert(summary, 1);
        }
    }

    for summary in item_order {
        let count = item_counts[&summary];
        if count > 1 {
            let plural = if summary == "Jewel" {
                "Jewels"
            } else {
                summary.as_str()
            };
            let _ = writeln!(out, "  - {count}x {plural}");
        } else {
            let _ = writeln!(out, "  - {summary}");
        }
    }
}

/// Format detailed multi-line output for every tab and item in `stash`.
#[must_use]
pub fn format_stash_info(stash: &SharedStash, resolver: &GameDataResolver<'_>) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "=== Diablo II Shared Stash ===");
    let _ = writeln!(out, "Total Tabs: {}", stash.tab_count());
    out.push('\n');

    for (tab_idx, tab) in stash.tabs.iter().enumerate() {
        let _ = writeln!(out, "=== Tab {} ({}) ===", tab_idx + 1, tab.tab_type);
        if tab.gold != 0 {
            let _ = writeln!(out, "Gold: {}", tab.gold);
        }

        let items = tab.items();
        let version = if tab.item_format.is_valid() {
            tab.item_format
        } else {
            SaveVersion::D2R_1X
        };
        let tab_resolver = resolver.for_version(version);

        if tab.tab_type == StashTabType::Advanced {
            let active: Vec<&D2Item> = items
                .iter()
                .filter(|item| item.stash_stack_size() > 0)
                .collect();
            let _ = writeln!(out, "Total items: {}", active.len());
            for (item_idx, item) in active.into_iter().enumerate() {
                let _ = writeln!(out, "--- Item {item_idx} ---");
                let _ = writeln!(
                    out,
                    "{}",
                    format_item_info(item, &tab_resolver, "  ", Some(version), None)
                );
            }
        } else {
            let _ = writeln!(out, "Total items: {}", items.len());
            for (item_idx, item) in items.iter().enumerate() {
                let _ = writeln!(out, "--- Item {item_idx} ---");
                let _ = writeln!(
                    out,
                    "{}",
                    format_item_info(item, &tab_resolver, "  ", Some(version), None)
                );
            }
        }
        out.push('\n');
    }

    out.truncate(out.trim_end().len());
    out
}

/// Format compact summary of all tabs in `stash` (grouping currency runes/gems/materials).
#[must_use]
pub fn format_stash_summary(stash: &SharedStash, resolver: &GameDataResolver<'_>) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "=== Diablo II Shared Stash Summary ===");
    let _ = writeln!(out, "Total Tabs: {}", stash.tab_count());

    let tab_summaries: Vec<String> = stash
        .tabs
        .iter()
        .enumerate()
        .map(|(idx, tab)| format!("Tab {}: {}", idx + 1, tab.tab_type))
        .collect();
    let _ = writeln!(out, "Tabs: {}", tab_summaries.join(", "));
    out.push('\n');

    let slot_order_map: HashMap<ItemCode, usize> = GEM_SLOT_ORDER
        .iter()
        .chain(RUNE_SLOT_ORDER.iter())
        .chain(MATERIAL_SLOT_ORDER.iter())
        .enumerate()
        .map(|(idx, &code)| (code, idx))
        .collect();

    for (tab_idx, tab) in stash.tabs.iter().enumerate() {
        let _ = writeln!(out, "=== Tab {} ({}) ===", tab_idx + 1, tab.tab_type);
        if tab.gold != 0 {
            let _ = writeln!(out, "Gold: {}", tab.gold);
        }

        let items = tab.items();
        let version = if tab.item_format.is_valid() {
            tab.item_format
        } else {
            SaveVersion::D2R_1X
        };
        let cur_resolver = resolver.for_version(version);

        if tab.tab_type == StashTabType::Advanced {
            let mut active: Vec<&D2Item> = items
                .iter()
                .filter(|it| it.stash_stack_size() > 0)
                .collect();
            if active.is_empty() {
                let _ = writeln!(out, "  (empty)");
            } else {
                active.sort_by_key(|it| slot_order_map.get(&it.code()).copied().unwrap_or(9999));

                let mut runes_list = Vec::new();
                let mut materials_list = Vec::new();
                let mut other_list = Vec::new();
                let mut gem_stats: [(usize, usize, usize); 7] = [(0, 0, 0); 7]; // (p, f, o)

                for it in active {
                    let code = it.code();
                    let code_str = it.code_str();
                    let stack_size = usize::from(it.stash_stack_size());

                    if let Some((gem_family, tier)) = gem_info_for_code(code)
                        && let Some(idx) = GEM_TYPE_NAMES.iter().position(|&n| n == gem_family)
                    {
                        match tier {
                            GemTier::Perfect => gem_stats[idx].0 += stack_size,
                            GemTier::Flawless => gem_stats[idx].1 += stack_size,
                            GemTier::Ordinary => gem_stats[idx].2 += stack_size,
                        }
                    } else if is_rune_code(code) {
                        let display_name = cur_resolver.get_localized_rune_short_name(&code_str);
                        runes_list.push(format!("{display_name}: {stack_size}"));
                    } else if is_material_code(code) {
                        let raw_name = cur_resolver
                            .get_item(&code_str)
                            .map_or(code_str.as_ref(), |info| info.name.as_str());
                        let item_name = cur_resolver.get_localized_item_name(&code_str, raw_name);
                        materials_list.push(format!("{item_name}: {stack_size}"));
                    } else {
                        let raw_name = cur_resolver
                            .get_item(&code_str)
                            .map_or(code_str.as_ref(), |info| info.name.as_str());
                        let item_name = cur_resolver.get_localized_item_name(&code_str, raw_name);
                        other_list.push(format!("{item_name}: {stack_size}"));
                    }
                }

                let mut gems_list = Vec::new();
                for (idx, &g_type) in GEM_TYPE_NAMES.iter().enumerate() {
                    let (p, f, o) = gem_stats[idx];
                    if p > 0 || f > 0 || o > 0 {
                        let loc_g_type = cur_resolver.get_localized_gem_type_name(g_type);
                        gems_list.push(format!("{loc_g_type}: p {p}, f {f}, o {o}"));
                    }
                }

                if !runes_list.is_empty() {
                    let _ = writeln!(out, "  Runes: {}", runes_list.join(", "));
                }
                if !gems_list.is_empty() {
                    let _ = writeln!(
                        out,
                        "  Gems (p=perfect, f=flawless, o=other): {}",
                        gems_list.join(", ")
                    );
                }
                if !materials_list.is_empty() {
                    let _ = writeln!(out, "  Materials: {}", materials_list.join(", "));
                }
                if !other_list.is_empty() {
                    let _ = writeln!(out, "  Other: {}", other_list.join(", "));
                }
            }
        } else if items.is_empty() {
            let _ = writeln!(out, "  (empty)");
        } else {
            let refs: Vec<&D2Item> = items.iter().collect();
            append_counted_summaries(&mut out, &refs, &cur_resolver, version, false);
        }
        out.push('\n');
    }

    out.truncate(out.trim_end().len());
    out
}

/// Format matching items found in a shared stash file.
#[must_use]
pub fn format_stash_find(
    stash: &SharedStash,
    pattern: &str,
    resolver: &GameDataResolver<'_>,
    summary: bool,
) -> Option<String> {
    let mut tab_sections: Vec<String> = Vec::new();

    for (tab_idx, tab) in stash.tabs.iter().enumerate() {
        let version = if tab.item_format.is_valid() {
            tab.item_format
        } else {
            SaveVersion::D2R_1X
        };
        let tab_resolver = resolver.for_version(version);
        let is_advanced = tab.tab_type == StashTabType::Advanced;

        let matching: Vec<&D2Item> = tab
            .items()
            .iter()
            .filter(|it| !is_advanced || it.stash_stack_size() > 0)
            .filter(|it| item_matches_pattern(it, pattern, &tab_resolver))
            .collect();
        if matching.is_empty() {
            continue;
        }

        let mut sec = String::new();
        let _ = writeln!(sec, "=== Tab {} ({}) ===", tab_idx + 1, tab.tab_type);
        if summary {
            if is_advanced {
                for it in matching {
                    let _ = writeln!(
                        sec,
                        "  - {}",
                        format_item_summary(it, &tab_resolver, version, true, None)
                    );
                }
            } else {
                append_counted_summaries(&mut sec, &matching, &tab_resolver, version, true);
            }
        } else {
            for (item_idx, it) in matching.into_iter().enumerate() {
                let _ = writeln!(sec, "--- Item {item_idx} ---");
                let _ = writeln!(
                    sec,
                    "{}",
                    format_item_info(it, &tab_resolver, "  ", Some(version), None)
                );
            }
        }
        tab_sections.push(sec);
    }

    if tab_sections.is_empty() {
        return None;
    }

    let mut out = String::new();
    if summary {
        let _ = writeln!(out, "=== Diablo II Shared Stash Summary ===");
    } else {
        let _ = writeln!(out, "=== Diablo II Shared Stash ===");
    }
    for sec in tab_sections {
        out.push_str(&sec);
        out.push('\n');
    }
    out.truncate(out.trim_end().len());
    Some(out)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::io::{D2iContent, load_d2i};
    use crate::resolver::GameDataContext;

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    #[test]
    fn formats_shared_stash_fixture_summary_info_and_find() {
        let root = repo_root();
        let ctx = GameDataContext::load_from_dir(root.join("d2savior/data"), "enUS").unwrap();
        let (content, _) = load_d2i(
            root.join("tests/fixtures/ModernSharedStashSoftCoreV2.d2i"),
            &ctx.game_data,
        )
        .unwrap();
        let D2iContent::Stash(stash) = content else {
            panic!("expected SharedStash");
        };
        let resolver = ctx.resolver(SaveVersion::D2R_3X);

        let summary = format_stash_summary(&stash, &resolver);
        assert!(summary.contains("=== Diablo II Shared Stash Summary ==="));
        assert!(summary.contains("Runes:"));

        let info = format_stash_info(&stash, &resolver);
        assert!(info.contains("=== Diablo II Shared Stash ==="));
        assert!(info.contains("Total Tabs:"));

        let found = format_stash_find(&stash, "tal", &resolver, true);
        assert!(found.is_some());
    }
}
