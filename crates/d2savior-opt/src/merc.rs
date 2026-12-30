//! Act 2 Desert Mercenary optimization: baseline stats, Jab/aura skill tables, presets, and reports.

use std::fmt::{self, Write as _};
use std::str::FromStr;

use d2savior_core::constants::Difficulty;
use d2savior_core::d2s_struct::D2SStruct;
use d2savior_core::enums::{CharClass as CoreCharClass, ItemLocation, SkillId, StatId};
use d2savior_core::item_formatter::get_item_display_name;
use d2savior_core::resolver::GameDataResolver;
use d2savior_core::stats::{
    MercenaryBaseStats, calculate_advanced_stats, calculate_hireling_base_stats,
    calculate_mercenary_base_stats, collect_item_properties, current_difficulty,
    difficulty_resist_penalty,
};
use engine::{
    BuildConstraints, BuildResult, CharClass, CharacterStats, GearPolicy, Half, ItemSpec,
    MeleeSkillModel, OffenseProfile, SearchMode, SkillModel, Slot, TargetProfile, TargetType,
    merc_aura, optimize_builds_core,
};
use thiserror::Error;

use crate::common::{
    KeepGearSpec, active_skill_bindings, resolve_fixed_gear, synthesize_monster_stats,
};
use crate::extract::map_item_rarity;
use crate::extract_props::ExtractionContext;
use crate::palette::Palette;
use crate::presets::ConstraintOverrides;
use crate::profiles::{OptimizeInputs, ProfileError, SocketPreset};
use crate::skill_tables::SkillOverride;

/// Act 2 Mercenary FHR breakpoints and frame counts (identical to Sorceress 15f base).
pub use engine::ACT2_MERC_FHR_FRAMES;

/// Built-in mercenary preset names and short descriptions.
pub const MERC_PRESET_DESCRIPTIONS: [(&str, &str); 7] = [
    (
        "all",
        "Run default Act 2 mercenary presets (survival, dps, aura, infinity, leveling; use 'boss' for boss lockdown)",
    ),
    (
        "survival",
        "Survival / Tank (max resists, effective leech, PDR%, CBF, FHR vs pack)",
    ),
    (
        "boss",
        "Boss Tank / Lockdown (resists, Slows Target %, PDR%, CBF, life vs 1 Boss)",
    ),
    (
        "dps",
        "DPS (Jab IAS breakpoints, weapon DPS, CB, DS, leech)",
    ),
    (
        "aura",
        "Utility / Aura (keep required or currently equipped item auras + optimize survival)",
    ),
    (
        "infinity",
        "Utility / Conviction (require Conviction aura + optimize survival; alias: conviction)",
    ),
    (
        "leveling",
        "Leveling (balanced resists, Jab DPS, and leech for current merc level/Str/Dex)",
    ),
];

const MAX_SKILL_TABLE_BONUS: usize = 20;

/// Errors returned during Act 2 mercenary validation or preset resolution.
#[derive(Debug, Error)]
pub enum MercError {
    #[error("Character '{name}' does not have a mercenary hired")]
    NoMercenary { name: String },
    #[error(
        "Character '{name}' has an Act {act} mercenary ({details}); only Act 2 and Act 5 mercenaries are supported yet"
    )]
    UnsupportedMercAct {
        name: String,
        act: u8,
        details: String,
    },
    #[error(
        "Unknown mercenary aura '{raw}'; expected one of: {valid} (or aliases: insight, infinity, cure, pride)"
    )]
    UnknownAura { raw: String, valid: String },
    #[error(
        "Unknown mercenary build preset '{raw}'; expected one of: all, survival, boss, dps, aura, infinity, leveling"
    )]
    UnknownPreset { raw: String },
}

/// Mercenary archetype override for `--merc-type` (synthesized from `hireling.txt` Hell entries).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MercType {
    Act2Prayer,
    Act2Defiance,
    Act2BlessedAim,
    Act2Thorns,
    Act2HolyFreeze,
    Act2Might,
    Act5Frenzy,
    Act5TwoHand,
}

impl MercType {
    pub const ALL_NAMES: &'static [&'static str] = &[
        "act2-prayer",
        "act2-might",
        "act2-hf",
        "act2-defiance",
        "act2-ba",
        "act2-thorns",
        "act5-frenzy",
        "act5-2h",
    ];

    /// Hell `hireling.txt` ID for this mercenary archetype.
    #[must_use]
    pub const fn hireling_id(self) -> u16 {
        match self {
            Self::Act2Prayer => 12,
            Self::Act2Defiance => 13,
            Self::Act2BlessedAim => 14,
            Self::Act2Thorns => 33,
            Self::Act2HolyFreeze => 34,
            Self::Act2Might => 35,
            Self::Act5Frenzy => 38,
            Self::Act5TwoHand => 28,
        }
    }

    #[must_use]
    pub const fn merc_kind(self) -> crate::extract_props::MercKind {
        match self {
            Self::Act5Frenzy => crate::extract_props::MercKind::Act5Frenzy,
            Self::Act5TwoHand => crate::extract_props::MercKind::Act5TwoHand,
            _ => crate::extract_props::MercKind::Act2,
        }
    }

    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Act2Prayer => "Act 2 Desert Mercenary (Hell, Prayer)",
            Self::Act2Defiance => "Act 2 Desert Mercenary (Hell, Defiance)",
            Self::Act2BlessedAim => "Act 2 Desert Mercenary (Hell, Blessed Aim)",
            Self::Act2Thorns => "Act 2 Desert Mercenary (Hell, Thorns)",
            Self::Act2HolyFreeze => "Act 2 Desert Mercenary (Hell, Holy Freeze)",
            Self::Act2Might => "Act 2 Desert Mercenary (Hell, Might)",
            Self::Act5Frenzy => "Act 5 Barbarian Mercenary (Hell, Frenzy / Dual 1H)",
            Self::Act5TwoHand => "Act 5 Barbarian Mercenary (Hell, Bash / 2H)",
        }
    }
}

impl FromStr for MercType {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let norm = s.trim().to_ascii_lowercase().replace(['_', ' '], "-");
        match norm.as_str() {
            "act2-prayer" | "prayer" => Ok(Self::Act2Prayer),
            "act2-defiance" | "defiance" => Ok(Self::Act2Defiance),
            "act2-ba" | "act2-blessed-aim" | "blessed-aim" => Ok(Self::Act2BlessedAim),
            "act2-thorns" | "thorns" => Ok(Self::Act2Thorns),
            "act2-hf" | "act2-holy-freeze" | "holy-freeze" | "hf" => Ok(Self::Act2HolyFreeze),
            "act2-might" | "might" => Ok(Self::Act2Might),
            "act5-frenzy" | "act5" | "frenzy" => Ok(Self::Act5Frenzy),
            "act5-2h" | "act5-bash" | "bash" => Ok(Self::Act5TwoHand),
            other => Err(format!(
                "unknown merc type '{other}'; expected one of: {}",
                Self::ALL_NAMES.join(", ")
            )),
        }
    }
}

impl fmt::Display for MercType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
    }
}

/// Infer [`MercKind`] from a mercenary's base stats (`act` and `skill_1`).
#[must_use]
pub fn merc_kind_from_base(base: &MercenaryBaseStats) -> crate::extract_props::MercKind {
    if base.act == 5 {
        if base.skill_1.eq_ignore_ascii_case("frenzy") {
            crate::extract_props::MercKind::Act5Frenzy
        } else {
            crate::extract_props::MercKind::Act5TwoHand
        }
    } else {
        crate::extract_props::MercKind::Act2
    }
}

/// Resolve mercenary base stats and [`MercKind`], either from an explicit `--merc-type` override
/// or from the character's currently hired Act 2 / Act 5 mercenary.
pub fn resolve_merc_base_stats(
    char_data: &D2SStruct,
    resolver: &GameDataResolver<'_>,
    merc_type: Option<MercType>,
    level_override: Option<i32>,
) -> Result<(MercenaryBaseStats, crate::extract_props::MercKind), MercError> {
    let char_name = char_data.char_name().into_owned();
    if let Some(mt) = merc_type {
        let ver = char_data.version.or_default_d2r();
        let ver_res = resolver.for_version(ver);
        let fallback_lvl = calculate_mercenary_base_stats(char_data, resolver, None).map_or_else(
            || i32::from(char_data.char_level()).clamp(1, 98),
            |b| b.level,
        );
        let lvl = level_override.unwrap_or(fallback_lvl).clamp(1, 98);
        let base = calculate_hireling_base_stats(mt.hireling_id(), lvl, &ver_res)
            .ok_or(MercError::NoMercenary { name: char_name })?;
        return Ok((base, mt.merc_kind()));
    }

    let Some(base) = calculate_mercenary_base_stats(char_data, resolver, level_override) else {
        return Err(MercError::NoMercenary { name: char_name });
    };
    if base.act != 2 && base.act != 5 {
        let ver = char_data.version.or_default_d2r();
        let ver_res = resolver.for_version(ver);
        let details = ver_res.get_localized_mercenary_details(char_data.merc_type_id());
        return Err(MercError::UnsupportedMercAct {
            name: char_name,
            act: base.act,
            details,
        });
    }
    let kind = merc_kind_from_base(&base);
    Ok((base, kind))
}

