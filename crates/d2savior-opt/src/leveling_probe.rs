//! Class-agnostic leveling breakpoint probe and trade-off alternative collector.

use std::collections::{BTreeSet, HashSet};

use engine::{
    BuildConstraints, BuildResult, CharmSpec, EngineError, ItemSpec, OffenseProfile, SearchMode,
    optimize_builds_with_baseline,
};

use crate::common::CharacterBaseline;
use crate::presets::{ConstraintOverrides, PresetStrategy, ResolvedPreset};

/// Default elemental resist floor for the DPS-first (`mode="leveling"`) probe,
/// clamped to `opt1`'s achieved resists so the floor is always feasible.
pub const LEVELING_DPS_RES_FLOOR: i32 = 50;

/// Configuration describing class-specific breakpoint tables and probe behavior.
#[derive(Debug, Clone, Copy)]
pub struct LevelingProbeConfig<'a> {
    pub offense: &'a str,
    pub is_caster: bool,
    pub is_smite: bool,
    pub fcr_bps: &'a [i32],
    pub fhr_bps: &'a [i32],
    pub fhr_frames: &'a [(i32, i32)],
    pub fcr_frames: &'a [(i32, i32)],
}

fn lookup_frames(table: &[(i32, i32)], bp: i32, fallback: i32) -> i32 {
    let base = table
        .iter()
        .find(|&&(k, _)| k == 0)
        .map_or(fallback, |&(_, v)| v);
    table
        .iter()
        .find(|&&(k, _)| k == bp)
        .map_or(base, |&(_, v)| v)
}

const fn dps_probe_res_floor(opt1_res: i32, floor_res: i32) -> i32 {
    let capped = if opt1_res < LEVELING_DPS_RES_FLOOR {
        opt1_res
    } else {
        LEVELING_DPS_RES_FLOOR
    };
    if floor_res > capped {
        floor_res
    } else {
        capped
    }
}

fn step_below_bp(bp: i32, table: &[i32]) -> Option<i32> {
    table.iter().copied().filter(|&b| b < bp).max()
}

fn clamped_below(bp: i32, table: &[i32], floor: i32) -> Option<i32> {
    match step_below_bp(bp, table) {
        Some(step) if step >= floor => Some(step),
        _ if floor < bp => Some(floor),
        _ => None,
    }
}

const fn eff_leveling_skills(res: &BuildResult, has_aura: bool) -> i32 {
    let extra = if has_aura {
        res.aura_skill_bonus
    } else {
        res.action_skill_bonus
    };
    res.skills + res.primary_skill_bonus + extra
}

#[derive(Debug, PartialEq, Eq, Hash)]
struct DedupKey {
    fhr_bp: i32,
    fcr_bp: i32,
    eff_skills: i32,
    dps_rounded: i64,
    cb: i32,
    ias_bp: i32,
    cbf: bool,
    fr: i32,
    lr: i32,
    cr: i32,
    pr: i32,
    life_bo: i32,
    frw: i32,
    items: Vec<(engine::Slot, String)>,
    charms: Vec<String>,
}

fn result_dedup_key(res: &BuildResult, is_caster: bool, has_aura: bool) -> DedupKey {
    let mut items: Vec<(engine::Slot, String)> = res
        .items
        .iter()
        .map(|it| (it.slot, it.name.clone()))
        .collect();
    items.sort();
    let mut charms: Vec<String> = res.charms.iter().map(|c| c.name.clone()).collect();
    charms.sort();
    DedupKey {
        fhr_bp: res.fhr_bp,
        fcr_bp: if is_caster { res.fcr_bp } else { 0 },
        eff_skills: eff_leveling_skills(res, has_aura),
        dps_rounded: res.dps.round() as i64,
        cb: res.cb,
        ias_bp: res.ias_bp,
        cbf: res.cbf,
        fr: res.fr,
        lr: res.lr,
        cr: res.cr,
        pr: res.pr,
        life_bo: res.life_bo,
        frw: res.frw,
        items,
        charms,
    }
}

fn dps_gain_label(opt1: &BuildResult, res: &BuildResult) -> Option<&'static str> {
    if !(opt1.dps > 0.0 && res.dps > opt1.dps * 1.02) {
        return None;
    }
    if opt1.raw_dps > 0.0 && res.raw_dps > 0.0 && res.raw_dps <= opt1.raw_dps * 1.005 {
        Some("Higher Effective DPS")
    } else {
        Some("Higher DPS")
    }
}

