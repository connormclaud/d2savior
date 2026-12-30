//! Data model definitions for parsed Diablo II game tables and version stores.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt;

use crate::enums::{SkillId, StatId};
use crate::versions::SaveVersion;

fn ascii_lowercase_cow(s: &str) -> Cow<'_, str> {
    if s.bytes().all(|b| !b.is_ascii_uppercase()) {
        Cow::Borrowed(s)
    } else {
        Cow::Owned(s.to_ascii_lowercase())
    }
}

/// 4-byte ASCII Diablo II item code, space-padded on the right (e.g. `b"rin "`, `b"hp1 "`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ItemCode([u8; 4]);

impl ItemCode {
    /// Construct from a 4-byte array directly.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 4]) -> Self {
        Self(bytes)
    }

    /// Construct from an arbitrary byte slice, right-padding with ASCII spaces (`b' '`) or
    /// truncating to 4 bytes.
    #[must_use]
    pub fn from_bytes_padded(bytes: &[u8]) -> Self {
        let mut out = [b' '; 4];
        let len = bytes.len().min(4);
        out[..len].copy_from_slice(&bytes[..len]);
        Self(out)
    }

    /// Construct from a string slice, right-padding with ASCII spaces or truncating to 4 bytes.
    #[must_use]
    pub fn from_str_padded(s: &str) -> Self {
        Self::from_bytes_padded(s.as_bytes())
    }

    /// Construct a normalized (trimmed, ASCII-lowercased, right-space-padded) lookup key.
    #[must_use]
    pub fn from_str_normalized(s: &str) -> Self {
        Self::from_str_padded(s.trim()).normalized()
    }

    /// Return a normalized copy with ASCII whitespace trimmed on both sides, lowercased,
    /// and right-padded with spaces.
    #[must_use]
    pub fn normalized(self) -> Self {
        let mut out = [b' '; 4];
        let mut start = 0;
        while start < 4 && self.0[start].is_ascii_whitespace() {
            start += 1;
        }
        let mut end = 4;
        while end > start && self.0[end - 1].is_ascii_whitespace() {
            end -= 1;
        }
        for (dst, &src) in out.iter_mut().zip(&self.0[start..end]) {
            *dst = src.to_ascii_lowercase();
        }
        Self(out)
    }

    /// Return `true` if all 4 bytes are ASCII spaces.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        matches!(self.0, [b' ', b' ', b' ', b' '])
    }

    /// Return the underlying 4-byte array.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 4] {
        &self.0
    }

    /// Return the trimmed UTF-8/ASCII code string (lossy if non-UTF-8).
    #[must_use]
    pub fn trimmed(&self) -> Cow<'_, str> {
        std::str::from_utf8(&self.0).map_or_else(
            |_| Cow::Owned(String::from_utf8_lossy(&self.0).trim().to_owned()),
            |s| Cow::Borrowed(s.trim()),
        )
    }
}

impl Default for ItemCode {
    fn default() -> Self {
        Self(*b"    ")
    }
}

impl From<[u8; 4]> for ItemCode {
    fn from(bytes: [u8; 4]) -> Self {
        Self(bytes)
    }
}

impl From<&str> for ItemCode {
    fn from(s: &str) -> Self {
        Self::from_str_padded(s)
    }
}

impl fmt::Display for ItemCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.trimmed())
    }
}

/// Raw localized JSON entry with optional metadata fields and per-language strings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalizedEntry {
    pub id: Option<i64>,
    pub key: Option<String>,
    pub strings: HashMap<String, String>,
}

/// Entry from `ItemStatCost.txt` describing bit widths, save offsets, ops, and formatting.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatInfo {
    pub stat_id: u16,
    pub stat_name: String,
    pub send_bits: u8,
    pub send_param_bits: u8,
    pub save_bits: u8,
    pub save_add: i32,
    pub save_param_bits: u8,
    pub val_shift: u8,
    pub op: i32,
    pub op_param: i32,
    pub op_base: i32,
    pub op_stat1: i32,
    pub op_stat2: i32,
    pub op_stat3: i32,
    pub descpriority: i32,
    pub descfunc: i32,
    pub descval: i32,
    pub descstrpos: String,
    pub descstrneg: String,
    pub descstr2: String,
}

/// One packed bitfield within a legacy `property.txt` property definition.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PropertyField {
    pub bits: u8,
    pub base: i64,
    pub min_val: i64,
    pub max_val: i64,
}

/// Version-scoped bit layout for a single property ID from `property.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyMetaDataItem {
    pub ver_min: SaveVersion,
    pub fields: Vec<PropertyField>,
    pub default_value: u64,
    pub bits_sum: u16,
}

