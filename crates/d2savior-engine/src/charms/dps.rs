use super::dp::{
    CharmGroup, StatTotals, UbGroupEntry, eval_sorted_ub, min_slots_for_res_axis, min_slots_for_val,
};
use super::solver::{CharmSolver, DpsIndex};
use crate::dps::{CthEval, FastLeafDps, HandWeapon, NonSkillDeltas, OffenseProfile};
use crate::eval::{
    EvalSummary, base_res_caps, compute_holy_shield, eval_build_summary_with_reqs,
    min_dex_for_block, res_caps,
};
use crate::objective::{
    BuildScore, life_bo_upper_bound, mf_speed_score_ub, score_eval_summary, uber_effective_dps,
    uber_ele_res_ub, uber_ele_res_weights, uber_ref_defense_and_block_ub, uses_uber_death_cost,
};
use crate::stats::Stats;
use crate::types::{BuildConstraints, CharClass, CharmSpec, HARD_MAX_PDR_PCT, Half, SearchMode};

#[derive(Clone, Copy)]
struct UberUbBounds {
    ctc_lifetap_pct: i32,
    life_bo: i32,
    pdr_pct: i32,
    defense: i32,
    block_pct: i32,
    fr: i32,
    lr: i32,
    cr: i32,
    light_abs: (i32, i32),
    fhr_frames: i32,
    caps: (i32, i32, i32),
    phys_dps: f64,
    land_rate: f64,
}

impl UberUbBounds {
    #[inline(always)]
    fn bound_dps(self, dps_combat: f64, c: &BuildConstraints) -> f64 {
        uber_effective_dps(
            dps_combat,
            self.phys_dps,
            self.land_rate,
            self.ctc_lifetap_pct,
            self.life_bo,
            self.pdr_pct,
            self.defense,
            self.block_pct,
            self.fr,
            self.lr,
            self.cr,
            self.light_abs,
            self.fhr_frames,
            c,
        )
    }

    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn bound_dps_with(
        self,
        dps_combat: f64,
        life_bo: i32,
        fr: i32,
        lr: i32,
        cr: i32,
        fhr_frames: i32,
        c: &BuildConstraints,
    ) -> f64 {
        // `(fr, lr, cr)` and `(self.fr, self.lr, self.cr)` are each LP-optimal resistance
        // triples for `m_res` (branch vs global). Component-wise `.min()` across two distinct
        // LP optima can under-bound a valid branch; instead pick the triple with the smaller
        // weighted res sum (equivalently larger `m_res`, tighter scalar DPS upper bound).
        let (wl, wc, wf) = uber_ele_res_weights(c);
        let w_branch = wl * lr.clamp(-100, 95) + wc * cr.clamp(-100, 95) + wf * fr.clamp(-100, 95);
        let w_global = wl * self.lr.clamp(-100, 95)
            + wc * self.cr.clamp(-100, 95)
            + wf * self.fr.clamp(-100, 95);
        let (eff_fr, eff_lr, eff_cr) = if w_branch <= w_global {
            (fr, lr, cr)
        } else {
            (self.fr, self.lr, self.cr)
        };
        uber_effective_dps(
            dps_combat,
            self.phys_dps,
            self.land_rate,
            self.ctc_lifetap_pct,
            life_bo.min(self.life_bo),
            self.pdr_pct,
            self.defense,
            self.block_pct,
            eff_fr,
            eff_lr,
            eff_cr,
            self.light_abs,
            fhr_frames.max(self.fhr_frames),
            c,
        )
    }
}

#[derive(Clone, Copy)]
pub(crate) struct DpsLeafInput {
    pub(crate) gear: Stats,
    pub(crate) all_sk_non_wep: i32,
    pub(crate) hw: HandWeapon,
    pub(crate) has_shield: bool,
    pub(crate) leaf: Stats,
    pub(crate) reqs: (i32, i32),
    pub(crate) cutoff: Option<(i32, i32, i32)>,
}

pub(crate) struct DpsBest<'a> {
    pub(crate) charms: Vec<&'a CharmSpec>,
    pub(crate) sum: EvalSummary,
    pub(crate) score: BuildScore,
}

