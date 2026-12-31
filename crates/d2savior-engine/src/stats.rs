use crate::dps::{HandWeapon, OffenseProfile};
use crate::types::{
    BuildConstraints, CharClass, Half, ItemSpec, SearchMode, SetId, TargetType, merc_aura,
};

macro_rules! with_stat_fields {
    ($mac:ident) => {
        $mac!(
            all_skills: i32 => add,
            class_skills: i32 => add,
            full_class_skills: i32 => add,
            blizz_skills: i32 => add,
            cm_skills: i32 => add,
            primary_skill: i32 => add,
            action_skill_bonus: i32 => add,
            aura_skill_bonus: i32 => add,
            off_ed: i32 => add,
            flat_phys_2x: Half => add,
            flat_fire_2x: Half => add,
            flat_elem_2x: Half => add,
            cold_dmg_pct: i32 => add,
            cold_pierce: i32 => add,
            cold_sunder: i32 => max,
            ds: i32 => add,
            cs_oskill: i32 => add,
            ow: i32 => add,
            ed_demon: i32 => add,
            ed_undead: i32 => add,
            psn_dps_2x: Half => add,
            pierce: i32 => add,
            ctc_static_pct: i32 => add,
            ctc_venom_dps_2x: Half => max,
            ctc_decrep_pct: i32 => add,
            ctc_curse_overwrite_penalty: i32 => add,
            ctc_lifetap_pct: i32 => add,
            ctc_orb_dmg_2x: Half => add,
            ar: i32 => add,
            ar_pct: i32 => add,
            itd: i32 => add,
            target_def_pct: i32 => add,
            item_conv_def_pct: i32 => max,
            fcr: i32 => add,
            fhr: i32 => add,
            frw: i32 => add,
            ias: i32 => add,
            cb: i32 => add,
            cbf: i32 => add,
            slow_target_pct: i32 => add,
            pdr_pct: i32 => add,
            clr_pct: i32 => max,
            cleansing_lvl: i32 => add,
            item_fanat_lvl: i32 => add,
            life_leech: i32 => add,
            fr: i32 => add,
            lr: i32 => add,
            cr: i32 => add,
            pr: i32 => add,
            max_fr: i32 => add,
            max_lr: i32 => add,
            max_cr: i32 => add,
            max_pr: i32 => add,
            mf: i32 => add,
            life: i32 => add,
            mana: i32 => add,
            life_per_lvl: i32 => add,
            mana_per_lvl: i32 => add,
            vit: i32 => add,
            ene: i32 => add,
            pct_life: i32 => add,
            pct_mana: i32 => add,
            mdr: i32 => add,
            dr_flat: i32 => add,
            fire_abs_pct: i32 => add,
            light_abs_pct: i32 => add,
            light_abs_flat: i32 => add,
            cold_abs_pct: i32 => add,
            cold_abs_flat: i32 => add,
            str_bonus: i32 => add,
            dex_bonus: i32 => add,
            defense: i32 => add,
            belt_slots: i32 => add,
            block_pct: i32 => add,
            fbr: i32 => add,
            def_skill: i32 => add,
            item_defiance_lvl: i32 => max,
            aura_mask: u32 => bitor,
            gear_flags: u32 => bitor,
        );
    };
}

macro_rules! stat_combine {
    (add, $a:expr, $b:expr) => {
        $a + $b
    };
    (max, $a:expr, $b:expr) => {
        $a.max($b)
    };
    (bitor, $a:expr, $b:expr) => {
        $a | $b
    };
}

macro_rules! stat_combine_assign {
    (add, $a:expr, $b:expr) => {
        $a += $b
    };
    (max, $a:expr, $b:expr) => {
        $a = $a.max($b)
    };
    (bitor, $a:expr, $b:expr) => {
        $a |= $b
    };
}

macro_rules! stat_max_each {
    (bitor, $a:expr, $b:expr) => {
        $a | $b
    };
    ($other:ident, $a:expr, $b:expr) => {
        $a.max($b)
    };
}

macro_rules! stat_dominates {
    (bitor, $a:expr, $b:expr) => {
        ($a & $b) == $b
    };
    ($other:ident, $a:expr, $b:expr) => {
        $a >= $b
    };
}

macro_rules! and_all {
    ($first:expr $(, $rest:expr)* $(,)?) => {
        $first $(&& $rest)*
    };
}

