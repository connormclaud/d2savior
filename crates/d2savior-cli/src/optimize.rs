//! `d2savior optimize` (`optimize`, `optimize socket`, `optimize respec`) subcommand.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Args, Parser};
use d2savior_core::d2s_struct::D2SStruct;
use d2savior_core::io::{D2iContent, load_d2i, load_d2s};
use d2savior_core::loader::GameData;
use d2savior_core::resolver::GameDataContext;
use d2savior_core::stash::SharedStash;
use d2savior_opt::common::{
    KeepGearSpec, SUPPORTED_OPTIMIZER_CLASSES, TargetType, parse_keep_gear,
    supported_classes_label, validate_supported_class,
};
use d2savior_opt::extract::{ExtractPoolOptions, extract_pool};
use d2savior_opt::presets::{
    ConstraintOverrides, allowed_classes_for_expr, list_presets, resolve_build_expr,
};
use d2savior_opt::profiles::{OptimizeRunOptions, OptimizerProfile};
use d2savior_opt::respec::{
    RespecBudget, SkillTree, apply_skill_plan, compute_respec_budget, format_skill_plan,
    plan_respec_skills, resolve_respec_skill_spec,
};
use d2savior_opt::skill_tables::{SkillFormulas, SkillOverride};
use d2savior_opt::socket_eval::{SocketQuestOptions, optimize_socket_quests};
use d2savior_opt::socket_report::format_socket_report;

use crate::common::{SaveFileKind, report_parse_error, resolve_and_save_targets};
use crate::config::get_presets_dir;
use crate::{CommonArgs, open_data_source, writeln_stdout};

const OPTIMIZE_VALUE_OPTS: &[&str] = &[
    "--lang",
    "--data-dir",
    "--char",
    "-b",
    "--build",
    "--charm-slots",
    "--limit",
    "--targets",
    "--target-type",
    "--left-skill",
    "--right-skill",
    "--mode",
    "--min-fcr",
    "--min-fhr",
    "--min-fr",
    "--min-lr",
    "--min-cr",
    "--min-pr",
    "--min-frw",
    "--min-ias",
    "--min-cb",
    "--min-ll",
    "--min-pdr",
    "--min-mf",
    "--min-dps",
    "--min-block",
    "--level",
];

#[derive(Debug, Args)]
struct SharedOptimizeArgs {
    #[command(flatten)]
    common: CommonArgs,

    /// Target character name (Sorceress or Paladin; can also be passed positionally)
    #[arg(long)]
    char: Option<String>,

    /// Build preset expression: a preset name, 'a+b' (merge), 'a,b' (multi-run), or any name from --list-builds
    #[arg(short = 'b', long, default_value = "all")]
    build: String,

    /// List all available built-in and user build presets and exit
    #[arg(long)]
    list_builds: bool,

    /// Maximum inventory charm slots to allocate
    #[arg(long, default_value_t = 23)]
    charm_slots: i32,

    /// Keep currently equipped active gear slots (all, weapon, jewelry, armor, or '+' combinations)
    #[arg(long, value_name = "SLOTS", num_args = 0..=1, default_missing_value = "all")]
    keep_gear: Option<String>,

    /// Number of simultaneous targets for AoE DPS (e.g. 1=boss, 3=pack)
    #[arg(long, default_value_t = 1)]
    targets: i32,

    /// Target monster class for AR/CTH: champion (default), boss, or trash
    #[arg(long, value_parser = ["boss", "champion", "trash"])]
    target_type: Option<String>,

    /// Override left-click active skill (e.g. ice-blast, glacial-spike, zeal, attack, none)
    #[arg(long)]
    left_skill: Option<String>,

    /// Override right-click active skill (e.g. blizzard, holy-fire, holy-freeze, holy-shock)
    #[arg(long)]
    right_skill: Option<String>,

    /// Override search mode (power, mf, max-res, speed, leveling, leveling-res)
    #[arg(long, value_name = "MODE")]
    mode: Option<String>,

