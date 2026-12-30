use std::fmt;
use std::iter::Sum;
use std::num::NonZeroU16;
use std::ops::{Add, AddAssign, Mul, Neg, Sub, SubAssign};
use std::str::FromStr;

use crate::dps::{HandWeapon, OffenseProfile, WeaponClass};
use crate::stats::{SetBonusSig, Stats};

pub(crate) const BASE_MAX_RES: i32 = 75;
pub(crate) const HARD_MAX_RES: i32 = 95;
pub(crate) const HARD_MAX_PDR_PCT: i32 = 50;
pub(crate) const HARD_MAX_FIRE_ABS_PCT: i32 = 40;

pub(crate) const SORCERESS_FCR_BPS: &[i32] = &[0, 9, 20, 37, 63, 105, 200];
pub(crate) const SORCERESS_FHR_BPS: &[i32] = &[0, 5, 9, 14, 20, 30, 42, 60, 86, 142, 280];
pub(crate) const SORCERESS_FHR_FRAMES: &[i32] = &[15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5];
pub(crate) const SORCERESS_FBR_BPS: &[i32] = &[0, 7, 15, 27, 48, 86, 200];
pub(crate) const SORCERESS_FBR_FRAMES: &[i32] = &[9, 8, 7, 6, 5, 4, 3];
pub(crate) const PALADIN_FCR_BPS: &[i32] = &[0, 9, 18, 30, 48, 75, 125];
pub(crate) const PALADIN_FHR_BPS: &[i32] = &[0, 7, 15, 27, 48, 86, 200];
pub(crate) const PALADIN_FHR_FRAMES: &[i32] = &[9, 8, 7, 6, 5, 4, 3];
pub(crate) const PALADIN_FBR_BPS: &[i32] = &[0, 13, 32, 86, 600];
pub(crate) const PALADIN_FBR_FRAMES: &[i32] = &[5, 4, 3, 2, 1];
pub(crate) const PALADIN_HS_FBR_BPS: &[i32] = &[0, 86];
pub(crate) const PALADIN_HS_FBR_FRAMES: &[i32] = &[2, 1];
pub(crate) const ACT2_MERC_FCR_BPS: &[i32] = &[0];
pub(crate) const ACT2_MERC_FHR_BPS: &[i32] = &[0, 5, 9, 14, 20, 30, 42, 60, 86, 142, 280];
pub(crate) const ACT2_MERC_FHR_FRAMES_TABLE: &[i32] = &[15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5];
pub(crate) const ACT5_MERC_FHR_BPS: &[i32] = &[0, 7, 15, 27, 48, 86, 200];
pub(crate) const ACT5_MERC_FHR_FRAMES_TABLE: &[i32] = &[9, 8, 7, 6, 5, 4, 3];

/// Bitmask constants and helpers for "Aura When Equipped" item stats (e.g. Insight, Infinity, Cure).
pub mod merc_aura {
    pub const MEDITATION: u32 = 1 << 0;
    pub const CONVICTION: u32 = 1 << 1;
    pub const CLEANSING: u32 = 1 << 2;
    pub const CONCENTRATION: u32 = 1 << 3;
    pub const FANATICISM: u32 = 1 << 4;
    pub const MIGHT: u32 = 1 << 5;
    pub const HOLY_FREEZE: u32 = 1 << 6;
    pub const DEFIANCE: u32 = 1 << 7;
    pub const PRAYER: u32 = 1 << 8;
    pub const BLESSED_AIM: u32 = 1 << 9;
    pub const THORNS: u32 = 1 << 10;
    pub const VIGOR: u32 = 1 << 11;
    pub const SANCTUARY: u32 = 1 << 12;
    pub const HOLY_FIRE: u32 = 1 << 13;
    pub const HOLY_SHOCK: u32 = 1 << 14;

    pub const ALL_NAMES: &[&str] = &[
        "meditation",
        "conviction",
        "cleansing",
        "concentration",
        "fanaticism",
        "might",
        "holy-freeze",
        "defiance",
        "prayer",
        "blessed-aim",
        "thorns",
        "vigor",
        "sanctuary",
        "holy-fire",
        "holy-shock",
    ];

    /// Map a D2R `skills.txt` skill ID to its bitmask flag, or `0` if unrecognized.
    #[must_use]
    pub const fn from_skill_id(skill_id: u16) -> u32 {
        match skill_id {
            120 => MEDITATION,
            123 => CONVICTION,
            109 => CLEANSING,
            113 => CONCENTRATION,
            122 => FANATICISM,
            98 => MIGHT,
            114 => HOLY_FREEZE,
            104 => DEFIANCE,
            99 => PRAYER,
            108 => BLESSED_AIM,
            103 => THORNS,
            115 => VIGOR,
            119 => SANCTUARY,
            102 => HOLY_FIRE,
            118 => HOLY_SHOCK,
            _ => 0,
        }
    }

    /// Parse a user-facing aura name or common runeword alias into its bitmask flag.
    #[must_use]
    pub fn parse_name(raw: &str) -> Option<u32> {
        let norm = raw.trim().to_ascii_lowercase().replace(['_', ' '], "-");
        match norm.as_str() {
            "meditation" | "med" | "insight" => Some(MEDITATION),
            "conviction" | "conv" | "infinity" => Some(CONVICTION),
            "cleansing" | "cleanse" | "cure" => Some(CLEANSING),
            "concentration" | "conc" | "pride" => Some(CONCENTRATION),
            "fanaticism" | "fana" | "fanat" | "faith" | "hustle" => Some(FANATICISM),
            "might" | "last-wish" => Some(MIGHT),
            "holy-freeze" | "hf" | "doom" => Some(HOLY_FREEZE),
            "defiance" | "exile" => Some(DEFIANCE),
            "prayer" => Some(PRAYER),
            "blessed-aim" | "ba" => Some(BLESSED_AIM),
            "thorns" | "bramble" | "edge" => Some(THORNS),
            "vigor" | "harmony" => Some(VIGOR),
            "sanctuary" | "lawbringer" | "azurewrath" => Some(SANCTUARY),
            "holy-fire" | "dragon" | "hoj" | "hand-of-justice" => Some(HOLY_FIRE),
            "holy-shock" | "dream" => Some(HOLY_SHOCK),
            _ => None,
        }
    }

    /// Format all set aura bits in `mask` as human-readable names.
    #[must_use]
    pub fn format_mask(mask: u32) -> Vec<&'static str> {
        const TABLE: [(u32, &str); 15] = [
            (MEDITATION, "Meditation"),
            (CONVICTION, "Conviction"),
            (CLEANSING, "Cleansing"),
            (CONCENTRATION, "Concentration"),
            (FANATICISM, "Fanaticism"),
            (MIGHT, "Might"),
            (HOLY_FREEZE, "Holy Freeze"),
            (DEFIANCE, "Defiance"),
            (PRAYER, "Prayer"),
            (BLESSED_AIM, "Blessed Aim"),
            (THORNS, "Thorns"),
            (VIGOR, "Vigor"),
            (SANCTUARY, "Sanctuary"),
            (HOLY_FIRE, "Holy Fire"),
            (HOLY_SHOCK, "Holy Shock"),
        ];
        TABLE
            .iter()
            .filter_map(|&(bit, name)| ((mask & bit) != 0).then_some(name))
            .collect()
    }
}

/// Bitmask constants and helpers for boolean gear trait requirements (e.g. RIP, Teleport, PMH).
pub mod gear_flag {
    pub const RIP: u32 = 1 << 0;
    pub const TELEPORT: u32 = 1 << 1;
    pub const PMH: u32 = 1 << 2;

    pub const ALL_NAMES: &[&str] = &["rip", "teleport", "pmh"];

    /// Parse a user-facing gear flag name or alias into its bitmask flag.
    #[must_use]
    pub fn parse_name(raw: &str) -> Option<u32> {
        let norm = raw.trim().to_ascii_lowercase().replace(['_', ' '], "-");
        match norm.as_str() {
            "rip" | "rest-in-peace" => Some(RIP),
            "teleport" | "tele" | "enigma" => Some(TELEPORT),
            "pmh" | "prevent-monster-heal" => Some(PMH),
            _ => None,
        }
    }

    /// Parse one or more comma- or `+`-separated gear flag names into a bitmask.
    pub fn parse_list(raw_list: &[String]) -> Result<u32, String> {
        let mut mask = 0u32;
        for entry in raw_list {
            let mut saw_token = false;
            for token in entry.split([',', '+']) {
                let trimmed = token.trim();
                if trimmed.is_empty() {
                    continue;
                }
                saw_token = true;
                let Some(bit) = parse_name(trimmed) else {
                    let valid = if ALL_NAMES.is_empty() {
                        "(none configured)".to_owned()
                    } else {
                        ALL_NAMES.join(", ")
                    };
                    return Err(format!(
                        "Unknown gear flag '{trimmed}'. Valid flags: {valid}"
                    ));
                };
                mask |= bit;
            }
            if !saw_token {
                return Err(format!(
                    "Empty gear flag value '{entry}'. Valid flags: {}",
                    ALL_NAMES.join(", ")
                ));
            }
        }
        Ok(mask)
    }

