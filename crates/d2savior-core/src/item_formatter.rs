//! Text formatting and pattern matching for Diablo II items and item properties.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use regex::{Regex, RegexBuilder};

use crate::enums::{EquipSlot, ItemLocation, ItemQuality, StatId};
use crate::item::{D2Item, ExtItemInfo, ItemFlags, QualityData, TypeSpecificInfo};
use crate::property::{TemplateArg, format_modifier_template, format_property};
use crate::property_list::{ParsedProperty, PropertyList};
use crate::resolver::GameDataResolver;
use crate::stats::{
    SummaryPropKey, aggregate_summary_properties, calculate_effective_defence,
    collect_item_properties, extract_grouped_damage_values,
};
use crate::versions::SaveVersion;

struct ElementalTemplate {
    single_key: &'static str,
    single_fallback: &'static str,
    range_key: &'static str,
    range_fallback: &'static str,
}

const fn elemental_template(min_id: StatId) -> Option<ElementalTemplate> {
    match min_id {
        StatId::FIRE_MIN_DAM => Some(ElementalTemplate {
            single_key: "strModFireDamage",
            single_fallback: "%+d fire damage",
            range_key: "strModFireDamageRange",
            range_fallback: "Adds %d-%d fire damage",
        }),
        StatId::LIGHT_MIN_DAM => Some(ElementalTemplate {
            single_key: "strModLightningDamage",
            single_fallback: "%+d lightning damage",
            range_key: "strModLightningDamageRange",
            range_fallback: "Adds %d-%d lightning damage",
        }),
        StatId::MAGIC_MIN_DAM => Some(ElementalTemplate {
            single_key: "strModMagicDamage",
            single_fallback: "%+d magic damage",
            range_key: "strModMagicDamageRange",
            range_fallback: "Adds %d-%d magic damage",
        }),
        StatId::COLD_MIN_DAM => Some(ElementalTemplate {
            single_key: "strModColdDamage",
            single_fallback: "%+d cold damage",
            range_key: "strModColdDamageRange",
            range_fallback: "Adds %d-%d cold damage",
        }),
        StatId::POISON_MIN_DAM => Some(ElementalTemplate {
            single_key: "strModPoisonDamage",
            single_fallback: "%+d poison damage over %d seconds",
            range_key: "strModPoisonDamageRange",
            range_fallback: "Adds %d-%d poison damage over %d seconds",
        }),
        _ => None,
    }
}

