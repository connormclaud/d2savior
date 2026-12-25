use crate::dps::{DpsBreakdown, HandWeapon, OffenseProfile};
use crate::stats::{Stats, compute_effective_gear_stats_and_reqs, equipped_hand_weapon};
use crate::types::{
    BASE_MAX_RES, BuildConstraints, BuildResult, CharClass, CharmSpec, EngineError,
    HARD_MAX_FIRE_ABS_PCT, HARD_MAX_PDR_PCT, HARD_MAX_RES, Half, ItemSpec, Slot,
};

pub(crate) fn bp_tier(val: i32, bps: &[i32]) -> i32 {
    let mut best = 0;
    for &b in bps {
        if val >= b {
            best = b;
        }
    }
    best
}

fn blizzard_damage_split(
    blizz_bonus: i32,
    blizz_base: i32,
    syn_pts: i32,
    cm_bonus: i32,
    cm_base: i32,
) -> (f64, f64, i32) {
    let slvl = blizz_base + blizz_bonus;
    let mut avg = if slvl >= 1 { 60.0 } else { 0.0 };
    for l in 2..=slvl {
        avg += if l <= 8 {
            15.5
        } else if l <= 16 {
            30.5
        } else if l <= 22 {
            45.5
        } else if l <= 28 {
            55.5
        } else {
            65.5
        };
    }
    let syn_avg = avg * (1.0 + 0.05 * f64::from(syn_pts.max(0)));
    let cm_lvl = cm_base + cm_bonus;
    let cm_pierce = if cm_lvl >= 1 {
        -(20 + 5 * (cm_lvl - 1))
    } else {
        0
    };
    (avg, syn_avg, cm_pierce)
}

/// Calculate (un-synergized avg, synergized Blizz avg, Cold Mastery pierce %) from base levels + `+skills`.
pub fn blizzard_damage_with_base(
    skills: i32,
    blizz_base: i32,
    syn_pts: i32,
    cm_base: i32,
) -> (f64, f64, i32) {
    blizzard_damage_split(skills, blizz_base, syn_pts, skills, cm_base)
}

/// Calculate (un-synergized avg, synergized lvl-20 Blizz + 54 hard syn pts avg, Cold Mastery pierce %).
pub fn blizzard_damage(skills: i32) -> (f64, f64, i32) {
    blizzard_damage_with_base(skills, 20, 54, 20)
}

pub(crate) fn base_res_caps(c: &BuildConstraints) -> (i32, i32, i32, i32) {
    (
        (BASE_MAX_RES + c.character.base_max_fr).min(HARD_MAX_RES),
        (BASE_MAX_RES + c.character.base_max_lr).min(HARD_MAX_RES),
        (BASE_MAX_RES + c.character.base_max_cr).min(HARD_MAX_RES),
        (BASE_MAX_RES + c.character.base_max_pr).min(HARD_MAX_RES),
    )
}

pub(crate) fn res_caps(max_res: Stats, c: &BuildConstraints) -> (i32, i32, i32, i32) {
    (
        (BASE_MAX_RES + c.character.base_max_fr + max_res.max_fr).min(HARD_MAX_RES),
        (BASE_MAX_RES + c.character.base_max_lr + max_res.max_lr).min(HARD_MAX_RES),
        (BASE_MAX_RES + c.character.base_max_cr + max_res.max_cr).min(HARD_MAX_RES),
        (BASE_MAX_RES + c.character.base_max_pr + max_res.max_pr).min(HARD_MAX_RES),
    )
}