    /// Require Cannot Be Frozen
    #[arg(long, overrides_with = "no_cbf")]
    cbf: bool,

    /// Do not require Cannot Be Frozen
    #[arg(long, overrides_with = "cbf")]
    no_cbf: bool,

    /// Allow Magic Find gear
    #[arg(long, overrides_with = "no_mf")]
    mf: bool,

    /// Disallow Magic Find gear
    #[arg(long, overrides_with = "mf")]
    no_mf: bool,

    /// Minimum FCR floor
    #[arg(long, value_name = "N")]
    min_fcr: Option<i32>,

    /// Minimum FHR floor
    #[arg(long, value_name = "N")]
    min_fhr: Option<i32>,

    /// Minimum fire resist floor
    #[arg(long, value_name = "N", allow_hyphen_values = true)]
    min_fr: Option<i32>,

    /// Minimum lightning resist floor
    #[arg(long, value_name = "N", allow_hyphen_values = true)]
    min_lr: Option<i32>,

    /// Minimum cold resist floor
    #[arg(long, value_name = "N", allow_hyphen_values = true)]
    min_cr: Option<i32>,

    /// Minimum poison resist floor
    #[arg(long, value_name = "N", allow_hyphen_values = true)]
    min_pr: Option<i32>,

    /// Ignore poison resist floor and exclude poison resist from leveling resist optimization
    #[arg(long)]
    ignore_pr: bool,

    /// Minimum Faster Run/Walk floor
    #[arg(long, value_name = "N")]
    min_frw: Option<i32>,

    /// Minimum IAS floor
    #[arg(long, value_name = "N")]
    min_ias: Option<i32>,

    /// Minimum Crushing Blow floor
    #[arg(long, value_name = "N")]
    min_cb: Option<i32>,

    /// Minimum Life Leech floor
    #[arg(long, value_name = "N")]
    min_ll: Option<i32>,

    /// Minimum Physical Damage Reduction floor
    #[arg(long, value_name = "N")]
    min_pdr: Option<i32>,

    /// Minimum Magic Find floor
    #[arg(long, value_name = "N")]
    min_mf: Option<i32>,

    /// Minimum effective DPS floor
    #[arg(long, value_name = "N")]
    min_dps: Option<i32>,

    /// Minimum block chance % floor (0-75)
    #[arg(long, value_name = "N")]
    min_block: Option<i32>,

    /// Require maximum block chance (shorthand for --min-block 75)
    #[arg(long)]
    max_block: bool,
}

#[derive(Debug, Parser)]
#[command(
    name = "d2savior optimize",
    about = "Optimize Sorceress or Paladin leveling builds across characters and shared stash (use 'optimize socket' for Larzuk's Socket Quest or 'optimize respec' for stat allocation)"
)]
struct OptimizeArgs {
    #[command(flatten)]
    shared: SharedOptimizeArgs,

    /// Maximum top options to show per build preset
    #[arg(long, default_value_t = 3)]
    limit: usize,
}

#[derive(Debug, Parser)]
#[command(
    name = "d2savior optimize socket",
    about = "Find the best unsocketed gear or runeword base for Larzuk's Socket Quest across characters and shared stash"
)]
struct OptimizeSocketArgs {
    #[command(flatten)]
    shared: SharedOptimizeArgs,

    /// Maximum top options to show per build preset
    #[arg(long, default_value_t = 5)]
    limit: usize,

    /// Evaluate theoretical runes, perfect gems, and runewords for a lvl 99 respec unbound by current level and Str/Dex requirements
    #[arg(long, alias = "ideal")]
    theoretical: bool,

    /// Evaluate only existing open sockets on already-socketed items without using Larzuk's Socket Quest
    #[arg(long)]
    no_quest: bool,
}