    /// Format all set gear flag bits in `mask` as human-readable names.
    #[must_use]
    pub fn format_mask(mask: u32) -> Vec<&'static str> {
        const TABLE: [(u32, &str); 3] = [(RIP, "RIP"), (TELEPORT, "Teleport"), (PMH, "PMH")];
        TABLE
            .iter()
            .filter_map(|&(bit, name)| ((mask & bit) != 0).then_some(name))
            .collect()
    }
}

/// Error returned when parsing an engine enum from a string or numeric identifier fails.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseEnumError {
    pub what: &'static str,
    pub value: String,
    pub expected: &'static [&'static str],
}

impl ParseEnumError {
    #[must_use]
    pub fn new(
        what: &'static str,
        value: impl Into<String>,
        expected: &'static [&'static str],
    ) -> Self {
        Self {
            what,
            value: value.into(),
            expected,
        }
    }
}

impl fmt::Display for ParseEnumError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid {} '{}'; expected ", self.what, self.value)?;
        match self.expected {
            [] => f.write_str("a valid value"),
            [only] => write!(f, "'{only}'"),
            [first, second] => write!(f, "'{first}' or '{second}'"),
            [init @ .., last] => {
                for item in init {
                    write!(f, "'{item}', ")?;
                }
                write!(f, "or '{last}'")
            }
        }
    }
}

impl std::error::Error for ParseEnumError {}

#[cfg(feature = "serde")]
macro_rules! impl_deserialize_from_str {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl<'de> serde::Deserialize<'de> for $ty {
                fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
                where
                    D: serde::Deserializer<'de>,
                {
                    let s = String::deserialize(deserializer)?;
                    s.parse().map_err(serde::de::Error::custom)
                }
            }
        )+
    };
}

#[cfg(feature = "serde")]
impl_deserialize_from_str!(Slot, CharClass, TargetType, SearchMode, OffenseProfile);

/// Errors returned by engine search, scoring, and evaluation entry points.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineError {
    Parse(ParseEnumError),
    OffenseNotForClass {
        offense: OffenseProfile,
        class: CharClass,
    },
    InvalidConstraint {
        field: &'static str,
        value: i32,
        min: i32,
        max: i32,
    },
    Interrupted,
}

impl From<ParseEnumError> for EngineError {
    fn from(err: ParseEnumError) -> Self {
        Self::Parse(err)
    }
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(err) => err.fmt(f),
            Self::OffenseNotForClass { offense, class } => write!(
                f,
                "offense profile '{offense}' is not supported for {class}; expected 'caster'"
            ),
            Self::InvalidConstraint {
                field,
                value,
                min,
                max,
            } => write!(
                f,
                "invalid constraint '{field}' = {value}; expected value in {min}..={max}"
            ),
            Self::Interrupted => f.write_str("search interrupted"),
        }
    }
}

impl std::error::Error for EngineError {}

/// Fixed-point value stored at 2x scale (units of `0.5`).
///
/// Prevents accidentally mixing doubled damage/DPS values with raw `i32` stats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(transparent)]
pub struct Half(i32);

impl Half {
    pub const ZERO: Self = Self(0);

    /// Construct from an already-doubled raw `i32` (representing `raw / 2.0`).
    #[must_use]
    pub const fn from_raw(raw: i32) -> Self {
        Self(raw)
    }

    /// Construct from a whole integer `n` (representing `n`, stored as `2 * n`).
    #[must_use]
    pub const fn from_whole(n: i32) -> Self {
        Self(n * 2)
    }

    /// Return the underlying doubled `i32`.
    #[must_use]
    pub const fn raw(self) -> i32 {
        self.0
    }

    /// Convert to `f64` (`self.0 as f64 * 0.5`).
    #[must_use]
    pub fn to_f64(self) -> f64 {
        f64::from(self.0) * 0.5
    }

    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.0 == 0
    }

    #[must_use]
    pub const fn is_positive(self) -> bool {
        self.0 > 0
    }

    #[must_use]
    pub const fn max_zero(self) -> Self {
        if self.0 > 0 { self } else { Self::ZERO }
    }
}

impl Add for Half {
    type Output = Self;

    #[inline]
    fn add(self, rhs: Self) -> Self {
        Self(self.0 + rhs.0)
    }
}

impl AddAssign for Half {
    #[inline]
    fn add_assign(&mut self, rhs: Self) {
        self.0 += rhs.0;
    }
}

impl Sub for Half {
    type Output = Self;

    #[inline]
    fn sub(self, rhs: Self) -> Self {
        Self(self.0 - rhs.0)
    }
}

impl SubAssign for Half {
    #[inline]
    fn sub_assign(&mut self, rhs: Self) {
        self.0 -= rhs.0;
    }
}

impl Neg for Half {
    type Output = Self;

    #[inline]
    fn neg(self) -> Self {
        Self(-self.0)
    }
}

impl Mul<i32> for Half {
    type Output = Self;

    #[inline]
    fn mul(self, rhs: i32) -> Self {
        Self(self.0 * rhs)
    }
}

impl Mul<Half> for i32 {
    type Output = Half;

    #[inline]
    fn mul(self, rhs: Half) -> Half {
        Half(self * rhs.0)
    }
}

impl Sum for Half {
    fn sum<I: Iterator<Item = Self>>(iter: I) -> Self {
        Self(iter.map(|h| h.0).sum())
    }
}

impl<'a> Sum<&'a Self> for Half {
    fn sum<I: Iterator<Item = &'a Self>>(iter: I) -> Self {
        Self(iter.map(|h| h.0).sum())
    }
}

impl fmt::Display for Half {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 % 2 == 0 {
            write!(f, "{}", self.0 / 2)
        } else {
            write!(f, "{:.1}", self.to_f64())
        }
    }
}

/// Non-zero identifier grouping items belonging to the same Diablo II set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SetId(NonZeroU16);

impl SetId {
    pub const ONE: Self = Self(NonZeroU16::MIN);

    #[must_use]
    pub const fn new(id: u16) -> Option<Self> {
        match NonZeroU16::new(id) {
            Some(nz) => Some(Self(nz)),
            None => None,
        }
    }

    #[must_use]
    pub const fn get(self) -> u16 {
        self.0.get()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Slot {
    #[default]
    Helm,
    Amulet,
    Armor,
    Weapon,
    Weapon2h,
    Shield,
    Gloves,
    Ring,
    Belt,
    Boots,
}

impl Slot {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Helm => "helm",
            Self::Amulet => "amulet",
            Self::Armor => "armor",
            Self::Weapon => "weapon",
            Self::Weapon2h => "weapon2h",
            Self::Shield => "shield",
            Self::Gloves => "gloves",
            Self::Ring => "ring",
            Self::Belt => "belt",
            Self::Boots => "boots",
        }
    }

    pub const ALL_NAMES: &'static [&'static str] = &[
        "helm", "amulet", "armor", "weapon", "weapon2h", "shield", "gloves", "ring", "belt",
        "boots",
    ];

    #[must_use]
    pub const fn is_weapon(self) -> bool {
        matches!(self, Self::Weapon | Self::Weapon2h)
    }

    #[must_use]
    pub const fn is_hand(self) -> bool {
        matches!(self, Self::Weapon | Self::Weapon2h | Self::Shield)
    }
}

impl FromStr for Slot {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "helm" => Ok(Self::Helm),
            "amulet" => Ok(Self::Amulet),
            "armor" => Ok(Self::Armor),
            "weapon" => Ok(Self::Weapon),
            "weapon2h" => Ok(Self::Weapon2h),
            "shield" => Ok(Self::Shield),
            "gloves" => Ok(Self::Gloves),
            "ring" => Ok(Self::Ring),
            "belt" => Ok(Self::Belt),
            "boots" => Ok(Self::Boots),
            other => Err(ParseEnumError::new(
                "equipment slot",
                other,
                Self::ALL_NAMES,
            )),
        }
    }
}

impl fmt::Display for Slot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.as_str())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CharClass {
    #[default]
    Sorceress,
    Paladin,
    Act2Merc,
    Act5FrenzyMerc,
    Act5TwoHandMerc,
}

