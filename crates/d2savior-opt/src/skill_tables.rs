//! Precomputed D2R skill DPS lookup tables parsed from `d2r/skills.txt`.

use std::collections::HashMap;

use d2savior_core::constants::CLASS_SKILL_BASES;
use d2savior_core::d2s_struct::D2SStruct;
use d2savior_core::enums::{CharClass, SkillId};
use d2savior_core::loader::{DataError, DataSource, TsvTable};
use engine::OffenseProfile;
use thiserror::Error;

use crate::common::active_skill_bindings;

/// Default maximum bonus skill level indexed by precomputed DPS tables (`0..=40`).
pub const DEFAULT_MAX_SKILL_BONUS: usize = 40;

const SORC_SKILL_BASE: u16 = CLASS_SKILL_BASES[CharClass::Sorceress.raw() as usize];
const PAL_SKILL_BASE: u16 = CLASS_SKILL_BASES[CharClass::Paladin.raw() as usize];

/// Errors returned by skill table resolution helpers.
#[derive(Debug, Error)]
pub enum SkillTableError {
    #[error("Unknown skill '{name}'")]
    UnknownSkill { name: String },
    #[error(transparent)]
    Data(#[from] DataError),
}

/// Typed CLI skill override (`--left-skill` / `--right-skill`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SkillOverride {
    /// Explicitly disabled (`"none"`, Python sentinel `-1`).
    Disabled,
    /// Normal Attack (`"attack"` / `"normalattack"`, Python sentinel `0`).
    NormalAttack,
    /// Specific skill ID from `skills.txt`.
    Skill(SkillId),
}

impl SkillOverride {
    #[must_use]
    pub const fn skill_id(self) -> Option<SkillId> {
        match self {
            Self::Skill(id) => Some(id),
            Self::Disabled | Self::NormalAttack => None,
        }
    }
}

/// D2R Conviction aura penalties at a given skill level (from `skills.txt`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConvictionAuraEffect {
    pub slvl: i32,
    pub ele_res_reduction: i32,
    pub def_reduction_pct: i32,
}

/// 1D Paladin melee/aura skill tables indexed by bonus skill level (`0..=max_bonus`).
#[derive(Debug, Clone, PartialEq)]
pub struct PaladinDpsTables {
    pub aura_hit_dmg: Vec<f64>,
    pub aura_pulse_dps: Vec<f64>,
    pub action_ed: Vec<i32>,
    pub action_hits: Vec<i32>,
    pub has_aura: bool,
    pub aura_is_fire: bool,
    pub action_ar_pct: Vec<i32>,
    pub aura_ar_pct: Vec<i32>,
    pub aura_target_def_pct: Vec<i32>,
    pub aura_ed: Vec<i32>,
    pub aura_ias: Vec<i32>,
}

/// 1D Paladin caster skill tables indexed by bonus skill level (`0..=max_bonus`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PaladinCasterDpsTables {
    pub spell_dmg: Vec<f64>,
    pub spell_aura_mult: Vec<f64>,
    pub spell_is_aoe: bool,
    pub spell_cooldown_frames: i32,
}

/// 1D Sorceress damage tables indexed by bonus skill level (`0..=max_bonus`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SorcDpsTables {
    pub blizz_base_lvl: i32,
    pub blizz_syn_pts: i32,
    pub blizz_dmg: Vec<f64>,
    pub filler_dmg: Vec<f64>,
    pub filler_is_aoe: bool,
    pub filler_skill_id: Option<SkillId>,
    pub filler_skill_name: Option<&'static str>,
    pub spell_dmg: Vec<f64>,
    pub spell_mastery_pct: Vec<i32>,
    pub cm_base_lvl: i32,
}

/// Resolved Sorceress Cold Armor selection (`kind`: 0=none, 1=Frozen, 2=Shiver, 3=Chilling).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColdArmorSelection {
    pub kind: u8,
    pub base_lvl: i32,
    pub skill_id: Option<SkillId>,
}

#[derive(Debug, Clone)]
struct SkillFormula {
    hit_shift: i32,
    perdelay: i32,
    emin: i32,
    emin_lev: [i32; 5],
    emax: i32,
    emax_lev: [i32; 5],
    params: [i32; 8], // 1-indexed via params[idx - 1]
    passivecalc1: String,
    synergies: Vec<(String, i32)>,
    tohit: i32,
    lev_tohit: i32,
}

impl SkillFormula {
    fn param(&self, one_based: usize, default: i32) -> i32 {
        let v = self
            .params
            .get(one_based.wrapping_sub(1))
            .copied()
            .unwrap_or(0);
        if v == 0 { default } else { v }
    }

    fn param_raw(&self, one_based: usize) -> i32 {
        self.params
            .get(one_based.wrapping_sub(1))
            .copied()
            .unwrap_or(0)
    }

    fn tohit_pct(&self, slvl: i32) -> i32 {
        if slvl <= 0 {
            0
        } else {
            self.tohit + (slvl - 1) * self.lev_tohit
        }
    }
}

/// Parsed D2R skill formulas and skill name-to-ID map from `d2r/skills.txt`.
#[derive(Debug, Clone)]
pub struct SkillFormulas {
    formulas: HashMap<SkillId, SkillFormula>,
    name_to_id: HashMap<String, SkillId>,
    norm_name_to_id: HashMap<String, SkillId>,
}

fn parse_skill_blvl_names(expr: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = expr;
    while let Some(pos) = rest.find("skill('") {
        let after = &rest[pos + "skill('".len()..];
        let Some(end) = after.find("'.blvl)") else {
            break;
        };
        out.push(&after[..end]);
        rest = &after[end + "'.blvl)".len()..];
    }
    out
}

fn parse_par_index(s: &str) -> Option<usize> {
    let rest = s.trim_start().strip_prefix("par")?;
    let digits_end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    if digits_end == 0 {
        return None;
    }
    rest[..digits_end].parse::<usize>().ok()
}

fn parse_synergies(syn_expr: &str, params: &[i32; 8]) -> Vec<(String, i32)> {
    if syn_expr.is_empty() {
        return Vec::new();
    }

    // 1. Direct pattern: `skill('<name>'.blvl) * par<N>`
    let mut direct = Vec::new();
    let mut rest = syn_expr;
    while let Some(pos) = rest.find("skill('") {
        let after = &rest[pos + "skill('".len()..];
        let Some(end) = after.find("'.blvl)") else {
            break;
        };
        let name = &after[..end];
        let tail = after[end + "'.blvl)".len()..].trim_start();
        if let Some(after_star) = tail.strip_prefix('*')
            && let Some(par_idx) = parse_par_index(after_star)
        {
            let pct = params.get(par_idx.wrapping_sub(1)).copied().unwrap_or(0);
            direct.push((name.to_owned(), pct));
        }
        rest = &after[end + "'.blvl)".len()..];
    }
    if !direct.is_empty() {
        return direct;
    }

    // 2. Group pattern: `(<skills...>) * par<N>`
    let mut grouped = Vec::new();
    if let Some(open) = syn_expr.find('(')
        && let Some(close) = syn_expr.rfind(')')
        && close > open
    {
        let inner = &syn_expr[open + 1..close];
        let tail = syn_expr[close + 1..].trim_start();
        if let Some(after_star) = tail.strip_prefix('*')
            && let Some(par_idx) = parse_par_index(after_star)
        {
            let pct = params.get(par_idx.wrapping_sub(1)).copied().unwrap_or(0);
            for sname in parse_skill_blvl_names(inner) {
                grouped.push((sname.to_owned(), pct));
            }
        }
    }
    grouped
}