impl<'a> CharmSolver<'a> {
    pub(crate) fn improve_for_dps(&mut self, input: DpsLeafInput, best: &mut DpsBest<'a>) {
        let DpsLeafInput {
            gear,
            all_sk_non_wep,
            hw,
            has_shield,
            leaf,
            reqs,
            cutoff,
        } = input;
        let best_charms = &mut best.charms;
        let best_sum = &mut best.sum;
        let best_score = &mut best.score;
        if self.dps.is_none() {
            return;
        }
        let offense = self.c.offense;
        let is_leveling = matches!(self.c.mode, SearchMode::Leveling | SearchMode::LevelingRes);
        let is_uber_death_cost = is_leveling && uses_uber_death_cost(self.c);
        let is_mf_speed = self.c.mode == SearchMode::MfSpeed;
        let caster_mode = offense.uses_caster_dps(self.c);
        let min_dps_f = f64::from(self.c.min_dps);
        let min_dps_ub_f = min_dps_f - 1e-6;
        let block_min_dex = if self.c.min_block > 0 && has_shield {
            let (hs_base, def_base) = (
                self.c.skills.holy_shield_base_lvl(),
                self.c.skills.defiance_base_lvl(),
            );
            let (_, _, hs_block_min) = compute_holy_shield(
                self.c.character.char_class,
                true,
                hs_base,
                def_base,
                gear.total_skills() + gear.def_skill,
            );
            let shield_block_min =
                (gear.block_pct + self.c.character.char_class.class_block_bonus() + hs_block_min)
                    .max(0);
            min_dex_for_block(
                self.c.min_block,
                shield_block_min,
                self.c.character.char_level,
            )
        } else {
            Some(0)
        };
        let respec_max_min_tdex = if self.c.character.is_respec() {
            block_min_dex.unwrap_or(0)
        } else {
            0
        };
        let req_dex_total = reqs.1.max(block_min_dex.unwrap_or(i32::MAX));
        let dps_leaf = if self.c.character.is_respec() {
            Stats {
                str_bonus: leaf.str_bonus.max(reqs.0),
                dex_bonus: leaf.dex_bonus.max(reqs.1).max(respec_max_min_tdex),
                ..leaf
            }
        } else {
            leaf
        };
        let base_fast = if caster_mode {
            FastLeafDps::default()
        } else {
            offense.fast_leaf_dps(hw, dps_leaf, self.c)
        };
        let gear_bucket = if caster_mode {
            0
        } else if self.c.character.is_respec() {
            OffenseProfile::dps_score(best_sum.dps)
        } else {
            OffenseProfile::dps_score(base_fast.eval_eff_dps())
        };
        let mut ub_leaf = leaf.add(self.charm_ub_stats());
        if self.c.character.is_respec() {
            let budget = self.c.character.respec_stat_budget;
            ub_leaf.str_bonus = ub_leaf
                .str_bonus
                .max(reqs.0)
                .min(ub_leaf.str_bonus + budget);
            ub_leaf.dex_bonus = ub_leaf
                .dex_bonus
                .max(reqs.1)
                .max(respec_max_min_tdex)
                .min(ub_leaf.dex_bonus + budget);
        }
        let caps_t = res_caps(leaf, self.c);
        let bc_t = base_res_caps(self.c);
        let base_caps = [
            caps_t.0.min(bc_t.0),
            caps_t.1.min(bc_t.1),
            caps_t.2.min(bc_t.2),
            caps_t.3.min(bc_t.3),
        ];
        let ub_res = ub_leaf.with_aura_ele_res(&self.c.skills);
        let (global_ub_dps, uber_ub) = if caster_mode {
            (offense.compute_caster_dps(ub_leaf, self.c), None)
        } else if is_uber_death_cost {
            let det = offense.compute_dps_detailed(hw, ub_leaf, self.c);
            let max_inv_vit = if self.c.character.is_respec() {
                self.c.character.respec_stat_budget.max(0)
            } else {
                0
            };
            let life_bo = life_bo_upper_bound(ub_leaf, max_inv_vit, self.c);
            let (defense, block_pct) = uber_ref_defense_and_block_ub(ub_leaf, has_shield, self.c);
            let pdr_pct = ub_leaf.pdr_pct.clamp(0, HARD_MAX_PDR_PCT);
            let aura_ele = if self.c.skills.has_aura_ele_res() {
                self.c.skills.aura_ele_res(
                    ub_leaf.all_skills + ub_leaf.class_skills + ub_leaf.aura_skill_bonus,
                )
            } else {
                0
            };
            let ch_ub = self.charm_ub_stats();
            let (ufr, ulr, ucr) = uber_ele_res_ub(
                (leaf.fr + aura_ele, leaf.lr + aura_ele, leaf.cr + aura_ele),
                (ch_ub.fr.max(0), ch_ub.lr.max(0), ch_ub.cr.max(0)),
                self.charm_ele_res_total_ub(),
                (caps_t.0, caps_t.1, caps_t.2),
                self.c,
            );
            let bounds = UberUbBounds {
                ctc_lifetap_pct: ub_leaf.ctc_lifetap_pct,
                life_bo,
                pdr_pct,
                defense,
                block_pct,
                fr: ufr,
                lr: ulr,
                cr: ucr,
                light_abs: (ub_leaf.light_abs_pct, ub_leaf.light_abs_flat),
                fhr_frames: self.c.character.char_class.fhr_bp_and_frames(ub_leaf.fhr).1,
                caps: (caps_t.0, caps_t.1, caps_t.2),
                phys_dps: det.phys_dps,
                land_rate: det.land_rate,
            };
            (det.eff_dps, Some(bounds))
        } else {
            (offense.compute_eff_dps(hw, ub_leaf, self.c), None)
        };
        if self.c.min_dps > 0 && global_ub_dps < min_dps_ub_f {
            return;
        }
        let global_ub_bucket = OffenseProfile::dps_score(
            uber_ub.map_or(global_ub_dps, |b| b.bound_dps(global_ub_dps, self.c)),
        );
        let res_axes: usize = if self.c.ignore_pr { 3 } else { 4 };
        let cbf_val = i32::from(leaf.cbf > 0);
        if is_leveling && let Some(cut) = cutoff {
            let ub_res_vals = [ub_res.fr, ub_res.lr, ub_res.cr, ub_res.pr];
            let max_res_base: i32 = (0..res_axes)
                .map(|r| ub_res_vals[r].min(base_caps[r]))
                .sum();
            let global_top3 = match self.c.mode {
                SearchMode::Leveling => (global_ub_bucket, max_res_base, cbf_val),
                SearchMode::LevelingRes => (max_res_base, global_ub_bucket, cbf_val),
                _ => return,
            };
            if global_top3 < cut {
                return;
            }
        }
        if is_mf_speed && let Some(cut) = cutoff {
            let global_ub_score = mf_speed_score_ub(
                ub_leaf.mf,
                global_ub_dps,
                ub_leaf.fcr,
                ub_leaf.frw,
                ub_leaf.gear_flags,
                self.c,
            );
            if global_ub_score < cut.0 {
                return;
            }
        }
        let Some(dps_refiner) = self.dps.as_deref_mut() else {
            return;
        };
        let dps = &dps_refiner.index;
        let non_dps_solver = &mut dps_refiner.non_dps_solver;
        let non_dps_str_ub = if caster_mode {
            non_dps_solver.ub.str_bonus
        } else {
            0
        };
        let non_dps_dex_ub = if caster_mode {
            non_dps_solver.ub.dex_bonus
        } else {
            0
        };
        if dps.groups.is_empty()
            && ((dps.pure_dps.is_empty() && dps.pure_str.max_gain == 0)
                || (is_leveling
                    && !is_uber_death_cost
                    && gear_bucket >= global_ub_bucket
                    && (self.c.min_dps <= 0 || best_sum.dps >= min_dps_f)
                    && best_sum.life_bo >= self.c.min_life))
        {
            return;
        }

        struct DpsStatic<'b, 'a> {
            pool: &'b [&'a CharmSpec],
            c: &'a BuildConstraints,
            is_leveling: bool,
            is_uber_death_cost: bool,
            uber_ub: Option<UberUbBounds>,
            is_mf_speed: bool,
            caster_mode: bool,
            min_dps_f: f64,
            min_dps_ub_f: f64,
            prepicked_sunder: Option<&'a CharmSpec>,
            non_dps_str_ub: i32,
            non_dps_dex_ub: i32,
            max_slots: i32,
            gear: Stats,
            all_sk_non_wep: i32,
            hw: HandWeapon,
            has_shield: bool,
            leaf: Stats,
            dps_leaf: Stats,
            respec_max_min_tdex: i32,
            req_dex_total: i32,
            reqs: (i32, i32),
            cutoff: Option<(i32, i32, i32)>,
            cbf_val: i32,
            dps: &'b DpsIndex,
            base_caps: [i32; 4],
            res_axes: usize,
            base_fast: FastLeafDps,
        }

        struct DpsMut<'b, 'a> {
            non_dps_solver: &'b mut CharmSolver<'a>,
            cur_indices: Vec<usize>,
            cand_charms: Vec<&'a CharmSpec>,
            pure_buf: Vec<(f64, u64)>,
            cth_cache: Vec<Option<CthEval>>,
            skill_fast_cache: Vec<([i32; 4], FastLeafDps)>,
            best_charms: &'b mut Vec<&'a CharmSpec>,
            best_sum: &'b mut EvalSummary,
            best_score: &'b mut BuildScore,
        }

        #[inline]
        fn cached_fast_for_skills(
            st: &DpsStatic<'_, '_>,
            cache: &mut Vec<([i32; 4], FastLeafDps)>,
            sk_key: [i32; 4],
            deltas: NonSkillDeltas,
        ) -> FastLeafDps {
            if sk_key == [0, 0, 0, 0] {
                return st.base_fast.with_non_skill_deltas(deltas);
            }
            if let Some((_, base_sk)) = cache.iter().find(|(k, _)| *k == sk_key) {
                return base_sk.with_non_skill_deltas(deltas);
            }
            let sk_leaf = StatTotals {
                all_skills: sk_key[0],
                class_skills: sk_key[1],
                action_skills: sk_key[2],
                aura_skills: sk_key[3],
                ..Default::default()
            }
            .add_to_stats(st.dps_leaf);
            let base_sk = st.c.offense.fast_leaf_dps(st.hw, sk_leaf, st.c);
            cache.push((sk_key, base_sk));
            base_sk.with_non_skill_deltas(deltas)
        }

        #[inline]
        fn required_dps_bucket(
            mode: SearchMode,
            res_ub: i32,
            cbf_val: i32,
            cutoff: Option<(i32, i32, i32)>,
            best_top2: (i32, i32),
        ) -> Option<i32> {
            match mode {
                SearchMode::Leveling => {
                    let mut req = if res_ub < best_top2.1 {
                        best_top2.0 + 1
                    } else {
                        best_top2.0
                    };
                    if let Some((cut_bkt, cut_res, cut_cbf)) = cutoff {
                        let c_req = if (res_ub, cbf_val) < (cut_res, cut_cbf) {
                            cut_bkt + 1
                        } else {
                            cut_bkt
                        };
                        req = req.max(c_req);
                    }
                    Some(req)
                }
                SearchMode::LevelingRes => {
                    if res_ub < best_top2.0 || cutoff.is_some_and(|cut| res_ub < cut.0) {
                        return None;
                    }
                    let mut req = if res_ub == best_top2.0 {
                        best_top2.1
                    } else {
                        0
                    };
                    if let Some((cut_res, cut_bkt, cut_cbf)) = cutoff
                        && res_ub == cut_res
                    {
                        req = req.max(if cbf_val < cut_cbf {
                            cut_bkt + 1
                        } else {
                            cut_bkt
                        });
                    }
                    Some(req)
                }
                _ => None,
            }
        }