/// Validate that `char_data` has an Act 2 Desert Mercenary and return its naked base stats.
pub fn validate_act2_merc(
    char_data: &D2SStruct,
    resolver: &GameDataResolver<'_>,
    level_override: Option<i32>,
) -> Result<MercenaryBaseStats, MercError> {
    let char_name = char_data.char_name().into_owned();
    let Some(base) = calculate_mercenary_base_stats(char_data, resolver, level_override) else {
        return Err(MercError::NoMercenary { name: char_name });
    };
    if base.act != 2 {
        let ver = char_data.version.or_default_d2r();
        let ver_res = resolver.for_version(ver);
        let details = ver_res.get_localized_mercenary_details(char_data.merc_type_id());
        return Err(MercError::UnsupportedMercAct {
            name: char_name,
            act: base.act,
            details,
        });
    }
    Ok(base)
}

/// Parse one or more aura names/aliases (comma- or `+`-separated) into a `merc_aura` bitmask.
pub fn parse_required_auras(raw_list: &[String]) -> Result<u32, MercError> {
    let mut mask = 0u32;
    for entry in raw_list {
        for token in entry.split([',', '+']) {
            let trimmed = token.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some(bit) = merc_aura::parse_name(trimmed) else {
                return Err(MercError::UnknownAura {
                    raw: trimmed.to_owned(),
                    valid: merc_aura::ALL_NAMES.join(", "),
                });
            };
            mask |= bit;
        }
    }
    Ok(mask)
}

/// Detect all `StatId::ITEM_AURA` (151) bitmask flags currently equipped on the character's merc.
#[must_use]
pub fn detect_merc_equipped_auras(char_data: &D2SStruct, resolver: &GameDataResolver<'_>) -> u32 {
    if !char_data.is_expansion() || !char_data.has_mercenary() {
        return 0;
    }
    let Some(merc_items) = &char_data.mercenary.items else {
        return 0;
    };
    let ver = char_data.version.or_default_d2r();
    let ver_res = resolver.for_version(ver);
    let mut mask = 0u32;
    for item in &merc_items.items {
        for prop in collect_item_properties(item, &ver_res, ver, None, false) {
            if prop.stat_id == StatId::ITEM_AURA
                && let Some(&raw_sid) = prop.params.first()
                && let Ok(sid) = u16::try_from(raw_sid)
            {
                mask |= merc_aura::from_skill_id(sid);
            }
        }
    }
    mask
}

/// Build the [`ExtractionContext`] for a specific mercenary archetype.
#[must_use]
pub fn merc_extraction_context_for(
    char_data: &D2SStruct,
    merc_level: i32,
    merc_kind: crate::extract_props::MercKind,
    include_procs: bool,
) -> ExtractionContext {
    ExtractionContext {
        char_class: char_data.char_class(),
        char_level: merc_level,
        pal_spec: String::new(),
        pal_offense: OffenseProfile::Melee,
        sorc_spec: String::new(),
        sorc_filler_id: None,
        sorc_armor_id: None,
        pal_aura: crate::extract_props::PalAuraMode::Disabled,
        merc_kind: Some(merc_kind),
        include_merc_procs: include_procs,
    }
}

/// Build the [`ExtractionContext`] for an Act 2 Desert Mercenary.
#[must_use]
pub fn merc_extraction_context(
    char_data: &D2SStruct,
    merc_level: i32,
    include_procs: bool,
) -> ExtractionContext {
    merc_extraction_context_for(
        char_data,
        merc_level,
        crate::extract_props::MercKind::Act2,
        include_procs,
    )
}

/// Build the [`SkillModel`] for an Act 2 Desert Mercenary (Jab + native aura from `hireling.txt`).
#[must_use]
pub fn build_act2_merc_skill_model(base: &MercenaryBaseStats) -> SkillModel {
    let jab_base = base.skill_1_lvl.max(1);
    let aura_base = base.skill_2_lvl.max(0);
    let len = MAX_SKILL_TABLE_BONUS + 1;

    // Jab (skills.txt): 2 hits, ED% = -15 + 3*(slvl - 1), AR% = 10 + 9*(slvl - 1)
    let mut action_hits = Vec::with_capacity(len);
    let mut action_ed = Vec::with_capacity(len);
    let mut action_ar_pct = Vec::with_capacity(len);
    for bonus in 0..len {
        let slvl = jab_base + bonus as i32;
        action_hits.push(2);
        action_ed.push(-15 + 3 * (slvl - 1));
        action_ar_pct.push(10 + 9 * (slvl - 1));
    }

    let mut aura_ed = Vec::new();
    let mut aura_ar_pct = Vec::new();
    let mut aura_hit_dmg = Vec::new();
    let mut aura_pulse_dps = Vec::new();
    let mut aura_slow_pct = Vec::new();
    let mut aura_heal_hps = Vec::new();
    let mut defiance_base_lvl = 0i32;
    let mut has_aura = false;

    let aura_lc = base.skill_2.trim().to_ascii_lowercase();
    if aura_base > 0 {
        if aura_lc == "might" {
            has_aura = true;
            for bonus in 0..len {
                let slvl = aura_base + bonus as i32;
                // Might (skills.txt): +40% + 10%*(slvl - 1)
                aura_ed.push(40 + 10 * (slvl - 1));
            }
        } else if aura_lc == "blessed aim" {
            has_aura = true;
            for bonus in 0..len {
                let slvl = aura_base + bonus as i32;
                // Blessed Aim (skills.txt): +75% + 15%*(slvl - 1)
                aura_ar_pct.push(75 + 15 * (slvl - 1));
            }
        } else if aura_lc == "holy freeze" {
            has_aura = true;
            for bonus in 0..len {
                let slvl = aura_base + bonus as i32;
                // Holy Freeze pulse avg cold dmg -> added hit dmg is 5x pulse.
                let pulse_min = holy_freeze_pulse_min(slvl);
                let pulse_max = pulse_min + 1;
                let pulse_avg = f64::from(pulse_min + pulse_max) * 0.5;
                aura_hit_dmg.push(pulse_avg * 5.0);
                aura_pulse_dps.push(pulse_avg / 2.0);
                aura_slow_pct.push(holy_freeze_slow_pct(slvl));
            }
        } else if aura_lc == "defiance" {
            has_aura = true;
            defiance_base_lvl = aura_base;
        } else if aura_lc == "prayer" {
            has_aura = true;
            for bonus in 0..len {
                let slvl = aura_base + bonus as i32;
                aura_heal_hps.push(prayer_heal_hps(slvl));
            }
        }
    }

    SkillModel::Melee(MeleeSkillModel {
        aura_hit_dmg,
        aura_pulse_dps,
        action_ed,
        action_hits,
        has_aura,
        aura_is_fire: false,
        action_ar_pct,
        aura_ar_pct,
        aura_target_def_pct: Vec::new(),
        holy_shield_base_lvl: 0,
        defiance_base_lvl,
        aura_ed,
        aura_ias: Vec::new(),
        aura_slow_pct,
        aura_heal_hps,
        aura_ele_res: Vec::new(),
        ..MeleeSkillModel::default()
    })
}

/// Build the [`SkillModel`] for an Act 5 Frenzy Mercenary (Frenzy + Iron Skin + Taunt from `hireling.txt`).
#[must_use]
pub fn build_act5_frenzy_merc_skill_model(base: &MercenaryBaseStats) -> SkillModel {
    let frenzy_base = base.skill_1_lvl.max(1);
    let iron_skin_base = base.skill_2_lvl.max(0);
    let taunt_base = base.skill_3_lvl.max(0);
    let len = MAX_SKILL_TABLE_BONUS + 1;

    let mut action_hits = Vec::with_capacity(len);
    let mut action_ed = Vec::with_capacity(len);
    let mut action_ar_pct = Vec::with_capacity(len);
    let mut action_ias = Vec::with_capacity(len);
    let taunt_synergy_ed = 8 * taunt_base;
    for bonus in 0..len {
        let slvl = frenzy_base + bonus as i32;
        action_hits.push(2);
        // Frenzy (skills.txt): 90 + 5*(slvl-1) + 8*Taunt_hard_pts, AR: 100 + 7*(slvl-1), EIAS: dm34(7, 50)
        action_ed.push(90 + 5 * (slvl - 1) + taunt_synergy_ed);
        action_ar_pct.push(100 + 7 * (slvl - 1));
        let eias = 7 + ((110 * slvl) / (slvl + 6)) * 43 / 100;
        action_ias.push(eias);
    }

    SkillModel::Melee(MeleeSkillModel {
        action_ed,
        action_hits,
        action_ar_pct,
        action_ias,
        iron_skin_base_lvl: iron_skin_base,
        taunt_base_lvl: taunt_base,
        ..MeleeSkillModel::default()
    })
}

/// Build the [`SkillModel`] for an Act 5 2H Mercenary (Bash + Stun + Battle Cry from `hireling.txt`).
#[must_use]
pub fn build_act5_twohand_merc_skill_model(base: &MercenaryBaseStats) -> SkillModel {
    let bash_base = base.skill_1_lvl.max(1);
    let battle_cry_base = base.skill_3_lvl.max(0);
    let len = MAX_SKILL_TABLE_BONUS + 1;

    let mut action_hits = Vec::with_capacity(len);
    let mut action_ed = Vec::with_capacity(len);
    let mut action_ar_pct = Vec::with_capacity(len);
    for bonus in 0..len {
        let slvl = bash_base + bonus as i32;
        action_hits.push(1);
        // Bash (skills.txt): ED% = 50 + 5*(slvl-1), AR% = 20 + 5*(slvl-1)
        action_ed.push(50 + 5 * (slvl - 1));
        action_ar_pct.push(20 + 5 * (slvl - 1));
    }

    SkillModel::Melee(MeleeSkillModel {
        action_ed,
        action_hits,
        action_ar_pct,
        battle_cry_base_lvl: battle_cry_base,
        ..MeleeSkillModel::default()
    })
}