#[derive(Clone, Copy)]
pub(crate) struct EvalSummary {
    pub skills: i32,
    pub broad_skills: i32,
    pub primary_skill_bonus: i32,
    pub action_skill_bonus: i32,
    pub aura_skill_bonus: i32,
    pub dps: f64,
    pub used_zeal: bool,
    pub blizz_skills: i32,
    pub blizz_avg: f64,
    pub cm_pierce: i32,
    pub fcr: i32,
    pub fcr_bp: i32,
    pub fhr: i32,
    pub fhr_bp: i32,
    pub frw: i32,
    pub ias: i32,
    pub ias_bp: i32,
    pub ias_frames: i32,
    pub ias_last_frames: i32,
    pub cb: i32,
    pub ow: i32,
    pub cbf: bool,
    pub slow_target_pct: i32,
    pub pdr_pct: i32,
    pub fire_abs_pct: i32,
    pub dr_flat: i32,
    pub mdr: i32,
    pub aura_mask: u32,
    pub gear_flags: u32,
    pub life_leech: i32,
    pub ctc_lifetap_pct: i32,
    pub mf: i32,
    pub fr: i32,
    pub fr_raw: i32,
    pub max_fr: i32,
    pub lr: i32,
    pub lr_raw: i32,
    pub max_lr: i32,
    pub cr: i32,
    pub cr_raw: i32,
    pub max_cr: i32,
    pub pr: i32,
    pub pr_raw: i32,
    pub max_pr: i32,
    pub life_no_bo: i32,
    pub life_bo: i32,
    pub gear_life_bo: i32,
    pub mana_bo: i32,
    pub bo_lvl: i32,
    pub charm_slots: i32,
    pub gear_defense: i32,
    pub defense: i32,
    pub skill_def_pct: i32,
    pub enemy_cth: i32,
    pub shield_block: i32,
    pub block_pct: i32,
    pub fbr: i32,
    pub fbr_bp: i32,
    pub fbr_frames: i32,
    pub has_shield: bool,
    pub hs_active: bool,
    pub respec_feasible: bool,
    pub alloc_str: i32,
    pub alloc_dex: i32,
    pub alloc_vit: i32,
    pub alloc_ene: i32,
    pub gear_str: i32,
    pub gear_dex: i32,
    pub charm_str: i32,
    pub charm_dex: i32,
    pub respec_stat_budget: i32,
    pub belt_slots: i32,
    pub ar: i32,
    pub cth: i32,
    pub raw_dps: f64,
    pub phys_dps: f64,
    pub land_rate: f64,
    pub leech_hps: f64,
    pub regen_hps: f64,
}

