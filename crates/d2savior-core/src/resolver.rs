//! Unified versioned lookup, localization, and socket/set modifier resolution facade.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::enums::{CharClass, SkillId, StatId};
use crate::loader::{DataError, DataSource, FsDataSource, GameData};
use crate::localized_data::{LocTable, LocalizedData};
use crate::models::{
    GemInfo, GemMod, HirelingInfo, ItemCode, ItemMetaData, ItemTypeInfo, MagicAffixInfo,
    PropertyInfo, PropertyMetaDataItem, RuneWordInfo, SetBonusMod, SetInfo, SetItemInfo, StatInfo,
    UniqueItemInfo, VersionData,
};
use crate::property_list::ParsedProperty;
use crate::versions::SaveVersion;

/// Owned bundle of [`GameData`] and optional [`LocalizedData`].
///
/// Create once at startup and borrow lightweight [`GameDataResolver`] views from it.
#[derive(Debug, Clone)]
pub struct GameDataContext {
    pub game_data: GameData,
    pub loc: Option<LocalizedData>,
}

impl GameDataContext {
    /// Load both game tables and localization JSON from `source` for `lang`.
    pub fn load(source: &dyn DataSource, lang: &str) -> Result<Self, DataError> {
        let game_data = GameData::load(source)?;
        let loc = LocalizedData::load(source, lang)?;
        Ok(Self {
            game_data,
            loc: Some(loc),
        })
    }

    /// Load both game tables and localization JSON from a filesystem data directory.
    pub fn load_from_dir(base_dir: impl Into<PathBuf>, lang: &str) -> Result<Self, DataError> {
        let source = FsDataSource::new(base_dir);
        Self::load(&source, lang)
    }

    /// Load both game tables and localization JSON from embedded data (`embed-data` feature).
    #[cfg(feature = "embed-data")]
    pub fn load_embedded(lang: &str) -> Result<Self, DataError> {
        Self::load(&crate::loader::EmbeddedDataSource, lang)
    }

    /// Borrow a [`GameDataResolver`] pinned to `version`.
    #[must_use]
    pub const fn resolver(&self, version: SaveVersion) -> GameDataResolver<'_> {
        GameDataResolver::new(&self.game_data, self.loc.as_ref(), version)
    }
}

/// Lightweight, zero-copy view unifying [`VersionData`] lookups, localization, and modifiers.
#[derive(Debug, Clone, Copy)]
pub struct GameDataResolver<'a> {
    game_data: &'a GameData,
    data: &'a VersionData,
    loc: Option<&'a LocalizedData>,
    version: SaveVersion,
}

impl<'a> GameDataResolver<'a> {
    /// Construct a resolver for `version` borrowing `game_data` and optional `loc`.
    #[must_use]
    pub const fn new(
        game_data: &'a GameData,
        loc: Option<&'a LocalizedData>,
        version: SaveVersion,
    ) -> Self {
        let data = game_data.for_version(version);
        Self {
            game_data,
            data,
            loc,
            version,
        }
    }

    /// Return a resolver view for another `version` sharing the same underlying tables.
    #[must_use]
    pub const fn for_version(self, version: SaveVersion) -> Self {
        if self.version.raw() == version.raw() {
            return self;
        }
        Self::new(self.game_data, self.loc, version)
    }

    #[must_use]
    pub const fn version(&self) -> SaveVersion {
        self.version
    }

