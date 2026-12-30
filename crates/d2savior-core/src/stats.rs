//! Character and mercenary aggregated stats, difficulty detection, and summary property grouping.

use std::collections::{HashMap, HashSet};

use crate::constants::{
    BASE_MAX_RESIST, CLASS_SKILL_BASES, Difficulty, HARD_MAX_RESIST, MIN_EFFECTIVE_RESIST,
    skill_tab_index,
};
use crate::d2s_struct::D2SStruct;
use crate::enums::{CharClass, EquipSlot, SkillId, StatId, StoredIn};
use crate::item::D2Item;
use crate::models::HirelingInfo;
use crate::property::{ScaledValue, adjust_property_values, skill_class};
use crate::property_list::ParsedProperty;
use crate::resolver::GameDataResolver;
use crate::versions::SaveVersion;

/// Canonical aggregation key for item summary properties.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SummaryPropKey {
    Simple(StatId),
    Param1(StatId, i64),
    Param2(StatId, i64, i64),
    Indexed(StatId, usize),
}

impl SummaryPropKey {
    #[must_use]
    pub const fn stat_id(self) -> StatId {
        match self {
            Self::Simple(id)
            | Self::Param1(id, _)
            | Self::Param2(id, _, _)
            | Self::Indexed(id, _) => id,
        }
    }
}

/// Four-element resistance vector (Fire, Cold, Lightning, Poison).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ResistanceStats {
    pub fire: i32,
    pub cold: i32,
    pub lightning: i32,
    pub poison: i32,
}

impl ResistanceStats {
    /// Default base maximum resistances (`75` across all four elements).
    #[must_use]
    pub const fn default_max() -> Self {
        Self {
            fire: BASE_MAX_RESIST,
            cold: BASE_MAX_RESIST,
            lightning: BASE_MAX_RESIST,
            poison: BASE_MAX_RESIST,
        }
    }

    /// Clamp each maximum resistance to [`HARD_MAX_RESIST`] (`95`).
    #[must_use]
    pub const fn clamped_max(self) -> Self {
        Self {
            fire: if self.fire > HARD_MAX_RESIST {
                HARD_MAX_RESIST
            } else {
                self.fire
            },
            cold: if self.cold > HARD_MAX_RESIST {
                HARD_MAX_RESIST
            } else {
                self.cold
            },
            lightning: if self.lightning > HARD_MAX_RESIST {
                HARD_MAX_RESIST
            } else {
                self.lightning
            },
            poison: if self.poison > HARD_MAX_RESIST {
                HARD_MAX_RESIST
            } else {
                self.poison
            },
        }
    }

    /// Compute difficulty-adjusted resistances clamped to `[MIN_EFFECTIVE_RESIST, cap]`.
    #[must_use]
    pub fn effective(self, penalty: i32, max_res: Option<Self>) -> Self {
        let cap = max_res.unwrap_or_else(Self::default_max);
        Self {
            fire: (self.fire + penalty).clamp(MIN_EFFECTIVE_RESIST, cap.fire),
            cold: (self.cold + penalty).clamp(MIN_EFFECTIVE_RESIST, cap.cold),
            lightning: (self.lightning + penalty).clamp(MIN_EFFECTIVE_RESIST, cap.lightning),
            poison: (self.poison + penalty).clamp(MIN_EFFECTIVE_RESIST, cap.poison),
        }
    }

    /// Format resistances for character summary output.
    #[must_use]
    pub fn format_summary(self, penalty: Option<i32>, max_res: Option<Self>) -> String {
        penalty.map_or_else(
            || {
                format!(
                    "Fire: {:+}%, Cold: {:+}%, Lightning: {:+}%, Poison: {:+}%",
                    self.fire, self.cold, self.lightning, self.poison
                )
            },
            |pen| {
                let eff = self.effective(pen, max_res);
                format!(
                    "Fire: {}% ({:+}%), Cold: {}% ({:+}%), Lightning: {}% ({:+}%), Poison: {}% ({:+}%)",
                    eff.fire,
                    self.fire,
                    eff.cold,
                    self.cold,
                    eff.lightning,
                    self.lightning,
                    eff.poison,
                    self.poison
                )
            },
        )
    }
}

/// Aggregated character combat/utility stats from active gear, charms, and quest rewards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdvancedStats {
    pub resistances: ResistanceStats,
    pub max_resistances: ResistanceStats,
    pub fhr: i32,
    pub fcr: i32,
    pub frw: i32,
    pub ias: i32,
    pub mf: i32,
    pub all_skills: i32,
    pub class_skills: i32,
    pub skill_tab_bonuses: HashMap<u8, i32>,
    pub single_skill_bonuses: HashMap<SkillId, i32>,
    pub oskill_bonuses: HashMap<SkillId, i32>,
    pub fire_skills: i32,
}

impl Default for AdvancedStats {
    fn default() -> Self {
        Self {
            resistances: ResistanceStats::default(),
            max_resistances: ResistanceStats::default_max(),
            fhr: 0,
            fcr: 0,
            frw: 0,
            ias: 0,
            mf: 0,
            all_skills: 0,
            class_skills: 0,
            skill_tab_bonuses: HashMap::new(),
            single_skill_bonuses: HashMap::new(),
            oskill_bonuses: HashMap::new(),
            fire_skills: 0,
        }
    }
}

impl AdvancedStats {
    /// Compute total active skill-level bonus for a character class skill slot (`0..30`).
    #[must_use]
    pub fn skill_bonus_for(
        &self,
        char_class: CharClass,
        skill_offset: usize,
        resolver: Option<&GameDataResolver<'_>>,
    ) -> i32 {
        let mut bonus = self.all_skills + self.class_skills;
        if let Some(tab) = skill_tab_index(char_class, skill_offset) {
            bonus += self.skill_tab_bonuses.get(&tab).copied().unwrap_or(0);
        }
        let class_idx = usize::from(char_class.raw());
        if skill_offset < 30
            && let Some(&base) = CLASS_SKILL_BASES.get(class_idx)
            && let Ok(off) = u16::try_from(skill_offset)
        {
            let skill_id = SkillId(base + off);
            bonus += self
                .single_skill_bonuses
                .get(&skill_id)
                .copied()
                .unwrap_or(0);
            bonus += self
                .oskill_bonuses
                .get(&skill_id)
                .copied()
                .unwrap_or(0)
                .min(3);
            if self.fire_skills != 0
                && let Some(res) = resolver
                && res.data().fire_skill_ids.contains(&skill_id)
            {
                bonus += self.fire_skills;
            }
        }
        bonus
    }
}

