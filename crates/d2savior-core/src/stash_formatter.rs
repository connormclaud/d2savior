//! Full, summary, and search text formatting for Diablo II shared stash files.

use std::collections::HashMap;
use std::fmt::Write as _;

use crate::constants::{
    GEM_SLOT_ORDER, GEM_TYPE_NAMES, GemTier, MATERIAL_SLOT_ORDER, RUNE_SLOT_ORDER, StashTabType,
    gem_info_for_code, is_material_code, is_rune_code,
};
use crate::item::D2Item;
use crate::item_formatter::{
    FindPattern, format_item_summary, item_matches_pattern, write_item_info_to,
};
use crate::models::ItemCode;
use crate::resolver::GameDataResolver;
use crate::stash::SharedStash;
use crate::versions::SaveVersion;

#[derive(Debug, Clone, Copy, Default)]
struct GemCounts {
    perfect: usize,
    flawless: usize,
    ordinary: usize,
}

/// Aggregated currency/stack counts extracted from an Advanced shared stash tab.
#[derive(Debug, Clone, Default)]
struct AdvancedTabSummary {
    runes: Vec<(String, usize)>,
    gems: Vec<(String, GemCounts)>,
    materials: Vec<(String, usize)>,
    other: Vec<(String, usize)>,
}

/// Deduplicated item summary line with occurrence count (preserving first-seen order).
#[derive(Debug, Clone)]
struct CountedSummary {
    summary: String,
    count: usize,
}

/// Matching items collected from a single shared stash tab for `--find`.
struct StashTabMatches<'a> {
    tab_idx: usize,
    tab_type: StashTabType,
    version: SaveVersion,
    items: Vec<&'a D2Item>,
}

fn collect_counted_summaries<'a>(
    items: impl IntoIterator<Item = &'a D2Item>,
    resolver: &GameDataResolver<'_>,
    version: SaveVersion,
    include_properties: bool,
) -> Vec<CountedSummary> {
    let mut item_counts: HashMap<String, usize> = HashMap::new();
    let mut item_order: Vec<String> = Vec::new();
    for it in items {
        let summary = format_item_summary(it, resolver, version, include_properties, None);
        if let Some(count) = item_counts.get_mut(&summary) {
            *count += 1;
        } else {
            item_order.push(summary.clone());
            item_counts.insert(summary, 1);
        }
    }
    item_order
        .into_iter()
        .map(|summary| {
            let count = item_counts[&summary];
            CountedSummary { summary, count }
        })
        .collect()
}

fn render_counted_summaries(out: &mut String, entries: &[CountedSummary]) {
    for entry in entries {
        if entry.count > 1 {
            let plural = if entry.summary == "Jewel" {
                "Jewels"
            } else {
                entry.summary.as_str()
            };
            let _ = writeln!(out, "  - {}x {plural}", entry.count);
        } else {
            let _ = writeln!(out, "  - {}", entry.summary);
        }
    }
}

fn collect_advanced_tab_summary(
    items: &[D2Item],
    resolver: &GameDataResolver<'_>,
    slot_order_map: &HashMap<ItemCode, usize>,
) -> Option<AdvancedTabSummary> {
    let mut active: Vec<&D2Item> = items
        .iter()
        .filter(|it| it.stash_stack_size() > 0)
        .collect();
    if active.is_empty() {
        return None;
    }
    active.sort_by_key(|it| {
        slot_order_map
            .get(&it.code())
            .copied()
            .unwrap_or(usize::MAX)
    });

    let mut summary = AdvancedTabSummary::default();
    let mut gem_stats = [GemCounts::default(); GEM_TYPE_NAMES.len()];

    for it in active {
        let code = it.code();
        let code_str = it.code_str();
        let stack_size = usize::from(it.stash_stack_size());

        if let Some((gem_family, tier)) = gem_info_for_code(code)
            && let Some(idx) = GEM_TYPE_NAMES.iter().position(|&n| n == gem_family)
        {
            match tier {
                GemTier::Perfect => gem_stats[idx].perfect += stack_size,
                GemTier::Flawless => gem_stats[idx].flawless += stack_size,
                GemTier::Ordinary => gem_stats[idx].ordinary += stack_size,
            }
        } else if is_rune_code(code) {
            let display_name = resolver.get_localized_rune_short_name(&code_str);
            summary.runes.push((display_name.to_owned(), stack_size));
        } else if is_material_code(code) {
            let item_name = localized_base_name(&code_str, resolver);
            summary.materials.push((item_name.to_owned(), stack_size));
        } else {
            let item_name = localized_base_name(&code_str, resolver);
            summary.other.push((item_name.to_owned(), stack_size));
        }
    }

    for (idx, &g_type) in GEM_TYPE_NAMES.iter().enumerate() {
        let counts = gem_stats[idx];
        if counts.perfect > 0 || counts.flawless > 0 || counts.ordinary > 0 {
            let loc_g_type = resolver.get_localized_gem_type_name(g_type);
            summary.gems.push((loc_g_type.to_owned(), counts));
        }
    }

    Some(summary)
}

