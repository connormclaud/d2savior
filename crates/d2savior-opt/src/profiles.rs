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
    CommonError, KeepGearSpec, SUPPORTED_OPTIMIZER_CLASSES, TargetType, supported_classes_label,
};
use crate::leveling_probe::{LevelingProbeConfig, probe_leveling_opt1, uses_leveling_probe};
use crate::merc::MercError;
use crate::monsters::{MfRoutePreset, MonsterTable};
use crate::paladin::{
    PALADIN_FCR_BPS, PALADIN_FCR_FRAMES, PALADIN_FHR_BPS, PALADIN_FHR_FRAMES, PaladinError,
    PaladinOptions, build_paladin_baseline, build_paladin_preset_constraints,
    optimize_paladin_leveling, paladin_offense_profile, paladin_primary_skill_info,
};
use crate::presets::{ConstraintOverrides, PresetError, resolve_build_expr};
use crate::report::{
    LkReportContext, ReportContext, format_build_report, format_labeled_build_report,
    format_paladin_leveling_report,
};
use crate::respec::RespecBudget;
use crate::skill_tables::{
    SkillFormulas, SkillOverride, resolve_sorc_filler_skill, sorc_filler_name,
};
use crate::sorc::{
    SORCERESS_FHR_BPS, SORCERESS_FHR_FRAMES, SorcPresetError, SorcPresetOptions,
    select_sorc_presets,
};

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
    #[error(transparent)]
    Merc(#[from] MercError),
    #[error("optimizer engine error")]
    Engine(#[from] engine::EngineError),
    #[error("socket evaluation worker thread panicked")]
    WorkerPanicked,
    #[error("{0}")]
    CraftConfig(String),
}

/// Shared character, stash, game-data, and skill-formula inputs for optimizer runs.
#[derive(Clone, Copy)]
pub struct OptimizeInputs<'a> {
    pub primary: &'a D2SStruct,
    pub extras: &'a [D2SStruct],
    pub stashes: &'a [SharedStash],
    pub resolver: GameDataResolver<'a>,
    pub formulas: &'a SkillFormulas,
}

/// Resolved preset target for socket-quest evaluation.
#[derive(Debug, Clone)]
pub struct SocketPreset {
    pub title: String,
    pub constraints: BuildConstraints,
    pub diff_name: String,
    pub uber_mc_boss: crate::uber_mc::UberMcBoss,
}

/// Request parameters for [`run_optimize`].
#[derive(Debug, Clone)]
pub struct OptimizeRunOptions<'a> {
    pub build: &'a str,
    pub charm_slots: i32,
    pub limit: usize,
    pub keep_gear: KeepGearSpec,
    pub targets: i32,
    pub target_type: Option<TargetType>,
    pub route: Option<MfRoutePreset>,
    pub monsters: Option<&'a MonsterTable>,
    pub left_skill: Option<SkillOverride>,
    pub right_skill: Option<SkillOverride>,
    pub overrides: Option<&'a ConstraintOverrides>,
    pub respec: Option<&'a RespecBudget>,
    pub user_presets_dir: Option<&'a Path>,
    pub primary_inv_loc: Option<&'a str>,
    pub palette: crate::palette::Palette,
    pub show_id: bool,
    pub monte_carlo_trials: usize,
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
            route: None,
            monsters: None,
            left_skill: None,
            right_skill: None,
            overrides: None,
            respec: None,
            user_presets_dir: None,
            primary_inv_loc: None,
            palette: crate::palette::Palette::plain(),
            show_id: false,
            monte_carlo_trials: 0,
        }
    }
}

/// Request parameters for [`resolve_socket_presets`].
#[derive(Debug, Clone)]
pub struct SocketPresetOptions<'a> {
    pub build: Option<&'a str>,
    pub max_charm_slots: i32,
    pub keep_equipped: KeepGearSpec,
    pub targets: i32,
    pub target_type: Option<TargetType>,
    pub route: Option<MfRoutePreset>,
    pub monsters: Option<&'a MonsterTable>,
    pub left_skill: Option<SkillOverride>,
    pub right_skill: Option<SkillOverride>,
    pub overrides: Option<&'a ConstraintOverrides>,
    pub respec: Option<&'a RespecBudget>,
    pub char_level_override: Option<i32>,
    pub user_presets_dir: Option<&'a Path>,
}

impl Default for SocketPresetOptions<'_> {
    fn default() -> Self {
        Self {
            build: None,
            max_charm_slots: 28,
            keep_equipped: KeepGearSpec::None,
            targets: 1,
            target_type: None,
            route: None,
            monsters: None,
            left_skill: None,
            right_skill: None,
            overrides: None,
            respec: None,
            char_level_override: None,
            user_presets_dir: None,
        }
    }
}

/// Convert a save-file [`CharClass`] into the supported optimizer [`engine::CharClass`].
pub fn engine_class(char_class: CharClass) -> Result<engine::CharClass, ProfileError> {
    match char_class {
        CharClass::Sorceress => Ok(engine::CharClass::Sorceress),
        CharClass::Paladin => Ok(engine::CharClass::Paladin),
        other => Err(ProfileError::UnsupportedClass {
            actual: other,
            expected: supported_classes_label(&SUPPORTED_OPTIMIZER_CLASSES),
        }),
    }
}