/// Calculated mercenary level, attributes, and resistances from save data and gear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MercenaryStats {
    pub level: i32,
    pub strength: i32,
    pub dexterity: i32,
    pub resistances: ResistanceStats,
    pub max_resistances: ResistanceStats,
}

/// Naked (unequipped) mercenary base stats derived from `hireling.txt` at a given level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MercenaryBaseStats {
    pub hireling_id: u16,
    pub act: u8,
    pub level: i32,
    pub hp: i32,
    pub defense: i32,
    pub strength: i32,
    pub dexterity: i32,
    pub ar: i32,
    pub dmg_min: i32,
    pub dmg_max: i32,
    pub resistances: ResistanceStats,
    pub skill_1: String,
    pub skill_1_lvl: i32,
    pub skill_2: String,
    pub skill_2_lvl: i32,
    pub skill_3: String,
    pub skill_3_lvl: i32,
}

/// Passive Paladin max resist bonuses from Resist Fire/Lightning/Cold hard points.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PaladinPassiveMaxRes {
    pub fire: i32,
    pub lightning: i32,
    pub cold: i32,
}

fn apply_resist_stat(
    res: &mut ResistanceStats,
    max_res: &mut ResistanceStats,
    stat_id: StatId,
    val: i32,
) -> bool {
    match stat_id {
        StatId::FIRE_RESIST => res.fire += val,
        StatId::LIGHTNING_RESIST => res.lightning += val,
        StatId::COLD_RESIST => res.cold += val,
        StatId::POISON_RESIST => res.poison += val,
        StatId::MAX_FIRE_RESIST => max_res.fire += val,
        StatId::MAX_LIGHTNING_RESIST => max_res.lightning += val,
        StatId::MAX_COLD_RESIST => max_res.cold += val,
        StatId::MAX_POISON_RESIST => max_res.poison += val,
        _ => return false,
    }
    true
}

fn difficulty_from_quests(char_data: &D2SStruct) -> Option<Difficulty> {
    if !char_data.quests.is_valid() {
        return None;
    }
    for (idx, diff) in [(2, Difficulty::Hell), (1, Difficulty::Nightmare)] {
        let qd = &char_data.quests.qi_data[idx];
        let any_started = qd
            .act_1
            .iter()
            .chain(qd.act_2.iter())
            .chain(qd.act_3.iter())
            .chain(qd.act_4.iter())
            .chain(qd.act_5.iter())
            .any(|&w| w != 0);
        if any_started {
            return Some(diff);
        }
    }
    None
}

fn difficulty_from_waypoints(char_data: &D2SStruct) -> Option<Difficulty> {
    if !char_data.waypoints.is_valid() {
        return None;
    }
    for (idx, diff) in [(2, Difficulty::Hell), (1, Difficulty::Nightmare)] {
        let wp = &char_data.waypoints.wp[idx].waypoints;
        if (wp[0] & !1) != 0 || wp[1..].iter().any(|&b| b != 0) {
            return Some(diff);
        }
    }
    None
}

fn difficulty_from_title(char_data: &D2SStruct) -> Difficulty {
    let title = char_data.char_title();
    if title == 0 {
        return Difficulty::Normal;
    }
    let (hell_thresh, nm_thresh) = if char_data.is_expansion() {
        (10, 5)
    } else {
        (8, 4)
    };
    if title >= hell_thresh {
        Difficulty::Hell
    } else if title >= nm_thresh {
        Difficulty::Nightmare
    } else {
        Difficulty::Normal
    }
}

/// Detect the character's current [`Difficulty`] from town flags, quests, waypoints, or title.
#[must_use]
pub fn current_difficulty(char_data: &D2SStruct) -> Difficulty {
    let town = match &char_data.header {
        crate::d2s_struct::HeaderVariant::V69(h) => &h.hotkeys.town,
        crate::d2s_struct::HeaderVariant::Common(h) => &h.hotkeys.town,
    };
    for (idx, diff) in [
        (2, Difficulty::Hell),
        (1, Difficulty::Nightmare),
        (0, Difficulty::Normal),
    ] {
        if town[idx] & 0x80 != 0 {
            return diff;
        }
    }
    difficulty_from_quests(char_data)
        .or_else(|| difficulty_from_waypoints(char_data))
        .unwrap_or_else(|| difficulty_from_title(char_data))
}

/// Return the resistance penalty (e.g. `0`, `-40`, `-100`) for `char_data`.
#[must_use]
pub fn difficulty_resist_penalty(char_data: &D2SStruct, difficulty: Option<Difficulty>) -> i32 {
    let diff = difficulty.unwrap_or_else(|| current_difficulty(char_data));
    diff.resist_penalty(char_data.is_expansion())
}

/// Return the canonical parent-set key (set name if known, else `"set:<set_id>"`).
#[must_use]
pub fn resolve_set_group_key(item: &D2Item, resolver: &GameDataResolver<'_>) -> Option<String> {
    let set_id = item.ext_info()?.set_id()?;
    if let Some(info) = resolver.get_set_item(set_id)
        && !info.set_name.is_empty()
    {
        return Some(info.set_name.clone());
    }
    Some(format!("set:{set_id}"))
}

/// Count distinct set pieces equipped per parent set across `items`.
#[must_use]
pub fn compute_set_counts(
    items: &[&D2Item],
    resolver: &GameDataResolver<'_>,
) -> HashMap<String, u8> {
    let mut seen: HashMap<String, HashSet<(u16, String)>> = HashMap::new();
    for &it in items {
        let Some(set_id) = it.ext_info().and_then(|e| e.set_id()) else {
            continue;
        };
        let Some(group_key) = resolve_set_group_key(it, resolver) else {
            continue;
        };
        seen.entry(group_key)
            .or_default()
            .insert((set_id, it.code_str().to_ascii_lowercase()));
    }
    seen.into_iter()
        .map(|(k, v)| (k, u8::try_from(v.len()).unwrap_or(u8::MAX)))
        .collect()
}