#[derive(Debug, Parser)]
#[command(
    name = "d2savior optimize respec",
    about = "Jointly optimize gear, charms, and Str/Dex/Vit stat allocation for a character respec"
)]
struct OptimizeRespecArgs {
    #[command(flatten)]
    shared: SharedOptimizeArgs,

    /// Maximum top options to show per build preset
    #[arg(long, default_value_t = 3)]
    limit: usize,

    /// Target character level (1-99) to plan respec stat allocation for (default: current level)
    #[arg(long, value_name = "N")]
    level: Option<i32>,
}

fn is_valid_keep_gear_expr(token: &str) -> bool {
    parse_keep_gear(&KeepGearSpec::Expr(token.to_owned())).is_ok()
}

fn has_other_optimize_target(argv: &[OsString]) -> bool {
    let mut i = 0;
    while i < argv.len() {
        let Some(tok) = argv[i].to_str() else {
            return true;
        };
        if tok == "--" {
            return i + 1 < argv.len();
        }
        if tok == "--char" || tok.starts_with("--char=") {
            return true;
        }
        if tok == "--keep-gear" {
            let has_val = argv
                .get(i + 1)
                .and_then(|s| s.to_str())
                .is_some_and(|s| !s.starts_with('-'));
            i += if has_val { 2 } else { 1 };
            continue;
        }
        if OPTIMIZE_VALUE_OPTS.contains(&tok) {
            i += 2;
            continue;
        }
        if tok.starts_with('-') {
            i += 1;
            continue;
        }
        return true;
    }
    false
}

/// Prevent bare `--keep-gear` from greedily consuming a following positional target.
fn normalize_keep_gear_argv(argv: &[OsString]) -> Vec<OsString> {
    if !argv.iter().any(|s| s == "--keep-gear") {
        return argv.to_vec();
    }
    let has_other_target = has_other_optimize_target(argv);
    let mut out = Vec::with_capacity(argv.len());
    let mut i = 0;
    while i < argv.len() {
        let tok = &argv[i];
        if tok == "--" {
            out.extend_from_slice(&argv[i..]);
            break;
        }
        if tok == "--keep-gear"
            && let Some(nxt_os) = argv.get(i + 1)
            && let Some(nxt) = nxt_os.to_str()
            && !nxt.starts_with('-')
        {
            if is_valid_keep_gear_expr(nxt) {
                out.push(OsString::from(format!("--keep-gear={nxt}")));
                i += 2;
                continue;
            }
            let lower = nxt.to_ascii_lowercase();
            let is_path =
                Path::new(nxt).exists() || lower.ends_with(".d2s") || lower.ends_with(".d2i");
            if is_path || (!nxt.contains('+') && !has_other_target) {
                out.push(OsString::from("--keep-gear=all"));
                i += 1;
                continue;
            }
        }
        out.push(tok.clone());
        i += 1;
    }
    out
}

fn split_optimize_targets(
    raw_targets: &[PathBuf],
    explicit_char: Option<&str>,
) -> (Option<String>, Vec<PathBuf>) {
    let mut char_name: Option<String> = explicit_char.map(str::to_owned);
    let mut paths = Vec::new();
    for entry in raw_targets {
        let lower = entry.to_string_lossy().to_ascii_lowercase();
        let is_save_ext = lower.ends_with(".d2s") || lower.ends_with(".d2i");
        if entry.exists() || is_save_ext {
            if char_name.is_none()
                && lower.ends_with(".d2s")
                && let Some(stem) = entry.file_stem().and_then(OsStr::to_str)
            {
                char_name = Some(stem.to_owned());
            }
            paths.push(entry.clone());
        } else if char_name.is_none() {
            char_name = Some(entry.to_string_lossy().into_owned());
        } else {
            paths.push(entry.clone());
        }
    }
    (char_name, paths)
}

