use std::collections::BTreeMap;

use super::dp::{
    CharmGroup, FastHashMap, StatTotals, UbGroupEntry, eval_sorted_ub, sorted_ub_entries,
};
use super::dps::{DpsBest, DpsLeafInput};
use super::solver::CharmSolver;
use crate::eval::{
    compute_holy_shield, enemy_hit_prob, eval_build_summary_with_reqs, min_dex_for_block, res_caps,
};
use crate::objective::{
    lk_defense_and_block_ub, lk_ehp_and_stun_raw, lk_ehp_score_from_raw, lk_post_mitigation_dmg,
    lk_stun_score_from_frames, score_eval_summary,
};
use crate::stats::Stats;
use crate::types::{BuildConstraints, CharClass, CharmSpec, HARD_MAX_PDR_PCT};

/// Precomputed charm pool for Lower Kurast (`SearchMode::Lk`) exact branch-and-bound.
pub(super) struct LkIndex {
    /// Active non-negative charm indices filtered from `pool` (excluding `!allow_mf && mf > 0`).
    active_indices: Vec<usize>,
    /// Precomputed upper-bound charm summary for fast gear-level B&B pruning in `search.rs`.
    ub_groups: Vec<GroupUbInfo>,
    ub_max_all_sk: i32,
    ub_max_cls_sk: i32,
    ub_max_act_sk: i32,
    ub_max_dex: i32,
    ub_max_fhr: i32,
    ub_max_life_add: i32,
    ub_max_vit_add: i32,
}

pub(super) fn build_lk_index(pool: &[&CharmSpec], c: &BuildConstraints) -> LkIndex {
    let class = c.character.char_class;
    let active_pr = !c.ignore_pr;
    let need_action_sk = class == CharClass::Paladin && c.skills.holy_shield_base_lvl() > 0;
    let need_aura_sk = c.skills.has_aura_ele_res();
    let max_slots = c.max_charm_slots.max(0);
    let active_indices: Vec<usize> = pool
        .iter()
        .enumerate()
        .filter_map(|(idx, &ch)| {
            if (!c.allow_mf && ch.mf > 0) || ch.size <= 0 {
                return None;
            }
            let useful = ch.life > 0
                || ch.vit > 0
                || ch.all_skills > 0
                || ch.skills > 0
                || (need_action_sk && ch.action_skills > 0)
                || (need_aura_sk && ch.aura_skills > 0)
                || ch.fhr > 0
                || ch.str_bonus > 0
                || ch.dex_bonus > 0
                || ch.fr > 0
                || ch.lr > 0
                || ch.cr > 0
                || (active_pr && ch.pr > 0)
                || ch.frw > 0
                || (c.min_mf > 0 && ch.mf > 0)
                || ch.mana > 0
                || ch.ene > 0;
            useful.then_some(idx)
        })
        .collect();

    // Build compact grouped summary over charms that can improve EHP/stun for gear-level B&B.
    let mut unique_map: BTreeMap<i32, GroupUbInfo> = BTreeMap::new();
    let mut multi_map: BTreeMap<[i32; 8], GroupUbInfo> = BTreeMap::new();
    for &idx in &active_indices {
        let ch = pool[idx];
        let cls = if need_action_sk || class == CharClass::Sorceress {
            ch.skills.max(0)
        } else {
            0
        };
        let act = if need_action_sk {
            ch.action_skills.max(0)
        } else {
            0
        };
        let info = GroupUbInfo {
            max_life: ch.life.max(0),
            max_vit: ch.vit.max(0),
            max_all_sk: ch.all_skills.max(0),
            max_cls_sk: cls,
            max_act_sk: act,
            max_str: 0,
            max_dex: ch.dex_bonus.max(0),
            size: ch.size.max(1),
            count: 1,
            has_ehp_or_stun: true,
        };
        if info.max_life == 0
            && info.max_vit == 0
            && info.max_all_sk == 0
            && info.max_cls_sk == 0
            && info.max_act_sk == 0
            && info.max_dex == 0
        {
            continue;
        }
        if let Some(uid) = ch.unique_id {
            unique_map
                .entry(uid)
                .and_modify(|e| {
                    e.max_life = e.max_life.max(info.max_life);
                    e.max_vit = e.max_vit.max(info.max_vit);
                    e.max_all_sk = e.max_all_sk.max(info.max_all_sk);
                    e.max_cls_sk = e.max_cls_sk.max(info.max_cls_sk);
                    e.max_act_sk = e.max_act_sk.max(info.max_act_sk);
                    e.max_dex = e.max_dex.max(info.max_dex);
                    e.size = e.size.min(info.size);
                })
                .or_insert(info);
        } else {
            let key = [
                info.size,
                info.max_life,
                info.max_vit,
                info.max_all_sk,
                info.max_cls_sk,
                info.max_act_sk,
                info.max_dex,
                0,
            ];
            multi_map
                .entry(key)
                .and_modify(|e| e.count += 1)
                .or_insert(info);
        }
    }
    let mut ub_groups: Vec<GroupUbInfo> = unique_map.into_values().collect();
    ub_groups.extend(multi_map.into_values());

    let slot_ub = |extract: fn(&GroupUbInfo) -> i32| -> i32 {
        let mut items: Vec<(f64, i32, i32)> = ub_groups
            .iter()
            .filter_map(|g| {
                let v = extract(g);
                (v > 0 && g.size <= max_slots).then_some((
                    f64::from(v) / f64::from(g.size),
                    g.size,
                    g.count,
                ))
            })
            .collect();
        items.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        let mut rem = max_slots;
        let mut tot = 0.0;
        for (ratio, sz, cnt) in items {
            if rem <= 0 {
                break;
            }
            let take = (rem / sz).min(cnt);
            if take > 0 {
                tot += ratio * f64::from(take * sz);
                rem -= take * sz;
            }
            if take < cnt && rem > 0 {
                tot += ratio * f64::from(rem);
                rem = 0;
            }
        }
        tot.ceil() as i32
    };
    let ub_max_all_sk = slot_ub(|g| g.max_all_sk);
    let ub_max_cls_sk = slot_ub(|g| g.max_cls_sk);
    let ub_max_act_sk = slot_ub(|g| g.max_act_sk);
    let ub_max_dex = slot_ub(|g| g.max_dex);
    let ub_max_life_add = slot_ub(|g| g.max_life);
    let ub_max_vit_add = slot_ub(|g| g.max_vit);
    let active_pool: Vec<&CharmSpec> = active_indices.iter().map(|&i| pool[i]).collect();
    let ub_max_fhr = super::greedy::charm_stat_ub(&active_pool, max_slots, |ch| ch.fhr);

    LkIndex {
        active_indices,
        ub_groups,
        ub_max_all_sk,
        ub_max_cls_sk,
        ub_max_act_sk,
        ub_max_dex,
        ub_max_fhr,
        ub_max_life_add,
        ub_max_vit_add,
    }
}

/// Per-group max stats used for the joint fractional-knapsack EHP upper bound.
#[derive(Clone, Copy)]
struct GroupUbInfo {
    max_life: i32,
    max_vit: i32,
    max_all_sk: i32,
    max_cls_sk: i32,
    max_act_sk: i32,
    max_str: i32,
    max_dex: i32,
    size: i32,
    count: i32,
    has_ehp_or_stun: bool,
}

#[derive(Clone, Copy, Default)]
struct LkAcc {
    life: i32,
    vit: i32,
    all_skills: i32,
    class_skills: i32,
    action_skills: i32,
    aura_skills: i32,
    str_bonus: i32,
    dex_bonus: i32,
    fhr: i32,
    frw: i32,
    mf: i32,
    res: [i32; 4],
}

impl LkAcc {
    #[inline]
    fn add_charm(self, ch: &CharmSpec, k: i32, mask: LeafMask) -> Self {
        Self {
            life: self.life + ch.life * k,
            vit: self.vit + ch.vit * k,
            all_skills: self.all_skills + ch.all_skills * k,
            class_skills: self.class_skills + ch.skills * k,
            action_skills: self.action_skills
                + if mask.action_sk {
                    ch.action_skills * k
                } else {
                    0
                },
            aura_skills: self.aura_skills + if mask.aura_sk { ch.aura_skills * k } else { 0 },
            str_bonus: self.str_bonus + ch.str_bonus * k,
            dex_bonus: self.dex_bonus + ch.dex_bonus * k,
            fhr: self.fhr + ch.fhr * k,
            frw: self.frw + if mask.frw_feas { ch.frw * k } else { 0 },
            mf: self.mf + if mask.mf_feas { ch.mf * k } else { 0 },
            res: [
                self.res[0] + if mask.res_feas[0] { ch.fr * k } else { 0 },
                self.res[1] + if mask.res_feas[1] { ch.lr * k } else { 0 },
                self.res[2] + if mask.res_feas[2] { ch.cr * k } else { 0 },
                self.res[3] + if mask.res_feas[3] { ch.pr * k } else { 0 },
            ],
        }
    }
}

#[derive(Clone, Copy)]
struct LeafMask {
    res_feas: [bool; 4],
    frw_feas: bool,
    mf_feas: bool,
    action_sk: bool,
    aura_sk: bool,
    str_matters: bool,
    tie_pr: bool,
}

/// Exact maximum discrete Holy Shield block% gain per additional skill point over
/// `[hs_bonus_cur, hs_bonus_cur + max_add_sk]`.
fn hs_block_max_slope(
    class: CharClass,
    has_shield: bool,
    hs_base: i32,
    def_base: i32,
    hs_bonus_cur: i32,
    max_add_sk: i32,
) -> f64 {
    if class != CharClass::Paladin || !has_shield || hs_base <= 0 || max_add_sk <= 0 {
        return 0.0;
    }
    let (_, _, blk_cur) = compute_holy_shield(class, true, hs_base, def_base, hs_bonus_cur);
    let mut max_slope = 0.0_f64;
    for d in 1..=max_add_sk {
        let (_, _, blk_next) =
            compute_holy_shield(class, true, hs_base, def_base, hs_bonus_cur + d);
        let gain = f64::from((blk_next - blk_cur).max(0));
        max_slope = max_slope.max(gain / f64::from(d));
    }
    max_slope
}

/// Precomputed leaf constants for the joint fractional-knapsack EHP upper bound.
struct LkEhpConstants {
    c_dmg: f64,
    heavy_indices: Vec<usize>,
}

