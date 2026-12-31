use crate::dps::{HandWeapon, OffenseProfile};
use crate::eval::{
    EvalSummary, base_res_caps, bp_tier, compute_block_pct, compute_holy_shield, enemy_hit_prob,
    res_caps, skill_defense_pct,
};
use crate::stats::Stats;
use crate::types::{
    BuildConstraints, CharClass, HARD_MAX_PDR_PCT, LkSurvivalProfile, MfSpeedRoute, SearchMode,
    gear_flag,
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
    pub(crate) fn ub_prefix2(primary: i32, secondary: i32) -> Self {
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
        || (!char_class.is_merc() && (gear_flags & gear_flag::TELEPORT) != 0)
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
    let pre = MfSpeedUbPrecomp::new(fcr_ub, gear_flags_ub, c);
    pre.finalize(pre.eval_raw(mf_ub, dps_ub, frw_ub))
}

/// Loop-invariant precomputation for repeated [`mf_speed_score_ub`] evaluations
/// sharing the same `(fcr, gear_flags, c)` (e.g., over a charm Pareto frontier).
#[derive(Clone, Copy)]
pub(crate) struct MfSpeedUbPrecomp {
    t_fixed: f64,
    t_walk_ref: f64,
    t_tele_ref_3: f64,
    t_tele_cast: f64,
    hp: f64,
    has_tele: bool,
}

impl MfSpeedUbPrecomp {
    #[inline]
    pub(crate) fn new(fcr_ub: i32, gear_flags_ub: u32, c: &BuildConstraints) -> Self {
        let route = c.effective_mf_route();
        let t_fixed = f64::from(route.t_fixed_ms.max(0)) / 1000.0;
        let t_walk_ref = f64::from(route.t_walk_ms.max(0)) / 1000.0;
        let t_tele_ref = f64::from(route.t_tele_ms.max(0)) / 1000.0;
        let has_tele = has_teleport(gear_flags_ub, c.character.char_class);
        let t_tele_cast = if has_tele {
            let ref_f = f64::from(route.tele_ref_frames.max(1));
            let cast_f = f64::from(cast_frames_for(fcr_ub, c.character.char_class));
            t_tele_ref * (cast_f / ref_f)
        } else {
            f64::INFINITY
        };
        let hp = f64::from(route.total_hp.max(0));
        Self {
            t_fixed,
            t_walk_ref,
            t_tele_ref_3: t_tele_ref * 3.0,
            t_tele_cast,
            hp,
            has_tele,
        }
    }

    /// Evaluate the unrounded `mf_speed_score_ub` value (`0.0` if `t` is non-finite).
    #[inline]
    pub(crate) fn eval_raw(self, mf_ub: i32, dps_ub: f64, frw_ub: i32) -> f64 {
        let walk_speed_mult = 1.0 + (2.0 / 3.0) * f64::from(effective_frw(frw_ub)) / 100.0;
        let inv_walk = 1.0 / walk_speed_mult;
        let t_walk = self.t_walk_ref * inv_walk;
        let walk_tele_t = self.t_tele_ref_3 * inv_walk;
        let t_tele = if self.has_tele {
            self.t_tele_cast.min(walk_tele_t)
        } else {
            walk_tele_t
        };
        let dps = dps_ub.max(0.0);
        let t_kill = if self.hp <= 0.0 {
            0.0
        } else if dps <= 0.0 {
            return 0.0;
        } else {
            self.hp / dps
        };
        let t = (self.t_fixed + t_walk + t_tele + t_kill).max(0.001);
        if !t.is_finite() {
            return 0.0;
        }
        let mf_mult = 1.0 + f64::from(effective_unique_mf(mf_ub)) / 100.0;
        mf_mult * (3600.0 / t) * 100.0
    }

    #[inline]
    pub(crate) fn finalize(self, raw: f64) -> i32 {
        if raw.is_finite() {
            raw.clamp(0.0, f64::from(i32::MAX)).ceil() as i32
        } else {
            i32::MAX
        }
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

/// Post-mitigation physical hit damage in exact D2R order: flat DR before %PDR
/// (%PDR clamped to `[0, 50]`, minus `amp_penalty` such as `100` for Amplify Damage).
#[inline]
#[must_use]
pub fn lk_post_mitigation_dmg(raw: f64, dr_flat: i32, pdr_pct: i32, amp_penalty: i32) -> f64 {
    let net_pdr = pdr_pct.clamp(0, HARD_MAX_PDR_PCT) - amp_penalty;
    ((raw - f64::from(dr_flat.max(0))) * (1.0 - f64::from(net_pdr) / 100.0)).max(0.0)
}

/// Exact D2R hit-recovery stun probability for a uniform physical hit in `[dmin, dmax]`.
///
/// Uses the raw damage interval before flat DR so clamping negative post-mitigation rolls to `0`
/// cannot distort the tail probability above `life_bo / 12`.
/// Note: D2R has a deterministic stun threshold at `>= 1/12` max life (modeled here) and a
/// probabilistic partial-stun band between `1/16` and `1/12` max life (not modeled here).
#[inline]
#[must_use]
pub fn lk_stun_prob(dmin: i32, dmax: i32, life_bo: i32, dr_flat: i32, pdr_pct: i32) -> f64 {
    if life_bo <= 0 {
        return 1.0;
    }
    let dlo_raw = f64::from(dmin);
    let dhi_raw = f64::from(dmax.max(dmin));
    let dr = f64::from(dr_flat.max(0));
    let mult = 1.0 - f64::from(pdr_pct.clamp(0, HARD_MAX_PDR_PCT)) / 100.0;
    let dlo = ((dlo_raw - dr) * mult).max(0.0);
    let dhi = ((dhi_raw - dr) * mult).max(0.0);
    let thr = f64::from(life_bo) / 12.0;
    if dhi < thr {
        0.0
    } else if dlo >= thr || (dhi_raw - dlo_raw).abs() < f64::EPSILON {
        1.0
    } else {
        let raw_thr = dr + thr / mult;
        ((dhi_raw - raw_thr) / (dhi_raw - dlo_raw)).clamp(0.0, 1.0)
    }
}

/// Detailed Lower Kurast survival metrics shared by scoring and report formatting.
#[derive(Clone, Debug, PartialEq)]
pub struct LkMetrics {
    pub stun_threshold: f64,
    pub stun_probs: Vec<(String, f64)>,
    pub avg_stun_frames: f64,
    pub ehp_raw: f64,
    pub fanat_es_htd: f64,
    pub might_amp_htd: f64,
}

#[inline]
pub(crate) fn lk_ehp_score_from_raw(ehp_raw: f64, round_up: bool) -> i32 {
    let clamped = ehp_raw.clamp(0.0, 2_000_000_000.0);
    if round_up {
        clamped.ceil() as i32
    } else {
        clamped.floor() as i32
    }
}

#[inline]
pub(crate) fn lk_stun_score_from_frames(avg_stun_frames: f64, round_up: bool) -> i32 {
    let scaled = (avg_stun_frames.max(0.0) * 10_000.0).clamp(0.0, 1_000_000.0);
    let pen = if round_up {
        scaled.floor() as i32
    } else {
        scaled.ceil() as i32
    };
    1_000_000 - pen
}

/// Allocation-free core LK physics returning `(ehp_raw, avg_stun_frames, fanat_es_htd, might_amp_htd)`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn lk_ehp_and_stun_raw(
    life_bo: i32,
    dr_flat: i32,
    pdr_pct: i32,
    def: i32,
    block_pct: i32,
    fhr: i32,
    clvl: i32,
    class: CharClass,
    profile: &LkSurvivalProfile,
) -> (f64, f64, f64, f64) {
    if profile.monsters.is_empty() {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let life = f64::from(life_bo.max(0));
    let block_mult = 1.0 - f64::from(block_pct.clamp(0, 75)) / 100.0;
    let fhr_frames = f64::from(class.fhr_bp_and_frames(fhr).1);

    let mut stun_sum = 0.0;
    let mut heavy_count = 0usize;
    let mut heavy_raw_sum = 0.0;
    let mut heavy_hit_prob_sum = 0.0;
    let has_heavy = profile.monsters.iter().any(|m| m.is_heavy);

    for m in &profile.monsters {
        let p_hit = enemy_hit_prob(def, m.ar, m.mlvl, clvl);
        let p_stun = lk_stun_prob(m.min_dmg, m.max_dmg, life_bo, dr_flat, pdr_pct);
        stun_sum += p_hit * block_mult * p_stun * fhr_frames;
        if !has_heavy || m.is_heavy {
            heavy_count += 1;
            heavy_raw_sum += f64::from(m.min_dmg + m.max_dmg.max(m.min_dmg)) / 2.0;
            heavy_hit_prob_sum += p_hit * block_mult;
        }
    }
    let avg_stun_frames = stun_sum / profile.monsters.len() as f64;

    let n_heavy = heavy_count.max(1) as f64;
    let avg_raw_heavy = heavy_raw_sum / n_heavy;
    let avg_hit_prob_heavy = (heavy_hit_prob_sum / n_heavy).max(0.05 * 0.25);

    let fanat_raw = avg_raw_heavy * (f64::from(profile.fanat_es_dmg_mult_pct.max(1)) / 100.0);
    let fanat_post = lk_post_mitigation_dmg(fanat_raw, dr_flat, pdr_pct, 0);
    let fanat_htd = life / fanat_post.max(1.0);
    let fanat_ehp = life * fanat_raw / (avg_hit_prob_heavy * fanat_post.max(1.0));

    let ma_raw = avg_raw_heavy * (f64::from(profile.might_amp_dmg_mult_pct.max(1)) / 100.0);
    let ma_post = lk_post_mitigation_dmg(ma_raw, dr_flat, pdr_pct, profile.might_amp_res_penalty);
    let ma_htd = life / ma_post.max(1.0);
    let ma_ehp = life * ma_raw / (avg_hit_prob_heavy * ma_post.max(1.0));

    let ehp_raw = 0.5 * (fanat_ehp + ma_ehp);
    (ehp_raw, avg_stun_frames, fanat_htd, ma_htd)
}

/// Compute full Lower Kurast survival metrics for reporting and tests.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn lk_metrics(
    life_bo: i32,
    dr_flat: i32,
    pdr_pct: i32,
    def: i32,
    block_pct: i32,
    fhr: i32,
    clvl: i32,
    class: CharClass,
    profile: &LkSurvivalProfile,
) -> LkMetrics {
    let (ehp_raw, avg_stun_frames, fanat_es_htd, might_amp_htd) = lk_ehp_and_stun_raw(
        life_bo, dr_flat, pdr_pct, def, block_pct, fhr, clvl, class, profile,
    );
    let stun_probs = profile
        .monsters
        .iter()
        .map(|m| {
            (
                m.name.clone(),
                lk_stun_prob(m.min_dmg, m.max_dmg, life_bo, dr_flat, pdr_pct),
            )
        })
        .collect();
    LkMetrics {
        stun_threshold: f64::from(life_bo.max(0)) / 12.0,
        stun_probs,
        avg_stun_frames,
        ehp_raw,
        fanat_es_htd,
        might_amp_htd,
    }
}

/// Sound upper bound on `(defense, block_pct)` reachable from `ub_ch`.
pub(crate) fn lk_defense_and_block_ub(
    ub_ch: Stats,
    has_shield: bool,
    c: &BuildConstraints,
) -> (i32, i32) {
    let class = c.character.char_class;
    let total_dex = ub_ch.dex_bonus.max(0);
    let base_def = (c.character.base_defense + ub_ch.defense + total_dex / 4).max(0);
    let skills = ub_ch.total_skills();
    let hs_bonus = skills
        + ub_ch.def_skill
        + if class == CharClass::Paladin {
            ub_ch.action_skill_bonus
        } else {
            0
        };
    let (hs_slvl, hs_def_pct, hs_block) = compute_holy_shield(
        class,
        has_shield,
        c.skills.holy_shield_base_lvl(),
        c.skills.defiance_base_lvl(),
        hs_bonus,
    );
    let skill_def = skill_defense_pct(
        class,
        skills,
        ub_ch.def_skill,
        hs_slvl,
        hs_def_pct,
        ub_ch.item_defiance_lvl,
        c,
    );
    let net_def_pct = (100 + i64::from(skill_def) + i64::from(c.character.enemy_def_pct)).max(0);
    let def_ub = ((i64::from(base_def) * net_def_pct) / 100) as i32;
    let block_ub = if has_shield {
        let shield_block = (ub_ch.block_pct + class.class_block_bonus() + hs_block).max(0);
        compute_block_pct(shield_block, total_dex, c.character.char_level)
    } else {
        0
    };
    (def_ub, block_ub)
}

pub(crate) fn life_bo_upper_bound(ub_ch: Stats, max_inv_vit: i32, c: &BuildConstraints) -> i32 {
    let eff_base_life = c.character.eff_base_life(max_inv_vit);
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

/// Physics-based survival score (`EHP * sustain * FHR * 100`) for Act 2 Mercenary / tank presets.
///
/// Models incoming physical DPS (`enemy_hit_prob(defense)`, DR flat, PDR%, Amp/Decrep curse uptime
/// mitigated by Curse Length Reduction `clr_pct`, and effective attack slow), incoming elemental
/// DPS (weighted resistances up to `max_res` + MDR), Life, smooth sustain (`leech_hps` + Prayer
/// `regen_hps`), and FHR recovery frames. CBF is already factored into `leech_hps` via the chill
/// attack-rate multiplier in `dps.rs` and is not double-counted here.
///
/// Effective combined curse length reduction fraction in `[0.0, 0.98]`.
///
/// D2R Fade reduces initial curse duration at application (`fade_clr_pct`), while Cleansing
/// pulses every 2s reducing remaining duration (`dm34(30, 90)%`). Combining sequentially keeps
/// Cure (Lv1, 39%) + Fade (79%) = 87.2% distinct from Plague (Lv15, 77%) + Fade (79%) = 95.2%.
#[inline]
pub(crate) fn effective_clr_fraction(fade_clr_pct: i32, cleansing_lvl: i32) -> f64 {
    let fade = f64::from(fade_clr_pct.clamp(0, 90)) / 100.0;
    let cleanse = if cleansing_lvl > 0 {
        let pct = 30 + (60 * ((110 * cleansing_lvl) / (cleansing_lvl + 6))) / 100;
        f64::from(pct.clamp(0, 90)) / 100.0
    } else {
        0.0
    };
    (1.0 - (1.0 - fade) * (1.0 - cleanse)).clamp(0.0, 0.98)
}

/// Strictly monotone non-decreasing in all defensive/sustain inputs so B&B upper bounds are sound.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct MercSurvivalInputs {
    pub life_bo: i32,
    pub defense: i32,
    pub pdr_pct: i32,
    pub clr_pct: i32,
    pub cleansing_lvl: i32,
    pub dr_flat: i32,
    pub mdr: i32,
    pub res: [i32; 4],
    /// Uncapped raw resists (`[fr_raw, lr_raw, cr_raw, pr_raw]`) used to model Conviction /
    /// Lower Resist overcap. Defaults to `None` (falls back to `res`).
    pub res_raw: Option<[i32; 4]>,
    pub leech_hps: f64,
    pub regen_hps: f64,
    pub fhr_frames: i32,
    pub slow_target_pct: i32,
    pub aura_slow_pct: i32,
    pub ctc_decrep_pct: i32,
    /// Negative-encoded (`<= 0`) sum of competing on-hit/attack CtC curse percentages that
    /// overwrite Decrepify (e.g. `-4` for 4% CtC Amplify Damage). Stored `<= 0` so `Stats`
    /// dominance (`>=`) and B&B `max_each` upper bounds stay sound.
    pub ctc_curse_overwrite_penalty: i32,
    pub has_sanctuary: bool,
    pub taunt_slvl: i32,
    pub battle_cry_slvl: i32,
}

#[inline]
pub(crate) fn merc_survival_score(
    inp: MercSurvivalInputs,
    c: &BuildConstraints,
    ceil: bool,
) -> i32 {
    const CURSE_UPTIME: f64 = 0.25;
    const AVG_CURSE_PDR_PENALTY: f64 = 0.75; // average of Amp (-100%) and Decrep (-50%)
    const CONV_UPTIME: f64 = 0.12;
    const CONV_PENALTY: i32 = 80; // Hell Lv10-11 unique Conviction (-75..-80 F/L/C; 0 Poison)
    const LR_UPTIME: f64 = 0.10;
    const LR_PENALTY: i32 = 55; // Hell Oblivion Knight Lv10 Lower Resist (-55 all)
    const BASE_PHYS_DPS: f64 = 450.0;
    const BASE_ELE_DPS: f64 = 300.0;

    let eff_ar = if c.target.target_ar > 0 {
        c.target.target_ar
    } else {
        7_020
    };
    let eff_mlvl = c.target.target_lvl.max(1);
    let p_hit = enemy_hit_prob(inp.defense, eff_ar, eff_mlvl, c.character.char_level);
    let pdr = f64::from(inp.pdr_pct.clamp(0, HARD_MAX_PDR_PCT)) / 100.0;
    let clr = effective_clr_fraction(inp.clr_pct, inp.cleansing_lvl);
    let m_dr = (1.0 - f64::from(inp.dr_flat.max(0)) / 160.0).max(0.2);

    // Renewal-process steady-state Decrepify uptime: T_dur / (T_dur + 1 / (rate * p))
    // = (p * K) / (1 + p * K), with K = 45 (4.5 hits/s * ~10s duration; Lv15 Lawbringer is 12.4s).
    // When competing non-Decrepify curses proc at rate `p_other`, total curse uptime is
    // `((p_dec + p_other) * K) / (1 + (p_dec + p_other) * K)` and Decrepify holds share
    // `p_dec / (p_dec + p_other)`, simplifying to `(p_dec * K) / (1 + (p_dec + p_other) * K)`.
    // Monotone non-decreasing in `ctc_decrep_pct` and `ctc_curse_overwrite_penalty` (<= 0).
    let is_boss = c.target.target_type == crate::types::TargetType::Boss;
    let p_dec = f64::from(inp.ctc_decrep_pct.clamp(0, 100)) / 100.0;
    let p_other = f64::from(
        inp.ctc_curse_overwrite_penalty
            .saturating_neg()
            .clamp(0, 100),
    ) / 100.0;
    let u_dec = if p_dec > 0.0 {
        let pk = p_dec * 45.0;
        pk / (1.0 + (p_dec + p_other) * 45.0)
    } else {
        0.0
    };

    // Curse-slot enemy damage reduction: Decrepify (-50%) vs Taunt (Trash only) vs Battle Cry.
    // Taking max avoids double-counting the shared curse slot and stays strictly monotone.
    let dec_dmg_red = 0.50 * u_dec;
    let taunt_dmg_red =
        if c.target.target_type == crate::types::TargetType::Trash && inp.taunt_slvl > 0 {
            let raw_pct = (5 + 2 * (inp.taunt_slvl - 1)).clamp(0, 65);
            0.40 * f64::from(raw_pct) / 100.0
        } else {
            0.0
        };
    let bc_dmg_red = if inp.battle_cry_slvl > 0 {
        let raw_pct = (25 + (inp.battle_cry_slvl - 1)).clamp(0, 50);
        0.50 * f64::from(raw_pct) / 100.0
    } else {
        0.0
    };
    let m_curse_dmg = (1.0 - dec_dmg_red.max(taunt_dmg_red).max(bc_dmg_red)).max(0.45);

    // Sanctuary periodic Undead knockback (every 2s) interrupts Undead attacks on the ~1/3
    // Undead share of non-boss Hell packs.
    let m_sanctuary = if inp.has_sanctuary && !is_boss {
        1.0 - 0.65 * (1.0 / 3.0)
    } else {
        1.0
    };

    let base_slow = c.target.target_type.effective_attack_slow_pct(
        inp.slow_target_pct,
        inp.aura_slow_pct,
        c.target.targets,
    );
    let eff_slow = (base_slow + 50.0 * u_dec).clamp(0.0, 85.0);
    let m_slow = (1.0 - eff_slow / 100.0).max(0.15);
    let d_phys_base = BASE_PHYS_DPS * p_hit * m_dr * m_curse_dmg * m_sanctuary * m_slow;
    let d_phys_norm = d_phys_base * (1.0 - pdr);
    let d_phys_amp = d_phys_base * (1.0 - pdr + AVG_CURSE_PDR_PENALTY);

    let weights = if c.ignore_pr {
        [0.40, 0.40, 0.20, 0.0]
    } else {
        [0.35, 0.35, 0.20, 0.10]
    };
    let raw_res = inp.res_raw.unwrap_or(inp.res);
    let m_mdr = (1.0 - f64::from(inp.mdr.max(0)) / 100.0).max(0.3);
    let ele_dps = |pen: [i32; 4]| -> f64 {
        let mut m_ele = 0.0f64;
        for i in 0..4 {
            if weights[i] > 0.0 {
                // `min(raw - pen, min(raw, cap)) == min(raw - pen, cap)` for all `pen >= 0`.
                let r_eff = raw_res[i]
                    .saturating_sub(pen[i])
                    .min(inp.res[i])
                    .clamp(-100, 95);
                m_ele += weights[i] * (1.0 - f64::from(r_eff) / 100.0);
            }
        }
        BASE_ELE_DPS * m_ele * m_mdr
    };
    let d_ele_norm = ele_dps([0; 4]);
    let d_ele_conv = ele_dps([CONV_PENALTY, CONV_PENALTY, CONV_PENALTY, 0]);
    let d_ele_lr = ele_dps([LR_PENALTY; 4]);

    let native_regen =
        c.character.char_class.extra_native_regen_per_sec() * f64::from(inp.life_bo.max(0));
    let s_regen = 1.5 * (inp.regen_hps.max(0.0) + native_regen);
    let s_norm = inp.leech_hps.max(0.0) + s_regen;
    // Half of physical curse uptime is Decrepify halving attack speed & leech -> 0.75x avg leech.
    let s_cursed = inp.leech_hps.max(0.0) * 0.75 + s_regen;

    // 4-regime expected hazard rate (Normal, Amp/Decrep, Conviction aura, Lower Resist curse).
    // Conviction is an aura (unreduced by CLR); Amp/Decrep and Lower Resist are curses (reduced by CLR).
    let w_amp = CURSE_UPTIME * (1.0 - clr);
    let w_conv = CONV_UPTIME;
    let w_lr = LR_UPTIME * (1.0 - clr);
    let w_norm = 1.0 - w_amp - w_conv - w_lr;
    let hazard = |d_in: f64, s_eff: f64| -> f64 {
        let d = d_in.max(1.0);
        let m_sus = 1.0 + 2.0 * (s_eff / (s_eff + d));
        d / m_sus
    };
    let h = w_norm * hazard(d_phys_norm + d_ele_norm, s_norm)
        + w_amp * hazard(d_phys_amp + d_ele_norm, s_cursed)
        + w_conv * hazard(d_phys_norm + d_ele_conv, s_norm)
        + w_lr * hazard(d_phys_norm + d_ele_lr, s_norm);
    let fhr_f = f64::from(inp.fhr_frames.clamp(1, 20));
    let m_fhr = 1.0 / (1.0 + 0.015 * (fhr_f - 5.0));
    let raw = (f64::from(inp.life_bo.max(0)) / h) * m_fhr * 100.0;
    if ceil {
        raw.ceil() as i32
    } else {
        raw.floor() as i32
    }
}

#[inline]
pub(crate) fn uber_ref_defense(skill_def_pct: i32, c: &BuildConstraints) -> i32 {
    const UBER_REF_BASE_DEF: i64 = 1200;
    let net_def_pct =
        (100 + i64::from(skill_def_pct) + i64::from(c.character.enemy_def_pct)).max(0);
    ((UBER_REF_BASE_DEF * net_def_pct) / 100) as i32
}

#[inline]
pub(crate) fn uber_ref_defense_and_block_ub(
    ub_ch: Stats,
    has_shield: bool,
    c: &BuildConstraints,
) -> (i32, i32) {
    let class = c.character.char_class;
    let skills = ub_ch.total_skills();
    let hs_bonus = skills + ub_ch.def_skill + ub_ch.action_skill_bonus;
    let (hs_slvl, hs_def_pct, hs_block) = compute_holy_shield(
        class,
        has_shield,
        c.skills.holy_shield_base_lvl(),
        c.skills.defiance_base_lvl(),
        hs_bonus,
    );
    let skill_def_pct = skill_defense_pct(
        class,
        skills,
        ub_ch.def_skill,
        hs_slvl,
        hs_def_pct,
        ub_ch.item_defiance_lvl,
        c,
    );
    let def_ub = uber_ref_defense(skill_def_pct, c);
    let block_ub = if has_shield {
        let total_dex = ub_ch.dex_bonus.max(0);
        let shield_block = (ub_ch.block_pct + class.class_block_bonus() + hs_block).max(0);
        compute_block_pct(shield_block, total_dex, c.character.char_level)
    } else {
        0
    };
    (def_ub, block_ub)
}

#[inline]
pub(crate) fn uses_uber_death_cost(c: &BuildConstraints) -> bool {
    !c.character.char_class.is_merc()
        && c.no_life_tap_override
        && c.target.target_hp > 0
        && c.offense.uses_dps_tables(c)
}

/// Physical + poison Uber boss (e.g. Uber Lilith / `uberandariel`): deals physical + poison
/// damage rather than Fire/Lightning/Cold spell bursts.
#[inline]
pub(crate) fn is_phys_poison_uber(c: &BuildConstraints) -> bool {
    uber_ele_res_weights(c) == (0, 0, 0)
}

/// Whether the Uber boss casts point-blank PrimeBolt (Uber Mephisto), even if self-Conviction
/// cancels his Conviction aura (`enemy_def_pct == 0`).
#[inline]
pub(crate) fn uber_has_prime_bolt(c: &BuildConstraints) -> bool {
    match c.target.uber_boss {
        crate::types::UberBossProfile::Mephisto => true,
        crate::types::UberBossProfile::Lilith
        | crate::types::UberBossProfile::Diablo
        | crate::types::UberBossProfile::Baal => false,
        crate::types::UberBossProfile::Auto => c.character.enemy_def_pct < 0,
    }
}

/// Integer percentage weights `(w_light, w_cold, w_fire)` for Uber elemental spell bursts
/// (summing to 100 for elemental bosses, or `(0, 0, 0)` for physical+poison bosses like Lilith).
#[inline]
pub(crate) fn uber_ele_res_weights(c: &BuildConstraints) -> (i32, i32, i32) {
    match c.target.uber_boss {
        crate::types::UberBossProfile::Mephisto => (60, 25, 15),
        crate::types::UberBossProfile::Lilith => (0, 0, 0),
        crate::types::UberBossProfile::Diablo => (45, 0, 55),
        crate::types::UberBossProfile::Baal => (40, 35, 25),
        crate::types::UberBossProfile::Auto => {
            if c.character.enemy_def_pct < 0 {
                (60, 25, 15)
            } else if !c.ignore_pr && c.min_pr >= 75 {
                (0, 0, 0)
            } else {
                (45, 25, 30)
            }
        }
    }
}

/// Sound greedy LP upper bound on `(fr, lr, cr)` for [`uber_effective_dps`] given base
/// resistances, per-axis charm UBs, a joint total elemental charm-res UB
/// (`sum_{ch} (fr+ + lr+ + cr+)`), and per-axis caps.
///
/// Since `m_res` is linear in `(fr, lr, cr)` on `[-100, cap]` with weights from
/// [`uber_ele_res_weights`], allocating `add_total_ub` to the highest-weighted axis first is
/// exact (and for Mephisto, `w_light = 60` is strictly highest so `lr` is always allocated first,
/// keeping `e_deaths_pb` sound as well).
#[inline]
pub(crate) fn uber_ele_res_ub(
    base: (i32, i32, i32),
    add_ub: (i32, i32, i32),
    add_total_ub: i32,
    caps: (i32, i32, i32),
    c: &BuildConstraints,
) -> (i32, i32, i32) {
    let lo = [
        base.0.max(-100).min(caps.0),
        base.1.max(-100).min(caps.1),
        base.2.max(-100).min(caps.2),
    ];
    let hi = [
        (base.0 + add_ub.0.max(0)).clamp(-100, caps.0).max(lo[0]),
        (base.1 + add_ub.1.max(0)).clamp(-100, caps.1).max(lo[1]),
        (base.2 + add_ub.2.max(0)).clamp(-100, caps.2).max(lo[2]),
    ];
    let (wl, wc, wf) = uber_ele_res_weights(c);
    let weights = [wf, wl, wc];
    let mut order: [usize; 3] = [1, 0, 2]; // LR, FR, CR tiebreak order
    order.sort_by(|&a, &b| weights[b].cmp(&weights[a]));
    let mut rem = add_total_ub.max(0);
    let mut out = lo;
    for idx in order {
        let room = hi[idx] - lo[idx];
        let take = room.min(rem);
        out[idx] += take;
        rem -= take;
    }
    (out[0], out[1], out[2])
}

/// Defensive and sustain parameters for [`uber_effective_dps`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct UberDefense {
    pub ctc_lifetap_pct: i32,
    pub life_bo: i32,
    pub pdr_pct: i32,
    pub defense: i32,
    pub block_pct: i32,
    pub fr: i32,
    pub lr: i32,
    pub cr: i32,
    pub light_abs: (i32, i32),
    pub fhr_frames: i32,
}

/// Death-cost effective DPS (`H0 / TTK_eff`) for Uber fights, penalizing wand-cast time and
/// expected death-recovery time from Life Tap opener/expiry gaps and active-combat burst spikes.
///
/// Monotone non-decreasing in all combat, sustain, and defensive inputs.
pub(crate) fn uber_effective_dps(
    dps_combat: f64,
    phys_dps: f64,
    land_rate: f64,
    def: UberDefense,
    c: &BuildConstraints,
) -> f64 {
    let UberDefense {
        ctc_lifetap_pct,
        life_bo,
        pdr_pct,
        defense,
        block_pct,
        fr,
        lr,
        cr,
        light_abs,
        fhr_frames,
    } = def;
    if dps_combat <= 0.0 || c.target.target_hp <= 0 {
        return dps_combat.max(0.0);
    }
    let h0 = f64::from(c.target.target_hp);
    let p_hit = if c.target.target_ar > 0 {
        enemy_hit_prob(
            defense,
            c.target.target_ar,
            c.target.target_lvl,
            c.character.char_level,
        )
    } else {
        0.5
    };
    let b = f64::from(block_pct.clamp(0, 75)) / 100.0;
    let pdr = f64::from(pdr_pct.clamp(0, HARD_MAX_PDR_PCT)) / 100.0;
    let m_phys_act = p_hit * (1.0 - b) * (1.0 - pdr);
    let (wl, wc, wf) = uber_ele_res_weights(c);
    let ele_burst = if wl == 0 && wc == 0 && wf == 0 {
        0.0
    } else {
        let m_res = (f64::from(wl) / 100.0) * (1.0 - f64::from(lr.clamp(-100, 95)) / 100.0)
            + (f64::from(wc) / 100.0) * (1.0 - f64::from(cr.clamp(-100, 95)) / 100.0)
            + (f64::from(wf) / 100.0) * (1.0 - f64::from(fr.clamp(-100, 95)) / 100.0);
        1100.0 * m_res
    };
    let d_burst_act = (2.0 * (880.0 * m_phys_act + ele_burst)).max(1.0);
    let life = f64::from(life_bo.max(0));
    // MC-calibrated stun/block recovery uptime inflation: baseline block/hit-recovery overhead
    // (~1.25x) plus FHR frame penalty scaled by incoming burst-to-life severity (in D2R, hits
    // below 1/12 max HP do not trigger hit recovery). Clamped to [0.15, 1.0] so FHR remains
    // strictly monotone while high-Life/Res/PDR builds pay less FHR tax.
    let hit_ratio = if life > 0.0 {
        (d_burst_act / life).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let fhr_scale = (hit_ratio / 0.28).clamp(0.15, 1.0);
    let fhr_mult = 1.25 + 0.015 * fhr_scale * f64::from(fhr_frames.clamp(1, 15));
    let ttk_combat = (h0 / dps_combat) * fhr_mult;
    let lt_hps = 0.5 * phys_dps.max(0.0);
    // All setups precast a Lv4 Life Tap wand at safe range (1.5s cast, 23.2s duration / ~21.2s
    // effective after ~2s walk-in). Fights finishing within 21.2s never see wand expiry (so CtC
    // Life Tap adds no speed/sustain bonus on short kills); once a fight runs past 21.2s, each
    // 23.2s cycle costs a 1.6s mid-fight wand swap (matching `uber_mc::WAND_SWAP_FRAMES`, ramped
    // smoothly over the first 1.6s past expiry so kills finishing <1.6s after expiry aren't forced
    // to swap), while the MC-calibrated swap death-risk term scales smoothly with
    // `(ttk - 21.2) / 23.2` unless CtC refreshes during the active swing window (`21.2 / fhr_mult`).
    let rem_after_wand = (ttk_combat - 21.2).max(0.0);
    let full_recasts = (rem_after_wand / 23.2).floor();
    let tail_after_wand = rem_after_wand - full_recasts * 23.2;
    let n_recast_time = full_recasts + (tail_after_wand / 1.6).clamp(0.0, 1.0);
    let n_recast_risk = rem_after_wand / 23.2;
    // Capped Life Tap recovery factors in [0, 1): leech cannot overheal above max life,
    // while low physical DPS erodes steady-state HP between bursts and slows post-swap recovery.
    // Squared-ratio Gaussian tail calibrated against frame-level Uber Mephisto Monte Carlo.
    let (t_wand_loss, e_deaths_gap) = if rem_after_wand > 0.0 {
        let p_drop = if ctc_lifetap_pct <= 0 {
            1.0
        } else if ctc_lifetap_pct >= 100 {
            0.0
        } else {
            let p_lt = f64::from(ctc_lifetap_pct) / 100.0;
            let active_swings = ((21.2 / fhr_mult) * land_rate).max(1.0);
            (1.0 - p_lt).powf(active_swings)
        };
        let n_gap = n_recast_risk * p_drop;
        let e_gap = if n_gap > 0.0 {
            // A 1H Life Tap wand keeps the swap shield + Holy Shield (near-full block, matching MC).
            let b_swap = (b - 0.05).max(0.0);
            let m_phys_swap = p_hit * (1.0 - b_swap) * (1.0 - pdr);
            let d_burst_swap = (2.0 * (880.0 * m_phys_swap + ele_burst)).max(1.0);
            let rec_gap = lt_hps / (lt_hps + d_burst_swap);
            let z_gap = (life * rec_gap) / d_burst_swap;
            n_gap * (-2.2 * z_gap * z_gap).exp()
        } else {
            0.0
        };
        (1.5 + 1.6 * n_recast_time * p_drop, e_gap)
    } else {
        (1.5, 0.0)
    };
    let rec_sustain = lt_hps / (lt_hps + 0.75 * d_burst_act);
    let z_sustain = (life * rec_sustain) / d_burst_act;
    // Gaussian core captures catastrophic sustain collapse; the small `(1 - rec_sustain)^2`
    // linear-in-z tail captures rare multi-hit melee-crit attrition on low-phys builds at high
    // elemental res without distorting high-leech setups.
    let deficit_frac = 1.0 - rec_sustain;
    let e_deaths_sustain = (ttk_combat / 2.0)
        * ((-5.0 * z_sustain * z_sustain).exp()
            + 0.35 * deficit_frac * deficit_frac * (-1.8 * z_sustain).exp());
    let e_deaths_pb = if uber_has_prime_bolt(c) {
        // Uber Mephisto Hell slvl 27 PrimeBolt (29 bolts, 1-482 light/bolt, forward cone 8-24 bolts).
        // Calibrated against D2R-verified Uber MC: captures 1-frame deletion risk across 50%-95% LR,
        // Life pools, and Lightning Absorb (Thundergod's Vigor / Wisp Projector).
        // Across ~16 sequential bolts in a volley, bolt 1 at full HP gets 1x absorb while bolts
        // 2..16 heal before damage (2x net), averaging ~1.9x effective absorb per bolt.
        let lr_mult = 1.0 - f64::from(lr.clamp(-100, 95)) / 100.0;
        let abs_pct_mult = 1.0 - 1.9 * (f64::from(light_abs.0.clamp(0, 40)) / 100.0);
        let d_bolt =
            (241.5 * lr_mult * abs_pct_mult - 1.9 * f64::from(light_abs.1.max(0))).max(0.0);
        if d_bolt <= 0.0 {
            0.0
        } else {
            let d_pb_mean = 16.0 * d_bolt;
            // Use steady-state combat HP (`life * rec_pb`) so low-phys CB sticks (e.g.
            // Kingslayer) that cannot top off via Life Tap between bursts pay the PrimeBolt
            // deletion risk observed in MC, while high-phys Grief stays near full HP (~97%).
            let rec_pb = lt_hps / (lt_hps + 0.35 * d_burst_act);
            let life_pb = life * rec_pb;
            let z_pb = (life_pb - d_pb_mean) / (0.28 * d_pb_mean);
            // Bounded strictly decreasing tail in (0, 1), continuous at z_pb = 0 (p_pb = 0.5).
            let p_pb = if z_pb >= 0.0 {
                0.5 * (-0.58 * z_pb * z_pb).exp()
            } else {
                1.0 - 0.5 * (-0.58 * z_pb * z_pb).exp()
            };
            let n_pb = 0.3125 * ttk_combat;
            n_pb * p_pb
        }
    } else {
        0.0
    };
    // Realistic Uber Tristram death recovery cost: corpse run + town rebuff (Fade/BO) + Mephisto
    // healing back to full HP (~2.5 minutes per death).
    const UBER_DEATH_COST_SECS: f64 = 150.0;
    let ttk_eff = ttk_combat
        + t_wand_loss
        + (e_deaths_gap + e_deaths_sustain + e_deaths_pb) * UBER_DEATH_COST_SECS;
    h0 / ttk_eff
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
        let off = if offense.has_dps_model(c) {
            let eff_dps =
                if matches!(self, Self::Leveling | Self::LevelingRes) && uses_uber_death_cost(c) {
                    uber_effective_dps(
                        sum.dps,
                        sum.phys_dps,
                        sum.land_rate,
                        UberDefense {
                            ctc_lifetap_pct: sum.ctc_lifetap_pct,
                            life_bo: sum.life_bo,
                            pdr_pct: sum.pdr_pct,
                            defense: uber_ref_defense(sum.skill_def_pct, c),
                            block_pct: sum.block_pct,
                            fr: sum.fr,
                            lr: sum.lr,
                            cr: sum.cr,
                            light_abs: (sum.light_abs_pct, sum.light_abs_flat),
                            fhr_frames: c.character.char_class.fhr_bp_and_frames(sum.fhr).1,
                        },
                        c,
                    )
                } else {
                    sum.dps
                };
            OffenseProfile::dps_score(eff_dps)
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
                if offense.has_dps_model(c) {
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
                            sum.pr.min(pr_target),
                            sum.life_bo,
                            sum.mana_bo,
                            sum.belt_slots,
                            sum.broad_skills,
                            sum.gear_defense,
                            sum.pr,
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
            Self::MaxLife => {
                if c.min_dps > 0 && offense.has_dps_model(c) {
                    BuildScore {
                        primary: sum.life_bo,
                        secondary: sum.dps.floor() as i32,
                        tertiary: sum.skills,
                        tiebreakers: [
                            sum.mana_bo,
                            sum.fhr_bp,
                            eff_fcr_bp,
                            sum.belt_slots,
                            sum.broad_skills,
                            sum.gear_defense,
                            pr_score,
                            0,
                        ],
                        locality: 0,
                    }
                } else {
                    BuildScore {
                        primary: sum.life_bo,
                        secondary: sum.skills,
                        tertiary: sum.mana_bo,
                        tiebreakers: [
                            sum.fhr_bp,
                            eff_fcr_bp,
                            sum.belt_slots,
                            sum.broad_skills,
                            sum.gear_defense,
                            pr_score,
                            0,
                            0,
                        ],
                        locality: 0,
                    }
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
            Self::Lk => {
                let (ehp_raw, avg_stun_frames, _, _) = lk_ehp_and_stun_raw(
                    sum.life_bo,
                    sum.dr_flat,
                    sum.pdr_pct,
                    sum.defense,
                    sum.block_pct,
                    sum.fhr,
                    c.character.char_level,
                    c.character.char_class,
                    c.effective_lk_profile(),
                );
                BuildScore {
                    primary: lk_ehp_score_from_raw(ehp_raw, false),
                    secondary: lk_stun_score_from_frames(avg_stun_frames, false),
                    tertiary: sum.mana_bo,
                    tiebreakers: [
                        pr_score,
                        sum.frw,
                        sum.belt_slots,
                        sum.broad_skills,
                        sum.gear_defense,
                        0,
                        0,
                        0,
                    ],
                    locality: 0,
                }
            }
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
                let fhr_frames = c.character.char_class.fhr_bp_and_frames(sum.fhr).1;
                let taunt_slvl = if c.skills.taunt_base_lvl() > 0 {
                    c.skills.taunt_base_lvl() + sum.skills
                } else {
                    0
                };
                let battle_cry_slvl = if c.skills.battle_cry_base_lvl() > 0 {
                    c.skills.battle_cry_base_lvl() + sum.skills
                } else {
                    0
                };
                let surv = merc_survival_score(
                    MercSurvivalInputs {
                        life_bo: sum.life_bo,
                        defense: sum.defense,
                        pdr_pct: sum.pdr_pct,
                        clr_pct: sum.clr_pct,
                        cleansing_lvl: sum.cleansing_lvl,
                        dr_flat: sum.dr_flat,
                        mdr: sum.mdr,
                        res: [sum.fr, sum.lr, sum.cr, sum.pr],
                        res_raw: Some([sum.fr_raw, sum.lr_raw, sum.cr_raw, sum.pr_raw]),
                        leech_hps: sum.leech_hps,
                        regen_hps: sum.regen_hps,
                        fhr_frames,
                        slow_target_pct: sum.slow_target_pct,
                        aura_slow_pct: aura_slow,
                        ctc_decrep_pct: sum.ctc_decrep_pct,
                        ctc_curse_overwrite_penalty: sum.ctc_curse_overwrite_penalty,
                        has_sanctuary: sum.has_sanctuary,
                        taunt_slvl,
                        battle_cry_slvl,
                    },
                    c,
                    false,
                );
                BuildScore {
                    primary: surv,
                    secondary: off,
                    tertiary: sum.life_bo,
                    tiebreakers: [
                        res_sum,
                        sum.fhr_bp,
                        sum.defense,
                        sum.pdr_pct,
                        sum.clr_pct,
                        sum.broad_skills,
                        sum.gear_defense,
                        0,
                    ],
                    locality: 0,
                }
            }
        }
    }

    /// Sound upper bound on `self.score(..)` for any build reachable from `ub_ch`.
    /// Unbounded trailing slots are set to `i32::MAX` so `ub_score < cutoff` is exact.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn score_upper_bound(
        self,
        ub_ch: Stats,
        hand: Option<HandWeapon>,
        max_hand_ub: (i32, f64),
        caps: (i32, i32, i32, i32),
        max_inv_vit: i32,
        uber_res_ub: Option<(i32, i32, i32)>,
        c: &BuildConstraints,
    ) -> BuildScore {
        let (max_hand_ub_dps, max_hand_ub_phys_dps) = max_hand_ub;
        let ub_ch = ub_ch.with_aura_ele_res(&c.skills);
        let offense = c.offense;
        let has_aura = c.skills.has_aura();
        let level_ub = || {
            let eff_primary_ub = ub_ch.primary_power_skills_for(offense, has_aura);
            let life_ub = life_bo_upper_bound(ub_ch, max_inv_vit, c);
            let off_ub = if offense.uses_dps_tables(c) {
                hand.map_or(max_hand_ub_dps, |hw| {
                    if uses_uber_death_cost(c) {
                        let det = offense.compute_dps_detailed(hw, ub_ch, c);
                        let (def_ub, block_ub) = uber_ref_defense_and_block_ub(ub_ch, true, c);
                        let ub_pdr = ub_ch.pdr_pct.clamp(0, HARD_MAX_PDR_PCT);
                        let (ufr, ulr, ucr) = uber_res_ub.unwrap_or((
                            ub_ch.fr.min(caps.0),
                            ub_ch.lr.min(caps.1),
                            ub_ch.cr.min(caps.2),
                        ));
                        let eff_dps_ub = uber_effective_dps(
                            det.eff_dps,
                            det.phys_dps,
                            det.land_rate,
                            UberDefense {
                                ctc_lifetap_pct: ub_ch.ctc_lifetap_pct,
                                life_bo: life_ub,
                                pdr_pct: ub_pdr,
                                defense: def_ub,
                                block_pct: block_ub,
                                fr: ufr,
                                lr: ulr,
                                cr: ucr,
                                light_abs: (ub_ch.light_abs_pct, ub_ch.light_abs_flat),
                                fhr_frames: c.character.char_class.fhr_bp_and_frames(ub_ch.fhr).1,
                            },
                            c,
                        );
                        OffenseProfile::dps_score(eff_dps_ub)
                    } else {
                        OffenseProfile::dps_score(offense.compute_dps(hw, ub_ch, c).0)
                    }
                })
            } else if offense.uses_caster_dps(c) {
                OffenseProfile::dps_score(offense.compute_caster_dps(ub_ch, c))
            } else {
                let ub_ias = hand.map_or(ub_ch.ias, |hw| {
                    offense.attack_speed(hw.wclass, hw.wsm, ub_ch.ias).0
                });
                offense.score(eff_primary_ub, ub_ias, ub_ch.cb)
            };
            let res_base = res_base_ub(ub_ch, caps, c);
            let cbf_ub = i32::from(ub_ch.cbf > 0);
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
            Self::MaxLife => {
                let life_ub = life_bo_upper_bound(ub_ch, max_inv_vit, c);
                BuildScore::ub_prefix1(life_ub)
            }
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
            Self::Lk => {
                let life_ub = life_bo_upper_bound(ub_ch, max_inv_vit, c);
                let (def_ub, block_ub) = lk_defense_and_block_ub(ub_ch, true, c);
                let (ehp_ub, avg_stun_lb, _, _) = lk_ehp_and_stun_raw(
                    life_ub,
                    ub_ch.dr_flat.max(0),
                    ub_ch.pdr_pct.clamp(0, HARD_MAX_PDR_PCT),
                    def_ub,
                    block_ub,
                    ub_ch.fhr,
                    c.character.char_level,
                    c.character.char_class,
                    c.effective_lk_profile(),
                );
                BuildScore::ub_prefix2(
                    lk_ehp_score_from_raw(ehp_ub, true),
                    lk_stun_score_from_frames(avg_stun_lb, true),
                )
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
                let life_ub = life_bo_upper_bound(ub_ch, max_inv_vit, c);
                let (def_ub, _) = lk_defense_and_block_ub(ub_ch, true, c);
                let ub_pdr = ub_ch.pdr_pct.clamp(0, HARD_MAX_PDR_PCT);
                let ub_clr = ub_ch.clr_pct.clamp(0, 90);
                let ub_phys_dps = if offense.uses_dps_tables(c) {
                    hand.map_or(max_hand_ub_phys_dps, |hw| {
                        offense.compute_dps_detailed(hw, ub_ch, c).phys_dps
                    })
                } else {
                    0.0
                };
                let ub_leech_hps = if offense == OffenseProfile::Smite {
                    0.0
                } else {
                    ub_phys_dps
                        * (f64::from(ub_ch.life_leech.max(0)) / 100.0)
                        * (f64::from(c.target.leech_eff_pct.max(0)) / 100.0)
                };
                let eff_skills_ub = ub_ch.all_skills + ub_ch.class_skills;
                let eff_aura_ub = eff_skills_ub + ub_ch.aura_skill_bonus;
                let aura_slow_ub = c.skills.aura_slow_pct(eff_aura_ub);
                let regen_hps_ub = c.skills.prayer_heal_hps(eff_aura_ub, ub_ch.aura_mask);
                let fhr_frames_ub = c.character.char_class.fhr_bp_and_frames(ub_ch.fhr).1;
                let taunt_ub = if c.skills.taunt_base_lvl() > 0 {
                    c.skills.taunt_base_lvl() + eff_skills_ub
                } else {
                    0
                };
                let bc_ub = if c.skills.battle_cry_base_lvl() > 0 {
                    c.skills.battle_cry_base_lvl() + eff_skills_ub
                } else {
                    0
                };
                let surv_ub = merc_survival_score(
                    MercSurvivalInputs {
                        life_bo: life_ub,
                        defense: def_ub,
                        pdr_pct: ub_pdr,
                        clr_pct: ub_clr,
                        cleansing_lvl: ub_ch.cleansing_lvl.max(0),
                        dr_flat: ub_ch.dr_flat.max(0),
                        mdr: ub_ch.mdr.max(0),
                        res: [
                            ub_ch.fr.min(caps.0),
                            ub_ch.lr.min(caps.1),
                            ub_ch.cr.min(caps.2),
                            ub_ch.pr.min(caps.3),
                        ],
                        res_raw: Some([ub_ch.fr, ub_ch.lr, ub_ch.cr, ub_ch.pr]),
                        leech_hps: ub_leech_hps,
                        regen_hps: regen_hps_ub,
                        fhr_frames: fhr_frames_ub,
                        slow_target_pct: ub_ch.slow_target_pct,
                        aura_slow_pct: aura_slow_ub,
                        ctc_decrep_pct: ub_ch.ctc_decrep_pct.max(0),
                        ctc_curse_overwrite_penalty: ub_ch.ctc_curse_overwrite_penalty.min(0),
                        has_sanctuary: (ub_ch.aura_mask & crate::types::merc_aura::SANCTUARY) != 0,
                        taunt_slvl: taunt_ub,
                        battle_cry_slvl: bc_ub,
                    },
                    c,
                    true,
                );
                BuildScore::ub_prefix1(surv_ub)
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
            Self::LevelingRes => {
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
                                cold_sunder: leaf.cold_sunder.max(ch.cold_sunder),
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
            Self::Leveling | Self::Lk | Self::MaxLife | Self::Survival => 0,
        }
    }
}

pub(crate) fn score_eval_summary(sum: &EvalSummary, c: &BuildConstraints) -> BuildScore {
    c.mode.score(sum, c)
}

#[cfg(test)]
mod tests;
