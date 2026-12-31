use super::*;
use crate::dps::WeaponClass;
use crate::eval::eval_build_summary;
use crate::stats::{compute_effective_gear_stats, equipped_hand_weapon};
use crate::types::{
    BuildConstraints, CharClass, CharacterStats, ItemSpec, Slot, TargetProfile, TargetType,
};

#[test]
fn ub_prefix_ordering_matches_exact_prefix_comparison() {
    let cutoff = BuildScore {
        primary: 10,
        secondary: 20,
        tertiary: 1,
        tiebreakers: [999, 888, 777, 666, 555, 444, 333, 222],
        locality: 123,
    };

    // Prefix-1: only primary < cutoff.primary prunes.
    assert!(BuildScore::ub_prefix1(9) < cutoff);
    assert!(!(BuildScore::ub_prefix1(10) < cutoff));
    assert!(!(BuildScore::ub_prefix1(11) < cutoff));

    // Prefix-2: (primary, secondary) < (10, 20) prunes; tie does not.
    assert!(BuildScore::ub_prefix2(9, 999) < cutoff);
    assert!(BuildScore::ub_prefix2(10, 19) < cutoff);
    assert!(!(BuildScore::ub_prefix2(10, 20) < cutoff));
    assert!(!(BuildScore::ub_prefix2(10, 21) < cutoff));

    // Prefix-4: (primary, secondary, tertiary, tb0) < (10, 20, 1, 999) prunes; tie does not.
    assert!(BuildScore::ub_prefix4(10, 20, 0, i32::MAX) < cutoff);
    assert!(BuildScore::ub_prefix4(10, 20, 1, 998) < cutoff);
    assert!(!(BuildScore::ub_prefix4(10, 20, 1, 999) < cutoff));
    assert!(!(BuildScore::ub_prefix4(10, 20, 2, 0) < cutoff));
}

#[test]
fn score_upper_bound_dominates_score_for_all_modes() {
    let weapon = ItemSpec {
        slot: Slot::Weapon,
        name: "Test Sword".to_string(),
        loc: "Equipped".to_string(),
        wclass: Some(WeaponClass::OneHandSwing),
        stats: Stats {
            all_skills: 2,
            class_skills: 1,
            fcr: 35,
            fhr: 20,
            ias: 20,
            cb: 25,
            fr: 140,
            lr: 150,
            cr: 120,
            pr: 115,
            max_fr: 5,
            max_lr: 10,
            mf: 50,
            cbf: 1,
            ..Default::default()
        },
        ..ItemSpec::empty(Slot::Weapon)
    };
    let items = [weapon];
    let gear: Vec<&ItemSpec> = items.iter().collect();
    let hw = equipped_hand_weapon(&gear);
    let base_c = BuildConstraints {
        mode: SearchMode::Power,
        offense: OffenseProfile::Caster,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: -100,
        min_lr: -100,
        min_cr: -100,
        min_pr: -100,
        max_charm_slots: 0,
        character: CharacterStats {
            char_class: CharClass::Paladin, // Paladin
            base_hell_res: -100,
            ..CharacterStats::default()
        },
        target: TargetProfile::default(),
        ..BuildConstraints::default()
    };

    let profiles = [
        OffenseProfile::Caster,
        OffenseProfile::Zeal,
        OffenseProfile::Smite,
    ];
    let modes = [
        SearchMode::Power,
        SearchMode::Mf,
        SearchMode::MfSpeed,
        SearchMode::MaxRes,
        SearchMode::Speed,
        SearchMode::Lk,
        SearchMode::Leveling,
        SearchMode::LevelingRes,
        SearchMode::Survival,
    ];
    for prof in profiles {
        let mut c = base_c.clone();
        c.offense = prof;
        let (gear_stats, all_sk_non_wep) = compute_effective_gear_stats(&gear);
        // Mirror SearchState's base_stats (base_hell_res + base_str/base_dex).
        let base_res = c.character.base_hell_res;
        let ub_ch = Stats {
            str_bonus: gear_stats.str_bonus + c.character.base_str,
            dex_bonus: gear_stats.dex_bonus + c.character.base_dex,
            fr: gear_stats.fr + base_res,
            lr: gear_stats.lr + base_res,
            cr: gear_stats.cr + base_res,
            pr: gear_stats.pr + base_res,
            ..gear_stats
        };
        let caps = res_caps(ub_ch, &c);

        for mode in modes {
            let mut cm = c.clone();
            cm.mode = mode;
            let sum = eval_build_summary(gear_stats, all_sk_non_wep, hw, false, &[], &cm);
            let score = mode.score(&sum, &cm);
            let (max_hand_dps, max_hand_phys_dps) = if cm.offense.uses_dps_tables(&cm) {
                let det = cm.offense.compute_dps_detailed(hw, ub_ch, &cm);
                (OffenseProfile::dps_score(det.eff_dps), det.phys_dps)
            } else {
                (0, 0.0)
            };
            for hand_opt in [Some(hw), None] {
                let ub = mode.score_upper_bound(
                    ub_ch,
                    hand_opt,
                    (max_hand_dps, max_hand_phys_dps),
                    caps,
                    cm.character.respec_stat_budget.max(0),
                    None,
                    &cm,
                );
                assert!(
                    score <= ub,
                    "unsound UB for profile={prof} mode={mode:?} hand={hand_opt:?}: score={score:?} > ub={ub:?}"
                );
            }
        }
    }
}

#[test]
fn min_charm_main_needed_matches_each_mode() {
    let c = BuildConstraints {
        mode: SearchMode::Power,
        offense: OffenseProfile::Caster,
        character: CharacterStats {
            char_class: CharClass::Paladin, // Paladin
            base_hell_res: 0,
            ..CharacterStats::default()
        },
        ..BuildConstraints::default()
    };
    let with_mode = |mode: SearchMode| BuildConstraints { mode, ..c.clone() };
    let leaf = Stats {
        all_skills: 3,
        class_skills: 2,
        mf: 120,
        fcr: 75,
        frw: 40,
        fr: 80,
        lr: 70,
        cr: 60,
        pr: 50,
        max_fr: 5,
        ..Stats::default()
    };
    let ch = Stats {
        all_skills: 4,
        ..Stats::default()
    };

    // Power (non-caster-dps): cur_sk = 3 + 2 = 5
    assert_eq!(
        SearchMode::Power.min_charm_main_needed(leaf, ch, 8, 0, &with_mode(SearchMode::Power)),
        3
    );
    assert_eq!(
        SearchMode::Power.min_charm_main_needed(leaf, ch, 4, 0, &with_mode(SearchMode::Power)),
        0
    );
    // Mf: leaf.mf = 120
    assert_eq!(
        SearchMode::Mf.min_charm_main_needed(leaf, ch, 155, 0, &with_mode(SearchMode::Mf)),
        35
    );
    // MfSpeed: negative leaf.mf must still return 0 when needed_emf <= 0
    let mut c_mfs = with_mode(SearchMode::MfSpeed);
    c_mfs.skills = crate::types::SkillModel::Caster(crate::types::CasterSkillModel {
        spell_dmg: vec![10_000.0; 15],
        ..Default::default()
    });
    let neg_mf_leaf = Stats { mf: -20, ..leaf };
    assert_eq!(
        SearchMode::MfSpeed.min_charm_main_needed(neg_mf_leaf, ch, 5_000, 0, &c_mfs),
        0
    );
    assert!(
        SearchMode::MfSpeed.min_charm_main_needed(leaf, ch, 32_000, 0, &c_mfs) > 0,
        "high cutoff should require positive charm MF"
    );
    // Speed: Paladin fcr=75 -> fcr_bp=75, frw=40 (effective_frw(40) = 31).
    let c_speed = with_mode(SearchMode::Speed);
    let e55 = effective_frw(55);
    assert_eq!(
        SearchMode::Speed.min_charm_main_needed(leaf, ch, 48, 150, &c_speed),
        0
    );
    assert_eq!(
        SearchMode::Speed.min_charm_main_needed(leaf, ch, 75, e55, &c_speed),
        (min_frw_for_effective_frw(e55) - 40).max(0)
    );
    assert_eq!(
        SearchMode::Speed.min_charm_main_needed(leaf, ch, 75, 150, &c_speed),
        i32::MAX
    );
    assert_eq!(
        SearchMode::Speed.min_charm_main_needed(leaf, ch, 125, 0, &c_speed),
        i32::MAX
    );
    // MaxRes: caps = (80, 75, 75, 75), cur_sum = 80 + 70 + 60 + 50 = 260
    assert_eq!(
        SearchMode::MaxRes.min_charm_main_needed(leaf, ch, 285, 0, &with_mode(SearchMode::MaxRes)),
        25
    );
    // LevelingRes: base caps = (75, 75, 75, 75), cur_sum = 75 + 70 + 60 + 50 = 255
    assert_eq!(
        SearchMode::LevelingRes.min_charm_main_needed(
            leaf,
            ch,
            285,
            0,
            &with_mode(SearchMode::LevelingRes)
        ),
        30
    );
    // Leveling: always 0
    assert_eq!(
        SearchMode::Leveling.min_charm_main_needed(
            leaf,
            ch,
            999,
            0,
            &with_mode(SearchMode::Leveling)
        ),
        0
    );
}

#[test]
fn effective_frw_and_min_frw_inverse_are_exact_and_monotone() {
    assert_eq!(effective_frw(-10), 0);
    assert_eq!(effective_frw(0), 0);
    assert_eq!(effective_frw(163), 78);
    assert_eq!(effective_frw(166), 78);
    assert_eq!(effective_frw(178), 81);

    let mut prev = 0;
    for frw in 0..=500 {
        let e = effective_frw(frw);
        assert!(e >= prev, "effective_frw must be monotone at frw={frw}");
        prev = e;
    }

    for target_efrw in 0..=149 {
        let min_frw = min_frw_for_effective_frw(target_efrw);
        assert!(min_frw < i32::MAX, "efrw {target_efrw} should be reachable");
        assert!(
            effective_frw(min_frw) >= target_efrw,
            "min_frw={min_frw} did not reach efrw {target_efrw}"
        );
        if min_frw > 0 {
            assert!(
                effective_frw(min_frw - 1) < target_efrw,
                "min_frw={min_frw} is not minimal for efrw {target_efrw}"
            );
        }
    }
    assert_eq!(min_frw_for_effective_frw(150), i32::MAX);
}

