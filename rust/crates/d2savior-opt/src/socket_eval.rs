//! Multi-threaded evaluation and preset orchestration for Larzuk Socket Quest optimization.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use d2savior_core::d2s_struct::D2SStruct;
use d2savior_core::resolver::GameDataResolver;
use d2savior_core::stash::SharedStash;
use d2savior_core::stats::current_difficulty;
use engine::{
    BuildConstraints, BuildResult, CharmSpec, ItemSpec, optimize_builds_core,
    optimize_builds_with_baseline, score_of_result_core,
};

use crate::common::{
    KeepGearSpec, TargetType, effective_char_level, parse_keep_gear, validate_supported_class,
};
use crate::extract::{ExtractPoolOptions, extract_pool_with_context, resolve_extraction_context};
use crate::presets::ConstraintOverrides;
use crate::profiles::{OptimizerProfile, ProfileError, SocketPresetOptions};
use crate::skill_tables::{SkillFormulas, SkillOverride};
use crate::socket_candidates::{
    CandidateItem, CollectEligibleOptions, THEORETICAL_CHAR_LEVEL, collect_eligible_items,
    extract_socketables, find_unclaimed_socket_quests, get_socket_quest_status,
};
use crate::socket_report::{PresetSocketReport, SocketQuestReport, SocketUpgradeResult};
use crate::socket_variants::{SocketCandidateVariant, VariantBuildEnv, build_candidate_groups};

/// Options for [`optimize_socket_quests`].
#[derive(Debug, Clone)]
pub struct SocketQuestOptions<'a> {
    pub build: &'a str,
    pub max_charm_slots: i32,
    pub limit: usize,
    pub keep_equipped: KeepGearSpec,
    pub targets: i32,
    pub target_type: TargetType,
    pub left_skill: Option<SkillOverride>,
    pub right_skill: Option<SkillOverride>,
    pub overrides: Option<&'a ConstraintOverrides>,
    pub theoretical: bool,
    pub no_quest: bool,
    pub user_presets_dir: Option<&'a Path>,
}

