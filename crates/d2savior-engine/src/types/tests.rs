use super::*;
use crate::dps::{HandWeapon, OffenseProfile, WeaponClass, holy_shield_smite_dmg_2x};
use crate::stats::{Stats, equipped_hand_weapon};

#[test]
fn test_build_constraints_default_matches_expected() {
    let d = BuildConstraints::default();
    assert!(d.allow_mf);
    assert_eq!(d.min_fcr, 105);
    assert_eq!(d.min_fhr, 86);
    assert_eq!((d.min_fr, d.min_lr, d.min_cr, d.min_pr), (75, 75, 75, 0));
    assert_eq!(d.max_charm_slots, 23);
    assert_eq!(d.mode, SearchMode::Power);
    assert_eq!(d.character.base_hell_res, -100);
    assert_eq!(d.character.bo_base_bonus, 4);
    let caster = d.skills.caster().expect("default skills should be Caster");
    assert_eq!(
        (
            caster.blizz_base_lvl,
            caster.blizz_syn_pts,
            caster.cm_base_lvl
        ),
        (20, 54, 20)
    );
    assert_eq!(d.limit, 5);
    assert_eq!(
        (
            d.character.base_life,
            d.character.base_mana,
            d.character.base_str,
            d.character.base_dex
        ),
        (0, 0, 0, 0)
    );
    assert_eq!(d.character.char_class, CharClass::Sorceress);
    assert_eq!(
        (
            d.character.base_max_fr,
            d.character.base_max_lr,
            d.character.base_max_cr,
            d.character.base_max_pr
        ),
        (0, 0, 0, 0)
    );
    assert!(d.character.use_bo);
    assert_eq!(d.gear_policy, GearPolicy::Free);
    assert_eq!(d.offense, OffenseProfile::Caster);
    assert_eq!(d.target.target_type, TargetType::Champion);
}

#[test]
fn test_target_type_parsing_and_mechanics() {
    assert_eq!(TargetType::default(), TargetType::Champion);
    assert_eq!("trash".parse::<TargetType>(), Ok(TargetType::Trash));
    assert_eq!("CHAMPION".parse::<TargetType>(), Ok(TargetType::Champion));
    assert_eq!("Boss".parse::<TargetType>(), Ok(TargetType::Boss));
    assert!("uber".parse::<TargetType>().is_err());

    assert!(TargetType::Trash.allows_itd());
    assert!(!TargetType::Champion.allows_itd());
    assert!(!TargetType::Boss.allows_itd());

    assert_eq!(TargetType::Trash.gear_target_def_reduction(50), 50);
    assert_eq!(TargetType::Champion.gear_target_def_reduction(50), 25);
    assert_eq!(TargetType::Boss.gear_target_def_reduction(50), 25);
    assert_eq!(TargetType::Champion.gear_target_def_reduction(25), 12);
    assert_eq!(TargetType::Boss.gear_target_def_reduction(120), 50);

    assert_eq!(TargetType::Trash.slow_target_cap(), 90);
    assert_eq!(TargetType::Champion.slow_target_cap(), 50);
    assert_eq!(TargetType::Boss.slow_target_cap(), 50);

    // Stacking Holy Freeze (53%) + Slows Target hits the 85% attack-rate floor (15% min rate).
    assert_eq!(TargetType::Boss.effective_attack_slow_pct(0, 53, 1), 53.0);
    assert_eq!(TargetType::Boss.effective_attack_slow_pct(20, 53, 1), 73.0);
    assert_eq!(TargetType::Boss.effective_attack_slow_pct(32, 53, 1), 85.0);
    assert_eq!(TargetType::Boss.effective_attack_slow_pct(75, 53, 1), 85.0);
    // Pack of 5: Holy Freeze applies to all 5 targets, Slows Target to 1.
    assert!(
        (TargetType::Trash.effective_attack_slow_pct(75, 53, 5) - (85.0 + 4.0 * 53.0) / 5.0).abs()
            < 1e-9
    );
}

