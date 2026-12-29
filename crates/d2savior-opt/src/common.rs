//! Shared optimizer baselines, class validators, level requirements, and pool traversal.

use std::collections::BTreeSet;

use d2savior_core::constants::{Difficulty, StashTabType};
use d2savior_core::d2s_struct::{D2SStruct, HeaderVariant};
use d2savior_core::enums::{CharClass, EquipSlot, ItemLocation, SkillId, StatId, StoredIn};
use d2savior_core::item::{D2Item, QualityData};
use d2savior_core::item_name::LongName;
use d2savior_core::resolver::GameDataResolver;
use d2savior_core::stash::SharedStash;
use d2savior_core::stats::collect_item_properties;
use d2savior_core::versions::SaveVersion;
pub use engine::TargetType;
use engine::{
    BuildConstraints, CharacterStats, GearPolicy, SearchMode, SkillModel, Slot, TargetProfile,
};
use thiserror::Error;

/// Supported playable character classes for the build optimizer.
///
/// Exhaustive matching on `OptClass` ensures adding a new class (e.g. Amazon)
/// surfaces every class-dependent site at compile time instead of silently
/// falling back to another class's layout or settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OptClass {
    Sorceress,
    Paladin,
}

impl OptClass {
    /// All supported playable optimizer classes in canonical order.
    pub const ALL: [Self; 2] = [Self::Sorceress, Self::Paladin];

    /// Convert to the core save-file [`CharClass`].
    #[must_use]
    pub const fn to_core(self) -> CharClass {
        match self {
            Self::Sorceress => CharClass::Sorceress,
            Self::Paladin => CharClass::Paladin,
        }
    }

    /// Convert to the engine [`engine::CharClass`].
    #[must_use]
    pub const fn to_engine(self) -> engine::CharClass {
        match self {
            Self::Sorceress => engine::CharClass::Sorceress,
            Self::Paladin => engine::CharClass::Paladin,
        }
    }

    /// Convert from a core save-file [`CharClass`], returning `None` if unsupported.
    #[must_use]
    pub const fn from_core(class: CharClass) -> Option<Self> {
        match class {
            CharClass::Sorceress => Some(Self::Sorceress),
            CharClass::Paladin => Some(Self::Paladin),
            _ => None,
        }
    }

    /// Convert from an engine [`engine::CharClass`], returning `None` for non-playable targets.
    #[must_use]
    pub const fn from_engine(class: engine::CharClass) -> Option<Self> {
        match class {
            engine::CharClass::Sorceress => Some(Self::Sorceress),
            engine::CharClass::Paladin => Some(Self::Paladin),
            engine::CharClass::Act2Merc => None,
        }
    }

    /// Canonical display name (`"Sorceress"`, `"Paladin"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sorceress => "Sorceress",
            Self::Paladin => "Paladin",
        }
    }

    /// Lowercase preset/TOML key name (`"sorceress"`, `"paladin"`).
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Sorceress => "sorceress",
            Self::Paladin => "paladin",
        }
    }

    /// Match an exact lowercase preset/TOML key name (`"sorceress"`, `"paladin"`).
    #[must_use]
    pub fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.slug() == slug)
    }

    /// Three-letter D2R game-data class code (`"sor"`, `"pal"`).
    #[must_use]
    pub const fn d2r_code(self) -> &'static str {
        match self {
            Self::Sorceress => "sor",
            Self::Paladin => "pal",
        }
    }

    /// Parse a 3-letter D2R game-data class code (`"sor"`, `"pal"`).
    #[must_use]
    pub fn from_d2r_code(code: &str) -> Option<Self> {
        match code {
            "sor" => Some(Self::Sorceress),
            "pal" => Some(Self::Paladin),
            _ => None,
        }
    }
}

impl std::fmt::Display for OptClass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for OptClass {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let trimmed = s.trim();
        for cls in Self::ALL {
            if trimmed.eq_ignore_ascii_case(cls.slug()) {
                return Ok(cls);
            }
        }
        Err(format!(
            "unsupported optimizer class '{trimmed}' (expected one of: {})",
            Self::ALL.map(Self::slug).join(", ")
        ))
    }
}

/// Target class for optimizer reports (either a supported playable class or an Act 2 Mercenary).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReportClass {
    Player(OptClass),
    Act2Merc { name: String },
}

impl ReportClass {
    /// Return `true` if this report targets an Act 2 Mercenary.
    #[must_use]
    pub const fn is_merc(&self) -> bool {
        matches!(self, Self::Act2Merc { .. })
    }

    /// Return the playable [`OptClass`], or `None` for a mercenary target.
    #[must_use]
    pub const fn player_class(&self) -> Option<OptClass> {
        match self {
            Self::Player(c) => Some(*c),
            Self::Act2Merc { .. } => None,
        }
    }
}

impl std::fmt::Display for ReportClass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Player(c) => f.write_str(c.as_str()),
            Self::Act2Merc { name } => write!(f, "Act 2 Mercenary ({name})"),
        }
    }
}

/// Supported character classes for the build optimizer.
pub const SUPPORTED_OPTIMIZER_CLASSES: [CharClass; 2] =
    [OptClass::Sorceress.to_core(), OptClass::Paladin.to_core()];

/// All active optimizer gear slot names.
pub const ALL_GEAR_SLOTS: [&str; 10] = [
    "amulet", "armor", "belt", "boots", "gloves", "helm", "ring", "shield", "weapon", "weapon2h",
];

const SWAP_SLOTS_DEFAULT: [EquipSlot; 2] = [EquipSlot::WeaponII, EquipSlot::ShieldII];

/// Errors returned by shared optimizer validation and parsing helpers.
#[derive(Debug, Error)]
pub enum CommonError {
    #[error("Empty --keep-gear value; expected one or more of: {valid} (join with '+')")]
    EmptyKeepGear { valid: &'static str },
    #[error(
        "Invalid --keep-gear group or slot '{token}'; expected one or more of: {valid} (join with '+')"
    )]
    InvalidKeepGear { token: String, valid: &'static str },
    #[error("Character '{name}' is {actual}, expected {expected}")]
    UnsupportedClass {
        name: String,
        actual: CharClass,
        expected: String,
    },
    #[error("Unknown target_type '{raw}'; expected one of: boss, champion, trash")]
    UnknownTargetType { raw: String },
}