impl LkEhpConstants {
    fn new(dr_flat: i32, pdr_pct: i32, profile: &crate::types::LkSurvivalProfile) -> Self {
        let has_heavy = profile.monsters.iter().any(|m| m.is_heavy);
        let heavy_indices: Vec<usize> = profile
            .monsters
            .iter()
            .enumerate()
            .filter_map(|(i, m)| (!has_heavy || m.is_heavy).then_some(i))
            .collect();
        let n_heavy = heavy_indices.len().max(1) as f64;
        let mut raw_sum = 0.0;
        for &i in &heavy_indices {
            let m = &profile.monsters[i];
            raw_sum += f64::from(m.min_dmg + m.max_dmg.max(m.min_dmg)) / 2.0;
        }
        let avg_raw = raw_sum / n_heavy;
        let fanat_raw = avg_raw * (f64::from(profile.fanat_es_dmg_mult_pct.max(1)) / 100.0);
        let fanat_post = lk_post_mitigation_dmg(fanat_raw, dr_flat, pdr_pct, 0).max(1.0);
        let ma_raw = avg_raw * (f64::from(profile.might_amp_dmg_mult_pct.max(1)) / 100.0);
        let ma_post =
            lk_post_mitigation_dmg(ma_raw, dr_flat, pdr_pct, profile.might_amp_res_penalty)
                .max(1.0);
        let c_dmg = 0.5 * (fanat_raw / fanat_post + ma_raw / ma_post);
        Self {
            c_dmg,
            heavy_indices,
        }
    }

    /// Sound upper bound on `d/d(def) [1 / avg_i(p_i(def))]` over `def in [def_cur, def_max]`.
    ///
    /// Uses exact derivative `avg_i(p_i^2 / k_i) / avg_i(p_i)^2` bounded monotonically via
    /// `p_i(def) <= p_i(def_cur)` in the numerator and `avg_i(p_i(def)) >= avg_i(p_i(def_max))`
    /// in the denominator (valid for arbitrarily heterogeneous monster ARs).
    fn inv_p_deriv_ub(
        &self,
        def_cur: i32,
        def_max: i32,
        clvl: i32,
        profile: &crate::types::LkSurvivalProfile,
    ) -> f64 {
        let n = self.heavy_indices.len().max(1) as f64;
        let clvl_f = f64::from(clvl.max(1));
        let mut num = 0.0;
        let mut p_max_sum = 0.0;
        for &i in &self.heavy_indices {
            let m = &profile.monsters[i];
            let p_cur = enemy_hit_prob(def_cur, m.ar, m.mlvl, clvl);
            let p_max = enemy_hit_prob(def_max, m.ar, m.mlvl, clvl);
            let mlvl_f = f64::from(m.mlvl.max(1));
            let k_i = (2.0 * f64::from(m.ar.max(1)) * mlvl_f / (mlvl_f + clvl_f)).max(1.0);
            num += (p_cur * p_cur) / k_i;
            p_max_sum += p_max;
        }
        let p_avg_max = (p_max_sum / n).max(0.05);
        (num / n) / (p_avg_max * p_avg_max)
    }

    fn p_hit_heavy(&self, def: i32, clvl: i32, profile: &crate::types::LkSurvivalProfile) -> f64 {
        let mut sum = 0.0;
        for &i in &self.heavy_indices {
            let m = &profile.monsters[i];
            sum += enemy_hit_prob(def, m.ar, m.mlvl, clvl);
        }
        sum / self.heavy_indices.len().max(1) as f64
    }

    fn f_factor(
        &self,
        def: i32,
        block_pct: i32,
        clvl: i32,
        profile: &crate::types::LkSurvivalProfile,
    ) -> f64 {
        let blk_mult = 1.0 - f64::from(block_pct.clamp(0, 75)) / 100.0;
        let denom = (self.p_hit_heavy(def, clvl, profile) * blk_mult).max(0.05 * 0.25);
        self.c_dmg / denom
    }
}

/// Sound fractional-knapsack upper bound on `ehp_raw = life_bo * F(def, block_pct)` over remaining
/// groups `g_idx..n` sharing a single slot budget `rem_slots` (zero double-counting across
/// life, vit, all_skills, class_skills, action_skills, dex, and respec stat savings).
///
/// Uses the exact identity:
/// `(L_cur + dL) * (F_cur + dF) = L_cur * F_cur + dL * F_cur + (L_cur + dL) * dF`
/// `<= L_cur * F_cur + dL * F_cur + L_max * dF`
/// so pure-life charms are never inflated by `f_max` from unpicked dex/skill charms.
#[allow(clippy::too_many_arguments)]
fn joint_ehp_ub(
    group_info: &[GroupUbInfo],
    g_idx: usize,
    rem_slots: i32,
    b_cur: f64,
    m_cur: f64,
    m_max: f64,
    vit_life_cur: i32,
    life_per_lvl: i32,
    def_cur: i32,
    def_max: i32,
    blk_cur: i32,
    blk_max: i32,
    cur_dex: i32,
    max_total_dex: i32,
    base_def_max: f64,
    net_def_pct_max: f64,
    def_pct_per_sk_ub: f64,
    shield_block_max: f64,
    hs_block_per_sk_ub: f64,
    clvl: i32,
    has_shield: bool,
    use_bo: bool,
    is_respec: bool,
    cur_inv_str: i32,
    cur_inv_dex: i32,
    class: CharClass,
    has_any_dex_or_sk: bool,
    ehp_const: &LkEhpConstants,
    profile: &crate::types::LkSurvivalProfile,
    buf: &mut Vec<(f64, i32, i32)>,
) -> f64 {
    let l_cur = (b_cur * m_cur + f64::from(vit_life_cur + life_per_lvl)).max(0.0);
    let f_cur = ehp_const.f_factor(def_cur, blk_cur, clvl, profile);
    if rem_slots <= 0 {
        return l_cur * f_cur;
    }
    let blk_max_f = f64::from(blk_max.clamp(0, 75)) / 100.0;
    let one_minus_b_max = (1.0 - blk_max_f).max(0.25);
    let p_hit_at_max = ehp_const.p_hit_heavy(def_max, clvl, profile).max(0.05);
    let df_dd_max = if def_max > def_cur || has_any_dex_or_sk {
        (ehp_const.c_dmg / one_minus_b_max)
            * ehp_const.inv_p_deriv_ub(def_cur, def_max, clvl, profile)
    } else {
        0.0
    };
    let df_db_max = if has_shield && (blk_max > blk_cur || has_any_dex_or_sk) {
        (ehp_const.c_dmg / p_hit_at_max) * (1.0 / (one_minus_b_max * one_minus_b_max))
    } else {
        0.0
    };
    let def_max_slope_per_dex = if def_max > def_cur && max_total_dex > cur_dex {
        let mut ms = 0.0_f64;
        let max_d = (max_total_dex - cur_dex).max(1);
        let base_d4 = cur_dex.max(0) / 4;
        for d in 1..=4.min(max_d) {
            let dd = f64::from((cur_dex.max(0) + d) / 4 - base_d4) * (net_def_pct_max / 100.0);
            ms = ms.max(dd / f64::from(d));
        }
        ms.max(net_def_pct_max / 400.0)
    } else {
        0.0
    };
    let blk_max_slope_per_dex = if has_shield && blk_max > blk_cur && max_total_dex > cur_dex {
        let clvl_f = f64::from(clvl.max(1));
        let denom = 2.0 * clvl_f;
        let sb = shield_block_max;
        let cur_eff = (cur_dex - 15).max(0);
        let max_d = (max_total_dex - cur_dex).max(1);
        let mut ms = sb / (100.0 * denom);
        let sb_i = sb.round() as i32;
        if sb_i > 0 {
            let denom_i = 2 * clvl.max(1);
            for next_b in (blk_cur + 1)..=blk_max {
                let req_eff = (next_b * denom_i + sb_i - 1) / sb_i;
                let d = req_eff - cur_eff;
                if d >= 1 && d <= max_d {
                    let db = f64::from(next_b - blk_cur) / 100.0;
                    ms = ms.max(db / f64::from(d));
                }
            }
        }
        ms
    } else {
        0.0
    };
    let base_ehp = l_cur * f_cur;
    let lpv = f64::from(class.life_per_vit(1));
    let bo_per_sk = if use_bo { 0.03 * b_cur } else { 0.0 };
    let clvl_f = f64::from(clvl.max(1));
    let eff_dex_max = f64::from((max_total_dex - 15).max(0));

    // Compute tight life-only UB for the cross term L_max * dF (only needed if dex/sk can raise F).
    let l_max = if df_dd_max > 0.0 || df_db_max > 0.0 {
        buf.clear();
        for gi in &group_info[g_idx..] {
            if gi.size > rem_slots {
                continue;
            }
            let mut dl = f64::from(gi.max_life) * m_max
                + f64::from(class.life_per_vit(gi.max_vit))
                + f64::from(gi.max_all_sk) * bo_per_sk;
            if is_respec {
                let saved_str = gi.max_str.min(cur_inv_str);
                let saved_dex = gi.max_dex.min(cur_inv_dex);
                dl += f64::from(saved_str + saved_dex) * lpv * m_max;
            }
            if dl > 0.0 {
                buf.push((dl / f64::from(gi.size), gi.size, gi.count));
            }
        }
        buf.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        let mut slots_left = rem_slots;
        let mut extra_l = 0.0;
        for &(ratio, size, count) in buf.iter() {
            if slots_left <= 0 {
                break;
            }
            let take_full = (slots_left / size).min(count);
            if take_full > 0 {
                extra_l += ratio * f64::from(take_full * size);
                slots_left -= take_full * size;
            }
            if take_full < count && slots_left > 0 {
                extra_l += ratio * f64::from(slots_left);
                slots_left = 0;
            }
        }
        l_cur + extra_l
    } else {
        l_cur
    };

    buf.clear();
    for gi in &group_info[g_idx..] {
        if gi.size > rem_slots {
            continue;
        }
        let mut dl = f64::from(gi.max_life) * m_max
            + f64::from(class.life_per_vit(gi.max_vit))
            + f64::from(gi.max_all_sk) * bo_per_sk;
        if is_respec {
            let saved_str = gi.max_str.min(cur_inv_str);
            let saved_dex = gi.max_dex.min(cur_inv_dex);
            dl += f64::from(saved_str + saved_dex) * lpv * m_max;
        }
        let sk_def = f64::from(gi.max_all_sk + gi.max_cls_sk + gi.max_act_sk);
        let dd = f64::from(gi.max_dex) * def_max_slope_per_dex
            + base_def_max * (sk_def * def_pct_per_sk_ub / 100.0);
        let db = if has_shield {
            f64::from(gi.max_dex) * blk_max_slope_per_dex
                + (eff_dex_max * (sk_def * hs_block_per_sk_ub)) / (200.0 * clvl_f)
        } else {
            0.0
        };
        let gain = dl * f_cur + l_max * (df_dd_max * dd + df_db_max * db);
        if gain > 0.0 {
            buf.push((gain / f64::from(gi.size), gi.size, gi.count));
        }
    }
    buf.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
    let mut slots_left = rem_slots;
    let mut extra = 0.0;
    for &(ratio, size, count) in buf.iter() {
        if slots_left <= 0 {
            break;
        }
        let take_full = (slots_left / size).min(count);
        if take_full > 0 {
            extra += ratio * f64::from(take_full * size);
            slots_left -= take_full * size;
        }
        if take_full < count && slots_left > 0 {
            extra += ratio * f64::from(slots_left);
            slots_left = 0;
        }
    }
    base_ehp + extra
}