#[test]
fn test_char_class_and_offense_profile_parsing_and_scoring() {
    assert_eq!(CharClass::try_from(1), Ok(CharClass::Sorceress));
    assert_eq!(CharClass::try_from(3), Ok(CharClass::Paladin));
    assert!(CharClass::try_from(0).is_err());

    let caster: OffenseProfile = "caster".parse().unwrap();
    assert_eq!(caster, OffenseProfile::Caster);
    assert!(caster.validate_for_class(CharClass::Sorceress).is_ok());
    assert_eq!(
        OffenseProfile::Melee.validate_for_class(CharClass::Sorceress),
        Err(EngineError::OffenseNotForClass {
            offense: OffenseProfile::Melee,
            class: CharClass::Sorceress,
        })
    );
    assert!(
        OffenseProfile::Smite
            .validate_for_class(CharClass::Sorceress)
            .is_err()
    );
    assert!("unknown".parse::<OffenseProfile>().is_err());

    let melee: OffenseProfile = "MELEE".parse().unwrap();
    assert_eq!(melee, OffenseProfile::Melee);
    assert!(melee.validate_for_class(CharClass::Paladin).is_ok());
    let smite: OffenseProfile = "Smite".parse().unwrap();
    assert!(smite.validate_for_class(CharClass::Paladin).is_ok());
    assert!(smite.requires_shield());
    assert!(!OffenseProfile::Melee.requires_shield());
    assert_eq!(OffenseProfile::Caster.score(3, 50, 50), 3);
    assert_eq!(
        OffenseProfile::Melee.score(2, 100, 40),
        2 * 20 + (80 * 3) / 2
    );
    assert_eq!(OffenseProfile::Zeal.score(2, 18, 40), 2 * 20 + (18 * 3) / 2);
    assert_eq!(smite.score(2, 100, 120), 100 * 4 + 80 * 2 + 20);
}

#[test]
fn test_empty_hand_weapon_matches_between_search_and_eval() {
    let empty_wep = ItemSpec::empty(Slot::Weapon);
    assert_eq!(empty_wep.hand_weapon(), HandWeapon::empty());
    assert_eq!(equipped_hand_weapon(&[&empty_wep]), HandWeapon::empty());
    assert_eq!(equipped_hand_weapon(&[]), HandWeapon::empty());
    assert_eq!(empty_wep.hand_weapon().str_pct, 100);
}