impl Default for PropertyMetaDataItem {
    fn default() -> Self {
        Self {
            ver_min: SaveVersion::new(0),
            fields: Vec::new(),
            default_value: 0,
            bits_sum: 0,
        }
    }
}

impl PropertyMetaDataItem {
    /// Unpack a raw bitfield `value` into signed field parameters.
    #[must_use]
    pub fn decode(&self, mut value: u64) -> Vec<i64> {
        self.fields
            .iter()
            .map(|field| {
                if field.bits == 0 {
                    return 0;
                }
                let raw = if field.bits >= 64 {
                    let v = value;
                    value = 0;
                    v
                } else {
                    let mask = (1u64 << field.bits) - 1;
                    let v = value & mask;
                    value >>= field.bits;
                    v
                };
                raw.cast_signed().wrapping_add(field.base)
            })
            .collect()
    }

    /// Pack signed field parameters back into a raw bitfield value.
    ///
    /// Returns `None` if `params.len() != self.fields.len()` or any parameter is out of range.
    #[must_use]
    pub fn encode(&self, params: &[i64]) -> Option<u64> {
        if params.len() != self.fields.len() {
            return None;
        }
        let mut value: u64 = 0;
        let mut bit_pos: u32 = 0;
        for (field, &param) in self.fields.iter().zip(params.iter()) {
            if field.bits == 0 {
                continue;
            }
            let shifted = param.checked_sub(field.base)?;
            if shifted < 0 {
                return None;
            }
            let raw = shifted.cast_unsigned();
            if field.bits < 64 && raw >= (1u64 << field.bits) {
                return None;
            }
            if bit_pos
                .checked_add(u32::from(field.bits))
                .is_none_or(|end| end > 64)
            {
                return None;
            }
            value |= raw.checked_shl(bit_pos)?;
            bit_pos += u32::from(field.bits);
        }
        Some(value)
    }
}

/// Collection of versioned property layouts for a single property ID.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PropertyMetaData {
    items: Vec<PropertyMetaDataItem>,
}

impl PropertyMetaData {
    /// Append a versioned property layout.
    pub fn add_item(&mut self, item: PropertyMetaDataItem) {
        self.items.push(item);
    }

    /// Return the layout with the highest `ver_min <= version`, falling back to the last entry.
    #[must_use]
    pub fn find_data(&self, version: SaveVersion) -> Option<&PropertyMetaDataItem> {
        self.items
            .iter()
            .filter(|item| item.ver_min <= version)
            .max_by_key(|item| item.ver_min)
            .or_else(|| self.items.last())
    }
}

/// Binary parsing metadata for an item code (from `itemdata.txt` or derived from `ItemTypeInfo`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemMetaData {
    pub type_id: ItemCode,
    pub ver_min: SaveVersion,
    pub name: String,
    pub pic_index: i32,
    pub name_index: i32,
    pub equip: i32,
    pub range_val: i32,
    pub simple: bool,
    pub normal: bool,
    pub white: bool,
    pub is_new: bool,
    pub has_def: bool,
    pub has_dur: bool,
    pub is_stacked: bool,
    pub has_monster_id: bool,
    pub is_charm: bool,
    pub spell_id: i32,
    pub is_unique: bool,
    pub is_craft: bool,
    pub is_gem: bool,
    pub dmg1_min: i32,
    pub dmg1_max: i32,
    pub dmg2_min: i32,
    pub dmg2_max: i32,
    pub ipad_bits: i32,
    pub ipad: i32,
    pub is_body_part: bool,
    pub is_player_body_part: bool,
    pub is_scroll_or_book: bool,
}

impl Default for ItemMetaData {
    fn default() -> Self {
        Self {
            type_id: ItemCode::default(),
            ver_min: SaveVersion::new(0),
            name: String::new(),
            pic_index: 0,
            name_index: 0,
            equip: 0,
            range_val: 0,
            simple: false,
            normal: false,
            white: false,
            is_new: false,
            has_def: false,
            has_dur: false,
            is_stacked: false,
            has_monster_id: false,
            is_charm: false,
            spell_id: 0,
            is_unique: false,
            is_craft: false,
            is_gem: false,
            dmg1_min: 0,
            dmg1_max: 0,
            dmg2_min: 0,
            dmg2_max: 0,
            ipad_bits: 0,
            ipad: 0,
            is_body_part: false,
            is_player_body_part: false,
            is_scroll_or_book: false,
        }
    }
}

impl ItemMetaData {
    /// Return the trimmed item code name.
    #[must_use]
    pub fn type_name(&self) -> Cow<'_, str> {
        self.type_id.trimmed()
    }
}

