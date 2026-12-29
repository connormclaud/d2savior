//! Formatting of Diablo II item and character properties into localized display strings.

use crate::enums::{CharClass, SkillId, StatId};
use crate::models::StatInfo;
use crate::resolver::GameDataResolver;

/// Typed placeholder argument for Diablo II modifier string templates.
#[derive(Debug, Clone, Copy)]
pub enum TemplateArg<'a> {
    Int(i64),
    Float(f64),
    Str(&'a str),
}

/// Scaled numeric value returned by [`adjust_property_values`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScaledValue {
    Int(i64),
    Float(f64),
}

impl ScaledValue {
    fn is_non_negative(self) -> bool {
        match self {
            Self::Int(v) => v >= 0,
            Self::Float(v) => v >= 0.0,
        }
    }

    fn as_f64(self) -> f64 {
        match self {
            Self::Int(v) => v as f64,
            Self::Float(v) => v,
        }
    }
}

/// Map a class-specific [`SkillId`] to its owning [`CharClass`].
#[must_use]
pub const fn skill_class(skill_id: SkillId) -> Option<CharClass> {
    let id = skill_id.raw();
    if id >= 6 && id < 156 {
        match (id - 6) / 30 {
            0 => Some(CharClass::Amazon),
            1 => Some(CharClass::Sorceress),
            2 => Some(CharClass::Necromancer),
            3 => Some(CharClass::Paladin),
            4 => Some(CharClass::Barbarian),
            _ => None,
        }
    } else if id >= 221 && id < 281 {
        match (id - 221) / 30 {
            0 => Some(CharClass::Druid),
            1 => Some(CharClass::Assassin),
            _ => None,
        }
    } else if id >= 373 && id < 403 {
        Some(CharClass::Warlock)
    } else {
        None
    }
}

const fn class_skill_level_key(class: CharClass) -> Option<&'static str> {
    match class {
        CharClass::Amazon => Some("ModStr3a"),
        CharClass::Sorceress => Some("ModStr3d"),
        CharClass::Necromancer => Some("ModStr3c"),
        CharClass::Paladin => Some("ModStr3b"),
        CharClass::Barbarian => Some("ModStr3e"),
        CharClass::Druid => Some("ModStre8a"),
        CharClass::Assassin => Some("ModStre8b"),
        CharClass::Warlock => Some("ModStrge9"),
        CharClass::Unknown(_) => None,
    }
}

const fn class_only_key(class: CharClass) -> Option<&'static str> {
    match class {
        CharClass::Amazon => Some("AmaOnly"),
        CharClass::Sorceress => Some("SorOnly"),
        CharClass::Necromancer => Some("NecOnly"),
        CharClass::Paladin => Some("PalOnly"),
        CharClass::Barbarian => Some("BarOnly"),
        CharClass::Druid => Some("DruOnly"),
        CharClass::Assassin => Some("AssOnly"),
        CharClass::Warlock => Some("WarOnly"),
        CharClass::Unknown(_) => None,
    }
}

const fn skill_tab_modifier_key(class: CharClass, tab: u8) -> Option<&'static str> {
    match (class, tab) {
        (CharClass::Amazon, 0) => Some("StrSklTabItem3"),
        (CharClass::Amazon, 1) => Some("StrSklTabItem2"),
        (CharClass::Amazon, 2) => Some("StrSklTabItem1"),
        (CharClass::Sorceress, 0) => Some("StrSklTabItem15"),
        (CharClass::Sorceress, 1) => Some("StrSklTabItem14"),
        (CharClass::Sorceress, 2) => Some("StrSklTabItem13"),
        (CharClass::Necromancer, 0) => Some("StrSklTabItem8"),
        (CharClass::Necromancer, 1) => Some("StrSklTabItem7"),
        (CharClass::Necromancer, 2) => Some("StrSklTabItem9"),
        (CharClass::Paladin, 0) => Some("StrSklTabItem6"),
        (CharClass::Paladin, 1) => Some("StrSklTabItem5"),
        (CharClass::Paladin, 2) => Some("StrSklTabItem4"),
        (CharClass::Barbarian, 0) => Some("StrSklTabItem11"),
        (CharClass::Barbarian, 1) => Some("StrSklTabItem12"),
        (CharClass::Barbarian, 2) => Some("StrSklTabItem10"),
        (CharClass::Druid, 0) => Some("StrSklTabItem16"),
        (CharClass::Druid, 1) => Some("StrSklTabItem17"),
        (CharClass::Druid, 2) => Some("StrSklTabItem18"),
        (CharClass::Assassin, 0) => Some("StrSklTabItem19"),
        (CharClass::Assassin, 1) => Some("StrSklTabItem20"),
        (CharClass::Assassin, 2) => Some("StrSklTabItem21"),
        (CharClass::Warlock, 0) => Some("StrSklTabItem24"),
        (CharClass::Warlock, 1) => Some("StrSklTabItem22"),
        (CharClass::Warlock, 2) => Some("StrSklTabItem23"),
        _ => None,
    }
}

