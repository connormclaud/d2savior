//! Socket variant synthesis (runewords, gem/rune/jewel fillers) and Pareto pruning.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use d2savior_core::enums::ItemQuality;
use d2savior_core::models::RuneWordInfo;
use d2savior_core::property_list::ParsedProperty;
use d2savior_core::resolver::GameDataResolver;
use engine::ItemSpec;

use crate::cube::plan_runeword_cube_up;
use crate::extract::{
    ExtractEnv, ExtractedSpec, GlobalSetCache, ItemToSpecOptions, has_eth_safe_prop, item_to_spec,
};
use crate::extract_props::ExtractionContext;
use crate::skill_tables::SkillFormulas;
use crate::socket_candidates::{CandidateItem, SocketableKind, SocketableOption};

const MAX_MIXED_SOCKETS: usize = 3;
const MAX_MIXED_BASIS: usize = 24;
const MAX_COMBO_FRONTIER: usize = 32;
const NUM_COMPARE_STATS: usize = 76;

/// Kind of synthesized socket variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SocketVariantKind {
    Socket,
    Runeword,
    Standalone,
}

/// Structured segment of a socket variant action label for semantic coloring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SocketActionPart {
    Runeword {
        name: String,
        runes: String,
    },
    Socketable {
        qty: usize,
        label: String,
        loc: String,
        kind: SocketableKind,
    },
}

/// A concrete post-Larzuk or filled-socket item + socket filler or runeword [`ItemSpec`].
#[derive(Debug, Clone)]
pub struct SocketCandidateVariant {
    pub item_name: String,
    pub item_loc: String,
    pub slot: &'static str,
    pub kind: SocketVariantKind,
    pub action_label: String,
    pub action_parts: Vec<SocketActionPart>,
    pub sockets_range: (u8, u8),
    pub owned: bool,
    pub missing_runes: Vec<String>,
    pub cube_note: Option<String>,
    pub spec: ItemSpec,
    pub total_sockets: u8,
}

impl SocketCandidateVariant {
    /// 3-tier availability rank: `2` = directly owned, `1` = cube-required, `0` = theoretical.
    #[must_use]
    pub const fn availability_rank(&self) -> u8 {
        if !self.owned {
            0
        } else if self.cube_note.is_some() {
            1
        } else {
            2
        }
    }
}

/// Shared context passed through variant synthesis functions.
pub struct VariantBuildEnv<'a> {
    pub formulas: &'a SkillFormulas,
    pub ctx: &'a ExtractionContext,
    pub set_group_ids: &'a mut HashMap<String, engine::SetId>,
    pub global_set_cache: &'a mut GlobalSetCache,
    pub ignore_reqs: bool,
}

#[derive(Debug, Clone)]
struct SocketBasis<'a> {
    option: &'a SocketableOption,
    props: Vec<ParsedProperty>,
    usable: usize,
}

const fn spec_stat_vec(spec: &ItemSpec) -> [i32; NUM_COMPARE_STATS] {
    let s = &spec.stats;
    [
        s.all_skills,
        s.class_skills,
        s.full_class_skills,
        s.blizz_skills,
        s.cm_skills,
        s.primary_skill,
        s.action_skill_bonus,
        s.aura_skill_bonus,
        s.off_ed,
        s.flat_phys_2x.raw(),
        s.flat_fire_2x.raw(),
        s.flat_elem_2x.raw(),
        s.cold_dmg_pct,
        s.cold_pierce,
        s.ds,
        s.cs_oskill,
        s.ow,
        s.ed_demon,
        s.ed_undead,
        s.psn_dps_2x.raw(),
        s.pierce,
        s.ctc_static_pct,
        s.ctc_venom_dps_2x.raw(),
        s.ctc_decrep_pct,
        s.ctc_curse_overwrite_penalty,
        s.ctc_lifetap_pct,
        s.ctc_orb_dmg_2x.raw(),
        s.ar,
        s.ar_pct,
        s.itd,
        s.target_def_pct,
        s.item_conv_def_pct,
        s.fcr,
        s.fhr,
        s.frw,
        s.ias,
        s.cb,
        s.cbf,
        s.slow_target_pct,
        s.pdr_pct,
        s.clr_pct,
        s.life_leech,
        s.fr,
        s.lr,
        s.cr,
        s.pr,
        s.max_fr,
        s.max_lr,
        s.max_cr,
        s.max_pr,
        s.mf,
        s.life,
        s.mana,
        s.life_per_lvl,
        s.mana_per_lvl,
        s.vit,
        s.ene,
        s.pct_life,
        s.pct_mana,
        s.mdr,
        s.dr_flat,
        s.fire_abs_pct,
        s.light_abs_pct,
        s.light_abs_flat,
        s.cold_abs_pct,
        s.cold_abs_flat,
        s.str_bonus,
        s.dex_bonus,
        s.defense,
        s.block_pct,
        s.fbr,
        s.def_skill,
        s.item_defiance_lvl,
        s.belt_slots,
        spec.wep_phys_2x.raw(),
        spec.splash_fire_2x.raw(),
    ]
}

struct PreparedEntry<T> {
    payload: T,
    variant: SocketCandidateVariant,
    cap: usize,
    exclusion_flags: u8,
    gear_flags: u32,
    aura_mask: u32,
    pvec: Vec<i32>,
    reqs: (i32, i32),
    vsum: i64,
    mask: u128,
}

impl<T> PreparedEntry<T> {
    fn dominates(&self, other: &Self) -> bool {
        if self.vsum < other.vsum || (self.mask & other.mask) != other.mask {
            return false;
        }
        if self.reqs.0 > other.reqs.0 || self.reqs.1 > other.reqs.1 {
            return false;
        }
        if (self.gear_flags & other.gear_flags) != other.gear_flags
            || (self.aura_mask & other.aura_mask) != other.aura_mask
        {
            return false;
        }
        if self.pvec == other.pvec
            && self.reqs == other.reqs
            && self.gear_flags == other.gear_flags
            && self.aura_mask == other.aura_mask
        {
            return false;
        }
        self.pvec
            .iter()
            .zip(other.pvec.iter())
            .all(|(&x, &y)| x >= y)
    }
}