        fn leaf_with_cur(leaf: Stats, cur: StatTotals, _class: CharClass) -> Stats {
            cur.add_to_stats(leaf)
        }

        #[inline]
        fn max_life_bo_ub(
            st: &DpsStatic<'_, '_>,
            g_idx: usize,
            rem_slots: i32,
            cur_life: i32,
            cur_vit_life: i32,
            rem_all_sk: i32,
            cur_all_sk: i32,
        ) -> i32 {
            let dps = st.dps;
            let rs = rem_slots.max(0);
            let max_s = (rs as usize).min(dps.nd_life_at.len() - 1);
            let (add_life, add_vit_life) = if g_idx >= dps.groups.len() {
                (dps.nd_life_at[max_s], dps.nd_vit_life_at[max_s])
            } else {
                let mut best_l = 0i32;
                let mut best_v = 0i32;
                for s in 0..=max_s {
                    let dps_rem = rs - s as i32;
                    best_l = best_l
                        .max(dps.nd_life_at[s] + eval_sorted_ub(&dps.order_life, g_idx, dps_rem));
                    best_v = best_v.max(
                        dps.nd_vit_life_at[s] + eval_sorted_ub(&dps.order_vit_life, g_idx, dps_rem),
                    );
                }
                (best_l, best_v)
            };
            let class = st.c.character.char_class;
            let sunder_life = st.prepicked_sunder.map_or(0, |s| s.life);
            let sunder_vit_life = st.prepicked_sunder.map_or(0, |s| class.life_per_vit(s.vit));
            let bo_able_life =
                st.c.character.base_life + st.gear.life + sunder_life + cur_life + add_life;
            let vit_life =
                class.life_per_vit(st.gear.vit) + sunder_vit_life + cur_vit_life + add_vit_life;
            let sunder_all_sk = st.prepicked_sunder.map_or(0, |s| s.all_skills);
            let mult_pct = if st.c.character.use_bo {
                let bo_lvl = st.c.character.bo_base_bonus
                    + st.all_sk_non_wep
                    + sunder_all_sk
                    + cur_all_sk
                    + rem_all_sk;
                32 + 3 * bo_lvl + st.gear.pct_life
            } else {
                st.gear.pct_life
            };
            let mult = 1.0 + f64::from(mult_pct) / 100.0;
            ((f64::from(bo_able_life.max(0)) * mult.max(0.0)) as i32)
                .saturating_add(vit_life)
                .saturating_add(st.gear.life_per_lvl)
                .saturating_add(2)
        }