const VALID_KEEP_GEAR_LIST: &str =
    "all, weapon, jewelry, armor, helm, chest, belt, gloves, boots, amulet, ring, shield";

/// Return the 32-bit GUID of `item`, or `0` for simple items without extended info.
#[must_use]
pub fn item_guid(item: &D2Item) -> u32 {
    item.ext_info().map_or(0, |ext| ext.guid)
}

/// Return `true` if `item` has a non-zero GUID listed in `ignore_ids`.
#[must_use]
pub fn is_ignored_item(item: &D2Item, ignore_ids: &[u32]) -> bool {
    if ignore_ids.is_empty() {
        return false;
    }
    let guid = item_guid(item);
    guid != 0 && ignore_ids.contains(&guid)
}

/// Format a non-zero item GUID as `0xXXXXXXXX`.
#[must_use]
pub fn format_item_id(guid: u32) -> String {
    format!("0x{guid:08X}")
}

/// Parse an item GUID from hexadecimal string (with or without `0x`/`0X` prefix).
pub fn parse_item_id(raw: &str) -> Result<u32, String> {
    let trimmed = raw.trim();
    let hex = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    if hex.is_empty() {
        return Err(format!(
            "invalid item ID '{raw}': expected hex u32 like 0x1234ABCD"
        ));
    }
    u32::from_str_radix(hex, 16)
        .map_err(|_| format!("invalid item ID '{raw}': expected hex u32 like 0x1234ABCD"))
}

/// Keep-gear CLI/preset specification.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum KeepGearSpec {
    #[default]
    None,
    All,
    Expr(String),
}

/// Parse a `--keep-gear` specification into the sorted set of kept optimizer slot names.
pub fn parse_keep_gear(spec: &KeepGearSpec) -> Result<BTreeSet<&'static str>, CommonError> {
    match spec {
        KeepGearSpec::None => Ok(BTreeSet::new()),
        KeepGearSpec::All => Ok(ALL_GEAR_SLOTS.into_iter().collect()),
        KeepGearSpec::Expr(raw) => {
            let trimmed = raw.trim().to_ascii_lowercase();
            if trimmed.is_empty() {
                return Err(CommonError::EmptyKeepGear {
                    valid: VALID_KEEP_GEAR_LIST,
                });
            }
            let mut slots = BTreeSet::new();
            for part in trimmed.split('+') {
                let token = part.trim();
                match token {
                    "all" => slots.extend(ALL_GEAR_SLOTS),
                    "weapon" => slots.extend(["weapon", "weapon2h", "shield"]),
                    "jewelry" => slots.extend(["amulet", "ring"]),
                    "armor" => slots.extend(["helm", "armor", "belt", "gloves", "boots"]),
                    "helm" | "helmet" => {
                        slots.insert("helm");
                    }
                    "chest" | "body" => {
                        slots.insert("armor");
                    }
                    "belt" => {
                        slots.insert("belt");
                    }
                    "gloves" => {
                        slots.insert("gloves");
                    }
                    "boots" => {
                        slots.insert("boots");
                    }
                    "amulet" => {
                        slots.insert("amulet");
                    }
                    "ring" | "rings" => {
                        slots.insert("ring");
                    }
                    "shield" => {
                        slots.insert("shield");
                    }
                    other => {
                        return Err(CommonError::InvalidKeepGear {
                            token: other.to_owned(),
                            valid: VALID_KEEP_GEAR_LIST,
                        });
                    }
                }
            }
            Ok(slots)
        }
    }
}

/// Resolve [`GearPolicy`] for [`CharacterBaseline`] / [`BuildConstraints`].
pub fn resolve_fixed_gear(spec: &KeepGearSpec) -> Result<GearPolicy, CommonError> {
    let kept = parse_keep_gear(spec)?;
    if kept.is_empty() {
        return Ok(GearPolicy::Free);
    }
    if kept.len() == ALL_GEAR_SLOTS.len() {
        return Ok(GearPolicy::AllFixed);
    }
    let slots = kept
        .into_iter()
        .filter_map(|s| s.parse::<Slot>().ok())
        .collect();
    Ok(GearPolicy::Fixed(slots))
}

/// Return `(left_skill, right_skill)` for the character's currently active weapon set.
#[must_use]
pub fn active_skill_bindings(char_data: &D2SStruct) -> (SkillId, SkillId) {
    let hotkeys = match &char_data.header {
        HeaderVariant::V69(h) => &h.hotkeys,
        HeaderVariant::Common(h) => &h.hotkeys,
    };
    if char_data.weapon_set == 0 {
        (
            SkillId(hotkeys.left_skill_1 as u16),
            SkillId(hotkeys.right_skill_1 as u16),
        )
    } else {
        (
            SkillId(hotkeys.left_skill_2 as u16),
            SkillId(hotkeys.right_skill_2 as u16),
        )
    }
}

/// Return the inactive (swap) weapon/shield [`EquipSlot`]s for the character's active weapon set.
#[must_use]
pub const fn inactive_weapon_slots(char_data: &D2SStruct) -> [EquipSlot; 2] {
    if char_data.weapon_set == 0 {
        [EquipSlot::WeaponII, EquipSlot::ShieldII]
    } else {
        [EquipSlot::WeaponI, EquipSlot::ShieldI]
    }
}

/// Format a human-readable label for a slice of character classes.
#[must_use]
pub fn supported_classes_label(classes: &[CharClass]) -> String {
    match classes {
        [] => "supported".to_owned(),
        [only] => only.to_string(),
        [a, b] => format!("{a} or {b}"),
        many => {
            let head: Vec<String> = many[..many.len() - 1]
                .iter()
                .map(ToString::to_string)
                .collect();
            format!("{}, or {}", head.join(", "), many[many.len() - 1])
        }
    }
}