const fn chance_cast_key_and_fallback(stat_id: StatId) -> Option<(&'static str, &'static str)> {
    match stat_id {
        StatId::SKILL_ON_ATTACK => Some((
            "ItemExpansiveChancX",
            "%d%% Chance to cast level %d %s on attack",
        )),
        StatId::SKILL_ON_KILL => Some((
            "ModitemskonKill",
            "%d%% Chance to cast level %d %s when you Kill an Enemy",
        )),
        StatId::SKILL_ON_DEATH => Some((
            "Moditemskondeath",
            "%d%% Chance to cast level %d %s when you Die",
        )),
        StatId::SKILL_ON_HIT => Some((
            "ItemExpansiveChanc1",
            "%d%% Chance to cast level %d %s on striking",
        )),
        StatId::SKILL_ON_LEVELUP => Some((
            "ModitemskonLevel",
            "%d%% Chance to cast level %d %s when you Level-Up",
        )),
        StatId::SKILL_ON_GETHIT => Some((
            "ItemExpansiveChanc2",
            "%d%% Chance to cast level %d %s when struck",
        )),
        _ => None,
    }
}

const fn simple_stat_fallback(stat_id: StatId) -> Option<&'static str> {
    match stat_id {
        StatId::MAX_DURABILITY => Some("+%d to Maximum Durability"),
        StatId::THROW_MIN_DAMAGE => Some("+%d to Minimum Throw Damage"),
        StatId::THROW_MAX_DAMAGE => Some("+%d to Maximum Throw Damage"),
        _ => None,
    }
}

const fn is_negate_stat(stat_id: StatId) -> bool {
    matches!(
        stat_id,
        StatId::PIERCE_COLD
            | StatId::PIERCE_FIRE
            | StatId::PIERCE_LTNG
            | StatId::PIERCE_POIS
            | StatId::PASSIVE_FIRE_PIERCE
            | StatId::PASSIVE_LTNG_PIERCE
            | StatId::PASSIVE_COLD_PIERCE
            | StatId::PASSIVE_POIS_PIERCE
    )
}

const fn is_percent_descfunc(descfunc: i32) -> bool {
    matches!(descfunc, 2 | 4 | 5 | 6 | 8 | 10 | 11 | 16 | 20 | 22)
}

/// Format a floating-point value matching Python's `{val:g}` / `{val:+g}` for small decimals
/// (up to 3 decimal places, stripping trailing zeros and decimal point).
fn format_g(val: f64, signed: bool) -> String {
    let rounded = (val * 1000.0).round() / 1000.0;
    let abs_str = if (rounded - rounded.trunc()).abs() < 1e-9 {
        format!("{:.0}", rounded.abs())
    } else {
        let s = format!("{:.3}", rounded.abs());
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    };
    if rounded < 0.0 {
        format!("-{abs_str}")
    } else if signed {
        format!("+{abs_str}")
    } else {
        abs_str
    }
}

fn format_signed_int(val: i64) -> String {
    if val >= 0 {
        format!("+{val}")
    } else {
        val.to_string()
    }
}