/// Run optimization across all resolved presets for `class` and return formatted reports.
pub fn run_optimize(
    class: engine::CharClass,
    inputs: OptimizeInputs<'_>,
    items: &[ItemSpec],
    charms: &[CharmSpec],
    opts: &OptimizeRunOptions<'_>,
) -> Result<Vec<String>, ProfileError> {
    match class {
        engine::CharClass::Sorceress => run_sorc_optimize(inputs, items, charms, opts),
        engine::CharClass::Paladin => run_paladin_optimize(inputs, items, charms, opts),
        engine::CharClass::Act2Merc => Err(ProfileError::UnsupportedClass {
            actual: inputs.primary.char_class(),
            expected: supported_classes_label(&SUPPORTED_OPTIMIZER_CLASSES),
        }),
    }
}

/// Resolve presets for socket evaluation for `class`.
pub fn resolve_socket_presets(
    class: engine::CharClass,
    inputs: OptimizeInputs<'_>,
    base_items: &[ItemSpec],
    charms: &[CharmSpec],
    opts: &SocketPresetOptions<'_>,
) -> Result<Vec<SocketPreset>, ProfileError> {
    match class {
        engine::CharClass::Sorceress => resolve_sorc_socket_presets(inputs, opts),
        engine::CharClass::Paladin => {
            resolve_paladin_socket_presets(inputs, base_items, charms, opts)
        }
        engine::CharClass::Act2Merc => Err(ProfileError::UnsupportedClass {
            actual: inputs.primary.char_class(),
            expected: supported_classes_label(&SUPPORTED_OPTIMIZER_CLASSES),
        }),
    }
}

fn lookup_fhr_frames(table: &[(i32, i32)], bp: i32) -> i32 {
    let base = table.iter().find(|&&(k, _)| k == 0).map_or(15, |&(_, v)| v);
    table
        .iter()
        .find(|&&(k, _)| k == bp)
        .map_or(base, |&(_, v)| v)
}

fn speed_probe_dedup_key(res: &engine::BuildResult) -> (i32, i32, i32, i32, Vec<String>) {
    (
        res.fcr_bp,
        res.fhr_bp,
        res.frw,
        res.life_bo,
        res.items
            .iter()
            .map(|i| i.canonical_key().to_string())
            .collect(),
    )
}

/// Run a breakpoint-stratified FHR probe for `SearchMode::Speed` when `limit > 1`:
/// Option #1 is the exact max-effective-FRW loadout, followed by the best loadout at each
/// higher reachable FHR breakpoint (preserving Option #1's FCR breakpoint), then any
/// remaining non-duplicate base alternatives up to `limit`.
fn optimize_speed_fhr_probe(
    items: &[ItemSpec],
    charms: &[CharmSpec],
    constraints: &BuildConstraints,
    fhr_bps: &[i32],
    fhr_frames: &[(i32, i32)],
) -> Result<Vec<(String, engine::BuildResult)>, engine::EngineError> {
    let base_results = optimize_builds_core(items, charms, constraints)?;
    let Some(opt1) = base_results.first() else {
        return Ok(Vec::new());
    };
    let limit = constraints.limit;
    let mut options: Vec<(String, engine::BuildResult)> = Vec::with_capacity(limit);
    let mut seen = std::collections::HashSet::new();

    let opt1_frames = lookup_fhr_frames(fhr_frames, opt1.fhr_bp);
    seen.insert(speed_probe_dedup_key(opt1));
    options.push((
        format!("Max FRW ({}% FHR, {opt1_frames}f)", opt1.fhr_bp),
        opt1.clone(),
    ));

    let mut max_seen_fhr_bp = opt1.fhr_bp;
    for &bp in fhr_bps {
        if options.len() >= limit {
            break;
        }
        if bp <= max_seen_fhr_bp {
            continue;
        }
        let mut probe_c = constraints.clone();
        probe_c.min_fhr = bp;
        probe_c.min_fcr = probe_c.min_fcr.max(opt1.fcr_bp);
        probe_c.limit = 1;
        let probe_res = optimize_builds_core(items, charms, &probe_c)?;
        let Some(res) = probe_res.into_iter().next() else {
            break;
        };
        max_seen_fhr_bp = max_seen_fhr_bp.max(res.fhr_bp);
        if seen.insert(speed_probe_dedup_key(&res)) {
            let frames = lookup_fhr_frames(fhr_frames, res.fhr_bp);
            options.push((format!("Higher FHR BP ({}%, {frames}f)", res.fhr_bp), res));
        }
    }

    for res in base_results.into_iter().skip(1) {
        if options.len() >= limit {
            break;
        }
        if seen.insert(speed_probe_dedup_key(&res)) {
            let frames = lookup_fhr_frames(fhr_frames, res.fhr_bp);
            options.push((format!("Alternative ({}% FHR, {frames}f)", res.fhr_bp), res));
        }
    }

    Ok(options)
}

const POWER_PARETO_MIN_LIFE_GAIN_PCT: f64 = 0.05;
const POWER_PARETO_MIN_LIFE_GAIN_ABS: f64 = 50.0;
const POWER_PARETO_MIN_LIFE_PER_DPS_RATIO: f64 = 1.0;

/// Compute descending, deduplicated `min_dps` floors for `SearchMode::MaxLife` probes in
/// `optimize_power_pareto`.
fn power_pareto_dps_floors(d0: f64, user_min_dps: i32, limit: usize) -> Vec<i32> {
    if !d0.is_finite() || d0 <= 0.0 || limit <= 1 {
        return Vec::new();
    }
    let fractions: Vec<f64> = if limit <= 3 {
        vec![0.95, 0.90, 0.85, 0.80]
    } else {
        let n = (limit + 1).min(6);
        (0..n)
            .map(|i| 0.96 - 0.16 * (i as f64) / ((n - 1) as f64))
            .collect()
    };

    let mut floors = Vec::with_capacity(fractions.len());
    for frac in fractions {
        let floor = ((d0 * frac + 1e-9).floor() as i32).max(user_min_dps).max(1);
        if floors.last().copied() != Some(floor) {
            floors.push(floor);
        }
    }
    floors
}

