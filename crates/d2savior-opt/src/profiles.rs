//! Per-class orchestration profiles for optimizer CLI execution and socket evaluation.

use std::path::Path;

use d2savior_core::d2s_struct::D2SStruct;
use d2savior_core::enums::CharClass;
use d2savior_core::resolver::GameDataResolver;
use d2savior_core::stash::SharedStash;
use d2savior_core::stats::{current_difficulty, difficulty_resist_penalty};
use engine::{BuildConstraints, CharmSpec, ItemSpec, optimize_builds_core};
use thiserror::Error;

use crate::common::{
    CommonError, KeepGearSpec, SUPPORTED_OPTIMIZER_CLASSES, TargetType, parse_difficulty,
    supported_classes_label,
};
use crate::leveling_probe::{LevelingProbeConfig, probe_leveling_opt1, uses_leveling_probe};
use crate::paladin::{
    PALADIN_FCR_BPS, PALADIN_FCR_FRAMES, PALADIN_FHR_BPS, PALADIN_FHR_FRAMES, PaladinError,
    PaladinOptions, build_paladin_baseline, build_paladin_preset_constraints,
    optimize_paladin_leveling, paladin_offense_profile, paladin_primary_skill_info,
};
use crate::presets::{ConstraintOverrides, PresetError, resolve_build_expr};
use crate::report::{ReportContext, format_build_report, format_paladin_leveling_report};
use crate::respec::RespecBudget;
use crate::skill_tables::{
    SkillFormulas, SkillOverride, resolve_sorc_filler_skill, sorc_filler_name,
};
use crate::sorc::{SorcPresetError, SorcPresetOptions, select_sorc_presets};

/// Errors returned during per-class optimizer orchestration.
#[derive(Debug, Error)]
pub enum ProfileError {
    #[error("Unsupported optimizer class '{actual}'; expected {expected}")]
    UnsupportedClass { actual: CharClass, expected: String },
    #[error(transparent)]
    Common(#[from] CommonError),
    #[error(transparent)]
    Preset(#[from] PresetError),
    #[error(transparent)]
    Sorc(#[from] SorcPresetError),
    #[error(transparent)]
    Paladin(#[from] PaladinError),
    #[error("optimizer engine error: {0}")]
    Engine(String),
}

/// Request parameters for [`OptimizerProfile::run_optimize`].
#[derive(Debug, Clone)]
pub struct OptimizeRunOptions<'a> {
    pub build: &'a str,
    pub charm_slots: i32,
    pub limit: usize,
    pub keep_gear: KeepGearSpec,
    pub targets: i32,
    pub target_type: Option<TargetType>,
    pub left_skill: Option<SkillOverride>,
    pub right_skill: Option<SkillOverride>,
    pub overrides: Option<&'a ConstraintOverrides>,
    pub respec: Option<&'a RespecBudget>,
    pub user_presets_dir: Option<&'a Path>,
    pub primary_inv_loc: Option<&'a str>,
}

impl Default for OptimizeRunOptions<'_> {
    fn default() -> Self {
        Self {
            build: "all",
            charm_slots: 28,
            limit: 3,
            keep_gear: KeepGearSpec::None,
            targets: 1,
            target_type: None,
            left_skill: None,
            right_skill: None,
            overrides: None,
            respec: None,
            user_presets_dir: None,
            primary_inv_loc: None,
        }
    }
}

/// Request parameters for [`OptimizerProfile::resolve_socket_presets`].
#[derive(Debug, Clone)]
pub struct SocketPresetOptions<'a> {
    pub build: &'a str,
    pub max_charm_slots: i32,
    pub keep_equipped: KeepGearSpec,
    pub targets: i32,
    pub target_type: TargetType,
    pub left_skill: Option<SkillOverride>,
    pub right_skill: Option<SkillOverride>,
    pub overrides: Option<&'a ConstraintOverrides>,
    pub char_level_override: Option<i32>,
    pub user_presets_dir: Option<&'a Path>,
}

impl Default for SocketPresetOptions<'_> {
    fn default() -> Self {
        Self {
            build: "all",
            max_charm_slots: 28,
            keep_equipped: KeepGearSpec::None,
            targets: 1,
            target_type: TargetType::Champion,
            left_skill: None,
            right_skill: None,
            overrides: None,
            char_level_override: None,
            user_presets_dir: None,
        }
    }
}

/// Per-class optimizer orchestration profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptimizerProfile {
    Sorceress,
    Paladin,
}