impl CharClass {
    pub const SORCERESS_ID: u8 = 1;
    pub const PALADIN_ID: u8 = 3;
    pub const ACT2_MERC_ID: u8 = 100;
    pub const ACT5_FRENZY_MERC_ID: u8 = 101;
    pub const ACT5_TWOHAND_MERC_ID: u8 = 102;
    pub const ALL_NAMES: &'static [&'static str] = &[
        "sorceress",
        "paladin",
        "act2-merc",
        "act5-frenzy-merc",
        "act5-2h-merc",
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sorceress => "Sorceress",
            Self::Paladin => "Paladin",
            Self::Act2Merc => "Act 2 Mercenary",
            Self::Act5FrenzyMerc => "Act 5 Frenzy Mercenary",
            Self::Act5TwoHandMerc => "Act 5 2H Mercenary",
        }
    }

    #[must_use]
    pub const fn id(self) -> u8 {
        match self {
            Self::Sorceress => Self::SORCERESS_ID,
            Self::Paladin => Self::PALADIN_ID,
            Self::Act2Merc => Self::ACT2_MERC_ID,
            Self::Act5FrenzyMerc => Self::ACT5_FRENZY_MERC_ID,
            Self::Act5TwoHandMerc => Self::ACT5_TWOHAND_MERC_ID,
        }
    }

    /// True if this class represents a mercenary rather than a playable character.
    #[must_use]
    pub const fn is_merc(self) -> bool {
        matches!(
            self,
            Self::Act2Merc | Self::Act5FrenzyMerc | Self::Act5TwoHandMerc
        )
    }

    /// True if this class dual-wields two one-handed weapons (e.g. Act 5 Frenzy merc).
    #[must_use]
    pub const fn is_dual_wield(self) -> bool {
        matches!(self, Self::Act5FrenzyMerc)
    }

    /// Native mercenary passive regeneration rate as a fraction of max life per second.
    ///
    /// D2R Act 5 Barbarian mercenaries regenerate 100% HP in 16.4s vs 41s for Act 2 (2.5x faster).
    /// Returns the excess over Act 2's baseline for Act 5 mercs so Act 2 baseline scores stay unchanged.
    #[must_use]
    pub const fn extra_native_regen_per_sec(self) -> f64 {
        match self {
            Self::Act5FrenzyMerc | Self::Act5TwoHandMerc => (1.0 / 16.4) - (1.0 / 41.0),
            _ => 0.0,
        }
    }

    pub(crate) fn life_per_vit(self, vit: i32) -> i32 {
        match self {
            Self::Sorceress => vit * 2,
            Self::Paladin => vit * 3,
            Self::Act2Merc | Self::Act5FrenzyMerc | Self::Act5TwoHandMerc => 0,
        }
    }

    pub(crate) fn mana_per_ene(self, ene: i32) -> i32 {
        match self {
            Self::Sorceress => ene * 2,
            Self::Paladin => (ene * 3) / 2,
            Self::Act2Merc | Self::Act5FrenzyMerc | Self::Act5TwoHandMerc => 0,
        }
    }

    pub(crate) fn base_ar_from_dex(self, dex: i32) -> i32 {
        match self {
            Self::Sorceress => (5 * dex - 50).max(0),
            Self::Paladin => (5 * dex - 15).max(0),
            Self::Act2Merc | Self::Act5FrenzyMerc | Self::Act5TwoHandMerc => (5 * dex).max(0),
        }
    }

    pub(crate) fn fcr_bps(self) -> &'static [i32] {
        match self {
            Self::Sorceress => SORCERESS_FCR_BPS,
            Self::Paladin => PALADIN_FCR_BPS,
            Self::Act2Merc | Self::Act5FrenzyMerc | Self::Act5TwoHandMerc => ACT2_MERC_FCR_BPS,
        }
    }

    pub(crate) fn fhr_bps(self) -> &'static [i32] {
        match self {
            Self::Sorceress => SORCERESS_FHR_BPS,
            Self::Paladin => PALADIN_FHR_BPS,
            Self::Act2Merc => ACT2_MERC_FHR_BPS,
            Self::Act5FrenzyMerc | Self::Act5TwoHandMerc => ACT5_MERC_FHR_BPS,
        }
    }

    pub(crate) fn fhr_frames_table(self) -> &'static [i32] {
        match self {
            Self::Sorceress => SORCERESS_FHR_FRAMES,
            Self::Paladin => PALADIN_FHR_FRAMES,
            Self::Act2Merc => ACT2_MERC_FHR_FRAMES_TABLE,
            Self::Act5FrenzyMerc | Self::Act5TwoHandMerc => ACT5_MERC_FHR_FRAMES_TABLE,
        }
    }

    /// Return `(fhr_bp, fhr_frames)` for this class at sheet `fhr`.
    #[must_use]
    pub fn fhr_bp_and_frames(self, fhr: i32) -> (i32, i32) {
        let bps = self.fhr_bps();
        let frames = self.fhr_frames_table();
        let mut best = (bps[0], frames[0]);
        for (&bp, &fr) in bps.iter().zip(frames.iter()) {
            if fhr >= bp {
                best = (bp, fr);
            }
        }
        best
    }

    pub(crate) fn class_block_bonus(self) -> i32 {
        match self {
            Self::Sorceress => 20,
            Self::Paladin => 30,
            Self::Act2Merc | Self::Act5FrenzyMerc | Self::Act5TwoHandMerc => 0,
        }
    }

    pub(crate) fn fbr_bp_and_frames(self, fbr: i32, holy_shield_active: bool) -> (i32, i32) {
        let (bps, frames) = match self {
            Self::Sorceress => (SORCERESS_FBR_BPS, SORCERESS_FBR_FRAMES),
            Self::Paladin if holy_shield_active => (PALADIN_HS_FBR_BPS, PALADIN_HS_FBR_FRAMES),
            Self::Paladin => (PALADIN_FBR_BPS, PALADIN_FBR_FRAMES),
            Self::Act2Merc | Self::Act5FrenzyMerc | Self::Act5TwoHandMerc => return (0, 0),
        };
        let mut best = (bps[0], frames[0]);
        for (&bp, &fr) in bps.iter().zip(frames.iter()) {
            if fbr >= bp {
                best = (bp, fr);
            }
        }
        best
    }

    pub(crate) fn has_blizzard_calc(self) -> bool {
        matches!(self, Self::Sorceress)
    }

    pub(crate) fn forces_cold_sunder(self) -> bool {
        matches!(self, Self::Sorceress)
    }

    pub(crate) fn excludes_light_skill_charms(self) -> bool {
        matches!(self, Self::Sorceress)
    }
}

impl TryFrom<u8> for CharClass {
    type Error = ParseEnumError;

    fn try_from(id: u8) -> Result<Self, Self::Error> {
        match id {
            Self::SORCERESS_ID => Ok(Self::Sorceress),
            Self::PALADIN_ID => Ok(Self::Paladin),
            Self::ACT2_MERC_ID => Ok(Self::Act2Merc),
            Self::ACT5_FRENZY_MERC_ID => Ok(Self::Act5FrenzyMerc),
            Self::ACT5_TWOHAND_MERC_ID => Ok(Self::Act5TwoHandMerc),
            _ => Err(ParseEnumError::new(
                "char_class",
                id.to_string(),
                &[
                    "1 (Sorceress)",
                    "3 (Paladin)",
                    "100 (Act 2 Mercenary)",
                    "101 (Act 5 Frenzy Mercenary)",
                    "102 (Act 5 2H Mercenary)",
                ],
            )),
        }
    }
}

impl FromStr for CharClass {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let trimmed = s.trim();
        if trimmed.eq_ignore_ascii_case("sorceress") {
            Ok(Self::Sorceress)
        } else if trimmed.eq_ignore_ascii_case("paladin") {
            Ok(Self::Paladin)
        } else if trimmed.eq_ignore_ascii_case("act2-merc")
            || trimmed.eq_ignore_ascii_case("merc-act2")
            || trimmed.eq_ignore_ascii_case("merc")
        {
            Ok(Self::Act2Merc)
        } else if trimmed.eq_ignore_ascii_case("act5-frenzy-merc")
            || trimmed.eq_ignore_ascii_case("act5-frenzy")
            || trimmed.eq_ignore_ascii_case("act5-merc")
        {
            Ok(Self::Act5FrenzyMerc)
        } else if trimmed.eq_ignore_ascii_case("act5-2h-merc")
            || trimmed.eq_ignore_ascii_case("act5-2h")
        {
            Ok(Self::Act5TwoHandMerc)
        } else {
            Err(ParseEnumError::new("char_class", trimmed, Self::ALL_NAMES))
        }
    }
}

impl fmt::Display for CharClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TargetType {
    Trash,
    #[default]
    Champion,
    Boss,
}

impl TargetType {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Trash => "trash",
            Self::Champion => "champion",
            Self::Boss => "boss",
        }
    }

    pub const ALL_NAMES: &'static [&'static str] = &["trash", "champion", "boss"];

    pub(crate) fn allows_itd(self) -> bool {
        matches!(self, Self::Trash)
    }

    pub(crate) fn gear_target_def_reduction(self, target_def_pct: i32) -> i32 {
        let clamped = target_def_pct.clamp(0, 100);
        if matches!(self, Self::Trash) {
            clamped
        } else {
            clamped / 2
        }
    }

    /// Maximum effective Slows Target % against this target class:
    /// 90% on regular monsters (`Trash`), 50% on Champions, Uniques, and Bosses.
    #[must_use]
    pub const fn slow_target_cap(self) -> i32 {
        match self {
            Self::Trash => 90,
            Self::Champion | Self::Boss => 50,
        }
    }

    /// Average effective attack-rate slow % across `targets` combining AoE aura slow
    /// (e.g. Holy Freeze) with on-hit `Slows Target %` (capped by target class),
    /// subject to D2R's 15% attack-rate floor (85% max total slow).
    #[must_use]
    pub fn effective_attack_slow_pct(
        self,
        slow_target_pct: i32,
        aura_slow_pct: i32,
        targets: i32,
    ) -> f64 {
        const MAX_TOTAL_ATTACK_SLOW: i32 = 85;
        let gear_slow = slow_target_pct.clamp(0, self.slow_target_cap());
        let aura_slow = aura_slow_pct.clamp(0, MAX_TOTAL_ATTACK_SLOW);
        let primary_slow = (aura_slow + gear_slow).min(MAX_TOTAL_ATTACK_SLOW);
        let n = targets.max(1);
        (f64::from(primary_slow) + f64::from(n - 1) * f64::from(aura_slow)) / f64::from(n)
    }
}