#[test]
fn merc_survival_score_models_slow_caps_regen_clr_and_realistic_rankings() {
    let mk_c = |tt: TargetType, targets: i32| BuildConstraints {
        mode: SearchMode::Survival,
        offense: OffenseProfile::Jab,
        character: CharacterStats {
            char_class: CharClass::Act2Merc,
            char_level: 90,
            base_life: 1967,
            ..CharacterStats::default()
        },
        target: TargetProfile {
            targets,
            target_type: tt,
            target_ar: 7020,
            target_lvl: 92,
            ..TargetProfile::default()
        },
        ..BuildConstraints::default()
    };
    let base_inp = MercSurvivalInputs {
        life_bo: 1967,
        defense: 2500,
        pdr_pct: 0,
        clr_pct: 0,
        dr_flat: 0,
        mdr: 0,
        res: [75, 75, 75, 75],
        leech_hps: 0.0,
        regen_hps: 0.0,
        fhr_frames: 15,
        slow_target_pct: 0,
        aura_slow_pct: 0,
        ..MercSurvivalInputs::default()
    };

    // Boss & Champion cap Slows Target at 50%.
    for tt in [TargetType::Boss, TargetType::Champion] {
        let c = mk_c(tt, 1);
        let s50 = merc_survival_score(
            MercSurvivalInputs {
                slow_target_pct: 50,
                ..base_inp
            },
            &c,
            false,
        );
        let s75 = merc_survival_score(
            MercSurvivalInputs {
                slow_target_pct: 75,
                ..base_inp
            },
            &c,
            false,
        );
        let s100 = merc_survival_score(
            MercSurvivalInputs {
                slow_target_pct: 100,
                ..base_inp
            },
            &c,
            false,
        );
        assert!(s50 > merc_survival_score(base_inp, &c, false));
        assert_eq!(s50, s75);
        assert_eq!(s75, s100);
    }

    // Trash scales up to 85% total attack-rate slow floor, diluted across 5 targets.
    let c_trash1 = mk_c(TargetType::Trash, 1);
    let t50 = merc_survival_score(
        MercSurvivalInputs {
            slow_target_pct: 50,
            ..base_inp
        },
        &c_trash1,
        false,
    );
    let t75 = merc_survival_score(
        MercSurvivalInputs {
            slow_target_pct: 75,
            ..base_inp
        },
        &c_trash1,
        false,
    );
    let t90 = merc_survival_score(
        MercSurvivalInputs {
            slow_target_pct: 90,
            ..base_inp
        },
        &c_trash1,
        false,
    );
    assert!(t75 > t50 && t90 > t75);
    let t90_5 = merc_survival_score(
        MercSurvivalInputs {
            slow_target_pct: 90,
            ..base_inp
        },
        &mk_c(TargetType::Trash, 5),
        false,
    );
    assert!(t90_5 < t90);

    // Stacking Holy Freeze (53%) + Slows Target on a Boss hits the 85% floor at 32% gear slow.
    let c_boss = mk_c(TargetType::Boss, 1);
    let hf0 = merc_survival_score(
        MercSurvivalInputs {
            aura_slow_pct: 53,
            ..base_inp
        },
        &c_boss,
        false,
    );
    let hf20 = merc_survival_score(
        MercSurvivalInputs {
            slow_target_pct: 20,
            aura_slow_pct: 53,
            ..base_inp
        },
        &c_boss,
        false,
    );
    let hf32 = merc_survival_score(
        MercSurvivalInputs {
            slow_target_pct: 32,
            aura_slow_pct: 53,
            ..base_inp
        },
        &c_boss,
        false,
    );
    let hf75 = merc_survival_score(
        MercSurvivalInputs {
            slow_target_pct: 75,
            aura_slow_pct: 53,
            ..base_inp
        },
        &c_boss,
        false,
    );
    assert!(hf20 > hf0 && hf32 > hf20 && hf32 == hf75);

    // Prayer + Cure + Insight regen (8 -> 16 -> 24 HP/s) strictly increases score.
    let c_pack = mk_c(TargetType::Champion, 5);
    let r8 = merc_survival_score(
        MercSurvivalInputs {
            regen_hps: 8.0,
            ..base_inp
        },
        &c_pack,
        false,
    );
    let r16 = merc_survival_score(
        MercSurvivalInputs {
            regen_hps: 16.0,
            ..base_inp
        },
        &c_pack,
        false,
    );
    let r24 = merc_survival_score(
        MercSurvivalInputs {
            regen_hps: 24.0,
            ..base_inp
        },
        &c_pack,
        false,
    );
    assert!(r16 > r8 && r24 > r16);

    // Realistic Hell Champion x5 rankings: Eth Vamp Gaze + Treachery (Fade 79% CLR) and
    // Andy's (Ral) + Fortitude (Chilling Armor high Def + 310 HP/s leech) must both decisively
    // beat meme 4x Ber Dusk Shroud + Kira's (32% PDR, 0% CLR, 108 HP/s leech).
    let gaze_treach = merc_survival_score(
        MercSurvivalInputs {
            defense: 2600,
            pdr_pct: 32,
            clr_pct: 79,
            mdr: 12,
            leech_hps: 157.0,
            fhr_frames: 11,
            ..base_inp
        },
        &c_pack,
        false,
    );
    let andy_fort = merc_survival_score(
        MercSurvivalInputs {
            life_bo: 2102,
            defense: 6200,
            pdr_pct: 0,
            clr_pct: 0,
            leech_hps: 310.0,
            fhr_frames: 15,
            ..base_inp
        },
        &c_pack,
        false,
    );
    let four_ber_kiras = merc_survival_score(
        MercSurvivalInputs {
            defense: 2100,
            pdr_pct: 32,
            clr_pct: 0,
            leech_hps: 108.0,
            fhr_frames: 11,
            ..base_inp
        },
        &c_pack,
        false,
    );
    assert!(
        gaze_treach > four_ber_kiras,
        "Eth Vamp Gaze + Treachery ({gaze_treach}) must beat 4x Ber + Kira's ({four_ber_kiras})"
    );
    assert!(
        andy_fort > four_ber_kiras,
        "Andy's + Fortitude ({andy_fort}) must beat 4x Ber + Kira's ({four_ber_kiras})"
    );
}

#[test]
fn score_upper_bound_dominates_score_for_act2_merc_jab_all_modes() {
    use crate::types::{Half, MeleeSkillModel, SkillModel, merc_aura};

    let weapon = ItemSpec {
        slot: Slot::Weapon2h,
        name: "Insight Thresher".to_string(),
        loc: "Equipped".to_string(),
        is_empty: false,
        wsm: -10,
        wclass: Some(WeaponClass::TwoHandThrust),
        wep_phys_2x: Half::from_whole(300),
        wep_str_pct: 100,
        stats: Stats {
            all_skills: 1,
            ias: 45,
            fhr: 42,
            cb: 35,
            life_leech: 10,
            pdr_pct: 15,
            cbf: 1,
            slow_target_pct: 75,
            ctc_decrep_pct: 33,
            aura_mask: merc_aura::MEDITATION | merc_aura::CLEANSING,
            fr: 60,
            lr: 60,
            cr: 90,
            pr: 60,
            ..Default::default()
        },
        ..ItemSpec::empty(Slot::Weapon2h)
    };
    let items = [weapon];
    let gear: Vec<&ItemSpec> = items.iter().collect();
    let hw = equipped_hand_weapon(&gear);
    let base_c = BuildConstraints {
        mode: SearchMode::Survival,
        offense: OffenseProfile::Jab,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: -100,
        min_lr: -100,
        min_cr: -100,
        min_pr: -100,
        max_charm_slots: 0,
        character: CharacterStats {
            char_class: CharClass::Act2Merc,
            char_level: 89,
            base_life: 1990,
            base_str: 197,
            base_dex: 160,
            base_ar: 1700,
            base_defense: 1419,
            base_hell_res: 56,
            ..CharacterStats::default()
        },
        target: TargetProfile {
            targets: 1,
            target_type: TargetType::Boss,
            target_def: 2800,
            target_lvl: 99,
            target_hp: 493_701,
            leech_eff_pct: 7,
            target_phys_res: 50,
            target_block_pct: 55,
            boss_dmg_mult_pct: 25,
            ..TargetProfile::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_ed: vec![50, 53, 56],
            action_hits: vec![2, 2, 2],
            action_ar_pct: vec![200, 209, 218],
            has_aura: true,
            aura_slow_pct: vec![53, 53, 54],
            aura_heal_hps: vec![8.0, 8.5, 9.5],
            ..MeleeSkillModel::default()
        }),
        ..BuildConstraints::default()
    };

    let (gear_stats, all_sk_non_wep) = compute_effective_gear_stats(&gear);
    let base_res = base_c.character.base_hell_res;
    let ub_ch = Stats {
        str_bonus: gear_stats.str_bonus + base_c.character.base_str,
        dex_bonus: gear_stats.dex_bonus + base_c.character.base_dex,
        fr: gear_stats.fr + base_res,
        lr: gear_stats.lr + base_res,
        cr: gear_stats.cr + base_res,
        pr: gear_stats.pr + base_res,
        ..gear_stats
    };
    let caps = res_caps(ub_ch, &base_c);

    for mode in [
        SearchMode::Power,
        SearchMode::MfSpeed,
        SearchMode::Survival,
        SearchMode::Lk,
        SearchMode::Leveling,
        SearchMode::LevelingRes,
    ] {
        let mut cm = base_c.clone();
        cm.mode = mode;
        let sum = eval_build_summary(gear_stats, all_sk_non_wep, hw, false, &[], &cm);
        let score = mode.score(&sum, &cm);
        let det = cm.offense.compute_dps_detailed(hw, ub_ch, &cm);
        let max_hand = (OffenseProfile::dps_score(det.eff_dps), det.phys_dps);
        for hand_opt in [Some(hw), None] {
            let ub = mode.score_upper_bound(ub_ch, hand_opt, max_hand, caps, 0, None, &cm);
            assert!(
                score <= ub,
                "unsound Act2Merc UB for mode={mode:?} hand={hand_opt:?}: score={score:?} > ub={ub:?}"
            );
        }
    }
}

