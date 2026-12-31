use super::*;
use crate::dps::WeaponClass;
use crate::types::{
    CasterSkillModel, CharacterStats, MeleeSkillModel, SearchMode, SetId, SkillModel,
    TargetProfile, TargetType, mk_test_item,
};

fn eval_build_core(
    items: &[&ItemSpec],
    charms: &[&CharmSpec],
    c: &BuildConstraints,
    evaluated_candidates: usize,
) -> BuildResult {
    c.validate().expect("valid test constraints");
    super::eval_build_core(items, charms, c, evaluated_candidates)
}

#[test]
fn test_blizzard_damage_scaling() {
    let (base0, syn0, cm0) = blizzard_damage(0);
    assert!((base0 - 594.5).abs() < 1e-9);
    assert!((syn0 - 2199.65).abs() < 1e-6);
    assert_eq!(cm0, -115);

    let (base7, syn7, cm7) = blizzard_damage(7);
    assert!((base7 - 963.0).abs() < 1e-9);
    assert!((syn7 - 3563.1).abs() < 1e-6);
    assert_eq!(cm7, -150);

    let (base9, syn9, cm9) = blizzard_damage(9);
    assert!((base9 - 1084.0).abs() < 1e-9);
    assert!((syn9 - 4010.8).abs() < 1e-6);
    assert_eq!(cm9, -160);
}

#[test]
fn test_bo_skips_per_level_life_mana_and_vit_ene() {
    let mut shako = mk_test_item("Harlequin Crest", "helm", 0, 0, 2, 0, 50);
    shako.stats.life = 50;
    shako.stats.life_per_lvl = 133;
    shako.stats.mana = 40;
    shako.stats.mana_per_lvl = 133;
    shako.stats.vit = 10;
    shako.stats.ene = 15;
    shako.stats.pct_mana = 25;

    let items = [shako];
    let charms = [CharmSpec {
        name: "Life/Mana SC".to_string(),
        size: 1,
        loc: "inv".to_string(),
        life: 20,
        mana: 17,
        ..Default::default()
    }];
    // all_skills non-weapon = 2, bo_base_bonus = 4 -> bo_lvl = 6 -> bo_pct = 32 + 18 = 50%
    // bo_able_life = 500 (base) + 50 (flat item) + 20 (charm) = 570 -> * 1.5 = 855
    // + item_vit * 2 (20) + item_life_per_lvl (133) = 1008
    // bo_able_mana = 200 (base) + 40 (flat item) + 17 (charm) = 257 -> * (1 + (50 + 25)/100) = 449.75 -> 449
    // + item_ene * 2 (30) + item_mana_per_lvl (133) = 612
    let c = BuildConstraints {
        character: CharacterStats {
            base_life: 500,
            base_mana: 200,
            base_hell_res: -70,
            bo_base_bonus: 4,
            ..Default::default()
        },
        skills: SkillModel::Caster(CasterSkillModel {
            blizz_base_lvl: 20,
            blizz_syn_pts: 54,
            cm_base_lvl: 20,
            ..Default::default()
        }),
        ..Default::default()
    };
    let res = eval_build_core(
        &items.iter().collect::<Vec<_>>(),
        &charms.iter().collect::<Vec<_>>(),
        &c,
        1,
    );
    assert_eq!(res.bo_lvl, 6);
    assert_eq!(res.life_no_bo, 500 + 50 + 133 + 20 + 20);
    assert_eq!(res.life_bo, 1008);
    assert_eq!(res.mana_bo, 612);
}

#[test]
fn test_blizzard_damage_with_custom_base_skills() {
    let (base_d, syn_d, cm_d) = blizzard_damage(5);
    assert_eq!(
        (base_d, syn_d, cm_d),
        blizzard_damage_with_base(5, 20, 54, 20)
    );

    // 20 Blizzard, 35 synergy hard pts, 10 Cold Mastery, +5 skills -> blizz=25, cm=15
    let (base_c, syn_c, cm_c) = blizzard_damage_with_base(5, 20, 35, 10);
    assert!((base_c - base_d).abs() < 1e-9);
    assert!((syn_c - base_c * (1.0 + 0.05 * 35.0)).abs() < 1e-9);
    assert_eq!(cm_c, -(20 + 5 * (15 - 1)));

    // Unallocated (0, 0, 0) with 0 +skills gives 0 damage and 0% pierce
    assert_eq!(blizzard_damage_with_base(0, 0, 0, 0), (0.0, 0.0, 0));

    // Non-Blizzard Sorc (0, 0, 0) with +3 All Skills gear still evaluates to 0 Blizzard / CM
    let mut c_noblizz = BuildConstraints {
        character: CharacterStats {
            use_bo: false,
            bo_base_bonus: 0,
            ..Default::default()
        },
        skills: SkillModel::Caster(CasterSkillModel {
            blizz_base_lvl: 0,
            blizz_syn_pts: 0,
            cm_base_lvl: 0,
            ..Default::default()
        }),
        ..Default::default()
    };
    let circlet = mk_test_item("Circlet", "helm", 20, 0, 3, 0, 0);
    let res_noblizz = eval_build_core(&[&circlet], &[], &c_noblizz, 1);
    assert_eq!(res_noblizz.skills, 3);
    assert_eq!(res_noblizz.blizz_avg, 0.0);
    assert_eq!(res_noblizz.cm_pierce, 0);

    // Staffmod +2 Blizzard on orb still produces Blizzard damage even with 0 hard points
    let mut orb = mk_test_item("Staffmod Orb", "weapon", 20, 0, 0, 0, 0);
    orb.stats.blizz_skills = 2;
    c_noblizz.character.base_hell_res = 0;
    let res_staff = eval_build_core(&[&circlet, &orb], &[], &c_noblizz, 1);
    assert!(res_staff.blizz_avg > 0.0);
    assert_eq!(res_staff.cm_pierce, 0);
}

#[test]
fn test_paladin_eval_breakpoints_vit_ene_no_bo_and_passive_max_res() {
    let mut armor = mk_test_item("Paladin Armor", "armor", 30, 27, 1, 20, 0);
    armor.stats.class_skills = 1;
    armor.stats.primary_skill = 3;
    armor.stats.vit = 10;
    armor.stats.ene = 7;
    armor.stats.ias = 20;
    armor.stats.cb = 15;
    armor.stats.cbf = 1;
    armor.stats.pdr_pct = 10;
    armor.stats.life_leech = 5;

    let c = BuildConstraints {
        character: CharacterStats {
            char_class: CharClass::Paladin,
            base_life: 400,
            base_mana: 50,
            base_hell_res: 0,
            bo_base_bonus: 0,
            use_bo: false,
            base_max_fr: 2,
            base_max_lr: 1,
            base_max_cr: 0,
            base_max_pr: 0,
            ..Default::default()
        },
        skills: SkillModel::Caster(CasterSkillModel {
            blizz_base_lvl: 0,
            blizz_syn_pts: 0,
            cm_base_lvl: 0,
            ..Default::default()
        }),
        ..Default::default()
    };
    let res = evaluate_build_core(
        &[armor],
        &[CharmSpec {
            name: "Balance SC".to_string(),
            size: 1,
            fhr: 21,
            life: 15,
            mana: 10,
            ..Default::default()
        }],
        &c,
    )
    .unwrap();
    assert_eq!(res.skills, 2);
    assert_eq!(res.primary_skill_bonus, 3);
    assert_eq!(res.fcr_bp, 30);
    assert_eq!(res.fhr_bp, 48);
    assert_eq!(res.ias, 20);
    assert_eq!(res.cb, 15);
    assert!(res.cbf);
    assert_eq!(res.pdr_pct, 10);
    assert_eq!(res.life_leech, 5);
    assert_eq!(res.bo_lvl, 0);
    // Vit*3 = 30, Ene*3/2 = 10; no BO
    assert_eq!(res.life_no_bo, 400 + 30 + 15);
    assert_eq!(res.life_bo, res.life_no_bo);
    assert_eq!(res.mana_bo, 50 + 10 + 10);
    assert_eq!(res.blizz_avg, 0.0);
    assert_eq!(res.cm_pierce, 0);
    assert_eq!(
        (res.max_fr, res.max_lr, res.max_cr, res.max_pr),
        (77, 76, 75, 75)
    );

    let err = CharClass::try_from(99).unwrap_err();
    assert_eq!(err.what, "char_class");
    assert_eq!(err.value, "99");
}

#[test]
fn test_pdr_pct_capped_at_50() {
    let mut helm = mk_test_item("Shako", "helm", 0, 0, 0, 0, 0);
    helm.stats.pdr_pct = 10;
    let mut armor = mk_test_item("Shaftstop", "armor", 0, 0, 0, 0, 0);
    armor.stats.pdr_pct = 30;
    let mut shield = mk_test_item("Stormshield", "shield", 0, 0, 0, 0, 0);
    shield.stats.pdr_pct = 35;

    let res_over = eval_build_core(
        &[&helm, &armor, &shield],
        &[],
        &BuildConstraints::default(),
        1,
    );
    assert_eq!(res_over.pdr_pct, 50);

    let res_under = eval_build_core(&[&armor], &[], &BuildConstraints::default(), 1);
    assert_eq!(res_under.pdr_pct, 30);

    let mut c_fade = BuildConstraints::default();
    c_fade.character.base_pdr_pct = 15;
    let res_fade_only = eval_build_core(&[], &[], &c_fade, 1);
    assert_eq!(res_fade_only.pdr_pct, 15);
    let res_fade_plus_gear = eval_build_core(&[&armor], &[], &c_fade, 1);
    assert_eq!(res_fade_plus_gear.pdr_pct, 45);
    let res_fade_capped = eval_build_core(&[&armor, &helm], &[], &c_fade, 1);
    assert_eq!(res_fade_capped.pdr_pct, 50);
}

#[test]
fn test_aura_ele_res_scales_with_skills_and_skips_poison() {
    let mut c = BuildConstraints::default();
    c.character.char_class = CharClass::Paladin;
    c.character.base_hell_res = -100;
    c.character.enemy_ele_res_penalty = -125;
    c.skills = SkillModel::Melee(MeleeSkillModel {
        // Salvation slvl 1..=5: +60, +70, +77, +82, +85 F/L/C
        aura_ele_res: vec![60, 70, 77, 82, 85],
        ..Default::default()
    });

    let mut shako = mk_test_item("Shako", "helm", 0, 0, 2, 0, 0);
    shako.stats.aura_skill_bonus = 2; // +2 all_skills + +2 Defensive Auras => idx 4 (+85)
    let res = eval_build_core(&[&shako], &[], &c, 1);
    assert_eq!(res.fr_raw, -100 - 125 + 85);
    assert_eq!(res.lr_raw, -100 - 125 + 85);
    assert_eq!(res.cr_raw, -100 - 125 + 85);
    assert_eq!(res.pr_raw, -100); // Poison never gets Salvation or Conviction!
}