fn pareto_prune_entries<T>(
    entries: Vec<(T, SocketCandidateVariant, usize)>,
) -> Vec<(T, SocketCandidateVariant)> {
    const {
        assert!(NUM_COMPARE_STATS <= u128::BITS as usize);
    }
    if entries.len() <= 1 {
        return entries.into_iter().map(|(p, v, _)| (p, v)).collect();
    }

    let raw_vecs: Vec<[i32; NUM_COMPARE_STATS]> = entries
        .iter()
        .map(|(_, v, _)| spec_stat_vec(&v.spec))
        .collect();
    let mut active_cols: Vec<usize> = Vec::new();
    let mut col_mins: Vec<i32> = Vec::new();
    for col in 0..NUM_COMPARE_STATS {
        let first = raw_vecs[0][col];
        let mut cmin = first;
        let mut varies = false;
        for vec in &raw_vecs {
            let val = vec[col];
            if val != first {
                varies = true;
            }
            if val < cmin {
                cmin = val;
            }
        }
        if varies {
            active_cols.push(col);
            col_mins.push(cmin);
        }
    }

    let mut prepared: Vec<PreparedEntry<T>> = entries
        .into_iter()
        .zip(raw_vecs)
        .map(|((payload, variant, cap), full_vec)| {
            let pvec: Vec<i32> = active_cols.iter().map(|&c| full_vec[c]).collect();
            let vsum: i64 = pvec.iter().map(|&x| i64::from(x)).sum();
            let mut mask = 0u128;
            for (bit, (&val, &cmin)) in pvec.iter().zip(col_mins.iter()).enumerate() {
                if val > cmin {
                    mask |= 1u128 << bit;
                }
            }
            let exclusion_flags = variant.spec.exclusion_flags();
            let gear_flags = variant.spec.stats.gear_flags;
            let aura_mask = variant.spec.stats.aura_mask;
            let reqs = (variant.spec.req_str, variant.spec.req_dex);
            PreparedEntry {
                payload,
                variant,
                cap,
                exclusion_flags,
                gear_flags,
                aura_mask,
                pvec,
                reqs,
                vsum,
                mask,
            }
        })
        .collect();

    prepared.sort_by(|a, b| {
        b.variant
            .availability_rank()
            .cmp(&a.variant.availability_rank())
            .then_with(|| b.cap.cmp(&a.cap))
            .then_with(|| a.reqs.0.cmp(&b.reqs.0))
            .then_with(|| a.reqs.1.cmp(&b.reqs.1))
            .then_with(|| b.vsum.cmp(&a.vsum))
    });

    type IdenticalSig = (u8, u32, u32, Vec<i32>, i32, i32, usize);
    let mut buckets: BTreeMap<u8, Vec<PreparedEntry<T>>> = BTreeMap::new();
    let mut seen_identical: HashSet<IdenticalSig> = HashSet::new();

    for entry in prepared {
        let sig = (
            entry.exclusion_flags,
            entry.gear_flags,
            entry.aura_mask,
            entry.pvec.clone(),
            entry.reqs.0,
            entry.reqs.1,
            entry.cap,
        );
        if !seen_identical.insert(sig) {
            continue;
        }
        let bucket = buckets.entry(entry.exclusion_flags).or_default();
        let dominated = bucket.iter().any(|k| {
            (k.dominates(&entry)
                || (k.pvec == entry.pvec
                    && k.reqs == entry.reqs
                    && (k.gear_flags & entry.gear_flags) == entry.gear_flags
                    && (k.aura_mask & entry.aura_mask) == entry.aura_mask))
                && k.variant.availability_rank() >= entry.variant.availability_rank()
                && k.cap >= entry.cap
        });
        if dominated {
            continue;
        }
        bucket.retain(|k| {
            !(entry.dominates(k)
                && entry.variant.availability_rank() >= k.variant.availability_rank()
                && entry.cap >= k.cap)
        });
        bucket.push(entry);
    }

    buckets
        .into_values()
        .flatten()
        .map(|e| (e.payload, e.variant))
        .collect()
}

/// Prune strictly dominated variants, keeping owned options ahead of theoretical ties.
#[must_use]
pub fn pareto_prune_variants(variants: Vec<SocketCandidateVariant>) -> Vec<SocketCandidateVariant> {
    pareto_prune_entries(variants.into_iter().map(|v| ((), v, 0)).collect())
        .into_iter()
        .map(|((), v)| v)
        .collect()
}

