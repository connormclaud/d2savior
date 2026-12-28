use super::*;
use crate::dps::{OffenseProfile, WeaponClass};
use crate::types::{
    CharClass, CharacterStats, Half, MeleeSkillModel, SkillModel, Slot, TargetProfile,
};

fn new_solver<'a>(
    pool: &[&'a CharmSpec],
    c: &'a BuildConstraints,
    mode: SearchMode,
) -> CharmSolver<'a> {
    c.validate().expect("valid test constraints");
    super::CharmSolver::new_with_mode(pool, c, mode)
}

#[test]
fn test_charm_stat_ub_respects_max_slots_and_rounds_up_partial() {
    let charms = [
        CharmSpec {
            name: "Ruby SC".to_string(),
            size: 1,
            fr: 11,
            skills: 1,
            ..Default::default()
        },
        CharmSpec {
            name: "Ruby GC".to_string(),
            size: 3,
            fr: 28,
            skills: 1,
            ..Default::default()
        },
        CharmSpec {
            name: "Ruby LC".to_string(),
            size: 2,
            fr: 15,
            ..Default::default()
        },
        CharmSpec {
            name: "Sunder".to_string(),
            size: 3,
            fr: -70,
            ..Default::default()
        },
    ];
    let refs: Vec<&CharmSpec> = charms.iter().collect();

    assert_eq!(charm_stat_ub(&refs, 0, |c| c.fr), 0);
    // 1 slot: takes whole SC (density 11/1 = 11).
    assert_eq!(charm_stat_ub(&refs, 1, |c| c.fr), 11);
    // 2 slots: takes SC (11, 1 slot), remaining 1 slot on GC (28/3 = 9.33 -> ceil = 10) => 21.
    assert_eq!(charm_stat_ub(&refs, 2, |c| c.fr), 21);
    // 3 slots: takes SC (11, 1 slot), remaining 2 slots on GC (56/3 = 18.67 -> ceil = 19) => 30.
    assert_eq!(charm_stat_ub(&refs, 3, |c| c.fr), 30);
    // Skills: SC (1/1=1) + GC partial 1/3 with max_slots=2 => 1 + ceil(1*1/3) = 2.
    assert_eq!(charm_stat_ub(&refs, 2, |c| c.skills), 2);
    // Pool total fr (positive only) = 54, strictly larger than slot-bounded UB 30.
    assert_eq!(charm_stat_ub(&refs, 10, |c| c.fr), 54);
}

#[test]
fn test_greedy_charms_falls_back_to_res_first_on_tight_slots() {
    let charms = [
        CharmSpec {
            name: "FHR SC".to_string(),
            size: 1,
            fhr: 5,
            ..Default::default()
        },
        CharmSpec {
            name: "Hybrid LC".to_string(),
            size: 2,
            fhr: 5,
            fr: 15,
            ..Default::default()
        },
        CharmSpec {
            name: "Ruby SC".to_string(),
            size: 1,
            fr: 11,
            ..Default::default()
        },
    ];
    let pool: Vec<&CharmSpec> = charms.iter().collect();

    let c = BuildConstraints {
        character: CharacterStats {
            base_hell_res: 0,
            ..Default::default()
        },
        min_fhr: 5,
        min_fr: 25,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 3,
        ..Default::default()
    };

    // FHR-first spends 1 slot on FHR SC and cannot reach 25 FR in the remaining 2 slots.
    assert!(greedy_charms_pass(&[], &pool, &c, (0, 0), SearchMode::Power, true).is_none());

    // Res-first picks Ruby SC + Hybrid LC, hitting both 26 FR and 5 FHR in 3 slots.
    let chosen = greedy_charms(&[], &pool, &c, (0, 0), SearchMode::Power)
        .expect("res-first fallback should satisfy tight FHR + FR constraints");
    let names: Vec<&str> = chosen.iter().map(|ch| ch.name.as_str()).collect();
    assert_eq!(names, vec!["Ruby SC", "Hybrid LC"]);
}

#[test]
fn test_charm_stat_ub_deduplicates_unique_id() {
    let torch = CharmSpec {
        name: "Hellfire Torch".to_string(),
        size: 2,
        skills: 3,
        unique_id: Some(400),
        ..Default::default()
    };
    let torches = [torch.clone(), torch.clone(), torch];
    let refs: Vec<&CharmSpec> = torches.iter().collect();

    assert_eq!(charm_stat_ub(&refs, 10, |c| c.skills), 3);
}

#[test]
fn test_greedy_charms_skips_negative_res_filler_breaking_target() {
    let charms = [
        CharmSpec {
            name: "Ruby SC".to_string(),
            size: 1,
            fr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "Toxic Sunder".to_string(),
            size: 3,
            fr: -70,
            mf: 20,
            life: 40,
            skills: 1,
            ..Default::default()
        },
    ];
    let pool: Vec<&CharmSpec> = charms.iter().collect();

    // Base hell res = 70 + 11 from Ruby SC = 81 >= min_fr 75.
    // Picking Toxic Sunder (-70 FR) in MF/skill/life pass would drop FR to 11 < 75.
    let c = BuildConstraints {
        character: CharacterStats {
            base_hell_res: 70,
            ..Default::default()
        },
        min_fhr: 0,
        min_fr: 75,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 10,
        ..Default::default()
    };
    let chosen = greedy_charms(&[], &pool, &c, (0, 0), SearchMode::Mf)
        .expect("negative-res filler should be skipped so FR target stays satisfied");
    assert!(!chosen.iter().any(|ch| ch.name == "Toxic Sunder"));
}

#[test]
fn test_shrink_charm_pool_respects_multiplicity_and_unique_ids() {
    let good_sc = CharmSpec {
        name: "Good SC".to_string(),
        size: 1,
        lr: 11,
        life: 20,
        ..Default::default()
    };
    let plain_sc = CharmSpec {
        name: "Plain SC".to_string(),
        size: 1,
        lr: 11,
        ..Default::default()
    };
    let torch_hi = CharmSpec {
        name: "Torch 20/20".to_string(),
        size: 2,
        skills: 3,
        fr: 20,
        lr: 20,
        cr: 20,
        pr: 20,
        unique_id: Some(400),
        ..Default::default()
    };
    let torch_lo = CharmSpec {
        name: "Torch 10/10".to_string(),
        size: 2,
        skills: 3,
        fr: 10,
        lr: 10,
        cr: 10,
        pr: 10,
        unique_id: Some(400),
        ..Default::default()
    };

    // With max_slots = 3, good_sc (1 copy) + 4 plain_sc copies -> 1 good_sc + 2 plain_sc kept (total 3).
    // torch_lo is strictly dominated by same-unique_id torch_hi and dropped.
    let raw = [
        &good_sc, &plain_sc, &plain_sc, &plain_sc, &plain_sc, &torch_hi, &torch_lo,
    ];
    let shrunk = shrink_charm_pool(&raw, 3);
    assert_eq!(shrunk.iter().filter(|c| c.name == "Good SC").count(), 1);
    assert_eq!(shrunk.iter().filter(|c| c.name == "Plain SC").count(), 2);
    assert_eq!(shrunk.iter().filter(|c| c.name == "Torch 20/20").count(), 1);
    assert_eq!(shrunk.iter().filter(|c| c.name == "Torch 10/10").count(), 0);
}

#[test]
fn test_charm_solver_recovers_when_greedy_misses_feasibility_or_main_score() {
    // Case 1 (feasibility): Greedy picks Str LC (6/2 = 3.0 str/slot > 2.0), leaving only 1 slot
    // so Str/Res LC (2 slots) cannot fit. Exact solver picks Str/FHR SC (1) + Str/Res LC (2) = 6 STR, 5 FHR, 15 FR.
    let charms_feas = [
        CharmSpec {
            name: "Str LC".to_string(),
            size: 2,
            str_bonus: 6,
            ..Default::default()
        },
        CharmSpec {
            name: "Str/FHR SC".to_string(),
            size: 1,
            str_bonus: 2,
            fhr: 5,
            ..Default::default()
        },
        CharmSpec {
            name: "Str/Res LC".to_string(),
            size: 2,
            str_bonus: 4,
            fr: 15,
            ..Default::default()
        },
    ];
    let pool_feas: Vec<&CharmSpec> = charms_feas.iter().collect();
    let c_feas = BuildConstraints {
        character: CharacterStats {
            base_hell_res: 0,
            ..Default::default()
        },
        min_fhr: 5,
        min_fr: 15,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 3,
        ..Default::default()
    };
    let leaf = Stats::default();
    assert!(greedy_charms(&[], &pool_feas, &c_feas, (6, 0), SearchMode::Power).is_none());
    let mut solver_feas = new_solver(&pool_feas, &c_feas, SearchMode::Power);
    let exact = solver_feas
        .solve(&[], leaf, (6, 0))
        .expect("exact charm solver should find Str/FHR SC + Str/Res LC");
    let names: Vec<&str> = exact.iter().map(|ch| ch.name.as_str()).collect();
    assert!(names.contains(&"Str/FHR SC") && names.contains(&"Str/Res LC"));

    // Case 2 (main score): In 5 slots needing 5 FHR and 15 FR, greedy picks FHR SC (5/1=5.0)
    // + 2x FR SC (11/1=11.0) = 3 slots, leaving 2 slots (cannot fit size-3 Skill GC -> 0 skills).
    // Exact solver picks Hybrid LC (size 2, 5 FHR, 15 FR) + Skill GC (size 3, +1 skill) = 1 skill.
    let charms_sk = [
        CharmSpec {
            name: "FHR SC".to_string(),
            size: 1,
            fhr: 5,
            ..Default::default()
        },
        CharmSpec {
            name: "FR SC A".to_string(),
            size: 1,
            fr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "FR SC B".to_string(),
            size: 1,
            fr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "Hybrid LC".to_string(),
            size: 2,
            fhr: 5,
            fr: 15,
            ..Default::default()
        },
        CharmSpec {
            name: "Skill GC".to_string(),
            size: 3,
            skills: 1,
            ..Default::default()
        },
    ];
    let pool_sk: Vec<&CharmSpec> = charms_sk.iter().collect();
    let c_skill = BuildConstraints {
        character: CharacterStats {
            base_hell_res: 0,
            ..Default::default()
        },
        min_fhr: 5,
        min_fr: 15,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 5,
        ..Default::default()
    };
    let g_sk = greedy_charms(&[], &pool_sk, &c_skill, (0, 0), SearchMode::Power)
        .expect("greedy should still find a feasible 0-skill set");
    assert_eq!(g_sk.iter().map(|c| c.skills).sum::<i32>(), 0);

    let mut solver_skill = new_solver(&pool_sk, &c_skill, SearchMode::Power);
    let best_sk = solver_skill
        .solve(&[], leaf, (0, 0))
        .expect("exact should find Hybrid LC + Skill GC");
    assert_eq!(best_sk.iter().map(|c| c.skills).sum::<i32>(), 1);
}

#[test]
fn test_charm_solver_max_res_negative_res_overcap_and_cache_isolation() {
    let charms = [
        CharmSpec {
            name: "Cold Rupture STR".to_string(),
            size: 1,
            unique_id: Some(901),
            str_bonus: 10,
            cr: -40,
            ..Default::default()
        },
        CharmSpec {
            name: "FR SC".to_string(),
            size: 1,
            fr: 20,
            ..Default::default()
        },
        CharmSpec {
            name: "CR SC".to_string(),
            size: 1,
            cr: 25,
            ..Default::default()
        },
    ];
    let pool: Vec<&CharmSpec> = charms.iter().collect();
    let c = BuildConstraints {
        character: CharacterStats {
            base_hell_res: 0,
            ..Default::default()
        },
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 2,
        ..Default::default()
    };

    let capped_sum = |leaf: Stats, chosen: &[&CharmSpec]| -> i32 {
        let mut r = [leaf.fr, leaf.lr, leaf.cr, leaf.pr];
        for ch in chosen {
            r[0] += ch.fr;
            r[1] += ch.lr;
            r[2] += ch.cr;
            r[3] += ch.pr;
        }
        r.into_iter().map(|v| v.min(75)).sum()
    };

    let mut solver = new_solver(&pool, &c, SearchMode::MaxRes);

    // At CR = 75 (0 overcap), Sunder + CR SC yields 55 + 75 + 60 + 75 = 265 > 260.
    let leaf_at_cap = Stats {
        fr: 55,
        lr: 75,
        cr: 75,
        pr: 75,
        ..Default::default()
    };
    let chosen_at_cap = solver
        .solve(&[], leaf_at_cap, (10, 0))
        .expect("should solve at cap");
    assert_eq!(capped_sum(leaf_at_cap, &chosen_at_cap), 265);

    // At CR = 100 (25 overcap), Sunder + FR SC yields 75 + 75 + 60 + 75 = 285 > 280.
    // Must neither mis-score the overcap nor collide in cache with CR = 75.
    let leaf_overcap = Stats {
        fr: 55,
        lr: 75,
        cr: 100,
        pr: 75,
        ..Default::default()
    };
    let chosen_overcap = solver
        .solve(&[], leaf_overcap, (10, 0))
        .expect("should solve with overcap");
    assert_eq!(capped_sum(leaf_overcap, &chosen_overcap), 285);
}

#[test]
fn test_charm_solver_max_res_multi_offsets_later_negative_res_charm() {
    let charms = [
        CharmSpec {
            name: "CR SC".to_string(),
            size: 1,
            cr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "Cold Rupture STR".to_string(),
            size: 1,
            unique_id: Some(901),
            str_bonus: 10,
            cr: -70,
            ..Default::default()
        },
    ];
    let pool: Vec<&CharmSpec> = charms.iter().collect();
    let c = BuildConstraints {
        character: CharacterStats {
            base_hell_res: 0,
            ..Default::default()
        },
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 2,
        ..Default::default()
    };
    let leaf = Stats {
        fr: 75,
        lr: 75,
        cr: 75,
        pr: 75,
        ..Default::default()
    };

    let mut solver = new_solver(&pool, &c, SearchMode::MaxRes);
    let chosen = solver
        .solve(&[], leaf, (10, 0))
        .expect("should solve with sunder + CR SC");
    let final_cr = leaf.cr + chosen.iter().map(|ch| ch.cr).sum::<i32>();
    assert_eq!(final_cr, 16);
}

