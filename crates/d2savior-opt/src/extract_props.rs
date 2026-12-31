//! Property accumulation and class-specific stat mapping for optimizer extraction.

use d2savior_core::enums::{CharClass, SkillId, StatId};
use d2savior_core::property::{ScaledValue, adjust_property_values};
use d2savior_core::property_list::ParsedProperty;
use d2savior_core::resolver::GameDataResolver;
use engine::{CharmSpec, ItemSpec, OffenseProfile};

use crate::paladin::paladin_spec_info;
use crate::skill_tables::SkillFormulas;
use crate::sorc::{SorcElement, sorc_spec_info};

/// How a Paladin's aura skill ID is resolved during staffmod extraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PalAuraMode {
    /// Infer aura from `pal_spec` (matches Python sentinel `-1`).
    #[default]
    Auto,
    /// Explicitly no active aura.
    Disabled,
    /// Specific active aura skill.
    Skill(SkillId),
}

/// Which mercenary archetype (if any) an [`ExtractionContext`] is extracting items for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MercKind {
    Act2,
    Act5Frenzy,
    Act5TwoHand,
}

impl MercKind {
    #[must_use]
    pub const fn is_act5(self) -> bool {
        matches!(self, Self::Act5Frenzy | Self::Act5TwoHand)
    }

    #[must_use]
    pub const fn is_dual_wield(self) -> bool {
        matches!(self, Self::Act5Frenzy)
    }
}

/// Per-character class/skill context threaded through item and charm extraction.
#[derive(Debug, Clone)]
pub struct ExtractionContext {
    pub char_class: CharClass,
    pub char_level: i32,
    pub pal_spec: String,
    pub pal_offense: OffenseProfile,
    pub sorc_spec: String,
    pub sorc_filler_id: Option<SkillId>,
    pub sorc_armor_id: Option<SkillId>,
    pub pal_aura: PalAuraMode,
    pub merc_kind: Option<MercKind>,
    pub include_merc_procs: bool,
}

impl ExtractionContext {
    /// True when extracting gear for any mercenary archetype.
    #[must_use]
    pub const fn is_merc(&self) -> bool {
        self.merc_kind.is_some()
    }
}

impl Default for ExtractionContext {
    fn default() -> Self {
        Self {
            char_class: CharClass::Sorceress,
            char_level: 1,
            pal_spec: String::from("leveling"),
            pal_offense: OffenseProfile::Caster,
            sorc_spec: String::from("blizzard"),
            sorc_filler_id: None,
            sorc_armor_id: None,
            pal_aura: PalAuraMode::Auto,
            merc_kind: None,
            include_merc_procs: false,
        }
    }
}

/// Extra item metadata passed when converting [`PropAcc`] to an [`ItemSpec`].
#[derive(Debug, Clone, Default)]
pub struct ItemSpecMeta {
    pub name: String,
    pub canonical_name: String,
    pub slot: String,
    pub loc: String,
    pub guid: u32,
    pub req_str: i32,
    pub req_dex: i32,
    pub rarity: engine::ItemRarity,
    pub is_runeword: bool,
    pub is_ethereal: bool,
    pub belt_slots: i32,
    pub set_group: Option<engine::SetId>,
    pub set_item_id: i32,
    pub set_bonuses: Vec<(i32, engine::Stats)>,
    pub global_set_bonuses: Vec<(i32, engine::Stats)>,
    pub wsm: i32,
    pub wclass: String,
    pub wep_phys_2x: i32,
    pub wep_str_pct: i32,
    pub wep_dex_pct: i32,
    pub can_zeal: bool,
    pub splash_fire: bool,
    pub splash_fire_2x: i32,
}

/// Mutable accumulator for parsed item/charm properties.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PropAcc {
    pub all_skills: i32,
    pub class_skills: i32,
    pub full_class_skills: i32,
    pub blizz_skills: i32,
    pub cm_skills: i32,
    pub primary_skill: i32,
    pub action_skill_bonus: i32,
    pub aura_skill_bonus: i32,
    pub off_ed: i32,
    pub flat_phys_2x: i32,
    pub flat_fire_2x: i32,
    pub flat_elem_2x: i32,
    pub cold_dmg_pct: i32,
    pub cold_pierce: i32,
    pub ds: i32,
    pub cs_oskill: i32,
    pub ow: i32,
    pub ed_demon: i32,
    pub ed_undead: i32,
    pub psn_dps_2x: i32,
    pub pierce: i32,
    pub ctc_static_pct: i32,
    pub ctc_venom_dps_2x: i32,
    pub ctc_decrep_pct: i32,
    pub ctc_curse_overwrite_penalty: i32,
    pub ctc_lifetap_pct: i32,
    pub ctc_orb_dmg_2x: i32,
    pub ctc_teleport: bool,
    pub ctc_overwrites_life_tap: bool,
    pub ar: i32,
    pub ar_pct: i32,
    pub itd: i32,
    pub target_def_pct: i32,
    pub item_conv_def_pct: i32,
    pub fcr: i32,
    pub fhr: i32,
    pub frw: i32,
    pub ias: i32,
    pub cb: i32,
    pub cbf: i32,
    pub slow_target_pct: i32,
    pub pdr_pct: i32,
    pub clr_pct: i32,
    pub cleansing_lvl: i32,
    pub item_fanat_lvl: i32,
    pub life_leech: i32,
    pub fr: i32,
    pub lr: i32,
    pub cr: i32,
    pub pr: i32,
    pub max_fr: i32,
    pub max_lr: i32,
    pub max_cr: i32,
    pub max_pr: i32,
    pub mf: i32,
    pub life: i32,
    pub life_per_lvl: i32,
    pub mana: i32,
    pub mana_per_lvl: i32,
    pub vit: i32,
    pub ene: i32,
    pub pct_life: i32,
    pub pct_mana: i32,
    pub mdr: i32,
    pub dr_flat: i32,
    pub fire_abs_pct: i32,
    pub light_abs_pct: i32,
    pub light_abs_flat: i32,
    pub cold_abs_pct: i32,
    pub cold_abs_flat: i32,
    pub light_skills: i32,
    pub str_bonus: i32,
    pub dex_bonus: i32,
    pub req_pct: i32,
    pub defense: i32,
    pub block_pct: i32,
    pub fbr: i32,
    pub def_skill: i32,
    pub item_defiance_lvl: i32,
    pub cold_sunder: i32,
    pub aura_mask: u32,
    pub gear_flags: u32,
}

impl PropAcc {
    /// Return `true` if any optimizer-relevant combat/defense/utility stat is non-zero.
    #[must_use]
    pub const fn has_useful_stats(&self) -> bool {
        self.all_skills != 0
            || self.class_skills != 0
            || self.blizz_skills != 0
            || self.cm_skills != 0
            || self.primary_skill != 0
            || self.action_skill_bonus != 0
            || self.aura_skill_bonus != 0
            || self.off_ed != 0
            || self.flat_phys_2x != 0
            || self.flat_fire_2x != 0
            || self.flat_elem_2x != 0
            || self.cold_dmg_pct != 0
            || self.cold_pierce != 0
            || self.ds != 0
            || self.cs_oskill != 0
            || self.ow != 0
            || self.ed_demon != 0
            || self.ed_undead != 0
            || self.psn_dps_2x != 0
            || self.pierce != 0
            || self.ctc_static_pct != 0
            || self.ctc_venom_dps_2x != 0
            || self.ctc_decrep_pct != 0
            || self.ctc_curse_overwrite_penalty != 0
            || self.ctc_lifetap_pct != 0
            || self.ctc_orb_dmg_2x != 0
            || self.ar != 0
            || self.ar_pct != 0
            || self.itd != 0
            || self.target_def_pct != 0
            || self.item_conv_def_pct != 0
            || self.fcr != 0
            || self.fhr != 0
            || self.frw != 0
            || self.ias != 0
            || self.cb != 0
            || self.cbf != 0
            || self.slow_target_pct != 0
            || self.pdr_pct != 0
            || self.clr_pct != 0
            || self.life_leech != 0
            || self.fr != 0
            || self.lr != 0
            || self.cr != 0
            || self.pr != 0
            || self.max_fr != 0
            || self.max_lr != 0
            || self.max_cr != 0
            || self.max_pr != 0
            || self.mf != 0
            || self.life != 0
            || self.life_per_lvl != 0
            || self.mana != 0
            || self.mana_per_lvl != 0
            || self.vit != 0
            || self.ene != 0
            || self.pct_life != 0
            || self.pct_mana != 0
            || self.mdr != 0
            || self.dr_flat != 0
            || self.fire_abs_pct != 0
            || self.str_bonus != 0
            || self.dex_bonus != 0
            || self.item_defiance_lvl != 0
            || self.cleansing_lvl != 0
            || self.item_fanat_lvl != 0
            || self.aura_mask != 0
            || self.gear_flags != 0
    }