/// Return the localized display name of `item` (including runeword, unique, set, magic, rare,
/// crafted, superior, and low-quality prefixes/suffixes).
#[must_use]
pub fn get_item_display_name(item: &D2Item, resolver: &GameDataResolver<'_>) -> String {
    let code = item.code_str();
    let type_name = if code.is_empty() {
        "Unknown"
    } else {
        code.as_ref()
    };

    let raw_name = resolver
        .get_item(type_name)
        .map_or(type_name, |info| info.name.as_str());
    let base_item_name = resolver.get_localized_item_name(type_name, raw_name);

    if let Some(ext) = item.ext_info() {
        if ext.rune_id.is_some() {
            let rw_name = resolver.get_localized_runeword_name(ext.rune_word_id());
            if !rw_name.is_empty() {
                return format!("{rw_name} ({base_item_name})");
            }
        }
        if let Some(unique_id) = ext.unique_id() {
            let u_name = resolver.get_localized_unique_name(unique_id);
            if !u_name.is_empty() {
                return format!("{u_name} ({base_item_name})");
            }
        }
        if let Some(set_id) = ext.set_id() {
            let s_name = resolver.get_localized_set_name(set_id);
            if !s_name.is_empty() {
                return format!("{s_name} ({base_item_name})");
            }
        }
        match (item.quality(None), &ext.quality_data) {
            (ItemQuality::Magic, QualityData::Magic { prefix, suffix }) => {
                let prefix_str = if *prefix != 0 {
                    resolver.get_localized_magic_prefix(*prefix)
                } else {
                    ""
                };
                let suffix_str = if *suffix != 0 {
                    resolver.get_localized_magic_suffix(*suffix)
                } else {
                    ""
                };
                let mut out = String::new();
                for part in [prefix_str, base_item_name, suffix_str] {
                    if !part.is_empty() {
                        if !out.is_empty() {
                            out.push(' ');
                        }
                        out.push_str(part);
                    }
                }
                if !out.is_empty() {
                    return out;
                }
            }
            (ItemQuality::Rare, qd) => {
                let rare_pfx = resolver.get_localized_quality_name("Rare");
                if let QualityData::Rare(pair) = qd {
                    let rare_name = resolver
                        .get_localized_rare_name(u16::from(pair.name_1), u16::from(pair.name_2));
                    if !rare_name.is_empty() {
                        return format!("{rare_name} ({rare_pfx} {base_item_name})");
                    }
                }
                return format!("{rare_pfx} {base_item_name}");
            }
            (ItemQuality::Crafted, qd) => {
                let crafted_pfx = resolver.get_localized_quality_name("Crafted");
                if let QualityData::Crafted(pair) = qd {
                    let craft_name = resolver
                        .get_localized_rare_name(u16::from(pair.name_1), u16::from(pair.name_2));
                    if !craft_name.is_empty() {
                        return format!("{craft_name} ({crafted_pfx} {base_item_name})");
                    }
                }
                return format!("{crafted_pfx} {base_item_name}");
            }
            (ItemQuality::High, _) => {
                let sup_pfx = resolver.get_localized_quality_name("Superior");
                return format!("{sup_pfx} {base_item_name}");
            }
            (ItemQuality::Low, _) => {
                let low_pfx = resolver.get_localized_quality_name("Low Quality");
                return format!("{low_pfx} {base_item_name}");
            }
            _ => {}
        }
    }

    base_item_name.to_owned()
}

/// Canonical item identity for optimizer deduplication: strips base-item suffixes
/// from runewords, uniques, and sets, and omits ethereal markers.
#[must_use]
pub fn get_item_canonical_name(item: &D2Item, resolver: &GameDataResolver<'_>) -> String {
    if let Some(ext) = item.ext_info() {
        if ext.rune_id.is_some() {
            let rw_name = resolver.get_localized_runeword_name(ext.rune_word_id());
            if !rw_name.is_empty() {
                return rw_name.to_owned();
            }
        }
        if let Some(unique_id) = ext.unique_id() {
            let u_name = resolver.get_localized_unique_name(unique_id);
            if !u_name.is_empty() {
                return u_name.to_owned();
            }
        }
        if let Some(set_id) = ext.set_id() {
            let s_name = resolver.get_localized_set_name(set_id);
            if !s_name.is_empty() {
                return s_name.to_owned();
            }
        }
    }
    get_item_display_name(item, resolver)
}

/// Compiled item-find pattern using `regex` (`rg`) syntax, case-insensitive by default.
#[derive(Debug, Clone)]
pub struct FindPattern {
    regex: Option<Regex>,
}

impl FindPattern {
    /// Compile a find pattern using Rust `regex` syntax (the same syntax as `rg`).
    ///
    /// Matching is case-insensitive by default and can be overridden inline (e.g. `(?-i)`).
    /// Empty or whitespace-only patterns match nothing.
    pub fn new(pattern: &str) -> Result<Self, regex::Error> {
        if pattern.trim().is_empty() {
            return Ok(Self { regex: None });
        }
        let regex = RegexBuilder::new(pattern).case_insensitive(true).build()?;
        Ok(Self { regex: Some(regex) })
    }

    /// Return `true` if the pattern is empty and cannot match any item.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.regex.is_none()
    }

    /// Return `true` if `text` matches this pattern.
    #[must_use]
    pub fn is_match(&self, text: &str) -> bool {
        self.regex.as_ref().is_some_and(|re| re.is_match(text))
    }
}