/// Select indices and labels of `MaxLife` probe candidates `(dps, life_bo, skills)` against
/// `#1 Max DPS` `(d0, l0)` using strict `(DPS, Life)` Pareto pruning and marginal efficiency
/// gating:
/// - Must strictly improve BO Life over `#1` and not be Pareto-dominated by a higher-DPS candidate.
/// - Each kept step must add `>= max(5% * prev_life, 50)` BO Life AND achieve marginal efficiency
///   `ΔLife% / ΔDPS% >= 1.0` relative to the previous kept option.
fn select_power_pareto_indices(
    d0: f64,
    l0: i32,
    candidates: &[(f64, i32, i32)],
    limit: usize,
) -> Vec<(usize, String)> {
    let max_extra = limit.saturating_sub(1);
    if max_extra == 0 || !d0.is_finite() || d0 <= 0.0 || l0 <= 0 {
        return Vec::new();
    }

    // Sort indices descending by DPS, then descending by Life, then descending by Skills so that
    // a single forward sweep extracts the strict (DPS, Life) Pareto frontier.
    let mut order: Vec<usize> = candidates
        .iter()
        .enumerate()
        .filter(|(_, (dps, life_bo, _))| dps.is_finite() && *life_bo > l0)
        .map(|(idx, _)| idx)
        .collect();
    order.sort_by(|&a, &b| {
        let (da, la, sa) = candidates[a];
        let (db, lb, sb) = candidates[b];
        db.total_cmp(&da)
            .then_with(|| lb.cmp(&la))
            .then_with(|| sb.cmp(&sa))
    });

    let mut frontier: Vec<usize> = Vec::with_capacity(order.len());
    let mut best_life_seen = l0;
    for idx in order {
        let (_, life_bo, _) = candidates[idx];
        if life_bo > best_life_seen {
            best_life_seen = life_bo;
            frontier.push(idx);
        }
    }

    // Apply marginal min-life-gain and efficiency gates along the frontier.
    let mut kept: Vec<usize> = Vec::with_capacity(frontier.len());
    let mut prev_dps = d0;
    let mut prev_life = l0;
    for idx in frontier {
        let (dps, life_bo, _) = candidates[idx];
        let life_gain = life_bo - prev_life;
        let min_gain = (f64::from(prev_life) * POWER_PARETO_MIN_LIFE_GAIN_PCT)
            .max(POWER_PARETO_MIN_LIFE_GAIN_ABS)
            .ceil() as i32;
        if life_gain < min_gain {
            continue;
        }
        let dps_loss_pct = ((prev_dps - dps) / prev_dps).max(0.0);
        let life_gain_pct = f64::from(life_gain) / f64::from(prev_life);
        if dps_loss_pct <= 1e-9
            || (life_gain_pct / dps_loss_pct) >= POWER_PARETO_MIN_LIFE_PER_DPS_RATIO
        {
            prev_dps = dps;
            prev_life = life_bo;
            kept.push(idx);
        }
    }

    // Cap to `max_extra` options if more cleared the gates.
    let selected: Vec<usize> = if kept.len() <= max_extra {
        kept
    } else if max_extra == 1 {
        let best = kept
            .into_iter()
            .max_by(|&a, &b| {
                let eff = |idx: usize| {
                    let (dps, life_bo, _) = candidates[idx];
                    let dl = ((d0 - dps) / d0).max(0.0);
                    let lg = f64::from(life_bo - l0) / f64::from(l0);
                    if dl <= 1e-9 { f64::INFINITY } else { lg / dl }
                };
                eff(a)
                    .total_cmp(&eff(b))
                    .then_with(|| candidates[a].1.cmp(&candidates[b].1))
            })
            .unwrap_or(0);
        vec![best]
    } else {
        let n = kept.len();
        let mut chosen = Vec::with_capacity(max_extra);
        for k in 0..max_extra {
            let pos = (k * (n - 1)) / (max_extra - 1);
            let idx = kept[pos];
            if chosen.last().copied() != Some(idx) {
                chosen.push(idx);
            }
        }
        chosen
    };

    selected
        .into_iter()
        .map(|idx| {
            let (dps, life_bo, _) = candidates[idx];
            let dps_loss_pct = (((d0 - dps) / d0).max(0.0) * 100.0).round() as i32;
            let life_gain_pct = ((f64::from(life_bo - l0) / f64::from(l0)) * 100.0).round() as i32;
            let label = if dps_loss_pct == 0 {
                format!("Balanced (+{life_gain_pct}% Life)")
            } else {
                format!("Balanced (-{dps_loss_pct}% DPS, +{life_gain_pct}% Life)")
            };
            (idx, label)
        })
        .collect()
}

const SORC_LIGHT_FCR_BPS: [i32; 9] = [0, 7, 15, 23, 35, 52, 78, 117, 194];

fn opt1_fcr_floor(res: &engine::BuildResult, constraints: &BuildConstraints) -> i32 {
    if !constraints.offense.uses_fcr() {
        return 0;
    }
    let mut floor = res.fcr_bp;
    if constraints
        .skills
        .caster()
        .is_some_and(|m| m.spell_uses_light_fcr)
    {
        let light_bp = SORC_LIGHT_FCR_BPS
            .iter()
            .copied()
            .rev()
            .find(|&bp| res.fcr >= bp)
            .unwrap_or(0);
        floor = floor.max(light_bp);
    }
    floor
}

