//! Sorceress build preset profiles and constraints builder.

use std::path::Path;

use d2savior_core::constants::CLASS_SKILL_BASES;
use d2savior_core::d2s_struct::D2SStruct;
use d2savior_core::enums::{CharClass, SkillId};
use d2savior_core::resolver::GameDataResolver;
use d2savior_core::stash::SharedStash;
use d2savior_core::stats::{
    compute_anya_resist_bonus, current_difficulty, difficulty_resist_penalty,
};
use engine::{BuildConstraints, CasterSkillModel, CharacterStats, SkillModel, TargetProfile};
use thiserror::Error;

use crate::common::{
    CharacterBaseline, CommonError, FADE_PROC_ALL_RES, FADE_PROC_PDR_PCT, KeepGearSpec, TargetType,
    active_skill_bindings, detect_cta_bo_bonus, effective_char_level, resolve_fixed_gear,
    synthesize_monster_stats, validate_sorceress,
};
use crate::monsters::{MfRoutePreset, MonsterTable};
use crate::presets::{ConstraintOverrides, PresetError, resolve_build_expr};
use crate::respec::RespecBudget;
use crate::skill_tables::{
    DEFAULT_MAX_SKILL_BONUS, SkillFormulas, SkillOverride, resolve_sorc_cold_armor,
    sorc_filler_name,
};

const BLIZZ_SYNERGY_SKILLS: [SkillId; 3] = [
    SkillId::ICE_BOLT,
    SkillId::ICE_BLAST,
    SkillId::GLACIAL_SPIKE,
];

/// Sorceress elemental damage school.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SorcElement {
    Cold = 1,
    Lightning = 2,
    Fire = 3,
}

impl SorcElement {
    /// Numeric element tag matching `engine::CasterSkillModel::spell_element`.
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    /// Sorceress skill tab index (`0` = Fire, `1` = Lightning, `2` = Cold).
    #[must_use]
    pub const fn skill_tab(self) -> u8 {
        match self {
            Self::Fire => 0,
            Self::Lightning => 1,
            Self::Cold => 2,
        }
    }

    /// Corresponding Sorceress Mastery skill ID.
    #[must_use]
    pub const fn mastery_id(self) -> SkillId {
        match self {
            Self::Cold => SkillId::COLD_MASTERY,
            Self::Lightning => SkillId::LIGHTNING_MASTERY,
            Self::Fire => SkillId::FIRE_MASTERY,
        }
    }

    /// Corresponding Sunder Charm `ItemStatCost` ID (`187` Cold, `189` Fire, `190` Lightning).
    #[must_use]
    pub const fn sunder_stat_id(self) -> u16 {
        match self {
            Self::Cold => 187,
            Self::Fire => 189,
            Self::Lightning => 190,
        }
    }
}

/// Metadata for a recognized Sorceress offensive build specialization.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SorcSpecInfo {
    pub spec: &'static str,
    pub skill_id: SkillId,
    pub skill_name: &'static str,
    pub element: SorcElement,
    pub is_aoe: bool,
    pub cooldown_frames: i32,
    pub uses_light_fcr: bool,
    pub req_lvl: i32,
}