/// Return `true` if `item` or any of its socketed items match `pattern`.
#[must_use]
pub(crate) fn item_matches_pattern(
    item: &D2Item,
    pattern: &FindPattern,
    resolver: &GameDataResolver<'_>,
) -> bool {
    if pattern.is_empty() {
        return false;
    }

    if pattern.is_match(&get_item_display_name(item, resolver)) {
        return true;
    }

    item.gem_items
        .iter()
        .any(|gem| pattern.is_match(&get_item_display_name(gem, resolver)))
}

struct GroupedReplacements {
    by_stat: HashMap<StatId, usize>,
    texts: Vec<Option<String>>,
}

impl GroupedReplacements {
    fn take_for(&mut self, stat_id: StatId) -> Option<Option<String>> {
        let &slot = self.by_stat.get(&stat_id)?;
        Some(self.texts[slot].take())
    }
}

fn extract_grouped_replacements(
    parsed_props: &[ParsedProperty],
    resolver: &GameDataResolver<'_>,
) -> GroupedReplacements {
    let grouped = extract_grouped_damage_values(parsed_props);
    let mut by_stat: HashMap<StatId, usize> = HashMap::new();
    let mut texts: Vec<Option<String>> = Vec::new();

    for entry in grouped.elemental {
        let Some(tpl) = elemental_template(entry.min_id) else {
            continue;
        };
        let formatted = if entry.d_min == entry.d_max {
            let args_2 = [
                TemplateArg::Int(entry.d_min),
                TemplateArg::Int(entry.seconds.unwrap_or(0)),
            ];
            let args = if entry.seconds.is_some() {
                &args_2[..]
            } else {
                &args_2[..1]
            };
            format_modifier_template(
                resolver,
                Some(tpl.single_key),
                tpl.single_fallback,
                args,
                true,
            )
        } else {
            let args_3 = [
                TemplateArg::Int(entry.d_min),
                TemplateArg::Int(entry.d_max),
                TemplateArg::Int(entry.seconds.unwrap_or(0)),
            ];
            let args = if entry.seconds.is_some() {
                &args_3[..]
            } else {
                &args_3[..2]
            };
            format_modifier_template(
                resolver,
                Some(tpl.range_key),
                tpl.range_fallback,
                args,
                false,
            )
        };
        let slot = texts.len();
        texts.push(Some(formatted));
        for sid in entry.present_ids {
            by_stat.insert(sid, slot);
        }
    }

    if let Some(ed) = grouped.equal_enhanced_damage {
        let ed_str = format_modifier_template(
            resolver,
            Some("strModEnhancedDamage"),
            "%+d%% Enhanced Damage",
            &[TemplateArg::Int(ed)],
            true,
        );
        let slot = texts.len();
        texts.push(Some(ed_str));
        for sid in grouped.ed_present_ids {
            by_stat.insert(sid, slot);
        }
    }

    GroupedReplacements { by_stat, texts }
}

fn format_raw_fallback(stat_id: StatId, raw_val: i64, params: &[i64]) -> String {
    if !params.is_empty() {
        format!("ID {}: raw={raw_val}, params={params:?}", stat_id.raw())
    } else {
        format!("ID {}: {raw_val}", stat_id.raw())
    }
}

/// Format parsed property entries into display lines, grouping paired elemental/ED stats.
#[must_use]
pub(crate) fn format_property_entries(
    parsed_props: &[ParsedProperty],
    resolver: &GameDataResolver<'_>,
    char_level: Option<u32>,
) -> Vec<String> {
    let mut elem_replacements = extract_grouped_replacements(parsed_props, resolver);
    let mut result = Vec::new();

    for prop in parsed_props {
        if let Some(maybe_text) = elem_replacements.take_for(prop.stat_id) {
            if let Some(text) = maybe_text {
                result.push(text);
            }
            continue;
        }
        let formatted = format_property(prop.stat_id, &prop.params, resolver, char_level);
        if !formatted.is_empty() {
            result.push(formatted);
        } else {
            result.push(format_raw_fallback(prop.stat_id, prop.value, &prop.params));
        }
    }
    result
}