/// Run an efficiency-gated `(DPS, Life)` Pareto sweep for `SearchMode::Power` when `limit > 1`:
/// - Option #1 (`Max DPS`): exact maximum DPS (breaking ties on skills/Life).
/// - Additional options (`Balanced (-X% DPS, +Y% Life)`): probed via `SearchMode::MaxLife` at
///   tight DPS floors (`95%` down to `80%` of `#1`) while preserving Option #1's FCR breakpoint
///   for casters, Pareto-pruned, and kept only when each step adds `>= max(5% Life, 50 Life)` at
///   marginal `ΔLife% / ΔDPS% >= 1.0`.
fn optimize_power_pareto(
    items: &[ItemSpec],
    charms: &[CharmSpec],
    constraints: &BuildConstraints,
) -> Result<Vec<(String, engine::BuildResult)>, ProfileError> {
    let limit = constraints.limit.max(1);
    let mut c_dps = constraints.clone();
    c_dps.limit = 1;
    let max_dps_vec = optimize_builds_core(items, charms, &c_dps)?;
    let Some(max_dps_res) = max_dps_vec.into_iter().next() else {
        return Ok(Vec::new());
    };
    let d0 = max_dps_res.dps;
    let l0 = max_dps_res.life_bo;
    if limit <= 1
        || !d0.is_finite()
        || d0 <= 0.0
        || l0 <= 0
        || !constraints.offense.has_dps_model(constraints)
    {
        return Ok(vec![("Max DPS".to_owned(), max_dps_res)]);
    }

    let fcr_floor = opt1_fcr_floor(&max_dps_res, constraints);
    let floors = power_pareto_dps_floors(d0, constraints.min_dps, limit);
    let mut candidates = Vec::with_capacity(floors.len());
    let mut best_life_seen = l0;
    for floor in floors {
        let mut c_probe = constraints.clone();
        c_probe.mode = engine::SearchMode::MaxLife;
        c_probe.min_dps = c_probe.min_dps.max(floor);
        c_probe.min_fcr = c_probe.min_fcr.max(fcr_floor);
        // Since floors are descending, any lower-DPS build with life <= best_life_seen is
        // strictly Pareto-dominated; tightening min_life prunes dominated branches early.
        c_probe.min_life = c_probe.min_life.max(best_life_seen + 1);
        c_probe.limit = 1;
        if let Some(res) = optimize_builds_core(items, charms, &c_probe)?
            .into_iter()
            .next()
        {
            best_life_seen = best_life_seen.max(res.life_bo);
            candidates.push(res);
        }
    }

    let metrics: Vec<(f64, i32, i32)> = candidates
        .iter()
        .map(|r| (r.dps, r.life_bo, r.skills))
        .collect();
    let picks = select_power_pareto_indices(d0, l0, &metrics, limit);

    let mut options = Vec::with_capacity(1 + picks.len());
    options.push(("Max DPS".to_owned(), max_dps_res));
    for (idx, label) in picks {
        options.push((label, candidates[idx].clone()));
    }
    Ok(options)
}

fn run_sorc_optimize(
    inputs: OptimizeInputs<'_>,
    items: &[ItemSpec],
    charms: &[CharmSpec],
    opts: &OptimizeRunOptions<'_>,
) -> Result<Vec<String>, ProfileError> {
    let OptimizeInputs {
        primary,
        extras,
        stashes,
        resolver,
        formulas,
    } = inputs;
    let sorc_spec = crate::sorc::detect_sorc_spec(primary, opts.left_skill, opts.right_skill);
    let primary_skill_name = crate::sorc::sorc_spec_info(sorc_spec).map(|info| info.skill_name);
    let filler_name = if sorc_spec == "blizzard" {
        resolve_sorc_filler_skill(
            primary,
            opts.left_skill,
            opts.right_skill,
            opts.targets.max(1),
        )
        .and_then(sorc_filler_name)
    } else {
        None
    };
    let diff = current_difficulty(primary);
    let resist_penalty = difficulty_resist_penalty(primary, Some(diff));

    let sorc_opts = SorcPresetOptions {
        build: opts.build,
        max_charm_slots: opts.charm_slots,
        limit: opts.limit,
        bo_base_bonus: None,
        keep_equipped: opts.keep_gear.clone(),
        targets: opts.targets,
        target_type: opts.target_type.unwrap_or(TargetType::Champion),
        route: opts.route,
        monsters: opts.monsters,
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
        let diff_name = crate::common::format_diff_label(
            diff,
            0,
            constraints.character.base_pdr_pct > 0,
            false,
        );
        let report_ctx = ReportContext {
            char_class: CharClass::Sorceress,
            diff_name: &diff_name,
            resist_penalty: Some(resist_penalty),
            ele_res_penalty: 0,
            primary_skill_name,
            primary_skill_base: 0,
            primary_inv_loc: opts.primary_inv_loc,
            filler_skill_name: filler_name,
            has_aura: None,
            required_flags: constraints.required_flags,
            lk_report: (constraints.mode == engine::SearchMode::Lk).then(|| LkReportContext {
                char_level: constraints.character.char_level,
                profile: constraints.effective_lk_profile(),
            }),
            palette: opts.palette,
            show_id: opts.show_id,
            monte_carlo_trials: opts.monte_carlo_trials,
            uber_mc_boss: crate::uber_mc::UberMcBoss::Mephisto,
            char_level: constraints.character.char_level,
        };
        if constraints.mode == engine::SearchMode::Speed && constraints.limit > 1 {
            let options = optimize_speed_fhr_probe(
                items,
                charms,
                &constraints,
                &SORCERESS_FHR_BPS,
                &SORCERESS_FHR_FRAMES,
            )?;
            reports.push(format_labeled_build_report(
                &title,
                &options,
                charms,
                &report_ctx,
            ));
        } else if constraints.mode == engine::SearchMode::Power && constraints.limit > 1 {
            let options = optimize_power_pareto(items, charms, &constraints)?;
            reports.push(format_labeled_build_report(
                &title,
                &options,
                charms,
                &report_ctx,
            ));
        } else {
            let results = optimize_builds_core(items, charms, &constraints)?;
            reports.push(format_build_report(&title, &results, charms, &report_ctx));
        }
    }
    Ok(reports)
}