impl FromStr for TargetType {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let trimmed = s.trim();
        if trimmed.eq_ignore_ascii_case("trash") {
            Ok(Self::Trash)
        } else if trimmed.eq_ignore_ascii_case("champion") {
            Ok(Self::Champion)
        } else if trimmed.eq_ignore_ascii_case("boss") {
            Ok(Self::Boss)
        } else {
            Err(ParseEnumError::new("target_type", s, Self::ALL_NAMES))
        }
    }
}

impl fmt::Display for TargetType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SearchMode {
    #[default]
    Power,
    Mf,
    MfSpeed,
    MaxRes,
    MaxLife,
    Speed,
    Lk,
    Leveling,
    LevelingRes,
    Survival,
}

impl SearchMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Power => "power",
            Self::Mf => "mf",
            Self::MfSpeed => "mf-speed",
            Self::MaxRes => "max-res",
            Self::MaxLife => "max-life",
            Self::Speed => "speed",
            Self::Lk => "lk",
            Self::Leveling => "leveling",
            Self::LevelingRes => "leveling-res",
            Self::Survival => "survival",
        }
    }

    pub const ALL_NAMES: &'static [&'static str] = &[
        "power",
        "mf",
        "mf-speed",
        "max-res",
        "max-life",
        "speed",
        "lk",
        "leveling",
        "leveling-res",
        "survival",
    ];
}

impl FromStr for SearchMode {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "power" => Ok(Self::Power),
            "mf" => Ok(Self::Mf),
            "mf-speed" => Ok(Self::MfSpeed),
            "max-res" => Ok(Self::MaxRes),
            "max-life" => Ok(Self::MaxLife),
            "speed" => Ok(Self::Speed),
            "lk" => Ok(Self::Lk),
            "leveling" => Ok(Self::Leveling),
            "leveling-res" => Ok(Self::LevelingRes),
            "survival" => Ok(Self::Survival),
            other => Err(ParseEnumError::new("mode", other, Self::ALL_NAMES)),
        }
    }
}

impl fmt::Display for SearchMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Diablo II item quality tier retained on engine specs for display formatting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ItemRarity {
    Low,
    #[default]
    Normal,
    High,
    Magic,
    Set,
    Rare,
    Unique,
    Crafted,
}

/// Equipment item specification evaluated by the optimizer engine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ItemSpec {
    pub name: String,
    pub canonical_name: String,
    pub slot: Slot,
    pub loc: String,
    pub guid: u32,
    pub stats: Stats,
    pub req_str: i32,
    pub req_dex: i32,
    pub rarity: ItemRarity,
    pub is_runeword: bool,
    pub is_ethereal: bool,
    pub set_group: Option<SetId>,
    pub set_item_id: i32,
    pub set_bonuses: Vec<(i32, Stats)>,
    pub global_set_bonuses: Vec<(i32, Stats)>,
    pub wsm: i32,
    pub wclass: Option<WeaponClass>,
    pub wep_phys_2x: Half,
    pub wep_str_pct: i32,
    pub wep_dex_pct: i32,
    pub can_zeal: bool,
    pub splash_fire: bool,
    pub splash_fire_2x: Half,
    pub ctc_teleport: bool,
    pub ctc_overwrites_life_tap: bool,
    pub is_empty: bool,
}

impl ItemSpec {
    #[inline]
    pub(crate) fn stats(&self) -> Stats {
        self.stats
    }

    pub(crate) fn from_stats(
        name: String,
        slot: Slot,
        loc: String,
        stats: Stats,
        req_str: i32,
        req_dex: i32,
    ) -> Self {
        Self {
            name,
            slot,
            loc,
            stats,
            req_str,
            req_dex,
            ..Default::default()
        }
    }

    pub fn canonical_key(&self) -> &str {
        if self.canonical_name.is_empty() {
            self.name.strip_suffix(" (eth)").unwrap_or(&self.name)
        } else {
            &self.canonical_name
        }
    }

    pub fn total_skills(&self) -> i32 {
        self.stats.all_skills + self.stats.class_skills
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.is_empty || self.name == "(empty)"
    }

    /// Bitmask of item-level exclusion flags used by [`BuildConstraints::allows_item`]
    /// and Pareto pruning buckets (`bit 0 = mf`, `bit 1 = ctc_teleport`,
    /// `bit 2 = ctc_overwrites_life_tap`).
    #[inline]
    #[must_use]
    pub const fn exclusion_flags(&self) -> u8 {
        let mut flags = 0u8;
        if self.stats.mf != 0 {
            flags |= 1 << 0;
        }
        if self.ctc_teleport {
            flags |= 1 << 1;
        }
        if self.ctc_overwrites_life_tap {
            flags |= 1 << 2;
        }
        flags
    }

    pub(crate) fn weapon_class(&self) -> WeaponClass {
        self.wclass.unwrap_or_else(|| {
            if self.slot == Slot::Weapon2h && !self.is_empty() {
                WeaponClass::TwoHandSwing
            } else {
                WeaponClass::OneHandSwing
            }
        })
    }

    pub(crate) fn hand_weapon(&self) -> HandWeapon {
        if self.is_empty() {
            return HandWeapon::empty();
        }
        let wclass = self.weapon_class();
        let can_zeal = self.can_zeal
            || (!wclass.is_ranged()
                && self.wep_phys_2x.is_zero()
                && self.wep_str_pct == 0
                && self.wep_dex_pct == 0);
        HandWeapon {
            wclass,
            wsm: self.wsm,
            phys_2x: self.wep_phys_2x,
            str_pct: self.wep_str_pct,
            dex_pct: self.wep_dex_pct,
            can_zeal,
            splash_fire: self.splash_fire,
            splash_fire_2x: self.splash_fire_2x,
        }
    }

    pub(crate) fn is_weapon_or_shield(&self) -> bool {
        self.slot.is_hand()
    }

    pub(crate) fn empty(slot: Slot) -> Self {
        Self {
            name: "(empty)".to_string(),
            slot,
            is_empty: true,
            ..Default::default()
        }
    }

    pub(crate) fn active_set_bonus_stats(&self, piece_count: i32) -> Stats {
        self.set_bonuses
            .iter()
            .filter(|(req, _)| piece_count >= *req)
            .fold(Stats::default(), |acc, &(_, b)| acc.add(b))
    }

    pub(crate) fn active_global_set_bonus_stats(&self, piece_count: i32) -> Stats {
        self.global_set_bonuses
            .iter()
            .filter(|(req, _)| piece_count >= *req)
            .fold(Stats::default(), |acc, &(_, b)| acc.add(b))
    }

    pub(crate) fn max_possible_set_bonus_stats(&self) -> Stats {
        self.set_bonuses
            .iter()
            .fold(Stats::default(), |acc, &(_, b)| {
                acc.add(b.max_each(Stats::default()))
            })
    }

    pub(crate) fn max_possible_global_set_bonus_stats(&self) -> Stats {
        self.global_set_bonuses
            .iter()
            .fold(Stats::default(), |acc, &(_, b)| {
                acc.add(b.max_each(Stats::default()))
            })
    }

    pub(crate) fn max_total_stats(&self) -> Stats {
        if self.set_group.is_none() {
            self.stats()
        } else {
            self.stats().add(self.max_possible_set_bonus_stats())
        }
    }

    pub(crate) fn set_bonus_sig(&self) -> SetBonusSig {
        let mut sig: SetBonusSig = self.set_bonuses.clone();
        sig.extend(self.global_set_bonuses.iter().map(|&(req, b)| (-req, b)));
        sig
    }
}

macro_rules! with_charm_direct_stats {
    ($mac:ident) => {
        $mac!(
            fhr: i32,
            fr: i32,
            lr: i32,
            cr: i32,
            pr: i32,
            mf: i32,
            life: i32,
            mana: i32,
            frw: i32,
            str_bonus: i32,
            dex_bonus: i32,
            all_skills: i32,
            vit: i32,
            ene: i32,
            ar: i32,
            flat_phys_2x: Half,
            flat_fire_2x: Half,
            flat_elem_2x: Half,
            psn_dps_2x: Half,
        );
    };
}

pub(crate) use with_charm_direct_stats;

