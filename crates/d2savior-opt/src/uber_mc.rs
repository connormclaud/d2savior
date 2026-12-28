//! Frame-level Monte Carlo simulator for Uber Mephisto and Uber Lilith Smite/melee encounters.
//!
//! Uses D2R `monstats.txt` (`ubermephisto`, `uberandariel`), `monlvl.txt` (mlvl 110),
//! `DifficultyLevels.txt` (`MonsterSkillBonus = +7` in Hell), and `skills.txt`
//! (`PrimeBolt` slvl 27 / 29 bolts, `PrimeLightning` slvl 13, `MephistoMissile` slvl 12,
//! `MephFrostNova` slvl 8, `Blizzard` slvl 12; `AndrialSpray` & `AndyPoisonBolt` w/ Multiple Shots)
//! plus exact D2R damage/absorb order (`MDR/DR -> Res% -> %Abs -> FlatAbs`) to estimate death
//! rates (with and without Full Rejuvs), 1-frame burst risk, kill causes, and actionable
//! defensive insights.

use std::fmt::Write as _;

use engine::BuildResult;

use crate::paladin::PALADIN_FHR_FRAMES;
use crate::palette::Palette;

const UBER_MEPH_HP: f64 = 655_000.0;
const UBER_MEPH_AR: f64 = 13_064.0;
const UBER_MEPH_LVL: f64 = 110.0;
const UBER_LILITH_HP: f64 = 655_000.0;
const UBER_LILITH_AR: f64 = 30_700.0;
const UBER_LILITH_LVL: f64 = 110.0;
// Hell Uber Lilith (`uberandariel`) poison rates (dmg/frame, 25 fps) and durations (frames):
// Melee A1 (El1 + Poison Enchanted): 1 + 164/256 dmg/f over 450f (18.0s, ~740 total raw)
const LILITH_MELEE_POIS_RATE: f64 = 1.0 + 164.0 / 256.0;
const LILITH_MELEE_POIS_FRAMES: i32 = 450;
// AndrialSpray (Hell): 42-45 phys + 1.0..1.125 dmg/f over 470f (18.8s, ~470-529 total raw)
const LILITH_SPRAY_POIS_MIN: f64 = 1.0;
const LILITH_SPRAY_POIS_MAX: f64 = 1.0 + 32.0 / 256.0;
const LILITH_SPRAY_POIS_FRAMES: i32 = 470;
// AndyPoisonBolt (Hell): 40-42 phys + 1.164..1.289 dmg/f over 870f (34.8s, ~1012-1121 total raw)
const LILITH_BOLT_POIS_MIN: f64 = 1.0 + 42.0 / 256.0;
const LILITH_BOLT_POIS_MAX: f64 = 1.0 + 74.0 / 256.0;
const LILITH_BOLT_POIS_FRAMES: i32 = 870;

/// Target Uber boss encounter for Monte Carlo simulation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UberMcBoss {
    #[default]
    Mephisto,
    Lilith,
}

impl UberMcBoss {
    /// Map a preset `monster_id` (from `monstats.txt`) to its Uber MC boss profile.
    #[must_use]
    pub fn from_monster_id(monster_id: Option<&str>) -> Self {
        match monster_id {
            Some("uberandariel") => Self::Lilith,
            _ => Self::Mephisto,
        }
    }
}
const WAND_LV4_DURATION_FRAMES: i32 = 580; // 23.2s
const WAND_PRECAST_DELAY_FRAMES: i32 = 50; // 2.0s walk-in
const WAND_SWAP_FRAMES: i32 = 40; // 1.6s melee swap
const PROC_LT_LV5_FRAMES: i32 = 640; // 25.6s (Exile Lv5 Life Tap)
const PROC_LT_LV10_FRAMES: i32 = 940; // 37.6s (Dracul's Lv10 Life Tap)
const PROC_LT_LV18_FRAMES: i32 = 1420; // 56.8s (Last Wish Lv18 Life Tap)
const REJUV_REACTION_FRAMES: i32 = 6; // 0.24s human reaction delay
const MAX_REJUVS: i32 = 8;
const DEFAULT_SEED: u64 = 0xD2A5_1337_CAFE_BABE;

/// Fast deterministic SplitMix64 PRNG (zero external dependencies).
#[derive(Clone, Copy)]
struct Rng(u64);

impl Rng {
    const fn new(seed: u64) -> Self {
        Self(seed)
    }

    #[inline]
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform float in `[0.0, 1.0)`.
    #[inline]
    fn f64(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
    }

    /// Uniform integer in `[lo, hi]` inclusive.
    #[inline]
    fn range_i32(&mut self, lo: i32, hi: i32) -> i32 {
        if hi <= lo {
            return lo;
        }
        let span = (hi - lo + 1) as u64;
        lo + (self.next_u64() % span) as i32
    }

    /// Uniform float in `[lo, hi]`.
    #[inline]
    fn range_f64(&mut self, lo: f64, hi: f64) -> f64 {
        lo + self.f64() * (hi - lo)
    }
}

/// Player combat and defensive parameters extracted from a [`BuildResult`] for Uber Mephisto MC.
#[derive(Debug, Clone, Copy)]
pub struct UberMcInput {
    pub char_level: i32,
    pub dps_combat: f64,
    pub phys_dps: f64,
    pub attack_frames: i32,
    pub fhr_frames: i32,
    pub fbr_frames: i32,
    pub ctc_lifetap_pct: i32,
    pub life_bo: i32,
    pub pdr_pct: i32,
    pub dr_flat: i32,
    pub mdr: i32,
    pub defense: i32,
    pub block_pct: i32,
    pub fr: i32,
    pub lr: i32,
    pub cr: i32,
    pub pr: i32,
    pub fire_abs_pct: i32,
    pub light_abs_pct: i32,
    pub light_abs_flat: i32,
    pub cold_abs_pct: i32,
    pub cold_abs_flat: i32,
}