macro_rules! define_stats {
    ($( $field:ident : $ty:ty => $combine:ident ),* $(,)?) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
        pub struct Stats {
            $( pub $field: $ty, )*
        }

        impl Stats {
            pub(crate) fn add(self, o: Stats) -> Stats {
                Stats {
                    $( $field: stat_combine!($combine, self.$field, o.$field), )*
                }
            }

            #[inline]
            pub(crate) fn add_assign(&mut self, o: &Stats) {
                $( stat_combine_assign!($combine, self.$field, o.$field); )*
            }

            /// Component-wise maximum of every stat field (exact upper bound over a set of items).
            #[must_use]
            pub fn max_each(self, o: Stats) -> Stats {
                Stats {
                    $( $field: stat_max_each!($combine, self.$field, o.$field), )*
                }
            }

            /// Return `true` if every stat field in `self` is `>=` the corresponding field in `o`.
            #[must_use]
            pub fn dominates(self, o: Stats) -> bool {
                and_all!( $( stat_dominates!($combine, self.$field, o.$field) ),* )
            }
        }
    };
}

with_stat_fields!(define_stats);

impl Stats {
    pub(crate) fn total_skills(self) -> i32 {
        self.all_skills + self.class_skills
    }

    pub(crate) fn primary_power_skills(self) -> i32 {
        self.total_skills() + self.blizz_skills + self.primary_skill
    }

    pub(crate) fn primary_power_skills_for(self, offense: OffenseProfile, has_aura: bool) -> i32 {
        if offense.is_melee_dps()
            && (has_aura || self.action_skill_bonus != 0 || self.aura_skill_bonus != 0)
        {
            let bonus = if has_aura {
                self.aura_skill_bonus
            } else {
                self.action_skill_bonus.max(self.aura_skill_bonus)
            };
            self.total_skills() + self.blizz_skills + self.primary_skill + bonus
        } else {
            self.primary_power_skills()
        }
    }

    pub(crate) fn res_sum(self) -> i32 {
        self.fr + self.lr + self.cr + self.pr
    }

    pub(crate) fn max_res_sum(self) -> i32 {
        self.max_fr + self.max_lr + self.max_cr + self.max_pr
    }

    /// Return a copy of `self` with active defensive-aura F/L/C resist (e.g. Salvation) added.
    #[inline]
    pub(crate) fn with_aura_ele_res(mut self, skills: &crate::types::SkillModel) -> Self {
        if skills.has_aura_ele_res() {
            let salv =
                skills.aura_ele_res(self.all_skills + self.class_skills + self.aura_skill_bonus);
            self.fr += salv;
            self.lr += salv;
            self.cr += salv;
        }
        self
    }