const fn diminishing_returns(low: i32, high: i32, slvl: i32) -> i32 {
    if slvl <= 0 {
        0
    } else {
        low + ((high - low) * ((110 * slvl) / (slvl + 6))) / 100
    }
}

const fn piecewise_linear(base: i32, levs: [i32; 5], slvl: i32) -> i32 {
    if slvl <= 0 {
        return 0;
    }
    let mut total = base;
    let mut rem = slvl - 1;
    let tiers: [(i32, i32); 4] = [(7, levs[0]), (8, levs[1]), (6, levs[2]), (6, levs[3])];
    let mut i = 0;
    while i < 4 {
        let (tier_len, inc) = tiers[i];
        let step = if rem < tier_len { rem } else { tier_len };
        total += step * inc;
        rem -= step;
        if rem <= 0 {
            return total;
        }
        i += 1;
    }
    total + rem * levs[4]
}

fn norm_skill_key(name: &str) -> String {
    name.trim()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '_' && *c != '-')
        .flat_map(char::to_lowercase)
        .collect()
}

fn hard_pts(skill_levels: &[u8], base_id: u16, skill_id: SkillId) -> i32 {
    let Some(offset) = skill_id.raw().checked_sub(base_id).map(usize::from) else {
        return 0;
    };
    skill_levels.get(offset).map_or(0, |&v| i32::from(v))
}

const fn elemental_aura_spec_id(spec: &str) -> Option<SkillId> {
    if spec.eq_ignore_ascii_case("holy-fire") {
        Some(SkillId::HOLY_FIRE)
    } else if spec.eq_ignore_ascii_case("holy-freeze") {
        Some(SkillId::HOLY_FREEZE)
    } else if spec.eq_ignore_ascii_case("holy-shock") {
        Some(SkillId::HOLY_SHOCK)
    } else {
        None
    }
}

/// Return the display name for a Sorceress Blizzard filler skill (`Ice Blast` or `Glacial Spike`).
#[must_use]
pub const fn sorc_filler_name(skill_id: SkillId) -> Option<&'static str> {
    match skill_id {
        SkillId::ICE_BLAST => Some("Ice Blast"),
        SkillId::GLACIAL_SPIKE => Some("Glacial Spike"),
        _ => None,
    }
}

fn synthetic_synergy_pts(
    sf: &SkillFormula,
    char_lvl: i32,
    base_lvl: i32,
    mastery_base: i32,
) -> (i32, i32) {
    let quest_pts = if char_lvl >= 60 {
        12
    } else if char_lvl >= 35 {
        8
    } else if char_lvl >= 15 {
        4
    } else {
        0
    };
    let mut rem = ((char_lvl - 1) + quest_pts - base_lvl - mastery_base - 5).max(0);
    let mut rates: Vec<i32> = sf.synergies.iter().map(|&(_, pct)| pct).collect();
    rates.sort_unstable_by(|a, b| b.cmp(a));
    let mut syn_pct = 0;
    let mut syn_pts = 0;
    for pct in rates {
        let alloc = rem.min(20);
        if alloc <= 0 {
            break;
        }
        syn_pts += alloc;
        syn_pct += alloc * pct;
        rem -= alloc;
    }
    (syn_pct, syn_pts)
}

fn eval_skill_dmg_table(
    sf: &SkillFormula,
    base_lvl: i32,
    syn_mult: f64,
    max_bonus: usize,
) -> Vec<f64> {
    let scale = 2.0_f64.powi(sf.hit_shift - 8);
    (0..=max_bonus)
        .map(|b| {
            let slvl = base_lvl + b as i32;
            let d_min = f64::from(piecewise_linear(sf.emin, sf.emin_lev, slvl)) * scale * syn_mult;
            let d_max = f64::from(piecewise_linear(sf.emax, sf.emax_lev, slvl)) * scale * syn_mult;
            (d_min + d_max) / 2.0
        })
        .collect()
}

impl SkillFormulas {
    /// Load skill formulas and name-to-ID map from `d2r/skills.txt`.
    pub fn load(source: &dyn DataSource) -> Result<Self, DataError> {
        const WANTED: [SkillId; 35] = [
            SkillId::EXPLODING_ARROW,
            SkillId::FIRE_BOLT,
            SkillId::CHARGED_BOLT,
            SkillId::ICE_BLAST,
            SkillId::FROST_NOVA,
            SkillId::FIRE_BALL,
            SkillId::NOVA,
            SkillId::LIGHTNING,
            SkillId::FIRE_WALL,
            SkillId::CHAIN_LIGHTNING,
            SkillId::GLACIAL_SPIKE,
            SkillId::METEOR,
            SkillId::BLIZZARD,
            SkillId::FIRE_MASTERY,
            SkillId::HYDRA,
            SkillId::LIGHTNING_MASTERY,
            SkillId::FROZEN_ORB,
            SkillId::COLD_MASTERY,
            SkillId::SACRIFICE,
            SkillId::SMITE,
            SkillId::MIGHT,
            SkillId::HOLY_BOLT,
            SkillId::HOLY_FIRE,
            SkillId::ZEAL,
            SkillId::CHARGE,
            SkillId::BLESSED_AIM,
            SkillId::VENGEANCE,
            SkillId::BLESSED_HAMMER,
            SkillId::CONCENTRATION,
            SkillId::HOLY_FREEZE,
            SkillId::HOLY_SHOCK,
            SkillId::FIST_OF_THE_HEAVENS,
            SkillId::FANATICISM,
            SkillId::CONVICTION,
            SkillId::VENOM,
        ];

        let content = source.read_file("d2r/skills.txt")?;
        let table = TsvTable::parse(&content, false, true, None);
        let mut formulas = HashMap::with_capacity(WANTED.len());
        let mut name_to_id = HashMap::new();
        let mut norm_name_to_id = HashMap::new();

        for row in table.rows() {
            let sid_raw = row.get_int("*Id", -1);
            let Ok(sid_u16) = u16::try_from(sid_raw) else {
                continue;
            };
            let sid = SkillId(sid_u16);
            let name = row.get("skill");
            if !name.is_empty() {
                norm_name_to_id.insert(norm_skill_key(name), sid);
                name_to_id.insert(name.to_owned(), sid);
            }
            if !WANTED.contains(&sid) {
                continue;
            }

            let params = [
                row.get_int("Param1", 0),
                row.get_int("Param2", 0),
                row.get_int("Param3", 0),
                row.get_int("Param4", 0),
                row.get_int("Param5", 0),
                row.get_int("Param6", 0),
                row.get_int("Param7", 0),
                row.get_int("Param8", 0),
            ];
            let syn_expr = {
                let e = row.get("EDmgSymPerCalc");
                if e.is_empty() { row.get("calc2") } else { e }
            };
            let synergies = parse_synergies(syn_expr, &params);

            formulas.insert(
                sid,
                SkillFormula {
                    hit_shift: row.get_int("HitShift", 8),
                    perdelay: row.get_int("perdelay", 50),
                    emin: row.get_int("EMin", 0),
                    emin_lev: [
                        row.get_int("EMinLev1", 0),
                        row.get_int("EMinLev2", 0),
                        row.get_int("EMinLev3", 0),
                        row.get_int("EMinLev4", 0),
                        row.get_int("EMinLev5", 0),
                    ],
                    emax: row.get_int("EMax", 0),
                    emax_lev: [
                        row.get_int("EMaxLev1", 0),
                        row.get_int("EMaxLev2", 0),
                        row.get_int("EMaxLev3", 0),
                        row.get_int("EMaxLev4", 0),
                        row.get_int("EMaxLev5", 0),
                    ],
                    params,
                    passivecalc1: row.get("passivecalc1").to_owned(),
                    synergies,
                    tohit: row.get_int("ToHit", 0),
                    lev_tohit: row.get_int("LevToHit", 0),
                },
            );
        }

        Ok(Self {
            formulas,
            name_to_id,
            norm_name_to_id,
        })
    }