const SORC_SPECS: [SorcSpecInfo; 14] = [
    SorcSpecInfo {
        spec: "blizzard",
        skill_id: SkillId::BLIZZARD,
        skill_name: "Blizz",
        element: SorcElement::Cold,
        is_aoe: true,
        cooldown_frames: 45,
        uses_light_fcr: false,
        req_lvl: 24,
    },
    SorcSpecInfo {
        spec: "nova",
        skill_id: SkillId::NOVA,
        skill_name: "Nova",
        element: SorcElement::Lightning,
        is_aoe: true,
        cooldown_frames: 0,
        uses_light_fcr: false,
        req_lvl: 12,
    },
    SorcSpecInfo {
        spec: "lightning",
        skill_id: SkillId::LIGHTNING,
        skill_name: "Lightning",
        element: SorcElement::Lightning,
        is_aoe: true,
        cooldown_frames: 0,
        uses_light_fcr: true,
        req_lvl: 12,
    },
    SorcSpecInfo {
        spec: "chain-lightning",
        skill_id: SkillId::CHAIN_LIGHTNING,
        skill_name: "Chain Lightning",
        element: SorcElement::Lightning,
        is_aoe: true,
        cooldown_frames: 0,
        uses_light_fcr: true,
        req_lvl: 18,
    },
    SorcSpecInfo {
        spec: "fire-ball",
        skill_id: SkillId::FIRE_BALL,
        skill_name: "Fire Ball",
        element: SorcElement::Fire,
        is_aoe: true,
        cooldown_frames: 0,
        uses_light_fcr: false,
        req_lvl: 12,
    },
    SorcSpecInfo {
        spec: "meteor",
        skill_id: SkillId::METEOR,
        skill_name: "Meteor",
        element: SorcElement::Fire,
        is_aoe: true,
        cooldown_frames: 30,
        uses_light_fcr: false,
        req_lvl: 24,
    },
    SorcSpecInfo {
        spec: "frozen-orb",
        skill_id: SkillId::FROZEN_ORB,
        skill_name: "Frozen Orb",
        element: SorcElement::Cold,
        is_aoe: true,
        cooldown_frames: 25,
        uses_light_fcr: false,
        req_lvl: 30,
    },
    SorcSpecInfo {
        spec: "hydra",
        skill_id: SkillId::HYDRA,
        skill_name: "Hydra",
        element: SorcElement::Fire,
        is_aoe: true,
        cooldown_frames: 0,
        uses_light_fcr: false,
        req_lvl: 30,
    },
    SorcSpecInfo {
        spec: "fire-wall",
        skill_id: SkillId::FIRE_WALL,
        skill_name: "Fire Wall",
        element: SorcElement::Fire,
        is_aoe: true,
        cooldown_frames: 35,
        uses_light_fcr: false,
        req_lvl: 18,
    },
    SorcSpecInfo {
        spec: "charged-bolt",
        skill_id: SkillId::CHARGED_BOLT,
        skill_name: "Charged Bolt",
        element: SorcElement::Lightning,
        is_aoe: true,
        cooldown_frames: 0,
        uses_light_fcr: false,
        req_lvl: 1,
    },
    SorcSpecInfo {
        spec: "ice-blast",
        skill_id: SkillId::ICE_BLAST,
        skill_name: "Ice Blast",
        element: SorcElement::Cold,
        is_aoe: false,
        cooldown_frames: 0,
        uses_light_fcr: false,
        req_lvl: 6,
    },
    SorcSpecInfo {
        spec: "glacial-spike",
        skill_id: SkillId::GLACIAL_SPIKE,
        skill_name: "Glacial Spike",
        element: SorcElement::Cold,
        is_aoe: true,
        cooldown_frames: 0,
        uses_light_fcr: false,
        req_lvl: 18,
    },
    SorcSpecInfo {
        spec: "frost-nova",
        skill_id: SkillId::FROST_NOVA,
        skill_name: "Frost Nova",
        element: SorcElement::Cold,
        is_aoe: true,
        cooldown_frames: 0,
        uses_light_fcr: false,
        req_lvl: 6,
    },
    SorcSpecInfo {
        spec: "fire-bolt",
        skill_id: SkillId::FIRE_BOLT,
        skill_name: "Fire Bolt",
        element: SorcElement::Fire,
        is_aoe: false,
        cooldown_frames: 0,
        uses_light_fcr: false,
        req_lvl: 1,
    },
];

/// Look up [`SorcSpecInfo`] by canonical spec name.
#[must_use]
pub fn sorc_spec_info(spec: &str) -> Option<SorcSpecInfo> {
    SORC_SPECS.into_iter().find(|info| info.spec == spec)
}

/// Look up [`SorcSpecInfo`] by offensive [`SkillId`].
#[must_use]
pub fn sorc_spec_for_skill(skill_id: SkillId) -> Option<SorcSpecInfo> {
    SORC_SPECS
        .into_iter()
        .find(|info| info.skill_id == skill_id)
}