fn resolve_primary_optimize_char(
    mut chars: Vec<D2SStruct>,
    target_name: Option<&str>,
    build: &str,
    user_presets_dir: Option<&Path>,
) -> Result<(D2SStruct, Vec<D2SStruct>), String> {
    if let Some(target) = target_name {
        if let Some(pos) = chars
            .iter()
            .position(|ch| ch.char_name().eq_ignore_ascii_case(target))
        {
            let primary = chars.remove(pos);
            return Ok((primary, chars));
        }
        return Err(format!(
            "Error: Character '{target}' not found in target saves"
        ));
    }

    let allowed = allowed_classes_for_expr(build, user_presets_dir);
    let (class_label, no_cls_msg) = if allowed == SUPPORTED_OPTIMIZER_CLASSES {
        (
            "optimizable".to_owned(),
            supported_classes_label(&SUPPORTED_OPTIMIZER_CLASSES),
        )
    } else {
        let lbl = supported_classes_label(&allowed);
        (lbl.clone(), lbl)
    };

    let matching_indices: Vec<usize> = chars
        .iter()
        .enumerate()
        .filter_map(|(i, ch)| allowed.contains(&ch.char_class()).then_some(i))
        .collect();
    if matching_indices.is_empty() {
        return Err(format!(
            "Error: No {no_cls_msg} character found in target saves"
        ));
    }
    if matching_indices.len() > 1 {
        let names: Vec<String> = matching_indices
            .iter()
            .map(|&i| chars[i].char_name().into_owned())
            .collect();
        return Err(format!(
            "Error: Multiple {class_label} characters found ({}); specify a character name",
            names.join(", ")
        ));
    }

    let primary = chars.remove(matching_indices[0]);
    Ok((primary, chars))
}

fn load_optimize_pool(
    files: &[PathBuf],
    target_name: Option<&str>,
    game_data: &GameData,
    build: &str,
    user_presets_dir: Option<&Path>,
) -> Result<(D2SStruct, Vec<D2SStruct>, Vec<SharedStash>), String> {
    let mut chars = Vec::new();
    let mut stashes = Vec::new();
    for path in files {
        match SaveFileKind::from_path(path) {
            Some(SaveFileKind::Char) => match load_d2s(path, game_data) {
                Ok((ch, _)) => chars.push(ch),
                Err(err) => report_parse_error(path, &err, false),
            },
            Some(SaveFileKind::Stash) => match load_d2i(path, game_data) {
                Ok((D2iContent::Stash(stash), _)) => stashes.push(stash),
                Ok((D2iContent::Item(_), _)) => {}
                Err(err) => report_parse_error(path, &err, false),
            },
            None => {}
        }
    }

    let (primary, extras) =
        resolve_primary_optimize_char(chars, target_name, build, user_presets_dir)?;

    validate_supported_class(&primary).map_err(|e| format!("Error: {e}"))?;
    let cname = primary.char_name();
    resolve_build_expr(
        build,
        primary.char_class(),
        None,
        user_presets_dir,
        Some(cname.as_ref()),
    )
    .map_err(|e| format!("Error: {e}"))?;

    Ok((primary, extras, stashes))
}

fn build_overrides(shared: &SharedOptimizeArgs) -> Option<ConstraintOverrides> {
    let require_cbf = if shared.cbf {
        Some(true)
    } else if shared.no_cbf {
        Some(false)
    } else {
        None
    };
    let allow_mf = if shared.mf {
        Some(true)
    } else if shared.no_mf {
        Some(false)
    } else {
        None
    };
    let eff_min_block = if shared.max_block {
        Some(75)
    } else {
        shared.min_block
    };
    let min_pr = if shared.ignore_pr {
        Some(0)
    } else {
        shared.min_pr
    };
    let overrides = ConstraintOverrides {
        mode: shared.mode.clone(),
        allow_mf,
        require_cbf,
        min_fcr: shared.min_fcr,
        min_fhr: shared.min_fhr,
        min_fr: shared.min_fr,
        min_lr: shared.min_lr,
        min_cr: shared.min_cr,
        min_pr,
        ignore_pr: shared.ignore_pr.then_some(true),
        no_ctc_teleport: None,
        min_frw: shared.min_frw,
        min_ias: shared.min_ias,
        min_cb: shared.min_cb,
        min_ll: shared.min_ll,
        min_pdr: shared.min_pdr,
        min_mf: shared.min_mf,
        min_dps: shared.min_dps,
        min_block: eff_min_block,
    };
    (overrides != ConstraintOverrides::default()).then_some(overrides)
}