fn format_parsed_properties(
    prop_list: Option<&PropertyList>,
    resolver: &GameDataResolver<'_>,
    version: SaveVersion,
    char_level: Option<u32>,
) -> Vec<String> {
    let Some(pl) = prop_list.filter(|p| !p.properties.is_empty()) else {
        return Vec::new();
    };
    let parsed = pl.parsed_properties_for(version, resolver.data());
    format_property_entries(&parsed, resolver, char_level)
}

/// Format summary properties with numeric stat stacking and resistance/damage collapsing.
#[must_use]
pub fn format_summary_properties(
    parsed_props: &[ParsedProperty],
    resolver: &GameDataResolver<'_>,
    char_level: Option<u32>,
) -> Vec<String> {
    if parsed_props.is_empty() {
        return Vec::new();
    }

    let agg = aggregate_summary_properties(parsed_props, resolver);
    let mut elem_replacements = extract_grouped_replacements(parsed_props, resolver);

    let mut result = Vec::new();
    let mut all_res_inserted = false;
    let mut emitted_dmg_pairs: HashSet<SummaryPropKey> = HashSet::new();

    for &key in &agg.ordered_keys {
        let Some(params) = agg.aggregated.get(&key) else {
            continue;
        };
        let Some(&prop_id) = agg.prop_id_map.get(&key) else {
            continue;
        };

        if let Some(maybe_text) = elem_replacements.take_for(prop_id) {
            if let Some(text) = maybe_text {
                result.push(text);
            }
            continue;
        }

        if let Some(&(partner_key, d_min, d_max)) = agg.dmg_pair_map.get(&key) {
            if emitted_dmg_pairs.insert(key) {
                emitted_dmg_pairs.insert(partner_key);
                result.push(format_modifier_template(
                    resolver,
                    Some("strModMinDamageRange"),
                    "Adds %d-%d damage",
                    &[TemplateArg::Int(d_min), TemplateArg::Int(d_max)],
                    false,
                ));
            }
            continue;
        }

        if agg.min_all_res > 0 && agg.res_keys.contains(&key) {
            if !all_res_inserted {
                all_res_inserted = true;
                result.push(format_modifier_template(
                    resolver,
                    Some("strModAllResistances"),
                    "All Resistances %+d",
                    &[TemplateArg::Int(agg.min_all_res)],
                    true,
                ));
            }
            let Some(&val) = params.first() else {
                continue;
            };
            if val > agg.min_all_res {
                let excess = val - agg.min_all_res;
                let formatted_excess = format_property(prop_id, &[excess], resolver, char_level);
                if !formatted_excess.is_empty() {
                    result.push(formatted_excess);
                }
            }
            continue;
        }

        let formatted = format_property(prop_id, params, resolver, char_level);
        if !formatted.is_empty() {
            result.push(formatted);
        } else if params.len() > 1 {
            let raw_val = agg.raw_val_map.get(&key).copied().unwrap_or(params[0]);
            result.push(format_raw_fallback(prop_id, raw_val, params));
        } else if let Some(&p0) = params.first() {
            result.push(format!("ID {}: {p0}", prop_id.raw()));
        } else {
            let raw_val = agg.raw_val_map.get(&key).copied().unwrap_or(0);
            result.push(format!("ID {}: {raw_val}", prop_id.raw()));
        }
    }

    result
}