    /// Zero fields unused by active constraints or `BuildScore` for exact dominance pruning.
    #[must_use]
    pub fn for_mode(mut self, c: &BuildConstraints) -> Self {
        let mode = c.mode;
        let offense = c.offense;
        let is_leveling = matches!(mode, SearchMode::Leveling | SearchMode::LevelingRes);
        let is_survival = mode == SearchMode::Survival;
        let is_mf_speed = mode == SearchMode::MfSpeed;
        let is_lk = mode == SearchMode::Lk;
        let caster_dps = offense.uses_caster_dps(c);
        let need_caster_dps = (mode == SearchMode::Power
            || is_mf_speed
            || is_leveling
            || is_survival
            || c.min_dps > 0)
            && caster_dps;
        let need_melee_dps = (is_mf_speed || is_leveling || is_survival || c.min_dps > 0)
            && offense.uses_dps_tables(c);
        let is_uber_death_cost = is_leveling && crate::objective::uses_uber_death_cost(c);
        if !(c.min_fcr > 0
            || (is_mf_speed && !c.character.char_class.is_merc())
            || (offense.uses_fcr() && mode != SearchMode::Power)
            || (offense.uses_fcr() && caster_dps))
        {
            self.fcr = 0;
        }
        if mode == SearchMode::Power
            && c.min_fhr <= 0
            && !(need_melee_dps && offense == OffenseProfile::Jab)
        {
            self.fhr = 0;
        }
        if !(need_caster_dps
            && c.skills
                .caster()
                .is_some_and(|m| !m.blizz_dmg.is_empty() || m.spell_element != 0))
        {
            self.cold_dmg_pct = 0;
            self.cold_pierce = 0;
        }
        if !(need_caster_dps && (c.target.target_cold_res >= 100 || c.target.cold_immune_pct > 0)) {
            self.cold_sunder = 0;
        }
        if !(need_caster_dps
            && c.skills
                .caster()
                .is_some_and(|m| !m.blizz_dmg.is_empty() || m.spell_element == 1))
        {
            self.cm_skills = 0;
        }
        let need_hs_block = c.min_block > 0
            && c.character.char_class == CharClass::Paladin
            && c.skills.holy_shield_base_lvl() > 0;
        let need_caster_action = need_caster_dps
            && c.skills
                .caster()
                .is_some_and(|m| !m.filler_dmg.is_empty() || !m.spell_dmg.is_empty());
        let need_caster_aura = need_caster_dps
            && c.skills
                .caster()
                .is_some_and(|m| !m.spell_aura_mult.is_empty() || !m.spell_mastery_pct.is_empty());
        if !(offense.is_melee_dps() || need_hs_block || need_caster_action) {
            self.action_skill_bonus = 0;
        }
        if !(offense.is_melee_dps() || need_caster_aura || c.skills.has_aura_ele_res()) {
            self.aura_skill_bonus = 0;
        }
        if !need_melee_dps {
            self.off_ed = 0;
            self.flat_phys_2x = Half::ZERO;
            self.flat_fire_2x = Half::ZERO;
            self.flat_elem_2x = Half::ZERO;
            self.ds = 0;
            self.cs_oskill = 0;
            self.ed_demon = 0;
            self.ed_undead = 0;
            self.psn_dps_2x = Half::ZERO;
            self.pierce = 0;
            self.ctc_static_pct = 0;
            self.ctc_venom_dps_2x = Half::ZERO;
            self.ctc_decrep_pct = 0;
            self.ctc_orb_dmg_2x = Half::ZERO;
            self.ar = 0;
            self.ar_pct = 0;
            self.itd = 0;
            self.target_def_pct = 0;
            self.item_conv_def_pct = 0;
        } else {
            if !c.target.target_type.allows_itd() {
                self.itd = 0;
            }
            if c.target.target_hp <= 0 {
                self.ctc_static_pct = 0;
            }
            if matches!(c.target.target_type, TargetType::Boss) {
                self.ed_undead = 0;
            }
            if c.target.targets <= 1 {
                self.pierce = 0;
            }
            if offense == OffenseProfile::Smite {
                self.flat_fire_2x = Half::ZERO;
                self.flat_elem_2x = Half::ZERO;
                self.ds = 0;
                self.cs_oskill = 0;
                self.ed_demon = 0;
                self.ed_undead = 0;
                self.psn_dps_2x = Half::ZERO;
                self.pierce = 0;
                self.ctc_venom_dps_2x = Half::ZERO;
                self.ar = 0;
                self.ar_pct = 0;
                self.itd = 0;
                self.target_def_pct = 0;
                self.item_conv_def_pct = 0;
            }
        }
        if matches!(
            mode,
            SearchMode::Speed | SearchMode::Lk | SearchMode::MaxLife
        ) && c.min_dps <= 0
        {
            self.blizz_skills = 0;
            self.primary_skill = 0;
        }
        if !(matches!(mode, SearchMode::Mf | SearchMode::MfSpeed) || c.min_mf > 0 || !c.allow_mf) {
            self.mf = 0;
        }
        if !matches!(
            mode,
            SearchMode::Power | SearchMode::MaxLife | SearchMode::Speed | SearchMode::Lk
        ) {
            self.mana = 0;
            self.mana_per_lvl = 0;
            self.ene = 0;
            self.pct_mana = 0;
        }
        if !(is_leveling || mode == SearchMode::Speed || is_mf_speed || is_lk || c.min_frw > 0) {
            self.frw = 0;
        }
        if !((is_leveling && offense != OffenseProfile::Caster) || need_melee_dps || c.min_ias > 0)
        {
            self.ias = 0;
        }
        if !(((is_leveling || is_survival || is_mf_speed || c.min_dps > 0)
            && (offense == OffenseProfile::Smite
                || (offense.uses_dps_tables(c) && c.target.target_hp > 0)))
            || c.min_cb > 0)
        {
            self.cb = 0;
        }
        if !(need_melee_dps || c.min_ow > 0) {
            self.ow = 0;
        }
        if !(is_leveling || is_survival || need_melee_dps || c.require_cbf) {
            self.cbf = 0;
        }
        if !((mode == SearchMode::Leveling && offense == OffenseProfile::Smite)
            || mode == SearchMode::Speed
            || is_survival
            || is_lk
            || is_uber_death_cost
            || c.min_pdr > 0)
        {
            self.pdr_pct = 0;
        }
        if !is_survival && c.min_ll <= 0 {
            self.life_leech = 0;
            if !(c.min_lifetap_ctc > 0 || (c.no_life_tap_override && need_melee_dps)) {
                self.ctc_lifetap_pct = 0;
            }
        }
        if !(is_survival || (need_melee_dps && offense == OffenseProfile::Jab)) {
            self.slow_target_pct = 0;
        }
        if !(is_survival && need_melee_dps) {
            self.ctc_curse_overwrite_penalty = 0;
        }
        if !is_survival {
            self.mdr = 0;
            self.clr_pct = 0;
            self.cleansing_lvl = 0;
        }
        if !(need_melee_dps || is_survival) {
            self.item_fanat_lvl = 0;
        }
        if !(is_survival || is_lk) {
            self.dr_flat = 0;
            self.defense = 0;
        }
        if !(is_survival || is_lk || is_uber_death_cost) {
            self.item_defiance_lvl = 0;
        }
        if c.min_fire_abs <= 0 {
            self.fire_abs_pct = 0;
        }
        if !is_uber_death_cost {
            self.light_abs_pct = 0;
            self.light_abs_flat = 0;
        }
        self.cold_abs_pct = 0;
        self.cold_abs_flat = 0;
        let mut keep_auras = c.required_auras;
        if is_survival && c.skills.has_prayer_heal() {
            keep_auras |= merc_aura::CLEANSING | merc_aura::MEDITATION;
        }
        if is_survival || need_melee_dps {
            keep_auras |= merc_aura::SANCTUARY;
        }
        self.aura_mask &= keep_auras;
        let mut keep_flags = c.required_flags;
        if is_mf_speed
            && c.character.char_class != CharClass::Sorceress
            && !c.character.char_class.is_merc()
        {
            keep_flags |= crate::types::gear_flag::TELEPORT;
        }
        self.gear_flags &= keep_flags;
        if c.min_block <= 0 && !is_lk && !is_uber_death_cost {
            self.block_pct = 0;
        }
        self.fbr = 0;
        if !((is_leveling || is_survival || is_mf_speed || c.min_dps > 0)
            && offense == OffenseProfile::Smite
            && c.skills.holy_shield_base_lvl() > 0)
            && !need_hs_block
            && !is_survival
            && !is_lk
            && !is_uber_death_cost
        {
            self.def_skill = 0;
        }
        if c.ignore_pr {
            self.pr = 0;
            self.max_pr = 0;
        }
        self
    }
}