#[test]
fn test_charm_solver_forces_best_cold_sunder_in_power_and_mf_only() {
    let charms = [
        CharmSpec {
            name: "Cold Rupture -85".to_string(),
            size: 3,
            cr: -85,
            unique_id: Some(401),
            cold_sunder: true,
            ..Default::default()
        },
        CharmSpec {
            name: "Cold Rupture -72".to_string(),
            size: 3,
            cr: -72,
            unique_id: Some(401),
            cold_sunder: true,
            ..Default::default()
        },
        CharmSpec {
            name: "Sapphire SC".to_string(),
            size: 1,
            cr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "Skill GC".to_string(),
            size: 3,
            skills: 1,
            ..Default::default()
        },
        CharmSpec {
            name: "MF SC".to_string(),
            size: 1,
            mf: 7,
            ..Default::default()
        },
    ];
    let pool: Vec<&CharmSpec> = charms.iter().collect();
    let leaf = Stats {
        fr: 75,
        lr: 75,
        cr: 140,
        pr: 75,
        ..Default::default()
    };

    // Power mode: picks -72 Cold Rupture (3 slots) + Skill GC (3 slots) in 6 slots -> cr = 68 < 75 fails,
    // while with min_cr = 60 it picks -72 Cold Rupture + Sapphire SC (cr = 79) or Skill GC (cr = 68).
    let c_pow_strict = BuildConstraints {
        character: CharacterStats {
            base_hell_res: 0,
            ..Default::default()
        },
        min_fhr: 0,
        min_fr: 75,
        min_lr: 75,
        min_cr: 75,
        min_pr: 75,
        max_charm_slots: 6,
        ..Default::default()
    };
    let mut solver_strict = new_solver(&pool, &c_pow_strict, SearchMode::Power);
    let chosen_strict = solver_strict
        .solve(&[], leaf, (0, 0))
        .expect("should pick Cold Rupture -72 + Sapphire SC to hit 75 CR");
    assert!(chosen_strict.iter().any(|ch| ch.name == "Cold Rupture -72"));
    assert!(!chosen_strict.iter().any(|ch| ch.name == "Cold Rupture -85"));
    assert!(chosen_strict.iter().any(|ch| ch.name == "Sapphire SC"));

    // Mf mode: still forces Cold Rupture -72 and uses remaining 3 slots for MF SCs (up to cap).
    let mut solver_mf = new_solver(&pool, &c_pow_strict, SearchMode::Mf);
    let chosen_mf = solver_mf
        .solve(&[], leaf, (0, 0))
        .expect("MF should also force Cold Rupture -72 and Sapphire SC");
    assert!(chosen_mf.iter().any(|ch| ch.name == "Cold Rupture -72"));
    assert!(chosen_mf.iter().any(|ch| ch.name == "Sapphire SC"));

    // MaxRes mode: Cold Rupture is optional, so it is skipped and CR stays at 75.
    let mut solver_max = new_solver(&pool, &c_pow_strict, SearchMode::MaxRes);
    let chosen_max = solver_max
        .solve(&[], leaf, (0, 0))
        .expect("MaxRes should solve without Cold Rupture");
    assert!(!chosen_max.iter().any(|ch| ch.cold_sunder));
}

#[test]
fn test_leveling_res_caps_at_75_and_paladin_never_forces_sunder() {
    let charms = [
        CharmSpec {
            name: "Cold Rupture".to_string(),
            size: 3,
            cr: -70,
            unique_id: Some(401),
            cold_sunder: true,
            skills: 1,
            ..Default::default()
        },
        CharmSpec {
            name: "Ruby SC".to_string(),
            size: 1,
            fr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "Amber SC".to_string(),
            size: 1,
            lr: 11,
            ..Default::default()
        },
    ];
    let pool: Vec<&CharmSpec> = charms.iter().collect();

    // Even with max_fr=10 (cap 85), LevelingRes optimizes only up to 75, so at FR=75 and LR=65
    // it prefers Amber SC (+10 effective LR up to 75) over Ruby SC (+10 over 75).
    let c_lvl_res = BuildConstraints {
        character: CharacterStats {
            char_class: CharClass::Paladin,
            base_hell_res: 0,
            ..Default::default()
        },
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 1,
        ..Default::default()
    };
    let leaf = Stats {
        fr: 75,
        lr: 65,
        cr: 75,
        pr: 75,
        max_fr: 10,
        ..Default::default()
    };
    let mut solver_res = new_solver(&pool, &c_lvl_res, SearchMode::LevelingRes);
    assert!(!solver_res.has_cold_sunder());
    let chosen_res = solver_res
        .solve(&[], leaf, (0, 0))
        .expect("LevelingRes should pick Amber SC");
    assert_eq!(chosen_res.len(), 1);
    assert_eq!(chosen_res[0].name, "Amber SC");

    // In Leveling mode, Paladin does NOT force Cold Sunder either.
    let c_pal_lvl = BuildConstraints {
        max_charm_slots: 3,
        ..c_lvl_res
    };
    let solver_lvl = new_solver(&pool, &c_pal_lvl, SearchMode::Leveling);
    assert!(!solver_lvl.has_cold_sunder());

    // With passive `base_max_fr = 10` (cap 85), BOTH LevelingRes and Leveling optimize up to 85 FR:
    // Ruby SC (+11 FR -> 85) beats Vita SC (+20 life) when FR=75 < 85, and switches to Vita SC once FR=85.
    let pal_charms = [
        CharmSpec {
            name: "Ruby SC".to_string(),
            size: 1,
            fr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "Vita SC".to_string(),
            size: 1,
            life: 20,
            ..Default::default()
        },
    ];
    let pal_pool: Vec<&CharmSpec> = pal_charms.iter().collect();
    let c_passive_fr = BuildConstraints {
        character: CharacterStats {
            char_class: CharClass::Paladin,
            base_hell_res: 0,
            base_max_fr: 10,
            ..Default::default()
        },
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 1,
        ..Default::default()
    };
    let leaf_75_fr = Stats {
        fr: 75,
        lr: 75,
        cr: 75,
        pr: 75,
        ..Default::default()
    };
    let leaf_85_fr = Stats {
        fr: 85,
        lr: 75,
        cr: 75,
        pr: 75,
        ..Default::default()
    };
    for mode in [SearchMode::LevelingRes, SearchMode::Leveling] {
        let mut s = new_solver(&pal_pool, &c_passive_fr, mode);
        let pick_75 = s
            .solve(&[], leaf_75_fr, (0, 0))
            .expect("should pick Ruby SC below 85 FR");
        assert_eq!(pick_75[0].name, "Ruby SC");
        let pick_85 = s
            .solve(&[], leaf_85_fr, (0, 0))
            .expect("should pick Vita SC at 85 FR");
        assert_eq!(pick_85[0].name, "Vita SC");
    }
}

#[test]
fn test_leveling_charm_cache_does_not_collide_across_res_deficits_and_prioritizes_res_base() {
    // Regression test:
    // 1. Two gear loadouts in Leveling mode with `min_fr/lr/cr/pr == 0` and identical
    //    `(need_str, need_dex, need_fhr)` but different resistance deficits below 75 must not
    //    collide in `CharmSolver.cache`.
    // 2. After picking skill charms, Leveling mode must prioritize uncapped resistances up to 75
    //    (`res_base`, `BuildScore.secondary`) ahead of life filler charms (`tiebreakers[0]`).
    let charms = [
        CharmSpec {
            name: "Ruby SC".to_string(),
            size: 1,
            fr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "Amber SC".to_string(),
            size: 1,
            lr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "Vita SC".to_string(),
            size: 1,
            life: 20,
            ..Default::default()
        },
    ];
    let pool: Vec<&CharmSpec> = charms.iter().collect();
    let c = BuildConstraints {
        character: CharacterStats {
            char_class: CharClass::Paladin,
            base_hell_res: 0,
            ..Default::default()
        },
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 1,
        ..Default::default()
    };
    let mut solver = new_solver(&pool, &c, SearchMode::Leveling);

    // Loadout A: needs Fire Res (FR=64, LR=75, CR=75, PR=75) -> must pick Ruby SC (+11 FR -> 75),
    // not Vita SC (+20 Life).
    let item_need_fr = ItemSpec {
        stats: Stats {
            fr: 64,
            lr: 75,
            cr: 75,
            pr: 75,
            ..Default::default()
        },
        ..ItemSpec::empty(Slot::Armor)
    };
    let leaf_fr = item_need_fr.stats();
    let sel_fr = solver
        .solve(&[&item_need_fr], leaf_fr, (0, 0))
        .expect("should solve loadout A");
    assert_eq!(sel_fr.len(), 1);
    assert_eq!(sel_fr[0].name, "Ruby SC");

    // Loadout B: evaluated on the SAME CharmSolver instance, needs Lightning Res
    // (FR=75, LR=64, CR=75, PR=75) -> must NOT reuse cached Ruby SC from Loadout A!
    let item_need_lr = ItemSpec {
        stats: Stats {
            fr: 75,
            lr: 64,
            cr: 75,
            pr: 75,
            ..Default::default()
        },
        ..ItemSpec::empty(Slot::Armor)
    };
    let leaf_lr = item_need_lr.stats();
    let sel_lr = solver
        .solve(&[&item_need_lr], leaf_lr, (0, 0))
        .expect("should solve loadout B");
    assert_eq!(sel_lr.len(), 1);
    assert_eq!(sel_lr[0].name, "Amber SC");

    // Loadout C: already capped at 75/75/75/75 -> picks Vita SC (+20 Life).
    let item_capped = ItemSpec {
        stats: Stats {
            fr: 75,
            lr: 75,
            cr: 75,
            pr: 75,
            ..Default::default()
        },
        ..ItemSpec::empty(Slot::Armor)
    };
    let leaf_capped = item_capped.stats();
    let sel_capped = solver
        .solve(&[&item_capped], leaf_capped, (0, 0))
        .expect("should solve loadout C");
    assert_eq!(sel_capped.len(), 1);
    assert_eq!(sel_capped[0].name, "Vita SC");
}

#[test]
fn test_sunder_forwards_min_main_needed_and_non_res_cache_tailors_filler() {
    // 1. Single & multi-sunder paths respect `min_main_needed` and preserve ties cleanly.
    let single_pool_charms = [
        CharmSpec {
            name: "Cold Rupture MF".to_string(),
            size: 3,
            cr: -70,
            mf: 5,
            unique_id: Some(401),
            cold_sunder: true,
            ..Default::default()
        },
        CharmSpec {
            name: "MF SC".to_string(),
            size: 1,
            mf: 7,
            ..Default::default()
        },
    ];
    let single_pool: Vec<&CharmSpec> = single_pool_charms.iter().collect();
    let c_single = BuildConstraints {
        character: CharacterStats {
            base_hell_res: 0,
            ..Default::default()
        },
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 4,
        ..Default::default()
    };
    let leaf_ok = Stats {
        fr: 75,
        lr: 75,
        cr: 145,
        pr: 75,
        ..Default::default()
    };
    let mut single_solver = new_solver(&single_pool, &c_single, SearchMode::Mf);
    assert!(
        single_solver
            .solve_with_min_main(leaf_ok, (0, 0), 13)
            .is_none()
    );
    let hit_exact = single_solver
        .solve_with_min_main(leaf_ok, (0, 0), 12)
        .expect("5 (sunder) + 7 (SC) = 12 meets min_main_needed=12");
    assert_eq!(hit_exact.iter().map(|ch| ch.mf).sum::<i32>(), 12);

    // Multi-sunder: tie on main MF (12) still selects the higher-CR sunder (-70 over -80),
    // while min_main_needed=13 rejects both.
    let multi_pool_charms = [
        CharmSpec {
            name: "Cold Rupture -80".to_string(),
            size: 3,
            cr: -80,
            mf: 5,
            unique_id: Some(401),
            cold_sunder: true,
            ..Default::default()
        },
        CharmSpec {
            name: "Cold Rupture -70".to_string(),
            size: 3,
            cr: -70,
            mf: 5,
            unique_id: Some(401),
            cold_sunder: true,
            ..Default::default()
        },
        CharmSpec {
            name: "MF SC".to_string(),
            size: 1,
            mf: 7,
            ..Default::default()
        },
    ];
    let multi_pool: Vec<&CharmSpec> = multi_pool_charms.iter().collect();
    let mut multi_solver = new_solver(&multi_pool, &c_single, SearchMode::Mf);
    assert!(
        multi_solver
            .solve_with_min_main(leaf_ok, (0, 0), 13)
            .is_none()
    );
    let multi_hit = multi_solver
        .solve_with_min_main(leaf_ok, (0, 0), 12)
        .expect("should allow tied main score when CR tiebreaker wins");
    assert!(multi_hit.iter().any(|ch| ch.name == "Cold Rupture -70"));

    // 2. Non-res cache key omits `room` (`caps - leaf`) yet filler still adapts to each leaf's caps:
    //    Leaf A has capped PR (75) -> picks Vita SC (+5 life);
    //    Leaf B has low PR (65, min_pr=0) -> shares cache core hit yet picks Emerald SC (+11 PR)!
    let filler_charms = [
        CharmSpec {
            name: "Good Luck SC".to_string(),
            size: 1,
            mf: 7,
            ..Default::default()
        },
        CharmSpec {
            name: "Emerald SC".to_string(),
            size: 1,
            pr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "Vita SC".to_string(),
            size: 1,
            life: 5,
            ..Default::default()
        },
    ];
    let filler_pool: Vec<&CharmSpec> = filler_charms.iter().collect();
    let c_filler = BuildConstraints {
        character: CharacterStats {
            base_hell_res: 0,
            ..Default::default()
        },
        min_fhr: 0,
        min_fr: 75,
        min_lr: 75,
        min_cr: 75,
        min_pr: 0,
        max_charm_slots: 2,
        ..Default::default()
    };
    let mut mf_solver = new_solver(&filler_pool, &c_filler, SearchMode::Mf);

    let leaf_pr_capped = Stats {
        fr: 75,
        lr: 75,
        cr: 75,
        pr: 75,
        ..Default::default()
    };
    let chosen_a = mf_solver
        .solve_with_min_main(leaf_pr_capped, (0, 0), 0)
        .unwrap();
    assert!(chosen_a.iter().any(|ch| ch.name == "Vita SC"));

    let leaf_pr_low = Stats {
        fr: 75,
        lr: 75,
        cr: 75,
        pr: 65,
        ..Default::default()
    };
    let chosen_b = mf_solver
        .solve_with_min_main(leaf_pr_low, (0, 0), 0)
        .unwrap();
    assert!(chosen_b.iter().any(|ch| ch.name == "Emerald SC"));
}