/// Format a single-line item summary (name, `[meta tags]`, `(aggregated properties)`).
#[must_use]
pub fn format_item_summary(
    item: &D2Item,
    resolver: &GameDataResolver<'_>,
    version: SaveVersion,
    include_properties: bool,
    char_level: Option<u32>,
) -> String {
    if let Some(gold) = item.item_info().and_then(|i| i.gold) {
        return format!("Gold: {}", gold.quantity);
    }

    let title = get_item_display_name(item, resolver);
    let tp = item.type_specific_info();
    let need_parsed = tp.is_some_and(|t| include_properties || t.defence.is_some());
    let all_parsed = if need_parsed {
        collect_item_properties(item, resolver, version, None, true)
    } else {
        Vec::new()
    };

    let mut meta_tags: Vec<String> = Vec::new();
    if let Some(t) = tp {
        if t.defence.is_some() {
            let effective_def = calculate_effective_defence(
                t.defence_value(resolver.data()),
                &all_parsed,
                None,
                None,
            );
            meta_tags.push(format!("Def: {effective_def}"));
        }
        let sockets = t.total_sockets();
        if sockets > 0 {
            meta_tags.push(format!("Sockets: {sockets}"));
        }
    }
    if item.is_ethereal() {
        meta_tags.push("Eth".to_owned());
    }
    if item.flags.contains(ItemFlags::DISABLED) {
        meta_tags.push("Broken".to_owned());
    }
    let stack_size = item.stash_stack_size();
    if stack_size > 1 {
        meta_tags.push(format!("x{stack_size}"));
    } else if let Some(qty) = tp.and_then(|t| t.quantity).filter(|&q| q > 1) {
        meta_tags.push(format!("Qty: {qty}"));
    }

    if !item.gem_items.is_empty() {
        let socketed: Vec<String> = item
            .gem_items
            .iter()
            .map(|gem| get_item_display_name(gem, resolver))
            .collect();
        meta_tags.push(format!("Socketed: {}", socketed.join("+")));
    }

    let props = if include_properties && tp.is_some() {
        format_summary_properties(&all_parsed, resolver, char_level)
    } else {
        Vec::new()
    };

    let mut out = title;
    if !meta_tags.is_empty() {
        let _ = write!(out, " [{}]", meta_tags.join(", "));
    }
    if !props.is_empty() {
        let _ = write!(out, " ({})", props.join(", "));
    }
    out
}

fn push_line(out: &mut String, line: impl std::fmt::Display) {
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    let _ = write!(out, "{line}");
}

fn write_labeled_id(out: &mut String, indent: &str, label: &str, item_id: u16, name: &str) {
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    if name.is_empty() {
        let _ = write!(out, "{indent}{label}: {item_id}");
    } else {
        let _ = write!(out, "{indent}{label}: {item_id} ({name})");
    }
}

fn write_prop_section(out: &mut String, indent: &str, heading: &str, props: &[String]) {
    if props.is_empty() {
        return;
    }
    push_line(out, format_args!("{indent}{heading}:"));
    for p in props {
        push_line(out, format_args!("{indent}  - {p}"));
    }
}

fn write_item_header(
    out: &mut String,
    item: &D2Item,
    resolver: &GameDataResolver<'_>,
    indent: &str,
) {
    let raw_code = item.code();
    let raw_bytes = raw_code.as_bytes();
    let type_name_cow = match std::str::from_utf8(raw_bytes) {
        Ok(s) if s.is_ascii() => std::borrow::Cow::Borrowed(s),
        _ => std::borrow::Cow::Owned(
            raw_bytes
                .iter()
                .map(|&b| {
                    if b.is_ascii() {
                        char::from(b)
                    } else {
                        '\u{FFFD}'
                    }
                })
                .collect(),
        ),
    };
    let type_name = if item.item_info().is_none() && !item.is_ear() {
        "Unknown"
    } else {
        type_name_cow.as_ref()
    };

    let (item_full_name, req_level) = resolver
        .get_item(type_name.trim())
        .map_or(("", 0i32), |info| (info.name.as_str(), info.levelreq));

    if item_full_name.is_empty() {
        push_line(out, format_args!("{indent}Type: {type_name}"));
    } else {
        push_line(
            out,
            format_args!("{indent}Type: {type_name} ({item_full_name})"),
        );
    }
    if req_level > 0 {
        push_line(out, format_args!("{indent}Required Level: {req_level}"));
    }

    if item.location == ItemLocation::Equipped {
        let slot = EquipSlot::from(item.position);
        if !matches!(slot, EquipSlot::Unknown(_)) {
            push_line(
                out,
                format_args!(
                    "{indent}Location: {}, Position: {} ({slot})",
                    item.location, item.position
                ),
            );
        } else {
            push_line(
                out,
                format_args!(
                    "{indent}Location: {}, Position: {}",
                    item.location, item.position
                ),
            );
        }
    } else {
        push_line(
            out,
            format_args!(
                "{indent}Location: {}, Position: {}",
                item.location, item.position
            ),
        );
    }

    push_line(
        out,
        format_args!(
            "{indent}Column: {}, Row: {}, StoredIn: {}",
            item.column, item.row, item.stored_in
        ),
    );
    push_line(out, format_args!("{indent}Quality: {}", item.quality(None)));

    let flags = item.flags.labels();
    if !flags.is_empty() {
        push_line(out, format_args!("{indent}Flags: {}", flags.join(", ")));
    }
}

