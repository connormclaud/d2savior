use std::fmt;
use std::str::FromStr;

use crate::stats::Stats;
use crate::types::{
    BuildConstraints, CasterSkillModel, CharClass, EngineError, Half, ParseEnumError, SearchMode,
    TargetType,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum WeaponClass {
    #[default]
    OneHandSwing,
    TwoHandSwing,
    OneHandThrust,
    TwoHandThrust,
    Staff,
    Bow,
    Crossbow,
}

impl WeaponClass {
    pub fn parse_code(wclass: &str) -> Option<Self> {
        match wclass.trim().to_ascii_lowercase().as_str() {
            "1hs" | "hth" => Some(Self::OneHandSwing),
            "2hs" => Some(Self::TwoHandSwing),
            "1ht" => Some(Self::OneHandThrust),
            "2ht" => Some(Self::TwoHandThrust),
            "stf" => Some(Self::Staff),
            "bow" => Some(Self::Bow),
            "xbw" => Some(Self::Crossbow),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OneHandSwing => "1hs",
            Self::TwoHandSwing => "2hs",
            Self::OneHandThrust => "1ht",
            Self::TwoHandThrust => "2ht",
            Self::Staff => "stf",
            Self::Bow => "bow",
            Self::Crossbow => "xbw",
        }
    }

    pub(crate) fn is_ranged(self) -> bool {
        matches!(self, Self::Bow | Self::Crossbow)
    }

    pub(crate) fn frames_per_dir(self) -> i32 {
        match self {
            Self::OneHandSwing => 15,
            Self::TwoHandSwing | Self::Staff => 18,
            Self::OneHandThrust => 17,
            Self::TwoHandThrust | Self::Crossbow => 20,
            Self::Bow => 16,
        }
    }

    pub(crate) fn action_frame(self) -> i32 {
        match self {
            Self::OneHandSwing | Self::OneHandThrust | Self::Bow => 7,
            Self::TwoHandSwing | Self::Staff => 8,
            Self::TwoHandThrust | Self::Crossbow => 9,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct HandWeapon {
    pub(crate) wclass: WeaponClass,
    pub(crate) wsm: i32,
    pub(crate) phys_2x: Half,
    pub(crate) str_pct: i32,
    pub(crate) dex_pct: i32,
    pub(crate) can_zeal: bool,
    pub(crate) splash_fire: bool,
    pub(crate) splash_fire_2x: Half,
}

impl HandWeapon {
    pub(crate) fn empty() -> Self {
        Self {
            wclass: WeaponClass::OneHandSwing,
            wsm: 0,
            phys_2x: Half::ZERO,
            str_pct: 100,
            dex_pct: 0,
            can_zeal: true,
            splash_fire: false,
            splash_fire_2x: Half::ZERO,
        }
    }
}

/// Act 2 Mercenary FHR breakpoints and frame counts (15f base, 5f at 280% FHR).
pub const ACT2_MERC_FHR_FRAMES: [(i32, i32); 11] = [
    (0, 15),
    (5, 14),
    (9, 13),
    (14, 12),
    (20, 11),
    (30, 10),
    (42, 9),
    (60, 8),
    (86, 7),
    (142, 6),
    (280, 5),
];

/// Act 2 Mercenary FHR frame count for a given FHR% (15f base, 5f at 280% FHR).
#[must_use]
pub fn act2_merc_fhr_frames(fhr: i32) -> i32 {
    let mut frames = 15;
    for &(bp, f) in &ACT2_MERC_FHR_FRAMES {
        if fhr >= bp {
            frames = f;
        }
    }
    frames
}

pub(crate) fn holy_shield_smite_dmg_2x(slvl: i32) -> Half {
    if slvl <= 0 {
        return Half::ZERO;
    }
    let mut bonus = 0;
    let mut rem = slvl - 1;
    for (tier_len, inc) in [(7, 2), (8, 3), (6, 4), (6, 4)] {
        let step = rem.min(tier_len);
        bonus += step * inc;
        rem -= step;
        if rem <= 0 {
            return Half::from_raw(9 + 2 * bonus);
        }
    }
    Half::from_raw(9 + 2 * (bonus + rem * 4))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OffenseProfile {
    #[default]
    Caster,
    Melee,
    Zeal,
    Smite,
    Jab,
    Frenzy,
    Bash,
}

impl FromStr for OffenseProfile {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let trimmed = s.trim();
        if trimmed.eq_ignore_ascii_case("caster") {
            Ok(Self::Caster)
        } else if trimmed.eq_ignore_ascii_case("melee") {
            Ok(Self::Melee)
        } else if trimmed.eq_ignore_ascii_case("zeal") {
            Ok(Self::Zeal)
        } else if trimmed.eq_ignore_ascii_case("smite") {
            Ok(Self::Smite)
        } else if trimmed.eq_ignore_ascii_case("jab") {
            Ok(Self::Jab)
        } else if trimmed.eq_ignore_ascii_case("frenzy") {
            Ok(Self::Frenzy)
        } else if trimmed.eq_ignore_ascii_case("bash") {
            Ok(Self::Bash)
        } else {
            Err(ParseEnumError::new("offense profile", s, Self::ALL_NAMES))
        }
    }
}

impl fmt::Display for OffenseProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct WeaponAnimKey {
    can_zeal: bool,
    wclass: WeaponClass,
    wsm: i32,
    str_pct: i32,
    dex_pct: i32,
    splash_fire: bool,
    splash_fire_2x: Half,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct NonSkillDeltas {
    pub(crate) str_bonus: i32,
    pub(crate) dex_bonus: i32,
    pub(crate) ar: i32,
    pub(crate) phys_2x: Half,
    pub(crate) fire_2x: Half,
    pub(crate) elem_2x: Half,
    pub(crate) psn_2x: Half,
}

impl OffenseProfile {
    pub const ALL_NAMES: &'static [&'static str] =
        &["caster", "melee", "zeal", "smite", "jab", "frenzy", "bash"];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Caster => "caster",
            Self::Melee => "melee",
            Self::Zeal => "zeal",
            Self::Smite => "smite",
            Self::Jab => "jab",
            Self::Frenzy => "frenzy",
            Self::Bash => "bash",
        }
    }

    pub fn validate_for_class(self, class: CharClass) -> Result<(), EngineError> {
        if class == CharClass::Sorceress && self != Self::Caster {
            return Err(EngineError::OffenseNotForClass {
                offense: self,
                class,
            });
        }
        if class == CharClass::Act2Merc && self != Self::Jab {
            return Err(EngineError::OffenseNotForClass {
                offense: self,
                class,
            });
        }
        if class == CharClass::Act5FrenzyMerc && self != Self::Frenzy {
            return Err(EngineError::OffenseNotForClass {
                offense: self,
                class,
            });
        }
        if class == CharClass::Act5TwoHandMerc && self != Self::Bash {
            return Err(EngineError::OffenseNotForClass {
                offense: self,
                class,
            });
        }
        if class == CharClass::Paladin && matches!(self, Self::Jab | Self::Frenzy | Self::Bash) {
            return Err(EngineError::OffenseNotForClass {
                offense: self,
                class,
            });
        }
        Ok(())
    }

    pub(crate) fn requires_shield(self) -> bool {
        matches!(self, Self::Smite)
    }

    pub(crate) fn requires_melee(self) -> bool {
        matches!(self, Self::Zeal)
    }

    pub fn uses_fcr(self) -> bool {
        matches!(self, Self::Caster)
    }

    pub(crate) fn uses_ar(self) -> bool {
        matches!(
            self,
            Self::Melee | Self::Zeal | Self::Jab | Self::Frenzy | Self::Bash
        )
    }

    pub(crate) fn is_melee_dps(self) -> bool {
        matches!(
            self,
            Self::Melee | Self::Zeal | Self::Smite | Self::Jab | Self::Frenzy | Self::Bash
        )
    }

    pub(crate) fn uses_dps_tables(self, c: &BuildConstraints) -> bool {
        self.is_melee_dps() && c.skills.melee().is_some_and(|m| !m.action_hits.is_empty())
    }

    pub(crate) fn uses_caster_dps(self, c: &BuildConstraints) -> bool {
        self == Self::Caster
            && c.skills
                .caster()
                .is_some_and(|m| !m.blizz_dmg.is_empty() || !m.spell_dmg.is_empty())
    }

    /// Whether this offense profile evaluates numeric DPS (caster or melee DPS tables).
    pub fn has_dps_model(self, c: &BuildConstraints) -> bool {
        self.uses_caster_dps(c) || self.uses_dps_tables(c)
    }

    /// Return `(cast_frames, action_frame)` for Sorceress standard cast (`SC`, FPD=14, AF=7).
    pub(crate) fn sorc_cast_and_action_frames(fcr: i32) -> (i32, i32) {
        if fcr >= 200 {
            (7, 4)
        } else if fcr >= 105 {
            (8, 5)
        } else if fcr >= 63 {
            (9, 5)
        } else if fcr >= 37 {
            (10, 6)
        } else if fcr >= 20 {
            (11, 6)
        } else if fcr >= 9 {
            (12, 7)
        } else {
            (13, 7)
        }
    }

    /// Return `(cast_frames, action_frame)` for Sorceress Lightning / Chain Lightning (`S1`, FPD=19).
    pub(crate) fn sorc_lightning_cast_and_action_frames(fcr: i32) -> (i32, i32) {
        if fcr >= 194 {
            (11, 5)
        } else if fcr >= 117 {
            (12, 6)
        } else if fcr >= 78 {
            (13, 6)
        } else if fcr >= 52 {
            (14, 7)
        } else if fcr >= 35 {
            (15, 7)
        } else if fcr >= 23 {
            (16, 8)
        } else if fcr >= 15 {
            (17, 8)
        } else if fcr >= 7 {
            (18, 9)
        } else {
            (19, 9)
        }
    }

    /// Return `(cast_frames, action_frame)` for Paladin standard cast (`SC`, FPD=15, AF=8).
    pub(crate) fn paladin_cast_and_action_frames(fcr: i32) -> (i32, i32) {
        if fcr >= 125 {
            (9, 6)
        } else if fcr >= 75 {
            (10, 7)
        } else if fcr >= 48 {
            (11, 7)
        } else if fcr >= 30 {
            (12, 8)
        } else if fcr >= 18 {
            (13, 8)
        } else if fcr >= 9 {
            (14, 9)
        } else {
            (15, 9)
        }
    }

    pub(crate) fn compute_caster_dps(self, s: Stats, c: &BuildConstraints) -> f64 {
        CasterDpsPrecomp::new(&s, s.cold_sunder, c).eval(0)
    }

    #[inline]
    pub(crate) fn prepare_caster_dps<'a>(
        self,
        s: &Stats,
        cold_sunder: i32,
        c: &'a BuildConstraints,
    ) -> CasterDpsPrecomp<'a> {
        CasterDpsPrecomp::new(s, cold_sunder, c)
    }
}