fn apply_num_placeholder(tpl: &str, val: ScaledValue, suffix: &str) -> String {
    match val {
        ScaledValue::Float(f) => {
            let signed = format!("{}{suffix}", format_g(f, true));
            let plain = format!("{}{suffix}", format_g(f, false));
            tpl.replace("%+g", &signed)
                .replace("%g", &plain)
                .replace("%+d", &signed)
                .replace("%d", &plain)
        }
        ScaledValue::Int(i) => {
            let signed = format!("{}{suffix}", format_signed_int(i));
            let plain = format!("{i}{suffix}");
            tpl.replace("%+d", &signed).replace("%d", &plain)
        }
    }
}

fn replace_first_token(s: &str, tokens: &[&str], replacement: &str) -> String {
    let mut best: Option<(usize, usize)> = None;
    for &tok in tokens {
        if let Some(pos) = s.find(tok)
            && best.is_none_or(|(prev_pos, _)| pos < prev_pos)
        {
            best = Some((pos, tok.len()));
        }
    }
    let Some((pos, len)) = best else {
        return s.to_owned();
    };
    let mut out = String::with_capacity(s.len() - len + replacement.len());
    out.push_str(&s[..pos]);
    out.push_str(replacement);
    out.push_str(&s[pos + len..]);
    out
}

