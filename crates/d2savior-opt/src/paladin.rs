//! Paladin leveling presets, spec detection, and breakpoint trade-off search.

use d2savior_core::constants::CLASS_SKILL_BASES;
use d2savior_core::constants::Difficulty;
use d2savior_core::d2s_struct::D2SStruct;
use d2savior_core::enums::{CharClass, SkillId};
use d2savior_core::resolver::GameDataResolver;
use d2savior_core::stash::SharedStash;
use d2savior_core::stats::{
    compute_anya_resist_bonus, compute_paladin_passive_max_res, current_difficulty,
    difficulty_resist_penalty,
};
use engine::{
    BuildConstraints, BuildResult, CasterSkillModel, CharacterStats, CharmSpec, ItemSpec,
    MeleeSkillModel, SkillModel, TargetProfile, UberBossProfile,
};
use thiserror::Error;

use crate::common::{
    CharacterBaseline, CommonError, FADE_PROC_ALL_RES, FADE_PROC_PDR_PCT, KeepGearSpec, TargetType,
    active_skill_bindings, detect_cta_bo_bonus, effective_char_level, format_diff_label,
    resolve_fixed_gear, synthesize_monster_stats, title_case_dashed, validate_paladin,
};
use crate::leveling_probe::{
    LevelingProbeConfig, collect_leveling_alternatives, format_opt1_label, probe_leveling_opt1,
};
use crate::monsters::{MfRoutePreset, MonsterTable};
use crate::presets::{ConstraintOverrides, ResolvedPreset};
use crate::respec::RespecBudget;
use crate::skill_tables::{DEFAULT_MAX_SKILL_BONUS, SkillFormulas, SkillOverride};

/// Paladin FHR breakpoint -> frames table.
pub const PALADIN_FHR_FRAMES: [(i32, i32); 7] =
    [(0, 9), (7, 8), (15, 7), (27, 6), (48, 5), (86, 4), (200, 3)];

/// Paladin FCR breakpoint -> frames table.
pub const PALADIN_FCR_FRAMES: [(i32, i32); 7] = [
    (0, 15),
    (9, 14),
    (18, 13),
    (30, 12),
    (48, 11),
    (75, 10),
    (125, 9),
];

/// Paladin FCR breakpoints (sorted ascending).
pub const PALADIN_FCR_BPS: [i32; 7] = [0, 9, 18, 30, 48, 75, 125];
/// Paladin FHR breakpoints (sorted ascending).
pub const PALADIN_FHR_BPS: [i32; 7] = [0, 7, 15, 27, 48, 86, 200];

const fn pal_offset(skill: SkillId) -> usize {
    (skill.raw() - CLASS_SKILL_BASES[CharClass::Paladin.raw() as usize]) as usize
}

// Paladin skill array offsets relative to CLASS_SKILL_BASES[CharClass::Paladin] (96).
const PAL_SACRIFICE: usize = pal_offset(SkillId::SACRIFICE);
const PAL_SMITE: usize = pal_offset(SkillId::SMITE);
const PAL_MIGHT: usize = pal_offset(SkillId::MIGHT);
const PAL_RESIST_FIRE: usize = pal_offset(SkillId::RESIST_FIRE);
const PAL_HOLY_BOLT: usize = pal_offset(SkillId::HOLY_BOLT);
const PAL_HOLY_FIRE: usize = pal_offset(SkillId::HOLY_FIRE);
const PAL_DEFIANCE: usize = pal_offset(SkillId::DEFIANCE);
const PAL_RESIST_COLD: usize = pal_offset(SkillId::RESIST_COLD);
const PAL_ZEAL: usize = pal_offset(SkillId::ZEAL);
const PAL_CHARGE: usize = pal_offset(SkillId::CHARGE);
const PAL_BLESSED_AIM: usize = pal_offset(SkillId::BLESSED_AIM);
const PAL_RESIST_LIGHT: usize = pal_offset(SkillId::RESIST_LIGHT);
const PAL_VENGEANCE: usize = pal_offset(SkillId::VENGEANCE);
const PAL_BLESSED_HAMMER: usize = pal_offset(SkillId::BLESSED_HAMMER);
const PAL_CONCENTRATION: usize = pal_offset(SkillId::CONCENTRATION);
const PAL_HOLY_FREEZE: usize = pal_offset(SkillId::HOLY_FREEZE);
const PAL_VIGOR: usize = pal_offset(SkillId::VIGOR);
const PAL_HOLY_SHIELD: usize = pal_offset(SkillId::HOLY_SHIELD);
const PAL_HOLY_SHOCK: usize = pal_offset(SkillId::HOLY_SHOCK);
const PAL_FOH: usize = pal_offset(SkillId::FIST_OF_THE_HEAVENS);
const PAL_FANATICISM: usize = pal_offset(SkillId::FANATICISM);