fn pick_best_indices(
    frontier_1: &[(SocketBasis<'_>, SocketCandidateVariant)],
    values: &[i32],
    floor: i32,
) -> Vec<usize> {
    let mut picks = Vec::new();
    for owned_only in [true, false] {
        let mut best_idx: Option<usize> = None;
        let mut best_val = floor;
        for (i, (_, v)) in frontier_1.iter().enumerate() {
            if owned_only && !v.owned {
                continue;
            }
            let val = values[i];
            if val > best_val {
                best_val = val;
                best_idx = Some(i);
            }
        }
        if let Some(idx) = best_idx {
            picks.push(idx);
        }
    }
    picks
}

fn select_mixed_basis<'a>(
    frontier_1: &[(SocketBasis<'a>, SocketCandidateVariant)],
    limit: usize,
) -> Vec<SocketBasis<'a>> {
    if frontier_1.len() <= limit {
        return frontier_1.iter().map(|(b, _)| b.clone()).collect();
    }

    let vecs: Vec<[i32; NUM_COMPARE_STATS]> = frontier_1
        .iter()
        .map(|(_, v)| spec_stat_vec(&v.spec))
        .collect();
    let mut chosen: Vec<usize> = Vec::with_capacity(limit);
    let mut chosen_set: HashSet<usize> = HashSet::with_capacity(limit);

    let mut add = |idx: usize| {
        if chosen.len() < limit && chosen_set.insert(idx) {
            chosen.push(idx);
        }
    };

    for col in 0..NUM_COMPARE_STATS {
        let vals: Vec<i32> = vecs.iter().map(|v| v[col]).collect();
        let cmin = vals.iter().copied().min().unwrap_or(0);
        let cmax = vals.iter().copied().max().unwrap_or(0);
        if cmax > cmin {
            for idx in pick_best_indices(frontier_1, &vals, cmin) {
                add(idx);
            }
        }
    }

    let neg_reqs: Vec<i32> = frontier_1
        .iter()
        .map(|(_, v)| -(v.spec.req_str + v.spec.req_dex))
        .collect();
    let res_sums: Vec<i32> = frontier_1
        .iter()
        .map(|(_, v)| v.spec.stats.fr + v.spec.stats.lr + v.spec.stats.cr + v.spec.stats.pr)
        .collect();
    for vals in [&neg_reqs, &res_sums] {
        let floor = vals.iter().copied().min().unwrap_or(0).saturating_sub(1);
        for idx in pick_best_indices(frontier_1, vals, floor) {
            add(idx);
        }
    }

    let all_flags = frontier_1
        .iter()
        .fold(0u32, |acc, (_, v)| acc | v.spec.stats.gear_flags);
    let mut rem_flags = all_flags;
    while rem_flags != 0 {
        let bit = rem_flags.isolate_lowest_one();
        rem_flags &= rem_flags - 1;
        let vals: Vec<i32> = frontier_1
            .iter()
            .map(|(_, v)| i32::from((v.spec.stats.gear_flags & bit) != 0))
            .collect();
        for idx in pick_best_indices(frontier_1, &vals, 0) {
            add(idx);
        }
    }

    if chosen.len() < limit {
        let mut order: Vec<usize> = (0..frontier_1.len()).collect();
        order.sort_by(|&a, &b| {
            (!frontier_1[a].1.owned)
                .cmp(&(!frontier_1[b].1.owned))
                .then_with(|| {
                    frontier_1[a]
                        .0
                        .option
                        .is_jewel
                        .cmp(&frontier_1[b].0.option.is_jewel)
                })
                .then_with(|| frontier_1[b].0.usable.cmp(&frontier_1[a].0.usable))
        });
        for i in order {
            if chosen.len() >= limit {
                break;
            }
            if chosen_set.insert(i) {
                chosen.push(i);
            }
        }
    }

    chosen
        .into_iter()
        .map(|i| frontier_1[i].0.clone())
        .collect()
}

fn runeword_matches_item(
    rw: &RuneWordInfo,
    item_type: &str,
    target_sockets: usize,
    resolver: &GameDataResolver<'_>,
) -> bool {
    if rw.rune_codes.len() != target_sockets || rw.itypes.is_empty() {
        return false;
    }
    if !rw
        .itypes
        .iter()
        .any(|it_code| resolver.is_descendant(item_type, it_code))
    {
        return false;
    }
    !rw.etypes
        .iter()
        .any(|et_code| resolver.is_descendant(item_type, et_code))
}

fn format_missing_rune(name: &str, deficit: usize) -> String {
    if deficit > 1 {
        format!("{name} x {deficit}")
    } else {
        name.to_owned()
    }
}

/// Synthesize and Pareto-prune runeword variants for an unsocketed base item.
#[must_use]
pub fn build_runeword_variants(
    cand: &CandidateItem<'_>,
    rune_counts: &HashMap<String, usize>,
    gem_counts: &HashMap<String, usize>,
    theoretical: bool,
    env: &mut VariantBuildEnv<'_>,
) -> Vec<SocketCandidateVariant> {
    let ver_res = &cand.resolver;
    let code = cand.item.code_str();
    let Some(item_info) = ver_res.data().get_item(code.trim()) else {
        return Vec::new();
    };
    let raw_type = item_info.item_class.trim();
    if raw_type.is_empty() {
        return Vec::new();
    }
    let item_type = raw_type.to_ascii_lowercase();
    let target_sockets = usize::from(cand.sockets_range.1);
    let mut variants: Vec<SocketCandidateVariant> = Vec::new();

    for rw in &ver_res.data().active_runewords {
        if !runeword_matches_item(rw, &item_type, target_sockets, ver_res) {
            continue;
        }

        // Preserve first-appearance order of rune codes (matching Python Counter).
        let mut req_order: Vec<(&str, usize)> = Vec::new();
        for rc in &rw.rune_codes {
            if let Some((_, cnt)) = req_order.iter_mut().find(|(k, _)| *k == rc.as_str()) {
                *cnt += 1;
            } else {
                req_order.push((rc.as_str(), 1));
            }
        }

        let rw_lvlreq = rw
            .rune_codes
            .iter()
            .map(|rc| {
                ver_res
                    .data()
                    .get_item(rc.as_str())
                    .map_or(0, |info| info.levelreq)
            })
            .max()
            .unwrap_or(0);
        if rw_lvlreq > env.ctx.char_level {
            continue;
        }

        let missing: Vec<String> = req_order
            .iter()
            .filter_map(|&(rc, needed)| {
                let owned_cnt = rune_counts.get(rc).copied().unwrap_or(0);
                (owned_cnt < needed).then(|| {
                    let name = ver_res.get_localized_rune_short_name(rc);
                    format_missing_rune(name, needed - owned_cnt)
                })
            })
            .collect();
        let has_runes = missing.is_empty();
        let cube_plan = if has_runes {
            None
        } else {
            plan_runeword_cube_up(&req_order, rune_counts, gem_counts)
        };
        let runes_available = has_runes || cube_plan.is_some();
        if !runes_available && !theoretical {
            continue;
        }
        let owned = !cand.is_theoretical_base && runes_available;

        let mut extra_props: Vec<ParsedProperty> = Vec::new();
        for m in &rw.mods {
            extra_props.extend(ver_res.set_mod_to_properties(m));
        }
        for rc in &rw.rune_codes {
            extra_props.extend(ver_res.get_socket_properties_for_code(Some(code.as_ref()), rc));
        }
        if cand.is_theoretical_base
            && cand.item.is_ethereal()
            && !env.ctx.is_merc()
            && !item_info.nodurability
            && !has_eth_safe_prop(&extra_props)
        {
            continue;
        }

        let loc_rw = ver_res.get_localized_runeword_name(rw.runeword_id);
        let rw_name = if loc_rw.is_empty() {
            rw.name.as_str()
        } else {
            loc_rw
        };
        let rune_short: String = rw
            .rune_codes
            .iter()
            .map(|rc| ver_res.get_localized_rune_short_name(rc))
            .collect::<Vec<_>>()
            .join("+");
        let variant_name = format!("{rw_name} ({}) [{rune_short}]", cand.base_name);

        let item_opts = ItemToSpecOptions {
            skip_useful_check: true,
            extra_props: &extra_props,
            extra_levelreq: rw_lvlreq,
            name_override: Some(&variant_name),
            ignore_reqs: env.ignore_reqs,
            ..ItemToSpecOptions::default()
        };
        let extract_env = ExtractEnv {
            resolver: ver_res,
            formulas: env.formulas,
            version: cand.version,
            ctx: env.ctx,
        };
        let Some(ExtractedSpec::Item(spec)) = item_to_spec(
            cand.item,
            &cand.loc,
            &extract_env,
            Some(env.set_group_ids),
            Some(env.global_set_cache),
            &item_opts,
        ) else {
            continue;
        };

        let missing_runes = if cube_plan.is_some() {
            Vec::new()
        } else {
            missing
        };
        let cube_note = cube_plan.map(|p| p.format(ver_res));

        variants.push(SocketCandidateVariant {
            item_name: cand.base_name.clone(),
            item_loc: cand.loc.clone(),
            slot: cand.slot,
            kind: SocketVariantKind::Runeword,
            action_label: format!("{rw_name} ({rune_short})"),
            action_parts: vec![SocketActionPart::Runeword {
                name: rw_name.to_owned(),
                runes: rune_short,
            }],
            sockets_range: cand.sockets_range,
            owned,
            missing_runes,
            cube_note,
            spec: *spec,
            total_sockets: cand.total_sockets,
        });
    }

    pareto_prune_variants(variants)
}

fn format_combo_labels(parts: &[(&SocketableOption, usize)]) -> (String, String) {
    let mut short_parts = Vec::with_capacity(parts.len());
    let mut action_parts = Vec::with_capacity(parts.len());
    for &(opt, qty) in parts {
        let prefix = if qty > 1 {
            format!("{qty}x ")
        } else {
            String::new()
        };
        if opt.loc.is_empty() {
            let lbl = format!("{prefix}{}", opt.label);
            short_parts.push(lbl.clone());
            action_parts.push(lbl);
        } else {
            short_parts.push(format!("{prefix}{}", opt.label));
            action_parts.push(format!("{prefix}{} [{}]", opt.label, opt.loc));
        }
    }
    (short_parts.join(" + "), action_parts.join(" + "))
}

fn synthesize_combo_variant(
    cand: &CandidateItem<'_>,
    combo_parts: &[(&SocketBasis<'_>, usize)],
    env: &mut VariantBuildEnv<'_>,
    base_vec: Option<&[i32; NUM_COMPARE_STATS]>,
    base_reqs: Option<(i32, i32)>,
) -> Option<SocketCandidateVariant> {
    let mut extra_props: Vec<ParsedProperty> = cand.extra_props.to_vec();
    let mut extra_levelreq = 0i32;
    let mut label_parts: Vec<(&SocketableOption, usize)> = Vec::with_capacity(combo_parts.len());
    for &(basis, qty) in combo_parts {
        extra_levelreq = extra_levelreq.max(basis.option.levelreq);
        label_parts.push((basis.option, qty));
        for _ in 0..qty {
            extra_props.extend_from_slice(&basis.props);
        }
    }

    let (short_lbl, action_lbl) = format_combo_labels(&label_parts);
    let variant_name = format!("{} [+{short_lbl}]", cand.base_name);

    let item_opts = ItemToSpecOptions {
        skip_useful_check: true,
        extra_props: &extra_props,
        extra_levelreq,
        name_override: Some(&variant_name),
        ignore_reqs: env.ignore_reqs,
        ..ItemToSpecOptions::default()
    };
    let extract_env = ExtractEnv {
        resolver: &cand.resolver,
        formulas: env.formulas,
        version: cand.version,
        ctx: env.ctx,
    };
    let Some(ExtractedSpec::Item(spec)) = item_to_spec(
        cand.item,
        &cand.loc,
        &extract_env,
        Some(env.set_group_ids),
        Some(env.global_set_cache),
        &item_opts,
    ) else {
        return None;
    };

    if let (Some(bvec), Some(breqs), Some(base_spec)) =
        (base_vec, base_reqs, cand.base_spec.as_ref())
        && spec_stat_vec(&spec) == *bvec
        && (spec.req_str, spec.req_dex) == breqs
        && spec.stats.gear_flags == base_spec.stats.gear_flags
        && spec.stats.aura_mask == base_spec.stats.aura_mask
    {
        return None;
    }

    let owned = !cand.is_theoretical_unique
        && combo_parts
            .iter()
            .all(|&(basis, qty)| qty <= basis.option.count);
    let action_parts = label_parts
        .iter()
        .map(|&(opt, qty)| SocketActionPart::Socketable {
            qty,
            label: opt.label.clone(),
            loc: opt.loc.clone(),
            kind: opt.kind,
        })
        .collect();
    Some(SocketCandidateVariant {
        item_name: cand.base_name.clone(),
        item_loc: cand.loc.clone(),
        slot: cand.slot,
        kind: SocketVariantKind::Socket,
        action_label: action_lbl,
        action_parts,
        sockets_range: cand.sockets_range,
        owned,
        missing_runes: Vec::new(),
        cube_note: None,
        spec: *spec,
        total_sockets: cand.total_sockets,
    })
}

type ComboSpec = Vec<(usize, usize)>;

fn expand_mixed_socket_combos(
    cand: &CandidateItem<'_>,
    basis_list: &[SocketBasis<'_>],
    max_sockets: usize,
    prefix: Option<&SocketBasis<'_>>,
    env: &mut VariantBuildEnv<'_>,
    base_vec: Option<&[i32; NUM_COMPARE_STATS]>,
    base_reqs: Option<(i32, i32)>,
) -> Vec<SocketCandidateVariant> {
    let mut out = Vec::new();
    let mut prev_combos: Vec<ComboSpec> = (0..basis_list.len()).map(|i| vec![(i, 1)]).collect();

    for _size in 2..=max_sockets {
        let mut seen: HashSet<ComboSpec> = HashSet::new();
        let mut step_entries: Vec<(ComboSpec, SocketCandidateVariant, usize)> = Vec::new();
        for combo in &prev_combos {
            let counts: BTreeMap<usize, usize> = combo.iter().copied().collect();
            for (idx, basis) in basis_list.iter().enumerate() {
                let new_qty = counts.get(&idx).copied().unwrap_or(0) + 1;
                if new_qty > basis.usable {
                    continue;
                }
                let mut new_counts = counts.clone();
                new_counts.insert(idx, new_qty);
                let new_combo: Vec<(usize, usize)> = new_counts.into_iter().collect();
                if !seen.insert(new_combo.clone()) {
                    continue;
                }
                let mut parts: Vec<(&SocketBasis<'_>, usize)> =
                    Vec::with_capacity(new_combo.len() + usize::from(prefix.is_some()));
                if let Some(pref) = prefix {
                    parts.push((pref, 1));
                }
                parts.extend(new_combo.iter().map(|&(i, q)| (&basis_list[i], q)));
                if let Some(variant) =
                    synthesize_combo_variant(cand, &parts, env, base_vec, base_reqs)
                {
                    step_entries.push((new_combo, variant, 0));
                }
            }
        }
        if step_entries.is_empty() {
            break;
        }
        let mut pruned = pareto_prune_entries(step_entries);
        if pruned.len() > MAX_COMBO_FRONTIER {
            pruned.sort_by(|a, b| {
                (!a.1.owned)
                    .cmp(&(!b.1.owned))
                    .then_with(|| a.1.spec.req_str.cmp(&b.1.spec.req_str))
                    .then_with(|| a.1.spec.req_dex.cmp(&b.1.spec.req_dex))
            });
            pruned.truncate(MAX_COMBO_FRONTIER);
        }
        prev_combos = Vec::with_capacity(pruned.len());
        for (combo, variant) in pruned {
            prev_combos.push(combo);
            out.push(variant);
        }
    }
    out
}

fn expand_homogeneous_socket_combos(
    cand: &CandidateItem<'_>,
    basis_list: &[SocketBasis<'_>],
    theoretical: bool,
    prefix: Option<&SocketBasis<'_>>,
    env: &mut VariantBuildEnv<'_>,
    base_vec: Option<&[i32; NUM_COMPARE_STATS]>,
    base_reqs: Option<(i32, i32)>,
) -> Vec<SocketCandidateVariant> {
    let mut out = Vec::new();
    for basis in basis_list {
        let mut qtys = BTreeSet::new();
        if basis.usable >= 2 {
            qtys.insert(basis.usable);
        }
        if theoretical && basis.option.count > 1 && basis.option.count < basis.usable {
            qtys.insert(basis.option.count);
        }
        for qty in qtys {
            let parts: Vec<(&SocketBasis<'_>, usize)> =
                prefix.map_or_else(|| vec![(basis, qty)], |pref| vec![(pref, 1), (basis, qty)]);
            if let Some(variant) = synthesize_combo_variant(cand, &parts, env, base_vec, base_reqs)
            {
                out.push(variant);
            }
        }
    }
    out
}

/// Synthesize and Pareto-prune gem/rune/jewel socket variants (`1..=max_sockets`).
#[must_use]
pub fn build_gear_socket_variants(
    cand: &CandidateItem<'_>,
    socketables: &[SocketableOption],
    env: &mut VariantBuildEnv<'_>,
    max_sockets: usize,
    theoretical: bool,
) -> Vec<SocketCandidateVariant> {
    let base_vec = cand.base_spec.as_ref().map(spec_stat_vec);
    let base_reqs = cand.base_spec.as_ref().map(|s| (s.req_str, s.req_dex));

    // Breakable ethereal items (where unsocketed `base_spec` was filtered out) require at least
    // one Zod rune (`r33`) to be equippable; seed multi-socket combos with a Zod prefix so
    // `Zod + <other socketables>` combos are still discovered while non-Zod fills are rejected.
    let zod_prefix = if cand.item.is_ethereal() && cand.base_spec.is_none() && !env.ctx.is_merc() {
        socketables
            .iter()
            .find(|s| {
                s.code == "r33"
                    && s.levelreq <= env.ctx.char_level
                    && (theoretical || s.count > 0 || !s.owned)
            })
            .and_then(|sock| {
                let s_props = sock.props_for_item(cand.item, &cand.resolver);
                (!s_props.is_empty()).then_some(SocketBasis {
                    option: sock,
                    props: s_props,
                    usable: 1,
                })
            })
    } else {
        None
    };

    let mut all_variants: Vec<SocketCandidateVariant> = Vec::new();
    let eff_max = if let Some(ref zod) = zod_prefix {
        if let Some(v) =
            synthesize_combo_variant(cand, &[(zod, 1)], env, base_vec.as_ref(), base_reqs)
        {
            all_variants.push(v);
        }
        if max_sockets <= 1 {
            return pareto_prune_variants(all_variants);
        }
        max_sockets - 1
    } else {
        max_sockets
    };

    let mut single_entries: Vec<(SocketBasis<'_>, SocketCandidateVariant, usize)> = Vec::new();
    for sock in socketables {
        if sock.levelreq > env.ctx.char_level {
            continue;
        }
        if zod_prefix.is_some() && sock.code == "r33" {
            continue;
        }
        let usable = if (theoretical && !sock.is_jewel) || !sock.owned {
            eff_max
        } else {
            eff_max.min(sock.count)
        };
        if usable == 0 {
            continue;
        }
        let s_props = sock.props_for_item(cand.item, &cand.resolver);
        if s_props.is_empty() {
            continue;
        }
        let basis = SocketBasis {
            option: sock,
            props: s_props,
            usable,
        };
        let parts: Vec<(&SocketBasis<'_>, usize)> = zod_prefix
            .as_ref()
            .map_or_else(|| vec![(&basis, 1)], |zod| vec![(zod, 1), (&basis, 1)]);
        if let Some(variant) =
            synthesize_combo_variant(cand, &parts, env, base_vec.as_ref(), base_reqs)
        {
            single_entries.push((basis, variant, usable));
        }
    }

    if eff_max <= 1 {
        all_variants.extend(single_entries.into_iter().map(|(_, v, _)| v));
        return pareto_prune_variants(all_variants);
    }

    let frontier_1 = pareto_prune_entries(single_entries);
    if frontier_1.is_empty() {
        return pareto_prune_variants(all_variants);
    }

    let mixed_basis =
        (eff_max <= MAX_MIXED_SOCKETS).then(|| select_mixed_basis(&frontier_1, MAX_MIXED_BASIS));
    let (basis_list, seed_variants): (Vec<SocketBasis<'_>>, Vec<SocketCandidateVariant>) =
        frontier_1.into_iter().unzip();
    all_variants.extend(seed_variants);

    if let Some(mixed) = mixed_basis {
        all_variants.extend(expand_mixed_socket_combos(
            cand,
            &mixed,
            eff_max,
            zod_prefix.as_ref(),
            env,
            base_vec.as_ref(),
            base_reqs,
        ));
        if mixed.len() < basis_list.len() {
            all_variants.extend(expand_homogeneous_socket_combos(
                cand,
                &basis_list,
                theoretical,
                zod_prefix.as_ref(),
                env,
                base_vec.as_ref(),
                base_reqs,
            ));
        }
    } else {
        all_variants.extend(expand_homogeneous_socket_combos(
            cand,
            &basis_list,
            theoretical,
            zod_prefix.as_ref(),
            env,
            base_vec.as_ref(),
            base_reqs,
        ));
    }

    pareto_prune_variants(all_variants)
}

fn build_standalone_unique_variant(
    cand: &CandidateItem<'_>,
    env: &mut VariantBuildEnv<'_>,
) -> Option<SocketCandidateVariant> {
    let item_opts = ItemToSpecOptions {
        skip_useful_check: true,
        extra_props: cand.extra_props,
        name_override: Some(&cand.base_name),
        ignore_reqs: env.ignore_reqs,
        ..ItemToSpecOptions::default()
    };
    let extract_env = ExtractEnv {
        resolver: &cand.resolver,
        formulas: env.formulas,
        version: cand.version,
        ctx: env.ctx,
    };
    let Some(ExtractedSpec::Item(spec)) = item_to_spec(
        cand.item,
        &cand.loc,
        &extract_env,
        Some(env.set_group_ids),
        Some(env.global_set_cache),
        &item_opts,
    ) else {
        return None;
    };
    Some(SocketCandidateVariant {
        item_name: cand.base_name.clone(),
        item_loc: cand.loc.clone(),
        slot: cand.slot,
        kind: SocketVariantKind::Standalone,
        action_label: String::new(),
        action_parts: Vec::new(),
        sockets_range: (0, 0),
        owned: false,
        missing_runes: Vec::new(),
        cube_note: None,
        spec: *spec,
        total_sockets: cand.open_sockets,
    })
}

/// Synthesize and Pareto-prune runeword and socket variants for all eligible candidates.
#[must_use]
pub fn build_candidate_groups<'a>(
    eligible: &'a [CandidateItem<'a>],
    rune_counts: &HashMap<String, usize>,
    gem_counts: &HashMap<String, usize>,
    socketables: &[SocketableOption],
    theoretical: bool,
    no_quest: bool,
    env: &mut VariantBuildEnv<'_>,
) -> Vec<(&'a CandidateItem<'a>, Vec<SocketCandidateVariant>)> {
    let mut candidate_groups = Vec::new();
    type StandaloneBucketKey = (
        &'static str,
        Option<engine::WeaponClass>,
        i32,
        i32,
        i32,
        bool,
        bool,
    );
    let mut standalone_unique_by_bucket: BTreeMap<
        StandaloneBucketKey,
        Vec<(&'a CandidateItem<'a>, SocketCandidateVariant, usize)>,
    > = BTreeMap::new();

    for cand in eligible {
        if cand.is_theoretical_base {
            let rw_vars = build_runeword_variants(cand, rune_counts, gem_counts, theoretical, env);
            if !rw_vars.is_empty() {
                candidate_groups.push((cand, rw_vars));
            }
            continue;
        }
        if cand.is_theoretical_unique {
            let standalone = build_standalone_unique_variant(cand, env);
            let sock_slots = if no_quest {
                usize::from(cand.open_sockets)
            } else {
                usize::from(cand.open_sockets.max(cand.sockets_range.1))
            };
            let mut vars = if sock_slots > 0 {
                build_gear_socket_variants(cand, socketables, env, sock_slots, theoretical)
            } else {
                Vec::new()
            };
            if vars.is_empty() {
                if let Some(sv) = standalone {
                    let bkey: StandaloneBucketKey = (
                        cand.slot,
                        sv.spec.wclass,
                        sv.spec.wsm,
                        sv.spec.wep_str_pct,
                        sv.spec.wep_dex_pct,
                        sv.spec.can_zeal,
                        sv.spec.splash_fire,
                    );
                    standalone_unique_by_bucket
                        .entry(bkey)
                        .or_default()
                        .push((cand, sv, 0));
                }
            } else {
                if let Some(sv) = standalone {
                    vars.push(sv);
                }
                let pruned = pareto_prune_variants(vars);
                if !pruned.is_empty() {
                    candidate_groups.push((cand, pruned));
                }
            }
            continue;
        }
        let q = cand.item.quality(Some(cand.resolver.data()));
        let is_base_quality = matches!(
            q,
            ItemQuality::Low | ItemQuality::Normal | ItemQuality::High
        );
        if no_quest {
            if is_base_quality && cand.open_sockets == cand.total_sockets && cand.total_sockets >= 2
            {
                let rw_vars =
                    build_runeword_variants(cand, rune_counts, gem_counts, theoretical, env);
                if !rw_vars.is_empty() {
                    candidate_groups.push((cand, rw_vars));
                }
            }
            let sock_vars = build_gear_socket_variants(
                cand,
                socketables,
                env,
                usize::from(cand.open_sockets.max(1)),
                theoretical,
            );
            if !sock_vars.is_empty() {
                candidate_groups.push((cand, sock_vars));
            }
        } else {
            let variants = if is_base_quality {
                build_runeword_variants(cand, rune_counts, gem_counts, theoretical, env)
            } else {
                build_gear_socket_variants(cand, socketables, env, 1, theoretical)
            };
            if !variants.is_empty() {
                candidate_groups.push((cand, variants));
            }
        }
    }

    // Pareto-prune standalone-only theoretical uniques per slot/weapon-profile bucket to drop
    // strictly dominated low-tier uniques before running the full B&B optimizer.
    for (_bkey, entries) in standalone_unique_by_bucket {
        for (cand, v) in pareto_prune_entries(entries) {
            candidate_groups.push((cand, vec![v]));
        }
    }

    candidate_groups
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use d2savior_core::io::{load_d2i, load_d2s};
    use d2savior_core::loader::{FsDataSource, GameData};
    use d2savior_core::versions::SaveVersion;

    use super::*;
    use crate::extract::resolve_extraction_context;
    use crate::socket_candidates::{
        CollectEligibleOptions, collect_eligible_items, extract_socketables,
    };

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("workspace root")
    }

    #[test]
    fn synthesizes_and_prunes_socket_and_runeword_variants() {
        let root = workspace_root();
        let src = FsDataSource::new(root.join("data"));
        let game_data = GameData::load(&src).expect("load game data");
        let formulas = SkillFormulas::load(&src).expect("load skill formulas");
        let resolver = GameDataResolver::new(&game_data, None, SaveVersion::D2R_3X);

        let (sorc, _) =
            load_d2s(root.join("tests/fixtures/Sorc.d2s"), &game_data).expect("load Sorc.d2s");
        let stash = load_d2i(
            root.join("tests/fixtures/ModernSharedStashSoftCoreV2.d2i"),
            &game_data,
        )
        .expect("load stash")
        .0
        .into_stash()
        .expect("expected stash");

        let sock = extract_socketables(&sorc, &[], std::slice::from_ref(&stash), resolver, false);
        let ctx = resolve_extraction_context(&sorc, None, None, None, 1, None);
        let kept = BTreeSet::new();
        let mut sg = HashMap::new();
        let mut gsc = GlobalSetCache::new();
        let eligible = collect_eligible_items(
            &sorc,
            &[],
            std::slice::from_ref(&stash),
            resolver,
            &mut CollectEligibleOptions {
                kept_slots: &kept,
                ctx: &ctx,
                formulas: &formulas,
                set_group_ids: &mut sg,
                global_set_cache: &mut gsc,
                ignore_reqs: false,
                no_quest: false,
                exclude_equipped: &[],
                include_merc_equipped: true,
                ignore_ids: &[],
            },
        );

        let mut env = VariantBuildEnv {
            formulas: &formulas,
            ctx: &ctx,
            set_group_ids: &mut sg,
            global_set_cache: &mut gsc,
            ignore_reqs: false,
        };
        let groups = build_candidate_groups(
            &eligible,
            &sock.rune_counts,
            &sock.gem_counts,
            &sock.options,
            false,
            false,
            &mut env,
        );
        assert!(
            !groups.is_empty(),
            "expected at least one candidate group with socket/runeword variants"
        );

        let open_eligible = collect_eligible_items(
            &sorc,
            &[],
            std::slice::from_ref(&stash),
            resolver,
            &mut CollectEligibleOptions {
                kept_slots: &kept,
                ctx: &ctx,
                formulas: &formulas,
                set_group_ids: &mut sg,
                global_set_cache: &mut gsc,
                ignore_reqs: true,
                no_quest: true,
                exclude_equipped: &[],
                include_merc_equipped: true,
                ignore_ids: &[],
            },
        );
        let theo_sock =
            extract_socketables(&sorc, &[], std::slice::from_ref(&stash), resolver, true);
        let mut theo_env = VariantBuildEnv {
            formulas: &formulas,
            ctx: &ctx,
            set_group_ids: &mut sg,
            global_set_cache: &mut gsc,
            ignore_reqs: true,
        };
        let open_groups = build_candidate_groups(
            &open_eligible,
            &theo_sock.rune_counts,
            &theo_sock.gem_counts,
            &theo_sock.options,
            true,
            true,
            &mut theo_env,
        );
        // Every group in no_quest mode should be homogeneous in SocketVariantKind so white bases
        // evaluate runewords and socket fillers independently.
        for (_, vars) in &open_groups {
            let first_kind = vars[0].kind;
            assert!(
                vars.iter().all(|v| v.kind == first_kind),
                "expected homogeneous variant kind per candidate group in no_quest mode"
            );
        }
    }

    #[test]
    fn pareto_prune_prefers_owned_on_ties_and_separates_mf_buckets() {
        let make_var =
            |name: &str, owned: bool, fr: i32, mf: i32, req_str: i32| SocketCandidateVariant {
                item_name: "Helm".to_owned(),
                item_loc: "Stash".to_owned(),
                slot: "helm",
                kind: SocketVariantKind::Socket,
                action_label: name.to_owned(),
                action_parts: Vec::new(),
                sockets_range: (1, 1),
                owned,
                missing_runes: Vec::new(),
                cube_note: None,
                spec: ItemSpec {
                    name: name.to_owned(),
                    slot: engine::Slot::Helm,
                    loc: "Stash".to_owned(),
                    stats: engine::Stats {
                        fr,
                        mf,
                        ..engine::Stats::default()
                    },
                    req_str,
                    ..ItemSpec::default()
                },
                total_sockets: 1,
            };

        let mut cubed_tie = make_var("Ral (cubed)", true, 30, 0, 50);
        cubed_tie.cube_note = Some("3 Tal->1 Ral".to_owned());
        let mut curse_dom = make_var("Gloom (CtC curse)", true, 45, 0, 50);
        curse_dom.spec.ctc_overwrites_life_tap = true;
        let variants = vec![
            make_var("Ral (theo)", false, 30, 0, 50),
            cubed_tie,
            make_var("Ral (owned)", true, 30, 0, 50),
            make_var("Weak FR", true, 15, 0, 50),
            make_var("Lower Req", true, 15, 0, 30),
            make_var("Topaz MF", true, 0, 24, 50),
            curse_dom,
        ];
        let pruned = pareto_prune_variants(variants);
        let names: Vec<&str> = pruned.iter().map(|v| v.action_label.as_str()).collect();
        assert!(names.contains(&"Ral (owned)"), "owned tie must be kept");
        assert!(
            names.contains(&"Gloom (CtC curse)"),
            "CtC curse bucket is preserved separately and must not prune non-curse Ral (owned)"
        );
        assert!(
            !names.contains(&"Ral (cubed)"),
            "cube-required tie must be pruned in favor of directly-owned"
        );
        assert!(
            !names.contains(&"Ral (theo)"),
            "theoretical tie must be pruned"
        );
        assert!(
            !names.contains(&"Weak FR"),
            "strictly dominated variant must be pruned"
        );
        assert!(
            names.contains(&"Lower Req"),
            "lower req_str is non-dominated"
        );
        assert!(
            names.contains(&"Topaz MF"),
            "MF>0 bucket is preserved separately"
        );

        // Flag-only variant (e.g. Mal rune granting PMH with 0 other stats) must not be pruned.
        let mut pmh_var = make_var("Mal (PMH)", true, 0, 0, 50);
        pmh_var.spec.stats.gear_flags = engine::gear_flag::PMH;
        let pruned_with_pmh =
            pareto_prune_variants(vec![make_var("Ral (owned)", true, 30, 0, 50), pmh_var]);
        let names_pmh: Vec<&str> = pruned_with_pmh
            .iter()
            .map(|v| v.action_label.as_str())
            .collect();
        assert!(
            names_pmh.contains(&"Mal (PMH)"),
            "flag-only variant must survive pareto pruning"
        );

        // Block-only (Eld rune), aura-only (Cure/Insight), and slow-only variants must survive.
        let mut eld_var = make_var("Eld (+7% Block)", true, 0, 0, 50);
        eld_var.spec.stats.block_pct = 7;
        let mut aura_var = make_var("Cure (Cleansing)", true, 0, 0, 50);
        aura_var.spec.stats.aura_mask = engine::merc_aura::CLEANSING;
        let mut slow_var = make_var("Slow (+20%)", true, 0, 0, 50);
        slow_var.spec.stats.slow_target_pct = 20;
        let pruned_special = pareto_prune_variants(vec![
            make_var("Ral (owned)", true, 30, 0, 50),
            eld_var,
            aura_var,
            slow_var,
        ]);
        let names_special: Vec<&str> = pruned_special
            .iter()
            .map(|v| v.action_label.as_str())
            .collect();
        assert!(names_special.contains(&"Eld (+7% Block)"));
        assert!(names_special.contains(&"Cure (Cleansing)"));
        assert!(names_special.contains(&"Slow (+20%)"));
    }

    #[test]
    fn select_mixed_basis_retains_flag_only_socketable_past_limit() {
        let mut opts: Vec<SocketableOption> = (0..30)
            .map(|i| SocketableOption {
                label: format!("Filler {i}"),
                code: format!("r{i:02}"),
                loc: "Stash".into(),
                levelreq: 1,
                owned: true,
                is_jewel: false,
                kind: SocketableKind::Rune,
                jewel_props: Vec::new(),
                count: 1,
            })
            .collect();
        opts.push(SocketableOption {
            label: "Mal Rune".into(),
            code: "r23".into(),
            loc: "Stash".into(),
            levelreq: 49,
            owned: true,
            is_jewel: false,
            kind: SocketableKind::Rune,
            jewel_props: Vec::new(),
            count: 1,
        });

        let mut frontier = Vec::new();
        for (i, opt) in opts.iter().enumerate() {
            let mut stats = engine::Stats::default();
            if opt.label == "Mal Rune" {
                stats.gear_flags = engine::gear_flag::PMH;
            } else {
                stats.fr = i as i32;
                stats.lr = 30 - i as i32;
            }
            let var = SocketCandidateVariant {
                item_name: "Phase Blade".to_owned(),
                item_loc: "Stash".to_owned(),
                slot: "weapon",
                kind: SocketVariantKind::Socket,
                action_label: opt.label.clone(),
                action_parts: Vec::new(),
                sockets_range: (1, 1),
                owned: true,
                missing_runes: Vec::new(),
                cube_note: None,
                spec: ItemSpec {
                    name: opt.label.clone(),
                    slot: engine::Slot::Weapon,
                    loc: "Stash".to_owned(),
                    stats,
                    ..ItemSpec::default()
                },
                total_sockets: 1,
            };
            frontier.push((
                SocketBasis {
                    option: opt,
                    props: Vec::new(),
                    usable: 1,
                },
                var,
            ));
        }

        let selected = select_mixed_basis(&frontier, 10);
        assert!(
            selected.iter().any(|b| b.option.label == "Mal Rune"),
            "flag-only socketable (Mal / PMH) must be retained in mixed basis"
        );
    }

    #[test]
    fn format_missing_rune_shows_count_when_multiple_needed() {
        assert_eq!(format_missing_rune("Ber", 1), "Ber");
        assert_eq!(format_missing_rune("Jah", 2), "Jah x 2");
        assert_eq!(format_missing_rune("Jah", 3), "Jah x 3");
    }

    #[test]
    fn owned_ethereal_shield_rejects_breakable_runewords_and_fillers() {
        use d2savior_core::enums::{CharClass, ItemLocation, ItemQuality, StoredIn};
        use d2savior_core::item::{
            D2Item, ExtItemInfo, ItemFlags, ItemInfo, ItemPayload, QualityData, TypeSpecificInfo,
        };
        use d2savior_core::models::ItemCode;
        use d2savior_core::property_list::PropertyList;

        let root = workspace_root();
        let src = FsDataSource::new(root.join("data"));
        let game_data = GameData::load(&src).expect("load game data");
        let formulas = SkillFormulas::load(&src).expect("load skill formulas");
        let resolver = GameDataResolver::new(&game_data, None, SaveVersion::D2R_3X);

        let (pal, _) =
            load_d2s(root.join("tests/fixtures/Sorc.d2s"), &game_data).expect("load fixture");
        let mut ctx = resolve_extraction_context(&pal, None, None, None, 1, Some(89));
        ctx.char_class = CharClass::Paladin;
        ctx.pal_offense = engine::OffenseProfile::Smite;

        let item = D2Item {
            version: SaveVersion::D2R_3X,
            flags: ItemFlags::IDENTIFIED | ItemFlags::SOCKETED | ItemFlags::ETHEREAL,
            item_version: 101,
            location: ItemLocation::Stored,
            position: 0,
            column: 0,
            row: 0,
            stored_in: StoredIn::Stash,
            payload: ItemPayload::Item(Box::new(ItemInfo {
                code: ItemCode::from_str_padded("pac"),
                ext_info: Some(ExtItemInfo {
                    gems: 0,
                    guid: 0,
                    drop_level: 85,
                    quality: ItemQuality::Normal,
                    var_gfx: None,
                    item_class: None,
                    quality_data: QualityData::None,
                    rune_id: None,
                    person_name: Vec::new(),
                    monster_id: None,
                    spell_id: None,
                }),
                gold: None,
                has_rand: false,
                timestamp_flag: Vec::new(),
                realm_data: Vec::new(),
                stash_stack_size: None,
                quest_difficulty: 0,
                type_specific_info: Some(TypeSpecificInfo {
                    defence: Some(245),
                    max_durability: Some(35),
                    current_durability: Some(35),
                    sockets_count: Some(4),
                    quantity: None,
                    property_list: PropertyList::new(SaveVersion::D2R_3X),
                    set_properties: [None, None, None, None, None],
                    runeword_property_list: None,
                }),
            })),
            chronicle: None,
            gem_items: Vec::new(),
        };
        let cand = CandidateItem {
            item: &item,
            loc: "Stash Tab 1".to_owned(),
            slot: "shield",
            base_name: "Sacred Rondache".to_owned(),
            base_spec: None,
            extra_props: &[],
            sockets_range: (4, 4),
            total_sockets: 4,
            open_sockets: 4,
            locality_rank: 0,
            is_theoretical_base: false,
            is_theoretical_unique: false,
            version: SaveVersion::D2R_3X,
            resolver,
        };

        let mut sg = HashMap::new();
        let mut gsc = GlobalSetCache::new();
        let mut env = VariantBuildEnv {
            formulas: &formulas,
            ctx: &ctx,
            set_group_ids: &mut sg,
            global_set_cache: &mut gsc,
            ignore_reqs: true,
        };

        let rw_vars =
            build_runeword_variants(&cand, &HashMap::new(), &HashMap::new(), true, &mut env);
        assert!(
            rw_vars
                .iter()
                .any(|v| v.action_label.starts_with("Exile (")),
            "owned eth 4os Sacred Rondache must allow Exile (rep-dur)"
        );
        assert!(
            !rw_vars
                .iter()
                .any(|v| v.action_label.starts_with("Phoenix (")
                    || v.action_label.starts_with("Spirit (")),
            "owned eth 4os Sacred Rondache must reject breakable runewords (Phoenix/Spirit)"
        );

        let ber_opt = SocketableOption {
            label: "Ber Rune".into(),
            code: "r30".into(),
            loc: "Theoretical".into(),
            levelreq: 63,
            owned: false,
            is_jewel: false,
            kind: SocketableKind::Rune,
            jewel_props: Vec::new(),
            count: 0,
        };
        let sock_vars =
            build_gear_socket_variants(&cand, std::slice::from_ref(&ber_opt), &mut env, 4, true);
        assert!(
            sock_vars.is_empty(),
            "owned eth 4os Sacred Rondache must reject non-Zod fillers like 4x Ber, got: {:?}",
            sock_vars
                .iter()
                .map(|v| &v.action_label)
                .collect::<Vec<_>>()
        );

        let zod_opt = SocketableOption {
            label: "Zod Rune".into(),
            code: "r33".into(),
            loc: "Theoretical".into(),
            levelreq: 69,
            owned: false,
            is_jewel: false,
            kind: SocketableKind::Rune,
            jewel_props: Vec::new(),
            count: 0,
        };
        let zod_vars = build_gear_socket_variants(&cand, &[ber_opt, zod_opt], &mut env, 4, true);
        assert!(
            zod_vars
                .iter()
                .any(|v| v.action_label.contains("Zod Rune")
                    && v.action_label.contains("3x Ber Rune")),
            "owned eth 4os Sacred Rondache with Zod available must synthesize Zod + 3x Ber, got: {:?}",
            zod_vars.iter().map(|v| &v.action_label).collect::<Vec<_>>()
        );
        assert!(
            zod_vars.iter().all(|v| v.action_label.contains("Zod Rune")),
            "all socket filler variants on a breakable eth shield must include Zod"
        );
    }
}