/// Exact tiny 0/1 knapsack filling leftover `rem_slots` from tiebreaker-only charms
/// (maximizing `(mana_bo_scaled_100, pr_capped, frw)` without affecting EHP, stun frames, or feasibility).
fn fill_tie_pool<'a>(
    tie_pool: &[usize],
    pool: &[&'a CharmSpec],
    rem_slots: i32,
    class: CharClass,
    bo_mana_num: i32,
    pr_headroom: i32,
    picked: &mut Vec<&'a CharmSpec>,
) {
    if rem_slots <= 0 || tie_pool.is_empty() {
        return;
    }
    let cap = rem_slots as usize;
    let mut dp: Vec<((i64, i32, i32), Vec<usize>)> = vec![((0, 0, 0), Vec::new()); cap + 1];
    for &idx in tie_pool {
        let ch = pool[idx];
        let sz = ch.size as usize;
        if sz == 0 || sz > cap {
            continue;
        }
        let val = (
            i64::from(ch.mana) * i64::from(bo_mana_num)
                + i64::from(class.mana_per_ene(ch.ene)) * 100,
            if pr_headroom > 0 {
                ch.pr.max(0).min(pr_headroom)
            } else {
                0
            },
            ch.frw.max(0),
        );
        if val == (0, 0, 0) {
            continue;
        }
        for s in (sz..=cap).rev() {
            let prev = &dp[s - sz].0;
            let cand = (
                prev.0 + val.0,
                (prev.1 + val.1).min(pr_headroom),
                prev.2 + val.2,
            );
            if cand > dp[s].0 {
                let mut chosen = dp[s - sz].1.clone();
                chosen.push(idx);
                dp[s] = (cand, chosen);
            }
        }
    }
    let best = dp.into_iter().max_by_key(|(v, _)| *v).map(|(_, idxs)| idxs);
    if let Some(idxs) = best {
        for idx in idxs {
            picked.push(pool[idx]);
        }
    }
}

impl<'a> CharmSolver<'a> {
    /// Fast, sound gear-level upper bound on `SearchMode::Lk`'s `BuildScore` that shares a single
    /// charm slot budget across life, vit, all_skills, class_skills, action_skills, and dex
    /// (preventing the huge multi-stat double-counting of `ub_ch = gear_ub + self.ch`).
    pub(crate) fn lk_gear_score_ub(
        &self,
        gear_ub: Stats,
        bo_all_sk_ub: i32,
        has_shield: bool,
        max_inv_vit: i32,
    ) -> crate::objective::BuildScore {
        let c = self.c;
        let class = c.character.char_class;
        let clvl = c.character.char_level;
        let profile = c.effective_lk_profile();
        let Some(lk_idx) = self.lk.as_ref() else {
            return c.mode.score_upper_bound(
                gear_ub,
                None,
                (0, 0.0),
                (75, 75, 75, 75),
                max_inv_vit,
                (0, 0),
                None,
                c,
            );
        };
        let is_respec = c.character.is_respec();
        let eff_base_life = if is_respec {
            c.character.zero_vit_life + class.life_per_vit(max_inv_vit.max(0))
        } else {
            c.character.base_life
        };
        let b_cur = f64::from((eff_base_life + gear_ub.life).max(0));
        let m_cur = if c.character.use_bo {
            let bo_lvl = c.character.bo_base_bonus + bo_all_sk_ub;
            1.0 + f64::from(32 + 3 * bo_lvl + gear_ub.pct_life) / 100.0
        } else {
            1.0 + f64::from(gear_ub.pct_life) / 100.0
        };
        let m_max = if c.character.use_bo {
            m_cur + 0.03 * f64::from(lk_idx.ub_max_all_sk)
        } else {
            m_cur
        };
        let vit_life_cur = class.life_per_vit(gear_ub.vit);
        let cur_dex = gear_ub.dex_bonus;
        let max_total_dex = if is_respec {
            cur_dex
        } else {
            cur_dex + lk_idx.ub_max_dex
        };
        let (def_cur, blk_cur) = lk_defense_and_block_ub(gear_ub, has_shield, c);
        let ub_def_stats = Stats {
            all_skills: gear_ub.all_skills + lk_idx.ub_max_all_sk,
            class_skills: gear_ub.class_skills + lk_idx.ub_max_cls_sk,
            action_skill_bonus: gear_ub.action_skill_bonus + lk_idx.ub_max_act_sk,
            dex_bonus: max_total_dex,
            ..gear_ub
        };
        let (def_max, blk_max) = lk_defense_and_block_ub(ub_def_stats, has_shield, c);
        let base_def_max = f64::from(
            (c.character.base_defense + gear_ub.defense + max_total_dex.max(0) / 4).max(0),
        );
        let hs_ub_skills = ub_def_stats.total_skills()
            + ub_def_stats.def_skill
            + if class == CharClass::Paladin {
                ub_def_stats.action_skill_bonus
            } else {
                0
            };
        let (hs_slvl_ub, hs_def_ub, hs_blk_ub) = compute_holy_shield(
            class,
            has_shield,
            c.skills.holy_shield_base_lvl(),
            c.skills.defiance_base_lvl(),
            hs_ub_skills,
        );
        let net_def_pct_max = f64::from(
            (100 + crate::eval::skill_defense_pct(
                class,
                ub_def_stats.total_skills(),
                ub_def_stats.def_skill,
                hs_slvl_ub,
                hs_def_ub,
                ub_def_stats.item_defiance_lvl,
                c,
            ) + c.character.enemy_def_pct)
                .max(0),
        );
        let shield_block_max = if has_shield {
            f64::from((gear_ub.block_pct + class.class_block_bonus() + hs_blk_ub).max(0))
        } else {
            0.0
        };
        let def_pct_per_sk_ub = match class {
            CharClass::Paladin if c.skills.holy_shield_base_lvl() > 0 && has_shield => 15.0,
            CharClass::Sorceress => c.skills.caster().map_or(0.0, |m| {
                if m.cold_armor_base_lvl > 0 || gear_ub.def_skill > 0 {
                    match m.cold_armor_kind {
                        1 => 5.0,
                        2 => 6.0,
                        3 => 9.0,
                        _ => 0.0,
                    }
                } else {
                    0.0
                }
            }),
            CharClass::Act2Merc if c.skills.defiance_base_lvl() > 0 => 10.0,
            _ => 0.0,
        };
        let hs_cur_skills = gear_ub.total_skills()
            + gear_ub.def_skill
            + if class == CharClass::Paladin {
                gear_ub.action_skill_bonus
            } else {
                0
            };
        let hs_block_per_sk_ub = hs_block_max_slope(
            class,
            has_shield,
            c.skills.holy_shield_base_lvl(),
            c.skills.defiance_base_lvl(),
            hs_cur_skills,
            lk_idx.ub_max_all_sk + lk_idx.ub_max_cls_sk + lk_idx.ub_max_act_sk,
        );
        let ehp_const = LkEhpConstants::new(
            gear_ub.dr_flat.max(0),
            gear_ub.pdr_pct.clamp(0, HARD_MAX_PDR_PCT),
            profile,
        );
        let has_any_dex_or_sk = lk_idx.ub_max_dex > 0
            || lk_idx.ub_max_all_sk > 0
            || lk_idx.ub_max_cls_sk > 0
            || lk_idx.ub_max_act_sk > 0;
        thread_local! {
            static LK_UB_BUF: std::cell::RefCell<Vec<(f64, i32, i32)>> =
                const { std::cell::RefCell::new(Vec::new()) };
        }
        let ehp_ub_raw = LK_UB_BUF.with(|cell| {
            let mut buf = cell.borrow_mut();
            joint_ehp_ub(
                &lk_idx.ub_groups,
                0,
                self.raw_max_slots.max(0),
                b_cur,
                m_cur,
                m_max,
                vit_life_cur,
                gear_ub.life_per_lvl,
                def_cur,
                def_max,
                blk_cur,
                blk_max,
                cur_dex,
                max_total_dex,
                base_def_max,
                net_def_pct_max,
                def_pct_per_sk_ub,
                shield_block_max,
                hs_block_per_sk_ub,
                clvl,
                has_shield,
                c.character.use_bo,
                false, // max_inv_vit already assumes max charm str/dex savings
                0,
                0,
                class,
                has_any_dex_or_sk,
                &ehp_const,
                profile,
                &mut buf,
            )
        });
        let max_life_for_stun = ((b_cur + f64::from(lk_idx.ub_max_life_add)) * m_max).ceil() as i32
            + class.life_per_vit(gear_ub.vit + lk_idx.ub_max_vit_add)
            + gear_ub.life_per_lvl;
        let (_, stun_lb_frames, _, _) = lk_ehp_and_stun_raw(
            max_life_for_stun,
            gear_ub.dr_flat.max(0),
            gear_ub.pdr_pct.clamp(0, HARD_MAX_PDR_PCT),
            def_max,
            blk_max,
            gear_ub.fhr + lk_idx.ub_max_fhr,
            clvl,
            class,
            profile,
        );
        crate::objective::BuildScore::ub_prefix2(
            lk_ehp_score_from_raw(ehp_ub_raw, true),
            lk_stun_score_from_frames(stun_lb_frames, true),
        )
    }