fn run_paladin_optimize(
    inputs: OptimizeInputs<'_>,
    items: &[ItemSpec],
    charms: &[CharmSpec],
    opts: &OptimizeRunOptions<'_>,
) -> Result<Vec<String>, ProfileError> {
    let OptimizeInputs {
        primary,
        extras,
        stashes,
        resolver,
        formulas,
    } = inputs;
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
        let eff_target_type = opts
            .route
            .map(MfRoutePreset::target_type)
            .or(opts.target_type)
            .or(preset.target_type)
            .unwrap_or(TargetType::Champion);
        let eff_diff = preset
            .difficulty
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
            monster_id: preset.monster_id.as_deref(),
            route: opts.route,
            monsters: opts.monsters,
            left_skill: opts.left_skill,
            right_skill: opts.right_skill,
            respec: opts.respec.copied(),
            char_level_override: None,
            difficulty: preset.difficulty,
            enemy_conviction: preset.enemy_conviction,
            fade_proc: preset.fade_proc,
        };

        let report = if uses_leveling_probe(preset, opts.overrides) {
            let preset_overrides = preset.to_overrides();
            let leveling = optimize_paladin_leveling(
                inputs,
                items,
                charms,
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
                required_flags: preset_overrides.required_flags,
                lk_report: None,
                palette: opts.palette,
                show_id: opts.show_id,
                monte_carlo_trials: opts.monte_carlo_trials,
                uber_mc_boss: crate::uber_mc::UberMcBoss::from_monster_id(
                    preset.monster_id.as_deref(),
                ),
                char_level: opts.respec.map_or_else(
                    || crate::common::effective_char_level(primary),
                    |r| r.char_level,
                ),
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
                required_flags: preset_out.constraints.required_flags,
                lk_report: None,
                palette: opts.palette,
                show_id: opts.show_id,
                monte_carlo_trials: opts.monte_carlo_trials,
                uber_mc_boss: crate::uber_mc::UberMcBoss::from_monster_id(
                    preset.monster_id.as_deref(),
                ),
                char_level: opts.respec.map_or_else(
                    || crate::common::effective_char_level(primary),
                    |r| r.char_level,
                ),
            };
            if preset_out.constraints.mode == engine::SearchMode::Power
                && preset_out.constraints.limit > 1
            {
                let options = optimize_power_pareto(items, charms, &preset_out.constraints)?;
                format_labeled_build_report(&preset_out.title, &options, charms, &report_ctx)
            } else {
                let results = optimize_builds_core(items, charms, &preset_out.constraints)?;
                format_build_report(&preset_out.title, &results, charms, &report_ctx)
            }
        };
        reports.push(report);
    }

    Ok(reports)
}

fn resolve_sorc_socket_presets(
    inputs: OptimizeInputs<'_>,
    opts: &SocketPresetOptions<'_>,
) -> Result<Vec<SocketPreset>, ProfileError> {
    let OptimizeInputs {
        primary: primary_char,
        extras: extra_chars,
        stashes,
        resolver,
        formulas,
    } = inputs;
    let diff = current_difficulty(primary_char);
    let sorc_opts = SorcPresetOptions {
        build: opts.build.unwrap_or("all"),
        max_charm_slots: opts.max_charm_slots,
        limit: 1,
        bo_base_bonus: None,
        keep_equipped: opts.keep_equipped.clone(),
        targets: opts.targets,
        target_type: opts.target_type.unwrap_or(TargetType::Champion),
        route: opts.route,
        monsters: opts.monsters,
        left_skill: opts.left_skill,
        right_skill: opts.right_skill,
        overrides: opts.overrides,
        respec: opts.respec.copied(),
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
        .map(|(title, constraints)| {
            let diff_name = crate::common::format_diff_label(
                diff,
                0,
                constraints.character.base_pdr_pct > 0,
                false,
            );
            SocketPreset {
                title,
                constraints,
                diff_name,
                uber_mc_boss: crate::uber_mc::UberMcBoss::Mephisto,
            }
        })
        .collect())
}