/// Return the effective character level (clamped to `>= 1`), preferring `player_stats.level()`.
#[must_use]
pub fn effective_char_level(char_data: &D2SStruct) -> i32 {
    let ps_level = i32::try_from(char_data.player_stats.level()).unwrap_or(0);
    let raw = if ps_level > 0 {
        ps_level
    } else {
        i32::from(char_data.char_level())
    };
    raw.max(1)
}

/// Return the character's raw hard skill levels slice if valid, otherwise an empty slice.
#[must_use]
pub fn valid_skill_levels(char_data: &D2SStruct) -> &[u8] {
    if char_data.skills.is_valid() {
        &char_data.skills.skill_levels
    } else {
        &[]
    }
}

/// Convert a dash-separated identifier like `"holy-fire"` into `"Holy Fire"`.
#[must_use]
pub fn title_case_dashed(s: &str) -> String {
    s.split('-')
        .map(|w| {
            let mut chars = w.chars();
            chars.next().map_or_else(String::new, |first| {
                let mut out = first.to_uppercase().to_string();
                out.push_str(&chars.as_str().to_lowercase());
                out
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn validate_char_class(char_data: &D2SStruct, allowed: &[CharClass]) -> Result<(), CommonError> {
    let actual = char_data.char_class();
    if !allowed.contains(&actual) {
        return Err(CommonError::UnsupportedClass {
            name: char_data.char_name().into_owned(),
            actual,
            expected: supported_classes_label(allowed),
        });
    }
    Ok(())
}

/// Validate that a parsed character is a Sorceress.
pub fn validate_sorceress(char_data: &D2SStruct) -> Result<(), CommonError> {
    validate_char_class(char_data, &[CharClass::Sorceress])
}

/// Validate that a parsed character is a Paladin.
pub fn validate_paladin(char_data: &D2SStruct) -> Result<(), CommonError> {
    validate_char_class(char_data, &[CharClass::Paladin])
}

/// Validate that a parsed character belongs to a supported optimizer class and return its [`OptClass`].
pub fn validate_supported_opt_class(char_data: &D2SStruct) -> Result<OptClass, CommonError> {
    validate_char_class(char_data, &SUPPORTED_OPTIMIZER_CLASSES)?;
    OptClass::from_core(char_data.char_class()).ok_or_else(|| CommonError::UnsupportedClass {
        name: char_data.char_name().into_owned(),
        actual: char_data.char_class(),
        expected: supported_classes_label(&SUPPORTED_OPTIMIZER_CLASSES),
    })
}

/// Validate that a parsed character belongs to a supported optimizer class.
pub fn validate_supported_class(char_data: &D2SStruct) -> Result<(), CommonError> {
    validate_supported_opt_class(char_data).map(|_| ())
}

fn long_name_levelreq(
    long_name: &LongName,
    resolver: &GameDataResolver<'_>,
    is_crafted: bool,
) -> i32 {
    let mut max_req: Option<i32> = None;
    let mut count = 0i32;
    for pid in long_name.prefixes.into_iter().flatten() {
        if pid != 0
            && let Some(info) = resolver.get_magic_prefix(pid)
        {
            max_req = Some(max_req.map_or(info.levelreq, |m| m.max(info.levelreq)));
            count += 1;
        }
    }
    for sid in long_name.suffixes.into_iter().flatten() {
        if sid != 0
            && let Some(info) = resolver.get_magic_suffix(sid)
        {
            max_req = Some(max_req.map_or(info.levelreq, |m| m.max(info.levelreq)));
            count += 1;
        }
    }
    let Some(max_req) = max_req else {
        return 0;
    };
    if is_crafted {
        max_req + 10 + 3 * count
    } else {
        max_req
    }
}

/// Compute effective level requirement across base, unique/set, affixes, runewords, and sockets.
#[must_use]
pub fn item_levelreq(item: &D2Item, resolver: &GameDataResolver<'_>) -> i32 {
    let code = item.code_str();
    let mut req = resolver
        .data()
        .get_item(code.trim())
        .map_or(0, |info| info.levelreq);

    if let Some(ext) = item.ext_info() {
        match &ext.quality_data {
            QualityData::Unique(uid) => {
                if let Some(info) = resolver.get_unique_item(*uid) {
                    req = req.max(info.levelreq);
                }
            }
            QualityData::Set(sid) => {
                if let Some(info) = resolver.get_set_item(*sid) {
                    req = req.max(info.levelreq);
                }
            }
            QualityData::Magic { prefix, suffix } => {
                if *prefix != 0
                    && let Some(info) = resolver.get_magic_prefix(*prefix)
                {
                    req = req.max(info.levelreq);
                }
                if *suffix != 0
                    && let Some(info) = resolver.get_magic_suffix(*suffix)
                {
                    req = req.max(info.levelreq);
                }
            }
            QualityData::Rare(ln) => {
                req = req.max(long_name_levelreq(ln, resolver, false));
            }
            QualityData::Crafted(ln) => {
                req = req.max(long_name_levelreq(ln, resolver, true));
            }
            _ => {}
        }

        if item.is_runeword()
            && item.gem_items.is_empty()
            && let Some(rw_id) = ext.rune_id.filter(|&id| id != 0)
            && let Some(rw_info) = resolver.get_runeword(rw_id)
        {
            for rune_code in &rw_info.rune_codes {
                if let Some(rune_item) = resolver.data().get_item(rune_code.trim()) {
                    req = req.max(rune_item.levelreq);
                }
            }
        }
    }

    for gem in &item.gem_items {
        req = req.max(item_levelreq(gem, resolver));
    }
    req
}

/// Return `bo_oskill + all_skills + bc_bonus` if `item` grants Battle Orders, else `None`.
///
/// Includes `+1` when the item also grants Battle Command (e.g. Call to Arms), which is cast
/// before Battle Orders in-game.
#[must_use]
pub fn item_cta_bo(
    item: &D2Item,
    resolver: &GameDataResolver<'_>,
    version: SaveVersion,
) -> Option<i32> {
    let mut bo_oskill: Option<i32> = None;
    let mut has_bc = false;
    let mut all_skills = 0i32;
    for prop in collect_item_properties(item, resolver, version, None, false) {
        if prop.stat_id == StatId::OSKILL && prop.params.len() >= 2 {
            if prop.params[0] == i64::from(SkillId::BATTLE_ORDERS.raw()) {
                bo_oskill = Some(bo_oskill.unwrap_or(0) + prop.params[1] as i32);
            } else if prop.params[0] == i64::from(SkillId::BATTLE_COMMAND.raw())
                && prop.params[1] > 0
            {
                has_bc = true;
            }
        } else if prop.stat_id == StatId::ALL_SKILLS {
            let val = prop.params.first().copied().unwrap_or(prop.value) as i32;
            all_skills += val;
        }
    }
    bo_oskill.map(|bo| bo + all_skills + i32::from(has_bc))
}

fn item_all_skills(item: &D2Item, resolver: &GameDataResolver<'_>, version: SaveVersion) -> i32 {
    collect_item_properties(item, resolver, version, None, false)
        .into_iter()
        .filter(|p| p.stat_id == StatId::ALL_SKILLS)
        .map(|p| p.params.first().copied().unwrap_or(p.value) as i32)
        .sum()
}

/// Format a character item's human-readable location label.
#[must_use]
pub fn format_item_location(char_name: &str, item: &D2Item, swap_slots: [EquipSlot; 2]) -> String {
    if item.location == ItemLocation::Equipped {
        let slot = EquipSlot::from(item.position);
        if swap_slots.contains(&slot) {
            return format!("{char_name} Swap");
        }
        return format!("{char_name} Equipped");
    }
    match item.stored_in {
        StoredIn::Stash => format!("{char_name} Stash"),
        StoredIn::Inventory => format!("{char_name} Inv"),
        _ => char_name.to_owned(),
    }
}

/// Return per-character locality rank (0 equipped, 1 swap, 2 inv, 3 stash, 4 other).
#[must_use]
pub fn char_item_locality_rank(item: &D2Item, swap_slots: [EquipSlot; 2]) -> i32 {
    if item.location == ItemLocation::Equipped {
        let slot = EquipSlot::from(item.position);
        return if swap_slots.contains(&slot) { 1 } else { 0 };
    }
    match item.stored_in {
        StoredIn::Inventory => 2,
        StoredIn::Stash => 3,
        _ => 4,
    }
}

/// An item yielded from a character or shared stash during pool traversal.
#[derive(Debug, Clone)]
pub struct PoolItem<'a> {
    pub item: &'a D2Item,
    pub loc: String,
    pub version: SaveVersion,
    pub resolver: GameDataResolver<'a>,
    pub locality_rank: i32,
    pub stack_count: usize,
    pub is_primary: bool,
    pub is_active_primary: bool,
    pub is_stash: bool,
    pub source_idx: usize,
}

fn collect_char_pool_items<'a>(
    out: &mut Vec<PoolItem<'a>>,
    ch: &'a D2SStruct,
    is_primary: bool,
    source_idx: usize,
    resolver: GameDataResolver<'a>,
    skip_swap_cta: bool,
    skip_equipped: bool,
) {
    let ver = ch.version.or_default_d2r();
    let ver_res = resolver.for_version(ver);
    let char_name = ch.char_name();
    let swap_slots = inactive_weapon_slots(ch);
    let has_swap_cta = skip_swap_cta
        && ch.item_list.items.iter().any(|it| {
            it.location == ItemLocation::Equipped
                && swap_slots.contains(&EquipSlot::from(it.position))
                && item_cta_bo(it, &ver_res, ver).is_some()
        });
    let rank_offset = if is_primary { 0 } else { 100 };

    for it in &ch.item_list.items {
        if skip_equipped
            && (it.location == ItemLocation::Equipped
                || (it.location == ItemLocation::Stored && it.stored_in == StoredIn::Inventory))
        {
            continue;
        }
        let is_swap = it.location == ItemLocation::Equipped
            && swap_slots.contains(&EquipSlot::from(it.position));
        if has_swap_cta && is_swap {
            continue;
        }
        let is_active_primary = is_primary && it.location == ItemLocation::Equipped && !is_swap;
        out.push(PoolItem {
            item: it,
            loc: format_item_location(&char_name, it, swap_slots),
            version: ver,
            resolver: ver_res,
            locality_rank: rank_offset + char_item_locality_rank(it, swap_slots),
            stack_count: 1,
            is_primary,
            is_active_primary,
            is_stash: false,
            source_idx,
        });
    }
}

/// Collect items across `primary_char`, `stashes`, and `extra_chars` with locality metadata.
#[must_use]
pub fn collect_pool_items<'a>(
    primary_char: Option<&'a D2SStruct>,
    extra_chars: &'a [D2SStruct],
    stashes: &'a [SharedStash],
    resolver: GameDataResolver<'a>,
    skip_swap_cta: bool,
) -> Vec<PoolItem<'a>> {
    collect_pool_items_excluding(
        primary_char,
        extra_chars,
        stashes,
        resolver,
        skip_swap_cta,
        &[],
    )
}

/// Collect items across `primary_char`, `stashes`, and `extra_chars`, omitting equipped gear and
/// inventory items from any *extra* character matching `exclude_equipped` (case-insensitive name
/// or `"all"`).
///
/// Includes mercenary-equipped gear by default (`include_merc_equipped = true`).
#[must_use]
pub fn collect_pool_items_excluding<'a>(
    primary_char: Option<&'a D2SStruct>,
    extra_chars: &'a [D2SStruct],
    stashes: &'a [SharedStash],
    resolver: GameDataResolver<'a>,
    skip_swap_cta: bool,
    exclude_equipped: &[String],
) -> Vec<PoolItem<'a>> {
    collect_pool_items_with_options(
        primary_char,
        extra_chars,
        stashes,
        resolver,
        skip_swap_cta,
        exclude_equipped,
        true,
    )
}