#[test]
fn test_fast_leaf_dps_matches_compute_dps_detailed() {
    let base_melee = MeleeSkillModel {
        action_hits: vec![1, 2, 3, 4, 5],
        action_ed: vec![0, 50, 100, 150, 200],
        action_ar_pct: vec![0, 20, 40, 60, 80],
        aura_hit_dmg: vec![0.0, 40.0, 80.0],
        aura_pulse_dps: vec![0.0, 15.0, 30.0],
        aura_ar_pct: vec![0, 10, 20],
        aura_target_def_pct: vec![0, 25, 50],
        ..Default::default()
    };
    let base_c = BuildConstraints {
        offense: OffenseProfile::Melee,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 85,
            ..Default::default()
        },
        target: TargetProfile {
            target_def: 1500,
            target_hp: 12000,
            targets: 3,
            ..Default::default()
        },
        skills: SkillModel::Melee(base_melee.clone()),
        ..Default::default()
    };
    let bow = HandWeapon {
        phys_2x: Half::from_raw(60),
        wsm: 0,
        wclass: WeaponClass::Bow,
        str_pct: 0,
        dex_pct: 100,
        can_zeal: false,
        splash_fire: true,
        splash_fire_2x: Half::from_raw(90),
    };
    let sword = HandWeapon {
        phys_2x: Half::from_raw(80),
        wsm: -10,
        wclass: WeaponClass::OneHandSwing,
        str_pct: 100,
        dex_pct: 0,
        can_zeal: true,
        splash_fire: false,
        splash_fire_2x: Half::from_raw(0),
    };
    let deltas = [(0, 0, 0, 0, 0), (120, 15, 22, 18, 40), (5000, 40, 0, 10, 0)];

    let scenarios = [
        // 1. Bow + splash_fire + aura_is_fire + pierce + decrep + ow + poison/venom + cb + static + orb
        (
            OffenseProfile::Melee,
            bow,
            Stats {
                all_skills: 1,
                class_skills: 1,
                dex_bonus: 120,
                ar: 200,
                ar_pct: 50,
                ias: 35,
                ds: 25,
                cs_oskill: 3,
                cb: 30,
                ow: 25,
                ctc_decrep_pct: 20,
                ctc_static_pct: 15,
                ctc_orb_dmg_2x: Half::from_raw(100),
                ctc_venom_dps_2x: Half::from_raw(60),
                psn_dps_2x: Half::from_raw(30),
                pierce: 66,
                flat_phys_2x: Half::from_raw(10),
                flat_fire_2x: Half::from_raw(20),
                flat_elem_2x: Half::from_raw(14),
                off_ed: 80,
                ed_demon: 150,
                ed_undead: 100,
                ..Default::default()
            },
            BuildConstraints {
                target: TargetProfile {
                    target_type: TargetType::Trash,
                    ..base_c.target.clone()
                },
                skills: SkillModel::Melee(MeleeSkillModel {
                    aura_is_fire: true,
                    ..base_melee
                }),
                ..base_c.clone()
            },
        ),
        // 2. ITD active on trash
        (
            OffenseProfile::Zeal,
            sword,
            Stats {
                itd: 1,
                str_bonus: 100,
                dex_bonus: 50,
                ar: 10,
                ias: 40,
                ..Default::default()
            },
            BuildConstraints {
                target: TargetProfile {
                    target_type: TargetType::Trash,
                    ..base_c.target.clone()
                },
                ..base_c.clone()
            },
        ),
        // 3. eff_dr == 0
        (
            OffenseProfile::Melee,
            sword,
            Stats {
                str_bonus: 80,
                dex_bonus: 40,
                ..Default::default()
            },
            BuildConstraints {
                target: TargetProfile {
                    target_def: 0,
                    target_type: TargetType::Boss,
                    ..base_c.target.clone()
                },
                ..base_c.clone()
            },
        ),
        // 4. CTH already capped at 0.95 (high AR)
        (
            OffenseProfile::Zeal,
            sword,
            Stats {
                str_bonus: 100,
                dex_bonus: 100,
                ar: 100_000,
                ..Default::default()
            },
            BuildConstraints {
                target: TargetProfile {
                    target_type: TargetType::Champion,
                    ..base_c.target.clone()
                },
                ..base_c.clone()
            },
        ),
        // 5. Negative base values (verify `.max(0)` clamp parity)
        (
            OffenseProfile::Melee,
            HandWeapon {
                phys_2x: Half::from_raw(0),
                ..sword
            },
            Stats {
                ar: -50,
                flat_phys_2x: Half::from_raw(-10),
                flat_fire_2x: Half::from_raw(-8),
                flat_elem_2x: Half::from_raw(-6),
                psn_dps_2x: Half::from_raw(-20),
                ..Default::default()
            },
            base_c.clone(),
        ),
        // 6. Smite with Holy Shield + Fanaticism + Crushing Blow + OW + Decrep + CtC Orb
        (
            OffenseProfile::Smite,
            sword,
            Stats {
                all_skills: 1,
                action_skill_bonus: 1,
                def_skill: 1,
                str_bonus: 100,
                ias: 35,
                cb: 50,
                ow: 25,
                off_ed: 300,
                flat_phys_2x: Half::from_raw(852),
                ctc_decrep_pct: 20,
                ctc_static_pct: 15,
                ctc_orb_dmg_2x: Half::from_raw(100),
                ..Default::default()
            },
            BuildConstraints {
                offense: OffenseProfile::Smite,
                skills: SkillModel::Melee(MeleeSkillModel {
                    action_hits: vec![1],
                    action_ed: vec![15, 30, 45],
                    aura_ed: vec![50, 67, 84],
                    aura_ias: vec![14, 18, 22],
                    holy_shield_base_lvl: 19,
                    ..Default::default()
                }),
                ..base_c.clone()
            },
        ),
    ];

    for (idx, (offense, hand, leaf, c)) in scenarios.iter().enumerate() {
        let rc = c;
        let fast = offense.fast_leaf_dps(*hand, *leaf, rc);
        for &(add_ar, add_phys, add_elem, add_fire, add_psn) in &deltas {
            let add_phys = Half::from_raw(add_phys);
            let add_elem = Half::from_raw(add_elem);
            let add_fire = Half::from_raw(add_fire);
            let add_psn = Half::from_raw(add_psn);
            let eff_add_phys = if *offense == OffenseProfile::Smite {
                Half::ZERO
            } else {
                add_phys
            };
            let s = Stats {
                ar: leaf.ar + add_ar,
                flat_phys_2x: leaf.flat_phys_2x + eff_add_phys,
                flat_elem_2x: leaf.flat_elem_2x + add_elem,
                flat_fire_2x: leaf.flat_fire_2x + add_fire,
                psn_dps_2x: leaf.psn_dps_2x + add_psn,
                ..*leaf
            };
            let exact = offense.compute_dps_detailed(*hand, s, rc).eff_dps;
            let approx = fast.eval_dps(add_ar, add_phys, add_elem, add_fire, add_psn);
            assert!(
                (exact - approx).abs() <= 1e-9 * exact.abs().max(1.0),
                "scenario {idx} mismatch: exact={exact}, fast={approx}"
            );
        }
    }

    assert_eq!(holy_shield_smite_dmg_2x(0), Half::from_raw(0));
    assert_eq!(holy_shield_smite_dmg_2x(1), Half::from_raw(9));
    assert_eq!(holy_shield_smite_dmg_2x(8), Half::from_raw(37));
    assert_eq!(holy_shield_smite_dmg_2x(16), Half::from_raw(85));
    assert_eq!(holy_shield_smite_dmg_2x(20), Half::from_raw(117));
    assert_eq!(holy_shield_smite_dmg_2x(22), Half::from_raw(133));
    assert_eq!(holy_shield_smite_dmg_2x(29), Half::from_raw(189));
}