#[test]
fn test_charm_vit_ene_and_all_skills_bo_scaling() {
    let torch = CharmSpec {
        name: "Hellfire Torch".to_string(),
        size: 2,
        skills: 3,
        vit: 20,
        ene: 20,
        unique_id: Some(400),
        ..Default::default()
    };
    let anni = CharmSpec {
        name: "Annihilus".to_string(),
        size: 1,
        all_skills: 1,
        vit: 15,
        ene: 15,
        unique_id: Some(381),
        ..Default::default()
    };

    // Sorceress (2 life/vit, 2 mana/ene), BO base 4 + 1 (Anni all_skills; Torch skills excluded) => bo_lvl = 5 (47% BO).
    // vit_life = (20 + 15) * 2 = 70 (not BO-scaled).
    // ene_mana = (20 + 15) * 2 = 70 (not BO-scaled).
    let sorc_c = BuildConstraints {
        character: CharacterStats {
            char_class: CharClass::Sorceress,
            base_life: 500,
            base_mana: 300,
            bo_base_bonus: 4,
            use_bo: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let res_sorc = eval_build_core(&[], &[&torch, &anni], &sorc_c, 1);
    assert_eq!(res_sorc.skills, 4);
    assert_eq!(res_sorc.bo_lvl, 5);
    assert_eq!(res_sorc.life_no_bo, 500 + 70);
    assert_eq!(res_sorc.life_bo, (500.0 * 1.47) as i32 + 70);
    assert_eq!(res_sorc.mana_bo, (300.0 * 1.47) as i32 + 70);

    // Paladin (3 life/vit, 1.5 mana/ene), no BO.
    // vit_life = 35 * 3 = 105; ene_mana = 35 * 3 / 2 = 52.
    let pal_c = BuildConstraints {
        character: CharacterStats {
            char_class: CharClass::Paladin,
            base_life: 500,
            base_mana: 300,
            use_bo: false,
            ..Default::default()
        },
        ..Default::default()
    };
    let res_pal = eval_build_core(&[], &[&torch, &anni], &pal_c, 1);
    assert_eq!(res_pal.skills, 4);
    assert_eq!(res_pal.bo_lvl, 0);
    assert_eq!(res_pal.life_no_bo, 500 + 105);
    assert_eq!(res_pal.life_bo, 500 + 105);
    assert_eq!(res_pal.mana_bo, 300 + 52);
}

#[test]
fn test_pct_life_scales_bo_able_life_only() {
    let mut helm = mk_test_item("Jah Shako", "helm", 0, 0, 0, 0, 0);
    helm.stats.life = 100;
    helm.stats.pct_life = 5;
    helm.stats.vit = 10; // +20 non-BO-able life on Sorc
    helm.stats.life_per_lvl = 80; // non-BO-able

    let c_bo = BuildConstraints {
        character: CharacterStats {
            char_class: CharClass::Sorceress,
            base_life: 500,
            bo_base_bonus: 6, // bo_pct = 32 + 18 = 50%
            use_bo: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let res_bo = eval_build_core(&[&helm], &[], &c_bo, 1);
    // bo_able_life = 600. life_no_bo = 600 * 1.05 + 20 + 80 = 730.
    // life_bo = 600 * 1.55 + 20 + 80 = 1030.
    assert_eq!(res_bo.life_no_bo, 730);
    assert_eq!(res_bo.life_bo, 1030);

    let c_no_bo = BuildConstraints {
        character: CharacterStats {
            use_bo: false,
            ..c_bo.character
        },
        ..c_bo
    };
    let res_no_bo = eval_build_core(&[&helm], &[], &c_no_bo, 1);
    assert_eq!(res_no_bo.life_no_bo, 730);
    assert_eq!(res_no_bo.life_bo, 730);
}

#[test]
fn test_ar_and_chance_to_hit_scaling() {
    assert_eq!(CharClass::Paladin.base_ar_from_dex(20), 85);
    assert_eq!(CharClass::Sorceress.base_ar_from_dex(25), 75);
    assert_eq!(CharClass::Sorceress.base_ar_from_dex(5), 0);

    // Base Paladin: dex=20 -> 85 base AR; sword weapon phys_2x=200 (100 avg), 1hs wsm=0 @ 0 IAS -> 15f = 25/15 hit/s.
    let sword = ItemSpec {
        name: "Test Sword".into(),
        slot: Slot::Weapon,
        wclass: Some(WeaponClass::OneHandSwing),
        wep_phys_2x: Half::from_raw(200),
        can_zeal: true,
        ..Default::default()
    };
    let mut ring_ar = mk_test_item("AR Ring", "ring", 0, 0, 0, 0, 0);
    ring_ar.stats.ar = 200;
    ring_ar.stats.ar_pct = 20;
    let charm_ar = CharmSpec {
        name: "Fine SC".into(),
        size: 1,
        ar: 20,
        ..Default::default()
    };
    let mut wep_itd = sword.clone();
    wep_itd.stats.itd = 1;
    let mut wep_eth = sword.clone();
    wep_eth.stats.target_def_pct = 50;

    let c_base = BuildConstraints {
        offense: OffenseProfile::Zeal,
        mode: SearchMode::Leveling,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            base_str: 0,
            base_dex: 20,
            use_bo: false,
            ..Default::default()
        },
        target: TargetProfile {
            target_def: 300,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_hits: vec![2, 3],
            action_ed: vec![0, 0],
            action_ar_pct: vec![10, 50],
            aura_ar_pct: vec![40, 60],
            aura_target_def_pct: vec![0, 50],
            aura_hit_dmg: vec![0.0, 0.0],
            aura_pulse_dps: vec![0.0, 0.0],
            ..Default::default()
        }),
        ..Default::default()
    };

    // Total base AR = 85 + 200 + 20 = 305.
    // Eff action=0 (hits=2 -> used_zeal=true, action_ar_pct=10%), eff aura=0 (aura_ar_pct=40%), ring ar_pct=20%
    // => +70% AR => AR = 305 * 170 / 100 = 518.
    let res_plain = eval_build_core(&[&sword, &ring_ar], &[&charm_ar], &c_base, 1);
    assert_eq!(res_plain.ar, 518);
    assert_eq!(res_plain.cth, 63);
    assert!(res_plain.used_zeal);
    let zeal_rate = 25.0 * 2.0 / f64::from(res_plain.ias_frames + res_plain.ias_last_frames);
    let zeal_eff_rate = OffenseProfile::Zeal.effective_rate_with_chill(
        equipped_hand_weapon(&[&sword]),
        0,
        2,
        0,
        false,
        zeal_rate,
    );
    let expected_cth_plain = 518.0 / (518.0 + 300.0);
    let expected_dps_plain = 100.0 * expected_cth_plain * zeal_eff_rate;
    let expected_raw_dps_plain = 100.0 * zeal_rate;
    assert!((res_plain.dps - expected_dps_plain).abs() < 1e-6);
    assert!((res_plain.raw_dps - expected_raw_dps_plain).abs() < 1e-6);

    // Default target_type="champion": -50% Target Defense (weapon) is halved to -25%,
    // stacking multiplicatively with -50% (Conviction at +1 aura):
    // eff_dr = 300 * 0.5 * 0.75 = 112.5 -> CTH = 579 / (579 + 112.5) = 579 / 691.5 (~84%).
    let mut ring_sk = ring_ar.clone();
    ring_sk.stats.aura_skill_bonus = 1;
    let res_eth_conv_champ = eval_build_core(&[&wep_eth, &ring_sk], &[&charm_ar], &c_base, 1);
    // +1 aura gives aura_ar_pct=60% => total_ar_pct = 20 + 10 + 60 = 90 => 305 * 190 / 100 = 579.
    assert_eq!(res_eth_conv_champ.ar, 579);
    assert_eq!(res_eth_conv_champ.cth, 84);
    let expected_dps_eth_conv_champ = 100.0 * (579.0 / (579.0 + 112.5)) * zeal_eff_rate;
    assert!((res_eth_conv_champ.dps - expected_dps_eth_conv_champ).abs() < 1e-6);
    assert!((res_eth_conv_champ.raw_dps - expected_raw_dps_plain).abs() < 1e-6);

    // target_type="boss": same -50% gear Target Def halving as champion.
    let c_boss = BuildConstraints {
        target: TargetProfile {
            target_type: TargetType::Boss,
            ..c_base.target.clone()
        },
        ..c_base.clone()
    };
    let res_eth_conv_boss = eval_build_core(&[&wep_eth, &ring_sk], &[&charm_ar], &c_boss, 1);
    assert_eq!(res_eth_conv_boss.cth, 84);
    assert!((res_eth_conv_boss.dps - expected_dps_eth_conv_champ).abs() < 1e-6);

    // Item-granted Conviction (e.g. Infinity Lv12 = -83% target def) applies unhalved on Boss
    // and stacks multiplicatively with gear -% Target Defense (halved on Boss: 50% -> 25%):
    // eff_dr = 300 * 0.17 * 0.75 = 38.25 -> CTH = 518 / (518 + 38.25) = 93.12%.
    let mut wep_inf = wep_eth.clone();
    wep_inf.stats.item_conv_def_pct = 83;
    let res_inf_boss = eval_build_core(&[&wep_inf, &ring_ar], &[&charm_ar], &c_boss, 1);
    let expected_cth_inf_boss = 518.0 / (518.0 + 300.0 * 0.17 * 0.75);
    assert_eq!(res_inf_boss.cth, 93);
    assert!((res_inf_boss.dps - 100.0 * expected_cth_inf_boss * zeal_eff_rate).abs() < 1e-6);

    // target_type="trash": full -50% Target Defense (weapon) * -50% (Conviction) =>
    // eff_dr = 300 * 0.5 * 0.5 = 75 -> CTH = 579 / (579 + 75) = 579 / 654 (~89%).
    let c_trash = BuildConstraints {
        target: TargetProfile {
            target_type: TargetType::Trash,
            ..c_base.target.clone()
        },
        ..c_base.clone()
    };
    let res_eth_conv = eval_build_core(&[&wep_eth, &ring_sk], &[&charm_ar], &c_trash, 1);
    assert_eq!(res_eth_conv.ar, 579);
    assert_eq!(res_eth_conv.cth, 89);
    let expected_dps_eth_conv = 100.0 * (579.0 / (579.0 + 75.0)) * zeal_eff_rate;
    assert!((res_eth_conv.dps - expected_dps_eth_conv).abs() < 1e-6);
    assert!((res_eth_conv.raw_dps - expected_raw_dps_plain).abs() < 1e-6);

    // ITD is disabled against champion (default) and boss, using normal AR vs target_def instead.
    let res_itd_champ = eval_build_core(&[&wep_itd], &[], &c_base, 1);
    let expected_cth_champ: f64 = 127.0 / (127.0 + 300.0);
    assert_eq!(res_itd_champ.ar, 127);
    assert_eq!(
        res_itd_champ.cth,
        (expected_cth_champ * 100.0).round() as i32
    );
    assert!((res_itd_champ.dps - 100.0 * expected_cth_champ * zeal_eff_rate).abs() < 1e-6);

    let res_itd_boss = eval_build_core(&[&wep_itd], &[], &c_boss, 1);
    assert_eq!(res_itd_boss.cth, res_itd_champ.cth);

    // ITD gives 95% CTH directly against trash regardless of low AR.
    let res_itd = eval_build_core(&[&wep_itd], &[], &c_trash, 1);
    assert_eq!(res_itd.ar, 85 * 150 / 100); // 127
    assert_eq!(res_itd.cth, 95);
    let expected_dps_itd = 100.0 * 0.95 * zeal_eff_rate;
    assert!((res_itd.dps - expected_dps_itd).abs() < 1e-6);

    // Explicit target_def=0 honors 0 enemy defense (clamped to 95% CTH) instead of defaulting to 180.
    let c_zero_dr = BuildConstraints {
        target: TargetProfile {
            target_def: 0,
            ..c_base.target.clone()
        },
        ..c_base.clone()
    };
    let res_zero_dr = eval_build_core(&[&sword], &[], &c_zero_dr, 1);
    assert_eq!(res_zero_dr.cth, 95);

    // Exploding Arrow + Holy Fire: AoE splash_fire and aura_hit_dmg * targets are auto-hit,
    // while direct arrow physical damage scales with CTH.
    let bow = ItemSpec {
        name: "Test Bow".into(),
        slot: Slot::Weapon2h,
        wclass: Some(WeaponClass::Bow),
        wep_phys_2x: Half::from_raw(40), // 20 avg direct arrow
        splash_fire: true,
        splash_fire_2x: Half::from_raw(80), // 40 avg skill splash
        ..Default::default()
    };
    let c_exp = BuildConstraints {
        offense: OffenseProfile::Melee,
        target: TargetProfile {
            targets: 3,
            ..c_base.target.clone()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            aura_is_fire: true,
            action_hits: vec![1],
            action_ed: vec![0],
            action_ar_pct: vec![10], // melee action AR% must be ignored on ranged weapons
            aura_hit_dmg: vec![50.0], // 50 avg Holy Fire on-hit * 3 targets = 150 auto-hit
            aura_pulse_dps: vec![10.0],
            aura_ar_pct: vec![0],
            aura_target_def_pct: vec![0],
            ..Default::default()
        }),
        ..c_base.clone()
    };
    let res_exp = eval_build_core(&[&bow], &[], &c_exp, 1);
    assert_eq!(res_exp.ar, 85); // base_ar=85 without melee action_ar_pct +10%
    // base_ar = 85 vs target_def = 300 => cth = 85 / 385
    let bow_rate = 25.0 / f64::from(res_exp.ias_frames);
    let bow_eff_rate = OffenseProfile::Melee.effective_rate_with_chill(
        equipped_hand_weapon(&[&bow]),
        0,
        1,
        0,
        false,
        bow_rate,
    );
    let exp_cth = 85.0 / 385.0;
    let expected_exp_eff = (20.0 * exp_cth + (40.0 + 50.0) * 3.0) * bow_eff_rate + 10.0 * 3.0;
    let expected_exp_raw = (20.0 + (40.0 + 50.0) * 3.0) * bow_rate + 10.0 * 3.0;
    assert!((res_exp.dps - expected_exp_eff).abs() < 1e-6);
    assert!((res_exp.raw_dps - expected_exp_raw).abs() < 1e-6);

    // With CBF, chill penalty disappears while raw_dps and aura_pulse_dps remain unchanged.
    let cbf_ring = ItemSpec {
        name: "Raven Frost".into(),
        slot: Slot::Ring,
        stats: Stats {
            cbf: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    let res_exp_cbf = eval_build_core(&[&bow, &cbf_ring], &[], &c_exp, 1);
    let expected_exp_eff_cbf = (20.0 * exp_cth + (40.0 + 50.0) * 3.0) * bow_rate + 10.0 * 3.0;
    assert!((res_exp_cbf.dps - expected_exp_eff_cbf).abs() < 1e-6);
    assert!((res_exp_cbf.raw_dps - expected_exp_raw).abs() < 1e-6);
}

#[test]
fn test_ds_cs_oskill_torch_vs_anni_and_ed_demon_undead() {
    let mut sword = ItemSpec {
        name: "Insight Broad Sword".into(),
        slot: Slot::Weapon,
        wclass: Some(WeaponClass::OneHandSwing),
        wep_phys_2x: Half::from_raw(200), // 100 avg
        can_zeal: true,
        stats: Stats {
            itd: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    sword.stats.cs_oskill = 1; // +1 Critical Strike oskill -> 16%
    sword.stats.ds = 25; // 25% Deadly Strike
    sword.stats.ed_demon = 300;
    sword.stats.ed_undead = 150;

    let anni = CharmSpec {
        name: "Anni".into(),
        size: 1,
        all_skills: 1,
        unique_id: Some(381),
        ..Default::default()
    };
    let torch = CharmSpec {
        name: "Paladin Torch".into(),
        size: 2,
        skills: 3, // +Paladin skills must NOT boost CS oskill
        unique_id: Some(400),
        ..Default::default()
    };

    let c_trash = BuildConstraints {
        offense: OffenseProfile::Melee,
        mode: SearchMode::Leveling,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            base_str: 0,
            base_dex: 20,
            use_bo: false,
            ..Default::default()
        },
        target: TargetProfile {
            target_type: TargetType::Trash,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_hits: vec![1],
            action_ed: vec![0],
            action_ar_pct: vec![0],
            aura_ar_pct: vec![0],
            aura_target_def_pct: vec![0],
            aura_hit_dmg: vec![0.0],
            aura_pulse_dps: vec![0.0],
            ..Default::default()
        }),
        ..Default::default()
    };

    // Torch alone: cs slvl remains 1 -> 16% CS; combined with 25% DS => 1 - 0.75 * 0.84 = 0.37 (crit_mult = 1.37).
    // Trash weights: ed_demon/3 + ed_undead/3 = 100 + 50 = 150% => eff_ed = 150% (phys mult = 2.5).
    let res_torch = eval_build_core(&[&sword], &[&torch], &c_trash, 1);
    let rate = 25.0 / f64::from(res_torch.ias_frames);
    let exp_torch_raw = 100.0 * 2.5 * 1.37 * rate;
    assert!((res_torch.raw_dps - exp_torch_raw).abs() < 1e-6);

    // Anni (+1 all_skills) DOES boost CS oskill to slvl 2 -> 5 + 75*(220/8)/100 = 25%, combined = 1 - 0.75*0.75 = 0.4375.
    let res_anni = eval_build_core(&[&sword], &[&anni], &c_trash, 1);
    let exp_anni_raw = 100.0 * 2.5 * 1.4375 * rate;
    assert!((res_anni.raw_dps - exp_anni_raw).abs() < 1e-6);

    // Boss target_type: ed_demon 100%, ed_undead 0% => eff_ed = 300% (phys mult = 4.0).
    let c_boss = BuildConstraints {
        target: TargetProfile {
            target_type: TargetType::Boss,
            ..c_trash.target.clone()
        },
        ..c_trash.clone()
    };
    let res_boss = eval_build_core(&[&sword], &[&anni], &c_boss, 1);
    let exp_boss_raw = 100.0 * 4.0 * 1.4375 * rate;
    assert!((res_boss.raw_dps - exp_boss_raw).abs() < 1e-6);
}

#[test]
fn test_cb_ow_poison_venom_ctc_and_exploding_arrow_pierce() {
    let mut wep = ItemSpec {
        name: "Test Maul".into(),
        slot: Slot::Weapon2h,
        wclass: Some(WeaponClass::TwoHandSwing),
        wep_phys_2x: Half::from_raw(0),
        can_zeal: true,
        stats: Stats {
            itd: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    wep.stats.cb = 100;
    wep.stats.ow = 100;
    wep.stats.psn_dps_2x = Half::from_raw(100); // 50 dps
    wep.stats.ctc_venom_dps_2x = Half::from_raw(400); // 200 dps
    wep.stats.ctc_static_pct = 50;
    wep.stats.ctc_orb_dmg_2x = Half::from_raw(200); // 100 avg orb

    let mut armor = mk_test_item("Treachery", "armor", 0, 0, 0, 0, 0);
    armor.stats.ctc_venom_dps_2x = Half::from_raw(300); // non-stacking max -> stays 400 from wep

    let c_trash = BuildConstraints {
        offense: OffenseProfile::Melee,
        mode: SearchMode::Leveling,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 30,
            base_dex: 20,
            use_bo: false,
            ..Default::default()
        },
        target: TargetProfile {
            target_type: TargetType::Trash,
            target_hp: 1000,
            targets: 4,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_hits: vec![1],
            action_ed: vec![0],
            action_ar_pct: vec![0],
            aura_ar_pct: vec![0],
            aura_target_def_pct: vec![0],
            aura_hit_dmg: vec![0.0],
            aura_pulse_dps: vec![0.0],
            ..Default::default()
        }),
        ..Default::default()
    };
    let res = eval_build_core(&[&wep, &armor], &[], &c_trash, 1);
    let rate = 25.0 / f64::from(res.ias_frames);
    let eff_rate = OffenseProfile::Melee.effective_rate_with_chill(
        equipped_hand_weapon(&[&wep]),
        0,
        1,
        0,
        false,
        rate,
    );
    let cth: f64 = 0.95;
    let cb_static_ttk_dps = |non_cb_dps: f64,
                             r: f64,
                             p_cb_eff: f64,
                             f_cb: f64,
                             p_st_eff: f64,
                             f_st: f64,
                             hp: f64|
     -> f64 {
        let cb_neg_ln = -p_cb_eff * (-f_cb).ln_1p();
        let cb_r_eff = -(-cb_neg_ln).exp_m1();
        let top_neg_ln = cb_neg_ln - p_st_eff * (-f_st).ln_1p();
        let top_r_eff = -(-top_neg_ln).exp_m1();
        let d = non_cb_dps / r;
        let h_mid = 0.5 * hp;
        let hits_top = ((hp * top_r_eff + d) / (h_mid * top_r_eff + d)).ln() / top_neg_ln;
        let hits_bot = (cb_r_eff * h_mid / d).ln_1p() / cb_neg_ln;
        hp * r / (hits_top + hits_bot)
    };
    // Non-CB/non-Static direct: Orb 100 * 3 = 300/hit.
    let direct_hit = 300.0;
    // OW at lvl 30: (18*30 - 95) = 445 -> 25 * 445 / 256 = 43.45703125 DPS (p_ow=1 -> uptime=1).
    let ow_dps = 25.0 * 445.0 / 256.0;
    // Poison: (50 + 200) * (1 - 0.05^(2*rate)).
    let psn_base = 250.0;
    let psn_dps = psn_base * (1.0 - (1.0 - cth).powf((2.0 * rate).max(1.0)));
    let non_cb_trash = direct_hit * cth * eff_rate + ow_dps + psn_dps;
    let expected_trash = cb_static_ttk_dps(
        non_cb_trash,
        eff_rate,
        1.0 * cth,
        0.25,
        0.5 * cth,
        0.25,
        1000.0,
    );
    assert!((res.dps - expected_trash).abs() < 1e-6);

    // Champion halves CB (12.5%) and halves OW.
    let c_champ = BuildConstraints {
        target: TargetProfile {
            target_type: TargetType::Champion,
            target_def: 0,
            ..c_trash.target.clone()
        },
        ..c_trash.clone()
    };
    let res_champ = eval_build_core(&[&wep, &armor], &[], &c_champ, 1);
    let non_cb_champ = direct_hit * cth * eff_rate + ow_dps * 0.5 + psn_dps;
    let expected_champ = cb_static_ttk_dps(
        non_cb_champ,
        eff_rate,
        1.0 * cth,
        0.125,
        0.5 * cth,
        0.25,
        1000.0,
    );
    assert!((res_champ.dps - expected_champ).abs() < 1e-6);

    // Decrepify multiplier tests:
    let mut lawbringer = ItemSpec {
        name: "Lawbringer".into(),
        slot: Slot::Weapon,
        wclass: Some(WeaponClass::OneHandSwing),
        wep_phys_2x: Half::from_raw(200),
        can_zeal: true,
        stats: Stats {
            itd: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    lawbringer.stats.ctc_decrep_pct = 100; // 1.5x phys
    let res_dec = eval_build_core(&[&lawbringer], &[], &c_trash, 1);
    let dec_rate = 25.0 / f64::from(res_dec.ias_frames);
    assert!((res_dec.raw_dps - 100.0 * 1.5 * dec_rate).abs() < 1e-6);

    // Exploding Arrow + flat_fire_2x * targets + ranged Pierce capped at 4 extra targets.
    let mut kuko = ItemSpec {
        name: "Kuko".into(),
        slot: Slot::Weapon2h,
        wclass: Some(WeaponClass::Bow),
        wep_phys_2x: Half::from_raw(0),
        splash_fire: true,
        splash_fire_2x: Half::from_raw(20), // 10 avg skill splash
        stats: Stats {
            itd: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    kuko.stats.flat_fire_2x = Half::from_raw(40); // 20 avg gear fire -> * targets
    kuko.stats.pierce = 100;
    let c_ea = BuildConstraints {
        target: TargetProfile {
            targets: 10, // capped at 1 + 4 = 5 pierce hits
            ..c_trash.target.clone()
        },
        ..c_trash
    };
    let res_kuko = eval_build_core(&[&kuko], &[], &c_ea, 1);
    let kuko_rate = 25.0 / f64::from(res_kuko.ias_frames);
    let mut pierce_eff = 1.0;
    let mut p_pow = 1.0;
    for _ in 0..4 {
        p_pow *= 0.95;
        pierce_eff += p_pow;
    }
    let auto_hit = (10.0 + 20.0) * 10.0;
    let kuko_eff_rate = OffenseProfile::Melee.effective_rate_with_chill(
        equipped_hand_weapon(&[&kuko]),
        0,
        1,
        0,
        false,
        kuko_rate,
    );
    assert!((res_kuko.dps - auto_hit * pierce_eff * kuko_eff_rate).abs() < 1e-6);
    assert!((res_kuko.raw_dps - auto_hit * 5.0 * kuko_rate).abs() < 1e-6);
}

#[test]
fn test_defense_block_fbr_paladin_holy_shield_and_sorc_cold_armors() {
    // 1. Paladin with shield + Holy Shield + Defiance + Combat charm/staffmod + FBR.
    let mut hoz = mk_test_item("Herald of Zakarum", "shield", 0, 0, 2, 0, 0);
    hoz.stats.defense = 500;
    hoz.stats.block_pct = 52; // 22 base (Gilded) + 30 HoZ
    hoz.stats.fbr = 30;
    hoz.stats.def_skill = 2; // +2 Combat or Holy Shield -> with 2 pal_skills = +4 total
    let mut armor = mk_test_item("Armor", "armor", 0, 0, 1, 0, 0);
    armor.stats.defense = 300;
    armor.stats.fbr = 60; // total fbr = 90 -> BP 86, 1f with Holy Shield

    let c_pal = BuildConstraints {
        offense: OffenseProfile::Melee,
        mode: SearchMode::Leveling,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            base_dex: 115,
            char_level: 85,
            ..Default::default()
        },
        target: TargetProfile {
            target_ar: 6630,
            target_lvl: 87,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            holy_shield_base_lvl: 1,
            defiance_base_lvl: 2,
            ..Default::default()
        }),
        ..Default::default()
    };
    let combat_gc = CharmSpec {
        name: "Captain's GC".to_string(),
        size: 3,
        action_skills: 1,
        ..Default::default()
    };
    let res_pal = eval_build_core(&[&hoz, &armor], &[&combat_gc], &c_pal, 1);
    assert!(res_pal.has_shield);
    assert!(res_pal.hs_active);
    // hs_slvl = 1 (base) + 3 (all/pal) + 2 (def_skill) + 1 (charm action) = 7
    // skill_def_pct = 25 + 15*6 + 15*2 = 145%
    // base_def = 500 + 300 + 115/4 = 828 -> 828 * 245 / 100 = 2028
    assert_eq!(res_pal.defense, 2028);
    // hs_block(7) = 10 + (30 * ((770 / 13) = 59)) / 100 = 27
    // shield_block = 52 + 30 (Pal) + 27 = 109 -> (109 * 100) / 170 = 64%
    assert_eq!(res_pal.block_pct, 64);
    assert_eq!(res_pal.fbr, 90);
    assert_eq!((res_pal.fbr_bp, res_pal.fbr_frames), (86, 1));
    // Caster Paladin (e.g. Hammerdin) also receives +Combat charm bonus to Holy Shield.
    let c_pal_caster = BuildConstraints {
        offense: OffenseProfile::Caster,
        ..c_pal.clone()
    };
    let res_pal_caster = eval_build_core(&[&hoz, &armor], &[&combat_gc], &c_pal_caster, 1);
    assert!(res_pal_caster.hs_active);
    assert_eq!(res_pal_caster.defense, res_pal.defense);
    assert_eq!(res_pal_caster.block_pct, res_pal.block_pct);
    // CTH: 2 * (6630 / (6630 + 2028)) * (87 / 172) = 0.7747 -> 77%
    assert_eq!(res_pal.enemy_cth, 77);

    // Without Holy Shield (0 base): 30% FBR uses standard Paladin table (BP 13, 4f); capped at 75% at high Dex.
    let c_no_hs = BuildConstraints {
        character: CharacterStats {
            base_dex: 200,
            ..c_pal.character.clone()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            holy_shield_base_lvl: 0,
            ..c_pal.skills.melee().cloned().unwrap_or_default()
        }),
        ..c_pal.clone()
    };
    let res_no_hs = eval_build_core(&[&hoz, &armor], &[], &c_no_hs, 1);
    assert!(!res_no_hs.hs_active);
    // Total fbr = 90 -> standard Paladin BP 86, 2f; with Armor excluded (fbr=30): BP 13, 4f
    assert_eq!((res_no_hs.fbr_bp, res_no_hs.fbr_frames), (86, 2));
    assert_eq!(res_no_hs.defense, 500 + 300 + 200 / 4);
    assert_eq!(res_no_hs.block_pct, 75);

    // 2H Bow Paladin: has_shield = false -> Holy Shield inactive, block/FBR = 0.
    let bow = mk_test_item("Kuko", "weapon2h", 0, 0, 0, 0, 0);
    let res_bow = eval_build_core(&[&bow, &armor], &[], &c_pal, 1);
    assert!(!res_bow.has_shield);
    assert!(!res_bow.hs_active);
    assert_eq!(res_bow.defense, 300 + 115 / 4);
    assert_eq!(
        (
            res_bow.block_pct,
            res_bow.fbr,
            res_bow.fbr_bp,
            res_bow.fbr_frames
        ),
        (0, 0, 0, 0)
    );

    // 2. Sorceress Cold Armors (Frozen=1, Shiver=2, Chilling=3), FBR table, and enemy_cth clamp [5, 95].
    let mut storm = mk_test_item("Stormshield", "shield", 0, 0, 0, 0, 0);
    storm.stats.defense = 400;
    storm.stats.block_pct = 47; // 22 base + 25 mod -> +20 Sorc = 67%
    storm.stats.fbr = 35; // Sorc BP 27, 6f
    let mut orb = mk_test_item("Orb", "weapon", 0, 0, 2, 0, 0);
    orb.stats.def_skill = 1;
    let c_sorc = BuildConstraints {
        character: CharacterStats {
            char_class: CharClass::Sorceress,
            base_dex: 100,
            char_level: 80,
            ..Default::default()
        },
        target: TargetProfile {
            target_ar: 3000,
            target_lvl: 82,
            ..Default::default()
        },
        skills: SkillModel::Caster(CasterSkillModel {
            cold_armor_kind: 2, // Shiver: 45 + 6*(lvl-1)
            cold_armor_base_lvl: 1,
            ..Default::default()
        }),
        ..Default::default()
    };
    let res_sorc = eval_build_core(&[&storm, &orb], &[], &c_sorc, 1);
    // ca_slvl = 1 + 2 + 1 = 4 -> Shiver ED = 45 + 18 = 63%; base = 425 -> 425*163/100 = 692
    assert_eq!(res_sorc.defense, 692);
    assert_eq!(res_sorc.block_pct, (67 * 85) / 160);
    assert_eq!(
        (res_sorc.fbr, res_sorc.fbr_bp, res_sorc.fbr_frames),
        (35, 27, 6)
    );

    // Clamp checks: huge defense -> 5% hit, tiny defense & huge AR -> 95% hit.
    let mut huge_armor = armor.clone();
    huge_armor.stats.defense = 1_000_000;
    let res_min_cth = eval_build_core(&[&huge_armor], &[], &c_sorc, 1);
    assert_eq!(res_min_cth.enemy_cth, 5);
    let res_max_cth = eval_build_core(
        &[],
        &[],
        &BuildConstraints {
            target: TargetProfile {
                target_ar: 100_000,
                ..c_sorc.target.clone()
            },
            ..c_sorc.clone()
        },
        1,
    );
    assert_eq!(res_max_cth.enemy_cth, 95);

    // Zero hard points in Cold Armor: Snowclash (+2 Chilling Armor via def_skill) unlocks Chilling Armor,
    // while +all_skills / +sorc_skills alone without def_skill gives 0% Cold Armor ED.
    let c_zero_ca = BuildConstraints {
        character: CharacterStats {
            base_dex: 0,
            ..c_sorc.character.clone()
        },
        skills: SkillModel::Caster(CasterSkillModel {
            cold_armor_kind: 3,
            cold_armor_base_lvl: 0,
            ..c_sorc.skills.caster().cloned().unwrap_or_default()
        }),
        ..c_sorc
    };
    let plain_orb = mk_test_item("Plain Orb", "weapon", 0, 0, 2, 0, 0);
    let mut snowclash = mk_test_item("Snowclash", "belt", 0, 0, 0, 0, 0);
    snowclash.stats.defense = 100;
    snowclash.stats.def_skill = 2; // +2 Chilling Armor
    let res_snow = eval_build_core(&[&snowclash, &plain_orb], &[], &c_zero_ca, 1);
    // ca_slvl = 0 + 2 (orb sorc_skills) + 2 (Snowclash) = 4 -> Chilling ED = 60 + 9*3 = 87%
    assert_eq!(res_snow.defense, 187);

    let res_no_snow = eval_build_core(&[&armor, &plain_orb], &[], &c_zero_ca, 1);
    // No Cold Armor hard pts and gear.def_skill == 0 (Armor's +1 all_skills, Orb's +2 sorc_skills): 0% ED
    assert_eq!(res_no_snow.defense, 300);

    // gear_defense includes partial set bonuses for score_eval_summary / socket.py parity.
    let set_bonus = Stats {
        defense: 50,
        ..Default::default()
    };
    let mut set_helm = mk_test_item("Set Helm", "helm", 0, 0, 0, 0, 0);
    set_helm.stats.defense = 100;
    set_helm.set_group = SetId::new(1);
    set_helm.set_item_id = 1;
    set_helm.set_bonuses = vec![(2, set_bonus)];
    let mut set_gloves = mk_test_item("Set Gloves", "gloves", 0, 0, 0, 0, 0);
    set_gloves.stats.defense = 20;
    set_gloves.set_group = SetId::new(1);
    set_gloves.set_item_id = 2;
    let res_set = eval_build_core(&[&set_helm, &set_gloves], &[], &c_zero_ca, 1);
    assert_eq!(res_set.gear_defense, 170);
    assert_eq!(res_set.defense, 170);
}

#[test]
fn test_smite_dps_and_crushing_blow() {
    let mut grief = ItemSpec {
        name: "Grief".into(),
        slot: Slot::Weapon,
        wclass: Some(WeaponClass::OneHandSwing),
        wsm: -30,
        wep_phys_2x: Half::from_raw(999), // ignored by Smite
        can_zeal: true,                   // +380 Damage
        stats: Stats {
            ias: 35,
            flat_phys_2x: Half::from_raw(760),
            flat_fire_2x: Half::from_raw(200), // ignored by Smite
            ed_demon: 350,                     // ignored by Smite
            ed_undead: 200,                    // ignored by Smite
            ds: 20,                            // ignored by Smite
            ar: 500,                           // ignored by Smite
            itd: 1,                            // ignored by Smite
            ..Default::default()
        },
        ..Default::default()
    };
    grief.stats.psn_dps_2x = Half::from_raw(100); // ignored by Smite
    grief.stats.ctc_venom_dps_2x = Half::from_raw(300); // ignored by Smite

    let mut shield = mk_test_item("Sacred Targe", "shield", 0, 0, 1, 0, 0);
    shield.stats.flat_phys_2x = Half::from_raw(92); // 22-70 avg 46
    shield.stats.cb = 50;
    shield.stats.ow = 50;
    shield.stats.action_skill_bonus = 1;
    shield.stats.def_skill = 1;

    let mut armor = mk_test_item("Fortitude", "armor", 0, 0, 0, 0, 0);
    armor.stats.off_ed = 300;
    armor.stats.ctc_decrep_pct = 100;

    let combat_gc = CharmSpec {
        name: "Captain's GC of Maiming".into(),
        size: 3,
        action_skills: 1,
        flat_phys_2x: Half::from_raw(40), // +20 MaxDmg ignored by Smite
        flat_fire_2x: Half::from_raw(100), // ignored by Smite
        ar: 200,                          // ignored by Smite
        ..Default::default()
    };

    let c_champ = BuildConstraints {
        offense: OffenseProfile::Smite,
        mode: SearchMode::Leveling,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 60,
            base_str: 100,
            base_dex: 100,
            use_bo: false,
            ..Default::default()
        },
        target: TargetProfile {
            target_type: TargetType::Champion,
            target_hp: 10_000,
            targets: 1,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_hits: vec![1],
            action_ed: vec![15, 30, 45, 60],
            aura_ed: vec![50, 67, 84],
            aura_ias: vec![14, 18, 22],
            aura_hit_dmg: vec![999.0, 999.0],   // ignored by Smite
            aura_pulse_dps: vec![999.0, 999.0], // ignored by Smite
            holy_shield_base_lvl: 19,
            ..Default::default()
        }),
        ..Default::default()
    };

    let res_champ = eval_build_core(&[&grief, &shield, &armor], &[&combat_gc], &c_champ, 1);
    assert_eq!(res_champ.cth, 0);
    assert_eq!(res_champ.ar, 0);
    assert!(!res_champ.used_zeal);
    assert_eq!((res_champ.ias_bp, res_champ.ias_frames), (30, 6));

    // Base phys avg = (760 + 92 + HS_22(133)) / 2 = 492.5
    // eff_action = 1 (all_skills) + 1 (shield Combat) + 1 (charm Combat) = 3 -> Smite ED = 60%
    // ED = 100 (Str) + 60 (Smite@idx3) + 67 (Fanat@idx1) + 300 (Fort) = 527% -> 6.27x
    // Decrep (100% @ cth=1.0) = 1.5x; CB (50% @ f=0.125 champ, 0.25 trash) via geometric TTK.
    let cb_ttk = |non_cb_dps: f64, r: f64, p_cb: f64, f: f64, hp: f64| -> f64 {
        let neg_ln = -p_cb * (-f).ln_1p();
        let r_eff = -(-neg_ln).exp_m1();
        let d = non_cb_dps / r;
        hp * r / ((r_eff * hp / d).ln_1p() / neg_ln)
    };
    let rate = 25.0 / 6.0;
    let eff_rate = OffenseProfile::Smite.effective_rate_with_chill(
        equipped_hand_weapon(&[&grief]),
        30,
        1,
        18,
        false,
        rate,
    );
    let ow_raw_tick = 36.0 * 60.0 - 770.0;
    let ow_champ = (25.0 * ow_raw_tick / 256.0 * 0.5) * (1.0 - 0.5_f64.powf(8.0 * rate));
    let expected_champ_raw = cb_ttk(
        492.5 * 6.27 * 1.5 * rate + ow_champ,
        rate,
        0.5,
        0.125,
        10_000.0,
    );
    let expected_champ = cb_ttk(
        492.5 * 6.27 * 1.5 * eff_rate + ow_champ,
        eff_rate,
        0.5,
        0.125,
        10_000.0,
    );
    assert!((res_champ.raw_dps - expected_champ_raw).abs() < 1e-6);
    assert!((res_champ.dps - expected_champ).abs() < 1e-6);

    // Adding CBF removes the chill penalty so Smite raw_dps == dps.
    let cbf_ring = ItemSpec {
        name: "Raven Frost".into(),
        slot: Slot::Ring,
        stats: Stats {
            cbf: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    let res_champ_cbf = eval_build_core(
        &[&grief, &shield, &armor, &cbf_ring],
        &[&combat_gc],
        &c_champ,
        1,
    );
    assert!((res_champ_cbf.raw_dps - res_champ_cbf.dps).abs() < 1e-6);
    assert!((res_champ_cbf.dps - expected_champ_raw).abs() < 1e-6);

    // Trash target doubles CB fraction (0.25) and OW target multiplier (1.0).
    let c_trash = BuildConstraints {
        target: TargetProfile {
            target_type: TargetType::Trash,
            ..c_champ.target.clone()
        },
        ..c_champ
    };
    let res_trash = eval_build_core(&[&grief, &shield, &armor], &[&combat_gc], &c_trash, 1);
    let ow_trash = (25.0 * ow_raw_tick / 256.0 * 1.0) * (1.0 - 0.5_f64.powf(8.0 * rate));
    let expected_trash = cb_ttk(
        492.5 * 6.27 * 1.5 * eff_rate + ow_trash,
        eff_rate,
        0.5,
        0.25,
        10_000.0,
    );
    assert!((res_trash.dps - expected_trash).abs() < 1e-6);
}

#[test]
fn test_paladin_caster_spell_aura_dps_and_holy_shield() {
    let weapon = ItemSpec {
        name: "Spirit Sword".into(),
        slot: Slot::Weapon,
        stats: Stats {
            all_skills: 2,
            fcr: 35,
            ..Default::default()
        },
        ..Default::default()
    };
    let shield = ItemSpec {
        name: "Spirit ST".into(),
        slot: Slot::Shield,
        stats: Stats {
            all_skills: 2,
            fcr: 35,
            block_pct: 60,
            defense: 150,
            ..Default::default()
        },
        ..Default::default()
    };
    let ammy = ItemSpec {
        name: "FCR Ammy".into(),
        slot: Slot::Amulet, // total 125 FCR -> 9f cast, 6f action
        stats: Stats {
            fcr: 55,
            ..Default::default()
        },
        ..Default::default()
    };
    let combat_gc = CharmSpec {
        name: "Combat GC".into(),
        size: 3,
        action_skills: 1,
        ..Default::default()
    };
    let off_gc = CharmSpec {
        name: "Offensive GC".into(),
        size: 3,
        aura_skills: 1,
        ..Default::default()
    };
    let c = BuildConstraints {
        mode: SearchMode::Leveling,
        offense: OffenseProfile::Caster,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 75,
            base_dex: 150,
            ..Default::default()
        },
        target: TargetProfile {
            targets: 2,
            ..Default::default()
        },
        skills: SkillModel::Caster(CasterSkillModel {
            holy_shield_base_lvl: 1,
            defiance_base_lvl: 1,
            // Indexed by all_skills + class_skills + action_skill_bonus (0..=6)
            spell_dmg: vec![100.0, 110.0, 120.0, 130.0, 140.0, 150.0, 160.0],
            // Indexed by all_skills + class_skills + aura_skill_bonus (0..=6)
            spell_aura_mult: vec![2.0, 2.1, 2.2, 2.3, 2.4, 2.5, 2.6],
            spell_is_aoe: true,
            spell_cooldown_frames: 0,
            ..Default::default()
        }),
        ..Default::default()
    };
    // all_skills = 4, action_skills = 1 -> eff_spell = 5 (150.0)
    // all_skills = 4, aura_skills = 1 -> eff_aura = 5 (2.5)
    // 125 FCR -> 9f, 2 targets -> 150 * 2.5 * 2 * (25/9)
    let res = eval_build_core(&[&weapon, &shield, &ammy], &[&combat_gc, &off_gc], &c, 1);
    let expected_dps = 150.0 * 2.5 * 2.0 * (25.0 / 9.0);
    assert!((res.dps - expected_dps).abs() < 1e-6);
    assert!(res.hs_active);
    assert_eq!(res.fbr_frames, 2);

    // Cooldown spell (e.g. FoH: 10f cooldown -> cycle = max(9, 6 + 10) = 16f)
    let mut c_cd = c.clone();
    if let SkillModel::Caster(ref mut m) = c_cd.skills {
        m.spell_cooldown_frames = 10;
        m.spell_aura_mult.clear();
        m.spell_is_aoe = false;
    }
    let res_cd = eval_build_core(&[&weapon, &shield, &ammy], &[&combat_gc, &off_gc], &c_cd, 1);
    let expected_cd_dps = 150.0 * 1.0 * 1.0 * (25.0 / 16.0);
    assert!((res_cd.dps - expected_cd_dps).abs() < 1e-6);
}

#[test]
fn test_enemy_conviction_ele_res_and_defense() {
    let shield = ItemSpec {
        name: "Herald of Zakarum".into(),
        slot: Slot::Shield,
        stats: Stats {
            defense: 500,
            fr: 200,
            lr: 200,
            cr: 200,
            pr: 150,
            ..Default::default()
        },
        ..Default::default()
    };
    let armor = ItemSpec {
        name: "Armor".into(),
        slot: Slot::Armor,
        stats: Stats {
            defense: 500,
            ..Default::default()
        },
        ..Default::default()
    };
    // Hell (-100) + Conviction Lv20 (-125 ele res, -90% skill_armor_percent), no Holy Shield:
    // FR/LR/CR = -100 - 125 + 200 = -25; PR = -100 + 150 = +50 (Conviction does NOT reduce PR!)
    // base_def = 500 + 500 + 0 = 1000; net_def_pct = 100 - 90 = 10% -> defense = 100.
    let c_no_hs = BuildConstraints {
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 90,
            base_hell_res: -100,
            enemy_ele_res_penalty: -125,
            enemy_def_pct: -90,
            ..Default::default()
        },
        target: TargetProfile {
            target_ar: 2000,
            target_lvl: 110,
            ..Default::default()
        },
        ..Default::default()
    };
    let res_no_hs = eval_build_core(&[&shield, &armor], &[], &c_no_hs, 1);
    assert_eq!((res_no_hs.fr, res_no_hs.lr, res_no_hs.cr), (-25, -25, -25));
    assert_eq!(res_no_hs.pr, 50);
    assert_eq!(res_no_hs.pr_raw, 50);
    assert_eq!(res_no_hs.defense, 100);

    // With Holy Shield slvl 1 (+25% def) + Defiance blvl 2 (+30% def) = +55% skill_def_pct:
    // Stacks additively with Conviction -90% -> 100 + 55 - 90 = 65% -> defense = 650.
    let mut c_hs = c_no_hs.clone();
    c_hs.skills = SkillModel::Melee(MeleeSkillModel {
        holy_shield_base_lvl: 1,
        defiance_base_lvl: 2,
        ..Default::default()
    });
    let res_hs = eval_build_core(&[&shield, &armor], &[], &c_hs, 1);
    assert_eq!(res_hs.defense, 650);
    assert!(res_hs.enemy_cth < res_no_hs.enemy_cth);
}

#[test]
fn test_act2_merc_jab_breakpoints_vit_defiance_survival_and_auras() {
    use crate::dps::{HandWeapon, WeaponClass};
    use crate::search::optimize_builds_core;
    use crate::types::{SearchMode, merc_aura};

    // Verify exact D2R Act 2 Merc Jab breakpoints for Thresher (WSM -10) and Great Poleaxe (WSM 0).
    let thresher = HandWeapon {
        wclass: WeaponClass::TwoHandThrust,
        wsm: -10,
        phys_2x: Half::from_whole(100),
        str_pct: 100,
        dex_pct: 0,
        can_zeal: true,
        splash_fire: false,
        splash_fire_2x: Half::ZERO,
    };
    for (ias, exp_bp, exp_frames) in [
        (0, 0, 13),
        (7, 0, 13),
        (8, 8, 12),
        (22, 22, 11),
        (42, 42, 10),
        (75, 75, 9),
        (142, 142, 8),
    ] {
        let (rate, bp, frames, _, _) =
            OffenseProfile::Jab.attack_rate_and_frames(thresher, ias, 2, 0);
        assert_eq!((bp, frames), (exp_bp, exp_frames), "Thresher IAS {ias}");
        assert!((rate - 50.0 / f64::from(exp_frames)).abs() < 1e-9);
    }

    let gpa = HandWeapon { wsm: 0, ..thresher };
    for (ias, exp_bp, exp_frames) in [
        (0, 0, 14),
        (9, 9, 13),
        (20, 20, 12),
        (37, 37, 11),
        (63, 63, 10),
        (105, 105, 9),
    ] {
        let (_, bp, frames, _, _) = OffenseProfile::Jab.attack_rate_and_frames(gpa, ias, 2, 0);
        assert_eq!(
            (bp, frames),
            (exp_bp, exp_frames),
            "Great Poleaxe IAS {ias}"
        );
    }

    // Vitality does not grant life to Act 2 mercs; Defiance scales base + gear defense.
    let mut armor = ItemSpec::empty(Slot::Armor);
    armor.name = "Eth Armor".into();
    armor.is_empty = false;
    armor.stats.vit = 30;
    armor.stats.life = 50;
    armor.stats.defense = 1000;

    let mut c = BuildConstraints {
        mode: SearchMode::Survival,
        offense: OffenseProfile::Jab,
        max_charm_slots: 0,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: -100,
        min_lr: -100,
        min_cr: -100,
        min_pr: -100,
        character: CharacterStats {
            char_class: CharClass::Act2Merc,
            char_level: 85,
            base_life: 1500,
            base_str: 180,
            base_dex: 140,
            base_ar: 1500,
            base_defense: 1000,
            base_phys_2x: Half::from_whole(100),
            base_hell_res: 40,
            use_bo: false,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_hits: vec![2; 10],
            action_ed: vec![40; 10],
            action_ar_pct: vec![150; 10],
            defiance_base_lvl: 16,
            ..Default::default()
        }),
        ..Default::default()
    };
    let ev = eval_build_core(&[&armor], &[], &c, 1);
    assert_eq!(ev.life_no_bo, 1550, "Vit must give 0 life to Act 2 merc");
    // base_def = 1000 + 1000 + 140/4 = 2035; Defiance Lv16 = 70 + 150 = +220% -> 2035 * 320 / 100 = 6512
    assert_eq!(ev.defense, 6512);

    // SearchMode::Survival + required_auras constraint picks the Insight weapon over a higher-LL weapon.
    let mut insight = ItemSpec::empty(Slot::Weapon2h);
    insight.name = "Insight".into();
    insight.is_empty = false;
    insight.wsm = -10;
    insight.wclass = Some(WeaponClass::TwoHandThrust);
    insight.wep_phys_2x = Half::from_whole(300);
    insight.wep_str_pct = 100;
    insight.stats.aura_mask = merc_aura::MEDITATION;

    let mut reaper = ItemSpec::empty(Slot::Weapon2h);
    reaper.name = "Reaper's Toll".into();
    reaper.is_empty = false;
    reaper.wsm = -10;
    reaper.wclass = Some(WeaponClass::TwoHandThrust);
    reaper.wep_phys_2x = Half::from_whole(350);
    reaper.wep_str_pct = 100;
    reaper.stats.life_leech = 15;

    let pool = vec![insight.clone(), reaper.clone(), armor.clone()];
    let res_free = optimize_builds_core(&pool, &[], &c).unwrap();
    let free_wep = res_free[0]
        .items
        .iter()
        .find(|it| it.slot == Slot::Weapon2h)
        .unwrap();
    assert_eq!(free_wep.name, "Reaper's Toll");

    c.required_auras = merc_aura::MEDITATION;
    let res_med = optimize_builds_core(&pool, &[], &c).unwrap();
    assert_eq!(res_med.len(), 1);
    let med_wep = res_med[0]
        .items
        .iter()
        .find(|it| it.slot == Slot::Weapon2h)
        .unwrap();
    assert_eq!(med_wep.name, "Insight");

    // Effective leech/sec: high-DPS 6% LL beats low-DPS 13% LL in Survival mode.
    c.required_auras = 0;
    let mut high_dps_low_ll = ItemSpec::empty(Slot::Weapon2h);
    high_dps_low_ll.name = "High DPS 6% LL".into();
    high_dps_low_ll.is_empty = false;
    high_dps_low_ll.wsm = -10;
    high_dps_low_ll.wclass = Some(WeaponClass::TwoHandThrust);
    high_dps_low_ll.wep_phys_2x = Half::from_whole(500);
    high_dps_low_ll.wep_str_pct = 100;
    high_dps_low_ll.stats.life_leech = 6;

    let mut low_dps_high_ll = ItemSpec::empty(Slot::Weapon2h);
    low_dps_high_ll.name = "Low DPS 13% LL".into();
    low_dps_high_ll.is_empty = false;
    low_dps_high_ll.wsm = 0;
    low_dps_high_ll.wclass = Some(WeaponClass::TwoHandThrust);
    low_dps_high_ll.wep_phys_2x = Half::from_whole(120);
    low_dps_high_ll.wep_str_pct = 100;
    low_dps_high_ll.stats.life_leech = 13;

    let res_leech =
        optimize_builds_core(&[high_dps_low_ll, low_dps_high_ll, armor.clone()], &[], &c).unwrap();
    let best_wep = res_leech[0]
        .items
        .iter()
        .find(|it| it.slot == Slot::Weapon2h)
        .unwrap();
    assert_eq!(best_wep.name, "High DPS 6% LL");
    assert!(res_leech[0].leech_hps > res_leech[1].leech_hps);

    // Slows Target % and CBF are weighted in Survival sustain score.
    let mut kelpie = ItemSpec::empty(Slot::Weapon2h);
    kelpie.name = "Kelpie Snare".into();
    kelpie.is_empty = false;
    kelpie.wsm = 0;
    kelpie.wclass = Some(WeaponClass::TwoHandThrust);
    kelpie.wep_phys_2x = Half::from_whole(250);
    kelpie.wep_str_pct = 100;
    kelpie.stats.life_leech = 6;
    kelpie.stats.slow_target_pct = 75;

    let mut plain_wep = kelpie.clone();
    plain_wep.name = "Plain Pike".into();
    plain_wep.stats.slow_target_pct = 0;

    let mut cbf_armor = armor.clone();
    cbf_armor.name = "Duriel's Shell".into();
    cbf_armor.stats.cbf = 1;

    let mut res_def =
        optimize_builds_core(&[kelpie, plain_wep, armor, cbf_armor], &[], &c).unwrap();
    let top = res_def.remove(0);
    assert_eq!(top.slow_target_pct, 75);
    assert!(top.cbf);
}

#[test]
fn test_boss_phys_res_block_and_hireling_dmg_mult() {
    let mut wep = ItemSpec::empty(Slot::Weapon2h);
    wep.name = "Boss Pike".into();
    wep.is_empty = false;
    wep.wsm = 0;
    wep.wclass = Some(WeaponClass::TwoHandThrust);
    wep.wep_phys_2x = Half::from_whole(200);
    wep.wep_str_pct = 100;
    wep.stats.life_leech = 10;

    let base_c = BuildConstraints {
        mode: SearchMode::Power,
        offense: OffenseProfile::Jab,
        character: CharacterStats {
            char_class: CharClass::Act2Merc,
            char_level: 89,
            base_str: 200,
            base_dex: 160,
            base_ar: 1700,
            base_hell_res: 56,
            ..CharacterStats::default()
        },
        target: TargetProfile {
            targets: 1,
            target_type: TargetType::Boss,
            target_def: 0,
            target_lvl: 99,
            target_hp: 100_000,
            leech_eff_pct: 7,
            target_phys_res: 0,
            target_block_pct: 0,
            boss_dmg_mult_pct: 100,
            ..TargetProfile::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_ed: vec![0; 5],
            action_hits: vec![2; 5],
            action_ar_pct: vec![100; 5],
            ..MeleeSkillModel::default()
        }),
        ..BuildConstraints::default()
    };

    let hw = equipped_hand_weapon(&[&wep]);
    let base_sum = eval_build_summary(wep.stats, 0, hw, false, &[], &base_c);

    // 1. Hell hireling-vs-boss 25% penalty scales physical DPS and leech to 25%.
    let mut c_boss25 = base_c.clone();
    c_boss25.target.boss_dmg_mult_pct = 25;
    let sum_25 = eval_build_summary(wep.stats, 0, hw, false, &[], &c_boss25);
    assert!((sum_25.phys_dps / base_sum.phys_dps - 0.25).abs() < 1e-6);
    assert!((sum_25.leech_hps / base_sum.leech_hps - 0.25).abs() < 1e-6);

    // 2. Baal-like 50% PR + 55% Block + 25% hireling penalty -> 0.25 * 0.50 * 0.45 = 0.05625x.
    let mut c_baal = c_boss25.clone();
    c_baal.target.target_phys_res = 50;
    c_baal.target.target_block_pct = 55;
    let sum_baal = eval_build_summary(wep.stats, 0, hw, false, &[], &c_baal);
    assert!((sum_baal.phys_dps / base_sum.phys_dps - 0.25 * 0.50 * 0.45).abs() < 1e-6);
    assert_eq!(sum_baal.cth, base_sum.cth); // CTH reports AR-vs-Def before block

    // 3. Crushing Blow is exempt from boss_dmg_mult_pct (25%), so under geometric TTK it
    // preserves a much larger fraction of DPS than the 0.25x physical hit penalty, while still
    // being reduced by 50% PR and 55% Block.
    let mut cb_stats = wep.stats;
    cb_stats.cb = 100;
    let sum_cb_base = eval_build_summary(cb_stats, 0, hw, false, &[], &base_c);
    let sum_cb_25 = eval_build_summary(cb_stats, 0, hw, false, &[], &c_boss25);
    assert!(sum_cb_base.dps > base_sum.dps);
    assert!(sum_cb_25.dps > sum_25.dps * 5.0);
    assert!(sum_cb_25.dps / sum_cb_base.dps > 0.65);

    // 4. Decrepify (-50% PR) raises both physical DPS and CB against 50% PR Baal.
    let mut dec_stats = cb_stats;
    dec_stats.ctc_decrep_pct = 33;
    let sum_baal_cb = eval_build_summary(cb_stats, 0, hw, false, &[], &c_baal);
    let sum_baal_dec = eval_build_summary(dec_stats, 0, hw, false, &[], &c_baal);
    assert!(sum_baal_dec.phys_dps > sum_baal_cb.phys_dps * 1.9);
    assert!(sum_baal_dec.dps > sum_baal_cb.dps * 1.9);
}