macro_rules! define_charm_spec {
    ($( $field:ident : $ty:ty ),* $(,)?) => {
        /// Charm specification passed between Python (`d2savior`) and Rust.
        #[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
        pub struct CharmSpec {
            pub name: String,
            pub size: i32,
            pub loc: String,
            pub guid: u32,
            $( pub $field: $ty, )*
            pub light_skills: i32,
            pub skills: i32,
            pub action_skills: i32,
            pub aura_skills: i32,
            pub unique_id: Option<i32>,
            pub cold_sunder: bool,
            pub rarity: ItemRarity,
        }

        impl CharmSpec {
            pub(crate) fn general_skills(&self) -> i32 {
                self.all_skills + self.skills
            }

            pub(crate) fn skills_total(&self) -> i32 {
                self.general_skills() + self.action_skills + self.aura_skills
            }

            pub(crate) fn to_stats(&self) -> Stats {
                Stats {
                    $( $field: self.$field, )*
                    class_skills: self.skills,
                    action_skill_bonus: self.action_skills,
                    aura_skill_bonus: self.aura_skills,
                    def_skill: self.action_skills,
                    cold_sunder: i32::from(self.cold_sunder),
                    ..Default::default()
                }
            }
        }

    };
}

with_charm_direct_stats!(define_charm_spec);

/// Character baseline stats and passive modifiers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CharacterStats {
    pub char_class: CharClass,
    pub char_level: i32,
    pub base_life: i32,
    pub base_mana: i32,
    pub base_str: i32,
    pub base_dex: i32,
    pub base_ar: i32,
    pub base_defense: i32,
    pub base_phys_2x: Half,
    pub base_hell_res: i32,
    /// Incoming enemy aura elemental resist penalty (e.g. -125 for Conviction Lv20).
    /// Applies to Fire, Lightning, and Cold resistances only (never Poison).
    pub enemy_ele_res_penalty: i32,
    /// Incoming enemy aura `skill_armor_percent` modifier (e.g. -90 for Conviction Lv20).
    /// Stacks additively with Holy Shield / Cold Armor skill defense bonuses.
    pub enemy_def_pct: i32,
    pub base_max_fr: i32,
    pub base_max_lr: i32,
    pub base_max_cr: i32,
    pub base_max_pr: i32,
    /// Baseline Physical Damage Reduction % from active pre-buffs (e.g. +15 from Fade Lv15).
    pub base_pdr_pct: i32,
    pub bo_base_bonus: i32,
    pub use_bo: bool,
    /// Total allocatable stat points for respec mode (`< 0` disables respec allocation).
    pub respec_stat_budget: i32,
    pub start_str: i32,
    pub start_dex: i32,
    pub start_vit: i32,
    pub start_ene: i32,
    pub zero_vit_life: i32,
}

/// Computed Strength/Dexterity investment and remaining stat budget for respec mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RespecStatBudget {
    pub inv_str: i32,
    pub inv_dex: i32,
    /// `respec_stat_budget - inv_str - inv_dex` (negative when over budget).
    pub remaining: i32,
}

impl RespecStatBudget {
    #[inline]
    pub(crate) fn feasible(self) -> bool {
        self.remaining >= 0
    }

    #[inline]
    pub(crate) fn inv_vit(self) -> i32 {
        self.remaining.max(0)
    }

    #[inline]
    pub(crate) fn over_budget(self) -> i32 {
        (-self.remaining).max(0)
    }
}

impl CharacterStats {
    #[inline]
    pub(crate) fn base_ele_res(&self) -> i32 {
        self.base_hell_res + self.enemy_ele_res_penalty
    }

    #[inline]
    pub(crate) fn is_respec(&self) -> bool {
        self.respec_stat_budget >= 0
    }

    /// Compute required Str/Dex investments and remaining stat budget for respec mode,
    /// given total available Str/Dex (including `start_str`/`start_dex`) and target requirements.
    #[inline]
    pub(crate) fn respec_budget(
        &self,
        avail_str: i32,
        avail_dex: i32,
        req_str: i32,
        req_dex: i32,
    ) -> RespecStatBudget {
        let inv_str = (req_str - avail_str).max(0);
        let inv_dex = (req_dex - avail_dex).max(0);
        let remaining = self.respec_stat_budget - inv_str - inv_dex;
        RespecStatBudget {
            inv_str,
            inv_dex,
            remaining,
        }
    }

    /// Base life in respec mode given `inv_vit` points invested into Vitality.
    #[inline]
    pub(crate) fn respec_base_life(&self, inv_vit: i32) -> i32 {
        self.zero_vit_life + self.char_class.life_per_vit(inv_vit)
    }

    /// Effective base life: `respec_base_life(max_inv_vit.max(0))` in respec mode,
    /// or `self.base_life` when respec is disabled.
    #[inline]
    pub(crate) fn eff_base_life(&self, max_inv_vit: i32) -> i32 {
        if self.is_respec() {
            self.respec_base_life(max_inv_vit.max(0))
        } else {
            self.base_life
        }
    }

    #[inline]
    pub(crate) fn eff_init_str(&self) -> i32 {
        if self.is_respec() {
            self.start_str
        } else {
            self.base_str
        }
    }

    #[inline]
    pub(crate) fn eff_init_dex(&self) -> i32 {
        if self.is_respec() {
            self.start_dex
        } else {
            self.base_dex
        }
    }

    /// Initial accumulator `Stats` populated with character baseline resistances, PDR, and Str/Dex.
    #[inline]
    pub(crate) fn init_acc(&self) -> Stats {
        Stats {
            fr: self.base_ele_res(),
            lr: self.base_ele_res(),
            cr: self.base_ele_res(),
            pr: self.base_hell_res,
            pdr_pct: self.base_pdr_pct,
            str_bonus: self.eff_init_str(),
            dex_bonus: self.eff_init_dex(),
            ..Default::default()
        }
    }

    /// Convert raw gear `Stats` into leaf `Stats` by adding character baseline modifiers.
    #[inline]
    pub(crate) fn add_baseline(&self, gear: Stats) -> Stats {
        Stats {
            fr: gear.fr + self.base_ele_res(),
            lr: gear.lr + self.base_ele_res(),
            cr: gear.cr + self.base_ele_res(),
            pr: gear.pr + self.base_hell_res,
            pdr_pct: gear.pdr_pct + self.base_pdr_pct,
            str_bonus: gear.str_bonus + self.eff_init_str(),
            dex_bonus: gear.dex_bonus + self.eff_init_dex(),
            ..gear
        }
    }

    /// Recover raw gear `Stats` from leaf `Stats` by subtracting character baseline modifiers.
    #[inline]
    pub(crate) fn sub_baseline(&self, leaf: Stats) -> Stats {
        Stats {
            fr: leaf.fr - self.base_ele_res(),
            lr: leaf.lr - self.base_ele_res(),
            cr: leaf.cr - self.base_ele_res(),
            pr: leaf.pr - self.base_hell_res,
            pdr_pct: leaf.pdr_pct - self.base_pdr_pct,
            str_bonus: leaf.str_bonus - self.eff_init_str(),
            dex_bonus: leaf.dex_bonus - self.eff_init_dex(),
            ..leaf
        }
    }
}

impl Default for CharacterStats {
    fn default() -> Self {
        Self {
            char_class: CharClass::Sorceress,
            char_level: 1,
            base_life: 0,
            base_mana: 0,
            base_str: 0,
            base_dex: 0,
            base_ar: 0,
            base_defense: 0,
            base_phys_2x: Half::ZERO,
            base_hell_res: -100,
            enemy_ele_res_penalty: 0,
            enemy_def_pct: 0,
            base_max_fr: 0,
            base_max_lr: 0,
            base_max_cr: 0,
            base_max_pr: 0,
            base_pdr_pct: 0,
            bo_base_bonus: 4,
            use_bo: true,
            respec_stat_budget: -1,
            start_str: 0,
            start_dex: 0,
            start_vit: 0,
            start_ene: 0,
            zero_vit_life: 0,
        }
    }
}

/// Boss combat profile used by [`crate::objective::uber_effective_dps`] to select elemental
/// damage weights and boss-specific burst mechanics (e.g. Uber Mephisto's PrimeBolt).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UberBossProfile {
    /// Infer from `enemy_def_pct < 0` (Mephisto), `!ignore_pr && min_pr >= 75` (Lilith),
    /// or generic non-Conviction Uber weights.
    #[default]
    Auto,
    /// Uber Mephisto: PrimeBolt + Conviction weights (L 60%, C 25%, F 15%), even when
    /// self-Conviction (>= Lv21) cancels his aura (`enemy_def_pct == 0`).
    Mephisto,
    /// Uber Lilith (`uberandariel`): physical + poison, no Fire/Light/Cold spell burst.
    Lilith,
    /// Uber Diablo (`uberdiablo`) and Diablo Clone (`diabloclone`): Fire + Lightning (F 55%, L 45%, C 0%).
    Diablo,
    /// Uber Baal (`uberbaal`): Lightning + Cold + Fire (L 40%, C 35%, F 25%).
    Baal,
}