fn describe_lower_fhr_tradeoff(
    opt1: &BuildResult,
    res: &BuildResult,
    fhr_frames: &[(i32, i32)],
    sk_diff: i32,
    res_diff: i32,
    is_caster: bool,
) -> String {
    let frames = lookup_frames(fhr_frames, res.fhr_bp, 9);
    let prefix = format!("Lower FHR BP ({}%, {frames}f)", res.fhr_bp);
    let dps_label = dps_gain_label(opt1, res);
    let gained_ias = !is_caster && res.ias_bp > opt1.ias_bp;
    if let Some(label) = dps_label {
        if res_diff > 0 {
            return format!("{prefix} — {label} & Resists");
        }
        return format!("{prefix} — {label}");
    }
    if sk_diff > 0 && res_diff > 0 {
        return format!("{prefix} — Higher Skills & Resists");
    }
    if gained_ias && sk_diff > 0 {
        return format!("{prefix} — Higher IAS & Skills");
    }
    if gained_ias && res_diff > 0 {
        return format!("{prefix} — Higher IAS & Resists");
    }
    if res_diff > 0 && res.frw > opt1.frw {
        return format!("{prefix} — Better Resists & FRW");
    }
    if res_diff > 0 {
        return format!("{prefix} — Better Resists");
    }
    if gained_ias {
        return format!("{prefix} — Higher IAS");
    }
    if sk_diff > 0 {
        return format!("{prefix} — Higher Skills");
    }
    if !is_caster && res.cb > opt1.cb {
        return format!("{prefix} — Higher Crushing Blow");
    }
    if res.cbf && !opt1.cbf {
        return format!("{prefix} — Cannot Be Frozen");
    }
    if res.life_bo > opt1.life_bo || res.frw > opt1.frw {
        return format!("{prefix} — More Life / FRW");
    }
    prefix
}

/// Describe the trade-off of `res` relative to the high-breakpoint `opt1` build.
#[must_use]
pub fn describe_leveling_tradeoff(
    opt1: &BuildResult,
    res: &BuildResult,
    cfg: &LevelingProbeConfig<'_>,
    has_aura: bool,
) -> String {
    let res_diff = (res.fr + res.lr + res.cr + res.pr) - (opt1.fr + opt1.lr + opt1.cr + opt1.pr);
    let sk_diff = eff_leveling_skills(res, has_aura) - eff_leveling_skills(opt1, has_aura);

    if res.fhr_bp < opt1.fhr_bp {
        return describe_lower_fhr_tradeoff(
            opt1,
            res,
            cfg.fhr_frames,
            sk_diff,
            res_diff,
            cfg.is_caster,
        );
    }
    if cfg.is_caster && res.fcr_bp < opt1.fcr_bp {
        let fcr_f = lookup_frames(cfg.fcr_frames, res.fcr_bp, 15);
        if res_diff > 0 {
            return format!("Lower FCR BP ({}%, {fcr_f}f) — Better Resists", res.fcr_bp);
        }
        if sk_diff > 0 {
            return format!("Lower FCR BP ({}%, {fcr_f}f) — Higher Skills", res.fcr_bp);
        }
        return format!("Lower FCR BP ({}%, {fcr_f}f)", res.fcr_bp);
    }
    if res_diff > 0 {
        return "Max Resist Cap".to_owned();
    }
    if cfg.is_smite && res.cb > opt1.cb {
        return "Max Smite Offense (CB/IAS)".to_owned();
    }
    if let Some(label) = dps_gain_label(opt1, res) {
        return label.to_owned();
    }
    if !cfg.is_caster && res.ias_bp > opt1.ias_bp {
        return "Higher IAS".to_owned();
    }
    if sk_diff > 0 {
        return "Max Skill Damage".to_owned();
    }
    if res.cbf && !opt1.cbf {
        return "Cannot Be Frozen".to_owned();
    }
    if res.life_bo > opt1.life_bo || res.frw > opt1.frw {
        return "More Life / FRW".to_owned();
    }
    "Balanced Alternative".to_owned()
}

/// Format the Option 1 label for a leveling breakpoint probe result.
#[must_use]
pub fn format_opt1_label(opt1: &BuildResult, fhr_frames: &[(i32, i32)], is_caster: bool) -> String {
    let frames = lookup_frames(fhr_frames, opt1.fhr_bp, 9);
    if is_caster {
        format!(
            "High Breakpoint ({}% FCR / {}% FHR, {frames}f)",
            opt1.fcr_bp, opt1.fhr_bp
        )
    } else {
        format!("High Breakpoint ({}% FHR, {frames}f)", opt1.fhr_bp)
    }
}

struct ProbeBuilder<'a> {
    baseline: &'a CharacterBaseline,
    overrides: Option<&'a ConstraintOverrides>,
    offense: &'a str,
}