    pub(crate) fn improve_for_lk(&mut self, input: DpsLeafInput, best: &mut DpsBest<'a>) {
        let Some(lk_idx) = self.lk.as_ref() else {
            return;
        };
        let c = self.c;
        let class = c.character.char_class;
        let is_respec = c.character.is_respec();
        let has_shield = input.has_shield;
        let gear = input.gear;
        let leaf = input.leaf;
        let reqs = input.reqs;
        let caps_t = res_caps(leaf, c);
        let caps = [caps_t.0, caps_t.1, caps_t.2, caps_t.3];
        let min_pr = c.effective_min_pr();
        let min_res = [c.min_fr, c.min_lr, c.min_cr, min_pr];
        let has_salv = c.skills.has_aura_ele_res();
        let profile = c.effective_lk_profile();
        let clvl = c.character.char_level;
        let max_slots = self.raw_max_slots.max(0);
        // Fast pre-check against global cutoff before building per-leaf sorted UB tables / DP.
        if let Some(cutoff) = input.cutoff {
            let max_inv_vit_pre = if is_respec {
                let min_s =
                    (reqs.0 - (c.character.start_str + gear.str_bonus + self.ub.str_bonus)).max(0);
                let min_d =
                    (reqs.1 - (c.character.start_dex + gear.dex_bonus + self.ub.dex_bonus)).max(0);
                (c.character.respec_stat_budget - min_s - min_d).max(0)
            } else {
                0
            };
            let mut pre_stats = leaf;
            if is_respec {
                pre_stats.dex_bonus =
                    (c.character.start_dex + gear.dex_bonus + self.ub.dex_bonus).max(reqs.1);
            }
            let pre_ub =
                self.lk_gear_score_ub(pre_stats, input.all_sk_non_wep, has_shield, max_inv_vit_pre);
            if pre_ub.primary < cutoff.0
                || (pre_ub.primary == cutoff.0 && pre_ub.secondary < cutoff.1)
            {
                return;
            }
        }
        let need_action_sk = class == CharClass::Paladin && c.skills.holy_shield_base_lvl() > 0;
        let need_cls_sk = has_salv
            || (class == CharClass::Sorceress
                && c.skills.caster().is_some_and(|m| m.cold_armor_base_lvl > 0))
            || gear.def_skill > 0
            || need_action_sk;

        // Compute worst-case negative resistances in the active pool so satisfied axes drop out completely.
        let mut min_neg_res = [0i32; 4];
        for &idx in &lk_idx.active_indices {
            let ch = self.pool[idx];
            min_neg_res[0] += ch.fr.min(0);
            min_neg_res[1] += ch.lr.min(0);
            min_neg_res[2] += ch.cr.min(0);
            if !c.ignore_pr {
                min_neg_res[3] += ch.pr.min(0);
            }
        }
        let res_feas = [
            leaf.fr + min_neg_res[0] < c.min_fr,
            leaf.lr + min_neg_res[1] < c.min_lr,
            leaf.cr + min_neg_res[2] < c.min_cr,
            !c.ignore_pr && (leaf.pr + min_neg_res[3] < c.min_pr),
        ];
        let frw_feas = leaf.frw < c.min_frw;
        let mf_feas = leaf.mf < c.min_mf;
        let str_matters = is_respec || leaf.str_bonus < reqs.0;
        let fhr_matters = true; // FHR can reduce stun frames even when above min_fhr.
        let mask = LeafMask {
            res_feas,
            frw_feas,
            mf_feas,
            action_sk: need_action_sk,
            aura_sk: has_salv,
            str_matters,
            tie_pr: !c.ignore_pr,
        };

        // Partition active charms into B&B pool vs tiebreaker-only pool (no EHP/stun/feas impact).
        let mut unique_map: BTreeMap<i32, Vec<usize>> = BTreeMap::new();
        let mut multi_map: BTreeMap<[i32; 16], Vec<usize>> = BTreeMap::new();
        let mut tie_pool: Vec<usize> = Vec::new();
        let mut pure_life_by_size: BTreeMap<i32, Vec<(i32, usize)>> = BTreeMap::new();

        for &idx in &lk_idx.active_indices {
            let ch = self.pool[idx];
            let has_ehp_or_stun = ch.life > 0
                || ch.vit > 0
                || ch.all_skills > 0
                || (need_cls_sk && ch.skills > 0)
                || (mask.action_sk && ch.action_skills > 0)
                || (fhr_matters && ch.fhr > 0)
                || ch.dex_bonus > 0
                || (mask.str_matters && ch.str_bonus > 0);
            let has_feas = (mask.res_feas[0] && ch.fr > 0)
                || (mask.res_feas[1] && ch.lr > 0)
                || (mask.res_feas[2] && ch.cr > 0)
                || (mask.res_feas[3] && ch.pr > 0)
                || (mask.aura_sk && ch.aura_skills > 0)
                || (mask.frw_feas && ch.frw > 0)
                || (mask.mf_feas && ch.mf > 0);
            if !has_ehp_or_stun && !has_feas {
                // Only affects tiebreakers (mana_bo, pr, frw) — fill cleanly at leaves via exact DP.
                if ch.unique_id.is_none()
                    && ch.fr >= 0
                    && ch.lr >= 0
                    && ch.cr >= 0
                    && (c.ignore_pr || ch.pr >= 0)
                    && (ch.mana > 0 || ch.ene > 0 || (mask.tie_pr && ch.pr > 0) || ch.frw > 0)
                {
                    tie_pool.push(idx);
                }
                continue;
            }
            if ch.unique_id.is_none()
                && !has_feas
                && ch.vit == 0
                && ch.all_skills == 0
                && (!need_cls_sk || ch.skills == 0)
                && (!mask.action_sk || ch.action_skills == 0)
                && ch.fhr == 0
                && ch.dex_bonus == 0
                && (!mask.str_matters || ch.str_bonus == 0)
                && ch.mana == 0
                && ch.ene == 0
                && (!mask.tie_pr || ch.pr <= 0)
                && ch.frw <= 0
                && ch.fr >= 0
                && ch.lr >= 0
                && ch.cr >= 0
                && (c.ignore_pr || ch.pr >= 0)
            {
                // Pure positive life charm with zero tiebreaker/feasibility extras: cap at max_slots / size!
                pure_life_by_size
                    .entry(ch.size)
                    .or_default()
                    .push((ch.life, idx));
                continue;
            }
            if let Some(uid) = ch.unique_id {
                unique_map.entry(uid).or_default().push(idx);
            } else {
                let key = [
                    ch.size,
                    ch.life,
                    ch.vit,
                    ch.all_skills,
                    if need_cls_sk { ch.skills } else { 0 },
                    if mask.action_sk { ch.action_skills } else { 0 },
                    if mask.aura_sk { ch.aura_skills } else { 0 },
                    ch.fhr,
                    if mask.str_matters { ch.str_bonus } else { 0 },
                    ch.dex_bonus,
                    if mask.res_feas[0] { ch.fr } else { 0 },
                    if mask.res_feas[1] { ch.lr } else { 0 },
                    if mask.res_feas[2] { ch.cr } else { 0 },
                    if mask.res_feas[3] { ch.pr } else { 0 },
                    if mask.frw_feas { ch.frw } else { 0 },
                    if mask.mf_feas { ch.mf } else { 0 },
                ];
                multi_map.entry(key).or_default().push(idx);
            }
        }

        // Re-insert only the top `max_slots / size` pure-life charms per size (exact dominance!).
        for (sz, mut list) in pure_life_by_size {
            list.sort_by_key(|&(life, _)| std::cmp::Reverse(life));
            let cap = (max_slots / sz.max(1)).max(0) as usize;
            for (_, idx) in list.into_iter().take(cap) {
                let ch = self.pool[idx];
                let key = [sz, ch.life, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                multi_map.entry(key).or_default().push(idx);
            }
        }

        let base_bo_mana_num = if c.character.use_bo {
            100 + 32 + 3 * (c.character.bo_base_bonus + input.all_sk_non_wep) + gear.pct_mana
        } else {
            100 + gear.pct_mana
        };
        let mana_tie_key = |ch: &CharmSpec| -> i64 {
            i64::from(ch.mana) * i64::from(base_bo_mana_num)
                + i64::from(class.mana_per_ene(ch.ene)) * 100
        };
        // Keep highest tiebreaker charm first within each merged Multi group.
        let mut groups = Vec::new();
        for (_, mut opts) in unique_map {
            opts.sort_by_key(|&i| {
                let ch = self.pool[i];
                std::cmp::Reverse((
                    ch.all_skills,
                    ch.life + class.life_per_vit(ch.vit),
                    ch.fhr,
                    mana_tie_key(ch),
                ))
            });
            let mut max_pos = StatTotals::default();
            let mut min_size = i32::MAX;
            let mut min_neg = [0i32; 4];
            for &i in &opts {
                let ch = self.pool[i];
                max_pos = max_pos.max_each(StatTotals::from_charm(ch).clamp_non_neg());
                min_size = min_size.min(ch.size);
                for r in 0..4 {
                    if mask.res_feas[r] {
                        let v = [ch.fr, ch.lr, ch.cr, ch.pr][r];
                        min_neg[r] = min_neg[r].min(v.min(0));
                    }
                }
            }
            groups.push(CharmGroup::Unique {
                options: opts,
                max_pos,
                min_size,
                min_neg_res: min_neg,
            });
        }
        let leaf_pr_headroom = if mask.tie_pr {
            (caps[3] - leaf.pr).max(0)
        } else {
            0
        };
        for (_, mut members) in multi_map {
            members.sort_by_key(|&i| {
                let ch = self.pool[i];
                std::cmp::Reverse((
                    mana_tie_key(ch),
                    if leaf_pr_headroom > 0 {
                        ch.pr.max(0).min(leaf_pr_headroom)
                    } else {
                        0
                    },
                    ch.frw,
                ))
            });
            let rep = self.pool[members[0]];
            let size = rep.size;
            groups.push(CharmGroup::Multi {
                members,
                size,
                stats: StatTotals::from_charm(rep),
            });
        }

        // Order groups so any dex / skill / str-respec groups come FIRST (tiny prefix, usually 0-5 groups),
        // followed by life/res/fhr groups. As soon as all feasibility deficits are met and the remaining
        // suffix has no dex/skill/neg-res (and fhr cannot reduce stun), a 0/1 DP finishes the ENTIRE
        // remaining suffix in O(N * slots)!
        let is_dex_or_sk_group = |g: &CharmGroup| -> bool {
            let idx_has = |i: usize| {
                let ch = self.pool[i];
                ch.dex_bonus > 0
                    || ch.all_skills > 0
                    || (need_cls_sk && ch.skills > 0)
                    || (mask.action_sk && ch.action_skills > 0)
                    || (mask.aura_sk && ch.aura_skills > 0)
                    || (mask.str_matters && ch.str_bonus > 0)
                    || ch.fr < 0
                    || ch.lr < 0
                    || ch.cr < 0
                    || (!c.ignore_pr && ch.pr < 0)
            };
            match g {
                CharmGroup::Unique { options, .. } => options.iter().any(|&i| idx_has(i)),
                CharmGroup::Multi { members, .. } => idx_has(members[0]),
            }
        };
        let ehp_rank = |ch: &CharmSpec| -> i64 {
            let sz = i64::from(ch.size.max(1));
            let eff_life = i64::from(ch.life + class.life_per_vit(ch.vit) + ch.all_skills * 40);
            let res_sum = i64::from(
                (if mask.res_feas[0] { ch.fr.max(0) } else { 0 })
                    + (if mask.res_feas[1] { ch.lr.max(0) } else { 0 })
                    + (if mask.res_feas[2] { ch.cr.max(0) } else { 0 }),
            );
            let stat_sum = i64::from(if is_respec {
                (ch.str_bonus.max(0) + ch.dex_bonus.max(0)) * class.life_per_vit(1)
            } else {
                0
            });
            ((eff_life + stat_sum) * 100 + i64::from(ch.fhr) * 5 + res_sum * 2) / sz
        };
        groups.sort_by_key(|g| {
            let ch = match g {
                CharmGroup::Unique { options, .. } => self.pool[options[0]],
                CharmGroup::Multi { members, .. } => self.pool[members[0]],
            };
            let tier = if is_dex_or_sk_group(g) {
                0u8
            } else if ch.life > 0 || ch.vit > 0 {
                1u8
            } else {
                2u8
            };
            (tier, std::cmp::Reverse(ehp_rank(ch)))
        });
        let pure_life_tail_start = groups
            .iter()
            .position(|g| !is_dex_or_sk_group(g))
            .unwrap_or(groups.len());

        let group_info: Vec<GroupUbInfo> = groups
            .iter()
            .map(|g| match g {
                CharmGroup::Unique {
                    options, min_size, ..
                } => {
                    let mut ml = 0;
                    let mut mv = 0;
                    let mut ma = 0;
                    let mut mc = 0;
                    let mut mact = 0;
                    let mut ms = 0;
                    let mut md = 0;
                    let mut has_es = false;
                    for &i in options {
                        let ch = self.pool[i];
                        ml = ml.max(ch.life.max(0));
                        mv = mv.max(ch.vit.max(0));
                        ma = ma.max(ch.all_skills.max(0));
                        mc = mc.max(if need_cls_sk { ch.skills.max(0) } else { 0 });
                        mact = mact.max(if mask.action_sk {
                            ch.action_skills.max(0)
                        } else {
                            0
                        });
                        ms = ms.max(ch.str_bonus.max(0));
                        md = md.max(ch.dex_bonus.max(0));
                        has_es |= ch.life > 0
                            || ch.vit > 0
                            || ch.all_skills > 0
                            || (need_cls_sk && ch.skills > 0)
                            || (mask.action_sk && ch.action_skills > 0)
                            || ch.fhr > 0
                            || ch.dex_bonus > 0
                            || (mask.str_matters && ch.str_bonus > 0);
                    }
                    GroupUbInfo {
                        max_life: ml,
                        max_vit: mv,
                        max_all_sk: ma,
                        max_cls_sk: mc,
                        max_act_sk: mact,
                        max_str: ms,
                        max_dex: md,
                        size: (*min_size).max(1),
                        count: 1,
                        has_ehp_or_stun: has_es,
                    }
                }
                CharmGroup::Multi { members, size, .. } => {
                    let ch = self.pool[members[0]];
                    let has_es = ch.life > 0
                        || ch.vit > 0
                        || ch.all_skills > 0
                        || (need_cls_sk && ch.skills > 0)
                        || (mask.action_sk && ch.action_skills > 0)
                        || ch.fhr > 0
                        || ch.dex_bonus > 0
                        || (mask.str_matters && ch.str_bonus > 0);
                    GroupUbInfo {
                        max_life: ch.life.max(0),
                        max_vit: ch.vit.max(0),
                        max_all_sk: ch.all_skills.max(0),
                        max_cls_sk: if need_cls_sk { ch.skills.max(0) } else { 0 },
                        max_act_sk: if mask.action_sk {
                            ch.action_skills.max(0)
                        } else {
                            0
                        },
                        max_str: ch.str_bonus.max(0),
                        max_dex: ch.dex_bonus.max(0),
                        size: (*size).max(1),
                        count: members.len() as i32,
                        has_ehp_or_stun: has_es,
                    }
                }
            })
            .collect();

        let n = groups.len();
        let mut suf_pos = vec![StatTotals::default(); n + 1];
        let mut suf_all_skills = vec![0i32; n + 1];
        let mut suf_class_skills = vec![0i32; n + 1];
        let mut suf_action_skills = vec![0i32; n + 1];
        let mut suf_fhr = vec![0i32; n + 1];
        let mut suf_str = vec![0i32; n + 1];
        let mut suf_dex = vec![0i32; n + 1];
        let mut suf_frw = vec![0i32; n + 1];
        let mut suf_mf = vec![0i32; n + 1];
        for i in (0..n).rev() {
            let gp = groups[i].max_pos_total();
            suf_pos[i] = suf_pos[i + 1].add_scaled(gp, 1);
            suf_all_skills[i] = suf_pos[i].all_skills;
            suf_class_skills[i] = suf_pos[i].class_skills;
            suf_action_skills[i] = suf_pos[i].action_skills;
            suf_fhr[i] = suf_pos[i].fhr;
            suf_str[i] = suf_pos[i].str_bonus;
            suf_dex[i] = suf_pos[i].dex_bonus;
            suf_frw[i] = suf_pos[i].frw;
            suf_mf[i] = suf_pos[i].mf;
        }

        let order_all_skills =
            sorted_ub_entries(&groups, &self.pool, &[], |ch| ch.all_skills.max(0));
        let order_class_skills = sorted_ub_entries(&groups, &self.pool, &[], |ch| ch.skills.max(0));
        let order_action_skills =
            sorted_ub_entries(&groups, &self.pool, &[], |ch| ch.action_skills.max(0));
        let order_fhr = sorted_ub_entries(&groups, &self.pool, &[], |ch| ch.fhr.max(0));
        let order_str = sorted_ub_entries(&groups, &self.pool, &[], |ch| ch.str_bonus.max(0));
        let order_dex = sorted_ub_entries(&groups, &self.pool, &[], |ch| ch.dex_bonus.max(0));
        let order_res: [Vec<UbGroupEntry>; 4] = [
            sorted_ub_entries(&groups, &self.pool, &[], |ch| ch.fr.max(0)),
            sorted_ub_entries(&groups, &self.pool, &[], |ch| ch.lr.max(0)),
            sorted_ub_entries(&groups, &self.pool, &[], |ch| ch.cr.max(0)),
            sorted_ub_entries(&groups, &self.pool, &[], |ch| ch.pr.max(0)),
        ];
        let order_frw = sorted_ub_entries(&groups, &self.pool, &[], |ch| ch.frw.max(0));

        // Exact O(1) suffix 0/1 life-only DP table for `g_idx >= pure_life_tail_start`
        // (replaces per-node sort AND removes fractional-knapsack slack completely!).
        let tail_len = n - pure_life_tail_start;
        let stride = (max_slots as usize) + 1;
        let mut suf_tail_life_dp: Vec<i64> = vec![0; (tail_len + 1) * stride];
        let base_bo_num = if c.character.use_bo {
            100 + 32 + 3 * (c.character.bo_base_bonus + input.all_sk_non_wep) + gear.pct_life
        } else {
            100 + gear.pct_life
        };
        for idx_rev in (0..tail_len).rev() {
            let gi = pure_life_tail_start + idx_rev;
            let dst_off = idx_rev * stride;
            let src_off = (idx_rev + 1) * stride;
            suf_tail_life_dp.copy_within(src_off..src_off + stride, dst_off);
            match &groups[gi] {
                CharmGroup::Unique { options, .. } => {
                    let prev_row: Vec<i64> = suf_tail_life_dp[src_off..src_off + stride].to_vec();
                    for &opt_i in options {
                        let ch = self.pool[opt_i];
                        let sz = ch.size as usize;
                        if sz == 0 || sz >= stride {
                            continue;
                        }
                        let v = i64::from(ch.life.max(0)) * i64::from(base_bo_num)
                            + i64::from(class.life_per_vit(ch.vit.max(0))) * 100;
                        for s in sz..stride {
                            let cand = prev_row[s - sz] + v;
                            if cand > suf_tail_life_dp[dst_off + s] {
                                suf_tail_life_dp[dst_off + s] = cand;
                            }
                        }
                    }
                }
                CharmGroup::Multi { members, size, .. } => {
                    let sz = (*size).max(1) as usize;
                    let ch = self.pool[members[0]];
                    let v = i64::from(ch.life.max(0)) * i64::from(base_bo_num)
                        + i64::from(class.life_per_vit(ch.vit.max(0))) * 100;
                    if v > 0 && sz < stride {
                        for _ in 0..members.len() {
                            for s in (sz..stride).rev() {
                                let cand = suf_tail_life_dp[dst_off + s - sz] + v;
                                if cand > suf_tail_life_dp[dst_off + s] {
                                    suf_tail_life_dp[dst_off + s] = cand;
                                }
                            }
                        }
                    }
                }
            }
        }

        let block_max_dex = if is_respec && c.min_block > 0 && has_shield {
            let (_, _, hs_block_min) = compute_holy_shield(
                class,
                true,
                c.skills.holy_shield_base_lvl(),
                c.skills.defiance_base_lvl(),
                0,
            );
            let shield_block_min =
                (gear.block_pct + class.class_block_bonus() + hs_block_min).max(0);
            min_dex_for_block(c.min_block, shield_block_min, clvl).unwrap_or(i32::MAX / 2)
        } else {
            0
        };

        let ehp_const = LkEhpConstants::new(
            gear.dr_flat.max(0),
            leaf.pdr_pct.clamp(0, HARD_MAX_PDR_PCT),
            profile,
        );
        let def_pct_per_sk_ub = match class {
            CharClass::Paladin if c.skills.holy_shield_base_lvl() > 0 && has_shield => 15.0,
            CharClass::Sorceress => c.skills.caster().map_or(0.0, |m| {
                if m.cold_armor_base_lvl > 0 || gear.def_skill > 0 {
                    match m.cold_armor_kind {
                        1 => 5.0,
                        2 => 6.0,
                        3 => 9.0,
                        _ => 0.0,
                    }
                } else {
                    0.0
                }
            }),
            CharClass::Act2Merc if c.skills.defiance_base_lvl() > 0 => 10.0,
            _ => 0.0,
        };
        let hs_block_per_sk_ub = 0.0_f64; // Computed per-node exactly via `hs_block_max_slope`.

        #[derive(Clone, Copy, PartialEq, Eq, Hash)]
        struct LkMemoKey {
            g_idx: u16,
            rem_slots: i16,
            need_fr: i16,
            need_lr: i16,
            need_cr: i16,
            need_pr: i16,
            need_frw: i16,
            fhr_bp: i16,
            all_sk: i16,
            cls_sk: i16,
            act_sk: i16,
            dex: i16,
            str_b: i16,
        }

        struct LeafCtx<'b, 'a> {
            groups: &'b [CharmGroup],
            group_info: &'b [GroupUbInfo],
            suf_pos: &'b [StatTotals],
            suf_all_skills: &'b [i32],
            suf_class_skills: &'b [i32],
            suf_action_skills: &'b [i32],
            suf_fhr: &'b [i32],
            suf_str: &'b [i32],
            suf_dex: &'b [i32],
            suf_frw: &'b [i32],
            suf_mf: &'b [i32],
            order_all_skills: &'b [UbGroupEntry],
            order_class_skills: &'b [UbGroupEntry],
            order_action_skills: &'b [UbGroupEntry],
            order_fhr: &'b [UbGroupEntry],
            order_str: &'b [UbGroupEntry],
            order_dex: &'b [UbGroupEntry],
            order_res: &'b [Vec<UbGroupEntry>; 4],
            order_frw: &'b [UbGroupEntry],
            suf_tail_life_dp: &'b [i64],
            tail_stride: usize,
            base_bo_num: i32,
            pure_life_tail_start: usize,
            tie_pool: &'b [usize],
            memo: FastHashMap<LkMemoKey, i64>,
            pool: &'b [&'a CharmSpec],
            c: &'b BuildConstraints,
            profile: &'b crate::types::LkSurvivalProfile,
            ehp_const: &'b LkEhpConstants,
            def_pct_per_sk_ub: f64,
            hs_block_per_sk_ub: f64,
            class: CharClass,
            clvl: i32,
            is_respec: bool,
            has_shield: bool,
            has_salv: bool,
            mask: LeafMask,
            gear: Stats,
            all_sk_non_wep: i32,
            hw: crate::dps::HandWeapon,
            leaf: Stats,
            reqs: (i32, i32),
            caps: [i32; 4],
            min_res: [i32; 4],
            block_max_dex: i32,
            global_cutoff: Option<(i32, i32, i32)>,
            best: &'b mut DpsBest<'a>,
            cur_idxs: Vec<usize>,
            ub_buf: Vec<(f64, i32, i32)>,
        }

        fn dfs<'a>(ctx: &mut LeafCtx<'_, 'a>, g_idx: usize, rem_slots: i32, acc: LkAcc) {
            let c = ctx.c;
            let n = ctx.groups.len();
            let sp = ctx.suf_pos[g_idx];
            let rem_str_ub = if ctx.mask.str_matters {
                ctx.suf_str[g_idx].min(eval_sorted_ub(ctx.order_str, g_idx, rem_slots))
            } else {
                0
            };
            let rem_dex_ub =
                ctx.suf_dex[g_idx].min(eval_sorted_ub(ctx.order_dex, g_idx, rem_slots));
            let rem_fhr_ub =
                ctx.suf_fhr[g_idx].min(eval_sorted_ub(ctx.order_fhr, g_idx, rem_slots));
            let rem_all_sk_ub = ctx.suf_all_skills[g_idx].min(eval_sorted_ub(
                ctx.order_all_skills,
                g_idx,
                rem_slots,
            ));
            let rem_cls_sk_ub = ctx.suf_class_skills[g_idx].min(eval_sorted_ub(
                ctx.order_class_skills,
                g_idx,
                rem_slots,
            ));
            let rem_act_sk_ub = if ctx.mask.action_sk {
                ctx.suf_action_skills[g_idx].min(eval_sorted_ub(
                    ctx.order_action_skills,
                    g_idx,
                    rem_slots,
                ))
            } else {
                0
            };

            if ctx.leaf.fhr + acc.fhr + rem_fhr_ub < c.min_fhr
                || (ctx.mask.frw_feas
                    && ctx.leaf.frw
                        + acc.frw
                        + ctx.suf_frw[g_idx].min(eval_sorted_ub(ctx.order_frw, g_idx, rem_slots))
                        < c.min_frw)
                || (ctx.mask.mf_feas && ctx.leaf.mf + acc.mf + ctx.suf_mf[g_idx] < c.min_mf)
            {
                return;
            }
            let salv_ub = if ctx.has_salv {
                let base_aura =
                    ctx.leaf.all_skills + ctx.leaf.class_skills + ctx.leaf.aura_skill_bonus;
                let max_aura = acc.all_skills
                    + acc.class_skills
                    + acc.aura_skills
                    + rem_all_sk_ub
                    + rem_cls_sk_ub
                    + sp.aura_skills;
                (c.skills.aura_ele_res(base_aura + max_aura) - c.skills.aura_ele_res(base_aura))
                    .max(0)
            } else {
                0
            };
            let leaf_res = [ctx.leaf.fr, ctx.leaf.lr, ctx.leaf.cr, ctx.leaf.pr];
            for r in 0..4 {
                if !ctx.mask.res_feas[r] {
                    continue;
                }
                let def = ctx.min_res[r] - (leaf_res[r] + acc.res[r]);
                if def > 0 {
                    let extra_s = if r < 3 { salv_ub } else { 0 };
                    let ub_r = sp.res[r].min(eval_sorted_ub(&ctx.order_res[r], g_idx, rem_slots));
                    if ub_r + extra_s < def {
                        return;
                    }
                }
                if ctx.min_res[r] > ctx.caps[r] {
                    return;
                }
            }

            let (cur_inv_str, cur_inv_dex, cur_eff_base_life, ub_total_dex) = if ctx.is_respec {
                let inv_str_cur = (ctx.reqs.0
                    - (c.character.start_str + ctx.gear.str_bonus + acc.str_bonus))
                    .max(0);
                let block_min_dex_ub = if c.min_block > 0 && ctx.has_shield {
                    let hs_bonus_ub = ctx.gear.total_skills()
                        + ctx.gear.def_skill
                        + acc.all_skills
                        + acc.class_skills
                        + acc.action_skills
                        + rem_all_sk_ub
                        + rem_cls_sk_ub
                        + rem_act_sk_ub;
                    let (_, _, hs_block_ub) = compute_holy_shield(
                        ctx.class,
                        true,
                        c.skills.holy_shield_base_lvl(),
                        c.skills.defiance_base_lvl(),
                        hs_bonus_ub,
                    );
                    let sb_ub =
                        (ctx.gear.block_pct + ctx.class.class_block_bonus() + hs_block_ub).max(0);
                    let Some(d) = min_dex_for_block(c.min_block, sb_ub, ctx.clvl) else {
                        return;
                    };
                    d
                } else {
                    0
                };
                let inv_dex_cur = (ctx.reqs.1.max(block_min_dex_ub)
                    - (c.character.start_dex + ctx.gear.dex_bonus + acc.dex_bonus))
                    .max(0);
                let min_inv_str = (inv_str_cur - rem_str_ub).max(0);
                let min_inv_dex = (inv_dex_cur - rem_dex_ub).max(0);
                if min_inv_str + min_inv_dex > c.character.respec_stat_budget {
                    return;
                }
                let cur_inv_vit =
                    (c.character.respec_stat_budget - inv_str_cur - inv_dex_cur).max(0);
                let eff_base = c.character.zero_vit_life + ctx.class.life_per_vit(cur_inv_vit);
                let max_dex =
                    (c.character.start_dex + ctx.gear.dex_bonus + acc.dex_bonus + rem_dex_ub)
                        .max(ctx.reqs.1)
                        .max(ctx.block_max_dex);
                (inv_str_cur, inv_dex_cur, eff_base, max_dex)
            } else {
                if ctx.leaf.str_bonus + acc.str_bonus + rem_str_ub < ctx.reqs.0
                    || ctx.leaf.dex_bonus + acc.dex_bonus + rem_dex_ub < ctx.reqs.1
                {
                    return;
                }
                (
                    0,
                    0,
                    c.character.base_life,
                    ctx.leaf.dex_bonus + acc.dex_bonus + rem_dex_ub,
                )
            };

            let b_cur = f64::from((cur_eff_base_life + ctx.gear.life + acc.life).max(0));
            let m_cur = if c.character.use_bo {
                let bo_lvl = c.character.bo_base_bonus + ctx.all_sk_non_wep + acc.all_skills;
                let bo_pct = 32 + 3 * bo_lvl;
                1.0 + f64::from(bo_pct + ctx.gear.pct_life) / 100.0
            } else {
                1.0 + f64::from(ctx.gear.pct_life) / 100.0
            };
            let m_max = if c.character.use_bo {
                m_cur + 0.03 * f64::from(rem_all_sk_ub)
            } else {
                m_cur
            };
            let vit_life_cur = ctx.class.life_per_vit(ctx.gear.vit + acc.vit);
            let cur_total_dex = if ctx.is_respec {
                (c.character.start_dex + ctx.gear.dex_bonus + acc.dex_bonus)
                    .max(ctx.reqs.1)
                    .max(if c.min_block > 0 && ctx.has_shield {
                        ctx.block_max_dex
                    } else {
                        0
                    })
            } else {
                ctx.leaf.dex_bonus + acc.dex_bonus
            };
            let cur_def_stats = Stats {
                all_skills: ctx.gear.all_skills + acc.all_skills,
                class_skills: ctx.gear.class_skills + acc.class_skills,
                action_skill_bonus: ctx.gear.action_skill_bonus + acc.action_skills,
                dex_bonus: cur_total_dex,
                ..ctx.gear
            };
            let (def_cur, blk_cur) = lk_defense_and_block_ub(cur_def_stats, ctx.has_shield, c);
            let ub_def_stats = Stats {
                all_skills: ctx.gear.all_skills + acc.all_skills + rem_all_sk_ub,
                class_skills: ctx.gear.class_skills + acc.class_skills + rem_cls_sk_ub,
                action_skill_bonus: ctx.gear.action_skill_bonus + acc.action_skills + rem_act_sk_ub,
                dex_bonus: ub_total_dex,
                ..ctx.gear
            };
            let (def_ub, block_ub) = lk_defense_and_block_ub(ub_def_stats, ctx.has_shield, c);
            let base_def_max = f64::from(
                (c.character.base_defense + ctx.gear.defense + ub_total_dex.max(0) / 4).max(0),
            );
            let hs_ub_skills = ub_def_stats.total_skills()
                + ub_def_stats.def_skill
                + if ctx.class == CharClass::Paladin {
                    ub_def_stats.action_skill_bonus
                } else {
                    0
                };
            let (hs_slvl_ub, hs_def_ub, hs_blk_ub) = compute_holy_shield(
                ctx.class,
                ctx.has_shield,
                c.skills.holy_shield_base_lvl(),
                c.skills.defiance_base_lvl(),
                hs_ub_skills,
            );
            let net_def_pct_max = f64::from(
                (100 + crate::eval::skill_defense_pct(
                    ctx.class,
                    ub_def_stats.total_skills(),
                    ub_def_stats.def_skill,
                    hs_slvl_ub,
                    hs_def_ub,
                    ub_def_stats.item_defiance_lvl,
                    c,
                ) + c.character.enemy_def_pct)
                    .max(0),
            );
            let shield_block_max = if ctx.has_shield {
                f64::from((ctx.gear.block_pct + ctx.class.class_block_bonus() + hs_blk_ub).max(0))
            } else {
                0.0
            };
            let has_any_dex_or_sk =
                rem_dex_ub > 0 || rem_all_sk_ub > 0 || rem_cls_sk_ub > 0 || rem_act_sk_ub > 0;
            let hs_cur_skills_node = cur_def_stats.total_skills()
                + cur_def_stats.def_skill
                + if ctx.class == CharClass::Paladin {
                    cur_def_stats.action_skill_bonus
                } else {
                    0
                };
            let hs_block_slope_node = hs_block_max_slope(
                ctx.class,
                ctx.has_shield,
                c.skills.holy_shield_base_lvl(),
                c.skills.defiance_base_lvl(),
                hs_cur_skills_node,
                rem_all_sk_ub + rem_cls_sk_ub + rem_act_sk_ub,
            );
            let _ = ctx.hs_block_per_sk_ub;
            // Exact O(1) suffix 0/1 life-only upper bound once past the dex/sk/str prefix!
            let ehp_ub = if !ctx.is_respec
                && !ctx.has_salv
                && g_idx >= ctx.pure_life_tail_start
                && acc.all_skills == 0
            {
                let row = g_idx - ctx.pure_life_tail_start;
                let slot_i = rem_slots.max(0) as usize;
                let tail_life_sc = ctx.suf_tail_life_dp[row * ctx.tail_stride + slot_i];
                let bo_base = cur_eff_base_life + ctx.gear.life + acc.life;
                let max_life_bo =
                    ((i64::from(bo_base) * i64::from(ctx.base_bo_num) + tail_life_sc + 99) / 100)
                        as i32
                        + ctx.class.life_per_vit(ctx.gear.vit + acc.vit)
                        + ctx.gear.life_per_lvl;
                let (raw_ub, _, _, _) = lk_ehp_and_stun_raw(
                    max_life_bo,
                    ctx.gear.dr_flat.max(0),
                    ctx.leaf.pdr_pct.clamp(0, HARD_MAX_PDR_PCT),
                    def_cur,
                    blk_cur,
                    ctx.leaf.fhr + acc.fhr + rem_fhr_ub,
                    ctx.clvl,
                    ctx.class,
                    ctx.profile,
                );
                lk_ehp_score_from_raw(raw_ub, true)
            } else {
                let ehp_ub_raw = joint_ehp_ub(
                    ctx.group_info,
                    g_idx,
                    rem_slots,
                    b_cur,
                    m_cur,
                    m_max,
                    vit_life_cur,
                    ctx.gear.life_per_lvl,
                    def_cur,
                    def_ub,
                    blk_cur,
                    block_ub,
                    cur_total_dex,
                    ub_total_dex,
                    base_def_max,
                    net_def_pct_max,
                    ctx.def_pct_per_sk_ub,
                    shield_block_max,
                    hs_block_slope_node,
                    ctx.clvl,
                    ctx.has_shield,
                    c.character.use_bo,
                    ctx.is_respec,
                    cur_inv_str,
                    cur_inv_dex,
                    ctx.class,
                    has_any_dex_or_sk,
                    ctx.ehp_const,
                    ctx.profile,
                    &mut ctx.ub_buf,
                );
                lk_ehp_score_from_raw(ehp_ub_raw, true)
            };
            let best_top = ctx.best.score.top3();
            let below_best_ehp = ehp_ub < best_top.0;
            let below_global_ehp = ctx.global_cutoff.is_some_and(|gc| ehp_ub < gc.0);
            if below_best_ehp || below_global_ehp {
                return;
            }
            // Exact dominance memo: if this exact suffix state (same deficits, slots, dex, sk, fhr bp)
            // was already explored with strictly higher life, this path is provably dominated!
            if !ctx.is_respec
                && !ctx.has_salv
                && g_idx >= ctx.pure_life_tail_start
                && g_idx < n
                && acc.all_skills == 0
            {
                let life_key = i64::from(acc.life) * i64::from(ctx.base_bo_num)
                    + i64::from(ctx.class.life_per_vit(acc.vit)) * 100;
                let memo_key = LkMemoKey {
                    g_idx: g_idx as u16,
                    rem_slots: rem_slots as i16,
                    need_fr: if ctx.mask.res_feas[0] {
                        (ctx.min_res[0] - (leaf_res[0] + acc.res[0])).max(0) as i16
                    } else {
                        0
                    },
                    need_lr: if ctx.mask.res_feas[1] {
                        (ctx.min_res[1] - (leaf_res[1] + acc.res[1])).max(0) as i16
                    } else {
                        0
                    },
                    need_cr: if ctx.mask.res_feas[2] {
                        (ctx.min_res[2] - (leaf_res[2] + acc.res[2])).max(0) as i16
                    } else {
                        0
                    },
                    need_pr: if ctx.mask.res_feas[3] {
                        (ctx.min_res[3] - (leaf_res[3] + acc.res[3])).max(0) as i16
                    } else {
                        0
                    },
                    need_frw: if ctx.mask.frw_feas {
                        (c.min_frw - (ctx.leaf.frw + acc.frw)).max(0) as i16
                    } else {
                        0
                    },
                    fhr_bp: if ctx.suf_fhr[g_idx] == 0 {
                        ctx.class.fhr_bp_and_frames(ctx.leaf.fhr + acc.fhr).0 as i16
                    } else {
                        (ctx.leaf.fhr + acc.fhr).min(280) as i16
                    },
                    all_sk: acc.all_skills as i16,
                    cls_sk: acc.class_skills as i16,
                    act_sk: acc.action_skills as i16,
                    dex: acc.dex_bonus as i16,
                    str_b: if ctx.mask.str_matters {
                        acc.str_bonus as i16
                    } else {
                        0
                    },
                };
                if let Some(&prev) = ctx.memo.get(&memo_key)
                    && life_key + 100 <= prev
                {
                    return;
                }
                ctx.memo
                    .entry(memo_key)
                    .and_modify(|v| *v = (*v).max(life_key))
                    .or_insert(life_key);
            }
            // Only evaluate stun LB when EHP can tie best (saves float work on strictly-beating nodes).
            let check_stun_best = ehp_ub == best_top.0;
            let check_stun_global = ctx.global_cutoff.is_some_and(|gc| ehp_ub == gc.0);
            if check_stun_best || check_stun_global {
                let rem_life_ub = f64::from(
                    ctx.group_info[g_idx..]
                        .iter()
                        .map(|gi| gi.max_life * gi.count)
                        .sum::<i32>(),
                );
                let rem_vit_ub = ctx.group_info[g_idx..]
                    .iter()
                    .map(|gi| gi.max_vit * gi.count)
                    .sum::<i32>();
                let respec_bonus = if ctx.is_respec {
                    ctx.class
                        .life_per_vit(rem_str_ub.min(cur_inv_str) + rem_dex_ub.min(cur_inv_dex))
                } else {
                    0
                };
                let life_ub_for_stun = ((b_cur + rem_life_ub + f64::from(respec_bonus)) * m_max)
                    .ceil() as i32
                    + ctx.class.life_per_vit(ctx.gear.vit + acc.vit + rem_vit_ub)
                    + ctx.gear.life_per_lvl;
                let (_, stun_lb_frames, _, _) = lk_ehp_and_stun_raw(
                    life_ub_for_stun,
                    ctx.gear.dr_flat.max(0),
                    ctx.leaf.pdr_pct.clamp(0, HARD_MAX_PDR_PCT),
                    def_ub,
                    block_ub,
                    ctx.leaf.fhr + acc.fhr + rem_fhr_ub,
                    ctx.clvl,
                    ctx.class,
                    ctx.profile,
                );
                let stun_ub = lk_stun_score_from_frames(stun_lb_frames, true);
                if (check_stun_best && stun_ub < best_top.1)
                    || (check_stun_global && ctx.global_cutoff.is_some_and(|gc| stun_ub < gc.1))
                {
                    return;
                }
            }

            let all_feas_met = !ctx.is_respec
                && ctx.leaf.fhr + acc.fhr >= c.min_fhr
                && (!ctx.mask.frw_feas || ctx.leaf.frw + acc.frw >= c.min_frw)
                && (!ctx.mask.mf_feas || ctx.leaf.mf + acc.mf >= c.min_mf)
                && ctx.leaf.str_bonus + acc.str_bonus >= ctx.reqs.0
                && ctx.leaf.dex_bonus + acc.dex_bonus >= ctx.reqs.1
                && (0..4)
                    .all(|r| !ctx.mask.res_feas[r] || leaf_res[r] + acc.res[r] >= ctx.min_res[r])
                && !ctx.has_salv;
            let suf_no_dex_sk_str = g_idx >= ctx.pure_life_tail_start;
            let enter_dp = suf_no_dex_sk_str
                && !ctx.is_respec
                && !ctx.has_salv
                && g_idx < n
                && (g_idx == ctx.pure_life_tail_start || all_feas_met);
            if enter_dp {
                // Exact 0/1 knapsack DP over the remaining pure-life/vit/res/fhr suffix + tie pool.
                // 1) Runs only at `pure_life_tail_start` (exact integer UB) or as soon as all
                //    feasibility deficits are met (exact optimal finish when stun == 0 or no fhr).
                // 2) Uses a flat backpointer array (no per-cell Vec clones).
                let cap = rem_slots.max(0) as usize;
                let bo_num = if c.character.use_bo {
                    100 + 32
                        + 3 * (c.character.bo_base_bonus + ctx.all_sk_non_wep + acc.all_skills)
                        + ctx.gear.pct_life
                } else {
                    100 + ctx.gear.pct_life
                };
                let bo_mana_num = if c.character.use_bo {
                    100 + 32
                        + 3 * (c.character.bo_base_bonus + ctx.all_sk_non_wep + acc.all_skills)
                        + ctx.gear.pct_mana
                } else {
                    100 + ctx.gear.pct_mana
                };
                let pr_headroom = if ctx.mask.tie_pr {
                    (ctx.caps[3] - (leaf_res[3] + acc.res[3])).max(0)
                } else {
                    0
                };
                // Key: (scaled_life_bo_100, scaled_mana_bo_100, pr_capped, frw_tie)
                type DpVal = (i64, i64, i32, i32);
                let stride = cap + 1;
                let mut dp: Vec<DpVal> = vec![(0, 0, 0, 0); stride];
                // Track item choices via a small linked list in `nodes` (0 = none).
                let mut nodes: Vec<(usize, u32)> = vec![(usize::MAX, 0)];
                let mut head: Vec<u32> = vec![0; stride];

                let apply_item = |dp: &mut [DpVal],
                                  nodes: &mut Vec<(usize, u32)>,
                                  head: &mut [u32],
                                  ch_idx: usize,
                                  ch: &CharmSpec| {
                    let sz = ch.size as usize;
                    if sz == 0 || sz > cap {
                        return;
                    }
                    let life_sc = i64::from(ch.life) * i64::from(bo_num)
                        + i64::from(ctx.class.life_per_vit(ch.vit)) * 100;
                    let mana_sc = i64::from(ch.mana) * i64::from(bo_mana_num)
                        + i64::from(ctx.class.mana_per_ene(ch.ene)) * 100;
                    let val: DpVal = (
                        life_sc,
                        mana_sc,
                        if pr_headroom > 0 {
                            ch.pr.max(0).min(pr_headroom)
                        } else {
                            0
                        },
                        ch.frw.max(0),
                    );
                    if val == (0, 0, 0, 0) {
                        return;
                    }
                    for s in (sz..=cap).rev() {
                        let p = dp[s - sz];
                        let cand = (
                            p.0 + val.0,
                            p.1 + val.1,
                            (p.2 + val.2).min(pr_headroom),
                            p.3 + val.3,
                        );
                        if cand > dp[s] {
                            dp[s] = cand;
                            let id = nodes.len() as u32;
                            nodes.push((ch_idx, head[s - sz]));
                            head[s] = id;
                        }
                    }
                };
                for g in &ctx.groups[g_idx..] {
                    match g {
                        CharmGroup::Unique { options, .. } => {
                            let snap_dp = dp.clone();
                            let snap_head = head.clone();
                            for &opt_i in options {
                                let ch = ctx.pool[opt_i];
                                let sz = ch.size as usize;
                                if sz == 0 || sz > cap {
                                    continue;
                                }
                                let life_sc = i64::from(ch.life) * i64::from(bo_num)
                                    + i64::from(ctx.class.life_per_vit(ch.vit)) * 100;
                                let mana_sc = i64::from(ch.mana) * i64::from(bo_mana_num)
                                    + i64::from(ctx.class.mana_per_ene(ch.ene)) * 100;
                                let val: DpVal = (
                                    life_sc,
                                    mana_sc,
                                    if pr_headroom > 0 {
                                        ch.pr.max(0).min(pr_headroom)
                                    } else {
                                        0
                                    },
                                    ch.frw.max(0),
                                );
                                for s in sz..=cap {
                                    let p = snap_dp[s - sz];
                                    let cand = (
                                        p.0 + val.0,
                                        p.1 + val.1,
                                        (p.2 + val.2).min(pr_headroom),
                                        p.3 + val.3,
                                    );
                                    if cand > dp[s] {
                                        dp[s] = cand;
                                        let id = nodes.len() as u32;
                                        nodes.push((opt_i, snap_head[s - sz]));
                                        head[s] = id;
                                    }
                                }
                            }
                        }
                        CharmGroup::Multi { members, .. } => {
                            for &m_i in members {
                                apply_item(&mut dp, &mut nodes, &mut head, m_i, ctx.pool[m_i]);
                            }
                        }
                    }
                }
                for &t_i in ctx.tie_pool {
                    apply_item(&mut dp, &mut nodes, &mut head, t_i, ctx.pool[t_i]);
                }
                if let Some((best_s, &best_val)) = dp.iter().enumerate().max_by_key(|(_, v)| *v) {
                    // Exact 0/1 integer upper bound on life_bo reachable from this node.
                    let bo_base = cur_eff_base_life + ctx.gear.life + acc.life;
                    let dp_max_life_bo =
                        ((i64::from(bo_base) * i64::from(bo_num) + best_val.0 + 99) / 100) as i32
                            + ctx.class.life_per_vit(ctx.gear.vit + acc.vit)
                            + ctx.gear.life_per_lvl;
                    let (dp_ehp_ub_raw, _, _, _) = lk_ehp_and_stun_raw(
                        dp_max_life_bo,
                        ctx.gear.dr_flat.max(0),
                        ctx.leaf.pdr_pct.clamp(0, HARD_MAX_PDR_PCT),
                        def_cur,
                        blk_cur,
                        ctx.leaf.fhr + acc.fhr + rem_fhr_ub,
                        ctx.clvl,
                        ctx.class,
                        ctx.profile,
                    );
                    let dp_ehp_ub = lk_ehp_score_from_raw(dp_ehp_ub_raw, true);
                    if dp_ehp_ub < best_top.0
                        || ctx.global_cutoff.is_some_and(|gc| dp_ehp_ub < gc.0)
                    {
                        return;
                    }
                    let mut picked: Vec<&'a CharmSpec> =
                        ctx.cur_idxs.iter().map(|&i| ctx.pool[i]).collect();
                    let mut cur_id = head[best_s];
                    while cur_id != 0 {
                        let (ch_i, prev) = nodes[cur_id as usize];
                        picked.push(ctx.pool[ch_i]);
                        cur_id = prev;
                    }
                    let sum = eval_build_summary_with_reqs(
                        ctx.gear,
                        ctx.all_sk_non_wep,
                        ctx.hw,
                        ctx.has_shield,
                        &picked,
                        ctx.reqs,
                        c,
                    );
                    let dp_feasible = sum.respec_feasible
                        && sum.block_pct >= c.min_block
                        && (c.allow_mf || sum.mf == 0)
                        && sum.fcr >= c.min_fcr
                        && sum.fhr >= c.min_fhr
                        && sum.frw >= c.min_frw
                        && sum.mf >= c.min_mf
                        && sum.fr >= c.min_fr
                        && sum.lr >= c.min_lr
                        && sum.cr >= c.min_cr
                        && sum.pr >= c.effective_min_pr()
                        && (c.min_dps <= 0 || sum.dps >= f64::from(c.min_dps));
                    if dp_feasible {
                        let mut sc = score_eval_summary(&sum, c);
                        sc.locality = ctx.best.score.locality;
                        if sc > ctx.best.score {
                            ctx.best.charms = picked;
                            ctx.best.sum = sum;
                            ctx.best.score = sc;
                        }
                        if all_feas_met && (ctx.suf_fhr[g_idx] == 0 || sc.secondary == 1_000_000) {
                            return;
                        }
                    }
                }
                if all_feas_met && ctx.suf_fhr[g_idx] == 0 {
                    return;
                }
            }

            if g_idx == n || rem_slots == 0 {
                let mut picked: Vec<&'a CharmSpec> =
                    ctx.cur_idxs.iter().map(|&i| ctx.pool[i]).collect();
                if rem_slots > 0 && !ctx.tie_pool.is_empty() {
                    let bo_mana_num = if c.character.use_bo {
                        100 + 32
                            + 3 * (c.character.bo_base_bonus + ctx.all_sk_non_wep + acc.all_skills)
                            + ctx.gear.pct_mana
                    } else {
                        100 + ctx.gear.pct_mana
                    };
                    let pr_headroom = if ctx.mask.tie_pr {
                        (ctx.caps[3] - (leaf_res[3] + acc.res[3])).max(0)
                    } else {
                        0
                    };
                    fill_tie_pool(
                        ctx.tie_pool,
                        ctx.pool,
                        rem_slots,
                        ctx.class,
                        bo_mana_num,
                        pr_headroom,
                        &mut picked,
                    );
                }
                let sum = eval_build_summary_with_reqs(
                    ctx.gear,
                    ctx.all_sk_non_wep,
                    ctx.hw,
                    ctx.has_shield,
                    &picked,
                    ctx.reqs,
                    c,
                );
                if !sum.respec_feasible
                    || sum.block_pct < c.min_block
                    || (!c.allow_mf && sum.mf > 0)
                    || sum.fcr < c.min_fcr
                    || sum.fhr < c.min_fhr
                    || sum.frw < c.min_frw
                    || sum.mf < c.min_mf
                    || sum.fr < c.min_fr
                    || sum.lr < c.min_lr
                    || sum.cr < c.min_cr
                    || sum.pr < c.effective_min_pr()
                    || (c.min_dps > 0 && sum.dps < f64::from(c.min_dps))
                {
                    return;
                }
                let mut sc = score_eval_summary(&sum, c);
                sc.locality = ctx.best.score.locality;
                if sc > ctx.best.score {
                    ctx.best.charms = picked;
                    ctx.best.sum = sum;
                    ctx.best.score = sc;
                }
                return;
            }

            let info = ctx.group_info[g_idx];
            match &ctx.groups[g_idx] {
                CharmGroup::Unique { options, .. } => {
                    let try_zero_first =
                        info.max_life == 0 && info.max_vit == 0 && info.max_all_sk == 0;
                    if try_zero_first {
                        dfs(ctx, g_idx + 1, rem_slots, acc);
                    }
                    for &opt_i in options {
                        let ch = ctx.pool[opt_i];
                        if ch.size <= rem_slots {
                            ctx.cur_idxs.push(opt_i);
                            dfs(
                                ctx,
                                g_idx + 1,
                                rem_slots - ch.size,
                                acc.add_charm(ch, 1, ctx.mask),
                            );
                            ctx.cur_idxs.pop();
                        }
                    }
                    if !try_zero_first {
                        dfs(ctx, g_idx + 1, rem_slots, acc);
                    }
                }
                CharmGroup::Multi {
                    members,
                    size,
                    stats,
                } => {
                    let max_k = ((rem_slots / *size).min(members.len() as i32)).max(0);
                    let max_useful = if info.has_ehp_or_stun {
                        max_k
                    } else {
                        // Pure feasibility charm: cap at maximum stack count needed for any deficit.
                        let mut cap = 0i32;
                        for r in 0..4 {
                            if ctx.mask.res_feas[r] && stats.res[r] > 0 {
                                let def = (ctx.min_res[r] - (leaf_res[r] + acc.res[r])).max(0);
                                if def > 0 {
                                    cap = cap.max((def + stats.res[r] - 1) / stats.res[r]);
                                }
                            }
                        }
                        if ctx.mask.frw_feas && stats.frw > 0 {
                            let def = (c.min_frw - (ctx.leaf.frw + acc.frw)).max(0);
                            if def > 0 {
                                cap = cap.max((def + stats.frw - 1) / stats.frw);
                            }
                        }
                        if ctx.mask.mf_feas && stats.mf > 0 {
                            let def = (c.min_mf - (ctx.leaf.mf + acc.mf)).max(0);
                            if def > 0 {
                                cap = cap.max((def + stats.mf - 1) / stats.mf);
                            }
                        }
                        if ctx.mask.aura_sk && stats.aura_skills > 0 {
                            cap = max_k;
                        }
                        cap.min(max_k)
                    };
                    let try_zero_first =
                        info.max_life == 0 && info.max_vit == 0 && info.max_all_sk == 0;
                    if try_zero_first {
                        dfs(ctx, g_idx + 1, rem_slots, acc);
                    }
                    let rep = ctx.pool[members[0]];
                    for k in (1..=max_useful).rev() {
                        let ku = k as usize;
                        ctx.cur_idxs.extend_from_slice(&members[..ku]);
                        dfs(
                            ctx,
                            g_idx + 1,
                            rem_slots - k * *size,
                            acc.add_charm(rep, k, ctx.mask),
                        );
                        let new_len = ctx.cur_idxs.len() - ku;
                        ctx.cur_idxs.truncate(new_len);
                    }
                    if !try_zero_first {
                        dfs(ctx, g_idx + 1, rem_slots, acc);
                    }
                }
            }
        }