#[inline]
fn cm_pierce_at(has_cm: bool, cm_lvl: i32) -> i32 {
    if has_cm && cm_lvl >= 1 {
        -(20 + 5 * (cm_lvl - 1))
    } else {
        0
    }
}

#[inline]
fn compute_ele_res_mult(
    target_res: i32,
    immune_pct: i32,
    cm_pierce: i32,
    gear_pierce: i32,
    has_sunder: bool,
) -> f64 {
    if immune_pct > 0 && target_res < 100 {
        let w = f64::from(immune_pct) / 100.0;
        let eff_ni = (target_res + cm_pierce - gear_pierce).clamp(-100, 100);
        let mult_ni = f64::from(100 - eff_ni) / 100.0;
        let mult_ci = if has_sunder {
            let eff_ci = (95 + cm_pierce / 5 - gear_pierce).clamp(-100, 100);
            f64::from(100 - eff_ci) / 100.0
        } else {
            0.0
        };
        (1.0 - w) * mult_ni + w * mult_ci
    } else if target_res >= 100 {
        if has_sunder {
            let eff = (95 + cm_pierce / 5 - gear_pierce).clamp(-100, 100);
            f64::from(100 - eff) / 100.0
        } else {
            0.0
        }
    } else {
        let eff = (target_res + cm_pierce - gear_pierce).clamp(-100, 100);
        f64::from(100 - eff) / 100.0
    }
}

/// Loop-invariant precomputation for repeated caster DPS evaluations that vary only
/// `add_class_skills` (e.g., across a charm Pareto frontier in `mf_speed_caster_score_ub`).
pub(crate) enum CasterDpsPrecomp<'a> {
    Zero,
    Spell {
        caster: &'a CasterSkillModel,
        base_spell: i32,
        base_aura: i32,
        has_cm: bool,
        base_cm_lvl: i32,
        target_res: i32,
        immune_pct: i32,
        gear_pierce: i32,
        gear_dmg_pct: i32,
        has_sunder: bool,
        scale: f64,
    },
    Blizzard {
        caster: &'a CasterSkillModel,
        base_blizz: i32,
        base_filler: i32,
        has_cm: bool,
        base_cm_lvl: i32,
        target_cr: i32,
        cold_immune_pct: i32,
        gear_cold_pierce: i32,
        has_sunder: bool,
        cold_dmg_mult: f64,
        blizz_scale: f64,
        filler_scale: f64,
        k_idle: f64,
        inv_cd: f64,
        k_over: f64,
        inv_over: f64,
    },
}

impl<'a> CasterDpsPrecomp<'a> {
    #[inline]
    pub(crate) fn new(s: &Stats, cold_sunder: i32, c: &'a BuildConstraints) -> Self {
        let Some(caster) = c.skills.caster() else {
            return Self::Zero;
        };
        let targets = f64::from(c.target.targets.max(1));
        if !caster.spell_dmg.is_empty() {
            let target_mult = if caster.spell_is_aoe { targets } else { 1.0 };
            let (cast_f, action_f) = if c.character.char_class == CharClass::Paladin {
                OffenseProfile::paladin_cast_and_action_frames(s.fcr)
            } else if caster.spell_uses_light_fcr {
                OffenseProfile::sorc_lightning_cast_and_action_frames(s.fcr)
            } else {
                OffenseProfile::sorc_cast_and_action_frames(s.fcr)
            };
            let cycle_f = if caster.spell_cooldown_frames > 0 {
                cast_f.max(action_f + caster.spell_cooldown_frames)
            } else {
                cast_f
            };
            return Self::Spell {
                caster,
                base_spell: s.all_skills + s.class_skills + s.action_skill_bonus,
                base_aura: s.all_skills + s.class_skills + s.aura_skill_bonus,
                has_cm: caster.spell_element == 1 && (caster.cm_base_lvl > 0 || s.cm_skills > 0),
                base_cm_lvl: caster.cm_base_lvl + s.all_skills + s.class_skills + s.cm_skills,
                target_res: c.target.target_cold_res,
                immune_pct: c.target.cold_immune_pct.clamp(0, 100),
                gear_pierce: s.cold_pierce.max(0),
                gear_dmg_pct: s.cold_dmg_pct.max(0),
                has_sunder: cold_sunder > 0,
                scale: target_mult * (25.0 / f64::from(cycle_f)),
            };
        }
        if caster.blizz_dmg.is_empty() {
            return Self::Zero;
        }
        let (cast_f, action_f) = OffenseProfile::sorc_cast_and_action_frames(s.fcr);
        let cd_ready = action_f + 45;
        let rem = (cd_ready - cast_f).max(0);
        let k_idle = rem / cast_f;
        let k_over = (rem + cast_f - 1) / cast_f;
        let cycle_over = (1 + k_over) * cast_f;
        Self::Blizzard {
            caster,
            base_blizz: s.all_skills + s.class_skills + s.blizz_skills,
            base_filler: s.all_skills + s.class_skills + s.action_skill_bonus,
            has_cm: caster.cm_base_lvl > 0 || s.cm_skills > 0,
            base_cm_lvl: caster.cm_base_lvl + s.all_skills + s.class_skills + s.cm_skills,
            target_cr: c.target.target_cold_res,
            cold_immune_pct: c.target.cold_immune_pct.clamp(0, 100),
            gear_cold_pierce: s.cold_pierce.max(0),
            has_sunder: cold_sunder > 0,
            cold_dmg_mult: 1.0 + f64::from(s.cold_dmg_pct.max(0)) / 100.0,
            blizz_scale: 3.0 * targets,
            filler_scale: if caster.filler_is_aoe { targets } else { 1.0 },
            k_idle: f64::from(k_idle),
            inv_cd: 25.0 / f64::from(cd_ready),
            k_over: f64::from(k_over),
            inv_over: 25.0 / f64::from(cycle_over),
        }
    }