#[test]
fn act5_merc_survival_models_decrep_sanctuary_cleansing_fade_and_sound_ub() {
    use crate::types::{Half, MeleeSkillModel, SkillModel, merc_aura};

    let c_champ = BuildConstraints {
        mode: SearchMode::Survival,
        offense: OffenseProfile::Frenzy,
        character: CharacterStats {
            char_class: CharClass::Act5FrenzyMerc,
            char_level: 90,
            base_life: 2130,
            base_str: 218,
            base_dex: 141,
            base_ar: 1970,
            base_defense: 1682,
            base_hell_res: 60,
            ..CharacterStats::default()
        },
        target: TargetProfile {
            targets: 5,
            target_type: TargetType::Champion,
            target_def: 2200,
            target_lvl: 92,
            leech_eff_pct: 17,
            ..TargetProfile::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_ed: vec![250, 255, 260],
            action_hits: vec![2, 2, 2],
            action_ar_pct: vec![200, 207, 214],
            action_ias: vec![39, 40, 40],
            iron_skin_base_lvl: 14,
            taunt_base_lvl: 19,
            ..MeleeSkillModel::default()
        }),
        ..BuildConstraints::default()
    };

    let base = MercSurvivalInputs {
        life_bo: 2130,
        defense: 3000,
        pdr_pct: 15,
        clr_pct: 79,
        res: [75, 75, 75, 75],
        leech_hps: 120.0,
        fhr_frames: 7,
        ..MercSurvivalInputs::default()
    };

    let fade_only = merc_survival_score(base, &c_champ, false);
    let cure_fade = merc_survival_score(
        MercSurvivalInputs {
            cleansing_lvl: 1,
            ..base
        },
        &c_champ,
        false,
    );
    let plague_fade = merc_survival_score(
        MercSurvivalInputs {
            cleansing_lvl: 15,
            ..base
        },
        &c_champ,
        false,
    );
    assert!(
        plague_fade > cure_fade && cure_fade > fade_only,
        "expected Plague+Fade ({plague_fade}) > Cure+Fade ({cure_fade}) > Fade ({fade_only})"
    );

    let with_decrep = merc_survival_score(
        MercSurvivalInputs {
            ctc_decrep_pct: 20,
            ..base
        },
        &c_champ,
        false,
    );
    assert!(with_decrep > fade_only, "Decrepify must boost survival");

    // Competing CtC curses (e.g. Amp Damage overwriting Decrepify) must discount Decrepify uptime,
    // strictly ordered by overwrite rate, and have no effect when Decrepify is absent.
    let with_decrep_amp2 = merc_survival_score(
        MercSurvivalInputs {
            ctc_decrep_pct: 20,
            ctc_curse_overwrite_penalty: -2,
            ..base
        },
        &c_champ,
        false,
    );
    let with_decrep_amp16 = merc_survival_score(
        MercSurvivalInputs {
            ctc_decrep_pct: 20,
            ctc_curse_overwrite_penalty: -16,
            ..base
        },
        &c_champ,
        false,
    );
    let no_decrep_amp16 = merc_survival_score(
        MercSurvivalInputs {
            ctc_decrep_pct: 0,
            ctc_curse_overwrite_penalty: -16,
            ..base
        },
        &c_champ,
        false,
    );
    assert!(
        with_decrep > with_decrep_amp2
            && with_decrep_amp2 > with_decrep_amp16
            && with_decrep_amp16 > fade_only,
        "expected clean Decrep ({with_decrep}) > 2% overwrite ({with_decrep_amp2}) > 16% overwrite ({with_decrep_amp16}) > no Decrep ({fade_only})"
    );
    assert_eq!(
        no_decrep_amp16, fade_only,
        "curse overwrite penalty must be a no-op when ctc_decrep_pct == 0"
    );

    let with_sanc = merc_survival_score(
        MercSurvivalInputs {
            has_sanctuary: true,
            ..base
        },
        &c_champ,
        false,
    );
    assert!(with_sanc > fade_only, "Sanctuary must boost pack survival");

    // Verify sound UB for Act5FrenzyMerc across all search modes.
    let weapon = ItemSpec {
        slot: Slot::Weapon,
        name: "Lawbringer PB".to_string(),
        is_empty: false,
        wsm: -30,
        wclass: Some(WeaponClass::OneHandSwing),
        wep_phys_2x: Half::from_whole(70),
        wep_str_pct: 100,
        stats: Stats {
            all_skills: 2,
            class_skills: 2,
            ias: 45,
            fhr: 30,
            life_leech: 11,
            pdr_pct: 15,
            clr_pct: 79,
            cleansing_lvl: 15,
            item_fanat_lvl: 1,
            ctc_decrep_pct: 20,
            ctc_curse_overwrite_penalty: -4,
            aura_mask: merc_aura::SANCTUARY | merc_aura::CLEANSING | merc_aura::FANATICISM,
            fr: 60,
            lr: 60,
            cr: 90,
            pr: 60,
            ..Default::default()
        },
        ..ItemSpec::empty(Slot::Weapon)
    };
    let items = [weapon];
    let gear: Vec<&ItemSpec> = items.iter().collect();
    let hw = equipped_hand_weapon(&gear);
    let (gear_stats, all_sk_non_wep) = compute_effective_gear_stats(&gear);
    let base_res = c_champ.character.base_hell_res;
    let ub_ch = Stats {
        str_bonus: gear_stats.str_bonus + c_champ.character.base_str,
        dex_bonus: gear_stats.dex_bonus + c_champ.character.base_dex,
        fr: gear_stats.fr + base_res,
        lr: gear_stats.lr + base_res,
        cr: gear_stats.cr + base_res,
        pr: gear_stats.pr + base_res,
        ..gear_stats
    };
    let caps = res_caps(ub_ch, &c_champ);
    for mode in [
        SearchMode::Power,
        SearchMode::Survival,
        SearchMode::Leveling,
        SearchMode::LevelingRes,
    ] {
        let mut cm = c_champ.clone();
        cm.mode = mode;
        let sum = eval_build_summary(gear_stats, all_sk_non_wep, hw, false, &[], &cm);
        let score = mode.score(&sum, &cm);
        let det = cm.offense.compute_dps_detailed(hw, ub_ch, &cm);
        let max_hand = (OffenseProfile::dps_score(det.eff_dps), det.phys_dps);
        for hand_opt in [Some(hw), None] {
            let ub = mode.score_upper_bound(ub_ch, hand_opt, max_hand, caps, 0, None, &cm);
            assert!(
                score <= ub,
                "unsound Act5FrenzyMerc UB for mode={mode:?} hand={hand_opt:?}: score={score:?} > ub={ub:?}"
            );
        }
    }
}

#[test]
fn merc_survival_overcap_hazard_and_true_chilled_eias() {
    let c_a5 = BuildConstraints {
        mode: SearchMode::Survival,
        offense: OffenseProfile::Frenzy,
        character: CharacterStats {
            char_class: CharClass::Act5FrenzyMerc,
            char_level: 90,
            base_hell_res: 58,
            ..CharacterStats::default()
        },
        target: TargetProfile {
            target_lvl: 92,
            target_ar: 7_020,
            targets: 5,
            target_type: TargetType::Champion,
            ..TargetProfile::default()
        },
        ..BuildConstraints::default()
    };

    // Overcapped Treachery + Vamp Gaze (118@ raw, 75 cap, 32% PDR, 79% CLR) must outrank
    // Guardian Angel + Arreat's (90@ cap, 88-103@ raw, 0% PDR, 0% CLR) on Lawbringer Frenzy.
    let gaze_treach = merc_survival_score(
        MercSurvivalInputs {
            life_bo: 2130,
            defense: 6870,
            pdr_pct: 32,
            clr_pct: 79,
            res: [75, 75, 75, 75],
            res_raw: Some([118, 118, 118, 118]),
            leech_hps: 350.0,
            fhr_frames: 6,
            ctc_decrep_pct: 10,
            has_sanctuary: true,
            ..MercSurvivalInputs::default()
        },
        &c_a5,
        false,
    );
    let ga_arreat_bc = merc_survival_score(
        MercSurvivalInputs {
            life_bo: 2145,
            defense: 7719,
            pdr_pct: 0,
            clr_pct: 0,
            res: [90, 88, 90, 88],
            res_raw: Some([103, 88, 103, 88]),
            leech_hps: 131.0,
            fhr_frames: 6,
            ctc_decrep_pct: 10,
            has_sanctuary: true,
            ..MercSurvivalInputs::default()
        },
        &c_a5,
        false,
    );
    let ga_arreat_grief = merc_survival_score(
        MercSurvivalInputs {
            life_bo: 2130,
            defense: 7719,
            pdr_pct: 0,
            clr_pct: 0,
            res: [88, 88, 88, 88],
            res_raw: Some([88, 88, 88, 88]),
            leech_hps: 176.0,
            fhr_frames: 6,
            ctc_decrep_pct: 10,
            has_sanctuary: true,
            ..MercSurvivalInputs::default()
        },
        &c_a5,
        false,
    );
    assert!(
        gaze_treach > ga_arreat_bc && gaze_treach > ga_arreat_grief,
        "expected VGaze+Treach ({gaze_treach}) > GA+BloodC ({ga_arreat_bc}) and GA+Grief ({ga_arreat_grief})"
    );

    // Overcap monotonicity & negative-res Default fallback safety.
    let no_overcap = merc_survival_score(
        MercSurvivalInputs {
            life_bo: 2000,
            defense: 3000,
            res: [75, 75, 75, 75],
            res_raw: Some([75, 75, 75, 75]),
            fhr_frames: 8,
            ..MercSurvivalInputs::default()
        },
        &c_a5,
        false,
    );
    let with_overcap = merc_survival_score(
        MercSurvivalInputs {
            life_bo: 2000,
            defense: 3000,
            res: [75, 75, 75, 75],
            res_raw: Some([130, 130, 130, 130]),
            fhr_frames: 8,
            ..MercSurvivalInputs::default()
        },
        &c_a5,
        false,
    );
    assert!(
        with_overcap > no_overcap,
        "overcap resists must improve survival under Conviction/LR ({with_overcap} vs {no_overcap})"
    );

    let neg_default = merc_survival_score(
        MercSurvivalInputs {
            life_bo: 2000,
            defense: 3000,
            res: [-50, -50, -50, -50],
            res_raw: None,
            fhr_frames: 8,
            ..MercSurvivalInputs::default()
        },
        &c_a5,
        false,
    );
    let neg_explicit = merc_survival_score(
        MercSurvivalInputs {
            life_bo: 2000,
            defense: 3000,
            res: [-50, -50, -50, -50],
            res_raw: Some([-50, -50, -50, -50]),
            fhr_frames: 8,
            ..MercSurvivalInputs::default()
        },
        &c_a5,
        false,
    );
    assert_eq!(neg_default, neg_explicit);

    // True chilled EIAS: dual-PB Frenzy + Treachery (high excess EIAS) loses < 3.5% vs ~14% on low-EIAS.
    let pb = HandWeapon {
        wclass: WeaponClass::OneHandSwing,
        wsm: -30,
        ..HandWeapon::default()
    };
    let (r_pb, _, _, _, _) = OffenseProfile::Frenzy.attack_rate_and_frames(pb, 76, 2, 40);
    let r_pb_eff = OffenseProfile::Frenzy.effective_rate_with_chill(pb, 76, 2, 40, false, r_pb);
    let pb_loss = 1.0 - r_pb_eff / r_pb;
    assert!(
        pb_loss > 0.01 && pb_loss < 0.035,
        "high-EIAS Frenzy PB chill loss should be ~2.7%, got {:.2}%",
        pb_loss * 100.0
    );

    let slow_wep = HandWeapon {
        wclass: WeaponClass::TwoHandThrust,
        wsm: -10,
        ..HandWeapon::default()
    };
    let (r_jab, _, _, _, _) = OffenseProfile::Jab.attack_rate_and_frames(slow_wep, 0, 2, 0);
    let r_jab_eff = OffenseProfile::Jab.effective_rate_with_chill(slow_wep, 0, 2, 0, false, r_jab);
    let jab_loss = 1.0 - r_jab_eff / r_jab;
    assert!(
        jab_loss > 0.12 && jab_loss < 0.16,
        "low-EIAS Jab chill loss should be ~13.8%, got {:.2}%",
        jab_loss * 100.0
    );

    // Monotonicity of chilled effective rate in IAS, skill_eias, and CBF.
    let mut prev = 0.0_f64;
    for ias in [0, 10, 20, 35, 50, 75, 100, 150] {
        let (r, _, _, _, _) = OffenseProfile::Frenzy.attack_rate_and_frames(pb, ias, 2, 40);
        let eff = OffenseProfile::Frenzy.effective_rate_with_chill(pb, ias, 2, 40, false, r);
        assert!(eff >= prev, "chilled rate must be monotone in IAS");
        assert!(eff <= r, "unchilled/CBF rate must upper-bound chilled rate");
        prev = eff;
    }
}