fn prayer_heal_hps(slvl: i32) -> f64 {
    if slvl <= 0 {
        return 0.0;
    }
    // Prayer (skills.txt, HitShift=8): EMin=2, EMinLev1..5=[1, 1, 2, 2, 3] per 2-second pulse.
    let mut per_pulse = 2;
    for l in 2..=slvl {
        per_pulse += if l <= 16 {
            1
        } else if l <= 28 {
            2
        } else {
            3
        };
    }
    f64::from(per_pulse) / 2.0
}

fn holy_freeze_slow_pct(slvl: i32) -> i32 {
    if slvl <= 0 {
        return 0;
    }
    // Holy Freeze (skills.txt, SkillId 114): dm34(25, 60)
    // 25 + floor(((110 * slvl) / (slvl + 6)) * (60 - 25) / 100)
    25 + ((110 * slvl) / (slvl + 6)) * 35 / 100
}

fn holy_freeze_pulse_min(slvl: i32) -> i32 {
    if slvl <= 0 {
        return 0;
    }
    // Holy Freeze (skills.txt, HitShift=8): EMin=2, EMax=3, EMinLev1..5=[1, 2, 3, 4, 5].
    let mut dmg = 2;
    for l in 2..=slvl {
        dmg += if l <= 8 {
            1
        } else if l <= 16 {
            2
        } else if l <= 22 {
            3
        } else if l <= 28 {
            4
        } else {
            5
        };
    }
    dmg
}

/// Hireling damage multiplier % against Act Bosses by difficulty (D2R: 50% Norm / 35% NM / 25% Hell).
/// Crushing Blow is exempt from this penalty.
#[must_use]
pub const fn hireling_boss_dmg_mult_pct(diff: Difficulty) -> i32 {
    match diff {
        Difficulty::Normal => 50,
        Difficulty::Nightmare => 35,
        Difficulty::Hell => 25,
    }
}

/// Effective life leech multiplier % combining D2R difficulty penalty (Normal 100%, NM 50%, Hell 1/3)
/// and typical ~50% monster drain effectiveness.
#[must_use]
pub const fn difficulty_leech_eff_pct(diff: Difficulty) -> i32 {
    match diff {
        Difficulty::Normal => 50,
        Difficulty::Nightmare => 25,
        Difficulty::Hell => 17,
    }
}

/// Named boss / target profile with exact D2R drain effectiveness and level overrides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MercTarget {
    Andariel,
    Mephisto,
    Diablo,
    Baal,
    Unleechable,
}

impl MercTarget {
    pub const ALL_NAMES: &'static [&'static str] =
        &["andariel", "mephisto", "diablo", "baal", "unleechable"];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Andariel => "Andariel",
            Self::Mephisto => "Mephisto",
            Self::Diablo => "Diablo",
            Self::Baal => "Baal",
            Self::Unleechable => "Unleechable",
        }
    }

    #[must_use]
    pub const fn is_boss(self) -> bool {
        !matches!(self, Self::Unleechable)
    }

    /// Effective leech % combining `monstats.txt` Drain and D2R difficulty penalty.
    #[must_use]
    pub const fn leech_eff_pct(self, diff: Difficulty) -> i32 {
        match (self, diff) {
            (Self::Mephisto | Self::Diablo | Self::Unleechable, _) => 0,
            // Andariel: Drain(H)=33 -> 11%, Drain(N)=66 -> 33%, Normal=66 -> 66%.
            (Self::Andariel, Difficulty::Hell) => 11,
            (Self::Andariel, Difficulty::Nightmare) => 33,
            (Self::Andariel, Difficulty::Normal) => 66,
            // Baal: Drain(H)=20 -> 7%, Drain(N)=33 -> 17%, Normal=50 -> 50%.
            (Self::Baal, Difficulty::Hell) => 7,
            (Self::Baal, Difficulty::Nightmare) => 17,
            (Self::Baal, Difficulty::Normal) => 50,
        }
    }

    #[must_use]
    pub const fn hell_level(self) -> Option<i32> {
        match self {
            Self::Andariel => Some(75),
            Self::Mephisto => Some(87),
            Self::Diablo => Some(94),
            Self::Baal => Some(99),
            Self::Unleechable => None,
        }
    }

    /// Physical resistance % from `monstats.txt` (`ResDm` / `ResDm(N)` / `ResDm(H)`).
    #[must_use]
    pub const fn phys_res_pct(self, diff: Difficulty) -> i32 {
        match (self, diff) {
            (Self::Andariel, Difficulty::Hell) => 66,
            (Self::Mephisto, Difficulty::Hell) => 20,
            (Self::Diablo, Difficulty::Hell) => 45,
            (Self::Baal, Difficulty::Hell) => 50,
            _ => 0,
        }
    }

    /// Chance to block % from `monstats.txt` (`ToBlock` / `ToBlock(N)` / `ToBlock(H)`).
    #[must_use]
    pub const fn block_pct(self, diff: Difficulty) -> i32 {
        let [norm, nm, hell] = match self {
            Self::Andariel => [0, 20, 40],
            Self::Mephisto => [20, 40, 50],
            Self::Diablo => [25, 40, 50],
            Self::Baal => [40, 45, 55],
            Self::Unleechable => [0, 0, 0],
        };
        match diff {
            Difficulty::Normal => norm,
            Difficulty::Nightmare => nm,
            Difficulty::Hell => hell,
        }
    }
}

impl FromStr for MercTarget {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "andariel" | "andy" => Ok(Self::Andariel),
            "mephisto" | "meph" => Ok(Self::Mephisto),
            "diablo" => Ok(Self::Diablo),
            "baal" => Ok(Self::Baal),
            "unleechable" | "skeleton" | "undead" => Ok(Self::Unleechable),
            other => Err(format!(
                "unknown target '{other}'; expected one of: {}",
                Self::ALL_NAMES.join(", ")
            )),
        }
    }
}

impl fmt::Display for MercTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Owner-provided party aura and curse-conflict context applied during mercenary evaluation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OwnerMercContext {
    pub aura_skill: Option<SkillId>,
    pub aura_lvl: i32,
    pub aura_ed: i32,
    pub aura_ias: i32,
    pub aura_ar_pct: i32,
    pub aura_ele_res: i32,
    pub aura_label: Option<String>,
    /// True when the owner actively relies on Life Tap (Smiter/Zealot w/ Exile/Drac's/LT wand)
    /// so merc curse procs (Decrepify, Battle Cry) would overwrite Life Tap.
    pub forbids_life_tap_override: bool,
}

fn paladin_skill_hard_pts(char_data: &D2SStruct, sid: SkillId) -> i32 {
    if !char_data.skills.is_valid() || char_data.char_class() != CoreCharClass::Paladin {
        return 0;
    }
    let idx = sid.raw().checked_sub(96).map(usize::from);
    idx.and_then(|i| char_data.skills.skill_levels.get(i))
        .map_or(0, |&v| i32::from(v))
}

fn is_party_buff_aura(sid: SkillId) -> bool {
    matches!(
        sid,
        SkillId::CONCENTRATION
            | SkillId::FANATICISM
            | SkillId::MIGHT
            | SkillId::BLESSED_AIM
            | SkillId::SALVATION
    )
}

fn owner_has_life_tap_source(char_data: &D2SStruct, resolver: &GameDataResolver<'_>) -> bool {
    let ver = char_data.version.or_default_d2r();
    let ver_res = resolver.for_version(ver);
    for item in &char_data.item_list.items {
        if item.location != ItemLocation::Equipped {
            continue;
        }
        for prop in collect_item_properties(item, &ver_res, ver, None, false) {
            let sid = match prop.stat_id.raw() {
                // SKILL_ON_HIT (198), SKILL_ON_ATTACK (195), SKILL_CHARGED (204)
                195 | 198 | 204 => prop
                    .params
                    .get(1)
                    .copied()
                    .and_then(|v| u16::try_from(v).ok()),
                _ => None,
            };
            if sid == Some(SkillId::LIFE_TAP.raw()) {
                return true;
            }
        }
    }
    false
}