/// Version-indexed store of `ItemMetaData` entries loaded from `itemdata.txt`.
#[derive(Debug, Clone, Default)]
pub struct ItemMetaDataManager {
    items: HashMap<ItemCode, Vec<ItemMetaData>>,
}

impl ItemMetaDataManager {
    /// Insert an `ItemMetaData` record.
    pub fn add_item(&mut self, item: ItemMetaData) {
        self.items.entry(item.type_id).or_default().push(item);
    }

    /// Look up the best-matching `ItemMetaData` for `type_id` at `version`.
    #[must_use]
    pub fn get_item(&self, type_id: ItemCode, version: SaveVersion) -> Option<&ItemMetaData> {
        let entries = self.items.get(&type_id)?;
        entries
            .iter()
            .filter(|item| item.ver_min <= version)
            .max_by_key(|item| item.ver_min)
            .or_else(|| entries.last())
    }
}

/// One of up to 7 stat slots in `Properties.txt`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PropertySlot {
    pub func: i32,
    pub stat: String,
    pub set: i32,
    pub val: i32,
}

/// Entry from `Properties.txt` mapping a property code to up to 7 stat slots.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PropertyInfo {
    pub prop_id: u16,
    pub code: String,
    pub slots: [PropertySlot; 7],
}

/// Entry from `magicprefix.txt` or `magicsuffix.txt`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MagicAffixInfo {
    pub name: String,
    pub affix_id: u16,
    pub version: i32,
    pub spawnable: bool,
    pub rare: bool,
    pub level: i32,
    pub maxlevel: i32,
    pub levelreq: i32,
    pub classspecific: String,
    pub frequency: i32,
    pub group: i32,
    pub mods: Vec<SetBonusMod>,
    pub itypes: Vec<String>,
    pub etypes: Vec<String>,
}

/// Entry from `uniqueitems.txt`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UniqueItemInfo {
    pub index: String,
    pub unique_id: u16,
    pub code: String,
    pub levelreq: i32,
    pub spawnable: bool,
    pub disabled: bool,
    pub mods: Vec<SetBonusMod>,
}

/// Entry from `setitems.txt`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SetItemInfo {
    pub name: String,
    pub set_id: u16,
    pub levelreq: i32,
    pub set_name: String,
}

/// Single stat modifier on a set bonus or runeword.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SetBonusMod {
    pub code: String,
    pub param: String,
    pub min_val: i32,
    pub max_val: i32,
}

/// Entry from `sets.txt` with partial and full set bonuses.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SetInfo {
    pub name: String,
    pub piece_count: u8,
    pub partial_bonuses: HashMap<u8, Vec<SetBonusMod>>,
    pub full_bonuses: Vec<SetBonusMod>,
}

/// Entry from `runes.txt` describing a runeword recipe and its modifiers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuneWordInfo {
    pub name: String,
    pub runeword_id: u16,
    pub rune_codes: Vec<String>,
    pub key: String,
    pub complete: bool,
    pub itypes: Vec<String>,
    pub etypes: Vec<String>,
    pub mods: Vec<SetBonusMod>,
}

impl Default for RuneWordInfo {
    fn default() -> Self {
        Self {
            name: String::new(),
            runeword_id: 0,
            rune_codes: Vec::new(),
            key: String::new(),
            complete: true,
            itypes: Vec::new(),
            etypes: Vec::new(),
            mods: Vec::new(),
        }
    }
}

/// Single modifier granted by a socketed gem/rune in a specific item category.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GemMod {
    pub code: String,
    pub param: i32,
    pub min_val: i32,
    pub max_val: i32,
}

/// Entry from `gems.txt` listing weapon, helm/armor, and shield modifiers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GemInfo {
    pub code: String,
    pub name: String,
    pub weapon_mods: Vec<GemMod>,
    pub helm_mods: Vec<GemMod>,
    pub shield_mods: Vec<GemMod>,
}

/// Level-breakpoint stat progression for a mercenary hireling from `hireling.txt`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HirelingLevelInfo {
    pub level: i32,
    pub exp_per_lvl: i32,
    pub hp_base: i32,
    pub hp_per_lvl: i32,
    pub def_base: i32,
    pub def_per_lvl: i32,
    pub str_base: i32,
    pub str_per_lvl: i32,
    pub dex_base: i32,
    pub dex_per_lvl: i32,
    pub ar_base: i32,
    pub ar_per_lvl: i32,
    pub dmg_min: i32,
    pub dmg_max: i32,
    pub dmg_per_lvl: i32,
    pub resist_fire: i32,
    pub resist_fire_per_lvl: i32,
    pub resist_cold: i32,
    pub resist_cold_per_lvl: i32,
    pub resist_lightning: i32,
    pub resist_lightning_per_lvl: i32,
    pub resist_poison: i32,
    pub resist_poison_per_lvl: i32,
    pub skill_1_lvl: i32,
    pub skill_1_lvl_per_lvl: i32,
    pub skill_2_lvl: i32,
    pub skill_2_lvl_per_lvl: i32,
    pub skill_3_lvl: i32,
    pub skill_3_lvl_per_lvl: i32,
}