/// Collect items across `primary_char`, `stashes`, and `extra_chars`, omitting equipped gear and
/// inventory items from any *extra* character matching `exclude_equipped` (case-insensitive name
/// or `"all"`), and optionally including mercenary-equipped gear (`include_merc_equipped`, marked
/// non-active for character `--keep-gear` and ordered behind character-owned gear on locality
/// ties).
///
/// `primary_char`'s own equipped gear and inventory are never excluded here so target character
/// optimization keeps its active loadout (and `"self"` only applies to mercenary optimization).
#[must_use]
pub fn collect_pool_items_with_options<'a>(
    primary_char: Option<&'a D2SStruct>,
    extra_chars: &'a [D2SStruct],
    stashes: &'a [SharedStash],
    resolver: GameDataResolver<'a>,
    skip_swap_cta: bool,
    exclude_equipped: &[String],
    include_merc_equipped: bool,
) -> Vec<PoolItem<'a>> {
    let mut out = Vec::new();
    if let Some(primary) = primary_char {
        collect_char_pool_items(&mut out, primary, true, 0, resolver, skip_swap_cta, false);
        if include_merc_equipped {
            let start = out.len();
            collect_merc_equipped_items(&mut out, primary, true, 0, resolver);
            for pi in &mut out[start..] {
                pi.is_active_primary = false;
                pi.locality_rank = 5;
            }
        }
    }

    for (stash_idx, stash) in stashes.iter().enumerate() {
        let stash_source_idx = 1 + stash_idx;
        for (idx, tab) in stash.tabs.iter().enumerate() {
            let tab_num = idx + 1;
            let ver = tab.item_format.or_default_d2r();
            let ver_res = resolver.for_version(ver);
            let loc = format!("Stash Tab {tab_num}");
            let is_adv = tab.tab_type == StashTabType::Advanced;
            for it in tab.items() {
                let cnt = if is_adv {
                    usize::from(it.stash_stack_size())
                } else {
                    1
                };
                if is_adv && cnt == 0 {
                    continue;
                }
                out.push(PoolItem {
                    item: it,
                    loc: loc.clone(),
                    version: ver,
                    resolver: ver_res,
                    locality_rank: 10 + tab_num as i32,
                    stack_count: cnt,
                    is_primary: false,
                    is_active_primary: false,
                    is_stash: true,
                    source_idx: stash_source_idx,
                });
            }
        }
    }

    let extra_base_idx = 1 + stashes.len();
    for (i, ch) in extra_chars.iter().enumerate() {
        let skip_ch_eq = should_exclude_char_equipped(&ch.char_name(), false, exclude_equipped);
        collect_char_pool_items(
            &mut out,
            ch,
            false,
            extra_base_idx + i,
            resolver,
            skip_swap_cta,
            skip_ch_eq,
        );
        if include_merc_equipped && !skip_ch_eq {
            let start = out.len();
            collect_merc_equipped_items(&mut out, ch, false, extra_base_idx + i, resolver);
            for pi in &mut out[start..] {
                pi.locality_rank = 105;
            }
        }
    }
    out
}