#[test]
fn power_mode_respects_lowered_min_pr_and_ignore_pr() {
    let base_c = BuildConstraints {
        mode: SearchMode::Power,
        offense: OffenseProfile::Caster,
        min_pr: 0,
        ignore_pr: false,
        character: CharacterStats {
            char_class: CharClass::Sorceress,
            base_hell_res: -100,
            ..CharacterStats::default()
        },
        ..BuildConstraints::default()
    };
    let hw = HandWeapon::default();
    let high_life_low_pr = eval_build_summary(
        Stats {
            all_skills: 10,
            life: 400,
            pr: 120,
            ..Stats::default()
        },
        10,
        hw,
        false,
        &[],
        &base_c,
    );
    let low_life_capped_pr = eval_build_summary(
        Stats {
            all_skills: 10,
            life: 200,
            pr: 175,
            ..Stats::default()
        },
        10,
        hw,
        false,
        &[],
        &base_c,
    );

    // With min_pr = 0 (< 75), Power mode must not force 75% PR or rank PR above life_bo.
    let s_life = SearchMode::Power.score(&high_life_low_pr, &base_c);
    let s_pr = SearchMode::Power.score(&low_life_capped_pr, &base_c);
    assert_eq!(s_life.tertiary, 0);
    assert_eq!(s_pr.tertiary, 0);
    assert!(
        s_life > s_pr,
        "expected higher life to beat capped PR when min_pr=0: {s_life:?} vs {s_pr:?}"
    );

    // With ignore_pr = true, PR is excluded from tiebreakers as well.
    let mut c_ignore = base_c.clone();
    c_ignore.min_pr = 75;
    c_ignore.ignore_pr = true;
    let same_life_low_pr = eval_build_summary(
        Stats {
            all_skills: 10,
            life: 200,
            pr: 110,
            ..Stats::default()
        },
        10,
        hw,
        false,
        &[],
        &c_ignore,
    );
    assert_eq!(
        SearchMode::Power.score(&same_life_low_pr, &c_ignore),
        SearchMode::Power.score(&low_life_capped_pr, &c_ignore),
    );

    // With min_pr = 75 and ignore_pr = false, capped PR still wins over uncapped PR,
    // but extra +Max PR above 75% (e.g. Gul rune 80% PR) must NOT beat higher life_bo.
    let mut c_full_pr = base_c;
    c_full_pr.min_pr = 75;
    assert!(
        SearchMode::Power.score(&low_life_capped_pr, &c_full_pr)
            > SearchMode::Power.score(&high_life_low_pr, &c_full_pr)
    );
    let high_life_capped_pr = eval_build_summary(
        Stats {
            all_skills: 10,
            life: 300,
            pr: 175,
            ..Stats::default()
        },
        10,
        hw,
        false,
        &[],
        &c_full_pr,
    );
    let low_life_overcap_pr = eval_build_summary(
        Stats {
            all_skills: 10,
            life: 200,
            pr: 180,
            max_pr: 5,
            ..Stats::default()
        },
        10,
        hw,
        false,
        &[],
        &c_full_pr,
    );
    assert!(
        SearchMode::Power.score(&high_life_capped_pr, &c_full_pr)
            > SearchMode::Power.score(&low_life_overcap_pr, &c_full_pr),
        "higher life_bo at 75% PR must beat +5% Max PR (80% PR) with lower life"
    );

    // With ignore_pr = true, Mf, Speed, and MaxRes also ignore PR completely.
    for mode in [SearchMode::Mf, SearchMode::Speed, SearchMode::MaxRes] {
        let mut cm = c_ignore.clone();
        cm.mode = mode;
        assert_eq!(
            mode.score(&same_life_low_pr, &cm),
            mode.score(&low_life_capped_pr, &cm),
            "mode {mode:?} should ignore PR when ignore_pr=true"
        );
    }
}

#[test]
fn broad_skills_wins_tiebreaker_over_skill_tab() {
    let base_c = BuildConstraints::default();
    let hw = HandWeapon::empty();
    let tab_only = eval_build_summary(
        Stats {
            all_skills: 10,
            class_skills: 2,
            full_class_skills: 0,
            life: 200,
            defense: 500,
            ..Stats::default()
        },
        10,
        hw,
        false,
        &[],
        &base_c,
    );
    let full_class = eval_build_summary(
        Stats {
            all_skills: 10,
            class_skills: 2,
            full_class_skills: 2,
            life: 200,
            defense: 100,
            ..Stats::default()
        },
        10,
        hw,
        false,
        &[],
        &base_c,
    );
    assert_eq!(tab_only.skills, full_class.skills);
    assert_eq!(tab_only.broad_skills, 10);
    assert_eq!(full_class.broad_skills, 12);
    for mode in [
        SearchMode::Power,
        SearchMode::Mf,
        SearchMode::MfSpeed,
        SearchMode::MaxRes,
        SearchMode::Speed,
        SearchMode::Lk,
        SearchMode::Leveling,
        SearchMode::LevelingRes,
    ] {
        let mut c = base_c.clone();
        c.mode = mode;
        assert!(
            mode.score(&full_class, &c) > mode.score(&tab_only, &c),
            "mode {mode:?} should rank +Class/+All skills ahead of +Skill Tab and gear_defense"
        );
    }
    let full_class_same_def = EvalSummary {
        gear_defense: tab_only.gear_defense,
        defense: tab_only.defense,
        ..full_class
    };
    let mut c_surv = base_c.clone();
    c_surv.mode = SearchMode::Survival;
    assert!(
        SearchMode::Survival.score(&full_class_same_def, &c_surv)
            > SearchMode::Survival.score(&tab_only, &c_surv)
    );
    let mut c_pr = base_c.clone();
    c_pr.mode = SearchMode::Power;
    c_pr.min_pr = 75;
    assert!(
        SearchMode::Power.score(&full_class, &c_pr) > SearchMode::Power.score(&tab_only, &c_pr)
    );

    let mut c_smite = base_c;
    c_smite.mode = SearchMode::Leveling;
    c_smite.offense = OffenseProfile::Smite;
    assert!(
        SearchMode::Leveling.score(&full_class, &c_smite)
            > SearchMode::Leveling.score(&tab_only, &c_smite)
    );
}

#[test]
fn mf_speed_route_model_and_upper_bound() {
    assert_eq!(effective_unique_mf(0), 0);
    assert_eq!(effective_unique_mf(-50), 0);
    assert_eq!(effective_unique_mf(250), 125);
    assert_eq!(effective_unique_mf(367), 148);
    assert_eq!(effective_unique_mf(385), 151);

    let mut c = BuildConstraints {
        mode: SearchMode::MfSpeed,
        ..BuildConstraints::default()
    };
    c.character.char_class = crate::types::CharClass::Sorceress;

    // Trash / Champion / Boss defaults produce sane positive scores and sound upper bounds.
    for tt in [TargetType::Trash, TargetType::Champion, TargetType::Boss] {
        c.target.target_type = tt;
        c.mf_route = None;
        let low = mf_speed_score(200, 12_000.0, 63, 0, 0, &c);
        let hi = mf_speed_score(300, 20_000.0, 105, 45, 0, &c);
        assert!(hi > low, "target {tt:?}: expected hi > low ({hi} vs {low})");
        assert!(mf_speed_score_ub(300, 20_000.0, 105, 45, 0, &c) >= hi);
        assert!(mf_speed_score_ub(300, 20_000.0, 105, 45, 0, &c) >= low);
    }

    // FCR speeds up Teleport travel (105% FCR = 8f beats 63% FCR = 9f).
    c.target.target_type = TargetType::Boss;
    c.mf_route = None;
    let tele_9f = mf_speed_score(250, 20_000.0, 63, 0, 0, &c);
    let tele_8f = mf_speed_score(250, 20_000.0, 105, 0, 0, &c);
    let tele_7f = mf_speed_score(250, 20_000.0, 200, 0, 0, &c);
    assert!(tele_8f > tele_9f);
    assert!(tele_7f > tele_8f);

    // FRW speeds up town/walk travel.
    let frw_0 = mf_speed_score(250, 20_000.0, 105, 0, 0, &c);
    let frw_45 = mf_speed_score(250, 20_000.0, 105, 45, 0, &c);
    assert!(frw_45 > frw_0);

    // Teleport gear flag on non-Sorceress must always be >= walking (even at 0 FCR / high FRW).
    c.character.char_class = crate::types::CharClass::Paladin;
    let no_tele = mf_speed_score(250, 20_000.0, 0, 100, 0, &c);
    let with_tele = mf_speed_score(250, 20_000.0, 0, 100, crate::types::gear_flag::TELEPORT, &c);
    assert!(with_tele >= no_tele);
    assert!(
        mf_speed_score_ub(250, 20_000.0, 0, 100, crate::types::gear_flag::TELEPORT, &c) >= no_tele
    );
    // And with real FCR, Teleport vastly beats walking.
    let tele_125 = mf_speed_score(
        250,
        20_000.0,
        125,
        45,
        crate::types::gear_flag::TELEPORT,
        &c,
    );
    let walk_45 = mf_speed_score(250, 20_000.0, 125, 45, 0, &c);
    assert!(tele_125 > walk_45);

    // Act2Merc never Teleports even if gear carries TELEPORT.
    assert!(!has_teleport(
        crate::types::gear_flag::TELEPORT,
        crate::types::CharClass::Act2Merc
    ));
    c.character.char_class = crate::types::CharClass::Act2Merc;
    assert_eq!(
        mf_speed_score(
            250,
            20_000.0,
            125,
            45,
            crate::types::gear_flag::TELEPORT,
            &c
        ),
        mf_speed_score(250, 20_000.0, 125, 45, 0, &c)
    );

    // Default Trash/Champion routes keep pack-level HP even if single-mob target_hp > 0.
    let ch_def = crate::types::MfSpeedRoute::default_for(TargetType::Champion, 26_400, 1);
    let tr_def = crate::types::MfSpeedRoute::default_for(TargetType::Trash, 8_800, 1);
    let bo_def = crate::types::MfSpeedRoute::default_for(TargetType::Boss, 94_320, 1);
    assert_eq!(ch_def.total_hp, 150_000);
    assert_eq!(tr_def.total_hp, 100_000);
    assert_eq!(bo_def.total_hp, 94_320);
}

#[test]
fn cold_sunder_breaks_immune_with_one_fifth_cm() {
    use crate::types::{CasterSkillModel, SkillModel};
    let c = BuildConstraints {
        offense: OffenseProfile::Caster,
        target: crate::types::TargetProfile {
            target_cold_res: 130,
            ..Default::default()
        },
        skills: SkillModel::Caster(CasterSkillModel {
            blizz_dmg: vec![1000.0],
            cm_base_lvl: 20, // cm_pierce = -115, 1/5 = -23 -> eff_cr = 95 - 23 = 72 -> mult 0.28
            ..Default::default()
        }),
        ..Default::default()
    };
    let no_sunder = Stats::default();
    assert_eq!(
        OffenseProfile::Caster.compute_caster_dps(no_sunder, &c),
        0.0
    );

    let with_sunder = Stats {
        cold_sunder: 1,
        ..Stats::default()
    };
    let dps = OffenseProfile::Caster.compute_caster_dps(with_sunder, &c);
    assert!(dps > 0.0);
    // Exact ratio vs 0% cold res (eff_cr = -100 -> mult = 2.0): 0.28 / 2.0 = 0.14.
    let mut c_zero = c.clone();
    c_zero.target.target_cold_res = 0;
    let dps_zero = OffenseProfile::Caster.compute_caster_dps(with_sunder, &c_zero);
    assert!(
        (dps / dps_zero - 0.14).abs() < 1e-9,
        "got ratio {}",
        dps / dps_zero
    );
}