#[test]
fn test_pure_axis_dp_completes_multi_stat_deficits_and_prunes_joint_slot_exhaustion() {
    let charms = [
        CharmSpec {
            name: "Ruby SC plain".to_string(),
            size: 1,
            fr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "Ruby SC of Vita".to_string(),
            size: 1,
            fr: 11,
            life: 20,
            ..Default::default()
        },
        CharmSpec {
            name: "Amber SC".to_string(),
            size: 1,
            lr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "Sapphire SC".to_string(),
            size: 1,
            cr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "Balance SC".to_string(),
            size: 1,
            fhr: 5,
            ..Default::default()
        },
        CharmSpec {
            name: "Strength SC".to_string(),
            size: 1,
            str_bonus: 2,
            ..Default::default()
        },
    ];
    let pool: Vec<&CharmSpec> = charms.iter().collect();
    let leaf = Stats {
        fr: 64,
        lr: 64,
        cr: 64,
        pr: 75,
        fhr: 0,
        str_bonus: 98,
        ..Default::default()
    };

    // Exact 5 slots: all pure charms move into 1D DP (`groups` is empty), solver completes
    // all 5 deficits and picks the +20 life Ruby SC via DP tie-breaking.
    let c_fit = BuildConstraints {
        character: CharacterStats {
            base_hell_res: 0,
            ..Default::default()
        },
        min_fhr: 5,
        min_fr: 75,
        min_lr: 75,
        min_cr: 75,
        min_pr: 0,
        max_charm_slots: 5,
        ..Default::default()
    };
    let mut solver_fit = new_solver(&pool, &c_fit, SearchMode::Power);
    assert!(solver_fit.non_dps.groups.is_empty());
    let chosen = solver_fit.solve_with_min_main(leaf, (100, 0), 0).unwrap();
    assert_eq!(chosen.len(), 5);
    assert!(chosen.iter().any(|ch| ch.name == "Ruby SC of Vita"));

    // 4 slots: each single-axis deficit fits in <=1 slot on its own, but jointly requires 5 > 4.
    let mut c_tight = c_fit.clone();
    c_tight.max_charm_slots = 4;
    let mut solver_tight = new_solver(&pool, &c_tight, SearchMode::Power);
    assert!(solver_tight.non_dps.groups.is_empty());
    assert!(
        solver_tight
            .solve_with_min_main(leaf, (100, 0), 0)
            .is_none()
    );
}

#[test]
fn test_mixed_hybrid_and_pure_charms_requires_hybrid_to_fit_slots() {
    let charms = [
        CharmSpec {
            name: "Cold Skiller GC".to_string(),
            size: 3,
            skills: 1,
            ..Default::default()
        },
        CharmSpec {
            name: "Ruby SC".to_string(),
            size: 1,
            fr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "Ruby SC 2".to_string(),
            size: 1,
            fr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "Amber SC".to_string(),
            size: 1,
            lr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "Balance SC".to_string(),
            size: 1,
            fhr: 5,
            ..Default::default()
        },
        CharmSpec {
            name: "Hybrid FR/LR SC".to_string(),
            size: 1,
            fr: 11,
            lr: 11,
            ..Default::default()
        },
    ];
    let pool: Vec<&CharmSpec> = charms.iter().collect();

    // Case 1: Feasibility requires the hybrid charm + pure DP charms within 3 slots
    // (pure alone would need 2 + 1 + 1 = 4 slots).
    let c_tight = BuildConstraints {
        character: CharacterStats {
            base_hell_res: 0,
            ..Default::default()
        },
        min_fhr: 5,
        min_fr: 75,
        min_lr: 75,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 3,
        ..Default::default()
    };
    let leaf_tight = Stats {
        fr: 53,
        lr: 64,
        ..Default::default()
    };
    let mut solver_tight = new_solver(&pool, &c_tight, SearchMode::Power);
    let chosen_tight = solver_tight
        .solve_with_min_main(leaf_tight, (0, 0), 0)
        .unwrap();
    assert!(chosen_tight.iter().any(|ch| ch.name == "Hybrid FR/LR SC"));
    assert!(chosen_tight.iter().any(|ch| ch.name == "Balance SC"));
    assert_eq!(chosen_tight.iter().map(|ch| ch.size).sum::<i32>(), 3);

    // Case 2: Objective maximization with 5 slots picks Cold Skiller GC (3 slots) +
    // Hybrid FR/LR SC (1 slot) + pure Balance SC (1 slot) -> 1 skill.
    let mut c_skill = c_tight.clone();
    c_skill.max_charm_slots = 5;
    let leaf_skill = Stats {
        fr: 64,
        lr: 64,
        ..Default::default()
    };
    let mut solver_skill = new_solver(&pool, &c_skill, SearchMode::Power);
    let chosen_skill = solver_skill
        .solve_with_min_main(leaf_skill, (0, 0), 0)
        .unwrap();
    assert_eq!(
        chosen_skill.iter().map(|ch| ch.skills_total()).sum::<i32>(),
        1
    );
    assert!(chosen_skill.iter().any(|ch| ch.name == "Cold Skiller GC"));
    assert!(chosen_skill.iter().any(|ch| ch.name == "Hybrid FR/LR SC"));
    assert!(chosen_skill.iter().any(|ch| ch.name == "Balance SC"));
}

#[test]
fn test_multi_sunder_and_res_modes_keep_res_charms_in_dfs_and_respect_active_axes() {
    // Part A: Multi-sunder (`slot_budget < self.max_slots`) with pure res SCs.
    let sunder_charms = [
        CharmSpec {
            name: "Cold Rupture -75 (2x1)".to_string(),
            size: 2,
            cr: -75,
            mf: 5,
            unique_id: Some(401),
            cold_sunder: true,
            ..Default::default()
        },
        CharmSpec {
            name: "Cold Rupture -70 (3x1)".to_string(),
            size: 3,
            cr: -70,
            mf: 6,
            unique_id: Some(401),
            cold_sunder: true,
            ..Default::default()
        },
        CharmSpec {
            name: "Sapphire SC +20 life".to_string(),
            size: 1,
            cr: 11,
            life: 20,
            ..Default::default()
        },
        CharmSpec {
            name: "Sapphire SC +15 life".to_string(),
            size: 1,
            cr: 11,
            life: 15,
            ..Default::default()
        },
        CharmSpec {
            name: "Sapphire SC +10 life".to_string(),
            size: 1,
            cr: 11,
            life: 10,
            ..Default::default()
        },
        CharmSpec {
            name: "Sapphire SC +5 life".to_string(),
            size: 1,
            cr: 11,
            life: 5,
            ..Default::default()
        },
    ];
    let sunder_pool: Vec<&CharmSpec> = sunder_charms.iter().collect();
    let c_sunder = BuildConstraints {
        character: CharacterStats {
            base_hell_res: 0,
            ..Default::default()
        },
        min_fhr: 0,
        min_fr: 75,
        min_lr: 75,
        min_cr: 75,
        min_pr: 0,
        max_charm_slots: 6,
        ..Default::default()
    };
    let mut sunder_solver = new_solver(&sunder_pool, &c_sunder, SearchMode::Mf);
    assert_eq!(sunder_solver.max_slots, 4);

    // Leaf CR=110: -70 (3x1, budget=3) needs 35 CR (impossible in 3 slots);
    // -75 (2x1, budget=4) needs 40 CR and completes with 4 SCs!
    let leaf_need_4 = Stats {
        fr: 75,
        lr: 75,
        cr: 110,
        ..Default::default()
    };
    let chosen_4 = sunder_solver
        .solve_with_min_main(leaf_need_4, (0, 0), 0)
        .unwrap();
    assert!(
        chosen_4
            .iter()
            .any(|ch| ch.name == "Cold Rupture -75 (2x1)")
    );
    assert_eq!(chosen_4.iter().map(|ch| ch.size).sum::<i32>(), 6);

    // Leaf CR=115: -70 (3x1, budget=3) needs 30 CR -> fits in 3 slots with top 3 life SCs.
    let leaf_need_3 = Stats {
        fr: 75,
        lr: 75,
        cr: 115,
        ..Default::default()
    };
    let chosen_3 = sunder_solver
        .solve_with_min_main(leaf_need_3, (0, 0), 0)
        .unwrap();
    assert!(
        chosen_3
            .iter()
            .any(|ch| ch.name == "Cold Rupture -70 (3x1)")
    );
    assert_eq!(
        chosen_3
            .iter()
            .filter(|ch| !ch.cold_sunder)
            .map(|ch| ch.life)
            .sum::<i32>(),
        45
    );

    // Part B: MaxRes & LevelingRes move pure single-res charms AND pure non-res feasibility
    // charms into `pure_axes` DP (solved via 1D DP at each DFS node instead of DFS branching).
    let res_charms = [
        CharmSpec {
            name: "Ruby SC".to_string(),
            size: 1,
            fr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "Sapphire SC".to_string(),
            size: 1,
            cr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "Strength SC".to_string(),
            size: 1,
            str_bonus: 2,
            ..Default::default()
        },
        CharmSpec {
            name: "Balance SC".to_string(),
            size: 1,
            fhr: 5,
            ..Default::default()
        },
        CharmSpec {
            name: "FRW SC".to_string(),
            size: 1,
            frw: 3,
            ..Default::default()
        },
        CharmSpec {
            name: "MF SC".to_string(),
            size: 1,
            mf: 7,
            ..Default::default()
        },
    ];
    let res_pool: Vec<&CharmSpec> = res_charms.iter().collect();
    let c_res = BuildConstraints {
        character: CharacterStats {
            base_hell_res: 0,
            ..Default::default()
        },
        min_fhr: 5,
        min_frw: 3,
        min_mf: 7,
        min_fr: 50,
        min_lr: 50,
        min_cr: 50,
        min_pr: 0,
        max_charm_slots: 5,
        ..Default::default()
    };
    for mode in [SearchMode::MaxRes, SearchMode::LevelingRes] {
        let mut solver = new_solver(&res_pool, &c_res, mode);
        assert_eq!(solver.non_dps.pure_axes[0].max_gain, 2);
        assert_eq!(solver.non_dps.pure_axes[2].max_gain, 5);
        assert_eq!(solver.non_dps.pure_axes[3].max_gain, 11);
        assert_eq!(solver.non_dps.pure_axes[5].max_gain, 11);
        assert_eq!(solver.non_dps.pure_axes[7].max_gain, 3);
        assert_eq!(solver.non_dps.pure_axes[8].max_gain, 7);
        let leaf = Stats {
            fr: 50,
            lr: 50,
            cr: 50,
            ..Default::default()
        };
        let chosen = solver.solve_with_min_main(leaf, (2, 0), 0).unwrap();
        assert!(chosen.iter().any(|ch| ch.name == "Strength SC"));
        assert!(chosen.iter().any(|ch| ch.name == "Balance SC"));
        assert!(chosen.iter().any(|ch| ch.name == "FRW SC"));
        assert!(chosen.iter().any(|ch| ch.name == "MF SC"));
        assert!(
            chosen
                .iter()
                .any(|ch| ch.name == "Ruby SC" || ch.name == "Sapphire SC")
        );
    }

    // Part B2: PureAxisDp breaks equal-gain ties on `skills_total()` before life in MaxRes / LevelingRes.
    let fhr_skill_charms = [
        CharmSpec {
            name: "Balance GC of Vita".to_string(),
            size: 3,
            fhr: 12,
            life: 20,
            ..Default::default()
        },
        CharmSpec {
            name: "Skiller GC of Balance".to_string(),
            size: 3,
            fhr: 12,
            skills: 1,
            ..Default::default()
        },
    ];
    let fhr_skill_pool: Vec<&CharmSpec> = fhr_skill_charms.iter().collect();
    let c_fhr_skill = BuildConstraints {
        character: CharacterStats {
            base_hell_res: 0,
            ..Default::default()
        },
        min_fhr: 12,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 3,
        ..Default::default()
    };
    for mode in [SearchMode::MaxRes, SearchMode::LevelingRes] {
        let mut solver = new_solver(&fhr_skill_pool, &c_fhr_skill, mode);
        assert!(solver.non_dps.groups.is_empty());
        let chosen = solver
            .solve_with_min_main(Stats::default(), (0, 0), 0)
            .unwrap();
        assert_eq!(chosen.len(), 1);
        assert_eq!(chosen[0].name, "Skiller GC of Balance");
    }

    // Part C: Active axis classification for FR/MF SC in Power (min_mf=0 vs min_mf>0) and Mf.
    let fr_mf_charm = [CharmSpec {
        name: "11 FR / 7 MF SC".to_string(),
        size: 1,
        fr: 11,
        mf: 7,
        ..Default::default()
    }];
    let fr_mf_pool: Vec<&CharmSpec> = fr_mf_charm.iter().collect();
    let c_pow_no_mf = BuildConstraints {
        character: CharacterStats {
            base_hell_res: 0,
            ..Default::default()
        },
        min_fhr: 0,
        min_mf: 0,
        min_fr: 75,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        allow_mf: true,
        max_charm_slots: 2,
        ..Default::default()
    };
    let s_pure_fr = new_solver(&fr_mf_pool, &c_pow_no_mf, SearchMode::Power);
    assert!(s_pure_fr.non_dps.groups.is_empty());
    assert_eq!(s_pure_fr.non_dps.pure_axes[3].max_gain, 11);

    let mut c_pow_min_mf = c_pow_no_mf.clone();
    c_pow_min_mf.min_mf = 7;
    let s_multi_pow = new_solver(&fr_mf_pool, &c_pow_min_mf, SearchMode::Power);
    assert_eq!(s_multi_pow.non_dps.groups.len(), 1);
    assert_eq!(s_multi_pow.non_dps.pure_axes[3].max_gain, 0);

    let s_multi_mf = new_solver(&fr_mf_pool, &c_pow_no_mf, SearchMode::Mf);
    assert_eq!(s_multi_mf.non_dps.groups.len(), 1);
    assert_eq!(s_multi_mf.non_dps.pure_axes[3].max_gain, 0);
}