#[test]
fn test_fast_leaf_dps_eval_detailed_fields() {
    let base_melee = MeleeSkillModel {
        action_hits: vec![1, 2, 3, 4, 5],
        action_ed: vec![0, 50, 100, 150, 200],
        action_ar_pct: vec![0, 20, 40, 60, 80],
        aura_hit_dmg: vec![0.0, 40.0, 80.0],
        aura_pulse_dps: vec![0.0, 15.0, 30.0],
        ..Default::default()
    };
    let base_c = BuildConstraints {
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 85,
            ..Default::default()
        },
        target: TargetProfile {
            target_def: 1500,
            target_hp: 12000,
            targets: 3,
            ..Default::default()
        },
        skills: SkillModel::Melee(base_melee.clone()),
        ..Default::default()
    };
    let bow = HandWeapon {
        phys_2x: Half::from_raw(60),
        wsm: 0,
        wclass: WeaponClass::Bow,
        str_pct: 0,
        dex_pct: 100,
        can_zeal: false,
        splash_fire: true,
        splash_fire_2x: Half::from_raw(90),
    };
    let sword = HandWeapon {
        phys_2x: Half::from_raw(80),
        wsm: -10,
        wclass: WeaponClass::OneHandSwing,
        str_pct: 100,
        dex_pct: 0,
        can_zeal: true,
        splash_fire: false,
        splash_fire_2x: Half::from_raw(0),
    };

    // 1. ITD active on trash: cth_pct is 95 while total_ar still reports actual AR.
    let itd_stats = Stats {
        all_skills: 2,
        itd: 1,
        str_bonus: 100,
        dex_bonus: 50,
        ar: 10,
        ias: 40,
        ..Default::default()
    };
    let trash_c = BuildConstraints {
        target: TargetProfile {
            target_type: TargetType::Trash,
            ..base_c.target.clone()
        },
        ..base_c.clone()
    };
    let trash_rc = &trash_c;
    let itd = OffenseProfile::Zeal.compute_dps_detailed(sword, itd_stats, trash_rc);
    assert!(itd.total_ar > 0);
    assert_eq!(itd.cth_pct, 95);
    let (_, exp_ias, exp_disp, exp_last, exp_zeal) =
        OffenseProfile::Zeal.attack_rate_and_frames(sword, itd_stats.ias, 3, 0);
    assert_eq!(
        (
            itd.ias_bp,
            itd.display_frames,
            itd.last_frames,
            itd.used_zeal
        ),
        (exp_ias, exp_disp, exp_last, exp_zeal)
    );
    assert!(itd.used_zeal);

    // 2. Combined pierce + ow + psn + splash_fire + aura_is_fire: raw_dps > eff_dps.
    let bow_stats = Stats {
        all_skills: 1,
        class_skills: 1,
        dex_bonus: 120,
        ar: 200,
        ar_pct: 50,
        ias: 35,
        ow: 25,
        psn_dps_2x: Half::from_raw(30),
        pierce: 66,
        flat_phys_2x: Half::from_raw(10),
        flat_fire_2x: Half::from_raw(20),
        ..Default::default()
    };
    let bow_c = BuildConstraints {
        target: TargetProfile {
            target_type: TargetType::Trash,
            ..base_c.target.clone()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            aura_is_fire: true,
            ..base_melee
        }),
        ..base_c.clone()
    };
    let bow_rc = &bow_c;
    let fast_bow = OffenseProfile::Melee.fast_leaf_dps(bow, bow_stats, bow_rc);
    let bow_d = fast_bow.eval_detailed();
    assert_eq!(
        bow_d.eff_dps,
        fast_bow.eval_dps(0, Half::ZERO, Half::ZERO, Half::ZERO, Half::ZERO)
    );
    assert!(bow_d.raw_dps > bow_d.eff_dps);
    assert!(bow_d.total_ar > 0);
    assert!((5..=95).contains(&bow_d.cth_pct));
    assert!(!bow_d.used_zeal);

    // 3. Negative base inputs clamp cleanly to non-negative outputs.
    let neg_weapon = HandWeapon {
        phys_2x: Half::from_raw(0),
        ..sword
    };
    let neg_stats = Stats {
        ar: -50,
        flat_phys_2x: Half::from_raw(-10),
        flat_fire_2x: Half::from_raw(-8),
        flat_elem_2x: Half::from_raw(-6),
        psn_dps_2x: Half::from_raw(-20),
        ..Default::default()
    };
    let base_rc = &base_c;
    let neg = OffenseProfile::Melee.compute_dps_detailed(neg_weapon, neg_stats, base_rc);
    assert!(neg.eff_dps >= 0.0 && neg.raw_dps >= 0.0);
    assert!(neg.total_ar >= 0);
    assert!((5..=95).contains(&neg.cth_pct));
}