        let mut ctx = LeafCtx {
            groups: &groups,
            group_info: &group_info,
            suf_pos: &suf_pos,
            suf_all_skills: &suf_all_skills,
            suf_class_skills: &suf_class_skills,
            suf_action_skills: &suf_action_skills,
            suf_fhr: &suf_fhr,
            suf_str: &suf_str,
            suf_dex: &suf_dex,
            suf_frw: &suf_frw,
            suf_mf: &suf_mf,
            order_all_skills: &order_all_skills,
            order_class_skills: &order_class_skills,
            order_action_skills: &order_action_skills,
            order_fhr: &order_fhr,
            order_str: &order_str,
            order_dex: &order_dex,
            order_res: &order_res,
            order_frw: &order_frw,
            suf_tail_life_dp: &suf_tail_life_dp,
            tail_stride: stride,
            base_bo_num,
            pure_life_tail_start,
            tie_pool: &tie_pool,
            memo: FastHashMap::default(),
            pool: &self.pool,
            c,
            profile,
            ehp_const: &ehp_const,
            def_pct_per_sk_ub,
            hs_block_per_sk_ub,
            class,
            clvl,
            is_respec,
            has_shield,
            has_salv,
            mask,
            gear,
            all_sk_non_wep: input.all_sk_non_wep,
            hw: input.hw,
            leaf,
            reqs,
            caps,
            min_res,
            block_max_dex,
            global_cutoff: input.cutoff,
            best,
            cur_idxs: Vec::new(),
            ub_buf: Vec::with_capacity(groups.len()),
        };
        dfs(&mut ctx, 0, max_slots, LkAcc::default());
    }
}