impl Default for SocketQuestOptions<'_> {
    fn default() -> Self {
        Self {
            build: "all",
            max_charm_slots: 23,
            limit: 5,
            keep_equipped: KeepGearSpec::None,
            targets: 1,
            target_type: TargetType::Champion,
            left_skill: None,
            right_skill: None,
            overrides: None,
            theoretical: false,
            no_quest: false,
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

fn score_tuple_to_vec(t: (i32, i32, i32, i32, i32, i32, i32, i32, i32, i32)) -> Vec<i64> {
    vec![
        i64::from(t.0),
        i64::from(t.1),
        i64::from(t.2),
        i64::from(t.3),
        i64::from(t.4),
        i64::from(t.5),
        i64::from(t.6),
        i64::from(t.7),
        i64::from(t.8),
        i64::from(t.9),
    ]
}

fn extra_improvement_key(res: &BuildResult) -> Vec<i64> {
    vec![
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

fn evaluate_candidate_groups(
    base_items: &[ItemSpec],
    charms: &[CharmSpec],
    c1: &BuildConstraints,
    baseline: Option<&BuildResult>,
    active_groups: &[(&CandidateItem<'_>, &[SocketCandidateVariant])],
) -> Result<Vec<Vec<BuildResult>>, ProfileError> {
    let mut filtered_base_by_slot: HashMap<&'static str, Vec<ItemSpec>> = HashMap::new();
    for &(cand, _) in active_groups {
        filtered_base_by_slot.entry(cand.slot).or_insert_with(|| {
            base_items
                .iter()
                .filter(|it| !slot_excluded_for_cand(cand.slot, &it.slot))
                .cloned()
                .collect()
        });
    }

    let eval_one = |cand: &CandidateItem<'_>,
                    variants: &[SocketCandidateVariant]|
     -> Result<Vec<BuildResult>, String> {
        let base_slice = &filtered_base_by_slot[cand.slot];
        let mut trial_items = Vec::with_capacity(base_slice.len() + variants.len());
        trial_items.extend_from_slice(base_slice);
        trial_items.extend(variants.iter().map(|v| v.spec.clone()));
        optimize_builds_with_baseline(&trial_items, charms, c1, baseline)
    };

    if active_groups.len() <= 1 {
        return active_groups
            .iter()
            .map(|&(cand, vars)| eval_one(cand, vars).map_err(ProfileError::Engine))
            .collect();
    }

    let max_workers = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(4)
        .min(active_groups.len());
    let next_idx = AtomicUsize::new(0);
    let mut slots: Vec<Option<Result<Vec<BuildResult>, String>>> =
        (0..active_groups.len()).map(|_| None).collect();

    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(max_workers);
        for _ in 0..max_workers {
            let next_ref = &next_idx;
            let eval_ref = &eval_one;
            handles.push(scope.spawn(move || {
                let mut local = Vec::new();
                loop {
                    let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                    if idx >= active_groups.len() {
                        break;
                    }
                    let (cand, vars) = active_groups[idx];
                    local.push((idx, eval_ref(cand, vars)));
                }
                local
            }));
        }
        for handle in handles {
            if let Ok(local) = handle.join() {
                for (idx, res) in local {
                    slots[idx] = Some(res);
                }
            }
        }
    });

    let mut out = Vec::with_capacity(active_groups.len());
    for slot in slots {
        let res = slot
            .unwrap_or_else(|| Err("socket evaluation worker thread panicked".to_owned()))
            .map_err(ProfileError::Engine)?;
        out.push(res);
    }
    Ok(out)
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

    let base_res_list =
        optimize_builds_core(base_items, charms, &c1).map_err(ProfileError::Engine)?;
    let baseline = base_res_list.into_iter().next();

    let mode = c1.mode.clone();
    let offense = c1.offense.clone();
    let has_aura = c1.skills.melee().is_some_and(|m| m.has_aura);

    let (base_score, base_extra) = match &baseline {
        Some(base) => (
            score_tuple_to_vec(score_of_result_core(base, &c1).map_err(ProfileError::Engine)?),
            extra_improvement_key(base),
        ),
        None => (Vec::new(), Vec::new()),
    };

    let active_groups: Vec<(&CandidateItem<'_>, &[SocketCandidateVariant])> = candidate_groups
        .iter()
        .filter(|(_, vars)| !vars.is_empty())
        .map(|(cand, vars)| (*cand, vars.as_slice()))
        .collect();

    let group_results =
        evaluate_candidate_groups(base_items, charms, &c1, baseline.as_ref(), &active_groups)?;

    type SocketRankKey = (u8, Vec<i64>, Vec<i64>, u8, i32);
    let mut wins: Vec<(SocketRankKey, SocketUpgradeResult)> = Vec::new();
    for (&(cand, variants), res_list) in active_groups.iter().zip(group_results) {
        let Some(res) = res_list.into_iter().next() else {
            continue;
        };
        let by_key: HashMap<(&str, &str), &SocketCandidateVariant> = variants
            .iter()
            .map(|v| ((v.spec.name.as_str(), v.spec.loc.as_str()), v))
            .collect();
        let Some(chosen_variant) = res
            .items
            .iter()
            .find_map(|it| by_key.get(&(it.name.as_str(), it.loc.as_str())).copied())
        else {
            continue;
        };

        let cand_score =
            score_tuple_to_vec(score_of_result_core(&res, &c1).map_err(ProfileError::Engine)?);
        let cand_extra = extra_improvement_key(&res);
        if baseline.is_some()
            && (cand_score.as_slice(), cand_extra.as_slice())
                <= (base_score.as_slice(), base_extra.as_slice())
        {
            continue;
        }

        let unlocked = baseline.is_none();
        let rank_key = (
            u8::from(unlocked),
            cand_score.clone(),
            cand_extra.clone(),
            u8::from(chosen_variant.owned),
            -cand.locality_rank,
        );
        wins.push((
            rank_key,
            SocketUpgradeResult {
                variant: chosen_variant.clone(),
                baseline: baseline.clone(),
                result: res,
                unlocked_feasibility: unlocked,
                score_key: cand_score,
                extra_key: cand_extra,
            },
        ));
    }

    wins.sort_by(|a, b| b.0.cmp(&a.0));
    let top_wins: Vec<SocketUpgradeResult> = wins.into_iter().take(limit).map(|(_, r)| r).collect();

    Ok(PresetSocketReport {
        title,
        mode,
        offense,
        has_aura,
        diff_name,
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
    validate_supported_class(primary_char)?;
    let profile = OptimizerProfile::for_class(primary_char.char_class())?;

    let char_level = effective_char_level(primary_char);
    let level_override = opts.theoretical.then_some(THEORETICAL_CHAR_LEVEL);
    let kept_slots = parse_keep_gear(&opts.keep_equipped)?;
    let ctx = resolve_extraction_context(
        primary_char,
        None,
        opts.left_skill,
        opts.right_skill,
        opts.targets,
        level_override,
    );

    let mut pool = extract_pool_with_context(
        primary_char,
        extra_chars,
        stashes,
        resolver,
        formulas,
        &ExtractPoolOptions {
            ctx: Some(&ctx),
            keep_equipped: opts.keep_equipped.clone(),
            ignore_reqs: opts.theoretical,
            ..ExtractPoolOptions::default()
        },
    )?;

    let sock = extract_socketables(
        primary_char,
        extra_chars,
        stashes,
        resolver,
        opts.theoretical,
    );

    let eligible = collect_eligible_items(
        primary_char,
        extra_chars,
        stashes,
        resolver,
        formulas,
        &mut pool.set_group_ids,
        &mut pool.global_set_cache,
        &CollectEligibleOptions {
            kept_slots: &kept_slots,
            ctx: &ctx,
            ignore_reqs: opts.theoretical,
            no_quest: opts.no_quest,
        },
    );

    let mut variant_env = VariantBuildEnv {
        formulas,
        ctx: &ctx,
        set_group_ids: &mut pool.set_group_ids,
        global_set_cache: &mut pool.global_set_cache,
        ignore_reqs: opts.theoretical,
    };
    let candidate_groups = build_candidate_groups(
        &eligible,
        &sock.rune_counts,
        &sock.options,
        opts.theoretical,
        opts.no_quest,
        &mut variant_env,
    );

    let preset_specs = profile.resolve_socket_presets(
        primary_char,
        &pool.items,
        &pool.charms,
        extra_chars,
        stashes,
        resolver,
        formulas,
        &SocketPresetOptions {
            build: opts.build,
            max_charm_slots: opts.max_charm_slots,
            keep_equipped: opts.keep_equipped.clone(),
            targets: opts.targets,
            target_type: opts.target_type,
            left_skill: opts.left_skill,
            right_skill: opts.right_skill,
            overrides: opts.overrides,
            char_level_override: level_override,
            user_presets_dir: opts.user_presets_dir,
        },
    )?;

    let diff_name = preset_specs
        .first()
        .map(|(_, _, d)| d.clone())
        .unwrap_or_else(|| current_difficulty(primary_char).to_string());

    let mut preset_reports = Vec::with_capacity(preset_specs.len());
    for (title, constraints, p_diff) in preset_specs {
        preset_reports.push(evaluate_socket_candidates_for_preset(
            title,
            &constraints,
            &pool.items,
            &pool.charms,
            &candidate_groups,
            p_diff,
            opts.limit,
        )?);
    }

    Ok(SocketQuestReport {
        char_name: primary_char.char_name().into_owned(),
        char_class_name: ctx.char_class.to_string(),
        char_level,
        diff_name,
        quest_status: get_socket_quest_status(primary_char),
        other_unclaimed: find_unclaimed_socket_quests(extra_chars),
        owned_rune_types: sock.rune_counts.values().filter(|&&c| c > 0).count(),
        owned_gem_types: sock.gem_types_count,
        owned_jewel_count: sock.jewel_count,
        theoretical: opts.theoretical,
        eligible_item_count: eligible.len(),
        presets: preset_reports,
        no_quest: opts.no_quest,
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use d2savior_core::io::{D2iContent, load_d2i, load_d2s};
    use d2savior_core::loader::{FsDataSource, GameData};
    use d2savior_core::localized_data::LocalizedData;
    use d2savior_core::versions::SaveVersion;

    use super::*;
    use crate::socket_report::format_socket_report;

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .expect("workspace root")
    }

    #[test]
    fn evaluates_socket_quests_and_formats_report() {
        let root = workspace_root();
        let src = FsDataSource::new(root.join("d2savior/data"));
        let game_data = GameData::load(&src).expect("load game data");
        let loc_data = LocalizedData::load(&src, "enUS").expect("load localized data");
        let formulas = SkillFormulas::load(&src).expect("load skill formulas");
        let resolver = GameDataResolver::new(&game_data, Some(&loc_data), SaveVersion::D2R_3X);

        let (sorc, _) =
            load_d2s(root.join("tests/fixtures/Sorc.d2s"), &game_data).expect("load Sorc.d2s");
        let stash = match load_d2i(
            root.join("tests/fixtures/ModernSharedStashSoftCoreV2.d2i"),
            &game_data,
        )
        .expect("load stash")
        .0
        {
            D2iContent::Stash(s) => s,
            D2iContent::Item(_) => panic!("expected stash"),
        };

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
}