/// Metadata and level progression for a mercenary hireling type from `hireling.txt`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HirelingInfo {
    pub hireling_id: u16,
    pub hireling: String,
    pub act: u8,
    pub difficulty: u8,
    pub name_first: String,
    pub name_last: String,
    pub hire_desc: String,
    pub skill_1: String,
    pub skill_2: String,
    pub skill_3: String,
    pub levels: Vec<HirelingLevelInfo>,
}

impl HirelingInfo {
    /// Return the highest level breakpoint `<= level` (or the lowest available breakpoint).
    #[must_use]
    pub fn level_stats_for(&self, level: i32) -> Option<&HirelingLevelInfo> {
        let mut best = self.levels.first()?;
        for entry in &self.levels {
            if entry.level > level {
                break;
            }
            best = entry;
        }
        Some(best)
    }
}

/// Item-level socket cap brackets from `itemtypes.txt`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MaxSocketSpec {
    pub max_low: u8,
    pub threshold_low: u8,
    pub max_mid: u8,
    pub threshold_mid: u8,
    pub max_high: u8,
}

impl MaxSocketSpec {
    /// Return the item-type socket cap for a given `ilvl`.
    #[must_use]
    pub const fn cap_for_ilvl(self, ilvl: u8) -> u8 {
        if ilvl <= self.threshold_low {
            self.max_low
        } else if ilvl <= self.threshold_mid {
            self.max_mid
        } else {
            self.max_high
        }
    }
}

/// Base item definition merged from `Armor.txt`, `Weapons.txt`, and `Misc.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemTypeInfo {
    pub code: String,
    pub name: String,
    pub item_type: String,
    pub item_type2: String,
    pub invwidth: u8,
    pub invheight: u8,
    pub hasinv: bool,
    pub gemsockets: u8,
    pub stackable: bool,
    pub useable: bool,
    pub throw: bool,
    pub compactsave: bool,
    pub version: i32,
    pub rarity: i32,
    pub spawnable: bool,
    pub nodurability: bool,
    pub durability: i32,
    pub mindam: i32,
    pub maxdam: i32,
    pub two_hand_mindam: i32,
    pub two_hand_maxdam: i32,
    pub minmisdam: i32,
    pub maxmisdam: i32,
    pub str_bonus: i32,
    pub dex_bonus: i32,
    pub speed: i32,
    pub reqstr: i32,
    pub reqdex: i32,
    pub block: i32,
    pub level: i32,
    pub levelreq: i32,
    pub cost: i32,
    pub component: i32,
    pub item_class: String,
    pub item_class2: String,
    pub minstack: i32,
    pub maxstack: i32,
    pub spawnstack: i32,
    pub quest: i32,
    pub questdiffcheck: bool,
    pub spellicon: i32,
    pub spell_id: i32,
    pub belt_rows: u8,
    pub two_handed: bool,
    pub one_or_two_handed: bool,
    pub wclass: String,
    pub two_handed_wclass: String,
    pub minac: i32,
    pub maxac: i32,
    pub magic_lvl: i32,
}

impl Default for ItemTypeInfo {
    fn default() -> Self {
        Self {
            code: String::new(),
            name: String::new(),
            item_type: String::new(),
            item_type2: String::new(),
            invwidth: 1,
            invheight: 1,
            hasinv: false,
            gemsockets: 0,
            stackable: false,
            useable: false,
            throw: false,
            compactsave: false,
            version: 0,
            rarity: 0,
            spawnable: false,
            nodurability: false,
            durability: 0,
            mindam: 0,
            maxdam: 0,
            two_hand_mindam: 0,
            two_hand_maxdam: 0,
            minmisdam: 0,
            maxmisdam: 0,
            str_bonus: 0,
            dex_bonus: 0,
            speed: 0,
            reqstr: 0,
            reqdex: 0,
            block: 0,
            level: 0,
            levelreq: 0,
            cost: 0,
            component: 0,
            item_class: String::new(),
            item_class2: String::new(),
            minstack: 0,
            maxstack: 0,
            spawnstack: 0,
            quest: 0,
            questdiffcheck: false,
            spellicon: 0,
            spell_id: 0,
            belt_rows: 0,
            two_handed: false,
            one_or_two_handed: false,
            wclass: String::new(),
            two_handed_wclass: String::new(),
            minac: 0,
            maxac: 0,
            magic_lvl: 0,
        }
    }
}