    /// Convert accumulated stats into an engine [`engine::Stats`].
    #[must_use]
    pub fn to_stats(&self, belt_slots: i32) -> engine::Stats {
        engine::Stats {
            all_skills: self.all_skills,
            class_skills: self.class_skills,
            full_class_skills: self.full_class_skills,
            blizz_skills: self.blizz_skills,
            cm_skills: self.cm_skills,
            primary_skill: self.primary_skill,
            action_skill_bonus: self.action_skill_bonus,
            aura_skill_bonus: self.aura_skill_bonus,
            off_ed: self.off_ed,
            flat_phys_2x: engine::Half::from_raw(self.flat_phys_2x),
            flat_fire_2x: engine::Half::from_raw(self.flat_fire_2x),
            flat_elem_2x: engine::Half::from_raw(self.flat_elem_2x),
            cold_dmg_pct: self.cold_dmg_pct,
            cold_pierce: self.cold_pierce,
            cold_sunder: 0,
            ds: self.ds,
            cs_oskill: self.cs_oskill,
            ow: self.ow,
            ed_demon: self.ed_demon,
            ed_undead: self.ed_undead,
            psn_dps_2x: engine::Half::from_raw(self.psn_dps_2x),
            pierce: self.pierce,
            ctc_static_pct: self.ctc_static_pct,
            ctc_venom_dps_2x: engine::Half::from_raw(self.ctc_venom_dps_2x),
            ctc_decrep_pct: self.ctc_decrep_pct,
            ctc_curse_overwrite_penalty: self.ctc_curse_overwrite_penalty,
            ctc_lifetap_pct: self.ctc_lifetap_pct,
            ctc_orb_dmg_2x: engine::Half::from_raw(self.ctc_orb_dmg_2x),
            ar: self.ar,
            ar_pct: self.ar_pct,
            itd: self.itd,
            target_def_pct: self.target_def_pct,
            item_conv_def_pct: self.item_conv_def_pct,
            fcr: self.fcr,
            fhr: self.fhr,
            frw: self.frw,
            ias: self.ias,
            cb: self.cb,
            cbf: self.cbf,
            slow_target_pct: self.slow_target_pct,
            pdr_pct: self.pdr_pct,
            clr_pct: self.clr_pct,
            cleansing_lvl: self.cleansing_lvl,
            item_fanat_lvl: self.item_fanat_lvl,
            life_leech: self.life_leech,
            fr: self.fr,
            lr: self.lr,
            cr: self.cr,
            pr: self.pr,
            max_fr: self.max_fr,
            max_lr: self.max_lr,
            max_cr: self.max_cr,
            max_pr: self.max_pr,
            mf: self.mf,
            life: self.life,
            mana: self.mana,
            life_per_lvl: self.life_per_lvl,
            mana_per_lvl: self.mana_per_lvl,
            vit: self.vit,
            ene: self.ene,
            pct_life: self.pct_life,
            pct_mana: self.pct_mana,
            mdr: self.mdr,
            dr_flat: self.dr_flat,
            fire_abs_pct: self.fire_abs_pct,
            light_abs_pct: self.light_abs_pct,
            light_abs_flat: self.light_abs_flat,
            cold_abs_pct: self.cold_abs_pct,
            cold_abs_flat: self.cold_abs_flat,
            str_bonus: self.str_bonus,
            dex_bonus: self.dex_bonus,
            defense: self.defense,
            belt_slots,
            block_pct: self.block_pct,
            fbr: self.fbr,
            def_skill: self.def_skill,
            item_defiance_lvl: self.item_defiance_lvl,
            aura_mask: self.aura_mask,
            gear_flags: self.gear_flags,
        }
    }

    /// Convert accumulated stats and `meta` into an engine [`ItemSpec`].
    #[must_use]
    pub fn to_item_spec(&self, meta: ItemSpecMeta) -> ItemSpec {
        ItemSpec {
            name: meta.name,
            canonical_name: meta.canonical_name,
            slot: meta.slot.parse().unwrap_or(engine::Slot::Helm),
            loc: meta.loc,
            guid: meta.guid,
            stats: self.to_stats(meta.belt_slots),
            req_str: meta.req_str,
            req_dex: meta.req_dex,
            rarity: meta.rarity,
            is_runeword: meta.is_runeword,
            is_ethereal: meta.is_ethereal,
            set_group: meta.set_group,
            set_item_id: meta.set_item_id,
            set_bonuses: meta.set_bonuses,
            global_set_bonuses: meta.global_set_bonuses,
            wsm: meta.wsm,
            wclass: engine::WeaponClass::parse_code(&meta.wclass),
            wep_phys_2x: engine::Half::from_raw(meta.wep_phys_2x),
            wep_str_pct: meta.wep_str_pct,
            wep_dex_pct: meta.wep_dex_pct,
            can_zeal: meta.can_zeal,
            splash_fire: meta.splash_fire,
            splash_fire_2x: engine::Half::from_raw(meta.splash_fire_2x),
            ctc_teleport: self.ctc_teleport,
            ctc_overwrites_life_tap: self.ctc_overwrites_life_tap,
            is_empty: false,
        }
    }

    /// Convert accumulated stats into an engine [`CharmSpec`].
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn to_charm_spec(
        &self,
        name: String,
        size: i32,
        loc: String,
        guid: u32,
        unique_id: Option<i32>,
        rarity: engine::ItemRarity,
        char_class: CharClass,
    ) -> CharmSpec {
        CharmSpec {
            name,
            size,
            loc,
            guid,
            fhr: self.fhr,
            fr: self.fr,
            lr: self.lr,
            cr: self.cr,
            pr: self.pr,
            mf: self.mf,
            life: self.life,
            mana: self.mana,
            frw: self.frw,
            light_skills: self.light_skills,
            str_bonus: self.str_bonus,
            dex_bonus: self.dex_bonus,
            skills: self.class_skills,
            unique_id,
            cold_sunder: self.cold_sunder != 0 && char_class == CharClass::Sorceress,
            rarity,
            action_skills: self.action_skill_bonus,
            aura_skills: self.aura_skill_bonus,
            all_skills: self.all_skills,
            vit: self.vit,
            ene: self.ene,
            ar: self.ar,
            flat_phys_2x: engine::Half::from_raw(self.flat_phys_2x),
            flat_fire_2x: engine::Half::from_raw(self.flat_fire_2x),
            flat_elem_2x: engine::Half::from_raw(self.flat_elem_2x),
            psn_dps_2x: engine::Half::from_raw(self.psn_dps_2x),
        }
    }
}

fn scaled_int_value(
    stat_id: StatId,
    pval: i64,
    resolver: &GameDataResolver<'_>,
    char_level: i32,
) -> Option<i32> {
    let mut a = [pval, 0, 0, 0];
    let lvl = u32::try_from(char_level.max(0)).ok();
    match adjust_property_values(stat_id, &mut a, resolver.get_stat(stat_id), lvl) {
        Some(ScaledValue::Int(v)) => Some(v as i32),
        _ => None,
    }
}