    #[inline]
    pub(crate) fn eval(&self, add_class_skills: i32) -> f64 {
        match *self {
            Self::Zero => 0.0,
            Self::Spell {
                caster,
                base_spell,
                base_aura,
                has_cm,
                base_cm_lvl,
                target_res,
                immune_pct,
                gear_pierce,
                gear_dmg_pct,
                has_sunder,
                scale,
            } => {
                let eff_spell = (base_spell + add_class_skills).max(0) as usize;
                let base_dmg = caster.spell_dmg[eff_spell.min(caster.spell_dmg.len() - 1)];
                if caster.spell_element == 0 {
                    let aura_mult = if caster.spell_aura_mult.is_empty() {
                        1.0
                    } else {
                        let eff_aura = (base_aura + add_class_skills).max(0) as usize;
                        caster.spell_aura_mult[eff_aura.min(caster.spell_aura_mult.len() - 1)]
                    };
                    return base_dmg * aura_mult * scale;
                }
                let cm_pierce = cm_pierce_at(has_cm, base_cm_lvl + add_class_skills);
                let ele_res_mult = compute_ele_res_mult(
                    target_res,
                    immune_pct,
                    cm_pierce,
                    gear_pierce,
                    has_sunder,
                );
                let mastery_pct = if caster.spell_mastery_pct.is_empty() {
                    0
                } else {
                    let eff_aura = (base_aura + add_class_skills).max(0) as usize;
                    caster.spell_mastery_pct[eff_aura.min(caster.spell_mastery_pct.len() - 1)]
                };
                let ele_dmg_mult = 1.0 + f64::from(mastery_pct + gear_dmg_pct) / 100.0;
                base_dmg * ele_dmg_mult * ele_res_mult * scale
            }
            Self::Blizzard {
                caster,
                base_blizz,
                base_filler,
                has_cm,
                base_cm_lvl,
                target_cr,
                cold_immune_pct,
                gear_cold_pierce,
                has_sunder,
                cold_dmg_mult,
                blizz_scale,
                filler_scale,
                k_idle,
                inv_cd,
                k_over,
                inv_over,
            } => {
                let cm_pierce = cm_pierce_at(has_cm, base_cm_lvl + add_class_skills);
                let cold_res_mult = compute_ele_res_mult(
                    target_cr,
                    cold_immune_pct,
                    cm_pierce,
                    gear_cold_pierce,
                    has_sunder,
                );
                let cold_mult = cold_dmg_mult * cold_res_mult;
                let eff_blizz = (base_blizz + add_class_skills).max(0) as usize;
                let blizz_per_cast = caster.blizz_dmg[eff_blizz.min(caster.blizz_dmg.len() - 1)]
                    * cold_mult
                    * blizz_scale;

                if caster.filler_dmg.is_empty() {
                    return blizz_per_cast * inv_cd;
                }

                let eff_filler = (base_filler + add_class_skills).max(0) as usize;
                let filler_per_cast = caster.filler_dmg
                    [eff_filler.min(caster.filler_dmg.len() - 1)]
                    * cold_mult
                    * filler_scale;

                let dps_idle = (blizz_per_cast + k_idle * filler_per_cast) * inv_cd;
                let dps_over = (blizz_per_cast + k_over * filler_per_cast) * inv_over;
                dps_idle.max(dps_over)
            }
        }
    }
}

impl OffenseProfile {
    pub(crate) fn weapon_anim_key(
        self,
        mode: SearchMode,
        min_dps: i32,
        hand: HandWeapon,
    ) -> WeaponAnimKey {
        if !(matches!(
            mode,
            SearchMode::Leveling
                | SearchMode::LevelingRes
                | SearchMode::Survival
                | SearchMode::MfSpeed
        ) || min_dps > 0)
            || self == Self::Caster
        {
            return WeaponAnimKey::default();
        }
        if self == Self::Smite {
            WeaponAnimKey {
                wsm: hand.wsm,
                ..WeaponAnimKey::default()
            }
        } else {
            WeaponAnimKey {
                can_zeal: hand.can_zeal,
                wclass: hand.wclass,
                wsm: hand.wsm,
                str_pct: hand.str_pct,
                dex_pct: hand.dex_pct,
                splash_fire: hand.splash_fire,
                splash_fire_2x: hand.splash_fire_2x,
            }
        }
    }

    fn ias_bp_for_min_speed(min_speed: i32, wsm: i32, skill_eias: i32) -> i32 {
        let min_net_eias = ((100 * min_speed + 255) / 256 - 100).max(-85);
        let min_eias = (min_net_eias + wsm - skill_eias).max(0);
        if min_eias <= 0 {
            0
        } else {
            let denom = (120 - min_eias).max(1);
            (120 * min_eias + denom - 1) / denom
        }
    }

    pub(crate) fn attack_speed(self, wclass: WeaponClass, wsm: i32, ias: i32) -> (i32, i32) {
        let clamped_ias = ias.max(0);
        let eias = (120 * clamped_ias) / (120 + clamped_ias);
        let net_eias = (eias - wsm).clamp(-85, 75);
        let speed = (256 * (100 + net_eias)) / 100;
        let (frames, min_speed) = if self == Self::Jab {
            let fpd = 14;
            let f = (256 * fpd + speed - 1) / speed;
            let ms = (256 * fpd + f - 1) / f;
            (f, ms)
        } else if self == Self::Frenzy {
            // Act 5 Frenzy Mercenary sequence: 17-frame base delivering 2 hits per cycle (max 10f = 5.0 fpa).
            let fpd = 17;
            let f = (256 * fpd + speed - 1) / speed;
            let ms = (256 * fpd + f - 1) / f;
            (f, ms)
        } else if self == Self::Bash {
            // Act 5 2H Mercenary Bash: 16-frame base sword animation (1 hit per cycle).
            let fpd = 16;
            let f = (256 * fpd + speed - 1) / speed - 1;
            let ms = (256 * fpd + f) / (f + 1);
            (f, ms)
        } else if self == Self::Smite {
            let fpd = 12;
            let f = (256 * fpd + speed - 1) / speed - 1;
            let ms = (256 * fpd + f) / (f + 1);
            (f, ms)
        } else if self == Self::Zeal && !wclass.is_ranged() {
            let af = wclass.action_frame();
            let f = (256 * af + speed - 1) / speed;
            let ms = (256 * af + f - 1) / f;
            (f, ms)
        } else {
            let fpd = wclass.frames_per_dir();
            let f = (256 * fpd + speed - 1) / speed - 1;
            let ms = (256 * fpd + f) / (f + 1);
            (f, ms)
        };
        (Self::ias_bp_for_min_speed(min_speed, wsm, 0), frames)
    }