/// All game data tables for a specific save version.
#[derive(Debug, Clone)]
pub struct VersionData {
    pub version: SaveVersion,
    pub stats: HashMap<StatId, StatInfo>,
    pub stats_by_name: HashMap<String, StatId>,
    pub properties: HashMap<u16, PropertyInfo>,
    pub properties_by_code: HashMap<String, u16>,
    pub items: HashMap<ItemCode, ItemTypeInfo>,
    pub magic_prefixes: HashMap<u16, MagicAffixInfo>,
    pub magic_suffixes: HashMap<u16, MagicAffixInfo>,
    pub rare_prefixes: HashMap<u16, String>,
    pub rare_suffixes: HashMap<u16, String>,
    pub unique_items: HashMap<u16, UniqueItemInfo>,
    pub set_items: HashMap<u16, SetItemInfo>,
    pub runewords: HashMap<u16, RuneWordInfo>,
    pub gems: HashMap<ItemCode, GemInfo>,
    pub sets: HashMap<String, SetInfo>,
    pub hirelings: HashMap<u16, HirelingInfo>,
    pub monsters: HashMap<u16, String>,
    pub skills: HashMap<SkillId, String>,
    pub skills_by_name: HashMap<String, SkillId>,
    pub skill_desc_aliases: HashMap<SkillId, SkillId>,
    pub aura_skill_ids: HashSet<SkillId>,
    pub fire_skill_ids: HashSet<SkillId>,
    pub type_ancestors: HashMap<String, HashSet<String>>,
    pub type_descendants: HashMap<String, HashSet<String>>,
    pub type_bodyloc: HashMap<String, (u8, u8)>,
    pub type_beltable: HashSet<String>,
    pub type_max_sockets: HashMap<String, MaxSocketSpec>,
    pub type_class: HashMap<String, String>,
    pub active_runewords: Vec<RuneWordInfo>,
    pub item_manager: Option<ItemMetaDataManager>,
    pub prop_meta: HashMap<StatId, PropertyMetaData>,
}

impl Default for VersionData {
    fn default() -> Self {
        Self {
            version: SaveVersion::D2R_1X,
            stats: HashMap::new(),
            stats_by_name: HashMap::new(),
            properties: HashMap::new(),
            properties_by_code: HashMap::new(),
            items: HashMap::new(),
            magic_prefixes: HashMap::new(),
            magic_suffixes: HashMap::new(),
            rare_prefixes: HashMap::new(),
            rare_suffixes: HashMap::new(),
            unique_items: HashMap::new(),
            set_items: HashMap::new(),
            runewords: HashMap::new(),
            gems: HashMap::new(),
            sets: HashMap::new(),
            hirelings: HashMap::new(),
            monsters: HashMap::new(),
            skills: HashMap::new(),
            skills_by_name: HashMap::new(),
            skill_desc_aliases: HashMap::new(),
            aura_skill_ids: HashSet::new(),
            fire_skill_ids: HashSet::new(),
            type_ancestors: HashMap::new(),
            type_descendants: HashMap::new(),
            type_bodyloc: HashMap::new(),
            type_beltable: HashSet::new(),
            type_max_sockets: HashMap::new(),
            type_class: HashMap::new(),
            active_runewords: Vec::new(),
            item_manager: None,
            prop_meta: HashMap::new(),
        }
    }
}

impl VersionData {
    /// Look up base item metadata by [`ItemCode`] (or `&str`, case-insensitive and trimmed).
    #[must_use]
    pub fn get_item(&self, code: impl Into<ItemCode>) -> Option<&ItemTypeInfo> {
        let key = code.into().normalized();
        if key.is_empty() {
            return None;
        }
        self.items.get(&key)
    }

    /// Look up a `StatInfo` by typed [`StatId`].
    #[must_use]
    pub fn get_stat(&self, stat_id: StatId) -> Option<&StatInfo> {
        self.stats.get(&stat_id)
    }

    /// Look up a `StatInfo` by its `ItemStatCost.txt` stat name.
    #[must_use]
    pub fn get_stat_by_name(&self, stat_name: &str) -> Option<&StatInfo> {
        let id = self.stats_by_name.get(stat_name)?;
        self.stats.get(id)
    }