fn support_aura_for_spec(pal_spec: &str) -> Option<SkillId> {
    match pal_spec {
        "hammer" => Some(SkillId::CONCENTRATION),
        "smite" | "zeal" | "sacrifice" | "charge" | "leveling" => Some(SkillId::FANATICISM),
        "vengeance" => Some(SkillId::CONVICTION),
        _ => None,
    }
}

fn apply_sorc_prop(
    acc: &mut PropAcc,
    stat_id: StatId,
    pval: i32,
    params: &[i64],
    ctx: &ExtractionContext,
) {
    let sorc_id = i64::from(CharClass::Sorceress.raw());
    let spec_info = sorc_spec_info(&ctx.sorc_spec).or_else(|| sorc_spec_info("blizzard"));
    let element = spec_info.map_or(SorcElement::Cold, |i| i.element);
    match stat_id {
        StatId::CLASS_SKILLS if params.len() >= 2 && params[0] == sorc_id => {
            let bonus = params[1] as i32;
            acc.class_skills += bonus;
            acc.full_class_skills += bonus;
        }
        StatId::ELEM_SKILL
            if params.len() >= 2 && params[0] == 1 && element == SorcElement::Fire =>
        {
            acc.class_skills += params[1] as i32;
        }
        StatId::PASSIVE_COLD_MASTERY if element == SorcElement::Cold => {
            acc.cold_dmg_pct += pval;
        }
        StatId::PASSIVE_LTNG_MASTERY if element == SorcElement::Lightning => {
            acc.cold_dmg_pct += pval;
        }
        StatId::PASSIVE_FIRE_MASTERY if element == SorcElement::Fire => {
            acc.cold_dmg_pct += pval;
        }
        StatId::PASSIVE_COLD_PIERCE if element == SorcElement::Cold => {
            acc.cold_pierce += pval;
        }
        StatId::PASSIVE_LTNG_PIERCE if element == SorcElement::Lightning => {
            acc.cold_pierce += pval;
        }
        StatId::PASSIVE_FIRE_PIERCE if element == SorcElement::Fire => {
            acc.cold_pierce += pval;
        }
        StatId::SINGLE_SKILL if params.len() >= 2 => {
            let sid = u16::try_from(params[0]).ok().map(SkillId);
            let bonus = params[1] as i32;
            if let Some(info) = spec_info {
                if info.spec == "blizzard" {
                    if sid == Some(SkillId::BLIZZARD) {
                        acc.blizz_skills += bonus;
                    } else if sid == Some(SkillId::COLD_MASTERY) {
                        acc.cm_skills += bonus;
                    } else if ctx.sorc_filler_id.is_some() && sid == ctx.sorc_filler_id {
                        acc.action_skill_bonus += bonus;
                    }
                } else if sid == Some(info.skill_id) {
                    acc.action_skill_bonus += bonus;
                } else if sid == Some(info.element.mastery_id()) {
                    if info.element == SorcElement::Cold {
                        acc.cm_skills += bonus;
                    } else {
                        acc.aura_skill_bonus += bonus;
                    }
                }
            }
            if ctx.sorc_armor_id.is_some() && sid == ctx.sorc_armor_id {
                acc.def_skill += bonus;
            }
        }
        StatId::SKILL_TAB if params.len() >= 3 && params[1] == sorc_id => {
            // Sorceress skill tab: 0=Fire, 1=Lightning, 2=Cold
            let active_tab = i64::from(element.skill_tab());
            if params[0] == active_tab {
                acc.class_skills += params[2] as i32;
            } else if params[0] == 1 {
                acc.light_skills += params[2] as i32;
            }
        }
        _ => {}
    }
}

fn apply_paladin_staffmod(
    acc: &mut PropAcc,
    params: &[i64],
    ctx: &ExtractionContext,
    pal_primary_id: Option<SkillId>,
    split_skills: bool,
) {
    let &[raw_sid, raw_bonus, ..] = params else {
        return;
    };
    let sid = u16::try_from(raw_sid).ok().map(SkillId);
    let bonus = raw_bonus as i32;
    if sid == Some(SkillId::HOLY_SHIELD) {
        acc.def_skill += bonus;
    }
    if !split_skills {
        if pal_primary_id.is_some() && sid == pal_primary_id {
            acc.primary_skill += bonus;
        }
        return;
    }

    let eff_aura_id = match ctx.pal_aura {
        PalAuraMode::Auto => {
            if matches!(
                ctx.pal_spec.as_str(),
                "holy-fire" | "holy-freeze" | "holy-shock"
            ) {
                pal_primary_id
            } else {
                support_aura_for_spec(&ctx.pal_spec)
            }
        }
        PalAuraMode::Disabled => None,
        PalAuraMode::Skill(id) => Some(id),
    };

    let is_action = (sid == Some(SkillId::ZEAL) && ctx.pal_offense == OffenseProfile::Zeal)
        || (sid == Some(SkillId::SMITE) && ctx.pal_offense == OffenseProfile::Smite)
        || (ctx.pal_offense == OffenseProfile::Melee
            && matches!(ctx.pal_spec.as_str(), "sacrifice" | "charge" | "vengeance")
            && pal_primary_id.is_some()
            && sid == pal_primary_id)
        || (ctx.pal_offense == OffenseProfile::Caster
            && pal_primary_id.is_some()
            && sid == pal_primary_id);

    if is_action {
        acc.action_skill_bonus += bonus;
    }
    if eff_aura_id.is_some() && sid == eff_aura_id {
        acc.aura_skill_bonus += bonus;
    }
}

fn apply_paladin_skill_prop(
    acc: &mut PropAcc,
    stat_id: StatId,
    params: &[i64],
    ctx: &ExtractionContext,
    pal_primary_id: Option<SkillId>,
    pal_tabs: &[u8],
) -> bool {
    let pal_id = i64::from(CharClass::Paladin.raw());
    let split_skills = matches!(
        ctx.pal_offense,
        OffenseProfile::Zeal
            | OffenseProfile::Melee
            | OffenseProfile::Smite
            | OffenseProfile::Caster
    );
    match stat_id {
        StatId::CLASS_SKILLS if params.len() >= 2 && params[0] == pal_id => {
            let bonus = params[1] as i32;
            acc.class_skills += bonus;
            acc.full_class_skills += bonus;
            true
        }
        StatId::SKILL_TAB if params.len() >= 3 && params[1] == pal_id => {
            let tab = u8::try_from(params[0]).unwrap_or(u8::MAX);
            let bonus = params[2] as i32;
            if split_skills {
                let uses_defensive_aura = ctx.pal_aura == PalAuraMode::Skill(SkillId::SALVATION);
                let uses_offensive_aura =
                    matches!(ctx.pal_aura, PalAuraMode::Skill(id) if id != SkillId::SALVATION);
                if tab == 0 {
                    acc.action_skill_bonus += bonus;
                    acc.def_skill += bonus;
                } else if (tab == 1 && uses_offensive_aura) || (tab == 2 && uses_defensive_aura) {
                    acc.aura_skill_bonus += bonus;
                }
            } else if pal_tabs.contains(&tab) {
                acc.class_skills += bonus;
                if tab != 0 {
                    acc.def_skill -= bonus;
                }
            } else if tab == 0 {
                acc.def_skill += bonus;
            }
            true
        }
        StatId::ELEM_SKILL
            if params.len() >= 2 && params[0] == 1 && ctx.pal_spec == "holy-fire" =>
        {
            let bonus = params[1] as i32;
            if split_skills {
                acc.aura_skill_bonus += bonus;
            } else {
                acc.class_skills += bonus;
                acc.def_skill -= bonus;
            }
            true
        }
        StatId::SINGLE_SKILL if params.len() >= 2 => {
            apply_paladin_staffmod(acc, params, ctx, pal_primary_id, split_skills);
            true
        }
        _ => false,
    }
}