/// Auto-detect the owner's active party aura (respecting explicit `--right-skill`) and Life Tap usage.
#[must_use]
pub fn detect_owner_merc_context(
    char_data: &D2SStruct,
    resolver: &GameDataResolver<'_>,
    right_skill: Option<SkillOverride>,
) -> OwnerMercContext {
    let mut out = OwnerMercContext::default();
    if right_skill == Some(SkillOverride::Disabled) {
        return out;
    }

    let is_paladin = char_data.char_class() == CoreCharClass::Paladin;
    let (_, active_right) = active_skill_bindings(char_data);

    let chosen: Option<(SkillId, bool)> = match right_skill {
        Some(SkillOverride::Skill(sid)) if is_party_buff_aura(sid) => Some((sid, true)),
        Some(SkillOverride::Skill(_)) => None,
        _ if is_paladin => {
            if is_party_buff_aura(active_right)
                && paladin_skill_hard_pts(char_data, active_right) > 0
            {
                Some((active_right, false))
            } else {
                [
                    (4, SkillId::CONCENTRATION),
                    (3, SkillId::FANATICISM),
                    (2, SkillId::MIGHT),
                    (1, SkillId::BLESSED_AIM),
                ]
                .into_iter()
                .filter_map(|(prio, sid)| {
                    let pts = paladin_skill_hard_pts(char_data, sid);
                    (pts > 0).then_some((pts, prio, sid))
                })
                .max_by_key(|&(pts, prio, _)| (pts, prio))
                .map(|(_, _, sid)| (sid, false))
            }
        }
        _ => None,
    };

    if let Some((sid, forced)) = chosen {
        let ver = char_data.version.or_default_d2r();
        let ver_res = resolver.for_version(ver);
        let adv = calculate_advanced_stats(char_data, &ver_res);
        let hard = paladin_skill_hard_pts(char_data, sid);
        let tab_idx = if sid == SkillId::SALVATION { 2u8 } else { 1u8 };
        let pal_bonus = if is_paladin {
            adv.class_skills + adv.skill_tab_bonuses.get(&tab_idx).copied().unwrap_or(0)
        } else {
            0
        };
        let slvl = if hard > 0 {
            hard + adv.all_skills + pal_bonus
        } else if forced {
            (1 + adv.all_skills + pal_bonus).max(1)
        } else {
            0
        };
        if slvl > 0 {
            out.aura_skill = Some(sid);
            out.aura_lvl = slvl;
            match sid {
                SkillId::CONCENTRATION => {
                    out.aura_ed = 60 + 15 * (slvl - 1);
                    out.aura_label = Some(format!("Concentration Lv{slvl} (+{}% ED)", out.aura_ed));
                }
                SkillId::FANATICISM => {
                    // Party bonus is half of Fanaticism's self ED%, full IAS and AR%.
                    out.aura_ed = (50 + 17 * (slvl - 1)) / 2;
                    out.aura_ias = 10 + (30 * ((110 * slvl) / (slvl + 6))) / 100;
                    out.aura_ar_pct = 40 + 5 * (slvl - 1);
                    out.aura_label = Some(format!(
                        "Fanaticism Lv{slvl} (+{}% ED, +{}% EIAS, +{}% AR)",
                        out.aura_ed, out.aura_ias, out.aura_ar_pct
                    ));
                }
                SkillId::MIGHT => {
                    out.aura_ed = 40 + 10 * (slvl - 1);
                    out.aura_label = Some(format!("Might Lv{slvl} (+{}% ED)", out.aura_ed));
                }
                SkillId::BLESSED_AIM => {
                    out.aura_ar_pct = 75 + 15 * (slvl - 1);
                    out.aura_label =
                        Some(format!("Blessed Aim Lv{slvl} (+{}% AR)", out.aura_ar_pct));
                }
                SkillId::SALVATION => {
                    out.aura_ele_res = 60 + (60 * ((110 * slvl) / (slvl + 6))) / 100;
                    out.aura_label = Some(format!(
                        "Salvation Lv{slvl} (+{}% F/L/C Res)",
                        out.aura_ele_res
                    ));
                }
                _ => {}
            }
        }
    }

    // Only enforce the Life Tap override guard when the owner actually has Life Tap AND is in a
    // melee/Smiter aura posture (Fanaticism/Salvation), so a Hammerdin (Concentration) who happens
    // to have Exile equipped doesn't get Lawbringer silently banned.
    if owner_has_life_tap_source(char_data, resolver)
        && matches!(
            out.aura_skill,
            Some(SkillId::FANATICISM | SkillId::SALVATION)
        )
    {
        out.forbids_life_tap_override = true;
    }

    out
}

/// Apply owner-provided party aura bonuses onto a mercenary's [`SkillModel`].
pub fn apply_owner_aura_to_skill_model(skills: &mut SkillModel, owner: &OwnerMercContext) {
    let SkillModel::Melee(m) = skills else {
        return;
    };
    let len = MAX_SKILL_TABLE_BONUS + 1;
    if owner.aura_ed > 0 {
        if m.aura_ed.is_empty() {
            m.aura_ed = vec![owner.aura_ed; len];
        } else {
            for v in &mut m.aura_ed {
                *v += owner.aura_ed;
            }
        }
    }
    if owner.aura_ias > 0 {
        if m.aura_ias.is_empty() {
            m.aura_ias = vec![owner.aura_ias; len];
        } else {
            for v in &mut m.aura_ias {
                *v = (*v).max(owner.aura_ias);
            }
        }
    }
    if owner.aura_ar_pct > 0 {
        if m.aura_ar_pct.is_empty() {
            m.aura_ar_pct = vec![owner.aura_ar_pct; len];
        } else {
            for v in &mut m.aura_ar_pct {
                *v += owner.aura_ar_pct;
            }
        }
    }
    if owner.aura_ele_res > 0 {
        if m.aura_ele_res.is_empty() {
            m.aura_ele_res = vec![owner.aura_ele_res; len];
        } else {
            for v in &mut m.aura_ele_res {
                *v += owner.aura_ele_res;
            }
        }
    }
}

/// Request parameters for mercenary optimization.
#[derive(Debug, Clone)]
pub struct MercOptimizeOptions<'a> {
    pub build: &'a str,
    pub limit: usize,
    pub keep_gear: KeepGearSpec,
    /// Optional owner `--right-skill` override for party aura detection (e.g. `concentration`, `fanaticism`).
    pub right_skill: Option<SkillOverride>,
    /// Optional mercenary archetype override (`--merc-type`, e.g. `act5-frenzy`, `act2-prayer`).
    pub merc_type: Option<MercType>,
    /// Optional explicit target count override (`None` uses 5 for pack Survival/Aura, 1 for Boss/DPS).
    pub targets: Option<i32>,
    pub target_type: Option<TargetType>,
    /// Optional named boss / target profile (e.g. `mephisto` for 0% drain effectiveness).
    pub target: Option<MercTarget>,
    pub required_auras: u32,
    pub overrides: Option<&'a ConstraintOverrides>,
    pub level_override: Option<i32>,
    pub include_procs: bool,
    pub palette: Palette,
    pub show_id: bool,
}

impl Default for MercOptimizeOptions<'_> {
    fn default() -> Self {
        Self {
            build: "all",
            limit: 3,
            keep_gear: KeepGearSpec::None,
            right_skill: None,
            merc_type: None,
            targets: None,
            target_type: None,
            target: None,
            required_auras: 0,
            overrides: None,
            level_override: None,
            include_procs: true,
            palette: Palette::plain(),
            show_id: false,
        }
    }
}

/// Build base [`BuildConstraints`] for a mercenary archetype (Act 2, Act 5 Frenzy, or Act 5 2H).
pub fn build_merc_baseline(
    char_data: &D2SStruct,
    base: &MercenaryBaseStats,
    merc_kind: crate::extract_props::MercKind,
    keep_gear: &KeepGearSpec,
    targets: i32,
    target_type: TargetType,
    mode: SearchMode,
) -> Result<BuildConstraints, ProfileError> {
    use crate::extract_props::MercKind;

    let diff = current_difficulty(char_data);
    let penalty = difficulty_resist_penalty(char_data, Some(diff));
    let monster = synthesize_monster_stats(diff, target_type, base.level);
    let gear_policy = resolve_fixed_gear(keep_gear)?;

    // Act 2 and Act 5 mercs have equal innate Fire/Cold/Light/Poison resistances in hireling.txt.
    let net_base_res = base.resistances.fire + penalty;
    let (char_class, offense, skills) = match merc_kind {
        MercKind::Act2 => (
            CharClass::Act2Merc,
            OffenseProfile::Jab,
            build_act2_merc_skill_model(base),
        ),
        MercKind::Act5Frenzy => (
            CharClass::Act5FrenzyMerc,
            OffenseProfile::Frenzy,
            build_act5_frenzy_merc_skill_model(base),
        ),
        MercKind::Act5TwoHand => (
            CharClass::Act5TwoHandMerc,
            OffenseProfile::Bash,
            build_act5_twohand_merc_skill_model(base),
        ),
    };

    Ok(BuildConstraints {
        min_fcr: 0,
        min_fhr: 0,
        min_fr: -100,
        min_lr: -100,
        min_cr: -100,
        min_pr: -100,
        max_charm_slots: 0,
        mode,
        limit: 3,
        gear_policy,
        offense,
        character: CharacterStats {
            char_class,
            char_level: base.level,
            base_life: base.hp,
            base_mana: 0,
            base_str: base.strength,
            base_dex: base.dexterity,
            base_ar: base.ar,
            base_defense: base.defense,
            base_phys_2x: Half::from_raw(base.dmg_min + base.dmg_max),
            base_hell_res: net_base_res,
            enemy_ele_res_penalty: 0,
            enemy_def_pct: 0,
            base_max_fr: 0,
            base_max_lr: 0,
            base_max_cr: 0,
            base_max_pr: 0,
            base_pdr_pct: 0,
            bo_base_bonus: 0,
            use_bo: false,
            respec_stat_budget: -1,
            start_str: 0,
            start_dex: 0,
            start_vit: 0,
            start_ene: 0,
            zero_vit_life: 0,
        },
        target: TargetProfile {
            targets: targets.max(1),
            target_type,
            target_def: monster.target_def,
            target_ar: monster.target_ar,
            target_lvl: monster.target_lvl,
            target_hp: monster.target_hp,
            leech_eff_pct: difficulty_leech_eff_pct(diff),
            target_phys_res: 0,
            target_cold_res: 0,
            cold_immune_pct: 0,
            target_light_res: 0,
            target_block_pct: 0,
            boss_dmg_mult_pct: if target_type == TargetType::Boss {
                hireling_boss_dmg_mult_pct(diff)
            } else {
                100
            },
            ..TargetProfile::default()
        },
        skills,
        ..BuildConstraints::default()
    })
}