fn sorc_hard_pts(char_data: &D2SStruct, sid: SkillId) -> i32 {
    if !char_data.skills.is_valid() {
        return 0;
    }
    let sorc_base = CLASS_SKILL_BASES[usize::from(CharClass::Sorceress.raw())];
    sid.raw()
        .checked_sub(sorc_base)
        .and_then(|off| char_data.skills.skill_levels.get(usize::from(off)))
        .map_or(0, |&v| i32::from(v))
}

/// Infer the active Sorceress build specialization from `--left-skill` / `--right-skill`,
/// active in-game hotkeys, or allocated hard skill points.
#[must_use]
pub fn detect_sorc_spec(
    char_data: &D2SStruct,
    left_skill: Option<SkillOverride>,
    right_skill: Option<SkillOverride>,
) -> &'static str {
    let blizz_pts = sorc_hard_pts(char_data, SkillId::BLIZZARD);

    // 1. Explicit --right-skill override takes precedence for primary cast skill.
    if let Some(SkillOverride::Skill(rs)) = right_skill
        && let Some(info) = sorc_spec_for_skill(rs)
    {
        return info.spec;
    }
    // 2. Explicit --left-skill override selects the spec unless it is a Blizzard filler
    //    on an existing Blizzard Sorc with right-skill left unspecified.
    if let Some(SkillOverride::Skill(ls)) = left_skill
        && let Some(info) = sorc_spec_for_skill(ls)
    {
        let keep_blizz_filler =
            right_skill.is_none() && blizz_pts > 0 && sorc_filler_name(ls).is_some();
        if !keep_blizz_filler {
            return info.spec;
        }
    }

    // 3. In-game active skill bindings (requiring hard points in the bound skill).
    let (active_left, active_right) = active_skill_bindings(char_data);
    if right_skill.is_none()
        && let Some(info) = sorc_spec_for_skill(active_right)
        && sorc_hard_pts(char_data, info.skill_id) > 0
    {
        return info.spec;
    }
    if left_skill.is_none()
        && let Some(info) = sorc_spec_for_skill(active_left)
        && sorc_hard_pts(char_data, info.skill_id) > 0
    {
        let keep_blizz_filler =
            right_skill.is_none() && blizz_pts > 0 && sorc_filler_name(info.skill_id).is_some();
        if !keep_blizz_filler {
            return info.spec;
        }
    }

    // 4. Highest hard-point offensive Sorc skill (SORC_SPECS order breaks ties).
    let mut best_spec = "blizzard";
    let mut best_pts = 0;
    for info in SORC_SPECS {
        let pts = sorc_hard_pts(char_data, info.skill_id);
        if pts > best_pts {
            best_pts = pts;
            best_spec = info.spec;
        }
    }
    best_spec
}

/// Sorceress FCR breakpoint -> cast frames table.
pub const SORCERESS_FCR_FRAMES: [(i32, i32); 7] = [
    (0, 13),
    (9, 12),
    (20, 11),
    (37, 10),
    (63, 9),
    (105, 8),
    (200, 7),
];

/// Sorceress FHR breakpoint -> hit recovery frames table.
pub const SORCERESS_FHR_FRAMES: [(i32, i32); 11] = [
    (0, 15),
    (5, 14),
    (9, 13),
    (14, 12),
    (20, 11),
    (30, 10),
    (42, 9),
    (60, 8),
    (86, 7),
    (142, 6),
    (280, 5),
];

/// Sorceress FCR breakpoints (sorted ascending).
pub const SORCERESS_FCR_BPS: [i32; 7] = [0, 9, 20, 37, 63, 105, 200];
/// Sorceress FHR breakpoints (sorted ascending).
pub const SORCERESS_FHR_BPS: [i32; 11] = [0, 5, 9, 14, 20, 30, 42, 60, 86, 142, 280];