#[test]
fn test_stats_combine_and_itemspec_roundtrip() {
    let a = Stats {
        all_skills: 2,
        fr: 30,
        ctc_static_pct: 5,
        ctc_venom_dps_2x: Half::from_raw(30),
        belt_slots: 12,
        ..Default::default()
    };
    let b = Stats {
        all_skills: 1,
        fr: 15,
        ctc_static_pct: 10,
        ctc_venom_dps_2x: Half::from_raw(50),
        belt_slots: 4,
        ..Default::default()
    };

    // add sums additive stats and takes .max() on ctc_venom_dps_2x in both orders.
    let added = a.add(b);
    assert_eq!(added.all_skills, 3);
    assert_eq!(added.fr, 45);
    assert_eq!(added.ctc_static_pct, 15);
    assert_eq!(added.ctc_venom_dps_2x, Half::from_raw(50));
    assert_eq!(added.belt_slots, 16);
    assert_eq!(b.add(a), added);

    // max_each takes per-field max across additive and max fields.
    let maxed = a.max_each(b);
    assert_eq!(maxed.all_skills, 2);
    assert_eq!(maxed.fr, 30);
    assert_eq!(maxed.ctc_static_pct, 10);
    assert_eq!(maxed.ctc_venom_dps_2x, Half::from_raw(50));
    assert_eq!(maxed.belt_slots, 12);

    // dominates requires >= across every stat field (first, middle ctc_venom_dps_2x, and last).
    assert!(added.dominates(a));
    assert!(added.dominates(b));
    assert!(a.dominates(a));
    assert!(!a.dominates(b));
    assert!(
        !Stats {
            all_skills: added.all_skills - 1,
            ..added
        }
        .dominates(added)
    );
    assert!(
        !Stats {
            ctc_venom_dps_2x: added.ctc_venom_dps_2x - Half::from_raw(1),
            ..added
        }
        .dominates(added)
    );
    assert!(
        !Stats {
            belt_slots: added.belt_slots - 1,
            ..added
        }
        .dominates(added)
    );

    // ItemSpec::from_stats -> ItemSpec::stats round-trips all stats and sets reqs/defaults.
    let item = ItemSpec::from_stats(
        "Test Item".to_string(),
        Slot::Armor,
        "Stash".to_string(),
        added,
        97,
        42,
    );
    assert_eq!(item.name, "Test Item");
    assert_eq!(item.slot, Slot::Armor);
    assert_eq!(item.loc, "Stash");
    assert_eq!(item.req_str, 97);
    assert_eq!(item.req_dex, 42);
    assert_eq!(item.stats(), added);
    assert_eq!(item.set_group, None);
    assert_eq!(item.wsm, 0);
    assert!(!item.can_zeal);
}