fn apply_paladin_ctc_prop(
    acc: &mut PropAcc,
    params: &[i64],
    pal_offense: OffenseProfile,
    formulas: &SkillFormulas,
) {
    if params.len() < 3 {
        return;
    }
    let slvl = params[0] as i32;
    let sid = u16::try_from(params[1]).ok().map(SkillId);
    let chance = params[2] as i32;
    let is_melee_or_smite = matches!(
        pal_offense,
        OffenseProfile::Zeal | OffenseProfile::Melee | OffenseProfile::Smite
    );
    if is_melee_or_smite && chance > 0 && sid.is_some_and(SkillId::overwrites_decrepify) {
        acc.ctc_curse_overwrite_penalty -= chance;
    }
    if sid == Some(SkillId::LIFE_TAP) {
        acc.ctc_lifetap_pct += chance;
        return;
    }
    if !is_melee_or_smite {
        return;
    }
    match sid {
        Some(SkillId::STATIC_FIELD) => acc.ctc_static_pct += chance,
        Some(SkillId::DECREPIFY) => acc.ctc_decrep_pct += chance,
        Some(SkillId::VENOM) if pal_offense != OffenseProfile::Smite => {
            acc.ctc_venom_dps_2x = acc.ctc_venom_dps_2x.max(formulas.venom_dps_2x(slvl));
        }
        Some(SkillId::FROZEN_ORB) => {
            let avg = formulas.frozen_orb_avg_dmg_2x(slvl);
            acc.ctc_orb_dmg_2x += ((f64::from(chance) / 100.0) * f64::from(avg)).round() as i32;
        }
        _ => {}
    }
}

fn apply_paladin_melee_combat_prop(
    acc: &mut PropAcc,
    prop: &ParsedProperty,
    resolver: &GameDataResolver<'_>,
    char_level: i32,
    is_weapon: bool,
) {
    let stat_id = prop.stat_id;
    let pval_i64 = prop.params.first().copied().unwrap_or(prop.value);
    let pval = pval_i64 as i32;
    let params = &prop.params;
    if let Some(target) = match stat_id.raw() {
        224 => Some(&mut acc.ar),
        225 => Some(&mut acc.ar_pct),
        243 => Some(&mut acc.ed_demon),
        244 => Some(&mut acc.ed_undead),
        250 => Some(&mut acc.ds),
        218 if !is_weapon => Some(&mut acc.flat_phys_2x),
        219 if !is_weapon => Some(&mut acc.off_ed),
        _ => None,
    } {
        if let Some(s) = scaled_int_value(stat_id, pval_i64, resolver, char_level) {
            *target += s;
        }
        return;
    }

    match stat_id {
        StatId::MAX_DAMAGE_PERCENT | StatId::DAMAGE_PERCENT if !is_weapon => acc.off_ed += pval,
        StatId::MIN_DAMAGE | StatId::MAX_DAMAGE if !is_weapon => acc.flat_phys_2x += pval,
        StatId::OSKILL
            if params.len() >= 2 && params[0] == i64::from(SkillId::CRITICAL_STRIKE.raw()) =>
        {
            acc.cs_oskill += params[1] as i32;
        }
        StatId::POISON_MIN_DAM => {
            let rate_sum = if params.len() >= 2 {
                params[0] + params[1]
            } else {
                params.first().copied().unwrap_or(0)
            };
            acc.psn_dps_2x += ((rate_sum as f64) * 25.0 / 256.0).round_ties_even() as i32;
        }
        StatId::POISON_MAX_DAM => {
            acc.psn_dps_2x += (f64::from(pval) * 25.0 / 256.0).round_ties_even() as i32;
        }
        StatId::IGNORE_TARGET_AC if pval > 0 => acc.itd = 1,
        _ => match stat_id.raw() {
            19 => acc.ar += pval,
            119 => acc.ar_pct += pval,
            116 => acc.target_def_pct += pval,
            121 => acc.ed_demon += pval,
            122 => acc.ed_undead += pval,
            141 => acc.ds += pval,
            156 => acc.pierce += pval,
            48 | 49 => acc.flat_fire_2x += pval,
            50..=55 => acc.flat_elem_2x += pval,
            123 | 124 if pval > 0 => acc.ar += (pval / 3).max(1),
            _ => {}
        },
    }
}

fn apply_open_wounds_prop(
    acc: &mut PropAcc,
    stat_id: StatId,
    pval_i64: i64,
    resolver: &GameDataResolver<'_>,
    char_level: i32,
) -> bool {
    match stat_id {
        StatId::OPEN_WOUNDS => {
            acc.ow += pval_i64 as i32;
            true
        }
        StatId::OPEN_WOUNDS_PER_LEVEL => {
            if let Some(s) = scaled_int_value(stat_id, pval_i64, resolver, char_level) {
                acc.ow += s;
            }
            true
        }
        _ => false,
    }
}

fn apply_paladin_prop(
    acc: &mut PropAcc,
    prop: &ParsedProperty,
    resolver: &GameDataResolver<'_>,
    formulas: &SkillFormulas,
    ctx: &ExtractionContext,
    is_weapon: bool,
) {
    let stat_id = prop.stat_id;
    let pval_i64 = prop.params.first().copied().unwrap_or(prop.value);
    let pval = pval_i64 as i32;
    let params = &prop.params;
    match stat_id.raw() {
        93 => {
            acc.ias += pval;
            return;
        }
        136 => {
            acc.cb += pval;
            return;
        }
        60 => {
            acc.life_leech += pval;
            return;
        }
        151 => {
            if params.len() >= 2
                && let Ok(sid) = u16::try_from(params[0])
                && SkillId(sid) == SkillId::DEFIANCE
            {
                acc.item_defiance_lvl = acc.item_defiance_lvl.max((params[1] as i32).max(1));
                acc.aura_mask |= engine::merc_aura::from_skill_id(sid);
            }
            return;
        }
        _ => {}
    }

    let (pal_primary_id, pal_tabs): (Option<SkillId>, &[u8]) = paladin_spec_info(&ctx.pal_spec)
        .map_or((None, &[0, 1]), |info| (info.skill_id, info.skill_tabs));

    if apply_paladin_skill_prop(acc, stat_id, params, ctx, pal_primary_id, pal_tabs) {
        return;
    }

    if stat_id == StatId::CRUSHING_BLOW_PER_LEVEL {
        if let Some(s) = scaled_int_value(stat_id, pval_i64, resolver, ctx.char_level) {
            acc.cb += s;
        }
        return;
    }
    if apply_open_wounds_prop(acc, stat_id, pval_i64, resolver, ctx.char_level) {
        return;
    }
    if matches!(stat_id, StatId::SKILL_ON_ATTACK | StatId::SKILL_ON_HIT) {
        apply_paladin_ctc_prop(acc, params, ctx.pal_offense, formulas);
        return;
    }

    match ctx.pal_offense {
        OffenseProfile::Zeal | OffenseProfile::Melee => {
            apply_paladin_melee_combat_prop(acc, prop, resolver, ctx.char_level, is_weapon);
        }
        OffenseProfile::Smite => match stat_id {
            StatId::MAX_DAMAGE_PERCENT | StatId::DAMAGE_PERCENT if !is_weapon => {
                acc.off_ed += pval;
            }
            StatId::MAX_DAMAGE_PERCENT_PER_LEVEL if !is_weapon => {
                if let Some(s) = scaled_int_value(stat_id, pval_i64, resolver, ctx.char_level) {
                    acc.off_ed += s;
                }
            }
            StatId::NORMAL_DAMAGE => acc.flat_phys_2x += pval * 2,
            _ => {}
        },
        _ => {}
    }
}