impl UberBossProfile {
    /// Map a `monstats.txt` monster ID to its explicit Uber boss profile.
    #[must_use]
    pub fn from_monster_id(monster_id: Option<&str>) -> Self {
        match monster_id {
            Some("ubermephisto") => Self::Mephisto,
            Some("uberandariel") => Self::Lilith,
            Some("uberdiablo" | "diabloclone") => Self::Diablo,
            Some("uberbaal") => Self::Baal,
            _ => Self::Auto,
        }
    }
}

/// Target monster stats for hit, damage, and survivability calculations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetProfile {
    pub targets: i32,
    pub target_type: TargetType,
    pub target_def: i32,
    pub target_ar: i32,
    pub target_lvl: i32,
    pub target_hp: i32,
    /// Effective leech multiplier % combining difficulty penalty (Normal 100%, NM 50%, Hell 33%)
    /// and monster drain effectiveness (e.g. ~50% -> Hell 17%, NM 25%, Normal 50%).
    pub leech_eff_pct: i32,
    /// Target physical resistance % (e.g. Hell Baal 50%, Diablo 45%, Mephisto 20%, Andariel 66%).
    /// Reduces physical damage and positive values reduce Crushing Blow. Default 0.
    pub target_phys_res: i32,
    /// Target cold resistance % (e.g. Hell Mephisto 75%, Andariel 66%, Diablo/Baal 50%).
    /// Pierced by Cold Mastery when `< 100`. Default 0.
    pub target_cold_res: i32,
    /// Fraction (0..=100%) of target packs that are Cold Immune (`>= 100%` CR, broken to 95% by
    /// Cold Sunder with 1/5 Cold Mastery and 100% gear `-Cold Res`). When `> 0`, caster cold DPS
    /// uses the expected-value mix `(1 - w) * mult_ni + w * mult_ci` (with exact `mult_ci = 0`
    /// without Cold Sunder). Default 0.
    pub cold_immune_pct: i32,
    /// Target lightning resistance % (e.g. Uber Mephisto 110% immune, Uber Diablo/Baal 75%).
    /// Scales Static Field (`>= 100` = immune). Default 0.
    pub target_light_res: i32,
    /// Target chance to block melee/missile attacks % (e.g. Hell Baal 55%, Diablo/Mephisto 50%,
    /// Andariel 40%). Smite bypasses block. Default 0.
    pub target_block_pct: i32,
    /// Damage multiplier % applied to non-CB direct/pulse/DoT damage (e.g. 25% for Hell
    /// hirelings vs Act Bosses, 35% Nightmare, 50% Normal). Crushing Blow is exempt. Default 100.
    pub boss_dmg_mult_pct: i32,
    /// Explicit Uber boss combat profile (default `Auto` falls back to Conviction/PR heuristics).
    pub uber_boss: UberBossProfile,
}

impl Default for TargetProfile {
    fn default() -> Self {
        Self {
            targets: 1,
            target_type: TargetType::Champion,
            target_def: 180,
            target_ar: 0,
            target_lvl: 0,
            target_hp: 0,
            leech_eff_pct: 17,
            target_phys_res: 0,
            target_cold_res: 0,
            cold_immune_pct: 0,
            target_light_res: 0,
            target_block_pct: 0,
            boss_dmg_mult_pct: 100,
            uber_boss: UberBossProfile::Auto,
        }
    }
}

/// Physical monster stats used by `SearchMode::Lk`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LkMonsterStats {
    pub name: String,
    pub min_dmg: i32,
    pub max_dmg: i32,
    pub ar: i32,
    pub mlvl: i32,
    /// Heavy melee pack representative included in the Fanat+ES / Might+Amp EHP threat model.
    pub is_heavy: bool,
}

/// Physical threat profile for `SearchMode::Lk` (Lower Kurast survival optimization).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LkSurvivalProfile {
    /// Normal mlvl 83 Lower Kurast monster pool used for stun probability / expected stun frames.
    pub monsters: Vec<LkMonsterStats>,
    /// Damage multiplier (%) for the Fanaticism + Extra Strong threat scenario.
    pub fanat_es_dmg_mult_pct: i32,
    /// Damage multiplier (%) for the Might + Amplify Damage threat scenario.
    pub might_amp_dmg_mult_pct: i32,
    /// Physical resistance penalty (%) applied by Amplify Damage in the Might + Amp scenario.
    pub might_amp_res_penalty: i32,
}

impl LkSurvivalProfile {
    /// Exact Hell mlvl 83 Lower Kurast monster pool (fallback when game data files are unavailable).
    #[must_use]
    pub fn default_hell_mlvl83() -> Self {
        Self {
            monsters: vec![
                LkMonsterStats {
                    name: "DoomApe".to_owned(),
                    min_dmg: 47,
                    max_dmg: 122,
                    ar: 3998,
                    mlvl: 83,
                    is_heavy: true,
                },
                LkMonsterStats {
                    name: "Hulk".to_owned(),
                    min_dmg: 84,
                    max_dmg: 150,
                    ar: 3498,
                    mlvl: 83,
                    is_heavy: true,
                },
                LkMonsterStats {
                    name: "Zealot".to_owned(),
                    min_dmg: 56,
                    max_dmg: 94,
                    ar: 3332,
                    mlvl: 83,
                    is_heavy: false,
                },
                LkMonsterStats {
                    name: "BloodHook".to_owned(),
                    min_dmg: 47,
                    max_dmg: 89,
                    ar: 2998,
                    mlvl: 83,
                    is_heavy: false,
                },
                LkMonsterStats {
                    name: "Hierophant".to_owned(),
                    min_dmg: 37,
                    max_dmg: 79,
                    ar: 2998,
                    mlvl: 83,
                    is_heavy: false,
                },
            ],
            fanat_es_dmg_mult_pct: 370,
            might_amp_dmg_mult_pct: 200,
            might_amp_res_penalty: 100,
        }
    }

    /// Cached shared reference to [`Self::default_hell_mlvl83`].
    #[must_use]
    pub fn shared_default_hell_mlvl83() -> &'static Self {
        static DEFAULT: std::sync::OnceLock<LkSurvivalProfile> = std::sync::OnceLock::new();
        DEFAULT.get_or_init(Self::default_hell_mlvl83)
    }
}

/// Physical run-time model parameters for `SearchMode::MfSpeed`.
///
/// Models expected unique-find rate per hour:
/// `M(mf) * 3600 / (t_fixed + t_tele(cast_f) + t_walk(eFRW) + total_hp / dps)`
/// where:
/// - `t_walk(eFRW) = t_walk_ms / (1 + (2/3) * eFRW / 100)` (exact D2R run speed scaling),
/// - `t_tele(cast_f) = t_tele_ms * cast_f / tele_ref_frames` when the build has Teleport
///   (native Sorceress or `gear_flag::TELEPORT`); otherwise falls back to walking (`3 * t_tele_ms`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MfSpeedRoute {
    /// Fixed per-run overhead in milliseconds (loading, save/exit, looting, stash).
    pub t_fixed_ms: i32,
    /// Baseline Teleport travel time in milliseconds at `tele_ref_frames`.
    pub t_tele_ms: i32,
    /// Cast frame count corresponding to `t_tele_ms` (e.g. 8 for Sorc 105% FCR).
    pub tele_ref_frames: i32,
    /// Baseline town/walk travel time in milliseconds at 0% FRW.
    pub t_walk_ms: i32,
    /// Total effective HP killed per run (when `<= 0`, falls back to `target_hp * targets`).
    pub total_hp: i32,
}

impl MfSpeedRoute {
    /// Sane non-specific route defaults for a single `target_type` (no mixed targets).
    ///
    /// `Boss` uses `target_hp * targets` when `target_hp > 0`; `Champion` and `Trash` use
    /// pack-level HP defaults (`150_000` / `100_000`) regardless of single-mob `target_hp`.
    /// Pass an explicit `Some(MfSpeedRoute { total_hp, .. })` to override pack HP.
    #[must_use]
    pub const fn default_for(target_type: TargetType, target_hp: i32, targets: i32) -> Self {
        let boss_hp = if target_hp > 0 {
            target_hp.saturating_mul(if targets > 0 { targets } else { 1 })
        } else {
            94_320
        };
        match target_type {
            TargetType::Trash => Self {
                t_fixed_ms: 8_000,
                t_tele_ms: 8_000,
                tele_ref_frames: 8,
                t_walk_ms: 4_000,
                total_hp: 100_000,
            },
            TargetType::Champion => Self {
                t_fixed_ms: 10_000,
                t_tele_ms: 10_000,
                tele_ref_frames: 8,
                t_walk_ms: 5_000,
                total_hp: 150_000,
            },
            TargetType::Boss => Self {
                t_fixed_ms: 10_000,
                t_tele_ms: 12_000,
                tele_ref_frames: 8,
                t_walk_ms: 6_000,
                total_hp: boss_hp,
            },
        }
    }
}