fn collect_merc_equipped_items<'a>(
    out: &mut Vec<PoolItem<'a>>,
    ch: &'a D2SStruct,
    is_primary: bool,
    source_idx: usize,
    resolver: GameDataResolver<'a>,
) {
    if !ch.is_expansion() || !ch.has_mercenary() {
        return;
    }
    let Some(merc_items) = &ch.mercenary.items else {
        return;
    };
    let ver = ch.version.or_default_d2r();
    let ver_res = resolver.for_version(ver);
    let char_name = ch.char_name();
    let loc = format!("{char_name} Merc Equipped");
    let locality_rank = if is_primary { 0 } else { 100 };
    for it in &merc_items.items {
        out.push(PoolItem {
            item: it,
            loc: loc.clone(),
            version: ver,
            resolver: ver_res,
            locality_rank,
            stack_count: 1,
            is_primary,
            is_active_primary: is_primary,
            is_stash: false,
            source_idx,
        });
    }
}

/// Return `true` if `char_name`'s equipped and inventory items should be excluded based on
/// `exclude_equipped`.
#[must_use]
pub fn should_exclude_char_equipped(
    char_name: &str,
    is_primary: bool,
    exclude_equipped: &[String],
) -> bool {
    exclude_equipped.iter().any(|entry| {
        entry.split(',').any(|raw| {
            let tok = raw.trim();
            !tok.is_empty()
                && (tok.eq_ignore_ascii_case("all")
                    || (is_primary && tok.eq_ignore_ascii_case("self"))
                    || tok.eq_ignore_ascii_case(char_name))
        })
    })
}

/// Collect items across `primary_char` (including its mercenary's gear as active), `stashes`,
/// and `extra_chars` (including their mercenaries' gear) for mercenary optimization.
///
/// Any character matching `exclude_equipped` (case-insensitive name, `"self"`, or `"all"`)
/// has its own equipped gear and inventory items omitted (its stash, cube, and mercenary gear
/// remain eligible).
#[must_use]
pub fn collect_merc_pool_items<'a>(
    primary_char: &'a D2SStruct,
    extra_chars: &'a [D2SStruct],
    stashes: &'a [SharedStash],
    resolver: GameDataResolver<'a>,
    exclude_equipped: &[String],
) -> Vec<PoolItem<'a>> {
    let mut out = Vec::new();
    collect_merc_equipped_items(&mut out, primary_char, true, 0, resolver);

    // Character's own items (stash, inv, equipped) are eligible in the full pool,
    // but NOT marked `is_active_primary` because `--keep-gear` targets the mercenary's gear.
    let skip_primary_eq =
        should_exclude_char_equipped(&primary_char.char_name(), true, exclude_equipped);
    let mut char_items = Vec::new();
    collect_char_pool_items(
        &mut char_items,
        primary_char,
        true,
        0,
        resolver,
        false,
        skip_primary_eq,
    );
    for mut pi in char_items {
        pi.is_active_primary = false;
        pi.locality_rank += 1;
        out.push(pi);
    }

    for (stash_idx, stash) in stashes.iter().enumerate() {
        let stash_source_idx = 1 + stash_idx;
        for (idx, tab) in stash.tabs.iter().enumerate() {
            let tab_num = idx + 1;
            let ver = tab.item_format.or_default_d2r();
            let ver_res = resolver.for_version(ver);
            let loc = format!("Stash Tab {tab_num}");
            let is_adv = tab.tab_type == StashTabType::Advanced;
            for it in tab.items() {
                let cnt = if is_adv {
                    usize::from(it.stash_stack_size())
                } else {
                    1
                };
                if is_adv && cnt == 0 {
                    continue;
                }
                out.push(PoolItem {
                    item: it,
                    loc: loc.clone(),
                    version: ver,
                    resolver: ver_res,
                    locality_rank: 10 + tab_num as i32,
                    stack_count: cnt,
                    is_primary: false,
                    is_active_primary: false,
                    is_stash: true,
                    source_idx: stash_source_idx,
                });
            }
        }
    }

    let extra_base_idx = 1 + stashes.len();
    for (i, ch) in extra_chars.iter().enumerate() {
        collect_merc_equipped_items(&mut out, ch, false, extra_base_idx + i, resolver);
        let skip_ch_eq = should_exclude_char_equipped(&ch.char_name(), false, exclude_equipped);
        let mut extra_items = Vec::new();
        collect_char_pool_items(
            &mut extra_items,
            ch,
            false,
            extra_base_idx + i,
            resolver,
            false,
            skip_ch_eq,
        );
        for mut pi in extra_items {
            pi.locality_rank += 1;
            out.push(pi);
        }
    }
    out
}