    /// Compute Conviction's elemental resist and defense reductions at `slvl`.
    #[must_use]
    pub fn compute_conviction_effect(&self, slvl: i32) -> ConvictionAuraEffect {
        if slvl <= 0 {
            return ConvictionAuraEffect {
                slvl: 0,
                ele_res_reduction: 0,
                def_reduction_pct: 0,
            };
        }
        let (par3, par4, par5, par6) =
            self.formulas
                .get(&SkillId::CONVICTION)
                .map_or((30, 5, 40, 100), |cf| {
                    (
                        cf.param(3, 30),
                        cf.param(4, 5),
                        cf.param(5, 40),
                        cf.param(6, 100),
                    )
                });
        let ele_res_reduction = (par3 + (slvl - 1) * par4).min(150);
        let def_reduction_pct = diminishing_returns(par5, par6, slvl);
        ConvictionAuraEffect {
            slvl,
            ele_res_reduction,
            def_reduction_pct,
        }
    }

    /// Return 2x average base fire damage of Exploding Arrow at `slvl`.
    #[must_use]
    pub fn exploding_arrow_fire_2x(&self, slvl: i32) -> i32 {
        if slvl <= 0 {
            return 0;
        }
        let Some(ef) = self.formulas.get(&SkillId::EXPLODING_ARROW) else {
            return 0;
        };
        let scale = 2.0_f64.powi(ef.hit_shift - 8);
        let f_min = f64::from(piecewise_linear(ef.emin, ef.emin_lev, slvl)) * scale;
        let f_max = f64::from(piecewise_linear(ef.emax, ef.emax_lev, slvl)) * scale;
        (f_min + f_max).round() as i32
    }

    /// Return 2x average poison DPS of Venom at `slvl`.
    #[must_use]
    pub fn venom_dps_2x(&self, slvl: i32) -> i32 {
        if slvl <= 0 {
            return 0;
        }
        let Some(vf) = self.formulas.get(&SkillId::VENOM) else {
            return 0;
        };
        let scale = 2.0_f64.powi(vf.hit_shift - 8);
        let min_dps = f64::from(piecewise_linear(vf.emin, vf.emin_lev, slvl)) * scale * 25.0;
        let max_dps = f64::from(piecewise_linear(vf.emax, vf.emax_lev, slvl)) * scale * 25.0;
        (min_dps + max_dps).round() as i32
    }

    /// Return 2x estimated average cold damage of a Frozen Orb cast at `slvl` (~6 bolt hits).
    #[must_use]
    pub fn frozen_orb_avg_dmg_2x(&self, slvl: i32) -> i32 {
        if slvl <= 0 {
            return 0;
        }
        let Some(ff) = self.formulas.get(&SkillId::FROZEN_ORB) else {
            return 0;
        };
        let scale = 2.0_f64.powi(ff.hit_shift - 8);
        let min_b = f64::from(piecewise_linear(ff.emin, ff.emin_lev, slvl)) * scale;
        let max_b = f64::from(piecewise_linear(ff.emax, ff.emax_lev, slvl)) * scale;
        ((min_b + max_b) * 6.0).round() as i32
    }

    /// Resolve a CLI skill override name (e.g. `'ice-blast'`, `'zeal'`, `'attack'`, `'none'`).
    pub fn resolve_skill_override(&self, name: &str) -> Result<SkillOverride, SkillTableError> {
        let key = norm_skill_key(name);
        if key == "none" {
            return Ok(SkillOverride::Disabled);
        }
        if key == "attack" || key == "normalattack" {
            return Ok(SkillOverride::NormalAttack);
        }
        if let Some(&sid) = self.norm_name_to_id.get(&key) {
            return Ok(SkillOverride::Skill(sid));
        }
        Err(SkillTableError::UnknownSkill {
            name: name.to_owned(),
        })
    }

    fn synergy_pct(&self, skill_levels: &[u8], base_id: u16, sf: &SkillFormula) -> i32 {
        sf.synergies
            .iter()
            .filter_map(|(sname, pct)| {
                let &sid = self.name_to_id.get(sname)?;
                Some(hard_pts(skill_levels, base_id, sid) * pct)
            })
            .sum()
    }