/// Build base [`BuildConstraints`] for an Act 2 Desert Mercenary.
pub fn build_act2_merc_baseline(
    char_data: &D2SStruct,
    base: &MercenaryBaseStats,
    keep_gear: &KeepGearSpec,
    targets: i32,
    target_type: TargetType,
    mode: SearchMode,
) -> Result<BuildConstraints, ProfileError> {
    build_merc_baseline(
        char_data,
        base,
        crate::extract_props::MercKind::Act2,
        keep_gear,
        targets,
        target_type,
        mode,
    )
}

/// Resolve a mercenary build expression (`all`, `survival`, `boss`, `dps`, `aura`, `infinity`, `leveling`, comma-separated)
/// into concrete [`SocketPreset`] entries (used by both `optimize merc` and `optimize socket --merc`).
pub fn resolve_merc_presets(
    char_data: &D2SStruct,
    resolver: &GameDataResolver<'_>,
    base: &MercenaryBaseStats,
    opts: &MercOptimizeOptions<'_>,
) -> Result<Vec<SocketPreset>, ProfileError> {
    let merc_kind = opts
        .merc_type
        .map_or_else(|| merc_kind_from_base(base), MercType::merc_kind);
    let equipped_auras = if opts.merc_type.is_some() && merc_kind.is_act5() {
        0
    } else {
        detect_merc_equipped_auras(char_data, resolver)
    };
    let diff = current_difficulty(char_data);
    let diff_name = diff.to_string();

    let raw_expr = opts.build.trim();
    let names: Vec<String> = if raw_expr.is_empty() || raw_expr.eq_ignore_ascii_case("all") {
        let mut v = Vec::with_capacity(5);
        v.push("survival".to_owned());
        v.push("dps".to_owned());
        if opts.required_auras != 0 || equipped_auras != 0 {
            v.push("aura".to_owned());
        }
        if !merc_kind.is_act5()
            && opts.required_auras == 0
            && (equipped_auras & merc_aura::CONVICTION) == 0
        {
            v.push("infinity".to_owned());
        }
        v.push("leveling".to_owned());
        v
    } else {
        raw_expr
            .split(',')
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect()
    };

    let atk_name = match merc_kind {
        crate::extract_props::MercKind::Act5Frenzy => "Frenzy",
        crate::extract_props::MercKind::Act5TwoHand => "Bash",
        crate::extract_props::MercKind::Act2 => "Jab",
    };
    let owner_ctx = detect_owner_merc_context(char_data, resolver, opts.right_skill);

    let mut presets = Vec::with_capacity(names.len());
    for name in names {
        let (title_base, mode, default_target, default_min_ll, preset_auras, force_keep_weapon) =
            match name.as_str() {
                "survival" | "tank" => (
                    "Merc Survival / Tank (Max Res, Leech, PDR%, CBF, Life)".to_owned(),
                    SearchMode::Survival,
                    TargetType::Champion,
                    0,
                    opts.required_auras,
                    false,
                ),
                "boss" => (
                    "Merc Boss Tank / Lockdown (Res, Slow, PDR%, CBF, Life)".to_owned(),
                    SearchMode::Survival,
                    TargetType::Boss,
                    0,
                    opts.required_auras,
                    false,
                ),
                "dps" => (
                    if opts.target.is_some_and(|t| t.leech_eff_pct(diff) == 0) {
                        format!("Merc DPS ({atk_name} IAS, Weapon DPS, CB, DS)")
                    } else {
                        format!("Merc DPS ({atk_name} IAS, Weapon DPS, CB, DS, LL>=5%)")
                    },
                    SearchMode::Leveling,
                    TargetType::Boss,
                    5,
                    opts.required_auras,
                    false,
                ),
                "aura" | "utility" => {
                    let eff_auras = if opts.required_auras != 0 {
                        opts.required_auras
                    } else {
                        equipped_auras
                    };
                    if eff_auras != 0 {
                        let aura_names = merc_aura::format_mask(eff_auras).join(" + ");
                        (
                            format!("Merc Utility / Aura ({aura_names} + Survival)"),
                            SearchMode::Survival,
                            TargetType::Champion,
                            0,
                            eff_auras,
                            false,
                        )
                    } else {
                        (
                            "Merc Utility (Keep Weapon + Survival)".to_owned(),
                            SearchMode::Survival,
                            TargetType::Champion,
                            0,
                            0,
                            true,
                        )
                    }
                }
                "infinity" | "conviction" => {
                    let eff_auras = opts.required_auras | merc_aura::CONVICTION;
                    let aura_names = merc_aura::format_mask(eff_auras).join(" + ");
                    (
                        format!("Merc Utility / Aura ({aura_names} + Survival)"),
                        SearchMode::Survival,
                        TargetType::Champion,
                        0,
                        eff_auras,
                        false,
                    )
                }
                "leveling" | "level" => (
                    if opts.target.is_some_and(|t| t.leech_eff_pct(diff) == 0) {
                        format!("Merc Leveling (Balanced Resists & {atk_name} DPS)")
                    } else {
                        format!("Merc Leveling (Balanced Resists, {atk_name} DPS, LL>=5%)")
                    },
                    SearchMode::LevelingRes,
                    TargetType::Champion,
                    5,
                    opts.required_auras,
                    false,
                ),
                other => {
                    return Err(ProfileError::Merc(MercError::UnknownPreset {
                        raw: other.to_owned(),
                    }));
                }
            };

        let target_type = opts.target_type.unwrap_or_else(|| {
            if opts.target.is_some_and(MercTarget::is_boss) {
                TargetType::Boss
            } else {
                default_target
            }
        });
        let eff_targets = opts.targets.unwrap_or(match (mode, target_type) {
            (SearchMode::Survival, TargetType::Boss) => 1,
            (SearchMode::Survival, _) => 5,
            _ => 1,
        });
        let mut bc = build_merc_baseline(
            char_data,
            base,
            merc_kind,
            &opts.keep_gear,
            eff_targets,
            target_type,
            mode,
        )?;
        apply_owner_aura_to_skill_model(&mut bc.skills, &owner_ctx);
        if owner_ctx.forbids_life_tap_override {
            bc.no_life_tap_override = true;
        }
        if let Some(mt) = opts.target {
            bc.target.leech_eff_pct = mt.leech_eff_pct(diff);
            bc.target.target_phys_res = mt.phys_res_pct(diff);
            bc.target.target_block_pct = mt.block_pct(diff);
            if diff == Difficulty::Hell
                && let Some(hlvl) = mt.hell_level()
            {
                bc.target.target_lvl = hlvl;
            }
        }
        bc.limit = opts.limit;
        bc.min_ll = if bc.target.leech_eff_pct == 0 {
            0
        } else {
            default_min_ll
        };
        bc.required_auras = preset_auras;
        if force_keep_weapon && bc.gear_policy == GearPolicy::Free {
            let wep_slot = if merc_kind.is_dual_wield() {
                Slot::Weapon
            } else {
                Slot::Weapon2h
            };
            bc.gear_policy = GearPolicy::Fixed(vec![wep_slot]);
        }

        let mut title = title_base;
        let target_label = if let Some(mt) = opts.target {
            let count_tag = if eff_targets > 1 {
                format!(" x{eff_targets}")
            } else {
                String::new()
            };
            let mut extras = Vec::new();
            if bc.target.target_phys_res != 0 {
                extras.push(format!("PR {}%", bc.target.target_phys_res));
            }
            if bc.target.target_block_pct > 0 {
                extras.push(format!("Block {}%", bc.target.target_block_pct));
            }
            if bc.target.boss_dmg_mult_pct < 100 {
                extras.push(format!("Merc {}%", bc.target.boss_dmg_mult_pct));
            }
            extras.push(format!("Drain {}%", bc.target.leech_eff_pct));
            format!(
                "{diff} {mt} Lv{}{count_tag}, {}",
                bc.target.target_lvl,
                extras.join(", ")
            )
        } else {
            let kind = match target_type {
                TargetType::Boss => "Boss",
                TargetType::Champion => "Champion",
                TargetType::Trash => "Trash",
            };
            let count_tag = if eff_targets > 1 {
                format!(" x{eff_targets}")
            } else {
                String::new()
            };
            let merc_tag = if bc.target.boss_dmg_mult_pct < 100 {
                format!(", Merc {}%", bc.target.boss_dmg_mult_pct)
            } else {
                String::new()
            };
            format!(
                "{diff} {kind} Lv{}{count_tag}{merc_tag}",
                bc.target.target_lvl
            )
        };
        title = format!("{title} [{target_label}]");
        if let Some(ov) = opts.overrides {
            ov.apply_to(&mut bc);
            let tags = ov.summary_tags();
            if !tags.is_empty() {
                title = format!("{title} [{}]", tags.join(", "));
            }
        }
        if opts.required_auras != 0 && !matches!(name.as_str(), "aura" | "utility") {
            let aura_names = merc_aura::format_mask(opts.required_auras).join("+");
            title = format!("{title} [Aura: {aura_names}]");
        }

        presets.push(SocketPreset {
            title,
            constraints: bc,
            diff_name: diff_name.clone(),
            uber_mc_boss: crate::uber_mc::UberMcBoss::Mephisto,
        });
    }

    Ok(presets)
}