/// Skill level, all-resist bonus, and physical damage reduction % granted by a Treachery Fade proc.
pub const FADE_PROC_SLVL: i32 = 15;
pub const FADE_PROC_ALL_RES: i32 = 60;
pub const FADE_PROC_PDR_PCT: i32 = 15;

/// Format a human-readable difficulty label including active Conviction, Fade, and/or Salvation modifiers.
#[must_use]
pub fn format_diff_label(
    diff: Difficulty,
    enemy_conviction: i32,
    fade_proc: bool,
    salvation: bool,
) -> String {
    let mut mods = Vec::new();
    if enemy_conviction > 0 {
        mods.push(format!("Conviction Lv{enemy_conviction}"));
    }
    if fade_proc {
        mods.push(format!("Fade Lv{FADE_PROC_SLVL}"));
    }
    if salvation {
        mods.push("Salvation".to_owned());
    }
    if mods.is_empty() {
        diff.to_string()
    } else {
        format!("{diff} ({})", mods.join(", "))
    }
}

/// Return `true` if `item` grants Chance to Cast Fade when struck (e.g. Treachery).
#[must_use]
pub fn item_has_fade_proc(
    item: &D2Item,
    resolver: &GameDataResolver<'_>,
    version: SaveVersion,
) -> bool {
    collect_item_properties(item, resolver, version, None, false)
        .into_iter()
        .any(|prop| {
            prop.stat_id == StatId::SKILL_ON_GETHIT
                && prop.params.len() >= 3
                && prop.params[2] > 0
                && prop.params[1] == i64::from(SkillId::FADE.raw())
        })
}

/// Return `true` if any item in the character/stash/merc pool grants CtC Fade when struck
/// (e.g. Treachery) and meets `max_level` (when set).
#[must_use]
pub fn has_fade_proc_item(
    primary_char: Option<&D2SStruct>,
    extra_chars: &[D2SStruct],
    stashes: &[SharedStash],
    resolver: GameDataResolver<'_>,
    max_level: Option<i32>,
) -> bool {
    let pool = collect_pool_items(primary_char, extra_chars, stashes, resolver, false);
    pool.into_iter().any(|entry| {
        max_level.is_none_or(|ml| item_levelreq(entry.item, &entry.resolver) <= ml)
            && item_has_fade_proc(entry.item, &entry.resolver, entry.version)
    })
}

/// Return max Battle Orders bonus (`oskill + all_skills + BC + swap shield all_skills`) from any
/// CTA in pool, else `default`.
#[must_use]
pub fn detect_cta_bo_bonus(
    primary_char: Option<&D2SStruct>,
    extra_chars: &[D2SStruct],
    stashes: &[SharedStash],
    resolver: GameDataResolver<'_>,
    max_level: Option<i32>,
    default: i32,
) -> i32 {
    let swap_offhand_all_skills = primary_char.map_or(0, |ch| {
        let ver = ch.version.or_default_d2r();
        let ver_res = resolver.for_version(ver);
        let swap_slots = inactive_weapon_slots(ch);
        ch.item_list
            .items
            .iter()
            .filter(|it| {
                it.location == ItemLocation::Equipped
                    && swap_slots.contains(&EquipSlot::from(it.position))
                    && max_level.is_none_or(|ml| item_levelreq(it, &ver_res) <= ml)
                    && item_cta_bo(it, &ver_res, ver).is_none()
            })
            .map(|it| item_all_skills(it, &ver_res, ver))
            .sum()
    });
    let mut best: Option<i32> = None;
    for entry in collect_pool_items(primary_char, extra_chars, stashes, resolver, false) {
        if let Some(max_lvl) = max_level
            && item_levelreq(entry.item, &entry.resolver) > max_lvl
        {
            continue;
        }
        if let Some(mut bonus) = item_cta_bo(entry.item, &entry.resolver, entry.version) {
            let is_two_handed = entry
                .resolver
                .data()
                .get_item(entry.item.code_str().trim())
                .is_some_and(|info| info.two_handed);
            if !is_two_handed {
                bonus += swap_offhand_all_skills;
            }
            best = Some(best.map_or(bonus, |b| b.max(bonus)));
        }
    }
    best.unwrap_or(default)
}

/// Synthesized monster stats `(target_def, target_ar, target_lvl, target_hp)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonsterStats {
    pub target_def: i32,
    pub target_ar: i32,
    pub target_lvl: i32,
    pub target_hp: i32,
}

