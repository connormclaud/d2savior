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
    detect_cta_bo_bonus, effective_char_level, resolve_fixed_gear, synthesize_monster_stats,
    validate_sorceress,
};
use crate::monsters::{MfRoutePreset, MonsterTable};
use crate::presets::{ConstraintOverrides, PresetError, resolve_build_expr};
use crate::respec::RespecBudget;
use crate::skill_tables::{
    DEFAULT_MAX_SKILL_BONUS, SkillFormulas, SkillOverride, resolve_sorc_cold_armor,
};

const BLIZZ_SYNERGY_SKILLS: [SkillId; 3] = [
    SkillId::ICE_BOLT,
    SkillId::ICE_BLAST,
    SkillId::GLACIAL_SPIKE,
];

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
    pub max_charm_slots: i32,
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
            max_charm_slots: 23,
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
    let (blizz_base_lvl, blizz_syn_pts, cm_base_lvl) = extract_blizz_base_skills(char_data);
    let sorc_dps = formulas.build_sorc_dps_tables(
        char_data,
        opts.left_skill,
        opts.right_skill,
        eff_targets,
        DEFAULT_MAX_SKILL_BONUS,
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
                let (r, hp, cr, pr, blk, mlvl) = rp.resolve(diff, monsters_ref, monster.target_hp);
                (Some(r), hp, cr, pr, blk, mlvl)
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
        skills: SkillModel::Caster(CasterSkillModel {
            blizz_base_lvl,
            blizz_syn_pts,
            cm_base_lvl,
            blizz_dmg: sorc_dps.blizz_dmg,
            filler_dmg: sorc_dps.filler_dmg,
            filler_is_aoe: sorc_dps.filler_is_aoe,
            cold_armor_kind: cold_armor.kind,
            cold_armor_base_lvl: cold_armor.base_lvl,
            ..CasterSkillModel::default()
        }),
        max_charm_slots: opts.max_charm_slots,
        gear_policy,
    };

    let mut out = Vec::with_capacity(resolved_presets.len());
    for preset in resolved_presets {
        let mode = preset.mode;
        let mut c = baseline.build_constraints(mode, opts.limit);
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
}