fn render_advanced_tab_summary(out: &mut String, summary: &AdvancedTabSummary) {
    if !summary.runes.is_empty() {
        let runes: Vec<String> = summary
            .runes
            .iter()
            .map(|(n, c)| format!("{n}: {c}"))
            .collect();
        let _ = writeln!(out, "  Runes: {}", runes.join(", "));
    }
    if !summary.gems.is_empty() {
        let gems: Vec<String> = summary
            .gems
            .iter()
            .map(|(n, c)| format!("{n}: p {}, f {}, o {}", c.perfect, c.flawless, c.ordinary))
            .collect();
        let _ = writeln!(
            out,
            "  Gems (p=perfect, f=flawless, o=other): {}",
            gems.join(", ")
        );
    }
    if !summary.materials.is_empty() {
        let mats: Vec<String> = summary
            .materials
            .iter()
            .map(|(n, c)| format!("{n}: {c}"))
            .collect();
        let _ = writeln!(out, "  Materials: {}", mats.join(", "));
    }
    if !summary.other.is_empty() {
        let other: Vec<String> = summary
            .other
            .iter()
            .map(|(n, c)| format!("{n}: {c}"))
            .collect();
        let _ = writeln!(out, "  Other: {}", other.join(", "));
    }
}

fn collect_stash_find_matches<'a>(
    stash: &'a SharedStash,
    pattern: &FindPattern,
    resolver: &GameDataResolver<'_>,
    tab_num: Option<usize>,
) -> Vec<StashTabMatches<'a>> {
    if pattern.is_empty() {
        return Vec::new();
    }
    let filter_idx = match tab_num {
        Some(n) => match n.checked_sub(1) {
            Some(i) => Some(i),
            None => return Vec::new(),
        },
        None => None,
    };

    let mut matched_tabs = Vec::new();
    for (tab_idx, tab) in stash.tabs.iter().enumerate() {
        if let Some(target) = filter_idx
            && tab_idx != target
        {
            continue;
        }
        let version = tab.item_format.or_default_d2r();
        let tab_resolver = resolver.for_version(version);
        let is_advanced = tab.tab_type == StashTabType::Advanced;

        let items: Vec<&D2Item> = tab
            .items()
            .iter()
            .filter(|it| !is_advanced || it.stash_stack_size() > 0)
            .filter(|it| item_matches_pattern(it, pattern, &tab_resolver))
            .collect();
        if !items.is_empty() {
            matched_tabs.push(StashTabMatches {
                tab_idx,
                tab_type: tab.tab_type,
                version,
                items,
            });
        }
    }
    matched_tabs
}

fn localized_base_name<'a>(code_str: &'a str, resolver: &GameDataResolver<'a>) -> &'a str {
    let raw_name = resolver
        .get_item(code_str)
        .map_or(code_str, |info| info.name.as_str());
    resolver.get_localized_item_name(code_str, raw_name)
}

fn write_stash_tab_info(
    out: &mut String,
    tab_idx: usize,
    tab: &crate::stash::StashTab,
    resolver: &GameDataResolver<'_>,
) {
    let _ = writeln!(out, "=== Tab {} ({}) ===", tab_idx + 1, tab.tab_type);
    if tab.gold != 0 {
        let _ = writeln!(out, "Gold: {}", tab.gold);
    }

    let version = tab.item_format.or_default_d2r();
    let tab_resolver = resolver.for_version(version);
    let is_advanced = tab.tab_type == StashTabType::Advanced;

    let visible: Vec<&D2Item> = tab
        .items()
        .iter()
        .filter(|item| !is_advanced || item.stash_stack_size() > 0)
        .collect();
    let _ = writeln!(out, "Total items: {}", visible.len());
    for (item_idx, item) in visible.into_iter().enumerate() {
        let _ = writeln!(out, "--- Item {item_idx} ---");
        write_item_info_to(out, item, &tab_resolver, "  ", Some(version), None);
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
        write_stash_tab_info(&mut out, tab_idx, tab, resolver);
        out.push('\n');
    }

    out.truncate(out.trim_end_matches('\n').len());
    out
}