impl ProbeBuilder<'_> {
    fn build(
        &self,
        mode: SearchMode,
        limit: usize,
        min_fcr: i32,
        min_fhr: i32,
        res_floors: Option<(i32, i32, i32)>,
    ) -> BuildConstraints {
        let mut c = self.baseline.build_constraints(mode, limit);
        if let Some(ov) = self.overrides {
            ov.apply_to(&mut c);
        }
        c.mode = mode;
        c.limit = limit;
        c.offense = self.offense.parse().unwrap_or(OffenseProfile::Caster);
        c.min_fcr = min_fcr;
        c.min_fhr = min_fhr;
        if let Some((fr, lr, cr)) = res_floors {
            c.min_fr = fr;
            c.min_lr = lr;
            c.min_cr = cr;
        }
        c
    }
}

/// Probe the highest feasible FCR (if caster) and FHR breakpoint for leveling Option 1.
pub fn probe_leveling_opt1(
    items: &[ItemSpec],
    charms: &[CharmSpec],
    baseline: &CharacterBaseline,
    cfg: &LevelingProbeConfig<'_>,
    overrides: Option<&ConstraintOverrides>,
) -> Result<Option<BuildResult>, EngineError> {
    let builder = ProbeBuilder {
        baseline,
        overrides,
        offense: cfg.offense,
    };
    let floor_fcr = overrides.and_then(|o| o.min_fcr).unwrap_or(0);
    let floor_fhr = overrides.and_then(|o| o.min_fhr).unwrap_or(0);
    let mut best_fcr_bp = floor_fcr;

    if cfg.is_caster {
        let mut fcr_cands: BTreeSet<i32> = BTreeSet::new();
        fcr_cands.insert(floor_fcr);
        for &b in cfg.fcr_bps {
            if b >= floor_fcr {
                fcr_cands.insert(b);
            }
        }
        let mut found_fcr = false;
        for fcr_cand in fcr_cands.into_iter().rev() {
            let c = builder.build(SearchMode::LevelingRes, 1, fcr_cand, floor_fhr, None);
            if !optimize_builds_with_baseline(items, charms, &c, None)?.is_empty() {
                best_fcr_bp = fcr_cand;
                found_fcr = true;
                break;
            }
        }
        if !found_fcr {
            return Ok(None);
        }
    }

    let mut fhr_cands: BTreeSet<i32> = BTreeSet::new();
    fhr_cands.insert(floor_fhr);
    for &b in cfg.fhr_bps {
        if b >= floor_fhr {
            fhr_cands.insert(b);
        }
    }
    for fhr_cand in fhr_cands.into_iter().rev() {
        let c = builder.build(SearchMode::LevelingRes, 1, best_fcr_bp, fhr_cand, None);
        let probe = optimize_builds_with_baseline(items, charms, &c, None)?;
        if let Some(first) = probe.into_iter().next() {
            return Ok(Some(first));
        }
    }
    Ok(None)
}