fn format_merc_header(
    char_data: &D2SStruct,
    resolver: &GameDataResolver<'_>,
    base: &MercenaryBaseStats,
    merc_type: Option<MercType>,
    owner_ctx: &OwnerMercContext,
    include_procs: bool,
    palette: &Palette,
) -> String {
    let ver = char_data.version.or_default_d2r();
    let ver_res = resolver.for_version(ver);
    let merc_kind = merc_type.map_or_else(|| merc_kind_from_base(base), MercType::merc_kind);
    let diff = current_difficulty(char_data);
    let penalty = difficulty_resist_penalty(char_data, Some(diff));
    let net_res = base.resistances.fire + penalty;

    let mut out = String::new();
    let head = merc_type.map_or_else(
        || {
            let merc_name = ver_res.get_localized_mercenary_name(
                char_data.merc_type_id(),
                usize::from(char_data.merc_name_id()),
            );
            let details = ver_res.get_localized_mercenary_details(char_data.merc_type_id());
            format!(
                "Mercenary: {merc_name} ({details}) | Owner: {}",
                char_data.char_name()
            )
        },
        |mt| {
            format!(
                "Mercenary: {} (synthesized via --merc-type) | Owner: {}",
                mt.display_name(),
                char_data.char_name()
            )
        },
    );
    let _ = writeln!(out, "{}", palette.paint(palette.option_header, &head));
    let skills_desc = match merc_kind {
        crate::extract_props::MercKind::Act2 => {
            let aura_desc = if base.skill_2.is_empty() {
                "None".to_owned()
            } else {
                format!("{} (Lv{})", base.skill_2, base.skill_2_lvl)
            };
            format!("Jab Lv{} | Aura: {aura_desc}", base.skill_1_lvl)
        }
        crate::extract_props::MercKind::Act5Frenzy => format!(
            "Frenzy Lv{} | Iron Skin Lv{} | Taunt Lv{}",
            base.skill_1_lvl, base.skill_2_lvl, base.skill_3_lvl
        ),
        crate::extract_props::MercKind::Act5TwoHand => format!(
            "Bash Lv{} | Stun Lv{} | Battle Cry Lv{}",
            base.skill_1_lvl, base.skill_2_lvl, base.skill_3_lvl
        ),
    };
    let _ = writeln!(
        out,
        "  Base Stats (Lv{}): {} {} | Str {} | Dex {} | AR {} | Def {} | Base {} Res {}% | {skills_desc}",
        base.level,
        palette.paint(palette.life, "HP"),
        base.hp,
        base.strength,
        base.dexterity,
        base.ar,
        base.defense,
        diff,
        net_res,
    );
    if let Some(ref aura_label) = owner_ctx.aura_label {
        let lt_note = if owner_ctx.forbids_life_tap_override {
            " | Life Tap override guard active"
        } else {
            ""
        };
        let _ = writeln!(out, "  Owner Aura: {aura_label}{lt_note}");
    }
    if merc_type.is_none()
        && let Some(merc_items) = &char_data.mercenary.items
        && !merc_items.items.is_empty()
    {
        let names: Vec<String> = merc_items
            .items
            .iter()
            .map(|it| {
                let mut name = get_item_display_name(it, &ver_res);
                if it.is_ethereal() && !name.ends_with(" (eth)") {
                    name.push_str(" (eth)");
                }
                palette.item_name(
                    &name,
                    map_item_rarity(it.quality(None)),
                    it.is_runeword(),
                    it.is_ethereal(),
                )
            })
            .collect();
        let _ = writeln!(out, "  Equipped: {}", names.join(" | "));
    }
    if include_procs {
        let _ = writeln!(
            out,
            "  {}",
            palette.paint(
                palette.muted,
                "Procs: Fade (Treachery) & Chilling Armor (Fortitude) assumed active (--no-procs to disable)"
            )
        );
    } else {
        let _ = writeln!(
            out,
            "  {}",
            palette.paint(palette.muted, "Procs: disabled (--no-procs)")
        );
    }
    out
}

/// Formatting context for mercenary optimization reports.
#[derive(Clone, Copy, Debug)]
pub struct MercReportContext<'a> {
    pub diff_name: &'a str,
    pub char_class: CharClass,
    pub native_aura_name: &'a str,
    pub native_aura_base: i32,
    pub target_type: TargetType,
    pub required_flags: u32,
    pub palette: Palette,
    pub show_id: bool,
}

/// Format a single preset's Act 2 mercenary optimization results.
#[must_use]
pub fn format_merc_build_report(
    title: &str,
    results: &[BuildResult],
    diff_name: &str,
    native_aura_name: &str,
    native_aura_base: i32,
    target_type: TargetType,
    required_flags: u32,
) -> String {
    format_merc_build_report_styled(
        title,
        results,
        &MercReportContext {
            diff_name,
            char_class: CharClass::Act2Merc,
            native_aura_name,
            native_aura_base,
            target_type,
            required_flags,
            palette: Palette::plain(),
            show_id: false,
        },
    )
}

/// Format a single preset's mercenary optimization results with ANSI styling.
#[must_use]
pub fn format_merc_build_report_styled(
    title: &str,
    results: &[BuildResult],
    ctx: &MercReportContext<'_>,
) -> String {
    let &MercReportContext {
        diff_name,
        char_class,
        native_aura_name,
        native_aura_base,
        target_type,
        required_flags,
        palette,
        show_id,
    } = ctx;
    let mut out = String::new();
    let banner = format!("=== {title} ===");
    let _ = writeln!(out, "{}", palette.paint(palette.header, &banner));
    if results.is_empty() {
        let _ = writeln!(
            out,
            "  {}",
            palette.paint(
                palette.warn,
                "No feasible mercenary build found with current gear and constraints."
            )
        );
        return out;
    }

    let (atk_label, is_two_hit) = match char_class {
        CharClass::Act5FrenzyMerc => ("Frenzy", true),
        CharClass::Act5TwoHandMerc => ("Bash", false),
        _ => ("Jab", true),
    };

    for (idx, res) in results.iter().enumerate() {
        let fhr_frames = char_class.fhr_bp_and_frames(res.fhr_bp).1;
        let frame_desc = if is_two_hit {
            format!(
                "{:.1} fpa / {}f {atk_label}",
                f64::from(res.ias_frames) / 2.0,
                res.ias_frames
            )
        } else {
            format!("{}f {atk_label}", res.ias_frames)
        };
        let aura_str = if !native_aura_name.is_empty() && native_aura_base > 0 {
            format!(
                " | {} Lv{}",
                native_aura_name,
                native_aura_base + res.skills
            )
        } else {
            String::new()
        };

        let opt_head = format!("Option {}:", idx + 1);
        let skill_label = if matches!(
            char_class,
            CharClass::Act5FrenzyMerc | CharClass::Act5TwoHandMerc
        ) {
            "Skills"
        } else {
            "All Skills"
        };
        let _ = writeln!(
            out,
            "\n{} {} {skill_label}{aura_str} | {} {} | {atk_label} DPS {:.0} (raw {:.0}, AR {}, CTH {}%)",
            palette.paint(palette.option_header, &opt_head),
            palette.paint(palette.skill, &format!("+{}", res.skills)),
            palette.paint(palette.life, "HP"),
            res.life_no_bo,
            res.dps,
            res.raw_dps,
            res.ar,
            res.cth,
        );
        let _ = writeln!(
            out,
            "  {} Res: {} {} {} {}",
            diff_name,
            palette.res_token('F', palette.res_fire, res.fr, res.fr_raw),
            palette.res_token('L', palette.res_light, res.lr, res.lr_raw),
            palette.res_token('C', palette.res_cold, res.cr, res.cr_raw),
            palette.res_token('P', palette.res_poison, res.pr, res.pr_raw),
        );
        let slow_cap = target_type.slow_target_cap();
        let slow_str = if res.slow_target_pct > slow_cap {
            format!(" | Slow {}%({}%)", slow_cap, res.slow_target_pct)
        } else if res.slow_target_pct > 0 {
            format!(" | Slow {}%", res.slow_target_pct)
        } else {
            String::new()
        };
        let regen_str = if res.regen_hps > 0.0 {
            format!(" | Regen {:.0} HP/s", res.regen_hps)
        } else {
            String::new()
        };
        let cbf_styled = if res.cbf {
            palette.paint(palette.good, "Yes")
        } else {
            palette.paint(palette.warn, "No")
        };
        let _ = writeln!(
            out,
            "  Combat: IAS {}% (BP {}%, {frame_desc}) | CB {}% | LL {}% (~{:.0} HP/s){regen_str} | PDR {}% | CBF {cbf_styled}{slow_str} | FHR {}% (BP {}%, {}f) | Def {} (Enemy CTH {}%)",
            res.ias,
            res.ias_bp,
            res.cb,
            res.life_leech,
            res.leech_hps,
            res.pdr_pct,
            res.fhr,
            res.fhr_bp,
            fhr_frames,
            res.defense,
            res.enemy_cth,
        );

        let equipped_aura_mask: u32 = res.items.iter().fold(0, |acc, it| acc | it.stats.aura_mask);
        if equipped_aura_mask != 0 {
            let names = merc_aura::format_mask(equipped_aura_mask);
            let _ = writeln!(out, "  Item Auras: {}", names.join(", "));
        }
        if required_flags != 0 && res.gear_flags != 0 {
            let names = engine::gear_flag::format_mask(res.gear_flags);
            if !names.is_empty() {
                let _ = writeln!(out, "  Flags: {}", names.join(", "));
            }
        }

        let _ = writeln!(out, "  Gear:");
        let mut wep_idx = 0usize;
        for item in &res.items {
            if item.is_empty() {
                continue;
            }
            if !matches!(
                item.slot,
                Slot::Weapon | Slot::Weapon2h | Slot::Helm | Slot::Armor
            ) {
                continue;
            }
            let slot_label = match item.slot {
                Slot::Weapon => {
                    wep_idx += 1;
                    if wep_idx == 1 { "weapon1" } else { "weapon2" }
                }
                Slot::Weapon2h => "weapon",
                Slot::Helm => "helm",
                Slot::Armor => "armor",
                other => other.as_str(),
            };
            let styled_name =
                palette.item_name(&item.name, item.rarity, item.is_runeword, item.is_ethereal);
            let id_suffix = if show_id && item.guid != 0 {
                let tag = format!("[{}]", crate::common::format_item_id(item.guid));
                format!(" {}", palette.paint(palette.muted, &tag))
            } else {
                String::new()
            };
            let _ = writeln!(
                out,
                "    {slot_label:8}: {styled_name} {}{id_suffix}",
                palette.loc_brackets(&item.loc)
            );
        }
    }
    out
}