/// Sorceress / caster skill progression tables and cold-armor / Holy Shield baseline.
#[derive(Clone, Debug, PartialEq)]
pub struct CasterSkillModel {
    pub blizz_base_lvl: i32,
    pub blizz_syn_pts: i32,
    pub cm_base_lvl: i32,
    pub blizz_dmg: Vec<f64>,
    pub filler_dmg: Vec<f64>,
    pub filler_is_aoe: bool,
    pub cold_armor_kind: u8,
    pub cold_armor_base_lvl: i32,
    pub holy_shield_base_lvl: i32,
    pub defiance_base_lvl: i32,
    pub spell_dmg: Vec<f64>,
    pub spell_aura_mult: Vec<f64>,
    /// Fire/Lightning Mastery +% skill damage indexed by `eff_aura` (`skills + aura_skill_bonus`),
    /// combined additively with gear `% skill damage` (`cold_dmg_pct`).
    pub spell_mastery_pct: Vec<i32>,
    /// Element of `spell_dmg`: `0` = Magic/Non-elemental (Paladin), `1` = Cold, `2` = Lightning, `3` = Fire.
    pub spell_element: u8,
    pub spell_is_aoe: bool,
    pub spell_cooldown_frames: i32,
    /// True for Sorceress Lightning / Chain Lightning (uses the 117%/194% FCR frame table).
    pub spell_uses_light_fcr: bool,
    /// Fire/Lightning/Cold resist bonus from an active defensive aura (e.g. Salvation),
    /// indexed by `eff_aura_bonus` (`skills + aura_skill_bonus`).
    pub aura_ele_res: Vec<i32>,
}

impl Default for CasterSkillModel {
    fn default() -> Self {
        Self {
            blizz_base_lvl: 20,
            blizz_syn_pts: 54,
            cm_base_lvl: 20,
            blizz_dmg: Vec::new(),
            filler_dmg: Vec::new(),
            filler_is_aoe: false,
            cold_armor_kind: 0,
            cold_armor_base_lvl: 0,
            holy_shield_base_lvl: 0,
            defiance_base_lvl: 0,
            spell_dmg: Vec::new(),
            spell_aura_mult: Vec::new(),
            spell_mastery_pct: Vec::new(),
            spell_element: 0,
            spell_is_aoe: false,
            spell_cooldown_frames: 0,
            spell_uses_light_fcr: false,
            aura_ele_res: Vec::new(),
        }
    }
}

/// Paladin / melee-aura skill progression tables and shield-defense baseline.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeleeSkillModel {
    pub aura_hit_dmg: Vec<f64>,
    pub aura_pulse_dps: Vec<f64>,
    pub action_ed: Vec<i32>,
    pub action_hits: Vec<i32>,
    pub has_aura: bool,
    pub aura_is_fire: bool,
    pub action_ar_pct: Vec<i32>,
    pub aura_ar_pct: Vec<i32>,
    pub aura_target_def_pct: Vec<i32>,
    pub holy_shield_base_lvl: i32,
    pub defiance_base_lvl: i32,
    pub aura_ed: Vec<i32>,
    pub aura_ias: Vec<i32>,
    pub aura_slow_pct: Vec<i32>,
    /// Base passive healing HP/s from a single Prayer aura application (indexed by `eff_aura_bonus`).
    /// When Cleansing (`merc_aura::CLEANSING`) and/or Meditation (`merc_aura::MEDITATION`) item auras
    /// are equipped, each independently triggers Prayer's synergy heal (2x or 3x total).
    pub aura_heal_hps: Vec<f64>,
    /// Fire/Lightning/Cold resist bonus from an active defensive aura (e.g. Salvation),
    /// indexed by `eff_aura_bonus` (`skills + aura_skill_bonus`).
    pub aura_ele_res: Vec<i32>,
    /// Skill EIAS bonus from the action skill itself (e.g. Act 5 Frenzy), indexed by `eff_action`.
    pub action_ias: Vec<i32>,
    /// Act 5 Frenzy merc base Iron Skin level (adds `30 + 10*(slvl-1)`% defense).
    pub iron_skin_base_lvl: i32,
    /// Act 5 Frenzy merc base Taunt level (reduces Trash enemy damage/AR).
    pub taunt_base_lvl: i32,
    /// Act 5 2H merc base Battle Cry level (reduces enemy defense/damage).
    pub battle_cry_base_lvl: i32,
}

/// Class-specific skill model attached to `BuildConstraints`.
#[derive(Clone, Debug, PartialEq)]
pub enum SkillModel {
    Caster(CasterSkillModel),
    Melee(MeleeSkillModel),
}

impl Default for SkillModel {
    fn default() -> Self {
        Self::Caster(CasterSkillModel::default())
    }
}

impl SkillModel {
    pub fn caster(&self) -> Option<&CasterSkillModel> {
        match self {
            Self::Caster(m) => Some(m),
            Self::Melee(_) => None,
        }
    }

    pub fn melee(&self) -> Option<&MeleeSkillModel> {
        match self {
            Self::Melee(m) => Some(m),
            Self::Caster(_) => None,
        }
    }

    pub fn has_aura(&self) -> bool {
        self.melee().is_some_and(|m| m.has_aura)
    }

    pub(crate) fn aura_slow_pct(&self, eff_aura_bonus: i32) -> i32 {
        self.melee()
            .filter(|m| !m.aura_slow_pct.is_empty())
            .map_or(0, |m| {
                let idx = eff_aura_bonus.max(0) as usize;
                m.aura_slow_pct[idx.min(m.aura_slow_pct.len() - 1)].max(0)
            })
    }

    pub(crate) fn has_aura_ele_res(&self) -> bool {
        match self {
            Self::Caster(m) => !m.aura_ele_res.is_empty(),
            Self::Melee(m) => !m.aura_ele_res.is_empty(),
        }
    }

    pub(crate) fn aura_ele_res(&self, eff_aura_bonus: i32) -> i32 {
        let tbl = match self {
            Self::Caster(m) => &m.aura_ele_res,
            Self::Melee(m) => &m.aura_ele_res,
        };
        if tbl.is_empty() {
            0
        } else {
            let idx = eff_aura_bonus.max(0) as usize;
            tbl[idx.min(tbl.len() - 1)].max(0)
        }
    }

    pub(crate) fn has_prayer_heal(&self) -> bool {
        self.melee().is_some_and(|m| !m.aura_heal_hps.is_empty())
    }

    /// Total passive Prayer healing HP/s, including D2R's Cleansing + Meditation triple-synergy.
    #[must_use]
    pub fn prayer_heal_hps(&self, eff_aura_bonus: i32, aura_mask: u32) -> f64 {
        let base = self
            .melee()
            .filter(|m| !m.aura_heal_hps.is_empty())
            .map_or(0.0, |m| {
                let idx = eff_aura_bonus.max(0) as usize;
                m.aura_heal_hps[idx.min(m.aura_heal_hps.len() - 1)].max(0.0)
            });
        if base <= 0.0 {
            return 0.0;
        }
        let mut mult = 1;
        if aura_mask & merc_aura::CLEANSING != 0 {
            mult += 1;
        }
        if aura_mask & merc_aura::MEDITATION != 0 {
            mult += 1;
        }
        base * f64::from(mult)
    }

    pub fn holy_shield_base_lvl(&self) -> i32 {
        match self {
            Self::Caster(m) => m.holy_shield_base_lvl,
            Self::Melee(m) => m.holy_shield_base_lvl,
        }
    }

    pub fn defiance_base_lvl(&self) -> i32 {
        match self {
            Self::Caster(m) => m.defiance_base_lvl,
            Self::Melee(m) => m.defiance_base_lvl,
        }
    }

    pub fn iron_skin_base_lvl(&self) -> i32 {
        self.melee().map_or(0, |m| m.iron_skin_base_lvl)
    }

    pub fn taunt_base_lvl(&self) -> i32 {
        self.melee().map_or(0, |m| m.taunt_base_lvl)
    }

    pub fn battle_cry_base_lvl(&self) -> i32 {
        self.melee().map_or(0, |m| m.battle_cry_base_lvl)
    }
}

/// Equipment locking policy controlling which gear slots may be swapped during search.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum GearPolicy {
    /// All equipment slots may be freely swapped.
    #[default]
    Free,
    /// Keep all currently equipped items fixed (only charms may change).
    AllFixed,
    /// Keep only the specified slots fixed.
    Fixed(Vec<Slot>),
}

impl GearPolicy {
    #[must_use]
    pub const fn is_all_fixed(&self) -> bool {
        matches!(self, Self::AllFixed)
    }

    #[must_use]
    pub fn is_slot_fixed(&self, slot: Slot) -> bool {
        match self {
            Self::Free => false,
            Self::AllFixed => true,
            Self::Fixed(slots) => slots.contains(&slot),
        }
    }

    #[must_use]
    pub fn is_weapon_fixed(&self) -> bool {
        match self {
            Self::Free => false,
            Self::AllFixed => true,
            Self::Fixed(slots) => slots.iter().any(|s| s.is_weapon()),
        }
    }

    #[must_use]
    pub fn is_shield_fixed(&self) -> bool {
        self.is_slot_fixed(Slot::Shield)
    }

    #[must_use]
    pub fn is_hands_fixed(&self) -> bool {
        self.is_weapon_fixed() || self.is_shield_fixed()
    }
}