/// Metadata for a recognized Paladin build specialization.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaladinSpecInfo {
    pub spec: &'static str,
    pub skill_id: Option<SkillId>,
    pub skill_name: Option<&'static str>,
    pub skill_tabs: &'static [u8],
}

/// Look up [`PaladinSpecInfo`] by canonical spec name.
#[must_use]
pub fn paladin_spec_info(spec: &str) -> Option<PaladinSpecInfo> {
    match spec {
        "holy-fire" => Some(PaladinSpecInfo {
            spec: "holy-fire",
            skill_id: Some(SkillId::HOLY_FIRE),
            skill_name: Some("Holy Fire"),
            skill_tabs: &[1],
        }),
        "holy-freeze" => Some(PaladinSpecInfo {
            spec: "holy-freeze",
            skill_id: Some(SkillId::HOLY_FREEZE),
            skill_name: Some("Holy Freeze"),
            skill_tabs: &[1],
        }),
        "holy-shock" => Some(PaladinSpecInfo {
            spec: "holy-shock",
            skill_id: Some(SkillId::HOLY_SHOCK),
            skill_name: Some("Holy Shock"),
            skill_tabs: &[1],
        }),
        "hammer" => Some(PaladinSpecInfo {
            spec: "hammer",
            skill_id: Some(SkillId::BLESSED_HAMMER),
            skill_name: Some("Blessed Hammer"),
            skill_tabs: &[0],
        }),
        "foh" => Some(PaladinSpecInfo {
            spec: "foh",
            skill_id: Some(SkillId::FIST_OF_THE_HEAVENS),
            skill_name: Some("Fist of the Heavens"),
            skill_tabs: &[0],
        }),
        "holy-bolt" => Some(PaladinSpecInfo {
            spec: "holy-bolt",
            skill_id: Some(SkillId::HOLY_BOLT),
            skill_name: Some("Holy Bolt"),
            skill_tabs: &[0],
        }),
        "smite" => Some(PaladinSpecInfo {
            spec: "smite",
            skill_id: Some(SkillId::SMITE),
            skill_name: Some("Smite"),
            skill_tabs: &[0],
        }),
        "zeal" => Some(PaladinSpecInfo {
            spec: "zeal",
            skill_id: Some(SkillId::ZEAL),
            skill_name: Some("Zeal"),
            skill_tabs: &[0],
        }),
        "vengeance" => Some(PaladinSpecInfo {
            spec: "vengeance",
            skill_id: Some(SkillId::VENGEANCE),
            skill_name: Some("Vengeance"),
            skill_tabs: &[0],
        }),
        "charge" => Some(PaladinSpecInfo {
            spec: "charge",
            skill_id: Some(SkillId::CHARGE),
            skill_name: Some("Charge"),
            skill_tabs: &[0],
        }),
        "sacrifice" => Some(PaladinSpecInfo {
            spec: "sacrifice",
            skill_id: Some(SkillId::SACRIFICE),
            skill_name: Some("Sacrifice"),
            skill_tabs: &[0],
        }),
        "leveling" => Some(PaladinSpecInfo {
            spec: "leveling",
            skill_id: None,
            skill_name: None,
            skill_tabs: &[0, 1],
        }),
        _ => None,
    }
}

/// Errors returned while building Paladin optimizer baselines or running leveling probes.
#[derive(Debug, Error)]
pub enum PaladinError {
    #[error(transparent)]
    Common(#[from] CommonError),
    #[error(
        "Unknown Paladin spec '{spec}'; expected one of: holy-fire, holy-freeze, holy-shock, hammer, foh, holy-bolt, smite, zeal, vengeance, charge, sacrifice, leveling"
    )]
    UnknownSpec { spec: String },
    #[error("optimizer engine error")]
    Engine(#[from] engine::EngineError),
}

const fn is_elemental_aura_skill(id: SkillId) -> bool {
    matches!(
        id,
        SkillId::HOLY_FIRE | SkillId::HOLY_FREEZE | SkillId::HOLY_SHOCK
    )
}