        fn dfs_dps<'b, 'a>(
            st: &DpsStatic<'b, 'a>,
            mut_ctx: &mut DpsMut<'b, 'a>,
            mut g_idx: usize,
            rem_slots: i32,
            cur: StatTotals,
            cur_life: i32,
            cur_vit_life: i32,
        ) {
            let dps = st.dps;
            if g_idx < dps.groups.len() && rem_slots < dps.min_size[g_idx] {
                g_idx = dps.groups.len();
            }
            let sp = dps.suf_pos[g_idx];
            let rs_idx = (rem_slots.max(0) as usize).min(dps.nd_fhr_at.len() - 1);
            let ub_rem_at = |cur_g: usize, sp_v: i32, order: &[UbGroupEntry], slots: i32| {
                if cur_g >= dps.groups.len() || slots <= 0 || sp_v <= 0 {
                    0
                } else {
                    sp_v.min(eval_sorted_ub(order, cur_g, slots))
                }
            };
            let leaf = st.leaf;
            let rem_str_all = if leaf.str_bonus + cur.str_bonus < st.reqs.0
                && rem_slots > 0
                && sp.str_bonus > 0
            {
                sp.str_bonus
                    .min(eval_sorted_ub(&dps.order_str, g_idx, rem_slots))
            } else {
                0
            };
            let rem_dex_all = if leaf.dex_bonus + cur.dex_bonus < st.reqs.1 {
                ub_rem_at(g_idx, sp.dex_bonus, &dps.order_dex, rem_slots)
            } else {
                0
            };
            if st.c.character.is_respec() {
                let max_str = leaf.str_bonus + cur.str_bonus + rem_str_all + st.non_dps_str_ub;
                let max_dex = leaf.dex_bonus + cur.dex_bonus + rem_dex_all + st.non_dps_dex_ub;
                let min_inv_str = (st.reqs.0 - max_str).max(0);
                let min_inv_dex = (st.reqs.1 - max_dex).max(0);
                if min_inv_str + min_inv_dex > st.c.character.respec_stat_budget {
                    return;
                }
            } else if leaf.str_bonus + cur.str_bonus + rem_str_all + st.non_dps_str_ub < st.reqs.0
                || leaf.dex_bonus + cur.dex_bonus + rem_dex_all + st.non_dps_dex_ub < st.reqs.1
            {
                return;
            }
            let rem_fhr = if leaf.fhr + cur.fhr < st.c.min_fhr {
                ub_rem_at(g_idx, sp.fhr, &dps.order_fhr, rem_slots)
            } else {
                0
            };
            let rem_frw = if leaf.frw + cur.frw < st.c.min_frw {
                ub_rem_at(g_idx, sp.frw, &dps.order_frw, rem_slots)
            } else {
                0
            };
            let rem_mf = if leaf.mf + cur.mf < st.c.min_mf {
                ub_rem_at(g_idx, sp.mf, &dps.order_mf, rem_slots)
            } else {
                0
            };
            let mut s_req = min_slots_for_val(
                &dps.nd_fhr_at,
                st.c.min_fhr - (leaf.fhr + cur.fhr + rem_fhr),
            )
            .max(min_slots_for_val(
                &dps.nd_frw_at,
                st.c.min_frw - (leaf.frw + cur.frw + rem_frw),
            ))
            .max(min_slots_for_val(
                &dps.nd_mf_at,
                st.c.min_mf - (leaf.mf + cur.mf + rem_mf),
            ));
            if s_req > rem_slots {
                return;
            }
            let salv_ub = if st.c.skills.has_aura_ele_res() {
                let rem_all = ub_rem_at(g_idx, sp.all_skills, &dps.order_all_skills, rem_slots);
                let rem_cls = ub_rem_at(g_idx, sp.class_skills, &dps.order_class_skills, rem_slots);
                let rem_aura = ub_rem_at(g_idx, sp.aura_skills, &dps.order_aura_skills, rem_slots);
                let ub_aura_sk = leaf.all_skills
                    + leaf.class_skills
                    + leaf.aura_skill_bonus
                    + cur.all_skills
                    + cur.class_skills
                    + cur.aura_skills
                    + rem_all
                    + rem_cls
                    + rem_aura;
                st.c.skills.aura_ele_res(ub_aura_sk)
            } else {
                0
            };
            let leaf_res = [
                leaf.fr + salv_ub,
                leaf.lr + salv_ub,
                leaf.cr + salv_ub,
                leaf.pr,
            ];
            let min_res = [
                st.c.min_fr,
                st.c.min_lr,
                st.c.min_cr,
                st.c.effective_min_pr(),
            ];
            let mut rem_r_opt = [None; 4];
            let mut ub_res_base = 0i32;
            for r in 0..4 {
                let cap_r = st.base_caps[r];
                let counts_in_base = r < st.res_axes;
                let base_r = leaf_res[r] + cur.res[r];
                let cur_plus_nd = base_r + dps.nd_res_at[rs_idx][r];
                let need_r = if counts_in_base {
                    cap_r.max(min_res[r])
                } else {
                    min_res[r]
                };
                if cur_plus_nd >= need_r {
                    if counts_in_base {
                        ub_res_base += cur_plus_nd.min(cap_r);
                    }
                } else {
                    let rem_r = ub_rem_at(g_idx, sp.res[r], &dps.order_res[r], rem_slots);
                    rem_r_opt[r] = Some(rem_r);
                    let total_r = cur_plus_nd + rem_r;
                    if total_r < min_res[r] {
                        return;
                    }
                    if counts_in_base {
                        ub_res_base += total_r.min(cap_r);
                    }
                }
                if base_r < min_res[r] {
                    let rem_r = *rem_r_opt[r].get_or_insert_with(|| {
                        ub_rem_at(g_idx, sp.res[r], &dps.order_res[r], rem_slots)
                    });
                    s_req = s_req.max(min_slots_for_res_axis(
                        &dps.nd_res_at,
                        r,
                        min_res[r] - (base_r + rem_r),
                    ));
                    if s_req > rem_slots {
                        return;
                    }
                }
            }
            let mut unmet_axes = 0usize;
            let mut total_deficit = 0i32;
            for r in 0..4 {
                if r == 3 && st.c.ignore_pr {
                    continue;
                }
                let def = min_res[r] - (leaf_res[r] + cur.res[r]);
                if def > 0 {
                    unmet_axes += 1;
                    total_deficit += def;
                }
            }
            if unmet_axes >= 2 {
                let max_s = (rem_slots.max(0) as usize).min(dps.nd_res_total_at.len() - 1);
                let mut found_total = false;
                for s in (s_req.max(0) as usize)..=max_s {
                    let dps_g = eval_sorted_ub(&dps.order_res_total, g_idx, rem_slots - s as i32);
                    if dps.nd_res_total_at[s] + dps_g >= total_deficit {
                        s_req = s_req.max(s as i32);
                        found_total = true;
                        break;
                    }
                }
                if !found_total {
                    return;
                }
            }
            let mut s_req_res = s_req;
            if st.c.mode == SearchMode::LevelingRes {
                let target_res_base = mut_ctx
                    .best_score
                    .primary
                    .max(st.cutoff.map_or(i32::MIN, |cut| cut.0));
                if ub_res_base < target_res_base {
                    return;
                }
                let mut rem_r_full = [0i32; 4];
                for r in 0..st.res_axes {
                    let cap_r = st.base_caps[r];
                    if leaf_res[r] + cur.res[r] < cap_r {
                        rem_r_full[r] = *rem_r_opt[r].get_or_insert_with(|| {
                            ub_rem_at(g_idx, sp.res[r], &dps.order_res[r], rem_slots)
                        });
                    }
                }
                let mut found = false;
                let max_s = (rem_slots as usize).min(dps.nd_res_at.len() - 1);
                for (s, nd_res) in dps
                    .nd_res_at
                    .iter()
                    .enumerate()
                    .take(max_s + 1)
                    .skip(s_req as usize)
                {
                    let mut sum_r = 0i32;
                    for r in 0..st.res_axes {
                        let cap_r = st.base_caps[r];
                        sum_r += (leaf_res[r] + cur.res[r] + rem_r_full[r] + nd_res[r]).min(cap_r);
                    }
                    if sum_r >= target_res_base {
                        s_req_res = s as i32;
                        found = true;
                        break;
                    }
                }
                if !found {
                    return;
                }
            }
            let dps_rem_slots = rem_slots - s_req_res;
            if g_idx < dps.groups.len() && dps_rem_slots < dps.min_size[g_idx] {
                g_idx = dps.groups.len();
            }

            if g_idx == dps.groups.len() {
                let leaf_d = leaf_with_cur(leaf, cur, st.c.character.char_class)
                    .with_aura_ele_res(&st.c.skills);
                if leaf_d.fhr + dps.nd_fhr_at[rs_idx] < st.c.min_fhr
                    || leaf_d.frw + dps.nd_frw_at[rs_idx] < st.c.min_frw
                    || leaf_d.mf + dps.nd_mf_at[rs_idx] < st.c.min_mf
                    || leaf_d.fr + dps.nd_res_at[rs_idx][0] < st.c.min_fr
                    || leaf_d.lr + dps.nd_res_at[rs_idx][1] < st.c.min_lr
                    || leaf_d.cr + dps.nd_res_at[rs_idx][2] < st.c.min_cr
                    || leaf_d.pr + dps.nd_res_at[rs_idx][3] < st.c.effective_min_pr()
                {
                    return;
                }
                if st.caster_mode {
                    let cand_dps = st.c.offense.compute_caster_dps(leaf_d, st.c);
                    if st.c.min_dps > 0 && cand_dps < st.min_dps_ub_f {
                        return;
                    }
                    let charm_reqs = if st.c.character.is_respec() {
                        (0, 0)
                    } else {
                        st.reqs
                    };
                    let Some(mut cand_charms) = mut_ctx
                        .non_dps_solver
                        .solve_with_budget(leaf_d, charm_reqs, rem_slots, 0)
                    else {
                        return;
                    };
                    if let Some(sunder) = st.prepicked_sunder {
                        cand_charms.push(sunder);
                    }
                    for &idx in &mut_ctx.cur_indices {
                        cand_charms.push(st.pool[idx]);
                    }
                    let cand_sum = eval_build_summary_with_reqs(
                        st.gear,
                        st.all_sk_non_wep,
                        st.hw,
                        st.has_shield,
                        &cand_charms,
                        st.reqs,
                        st.c,
                    );
                    if !cand_sum.respec_feasible
                        || (!st.c.allow_mf && cand_sum.mf > 0)
                        || cand_sum.fhr < st.c.min_fhr
                        || cand_sum.frw < st.c.min_frw
                        || cand_sum.mf < st.c.min_mf
                        || cand_sum.fr < st.c.min_fr
                        || cand_sum.lr < st.c.min_lr
                        || cand_sum.cr < st.c.min_cr
                        || cand_sum.pr < st.c.effective_min_pr()
                        || cand_sum.block_pct < st.c.min_block
                        || (st.c.min_dps > 0 && cand_sum.dps < st.min_dps_f)
                        || cand_sum.life_bo < st.c.min_life
                    {
                        return;
                    }
                    let mut cand_score = score_eval_summary(&cand_sum, st.c);
                    cand_score.locality = mut_ctx.best_score.locality;
                    if cand_score > *mut_ctx.best_score {
                        *mut_ctx.best_charms = cand_charms;
                        *mut_ctx.best_sum = cand_sum;
                        *mut_ctx.best_score = cand_score;
                    }
                    return;
                }
                let (eff_str_delta, eff_dex_delta) = if st.c.character.is_respec() {
                    (
                        (leaf.str_bonus + cur.str_bonus + st.non_dps_str_ub).max(st.reqs.0)
                            - st.dps_leaf.str_bonus,
                        (leaf.dex_bonus + cur.dex_bonus + st.non_dps_dex_ub)
                            .max(st.reqs.1)
                            .max(st.respec_max_min_tdex)
                            - st.dps_leaf.dex_bonus,
                    )
                } else {
                    (cur.str_bonus, cur.dex_bonus)
                };
                let deltas = NonSkillDeltas {
                    str_bonus: eff_str_delta,
                    dex_bonus: eff_dex_delta,
                    ar: if st.base_fast.is_smite { 0 } else { cur.ar },
                    phys_2x: if st.base_fast.is_smite {
                        Half::ZERO
                    } else {
                        cur.flat_phys_2x
                    },
                    fire_2x: if st.base_fast.is_smite {
                        Half::ZERO
                    } else {
                        cur.flat_fire_2x
                    },
                    elem_2x: if st.base_fast.is_smite {
                        Half::ZERO
                    } else {
                        cur.flat_elem_2x
                    },
                    psn_2x: if st.base_fast.is_smite {
                        Half::ZERO
                    } else {
                        cur.psn_dps_2x
                    },
                };
                let fast = if st.c.offense == OffenseProfile::Jab {
                    let eff_leaf_d = if st.c.character.is_respec() {
                        Stats {
                            str_bonus: leaf_d.str_bonus.max(st.reqs.0),
                            dex_bonus: leaf_d.dex_bonus.max(st.reqs.1).max(st.respec_max_min_tdex),
                            ..leaf_d
                        }
                    } else {
                        leaf_d
                    };
                    st.c.offense.fast_leaf_dps(st.hw, eff_leaf_d, st.c)
                } else {
                    cached_fast_for_skills(
                        st,
                        &mut mut_ctx.skill_fast_cache,
                        [
                            cur.all_skills,
                            cur.class_skills,
                            cur.action_skills,
                            cur.aura_skills,
                        ],
                        deltas,
                    )
                };
                let max_pure_s = (dps_rem_slots.max(0) as usize).min(st.max_slots.max(0) as usize);
                let leaf_d_res = [leaf_d.fr, leaf_d.lr, leaf_d.cr, leaf_d.pr];
                let use_pure_str = dps.pure_str.max_gain > 0;
                let str_extra_for = |add_str: i32| -> i32 {
                    if st.c.character.is_respec() {
                        (leaf.str_bonus + cur.str_bonus + add_str + st.non_dps_str_ub)
                            .max(st.reqs.0)
                            - (leaf.str_bonus + cur.str_bonus + st.non_dps_str_ub).max(st.reqs.0)
                    } else {
                        add_str
                    }
                };
                let leaf_ub_dps = if use_pure_str {
                    let lim = max_pure_s.min(dps.pure_str.best_gain.len() - 1);
                    let extra_str = str_extra_for(dps.pure_str.best_gain[lim]);
                    if extra_str > 0 {
                        fast.with_non_skill_deltas(NonSkillDeltas {
                            str_bonus: extra_str,
                            ..Default::default()
                        })
                        .eval_eff_dps()
                    } else {
                        fast.eval_eff_dps()
                    }
                } else {
                    dps.pure_dps.max_dps_ub(&fast, max_pure_s)
                };
                if st.c.min_dps > 0 && leaf_ub_dps < st.min_dps_ub_f {
                    return;
                }
                if st.is_leveling {
                    let leaf_res_ub_0: i32 = (0..st.res_axes)
                        .map(|r| (leaf_d_res[r] + dps.nd_res_at[rs_idx][r]).min(st.base_caps[r]))
                        .sum();
                    let best_top2 = (mut_ctx.best_score.primary, mut_ctx.best_score.secondary);
                    let Some(req_bkt) = required_dps_bucket(
                        st.c.mode,
                        leaf_res_ub_0,
                        st.cbf_val,
                        st.cutoff,
                        best_top2,
                    ) else {
                        return;
                    };
                    let leaf_ub_score_dps = st.uber_ub.map_or(leaf_ub_dps, |b| {
                        let (ufr, ulr, ucr) = uber_ele_res_ub(
                            (leaf_d_res[0], leaf_d_res[1], leaf_d_res[2]),
                            (
                                dps.nd_res_at[rs_idx][0],
                                dps.nd_res_at[rs_idx][1],
                                dps.nd_res_at[rs_idx][2],
                            ),
                            dps.nd_ele_res_total_at[rs_idx],
                            b.caps,
                            st.c,
                        );
                        let leaf_life_ub = if st.c.character.is_respec() {
                            b.life_bo
                        } else {
                            max_life_bo_ub(
                                st,
                                dps.groups.len(),
                                rem_slots,
                                cur_life,
                                cur_vit_life,
                                0,
                                cur.all_skills,
                            )
                        };
                        let leaf_fhr_frames =
                            st.c.character
                                .char_class
                                .fhr_bp_and_frames(leaf_d.fhr + dps.nd_fhr_at[rs_idx])
                                .1;
                        b.bound_dps_with(
                            leaf_ub_dps,
                            leaf_life_ub,
                            ufr,
                            ulr,
                            ucr,
                            leaf_fhr_frames,
                            st.c,
                        )
                    });
                    if req_bkt > 0 && leaf_ub_score_dps < f64::from(req_bkt) {
                        return;
                    }
                    let leaf_ub_bucket = OffenseProfile::dps_score(leaf_ub_score_dps);
                    let leaf_top3 = match st.c.mode {
                        SearchMode::Leveling => (leaf_ub_bucket, leaf_res_ub_0, st.cbf_val),
                        SearchMode::LevelingRes => (leaf_res_ub_0, leaf_ub_bucket, st.cbf_val),
                        _ => return,
                    };
                    if st.cutoff.is_some_and(|cut| leaf_top3 < cut)
                        || (leaf_top3.0, leaf_top3.1) < best_top2
                    {
                        return;
                    }
                }
                if !use_pure_str {
                    dps.pure_dps.solve_for_leaf_into(
                        &fast,
                        max_pure_s,
                        &mut mut_ctx.cth_cache,
                        &mut mut_ctx.pure_buf,
                    );
                }
                let min_pure_s = if use_pure_str && !st.c.character.is_respec() {
                    let need_str = st.reqs.0 - (leaf.str_bonus + cur.str_bonus + st.non_dps_str_ub);
                    let Some(ms) = dps.pure_str.min_slots_for(need_str) else {
                        return;
                    };
                    ms
                } else {
                    0
                };
                let mut prev_tested_bucket: Option<i32> = None;
                for pure_s in min_pure_s..=max_pure_s {
                    let cand_dps = if use_pure_str {
                        let lim = pure_s.min(dps.pure_str.best_gain.len() - 1);
                        if pure_s > min_pure_s
                            && (pure_s >= dps.pure_str.best_gain.len()
                                || dps.pure_str.best_gain[lim] <= dps.pure_str.best_gain[lim - 1])
                        {
                            continue;
                        }
                        let extra_str = str_extra_for(dps.pure_str.best_gain[lim]);
                        if extra_str > 0 {
                            fast.with_non_skill_deltas(NonSkillDeltas {
                                str_bonus: extra_str,
                                ..Default::default()
                            })
                            .eval_eff_dps()
                        } else {
                            fast.eval_eff_dps()
                        }
                    } else {
                        if pure_s > 0
                            && mut_ctx.pure_buf[pure_s].0 <= mut_ctx.pure_buf[pure_s - 1].0
                        {
                            continue;
                        }
                        mut_ctx.pure_buf[pure_s].0
                    };
                    let rem_nd = rem_slots - pure_s as i32;
                    let nd_idx = (rem_nd.max(0) as usize).min(dps.nd_fhr_at.len() - 1);
                    if leaf_d.fhr + dps.nd_fhr_at[nd_idx] < st.c.min_fhr
                        || leaf_d.frw + dps.nd_frw_at[nd_idx] < st.c.min_frw
                        || leaf_d.mf + dps.nd_mf_at[nd_idx] < st.c.min_mf
                        || leaf_d.fr + dps.nd_res_at[nd_idx][0] < st.c.min_fr
                        || leaf_d.lr + dps.nd_res_at[nd_idx][1] < st.c.min_lr
                        || leaf_d.cr + dps.nd_res_at[nd_idx][2] < st.c.min_cr
                        || leaf_d.pr + dps.nd_res_at[nd_idx][3] < st.c.effective_min_pr()
                    {
                        continue;
                    }
                    if st.c.min_dps > 0 && cand_dps < st.min_dps_ub_f {
                        continue;
                    }
                    if st.is_mf_speed {
                        let max_mf = leaf_d.mf + dps.nd_mf_at[nd_idx];
                        let max_frw = leaf_d.frw + dps.nd_frw_at[nd_idx];
                        let ub_score = mf_speed_score_ub(
                            max_mf,
                            cand_dps,
                            leaf_d.fcr,
                            max_frw,
                            leaf_d.gear_flags,
                            st.c,
                        );
                        if ub_score < mut_ctx.best_score.primary
                            || st.cutoff.is_some_and(|cut| ub_score < cut.0)
                        {
                            continue;
                        }
                    }
                    if st.is_leveling {
                        let cand_res_ub: i32 = (0..st.res_axes)
                            .map(|r| {
                                (leaf_d_res[r] + dps.nd_res_at[nd_idx][r]).min(st.base_caps[r])
                            })
                            .sum();
                        let best_top2 = (mut_ctx.best_score.primary, mut_ctx.best_score.secondary);
                        let Some(req_bkt) = required_dps_bucket(
                            st.c.mode,
                            cand_res_ub,
                            st.cbf_val,
                            st.cutoff,
                            best_top2,
                        ) else {
                            continue;
                        };
                        let cand_score_dps = st.uber_ub.map_or(cand_dps, |b| {
                            let (ufr, ulr, ucr) = uber_ele_res_ub(
                                (leaf_d_res[0], leaf_d_res[1], leaf_d_res[2]),
                                (
                                    dps.nd_res_at[nd_idx][0],
                                    dps.nd_res_at[nd_idx][1],
                                    dps.nd_res_at[nd_idx][2],
                                ),
                                dps.nd_ele_res_total_at[nd_idx],
                                b.caps,
                                st.c,
                            );
                            let leaf_life_ub = if st.c.character.is_respec() {
                                b.life_bo
                            } else {
                                max_life_bo_ub(
                                    st,
                                    dps.groups.len(),
                                    rem_nd,
                                    cur_life,
                                    cur_vit_life,
                                    0,
                                    cur.all_skills,
                                )
                            };
                            let leaf_fhr_frames =
                                st.c.character
                                    .char_class
                                    .fhr_bp_and_frames(leaf_d.fhr + dps.nd_fhr_at[nd_idx])
                                    .1;
                            b.bound_dps_with(
                                cand_dps,
                                leaf_life_ub,
                                ufr,
                                ulr,
                                ucr,
                                leaf_fhr_frames,
                                st.c,
                            )
                        });
                        if req_bkt > 0 && cand_score_dps < f64::from(req_bkt) {
                            continue;
                        }
                        let cand_bucket = OffenseProfile::dps_score(cand_score_dps);
                        if !st.is_uber_death_cost && prev_tested_bucket == Some(cand_bucket) {
                            continue;
                        }
                        let cand_top3 = match st.c.mode {
                            SearchMode::Leveling => (cand_bucket, cand_res_ub, st.cbf_val),
                            SearchMode::LevelingRes => (cand_res_ub, cand_bucket, st.cbf_val),
                            _ => continue,
                        };
                        if st.cutoff.is_some_and(|cut| cand_top3 < cut)
                            || (cand_top3.0, cand_top3.1) < best_top2
                        {
                            continue;
                        }
                        if st.c.mode == SearchMode::Leveling
                            && st.base_fast.is_smite
                            && !st.c.character.is_respec()
                            && cand_top3
                                == (
                                    mut_ctx.best_score.primary,
                                    mut_ctx.best_score.secondary,
                                    mut_ctx.best_score.tertiary,
                                )
                        {
                            let max_life = max_life_bo_ub(
                                st,
                                dps.groups.len(),
                                rem_nd,
                                cur_life,
                                cur_vit_life,
                                0,
                                cur.all_skills,
                            );
                            if max_life < mut_ctx.best_score.tiebreakers[0] {
                                continue;
                            }
                        }
                        prev_tested_bucket = Some(cand_bucket);
                    }
                    if !mut_ctx.non_dps_solver.solve_with_budget_into(
                        leaf_d,
                        (0, 0),
                        rem_nd,
                        0,
                        &mut mut_ctx.cand_charms,
                    ) {
                        continue;
                    }
                    if let Some(sunder) = st.prepicked_sunder {
                        mut_ctx.cand_charms.push(sunder);
                    }
                    for &idx in &mut_ctx.cur_indices {
                        mut_ctx.cand_charms.push(st.pool[idx]);
                    }
                    if use_pure_str {
                        let lim = pure_s.min(dps.pure_str.best_picks.len() - 1);
                        for &idx in &dps.pure_str.best_picks[lim] {
                            mut_ctx.cand_charms.push(st.pool[idx]);
                        }
                    } else {
                        let mut mask = mut_ctx.pure_buf[pure_s].1;
                        while mask != 0 {
                            let b = mask.trailing_zeros() as usize;
                            mut_ctx
                                .cand_charms
                                .push(st.pool[dps.pure_dps.item_indices[b]]);
                            mask &= mask - 1;
                        }
                    }
                    let cand_sum = eval_build_summary_with_reqs(
                        st.gear,
                        st.all_sk_non_wep,
                        st.hw,
                        st.has_shield,
                        &mut_ctx.cand_charms,
                        st.reqs,
                        st.c,
                    );
                    if !cand_sum.respec_feasible
                        || (!st.c.allow_mf && cand_sum.mf > 0)
                        || cand_sum.fhr < st.c.min_fhr
                        || cand_sum.frw < st.c.min_frw
                        || cand_sum.mf < st.c.min_mf
                        || cand_sum.fr < st.c.min_fr
                        || cand_sum.lr < st.c.min_lr
                        || cand_sum.cr < st.c.min_cr
                        || cand_sum.pr < st.c.effective_min_pr()
                        || cand_sum.block_pct < st.c.min_block
                        || (st.c.min_dps > 0 && cand_sum.dps < st.min_dps_f)
                        || cand_sum.life_bo < st.c.min_life
                    {
                        continue;
                    }
                    let mut cand_score = score_eval_summary(&cand_sum, st.c);
                    cand_score.locality = mut_ctx.best_score.locality;
                    if cand_score > *mut_ctx.best_score {
                        mut_ctx.best_charms.clone_from(&mut_ctx.cand_charms);
                        *mut_ctx.best_sum = cand_sum;
                        *mut_ctx.best_score = cand_score;
                    }
                    if !st.is_leveling && !st.is_mf_speed && st.c.mode != SearchMode::MaxLife {
                        break;
                    }
                }
                return;
            }

            let sp = dps.suf_pos[g_idx];
            // Note: negative res from remaining dps_groups stays <= 0.

            let rem_str = ub_rem_at(g_idx, sp.str_bonus, &dps.order_str, dps_rem_slots);
            let rem_dex = ub_rem_at(g_idx, sp.dex_bonus, &dps.order_dex, dps_rem_slots);
            let rem_ar = eval_sorted_ub(&dps.order_ar, g_idx, dps_rem_slots);
            let rem_all_sk = ub_rem_at(g_idx, sp.all_skills, &dps.order_all_skills, dps_rem_slots);
            let rem_cls_sk = ub_rem_at(
                g_idx,
                sp.class_skills,
                &dps.order_class_skills,
                dps_rem_slots,
            );
            let rem_act_sk = ub_rem_at(
                g_idx,
                sp.action_skills,
                &dps.order_action_skills,
                dps_rem_slots,
            );
            let rem_aura_sk =
                ub_rem_at(g_idx, sp.aura_skills, &dps.order_aura_skills, dps_rem_slots);
            let rem_phys = Half::from_raw(eval_sorted_ub(&dps.order_phys, g_idx, dps_rem_slots));
            let rem_fire = Half::from_raw(eval_sorted_ub(&dps.order_fire, g_idx, dps_rem_slots));
            let rem_elem = Half::from_raw(eval_sorted_ub(&dps.order_elem, g_idx, dps_rem_slots));
            let rem_psn = Half::from_raw(eval_sorted_ub(&dps.order_psn, g_idx, dps_rem_slots));
            let ub_dps = if st.caster_mode {
                let ub_dps_stats = StatTotals {
                    all_skills: cur.all_skills + rem_all_sk,
                    class_skills: cur.class_skills + rem_cls_sk,
                    action_skills: cur.action_skills + rem_act_sk,
                    aura_skills: cur.aura_skills + rem_aura_sk,
                    ..Default::default()
                }
                .add_to_stats(leaf);
                st.c.offense.compute_caster_dps(ub_dps_stats, st.c)
            } else {
                let (eff_str_delta, eff_dex_delta) = if st.c.character.is_respec() {
                    (
                        (leaf.str_bonus + cur.str_bonus + rem_str + st.non_dps_str_ub)
                            .max(st.reqs.0)
                            - st.dps_leaf.str_bonus,
                        (leaf.dex_bonus + cur.dex_bonus + rem_dex + st.non_dps_dex_ub)
                            .max(st.reqs.1)
                            .max(st.respec_max_min_tdex)
                            - st.dps_leaf.dex_bonus,
                    )
                } else {
                    (cur.str_bonus + rem_str, cur.dex_bonus + rem_dex)
                };
                let deltas = NonSkillDeltas {
                    str_bonus: eff_str_delta,
                    dex_bonus: eff_dex_delta,
                    ar: if st.base_fast.is_smite {
                        0
                    } else {
                        cur.ar + rem_ar
                    },
                    phys_2x: if st.base_fast.is_smite {
                        Half::ZERO
                    } else {
                        cur.flat_phys_2x + rem_phys
                    },
                    fire_2x: if st.base_fast.is_smite {
                        Half::ZERO
                    } else {
                        cur.flat_fire_2x + rem_fire
                    },
                    elem_2x: if st.base_fast.is_smite {
                        Half::ZERO
                    } else {
                        cur.flat_elem_2x + rem_elem
                    },
                    psn_2x: if st.base_fast.is_smite {
                        Half::ZERO
                    } else {
                        cur.psn_dps_2x + rem_psn
                    },
                };
                cached_fast_for_skills(
                    st,
                    &mut mut_ctx.skill_fast_cache,
                    [
                        cur.all_skills + rem_all_sk,
                        cur.class_skills + rem_cls_sk,
                        cur.action_skills + rem_act_sk,
                        cur.aura_skills + rem_aura_sk,
                    ],
                    deltas,
                )
                .eval_eff_dps()
            };
            if st.c.min_dps > 0 && ub_dps < st.min_dps_ub_f {
                return;
            }
            if st.c.mode == SearchMode::MaxLife && !st.c.character.is_respec() {
                let node_life_ub = max_life_bo_ub(
                    st,
                    g_idx,
                    rem_slots,
                    cur_life,
                    cur_vit_life,
                    rem_all_sk,
                    cur.all_skills,
                );
                if node_life_ub < mut_ctx.best_score.primary
                    || st.cutoff.is_some_and(|cut| node_life_ub < cut.0)
                {
                    return;
                }
            }
            if st.is_mf_speed {
                let rs = rem_slots.max(0);
                let max_s = (rs as usize).min(dps.nd_mf_at.len() - 1);
                let mut best_ub = 0i32;
                let mut prev_mf = -1;
                let mut prev_frw = -1;
                for s in 0..=max_s {
                    let dps_rem = rs - s as i32;
                    let add_mf = dps.nd_mf_at[s] + eval_sorted_ub(&dps.order_mf, g_idx, dps_rem);
                    let add_frw = dps.nd_frw_at[s] + eval_sorted_ub(&dps.order_frw, g_idx, dps_rem);
                    if add_mf <= prev_mf && add_frw <= prev_frw {
                        continue;
                    }
                    prev_mf = add_mf;
                    prev_frw = add_frw;
                    let ub_s = mf_speed_score_ub(
                        leaf.mf + cur.mf + add_mf,
                        ub_dps,
                        leaf.fcr,
                        leaf.frw + cur.frw + add_frw,
                        leaf.gear_flags,
                        st.c,
                    );
                    best_ub = best_ub.max(ub_s);
                }
                if best_ub < mut_ctx.best_score.primary
                    || st.cutoff.is_some_and(|cut| best_ub < cut.0)
                {
                    return;
                }
            }
            if st.is_leveling {
                let best_top2 = (mut_ctx.best_score.primary, mut_ctx.best_score.secondary);
                let Some(req_bkt) =
                    required_dps_bucket(st.c.mode, ub_res_base, st.cbf_val, st.cutoff, best_top2)
                else {
                    return;
                };
                let ub_score_dps = st.uber_ub.map_or(ub_dps, |b| {
                    let rem_r_ele: [i32; 3] = std::array::from_fn(|r| {
                        *rem_r_opt[r].get_or_insert_with(|| {
                            ub_rem_at(g_idx, sp.res[r], &dps.order_res[r], dps_rem_slots)
                        })
                    });
                    let s_lo = (s_req_res.max(0) as usize).min(rs_idx);
                    let mut add_ele_total = 0i32;
                    for s in s_lo..=rs_idx {
                        let dps_g =
                            eval_sorted_ub(&dps.order_ele_res_total, g_idx, rem_slots - s as i32);
                        add_ele_total = add_ele_total.max(dps.nd_ele_res_total_at[s] + dps_g);
                    }
                    let (ufr, ulr, ucr) = uber_ele_res_ub(
                        (
                            leaf_res[0] + cur.res[0],
                            leaf_res[1] + cur.res[1],
                            leaf_res[2] + cur.res[2],
                        ),
                        (
                            dps.nd_res_at[rs_idx][0] + rem_r_ele[0],
                            dps.nd_res_at[rs_idx][1] + rem_r_ele[1],
                            dps.nd_res_at[rs_idx][2] + rem_r_ele[2],
                        ),
                        add_ele_total,
                        b.caps,
                        st.c,
                    );
                    let node_life_ub = if st.c.character.is_respec() {
                        b.life_bo
                    } else {
                        max_life_bo_ub(
                            st,
                            g_idx,
                            rem_slots,
                            cur_life,
                            cur_vit_life,
                            rem_all_sk,
                            cur.all_skills,
                        )
                    };
                    let rem_fhr_node = ub_rem_at(g_idx, sp.fhr, &dps.order_fhr, dps_rem_slots);
                    let node_fhr_frames =
                        st.c.character
                            .char_class
                            .fhr_bp_and_frames(
                                leaf.fhr + cur.fhr + dps.nd_fhr_at[rs_idx] + rem_fhr_node,
                            )
                            .1;
                    b.bound_dps_with(ub_dps, node_life_ub, ufr, ulr, ucr, node_fhr_frames, st.c)
                });
                if req_bkt > 0 && ub_score_dps < f64::from(req_bkt) {
                    return;
                }
                let ub_bucket = OffenseProfile::dps_score(ub_score_dps);
                let ub_top3 = match st.c.mode {
                    SearchMode::Leveling => (ub_bucket, ub_res_base, st.cbf_val),
                    SearchMode::LevelingRes => (ub_res_base, ub_bucket, st.cbf_val),
                    _ => return,
                };
                if st.cutoff.is_some_and(|cut| ub_top3 < cut) || (ub_top3.0, ub_top3.1) < best_top2
                {
                    return;
                }
                if st.c.mode == SearchMode::Leveling
                    && st.base_fast.is_smite
                    && !st.c.character.is_respec()
                    && ub_top3
                        == (
                            mut_ctx.best_score.primary,
                            mut_ctx.best_score.secondary,
                            mut_ctx.best_score.tertiary,
                        )
                {
                    let max_life = max_life_bo_ub(
                        st,
                        g_idx,
                        rem_slots,
                        cur_life,
                        cur_vit_life,
                        rem_all_sk,
                        cur.all_skills,
                    );
                    if max_life < mut_ctx.best_score.tiebreakers[0] {
                        return;
                    }
                }
            }

            let class = st.c.character.char_class;
            match &dps.groups[g_idx] {
                CharmGroup::Unique { options, .. } => {
                    for &opt_idx in options {
                        let ch = st.pool[opt_idx];
                        if ch.size > dps_rem_slots {
                            continue;
                        }
                        mut_ctx.cur_indices.push(opt_idx);
                        dfs_dps(
                            st,
                            mut_ctx,
                            g_idx + 1,
                            rem_slots - ch.size,
                            cur.add_scaled(StatTotals::from_charm(ch), 1),
                            cur_life + ch.life,
                            cur_vit_life + class.life_per_vit(ch.vit),
                        );
                        mut_ctx.cur_indices.pop();
                    }
                    dfs_dps(
                        st,
                        mut_ctx,
                        g_idx + 1,
                        rem_slots,
                        cur,
                        cur_life,
                        cur_vit_life,
                    );
                }
                CharmGroup::Multi {
                    members,
                    size,
                    stats,
                } => {
                    let size = *size;
                    let stats = *stats;
                    let ch_skills_zero = stats.all_skills == 0
                        && stats.class_skills == 0
                        && stats.action_skills == 0
                        && stats.aura_skills == 0;
                    let is_smite = st.base_fast.is_smite;
                    let ch_dps_dead = ch_skills_zero
                        && (is_smite
                            || (stats.ar == 0
                                && stats.flat_phys_2x.is_zero()
                                && stats.flat_fire_2x.is_zero()
                                && stats.flat_elem_2x.is_zero()
                                && stats.psn_dps_2x.is_zero()));
                    let str_ok = stats.str_bonus <= 0
                        || (st.base_fast.str_pct == 0
                            && leaf.str_bonus + cur.str_bonus >= st.reqs.0);
                    let dex_ok = stats.dex_bonus <= 0
                        || (is_smite
                            && !st.c.character.is_respec()
                            && st.c.mode != SearchMode::Survival
                            && (!st.is_uber_death_cost || st.c.min_block >= 75)
                            && leaf.dex_bonus + cur.dex_bonus >= st.req_dex_total);
                    let skip_multi = ch_dps_dead && !dps.group_has_util[g_idx] && str_ok && dex_ok;
                    if !skip_multi {
                        let max_k = ((dps_rem_slots / size).min(members.len() as i32)).max(0);
                        for k in (1..=max_k).rev() {
                            let ku = k as usize;
                            let mut add_life = 0i32;
                            let mut add_vit_life = 0i32;
                            for &idx in &members[..ku] {
                                let ch = st.pool[idx];
                                add_life += ch.life;
                                add_vit_life += class.life_per_vit(ch.vit);
                            }
                            mut_ctx.cur_indices.extend_from_slice(&members[..ku]);
                            dfs_dps(
                                st,
                                mut_ctx,
                                g_idx + 1,
                                rem_slots - k * size,
                                cur.add_scaled(stats, k),
                                cur_life + add_life,
                                cur_vit_life + add_vit_life,
                            );
                            let new_len = mut_ctx.cur_indices.len() - ku;
                            mut_ctx.cur_indices.truncate(new_len);
                        }
                    }
                    dfs_dps(
                        st,
                        mut_ctx,
                        g_idx + 1,
                        rem_slots,
                        cur,
                        cur_life,
                        cur_vit_life,
                    );
                }
            }
        }