#[test]
fn test_cb_ttk_uber_mephisto_grief_vs_kingslayer_and_edge_cases() {
    let base_c = BuildConstraints {
        offense: OffenseProfile::Smite,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 89,
            base_str: 103,
            base_dex: 150,
            use_bo: false,
            ..Default::default()
        },
        target: TargetProfile {
            targets: 1,
            target_type: TargetType::Boss,
            target_hp: 650_000,
            target_phys_res: 20,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_hits: vec![1],
            action_ed: vec![15, 30, 45, 60, 75, 90], // Smite lv1..6
            aura_ed: vec![50, 67, 84, 101],          // Fanat lv1..4
            aura_ias: vec![14, 18, 20, 23],
            holy_shield_base_lvl: 10,
            ..Default::default()
        }),
        ..Default::default()
    };
    let pb = HandWeapon {
        wclass: WeaponClass::OneHandSwing,
        wsm: -30,
        ..HandWeapon::empty()
    };
    // Kingslayer (103% raw CB clamped to 100%, 50% OW, STR+61 -> 164 total, ST 46 + HS14 36.5)
    let kingslayer_103 = Stats {
        all_skills: 3,
        action_skill_bonus: 1,
        def_skill: 1,
        str_bonus: 61,
        ias: 45,
        cb: 103,
        ow: 50,
        cbf: 1,
        flat_phys_2x: Half::from_raw(92),
        ..Default::default()
    };
    let mut kingslayer_100 = kingslayer_103;
    kingslayer_100.cb = 100;
    let ks_103 = eval_build_summary(kingslayer_103, 3, pb, true, &[], &base_c);
    let ks_100 = eval_build_summary(kingslayer_100, 3, pb, true, &[], &base_c);
    // Clamping: 103% CB must produce identical DPS to 100% CB.
    assert!((ks_103.dps - ks_100.dps).abs() < 1e-9);
    // Exact TTK on 650k HP / 20% PR is ~50.42 continuous hits (~53.7k DPS).
    assert!((ks_100.dps - 53_710.0).abs() < 150.0, "got {}", ks_100.dps);

    // Grief (+389 flat dmg -> 778 in 2x, 60% CB, 10% OW, STR+99 -> 202 total) beats Kingslayer.
    let grief_60 = Stats {
        all_skills: 3,
        action_skill_bonus: 1,
        def_skill: 1,
        str_bonus: 99,
        ias: 66,
        cb: 60,
        ow: 10,
        cbf: 1,
        flat_phys_2x: Half::from_raw(92 + 778),
        ..Default::default()
    };
    let gr = eval_build_summary(grief_60, 3, pb, true, &[], &base_c);
    assert!(
        gr.dps > ks_100.dps,
        "Grief ({}) should beat Kingslayer ({}) on 650k HP / 20% PR",
        gr.dps,
        ks_100.dps
    );

    // Edge cases: target_hp = 0 disables CB; 100% PR with no OW returns 0.0 DPS.
    let mut c_zero_hp = base_c.clone();
    c_zero_hp.target.target_hp = 0;
    let mut s_no_cb = kingslayer_100;
    s_no_cb.cb = 0;
    let z_cb = eval_build_summary(kingslayer_100, 3, pb, true, &[], &c_zero_hp);
    let z_nocb = eval_build_summary(s_no_cb, 3, pb, true, &[], &c_zero_hp);
    assert!((z_cb.dps - z_nocb.dps).abs() < 1e-9);

    let mut c_immune = base_c.clone();
    c_immune.target.target_phys_res = 100;
    let mut s_no_ow = kingslayer_100;
    s_no_ow.ow = 0;
    let imm = eval_build_summary(s_no_ow, 3, pb, true, &[], &c_immune);
    assert_eq!(imm.dps, 0.0);

    // `dps.rs` reports pure combat DPS (wand-cast time and Life Tap gap deaths are modeled
    // in `objective::uber_effective_dps` so `ttk_combat` is not double-taxed).
    let mut c_uber = base_c;
    c_uber.no_life_tap_override = true;
    let wand_only = eval_build_summary(grief_60, 3, pb, true, &[], &c_uber);
    let mut grief_exile = grief_60;
    grief_exile.ctc_lifetap_pct = 15;
    let exile = eval_build_summary(grief_exile, 3, pb, true, &[], &c_uber);
    assert!((wand_only.dps - gr.dps).abs() < 1e-9);
    assert!((exile.dps - gr.dps).abs() < 1e-9);
    assert!((wand_only.raw_dps - gr.raw_dps).abs() < 1e-9);

    // Static Field respects Lightning Immunity (Uber Mephisto LR=110% -> 0 Static gain)
    // and Hell 50% HP cap + LR scaling (LR=75% -> modest top-50% gain only).
    let mut c_meph_lr = c_uber;
    c_meph_lr.target.target_light_res = 110;
    let mut s_static = kingslayer_100;
    s_static.ctc_static_pct = 7;
    let no_st_imm = eval_build_summary(kingslayer_100, 3, pb, true, &[], &c_meph_lr);
    let st_imm = eval_build_summary(s_static, 3, pb, true, &[], &c_meph_lr);
    assert!((st_imm.dps - no_st_imm.dps).abs() < 1e-9);

    let mut c_diablo_lr = c_meph_lr;
    c_diablo_lr.target.target_light_res = 75;
    let no_st_75 = eval_build_summary(kingslayer_100, 3, pb, true, &[], &c_diablo_lr);
    let st_75 = eval_build_summary(s_static, 3, pb, true, &[], &c_diablo_lr);
    assert!(st_75.dps > no_st_75.dps);
    assert!(st_75.dps < no_st_75.dps * 1.05);
}