/// Return engine [`engine::OffenseProfile`] (`Smite`, `Caster`, `Zeal`, or `Melee`).
#[must_use]
pub fn paladin_offense_profile(
    spec: &str,
    char_data: Option<&D2SStruct>,
    left_skill: Option<SkillOverride>,
    right_skill: Option<SkillOverride>,
) -> engine::OffenseProfile {
    if left_skill == Some(SkillOverride::Skill(SkillId::SMITE)) || spec == "smite" {
        return engine::OffenseProfile::Smite;
    }
    if matches!(spec, "hammer" | "foh" | "holy-bolt") {
        return engine::OffenseProfile::Caster;
    }
    if spec == "zeal" {
        return engine::OffenseProfile::Zeal;
    }
    if matches!(
        spec,
        "holy-fire" | "holy-freeze" | "holy-shock" | "leveling"
    ) && let Some(cd) = char_data
    {
        let skills: &[u8] = if cd.skills.is_valid() {
            &cd.skills.skill_levels
        } else {
            &[]
        };
        let has_smite = skills.get(PAL_SMITE).copied().unwrap_or(0) > 0;
        let has_zeal = skills.get(PAL_ZEAL).copied().unwrap_or(0) > 0;
        let (active_left, active_right) = active_skill_bindings(cd);
        let eff_left = left_skill.map_or_else(
            || (active_left.raw() != 0).then_some(active_left),
            SkillOverride::skill_id,
        );
        let eff_right = right_skill.map_or_else(
            || (active_right.raw() != 0).then_some(active_right),
            SkillOverride::skill_id,
        );
        let has_bindings = left_skill.is_some()
            || right_skill.is_some()
            || active_left.raw() != 0
            || active_right.raw() != 0;
        if has_bindings {
            if has_smite && (eff_left == Some(SkillId::SMITE) || eff_right == Some(SkillId::SMITE))
            {
                return engine::OffenseProfile::Smite;
            }
            if has_zeal && (eff_left == Some(SkillId::ZEAL) || eff_right == Some(SkillId::ZEAL)) {
                return engine::OffenseProfile::Zeal;
            }
            return engine::OffenseProfile::Melee;
        }
        if has_zeal {
            return engine::OffenseProfile::Zeal;
        }
    }
    engine::OffenseProfile::Melee
}

/// Infer the primary Paladin leveling specialization from allocated hard skill points.
#[must_use]
pub fn detect_paladin_spec(
    char_data: &D2SStruct,
    left_skill: Option<SkillOverride>,
    right_skill: Option<SkillOverride>,
) -> &'static str {
    if !char_data.skills.is_valid() {
        return "leveling";
    }
    let s = &char_data.skills.skill_levels;
    let (active_left, active_right) = active_skill_bindings(char_data);

    let right_is_ele = right_skill
        .and_then(SkillOverride::skill_id)
        .is_some_and(is_elemental_aura_skill);
    if left_skill == Some(SkillOverride::Skill(SkillId::SMITE)) && !right_is_ele {
        return "smite";
    }
    if right_skill == Some(SkillOverride::Disabled) {
        let eff_left = left_skill.map_or(Some(active_left), SkillOverride::skill_id);
        return match eff_left {
            Some(SkillId::SMITE) => "smite",
            Some(SkillId::ZEAL) => "zeal",
            _ => "leveling",
        };
    }
    if let Some(SkillOverride::Skill(rs)) = right_skill {
        match rs {
            SkillId::HOLY_FIRE => return "holy-fire",
            SkillId::HOLY_FREEZE => return "holy-freeze",
            SkillId::HOLY_SHOCK => return "holy-shock",
            _ => {}
        }
    }

    let pts = |idx: usize| i32::from(s[idx]);
    let right_is_salvation = right_skill == Some(SkillOverride::Skill(SkillId::SALVATION));
    let ele_pts = |idx: usize| if right_is_salvation { 0 } else { pts(idx) };
    let candidates: [(i32, i32, &'static str, SkillId); 11] = [
        (
            ele_pts(PAL_HOLY_FIRE),
            ele_pts(PAL_HOLY_FIRE) + ele_pts(PAL_RESIST_FIRE),
            "holy-fire",
            SkillId::HOLY_FIRE,
        ),
        (
            ele_pts(PAL_HOLY_FREEZE),
            ele_pts(PAL_HOLY_FREEZE) + ele_pts(PAL_RESIST_COLD),
            "holy-freeze",
            SkillId::HOLY_FREEZE,
        ),
        (
            ele_pts(PAL_HOLY_SHOCK),
            ele_pts(PAL_HOLY_SHOCK) + ele_pts(PAL_RESIST_LIGHT),
            "holy-shock",
            SkillId::HOLY_SHOCK,
        ),
        (
            pts(PAL_BLESSED_HAMMER),
            pts(PAL_BLESSED_HAMMER)
                + pts(PAL_CONCENTRATION)
                + pts(PAL_BLESSED_AIM)
                + pts(PAL_VIGOR),
            "hammer",
            SkillId::BLESSED_HAMMER,
        ),
        (
            pts(PAL_FOH),
            pts(PAL_FOH) + pts(PAL_HOLY_BOLT),
            "foh",
            SkillId::FIST_OF_THE_HEAVENS,
        ),
        (
            pts(PAL_HOLY_BOLT),
            pts(PAL_HOLY_BOLT) + pts(PAL_FOH),
            "holy-bolt",
            SkillId::HOLY_BOLT,
        ),
        (
            pts(PAL_SMITE),
            pts(PAL_SMITE) + pts(PAL_FANATICISM) + pts(PAL_HOLY_SHIELD),
            "smite",
            SkillId::SMITE,
        ),
        (
            pts(PAL_ZEAL),
            pts(PAL_ZEAL) + pts(PAL_SACRIFICE) + pts(PAL_FANATICISM),
            "zeal",
            SkillId::ZEAL,
        ),
        (
            pts(PAL_VENGEANCE),
            pts(PAL_VENGEANCE)
                + pts(PAL_RESIST_FIRE)
                + pts(PAL_RESIST_COLD)
                + pts(PAL_RESIST_LIGHT),
            "vengeance",
            SkillId::VENGEANCE,
        ),
        (
            pts(PAL_CHARGE),
            pts(PAL_CHARGE) + pts(PAL_VIGOR) + pts(PAL_MIGHT),
            "charge",
            SkillId::CHARGE,
        ),
        (
            pts(PAL_SACRIFICE),
            pts(PAL_SACRIFICE) + pts(PAL_FANATICISM),
            "sacrifice",
            SkillId::SACRIFICE,
        ),
    ];

    let eff_left = left_skill.map_or(Some(active_left), SkillOverride::skill_id);
    let eff_right = right_skill.map_or(Some(active_right), SkillOverride::skill_id);

    let mut best_key = (0i32, 0i32, 0u8);
    let mut best_spec = "leveling";
    for (p, syn, name, sid) in candidates {
        let bound = u8::from(eff_left == Some(sid) || eff_right == Some(sid));
        let key = (p, syn, bound);
        if key > best_key {
            best_key = key;
            best_spec = name;
        }
    }
    if best_key.0 > 0 {
        best_spec
    } else {
        "leveling"
    }
}