    /// Return `(hits_per_sec, ias_bp, display_frames, last_frames, used_zeal)` using exact D2R rollback frames.
    pub(crate) fn attack_rate_and_frames(
        self,
        hand: HandWeapon,
        ias: i32,
        zeal_hits: i32,
        skill_eias: i32,
    ) -> (f64, i32, i32, i32, bool) {
        let clamped_ias = ias.max(0);
        let eias = (120 * clamped_ias) / (120 + clamped_ias);
        let net_eias = (eias + skill_eias - hand.wsm).clamp(-85, 75);
        let speed = (256 * (100 + net_eias)) / 100;

        if self == Self::Jab {
            // Act 2 Mercenary Jab: 14-frame base animation delivering 2 hits per cycle.
            let fpd = 14;
            let f_jab = (256 * fpd + speed - 1) / speed;
            let ms = (256 * fpd + f_jab - 1) / f_jab;
            let rate = 50.0 / f64::from(f_jab.max(1));
            (
                rate,
                Self::ias_bp_for_min_speed(ms, hand.wsm, skill_eias),
                f_jab,
                0,
                false,
            )
        } else if self == Self::Frenzy {
            // Act 5 Frenzy Mercenary: 17-frame base sequence delivering 2 hits per cycle.
            let fpd = 17;
            let f_frenzy = (256 * fpd + speed - 1) / speed;
            let ms = (256 * fpd + f_frenzy - 1) / f_frenzy;
            let rate = 50.0 / f64::from(f_frenzy.max(1));
            (
                rate,
                Self::ias_bp_for_min_speed(ms, hand.wsm, skill_eias),
                f_frenzy,
                0,
                false,
            )
        } else if self == Self::Bash {
            // Act 5 2H Mercenary Bash: 16-frame base sword swing (1 hit per cycle).
            let fpd = 16;
            let f_bash = (256 * fpd + speed - 1) / speed - 1;
            let ms = (256 * fpd + f_bash) / (f_bash + 1);
            let rate = 25.0 / f64::from(f_bash.max(1));
            (
                rate,
                Self::ias_bp_for_min_speed(ms, hand.wsm, skill_eias),
                f_bash,
                0,
                false,
            )
        } else if self == Self::Zeal && hand.can_zeal && zeal_hits >= 2 {
            let af = hand.wclass.action_frame();
            let f_rollback = (256 * af + speed - 1) / speed;
            let ms_rollback = (256 * af + f_rollback - 1) / f_rollback;
            let fpd = hand.wclass.frames_per_dir();
            let f_last = (256 * fpd + speed - 1) / speed - 1;
            let ms_last = (256 * fpd + f_last) / (f_last + 1);
            let cycle = (zeal_hits - 1) * f_rollback + f_last;
            let rate = (25.0 * f64::from(zeal_hits)) / f64::from(cycle.max(1));
            (
                rate,
                Self::ias_bp_for_min_speed(ms_rollback.max(ms_last), hand.wsm, skill_eias),
                f_rollback,
                f_last,
                true,
            )
        } else {
            let fpd = if self == Self::Smite {
                12
            } else {
                hand.wclass.frames_per_dir()
            };
            let f_normal = (256 * fpd + speed - 1) / speed - 1;
            let ms = (256 * fpd + f_normal) / (f_normal + 1);
            let rate = 25.0 / f64::from(f_normal.max(1));
            (
                rate,
                Self::ias_bp_for_min_speed(ms, hand.wsm, skill_eias),
                f_normal,
                0,
                false,
            )
        }
    }

    /// Effective attack rate (hits/sec) accounting for cold chill when lacking CBF.
    ///
    /// In D2R, cold chill applies `-50` EIAS before the `[-85, 75]` clamp, so builds with
    /// excess uncapped EIAS (e.g. dual Phase Blades + Frenzy + Treachery) lose far less speed
    /// than slow low-EIAS setups. Strictly monotone non-decreasing in `ias`, `skill_eias`, and `has_cbf`.
    #[inline]
    pub(crate) fn effective_rate_with_chill(
        self,
        hand: HandWeapon,
        ias: i32,
        zeal_hits: i32,
        skill_eias: i32,
        has_cbf: bool,
        unchilled_rate: f64,
    ) -> f64 {
        if has_cbf {
            unchilled_rate
        } else {
            let chilled_rate = self
                .attack_rate_and_frames(hand, ias, zeal_hits, skill_eias - CHILL_EIAS_PENALTY)
                .0;
            (1.0 - NO_CBF_CHILL_UPTIME) * unchilled_rate + NO_CBF_CHILL_UPTIME * chilled_rate
        }
    }

    /// Convert continuous DPS to an exact strictly-monotone integer score.
    #[inline]
    pub(crate) fn dps_score(dps: f64) -> i32 {
        if dps <= 0.0 || !dps.is_finite() {
            0
        } else {
            dps.floor().clamp(0.0, f64::from(i32::MAX)) as i32
        }
    }

    /// Compute detailed melee DPS breakdown (`eff_dps`, `raw_dps`, AR, CTH, IAS/frames, Zeal flag).
    ///
    /// Expects `s.str_bonus` and `s.dex_bonus` to be total character strength/dexterity
    /// (`c.character.base_str + gear + charms`), matching `ub_ch` in `search.rs`.
    pub(crate) fn compute_dps_detailed(
        self,
        hand: HandWeapon,
        s: Stats,
        c: &BuildConstraints,
    ) -> DpsBreakdown {
        self.fast_leaf_dps(hand, s, c).eval_detailed()
    }

    pub(crate) fn compute_dps(
        self,
        hand: HandWeapon,
        s: Stats,
        c: &BuildConstraints,
    ) -> (f64, i32, i32, i32, bool) {
        let d = self.compute_dps_detailed(hand, s, c);
        (
            d.eff_dps,
            d.ias_bp,
            d.display_frames,
            d.last_frames,
            d.used_zeal,
        )
    }

    pub(crate) fn compute_eff_dps(self, hand: HandWeapon, s: Stats, c: &BuildConstraints) -> f64 {
        self.fast_leaf_dps(hand, s, c).eval_eff_dps()
    }