/// Collect distinct leveling trade-off alternatives anchored on `opt1`.
pub fn collect_leveling_alternatives(
    items: &[ItemSpec],
    charms: &[CharmSpec],
    baseline: &CharacterBaseline,
    opt1: BuildResult,
    limit: usize,
    cfg: &LevelingProbeConfig<'_>,
    overrides: Option<&ConstraintOverrides>,
) -> Result<Vec<(String, BuildResult)>, EngineError> {
    let builder = ProbeBuilder {
        baseline,
        overrides,
        offense: cfg.offense,
    };
    let has_aura = baseline.skills.melee().is_some_and(|m| m.has_aura);
    let floor_fcr = overrides.and_then(|o| o.min_fcr).unwrap_or(0);
    let floor_fhr = overrides.and_then(|o| o.min_fhr).unwrap_or(0);

    let mut seen: HashSet<DedupKey> = HashSet::new();
    seen.insert(result_dedup_key(&opt1, cfg.is_caster, has_aura));

    let opt1_label = format_opt1_label(&opt1, cfg.fhr_frames, cfg.is_caster);
    let mut extras: Vec<(String, BuildResult)> = Vec::new();
    let max_extras = limit.saturating_sub(1);

    let mut try_add = |c: &BuildConstraints,
                       score_baseline: Option<&BuildResult>|
     -> Result<Option<BuildResult>, EngineError> {
        if extras.len() >= max_extras {
            return Ok(None);
        }
        let results = optimize_builds_with_baseline(items, charms, c, score_baseline)?;
        let first = results.first().cloned();
        for res in results {
            if extras.len() >= max_extras {
                break;
            }
            let key = result_dedup_key(&res, cfg.is_caster, has_aura);
            if seen.insert(key) {
                let label = describe_leveling_tradeoff(&opt1, &res, cfg, has_aura);
                extras.push((label, res));
            }
        }
        Ok(first)
    };

    let dps_res_floors = Some((
        dps_probe_res_floor(opt1.fr, overrides.and_then(|o| o.min_fr).unwrap_or(0)),
        dps_probe_res_floor(opt1.lr, overrides.and_then(|o| o.min_lr).unwrap_or(0)),
        dps_probe_res_floor(opt1.cr, overrides.and_then(|o| o.min_cr).unwrap_or(0)),
    ));
    let fhr_below = clamped_below(opt1.fhr_bp, cfg.fhr_bps, floor_fhr);
    let fhr_below_2 = fhr_below.and_then(|b| clamped_below(b, cfg.fhr_bps, floor_fhr));
    let fcr_below = if cfg.is_caster {
        clamped_below(opt1.fcr_bp, cfg.fcr_bps, floor_fcr)
    } else {
        None
    };
    let caster_fcr_floor = if cfg.is_caster {
        opt1.fcr_bp.max(floor_fcr)
    } else {
        floor_fcr
    };

    let mut best_res_owned: Option<BuildResult> = None;
    if let Some(fhr_b) = fhr_below {
        let c = builder.build(
            SearchMode::LevelingRes,
            1,
            caster_fcr_floor,
            fhr_b.max(floor_fhr),
            None,
        );
        let base_ref = best_res_owned.as_ref().unwrap_or(&opt1);
        if let Some(found) = try_add(&c, Some(base_ref))? {
            best_res_owned = Some(found);
        }
    }
    if cfg.is_caster
        && let Some(fcr_b) = fcr_below
    {
        let c = builder.build(
            SearchMode::LevelingRes,
            1,
            fcr_b.max(floor_fcr),
            fhr_below.unwrap_or(0).max(floor_fhr),
            None,
        );
        let base_ref = best_res_owned.as_ref().unwrap_or(&opt1);
        let _ = try_add(&c, Some(base_ref))?;
    }
    if let Some(fhr_b2) = fhr_below_2 {
        let c = builder.build(
            SearchMode::LevelingRes,
            1,
            caster_fcr_floor,
            fhr_b2.max(floor_fhr),
            None,
        );
        let base_ref = best_res_owned.as_ref().unwrap_or(&opt1);
        if let Some(found) = try_add(&c, Some(base_ref))? {
            best_res_owned = Some(found);
        }
    }
    if fhr_below_2.is_some_and(|b| b > floor_fhr)
        || (cfg.is_caster && fcr_below.is_some_and(|b| b > floor_fcr))
    {
        let c = builder.build(SearchMode::LevelingRes, 1, floor_fcr, floor_fhr, None);
        let base_ref = best_res_owned.as_ref().unwrap_or(&opt1);
        let _ = try_add(&c, Some(base_ref))?;
    }

    let c_dps = builder.build(
        SearchMode::Leveling,
        1,
        floor_fcr,
        floor_fhr,
        dps_res_floors,
    );
    let _ = try_add(&c_dps, Some(&opt1))?;

    let c_max_res = builder.build(
        SearchMode::MaxRes,
        1,
        floor_fcr,
        fhr_below.unwrap_or(0).max(floor_fhr),
        None,
    );
    let _ = try_add(&c_max_res, Some(&opt1))?;

    if !baseline.gear_policy.is_all_fixed() {
        let c_res_lim = builder.build(SearchMode::LevelingRes, limit, floor_fcr, floor_fhr, None);
        let _ = try_add(&c_res_lim, None)?;

        let c_dps_lim = builder.build(
            SearchMode::Leveling,
            limit,
            floor_fcr,
            floor_fhr,
            dps_res_floors,
        );
        let _ = try_add(&c_dps_lim, None)?;
    }

    let mut collected = Vec::with_capacity(1 + extras.len());
    collected.push((opt1_label, opt1));
    collected.extend(extras);
    Ok(collected)
}

/// Return `true` when a leveling preset dispatches to the two-pass breakpoint probe.
#[must_use]
pub fn uses_leveling_probe(
    preset: &ResolvedPreset,
    overrides: Option<&ConstraintOverrides>,
) -> bool {
    let has_mode_override = overrides.is_some_and(|o| o.mode.is_some());
    preset.strategy == Some(PresetStrategy::LevelingProbe)
        && !has_mode_override
        && preset.mode == SearchMode::LevelingRes
}