/// Errors returned while constructing Sorceress optimizer presets.
#[derive(Debug, Error)]
pub enum SorcPresetError {
    #[error(transparent)]
    Common(#[from] CommonError),
    #[error(transparent)]
    Preset(#[from] PresetError),
}

/// Options for [`select_sorc_presets`].
#[derive(Debug, Clone)]
pub struct SorcPresetOptions<'a> {
    pub build: &'a str,
    pub max_charm_slots: Option<i32>,
    pub limit: usize,
    pub bo_base_bonus: Option<i32>,
    pub keep_equipped: KeepGearSpec,
    pub targets: i32,
    pub target_type: TargetType,
    pub route: Option<MfRoutePreset>,
    pub monsters: Option<&'a MonsterTable>,
    pub left_skill: Option<SkillOverride>,
    pub right_skill: Option<SkillOverride>,
    pub overrides: Option<&'a ConstraintOverrides>,
    pub char_level_override: Option<i32>,
    pub respec: Option<RespecBudget>,
    pub user_presets_dir: Option<&'a Path>,
}

impl Default for SorcPresetOptions<'_> {
    fn default() -> Self {
        Self {
            build: "all",
            max_charm_slots: None,
            limit: 3,
            bo_base_bonus: None,
            keep_equipped: KeepGearSpec::None,
            targets: 1,
            target_type: TargetType::Champion,
            route: None,
            monsters: None,
            left_skill: None,
            right_skill: None,
            overrides: None,
            char_level_override: None,
            respec: None,
            user_presets_dir: None,
        }
    }
}

/// Return `(blizz_base_lvl, blizz_syn_pts, cm_base_lvl)` from character hard skill points.
#[must_use]
pub fn extract_blizz_base_skills(char_data: &D2SStruct) -> (i32, i32, i32) {
    if !char_data.skills.is_valid() {
        return (0, 0, 0);
    }
    let skills = &char_data.skills.skill_levels;
    let sorc_base = CLASS_SKILL_BASES[usize::from(CharClass::Sorceress.raw())];
    let get_pts = |sid: SkillId| -> i32 {
        sid.raw()
            .checked_sub(sorc_base)
            .and_then(|off| skills.get(usize::from(off)))
            .map_or(0, |&v| i32::from(v))
    };
    let blizz_base = get_pts(SkillId::BLIZZARD);
    let syn_pts: i32 = BLIZZ_SYNERGY_SKILLS.into_iter().map(get_pts).sum();
    let cm_base = get_pts(SkillId::COLD_MASTERY);
    (blizz_base, syn_pts, cm_base)
}