    /// Build a fast precomputed DPS evaluator at fixed `leaf` (only pure AR/flat/psn vary).
    pub(crate) fn fast_leaf_dps(
        self,
        hand: HandWeapon,
        leaf: Stats,
        c: &BuildConstraints,
    ) -> FastLeafDps {
        let is_smite = self == Self::Smite;
        let is_jab = self == Self::Jab;
        let melee = c.skills.melee();
        let action_hits = melee.map_or(&[][..], |m| m.action_hits.as_slice());
        let action_ed_tbl = melee.map_or(&[][..], |m| m.action_ed.as_slice());
        let action_ar_tbl = melee.map_or(&[][..], |m| m.action_ar_pct.as_slice());
        let aura_ar_tbl = melee.map_or(&[][..], |m| m.aura_ar_pct.as_slice());
        let aura_target_def_tbl = melee.map_or(&[][..], |m| m.aura_target_def_pct.as_slice());
        let aura_hit_tbl = melee.map_or(&[][..], |m| m.aura_hit_dmg.as_slice());
        let aura_pulse_tbl = melee.map_or(&[][..], |m| m.aura_pulse_dps.as_slice());
        let aura_ed_tbl = melee.map_or(&[][..], |m| m.aura_ed.as_slice());
        let aura_ias_tbl = melee.map_or(&[][..], |m| m.aura_ias.as_slice());
        let action_ias_tbl = melee.map_or(&[][..], |m| m.action_ias.as_slice());
        let aura_is_fire = !is_smite && melee.is_some_and(|m| m.aura_is_fire);
        let holy_shield_base_lvl = c.skills.holy_shield_base_lvl();

        let eff_action =
            (leaf.all_skills + leaf.class_skills + leaf.action_skill_bonus).max(0) as usize;
        let eff_aura =
            (leaf.all_skills + leaf.class_skills + leaf.aura_skill_bonus).max(0) as usize;

        let hits = if action_hits.is_empty() {
            1
        } else {
            action_hits[eff_action.min(action_hits.len() - 1)].max(1)
        };
        let aura_eias = if !aura_ias_tbl.is_empty() {
            aura_ias_tbl[eff_aura.min(aura_ias_tbl.len() - 1)]
        } else {
            0
        };
        let item_fanat_eias = if leaf.item_fanat_lvl > 0 {
            let slvl = leaf.item_fanat_lvl;
            10 + (30 * ((110 * slvl) / (slvl + 6))) / 100
        } else {
            0
        };
        let action_eias = if !action_ias_tbl.is_empty() {
            action_ias_tbl[eff_action.min(action_ias_tbl.len() - 1)]
        } else {
            0
        };
        let skill_eias = aura_eias.max(item_fanat_eias) + action_eias;
        let (rate, ias_bp, display_frames, last_frames, used_zeal) =
            self.attack_rate_and_frames(hand, leaf.ias, hits, skill_eias);
        let action_ed =
            if (used_zeal || is_smite || is_jab || matches!(self, Self::Frenzy | Self::Bash))
                && !action_ed_tbl.is_empty()
            {
                action_ed_tbl[eff_action.min(action_ed_tbl.len() - 1)]
            } else {
                0
            };
        let aura_ed = if !aura_ed_tbl.is_empty() {
            aura_ed_tbl[eff_aura.min(aura_ed_tbl.len() - 1)]
        } else {
            0
        };

        let (str_pct, dex_pct) = if is_smite {
            (100, 0)
        } else {
            (hand.str_pct, hand.dex_pct)
        };
        let total_str = leaf.str_bonus.max(0);
        let total_dex = leaf.dex_bonus.max(0);
        let stat_ed = (total_str * str_pct + total_dex * dex_pct) / 100;

        let target_type = c.target.target_type;
        let (demon_w, undead_w) = if is_smite {
            (0.0, 0.0)
        } else if matches!(target_type, TargetType::Boss) {
            (1.0, 0.0)
        } else {
            (1.0 / 3.0, 1.0 / 3.0)
        };
        let base_ed_int = action_ed + aura_ed + leaf.off_ed;
        let ed_du =
            f64::from(leaf.ed_demon.max(0)) * demon_w + f64::from(leaf.ed_undead.max(0)) * undead_w;
        let eff_ed = f64::from((stat_ed + base_ed_int).max(0)) + ed_du;

        let crit_mult = if is_smite {
            1.0
        } else {
            let ds_prob = f64::from(leaf.ds.clamp(0, 100)) / 100.0;
            let cs_prob = if leaf.cs_oskill > 0 {
                let slvl = (leaf.cs_oskill + leaf.all_skills).max(1);
                let pct = 5 + (75 * ((110 * slvl) / (slvl + 6))) / 100;
                f64::from(pct.clamp(0, 100)) / 100.0
            } else {
                0.0
            };
            1.0 + (1.0 - (1.0 - ds_prob) * (1.0 - cs_prob))
        };
        let phys_scale = (1.0 + eff_ed / 100.0) * crit_mult;

        let class = c.character.char_class;
        let dex_base_ar = c.character.base_ar + class.base_ar_from_dex(total_dex);
        let act_ar_pct = if !is_smite
            && (used_zeal
                || is_jab
                || matches!(self, Self::Frenzy | Self::Bash)
                || (self == Self::Melee && !hand.wclass.is_ranged()))
            && !action_ar_tbl.is_empty()
        {
            action_ar_tbl[eff_action.min(action_ar_tbl.len() - 1)]
        } else {
            0
        };
        let aura_ar_pct = if !is_smite && !aura_ar_tbl.is_empty() {
            aura_ar_tbl[eff_aura.min(aura_ar_tbl.len() - 1)]
        } else {
            0
        };
        let total_ar_pct = (leaf.ar_pct + act_ar_pct + aura_ar_pct).max(0);
        let itd_active = !is_smite && leaf.itd > 0 && target_type.allows_itd();
        let conv_red = if is_smite {
            0
        } else {
            let native_conv_red = if aura_target_def_tbl.is_empty() {
                0
            } else {
                aura_target_def_tbl[eff_aura.min(aura_target_def_tbl.len() - 1)]
            };
            native_conv_red.max(leaf.item_conv_def_pct)
        };
        // In D2R, Conviction's defense reduction and gear -% Target Defense stack multiplicatively,
        // and gear -% Target Defense is halved against Champions, Uniques, and Bosses.
        let conv_mult = f64::from(100 - conv_red.clamp(0, 100)) / 100.0;
        let gear_red = target_type.gear_target_def_reduction(leaf.target_def_pct);
        let gear_mult = f64::from(100 - gear_red) / 100.0;
        let eff_dr = if is_smite {
            0.0
        } else {
            f64::from(c.target.target_def.max(0)) * conv_mult * gear_mult
        };
        let cth_lvl_mult = if is_smite || c.target.target_lvl <= 0 {
            1.0
        } else {
            let clvl_f = f64::from(c.character.char_level.max(1));
            let mlvl_f = f64::from(c.target.target_lvl);
            2.0 * clvl_f / (clvl_f + mlvl_f)
        };

        let p_dec = f64::from(leaf.ctc_decrep_pct.clamp(0, 100)) / 100.0;
        let d_aura_hit = if is_smite || aura_hit_tbl.is_empty() {
            0.0
        } else {
            aura_hit_tbl[eff_aura.min(aura_hit_tbl.len() - 1)]
        };
        let d_aura_pulse = if is_smite || aura_pulse_tbl.is_empty() {
            0.0
        } else {
            aura_pulse_tbl[eff_aura.min(aura_pulse_tbl.len() - 1)]
        };
        let targets = f64::from(c.target.targets.max(1));
        let d_splash_fire = if !is_smite && hand.splash_fire {
            hand.splash_fire_2x.max_zero().to_f64() * targets
        } else {
            0.0
        };

        let cb_frac = match (target_type, !is_smite && hand.wclass.is_ranged()) {
            (TargetType::Trash, false) => 0.25,
            (TargetType::Trash, true) | (_, false) => 0.125,
            (_, true) => 0.0625,
        };
        let p_cb = f64::from(leaf.cb.clamp(0, 100)) / 100.0;
        let target_hp = f64::from(c.target.target_hp.max(0));

        let p_ow = f64::from(leaf.ow.clamp(0, 100)) / 100.0;
        let ow_target_mult = if matches!(target_type, TargetType::Trash) {
            1.0
        } else {
            0.5
        };
        let clvl_i = c.character.char_level.max(1);
        let clvl = f64::from(clvl_i);
        let ow_raw_tick = if clvl_i <= 15 {
            9.0 * clvl + 40.0
        } else if clvl_i <= 30 {
            18.0 * clvl - 95.0
        } else if clvl_i <= 45 {
            27.0 * clvl - 365.0
        } else if clvl_i <= 60 {
            36.0 * clvl - 770.0
        } else {
            45.0 * clvl - 1310.0
        };
        let ow_base_dps = 25.0 * ow_raw_tick / 256.0 * ow_target_mult;

        let p_static = f64::from(leaf.ctc_static_pct.clamp(0, 100)) / 100.0;
        let target_lr = c.target.target_light_res.clamp(-100, 100);
        let static_res_mult = if target_lr >= 100 {
            0.0
        } else {
            f64::from(100 - target_lr) / 100.0
        };
        let static_frac = (0.25 * static_res_mult).clamp(0.0, 0.999_999);
        let d_orb_hit = leaf.ctc_orb_dmg_2x.max_zero().to_f64() * targets.min(3.0);

        let (pierce_p, max_extra_pierce) =
            if !is_smite && hand.wclass.is_ranged() && c.target.targets > 1 && leaf.pierce > 0 {
                (
                    f64::from(leaf.pierce.clamp(0, 100)) / 100.0,
                    (c.target.targets - 1).min(4),
                )
            } else {
                (0.0, 0)
            };

        // Exploding Arrow's AoE blast is auto-hit and carries flat fire and Holy Fire on-hit damage
        // across all targets even when the physical arrow misses the AR roll. Note `pid 158`
        // (`item_explosivearrow`) uses weapon `ar_pct` rather than Amazon skill ToHit%, and
        // `d_aura_hit * targets` is counted once per target in `auto_hit_attack` (keeping prior
        // raw_dps parity rather than double-counting direct arrow + splash on the primary target).
        let (base_direct_non_phys, base_auto_hit) = if !is_smite && hand.splash_fire {
            let (direct_aura, auto_aura) = if aura_is_fire {
                (0.0, d_aura_hit * targets)
            } else {
                (d_aura_hit, 0.0)
            };
            (direct_aura + d_orb_hit, d_splash_fire + auto_aura)
        } else {
            (d_aura_hit + d_orb_hit, d_splash_fire)
        };

        let hit_block_mult = if is_smite {
            1.0
        } else {
            f64::from(100 - c.target.target_block_pct.clamp(0, 75)) / 100.0
        };
        let boss_dmg_mult = f64::from(c.target.boss_dmg_mult_pct.clamp(1, 100)) / 100.0;
        let target_pr = c.target.target_phys_res.clamp(-100, 100);
        let cursed_pr = if target_pr >= 100 {
            (target_pr - 10).max(-100)
        } else {
            (target_pr - 50).max(-100)
        };
        let base_phys_res_mult = f64::from(100 - target_pr) / 100.0;
        let cursed_phys_res_mult = f64::from(100 - cursed_pr) / 100.0;
        let base_cb_res_mult = f64::from(100 - target_pr.max(0)) / 100.0;
        let cursed_cb_res_mult = f64::from(100 - cursed_pr.max(0)) / 100.0;

        let hs_dmg_2x = if is_smite && holy_shield_base_lvl > 0 {
            let hs_slvl =
                (holy_shield_base_lvl + leaf.all_skills + leaf.class_skills + leaf.def_skill)
                    .max(1);
            holy_shield_smite_dmg_2x(hs_slvl)
        } else {
            Half::ZERO
        };
        let phys_2x_0 = if is_smite {
            hs_dmg_2x + leaf.flat_phys_2x
        } else {
            hand.phys_2x + c.character.base_phys_2x + leaf.flat_phys_2x
        };

        let psn_exp = (2.0 * rate).max(1.0);
        let chilled_eff_rate =
            self.effective_rate_with_chill(hand, leaf.ias, hits, skill_eias, leaf.cbf > 0, rate);
        let fhr_uptime = if is_jab {
            let fhr_f = f64::from(act2_merc_fhr_frames(leaf.fhr));
            let extra_targets = f64::from((c.target.targets - 1).clamp(0, 4));
            let aura_slow = c
                .skills
                .aura_slow_pct(leaf.all_skills + leaf.class_skills + leaf.aura_skill_bonus);
            let eff_slow = c.target.target_type.effective_attack_slow_pct(
                leaf.slow_target_pct,
                aura_slow,
                c.target.targets,
            );
            let slow_interval_mult = 1.0 / (1.0 - eff_slow / 100.0);
            let recovery_interval = (75.0 / (1.0 + 0.15 * extra_targets)) * slow_interval_mult;
            recovery_interval / (recovery_interval + fhr_f)
        } else {
            1.0
        };
        let eff_rate = chilled_eff_rate * fhr_uptime;
        let mut fast = FastLeafDps {
            is_smite,
            rate,
            eff_rate,
            ias_bp,
            display_frames,
            last_frames,
            used_zeal,
            phys_scale,
            base_ar: c.character.base_ar,
            dex_base_ar,
            leaf_ar: if is_smite { 0 } else { leaf.ar },
            total_ar_pct,
            eff_dr,
            cth_lvl_mult,
            itd_active,
            cth_is_const: false,
            const_cth: 1.0,
            p_dec,
            p_ow,
            ow_base_dps,
            pierce_p,
            max_extra_pierce,
            psn_exp,
            const_decrep_mult: 1.0,
            const_cb_r_eff: 0.0,
            const_cb_neg_ln: 0.0,
            const_top_r_eff: 0.0,
            const_top_neg_ln: 0.0,
            const_pierce_mult: 1.0,
            const_ow_dps: 0.0,
            const_psn_prob: 0.0,
            hit_block_mult,
            boss_dmg_mult,
            base_phys_res_mult,
            cursed_phys_res_mult,
            base_cb_res_mult,
            cursed_cb_res_mult,
            p_cb,
            cb_frac,
            p_static,
            static_frac,
            target_hp,
            targets,
            splash_fire: !is_smite && hand.splash_fire,
            phys_2x_0,
            flat_fire_2x_0: if is_smite {
                Half::ZERO
            } else {
                leaf.flat_fire_2x
            },
            flat_elem_2x_0: if is_smite {
                Half::ZERO
            } else {
                leaf.flat_elem_2x
            },
            psn_2x_0: if is_smite {
                Half::ZERO
            } else {
                leaf.psn_dps_2x
            },
            ctc_venom_2x: if is_smite {
                Half::ZERO
            } else {
                leaf.ctc_venom_dps_2x.max_zero()
            },
            base_direct_non_phys,
            base_auto_hit,
            base_aura_pulse_dps: d_aura_pulse * targets,
            base_str: leaf.str_bonus,
            base_dex: leaf.dex_bonus,
            str_pct,
            dex_pct,
            base_ed_int,
            ed_du,
            crit_mult,
            class,
        };
        fast.init_cth_const();
        fast
    }