fn write_runeword_runes(
    out: &mut String,
    item: &D2Item,
    resolver: &GameDataResolver<'_>,
    indent: &str,
) {
    let mut rune_names = Vec::new();
    for gem in &item.gem_items {
        let gem_type = gem.code_str();
        let Some(rest) = gem_type.strip_prefix('r') else {
            continue;
        };
        let Ok(rune_num) = rest.parse::<u32>() else {
            continue;
        };
        let rune_name = resolver
            .get_item(gem_type.as_ref())
            .map_or("", |info| info.name.as_str());
        rune_names.push(format!("{rune_name}({rune_num})"));
    }
    if !rune_names.is_empty() {
        push_line(out, format_args!("{indent}Runes: {}", rune_names.join("+")));
    }
}

fn write_ext_info(
    out: &mut String,
    ext: &ExtItemInfo,
    item: &D2Item,
    resolver: &GameDataResolver<'_>,
    indent: &str,
) {
    if ext.guid != 0 {
        push_line(out, format_args!("{indent}GUID: 0x{:08X}", ext.guid));
    }
    if ext.drop_level != 0 {
        push_line(out, format_args!("{indent}Drop Level: {}", ext.drop_level));
    }
    match &ext.quality_data {
        QualityData::Magic { prefix, suffix } => {
            if *prefix != 0 {
                write_labeled_id(
                    out,
                    indent,
                    "Prefix",
                    *prefix,
                    resolver.get_localized_magic_prefix(*prefix),
                );
            }
            if *suffix != 0 {
                write_labeled_id(
                    out,
                    indent,
                    "Suffix",
                    *suffix,
                    resolver.get_localized_magic_suffix(*suffix),
                );
            }
        }
        QualityData::Set(set_id) => {
            write_labeled_id(
                out,
                indent,
                "Set ID",
                *set_id,
                resolver.get_localized_set_name(*set_id),
            );
        }
        QualityData::Unique(unique_id) => {
            write_labeled_id(
                out,
                indent,
                "Unique ID",
                *unique_id,
                resolver.get_localized_unique_name(*unique_id),
            );
        }
        _ => {}
    }
    if ext.rune_id.is_some() {
        let rw_id = ext.rune_word_id();
        write_labeled_id(
            out,
            indent,
            "Rune Word ID",
            rw_id,
            resolver.get_localized_runeword_name(rw_id),
        );
        if !item.gem_items.is_empty() {
            write_runeword_runes(out, item, resolver, indent);
        }
    }
    match &ext.quality_data {
        QualityData::Rare(name_pair) => {
            let loc_name = resolver
                .get_localized_rare_name(u16::from(name_pair.name_1), u16::from(name_pair.name_2));
            if loc_name.is_empty() {
                push_line(
                    out,
                    format_args!(
                        "{indent}Rare Name: {}-{}",
                        name_pair.name_1, name_pair.name_2
                    ),
                );
            } else {
                push_line(
                    out,
                    format_args!(
                        "{indent}Rare Name: {}-{} ({loc_name})",
                        name_pair.name_1, name_pair.name_2
                    ),
                );
            }
        }
        QualityData::Crafted(name_pair) => {
            let loc_name = resolver
                .get_localized_rare_name(u16::from(name_pair.name_1), u16::from(name_pair.name_2));
            if loc_name.is_empty() {
                push_line(
                    out,
                    format_args!(
                        "{indent}Craft Name: {}-{}",
                        name_pair.name_1, name_pair.name_2
                    ),
                );
            } else {
                push_line(
                    out,
                    format_args!(
                        "{indent}Craft Name: {}-{} ({loc_name})",
                        name_pair.name_1, name_pair.name_2
                    ),
                );
            }
        }
        _ => {}
    }
}