fn apply_act2_merc_prop(
    acc: &mut PropAcc,
    prop: &ParsedProperty,
    resolver: &GameDataResolver<'_>,
    formulas: &SkillFormulas,
    ctx: &ExtractionContext,
    is_weapon: bool,
) {
    let stat_id = prop.stat_id;
    let pval_i64 = prop.params.first().copied().unwrap_or(prop.value);
    let pval = pval_i64 as i32;
    let params = &prop.params;

    match stat_id.raw() {
        83 if ctx.merc_kind.is_some_and(MercKind::is_act5)
            && params.len() >= 2
            && params[0] == i64::from(CharClass::Barbarian.raw()) =>
        {
            acc.class_skills += params[1] as i32;
            return;
        }
        188 if ctx.merc_kind.is_some_and(MercKind::is_act5)
            && params.len() >= 3
            && params[1] == i64::from(CharClass::Barbarian.raw()) =>
        {
            let tab = params[0] as i32;
            let val = params[2] as i32;
            // Barbarian skill tabs: 0 = Combat Skills (Frenzy/Bash), 1 = Masteries (Iron Skin), 2 = Warcries (Taunt/Battle Cry)
            if tab == 0 {
                acc.action_skill_bonus += val;
            }
            return;
        }
        107 if ctx.merc_kind.is_some_and(MercKind::is_act5) && params.len() >= 2 => {
            let sid = params[0] as u16;
            let val = params[1] as i32;
            let is_frenzy = ctx.merc_kind == Some(MercKind::Act5Frenzy);
            if (is_frenzy && sid == 147) || (!is_frenzy && sid == 126) {
                acc.action_skill_bonus += val;
            }
            return;
        }
        93 => {
            acc.ias += pval;
            return;
        }
        136 => {
            acc.cb += pval;
            return;
        }
        60 => {
            acc.life_leech += pval;
            return;
        }
        151 => {
            if params.len() >= 2
                && let Ok(sid) = u16::try_from(params[0])
            {
                let slvl = (params[1] as i32).max(1);
                acc.aura_mask |= engine::merc_aura::from_skill_id(sid);
                match SkillId(sid) {
                    SkillId::CONCENTRATION => acc.off_ed += 60 + 15 * (slvl - 1),
                    SkillId::MIGHT => acc.off_ed += 40 + 10 * (slvl - 1),
                    SkillId::FANATICISM => {
                        acc.off_ed += 50 + 17 * (slvl - 1);
                        acc.ar_pct += 40 + 5 * (slvl - 1);
                        acc.item_fanat_lvl += slvl;
                    }
                    SkillId::CLEANSING => {
                        // Cleansing (skills.txt): dm34(30, 90) curse/poison length reduction.
                        // Tracked separately from Fade's clr_pct so Cure + Fade and Plague + Fade combine sequentially.
                        acc.cleansing_lvl += slvl;
                    }
                    SkillId::SANCTUARY => {
                        // D2R Sanctuary (skills.txt): +150 + 30*(slvl-1)% ED vs Undead + Undead PR=0% + KB.
                        acc.ed_undead += 150 + 30 * (slvl - 1);
                    }
                    SkillId::CONVICTION => {
                        let def_red = formulas.compute_conviction_effect(slvl).def_reduction_pct;
                        acc.item_conv_def_pct = acc.item_conv_def_pct.max(def_red);
                    }
                    _ => {}
                }
            }
            return;
        }
        _ => {}
    }

    if stat_id == StatId::CRUSHING_BLOW_PER_LEVEL {
        if let Some(s) = scaled_int_value(stat_id, pval_i64, resolver, ctx.char_level) {
            acc.cb += s;
        }
        return;
    }
    if apply_open_wounds_prop(acc, stat_id, pval_i64, resolver, ctx.char_level) {
        return;
    }
    if stat_id == StatId::SKILL_ON_GETHIT {
        if ctx.include_merc_procs
            && params.len() >= 3
            && params[2] > 0
            && let Ok(sid) = u16::try_from(params[1])
        {
            let slvl = (params[0] as i32).max(1);
            match SkillId(sid) {
                SkillId::FADE => {
                    // Fade (skills.txt): dm12(10, 75) all res, ln78(1, 1) = slvl% PDR,
                    // dm34(40, 90) curse length reduction.
                    let fade_res = 10 + (65 * ((110 * slvl) / (slvl + 6))) / 100;
                    acc.fr += fade_res;
                    acc.lr += fade_res;
                    acc.cr += fade_res;
                    acc.pr += fade_res;
                    acc.pdr_pct += slvl;
                    acc.clr_pct += 40 + (50 * ((110 * slvl) / (slvl + 6))) / 100;
                }
                SkillId::CHILLING_ARMOR => {
                    // Chilling Armor (skills.txt): 60 + 9*(slvl - 1)% defense.
                    acc.def_skill = acc.def_skill.max(slvl);
                }
                _ => {}
            }
        }
        return;
    }
    if matches!(stat_id, StatId::SKILL_ON_ATTACK | StatId::SKILL_ON_HIT) {
        apply_paladin_ctc_prop(acc, params, OffenseProfile::Melee, formulas);
        return;
    }

    apply_paladin_melee_combat_prop(acc, prop, resolver, ctx.char_level, is_weapon);
}