#[test]
fn cold_immune_pct_harmonic_mix_rewards_sunder_and_cold_pierce() {
    use crate::types::{CasterSkillModel, SkillModel};
    let c = BuildConstraints {
        mode: SearchMode::Power,
        offense: OffenseProfile::Caster,
        target: crate::types::TargetProfile {
            target_cold_res: 33,
            cold_immune_pct: 25,
            ..Default::default()
        },
        skills: SkillModel::Caster(CasterSkillModel {
            blizz_dmg: vec![1000.0, 1200.0],
            cm_base_lvl: 35, // -190% CM: already overcaps 33% CR, leaves sundered CI at 57% CR
            ..Default::default()
        }),
        ..Default::default()
    };

    let no_sunder_0 = Stats::default();
    let no_sunder_1 = Stats {
        all_skills: 1,
        ..Stats::default()
    };
    let sunder = Stats {
        cold_sunder: 1,
        ..Stats::default()
    };
    let sunder_doom = Stats {
        cold_sunder: 1,
        cold_pierce: 50,
        ..Stats::default()
    };

    let d0 = OffenseProfile::Caster.compute_caster_dps(no_sunder_0, &c);
    let d1 = OffenseProfile::Caster.compute_caster_dps(no_sunder_1, &c);
    let ds = OffenseProfile::Caster.compute_caster_dps(sunder, &c);
    let dd = OffenseProfile::Caster.compute_caster_dps(sunder_doom, &c);

    // Without Sunder: exact 75% of non-immune DPS (0.75 * 2.0 = 1.50x), strictly increasing in skills.
    assert!(d0 > 0.0 && d1 > d0);
    // Equipping Cold Sunder adds 0.25 * 0.43 = +0.1075x (+7.17% over 1.50x).
    assert!(
        (ds / d0 - (1.6075 / 1.50)).abs() < 1e-9,
        "expected exact 1.6075/1.50 Sunder ratio, got {}",
        ds / d0
    );
    // Gear -50% Cold Res (Doom) adds 0.25 * 0.50 = +0.125x (1.7325 / 1.6075 = +7.78%).
    assert!(
        (dd / ds - (1.7325 / 1.6075)).abs() < 1e-9,
        "expected exact 1.7325/1.6075 Doom ratio, got {}",
        dd / ds
    );

    // min_charm_main_needed must account for ch.cold_sunder so B&B never over-prunes.
    let ch_with_sunder = Stats {
        cold_sunder: 1,
        ..Stats::default()
    };
    assert_eq!(
        SearchMode::Power.min_charm_main_needed(
            no_sunder_0,
            ch_with_sunder,
            ds.floor() as i32,
            0,
            &c
        ),
        0
    );
}

#[test]
fn lk_physics_order_monotonicity_and_ehp_before_fhr() {
    // Exact D2R order: flat DR before %PDR, %PDR capped at 50%.
    assert!((lk_post_mitigation_dmg(200.0, 20, 50, 0) - 90.0).abs() < 1e-9);
    assert!((lk_post_mitigation_dmg(200.0, 20, 80, 0) - 90.0).abs() < 1e-9);
    // Amp Damage (-100% PDR): net_pdr = 50 - 100 = -50 -> 1.5x after flat DR.
    assert!((lk_post_mitigation_dmg(200.0, 20, 50, 100) - 270.0).abs() < 1e-9);
    assert!((lk_post_mitigation_dmg(10.0, 20, 0, 0) - 0.0).abs() < 1e-9);

    // Exact stun probability cases.
    assert_eq!(lk_stun_prob(40, 100, 1200, 0, 0), 0.0);
    assert_eq!(lk_stun_prob(40, 99, 1200, 0, 0), 0.0);
    assert_eq!(lk_stun_prob(120, 150, 1200, 0, 0), 1.0);
    assert_eq!(lk_stun_prob(100, 100, 1200, 0, 0), 1.0);
    assert!((lk_stun_prob(50, 150, 1200, 0, 0) - 0.5).abs() < 1e-9);
    // Tail probability when flat DR pushes dlo below 0: raw in [50, 150], dr=60, thr=50 -> raw_thr=110 -> 40/100 = 0.40.
    assert!((lk_stun_prob(50, 150, 600, 60, 0) - 0.4).abs() < 1e-9);
    // Monotonicity with flat DR even when dlo <= 0.
    assert!(lk_stun_prob(50, 150, 600, 70, 0) < lk_stun_prob(50, 150, 600, 60, 0));

    let c = BuildConstraints {
        mode: SearchMode::Lk,
        character: CharacterStats {
            char_class: CharClass::Sorceress,
            char_level: 90,
            ..CharacterStats::default()
        },
        ignore_pr: true,
        ..BuildConstraints::default()
    };
    let mk_sum = |life_bo, dr_flat, pdr_pct, defense, block_pct, fhr| {
        let mut s = eval_build_summary(Stats::default(), 0, HandWeapon::empty(), false, &[], &c);
        s.life_bo = life_bo;
        s.dr_flat = dr_flat;
        s.pdr_pct = pdr_pct;
        s.defense = defense;
        s.block_pct = block_pct;
        s.fhr = fhr;
        s.fhr_bp = CharClass::Sorceress.fhr_bp_and_frames(fhr).0;
        s.mana_bo = 500;
        s
    };

    let base = SearchMode::Lk.score(&mk_sum(1500, 0, 0, 1500, 0, 86), &c);
    // Strictly non-decreasing in life_bo, dr_flat, pdr_pct, defense, block_pct.
    assert!(
        SearchMode::Lk
            .score(&mk_sum(1600, 0, 0, 1500, 0, 86), &c)
            .primary
            > base.primary
    );
    assert!(
        SearchMode::Lk
            .score(&mk_sum(1500, 10, 0, 1500, 0, 86), &c)
            .primary
            > base.primary
    );
    assert!(
        SearchMode::Lk
            .score(&mk_sum(1500, 0, 10, 1500, 0, 86), &c)
            .primary
            > base.primary
    );
    assert!(
        SearchMode::Lk
            .score(&mk_sum(1500, 0, 0, 2000, 0, 86), &c)
            .primary
            > base.primary
    );
    assert!(
        SearchMode::Lk
            .score(&mk_sum(1500, 0, 0, 1500, 20, 86), &c)
            .primary
            > base.primary
    );

    // Primary EHP before secondary stun frames: 86% FHR + higher life beats 142% FHR + lower life.
    let s_86_hi_life = SearchMode::Lk.score(&mk_sum(1700, 0, 0, 1500, 0, 86), &c);
    let s_142_lo_life = SearchMode::Lk.score(&mk_sum(1500, 0, 0, 1500, 0, 142), &c);
    assert!(s_86_hi_life > s_142_lo_life);

    // Equal EHP: 142% FHR (6f) beats 86% FHR (7f) on negated expected stun frames.
    let s_142_eq = SearchMode::Lk.score(&mk_sum(1500, 0, 0, 1500, 0, 142), &c);
    let s_86_eq = SearchMode::Lk.score(&mk_sum(1500, 0, 0, 1500, 0, 86), &c);
    assert_eq!(s_142_eq.primary, s_86_eq.primary);
    assert!(s_142_eq.secondary > s_86_eq.secondary);
    assert!(s_142_eq > s_86_eq);

    // Blizz DPS / blizz_skills has zero weight in SearchMode::Lk.
    let mut hi_dps = mk_sum(1500, 0, 0, 1500, 0, 86);
    hi_dps.blizz_skills = 10;
    hi_dps.dps = 50_000.0;
    assert_eq!(SearchMode::Lk.score(&hi_dps, &c), base);

    // Soundness of score_upper_bound across varied stats.
    let s = mk_sum(1500, 7, 15, 1800, 12, 86);
    let exact = SearchMode::Lk.score(&s, &c);
    let ub_stats = Stats {
        life: 1600,
        dr_flat: 14,
        pdr_pct: 25,
        defense: 2500,
        block_pct: 25,
        fhr: 142,
        dex_bonus: 100,
        ..Default::default()
    };
    let ub =
        SearchMode::Lk.score_upper_bound(ub_stats, None, (0, 0.0), (75, 75, 75, 75), 0, None, &c);
    assert!(exact <= ub);
}

