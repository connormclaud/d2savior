//! Multi-threaded evaluation and preset orchestration for Larzuk Socket Quest optimization.

use std::cmp::Reverse;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::Path;

use d2savior_core::d2s_struct::D2SStruct;
use d2savior_core::resolver::GameDataResolver;
use d2savior_core::stash::SharedStash;
use d2savior_core::stats::current_difficulty;
use engine::{
    BuildConstraints, BuildResult, CharmSpec, ItemSpec, SharedCharmContext,
    optimize_builds_with_baseline_and_charms, score_of_result_core,
};

use crate::common::{
    KeepGearSpec, ReportClass, TargetType, effective_char_level, parse_keep_gear,
    validate_supported_opt_class,
};
use crate::extract::{ExtractPoolOptions, extract_pool_with_context, resolve_extraction_context};
use crate::merc::{
    MercOptimizeOptions, MercTarget, filter_items_for_merc_preset, merc_extraction_context,
    resolve_merc_presets, validate_act2_merc,
};
use crate::monsters::{MfRoutePreset, MonsterTable};
use crate::presets::ConstraintOverrides;
use crate::profiles::{
    OptimizeInputs, ProfileError, SocketPresetOptions, engine_class, resolve_socket_presets,
};
use crate::respec::RespecBudget;
use crate::skill_tables::{SkillFormulas, SkillOverride};
use crate::socket_candidates::{
    CandidateItem, CollectEligibleOptions, ExtractSocketablesOptions, THEORETICAL_CHAR_LEVEL,
    collect_eligible_items, extract_socketables_excluding, find_unclaimed_socket_quests,
    get_socket_quest_status, synthesize_theoretical_bases, synthesize_theoretical_uniques,
};
use crate::socket_report::{PresetSocketReport, SocketQuestReport, SocketUpgradeResult};
use crate::socket_variants::{
    SocketActionPart, SocketCandidateVariant, SocketVariantKind, VariantBuildEnv,
    build_candidate_groups,
};

/// Options for [`optimize_socket_quests`].
#[derive(Debug, Clone)]
pub struct SocketQuestOptions<'a> {
    pub build: &'a str,
    pub max_charm_slots: Option<i32>,
    pub limit: usize,
    pub keep_equipped: KeepGearSpec,
    pub targets: Option<i32>,
    pub target_type: Option<TargetType>,
    pub route: Option<MfRoutePreset>,
    pub monsters: Option<&'a MonsterTable>,
    pub merc_target: Option<MercTarget>,
    pub left_skill: Option<SkillOverride>,
    pub right_skill: Option<SkillOverride>,
    pub overrides: Option<&'a ConstraintOverrides>,
    pub theoretical: bool,
    pub theoretical_bases: bool,
    pub theoretical_unique: bool,
    pub max_rolls: bool,
    pub level: Option<i32>,
    pub respec: Option<RespecBudget>,
    pub no_quest: bool,
    pub merc: bool,
    pub required_auras: u32,
    pub include_merc_procs: bool,
    pub exclude_equipped: &'a [String],
    pub include_merc_equipped: bool,
    pub ignore_ids: &'a [u32],
    pub user_presets_dir: Option<&'a Path>,
}

impl Default for SocketQuestOptions<'_> {
    fn default() -> Self {
        Self {
            build: "all",
            max_charm_slots: None,
            limit: 5,
            keep_equipped: KeepGearSpec::None,
            targets: None,
            target_type: None,
            route: None,
            monsters: None,
            merc_target: None,
            left_skill: None,
            right_skill: None,
            overrides: None,
            theoretical: false,
            theoretical_bases: false,
            theoretical_unique: false,
            max_rolls: false,
            level: None,
            respec: None,
            no_quest: false,
            merc: false,
            required_auras: 0,
            include_merc_procs: true,
            exclude_equipped: &[],
            include_merc_equipped: true,
            ignore_ids: &[],
            user_presets_dir: None,
        }
    }
}

fn slot_excluded_for_cand(cand_slot: &str, item_slot: &str) -> bool {
    match cand_slot {
        "weapon" => matches!(item_slot, "weapon" | "weapon2h"),
        "shield" => matches!(item_slot, "shield" | "weapon2h"),
        "weapon2h" => matches!(item_slot, "weapon" | "shield" | "weapon2h"),
        other => item_slot == other,
    }
}