    #[must_use]
    pub const fn data(&self) -> &'a VersionData {
        self.data
    }

    #[must_use]
    pub const fn game_data(&self) -> &'a GameData {
        self.game_data
    }

    #[must_use]
    pub const fn loc(&self) -> Option<&'a LocalizedData> {
        self.loc
    }

    #[must_use]
    pub fn lang(&self) -> &str {
        self.loc.map_or("enUS", LocalizedData::lang)
    }

    #[must_use]
    pub fn get_item(&self, code: impl Into<ItemCode>) -> Option<&'a ItemTypeInfo> {
        self.data.get_item(code)
    }

    #[must_use]
    pub fn get_skill_name(&self, skill_id: SkillId) -> &str {
        let canonical_id = self.data.get_skill_display_id(skill_id);
        if let Some(loc) = self.loc {
            for candidate in [Some(skill_id), canonical_id].into_iter().flatten() {
                if let Some(name) = loc.get_skill_name_by_id(candidate)
                    && name != "Unknown Skill"
                {
                    return name;
                }
            }
        }
        canonical_id
            .and_then(|id| self.data.get_skill_name(id))
            .or_else(|| self.data.get_skill_name(skill_id))
            .unwrap_or("")
    }

    #[must_use]
    pub fn get_runeword(&self, runeword_id: u16) -> Option<&'a RuneWordInfo> {
        self.data.get_runeword(runeword_id)
    }

    #[must_use]
    pub fn get_unique_item(&self, unique_id: u16) -> Option<&'a UniqueItemInfo> {
        self.data.get_unique_item(unique_id)
    }

    #[must_use]
    pub fn get_set_item(&self, set_id: u16) -> Option<&'a SetItemInfo> {
        self.data.get_set_item(set_id)
    }

    #[must_use]
    pub fn get_set(&self, set_name: &str) -> Option<&'a SetInfo> {
        self.data.get_set(set_name)
    }

    #[must_use]
    pub fn get_magic_prefix(&self, prefix_id: u16) -> Option<&'a MagicAffixInfo> {
        self.data.get_magic_prefix(prefix_id)
    }

    #[must_use]
    pub fn get_magic_suffix(&self, suffix_id: u16) -> Option<&'a MagicAffixInfo> {
        self.data.get_magic_suffix(suffix_id)
    }

    #[must_use]
    pub fn magic_prefixes(&self) -> &'a std::collections::HashMap<u16, MagicAffixInfo> {
        &self.data.magic_prefixes
    }

    #[must_use]
    pub fn magic_suffixes(&self) -> &'a std::collections::HashMap<u16, MagicAffixInfo> {
        &self.data.magic_suffixes
    }

    #[must_use]
    pub fn all_items(
        &self,
    ) -> &'a std::collections::HashMap<crate::models::ItemCode, ItemTypeInfo> {
        &self.data.items
    }

    #[must_use]
    pub fn get_rare_prefix(&self, prefix_id: u16) -> Option<&'a str> {
        self.data.get_rare_prefix(prefix_id)
    }

    #[must_use]
    pub fn get_rare_suffix(&self, suffix_id: u16) -> Option<&'a str> {
        self.data.get_rare_suffix(suffix_id)
    }

    #[must_use]
    pub fn get_stat(&self, stat_id: StatId) -> Option<&'a StatInfo> {
        self.data.get_stat(stat_id)
    }

    #[must_use]
    pub fn get_property(&self, prop_id: u16) -> Option<&'a PropertyInfo> {
        self.data.get_property(prop_id)
    }

    #[must_use]
    pub fn get_item_meta(&self, type_id: ItemCode) -> Option<ItemMetaData> {
        self.data.get_item_meta(type_id)
    }

    #[must_use]
    pub fn get_property_meta(&self, stat_id: StatId) -> Option<&'a PropertyMetaDataItem> {
        self.data.get_property_meta(stat_id)
    }

    #[must_use]
    pub fn is_beltable(&self, item_code: &str) -> bool {
        self.data.is_beltable(item_code)
    }

    #[must_use]
    pub fn get_belt_rows(&self, item_code: &str) -> u8 {
        self.data.get_belt_rows(item_code)
    }

    #[must_use]
    pub fn get_max_sockets(&self, item_code: &str, ilvl: u8) -> u8 {
        self.data.get_max_sockets(item_code, ilvl)
    }

    #[must_use]
    pub fn is_descendant(&self, item_type_code: &str, ancestor_code: &str) -> bool {
        self.data.is_descendant(item_type_code, ancestor_code)
    }

    #[must_use]
    pub fn item_type_class(&self, item_type_code: &str) -> Option<&str> {
        self.data
            .type_class
            .get(&item_type_code.trim().to_ascii_lowercase())
            .map(String::as_str)
    }

    #[must_use]
    pub fn get_item_modifier<'b>(&self, key: &'b str) -> &'b str
    where
        'a: 'b,
    {
        self.loc.map_or(key, |loc| loc.get_item_modifier(key))
    }

    #[must_use]
    pub fn get_gem_info(&self, code: &str) -> Option<&'a GemInfo> {
        self.data.get_gem_info(code)
    }

    #[must_use]
    pub fn get_hireling(&self, hireling_id: u16) -> Option<&'a HirelingInfo> {
        self.data.get_hireling(hireling_id)
    }

    /// Return parsed properties granted by gem/rune `gem_code` when socketed into `parent_code`.
    #[must_use]
    pub fn get_socket_properties_for_code(
        &self,
        parent_code: Option<&str>,
        gem_code: &str,
    ) -> Vec<ParsedProperty> {
        let norm_code = gem_code.trim();
        if norm_code.is_empty() {
            return Vec::new();
        }
        let Some(gem_info) = self.data.get_gem_info(norm_code) else {
            return Vec::new();
        };

        let parent_type = parent_code
            .and_then(|c| self.data.get_item(c))
            .map(|info| {
                if !info.item_class.is_empty() {
                    info.item_class.trim()
                } else {
                    info.item_type.trim()
                }
            })
            .unwrap_or("");

        let mods: &[GemMod] = if self.data.is_descendant(parent_type, "shld") {
            &gem_info.shield_mods
        } else if self.data.is_descendant(parent_type, "weap") {
            &gem_info.weapon_mods
        } else {
            &gem_info.helm_mods
        };

        let mut result = Vec::new();
        for m in mods {
            result.extend(self.resolve_mod_to_properties(
                &m.code,
                i64::from(m.min_val),
                i64::from(m.max_val),
                i64::from(m.param),
                None,
            ));
        }
        result
    }

    /// Convert a [`SetBonusMod`] (from `sets.txt` or `runes.txt`) into [`ParsedProperty`] entries.
    #[must_use]
    pub fn set_mod_to_properties(&self, m: &SetBonusMod) -> Vec<ParsedProperty> {
        let param_int = m.param.trim().parse::<i64>().unwrap_or(0);
        self.resolve_mod_to_properties(
            &m.code,
            i64::from(m.min_val),
            i64::from(m.max_val),
            param_int,
            Some(m),
        )
    }

    /// Return `(req_pieces, props)` for all set-wide partial and full bonuses in ascending tier order.
    #[must_use]
    pub fn get_set_bonus_tiers(&self, set_name: &str) -> Vec<(u8, Vec<ParsedProperty>)> {
        let Some(set_info) = self.get_set(set_name) else {
            return Vec::new();
        };
        let mut tiers: BTreeMap<u8, Vec<ParsedProperty>> = BTreeMap::new();
        for (&req_pieces, mods) in &set_info.partial_bonuses {
            let props: Vec<ParsedProperty> = mods
                .iter()
                .flat_map(|m| self.set_mod_to_properties(m))
                .collect();
            if !props.is_empty() {
                tiers.entry(req_pieces).or_default().extend(props);
            }
        }
        if !set_info.full_bonuses.is_empty() && set_info.piece_count >= 2 {
            let full_props: Vec<ParsedProperty> = set_info
                .full_bonuses
                .iter()
                .flat_map(|m| self.set_mod_to_properties(m))
                .collect();
            if !full_props.is_empty() {
                tiers
                    .entry(set_info.piece_count)
                    .or_default()
                    .extend(full_props);
            }
        }
        tiers.into_iter().collect()
    }

    /// Return parsed properties for active set-wide partial/full bonuses at `piece_count`.
    #[must_use]
    pub fn get_active_set_bonuses(&self, set_name: &str, piece_count: u8) -> Vec<ParsedProperty> {
        if piece_count < 2 {
            return Vec::new();
        }
        self.get_set_bonus_tiers(set_name)
            .into_iter()
            .filter(|(req, _)| piece_count >= *req)
            .flat_map(|(_, props)| props)
            .collect()
    }

    fn resolve_ranged_mod(
        &self,
        code: &str,
        min_val: i64,
        max_val: i64,
        param_int: i64,
        include_len: bool,
    ) -> Option<Vec<ParsedProperty>> {
        let prop = self.data.get_property_by_code(code)?;
        let pairs: &[(&str, i64)] = if include_len {
            &[
                (&prop.slots[0].stat, min_val),
                (&prop.slots[1].stat, max_val),
                (&prop.slots[2].stat, param_int),
            ]
        } else {
            &[
                (&prop.slots[0].stat, min_val),
                (&prop.slots[1].stat, max_val),
            ]
        };
        let mut out = Vec::with_capacity(pairs.len());
        for &(stat_name, val) in pairs {
            if stat_name.is_empty() {
                return None;
            }
            let stat_info = self.data.get_stat_by_name(stat_name)?;
            out.push(ParsedProperty {
                stat_id: StatId(stat_info.stat_id),
                value: val,
                params: vec![val],
            });
        }
        Some(out)
    }

    fn resolve_prop_stats(
        &self,
        prop: &PropertyInfo,
        min_val: i64,
        param_int: i64,
    ) -> Vec<ParsedProperty> {
        let params = if param_int != 0 {
            vec![param_int, min_val]
        } else {
            vec![min_val]
        };
        prop.slots[..5]
            .iter()
            .filter(|slot| !slot.stat.is_empty())
            .filter_map(|slot| {
                let stat_info = self.data.get_stat_by_name(&slot.stat)?;
                Some(ParsedProperty {
                    stat_id: StatId(stat_info.stat_id),
                    value: min_val,
                    params: params.clone(),
                })
            })
            .collect()
    }

    fn parse_skill_param(&self, param: &str) -> Option<i64> {
        let raw = param.trim();
        if raw.is_empty() {
            return None;
        }
        raw.parse::<i64>().ok().or_else(|| {
            self.data
                .get_skill_id_by_name(raw)
                .map(|id| i64::from(id.raw()))
        })
    }

    fn resolve_prop_set_mod(
        &self,
        prop: &PropertyInfo,
        m: &SetBonusMod,
        param_int: i64,
    ) -> Vec<ParsedProperty> {
        let min_val = i64::from(m.min_val);
        let max_val = i64::from(m.max_val);
        let s0 = &prop.slots[0];
        match s0.func {
            24 => Vec::new(),
            10 if !s0.stat.is_empty() => self
                .data
                .get_stat_by_name(&s0.stat)
                .map(|si| {
                    vec![ParsedProperty {
                        stat_id: StatId(si.stat_id),
                        value: min_val,
                        params: vec![param_int % 3, param_int / 3, min_val],
                    }]
                })
                .unwrap_or_default(),
            21 if !s0.stat.is_empty() => self
                .data
                .get_stat_by_name(&s0.stat)
                .map(|si| {
                    vec![ParsedProperty {
                        stat_id: StatId(si.stat_id),
                        value: min_val,
                        params: vec![i64::from(s0.val), min_val],
                    }]
                })
                .unwrap_or_default(),
            22 if !s0.stat.is_empty() => {
                let Some(skill_id) = self.parse_skill_param(&m.param) else {
                    return Vec::new();
                };
                self.data
                    .get_stat_by_name(&s0.stat)
                    .map(|si| {
                        vec![ParsedProperty {
                            stat_id: StatId(si.stat_id),
                            value: min_val,
                            params: vec![skill_id, min_val],
                        }]
                    })
                    .unwrap_or_default()
            }
            17 if !s0.stat.is_empty() => {
                let val = if param_int != 0 { param_int } else { min_val };
                self.data
                    .get_stat_by_name(&s0.stat)
                    .map(|si| {
                        vec![ParsedProperty {
                            stat_id: StatId(si.stat_id),
                            value: val,
                            params: vec![val],
                        }]
                    })
                    .unwrap_or_default()
            }
            11 if !s0.stat.is_empty() => {
                let Some(skill_id) = self.parse_skill_param(&m.param) else {
                    return Vec::new();
                };
                self.data
                    .get_stat_by_name(&s0.stat)
                    .map(|si| {
                        vec![ParsedProperty {
                            stat_id: StatId(si.stat_id),
                            value: max_val,
                            params: vec![max_val, skill_id, min_val],
                        }]
                    })
                    .unwrap_or_default()
            }
            _ => self.resolve_prop_stats(prop, min_val, param_int),
        }
    }

    fn resolve_mod_to_properties(
        &self,
        code: &str,
        min_val: i64,
        max_val: i64,
        param_int: i64,
        set_mod: Option<&SetBonusMod>,
    ) -> Vec<ParsedProperty> {
        if matches!(
            code,
            "dmg-fire" | "dmg-ltng" | "dmg-cold" | "dmg-pois" | "dmg-norm" | "dmg-mag"
        ) && let Some(ranged) = self.resolve_ranged_mod(
            code,
            min_val,
            max_val,
            param_int,
            matches!(code, "dmg-cold" | "dmg-pois"),
        ) {
            return ranged;
        }
        if code == "dmg-elem"
            && let Some(prop) = self.data.get_property_by_code(code)
        {
            let mut out = Vec::new();
            for slot in &prop.slots {
                if slot.stat.is_empty() {
                    continue;
                }
                let val = match slot.func {
                    15 => min_val,
                    16 => max_val,
                    _ => param_int,
                };
                if let Some(si) = self.data.get_stat_by_name(&slot.stat) {
                    out.push(ParsedProperty {
                        stat_id: StatId(si.stat_id),
                        value: val,
                        params: vec![val],
                    });
                }
            }
            if !out.is_empty() {
                return out;
            }
        }

        match code {
            "dmg%" => {
                return vec![
                    ParsedProperty {
                        stat_id: StatId::MAX_DAMAGE_PERCENT,
                        value: min_val,
                        params: vec![min_val],
                    },
                    ParsedProperty {
                        stat_id: StatId::MIN_DAMAGE_PERCENT,
                        value: min_val,
                        params: vec![min_val],
                    },
                ];
            }
            "dmg-min" => {
                return vec![ParsedProperty {
                    stat_id: StatId::MIN_DAMAGE,
                    value: min_val,
                    params: vec![min_val],
                }];
            }
            "dmg-max" => {
                return vec![ParsedProperty {
                    stat_id: StatId::MAX_DAMAGE,
                    value: min_val,
                    params: vec![min_val],
                }];
            }
            "indestruct" => {
                return vec![ParsedProperty {
                    stat_id: StatId::INDESTRUCTIBLE,
                    value: 1,
                    params: vec![1],
                }];
            }
            _ => {}
        }

        if let Some(prop) = self.data.get_property_by_code(code) {
            if let Some(sm) = set_mod {
                let res = self.resolve_prop_set_mod(prop, sm, param_int);
                if !res.is_empty() || matches!(prop.slots[0].func, 11 | 17 | 21 | 22 | 24) {
                    return res;
                }
            } else {
                let res = self.resolve_prop_stats(prop, min_val, param_int);
                if !res.is_empty() {
                    return res;
                }
            }
        }

        if let Some(stat_info) = self.data.get_stat_by_name(code) {
            return vec![ParsedProperty {
                stat_id: StatId(stat_info.stat_id),
                value: min_val,
                params: vec![min_val],
            }];
        }

        Vec::new()
    }

    // --- Localization helpers ---

    #[must_use]
    pub fn get_localized_skill_tab_name(&self, tab: u8, class: CharClass) -> Cow<'a, str> {
        if let Some(loc) = self.loc
            && let Some(name) = loc.get_skill_tab_name(tab, class)
        {
            return Cow::Borrowed(name);
        }
        Cow::Owned(format!("SkillTab{tab}"))
    }

    #[must_use]
    pub fn get_localized_monster_name(&self, monster_id: u16) -> Cow<'a, str> {
        if let Some(name_str) = self.data.monsters.get(&monster_id) {
            if let Some(loc) = self.loc {
                for table in [LocTable::Monsters, LocTable::Npcs] {
                    if let Some(val) = loc.get(table, name_str)
                        && !val.is_empty()
                    {
                        return Cow::Borrowed(val);
                    }
                }
            }
            return Cow::Borrowed(name_str.as_str());
        }
        Cow::Owned(format!("Monster{monster_id}"))
    }

    #[must_use]
    pub fn get_localized_item_name<'b>(&self, code_or_name: &'b str, fallback: &'b str) -> &'b str
    where
        'a: 'b,
    {
        let Some(loc) = self.loc else {
            return if fallback.is_empty() {
                code_or_name
            } else {
                fallback
            };
        };
        for candidate in [
            loc.get_item_name(code_or_name),
            loc.get_item_nameaffix(code_or_name),
            loc.get_rune_name(code_or_name),
        ] {
            if !candidate.is_empty() && candidate != code_or_name {
                return candidate;
            }
        }
        if !fallback.is_empty() && fallback != code_or_name {
            for candidate in [
                loc.get_item_name(fallback),
                loc.get_item_nameaffix(fallback),
            ] {
                if !candidate.is_empty() && candidate != fallback {
                    return candidate;
                }
            }
        }
        if fallback.is_empty() {
            code_or_name
        } else {
            fallback
        }
    }

    #[must_use]
    pub fn get_localized_unique_name(&self, unique_id: u16) -> &'a str {
        let Some(info) = self.get_unique_item(unique_id) else {
            return "";
        };
        if let Some(loc) = self.loc {
            let name = loc.get_item_name(&info.index);
            if !name.is_empty() && name != info.index {
                return name;
            }
        }
        &info.index
    }

    #[must_use]
    pub fn get_localized_set_name(&self, set_id: u16) -> &'a str {
        let Some(info) = self.get_set_item(set_id) else {
            return "";
        };
        if let Some(loc) = self.loc {
            let name = loc.get_item_name(&info.name);
            if !name.is_empty() && name != info.name {
                return name;
            }
        }
        &info.name
    }

    #[must_use]
    pub fn get_localized_runeword_name(&self, runeword_id: u16) -> &'a str {
        let Some(info) = self.get_runeword(runeword_id) else {
            return "";
        };
        if let Some(loc) = self.loc {
            let by_name = loc.get_rune_name(&info.name);
            if !by_name.is_empty() && by_name != info.name {
                return by_name;
            }
            let key = format!("Runeword{runeword_id}");
            if let Some(by_key) = loc.get(LocTable::ItemRunes, &key) {
                let cleaned = crate::localized_data::clean_d2_text(by_key);
                if !cleaned.is_empty() && cleaned != key {
                    return cleaned;
                }
            }
        }
        &info.name
    }

    #[must_use]
    pub fn get_localized_magic_prefix(&self, prefix_id: u16) -> &'a str {
        let Some(info) = self.get_magic_prefix(prefix_id) else {
            return "";
        };
        if let Some(loc) = self.loc {
            let name = loc.get_item_nameaffix(&info.name);
            if !name.is_empty() && name != info.name {
                return name;
            }
        }
        &info.name
    }

    #[must_use]
    pub fn get_localized_magic_suffix(&self, suffix_id: u16) -> &'a str {
        let Some(info) = self.get_magic_suffix(suffix_id) else {
            return "";
        };
        if let Some(loc) = self.loc {
            let name = loc.get_item_nameaffix(&info.name);
            if !name.is_empty() && name != info.name {
                return name;
            }
        }
        &info.name
    }

    #[must_use]
    pub fn get_localized_rare_prefix(&self, prefix_id: u16) -> &'a str {
        let Some(key) = self.get_rare_prefix(prefix_id) else {
            return "";
        };
        self.loc.map_or(key, |loc| loc.get_rare_affix_name(key))
    }

    #[must_use]
    pub fn get_localized_rare_suffix(&self, suffix_id: u16) -> &'a str {
        let Some(key) = self.get_rare_suffix(suffix_id) else {
            return "";
        };
        self.loc.map_or(key, |loc| loc.get_rare_affix_name(key))
    }

    #[must_use]
    pub fn get_localized_rare_name(&self, name_1: u16, name_2: u16) -> String {
        let prefix = self.get_localized_rare_prefix(name_1);
        let suffix = self.get_localized_rare_suffix(name_2);
        match (prefix.is_empty(), suffix.is_empty()) {
            (false, false) => format!("{prefix} {suffix}"),
            (false, true) => prefix.to_owned(),
            (true, false) => suffix.to_owned(),
            (true, true) => String::new(),
        }
    }

    #[must_use]
    pub fn get_localized_quality_name<'b>(&self, quality_name: &'b str) -> &'b str
    where
        'a: 'b,
    {
        let Some(loc) = self.loc else {
            return quality_name;
        };
        if loc.lang() == "enUS" {
            return quality_name;
        }
        let name = loc.get_item_nameaffix(quality_name);
        if !name.is_empty() && name != quality_name {
            return name;
        }
        let ui_key = format!("LootFilter{quality_name}Rarity");
        if let Some(raw) = loc.get(LocTable::Ui, &ui_key) {
            let cleaned = crate::localized_data::clean_d2_text(raw);
            if !cleaned.is_empty() {
                return cleaned;
            }
        }
        let fallback = match (loc.lang(), quality_name) {
            ("ruRU", "Crafted") => Some("созданный"),
            ("ruRU", "Rare") => Some("редкий"),
            ("zhCN" | "zhTW", "Crafted") => Some("手工艺"),
            ("zhCN" | "zhTW", "Rare") => Some("稀有"),
            _ => None,
        };
        fallback.unwrap_or(quality_name)
    }

    #[must_use]
    pub fn get_localized_gem_type_name<'b>(&self, gem_type: &'b str) -> &'b str
    where
        'a: 'b,
    {
        let Some(loc) = self.loc else {
            return gem_type;
        };
        let n1 = loc.get_item_name(gem_type);
        if !n1.is_empty() && n1 != gem_type {
            return n1;
        }
        let n2 = loc.get_item_nameaffix(gem_type);
        if !n2.is_empty() && n2 != gem_type {
            return n2;
        }
        gem_type
    }

    #[must_use]
    pub fn get_localized_rune_short_name<'b>(&self, code_str: &'b str) -> &'b str
    where
        'a: 'b,
    {
        let eng_name = self
            .get_item(code_str)
            .map_or(code_str, |info| info.name.as_str());
        let eng_short = eng_name.strip_suffix(" Rune").unwrap_or(eng_name);

        let Some(loc) = self.loc else {
            return eng_short;
        };
        if loc.lang() == "enUS" {
            return eng_short;
        }
        let loc_name = loc.get_rune_name(code_str);
        if !loc_name.is_empty() && loc_name != code_str {
            if let Some(rest) = loc_name.strip_prefix("Руна ") {
                return rest;
            }
            if let Some(rest) = loc_name.strip_suffix("符文") {
                return rest;
            }
            if let Some(rest) = loc_name.strip_suffix(" Rune") {
                return rest;
            }
            return loc_name;
        }
        eng_short
    }

    #[must_use]
    pub fn get_localized_class_name(&self, class: CharClass) -> &'a str {
        if let Some(loc) = self.loc
            && let Some(name) = loc.get_class_name(class)
        {
            return name;
        }
        class.name().unwrap_or("Unknown")
    }

    #[must_use]
    pub fn get_localized_mercenary_name(&self, hireling_id: u16, name_index: usize) -> &'a str {
        let Some(info) = self.get_hireling(hireling_id) else {
            return "";
        };
        let Some(loc) = self.loc else {
            return "";
        };
        loc.get_mercenary_name_in_range(&info.name_first, &info.name_last, name_index)
            .unwrap_or("")
    }

    #[must_use]
    pub fn get_localized_mercenary_details(&self, hireling_id: u16) -> String {
        let Some(info) = self.get_hireling(hireling_id) else {
            return String::new();
        };

        let mut merc_class = if info.hireling == "Eastern Sorceror" {
            "Iron Wolf"
        } else {
            info.hireling.as_str()
        };

        if let Some(loc) = self.loc {
            let loc_spec = match info.act {
                1 => Some((LocTable::Monsters, "RogueScout")),
                2 => Some((LocTable::Ui, "DesertMerc")),
                3 => Some((LocTable::Monsters, "Iron Wolf")),
                5 => Some((LocTable::Ui, "Barbarian")),
                _ => None,
            };
            if let Some((table, key)) = loc_spec
                && let Some(val) = loc.get(table, key)
                && !val.is_empty()
                && val != key
            {
                merc_class = val;
            }
        }

        let act_str: Cow<'_, str> = match info.act {
            1 => Cow::Borrowed("Act I"),
            2 => Cow::Borrowed("Act II"),
            3 => Cow::Borrowed("Act III"),
            4 => Cow::Borrowed("Act IV"),
            5 => Cow::Borrowed("Act V"),
            0 => Cow::Borrowed(""),
            n => Cow::Owned(format!("Act {n}")),
        };
        let head = if act_str.is_empty() {
            merc_class.to_owned()
        } else {
            format!("{act_str} {merc_class}")
        };
        let diff_str = match info.difficulty {
            1 => "Normal",
            2 => "Nightmare",
            3 => "Hell",
            _ => "",
        };
        let specialty = self.resolve_mercenary_specialty(info);

        [head.as_str(), diff_str, specialty]
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn resolve_mercenary_specialty(&self, info: &'a HirelingInfo) -> &'a str {
        let desc = info.hire_desc.as_str();
        if !desc.is_empty() {
            if let Some(loc) = self.loc {
                let table = if desc.starts_with("skillname") {
                    LocTable::Skills
                } else {
                    LocTable::Ui
                };
                if let Some(val) = loc.get(table, desc)
                    && !val.is_empty()
                    && val != desc
                {
                    return val;
                }
            }
            if let Some(fb) = match desc {
                "strhirespecial1" => Some("Fire Arrow"),
                "strhirespecial2" => Some("Cold Arrow"),
                "strhirespecial5" => Some("Lightning"),
                "strhirespecial6" => Some("Cold"),
                "strhirespecial7" => Some("Fire"),
                _ => None,
            } {
                return fb;
            }
        }
        if !info.skill_1.is_empty() {
            if let Some(loc) = self.loc
                && let Some(skill_id) = self.data.get_skill_id_by_name(&info.skill_1)
                && let Some(loc_skill) = loc.get_skill_name_by_id(skill_id)
            {
                return loc_skill;
            }
            return &info.skill_1;
        }
        ""
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn repo_data_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data")
    }

    #[test]
    fn resolver_lookups_sockets_and_set_bonuses() {
        let ctx = GameDataContext::load_from_dir(repo_data_dir(), "enUS").unwrap();
        let resolver = ctx.resolver(SaveVersion::D2R_3X);

        assert_eq!(resolver.get_localized_item_name("uap", ""), "Shako");
        assert_eq!(resolver.get_localized_rune_short_name("r01"), "El");
        assert_eq!(resolver.get_skill_name(SkillId::BLIZZARD), "Blizzard");
        // Hellfire Torch procs Diablo's Firestorm (skill 197, `DiabWall`), which shares
        // `skilldesc = firestorm` with Druid Firestorm (225) and displays as "Firestorm".
        assert_eq!(resolver.get_skill_name(SkillId(197)), "Firestorm");
        let unlocalized = GameDataResolver::new(&ctx.game_data, None, SaveVersion::D2R_3X);
        assert_eq!(unlocalized.get_skill_name(SkillId(197)), "Firestorm");

        // Ral rune in armor/helm grants Fire Resist; in weapon grants Fire Damage.
        let ral_helm = resolver.get_socket_properties_for_code(Some("uap"), "r08");
        assert!(!ral_helm.is_empty());
        let ral_weap = resolver.get_socket_properties_for_code(Some("crs"), "r08");
        assert!(ral_weap.len() >= 2);

        // Tal Rasha's Wrappings has partial and full set bonus tiers.
        let tiers = resolver.get_set_bonus_tiers("Tal Rasha's Wrappings");
        assert!(!tiers.is_empty());
        let active_2 = resolver.get_active_set_bonuses("Tal Rasha's Wrappings", 2);
        assert!(!active_2.is_empty());

        // Switching version view is zero-cost and keeps localization.
        let r63 = resolver.for_version(SaveVersion::D2R_1X);
        assert_eq!(r63.version(), SaveVersion::D2R_1X);
        assert_eq!(r63.get_localized_item_name("uap", ""), "Shako");
    }
}