#[test]
fn test_ub_main_counts_action_and_aura_skills_total() {
    for (name, action_skills, aura_skills) in
        [("Paladin Combat GC", 1, 0), ("Offensive Aura GC", 0, 1)]
    {
        let charms = [
            CharmSpec {
                name: "Ruby SC".to_string(),
                size: 1,
                fr: 11,
                ..Default::default()
            },
            CharmSpec {
                name: "Amber SC".to_string(),
                size: 1,
                lr: 11,
                ..Default::default()
            },
            CharmSpec {
                name: name.to_string(),
                size: 3,
                fr: 11,
                lr: 11,
                action_skills,
                aura_skills,
                ..Default::default()
            },
        ];
        let pool: Vec<&CharmSpec> = charms.iter().collect();
        let c = BuildConstraints {
            character: CharacterStats {
                base_hell_res: 0,
                ..Default::default()
            },
            min_fhr: 0,
            min_fr: 75,
            min_lr: 75,
            min_cr: 0,
            min_pr: 0,
            max_charm_slots: 3,
            ..Default::default()
        };
        let leaf = Stats {
            fr: 64,
            lr: 64,
            ..Default::default()
        };
        let mut solver = new_solver(&pool, &c, SearchMode::Power);

        // 1. Greedy takes Ruby + Amber (2 slots, g_main=0); ub_main must still see skills_total=1
        //    so solve_exact runs instead of short-circuiting on 0 >= 0.
        let picked_unconstrained = solver.solve_with_min_main(leaf, (0, 0), 0).unwrap();
        assert_eq!(
            picked_unconstrained
                .iter()
                .map(|ch| ch.skills_total())
                .sum::<i32>(),
            1
        );
        assert!(picked_unconstrained.iter().any(|ch| ch.name == name));

        // 2. With min_main_needed=1, ub_main must not falsely prune or poison failed_floor.
        let mut fresh_solver = new_solver(&pool, &c, SearchMode::Power);
        assert!(fresh_solver.solve_with_min_main(leaf, (0, 0), 2).is_none());
        let picked_min1 = fresh_solver.solve_with_min_main(leaf, (0, 0), 1).unwrap();
        assert_eq!(
            picked_min1.iter().map(|ch| ch.skills_total()).sum::<i32>(),
            1
        );
        assert!(picked_min1.iter().any(|ch| ch.name == name));
    }
}

#[test]
fn test_charm_solver_handles_all_skills_and_vit_ene_tiebreak() {
    let torch_low = CharmSpec {
        name: "Torch 10/10".to_string(),
        size: 2,
        skills: 3,
        str_bonus: 10,
        dex_bonus: 10,
        vit: 10,
        ene: 10,
        fr: 15,
        lr: 15,
        cr: 15,
        pr: 15,
        unique_id: Some(400),
        ..Default::default()
    };
    let torch_high = CharmSpec {
        name: "Torch 20/15".to_string(),
        size: 2,
        skills: 3,
        str_bonus: 10,
        dex_bonus: 10,
        vit: 20,
        ene: 20,
        fr: 15,
        lr: 15,
        cr: 15,
        pr: 15,
        unique_id: Some(400),
        ..Default::default()
    };
    let anni = CharmSpec {
        name: "Annihilus".to_string(),
        size: 1,
        all_skills: 1,
        str_bonus: 15,
        dex_bonus: 15,
        vit: 15,
        ene: 15,
        fr: 15,
        lr: 15,
        cr: 15,
        pr: 15,
        unique_id: Some(381),
        ..Default::default()
    };

    let pool = vec![&torch_low, &torch_high, &anni];
    let c = BuildConstraints {
        character: CharacterStats {
            char_class: CharClass::Paladin,
            base_hell_res: 45,
            ..Default::default()
        },
        min_fhr: 0,
        min_fr: 75,
        min_lr: 75,
        min_cr: 75,
        min_pr: 75,
        max_charm_slots: 3,
        ..Default::default()
    };
    let mut solver = new_solver(&pool, &c, SearchMode::Power);
    assert_eq!(solver.charm_ub_stats().total_skills(), 4);
    assert_eq!(solver.charm_ub_stats().all_skills, 1);

    let leaf = Stats {
        fr: 45,
        lr: 45,
        cr: 45,
        pr: 45,
        ..Default::default()
    };
    let picked = solver
        .solve_with_min_main(leaf, (0, 0), 4)
        .expect("Torch + Anni should satisfy min_main=4");
    assert_eq!(picked.len(), 2);
    assert!(picked.iter().any(|ch| ch.name == "Torch 20/15"));
    assert!(picked.iter().any(|ch| ch.name == "Annihilus"));
}

#[test]
fn test_improve_for_dps_negative_res_leveling_res_and_pure_dps_solver_parity() {
    // 1. Regression for LevelingRes when `best_score.primary < 0` and `cutoff == None`.
    let ruby_sc = CharmSpec {
        name: "Ruby SC".to_string(),
        size: 1,
        fr: 5,
        ..Default::default()
    };
    let fiery_sc = CharmSpec {
        name: "Fiery SC".to_string(),
        size: 1,
        flat_fire_2x: Half::from_raw(40),
        ..Default::default()
    };
    let c_neg = BuildConstraints {
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 80,
            base_hell_res: -100,
            ..Default::default()
        },
        min_fhr: 0,
        min_fr: -100,
        min_lr: -100,
        min_cr: -100,
        min_pr: -100,
        max_charm_slots: 1,
        offense: OffenseProfile::Melee,
        mode: SearchMode::LevelingRes,
        target: TargetProfile {
            target_def: 1000,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_hits: vec![1],
            ..Default::default()
        }),
        ..Default::default()
    };
    let gear = Stats {
        dex_bonus: 50,
        ..Default::default()
    };
    let leaf = Stats {
        fr: -100,
        lr: -100,
        cr: -100,
        pr: -100,
        ..gear
    };
    let hw = HandWeapon {
        phys_2x: Half::from_raw(40),
        str_pct: 100,
        ..Default::default()
    };
    let pool_neg = vec![&ruby_sc, &fiery_sc];
    let mut solver_neg = new_solver(&pool_neg, &c_neg, SearchMode::LevelingRes);
    let best_charms = solver_neg.solve_with_min_main(leaf, (0, 0), 0).unwrap();
    let best_sum = eval_build_summary(gear, 0, hw, false, &best_charms, &c_neg);
    let best_score = score_eval_summary(&best_sum, &c_neg);
    assert!(best_score.primary < 0);

    // Without ruby_sc (only fiery_sc in pool), res_base stays -400 (< 0), so improve_for_dps
    // must NOT falsely prune on `cutoff.map_or(0, ...)`!
    let pool_fire_only = vec![&fiery_sc];
    let mut solver_fire = new_solver(&pool_fire_only, &c_neg, SearchMode::LevelingRes);
    let best_s2 = eval_build_summary(gear, 0, hw, false, &[], &c_neg);
    let best_sc2 = score_eval_summary(&best_s2, &c_neg);
    let mut best2 = DpsBest {
        charms: Vec::new(),
        sum: best_s2,
        score: best_sc2,
    };
    solver_fire.improve_for_dps(
        DpsLeafInput {
            gear,
            all_sk_non_wep: 0,
            hw,
            has_shield: false,
            leaf,
            reqs: (0, 0),
            cutoff: None,
        },
        &mut best2,
    );
    assert_eq!(best2.charms.len(), 1);
    assert_eq!(best2.charms[0].name, "Fiery SC");

    // 2. PureDpsSolver parity vs brute force across cth_is_const, p_dec==0 + splash_fire,
    //    p_dec>0, negative base damage, and >64 pure DPS charm overflow.
    let pure_items = [
        CharmSpec {
            name: "Fine SC A".to_string(),
            size: 1,
            ar: 20,
            flat_phys_2x: Half::from_raw(6),
            ..Default::default()
        },
        CharmSpec {
            name: "Fine SC B".to_string(),
            size: 1,
            ar: 10,
            flat_phys_2x: Half::from_raw(6),
            ..Default::default()
        },
        CharmSpec {
            name: "Fiery LC".to_string(),
            size: 2,
            flat_fire_2x: Half::from_raw(24),
            ..Default::default()
        },
        CharmSpec {
            name: "Shock GC".to_string(),
            size: 3,
            flat_elem_2x: Half::from_raw(36),
            ..Default::default()
        },
        CharmSpec {
            name: "Venom SC".to_string(),
            size: 1,
            psn_dps_2x: Half::from_raw(18),
            ..Default::default()
        },
        CharmSpec {
            name: "Iron GC".to_string(),
            size: 3,
            ar: 120,
            ..Default::default()
        },
    ];
    let pure_pool: Vec<&CharmSpec> = pure_items.iter().collect();
    let base_c = BuildConstraints {
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 80,
            base_hell_res: 0,
            ..Default::default()
        },
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 5,
        offense: OffenseProfile::Melee,
        mode: SearchMode::Leveling,
        target: TargetProfile {
            targets: 2,
            target_def: 1500,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_hits: vec![1],
            ..Default::default()
        }),
        ..Default::default()
    };
    let cases = [
        // (cth_is_const via target_def=0, splash_fire=false, p_dec=0, non_neg_base=true)
        (
            BuildConstraints {
                target: TargetProfile {
                    target_def: 0,
                    ..base_c.target.clone()
                },
                ..base_c.clone()
            },
            HandWeapon {
                phys_2x: Half::from_raw(30),
                str_pct: 100,
                ..Default::default()
            },
            Stats {
                str_bonus: 50,
                dex_bonus: 50,
                ..Default::default()
            },
        ),
        // (p_dec == 0.0, splash_fire = true)
        (
            base_c.clone(),
            HandWeapon {
                phys_2x: Half::from_raw(20),
                wclass: WeaponClass::Bow,
                dex_pct: 100,
                splash_fire: true,
                splash_fire_2x: Half::from_raw(50),
                ..Default::default()
            },
            Stats {
                dex_bonus: 40,
                ..Default::default()
            },
        ),
        // (p_dec > 0.0)
        (
            base_c.clone(),
            HandWeapon {
                phys_2x: Half::from_raw(40),
                str_pct: 100,
                ..Default::default()
            },
            Stats {
                str_bonus: 60,
                dex_bonus: 30,
                ctc_decrep_pct: 25,
                ..Default::default()
            },
        ),
        // (cth_is_const + negative base damage -> !non_neg_base fallback)
        (
            BuildConstraints {
                target: TargetProfile {
                    target_def: 0,
                    ..base_c.target.clone()
                },
                ..base_c.clone()
            },
            HandWeapon {
                phys_2x: Half::from_raw(0),
                str_pct: 100,
                ..Default::default()
            },
            Stats {
                flat_phys_2x: Half::from_raw(-4),
                flat_fire_2x: Half::from_raw(-10),
                ..Default::default()
            },
        ),
    ];

    for (idx, (c_case, hw_case, leaf_case)) in cases.iter().enumerate() {
        let solver = super::CharmSolver::new(&pure_pool, c_case);
        let fast = OffenseProfile::Melee.fast_leaf_dps(*hw_case, *leaf_case, c_case);
        let dp_res = solver
            .dps
            .as_ref()
            .unwrap()
            .index
            .pure_dps
            .solve_for_leaf(&fast, c_case.max_charm_slots as usize);
        let dp_best_dps = dp_res[c_case.max_charm_slots as usize].0;

        let mut bf_best_dps = 0.0_f64;
        for mask in 0u32..(1u32 << pure_items.len()) {
            let picks: Vec<&CharmSpec> = (0..pure_items.len())
                .filter(|&i| (mask & (1 << i)) != 0)
                .map(|i| &pure_items[i])
                .collect();
            let slots: i32 = picks.iter().map(|ch| ch.size).sum();
            if slots > c_case.max_charm_slots {
                continue;
            }
            let s = Stats {
                ar: leaf_case.ar + picks.iter().map(|ch| ch.ar).sum::<i32>(),
                flat_phys_2x: leaf_case.flat_phys_2x
                    + picks.iter().map(|ch| ch.flat_phys_2x).sum::<Half>(),
                flat_fire_2x: leaf_case.flat_fire_2x
                    + picks.iter().map(|ch| ch.flat_fire_2x).sum::<Half>(),
                flat_elem_2x: leaf_case.flat_elem_2x
                    + picks.iter().map(|ch| ch.flat_elem_2x).sum::<Half>(),
                psn_dps_2x: leaf_case.psn_dps_2x
                    + picks.iter().map(|ch| ch.psn_dps_2x).sum::<Half>(),
                ..*leaf_case
            };
            let dps = OffenseProfile::Melee.compute_dps(*hw_case, s, c_case).0;
            bf_best_dps = bf_best_dps.max(dps);
        }
        assert!(
            (dp_best_dps - bf_best_dps).abs() <= 1e-9 * bf_best_dps.max(1.0),
            "PureDpsSolver case {idx} mismatch: dp={dp_best_dps}, bf={bf_best_dps}"
        );
    }

    // 3. >64 pure DPS charms overflow into `dps_groups` cleanly without panic or loss.
    let mut many_pure: Vec<CharmSpec> = (0..65)
        .map(|i| CharmSpec {
            name: format!("Weak Pure SC {i}"),
            size: 1,
            ar: 5,
            ..Default::default()
        })
        .collect();
    // 65 different flat_fire values so max_copies=1 doesn't truncate below 65 items.
    for (i, ch) in many_pure.iter_mut().enumerate() {
        ch.flat_fire_2x = Half::from_raw((i as i32) + 1);
        ch.psn_dps_2x = Half::from_raw(65 - (i as i32));
    }
    // Give the lowest-flat_fire item (which overflows into `dps_groups`) huge poison DPS so it must win.
    many_pure[0].psn_dps_2x = Half::from_raw(5000);
    let many_pool: Vec<&CharmSpec> = many_pure.iter().collect();
    let mut c_many = base_c;
    c_many.max_charm_slots = 1;
    let mut solver_many = super::CharmSolver::new(&many_pool, &c_many);
    let many_dps = &solver_many.dps.as_ref().unwrap().index;
    assert_eq!(many_dps.pure_dps.item_indices.len(), 64);
    assert_eq!(many_dps.groups.len(), 1);
    let best_s3 = eval_build_summary(gear, 0, hw, false, &[], &c_many);
    let best_sc3 = score_eval_summary(&best_s3, &c_many);
    let mut best3 = DpsBest {
        charms: Vec::new(),
        sum: best_s3,
        score: best_sc3,
    };
    solver_many.improve_for_dps(
        DpsLeafInput {
            gear,
            all_sk_non_wep: 0,
            hw,
            has_shield: false,
            leaf: Stats {
                dex_bonus: 50,
                ..Default::default()
            },
            reqs: (0, 0),
            cutoff: None,
        },
        &mut best3,
    );
    assert_eq!(best3.charms.len(), 1);
    assert_eq!(best3.charms[0].psn_dps_2x, Half::from_raw(5000));
}