#[test]
fn uber_effective_dps_monotone_across_all_axes_and_six_setup_ranking() {
    let mut c = BuildConstraints {
        mode: SearchMode::Leveling,
        offense: OffenseProfile::Smite,
        no_life_tap_override: true,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 89,
            enemy_def_pct: -90,
            ..Default::default()
        },
        target: TargetProfile {
            targets: 1,
            target_type: TargetType::Boss,
            target_hp: 655_000,
            target_ar: 9_704,
            target_lvl: 110,
            target_phys_res: 20,
            ..Default::default()
        },
        skills: crate::types::SkillModel::Melee(crate::types::MeleeSkillModel {
            action_hits: vec![1],
            action_ed: vec![300],
            aura_ed: vec![373],
            aura_ias: vec![35],
            holy_shield_base_lvl: 10,
            ..Default::default()
        }),
        ..Default::default()
    };

    // Edge cases: non-positive DPS or target_hp <= 0 pass through non-negative dps_combat.
    assert_eq!(
        uber_effective_dps(
            0.0,
            5000.0,
            4.16,
            UberDefense {
                ctc_lifetap_pct: 15,
                life_bo: 2500,
                pdr_pct: 15,
                defense: 10000,
                block_pct: 75,
                fr: 75,
                lr: 85,
                cr: 75,
                light_abs: (0, 0),
                fhr_frames: 5
            },
            &c
        ),
        0.0
    );
    let mut c_no_hp = c.clone();
    c_no_hp.target.target_hp = 0;
    assert_eq!(
        uber_effective_dps(
            12000.0,
            5000.0,
            4.16,
            UberDefense {
                ctc_lifetap_pct: 15,
                life_bo: 2500,
                pdr_pct: 15,
                defense: 10000,
                block_pct: 75,
                fr: 75,
                lr: 85,
                cr: 75,
                light_abs: (0, 0),
                fhr_frames: 5
            },
            &c_no_hp
        ),
        12000.0
    );

    // Baseline moderate Uber build.
    let base = uber_effective_dps(
        10_000.0,
        5_000.0,
        3.5,
        UberDefense {
            ctc_lifetap_pct: 5,
            life_bo: 1800,
            pdr_pct: 10,
            defense: 6_000,
            block_pct: 55,
            fr: 50,
            lr: 50,
            cr: 50,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c,
    );
    assert!(base > 0.0 && base < 10_000.0);

    // Monotonicity across all 12 combat/sustain/defensive axes (strictly increasing on interior).
    assert!(
        uber_effective_dps(
            12_000.0,
            5_000.0,
            3.5,
            UberDefense {
                ctc_lifetap_pct: 5,
                life_bo: 1800,
                pdr_pct: 10,
                defense: 6_000,
                block_pct: 55,
                fr: 50,
                lr: 50,
                cr: 50,
                light_abs: (0, 0),
                fhr_frames: 5
            },
            &c
        ) > base
    );
    assert!(
        uber_effective_dps(
            10_000.0,
            8_000.0,
            3.5,
            UberDefense {
                ctc_lifetap_pct: 5,
                life_bo: 1800,
                pdr_pct: 10,
                defense: 6_000,
                block_pct: 55,
                fr: 50,
                lr: 50,
                cr: 50,
                light_abs: (0, 0),
                fhr_frames: 5
            },
            &c
        ) > base
    );
    assert!(
        uber_effective_dps(
            10_000.0,
            5_000.0,
            4.16,
            UberDefense {
                ctc_lifetap_pct: 5,
                life_bo: 1800,
                pdr_pct: 10,
                defense: 6_000,
                block_pct: 55,
                fr: 50,
                lr: 50,
                cr: 50,
                light_abs: (0, 0),
                fhr_frames: 5
            },
            &c
        ) > base
    );
    assert!(
        uber_effective_dps(
            10_000.0,
            5_000.0,
            3.5,
            UberDefense {
                ctc_lifetap_pct: 15,
                life_bo: 1800,
                pdr_pct: 10,
                defense: 6_000,
                block_pct: 55,
                fr: 50,
                lr: 50,
                cr: 50,
                light_abs: (0, 0),
                fhr_frames: 5
            },
            &c
        ) > base
    );
    assert!(
        uber_effective_dps(
            10_000.0,
            5_000.0,
            3.5,
            UberDefense {
                ctc_lifetap_pct: 5,
                life_bo: 2400,
                pdr_pct: 10,
                defense: 6_000,
                block_pct: 55,
                fr: 50,
                lr: 50,
                cr: 50,
                light_abs: (0, 0),
                fhr_frames: 5
            },
            &c
        ) > base
    );
    assert!(
        uber_effective_dps(
            10_000.0,
            5_000.0,
            3.5,
            UberDefense {
                ctc_lifetap_pct: 5,
                life_bo: 1800,
                pdr_pct: 30,
                defense: 6_000,
                block_pct: 55,
                fr: 50,
                lr: 50,
                cr: 50,
                light_abs: (0, 0),
                fhr_frames: 5
            },
            &c
        ) > base
    );
    assert!(
        uber_effective_dps(
            10_000.0,
            5_000.0,
            3.5,
            UberDefense {
                ctc_lifetap_pct: 5,
                life_bo: 1800,
                pdr_pct: 10,
                defense: 18_000,
                block_pct: 55,
                fr: 50,
                lr: 50,
                cr: 50,
                light_abs: (0, 0),
                fhr_frames: 5
            },
            &c
        ) > base
    );
    assert!(
        uber_effective_dps(
            10_000.0,
            5_000.0,
            3.5,
            UberDefense {
                ctc_lifetap_pct: 5,
                life_bo: 1800,
                pdr_pct: 10,
                defense: 6_000,
                block_pct: 75,
                fr: 50,
                lr: 50,
                cr: 50,
                light_abs: (0, 0),
                fhr_frames: 5
            },
            &c
        ) > base
    );
    assert!(
        uber_effective_dps(
            10_000.0,
            5_000.0,
            3.5,
            UberDefense {
                ctc_lifetap_pct: 5,
                life_bo: 1800,
                pdr_pct: 10,
                defense: 6_000,
                block_pct: 55,
                fr: 75,
                lr: 50,
                cr: 50,
                light_abs: (0, 0),
                fhr_frames: 5
            },
            &c
        ) > base
    );
    assert!(
        uber_effective_dps(
            10_000.0,
            5_000.0,
            3.5,
            UberDefense {
                ctc_lifetap_pct: 5,
                life_bo: 1800,
                pdr_pct: 10,
                defense: 6_000,
                block_pct: 55,
                fr: 50,
                lr: 85,
                cr: 50,
                light_abs: (0, 0),
                fhr_frames: 5
            },
            &c
        ) > base
    );
    assert!(
        uber_effective_dps(
            10_000.0,
            5_000.0,
            3.5,
            UberDefense {
                ctc_lifetap_pct: 5,
                life_bo: 1800,
                pdr_pct: 10,
                defense: 6_000,
                block_pct: 55,
                fr: 50,
                lr: 50,
                cr: 75,
                light_abs: (0, 0),
                fhr_frames: 5
            },
            &c
        ) > base
    );
    assert!(
        uber_effective_dps(
            10_000.0,
            5_000.0,
            3.5,
            UberDefense {
                ctc_lifetap_pct: 5,
                life_bo: 1800,
                pdr_pct: 10,
                defense: 6_000,
                block_pct: 55,
                fr: 50,
                lr: 50,
                cr: 50,
                light_abs: (10, 0),
                fhr_frames: 5
            },
            &c
        ) > base
    );
    assert!(
        uber_effective_dps(
            10_000.0,
            5_000.0,
            3.5,
            UberDefense {
                ctc_lifetap_pct: 5,
                life_bo: 1800,
                pdr_pct: 10,
                defense: 6_000,
                block_pct: 55,
                fr: 50,
                lr: 50,
                cr: 50,
                light_abs: (0, 20),
                fhr_frames: 5
            },
            &c
        ) > base
    );

    // Non-Conviction weights (enemy_def_pct == 0) also work and stay monotone.
    c.character.enemy_def_pct = 0;
    let non_conv_base = uber_effective_dps(
        10_000.0,
        5_000.0,
        3.5,
        UberDefense {
            ctc_lifetap_pct: 5,
            life_bo: 1800,
            pdr_pct: 10,
            defense: 6_000,
            block_pct: 55,
            fr: 50,
            lr: 50,
            cr: 50,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c,
    );
    assert!(
        uber_effective_dps(
            10_000.0,
            5_000.0,
            3.5,
            UberDefense {
                ctc_lifetap_pct: 5,
                life_bo: 1800,
                pdr_pct: 10,
                defense: 6_000,
                block_pct: 55,
                fr: 75,
                lr: 50,
                cr: 50,
                light_abs: (0, 0),
                fhr_frames: 5
            },
            &c
        ) > non_conv_base
    );

    // 6-setup Uber Mephisto ranking (shared belt/boots/charms baseline: 75/85/75 res, 2200 life):
    // Under unified wand-cast time + MC-calibrated death-cost:
    // Grief+Exile (33k, 15% CtC) > Grief+Phoenix (34k, 0% CtC) > Grief+Dracul's (31.5k, 5% CtC)
    // > Grief+Spirit (30.5k, 0% CtC) > Last Wish (19.5k, 10% CtC) > Kingslayer (16k, 0% CtC).
    c.character.enemy_def_pct = -90;
    let grief_exile = uber_effective_dps(
        33_000.0,
        20_000.0,
        4.16,
        UberDefense {
            ctc_lifetap_pct: 15,
            life_bo: 2200,
            pdr_pct: 15,
            defense: 20_000,
            block_pct: 75,
            fr: 75,
            lr: 85,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c,
    );
    let grief_dracs = uber_effective_dps(
        31_500.0,
        19_000.0,
        4.16,
        UberDefense {
            ctc_lifetap_pct: 5,
            life_bo: 2200,
            pdr_pct: 15,
            defense: 9_000,
            block_pct: 75,
            fr: 75,
            lr: 85,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c,
    );
    let grief_phoenix = uber_effective_dps(
        34_000.0,
        24_000.0,
        4.16,
        UberDefense {
            ctc_lifetap_pct: 0,
            life_bo: 2000,
            pdr_pct: 15,
            defense: 8_000,
            block_pct: 75,
            fr: 85,
            lr: 85,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c,
    );
    let grief_spirit = uber_effective_dps(
        30_500.0,
        18_500.0,
        4.16,
        UberDefense {
            ctc_lifetap_pct: 0,
            life_bo: 2200,
            pdr_pct: 15,
            defense: 7_500,
            block_pct: 75,
            fr: 75,
            lr: 85,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c,
    );
    let last_wish = uber_effective_dps(
        19_500.0,
        6_000.0,
        3.57,
        UberDefense {
            ctc_lifetap_pct: 10,
            life_bo: 2200,
            pdr_pct: 26,
            defense: 9_000,
            block_pct: 75,
            fr: 75,
            lr: 85,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c,
    );
    let kingslayer = uber_effective_dps(
        16_000.0,
        4_500.0,
        4.16,
        UberDefense {
            ctc_lifetap_pct: 0,
            life_bo: 2000,
            pdr_pct: 15,
            defense: 7_500,
            block_pct: 75,
            fr: 75,
            lr: 85,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c,
    );
    assert!(
        grief_exile > grief_phoenix
            && grief_phoenix > grief_dracs
            && grief_dracs > grief_spirit
            && grief_spirit > last_wish
            && last_wish > kingslayer,
        "unexpected Uber Mephisto ranking: exile={grief_exile:.1}, phoenix={grief_phoenix:.1}, \
         dracs={grief_dracs:.1}, spirit={grief_spirit:.1}, lw={last_wish:.1}, \
         kingslayer={kingslayer:.1}"
    );

    // On a fast fight finishing well within the 21.2s precast Lv4 wand window (80k DPS, ~11s TTK),
    // CtC Life Tap adds zero speed/sustain bonus when all other stats are equal.
    let fast_no_ctc = uber_effective_dps(
        80_000.0,
        25_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 0,
            life_bo: 1935,
            pdr_pct: 15,
            defense: 3_500,
            block_pct: 75,
            fr: 75,
            lr: 75,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 4,
        },
        &c,
    );
    let fast_with_ctc = uber_effective_dps(
        80_000.0,
        25_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 15,
            life_bo: 1935,
            pdr_pct: 15,
            defense: 3_500,
            block_pct: 75,
            fr: 75,
            lr: 75,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 4,
        },
        &c,
    );
    assert!(
        (fast_with_ctc - fast_no_ctc).abs() < 1e-9,
        "fast fight (<21.2s) with precast wand should give 0 CtC bonus: ctc={fast_with_ctc:.2}, no_ctc={fast_no_ctc:.2}"
    );

    // On a slower budget fight (22k DPS, 29.8s > 21.2s wand window, 1500 life),
    // CtC Life Tap (Dracul's 5%) avoids mid-fight wand expiry and beats 0% CtC wand.
    let budget_wand = uber_effective_dps(
        22_000.0,
        4_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 0,
            life_bo: 1500,
            pdr_pct: 15,
            defense: 2_500,
            block_pct: 75,
            fr: 75,
            lr: 75,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c,
    );
    let budget_drac = uber_effective_dps(
        22_000.0,
        4_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 5,
            life_bo: 1500,
            pdr_pct: 15,
            defense: 2_500,
            block_pct: 75,
            fr: 75,
            lr: 75,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c,
    );
    assert!(
        budget_drac > budget_wand,
        "budget Drac's ({budget_drac:.1}) must beat budget wand ({budget_wand:.1})"
    );

    // On a fast 90-res Salvation fight (14.5s < 21.2s wand window), Spirit (45.3k DPS, 15% PDR)
    // must NOT be inverted by 4x Ber shield (43.4k DPS, 47% PDR).
    let salv_spirit = uber_effective_dps(
        45_300.0,
        10_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 0,
            life_bo: 1963,
            pdr_pct: 15,
            defense: 2_500,
            block_pct: 75,
            fr: 90,
            lr: 90,
            cr: 90,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c,
    );
    let salv_4ber = uber_effective_dps(
        43_397.0,
        9_500.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 0,
            life_bo: 1828,
            pdr_pct: 47,
            defense: 2_500,
            block_pct: 75,
            fr: 90,
            lr: 90,
            cr: 90,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c,
    );
    assert!(
        salv_spirit > salv_4ber,
        "Salvation Spirit ({salv_spirit:.1}) must beat 4x Ber ({salv_4ber:.1})"
    );

    // Physical + poison Uber (Uber Lilith: enemy_def_pct == 0, ignore_pr == false, min_pr == 75)
    // has no F/L/C spell burst: overcapping Fire Res (e.g. Nokozan Relic) gives 0 bonus, and
    // Spirit (33.8k DPS, 2187 Life, 4f FHR) beats 4x Ber (33.6k DPS, 1924 Life, 5f FHR).
    let mut c_lilith = c.clone();
    c_lilith.character.enemy_def_pct = 0;
    c_lilith.ignore_pr = false;
    c_lilith.min_pr = 75;
    c_lilith.target.target_ar = 47_000;
    let lilith_spirit_75 = uber_effective_dps(
        33_836.0,
        13_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 0,
            life_bo: 2187,
            pdr_pct: 15,
            defense: 5_339,
            block_pct: 75,
            fr: 75,
            lr: 75,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 4,
        },
        &c_lilith,
    );
    let lilith_spirit_nokozan = uber_effective_dps(
        33_836.0,
        13_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 0,
            life_bo: 2187,
            pdr_pct: 15,
            defense: 5_339,
            block_pct: 75,
            fr: 85,
            lr: 75,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 4,
        },
        &c_lilith,
    );
    assert!(
        (lilith_spirit_75 - lilith_spirit_nokozan).abs() < 1e-9,
        "Lilith should not reward overcapping Fire Res: 75fr={lilith_spirit_75:.2}, 85fr={lilith_spirit_nokozan:.2}"
    );
    let lilith_4ber = uber_effective_dps(
        33_607.0,
        13_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 0,
            life_bo: 1924,
            pdr_pct: 47,
            defense: 5_339,
            block_pct: 75,
            fr: 75,
            lr: 75,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c_lilith,
    );
    assert!(
        lilith_spirit_75 > lilith_4ber,
        "Lilith Spirit ({lilith_spirit_75:.1}) must beat 4x Ber ({lilith_4ber:.1})"
    );
    let lilith_exile = uber_effective_dps(
        33_673.0,
        13_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 15,
            life_bo: 1737,
            pdr_pct: 15,
            defense: 9_000,
            block_pct: 75,
            fr: 80,
            lr: 75,
            cr: 80,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c_lilith,
    );
    assert!(
        lilith_exile > lilith_spirit_75,
        "Lilith Exile ({lilith_exile:.1}) must beat Spirit ({lilith_spirit_75:.1}) when Spirit exceeds the 21.2s wand window"
    );

    // Piecewise wand-recast ramp must remain strictly monotone in dps_combat across cycle
    // boundaries (21.2s, 23.2s, 44.4s, 46.4s) for ctc_lifetap_pct in {0, 5, 15, 100}.
    for lt_pct in [0, 5, 15, 100] {
        let mut prev = 0.0f64;
        for step in 0..=60 {
            let ttk_target = 50.0 - 0.5 * f64::from(step);
            let dps = (650_000.0 * 1.31) / ttk_target;
            let eff = uber_effective_dps(
                dps,
                13_000.0,
                4.167,
                UberDefense {
                    ctc_lifetap_pct: lt_pct,
                    life_bo: 2000,
                    pdr_pct: 15,
                    defense: 5_000,
                    block_pct: 75,
                    fr: 75,
                    lr: 75,
                    cr: 75,
                    light_abs: (0, 0),
                    fhr_frames: 4,
                },
                &c_lilith,
            );
            assert!(
                eff > prev,
                "non-monotone uber_effective_dps at lt={lt_pct}, ttk={ttk_target:.1}: {eff:.2} <= {prev:.2}"
            );
            prev = eff;
        }
    }

    // MC-calibrated PrimeBolt 1-frame burst ranking on 75% LR vs Thundergod's Vigor (85% LR + 20 Abs):
    // 1938 HP (0.05% death) > 1791 HP (0.61% death) > 1728 HP (1.36% death), and TGods (0.00% death)
    // beats fragile 1728 HP 75% LR even with slightly lower raw DPS.
    let duress_1728 = uber_effective_dps(
        80_651.0,
        26_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 0,
            life_bo: 1728,
            pdr_pct: 15,
            defense: 3_364,
            block_pct: 75,
            fr: 75,
            lr: 75,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c,
    );
    let duress_1791 = uber_effective_dps(
        79_800.0,
        25_500.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 0,
            life_bo: 1791,
            pdr_pct: 15,
            defense: 3_364,
            block_pct: 75,
            fr: 75,
            lr: 75,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c,
    );
    let duress_1938 = uber_effective_dps(
        79_227.0,
        25_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 0,
            life_bo: 1938,
            pdr_pct: 15,
            defense: 3_364,
            block_pct: 75,
            fr: 75,
            lr: 75,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c,
    );
    let duress_tgods = uber_effective_dps(
        78_000.0,
        24_500.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 0,
            life_bo: 1800,
            pdr_pct: 15,
            defense: 3_364,
            block_pct: 75,
            fr: 75,
            lr: 85,
            cr: 75,
            light_abs: (0, 20),
            fhr_frames: 5,
        },
        &c,
    );
    assert!(
        duress_1938 > duress_1791 && duress_1791 > duress_1728,
        "MC PrimeBolt life ranking failed: 1938={duress_1938:.1}, 1791={duress_1791:.1}, 1728={duress_1728:.1}"
    );
    assert!(
        duress_tgods > duress_1728,
        "TGods 85% LR + 20 Abs ({duress_tgods:.1}) must beat fragile 75% LR 1728HP ({duress_1728:.1})"
    );

    // High-phys Grief must beat low-phys 100%-CB sticks (e.g. Griswold's 4x Ber + Kira's +228 life)
    // across both 0% CtC wand-swap and 15% CtC Exile setups because Life Tap cannot overheal
    // above max life and low phys DPS erodes sustain + post-swap recovery.
    let grief_spirit_90 = uber_effective_dps(
        48_485.0,
        18_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 0,
            life_bo: 1839,
            pdr_pct: 15,
            defense: 8_000,
            block_pct: 75,
            fr: 90,
            lr: 90,
            cr: 90,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c,
    );
    let gris_4ber_spirit_90 = uber_effective_dps(
        45_814.0,
        3_500.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 0,
            life_bo: 2067,
            pdr_pct: 15,
            defense: 9_000,
            block_pct: 75,
            fr: 90,
            lr: 90,
            cr: 90,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c,
    );
    let grief_exile_75 = uber_effective_dps(
        60_273.0,
        22_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 15,
            life_bo: 2020,
            pdr_pct: 15,
            defense: 18_000,
            block_pct: 75,
            fr: 80,
            lr: 75,
            cr: 79,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c,
    );
    let gris_4ber_exile_75 = uber_effective_dps(
        55_000.0,
        4_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 15,
            life_bo: 2250,
            pdr_pct: 15,
            defense: 18_000,
            block_pct: 75,
            fr: 80,
            lr: 75,
            cr: 79,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c,
    );
    assert!(
        grief_spirit_90 > gris_4ber_spirit_90,
        "Grief+Spirit ({grief_spirit_90:.1}) must beat Griswold's 4xBer+Spirit ({gris_4ber_spirit_90:.1})"
    );
    assert!(
        grief_exile_75 > gris_4ber_exile_75,
        "Grief+Exile ({grief_exile_75:.1}) must beat Griswold's 4xBer+Exile ({gris_4ber_exile_75:.1})"
    );
    assert!(
        grief_exile_75 > grief_spirit_90,
        "Grief+Exile 75 LR ({grief_exile_75:.1}) must beat Grief+Spirit 90 LR ({grief_spirit_90:.1})"
    );
    // FHR stun-uptime monotonicity + realistic death cost: Spirit ST (67.9k DPS, 1933 HP, 4f FHR)
    // must beat Alma Negra (68.7k DPS, 1855 HP, 5f FHR) on Salvation Uber Mephisto.
    let alma_5f = uber_effective_dps(
        68_716.0,
        22_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 0,
            life_bo: 1855,
            pdr_pct: 15,
            defense: 4_432,
            block_pct: 75,
            fr: 75,
            lr: 75,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c,
    );
    let spirit_4f = uber_effective_dps(
        67_897.0,
        21_500.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 0,
            life_bo: 1933,
            pdr_pct: 15,
            defense: 3_845,
            block_pct: 75,
            fr: 75,
            lr: 75,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 4,
        },
        &c,
    );
    let alma_4f = uber_effective_dps(
        68_716.0,
        22_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 0,
            life_bo: 1855,
            pdr_pct: 15,
            defense: 4_432,
            block_pct: 75,
            fr: 75,
            lr: 75,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 4,
        },
        &c,
    );
    assert!(
        alma_4f > alma_5f,
        "4f FHR ({alma_4f:.1}) must strictly beat 5f FHR ({alma_5f:.1})"
    );
    assert!(
        spirit_4f > alma_5f,
        "Spirit ST 4f/1933HP ({spirit_4f:.1}) must beat Alma Negra 5f/1855HP ({alma_5f:.1})"
    );
    // Regression: on Salvation + Enigma at 75% LR, Grief (55.1k DPS, ~17k phys, 2030 HP, 0.02% MC
    // deaths) must decisively beat low-phys Kingslayer (55.9k DPS, ~2.5k phys, 2125 HP, 4.92% MC
    // deaths) because low Life Tap sustain leaves steady-state HP vulnerable to PrimeBolt.
    let grief_salv_75 = uber_effective_dps(
        55_079.0,
        17_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 0,
            life_bo: 2030,
            pdr_pct: 23,
            defense: 4_556,
            block_pct: 75,
            fr: 75,
            lr: 75,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 4,
        },
        &c,
    );
    let kingslayer_salv_75 = uber_effective_dps(
        55_943.0,
        2_500.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 0,
            life_bo: 2125,
            pdr_pct: 23,
            defense: 4_620,
            block_pct: 75,
            fr: 75,
            lr: 75,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 4,
        },
        &c,
    );
    assert!(
        grief_salv_75 > kingslayer_salv_75 * 1.15,
        "Grief 75LR ({grief_salv_75:.1}) must decisively beat Kingslayer 75LR ({kingslayer_salv_75:.1})"
    );
    // Regression: on Salvation + Guardian Angel + Exile at 89% LR, Grief (51.5k DPS, ~5k phys,
    // 0.00% MC deaths) must still beat low-phys Kingslayer (53.4k DPS, ~1k phys, 0.36% no-rejuv
    // MC deaths from multi-hit melee-crit attrition).
    let grief_ga_89 = uber_effective_dps(
        51_550.0,
        5_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 15,
            life_bo: 1682,
            pdr_pct: 15,
            defense: 9_549,
            block_pct: 75,
            fr: 84,
            lr: 89,
            cr: 89,
            light_abs: (0, 0),
            fhr_frames: 6,
        },
        &c,
    );
    let kingslayer_ga_89 = uber_effective_dps(
        53_406.0,
        1_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 15,
            life_bo: 1736,
            pdr_pct: 15,
            defense: 9_281,
            block_pct: 75,
            fr: 84,
            lr: 89,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 6,
        },
        &c,
    );
    assert!(
        grief_ga_89 > kingslayer_ga_89,
        "Grief 89LR GA ({grief_ga_89:.1}) must beat low-phys Kingslayer 89LR GA ({kingslayer_ga_89:.1})"
    );
    // Zero physical DPS edge case must remain finite and strictly positive.
    let zero_phys = uber_effective_dps(
        20_000.0,
        0.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 0,
            life_bo: 2000,
            pdr_pct: 15,
            defense: 8_000,
            block_pct: 75,
            fr: 90,
            lr: 90,
            cr: 90,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c,
    );
    assert!(zero_phys.is_finite() && zero_phys > 0.0);

    // Bounded PrimeBolt tail for z_pb < 0: even when steady-state life is far below d_pb_mean
    // (0% LR -> d_pb_mean = 3864 > 2500 HP, while 95% FR/CR + 50% PDR keeps e_deaths_sustain ~ 0),
    // p_pb stays strictly < 1.0 so effective DPS stays above the p_pb = 1.0 floor.
    let low_lr_eff = uber_effective_dps(
        50_000.0,
        20_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 15,
            life_bo: 2500,
            pdr_pct: 50,
            defense: 8_000,
            block_pct: 75,
            fr: 95,
            lr: 0,
            cr: 95,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c,
    );
    let ttk_low_lr = (f64::from(c.target.target_hp) / 50_000.0) * (1.25 + 0.015 * 5.0);
    let p_pb_one_floor =
        f64::from(c.target.target_hp) / (ttk_low_lr + 1.5 + (0.3125 * ttk_low_lr) * 150.0);
    assert!(
        low_lr_eff > p_pb_one_floor * 0.99
            && low_lr_eff < f64::from(c.target.target_hp) / (ttk_low_lr + 1.5),
        "low_lr_eff={low_lr_eff:.1} should stay bounded by p_pb < 1 (floor={p_pb_one_floor:.1})"
    );

    // 1.9x effective absorb across 16 sequential PrimeBolt bolts: 20 flat abs at 85% LR
    // (`241.5 * 0.15 = 36.225 <= 1.9 * 20 = 38.0`) zeroes out PrimeBolt damage completely.
    let tgods_85 = uber_effective_dps(
        60_000.0,
        20_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 15,
            life_bo: 1200,
            pdr_pct: 15,
            defense: 5_000,
            block_pct: 75,
            fr: 75,
            lr: 85,
            cr: 75,
            light_abs: (0, 20),
            fhr_frames: 5,
        },
        &c,
    );
    let tgods_95 = uber_effective_dps(
        60_000.0,
        20_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 15,
            life_bo: 1200,
            pdr_pct: 15,
            defense: 5_000,
            block_pct: 75,
            fr: 75,
            lr: 95,
            cr: 75,
            light_abs: (0, 20),
            fhr_frames: 5,
        },
        &c,
    );
    assert!(
        tgods_95 >= tgods_85 && (tgods_95 - tgods_85) / tgods_85 < 0.01,
        "at 85% LR + 20 flat abs, PrimeBolt is fully absorbed: 85={tgods_85:.1}, 95={tgods_95:.1}"
    );

    // Hit-severity-scaled FHR penalty: improving FHR from 9f -> 4f helps a fragile 75%-res build
    // (taking frequent >=1/12 HP hits) more in relative terms than a tanky 90%-res / 50%-PDR / 3000-HP build.
    let fragile_9f = uber_effective_dps(
        60_000.0,
        20_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 15,
            life_bo: 1800,
            pdr_pct: 10,
            defense: 4_000,
            block_pct: 75,
            fr: 75,
            lr: 75,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 9,
        },
        &c,
    );
    let fragile_4f = uber_effective_dps(
        60_000.0,
        20_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 15,
            life_bo: 1800,
            pdr_pct: 10,
            defense: 4_000,
            block_pct: 75,
            fr: 75,
            lr: 75,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 4,
        },
        &c,
    );
    let tank_9f = uber_effective_dps(
        60_000.0,
        20_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 15,
            life_bo: 3000,
            pdr_pct: 50,
            defense: 15_000,
            block_pct: 75,
            fr: 90,
            lr: 90,
            cr: 90,
            light_abs: (0, 0),
            fhr_frames: 9,
        },
        &c,
    );
    let tank_4f = uber_effective_dps(
        60_000.0,
        20_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 15,
            life_bo: 3000,
            pdr_pct: 50,
            defense: 15_000,
            block_pct: 75,
            fr: 90,
            lr: 90,
            cr: 90,
            light_abs: (0, 0),
            fhr_frames: 4,
        },
        &c,
    );
    let fragile_gain = (fragile_4f - fragile_9f) / fragile_9f;
    let tank_gain = (tank_4f - tank_9f) / tank_9f;
    assert!(
        tank_4f > tank_9f && fragile_gain > tank_gain * 1.5,
        "FHR gain should be strictly positive for both and much smaller on tanky builds: fragile={fragile_gain:.4}, tank={tank_gain:.4}"
    );

    // Explicit UberBossProfile:
    // 1. Mephisto still models PrimeBolt even when self-Conviction cancels his aura (enemy_def_pct == 0).
    let mut c_self_conv = c.clone();
    c_self_conv.character.enemy_def_pct = 0;
    c_self_conv.target.uber_boss = crate::types::UberBossProfile::Mephisto;
    let meph_sc_75 = uber_effective_dps(
        60_000.0,
        20_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 15,
            life_bo: 1750,
            pdr_pct: 15,
            defense: 8_000,
            block_pct: 75,
            fr: 75,
            lr: 75,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c_self_conv,
    );
    let meph_sc_tgods = uber_effective_dps(
        60_000.0,
        20_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 15,
            life_bo: 1750,
            pdr_pct: 15,
            defense: 8_000,
            block_pct: 75,
            fr: 75,
            lr: 75,
            cr: 75,
            light_abs: (0, 20),
            fhr_frames: 5,
        },
        &c_self_conv,
    );
    assert!(
        meph_sc_tgods > meph_sc_75,
        "Mephisto profile with self-Conviction (enemy_def_pct=0) must still reward PrimeBolt absorb: tgods={meph_sc_tgods:.1}, base={meph_sc_75:.1}"
    );

    // 2. Uber Diablo: 55% Fire / 45% Light / 0% Cold (Cold Res gives 0 bonus, Fire > Light).
    let mut c_diablo = c.clone();
    c_diablo.character.enemy_def_pct = 0;
    c_diablo.target.uber_boss = crate::types::UberBossProfile::Diablo;
    let diablo_base = uber_effective_dps(
        60_000.0,
        20_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 15,
            life_bo: 1300,
            pdr_pct: 15,
            defense: 8_000,
            block_pct: 75,
            fr: 50,
            lr: 50,
            cr: 50,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c_diablo,
    );
    let diablo_cr = uber_effective_dps(
        60_000.0,
        20_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 15,
            life_bo: 1300,
            pdr_pct: 15,
            defense: 8_000,
            block_pct: 75,
            fr: 50,
            lr: 50,
            cr: 95,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c_diablo,
    );
    let diablo_lr = uber_effective_dps(
        60_000.0,
        20_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 15,
            life_bo: 1300,
            pdr_pct: 15,
            defense: 8_000,
            block_pct: 75,
            fr: 50,
            lr: 95,
            cr: 50,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c_diablo,
    );
    let diablo_fr = uber_effective_dps(
        60_000.0,
        20_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 15,
            life_bo: 1300,
            pdr_pct: 15,
            defense: 8_000,
            block_pct: 75,
            fr: 95,
            lr: 50,
            cr: 50,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c_diablo,
    );
    assert!(
        (diablo_cr - diablo_base).abs() < 1e-9,
        "Uber Diablo should not reward Cold Res: base={diablo_base:.2}, cr95={diablo_cr:.2}"
    );
    assert!(
        diablo_fr > diablo_lr && diablo_lr > diablo_base,
        "Uber Diablo should rank FR > LR > base: fr={diablo_fr:.2}, lr={diablo_lr:.2}, base={diablo_base:.2}"
    );

    // 3. Explicit Lilith profile ignores F/L/C even if min_pr < 75.
    let mut c_lilith_explicit = c.clone();
    c_lilith_explicit.character.enemy_def_pct = 0;
    c_lilith_explicit.ignore_pr = true;
    c_lilith_explicit.min_pr = 0;
    c_lilith_explicit.target.uber_boss = crate::types::UberBossProfile::Lilith;
    let lil_75 = uber_effective_dps(
        40_000.0,
        15_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 15,
            life_bo: 1800,
            pdr_pct: 15,
            defense: 8_000,
            block_pct: 75,
            fr: 75,
            lr: 75,
            cr: 75,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c_lilith_explicit,
    );
    let lil_95 = uber_effective_dps(
        40_000.0,
        15_000.0,
        4.167,
        UberDefense {
            ctc_lifetap_pct: 15,
            life_bo: 1800,
            pdr_pct: 15,
            defense: 8_000,
            block_pct: 75,
            fr: 95,
            lr: 95,
            cr: 95,
            light_abs: (0, 0),
            fhr_frames: 5,
        },
        &c_lilith_explicit,
    );
    assert!(
        (lil_75 - lil_95).abs() < 1e-9,
        "Explicit Lilith profile must ignore F/L/C burst regardless of min_pr"
    );
}