/// Collect all parsed properties on `item` (base, runeword, socketed gems/jewels, active set tiers).
#[must_use]
pub fn collect_item_properties(
    item: &D2Item,
    resolver: &GameDataResolver<'_>,
    version: SaveVersion,
    set_counts: Option<&HashMap<String, u8>>,
    normalize_damage: bool,
) -> Vec<ParsedProperty> {
    let Some(tp) = item.type_specific_info() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut push_source = |props: Vec<ParsedProperty>| {
        if normalize_damage {
            out.extend(normalize_damage_props(props));
        } else {
            out.extend(props);
        }
    };

    push_source(
        tp.property_list
            .parsed_properties_for(version, resolver.data()),
    );
    if let Some(rw) = &tp.runeword_property_list {
        push_source(rw.parsed_properties_for(version, resolver.data()));
    }
    for gem in &item.gem_items {
        push_source(item.socket_properties(gem, resolver));
    }
    if let Some(counts) = set_counts
        && let Some(group_key) = resolve_set_group_key(item, resolver)
        && let Some(&equipped_count) = counts.get(&group_key)
    {
        for (idx, set_prop_list) in tp.set_properties.iter().enumerate() {
            if let Some(pl) = set_prop_list
                && usize::from(equipped_count) >= idx + 2
            {
                push_source(pl.parsed_properties_for(version, resolver.data()));
            }
        }
    }
    out
}

fn collect_all_item_properties(
    items: &[&D2Item],
    set_items: &[&D2Item],
    resolver: &GameDataResolver<'_>,
    version: SaveVersion,
) -> Vec<ParsedProperty> {
    let set_counts = compute_set_counts(set_items, resolver);
    let mut out = Vec::new();
    for &item in items {
        out.extend(collect_item_properties(
            item,
            resolver,
            version,
            Some(&set_counts),
            false,
        ));
    }
    for (set_name, count) in &set_counts {
        if *count >= 2 {
            out.extend(resolver.get_active_set_bonuses(set_name, *count));
        }
    }
    out
}

/// Passive Paladin (+1 max res per 2 hard points) bonuses for `(FR, LR, CR)`.
#[must_use]
pub fn compute_paladin_passive_max_res(char_data: &D2SStruct) -> PaladinPassiveMaxRes {
    if char_data.char_class() != CharClass::Paladin || !char_data.skills.is_valid() {
        return PaladinPassiveMaxRes::default();
    }
    let levels = &char_data.skills.skill_levels;
    PaladinPassiveMaxRes {
        fire: i32::from(levels[4] / 2),
        lightning: i32::from(levels[14] / 2),
        cold: i32::from(levels[9] / 2),
    }
}

/// Total Anya "Prison of Ice" (+10 all resistances per completed difficulty) bonus.
#[must_use]
pub fn compute_anya_resist_bonus(char_data: &D2SStruct) -> i32 {
    if !char_data.quests.is_valid() {
        return 0;
    }
    let completed = char_data
        .quests
        .qi_data
        .iter()
        .filter(|qd| (qd.act_5[2] & 1) != 0)
        .count();
    i32::try_from(completed).unwrap_or(0) * 10
}

/// Calculate [`AdvancedStats`] from active equipped gear, inventory charms, and quest rewards.
#[must_use]
pub fn calculate_advanced_stats(
    char_data: &D2SStruct,
    resolver: &GameDataResolver<'_>,
) -> AdvancedStats {
    let version = if char_data.version.is_valid() {
        char_data.version
    } else {
        SaveVersion::D2R_1X
    };
    let char_resolver = resolver.for_version(version);

    let inactive_weapon_slots = if char_data.weapon_set == 0 {
        [EquipSlot::WeaponII, EquipSlot::ShieldII]
    } else {
        [EquipSlot::WeaponI, EquipSlot::ShieldI]
    };

    let cats = char_data.item_list.categorize();
    let equipped_items: Vec<&D2Item> = cats
        .equipped
        .iter()
        .filter(|(slot, _)| !inactive_weapon_slots.contains(slot))
        .map(|(_, &item)| item)
        .collect();
    let inventory_charms: Vec<&D2Item> = cats
        .inventory
        .into_iter()
        .filter(|it| {
            it.stored_in == StoredIn::Inventory && {
                let code = it.code_str();
                code.eq_ignore_ascii_case("cm1")
                    || code.eq_ignore_ascii_case("cm2")
                    || code.eq_ignore_ascii_case("cm3")
                    || code.eq_ignore_ascii_case("cs2")
            }
        })
        .collect();

    let mut all_source_items = equipped_items.clone();
    all_source_items.extend(inventory_charms);

    let char_class = char_data.char_class();
    let char_level = if char_data.char_level() > 0 {
        i32::from(char_data.char_level())
    } else if char_data.player_stats.is_valid() {
        char_data.player_stats.level() as i32
    } else {
        0
    };

    let mut stats = AdvancedStats::default();
    let mut mf_per_level: i32 = 0;

    for prop in
        collect_all_item_properties(&all_source_items, &equipped_items, &char_resolver, version)
    {
        let p0 = sat_i32(prop.params.first().copied().unwrap_or(prop.value));
        if apply_resist_stat(
            &mut stats.resistances,
            &mut stats.max_resistances,
            prop.stat_id,
            p0,
        ) {
            continue;
        }
        match prop.stat_id {
            StatId::IAS => stats.ias += p0,
            StatId::FRW => stats.frw += p0,
            StatId::FHR => stats.fhr += p0,
            StatId::FCR => stats.fcr += p0,
            StatId::MAGIC_FIND => stats.mf += p0,
            StatId::MAGIC_FIND_PER_LEVEL => mf_per_level += p0,
            StatId::ALL_SKILLS => stats.all_skills += p0,
            StatId::CLASS_SKILLS
                if prop.params.len() >= 2
                    && u8::try_from(prop.params[0]).ok().map(CharClass::from)
                        == Some(char_class) =>
            {
                stats.class_skills += sat_i32(prop.params[1]);
            }
            StatId::SKILL_TAB
                if prop.params.len() >= 3
                    && u8::try_from(prop.params[1]).ok().map(CharClass::from)
                        == Some(char_class) =>
            {
                if let Ok(tab) = u8::try_from(prop.params[0]) {
                    *stats.skill_tab_bonuses.entry(tab).or_insert(0) += sat_i32(prop.params[2]);
                }
            }
            StatId::SINGLE_SKILL if prop.params.len() >= 2 => {
                if let Ok(raw_skill) = u16::try_from(prop.params[0])
                    && skill_class(SkillId(raw_skill)) == Some(char_class)
                {
                    *stats
                        .single_skill_bonuses
                        .entry(SkillId(raw_skill))
                        .or_insert(0) += sat_i32(prop.params[1]);
                }
            }
            StatId::OSKILL if prop.params.len() >= 2 => {
                if let Ok(raw_skill) = u16::try_from(prop.params[0]) {
                    *stats.oskill_bonuses.entry(SkillId(raw_skill)).or_insert(0) +=
                        sat_i32(prop.params[1]);
                }
            }
            StatId::ELEM_SKILL if prop.params.len() >= 2 && prop.params[0] == 1 => {
                stats.fire_skills += sat_i32(prop.params[1]);
            }
            _ => {}
        }
    }

    stats.mf += mf_per_level.saturating_mul(char_level) / 8;

    let pal_max = compute_paladin_passive_max_res(char_data);
    stats.max_resistances.fire += pal_max.fire;
    stats.max_resistances.lightning += pal_max.lightning;
    stats.max_resistances.cold += pal_max.cold;
    stats.max_resistances = stats.max_resistances.clamped_max();

    let anya = compute_anya_resist_bonus(char_data);
    if anya > 0 {
        stats.resistances.fire += anya;
        stats.resistances.cold += anya;
        stats.resistances.lightning += anya;
        stats.resistances.poison += anya;
    }

    stats
}

