//! Multi-option optimizer search strategies (Power Pareto sweep and Speed FHR probe).

use engine::{BuildConstraints, CharmSpec, ItemSpec, optimize_builds_core};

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
pub(crate) fn optimize_speed_fhr_probe(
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
pub(crate) fn optimize_power_pareto(
    items: &[ItemSpec],
    charms: &[CharmSpec],
    constraints: &BuildConstraints,
) -> Result<Vec<(String, engine::BuildResult)>, engine::EngineError> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sorc::{SORCERESS_FHR_BPS, SORCERESS_FHR_FRAMES};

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
        assert_eq!(opts[0].1.fhr_bp, 86);
        assert!(opts[0].0.starts_with("Max FRW"));
        assert_eq!(opts[1].1.fhr_bp, 142);
        assert_eq!(opts[1].0, "Higher FHR BP (142%, 6f)");
    }

    #[test]
    fn test_power_pareto_dps_floors_clamping_and_dedup() {
        assert!(power_pareto_dps_floors(0.0, 0, 3).is_empty());
        assert!(power_pareto_dps_floors(1000.0, 0, 1).is_empty());

        assert_eq!(
            power_pareto_dps_floors(1000.0, 0, 3),
            vec![950, 900, 850, 800]
        );

        assert_eq!(power_pareto_dps_floors(1000.0, 880, 3), vec![950, 900, 880]);

        let floors_5 = power_pareto_dps_floors(10_000.0, 0, 5);
        assert_eq!(floors_5.len(), 6);
        assert_eq!(floors_5[0], 9600);
        assert_eq!(*floors_5.last().unwrap(), 8000);
    }

    #[test]
    fn test_select_power_pareto_indices_prunes_dominated_and_enforces_marginal_gate() {
        let candidates = vec![
            (9_000.0, 1250, 14),
            (9_500.0, 1250, 14),
            (8_500.0, 1270, 13),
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
        assert!(select_power_pareto_indices(1000.0, 400, &[(980.0, 420, 5)], 3).is_empty());
        assert!(select_power_pareto_indices(20_000.0, 3500, &[(19_800.0, 3580, 20)], 3).is_empty());

        let nova_cands = vec![(5760.0, 1926, 14), (5350.0, 2026, 13)];
        assert!(select_power_pareto_indices(6179.0, 1826, &nova_cands, 3).is_empty());

        let nm_cands = vec![(9133.0, 1201, 11), (8541.0, 1248, 10)];
        let picks_nm = select_power_pareto_indices(9724.0, 1123, &nm_cands, 3);
        assert_eq!(
            picks_nm,
            vec![(0, "Balanced (-6% DPS, +7% Life)".to_owned())]
        );
    }

    #[test]
    fn test_select_power_pareto_indices_limit_2_picks_best_efficiency_knee() {
        let candidates = vec![(9_400.0, 1070, 14), (8_800.0, 1360, 13)];
        let picks = select_power_pareto_indices(10_000.0, 1000, &candidates, 2);
        assert_eq!(
            picks,
            vec![(1, "Balanced (-12% DPS, +36% Life)".to_owned())]
        );
    }

    #[test]
    fn test_select_power_pareto_indices_subsampling_zero_loss_label_and_non_finite() {
        assert!(power_pareto_dps_floors(f64::NAN, 0, 3).is_empty());
        assert!(
            select_power_pareto_indices(f64::INFINITY, 1000, &[(9500.0, 1200, 10)], 3).is_empty()
        );

        let candidates = vec![
            (f64::NAN, 5000, 99),
            (10_000.0, 1100, 15),
            (9_500.0, 1250, 14),
            (9_000.0, 1450, 13),
            (8_500.0, 1700, 12),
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

        let mut items_with_safe = items.clone();
        items_with_safe.push(mk("Safe Ring", engine::Slot::Ring, 50, -1, 250));
        items_with_safe[2].stats.all_skills = 1;
        items_with_safe[4].stats.all_skills = 0;
        let opts_safe =
            optimize_power_pareto(&items_with_safe, &[], &constraints).expect("pareto safe ok");
        assert_eq!(opts_safe.len(), 2);
        assert_eq!(opts_safe[1].1.fcr_bp, 125);
        assert_eq!(opts_safe[1].1.life_bo, 1500);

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