impl OptimizerProfile {
    /// Look up the optimizer orchestration profile for `char_class`.
    pub fn for_class(char_class: CharClass) -> Result<Self, ProfileError> {
        match char_class {
            CharClass::Sorceress => Ok(Self::Sorceress),
            CharClass::Paladin => Ok(Self::Paladin),
            other => Err(ProfileError::UnsupportedClass {
                actual: other,
                expected: supported_classes_label(&SUPPORTED_OPTIMIZER_CLASSES),
            }),
        }
    }

    /// Return the underlying [`CharClass`].
    #[must_use]
    pub const fn char_class(self) -> CharClass {
        match self {
            Self::Sorceress => CharClass::Sorceress,
            Self::Paladin => CharClass::Paladin,
        }
    }

    /// Run optimization across all resolved presets for this class and return formatted reports.
    #[expect(
        clippy::too_many_arguments,
        reason = "pending parameter struct refactor"
    )]
    pub fn run_optimize(
        self,
        primary: &D2SStruct,
        extras: &[D2SStruct],
        stashes: &[SharedStash],
        items: &[ItemSpec],
        charms: &[CharmSpec],
        resolver: GameDataResolver<'_>,
        formulas: &SkillFormulas,
        opts: &OptimizeRunOptions<'_>,
    ) -> Result<Vec<String>, ProfileError> {
        match self {
            Self::Sorceress => run_sorc_optimize(
                primary, extras, stashes, items, charms, resolver, formulas, opts,
            ),
            Self::Paladin => run_paladin_optimize(
                primary, extras, stashes, items, charms, resolver, formulas, opts,
            ),
        }
    }

    /// Resolve `(title, constraints, diff_name)` tuples for socket evaluation.
    #[expect(
        clippy::too_many_arguments,
        reason = "pending parameter struct refactor"
    )]
    pub fn resolve_socket_presets(
        self,
        primary_char: &D2SStruct,
        base_items: &[ItemSpec],
        charms: &[CharmSpec],
        extra_chars: &[D2SStruct],
        stashes: &[SharedStash],
        resolver: GameDataResolver<'_>,
        formulas: &SkillFormulas,
        opts: &SocketPresetOptions<'_>,
    ) -> Result<Vec<(String, BuildConstraints, String)>, ProfileError> {
        match self {
            Self::Sorceress => resolve_sorc_socket_presets(
                primary_char,
                extra_chars,
                stashes,
                resolver,
                formulas,
                opts,
            ),
            Self::Paladin => resolve_paladin_socket_presets(
                primary_char,
                base_items,
                charms,
                extra_chars,
                stashes,
                resolver,
                formulas,
                opts,
            ),
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "pending parameter struct refactor"
)]
fn run_sorc_optimize(
    primary: &D2SStruct,
    extras: &[D2SStruct],
    stashes: &[SharedStash],
    items: &[ItemSpec],
    charms: &[CharmSpec],
    resolver: GameDataResolver<'_>,
    formulas: &SkillFormulas,
    opts: &OptimizeRunOptions<'_>,
) -> Result<Vec<String>, ProfileError> {
    let filler_name = resolve_sorc_filler_skill(
        primary,
        opts.left_skill,
        opts.right_skill,
        opts.targets.max(1),
    )
    .and_then(sorc_filler_name);
    let diff = current_difficulty(primary);
    let diff_name = diff.to_string();
    let resist_penalty = difficulty_resist_penalty(primary, Some(diff));

    let sorc_opts = SorcPresetOptions {
        build: opts.build,
        max_charm_slots: opts.charm_slots,
        limit: opts.limit,
        bo_base_bonus: None,
        keep_equipped: opts.keep_gear.clone(),
        targets: opts.targets,
        target_type: opts.target_type.unwrap_or(TargetType::Champion),
        left_skill: opts.left_skill,
        right_skill: opts.right_skill,
        overrides: opts.overrides,
        respec: opts.respec.copied(),
        char_level_override: None,
        user_presets_dir: opts.user_presets_dir,
    };

    let presets = select_sorc_presets(primary, extras, stashes, resolver, formulas, &sorc_opts)?;
    let mut reports = Vec::with_capacity(presets.len());
    for (title, constraints) in presets {
        let results =
            optimize_builds_core(items, charms, &constraints).map_err(ProfileError::Engine)?;
        let report_ctx = ReportContext {
            char_class: CharClass::Sorceress,
            diff_name: &diff_name,
            resist_penalty: Some(resist_penalty),
            ele_res_penalty: 0,
            primary_skill_name: None,
            primary_skill_base: 0,
            primary_inv_loc: opts.primary_inv_loc,
            filler_skill_name: filler_name,
            has_aura: None,
        };
        reports.push(format_build_report(&title, &results, charms, &report_ctx));
    }
    Ok(reports)
}