/// Synthesize `(target_def, target_ar, target_lvl, target_hp)` for `difficulty` and `target_type`.
#[must_use]
pub fn synthesize_monster_stats(
    difficulty: Difficulty,
    target_type: TargetType,
    char_level: i32,
) -> MonsterStats {
    let clvl = char_level.max(1);
    let (base_def, min_lvl, base_ar, base_hp) = match difficulty {
        Difficulty::Normal => (6, 1, 16, 15),
        Difficulty::Nightmare => (12, 36, 30, 45),
        Difficulty::Hell => (20, 67, 52, 100),
    };
    let target_def = match target_type {
        TargetType::Boss => (base_def * 3 / 2) * clvl,
        TargetType::Trash | TargetType::Champion => base_def * clvl,
    };
    let eff_lvl = min_lvl.max(clvl);
    let mlvl_offset = match target_type {
        TargetType::Trash => 0,
        TargetType::Champion => 2,
        TargetType::Boss => 3,
    };
    let target_lvl = (eff_lvl + mlvl_offset).min(99);
    let ar_mult = match target_type {
        TargetType::Trash => 1.0_f64,
        TargetType::Champion => 1.5_f64,
        TargetType::Boss => 1.8_f64,
    };
    let target_ar = ((f64::from(base_ar) * ar_mult).round() as i32) * eff_lvl;
    let hp_mult = match target_type {
        TargetType::Trash => 1,
        TargetType::Champion => 3,
        TargetType::Boss => 10,
    };
    let target_hp = base_hp * clvl * hp_mult;

    MonsterStats {
        target_def,
        target_ar,
        target_lvl,
        target_hp,
    }
}

/// Baseline character stats and limits shared across constraint builders.
#[derive(Debug, Clone)]
pub struct CharacterBaseline {
    pub character: CharacterStats,
    pub target: TargetProfile,
    pub skills: SkillModel,
    pub max_charm_slots: i32,
    pub gear_policy: GearPolicy,
}

impl CharacterBaseline {
    /// Construct a [`BuildConstraints`] seeded with this baseline and `mode` / `limit`.
    #[must_use]
    pub fn build_constraints(&self, mode: SearchMode, limit: usize) -> BuildConstraints {
        BuildConstraints {
            min_fcr: 0,
            min_fhr: 0,
            min_fr: 0,
            min_lr: 0,
            min_cr: 0,
            min_pr: 0,
            max_charm_slots: self.max_charm_slots,
            mode,
            limit,
            gear_policy: self.gear_policy.clone(),
            character: self.character.clone(),
            target: self.target.clone(),
            skills: self.skills.clone(),
            ..BuildConstraints::default()
        }
    }
}