/// Resolve a localized modifier key (or fallback) and substitute positional placeholders.
#[must_use]
pub fn format_modifier_template(
    resolver: &GameDataResolver<'_>,
    key: Option<&str>,
    fallback: &str,
    values: &[TemplateArg<'_>],
    signed_first: bool,
) -> String {
    let resolved = key.map(|k| resolver.get_item_modifier(k)).unwrap_or("");
    let has_placeholder = ["%d", "%+d", "%g", "%+g", "%s", "%0"]
        .iter()
        .any(|p| resolved.contains(p));
    let tpl = if resolved.is_empty() || key.is_some_and(|k| resolved == k) || !has_placeholder {
        fallback
    } else {
        resolved
    };

    let mut result = tpl.to_owned();
    if result.contains("%0") {
        for (i, val) in values.iter().enumerate() {
            let token = format!("%{i}");
            let rep = match *val {
                TemplateArg::Int(v) => v.to_string(),
                TemplateArg::Float(f) => format_g(f, false),
                TemplateArg::Str(s) => s.to_owned(),
            };
            result = result.replace(&token, &rep);
        }
    } else {
        for (i, val) in values.iter().enumerate() {
            match *val {
                TemplateArg::Str(s) => {
                    result = result.replacen("%s", s, 1);
                }
                TemplateArg::Float(f) => {
                    if i == 0 && signed_first && (result.contains("%+d") || result.contains("%+g"))
                    {
                        let fmt = format_g(f, true);
                        result = replace_first_token(&result, &["%+g", "%+d"], &fmt);
                    } else {
                        let fmt = format_g(f, false);
                        result = replace_first_token(&result, &["%g", "%d"], &fmt);
                    }
                }
                TemplateArg::Int(v) => {
                    if i == 0 && signed_first && (result.contains("%+d") || result.contains("%+g"))
                    {
                        let fmt = format_signed_int(v);
                        result = replace_first_token(&result, &["%+g", "%+d"], &fmt);
                    } else {
                        let fmt = v.to_string();
                        result = replace_first_token(&result, &["%g", "%d"], &fmt);
                    }
                }
            }
        }
    }

    result.replace("%%", "%")
}

fn class_only_str(class: Option<CharClass>, resolver: &GameDataResolver<'_>) -> String {
    let Some(cls) = class else {
        return String::new();
    };
    if let Some(key) = class_only_key(cls) {
        let loc_str = resolver.get_item_modifier(key);
        if !loc_str.is_empty() && loc_str != key {
            return loc_str.to_owned();
        }
    }
    let class_name = resolver.get_localized_class_name(cls);
    if !class_name.is_empty() && class_name != "Unknown" {
        return format!("({class_name} Only)");
    }
    String::new()
}

/// Apply Diablo II display scaling/conversion rules for special stat IDs.
pub fn adjust_property_values(
    stat_id: StatId,
    a: &mut [i64; 4],
    stat: Option<&StatInfo>,
    char_level: Option<u32>,
) -> Option<ScaledValue> {
    match stat_id {
        StatId::COLD_MIN_DAM => {
            a[2] = if a[2] != 0 { a[2] / 25 } else { 0 };
        }
        StatId::POISON_MIN_DAM if a[2] != 0 => {
            a[0] = if a[0] != 0 {
                (a[0].saturating_mul(a[2]).saturating_add(128)) >> 8
            } else {
                0
            };
            a[1] = if a[1] != 0 {
                (a[1].saturating_mul(a[2]).saturating_add(128)) >> 8
            } else {
                0
            };
            a[2] /= 25;
        }
        StatId::HIT_CAUSES_MONSTER_TO_FLEE => {
            a[0] = if a[0] != 0 {
                a[0].saturating_mul(100) / 127
            } else {
                0
            };
        }
        StatId::ELEM_SKILL => {
            a.swap(0, 1);
        }
        id if id.is_per_level() => {
            let shift = stat.map_or(0, |s| {
                if s.op_param > 0 {
                    s.op_param.cast_unsigned()
                } else {
                    u32::from(s.val_shift)
                }
            });
            if shift > 0 && shift < 63 {
                if let Some(lvl) = char_level {
                    return Some(ScaledValue::Int(
                        a[0].saturating_mul(i64::from(lvl)) >> shift,
                    ));
                }
                let raw = (a[0] as f64) / ((1u64 << shift) as f64);
                let rounded = (raw * 1000.0).round() / 1000.0;
                return Some(ScaledValue::Float(rounded));
            }
        }
        StatId::REPAIR_DURABILITY | StatId::REPLENISH_QUANTITY => {
            a[0] = if a[0] != 0 { 100 / a[0] } else { 0 };
        }
        _ if is_negate_stat(stat_id) => {
            a[0] = a[0].saturating_neg();
        }
        _ => {}
    }
    None
}

fn format_special_property(
    stat_id: StatId,
    a: &[i64; 4],
    stat: Option<&StatInfo>,
    prop_name: &str,
    resolver: &GameDataResolver<'_>,
) -> Option<String> {
    let descstrpos = stat.and_then(|s| (!s.descstrpos.is_empty()).then_some(s.descstrpos.as_str()));

    match stat_id {
        StatId::COLD_LENGTH | StatId::POISON_LENGTH => {
            let elem = if stat_id == StatId::COLD_LENGTH {
                "cold"
            } else {
                "poison"
            };
            let seconds = if a[0] != 0 { a[0] / 25 } else { 0 };
            Some(format!("{seconds} seconds {elem} duration"))
        }
        StatId::MAX_DURABILITY | StatId::THROW_MIN_DAMAGE | StatId::THROW_MAX_DAMAGE => {
            let fb = simple_stat_fallback(stat_id)?;
            Some(format_modifier_template(
                resolver,
                descstrpos,
                fb,
                &[TemplateArg::Int(a[0])],
                true,
            ))
        }
        StatId::CLASS_SKILLS => {
            let cls = u8::try_from(a[0])
                .map(CharClass::from)
                .unwrap_or(CharClass::Unknown(u8::MAX));
            let class_name = resolver.get_localized_class_name(cls);
            let fb = format!("+{} to {class_name} Skill Levels", a[1]);
            Some(format_modifier_template(
                resolver,
                class_skill_level_key(cls),
                &fb,
                &[TemplateArg::Int(a[1])],
                true,
            ))
        }
        StatId::DOUBLE_POTION_DURATION => Some("Double Potion Duration".to_owned()),
        StatId::LEVEL_REQ => {
            let fb = format!("Required Level: {}", a[0]);
            Some(format_modifier_template(
                resolver,
                Some("ItemStats1p"),
                &fb,
                &[TemplateArg::Int(a[0])],
                false,
            ))
        }
        StatId::OSKILL => {
            let skill_name = u16::try_from(a[0])
                .map(|id| resolver.get_skill_name(SkillId(id)))
                .unwrap_or("");
            let fb = format!("+{} to {skill_name}", a[1]);
            Some(format_modifier_template(
                resolver,
                descstrpos,
                &fb,
                &[TemplateArg::Int(a[1]), TemplateArg::Str(skill_name)],
                true,
            ))
        }
        StatId::STATE => Some(format!("Time{}", a[0])),
        StatId::SINGLE_SKILL => {
            let sid = u16::try_from(a[0]).ok().map(SkillId);
            let skill_name = sid.map_or("", |id| resolver.get_skill_name(id));
            let mut cls_only = class_only_str(sid.and_then(skill_class), resolver);
            let tpl = descstrpos
                .map(|k| resolver.get_item_modifier(k))
                .unwrap_or("");
            if !tpl.is_empty()
                && descstrpos.is_some_and(|k| tpl != k)
                && tpl.contains("(%s)")
                && cls_only.starts_with('(')
                && cls_only.ends_with(')')
            {
                cls_only = cls_only[1..cls_only.len() - 1].to_owned();
            }
            let fb = format!("+{} to {skill_name} {cls_only}", a[1]);
            Some(
                format_modifier_template(
                    resolver,
                    descstrpos,
                    fb.trim(),
                    &[
                        TemplateArg::Int(a[1]),
                        TemplateArg::Str(skill_name),
                        TemplateArg::Str(&cls_only),
                    ],
                    true,
                )
                .trim()
                .to_owned(),
            )
        }
        StatId::ITEM_AURA => {
            let skill_name = u16::try_from(a[0])
                .map(|id| resolver.get_skill_name(SkillId(id)))
                .unwrap_or("");
            let fb = format!("Level {} {skill_name} Aura When Equipped", a[1]);
            Some(format_modifier_template(
                resolver,
                Some("ModitemAura"),
                &fb,
                &[TemplateArg::Int(a[1]), TemplateArg::Str(skill_name)],
                false,
            ))
        }
        StatId::REANIMATE => {
            let monster = u16::try_from(a[0]).map_or_else(
                |_| std::borrow::Cow::Owned(format!("Monster{}", a[0])),
                |id| resolver.get_localized_monster_name(id),
            );
            let fb = format!("{}% Reanimate as: {monster}", a[1]);
            Some(format_modifier_template(
                resolver,
                Some("Moditemreanimas"),
                &fb,
                &[TemplateArg::Int(a[1]), TemplateArg::Str(&monster)],
                false,
            ))
        }
        StatId::TOHIT_VERSUS_MONSTER | StatId::DAMAGE_VERSUS_MONSTER => {
            let monster = u16::try_from(a[0]).map_or_else(
                |_| std::borrow::Cow::Owned(format!("Monster{}", a[0])),
                |id| resolver.get_localized_monster_name(id),
            );
            let noun = if stat_id == StatId::TOHIT_VERSUS_MONSTER {
                "Attack Rating"
            } else {
                "Damage"
            };
            let fb = format!("+{}% to {noun} versus {monster}", a[1]);
            let tpl = descstrpos
                .map(|k| resolver.get_item_modifier(k))
                .unwrap_or("");
            if !tpl.is_empty()
                && descstrpos.is_some_and(|k| tpl != k)
                && (tpl.contains("%+d") || tpl.contains("%d") || tpl.contains("%s"))
            {
                let res = format_modifier_template(
                    resolver,
                    descstrpos,
                    &fb,
                    &[TemplateArg::Int(a[1]), TemplateArg::Str(&monster)],
                    true,
                );
                if tpl.contains("%s") {
                    Some(res)
                } else {
                    Some(format!("{res} {monster}"))
                }
            } else {
                Some(fb)
            }
        }
        StatId::SKILL_TAB => {
            let tab = u8::try_from(a[0]).unwrap_or(u8::MAX);
            let cls = u8::try_from(a[1])
                .map(CharClass::from)
                .unwrap_or(CharClass::Unknown(u8::MAX));
            let level = a[2];
            let cls_only = class_only_str(Some(cls), resolver);
            let tpl_key = skill_tab_modifier_key(cls, tab);
            let tab_name = resolver.get_localized_skill_tab_name(tab, cls);
            let fb = if tab_name.is_empty() {
                String::new()
            } else {
                format!("+{level} to {tab_name}")
            };
            let formatted =
                format_modifier_template(resolver, tpl_key, &fb, &[TemplateArg::Int(level)], true);
            if formatted.is_empty() {
                None
            } else {
                Some(format!("{formatted} {cls_only}").trim().to_owned())
            }
        }
        StatId::SKILL_ON_ATTACK
        | StatId::SKILL_ON_KILL
        | StatId::SKILL_ON_DEATH
        | StatId::SKILL_ON_HIT
        | StatId::SKILL_ON_LEVELUP
        | StatId::SKILL_ON_GETHIT => {
            let (key, fb) = chance_cast_key_and_fallback(stat_id)?;
            let skill_name = u16::try_from(a[1])
                .map(|id| resolver.get_skill_name(SkillId(id)))
                .unwrap_or("");
            Some(format_modifier_template(
                resolver,
                Some(key),
                fb,
                &[
                    TemplateArg::Int(a[2]),
                    TemplateArg::Int(a[0]),
                    TemplateArg::Str(skill_name),
                ],
                false,
            ))
        }
        StatId::CHARGED_SKILL => {
            let level = a[0];
            let skill_name = u16::try_from(a[1])
                .map(|id| resolver.get_skill_name(SkillId(id)))
                .unwrap_or("");
            let fb = format!("Level {level} {skill_name} ({}/{} Charges)", a[2], a[3]);
            Some(format_modifier_template(
                resolver,
                descstrpos,
                &fb,
                &[
                    TemplateArg::Int(level),
                    TemplateArg::Str(skill_name),
                    TemplateArg::Int(a[2]),
                    TemplateArg::Int(a[3]),
                ],
                false,
            ))
        }
        id if id.is_timed() => Some(format!("Time{} +{} to {prop_name}", a[0], a[1])),
        _ => None,
    }
}

/// Format a decoded property (`stat_id`, `params`) into its localized Diablo II description.
#[must_use]
pub fn format_property(
    stat_id: StatId,
    params: &[i64],
    resolver: &GameDataResolver<'_>,
    char_level: Option<u32>,
) -> String {
    let stat = resolver.get_stat(stat_id);
    let fallback_name;
    let prop_name = match stat.filter(|s| !s.stat_name.is_empty()) {
        Some(s) => s.stat_name.as_str(),
        None => {
            fallback_name = format!("Stat{stat_id}");
            &fallback_name
        }
    };

    if params.is_empty() {
        if let Some(s) = stat
            && !s.descstrpos.is_empty()
        {
            let tpl = resolver.get_item_modifier(&s.descstrpos);
            if !tpl.is_empty() && !tpl.contains("%d") && !tpl.contains("%g") {
                return tpl.to_owned();
            }
        }
        return prop_name.to_owned();
    }

    let mut a = [0i64; 4];
    for (slot, &val) in a.iter_mut().zip(params.iter()) {
        *slot = val;
    }

    if let Some(handled) = format_special_property(stat_id, &a, stat, prop_name, resolver) {
        return handled;
    }

    let scaled = adjust_property_values(stat_id, &mut a, stat, char_level);
    if stat_id == StatId::POISON_ABSORB_PER_LEVEL {
        let val = scaled.unwrap_or(ScaledValue::Int(a[0]));
        let f = val.as_f64();
        let fb = format!(
            "+{} Poison Absorb (Based on Character Level)",
            format_g(f, false)
        );
        let descstrpos =
            stat.and_then(|s| (!s.descstrpos.is_empty()).then_some(s.descstrpos.as_str()));
        return format_modifier_template(resolver, descstrpos, &fb, &[TemplateArg::Float(f)], true);
    }

    let value = scaled.unwrap_or(ScaledValue::Int(a[0]));
    if let Some(s) = stat
        && !s.descstrpos.is_empty()
    {
        let template_key = if value.is_non_negative() || s.descstrneg.is_empty() {
            s.descstrpos.as_str()
        } else {
            s.descstrneg.as_str()
        };
        let tpl = resolver.get_item_modifier(template_key);
        if !tpl.is_empty() {
            let suffix = if is_percent_descfunc(s.descfunc) {
                "%"
            } else {
                ""
            };
            let mut result = apply_num_placeholder(tpl, value, suffix);
            if s.descfunc == 19 && !s.descstr2.is_empty() {
                let extra = resolver.get_item_modifier(&s.descstr2);
                if !extra.is_empty() {
                    result.push(' ');
                    result.push_str(extra);
                }
            }
            if result.contains("%d") || result.contains("%+d") {
                result = apply_num_placeholder(&result, ScaledValue::Int(a[1]), "");
            }
            return result.replace("%%", "%");
        }
    }

    // Fallback: substitute any `%d` placeholders in `prop_name`.
    let mut out = prop_name.to_owned();
    let fallback_vals = [
        value,
        ScaledValue::Int(a[1]),
        ScaledValue::Int(a[2]),
        ScaledValue::Int(a[3]),
    ];
    for v in fallback_vals {
        if !out.contains("%d") {
            break;
        }
        let s = match v {
            ScaledValue::Int(i) => i.to_string(),
            ScaledValue::Float(f) => format_g(f, false),
        };
        out = out.replacen("%d", &s, 1);
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::resolver::GameDataContext;
    use crate::versions::SaveVersion;

    fn repo_data_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data")
    }

    #[test]
    fn formats_common_d2r_properties() {
        let ctx = GameDataContext::load_from_dir(repo_data_dir(), "enUS").unwrap();
        let resolver = ctx.resolver(SaveVersion::D2R_3X);

        let all_sk = format_property(StatId::ALL_SKILLS, &[2], &resolver, None);
        assert_eq!(all_sk, "+2 to All Skills");

        let sorc_sk = format_property(StatId::CLASS_SKILLS, &[1, 2], &resolver, None);
        assert!(sorc_sk.contains("+2") && sorc_sk.contains("Sorceress"));

        let blizz = format_property(StatId::SINGLE_SKILL, &[59, 3], &resolver, None);
        assert!(blizz.contains("+3") && blizz.contains("Blizzard"));

        let cold_tab = format_property(StatId::SKILL_TAB, &[2, 1, 1], &resolver, None);
        assert!(cold_tab.contains("+1") && cold_tab.contains("Cold Skills"));
    }

    #[test]
    fn formats_special_descfunc_and_edge_case_properties() {
        let ctx = GameDataContext::load_from_dir(repo_data_dir(), "enUS").unwrap();
        let resolver = ctx.resolver(SaveVersion::D2R_3X);

        // Negative requirement reduction.
        let req = format_property(StatId(91), &[-15], &resolver, None);
        assert!(req.contains("-15%"), "got: {req}");

        // Percentage stat (Faster Cast Rate, stat 105).
        let fcr = format_property(StatId(105), &[20], &resolver, None);
        assert!(fcr.contains("+20%"), "got: {fcr}");

        // Per-level scaling with and without char_level (MF per level, stat 240).
        let mf_lvl = format_property(StatId(240), &[12], &resolver, Some(80));
        assert!(
            mf_lvl.contains("120") && mf_lvl.contains("Character Level"),
            "got: {mf_lvl}"
        );
        let mf_no_lvl = format_property(StatId(240), &[12], &resolver, None);
        assert!(mf_no_lvl.contains("Character Level"), "got: {mf_no_lvl}");

        // Chance-to-cast on striking (stat 198): [level, skill_id, chance].
        let ctc = format_property(StatId(198), &[10, 59, 5], &resolver, None);
        assert!(
            ctc.contains("5%") && ctc.contains("10") && ctc.contains("Blizzard"),
            "got: {ctc}"
        );

        // Skill charges (stat 204): [level, skill_id, cur, max].
        let chg = format_property(StatId(204), &[2, 54, 15, 25], &resolver, None);
        assert!(
            chg.contains("Teleport") && chg.contains("15") && chg.contains("25"),
            "got: {chg}"
        );

        // Unknown stat ID falls back cleanly without panicking.
        let unk = format_property(StatId(999), &[42], &resolver, None);
        assert!(unk.contains("Stat999"), "got: {unk}");

        // Empty params path.
        let empty = format_property(StatId::INDESTRUCTIBLE, &[], &resolver, None);
        assert!(!empty.is_empty());
    }

    #[test]
    fn skill_class_mapping() {
        assert_eq!(skill_class(SkillId::BLIZZARD), Some(CharClass::Sorceress));
        assert_eq!(skill_class(SkillId::SMITE), Some(CharClass::Paladin));
        assert_eq!(
            skill_class(SkillId::BATTLE_ORDERS),
            Some(CharClass::Barbarian)
        );
        assert_eq!(skill_class(SkillId(373)), Some(CharClass::Warlock));
        assert_eq!(skill_class(SkillId(0)), None);
    }
}
