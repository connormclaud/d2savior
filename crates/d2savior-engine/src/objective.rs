use crate::dps::{HandWeapon, OffenseProfile};
use crate::eval::{EvalSummary, base_res_caps, bp_tier, res_caps};
use crate::stats::Stats;
use crate::types::{
    BuildConstraints, CharClass, HARD_MAX_PDR_PCT, MfSpeedRoute, SearchMode, TargetType, gear_flag,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct BuildScore {
    pub(crate) primary: i32,
    pub(crate) secondary: i32,
    pub(crate) tertiary: i32,
    pub(crate) tiebreakers: [i32; 8],
    pub(crate) locality: i32,
}

pub type ScoreTuple = (i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32);

impl BuildScore {
    pub(crate) fn without_locality_tuple(self) -> ScoreTuple {
        (
            self.primary,
            self.secondary,
            self.tertiary,
            self.tiebreakers[0],
            self.tiebreakers[1],
            self.tiebreakers[2],
            self.tiebreakers[3],
            self.tiebreakers[4],
            self.tiebreakers[5],
            self.tiebreakers[6],
            self.tiebreakers[7],
        )
    }

    #[inline]
    pub(crate) fn min_sentinel(locality: i32) -> Self {
        Self {
            primary: i32::MIN,
            secondary: i32::MIN,
            tertiary: i32::MIN,
            tiebreakers: [i32::MIN; 8],
            locality,
        }
    }

    #[inline]
    pub(crate) fn top3(self) -> (i32, i32, i32) {
        (self.primary, self.secondary, self.tertiary)
    }

    #[inline]
    fn ub_prefix1(primary: i32) -> Self {
        Self {
            primary,
            secondary: i32::MAX,
            tertiary: i32::MAX,
            tiebreakers: [i32::MAX; 8],
            locality: i32::MAX,
        }
    }

    #[inline]
    fn ub_prefix2(primary: i32, secondary: i32) -> Self {
        Self {
            primary,
            secondary,
            tertiary: i32::MAX,
            tiebreakers: [i32::MAX; 8],
            locality: i32::MAX,
        }
    }

    #[inline]
    fn ub_prefix4(primary: i32, secondary: i32, tertiary: i32, tb0: i32) -> Self {
        Self {
            primary,
            secondary,
            tertiary,
            tiebreakers: [
                tb0,
                i32::MAX,
                i32::MAX,
                i32::MAX,
                i32::MAX,
                i32::MAX,
                i32::MAX,
                i32::MAX,
            ],
            locality: i32::MAX,
        }
    }
}

/// D2R item FRW diminishing-returns effective FRW: `floor(150 * frw / (150 + frw))`.
#[inline]
pub(crate) fn effective_frw(frw: i32) -> i32 {
    if frw <= 0 {
        0
    } else {
        (150 * i64::from(frw) / (150 + i64::from(frw))) as i32
    }
}

/// D2R unique-item MF diminishing-returns effective MF: `floor(250 * mf / (250 + mf))`.
#[inline]
pub(crate) fn effective_unique_mf(mf: i32) -> i32 {
    if mf <= 0 {
        0
    } else {
        (250 * i64::from(mf) / (250 + i64::from(mf))) as i32
    }
}

/// Exact smallest non-negative sheet `mf` whose `effective_unique_mf(mf) >= target_emf`,
/// or `i32::MAX` if `target_emf >= 250`.
#[inline]
pub(crate) fn min_mf_for_effective_mf(target_emf: i32) -> i32 {
    if target_emf <= 0 {
        return 0;
    }
    if target_emf >= 250 {
        return i32::MAX;
    }
    let denom = 250 - target_emf;
    (250 * target_emf + denom - 1) / denom
}

#[inline]
pub(crate) fn has_teleport(gear_flags: u32, char_class: CharClass) -> bool {
    char_class == CharClass::Sorceress
        || (char_class != CharClass::Act2Merc && (gear_flags & gear_flag::TELEPORT) != 0)
}

#[inline]
pub(crate) fn cast_frames_for(fcr: i32, char_class: CharClass) -> i32 {
    match char_class {
        CharClass::Paladin => OffenseProfile::paladin_cast_and_action_frames(fcr).0,
        _ => OffenseProfile::sorc_cast_and_action_frames(fcr).0,
    }
}

/// Expected per-run time in seconds for `route`, incorporating FRW walk speed, Teleport FCR,
/// and kill time (`total_hp / dps`).
///
/// Strictly non-increasing in `dps`, `fcr`, `frw`, and `has_tele`.
#[inline]
pub(crate) fn mf_speed_run_time_secs(
    route: MfSpeedRoute,
    dps: f64,
    fcr: i32,
    frw: i32,
    has_tele: bool,
    char_class: CharClass,
) -> f64 {
    let t_fixed = f64::from(route.t_fixed_ms.max(0)) / 1000.0;
    let t_walk_ref = f64::from(route.t_walk_ms.max(0)) / 1000.0;
    let t_tele_ref = f64::from(route.t_tele_ms.max(0)) / 1000.0;
    let walk_speed_mult = 1.0 + (2.0 / 3.0) * f64::from(effective_frw(frw)) / 100.0;
    let t_walk = t_walk_ref / walk_speed_mult;
    let walk_tele_t = (t_tele_ref * 3.0) / walk_speed_mult;
    let t_tele = if has_tele {
        let ref_f = f64::from(route.tele_ref_frames.max(1));
        let cast_f = f64::from(cast_frames_for(fcr, char_class));
        (t_tele_ref * (cast_f / ref_f)).min(walk_tele_t)
    } else {
        walk_tele_t
    };
    let hp = f64::from(route.total_hp.max(0));
    let t_kill = if hp <= 0.0 {
        0.0
    } else if dps <= 0.0 {
        f64::INFINITY
    } else {
        hp / dps
    };
    (t_fixed + t_walk + t_tele + t_kill).max(0.001)
}

/// Unique-find proxy for `SearchMode::MfSpeed`:
/// `(1 + effective_unique_mf(mf) / 100) * (3600 / run_time_secs)`, scaled by 100.
#[inline]
pub(crate) fn mf_speed_score(
    mf: i32,
    dps: f64,
    fcr: i32,
    frw: i32,
    gear_flags: u32,
    c: &BuildConstraints,
) -> i32 {
    let route = c.effective_mf_route();
    let t = mf_speed_run_time_secs(
        route,
        dps.max(0.0),
        fcr,
        frw,
        has_teleport(gear_flags, c.character.char_class),
        c.character.char_class,
    );
    if !t.is_finite() {
        return 0;
    }
    let mf_mult = 1.0 + f64::from(effective_unique_mf(mf)) / 100.0;
    let raw = mf_mult * (3600.0 / t) * 100.0;
    if raw.is_finite() {
        raw.clamp(0.0, f64::from(i32::MAX)).floor() as i32
    } else {
        i32::MAX
    }
}

/// Sound upper bound on [`mf_speed_score`] for branch-and-bound pruning.
#[inline]
pub(crate) fn mf_speed_score_ub(
    mf_ub: i32,
    dps_ub: f64,
    fcr_ub: i32,
    frw_ub: i32,
    gear_flags_ub: u32,
    c: &BuildConstraints,
) -> i32 {
    let route = c.effective_mf_route();
    let t = mf_speed_run_time_secs(
        route,
        dps_ub.max(0.0),
        fcr_ub,
        frw_ub,
        has_teleport(gear_flags_ub, c.character.char_class),
        c.character.char_class,
    );
    if !t.is_finite() {
        return 0;
    }
    let mf_mult = 1.0 + f64::from(effective_unique_mf(mf_ub)) / 100.0;
    let raw = mf_mult * (3600.0 / t) * 100.0;
    if raw.is_finite() {
        raw.clamp(0.0, f64::from(i32::MAX)).ceil() as i32
    } else {
        i32::MAX
    }
}

/// Exact smallest non-negative sheet `frw` whose `effective_frw(frw) >= target_efrw`,
/// or `i32::MAX` if `target_efrw >= 150`.
#[inline]
pub(crate) fn min_frw_for_effective_frw(target_efrw: i32) -> i32 {
    if target_efrw <= 0 {
        return 0;
    }
    if target_efrw >= 150 {
        return i32::MAX;
    }
    let denom = 150 - target_efrw;
    (150 * target_efrw + denom - 1) / denom
}

fn life_bo_upper_bound(ub_ch: Stats, max_inv_vit: i32, c: &BuildConstraints) -> i32 {
    let eff_base_life = if c.character.is_respec() {
        c.character.zero_vit_life + c.character.char_class.life_per_vit(max_inv_vit.max(0))
    } else {
        c.character.base_life
    };
    let vit_life = c.character.char_class.life_per_vit(ub_ch.vit);
    let bo_able_life = eff_base_life + ub_ch.life;
    if c.character.use_bo {
        let bo_lvl = c.character.bo_base_bonus + ub_ch.all_skills;
        let bo_pct = 32 + 3 * bo_lvl;
        (f64::from(bo_able_life) * (1.0 + f64::from(bo_pct + ub_ch.pct_life) / 100.0)) as i32
            + vit_life
            + ub_ch.life_per_lvl
    } else {
        (f64::from(bo_able_life) * (1.0 + f64::from(ub_ch.pct_life) / 100.0)) as i32
            + vit_life
            + ub_ch.life_per_lvl
    }
}

fn capped_res_sum(
    fr: i32,
    lr: i32,
    cr: i32,
    pr: i32,
    caps: (i32, i32, i32, i32),
    c: &BuildConstraints,
) -> i32 {
    let pr_term = if c.ignore_pr { 0 } else { pr.min(caps.3) };
    fr.min(caps.0) + lr.min(caps.1) + cr.min(caps.2) + pr_term
}

fn res_base_sum(fr: i32, lr: i32, cr: i32, pr: i32, c: &BuildConstraints) -> i32 {
    let bc = base_res_caps(c);
    let pr_term = if c.ignore_pr { 0 } else { pr.min(bc.3) };
    fr.min(bc.0) + lr.min(bc.1) + cr.min(bc.2) + pr_term
}

fn res_base_ub(s: Stats, caps: (i32, i32, i32, i32), c: &BuildConstraints) -> i32 {
    let bc = base_res_caps(c);
    let pr_term = if c.ignore_pr {
        0
    } else {
        s.pr.min(caps.3.min(bc.3))
    };
    s.fr.min(caps.0.min(bc.0)) + s.lr.min(caps.1.min(bc.1)) + s.cr.min(caps.2.min(bc.2)) + pr_term
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub(crate) fn survival_sustain_score(
    pdr_pct: i32,
    leech_hps: f64,
    regen_hps: f64,
    cbf: bool,
    slow_target_pct: i32,
    aura_slow_pct: i32,
    target_type: TargetType,
    targets: i32,
) -> i32 {
    let hps = leech_hps.max(0.0);
    let leech_pts = ((hps / 10.0).floor() as i32).min(20) + if hps >= 30.0 { 10 } else { 0 };
    // Unconditional party-wide Prayer (+ Cleansing / Meditation synergy) regen works even while
    // stunned, moving, or against unleechable targets.
    let regen_pts = ((regen_hps.max(0.0) * 0.75).floor() as i32).min(24);
    let cbf_pts = if cbf { 12 } else { 0 };
    let eff_slow = target_type.effective_attack_slow_pct(slow_target_pct, aura_slow_pct, targets);
    let slow_pts = (eff_slow / 5.0).floor() as i32;
    pdr_pct + leech_pts + regen_pts + cbf_pts + slow_pts
}

impl SearchMode {
    pub(crate) fn score(self, sum: &EvalSummary, c: &BuildConstraints) -> BuildScore {
        let offense = c.offense;
        let has_aura = c.skills.has_aura();
        let eff_primary = if offense.is_melee_dps()
            && (has_aura || sum.action_skill_bonus != 0 || sum.aura_skill_bonus != 0)
        {
            let bonus = if has_aura {
                sum.aura_skill_bonus
            } else {
                sum.action_skill_bonus.max(sum.aura_skill_bonus)
            };
            sum.skills + sum.blizz_skills + sum.primary_skill_bonus + bonus
        } else {
            sum.skills + sum.blizz_skills + sum.primary_skill_bonus
        };
        let pr_score = if c.ignore_pr { 0 } else { sum.pr };
        let res_sum = sum.fr + sum.lr + sum.cr + pr_score;
        let res_base = res_base_sum(sum.fr, sum.lr, sum.cr, sum.pr, c);
        let off = if offense.uses_dps_tables(c) || offense.uses_caster_dps(c) {
            OffenseProfile::dps_bucket(sum.dps)
        } else {
            offense.score(eff_primary, sum.ias_bp, sum.cb)
        };
        let eff_fcr_bp = if offense.uses_fcr() { sum.fcr_bp } else { 0 };
        match self {
            Self::Mf => BuildScore {
                primary: sum.mf,
                secondary: eff_primary,
                tertiary: eff_fcr_bp,
                tiebreakers: [
                    sum.fhr_bp,
                    pr_score,
                    sum.life_bo,
                    sum.belt_slots,
                    sum.broad_skills,
                    sum.gear_defense,
                    0,
                    0,
                ],
                locality: 0,
            },
            Self::MfSpeed => {
                if offense.uses_dps_tables(c) || offense.uses_caster_dps(c) {
                    BuildScore {
                        primary: mf_speed_score(
                            sum.mf,
                            sum.dps,
                            sum.fcr,
                            sum.frw,
                            sum.gear_flags,
                            c,
                        ),
                        secondary: sum.mf,
                        tertiary: sum.dps.floor() as i32,
                        tiebreakers: [
                            sum.life_bo,
                            eff_fcr_bp,
                            sum.fhr_bp,
                            pr_score,
                            sum.belt_slots,
                            sum.broad_skills,
                            sum.gear_defense,
                            0,
                        ],
                        locality: 0,
                    }
                } else {
                    BuildScore {
                        primary: effective_unique_mf(sum.mf),
                        secondary: eff_primary,
                        tertiary: eff_fcr_bp,
                        tiebreakers: [
                            sum.life_bo,
                            sum.fhr_bp,
                            pr_score,
                            sum.belt_slots,
                            sum.broad_skills,
                            sum.gear_defense,
                            0,
                            0,
                        ],
                        locality: 0,
                    }
                }
            }
            Self::Power => {
                let pr_target = base_res_caps(c).3;
                let enforce_pr_cap = !c.ignore_pr && c.min_pr >= pr_target;
                BuildScore {
                    primary: if offense.uses_caster_dps(c) {
                        sum.dps.floor() as i32
                    } else {
                        eff_primary
                    },
                    secondary: sum.skills,
                    tertiary: if enforce_pr_cap {
                        i32::from(sum.pr >= pr_target)
                    } else {
                        0
                    },
                    tiebreakers: if enforce_pr_cap {
                        [
                            sum.pr,
                            sum.life_bo,
                            sum.mana_bo,
                            sum.belt_slots,
                            sum.broad_skills,
                            sum.gear_defense,
                            0,
                            0,
                        ]
                    } else {
                        [
                            sum.life_bo,
                            sum.mana_bo,
                            sum.belt_slots,
                            sum.broad_skills,
                            sum.gear_defense,
                            if c.ignore_pr { 0 } else { sum.pr },
                            0,
                            0,
                        ]
                    },
                    locality: 0,
                }
            }
            Self::MaxRes => BuildScore {
                primary: res_sum,
                secondary: eff_primary,
                tertiary: eff_fcr_bp,
                tiebreakers: [
                    sum.fhr_bp,
                    sum.life_bo,
                    sum.fr_raw + sum.lr_raw + sum.cr_raw + if c.ignore_pr { 0 } else { sum.pr_raw },
                    sum.belt_slots,
                    sum.broad_skills,
                    sum.gear_defense,
                    0,
                    0,
                ],
                locality: 0,
            },
            Self::Speed => BuildScore {
                primary: eff_fcr_bp,
                secondary: effective_frw(sum.frw),
                tertiary: sum.life_bo,
                tiebreakers: [
                    sum.fhr_bp,
                    sum.frw,
                    sum.pdr_pct,
                    pr_score,
                    sum.mana_bo,
                    sum.belt_slots,
                    sum.broad_skills,
                    sum.gear_defense,
                ],
                locality: 0,
            },
            Self::Leveling => BuildScore {
                primary: off,
                secondary: res_base,
                tertiary: i32::from(sum.cbf),
                tiebreakers: if offense == OffenseProfile::Smite {
                    [
                        sum.life_bo,
                        sum.pdr_pct,
                        sum.frw,
                        sum.fhr_bp,
                        res_sum,
                        sum.belt_slots,
                        sum.broad_skills,
                        sum.gear_defense,
                    ]
                } else {
                    [
                        sum.life_bo,
                        sum.frw,
                        res_sum,
                        sum.fhr_bp,
                        eff_fcr_bp,
                        sum.belt_slots,
                        sum.broad_skills,
                        sum.gear_defense,
                    ]
                },
                locality: 0,
            },
            Self::LevelingRes => BuildScore {
                primary: res_base,
                secondary: off,
                tertiary: i32::from(sum.cbf),
                tiebreakers: [
                    sum.life_bo,
                    sum.frw,
                    sum.fhr_bp,
                    eff_fcr_bp,
                    res_sum,
                    sum.belt_slots,
                    sum.broad_skills,
                    sum.gear_defense,
                ],
                locality: 0,
            },
            Self::Survival => {
                let aura_slow = c.skills.aura_slow_pct(sum.skills + sum.aura_skill_bonus);
                let sustain = survival_sustain_score(
                    sum.pdr_pct,
                    sum.leech_hps,
                    sum.regen_hps,
                    sum.cbf,
                    sum.slow_target_pct,
                    aura_slow,
                    c.target.target_type,
                    c.target.targets,
                );
                BuildScore {
                    primary: res_base,
                    secondary: sustain,
                    tertiary: i32::from(sum.cbf),
                    tiebreakers: [
                        sum.life_bo,
                        sum.fhr_bp,
                        off,
                        sum.defense,
                        res_sum,
                        sum.dr_flat + sum.mdr,
                        sum.broad_skills,
                        sum.gear_defense,
                    ],
                    locality: 0,
                }
            }
        }
    }

    /// Sound upper bound on `self.score(..)` for any build reachable from `ub_ch`.
    /// Unbounded trailing slots are set to `i32::MAX` so `ub_score < cutoff` is exact.
    pub(crate) fn score_upper_bound(
        self,
        ub_ch: Stats,
        hand: Option<HandWeapon>,
        max_hand_ub: (i32, f64),
        caps: (i32, i32, i32, i32),
        max_inv_vit: i32,
        c: &BuildConstraints,
    ) -> BuildScore {
        let (max_hand_ub_dps, max_hand_ub_phys_dps) = max_hand_ub;
        let ub_ch = ub_ch.with_aura_ele_res(&c.skills);
        let offense = c.offense;
        let has_aura = c.skills.has_aura();
        let level_ub = || {
            let eff_primary_ub = ub_ch.primary_power_skills_for(offense, has_aura);
            let off_ub = if offense.uses_dps_tables(c) {
                hand.map_or(max_hand_ub_dps, |hw| {
                    OffenseProfile::dps_bucket(offense.compute_dps(hw, ub_ch, c).0)
                })
            } else if offense.uses_caster_dps(c) {
                OffenseProfile::dps_bucket(offense.compute_caster_dps(ub_ch, c))
            } else {
                let ub_ias = hand.map_or(ub_ch.ias, |hw| {
                    offense.attack_speed(hw.wclass, hw.wsm, ub_ch.ias).0
                });
                offense.score(eff_primary_ub, ub_ias, ub_ch.cb)
            };
            let res_base = res_base_ub(ub_ch, caps, c);
            let cbf_ub = i32::from(ub_ch.cbf > 0);
            let life_ub = life_bo_upper_bound(ub_ch, max_inv_vit, c);
            (off_ub, res_base, cbf_ub, life_ub)
        };
        match self {
            Self::Power => {
                let power_ub = if offense.uses_caster_dps(c) {
                    offense.compute_caster_dps(ub_ch, c).floor() as i32
                } else {
                    ub_ch.primary_power_skills_for(offense, has_aura)
                };
                BuildScore::ub_prefix1(power_ub)
            }
            Self::Mf => BuildScore::ub_prefix1(ub_ch.mf),
            Self::MfSpeed => {
                if offense.uses_dps_tables(c) {
                    hand.map_or_else(
                        || BuildScore::ub_prefix1(i32::MAX),
                        |hw| {
                            let ub_dps = offense.compute_dps(hw, ub_ch, c).0;
                            BuildScore::ub_prefix1(mf_speed_score_ub(
                                ub_ch.mf,
                                ub_dps,
                                ub_ch.fcr,
                                ub_ch.frw,
                                ub_ch.gear_flags,
                                c,
                            ))
                        },
                    )
                } else if offense.uses_caster_dps(c) {
                    let ub_dps = offense.compute_caster_dps(ub_ch, c);
                    BuildScore::ub_prefix1(mf_speed_score_ub(
                        ub_ch.mf,
                        ub_dps,
                        ub_ch.fcr,
                        ub_ch.frw,
                        ub_ch.gear_flags,
                        c,
                    ))
                } else {
                    BuildScore::ub_prefix1(effective_unique_mf(ub_ch.mf))
                }
            }
            Self::MaxRes => BuildScore::ub_prefix2(
                capped_res_sum(ub_ch.fr, ub_ch.lr, ub_ch.cr, ub_ch.pr, caps, c),
                ub_ch.primary_power_skills_for(offense, has_aura),
            ),
            Self::Speed => {
                let fcr_bp_ub = if offense.uses_fcr() {
                    bp_tier(ub_ch.fcr, c.character.char_class.fcr_bps())
                } else {
                    0
                };
                BuildScore::ub_prefix2(fcr_bp_ub, effective_frw(ub_ch.frw))
            }
            Self::Leveling => {
                let (off_ub, res_base, cbf_ub, life_ub) = level_ub();
                BuildScore::ub_prefix4(off_ub, res_base, cbf_ub, life_ub)
            }
            Self::LevelingRes => {
                let (off_ub, res_base, cbf_ub, life_ub) = level_ub();
                BuildScore::ub_prefix4(res_base, off_ub, cbf_ub, life_ub)
            }
            Self::Survival => {
                let res_base = res_base_ub(ub_ch, caps, c);
                let ub_pdr = ub_ch.pdr_pct.clamp(0, HARD_MAX_PDR_PCT);
                let ub_phys_dps = if offense.uses_dps_tables(c) {
                    hand.map_or(max_hand_ub_phys_dps, |hw| {
                        offense.compute_dps_detailed(hw, ub_ch, c).phys_dps
                    })
                } else {
                    0.0
                };
                let ub_leech_hps = ub_phys_dps
                    * (f64::from(ub_ch.life_leech.max(0)) / 100.0)
                    * (f64::from(c.target.leech_eff_pct.max(0)) / 100.0);
                let eff_aura_ub = ub_ch.all_skills + ub_ch.class_skills + ub_ch.aura_skill_bonus;
                let aura_slow_ub = c.skills.aura_slow_pct(eff_aura_ub);
                let regen_hps_ub = c.skills.prayer_heal_hps(eff_aura_ub, ub_ch.aura_mask);
                let sustain_ub = survival_sustain_score(
                    ub_pdr,
                    ub_leech_hps,
                    regen_hps_ub,
                    ub_ch.cbf > 0,
                    ub_ch.slow_target_pct,
                    aura_slow_ub,
                    c.target.target_type,
                    c.target.targets,
                );
                let cbf_ub = i32::from(ub_ch.cbf > 0);
                let life_ub = life_bo_upper_bound(ub_ch, max_inv_vit, c);
                BuildScore::ub_prefix4(res_base, sustain_ub, cbf_ub, life_ub)
            }
        }
    }

    /// Lower bound on the charm solver's primary-axis contribution needed to reach `(cut_primary, cut_secondary)`.
    pub(crate) fn min_charm_main_needed(
        self,
        leaf: Stats,
        ch: Stats,
        cut_primary: i32,
        cut_secondary: i32,
        c: &BuildConstraints,
    ) -> i32 {
        let offense = c.offense;
        let leaf = leaf.with_aura_ele_res(&c.skills);
        let extra_salv = if c.skills.has_aura_ele_res() {
            let base_aura = leaf.all_skills + leaf.class_skills + leaf.aura_skill_bonus;
            let ch_aura = ch.all_skills + ch.class_skills + ch.aura_skill_bonus;
            (c.skills.aura_ele_res(base_aura + ch_aura) - c.skills.aura_ele_res(base_aura)).max(0)
        } else {
            0
        };
        match self {
            Self::LevelingRes | Self::Survival => {
                let caps_l = res_caps(leaf, c);
                let cur_sum = res_base_ub(leaf, caps_l, c);
                (cut_primary - cur_sum - 3 * extra_salv).max(0)
            }
            Self::MaxRes => {
                let caps_l = res_caps(leaf, c);
                let cur_sum = capped_res_sum(leaf.fr, leaf.lr, leaf.cr, leaf.pr, caps_l, c);
                (cut_primary - cur_sum - 3 * extra_salv).max(0)
            }
            Self::Mf => (cut_primary - leaf.mf).max(0),
            Self::MfSpeed => {
                if offense.uses_caster_dps(c) && cut_primary > 0 {
                    let ub_dps = offense.compute_caster_dps(leaf.add(ch), c);
                    let route = c.effective_mf_route();
                    let t_min = mf_speed_run_time_secs(
                        route,
                        ub_dps,
                        leaf.fcr + ch.fcr,
                        leaf.frw + ch.frw,
                        has_teleport(leaf.gear_flags | ch.gear_flags, c.character.char_class),
                        c.character.char_class,
                    );
                    if !t_min.is_finite() {
                        return i32::MAX;
                    }
                    let needed_mult = (f64::from(cut_primary) / 100.0) * (t_min / 3600.0);
                    let needed_emf = ((needed_mult - 1.0) * 100.0).floor() as i32 - 1;
                    if needed_emf <= 0 {
                        return 0;
                    }
                    let req_mf = min_mf_for_effective_mf(needed_emf);
                    if req_mf == i32::MAX {
                        i32::MAX
                    } else {
                        (req_mf - leaf.mf).max(0)
                    }
                } else {
                    0
                }
            }
            Self::Speed => {
                let leaf_fcr_bp = if offense.uses_fcr() {
                    bp_tier(leaf.fcr, c.character.char_class.fcr_bps())
                } else {
                    0
                };
                if leaf_fcr_bp > cut_primary {
                    0
                } else if leaf_fcr_bp == cut_primary {
                    let req_frw = min_frw_for_effective_frw(cut_secondary);
                    if req_frw == i32::MAX {
                        i32::MAX
                    } else {
                        (req_frw - leaf.frw).max(0)
                    }
                } else {
                    i32::MAX
                }
            }
            Self::Power => {
                if offense.uses_caster_dps(c) {
                    let max_k = (ch.all_skills
                        + ch.class_skills
                        + ch.action_skill_bonus
                        + ch.aura_skill_bonus)
                        .max(0);
                    (0..=max_k)
                        .find(|&k| {
                            let s = Stats {
                                all_skills: leaf.all_skills + k,
                                ..leaf
                            };
                            offense.compute_caster_dps(s, c).floor() as i32 >= cut_primary
                        })
                        .unwrap_or(max_k + 1)
                } else {
                    let cur_sk = leaf.primary_power_skills_for(offense, c.skills.has_aura());
                    (cut_primary - cur_sk).max(0)
                }
            }
            Self::Leveling => 0,
        }
    }
}

pub(crate) fn score_eval_summary(sum: &EvalSummary, c: &BuildConstraints) -> BuildScore {
    c.mode.score(sum, c)
}

#[cfg(test)]
mod tests;