fn write_type_specific(
    out: &mut String,
    tp: &TypeSpecificInfo,
    item: &D2Item,
    resolver: &GameDataResolver<'_>,
    version: SaveVersion,
    indent: &str,
    char_level: Option<u32>,
) {
    if tp.defence.is_some() {
        let base_def = tp.defence_value(resolver.data());
        let all_props = collect_item_properties(item, resolver, version, None, true);
        let eff_def = calculate_effective_defence(base_def, &all_props, None, None);
        if eff_def != base_def {
            push_line(
                out,
                format_args!("{indent}Defence: {base_def} (effective: {eff_def})"),
            );
        } else {
            push_line(out, format_args!("{indent}Defence: {base_def}"));
        }
    }
    if let Some(max_dur) = tp.max_durability {
        if tp.is_indestructible() {
            push_line(out, format_args!("{indent}Durability: Indestructible"));
        } else {
            let cur = tp.current_durability.unwrap_or(0);
            push_line(out, format_args!("{indent}Durability: {cur}/{max_dur}"));
        }
    }
    if let Some(qty) = tp.quantity {
        push_line(out, format_args!("{indent}Quantity: {qty}"));
    }
    let sockets = tp.total_sockets();
    if sockets > 0 {
        push_line(out, format_args!("{indent}Sockets: {sockets}"));
    }

    let props = format_parsed_properties(Some(&tp.property_list), resolver, version, char_level);
    write_prop_section(out, indent, "Properties", &props);

    let rw_props = format_parsed_properties(
        tp.runeword_property_list.as_ref(),
        resolver,
        version,
        char_level,
    );
    write_prop_section(out, indent, "Rune Word Properties", &rw_props);

    for (idx, set_pl) in tp.set_properties.iter().enumerate() {
        let set_props = format_parsed_properties(set_pl.as_ref(), resolver, version, char_level);
        if !set_props.is_empty() {
            let heading = format!("Set Properties ({} Items)", idx + 2);
            write_prop_section(out, indent, &heading, &set_props);
        }
    }
}

fn write_item_info(
    out: &mut String,
    item: &D2Item,
    resolver: &GameDataResolver<'_>,
    indent: &str,
    version: Option<SaveVersion>,
    parent_item: Option<&D2Item>,
    char_level: Option<u32>,
) {
    let ver = version.unwrap_or_else(|| item.version.or_default_d2r());
    let item_resolver = resolver.for_version(ver);

    write_item_header(out, item, &item_resolver, indent);

    let mut tp_ref: Option<&TypeSpecificInfo> = None;
    if let Some(info) = item.item_info() {
        if let Some(ext) = &info.ext_info {
            write_ext_info(out, ext, item, &item_resolver, indent);
        }
        if let Some(tp) = &info.type_specific_info {
            tp_ref = Some(tp);
            write_type_specific(out, tp, item, &item_resolver, ver, indent, char_level);
        }
        if let Some(stack) = info.stash_stack_size.filter(|&s| s > 0) {
            push_line(out, format_args!("{indent}Stack Size: {stack}"));
        }
        if let Some(gold) = &info.gold {
            push_line(out, format_args!("{indent}Gold: {}", gold.quantity));
        }
    }

    let has_own_props = tp_ref.is_some_and(|t| !t.property_list.properties.is_empty());
    if let Some(parent) = parent_item
        && !has_own_props
    {
        let socket_props = parent.socket_properties(item, &item_resolver);
        if !socket_props.is_empty() {
            let formatted = format_property_entries(&socket_props, &item_resolver, char_level);
            write_prop_section(out, indent, "Properties", &formatted);
        }
    }

    if !item.gem_items.is_empty() {
        let child_indent = format!("{indent}  ");
        for (j, gem) in item.gem_items.iter().enumerate() {
            push_line(out, format_args!("{indent}Socketed Item [{j}]:"));
            write_item_info(
                out,
                gem,
                &item_resolver,
                &child_indent,
                Some(ver),
                Some(item),
                char_level,
            );
        }
    }
}