/// Return `(skill_name, allocated_hard_points)` for a Paladin spec.
#[must_use]
pub fn paladin_primary_skill_info(
    char_data: &D2SStruct,
    spec: &str,
) -> (Option<&'static str>, i32) {
    let Some(info) = paladin_spec_info(spec) else {
        return (None, 0);
    };
    let (Some(sid), Some(name)) = (info.skill_id, info.skill_name) else {
        return (None, 0);
    };
    if !char_data.skills.is_valid() {
        return (Some(name), 0);
    }
    let pal_base = CLASS_SKILL_BASES[usize::from(CharClass::Paladin.raw())];
    let pts = sid
        .raw()
        .checked_sub(pal_base)
        .and_then(|off| char_data.skills.skill_levels.get(usize::from(off)))
        .map_or(0, |&v| i32::from(v));
    (Some(name), pts)
}

/// Shared options for constructing Paladin baselines and presets.
#[derive(Debug, Clone)]
pub struct PaladinOptions<'a> {
    pub spec: Option<&'a str>,
    pub max_charm_slots: Option<i32>,
    pub limit: usize,
    pub bo_base_bonus: Option<i32>,
    pub keep_equipped: KeepGearSpec,
    pub targets: i32,
    pub target_type: TargetType,
    pub monster_id: Option<&'a str>,
    pub route: Option<MfRoutePreset>,
    pub monsters: Option<&'a MonsterTable>,
    pub left_skill: Option<SkillOverride>,
    pub right_skill: Option<SkillOverride>,
    pub char_level_override: Option<i32>,
    pub respec: Option<RespecBudget>,
    pub difficulty: Option<Difficulty>,
    pub enemy_conviction: i32,
    pub fade_proc: bool,
}

impl Default for PaladinOptions<'_> {
    fn default() -> Self {
        Self {
            spec: None,
            max_charm_slots: None,
            limit: 3,
            bo_base_bonus: None,
            keep_equipped: KeepGearSpec::None,
            targets: 1,
            target_type: TargetType::Champion,
            monster_id: None,
            route: None,
            monsters: None,
            left_skill: None,
            right_skill: None,
            char_level_override: None,
            respec: None,
            difficulty: None,
            enemy_conviction: 0,
            fade_proc: false,
        }
    }
}

/// Output of [`build_paladin_baseline`].
#[derive(Debug, Clone)]
pub struct PaladinBaseline {
    pub baseline: CharacterBaseline,
    pub char_level: i32,
    pub diff_name: String,
    pub resolved_spec: &'static str,
    pub mf_route: Option<engine::MfSpeedRoute>,
}