fn resolve_paladin_socket_presets(
    inputs: OptimizeInputs<'_>,
    base_items: &[ItemSpec],
    charms: &[CharmSpec],
    opts: &SocketPresetOptions<'_>,
) -> Result<Vec<SocketPreset>, ProfileError> {
    let OptimizeInputs {
        primary: primary_char,
        extras: extra_chars,
        stashes,
        resolver,
        formulas,
    } = inputs;
    let char_name = primary_char.char_name();
    let resolved = resolve_build_expr(
        opts.build.unwrap_or("all"),
        CharClass::Paladin,
        opts.overrides,
        opts.user_presets_dir,
        Some(char_name.as_ref()),
    )?;
    let mut presets_out = Vec::with_capacity(resolved.len());

    for preset in &resolved {
        let eff_target_type = opts
            .route
            .map(MfRoutePreset::target_type)
            .or(opts.target_type)
            .or(preset.target_type)
            .unwrap_or(TargetType::Champion);
        let pal_opts = PaladinOptions {
            spec: None,
            max_charm_slots: opts.max_charm_slots,
            limit: 1,
            bo_base_bonus: None,
            keep_equipped: opts.keep_equipped.clone(),
            targets: opts.targets.max(1),
            target_type: eff_target_type,
            monster_id: preset.monster_id.as_deref(),
            route: opts.route,
            monsters: opts.monsters,
            left_skill: opts.left_skill,
            right_skill: opts.right_skill,
            respec: opts.respec.copied(),
            char_level_override: opts.char_level_override,
            difficulty: preset.difficulty,
            enemy_conviction: preset.enemy_conviction,
            fade_proc: preset.fade_proc,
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
            )?;

            let mut constraints = pb
                .baseline
                .build_constraints(engine::SearchMode::LevelingRes, 1);
            preset.apply_to_constraints(&mut constraints);
            constraints.mode = engine::SearchMode::LevelingRes;
            constraints.limit = 1;
            constraints.offense = offense.parse().unwrap_or(engine::OffenseProfile::Caster);
            if let Some(opt1_res) = opt1 {
                constraints.min_fcr = constraints.min_fcr.max(opt1_res.fcr_bp);
                constraints.min_fhr = constraints.min_fhr.max(opt1_res.fhr_bp);
            }
            let title = preset.title.clone().unwrap_or_else(|| {
                format!("Paladin Leveling (lvl {}, {})", pb.char_level, pb.diff_name)
            });
            presets_out.push(SocketPreset {
                title,
                constraints,
                diff_name: pb.diff_name,
                uber_mc_boss: crate::uber_mc::UberMcBoss::from_monster_id(
                    preset.monster_id.as_deref(),
                ),
            });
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
            presets_out.push(SocketPreset {
                title: preset_out.title,
                constraints: preset_out.constraints,
                diff_name: preset_out.diff_name,
                uber_mc_boss: crate::uber_mc::UberMcBoss::from_monster_id(
                    preset.monster_id.as_deref(),
                ),
            });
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

        let sorc_class = engine_class(sorc.char_class()).expect("sorc class");
        let sorc_reports = run_optimize(
            sorc_class,
            OptimizeInputs {
                primary: &sorc,
                extras: &[],
                stashes: std::slice::from_ref(&stash),
                resolver,
                formulas: &formulas,
            },
            &sorc_items,
            &sorc_charms,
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
        let lk_reports = run_optimize(
            sorc_class,
            OptimizeInputs {
                primary: &sork,
                extras: &[],
                stashes: std::slice::from_ref(&stash),
                resolver,
                formulas: &formulas,
            },
            &sork_items,
            &sork_charms,
            &OptimizeRunOptions {
                build: "lk",
                charm_slots: 28,
                limit: 1,
                overrides: Some(&crate::presets::ConstraintOverrides {
                    min_fcr: Some(105),
                    min_fhr: Some(60),
                    min_frw: Some(0),
                    ..Default::default()
                }),
                ..OptimizeRunOptions::default()
            },
        )
        .expect("run sorc lk optimize");
        assert_eq!(lk_reports.len(), 1);
        assert!(lk_reports[0].contains("Lower Kurast Runner"));
        assert!(lk_reports[0].contains("Option #1"));
        assert!(lk_reports[0].contains("LK Est:"));
        assert!(lk_reports[0].contains("Stun (1/12 thr"));
        assert!(lk_reports[0].contains("HTD:"));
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

        let pal_class = engine_class(pal.char_class()).expect("pal class");
        let pal_reports = run_optimize(
            pal_class,
            OptimizeInputs {
                primary: &pal,
                extras: &[],
                stashes: &[],
                resolver,
                formulas: &formulas,
            },
            &pal_items,
            &pal_charms,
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

        assert!(engine_class(CharClass::Barbarian).is_err());
    }

    #[test]
    fn speed_fhr_probe_surfaces_each_reachable_fhr_breakpoint() {
        let mk = |name: &str, slot: engine::Slot| ItemSpec {
            name: name.to_owned(),
            slot,
            ..ItemSpec::default()
        };

        let mut branch = mk("Branch", engine::Slot::Weapon);
        branch.stats.fcr = 50;
        branch.stats.life = 60;

        let mut spirit_sword = mk("Spirit Sword", engine::Slot::Weapon);
        spirit_sword.stats.fcr = 35;
        spirit_sword.stats.fhr = 55;

        let mut spirit_shield = mk("Spirit Shield", engine::Slot::Shield);
        spirit_shield.stats.fcr = 35;
        spirit_shield.stats.fhr = 55;

        let mut armor = mk("Hysteria", engine::Slot::Armor);
        armor.stats.fhr = 20;
        armor.stats.frw = 65;

        let mut amulet = mk("Nokozan", engine::Slot::Amulet);
        amulet.stats.fhr = 20;

        let mut gloves = mk("Trang Gloves", engine::Slot::Gloves);
        gloves.stats.fcr = 20;

        let mut boots = mk("Aldur Boots", engine::Slot::Boots);
        boots.stats.frw = 40;

        let mut r1 = mk("FCR Ring 1", engine::Slot::Ring);
        r1.stats.fcr = 10;
        let mut r2 = mk("FCR Ring 2", engine::Slot::Ring);
        r2.stats.fcr = 10;

        let items = vec![
            branch,
            spirit_sword,
            spirit_shield,
            armor,
            amulet,
            gloves,
            boots,
            r1,
            r2,
        ];
        let mut charms = Vec::new();
        for i in 0..4 {
            charms.push(CharmSpec {
                name: format!("Inertia SC {i}"),
                size: 1,
                frw: 3,
                ..Default::default()
            });
        }
        for i in 0..3 {
            charms.push(CharmSpec {
                name: format!("Balance SC {i}"),
                size: 1,
                fhr: 5,
                ..Default::default()
            });
        }

        let constraints = BuildConstraints {
            mode: engine::SearchMode::Speed,
            min_fcr: 105,
            min_fhr: 60,
            min_fr: 0,
            min_lr: 0,
            min_cr: 0,
            min_pr: 0,
            max_charm_slots: 4,
            limit: 3,
            character: engine::CharacterStats {
                base_life: 1300,
                base_hell_res: 0,
                use_bo: false,
                ..Default::default()
            },
            ..Default::default()
        };

        let opts = optimize_speed_fhr_probe(
            &items,
            &charms,
            &constraints,
            &SORCERESS_FHR_BPS,
            &SORCERESS_FHR_FRAMES,
        )
        .expect("probe ok");

        assert_eq!(opts.len(), 2);
        // Option #1: Branch + Nokozan hits 95% (86% FHR BP) with max FRW and +60 life.
        assert_eq!(opts[0].1.fhr_bp, 86);
        assert!(opts[0].0.starts_with("Max FRW"));
        // Option #2: Spirit Sword + Nokozan hits 150% (142% FHR BP) at same max FRW.
        assert_eq!(opts[1].1.fhr_bp, 142);
        assert_eq!(opts[1].0, "Higher FHR BP (142%, 6f)");
    }

    #[test]
    fn test_power_pareto_dps_floors_clamping_and_dedup() {
        assert!(power_pareto_dps_floors(0.0, 0, 3).is_empty());
        assert!(power_pareto_dps_floors(1000.0, 0, 1).is_empty());

        // Default limit=3: 95%, 90%, 85%, 80%.
        assert_eq!(
            power_pareto_dps_floors(1000.0, 0, 3),
            vec![950, 900, 850, 800]
        );

        // User --min-dps clamps and deduplicates repeated lower floors.
        assert_eq!(power_pareto_dps_floors(1000.0, 880, 3), vec![950, 900, 880]);

        // Larger limit=5 scales up to 6 linearly spaced probes from 96% down to 80%.
        let floors_5 = power_pareto_dps_floors(10_000.0, 0, 5);
        assert_eq!(floors_5.len(), 6);
        assert_eq!(floors_5[0], 9600);
        assert_eq!(*floors_5.last().unwrap(), 8000);
    }

    #[test]
    fn test_select_power_pareto_indices_prunes_dominated_and_enforces_marginal_gate() {
        let candidates = vec![
            // 0: Dominated by #1 (same life, lower DPS)
            (9_000.0, 1250, 14),
            // 1: Great knee: -5% DPS, +25% Life (ratio 5.0) -> KEEP
            (9_500.0, 1250, 14),
            // 2: Bad marginal follow-up: vs #1 (-10.5% DPS for +1.6% Life, ratio 0.15) -> REJECT
            (8_500.0, 1270, 13),
            // 3: Strong second step: vs #1 (-15.8% DPS for +24% Life, ratio 1.52) -> KEEP
            (8_000.0, 1550, 12),
        ];

        let picks = select_power_pareto_indices(10_000.0, 1000, &candidates, 3);
        assert_eq!(
            picks,
            vec![
                (1, "Balanced (-5% DPS, +25% Life)".to_owned()),
                (3, "Balanced (-20% DPS, +55% Life)".to_owned()),
            ]
        );
    }

    #[test]
    fn test_select_power_pareto_indices_and_gate_extremes_and_bad_trades() {
        // Low-life leveling char (L0 = 400): +20 Life (+5%) is rejected by the >=50 abs floor.
        assert!(select_power_pareto_indices(1000.0, 400, &[(980.0, 420, 5)], 3).is_empty());

        // Endgame Hammerdin (L0 = 3500): +80 Life (+2.3%) is rejected by the >=5% floor.
        assert!(select_power_pareto_indices(20_000.0, 3500, &[(19_800.0, 3580, 20)], 3).is_empty());

        // Nova Sorc dropping 1-2 Sparking GCs (-6.8% DPS / +5.5% Life = 0.81x) -> rejected.
        let nova_cands = vec![(5760.0, 1926, 14), (5350.0, 2026, 13)];
        assert!(select_power_pareto_indices(6179.0, 1826, &nova_cands, 3).is_empty());

        // Golden-test Nightmare Sorc (L0 = 1123): #2 (+78 Life / +6.95%, -6.08% DPS = 1.14x) passes,
        // while #3 (+47 Life over #2 = +3.9%) is rejected.
        let nm_cands = vec![(9133.0, 1201, 11), (8541.0, 1248, 10)];
        let picks_nm = select_power_pareto_indices(9724.0, 1123, &nm_cands, 3);
        assert_eq!(
            picks_nm,
            vec![(0, "Balanced (-6% DPS, +7% Life)".to_owned())]
        );
    }

    #[test]
    fn test_select_power_pareto_indices_limit_2_picks_best_efficiency_knee() {
        let candidates = vec![
            (9_400.0, 1070, 14), // -6% DPS, +7% Life (1.17x)
            (8_800.0, 1360, 13), // -12% DPS, +36% Life (3.0x)
        ];
        let picks = select_power_pareto_indices(10_000.0, 1000, &candidates, 2);
        assert_eq!(
            picks,
            vec![(1, "Balanced (-12% DPS, +36% Life)".to_owned())]
        );
    }

    #[test]
    fn test_select_power_pareto_indices_subsampling_zero_loss_label_and_non_finite() {
        // Non-finite d0 / candidate DPS are safely ignored.
        assert!(power_pareto_dps_floors(f64::NAN, 0, 3).is_empty());
        assert!(
            select_power_pareto_indices(f64::INFINITY, 1000, &[(9500.0, 1200, 10)], 3).is_empty()
        );

        // 4 passing candidates capped to max_extra = 2 (limit = 3): keeps first and last,
        // including zero-DPS-loss label ("Balanced (+10% Life)").
        let candidates = vec![
            (f64::NAN, 5000, 99),
            (10_000.0, 1100, 15), // 1: 0% DPS loss, +10% Life -> "Balanced (+10% Life)"
            (9_500.0, 1250, 14),  // 2: passes
            (9_000.0, 1450, 13),  // 3: passes
            (8_500.0, 1700, 12),  // 4: passes
        ];
        let picks = select_power_pareto_indices(10_000.0, 1000, &candidates, 3);
        assert_eq!(
            picks,
            vec![
                (1, "Balanced (+10% Life)".to_owned()),
                (4, "Balanced (-15% DPS, +70% Life)".to_owned()),
            ]
        );
    }

    #[test]
    fn test_optimize_power_pareto_preserves_opt1_fcr_bp_for_casters() {
        let mk = |name: &str, slot: engine::Slot, fcr: i32, skills: i32, life: i32| ItemSpec {
            name: name.to_owned(),
            slot,
            stats: engine::Stats {
                fcr,
                all_skills: skills,
                life,
                ..Default::default()
            },
            ..Default::default()
        };

        // Base weapon + shield gives 75% FCR.
        // Fast Ring (+50 FCR) hits 125% FCR (9f Paladin BP -> max DPS).
        // Life Ring (+1 skill, +250 life, 0 FCR) drops to 75% FCR (10f) with only ~5% lower DPS
        // and +25% life — must be rejected because Power Pareto locks Option #1's FCR BP.
        let items = vec![
            mk("HotO", engine::Slot::Weapon, 40, 3, 0),
            mk("Spirit", engine::Slot::Shield, 35, 2, 0),
            mk("Fast Ring", engine::Slot::Ring, 50, 0, 0),
            mk("Life Ring", engine::Slot::Ring, 0, 1, 250),
        ];

        let constraints = BuildConstraints {
            mode: engine::SearchMode::Power,
            offense: engine::OffenseProfile::Caster,
            character: engine::CharacterStats {
                char_class: engine::CharClass::Paladin,
                char_level: 90,
                base_life: 1000,
                base_hell_res: 0,
                use_bo: false,
                ..Default::default()
            },
            skills: engine::SkillModel::Caster(engine::CasterSkillModel {
                spell_dmg: (0..=40).map(|l| 1000.0 + f64::from(l) * 150.0).collect(),
                ..Default::default()
            }),
            min_fcr: 0,
            min_fhr: 0,
            min_fr: 0,
            min_lr: 0,
            min_cr: 0,
            min_pr: 0,
            max_charm_slots: 0,
            limit: 3,
            ..Default::default()
        };

        let opts = optimize_power_pareto(&items, &[], &constraints).expect("pareto ok");
        assert_eq!(
            opts.len(),
            1,
            "must not drop from 125% FCR to 75% FCR for life"
        );
        assert_eq!(opts[0].1.fcr_bp, 125);

        // Positive case: a second 125% FCR option trading 1 skill for +250 life IS surfaced.
        let mut items_with_safe = items.clone();
        items_with_safe.push(mk("Safe Ring", engine::Slot::Ring, 50, -1, 250));
        // Give Fast Ring +1 skill so Safe Ring is a pure -1 skill / +250 life trade at 125% FCR.
        items_with_safe[2].stats.all_skills = 1;
        items_with_safe[4].stats.all_skills = 0;
        let opts_safe =
            optimize_power_pareto(&items_with_safe, &[], &constraints).expect("pareto safe ok");
        assert_eq!(opts_safe.len(), 2);
        assert_eq!(opts_safe[1].1.fcr_bp, 125);
        assert_eq!(opts_safe[1].1.life_bo, 1500);

        // Lightning Sorc case: Option #1 at 117% FCR must not drop to 105% FCR.
        let light_items = vec![
            mk("HotO", engine::Slot::Weapon, 40, 3, 0),
            mk("Spirit", engine::Slot::Shield, 35, 2, 0),
            mk("Viper", engine::Slot::Armor, 30, 1, 0),
            mk("Fast Ring", engine::Slot::Ring, 12, 0, 0),
            mk("Life Ring", engine::Slot::Ring, 0, 1, 250),
        ];
        let light_constraints = BuildConstraints {
            character: engine::CharacterStats {
                char_class: engine::CharClass::Sorceress,
                ..constraints.character
            },
            skills: engine::SkillModel::Caster(engine::CasterSkillModel {
                spell_dmg: (0..=40).map(|l| 1000.0 + f64::from(l) * 150.0).collect(),
                spell_uses_light_fcr: true,
                ..Default::default()
            }),
            ..constraints
        };
        let light_opts =
            optimize_power_pareto(&light_items, &[], &light_constraints).expect("light pareto ok");
        assert_eq!(
            light_opts.len(),
            1,
            "Lightning Sorc must not drop from 117% FCR to 105% FCR"
        );
        assert!(light_opts[0].1.fcr >= 117);
    }
}