/// Resolve mercenary level from cumulative experience and `hireling.txt` progression.
#[must_use]
pub fn calculate_mercenary_level(experience: u32, info: &HirelingInfo, max_level: i32) -> i32 {
    let exp = i64::from(experience);
    let mut level = 1i32;
    while level < max_level {
        let Some(row) = info.level_stats_for(level) else {
            break;
        };
        if row.exp_per_lvl <= 0 {
            break;
        }
        let next_level = i64::from(level + 1);
        let required_exp = i64::from(row.exp_per_lvl) * next_level * next_level * (next_level + 1);
        if exp < required_exp {
            break;
        }
        level += 1;
    }
    level
}

/// Calculate naked (unequipped) mercenary base stats for an arbitrary `hireling.txt` ID at `level`.
#[must_use]
pub fn calculate_hireling_base_stats(
    hireling_id: u16,
    level: i32,
    resolver: &GameDataResolver<'_>,
) -> Option<MercenaryBaseStats> {
    let hireling = resolver.get_hireling(hireling_id)?;
    if hireling.levels.is_empty() {
        return None;
    }

    let level = level.clamp(1, 98);
    let row = hireling.level_stats_for(level)?;
    let level_ups = level - row.level;

    let hp = (row.hp_base + level_ups * row.hp_per_lvl).max(1);
    let defense = (row.def_base + level_ups * row.def_per_lvl).max(0);
    let strength = (row.str_base + (level_ups * row.str_per_lvl) / 8).max(10);
    let dexterity = (row.dex_base + (level_ups * row.dex_per_lvl) / 8).max(10);
    let ar = (row.ar_base + level_ups * row.ar_per_lvl).max(0);
    let dmg_bonus = (level_ups * row.dmg_per_lvl) / 8;
    let dmg_min = (row.dmg_min + dmg_bonus).max(1);
    let dmg_max = (row.dmg_max + dmg_bonus).max(dmg_min);
    let resistances = ResistanceStats {
        fire: (row.resist_fire + (level_ups * row.resist_fire_per_lvl) / 4).max(0),
        cold: (row.resist_cold + (level_ups * row.resist_cold_per_lvl) / 4).max(0),
        lightning: (row.resist_lightning + (level_ups * row.resist_lightning_per_lvl) / 4).max(0),
        poison: (row.resist_poison + (level_ups * row.resist_poison_per_lvl) / 4).max(0),
    };
    let skill_1_lvl = if hireling.skill_1.is_empty() {
        0
    } else {
        (row.skill_1_lvl + (level_ups * row.skill_1_lvl_per_lvl) / 32).max(1)
    };
    let skill_2_lvl = if hireling.skill_2.is_empty() {
        0
    } else {
        (row.skill_2_lvl + (level_ups * row.skill_2_lvl_per_lvl) / 32).max(1)
    };
    let skill_3_lvl = if hireling.skill_3.is_empty() {
        0
    } else {
        (row.skill_3_lvl + (level_ups * row.skill_3_lvl_per_lvl) / 32).max(1)
    };

    Some(MercenaryBaseStats {
        hireling_id: hireling.hireling_id,
        act: hireling.act,
        level,
        hp,
        defense,
        strength,
        dexterity,
        ar,
        dmg_min,
        dmg_max,
        resistances,
        skill_1: hireling.skill_1.clone(),
        skill_1_lvl,
        skill_2: hireling.skill_2.clone(),
        skill_2_lvl,
        skill_3: hireling.skill_3.clone(),
        skill_3_lvl,
    })
}

/// Calculate naked (unequipped) mercenary base stats from save data and `hireling.txt`.
///
/// If `level_override` is `Some(lvl)`, computes stats at `lvl.clamp(1, 98)` instead of the
/// mercenary's current experience level.
#[must_use]
pub fn calculate_mercenary_base_stats(
    char_data: &D2SStruct,
    resolver: &GameDataResolver<'_>,
    level_override: Option<i32>,
) -> Option<MercenaryBaseStats> {
    if !char_data.is_expansion() || !char_data.has_mercenary() {
        return None;
    }
    let version = if char_data.version.is_valid() {
        char_data.version
    } else {
        SaveVersion::D2R_1X
    };
    let char_resolver = resolver.for_version(version);
    let hireling = char_resolver.get_hireling(char_data.merc_type_id())?;
    if hireling.levels.is_empty() {
        return None;
    }

    let level = level_override
        .map(|lvl| lvl.clamp(1, 98))
        .unwrap_or_else(|| calculate_mercenary_level(char_data.merc_experience(), hireling, 98));
    calculate_hireling_base_stats(hireling.hireling_id, level, &char_resolver)
}