/// Construct a [`PaladinBaseline`] from save data, pool, and options.
pub fn build_paladin_baseline(
    char_data: &D2SStruct,
    extra_chars: &[D2SStruct],
    stashes: &[SharedStash],
    resolver: GameDataResolver<'_>,
    formulas: &SkillFormulas,
    opts: &PaladinOptions<'_>,
) -> Result<PaladinBaseline, PaladinError> {
    validate_paladin(char_data)?;

    let resolved_spec: &'static str = match opts.spec {
        Some(s) => {
            let low = s.to_ascii_lowercase();
            paladin_spec_info(&low)
                .ok_or(PaladinError::UnknownSpec { spec: low })?
                .spec
        }
        None => detect_paladin_spec(char_data, opts.left_skill, opts.right_skill),
    };

    let eff_level_override = match (opts.respec, opts.char_level_override) {
        (Some(r), None) => Some(r.char_level),
        (_, lvl) => lvl,
    };
    let char_level = eff_level_override.unwrap_or_else(|| effective_char_level(char_data));

    let diff = opts
        .difficulty
        .unwrap_or_else(|| current_difficulty(char_data));
    let aura_ele_res = formulas.build_paladin_salvation_res_table(
        char_data,
        resolved_spec,
        opts.right_skill,
        DEFAULT_MAX_SKILL_BONUS,
    );
    let diff_name = format_diff_label(
        diff,
        opts.enemy_conviction,
        opts.fade_proc,
        !aura_ele_res.is_empty(),
    );

    let conv_eff = formulas.compute_conviction_effect(opts.enemy_conviction);
    let fade_res = if opts.fade_proc { FADE_PROC_ALL_RES } else { 0 };
    let base_res = difficulty_resist_penalty(char_data, Some(diff))
        + compute_anya_resist_bonus(char_data)
        + fade_res;
    let pal_max = compute_paladin_passive_max_res(char_data);

    let bo_base_bonus = opts.bo_base_bonus.unwrap_or_else(|| {
        detect_cta_bo_bonus(
            Some(char_data),
            extra_chars,
            stashes,
            resolver,
            Some(char_level),
            0,
        )
    });

    let offense = paladin_offense_profile(
        resolved_spec,
        Some(char_data),
        opts.left_skill,
        opts.right_skill,
    );
    let pal_skills: &[u8] = if char_data.skills.is_valid() {
        &char_data.skills.skill_levels
    } else {
        &[]
    };
    let holy_shield_base_lvl = i32::from(pal_skills.get(PAL_HOLY_SHIELD).copied().unwrap_or(0));
    let defiance_base_lvl = i32::from(pal_skills.get(PAL_DEFIANCE).copied().unwrap_or(0));

    let skill_model = if matches!(
        offense,
        engine::OffenseProfile::Zeal
            | engine::OffenseProfile::Melee
            | engine::OffenseProfile::Smite
    ) {
        let t = formulas.build_paladin_dps_tables(
            char_data,
            resolved_spec,
            offense,
            opts.right_skill,
            DEFAULT_MAX_SKILL_BONUS,
        );
        SkillModel::Melee(MeleeSkillModel {
            aura_hit_dmg: t.aura_hit_dmg,
            aura_pulse_dps: t.aura_pulse_dps,
            action_ed: t.action_ed,
            action_hits: t.action_hits,
            has_aura: t.has_aura,
            aura_is_fire: t.aura_is_fire,
            action_ar_pct: t.action_ar_pct,
            aura_ar_pct: t.aura_ar_pct,
            aura_target_def_pct: t.aura_target_def_pct,
            holy_shield_base_lvl,
            defiance_base_lvl,
            aura_ed: t.aura_ed,
            aura_ias: t.aura_ias,
            aura_slow_pct: Vec::new(),
            aura_heal_hps: Vec::new(),
            aura_ele_res,
            ..MeleeSkillModel::default()
        })
    } else {
        let t = formulas.build_paladin_caster_dps_tables(
            char_data,
            resolved_spec,
            opts.right_skill,
            DEFAULT_MAX_SKILL_BONUS,
        );
        SkillModel::Caster(CasterSkillModel {
            blizz_base_lvl: 0,
            blizz_syn_pts: 0,
            cm_base_lvl: 0,
            holy_shield_base_lvl,
            defiance_base_lvl,
            spell_dmg: t.spell_dmg,
            spell_aura_mult: t.spell_aura_mult,
            spell_is_aoe: t.spell_is_aoe,
            spell_cooldown_frames: t.spell_cooldown_frames,
            aura_ele_res,
            ..CasterSkillModel::default()
        })
    };

    let eff_target_type = opts
        .route
        .map_or(opts.target_type, MfRoutePreset::target_type);
    let monster = synthesize_monster_stats(diff, eff_target_type, char_level);
    let default_monsters = MonsterTable::default();
    let monsters_ref = opts.monsters.unwrap_or(&default_monsters);
    let (
        mf_route,
        target_hp,
        target_cold_res,
        target_light_res,
        target_phys_res,
        target_block_pct,
        mlvl_ov,
        target_ar,
    ) = opts.route.map_or_else(
        || {
            opts.monster_id
                .and_then(|id| monsters_ref.get(id))
                .map_or_else(
                    || {
                        let rp = match eff_target_type {
                            TargetType::Boss => MfRoutePreset::Boss,
                            TargetType::Champion => MfRoutePreset::Champion,
                            TargetType::Trash => MfRoutePreset::Trash,
                        };
                        (
                            None,
                            monster.target_hp,
                            rp.default_cold_res(diff),
                            0,
                            0,
                            0,
                            None,
                            monster.target_ar,
                        )
                    },
                    |entry| {
                        let mlvl = Some(entry.level_for(diff)).filter(|&l| l > 0);
                        let hp = monsters_ref.avg_hp_at_level(entry, diff, mlvl, monster.target_hp);
                        let ar = monsters_ref
                            .ar_at_level(entry, diff, mlvl)
                            .unwrap_or(monster.target_ar);
                        (
                            None,
                            hp,
                            entry.cold_res(diff),
                            entry.light_res(diff),
                            entry.phys_res(diff),
                            entry.block_pct(diff),
                            mlvl,
                            ar,
                        )
                    },
                )
        },
        |rp| {
            let (r, hp, cr, pr, blk, mlvl) = rp.resolve(diff, monsters_ref, monster.target_hp);
            let lr = rp
                .monster_id()
                .and_then(|id| monsters_ref.get(id))
                .map_or(0, |e| e.light_res(diff));
            (Some(r), hp, cr, lr, pr, blk, mlvl, monster.target_ar)
        },
    );
    let gear_policy = resolve_fixed_gear(&opts.keep_equipped)?;
    let ps = &char_data.player_stats;

    let baseline = CharacterBaseline {
        character: CharacterStats {
            char_class: engine::CharClass::Paladin,
            char_level,
            base_life: opts
                .respec
                .map_or(ps.max_life() as i32, |r| r.zero_vit_life),
            base_mana: opts
                .respec
                .map_or(ps.max_mana() as i32, |r| r.zero_ene_mana),
            base_str: opts.respec.map_or(ps.strength() as i32, |r| r.start_str),
            base_dex: opts.respec.map_or(ps.dexterity() as i32, |r| r.start_dex),
            base_ar: 0,
            base_defense: 0,
            base_phys_2x: engine::Half::ZERO,
            base_hell_res: base_res,
            enemy_ele_res_penalty: -conv_eff.ele_res_reduction,
            enemy_def_pct: -conv_eff.def_reduction_pct,
            base_max_fr: pal_max.fire,
            base_max_lr: pal_max.lightning,
            base_max_cr: pal_max.cold,
            base_max_pr: 0,
            base_pdr_pct: if opts.fade_proc { FADE_PROC_PDR_PCT } else { 0 },
            bo_base_bonus,
            use_bo: bo_base_bonus > 0,
            respec_stat_budget: opts.respec.map_or(-1, |r| r.stat_budget),
            start_str: opts.respec.map_or(0, |r| r.start_str),
            start_dex: opts.respec.map_or(0, |r| r.start_dex),
            start_vit: opts.respec.map_or(0, |r| r.start_vit),
            start_ene: opts.respec.map_or(0, |r| r.start_ene),
            zero_vit_life: opts.respec.map_or(0, |r| r.zero_vit_life),
        },
        target: TargetProfile {
            targets: opts.targets.max(1),
            target_type: eff_target_type,
            target_def: monster.target_def,
            target_ar,
            target_lvl: mlvl_ov.unwrap_or(monster.target_lvl),
            target_hp,
            leech_eff_pct: crate::merc::difficulty_leech_eff_pct(diff),
            target_phys_res,
            target_cold_res,
            target_light_res,
            target_block_pct,
            uber_boss: UberBossProfile::from_monster_id(opts.monster_id),
            ..TargetProfile::default()
        },
        skills: skill_model,
        max_charm_slots: opts
            .max_charm_slots
            .unwrap_or(crate::common::DEFAULT_CHARM_SLOTS),
        gear_policy,
    };

    Ok(PaladinBaseline {
        baseline,
        char_level,
        diff_name,
        resolved_spec,
        mf_route,
    })
}