    /// Look up a `PropertyInfo` by numeric property ID.
    #[must_use]
    pub fn get_property(&self, prop_id: u16) -> Option<&PropertyInfo> {
        self.properties.get(&prop_id)
    }

    /// Look up a `PropertyInfo` by its `Properties.txt` code.
    #[must_use]
    pub fn get_property_by_code(&self, code: &str) -> Option<&PropertyInfo> {
        let id = self.properties_by_code.get(code)?;
        self.properties.get(id)
    }

    /// Look up a magic prefix by ID.
    #[must_use]
    pub fn get_magic_prefix(&self, prefix_id: u16) -> Option<&MagicAffixInfo> {
        self.magic_prefixes.get(&prefix_id)
    }

    /// Look up a magic suffix by ID.
    #[must_use]
    pub fn get_magic_suffix(&self, suffix_id: u16) -> Option<&MagicAffixInfo> {
        self.magic_suffixes.get(&suffix_id)
    }

    /// Look up a rare prefix name by ID (checking the `+155` offset fallback).
    #[must_use]
    pub fn get_rare_prefix(&self, prefix_id: u16) -> Option<&str> {
        self.rare_prefixes
            .get(&prefix_id)
            .or_else(|| {
                prefix_id
                    .checked_add(155)
                    .and_then(|id| self.rare_prefixes.get(&id))
            })
            .map(String::as_str)
    }

    /// Look up a rare suffix name by ID.
    #[must_use]
    pub fn get_rare_suffix(&self, suffix_id: u16) -> Option<&str> {
        self.rare_suffixes.get(&suffix_id).map(String::as_str)
    }

    /// Look up a unique item record by ID.
    #[must_use]
    pub fn get_unique_item(&self, unique_id: u16) -> Option<&UniqueItemInfo> {
        self.unique_items.get(&unique_id)
    }

    /// Look up a set item record by ID.
    #[must_use]
    pub fn get_set_item(&self, set_id: u16) -> Option<&SetItemInfo> {
        self.set_items.get(&set_id)
    }

    /// Look up a set definition by set name.
    #[must_use]
    pub fn get_set(&self, set_name: &str) -> Option<&SetInfo> {
        self.sets.get(set_name)
    }