#[test]
fn test_caster_and_smite_do_not_pick_ar_dex_filler_charms() {
    let steel_dex = CharmSpec {
        name: "Steel Large Charm of Dexterity".to_string(),
        size: 2,
        ar: 60,
        dex_bonus: 5,
        ..Default::default()
    };
    let vita_sc = CharmSpec {
        name: "Small Charm of Vita".to_string(),
        size: 1,
        life: 20,
        ..Default::default()
    };
    let pool: Vec<&CharmSpec> = vec![&steel_dex, &vita_sc];
    let gear = Stats {
        fr: 200,
        lr: 200,
        cr: 200,
        pr: 200,
        ..Default::default()
    };

    for (profile, expect_steel_dex) in [
        (OffenseProfile::Caster, false),
        (OffenseProfile::Smite, false),
        (OffenseProfile::Melee, true),
        (OffenseProfile::Zeal, true),
    ] {
        for mode in [SearchMode::Leveling, SearchMode::LevelingRes] {
            let mut c = BuildConstraints::default();
            c.character.char_class = CharClass::Paladin; // Paladin
            c.min_fcr = 0;
            c.min_fhr = 0;
            c.mode = mode;
            c.offense = profile;
            c.max_charm_slots = 4;
            let mut solver = super::CharmSolver::new(&pool, &c);
            let picked = solver
                .solve(&[], gear, (0, 0))
                .expect("feasible charm loadout");
            let has_steel_dex = picked.iter().any(|ch| ch.name == steel_dex.name);
            assert_eq!(
                has_steel_dex,
                expect_steel_dex,
                "profile={profile}, mode={mode}: picked={:?}",
                picked.iter().map(|ch| &ch.name).collect::<Vec<_>>()
            );
            assert!(
                picked.iter().any(|ch| ch.name == vita_sc.name),
                "vita charm should always be picked"
            );
        }
    }
}

#[test]
fn test_speed_mode_maximizes_frw_and_skips_cold_sunder_and_skillers() {
    let sunder = CharmSpec {
        name: "Cold Rupture".to_string(),
        size: 3,
        cr: -70,
        cold_sunder: true,
        ..Default::default()
    };
    let skiller = CharmSpec {
        name: "Cold Skiller".to_string(),
        size: 3,
        skills: 1,
        ..Default::default()
    };
    let frw_sc = CharmSpec {
        name: "Inertia SC".to_string(),
        size: 1,
        frw: 3,
        ..Default::default()
    };
    let frw_gc = CharmSpec {
        name: "Inertia GC".to_string(),
        size: 3,
        frw: 7,
        ..Default::default()
    };
    let res_sc = CharmSpec {
        name: "Ruby SC".to_string(),
        size: 1,
        fr: 11,
        ..Default::default()
    };
    let life_sc = CharmSpec {
        name: "Vita SC".to_string(),
        size: 1,
        life: 20,
        ..Default::default()
    };
    let pool = vec![&sunder, &skiller, &frw_sc, &frw_gc, &res_sc, &life_sc];
    let c = BuildConstraints {
        mode: SearchMode::Speed,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 75,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 5,
        ..Default::default()
    };
    let mut solver = new_solver(&pool, &c, SearchMode::Speed);
    assert!(!solver.has_cold_sunder());
    let leaf = Stats {
        fr: 65,
        lr: 75,
        cr: 75,
        pr: 0,
        ..Default::default()
    };
    let picked = solver
        .solve(&[], leaf, (0, 0))
        .expect("feasible speed charm loadout");
    assert!(!picked.iter().any(|ch| ch.cold_sunder));
    assert!(!picked.iter().any(|ch| ch.name == "Cold Skiller"));
    // Needs Ruby SC (1 slot, +11 FR), leaving 4 slots: Inertia GC (3 slots, 7 FRW) + Inertia SC (1 slot, 3 FRW) = 10 FRW.
    let total_frw: i32 = picked.iter().map(|ch| ch.frw).sum();
    assert_eq!(total_frw, 10);
}

#[test]
fn test_joint_feasible_pruning_matches_exact_multi_axis_res_mf_fhr() {
    // Mix of pure charms, multi-axis Res+MF / Res+FHR charms, shimmering charm, unique Gheed's, and a skiller.
    let skiller = CharmSpec {
        name: "Chilling GC".to_string(),
        size: 3,
        skills: 1,
        ..Default::default()
    };
    let gheeds = CharmSpec {
        name: "Gheed's Fortune".to_string(),
        size: 3,
        mf: 35,
        unique_id: Some(900),
        ..Default::default()
    };
    let amber_mf = CharmSpec {
        name: "Amber SC of Good Luck".to_string(),
        size: 1,
        lr: 11,
        mf: 7,
        ..Default::default()
    };
    let cobalt_fhr = CharmSpec {
        name: "Cobalt SC of Balance".to_string(),
        size: 1,
        cr: 10,
        fhr: 5,
        ..Default::default()
    };
    let shim_sc = CharmSpec {
        name: "Shimmering SC".to_string(),
        size: 1,
        fr: 5,
        lr: 5,
        cr: 5,
        pr: 5,
        ..Default::default()
    };
    let ruby_sc = CharmSpec {
        name: "Ruby SC".to_string(),
        size: 1,
        fr: 11,
        ..Default::default()
    };
    let mf_sc = CharmSpec {
        name: "SC of Good Luck".to_string(),
        size: 1,
        mf: 7,
        ..Default::default()
    };
    let fhr_sc = CharmSpec {
        name: "SC of Balance".to_string(),
        size: 1,
        fhr: 5,
        ..Default::default()
    };
    let pool = vec![
        &skiller,
        &gheeds,
        &amber_mf,
        &cobalt_fhr,
        &shim_sc,
        &ruby_sc,
        &mf_sc,
        &fhr_sc,
    ];
    let c = BuildConstraints {
        mode: SearchMode::Power,
        min_fhr: 10,
        min_fr: 75,
        min_lr: 75,
        min_cr: 75,
        min_pr: 0,
        min_mf: 40,
        max_charm_slots: 6,
        ..Default::default()
    };
    let mut solver = new_solver(&pool, &c, SearchMode::Power);

    // Feasible via multi-axis synergy: Gheed's (3 slots, 35 MF) + Amber/MF (1 slot, 11 LR + 7 MF)
    // + Cobalt/FHR (1 slot, 10 CR + 5 FHR) + FHR SC (1 slot, 5 FHR) = 6 slots, 42 MF, 10 FHR, 11 LR, 10 CR.
    let tight_feasible = Stats {
        fr: 75,
        lr: 64,
        cr: 65,
        pr: 0,
        fhr: 0,
        mf: 0,
        ..Default::default()
    };
    let picked = solver
        .solve(&[], tight_feasible, (0, 0))
        .expect("tight multi-axis synergy set must not be pruned");
    assert!(picked.iter().map(|ch| ch.size).sum::<i32>() <= 6);
    assert!(picked.iter().map(|ch| ch.mf).sum::<i32>() >= 40);
    assert!(picked.iter().map(|ch| ch.fhr).sum::<i32>() >= 10);
    assert!(picked.iter().map(|ch| ch.lr).sum::<i32>() >= 11);
    assert!(picked.iter().map(|ch| ch.cr).sum::<i32>() >= 10);

    // Jointly infeasible: needs 11 FR + 11 LR + 10 CR + 10 FHR + 40 MF in 6 slots
    // (individual axes each fit in 6 slots, but combined they cannot).
    let jointly_infeasible = Stats {
        fr: 64,
        lr: 64,
        cr: 65,
        pr: 0,
        fhr: 0,
        mf: 0,
        ..Default::default()
    };
    assert!(solver.solve(&[], jointly_infeasible, (0, 0)).is_none());
}

#[test]
fn test_joint_feasible_handles_negative_res_mixed_unique_and_no_pure_axes() {
    // No pure charms on any unmet axis (exercises axis_orders fallback),
    // mixed-size Unique group, and a charm with negative FR compensated by another charm.
    let neg_fr_multi = CharmSpec {
        name: "NegFR Multi".to_string(),
        size: 1,
        fr: -10,
        lr: 20,
        mf: 15,
        ..Default::default()
    };
    let unique_small = CharmSpec {
        name: "Unique Small".to_string(),
        size: 1,
        fr: 20,
        fhr: 5,
        unique_id: Some(777),
        ..Default::default()
    };
    let unique_large = CharmSpec {
        name: "Unique Large".to_string(),
        size: 3,
        fr: 30,
        lr: 30,
        mf: 25,
        unique_id: Some(777),
        ..Default::default()
    };
    let pool = vec![&neg_fr_multi, &unique_small, &unique_large];
    let c = BuildConstraints {
        mode: SearchMode::Power,
        min_fhr: 5,
        min_fr: 75,
        min_lr: 75,
        min_cr: 0,
        min_pr: 0,
        min_mf: 15,
        max_charm_slots: 2,
        ..Default::default()
    };
    let mut solver = new_solver(&pool, &c, SearchMode::Power);

    // Feasible in 2 slots via NegFR Multi (-10 FR, +20 LR, +15 MF) + Unique Small (+20 FR, +5 FHR).
    let leaf = Stats {
        fr: 65,
        lr: 55,
        cr: 0,
        pr: 0,
        fhr: 0,
        mf: 0,
        ..Default::default()
    };
    let picked = solver
        .solve(&[], leaf, (0, 0))
        .expect("feasible negative-res + mixed-size unique combination must not be pruned");
    assert_eq!(picked.len(), 2);
    assert!(picked.iter().map(|ch| ch.fr).sum::<i32>() >= 10);
    assert!(picked.iter().map(|ch| ch.lr).sum::<i32>() >= 20);
    assert!(picked.iter().map(|ch| ch.fhr).sum::<i32>() >= 5);
    assert!(picked.iter().map(|ch| ch.mf).sum::<i32>() >= 15);
}

#[test]
fn test_power_mode_filler_prefers_life_over_pr_when_min_pr_lowered() {
    let life_sc = CharmSpec {
        name: "SC of Vita".to_string(),
        size: 1,
        life: 10,
        ..Default::default()
    };
    let pr_sc = CharmSpec {
        name: "Emerald SC".to_string(),
        size: 1,
        pr: 11,
        ..Default::default()
    };
    let pool = vec![&life_sc, &pr_sc];
    let leaf = Stats {
        fr: 75,
        lr: 75,
        cr: 75,
        pr: 0,
        ..Default::default()
    };

    // min_pr = 0, ignore_pr = false: 1 slot picks Life SC over PR SC; 2 slots still fills PR SC into empty slot.
    let c_low_pr = BuildConstraints {
        mode: SearchMode::Power,
        min_fhr: 0,
        min_fr: 75,
        min_lr: 75,
        min_cr: 75,
        min_pr: 0,
        ignore_pr: false,
        max_charm_slots: 1,
        ..Default::default()
    };
    let mut s1 = new_solver(&pool, &c_low_pr, SearchMode::Power);
    let p1 = s1.solve(&[], leaf, (0, 0)).unwrap();
    assert_eq!(p1.len(), 1);
    assert_eq!(p1[0].name, "SC of Vita");

    let mut c_two_slots = c_low_pr.clone();
    c_two_slots.max_charm_slots = 2;
    let mut s2 = new_solver(&pool, &c_two_slots, SearchMode::Power);
    let p2 = s2.solve(&[], leaf, (0, 0)).unwrap();
    assert_eq!(p2.len(), 2);

    // ignore_pr = true: plain PR SC is not picked even into an empty leftover slot.
    let mut c_ignore = c_two_slots;
    c_ignore.ignore_pr = true;
    let mut s3 = new_solver(&pool, &c_ignore, SearchMode::Power);
    let p3 = s3.solve(&[], leaf, (0, 0)).unwrap();
    assert_eq!(p3.len(), 1);
    assert_eq!(p3[0].name, "SC of Vita");
}