#[test]
fn test_constraints_validation_and_enum_parsing() {
    let default_c = BuildConstraints::default();
    default_c.validate().expect("default constraints valid");
    assert_eq!(default_c.character.char_class, CharClass::Sorceress);
    assert_eq!(default_c.offense, OffenseProfile::Caster);
    assert_eq!(default_c.target.target_type, TargetType::Champion);
    assert_eq!(default_c.mode, SearchMode::Power);

    let pal_c = BuildConstraints {
        character: CharacterStats {
            char_class: CharClass::Paladin,
            ..Default::default()
        },
        offense: "Zeal".parse().expect("valid offense"),
        mode: SearchMode::LevelingRes,
        target: TargetProfile {
            target_type: "Boss".parse().expect("valid target"),
            ..Default::default()
        },
        ..Default::default()
    };
    pal_c.validate().expect("valid paladin constraints");
    assert_eq!(pal_c.character.char_class, CharClass::Paladin);
    assert_eq!(pal_c.offense, OffenseProfile::Zeal);
    assert_eq!(pal_c.target.target_type, TargetType::Boss);
    assert_eq!(pal_c.mode, SearchMode::LevelingRes);

    assert!(CharClass::try_from(99).is_err());
    assert!("berserk".parse::<OffenseProfile>().is_err());
    assert!("uber".parse::<TargetType>().is_err());
    assert!("hardcore".parse::<SearchMode>().is_err());

    let sorc_melee = BuildConstraints {
        offense: OffenseProfile::Melee,
        ..default_c
    };
    assert!(sorc_melee.validate().is_err());
}