    pub(crate) fn score(self, eff_primary: i32, ias_bp: i32, cb: i32) -> i32 {
        match self {
            Self::Caster => eff_primary,
            Self::Melee | Self::Zeal | Self::Jab | Self::Frenzy | Self::Bash => {
                eff_primary * 20 + (ias_bp.min(80) * 3) / 2
            }
            Self::Smite => cb.min(100) * 4 + ias_bp.min(80) * 2 + eff_primary * 10,
        }
    }

    pub(crate) fn score_stats(self, s: Stats) -> i32 {
        self.score(s.primary_power_skills(), s.ias, s.cb)
    }
}

/// Fraction of combat time spent chilled when lacking Cannot Be Frozen (CBF).
pub(crate) const NO_CBF_CHILL_UPTIME: f64 = 0.30;
/// D2R standard cold chill EIAS penalty (`attackrate = -50`), applied before the `[-85, 75]` clamp.
pub(crate) const CHILL_EIAS_PENALTY: i32 = 50;

#[derive(Clone, Copy, Default)]
pub(crate) struct FastLeafDps {
    pub(crate) is_smite: bool,
    pub(crate) rate: f64,
    pub(crate) eff_rate: f64,
    pub(crate) ias_bp: i32,
    pub(crate) display_frames: i32,
    pub(crate) last_frames: i32,
    pub(crate) used_zeal: bool,
    pub(crate) phys_scale: f64,
    pub(crate) base_ar: i32,
    pub(crate) dex_base_ar: i32,
    pub(crate) leaf_ar: i32,
    pub(crate) total_ar_pct: i32,
    pub(crate) eff_dr: f64,
    pub(crate) cth_lvl_mult: f64,
    pub(crate) itd_active: bool,
    pub(crate) cth_is_const: bool,
    pub(crate) const_cth: f64,
    pub(crate) p_dec: f64,
    pub(crate) p_ow: f64,
    pub(crate) ow_base_dps: f64,
    pub(crate) pierce_p: f64,
    pub(crate) max_extra_pierce: i32,
    pub(crate) psn_exp: f64,
    pub(crate) const_decrep_mult: f64,
    pub(crate) const_cb_r_eff: f64,
    pub(crate) const_cb_neg_ln: f64,
    pub(crate) const_top_r_eff: f64,
    pub(crate) const_top_neg_ln: f64,
    pub(crate) const_pierce_mult: f64,
    pub(crate) const_ow_dps: f64,
    pub(crate) const_psn_prob: f64,
    pub(crate) hit_block_mult: f64,
    pub(crate) boss_dmg_mult: f64,
    pub(crate) base_phys_res_mult: f64,
    pub(crate) cursed_phys_res_mult: f64,
    pub(crate) base_cb_res_mult: f64,
    pub(crate) cursed_cb_res_mult: f64,
    pub(crate) p_cb: f64,
    pub(crate) cb_frac: f64,
    pub(crate) p_static: f64,
    pub(crate) static_frac: f64,
    pub(crate) target_hp: f64,
    pub(crate) targets: f64,
    pub(crate) splash_fire: bool,
    pub(crate) phys_2x_0: Half,
    pub(crate) flat_fire_2x_0: Half,
    pub(crate) flat_elem_2x_0: Half,
    pub(crate) psn_2x_0: Half,
    pub(crate) ctc_venom_2x: Half,
    pub(crate) base_direct_non_phys: f64,
    pub(crate) base_auto_hit: f64,
    pub(crate) base_aura_pulse_dps: f64,
    pub(crate) base_str: i32,
    pub(crate) base_dex: i32,
    pub(crate) str_pct: i32,
    pub(crate) dex_pct: i32,
    pub(crate) base_ed_int: i32,
    pub(crate) ed_du: f64,
    pub(crate) crit_mult: f64,
    pub(crate) class: CharClass,
}

struct EvalCore {
    cth: f64,
    direct_hit: f64,
    auto_hit_attack: f64,
    psn_base: f64,
    eff_dps: f64,
    phys_dps: f64,
}

#[derive(Clone, Copy)]
pub(crate) struct CthEval {
    pub(crate) cth: f64,
    pub(crate) decrep_mult: f64,
    pub(crate) cb_r_eff: f64,
    pub(crate) cb_neg_ln: f64,
    pub(crate) top_r_eff: f64,
    pub(crate) top_neg_ln: f64,
    pub(crate) pierce_mult: f64,
    pub(crate) d_ow_dps: f64,
    pub(crate) psn_prob: f64,
}