#[test]
fn test_prayer_cure_insight_triple_synergy_sustain() {
    use crate::types::merc_aura;

    let mut insight = ItemSpec::empty(Slot::Weapon2h);
    insight.name = "Insight (Thresher)".into();
    insight.is_empty = false;
    insight.req_str = 152;
    insight.wsm = -10;
    insight.wclass = Some(WeaponClass::TwoHandThrust);
    insight.wep_phys_2x = Half::from_whole(220);
    insight.wep_str_pct = 100;
    insight.stats.aura_mask = merc_aura::MEDITATION;

    let mut plain_polearm = ItemSpec::empty(Slot::Weapon2h);
    plain_polearm.name = "Plain Thresher".into();
    plain_polearm.is_empty = false;
    plain_polearm.req_str = 152;
    plain_polearm.wsm = -10;
    plain_polearm.wclass = Some(WeaponClass::TwoHandThrust);
    plain_polearm.wep_phys_2x = Half::from_whole(220);
    plain_polearm.wep_str_pct = 100;

    let mut cure = ItemSpec::empty(Slot::Helm);
    cure.name = "Cure".into();
    cure.is_empty = false;
    cure.stats.aura_mask = merc_aura::CLEANSING;
    cure.stats.clr_pct = 39;
    cure.stats.pr = 50;

    let mut duriels = ItemSpec::empty(Slot::Armor);
    duriels.name = "Duriel's Shell".into();
    duriels.is_empty = false;
    duriels.stats.str_bonus = 15;
    duriels.stats.cbf = 1;
    duriels.stats.life = 62;
    duriels.stats.defense = 610;
    duriels.stats.fr = 20;
    duriels.stats.lr = 20;
    duriels.stats.cr = 50;
    duriels.stats.pr = 20;

    let mut treachery = ItemSpec::empty(Slot::Armor);
    treachery.name = "Treachery".into();
    treachery.is_empty = false;
    treachery.stats.ias = 45;
    treachery.stats.pdr_pct = 15;
    treachery.stats.defense = 250;
    treachery.stats.fr = 60;
    treachery.stats.lr = 60;
    treachery.stats.cr = 90;
    treachery.stats.pr = 60;

    let c = BuildConstraints {
        mode: SearchMode::Survival,
        offense: OffenseProfile::Jab,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: -100,
        min_lr: -100,
        min_cr: -100,
        min_pr: -100,
        max_charm_slots: 0,
        required_auras: merc_aura::CLEANSING,
        character: CharacterStats {
            char_class: CharClass::Act2Merc,
            char_level: 62,
            base_life: 1105,
            base_str: 150,
            base_dex: 119,
            base_ar: 884,
            base_defense: 780,
            // Overcapped base res so this test isolates Prayer+Cure+Insight sustain vs 15% PDR
            // rather than Conviction/LR overcap between Duriel's (+20@) and Treachery (+60@).
            base_hell_res: 135,
            ..CharacterStats::default()
        },
        target: TargetProfile {
            targets: 5,
            target_type: TargetType::Champion,
            target_def: 600,
            target_lvl: 64,
            target_hp: 5000,
            leech_eff_pct: 25,
            ..TargetProfile::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_ed: vec![39; 5],
            action_hits: vec![2; 5],
            action_ar_pct: vec![172; 5],
            has_aura: true,
            // Lv15 Prayer = 8.0 HP/s base (16 with Cure, 24 with Cure + Insight)
            aura_heal_hps: vec![8.0; 5],
            ..MeleeSkillModel::default()
        }),
        ..BuildConstraints::default()
    };

    let mut pool = vec![insight, plain_polearm, cure, duriels, treachery];
    let res = crate::optimize_builds_core(&pool, &[], &c).unwrap();
    assert!(!res.is_empty());
    let top = &res[0];
    assert_eq!(top.regen_hps, 24.0);
    assert!(top.items.iter().any(|it| it.name == "Insight (Thresher)"));
    assert!(top.items.iter().any(|it| it.name == "Duriel's Shell"));

    // Also verify with required_auras == 0 so both CLEANSING and MEDITATION rely on
    // Stats::for_mode's Prayer synergy retention.
    let mut c_unreq = c.clone();
    c_unreq.required_auras = 0;
    let mut plain_helm = ItemSpec::empty(Slot::Helm);
    plain_helm.name = "Plain Crown".into();
    plain_helm.is_empty = false;
    plain_helm.stats.pr = 50;
    pool.push(plain_helm);
    let res_unreq = crate::optimize_builds_core(&pool, &[], &c_unreq).unwrap();
    assert!(!res_unreq.is_empty());
    assert_eq!(res_unreq[0].regen_hps, 24.0);
    assert!(res_unreq[0].items.iter().any(|it| it.name == "Cure"));
    assert!(
        res_unreq[0]
            .items
            .iter()
            .any(|it| it.name == "Insight (Thresher)")
    );
}