#[expect(
    clippy::too_many_arguments,
    reason = "pending parameter struct refactor"
)]
fn run_paladin_optimize(
    primary: &D2SStruct,
    extras: &[D2SStruct],
    stashes: &[SharedStash],
    items: &[ItemSpec],
    charms: &[CharmSpec],
    resolver: GameDataResolver<'_>,
    formulas: &SkillFormulas,
    opts: &OptimizeRunOptions<'_>,
) -> Result<Vec<String>, ProfileError> {
    let char_name = primary.char_name();
    let resolved_presets = resolve_build_expr(
        opts.build,
        CharClass::Paladin,
        opts.overrides,
        opts.user_presets_dir,
        Some(char_name.as_ref()),
    )?;

    let mut reports = Vec::with_capacity(resolved_presets.len());
    for preset in &resolved_presets {
        let eff_target_type = match opts.target_type {
            Some(tt) => tt,
            None => match preset.target_type.as_deref() {
                Some(raw) => TargetType::parse(raw).map_err(|_| {
                    crate::common::CommonError::UnknownTargetType {
                        raw: raw.to_owned(),
                    }
                })?,
                None => TargetType::Champion,
            },
        };
        let eff_diff = preset
            .difficulty
            .as_deref()
            .and_then(parse_difficulty)
            .unwrap_or_else(|| current_difficulty(primary));
        let resist_penalty = difficulty_resist_penalty(primary, Some(eff_diff));
        let ele_res_penalty = -formulas
            .compute_conviction_effect(preset.enemy_conviction)
            .ele_res_reduction;

        let pal_opts = PaladinOptions {
            spec: None,
            max_charm_slots: opts.charm_slots,
            limit: opts.limit,
            bo_base_bonus: None,
            keep_equipped: opts.keep_gear.clone(),
            targets: opts.targets,
            target_type: eff_target_type,
            left_skill: opts.left_skill,
            right_skill: opts.right_skill,
            respec: opts.respec.copied(),
            char_level_override: None,
            difficulty: preset.difficulty.as_deref(),
            enemy_conviction: preset.enemy_conviction,
        };

        let report = if uses_leveling_probe(preset, opts.overrides) {
            let preset_overrides = preset.to_overrides();
            let leveling = optimize_paladin_leveling(
                primary,
                items,
                charms,
                extras,
                stashes,
                resolver,
                formulas,
                &pal_opts,
                Some(&preset_overrides),
                preset.title.as_deref(),
            )?;
            let (skill_name, base_skill_lvl) =
                paladin_primary_skill_info(primary, leveling.resolved_spec);
            let report_ctx = ReportContext {
                char_class: CharClass::Paladin,
                diff_name: &leveling.diff_name,
                resist_penalty: Some(resist_penalty),
                ele_res_penalty,
                primary_skill_name: skill_name,
                primary_skill_base: base_skill_lvl,
                primary_inv_loc: opts.primary_inv_loc,
                filler_skill_name: None,
                has_aura: None,
            };
            format_paladin_leveling_report(
                &leveling.title,
                &leveling.alternatives,
                charms,
                &report_ctx,
            )
        } else {
            let preset_out = build_paladin_preset_constraints(
                primary, preset, extras, stashes, resolver, formulas, &pal_opts,
            )?;
            let results = optimize_builds_core(items, charms, &preset_out.constraints)
                .map_err(ProfileError::Engine)?;
            let (skill_name, base_skill_lvl) =
                paladin_primary_skill_info(primary, preset_out.resolved_spec);
            let report_ctx = ReportContext {
                char_class: CharClass::Paladin,
                diff_name: &preset_out.diff_name,
                resist_penalty: Some(resist_penalty),
                ele_res_penalty,
                primary_skill_name: skill_name,
                primary_skill_base: base_skill_lvl,
                primary_inv_loc: opts.primary_inv_loc,
                filler_skill_name: None,
                has_aura: None,
            };
            format_build_report(&preset_out.title, &results, charms, &report_ctx)
        };
        reports.push(report);
    }

    Ok(reports)
}