/// Search constraints, character baseline, target profile, and skill model.
#[derive(Clone, Debug, PartialEq)]
pub struct BuildConstraints {
    pub allow_mf: bool,
    pub min_fcr: i32,
    pub min_fhr: i32,
    pub min_fr: i32,
    pub min_lr: i32,
    pub min_cr: i32,
    pub min_pr: i32,
    pub ignore_pr: bool,
    pub no_ctc_teleport: bool,
    pub no_life_tap_override: bool,
    pub max_charm_slots: i32,
    pub mode: SearchMode,
    pub limit: usize,
    pub gear_policy: GearPolicy,
    pub offense: OffenseProfile,
    pub require_cbf: bool,
    pub min_frw: i32,
    pub min_ias: i32,
    pub min_cb: i32,
    pub min_ow: i32,
    pub min_ll: i32,
    pub min_lifetap_ctc: i32,
    pub min_pdr: i32,
    pub min_fire_abs: i32,
    pub min_mf: i32,
    pub min_dps: i32,
    pub min_life: i32,
    pub min_block: i32,
    /// Bitmask of `merc_aura::*` item auras that must be granted by equipped gear.
    pub required_auras: u32,
    /// Bitmask of `gear_flag::*` boolean gear traits that must be granted by equipped gear.
    pub required_flags: u32,
    pub character: CharacterStats,
    pub target: TargetProfile,
    pub skills: SkillModel,
    /// Optional physical run-time route profile for `SearchMode::MfSpeed`.
    /// When `None`, defaults are derived from `target.target_type`, `target.target_hp`, and `target.targets`.
    pub mf_route: Option<MfSpeedRoute>,
    /// Optional Hell Lower Kurast monster pool for `SearchMode::Lk`.
    /// When `None`, defaults to [`LkSurvivalProfile::default_hell_mlvl83`].
    pub lk_profile: Option<LkSurvivalProfile>,
}

impl BuildConstraints {
    /// Resolve the active [`LkSurvivalProfile`], falling back to Hell mlvl 83 defaults.
    #[inline]
    #[must_use]
    pub fn effective_lk_profile(&self) -> &LkSurvivalProfile {
        match self.lk_profile.as_ref() {
            Some(p) if !p.monsters.is_empty() => p,
            _ => LkSurvivalProfile::shared_default_hell_mlvl83(),
        }
    }

    /// Resolve the active [`MfSpeedRoute`], falling back to sane defaults for `target.target_type`.
    #[inline]
    #[must_use]
    pub const fn effective_mf_route(&self) -> MfSpeedRoute {
        match self.mf_route {
            Some(r) => {
                if r.total_hp > 0 {
                    r
                } else {
                    let def = MfSpeedRoute::default_for(
                        self.target.target_type,
                        self.target.target_hp,
                        self.target.targets,
                    );
                    MfSpeedRoute {
                        total_hp: def.total_hp,
                        ..r
                    }
                }
            }
            None => MfSpeedRoute::default_for(
                self.target.target_type,
                self.target.target_hp,
                self.target.targets,
            ),
        }
    }

    /// Effective poison resist floor: disables the floor completely when `ignore_pr` is set.
    #[inline]
    #[must_use]
    pub const fn effective_min_pr(&self) -> i32 {
        if self.ignore_pr { -10_000 } else { self.min_pr }
    }

    /// Return true if `item` satisfies all item-level exclusion constraints.
    #[inline]
    #[must_use]
    pub const fn allows_item(&self, item: &ItemSpec) -> bool {
        (self.allow_mf || item.stats.mf == 0)
            && (!self.no_ctc_teleport || !item.ctc_teleport)
            && (!self.no_life_tap_override || !item.ctc_overwrites_life_tap)
    }
}

/// Default maximum inventory charm slots when neither CLI nor preset specifies one.
pub const DEFAULT_CHARM_SLOTS: i32 = 23;

impl Default for BuildConstraints {
    fn default() -> Self {
        Self {
            allow_mf: true,
            min_fcr: 105,
            min_fhr: 86,
            min_fr: 75,
            min_lr: 75,
            min_cr: 75,
            min_pr: 0,
            ignore_pr: false,
            no_ctc_teleport: false,
            no_life_tap_override: false,
            max_charm_slots: DEFAULT_CHARM_SLOTS,
            mode: SearchMode::Power,
            limit: 5,
            gear_policy: GearPolicy::Free,
            offense: OffenseProfile::Caster,
            require_cbf: false,
            min_frw: 0,
            min_ias: 0,
            min_cb: 0,
            min_ow: 0,
            min_ll: 0,
            min_lifetap_ctc: 0,
            min_pdr: 0,
            min_fire_abs: 0,
            min_mf: 0,
            min_dps: 0,
            min_life: 0,
            min_block: 0,
            required_auras: 0,
            required_flags: 0,
            character: CharacterStats::default(),
            target: TargetProfile::default(),
            skills: SkillModel::default(),
            mf_route: None,
            lk_profile: None,
        }
    }
}

impl BuildConstraints {
    pub fn validate(&self) -> Result<(), EngineError> {
        self.offense.validate_for_class(self.character.char_class)?;
        if !(0..=100).contains(&self.min_lifetap_ctc) {
            return Err(EngineError::InvalidConstraint {
                field: "min_lifetap_ctc",
                value: self.min_lifetap_ctc,
                min: 0,
                max: 100,
            });
        }
        Ok(())
    }

    pub fn is_slot_fixed(&self, slot: Slot) -> bool {
        self.gear_policy.is_slot_fixed(slot)
    }

    pub fn is_weapon_fixed(&self) -> bool {
        self.gear_policy.is_weapon_fixed()
    }

    pub fn is_shield_fixed(&self) -> bool {
        self.gear_policy.is_shield_fixed()
    }

    pub fn is_hands_fixed(&self) -> bool {
        self.gear_policy.is_hands_fixed()
    }
}

/// Evaluated loadout result returned to Python.
#[derive(Clone, Debug, PartialEq)]
pub struct BuildResult {
    pub skills: i32,
    pub primary_skill_bonus: i32,
    pub action_skill_bonus: i32,
    pub aura_skill_bonus: i32,
    pub dps: f64,
    pub used_zeal: bool,
    pub blizz_avg: f64,
    pub cm_pierce: i32,
    pub fcr: i32,
    pub fcr_bp: i32,
    pub fhr: i32,
    pub fhr_bp: i32,
    pub frw: i32,
    pub ias: i32,
    pub ias_bp: i32,
    pub ias_frames: i32,
    pub ias_last_frames: i32,
    pub cb: i32,
    pub ow: i32,
    pub cbf: bool,
    pub gear_flags: u32,
    pub slow_target_pct: i32,
    pub pdr_pct: i32,
    pub dr_flat: i32,
    pub fire_abs_pct: i32,
    pub life_leech: i32,
    pub mf: i32,
    pub fr: i32,
    pub fr_raw: i32,
    pub max_fr: i32,
    pub lr: i32,
    pub lr_raw: i32,
    pub max_lr: i32,
    pub cr: i32,
    pub cr_raw: i32,
    pub max_cr: i32,
    pub pr: i32,
    pub pr_raw: i32,
    pub max_pr: i32,
    pub life_no_bo: i32,
    pub life_bo: i32,
    pub mana_bo: i32,
    pub bo_lvl: i32,
    pub charm_slots: i32,
    pub ar: i32,
    pub cth: i32,
    pub raw_dps: f64,
    pub phys_dps: f64,
    pub leech_hps: f64,
    pub regen_hps: f64,
    pub gear_defense: i32,
    pub defense: i32,
    pub enemy_cth: i32,
    pub block_pct: i32,
    pub fbr: i32,
    pub fbr_bp: i32,
    pub fbr_frames: i32,
    pub has_shield: bool,
    pub hs_active: bool,
    pub alloc_str: i32,
    pub alloc_dex: i32,
    pub alloc_vit: i32,
    pub alloc_ene: i32,
    pub gear_str: i32,
    pub gear_dex: i32,
    pub charm_str: i32,
    pub charm_dex: i32,
    pub respec_stat_budget: i32,
    pub items: Vec<ItemSpec>,
    pub charms: Vec<CharmSpec>,
    pub evaluated_candidates: usize,
}

#[cfg(test)]
pub(crate) fn mk_test_item(
    name: &str,
    slot: &str,
    fcr: i32,
    fhr: i32,
    sk: i32,
    res: i32,
    mf: i32,
) -> ItemSpec {
    ItemSpec {
        name: name.to_string(),
        slot: slot.parse().expect("valid test slot"),
        loc: "test".to_string(),
        stats: Stats {
            all_skills: sk,
            fcr,
            fhr,
            fr: res,
            lr: res,
            cr: res,
            pr: res,
            mf,
            ..Default::default()
        },
        ..Default::default()
    }
}

#[cfg(test)]
pub(crate) fn test_constraints() -> BuildConstraints {
    BuildConstraints {
        character: CharacterStats {
            base_life: 806,
            base_mana: 211,
            base_hell_res: -70,
            base_str: 156,
            base_dex: 25,
            ..Default::default()
        },
        ..Default::default()
    }
}

#[cfg(test)]
mod tests;