#[test]
fn test_shared_charm_cache_and_fork_share_indices() {
    use std::sync::Arc;

    use super::dp::CharmCacheKey;
    use super::solver::{SharedCharmCache, SharedCharmCaches};

    let cache = SharedCharmCache::new();
    let key = CharmCacheKey {
        sunder_idx: 0,
        slot_budget: 10,
        need_str: 0,
        need_dex: 0,
        need_fhr: 0,
        need_frw: 0,
        need_mf: 0,
        delta_res: [0; 4],
        room: [0; 4],
    };
    let mut key_other_sunder = key;
    key_other_sunder.sunder_idx = 1;

    // First inserted cache entry wins (no overwrite churn), and sunder_idx keys stay isolated.
    cache.insert_cache(key, Some((2, vec![1, 2])));
    cache.insert_cache(key, Some((9, vec![9])));
    assert_eq!(cache.get_cache(&key), Some(Some((2, vec![1, 2]))));
    assert_eq!(cache.get_cache(&key_other_sunder), None);

    // record_failed_floor always retains the minimum (strongest) floor.
    cache.record_failed_floor(key, 5);
    cache.record_failed_floor(key, 3);
    cache.record_failed_floor(key, 7);
    assert_eq!(cache.get_failed_floor(&key), Some(3));

    // CharmSolver::fork shares immutable Arc indices while isolating L1 caches.
    let c = BuildConstraints {
        mode: SearchMode::Leveling,
        max_charm_slots: 4,
        ..Default::default()
    };
    let vita = CharmSpec {
        name: "SC of Vita".into(),
        size: 1,
        life: 20,
        ..Default::default()
    };
    let pool = [&vita];
    let template = CharmSolver::new(&pool, &c);
    let shared_caches = SharedCharmCaches::for_solver(&template);
    let mut forked_a = template.fork(&shared_caches);
    let forked_b = template.fork(&shared_caches);

    assert!(Arc::ptr_eq(&template.pool, &forked_a.pool));
    assert!(Arc::ptr_eq(&template.sunder_opts, &forked_a.sunder_opts));
    assert!(Arc::ptr_eq(&template.non_dps, &forked_a.non_dps));
    assert!(Arc::ptr_eq(&forked_a.non_dps, &forked_b.non_dps));

    forked_a.cache.insert(key, None);
    assert!(forked_b.cache.is_empty());
}

#[test]
fn test_ignore_pr_masks_groups_and_res_feas_ub_includes_pure_and_neg_res() {
    let sc_tri = CharmSpec {
        name: "Tri SC".into(),
        size: 1,
        fr: 5,
        lr: 5,
        cr: 5,
        ..Default::default()
    };
    let sc_all = CharmSpec {
        name: "All SC".into(),
        size: 1,
        fr: 5,
        lr: 5,
        cr: 5,
        pr: 11,
        ..Default::default()
    };
    let sc_pr = CharmSpec {
        name: "Emerald SC".into(),
        size: 1,
        pr: 11,
        ..Default::default()
    };
    let sc_pure_fr = CharmSpec {
        name: "Ruby SC".into(),
        size: 1,
        fr: 11,
        ..Default::default()
    };
    let sc_pure_lr = CharmSpec {
        name: "Amber SC".into(),
        size: 1,
        lr: 11,
        ..Default::default()
    };
    let sc_neg_mix = CharmSpec {
        name: "NegMix SC".into(),
        size: 1,
        fr: 15,
        lr: -10,
        ..Default::default()
    };

    let c_ign = BuildConstraints {
        mode: SearchMode::Leveling,
        ignore_pr: true,
        min_fr: 75,
        min_lr: 75,
        min_cr: 75,
        min_pr: -100,
        min_fhr: 0,
        max_charm_slots: 3,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            base_hell_res: 0,
            ..Default::default()
        },
        ..Default::default()
    };
    let pool = [
        &sc_tri,
        &sc_tri,
        &sc_all,
        &sc_pr,
        &sc_pure_fr,
        &sc_pure_fr,
        &sc_pure_lr,
        &sc_neg_mix,
    ];
    let mut solver = new_solver(&pool, &c_ign, SearchMode::Leveling);
    // Emerald SC is ignored and Tri SC + All SC merge into a single Multi group when ignore_pr = true.
    assert_eq!(solver.non_dps.groups.len(), 2); // merged (Tri+All) and NegMix
    assert_eq!(solver.non_dps.pure_axes[6].max_gain, 0);

    // Pure FR/LR charms alone can satisfy FR=-22, LR=-11 in 3 slots (must NOT be pruned).
    let leaf_ok = Stats {
        fr: 53,
        lr: 64,
        cr: 75,
        pr: -100,
        ..Default::default()
    };
    assert!(solver.solve(&[], leaf_ok, (0, 0)).is_some());

    // FR=-15, LR=-15, CR=-15 in 3 slots: satisfied by 3x (Tri/All) SC (must NOT be pruned).
    let leaf_tri = Stats {
        fr: 60,
        lr: 60,
        cr: 60,
        pr: -100,
        ..Default::default()
    };
    assert!(solver.solve(&[], leaf_tri, (0, 0)).is_some());

    // FR=-16, LR=-16, CR=-16 in 3 slots: total deficit 48 > max 3*15=45 -> infeasible.
    let leaf_bad = Stats {
        fr: 59,
        lr: 59,
        cr: 59,
        pr: -100,
        ..Default::default()
    };
    assert!(solver.solve(&[], leaf_bad, (0, 0)).is_none());

    // Feasible combo requiring NegMix (fr:15, lr:-10) + pure LR (11): nets FR +15, LR +1 in 2 slots.
    let neg_mix_pool = [&sc_neg_mix, &sc_pure_lr];
    let mut neg_mix_solver = new_solver(&neg_mix_pool, &c_ign, SearchMode::Leveling);
    let leaf_neg_ok = Stats {
        fr: 60,
        lr: 74,
        cr: 75,
        pr: -100,
        ..Default::default()
    };
    let res_neg = neg_mix_solver
        .solve(&[], leaf_neg_ok, (0, 0))
        .expect("must find NegMix + Amber");
    assert_eq!(res_neg.iter().map(|c| c.fr).sum::<i32>(), 15);
    assert_eq!(res_neg.iter().map(|c| c.lr).sum::<i32>(), 1);

    // Merging negative-PR and 0-PR charms in one Multi group under ignore_pr=true must never falsely prune.
    let sc_neg_pr = CharmSpec {
        name: "NegPR Tri SC".into(),
        size: 1,
        fr: 5,
        lr: 5,
        pr: -10,
        life: 20,
        ..Default::default()
    };
    let sc_zero_pr = CharmSpec {
        name: "ZeroPR Tri SC".into(),
        size: 1,
        fr: 5,
        lr: 5,
        pr: 0,
        ..Default::default()
    };
    let neg_pr_pool = [&sc_neg_pr, &sc_zero_pr];
    let mut neg_pr_solver = new_solver(&neg_pr_pool, &c_ign, SearchMode::Leveling);
    assert_eq!(neg_pr_solver.non_dps.groups.len(), 1);
    let leaf_need_two = Stats {
        fr: 65,
        lr: 65,
        cr: 75,
        pr: -100,
        ..Default::default()
    };
    assert_eq!(
        neg_pr_solver
            .solve(&[], leaf_need_two, (0, 0))
            .expect("must not falsely prune merged neg-PR + 0-PR")
            .len(),
        2
    );

    // ignore_pr=false keeps Emerald SC, keeps Tri/All separate, and populates pure_res_ub_items[3].
    let mut c_with_pr = c_ign.clone();
    c_with_pr.ignore_pr = false;
    c_with_pr.min_pr = 75;
    let mut pr_solver = new_solver(&pool, &c_with_pr, SearchMode::Leveling);
    assert_eq!(pr_solver.non_dps.groups.len(), 3); // Tri, All, NegMix
    assert!(!pr_solver.non_dps.pure_res_ub_items[3].is_empty());
    let leaf_pr_bad = Stats {
        fr: 75,
        lr: 75,
        cr: 75,
        pr: 52, // deficit 23 > max 11 (Emerald) + 11 (All) = 22
        ..Default::default()
    };
    assert!(pr_solver.solve(&[], leaf_pr_bad, (0, 0)).is_none());

    // MaxRes with ignore_pr=true excludes PR from groups and scoring.
    let mut c_max_res_ign = c_ign;
    c_max_res_ign.mode = SearchMode::MaxRes;
    c_max_res_ign.min_fr = 0;
    c_max_res_ign.min_lr = 0;
    c_max_res_ign.min_cr = 0;
    let mr_solver = new_solver(&pool, &c_max_res_ign, SearchMode::MaxRes);
    assert_eq!(mr_solver.non_dps.pure_res_ub_items[3].len(), 0);
}

#[test]
fn test_charm_stat_ub_and_multi_life_vit_ub_soundness() {
    // HIGH #2: charm_stat_ub must keep min_size across Unique options, not only the size of max_val.
    let uniq_big = CharmSpec {
        name: "Unique Big".into(),
        size: 3,
        life: 20,
        unique_id: Some(901),
        ..Default::default()
    };
    let uniq_small = CharmSpec {
        name: "Unique Small".into(),
        size: 1,
        life: 19,
        unique_id: Some(901),
        ..Default::default()
    };
    let filler_sc = CharmSpec {
        name: "Filler SC".into(),
        size: 1,
        life: 20,
        ..Default::default()
    };
    let u_pool = [&uniq_big, &uniq_small, &filler_sc];
    assert!(
        super::greedy::charm_stat_ub(&u_pool[..2], 1, |ch| ch.life) >= 19,
        "Unique min_size=1 option with life=19 must not be underestimated as size=3"
    );
    assert!(super::greedy::charm_stat_ub(&u_pool, 2, |ch| ch.life) >= 39);

    // HIGH #1: CharmGroup::Multi with mixed life/vit members must report max across all members.
    let vit_sk = CharmSpec {
        name: "Vit Skiller".into(),
        size: 1,
        skills: 1,
        vit: 7, // eff_life = 21 on Paladin (3/vit), not BO-able
        life: 0,
        ..Default::default()
    };
    let life_sk = CharmSpec {
        name: "Life Skiller".into(),
        size: 1,
        skills: 1,
        life: 20, // BO-able -> beats vit=7 when BO mult > 1.05
        vit: 0,
        ..Default::default()
    };
    let m_pool = [&vit_sk, &life_sk];
    let g = super::dp::CharmGroup::Multi {
        members: vec![0, 1],
        size: 1,
        stats: super::dp::StatTotals::from_charm(&vit_sk),
    };
    assert_eq!(
        g.ub_entry_with_pool(&m_pool, |ch| ch.life),
        Some((20, 1, 2))
    );
    assert_eq!(
        g.ub_entry_with_pool(&m_pool, |ch| CharClass::Paladin.life_per_vit(ch.vit)),
        Some((21, 1, 2))
    );
}

#[test]
fn test_pure_axis_dp_min_slots_lut_boundaries_and_fallback() {
    let empty = super::dp::PureAxisDp::build(&[], 10, CharClass::Sorceress, false);
    assert_eq!(empty.min_slots_for(0), Some(0));
    assert_eq!(empty.min_slots_for(-5), Some(0));
    assert_eq!(empty.min_slots_for(1), None);

    let sc = CharmSpec {
        name: "SC".into(),
        size: 1,
        fr: 10,
        ..Default::default()
    };
    let gc = CharmSpec {
        name: "GC".into(),
        size: 3,
        fr: 30,
        ..Default::default()
    };
    let dp = super::dp::PureAxisDp::build(
        &[(0, &sc, 10), (1, &gc, 30)],
        6,
        CharClass::Sorceress,
        false,
    );
    assert!(!dp.min_slots_lut.is_empty());
    assert_eq!(dp.min_slots_for(0), Some(0));
    assert_eq!(dp.min_slots_for(1), Some(1));
    assert_eq!(dp.min_slots_for(10), Some(1));
    assert_eq!(dp.min_slots_for(11), Some(3));
    assert_eq!(dp.min_slots_for(30), Some(3));
    assert_eq!(dp.min_slots_for(31), Some(4));
    assert_eq!(dp.min_slots_for(40), Some(4));
    assert_eq!(dp.min_slots_for(41), None);

    // Above MAX_PURE_LUT (1024), falls back to partition_point without building a LUT.
    let big = CharmSpec {
        name: "Big".into(),
        size: 1,
        fr: 1025,
        ..Default::default()
    };
    let dp_big = super::dp::PureAxisDp::build(&[(0, &big, 1025)], 2, CharClass::Sorceress, false);
    assert!(dp_big.min_slots_lut.is_empty());
    assert_eq!(dp_big.min_slots_for(1024), Some(1));
    assert_eq!(dp_big.min_slots_for(1025), Some(1));
    assert_eq!(dp_big.min_slots_for(1026), None);
}