    /// Look up a [`SkillId`] by name (case-insensitive, trimmed).
    #[must_use]
    pub fn get_skill_id_by_name(&self, name: &str) -> Option<SkillId> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return None;
        }
        let key = ascii_lowercase_cow(trimmed);
        self.skills_by_name.get(key.as_ref()).copied()
    }

    /// Look up a skill display name by [`SkillId`].
    #[must_use]
    pub fn get_skill_name(&self, skill_id: SkillId) -> Option<&str> {
        self.skills.get(&skill_id).map(String::as_str)
    }

    /// Look up the canonical playable-class [`SkillId`] sharing the same `skilldesc`
    /// (e.g. `DiabWall` (197) -> `Firestorm` (225) for Hellfire Torch).
    #[must_use]
    pub fn get_skill_display_id(&self, skill_id: SkillId) -> Option<SkillId> {
        self.skill_desc_aliases.get(&skill_id).copied()
    }

    /// Look up a runeword by ID.
    #[must_use]
    pub fn get_runeword(&self, runeword_id: u16) -> Option<&RuneWordInfo> {
        self.runewords.get(&runeword_id)
    }

    /// Look up socketed gem/rune modifiers by item code (case-insensitive, trimmed).
    #[must_use]
    pub fn get_gem_info(&self, code: impl Into<ItemCode>) -> Option<&GemInfo> {
        let key = code.into().normalized();
        if key.is_empty() {
            return None;
        }
        self.gems.get(&key)
    }

    /// Look up a hireling definition by ID.
    #[must_use]
    pub fn get_hireling(&self, hireling_id: u16) -> Option<&HirelingInfo> {
        self.hirelings.get(&hireling_id)
    }

    /// Look up versioned legacy property bit metadata for `self.version`.
    #[must_use]
    pub fn get_property_meta(&self, stat_id: StatId) -> Option<&PropertyMetaDataItem> {
        self.get_property_meta_for(stat_id, self.version)
    }

    /// Look up versioned legacy property bit metadata for an explicit `version`.
    #[must_use]
    pub fn get_property_meta_for(
        &self,
        stat_id: StatId,
        version: SaveVersion,
    ) -> Option<&PropertyMetaDataItem> {
        self.prop_meta.get(&stat_id)?.find_data(version)
    }

    /// Resolve `ItemMetaData` for `type_id`, preferring `item_manager` and supplementing
    /// hierarchy flags (`is_scroll_or_book`, `is_body_part`, `is_player_body_part`, `has_def`).
    #[must_use]
    pub fn get_item_meta(&self, type_id: ItemCode) -> Option<ItemMetaData> {
        if let Some(manager) = &self.item_manager
            && let Some(meta) = manager.get_item(type_id, self.version)
        {
            let mut supplemented = meta.clone();
            self.supplement_meta(&mut supplemented);
            return Some(supplemented);
        }
        let type_info = self.get_item(type_id)?;
        Some(self.convert_item_type_to_meta(type_info))
    }

    fn supplement_meta(&self, meta: &mut ItemMetaData) {
        let Some(type_info) = self.get_item(meta.type_id) else {
            return;
        };
        if type_info.item_type2.is_empty() {
            return;
        }
        let t2 = &type_info.item_type2;
        if !meta.is_scroll_or_book {
            meta.is_scroll_or_book =
                self.is_descendant(t2, "scro") || self.is_descendant(t2, "book");
        }
        if !meta.is_body_part {
            meta.is_body_part = self.is_descendant(t2, "body");
        }
        if !meta.is_player_body_part {
            meta.is_player_body_part = self.is_descendant(t2, "play");
        }
        if !meta.has_def && self.is_descendant(t2, "armo") {
            meta.has_def = true;
        }
    }

    fn convert_item_type_to_meta(&self, type_info: &ItemTypeInfo) -> ItemMetaData {
        let mut meta = ItemMetaData {
            type_id: ItemCode::from_str_padded(&type_info.code),
            name: type_info.name.clone(),
            simple: type_info.compactsave,
            normal: type_info.spawnable,
            white: type_info.rarity == 0 || type_info.rarity == 1,
            has_def: type_info.item_type == "armor",
            has_dur: !type_info.nodurability && type_info.durability > 0,
            is_stacked: type_info.stackable,
            is_charm: matches!(type_info.item_type2.as_str(), "char" | "charmed"),
            spell_id: type_info.spell_id.max(0),
            is_gem: matches!(type_info.item_type2.as_str(), "gem" | "gem2"),
            is_unique: type_info.rarity == 7,
            is_craft: type_info.item_type2 == "craft",
            dmg1_min: type_info.mindam,
            dmg1_max: type_info.maxdam,
            dmg2_min: type_info.minmisdam,
            dmg2_max: type_info.maxmisdam,
            ..ItemMetaData::default()
        };

        if !type_info.item_type2.is_empty() {
            let t2 = &type_info.item_type2;
            meta.is_scroll_or_book =
                self.is_descendant(t2, "scro") || self.is_descendant(t2, "book");
            meta.is_body_part = self.is_descendant(t2, "body");
            meta.is_player_body_part = self.is_descendant(t2, "play");
            if self.is_descendant(t2, "armo") {
                meta.has_def = true;
            }
        }

        meta
    }

    /// Return `true` if `item_type_code` descends from `ancestor_code` in `itemtypes.txt`.
    #[must_use]
    pub fn is_descendant(&self, item_type_code: &str, ancestor_code: &str) -> bool {
        if item_type_code.is_empty() || ancestor_code.is_empty() {
            return false;
        }
        let child = ascii_lowercase_cow(item_type_code);
        let ancestor = ascii_lowercase_cow(ancestor_code);
        if self
            .type_ancestors
            .get(child.as_ref())
            .is_some_and(|ancestors| ancestors.contains(ancestor.as_ref()))
        {
            return true;
        }
        self.type_descendants
            .get(ancestor.as_ref())
            .is_some_and(|descendants| descendants.contains(child.as_ref()))
    }

    /// Return `true` if `item_code` can be placed in a belt slot.
    #[must_use]
    pub fn is_beltable(&self, item_code: &str) -> bool {
        let trimmed = item_code.trim();
        if trimmed.is_empty() {
            return false;
        }
        let code = ascii_lowercase_cow(trimmed);
        if self.type_beltable.contains(code.as_ref())
            || self
                .type_ancestors
                .get(code.as_ref())
                .is_some_and(|anc| anc.iter().any(|a| self.type_beltable.contains(a)))
        {
            return true;
        }
        if let Some(item_info) = self.get_item(trimmed) {
            let item_type = if !item_info.item_class.is_empty() {
                &item_info.item_class
            } else {
                &item_info.item_type
            };
            let trimmed_type = item_type.trim();
            if !trimmed_type.is_empty() {
                let it = ascii_lowercase_cow(trimmed_type);
                if self.type_beltable.contains(it.as_ref())
                    || self
                        .type_ancestors
                        .get(it.as_ref())
                        .is_some_and(|anc| anc.iter().any(|a| self.type_beltable.contains(a)))
                {
                    return true;
                }
            }
        }
        false
    }

    /// Return the number of belt rows granted by `item_code` (0 if not a belt).
    #[must_use]
    pub fn get_belt_rows(&self, item_code: &str) -> u8 {
        self.get_item(item_code).map_or(0, |info| info.belt_rows)
    }

    /// Return max possible sockets for `item_code` at `ilvl` from item table & `itemtypes.txt`.
    #[must_use]
    pub fn get_max_sockets(&self, item_code: &str, ilvl: u8) -> u8 {
        let Some(item_info) = self.get_item(item_code) else {
            return 0;
        };
        if !item_info.hasinv || item_info.gemsockets == 0 {
            return 0;
        }
        let item_type = ascii_lowercase_cow(item_info.item_class.trim());
        self.type_max_sockets
            .get(item_type.as_ref())
            .map_or(item_info.gemsockets, |spec| {
                item_info.gemsockets.min(spec.cap_for_ilvl(ilvl))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_code_padding_and_display() {
        let rin = ItemCode::from_str_padded("rin");
        assert_eq!(rin.as_bytes(), b"rin ");
        assert_eq!(rin.trimmed(), "rin");
        assert_eq!(rin.to_string(), "rin");

        let long = ItemCode::from_str_padded("abcdef");
        assert_eq!(long.as_bytes(), b"abcd");
    }

    #[test]
    fn property_metadata_encode_decode_roundtrip() {
        let item = PropertyMetaDataItem {
            ver_min: SaveVersion::LOD,
            fields: vec![
                PropertyField {
                    bits: 6,
                    base: 0,
                    min_val: 0,
                    max_val: 63,
                },
                PropertyField {
                    bits: 8,
                    base: -32,
                    min_val: -32,
                    max_val: 223,
                },
            ],
            default_value: 0,
            bits_sum: 14,
        };
        let encoded = item.encode(&[15, -10]).expect("valid params should encode");
        assert_eq!(item.decode(encoded), vec![15, -10]);
        assert!(item.encode(&[15]).is_none());
        assert!(item.encode(&[64, 0]).is_none());
        assert!(item.encode(&[0, -33]).is_none());

        // Reject fields whose combined width overflows 64 bits.
        let wide = PropertyMetaDataItem {
            ver_min: SaveVersion::LOD,
            fields: vec![
                PropertyField {
                    bits: 60,
                    base: 0,
                    min_val: 0,
                    max_val: 0,
                },
                PropertyField {
                    bits: 8,
                    base: 0,
                    min_val: 0,
                    max_val: 255,
                },
            ],
            default_value: 0,
            bits_sum: 68,
        };
        assert!(wide.encode(&[1, 1]).is_none());
    }

    #[test]
    fn version_data_max_sockets_and_hireling_levels() {
        let mut vd = VersionData::default();
        vd.items.insert(
            ItemCode::from_str_normalized("crs"),
            ItemTypeInfo {
                code: "crs".into(),
                hasinv: true,
                gemsockets: 6,
                item_class: "swor".into(),
                ..ItemTypeInfo::default()
            },
        );
        vd.type_max_sockets.insert(
            "swor".into(),
            MaxSocketSpec {
                max_low: 3,
                threshold_low: 25,
                max_mid: 4,
                threshold_mid: 40,
                max_high: 6,
            },
        );
        assert_eq!(vd.get_max_sockets("CRS ", 20), 3);
        assert_eq!(vd.get_max_sockets("crs", 26), 4);
        assert_eq!(vd.get_max_sockets("crs", 41), 6);

        let hireling = HirelingInfo {
            levels: vec![
                HirelingLevelInfo {
                    level: 1,
                    str_base: 40,
                    ..HirelingLevelInfo::default()
                },
                HirelingLevelInfo {
                    level: 15,
                    str_base: 70,
                    ..HirelingLevelInfo::default()
                },
            ],
            ..HirelingInfo::default()
        };
        assert_eq!(hireling.level_stats_for(10).unwrap().str_base, 40);
        assert_eq!(hireling.level_stats_for(15).unwrap().str_base, 70);
        assert_eq!(hireling.level_stats_for(99).unwrap().str_base, 70);
    }

    #[test]
    fn rare_prefix_offset_fallback() {
        let mut vd = VersionData::default();
        vd.rare_prefixes.insert(156, "Beast".into());
        assert_eq!(vd.get_rare_prefix(1), Some("Beast"));
        assert_eq!(vd.get_rare_prefix(156), Some("Beast"));
        assert_eq!(vd.get_rare_prefix(2), None);
    }
}