#[test]
fn required_gear_flags_enforces_selection_and_preserves_dominance() {
    const FLAG_A: u32 = 1 << 0;
    const FLAG_B: u32 = 1 << 1;

    let mut ring_plain = ItemSpec::empty(Slot::Ring);
    ring_plain.name = "SoJ".into();
    ring_plain.is_empty = false;
    ring_plain.stats.all_skills = 1;
    ring_plain.stats.fr = 30;
    ring_plain.stats.lr = 30;
    ring_plain.stats.cr = 30;

    let mut ring_flag = ItemSpec::empty(Slot::Ring);
    ring_flag.name = "Flag Ring".into();
    ring_flag.is_empty = false;
    ring_flag.stats.gear_flags = FLAG_A;

    let mut armor_flag = ItemSpec::empty(Slot::Armor);
    armor_flag.name = "Flag Armor".into();
    armor_flag.is_empty = false;
    armor_flag.stats.gear_flags = FLAG_B;

    let mut c = BuildConstraints {
        min_fcr: 0,
        min_fhr: 0,
        min_fr: -100,
        min_lr: -100,
        min_cr: -100,
        min_pr: -100,
        required_flags: FLAG_A,
        ..BuildConstraints::default()
    };

    // Without FLAG_A required, Flag Ring would be dominated by SoJ; with required_flags, it must win.
    let pool = vec![ring_plain.clone(), ring_flag.clone(), armor_flag.clone()];
    let res = crate::optimize_builds_core(&pool, &[], &c).unwrap();
    assert!(!res.is_empty());
    assert_eq!(res[0].gear_flags & FLAG_A, FLAG_A);
    assert!(res[0].items.iter().any(|it| it.name == "Flag Ring"));

    // Requiring both FLAG_A and FLAG_B selects both items across slots.
    c.required_flags = FLAG_A | FLAG_B;
    let res_both = crate::optimize_builds_core(&pool, &[], &c).unwrap();
    assert!(!res_both.is_empty());
    assert_eq!(res_both[0].gear_flags & (FLAG_A | FLAG_B), FLAG_A | FLAG_B);

    // Requiring a flag absent from all items yields empty results via UB pruning.
    c.required_flags = 1 << 5;
    let res_none = crate::optimize_builds_core(&pool, &[], &c).unwrap();
    assert!(res_none.is_empty());

    // When not required, Stats::for_mode zeroes gear_flags so dominance pruning stays tight.
    c.required_flags = 0;
    assert_eq!(ring_flag.stats.for_mode(&c).gear_flags, 0);
}