impl FastLeafDps {
    /// Convert non-CB/non-Static DPS into effective DPS (`target_hp / TTK`) under geometric
    /// Crushing Blow + Hell Static Field (top-50% HP cap, scaled by Lightning Resistance) decay.
    ///
    /// Uses log-equivalent decay rates (`r_eff = 1 - (1 - f)^p_eff`) to eliminate Jensen's bias
    /// while remaining strictly monotone in `non_cb_dps`, CB/Static rates, and `rate`.
    #[inline(always)]
    fn apply_cb_ttk(
        non_cb_dps: f64,
        rate: f64,
        target_hp: f64,
        cb_r_eff: f64,
        cb_neg_ln: f64,
        top_r_eff: f64,
        top_neg_ln: f64,
    ) -> f64 {
        if target_hp <= 0.0 || top_r_eff <= 0.0 || top_neg_ln <= 0.0 || rate <= 0.0 {
            return non_cb_dps;
        }
        let d = non_cb_dps / rate;
        if d <= 0.0 {
            return 0.0;
        }
        let hits = if (top_neg_ln - cb_neg_ln).abs() <= 1e-12 {
            (cb_r_eff * target_hp / d).ln_1p() / cb_neg_ln
        } else {
            // Static Field applies only in the top 50% HP (`target_hp -> h_mid`);
            // below 50% HP (`h_mid -> 0`), only Crushing Blow + flat damage apply.
            let h_mid = 0.5 * target_hp;
            let hits_top =
                ((target_hp * top_r_eff + d) / (h_mid * top_r_eff + d)).ln() / top_neg_ln;
            let hits_bot = if cb_r_eff > 0.0 && cb_neg_ln > 0.0 {
                (cb_r_eff * h_mid / d).ln_1p() / cb_neg_ln
            } else {
                h_mid / d
            };
            hits_top + hits_bot
        };
        if hits <= 0.0 {
            non_cb_dps
        } else {
            target_hp * rate / hits
        }
    }

    #[inline(always)]
    fn compute_cth_multipliers(&self, cth: f64) -> (f64, f64, f64, f64, f64, f64, f64) {
        let land_prob = cth * self.hit_block_mult;
        let land_rate = self.rate * land_prob;
        let p_dec_up = if self.p_dec > 0.0 {
            1.0 - (1.0 - self.p_dec).powf((8.0 * land_rate).max(1.0))
        } else {
            0.0
        };
        let decrep_mult = self.base_phys_res_mult
            + (self.cursed_phys_res_mult - self.base_phys_res_mult) * p_dec_up;
        let cb_mult =
            self.base_cb_res_mult + (self.cursed_cb_res_mult - self.base_cb_res_mult) * p_dec_up;
        let f = (self.cb_frac * cb_mult).clamp(0.0, 0.999_999);
        let p_eff = self.p_cb * land_prob;
        let (cb_r_eff, cb_neg_ln) = if self.target_hp > 0.0 && f > 0.0 && p_eff > 0.0 {
            let neg_ln = -p_eff * (-f).ln_1p();
            let r_eff = -(-neg_ln).exp_m1();
            (r_eff, neg_ln)
        } else {
            (0.0, 0.0)
        };
        let p_static_eff = self.p_static * land_prob;
        let (top_r_eff, top_neg_ln) =
            if self.target_hp > 0.0 && self.static_frac > 0.0 && p_static_eff > 0.0 {
                let static_neg_ln = -p_static_eff * (-self.static_frac).ln_1p();
                let neg_ln = cb_neg_ln + static_neg_ln;
                let r_eff = -(-neg_ln).exp_m1();
                (r_eff, neg_ln)
            } else {
                (cb_r_eff, cb_neg_ln)
            };
        let pierce_mult = if !self.is_smite && self.max_extra_pierce > 0 && self.pierce_p > 0.0 {
            let mut eff_m = 1.0;
            let mut eff_pow = 1.0;
            for _ in 0..self.max_extra_pierce {
                eff_pow *= land_prob * self.pierce_p;
                eff_m += eff_pow;
            }
            eff_m
        } else {
            1.0
        };
        let d_ow_dps = if self.p_ow > 0.0 {
            self.ow_base_dps
                * self.boss_dmg_mult
                * (1.0 - (1.0 - self.p_ow).powf((8.0 * land_rate).max(1.0)))
        } else {
            0.0
        };
        (
            decrep_mult,
            cb_r_eff,
            cb_neg_ln,
            top_r_eff,
            top_neg_ln,
            pierce_mult,
            d_ow_dps,
        )
    }

    fn init_cth_const(&mut self) {
        let cth0 = if self.is_smite {
            1.0
        } else {
            self.cth_for_add_ar(0)
        };
        self.cth_is_const = self.is_smite || self.itd_active || self.eff_dr <= 0.0 || cth0 >= 0.95;
        if self.cth_is_const {
            self.const_cth = cth0;
            let land_prob = cth0 * self.hit_block_mult;
            let (decrep_mult, cb_r_eff, cb_neg_ln, top_r_eff, top_neg_ln, pierce_mult, d_ow_dps) =
                self.compute_cth_multipliers(cth0);
            self.const_decrep_mult = decrep_mult;
            self.const_cb_r_eff = cb_r_eff;
            self.const_cb_neg_ln = cb_neg_ln;
            self.const_top_r_eff = top_r_eff;
            self.const_top_neg_ln = top_neg_ln;
            self.const_pierce_mult = pierce_mult;
            self.const_ow_dps = d_ow_dps;
            self.const_psn_prob = if self.is_smite {
                0.0
            } else {
                1.0 - (1.0 - land_prob).powf(self.psn_exp)
            };
        }
    }

    pub(crate) fn with_non_skill_deltas(&self, d: NonSkillDeltas) -> Self {
        let mut out = *self;
        if d.str_bonus != 0 || d.dex_bonus != 0 {
            out.base_str += d.str_bonus;
            out.base_dex += d.dex_bonus;
            let total_str = out.base_str.max(0);
            let total_dex = out.base_dex.max(0);
            let stat_ed = (total_str * out.str_pct + total_dex * out.dex_pct) / 100;
            let eff_ed = f64::from((stat_ed + out.base_ed_int).max(0)) + out.ed_du;
            out.phys_scale = (1.0 + eff_ed / 100.0) * out.crit_mult;
            if d.dex_bonus != 0 {
                out.dex_base_ar = out.base_ar + out.class.base_ar_from_dex(total_dex);
            }
        }
        if !self.is_smite {
            out.leaf_ar += d.ar;
            out.phys_2x_0 += d.phys_2x;
            out.flat_fire_2x_0 += d.fire_2x;
            out.flat_elem_2x_0 += d.elem_2x;
            out.psn_2x_0 += d.psn_2x;
            if (d.dex_bonus != 0 || d.ar != 0)
                && (!self.cth_is_const || d.dex_bonus < 0 || d.ar < 0)
            {
                out.init_cth_const();
            }
        }
        out
    }

    #[inline]
    pub(crate) fn total_ar_for_add_ar(&self, add_ar: i32) -> i32 {
        let base_ar = (self.dex_base_ar + (self.leaf_ar + add_ar).max(0)).max(0);
        (i64::from(base_ar) * (100 + i64::from(self.total_ar_pct)) / 100) as i32
    }

    #[inline]
    pub(crate) fn cth_for_add_ar(&self, add_ar: i32) -> f64 {
        if self.itd_active || self.eff_dr <= 0.0 {
            return self.cth_lvl_mult.clamp(0.05, 0.95);
        }
        let total_ar = self.total_ar_for_add_ar(add_ar);
        let denom = f64::from(total_ar) + self.eff_dr;
        if denom <= 0.0 {
            self.cth_lvl_mult.clamp(0.05, 0.95)
        } else {
            (self.cth_lvl_mult * (f64::from(total_ar) / denom)).clamp(0.05, 0.95)
        }
    }