/// Select one or more Sorceress build preset profiles by expression.
pub fn select_sorc_presets(
    char_data: &D2SStruct,
    extra_chars: &[D2SStruct],
    stashes: &[SharedStash],
    resolver: GameDataResolver<'_>,
    formulas: &SkillFormulas,
    opts: &SorcPresetOptions<'_>,
) -> Result<Vec<(String, BuildConstraints)>, SorcPresetError> {
    validate_sorceress(char_data)?;
    let char_name = char_data.char_name();
    let resolved_presets = resolve_build_expr(
        opts.build,
        CharClass::Sorceress,
        opts.overrides,
        opts.user_presets_dir,
        Some(char_name.as_ref()),
    )?;

    let eff_level_override = match (opts.respec, opts.char_level_override) {
        (Some(r), None) => Some(r.char_level),
        (_, lvl) => lvl,
    };
    let char_level = eff_level_override.unwrap_or_else(|| effective_char_level(char_data));

    let diff = current_difficulty(char_data);
    let base_res =
        difficulty_resist_penalty(char_data, Some(diff)) + compute_anya_resist_bonus(char_data);

    let bo_base_bonus = opts.bo_base_bonus.unwrap_or_else(|| {
        detect_cta_bo_bonus(
            Some(char_data),
            extra_chars,
            stashes,
            resolver,
            Some(char_level),
            0,
        )
    });

    let eff_targets = opts.targets.max(1);
    let eff_target_type = opts
        .route
        .map_or(opts.target_type, MfRoutePreset::target_type);
    let spec_name = detect_sorc_spec(char_data, opts.left_skill, opts.right_skill);
    let spec_info = sorc_spec_info(spec_name).unwrap_or(SORC_SPECS[0]);
    let is_blizzard = spec_name == "blizzard";
    let sorc_dps = formulas.build_sorc_dps_tables(
        char_data,
        opts.left_skill,
        opts.right_skill,
        eff_targets,
        DEFAULT_MAX_SKILL_BONUS,
        Some(char_level),
    );
    let cold_armor = resolve_sorc_cold_armor(char_data);
    let monster = synthesize_monster_stats(diff, eff_target_type, char_level);
    let default_monsters = MonsterTable::default();
    let monsters_ref = opts.monsters.unwrap_or(&default_monsters);
    let (mf_route, target_hp, target_cold_res, target_phys_res, target_block_pct, mlvl_ov) =
        opts.route.map_or_else(
            || {
                let rp = match eff_target_type {
                    TargetType::Boss => MfRoutePreset::Boss,
                    TargetType::Champion => MfRoutePreset::Champion,
                    TargetType::Trash => MfRoutePreset::Trash,
                };
                (
                    None,
                    monster.target_hp,
                    rp.default_cold_res(diff),
                    0,
                    0,
                    None,
                )
            },
            |rp| {
                let (r, hp, er, pr, blk, mlvl) = rp.resolve_for_element(
                    diff,
                    monsters_ref,
                    monster.target_hp,
                    spec_info.element.as_u8(),
                );
                (Some(r), hp, er, pr, blk, mlvl)
            },
        );
    let gear_policy = resolve_fixed_gear(&opts.keep_equipped)?;

    let ps = &char_data.player_stats;
    let character = CharacterStats {
        char_class: engine::CharClass::Sorceress,
        char_level,
        base_life: opts
            .respec
            .map_or(ps.max_life() as i32, |r| r.zero_vit_life),
        base_mana: opts
            .respec
            .map_or(ps.max_mana() as i32, |r| r.zero_ene_mana),
        base_str: opts.respec.map_or(ps.strength() as i32, |r| r.start_str),
        base_dex: opts.respec.map_or(ps.dexterity() as i32, |r| r.start_dex),
        base_hell_res: base_res,
        bo_base_bonus,
        use_bo: bo_base_bonus > 0,
        respec_stat_budget: opts.respec.map_or(-1, |r| r.stat_budget),
        start_str: opts.respec.map_or(0, |r| r.start_str),
        start_dex: opts.respec.map_or(0, |r| r.start_dex),
        start_vit: opts.respec.map_or(0, |r| r.start_vit),
        start_ene: opts.respec.map_or(0, |r| r.start_ene),
        zero_vit_life: opts.respec.map_or(0, |r| r.zero_vit_life),
        ..CharacterStats::default()
    };

    let baseline = CharacterBaseline {
        character,
        target: TargetProfile {
            targets: eff_targets,
            target_type: eff_target_type,
            target_def: monster.target_def,
            target_ar: monster.target_ar,
            target_lvl: mlvl_ov.unwrap_or(monster.target_lvl),
            target_hp,
            leech_eff_pct: crate::merc::difficulty_leech_eff_pct(diff),
            target_phys_res,
            target_cold_res,
            target_block_pct,
            ..TargetProfile::default()
        },
        skills: SkillModel::Caster(if is_blizzard {
            CasterSkillModel {
                blizz_base_lvl: sorc_dps.blizz_base_lvl,
                blizz_syn_pts: sorc_dps.blizz_syn_pts,
                cm_base_lvl: sorc_dps.cm_base_lvl,
                blizz_dmg: sorc_dps.blizz_dmg,
                filler_dmg: sorc_dps.filler_dmg,
                filler_is_aoe: sorc_dps.filler_is_aoe,
                cold_armor_kind: cold_armor.kind,
                cold_armor_base_lvl: cold_armor.base_lvl,
                ..CasterSkillModel::default()
            }
        } else {
            CasterSkillModel {
                blizz_base_lvl: 0,
                blizz_syn_pts: 0,
                cm_base_lvl: sorc_dps.cm_base_lvl,
                spell_dmg: sorc_dps.spell_dmg,
                spell_mastery_pct: sorc_dps.spell_mastery_pct,
                spell_element: spec_info.element.as_u8(),
                spell_is_aoe: spec_info.is_aoe,
                spell_cooldown_frames: spec_info.cooldown_frames,
                spell_uses_light_fcr: spec_info.uses_light_fcr,
                cold_armor_kind: cold_armor.kind,
                cold_armor_base_lvl: cold_armor.base_lvl,
                ..CasterSkillModel::default()
            }
        }),
        max_charm_slots: opts
            .max_charm_slots
            .unwrap_or(crate::common::DEFAULT_CHARM_SLOTS),
        gear_policy,
    };

    let mut out = Vec::with_capacity(resolved_presets.len());
    for preset in resolved_presets {
        let mode = preset.mode;
        let mut c = baseline.build_constraints(mode, opts.limit);
        c.max_charm_slots = opts
            .max_charm_slots
            .or(preset.charm_slots)
            .unwrap_or(crate::common::DEFAULT_CHARM_SLOTS);
        if preset.fade_proc {
            c.character.base_hell_res += FADE_PROC_ALL_RES;
            c.character.base_pdr_pct += FADE_PROC_PDR_PCT;
        }
        preset.apply_to_constraints(&mut c);
        if let Some(r) = mf_route {
            c.mf_route = Some(r);
            c.target.target_type = eff_target_type;
        } else if mode == engine::SearchMode::Power
            && diff == d2savior_core::constants::Difficulty::Hell
        {
            // Hell Terror Zones / general power farming includes ~25% Cold Immune packs,
            // so Cold Sunder, Cold Mastery above Lv24, and gear -Cold Res (Doom/Facets) matter.
            c.target.cold_immune_pct = 25;
        }
        if mode == engine::SearchMode::Lk {
            c.lk_profile = Some(crate::monsters::lk_monster_stats(diff, opts.monsters));
        }
        let mut title = preset.title.unwrap_or(preset.name);
        if let Some(rp) = opts.route {
            title = format!("{title} [route: {}]", rp.as_str());
        }
        if eff_targets > 1 {
            title = format!("{title} [{eff_targets} targets]");
        }
        out.push((title, c));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use d2savior_core::io::load_d2s;
    use d2savior_core::loader::FsDataSource;
    use d2savior_core::resolver::GameDataContext;

    use super::*;

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn select_sorc_presets_on_sorc_fixture() {
        let root = repo_root();
        let data_dir = root.join("data");
        let source = FsDataSource::new(&data_dir);
        let ctx = GameDataContext::load(&source, "enUS").unwrap();
        let formulas = SkillFormulas::load(&source).unwrap();
        let (sorc, _) = load_d2s(root.join("tests/fixtures/Sorc.d2s"), &ctx.game_data).unwrap();
        let resolver = ctx.resolver(sorc.version);

        let profiles = select_sorc_presets(
            &sorc,
            &[],
            &[],
            resolver,
            &formulas,
            &SorcPresetOptions::default(),
        )
        .unwrap();
        assert!(profiles.len() >= 3);
        assert_eq!(
            profiles[0].1.character.char_class,
            engine::CharClass::Sorceress
        );

        let fade_ov = ConstraintOverrides {
            fade_proc: Some(true),
            ..ConstraintOverrides::default()
        };
        let fade_profiles = select_sorc_presets(
            &sorc,
            &[],
            &[],
            resolver,
            &formulas,
            &SorcPresetOptions {
                overrides: Some(&fade_ov),
                ..SorcPresetOptions::default()
            },
        )
        .unwrap();
        assert_eq!(
            fade_profiles[0].1.character.base_hell_res,
            profiles[0].1.character.base_hell_res + FADE_PROC_ALL_RES
        );
        assert_eq!(
            fade_profiles[0].1.character.base_pdr_pct,
            profiles[0].1.character.base_pdr_pct + FADE_PROC_PDR_PCT
        );
    }

    #[test]
    fn detect_and_select_sorc_respects_left_and_right_skill_overrides() {
        let root = repo_root();
        let data_dir = root.join("data");
        let source = FsDataSource::new(&data_dir);
        let ctx = GameDataContext::load(&source, "enUS").unwrap();
        let formulas = SkillFormulas::load(&source).unwrap();
        let (sorc, _) = load_d2s(root.join("tests/fixtures/Sorc.d2s"), &ctx.game_data).unwrap();
        let resolver = ctx.resolver(sorc.version);

        // tests/fixtures/Sorc.d2s is a Lv17 Charged Bolt (8) / Nova (6) Sorceress.
        assert_eq!(detect_sorc_spec(&sorc, None, None), "charged-bolt");

        // On a Blizzard Sorceress, default and Blizzard filler overrides keep "blizzard".
        let mut blizz_sorc = sorc.clone();
        let sorc_base = CLASS_SKILL_BASES[usize::from(CharClass::Sorceress.raw())];
        blizz_sorc.skills.skill_levels[usize::from(SkillId::CHARGED_BOLT.raw() - sorc_base)] = 0;
        blizz_sorc.skills.skill_levels[usize::from(SkillId::NOVA.raw() - sorc_base)] = 0;
        blizz_sorc.skills.skill_levels[usize::from(SkillId::BLIZZARD.raw() - sorc_base)] = 20;
        blizz_sorc.skills.skill_levels[usize::from(SkillId::ICE_BLAST.raw() - sorc_base)] = 20;
        blizz_sorc.skills.skill_levels[usize::from(SkillId::GLACIAL_SPIKE.raw() - sorc_base)] = 20;
        match blizz_sorc.header {
            d2savior_core::d2s_struct::HeaderVariant::V69(ref mut h) => {
                h.hotkeys.left_skill_1 = u32::from(SkillId::ICE_BLAST.raw());
                h.hotkeys.right_skill_1 = u32::from(SkillId::BLIZZARD.raw());
                h.char_level = 89;
            }
            d2savior_core::d2s_struct::HeaderVariant::Common(ref mut h) => {
                h.hotkeys.left_skill_1 = u32::from(SkillId::ICE_BLAST.raw());
                h.hotkeys.right_skill_1 = u32::from(SkillId::BLIZZARD.raw());
                h.char_level = 89;
            }
        }
        assert_eq!(detect_sorc_spec(&blizz_sorc, None, None), "blizzard");
        assert_eq!(
            detect_sorc_spec(
                &blizz_sorc,
                Some(SkillOverride::Skill(SkillId::ICE_BLAST)),
                None
            ),
            "blizzard"
        );
        assert_eq!(
            detect_sorc_spec(
                &blizz_sorc,
                Some(SkillOverride::Skill(SkillId::GLACIAL_SPIKE)),
                None
            ),
            "blizzard"
        );
        // Explicit disabling of right skill lets bound left-click Ice Blast become primary.
        assert_eq!(
            detect_sorc_spec(&blizz_sorc, None, Some(SkillOverride::Disabled)),
            "ice-blast"
        );
        assert_eq!(
            detect_sorc_spec(
                &blizz_sorc,
                Some(SkillOverride::Skill(SkillId::ICE_BLAST)),
                Some(SkillOverride::Disabled)
            ),
            "ice-blast"
        );
        // Non-Blizzard overrides select their respective specs.
        assert_eq!(
            detect_sorc_spec(&blizz_sorc, None, Some(SkillOverride::Skill(SkillId::NOVA))),
            "nova"
        );
        assert_eq!(
            detect_sorc_spec(
                &blizz_sorc,
                Some(SkillOverride::Skill(SkillId::LIGHTNING)),
                None
            ),
            "lightning"
        );
        assert_eq!(
            detect_sorc_spec(
                &blizz_sorc,
                None,
                Some(SkillOverride::Skill(SkillId::FIRE_BALL))
            ),
            "fire-ball"
        );
        assert_eq!(
            detect_sorc_spec(
                &blizz_sorc,
                None,
                Some(SkillOverride::Skill(SkillId::FROZEN_ORB))
            ),
            "frozen-orb"
        );

        // Nova override populates Lightning spell_dmg + mastery and clears blizz_dmg.
        let lvl89_sorc = blizz_sorc;
        let nova_profiles = select_sorc_presets(
            &lvl89_sorc,
            &[],
            &[],
            resolver,
            &formulas,
            &SorcPresetOptions {
                build: "power",
                right_skill: Some(SkillOverride::Skill(SkillId::NOVA)),
                char_level_override: Some(89),
                ..SorcPresetOptions::default()
            },
        )
        .unwrap();
        let nova_caster = nova_profiles[0].1.skills.caster().unwrap();
        assert!(nova_caster.blizz_dmg.is_empty());
        assert!(!nova_caster.spell_dmg.is_empty());
        assert!(!nova_caster.spell_mastery_pct.is_empty());
        assert_eq!(nova_caster.spell_element, SorcElement::Lightning.as_u8());
        assert!(!nova_caster.spell_uses_light_fcr);
        assert_eq!(nova_caster.cm_base_lvl, 0);

        // Lightning override enables Lightning FCR frame table (117%/194%).
        let light_profiles = select_sorc_presets(
            &lvl89_sorc,
            &[],
            &[],
            resolver,
            &formulas,
            &SorcPresetOptions {
                build: "power",
                left_skill: Some(SkillOverride::Skill(SkillId::LIGHTNING)),
                char_level_override: Some(89),
                ..SorcPresetOptions::default()
            },
        )
        .unwrap();
        let light_caster = light_profiles[0].1.skills.caster().unwrap();
        assert!(light_caster.spell_uses_light_fcr);
        assert_eq!(light_caster.spell_element, SorcElement::Lightning.as_u8());
        assert!(!light_caster.spell_dmg.is_empty());

        // Frozen Orb override keeps Cold Mastery & 25f cooldown, without Blizzard table.
        let orb_profiles = select_sorc_presets(
            &lvl89_sorc,
            &[],
            &[],
            resolver,
            &formulas,
            &SorcPresetOptions {
                build: "power",
                right_skill: Some(SkillOverride::Skill(SkillId::FROZEN_ORB)),
                char_level_override: Some(89),
                ..SorcPresetOptions::default()
            },
        )
        .unwrap();
        let orb_caster = orb_profiles[0].1.skills.caster().unwrap();
        assert!(orb_caster.blizz_dmg.is_empty());
        assert!(!orb_caster.spell_dmg.is_empty());
        assert_eq!(orb_caster.spell_element, SorcElement::Cold.as_u8());
        assert_eq!(orb_caster.spell_cooldown_frames, 25);
        assert!(orb_caster.cm_base_lvl > 0);

        // Explicit --right-skill blizzard on non-Blizzard Sorc populates synthetic Blizzard table.
        let blizz_on_cb = select_sorc_presets(
            &sorc,
            &[],
            &[],
            resolver,
            &formulas,
            &SorcPresetOptions {
                build: "power",
                right_skill: Some(SkillOverride::Skill(SkillId::BLIZZARD)),
                char_level_override: Some(89),
                ..SorcPresetOptions::default()
            },
        )
        .unwrap();
        let blizz_caster = blizz_on_cb[0].1.skills.caster().unwrap();
        assert!(!blizz_caster.blizz_dmg.is_empty());
        assert_eq!(blizz_caster.blizz_base_lvl, 20);
        assert_eq!(blizz_caster.cm_base_lvl, 20);
    }

    #[test]
    fn select_sorc_presets_applies_preset_charm_slots_and_cli_override() {
        let root = repo_root();
        let data_dir = root.join("data");
        let source = FsDataSource::new(&data_dir);
        let ctx = GameDataContext::load(&source, "enUS").unwrap();
        let formulas = SkillFormulas::load(&source).unwrap();
        let (sorc, _) = load_d2s(root.join("tests/fixtures/Sorc.d2s"), &ctx.game_data).unwrap();
        let resolver = ctx.resolver(sorc.version);

        let multi = select_sorc_presets(
            &sorc,
            &[],
            &[],
            resolver,
            &formulas,
            &SorcPresetOptions {
                build: "power,lk",
                ..SorcPresetOptions::default()
            },
        )
        .unwrap();
        assert_eq!(multi.len(), 2);
        assert_eq!(
            multi[0].1.max_charm_slots,
            crate::common::DEFAULT_CHARM_SLOTS
        );
        assert_eq!(multi[1].1.max_charm_slots, 12);

        let overridden = select_sorc_presets(
            &sorc,
            &[],
            &[],
            resolver,
            &formulas,
            &SorcPresetOptions {
                build: "power,lk",
                max_charm_slots: Some(20),
                ..SorcPresetOptions::default()
            },
        )
        .unwrap();
        assert_eq!(overridden[0].1.max_charm_slots, 20);
        assert_eq!(overridden[1].1.max_charm_slots, 20);
    }
}