#[test]
fn non_smite_melee_applies_aura_ed_and_ias() {
    let wep = ItemSpec {
        name: "Test Sword".into(),
        slot: Slot::Weapon,
        wclass: Some(WeaponClass::OneHandSwing),
        wsm: 0,
        can_zeal: true,
        wep_phys_2x: Half::from_raw(200), // 100 avg phys
        stats: Stats {
            cbf: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    let base_constraints = |offense, aura_ed, aura_ias| BuildConstraints {
        offense,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 80,
            base_str: 100,
            base_dex: 100,
            use_bo: false,
            ..Default::default()
        },
        target: TargetProfile {
            target_type: TargetType::Champion,
            target_hp: 10_000,
            target_def: 1000,
            targets: 1,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_hits: vec![5],
            action_ed: vec![0],
            aura_ed,
            aura_ias,
            ..Default::default()
        }),
        ..Default::default()
    };

    for offense in [OffenseProfile::Zeal, OffenseProfile::Melee] {
        let no_aura = eval_build_core(
            &[&wep],
            &[],
            &base_constraints(offense, vec![0], vec![0]),
            1,
        );
        let ed_only = eval_build_core(
            &[&wep],
            &[],
            &base_constraints(offense, vec![200], vec![0]),
            1,
        );
        // Base ED = 0% (1.0x); with +200% aura_ed -> 3.0x (exact 3x phys DPS).
        assert!(
            (ed_only.dps / no_aura.dps - 3.0).abs() < 1e-6,
            "expected 3x DPS from +200% aura_ed for {offense:?}: no_aura={}, ed_only={}",
            no_aura.dps,
            ed_only.dps
        );
        assert_eq!(ed_only.ias_frames, no_aura.ias_frames);

        let with_ias = eval_build_core(
            &[&wep],
            &[],
            &base_constraints(offense, vec![200], vec![35]),
            1,
        );
        assert!(
            with_ias.ias_frames < ed_only.ias_frames,
            "expected faster frames from aura_ias for {offense:?}: with_ias={}, ed_only={}",
            with_ias.ias_frames,
            ed_only.ias_frames
        );
        assert!(with_ias.dps > ed_only.dps);
    }

    // Exact Zeal rollback frames/BP and additive ED stacking (excluding flat fire/psn),
    // plus independent clamping across mismatched aura_ed (len 3) and aura_ias (len 1).
    let bonus_ring = ItemSpec {
        name: "Aura Ring".into(),
        slot: Slot::Ring,
        stats: Stats {
            aura_skill_bonus: 5, // clamps aura_ed@idx2 (250) and aura_ias@idx0 (35)
            off_ed: 50,
            flat_fire_2x: Half::from_raw(200),
            ..Default::default()
        },
        ..Default::default()
    };
    let mut stack_c = base_constraints(OffenseProfile::Zeal, vec![100, 175, 250], vec![35]);
    if let SkillModel::Melee(ref mut m) = stack_c.skills {
        m.action_ed = vec![100];
    }
    let stack_base = eval_build_core(&[&wep], &[], &stack_c, 1);
    let stack_ring = eval_build_core(&[&wep, &bonus_ring], &[], &stack_c, 1);
    // OneHandSwing: action_frame=7, frames_per_dir=15, WSM=0, IAS=0, skill_eias=35 -> speed=345:
    // f_rollback = ceil(256*7/345) = 6, f_last = ceil(256*15/345) - 1 = 11, ias_bp = 0.
    assert_eq!(stack_ring.ias_frames, 6);
    assert_eq!(stack_ring.ias_last_frames, 11);
    assert_eq!(stack_ring.ias_bp, 0);
    // Additive ED: base = 100 (action) + 100 (aura@0) = 200% (3.0x);
    // with ring = 100 (action) + 250 (aura@clamped 2) + 50 (off_ed) = 400% (5.0x).
    // Flat fire dmg is unaffected by ED: 100 avg phys + 100 avg fire.
    let expected_ratio = (100.0 * 5.0 + 100.0) / (100.0 * 3.0);
    assert!(
        (stack_ring.dps / stack_base.dps - expected_ratio).abs() < 1e-6,
        "expected additive ED ratio {expected_ratio}, got {}",
        stack_ring.dps / stack_base.dps
    );
}