/// Filter `items` for a preset whose `gear_policy` locks `Slot::Weapon2h` (e.g. `-b aura` fallback)
/// when the caller did not already filter via `--keep-gear`.
#[must_use]
pub fn filter_items_for_merc_preset(
    items: &[ItemSpec],
    primary_char: &D2SStruct,
    preset: &SocketPreset,
    keep_gear: &KeepGearSpec,
) -> Option<Vec<ItemSpec>> {
    if matches!(keep_gear, KeepGearSpec::None)
        && let GearPolicy::Fixed(ref slots) = preset.constraints.gear_policy
        && slots.len() == 1
        && slots[0].is_weapon()
    {
        let locked_slot = slots[0];
        let merc_loc = format!("{} Merc Equipped", primary_char.char_name());
        return Some(
            items
                .iter()
                .filter(|it| it.slot != locked_slot || it.loc == merc_loc)
                .cloned()
                .collect(),
        );
    }
    None
}

/// Drop the auto-added `infinity` preset from `all` when no item in `items` grants Conviction
/// (used by `optimize merc` and `optimize craft --merc`, which cannot synthesize Infinity).
pub fn drop_unowned_auto_infinity(
    presets: &mut Vec<SocketPreset>,
    build_expr: &str,
    required_auras: u32,
    items: &[ItemSpec],
) {
    let raw = build_expr.trim();
    if !(raw.is_empty() || raw.eq_ignore_ascii_case("all")) || required_auras != 0 {
        return;
    }
    if items
        .iter()
        .any(|it| (it.stats.aura_mask & merc_aura::CONVICTION) != 0)
    {
        return;
    }
    presets.retain(|p| p.constraints.required_auras != merc_aura::CONVICTION);
}

/// Run mercenary optimization across all resolved presets and return formatted reports.
pub fn run_merc_optimize(
    inputs: OptimizeInputs<'_>,
    items: &[ItemSpec],
    opts: &MercOptimizeOptions<'_>,
) -> Result<Vec<String>, ProfileError> {
    let (base, _merc_kind) = resolve_merc_base_stats(
        inputs.primary,
        &inputs.resolver,
        opts.merc_type,
        opts.level_override,
    )?;
    let owner_ctx = detect_owner_merc_context(inputs.primary, &inputs.resolver, opts.right_skill);
    let mut presets = resolve_merc_presets(inputs.primary, &inputs.resolver, &base, opts)?;
    drop_unowned_auto_infinity(&mut presets, opts.build, opts.required_auras, items);

    let mut reports = Vec::with_capacity(presets.len() + 1);
    reports.push(format_merc_header(
        inputs.primary,
        &inputs.resolver,
        &base,
        opts.merc_type,
        &owner_ctx,
        opts.include_procs,
        &opts.palette,
    ));

    let explicit_min_ll = opts.overrides.and_then(|ov| ov.min_ll).is_some();
    for mut preset in presets {
        let filtered_opt =
            filter_items_for_merc_preset(items, inputs.primary, &preset, &opts.keep_gear);
        let preset_items = filtered_opt.as_deref().unwrap_or(items);
        let mut res = optimize_builds_core(preset_items, &[], &preset.constraints)?;
        if res.is_empty() && !explicit_min_ll && preset.constraints.min_ll > 0 {
            preset.constraints.min_ll = 0;
            res = optimize_builds_core(preset_items, &[], &preset.constraints)?;
            if !res.is_empty() {
                preset.title = format!("{} [fallback: LL>=0%]", preset.title);
            }
        }
        reports.push(format_merc_build_report_styled(
            &preset.title,
            &res,
            &MercReportContext {
                diff_name: &preset.diff_name,
                char_class: preset.constraints.character.char_class,
                native_aura_name: &base.skill_2,
                native_aura_base: base.skill_2_lvl,
                target_type: preset.constraints.target.target_type,
                required_flags: preset.constraints.required_flags,
                palette: opts.palette,
                show_id: opts.show_id,
            },
        ));
    }

    Ok(reports)
}

/// Options for synthesizing theoretical runewords and uniques into the mercenary item pool.
#[derive(Debug, Clone, Copy, Default)]
pub struct MercTheoreticalOptions {
    pub theoretical_runes: bool,
    pub theoretical_bases: bool,
    pub theoretical_unique: bool,
    pub max_rolls: bool,
}