#[test]
fn test_eval_sorted_ub_capped_edge_cases() {
    use super::dp::{UbGroupEntry, eval_sorted_ub, eval_sorted_ub_capped};
    let entries = [
        UbGroupEntry {
            g_idx: 0,
            val: 10,
            size: 0,
            count: 1,
        },
        UbGroupEntry {
            g_idx: 1,
            val: 11,
            size: 1,
            count: 2,
        },
        UbGroupEntry {
            g_idx: 2,
            val: 25,
            size: 3,
            count: 2,
        },
    ];
    assert_eq!(eval_sorted_ub_capped(&entries, 0, 0, 100), 0);
    assert_eq!(eval_sorted_ub_capped(&entries, 0, 5, 0), 0);
    assert_eq!(eval_sorted_ub_capped(&entries, 0, 5, -3), 0);
    assert_eq!(eval_sorted_ub_capped(&entries, 0, 1, 5), 5);
    assert_eq!(eval_sorted_ub_capped(&entries, 1, 3, 100), 31); // 2*11 + ceil(25*1/3)=9
    assert_eq!(eval_sorted_ub_capped(&entries, 1, 3, 20), 20);
    assert_eq!(
        eval_sorted_ub_capped(&entries, 1, 3, i32::MAX),
        eval_sorted_ub(&entries, 1, 3)
    );
}

#[test]
fn test_max_res_gain_ub_floor_overflow_and_scratch_reuse() {
    use super::exact::ResUbScratch;
    let c = BuildConstraints {
        mode: SearchMode::MaxRes,
        max_charm_slots: 10,
        ..BuildConstraints::default()
    };
    let gc_odd = CharmSpec {
        name: "AllRes GC".into(),
        size: 3,
        fr: 14,
        lr: 14,
        cr: 0,
        pr: 0,
        ..Default::default()
    };
    let sc_big = CharmSpec {
        name: "Overflow SC".into(),
        size: 1,
        fr: 45,
        lr: 45, // d = 90 * 6 = 540 >= RES_DENSITY_BUCKETS (512)
        ..Default::default()
    };
    let lc_huge = CharmSpec {
        name: "Size4".into(),
        size: 4, // mul == 0 -> fallback
        fr: 10,
        lr: 10,
        ..Default::default()
    };

    // Fast path: 28 res in size 3 (d = 56), rem_slots = 2 -> floor(2*56/6) = 18.
    let pool_fast = [&gc_odd];
    let solver_fast = CharmSolver::new(&pool_fast, &c);
    let mut scratch = ResUbScratch::new(16);
    assert_eq!(
        solver_fast.max_res_gain_ub(0, 2, [14, 14, 0, 0], 1, &mut scratch),
        18
    );
    // Reuse after `!done` (rem_slots > total cap).
    assert_eq!(
        solver_fast.max_res_gain_ub(0, 10, [14, 14, 0, 0], 1, &mut scratch),
        28
    );

    // Overflow path (d >= 512): 90 (sz 1) + floor(28*1/3) = 99.
    let pool_ovf = [&gc_odd, &sc_big];
    let solver_ovf = CharmSolver::new(&pool_ovf, &c);
    assert_eq!(
        solver_ovf.max_res_gain_ub(0, 2, [50, 50, 0, 0], 1, &mut scratch),
        99
    );
    let pool_sz4 = [&gc_odd, &lc_huge];
    let solver_sz4 = CharmSolver::new(&pool_sz4, &c);
    assert_eq!(
        solver_sz4.max_res_gain_ub(0, 2, [20, 20, 0, 0], 1, &mut scratch),
        18
    );
    // Verify scratch stays clean for a subsequent fast-path call.
    assert_eq!(
        solver_fast.max_res_gain_ub(0, 2, [14, 14, 0, 0], 1, &mut scratch),
        18
    );
}

#[test]
fn test_joint_surplus_suf_max_boundaries_and_empty_pool() {
    let c = BuildConstraints {
        mode: SearchMode::Mf,
        max_charm_slots: 10,
        ..BuildConstraints::default()
    };
    let empty_solver = CharmSolver::new(&[], &c);
    assert_eq!(empty_solver.non_dps.joint_surplus_start.len(), 1);
    assert_eq!(empty_solver.non_dps.joint_surplus_suf_max, vec![0]);
    assert!(empty_solver.non_dps.joint_feasible(0, 5, [0; 9]));
    let mut neg_delta = [0; 9];
    neg_delta[3] = -10;
    neg_delta[4] = -10;
    assert!(!empty_solver.non_dps.joint_feasible(0, 1, neg_delta));

    let pure_fr = CharmSpec {
        name: "Pure FR".into(),
        size: 1,
        fr: 10,
        ..Default::default()
    };
    let pure_lr = CharmSpec {
        name: "Pure LR".into(),
        size: 1,
        lr: 10,
        ..Default::default()
    };
    let dual = CharmSpec {
        name: "Dual".into(),
        size: 1,
        fr: 5,
        lr: 5,
        mf: 7,
        ..Default::default()
    };
    let pool = [&pure_fr, &pure_lr, &dual];
    let solver = CharmSolver::new(&pool, &c);
    let g_len = solver.non_dps.groups.len();
    assert_eq!(solver.non_dps.joint_surplus_start.len(), g_len + 1);
    assert_eq!(
        solver.non_dps.joint_surplus_start[g_len],
        solver.non_dps.joint_surplus_groups.len()
    );
    // At g_idx == groups.len(), no surplus remains.
    assert!(!solver.non_dps.joint_feasible(g_len, 1, neg_delta));
}

#[test]
fn test_mf_speed_keeps_pure_and_hybrid_frw_charms_in_non_dps_ub() {
    use crate::types::{CasterSkillModel, SkillModel};
    let c = BuildConstraints {
        mode: SearchMode::MfSpeed,
        offense: OffenseProfile::Caster,
        min_frw: 0,
        max_charm_slots: 1,
        skills: SkillModel::Caster(CasterSkillModel {
            blizz_dmg: vec![1000.0],
            ..Default::default()
        }),
        ..Default::default()
    };
    let pure_frw = CharmSpec {
        name: "Inertia SC".into(),
        size: 1,
        frw: 3,
        ..Default::default()
    };
    let mf_life = CharmSpec {
        name: "7MF Vita SC".into(),
        size: 1,
        mf: 7,
        life: 20,
        ..Default::default()
    };
    let mf_frw = CharmSpec {
        name: "7MF Inertia SC".into(),
        size: 1,
        mf: 7,
        frw: 3,
        ..Default::default()
    };

    // Pure FRW charm must remain visible in non_dps nd_frw_at even when min_frw == 0.
    let pool_pure = [&pure_frw];
    let solver_pure = CharmSolver::new(&pool_pure, &c);
    let dps_pure = solver_pure.dps.as_ref().expect("dps refiner built");
    assert_eq!(dps_pure.index.nd_frw_at[1], 3);

    // Hybrid 7MF+3FRW must not be collapsed/truncated away behind 7MF+20life when max_slots == 1.
    let pool_hybrid = [&mf_life, &mf_frw];
    let solver_hybrid = CharmSolver::new(&pool_hybrid, &c);
    let dps_hybrid = solver_hybrid.dps.as_ref().expect("dps refiner built");
    assert_eq!(dps_hybrid.index.nd_frw_at[1], 3);
    assert_eq!(dps_hybrid.index.nd_mf_at[1], 7);
}

#[test]
fn test_max_res_cap_room_cache_isolation_in_leveling_and_leveling_res() {
    use super::solver::SharedCharmCaches;

    let fr_sc = CharmSpec {
        name: "Ruby SC".into(),
        size: 1,
        fr: 11,
        ..Default::default()
    };
    let life_sc = CharmSpec {
        name: "Vita SC".into(),
        size: 1,
        life: 8,
        ..Default::default()
    };
    let pool = [&fr_sc, &life_sc];

    for mode in [SearchMode::Leveling, SearchMode::LevelingRes] {
        let c = BuildConstraints {
            mode,
            max_charm_slots: 1,
            min_fhr: 0,
            min_fr: 75,
            min_lr: 75,
            min_cr: 75,
            ignore_pr: true,
            ..Default::default()
        };
        c.validate().expect("valid constraints");

        // Both leaves have FR >= 75 (so delta_res = 0 and opt_caps room = 0) and +5% max FR
        // (caps = 80). Leaf A has FR = 75 (cap_room = 5 -> Ruby SC scores 5*2=10 > Vita SC 8),
        // while Leaf B has FR = 80 (cap_room = 0 -> Ruby SC scores 0 < Vita SC 8).
        let leaf_needs_cap_fr = Stats {
            fr: 75,
            lr: 75,
            cr: 75,
            max_fr: 5,
            ..Default::default()
        };
        let leaf_already_capped = Stats {
            fr: 80,
            lr: 75,
            cr: 75,
            max_fr: 5,
            ..Default::default()
        };

        let template = CharmSolver::new_with_mode(&pool, &c, mode);
        let shared = SharedCharmCaches::for_solver(&template);
        let mut w1 = template.fork(&shared);
        let mut w2 = template.fork(&shared);

        // Warm shared L2 cache with leaf_needs_cap_fr first, then query leaf_already_capped.
        let p1 = w1.solve(&[], leaf_needs_cap_fr, (0, 0)).expect("leaf A");
        let p2 = w2.solve(&[], leaf_already_capped, (0, 0)).expect("leaf B");
        assert_eq!(p1.len(), 1);
        assert_eq!(p2.len(), 1);
        assert_eq!(
            p1[0].name, "Ruby SC",
            "mode={mode}: FR=75 < 80 cap should pick FR filler"
        );
        assert_eq!(
            p2[0].name, "Vita SC",
            "mode={mode}: FR=80 == 80 cap must not reuse FR filler"
        );

        // Also check L1 isolation within the same worker in reverse order.
        let mut fresh = CharmSolver::new_with_mode(&pool, &c, mode);
        let r2 = fresh
            .solve(&[], leaf_already_capped, (0, 0))
            .expect("leaf B");
        let r1 = fresh.solve(&[], leaf_needs_cap_fr, (0, 0)).expect("leaf A");
        assert_eq!(r2[0].name, "Vita SC");
        assert_eq!(r1[0].name, "Ruby SC");
    }
}

#[test]
fn test_pure_res_dp_edge_cases_min_slots_extra_zero_ignore_pr_and_neg_res() {
    // 1. Cross-axis 1D DP tie-break: 2-slot LC (+10 FR) vs 1-slot SC (+10 LR) with extra=2
    //    must pick the 1-slot SC so the remaining slot receives Vita SC.
    let lc_fr = CharmSpec {
        name: "Ruby LC".into(),
        size: 2,
        fr: 10,
        ..Default::default()
    };
    let sc_lr = CharmSpec {
        name: "Amber SC".into(),
        size: 1,
        lr: 10,
        ..Default::default()
    };
    let vita_sc = CharmSpec {
        name: "Vita SC".into(),
        size: 1,
        life: 20,
        ..Default::default()
    };
    let pool_tie = [&lc_fr, &sc_lr, &vita_sc];
    let c_tie = BuildConstraints {
        mode: SearchMode::LevelingRes,
        max_charm_slots: 2,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        ignore_pr: true,
        ..Default::default()
    };
    let mut s_tie = new_solver(&pool_tie, &c_tie, SearchMode::LevelingRes);
    let leaf_tie = Stats {
        fr: 65,
        lr: 65,
        cr: 75,
        ..Default::default()
    };
    let picked_tie = s_tie.solve_with_min_main(leaf_tie, (0, 0), 0).unwrap();
    let names_tie: Vec<&str> = picked_tie.iter().map(|ch| ch.name.as_str()).collect();
    assert!(
        names_tie.contains(&"Amber SC") && names_tie.contains(&"Vita SC"),
        "expected 1-slot Amber SC + Vita SC on cross-axis tie, got {names_tie:?}"
    );

    // 2. extra == 0 with base_s > 0 (mandatory pure res + non-res pure charms fill all slots)
    //    AND rem_res_ub_slots with both non-res and res must_pure > 0.
    let str_sc = CharmSpec {
        name: "Str SC".into(),
        size: 1,
        str_bonus: 2,
        ..Default::default()
    };
    let pool_zero = [&str_sc, &sc_lr];
    let c_zero = BuildConstraints {
        mode: SearchMode::MaxRes,
        max_charm_slots: 2,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 50,
        min_cr: 0,
        ignore_pr: true,
        ..Default::default()
    };
    let mut s_zero = new_solver(&pool_zero, &c_zero, SearchMode::MaxRes);
    let leaf_zero = Stats {
        fr: 75,
        lr: 40,
        cr: 75,
        ..Default::default()
    };
    let picked_zero = s_zero.solve_with_min_main(leaf_zero, (2, 0), 10).unwrap();
    assert_eq!(picked_zero.len(), 2);
    assert!(picked_zero.iter().any(|ch| ch.name == "Str SC"));
    assert!(picked_zero.iter().any(|ch| ch.name == "Amber SC"));

    // 3. ignore_pr = true in MaxRes: pure PR charm ignored, mixed FR+PR charm becomes pure FR.
    let pure_pr = CharmSpec {
        name: "Emerald SC".into(),
        size: 1,
        pr: 11,
        ..Default::default()
    };
    let fr_pr = CharmSpec {
        name: "Ruby Emerald SC".into(),
        size: 1,
        fr: 11,
        pr: 11,
        ..Default::default()
    };
    let pool_pr = [&pure_pr, &fr_pr, &vita_sc];
    let c_pr = BuildConstraints {
        mode: SearchMode::MaxRes,
        max_charm_slots: 1,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        ignore_pr: true,
        ..Default::default()
    };
    let mut s_pr = new_solver(&pool_pr, &c_pr, SearchMode::MaxRes);
    assert_eq!(s_pr.non_dps.pure_axes[3].max_gain, 11);
    assert_eq!(s_pr.non_dps.pure_axes[6].max_gain, 0);
    let leaf_pr = Stats {
        fr: 64,
        lr: 75,
        cr: 75,
        pr: 0,
        ..Default::default()
    };
    let picked_pr = s_pr.solve_with_min_main(leaf_pr, (0, 0), 0).unwrap();
    assert_eq!(picked_pr.len(), 1);
    assert_eq!(picked_pr[0].name, "Ruby Emerald SC");

    // 4. Negative-res DFS charm + pure single-res DP recovery in MaxRes.
    let neg_cr_big_fr = CharmSpec {
        name: "Cursed Ruby".into(),
        size: 1,
        fr: 25,
        cr: -10,
        ..Default::default()
    };
    let pure_cr = CharmSpec {
        name: "Sapphire SC".into(),
        size: 1,
        cr: 11,
        ..Default::default()
    };
    let pool_neg = [&neg_cr_big_fr, &pure_cr];
    let c_neg = BuildConstraints {
        mode: SearchMode::MaxRes,
        max_charm_slots: 2,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 50,
        ignore_pr: true,
        ..Default::default()
    };
    let mut s_neg = new_solver(&pool_neg, &c_neg, SearchMode::MaxRes);
    let leaf_neg = Stats {
        fr: 50,
        lr: 75,
        cr: 50,
        ..Default::default()
    };
    let picked_neg = s_neg.solve_with_min_main(leaf_neg, (0, 0), 0).unwrap();
    assert_eq!(picked_neg.len(), 2);
    assert!(picked_neg.iter().any(|ch| ch.name == "Cursed Ruby"));
    assert!(picked_neg.iter().any(|ch| ch.name == "Sapphire SC"));
}