/// Accumulate parsed item/charm properties into `acc` using class/skill `ctx`.
pub fn apply_props_to_acc(
    acc: &mut PropAcc,
    props: &[ParsedProperty],
    resolver: &GameDataResolver<'_>,
    formulas: &SkillFormulas,
    ctx: &ExtractionContext,
    is_weapon: bool,
    include_defense_props: bool,
) {
    for prop in props {
        let pval_i64 = prop.params.first().copied().unwrap_or(prop.value);
        let pval = pval_i64 as i32;

        if let Some(target) = match prop.stat_id.raw() {
            216 => Some(&mut acc.life_per_lvl),
            217 => Some(&mut acc.mana_per_lvl),
            220 => Some(&mut acc.str_bonus),
            221 => Some(&mut acc.dex_bonus),
            222 => Some(&mut acc.ene),
            223 => Some(&mut acc.vit),
            230 => Some(&mut acc.cr),
            231 => Some(&mut acc.fr),
            232 => Some(&mut acc.lr),
            233 => Some(&mut acc.pr),
            240 => Some(&mut acc.mf),
            214 if include_defense_props => Some(&mut acc.defense),
            _ => None,
        } {
            if let Some(s) = scaled_int_value(prop.stat_id, pval_i64, resolver, ctx.char_level) {
                *target += s;
            }
            continue;
        }

        if matches!(
            prop.stat_id,
            StatId::SKILL_ON_ATTACK
                | StatId::SKILL_ON_KILL
                | StatId::SKILL_ON_HIT
                | StatId::SKILL_ON_GETHIT
        ) && prop.params.len() >= 3
            && prop.params[2] > 0
            && u16::try_from(prop.params[1])
                .ok()
                .is_some_and(|sid| SkillId(sid).overwrites_life_tap())
        {
            acc.ctc_overwrites_life_tap = true;
        }

        match prop.stat_id.raw() {
            0 => acc.str_bonus += pval,
            1 => acc.ene += pval,
            2 => acc.dex_bonus += pval,
            3 => acc.vit += pval,
            7 => acc.life += pval,
            9 => acc.mana += pval,
            20 => acc.block_pct += pval,
            34 => acc.dr_flat += pval,
            35 => acc.mdr += pval,
            36 => acc.pdr_pct += pval,
            39 => acc.fr += pval,
            40 => acc.max_fr += pval,
            41 => acc.lr += pval,
            42 => acc.max_lr += pval,
            43 => acc.cr += pval,
            44 => acc.max_cr += pval,
            45 => acc.pr += pval,
            46 => acc.max_pr += pval,
            76 => acc.pct_life += pval,
            77 => acc.pct_mana += pval,
            80 => acc.mf += pval,
            91 => acc.req_pct += pval,
            96 => acc.frw += pval,
            99 => acc.fhr += pval,
            102 => acc.fbr += pval,
            105 => acc.fcr += pval,
            127 => acc.all_skills += pval,
            142 => acc.fire_abs_pct += pval,
            144 => acc.light_abs_pct += pval,
            145 => acc.light_abs_flat += pval,
            148 => acc.cold_abs_pct += pval,
            149 => acc.cold_abs_flat += pval,
            150 => acc.slow_target_pct += pval,
            187 | 189 | 190 => {
                let target_sunder =
                    sorc_spec_info(&ctx.sorc_spec).map_or(187, |i| i.element.sunder_stat_id());
                if prop.stat_id.raw() == target_sunder {
                    acc.cold_sunder += pval;
                }
            }
            153 if pval > 0 => acc.cbf = 1,
            108 if pval > 0 => acc.gear_flags |= engine::gear_flag::RIP,
            117 if pval > 0 => acc.gear_flags |= engine::gear_flag::PMH,
            97 if prop.params.len() >= 2
                && prop.params[0] == i64::from(SkillId::TELEPORT.raw())
                && prop.params[1] > 0 =>
            {
                acc.gear_flags |= engine::gear_flag::TELEPORT;
            }
            201 if prop.params.len() >= 3
                && prop.params[1] == i64::from(SkillId::TELEPORT.raw())
                && prop.params[2] > 0 =>
            {
                acc.ctc_teleport = true;
            }
            31 if include_defense_props => acc.defense += pval,
            _ if ctx.is_merc() => {
                apply_act2_merc_prop(acc, prop, resolver, formulas, ctx, is_weapon);
            }
            _ => match ctx.char_class {
                CharClass::Sorceress => {
                    apply_sorc_prop(acc, prop.stat_id, pval, &prop.params, ctx);
                }
                CharClass::Paladin => {
                    apply_paladin_prop(acc, prop, resolver, formulas, ctx, is_weapon);
                }
                _ => {}
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use d2savior_core::loader::{FsDataSource, GameData};
    use d2savior_core::versions::SaveVersion;

    use super::*;

    fn load_env() -> (GameData, SkillFormulas) {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let src = FsDataSource::new(root.join("data"));
        (
            GameData::load(&src).unwrap(),
            SkillFormulas::load(&src).unwrap(),
        )
    }

    fn prop(stat_id: StatId, value: i64, params: Vec<i64>) -> ParsedProperty {
        ParsedProperty {
            stat_id,
            value,
            params,
        }
    }

    #[test]
    fn paladin_off_weapon_ed_does_not_double_count_min_damage_percent() {
        let (gd, formulas) = load_env();
        let resolver = GameDataResolver::new(&gd, None, SaveVersion::D2R_3X);
        let ctx = ExtractionContext {
            char_class: CharClass::Paladin,
            char_level: 75,
            pal_spec: "zeal".to_owned(),
            pal_offense: OffenseProfile::Zeal,
            ..ExtractionContext::default()
        };

        // Items like Frostburn / Fortitude store both stat 17 (MAX_DAMAGE_PERCENT) and stat 18 (MIN_DAMAGE_PERCENT).
        let props = vec![
            prop(StatId::MAX_DAMAGE_PERCENT, 57, vec![57]),
            prop(StatId::MIN_DAMAGE_PERCENT, 57, vec![57]),
            prop(StatId::DAMAGE_PERCENT, 10, vec![10]),
        ];
        let mut acc = PropAcc::default();
        apply_props_to_acc(&mut acc, &props, &resolver, &formulas, &ctx, false, false);
        assert_eq!(
            acc.off_ed, 67,
            "stat 18 must not double-count off-weapon ED"
        );

        // On weapons, stat 17/25 are weapon-local ED (not off-weapon ED).
        let mut wep_acc = PropAcc::default();
        apply_props_to_acc(
            &mut wep_acc,
            &props,
            &resolver,
            &formulas,
            &ctx,
            true,
            false,
        );
        assert_eq!(wep_acc.off_ed, 0);
    }

    #[test]
    fn poison_dps_uses_bankers_rounding_matching_python() {
        let (gd, formulas) = load_env();
        let resolver = GameDataResolver::new(&gd, None, SaveVersion::D2R_3X);
        let ctx = ExtractionContext {
            char_class: CharClass::Paladin,
            char_level: 99,
            pal_spec: "holy-fire".to_owned(),
            pal_offense: OffenseProfile::Melee,
            ..ExtractionContext::default()
        };

        // 128 * 25.0 / 256.0 == 12.5 -> round_ties_even() == 12 (so min+max = 24, not 26).
        let props = vec![
            prop(StatId::POISON_MIN_DAM, 128, vec![128]),
            prop(StatId::POISON_MAX_DAM, 128, vec![128]),
        ];
        let mut acc = PropAcc::default();
        apply_props_to_acc(&mut acc, &props, &resolver, &formulas, &ctx, false, false);
        assert_eq!(acc.psn_dps_2x, 24);
    }

    #[test]
    fn skill_on_gethit_teleport_sets_ctc_teleport_flag() {
        let (gd, formulas) = load_env();
        let resolver = GameDataResolver::new(&gd, None, SaveVersion::D2R_3X);
        let ctx = ExtractionContext::default();

        let mut occy_acc = PropAcc::default();
        apply_props_to_acc(
            &mut occy_acc,
            &[prop(
                StatId::SKILL_ON_GETHIT,
                0,
                vec![1, i64::from(SkillId::TELEPORT.raw()), 25],
            )],
            &resolver,
            &formulas,
            &ctx,
            true,
            false,
        );
        assert!(occy_acc.ctc_teleport);
        assert!(occy_acc.to_item_spec(ItemSpecMeta::default()).ctc_teleport);

        // Other CTC-when-struck skills (e.g. Static Field) must not set ctc_teleport.
        let mut other_acc = PropAcc::default();
        apply_props_to_acc(
            &mut other_acc,
            &[prop(
                StatId::SKILL_ON_GETHIT,
                0,
                vec![5, i64::from(SkillId::STATIC_FIELD.raw()), 15],
            )],
            &resolver,
            &formulas,
            &ctx,
            true,
            false,
        );
        assert!(!other_acc.ctc_teleport);
    }

    #[test]
    fn ctc_curse_flags_life_tap_overriding_skills_and_preserves_life_tap_and_decrep() {
        let (gd, formulas) = load_env();
        let resolver = GameDataResolver::new(&gd, None, SaveVersion::D2R_3X);
        let ctx = ExtractionContext {
            char_class: CharClass::Paladin,
            pal_offense: OffenseProfile::Smite,
            ..Default::default()
        };

        let overriding = [
            (StatId::SKILL_ON_GETHIT, SkillId::IRON_MAIDEN),
            (StatId::SKILL_ON_HIT, SkillId::AMPLIFY_DAMAGE),
            (StatId::SKILL_ON_HIT, SkillId::DECREPIFY),
            (StatId::SKILL_ON_HIT, SkillId::WEAKEN),
            (StatId::SKILL_ON_GETHIT, SkillId::LOWER_RESIST),
            (StatId::SKILL_ON_GETHIT, SkillId::DIM_VISION),
            (StatId::SKILL_ON_GETHIT, SkillId::TERROR),
            (StatId::SKILL_ON_HIT, SkillId::CONFUSE),
            (StatId::SKILL_ON_ATTACK, SkillId::ATTRACT),
            (StatId::SKILL_ON_KILL, SkillId::HOWL),
            (StatId::SKILL_ON_HIT, SkillId::TAUNT),
            (StatId::SKILL_ON_HIT, SkillId::BATTLE_CRY),
            (StatId::SKILL_ON_KILL, SkillId::GRIM_WARD),
            (StatId::SKILL_ON_GETHIT, SkillId::CLOAK_OF_SHADOWS),
        ];
        for (stat_id, skill_id) in overriding {
            let mut acc = PropAcc::default();
            apply_props_to_acc(
                &mut acc,
                &[prop(stat_id, 0, vec![2, i64::from(skill_id.raw()), 10])],
                &resolver,
                &formulas,
                &ctx,
                true,
                false,
            );
            assert!(
                acc.ctc_overwrites_life_tap,
                "expected ctc_overwrites_life_tap for {skill_id:?}"
            );
            assert!(
                acc.to_item_spec(ItemSpecMeta::default())
                    .ctc_overwrites_life_tap
            );
            if skill_id == SkillId::DECREPIFY {
                assert_eq!(acc.ctc_decrep_pct, 10);
                assert_eq!(acc.ctc_curse_overwrite_penalty, 0);
            } else if matches!(stat_id, StatId::SKILL_ON_HIT | StatId::SKILL_ON_ATTACK)
                && skill_id.overwrites_decrepify()
            {
                assert_eq!(
                    acc.ctc_curse_overwrite_penalty, -10,
                    "expected Decrepify overwrite penalty for {skill_id:?}"
                );
            } else {
                assert_eq!(
                    acc.ctc_curse_overwrite_penalty, 0,
                    "unexpected Decrepify overwrite penalty for {stat_id:?} {skill_id:?}"
                );
            }
        }

        // Life Tap itself and non-curse skills must NOT set ctc_curse.
        for (stat_id, skill_id) in [
            (StatId::SKILL_ON_HIT, SkillId::LIFE_TAP),
            (StatId::SKILL_ON_GETHIT, SkillId::TELEPORT),
            (StatId::SKILL_ON_GETHIT, SkillId::FADE),
            (StatId::SKILL_ON_HIT, SkillId::STATIC_FIELD),
        ] {
            let mut acc = PropAcc::default();
            apply_props_to_acc(
                &mut acc,
                &[prop(stat_id, 0, vec![5, i64::from(skill_id.raw()), 10])],
                &resolver,
                &formulas,
                &ctx,
                true,
                false,
            );
            assert!(
                !acc.ctc_overwrites_life_tap,
                "unexpected ctc_overwrites_life_tap for {skill_id:?}"
            );
            if skill_id == SkillId::LIFE_TAP {
                assert_eq!(acc.ctc_lifetap_pct, 10);
                assert_eq!(acc.ctc_curse_overwrite_penalty, -10);
            } else {
                assert_eq!(acc.ctc_curse_overwrite_penalty, 0);
            }
        }
    }

    #[test]
    fn act2_merc_fade_and_chilling_armor_procs_respect_toggle() {
        let (gd, formulas) = load_env();
        let resolver = GameDataResolver::new(&gd, None, SaveVersion::D2R_3X);
        let fade_prop = prop(
            StatId::SKILL_ON_GETHIT,
            0,
            vec![15, i64::from(SkillId::FADE.raw()), 5],
        );
        let ca_prop = prop(
            StatId::SKILL_ON_GETHIT,
            0,
            vec![15, i64::from(SkillId::CHILLING_ARMOR.raw()), 20],
        );

        let ctx_on = ExtractionContext {
            char_level: 89,
            merc_kind: Some(MercKind::Act2),
            include_merc_procs: true,
            ..ExtractionContext::default()
        };
        let mut acc_on = PropAcc::default();
        apply_props_to_acc(
            &mut acc_on,
            &[fade_prop.clone(), ca_prop.clone()],
            &resolver,
            &formulas,
            &ctx_on,
            false,
            false,
        );
        assert_eq!(
            (acc_on.fr, acc_on.lr, acc_on.cr, acc_on.pr),
            (60, 60, 60, 60)
        );
        assert_eq!(acc_on.pdr_pct, 15);
        assert_eq!(acc_on.clr_pct, 79);
        assert_eq!(acc_on.def_skill, 15);

        let cleansing_prop = prop(StatId(151), 0, vec![i64::from(SkillId::CLEANSING.raw()), 1]);
        let mut acc_cure = PropAcc::default();
        apply_props_to_acc(
            &mut acc_cure,
            &[cleansing_prop],
            &resolver,
            &formulas,
            &ctx_on,
            false,
            false,
        );
        assert_eq!(acc_cure.cleansing_lvl, 1);
        assert_eq!(acc_cure.to_stats(0).cleansing_lvl, 1);

        let ctx_off = ExtractionContext {
            include_merc_procs: false,
            ..ctx_on
        };
        let mut acc_off = PropAcc::default();
        apply_props_to_acc(
            &mut acc_off,
            &[fade_prop, ca_prop],
            &resolver,
            &formulas,
            &ctx_off,
            false,
            false,
        );
        assert_eq!(
            (acc_off.fr, acc_off.lr, acc_off.cr, acc_off.pr),
            (0, 0, 0, 0)
        );
        assert_eq!(acc_off.pdr_pct, 0);
        assert_eq!(acc_off.def_skill, 0);
    }

    #[test]
    fn paladin_salvation_routes_defensive_auras_tab_to_aura_skill_bonus() {
        use d2savior_core::resolver::GameDataContext;
        use std::path::PathBuf;

        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let source = FsDataSource::new(root.join("data"));
        let ctx_data = GameDataContext::load(&source, "enUS").unwrap();
        let formulas = SkillFormulas::load(&source).unwrap();
        let resolver = ctx_data.resolver(SaveVersion::D2R);

        let pal_id = i64::from(CharClass::Paladin.raw());
        let off_aura_tab = prop(StatId::SKILL_TAB, 2, vec![1, pal_id, 2]);
        let def_aura_tab = prop(StatId::SKILL_TAB, 3, vec![2, pal_id, 3]);

        let ctx_salv = ExtractionContext {
            char_class: CharClass::Paladin,
            char_level: 85,
            pal_spec: "smite".to_owned(),
            pal_offense: OffenseProfile::Smite,
            pal_aura: PalAuraMode::Skill(SkillId::SALVATION),
            ..ExtractionContext::default()
        };
        let mut acc_salv = PropAcc::default();
        apply_props_to_acc(
            &mut acc_salv,
            &[off_aura_tab.clone(), def_aura_tab.clone()],
            &resolver,
            &formulas,
            &ctx_salv,
            false,
            false,
        );
        assert_eq!(acc_salv.aura_skill_bonus, 3);

        let ctx_fana = ExtractionContext {
            pal_aura: PalAuraMode::Skill(SkillId::FANATICISM),
            ..ctx_salv
        };
        let mut acc_fana = PropAcc::default();
        apply_props_to_acc(
            &mut acc_fana,
            &[off_aura_tab, def_aura_tab],
            &resolver,
            &formulas,
            &ctx_fana,
            false,
            false,
        );
        assert_eq!(acc_fana.aura_skill_bonus, 2);
    }

    #[test]
    fn rest_in_peace_prop_sets_rip_gear_flag() {
        use d2savior_core::resolver::GameDataContext;
        use std::path::PathBuf;

        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let source = FsDataSource::new(root.join("data"));
        let ctx_data = GameDataContext::load(&source, "enUS").unwrap();
        let formulas = SkillFormulas::load(&source).unwrap();
        let resolver = ctx_data.resolver(SaveVersion::D2R);
        let ctx = ExtractionContext::default();

        let rip_prop = prop(StatId(108), 1, vec![1]);
        let mut acc = PropAcc::default();
        apply_props_to_acc(
            &mut acc,
            &[rip_prop],
            &resolver,
            &formulas,
            &ctx,
            false,
            false,
        );
        assert_eq!(
            acc.gear_flags & engine::gear_flag::RIP,
            engine::gear_flag::RIP
        );
        assert!(acc.has_useful_stats());
    }

    #[test]
    fn teleport_oskill_and_pmh_props_set_gear_flags() {
        use d2savior_core::resolver::GameDataContext;
        use std::path::PathBuf;

        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let source = FsDataSource::new(root.join("data"));
        let ctx_data = GameDataContext::load(&source, "enUS").unwrap();
        let formulas = SkillFormulas::load(&source).unwrap();
        let resolver = ctx_data.resolver(SaveVersion::D2R);
        let ctx = ExtractionContext::default();

        let tele_prop = prop(
            StatId::OSKILL,
            1,
            vec![i64::from(SkillId::TELEPORT.raw()), 1],
        );
        let pmh_prop = prop(StatId(117), 1, vec![1]);
        let cs_oskill = prop(
            StatId::OSKILL,
            6,
            vec![i64::from(SkillId::CRITICAL_STRIKE.raw()), 6],
        );

        let mut acc = PropAcc::default();
        apply_props_to_acc(
            &mut acc,
            &[tele_prop, pmh_prop, cs_oskill],
            &resolver,
            &formulas,
            &ctx,
            false,
            false,
        );
        assert_eq!(
            acc.gear_flags,
            engine::gear_flag::TELEPORT | engine::gear_flag::PMH
        );
        assert!(acc.has_useful_stats());
    }

    #[test]
    fn open_wounds_extracts_for_non_melee_paladin_and_act2_merc() {
        use d2savior_core::resolver::GameDataContext;
        use std::path::PathBuf;

        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let source = FsDataSource::new(root.join("data"));
        let ctx_data = GameDataContext::load(&source, "enUS").unwrap();
        let formulas = SkillFormulas::load(&source).unwrap();
        let resolver = ctx_data.resolver(SaveVersion::D2R);

        // Flat OW (10%) + OW/lvl (param 4 = 4/8 = 0.5 per lvl -> 40% at clvl 80).
        let ow_flat = prop(StatId::OPEN_WOUNDS, 10, vec![10]);
        let ow_lvl = prop(StatId::OPEN_WOUNDS_PER_LEVEL, 4, vec![4]);

        let pal_ctx = ExtractionContext {
            char_class: CharClass::Paladin,
            pal_spec: "hammer".to_owned(),
            pal_offense: OffenseProfile::Caster,
            char_level: 80,
            ..ExtractionContext::default()
        };
        let mut pal_acc = PropAcc::default();
        apply_props_to_acc(
            &mut pal_acc,
            &[ow_flat.clone(), ow_lvl.clone()],
            &resolver,
            &formulas,
            &pal_ctx,
            false,
            true,
        );
        assert_eq!(pal_acc.ow, 50);

        let merc_ctx = ExtractionContext {
            merc_kind: Some(MercKind::Act2),
            char_level: 80,
            ..ExtractionContext::default()
        };
        let mut merc_acc = PropAcc::default();
        apply_props_to_acc(
            &mut merc_acc,
            &[ow_flat, ow_lvl],
            &resolver,
            &formulas,
            &merc_ctx,
            false,
            true,
        );
        assert_eq!(merc_acc.ow, 50);
    }

    #[test]
    fn paladin_equipped_defiance_aura_extracts_item_defiance_lvl() {
        use d2savior_core::resolver::GameDataContext;
        use std::path::PathBuf;

        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let source = FsDataSource::new(root.join("data"));
        let ctx_data = GameDataContext::load(&source, "enUS").unwrap();
        let formulas = SkillFormulas::load(&source).unwrap();
        let resolver = ctx_data.resolver(SaveVersion::D2R);

        let pal_ctx = ExtractionContext {
            char_class: CharClass::Paladin,
            pal_spec: "smite".to_owned(),
            pal_offense: OffenseProfile::Smite,
            char_level: 89,
            ..ExtractionContext::default()
        };

        let def14 = prop(
            StatId(151),
            14,
            vec![i64::from(SkillId::DEFIANCE.raw()), 14],
        );
        let def16 = prop(
            StatId(151),
            16,
            vec![i64::from(SkillId::DEFIANCE.raw()), 16],
        );
        let fanat = prop(
            StatId(151),
            12,
            vec![i64::from(SkillId::FANATICISM.raw()), 12],
        );

        let mut acc = PropAcc::default();
        apply_props_to_acc(
            &mut acc,
            &[fanat],
            &resolver,
            &formulas,
            &pal_ctx,
            false,
            false,
        );
        assert_eq!(acc.item_defiance_lvl, 0);
        assert_eq!(acc.aura_mask, 0);

        apply_props_to_acc(
            &mut acc,
            &[def14, def16],
            &resolver,
            &formulas,
            &pal_ctx,
            false,
            false,
        );
        assert_eq!(acc.item_defiance_lvl, 16);
        assert_eq!(
            acc.aura_mask & engine::merc_aura::DEFIANCE,
            engine::merc_aura::DEFIANCE
        );
        assert!(acc.has_useful_stats());
        assert_eq!(acc.to_stats(0).item_defiance_lvl, 16);
    }

    #[test]
    fn act2_merc_conviction_aura_extracts_item_conv_def_pct() {
        use d2savior_core::resolver::GameDataContext;
        use std::path::PathBuf;

        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let source = FsDataSource::new(root.join("data"));
        let ctx_data = GameDataContext::load(&source, "enUS").unwrap();
        let formulas = SkillFormulas::load(&source).unwrap();
        let resolver = ctx_data.resolver(SaveVersion::D2R);

        let merc_ctx = ExtractionContext {
            merc_kind: Some(MercKind::Act2),
            char_level: 89,
            ..ExtractionContext::default()
        };
        let conv12 = prop(
            StatId(151),
            12,
            vec![i64::from(SkillId::CONVICTION.raw()), 12],
        );
        let mut acc = PropAcc::default();
        apply_props_to_acc(
            &mut acc,
            &[conv12],
            &resolver,
            &formulas,
            &merc_ctx,
            false,
            true,
        );
        assert_eq!(acc.item_conv_def_pct, 83);
        assert_eq!(
            acc.aura_mask & engine::merc_aura::CONVICTION,
            engine::merc_aura::CONVICTION
        );
        assert!(acc.has_useful_stats());
        assert_eq!(acc.to_stats(0).item_conv_def_pct, 83);
    }

    #[test]
    fn sorc_lightning_spec_extracts_light_tab_pierce_mastery_and_sunder() {
        let sorc_id = i64::from(CharClass::Sorceress.raw());
        let light_ctx = ExtractionContext {
            char_class: CharClass::Sorceress,
            sorc_spec: String::from("nova"),
            ..ExtractionContext::default()
        };

        // Lightning Skiller (+1 Lightning tab) goes into class_skills, NOT light_skills.
        let mut acc_sk = PropAcc::default();
        apply_sorc_prop(
            &mut acc_sk,
            StatId::SKILL_TAB,
            1,
            &[1, sorc_id, 1],
            &light_ctx,
        );
        assert_eq!(acc_sk.class_skills, 1);
        assert_eq!(acc_sk.light_skills, 0);

        // Cold Skiller (+1 Cold tab) is ignored for Lightning Sorc.
        let mut acc_cold = PropAcc::default();
        apply_sorc_prop(
            &mut acc_cold,
            StatId::SKILL_TAB,
            1,
            &[2, sorc_id, 1],
            &light_ctx,
        );
        assert_eq!(acc_cold.class_skills, 0);

        // Crescent Moon (-35% ELR) & Griffon's (+15% Light Dmg) map to active element stats;
        // Cold pierce/dmg are ignored for Lightning Sorc.
        let mut acc_gear = PropAcc::default();
        apply_sorc_prop(
            &mut acc_gear,
            StatId::PASSIVE_LTNG_PIERCE,
            35,
            &[35],
            &light_ctx,
        );
        apply_sorc_prop(
            &mut acc_gear,
            StatId::PASSIVE_LTNG_MASTERY,
            15,
            &[15],
            &light_ctx,
        );
        apply_sorc_prop(
            &mut acc_gear,
            StatId::PASSIVE_COLD_PIERCE,
            50,
            &[50],
            &light_ctx,
        );
        apply_sorc_prop(
            &mut acc_gear,
            StatId::PASSIVE_COLD_MASTERY,
            25,
            &[25],
            &light_ctx,
        );
        assert_eq!(acc_gear.cold_pierce, 35);
        assert_eq!(acc_gear.cold_dmg_pct, 15);

        // +N to Fire Skills (Magefist, Flickering Flame) applies to Fire Sorc, not Lightning.
        let fire_ctx = ExtractionContext {
            char_class: CharClass::Sorceress,
            sorc_spec: String::from("fire-ball"),
            ..ExtractionContext::default()
        };
        let mut acc_fire = PropAcc::default();
        apply_sorc_prop(&mut acc_fire, StatId::ELEM_SKILL, 3, &[1, 3], &fire_ctx);
        assert_eq!(acc_fire.class_skills, 3);
        let mut acc_non_fire = PropAcc::default();
        apply_sorc_prop(
            &mut acc_non_fire,
            StatId::ELEM_SKILL,
            3,
            &[1, 3],
            &light_ctx,
        );
        assert_eq!(acc_non_fire.class_skills, 0);
    }
}