    /// Build 1D aura/action DPS lookup tables from `skills.txt` for a Paladin.
    #[must_use]
    pub fn build_paladin_dps_tables(
        &self,
        char_data: &D2SStruct,
        spec: &str,
        offense: OffenseProfile,
        right_skill: Option<SkillOverride>,
        max_bonus: usize,
    ) -> PaladinDpsTables {
        let skill_levels: &[u8] = if char_data.skills.is_valid() {
            &char_data.skills.skill_levels
        } else {
            &[]
        };

        if offense == OffenseProfile::Smite {
            let support_aura_id = if right_skill == Some(SkillOverride::Disabled) {
                None
            } else {
                resolve_paladin_aura_id_for_offense(char_data, spec, offense, right_skill)
            };
            let (aura_ed, aura_ias) =
                self.build_support_aura_ed_ias(spec, skill_levels, support_aura_id, max_bonus);
            let base_smite = hard_pts(skill_levels, PAL_SKILL_BASE, SkillId::SMITE);
            let action_ed = if base_smite > 0
                && let Some(smf) = self.formulas.get(&SkillId::SMITE)
            {
                let par3 = smf.param(3, 15);
                let par4 = smf.param(4, 15);
                (0..=max_bonus)
                    .map(|b| par3 + (base_smite + b as i32 - 1) * par4)
                    .collect()
            } else {
                vec![0]
            };
            return PaladinDpsTables {
                aura_hit_dmg: vec![0.0],
                aura_pulse_dps: vec![0.0],
                action_ed,
                action_hits: vec![1],
                has_aura: false,
                aura_is_fire: false,
                action_ar_pct: vec![0],
                aura_ar_pct: vec![0],
                aura_target_def_pct: vec![0],
                aura_ed,
                aura_ias,
            };
        }

        // --- Elemental aura tables (Holy Fire / Holy Freeze / Holy Shock) ---
        let aura_id = elemental_aura_spec_id(spec);
        let base_aura = aura_id.map_or(0, |id| hard_pts(skill_levels, PAL_SKILL_BASE, id));
        let (aura_hit_dmg, aura_pulse_dps, has_aura) = if let Some(aid) = aura_id
            && base_aura > 0
            && let Some(af) = self.formulas.get(&aid)
        {
            let scale = 2.0_f64.powi(af.hit_shift - 8);
            let syn_pct = self.synergy_pct(skill_levels, PAL_SKILL_BASE, af);
            let syn_mult = 1.0 + f64::from(syn_pct) / 100.0;
            let on_hit_mult = f64::from(af.param(5, 1));
            let pulse_melee_mult = 1.0 + f64::from(af.param_raw(6)) / 100.0;
            let flat_min_one = af.passivecalc1 == "1";
            let ticks_per_sec = if af.perdelay > 0 {
                25.0 / f64::from(af.perdelay)
            } else {
                0.0
            };

            let mut aura_hit = Vec::with_capacity(max_bonus + 1);
            let mut aura_pulse = Vec::with_capacity(max_bonus + 1);
            for b in 0..=max_bonus {
                let slvl = base_aura + b as i32;
                let p_min =
                    f64::from(piecewise_linear(af.emin, af.emin_lev, slvl)) * scale * syn_mult;
                let p_max =
                    f64::from(piecewise_linear(af.emax, af.emax_lev, slvl)) * scale * syn_mult;
                aura_pulse.push(((p_min + p_max) / 2.0) * ticks_per_sec * pulse_melee_mult);
                let h_min = if flat_min_one {
                    1.0
                } else {
                    p_min * on_hit_mult
                };
                let h_max = p_max * on_hit_mult;
                aura_hit.push((h_min + h_max) / 2.0);
            }
            (aura_hit, aura_pulse, true)
        } else {
            (vec![0.0], vec![0.0], false)
        };

        // --- Passive Blessed Aim & support aura AR / -Target Defense ---
        let ba_pts = hard_pts(skill_levels, PAL_SKILL_BASE, SkillId::BLESSED_AIM);
        let ba_par8 = self
            .formulas
            .get(&SkillId::BLESSED_AIM)
            .map_or(5, |f| f.param(8, 5));
        let passive_ar_pct = ba_pts * ba_par8;

        let support_aura_id =
            if right_skill == Some(SkillOverride::Disabled) || has_aura || aura_id.is_some() {
                None
            } else {
                resolve_paladin_aura_id_for_offense(char_data, spec, offense, right_skill)
            };

        let (aura_ar_pct, aura_target_def_pct) =
            match support_aura_id.and_then(|id| self.formulas.get(&id).map(|f| (id, f))) {
                Some((SkillId::FANATICISM, ff)) => {
                    let base_f = hard_pts(skill_levels, PAL_SKILL_BASE, SkillId::FANATICISM);
                    let ar = (0..=max_bonus)
                        .map(|b| passive_ar_pct + ff.tohit_pct(base_f + b as i32))
                        .collect();
                    (ar, vec![0])
                }
                Some((SkillId::BLESSED_AIM, bf)) => {
                    let base_ba = hard_pts(skill_levels, PAL_SKILL_BASE, SkillId::BLESSED_AIM);
                    let par3 = bf.param(3, 75);
                    let par4 = bf.param(4, 15);
                    let ar = (0..=max_bonus)
                        .map(|b| passive_ar_pct + par3 + (base_ba + b as i32 - 1) * par4)
                        .collect();
                    (ar, vec![0])
                }
                Some((SkillId::CONVICTION, _)) => {
                    let base_c = hard_pts(skill_levels, PAL_SKILL_BASE, SkillId::CONVICTION);
                    let tdef = (0..=max_bonus)
                        .map(|b| {
                            self.compute_conviction_effect(base_c + b as i32)
                                .def_reduction_pct
                        })
                        .collect();
                    (vec![passive_ar_pct], tdef)
                }
                _ => (vec![passive_ar_pct], vec![0]),
            };

        // --- Action tables (Zeal vs Sacrifice/Charge/Vengeance vs normal Attack) ---
        let base_zeal = hard_pts(skill_levels, PAL_SKILL_BASE, SkillId::ZEAL);
        let (action_ed, action_hits, action_ar_pct) = if offense == OffenseProfile::Zeal
            && base_zeal > 0
            && let Some(zf) = self.formulas.get(&SkillId::ZEAL)
        {
            let par4 = zf.param(4, 6);
            let par5 = zf.param(5, 2);
            let par6 = zf.param(6, 5);
            let sac_pct = zf
                .synergies
                .first()
                .map_or_else(|| zf.param(8, 12), |&(_, pct)| pct);
            let sac_ed = hard_pts(skill_levels, PAL_SKILL_BASE, SkillId::SACRIFICE) * sac_pct;

            let mut ed_list = Vec::with_capacity(max_bonus + 1);
            let mut hits_list = Vec::with_capacity(max_bonus + 1);
            let mut ar_list = Vec::with_capacity(max_bonus + 1);
            for b in 0..=max_bonus {
                let slvl = base_zeal + b as i32;
                hits_list.push((par5 + slvl - 1).min(par6));
                let lvl_ed = if slvl < 5 { 0 } else { (slvl - 4) * par4 };
                ed_list.push(lvl_ed + sac_ed);
                ar_list.push(zf.tohit_pct(slvl));
            }
            (ed_list, hits_list, ar_list)
        } else {
            let act_id = if offense == OffenseProfile::Melee {
                match spec {
                    "sacrifice" => Some(SkillId::SACRIFICE),
                    "charge" => Some(SkillId::CHARGE),
                    "vengeance" => Some(SkillId::VENGEANCE),
                    _ => None,
                }
            } else {
                None
            };
            let ar = if let Some(aid) = act_id
                && let base_act = hard_pts(skill_levels, PAL_SKILL_BASE, aid)
                && base_act > 0
                && let Some(sf) = self.formulas.get(&aid)
            {
                (0..=max_bonus)
                    .map(|b| sf.tohit_pct(base_act + b as i32))
                    .collect()
            } else {
                vec![0]
            };
            (vec![0], vec![1], ar)
        };

        let (aura_ed, aura_ias) =
            self.build_support_aura_ed_ias(spec, skill_levels, support_aura_id, max_bonus);

        PaladinDpsTables {
            aura_hit_dmg,
            aura_pulse_dps,
            action_ed,
            action_hits,
            has_aura,
            aura_is_fire: has_aura && aura_id == Some(SkillId::HOLY_FIRE),
            action_ar_pct,
            aura_ar_pct,
            aura_target_def_pct,
            aura_ed,
            aura_ias,
        }
    }

    fn build_support_aura_ed_ias(
        &self,
        spec: &str,
        skill_levels: &[u8],
        support_aura_id: Option<SkillId>,
        max_bonus: usize,
    ) -> (Vec<i32>, Vec<i32>) {
        let Some(aura_id) = support_aura_id else {
            return (vec![0], vec![0]);
        };
        let base_lvl = hard_pts(skill_levels, PAL_SKILL_BASE, aura_id);
        if base_lvl <= 0 {
            return (vec![0], vec![0]);
        }
        let Some(af) = self.formulas.get(&aura_id) else {
            return (vec![0], vec![0]);
        };
        let linear_ed = |base: i32, step: i32| -> Vec<i32> {
            (0..=max_bonus)
                .map(|b| base + (base_lvl + b as i32 - 1) * step)
                .collect()
        };
        match aura_id {
            SkillId::FANATICISM => {
                let ed = linear_ed(af.param(5, 50), af.param(6, 17));
                let ias = if spec == "charge" {
                    vec![0]
                } else {
                    let par3 = af.param(3, 10);
                    let par4 = af.param(4, 40);
                    (0..=max_bonus)
                        .map(|b| diminishing_returns(par3, par4, base_lvl + b as i32))
                        .collect()
                };
                (ed, ias)
            }
            SkillId::CONCENTRATION => (linear_ed(af.param(3, 60), af.param(4, 15)), vec![0]),
            SkillId::MIGHT => (linear_ed(af.param(3, 40), af.param(4, 10)), vec![0]),
            _ => (vec![0], vec![0]),
        }
    }