fn keep_gear_spec(raw: Option<&str>) -> KeepGearSpec {
    match raw {
        None => KeepGearSpec::None,
        Some(s) => KeepGearSpec::Expr(s.to_owned()),
    }
}

struct PreparedOptimize {
    data_source: crate::CliDataSource,
    ctx: GameDataContext,
    formulas: SkillFormulas,
    primary: D2SStruct,
    extras: Vec<D2SStruct>,
    stashes: Vec<SharedStash>,
    overrides: Option<ConstraintOverrides>,
    keep_gear: KeepGearSpec,
    left_skill: Option<SkillOverride>,
    right_skill: Option<SkillOverride>,
    target_type: Option<TargetType>,
    user_presets_dir: Option<PathBuf>,
}

enum PrepareOutcome {
    Ready(Box<PreparedOptimize>),
    Exit(ExitCode),
}

fn prepare_optimize(shared: &SharedOptimizeArgs, level_opt: Option<i32>) -> Result<PrepareOutcome> {
    let user_presets_dir = if shared.common.no_config {
        None
    } else {
        Some(get_presets_dir())
    };

    if shared.list_builds {
        let entries = list_presets(user_presets_dir.as_deref());
        if entries.is_empty() {
            let _ = writeln_stdout(format_args!("No build presets found."))?;
            return Ok(PrepareOutcome::Exit(ExitCode::SUCCESS));
        }
        let col_w = entries.iter().map(|e| e.name.len()).max().unwrap_or(0) + 2;
        for e in entries {
            let cls_tag = e
                .char_class
                .as_deref()
                .map(|c| format!("  [{c}]"))
                .unwrap_or_default();
            let src_tag = if e.source_label == "built-in" {
                String::new()
            } else {
                format!("  ({})", e.source_label)
            };
            if !writeln_stdout(format_args!("  {:<col_w$}{cls_tag}{src_tag}", e.name))? {
                break;
            }
        }
        return Ok(PrepareOutcome::Exit(ExitCode::SUCCESS));
    }

    if shared.targets < 1 {
        eprintln!("Error: --targets must be >= 1");
        return Ok(PrepareOutcome::Exit(ExitCode::from(2)));
    }
    if let Some(mb) = shared.min_block
        && !(0..=75).contains(&mb)
    {
        eprintln!("Error: --min-block must be between 0 and 75");
        return Ok(PrepareOutcome::Exit(ExitCode::from(2)));
    }
    if let Some(lvl) = level_opt
        && !(1..=99).contains(&lvl)
    {
        eprintln!("Error: --level must be between 1 and 99");
        return Ok(PrepareOutcome::Exit(ExitCode::from(2)));
    }

    let keep_gear = keep_gear_spec(shared.keep_gear.as_deref());
    if let Err(err) = parse_keep_gear(&keep_gear) {
        eprintln!("Error: {err}");
        return Ok(PrepareOutcome::Exit(ExitCode::from(2)));
    }

    let target_type = match shared.target_type.as_deref() {
        Some(raw) => match TargetType::parse(raw) {
            Ok(tt) => Some(tt),
            Err(err) => {
                eprintln!("Error: {err}");
                return Ok(PrepareOutcome::Exit(ExitCode::from(2)));
            }
        },
        None => None,
    };

    let data_source = open_data_source(shared.common.data_dir.as_deref())?;
    let formulas = SkillFormulas::load(&data_source).context("failed to load skill formulas")?;

    let left_skill = match shared.left_skill.as_deref() {
        Some(raw) => match formulas.resolve_skill_override(raw) {
            Ok(ov) => Some(ov),
            Err(err) => {
                eprintln!("Error: {err}");
                return Ok(PrepareOutcome::Exit(ExitCode::from(2)));
            }
        },
        None => None,
    };
    let right_skill = match shared.right_skill.as_deref() {
        Some(raw) => match formulas.resolve_skill_override(raw) {
            Ok(ov) => Some(ov),
            Err(err) => {
                eprintln!("Error: {err}");
                return Ok(PrepareOutcome::Exit(ExitCode::from(2)));
            }
        },
        None => None,
    };

    let (target_char, target_paths) =
        split_optimize_targets(&shared.common.file_path, shared.char.as_deref());
    let files_to_process = resolve_and_save_targets(&target_paths, shared.common.no_config);
    if files_to_process.is_empty() {
        return Ok(PrepareOutcome::Exit(ExitCode::FAILURE));
    }

    let lang_key = shared.common.lang.as_deref().unwrap_or("enUS");
    let ctx = GameDataContext::load(&data_source, lang_key)
        .with_context(|| format!("failed to load game data from {}", data_source.describe()))?;

    let (primary, extras, stashes) = match load_optimize_pool(
        &files_to_process,
        target_char.as_deref(),
        &ctx.game_data,
        &shared.build,
        user_presets_dir.as_deref(),
    ) {
        Ok(pool) => pool,
        Err(msg) => {
            eprintln!("{msg}");
            return Ok(PrepareOutcome::Exit(ExitCode::FAILURE));
        }
    };

    let overrides = build_overrides(shared);
    Ok(PrepareOutcome::Ready(Box::new(PreparedOptimize {
        data_source,
        ctx,
        formulas,
        primary,
        extras,
        stashes,
        overrides,
        keep_gear,
        left_skill,
        right_skill,
        target_type,
        user_presets_dir,
    })))
}