const fn score_tuple_to_array(
    t: (i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, i32),
) -> [i64; 11] {
    [
        t.0 as i64,
        t.1 as i64,
        t.2 as i64,
        t.3 as i64,
        t.4 as i64,
        t.5 as i64,
        t.6 as i64,
        t.7 as i64,
        t.8 as i64,
        t.9 as i64,
        t.10 as i64,
    ]
}

fn extra_improvement_key(res: &BuildResult) -> [i64; 9] {
    [
        res.dps.round() as i64,
        i64::from(res.mf),
        i64::from(res.fr_raw + res.lr_raw + res.cr_raw + res.pr_raw),
        i64::from(res.life_bo),
        i64::from(res.mana_bo),
        i64::from(res.fhr),
        i64::from(res.fcr),
        i64::from(res.ias),
        i64::from(res.gear_defense),
    ]
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct VariantEquivKey {
    stats_no_def: engine::Stats,
    req_str: i32,
    req_dex: i32,
    wsm: i32,
    wclass: Option<engine::WeaponClass>,
    wep_phys_2x: engine::Half,
    wep_str_pct: i32,
    wep_dex_pct: i32,
    can_zeal: bool,
    splash_fire: bool,
    splash_fire_2x: engine::Half,
    set_group: Option<engine::SetId>,
    set_item_id: i32,
    set_bonuses: Vec<(i32, engine::Stats)>,
    global_set_bonuses: Vec<(i32, engine::Stats)>,
    availability_rank: u8,
}

fn variant_equiv_key(v: &SocketCandidateVariant) -> VariantEquivKey {
    let mut stats_no_def = v.spec.stats;
    stats_no_def.defense = 0;
    VariantEquivKey {
        stats_no_def,
        req_str: v.spec.req_str,
        req_dex: v.spec.req_dex,
        wsm: v.spec.wsm,
        wclass: v.spec.wclass,
        wep_phys_2x: v.spec.wep_phys_2x,
        wep_str_pct: v.spec.wep_str_pct,
        wep_dex_pct: v.spec.wep_dex_pct,
        can_zeal: v.spec.can_zeal,
        splash_fire: v.spec.splash_fire,
        splash_fire_2x: v.spec.splash_fire_2x,
        set_group: v.spec.set_group,
        set_item_id: v.spec.set_item_id,
        set_bonuses: v.spec.set_bonuses.clone(),
        global_set_bonuses: v.spec.global_set_bonuses.clone(),
        availability_rank: v.availability_rank(),
    }
}

/// Deduplicate candidate groups whose synthesized variants are identical up to item defense,
/// keeping the strictly dominating (highest defense, then lowest `locality_rank`) representative.
fn dedup_active_groups<'a, 'b>(
    groups: Vec<(&'a CandidateItem<'b>, &'a [SocketCandidateVariant])>,
) -> Vec<(&'a CandidateItem<'b>, &'a [SocketCandidateVariant])> {
    type GroupKey = (&'static str, Vec<VariantEquivKey>);
    type BucketEntry<'c, 'd> = (
        &'c CandidateItem<'d>,
        &'c [SocketCandidateVariant],
        Vec<i32>,
    );
    let mut buckets: HashMap<GroupKey, Vec<BucketEntry<'a, 'b>>> =
        HashMap::with_capacity(groups.len());
    let mut key_order: Vec<GroupKey> = Vec::with_capacity(groups.len());

    for (cand, vars) in groups {
        let mut keyed: Vec<(u64, VariantEquivKey, i32)> = vars
            .iter()
            .map(|v| {
                let k = variant_equiv_key(v);
                let mut h = DefaultHasher::new();
                k.hash(&mut h);
                (h.finish(), k, v.spec.stats.defense)
            })
            .collect();
        keyed.sort_by_key(|(h, k, _)| (*h, k.req_str, k.req_dex, k.availability_rank));
        let mut sigs = Vec::with_capacity(keyed.len());
        let mut defs = Vec::with_capacity(keyed.len());
        for (_, k, d) in keyed {
            sigs.push(k);
            defs.push(d);
        }
        let gkey = (cand.slot, sigs);
        if let Some(existing) = buckets.get_mut(&gkey) {
            let dominates = |a_defs: &[i32], a_loc: i32, b_defs: &[i32], b_loc: i32| {
                a_defs.iter().zip(b_defs).all(|(a, b)| a >= b)
                    && (a_defs != b_defs || a_loc <= b_loc)
            };
            if existing
                .iter()
                .any(|(ec, _, ed)| dominates(ed, ec.locality_rank, &defs, cand.locality_rank))
            {
                continue;
            }
            existing
                .retain(|(ec, _, ed)| !dominates(&defs, cand.locality_rank, ed, ec.locality_rank));
            existing.push((cand, vars, defs));
        } else {
            key_order.push(gkey.clone());
            buckets.insert(gkey, vec![(cand, vars, defs)]);
        }
    }

    let mut out = Vec::with_capacity(buckets.len());
    for gkey in key_order {
        if let Some(list) = buckets.remove(&gkey) {
            for (cand, vars, _) in list {
                out.push((cand, vars));
            }
        }
    }
    out
}

fn evaluate_candidate_groups(
    base_items: &[ItemSpec],
    charms: &[CharmSpec],
    c1: &BuildConstraints,
    baseline: Option<&BuildResult>,
    charm_ctx: &SharedCharmContext<'_>,
    active_groups: &[(&CandidateItem<'_>, &[SocketCandidateVariant])],
) -> Result<Vec<Vec<BuildResult>>, ProfileError> {
    let mut filtered_base_by_slot: HashMap<&'static str, Vec<ItemSpec>> = HashMap::new();
    for &(cand, _) in active_groups {
        filtered_base_by_slot.entry(cand.slot).or_insert_with(|| {
            base_items
                .iter()
                .filter(|it| !slot_excluded_for_cand(cand.slot, it.slot.as_str()))
                .cloned()
                .collect()
        });
    }

    // Run every candidate group with full inner WorkQueue parallelism across all cores and a
    // shared charm solver/L2 cache. Even low-variant runeword groups (e.g. 4-12 variants) can
    // dominate search time, so routing them to single-threaded outer workers causes multi-minute
    // straggler tails.
    let mut out = Vec::with_capacity(active_groups.len());
    for &(cand, variants) in active_groups {
        let base_slice = &filtered_base_by_slot[cand.slot];
        let mut trial_items = Vec::with_capacity(base_slice.len() + variants.len());
        trial_items.extend_from_slice(base_slice);
        trial_items.extend(variants.iter().map(|v| v.spec.clone()));
        let res =
            optimize_builds_with_baseline_and_charms(&trial_items, charms, c1, baseline, charm_ctx)
                .map_err(ProfileError::Engine)?;
        out.push(res);
    }
    Ok(out)
}

#[derive(PartialEq, Eq, Hash)]
enum WinDedupKey<'a> {
    Runeword {
        slot: &'static str,
        action_label: &'a str,
        is_ethereal: bool,
    },
    BaseSocket {
        slot: &'static str,
        /// `(label, qty)` pairs; `qty` is `0` for single-filler fills so `4x Um` collapses `3x Um`,
        /// while multi-filler combos retain their counts (`2x Um + 1x Shael` != `1x Um + 2x Shael`).
        fillers: Vec<(&'a str, usize)>,
        is_ethereal: bool,
    },
}

fn win_dedup_key(v: &SocketCandidateVariant) -> Option<WinDedupKey<'_>> {
    match v.kind {
        SocketVariantKind::Runeword => Some(WinDedupKey::Runeword {
            slot: v.slot,
            action_label: v.action_label.as_str(),
            is_ethereal: v.spec.is_ethereal,
        }),
        SocketVariantKind::Socket
            if matches!(
                v.spec.rarity,
                engine::ItemRarity::Low | engine::ItemRarity::Normal | engine::ItemRarity::High
            ) && !v.spec.is_runeword =>
        {
            let keep_qty = v.action_parts.len() > 1;
            let mut fillers: Vec<(&str, usize)> = if v.action_parts.is_empty() {
                vec![(v.action_label.as_str(), 0)]
            } else {
                v.action_parts
                    .iter()
                    .map(|p| match p {
                        SocketActionPart::Socketable { qty, label, .. } => {
                            (label.as_str(), if keep_qty { *qty } else { 0 })
                        }
                        SocketActionPart::Runeword { name, .. } => (name.as_str(), 0),
                    })
                    .collect()
            };
            fillers.sort_unstable();
            fillers.dedup();
            Some(WinDedupKey::BaseSocket {
                slot: v.slot,
                fillers,
                is_ethereal: v.spec.is_ethereal,
            })
        }
        SocketVariantKind::Socket | SocketVariantKind::Standalone => None,
    }
}

fn select_top_wins<K: Ord, R>(
    mut wins: Vec<(K, &SocketCandidateVariant, R)>,
    limit: usize,
) -> Vec<(K, &SocketCandidateVariant, R)> {
    wins.sort_by(|a, b| b.0.cmp(&a.0));
    let mut seen: HashSet<WinDedupKey<'_>> = HashSet::new();
    wins.into_iter()
        .filter(|(_, v, _)| win_dedup_key(v).is_none_or(|key| seen.insert(key)))
        .take(limit)
        .collect()
}

/// Evaluate every candidate item's socketed variants for a single build preset.
pub fn evaluate_socket_candidates_for_preset(
    title: String,
    constraints: &BuildConstraints,
    base_items: &[ItemSpec],
    charms: &[CharmSpec],
    candidate_groups: &[(&CandidateItem<'_>, Vec<SocketCandidateVariant>)],
    diff_name: String,
    limit: usize,
) -> Result<PresetSocketReport, ProfileError> {
    let mut c1 = constraints.clone();
    c1.limit = 1;

    let charm_ctx = SharedCharmContext::new(charms, &c1).map_err(ProfileError::Engine)?;
    let base_res_list =
        optimize_builds_with_baseline_and_charms(base_items, charms, &c1, None, &charm_ctx)
            .map_err(ProfileError::Engine)?;
    let baseline = base_res_list.into_iter().next();

    let mode = c1.mode;
    let offense = c1.offense;
    let has_aura = c1.skills.melee().is_some_and(|m| m.has_aura);

    let base_keys = match &baseline {
        Some(base) => Some((
            score_tuple_to_array(score_of_result_core(base, &c1).map_err(ProfileError::Engine)?),
            extra_improvement_key(base),
        )),
        None => None,
    };

    let active_groups = dedup_active_groups(
        candidate_groups
            .iter()
            .filter(|(_, vars)| !vars.is_empty())
            .map(|(cand, vars)| (*cand, vars.as_slice()))
            .collect(),
    );

    let group_results = evaluate_candidate_groups(
        base_items,
        charms,
        &c1,
        baseline.as_ref(),
        &charm_ctx,
        &active_groups,
    )?;

    type SocketRankKey = (u8, [i64; 11], [i64; 9], u8, Reverse<i32>);
    let mut wins: Vec<(SocketRankKey, &SocketCandidateVariant, BuildResult)> = Vec::new();
    for (&(cand, variants), res_list) in active_groups.iter().zip(group_results) {
        let Some(res) = res_list.into_iter().next() else {
            continue;
        };
        let Some(chosen_variant) = res.items.iter().find_map(|it| {
            variants
                .iter()
                .find(|v| v.spec.name == it.name && v.spec.loc == it.loc)
        }) else {
            continue;
        };

        let cand_score =
            score_tuple_to_array(score_of_result_core(&res, &c1).map_err(ProfileError::Engine)?);
        let cand_extra = extra_improvement_key(&res);
        if let Some((base_score, base_extra)) = base_keys
            && (cand_score, cand_extra) <= (base_score, base_extra)
        {
            continue;
        }

        let unlocked = baseline.is_none();
        let rank_key = (
            u8::from(unlocked),
            cand_score,
            cand_extra,
            chosen_variant.availability_rank(),
            Reverse(cand.locality_rank),
        );
        wins.push((rank_key, chosen_variant, res));
    }

    let top_wins: Vec<SocketUpgradeResult> = select_top_wins(wins, limit)
        .into_iter()
        .map(|(rank_key, chosen_variant, res)| SocketUpgradeResult {
            variant: chosen_variant.clone(),
            baseline: baseline.clone(),
            result: res,
            unlocked_feasibility: rank_key.0 != 0,
            score_key: rank_key.1,
            extra_key: rank_key.2,
        })
        .collect();

    Ok(PresetSocketReport {
        title,
        mode: mode.as_str().to_owned(),
        offense,
        target_type: constraints.target.target_type,
        has_aura,
        diff_name,
        char_level: constraints.character.char_level,
        ele_res_penalty: constraints.character.enemy_ele_res_penalty,
        uber_mc_boss: crate::uber_mc::UberMcBoss::Mephisto,
        baseline,
        candidates: top_wins,
    })
}

/// Evaluate all socket-quest-eligible items across saves/stashes for the target character.
pub fn optimize_socket_quests(
    primary_char: &D2SStruct,
    extra_chars: &[D2SStruct],
    stashes: &[SharedStash],
    resolver: GameDataResolver<'_>,
    formulas: &SkillFormulas,
    opts: &SocketQuestOptions<'_>,
) -> Result<SocketQuestReport, ProfileError> {
    let kept_slots = parse_keep_gear(&opts.keep_equipped)?;
    let (char_level, char_class, ctx, merc_base_opt) = if opts.merc {
        let merc_lvl_override = opts.level.or_else(|| opts.theoretical.then_some(98));
        let merc_base = validate_act2_merc(primary_char, &resolver, merc_lvl_override)?;
        let ver = primary_char.version.or_default_d2r();
        let ver_res = resolver.for_version(ver);
        let merc_name = ver_res.get_localized_mercenary_name(
            primary_char.merc_type_id(),
            usize::from(primary_char.merc_name_id()),
        );
        let mctx = merc_extraction_context(primary_char, merc_base.level, opts.include_merc_procs);
        (
            merc_base.level,
            ReportClass::Act2Merc {
                name: merc_name.to_owned(),
            },
            mctx,
            Some(merc_base),
        )
    } else {
        let opt_class = validate_supported_opt_class(primary_char)?;
        let level_override = opts
            .level
            .or_else(|| opts.theoretical.then_some(THEORETICAL_CHAR_LEVEL));
        let char_level = effective_char_level(primary_char);
        let cctx = resolve_extraction_context(
            primary_char,
            None,
            opts.left_skill,
            opts.right_skill,
            opts.targets.unwrap_or(1),
            level_override,
        );
        (char_level, ReportClass::Player(opt_class), cctx, None)
    };

    let ignore_reqs = opts.theoretical || opts.respec.is_some();
    let mut pool = extract_pool_with_context(
        primary_char,
        extra_chars,
        stashes,
        resolver,
        formulas,
        &ExtractPoolOptions {
            ctx: Some(&ctx),
            keep_equipped: opts.keep_equipped.clone(),
            ignore_reqs,
            exclude_equipped: opts.exclude_equipped,
            include_merc_equipped: opts.include_merc_equipped,
            ignore_ids: opts.ignore_ids,
            ..ExtractPoolOptions::default()
        },
    )?;

    let sock = extract_socketables_excluding(
        primary_char,
        extra_chars,
        stashes,
        resolver,
        &ExtractSocketablesOptions {
            theoretical: opts.theoretical,
            ignore_ids: opts.ignore_ids,
            exclude_equipped: opts.exclude_equipped,
            is_merc: ctx.is_merc(),
        },
    );

    let mut eligible = collect_eligible_items(
        primary_char,
        extra_chars,
        stashes,
        resolver,
        &mut CollectEligibleOptions {
            kept_slots: &kept_slots,
            ctx: &ctx,
            formulas,
            set_group_ids: &mut pool.set_group_ids,
            global_set_cache: &mut pool.global_set_cache,
            ignore_reqs,
            no_quest: opts.no_quest,
            exclude_equipped: opts.exclude_equipped,
            include_merc_equipped: opts.include_merc_equipped,
            ignore_ids: opts.ignore_ids,
        },
    );
    let owned_eligible_count = eligible.len();

    let primary_ver = primary_char.version.or_default_d2r();
    let primary_res = resolver.for_version(primary_ver);
    let synthetic_bases = if opts.theoretical_bases {
        synthesize_theoretical_bases(
            primary_res,
            primary_ver,
            &ctx,
            &kept_slots,
            &sock.rune_counts,
            &sock.gem_counts,
            opts.theoretical,
            ignore_reqs,
        )
    } else {
        Vec::new()
    };
    let theoretical_base_count = synthetic_bases.len();
    for sb in &synthetic_bases {
        eligible.push(sb.as_candidate(primary_ver, primary_res));
    }

    let synthetic_uniques = if opts.theoretical_unique {
        synthesize_theoretical_uniques(primary_res, primary_ver, &ctx, &kept_slots, opts.max_rolls)
    } else {
        Vec::new()
    };
    let theoretical_unique_count = synthetic_uniques.len();
    for su in &synthetic_uniques {
        eligible.push(su.as_candidate(primary_ver, primary_res));
    }

    let mut variant_env = VariantBuildEnv {
        formulas,
        ctx: &ctx,
        set_group_ids: &mut pool.set_group_ids,
        global_set_cache: &mut pool.global_set_cache,
        ignore_reqs,
    };
    let candidate_groups = build_candidate_groups(
        &eligible,
        &sock.rune_counts,
        &sock.gem_counts,
        &sock.options,
        opts.theoretical,
        opts.no_quest,
        &mut variant_env,
    );

    let preset_specs = if let Some(merc_base) = &merc_base_opt {
        resolve_merc_presets(
            primary_char,
            &resolver,
            merc_base,
            &MercOptimizeOptions {
                build: opts.build,
                limit: opts.limit,
                keep_gear: opts.keep_equipped.clone(),
                right_skill: opts.right_skill,
                merc_type: None,
                targets: opts.targets,
                target_type: opts.target_type,
                target: opts.merc_target,
                required_auras: opts.required_auras,
                overrides: opts.overrides,
                level_override: opts.level.or_else(|| opts.theoretical.then_some(98)),
                include_procs: opts.include_merc_procs,
                palette: crate::palette::Palette::plain(),
                show_id: false,
            },
        )?
    } else {
        let class = engine_class(primary_char.char_class())?;
        let level_override = opts
            .level
            .or_else(|| opts.theoretical.then_some(THEORETICAL_CHAR_LEVEL));
        resolve_socket_presets(
            class,
            OptimizeInputs {
                primary: primary_char,
                extras: extra_chars,
                stashes,
                resolver,
                formulas,
            },
            &pool.items,
            &pool.charms,
            &SocketPresetOptions {
                build: Some(opts.build),
                max_charm_slots: opts.max_charm_slots,
                keep_equipped: opts.keep_equipped.clone(),
                targets: opts.targets.unwrap_or(1),
                target_type: opts.target_type,
                route: opts.route,
                monsters: opts.monsters,
                left_skill: opts.left_skill,
                right_skill: opts.right_skill,
                overrides: opts.overrides,
                respec: opts.respec.as_ref(),
                char_level_override: level_override,
                user_presets_dir: opts.user_presets_dir,
            },
        )?
    };

    let diff_name = preset_specs
        .first()
        .map(|p| p.diff_name.clone())
        .unwrap_or_else(|| current_difficulty(primary_char).to_string());

    let explicit_min_ll = opts.overrides.and_then(|ov| ov.min_ll).is_some();
    let mut preset_reports = Vec::with_capacity(preset_specs.len());
    for mut preset in preset_specs {
        let filtered_opt = if opts.merc {
            filter_items_for_merc_preset(&pool.items, primary_char, &preset, &opts.keep_equipped)
        } else {
            None
        };
        let preset_items = filtered_opt.as_deref().unwrap_or(&pool.items);
        let filtered_cands_opt = filtered_opt.as_ref().map(|_| {
            let merc_loc = format!("{} Merc Equipped", primary_char.char_name());
            candidate_groups
                .iter()
                .filter(|(cand, _)| cand.slot != "weapon2h" || cand.loc == merc_loc)
                .cloned()
                .collect::<Vec<_>>()
        });
        let preset_cands = filtered_cands_opt.as_deref().unwrap_or(&candidate_groups);
        let mut rep = evaluate_socket_candidates_for_preset(
            preset.title.clone(),
            &preset.constraints,
            preset_items,
            &pool.charms,
            preset_cands,
            preset.diff_name.clone(),
            opts.limit,
        )?;
        rep.uber_mc_boss = preset.uber_mc_boss;
        if opts.merc
            && rep.baseline.is_none()
            && rep.candidates.is_empty()
            && !explicit_min_ll
            && preset.constraints.min_ll > 0
        {
            preset.constraints.min_ll = 0;
            rep = evaluate_socket_candidates_for_preset(
                format!("{} [fallback: LL>=0%]", preset.title),
                &preset.constraints,
                preset_items,
                &pool.charms,
                preset_cands,
                preset.diff_name,
                opts.limit,
            )?;
            rep.uber_mc_boss = preset.uber_mc_boss;
        }
        preset_reports.push(rep);
    }

    Ok(SocketQuestReport {
        char_name: primary_char.char_name().into_owned(),
        char_class,
        char_level,
        diff_name,
        quest_status: get_socket_quest_status(primary_char),
        other_unclaimed: find_unclaimed_socket_quests(extra_chars),
        owned_rune_types: sock.rune_counts.values().filter(|&&c| c > 0).count(),
        owned_gem_types: sock.gem_types_count,
        owned_jewel_count: sock.jewel_count,
        theoretical: opts.theoretical,
        theoretical_base_count,
        theoretical_unique_count,
        eligible_item_count: owned_eligible_count,
        presets: preset_reports,
        no_quest: opts.no_quest,
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use d2savior_core::io::{load_d2i, load_d2s};
    use d2savior_core::loader::{FsDataSource, GameData};
    use d2savior_core::localized_data::LocalizedData;
    use d2savior_core::versions::SaveVersion;

    use super::*;
    use crate::socket_report::format_socket_report;

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("workspace root")
    }

    #[test]
    fn evaluates_socket_quests_and_formats_report() {
        let root = workspace_root();
        let src = FsDataSource::new(root.join("data"));
        let game_data = GameData::load(&src).expect("load game data");
        let loc_data = LocalizedData::load(&src, "enUS").expect("load localized data");
        let formulas = SkillFormulas::load(&src).expect("load skill formulas");
        let resolver = GameDataResolver::new(&game_data, Some(&loc_data), SaveVersion::D2R_3X);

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

        let report = optimize_socket_quests(
            &sorc,
            &[],
            std::slice::from_ref(&stash),
            resolver,
            &formulas,
            &SocketQuestOptions {
                build: "glass",
                limit: 3,
                ..SocketQuestOptions::default()
            },
        )
        .expect("optimize socket quests");
        let text = format_socket_report(&report);
        assert!(text.contains("=== Socket Quest Optimizer: Sorc"));
        assert_eq!(report.presets.len(), 1);
    }

    #[test]
    fn deduplicates_runewords_and_white_base_socket_fills_per_slot() {
        let make_var =
            |item_name: &str,
             slot: &'static str,
             kind: SocketVariantKind,
             rarity: engine::ItemRarity,
             action_label: &str,
             action_parts: Vec<SocketActionPart>| SocketCandidateVariant {
                item_name: item_name.to_owned(),
                item_loc: "Stash Tab 1".to_owned(),
                slot,
                kind,
                action_label: action_label.to_owned(),
                action_parts,
                sockets_range: (4, 4),
                owned: false,
                missing_runes: Vec::new(),
                cube_note: None,
                spec: ItemSpec {
                    rarity,
                    ..ItemSpec::default()
                },
                total_sockets: 4,
            };

        let um_part = |qty: usize| {
            vec![SocketActionPart::Socketable {
                qty,
                label: "Um Rune".to_owned(),
                loc: "Stash Tab 6".to_owned(),
                kind: crate::socket_candidates::SocketableKind::Rune,
            }]
        };

        let exile_best = make_var(
            "Sacred Rondache",
            "shield",
            SocketVariantKind::Runeword,
            engine::ItemRarity::Normal,
            "Exile (Vex+Ohm+Ist+Dol)",
            Vec::new(),
        );
        let exile_worse = make_var(
            "Superior Sacred Rondache",
            "shield",
            SocketVariantKind::Runeword,
            engine::ItemRarity::High,
            "Exile (Vex+Ohm+Ist+Dol)",
            Vec::new(),
        );
        let mut exile_eth_best = make_var(
            "Sacred Rondache (eth best)",
            "shield",
            SocketVariantKind::Runeword,
            engine::ItemRarity::Normal,
            "Exile (Vex+Ohm+Ist+Dol)",
            Vec::new(),
        );
        exile_eth_best.spec.is_ethereal = true;
        let mut exile_eth_worse = make_var(
            "Sacred Rondache (eth worse)",
            "shield",
            SocketVariantKind::Runeword,
            engine::ItemRarity::Normal,
            "Exile (Vex+Ohm+Ist+Dol)",
            Vec::new(),
        );
        exile_eth_worse.spec.is_ethereal = true;
        let sr_4um = make_var(
            "Sacred Rondache",
            "shield",
            SocketVariantKind::Socket,
            engine::ItemRarity::Normal,
            "4x Um Rune [Stash Tab 6]",
            um_part(4),
        );
        let sr_3um = make_var(
            "Sacred Rondache (3os)",
            "shield",
            SocketVariantKind::Socket,
            engine::ItemRarity::Normal,
            "3x Um Rune [Stash Tab 6]",
            um_part(3),
        );
        let royal_3um = make_var(
            "Superior Royal Shield",
            "shield",
            SocketVariantKind::Socket,
            engine::ItemRarity::High,
            "3x Um Rune [Stash Tab 6]",
            um_part(3),
        );
        let spirit_weapon = make_var(
            "Crystal Sword",
            "weapon",
            SocketVariantKind::Runeword,
            engine::ItemRarity::Normal,
            "Spirit (Tal+Thul+Ort+Amn)",
            Vec::new(),
        );
        let shako_um = make_var(
            "Harlequin Crest",
            "helm",
            SocketVariantKind::Socket,
            engine::ItemRarity::Unique,
            "Um Rune [Stash Tab 6]",
            um_part(1),
        );
        let hoz_um = make_var(
            "Herald of Zakarum",
            "shield",
            SocketVariantKind::Socket,
            engine::ItemRarity::Unique,
            "Um Rune [Stash Tab 6]",
            um_part(1),
        );
        let shael_part = |qty: usize| SocketActionPart::Socketable {
            qty,
            label: "Shael Rune".to_owned(),
            loc: "Stash Tab 6".to_owned(),
            kind: crate::socket_candidates::SocketableKind::Rune,
        };
        let mixed_2um_1shael = make_var(
            "Sacred Rondache (mix A)",
            "shield",
            SocketVariantKind::Socket,
            engine::ItemRarity::Normal,
            "2x Um Rune + Shael Rune",
            vec![um_part(2).pop().unwrap(), shael_part(1)],
        );
        let mixed_2um_1shael_reordered = make_var(
            "Royal Shield (mix A dup)",
            "shield",
            SocketVariantKind::Socket,
            engine::ItemRarity::High,
            "Shael Rune + 2x Um Rune",
            vec![shael_part(1), um_part(2).pop().unwrap()],
        );
        let mixed_1um_2shael = make_var(
            "Sacred Targe (mix B)",
            "shield",
            SocketVariantKind::Socket,
            engine::ItemRarity::Normal,
            "Um Rune + 2x Shael Rune",
            vec![um_part(1).pop().unwrap(), shael_part(2)],
        );

        let wins = vec![
            (80, &exile_worse, ()),
            (100, &exile_best, ()),
            (95, &exile_eth_best, ()),
            (90, &exile_eth_worse, ()),
            (75, &sr_4um, ()),
            (70, &sr_3um, ()),
            (65, &royal_3um, ()),
            (60, &spirit_weapon, ()),
            (55, &mixed_2um_1shael, ()),
            (54, &mixed_2um_1shael_reordered, ()),
            (53, &mixed_1um_2shael, ()),
            (50, &shako_um, ()),
            (40, &hoz_um, ()),
        ];

        let top = select_top_wins(wins, 8);
        let names: Vec<(&str, &str)> = top
            .iter()
            .map(|(_, v, _)| (v.item_name.as_str(), v.action_label.as_str()))
            .collect();
        assert_eq!(
            names,
            vec![
                ("Sacred Rondache", "Exile (Vex+Ohm+Ist+Dol)"),
                ("Sacred Rondache (eth best)", "Exile (Vex+Ohm+Ist+Dol)"),
                ("Sacred Rondache", "4x Um Rune [Stash Tab 6]"),
                ("Crystal Sword", "Spirit (Tal+Thul+Ort+Amn)"),
                ("Sacred Rondache (mix A)", "2x Um Rune + Shael Rune"),
                ("Sacred Targe (mix B)", "Um Rune + 2x Shael Rune"),
                ("Harlequin Crest", "Um Rune [Stash Tab 6]"),
                ("Herald of Zakarum", "Um Rune [Stash Tab 6]"),
            ]
        );
    }
}