    /// Build a Salvation F/L/C resist progression table indexed by `eff_aura_bonus`
    /// (`+All Skills + +Paladin + +Defensive Auras + +Salvation`), or an empty vec if
    /// Salvation is not the active Paladin aura or has 0 hard points.
    #[must_use]
    pub fn build_paladin_salvation_res_table(
        &self,
        char_data: &D2SStruct,
        spec: &str,
        right_skill: Option<SkillOverride>,
        max_bonus: usize,
    ) -> Vec<i32> {
        if resolve_paladin_aura_id(char_data, spec, right_skill) != Some(SkillId::SALVATION) {
            return Vec::new();
        }
        let skill_levels: &[u8] = if char_data.skills.is_valid() {
            &char_data.skills.skill_levels
        } else {
            &[]
        };
        let base_salv = hard_pts(skill_levels, PAL_SKILL_BASE, SkillId::SALVATION);
        if base_salv <= 0 {
            return Vec::new();
        }
        let (par3, par4) = self
            .formulas
            .get(&SkillId::SALVATION)
            .map_or((50, 120), |sf| (sf.param(3, 50), sf.param(4, 120)));
        (0..=max_bonus)
            .map(|b| diminishing_returns(par3, par4, base_salv + b as i32))
            .collect()
    }

    /// Build 1D Paladin caster spell damage and aura multiplier tables from `skills.txt`.
    #[must_use]
    pub fn build_paladin_caster_dps_tables(
        &self,
        char_data: &D2SStruct,
        spec: &str,
        right_skill: Option<SkillOverride>,
        max_bonus: usize,
    ) -> PaladinCasterDpsTables {
        let (skill_id, is_aoe, cooldown_frames) = match spec {
            "hammer" => (SkillId::BLESSED_HAMMER, true, 0),
            "holy-bolt" => (SkillId::HOLY_BOLT, false, 0),
            "foh" => (SkillId::FIST_OF_THE_HEAVENS, false, 10),
            _ => return PaladinCasterDpsTables::default(),
        };
        let Some(sf) = self.formulas.get(&skill_id) else {
            return PaladinCasterDpsTables::default();
        };
        let skill_levels: &[u8] = if char_data.skills.is_valid() {
            &char_data.skills.skill_levels
        } else {
            &[]
        };
        let base_lvl = hard_pts(skill_levels, PAL_SKILL_BASE, skill_id);
        if base_lvl <= 0 {
            return PaladinCasterDpsTables::default();
        }

        let syn_pct = self.synergy_pct(skill_levels, PAL_SKILL_BASE, sf);
        let spell_dmg =
            eval_skill_dmg_table(sf, base_lvl, 1.0 + f64::from(syn_pct) / 100.0, max_bonus);

        let allow_conc = matches!(
            right_skill,
            None | Some(SkillOverride::Skill(SkillId::CONCENTRATION))
        );
        let spell_aura_mult = if spec == "hammer" && allow_conc {
            let conc_base = hard_pts(skill_levels, PAL_SKILL_BASE, SkillId::CONCENTRATION);
            if conc_base > 0
                && let Some(conc_sf) = self.formulas.get(&SkillId::CONCENTRATION)
            {
                let conc_share_eighths = sf.param(1, 4);
                let ed_base = conc_sf.param(3, 60);
                let ed_per_lvl = conc_sf.param(4, 15);
                (0..=max_bonus)
                    .map(|b| {
                        let slvl = conc_base + b as i32;
                        let conc_ed = ed_base + (slvl - 1) * ed_per_lvl;
                        let hammer_ed = (conc_ed * conc_share_eighths) / 8;
                        1.0 + f64::from(hammer_ed) / 100.0
                    })
                    .collect()
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };

        PaladinCasterDpsTables {
            spell_dmg,
            spell_aura_mult,
            spell_is_aoe: is_aoe,
            spell_cooldown_frames: cooldown_frames,
        }
    }

    /// Build 1D Sorceress damage tables from `skills.txt`, respecting `--left-skill` / `--right-skill`.
    #[must_use]
    pub fn build_sorc_dps_tables(
        &self,
        char_data: &D2SStruct,
        left_skill: Option<SkillOverride>,
        right_skill: Option<SkillOverride>,
        targets: i32,
        max_bonus: usize,
        char_level_override: Option<i32>,
    ) -> SorcDpsTables {
        let skill_levels: &[u8] = if char_data.skills.is_valid() {
            &char_data.skills.skill_levels
        } else {
            &[]
        };
        let spec_name = crate::sorc::detect_sorc_spec(char_data, left_skill, right_skill);
        if spec_name != "blizzard"
            && let Some(spec_info) = crate::sorc::sorc_spec_info(spec_name)
        {
            let Some(sf) = self.formulas.get(&spec_info.skill_id) else {
                return SorcDpsTables::default();
            };
            let hard = hard_pts(skill_levels, SORC_SKILL_BASE, spec_info.skill_id);
            let explicit_override = matches!(
                right_skill,
                Some(SkillOverride::Skill(s)) if s == spec_info.skill_id
            ) || matches!(
                left_skill,
                Some(SkillOverride::Skill(s)) if s == spec_info.skill_id
            );
            if hard <= 0 && !explicit_override {
                return SorcDpsTables::default();
            }
            let char_lvl = char_level_override
                .unwrap_or_else(|| crate::common::effective_char_level(char_data));
            let (base_lvl, syn_pct, mastery_base) = if hard > 0 {
                let syn = self.synergy_pct(skill_levels, SORC_SKILL_BASE, sf);
                let m = hard_pts(
                    skill_levels,
                    SORC_SKILL_BASE,
                    spec_info.element.mastery_id(),
                );
                (hard, syn, m)
            } else {
                // Explicit respec-planning override on a character without hard points yet:
                // assume realistic capped base, mastery, and synergy levels for accurate DPS.
                let b = (char_lvl - spec_info.req_lvl + 1).clamp(1, 20);
                let m = (char_lvl - 29).clamp(0, 20);
                let (syn, _) = synthetic_synergy_pts(sf, char_lvl, b, m);
                (b, syn, m)
            };
            let spell_dmg =
                eval_skill_dmg_table(sf, base_lvl, 1.0 + f64::from(syn_pct) / 100.0, max_bonus);
            let mut cm_base_lvl = 0;
            let mut spell_mastery_pct = Vec::new();
            match spec_info.element {
                crate::sorc::SorcElement::Cold => {
                    cm_base_lvl = mastery_base;
                }
                crate::sorc::SorcElement::Lightning | crate::sorc::SorcElement::Fire => {
                    if mastery_base > 0
                        && let Some(mf) = self.formulas.get(&spec_info.element.mastery_id())
                    {
                        let (def_base, def_inc) =
                            if spec_info.element == crate::sorc::SorcElement::Lightning {
                                (50, 12)
                            } else {
                                (30, 7)
                            };
                        let m_base = mf.param(1, def_base);
                        let m_inc = mf.param(2, def_inc);
                        spell_mastery_pct = (0..=max_bonus)
                            .map(|b| m_base + (mastery_base + b as i32 - 1) * m_inc)
                            .collect();
                    }
                }
            }
            return SorcDpsTables {
                spell_dmg,
                spell_mastery_pct,
                cm_base_lvl,
                ..SorcDpsTables::default()
            };
        }

        let hard_blizz = hard_pts(skill_levels, SORC_SKILL_BASE, SkillId::BLIZZARD);
        let Some(bf) = self.formulas.get(&SkillId::BLIZZARD) else {
            return SorcDpsTables::default();
        };
        let explicit_blizz = matches!(right_skill, Some(SkillOverride::Skill(SkillId::BLIZZARD)))
            || matches!(left_skill, Some(SkillOverride::Skill(SkillId::BLIZZARD)));
        if hard_blizz <= 0 && !explicit_blizz {
            return SorcDpsTables::default();
        }
        let char_lvl =
            char_level_override.unwrap_or_else(|| crate::common::effective_char_level(char_data));
        let (base_blizz, blizz_syn, blizz_syn_pts, cm_base_lvl) = if hard_blizz > 0 {
            let syn = self.synergy_pct(skill_levels, SORC_SKILL_BASE, bf);
            let syn_pts = hard_pts(skill_levels, SORC_SKILL_BASE, SkillId::ICE_BOLT)
                + hard_pts(skill_levels, SORC_SKILL_BASE, SkillId::ICE_BLAST)
                + hard_pts(skill_levels, SORC_SKILL_BASE, SkillId::GLACIAL_SPIKE);
            let cm = hard_pts(skill_levels, SORC_SKILL_BASE, SkillId::COLD_MASTERY);
            (hard_blizz, syn, syn_pts, cm)
        } else {
            let b = (char_lvl - 24 + 1).clamp(1, 20);
            let cm = (char_lvl - 29).clamp(0, 20);
            let (syn, syn_pts) = synthetic_synergy_pts(bf, char_lvl, b, cm);
            (b, syn, syn_pts, cm)
        };
        let blizz_dmg = eval_skill_dmg_table(
            bf,
            base_blizz,
            1.0 + f64::from(blizz_syn) / 100.0,
            max_bonus,
        );

        let filler_id = resolve_sorc_filler_skill(char_data, left_skill, right_skill, targets);
        if let Some(fid) = filler_id
            && let Some(ff) = self.formulas.get(&fid)
        {
            let base_filler = hard_pts(skill_levels, SORC_SKILL_BASE, fid).max(1);
            let filler_syn = self.synergy_pct(skill_levels, SORC_SKILL_BASE, ff);
            let filler_dmg = eval_skill_dmg_table(
                ff,
                base_filler,
                1.0 + f64::from(filler_syn) / 100.0,
                max_bonus,
            );
            return SorcDpsTables {
                blizz_base_lvl: base_blizz,
                blizz_syn_pts,
                blizz_dmg,
                filler_dmg,
                filler_is_aoe: fid == SkillId::GLACIAL_SPIKE,
                filler_skill_id: Some(fid),
                filler_skill_name: sorc_filler_name(fid),
                cm_base_lvl,
                ..SorcDpsTables::default()
            };
        }

        SorcDpsTables {
            blizz_base_lvl: base_blizz,
            blizz_syn_pts,
            blizz_dmg,
            cm_base_lvl,
            ..SorcDpsTables::default()
        }
    }
}

fn is_paladin_support_aura(skill: SkillId) -> bool {
    matches!(
        skill,
        SkillId::FANATICISM
            | SkillId::CONCENTRATION
            | SkillId::MIGHT
            | SkillId::BLESSED_AIM
            | SkillId::CONVICTION
            | SkillId::SALVATION
    )
}

/// Return the active elemental or support aura skill ID modeled for a Paladin `spec`
/// (with `hammer` restricted to Concentration unless overridden by a non-caster `offense`).
#[must_use]
pub fn resolve_paladin_aura_id(
    char_data: &D2SStruct,
    spec: &str,
    right_skill: Option<SkillOverride>,
) -> Option<SkillId> {
    resolve_paladin_aura_id_for_offense(char_data, spec, OffenseProfile::Caster, right_skill)
}

/// Like [`resolve_paladin_aura_id`], but lets non-caster overrides such as `Smite` on a
/// `hammer` spec resolve melee support auras normally.
#[must_use]
pub fn resolve_paladin_aura_id_for_offense(
    char_data: &D2SStruct,
    spec: &str,
    offense: OffenseProfile,
    right_skill: Option<SkillOverride>,
) -> Option<SkillId> {
    let skill_levels: &[u8] = if char_data.skills.is_valid() {
        &char_data.skills.skill_levels
    } else {
        &[]
    };
    if right_skill == Some(SkillOverride::Disabled) {
        return None;
    }
    if right_skill == Some(SkillOverride::Skill(SkillId::SALVATION)) {
        return (hard_pts(skill_levels, PAL_SKILL_BASE, SkillId::SALVATION) > 0)
            .then_some(SkillId::SALVATION);
    }
    if let Some(aura_id) = elemental_aura_spec_id(spec) {
        return (hard_pts(skill_levels, PAL_SKILL_BASE, aura_id) > 0).then_some(aura_id);
    }
    if spec == "hammer" && offense != OffenseProfile::Smite {
        let allow_conc = matches!(
            right_skill,
            None | Some(SkillOverride::Skill(SkillId::CONCENTRATION))
        );
        return (allow_conc && hard_pts(skill_levels, PAL_SKILL_BASE, SkillId::CONCENTRATION) > 0)
            .then_some(SkillId::CONCENTRATION);
    }
    match right_skill {
        Some(SkillOverride::Skill(rs)) => {
            if is_paladin_support_aura(rs) && hard_pts(skill_levels, PAL_SKILL_BASE, rs) > 0 {
                return Some(rs);
            }
            return None;
        }
        Some(SkillOverride::NormalAttack | SkillOverride::Disabled) => return None,
        None => {
            let active_right = active_skill_bindings(char_data).1;
            if is_paladin_support_aura(active_right)
                && hard_pts(skill_levels, PAL_SKILL_BASE, active_right) > 0
            {
                return Some(active_right);
            }
        }
    }
    if (offense == OffenseProfile::Smite
        || matches!(spec, "smite" | "zeal" | "sacrifice" | "charge" | "leveling"))
        && hard_pts(skill_levels, PAL_SKILL_BASE, SkillId::FANATICISM) > 0
    {
        return Some(SkillId::FANATICISM);
    }
    if spec == "vengeance" && hard_pts(skill_levels, PAL_SKILL_BASE, SkillId::CONVICTION) > 0 {
        return Some(SkillId::CONVICTION);
    }
    None
}

/// Resolve active Blizzard Sorceress filler skill (Ice Blast or Glacial Spike).
#[must_use]
pub fn resolve_sorc_filler_skill(
    char_data: &D2SStruct,
    left_skill: Option<SkillOverride>,
    right_skill: Option<SkillOverride>,
    targets: i32,
) -> Option<SkillId> {
    if left_skill == Some(SkillOverride::Disabled) {
        return None;
    }
    let skill_levels: &[u8] = if char_data.skills.is_valid() {
        &char_data.skills.skill_levels
    } else {
        &[]
    };
    let ib_pts = hard_pts(skill_levels, SORC_SKILL_BASE, SkillId::ICE_BLAST);
    let gs_pts = hard_pts(skill_levels, SORC_SKILL_BASE, SkillId::GLACIAL_SPIKE);

    let (active_left, active_right) = active_skill_bindings(char_data);
    let eff_left = left_skill.map_or(Some(active_left), SkillOverride::skill_id);
    let eff_right = right_skill.map_or(Some(active_right), SkillOverride::skill_id);
    for (sid_opt, explicit) in [
        (eff_left, left_skill.is_some()),
        (eff_right, right_skill.is_some()),
    ] {
        if let Some(sid) = sid_opt
            && sorc_filler_name(sid).is_some()
            && (explicit || hard_pts(skill_levels, SORC_SKILL_BASE, sid) > 0)
        {
            return Some(sid);
        }
    }

    if ib_pts <= 0 && gs_pts <= 0 {
        return None;
    }
    if gs_pts > ib_pts {
        return Some(SkillId::GLACIAL_SPIKE);
    }
    if ib_pts > gs_pts {
        return Some(SkillId::ICE_BLAST);
    }
    Some(if targets > 1 {
        SkillId::GLACIAL_SPIKE
    } else {
        SkillId::ICE_BLAST
    })
}

/// Resolve the active or strongest Sorceress Cold Armor.
#[must_use]
pub fn resolve_sorc_cold_armor(char_data: &D2SStruct) -> ColdArmorSelection {
    const ARMORS: [(u8, SkillId, i32, i32); 3] = [
        (1, SkillId::FROZEN_ARMOR, 30, 5),
        (2, SkillId::SHIVER_ARMOR, 45, 6),
        (3, SkillId::CHILLING_ARMOR, 60, 9),
    ];
    let skill_levels: &[u8] = if char_data.skills.is_valid() {
        &char_data.skills.skill_levels
    } else {
        &[]
    };
    let (active_left, active_right) = active_skill_bindings(char_data);
    let mut bound_cold: Option<(u8, SkillId)> = None;
    for sid in [active_right, active_left] {
        if let Some(&(kind, _, _, _)) = ARMORS.iter().find(|&&(_, id, _, _)| id == sid) {
            let lvl = hard_pts(skill_levels, SORC_SKILL_BASE, sid);
            if lvl > 0 {
                return ColdArmorSelection {
                    kind,
                    base_lvl: lvl,
                    skill_id: Some(sid),
                };
            }
            if bound_cold.is_none() {
                bound_cold = Some((kind, sid));
            }
        }
    }

    let mut best: Option<(i32, u8, i32, SkillId)> = None;
    for (kind, sid, base_ed, per_lvl) in ARMORS {
        let lvl = hard_pts(skill_levels, SORC_SKILL_BASE, sid);
        if lvl > 0 {
            let ed = base_ed + (lvl - 1) * per_lvl;
            let cand = (ed, kind, lvl, sid);
            if best.is_none_or(|b| (cand.0, cand.1, cand.2) > (b.0, b.1, b.2)) {
                best = Some(cand);
            }
        }
    }
    if let Some((_, kind, lvl, sid)) = best {
        return ColdArmorSelection {
            kind,
            base_lvl: lvl,
            skill_id: Some(sid),
        };
    }
    if let Some((kind, sid)) = bound_cold {
        return ColdArmorSelection {
            kind,
            base_lvl: 0,
            skill_id: Some(sid),
        };
    }
    ColdArmorSelection {
        kind: 3,
        base_lvl: 0,
        skill_id: Some(SkillId::CHILLING_ARMOR),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use d2savior_core::io::load_d2s;
    use d2savior_core::loader::{FsDataSource, GameData};

    use super::*;

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn skill_formulas_and_dps_tables_match_d2r_data() {
        let root = repo_root();
        let source = FsDataSource::new(root.join("data"));
        let formulas = SkillFormulas::load(&source).unwrap();

        // Conviction lv 20: -125% res, -90% def (Mephisto / Endgame benchmark).
        let conv20 = formulas.compute_conviction_effect(20);
        assert_eq!(conv20.ele_res_reduction, 125);
        assert!(conv20.def_reduction_pct >= 85);

        assert!(formulas.exploding_arrow_fire_2x(6) > 0);
        assert!(formulas.venom_dps_2x(15) > 0);
        assert!(formulas.frozen_orb_avg_dmg_2x(10) > 0);

        assert_eq!(
            formulas.resolve_skill_override("ice-blast").unwrap(),
            SkillOverride::Skill(SkillId::ICE_BLAST)
        );
        assert_eq!(
            formulas.resolve_skill_override("none").unwrap(),
            SkillOverride::Disabled
        );
        assert_eq!(
            formulas.resolve_skill_override("attack").unwrap(),
            SkillOverride::NormalAttack
        );

        let gd = GameData::load(&source).unwrap();
        let (pal, _) =
            load_d2s(root.join("tests/fixtures/paladin_snapshot/smite.d2s"), &gd).unwrap();
        let pal_tables = formulas.build_paladin_dps_tables(
            &pal,
            "smite",
            OffenseProfile::Smite,
            None,
            DEFAULT_MAX_SKILL_BONUS,
        );
        assert!(!pal_tables.action_ed.is_empty());

        // Explicit --right-skill salvation must not fall through to Fanaticism.
        let mut pal_with_salv = pal.clone();
        let salv_off = usize::from(SkillId::SALVATION.raw() - PAL_SKILL_BASE);
        let fana_off = usize::from(SkillId::FANATICISM.raw() - PAL_SKILL_BASE);
        pal_with_salv.skills.skill_levels[fana_off] = 20;
        pal_with_salv.skills.skill_levels[salv_off] = 0;
        let salv_ov = Some(SkillOverride::Skill(SkillId::SALVATION));
        assert_eq!(
            resolve_paladin_aura_id(&pal_with_salv, "smite", salv_ov),
            None
        );
        assert!(
            formulas
                .build_paladin_salvation_res_table(&pal_with_salv, "smite", salv_ov, 10)
                .is_empty()
        );

        pal_with_salv.skills.skill_levels[salv_off] = 1;
        assert_eq!(
            resolve_paladin_aura_id(&pal_with_salv, "smite", salv_ov),
            Some(SkillId::SALVATION)
        );
        let salv_tbl =
            formulas.build_paladin_salvation_res_table(&pal_with_salv, "smite", salv_ov, 10);
        // Salvation dm34(50, 120): slvl 1 = 60, slvl 5 = 85, slvl 10 = 97.
        assert_eq!(salv_tbl[0], 60);
        assert_eq!(salv_tbl[4], 85);
        assert_eq!(salv_tbl[9], 97);
    }

    #[test]
    fn smite_applies_concentration_and_might_aura_ed() {
        use d2savior_core::d2s_struct::HeaderVariant;

        let root = repo_root();
        let source = FsDataSource::new(root.join("data"));
        let formulas = SkillFormulas::load(&source).unwrap();
        let gd = GameData::load(&source).unwrap();
        let (mut pal, _) =
            load_d2s(root.join("tests/fixtures/paladin_snapshot/smite.d2s"), &gd).unwrap();

        let conc_off = usize::from(SkillId::CONCENTRATION.raw() - PAL_SKILL_BASE);
        let might_off = usize::from(SkillId::MIGHT.raw() - PAL_SKILL_BASE);
        let fana_off = usize::from(SkillId::FANATICISM.raw() - PAL_SKILL_BASE);
        pal.skills.skill_levels[fana_off] = 1;
        pal.skills.skill_levels[conc_off] = 0;
        pal.skills.skill_levels[might_off] = 0;

        // Explicit --right-skill concentration / might without hard points yields None (no Fanat fallback).
        let conc_ov = Some(SkillOverride::Skill(SkillId::CONCENTRATION));
        let might_ov = Some(SkillOverride::Skill(SkillId::MIGHT));
        assert_eq!(resolve_paladin_aura_id(&pal, "smite", conc_ov), None);
        assert_eq!(resolve_paladin_aura_id(&pal, "smite", might_ov), None);

        // Concentration: ln34(60, 15) -> slvl 20 = 345%, slvl 23 = 390%, no IAS.
        pal.skills.skill_levels[conc_off] = 20;
        assert_eq!(
            resolve_paladin_aura_id(&pal, "smite", conc_ov),
            Some(SkillId::CONCENTRATION)
        );
        let conc_tbl =
            formulas.build_paladin_dps_tables(&pal, "smite", OffenseProfile::Smite, conc_ov, 5);
        assert_eq!(conc_tbl.aura_ed[0], 345);
        assert_eq!(conc_tbl.aura_ed[3], 390);
        assert_eq!(conc_tbl.aura_ias, vec![0]);

        // Might: ln34(40, 10) -> slvl 1 = 40%, slvl 5 = 80%, no IAS.
        pal.skills.skill_levels[might_off] = 1;
        assert_eq!(
            resolve_paladin_aura_id(&pal, "smite", might_ov),
            Some(SkillId::MIGHT)
        );
        let might_tbl =
            formulas.build_paladin_dps_tables(&pal, "smite", OffenseProfile::Smite, might_ov, 5);
        assert_eq!(might_tbl.aura_ed[0], 40);
        assert_eq!(might_tbl.aura_ed[4], 80);
        assert_eq!(might_tbl.aura_ias, vec![0]);

        // Auto-detect (right_skill == None) picks bound Concentration instead of Fanaticism fallback.
        pal.weapon_set = 0;
        match &mut pal.header {
            HeaderVariant::V69(h) => {
                h.hotkeys.right_skill_1 = u32::from(SkillId::CONCENTRATION.raw());
            }
            HeaderVariant::Common(h) => {
                h.hotkeys.right_skill_1 = u32::from(SkillId::CONCENTRATION.raw());
            }
        }
        assert_eq!(
            resolve_paladin_aura_id(&pal, "smite", None),
            Some(SkillId::CONCENTRATION)
        );
        let auto_tbl =
            formulas.build_paladin_dps_tables(&pal, "smite", OffenseProfile::Smite, None, 5);
        assert_eq!(auto_tbl.aura_ed[0], 345);
        assert_eq!(auto_tbl.aura_ias, vec![0]);
    }

    #[test]
    fn non_smite_melee_applies_support_aura_ed_and_ias() {
        let root = repo_root();
        let source = FsDataSource::new(root.join("data"));
        let formulas = SkillFormulas::load(&source).unwrap();
        let gd = GameData::load(&source).unwrap();
        let (mut pal, _) =
            load_d2s(root.join("tests/fixtures/paladin_snapshot/smite.d2s"), &gd).unwrap();

        let zeal_off = usize::from(SkillId::ZEAL.raw() - PAL_SKILL_BASE);
        let fana_off = usize::from(SkillId::FANATICISM.raw() - PAL_SKILL_BASE);
        let conc_off = usize::from(SkillId::CONCENTRATION.raw() - PAL_SKILL_BASE);
        pal.skills.skill_levels[zeal_off] = 4;
        pal.skills.skill_levels[fana_off] = 20;
        pal.skills.skill_levels[conc_off] = 20;

        // Zeal + Fanaticism: ln56(50, 17) -> slvl 20 = 373%, dm34(10, 40) -> slvl 20 = 35%.
        let fana_ov = Some(SkillOverride::Skill(SkillId::FANATICISM));
        let zeal_fana =
            formulas.build_paladin_dps_tables(&pal, "zeal", OffenseProfile::Zeal, fana_ov, 3);
        assert_eq!(zeal_fana.aura_ed[0], 373);
        assert_eq!(zeal_fana.aura_ias[0], 35);

        // Zeal + Concentration: ln34(60, 15) -> slvl 20 = 345%, no IAS.
        let conc_ov = Some(SkillOverride::Skill(SkillId::CONCENTRATION));
        let zeal_conc =
            formulas.build_paladin_dps_tables(&pal, "zeal", OffenseProfile::Zeal, conc_ov, 3);
        assert_eq!(zeal_conc.aura_ed[0], 345);
        assert_eq!(zeal_conc.aura_ias, vec![0]);

        // Elemental aura spec (holy-fire) must NOT pull in Fanaticism/Concentration ED/IAS.
        let hf_off = usize::from(SkillId::HOLY_FIRE.raw() - PAL_SKILL_BASE);
        pal.skills.skill_levels[hf_off] = 20;
        let hf_tbl =
            formulas.build_paladin_dps_tables(&pal, "holy-fire", OffenseProfile::Zeal, fana_ov, 3);
        assert!(hf_tbl.has_aura);
        assert_eq!(hf_tbl.aura_ed, vec![0]);
        assert_eq!(hf_tbl.aura_ias, vec![0]);

        // Disabled right_skill suppresses aura ED/IAS on non-Smite melee.
        let disabled_tbl = formulas.build_paladin_dps_tables(
            &pal,
            "zeal",
            OffenseProfile::Zeal,
            Some(SkillOverride::Disabled),
            3,
        );
        assert_eq!(disabled_tbl.aura_ed, vec![0]);
        assert_eq!(disabled_tbl.aura_ias, vec![0]);

        // Explicit --right-skill might with 0 hard points returns None (no Fanat fallback).
        let might_off = usize::from(SkillId::MIGHT.raw() - PAL_SKILL_BASE);
        let might_ov = Some(SkillOverride::Skill(SkillId::MIGHT));
        pal.skills.skill_levels[might_off] = 0;
        assert_eq!(resolve_paladin_aura_id(&pal, "zeal", might_ov), None);

        // Might on non-Smite melee (sacrifice) applies ED with no IAS.
        pal.skills.skill_levels[might_off] = 5;
        let sac_might = formulas.build_paladin_dps_tables(
            &pal,
            "sacrifice",
            OffenseProfile::Melee,
            might_ov,
            3,
        );
        assert_eq!(sac_might.aura_ed[0], 80);
        assert_eq!(sac_might.aura_ias, vec![0]);

        // Charge ignores IAS in D2R: Fanaticism applies ED, but aura_ias stays [0].
        let charge_fana =
            formulas.build_paladin_dps_tables(&pal, "charge", OffenseProfile::Melee, fana_ov, 3);
        assert_eq!(charge_fana.aura_ed[0], 373);
        assert_eq!(charge_fana.aura_ias, vec![0]);

        // Auto-detect on Zeal picks bound Concentration over Fanaticism fallback.
        use d2savior_core::d2s_struct::HeaderVariant;
        pal.weapon_set = 0;
        match &mut pal.header {
            HeaderVariant::V69(h) => {
                h.hotkeys.right_skill_1 = u32::from(SkillId::CONCENTRATION.raw());
            }
            HeaderVariant::Common(h) => {
                h.hotkeys.right_skill_1 = u32::from(SkillId::CONCENTRATION.raw());
            }
        }
        let zeal_auto =
            formulas.build_paladin_dps_tables(&pal, "zeal", OffenseProfile::Zeal, None, 3);
        assert_eq!(zeal_auto.aura_ed[0], 345);
        assert_eq!(zeal_auto.aura_ias, vec![0]);

        // Hammer spec overridden with OffenseProfile::Smite must still honor explicit/bound melee auras.
        let hammer_smite_fana =
            formulas.build_paladin_dps_tables(&pal, "hammer", OffenseProfile::Smite, fana_ov, 3);
        assert_eq!(hammer_smite_fana.aura_ed[0], 373);
        assert_eq!(hammer_smite_fana.aura_ias[0], 35);
        let hammer_smite_might =
            formulas.build_paladin_dps_tables(&pal, "hammer", OffenseProfile::Smite, might_ov, 3);
        assert_eq!(hammer_smite_might.aura_ed[0], 80);
        assert_eq!(hammer_smite_might.aura_ias, vec![0]);
        // Caster mode on hammer spec remains Concentration-only.
        assert_eq!(
            resolve_paladin_aura_id_for_offense(&pal, "hammer", OffenseProfile::Caster, fana_ov),
            None
        );
        assert_eq!(
            resolve_paladin_aura_id_for_offense(&pal, "hammer", OffenseProfile::Smite, fana_ov),
            Some(SkillId::FANATICISM)
        );
    }
}