/// Format detailed multi-line output for a single 1-based tab in `stash`.
///
/// Returns `None` if `tab_num` is `0` or exceeds `stash.tab_count()`.
#[must_use]
pub fn format_stash_tab_info(
    stash: &SharedStash,
    tab_num: usize,
    resolver: &GameDataResolver<'_>,
) -> Option<String> {
    let tab_idx = tab_num.checked_sub(1)?;
    let tab = stash.tabs.get(tab_idx)?;

    let mut out = String::new();
    let _ = writeln!(out, "=== Diablo II Shared Stash ===");
    write_stash_tab_info(&mut out, tab_idx, tab, resolver);
    out.truncate(out.trim_end_matches('\n').len());
    Some(out)
}

fn build_advanced_slot_order_map() -> HashMap<ItemCode, usize> {
    GEM_SLOT_ORDER
        .iter()
        .chain(RUNE_SLOT_ORDER.iter())
        .chain(MATERIAL_SLOT_ORDER.iter())
        .enumerate()
        .map(|(idx, &code)| (code, idx))
        .collect()
}

fn write_stash_tab_summary(
    out: &mut String,
    tab_idx: usize,
    tab: &crate::stash::StashTab,
    resolver: &GameDataResolver<'_>,
    slot_order_map: &HashMap<ItemCode, usize>,
    include_properties: bool,
) {
    let _ = writeln!(out, "=== Tab {} ({}) ===", tab_idx + 1, tab.tab_type);
    if tab.gold != 0 {
        let _ = writeln!(out, "Gold: {}", tab.gold);
    }

    let items = tab.items();
    let version = tab.item_format.or_default_d2r();
    let cur_resolver = resolver.for_version(version);

    if tab.tab_type == StashTabType::Advanced {
        match collect_advanced_tab_summary(items, &cur_resolver, slot_order_map) {
            None => {
                let _ = writeln!(out, "  (empty)");
            }
            Some(summary) => render_advanced_tab_summary(out, &summary),
        }
    } else if items.is_empty() {
        let _ = writeln!(out, "  (empty)");
    } else {
        let entries =
            collect_counted_summaries(items.iter(), &cur_resolver, version, include_properties);
        render_counted_summaries(out, &entries);
    }
}

/// Format compact summary of all tabs in `stash` (grouping currency runes/gems/materials).
#[must_use]
pub fn format_stash_summary(stash: &SharedStash, resolver: &GameDataResolver<'_>) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "=== Diablo II Shared Stash Summary ===");
    let _ = writeln!(out, "Total Tabs: {}", stash.tab_count());

    out.push_str("Tabs: ");
    for (idx, tab) in stash.tabs.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        let _ = write!(out, "Tab {}: {}", idx + 1, tab.tab_type);
    }
    out.push_str("\n\n");

    let has_advanced = stash
        .tabs
        .iter()
        .any(|t| t.tab_type == StashTabType::Advanced);
    let slot_order_map = if has_advanced {
        build_advanced_slot_order_map()
    } else {
        HashMap::new()
    };

    for (tab_idx, tab) in stash.tabs.iter().enumerate() {
        write_stash_tab_summary(&mut out, tab_idx, tab, resolver, &slot_order_map, false);
        out.push('\n');
    }

    out.truncate(out.trim_end_matches('\n').len());
    out
}

/// Format summary of a single 1-based tab in `stash`, including item properties on normal tabs
/// (matching character inventory summary detail).
///
/// Returns `None` if `tab_num` is `0` or exceeds `stash.tab_count()`.
#[must_use]
pub fn format_stash_tab_summary(
    stash: &SharedStash,
    tab_num: usize,
    resolver: &GameDataResolver<'_>,
) -> Option<String> {
    let tab_idx = tab_num.checked_sub(1)?;
    let tab = stash.tabs.get(tab_idx)?;

    let slot_order_map = if tab.tab_type == StashTabType::Advanced {
        build_advanced_slot_order_map()
    } else {
        HashMap::new()
    };

    let mut out = String::new();
    let _ = writeln!(out, "=== Diablo II Shared Stash Summary ===");
    write_stash_tab_summary(&mut out, tab_idx, tab, resolver, &slot_order_map, true);
    out.truncate(out.trim_end_matches('\n').len());
    Some(out)
}