/// Output of [`build_paladin_preset_constraints`].
#[derive(Debug, Clone)]
pub struct PaladinPresetConstraints {
    pub title: String,
    pub constraints: BuildConstraints,
    pub resolved_spec: &'static str,
    pub diff_name: String,
}

/// Build a [`BuildConstraints`] profile from a resolved TOML preset for a Paladin.
pub fn build_paladin_preset_constraints(
    char_data: &D2SStruct,
    preset: &ResolvedPreset,
    extra_chars: &[D2SStruct],
    stashes: &[SharedStash],
    resolver: GameDataResolver<'_>,
    formulas: &SkillFormulas,
    opts: &PaladinOptions<'_>,
) -> Result<PaladinPresetConstraints, PaladinError> {
    let eff_targets = opts.targets.max(1);
    let mut base_opts = opts.clone();
    base_opts.targets = eff_targets;
    if let Some(tt) = preset.target_type
        && opts.route.is_none()
    {
        base_opts.target_type = tt;
    }
    base_opts.difficulty = preset.difficulty.or(opts.difficulty);
    base_opts.monster_id = preset.monster_id.as_deref().or(opts.monster_id);
    base_opts.enemy_conviction = preset.enemy_conviction;
    base_opts.fade_proc = preset.fade_proc;
    base_opts.max_charm_slots = opts.max_charm_slots.or(preset.charm_slots);

    let pb = build_paladin_baseline(
        char_data,
        extra_chars,
        stashes,
        resolver,
        formulas,
        &base_opts,
    )?;
    let offense = paladin_offense_profile(
        pb.resolved_spec,
        Some(char_data),
        opts.left_skill,
        opts.right_skill,
    );

    let mode = preset.mode;
    let mut constraints = pb.baseline.build_constraints(mode, opts.limit);
    preset.apply_to_constraints(&mut constraints);
    if let Some(r) = pb.mf_route {
        constraints.mf_route = Some(r);
    }
    constraints.offense = offense;

    let eff_target_type = constraints.target.target_type;
    let target_type_str = eff_target_type.as_str();
    let target_type_part = opts.route.map_or_else(
        || {
            if eff_target_type != TargetType::Champion {
                format!(", {target_type_str}")
            } else {
                String::new()
            }
        },
        |rp| format!(", route: {}", rp.as_str()),
    );

    let title = if let Some(preset_title) = &preset.title {
        let mut extra = Vec::new();
        if let Some(rp) = opts.route {
            extra.push(format!("route: {}", rp.as_str()));
        }
        if eff_targets > 1 {
            extra.push(format!("{eff_targets} targets"));
        }
        if opts.route.is_none() && eff_target_type != TargetType::Champion {
            extra.push(target_type_str.to_owned());
        }
        if extra.is_empty() {
            preset_title.clone()
        } else {
            format!("{preset_title} [{}]", extra.join(", "))
        }
    } else if preset.mode == engine::SearchMode::MaxRes && preset.name == "max-res" {
        format!(
            "Paladin Max Resist (lvl {}, {}{target_type_part})",
            pb.char_level, pb.diff_name
        )
    } else {
        let mode_str = preset.mode.as_str();
        let mode_label = if preset.mode == engine::SearchMode::MaxRes {
            "Max Resist".to_owned()
        } else {
            title_case_dashed(mode_str)
        };
        let name_part = if preset.name == "leveling" || preset.name == mode_str {
            String::new()
        } else {
            format!(" — {}", preset.name)
        };
        let target_suffix = if eff_targets > 1 {
            format!(", {eff_targets} targets")
        } else {
            String::new()
        };
        format!(
            "Paladin {mode_label}{name_part} (lvl {}, {}{target_suffix}{target_type_part})",
            pb.char_level, pb.diff_name
        )
    };

    Ok(PaladinPresetConstraints {
        title,
        constraints,
        resolved_spec: pb.resolved_spec,
        diff_name: pb.diff_name,
    })
}