pub(crate) type SetBonusSig = Vec<(i32, Stats)>;

/// Combine two dual-wielded one-handed weapon stat blocks into an effective Frenzy cycle stat block.
///
/// Weapon-local combat stats (`life_leech`, `ds`, `ed_demon`, `ed_undead`) are damage-weighted
/// across the two hands so a low-damage utility off-hand (e.g. Lawbringer) cannot bleed its
/// weapon LL onto a high-damage main-hand (e.g. Grief) and Headstriker's 100% DS only doubles
/// Headstriker's own swings. Proc rates (`ctc_decrep_pct`, `cb`, `ow`, `ias`, etc.) are
/// swing-averaged (50/50). Global stats (auras, skills, resists, attributes) combine normally.
///
/// Strictly monotone non-decreasing in both `s1` and `s2` for B&B upper-bound soundness.
pub(crate) fn combine_dual_wield_raw(
    s1: Stats,
    s2: Stats,
    phys1_2x: Half,
    phys2_2x: Half,
) -> Stats {
    let mut comb = s1.add(s2);
    let w1 = i64::from(phys1_2x.raw().max(1));
    let w2 = i64::from(phys2_2x.raw().max(1));
    let w_sum = w1 + w2;
    let wavg = |a: i32, b: i32| ((i64::from(a) * w1 + i64::from(b) * w2) / w_sum) as i32;

    comb.life_leech = wavg(s1.life_leech, s2.life_leech);
    comb.ds = wavg(s1.ds, s2.ds);
    comb.ed_demon = wavg(s1.ed_demon, s2.ed_demon);
    // Sanctuary's aura ED vs Undead is global on both hands, so use max when Sanctuary is active.
    comb.ed_undead = if (comb.aura_mask & merc_aura::SANCTUARY) != 0 {
        s1.ed_undead.max(s2.ed_undead)
    } else {
        wavg(s1.ed_undead, s2.ed_undead)
    };

    comb.ias = (s1.ias + s2.ias) / 2;
    comb.cb = (s1.cb + s2.cb) / 2;
    comb.ow = (s1.ow + s2.ow) / 2;
    comb.ctc_decrep_pct = (s1.ctc_decrep_pct + s2.ctc_decrep_pct) / 2;
    comb.ctc_curse_overwrite_penalty =
        (s1.ctc_curse_overwrite_penalty + s2.ctc_curse_overwrite_penalty).div_euclid(2);
    comb.ctc_lifetap_pct = (s1.ctc_lifetap_pct + s2.ctc_lifetap_pct) / 2;
    comb.ctc_static_pct = (s1.ctc_static_pct + s2.ctc_static_pct) / 2;
    comb.itd = i32::from(s1.itd > 0 && s2.itd > 0);
    comb.target_def_pct = (s1.target_def_pct + s2.target_def_pct) / 2;
    comb.flat_phys_2x = Half::from_raw((s1.flat_phys_2x.raw() + s2.flat_phys_2x.raw()) / 2);
    comb.flat_fire_2x = Half::from_raw((s1.flat_fire_2x.raw() + s2.flat_fire_2x.raw()) / 2);
    comb.flat_elem_2x = Half::from_raw((s1.flat_elem_2x.raw() + s2.flat_elem_2x.raw()) / 2);
    comb.psn_dps_2x = Half::from_raw((s1.psn_dps_2x.raw() + s2.psn_dps_2x.raw()) / 2);
    comb
}