#[test]
fn test_greedy_filler_index_edge_cases_neg_pr_phase_b_reentry_and_unique_overflow() {
    use super::greedy::{CharmState, GreedyFillerIndex, greedy_fill_remaining};

    // 1. Negative PR penalty still applies in Phase B when pr_filler_weight > 0 (ignore_pr=false),
    //    and does NOT apply when ignore_pr=true.
    let neg_pr_life = CharmSpec {
        name: "Cursed Vita".into(),
        size: 1,
        life: 20,
        pr: -10, // with pr_filler_weight=1.2: 20 - 12 = 8
        ..Default::default()
    };
    let plain_life = CharmSpec {
        name: "Plain Vita".into(),
        size: 1,
        life: 15,
        ..Default::default()
    };
    let pool_pr = [&neg_pr_life, &plain_life];
    let leaf_capped = Stats {
        fr: 75,
        lr: 75,
        cr: 75,
        pr: 75,
        ..Default::default()
    };
    let c_pr_on = BuildConstraints {
        mode: SearchMode::Power,
        max_charm_slots: 1,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 75,
        ignore_pr: false,
        ..Default::default()
    };
    let filler_on = GreedyFillerIndex::build(&pool_pr, &c_pr_on, SearchMode::Power);
    let mut st_on = CharmState::new(&pool_pr, 1, leaf_capped);
    greedy_fill_remaining(
        &mut st_on,
        &c_pr_on,
        SearchMode::Power,
        [75; 4],
        [0; 4],
        true,
        &filler_on,
    );
    assert_eq!(
        st_on.chosen_indices,
        vec![1],
        "Plain Vita (15) > Cursed Vita (8)"
    );

    let mut c_pr_off = c_pr_on.clone();
    c_pr_off.ignore_pr = true;
    let filler_off = GreedyFillerIndex::build(&pool_pr, &c_pr_off, SearchMode::Power);
    let mut st_off = CharmState::new(&pool_pr, 1, leaf_capped);
    greedy_fill_remaining(
        &mut st_off,
        &c_pr_off,
        SearchMode::Power,
        [75; 4],
        [0; 4],
        true,
        &filler_off,
    );
    assert_eq!(
        st_off.chosen_indices,
        vec![0],
        "ignore_pr=true: Cursed Vita (20) > Plain Vita (15)"
    );

    // 2. Phase B drops FR below caps via a negative-FR charm -> must re-enter Phase A so a
    //    pure FR charm (base_score == 0, absent from all_base_order) can be picked next.
    let neg_fr_life = CharmSpec {
        name: "Big Life Neg FR".into(),
        size: 1,
        life: 30,
        fr: -10,
        ..Default::default()
    };
    let pure_fr = CharmSpec {
        name: "Pure Ruby".into(),
        size: 1,
        fr: 11,
        ..Default::default()
    };
    let tiny_life = CharmSpec {
        name: "Tiny Life".into(),
        size: 1,
        life: 5,
        ..Default::default()
    };
    let pool_reenter = [&neg_fr_life, &pure_fr, &tiny_life];
    let filler_re = GreedyFillerIndex::build(&pool_reenter, &c_pr_off, SearchMode::Power);
    let mut st_re = CharmState::new(&pool_reenter, 2, leaf_capped);
    greedy_fill_remaining(
        &mut st_re,
        &c_pr_off,
        SearchMode::Power,
        [75; 4],
        [0; 4],
        true,
        &filler_re,
    );
    assert_eq!(
        st_re.chosen_indices,
        vec![0, 1],
        "after Big Life Neg FR drops FR to 65, Phase A must pick Pure Ruby (20) over Tiny Life (5)"
    );

    // 3. Phase B unblocks an earlier skipped `has_neg_res` charm after a positive-res pick.
    let blocked_big = CharmSpec {
        name: "Blocked Big".into(),
        size: 1,
        life: 45,
        fr: -10,
        ..Default::default()
    };
    let enabler = CharmSpec {
        name: "FR Enabler".into(),
        size: 1,
        life: 20,
        fr: 15,
        ..Default::default()
    };
    let mid_life = CharmSpec {
        name: "Mid Life".into(),
        size: 1,
        life: 15,
        ..Default::default()
    };
    let pool_unblock = [&blocked_big, &enabler, &mid_life];
    let filler_ub = GreedyFillerIndex::build(&pool_unblock, &c_pr_off, SearchMode::Power);
    let mut st_ub = CharmState::new(&pool_unblock, 2, leaf_capped);
    greedy_fill_remaining(
        &mut st_ub,
        &c_pr_off,
        SearchMode::Power,
        [75; 4],
        [75, 0, 0, 0],
        true,
        &filler_ub,
    );
    assert_eq!(
        st_ub.chosen_indices,
        vec![1, 0],
        "FR Enabler raises FR 75->90, unblocking Blocked Big (45) ahead of Mid Life (15)"
    );

    // 4. >16 distinct unique_ids must not silently allow duplicates.
    let unique_charms: Vec<CharmSpec> = (0..20)
        .flat_map(|uid| {
            [
                CharmSpec {
                    name: format!("U{uid}a"),
                    size: 1,
                    life: 20,
                    unique_id: Some(uid),
                    ..Default::default()
                },
                CharmSpec {
                    name: format!("U{uid}b"),
                    size: 1,
                    life: 20,
                    unique_id: Some(uid),
                    ..Default::default()
                },
            ]
        })
        .collect();
    let pool_u: Vec<&CharmSpec> = unique_charms.iter().collect();
    let mut c_u = c_pr_off;
    c_u.max_charm_slots = 40;
    let filler_u = GreedyFillerIndex::build(&pool_u, &c_u, SearchMode::Power);
    let mut st_u = CharmState::new(&pool_u, 40, leaf_capped);
    greedy_fill_remaining(
        &mut st_u,
        &c_u,
        SearchMode::Power,
        [75; 4],
        [0; 4],
        true,
        &filler_u,
    );
    assert_eq!(
        st_u.chosen_indices.len(),
        20,
        "must pick each of the 20 unique_ids at most once"
    );
}

#[test]
fn test_dfs_charms_dominance_memo_matches_brute_force_with_overwrites_and_neg_res() {
    // Pool with many hybrid Res+MF charms plus a negative-CR high-MF charm so DFS exceeds
    // DFS_MEMO_START_NODES (32), hits duplicate `(g_idx, rem_slots, clamped_delta)` states with
    // both lower and higher `cur_scalar`, and must keep positive CR headroom unclamped up to
    // `-suf_neg_res[g_idx][2]`.
    let charms = [
        CharmSpec {
            name: "FR+MF A".into(),
            size: 1,
            fr: 8,
            mf: 5,
            ..Default::default()
        },
        CharmSpec {
            name: "FR+MF B".into(),
            size: 1,
            fr: 9,
            mf: 6,
            ..Default::default()
        },
        CharmSpec {
            name: "LR+MF A".into(),
            size: 1,
            lr: 8,
            mf: 5,
            ..Default::default()
        },
        CharmSpec {
            name: "LR+MF B".into(),
            size: 1,
            lr: 9,
            mf: 6,
            ..Default::default()
        },
        CharmSpec {
            name: "CR+MF A".into(),
            size: 1,
            cr: 8,
            mf: 5,
            ..Default::default()
        },
        CharmSpec {
            name: "CR+MF B".into(),
            size: 1,
            cr: 11,
            mf: 4,
            ..Default::default()
        },
        CharmSpec {
            name: "AllRes SC".into(),
            size: 1,
            fr: 5,
            lr: 5,
            cr: 5,
            ..Default::default()
        },
        CharmSpec {
            name: "AllRes+MF LC".into(),
            size: 2,
            fr: 8,
            lr: 8,
            cr: 8,
            mf: 8,
            ..Default::default()
        },
        CharmSpec {
            name: "FHR+FR SC".into(),
            size: 1,
            fhr: 5,
            fr: 7,
            ..Default::default()
        },
        CharmSpec {
            name: "Cursed High MF".into(),
            size: 1,
            cr: -10,
            mf: 14,
            ..Default::default()
        },
    ];
    let pool: Vec<&CharmSpec> = charms.iter().collect();
    let c = BuildConstraints {
        mode: SearchMode::Mf,
        max_charm_slots: 6,
        min_fhr: 5,
        min_fr: 50,
        min_lr: 50,
        min_cr: 50,
        ignore_pr: true,
        ..Default::default()
    };
    let leaf = Stats {
        fr: 35,
        lr: 35,
        cr: 48, // needs CR headroom to afford Cursed High MF (-10 CR)
        ..Default::default()
    };

    // Brute-force exact maximum MF over all 2^10 subsets.
    let mut bf_best_mf = -1;
    for mask in 0..(1usize << charms.len()) {
        let mut slots = 0;
        let mut fhr = leaf.fhr;
        let mut fr = leaf.fr;
        let mut lr = leaf.lr;
        let mut cr = leaf.cr;
        let mut mf = 0;
        for (i, ch) in charms.iter().enumerate() {
            if (mask & (1 << i)) != 0 {
                slots += ch.size;
                fhr += ch.fhr;
                fr += ch.fr;
                lr += ch.lr;
                cr += ch.cr;
                mf += ch.mf;
            }
        }
        if slots <= c.max_charm_slots
            && fhr >= c.min_fhr
            && fr >= c.min_fr
            && lr >= c.min_lr
            && cr >= c.min_cr
        {
            bf_best_mf = bf_best_mf.max(mf);
        }
    }
    assert!(bf_best_mf > 0);

    let mut solver = new_solver(&pool, &c, SearchMode::Mf);
    let picked = solver.solve_with_min_main(leaf, (0, 0), 0).unwrap();
    let solver_mf: i32 = picked.iter().map(|ch| ch.mf).sum();
    assert_eq!(
        solver_mf, bf_best_mf,
        "memoized dfs_charms MF ({solver_mf}) must match brute force ({bf_best_mf})"
    );
}

#[test]
fn test_greedy_res_loop_prefers_smaller_size_on_equal_density_tie_regardless_of_pool_order() {
    // Regression test: Shimmering GC (+15@ / 3 slots = 5@/slot) and Shimmering SC (+5@ / 1 slot)
    // tie on per-slot resistance score when deficits >= 15. Picking the 3-slot GC first drops
    // LR/PR deficits to 3 so Ruby SC (+11 FR, +12 Life) outscores Shimmering SC, replacing
    // Garnet SC of Vita (+8 FR, +18 Life). Tie-breaking by smaller size must pick Shimmering SC
    // first regardless of whether GC or SC appears earlier in the pool.
    let shim_gc = CharmSpec {
        name: "Shimmering GC".into(),
        size: 3,
        fr: 15,
        lr: 15,
        cr: 15,
        pr: 15,
        ..CharmSpec::default()
    };
    let shim_sc = CharmSpec {
        name: "Shimmering SC".into(),
        size: 1,
        fr: 5,
        lr: 5,
        cr: 5,
        pr: 5,
        ..CharmSpec::default()
    };
    let ruby_sc = CharmSpec {
        name: "Ruby SC of Sustenance".into(),
        size: 1,
        fr: 11,
        life: 12,
        ..CharmSpec::default()
    };
    let garnet_sc = CharmSpec {
        name: "Garnet SC of Vita".into(),
        size: 1,
        fr: 8,
        life: 18,
        ..CharmSpec::default()
    };

    let c = BuildConstraints {
        mode: SearchMode::Power,
        max_charm_slots: 5,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 75,
        min_lr: 75,
        min_cr: 75,
        min_pr: 75,
        ..BuildConstraints::default()
    };
    let leaf = Stats {
        fr: 47,
        lr: 57,
        cr: 120,
        pr: 57,
        ..Stats::default()
    };

    // Order A: SC before GC; Order B: GC before SC (e.g., GC moved to earlier Inv column).
    for pool in [
        vec![&shim_sc, &shim_gc, &ruby_sc, &garnet_sc],
        vec![&shim_gc, &shim_sc, &ruby_sc, &garnet_sc],
    ] {
        let mut solver = new_solver(&pool, &c, SearchMode::Power);
        let picked = solver.solve_with_min_main(leaf, (0, 0), 0).unwrap();
        let names: Vec<&str> = picked.iter().map(|ch| ch.name.as_str()).collect();
        assert!(
            names.contains(&"Garnet SC of Vita"),
            "expected Garnet SC of Vita (+18 Life), got {names:?}"
        );
        assert!(
            !names.contains(&"Ruby SC of Sustenance"),
            "unexpected Ruby SC of Sustenance (+12 Life) in {names:?}"
        );
    }
}