/// Calculate mercenary level, attributes, and resistances from save data and equipped gear.
#[must_use]
pub fn calculate_mercenary_stats(
    char_data: &D2SStruct,
    resolver: &GameDataResolver<'_>,
) -> Option<MercenaryStats> {
    if !char_data.is_expansion() || !char_data.has_mercenary() {
        return None;
    }
    let version = if char_data.version.is_valid() {
        char_data.version
    } else {
        SaveVersion::D2R_1X
    };
    let char_resolver = resolver.for_version(version);
    let hireling = char_resolver.get_hireling(char_data.merc_type_id())?;
    if hireling.levels.is_empty() {
        return None;
    }

    let level = calculate_mercenary_level(char_data.merc_experience(), hireling, 98);
    let row = hireling.level_stats_for(level)?;
    let level_ups = level - row.level;

    // Rust integer division truncates toward zero, matching D2 engine behavior.
    let mut strength = (row.str_base + (level_ups * row.str_per_lvl) / 8).max(10);
    let mut dexterity = (row.dex_base + (level_ups * row.dex_per_lvl) / 8).max(10);
    let mut res = ResistanceStats {
        fire: (row.resist_fire + (level_ups * row.resist_fire_per_lvl) / 4).max(0),
        cold: (row.resist_cold + (level_ups * row.resist_cold_per_lvl) / 4).max(0),
        lightning: (row.resist_lightning + (level_ups * row.resist_lightning_per_lvl) / 4).max(0),
        poison: (row.resist_poison + (level_ups * row.resist_poison_per_lvl) / 4).max(0),
    };
    let mut max_res = ResistanceStats::default_max();

    if let Some(merc_list) = &char_data.mercenary.items
        && !merc_list.items.is_empty()
    {
        let merc_refs: Vec<&D2Item> = merc_list.items.iter().collect();
        let mut str_per_lvl = 0i32;
        let mut dex_per_lvl = 0i32;
        let mut fire_per_lvl = 0i32;
        let mut cold_per_lvl = 0i32;
        let mut light_per_lvl = 0i32;
        let mut poison_per_lvl = 0i32;

        for prop in collect_all_item_properties(&merc_refs, &merc_refs, &char_resolver, version) {
            let val = sat_i32(prop.params.first().copied().unwrap_or(prop.value));
            if apply_resist_stat(&mut res, &mut max_res, prop.stat_id, val) {
                continue;
            }
            match prop.stat_id {
                StatId::STRENGTH => strength += val,
                StatId::DEXTERITY => dexterity += val,
                StatId::STRENGTH_PER_LEVEL => str_per_lvl += val,
                StatId::DEXTERITY_PER_LEVEL => dex_per_lvl += val,
                StatId::COLD_RESIST_PER_LEVEL => cold_per_lvl += val,
                StatId::FIRE_RESIST_PER_LEVEL => fire_per_lvl += val,
                StatId::LIGHTNING_RESIST_PER_LEVEL => light_per_lvl += val,
                StatId::POISON_RESIST_PER_LEVEL => poison_per_lvl += val,
                _ => {}
            }
        }

        strength += str_per_lvl.saturating_mul(level) / 8;
        dexterity += dex_per_lvl.saturating_mul(level) / 8;
        res.fire += fire_per_lvl.saturating_mul(level) / 8;
        res.cold += cold_per_lvl.saturating_mul(level) / 8;
        res.lightning += light_per_lvl.saturating_mul(level) / 8;
        res.poison += poison_per_lvl.saturating_mul(level) / 8;
    }

    Some(MercenaryStats {
        level,
        strength,
        dexterity,
        resistances: res,
        max_resistances: max_res.clamped_max(),
    })
}