/// Default swap slots (`WeaponII`, `ShieldII`) for callers without a `D2SStruct`.
#[must_use]
pub const fn default_swap_slots() -> [EquipSlot; 2] {
    SWAP_SLOTS_DEFAULT
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_gear_parsing_and_aliases() {
        assert_eq!(
            resolve_fixed_gear(&KeepGearSpec::None).unwrap(),
            GearPolicy::Free
        );
        assert_eq!(
            resolve_fixed_gear(&KeepGearSpec::All).unwrap(),
            GearPolicy::AllFixed
        );
        assert_eq!(
            resolve_fixed_gear(&KeepGearSpec::Expr("weapon+helmet+body".to_owned())).unwrap(),
            GearPolicy::Fixed(vec![
                Slot::Armor,
                Slot::Helm,
                Slot::Shield,
                Slot::Weapon,
                Slot::Weapon2h,
            ])
        );
        assert!(parse_keep_gear(&KeepGearSpec::Expr("bogus".to_owned())).is_err());
    }

    #[test]
    fn synthesize_monster_stats_matches_python() {
        let hell_boss = synthesize_monster_stats(Difficulty::Hell, TargetType::Boss, 85);
        assert_eq!(hell_boss.target_def, 30 * 85);
        assert_eq!(hell_boss.target_lvl, 88);
        assert_eq!(hell_boss.target_ar, 94 * 85);
        assert_eq!(hell_boss.target_hp, 100 * 85 * 10);
    }

    #[test]
    fn should_exclude_char_equipped_handles_names_self_all_and_csv() {
        let empty: Vec<String> = Vec::new();
        assert!(!should_exclude_char_equipped("sork", true, &empty));

        // Case-insensitive name match + comma-separated tokens + whitespace/empty tokens
        let csv = vec![" Sork , , smite ".to_owned()];
        assert!(should_exclude_char_equipped("sork", true, &csv));
        assert!(should_exclude_char_equipped("SMITE", false, &csv));
        assert!(!should_exclude_char_equipped("mule", false, &csv));

        // "self" matches primary only
        let self_only = vec!["SELF".to_owned()];
        assert!(should_exclude_char_equipped("sork", true, &self_only));
        assert!(!should_exclude_char_equipped("smite", false, &self_only));

        // "all" matches both primary and extra characters
        let all = vec!["all".to_owned()];
        assert!(should_exclude_char_equipped("sork", true, &all));
        assert!(should_exclude_char_equipped("mule", false, &all));

        // Repeated flags
        let multi = vec!["sork".to_owned(), "javazon".to_owned()];
        assert!(should_exclude_char_equipped("sork", true, &multi));
        assert!(should_exclude_char_equipped("Javazon", false, &multi));
        assert!(!should_exclude_char_equipped("smite", false, &multi));
    }

    #[test]
    fn has_fade_proc_item_checks_merc_gear_and_max_level() {
        use std::path::PathBuf;

        use d2savior_core::io::load_d2s;
        use d2savior_core::loader::FsDataSource;
        use d2savior_core::resolver::GameDataContext;

        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let source = FsDataSource::new(root.join("data"));
        let ctx = GameDataContext::load(&source, "enUS").unwrap();

        // smite in uber_snapshot has Treachery (rlvl 43) equipped on its mercenary.
        let (smite, _) = load_d2s(
            root.join("tests/fixtures/uber_snapshot/smite.d2s"),
            &ctx.game_data,
        )
        .unwrap();
        let res = ctx.resolver(smite.version.or_default_d2r());
        assert!(has_fade_proc_item(Some(&smite), &[], &[], res, None));
        assert!(has_fade_proc_item(Some(&smite), &[], &[], res, Some(43)));
        assert!(!has_fade_proc_item(Some(&smite), &[], &[], res, Some(42)));

        // sork fixture has no CtC Fade item.
        let (sork, _) = load_d2s(root.join("tests/fixtures/sork.d2s"), &ctx.game_data).unwrap();
        let sork_res = ctx.resolver(sork.version.or_default_d2r());
        assert!(!has_fade_proc_item(Some(&sork), &[], &[], sork_res, None));
        // But finds Treachery when smite is passed as an extra character.
        assert!(has_fade_proc_item(
            Some(&sork),
            std::slice::from_ref(&smite),
            &[],
            sork_res,
            Some(75),
        ));
    }

    #[test]
    fn collect_pool_items_excluding_omits_only_extra_equipped() {
        use std::path::PathBuf;

        use d2savior_core::io::load_d2s;
        use d2savior_core::loader::FsDataSource;
        use d2savior_core::resolver::GameDataContext;

        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let source = FsDataSource::new(root.join("data"));
        let ctx = GameDataContext::load(&source, "enUS").unwrap();

        let (smite, _) = load_d2s(
            root.join("tests/fixtures/uber_snapshot/smite.d2s"),
            &ctx.game_data,
        )
        .unwrap();
        let (sork, _) = load_d2s(root.join("tests/fixtures/sork.d2s"), &ctx.game_data).unwrap();
        let res = ctx.resolver(smite.version.or_default_d2r());

        let baseline = collect_pool_items_excluding(
            Some(&smite),
            std::slice::from_ref(&sork),
            &[],
            res,
            true,
            &[],
        );
        assert!(
            baseline
                .iter()
                .any(|p| p.is_primary && p.item.location == ItemLocation::Equipped)
        );
        assert!(
            baseline
                .iter()
                .any(|p| !p.is_primary && p.item.location == ItemLocation::Equipped)
        );
        assert!(baseline.iter().any(|p| {
            !p.is_primary
                && p.item.location == ItemLocation::Stored
                && p.item.stored_in == StoredIn::Inventory
        }));

        let excl_sork = collect_pool_items_excluding(
            Some(&smite),
            std::slice::from_ref(&sork),
            &[],
            res,
            true,
            &["sork".to_owned()],
        );
        assert!(
            excl_sork
                .iter()
                .any(|p| p.is_primary && p.item.location == ItemLocation::Equipped)
        );
        assert!(excl_sork.iter().any(|p| {
            p.is_primary
                && p.item.location == ItemLocation::Stored
                && p.item.stored_in == StoredIn::Inventory
        }));
        assert!(
            !excl_sork
                .iter()
                .any(|p| !p.is_primary && p.item.location == ItemLocation::Equipped)
        );
        assert!(!excl_sork.iter().any(|p| {
            !p.is_primary
                && p.item.location == ItemLocation::Stored
                && p.item.stored_in == StoredIn::Inventory
        }));
        assert!(excl_sork.iter().any(|p| {
            !p.is_primary
                && p.item.location == ItemLocation::Stored
                && p.item.stored_in == StoredIn::Stash
        }));

        // "all" excludes extra characters' equipped and inventory items while keeping primary's.
        let excl_all = collect_pool_items_excluding(
            Some(&smite),
            std::slice::from_ref(&sork),
            &[],
            res,
            true,
            &["all".to_owned()],
        );
        assert!(
            excl_all
                .iter()
                .any(|p| p.is_primary && p.item.location == ItemLocation::Equipped)
        );
        assert!(excl_all.iter().any(|p| {
            p.is_primary
                && p.item.location == ItemLocation::Stored
                && p.item.stored_in == StoredIn::Inventory
        }));
        assert!(
            !excl_all
                .iter()
                .any(|p| !p.is_primary && p.item.location == ItemLocation::Equipped)
        );
        assert!(!excl_all.iter().any(|p| {
            !p.is_primary
                && p.item.location == ItemLocation::Stored
                && p.item.stored_in == StoredIn::Inventory
        }));

        // Merc pool: excluding "self" omits primary's equipped and inventory items too.
        let merc_excl_self = collect_merc_pool_items(
            &smite,
            std::slice::from_ref(&sork),
            &[],
            res,
            &["self".to_owned()],
        );
        assert!(!merc_excl_self.iter().any(|p| {
            p.is_primary
                && !p.loc.ends_with("Merc Equipped")
                && p.item.location == ItemLocation::Equipped
        }));
        assert!(!merc_excl_self.iter().any(|p| {
            p.is_primary
                && p.item.location == ItemLocation::Stored
                && p.item.stored_in == StoredIn::Inventory
        }));
        assert!(merc_excl_self.iter().any(|p| {
            !p.is_primary
                && p.item.location == ItemLocation::Stored
                && p.item.stored_in == StoredIn::Inventory
        }));

        // Mercenary-equipped items are included by default (non-active for character --keep-gear)
        // and omitted when `include_merc_equipped = false` or when the extra char is excluded.
        assert!(
            baseline
                .iter()
                .any(|p| p.loc.ends_with("Merc Equipped") && !p.is_active_primary),
            "expected mercenary-equipped items in default character pool"
        );
        let no_merc = collect_pool_items_with_options(
            Some(&smite),
            std::slice::from_ref(&sork),
            &[],
            res,
            true,
            &[],
            false,
        );
        assert!(
            !no_merc.iter().any(|p| p.loc.ends_with("Merc Equipped")),
            "include_merc_equipped=false must exclude all merc-equipped items"
        );
        assert!(
            !excl_sork
                .iter()
                .any(|p| !p.is_primary && p.loc.ends_with("Merc Equipped")),
            "excluding extra char must also exclude its merc-equipped items"
        );
    }

    #[test]
    fn parse_and_format_item_id() {
        assert_eq!(parse_item_id("0x1234ABCD").unwrap(), 0x1234_ABCD);
        assert_eq!(parse_item_id("0Xdeadbeef").unwrap(), 0xDEAD_BEEF);
        assert_eq!(parse_item_id("  00ff10aa ").unwrap(), 0x00FF_10AA);
        assert_eq!(format_item_id(0x00AB_CDEF), "0x00ABCDEF");
        assert!(parse_item_id("").is_err());
        assert!(parse_item_id("0x").is_err());
        assert!(parse_item_id("0xZZZZ").is_err());
        assert!(parse_item_id("0x1_0000_0000").is_err());
    }
}