impl UberMcInput {
    /// Extract simulation inputs from an optimizer [`BuildResult`] and character level.
    ///
    /// If `extra_ele_res_penalty < 0` (e.g. `-125` when simulating Uber Mephisto on a preset that
    /// did not already apply Lv20 Conviction), the additional elemental resistance penalty is
    /// applied against `res.{fr,lr,cr}_raw` and re-clamped to `[-100, res.max_*]`.
    #[must_use]
    pub fn from_build_result(
        res: &BuildResult,
        char_level: i32,
        extra_ele_res_penalty: i32,
    ) -> Self {
        let dps_combat = if res.raw_dps > 0.0 {
            res.raw_dps
        } else {
            res.dps
        }
        .max(0.0);
        let attack_frames = res.ias_frames.max(4);
        let fhr_frames = PALADIN_FHR_FRAMES
            .iter()
            .find(|&&(bp, _)| bp == res.fhr_bp)
            .map_or(9, |&(_, f)| f);
        let fbr_frames = if res.fbr_frames > 0 {
            res.fbr_frames
        } else {
            2
        };
        let phys_dps = res.phys_dps.max(0.0);

        let mut ctc_lifetap_pct = 0i32;
        let mut mdr = 0i32;
        let mut light_abs_pct = 0i32;
        let mut light_abs_flat = 0i32;
        let mut cold_abs_pct = 0i32;
        let mut cold_abs_flat = 0i32;
        for it in &res.items {
            ctc_lifetap_pct += it.stats.ctc_lifetap_pct;
            mdr += it.stats.mdr;
            light_abs_pct += it.stats.light_abs_pct;
            light_abs_flat += it.stats.light_abs_flat;
            cold_abs_pct += it.stats.cold_abs_pct;
            cold_abs_flat += it.stats.cold_abs_flat;
        }

        let (fr, lr, cr, defense) = if extra_ele_res_penalty < 0 {
            (
                (res.fr_raw + extra_ele_res_penalty).clamp(-100, res.max_fr.clamp(75, 95)),
                (res.lr_raw + extra_ele_res_penalty).clamp(-100, res.max_lr.clamp(75, 95)),
                (res.cr_raw + extra_ele_res_penalty).clamp(-100, res.max_cr.clamp(75, 95)),
                // Lv20 Conviction also applies -90% additive defense (~20% net reduction w/ HS).
                (res.defense.max(0) * 4) / 5,
            )
        } else {
            (
                res.fr.clamp(-100, 95),
                res.lr.clamp(-100, 95),
                res.cr.clamp(-100, 95),
                res.defense.max(0),
            )
        };

        Self {
            char_level: char_level.max(1),
            dps_combat,
            phys_dps,
            attack_frames,
            fhr_frames,
            fbr_frames,
            ctc_lifetap_pct: ctc_lifetap_pct.clamp(0, 100),
            life_bo: res.life_bo.max(1),
            pdr_pct: res.pdr_pct.clamp(0, 50),
            dr_flat: res.dr_flat.max(0),
            mdr: mdr.max(0),
            defense,
            block_pct: res.block_pct.clamp(0, 75),
            fr,
            lr,
            cr,
            pr: res.pr.clamp(-100, 95),
            fire_abs_pct: res.fire_abs_pct.clamp(0, 40),
            light_abs_pct: light_abs_pct.clamp(0, 40),
            light_abs_flat: light_abs_flat.max(0),
            cold_abs_pct: cold_abs_pct.clamp(0, 40),
            cold_abs_flat: cold_abs_flat.max(0),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DamageSource {
    PrimeBolt,
    PrimeLightning,
    Melee,
    MeleeCrit,
    Cold,
    SkeletonMage,
    PoisonSpray,
    PoisonBolt,
}

/// Summary of one Monte Carlo batch (with or without Full Rejuvs).
#[derive(Debug, Clone)]
pub struct UberMcPassStats {
    pub mean_ttk_s: f64,
    pub death_rate: f64,
    pub one_frame_death_rate: f64,
    pub mean_rejuvs: f64,
    pub wand_recast_rate: f64,
    pub p05_min_hp: i32,
    pub p99_1frame_dmg: i32,
    pub deaths_prime_bolt: usize,
    pub deaths_prime_lightning: usize,
    pub deaths_melee: usize,
    pub deaths_melee_crit: usize,
    pub deaths_cold: usize,
    pub deaths_mages: usize,
    pub deaths_poison_spray: usize,
    pub deaths_poison_bolt: usize,
    pub total_deaths: usize,
}

/// Combined Uber boss Monte Carlo report (no-rejuv + full-rejuv passes + insights).
#[derive(Debug, Clone)]
pub struct UberMcReport {
    pub boss: UberMcBoss,
    pub trials: usize,
    pub mean_ttk_s: f64,
    pub no_rejuv: UberMcPassStats,
    pub with_rejuv: UberMcPassStats,
    pub insights: Vec<String>,
}

#[inline]
fn enemy_hit_prob_for(ar: f64, mlvl: f64, defense: i32, char_level: i32) -> f64 {
    let def = f64::from(defense.max(0));
    let clvl = f64::from(char_level.max(1));
    let p = 2.0 * (ar / (ar + def)) * (mlvl / (mlvl + clvl));
    p.clamp(0.05, 0.95)
}

#[inline]
fn enemy_hit_prob(defense: i32, char_level: i32) -> f64 {
    enemy_hit_prob_for(UBER_MEPH_AR, UBER_MEPH_LVL, defense, char_level)
}

/// Apply exact D2R elemental damage order: `MDR -> Res% -> %Absorb (cap 40%) -> Flat Absorb`.
///
/// In D2R, absorb heals *first* (capped at `max_life`) and then the remaining damage is applied.
#[inline]
fn apply_elem_hit(
    hp: &mut f64,
    max_hp: f64,
    raw_dmg: f64,
    mdr: f64,
    res_pct: i32,
    abs_pct: i32,
    abs_flat: f64,
) -> f64 {
    if *hp <= 0.0 {
        return 0.0;
    }
    let after_mdr = (raw_dmg - mdr).max(0.0);
    let after_res = after_mdr * (1.0 - f64::from(res_pct.clamp(-100, 95)) / 100.0);
    if after_res <= 0.0 {
        return 0.0;
    }
    let abs_frac = f64::from(abs_pct.clamp(0, 40)) / 100.0;
    let pct_healed = after_res * abs_frac;
    let after_pct = after_res - pct_healed;
    let flat_healed = abs_flat.min(after_pct);
    let net_dmg = after_pct - flat_healed;

    let before = *hp;
    *hp = (*hp + pct_healed + flat_healed).min(max_hp);
    *hp -= net_dmg;
    (before - *hp).max(0.0)
}

/// Apply physical hit: `DR flat -> PDR% (cap 50%)`.
#[inline]
fn apply_phys_hit(hp: &mut f64, raw_dmg: f64, dr_flat: f64, pdr_pct: i32) -> f64 {
    if *hp <= 0.0 {
        return 0.0;
    }
    let after_dr = (raw_dmg - dr_flat).max(0.0);
    let net = after_dr * (1.0 - f64::from(pdr_pct.clamp(0, 50)) / 100.0);
    *hp -= net;
    net
}

fn run_mc_pass(inp: &UberMcInput, trials: usize, use_rejuv: bool, seed: u64) -> UberMcPassStats {
    const MAX_TTK_FRAMES: i32 = 15_000; // 10-minute safety cap against degenerate low-DPS inputs
    let n = trials.max(1);
    let mut rng = Rng::new(seed);
    let max_hp = f64::from(inp.life_bo.max(1));
    let attack_frames = inp.attack_frames.max(4);
    let fhr_frames = inp.fhr_frames.clamp(1, 15);
    let fbr_frames = inp.fbr_frames.clamp(1, 12);
    let dps_combat = inp.dps_combat.max(1.0);
    let phys_dps = inp.phys_dps.max(0.0);
    let p_hit = enemy_hit_prob(inp.defense, inp.char_level);
    let blk_full = f64::from(inp.block_pct.clamp(0, 75)) / 100.0;
    // A 1H Life Tap wand keeps the swap shield + active Holy Shield (near-full block).
    let blk_swap = (blk_full - 0.05).max(0.0);
    let p_lt = f64::from(inp.ctc_lifetap_pct.clamp(0, 100)) / 100.0;
    let proc_lt_frames = match inp.ctc_lifetap_pct {
        5 => PROC_LT_LV10_FRAMES,  // Dracul's Grasp (Lv10)
        10 => PROC_LT_LV18_FRAMES, // Last Wish (Lv18)
        _ => PROC_LT_LV5_FRAMES,   // Exile (Lv5) or mixed
    };
    let mdr = f64::from(inp.mdr.max(0));
    let dr_flat = f64::from(inp.dr_flat.max(0));
    let light_abs_flat = f64::from(inp.light_abs_flat.max(0));
    let cold_abs_flat = f64::from(inp.cold_abs_flat.max(0));

    let ttk_frames = (((UBER_MEPH_HP / dps_combat) * 25.0).round() as i32).clamp(1, MAX_TTK_FRAMES);
    let attacks_per_sec = 25.0 / f64::from(attack_frames);
    let heal_per_hit = 0.5 * (phys_dps / attacks_per_sec);

    let mut total_deaths = 0usize;
    let mut one_frame_deaths = 0usize;
    let mut total_rejuvs = 0usize;
    let mut recast_fights = 0usize;
    let mut survived_frames_sum = 0u64;
    let mut survived_count = 0usize;
    let mut deaths_prime_bolt = 0usize;
    let mut deaths_prime_lightning = 0usize;
    let mut deaths_melee = 0usize;
    let mut deaths_cold = 0usize;
    let mut deaths_mages = 0usize;

    let mut min_hps: Vec<i32> = Vec::with_capacity(n);
    let mut max_frame_dmgs: Vec<i32> = Vec::with_capacity(n);

    for _ in 0..n {
        let mut hp = max_hp;
        let mut min_hp = max_hp;
        let mut max_frame_dmg = 0.0f64;
        let mut rem_fight = ttk_frames;

        // All setups precast the Lv4 Life Tap wand at safe range before engaging Uber Mephisto.
        let mut lt_rem = (WAND_LV4_DURATION_FRAMES - WAND_PRECAST_DELAY_FRAMES).max(0);
        let mut swap_rem = 0i32;
        let mut did_recast = false;

        let mut meph_cd = rng.range_i32(1, 20);
        let mut mage_cd = rng.range_i32(8, 22);
        let mut phys_add_cd = rng.range_i32(10, 26);
        let mut smite_cd = attack_frames;
        let mut recovery_rem = 0i32;
        let mut rejuvs_left = if use_rejuv { MAX_REJUVS } else { 0 };
        let mut rejuv_pending = -1i32;
        let mut died = false;

        let trigger_fhr =
            |hit_dmg: f64, rng: &mut Rng, recovery_rem: &mut i32, smite_cd: &mut i32| {
                let prob = if hit_dmg >= max_hp * 0.25 {
                    1.0
                } else if hit_dmg >= max_hp * 0.125 {
                    0.75
                } else if hit_dmg >= max_hp / 16.0 {
                    0.375
                } else {
                    0.0
                };
                if prob > 0.0 && (prob >= 1.0 || rng.f64() < prob) {
                    *recovery_rem = (*recovery_rem).max(fhr_frames);
                    *smite_cd = attack_frames;
                }
            };

        let mut elapsed_frames = 0i32;
        while rem_fight > 0 && elapsed_frames < MAX_TTK_FRAMES * 4 {
            elapsed_frames += 1;
            let mut hp_start_of_frame = hp;
            let mut frame_dmg = 0.0f64;
            let mut last_source = DamageSource::PrimeBolt;

            if lt_rem > 0 {
                lt_rem -= 1;
            }
            if rejuv_pending > 0 {
                rejuv_pending -= 1;
                if rejuv_pending == 0 && rejuvs_left > 0 {
                    hp = max_hp;
                    hp_start_of_frame = hp;
                    rejuvs_left -= 1;
                    total_rejuvs += 1;
                    rejuv_pending = -1;
                }
            }

            if swap_rem > 0 {
                swap_rem -= 1;
                if swap_rem == 0 {
                    lt_rem = WAND_LV4_DURATION_FRAMES;
                }
            } else if lt_rem == 0 {
                swap_rem = WAND_SWAP_FRAMES;
                did_recast = true;
            }

            let cur_blk = if swap_rem > 0 { blk_swap } else { blk_full };

            // Player attack frame (paused during wand swap, FHR hit recovery, or FBR block recovery)
            if recovery_rem > 0 {
                recovery_rem -= 1;
            } else if swap_rem == 0 {
                smite_cd -= 1;
                if smite_cd <= 0 {
                    smite_cd = attack_frames;
                    rem_fight -= attack_frames;
                    if p_lt > 0.0 && rng.f64() < p_lt {
                        lt_rem = lt_rem.max(proc_lt_frames);
                    }
                    if lt_rem > 0 {
                        hp = (hp + heal_per_hit).min(max_hp);
                    }
                }
            }

            // Uber Mephisto AI action (aidel=6 + ~14f anim = 18-22 frames = 0.72-0.88s)
            meph_cd -= 1;
            if meph_cd <= 0 {
                meph_cd = rng.range_i32(18, 22);
                let roll = rng.f64();
                if roll < 0.35 {
                    // Melee A1: 487-572 phys (5% crit 2x), defense + block apply
                    if rng.f64() < p_hit {
                        if rng.f64() < cur_blk {
                            recovery_rem = recovery_rem.max(fbr_frames);
                            smite_cd = attack_frames;
                        } else {
                            let mut raw = rng.range_f64(487.0, 572.0);
                            if rng.f64() < 0.05 {
                                raw *= 2.0;
                            }
                            let dmg = apply_phys_hit(&mut hp, raw, dr_flat, inp.pdr_pct);
                            trigger_fhr(dmg, &mut rng, &mut recovery_rem, &mut smite_cd);
                            frame_dmg += dmg;
                            last_source = DamageSource::Melee;
                        }
                    }
                } else if roll < 0.60 {
                    // PrimeBolt (Hell slvl 27 = 29 bolts in forward cone, no NextDelay):
                    // point-blank melee hitbox catches 8-24 bolts in 1 frame, each 1-482 light.
                    let bolts = rng.range_i32(4, 12) + rng.range_i32(4, 12);
                    let mut bolt_dmg = 0.0f64;
                    for _ in 0..bolts {
                        let raw = rng.range_f64(1.0, 482.0);
                        let bd = apply_elem_hit(
                            &mut hp,
                            max_hp,
                            raw,
                            mdr,
                            inp.lr,
                            inp.light_abs_pct,
                            light_abs_flat,
                        );
                        trigger_fhr(bd, &mut rng, &mut recovery_rem, &mut smite_cd);
                        bolt_dmg += bd;
                    }
                    frame_dmg += bolt_dmg;
                    last_source = DamageSource::PrimeBolt;
                } else if roll < 0.75 {
                    // PrimeLightning (Hell slvl 13): 15-390 light, unblockable
                    let raw = rng.range_f64(15.0, 390.0);
                    let dmg = apply_elem_hit(
                        &mut hp,
                        max_hp,
                        raw,
                        mdr,
                        inp.lr,
                        inp.light_abs_pct,
                        light_abs_flat,
                    );
                    trigger_fhr(dmg, &mut rng, &mut recovery_rem, &mut smite_cd);
                    frame_dmg += dmg;
                    last_source = DamageSource::PrimeLightning;
                } else if roll < 0.90 {
                    // MephistoMissile / Ice Ball (Hell slvl 12): 234-270 cold + 108-112 phys, blockable
                    if rng.f64() < cur_blk {
                        recovery_rem = recovery_rem.max(fbr_frames);
                        smite_cd = attack_frames;
                    } else {
                        let raw_c = rng.range_f64(234.0, 270.0);
                        let raw_p = rng.range_f64(108.0, 112.0);
                        let dc = apply_elem_hit(
                            &mut hp,
                            max_hp,
                            raw_c,
                            mdr,
                            inp.cr,
                            inp.cold_abs_pct,
                            cold_abs_flat,
                        );
                        let dp = apply_phys_hit(&mut hp, raw_p, dr_flat, inp.pdr_pct);
                        trigger_fhr(dc + dp, &mut rng, &mut recovery_rem, &mut smite_cd);
                        frame_dmg += dc + dp;
                        last_source = DamageSource::Cold;
                    }
                } else {
                    // MephFrostNova (Hell slvl 8: 180-200) / Blizzard shard (Hell slvl 12: 270-311)
                    let raw_c = if rng.f64() < 0.5 {
                        rng.range_f64(180.0, 200.0)
                    } else {
                        rng.range_f64(270.0, 311.0)
                    };
                    let dmg = apply_elem_hit(
                        &mut hp,
                        max_hp,
                        raw_c,
                        mdr,
                        inp.cr,
                        inp.cold_abs_pct,
                        cold_abs_flat,
                    );
                    trigger_fhr(dmg, &mut rng, &mut recovery_rem, &mut smite_cd);
                    frame_dmg += dmg;
                    last_source = DamageSource::Cold;
                }
            }

            // Skeleton Mage background bolts (~1.5 bolts/s, 1/3 each F/L/C, 90-180 raw)
            mage_cd -= 1;
            if mage_cd <= 0 {
                mage_cd = rng.range_i32(12, 22);
                let raw = rng.range_f64(90.0, 180.0);
                let elem = rng.range_i32(0, 2);
                let md = match elem {
                    0 => apply_elem_hit(&mut hp, max_hp, raw, mdr, inp.fr, inp.fire_abs_pct, 0.0),
                    1 => apply_elem_hit(
                        &mut hp,
                        max_hp,
                        raw,
                        mdr,
                        inp.lr,
                        inp.light_abs_pct,
                        light_abs_flat,
                    ),
                    _ => apply_elem_hit(
                        &mut hp,
                        max_hp,
                        raw,
                        mdr,
                        inp.cr,
                        inp.cold_abs_pct,
                        cold_abs_flat,
                    ),
                };
                trigger_fhr(md, &mut rng, &mut recovery_rem, &mut smite_cd);
                if md > frame_dmg {
                    last_source = DamageSource::SkeletonMage;
                }
                frame_dmg += md;
            }

            // Summoned Skeleton Warriors / Archers (~1.2 physical attacks/s, 160-240 raw, blockable)
            phys_add_cd -= 1;
            if phys_add_cd <= 0 {
                phys_add_cd = rng.range_i32(16, 26);
                if rng.f64() < p_hit {
                    if rng.f64() < cur_blk {
                        recovery_rem = recovery_rem.max(fbr_frames);
                        smite_cd = attack_frames;
                    } else {
                        let raw = rng.range_f64(160.0, 240.0);
                        let pd = apply_phys_hit(&mut hp, raw, dr_flat, inp.pdr_pct);
                        trigger_fhr(pd, &mut rng, &mut recovery_rem, &mut smite_cd);
                        if pd > frame_dmg {
                            last_source = DamageSource::Melee;
                        }
                        frame_dmg += pd;
                    }
                }
            }

            if frame_dmg > max_frame_dmg {
                max_frame_dmg = frame_dmg;
            }
            if hp < min_hp {
                min_hp = hp;
            }

            if hp <= 0.0 {
                died = true;
                total_deaths += 1;
                if hp_start_of_frame >= 0.70 * max_hp {
                    one_frame_deaths += 1;
                }
                match last_source {
                    DamageSource::PrimeBolt => deaths_prime_bolt += 1,
                    DamageSource::PrimeLightning => deaths_prime_lightning += 1,
                    DamageSource::Melee | DamageSource::MeleeCrit => deaths_melee += 1,
                    DamageSource::Cold => deaths_cold += 1,
                    DamageSource::SkeletonMage
                    | DamageSource::PoisonSpray
                    | DamageSource::PoisonBolt => deaths_mages += 1,
                }
                break;
            }

            if use_rejuv && rejuvs_left > 0 && rejuv_pending < 0 && hp < 0.35 * max_hp {
                rejuv_pending = REJUV_REACTION_FRAMES;
            }
        }

        if did_recast {
            recast_fights += 1;
        }
        if !died {
            survived_frames_sum += elapsed_frames.max(0) as u64;
            survived_count += 1;
            min_hps.push(min_hp.round() as i32);
        }
        max_frame_dmgs.push(max_frame_dmg.round() as i32);
    }

    min_hps.sort_unstable();
    max_frame_dmgs.sort_unstable();
    let p05_min_hp = if min_hps.is_empty() {
        0
    } else {
        min_hps[(min_hps.len() * 5) / 100]
    };
    let p99_1frame_dmg = max_frame_dmgs[((max_frame_dmgs.len() * 99) / 100).min(n - 1)];

    let mean_ttk_s = if survived_count > 0 {
        survived_frames_sum as f64 / (survived_count as f64 * 25.0)
    } else {
        UBER_MEPH_HP / inp.dps_combat.max(1.0)
    };
    UberMcPassStats {
        mean_ttk_s,
        death_rate: total_deaths as f64 / n as f64,
        one_frame_death_rate: one_frame_deaths as f64 / n as f64,
        mean_rejuvs: total_rejuvs as f64 / n as f64,
        wand_recast_rate: recast_fights as f64 / n as f64,
        p05_min_hp,
        p99_1frame_dmg,
        deaths_prime_bolt,
        deaths_prime_lightning,
        deaths_melee,
        deaths_melee_crit: 0,
        deaths_cold,
        deaths_mages,
        deaths_poison_spray: 0,
        deaths_poison_bolt: 0,
        total_deaths,
    }
}

fn run_lilith_mc_pass(
    inp: &UberMcInput,
    trials: usize,
    use_rejuv: bool,
    seed: u64,
) -> UberMcPassStats {
    const MAX_TTK_FRAMES: i32 = 15_000; // 10-minute safety cap against degenerate low-DPS inputs
    let n = trials.max(1);
    let mut rng = Rng::new(seed);
    let max_hp = f64::from(inp.life_bo.max(1));
    let attack_frames = inp.attack_frames.max(4);
    let fhr_frames = inp.fhr_frames.clamp(1, 15);
    let fbr_frames = inp.fbr_frames.clamp(1, 12);
    let dps_combat = inp.dps_combat.max(1.0);
    let phys_dps = inp.phys_dps.max(0.0);
    let p_hit = enemy_hit_prob_for(UBER_LILITH_AR, UBER_LILITH_LVL, inp.defense, inp.char_level);
    let blk_full = f64::from(inp.block_pct.clamp(0, 75)) / 100.0;
    let blk_swap = (blk_full - 0.05).max(0.0);
    let p_lt = f64::from(inp.ctc_lifetap_pct.clamp(0, 100)) / 100.0;
    let proc_lt_frames = match inp.ctc_lifetap_pct {
        5 => PROC_LT_LV10_FRAMES,
        10 => PROC_LT_LV18_FRAMES,
        _ => PROC_LT_LV5_FRAMES,
    };
    let dr_flat = f64::from(inp.dr_flat.max(0));
    let pr_mult = 1.0 - f64::from(inp.pr.clamp(-100, 95)) / 100.0;

    let ttk_frames =
        (((UBER_LILITH_HP / dps_combat) * 25.0).round() as i32).clamp(1, MAX_TTK_FRAMES);
    let attacks_per_sec = 25.0 / f64::from(attack_frames);
    let heal_per_hit = 0.5 * (phys_dps / attacks_per_sec);

    let mut total_deaths = 0usize;
    let mut one_frame_deaths = 0usize;
    let mut total_rejuvs = 0usize;
    let mut recast_fights = 0usize;
    let mut survived_frames_sum = 0u64;
    let mut survived_count = 0usize;
    let mut deaths_melee = 0usize;
    let mut deaths_melee_crit = 0usize;
    let mut deaths_poison_spray = 0usize;
    let mut deaths_poison_bolt = 0usize;

    let mut min_hps: Vec<i32> = Vec::with_capacity(n);
    let mut max_frame_dmgs: Vec<i32> = Vec::with_capacity(n);

    for _ in 0..n {
        let mut hp = max_hp;
        let mut min_hp = max_hp;
        let mut max_frame_dmg = 0.0f64;
        let mut rem_fight = ttk_frames;

        // Precast Lv4 Life Tap wand at safe range before engaging Lilith.
        let mut lt_rem = (WAND_LV4_DURATION_FRAMES - WAND_PRECAST_DELAY_FRAMES).max(0);
        let mut swap_rem = 0i32;
        let mut did_recast = false;

        let mut poison_rate = 0.0f64;
        let mut poison_rem = 0i32;

        let mut lilith_cd = rng.range_i32(1, 22);
        let mut smite_cd = attack_frames;
        let mut recovery_rem = 0i32;
        let mut rejuvs_left = if use_rejuv { MAX_REJUVS } else { 0 };
        let mut rejuv_pending = -1i32;
        let mut died = false;

        let trigger_fhr =
            |hit_dmg: f64, rng: &mut Rng, recovery_rem: &mut i32, smite_cd: &mut i32| {
                let prob = if hit_dmg >= max_hp * 0.25 {
                    1.0
                } else if hit_dmg >= max_hp * 0.125 {
                    0.75
                } else if hit_dmg >= max_hp / 16.0 {
                    0.375
                } else {
                    0.0
                };
                if prob > 0.0 && (prob >= 1.0 || rng.f64() < prob) {
                    *recovery_rem = (*recovery_rem).max(fhr_frames);
                    *smite_cd = attack_frames;
                }
            };

        let mut elapsed_frames = 0i32;
        while rem_fight > 0 && elapsed_frames < MAX_TTK_FRAMES * 4 {
            elapsed_frames += 1;
            let mut hp_start_of_frame = hp;
            let mut frame_dmg = 0.0f64;
            let mut last_source = DamageSource::Melee;

            if lt_rem > 0 {
                lt_rem -= 1;
            }
            if rejuv_pending > 0 {
                rejuv_pending -= 1;
                if rejuv_pending == 0 && rejuvs_left > 0 {
                    hp = max_hp;
                    hp_start_of_frame = hp;
                    rejuvs_left -= 1;
                    total_rejuvs += 1;
                    rejuv_pending = -1;
                }
            }

            if swap_rem > 0 {
                swap_rem -= 1;
                if swap_rem == 0 {
                    lt_rem = WAND_LV4_DURATION_FRAMES;
                }
            } else if lt_rem == 0 {
                swap_rem = WAND_SWAP_FRAMES;
                did_recast = true;
            }

            // Active poison DoT ticks every frame (in D2R, poison cannot reduce HP below 1).
            if poison_rem > 0 {
                poison_rem -= 1;
                let tick = (poison_rate * pr_mult).max(0.0);
                if hp > 1.0 && tick > 0.0 {
                    let before = hp;
                    hp = (hp - tick).max(1.0);
                    frame_dmg += before - hp;
                }
                if poison_rem == 0 {
                    poison_rate = 0.0;
                }
            }

            let cur_blk = if swap_rem > 0 { blk_swap } else { blk_full };

            // Player attack frame (paused during wand swap, FHR hit recovery, or FBR block recovery)
            if recovery_rem > 0 {
                recovery_rem -= 1;
            } else if swap_rem == 0 {
                smite_cd -= 1;
                if smite_cd <= 0 {
                    smite_cd = attack_frames;
                    rem_fight -= attack_frames;
                    if p_lt > 0.0 && rng.f64() < p_lt {
                        lt_rem = lt_rem.max(proc_lt_frames);
                    }
                    if lt_rem > 0 {
                        hp = (hp + heal_per_hit).min(max_hp);
                    }
                }
            }

            // Lilith AI action (aidel(H)=9 + ~9f Extra Fast anim = 16-20 frames = 0.64-0.80s)
            lilith_cd -= 1;
            if lilith_cd <= 0 {
                lilith_cd = rng.range_i32(16, 20);
                let roll = rng.f64();
                if roll < 0.55 {
                    // Melee A1: 520-572 phys (5% crit 2x -> 1040-1144), 30,700 AR + block apply,
                    // plus 100% on-hit poison (1.64 dmg/f over 450f = ~740 raw).
                    if rng.f64() < p_hit {
                        if rng.f64() < cur_blk {
                            recovery_rem = recovery_rem.max(fbr_frames);
                            smite_cd = attack_frames;
                        } else {
                            let mut raw = rng.range_f64(520.0, 572.0);
                            let is_crit = rng.f64() < 0.05;
                            if is_crit {
                                raw *= 2.0;
                            }
                            let dmg = apply_phys_hit(&mut hp, raw, dr_flat, inp.pdr_pct);
                            trigger_fhr(dmg, &mut rng, &mut recovery_rem, &mut smite_cd);
                            if LILITH_MELEE_POIS_RATE >= poison_rate || poison_rem <= 0 {
                                poison_rate = LILITH_MELEE_POIS_RATE;
                                poison_rem = LILITH_MELEE_POIS_FRAMES;
                            }
                            frame_dmg += dmg;
                            last_source = if is_crit {
                                DamageSource::MeleeCrit
                            } else {
                                DamageSource::Melee
                            };
                        }
                    }
                } else if roll < 0.85 {
                    // AndrialSpray (Hell, Multiple Shots -> 27-cloud fan, no NextDelay):
                    // point-blank melee hitbox catches 3-8 clouds in 1 frame; each cloud is
                    // blockable and deals 42-45 phys + refreshes poison (1.0..1.125 dmg/f, 470f).
                    let clouds = rng.range_i32(1, 4) + rng.range_i32(2, 4);
                    let mut spray_dmg = 0.0f64;
                    for _ in 0..clouds {
                        if rng.f64() < cur_blk {
                            recovery_rem = recovery_rem.max(fbr_frames);
                            smite_cd = attack_frames;
                        } else {
                            let raw = rng.range_f64(42.0, 45.0);
                            let sd = apply_phys_hit(&mut hp, raw, dr_flat, inp.pdr_pct);
                            trigger_fhr(sd, &mut rng, &mut recovery_rem, &mut smite_cd);
                            let rate = rng.range_f64(LILITH_SPRAY_POIS_MIN, LILITH_SPRAY_POIS_MAX);
                            if rate >= poison_rate || poison_rem <= 0 {
                                poison_rate = rate;
                                poison_rem = LILITH_SPRAY_POIS_FRAMES;
                            }
                            spray_dmg += sd;
                        }
                    }
                    if spray_dmg > 0.0 {
                        frame_dmg += spray_dmg;
                        last_source = DamageSource::PoisonSpray;
                    }
                } else {
                    // AndyPoisonBolt (Hell, Multiple Shots -> 3 bolts): 1-3 point-blank hits,
                    // each blockable, 40-42 phys + long poison (1.164..1.289 dmg/f, 870f).
                    let bolts = rng.range_i32(1, 3);
                    let mut bolt_dmg = 0.0f64;
                    for _ in 0..bolts {
                        if rng.f64() < cur_blk {
                            recovery_rem = recovery_rem.max(fbr_frames);
                            smite_cd = attack_frames;
                        } else {
                            let raw = rng.range_f64(40.0, 42.0);
                            let bd = apply_phys_hit(&mut hp, raw, dr_flat, inp.pdr_pct);
                            trigger_fhr(bd, &mut rng, &mut recovery_rem, &mut smite_cd);
                            let rate = rng.range_f64(LILITH_BOLT_POIS_MIN, LILITH_BOLT_POIS_MAX);
                            if rate >= poison_rate || poison_rem <= 0 {
                                poison_rate = rate;
                                poison_rem = LILITH_BOLT_POIS_FRAMES;
                            }
                            bolt_dmg += bd;
                        }
                    }
                    if bolt_dmg > 0.0 {
                        frame_dmg += bolt_dmg;
                        last_source = DamageSource::PoisonBolt;
                    }
                }
            }

            if frame_dmg > max_frame_dmg {
                max_frame_dmg = frame_dmg;
            }
            if hp < min_hp {
                min_hp = hp;
            }

            if hp <= 0.0 {
                died = true;
                total_deaths += 1;
                if hp_start_of_frame >= 0.70 * max_hp {
                    one_frame_deaths += 1;
                }
                match last_source {
                    DamageSource::MeleeCrit => deaths_melee_crit += 1,
                    DamageSource::PoisonSpray => deaths_poison_spray += 1,
                    DamageSource::PoisonBolt => deaths_poison_bolt += 1,
                    DamageSource::Melee
                    | DamageSource::PrimeBolt
                    | DamageSource::PrimeLightning
                    | DamageSource::Cold
                    | DamageSource::SkeletonMage => deaths_melee += 1,
                }
                break;
            }

            if use_rejuv && rejuvs_left > 0 && rejuv_pending < 0 && hp < 0.35 * max_hp {
                rejuv_pending = REJUV_REACTION_FRAMES;
            }
        }

        if did_recast {
            recast_fights += 1;
        }
        if !died {
            survived_frames_sum += elapsed_frames.max(0) as u64;
            survived_count += 1;
            min_hps.push(min_hp.round() as i32);
        }
        max_frame_dmgs.push(max_frame_dmg.round() as i32);
    }

    min_hps.sort_unstable();
    max_frame_dmgs.sort_unstable();
    let p05_min_hp = if min_hps.is_empty() {
        0
    } else {
        min_hps[(min_hps.len() * 5) / 100]
    };
    let p99_1frame_dmg = max_frame_dmgs[((max_frame_dmgs.len() * 99) / 100).min(n - 1)];

    let mean_ttk_s = if survived_count > 0 {
        survived_frames_sum as f64 / (survived_count as f64 * 25.0)
    } else {
        UBER_LILITH_HP / inp.dps_combat.max(1.0)
    };
    UberMcPassStats {
        mean_ttk_s,
        death_rate: total_deaths as f64 / n as f64,
        one_frame_death_rate: one_frame_deaths as f64 / n as f64,
        mean_rejuvs: total_rejuvs as f64 / n as f64,
        wand_recast_rate: recast_fights as f64 / n as f64,
        p05_min_hp,
        p99_1frame_dmg,
        deaths_prime_bolt: 0,
        deaths_prime_lightning: 0,
        deaths_melee,
        deaths_melee_crit,
        deaths_cold: 0,
        deaths_mages: 0,
        deaths_poison_spray,
        deaths_poison_bolt,
        total_deaths,
    }
}

fn generate_lilith_insights(
    inp: &UberMcInput,
    mean_ttk_s: f64,
    no_rjv: &UberMcPassStats,
    with_rjv: &UberMcPassStats,
) -> Vec<String> {
    let mut insights = Vec::new();
    let melee_total = no_rjv.deaths_melee + no_rjv.deaths_melee_crit;
    let melee_share = if no_rjv.total_deaths > 0 {
        (melee_total as f64 / no_rjv.total_deaths as f64) * 100.0
    } else {
        0.0
    };
    let hit_pct = (enemy_hit_prob_for(UBER_LILITH_AR, UBER_LILITH_LVL, inp.defense, inp.char_level)
        * 100.0)
        .round() as i32;

    if with_rjv.one_frame_death_rate >= 0.005 {
        insights.push(format!(
            "1-frame burst risk ({:.1}% even w/ rejuvs): p99 single-frame hit ({}) rivals {} Life — Full Rejuvs cannot save a 1-frame deletion.",
            with_rjv.one_frame_death_rate * 100.0,
            with_rjv.p99_1frame_dmg,
            inp.life_bo
        ));
    }
    if no_rjv.death_rate >= 0.01
        && melee_share >= 35.0
        && (inp.pdr_pct < 35 || inp.defense < 10_000)
    {
        insights.push(format!(
            "Physical melee/crits cause {melee_share:.0}% of deaths (PDR {}%, Def {} -> {hit_pct}% hit vs 30.7k AR, Block {}%). Higher PDR% (Verdungo / String / Fade) or Defiance (Exile) reduces melee spikes.",
            inp.pdr_pct, inp.defense, inp.block_pct
        ));
    }
    if inp.pr < 75 || (no_rjv.death_rate >= 0.01 && inp.pr < 85) {
        insights.push(format!(
            "Poison Resist is {}% — Lilith's poison DoT drains HP between hits/swaps. Pre-drink Antidote Potions (+50% PR, +10% Max PR -> 85% PR) before engaging.",
            inp.pr
        ));
    }
    if inp.ctc_lifetap_pct == 0 && no_rjv.wand_recast_rate >= 0.10 {
        insights.push(format!(
            "Lv4 Life Tap wand expires mid-fight in {:.0}% of kills (TTK {:.1}s > 21.2s); CtC Life Tap (Dracul's / Exile) eliminates mid-fight swap gaps.",
            no_rjv.wand_recast_rate * 100.0,
            mean_ttk_s
        ));
    }
    if insights.is_empty() {
        if with_rjv.death_rate < 0.001 && no_rjv.death_rate < 0.01 {
            insights.push(format!(
                "Very safe fight: {:.2}% death rate w/ rejuvs (Def {} -> {hit_pct}% hit vs 30.7k AR, p99 1-frame hit {} vs {} Life, p05 lowest HP {}).",
                with_rjv.death_rate * 100.0,
                inp.defense,
                with_rjv.p99_1frame_dmg,
                inp.life_bo,
                with_rjv.p05_min_hp
            ));
        } else {
            insights.push(format!(
                "Manageable with Full Rejuvs ({:.1}% death rate, avg {:.1} rejuvs/kill; Def {} -> {hit_pct}% hit vs 30.7k AR, p99 1-frame hit {} vs {} Life).",
                with_rjv.death_rate * 100.0,
                with_rjv.mean_rejuvs,
                inp.defense,
                with_rjv.p99_1frame_dmg,
                inp.life_bo
            ));
        }
    }
    insights
}

fn generate_insights(
    inp: &UberMcInput,
    mean_ttk_s: f64,
    no_rjv: &UberMcPassStats,
    with_rjv: &UberMcPassStats,
) -> Vec<String> {
    let mut insights = Vec::new();
    let pb_share = if no_rjv.total_deaths > 0 {
        (no_rjv.deaths_prime_bolt as f64 / no_rjv.total_deaths as f64) * 100.0
    } else {
        0.0
    };
    let melee_share = if no_rjv.total_deaths > 0 {
        (no_rjv.deaths_melee as f64 / no_rjv.total_deaths as f64) * 100.0
    } else {
        0.0
    };

    if with_rjv.one_frame_death_rate >= 0.005 {
        insights.push(format!(
            "1-frame burst risk ({:.1}% even w/ rejuvs): p99 single-frame hit ({}) rivals {} Life — Full Rejuvs cannot save a 1-frame deletion.",
            with_rjv.one_frame_death_rate * 100.0,
            with_rjv.p99_1frame_dmg,
            inp.life_bo
        ));
    }
    if no_rjv.death_rate >= 0.01 && pb_share >= 40.0 && (inp.lr < 85 || inp.light_abs_flat == 0) {
        insights.push(format!(
            "Primary killer: point-blank PrimeBolt ({pb_share:.0}% of deaths). Add +Max LR (85-95%, e.g. Guardian Angel / Lo) or Thundergod's Vigor (+10% Max LR + 20 Light Abs)."
        ));
    }
    if no_rjv.death_rate >= 0.01 && melee_share >= 35.0 && inp.pdr_pct < 35 {
        insights.push(format!(
            "Physical melee causes {melee_share:.0}% of deaths (PDR {}%, Def {}, Block {}%). Higher PDR% or Defiance (Exile) reduces melee spikes.",
            inp.pdr_pct, inp.defense, inp.block_pct
        ));
    }
    if inp.ctc_lifetap_pct == 0 && no_rjv.wand_recast_rate >= 0.10 {
        insights.push(format!(
            "Lv4 Life Tap wand expires mid-fight in {:.0}% of kills (TTK {:.1}s > 21.2s); CtC Life Tap (Dracul's / Exile) eliminates mid-fight swap gaps.",
            no_rjv.wand_recast_rate * 100.0,
            mean_ttk_s
        ));
    }
    if insights.is_empty() {
        if with_rjv.death_rate < 0.001 && no_rjv.death_rate < 0.01 {
            insights.push(format!(
                "Very safe fight: {:.2}% death rate w/ rejuvs (p99 1-frame hit {} vs {} Life, p05 lowest HP {}).",
                with_rjv.death_rate * 100.0,
                with_rjv.p99_1frame_dmg,
                inp.life_bo,
                with_rjv.p05_min_hp
            ));
        } else {
            insights.push(format!(
                "Manageable with Full Rejuvs ({:.1}% death rate, avg {:.1} rejuvs/kill; p99 1-frame hit {} vs {} Life).",
                with_rjv.death_rate * 100.0,
                with_rjv.mean_rejuvs,
                with_rjv.p99_1frame_dmg,
                inp.life_bo
            ));
        }
    }
    insights
}

/// Run the Uber Mephisto Monte Carlo simulation (`trials` each for no-rejuv and with-rejuv).
#[must_use]
pub fn simulate_uber_mephisto(inp: &UberMcInput, trials: usize) -> UberMcReport {
    let n = trials.max(1);
    let no_rejuv = run_mc_pass(inp, n, false, DEFAULT_SEED);
    let with_rejuv = run_mc_pass(inp, n, true, DEFAULT_SEED ^ 0x5555_AAAA_3333_CCCC);
    let mean_ttk_s = with_rejuv.mean_ttk_s;
    let insights = generate_insights(inp, mean_ttk_s, &no_rejuv, &with_rejuv);
    UberMcReport {
        boss: UberMcBoss::Mephisto,
        trials: n,
        mean_ttk_s,
        no_rejuv,
        with_rejuv,
        insights,
    }
}

/// Run the Uber Lilith (`uberandariel`) Monte Carlo simulation (`trials` each for no-rejuv and
/// with-rejuv).
#[must_use]
pub fn simulate_uber_lilith(inp: &UberMcInput, trials: usize) -> UberMcReport {
    let n = trials.max(1);
    let no_rejuv = run_lilith_mc_pass(inp, n, false, DEFAULT_SEED);
    let with_rejuv = run_lilith_mc_pass(inp, n, true, DEFAULT_SEED ^ 0x5555_AAAA_3333_CCCC);
    let mean_ttk_s = with_rejuv.mean_ttk_s;
    let insights = generate_lilith_insights(inp, mean_ttk_s, &no_rejuv, &with_rejuv);
    UberMcReport {
        boss: UberMcBoss::Lilith,
        trials: n,
        mean_ttk_s,
        no_rejuv,
        with_rejuv,
        insights,
    }
}

/// Dispatch Monte Carlo simulation to the requested [`UberMcBoss`].
#[must_use]
pub fn simulate_uber_boss(boss: UberMcBoss, inp: &UberMcInput, trials: usize) -> UberMcReport {
    match boss {
        UberMcBoss::Mephisto => simulate_uber_mephisto(inp, trials),
        UberMcBoss::Lilith => simulate_uber_lilith(inp, trials),
    }
}

/// Format an [`UberMcReport`] as indented lines appended to a build option block.
#[must_use]
pub fn format_uber_mc_report(rep: &UberMcReport, palette: &Palette) -> String {
    let mut out = String::new();
    let rjv_rate = rep.with_rejuv.death_rate * 100.0;
    let no_rjv_rate = rep.no_rejuv.death_rate * 100.0;
    let one_f_rate = rep.with_rejuv.one_frame_death_rate * 100.0;
    let death_style = if rjv_rate >= 2.0 {
        palette.bad
    } else if rjv_rate >= 0.2 || no_rjv_rate >= 5.0 {
        palette.warn
    } else {
        palette.good
    };
    let rate_str = format!(
        "Deaths: {no_rjv_rate:.1}% (no rejuv) / {rjv_rate:.2}% (w/ rejuv, 1-frame: {one_f_rate:.2}%)"
    );
    let label = match rep.boss {
        UberMcBoss::Mephisto => format!("Uber MC ({}x):", rep.trials),
        UberMcBoss::Lilith => format!("Uber Lilith MC ({}x):", rep.trials),
    };
    let _ = writeln!(
        out,
        "  {} {} | TTK: {:.1}s | p99 1f burst: {} | p05 min HP: {} | Avg rejuvs: {:.1}",
        palette.paint(palette.option_header, &label),
        palette.paint(death_style, &rate_str),
        rep.mean_ttk_s,
        rep.with_rejuv.p99_1frame_dmg,
        rep.with_rejuv.p05_min_hp,
        rep.with_rejuv.mean_rejuvs,
    );

    if rep.no_rejuv.total_deaths > 0 {
        let d = rep.no_rejuv.total_deaths as f64;
        let parts: &[(&str, usize)] = match rep.boss {
            UberMcBoss::Mephisto => &[
                ("PrimeBolt", rep.no_rejuv.deaths_prime_bolt),
                ("PrimeLight", rep.no_rejuv.deaths_prime_lightning),
                ("Melee", rep.no_rejuv.deaths_melee),
                ("Cold", rep.no_rejuv.deaths_cold),
                ("Mages", rep.no_rejuv.deaths_mages),
            ],
            UberMcBoss::Lilith => &[
                ("Melee", rep.no_rejuv.deaths_melee),
                ("MeleeCrit", rep.no_rejuv.deaths_melee_crit),
                ("PoisonSpray", rep.no_rejuv.deaths_poison_spray),
                ("PoisonBolt", rep.no_rejuv.deaths_poison_bolt),
            ],
        };
        let cause_str: Vec<String> = parts
            .iter()
            .filter(|&&(_, cnt)| cnt > 0)
            .map(|&(name, cnt)| format!("{name} {:.0}%", (cnt as f64 / d) * 100.0))
            .collect();
        if !cause_str.is_empty() {
            let _ = writeln!(
                out,
                "    Kill causes (no rejuv): {}",
                palette.paint(palette.muted, &cause_str.join(", "))
            );
        }
    }
    for insight in &rep.insights {
        let _ = writeln!(out, "    Insight: {insight}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_smiter() -> UberMcInput {
        UberMcInput {
            char_level: 89,
            dps_combat: 80_000.0,
            phys_dps: 11_000.0,
            attack_frames: 6,
            fhr_frames: 5,
            fbr_frames: 2,
            ctc_lifetap_pct: 0,
            life_bo: 1_750,
            pdr_pct: 15,
            dr_flat: 0,
            mdr: 0,
            defense: 3_500,
            block_pct: 75,
            fr: 75,
            lr: 75,
            cr: 75,
            pr: 75,
            fire_abs_pct: 0,
            light_abs_pct: 0,
            light_abs_flat: 0,
            cold_abs_pct: 0,
            cold_abs_flat: 0,
        }
    }

    #[test]
    fn tgods_and_max_lr_dramatically_reduce_primebolt_one_frame_deaths() {
        // Under-capped LR (25% net under Conviction, e.g. missing Fade or overcap) gets 1-framed
        // by Hell slvl 27 PrimeBolt (29 bolts, 1-482 light/bolt).
        let mut undercapped = base_smiter();
        undercapped.lr = 25;
        let rep_low = simulate_uber_mephisto(&undercapped, 5_000);
        assert!(
            rep_low.no_rejuv.death_rate > 0.05,
            "25% LR / 1750 Life smiter should have high PrimeBolt death risk, got {:.4}",
            rep_low.no_rejuv.death_rate
        );
        assert!(
            rep_low.no_rejuv.deaths_prime_bolt > rep_low.no_rejuv.deaths_melee,
            "PrimeBolt should be the primary killer at 25% LR"
        );

        let mut tgods = base_smiter();
        tgods.lr = 85;
        tgods.light_abs_flat = 20;
        let rep_tgods = simulate_uber_mephisto(&tgods, 5_000);
        assert!(
            rep_tgods.with_rejuv.death_rate < rep_low.with_rejuv.death_rate,
            "TGods (85% LR + 20 Light Abs) must sharply reduce deaths: {:.4} vs {:.4}",
            rep_tgods.with_rejuv.death_rate,
            rep_low.with_rejuv.death_rate
        );
        assert!(
            rep_tgods.with_rejuv.p99_1frame_dmg < (rep_low.with_rejuv.p99_1frame_dmg * 50) / 100,
            "TGods must cut p99 1-frame burst by >50%: {} vs {}",
            rep_tgods.with_rejuv.p99_1frame_dmg,
            rep_low.with_rejuv.p99_1frame_dmg
        );

        let text = format_uber_mc_report(&rep_low, &Palette::plain());
        assert!(text.contains("Uber MC (5000x):"));
        assert!(text.contains("Insight:"));
    }

    #[test]
    fn fhr_reduces_actual_ttk_and_deaths() {
        let mut slow_fhr = base_smiter();
        slow_fhr.dps_combat = 68_000.0;
        slow_fhr.phys_dps = 22_000.0;
        slow_fhr.life_bo = 1880;
        slow_fhr.defense = 4000;
        slow_fhr.fhr_frames = 9; // 0% FHR
        let rep_9f = simulate_uber_mephisto(&slow_fhr, 10_000);

        let mut fast_fhr = slow_fhr;
        fast_fhr.fhr_frames = 4; // 86% FHR
        let rep_4f = simulate_uber_mephisto(&fast_fhr, 10_000);

        assert!(
            rep_4f.mean_ttk_s < rep_9f.mean_ttk_s,
            "4f FHR ({:.2}s) should have lower actual TTK than 9f FHR ({:.2}s)",
            rep_4f.mean_ttk_s,
            rep_9f.mean_ttk_s
        );
        assert!(
            rep_4f.no_rejuv.death_rate <= rep_9f.no_rejuv.death_rate,
            "4f FHR ({:.4}) should have <= no-rejuv deaths than 9f FHR ({:.4})",
            rep_4f.no_rejuv.death_rate,
            rep_9f.no_rejuv.death_rate
        );
    }

    #[test]
    fn lilith_pdr_defense_and_ctc_lifetap_reduce_deaths() {
        // Low-life (1100 HP), 0% PDR, low defense, wand-only smiter facing Lilith (30.7k AR,
        // 520-572 melee + 5% crit up to 1144, poison spray/bolt) should face high death risk.
        let mut fragile = base_smiter();
        fragile.dps_combat = 24_000.0;
        fragile.phys_dps = 12_000.0;
        fragile.life_bo = 1_100;
        fragile.pdr_pct = 0;
        fragile.defense = 2_500;
        fragile.pr = 25;
        let rep_fragile = simulate_uber_lilith(&fragile, 5_000);
        assert_eq!(rep_fragile.boss, UberMcBoss::Lilith);
        assert!(
            rep_fragile.no_rejuv.death_rate > 0.05,
            "fragile 0% PDR / 25% PR / wand-only smiter should have high Lilith death risk, got {:.4}",
            rep_fragile.no_rejuv.death_rate
        );
        assert_eq!(
            rep_fragile.no_rejuv.deaths_prime_bolt, 0,
            "Lilith MC must never report Mephisto PrimeBolt deaths"
        );

        // Exile (15% CtC Life Tap + Defiance -> ~15k Def) + Fade/Verdungo (30% PDR) + 85% PR
        // should dramatically reduce deaths and p99 1-frame burst.
        let mut tanky = fragile;
        tanky.ctc_lifetap_pct = 15;
        tanky.pdr_pct = 30;
        tanky.defense = 15_000;
        tanky.pr = 85;
        let rep_tanky = simulate_uber_lilith(&tanky, 5_000);
        assert!(
            rep_tanky.no_rejuv.death_rate < rep_fragile.no_rejuv.death_rate * 0.25,
            "Exile + 30% PDR + 85% PR must sharply cut Lilith deaths: {:.4} vs {:.4}",
            rep_tanky.no_rejuv.death_rate,
            rep_fragile.no_rejuv.death_rate
        );
        assert!(
            rep_tanky.with_rejuv.p99_1frame_dmg < rep_fragile.with_rejuv.p99_1frame_dmg,
            "30% PDR must reduce Lilith p99 1-frame hit: {} vs {}",
            rep_tanky.with_rejuv.p99_1frame_dmg,
            rep_fragile.with_rejuv.p99_1frame_dmg
        );

        let text = format_uber_mc_report(&rep_fragile, &Palette::plain());
        assert!(text.contains("Uber Lilith MC (5000x):"));
        assert!(!text.contains("PrimeBolt"));
    }
}