#[test]
fn test_cth_level_factor_and_itd() {
    let wep = ItemSpec {
        name: "Test Sword".into(),
        slot: Slot::Weapon,
        wclass: Some(WeaponClass::OneHandSwing),
        wep_phys_2x: Half::from_whole(100),
        wep_str_pct: 100,
        can_zeal: true,
        ..Default::default()
    };
    let hw = equipped_hand_weapon(&[&wep]);

    let make_c = |clvl: i32, mlvl: i32, tdef: i32, ttype: TargetType| BuildConstraints {
        mode: SearchMode::Leveling,
        offense: OffenseProfile::Melee,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: clvl,
            base_ar: 2000,
            base_dex: 3, // 5*3 - 15 = 0 dex AR -> total_ar = 2000
            ..Default::default()
        },
        target: TargetProfile {
            targets: 1,
            target_type: ttype,
            target_def: tdef,
            target_lvl: mlvl,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_hits: vec![1],
            ..Default::default()
        }),
        ..Default::default()
    };

    // Equal level (clvl == mlvl == 85): 2*85/(85+85) = 1.0 -> 2000/(2000+2000) = 50%.
    let c_eq = make_c(85, 85, 2000, TargetType::Boss);
    let s_eq = eval_build_summary(Stats::default(), 0, hw, false, &[], &c_eq);
    assert_eq!(s_eq.cth, 50);

    // Lower clvl vs Uber (clvl=85, mlvl=110): 2*85/195 * 0.5 = 43.59% -> 44%.
    let c_uber = make_c(85, 110, 2000, TargetType::Boss);
    let s_uber = eval_build_summary(Stats::default(), 0, hw, false, &[], &c_uber);
    assert_eq!(s_uber.cth, 44);
    assert!(s_uber.dps < s_eq.dps);

    // Higher clvl vs Hell Andy (clvl=90, mlvl=75): 2*90/165 * 0.5 = 54.55% -> 55%.
    let c_andy = make_c(90, 75, 2000, TargetType::Boss);
    let s_andy = eval_build_summary(Stats::default(), 0, hw, false, &[], &c_andy);
    assert_eq!(s_andy.cth, 55);
    assert!(s_andy.dps > s_eq.dps);

    // ITD vs Trash with clvl < mlvl (clvl=70, mlvl=85): 2*70/155 = 90.32% -> 90% (not 95%).
    let c_itd = make_c(70, 85, 5000, TargetType::Trash);
    let itd_stats = Stats {
        itd: 1,
        ..Default::default()
    };
    let s_itd = eval_build_summary(itd_stats, 0, hw, false, &[], &c_itd);
    assert_eq!(s_itd.cth, 90);

    // target_lvl == 0 defaults to lvl_mult = 1.0 (equal-level fallback).
    let c_zero = make_c(85, 0, 2000, TargetType::Boss);
    let s_zero = eval_build_summary(Stats::default(), 0, hw, false, &[], &c_zero);
    assert_eq!(s_zero.cth, 50);
}