/// Combine two dual-wielded one-handed weapons into an effective [`HandWeapon`] (averaged WSM & base damage).
pub(crate) fn combine_dual_wield_hand(first: &ItemSpec, second: &ItemSpec) -> HandWeapon {
    if second.is_empty() {
        return first.hand_weapon();
    }
    let h1 = first.hand_weapon();
    let h2 = second.hand_weapon();
    HandWeapon {
        wclass: h1.wclass,
        wsm: (h1.wsm + h2.wsm) / 2,
        phys_2x: Half::from_raw((h1.phys_2x.raw() + h2.phys_2x.raw()) / 2),
        str_pct: (h1.str_pct + h2.str_pct) / 2,
        dex_pct: (h1.dex_pct + h2.dex_pct) / 2,
        can_zeal: h1.can_zeal && h2.can_zeal,
        splash_fire: h1.splash_fire || h2.splash_fire,
        splash_fire_2x: Half::from_raw((h1.splash_fire_2x.raw() + h2.splash_fire_2x.raw()) / 2),
    }
}

pub(crate) fn equipped_hand_weapon(items: &[&ItemSpec]) -> HandWeapon {
    let mut first: Option<&ItemSpec> = None;
    for &it in items {
        if it.slot.is_weapon() && !it.is_empty() {
            if let Some(f) = first {
                return combine_dual_wield_hand(f, it);
            }
            first = Some(it);
        }
    }
    first.map_or_else(HandWeapon::empty, ItemSpec::hand_weapon)
}

pub(crate) fn eff_req(req: i32, self_bonus: i32) -> i32 {
    if req > 0 { req + self_bonus } else { 0 }
}