fn run_profile_optimize(
    prep: PreparedOptimize,
    shared: &SharedOptimizeArgs,
    limit: usize,
    respec: Option<&RespecBudget>,
) -> Result<ExitCode> {
    let resolver = prep.ctx.resolver(prep.primary.version.or_default_d2r());
    let primary_inv_loc = format!("{} Inv", prep.primary.char_name());
    let (items, charms) = match extract_pool(
        &prep.primary,
        &prep.extras,
        &prep.stashes,
        resolver,
        &prep.formulas,
        &ExtractPoolOptions {
            keep_equipped: prep.keep_gear.clone(),
            left_skill: prep.left_skill,
            right_skill: prep.right_skill,
            targets: shared.targets,
            char_level_override: respec.map(|r| r.char_level),
            ..ExtractPoolOptions::default()
        },
    ) {
        Ok(pair) => pair,
        Err(err) => {
            eprintln!("Error: {err}");
            return Ok(ExitCode::FAILURE);
        }
    };

    let profile = match OptimizerProfile::for_class(prep.primary.char_class()) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("Error: {err}");
            return Ok(ExitCode::FAILURE);
        }
    };
    let reports = match profile.run_optimize(
        &prep.primary,
        &prep.extras,
        &prep.stashes,
        &items,
        &charms,
        resolver,
        &prep.formulas,
        &OptimizeRunOptions {
            build: &shared.build,
            charm_slots: shared.charm_slots,
            limit,
            keep_gear: prep.keep_gear,
            targets: shared.targets,
            target_type: prep.target_type,
            left_skill: prep.left_skill,
            right_skill: prep.right_skill,
            overrides: prep.overrides.as_ref(),
            respec,
            user_presets_dir: prep.user_presets_dir.as_deref(),
            primary_inv_loc: Some(&primary_inv_loc),
        },
    ) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("Error: {err}");
            return Ok(ExitCode::FAILURE);
        }
    };

    for report in reports {
        if !writeln_stdout(format_args!("{report}\n"))? {
            break;
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_optimize_socket(argv: &[OsString]) -> Result<ExitCode> {
    let norm = normalize_keep_gear_argv(argv);
    let args = OptimizeSocketArgs::parse_from(
        std::iter::once(OsStr::new("d2savior optimize socket"))
            .chain(norm.iter().map(OsString::as_os_str)),
    );
    let prep = match prepare_optimize(&args.shared, None)? {
        PrepareOutcome::Ready(p) => *p,
        PrepareOutcome::Exit(code) => return Ok(code),
    };
    let resolver = prep.ctx.resolver(prep.primary.version.or_default_d2r());

    let report = match optimize_socket_quests(
        &prep.primary,
        &prep.extras,
        &prep.stashes,
        resolver,
        &prep.formulas,
        &SocketQuestOptions {
            build: &args.shared.build,
            max_charm_slots: args.shared.charm_slots,
            limit: args.limit,
            keep_equipped: prep.keep_gear,
            targets: args.shared.targets,
            target_type: prep.target_type.unwrap_or(TargetType::Champion),
            left_skill: prep.left_skill,
            right_skill: prep.right_skill,
            overrides: prep.overrides.as_ref(),
            theoretical: args.theoretical,
            no_quest: args.no_quest,
            user_presets_dir: prep.user_presets_dir.as_deref(),
        },
    ) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("Error: {err}");
            return Ok(ExitCode::FAILURE);
        }
    };

    let _ = writeln_stdout(format_args!("{}", format_socket_report(&report)))?;
    Ok(ExitCode::SUCCESS)
}