/// Compute effective armor defense from `base_defence`, `%ED` (16, 215), and `+Def` (31, 214).
#[must_use]
pub fn calculate_effective_defence(
    base_defence: i32,
    parsed_props: &[ParsedProperty],
    char_level: Option<u32>,
    resolver: Option<&GameDataResolver<'_>>,
) -> i32 {
    let mut ed_pct = 0i64;
    let mut flat_def = 0i64;
    for prop in parsed_props {
        let val = prop.params.first().copied().unwrap_or(prop.value);
        match prop.stat_id {
            StatId::ARMOR_PERCENT => ed_pct = ed_pct.saturating_add(val),
            StatId::ARMOR_CLASS => flat_def = flat_def.saturating_add(val),
            StatId::ARMOR_PER_LEVEL | StatId::ARMOR_PERCENT_PER_LEVEL => {
                if let Some(lvl) = char_level.filter(|&l| l > 0) {
                    let stat = resolver.and_then(|r| r.get_stat(prop.stat_id));
                    let scaled = if stat.is_some() {
                        let mut a = [val, 0, 0, 0];
                        adjust_property_values(prop.stat_id, &mut a, stat, Some(lvl))
                    } else {
                        Some(ScaledValue::Int(val.saturating_mul(i64::from(lvl)) >> 3))
                    };
                    if let Some(ScaledValue::Int(s)) = scaled {
                        if prop.stat_id == StatId::ARMOR_PER_LEVEL {
                            flat_def = flat_def.saturating_add(s);
                        } else {
                            ed_pct = ed_pct.saturating_add(s);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let scaled_base =
        i64::from(base_defence).saturating_mul((100i64.saturating_add(ed_pct)).max(0));
    sat_i32((scaled_base / 100).saturating_add(flat_def))
}

fn sat_i32(v: i64) -> i32 {
    i32::try_from(v).unwrap_or(if v < 0 { i32::MIN } else { i32::MAX })
}

/// Convert per-frame poison damage to `(total_min, total_max, duration_seconds)`.
#[must_use]
pub const fn convert_poison_damage(d_min: i64, d_max: i64, frames: i64) -> Option<(i64, i64, i64)> {
    if frames <= 0 {
        return None;
    }
    let p_min = if d_min > 0 {
        (d_min.saturating_mul(frames).saturating_add(128)) >> 8
    } else {
        0
    };
    let p_max = if d_max > 0 {
        (d_max.saturating_mul(frames).saturating_add(128)) >> 8
    } else {
        0
    };
    let seconds = frames / 25;
    if p_max <= 0 || seconds <= 0 {
        return None;
    }
    Some((p_min, p_max, seconds))
}

const DAMAGE_VARIANT_GROUPS: [(StatId, StatId, StatId); 2] = [
    (
        StatId::MIN_DAMAGE,
        StatId::SECONDARY_MIN_DAMAGE,
        StatId::THROW_MIN_DAMAGE,
    ),
    (
        StatId::MAX_DAMAGE,
        StatId::SECONDARY_MAX_DAMAGE,
        StatId::THROW_MAX_DAMAGE,
    ),
];

const fn is_damage_stat(stat_id: StatId) -> bool {
    matches!(
        stat_id,
        StatId::MIN_DAMAGE
            | StatId::MAX_DAMAGE
            | StatId::SECONDARY_MIN_DAMAGE
            | StatId::SECONDARY_MAX_DAMAGE
            | StatId::THROW_MIN_DAMAGE
            | StatId::THROW_MAX_DAMAGE
    )
}

fn resolve_damage_group(
    p_val: Option<i64>,
    s_val: Option<i64>,
    t_val: Option<i64>,
) -> (Option<i64>, Option<i64>) {
    match (p_val, s_val) {
        (None, None) => (None, t_val),
        (Some(p), None) => (Some(p), t_val.filter(|&t| t != p)),
        (None, Some(s)) => (Some(s), t_val.filter(|&t| t != s)),
        (Some(p), Some(s)) => (Some(p.max(s)), t_val.filter(|&t| t != p && t != s)),
    }
}

/// Canonicalize flat 1H/2H/Throw damage stats within one property source before summing.
#[must_use]
pub fn normalize_damage_props(parsed_props: Vec<ParsedProperty>) -> Vec<ParsedProperty> {
    if !parsed_props.iter().any(|p| is_damage_stat(p.stat_id)) {
        return parsed_props;
    }

    let mut totals: HashMap<StatId, i64> = HashMap::new();
    for p in &parsed_props {
        if is_damage_stat(p.stat_id) {
            let val = p.params.first().copied().unwrap_or(p.value);
            *totals.entry(p.stat_id).or_insert(0) += val;
        }
    }

    let mut resolved: HashMap<StatId, i64> = HashMap::new();
    for (primary, secondary, throw_id) in DAMAGE_VARIANT_GROUPS {
        let (canon, throw_val) = resolve_damage_group(
            totals.get(&primary).copied(),
            totals.get(&secondary).copied(),
            totals.get(&throw_id).copied(),
        );
        if let Some(c) = canon {
            resolved.insert(primary, c);
        }
        if let Some(t) = throw_val {
            resolved.insert(throw_id, t);
        }
    }

    let mut emitted: HashSet<StatId> = HashSet::new();
    let mut normalized = Vec::with_capacity(parsed_props.len());
    for prop in parsed_props {
        if !is_damage_stat(prop.stat_id) {
            normalized.push(prop);
            continue;
        }
        let group_idx = usize::from(!matches!(
            prop.stat_id,
            StatId::MIN_DAMAGE | StatId::SECONDARY_MIN_DAMAGE | StatId::THROW_MIN_DAMAGE
        ));
        let (primary, _, throw_id) = DAMAGE_VARIANT_GROUPS[group_idx];
        let target = if prop.stat_id == throw_id {
            throw_id
        } else {
            primary
        };
        if let Some(&val) = resolved.get(&target)
            && emitted.insert(target)
        {
            normalized.push(ParsedProperty {
                stat_id: target,
                value: val,
                params: vec![val],
            });
        }
    }
    normalized
}

/// Resolved numeric min/max/(poison duration) values for a paired elemental stat group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupedElementalDamage {
    pub min_id: StatId,
    pub d_min: i64,
    pub d_max: i64,
    pub seconds: Option<i64>,
    pub present_ids: Vec<StatId>,
}

/// Numeric elemental damage ranges and equal min/max enhanced damage extracted from stats.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GroupedDamageValues {
    pub elemental: Vec<GroupedElementalDamage>,
    pub equal_enhanced_damage: Option<i64>,
    pub ed_present_ids: Vec<StatId>,
}

/// Aggregated item summary stats with collapsed 1H/2H/Throw damage and all-resistance floor.
#[derive(Debug, Clone)]
pub struct AggregatedSummaryProps {
    pub ordered_keys: Vec<SummaryPropKey>,
    pub aggregated: HashMap<SummaryPropKey, Vec<i64>>,
    pub prop_id_map: HashMap<SummaryPropKey, StatId>,
    pub raw_val_map: HashMap<SummaryPropKey, i64>,
    pub dmg_pair_map: HashMap<SummaryPropKey, (SummaryPropKey, i64, i64)>,
    pub min_all_res: i64,
    pub res_keys: [SummaryPropKey; 4],
}

/// Sum grouped elemental and enhanced-damage stats and resolve numeric display ranges.
#[must_use]
pub fn extract_grouped_damage_values(parsed_props: &[ParsedProperty]) -> GroupedDamageValues {
    const ELEMENTAL_GROUPS: [(StatId, StatId, Option<StatId>, bool); 5] = [
        (StatId::FIRE_MIN_DAM, StatId::FIRE_MAX_DAM, None, false),
        (StatId::LIGHT_MIN_DAM, StatId::LIGHT_MAX_DAM, None, false),
        (StatId::MAGIC_MIN_DAM, StatId::MAGIC_MAX_DAM, None, false),
        (
            StatId::COLD_MIN_DAM,
            StatId::COLD_MAX_DAM,
            Some(StatId::COLD_LENGTH),
            false,
        ),
        (
            StatId::POISON_MIN_DAM,
            StatId::POISON_MAX_DAM,
            Some(StatId::POISON_LENGTH),
            true,
        ),
    ];

    let mut totals: HashMap<StatId, i64> = HashMap::new();
    let mut first_params: HashMap<StatId, &[i64]> = HashMap::new();
    let mut poison_len_count = 0i64;

    for prop in parsed_props {
        if !matches!(
            prop.stat_id,
            StatId::MAX_DAMAGE_PERCENT
                | StatId::MIN_DAMAGE_PERCENT
                | StatId::FIRE_MIN_DAM
                | StatId::FIRE_MAX_DAM
                | StatId::LIGHT_MIN_DAM
                | StatId::LIGHT_MAX_DAM
                | StatId::MAGIC_MIN_DAM
                | StatId::MAGIC_MAX_DAM
                | StatId::COLD_MIN_DAM
                | StatId::COLD_MAX_DAM
                | StatId::COLD_LENGTH
                | StatId::POISON_MIN_DAM
                | StatId::POISON_MAX_DAM
                | StatId::POISON_LENGTH
        ) {
            continue;
        }
        let val = prop.params.first().copied().unwrap_or(prop.value);
        *totals.entry(prop.stat_id).or_insert(0) += val;
        if !prop.params.is_empty() {
            first_params.entry(prop.stat_id).or_insert(&prop.params);
        }
        if prop.stat_id == StatId::POISON_LENGTH && val > 0 {
            poison_len_count += 1;
        }
    }

    if totals.is_empty() {
        return GroupedDamageValues::default();
    }

    let mut elemental = Vec::new();
    for (min_id, max_id, len_id, is_poison) in ELEMENTAL_GROUPS {
        if !totals.contains_key(&min_id) {
            continue;
        }
        let (mut d_min, mut d_max, frames) = if let Some(&max_v) = totals.get(&max_id) {
            let raw_frames = len_id.and_then(|id| totals.get(&id).copied()).unwrap_or(0);
            let f = if is_poison && poison_len_count > 1 {
                raw_frames / poison_len_count
            } else {
                raw_frames
            };
            (totals[&min_id], max_v, f)
        } else {
            let Some(p) = first_params.get(&min_id) else {
                continue;
            };
            if p.len() < 2 {
                continue;
            }
            let f = p.get(2).copied().unwrap_or(0);
            if (is_poison && f == 0) || (!is_poison && p[1] == 0) {
                continue;
            }
            (p[0], p[1], f)
        };

        let seconds = if is_poison {
            let Some((p_min, p_max, secs)) = convert_poison_damage(d_min, d_max, frames) else {
                continue;
            };
            d_min = p_min;
            d_max = p_max;
            Some(secs)
        } else {
            if d_max <= 0 {
                continue;
            }
            None
        };

        if d_min != d_max && !(0 < d_min && d_min < d_max) {
            continue;
        }

        let mut present_ids = Vec::new();
        for sid in [Some(min_id), Some(max_id), len_id].into_iter().flatten() {
            if totals.contains_key(&sid) {
                present_ids.push(sid);
            }
        }
        elemental.push(GroupedElementalDamage {
            min_id,
            d_min,
            d_max,
            seconds,
            present_ids,
        });
    }

    let (equal_enhanced_damage, ed_present_ids) = if let (Some(&ed17), Some(&ed18)) = (
        totals.get(&StatId::MAX_DAMAGE_PERCENT),
        totals.get(&StatId::MIN_DAMAGE_PERCENT),
    ) {
        if ed17 == ed18 {
            (
                Some(ed17),
                vec![StatId::MAX_DAMAGE_PERCENT, StatId::MIN_DAMAGE_PERCENT],
            )
        } else {
            (None, Vec::new())
        }
    } else if totals.contains_key(&StatId::MAX_DAMAGE_PERCENT)
        && let Some(p) = first_params.get(&StatId::MAX_DAMAGE_PERCENT)
        && p.len() >= 2
        && p[0] == p[1]
        && p[0] != 0
    {
        (Some(p[0]), vec![StatId::MAX_DAMAGE_PERCENT])
    } else {
        (None, Vec::new())
    };

    GroupedDamageValues {
        elemental,
        equal_enhanced_damage,
        ed_present_ids,
    }
}

/// Stack identical summary stats, collapse 1H/2H/Throw damage, and compute all-resistance floor.
#[must_use]
pub fn aggregate_summary_properties(
    parsed_props: &[ParsedProperty],
    resolver: &GameDataResolver<'_>,
) -> AggregatedSummaryProps {
    let mut ordered_keys: Vec<SummaryPropKey> = Vec::new();
    let mut aggregated: HashMap<SummaryPropKey, Vec<i64>> = HashMap::new();
    let mut prop_id_map: HashMap<SummaryPropKey, StatId> = HashMap::new();
    let mut raw_val_map: HashMap<SummaryPropKey, i64> = HashMap::new();

    for (idx, prop) in parsed_props.iter().enumerate() {
        let p_list = if prop.params.is_empty() {
            vec![prop.value]
        } else {
            prop.params.clone()
        };
        let stat = resolver.get_stat(prop.stat_id);

        if stat.is_none()
            || matches!(
                prop.stat_id,
                StatId::STATE
                    | StatId::ITEM_AURA
                    | StatId::REANIMATE
                    | StatId::SKILL_ON_ATTACK
                    | StatId::SKILL_ON_KILL
                    | StatId::SKILL_ON_DEATH
                    | StatId::SKILL_ON_HIT
                    | StatId::SKILL_ON_LEVELUP
                    | StatId::SKILL_ON_GETHIT
                    | StatId::CHARGED_SKILL
            )
        {
            let key = SummaryPropKey::Indexed(prop.stat_id, idx);
            ordered_keys.push(key);
            aggregated.insert(key, p_list);
            prop_id_map.insert(key, prop.stat_id);
            raw_val_map.insert(key, prop.value);
        } else if matches!(
            prop.stat_id,
            StatId::CLASS_SKILLS
                | StatId::OSKILL
                | StatId::SINGLE_SKILL
                | StatId::TOHIT_VERSUS_MONSTER
                | StatId::DAMAGE_VERSUS_MONSTER
        ) && p_list.len() >= 2
        {
            let key = SummaryPropKey::Param1(prop.stat_id, p_list[0]);
            if let Some(existing) = aggregated.get_mut(&key) {
                existing[1] += p_list[1];
            } else {
                ordered_keys.push(key);
                aggregated.insert(key, p_list);
                prop_id_map.insert(key, prop.stat_id);
                raw_val_map.insert(key, prop.value);
            }
        } else if prop.stat_id == StatId::SKILL_TAB && p_list.len() >= 3 {
            let key = SummaryPropKey::Param2(prop.stat_id, p_list[0], p_list[1]);
            if let Some(existing) = aggregated.get_mut(&key) {
                existing[2] += p_list[2];
            } else {
                ordered_keys.push(key);
                aggregated.insert(key, p_list);
                prop_id_map.insert(key, prop.stat_id);
                raw_val_map.insert(key, prop.value);
            }
        } else {
            let val = p_list[0];
            let key = SummaryPropKey::Simple(prop.stat_id);
            if let Some(existing) = aggregated.get_mut(&key) {
                existing[0] += val;
            } else {
                ordered_keys.push(key);
                aggregated.insert(key, vec![val]);
                prop_id_map.insert(key, prop.stat_id);
                raw_val_map.insert(key, prop.value);
            }
        }
    }

    // Collapse 1H/2H/Throw damage variants.
    for (primary, secondary, throw_id) in DAMAGE_VARIANT_GROUPS {
        let p_key = SummaryPropKey::Simple(primary);
        let s_key = SummaryPropKey::Simple(secondary);
        let t_key = SummaryPropKey::Simple(throw_id);
        let (canon, throw_val) = resolve_damage_group(
            aggregated.get(&p_key).map(|v| v[0]),
            aggregated.get(&s_key).map(|v| v[0]),
            aggregated.get(&t_key).map(|v| v[0]),
        );
        if aggregated.remove(&s_key).is_some() {
            if !aggregated.contains_key(&p_key)
                && !prop_id_map.contains_key(&p_key)
                && let Some(pos) = ordered_keys.iter().position(|&k| k == s_key)
            {
                ordered_keys[pos] = p_key;
                prop_id_map.insert(p_key, primary);
                if let Some(&rv) = raw_val_map.get(&s_key) {
                    raw_val_map.insert(p_key, rv);
                }
            } else {
                ordered_keys.retain(|&k| k != s_key);
            }
        }
        if let Some(c) = canon {
            aggregated.insert(p_key, vec![c]);
        }
        if throw_val.is_none() && aggregated.remove(&t_key).is_some() {
            ordered_keys.retain(|&k| k != t_key);
        }
    }

    let mut dmg_pair_map = HashMap::new();
    let min_key = SummaryPropKey::Simple(StatId::MIN_DAMAGE);
    let max_key = SummaryPropKey::Simple(StatId::MAX_DAMAGE);
    if let (Some(min_v), Some(max_v)) = (aggregated.get(&min_key), aggregated.get(&max_key)) {
        let (d_min, d_max) = (min_v[0], max_v[0]);
        if 0 < d_min && d_min < d_max {
            dmg_pair_map.insert(min_key, (max_key, d_min, d_max));
            dmg_pair_map.insert(max_key, (min_key, d_min, d_max));
        }
    }

    let res_keys = [
        SummaryPropKey::Simple(StatId::FIRE_RESIST),
        SummaryPropKey::Simple(StatId::LIGHTNING_RESIST),
        SummaryPropKey::Simple(StatId::COLD_RESIST),
        SummaryPropKey::Simple(StatId::POISON_RESIST),
    ];
    let min_all_res = if res_keys.iter().all(|k| aggregated.contains_key(k)) {
        let vals: [i64; 4] = std::array::from_fn(|i| aggregated[&res_keys[i]][0]);
        if vals.iter().all(|&v| v > 0) {
            vals.into_iter().min().unwrap_or(0)
        } else {
            0
        }
    } else {
        0
    };

    AggregatedSummaryProps {
        ordered_keys,
        aggregated,
        prop_id_map,
        raw_val_map,
        dmg_pair_map,
        min_all_res,
        res_keys,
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
    fn sorc_fixture_advanced_and_merc_stats_match_python() {
        let root = repo_root();
        let ctx = GameDataContext::load_from_dir(root.join("data"), "enUS").unwrap();
        let (sorc, _) = load_d2s(root.join("tests/fixtures/Sorc.d2s"), &ctx.game_data).unwrap();
        let resolver = ctx.resolver(sorc.version);

        assert_eq!(current_difficulty(&sorc), Difficulty::Normal);
        let adv = calculate_advanced_stats(&sorc, &resolver);
        assert_eq!(
            adv.resistances,
            ResistanceStats {
                fire: 0,
                cold: 5,
                lightning: 14,
                poison: 30,
            }
        );
        assert_eq!(adv.fhr, 35);
        assert_eq!(adv.fcr, 65);
        assert_eq!(adv.frw, 25);
        assert_eq!(adv.ias, 0);
        assert_eq!(adv.mf, 5);

        let merc = calculate_mercenary_stats(&sorc, &resolver).expect("Sorc has a mercenary");
        assert_eq!(merc.level, 7);
        assert_eq!(merc.strength, 40);
        assert_eq!(merc.dexterity, 53);
        assert_eq!(
            merc.resistances,
            ResistanceStats {
                fire: 8,
                cold: 8,
                lightning: 8,
                poison: 8,
            }
        );
    }

    #[test]
    fn act5_hirelings_load_skill3_and_synthesize_stats() {
        let root = repo_root();
        let ctx = GameDataContext::load_from_dir(root.join("data"), "enUS").unwrap();
        let resolver = ctx.resolver(SaveVersion::D2R_1X);

        // Act 5 Frenzy (Hell, ID 38): Frenzy / Iron Skin / Taunt
        let frenzy = calculate_hireling_base_stats(38, 90, &resolver)
            .expect("Act 5 Frenzy hireling ID 38 exists");
        assert_eq!(frenzy.act, 5);
        assert_eq!(frenzy.level, 90);
        assert_eq!(frenzy.skill_1, "Frenzy");
        assert_eq!(frenzy.skill_2, "Iron Skin");
        assert_eq!(frenzy.skill_3, "Taunt");
        assert!(frenzy.skill_1_lvl >= 15);
        assert!(frenzy.skill_2_lvl >= 13);
        assert!(frenzy.skill_3_lvl >= 18);

        // Act 5 2H (Hell, ID 28): Bash / Stun / Battle Cry
        let bash = calculate_hireling_base_stats(28, 98, &resolver)
            .expect("Act 5 2H hireling ID 28 exists");
        assert_eq!(bash.act, 5);
        assert_eq!(bash.level, 98);
        assert_eq!(bash.skill_1, "Bash");
        assert_eq!(bash.skill_2, "Stun");
        assert_eq!(bash.skill_3, "Battle Cry");
        assert!(bash.skill_3_lvl >= 20);
    }
}