pub(crate) fn compute_effective_gear_stats_and_reqs(
    items: &[&ItemSpec],
) -> (Stats, i32, (i32, i32)) {
    if items.iter().all(|it| it.set_group.is_none()) {
        let mut gear = Stats::default();
        let mut all_sk_non_wep = 0;
        let mut req_str = 0;
        let mut req_dex = 0;
        let mut dw_first: Option<&ItemSpec> = None;
        let mut dw_second: Option<&ItemSpec> = None;
        for &it in items {
            if it.slot == crate::types::Slot::Weapon && !it.is_empty() {
                if dw_first.is_none() {
                    dw_first = Some(it);
                } else if dw_second.is_none() {
                    dw_second = Some(it);
                }
            }
        }
        if let (Some(w1), Some(w2)) = (dw_first, dw_second) {
            let mut used_w1 = false;
            let mut used_w2 = false;
            gear = gear.add(combine_dual_wield_raw(
                w1.stats(),
                w2.stats(),
                w1.wep_phys_2x,
                w2.wep_phys_2x,
            ));
            for &it in items {
                req_str = req_str.max(eff_req(it.req_str, it.stats.str_bonus));
                req_dex = req_dex.max(eff_req(it.req_dex, it.stats.dex_bonus));
                if !used_w1 && std::ptr::eq(it, w1) {
                    used_w1 = true;
                    continue;
                }
                if !used_w2 && std::ptr::eq(it, w2) {
                    used_w2 = true;
                    continue;
                }
                gear = gear.add(it.stats());
                if !it.is_weapon_or_shield() {
                    all_sk_non_wep += it.stats.all_skills;
                }
            }
            return (gear, all_sk_non_wep, (req_str, req_dex));
        }
        for &it in items {
            gear = gear.add(it.stats());
            if !it.is_weapon_or_shield() {
                all_sk_non_wep += it.stats.all_skills;
            }
            req_str = req_str.max(eff_req(it.req_str, it.stats.str_bonus));
            req_dex = req_dex.max(eff_req(it.req_dex, it.stats.dex_bonus));
        }
        return (gear, all_sk_non_wep, (req_str, req_dex));
    }

    let mut counts: Vec<(SetId, i32)> = Vec::new();
    let mut non_wep_counts: Vec<(SetId, i32)> = Vec::new();
    let mut seen: Vec<(SetId, i32)> = Vec::with_capacity(items.len());
    let mut non_wep_seen: Vec<(SetId, i32)> = Vec::with_capacity(items.len());
    for (idx, &it) in items.iter().enumerate() {
        let Some(group) = it.set_group else {
            continue;
        };
        let eid = if it.set_item_id != 0 {
            it.set_item_id
        } else {
            -(idx as i32 + 1)
        };
        if !seen.contains(&(group, eid)) {
            seen.push((group, eid));
            if let Some(entry) = counts.iter_mut().find(|(g, _)| *g == group) {
                entry.1 += 1;
            } else {
                counts.push((group, 1));
            }
        }
        if !it.is_weapon_or_shield() && !non_wep_seen.contains(&(group, eid)) {
            non_wep_seen.push((group, eid));
            if let Some(entry) = non_wep_counts.iter_mut().find(|(g, _)| *g == group) {
                entry.1 += 1;
            } else {
                non_wep_counts.push((group, 1));
            }
        }
    }

    let mut gear = Stats::default();
    let mut all_sk_non_wep = 0;
    let mut req_str = 0;
    let mut req_dex = 0;
    let mut dw_eff: Vec<(Stats, Half)> = Vec::new();
    for &it in items {
        let bonus = if let Some(group) = it.set_group
            && !it.set_bonuses.is_empty()
        {
            let cnt = counts
                .iter()
                .find(|(g, _)| *g == group)
                .map_or(0, |(_, c)| *c);
            it.active_set_bonus_stats(cnt)
        } else {
            Stats::default()
        };
        let eff = it.stats().add(bonus);
        if it.slot == crate::types::Slot::Weapon && !it.is_empty() {
            dw_eff.push((eff, it.wep_phys_2x));
        } else {
            gear = gear.add(eff);
        }
        if !it.is_weapon_or_shield() {
            all_sk_non_wep += eff.all_skills;
        }
        req_str = req_str.max(eff_req(it.req_str, it.stats.str_bonus + bonus.str_bonus));
        req_dex = req_dex.max(eff_req(it.req_dex, it.stats.dex_bonus + bonus.dex_bonus));
    }
    if dw_eff.len() == 2 {
        gear = gear.add(combine_dual_wield_raw(
            dw_eff[0].0,
            dw_eff[1].0,
            dw_eff[0].1,
            dw_eff[1].1,
        ));
    } else {
        for (eff, _) in dw_eff {
            gear = gear.add(eff);
        }
    }
    for (group, cnt) in &counts {
        if *cnt < 2 {
            continue;
        }
        if let Some(&rep) = items
            .iter()
            .find(|it| it.set_group == Some(*group) && !it.global_set_bonuses.is_empty())
        {
            gear = gear.add(rep.active_global_set_bonus_stats(*cnt));
            let nw_cnt = non_wep_counts
                .iter()
                .find(|(g, _)| g == group)
                .map_or(0, |(_, c)| *c);
            if nw_cnt >= 2 {
                all_sk_non_wep += rep.active_global_set_bonus_stats(nw_cnt).all_skills;
            }
        }
    }
    (gear, all_sk_non_wep, (req_str, req_dex))
}

#[cfg(test)]
pub(crate) fn compute_effective_gear_stats(items: &[&ItemSpec]) -> (Stats, i32) {
    let (gear, all_sk_non_wep, _) = compute_effective_gear_stats_and_reqs(items);
    (gear, all_sk_non_wep)
}