#[test]
fn test_cold_pierce_applies_full_value_against_non_immune_and_sundered_targets() {
    let make_blizz_c = |target_cold_res: i32| BuildConstraints {
        mode: SearchMode::Power,
        offense: OffenseProfile::Caster,
        character: CharacterStats {
            char_class: CharClass::Sorceress,
            char_level: 90,
            ..Default::default()
        },
        target: TargetProfile {
            targets: 1,
            target_cold_res,
            ..Default::default()
        },
        skills: SkillModel::Caster(CasterSkillModel {
            blizz_dmg: vec![1000.0; 10],
            cm_base_lvl: 17, // -100% CM pierce (1/5 = -20% vs sundered)
            ..Default::default()
        }),
        ..Default::default()
    };

    // Non-immune target (75% CR) with Lv17 CM (-100%): eff_cr = -25% (1.25x).
    // Adding 5% cold_pierce (Cold Facet) -> eff_cr = -30% (1.30x).
    let c_meph = make_blizz_c(75);
    let base_meph = eval_build_summary(
        Stats::default(),
        0,
        HandWeapon::empty(),
        false,
        &[],
        &c_meph,
    );
    let facet_meph = eval_build_summary(
        Stats {
            cold_pierce: 5,
            ..Default::default()
        },
        0,
        HandWeapon::empty(),
        false,
        &[],
        &c_meph,
    );
    assert!((facet_meph.dps / base_meph.dps - 1.30 / 1.25).abs() < 1e-6);

    // Sundered immune target (100% CR -> 95%): Lv17 CM gives -20% -> eff_cr = 75% (0.25x).
    // Gear -50% cold_pierce (Doom) applies at FULL 100% -> eff_cr = 25% (0.75x = 3x DPS!).
    let c_imm = make_blizz_c(100);
    let sunder_base = eval_build_summary(
        Stats {
            cold_sunder: 1,
            ..Default::default()
        },
        0,
        HandWeapon::empty(),
        false,
        &[],
        &c_imm,
    );
    let sunder_doom = eval_build_summary(
        Stats {
            cold_sunder: 1,
            cold_pierce: 50,
            ..Default::default()
        },
        0,
        HandWeapon::empty(),
        false,
        &[],
        &c_imm,
    );
    assert!((sunder_doom.dps / sunder_base.dps - 3.0).abs() < 1e-6);

    // Without sunder, gear cold_pierce alone cannot break cold immunity.
    let no_sunder = eval_build_summary(
        Stats {
            cold_pierce: 50,
            ..Default::default()
        },
        0,
        HandWeapon::empty(),
        false,
        &[],
        &c_imm,
    );
    assert_eq!(no_sunder.dps, 0.0);
}

#[test]
fn test_elemental_spell_dps_mastery_pierce_and_light_fcr() {
    // Lightning spell (Nova/Lightning) with additive mastery + gear % dmg + gear -ELR + 117% FCR BP.
    let mut c_light = BuildConstraints::default();
    c_light.character.char_class = CharClass::Sorceress;
    c_light.target.target_cold_res = 33;
    c_light.skills = SkillModel::Caster(CasterSkillModel {
        blizz_base_lvl: 0,
        cm_base_lvl: 0,
        spell_dmg: vec![1000.0; 10],
        spell_mastery_pct: vec![200; 10], // +200% Lightning Mastery -> 3.0x base
        spell_element: 2,
        spell_is_aoe: true,
        spell_uses_light_fcr: true,
        ..CasterSkillModel::default()
    });

    // 105% FCR -> 13f for Lightning; 117% FCR -> 12f for Lightning (ratio 13/12).
    let at_105 = eval_build_summary(
        Stats {
            fcr: 105,
            ..Default::default()
        },
        0,
        HandWeapon::empty(),
        false,
        &[],
        &c_light,
    );
    let at_117 = eval_build_summary(
        Stats {
            fcr: 117,
            ..Default::default()
        },
        0,
        HandWeapon::empty(),
        false,
        &[],
        &c_light,
    );
    assert!((at_117.dps / at_105.dps - 13.0 / 12.0).abs() < 1e-6);

    // Gear -35% ELR (Crescent Moon) drops 33% res -> -2% res (1.02x vs 0.67x).
    let with_cm = eval_build_summary(
        Stats {
            fcr: 117,
            cold_pierce: 35,
            ..Default::default()
        },
        0,
        HandWeapon::empty(),
        false,
        &[],
        &c_light,
    );
    assert!((with_cm.dps / at_117.dps - 1.02 / 0.67).abs() < 1e-6);

    // Gear +15% Light Skill Dmg adds to +200% mastery -> 3.15x vs 3.00x (1.05x).
    let with_griff_dmg = eval_build_summary(
        Stats {
            fcr: 117,
            cold_dmg_pct: 15,
            ..Default::default()
        },
        0,
        HandWeapon::empty(),
        false,
        &[],
        &c_light,
    );
    assert!((with_griff_dmg.dps / at_117.dps - 3.15 / 3.00).abs() < 1e-6);

    // Non-Blizzard Cold spell (Frozen Orb): Cold Mastery pierce applies when spell_element == 1.
    let mut c_orb = BuildConstraints::default();
    c_orb.character.char_class = CharClass::Sorceress;
    c_orb.target.target_cold_res = 50;
    c_orb.skills = SkillModel::Caster(CasterSkillModel {
        blizz_base_lvl: 0,
        cm_base_lvl: 17, // -100% CM -> 50 - 100 = -50% (1.50x)
        spell_dmg: vec![500.0; 10],
        spell_element: 1,
        spell_is_aoe: true,
        spell_cooldown_frames: 25,
        ..CasterSkillModel::default()
    });
    let orb_base = eval_build_summary(
        Stats {
            fcr: 105,
            ..Default::default()
        },
        0,
        HandWeapon::empty(),
        false,
        &[],
        &c_orb,
    );
    // 105% FCR -> action_f=5, cycle = max(8, 5+25) = 30f -> 500 * 1.50 * 25 / 30 = 625.0 DPS.
    assert!((orb_base.dps - 625.0).abs() < 1e-6);
}