    #[inline(always)]
    fn eval_core_with_cth(
        &self,
        c: &mut CthEval,
        add_phys_2x: Half,
        add_elem_2x: Half,
        add_fire_2x: Half,
        add_psn_2x: Half,
    ) -> EvalCore {
        let eff_rate = self.eff_rate;
        if self.is_smite {
            let phys_avg = self.phys_2x_0.max_zero().to_f64();
            let direct_hit = (phys_avg * self.phys_scale * c.decrep_mult
                + self.base_direct_non_phys)
                * self.boss_dmg_mult;
            let non_cb_dps = direct_hit * eff_rate + c.d_ow_dps;
            let eff_dps = Self::apply_cb_ttk(
                non_cb_dps,
                eff_rate,
                self.target_hp,
                c.cb_r_eff,
                c.cb_neg_ln,
                c.top_r_eff,
                c.top_neg_ln,
            );
            let phys_dps =
                phys_avg * self.phys_scale * c.decrep_mult * self.boss_dmg_mult * self.eff_rate;
            return EvalCore {
                cth: 1.0,
                direct_hit,
                auto_hit_attack: 0.0,
                psn_base: 0.0,
                eff_dps,
                phys_dps,
            };
        }
        let land_prob = c.cth * self.hit_block_mult;
        let phys_avg = (self.phys_2x_0 + add_phys_2x).max_zero().to_f64();
        let d_phys = phys_avg * self.phys_scale * c.decrep_mult * self.boss_dmg_mult;
        let d_flat_fire =
            (self.flat_fire_2x_0 + add_fire_2x).max_zero().to_f64() * self.boss_dmg_mult;
        let d_elem_other =
            (self.flat_elem_2x_0 + add_elem_2x).max_zero().to_f64() * self.boss_dmg_mult;
        let direct_non_phys = self.base_direct_non_phys * self.boss_dmg_mult;
        let base_auto_hit = self.base_auto_hit * self.boss_dmg_mult;
        let (direct_hit, auto_hit_attack) = if self.splash_fire {
            (
                d_phys + d_elem_other + direct_non_phys,
                base_auto_hit + d_flat_fire * self.targets,
            )
        } else {
            (
                d_phys + d_flat_fire + d_elem_other + direct_non_phys,
                base_auto_hit,
            )
        };
        let psn_base = ((self.psn_2x_0 + add_psn_2x).max_zero() + self.ctc_venom_2x).to_f64()
            * self.boss_dmg_mult;
        let d_psn_dps = if psn_base > 0.0 {
            if c.psn_prob < 0.0 {
                c.psn_prob = 1.0 - (1.0 - land_prob).powf(self.psn_exp);
            }
            psn_base * c.psn_prob
        } else {
            0.0
        };
        let non_cb_dps = (direct_hit * land_prob + auto_hit_attack) * c.pierce_mult * eff_rate
            + self.base_aura_pulse_dps * self.boss_dmg_mult
            + c.d_ow_dps
            + d_psn_dps;
        let eff_dps = Self::apply_cb_ttk(
            non_cb_dps,
            eff_rate,
            self.target_hp,
            c.cb_r_eff,
            c.cb_neg_ln,
            c.top_r_eff,
            c.top_neg_ln,
        );
        let phys_dps = d_phys * land_prob * c.pierce_mult * eff_rate;
        EvalCore {
            cth: c.cth,
            direct_hit,
            auto_hit_attack,
            psn_base,
            eff_dps,
            phys_dps,
        }
    }

    #[inline(always)]
    fn eval_core(
        &self,
        add_ar: i32,
        add_phys_2x: Half,
        add_elem_2x: Half,
        add_fire_2x: Half,
        add_psn_2x: Half,
    ) -> EvalCore {
        let mut cth = self.eval_cth_no_psn(add_ar);
        self.eval_core_with_cth(&mut cth, add_phys_2x, add_elem_2x, add_fire_2x, add_psn_2x)
    }

    #[inline]
    pub(crate) fn eval_dps(
        &self,
        add_ar: i32,
        add_phys_2x: Half,
        add_elem_2x: Half,
        add_fire_2x: Half,
        add_psn_2x: Half,
    ) -> f64 {
        self.eval_core(add_ar, add_phys_2x, add_elem_2x, add_fire_2x, add_psn_2x)
            .eff_dps
    }

    #[inline]
    pub(crate) fn eval_eff_dps(&self) -> f64 {
        self.eval_core(0, Half::ZERO, Half::ZERO, Half::ZERO, Half::ZERO)
            .eff_dps
    }

    #[inline]
    pub(crate) fn const_cth_eval(&self) -> CthEval {
        CthEval {
            cth: self.const_cth,
            decrep_mult: self.const_decrep_mult,
            cb_r_eff: self.const_cb_r_eff,
            cb_neg_ln: self.const_cb_neg_ln,
            top_r_eff: self.const_top_r_eff,
            top_neg_ln: self.const_top_neg_ln,
            pierce_mult: self.const_pierce_mult,
            d_ow_dps: self.const_ow_dps,
            psn_prob: self.const_psn_prob,
        }
    }

    #[inline]
    pub(crate) fn eval_cth_no_psn(&self, add_ar: i32) -> CthEval {
        if self.cth_is_const {
            return self.const_cth_eval();
        }
        let cth = self.cth_for_add_ar(add_ar);
        let (decrep_mult, cb_r_eff, cb_neg_ln, top_r_eff, top_neg_ln, pierce_mult, d_ow_dps) =
            self.compute_cth_multipliers(cth);
        CthEval {
            cth,
            decrep_mult,
            cb_r_eff,
            cb_neg_ln,
            top_r_eff,
            top_neg_ln,
            pierce_mult,
            d_ow_dps,
            psn_prob: -1.0,
        }
    }

    #[inline(always)]
    pub(crate) fn eval_dps_with_cth(
        &self,
        c: &mut CthEval,
        add_phys_2x: Half,
        add_elem_2x: Half,
        add_fire_2x: Half,
        add_psn_2x: Half,
    ) -> f64 {
        self.eval_core_with_cth(c, add_phys_2x, add_elem_2x, add_fire_2x, add_psn_2x)
            .eff_dps
    }

    pub(crate) fn eval_detailed(&self) -> DpsBreakdown {
        let core = self.eval_core(0, Half::ZERO, Half::ZERO, Half::ZERO, Half::ZERO);
        let (
            _,
            cb_r_eff_raw,
            cb_neg_ln_raw,
            top_r_eff_raw,
            top_neg_ln_raw,
            raw_pierce_mult,
            d_ow_dps_raw,
        ) = self.compute_cth_multipliers(1.0);
        let (total_ar, cth_pct, psn_raw) = if self.is_smite {
            (0, 0, 0.0)
        } else {
            (
                self.total_ar_for_add_ar(0),
                (core.cth * 100.0).round() as i32,
                core.psn_base,
            )
        };
        let raw_non_cb_dps = (core.direct_hit + core.auto_hit_attack) * raw_pierce_mult * self.rate
            + self.base_aura_pulse_dps * self.boss_dmg_mult
            + d_ow_dps_raw
            + psn_raw;
        let raw_dps = Self::apply_cb_ttk(
            raw_non_cb_dps,
            self.rate,
            self.target_hp,
            cb_r_eff_raw,
            cb_neg_ln_raw,
            top_r_eff_raw,
            top_neg_ln_raw,
        );
        let land_rate = if self.is_smite {
            self.rate
        } else {
            self.rate * core.cth * self.hit_block_mult
        };
        DpsBreakdown {
            eff_dps: core.eff_dps,
            raw_dps,
            phys_dps: core.phys_dps,
            land_rate,
            total_ar,
            cth_pct,
            ias_bp: self.ias_bp,
            display_frames: self.display_frames,
            last_frames: self.last_frames,
            used_zeal: self.used_zeal,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct DpsBreakdown {
    pub(crate) eff_dps: f64,
    pub(crate) raw_dps: f64,
    pub(crate) phys_dps: f64,
    pub(crate) land_rate: f64,
    pub(crate) total_ar: i32,
    pub(crate) cth_pct: i32,
    pub(crate) ias_bp: i32,
    pub(crate) display_frames: i32,
    pub(crate) last_frames: i32,
    pub(crate) used_zeal: bool,
}