fn format_stash_find_filtered(
    stash: &SharedStash,
    pattern: &FindPattern,
    resolver: &GameDataResolver<'_>,
    summary: bool,
    tab_num: Option<usize>,
) -> Option<String> {
    let matched_tabs = collect_stash_find_matches(stash, pattern, resolver, tab_num);
    if matched_tabs.is_empty() {
        return None;
    }

    let mut out = String::new();
    if summary {
        let _ = writeln!(out, "=== Diablo II Shared Stash Summary ===");
    } else {
        let _ = writeln!(out, "=== Diablo II Shared Stash ===");
    }
    for m in matched_tabs {
        let tab_resolver = resolver.for_version(m.version);
        let is_advanced = m.tab_type == StashTabType::Advanced;
        let _ = writeln!(out, "=== Tab {} ({}) ===", m.tab_idx + 1, m.tab_type);
        if summary {
            if is_advanced {
                for it in m.items {
                    let _ = writeln!(
                        out,
                        "  - {}",
                        format_item_summary(it, &tab_resolver, m.version, true, None)
                    );
                }
            } else {
                let entries = collect_counted_summaries(m.items, &tab_resolver, m.version, true);
                render_counted_summaries(&mut out, &entries);
            }
        } else {
            for (item_idx, it) in m.items.into_iter().enumerate() {
                let _ = writeln!(out, "--- Item {item_idx} ---");
                write_item_info_to(&mut out, it, &tab_resolver, "  ", Some(m.version), None);
            }
        }
        out.push('\n');
    }
    out.truncate(out.trim_end_matches('\n').len());
    Some(out)
}

/// Format matching items found in a shared stash file.
#[must_use]
pub fn format_stash_find(
    stash: &SharedStash,
    pattern: &FindPattern,
    resolver: &GameDataResolver<'_>,
    summary: bool,
) -> Option<String> {
    format_stash_find_filtered(stash, pattern, resolver, summary, None)
}

/// Format matching items found in a single 1-based tab of a shared stash file.
#[must_use]
pub fn format_stash_tab_find(
    stash: &SharedStash,
    tab_num: usize,
    pattern: &FindPattern,
    resolver: &GameDataResolver<'_>,
    summary: bool,
) -> Option<String> {
    format_stash_find_filtered(stash, pattern, resolver, summary, Some(tab_num))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::io::load_d2i;
    use crate::resolver::GameDataContext;

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn formats_shared_stash_fixture_summary_info_and_find() {
        let root = repo_root();
        let ctx = GameDataContext::load_from_dir(root.join("data"), "enUS").unwrap();
        let (content, _) = load_d2i(
            root.join("tests/fixtures/ModernSharedStashSoftCoreV2.d2i"),
            &ctx.game_data,
        )
        .unwrap();
        let stash = content.into_stash().expect("expected SharedStash");
        let resolver = ctx.resolver(SaveVersion::D2R_3X);

        let summary = format_stash_summary(&stash, &resolver);
        assert!(summary.contains("=== Diablo II Shared Stash Summary ==="));
        assert!(summary.contains("Runes:"));

        let info = format_stash_info(&stash, &resolver);
        assert!(info.contains("=== Diablo II Shared Stash ==="));
        assert!(info.contains("Total Tabs:"));

        let pat = FindPattern::new("tal").unwrap();
        let found = format_stash_find(&stash, &pat, &resolver, true);
        assert!(found.is_some());

        let tab5_summary = format_stash_tab_summary(&stash, 5, &resolver).unwrap();
        assert!(tab5_summary.contains("=== Tab 5 (Normal) ==="));
        assert!(!tab5_summary.contains("=== Tab 1"));
        assert!(tab5_summary.contains("+77 to Attack Rating"));

        let tab5_info = format_stash_tab_info(&stash, 5, &resolver).unwrap();
        assert!(tab5_info.contains("=== Tab 5 (Normal) ==="));
        assert!(!tab5_info.contains("=== Tab 1"));

        let tab5_find = format_stash_tab_find(
            &stash,
            5,
            &FindPattern::new("balance").unwrap(),
            &resolver,
            true,
        );
        assert!(tab5_find.is_some());
        let tab1_find = format_stash_tab_find(
            &stash,
            1,
            &FindPattern::new("Large Charm").unwrap(),
            &resolver,
            true,
        );
        assert!(tab1_find.is_none());

        assert!(format_stash_tab_summary(&stash, 0, &resolver).is_none());
        assert!(format_stash_tab_summary(&stash, stash.tab_count() + 1, &resolver).is_none());
        assert!(format_stash_tab_info(&stash, 0, &resolver).is_none());
        assert!(format_stash_tab_info(&stash, stash.tab_count() + 1, &resolver).is_none());
    }
}