        let mut mut_ctx = DpsMut {
            non_dps_solver,
            cur_indices: Vec::new(),
            cand_charms: Vec::with_capacity((self.max_slots.max(0) as usize) + 8),
            pure_buf: Vec::with_capacity((self.max_slots.max(0) as usize) + 1),
            cth_cache: Vec::new(),
            skill_fast_cache: Vec::new(),
            best_charms,
            best_sum,
            best_score,
        };
        if self.sunder_opts.is_empty() {
            let st = DpsStatic {
                pool: &self.pool,
                c: self.c,
                is_leveling,
                is_uber_death_cost,
                uber_ub,
                is_mf_speed,
                caster_mode,
                min_dps_f,
                min_dps_ub_f,
                prepicked_sunder: None,
                non_dps_str_ub,
                non_dps_dex_ub,
                max_slots: self.max_slots,
                gear,
                all_sk_non_wep,
                hw,
                has_shield,
                leaf,
                dps_leaf,
                respec_max_min_tdex,
                req_dex_total,
                reqs,
                cutoff,
                cbf_val,
                dps,
                base_caps,
                res_axes,
                base_fast,
            };
            dfs_dps(
                &st,
                &mut mut_ctx,
                0,
                self.max_slots.max(0),
                StatTotals::default(),
                0,
                0,
            );
        } else {
            for &sunder in self.sunder_opts.iter() {
                let rem = self.raw_max_slots - sunder.size;
                if rem < 0 {
                    continue;
                }
                mut_ctx.skill_fast_cache.clear();
                let sunder_stats = sunder.to_stats();
                let sunder_leaf = leaf.add(sunder_stats);
                let sunder_dps_leaf = dps_leaf.add(sunder_stats);
                let sunder_base_fast = if caster_mode {
                    FastLeafDps::default()
                } else {
                    offense.fast_leaf_dps(hw, sunder_dps_leaf, self.c)
                };
                let st = DpsStatic {
                    pool: &self.pool,
                    c: self.c,
                    is_leveling,
                    is_uber_death_cost,
                    uber_ub,
                    is_mf_speed,
                    caster_mode,
                    min_dps_f,
                    min_dps_ub_f,
                    prepicked_sunder: Some(sunder),
                    non_dps_str_ub,
                    non_dps_dex_ub,
                    max_slots: rem,
                    gear,
                    all_sk_non_wep,
                    hw,
                    has_shield,
                    leaf: sunder_leaf,
                    dps_leaf: sunder_dps_leaf,
                    respec_max_min_tdex,
                    req_dex_total,
                    reqs,
                    cutoff,
                    cbf_val,
                    dps,
                    base_caps,
                    res_axes,
                    base_fast: sunder_base_fast,
                };
                dfs_dps(
                    &st,
                    &mut mut_ctx,
                    0,
                    rem,
                    StatTotals::default(),
                    sunder.life,
                    self.c.character.char_class.life_per_vit(sunder.vit),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uber_ub_bound_dps_with_does_not_underbound_alternate_res_axis() {
        let mut c = BuildConstraints::default();
        c.target.target_hp = 655_000;
        c.target.target_ar = 9_704;
        c.target.target_lvl = 110;
        c.character.char_level = 89;
        c.character.enemy_def_pct = -90;
        c.no_life_tap_override = true;

        // Global LP optimum for leaf=(50,0,0), add_ub=(40,40,40), total_ub=40 allocates +40 to LR -> (50, 40, 0).
        let caps = (90, 90, 90);
        let (g_fr, g_lr, g_cr) = uber_ele_res_ub((50, 0, 0), (40, 40, 40), 40, caps, &c);
        assert_eq!((g_fr, g_lr, g_cr), (50, 40, 0));

        let ub = UberUbBounds {
            ctc_lifetap_pct: 0,
            life_bo: 2000,
            pdr_pct: 15,
            defense: 8_000,
            block_pct: 75,
            fr: g_fr,
            lr: g_lr,
            cr: g_cr,
            light_abs: (0, 0),
            fhr_frames: 5,
            caps,
            phys_dps: 18_000.0,
            land_rate: 4.16,
        };

        // A branch that took a +40 FR charm has exact res (90, 0, 0) with 0 remaining budget.
        let (b_fr, b_lr, b_cr) = uber_ele_res_ub((90, 0, 0), (0, 0, 0), 0, caps, &c);
        assert_eq!((b_fr, b_lr, b_cr), (90, 0, 0));

        let actual = uber_effective_dps(
            30_000.0,
            18_000.0,
            4.16,
            0,
            2000,
            15,
            8_000,
            75,
            90,
            0,
            0,
            (0, 0),
            5,
            &c,
        );
        let bounded = ub.bound_dps_with(30_000.0, 2000, b_fr, b_lr, b_cr, 5, &c);
        assert!(
            bounded + 1e-9 >= actual,
            "bound_dps_with under-bounded valid branch: bounded={bounded} < actual={actual}"
        );
    }
}
