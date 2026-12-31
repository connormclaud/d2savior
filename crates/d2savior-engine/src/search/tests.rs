use super::*;
use crate::dps::WeaponClass;
use crate::stats::equipped_hand_weapon;
use crate::types::{
    CasterSkillModel, CharClass, CharacterStats, GearPolicy, Half, MeleeSkillModel, SkillModel,
    TargetProfile, TargetType, mk_test_item as mk_item, test_constraints,
};

#[test]
fn test_optimize_builds_basic() {
    let items = vec![
        mk_item("Spirit Sword", "weapon", 34, 55, 2, 0, 0),
        mk_item("Oculus", "weapon", 30, 0, 3, 20, 50),
        mk_item("Spirit Shield", "shield", 34, 55, 2, 35, 0),
        mk_item("Tiara", "helm", 0, 0, 2, 15, 0),
        mk_item("Que-Hegan", "armor", 20, 20, 1, 0, 0),
        mk_item("Smoke", "armor", 0, 20, 0, 50, 0),
        mk_item("Grim Noose", "amulet", 5, 0, 1, 30, 0),
        mk_item("Credendum", "belt", 0, 0, 0, 45, 0),
        mk_item("Trangs", "gloves", 20, 0, 0, 30, 0),
        mk_item("Aldurs", "boots", 0, 0, 0, 45, 0),
        mk_item("Ring A", "ring", 10, 0, 0, 20, 0),
        mk_item("Ring B", "ring", 10, 0, 0, 20, 0),
    ];
    let charms = vec![
        CharmSpec {
            name: "Balance GC".to_string(),
            size: 3,
            loc: "test".to_string(),
            fhr: 12,
            ..Default::default()
        },
        CharmSpec {
            name: "MF SC".to_string(),
            size: 1,
            loc: "test".to_string(),
            mf: 7,
            ..Default::default()
        },
    ];

    let c_power = BuildConstraints {
        min_pr: 75,
        ..test_constraints()
    };
    let res = optimize_builds_core(&items, &charms, &c_power).unwrap();
    assert!(!res.is_empty());
    assert_eq!(res[0].skills, 9);
    assert!(res[0].fcr >= 105);
    assert!(res[0].fhr >= 86);

    let c_zero_mf = BuildConstraints {
        allow_mf: false,
        ..c_power
    };
    let res0 = optimize_builds_core(&items, &charms, &c_zero_mf).unwrap();
    assert!(!res0.is_empty());
    assert_eq!(res0[0].mf, 0);
    assert_eq!(res0[0].skills, 8);
}

#[test]
fn test_str_dex_requirements() {
    let mut high_dex_wep = mk_item("High Dex Blade", "weapon", 50, 0, 3, 20, 0);
    high_dex_wep.req_dex = 42;
    high_dex_wep.stats.dex_bonus = 15; // self dex cannot equip itself!

    let base_wep = mk_item("Low Dex Wand", "weapon", 30, 0, 1, 20, 0);

    let mut dex_belt = mk_item("Dex Belt", "belt", 0, 0, 0, 20, 0);
    dex_belt.stats.dex_bonus = 20;

    let items = vec![
        high_dex_wep,
        base_wep,
        mk_item("Spirit Shield", "shield", 34, 55, 2, 35, 0),
        mk_item("Tiara", "helm", 0, 0, 2, 20, 0),
        mk_item("Armor", "armor", 20, 40, 1, 40, 0),
        mk_item("Amulet", "amulet", 10, 0, 0, 40, 0),
        dex_belt,
        mk_item("Trangs", "gloves", 20, 0, 0, 30, 0),
        mk_item("Aldurs", "boots", 0, 0, 0, 45, 0),
        mk_item("Ring A", "ring", 10, 0, 0, 20, 0),
        mk_item("Ring B", "ring", 10, 0, 0, 20, 0),
    ];

    // With base_dex = 25 and only +20 Dex from belt (45 >= 42), High Dex Blade IS equippable.
    let c_ok = test_constraints();
    let res_ok = optimize_builds_core(&items, &[], &c_ok).unwrap();
    assert_eq!(res_ok[0].items[0].name, "High Dex Blade");

    // With base_dex = 20 (20 + 20 = 40 < 42), High Dex Blade CANNOT be equipped -> falls back to Low Dex Wand.
    let c_low = BuildConstraints {
        character: CharacterStats {
            base_dex: 20,
            ..c_ok.character.clone()
        },
        ..c_ok
    };
    let res_low = optimize_builds_core(&items, &[], &c_low).unwrap();
    assert_eq!(res_low[0].items[0].name, "Low Dex Wand");
}

#[test]
fn test_mf_charms_do_not_starve_resistances() {
    let mut items = vec![
        mk_item("Spirit Sword", "weapon", 35, 55, 2, 0, 0),
        mk_item("Spirit Shield", "shield", 35, 55, 2, 35, 0),
        mk_item("Tiara", "helm", 20, 0, 2, 20, 0),
        mk_item("Skullder", "armor", 0, 0, 1, 0, 110),
        mk_item("Amulet", "amulet", 10, 0, 1, 30, 0),
        mk_item("Belt", "belt", 0, 0, 0, 30, 0),
        mk_item("Trangs", "gloves", 20, 0, 0, 30, 0),
        mk_item("Aldurs", "boots", 0, 0, 0, 40, 0),
        mk_item("Ring A", "ring", 10, 0, 0, 10, 0),
        mk_item("Ring B", "ring", 10, 0, 0, 10, 0),
    ];
    // Spirit/Trangs/Aldurs lack LR: 35 (shield) + 30 (gloves) + 40 (boots) removed from LR
    // -> gear LR = 20 + 30 + 30 + 10 + 10 = 100 -> -70 + 100 = 30, or keep Spirit LR=25 -> 55 LR (needs +20).
    items[1].stats.lr = 25;
    items[6].stats.lr = 0;
    items[7].stats.lr = 0;

    let mut charms: Vec<CharmSpec> = (0..25)
        .map(|i| CharmSpec {
            name: format!("MF SC {i}"),
            size: 1,
            loc: "stash".to_string(),
            mf: 7,
            ..Default::default()
        })
        .collect();
    charms.push(CharmSpec {
        name: "Amber SC 1".to_string(),
        size: 1,
        loc: "stash".to_string(),
        lr: 11,
        ..Default::default()
    });
    charms.push(CharmSpec {
        name: "Amber SC 2".to_string(),
        size: 1,
        loc: "stash".to_string(),
        lr: 11,
        ..Default::default()
    });

    let c_mf = BuildConstraints {
        min_cr: 50,
        mode: SearchMode::Mf,
        ..test_constraints()
    };
    let res = optimize_builds_core(&items, &charms, &c_mf).unwrap();
    assert!(
        !res.is_empty(),
        "MF charms must not fill all slots before res targets"
    );
    assert!(res[0].lr >= 75);
    // 2 slots for Amber SCs + 21 remaining slots filled with 7% MF SCs = 147 charm MF + 110 Skullder = 257
    assert_eq!(res[0].mf, 257);
}

#[test]
fn test_cold_skiller_charms_count_toward_skills() {
    let items = vec![
        mk_item("Spirit Sword", "weapon", 35, 55, 2, 0, 0),
        mk_item("Spirit Shield", "shield", 35, 55, 2, 35, 0),
        mk_item("Tiara", "helm", 20, 0, 2, 30, 0),
        mk_item("Smoke", "armor", 0, 20, 0, 50, 0),
        mk_item("Amulet", "amulet", 10, 0, 1, 30, 0),
        mk_item("Belt", "belt", 0, 0, 0, 30, 0),
        mk_item("Trangs", "gloves", 20, 0, 0, 30, 0),
        mk_item("Aldurs", "boots", 0, 0, 0, 40, 0),
        mk_item("Ring A", "ring", 10, 0, 0, 20, 0),
        mk_item("Ring B", "ring", 10, 0, 0, 20, 0),
    ];
    // Pool has a plain Cold Skiller (no life/res), a Torch (+3), an Anni (+1), plus plain Life SCs that would otherwise fill all 23 slots.
    let mut charms = vec![
        CharmSpec {
            name: "Chilling GC".to_string(),
            size: 3,
            loc: "stash".to_string(),
            skills: 1,
            ..Default::default()
        },
        CharmSpec {
            name: "Sorc Torch".to_string(),
            size: 2,
            loc: "inv".to_string(),
            fr: 15,
            lr: 15,
            cr: 15,
            pr: 15,
            str_bonus: 15,
            skills: 3,
            ..Default::default()
        },
        CharmSpec {
            name: "Annihilus".to_string(),
            size: 1,
            loc: "inv".to_string(),
            fr: 15,
            lr: 15,
            cr: 15,
            pr: 15,
            str_bonus: 15,
            skills: 1,
            ..Default::default()
        },
        CharmSpec {
            name: "Sparking GC".to_string(),
            size: 3,
            loc: "stash".to_string(),
            life: 40,
            light_skills: 1,
            ..Default::default()
        },
    ];
    for i in 0..25 {
        charms.push(CharmSpec {
            name: format!("Vita SC {i}"),
            size: 1,
            loc: "stash".to_string(),
            life: 20,
            ..Default::default()
        });
    }

    let c_power = BuildConstraints {
        min_pr: 75,
        ..test_constraints()
    };
    let res = optimize_builds_core(&items, &charms, &c_power).unwrap();
    assert!(!res.is_empty());
    // Gear skills = 7, plus Chilling GC (+1), Sorc Torch (+3), Annihilus (+1) = 12
    assert_eq!(res[0].skills, 12);
    assert!(res[0].charms.iter().any(|c| c.name == "Chilling GC"));
    assert!(!res[0].charms.iter().any(|c| c.name == "Sparking GC"));
}

#[test]
fn test_result_and_ring_pair_deduplication_preserves_distinct_slots() {
    let mut ring_plain = mk_item("Ring Plain", "ring", 10, 0, 0, 20, 0);
    let mut ring_soj = mk_item("SoJ", "ring", 0, 0, 1, 0, 0);
    ring_soj.stats.all_skills = 1;
    ring_soj.stats.class_skills = 0;
    ring_soj.stats.mana = 20;
    ring_soj.stats.pct_mana = 25;

    let mut ring_caster = mk_item("Ring Caster", "ring", 0, 0, 1, 0, 0);
    ring_caster.stats.all_skills = 0;
    ring_caster.stats.class_skills = 1;
    ring_caster.stats.mana = 0;
    ring_caster.stats.pct_mana = 0;

    ring_plain.stats.life = 0;
    let items = vec![
        mk_item("Spirit Sword", "weapon", 35, 55, 2, 0, 0),
        mk_item("Spirit Shield", "shield", 35, 55, 2, 35, 0),
        mk_item("Tiara", "helm", 20, 0, 2, 20, 0),
        mk_item("Smoke", "armor", 0, 20, 0, 50, 0),
        mk_item("Amulet A", "amulet", 15, 0, 1, 30, 0),
        mk_item("Amulet B", "amulet", 15, 0, 1, 35, 0),
        mk_item("Belt", "belt", 0, 0, 0, 30, 0),
        mk_item("Trangs", "gloves", 20, 0, 0, 30, 0),
        mk_item("Aldurs", "boots", 0, 0, 0, 40, 0),
        ring_caster,
        ring_soj,
        ring_plain,
    ];

    let c_power = BuildConstraints {
        min_pr: 75,
        ..test_constraints()
    };
    let res = optimize_builds_core(&items, &[], &c_power).unwrap();
    // Distinct amulets and distinct ring pairs must both be preserved across results (limit = 5).
    assert!(res.len() >= 2);
    let amulet_names: HashSet<&str> = res.iter().map(|r| r.items[4].name.as_str()).collect();
    assert!(amulet_names.contains("Amulet A") && amulet_names.contains("Amulet B"));
    // Option #1 must keep SoJ (higher mana_bo & bo_lvl) rather than dropping SoJ during ring-pair dedup against Ring Caster.
    assert!(res[0].items.iter().any(|it| it.name == "SoJ"));
}

#[test]
fn test_bounded_top_results_caps_memory_and_keeps_distinct_top_k() {
    let mut amu_dup1 = mk_item("SameAmu", "amulet", 10, 0, 1, 30, 0);
    amu_dup1.stats.life = 10;
    let mut amu_dup2 = mk_item("SameAmu", "amulet", 10, 0, 1, 30, 0);
    amu_dup2.stats.life = 40;
    let mut amu_best = mk_item("BestAmu", "amulet", 10, 0, 2, 30, 0);
    amu_best.stats.life = 50;
    let mut amu_mid = mk_item("MidAmu", "amulet", 10, 0, 1, 30, 0);
    amu_mid.stats.life = 25;

    let items = vec![
        mk_item("Spirit Sword", "weapon", 35, 55, 2, 0, 0),
        mk_item("Spirit Shield", "shield", 35, 55, 2, 35, 0),
        mk_item("Tiara", "helm", 20, 0, 2, 20, 0),
        mk_item("Smoke", "armor", 0, 20, 0, 50, 0),
        amu_dup1,
        amu_dup2,
        amu_mid,
        amu_best,
        mk_item("Belt", "belt", 0, 0, 0, 30, 0),
        mk_item("Trangs", "gloves", 20, 0, 0, 30, 0),
        mk_item("Aldurs", "boots", 0, 0, 0, 40, 0),
        mk_item("Ring A", "ring", 10, 0, 0, 20, 0),
        mk_item("Ring B", "ring", 10, 0, 0, 20, 0),
    ];

    let c_lim2 = BuildConstraints {
        min_pr: 75,
        limit: 2,
        ..test_constraints()
    };
    let top2 = optimize_builds_core(&items, &[], &c_lim2).unwrap();
    assert_eq!(top2.len(), 2);
    assert_eq!(top2[0].items[4].name, "BestAmu");
    assert_eq!(top2[1].items[4].name, "SameAmu");
    assert_eq!(top2[1].items[4].stats.life, 40);

    let c_unlim = BuildConstraints { limit: 0, ..c_lim2 };
    let all = optimize_builds_core(&items, &[], &c_unlim).unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].items, top2[0].items);
    assert_eq!(all[1].items, top2[1].items);
    assert_eq!(top2[0].evaluated_candidates, 2);
    assert_eq!(all[0].evaluated_candidates, 4);
    assert_eq!(all[2].items[4].name, "MidAmu");
}

#[test]
fn test_max_resistance_cap_allows_above_75_up_to_95() {
    let mut hotspur = mk_item("Hotspur", "boots", 0, 0, 0, 0, 0);
    hotspur.stats.fr = 45;
    hotspur.stats.max_fr = 15;

    let mut guardian = mk_item("Guardian Angel", "armor", 0, 0, 0, 0, 0);
    guardian.stats.max_fr = 15;
    guardian.stats.max_lr = 15;
    guardian.stats.max_cr = 15;
    guardian.stats.max_pr = 15;

    let mut shield = mk_item("Spirit Shield", "shield", 35, 55, 2, 35, 0);
    shield.stats.fr = 0;
    let mut gloves = mk_item("Trangs", "gloves", 20, 0, 0, 30, 0);
    gloves.stats.fr = 0;

    let items = vec![
        mk_item("Spirit Sword", "weapon", 35, 55, 2, 0, 0),
        shield,
        mk_item("Tiara", "helm", 20, 0, 2, 20, 0),
        mk_item("Smoke", "armor", 0, 20, 0, 50, 0),
        guardian,
        mk_item("Amulet", "amulet", 15, 0, 1, 20, 0),
        mk_item("Belt", "belt", 0, 0, 0, 10, 0),
        gloves,
        hotspur,
        mk_item("Ring A", "ring", 10, 0, 0, 20, 0),
        mk_item("Ring B", "ring", 10, 0, 0, 20, 0),
    ];
    // Gear FR with Guardian Angel + Hotspur = 20+20+10+45+20+20 = 135 -> raw 65 (-70 base).
    // 3x Ruby SC (+11 FR each) brings raw FR from 65 -> 76 -> 87 -> 98 (capped at 95).
    let charms = vec![
        CharmSpec {
            name: "Ruby SC 1".to_string(),
            size: 1,
            loc: "stash".to_string(),
            fr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "Ruby SC 2".to_string(),
            size: 1,
            loc: "stash".to_string(),
            fr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "Ruby SC 3".to_string(),
            size: 1,
            loc: "stash".to_string(),
            fr: 11,
            ..Default::default()
        },
    ];

    // Requiring min_fr = 95 forces Hotspur (+15) + Guardian Angel (+15) -> capped at HARD_MAX_RES 95 (not 105).
    let c_max = BuildConstraints {
        min_fr: 95,
        ..test_constraints()
    };
    let res = optimize_builds_core(&items, &charms, &c_max).unwrap();
    assert_eq!(res.len(), 1);
    assert_eq!(res[0].max_fr, 95);
    assert_eq!(res[0].fr_raw, 98);
    assert_eq!(res[0].fr, 95);
    assert_eq!(res[0].max_lr, 90);
    assert_eq!(res[0].lr, 85);
}

#[test]
fn test_max_res_build_mode_prioritizes_max_effective_resistances() {
    let mut guardian = mk_item("Guardian Angel", "armor", 0, 0, 0, 0, 0);
    guardian.stats.max_fr = 15;
    guardian.stats.max_lr = 15;
    guardian.stats.max_cr = 15;
    guardian.stats.max_pr = 15;

    let coh = mk_item("Chains of Honor", "armor", 0, 0, 2, 65, 25);

    let items = vec![
        mk_item("Spirit Sword", "weapon", 35, 55, 2, 0, 0),
        mk_item("Spirit Shield", "shield", 35, 55, 2, 35, 0),
        mk_item("Tiara", "helm", 20, 0, 2, 30, 0),
        coh,
        guardian,
        mk_item("Amulet", "amulet", 15, 0, 1, 30, 0),
        mk_item("Belt", "belt", 0, 0, 0, 30, 0),
        mk_item("Trangs", "gloves", 20, 0, 0, 30, 0),
        mk_item("Boots", "boots", 0, 0, 0, 35, 0),
        mk_item("Ring A", "ring", 10, 0, 0, 20, 0),
        mk_item("Ring B", "ring", 10, 0, 0, 20, 0),
    ];
    // Fill 23 slots: 8x Chilling GC (24 slots) + 4x All-Res SC (+5 all res each).
    // Under max-res mode, All-Res SCs should top resistances up toward 90/90/90/90 BEFORE skillers eat all slots.
    let mut charms: Vec<CharmSpec> = (0..8)
        .map(|i| CharmSpec {
            name: format!("Chilling GC {i}"),
            size: 3,
            loc: "stash".to_string(),
            skills: 1,
            ..Default::default()
        })
        .collect();
    for i in 0..4 {
        charms.push(CharmSpec {
            name: format!("Shimmering SC {i}"),
            size: 1,
            loc: "stash".to_string(),
            fr: 5,
            lr: 5,
            cr: 5,
            pr: 5,
            ..Default::default()
        });
    }

    let c_power = BuildConstraints {
        min_fcr: 63,
        min_fhr: 60,
        min_pr: 75,
        limit: 3,
        ..test_constraints()
    };
    let res_power = optimize_builds_core(&items, &charms, &c_power).unwrap();
    assert_eq!(res_power[0].items[3].name, "Chains of Honor");
    assert_eq!(
        res_power[0].fr + res_power[0].lr + res_power[0].cr + res_power[0].pr,
        300
    );

    let c_maxres = BuildConstraints {
        mode: SearchMode::MaxRes,
        ..c_power
    };
    let res_maxres = optimize_builds_core(&items, &charms, &c_maxres).unwrap();
    assert_eq!(res_maxres[0].items[3].name, "Guardian Angel");
    assert!(res_maxres[0].fr + res_maxres[0].lr + res_maxres[0].cr + res_maxres[0].pr > 300);
    // Gear gives -70 + 30+30+30+35+20+20 = 95 base FR/CR, 130 LR/PR? Wait: Tiara 30 + Amu 30 + Belt 30 + Boots 35 + Rings 40 = 165 -> 95 raw;
    // shield + gloves only 35 LR/PR & 30 CR; 4x Shimmering SC (+20) pushes FR capped 90, LR 90, CR 90, PR 90!
    assert_eq!(
        (
            res_maxres[0].fr,
            res_maxres[0].lr,
            res_maxres[0].cr,
            res_maxres[0].pr
        ),
        (90, 90, 90, 90)
    );
}

#[test]
fn test_unique_charm_limit_prevents_duplicates() {
    let items = vec![
        mk_item("Spirit Sword", "weapon", 35, 55, 2, 0, 0),
        mk_item("Spirit Shield", "shield", 35, 55, 2, 35, 0),
        mk_item("Tiara", "helm", 20, 0, 2, 40, 0),
        mk_item("Skin", "armor", 30, 0, 1, 35, 0),
        mk_item("Amulet", "amulet", 15, 0, 2, 30, 0),
        mk_item("Belt", "belt", 0, 0, 0, 20, 0),
        mk_item("Trangs", "gloves", 20, 0, 0, 30, 0),
        mk_item("Boots", "boots", 0, 0, 0, 20, 0),
        mk_item("Ring A", "ring", 10, 0, 0, 20, 0),
        mk_item("Ring B", "ring", 10, 0, 0, 20, 0),
    ];
    let torch_a = CharmSpec {
        name: "Hellfire Torch A".to_string(),
        size: 2,
        loc: "inv".to_string(),
        fr: 20,
        lr: 20,
        cr: 20,
        pr: 20,
        str_bonus: 20,
        skills: 3,
        unique_id: Some(400),
        ..Default::default()
    };
    let torch_b = CharmSpec {
        name: "Hellfire Torch B".to_string(),
        size: 2,
        loc: "stash".to_string(),
        ..torch_a.clone()
    };
    let skiller = CharmSpec {
        name: "Chilling GC".to_string(),
        size: 3,
        loc: "stash".to_string(),
        skills: 1,
        ..Default::default()
    };

    let charms = vec![torch_a, torch_b, skiller];
    let c = BuildConstraints {
        min_pr: 75,
        limit: 3,
        ..test_constraints()
    };
    let res = optimize_builds_core(&items, &charms, &c).unwrap();
    assert_eq!(res.len(), 1);
    let unique_count = res[0]
        .charms
        .iter()
        .filter(|ch| ch.unique_id == Some(400))
        .count();
    assert_eq!(unique_count, 1);
    assert!(res[0].charms.iter().any(|ch| ch.name == "Chilling GC"));
}

#[test]
fn test_dominated_items_do_not_inflate_evaluated_candidates() {
    let best_helm = mk_item("Best Helm", "helm", 20, 20, 2, 30, 50);
    let soj_1 = mk_item("SoJ", "ring", 10, 0, 1, 20, 0);
    let soj_2 = soj_1.clone();

    let base_items = vec![
        mk_item("Spirit Sword", "weapon", 35, 55, 2, 0, 0),
        mk_item("Spirit Shield", "shield", 35, 55, 2, 35, 0),
        best_helm.clone(),
        mk_item("Smoke", "armor", 0, 20, 0, 50, 0),
        mk_item("Amulet", "amulet", 15, 0, 2, 30, 0),
        mk_item("Belt", "belt", 0, 0, 0, 30, 0),
        mk_item("Trangs", "gloves", 20, 0, 0, 30, 0),
        mk_item("Boots", "boots", 0, 0, 0, 40, 0),
        soj_1.clone(),
        soj_2.clone(),
    ];

    let mut noisy_items = base_items.clone();
    // Add strictly dominated helms and extra redundant/dominated rings.
    for i in 0..8 {
        noisy_items.push(mk_item(
            &format!("Trash Helm {i}"),
            "helm",
            10,
            0,
            1,
            15,
            10,
        ));
        noisy_items.push(mk_item(&format!("Bad Ring {i}"), "ring", 0, 0, 0, 10, 0));
    }
    // Add extra identical-stat SoJ copies beyond limit.max(2).
    for _ in 0..4 {
        noisy_items.push(soj_1.clone());
    }

    let c_lim1 = BuildConstraints {
        min_pr: 75,
        limit: 1,
        ..test_constraints()
    };
    let res_base = optimize_builds_core(&base_items, &[], &c_lim1).unwrap();
    let res_noisy = optimize_builds_core(&noisy_items, &[], &c_lim1).unwrap();

    assert_eq!(res_base.len(), 1);
    assert_eq!(res_noisy.len(), 1);
    assert_eq!(res_base[0].evaluated_candidates, 1);
    assert_eq!(
        res_noisy[0].evaluated_candidates,
        res_base[0].evaluated_candidates
    );
    assert_eq!(res_noisy[0].items[2].name, "Best Helm");
    assert_eq!(res_noisy[0].skills, res_base[0].skills);
}

#[test]
fn test_blizz_and_cm_single_skills_rank_and_damage() {
    let mut orb_blizz = mk_item("Sorc +2/+3 Blizz Orb", "weapon", 30, 0, 0, 20, 0);
    orb_blizz.stats.class_skills = 2;
    orb_blizz.stats.blizz_skills = 3;
    orb_blizz.stats.cm_skills = 1;

    let mut orb_plain = mk_item("Sorc +3 Orb", "weapon", 30, 0, 0, 20, 0);
    orb_plain.stats.class_skills = 3;

    let items = vec![
        orb_plain,
        orb_blizz,
        mk_item("Spirit Shield", "shield", 35, 55, 2, 35, 0),
        mk_item("Tiara", "helm", 20, 20, 2, 30, 0),
        mk_item("Armor", "armor", 20, 20, 1, 40, 0),
        mk_item("Amulet", "amulet", 10, 0, 2, 30, 0),
        mk_item("Belt", "belt", 0, 0, 0, 30, 0),
        mk_item("Trangs", "gloves", 20, 0, 0, 30, 0),
        mk_item("Boots", "boots", 0, 0, 0, 40, 0),
        mk_item("Ring A", "ring", 10, 0, 0, 20, 0),
        mk_item("Ring B", "ring", 10, 0, 0, 20, 0),
    ];

    let c = BuildConstraints {
        min_pr: 75,
        limit: 2,
        ..test_constraints()
    };
    let res = optimize_builds_core(&items, &[], &c).unwrap();
    assert_eq!(res.len(), 2);
    assert_eq!(res[0].items[0].name, "Sorc +2/+3 Blizz Orb");
    assert_eq!(res[1].items[0].name, "Sorc +3 Orb");
    assert!(res[0].blizz_avg > res[1].blizz_avg);
    // Both builds have effective CM = +2 (orb_blizz: 2+1-1? wait: 9+1=10 vs 10+0=10 -> equal CM pierce).
    let expected_blizz_0 = crate::eval::blizzard_damage(res[0].skills + 3).1;
    assert!((res[0].blizz_avg - expected_blizz_0).abs() < 1e-6);
}

#[test]
fn test_belt_potion_capacity_and_defense_break_ties_and_prevent_domination() {
    let mut heavy = mk_item("Goldwrap (Heavy Belt)", "belt", 0, 0, 0, 0, 30);
    heavy.stats.defense = 35;
    heavy.stats.belt_slots = 12;
    heavy.req_str = 45;

    let mut battle = mk_item("Goldwrap (Battle Belt)", "belt", 0, 0, 0, 0, 30);
    battle.stats.defense = 89;
    battle.stats.belt_slots = 16;
    battle.req_str = 88;

    let mut heavy_low_def = mk_item("Goldwrap (Heavy Belt)", "belt", 0, 0, 0, 0, 30);
    heavy_low_def.stats.defense = 25;
    heavy_low_def.stats.belt_slots = 12;
    heavy_low_def.req_str = 45;

    let mut tal_belt = mk_item("Tal Belt", "belt", 0, 0, 0, 0, 15);
    tal_belt.stats.dex_bonus = 20;
    tal_belt.stats.belt_slots = 16;
    tal_belt.stats.defense = 37;
    tal_belt.req_str = 46;

    let mut monarch = mk_item("Spirit Shield", "shield", 35, 55, 2, 35, 0);
    monarch.req_str = 156;

    let items = vec![
        heavy_low_def,
        heavy,
        battle,
        tal_belt,
        mk_item("Spirit Sword", "weapon", 35, 55, 2, 0, 0),
        monarch,
        mk_item("Tiara", "helm", 20, 0, 2, 30, 0),
        mk_item("Armor", "armor", 20, 20, 1, 40, 0),
        mk_item("Amulet", "amulet", 10, 0, 2, 30, 0),
        mk_item("Trangs", "gloves", 20, 0, 0, 30, 0),
        mk_item("Boots", "boots", 0, 0, 0, 40, 0),
        mk_item("Ring A", "ring", 10, 0, 0, 20, 0),
        mk_item("Ring B", "ring", 10, 0, 0, 20, 0),
    ];

    let c = BuildConstraints {
        mode: SearchMode::Mf,
        min_fhr: 60,
        min_pr: 0,
        limit: 2,
        ..test_constraints()
    };
    let res = optimize_builds_core(&items, &[], &c).unwrap();
    assert_eq!(res.len(), 2);
    // At base_str=156 with limit=2, Battle Belt (belt_slots=16) and Heavy Belt (belt_slots=12) both
    // have MF=30 and fill the top 2, while `heavy_low_def` (same name, identical for_mode stats,
    // lower raw defense) is deduped by `same_name_cap = 1` with `heavy` winning via `raw_def`.
    assert_eq!(res[0].evaluated_candidates, 2);
    assert_eq!(res[0].items[5].name, "Goldwrap (Battle Belt)");
    assert_eq!(res[1].items[5].name, "Goldwrap (Heavy Belt)");

    // When base_str=45, Battle Belt (req_str=88) no longer dominates Heavy Belt (req_str=45 -> 0),
    // and only Heavy Belt is equippable without extra Str.
    let c_low_str = BuildConstraints {
        character: CharacterStats {
            base_str: 45,
            ..c.character.clone()
        },
        limit: 3,
        ..c.clone()
    };
    // Swap Spirit Monarch (req_str=156) with a low-str shield so Heavy Belt is feasible while Battle Belt is not.
    let mut low_str_items = items.clone();
    low_str_items[5].req_str = 45;
    let res_low = optimize_builds_core(&low_str_items, &[], &c_low_str).unwrap();
    assert_eq!(res_low[0].items[5].name, "Goldwrap (Heavy Belt)");

    // Higher defense on a distinct belt with strictly worse MF must NOT block Pareto domination.
    let mut high_def_distinct = mk_item("High Def Sash", "belt", 0, 0, 0, 0, 10);
    high_def_distinct.stats.defense = 999;
    high_def_distinct.stats.belt_slots = 12;
    high_def_distinct.req_str = 0;
    let mut dom_items = items;
    dom_items.push(high_def_distinct);
    let res_dom = optimize_builds_core(&dom_items, &[], &c).unwrap();
    assert_eq!(res_dom[0].evaluated_candidates, 2);

    // Same-name roll in Stash with higher defense must beat lower-defense Equipped roll because
    // BuildScore ranks gear_defense ahead of locality.
    let mut dup_eq = mk_item("Goldwrap (Heavy Belt)", "belt", 0, 0, 0, 0, 30);
    dup_eq.loc = "Hero Equipped".to_string();
    dup_eq.stats.defense = 30;
    dup_eq.stats.belt_slots = 12;
    dup_eq.req_str = 45;
    let mut dup_stash = mk_item("Goldwrap (Heavy Belt)", "belt", 0, 0, 0, 0, 30);
    dup_stash.loc = "Stash Tab 1".to_string();
    dup_stash.stats.defense = 55;
    dup_stash.stats.belt_slots = 12;
    dup_stash.req_str = 45;
    let mut parity_items: Vec<ItemSpec> = dom_items
        .into_iter()
        .filter(|it| it.slot != Slot::Belt)
        .collect();
    parity_items.push(dup_eq);
    parity_items.push(dup_stash);
    let c_parity = BuildConstraints { limit: 1, ..c };
    let opt_parity = optimize_builds_core(&parity_items, &[], &c_parity).unwrap();
    let bf_parity = brute_force_top_scores(&parity_items, &[], &c_parity, SearchMode::Mf);
    let mut opt_score = validate_and_score_result(&opt_parity[0], &c_parity, SearchMode::Mf);
    opt_score.locality = 0;
    assert_eq!(opt_score, bf_parity[0]);
    assert_eq!(opt_parity[0].items[5].loc, "Stash Tab 1");
    assert_eq!(opt_parity[0].gear_defense, 55);
}

#[test]
fn test_ring_pruning_keeps_single_dominated_partner_and_drops_double_dominated() {
    let mut ring_a = mk_item("Ring A", "ring", 10, 0, 0, 0, 0);
    ring_a.stats.life = 0;
    let mut ring_b = mk_item("Ring B", "ring", 9, 0, 0, 0, 0);
    ring_b.stats.life = 0;
    let mut ring_c = mk_item("Ring C", "ring", 8, 0, 0, 0, 0);
    ring_c.stats.life = 0;
    let mut ring_d = mk_item("Ring D", "ring", 7, 0, 0, 0, 0);
    ring_d.stats.life = 0;
    let mut ring_fr = mk_item("Ring FR", "ring", 0, 0, 0, 0, 0);
    ring_fr.stats.fr = 30;
    ring_fr.stats.life = 0;
    let mut ring_lr = mk_item("Ring LR", "ring", 0, 0, 0, 0, 0);
    ring_lr.stats.lr = 30;
    ring_lr.stats.life = 0;

    // Rest of gear provides 86 FCR (35 + 31 + 20 = 86), so only Ring A (10) + Ring B (9) reaches 105 FCR.
    let items = vec![
        mk_item("Spirit Sword", "weapon", 35, 55, 2, 0, 0),
        mk_item("Spirit Shield", "shield", 31, 55, 2, 35, 0),
        mk_item("Tiara", "helm", 0, 0, 2, 30, 0),
        mk_item("Smoke", "armor", 0, 20, 0, 50, 0),
        mk_item("Amulet", "amulet", 0, 0, 2, 30, 0),
        mk_item("Belt", "belt", 0, 0, 0, 30, 0),
        mk_item("Trangs", "gloves", 20, 0, 0, 30, 0),
        mk_item("Boots", "boots", 0, 0, 0, 40, 0),
        ring_a,
        ring_fr,
        ring_lr,
        ring_b,
        ring_c,
        ring_d,
    ];

    for limit in [1, 2, 3] {
        let c = BuildConstraints {
            min_fcr: 105,
            min_pr: 0,
            limit,
            ..test_constraints()
        };
        let res = optimize_builds_core(&items, &[], &c).unwrap();
        assert_eq!(
            res.len(),
            1,
            "limit={limit} must keep Ring B as partner for Ring A"
        );
        let ring_names: HashSet<&str> = res[0].items[8..10]
            .iter()
            .map(|i| i.name.as_str())
            .collect();
        assert_eq!(ring_names, HashSet::from(["Ring A", "Ring B"]));
    }

    // With limit=1 (threshold 2), Ring C and Ring D (>=2 dominators) are dropped while Ring B (1 dominator) stays.
    let rings_only: Vec<ItemSpec> = items.into_iter().filter(|i| i.slot == Slot::Ring).collect();
    let c_ring_1 = BuildConstraints {
        min_fcr: 105,
        min_pr: 0,
        limit: 1,
        ..test_constraints()
    };
    let pruned1 = prune_slot_items(rings_only.clone(), true, &c_ring_1);
    let names1: HashSet<&str> = pruned1.iter().map(|i| i.name.as_str()).collect();
    assert!(names1.contains("Ring A") && names1.contains("Ring B"));
    assert!(names1.contains("Ring FR") && names1.contains("Ring LR"));
    assert!(!names1.contains("Ring C") && !names1.contains("Ring D"));

    // With limit=2 (threshold 3), Ring C (2 dominators: A, B) stays for #2 pair (A+C), while Ring D (3 dominators) drops.
    let c_ring_2 = BuildConstraints {
        limit: 2,
        ..c_ring_1
    };
    let pruned2 = prune_slot_items(rings_only, true, &c_ring_2);
    let names2: HashSet<&str> = pruned2.iter().map(|i| i.name.as_str()).collect();
    assert!(names2.contains("Ring C"));
    assert!(!names2.contains("Ring D"));
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn gen_range(&mut self, lo: i32, hi_inclusive: i32) -> i32 {
        let span = (hi_inclusive - lo + 1) as u64;
        lo + (self.next_u64() % span) as i32
    }

    fn pick<T: Copy>(&mut self, slice: &[T]) -> T {
        let idx = (self.next_u64() as usize) % slice.len();
        slice[idx]
    }
}

fn validate_and_score_result(
    res: &BuildResult,
    c: &BuildConstraints,
    mode: SearchMode,
) -> BuildScore {
    c.validate().expect("valid test constraints");
    let rc = BuildConstraints { mode, ..c.clone() };
    let item_refs: Vec<&ItemSpec> = res.items.iter().collect();
    let (gear, all_sk_non_wep, reqs) = compute_effective_gear_stats_and_reqs(&item_refs);
    let charm_refs: Vec<&CharmSpec> = res.charms.iter().collect();
    let charm_slots: i32 = charm_refs.iter().map(|ch| ch.size).sum();
    assert!(charm_slots <= c.max_charm_slots);

    let mut seen_uids = HashSet::new();
    let mut charm_str = 0;
    let mut charm_dex = 0;
    for ch in &charm_refs {
        if let Some(uid) = ch.unique_id {
            assert!(seen_uids.insert(uid), "duplicate unique charm id {uid}");
        }
        charm_str += ch.str_bonus;
        charm_dex += ch.dex_bonus;
    }

    assert!(c.character.base_str + gear.str_bonus + charm_str >= reqs.0);
    assert!(c.character.base_dex + gear.dex_bonus + charm_dex >= reqs.1);

    let hand = equipped_hand_weapon(&item_refs);
    let has_shield = item_refs
        .iter()
        .any(|it| it.slot == Slot::Shield && it.name != "(empty)");
    let sum = eval_build_summary(gear, all_sk_non_wep, hand, has_shield, &charm_refs, &rc);
    assert!(c.allow_mf || sum.mf == 0);
    assert!(sum.fcr >= c.min_fcr);
    assert!(sum.fhr >= c.min_fhr);
    assert!(!c.require_cbf || sum.cbf);
    assert!(sum.frw >= c.min_frw);
    assert!(sum.ias >= c.min_ias);
    assert!(sum.cb >= c.min_cb);
    assert!(sum.ow >= c.min_ow);
    assert!(sum.life_leech + sum.ctc_lifetap_pct.clamp(0, 100) / 2 >= c.min_ll);
    assert!(sum.ctc_lifetap_pct >= c.min_lifetap_ctc);
    assert!(sum.pdr_pct >= c.min_pdr);
    assert!(sum.fire_abs_pct >= c.min_fire_abs);
    assert!(sum.mf >= c.min_mf);
    assert!(sum.life_bo >= c.min_life);
    assert!(
        sum.fr >= c.min_fr
            && sum.lr >= c.min_lr
            && sum.cr >= c.min_cr
            && sum.pr >= c.effective_min_pr()
    );
    score_eval_summary(&sum, &rc)
}

const TEST_EQUIP_SLOTS: &[&str] = &[
    "weapon", "shield", "helm", "armor", "amulet", "belt", "gloves", "boots",
];

fn brute_force_top_scores(
    items: &[ItemSpec],
    charms: &[CharmSpec],
    c: &BuildConstraints,
    mode: SearchMode,
) -> Vec<BuildScore> {
    c.validate().expect("valid test constraints");
    let rc = BuildConstraints { mode, ..c.clone() };
    let class = rc.character.char_class;
    let offense = rc.offense;
    let require_shield = offense.requires_shield();
    let require_melee = offense.requires_melee() && !c.is_hands_fixed();
    let norm = normalize_set_items(items, c, require_shield, require_melee);
    let items = norm.as_slice();
    let valid_item = |i: &ItemSpec| c.allows_item(i);
    let empty_shield = ItemSpec::empty(Slot::Shield);
    let empty_weapon = ItemSpec::empty(Slot::Weapon);
    let empty_ring = ItemSpec::empty(Slot::Ring);

    let mut w1h: Vec<ItemSpec> = items
        .iter()
        .filter(|i| {
            i.slot == Slot::Weapon && valid_item(i) && (!require_melee || i.hand_weapon().can_zeal)
        })
        .cloned()
        .collect();
    let mut shs: Vec<ItemSpec> = items
        .iter()
        .filter(|i| i.slot == Slot::Shield && valid_item(i))
        .cloned()
        .collect();
    let w2h: Vec<ItemSpec> = if require_shield {
        Vec::new()
    } else {
        items
            .iter()
            .filter(|i| {
                i.slot == Slot::Weapon2h
                    && valid_item(i)
                    && (!require_melee || i.hand_weapon().can_zeal)
            })
            .cloned()
            .collect()
    };
    if !shs.is_empty() && empty_dominators(&w1h, &rc) == 0 {
        w1h.push(empty_weapon.clone());
    }
    if !require_shield && !w1h.is_empty() && empty_dominators(&shs, &rc) == 0 {
        shs.push(empty_shield.clone());
    }
    let mut hand_pairs: Vec<(ItemSpec, ItemSpec)> = Vec::new();
    for w in &w1h {
        for s in &shs {
            hand_pairs.push((w.clone(), s.clone()));
        }
    }
    for w in w2h {
        hand_pairs.push((w, empty_shield.clone()));
    }
    if !require_shield
        && !hand_pairs.iter().any(|(a, b)| {
            let comb = a.stats().add(b.stats()).for_mode(&rc);
            let reqs = normalize_reqs(
                merge_reqs(item_eff_reqs(a), item_eff_reqs(b)),
                c.character.base_str,
                c.character.base_dex,
            );
            a.set_group.is_none()
                && b.set_group.is_none()
                && a.weapon_class() == WeaponClass::OneHandSwing
                && a.wsm == 0
                && dominates_empty(comb, reqs)
        })
    {
        hand_pairs.push((empty_weapon, empty_shield));
    }

    let empty_singles: Vec<ItemSpec> = SINGLE_SLOTS.iter().map(|&s| ItemSpec::empty(s)).collect();
    let groups: Vec<Vec<ItemSpec>> = SINGLE_SLOTS
        .iter()
        .enumerate()
        .map(|(idx, &slot)| {
            let mut v: Vec<ItemSpec> = items
                .iter()
                .filter(|i| i.slot == slot && valid_item(i))
                .cloned()
                .collect();
            if empty_dominators(&v, &rc) == 0 {
                v.push(empty_singles[idx].clone());
            }
            v
        })
        .collect();
    let mut rings: Vec<ItemSpec> = items
        .iter()
        .filter(|i| i.slot == Slot::Ring && valid_item(i))
        .cloned()
        .collect();
    let ring_dom = empty_dominators(&rings, &rc);
    for _ in 0..2usize.saturating_sub(ring_dom) {
        rings.push(empty_ring.clone());
    }
    let pool: Vec<&CharmSpec> = charms
        .iter()
        .filter(|ch| {
            (c.allow_mf || ch.mf == 0)
                && (!class.excludes_light_skill_charms() || ch.light_skills == 0)
        })
        .collect();

    let mut best_by_sig: HashMap<BuildSig, BuildScore> = HashMap::new();
    let mut idxs = vec![0usize; groups.len()];
    loop {
        let slot_items: Vec<&ItemSpec> = groups
            .iter()
            .enumerate()
            .map(|(g, v)| &v[idxs[g]])
            .collect();
        for (h1, h2) in &hand_pairs {
            for ri in 0..rings.len() {
                for rj in (ri + 1)..rings.len() {
                    let loadout = [
                        h1,
                        h2,
                        slot_items[0],
                        slot_items[1],
                        slot_items[2],
                        slot_items[3],
                        slot_items[4],
                        slot_items[5],
                        &rings[ri],
                        &rings[rj],
                    ];

                    let (gear, all_sk_non_wep, reqs) =
                        compute_effective_gear_stats_and_reqs(&loadout);
                    if (!c.allow_mf && gear.mf > 0) || gear.fcr < c.min_fcr {
                        continue;
                    }
                    let (cap_fr, cap_lr, cap_cr, cap_pr) = res_caps(gear, c);
                    if c.min_fr > cap_fr
                        || c.min_lr > cap_lr
                        || c.min_cr > cap_cr
                        || c.min_pr > cap_pr
                    {
                        continue;
                    }
                    let item_names: Vec<String> = loadout.iter().map(|i| i.name.clone()).collect();

                    let mut best_for_gear: Option<(BuildSig, BuildScore)> = None;
                    let mask_limit = 1usize << pool.len();
                    for mask in 0..mask_limit {
                        let mut used_slots = 0;
                        let mut c_str = 0;
                        let mut c_dex = 0;
                        let mut uids = HashSet::new();
                        let mut valid_subset = true;
                        let mut chosen: Vec<&CharmSpec> = Vec::new();
                        for (ci, &ch) in pool.iter().enumerate() {
                            if (mask & (1 << ci)) != 0 {
                                used_slots += ch.size;
                                if used_slots > c.max_charm_slots {
                                    valid_subset = false;
                                    break;
                                }
                                if let Some(uid) = ch.unique_id
                                    && !uids.insert(uid)
                                {
                                    valid_subset = false;
                                    break;
                                }
                                c_str += ch.str_bonus;
                                c_dex += ch.dex_bonus;
                                chosen.push(ch);
                            }
                        }
                        if !valid_subset {
                            continue;
                        }
                        if !c.character.is_respec()
                            && (c.character.base_str + gear.str_bonus + c_str < reqs.0
                                || c.character.base_dex + gear.dex_bonus + c_dex < reqs.1)
                        {
                            continue;
                        }
                        let hand = h1.hand_weapon();
                        let has_shield = h2.slot == Slot::Shield && h2.name != "(empty)";
                        let sum = eval_build_summary_with_reqs(
                            gear,
                            all_sk_non_wep,
                            hand,
                            has_shield,
                            &chosen,
                            reqs,
                            &rc,
                        );
                        if !sum.respec_feasible {
                            continue;
                        }
                        if (!c.allow_mf && sum.mf > 0)
                            || sum.fhr < c.min_fhr
                            || (c.require_cbf && !sum.cbf)
                            || (sum.gear_flags & c.required_flags) != c.required_flags
                            || sum.frw < c.min_frw
                            || sum.ias < c.min_ias
                            || sum.cb < c.min_cb
                            || sum.ow < c.min_ow
                            || (sum.life_leech + sum.ctc_lifetap_pct.clamp(0, 100) / 2) < c.min_ll
                            || sum.ctc_lifetap_pct < c.min_lifetap_ctc
                            || sum.pdr_pct < c.min_pdr
                            || sum.fire_abs_pct < c.min_fire_abs
                            || sum.mf < c.min_mf
                            || sum.life_bo < c.min_life
                            || (c.min_dps > 0 && sum.dps < f64::from(c.min_dps))
                            || sum.fr < c.min_fr
                            || sum.lr < c.min_lr
                            || sum.cr < c.min_cr
                            || sum.pr < c.effective_min_pr()
                        {
                            continue;
                        }
                        let score = score_eval_summary(&sum, &rc);
                        let eff_fcr_bp = if offense.uses_fcr() { sum.fcr_bp } else { 0 };
                        let sig = (
                            sum.skills,
                            eff_fcr_bp,
                            sum.fhr_bp,
                            sum.mf,
                            item_names.clone(),
                        );
                        if best_for_gear.as_ref().is_none_or(|(_, best)| score > *best) {
                            best_for_gear = Some((sig, score));
                        }
                    }
                    if let Some((sig, score)) = best_for_gear {
                        best_by_sig
                            .entry(sig)
                            .and_modify(|cur| {
                                if score > *cur {
                                    *cur = score;
                                }
                            })
                            .or_insert(score);
                    }
                }
            }
        }

        let mut pos = groups.len();
        while pos > 0 {
            pos -= 1;
            idxs[pos] += 1;
            if idxs[pos] < groups[pos].len() {
                break;
            }
            idxs[pos] = 0;
            if pos == 0 {
                let mut scores: Vec<BuildScore> = best_by_sig.into_values().collect();
                scores.sort_by_key(|&s| Reverse(s));
                if c.limit > 0 {
                    scores.truncate(c.limit);
                }
                return scores;
            }
        }
    }
}

fn gen_random_case(
    rng: &mut SplitMix64,
    seed_idx: usize,
) -> (Vec<ItemSpec>, Vec<CharmSpec>, BuildConstraints, SearchMode) {
    let mut items = Vec::new();
    for &slot in TEST_EQUIP_SLOTS {
        let count = rng.gen_range(1, 3) as usize;
        for j in 0..count {
            let mut it = mk_item(
                &format!("{slot}_{j}_{seed_idx}"),
                slot,
                rng.pick(&[0, 5, 10, 20, 35]),
                rng.pick(&[0, 10, 20, 55]),
                rng.gen_range(0, 2),
                rng.gen_range(0, 25),
                rng.pick(&[0, 0, 15, 35]),
            );
            it.stats.blizz_skills = rng.pick(&[0, 0, 1]);
            it.stats.life = rng.pick(&[0, 20, 40]);
            it.stats.mana = rng.pick(&[0, 20, 50]);
            it.stats.str_bonus = rng.pick(&[0, 0, 10, 20]);
            it.stats.dex_bonus = rng.pick(&[0, 0, 10]);
            it.req_str = rng.pick(&[0, 45, 88, 120]);
            it.req_dex = rng.pick(&[0, 0, 25, 45]);
            it.stats.fr += rng.gen_range(0, 15);
            it.stats.lr += rng.gen_range(0, 15);
            it.stats.pr += rng.gen_range(0, 15);
            if slot == "belt" {
                it.stats.belt_slots = rng.pick(&[8, 12, 16]);
            }
            it.stats.defense = rng.gen_range(10, 100);
            items.push(it);
        }
    }
    let ring_count = rng.gen_range(3, 6) as usize;
    for j in 0..ring_count {
        let mut r = mk_item(
            &format!("ring_{j}_{seed_idx}"),
            "ring",
            rng.pick(&[0, 9, 10]),
            0,
            rng.pick(&[0, 0, 1]),
            rng.gen_range(0, 15),
            rng.pick(&[0, 10, 25]),
        );
        r.stats.str_bonus = rng.pick(&[0, 10, 20]);
        r.stats.dex_bonus = rng.pick(&[0, 10]);
        r.stats.fr += rng.gen_range(0, 20);
        r.stats.lr += rng.gen_range(0, 20);
        r.stats.pr += rng.gen_range(0, 20);
        r.stats.life = rng.pick(&[0, 15, 30]);
        items.push(r);
    }

    let charm_count = rng.gen_range(5, 9) as usize;
    let mut charms = Vec::new();
    for j in 0..charm_count {
        let size = rng.pick(&[1, 2, 3]);
        let uid = match j {
            0 | 1 if rng.gen_range(0, 2) == 0 => Some(1),
            _ => None,
        };
        charms.push(CharmSpec {
            name: format!("ch_{j}_{seed_idx}"),
            size,
            loc: "inv".to_string(),
            skills: if size == 3 { rng.pick(&[0, 1]) } else { 0 },
            fhr: rng.pick(&[0, 5, 12]),
            fr: rng.gen_range(0, 20),
            lr: rng.gen_range(0, 20),
            cr: rng.gen_range(0, 20),
            pr: rng.gen_range(0, 20),
            mf: rng.pick(&[0, 5, 7]),
            life: rng.pick(&[0, 15, 20]),
            mana: rng.pick(&[0, 10, 17]),
            str_bonus: rng.pick(&[0, 0, 5, 15]),
            dex_bonus: rng.pick(&[0, 0, 5, 15]),
            unique_id: uid,
            ..Default::default()
        });
    }

    let (_mode_str, mode) = match seed_idx % 3 {
        0 => ("power", SearchMode::Power),
        1 => ("mf", SearchMode::Mf),
        _ => ("max-res", SearchMode::MaxRes),
    };
    let c = BuildConstraints {
        mode,
        min_fcr: rng.pick(&[0, 37, 63]),
        min_fhr: rng.pick(&[0, 20, 42, 60]),
        min_fr: rng.pick(&[0, 40, 75]),
        min_lr: rng.pick(&[0, 40, 75]),
        min_cr: rng.pick(&[0, 20, 50]),
        min_pr: rng.pick(&[0, 20, 50]),
        max_charm_slots: rng.pick(&[3, 4, 5, 6, 8]),
        allow_mf: rng.gen_range(0, 3) != 0,
        limit: rng.gen_range(1, 3) as usize,
        character: CharacterStats {
            base_str: rng.pick(&[60, 80, 110]),
            base_dex: rng.pick(&[0, 15, 30]),
            ..test_constraints().character
        },
        ..test_constraints()
    };
    (items, charms, c, mode)
}

fn run_exhaustive_brute_force_seeds(seed_count: usize) {
    let mut rng = SplitMix64(0x5eed_cafe_1234_5678);
    let mut mismatches = Vec::new();
    for seed_idx in 0..seed_count {
        let (items, charms, c, mode) = gen_random_case(&mut rng, seed_idx);
        let expected: Vec<i32> = brute_force_top_scores(&items, &charms, &c, mode)
            .into_iter()
            .map(|s| s.primary)
            .collect();
        let actual_res = optimize_builds_core(&items, &charms, &c).unwrap();
        let actual: Vec<i32> = actual_res
            .iter()
            .map(|r| validate_and_score_result(r, &c, mode).primary)
            .collect();
        if actual != expected {
            mismatches.push(format!(
                "seed={seed_idx} mode={} limit={}: actual={:?} expected={:?}",
                c.mode, c.limit, actual, expected
            ));
        }
    }
    assert!(
        mismatches.is_empty(),
        "optimizer diverged from exhaustive brute force in {} / {seed_count} cases:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

#[test]
fn test_exhaustive_brute_force_matches_optimizer_on_random_pools() {
    run_exhaustive_brute_force_seeds(60);
}

#[test]
#[ignore = "slow 400-seed oracle (~200s debug); run with cargo test -- --ignored"]
fn test_exhaustive_brute_force_matches_optimizer_on_400_random_pools() {
    run_exhaustive_brute_force_seeds(400);
}

#[test]
fn test_empty_slot_fallback_allows_missing_shield_belt_and_rings() {
    let items = vec![
        mk_item("Spirit Sword", "weapon", 35, 55, 2, 0, 0),
        mk_item("Tiara", "helm", 20, 0, 2, 20, 0),
        mk_item("Vipermagi", "armor", 30, 0, 1, 35, 0),
        mk_item("Amulet", "amulet", 10, 0, 2, 20, 0),
        mk_item("Trangs", "gloves", 20, 0, 0, 30, 0),
        mk_item("Boots", "boots", 0, 0, 0, 40, 0),
        mk_item("SoJ", "ring", 0, 0, 1, 0, 0),
    ];
    let c = BuildConstraints {
        min_fcr: 105,
        min_fhr: 42,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        ..test_constraints()
    };
    let res = optimize_builds_core(&items, &[], &c).unwrap();
    assert_eq!(res.len(), 1);
    assert_eq!(res[0].items.len(), 10);
    assert_eq!(res[0].items[1].name, "(empty)");
    assert_eq!(res[0].items[1].slot, Slot::Shield);
    assert_eq!(res[0].items[5].name, "(empty)");
    assert_eq!(res[0].items[5].slot, Slot::Belt);
    assert_eq!(res[0].items[8].name, "SoJ");
    assert_eq!(res[0].items[9].name, "(empty)");
    assert_eq!(res[0].items[9].slot, Slot::Ring);

    // Also works when an existing shield is too heavy (req_str > base_str) and no charms cover it.
    let mut monarch = mk_item("Monarch", "shield", 35, 55, 2, 35, 0);
    monarch.req_str = 156;
    let mut with_heavy_shield = items;
    with_heavy_shield.push(monarch);
    let c_low_str = BuildConstraints {
        character: CharacterStats {
            base_str: 60,
            ..c.character.clone()
        },
        ..c
    };
    let res_low = optimize_builds_core(&with_heavy_shield, &[], &c_low_str).unwrap();
    assert_eq!(res_low.len(), 1);
    assert_eq!(res_low[0].items[1].name, "(empty)");
}

#[test]
fn test_two_handed_weapon_competes_and_excludes_bo_all_skills() {
    let mut mang_song = mk_item("Mang Song's Lesson", "weapon2h", 30, 0, 5, 0, 0);
    mang_song.req_str = 44;

    let mut weak_orb = mk_item("Weak Orb", "weapon", 20, 0, 2, 0, 0);
    weak_orb.stats.class_skills = 0;
    let weak_shield = mk_item("Weak Shield", "shield", 20, 0, 2, 10, 0);

    let items = vec![
        mang_song,
        weak_orb,
        weak_shield,
        mk_item("Tiara", "helm", 20, 0, 2, 30, 0),
        mk_item("Vipermagi", "armor", 30, 0, 1, 35, 0),
        mk_item("Amulet", "amulet", 15, 0, 2, 30, 0),
        mk_item("Belt", "belt", 0, 0, 0, 30, 0),
        mk_item("Trangs", "gloves", 20, 0, 0, 30, 0),
        mk_item("Boots", "boots", 0, 0, 0, 40, 0),
        mk_item("Ring A", "ring", 10, 0, 0, 20, 0),
        mk_item("Ring B", "ring", 10, 0, 0, 20, 0),
    ];
    let c = BuildConstraints {
        min_fcr: 105,
        min_fhr: 0,
        min_pr: 75,
        limit: 2,
        ..test_constraints()
    };
    let res = optimize_builds_core(&items, &[], &c).unwrap();
    assert_eq!(res.len(), 2);
    assert_eq!(res[0].items[0].name, "Mang Song's Lesson");
    assert_eq!(res[0].items[0].slot, Slot::Weapon2h);
    assert_eq!(res[0].items[1].name, "(empty)");
    assert_eq!(res[0].items[1].slot, Slot::Shield);
    assert_eq!(res[0].skills, 10);
    // Mang Song's +5 all_skills must NOT count toward Battle Orders (only helm 2 + armor 1 + amulet 2 = 5 -> BO lvl 4 + 5 = 9).
    assert_eq!(res[0].bo_lvl, 9);
    assert_eq!(res[1].items[0].name, "Weak Orb");
    assert_eq!(res[1].items[1].name, "Weak Shield");
}

#[test]
fn test_top_n_finds_builds_beyond_old_slack_and_prunes_by_nth_score() {
    let base = vec![
        mk_item("Spirit Shield", "shield", 35, 55, 2, 35, 0),
        mk_item("Tiara", "helm", 20, 0, 2, 20, 0),
        mk_item("Smoke", "armor", 0, 20, 0, 50, 0),
        mk_item("Belt", "belt", 0, 0, 0, 30, 0),
        mk_item("Trangs", "gloves", 20, 0, 0, 30, 0),
        mk_item("Boots", "boots", 0, 0, 0, 40, 0),
        mk_item("Ring A", "ring", 10, 0, 0, 20, 0),
        mk_item("Ring B", "ring", 10, 0, 0, 20, 0),
    ];

    // Power mode with limit=3 returns all 3 distinct skill tiers (10, 7, 5), even though gap > 1.
    let mut pow_items = base.clone();
    pow_items.push(mk_item("Wep +5", "weapon", 35, 55, 5, 0, 0));
    pow_items.push(mk_item("Wep +2", "weapon", 35, 55, 2, 0, 0));
    pow_items.push(mk_item("Wep +0", "weapon", 35, 55, 0, 0, 0));
    pow_items.push(mk_item("Amu", "amulet", 10, 0, 1, 30, 0));

    let c_pow = BuildConstraints {
        mode: SearchMode::Power,
        min_pr: 75,
        limit: 3,
        ..test_constraints()
    };
    let res_pow = optimize_builds_core(&pow_items, &[], &c_pow).unwrap();
    let pow_skills: Vec<i32> = res_pow.iter().map(|r| r.skills).collect();
    assert_eq!(pow_skills, vec![10, 7, 5]);

    // MF mode with limit=3 returns all 3 MF tiers (50, 10, 0), even though gap > 15.
    let mut mf_items = base;
    mf_items.push(mk_item("Wep", "weapon", 35, 55, 2, 0, 0));
    mf_items.push(mk_item("Amu 50MF", "amulet", 10, 0, 1, 30, 50));
    mf_items.push(mk_item("Amu 10MF", "amulet", 10, 0, 1, 30, 10));
    mf_items.push(mk_item("Amu 0MF", "amulet", 10, 0, 1, 30, 0));

    let c_mf = BuildConstraints {
        mode: SearchMode::Mf,
        min_pr: 75,
        limit: 3,
        ..test_constraints()
    };
    let res_mf = optimize_builds_core(&mf_items, &[], &c_mf).unwrap();
    let mf_vals: Vec<i32> = res_mf.iter().map(|r| r.mf).collect();
    assert_eq!(mf_vals, vec![50, 10, 0]);
}

#[test]
fn test_exhaustive_brute_force_max_res_negative_res_overcap() {
    let mut base = Vec::new();
    let mut a1 = mk_item("Armor CapCR", "armor", 0, 0, 1, 0, 0);
    a1.req_str = 10;
    a1.stats.fr = 55;
    a1.stats.lr = 75;
    a1.stats.cr = 75;
    a1.stats.pr = 75;
    base.push(a1);

    let mut a2 = mk_item("Armor OverCR", "armor", 0, 0, 0, 0, 0);
    a2.req_str = 10;
    a2.stats.fr = 55;
    a2.stats.lr = 75;
    a2.stats.cr = 100;
    a2.stats.pr = 75;
    base.push(a2);

    let charms = vec![
        CharmSpec {
            name: "Cold Rupture STR".to_string(),
            size: 1,
            loc: "inv".to_string(),
            unique_id: Some(901),
            str_bonus: 10,
            cr: -40,
            ..Default::default()
        },
        CharmSpec {
            name: "FR SC".to_string(),
            size: 1,
            loc: "inv".to_string(),
            fr: 20,
            ..Default::default()
        },
        CharmSpec {
            name: "CR SC".to_string(),
            size: 1,
            loc: "inv".to_string(),
            cr: 25,
            ..Default::default()
        },
    ];
    let c = BuildConstraints {
        mode: SearchMode::MaxRes,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 2,
        limit: 2,
        character: CharacterStats {
            base_hell_res: 0,
            base_str: 0,
            base_dex: 0,
            ..test_constraints().character
        },
        ..test_constraints()
    };

    let expected: Vec<i32> = brute_force_top_scores(&base, &charms, &c, SearchMode::MaxRes)
        .into_iter()
        .map(|s| s.primary)
        .collect();
    let actual_res = optimize_builds_core(&base, &charms, &c).unwrap();
    let actual: Vec<i32> = actual_res
        .iter()
        .map(|r| validate_and_score_result(r, &c, SearchMode::MaxRes).primary)
        .collect();
    assert_eq!(actual, vec![285, 265]);
    assert_eq!(actual, expected);

    // Also fuzz 60 small random MaxRes pools that include negative-resist charms.
    let mut rng = SplitMix64(0xdead_beef_9876_5432);
    for seed_idx in 0..60 {
        let mut items = Vec::new();
        for &slot in TEST_EQUIP_SLOTS {
            let count = if slot == "armor" || slot == "helm" {
                2
            } else {
                1
            };
            for j in 0..count {
                let mut it = mk_item(
                    &format!("{slot}_{j}"),
                    slot,
                    0,
                    0,
                    rng.gen_range(0, 2),
                    0,
                    0,
                );
                it.stats.fr = rng.gen_range(20, 60);
                it.stats.lr = rng.gen_range(20, 60);
                it.stats.cr = rng.gen_range(30, 95);
                it.stats.pr = rng.gen_range(20, 60);
                it.stats.str_bonus = rng.pick(&[0, 10]);
                if slot == "helm" {
                    it.req_str = rng.pick(&[0, 10]);
                }
                items.push(it);
            }
        }
        items.push(mk_item("ring_0", "ring", 0, 0, 0, 0, 0));
        items.push(mk_item("ring_1", "ring", 0, 0, 0, 0, 0));

        let mut fuzz_charms = Vec::new();
        for j in 0..5 {
            let size = rng.pick(&[1, 2]);
            let is_sunder = j == 0;
            fuzz_charms.push(CharmSpec {
                name: format!("ch_{j}"),
                size,
                loc: "inv".to_string(),
                unique_id: if is_sunder { Some(901) } else { None },
                str_bonus: if is_sunder { 10 } else { rng.pick(&[0, 5]) },
                fr: if is_sunder { 0 } else { rng.gen_range(0, 18) },
                lr: if is_sunder { 0 } else { rng.gen_range(0, 18) },
                cr: if is_sunder {
                    -rng.pick(&[30, 40, 70])
                } else {
                    rng.gen_range(0, 22)
                },
                pr: if is_sunder { 0 } else { rng.gen_range(0, 18) },
                fhr: rng.pick(&[0, 5]),
                ..Default::default()
            });
        }
        let fc = BuildConstraints {
            mode: SearchMode::MaxRes,
            min_fcr: 0,
            min_fhr: rng.pick(&[0, 5]),
            min_fr: 0,
            min_lr: 0,
            min_cr: rng.pick(&[0, 20]),
            min_pr: 0,
            max_charm_slots: rng.pick(&[2, 3, 4]),
            limit: rng.gen_range(1, 3) as usize,
            character: CharacterStats {
                base_hell_res: 0,
                base_str: 0,
                ..test_constraints().character
            },
            ..test_constraints()
        };
        let exp: Vec<i32> = brute_force_top_scores(&items, &fuzz_charms, &fc, SearchMode::MaxRes)
            .into_iter()
            .map(|s| s.primary)
            .collect();
        let act: Vec<i32> = optimize_builds_core(&items, &fuzz_charms, &fc)
            .unwrap()
            .iter()
            .map(|r| validate_and_score_result(r, &fc, SearchMode::MaxRes).primary)
            .collect();
        assert_eq!(act, exp, "seed={seed_idx}");
    }
}

#[test]
fn test_cold_sunder_forced_with_min_cr_fallback_and_max_res_optional() {
    let mut armor_hi_skill = mk_item("HighSkill Armor", "armor", 30, 0, 2, 0, 0);
    armor_hi_skill.stats.fr = 150;
    armor_hi_skill.stats.lr = 150;
    armor_hi_skill.stats.cr = 150;
    armor_hi_skill.stats.pr = 150;

    let mut armor_cr = mk_item("ColdRes Armor", "armor", 30, 0, 1, 0, 0);
    armor_cr.stats.fr = 150;
    armor_cr.stats.lr = 150;
    armor_cr.stats.cr = 220; // With base_hell_res=-70 and sunder -75 => cr_raw = 75!
    armor_cr.stats.pr = 150;

    let mut shield = mk_item("Spirit Shield", "shield", 35, 60, 2, 0, 0);
    shield.stats.mf = 0;
    let wep = mk_item("Hoto", "weapon", 40, 0, 3, 0, 0);
    let items = vec![wep, shield, armor_hi_skill.clone(), armor_cr];

    let sunder = CharmSpec {
        name: "Cold Rupture".to_string(),
        size: 3,
        loc: "inv".to_string(),
        cr: -75,
        unique_id: Some(401),
        cold_sunder: true,
        ..Default::default()
    };
    let sunder_worse = CharmSpec {
        name: "Cold Rupture -88".to_string(),
        size: 3,
        loc: "stash".to_string(),
        cr: -88,
        unique_id: Some(401),
        cold_sunder: true,
        ..Default::default()
    };
    let charms = vec![sunder.clone(), sunder_worse];

    // 1. When 75 CR is achievable WITH Cold Rupture, min_cr=75 is strictly honored (picks ColdRes Armor).
    let c_pow = BuildConstraints {
        mode: SearchMode::Power,
        min_fcr: 105,
        min_fhr: 60,
        min_fr: 75,
        min_lr: 75,
        min_cr: 75,
        min_pr: 75,
        max_charm_slots: 6,
        limit: 1,
        ..test_constraints()
    };
    let res_met = optimize_builds_core(&items, &charms, &c_pow).unwrap();
    assert_eq!(res_met.len(), 1);
    assert!(res_met[0].charms.iter().any(|ch| ch.name == "Cold Rupture"));
    assert_eq!(res_met[0].cr, 75);
    assert_eq!(res_met[0].items[3].name, "ColdRes Armor");

    // 2. When 75 CR is UNACHIEVABLE with Cold Rupture (only HighSkill Armor exists -> cr_raw = 5),
    //    both Power and Mf fall back to relaxing min_cr while still forcing Cold Rupture.
    let items_unachievable = vec![
        mk_item("Hoto", "weapon", 40, 0, 3, 0, 0),
        mk_item("Spirit Shield", "shield", 35, 60, 2, 0, 0),
        armor_hi_skill,
    ];
    let res_fallback_pow = optimize_builds_core(&items_unachievable, &charms, &c_pow).unwrap();
    assert_eq!(res_fallback_pow.len(), 1);
    assert!(
        res_fallback_pow[0]
            .charms
            .iter()
            .any(|ch| ch.name == "Cold Rupture")
    );
    assert_eq!(res_fallback_pow[0].cr, 5);
    assert!(
        res_fallback_pow[0].fr >= 75
            && res_fallback_pow[0].lr >= 75
            && res_fallback_pow[0].pr >= 75
    );

    let c_mf = BuildConstraints {
        mode: SearchMode::Mf,
        ..c_pow.clone()
    };
    let res_fallback_mf = optimize_builds_core(&items_unachievable, &charms, &c_mf).unwrap();
    assert_eq!(res_fallback_mf.len(), 1);
    assert!(
        res_fallback_mf[0]
            .charms
            .iter()
            .any(|ch| ch.name == "Cold Rupture")
    );
    assert_eq!(res_fallback_mf[0].cr, 5);

    // 3. MaxRes mode keeps Cold Rupture optional so CR stays capped at 75.
    let c_max = BuildConstraints {
        mode: SearchMode::MaxRes,
        ..c_pow
    };
    let res_max = optimize_builds_core(&items_unachievable, &charms, &c_max).unwrap();
    assert_eq!(res_max.len(), 1);
    assert!(!res_max[0].charms.iter().any(|ch| ch.cold_sunder));
    assert_eq!(res_max[0].cr, 75);
}

#[test]
fn test_leveling_res_and_smite_modes_and_require_shield() {
    let mut darkglow = mk_item("Darkglow", "armor", 0, 0, 0, 0, 0);
    darkglow.stats.max_fr = 5;
    darkglow.stats.max_lr = 5;
    darkglow.stats.max_cr = 5;
    darkglow.stats.max_pr = 5;

    let mut spirit_shroud = mk_item("The Spirit Shroud", "armor", 0, 0, 1, 0, 0);
    spirit_shroud.stats.cbf = 1;

    let mut smoke = mk_item("Smoke", "armor", 0, 20, 0, 50, 0);
    smoke.stats.defense = 400;

    let mut goblin_toe = mk_item("Goblin Toe", "boots", 0, 0, 0, 0, 0);
    goblin_toe.stats.cb = 25;

    let mut black_flail = mk_item("Black", "weapon", 0, 0, 0, 0, 0);
    black_flail.stats.ias = 15;
    black_flail.stats.cb = 40;

    let mut kinemil = mk_item("Kinemil's Awl", "weapon2h", 0, 0, 0, 0, 0);
    kinemil.stats.primary_skill = 6;

    let mut pal_shield = mk_item("Rondache", "shield", 0, 0, 0, 44, 0);
    pal_shield.stats.fr = 44;
    pal_shield.stats.lr = 44;
    pal_shield.stats.cr = 44;
    pal_shield.stats.pr = 44;

    let items = vec![
        darkglow,
        spirit_shroud,
        smoke,
        goblin_toe,
        black_flail,
        kinemil,
        pal_shield,
        mk_item("Amulet", "amulet", 0, 0, 0, 40, 0),
        mk_item("Belt", "belt", 0, 0, 0, 40, 0),
    ];

    // LevelingRes caps res score at 75, so once 75/75/75/75 is achieved via Rondache + Amulet + Belt (124 res -> capped 75 in Normal),
    // Spirit Shroud (+1 all_skills, CBF) beats Darkglow (+5 max_res).
    let c_lvl_res = BuildConstraints {
        mode: SearchMode::LevelingRes,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        limit: 3,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            use_bo: false,
            base_hell_res: 0,
            ..Default::default()
        },
        ..Default::default()
    };
    let res_lvl = optimize_builds_core(&items, &[], &c_lvl_res).unwrap();
    assert!(!res_lvl.is_empty());
    assert_eq!(res_lvl[0].items[3].name, "The Spirit Shroud");
    assert!(res_lvl[0].cbf);

    // Smite offense profile requires a shield (excludes Kinemil's Awl weapon2h) and equips Black + Rondache + Goblin Toe.
    let c_smite = BuildConstraints {
        mode: SearchMode::Leveling,
        offense: OffenseProfile::Smite,
        ..c_lvl_res
    };
    let res_smite = optimize_builds_core(&items, &[], &c_smite).unwrap();
    assert!(!res_smite.is_empty());
    assert_eq!(res_smite[0].items[0].name, "Black");
    assert_eq!(res_smite[0].items[1].name, "Rondache");
    assert_eq!(res_smite[0].cb, 65);
    assert_eq!(res_smite[0].ias, 15);
    assert!(
        res_smite
            .iter()
            .all(|r| r.items[0].slot != Slot::Weapon2h && r.items[1].name != "(empty)")
    );
}

#[test]
fn test_smite_dps_drives_search_ranking_and_ignores_weapon_base_and_2h() {
    let mut big_wep = mk_item("HighDmgSword", "weapon", 0, 0, 0, 0, 0);
    big_wep.wclass = Some(WeaponClass::OneHandSwing);
    big_wep.wep_phys_2x = Half::from_raw(400); // ignored by Smite

    let mut black = mk_item("Black", "weapon", 0, 0, 0, 0, 0);
    black.wclass = Some(WeaponClass::OneHandSwing);
    black.wsm = 0;
    black.stats.ias = 15;
    black.stats.cb = 40;

    let mut grief = mk_item("Grief", "weapon", 0, 0, 0, 0, 0);
    grief.wclass = Some(WeaponClass::OneHandSwing);
    grief.wsm = -30;
    grief.stats.ias = 35;
    grief.stats.flat_phys_2x = Half::from_raw(760); // +380 Grief Damage

    let mut kinemil = mk_item("Kinemil's Awl", "weapon2h", 0, 0, 0, 0, 0);
    kinemil.stats.primary_skill = 6;
    kinemil.stats.cb = 100;

    let mut rondache = mk_item("Rondache", "shield", 0, 0, 0, 35, 0);
    rondache.stats.flat_phys_2x = Half::from_raw(10); // 5 avg shield smite dmg

    let mut sacred_targe = mk_item("Sacred Targe", "shield", 0, 0, 0, 35, 0);
    sacred_targe.stats.flat_phys_2x = Half::from_raw(92); // 22-70 -> 46 avg shield smite dmg

    let goblin_toe = ItemSpec {
        name: "Goblin Toe".to_string(),
        slot: Slot::Boots,
        stats: Stats {
            cb: 25,
            ..Default::default()
        },
        ..Default::default()
    };
    let plain_boots = mk_item("Plain Boots", "boots", 0, 0, 0, 0, 0);

    let c_smite_base = BuildConstraints {
        mode: SearchMode::Leveling,
        offense: OffenseProfile::Smite,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        limit: 2,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 80,
            base_str: 100,
            use_bo: false,
            base_hell_res: 0,
            ..Default::default()
        },
        target: TargetProfile {
            target_type: TargetType::Boss,
            target_hp: 10_000,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_hits: vec![1],
            action_ed: vec![300],
            holy_shield_base_lvl: 20,
            aura_ed: vec![220],
            aura_ias: vec![30],
            ..Default::default()
        }),
        ..Default::default()
    };

    // Without Grief (Black vs HighDmgSword): CB (Black + Goblin Toe) and elite shield (Sacred Targe) drive highest Smite DPS;
    // HighDmgSword's wep_phys_2x is ignored, and Kinemil's Awl (weapon2h) is excluded.
    let items_no_grief = vec![
        big_wep.clone(),
        black.clone(),
        kinemil.clone(),
        rondache.clone(),
        sacred_targe.clone(),
        goblin_toe.clone(),
        plain_boots.clone(),
    ];
    let res_no_grief = optimize_builds_core(&items_no_grief, &[], &c_smite_base).unwrap();
    assert!(!res_no_grief.is_empty());
    assert_eq!(res_no_grief[0].items[0].name, "Black");
    assert_eq!(res_no_grief[0].items[1].name, "Sacred Targe");
    assert_eq!(res_no_grief[0].items[7].name, "Goblin Toe");
    assert!(res_no_grief[0].dps > 0.0);
    assert_eq!(res_no_grief[0].cth, 0);
    assert_eq!(res_no_grief[0].ar, 0);

    // With Grief (+380 flat_phys_2x): Grief beats Black on higher flat Smite DPS against lower-HP targets.
    let c_trash_low_hp = BuildConstraints {
        target: TargetProfile {
            target_type: TargetType::Trash,
            target_hp: 200,
            ..c_smite_base.target.clone()
        },
        ..c_smite_base
    };
    let items_with_grief = vec![
        black,
        grief,
        kinemil,
        rondache,
        sacred_targe,
        goblin_toe,
        plain_boots,
    ];
    let res_grief = optimize_builds_core(&items_with_grief, &[], &c_trash_low_hp).unwrap();
    assert_eq!(res_grief[0].items[0].name, "Grief");
    assert_eq!(res_grief[0].items[1].name, "Sacred Targe");
}

#[test]
fn test_leveling_and_dps_tables_optimize_against_passive_max_res_cap_ignoring_item_max_res() {
    let mut darkglow = mk_item("Darkglow", "armor", 0, 0, 0, 0, 0);
    darkglow.stats.max_fr = 5;
    darkglow.stats.max_lr = 5;
    darkglow.stats.max_cr = 5;
    darkglow.stats.max_pr = 5;

    let mut shroud = mk_item("The Spirit Shroud", "armor", 0, 0, 1, 0, 0);
    shroud.stats.cbf = 1;

    let mut sword = mk_item("Test Sword", "weapon", 0, 0, 0, 0, 0);
    sword.wclass = Some(WeaponClass::OneHandSwing);
    sword.wep_phys_2x = Half::from_raw(80);

    let mut shield = mk_item("Rondache", "shield", 0, 0, 0, 35, 0);
    shield.stats.fr = 35;
    shield.stats.lr = 35;
    shield.stats.cr = 35;
    shield.stats.pr = 35;

    let items = vec![
        darkglow,
        shroud,
        sword,
        shield,
        mk_item("Amulet", "amulet", 0, 0, 0, 40, 0),
        mk_item("Belt", "belt", 0, 0, 0, 40, 0),
    ];
    let charms = vec![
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

    // Base res = -40 (NM) + 35 + 40 + 40 = 75 across all resists.
    // Passive base_max_fr = 5 raises the fire cap to 80% for both Leveling and LevelingRes
    // (including DPS-table mode with improve_for_dps), while item +max_res (Darkglow) stays ignored
    // in res_base so Spirit Shroud (+1 skill, CBF) still beats Darkglow.
    for mode_str in ["leveling-res", "leveling"] {
        let mode = if mode_str == "leveling-res" {
            SearchMode::LevelingRes
        } else {
            SearchMode::Leveling
        };
        let c = BuildConstraints {
            offense: OffenseProfile::Melee,
            mode,
            min_fcr: 0,
            min_fhr: 0,
            min_fr: 0,
            min_lr: 0,
            min_cr: 0,
            min_pr: 0,
            max_charm_slots: 1,
            limit: 3,
            character: CharacterStats {
                char_class: CharClass::Paladin,
                use_bo: false,
                base_hell_res: -40,
                base_max_fr: 5,
                base_str: 50,
                base_dex: 20,
                ..Default::default()
            },
            target: TargetProfile {
                target_def: 400,
                ..Default::default()
            },
            skills: SkillModel::Melee(MeleeSkillModel {
                aura_hit_dmg: vec![100.0, 110.0, 120.0],
                aura_pulse_dps: vec![20.0, 22.0, 24.0],
                action_ed: vec![0, 0, 0],
                action_hits: vec![1, 1, 1],
                action_ar_pct: vec![0, 0, 0],
                aura_ar_pct: vec![0, 0, 0],
                has_aura: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        let opt = optimize_builds_core(&items, &charms, &c).unwrap();
        let bf = brute_force_top_scores(&items, &charms, &c, mode);
        assert!(!opt.is_empty());
        let mut top_sc = validate_and_score_result(&opt[0], &c, mode);
        top_sc.locality = 0;
        assert_eq!(top_sc, bf[0]);
        assert_eq!(opt[0].items[3].name, "The Spirit Shroud");
        assert_eq!(opt[0].max_fr, 80);
        assert_eq!(opt[0].fr, 80);
        assert_eq!(opt[0].charms[0].name, "Ruby SC");
    }
}

#[test]
fn test_exhaustive_brute_force_passive_max_res_modes() {
    let mut rng = SplitMix64(0x50a5_517e_cafe_1234);
    let mut mismatches = Vec::new();
    let slots = ["helm", "armor", "belt", "gloves", "boots", "amulet"];
    for seed_idx in 0..40 {
        let mut items = Vec::new();
        let mut w1 = mk_item(
            &format!("wep_{seed_idx}"),
            "weapon",
            0,
            0,
            rng.pick(&[0, 1]),
            10,
            0,
        );
        w1.wclass = Some(WeaponClass::OneHandSwing);
        w1.wep_phys_2x = Half::from_raw(60);
        w1.can_zeal = true;
        w1.stats.ias = rng.pick(&[0, 20]);
        items.push(w1);
        let mut s1 = mk_item(
            &format!("shd_{seed_idx}"),
            "shield",
            10,
            0,
            0,
            rng.gen_range(15, 35),
            0,
        );
        s1.stats.max_fr = rng.pick(&[0, 5]);
        items.push(s1);

        for &slot in &slots {
            for j in 0..2 {
                let mut it = mk_item(
                    &format!("pm_{slot}_{j}_{seed_idx}"),
                    slot,
                    rng.pick(&[0, 10]),
                    rng.pick(&[0, 10, 20]),
                    rng.pick(&[0, 1]),
                    rng.gen_range(5, 30),
                    0,
                );
                it.stats.max_fr = rng.pick(&[0, 5]);
                it.stats.ias = rng.pick(&[0, 10]);
                it.stats.cb = rng.pick(&[0, 15]);
                it.stats.cbf = rng.pick(&[0, 1]);
                it.stats.life = rng.pick(&[0, 20]);
                items.push(it);
            }
        }
        items.push(mk_item(
            &format!("pm_r0_{seed_idx}"),
            "ring",
            0,
            0,
            0,
            15,
            0,
        ));
        items.push(mk_item(
            &format!("pm_r1_{seed_idx}"),
            "ring",
            10,
            0,
            1,
            10,
            0,
        ));

        let include_skill_charm = seed_idx % 2 == 0;
        let charms: Vec<CharmSpec> = (0..5)
            .map(|j| CharmSpec {
                name: format!("pm_ch_{j}_{seed_idx}"),
                size: rng.pick(&[1, 2, 3]),
                loc: "inv".to_string(),
                skills: if include_skill_charm && j == 0 { 1 } else { 0 },
                fhr: rng.pick(&[0, 5, 12]),
                fr: rng.gen_range(5, 20),
                lr: rng.gen_range(5, 20),
                cr: rng.gen_range(5, 20),
                pr: rng.gen_range(5, 20),
                life: rng.pick(&[0, 10, 20]),
                ar: rng.pick(&[0, 25]),
                ..Default::default()
            })
            .collect();

        let (mode_str, mode, offense_str) = match seed_idx % 4 {
            0 => ("leveling-res", SearchMode::LevelingRes, "melee"),
            1 => ("leveling", SearchMode::Leveling, "zeal"),
            2 => ("leveling-res", SearchMode::LevelingRes, "smite"),
            _ => ("leveling-res", SearchMode::LevelingRes, "caster"),
        };
        let uses_dps = matches!(offense_str, "melee" | "zeal");
        let c = BuildConstraints {
            offense: offense_str.parse().unwrap(),
            mode,
            min_fcr: 0,
            min_fhr: rng.pick(&[0, 15]),
            min_fr: 0,
            min_lr: 0,
            min_cr: 0,
            min_pr: 0,
            max_charm_slots: rng.pick(&[3, 4, 5]),
            limit: rng.gen_range(1, 3) as usize,
            character: CharacterStats {
                char_class: CharClass::Paladin,
                use_bo: false,
                base_hell_res: -40,
                base_max_fr: rng.pick(&[0, 3, 6, 10]),
                base_max_lr: rng.pick(&[0, 3, 6, 10]),
                base_max_cr: rng.pick(&[0, 3, 6, 10]),
                base_max_pr: rng.pick(&[0, 3, 6, 10]),
                base_str: 50,
                base_dex: 20,
                ..Default::default()
            },
            target: TargetProfile {
                target_def: 400,
                ..Default::default()
            },
            skills: SkillModel::Melee(MeleeSkillModel {
                aura_hit_dmg: if uses_dps {
                    vec![100.0, 120.0, 140.0]
                } else {
                    Vec::new()
                },
                aura_pulse_dps: if uses_dps {
                    vec![20.0, 25.0, 30.0]
                } else {
                    Vec::new()
                },
                action_ed: if uses_dps {
                    vec![0, 20, 40]
                } else {
                    Vec::new()
                },
                action_hits: if uses_dps { vec![1, 2, 3] } else { Vec::new() },
                action_ar_pct: if uses_dps {
                    vec![0, 10, 20]
                } else {
                    Vec::new()
                },
                aura_ar_pct: if uses_dps { vec![0, 0, 0] } else { Vec::new() },
                has_aura: uses_dps,
                ..Default::default()
            }),
            ..Default::default()
        };
        let expected = brute_force_top_scores(&items, &charms, &c, mode);
        let actual: Vec<BuildScore> = optimize_builds_core(&items, &charms, &c)
            .unwrap()
            .iter()
            .map(|r| validate_and_score_result(r, &c, mode))
            .collect();
        let full_parity = uses_dps || mode == SearchMode::Leveling || !include_skill_charm;
        if full_parity {
            let top3 = |v: &[BuildScore]| {
                v.iter()
                    .map(|s| (s.primary, s.secondary, s.tertiary))
                    .collect::<Vec<_>>()
            };
            if top3(&actual) != top3(&expected) {
                mismatches.push(format!("seed={seed_idx} ({mode_str}/{offense_str}): actual={actual:?} expected={expected:?}"));
            }
        } else {
            let prim = |v: &[BuildScore]| v.iter().map(|s| s.primary).collect::<Vec<_>>();
            if prim(&actual) != prim(&expected) {
                mismatches.push(format!("seed={seed_idx} ({mode_str}/{offense_str}): actual={actual:?} expected={expected:?}"));
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "passive max-res parity failed:\n{}",
        mismatches.join("\n")
    );
}

#[test]
fn test_exhaustive_brute_force_paladin_leveling_modes() {
    let mut rng = SplitMix64(0x9a1a_d100_cafe_babe);
    let mut mismatches = Vec::new();
    for seed_idx in 0..60 {
        let mut items = Vec::new();
        for &slot in TEST_EQUIP_SLOTS {
            let count = rng.gen_range(1, 3) as usize;
            for j in 0..count {
                let mut it = mk_item(
                    &format!("pal_{slot}_{j}_{seed_idx}"),
                    slot,
                    rng.pick(&[0, 10, 20]),
                    rng.pick(&[0, 10, 20]),
                    rng.pick(&[0, 1]),
                    rng.gen_range(0, 25),
                    0,
                );
                it.stats.class_skills = rng.pick(&[0, 0, 1]);
                it.stats.primary_skill = rng.pick(&[0, 0, 2, 4]);
                it.stats.ias = rng.pick(&[0, 10, 20]);
                it.stats.cb = rng.pick(&[0, 15, 25]);
                it.stats.cbf = rng.pick(&[0, 0, 1]);
                it.stats.pdr_pct = rng.pick(&[0, 10]);
                it.stats.life_leech = rng.pick(&[0, 5]);
                it.stats.max_fr = rng.pick(&[0, 0, 5]);
                it.stats.frw = rng.pick(&[0, 10, 20]);
                it.stats.life = rng.pick(&[0, 20]);
                it.stats.str_bonus = rng.pick(&[0, 10]);
                it.stats.dex_bonus = rng.pick(&[0, 10]);
                it.req_str = rng.pick(&[0, 45, 75]);
                it.req_dex = rng.pick(&[0, 20]);
                it.stats.defense = rng.gen_range(5, 80);
                if matches!(slot, "gloves" | "belt" | "helm") && j == 0 && rng.gen_range(0, 2) == 0
                {
                    it.set_group = SetId::new(1);
                    it.set_item_id = match slot {
                        "gloves" => 101,
                        "belt" => 102,
                        _ => 103,
                    };
                    let b2 = Stats {
                        ias: rng.pick(&[0, 20, 30]),
                        fr: rng.pick(&[0, 15]),
                        life: rng.pick(&[0, 25]),
                        ..Default::default()
                    };
                    let b3 = Stats {
                        all_skills: rng.pick(&[0, 1]),
                        ..Default::default()
                    };
                    it.set_bonuses = vec![(2, b2), (3, b3)];
                }
                items.push(it);
            }
        }
        items.push(mk_item(
            &format!("w2h_{seed_idx}"),
            "weapon2h",
            0,
            0,
            1,
            10,
            0,
        ));
        items.push(mk_item(&format!("r0_{seed_idx}"), "ring", 10, 0, 0, 15, 0));
        let mut r1 = mk_item(&format!("r1_{seed_idx}"), "ring", 0, 0, 1, 10, 0);
        if rng.gen_range(0, 2) == 0 {
            r1.set_group = SetId::new(1);
            r1.set_item_id = 104;
            let b2 = Stats {
                life: 20,
                ..Default::default()
            };
            r1.set_bonuses = vec![(2, b2)];
        }
        items.push(r1);

        let charms: Vec<CharmSpec> = (0..5)
            .map(|j| CharmSpec {
                name: format!("pch_{j}_{seed_idx}"),
                size: rng.pick(&[1, 2, 3]),
                loc: "inv".to_string(),
                skills: if j == 0 { 1 } else { 0 },
                fhr: rng.pick(&[0, 5, 12]),
                frw: rng.pick(&[0, 3, 5]),
                fr: rng.gen_range(0, 18),
                lr: rng.gen_range(0, 18),
                cr: rng.gen_range(0, 18),
                pr: rng.gen_range(0, 18),
                life: rng.pick(&[0, 10, 15]),
                str_bonus: rng.pick(&[0, 5]),
                ..Default::default()
            })
            .collect();

        let (mode_str, mode, offense_str) = match seed_idx % 5 {
            0 => ("leveling", SearchMode::Leveling, "caster"),
            1 => ("leveling", SearchMode::Leveling, "melee"),
            2 => ("leveling-res", SearchMode::LevelingRes, "smite"),
            3 => ("leveling", SearchMode::Leveling, "smite"),
            _ => ("max-res", SearchMode::MaxRes, "caster"),
        };
        let c = BuildConstraints {
            offense: offense_str.parse().unwrap(),
            mode,
            min_fcr: rng.pick(&[0, 9]),
            min_fhr: rng.pick(&[0, 7, 15, 27]),
            min_fr: rng.pick(&[0, 30]),
            min_lr: rng.pick(&[0, 30]),
            min_cr: rng.pick(&[0, 30]),
            min_pr: 0,
            max_charm_slots: rng.pick(&[3, 4, 6]),
            limit: rng.gen_range(1, 3) as usize,
            character: CharacterStats {
                char_class: CharClass::Paladin,
                use_bo: false,
                base_hell_res: 0,
                base_str: rng.pick(&[50, 70]),
                base_dex: rng.pick(&[20, 35]),
                ..Default::default()
            },
            ..Default::default()
        };
        let expected: Vec<BuildScore> = brute_force_top_scores(&items, &charms, &c, mode);
        let actual: Vec<BuildScore> = optimize_builds_core(&items, &charms, &c)
            .unwrap()
            .iter()
            .map(|r| validate_and_score_result(r, &c, mode))
            .collect();
        let top_prefix = |scores: &[BuildScore]| -> Vec<(i32, i32, i32)> {
            scores
                .iter()
                .map(|s| match mode {
                    SearchMode::MaxRes => (s.primary, s.secondary, 0),
                    _ => (s.primary, s.secondary, s.tertiary),
                })
                .collect()
        };
        if top_prefix(&actual) != top_prefix(&expected) {
            mismatches.push(format!(
                "seed={seed_idx} mode={mode_str} offense={offense_str}: actual={actual:?} expected={expected:?}"
            ));
        }
    }
    assert!(
        mismatches.is_empty(),
        "Paladin optimizer diverged from brute force:\n{}",
        mismatches.join("\n")
    );
}

#[test]
fn test_fixed_gear_keeps_zero_stat_equipped_items() {
    let bow = mk_item("Raven Claw", "weapon2h", 0, 0, 0, 0, 0);
    let amulet = mk_item("Angelic Wings", "amulet", 0, 0, 0, 0, 0);
    let helm = mk_item("Tarnhelm", "helm", 0, 0, 1, 0, 25);
    let armor = mk_item("Stealth", "armor", 25, 25, 0, 0, 0);
    let belt = mk_item("Sigon's Wrap", "belt", 0, 0, 0, 0, 0);
    let gloves = mk_item("Sigon's Gage", "gloves", 0, 0, 0, 0, 0);
    let boots = mk_item("Tearhaunch", "boots", 0, 0, 0, 10, 0);
    let ring1 = mk_item("Angelic Halo", "ring", 0, 0, 0, 0, 0);
    let ring2 = mk_item("Manald Heal", "ring", 0, 0, 0, 0, 0);

    let items = vec![bow, helm, armor, amulet, belt, gloves, boots, ring1, ring2];
    let c_fixed = BuildConstraints {
        mode: SearchMode::LevelingRes,
        min_fcr: 0,
        min_fhr: 15,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        limit: 3,
        gear_policy: GearPolicy::AllFixed,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            use_bo: false,
            base_hell_res: 0,
            ..Default::default()
        },
        ..Default::default()
    };
    let res = optimize_builds_core(&items, &[], &c_fixed).unwrap();
    assert_eq!(res.len(), 1);
    assert_eq!(res[0].items[0].name, "Raven Claw");
    assert_eq!(res[0].items[1].name, "(empty)");
    assert_eq!(res[0].items[4].name, "Angelic Wings");
    assert_eq!(res[0].items[5].name, "Sigon's Wrap");
    assert_eq!(res[0].items[6].name, "Sigon's Gage");
    assert_eq!(res[0].items[8].name, "Angelic Halo");
    assert_eq!(res[0].items[9].name, "Manald Heal");
}

#[test]
fn test_set_bonus_2pc_unlocks_ias_and_ignores_duplicate_rings() {
    let b2_ias = Stats {
        ias: 30,
        ..Default::default()
    };
    let b3_mf = Stats {
        mf: 50,
        ..Default::default()
    };

    let mut sigon_gloves = mk_item("Sigon's Gage", "gloves", 0, 0, 0, 0, 0);
    sigon_gloves.stats.str_bonus = 10;
    sigon_gloves.set_group = SetId::new(10);
    sigon_gloves.set_item_id = 35;
    sigon_gloves.set_bonuses = vec![(2, b2_ias)];

    let mut sigon_belt = mk_item("Sigon's Wrap", "belt", 0, 0, 0, 0, 0);
    sigon_belt.stats.fr = 20;
    sigon_belt.stats.life = 20;
    sigon_belt.set_group = SetId::new(10);
    sigon_belt.set_item_id = 39;

    let mut sigon_boots = mk_item("Sigon's Sabot", "boots", 0, 0, 0, 0, 0);
    sigon_boots.stats.frw = 20;
    sigon_boots.stats.cr = 40;
    sigon_boots.set_group = SetId::new(10);
    sigon_boots.set_item_id = 38;
    sigon_boots.set_bonuses = vec![(3, b3_mf)];

    let mut magefist = mk_item("Magefist", "gloves", 20, 0, 0, 0, 0);
    magefist.stats.class_skills = 1;

    let mut halo_1 = mk_item("Angelic Halo A", "ring", 0, 0, 0, 0, 0);
    halo_1.stats.life = 20;
    halo_1.set_group = SetId::new(20);
    halo_1.set_item_id = 52;
    let angel_b2 = Stats {
        life: 75,
        ..Default::default()
    };
    let halo_b2 = Stats {
        mana: 50,
        ..Default::default()
    };
    let mut halo_2 = mk_item("Angelic Halo B", "ring", 0, 0, 0, 0, 0);
    halo_2.stats.life = 20;
    halo_2.set_group = SetId::new(20);
    halo_2.set_item_id = 52;
    halo_2.set_bonuses = vec![(2, halo_b2)];

    let mut angel_amu = mk_item("Angelic Wings", "amulet", 0, 0, 0, 0, 0);
    angel_amu.set_group = SetId::new(20);
    angel_amu.set_item_id = 53;
    angel_amu.set_bonuses = vec![(2, angel_b2)];

    let plain_boots = mk_item("Plain Boots", "boots", 0, 0, 0, 0, 0);
    let armor_res = mk_item("Smoke", "armor", 0, 20, 0, 75, 0);

    let items = vec![
        sigon_gloves,
        magefist,
        sigon_belt,
        sigon_boots,
        plain_boots,
        armor_res,
        halo_1.clone(),
        halo_2.clone(),
    ];
    let c_ias = BuildConstraints {
        offense: OffenseProfile::Melee,
        allow_mf: false,
        mode: SearchMode::LevelingRes,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 75,
        min_lr: 75,
        min_cr: 75,
        min_pr: 75,
        limit: 3,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            use_bo: false,
            base_hell_res: 0,
            ..Default::default()
        },
        ..Default::default()
    };
    let res = optimize_builds_core(&items, &[], &c_ias).unwrap();
    assert!(!res.is_empty());
    // 1. Sigon's 2pc (+30 IAS = 30 leveling_offense) beats Magefist (+1 skill = 20)
    assert_eq!(res[0].items[6].name, "Sigon's Gage");
    assert_eq!(res[0].items[5].name, "Sigon's Wrap");
    assert_eq!(res[0].ias, 30);
    // 2. allow_mf=false prevents picking Sigon's Sabot when Sigon's Gage + Wrap would trigger 3pc +50% MF
    assert_ne!(res[0].items[7].name, "Sigon's Sabot");
    assert_eq!(res[0].mf, 0);
    // 3. Two identical Angelic Halo rings (set_item_id=52) must NOT unlock 2pc bonuses
    assert_eq!(res[0].life_no_bo, 20 + 20 + 20);
    assert_eq!(res[0].mana_bo, 0);

    // Adding Angelic Wings (distinct set_item_id=53) DOES unlock 2pc +75 Life & +50 Mana!
    let mut items_with_amu = items;
    items_with_amu.push(angel_amu);
    let res_amu = optimize_builds_core(&items_with_amu, &[], &c_ias).unwrap();
    assert_eq!(res_amu[0].items[4].name, "Angelic Wings");
    assert_eq!(res_amu[0].life_no_bo, 20 + 20 + 20 + 75);
    assert_eq!(res_amu[0].mana_bo, 50);

    // 4. Synthetic set items with default `set_item_id == 0` receive distinct negative IDs in
    //    `normalize_set_items` so `single_set_sig` / `pair_set_sig` do not prune one against another.
    let mut anon_a = mk_item("Anon Set Weapon A", "weapon", 0, 0, 0, 0, 0);
    anon_a.stats.life = 10;
    anon_a.set_group = SetId::new(99);
    let mut anon_b = mk_item("Anon Set Weapon B", "weapon", 0, 0, 0, 0, 0);
    anon_b.stats.life = 5;
    anon_b.set_group = SetId::new(99);
    let mut anon_shield = mk_item("Anon Set Shield", "shield", 0, 0, 0, 0, 0);
    anon_shield.set_group = SetId::new(99);
    let anon_bonus = Stats {
        ias: 20,
        ..Default::default()
    };
    anon_a.set_bonuses = vec![(2, anon_bonus)];
    anon_b.set_bonuses = vec![(2, anon_bonus)];
    let norm = normalize_set_items(
        &[anon_a, anon_b, anon_shield],
        &BuildConstraints::default(),
        false,
        false,
    );
    assert_eq!(norm.len(), 3);
    assert_eq!(norm[0].set_item_id, -1);
    assert_eq!(norm[1].set_item_id, -2);
    assert_eq!(norm[2].set_item_id, -3);
}

#[test]
fn test_power_mode_pruning_respects_primary_skill_bonus() {
    // Regression test: Power mode must include `primary_skill` in `can_prune_by_score`
    // and `item_sort_key` so branches achieving higher `eff_primary` via `primary_skill`
    // are not unsoundly pruned once an incumbent has `primary_skill > 0`.
    let mut helm_incumbent = mk_item("Incumbent Helm", "helm", 0, 0, 2, 0, 0);
    helm_incumbent.stats.primary_skill = 2; // eff_primary = 4, req_str = 0
    let mut helm_high = mk_item("High Primary Helm", "helm", 0, 0, 0, 0, 0);
    helm_high.stats.primary_skill = 6; // eff_primary = 6, req_str = 50
    helm_high.req_str = 50;

    // Two weapons tried at depth 0:
    // `w_fast` (+1 all_skills, 0 str) is sorted first; with `helm_incumbent` it yields eff_primary = 5.
    // `w_str` (+0 skills, +50 str) is tried second; at depth 0 its `all_skills` is 0, so without
    // `primary_skill` in `suf[1]` (`ub_ch`), its upper bound would be `0 + 2 = 2 < cutoff (5)` and
    // prune before reaching `helm_high` (total eff_primary = 6)!
    let w_fast = mk_item("Fast Weapon", "weapon", 0, 0, 1, 0, 0);
    let mut w_str = mk_item("Strength Weapon", "weapon", 0, 0, 0, 0, 0);
    w_str.stats.str_bonus = 50;

    let c = BuildConstraints {
        mode: SearchMode::Power,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        limit: 1,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            use_bo: false,
            base_hell_res: 0,
            ..Default::default()
        },
        ..Default::default()
    };
    let res = optimize_builds_core(&[w_fast, w_str, helm_incumbent, helm_high], &[], &c).unwrap();
    assert_eq!(res.len(), 1);
    assert_eq!(res[0].items[2].name, "High Primary Helm");
    assert_eq!(res[0].skills + res[0].primary_skill_bonus, 6);
}

#[test]
fn test_prune_candidates_does_not_crowd_out_distinct_names_with_duplicate_rolls() {
    // Regression test: three rolls of "Harlequin Crest" differing in a non-dominating stat
    // (e.g., trade-off between defense and life) must not count as 2 distinct dominator names
    // and prune "Tarnhelm" when `limit == 2`, because all "Harlequin Crest" builds with equal
    // `(skills, fcr_bp, fhr_bp, mf)` collapse to 1 `BuildSig` in `TopResults`.
    let mut shako_a = mk_item("Harlequin Crest", "helm", 0, 0, 2, 0, 50);
    shako_a.stats.defense = 141;
    shako_a.stats.life = 10;
    let mut shako_b = mk_item("Harlequin Crest", "helm", 0, 0, 2, 0, 50);
    shako_b.stats.defense = 130;
    shako_b.stats.life = 20;
    let mut tarnhelm = mk_item("Tarnhelm", "helm", 0, 0, 1, 0, 40);
    tarnhelm.stats.defense = 10;

    let c = BuildConstraints {
        mode: SearchMode::Mf,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        limit: 2,
        character: CharacterStats {
            base_hell_res: 0,
            ..Default::default()
        },
        ..Default::default()
    };
    let res = optimize_builds_core(&[shako_a, shako_b, tarnhelm], &[], &c).unwrap();
    assert_eq!(res.len(), 2);
    assert_eq!(res[0].items[2].name, "Harlequin Crest");
    assert_eq!(res[1].items[2].name, "Tarnhelm");
}

#[test]
fn test_non_caster_offense_zeroes_fcr_weight_against_manald_heal() {
    // Regression test: for non-caster offense profiles (Melee / Smite), FCR must carry
    // 0 weight in item pruning, ring-pair dedup, and build scoring so Manald Heal (+20 Life,
    // +10% FCR, 20% Mana Regen, 5% Mana Leech) does not beat resist/stat rings like Beast Gyre
    // (+29% LR, +16% CR, +10% FCR) or Angelic Halo (+20 Life, 0% FCR).
    let mut manald_a = mk_item("Manald Heal", "ring", 10, 0, 0, 0, 0);
    manald_a.stats.life = 20;
    let mut manald_b = mk_item("Manald Heal", "ring", 10, 0, 0, 0, 0);
    manald_b.stats.life = 20;

    let mut beast_gyre = mk_item("Beast Gyre", "ring", 10, 0, 0, 0, 0);
    beast_gyre.stats.lr = 29;
    beast_gyre.stats.cr = 16;

    let mut angelic_halo = mk_item("Angelic Halo", "ring", 0, 0, 0, 0, 0);
    angelic_halo.stats.life = 20;

    let c = BuildConstraints {
        offense: OffenseProfile::Melee,
        mode: SearchMode::Leveling,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        limit: 1,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            use_bo: false,
            base_hell_res: 0,
            ..Default::default()
        },
        ..Default::default()
    };
    // 1. Beast Gyre (+29 LR, +16 CR) + Angelic Halo (+20 Life) beats double Manald Heal
    let res = optimize_builds_core(
        &[angelic_halo.clone(), manald_a.clone(), manald_b, beast_gyre],
        &[],
        &c,
    )
    .unwrap();
    assert_eq!(res.len(), 1);
    let ring_names: Vec<&str> = res[0].items[8..10]
        .iter()
        .map(|i| i.name.as_str())
        .collect();
    assert!(ring_names.contains(&"Beast Gyre"));
    assert!(ring_names.contains(&"Angelic Halo"));
    assert!(!ring_names.contains(&"Manald Heal"));

    // 2. When resists are already capped (75/75/75/75), Angelic Halo (+20 Life, 0 FCR)
    //    is treated as stat-equivalent to Manald Heal (+20 Life, +10 FCR) for melee.
    let armor_capped = mk_item("Smoke", "armor", 0, 0, 0, 75, 0);
    let res_capped =
        optimize_builds_core(&[armor_capped, angelic_halo, manald_a], &[], &c).unwrap();
    assert_eq!(res_capped.len(), 1);
}

#[test]
fn test_locality_tiebreaker_order_equipped_inv_stash_shared_mule() {
    // Regression test: when items have identical modeled stats, candidate sorting, pruning,
    // and leaf BuildScore tiebreaking must prefer:
    // Equipped > Swap > Char Inv > Char Stash > Shared Stash > Mule
    // regardless of input order or inactive optimistic set bonuses in `max_total_stats()`.
    let mk_ring = |name: &str, loc: &str| {
        let mut r = mk_item(name, "ring", 0, 0, 0, 0, 0);
        r.loc = loc.to_string();
        r.stats.life = 20;
        r
    };

    let r_mule = mk_ring("Ring Mule", "mule_charms Inv");
    let r_shared = mk_ring("Ring Shared", "Stash Tab 1");
    let r_stash = mk_ring("Ring Char Stash", "smite Stash");
    let r_inv = mk_ring("Ring Char Inv", "smite Inv");
    let r_eq = mk_ring("Ring Equipped", "smite Equipped");

    let c = BuildConstraints {
        offense: OffenseProfile::Melee,
        mode: SearchMode::Leveling,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 75,
        min_lr: 75,
        min_cr: 75,
        min_pr: 75,
        limit: 1,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            use_bo: false,
            base_hell_res: 75,
            ..Default::default()
        },
        ..Default::default()
    };

    // Pass rings in reverse locality order (Mule first, Equipped last):
    // top 2 rings chosen must be Equipped and Char Inv.
    let res = optimize_builds_core(
        &[
            r_mule.clone(),
            r_shared.clone(),
            r_stash.clone(),
            r_inv.clone(),
            r_eq,
        ],
        &[],
        &c,
    )
    .unwrap();
    assert_eq!(res.len(), 1);
    assert_eq!(res[0].items[8].name, "Ring Equipped");
    assert_eq!(res[0].items[9].name, "Ring Char Inv");

    // Without Equipped, top 2 must be Char Inv and Char Stash.
    let res2 = optimize_builds_core(
        &[r_mule.clone(), r_shared.clone(), r_stash.clone(), r_inv],
        &[],
        &c,
    )
    .unwrap();
    assert_eq!(res2[0].items[8].name, "Ring Char Inv");
    assert_eq!(res2[0].items[9].name, "Ring Char Stash");

    // Without Char Inv, top 2 must be Char Stash and Shared Stash (beating Mule).
    let res3 = optimize_builds_core(&[r_mule, r_shared, r_stash], &[], &c).unwrap();
    assert_eq!(res3[0].items[8].name, "Ring Char Stash");
    assert_eq!(res3[0].items[9].name, "Ring Shared");
}

#[test]
fn test_paladin_dps_zeal_vs_bow_fallback_and_brute_force_parity() {
    let kinemil = ItemSpec {
        name: "Kinemil's Awl".to_string(),
        slot: Slot::Weapon2h,            // 6-38 fire
        wep_phys_2x: Half::from_raw(68), // ~34 avg
        wep_str_pct: 100,
        wep_dex_pct: 0,
        wsm: 0,
        wclass: Some(WeaponClass::TwoHandSwing),
        can_zeal: true,
        stats: Stats {
            aura_skill_bonus: 6,
            flat_elem_2x: Half::from_raw(44),
            ..Default::default()
        },
        ..Default::default()
    };
    let fast_1h = ItemSpec {
        name: "Fast Flail".to_string(),
        slot: Slot::Weapon,
        wep_phys_2x: Half::from_raw(25),
        wep_str_pct: 100,
        wep_dex_pct: 0,
        wsm: -10,
        wclass: Some(WeaponClass::OneHandSwing),
        can_zeal: true,
        stats: Stats {
            ias: 20,
            ..Default::default()
        },
        ..Default::default()
    };
    let thrust_1h = ItemSpec {
        name: "Thrust Spear".to_string(),
        slot: Slot::Weapon,
        wep_phys_2x: Half::from_raw(25),
        wep_str_pct: 100,
        wep_dex_pct: 0,
        wsm: -10,
        wclass: Some(WeaponClass::OneHandThrust),
        can_zeal: true,
        stats: Stats {
            ias: 20,
            ..Default::default()
        },
        ..Default::default()
    };
    let bow = ItemSpec {
        name: "Raven Claw".to_string(),
        slot: Slot::Weapon2h,
        wep_phys_2x: Half::from_raw(22),
        wep_str_pct: 0,
        wep_dex_pct: 100,
        wsm: 0,
        wclass: Some(WeaponClass::Bow),
        can_zeal: false,
        ..Default::default()
    };
    let shield = ItemSpec {
        name: "Res Shield".to_string(),
        slot: Slot::Shield,
        stats: Stats {
            fr: 40,
            lr: 40,
            cr: 40,
            pr: 40,
            ..Default::default()
        },
        ..Default::default()
    };
    let gloves_ias = ItemSpec {
        name: "IAS Gloves".to_string(),
        slot: Slot::Gloves,
        stats: Stats {
            ias: 20,
            ..Default::default()
        },
        ..Default::default()
    };
    let helm_sk = ItemSpec {
        name: "Skill Helm".to_string(),
        slot: Slot::Helm,
        stats: Stats {
            all_skills: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    let charms = vec![
        CharmSpec {
            name: "Offensive Aura GC".to_string(),
            size: 3,
            aura_skills: 1,
            ..Default::default()
        },
        CharmSpec {
            name: "Combat GC".to_string(),
            size: 3,
            action_skills: 1,
            ..Default::default()
        },
        CharmSpec {
            name: "Res SC".to_string(),
            size: 1,
            fr: 10,
            lr: 10,
            cr: 10,
            pr: 10,
            ..Default::default()
        },
    ];
    let items = vec![
        kinemil.clone(),
        fast_1h.clone(),
        thrust_1h.clone(),
        bow.clone(),
        shield,
        gloves_ias,
        helm_sk,
    ];
    let mut c = BuildConstraints {
        offense: OffenseProfile::Zeal,
        mode: SearchMode::Leveling,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 6,
        limit: 3,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            base_hell_res: 0,
            base_str: 60,
            base_dex: 20,
            use_bo: false,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            aura_hit_dmg: (0..=15).map(|b| 350.0 + f64::from(b) * 40.0).collect(),
            aura_pulse_dps: (0..=15).map(|b| 30.0 + f64::from(b) * 3.5).collect(),
            action_ed: vec![12; 16],
            action_hits: (0..=15).map(|b| (2 + b).min(5)).collect(),
            has_aura: true,
            ..Default::default()
        }),
        ..Default::default()
    };

    // 1. Verify brute-force parity in both Leveling and LevelingRes modes.
    for (mode_str, mode_enum) in [
        ("leveling", SearchMode::Leveling),
        ("leveling-res", SearchMode::LevelingRes),
    ] {
        c.mode = mode_enum;
        let opt = optimize_builds_core(&items, &charms, &c).unwrap();
        let bf = brute_force_top_scores(&items, &charms, &c, mode_enum);
        let opt_scores: Vec<BuildScore> = opt
            .iter()
            .map(|r| {
                let mut sc = validate_and_score_result(r, &c, mode_enum);
                sc.locality = 0;
                sc
            })
            .collect();
        assert_eq!(opt_scores[0], bf[0], "top score mismatch in {mode_str}");
    }

    // 2. Verify bow falls back to Attack (used_zeal == false) and 1hs beats 1ht (F_last 15 vs 17).
    let s = Stats {
        str_bonus: 60,
        dex_bonus: 20,
        ias: 20,
        ..Default::default()
    };
    let rc = &c;
    let (bow_dps, _, _, _, bow_zeal) = OffenseProfile::Zeal.compute_dps(bow.hand_weapon(), s, rc);
    let (flail_dps, _, _, _, flail_zeal) =
        OffenseProfile::Zeal.compute_dps(fast_1h.hand_weapon(), s, rc);
    let (thrust_dps, _, _, _, thrust_zeal) =
        OffenseProfile::Zeal.compute_dps(thrust_1h.hand_weapon(), s, rc);
    assert!(!bow_zeal);
    assert!(flail_zeal && thrust_zeal);
    assert!(
        flail_dps > thrust_dps,
        "1hs F_last=15 must out-DPS 1ht F_last=17"
    );
    assert!(
        flail_dps > bow_dps,
        "1h Zeal must out-DPS bow Attack fallback"
    );

    // 3. Verify Zeal cycle IAS BP and rollback/last frames (1hs wsm=0 @ 40% IAS -> BP 32%, 6/11f).
    let sword = ItemSpec {
        name: "Broad Sword".into(),
        slot: Slot::Weapon,
        wclass: Some(WeaponClass::OneHandSwing),
        wsm: 0,
        can_zeal: true,
        ..Default::default()
    };
    let (_, bp40, f_roll, f_last, used_zeal) =
        OffenseProfile::Zeal.attack_rate_and_frames(sword.hand_weapon(), 40, 5, 0);
    assert!(used_zeal);
    assert_eq!((bp40, f_roll, f_last), (32, 6, 11));
}

#[test]
fn paladin_explosive_arrow_splash_targets_and_brute_force_parity() {
    let spirit = ItemSpec {
        name: "Spirit".into(),
        slot: Slot::Weapon,
        wclass: Some(WeaponClass::OneHandSwing),
        wsm: 0,
        wep_phys_2x: Half::from_raw(34),
        wep_str_pct: 100,
        can_zeal: true,
        stats: Stats {
            all_skills: 2,
            ..Default::default()
        },
        ..Default::default()
    };
    let shield = ItemSpec {
        name: "Sigon's Guard".into(),
        slot: Slot::Shield,
        stats: Stats {
            all_skills: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    let raven_claw = ItemSpec {
        name: "Raven Claw".into(),
        slot: Slot::Weapon2h,
        wclass: Some(WeaponClass::Bow),
        wsm: 0,
        wep_phys_2x: Half::from_raw(20),
        wep_dex_pct: 100,
        can_zeal: false,
        splash_fire: true,
        splash_fire_2x: Half::from_raw(44), // lvl 3 Exploding Arrow (17-27)
        ..Default::default()
    };
    let items = vec![spirit, shield, raven_claw];
    let mut c = BuildConstraints {
        offense: OffenseProfile::Melee,
        mode: SearchMode::Leveling,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 0,
        limit: 2,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            base_hell_res: 0,
            base_str: 50,
            base_dex: 50,
            use_bo: false,
            ..Default::default()
        },
        target: TargetProfile {
            targets: 1,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            aura_hit_dmg: (0..=10).map(|b| 400.0 + f64::from(b) * 45.0).collect(),
            aura_pulse_dps: (0..=10).map(|b| 35.0 + f64::from(b) * 4.0).collect(),
            action_ed: vec![0],
            action_hits: vec![1],
            has_aura: true,
            aura_is_fire: true,
            ..Default::default()
        }),
        ..Default::default()
    };

    // Low AR (base_dex=50 => 57% melee CTH): auto-hit Exploding Arrow + Holy Fire beats Spirit even at 1 target.
    let res1_low_ar = optimize_builds_core(&items, &[], &c).unwrap();
    assert_eq!(res1_low_ar[0].items[0].name, "Raven Claw");

    // High AR (base_dex=500 => ~93% melee CTH): 1H + shield (+3 skills) beats Raven Claw on single target.
    c.character.base_dex = 500;
    let res1 = optimize_builds_core(&items, &[], &c).unwrap();
    assert_eq!(res1[0].items[0].name, "Spirit");

    // 3 targets with Holy Fire: Raven Claw fire splash wins and matches brute force.
    c.target.targets = 3;
    let res3 = optimize_builds_core(&items, &[], &c).unwrap();
    assert_eq!(res3[0].items[0].name, "Raven Claw");
    let bf3 = brute_force_top_scores(&items, &[], &c, SearchMode::Leveling);
    let mut sc3 = validate_and_score_result(&res3[0], &c, SearchMode::Leveling);
    sc3.locality = 0;
    assert_eq!(sc3, bf3[0]);

    // 3 targets with non-fire aura (Holy Freeze/Shock): aura on-hit does NOT splash, Spirit wins.
    if let SkillModel::Melee(ref mut m) = c.skills {
        m.aura_is_fire = false;
    }
    let res_cold = optimize_builds_core(&items, &[], &c).unwrap();
    assert_eq!(res_cold[0].items[0].name, "Spirit");

    // 3 targets with Holy Fire in Zeal mode: ranged weapons (Raven Claw) are excluded; Spirit Zeals.
    c.offense = OffenseProfile::Zeal;
    if let SkillModel::Melee(ref mut m) = c.skills {
        m.aura_is_fire = true;
        m.action_hits = vec![5; 11];
    }
    let res_zeal = optimize_builds_core(&items, &[], &c).unwrap();
    assert_eq!(res_zeal[0].items[0].name, "Spirit");
    assert!(res_zeal[0].used_zeal);
}

#[test]
fn sorc_blizzard_caster_dps_cold_pct_fcr_and_brute_force_parity() {
    use crate::types::mk_test_item;
    let mut fathom = mk_test_item("Death's Fathom", "weapon", 20, 0, 3, 20, 0);
    fathom.stats.cold_dmg_pct = 25;
    let hoto = mk_test_item("Heart of the Oak", "weapon", 40, 0, 3, 35, 0);
    let mut nightwing = mk_test_item("Nightwing's Veil", "helm", 0, 0, 2, 0, 0);
    nightwing.stats.cold_dmg_pct = 15;
    let shako = mk_test_item("Harlequin Crest", "helm", 0, 0, 2, 0, 50);
    let spirit = mk_test_item("Spirit", "shield", 35, 55, 2, 35, 0);
    let viper = mk_test_item("Skin of the Vipermagi", "armor", 30, 0, 1, 30, 0);
    let arach = mk_test_item("Arachnid Mesh", "belt", 20, 0, 1, 0, 0);
    let trang = mk_test_item("Trang-Oul's Claws", "gloves", 20, 0, 0, 0, 0);
    let items = vec![fathom, hoto, nightwing, shako, spirit, viper, arach, trang];

    let mut c = BuildConstraints {
        offense: OffenseProfile::Caster,
        mode: SearchMode::Power,
        min_fcr: 105,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 0,
        limit: 2,
        character: CharacterStats {
            char_class: CharClass::Sorceress,
            base_hell_res: 0,
            use_bo: false,
            ..Default::default()
        },
        target: TargetProfile {
            targets: 1,
            ..Default::default()
        },
        skills: SkillModel::Caster(CasterSkillModel {
            blizz_dmg: (0..=20).map(|b| 2200.0 + f64::from(b) * 260.0).collect(),
            filler_dmg: (0..=20).map(|b| 1400.0 + f64::from(b) * 160.0).collect(),
            filler_is_aoe: false,
            ..Default::default()
        }),
        ..Default::default()
    };

    let opt = optimize_builds_core(&items, &[], &c).unwrap();
    let bf = brute_force_top_scores(&items, &[], &c, SearchMode::Power);
    let mut sc = validate_and_score_result(&opt[0], &c, SearchMode::Power);
    sc.locality = 0;
    assert_eq!(sc, bf[0]);
    // Death's Fathom (+25% cold) + Nightwing's (+15% cold) must beat HOTO + Shako at 105% FCR.
    let names: Vec<&str> = opt[0].items.iter().map(|i| i.name.as_str()).collect();
    assert!(names.contains(&"Death's Fathom"));
    assert!(names.contains(&"Nightwing's Veil"));
    assert!(opt[0].dps > 0.0);

    // AoE filler (Glacial Spike) scales with targets; single-target filler (Ice Blast) does not.
    let s = Stats {
        all_skills: 10,
        fcr: 105,
        cold_dmg_pct: 40,
        ..Default::default()
    };
    let dps_ib_1 = OffenseProfile::Caster.compute_caster_dps(s, &c);
    c.target.targets = 3;
    let dps_ib_3 = OffenseProfile::Caster.compute_caster_dps(s, &c);
    if let SkillModel::Caster(ref mut m) = c.skills {
        m.filler_is_aoe = true;
    }
    let dps_gs_3 = OffenseProfile::Caster.compute_caster_dps(s, &c);
    assert!(dps_ib_3 > dps_ib_1);
    assert!(dps_gs_3 > dps_ib_3);

    // Verify discrete cycle monotonicity across all Sorceress FCR breakpoints (0..=200).
    let mut prev_dps = 0.0_f64;
    for &fcr in &[0, 9, 20, 37, 63, 105, 200] {
        let sf = Stats {
            all_skills: 10,
            fcr,
            cold_dmg_pct: 20,
            ..Default::default()
        };
        let d = OffenseProfile::Caster.compute_caster_dps(sf, &c);
        assert!(
            d >= prev_dps,
            "caster DPS must be monotone in FCR: {d} < {prev_dps} at {fcr}"
        );
        prev_dps = d;
    }
}

#[test]
fn test_hard_constraint_floors_and_brute_force_parity() {
    let mut ring_cbf = mk_item("Raven Frost", "ring", 0, 0, 0, 0, 0);
    ring_cbf.stats.cbf = 1;
    let mut ring_ll = mk_item("BK Ring", "ring", 1, 0, 0, 0, 0);
    ring_ll.stats.life_leech = 5;
    let mut ring_plain = mk_item("SOJ", "ring", 1, 0, 0, 0, 0);
    ring_plain.stats.mana = 50;

    let mut helm_cb = mk_item("G-Face", "helm", 0, 0, 30, 0, 0);
    helm_cb.stats.cb = 35;
    let mut helm_pdr = mk_item("Shako", "helm", 2, 0, 0, 0, 50);
    helm_pdr.stats.pdr_pct = 10;

    let mut gloves_ias = mk_item("Laying of Hands", "gloves", 0, 0, 0, 0, 0);
    gloves_ias.stats.ias = 20;
    let mut gloves_plain = mk_item("Magefist", "gloves", 0, 20, 0, 0, 0);
    gloves_plain.stats.life = 20;

    let mut belt_ias = mk_item("Goldwrap", "belt", 0, 0, 0, 0, 30);
    belt_ias.stats.ias = 10;
    let mut belt_pdr = mk_item("String of Ears", "belt", 0, 0, 0, 0, 0);
    belt_pdr.stats.pdr_pct = 15;
    belt_pdr.stats.life_leech = 7;

    let mut boots_frw = mk_item("Natalya's Soul", "boots", 0, 0, 0, 0, 0);
    boots_frw.stats.frw = 40;
    let mut boots_mf = mk_item("War Traveler", "boots", 0, 0, 0, 0, 50);
    boots_mf.stats.frw = 25;

    let items = vec![
        ring_cbf,
        ring_ll,
        ring_plain,
        helm_cb,
        helm_pdr,
        gloves_ias,
        gloves_plain,
        belt_ias,
        belt_pdr,
        boots_frw,
        boots_mf,
    ];

    let ch_frw_1 = CharmSpec {
        name: "Inertia SC 1".to_string(),
        size: 1,
        frw: 5,
        ..Default::default()
    };
    let ch_frw_2 = CharmSpec {
        name: "Inertia SC 2".to_string(),
        size: 1,
        frw: 5,
        ..Default::default()
    };
    let ch_mf_1 = CharmSpec {
        name: "Good Luck SC 1".to_string(),
        size: 1,
        mf: 7,
        ..Default::default()
    };
    let ch_mf_2 = CharmSpec {
        name: "Good Luck SC 2".to_string(),
        size: 1,
        mf: 7,
        ..Default::default()
    };
    let ch_sk = CharmSpec {
        name: "Skiller GC".to_string(),
        size: 3,
        skills: 1,
        ..Default::default()
    };
    let charms = vec![ch_frw_1, ch_frw_2, ch_mf_1, ch_mf_2, ch_sk];

    let base_c = BuildConstraints {
        offense: OffenseProfile::Melee,
        mode: SearchMode::Leveling,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 5,
        limit: 3,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            use_bo: false,
            base_hell_res: 75,
            ..Default::default()
        },
        ..Default::default()
    };

    // Case 1: CBF + IAS >= 30 + FRW >= 50 (needs 40 from boots + 10 from 2x Inertia SCs).
    let c1 = BuildConstraints {
        require_cbf: true,
        min_ias: 30,
        min_frw: 50,
        ..base_c.clone()
    };
    let opt1 = optimize_builds_core(&items, &charms, &c1).unwrap();
    let bf1 = brute_force_top_scores(&items, &charms, &c1, SearchMode::Leveling);
    assert!(!opt1.is_empty());
    assert_eq!(opt1.len(), bf1.len());
    for (r, exp) in opt1.iter().zip(bf1.iter()) {
        let mut sc = validate_and_score_result(r, &c1, SearchMode::Leveling);
        sc.locality = 0;
        assert_eq!(sc, *exp);
    }

    // Case 2: CB >= 35 + LL >= 7 + PDR >= 15 + MF >= 64 (50 boots + 14 from 2x MF SCs).
    let c2 = BuildConstraints {
        min_cb: 35,
        min_ll: 7,
        min_pdr: 15,
        min_mf: 64,
        ..base_c.clone()
    };
    let opt2 = optimize_builds_core(&items, &charms, &c2).unwrap();
    let bf2 = brute_force_top_scores(&items, &charms, &c2, SearchMode::Leveling);
    assert!(!opt2.is_empty());
    assert_eq!(opt2.len(), bf2.len());
    for (r, exp) in opt2.iter().zip(bf2.iter()) {
        let mut sc = validate_and_score_result(r, &c2, SearchMode::Leveling);
        sc.locality = 0;
        assert_eq!(sc, *exp);
    }

    // Case 3: Impossible FRW floor (needs 60, max is 40 + 10 = 50) returns empty cleanly.
    let c3 = BuildConstraints {
        min_frw: 60,
        ..base_c
    };
    assert!(
        optimize_builds_core(&items, &charms, &c3)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn test_global_set_bonuses_applied_once_and_respect_constraints() {
    // Sigon's Complete Steel global bonuses: 2pc = +10% LL, 3pc = +100 Def (applied ONCE per set, not per piece).
    let g2_ll = Stats {
        life_leech: 10,
        ..Default::default()
    };
    let g3_def = Stats {
        defense: 100,
        ..Default::default()
    };
    let global_bonuses = vec![(2, g2_ll), (3, g3_def)];

    // Sigon's Guard (shield): no item-level set_bonuses, only global_set_bonuses.
    let mut sigon_guard = mk_item("Sigon's Guard", "shield", 1, 0, 0, 0, 0);
    sigon_guard.set_group = SetId::new(1);
    sigon_guard.set_item_id = 41;
    sigon_guard.global_set_bonuses = global_bonuses.clone();

    // Sigon's Gage (gloves): 2pc item-level +30% IAS + global bonuses.
    let mut sigon_gage = mk_item("Sigon's Gage", "gloves", 0, 0, 0, 0, 0);
    sigon_gage.set_group = SetId::new(1);
    sigon_gage.set_item_id = 36;
    let gage_2pc = Stats {
        ias: 30,
        ..Default::default()
    };
    sigon_gage.set_bonuses = vec![(2, gage_2pc)];
    sigon_gage.global_set_bonuses = global_bonuses.clone();

    // Sigon's Wrap (belt): no item-level set_bonuses, only global bonuses.
    let mut sigon_wrap = mk_item("Sigon's Wrap", "belt", 0, 0, 0, 0, 0);
    sigon_wrap.set_group = SetId::new(1);
    sigon_wrap.set_item_id = 40;
    sigon_wrap.global_set_bonuses = global_bonuses;

    let mut bloodletter = mk_item("Bloodletter", "weapon", 0, 0, 0, 0, 0);
    bloodletter.stats.life_leech = 8;

    let alt_shield = mk_item("Rhyme", "shield", 0, 0, 0, 0, 0);
    let alt_gloves = mk_item("Magefist", "gloves", 0, 20, 0, 0, 0);
    let alt_belt = mk_item("Plain Belt", "belt", 0, 0, 0, 0, 0);

    // 1. 2pc Sigon's (Guard + Gage) + Bloodletter (8% LL) => 18% LL (NOT 28%!).
    let c_2pc = BuildConstraints {
        mode: SearchMode::Leveling,
        offense: OffenseProfile::Melee,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        min_ll: 18,
        limit: 3,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            use_bo: false,
            base_hell_res: 0,
            ..Default::default()
        },
        ..Default::default()
    };
    let items_2pc = vec![
        bloodletter.clone(),
        sigon_guard.clone(),
        alt_shield.clone(),
        sigon_gage.clone(),
        alt_gloves.clone(),
        alt_belt.clone(),
    ];
    let res_2pc = optimize_builds_core(&items_2pc, &[], &c_2pc).unwrap();
    assert!(!res_2pc.is_empty());
    assert_eq!(res_2pc[0].life_leech, 18);
    assert_eq!(res_2pc[0].ias, 30);

    // Brute-force parity check with min_ll satisfied via global set bonus.
    let bf_2pc = brute_force_top_scores(&items_2pc, &[], &c_2pc, SearchMode::Leveling);
    assert_eq!(res_2pc.len(), bf_2pc.len());
    for (r, exp) in res_2pc.iter().zip(bf_2pc.iter()) {
        let mut sc = validate_and_score_result(r, &c_2pc, SearchMode::Leveling);
        sc.locality = 0;
        assert_eq!(sc, *exp);
    }

    // 2. 3pc Sigon's (Guard + Gage + Wrap) still grants +10% LL ONCE (18% total), plus +100 Def ONCE.
    let items_3pc = vec![
        bloodletter,
        sigon_guard.clone(),
        sigon_gage.clone(),
        sigon_wrap.clone(),
    ];
    let c_fixed = BuildConstraints {
        gear_policy: GearPolicy::AllFixed,
        min_ll: 0,
        ..c_2pc.clone()
    };
    let res_3pc = optimize_builds_core(&items_3pc, &[], &c_fixed).unwrap();
    assert_eq!(res_3pc.len(), 1);
    assert_eq!(res_3pc[0].life_leech, 18);

    // 3. Set with ONLY global bonuses (Guard + Wrap, neither has item-level set_bonuses) stays active.
    let items_global_only = vec![sigon_guard, sigon_wrap];
    let res_global_only = optimize_builds_core(
        &items_global_only,
        &[],
        &BuildConstraints {
            min_ll: 10,
            ..c_2pc
        },
    )
    .unwrap();
    assert_eq!(res_global_only.len(), 1);
    assert_eq!(res_global_only[0].life_leech, 10);
}

#[test]
fn test_partial_fixed_slots_keeps_only_selected_slots() {
    let bow = mk_item("Raven Claw", "weapon2h", 0, 0, 0, 0, 0);
    let helm_plain = mk_item("Plain Cap", "helm", 0, 0, 0, 0, 0);
    let helm_good = mk_item("Shako", "helm", 0, 0, 2, 0, 0);
    let ring_plain = mk_item("Plain Ring", "ring", 0, 0, 0, 0, 0);
    let ring_good = mk_item("SoJ", "ring", 0, 0, 1, 0, 0);

    // 1. Fixed weapon/hands: keeps non-melee Raven Claw even under zeal offense,
    //    while still optimizing helm and rings.
    let c_wep = BuildConstraints {
        mode: SearchMode::Leveling,
        offense: OffenseProfile::Zeal,
        gear_policy: GearPolicy::Fixed(vec![Slot::Weapon, Slot::Weapon2h, Slot::Shield]),
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        limit: 1,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            base_hell_res: 0,
            use_bo: false,
            ..Default::default()
        },
        ..Default::default()
    };
    let res_wep = optimize_builds_core(
        &[
            bow.clone(),
            helm_plain.clone(),
            helm_good.clone(),
            ring_plain.clone(),
            ring_good.clone(),
        ],
        &[],
        &c_wep,
    )
    .unwrap();
    assert_eq!(res_wep.len(), 1);
    let names_wep: Vec<&str> = res_wep[0].items.iter().map(|i| i.name.as_str()).collect();
    assert!(names_wep.contains(&"Raven Claw"));
    assert!(names_wep.contains(&"Shako"));
    assert!(names_wep.contains(&"SoJ"));

    // 2. Fixed jewelry (amulet + ring): keeps the single plain ring + empty second ring
    //    (cannot drop plain ring for empty), while optimizing helm.
    let mut ring_plain_req = ring_plain;
    ring_plain_req.req_str = 10;
    let c_jew = BuildConstraints {
        mode: SearchMode::Leveling,
        offense: OffenseProfile::Caster,
        gear_policy: GearPolicy::Fixed(vec![Slot::Amulet, Slot::Ring]),
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        limit: 1,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            base_hell_res: 0,
            base_str: 20,
            use_bo: false,
            ..Default::default()
        },
        ..Default::default()
    };
    let res_jew =
        optimize_builds_core(&[helm_plain, helm_good, ring_plain_req], &[], &c_jew).unwrap();
    assert_eq!(res_jew.len(), 1);
    let names_jew: Vec<&str> = res_jew[0].items.iter().map(|i| i.name.as_str()).collect();
    assert!(names_jew.contains(&"Plain Ring"));
    assert!(names_jew.contains(&"Shako"));
}

#[test]
fn test_fixed_shield_only_keeps_shield_and_optimizes_melee_weapon() {
    let plain_shield = mk_item("Plain Shield", "shield", 0, 0, 0, 0, 0);
    let big_2h = ItemSpec {
        name: "Big 2H Sword".to_string(),
        slot: Slot::Weapon2h,
        wep_phys_2x: Half::from_raw(200),
        wep_str_pct: 100,
        wclass: Some(WeaponClass::TwoHandSwing),
        can_zeal: true,
        stats: Stats {
            all_skills: 5,
            ..Default::default()
        },
        ..Default::default()
    };
    let caster_wand = ItemSpec {
        name: "Caster Wand".to_string(),
        slot: Slot::Weapon,
        wep_phys_2x: Half::from_raw(10),
        wclass: Some(WeaponClass::OneHandSwing),
        can_zeal: false,
        stats: Stats {
            all_skills: 3,
            ..Default::default()
        },
        ..Default::default()
    };
    let melee_flail = ItemSpec {
        name: "Melee Flail".to_string(),
        slot: Slot::Weapon,
        wep_phys_2x: Half::from_raw(25),
        wep_str_pct: 100,
        wclass: Some(WeaponClass::OneHandSwing),
        can_zeal: true,
        ..Default::default()
    };
    let pool = [plain_shield, big_2h, caster_wand, melee_flail];

    let c_zeal = BuildConstraints {
        mode: SearchMode::Leveling,
        offense: OffenseProfile::Zeal,
        gear_policy: GearPolicy::Fixed(vec![Slot::Shield]),
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        limit: 1,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            base_hell_res: 0,
            use_bo: false,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            aura_hit_dmg: vec![20.0; 21],
            action_ed: vec![100; 21],
            action_hits: vec![5; 21],
            has_aura: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    let res_zeal = optimize_builds_core(&pool, &[], &c_zeal).unwrap();
    assert_eq!(res_zeal.len(), 1);
    let names_zeal: Vec<&str> = res_zeal[0].items.iter().map(|i| i.name.as_str()).collect();
    assert!(names_zeal.contains(&"Plain Shield"));
    assert!(names_zeal.contains(&"Melee Flail"));
    assert!(!names_zeal.contains(&"Big 2H Sword"));
    assert!(!names_zeal.contains(&"Caster Wand"));

    let c_caster = BuildConstraints {
        offense: OffenseProfile::Caster,
        ..c_zeal
    };
    let res_caster = optimize_builds_core(&pool, &[], &c_caster).unwrap();
    assert_eq!(res_caster.len(), 1);
    let names_caster: Vec<&str> = res_caster[0]
        .items
        .iter()
        .map(|i| i.name.as_str())
        .collect();
    assert!(names_caster.contains(&"Plain Shield"));
    assert!(names_caster.contains(&"Caster Wand"));
    assert!(!names_caster.contains(&"Big 2H Sword"));
}

#[test]
fn test_stats_for_mode_prunes_irrelevant_stats_and_preserves_tiebreakers() {
    let base_item = ItemSpec {
        name: "Base Helm".to_string(),
        slot: Slot::Helm,
        stats: Stats {
            all_skills: 2,
            fcr: 20,
            fr: 20,
            life: 40,
            defense: 100,
            belt_slots: 12,
            ..Default::default()
        },
        ..Default::default()
    };

    // 1. Power + Caster DPS (no filler): zeroes mf/fhr/ias/cb/cbf/pdr/ll/frw/off_ed/action/aura/mdr/dr_flat/fire_abs_pct/defense/block_pct/fbr/def_skill
    //    when unconstrained, while keeping cold_dmg_pct, cm_skills, mana*, life*, belt_slots.
    let mut noisy_power = base_item.clone();
    noisy_power.name = "Noisy Power Helm".to_string();
    noisy_power.stats.life = 30;
    noisy_power.stats.defense = 999;
    noisy_power.stats.block_pct = 20;
    noisy_power.stats.fbr = 30;
    noisy_power.stats.def_skill = 3;
    noisy_power.stats.mf = 50;
    noisy_power.stats.fhr = 20;
    noisy_power.stats.frw = 30;
    noisy_power.stats.ias = 20;
    noisy_power.stats.cb = 15;
    noisy_power.stats.cbf = 1;
    noisy_power.stats.pdr_pct = 8;
    noisy_power.stats.life_leech = 7;
    noisy_power.stats.mdr = 12;
    noisy_power.stats.dr_flat = 10;
    noisy_power.stats.fire_abs_pct = 15;
    noisy_power.stats.off_ed = 40;
    noisy_power.stats.flat_phys_2x = Half::from_raw(20);
    noisy_power.stats.flat_elem_2x = Half::from_raw(20);
    noisy_power.stats.action_skill_bonus = 2;
    noisy_power.stats.aura_skill_bonus = 2;

    let c_power = BuildConstraints {
        mode: SearchMode::Power,
        min_fcr: 0,
        min_fhr: 0,
        min_mf: 0,
        allow_mf: true,
        limit: 1,
        skills: SkillModel::Caster(CasterSkillModel {
            blizz_dmg: vec![100.0; 5],
            ..Default::default()
        }),
        ..test_constraints()
    };
    let rc_power = &c_power;
    let pruned_pow = prune_slot_items(
        vec![base_item.clone(), noisy_power.clone()],
        false,
        rc_power,
    );
    assert_eq!(pruned_pow.len(), 1);
    assert_eq!(pruned_pow[0].name, "Base Helm");

    // Enabling active constraint/filler_dmg/cold_dmg_pct/cm_skills/mana must keep distinct items.
    for mut c_keep in [
        BuildConstraints {
            min_mf: 10,
            ..c_power.clone()
        },
        BuildConstraints {
            min_fhr: 10,
            ..c_power.clone()
        },
        BuildConstraints {
            require_cbf: true,
            ..c_power.clone()
        },
        BuildConstraints {
            skills: SkillModel::Caster(CasterSkillModel {
                filler_dmg: vec![50.0; 5],
                ..c_power.skills.caster().cloned().unwrap_or_default()
            }),
            ..c_power.clone()
        },
    ] {
        c_keep.limit = 1;
        let rc_keep = &c_keep;
        let kept = prune_slot_items(vec![base_item.clone(), noisy_power.clone()], false, rc_keep);
        assert_eq!(kept.len(), 2);
    }
    let mut cold_helm = base_item.clone();
    cold_helm.name = "Cold Helm".to_string();
    cold_helm.stats.life = 30;
    cold_helm.stats.cold_dmg_pct = 15;
    assert_eq!(
        prune_slot_items(vec![base_item.clone(), cold_helm], false, rc_power).len(),
        2
    );

    // 2. MaxRes + Caster: zeroes mana*, cold_dmg_pct, cm_skills, mf, mdr, etc.
    let mut noisy_res = base_item.clone();
    noisy_res.name = "Noisy Res Helm".to_string();
    noisy_res.stats.life = 30;
    noisy_res.stats.mana = 100;
    noisy_res.stats.mana_per_lvl = 50;
    noisy_res.stats.ene = 20;
    noisy_res.stats.pct_mana = 25;
    noisy_res.stats.cold_dmg_pct = 20;
    noisy_res.stats.cm_skills = 2;
    noisy_res.stats.mf = 40;
    noisy_res.stats.mdr = 10;
    let c_max_res = BuildConstraints {
        mode: SearchMode::MaxRes,
        min_fcr: 0,
        min_fhr: 0,
        min_mf: 0,
        allow_mf: true,
        limit: 1,
        ..test_constraints()
    };
    let rc_max_res = &c_max_res;
    let pruned_res = prune_slot_items(vec![base_item.clone(), noisy_res], false, rc_max_res);
    assert_eq!(pruned_res.len(), 1);
    assert_eq!(pruned_res[0].name, "Base Helm");

    // 3. Mf + Caster: zeroes ias, cb, cbf, mdr, dr_flat, fire_abs_pct, mana, cold_dmg_pct, while keeping mf.
    let mut noisy_mf = base_item.clone();
    noisy_mf.name = "Noisy MF Helm".to_string();
    noisy_mf.stats.life = 30;
    noisy_mf.stats.ias = 30;
    noisy_mf.stats.cb = 35;
    noisy_mf.stats.cbf = 1;
    noisy_mf.stats.mdr = 10;
    noisy_mf.stats.dr_flat = 10;
    noisy_mf.stats.fire_abs_pct = 10;
    noisy_mf.stats.mana = 80;
    noisy_mf.stats.cold_dmg_pct = 15;
    let c_mf = BuildConstraints {
        mode: SearchMode::Mf,
        limit: 1,
        ..test_constraints()
    };
    let rc_mf = &c_mf;
    let pruned_mf = prune_slot_items(vec![base_item.clone(), noisy_mf], false, rc_mf);
    assert_eq!(pruned_mf.len(), 1);
    assert_eq!(pruned_mf[0].name, "Base Helm");

    // 4. Empty dominator check ignores dead/pruned stats like `mdr` and `defense`.
    let mdr_only = ItemSpec {
        name: "MDR Only".to_string(),
        slot: Slot::Helm,
        stats: Stats {
            mdr: 15,
            defense: 500,
            block_pct: 20,
            fbr: 30,
            def_skill: 2,
            ..Default::default()
        },
        ..Default::default()
    };
    assert_eq!(empty_dominators(&[mdr_only], rc_power), 0);

    // 5. Leveling + Smite preserves pdr_pct, cb, ias, cbf, frw.
    let mut smite_extra = base_item.clone();
    smite_extra.name = "Smite Helm".to_string();
    smite_extra.stats.life = 30;
    smite_extra.stats.pdr_pct = 8;
    let c_smite = BuildConstraints {
        mode: SearchMode::Leveling,
        offense: OffenseProfile::Smite,
        limit: 1,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            ..test_constraints().character
        },
        ..test_constraints()
    };
    let rc_smite = &c_smite;
    assert_eq!(
        prune_slot_items(vec![base_item, smite_extra], false, rc_smite).len(),
        2
    );
}

#[test]
fn test_item_sort_key_uses_for_mode_so_higher_locality_duplicate_wins() {
    let mut belt_mule = mk_item("Arachnid Mesh", "belt", 20, 20, 1, 0, 0);
    belt_mule.loc = "mule Stash".to_string();
    belt_mule.stats.cold_dmg_pct = 15;
    let mut belt_eq = mk_item("Arachnid Mesh", "belt", 0, 0, 1, 0, 0);
    belt_eq.loc = "Equipped".to_string();

    let mut ring_mule = mk_item("SoJ", "ring", 20, 20, 1, 0, 0);
    ring_mule.loc = "mule Stash".to_string();
    ring_mule.stats.cold_dmg_pct = 15;
    let mut ring_eq = mk_item("SoJ", "ring", 0, 0, 1, 0, 0);
    ring_eq.loc = "Equipped".to_string();

    let c = BuildConstraints {
        mode: SearchMode::Power,
        offense: OffenseProfile::Melee,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        limit: 1,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            base_hell_res: 75,
            ..test_constraints().character
        },
        ..test_constraints()
    };
    let res = optimize_builds_core(&[belt_mule, belt_eq, ring_mule, ring_eq], &[], &c).unwrap();
    assert_eq!(res.len(), 1);
    let belt = res[0]
        .items
        .iter()
        .find(|it| it.slot == Slot::Belt)
        .unwrap();
    let ring = res[0]
        .items
        .iter()
        .find(|it| it.slot == Slot::Ring)
        .unwrap();
    assert_eq!(belt.loc, "Equipped");
    assert_eq!(ring.loc, "Equipped");
}

#[test]
fn test_smite_pdr_cap_at_50_ties_and_breaks_on_frw() {
    let mut shield = mk_item("Stormshield", "shield", 0, 0, 0, 0, 0);
    shield.stats.pdr_pct = 35;
    let mut belt_overcap = mk_item("Overcap Belt", "belt", 0, 0, 0, 0, 0);
    belt_overcap.stats.pdr_pct = 30;
    belt_overcap.stats.frw = 0;
    let mut belt_capped_frw = mk_item("Verdungo + FRW", "belt", 0, 0, 0, 0, 0);
    belt_capped_frw.stats.pdr_pct = 15;
    belt_capped_frw.stats.frw = 20;

    let mut c = BuildConstraints {
        mode: SearchMode::Leveling,
        offense: OffenseProfile::Smite,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        limit: 1,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            base_hell_res: 75,
            use_bo: false,
            ..test_constraints().character
        },
        ..test_constraints()
    };
    let items = vec![shield, belt_overcap, belt_capped_frw];
    let res = optimize_builds_core(&items, &[], &c).unwrap();
    assert_eq!(res.len(), 1);
    assert_eq!(res[0].pdr_pct, 50);
    assert_eq!(res[0].frw, 20);
    assert_eq!(
        res[0]
            .items
            .iter()
            .find(|it| it.slot == Slot::Belt)
            .unwrap()
            .name,
        "Verdungo + FRW"
    );

    // min_pdr > 50 must be infeasible even when raw item sum reaches 65%.
    c.min_pdr = 55;
    let infeasible = optimize_builds_core(&items, &[], &c).unwrap();
    assert!(infeasible.is_empty());
}

#[test]
fn test_pct_life_breaks_life_bo_tie_and_is_not_pareto_pruned() {
    let helm_plain = mk_item("Plain Helm", "helm", 0, 0, 0, 0, 0);
    let mut helm_jah = mk_item("Jah Helm", "helm", 0, 0, 0, 0, 0);
    helm_jah.stats.pct_life = 5;

    let c = BuildConstraints {
        mode: SearchMode::Power,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        limit: 1,
        character: CharacterStats {
            base_hell_res: 75,
            base_life: 1000,
            use_bo: false,
            ..test_constraints().character
        },
        ..test_constraints()
    };
    let items = vec![helm_plain, helm_jah];
    let res = optimize_builds_core(&items, &[], &c).unwrap();
    assert_eq!(res.len(), 1);
    assert_eq!(res[0].life_no_bo, 1050);
    assert_eq!(res[0].life_bo, 1050);
    assert_eq!(
        res[0]
            .items
            .iter()
            .find(|it| it.slot == Slot::Helm)
            .unwrap()
            .name,
        "Jah Helm"
    );
}

#[test]
fn test_ar_cth_angelic_itd_target_def_and_brute_force_parity() {
    // Compare weapons with identical base phys/speed: Plain Sword vs ITD Sword vs -50% Target Def Sword,
    // plus Angelic Wings + Halo (2pc +360 AR set bonus) vs plain jewelry, and +AR Small Charm.
    let plain_wep = ItemSpec {
        name: "Plain Sword".into(),
        slot: Slot::Weapon,
        wclass: Some(WeaponClass::OneHandSwing),
        wep_phys_2x: Half::from_raw(80),
        can_zeal: true,
        ..Default::default()
    };
    let mut eth_wep = plain_wep.clone();
    eth_wep.name = "Eth Sword".into();
    eth_wep.stats.target_def_pct = 25;
    eth_wep.wep_phys_2x = Half::from_raw(76); // slightly lower raw dmg, higher CTH

    let mut itd_wep = plain_wep.clone();
    itd_wep.name = "ITD Sword".into();
    itd_wep.stats.itd = 1;
    itd_wep.wep_phys_2x = Half::from_raw(70); // lowest raw dmg, but 95% CTH

    let plain_amu = mk_item("Plain Amulet", "amulet", 0, 0, 0, 0, 0);
    let plain_ring = mk_item("Plain Ring", "ring", 0, 0, 0, 0, 0);

    let mut angel_wings = mk_item("Angelic Wings", "amulet", 0, 0, 0, 0, 0);
    angel_wings.set_group = SetId::new(10);
    angel_wings.set_item_id = 54;
    let mut angel_halo = mk_item("Angelic Halo", "ring", 0, 0, 0, 0, 0);
    angel_halo.set_group = SetId::new(10);
    angel_halo.set_item_id = 53;
    let halo_2pc = Stats {
        ar: 360,
        ..Default::default()
    };
    angel_halo.set_bonuses = vec![(2, halo_2pc)];

    let charms = vec![
        CharmSpec {
            name: "Sharp SC 1".into(),
            size: 1,
            ar: 36,
            ..Default::default()
        },
        CharmSpec {
            name: "Balance SC".into(),
            size: 1,
            fhr: 5,
            ..Default::default()
        },
    ];

    let c = BuildConstraints {
        offense: OffenseProfile::Zeal,
        mode: SearchMode::Leveling,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 2,
        limit: 3,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            base_hell_res: 75,
            base_str: 50,
            base_dex: 20, // base AR = 85
            use_bo: false,
            ..Default::default()
        },
        target: TargetProfile {
            target_def: 1200, // Hell-scale target defense -> low hit rate without AR/ITD
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            aura_hit_dmg: vec![0.0, 0.0],
            aura_pulse_dps: vec![0.0, 0.0],
            action_ed: vec![0, 0],
            action_hits: vec![5, 5],
            action_ar_pct: vec![10, 20],
            aura_ar_pct: vec![0, 0],
            has_aura: false,
            ..Default::default()
        }),
        ..Default::default()
    };

    // 1. Against trash, Plain Sword CTH is terrible (85 / (85+1200) ~ 6.6%) so ITD Sword wins easily!
    let c_trash = BuildConstraints {
        target: TargetProfile {
            target_type: TargetType::Trash,
            ..c.target.clone()
        },
        ..c.clone()
    };
    let res_wep_trash = optimize_builds_core(
        &[
            plain_wep.clone(),
            eth_wep.clone(),
            itd_wep.clone(),
            plain_amu.clone(),
            plain_ring.clone(),
        ],
        &charms,
        &c_trash,
    )
    .unwrap();
    assert_eq!(res_wep_trash[0].items[0].name, "ITD Sword");

    // 1b. Against default target_type="champion", ITD is disabled so higher raw-dmg Eth/Plain beat ITD Sword
    //     and match brute-force parity.
    let champ_items = vec![
        plain_wep.clone(),
        eth_wep.clone(),
        itd_wep,
        plain_amu.clone(),
        plain_ring.clone(),
    ];
    let res_wep_champ = optimize_builds_core(&champ_items, &charms, &c).unwrap();
    assert_ne!(res_wep_champ[0].items[0].name, "ITD Sword");
    let bf_champ = brute_force_top_scores(&champ_items, &charms, &c, SearchMode::Leveling);
    let mut top_champ = validate_and_score_result(&res_wep_champ[0], &c, SearchMode::Leveling);
    top_champ.locality = 0;
    assert_eq!(top_champ, bf_champ[0]);

    // 2. Comparing Plain Sword with Angelic 2pc vs Plain Jewelry -> Angelic 2pc + Sharp SC wins via higher AR & DPS,
    //    and matches brute-force search parity!
    let angel_items = vec![
        plain_wep,
        eth_wep,
        plain_amu,
        angel_wings,
        plain_ring,
        angel_halo,
    ];
    let opt = optimize_builds_core(&angel_items, &charms, &c).unwrap();
    let bf = brute_force_top_scores(&angel_items, &charms, &c, SearchMode::Leveling);
    assert!(!opt.is_empty());
    let mut top_sc = validate_and_score_result(&opt[0], &c, SearchMode::Leveling);
    top_sc.locality = 0;
    assert_eq!(top_sc, bf[0]);
    let names: Vec<&str> = opt[0].items.iter().map(|i| i.name.as_str()).collect();
    assert!(names.contains(&"Angelic Wings"));
    assert!(names.contains(&"Angelic Halo"));
    assert!(opt[0].ar > 400);
    assert!(opt[0].charms.iter().any(|ch| ch.name == "Sharp SC 1"));
}

#[test]
fn test_ar_charms_brute_force_parity_all_cases() {
    let assert_bf_parity =
        |items: &[ItemSpec], charms: &[CharmSpec], c: &BuildConstraints, mode: SearchMode| {
            let opt = optimize_builds_core(items, charms, c).unwrap();
            let bf = brute_force_top_scores(items, charms, c, mode);
            assert!(!opt.is_empty(), "optimize returned no builds");
            assert!(!bf.is_empty(), "brute force returned no builds");
            let mut top_sc = validate_and_score_result(&opt[0], c, mode);
            top_sc.locality = 0;
            assert_eq!(top_sc, bf[0]);
            opt
        };

    let sword = ItemSpec {
        name: "Test Sword".into(),
        slot: Slot::Weapon,
        wclass: Some(WeaponClass::OneHandSwing),
        wep_phys_2x: Half::from_raw(80),
        can_zeal: true,
        ..Default::default()
    };
    let c_base = BuildConstraints {
        offense: OffenseProfile::Zeal,
        mode: SearchMode::Leveling,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 3,
        limit: 3,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            base_hell_res: 75,
            base_str: 50,
            base_dex: 20,
            use_bo: false,
            ..Default::default()
        },
        target: TargetProfile {
            target_def: 1200,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            aura_hit_dmg: vec![0.0, 0.0],
            aura_pulse_dps: vec![0.0, 0.0],
            action_ed: vec![0, 20],
            action_hits: vec![5, 5],
            action_ar_pct: vec![10, 20],
            aura_ar_pct: vec![0, 0],
            has_aura: false,
            ..Default::default()
        }),
        ..Default::default()
    };

    // 1. Pure +AR Steel GC (+132 AR) beats Combat GC (+1 action skill) in both Leveling & LevelingRes
    //    (when res are capped) because doubling AR dominates +20% ED at low CTH.
    let charms_case1 = vec![
        CharmSpec {
            name: "Combat GC".into(),
            size: 3,
            action_skills: 1,
            ..Default::default()
        },
        CharmSpec {
            name: "Steel GC".into(),
            size: 3,
            ar: 132,
            ..Default::default()
        },
    ];
    let opt1 = assert_bf_parity(
        std::slice::from_ref(&sword),
        &charms_case1,
        &c_base,
        SearchMode::Leveling,
    );
    assert_eq!(opt1[0].charms[0].name, "Steel GC");
    let c_lres = BuildConstraints {
        mode: SearchMode::LevelingRes,
        ..c_base.clone()
    };
    let opt1_lres = assert_bf_parity(
        std::slice::from_ref(&sword),
        &charms_case1,
        &c_lres,
        SearchMode::LevelingRes,
    );
    assert_eq!(opt1_lres[0].charms[0].name, "Steel GC");

    // 2. Uncapped res in SearchMode::Leveling: +AR charm beats +Res charm on primary `dps_bucket`.
    let c_uncapped = BuildConstraints {
        max_charm_slots: 1,
        character: CharacterStats {
            base_hell_res: 20,
            ..c_base.character.clone()
        },
        ..c_base.clone()
    };
    let charms_case2 = vec![
        CharmSpec {
            name: "Fine SC".into(),
            size: 1,
            ar: 36,
            ..Default::default()
        },
        CharmSpec {
            name: "Ruby SC".into(),
            size: 1,
            fr: 11,
            ..Default::default()
        },
    ];
    let opt2 = assert_bf_parity(
        std::slice::from_ref(&sword),
        &charms_case2,
        &c_uncapped,
        SearchMode::Leveling,
    );
    assert_eq!(opt2[0].charms[0].name, "Fine SC");

    // 3. Hybrid +FHR/+AR Steel LC of Balance beats Balance SC + Vita SC when max_charm_slots=2.
    let c_fhr = BuildConstraints {
        min_fhr: 5,
        max_charm_slots: 2,
        ..c_base.clone()
    };
    let charms_case3 = vec![
        CharmSpec {
            name: "Balance SC".into(),
            size: 1,
            fhr: 5,
            ..Default::default()
        },
        CharmSpec {
            name: "Vita SC".into(),
            size: 1,
            life: 20,
            ..Default::default()
        },
        CharmSpec {
            name: "Steel LC of Balance".into(),
            size: 2,
            fhr: 5,
            ar: 60,
            ..Default::default()
        },
    ];
    let opt3 = assert_bf_parity(
        std::slice::from_ref(&sword),
        &charms_case3,
        &c_fhr,
        SearchMode::Leveling,
    );
    assert_eq!(opt3[0].charms.len(), 1);
    assert_eq!(opt3[0].charms[0].name, "Steel LC of Balance");

    // 4. ITD=1 and same-dps_bucket +AR: Vita SC (+20 life) beats Fine SC (+18 AR) on life_bo tiebreak.
    let mut sword_itd = sword.clone();
    sword_itd.stats.itd = 1;
    let c_1slot = BuildConstraints {
        max_charm_slots: 1,
        ..c_base.clone()
    };
    let charms_case4 = vec![
        CharmSpec {
            name: "Fine SC 18".into(),
            size: 1,
            ar: 18,
            ..Default::default()
        },
        CharmSpec {
            name: "Vita SC 20".into(),
            size: 1,
            life: 20,
            ..Default::default()
        },
    ];
    let opt4_itd = assert_bf_parity(
        std::slice::from_ref(&sword_itd),
        &charms_case4,
        &BuildConstraints {
            target: TargetProfile {
                target_type: TargetType::Trash,
                ..c_1slot.target.clone()
            },
            ..c_1slot.clone()
        },
        SearchMode::Leveling,
    );
    assert_eq!(opt4_itd[0].charms[0].name, "Vita SC 20");
    // Under default target_type="champion", ITD=1 is disabled so +18 AR advances dps_bucket and Fine SC 18 wins.
    let opt4_itd_champ =
        assert_bf_parity(&[sword_itd], &charms_case4, &c_1slot, SearchMode::Leveling);
    assert_eq!(opt4_itd_champ[0].charms[0].name, "Fine SC 18");
    // High-AR non-ITD case: at ar=1000 vs target_def=100, +18 AR (<0.2% DPS) stays in the same
    // integer `dps_score` (floor) so Vita SC 20 wins on life_bo tiebreak.
    let mut sword_high_ar = sword.clone();
    sword_high_ar.stats.ar = 1000;
    let c_high_ar = BuildConstraints {
        target: TargetProfile {
            target_def: 100,
            ..c_1slot.target.clone()
        },
        ..c_1slot.clone()
    };
    let opt4_same = assert_bf_parity(
        &[sword_high_ar],
        &charms_case4,
        &c_high_ar,
        SearchMode::Leveling,
    );
    assert_eq!(opt4_same[0].charms[0].name, "Vita SC 20");

    // 5. +Dex charm advances dps_bucket via Dex->AR over +Life filler charms.
    let c_2slot = BuildConstraints {
        max_charm_slots: 2,
        ..c_base.clone()
    };
    let charms_case5 = vec![
        CharmSpec {
            name: "LC of Dexterity".into(),
            size: 2,
            dex_bonus: 6,
            ..Default::default()
        },
        CharmSpec {
            name: "Vita SC A".into(),
            size: 1,
            life: 20,
            ..Default::default()
        },
        CharmSpec {
            name: "Vita SC B".into(),
            size: 1,
            life: 20,
            ..Default::default()
        },
    ];
    let opt5 = assert_bf_parity(&[sword], &charms_case5, &c_2slot, SearchMode::Leveling);
    assert_eq!(opt5[0].charms.len(), 1);
    assert_eq!(opt5[0].charms[0].name, "LC of Dexterity");
}

#[test]
fn test_damage_charms_and_combat_stats_brute_force_parity() {
    let mut sword = ItemSpec {
        name: "Plain Sword".into(),
        slot: Slot::Weapon,
        wclass: Some(WeaponClass::OneHandSwing),
        wep_phys_2x: Half::from_raw(40),
        can_zeal: true,
        stats: Stats {
            ar: 200,
            ..Default::default()
        },
        ..Default::default()
    };
    sword.stats.cs_oskill = 1;

    let mut lifetap_gloves = mk_item("Dracul's Grasp", "gloves", 0, 0, 0, 0, 0);
    lifetap_gloves.stats.ow = 25;
    lifetap_gloves.stats.ctc_lifetap_pct = 10; // provides 5 effective leech for min_ll
    let plain_gloves = mk_item("Plain Gloves", "gloves", 0, 0, 0, 0, 0);

    let charms = vec![
        CharmSpec {
            name: "Sharp GC".into(),
            size: 3,
            flat_phys_2x: Half::from_raw(20),
            ar: 76,
            ..Default::default()
        },
        CharmSpec {
            name: "Flaming SC".into(),
            size: 1,
            flat_fire_2x: Half::from_raw(40),
            ..Default::default()
        },
        CharmSpec {
            name: "Shocking SC".into(),
            size: 1,
            flat_elem_2x: Half::from_raw(35),
            ..Default::default()
        },
        CharmSpec {
            name: "Pestilent SC".into(),
            size: 1,
            psn_dps_2x: Half::from_raw(50),
            ..Default::default()
        },
        CharmSpec {
            name: "AllRes SC".into(),
            size: 1,
            fr: 5,
            lr: 5,
            cr: 5,
            pr: 5,
            ..Default::default()
        },
        CharmSpec {
            name: "Anni".into(),
            size: 1,
            all_skills: 1,
            fr: 10,
            lr: 10,
            cr: 10,
            pr: 10,
            unique_id: Some(381),
            ..Default::default()
        },
        CharmSpec {
            name: "Paladin Torch".into(),
            size: 2,
            skills: 3,
            fr: 10,
            lr: 10,
            cr: 10,
            pr: 10,
            unique_id: Some(400),
            ..Default::default()
        },
    ];

    for mode_str in ["leveling", "leveling-res"] {
        let mode = if mode_str == "leveling" {
            SearchMode::Leveling
        } else {
            SearchMode::LevelingRes
        };
        let c = BuildConstraints {
            offense: OffenseProfile::Zeal,
            mode,
            min_fcr: 0,
            min_fhr: 0,
            min_fr: 50,
            min_lr: 50,
            min_cr: 50,
            min_pr: 50,
            min_ll: 5, // satisfied only by Dracul's 10% CTC Life Tap -> 5% effective
            max_charm_slots: 4,
            limit: 2,
            character: CharacterStats {
                char_class: CharClass::Paladin,
                char_level: 60,
                base_hell_res: 40,
                base_str: 50,
                base_dex: 50,
                use_bo: false,
                ..Default::default()
            },
            target: TargetProfile {
                target_hp: 5000,
                target_def: 400,
                ..Default::default()
            },
            skills: SkillModel::Melee(MeleeSkillModel {
                aura_hit_dmg: vec![0.0, 0.0, 0.0, 0.0, 0.0],
                aura_pulse_dps: vec![0.0, 0.0, 0.0, 0.0, 0.0],
                action_ed: vec![0, 0, 0, 0, 0],
                action_hits: vec![5, 5, 5, 5, 5],
                action_ar_pct: vec![10, 20, 30, 40, 50],
                aura_ar_pct: vec![0, 0, 0, 0, 0],
                has_aura: false,
                ..Default::default()
            }),
            ..Default::default()
        };
        let items = vec![sword.clone(), plain_gloves.clone(), lifetap_gloves.clone()];
        let opt = optimize_builds_core(&items, &charms, &c).unwrap();
        let bf = brute_force_top_scores(&items, &charms, &c, mode);
        assert!(!opt.is_empty());
        assert_eq!(opt[0].items[6].name, "Dracul's Grasp");
        let mut top_sc = validate_and_score_result(&opt[0], &c, mode);
        top_sc.locality = 0;
        assert_eq!(top_sc, bf[0], "mismatch for mode={mode_str}");
    }
}

#[test]
fn test_optimize_builds_with_baseline_prunes_and_preserves_ties() {
    let base_items = vec![
        mk_item("Spirit Sword", "weapon", 35, 55, 2, 0, 0),
        mk_item("Spirit Shield", "shield", 35, 55, 2, 35, 0),
        mk_item("Lore", "helm", 0, 0, 1, 30, 0),
        mk_item("Vipermagi", "armor", 30, 0, 1, 35, 0),
        mk_item("Amulet", "amulet", 10, 0, 1, 30, 0),
        mk_item("Belt", "belt", 0, 0, 0, 35, 0),
        mk_item("Trangs", "gloves", 20, 0, 0, 35, 0),
        mk_item("Aldurs", "boots", 0, 0, 0, 45, 0),
        mk_item("Ring A", "ring", 10, 0, 0, 20, 0),
        mk_item("Ring B", "ring", 10, 0, 0, 20, 0),
    ];
    let c = BuildConstraints {
        min_pr: 75,
        limit: 1,
        ..test_constraints()
    };
    let baseline = optimize_builds_with_baseline(&base_items, &[], &c, None).unwrap()[0].clone();
    assert_eq!(baseline.skills, 7);

    // 1. Strictly worse candidate than baseline returns empty when floor is enforced.
    let weaker_helm = mk_item("Peasant Crown", "helm", 0, 0, 0, 30, 0);
    let mut weaker_pool: Vec<ItemSpec> = base_items
        .iter()
        .filter(|it| it.slot != Slot::Helm)
        .cloned()
        .collect();
    weaker_pool.push(weaker_helm);
    let worse_res = optimize_builds_with_baseline(&weaker_pool, &[], &c, Some(&baseline)).unwrap();
    assert!(worse_res.is_empty());

    // 2. Strictly better candidate than baseline is returned.
    let better_helm = mk_item("Shako", "helm", 0, 0, 2, 30, 0);
    let mut better_pool: Vec<ItemSpec> = base_items
        .iter()
        .filter(|it| it.slot != Slot::Helm)
        .cloned()
        .collect();
    better_pool.push(better_helm);
    let better_res = optimize_builds_with_baseline(&better_pool, &[], &c, Some(&baseline)).unwrap();
    assert_eq!(better_res.len(), 1);
    assert_eq!(better_res[0].skills, 8);

    // 3. Candidate tying BuildScore (overcap resist beyond 75) is still accepted so Python's extra key can rank it.
    let mut tie_helm = mk_item("Lore [+Ral]", "helm", 0, 0, 1, 30, 0);
    tie_helm.stats.fr = 60;
    let mut tie_pool: Vec<ItemSpec> = base_items
        .iter()
        .filter(|it| it.slot != Slot::Helm)
        .cloned()
        .collect();
    tie_pool.push(tie_helm);
    let tie_res = optimize_builds_with_baseline(&tie_pool, &[], &c, Some(&baseline)).unwrap();
    assert_eq!(tie_res.len(), 1);
    assert!(tie_res[0].fr_raw > baseline.fr_raw);

    // 4. Cold-sunder baseline relaxed below strict min_cr allows strict unlock on pass 1 and falls back with floor on pass 2.
    let sunder = CharmSpec {
        name: "Cold Rupture".into(),
        size: 3,
        cold_sunder: true,
        cr: -120,
        ..Default::default()
    };
    let c_cold = BuildConstraints {
        min_cr: 75,
        min_pr: 75,
        limit: 1,
        character: CharacterStats {
            base_hell_res: -100,
            ..test_constraints().character
        },
        ..test_constraints()
    };
    // Baseline CR = 285 - 100 - 120 = 65 < 75, so it falls back to relaxed CR.
    let relaxed_base =
        optimize_builds_with_baseline(&base_items, std::slice::from_ref(&sunder), &c_cold, None)
            .unwrap()[0]
            .clone();
    assert!(relaxed_base.cr < c_cold.min_cr);

    // A +35 CR helm (+5 CR over Lore) gives CR = 70 (< 75) and ties relaxed score -> pass 2 returns it.
    let mut um_helm = mk_item("Lore [+Ral-Cold]", "helm", 0, 0, 1, 30, 0);
    um_helm.stats.cr = 35;
    let mut um_pool: Vec<ItemSpec> = base_items
        .iter()
        .filter(|it| it.slot != Slot::Helm)
        .cloned()
        .collect();
    um_pool.push(um_helm);
    let um_res = optimize_builds_with_baseline(
        &um_pool,
        std::slice::from_ref(&sunder),
        &c_cold,
        Some(&relaxed_base),
    )
    .unwrap();
    assert_eq!(um_res.len(), 1);
    assert!(um_res[0].cr > relaxed_base.cr);

    // Huge CR unlock on helm meets strict min_cr = 75 -> pass 1 succeeds even though strict_floor was None.
    let mut strict_unlock_helm = mk_item("Kira's", "helm", 0, 0, 0, 30, 0);
    strict_unlock_helm.stats.cr = 100;
    let mut unlock_pool: Vec<ItemSpec> = base_items
        .iter()
        .filter(|it| it.slot != Slot::Helm)
        .cloned()
        .collect();
    unlock_pool.push(strict_unlock_helm);
    let unlock_res = optimize_builds_with_baseline(
        &unlock_pool,
        std::slice::from_ref(&sunder),
        &c_cold,
        Some(&relaxed_base),
    )
    .unwrap();
    assert_eq!(unlock_res.len(), 1);
    assert!(unlock_res[0].cr >= 75);
}

#[test]
fn test_score_of_result_core_parity_and_no_locality() {
    let eval =
        |items: &[&ItemSpec], c: &BuildConstraints| crate::eval::eval_build_core(items, &[], c, 1);

    let mut w_eq = mk_item("Sword", "weapon", 0, 0, 1, 75, 0);
    w_eq.loc = "Equipped".to_string();
    w_eq.stats.blizz_skills = 2;
    let mut w_stash = w_eq.clone();
    w_stash.loc = "Stash".to_string();

    // 1. Locality is excluded so identical items in different locations produce equal scores.
    let c_mf = BuildConstraints {
        mode: SearchMode::Mf,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        character: CharacterStats {
            base_hell_res: 0,
            ..test_constraints().character
        },
        ..test_constraints()
    };
    let r_eq = eval(&[&w_eq], &c_mf);
    let r_stash = eval(&[&w_stash], &c_mf);
    let s_eq = score_of_result_core(&r_eq, &c_mf).unwrap();
    let s_stash = score_of_result_core(&r_stash, &c_mf).unwrap();
    assert_eq!(s_eq, s_stash);

    // 2. blizz_skills contributes to eff_primary (secondary in MF mode = skills(1) + blizz_skills(2) = 3).
    assert_eq!(s_eq.1, 3);

    // 3. base_max_fr cap is respected in leveling-res.
    let mut helm_75 = mk_item("Helm75", "helm", 0, 0, 0, 75, 0);
    helm_75.stats.fr = 75;
    let mut helm_80 = mk_item("Helm80", "helm", 0, 0, 0, 75, 0);
    helm_80.stats.fr = 80;
    let c_pal_res = BuildConstraints {
        offense: OffenseProfile::Melee,
        mode: SearchMode::LevelingRes,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            base_max_fr: 5,
            base_hell_res: 0,
            ..test_constraints().character
        },
        ..test_constraints()
    };
    let r_75 = eval(&[&helm_75], &c_pal_res);
    let r_80 = eval(&[&helm_80], &c_pal_res);
    let sc_75 = score_of_result_core(&r_75, &c_pal_res).unwrap();
    let sc_80 = score_of_result_core(&r_80, &c_pal_res).unwrap();
    assert_eq!(sc_80.0 - sc_75.0, 5);
    assert!(sc_80 > sc_75);

    // 4. DPS table mode uses exact monotone OffenseProfile::dps_score, while Smite uses OffenseProfile::score.
    let mut smite_wep = mk_item("Scepter", "weapon", 0, 0, 1, 0, 0);
    smite_wep.stats.ias = 20;
    smite_wep.stats.cb = 25;
    let shield = mk_item("Shield", "shield", 0, 0, 0, 0, 0);
    let c_smite = BuildConstraints {
        offense: OffenseProfile::Smite,
        mode: SearchMode::Leveling,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            base_hell_res: 0,
            ..test_constraints().character
        },
        ..test_constraints()
    };
    let r_smite = eval(&[&smite_wep, &shield], &c_smite);
    let sc_smite = score_of_result_core(&r_smite, &c_smite).unwrap();
    assert_eq!(
        sc_smite.0,
        OffenseProfile::Smite.score(r_smite.skills, r_smite.ias_bp, r_smite.cb)
    );

    let mut zeal_wep = mk_item("Phase Blade", "weapon", 0, 0, 0, 0, 0);
    zeal_wep.wsm = -30;
    zeal_wep.wep_phys_2x = Half::from_raw(66);
    zeal_wep.can_zeal = true;
    let c_zeal = BuildConstraints {
        offense: OffenseProfile::Zeal,
        mode: SearchMode::Leveling,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 80,
            base_hell_res: 0,
            ..test_constraints().character
        },
        target: TargetProfile {
            target_def: 0,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_hits: vec![5],
            action_ed: vec![100],
            ..Default::default()
        }),
        ..test_constraints()
    };
    let r_zeal = eval(&[&zeal_wep], &c_zeal);
    let sc_zeal = score_of_result_core(&r_zeal, &c_zeal).unwrap();
    assert!(r_zeal.dps > 0.0);
    assert_eq!(sc_zeal.0, OffenseProfile::dps_score(r_zeal.dps));

    // 5. Power mode: caster DPS vs non-DPS eff_primary and pr >= base_max_pr tertiary (only when min_pr >= base_max_pr).
    let mut blizz_orb = mk_item("Orb", "weapon", 37, 0, 1, 75, 0);
    blizz_orb.stats.blizz_skills = 2;
    let mut c_power_nodps = BuildConstraints {
        mode: SearchMode::Power,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        character: CharacterStats {
            base_hell_res: 0,
            ..test_constraints().character
        },
        ..test_constraints()
    };
    let r_power_nodps = eval(&[&blizz_orb], &c_power_nodps);
    let sc_power_nodps = score_of_result_core(&r_power_nodps, &c_power_nodps).unwrap();
    assert_eq!(sc_power_nodps.0, 3);
    assert_eq!(sc_power_nodps.1, 1);
    assert_eq!(sc_power_nodps.2, 0);
    c_power_nodps.min_pr = 75;
    let sc_power_pr75 = score_of_result_core(&r_power_nodps, &c_power_nodps).unwrap();
    assert_eq!(sc_power_pr75.2, 1);
    c_power_nodps.min_pr = 0;

    c_power_nodps.skills = SkillModel::Caster(CasterSkillModel {
        blizz_dmg: vec![100.0, 150.0, 200.0, 250.0],
        ..Default::default()
    });
    let r_power_dps = eval(&[&blizz_orb], &c_power_nodps);
    let sc_power_dps = score_of_result_core(&r_power_dps, &c_power_nodps).unwrap();
    assert!(r_power_dps.dps > 0.0);
    assert_eq!(sc_power_dps.0, r_power_dps.dps.floor() as i32);

    // 6. Max-res mode uses raw resistance sum as tiebreakers[2] (tuple index 5).
    let mut over_helm = mk_item("OverHelm", "helm", 0, 0, 0, 75, 0);
    over_helm.stats.fr = 85;
    let c_max_res = BuildConstraints {
        mode: SearchMode::MaxRes,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        character: CharacterStats {
            base_hell_res: 0,
            ..test_constraints().character
        },
        ..test_constraints()
    };
    let r_mr_base = eval(&[&helm_75], &c_max_res);
    let r_mr_over = eval(&[&over_helm], &c_max_res);
    let sc_mr_base = score_of_result_core(&r_mr_base, &c_max_res).unwrap();
    let sc_mr_over = score_of_result_core(&r_mr_over, &c_max_res).unwrap();
    assert_eq!(sc_mr_base.0, 300);
    assert_eq!(sc_mr_over.0, 300);
    assert_eq!(sc_mr_over.5 - sc_mr_base.5, 10);

    // 7. Leveling melee without DPS tables uses OffenseProfile::Melee.score and aura_skill_bonus.
    let mut melee_wep = mk_item("MeleeWep", "weapon", 0, 0, 1, 0, 0);
    melee_wep.stats.aura_skill_bonus = 2;
    melee_wep.stats.action_skill_bonus = 5;
    melee_wep.stats.ias = 20;
    let c_melee = BuildConstraints {
        offense: OffenseProfile::Melee,
        mode: SearchMode::Leveling,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            base_hell_res: 0,
            ..test_constraints().character
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            has_aura: true,
            ..Default::default()
        }),
        ..test_constraints()
    };
    let r_melee = eval(&[&melee_wep], &c_melee);
    let sc_melee = score_of_result_core(&r_melee, &c_melee).unwrap();
    assert_eq!(
        sc_melee.0,
        OffenseProfile::Melee.score(1 + 2, r_melee.ias_bp, r_melee.cb)
    );

    // 8. Incompatible class/offense combination yields an error.
    let bad = BuildConstraints {
        offense: OffenseProfile::Smite,
        ..c_mf
    };
    assert!(score_of_result_core(&r_eq, &bad).is_err());
}

#[test]
fn test_no_cbf_chill_penalty_affects_dps_ranking() {
    let sword = ItemSpec {
        name: "Plain Sword".into(),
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
    let cbf_armor = ItemSpec {
        name: "CBF Armor".into(),
        slot: Slot::Armor,
        stats: Stats {
            cbf: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    // +10% off-weapon ED without CBF is weaker than 0% ED with CBF (0.85 * 1.10 = 0.935 < 1.0).
    let ed10_armor = ItemSpec {
        name: "Small ED Armor".into(),
        slot: Slot::Armor,
        stats: Stats {
            off_ed: 10,
            ..Default::default()
        },
        ..Default::default()
    };
    // +30% off-weapon ED without CBF overcomes the 15% chill penalty (0.85 * 1.30 = 1.105 > 1.0).
    let ed30_armor = ItemSpec {
        name: "Big ED Armor".into(),
        slot: Slot::Armor,
        stats: Stats {
            off_ed: 30,
            ..Default::default()
        },
        ..Default::default()
    };
    let c = BuildConstraints {
        offense: OffenseProfile::Melee,
        mode: SearchMode::Leveling,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        limit: 1,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 30,
            base_str: 0,
            base_dex: 50,
            base_hell_res: 0,
            ..Default::default()
        },
        target: TargetProfile {
            target_def: 0,
            target_type: TargetType::Trash,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_hits: vec![1],
            action_ed: vec![0],
            ..Default::default()
        }),
        ..Default::default()
    };

    let res_small =
        optimize_builds_core(&[sword.clone(), cbf_armor.clone(), ed10_armor], &[], &c).unwrap();
    assert_eq!(res_small.len(), 1);
    assert!(res_small[0].cbf);
    assert!(res_small[0].items.iter().any(|it| it.name == "CBF Armor"));

    let res_big = optimize_builds_core(&[sword, cbf_armor, ed30_armor], &[], &c).unwrap();
    assert_eq!(res_big.len(), 1);
    assert!(!res_big[0].cbf);
    assert!(res_big[0].items.iter().any(|it| it.name == "Big ED Armor"));
    assert!(res_big[0].dps < res_big[0].raw_dps);
}

#[test]
fn test_ignore_pr_excludes_poison_resist_from_leveling_res_base() {
    let sword = ItemSpec {
        name: "Plain Sword".into(),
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
    let pr_armor = ItemSpec {
        name: "Poison Armor".into(),
        slot: Slot::Armor,
        stats: Stats {
            fr: 75,
            lr: 75,
            cr: 75,
            pr: 75,
            ..Default::default()
        },
        ..Default::default()
    };
    let ias_armor = ItemSpec {
        name: "IAS Armor".into(),
        slot: Slot::Armor,
        stats: Stats {
            fr: 75,
            lr: 75,
            cr: 75,
            pr: 0,
            ias: 20,
            ..Default::default()
        },
        ..Default::default()
    };
    let pr_sc = CharmSpec {
        name: "Emerald SC".into(),
        size: 1,
        pr: 11,
        ..Default::default()
    };
    let life_sc = CharmSpec {
        name: "Vita SC".into(),
        size: 1,
        life: 20,
        ..Default::default()
    };
    let mut c = BuildConstraints {
        offense: OffenseProfile::Melee,
        mode: SearchMode::LevelingRes,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        ignore_pr: false,
        max_charm_slots: 1,
        limit: 1,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 30,
            base_str: 50,
            base_dex: 50,
            base_hell_res: 0,
            ..Default::default()
        },
        target: TargetProfile {
            target_def: 0,
            target_type: TargetType::Trash,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_hits: vec![1],
            action_ed: vec![0],
            ..Default::default()
        }),
        ..Default::default()
    };

    // With ignore_pr=false, Poison Armor wins on res_base (300 vs 225) over IAS Armor.
    let res_with_pr = optimize_builds_core(
        &[sword.clone(), pr_armor.clone(), ias_armor.clone()],
        &[pr_sc.clone(), life_sc.clone()],
        &c,
    )
    .unwrap();
    assert!(
        res_with_pr[0]
            .items
            .iter()
            .any(|it| it.name == "Poison Armor")
    );

    // With ignore_pr=true, both armors tie on F/L/C res_base (225), so IAS Armor wins on DPS
    // and Vita SC beats Emerald SC instead of wasting charm slots on PR.
    c.ignore_pr = true;
    let res_ignore_pr =
        optimize_builds_core(&[sword, pr_armor, ias_armor], &[pr_sc, life_sc], &c).unwrap();
    assert!(
        res_ignore_pr[0]
            .items
            .iter()
            .any(|it| it.name == "IAS Armor")
    );
    assert!(
        res_ignore_pr[0]
            .charms
            .iter()
            .any(|ch| ch.name == "Vita SC")
    );
}

#[test]
fn test_ignore_pr_allows_negative_hell_pr_even_with_preset_min_pr() {
    let armor = ItemSpec {
        name: "No-PR Armor".into(),
        slot: Slot::Armor,
        stats: Stats {
            all_skills: 2,
            fr: 175,
            lr: 175,
            cr: 175,
            pr: 0, // In Hell (-100 base), PR is -100%
            ..Stats::default()
        },
        ..ItemSpec::default()
    };

    let mut c = BuildConstraints {
        mode: SearchMode::Power,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 75,
        min_lr: 75,
        min_cr: 75,
        min_pr: 75, // Preset floor (e.g. tz/power) must be bypassed when ignore_pr=true
        ignore_pr: true,
        max_charm_slots: 1,
        limit: 1,
        character: CharacterStats {
            base_hell_res: -100,
            ..CharacterStats::default()
        },
        ..BuildConstraints::default()
    };

    let pr_sc = CharmSpec {
        name: "Emerald SC".into(),
        size: 1,
        pr: 11,
        ..CharmSpec::default()
    };
    let res = optimize_builds_core(
        std::slice::from_ref(&armor),
        std::slice::from_ref(&pr_sc),
        &c,
    )
    .unwrap();
    assert_eq!(res.len(), 1);
    assert_eq!(res[0].pr, -100);
    assert!(
        res[0].charms.is_empty(),
        "ignore_pr must not pick a pure PR charm even into an empty slot"
    );

    // Same in Speed mode (e.g. lk preset with min_pr=0, ignore_pr=true).
    c.mode = SearchMode::Speed;
    c.min_pr = 0;
    let res_speed = optimize_builds_core(&[armor], &[pr_sc], &c).unwrap();
    assert_eq!(res_speed.len(), 1);
    assert_eq!(res_speed[0].pr, -100);
    assert!(res_speed[0].charms.is_empty());
}

#[test]
fn test_min_fire_abs_enforces_floor_preserves_dominance_and_caps_at_40() {
    let dwarf = ItemSpec {
        name: "Dwarf Star".into(),
        slot: Slot::Ring,
        stats: Stats {
            life: 40,
            fire_abs_pct: 15,
            ..Stats::default()
        },
        ..ItemSpec::default()
    };
    let bk = ItemSpec {
        name: "BK Ring".into(),
        slot: Slot::Ring,
        stats: Stats {
            all_skills: 1,
            life: 40,
            ..Stats::default()
        },
        ..ItemSpec::default()
    };
    let mut c = BuildConstraints {
        mode: SearchMode::Power,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: -100,
        min_lr: -100,
        min_cr: -100,
        min_pr: -100,
        min_fire_abs: 15,
        max_charm_slots: 0,
        limit: 1,
        ..BuildConstraints::default()
    };

    // With min_fire_abs=15, Dwarf Star is preserved during pruning and paired with BK Ring.
    let res = optimize_builds_core(&[bk.clone(), bk.clone(), dwarf.clone()], &[], &c).unwrap();
    assert_eq!(res.len(), 1);
    assert_eq!(res[0].fire_abs_pct, 15);
    assert!(res[0].items.iter().any(|it| it.name == "Dwarf Star"));

    // Cap at 40%: even with two 25% items (sum 50%), min_fire_abs=45 is infeasible and result caps at 40.
    let mut big_abs = dwarf;
    big_abs.stats.fire_abs_pct = 25;
    c.min_fire_abs = 40;
    let res_cap = optimize_builds_core(&[big_abs.clone(), big_abs.clone()], &[], &c).unwrap();
    assert_eq!(res_cap[0].fire_abs_pct, 40);

    c.min_fire_abs = 45;
    let res_over = optimize_builds_core(&[big_abs.clone(), big_abs], &[], &c).unwrap();
    assert!(res_over.is_empty());
}

#[test]
fn test_min_ow_enforces_floor_and_preserves_dominance() {
    let gore = ItemSpec {
        name: "Gore Rider".into(),
        slot: Slot::Boots,
        stats: Stats {
            ow: 10,
            ..Stats::default()
        },
        ..ItemSpec::default()
    };
    let war_trav = ItemSpec {
        name: "War Traveler".into(),
        slot: Slot::Boots,
        stats: Stats {
            life: 40,
            ..Stats::default()
        },
        ..ItemSpec::default()
    };
    let mut c = BuildConstraints {
        mode: SearchMode::Power,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: -100,
        min_lr: -100,
        min_cr: -100,
        min_pr: -100,
        min_ow: 10,
        max_charm_slots: 0,
        limit: 1,
        ..BuildConstraints::default()
    };

    // Even in Power/Caster mode where strip_irrelevant normally zeroes ow, min_ow preserves Gore Rider.
    let res = optimize_builds_core(&[war_trav.clone(), gore.clone()], &[], &c).unwrap();
    assert_eq!(res.len(), 1);
    assert_eq!(res[0].ow, 10);
    assert!(res[0].items.iter().any(|it| it.name == "Gore Rider"));

    // Higher floor excludes Gore Rider (10% OW < 25%).
    c.min_ow = 25;
    let res_over = optimize_builds_core(&[war_trav, gore], &[], &c).unwrap();
    assert!(res_over.is_empty());
}

#[test]
fn test_min_dps_filters_gear_and_uses_dps_charms_across_modes() {
    // 1) Melee in leveling-res & mf modes: verifies min_dps enforces DPS floor,
    // preserves DPS stats/weapon damage in non-leveling dominance pruning, and uses
    // DPS charms when gear alone is below min_dps.
    let weak_sword = ItemSpec {
        name: "Weak Sword".into(),
        slot: Slot::Weapon,
        wclass: Some(WeaponClass::OneHandSwing),
        wep_phys_2x: Half::from_raw(100),
        can_zeal: true,
        stats: Stats {
            itd: 1,
            mf: 50,
            ..Default::default()
        },
        ..Default::default()
    };
    let strong_sword = ItemSpec {
        name: "Strong Sword".into(),
        slot: Slot::Weapon,
        wclass: Some(WeaponClass::OneHandSwing),
        wep_phys_2x: Half::from_raw(240),
        can_zeal: true,
        stats: Stats {
            itd: 1,
            mf: 0,
            ..Default::default()
        },
        ..Default::default()
    };
    let res_armor = ItemSpec {
        name: "Res Armor".into(),
        slot: Slot::Armor,
        stats: Stats {
            fr: 60,
            lr: 60,
            cr: 60,
            pr: 60,
            mf: 40,
            ..Default::default()
        },
        ..Default::default()
    };
    let fire_sc = CharmSpec {
        name: "Flaming SC".into(),
        size: 1,
        flat_fire_2x: Half::from_raw(60), // +30 avg fire dmg per hit
        ..Default::default()
    };
    let mf_sc = CharmSpec {
        name: "Fortune SC".into(),
        size: 1,
        mf: 7,
        ..Default::default()
    };
    let base_melee_c = BuildConstraints {
        offense: OffenseProfile::Melee,
        mode: SearchMode::Mf,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 1,
        limit: 1,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 30,
            base_str: 50,
            base_dex: 50,
            base_hell_res: 0,
            ..Default::default()
        },
        target: TargetProfile {
            target_def: 0,
            target_type: TargetType::Trash,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_hits: vec![1],
            action_ed: vec![0],
            ..Default::default()
        }),
        ..Default::default()
    };

    // Baseline MF mode picks Weak Sword (50 MF) + Fortune SC (7 MF).
    let mf_base = optimize_builds_core(
        &[weak_sword.clone(), strong_sword.clone(), res_armor.clone()],
        &[fire_sc.clone(), mf_sc.clone()],
        &base_melee_c,
    )
    .unwrap();
    assert!(mf_base[0].items.iter().any(|it| it.name == "Weak Sword"));
    assert!(mf_base[0].charms.iter().any(|ch| ch.name == "Fortune SC"));
    let weak_dps = mf_base[0].dps;

    // Setting min_dps just above Weak Sword + Fortune SC forces Flaming SC while keeping Weak Sword (50 MF).
    let mut mf_charm_c = base_melee_c.clone();
    mf_charm_c.min_dps = (weak_dps + 20.0) as i32;
    let mf_charm = optimize_builds_core(
        &[weak_sword.clone(), strong_sword.clone(), res_armor.clone()],
        &[fire_sc.clone(), mf_sc.clone()],
        &mf_charm_c,
    )
    .unwrap();
    assert_eq!(mf_charm.len(), 1);
    assert!(mf_charm[0].dps >= f64::from(mf_charm_c.min_dps));
    assert!(mf_charm[0].items.iter().any(|it| it.name == "Weak Sword"));
    assert!(mf_charm[0].charms.iter().any(|ch| ch.name == "Flaming SC"));

    // Setting min_dps above Weak Sword + Flaming SC forces Strong Sword (must not be dominance-pruned in MF mode!).
    let mut mf_wep_c = base_melee_c.clone();
    mf_wep_c.min_dps = (mf_charm[0].dps + 20.0) as i32;
    let mf_wep = optimize_builds_core(
        &[weak_sword.clone(), strong_sword.clone(), res_armor.clone()],
        &[fire_sc.clone(), mf_sc.clone()],
        &mf_wep_c,
    )
    .unwrap();
    assert_eq!(mf_wep.len(), 1);
    assert!(mf_wep[0].dps >= f64::from(mf_wep_c.min_dps));
    assert!(mf_wep[0].items.iter().any(|it| it.name == "Strong Sword"));
    assert!(mf_wep[0].charms.iter().any(|ch| ch.name == "Fortune SC"));

    // Unreachable min_dps returns empty.
    let mut impossible_c = base_melee_c.clone();
    impossible_c.min_dps = 999_999;
    let empty = optimize_builds_core(
        &[weak_sword, strong_sword, res_armor],
        &[fire_sc, mf_sc],
        &impossible_c,
    )
    .unwrap();
    assert!(empty.is_empty());

    // 2) Caster in MF mode with min_dps: must use Cold Skiller charm to lift caster DPS over floor.
    let mf_wand = ItemSpec {
        name: "MF Wand".into(),
        slot: Slot::Weapon,
        stats: Stats {
            mf: 50,
            ..Default::default()
        },
        ..Default::default()
    };
    let skiller_gc = CharmSpec {
        name: "Chilling GC".into(),
        size: 3,
        skills: 1,
        ..Default::default()
    };
    let mf_sc_sorc = CharmSpec {
        name: "MF SC".into(),
        size: 1,
        mf: 7,
        ..Default::default()
    };
    let mut sorc_c = BuildConstraints {
        offense: OffenseProfile::Caster,
        mode: SearchMode::Mf,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 3,
        limit: 1,
        character: CharacterStats {
            char_class: CharClass::Sorceress,
            char_level: 80,
            base_str: 50,
            base_dex: 50,
            base_hell_res: 0,
            ..Default::default()
        },
        skills: SkillModel::Caster(CasterSkillModel {
            blizz_dmg: vec![1000.0, 1500.0, 2000.0],
            ..Default::default()
        }),
        ..Default::default()
    };
    let sorc_base = optimize_builds_core(
        std::slice::from_ref(&mf_wand),
        &[skiller_gc.clone(), mf_sc_sorc.clone()],
        &sorc_c,
    )
    .unwrap();
    assert!(sorc_base[0].charms.iter().any(|ch| ch.name == "MF SC"));
    let base_caster_dps = sorc_base[0].dps;

    sorc_c.min_dps = (base_caster_dps + 100.0) as i32;
    let sorc_min = optimize_builds_core(&[mf_wand], &[skiller_gc, mf_sc_sorc], &sorc_c).unwrap();
    assert_eq!(sorc_min.len(), 1);
    assert!(sorc_min[0].dps >= f64::from(sorc_c.min_dps));
    assert!(sorc_min[0].charms.iter().any(|ch| ch.name == "Chilling GC"));
}

#[test]
fn test_min_block_filters_gear_preserves_block_stats_and_uses_dex_charms() {
    let staff_2h = crate::types::mk_test_item("Big Staff", "weapon2h", 0, 0, 4, 0, 0);
    let wand = crate::types::mk_test_item("Caster Sword", "weapon", 0, 0, 2, 0, 0);
    let mut low_block_shield =
        crate::types::mk_test_item("Low Block Spirit", "shield", 0, 0, 2, 0, 0);
    low_block_shield.stats.block_pct = 20; // +30 Pal +14 HS(1) = 64 -> at clvl 50, dex 100: 64*85/100 = 54%
    let mut high_block_shield =
        crate::types::mk_test_item("Sacred Targe Spirit", "shield", 0, 0, 1, 0, 0);
    high_block_shield.stats.block_pct = 60; // +30 Pal +23 HS(4) = 113 -> at clvl 50, dex 80: 113*65/100 = 73%; +5 dex -> 75%
    let mut dex_sc = CharmSpec {
        name: "Dex SC".to_string(),
        size: 1,
        dex_bonus: 5,
        ..Default::default()
    };
    dex_sc.loc = "inv".to_string();

    let mut c = BuildConstraints {
        mode: SearchMode::Power,
        offense: OffenseProfile::Caster,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        min_block: 75,
        max_charm_slots: 3,
        limit: 1,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 50,
            base_str: 100,
            base_dex: 80,
            base_hell_res: 0,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            holy_shield_base_lvl: 1,
            ..Default::default()
        }),
        ..Default::default()
    };

    // Without dex charm, max block is unreachable with clvl 50 & base_dex 85 (72% < 75%).
    let items = vec![
        staff_2h.clone(),
        wand.clone(),
        low_block_shield.clone(),
        high_block_shield.clone(),
    ];
    let no_charms = optimize_builds_core(&items, &[], &c).unwrap();
    assert!(no_charms.is_empty());

    // With +5 dex charm, Sacred Targe reaches 75% block while 2H staff & low-block shield are rejected.
    let with_dex = optimize_builds_core(&items, &[dex_sc], &c).unwrap();
    assert_eq!(with_dex.len(), 1);
    assert_eq!(with_dex[0].block_pct, 75);
    assert!(with_dex[0].hs_active);
    assert!(
        with_dex[0]
            .items
            .iter()
            .any(|it| it.name == "Sacred Targe Spirit")
    );
    assert!(with_dex[0].charms.iter().any(|ch| ch.name == "Dex SC"));

    // Impossible min_block > 75 yields empty result.
    c.min_block = 76;
    assert!(optimize_builds_core(&items, &[], &c).unwrap().is_empty());
}

#[test]
fn test_respec_stat_allocation_max_block_life_tradeoff_and_tight_budget() {
    // Spirit Broad Sword (req_str=48, +2 skills) + two Spirit shields (+2 skills each):
    //   - Sacred Targe (req_str=86, block=60)
    //   - Monarch (req_str=156, block=42)
    // Plus a +10 Str ring to verify gear +Str reduces invested Str and increases Vitality/Life.
    let mut sword = crate::types::mk_test_item("Spirit Broad Sword", "weapon", 35, 55, 2, 0, 0);
    sword.req_str = 48;
    let mut st = crate::types::mk_test_item("Spirit Sacred Targe", "shield", 35, 55, 2, 35, 0);
    st.req_str = 86;
    st.stats.block_pct = 60;
    let mut monarch = crate::types::mk_test_item("Spirit Monarch", "shield", 35, 55, 2, 35, 0);
    monarch.req_str = 156;
    monarch.stats.block_pct = 42;
    let mut str_ring = crate::types::mk_test_item("Str Ring", "ring", 10, 0, 0, 0, 0);
    str_ring.stats.str_bonus = 10;

    // Level 55 Paladin: start stats 25/20/25/15, 270 stat points (54*5), zero_vit_life = 55 + 54*2 = 163.
    let mut c = BuildConstraints {
        mode: SearchMode::Power,
        offense: OffenseProfile::Caster,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        min_block: 75,
        max_charm_slots: 3,
        limit: 2,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 55,
            base_life: 163,
            base_mana: 96,
            base_str: 25,
            base_dex: 20,
            base_hell_res: 0,
            use_bo: false,
            respec_stat_budget: 270,
            start_str: 25,
            start_dex: 20,
            start_vit: 25,
            start_ene: 15,
            zero_vit_life: 163,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            holy_shield_base_lvl: 1,
            ..Default::default()
        }),
        ..Default::default()
    };

    let items = vec![sword.clone(), st.clone(), monarch.clone(), str_ring.clone()];
    let res = optimize_builds_core(&items, &[], &c).unwrap();
    assert_eq!(res.len(), 2);
    let best = &res[0];
    let second = &res[1];
    // Sacred Targe beats Monarch on life_bo because it needs far less Str and Dex.
    assert!(best.items.iter().any(|it| it.name == "Spirit Sacred Targe"));
    assert!(second.items.iter().any(|it| it.name == "Spirit Monarch"));
    assert_eq!(best.block_pct, 75);
    assert!(best.hs_active);
    assert!(best.life_no_bo > second.life_no_bo);
    // Str Ring gives +10 Str -> need base_str = 86 - 10 = 76 (51 invested).
    assert_eq!(best.alloc_str, 76);
    assert_eq!(best.gear_str, 10);
    assert_eq!(best.gear_dex, 0);
    assert_eq!(best.charm_str, 0);
    assert_eq!(best.charm_dex, 0);
    // HS lvl = 1 + 4 = 5 -> hs_block(5) = 10 + 30*(550/11)/100 = 25; shield_block = 60 + 30 + 25 = 115.
    // min_dex_for_block(75, 115, 55) = ceil(75*110/115) + 15 = ceil(8250/115) + 15 = 72 + 15 = 87.
    assert_eq!(best.alloc_dex, 87);
    let inv_str = best.alloc_str - 25;
    let inv_dex = best.alloc_dex - 20;
    let inv_vit = best.alloc_vit - 25;
    assert_eq!(inv_str + inv_dex + inv_vit, 270);
    assert_eq!(best.alloc_ene, 15);
    assert_eq!(best.respec_stat_budget, 270);
    assert_eq!(best.life_no_bo, 163 + inv_vit * 3);

    // Tight budget: inv_str (51) + inv_dex (67) = 118. With budget 110, infeasible without charms,
    // but a +10 Str charm rescues the build!
    c.character.respec_stat_budget = 110;
    c.limit = 1;
    assert!(
        optimize_builds_core(&[sword.clone(), st.clone(), str_ring.clone()], &[], &c)
            .unwrap()
            .is_empty()
    );
    let str_charm = CharmSpec {
        name: "Large Charm of Strength".to_string(),
        size: 2,
        str_bonus: 10,
        loc: "inv".to_string(),
        ..Default::default()
    };
    let rescued = optimize_builds_core(
        &[sword.clone(), st.clone(), str_ring.clone()],
        &[str_charm],
        &c,
    )
    .unwrap();
    assert_eq!(rescued.len(), 1);
    assert_eq!(rescued[0].block_pct, 75);
    assert_eq!(rescued[0].alloc_str, 66); // 86 - 10 (ring) - 10 (charm)
    assert_eq!(rescued[0].alloc_dex, 87);
    assert_eq!(
        (rescued[0].alloc_str - 25) + (rescued[0].alloc_dex - 20) + (rescued[0].alloc_vit - 25),
        110
    );

    // Split Str+Dex rescue: over=8, neither +5 Str nor +5 Dex alone suffices, together they rescue.
    let split_str = CharmSpec {
        name: "Str SC".to_string(),
        size: 1,
        str_bonus: 5,
        loc: "inv".to_string(),
        ..Default::default()
    };
    let split_dex = CharmSpec {
        name: "Dex SC".to_string(),
        size: 1,
        dex_bonus: 5,
        loc: "inv".to_string(),
        ..Default::default()
    };
    let split_rescued =
        optimize_builds_core(&[sword, st, str_ring], &[split_str, split_dex], &c).unwrap();
    assert_eq!(split_rescued.len(), 1);
    assert_eq!(split_rescued[0].block_pct, 75);
    assert_eq!(split_rescued[0].alloc_str, 71);
    assert_eq!(split_rescued[0].alloc_dex, 82);
    assert_eq!(split_rescued[0].gear_str, 10);
    assert_eq!(split_rescued[0].gear_dex, 0);
    assert_eq!(split_rescued[0].charm_str, 5);
    assert_eq!(split_rescued[0].charm_dex, 5);
}

#[test]
fn test_paladin_caster_dps_leveling_picks_fcr_and_combat_offensive_charms() {
    let mut c = test_constraints();
    c.mode = SearchMode::Leveling;
    c.offense = OffenseProfile::Caster;
    c.min_fcr = 0;
    c.min_fhr = 0;
    c.min_fr = 0;
    c.min_lr = 0;
    c.min_cr = 0;
    c.min_pr = 0;
    c.min_block = 75;
    c.max_charm_slots = 6;
    c.character = CharacterStats {
        char_class: CharClass::Paladin,
        char_level: 60,
        base_life: 200,
        base_mana: 100,
        base_str: 25,
        base_dex: 20,
        base_hell_res: 0,
        respec_stat_budget: 250,
        start_str: 25,
        start_dex: 20,
        start_vit: 25,
        start_ene: 15,
        zero_vit_life: 170,
        ..Default::default()
    };
    c.skills = SkillModel::Caster(CasterSkillModel {
        holy_shield_base_lvl: 1,
        defiance_base_lvl: 1,
        spell_dmg: vec![500.0, 625.0, 750.0, 875.0, 1000.0, 1125.0, 1250.0],
        spell_aura_mult: vec![2.0, 2.1, 2.2, 2.3, 2.4, 2.5, 2.6],
        spell_is_aoe: true,
        spell_cooldown_frames: 0,
        ..Default::default()
    });

    let wep_fcr = mk_item("Fast Wand", "weapon", 50, 0, 0, 0, 0);
    let wep_sk = mk_item("Skill Wand", "weapon", 0, 0, 1, 0, 0);
    let mut shield = mk_item("Spirit ST", "shield", 75, 0, 2, 0, 0);
    shield.stats.block_pct = 60;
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
    let life_gc = CharmSpec {
        name: "Life GC".into(),
        size: 3,
        life: 40,
        ..Default::default()
    };

    let items = vec![wep_fcr, wep_sk, shield];
    let charms = vec![combat_gc, off_gc, life_gc];
    let results = optimize_builds_core(&items, &charms, &c).unwrap();
    assert!(!results.is_empty());
    let best = &results[0];
    assert!(best.hs_active);
    assert_eq!(best.block_pct, 75);
    assert!(best.dps > 0.0);
    // Should pick both skillers (Combat GC + Offensive GC) over Life GC to maximize caster DPS.
    let charm_names: Vec<&str> = best.charms.iter().map(|ch| ch.name.as_str()).collect();
    assert!(charm_names.contains(&"Combat GC"));
    assert!(charm_names.contains(&"Offensive GC"));
    assert!(!charm_names.contains(&"Life GC"));

    // In Power mode with only 3 charm slots, Combat GC (+25% dmg) must beat Offensive GC (+5% mult)
    // even when Offensive GC has more life (testing improve_for_dps in SearchMode::Power).
    let mut c_pow = c.clone();
    c_pow.mode = SearchMode::Power;
    c_pow.max_charm_slots = 3;
    let mut off_gc_life = charms[1].clone();
    off_gc_life.life = 45;
    let pow_res = optimize_builds_core(&items, &[off_gc_life, charms[0].clone()], &c_pow).unwrap();
    assert!(!pow_res.is_empty());
    assert_eq!(pow_res[0].charms.len(), 1);
    assert_eq!(pow_res[0].charms[0].name, "Combat GC");
}

#[test]
fn test_respec_lvl99_smite_fanaticism_max_block_prunes_and_matches_brute_force() {
    let mut c = test_constraints();
    c.mode = SearchMode::Leveling;
    c.offense = OffenseProfile::Smite;
    c.limit = 1;
    c.min_fcr = 0;
    c.min_fhr = 0;
    c.min_fr = 0;
    c.min_lr = 0;
    c.min_cr = 0;
    c.min_pr = -100;
    c.min_block = 75;
    c.max_charm_slots = 6;
    c.character = CharacterStats {
        char_class: CharClass::Paladin,
        char_level: 99,
        base_life: 251,
        base_mana: 162,
        base_str: 25,
        base_dex: 20,
        base_hell_res: -70,
        respec_stat_budget: 505,
        start_str: 25,
        start_dex: 20,
        start_vit: 25,
        start_ene: 15,
        zero_vit_life: 251,
        ..Default::default()
    };
    c.skills = SkillModel::Melee(MeleeSkillModel {
        action_ed: (0..=20).map(|i| 300 + i * 15).collect(),
        action_hits: vec![1; 21],
        has_aura: true,
        holy_shield_base_lvl: 20,
        defiance_base_lvl: 20,
        aura_ed: (0..=20).map(|i| 373 + i * 17).collect(),
        aura_ias: (0..=20).map(|i| 35 + i / 4).collect(),
        ..Default::default()
    });

    let mut items: Vec<ItemSpec> = Vec::new();
    // Weapons (Smite ignores weapon phys dmg, uses WSM/IAS/CB/skills/+dmg)
    for (i, (wsm, ias, cb, req_str, req_dex)) in [
        (-30, 35, 0, 25, 136),
        (-10, 20, 40, 80, 30),
        (0, 15, 25, 110, 50),
        (10, 0, 10, 140, 80),
    ]
    .into_iter()
    .enumerate()
    {
        let mut w = mk_item(
            &format!("Wep{i}"),
            "weapon",
            0,
            0,
            if i == 0 { 2 } else { 0 },
            0,
            0,
        );
        w.wsm = wsm;
        w.stats.ias = ias;
        w.stats.cb = cb;
        w.req_str = req_str;
        w.req_dex = req_dex;
        items.push(w);
    }
    // Shields (with Smite base dmg & block)
    for (i, (smite_2x, blk, res, req_str)) in
        [(92, 60, 45, 86), (92, 52, 35, 142), (56, 55, 20, 115)]
            .into_iter()
            .enumerate()
    {
        let mut s = mk_item(
            &format!("Shield{i}"),
            "shield",
            0,
            0,
            if i == 0 { 2 } else { 1 },
            0,
            0,
        );
        s.stats.flat_phys_2x = Half::from_raw(smite_2x);
        s.stats.block_pct = blk;
        s.stats.fr = res;
        s.stats.lr = res;
        s.stats.cr = res;
        s.stats.pr = res;
        s.req_str = req_str;
        items.push(s);
    }
    // Single slots with varied req_str/req_dex so pruning must rely on tight upper bounds.
    for slot in ["helm", "armor", "amulet", "belt", "gloves", "boots"] {
        for i in 0..4 {
            let mut it = mk_item(&format!("{slot}{i}"), slot, 0, 0, i32::from(i == 0), 0, 0);
            it.req_str = 40 + i * 25;
            it.req_dex = if i % 2 == 0 { 0 } else { 30 + i * 15 };
            it.stats.fr = 15 + (3 - i) * 5;
            it.stats.lr = 10 + i * 5;
            it.stats.cr = 10 + i * 4;
            it.stats.cb = if i == 0 {
                15
            } else if i == 1 {
                10
            } else {
                0
            };
            it.stats.ias = if i == 0 {
                20
            } else if i == 2 {
                10
            } else {
                0
            };
            it.stats.str_bonus = i * 5;
            it.stats.life = (3 - i) * 15;
            items.push(it);
        }
    }
    for i in 0..4 {
        let mut r = mk_item(&format!("Ring{i}"), "ring", 0, 0, 0, 0, 0);
        r.stats.fr = 15 + i * 3;
        r.stats.lr = 15 + (3 - i) * 3;
        r.stats.str_bonus = i * 4;
        r.stats.dex_bonus = (3 - i) * 5;
        r.stats.cbf = i32::from(i == 0);
        items.push(r);
    }
    let charms = vec![
        CharmSpec {
            name: "Combat GC".into(),
            size: 3,
            action_skills: 1,
            ..Default::default()
        },
        CharmSpec {
            name: "Res SC".into(),
            size: 1,
            fr: 11,
            lr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "Life SC".into(),
            size: 1,
            life: 20,
            ..Default::default()
        },
    ];

    let results = optimize_builds_core(&items, &charms, &c).unwrap();
    assert_eq!(results.len(), 1);
    let best = &results[0];
    assert_eq!(best.block_pct, 75);
    assert!(best.hs_active);
    assert!(best.dps > 0.0);
    // Total Cartesian combinations = 12 hands * 4^6 single slots * 6 ring pairs = 294,912.
    // With tight respec Str/Dex upper bounds, branch-and-bound prunes >95% of the tree.
    assert!(
        best.evaluated_candidates < 5_000,
        "expected tight respec pruning (<5000 evals), got {}",
        best.evaluated_candidates
    );

    // Brute-force parity check on a compact subset including varied req_str/req_dex.
    let small_items: Vec<ItemSpec> = items
        .iter()
        .filter(|it| {
            it.name.ends_with('0')
                || it.name.ends_with('1')
                || (it.slot == Slot::Ring && it.name.ends_with('2'))
        })
        .cloned()
        .collect();
    let opt_small = optimize_builds_core(&small_items, &charms, &c).unwrap();
    let bf_small = brute_force_top_scores(&small_items, &charms, &c, SearchMode::Leveling);
    assert_eq!(opt_small.len(), 1);
    assert!(!bf_small.is_empty());
    assert_eq!(
        score_of_result_core(&opt_small[0], &c).unwrap(),
        bf_small[0].without_locality_tuple()
    );
}

#[test]
fn test_optimize_builds_interruptible_stops_early() {
    let mut c = test_constraints();
    c.mode = SearchMode::Leveling;
    c.offense = OffenseProfile::Caster;
    c.min_fcr = 0;
    c.min_fhr = 0;
    c.min_fr = 0;
    c.min_lr = 0;
    c.min_cr = 0;
    c.min_pr = 0;
    c.character.base_hell_res = 0;
    c.character.base_str = 200;
    c.character.base_dex = 200;
    c.limit = 1;

    let mut items: Vec<ItemSpec> = Vec::new();
    for slot in [
        "weapon", "shield", "helm", "armor", "amulet", "belt", "gloves", "boots", "ring",
    ] {
        for i in 0..5 {
            let mut it = mk_item(&format!("{slot}{i}"), slot, i * 5, i * 5, 0, 0, 0);
            it.stats.fr = 5 + i * 3;
            it.stats.lr = 20 - i * 3;
            it.stats.cr = 10 + (i % 3) * 4;
            it.req_str = 20 + i * 10;
            items.push(it);
        }
    }
    let mut calls = 0usize;
    let mut stop = || {
        calls += 1;
        true
    };
    let err = optimize_builds_with_baseline_interruptible(&items, &[], &c, None, Some(&mut stop))
        .unwrap_err();
    assert_eq!(err, EngineError::Interrupted);
    assert_eq!(calls, 1);
}

#[test]
fn test_enemy_conviction_search_and_brute_force_parity() {
    // Hell (-100) + enemy Conviction Lv20 (-125 F/L/C only, -90% skill_armor_percent).
    // Include set items + charms so init_acc, set-leaf reconstruction, and the charm solver
    // are all exercised against brute force.
    let mut c = test_constraints();
    c.mode = SearchMode::Leveling;
    c.offense = OffenseProfile::Melee;
    c.min_fcr = 0;
    c.min_fhr = 0;
    c.min_fr = 75;
    c.min_lr = 75;
    c.min_cr = 75;
    c.min_pr = 50; // Requires only 150 total PR (Hell -100 + 150 = 50), NOT 275!
    c.max_charm_slots = 4;
    c.limit = 3;
    c.character = CharacterStats {
        char_class: CharClass::Paladin,
        char_level: 90,
        base_str: 200,
        base_dex: 200,
        base_hell_res: -100,
        enemy_ele_res_penalty: -125,
        enemy_def_pct: -90,
        bo_base_bonus: 0,
        use_bo: false,
        ..Default::default()
    };
    c.skills = SkillModel::Melee(MeleeSkillModel {
        holy_shield_base_lvl: 1,
        defiance_base_lvl: 2,
        ..Default::default()
    });

    let mut set_armor = mk_item("Set Armor", "armor", 0, 0, 1, 0, 0);
    set_armor.set_group = SetId::new(1);
    set_armor.set_item_id = 1;
    set_armor.stats.defense = 500;
    set_armor.stats.fr = 200;
    set_armor.stats.lr = 200;
    set_armor.stats.cr = 200;
    set_armor.stats.pr = 100;

    let b2 = Stats {
        fr: 50,
        lr: 50,
        cr: 50,
        pr: 50,
        ..Default::default()
    };

    let mut set_gloves = mk_item("Set Gloves", "gloves", 0, 0, 0, 0, 0);
    set_gloves.set_group = SetId::new(1);
    set_gloves.set_item_id = 2;
    set_gloves.stats.defense = 50;
    set_gloves.set_bonuses = vec![(2, b2)];

    let mut alt_armor = mk_item("Alt Armor", "armor", 0, 0, 2, 0, 0);
    alt_armor.stats.defense = 400;
    alt_armor.stats.fr = 260;
    alt_armor.stats.lr = 260;
    alt_armor.stats.cr = 260;
    alt_armor.stats.pr = 150;

    let mut shield = mk_item("HoZ", "shield", 0, 0, 0, 0, 0);
    shield.stats.defense = 500;
    shield.stats.fr = 40;
    shield.stats.lr = 40;
    shield.stats.cr = 40;
    shield.stats.pr = 0;

    let items = vec![set_armor, set_gloves, alt_armor, shield];
    let charms = vec![
        CharmSpec {
            name: "AllRes SC".into(),
            size: 1,
            fr: 15,
            lr: 15,
            cr: 15,
            pr: 15,
            ..Default::default()
        },
        CharmSpec {
            name: "Psn SC".into(),
            size: 1,
            pr: 15,
            ..Default::default()
        },
    ];

    let opt = optimize_builds_core(&items, &charms, &c).expect("search ok");
    let bf_scores = brute_force_top_scores(&items, &charms, &c, SearchMode::Leveling);
    assert!(!opt.is_empty());
    assert_eq!(opt.len(), bf_scores.len().min(c.limit));
    let rc = BuildConstraints {
        mode: SearchMode::Leveling,
        ..c.clone()
    };
    for (o, &bf_sc) in opt.iter().zip(bf_scores.iter()) {
        assert_eq!(
            score_of_result_core(o, &rc).expect("score ok"),
            bf_sc.without_locality_tuple()
        );
    }
    // Best build uses Alt Armor (+2 skills) + HoZ + AllRes SC + Psn SC:
    // F/L/C = -100 - 125 + 260 + 40 + 15 = 90 -> capped at 75
    // PR = -100 + 150 + 15 + 15 = 80 -> capped at 75 (NOT penalized by -125!)
    assert_eq!((opt[0].fr, opt[0].lr, opt[0].cr), (75, 75, 75));
    assert_eq!(opt[0].pr, 75);
    assert_eq!(opt[0].pr_raw, 80);
    // Defense reflects Holy Shield (+55% at slvl 1 + 2 skills = +85% -> 100 + 85 - 90 = 95%)
    assert!(opt[0].defense < opt[0].gear_defense + 200 / 4);
}

#[test]
fn test_base_pdr_pct_search_and_brute_force_parity() {
    // Exercise base_pdr_pct (e.g. Fade Lv15 = +15% PDR) with both set and non-set leaves,
    // a min_pdr constraint satisfied only via base_pdr_pct + gear, and 50% hard cap.
    let mut c = test_constraints();
    c.mode = SearchMode::Leveling;
    c.offense = OffenseProfile::Melee;
    c.min_fcr = 0;
    c.min_fhr = 0;
    c.min_fr = 0;
    c.min_lr = 0;
    c.min_cr = 0;
    c.min_pr = 0;
    c.min_pdr = 25;
    c.max_charm_slots = 0;
    c.limit = 4;
    c.character = CharacterStats {
        char_class: CharClass::Paladin,
        char_level: 90,
        base_str: 200,
        base_dex: 200,
        base_hell_res: 0,
        base_pdr_pct: 15,
        bo_base_bonus: 0,
        use_bo: false,
        ..Default::default()
    };

    let mut set_helm = mk_item("Set Helm", "helm", 0, 0, 1, 0, 0);
    set_helm.set_group = SetId::new(1);
    set_helm.set_item_id = 1;
    set_helm.stats.pdr_pct = 5;

    let mut set_belt = mk_item("Set Belt", "belt", 0, 0, 0, 0, 0);
    set_belt.set_group = SetId::new(1);
    set_belt.set_item_id = 2;
    set_belt.set_bonuses = vec![(
        2,
        Stats {
            pdr_pct: 10,
            ..Default::default()
        },
    )];

    let mut shako = mk_item("Shako", "helm", 0, 0, 2, 0, 0);
    shako.stats.pdr_pct = 10;

    let mut dungos = mk_item("Verdungo", "belt", 0, 0, 0, 0, 0);
    dungos.stats.pdr_pct = 15;

    let mut shaft = mk_item("Shaftstop", "armor", 0, 0, 0, 0, 0);
    shaft.stats.pdr_pct = 30;

    let items = vec![set_helm, set_belt, shako, dungos, shaft];
    let opt = optimize_builds_core(&items, &[], &c).expect("search ok");
    let bf_scores = brute_force_top_scores(&items, &[], &c, SearchMode::Leveling);
    assert!(!opt.is_empty());
    assert_eq!(opt.len(), bf_scores.len().min(c.limit));
    for (o, &bf_sc) in opt.iter().zip(bf_scores.iter()) {
        assert!(o.pdr_pct >= 25 && o.pdr_pct <= 50);
        assert_eq!(
            score_of_result_core(o, &c).expect("score ok"),
            bf_sc.without_locality_tuple()
        );
    }
    // Shako (10) + Verdungo (15) + Shaftstop (30) + base (15) = 70 -> capped at 50.
    assert_eq!(opt[0].pdr_pct, 50);
}

#[test]
fn test_salvation_aura_ele_res_search_and_brute_force_parity() {
    // Salvation scaling with +all_skills / +aura_skill_bonus under Hell (-100) + Conviction (-125).
    // Verify set/non-set leaves, can_prune_ub, CharmSolver, and brute-force parity.
    let mut c = test_constraints();
    c.mode = SearchMode::Leveling;
    c.offense = OffenseProfile::Melee;
    c.min_fcr = 0;
    c.min_fhr = 0;
    c.min_fr = 75;
    c.min_lr = 75;
    c.min_cr = 75;
    c.min_pr = 0;
    c.ignore_pr = true;
    c.max_charm_slots = 3;
    c.limit = 4;
    c.character = CharacterStats {
        char_class: CharClass::Paladin,
        char_level: 90,
        base_str: 200,
        base_dex: 200,
        base_hell_res: -100,
        enemy_ele_res_penalty: -125,
        bo_base_bonus: 0,
        use_bo: false,
        ..Default::default()
    };
    c.skills = SkillModel::Melee(MeleeSkillModel {
        // Salvation slvl 1..=10
        aura_ele_res: vec![60, 70, 77, 82, 85, 88, 91, 93, 95, 97],
        ..Default::default()
    });

    // +3 all_skills + +2 Defensive Auras => +5 -> Salvation +88 F/L/C
    let mut scepter = mk_item("Def Scepter", "weapon", 0, 0, 3, 0, 0);
    scepter.stats.aura_skill_bonus = 2;
    scepter.stats.fr = 100;
    scepter.stats.lr = 100;
    scepter.stats.cr = 100;

    let mut plain_wep = mk_item("Plain Wep", "weapon", 0, 0, 0, 0, 0);
    plain_wep.stats.fr = 120;
    plain_wep.stats.lr = 120;
    plain_wep.stats.cr = 120;

    let mut set_armor = mk_item("Set Armor", "armor", 0, 0, 1, 0, 0);
    set_armor.set_group = SetId::new(1);
    set_armor.set_item_id = 1;
    set_armor.stats.fr = 80;
    set_armor.stats.lr = 80;
    set_armor.stats.cr = 80;

    let mut set_helm = mk_item("Set Helm", "helm", 0, 0, 0, 0, 0);
    set_helm.set_group = SetId::new(1);
    set_helm.set_item_id = 2;
    set_helm.set_bonuses = vec![(
        2,
        Stats {
            all_skills: 2,
            fr: 20,
            lr: 20,
            cr: 20,
            ..Default::default()
        },
    )];

    let mut alt_armor = mk_item("Alt Armor", "armor", 0, 0, 0, 0, 0);
    alt_armor.stats.fr = 110;
    alt_armor.stats.lr = 110;
    alt_armor.stats.cr = 110;

    let items = vec![scepter, plain_wep, set_armor, set_helm, alt_armor];
    let charms = vec![
        CharmSpec {
            name: "AllRes SC 1".into(),
            size: 1,
            fr: 15,
            lr: 15,
            cr: 15,
            pr: 15,
            ..Default::default()
        },
        CharmSpec {
            name: "AllRes SC 2".into(),
            size: 1,
            fr: 10,
            lr: 10,
            cr: 10,
            pr: 10,
            ..Default::default()
        },
    ];

    let opt = optimize_builds_core(&items, &charms, &c).expect("search ok");
    let bf_scores = brute_force_top_scores(&items, &charms, &c, SearchMode::Leveling);
    assert!(!opt.is_empty());
    assert_eq!(opt.len(), bf_scores.len().min(c.limit));
    for (o, &bf_sc) in opt.iter().zip(bf_scores.iter()) {
        assert_eq!((o.fr, o.lr, o.cr), (75, 75, 75));
        assert_eq!(
            score_of_result_core(o, &c).expect("score ok"),
            bf_sc.without_locality_tuple()
        );
    }
}

#[test]
fn test_salvation_with_dps_tables_skill_charms_caster_and_res_modes_matches_brute_force() {
    // 1. Smite with action_ed DPS tables (exercises improve_for_dps) + Torch/Anni/Defensive Auras GC
    //    where Torch/Anni/Def GC Salvation scaling is required to satisfy min_fr/lr/cr = 75.
    let salv_tbl = vec![60, 70, 77, 82, 85, 88, 91, 93, 95, 97, 99, 100];
    let mut c_smite = test_constraints();
    c_smite.mode = SearchMode::Leveling;
    c_smite.offense = OffenseProfile::Smite;
    c_smite.min_fcr = 0;
    c_smite.min_fhr = 0;
    c_smite.min_fr = 75;
    c_smite.min_lr = 75;
    c_smite.min_cr = 75;
    c_smite.min_pr = 0;
    c_smite.ignore_pr = true;
    c_smite.max_charm_slots = 6;
    c_smite.limit = 4;
    c_smite.character = CharacterStats {
        char_class: CharClass::Paladin,
        char_level: 85,
        base_str: 200,
        base_dex: 200,
        base_hell_res: -100,
        enemy_ele_res_penalty: -125,
        bo_base_bonus: 0,
        use_bo: false,
        ..Default::default()
    };
    c_smite.skills = SkillModel::Melee(MeleeSkillModel {
        action_ed: (0..=15).map(|b| 300 + b * 15).collect(),
        action_hits: vec![1],
        aura_ele_res: salv_tbl.clone(),
        ..Default::default()
    });

    let mut wep = mk_item("Phase Blade", "weapon", 0, 0, 0, 0, 0);
    wep.wclass = Some(WeaponClass::OneHandSwing);
    wep.wsm = -30;
    wep.stats.ias = 30;
    wep.stats.fr = 100;
    wep.stats.lr = 100;
    wep.stats.cr = 100;

    let mut shield = mk_item("Sacred Targe", "shield", 0, 0, 0, 0, 0);
    shield.stats.flat_phys_2x = Half::from_raw(92);
    shield.stats.fr = 100;
    shield.stats.lr = 100;
    shield.stats.cr = 100;

    let torch = CharmSpec {
        name: "Paladin Torch".into(),
        size: 2,
        skills: 3,
        fr: 10,
        lr: 10,
        cr: 10,
        pr: 10,
        unique_id: Some(400),
        ..Default::default()
    };
    let anni = CharmSpec {
        name: "Anni".into(),
        size: 1,
        all_skills: 1,
        fr: 10,
        lr: 10,
        cr: 10,
        pr: 10,
        unique_id: Some(381),
        ..Default::default()
    };
    let def_gc = CharmSpec {
        name: "Defensive Auras GC".into(),
        size: 3,
        aura_skills: 1,
        ..Default::default()
    };
    let res_sc = CharmSpec {
        name: "AllRes SC".into(),
        size: 1,
        fr: 5,
        lr: 5,
        cr: 5,
        pr: 5,
        ..Default::default()
    };

    let smite_items = vec![wep, shield];
    let smite_charms = vec![torch.clone(), anni.clone(), def_gc.clone(), res_sc.clone()];

    for mode in [
        SearchMode::Leveling,
        SearchMode::LevelingRes,
        SearchMode::MaxRes,
    ] {
        let mut cm = c_smite.clone();
        cm.mode = mode;
        let opt = optimize_builds_core(&smite_items, &smite_charms, &cm).expect("search ok");
        let bf = brute_force_top_scores(&smite_items, &smite_charms, &cm, mode);
        assert!(!opt.is_empty(), "mode {mode:?} should find builds");
        assert_eq!(opt.len(), bf.len().min(cm.limit), "mode {mode:?} len");
        for (o, &bf_sc) in opt.iter().zip(bf.iter()) {
            assert_eq!(
                score_of_result_core(o, &cm).expect("score ok"),
                bf_sc.without_locality_tuple(),
                "mode {mode:?} parity mismatch"
            );
        }
    }

    // 2. Caster Paladin dominance pruning must preserve +aura_skill_bonus when aura_ele_res is active.
    let mut c_caster = c_smite.clone();
    c_caster.mode = SearchMode::Power;
    c_caster.offense = OffenseProfile::Caster;
    c_caster.min_fr = 75;
    c_caster.min_lr = 75;
    c_caster.min_cr = 75;
    c_caster.max_charm_slots = 0;
    c_caster.skills = SkillModel::Caster(CasterSkillModel {
        spell_dmg: (0..=15).map(|b| 5000.0 + f64::from(b) * 500.0).collect(),
        aura_ele_res: salv_tbl,
        ..Default::default()
    });

    // Both amulets have identical non-aura stats except Def Amulet has +3 aura_skill_bonus
    // (which lifts Salvation from +60 to +82, needed to hit 75 res).
    let mut plain_ammy = mk_item("Plain Ammy", "amulet", 0, 0, 0, 0, 0);
    plain_ammy.stats.fr = 220;
    plain_ammy.stats.lr = 220;
    plain_ammy.stats.cr = 220;

    let mut def_ammy = mk_item("Def Ammy", "amulet", 0, 0, 0, 0, 0);
    def_ammy.stats.aura_skill_bonus = 3;
    def_ammy.stats.fr = 220;
    def_ammy.stats.lr = 220;
    def_ammy.stats.cr = 220;

    let caster_items = vec![plain_ammy, def_ammy];
    let opt_c = optimize_builds_core(&caster_items, &[], &c_caster).expect("caster search ok");
    let bf_c = brute_force_top_scores(&caster_items, &[], &c_caster, SearchMode::Power);
    assert_eq!(opt_c.len(), 1);
    assert_eq!(opt_c.len(), bf_c.len());
    assert!(opt_c[0].items.iter().any(|it| it.name == "Def Ammy"));
    assert_eq!(
        score_of_result_core(&opt_c[0], &c_caster).expect("score ok"),
        bf_c[0].without_locality_tuple()
    );
}

#[test]
fn test_speed_mode_prefers_200_fcr_then_frw_skips_sunder_and_matches_brute_force() {
    let mut c = BuildConstraints {
        mode: SearchMode::Speed,
        offense: OffenseProfile::Caster,
        min_fcr: 105,
        min_fhr: 60,
        min_fr: 75,
        min_lr: 75,
        min_cr: 75,
        min_pr: 0,
        ignore_pr: true,
        max_charm_slots: 5,
        limit: 5,
        character: CharacterStats {
            char_class: CharClass::Sorceress, // Sorceress
            char_level: 90,
            base_life: 900,
            base_mana: 400,
            base_str: 156,
            base_dex: 50,
            base_hell_res: -70,
            bo_base_bonus: 4,
            use_bo: true,
            ..CharacterStats::default()
        },
        ..BuildConstraints::default()
    };

    let items = vec![
        ItemSpec {
            name: "Wizspike".into(),
            slot: Slot::Weapon,
            stats: Stats {
                fcr: 50,
                fr: 75,
                lr: 75,
                cr: 75,
                pr: 75,
                ..Default::default()
            },
            ..Default::default()
        },
        ItemSpec {
            name: "Hoto".into(),
            slot: Slot::Weapon,
            stats: Stats {
                all_skills: 3,
                fcr: 40,
                fr: 40,
                lr: 40,
                cr: 40,
                pr: 40,
                ..Default::default()
            },
            ..Default::default()
        },
        ItemSpec {
            name: "Spirit Monarch".into(),
            slot: Slot::Shield,
            stats: Stats {
                all_skills: 2,
                fcr: 35,
                fhr: 55,
                lr: 35,
                cr: 35,
                pr: 35,
                ..Default::default()
            },
            ..Default::default()
        },
        ItemSpec {
            name: "Griffons".into(),
            slot: Slot::Helm,
            stats: Stats {
                all_skills: 1,
                fcr: 25,
                ..Default::default()
            },
            ..Default::default()
        },
        ItemSpec {
            name: "Shako".into(),
            slot: Slot::Helm,
            stats: Stats {
                all_skills: 2,
                life: 135,
                pdr_pct: 10,
                mf: 50,
                ..Default::default()
            },
            ..Default::default()
        },
        ItemSpec {
            name: "Vipermagi".into(),
            slot: Slot::Armor,
            stats: Stats {
                all_skills: 1,
                fcr: 30,
                fr: 35,
                lr: 35,
                cr: 35,
                pr: 35,
                ..Default::default()
            },
            ..Default::default()
        },
        ItemSpec {
            name: "Enigma".into(),
            slot: Slot::Armor,
            stats: Stats {
                all_skills: 2,
                frw: 45,
                pdr_pct: 8,
                ..Default::default()
            },
            ..Default::default()
        },
        ItemSpec {
            name: "Magefist".into(),
            slot: Slot::Gloves,
            stats: Stats {
                fcr: 20,
                ..Default::default()
            },
            ..Default::default()
        },
        ItemSpec {
            name: "Arachnid Mesh".into(),
            slot: Slot::Belt,
            stats: Stats {
                all_skills: 1,
                fcr: 20,
                belt_slots: 16,
                ..Default::default()
            },
            ..Default::default()
        },
        ItemSpec {
            name: "Caster Ammy".into(),
            slot: Slot::Amulet,
            stats: Stats {
                all_skills: 2,
                fcr: 10,
                fr: 20,
                lr: 20,
                cr: 20,
                ..Default::default()
            },
            ..Default::default()
        },
        ItemSpec {
            name: "Cats Eye".into(),
            slot: Slot::Amulet,
            stats: Stats {
                frw: 30,
                ..Default::default()
            },
            ..Default::default()
        },
        ItemSpec {
            name: "FCR Ring A".into(),
            slot: Slot::Ring,
            stats: Stats {
                fcr: 10,
                fr: 20,
                lr: 20,
                cr: 20,
                ..Default::default()
            },
            ..Default::default()
        },
        ItemSpec {
            name: "FCR Ring B".into(),
            slot: Slot::Ring,
            stats: Stats {
                fcr: 10,
                fr: 20,
                lr: 20,
                cr: 20,
                ..Default::default()
            },
            ..Default::default()
        },
        ItemSpec {
            name: "Aldurs Boots".into(),
            slot: Slot::Boots,
            stats: Stats {
                frw: 40,
                fr: 50,
                life: 50,
                ..Default::default()
            },
            ..Default::default()
        },
        ItemSpec {
            name: "War Travs".into(),
            slot: Slot::Boots,
            stats: Stats {
                frw: 25,
                mf: 50,
                ..Default::default()
            },
            ..Default::default()
        },
    ];
    let charms = vec![
        CharmSpec {
            name: "Cold Rupture".into(),
            size: 3,
            cr: -75,
            cold_sunder: true,
            ..Default::default()
        },
        CharmSpec {
            name: "FHR SC".into(),
            size: 1,
            fhr: 5,
            ..Default::default()
        },
        CharmSpec {
            name: "Inertia SC A".into(),
            size: 1,
            frw: 3,
            ..Default::default()
        },
        CharmSpec {
            name: "Inertia SC B".into(),
            size: 1,
            frw: 3,
            ..Default::default()
        },
        CharmSpec {
            name: "AllRes SC".into(),
            size: 1,
            fr: 5,
            lr: 5,
            cr: 5,
            pr: 5,
            ..Default::default()
        },
        CharmSpec {
            name: "Vita SC".into(),
            size: 1,
            life: 20,
            ..Default::default()
        },
    ];

    // 1. 200% FCR is reachable (Wizspike 50 + Spirit 35 + Griffons 25 + Vipermagi 30 + Magefist 20 + Arach 20 + Ammy 10 + 2x FCR Ring 20 = 210,
    //    or Cats Eye + Wizspike 50 + Spirit 35 + Griffons 25 + Viper 30 + Magefist 20 + Arach 20 + 2x Ring 20 = 200 FCR + 30 FRW!).
    let opt = optimize_builds_core(&items, &charms, &c).expect("search ok");
    let bf_scores = brute_force_top_scores(&items, &charms, &c, SearchMode::Speed);
    assert!(!opt.is_empty());
    assert_eq!(opt.len(), bf_scores.len().min(c.limit));
    for (o, &bf_sc) in opt.iter().zip(bf_scores.iter()) {
        assert_eq!(
            score_of_result_core(o, &c).expect("score ok"),
            bf_sc.without_locality_tuple()
        );
    }
    assert_eq!(opt[0].fcr_bp, 200);
    // Cats Eye (30) + Aldurs (40) + 2x Inertia SC (6) = 76 FRW!
    assert_eq!(opt[0].frw, 76);
    assert!(!opt[0].charms.iter().any(|ch| ch.cold_sunder));

    // 2. Without Wizspike/Griffons, gracefully falls back to 105% FCR and maximizes FRW (Enigma 45 + Cats Eye 30 + Aldurs 40 + 6 = 121 FRW).
    let items_105: Vec<ItemSpec> = items
        .into_iter()
        .filter(|it| it.name != "Wizspike" && it.name != "Griffons")
        .collect();
    c.min_fr = 20;
    c.min_lr = 20;
    c.min_cr = 20;
    let opt_105 = optimize_builds_core(&items_105, &charms, &c).expect("search 105 ok");
    let bf_105 = brute_force_top_scores(&items_105, &charms, &c, SearchMode::Speed);
    assert!(!opt_105.is_empty());
    assert_eq!(opt_105[0].fcr_bp, 105);
    assert_eq!(opt_105[0].frw, 121);
    assert_eq!(
        score_of_result_core(&opt_105[0], &c).expect("score ok"),
        bf_105[0].without_locality_tuple()
    );
}

#[test]
fn test_canonical_key_deduplicates_eth_and_base_variants_in_pruning_and_top_results() {
    // Two identical copies of The Oculus (eth equipped vs non-eth mule) and two Stealth
    // armors in different bases (Studded Leather vs Quilted Armor) must collapse to a
    // single build so Option #2 surfaces a genuinely different loadout (Skin of the Vipermagi).
    let mut occy_eth = mk_item(
        "The Oculus (Swirling Crystal) (eth)",
        "weapon",
        30,
        0,
        3,
        20,
        50,
    );
    occy_eth.canonical_name = "The Oculus".to_string();
    occy_eth.loc = "sork Equipped".to_string();

    let mut occy_plain = mk_item("The Oculus (Swirling Crystal)", "weapon", 30, 0, 3, 20, 50);
    occy_plain.canonical_name = "The Oculus".to_string();
    occy_plain.loc = "mule_unique Stash".to_string();

    let mut stealth_studded = mk_item("Stealth (Studded Leather)", "armor", 25, 25, 0, 0, 0);
    stealth_studded.canonical_name = "Stealth".to_string();
    stealth_studded.stats.frw = 25;
    stealth_studded.stats.defense = 55;
    stealth_studded.loc = "Stash Tab 1".to_string();

    let mut stealth_quilted = mk_item("Stealth (Quilted Armor)", "armor", 25, 25, 0, 0, 0);
    stealth_quilted.canonical_name = "Stealth".to_string();
    stealth_quilted.stats.frw = 25;
    stealth_quilted.stats.defense = 9;
    stealth_quilted.loc = "mule_leveling Stash".to_string();

    let mut viper = mk_item(
        "Skin of the Vipermagi (Serpentskin Armor)",
        "armor",
        30,
        0,
        1,
        30,
        0,
    );
    viper.canonical_name = "Skin of the Vipermagi".to_string();
    viper.stats.defense = 279;
    viper.loc = "Stash Tab 2".to_string();

    let c = BuildConstraints {
        mode: SearchMode::Speed,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        limit: 3,
        character: CharacterStats {
            base_hell_res: 0,
            ..Default::default()
        },
        ..Default::default()
    };

    let res = optimize_builds_core(
        &[
            occy_eth,
            occy_plain,
            stealth_studded,
            stealth_quilted,
            viper,
        ],
        &[],
        &c,
    )
    .expect("search ok");

    // Only 2 distinct canonical armor builds (Stealth + Vipermagi) + possibly empty armor if
    // not dominated; critically, no duplicate Oculus/Stealth variants.
    assert!(res.len() >= 2);
    assert_eq!(res[0].items[0].name, "The Oculus (Swirling Crystal) (eth)");
    assert_eq!(res[0].items[3].name, "Stealth (Studded Leather)");
    assert_eq!(
        res[1].items[3].name,
        "Skin of the Vipermagi (Serpentskin Armor)"
    );
    assert!(
        res.iter()
            .all(|r| r.items[0].name != "The Oculus (Swirling Crystal)"
                && r.items[3].name != "Stealth (Quilted Armor)"),
        "duplicate eth/base variants should not appear in Top-K"
    );

    // Fallback stripping of " (eth)" when canonical_name is unset also deduplicates.
    let mut ring_eth = mk_item("Rare Band (eth)", "ring", 10, 0, 0, 10, 0);
    ring_eth.loc = "sork Equipped".to_string();
    let mut ring_plain = mk_item("Rare Band", "ring", 10, 0, 0, 10, 0);
    ring_plain.loc = "mule Stash".to_string();
    assert_eq!(ring_eth.canonical_key(), ring_plain.canonical_key());
}

#[test]
fn test_no_ctc_teleport_excludes_items_with_ctc_teleport() {
    let mut oculus = mk_item("The Oculus (Swirling Crystal)", "weapon", 30, 0, 3, 20, 50);
    oculus.canonical_name = "The Oculus".to_string();
    oculus.ctc_teleport = true;

    let mut spirit_sword = mk_item("Spirit (Crystal Sword)", "weapon", 35, 55, 2, 0, 0);
    spirit_sword.canonical_name = "Spirit".to_string();

    let mut c = BuildConstraints {
        mode: SearchMode::Speed,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        limit: 3,
        character: CharacterStats {
            base_hell_res: 0,
            ..Default::default()
        },
        ..Default::default()
    };

    // With no_ctc_teleport = false, both weapons are eligible.
    let with_occy =
        optimize_builds_core(&[oculus.clone(), spirit_sword.clone()], &[], &c).expect("search ok");
    assert!(with_occy.iter().any(|r| r.items[0].name == oculus.name));

    // With no_ctc_teleport = true, Oculus is excluded and Spirit is selected.
    c.no_ctc_teleport = true;
    let without_occy = optimize_builds_core(&[oculus, spirit_sword], &[], &c).expect("search ok");
    assert_eq!(without_occy[0].items[0].name, "Spirit (Crystal Sword)");
    assert!(
        without_occy
            .iter()
            .all(|r| r.items[0].canonical_key() != "The Oculus")
    );
}

#[test]
fn test_no_life_tap_override_excludes_items_with_ctc_curse() {
    let mut saracens = mk_item("Saracen's Chance (Amulet)", "amulet", 0, 0, 0, 25, 0);
    saracens.canonical_name = "Saracen's Chance".to_string();
    saracens.ctc_overwrites_life_tap = true;

    let mut entropy = mk_item("Entropy Mark (Rare Amulet)", "amulet", 0, 0, 0, 16, 0);
    entropy.canonical_name = "Entropy Mark".to_string();

    let mut c = BuildConstraints {
        mode: SearchMode::Leveling,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        limit: 3,
        character: CharacterStats {
            base_hell_res: 0,
            ..Default::default()
        },
        ..Default::default()
    };

    // With no_life_tap_override = false, Saracen's Chance is eligible.
    let with_curse =
        optimize_builds_core(&[saracens.clone(), entropy.clone()], &[], &c).expect("search ok");
    assert!(
        with_curse
            .iter()
            .any(|r| r.items.iter().any(|i| i.name == saracens.name))
    );

    // With no_life_tap_override = true, Saracen's Chance is excluded and Entropy Mark is selected.
    c.no_life_tap_override = true;
    let without_curse = optimize_builds_core(&[saracens, entropy], &[], &c).expect("search ok");
    assert!(without_curse.iter().all(|r| {
        r.items
            .iter()
            .all(|i| i.canonical_key() != "Saracen's Chance")
    }));
    assert!(
        without_curse[0]
            .items
            .iter()
            .any(|i| i.name == "Entropy Mark (Rare Amulet)")
    );
}

#[test]
fn test_speed_mode_uses_effective_frw_and_matches_brute_force() {
    // 163% and 166% sheet FRW both map to exact D2R effective_frw = 78:
    // the higher-life loadout (163% FRW, +50 life) must win over 166% FRW (+0 life),
    // while 170% FRW (effective_frw = 79) must beat 163% FRW (effective_frw = 78).
    let mut w_163 = mk_item("HighLife Weapon", "weapon", 35, 0, 0, 0, 0);
    w_163.stats.frw = 163;
    w_163.stats.life = 50;
    let mut w_166 = mk_item("SheetFrw Weapon", "weapon", 35, 0, 0, 0, 0);
    w_166.stats.frw = 166;
    let mut w_170 = mk_item("HigherEfrw Weapon", "weapon", 35, 0, 0, 0, 0);
    w_170.stats.frw = 170;

    let c = BuildConstraints {
        mode: SearchMode::Speed,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 0,
        limit: 2,
        character: CharacterStats {
            base_life: 1000,
            base_hell_res: 0,
            use_bo: false,
            ..Default::default()
        },
        ..Default::default()
    };

    // Same effective_frw (78): higher life wins.
    let items_tie = vec![w_163.clone(), w_166.clone()];
    let opt_tie = optimize_builds_core(&items_tie, &[], &c).expect("search ok");
    let bf_tie = brute_force_top_scores(&items_tie, &[], &c, SearchMode::Speed);
    assert_eq!(opt_tie[0].items[0].name, "HighLife Weapon");
    assert_eq!(
        score_of_result_core(&opt_tie[0], &c).expect("score ok"),
        bf_tie[0].without_locality_tuple()
    );

    // Higher effective_frw (79 > 78): higher effective_frw wins.
    let items_higher = vec![w_163, w_166, w_170];
    let opt_higher = optimize_builds_core(&items_higher, &[], &c).expect("search ok");
    let bf_higher = brute_force_top_scores(&items_higher, &[], &c, SearchMode::Speed);
    assert_eq!(opt_higher[0].items[0].name, "HigherEfrw Weapon");
    assert_eq!(
        score_of_result_core(&opt_higher[0], &c).expect("score ok"),
        bf_higher[0].without_locality_tuple()
    );
}

#[test]
fn test_parallel_vs_sequential_parity_limits_and_ties() {
    let items = vec![
        ItemSpec {
            name: "Weapon A".into(),
            slot: Slot::Weapon,
            stats: Stats {
                all_skills: 1,
                ..Default::default()
            },
            ..Default::default()
        },
        ItemSpec {
            name: "Weapon B".into(),
            slot: Slot::Weapon,
            stats: Stats {
                all_skills: 1,
                ..Default::default()
            },
            ..Default::default()
        },
        ItemSpec {
            name: "Helm A".into(),
            slot: Slot::Helm,
            stats: Stats {
                life: 50,
                ..Default::default()
            },
            ..Default::default()
        },
        ItemSpec {
            name: "Helm B".into(),
            slot: Slot::Helm,
            stats: Stats {
                life: 50,
                ..Default::default()
            },
            ..Default::default()
        },
        ItemSpec {
            name: "Armor A".into(),
            slot: Slot::Armor,
            stats: Stats {
                fr: 30,
                ..Default::default()
            },
            ..Default::default()
        },
        ItemSpec {
            name: "Armor B".into(),
            slot: Slot::Armor,
            stats: Stats {
                fr: 30,
                ..Default::default()
            },
            ..Default::default()
        },
    ];
    let charms = vec![CharmSpec {
        name: "SC of Vita".into(),
        size: 1,
        life: 20,
        ..Default::default()
    }];

    for limit in [0, 1, 3, 8] {
        let c = BuildConstraints {
            mode: SearchMode::Power,
            offense: OffenseProfile::Caster,
            min_fcr: 0,
            min_fhr: 0,
            min_fr: -100,
            min_lr: -100,
            min_cr: -100,
            min_pr: -100,
            limit,
            ..Default::default()
        };
        let par = optimize_builds_core(&items, &charms, &c).expect("parallel ok");
        let seq = {
            let _guard = sequential_search_guard();
            optimize_builds_core(&items, &charms, &c).expect("sequential ok")
        };
        assert_eq!(par.len(), seq.len(), "length mismatch for limit={limit}");
        for (a, b) in par.iter().zip(seq.iter()) {
            assert_eq!(
                score_of_result_core(a, &c).unwrap(),
                score_of_result_core(b, &c).unwrap(),
                "score mismatch for limit={limit}"
            );
            let a_names: Vec<&str> = a.items.iter().map(|i| i.name.as_str()).collect();
            let b_names: Vec<&str> = b.items.iter().map(|i| i.name.as_str()).collect();
            assert_eq!(
                a_names, b_names,
                "tie-break order mismatch for limit={limit}"
            );
        }
    }
}

#[test]
fn test_mf_speed_brute_force_parity_and_target_sensitivity() {
    use crate::types::{CasterSkillModel, CharacterStats, SkillModel, TargetProfile};

    let mut shako = mk_item("Shako", "helm", 0, 0, 2, 0, 50);
    shako.stats.pdr_pct = 10;
    shako.stats.life = 130;
    let coven = mk_item("Coven", "helm", 20, 0, 1, 10, 33);
    let hoto = mk_item("Hoto", "weapon", 40, 0, 3, 35, 0);
    let branch = mk_item("Suicide Branch", "weapon", 50, 0, 1, 10, 0);
    let spirit = mk_item("Spirit ST", "shield", 35, 55, 2, 70, 0);
    let enigma = mk_item("Enigma", "armor", 0, 0, 2, 0, 88);
    let trang = mk_item("Trang Claws", "gloves", 20, 0, 0, 10, 0);
    let chancies = mk_item("Chance Guards", "gloves", 0, 0, 0, 0, 35);
    let fcr_belt = mk_item("FCR Belt", "belt", 10, 0, 0, 10, 0);
    let fcr_ring = mk_item("FCR Ring", "ring", 10, 0, 0, 10, 0);
    let amu_fcr = mk_item("FCR Amu", "amulet", 10, 0, 1, 15, 15);

    let items = vec![
        shako, coven, hoto, branch, spirit, enigma, trang, chancies, fcr_belt, fcr_ring, amu_fcr,
    ];

    let skiller = CharmSpec {
        name: "Combat GC".into(),
        size: 3,
        action_skills: 1,
        ..Default::default()
    };
    let mf_sc1 = CharmSpec {
        name: "7MF SC 1".into(),
        size: 1,
        mf: 7,
        ..Default::default()
    };
    let mf_sc2 = CharmSpec {
        name: "7MF SC 2".into(),
        size: 1,
        mf: 7,
        ..Default::default()
    };
    let charms = vec![skiller, mf_sc1, mf_sc2];

    let spell_dmg: Vec<f64> = (0..=20).map(|b| 8000.0 + f64::from(b) * 1200.0).collect();

    for target_type in [TargetType::Trash, TargetType::Champion, TargetType::Boss] {
        let c = BuildConstraints {
            mode: SearchMode::MfSpeed,
            offense: OffenseProfile::Caster,
            character: CharacterStats {
                char_class: CharClass::Paladin,
                char_level: 88,
                base_str: 150,
                base_dex: 150,
                base_life: 1000,
                base_mana: 300,
                base_hell_res: -70,
                ..Default::default()
            },
            target: TargetProfile {
                target_type,
                ..Default::default()
            },
            skills: SkillModel::Caster(CasterSkillModel {
                spell_dmg: spell_dmg.clone(),
                ..Default::default()
            }),
            min_fcr: 125,
            min_fhr: 48,
            min_fr: 75,
            min_lr: 75,
            min_cr: 75,
            min_pr: 0,
            max_charm_slots: 4,
            limit: 3,
            ..Default::default()
        };

        let opt = optimize_builds_core(&items, &charms, &c).expect("mf-speed search ok");
        let bf = brute_force_top_scores(&items, &charms, &c, SearchMode::MfSpeed);
        assert!(!opt.is_empty(), "target {target_type:?} should find builds");
        assert_eq!(opt.len(), bf.len().min(c.limit));
        for (o, &bf_sc) in opt.iter().zip(bf.iter()) {
            assert_eq!(
                score_of_result_core(o, &c).unwrap(),
                bf_sc.without_locality_tuple(),
                "mf-speed parity mismatch for target {target_type:?}"
            );
        }
        // Under MfSpeed, Hoto (+3 skills) should beat Suicide Branch (+1 skill) across targets.
        let names: Vec<&str> = opt[0].items.iter().map(|i| i.name.as_str()).collect();
        assert!(
            names.contains(&"Hoto"),
            "target {target_type:?}: expected Hoto in #1 mf-speed loadout, got {names:?}"
        );
    }
}

#[test]
fn test_mf_speed_melee_and_smite_dominance_respec_and_charms_parity() {
    use crate::dps::WeaponClass;
    use crate::types::{CharacterStats, Half, MeleeSkillModel, SkillModel};

    // 1. Zeal/Melee MfSpeed (with respec): tests weapon_anim_key (WSM), fold_wep_phys (base dmg),
    //    respec_req_eq_flags (higher req_str -> higher Str -> higher ED), and pure-DPS vs MF charms.
    let mut fast_wep = mk_item("Fast Blade", "weapon", 0, 0, 0, 0, 0);
    fast_wep.wsm = -30;
    fast_wep.wclass = Some(WeaponClass::OneHandSwing);
    fast_wep.wep_phys_2x = Half::from_whole(120);
    fast_wep.wep_str_pct = 100;
    fast_wep.can_zeal = true;

    let mut slow_heavy_wep = mk_item("Heavy Hammer", "weapon", 0, 0, 0, 0, 0);
    slow_heavy_wep.wsm = 20;
    slow_heavy_wep.wclass = Some(WeaponClass::OneHandSwing);
    slow_heavy_wep.wep_phys_2x = Half::from_whole(220);
    slow_heavy_wep.wep_str_pct = 100;
    slow_heavy_wep.can_zeal = true;
    slow_heavy_wep.req_str = 160;

    let mut mf_armor = mk_item("MF Armor", "armor", 0, 0, 0, 20, 90);
    mf_armor.req_str = 80;
    let mut heavy_armor = mk_item("Heavy Armor", "armor", 0, 0, 0, 20, 90);
    heavy_armor.req_str = 180;

    let items_melee = vec![fast_wep, slow_heavy_wep, mf_armor, heavy_armor];
    let pure_dmg_sc = CharmSpec {
        name: "Fine SC".into(),
        size: 1,
        ar: 20,
        flat_phys_2x: Half::from_whole(6),
        ..Default::default()
    };
    let mf_sc = CharmSpec {
        name: "7MF SC".into(),
        size: 1,
        mf: 7,
        ..Default::default()
    };
    let charms_melee = vec![pure_dmg_sc.clone(), pure_dmg_sc, mf_sc.clone(), mf_sc];

    let c_melee = BuildConstraints {
        mode: SearchMode::MfSpeed,
        offense: OffenseProfile::Zeal,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 85,
            base_str: 100,
            base_dex: 100,
            base_life: 900,
            base_hell_res: 0,
            respec_stat_budget: 200,
            zero_vit_life: 500,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_ed: (0..=15).map(|b| 100 + b * 12).collect(),
            action_hits: vec![5; 16],
            action_ar_pct: (0..=15).map(|b| 100 + b * 10).collect(),
            has_aura: true,
            aura_ed: (0..=15).map(|b| 200 + b * 17).collect(),
            aura_ias: vec![35; 16],
            aura_ar_pct: vec![100; 16],
            ..Default::default()
        }),
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        max_charm_slots: 2,
        limit: 3,
        ..Default::default()
    };

    let opt_m = optimize_builds_core(&items_melee, &charms_melee, &c_melee).expect("melee ok");
    let bf_m = brute_force_top_scores(&items_melee, &charms_melee, &c_melee, SearchMode::MfSpeed);
    assert!(!opt_m.is_empty());
    assert_eq!(opt_m.len(), bf_m.len().min(c_melee.limit));
    for (o, &bf_sc) in opt_m.iter().zip(bf_m.iter()) {
        assert_eq!(
            score_of_result_core(o, &c_melee).unwrap(),
            bf_sc.without_locality_tuple(),
            "melee respec mf-speed parity mismatch"
        );
    }

    // 2. Smite MfSpeed: tests def_skill (Holy Shield flat Smite damage) preservation when min_block == 0.
    let mut hs_scepter = mk_item("HS Scepter", "weapon", 0, 0, 0, 0, 0);
    hs_scepter.wsm = -10;
    hs_scepter.stats.def_skill = 3;
    let mut plain_scepter = mk_item("Plain Scepter", "weapon", 0, 0, 0, 0, 0);
    plain_scepter.wsm = -10;
    let mut shield = mk_item("Sacred Targe", "shield", 0, 0, 0, 45, 0);
    shield.stats.flat_phys_2x = Half::from_raw(92);

    let items_smite = vec![hs_scepter, plain_scepter, shield];
    let c_smite = BuildConstraints {
        mode: SearchMode::MfSpeed,
        offense: OffenseProfile::Smite,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 85,
            base_str: 120,
            base_dex: 120,
            base_life: 1000,
            base_hell_res: 0,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_ed: (0..=15).map(|b| 150 + b * 15).collect(),
            holy_shield_base_lvl: 10,
            ..Default::default()
        }),
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        min_block: 0,
        max_charm_slots: 0,
        limit: 2,
        ..Default::default()
    };

    let opt_s = optimize_builds_core(&items_smite, &[], &c_smite).expect("smite ok");
    let bf_s = brute_force_top_scores(&items_smite, &[], &c_smite, SearchMode::MfSpeed);
    assert!(!opt_s.is_empty());
    assert_eq!(
        score_of_result_core(&opt_s[0], &c_smite).unwrap(),
        bf_s[0].without_locality_tuple(),
        "smite def_skill mf-speed parity mismatch"
    );
    assert!(
        opt_s[0].items.iter().any(|it| it.name == "HS Scepter"),
        "expected HS Scepter (+def_skill) to win Smite MfSpeed"
    );
}

#[test]
fn test_uber_lifetap_ctc_not_pruned_and_matches_brute_force() {
    let mut grief = ItemSpec::empty(Slot::Weapon);
    grief.name = "Grief".to_string();
    grief.is_empty = false;
    grief.wsm = -30;
    grief.wclass = Some(WeaponClass::OneHandSwing);
    grief.stats = Stats {
        ias: 35,
        flat_phys_2x: Half::from_whole(389),
        ..Default::default()
    };

    let mut spirit = ItemSpec::empty(Slot::Shield);
    spirit.name = "Spirit".to_string();
    spirit.is_empty = false;
    spirit.stats = Stats {
        all_skills: 2,
        flat_phys_2x: Half::from_whole(46),
        fr: 45,
        lr: 80,
        cr: 80,
        pr: 80,
        ..Default::default()
    };

    let mut exile = ItemSpec::empty(Slot::Shield);
    exile.name = "Exile".to_string();
    exile.is_empty = false;
    exile.stats = Stats {
        aura_skill_bonus: 2,
        flat_phys_2x: Half::from_whole(46),
        ctc_lifetap_pct: 15,
        fr: 45,
        lr: 45,
        cr: 45,
        pr: 45,
        ..Default::default()
    };

    let mut plain_gloves = ItemSpec::empty(Slot::Gloves);
    plain_gloves.name = "Plain Gloves".to_string();
    plain_gloves.is_empty = false;
    plain_gloves.stats = Stats {
        life: 40,
        str_bonus: 10,
        ..Default::default()
    };

    let mut draculs = ItemSpec::empty(Slot::Gloves);
    draculs.name = "Dracul's Grasp".to_string();
    draculs.is_empty = false;
    draculs.stats = Stats {
        str_bonus: 10,
        ow: 25,
        ctc_lifetap_pct: 5,
        ..Default::default()
    };

    let mut gface = ItemSpec::empty(Slot::Helm);
    gface.name = "GFace".to_string();
    gface.is_empty = false;
    gface.stats = Stats {
        cb: 35,
        ias: 15,
        cbf: 1,
        ..Default::default()
    };

    let items = vec![grief, spirit, exile, plain_gloves, draculs, gface];
    let c = BuildConstraints {
        mode: SearchMode::Leveling,
        offense: OffenseProfile::Smite,
        no_life_tap_override: true,
        min_ll: 0,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 89,
            base_str: 103,
            base_dex: 150,
            base_life: 1200,
            base_hell_res: 75,
            use_bo: false,
            ..Default::default()
        },
        target: TargetProfile {
            targets: 1,
            target_type: TargetType::Boss,
            target_hp: 1_500_000,
            target_phys_res: 20,
            target_light_res: 110,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_hits: vec![1],
            action_ed: (0..=10).map(|b| 15 + b * 15).collect(),
            aura_ed: (0..=10).map(|b| 50 + b * 17).collect(),
            aura_ias: (0..=10).map(|b| 14 + b * 3).collect(),
            holy_shield_base_lvl: 10,
            ..Default::default()
        }),
        min_fcr: 0,
        min_fhr: 0,
        min_fr: -100,
        min_lr: -100,
        min_cr: -100,
        min_pr: -100,
        min_block: 0,
        max_charm_slots: 0,
        limit: 2,
        ..Default::default()
    };

    // 1. Without Dracul's, Exile (15% CtC Life Tap) must beat Spirit (+2 All Skills) on Uber
    // Life Tap uptime and match brute force.
    let items_no_drac: Vec<ItemSpec> = items
        .iter()
        .filter(|it| it.name != "Dracul's Grasp")
        .cloned()
        .collect();
    let opt = optimize_builds_core(&items_no_drac, &[], &c).expect("uber lifetap opt ok");
    let bf = brute_force_top_scores(&items_no_drac, &[], &c, SearchMode::Leveling);
    assert!(!opt.is_empty());
    assert_eq!(
        score_of_result_core(&opt[0], &c).unwrap(),
        bf[0].without_locality_tuple(),
        "uber lifetap B&B vs brute-force parity mismatch"
    );
    assert!(
        opt[0].items.iter().any(|it| it.name == "Exile"),
        "expected Exile (15% CtC Life Tap) to beat Spirit under Uber Life Tap penalty"
    );

    // Without Exile in the pool, Dracul's (5% CtC Life Tap) must not be pruned by Plain Gloves
    // (which has +40 Life) and must win on Uber Life Tap uptime.
    let items_no_exile: Vec<ItemSpec> = items.into_iter().filter(|it| it.name != "Exile").collect();
    let opt_drac = optimize_builds_core(&items_no_exile, &[], &c).expect("draculs opt ok");
    let bf_drac = brute_force_top_scores(&items_no_exile, &[], &c, SearchMode::Leveling);
    assert_eq!(
        score_of_result_core(&opt_drac[0], &c).unwrap(),
        bf_drac[0].without_locality_tuple(),
        "draculs B&B vs brute-force parity mismatch"
    );
    assert!(
        opt_drac[0]
            .items
            .iter()
            .any(|it| it.name == "Dracul's Grasp"),
        "expected Dracul's Grasp to beat Plain Gloves under Uber Life Tap penalty"
    );
}

#[test]
fn test_uber_lifetap_min_ctc_constraint_and_bf_parity() {
    let mut grief = ItemSpec::empty(Slot::Weapon);
    grief.name = "Grief PB".to_string();
    grief.is_empty = false;
    grief.wclass = Some(WeaponClass::OneHandSwing);
    grief.wsm = -30;
    grief.stats = Stats {
        ias: 35,
        flat_phys_2x: Half::from_whole(389),
        ..Default::default()
    };

    let mut spirit = ItemSpec::empty(Slot::Shield);
    spirit.name = "Spirit".to_string();
    spirit.is_empty = false;
    spirit.stats = Stats {
        all_skills: 2,
        flat_phys_2x: Half::from_whole(46),
        life: 80,
        fr: 45,
        lr: 80,
        cr: 80,
        pr: 80,
        ..Default::default()
    };

    let mut exile = ItemSpec::empty(Slot::Shield);
    exile.name = "Exile".to_string();
    exile.is_empty = false;
    exile.stats = Stats {
        aura_skill_bonus: 2,
        flat_phys_2x: Half::from_whole(46),
        ctc_lifetap_pct: 15,
        fr: 45,
        lr: 45,
        cr: 45,
        pr: 45,
        ..Default::default()
    };

    let mut plain_gloves = ItemSpec::empty(Slot::Gloves);
    plain_gloves.name = "Plain Gloves".to_string();
    plain_gloves.is_empty = false;
    plain_gloves.stats = Stats {
        life: 100,
        str_bonus: 15,
        ..Default::default()
    };

    let mut draculs = ItemSpec::empty(Slot::Gloves);
    draculs.name = "Dracul's Grasp".to_string();
    draculs.is_empty = false;
    draculs.stats = Stats {
        str_bonus: 10,
        ow: 25,
        ctc_lifetap_pct: 5,
        ..Default::default()
    };

    let items = vec![
        grief.clone(),
        spirit.clone(),
        exile.clone(),
        plain_gloves.clone(),
        draculs.clone(),
    ];
    let base_c = BuildConstraints {
        mode: SearchMode::Power,
        offense: OffenseProfile::Smite,
        no_life_tap_override: false,
        min_ll: 0,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 89,
            base_str: 103,
            base_dex: 150,
            base_life: 1200,
            base_hell_res: 75,
            use_bo: false,
            ..Default::default()
        },
        min_fcr: 0,
        min_fhr: 0,
        min_fr: -100,
        min_lr: -100,
        min_cr: -100,
        min_pr: -100,
        min_block: 0,
        max_charm_slots: 0,
        limit: 3,
        ..Default::default()
    };

    // 1. min_lifetap_ctc = 5 selects Dracul's or Exile (and preserves ctc_lifetap_pct even in
    // Power mode where strip_irrelevant normally zeroes it), matching brute-force parity.
    let c5 = BuildConstraints {
        min_lifetap_ctc: 5,
        ..base_c.clone()
    };
    let opt5 = optimize_builds_core(&items, &[], &c5).expect("min_lifetap_ctc=5 opt ok");
    let bf5 = brute_force_top_scores(&items, &[], &c5, SearchMode::Power);
    assert!(!opt5.is_empty());
    assert_eq!(
        score_of_result_core(&opt5[0], &c5).unwrap(),
        bf5[0].without_locality_tuple(),
        "min_lifetap_ctc=5 B&B vs brute-force parity mismatch"
    );
    assert!(
        opt5[0]
            .items
            .iter()
            .any(|it| it.name == "Dracul's Grasp" || it.name == "Exile"),
        "expected Dracul's or Exile with min_lifetap_ctc=5"
    );

    // Without Dracul's or Exile (wand-only gear), min_lifetap_ctc = 5 yields no feasible build.
    let wand_only = vec![grief, spirit, plain_gloves];
    let opt_wand = optimize_builds_core(&wand_only, &[], &c5).expect("wand-only opt ok");
    assert!(
        opt_wand.is_empty(),
        "expected wand-only gear to be excluded when min_lifetap_ctc=5"
    );

    // 2. min_lifetap_ctc = 15 requires Exile (Dracul's alone at 5% is insufficient) and matches BF.
    let c15 = BuildConstraints {
        min_lifetap_ctc: 15,
        ..base_c.clone()
    };
    let opt15 = optimize_builds_core(&items, &[], &c15).expect("min_lifetap_ctc=15 opt ok");
    let bf15 = brute_force_top_scores(&items, &[], &c15, SearchMode::Power);
    assert!(!opt15.is_empty());
    assert_eq!(
        score_of_result_core(&opt15[0], &c15).unwrap(),
        bf15[0].without_locality_tuple(),
        "min_lifetap_ctc=15 B&B vs brute-force parity mismatch"
    );
    assert!(
        opt15[0].items.iter().any(|it| it.name == "Exile"),
        "expected Exile to be required when min_lifetap_ctc=15"
    );

    // 3. Out-of-range min_lifetap_ctc fails validation cleanly.
    let c_bad = BuildConstraints {
        min_lifetap_ctc: 101,
        ..base_c
    };
    assert!(optimize_builds_core(&items, &[], &c_bad).is_err());
}

#[test]
fn test_lk_brute_force_parity_and_charm_tradeoffs() {
    let mut armor_pdr = ItemSpec {
        name: "Shaft".to_string(),
        stats: Stats {
            pdr_pct: 30,
            life: 60,
            defense: 600,
            ..Default::default()
        },
        ..ItemSpec::empty(Slot::Armor)
    };
    armor_pdr.is_empty = false;
    let mut armor_fhr = ItemSpec {
        name: "FhrArmor".to_string(),
        stats: Stats {
            fhr: 60,
            defense: 200,
            ..Default::default()
        },
        ..ItemSpec::empty(Slot::Armor)
    };
    armor_fhr.is_empty = false;
    let mut armor_blizz = ItemSpec {
        name: "BlizzArmor".to_string(),
        stats: Stats {
            blizz_skills: 5,
            cold_dmg_pct: 30,
            defense: 200,
            ..Default::default()
        },
        ..ItemSpec::empty(Slot::Armor)
    };
    armor_blizz.is_empty = false;

    let mut helm_dr = ItemSpec {
        name: "DrHelm".to_string(),
        stats: Stats {
            dr_flat: 14,
            life: 40,
            ..Default::default()
        },
        ..ItemSpec::empty(Slot::Helm)
    };
    helm_dr.is_empty = false;
    let mut helm_sk = ItemSpec {
        name: "SkHelm".to_string(),
        stats: Stats {
            all_skills: 2,
            fhr: 20,
            ..Default::default()
        },
        ..ItemSpec::empty(Slot::Helm)
    };
    helm_sk.is_empty = false;

    let items = vec![armor_pdr, armor_fhr, armor_blizz, helm_dr, helm_sk];
    let charms = vec![
        CharmSpec {
            name: "LifeSC".to_string(),
            size: 1,
            life: 20,
            ..Default::default()
        },
        CharmSpec {
            name: "LifeSC2".to_string(),
            size: 1,
            life: 20,
            ..Default::default()
        },
        CharmSpec {
            name: "FhrSC".to_string(),
            size: 1,
            fhr: 5,
            ..Default::default()
        },
        CharmSpec {
            name: "ResSC".to_string(),
            size: 1,
            fr: 11,
            lr: 11,
            cr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "AllSkGC".to_string(),
            size: 3,
            all_skills: 1,
            unique_id: Some(100),
            ..Default::default()
        },
        CharmSpec {
            name: "VitLC".to_string(),
            size: 2,
            vit: 15,
            ..Default::default()
        },
    ];

    let c = BuildConstraints {
        mode: SearchMode::Lk,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 10,
        min_lr: 10,
        min_cr: 10,
        min_pr: 0,
        ignore_pr: true,
        max_charm_slots: 4,
        limit: 3,
        character: CharacterStats {
            char_class: CharClass::Sorceress,
            char_level: 90,
            base_life: 1000,
            base_mana: 400,
            base_hell_res: 0,
            use_bo: true,
            bo_base_bonus: 5,
            ..CharacterStats::default()
        },
        ..Default::default()
    };

    let opt = optimize_builds_core(&items, &charms, &c).expect("lk ok");
    let bf = brute_force_top_scores(&items, &charms, &c, SearchMode::Lk);
    assert!(!opt.is_empty());
    assert_eq!(opt.len(), bf.len().min(3));
    for (i, r) in opt.iter().enumerate() {
        let sc = score_of_result_core(r, &c).unwrap();
        assert_eq!(
            sc,
            bf[i].without_locality_tuple(),
            "LK parity mismatch at rank {i}"
        );
    }
    assert!(opt[0].items.iter().any(|it| it.name == "Shaft"));
    assert!(opt[0].items.iter().all(|it| it.name != "BlizzArmor"));
}

#[test]
fn test_lk_base_pdr_holy_shield_heterogeneous_ar_and_tiebreakers() {
    // 1. base_pdr_pct > 0 (e.g. Fade prebuff) brute-force parity.
    let mut armor_a = ItemSpec {
        name: "ArmorLife".to_string(),
        stats: Stats {
            life: 80,
            defense: 400,
            ..Default::default()
        },
        ..ItemSpec::empty(Slot::Armor)
    };
    armor_a.is_empty = false;
    let mut armor_b = ItemSpec {
        name: "ArmorPdr".to_string(),
        stats: Stats {
            pdr_pct: 20,
            defense: 300,
            ..Default::default()
        },
        ..ItemSpec::empty(Slot::Armor)
    };
    armor_b.is_empty = false;
    let charms_fade = vec![
        CharmSpec {
            name: "LifeSC".to_string(),
            size: 1,
            life: 20,
            ..Default::default()
        },
        CharmSpec {
            name: "VitLC".to_string(),
            size: 2,
            vit: 12,
            ..Default::default()
        },
        CharmSpec {
            name: "DexSC".to_string(),
            size: 1,
            dex_bonus: 3,
            ..Default::default()
        },
        CharmSpec {
            name: "FhrSC".to_string(),
            size: 1,
            fhr: 5,
            ..Default::default()
        },
    ];
    let c_fade = BuildConstraints {
        mode: SearchMode::Lk,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        ignore_pr: true,
        max_charm_slots: 3,
        limit: 2,
        character: CharacterStats {
            char_class: CharClass::Sorceress,
            char_level: 90,
            base_life: 1000,
            base_mana: 400,
            base_pdr_pct: 15,
            base_hell_res: 0,
            use_bo: true,
            bo_base_bonus: 5,
            ..CharacterStats::default()
        },
        ..Default::default()
    };
    let fade_items = vec![armor_a, armor_b];
    let opt_fade = optimize_builds_core(&fade_items, &charms_fade, &c_fade).expect("fade");
    let bf_fade = brute_force_top_scores(&fade_items, &charms_fade, &c_fade, SearchMode::Lk);
    assert_eq!(
        score_of_result_core(&opt_fade[0], &c_fade).unwrap(),
        bf_fade[0].without_locality_tuple()
    );

    // 2. Paladin Holy Shield discrete block jump + heterogeneous heavy monster ARs parity.
    let mut shield = ItemSpec {
        name: "PalShield".to_string(),
        stats: Stats {
            block_pct: 40,
            defense: 200,
            ..Default::default()
        },
        ..ItemSpec::empty(Slot::Shield)
    };
    shield.is_empty = false;
    let mut wep_a = ItemSpec {
        name: "PlainWep".to_string(),
        stats: Stats {
            life: 20,
            ..Default::default()
        },
        ..ItemSpec::empty(Slot::Weapon)
    };
    wep_a.is_empty = false;
    let mut wep_b = ItemSpec {
        name: "SkWep".to_string(),
        stats: Stats {
            all_skills: 1,
            ..Default::default()
        },
        ..ItemSpec::empty(Slot::Weapon)
    };
    wep_b.is_empty = false;
    let pal_charms = vec![
        CharmSpec {
            name: "CombatGC".to_string(),
            size: 3,
            action_skills: 1,
            ..Default::default()
        },
        CharmSpec {
            name: "LifeSC".to_string(),
            size: 1,
            life: 20,
            ..Default::default()
        },
        CharmSpec {
            name: "DexSC".to_string(),
            size: 1,
            dex_bonus: 4,
            ..Default::default()
        },
    ];
    let c_pal = BuildConstraints {
        mode: SearchMode::Lk,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        ignore_pr: true,
        max_charm_slots: 3,
        limit: 2,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 90,
            base_life: 1000,
            base_dex: 80,
            base_mana: 300,
            base_hell_res: 0,
            use_bo: true,
            bo_base_bonus: 5,
            ..CharacterStats::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            holy_shield_base_lvl: 1,
            ..Default::default()
        }),
        lk_profile: Some(crate::types::LkSurvivalProfile {
            monsters: vec![
                crate::types::LkMonsterStats {
                    name: "LowAr".to_string(),
                    min_dmg: 60,
                    max_dmg: 120,
                    ar: 200,
                    mlvl: 83,
                    is_heavy: true,
                },
                crate::types::LkMonsterStats {
                    name: "HighAr".to_string(),
                    min_dmg: 60,
                    max_dmg: 120,
                    ar: 8000,
                    mlvl: 83,
                    is_heavy: true,
                },
            ],
            fanat_es_dmg_mult_pct: 370,
            might_amp_dmg_mult_pct: 200,
            might_amp_res_penalty: 100,
        }),
        ..Default::default()
    };
    let pal_items = vec![shield, wep_a, wep_b];
    let opt_pal = optimize_builds_core(&pal_items, &pal_charms, &c_pal).expect("pal lk");
    let bf_pal = brute_force_top_scores(&pal_items, &pal_charms, &c_pal, SearchMode::Lk);
    for (i, r) in opt_pal.iter().enumerate() {
        assert_eq!(
            score_of_result_core(r, &c_pal).unwrap(),
            bf_pal[i].without_locality_tuple(),
            "paladin LK HS/heterogeneous-AR parity mismatch at rank {i}"
        );
    }

    // 3. Tiebreakers: BO-scaled mana beats raw ene, and overcapped PR does not outrank FRW.
    let mut tie_armor = ItemSpec {
        name: "TieArmor".to_string(),
        stats: Stats {
            pr: 75,
            ..Default::default()
        },
        ..ItemSpec::empty(Slot::Armor)
    };
    tie_armor.is_empty = false;
    let tie_charms = [
        CharmSpec {
            name: "ManaSC".to_string(),
            size: 1,
            mana: 15,
            ..Default::default()
        },
        CharmSpec {
            name: "EneSC".to_string(),
            size: 1,
            ene: 10, // 20 flat mana (not BO'd) < 15 * 1.56 = 23 BO mana
            ..Default::default()
        },
        CharmSpec {
            name: "PrSC".to_string(),
            size: 1,
            pr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "FrwSC".to_string(),
            size: 1,
            frw: 3,
            ..Default::default()
        },
    ];
    let c_tie = BuildConstraints {
        mode: SearchMode::Lk,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        ignore_pr: false,
        max_charm_slots: 2,
        limit: 1,
        character: CharacterStats {
            char_class: CharClass::Sorceress,
            char_level: 90,
            base_life: 2000,
            base_mana: 400,
            base_hell_res: 0,
            use_bo: true,
            bo_base_bonus: 8, // +56% BO -> 15 * 1.56 = 23.4 > 20
            ..CharacterStats::default()
        },
        ..Default::default()
    };
    // 3a. BO-scaled mana beats raw ene (15 * 1.56 = 23.4 > 20).
    let mut c_tie_mana = c_tie.clone();
    c_tie_mana.max_charm_slots = 1;
    let opt_mana = optimize_builds_core(&[tie_armor.clone()], &tie_charms[..2], &c_tie_mana)
        .expect("tie mana");
    assert_eq!(opt_mana[0].charms[0].name, "ManaSC");

    // 3b. Overcapped PR does not outrank FRW.
    let mut c_tie_frw = c_tie;
    c_tie_frw.max_charm_slots = 1;
    let opt_frw =
        optimize_builds_core(&[tie_armor], &tie_charms[2..], &c_tie_frw).expect("tie frw");
    assert_eq!(opt_frw[0].charms[0].name, "FrwSC");
}

#[test]
fn test_uber_death_cost_with_charms_and_defiance_matches_brute_force() {
    let mut grief = ItemSpec::empty(Slot::Weapon);
    grief.name = "Grief PB".to_string();
    grief.is_empty = false;
    grief.wclass = Some(WeaponClass::OneHandSwing);
    grief.wsm = -30;
    grief.stats = Stats {
        ias: 35,
        flat_phys_2x: Half::from_whole(389),
        ..Default::default()
    };

    let mut kingslayer = ItemSpec::empty(Slot::Weapon);
    kingslayer.name = "Kingslayer PB".to_string();
    kingslayer.is_empty = false;
    kingslayer.wclass = Some(WeaponClass::OneHandSwing);
    kingslayer.wsm = -30;
    kingslayer.stats = Stats {
        ias: 30,
        cb: 33,
        ow: 50,
        ..Default::default()
    };

    let mut spirit = ItemSpec::empty(Slot::Shield);
    spirit.name = "Spirit".to_string();
    spirit.is_empty = false;
    spirit.stats = Stats {
        all_skills: 2,
        flat_phys_2x: Half::from_whole(46),
        life: 60,
        defense: 170,
        block_pct: 55,
        fr: 45,
        lr: 80,
        cr: 80,
        pr: 80,
        ..Default::default()
    };

    let mut exile = ItemSpec::empty(Slot::Shield);
    exile.name = "Exile".to_string();
    exile.is_empty = false;
    exile.stats = Stats {
        aura_skill_bonus: 2,
        flat_phys_2x: Half::from_whole(46),
        ctc_lifetap_pct: 15,
        defense: 1100,
        block_pct: 60,
        item_defiance_lvl: 15,
        fr: 45,
        lr: 45,
        cr: 45,
        pr: 45,
        ..Default::default()
    };

    let mut phoenix = ItemSpec::empty(Slot::Shield);
    phoenix.name = "Phoenix".to_string();
    phoenix.is_empty = false;
    phoenix.stats = Stats {
        off_ed: 380,
        flat_phys_2x: Half::from_whole(46),
        defense: 400,
        block_pct: 55,
        max_fr: 10,
        max_lr: 5,
        fr: 45,
        lr: 45,
        cr: 45,
        pr: 45,
        ..Default::default()
    };

    let mut draculs = ItemSpec::empty(Slot::Gloves);
    draculs.name = "Dracul's Grasp".to_string();
    draculs.is_empty = false;
    draculs.stats = Stats {
        str_bonus: 15,
        ow: 25,
        ctc_lifetap_pct: 5,
        defense: 140,
        ..Default::default()
    };

    let mut loh = ItemSpec::empty(Slot::Gloves);
    loh.name = "Laying of Hands".to_string();
    loh.is_empty = false;
    loh.stats = Stats {
        ias: 20,
        fr: 50,
        defense: 85,
        ..Default::default()
    };

    let mut gface = ItemSpec::empty(Slot::Helm);
    gface.name = "GFace".to_string();
    gface.is_empty = false;
    gface.stats = Stats {
        cb: 35,
        ias: 15,
        cbf: 1,
        defense: 217,
        ..Default::default()
    };

    let items = vec![
        grief, kingslayer, spirit, exile, phoenix, draculs, loh, gface,
    ];
    let charms = vec![
        CharmSpec {
            name: "LifeSC1".into(),
            size: 1,
            life: 20,
            ..Default::default()
        },
        CharmSpec {
            name: "LifeSC2".into(),
            size: 1,
            life: 20,
            ..Default::default()
        },
        CharmSpec {
            name: "PCombGC".into(),
            size: 3,
            action_skills: 1,
            ..Default::default()
        },
        CharmSpec {
            name: "LrSC1".into(),
            size: 1,
            lr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "CrSC1".into(),
            size: 1,
            cr: 11,
            ..Default::default()
        },
        CharmSpec {
            name: "DexSC1".into(),
            size: 1,
            dex_bonus: 2,
            ..Default::default()
        },
    ];

    for mode in [SearchMode::Leveling, SearchMode::LevelingRes] {
        let c = BuildConstraints {
            mode,
            offense: OffenseProfile::Smite,
            no_life_tap_override: true,
            min_ll: 0,
            character: CharacterStats {
                char_class: CharClass::Paladin,
                char_level: 89,
                base_str: 103,
                base_dex: 150,
                base_life: 1400,
                base_defense: 500,
                base_hell_res: 40,
                enemy_def_pct: -90,
                use_bo: true,
                bo_base_bonus: 6,
                ..Default::default()
            },
            target: TargetProfile {
                targets: 1,
                target_type: TargetType::Boss,
                target_hp: 655_000,
                target_ar: 9_704,
                target_lvl: 110,
                target_phys_res: 20,
                target_light_res: 110,
                ..Default::default()
            },
            skills: SkillModel::Melee(MeleeSkillModel {
                action_hits: vec![1],
                action_ed: (0..=10).map(|b| 15 + b * 15).collect(),
                aura_ed: (0..=10).map(|b| 50 + b * 17).collect(),
                aura_ias: (0..=10).map(|b| 14 + b * 3).collect(),
                holy_shield_base_lvl: 10,
                ..Default::default()
            }),
            min_fcr: 0,
            min_fhr: 0,
            min_fr: -100,
            min_lr: -100,
            min_cr: -100,
            min_pr: -100,
            min_block: 0,
            max_charm_slots: 5,
            limit: 3,
            ..Default::default()
        };

        let opt = optimize_builds_core(&items, &charms, &c).expect("uber death-cost opt ok");
        let bf = brute_force_top_scores(&items, &charms, &c, mode);
        assert!(!opt.is_empty());
        assert_eq!(
            score_of_result_core(&opt[0], &c).unwrap(),
            bf[0].without_locality_tuple(),
            "uber death-cost B&B vs brute-force parity mismatch in {mode:?}"
        );
    }

    // Also verify Exile's Lv15 Defiance (+210% Def) boosts defense well above Spirit,
    // and Exile beats Spirit when no Dracul's is available (wand-only vs 15% CtC LT).
    let items_no_drac: Vec<ItemSpec> = items
        .iter()
        .filter(|it| it.name != "Dracul's Grasp" && it.name != "Phoenix")
        .cloned()
        .collect();
    let c_no_drac = BuildConstraints {
        mode: SearchMode::Leveling,
        offense: OffenseProfile::Smite,
        no_life_tap_override: true,
        min_ll: 0,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 89,
            base_str: 103,
            base_dex: 150,
            base_life: 1400,
            base_defense: 500,
            base_hell_res: 40,
            enemy_def_pct: -90,
            use_bo: true,
            bo_base_bonus: 6,
            ..Default::default()
        },
        target: TargetProfile {
            targets: 1,
            target_type: TargetType::Boss,
            target_hp: 655_000,
            target_ar: 9_704,
            target_lvl: 110,
            target_phys_res: 20,
            target_light_res: 110,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_hits: vec![1],
            action_ed: (0..=10).map(|b| 15 + b * 15).collect(),
            aura_ed: (0..=10).map(|b| 50 + b * 17).collect(),
            aura_ias: (0..=10).map(|b| 14 + b * 3).collect(),
            holy_shield_base_lvl: 10,
            ..Default::default()
        }),
        min_fcr: 0,
        min_fhr: 0,
        min_fr: -100,
        min_lr: -100,
        min_cr: -100,
        min_pr: -100,
        min_block: 0,
        max_charm_slots: 5,
        limit: 3,
        ..Default::default()
    };
    let opt_no_drac =
        optimize_builds_core(&items_no_drac, &charms, &c_no_drac).expect("no-drac opt ok");
    let bf_no_drac =
        brute_force_top_scores(&items_no_drac, &charms, &c_no_drac, SearchMode::Leveling);
    assert_eq!(
        score_of_result_core(&opt_no_drac[0], &c_no_drac).unwrap(),
        bf_no_drac[0].without_locality_tuple(),
        "uber death-cost no-drac B&B vs brute-force parity mismatch"
    );
    assert!(
        opt_no_drac[0].items.iter().any(|it| it.name == "Exile"),
        "expected Exile to beat Phoenix/Spirit without Dracul's"
    );
    assert!(
        opt_no_drac[0].defense > 5_000,
        "expected Exile Defiance + Holy Shield defense > 5000, got {}",
        opt_no_drac[0].defense
    );
}

#[test]
fn test_uber_light_abs_not_pruned_and_matches_brute_force() {
    let mut grief = ItemSpec::empty(Slot::Weapon);
    grief.name = "Grief PB".to_string();
    grief.is_empty = false;
    grief.wclass = Some(WeaponClass::OneHandSwing);
    grief.wsm = -30;
    grief.stats = Stats {
        ias: 35,
        flat_phys_2x: Half::from_whole(389),
        ..Default::default()
    };

    let mut spirit = ItemSpec::empty(Slot::Shield);
    spirit.name = "Spirit".to_string();
    spirit.is_empty = false;
    spirit.stats = Stats {
        all_skills: 2,
        flat_phys_2x: Half::from_whole(46),
        life: 60,
        defense: 170,
        block_pct: 55,
        fr: 45,
        lr: 80,
        cr: 80,
        pr: 80,
        ..Default::default()
    };

    // LifeBelt strictly dominates TGods on every stat EXCEPT light_abs_flat.
    let mut tgods = ItemSpec::empty(Slot::Belt);
    tgods.name = "Thundergod's Vigor".to_string();
    tgods.is_empty = false;
    tgods.stats = Stats {
        str_bonus: 20,
        vit: 20,
        max_lr: 10,
        light_abs_flat: 20,
        belt_slots: 16,
        ..Default::default()
    };

    let mut life_belt = ItemSpec::empty(Slot::Belt);
    life_belt.name = "LifeBelt".to_string();
    life_belt.is_empty = false;
    life_belt.stats = Stats {
        str_bonus: 20,
        vit: 20,
        max_lr: 10,
        life: 5,
        belt_slots: 16,
        ..Default::default()
    };

    // LifeRing strictly dominates Wisp on every stat EXCEPT light_abs_pct.
    let mut wisp = ItemSpec::empty(Slot::Ring);
    wisp.name = "Wisp Projector".to_string();
    wisp.is_empty = false;
    wisp.stats = Stats {
        light_abs_pct: 20,
        ..Default::default()
    };

    let mut life_ring = ItemSpec::empty(Slot::Ring);
    life_ring.name = "LifeRing".to_string();
    life_ring.is_empty = false;
    life_ring.stats = Stats {
        life: 5,
        ..Default::default()
    };

    let items = vec![grief, spirit, tgods, life_belt, wisp, life_ring];
    let charms = vec![
        CharmSpec {
            name: "LifeSC".into(),
            size: 1,
            life: 20,
            ..Default::default()
        },
        CharmSpec {
            name: "LrSC".into(),
            size: 1,
            lr: 11,
            ..Default::default()
        },
    ];

    let c = BuildConstraints {
        mode: SearchMode::Leveling,
        offense: OffenseProfile::Smite,
        no_life_tap_override: true,
        min_ll: 0,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 89,
            base_str: 103,
            base_dex: 150,
            base_life: 950,
            base_defense: 500,
            base_hell_res: -40,
            enemy_def_pct: -90,
            use_bo: true,
            bo_base_bonus: 6,
            ..Default::default()
        },
        target: TargetProfile {
            targets: 1,
            target_type: TargetType::Boss,
            target_hp: 655_000,
            target_ar: 9_704,
            target_lvl: 110,
            target_phys_res: 20,
            target_light_res: 110,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_hits: vec![1],
            action_ed: (0..=10).map(|b| 15 + b * 15).collect(),
            aura_ed: (0..=10).map(|b| 50 + b * 17).collect(),
            aura_ias: (0..=10).map(|b| 14 + b * 3).collect(),
            holy_shield_base_lvl: 10,
            ..Default::default()
        }),
        min_fcr: 0,
        min_fhr: 0,
        min_fr: -100,
        min_lr: -100,
        min_cr: -100,
        min_pr: -100,
        min_block: 0,
        max_charm_slots: 2,
        limit: 3,
        ..Default::default()
    };

    let opt = optimize_builds_core(&items, &charms, &c).expect("uber light_abs opt ok");
    let bf = brute_force_top_scores(&items, &charms, &c, SearchMode::Leveling);
    assert!(!opt.is_empty());
    assert_eq!(
        score_of_result_core(&opt[0], &c).unwrap(),
        bf[0].without_locality_tuple(),
        "uber light_abs B&B vs brute-force parity mismatch"
    );
    assert!(
        opt[0]
            .items
            .iter()
            .any(|it| it.name == "Thundergod's Vigor"),
        "expected Thundergod's Vigor to beat LifeBelt under PrimeBolt burst"
    );
    assert!(
        opt[0].items.iter().any(|it| it.name == "Wisp Projector"),
        "expected Wisp Projector to beat LifeRing under PrimeBolt burst"
    );
}

#[test]
fn test_uber_grief_beats_higher_cb_kingslayer_at_75_lr_and_matches_brute_force() {
    // Regression: low-phys high-CB Kingslayer (+more Life) must NOT beat high-phys Grief
    // at 75% LR under Uber Mephisto Conviction, and B&B must match brute force.
    let mut grief = ItemSpec::empty(Slot::Weapon);
    grief.name = "Grief PB".to_string();
    grief.is_empty = false;
    grief.wclass = Some(WeaponClass::OneHandSwing);
    grief.wsm = -30;
    grief.stats = Stats {
        ias: 35,
        flat_phys_2x: Half::from_whole(389),
        ..Default::default()
    };

    let mut kingslayer = ItemSpec::empty(Slot::Weapon);
    kingslayer.name = "Kingslayer PB".to_string();
    kingslayer.is_empty = false;
    kingslayer.wclass = Some(WeaponClass::OneHandSwing);
    kingslayer.wsm = -30;
    kingslayer.stats = Stats {
        ias: 30,
        cb: 33,
        ow: 50,
        life: 60,
        ..Default::default()
    };

    let mut spirit = ItemSpec::empty(Slot::Shield);
    spirit.name = "Spirit ST".to_string();
    spirit.is_empty = false;
    spirit.stats = Stats {
        all_skills: 2,
        flat_phys_2x: Half::from_whole(46),
        fhr: 55,
        vit: 22,
        defense: 170,
        block_pct: 60,
        fr: 80,
        lr: 80,
        cr: 80,
        pr: 80,
        ..Default::default()
    };

    let mut gface = ItemSpec::empty(Slot::Helm);
    gface.name = "Guillaume's Face".to_string();
    gface.is_empty = false;
    gface.stats = Stats {
        cb: 35,
        fhr: 30,
        ias: 15,
        cbf: 1,
        ..Default::default()
    };

    let mut gore = ItemSpec::empty(Slot::Boots);
    gore.name = "Gore Rider".to_string();
    gore.is_empty = false;
    gore.stats = Stats {
        cb: 15,
        ow: 10,
        ..Default::default()
    };

    let mut goblin = ItemSpec::empty(Slot::Boots);
    goblin.name = "Goblin Toe".to_string();
    goblin.is_empty = false;
    goblin.stats = Stats {
        cb: 25,
        ..Default::default()
    };

    let items = vec![grief, kingslayer, spirit, gface, gore, goblin];
    let charms = vec![
        CharmSpec {
            name: "LifeSC".into(),
            size: 1,
            life: 20,
            ..Default::default()
        },
        CharmSpec {
            name: "ResSC".into(),
            size: 1,
            fr: 5,
            lr: 5,
            cr: 5,
            pr: 5,
            ..Default::default()
        },
    ];

    let c = BuildConstraints {
        mode: SearchMode::Leveling,
        offense: OffenseProfile::Smite,
        no_life_tap_override: true,
        min_cb: 50,
        min_ow: 10,
        min_ll: 0,
        character: CharacterStats {
            char_class: CharClass::Paladin,
            char_level: 89,
            base_str: 150,
            base_dex: 150,
            base_life: 1200,
            base_defense: 800,
            base_hell_res: 20,
            enemy_def_pct: -90,
            use_bo: true,
            bo_base_bonus: 8,
            ..Default::default()
        },
        target: TargetProfile {
            targets: 1,
            target_type: TargetType::Boss,
            target_hp: 655_000,
            target_ar: 13_064,
            target_lvl: 110,
            target_phys_res: 20,
            target_light_res: 110,
            ..Default::default()
        },
        skills: SkillModel::Melee(MeleeSkillModel {
            action_hits: vec![1],
            // Realistic slvl 20 Smite (+300% ED) + slvl 20 Holy Shield so Kingslayer has ~2.5k
            // phys_dps (where e_deaths_sustain is negligible and rec_pb in e_deaths_pb is decisive).
            action_ed: (0..=10).map(|b| 300 + b * 15).collect(),
            aura_ed: vec![0; 11],
            aura_ias: vec![0; 11],
            holy_shield_base_lvl: 20,
            ..Default::default()
        }),
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 75,
        min_lr: 75,
        min_cr: 75,
        min_pr: -100,
        min_block: 0,
        max_charm_slots: 2,
        limit: 3,
        ..Default::default()
    };

    let opt = optimize_builds_core(&items, &charms, &c).expect("uber grief vs kingslayer opt ok");
    let bf = brute_force_top_scores(&items, &charms, &c, SearchMode::Leveling);
    assert!(!opt.is_empty());
    assert_eq!(
        score_of_result_core(&opt[0], &c).unwrap(),
        bf[0].without_locality_tuple(),
        "uber grief vs kingslayer B&B vs brute-force parity mismatch"
    );
    assert!(
        opt[0].items.iter().any(|it| it.name == "Grief PB"),
        "expected Grief PB to beat Kingslayer PB at 75% LR, got: {:?}",
        opt[0]
            .items
            .iter()
            .map(|it| it.name.as_str())
            .collect::<Vec<_>>()
    );
}

#[test]
fn test_min_life_floor_prunes_and_matches_brute_force() {
    let mut c = BuildConstraints {
        mode: SearchMode::Power,
        offense: OffenseProfile::Caster,
        character: CharacterStats {
            char_class: CharClass::Sorceress,
            char_level: 85,
            base_life: 500,
            base_str: 150,
            base_dex: 50,
            base_hell_res: 0,
            bo_base_bonus: 0,
            use_bo: false,
            ..Default::default()
        },
        skills: SkillModel::Caster(CasterSkillModel {
            blizz_dmg: vec![1000.0, 1200.0, 1400.0, 1600.0, 1800.0, 2000.0],
            cm_base_lvl: 10,
            ..Default::default()
        }),
        max_charm_slots: 4,
        limit: 1,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        ..Default::default()
    };

    let items = vec![
        ItemSpec::from_stats(
            "Glass Armor".into(),
            Slot::Armor,
            "s".into(),
            Stats {
                all_skills: 3,
                ..Stats::default()
            },
            0,
            0,
        ),
        ItemSpec::from_stats(
            "Tank Armor".into(),
            Slot::Armor,
            "s".into(),
            Stats {
                all_skills: 1,
                life: 150,
                ..Stats::default()
            },
            0,
            0,
        ),
    ];
    let charms = vec![
        CharmSpec {
            name: "Cold Skiller".into(),
            size: 3,
            skills: 1,
            ..Default::default()
        },
        CharmSpec {
            name: "Vita SC".into(),
            size: 1,
            life: 20,
            ..Default::default()
        },
        CharmSpec {
            name: "Vita SC 2".into(),
            size: 1,
            life: 20,
            ..Default::default()
        },
    ];

    let check_bf = |c: &BuildConstraints| {
        let opt = optimize_builds_core(&items, &charms, c).expect("opt ok");
        let bf = brute_force_top_scores(&items, &charms, c, SearchMode::Power);
        assert_eq!(opt.len(), bf.len());
        assert_eq!(
            score_of_result_core(&opt[0], c).unwrap(),
            bf[0].without_locality_tuple(),
            "min_life={} B&B vs brute-force mismatch",
            c.min_life
        );
        opt
    };

    // Without min_life: Glass Armor + Cold Skiller + Vita SC (life 520, max DPS).
    let base_res = check_bf(&c);
    assert!(base_res[0].items.iter().any(|it| it.name == "Glass Armor"));
    assert_eq!(base_res[0].life_bo, 520);

    // With min_life = 540: Glass Armor can reach 540 by dropping Cold Skiller for 2x Vita SC!
    c.min_life = 540;
    let res_540 = check_bf(&c);
    assert!(res_540[0].life_bo >= 540);
    assert!(res_540[0].items.iter().any(|it| it.name == "Glass Armor"));

    // With min_life = 670: must switch to Tank Armor (+150 life) + Cold Skiller + Vita SC (670 life).
    c.min_life = 670;
    let res_670 = check_bf(&c);
    assert!(res_670[0].life_bo >= 670);
    assert!(res_670[0].items.iter().any(|it| it.name == "Tank Armor"));

    // With unreachable min_life = 900: pruned cleanly to empty.
    c.min_life = 900;
    let res_900 = optimize_builds_core(&items, &charms, &c).expect("opt ok");
    assert!(res_900.is_empty());
}

#[test]
fn test_power_mode_life_swap_refinement_replaces_suboptimal_greedy_res_charm() {
    // Non-tie greedy scenario: gear leaves deficits [FR:13, LR:3, CR:0, PR:3].
    // greedy_res_loop scores Ruby SC (+11 FR, +12 Life) = 16.74 > Shimmering SC (+5@) = 15.00,
    // then still needs Shimmering SC for LR/PR, leaving +12 Life instead of Garnet SC (+8 FR, +18 Life).
    // Cutoff-gated 1-for-1 charm refinement in search.rs must swap Ruby SC -> Garnet SC of Vita
    // so the higher-life loadout wins and matches brute force.
    let armor = ItemSpec {
        name: "Test Armor".into(),
        slot: Slot::Armor,
        stats: Stats {
            fr: 162, // 162 - 100 (Hell) = 62 -> FR deficit 13
            lr: 172, // 172 - 100 = 72 -> LR deficit 3
            cr: 200,
            pr: 172, // 172 - 100 = 72 -> PR deficit 3
            ..Stats::default()
        },
        ..ItemSpec::default()
    };
    let charms = vec![
        CharmSpec {
            name: "Ruby SC of Sustenance".into(),
            size: 1,
            fr: 11,
            life: 12,
            ..CharmSpec::default()
        },
        CharmSpec {
            name: "Shimmering SC".into(),
            size: 1,
            fr: 5,
            lr: 5,
            cr: 5,
            pr: 5,
            ..CharmSpec::default()
        },
        CharmSpec {
            name: "Garnet SC of Vita".into(),
            size: 1,
            fr: 8,
            life: 18,
            ..CharmSpec::default()
        },
    ];
    let c = BuildConstraints {
        mode: SearchMode::Power,
        max_charm_slots: 2,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 75,
        min_lr: 75,
        min_cr: 75,
        min_pr: 75,
        limit: 1,
        character: CharacterStats {
            base_hell_res: -100,
            ..CharacterStats::default()
        },
        ..BuildConstraints::default()
    };

    let items = vec![armor];
    let opt = optimize_builds_core(&items, &charms, &c).expect("opt ok");
    let bf = brute_force_top_scores(&items, &charms, &c, SearchMode::Power);
    assert_eq!(opt.len(), 1);
    let names: Vec<&str> = opt[0].charms.iter().map(|ch| ch.name.as_str()).collect();
    assert!(
        names.contains(&"Garnet SC of Vita"),
        "expected 1-for-1 life refinement to pick Garnet SC of Vita, got {names:?}"
    );
    assert!(
        !names.contains(&"Ruby SC of Sustenance"),
        "unexpected Ruby SC of Sustenance in {names:?}"
    );
    assert_eq!(
        validate_and_score_result(&opt[0], &c, SearchMode::Power).without_locality_tuple(),
        bf[0].without_locality_tuple()
    );
}

#[test]
fn test_life_refinement_evicts_lower_locality_duplicate_charm_on_tie() {
    // Gear leaves deficits [FR:24, LR:3, CR:0, PR:3] with 3 charm slots.
    // greedy_res_loop picks both identical Ruby SCs (16.5 > Shimmering 15.0 > Garnet 12.4)
    // and then Shimmering SC (10.5 > Garnet 3.4), leaving [Ruby(Inv), Ruby(Stash), Shimmering]
    // with 3 FR surplus (27 vs 24).
    // refine_charms_for_life then swaps one Ruby SC for Garnet SC of Vita (+8 FR, +20 Life);
    // on the equal-score tie it must evict the lower-locality Stash copy and keep the Inv copy.
    let armor = ItemSpec {
        name: "Test Armor".into(),
        slot: Slot::Armor,
        stats: Stats {
            fr: 151, // 151 - 100 (Hell) = 51 -> FR deficit 24
            lr: 172, // 172 - 100 = 72 -> LR deficit 3
            cr: 200,
            pr: 172, // 172 - 100 = 72 -> PR deficit 3
            ..Stats::default()
        },
        ..ItemSpec::default()
    };
    let charms = vec![
        CharmSpec {
            name: "Ruby SC".into(),
            loc: "smite Inv".into(),
            size: 1,
            fr: 11,
            ..CharmSpec::default()
        },
        CharmSpec {
            name: "Ruby SC".into(),
            loc: "Stash Tab 5".into(),
            size: 1,
            fr: 11,
            ..CharmSpec::default()
        },
        CharmSpec {
            name: "Shimmering SC".into(),
            loc: "Stash Tab 5".into(),
            size: 1,
            fr: 5,
            lr: 5,
            cr: 5,
            pr: 5,
            ..CharmSpec::default()
        },
        CharmSpec {
            name: "Garnet SC of Vita".into(),
            loc: "Stash Tab 5".into(),
            size: 1,
            fr: 8,
            life: 20,
            ..CharmSpec::default()
        },
    ];
    let c = BuildConstraints {
        mode: SearchMode::Power,
        max_charm_slots: 3,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 75,
        min_lr: 75,
        min_cr: 75,
        min_pr: 75,
        limit: 1,
        character: CharacterStats {
            base_hell_res: -100,
            ..CharacterStats::default()
        },
        ..BuildConstraints::default()
    };

    let items = vec![armor];
    let opt = optimize_builds_core(&items, &charms, &c).expect("opt ok");
    assert_eq!(opt.len(), 1);
    let locs: Vec<(&str, &str)> = opt[0]
        .charms
        .iter()
        .map(|ch| (ch.name.as_str(), ch.loc.as_str()))
        .collect();
    assert!(
        locs.contains(&("Ruby SC", "smite Inv")),
        "expected life refinement to keep higher-locality Inv copy, got {locs:?}"
    );
    assert!(
        !locs.contains(&("Ruby SC", "Stash Tab 5")),
        "expected life refinement to evict lower-locality Stash copy, got {locs:?}"
    );
    assert!(
        locs.contains(&("Garnet SC of Vita", "Stash Tab 5")),
        "expected Garnet SC of Vita to be swapped in, got {locs:?}"
    );
}

#[test]
fn test_max_life_with_min_dps_sunder_and_dps_tiebreak() {
    let mut c = BuildConstraints {
        mode: SearchMode::MaxLife,
        offense: OffenseProfile::Caster,
        max_charm_slots: 6,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        ignore_pr: true,
        limit: 1,
        character: CharacterStats {
            char_class: CharClass::Sorceress,
            base_life: 500,
            base_hell_res: 0,
            use_bo: false,
            ..CharacterStats::default()
        },
        target: TargetProfile {
            cold_immune_pct: 25,
            ..TargetProfile::default()
        },
        skills: SkillModel::Caster(CasterSkillModel {
            blizz_dmg: (0..=40).map(|l| 1000.0 + f64::from(l) * 200.0).collect(),
            cm_base_lvl: 10,
            ..CasterSkillModel::default()
        }),
        ..BuildConstraints::default()
    };

    // Two helms with identical life: Mana Helm has +100 mana, Dmg Helm has +15% cold dmg.
    // With min_dps > 0, MaxLife must break equal-life ties on DPS (Dmg Helm), not mana.
    let items = vec![
        ItemSpec {
            name: "Mana Helm".into(),
            slot: Slot::Helm,
            stats: Stats {
                life: 50,
                mana: 100,
                cr: 100,
                ..Stats::default()
            },
            ..ItemSpec::default()
        },
        ItemSpec {
            name: "Dmg Helm".into(),
            slot: Slot::Helm,
            stats: Stats {
                life: 50,
                cold_dmg_pct: 15,
                cr: 100,
                ..Stats::default()
            },
            ..ItemSpec::default()
        },
    ];
    let charms = vec![
        CharmSpec {
            name: "Cold Rupture".into(),
            size: 3,
            cr: -70,
            cold_sunder: true,
            ..CharmSpec::default()
        },
        CharmSpec {
            name: "Vita SC 1".into(),
            size: 1,
            life: 20,
            ..CharmSpec::default()
        },
        CharmSpec {
            name: "Vita SC 2".into(),
            size: 1,
            life: 20,
            ..CharmSpec::default()
        },
        CharmSpec {
            name: "Vita SC 3".into(),
            size: 1,
            life: 20,
            ..CharmSpec::default()
        },
        CharmSpec {
            name: "Vita SC 4".into(),
            size: 1,
            life: 20,
            ..CharmSpec::default()
        },
    ];

    // 1) Without min_dps: MaxLife skips Cold Rupture and equips all 4 Vita SCs + Mana Helm.
    let no_dps = optimize_builds_core(&items, &charms, &c).expect("max-life ok");
    assert_eq!(no_dps.len(), 1);
    assert!(!no_dps[0].charms.iter().any(|ch| ch.cold_sunder));
    assert!(no_dps[0].items.iter().any(|it| it.name == "Mana Helm"));

    // Compute Power-mode max DPS (with Cold Rupture + Dmg Helm).
    let mut c_pow = c.clone();
    c_pow.mode = SearchMode::Power;
    let pow = optimize_builds_core(&items, &charms, &c_pow).expect("power ok");
    let max_dps = pow[0].dps;
    assert!(pow[0].charms.iter().any(|ch| ch.cold_sunder));

    // 2) With min_dps = 98% of max DPS (above no-sunder DPS): MaxLife must equip Cold Rupture
    //    AND pick Dmg Helm over Mana Helm at equal life.
    c.min_dps = (max_dps * 0.98).floor() as i32;
    let with_dps = optimize_builds_core(&items, &charms, &c).expect("max-life min_dps ok");
    assert_eq!(with_dps.len(), 1);
    assert!(
        with_dps[0].charms.iter().any(|ch| ch.cold_sunder),
        "expected MaxLife + min_dps to equip Cold Rupture"
    );
    assert!(
        with_dps[0].items.iter().any(|it| it.name == "Dmg Helm"),
        "expected MaxLife + min_dps to tie-break equal life on DPS (Dmg Helm)"
    );
    assert!(with_dps[0].dps >= f64::from(c.min_dps));

    // Verify brute-force parity.
    let bf = brute_force_top_scores(&items, &charms, &c, SearchMode::MaxLife);
    assert_eq!(
        validate_and_score_result(&with_dps[0], &c, SearchMode::MaxLife).without_locality_tuple(),
        bf[0].without_locality_tuple()
    );

    // 3) Target with target_cold_res >= 100 and cold_immune_pct == 0 must also equip Cold Rupture
    //    in MaxLife + min_dps > 0 (otherwise DPS is 0 and infeasible).
    let mut c_imm = c.clone();
    c_imm.target.cold_immune_pct = 0;
    c_imm.target.target_cold_res = 120;
    c_imm.min_dps = 1;
    let imm_res = optimize_builds_core(&items, &charms, &c_imm).expect("cold-immune max-life ok");
    assert_eq!(imm_res.len(), 1);
    assert!(
        imm_res[0].charms.iter().any(|ch| ch.cold_sunder),
        "expected MaxLife + min_dps to equip Cold Rupture against target_cold_res >= 100"
    );
    assert!(imm_res[0].dps > 0.0);
}

#[test]
fn test_act5_frenzy_dual_wield_stat_isolation_and_dup_guard() {
    use crate::types::{MeleeSkillModel, SkillModel, TargetProfile, TargetType, merc_aura};

    let c = BuildConstraints {
        mode: SearchMode::Survival,
        offense: OffenseProfile::Frenzy,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: -100,
        min_lr: -100,
        min_cr: -100,
        min_pr: -100,
        limit: 3,
        max_charm_slots: 0,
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
            action_ed: vec![250, 255, 260, 265, 270],
            action_hits: vec![2, 2, 2, 2, 2],
            action_ar_pct: vec![200, 207, 214, 221, 228],
            action_ias: vec![39, 40, 40, 41, 41],
            iron_skin_base_lvl: 14,
            taunt_base_lvl: 19,
            aura_ed: vec![420; 5], // Owner Concentration Lv25
            ..MeleeSkillModel::default()
        }),
        ..BuildConstraints::default()
    };

    let mut grief = ItemSpec {
        slot: Slot::Weapon,
        name: "Grief PB".to_string(),
        loc: "Theoretical".to_string(),
        is_empty: false,
        guid: 0,
        wsm: -30,
        wclass: Some(WeaponClass::OneHandSwing),
        wep_phys_2x: Half::from_whole(866), // ~433 avg dmg
        wep_str_pct: 100,
        stats: Stats {
            ias: 35,
            ds: 20,
            itd: 1,
            target_def_pct: 25,
            ..Default::default()
        },
        ..ItemSpec::empty(Slot::Weapon)
    };
    let mut lawbringer = ItemSpec {
        slot: Slot::Weapon,
        name: "Lawbringer PB".to_string(),
        loc: "Theoretical".to_string(),
        is_empty: false,
        guid: 0,
        wsm: -30,
        wclass: Some(WeaponClass::OneHandSwing),
        wep_phys_2x: Half::from_whole(66), // ~33 avg dmg
        wep_str_pct: 100,
        stats: Stats {
            life_leech: 7,
            ctc_decrep_pct: 20,
            aura_mask: merc_aura::SANCTUARY,
            ..Default::default()
        },
        ..ItemSpec::empty(Slot::Weapon)
    };
    let plague = ItemSpec {
        slot: Slot::Weapon,
        name: "Plague Eth Mythical".to_string(),
        loc: "Theoretical".to_string(),
        is_empty: false,
        guid: 0,
        wsm: 0,
        wclass: Some(WeaponClass::OneHandSwing),
        wep_phys_2x: Half::from_whole(560),
        wep_str_pct: 100,
        stats: Stats {
            all_skills: 2,
            ias: 20,
            ds: 20,
            ow: 25,
            cleansing_lvl: 15,
            aura_mask: merc_aura::CLEANSING,
            ..Default::default()
        },
        ..ItemSpec::empty(Slot::Weapon)
    };
    let arreats = ItemSpec {
        slot: Slot::Helm,
        name: "Arreat's Face".to_string(),
        loc: "Stash".to_string(),
        is_empty: false,
        stats: Stats {
            class_skills: 2,
            action_skill_bonus: 2,
            life_leech: 6,
            fhr: 30,
            fr: 30,
            lr: 30,
            cr: 30,
            pr: 30,
            str_bonus: 20,
            dex_bonus: 20,
            defense: 360,
            ..Default::default()
        },
        ..ItemSpec::empty(Slot::Helm)
    };
    let treachery = ItemSpec {
        slot: Slot::Armor,
        name: "Treachery".to_string(),
        loc: "Stash".to_string(),
        is_empty: false,
        stats: Stats {
            ias: 45,
            fhr: 20,
            pdr_pct: 15,
            clr_pct: 79,
            fr: 60,
            lr: 60,
            cr: 90,
            pr: 60,
            defense: 400,
            ..Default::default()
        },
        ..ItemSpec::empty(Slot::Armor)
    };

    // 1. Verify weapon-local stat isolation on Grief + Lawbringer:
    // Lawbringer's 7% LL must NOT bleed onto Grief's 433 dmg, and Decrepify averages to 10%.
    let dw_stats = crate::stats::combine_dual_wield_raw(
        grief.stats(),
        lawbringer.stats(),
        grief.wep_phys_2x,
        lawbringer.wep_phys_2x,
    );
    assert_eq!(dw_stats.life_leech, 0); // (0*866 + 7*66)/932 = 0 (truncated)
    assert_eq!(dw_stats.ctc_decrep_pct, 10);
    assert_eq!(dw_stats.aura_mask, merc_aura::SANCTUARY);

    // 1b. Verify negative-encoded curse overwrite penalty averaging (even + odd) and B&B soundness.
    let amp_wep = Stats {
        ctc_curse_overwrite_penalty: -4,
        ..Default::default()
    };
    let dw_amp = crate::stats::combine_dual_wield_raw(
        lawbringer.stats(),
        amp_wep,
        lawbringer.wep_phys_2x,
        Half::from_whole(30),
    );
    assert_eq!(dw_amp.ctc_decrep_pct, 10);
    assert_eq!(dw_amp.ctc_curse_overwrite_penalty, -2);
    let odd_amp = Stats {
        ctc_curse_overwrite_penalty: -5,
        ..Default::default()
    };
    let dw_odd = crate::stats::combine_dual_wield_raw(
        lawbringer.stats(),
        odd_amp,
        lawbringer.wep_phys_2x,
        Half::from_whole(30),
    );
    assert_eq!(dw_odd.ctc_curse_overwrite_penalty, -3);
    assert!(Stats::default().dominates(amp_wep));
    assert!(!amp_wep.dominates(Stats::default()));
    assert_eq!(
        Stats::default()
            .max_each(amp_wep)
            .ctc_curse_overwrite_penalty,
        0
    );

    // 1c. End-to-end Survival B&B: clean off-hand beats an otherwise identical CtC-Amp off-hand
    // when paired with a single owned Lawbringer.
    let mut owned_lawbringer = lawbringer.clone();
    owned_lawbringer.guid = 0x1111_2222;
    owned_lawbringer.loc = "Stash".to_string();
    let clean_off = ItemSpec {
        slot: Slot::Weapon,
        name: "Clean Sword".to_string(),
        loc: "Stash".to_string(),
        is_empty: false,
        guid: 0x1111_2223,
        wsm: -30,
        wclass: Some(WeaponClass::OneHandSwing),
        wep_phys_2x: Half::from_whole(66),
        wep_str_pct: 100,
        stats: Stats {
            ias: 20,
            ..Default::default()
        },
        ..ItemSpec::empty(Slot::Weapon)
    };
    let mut amp_off = clean_off.clone();
    amp_off.name = "Amp Sword".to_string();
    amp_off.guid = 0x1111_2224;
    amp_off.stats.ctc_curse_overwrite_penalty = -10;
    let curse_res = optimize_builds_core(
        &[
            owned_lawbringer,
            clean_off,
            amp_off,
            arreats.clone(),
            treachery.clone(),
        ],
        &[],
        &c,
    )
    .expect("Act5 Frenzy curse-overwrite survival ok");
    let top_curse_names: Vec<&str> = curse_res[0].items.iter().map(|i| i.name.as_str()).collect();
    assert!(
        top_curse_names.contains(&"Lawbringer PB") && top_curse_names.contains(&"Clean Sword"),
        "expected Lawbringer PB + Clean Sword over Amp Sword, got {top_curse_names:?}"
    );

    // 2. Survival mode with Lawbringer + Plague + Grief + Arreat's + Treachery picks Lawbringer + Plague or Grief + Lawbringer!
    let items = vec![
        grief.clone(),
        lawbringer.clone(),
        plague.clone(),
        arreats.clone(),
        treachery.clone(),
    ];
    let res = optimize_builds_core(&items, &[], &c).expect("Act5 Frenzy survival ok");
    assert!(!res.is_empty());
    let top_names: Vec<&str> = res[0].items.iter().map(|i| i.name.as_str()).collect();
    assert!(
        top_names.contains(&"Lawbringer PB"),
        "expected Lawbringer PB in top survival Act 5 build, got: {top_names:?}"
    );
    assert!(
        top_names.contains(&"Plague Eth Mythical") || top_names.contains(&"Grief PB"),
        "expected Plague or Grief paired with Lawbringer, got: {top_names:?}"
    );

    // 3. Owned items (guid != 0) must never be duplicated into both hands.
    grief.guid = 101;
    lawbringer.guid = 102;
    let owned_only = vec![grief.clone(), arreats.clone(), treachery.clone()];
    let owned_res = optimize_builds_core(&owned_only, &[], &c).expect("single owned sword ok");
    assert!(!owned_res.is_empty());
    let wep_count = owned_res[0]
        .items
        .iter()
        .filter(|i| i.slot == Slot::Weapon && !i.is_empty())
        .count();
    assert_eq!(wep_count, 1, "single owned sword must not be duplicated");

    // 4. DPS mode (Leveling) with theoretical Grief (guid == 0) allows dual Grief PB!
    let mut c_dps = c.clone();
    c_dps.mode = SearchMode::Leveling;
    let mut grief_theo = grief;
    grief_theo.guid = 0;
    let dps_res = optimize_builds_core(&[grief_theo, lawbringer, arreats, treachery], &[], &c_dps)
        .expect("Act5 Frenzy DPS ok");
    let dps_weps: Vec<&str> = dps_res[0]
        .items
        .iter()
        .filter(|i| i.slot == Slot::Weapon)
        .map(|i| i.name.as_str())
        .collect();
    assert_eq!(dps_weps, vec!["Grief PB", "Grief PB"]);
}