impl EvalSummary {
    pub(crate) fn into_result(
        self,
        items: &[&ItemSpec],
        charms: &[&CharmSpec],
        evaluated_candidates: usize,
    ) -> BuildResult {
        BuildResult {
            skills: self.skills,
            primary_skill_bonus: self.primary_skill_bonus,
            action_skill_bonus: self.action_skill_bonus,
            aura_skill_bonus: self.aura_skill_bonus,
            dps: self.dps,
            used_zeal: self.used_zeal,
            blizz_avg: self.blizz_avg,
            cm_pierce: self.cm_pierce,
            fcr: self.fcr,
            fcr_bp: self.fcr_bp,
            fhr: self.fhr,
            fhr_bp: self.fhr_bp,
            frw: self.frw,
            ias: self.ias,
            ias_bp: self.ias_bp,
            ias_frames: self.ias_frames,
            ias_last_frames: self.ias_last_frames,
            cb: self.cb,
            ow: self.ow,
            cbf: self.cbf,
            gear_flags: self.gear_flags,
            slow_target_pct: self.slow_target_pct,
            pdr_pct: self.pdr_pct,
            dr_flat: self.dr_flat,
            fire_abs_pct: self.fire_abs_pct,
            life_leech: self.life_leech,
            mf: self.mf,
            fr: self.fr,
            fr_raw: self.fr_raw,
            max_fr: self.max_fr,
            lr: self.lr,
            lr_raw: self.lr_raw,
            max_lr: self.max_lr,
            cr: self.cr,
            cr_raw: self.cr_raw,
            max_cr: self.max_cr,
            pr: self.pr,
            pr_raw: self.pr_raw,
            max_pr: self.max_pr,
            life_no_bo: self.life_no_bo,
            life_bo: self.life_bo,
            mana_bo: self.mana_bo,
            bo_lvl: self.bo_lvl,
            charm_slots: self.charm_slots,
            ar: self.ar,
            cth: self.cth,
            raw_dps: self.raw_dps,
            phys_dps: self.phys_dps,
            leech_hps: self.leech_hps,
            regen_hps: self.regen_hps,
            gear_defense: self.gear_defense,
            defense: self.defense,
            enemy_cth: self.enemy_cth,
            block_pct: self.block_pct,
            fbr: self.fbr,
            fbr_bp: self.fbr_bp,
            fbr_frames: self.fbr_frames,
            has_shield: self.has_shield,
            hs_active: self.hs_active,
            alloc_str: self.alloc_str,
            alloc_dex: self.alloc_dex,
            alloc_vit: self.alloc_vit,
            alloc_ene: self.alloc_ene,
            gear_str: self.gear_str,
            gear_dex: self.gear_dex,
            charm_str: self.charm_str,
            charm_dex: self.charm_dex,
            respec_stat_budget: self.respec_stat_budget,
            items: items.iter().map(|i| (*i).clone()).collect(),
            charms: charms.iter().map(|c| (*c).clone()).collect(),
            evaluated_candidates,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ShieldBlockInfo {
    pub(crate) hs_slvl: i32,
    pub(crate) hs_def_pct: i32,
    pub(crate) hs_block: i32,
    pub(crate) shield_block: i32,
    pub(crate) block_pct: i32,
    pub(crate) fbr: i32,
    pub(crate) fbr_bp: i32,
    pub(crate) fbr_frames: i32,
}

/// Compute Holy Shield effective level, defense ED%, and flat block % bonus.
#[inline]
pub(crate) fn compute_holy_shield(
    class: CharClass,
    has_shield: bool,
    holy_shield_base_lvl: i32,
    defiance_base_lvl: i32,
    hs_bonus: i32,
) -> (i32, i32, i32) {
    if class == CharClass::Paladin && has_shield && holy_shield_base_lvl > 0 {
        let hs_slvl = (holy_shield_base_lvl + hs_bonus).max(1);
        let hs_def_pct = 25 + 15 * (hs_slvl - 1) + 15 * defiance_base_lvl.max(0);
        let hs_block = 10 + (30 * ((110 * hs_slvl) / (hs_slvl + 6))) / 100;
        (hs_slvl, hs_def_pct, hs_block)
    } else {
        (0, 0, 0)
    }
}

/// Compute effective chance to block [0, 75] from total `shield_block` (base + class + Holy Shield).
#[inline]
pub(crate) fn compute_block_pct(shield_block: i32, total_dex: i32, char_level: i32) -> i32 {
    if shield_block <= 0 {
        return 0;
    }
    let eff_dex = (total_dex - 15).max(0);
    let clvl = char_level.max(1);
    ((shield_block * eff_dex) / (2 * clvl)).clamp(0, 75)
}

/// Compute the minimum total Dexterity required to reach `target_block`% (1..=75), or `None` if impossible.
#[inline]
pub(crate) fn min_dex_for_block(
    target_block: i32,
    shield_block: i32,
    char_level: i32,
) -> Option<i32> {
    if target_block <= 0 {
        return Some(0);
    }
    if target_block > 75 || shield_block <= 0 {
        return None;
    }
    let clvl = char_level.max(1);
    let numerator = target_block * 2 * clvl;
    let eff_dex = (numerator + shield_block - 1) / shield_block;
    Some(eff_dex + 15)
}

/// Exact D2R enemy chance-to-hit probability clamped to `[0.05, 0.95]`.
#[inline]
#[must_use]
pub fn enemy_hit_prob(def: i32, ar: i32, mlvl: i32, clvl: i32) -> f64 {
    if ar <= 0 {
        return 0.0;
    }
    let ar_f = f64::from(ar);
    let def_f = f64::from(def.max(0));
    let mlvl_f = f64::from(mlvl.max(1));
    let clvl_f = f64::from(clvl.max(1));
    (2.0 * (ar_f / (ar_f + def_f)) * (mlvl_f / (mlvl_f + clvl_f))).clamp(0.05, 0.95)
}

/// Skill-based defense % bonus from Holy Shield (Paladin), Cold Armors (Sorceress),
/// or Defiance / Chilling Armor proc (Act 2 Merc).
#[inline]
pub(crate) fn skill_defense_pct(
    class: CharClass,
    skills: i32,
    def_skill: i32,
    hs_slvl: i32,
    hs_def_pct: i32,
    item_defiance_lvl: i32,
    c: &BuildConstraints,
) -> i32 {
    let cold_armor = c
        .skills
        .caster()
        .map_or((0, 0), |m| (m.cold_armor_kind, m.cold_armor_base_lvl));
    match class {
        CharClass::Paladin => {
            let hs = if hs_slvl > 0 { hs_def_pct } else { 0 };
            let def_aura = if item_defiance_lvl > 0 {
                70 + 10 * (item_defiance_lvl - 1)
            } else {
                0
            };
            hs + def_aura
        }
        CharClass::Sorceress if cold_armor.1 > 0 || def_skill > 0 => {
            let ca_slvl = (cold_armor.1 + skills + def_skill).max(1);
            match cold_armor.0 {
                1 => 30 + 5 * (ca_slvl - 1),
                2 => 45 + 6 * (ca_slvl - 1),
                3 => 60 + 9 * (ca_slvl - 1),
                _ => 0,
            }
        }
        CharClass::Act2Merc => {
            let def_aura = if c.skills.defiance_base_lvl() > 0 {
                let def_slvl = (c.skills.defiance_base_lvl() + skills).max(1);
                70 + 10 * (def_slvl - 1)
            } else {
                0
            };
            let chilling_proc = if def_skill > 0 {
                60 + 9 * (def_skill - 1)
            } else {
                0
            };
            def_aura + chilling_proc
        }
        _ => 0,
    }
}

/// Compute shield block, Holy Shield, and FBR metrics for a loadout.
pub(crate) fn compute_shield_block_info(
    has_shield: bool,
    gear: Stats,
    total_dex: i32,
    hs_bonus: i32,
    c: &BuildConstraints,
) -> ShieldBlockInfo {
    let class = c.character.char_class;
    let gear_block_pct = gear.block_pct;
    let gear_fbr = gear.fbr;
    let char_level = c.character.char_level;
    let holy_shield_base_lvl = c.skills.holy_shield_base_lvl();
    let defiance_base_lvl = c.skills.defiance_base_lvl();
    if !has_shield {
        return ShieldBlockInfo::default();
    }
    let (hs_slvl, hs_def_pct, hs_block) = compute_holy_shield(
        class,
        has_shield,
        holy_shield_base_lvl,
        defiance_base_lvl,
        hs_bonus,
    );
    let shield_block = (gear_block_pct + class.class_block_bonus() + hs_block).max(0);
    let block_pct = compute_block_pct(shield_block, total_dex, char_level);
    let fbr = gear_fbr.max(0);
    let (fbr_bp, fbr_frames) = class.fbr_bp_and_frames(fbr, hs_slvl > 0);
    ShieldBlockInfo {
        hs_slvl,
        hs_def_pct,
        hs_block,
        shield_block,
        block_pct,
        fbr,
        fbr_bp,
        fbr_frames,
    }
}

#[cfg(test)]
pub(crate) fn eval_build_summary(
    gear: Stats,
    all_sk_non_wep: i32,
    hand: HandWeapon,
    has_shield: bool,
    charms: &[&CharmSpec],
    c: &BuildConstraints,
) -> EvalSummary {
    eval_build_summary_with_reqs(gear, all_sk_non_wep, hand, has_shield, charms, (0, 0), c)
}

pub(crate) fn eval_build_summary_with_reqs(
    gear: Stats,
    all_sk_non_wep: i32,
    hand: HandWeapon,
    has_shield: bool,
    charms: &[&CharmSpec],
    reqs: (i32, i32),
    c: &BuildConstraints,
) -> EvalSummary {
    let mut charm_all_skills = 0i32;
    let mut charm_skills = 0i32;
    let mut charm_action_skills = 0i32;
    let mut charm_aura_skills = 0i32;
    let mut charm_str = 0i32;
    let mut charm_dex = 0i32;
    let mut charm_fhr = 0i32;
    let mut charm_frw = 0i32;
    let mut charm_mf = 0i32;
    let mut charm_fr = 0i32;
    let mut charm_lr = 0i32;
    let mut charm_cr = 0i32;
    let mut charm_pr = 0i32;
    let mut charm_life = 0i32;
    let mut charm_mana = 0i32;
    let mut charm_vit = 0i32;
    let mut charm_ene = 0i32;
    let mut charm_ar = 0i32;
    let mut charm_flat_phys_2x = Half::ZERO;
    let mut charm_flat_fire_2x = Half::ZERO;
    let mut charm_flat_elem_2x = Half::ZERO;
    let mut charm_psn_dps_2x = Half::ZERO;
    let mut charm_cold_sunder = false;
    for ch in charms {
        charm_all_skills += ch.all_skills;
        charm_skills += ch.general_skills();
        charm_action_skills += ch.action_skills;
        charm_aura_skills += ch.aura_skills;
        charm_str += ch.str_bonus;
        charm_dex += ch.dex_bonus;
        charm_fhr += ch.fhr;
        charm_frw += ch.frw;
        charm_mf += ch.mf;
        charm_fr += ch.fr;
        charm_lr += ch.lr;
        charm_cr += ch.cr;
        charm_pr += ch.pr;
        charm_life += ch.life;
        charm_mana += ch.mana;
        charm_vit += ch.vit;
        charm_ene += ch.ene;
        charm_ar += ch.ar;
        charm_flat_phys_2x += ch.flat_phys_2x;
        charm_flat_fire_2x += ch.flat_fire_2x;
        charm_flat_elem_2x += ch.flat_elem_2x;
        charm_psn_dps_2x += ch.psn_dps_2x;
        charm_cold_sunder |= ch.cold_sunder;
    }
    let charm_class_skills = charm_skills - charm_all_skills;

    let skills = gear.total_skills() + charm_skills;
    let aura_skill_bonus = gear.aura_skill_bonus + charm_aura_skills;
    let fcr = gear.fcr;
    let fhr = gear.fhr + charm_fhr;
    let frw = gear.frw + charm_frw;
    let mf = gear.mf + charm_mf;

    let base_ele_res =
        c.character.base_ele_res() + c.skills.aura_ele_res(skills + aura_skill_bonus);
    let fr_raw = base_ele_res + gear.fr + charm_fr;
    let lr_raw = base_ele_res + gear.lr + charm_lr;
    let cr_raw = base_ele_res + gear.cr + charm_cr;
    let pr_raw = c.character.base_hell_res + gear.pr + charm_pr;

    let class = c.character.char_class;
    let (blizz_base_lvl, blizz_syn_pts, cm_base_lvl) =
        c.skills.caster().map_or((0, 0, 0), |caster| {
            (
                caster.blizz_base_lvl,
                caster.blizz_syn_pts,
                caster.cm_base_lvl,
            )
        });
    let (holy_shield_base_lvl, defiance_base_lvl) = (
        c.skills.holy_shield_base_lvl(),
        c.skills.defiance_base_lvl(),
    );

    let hs_bonus = skills
        + gear.def_skill
        + if class == CharClass::Paladin {
            charm_action_skills
        } else {
            0
        };
    let (_, _, pre_hs_block) = compute_holy_shield(
        class,
        has_shield,
        holy_shield_base_lvl,
        defiance_base_lvl,
        hs_bonus,
    );
    let pre_shield_block = if has_shield {
        (gear.block_pct + class.class_block_bonus() + pre_hs_block).max(0)
    } else {
        0
    };

    let (eff_base_str, eff_base_dex, eff_base_life, respec_feasible, alloc_vit, alloc_ene) =
        if c.character.is_respec() {
            let bonus_str = gear.str_bonus + charm_str;
            let bonus_dex = gear.dex_bonus + charm_dex;
            let inv_str = (reqs.0 - (c.character.start_str + bonus_str)).max(0);
            let inv_dex_gear = (reqs.1 - (c.character.start_dex + bonus_dex)).max(0);
            let (block_ok, inv_dex_block) = if c.min_block > 0 {
                if !has_shield {
                    (false, 0)
                } else if let Some(min_tdex) =
                    min_dex_for_block(c.min_block, pre_shield_block, c.character.char_level)
                {
                    (
                        true,
                        (min_tdex - (c.character.start_dex + bonus_dex)).max(0),
                    )
                } else {
                    (false, 0)
                }
            } else {
                (true, 0)
            };
            let inv_dex = inv_dex_gear.max(inv_dex_block);
            let remaining = c.character.respec_stat_budget - inv_str - inv_dex;
            let feasible = block_ok && remaining >= 0;
            let inv_vit = remaining.max(0);
            (
                c.character.start_str + inv_str,
                c.character.start_dex + inv_dex,
                c.character.zero_vit_life + class.life_per_vit(inv_vit),
                feasible,
                c.character.start_vit + inv_vit,
                c.character.start_ene,
            )
        } else {
            (
                c.character.base_str,
                c.character.base_dex,
                c.character.base_life,
                true,
                0,
                0,
            )
        };

    let vit_life = class.life_per_vit(gear.vit + charm_vit);
    let ene_mana = class.mana_per_ene(gear.ene + charm_ene);

    let bo_able_life = eff_base_life + gear.life + charm_life;
    let bo_able_mana = c.character.base_mana + gear.mana + charm_mana;
    let life_no_bo = (f64::from(bo_able_life) * (1.0 + f64::from(gear.pct_life) / 100.0)) as i32
        + vit_life
        + gear.life_per_lvl;
    let (bo_lvl, life_bo, gear_life_bo, mana_bo) = if c.character.use_bo {
        let bo_lvl = c.character.bo_base_bonus + all_sk_non_wep + charm_all_skills;
        let bo_pct = 32 + 3 * bo_lvl;
        let life_bo = (f64::from(bo_able_life) * (1.0 + f64::from(bo_pct + gear.pct_life) / 100.0))
            as i32
            + vit_life
            + gear.life_per_lvl;
        let gear_life_bo = (f64::from(eff_base_life + gear.life)
            * (1.0 + f64::from(bo_pct + gear.pct_life) / 100.0)) as i32
            + class.life_per_vit(gear.vit)
            + gear.life_per_lvl;
        let mana_bo = (f64::from(bo_able_mana) * (1.0 + f64::from(bo_pct + gear.pct_mana) / 100.0))
            as i32
            + ene_mana
            + gear.mana_per_lvl;
        (bo_lvl, life_bo, gear_life_bo, mana_bo)
    } else {
        let gear_life_no_bo = (f64::from(eff_base_life + gear.life)
            * (1.0 + f64::from(gear.pct_life) / 100.0)) as i32
            + class.life_per_vit(gear.vit)
            + gear.life_per_lvl;
        let mana_no_bo = (f64::from(bo_able_mana) * (1.0 + f64::from(gear.pct_mana) / 100.0))
            as i32
            + ene_mana
            + gear.mana_per_lvl;
        (0, life_no_bo, gear_life_no_bo, mana_no_bo)
    };

    let (_, blizz_avg_base, cm_pierce) = if class.has_blizzard_calc() {
        let blizz_eff = if blizz_base_lvl > 0 || gear.blizz_skills > 0 {
            skills + gear.blizz_skills
        } else {
            0
        };
        let cm_eff = if cm_base_lvl > 0 || gear.cm_skills > 0 {
            skills + gear.cm_skills
        } else {
            0
        };
        blizzard_damage_split(
            blizz_eff,
            blizz_base_lvl,
            blizz_syn_pts,
            cm_eff,
            cm_base_lvl,
        )
    } else {
        (0.0, 0.0, 0)
    };
    let blizz_avg = blizz_avg_base * (1.0 + f64::from(gear.cold_dmg_pct.max(0)) / 100.0);
    let (cap_fr, cap_lr, cap_cr, cap_pr) = res_caps(gear, c);
    let offense = c.offense;
    let action_skill_bonus = gear.action_skill_bonus + charm_action_skills;
    let total_dex = eff_base_dex + gear.dex_bonus + charm_dex;
    let combined_ar_stats = Stats {
        all_skills: gear.all_skills + charm_all_skills,
        class_skills: gear.class_skills + charm_class_skills,
        action_skill_bonus,
        aura_skill_bonus,
        def_skill: gear.def_skill
            + if offense.is_melee_dps() {
                charm_action_skills
            } else {
                0
            },
        str_bonus: eff_base_str + gear.str_bonus + charm_str,
        dex_bonus: total_dex,
        fhr,
        ar: gear.ar + charm_ar,
        flat_phys_2x: if offense == OffenseProfile::Smite {
            gear.flat_phys_2x
        } else {
            gear.flat_phys_2x + charm_flat_phys_2x
        },
        flat_fire_2x: gear.flat_fire_2x + charm_flat_fire_2x,
        flat_elem_2x: gear.flat_elem_2x + charm_flat_elem_2x,
        psn_dps_2x: gear.psn_dps_2x + charm_psn_dps_2x,
        cold_sunder: gear.cold_sunder.max(i32::from(charm_cold_sunder)),
        ..gear
    };
    let DpsBreakdown {
        eff_dps: dps,
        raw_dps,
        phys_dps,
        land_rate,
        total_ar: ar,
        cth_pct: cth,
        ias_bp,
        display_frames: ias_frames,
        last_frames: ias_last_frames,
        used_zeal,
    } = if offense.uses_dps_tables(c) {
        offense.compute_dps_detailed(hand, combined_ar_stats, c)
    } else if offense.uses_caster_dps(c) {
        let (bp, frames) = offense.attack_speed(hand.wclass, hand.wsm, gear.ias);
        DpsBreakdown {
            eff_dps: offense.compute_caster_dps(combined_ar_stats, c),
            ias_bp: bp,
            display_frames: frames,
            ..Default::default()
        }
    } else {
        let (bp, frames) = offense.attack_speed(hand.wclass, hand.wsm, gear.ias);
        DpsBreakdown {
            ias_bp: bp,
            display_frames: frames,
            used_zeal: offense == OffenseProfile::Zeal && hand.can_zeal,
            ..Default::default()
        }
    };

    let base_def = (c.character.base_defense + gear.defense + total_dex.max(0) / 4).max(0);
    let shield_info = compute_shield_block_info(has_shield, gear, total_dex, hs_bonus, c);
    let skill_def_pct = skill_defense_pct(
        class,
        skills,
        gear.def_skill,
        shield_info.hs_slvl,
        shield_info.hs_def_pct,
        gear.item_defiance_lvl,
        c,
    );
    let net_def_pct =
        (100 + i64::from(skill_def_pct) + i64::from(c.character.enemy_def_pct)).max(0);
    let defense = ((i64::from(base_def) * net_def_pct) / 100) as i32;
    let enemy_cth = if c.target.target_ar > 0 {
        (enemy_hit_prob(
            defense,
            c.target.target_ar,
            c.target.target_lvl,
            c.character.char_level,
        ) * 100.0)
            .round() as i32
    } else {
        0
    };
    let hs_active = shield_info.hs_slvl > 0;
    let (block_pct, fbr, fbr_bp, fbr_frames) = (
        shield_info.block_pct,
        shield_info.fbr,
        shield_info.fbr_bp,
        shield_info.fbr_frames,
    );

    EvalSummary {
        skills,
        broad_skills: gear.all_skills + charm_all_skills + gear.full_class_skills,
        primary_skill_bonus: gear.primary_skill,
        action_skill_bonus,
        aura_skill_bonus,
        dps,
        used_zeal,
        blizz_skills: gear.blizz_skills,
        blizz_avg,
        cm_pierce,
        fcr,
        fcr_bp: bp_tier(fcr, class.fcr_bps()),
        fhr,
        fhr_bp: bp_tier(fhr, class.fhr_bps()),
        frw,
        ias: gear.ias,
        ias_bp,
        ias_frames,
        ias_last_frames,
        cb: gear.cb,
        ow: gear.ow,
        cbf: gear.cbf > 0,
        slow_target_pct: gear.slow_target_pct.clamp(0, 100),
        pdr_pct: (c.character.base_pdr_pct + gear.pdr_pct).min(HARD_MAX_PDR_PCT),
        fire_abs_pct: gear.fire_abs_pct.min(HARD_MAX_FIRE_ABS_PCT),
        dr_flat: gear.dr_flat,
        mdr: gear.mdr,
        aura_mask: gear.aura_mask,
        gear_flags: gear.gear_flags,
        life_leech: gear.life_leech,
        ctc_lifetap_pct: gear.ctc_lifetap_pct,
        mf,
        fr: fr_raw.min(cap_fr),
        fr_raw,
        max_fr: cap_fr,
        lr: lr_raw.min(cap_lr),
        lr_raw,
        max_lr: cap_lr,
        cr: cr_raw.min(cap_cr),
        cr_raw,
        max_cr: cap_cr,
        pr: pr_raw.min(cap_pr),
        pr_raw,
        max_pr: cap_pr,
        life_no_bo,
        life_bo,
        gear_life_bo,
        mana_bo,
        bo_lvl,
        charm_slots: charms.iter().map(|ch| ch.size).sum(),
        gear_defense: gear.defense,
        defense,
        skill_def_pct,
        enemy_cth,
        shield_block: shield_info.shield_block,
        block_pct,
        fbr,
        fbr_bp,
        fbr_frames,
        has_shield,
        hs_active,
        respec_feasible,
        alloc_str: eff_base_str,
        alloc_dex: eff_base_dex,
        alloc_vit,
        alloc_ene,
        gear_str: gear.str_bonus,
        gear_dex: gear.dex_bonus,
        charm_str,
        charm_dex,
        respec_stat_budget: c.character.respec_stat_budget,
        belt_slots: gear.belt_slots,
        ar,
        cth,
        raw_dps,
        phys_dps,
        land_rate,
        leech_hps: if offense == OffenseProfile::Smite {
            0.0
        } else {
            phys_dps
                * (f64::from(gear.life_leech.max(0)) / 100.0)
                * (f64::from(c.target.leech_eff_pct.max(0)) / 100.0)
        },
        regen_hps: c
            .skills
            .prayer_heal_hps(skills + aura_skill_bonus, gear.aura_mask),
    }
}

pub(crate) fn eval_build_core(
    items: &[&ItemSpec],
    charms: &[&CharmSpec],
    c: &BuildConstraints,
    evaluated_candidates: usize,
) -> BuildResult {
    let (gear, all_sk_non_wep, reqs) = compute_effective_gear_stats_and_reqs(items);
    let hand = equipped_hand_weapon(items);
    let has_shield = items
        .iter()
        .any(|it| it.slot == Slot::Shield && !it.is_empty());
    eval_build_summary_with_reqs(gear, all_sk_non_wep, hand, has_shield, charms, reqs, c)
        .into_result(items, charms, evaluated_candidates)
}

pub fn evaluate_build_core(
    items: &[ItemSpec],
    charms: &[CharmSpec],
    c: &BuildConstraints,
) -> Result<BuildResult, EngineError> {
    c.validate()?;
    let item_refs: Vec<&ItemSpec> = items.iter().collect();
    let charm_refs: Vec<&CharmSpec> = charms.iter().collect();
    Ok(eval_build_core(&item_refs, &charm_refs, c, 1))
}

#[cfg(test)]
mod tests;