/// Append detailed multi-line item information directly into `out` (with a trailing newline).
pub(crate) fn write_item_info_to(
    out: &mut String,
    item: &D2Item,
    resolver: &GameDataResolver<'_>,
    indent: &str,
    version: Option<SaveVersion>,
    char_level: Option<u32>,
) {
    let start_len = out.len();
    write_item_info(out, item, resolver, indent, version, None, char_level);
    if out.len() > start_len {
        out.push('\n');
    }
}

/// Format detailed multi-line item information (including socketed items).
#[must_use]
pub fn format_item_info(
    item: &D2Item,
    resolver: &GameDataResolver<'_>,
    indent: &str,
    version: Option<SaveVersion>,
    char_level: Option<u32>,
) -> String {
    let mut out = String::new();
    write_item_info(&mut out, item, resolver, indent, version, None, char_level);
    out
}

/// Format a standalone item if it matches `pattern`.
#[must_use]
pub fn format_item_find(
    item: &D2Item,
    pattern: &FindPattern,
    resolver: &GameDataResolver<'_>,
    summary: bool,
) -> Option<String> {
    if !item_matches_pattern(item, pattern, resolver) {
        return None;
    }
    if summary {
        let ver = item.version.or_default_d2r();
        Some(format!(
            "=== Item Summary ===\n- {}",
            format_item_summary(item, resolver, ver, true, None)
        ))
    } else {
        Some(format!(
            "=== Item Info ===\n{}",
            format_item_info(item, resolver, "  ", None, None)
        ))
    }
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
    fn formats_sorc_items_summary_and_detailed_info() {
        let root = repo_root();
        let ctx = GameDataContext::load_from_dir(root.join("data"), "enUS").unwrap();
        let (sorc, _) = load_d2s(root.join("tests/fixtures/Sorc.d2s"), &ctx.game_data).unwrap();
        let resolver = ctx.resolver(sorc.version);

        assert!(!sorc.item_list.items.is_empty());
        let stealth_pat = FindPattern::new("stealth").unwrap();
        let stealth = sorc
            .item_list
            .items
            .iter()
            .find(|it| item_matches_pattern(it, &stealth_pat, &resolver))
            .expect("Sorc.d2s should have Stealth");

        let summary = format_item_summary(stealth, &resolver, sorc.version, true, None);
        assert!(summary.contains("Stealth"));
        assert!(summary.contains("Tal+Eth") || summary.contains("Socketed:"));

        let info = format_item_info(stealth, &resolver, "  ", Some(sorc.version), None);
        assert!(info.contains("Rune Word ID:"));
        assert!(info.contains("Socketed Item [0]:"));
    }

    #[test]
    fn find_pattern_supports_rg_regex_syntax() {
        let alt = FindPattern::new("jade|large").unwrap();
        assert!(alt.is_match("Jade Small Charm"));
        assert!(alt.is_match("Large Charm of Sustenance"));
        assert!(!alt.is_match("Small Charm of Vita"));

        let anchored = FindPattern::new("^small\\s+charm$").unwrap();
        assert!(anchored.is_match("Small Charm"));
        assert!(!anchored.is_match("Jade Small Charm"));

        let case_sensitive = FindPattern::new("(?-i)Jade").unwrap();
        assert!(case_sensitive.is_match("Jade Small Charm"));
        assert!(!case_sensitive.is_match("jade small charm"));

        let empty = FindPattern::new("   ").unwrap();
        assert!(empty.is_empty());
        assert!(!empty.is_match("Anything"));

        assert!(FindPattern::new("[unclosed").is_err());
    }
}