/// Output of [`optimize_paladin_leveling`].
#[derive(Debug, Clone)]
pub struct PaladinLevelingResult {
    pub title: String,
    pub alternatives: Vec<(String, BuildResult)>,
    pub resolved_spec: &'static str,
    pub diff_name: String,
}

/// Optimize Paladin leveling gear and inventory charms across breakpoint/resist trade-offs.
pub fn optimize_paladin_leveling(
    inputs: crate::profiles::OptimizeInputs<'_>,
    items: &[ItemSpec],
    charms: &[CharmSpec],
    opts: &PaladinOptions<'_>,
    overrides: Option<&ConstraintOverrides>,
    title: Option<&str>,
) -> Result<PaladinLevelingResult, PaladinError> {
    let crate::profiles::OptimizeInputs {
        primary: char_data,
        extras: extra_chars,
        stashes,
        resolver,
        formulas,
    } = inputs;
    let eff_targets = opts.targets.max(1);
    let pb = build_paladin_baseline(char_data, extra_chars, stashes, resolver, formulas, opts)?;
    let offense = paladin_offense_profile(
        pb.resolved_spec,
        Some(char_data),
        opts.left_skill,
        opts.right_skill,
    );
    let is_caster = offense == engine::OffenseProfile::Caster;
    let is_smite = offense == engine::OffenseProfile::Smite;

    let (skill_name, _) = paladin_primary_skill_info(char_data, pb.resolved_spec);
    let spec_label = skill_name.map_or_else(|| title_case_dashed(pb.resolved_spec), str::to_owned);
    let target_suffix = if eff_targets > 1 {
        format!(", {eff_targets} targets")
    } else {
        String::new()
    };
    let target_type_str = opts.target_type.as_str();
    let target_type_part = if opts.target_type != TargetType::Champion {
        format!(", {target_type_str}")
    } else {
        String::new()
    };

    let eff_title = if let Some(t) = title {
        let mut extra = Vec::new();
        if eff_targets > 1 {
            extra.push(format!("{eff_targets} targets"));
        }
        if opts.target_type != TargetType::Champion {
            extra.push(target_type_str.to_owned());
        }
        if extra.is_empty() {
            t.to_owned()
        } else {
            format!("{t} [{}]", extra.join(", "))
        }
    } else {
        format!(
            "Paladin Leveling — {spec_label} (lvl {}, {}{target_suffix}{target_type_part})",
            pb.char_level, pb.diff_name
        )
    };

    if opts.limit == 0 {
        return Ok(PaladinLevelingResult {
            title: eff_title,
            alternatives: Vec::new(),
            resolved_spec: pb.resolved_spec,
            diff_name: pb.diff_name,
        });
    }

    let cfg = LevelingProbeConfig {
        offense,
        is_caster,
        is_smite,
        fcr_bps: &PALADIN_FCR_BPS,
        fhr_bps: &PALADIN_FHR_BPS,
        fhr_frames: &PALADIN_FHR_FRAMES,
        fcr_frames: &PALADIN_FCR_FRAMES,
    };

    let Some(opt1) = probe_leveling_opt1(items, charms, &pb.baseline, &cfg, overrides)
        .map_err(PaladinError::Engine)?
    else {
        return Ok(PaladinLevelingResult {
            title: eff_title,
            alternatives: Vec::new(),
            resolved_spec: pb.resolved_spec,
            diff_name: pb.diff_name,
        });
    };

    if opts.limit == 1 {
        let label = format_opt1_label(&opt1, &PALADIN_FHR_FRAMES, is_caster);
        return Ok(PaladinLevelingResult {
            title: eff_title,
            alternatives: vec![(label, opt1)],
            resolved_spec: pb.resolved_spec,
            diff_name: pb.diff_name,
        });
    }

    let collected = collect_leveling_alternatives(
        items,
        charms,
        &pb.baseline,
        opt1,
        opts.limit,
        &cfg,
        overrides,
    )
    .map_err(PaladinError::Engine)?;

    Ok(PaladinLevelingResult {
        title: eff_title,
        alternatives: collected,
        resolved_spec: pb.resolved_spec,
        diff_name: pb.diff_name,
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use d2savior_core::io::load_d2s;
    use d2savior_core::loader::FsDataSource;
    use d2savior_core::resolver::GameDataContext;

    use super::*;

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn detects_spec_and_builds_baseline_on_smite_fixture() {
        let root = repo_root();
        let source = FsDataSource::new(root.join("data"));
        let ctx = GameDataContext::load(&source, "enUS").unwrap();
        let formulas = SkillFormulas::load(&source).unwrap();
        let (pal, _) = load_d2s(
            root.join("tests/fixtures/paladin_snapshot/smite.d2s"),
            &ctx.game_data,
        )
        .unwrap();
        let resolver = ctx.resolver(pal.version);

        let pb = build_paladin_baseline(
            &pal,
            &[],
            &[],
            resolver,
            &formulas,
            &PaladinOptions::default(),
        )
        .unwrap();
        assert_eq!(pb.baseline.character.char_class, engine::CharClass::Paladin);
        assert!(pb.char_level >= 1);

        let monsters = MonsterTable::load(&source).unwrap();
        let uber = crate::presets::resolve_build_expr("uber", CharClass::Paladin, None, None, None)
            .unwrap();
        let uber_meph = crate::presets::resolve_build_expr(
            "uber-mephisto",
            CharClass::Paladin,
            None,
            None,
            None,
        )
        .unwrap();
        let opts = PaladinOptions {
            monsters: Some(&monsters),
            ..PaladinOptions::default()
        };
        let c_uber =
            build_paladin_preset_constraints(&pal, &uber[0], &[], &[], resolver, &formulas, &opts)
                .unwrap();
        assert_eq!(c_uber.constraints.target.target_hp, 655_000);
        assert_eq!(c_uber.constraints.target.target_phys_res, 50);
        assert_eq!(c_uber.constraints.target.target_lvl, 110);

        let c_meph = build_paladin_preset_constraints(
            &pal,
            &uber_meph[0],
            &[],
            &[],
            resolver,
            &formulas,
            &opts,
        )
        .unwrap();
        assert_eq!(c_meph.constraints.target.target_hp, 655_000);
        assert_eq!(c_meph.constraints.target.target_phys_res, 20);
        assert_eq!(c_meph.constraints.target.target_lvl, 110);
    }
}