fn cmd_optimize_respec(argv: &[OsString]) -> Result<ExitCode> {
    let norm = normalize_keep_gear_argv(argv);
    let args = OptimizeRespecArgs::parse_from(
        std::iter::once(OsStr::new("d2savior optimize respec"))
            .chain(norm.iter().map(OsString::as_os_str)),
    );
    let mut prep = match prepare_optimize(&args.shared, args.level)? {
        PrepareOutcome::Ready(p) => *p,
        PrepareOutcome::Exit(code) => return Ok(code),
    };

    let respec = match compute_respec_budget(&prep.primary, args.level) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("Error: {err}");
            return Ok(ExitCode::FAILURE);
        }
    };

    if prep.left_skill.is_some() || prep.right_skill.is_some() {
        let left_id = prep.left_skill.and_then(SkillOverride::skill_id);
        let right_id = prep.right_skill.and_then(SkillOverride::skill_id);
        if let Some(skill_spec) =
            resolve_respec_skill_spec(prep.primary.char_class(), left_id, right_id)
        {
            let tree = SkillTree::load(&prep.data_source).context("failed to load skill tree")?;
            let plan =
                match plan_respec_skills(&prep.primary, skill_spec, &tree, Some(respec.char_level))
                {
                    Ok(p) => p,
                    Err(err) => {
                        eprintln!("Error: {err}");
                        return Ok(ExitCode::FAILURE);
                    }
                };
            prep.primary = apply_skill_plan(&prep.primary, &plan);
            if !writeln_stdout(format_args!("{}\n", format_skill_plan(&plan)))? {
                return Ok(ExitCode::SUCCESS);
            }
        }
    }

    run_profile_optimize(prep, &args.shared, args.limit, Some(&respec))
}