#[test]
fn uber_ele_res_ub_dominates_all_allocations() {
    let mut c = BuildConstraints::default();
    c.target.target_hp = 655_000;
    c.target.target_ar = 16_000;
    c.target.target_lvl = 110;
    c.character.char_level = 89;
    c.no_life_tap_override = true;

    for (enemy_def_pct, uber_boss) in [
        (-90, crate::types::UberBossProfile::Auto),
        (0, crate::types::UberBossProfile::Auto),
        (0, crate::types::UberBossProfile::Mephisto),
        (0, crate::types::UberBossProfile::Diablo),
        (0, crate::types::UberBossProfile::Baal),
        (0, crate::types::UberBossProfile::Lilith),
    ] {
        c.character.enemy_def_pct = enemy_def_pct;
        c.target.uber_boss = uber_boss;
        for &(base, add_ub, budget, caps) in &[
            ((-125, -125, -125), (150, 150, 150), 210, (90, 90, 90)),
            ((-100, -120, -80), (180, 180, 180), 200, (90, 90, 90)),
            ((40, 20, 60), (60, 80, 50), 70, (90, 90, 90)),
            ((75, 75, 75), (40, 40, 40), 30, (90, 90, 90)),
            ((-150, -50, 10), (100, 100, 100), 60, (75, 75, 75)),
        ] {
            let (ufr, ulr, ucr) = uber_ele_res_ub(base, add_ub, budget, caps, &c);
            let ub_dps = uber_effective_dps(
                30_000.0,
                18_000.0,
                4.16,
                UberDefense {
                    ctc_lifetap_pct: 0,
                    life_bo: 2000,
                    pdr_pct: 15,
                    defense: 8_000,
                    block_pct: 75,
                    fr: ufr,
                    lr: ulr,
                    cr: ucr,
                    light_abs: (0, 0),
                    fhr_frames: 5,
                },
                &c,
            );
            // Exhaustively sample feasible (dfr, dlr, dcr) with dfr+dlr+dcr <= budget.
            let step = (budget / 10).max(5);
            let mut dfr = 0;
            while dfr <= add_ub.0.min(budget) {
                let mut dlr = 0;
                while dlr <= add_ub.1.min(budget - dfr) {
                    let dcr = add_ub.2.min(budget - dfr - dlr);
                    let fr = (base.0 + dfr).min(caps.0);
                    let lr = (base.1 + dlr).min(caps.1);
                    let cr = (base.2 + dcr).min(caps.2);
                    let dps = uber_effective_dps(
                        30_000.0,
                        18_000.0,
                        4.16,
                        UberDefense {
                            ctc_lifetap_pct: 0,
                            life_bo: 2000,
                            pdr_pct: 15,
                            defense: 8_000,
                            block_pct: 75,
                            fr,
                            lr,
                            cr,
                            light_abs: (0, 0),
                            fhr_frames: 5,
                        },
                        &c,
                    );
                    assert!(
                        dps <= ub_dps + 1e-6,
                        "unsound uber_ele_res_ub: enemy_def={enemy_def_pct} base={base:?} \
                         d=({dfr},{dlr},{dcr}) dps={dps} > ub={ub_dps} (ub_res=({ufr},{ulr},{ucr}))"
                    );
                    dlr += step;
                }
                dfr += step;
            }
        }
    }
}