fn resolve_sorc_socket_presets(
    primary_char: &D2SStruct,
    extra_chars: &[D2SStruct],
    stashes: &[SharedStash],
    resolver: GameDataResolver<'_>,
    formulas: &SkillFormulas,
    opts: &SocketPresetOptions<'_>,
) -> Result<Vec<(String, BuildConstraints, String)>, ProfileError> {
    let diff_name = current_difficulty(primary_char).to_string();
    let sorc_opts = SorcPresetOptions {
        build: opts.build,
        max_charm_slots: opts.max_charm_slots,
        limit: 1,
        bo_base_bonus: None,
        keep_equipped: opts.keep_equipped.clone(),
        targets: opts.targets,
        target_type: opts.target_type,
        left_skill: opts.left_skill,
        right_skill: opts.right_skill,
        overrides: opts.overrides,
        respec: None,
        char_level_override: opts.char_level_override,
        user_presets_dir: opts.user_presets_dir,
    };
    let sorc_presets = select_sorc_presets(
        primary_char,
        extra_chars,
        stashes,
        resolver,
        formulas,
        &sorc_opts,
    )?;
    Ok(sorc_presets
        .into_iter()
        .map(|(title, c)| (title, c, diff_name.clone()))
        .collect())
}

#[expect(
    clippy::too_many_arguments,
    reason = "pending parameter struct refactor"
)]
fn resolve_paladin_socket_presets(
    primary_char: &D2SStruct,
    base_items: &[ItemSpec],
    charms: &[CharmSpec],
    extra_chars: &[D2SStruct],
    stashes: &[SharedStash],
    resolver: GameDataResolver<'_>,
    formulas: &SkillFormulas,
    opts: &SocketPresetOptions<'_>,
) -> Result<Vec<(String, BuildConstraints, String)>, ProfileError> {
    let char_name = primary_char.char_name();
    let resolved = resolve_build_expr(
        opts.build,
        CharClass::Paladin,
        opts.overrides,
        opts.user_presets_dir,
        Some(char_name.as_ref()),
    )?;
    let mut presets_out = Vec::with_capacity(resolved.len());

    for preset in &resolved {
        let pal_opts = PaladinOptions {
            spec: None,
            max_charm_slots: opts.max_charm_slots,
            limit: 1,
            bo_base_bonus: None,
            keep_equipped: opts.keep_equipped.clone(),
            targets: opts.targets.max(1),
            target_type: opts.target_type,
            left_skill: opts.left_skill,
            right_skill: opts.right_skill,
            respec: None,
            char_level_override: opts.char_level_override,
            difficulty: preset.difficulty.as_deref(),
            enemy_conviction: preset.enemy_conviction,
        };

        if uses_leveling_probe(preset, opts.overrides) {
            let pb = build_paladin_baseline(
                primary_char,
                extra_chars,
                stashes,
                resolver,
                formulas,
                &pal_opts,
            )?;
            let offense = paladin_offense_profile(
                pb.resolved_spec,
                Some(primary_char),
                opts.left_skill,
                opts.right_skill,
            );
            let is_caster = offense == "caster";
            let is_smite = offense == "smite";
            let cfg = LevelingProbeConfig {
                offense,
                is_caster,
                is_smite,
                fcr_bps: &PALADIN_FCR_BPS,
                fhr_bps: &PALADIN_FHR_BPS,
                fhr_frames: &PALADIN_FHR_FRAMES,
                fcr_frames: &PALADIN_FCR_FRAMES,
            };
            let preset_overrides = preset.to_overrides();
            let opt1 = probe_leveling_opt1(
                base_items,
                charms,
                &pb.baseline,
                &cfg,
                Some(&preset_overrides),
            )
            .map_err(ProfileError::Engine)?;

            let mut constraints = pb
                .baseline
                .build_constraints(engine::SearchMode::LevelingRes, 1);
            preset.apply_to_constraints(&mut constraints);
            constraints.mode = engine::SearchMode::LevelingRes;
            constraints.limit = 1;
            constraints.offense = engine::OffenseProfile::parse_raw(offense)
                .unwrap_or(engine::OffenseProfile::Caster);
            if let Some(opt1_res) = opt1 {
                constraints.min_fcr = constraints.min_fcr.max(opt1_res.fcr_bp);
                constraints.min_fhr = constraints.min_fhr.max(opt1_res.fhr_bp);
            }
            let title = preset.title.clone().unwrap_or_else(|| {
                format!("Paladin Leveling (lvl {}, {})", pb.char_level, pb.diff_name)
            });
            presets_out.push((title, constraints, pb.diff_name));
        } else {
            let preset_out = build_paladin_preset_constraints(
                primary_char,
                preset,
                extra_chars,
                stashes,
                resolver,
                formulas,
                &pal_opts,
            )?;
            presets_out.push((
                preset_out.title,
                preset_out.constraints,
                preset_out.diff_name,
            ));
        }
    }

    Ok(presets_out)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use d2savior_core::io::{load_d2i, load_d2s};
    use d2savior_core::loader::{FsDataSource, GameData};
    use d2savior_core::versions::SaveVersion;

    use super::*;
    use crate::extract::{ExtractPoolOptions, extract_pool};

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("workspace root")
    }

    #[test]
    fn runs_sorceress_and_paladin_profiles_end_to_end() {
        let root = workspace_root();
        let src = FsDataSource::new(root.join("data"));
        let game_data = GameData::load(&src).expect("load game data");
        let formulas = SkillFormulas::load(&src).expect("load skill formulas");
        let resolver = GameDataResolver::new(&game_data, None, SaveVersion::D2R_3X);

        let (sorc, _) =
            load_d2s(root.join("tests/fixtures/Sorc.d2s"), &game_data).expect("load Sorc.d2s");
        let stash = load_d2i(
            root.join("tests/fixtures/ModernSharedStashSoftCoreV2.d2i"),
            &game_data,
        )
        .expect("load stash")
        .0
        .into_stash()
        .expect("expected stash");

        let (sorc_items, sorc_charms) = extract_pool(
            &sorc,
            &[],
            std::slice::from_ref(&stash),
            resolver,
            &formulas,
            &ExtractPoolOptions::default(),
        )
        .expect("extract sorc pool");

        let sorc_profile = OptimizerProfile::for_class(sorc.char_class()).expect("sorc profile");
        let sorc_reports = sorc_profile
            .run_optimize(
                &sorc,
                &[],
                std::slice::from_ref(&stash),
                &sorc_items,
                &sorc_charms,
                resolver,
                &formulas,
                &OptimizeRunOptions {
                    build: "glass",
                    charm_slots: 28,
                    limit: 1,
                    ..OptimizeRunOptions::default()
                },
            )
            .expect("run sorc optimize");
        assert_eq!(sorc_reports.len(), 1);
        assert!(sorc_reports[0].contains("Option #1"));

        let (sork, _) =
            load_d2s(root.join("tests/fixtures/sork.d2s"), &game_data).expect("load sork.d2s");
        let (sork_items, sork_charms) = extract_pool(
            &sork,
            &[],
            std::slice::from_ref(&stash),
            resolver,
            &formulas,
            &ExtractPoolOptions::default(),
        )
        .expect("extract sork pool");
        let lk_reports = sorc_profile
            .run_optimize(
                &sork,
                &[],
                std::slice::from_ref(&stash),
                &sork_items,
                &sork_charms,
                resolver,
                &formulas,
                &OptimizeRunOptions {
                    build: "lk",
                    charm_slots: 28,
                    limit: 1,
                    ..OptimizeRunOptions::default()
                },
            )
            .expect("run sorc lk optimize");
        assert_eq!(lk_reports.len(), 1);
        assert!(lk_reports[0].contains("Lower Kurast Runner"));
        assert!(lk_reports[0].contains("Option #1"));
        assert!(!lk_reports[0].contains("Cold Rupture"));

        let (pal, _) = load_d2s(
            root.join("tests/fixtures/paladin_snapshot/smite.d2s"),
            &game_data,
        )
        .expect("load smite.d2s");
        let (pal_items, pal_charms) = extract_pool(
            &pal,
            &[],
            &[],
            resolver,
            &formulas,
            &ExtractPoolOptions::default(),
        )
        .expect("extract pal pool");

        let pal_profile = OptimizerProfile::for_class(pal.char_class()).expect("pal profile");
        let pal_reports = pal_profile
            .run_optimize(
                &pal,
                &[],
                &[],
                &pal_items,
                &pal_charms,
                resolver,
                &formulas,
                &OptimizeRunOptions {
                    build: "leveling",
                    charm_slots: 28,
                    limit: 1,
                    ..OptimizeRunOptions::default()
                },
            )
            .expect("run pal optimize");
        assert_eq!(pal_reports.len(), 1);
        assert!(pal_reports[0].contains("Option #1"));

        assert!(OptimizerProfile::for_class(CharClass::Barbarian).is_err());
    }
}