pub fn cmd_optimize(argv: &[OsString]) -> Result<ExitCode> {
    match argv.first().and_then(|s| s.to_str()) {
        Some("socket") => return cmd_optimize_socket(&argv[1..]),
        Some("respec") => return cmd_optimize_respec(&argv[1..]),
        _ => {}
    }

    let norm = normalize_keep_gear_argv(argv);
    let args = OptimizeArgs::parse_from(
        std::iter::once(OsStr::new("d2savior optimize"))
            .chain(norm.iter().map(OsString::as_os_str)),
    );
    let prep = match prepare_optimize(&args.shared, None)? {
        PrepareOutcome::Ready(p) => *p,
        PrepareOutcome::Exit(code) => return Ok(code),
    };
    run_profile_optimize(prep, &args.shared, args.limit, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os_vec(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn normalize_keep_gear_handles_bare_valid_path_and_invalid_tokens() {
        // Bare --keep-gear before positional character name must not swallow char name.
        assert_eq!(
            normalize_keep_gear_argv(&os_vec(&["--keep-gear", "smite"])),
            os_vec(&["--keep-gear=all", "smite"])
        );
        // Valid slot expression is attached with '='.
        assert_eq!(
            normalize_keep_gear_argv(&os_vec(&["--keep-gear", "weapon+helm", "smite"])),
            os_vec(&["--keep-gear=weapon+helm", "smite"])
        );
        // .d2s path after --keep-gear is treated as positional target, not keep-gear value.
        assert_eq!(
            normalize_keep_gear_argv(&os_vec(&["--keep-gear", "Sorc.d2s"])),
            os_vec(&["--keep-gear=all", "Sorc.d2s"])
        );
        // Invalid '+' expression is preserved so parse_keep_gear reports a clear error.
        assert_eq!(
            normalize_keep_gear_argv(&os_vec(&["--keep-gear", "foo+bar", "smite"])),
            os_vec(&["--keep-gear", "foo+bar", "smite"])
        );
        // --keep-gear followed by another flag stays untouched.
        assert_eq!(
            normalize_keep_gear_argv(&os_vec(&["--keep-gear", "--charm-slots", "26", "smite"])),
            os_vec(&["--keep-gear", "--charm-slots", "26", "smite"])
        );
        // Tokens after `--` are never rewritten.
        assert_eq!(
            normalize_keep_gear_argv(&os_vec(&["--", "--keep-gear", "smite"])),
            os_vec(&["--", "--keep-gear", "smite"])
        );
    }

    #[test]
    fn split_optimize_targets_separates_char_name_from_paths() {
        let (ch, paths) = split_optimize_targets(
            &[PathBuf::from("smite"), PathBuf::from("tests/fixtures")],
            None,
        );
        assert_eq!(ch.as_deref(), Some("smite"));
        assert_eq!(paths, vec![PathBuf::from("tests/fixtures")]);

        // First .d2s file infers char stem when --char is omitted.
        let (ch2, paths2) = split_optimize_targets(
            &[
                PathBuf::from("tests/fixtures/Sorc.d2s"),
                PathBuf::from("tests/fixtures/ModernSharedStashSoftCoreV2.d2i"),
            ],
            None,
        );
        assert_eq!(ch2.as_deref(), Some("Sorc"));
        assert_eq!(paths2.len(), 2);

        // Explicit --char takes precedence over .d2s stem.
        let (ch3, _) = split_optimize_targets(
            &[PathBuf::from("tests/fixtures/Sorc.d2s")],
            Some("CustomName"),
        );
        assert_eq!(ch3.as_deref(), Some("CustomName"));
    }

    #[test]
    fn build_overrides_handles_flags_and_shorthands() {
        let parsed = OptimizeArgs::parse_from([
            "d2savior optimize",
            "--no-cbf",
            "--mf",
            "--max-block",
            "--min-block",
            "50",
            "--ignore-pr",
            "--min-pr",
            "75",
            "--min-fr",
            "-10",
        ]);
        let ov = build_overrides(&parsed.shared).expect("non-empty overrides");
        assert_eq!(ov.require_cbf, Some(false));
        assert_eq!(ov.allow_mf, Some(true));
        assert_eq!(ov.min_block, Some(75)); // --max-block overrides --min-block
        assert_eq!(ov.ignore_pr, Some(true));
        assert_eq!(ov.min_pr, Some(0)); // --ignore-pr forces min_pr=0
        assert_eq!(ov.min_fr, Some(-10));

        let empty = OptimizeArgs::parse_from(["d2savior optimize"]);
        assert!(build_overrides(&empty.shared).is_none());
    }
}