/// Synthesize theoretical runewords (into theoretical bases) and/or theoretical uniques for
/// joint multi-slot mercenary optimization (`optimize merc --theoretical ...`).
#[must_use]
pub fn synthesize_merc_theoretical_items(
    resolver: GameDataResolver<'_>,
    version: d2savior_core::versions::SaveVersion,
    formulas: &crate::skill_tables::SkillFormulas,
    ctx: &ExtractionContext,
    kept_slots: &std::collections::BTreeSet<&'static str>,
    opts: MercTheoreticalOptions,
) -> Vec<ItemSpec> {
    use std::collections::HashMap;

    use crate::extract::{ExtractEnv, ExtractedSpec, ItemToSpecOptions, item_to_spec};
    use crate::socket_candidates::{synthesize_theoretical_bases, synthesize_theoretical_uniques};

    let mut out = Vec::new();
    let mut set_group_ids = HashMap::new();
    let mut global_set_cache = HashMap::new();
    let ver_res = resolver.for_version(version);
    let extract_env = ExtractEnv {
        resolver: &ver_res,
        formulas,
        version,
        ctx,
    };

    if opts.theoretical_runes || opts.theoretical_bases {
        let empty_counts = HashMap::new();
        let bases = synthesize_theoretical_bases(
            ver_res,
            version,
            ctx,
            kept_slots,
            &empty_counts,
            &empty_counts,
            true,
            true,
        );
        for sb in &bases {
            let code = sb.item.code_str().trim().to_ascii_lowercase();
            let Some(item_info) = ver_res.data().get_item(code.as_str()) else {
                continue;
            };
            let item_type = item_info.item_class.trim().to_ascii_lowercase();
            for rw in &ver_res.data().active_runewords {
                if rw.rune_codes.len() != usize::from(sb.sockets) || rw.itypes.is_empty() {
                    continue;
                }
                if !rw
                    .itypes
                    .iter()
                    .any(|t| ver_res.is_descendant(&item_type, t))
                    || rw
                        .etypes
                        .iter()
                        .any(|t| ver_res.is_descendant(&item_type, t))
                {
                    continue;
                }
                let rw_lvlreq = rw
                    .rune_codes
                    .iter()
                    .map(|rc| {
                        ver_res
                            .data()
                            .get_item(rc.as_str())
                            .map_or(0, |info| info.levelreq)
                    })
                    .max()
                    .unwrap_or(0);
                if rw_lvlreq > ctx.char_level {
                    continue;
                }
                let mut extra_props = Vec::new();
                for m in &rw.mods {
                    extra_props.extend(ver_res.set_mod_to_properties(m));
                }
                for rc in &rw.rune_codes {
                    extra_props.extend(ver_res.get_socket_properties_for_code(Some(&code), rc));
                }
                let loc_rw = ver_res.get_localized_runeword_name(rw.runeword_id);
                let rw_name = if loc_rw.is_empty() {
                    rw.name.as_str()
                } else {
                    loc_rw
                };
                let variant_name = format!("{rw_name} ({})", sb.base_name);
                let item_opts = ItemToSpecOptions {
                    skip_useful_check: true,
                    extra_props: &extra_props,
                    extra_levelreq: rw_lvlreq,
                    name_override: Some(&variant_name),
                    ignore_reqs: true,
                    ..ItemToSpecOptions::default()
                };
                if let Some(ExtractedSpec::Item(mut spec)) = item_to_spec(
                    &sb.item,
                    &sb.loc,
                    &extract_env,
                    Some(&mut set_group_ids),
                    Some(&mut global_set_cache),
                    &item_opts,
                ) {
                    spec.guid = 0;
                    spec.is_runeword = true;
                    out.push(*spec);
                }
            }
        }
    }

    if opts.theoretical_unique {
        let uniques =
            synthesize_theoretical_uniques(ver_res, version, ctx, kept_slots, opts.max_rolls);
        let ac_save_add = ver_res
            .data()
            .get_stat(StatId::ARMOR_CLASS)
            .map_or(10, |s| s.save_add);
        for su in uniques {
            let mut item = su.item;
            let code = item.code_str().trim().to_ascii_lowercase();
            // Mercenaries prefer ethereal copies of non-indestructible, non-nodurability uniques.
            let is_indestructible = su
                .extra_props
                .iter()
                .any(|p| p.stat_id == StatId::INDESTRUCTIBLE);
            let mut display_name = su.base_name.clone();
            if let Some(info) = ver_res.data().get_item(code.as_str())
                && !info.nodurability
                && !is_indestructible
                && !item.is_ethereal()
            {
                item.flags |= d2savior_core::item::ItemFlags::ETHEREAL;
                if let d2savior_core::item::ItemPayload::Item(ref mut ext) = item.payload
                    && let Some(ref mut tsi) = ext.type_specific_info
                    && let Some(ref mut def) = tsi.defence
                {
                    let base_ac = (*def as i32 - ac_save_add).max(0);
                    let eth_ac = (base_ac * 3) / 2;
                    *def = (eth_ac + ac_save_add).max(0) as u32;
                }
                display_name.push_str(" (eth)");
            }
            let item_opts = ItemToSpecOptions {
                skip_useful_check: true,
                extra_props: &su.extra_props,
                name_override: Some(&display_name),
                ignore_reqs: true,
                ..ItemToSpecOptions::default()
            };
            if let Some(ExtractedSpec::Item(mut spec)) = item_to_spec(
                &item,
                &su.loc,
                &extract_env,
                Some(&mut set_group_ids),
                Some(&mut global_set_cache),
                &item_opts,
            ) {
                spec.guid = 0;
                out.push(*spec);
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use d2savior_core::io::{D2iContent, load_d2i, load_d2s};
    use d2savior_core::loader::{FsDataSource, GameData};
    use d2savior_core::resolver::GameDataContext;

    use super::*;
    use crate::extract::{ExtractPoolOptions, extract_pool_with_context};
    use crate::skill_tables::SkillFormulas;
    use crate::socket_eval::{SocketQuestOptions, optimize_socket_quests};

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap()
    }

    #[test]
    fn validates_act2_merc_and_parses_auras() {
        let root = repo_root();
        let src = FsDataSource::new(root.join("data"));
        let ctx = GameDataContext::load(&src, "enUS").unwrap();
        let gd: &GameData = &ctx.game_data;

        let (sork, _) = load_d2s(root.join("tests/fixtures/sork.d2s"), gd).unwrap();
        let res = ctx.resolver(sork.version.or_default_d2r());
        let base = validate_act2_merc(&sork, &res, None).expect("sork has Act 2 merc");
        assert_eq!(base.act, 2);
        assert_eq!(base.level, 74);
        assert_eq!(base.skill_1, "Jab");
        assert_eq!(base.skill_2, "Holy Freeze");
        assert_eq!(
            detect_merc_equipped_auras(&sork, &res),
            merc_aura::MEDITATION
        );

        // Sorc.d2s has an Act 1 Rogue merc -> UnsupportedMercAct.
        let (sorc, _) = load_d2s(root.join("tests/fixtures/Sorc.d2s"), gd).unwrap();
        let res_sorc = ctx.resolver(sorc.version.or_default_d2r());
        assert!(matches!(
            validate_act2_merc(&sorc, &res_sorc, None),
            Err(MercError::UnsupportedMercAct { act: 1, .. })
        ));

        // mule_unique.d2s has no merc -> NoMercenary.
        let (mule, _) = load_d2s(root.join("tests/fixtures/mule_unique.d2s"), gd).unwrap();
        let res_mule = ctx.resolver(mule.version.or_default_d2r());
        assert!(matches!(
            validate_act2_merc(&mule, &res_mule, None),
            Err(MercError::NoMercenary { .. })
        ));

        // Aura parser accepts both aura names and runeword aliases.
        let mask = parse_required_auras(&["insight,cure".into(), "conviction".into()]).unwrap();
        assert_eq!(
            mask,
            merc_aura::MEDITATION | merc_aura::CLEANSING | merc_aura::CONVICTION
        );
        assert!(matches!(
            parse_required_auras(&["nonexistent".into()]),
            Err(MercError::UnknownAura { .. })
        ));
    }

    #[test]
    fn runs_merc_optimize_and_merc_socket_eval_on_sork_fixture() {
        let root = repo_root();
        let src = FsDataSource::new(root.join("data"));
        let ctx = GameDataContext::load(&src, "enUS").unwrap();
        let formulas = SkillFormulas::load(&src).unwrap();
        let (sork, _) = load_d2s(root.join("tests/fixtures/sork.d2s"), &ctx.game_data).unwrap();
        let (D2iContent::Stash(stash), _) = load_d2i(
            root.join("tests/fixtures/ModernSharedStashSoftCoreV2.d2i"),
            &ctx.game_data,
        )
        .unwrap() else {
            panic!("expected shared stash");
        };
        let stashes = [stash];
        let resolver = ctx.resolver(sork.version.or_default_d2r());
        let base = validate_act2_merc(&sork, &resolver, None).unwrap();
        let mctx = merc_extraction_context(&sork, base.level, true);

        let pool = extract_pool_with_context(
            &sork,
            &[],
            &stashes,
            resolver,
            &formulas,
            &ExtractPoolOptions {
                ctx: Some(&mctx),
                ..ExtractPoolOptions::default()
            },
        )
        .unwrap();
        assert!(pool.charms.is_empty(), "mercs must not extract charms");
        assert!(
            pool.items
                .iter()
                .all(|it| matches!(it.slot, Slot::Weapon2h | Slot::Helm | Slot::Armor)),
            "Act 2 merc pool must only contain weapon2h, helm, armor"
        );

        let reports = run_merc_optimize(
            OptimizeInputs {
                primary: &sork,
                extras: &[],
                stashes: &stashes,
                resolver,
                formulas: &formulas,
            },
            &pool.items,
            &MercOptimizeOptions::default(),
        )
        .unwrap();
        let joined = reports.join("\n");
        assert!(joined.contains("Mercenary: Waheed"));
        assert!(joined.contains("Merc Survival / Tank"));
        assert!(joined.contains("Merc DPS"));
        assert!(joined.contains("Merc Utility / Aura (Meditation + Survival)"));
        // sork fixture owns no Conviction item, so `optimize merc` skips auto-added `infinity` in `all`
        // (while `resolve_merc_presets` still includes it for `optimize socket --merc`).
        assert!(!joined.contains("Merc Utility / Aura (Conviction + Survival)"));
        assert!(joined.contains("Merc Leveling"));

        let all_presets =
            resolve_merc_presets(&sork, &resolver, &base, &MercOptimizeOptions::default()).unwrap();
        assert!(
            all_presets
                .iter()
                .any(|p| p.constraints.required_auras == merc_aura::CONVICTION),
            "`all` must include the Conviction utility preset for socket optimization"
        );

        // Explicit `infinity` / `conviction` preset alias requires Conviction (and merges extra auras).
        let inf_presets = resolve_merc_presets(
            &sork,
            &resolver,
            &base,
            &MercOptimizeOptions {
                build: "conviction",
                required_auras: merc_aura::CLEANSING,
                ..MercOptimizeOptions::default()
            },
        )
        .unwrap();
        assert_eq!(inf_presets.len(), 1);
        assert_eq!(
            inf_presets[0].constraints.required_auras,
            merc_aura::CONVICTION | merc_aura::CLEANSING
        );

        // Passing `--require-aura infinity` with `all` does not duplicate Conviction.
        let dedup_presets = resolve_merc_presets(
            &sork,
            &resolver,
            &base,
            &MercOptimizeOptions {
                build: "all",
                required_auras: merc_aura::CONVICTION,
                ..MercOptimizeOptions::default()
            },
        )
        .unwrap();
        let conv_count = dedup_presets
            .iter()
            .filter(|p| {
                p.title
                    .contains("Merc Utility / Aura (Conviction + Survival)")
            })
            .count();
        assert_eq!(conv_count, 1);

        let sock_report = optimize_socket_quests(
            &sork,
            &[],
            &stashes,
            resolver,
            &formulas,
            &SocketQuestOptions {
                build: "survival,dps",
                merc: true,
                ..SocketQuestOptions::default()
            },
        )
        .unwrap();
        assert!(sock_report.char_class.is_merc());
        assert!(
            sock_report
                .char_class
                .to_string()
                .contains("Act 2 Mercenary")
        );
        assert_eq!(sock_report.presets.len(), 2);
        assert!(sock_report.eligible_item_count > 0);
    }
}
