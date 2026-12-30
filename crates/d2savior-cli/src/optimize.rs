//! `d2savior optimize` (`optimize`, `optimize merc`, `optimize socket`, `optimize craft`, `optimize respec`) subcommand.

use std::env;
use std::ffi::OsStr;
use std::io::{self, IsTerminal as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand, ValueEnum};
use d2savior_core::constants::CLASS_SKILL_BASES;
use d2savior_core::d2s_struct::D2SStruct;
use d2savior_core::enums::{CharClass, SkillId};
use d2savior_core::io::{D2iContent, load_d2i, load_d2s};
use d2savior_core::loader::GameData;
use d2savior_core::resolver::GameDataContext;
use d2savior_core::stash::SharedStash;
use d2savior_opt::common::{
    FADE_PROC_ALL_RES, FADE_PROC_PDR_PCT, FADE_PROC_SLVL, KeepGearSpec,
    SUPPORTED_OPTIMIZER_CLASSES, TargetType, effective_char_level, has_fade_proc_item,
    parse_item_id, parse_keep_gear, supported_classes_label, valid_skill_levels,
    validate_supported_class,
};
use d2savior_opt::craft_eval::{CraftOptimizeOptions, DEFAULT_CRAFT_ROLLS, optimize_crafts};
use d2savior_opt::craft_recipes::{CraftFamily, CraftSlot};
use d2savior_opt::craft_report::{format_craft_recommendations_styled, format_craft_report_styled};
use d2savior_opt::extract::{ExtractPoolOptions, extract_pool, extract_pool_with_context};
use d2savior_opt::merc::{
    MERC_PRESET_DESCRIPTIONS, MercOptimizeOptions, MercTarget, MercTheoreticalOptions, MercType,
    merc_extraction_context_for, parse_required_auras, resolve_merc_base_stats, run_merc_optimize,
    synthesize_merc_theoretical_items,
};
use d2savior_opt::monsters::{MfRoutePreset, MonsterTable};
use d2savior_opt::palette::Palette;
use d2savior_opt::presets::{
    ConstraintOverrides, SearchMode, allowed_classes_for_expr, list_presets, resolve_build_expr,
};
use d2savior_opt::profiles::{self, OptimizeInputs, OptimizeRunOptions, engine_class};
use d2savior_opt::respec::{
    RespecBudget, SkillTree, apply_skill_plan, compute_respec_budget, format_skill_plan_styled,
    plan_respec_skills_with_utilities, resolve_respec_skill_spec,
};
use d2savior_opt::skill_tables::{SkillFormulas, SkillOverride};
use d2savior_opt::socket_candidates::THEORETICAL_CHAR_LEVEL;
use d2savior_opt::socket_eval::{SocketQuestOptions, optimize_socket_quests};
use d2savior_opt::socket_report::format_socket_report_with_options;

use crate::common::{SaveFileKind, report_parse_error, resolve_and_save_targets};
use crate::config::{
    ColorPreference, get_craft_config_path, get_presets_dir, load_color_preference,
};
use crate::{CommonArgs, open_data_source, writeln_stdout};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum ColorArg {
    Auto,
    Always,
    Never,
}

fn is_no_color_env_set(val: Option<&OsStr>) -> bool {
    val.is_some_and(|v| !v.is_empty())
}

/// Resolve whether ANSI colors should be emitted using precedence:
/// `--no-color` / `--color` (last flag wins) > `NO_COLOR` (for auto) > `config.toml` (`color`) > stdout TTY.
fn resolve_use_color_with(
    no_color: bool,
    color_arg: Option<ColorArg>,
    no_color_env: bool,
    cfg_pref: ColorPreference,
    is_tty: bool,
) -> bool {
    if no_color {
        return false;
    }
    if let Some(arg) = color_arg {
        return match arg {
            ColorArg::Always => true,
            ColorArg::Never => false,
            ColorArg::Auto => !no_color_env && is_tty,
        };
    }
    if no_color_env {
        return false;
    }
    match cfg_pref {
        ColorPreference::Always => true,
        ColorPreference::Never => false,
        ColorPreference::Auto => is_tty,
    }
}

fn resolve_use_color(shared: &SharedOptimizeArgs) -> bool {
    let no_color_env = is_no_color_env_set(env::var_os("NO_COLOR").as_deref());
    let cfg_pref = if shared.common.no_config {
        ColorPreference::Auto
    } else {
        load_color_preference(None)
    };
    resolve_use_color_with(
        shared.no_color,
        shared.color,
        no_color_env,
        cfg_pref,
        io::stdout().is_terminal(),
    )
}

fn parse_keep_gear_arg(raw: &str) -> std::result::Result<KeepGearSpec, String> {
    let spec = KeepGearSpec::Expr(raw.to_owned());
    parse_keep_gear(&spec).map_err(|err| err.to_string())?;
    Ok(spec)
}

#[derive(Debug, Args)]
struct SharedOptimizeArgs {
    #[command(flatten)]
    common: CommonArgs,

    /// Disable ANSI color output (mutually overrides --color, last flag wins)
    #[arg(long, overrides_with = "color")]
    no_color: bool,

    /// Control 256-color ANSI output (dark-bg default); mutually overrides --no-color
    #[arg(long, value_enum, value_name = "WHEN", overrides_with = "no_color")]
    color: Option<ColorArg>,

    /// Target character name (Sorceress or Paladin; can also be passed positionally)
    #[arg(long)]
    char: Option<String>,

    /// Build preset expression: a preset name, 'a+b' (merge), 'a,b' (multi-run), or any name from --list-builds
    #[arg(short = 'b', long, default_value = "all")]
    build: String,

    /// List all available built-in and user build presets and exit
    #[arg(long)]
    list_builds: bool,

    /// Maximum inventory charm slots to allocate (default: 23, or preset default e.g. 12 for lk)
    #[arg(long)]
    charm_slots: Option<i32>,

    /// Keep currently equipped active gear slots (bare for all, or --keep-gear=weapon+helm)
    #[arg(
        long,
        value_name = "SLOTS",
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "all",
        value_parser = parse_keep_gear_arg
    )]
    keep_gear: Option<KeepGearSpec>,

    /// Number of simultaneous targets for AoE DPS / pack survival (default: 1, or 5 for merc survival)
    #[arg(long)]
    targets: Option<i32>,

    /// Target monster class for AR/CTH: champion (default), boss, or trash
    #[arg(long)]
    target_type: Option<TargetType>,

    /// Farming route preset for mf-speed (andariel, mephisto, diablo, baal, pindle, boss, champion, trash)
    #[arg(long, value_name = "ROUTE")]
    route: Option<MfRoutePreset>,

    /// Exclude equipped gear and inventory items from specified character(s) (name, comma-separated, 'all', or 'self' for --merc)
    #[arg(long = "exclude-equipped", value_name = "CHAR")]
    exclude_equipped: Vec<String>,

    /// Exclude mercenary-equipped gear from character optimization pools
    #[arg(long = "no-merc-gear")]
    no_merc_gear: bool,

    /// Show item GUIDs (0xXXXXXXXX) in optimizer output
    #[arg(long = "show-id")]
    show_id: bool,

    /// Run frame-level Uber/DClone Monte Carlo simulation on Paladin results (default: 10000 trials; --monte-carlo=50000)
    #[arg(
        long = "monte-carlo",
        value_name = "N",
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "10000"
    )]
    monte_carlo: Option<usize>,

    /// Exclude specific item(s) by GUID (hex, e.g. 0x1234ABCD; comma-separated or repeatable)
    #[arg(
        long = "ignore-ids",
        value_name = "ID",
        value_delimiter = ',',
        value_parser = parse_item_id
    )]
    ignore_ids: Vec<u32>,

    /// Override left-click active skill (e.g. ice-blast, glacial-spike, zeal, attack, none)
    #[arg(long)]
    left_skill: Option<String>,

    /// Override right-click active skill (e.g. blizzard, holy-fire, holy-freeze, holy-shock)
    #[arg(long)]
    right_skill: Option<String>,

    /// Override search mode (power, mf, mf-speed, max-res, speed, lk, leveling, leveling-res, survival)
    #[arg(long, value_name = "MODE")]
    mode: Option<SearchMode>,

    /// Require Cannot Be Frozen
    #[arg(long, overrides_with = "no_cbf")]
    cbf: bool,

    /// Do not require Cannot Be Frozen
    #[arg(long, overrides_with = "cbf")]
    no_cbf: bool,

    /// Require Slain Monsters Rest in Peace (e.g. Nature's Peace for Nihlathak)
    #[arg(long, overrides_with = "no_rip")]
    rip: bool,

    /// Do not require Slain Monsters Rest in Peace
    #[arg(long, overrides_with = "rip")]
    no_rip: bool,

    /// Require Teleport oskill on gear (e.g. Enigma)
    #[arg(long, overrides_with = "no_teleport")]
    teleport: bool,

    /// Do not require Teleport oskill on gear
    #[arg(long, overrides_with = "teleport")]
    no_teleport: bool,

    /// Require Prevent Monster Heal (e.g. for Uber Diablo / DClone)
    #[arg(long, overrides_with = "no_pmh")]
    pmh: bool,

    /// Do not require Prevent Monster Heal
    #[arg(long, overrides_with = "pmh")]
    no_pmh: bool,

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

    /// Ignore poison resist floor and exclude poison resist from resist scoring and charm selection
    #[arg(long)]
    ignore_pr: bool,

    /// Disallow items with Chance to Cast Teleport when struck (e.g. The Oculus)
    #[arg(long, overrides_with = "ctc_teleport")]
    no_ctc_teleport: bool,

    /// Allow items with Chance to Cast Teleport when struck (overrides preset such as lk)
    #[arg(long, overrides_with = "no_ctc_teleport")]
    ctc_teleport: bool,

    /// Disallow items with Chance to Cast curses that overwrite Life Tap (e.g. Iron Maiden, Decrepify, Amplify Damage)
    #[arg(long, overrides_with = "life_tap_override")]
    no_life_tap_override: bool,

    /// Allow items with Chance to Cast curses that overwrite Life Tap (overrides preset such as uber)
    #[arg(long, overrides_with = "no_life_tap_override")]
    life_tap_override: bool,

    /// Assume pre-buffed Treachery Fade proc (Fade Lv15: +60 all res, +15% PDR)
    #[arg(long, overrides_with = "no_fade_proc")]
    with_fade_proc: bool,

    /// Do not assume pre-buffed Fade proc (overrides a preset with fade_proc = true)
    #[arg(long, overrides_with = "with_fade_proc")]
    no_fade_proc: bool,

    /// Minimum Faster Run/Walk floor
    #[arg(long, value_name = "N")]
    min_frw: Option<i32>,

    /// Minimum IAS floor
    #[arg(long, value_name = "N")]
    min_ias: Option<i32>,

    /// Minimum Crushing Blow floor
    #[arg(long, value_name = "N")]
    min_cb: Option<i32>,

    /// Minimum Open Wounds floor
    #[arg(long, value_name = "N")]
    min_ow: Option<i32>,

    /// Minimum Life Leech floor
    #[arg(long, value_name = "N")]
    min_ll: Option<i32>,

    /// Minimum Chance to Cast Life Tap % floor (0-100, e.g. 5 for Dracul's Grasp, 15 for Exile)
    #[arg(long, value_name = "PCT")]
    min_lifetap_ctc: Option<i32>,

    /// Require Chance to Cast Life Tap on gear (shorthand for --min-lifetap-ctc 1)
    #[arg(long, overrides_with = "no_require_lifetap")]
    require_lifetap: bool,

    /// Do not require Chance to Cast Life Tap on gear (clears preset min_lifetap_ctc to 0)
    #[arg(long, overrides_with = "require_lifetap")]
    no_require_lifetap: bool,

    /// Minimum Physical Damage Reduction floor
    #[arg(long, value_name = "N")]
    min_pdr: Option<i32>,

    /// Minimum Fire Absorb % floor (0-40, e.g. 15 for Dwarf Star)
    #[arg(long, value_name = "N")]
    min_fire_abs: Option<i32>,

    /// Minimum Magic Find floor
    #[arg(long, value_name = "N")]
    min_mf: Option<i32>,

    /// Minimum effective DPS floor
    #[arg(long, value_name = "N")]
    min_dps: Option<i32>,

    /// Minimum Life (with BO) floor
    #[arg(long, value_name = "N")]
    min_life: Option<i32>,

    /// Minimum block chance % floor (0-75)
    #[arg(long, value_name = "N")]
    min_block: Option<i32>,

    /// Require maximum block chance (shorthand for --min-block 75)
    #[arg(long)]
    max_block: bool,

    /// Require one or more boolean gear flags (comma- or `+`-separated)
    #[arg(long, value_name = "FLAG")]
    require_flag: Vec<String>,
}

#[derive(Debug, Args)]
#[command(args_conflicts_with_subcommands = true)]
pub(crate) struct OptimizeCommand {
    #[command(subcommand)]
    subcommand: Option<OptimizeSubcommand>,

    #[command(flatten)]
    args: OptimizeArgs,
}

#[derive(Debug, Subcommand)]
enum OptimizeSubcommand {
    /// Optimize Act 2 or Act 5 mercenary gear across characters and shared stash
    Merc(Box<OptimizeMercArgs>),
    /// Find the best unsocketed gear or runeword base for Larzuk's Socket Quest across characters and shared stash
    Socket(Box<OptimizeSocketArgs>),
    /// Find Horadric Cube crafted items that can improve the build within a roll budget
    Craft(Box<OptimizeCraftArgs>),
    /// Jointly optimize gear, charms, and Str/Dex/Vit stat allocation for a character respec
    Respec(Box<OptimizeRespecArgs>),
}

#[derive(Debug, Args)]
struct OptimizeMercArgs {
    #[command(flatten)]
    shared: SharedOptimizeArgs,

    /// Maximum top options to show per build preset
    #[arg(long, default_value_t = 3)]
    limit: usize,

    /// Require one or more item auras on mercenary gear (e.g. meditation, conviction, cleansing, insight, infinity, cure)
    #[arg(long = "require-aura", value_name = "AURA")]
    require_aura: Vec<String>,

    /// Target mercenary level (1-98) to evaluate gear for (default: current merc level)
    #[arg(long, value_name = "N")]
    level: Option<i32>,

    /// Do not assume CtC Fade (Treachery) or Chilling Armor (Fortitude) procs are active
    #[arg(long)]
    no_procs: bool,

    /// Named target / boss profile with D2R drain effectiveness (andariel, mephisto, diablo, baal, unleechable)
    #[arg(long, value_name = "TARGET")]
    target: Option<MercTarget>,

    /// Override mercenary archetype (act2-prayer, act2-might, act2-hf, act2-defiance, act2-ba, act2-thorns, act5-frenzy, act5-2h)
    #[arg(long = "merc-type", value_name = "TYPE")]
    merc_type: Option<MercType>,

    /// Evaluate theoretical runewords (all runes, lvl 98 default, Str/Dex reqs unbound)
    #[arg(long, alias = "ideal")]
    theoretical: bool,

    /// Synthesize best-in-slot theoretical white/grey bases for runewords (combine with --theoretical)
    #[arg(long = "theoretical-bases")]
    theoretical_bases: bool,

    /// Synthesize theoretical unique items (ethereal for merc-safe bases; avg rolls by default, or --max-rolls)
    #[arg(long = "theoretical-unique", alias = "theoretical-uniques")]
    theoretical_unique: bool,

    /// Use perfect (maximum) rolls when synthesizing theoretical uniques
    #[arg(long = "max-rolls", requires = "theoretical_unique")]
    max_rolls: bool,
}

#[derive(Debug, Args)]
struct OptimizeArgs {
    #[command(flatten)]
    shared: SharedOptimizeArgs,

    /// Maximum top options to show per build preset
    #[arg(long, default_value_t = 3)]
    limit: usize,
}

#[derive(Debug, Args)]
struct OptimizeSocketArgs {
    #[command(flatten)]
    shared: SharedOptimizeArgs,

    /// Maximum top options to show per build preset
    #[arg(long, default_value_t = 5)]
    limit: usize,

    /// Evaluate theoretical runes, perfect gems, and runewords for a lvl 99 respec unbound by current level and Str/Dex requirements
    #[arg(long, alias = "ideal")]
    theoretical: bool,

    /// Also synthesize best-in-slot theoretical white/grey bases for runewords (combinable with --theoretical)
    #[arg(long = "theoretical-bases")]
    theoretical_bases: bool,

    /// Also synthesize theoretical unique items across all slots (avg rolls by default; combine with --max-rolls)
    #[arg(long = "theoretical-unique", alias = "theoretical-uniques")]
    theoretical_unique: bool,

    /// Use perfect (maximum) rolls when synthesizing theoretical uniques
    #[arg(long = "max-rolls", requires = "theoretical_unique")]
    max_rolls: bool,

    /// Target character (or merc) level for equippable rlvl and build stats (default: current level)
    #[arg(long, value_name = "N")]
    level: Option<i32>,

    /// Jointly reallocate Str/Dex/Vit per candidate so gear +Str/+Dex converts to Vitality
    #[arg(long)]
    respec: bool,

    /// Evaluate only existing open sockets on already-socketed items without using Larzuk's Socket Quest
    #[arg(long)]
    no_quest: bool,

    /// Evaluate Larzuk / open-socket upgrades for the target character's Act 2 mercenary instead of the character
    #[arg(long)]
    merc: bool,

    /// Require one or more item auras when --merc is set (e.g. meditation, conviction, cleansing, insight, infinity, cure)
    #[arg(long = "require-aura", value_name = "AURA")]
    require_aura: Vec<String>,

    /// Do not assume CtC Fade (Treachery) or Chilling Armor (Fortitude) procs are active when --merc is set
    #[arg(long)]
    no_procs: bool,

    /// Named target / boss profile when --merc is set (andariel, mephisto, diablo, baal, unleechable)
    #[arg(long, value_name = "TARGET")]
    target: Option<MercTarget>,
}

#[derive(Debug, Args)]
struct OptimizeCraftArgs {
    #[command(flatten)]
    shared: SharedOptimizeArgs,

    /// Maximum top recipes to show per build preset
    #[arg(long, default_value_t = 5)]
    limit: usize,

    /// Number of craft rolls in the probability budget
    #[arg(long, default_value_t = DEFAULT_CRAFT_ROLLS, value_name = "N")]
    rolls: usize,

    /// Target probability of hitting the roll within --rolls (percent 1-99 or fraction 0.01-0.99)
    #[arg(long, default_value_t = 65.0, value_name = "PCT")]
    confidence: f64,

    /// Assume best base (ilvl 99, elite tier), ignore Str/Dex reqs, and skip owned material scan (does not change level)
    #[arg(long, alias = "ideal")]
    theoretical: bool,

    /// Target character (or merc) level for equippable rlvl and build stats (default: current level)
    #[arg(long, value_name = "N")]
    level: Option<i32>,

    /// Jointly reallocate Str/Dex/Vit per candidate so gear +Str/+Dex converts to Vitality
    #[arg(long)]
    respec: bool,

    /// Character name or level (1-99) used to gamble magic bases (default: target character)
    #[arg(long, value_name = "NAME|LEVEL")]
    gambler: Option<String>,

    /// Character name or level (1-99) performing the Horadric Cube craft (default: target character)
    #[arg(long, value_name = "NAME|LEVEL")]
    crafter: Option<String>,

    /// Restrict to specific craft family(ies): blood, caster, hit-power, safety
    #[arg(long, value_name = "FAMILY", value_delimiter = ',')]
    family: Vec<CraftFamily>,

    /// Restrict to specific slot(s): helm, boots, gloves, belt, shield, armor, amulet, ring, weapon
    #[arg(long, value_name = "SLOT", value_delimiter = ',')]
    slot: Vec<CraftSlot>,

    /// Evaluate crafted upgrades for the target character's Act 2 mercenary instead of the character
    #[arg(long)]
    merc: bool,

    /// Require one or more item auras when --merc is set (e.g. meditation, conviction, cleansing, insight, infinity, cure)
    #[arg(long = "require-aura", value_name = "AURA")]
    require_aura: Vec<String>,

    /// Do not assume CtC Fade (Treachery) or Chilling Armor (Fortitude) procs are active when --merc is set
    #[arg(long)]
    no_procs: bool,

    /// Named target / boss profile when --merc is set (andariel, mephisto, diablo, baal, unleechable)
    #[arg(long, value_name = "TARGET")]
    target: Option<MercTarget>,

    /// Print a concise crafting recommendation summary grouped by gem type and owned materials
    #[arg(long)]
    recommend: bool,
}

#[derive(Debug, Args)]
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

fn split_optimize_targets(
    raw_targets: &[PathBuf],
    explicit_char: Option<&str>,
) -> (Option<String>, Vec<PathBuf>) {
    let mut char_name: Option<String> = explicit_char.map(str::to_owned);
    let mut paths = Vec::new();
    for entry in raw_targets {
        let kind = SaveFileKind::from_path(entry);
        if entry.exists() || kind.is_some() {
            if char_name.is_none()
                && kind == Some(SaveFileKind::Char)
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
) -> Result<(D2SStruct, Vec<D2SStruct>)> {
    if let Some(target) = target_name {
        if let Some(pos) = chars
            .iter()
            .position(|ch| ch.char_name().eq_ignore_ascii_case(target))
        {
            let primary = chars.remove(pos);
            return Ok((primary, chars));
        }
        bail!("Character '{target}' not found in target saves");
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
        bail!("No {no_cls_msg} character found in target saves");
    }
    if matching_indices.len() > 1 {
        let names: Vec<String> = matching_indices
            .iter()
            .map(|&i| chars[i].char_name().into_owned())
            .collect();
        bail!(
            "Multiple {class_label} characters found ({}); specify a character name",
            names.join(", ")
        );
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
) -> Result<(D2SStruct, Vec<D2SStruct>, Vec<SharedStash>)> {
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

    validate_supported_class(&primary)?;
    let cname = primary.char_name();
    resolve_build_expr(
        build,
        primary.char_class(),
        None,
        user_presets_dir,
        Some(cname.as_ref()),
    )?;

    Ok((primary, extras, stashes))
}

fn build_overrides(shared: &SharedOptimizeArgs) -> Result<Option<ConstraintOverrides>, String> {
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
        None
    } else {
        shared.min_pr
    };
    let no_ctc_teleport = if shared.no_ctc_teleport {
        Some(true)
    } else if shared.ctc_teleport {
        Some(false)
    } else {
        None
    };
    let no_life_tap_override = if shared.no_life_tap_override {
        Some(true)
    } else if shared.life_tap_override {
        Some(false)
    } else {
        None
    };
    let fade_proc = if shared.with_fade_proc {
        Some(true)
    } else if shared.no_fade_proc {
        Some(false)
    } else {
        None
    };
    let min_lifetap_ctc = if shared.require_lifetap {
        Some(shared.min_lifetap_ctc.map_or(1, |v| v.max(1)))
    } else if shared.no_require_lifetap {
        Some(0)
    } else {
        shared.min_lifetap_ctc
    };
    let mut required_flags = d2savior_opt::gear_flag::parse_list(&shared.require_flag)?;
    let mut cleared_flags = 0u32;
    for (enable, disable, bit) in [
        (shared.rip, shared.no_rip, d2savior_opt::gear_flag::RIP),
        (
            shared.teleport,
            shared.no_teleport,
            d2savior_opt::gear_flag::TELEPORT,
        ),
        (shared.pmh, shared.no_pmh, d2savior_opt::gear_flag::PMH),
    ] {
        if enable {
            required_flags |= bit;
        } else if disable {
            cleared_flags |= bit;
            required_flags &= !bit;
        }
    }
    let overrides = ConstraintOverrides {
        mode: shared.mode,
        allow_mf,
        require_cbf,
        min_fcr: shared.min_fcr,
        min_fhr: shared.min_fhr,
        min_fr: shared.min_fr,
        min_lr: shared.min_lr,
        min_cr: shared.min_cr,
        min_pr,
        ignore_pr: shared.ignore_pr.then_some(true),
        no_ctc_teleport,
        no_life_tap_override,
        fade_proc,
        min_frw: shared.min_frw,
        min_ias: shared.min_ias,
        min_cb: shared.min_cb,
        min_ow: shared.min_ow,
        min_ll: shared.min_ll,
        min_lifetap_ctc,
        min_pdr: shared.min_pdr,
        min_fire_abs: shared.min_fire_abs,
        min_mf: shared.min_mf,
        min_dps: shared.min_dps,
        min_life: shared.min_life,
        min_block: eff_min_block,
        required_flags,
        cleared_flags,
    };
    Ok((overrides != ConstraintOverrides::default()).then_some(overrides))
}

struct PreparedOptimize {
    data_source: crate::CliDataSource,
    ctx: GameDataContext,
    formulas: SkillFormulas,
    monsters: MonsterTable,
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

fn load_merc_optimize_pool(
    files: &[PathBuf],
    target_name: Option<&str>,
    ctx: &GameDataContext,
    allow_any_char: bool,
) -> Result<(D2SStruct, Vec<D2SStruct>, Vec<SharedStash>)> {
    let mut chars = Vec::new();
    let mut stashes = Vec::new();
    for path in files {
        match SaveFileKind::from_path(path) {
            Some(SaveFileKind::Char) => match load_d2s(path, &ctx.game_data) {
                Ok((ch, _)) => chars.push(ch),
                Err(err) => report_parse_error(path, &err, false),
            },
            Some(SaveFileKind::Stash) => match load_d2i(path, &ctx.game_data) {
                Ok((D2iContent::Stash(stash), _)) => stashes.push(stash),
                Ok((D2iContent::Item(_), _)) => {}
                Err(err) => report_parse_error(path, &err, false),
            },
            None => {}
        }
    }

    if let Some(target) = target_name {
        if let Some(pos) = chars
            .iter()
            .position(|ch| ch.char_name().eq_ignore_ascii_case(target))
        {
            let primary = chars.remove(pos);
            return Ok((primary, chars, stashes));
        }
        bail!("Character '{target}' not found in target saves");
    }

    let matching_indices: Vec<usize> = chars
        .iter()
        .enumerate()
        .filter_map(|(i, ch)| {
            if allow_any_char {
                return Some(i);
            }
            let res = ctx.resolver(ch.version.or_default_d2r());
            resolve_merc_base_stats(ch, &res, None, None)
                .is_ok()
                .then_some(i)
        })
        .collect();
    if matching_indices.is_empty() {
        bail!("No character with a supported Act 2 or Act 5 mercenary found in target saves");
    }
    if matching_indices.len() > 1 {
        let names: Vec<String> = matching_indices
            .iter()
            .map(|&i| chars[i].char_name().into_owned())
            .collect();
        bail!(
            "Multiple matching characters found ({}); specify a character name",
            names.join(", ")
        );
    }

    let primary = chars.remove(matching_indices[0]);
    Ok((primary, chars, stashes))
}

fn prepare_optimize(
    shared: &SharedOptimizeArgs,
    level_opt: Option<i32>,
    merc_mode: bool,
) -> Result<PrepareOutcome> {
    prepare_optimize_inner(shared, level_opt, merc_mode, false)
}

fn prepare_optimize_inner(
    shared: &SharedOptimizeArgs,
    level_opt: Option<i32>,
    merc_mode: bool,
    allow_any_merc_char: bool,
) -> Result<PrepareOutcome> {
    let user_presets_dir = if shared.common.no_config {
        None
    } else {
        Some(get_presets_dir())
    };

    if shared.list_builds {
        if merc_mode {
            let col_w = MERC_PRESET_DESCRIPTIONS
                .iter()
                .map(|(n, _)| n.len())
                .max()
                .unwrap_or(0)
                + 2;
            for (name, desc) in MERC_PRESET_DESCRIPTIONS {
                if !writeln_stdout(format_args!("  {name:<col_w$}{desc}"))? {
                    break;
                }
            }
            return Ok(PrepareOutcome::Exit(ExitCode::SUCCESS));
        }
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

    if merc_mode && (shared.with_fade_proc || shared.no_fade_proc) {
        eprintln!(
            "Error: --with-fade-proc / --no-fade-proc cannot be combined with mercenary optimization (use --no-procs to disable merc Treachery Fade)"
        );
        return Ok(PrepareOutcome::Exit(ExitCode::from(2)));
    }
    if shared.targets.is_some_and(|t| t < 1) {
        eprintln!("Error: --targets must be >= 1");
        return Ok(PrepareOutcome::Exit(ExitCode::from(2)));
    }
    if let Some(cs) = shared.charm_slots
        && !(0..=40).contains(&cs)
    {
        eprintln!("Error: --charm-slots must be between 0 and 40");
        return Ok(PrepareOutcome::Exit(ExitCode::from(2)));
    }
    if let Some(mb) = shared.min_block
        && !(0..=75).contains(&mb)
    {
        eprintln!("Error: --min-block must be between 0 and 75");
        return Ok(PrepareOutcome::Exit(ExitCode::from(2)));
    }
    if let Some(fa) = shared.min_fire_abs
        && !(0..=40).contains(&fa)
    {
        eprintln!("Error: --min-fire-abs must be between 0 and 40");
        return Ok(PrepareOutcome::Exit(ExitCode::from(2)));
    }
    if let Some(ow) = shared.min_ow
        && !(0..=100).contains(&ow)
    {
        eprintln!("Error: --min-ow must be between 0 and 100");
        return Ok(PrepareOutcome::Exit(ExitCode::from(2)));
    }
    if let Some(lt) = shared.min_lifetap_ctc
        && !(0..=100).contains(&lt)
    {
        eprintln!("Error: --min-lifetap-ctc must be between 0 and 100");
        return Ok(PrepareOutcome::Exit(ExitCode::from(2)));
    }
    let max_level = if merc_mode { 98 } else { 99 };
    if let Some(lvl) = level_opt
        && !(1..=max_level).contains(&lvl)
    {
        eprintln!("Error: --level must be between 1 and {max_level}");
        return Ok(PrepareOutcome::Exit(ExitCode::from(2)));
    }

    let keep_gear = shared.keep_gear.clone().unwrap_or(KeepGearSpec::None);
    let target_type = shared.target_type;

    let data_source = open_data_source(shared.common.data_dir.as_deref())?;
    let formulas = SkillFormulas::load(&data_source).context("failed to load skill formulas")?;
    let monsters =
        MonsterTable::load(&data_source).context("failed to load monstats.txt / monlvl.txt")?;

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

    let pool_res = if merc_mode {
        load_merc_optimize_pool(
            &files_to_process,
            target_char.as_deref(),
            &ctx,
            allow_any_merc_char,
        )
    } else {
        load_optimize_pool(
            &files_to_process,
            target_char.as_deref(),
            &ctx.game_data,
            &shared.build,
            user_presets_dir.as_deref(),
        )
    };
    let (primary, extras, stashes) = match pool_res {
        Ok(pool) => pool,
        Err(err) => {
            eprintln!("Error: {err:#}");
            return Ok(PrepareOutcome::Exit(ExitCode::FAILURE));
        }
    };

    let overrides = match build_overrides(shared) {
        Ok(ov) => ov,
        Err(msg) => {
            eprintln!("Error: {msg}");
            return Ok(PrepareOutcome::Exit(ExitCode::FAILURE));
        }
    };
    Ok(PrepareOutcome::Ready(Box::new(PreparedOptimize {
        data_source,
        ctx,
        formulas,
        monsters,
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

fn warn_if_missing_fade_item(
    prep: &PreparedOptimize,
    build: &str,
    max_level: Option<i32>,
    theoretical: bool,
) {
    if theoretical {
        return;
    }
    let char_name = prep.primary.char_name();
    let Ok(presets) = resolve_build_expr(
        build,
        prep.primary.char_class(),
        prep.overrides.as_ref(),
        prep.user_presets_dir.as_deref(),
        Some(char_name.as_ref()),
    ) else {
        return;
    };
    if !presets.iter().any(|p| p.fade_proc) {
        return;
    }
    let resolver = prep.ctx.resolver(prep.primary.version.or_default_d2r());
    if !has_fade_proc_item(
        Some(&prep.primary),
        &prep.extras,
        &prep.stashes,
        resolver,
        max_level,
    ) {
        eprintln!(
            "Warning: Fade proc assumed (Fade Lv{FADE_PROC_SLVL}: +{FADE_PROC_ALL_RES} all res, +{FADE_PROC_PDR_PCT}% PDR), but no equippable CtC Fade item (e.g. Treachery) was found in the loaded saves"
        );
    }
}

fn warn_if_missing_salvation_points(prep: &PreparedOptimize) {
    if prep.primary.char_class() != CharClass::Paladin
        || prep.right_skill != Some(SkillOverride::Skill(SkillId::SALVATION))
    {
        return;
    }
    let pal_base = CLASS_SKILL_BASES[usize::from(CharClass::Paladin.raw())];
    let salv_off = usize::from(SkillId::SALVATION.raw().saturating_sub(pal_base));
    let hard_pts = valid_skill_levels(&prep.primary)
        .get(salv_off)
        .copied()
        .unwrap_or(0);
    if hard_pts == 0 {
        eprintln!(
            "Warning: --right-skill salvation specified, but {} has 0 hard points in Salvation (no resist bonus applied; use `optimize respec` or `optimize socket --respec` with `--left-skill` to allocate 1 point)",
            prep.primary.char_name()
        );
    }
}

fn emit_player_optimize_warnings(
    prep: &PreparedOptimize,
    build: &str,
    eff_level: i32,
    theoretical: bool,
) {
    warn_if_missing_fade_item(prep, build, Some(eff_level), theoretical);
    warn_if_missing_salvation_points(prep);
}

fn run_profile_optimize(
    prep: PreparedOptimize,
    shared: &SharedOptimizeArgs,
    limit: usize,
    respec: Option<&RespecBudget>,
) -> Result<ExitCode> {
    let eff_level = respec
        .map(|r| r.char_level)
        .unwrap_or_else(|| effective_char_level(&prep.primary));
    emit_player_optimize_warnings(&prep, &shared.build, eff_level, false);
    warn_unmatched_exclude_equipped(&shared.exclude_equipped, &prep.primary, &prep.extras, false);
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
            targets: shared.targets.unwrap_or(1),
            char_level_override: respec.map(|r| r.char_level),
            exclude_equipped: &shared.exclude_equipped,
            include_merc_equipped: !shared.no_merc_gear,
            ignore_ids: &shared.ignore_ids,
            ..ExtractPoolOptions::default()
        },
    ) {
        Ok(pair) => pair,
        Err(err) => {
            eprintln!("Error: {err}");
            return Ok(ExitCode::FAILURE);
        }
    };

    let class = match engine_class(prep.primary.char_class()) {
        Ok(c) => c,
        Err(err) => {
            eprintln!("Error: {err}");
            return Ok(ExitCode::FAILURE);
        }
    };
    let reports = match profiles::run_optimize(
        class,
        OptimizeInputs {
            primary: &prep.primary,
            extras: &prep.extras,
            stashes: &prep.stashes,
            resolver,
            formulas: &prep.formulas,
        },
        &items,
        &charms,
        &OptimizeRunOptions {
            build: &shared.build,
            charm_slots: shared.charm_slots,
            limit,
            keep_gear: prep.keep_gear,
            targets: shared.targets.unwrap_or(1),
            target_type: prep.target_type,
            route: shared.route,
            monsters: Some(&prep.monsters),
            left_skill: prep.left_skill,
            right_skill: prep.right_skill,
            overrides: prep.overrides.as_ref(),
            respec,
            user_presets_dir: prep.user_presets_dir.as_deref(),
            primary_inv_loc: Some(&primary_inv_loc),
            palette: Palette::for_color(resolve_use_color(shared)),
            show_id: shared.show_id,
            monte_carlo_trials: shared.monte_carlo.unwrap_or(0),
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

fn run_optimize_merc(args: &OptimizeMercArgs) -> Result<ExitCode> {
    if args.shared.route.is_some() {
        eprintln!("Error: --route is not supported on `optimize merc` (use --target)");
        return Ok(ExitCode::from(2));
    }
    let required_auras = match parse_required_auras(&args.require_aura) {
        Ok(mask) => mask,
        Err(err) => {
            eprintln!("Error: {err}");
            return Ok(ExitCode::from(2));
        }
    };
    let eff_level = args.level.or_else(|| args.theoretical.then_some(98));
    let prep =
        match prepare_optimize_inner(&args.shared, eff_level, true, args.merc_type.is_some())? {
            PrepareOutcome::Ready(p) => *p,
            PrepareOutcome::Exit(code) => return Ok(code),
        };
    let ver = prep.primary.version.or_default_d2r();
    let resolver = prep.ctx.resolver(ver);
    let (merc_base, merc_kind) =
        match resolve_merc_base_stats(&prep.primary, &resolver, args.merc_type, eff_level) {
            Ok(b) => b,
            Err(err) => {
                eprintln!("Error: {err}");
                return Ok(ExitCode::FAILURE);
            }
        };
    let include_procs = !args.no_procs;
    warn_unmatched_exclude_equipped(
        &args.shared.exclude_equipped,
        &prep.primary,
        &prep.extras,
        true,
    );
    let mctx =
        merc_extraction_context_for(&prep.primary, merc_base.level, merc_kind, include_procs);
    let mut pool = match extract_pool_with_context(
        &prep.primary,
        &prep.extras,
        &prep.stashes,
        resolver,
        &prep.formulas,
        &ExtractPoolOptions {
            ctx: Some(&mctx),
            keep_equipped: prep.keep_gear.clone(),
            targets: args.shared.targets.unwrap_or(1),
            ignore_reqs: args.theoretical,
            exclude_equipped: &args.shared.exclude_equipped,
            ignore_ids: &args.shared.ignore_ids,
            ..ExtractPoolOptions::default()
        },
    ) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("Error: {err}");
            return Ok(ExitCode::FAILURE);
        }
    };

    if args.theoretical || args.theoretical_bases || args.theoretical_unique {
        let kept_slots = parse_keep_gear(&prep.keep_gear)?;
        let synth = synthesize_merc_theoretical_items(
            resolver,
            ver,
            &prep.formulas,
            &mctx,
            &kept_slots,
            MercTheoreticalOptions {
                theoretical_runes: args.theoretical,
                theoretical_bases: args.theoretical_bases,
                theoretical_unique: args.theoretical_unique,
                max_rolls: args.max_rolls,
            },
        );
        pool.items.extend(synth);
    }

    let reports = match run_merc_optimize(
        OptimizeInputs {
            primary: &prep.primary,
            extras: &prep.extras,
            stashes: &prep.stashes,
            resolver,
            formulas: &prep.formulas,
        },
        &pool.items,
        &MercOptimizeOptions {
            build: &args.shared.build,
            limit: args.limit,
            keep_gear: prep.keep_gear,
            right_skill: prep.right_skill,
            merc_type: args.merc_type,
            targets: args.shared.targets,
            target_type: prep.target_type,
            target: args.target,
            required_auras,
            overrides: prep.overrides.as_ref(),
            level_override: eff_level,
            include_procs,
            palette: Palette::for_color(resolve_use_color(&args.shared)),
            show_id: args.shared.show_id,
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

fn warn_unmatched_exclude_equipped(
    exclude_equipped: &[String],
    primary: &D2SStruct,
    extras: &[D2SStruct],
    merc_mode: bool,
) {
    let primary_name = primary.char_name();
    for entry in exclude_equipped {
        for raw in entry.split(',') {
            let tok = raw.trim();
            if tok.is_empty() || tok.eq_ignore_ascii_case("all") {
                continue;
            }
            if tok.eq_ignore_ascii_case("self") {
                if !merc_mode {
                    eprintln!(
                        "Warning: --exclude-equipped '{tok}' ignored for the target character itself (only applies to --merc)"
                    );
                }
                continue;
            }
            if tok.eq_ignore_ascii_case(&primary_name) {
                if !merc_mode {
                    eprintln!(
                        "Warning: --exclude-equipped '{tok}' ignored for the target character itself"
                    );
                }
                continue;
            }
            let matched = extras
                .iter()
                .any(|c| tok.eq_ignore_ascii_case(&c.char_name()));
            if !matched {
                eprintln!("Warning: --exclude-equipped '{tok}' did not match any loaded character");
            }
        }
    }
}

fn resolve_socket_respec_level(level: Option<i32>, theoretical: bool) -> Option<i32> {
    level.or_else(|| theoretical.then_some(THEORETICAL_CHAR_LEVEL))
}

fn apply_respec_skill_plan(
    prep: &mut PreparedOptimize,
    target_level: i32,
    palette: &Palette,
) -> Result<Option<ExitCode>> {
    if prep.left_skill.is_none() && prep.right_skill.is_none() {
        return Ok(None);
    }
    let left_id = prep.left_skill.and_then(SkillOverride::skill_id);
    let right_id = prep.right_skill.and_then(SkillOverride::skill_id);
    let Some(skill_spec) = resolve_respec_skill_spec(prep.primary.char_class(), left_id, right_id)
    else {
        return Ok(None);
    };
    let tree = SkillTree::load(&prep.data_source).context("failed to load skill tree")?;
    let extra_utilities: &[&str] = if right_id == Some(SkillId::SALVATION) {
        &["Salvation"]
    } else {
        &[]
    };
    let plan = match plan_respec_skills_with_utilities(
        &prep.primary,
        skill_spec,
        &tree,
        Some(target_level),
        extra_utilities,
    ) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("Error: {err}");
            return Ok(Some(ExitCode::FAILURE));
        }
    };
    prep.primary = apply_skill_plan(&prep.primary, &plan);
    if !writeln_stdout(format_args!(
        "{}\n",
        format_skill_plan_styled(&plan, palette)
    ))? {
        return Ok(Some(ExitCode::SUCCESS));
    }
    Ok(None)
}

fn run_optimize_socket(args: &OptimizeSocketArgs) -> Result<ExitCode> {
    if args.merc && args.shared.route.is_some() {
        eprintln!("Error: --route is not supported on `optimize socket --merc` (use --target)");
        return Ok(ExitCode::from(2));
    }
    if !args.merc && (!args.require_aura.is_empty() || args.no_procs || args.target.is_some()) {
        eprintln!(
            "Error: --require-aura, --no-procs, and --target require --merc on `optimize socket`"
        );
        return Ok(ExitCode::from(2));
    }
    let required_auras = match parse_required_auras(&args.require_aura) {
        Ok(mask) => mask,
        Err(err) => {
            eprintln!("Error: {err}");
            return Ok(ExitCode::from(2));
        }
    };
    let mut prep = match prepare_optimize(&args.shared, args.level, args.merc)? {
        PrepareOutcome::Ready(p) => *p,
        PrepareOutcome::Exit(code) => return Ok(code),
    };
    warn_unmatched_exclude_equipped(
        &args.shared.exclude_equipped,
        &prep.primary,
        &prep.extras,
        args.merc,
    );

    if args.merc && args.respec {
        eprintln!("Error: --respec cannot be combined with --merc");
        return Ok(ExitCode::from(2));
    }
    let palette = Palette::for_color(resolve_use_color(&args.shared));
    let respec = if args.respec {
        let respec_level = resolve_socket_respec_level(args.level, args.theoretical);
        let budget = match compute_respec_budget(&prep.primary, respec_level) {
            Ok(r) => r,
            Err(err) => {
                eprintln!("Error: {err}");
                return Ok(ExitCode::FAILURE);
            }
        };
        if let Some(code) = apply_respec_skill_plan(&mut prep, budget.char_level, &palette)? {
            return Ok(code);
        }
        Some(budget)
    } else {
        None
    };
    if !args.merc {
        let eff_level = respec
            .map(|r| r.char_level)
            .or(args.level)
            .unwrap_or_else(|| effective_char_level(&prep.primary));
        emit_player_optimize_warnings(&prep, &args.shared.build, eff_level, args.theoretical);
    }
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
            target_type: prep.target_type,
            route: args.shared.route,
            monsters: Some(&prep.monsters),
            merc_target: args.target,
            left_skill: prep.left_skill,
            right_skill: prep.right_skill,
            overrides: prep.overrides.as_ref(),
            theoretical: args.theoretical,
            theoretical_bases: args.theoretical_bases,
            theoretical_unique: args.theoretical_unique,
            max_rolls: args.max_rolls,
            level: args.level,
            respec,
            no_quest: args.no_quest,
            merc: args.merc,
            required_auras,
            include_merc_procs: !args.no_procs,
            exclude_equipped: &args.shared.exclude_equipped,
            include_merc_equipped: !args.shared.no_merc_gear,
            ignore_ids: &args.shared.ignore_ids,
            user_presets_dir: prep.user_presets_dir.as_deref(),
        },
    ) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("Error: {err}");
            return Ok(ExitCode::FAILURE);
        }
    };

    let _ = writeln_stdout(format_args!(
        "{}",
        format_socket_report_with_options(
            &report,
            &palette,
            args.shared.show_id,
            args.shared.monte_carlo.unwrap_or(0),
        )
    ))?;
    Ok(ExitCode::SUCCESS)
}

fn resolve_craft_actor_level(
    flag: &str,
    spec: &str,
    primary: &D2SStruct,
    extras: &[D2SStruct],
) -> std::result::Result<i32, String> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(format!("{flag} cannot be empty"));
    }
    if let Ok(lvl) = trimmed.parse::<i32>() {
        if (1..=99).contains(&lvl) {
            return Ok(lvl);
        }
        return Err(format!("{flag} level must be in 1..=99, got {lvl}"));
    }
    if primary.char_name().eq_ignore_ascii_case(trimmed) {
        return Ok(effective_char_level(primary));
    }
    if let Some(ch) = extras
        .iter()
        .find(|c| c.char_name().eq_ignore_ascii_case(trimmed))
    {
        return Ok(effective_char_level(ch));
    }
    let mut names: Vec<String> = vec![primary.char_name().into_owned()];
    names.extend(extras.iter().map(|c| c.char_name().into_owned()));
    Err(format!(
        "{flag} '{trimmed}' is neither a level (1-99) nor a loaded character (available: {})",
        names.join(", ")
    ))
}

fn run_optimize_craft(args: &OptimizeCraftArgs) -> Result<ExitCode> {
    if args.shared.route.is_some() {
        eprintln!("Error: --route is not supported on `optimize craft`");
        return Ok(ExitCode::from(2));
    }
    if !args.merc && (!args.require_aura.is_empty() || args.no_procs || args.target.is_some()) {
        eprintln!(
            "Error: --require-aura, --no-procs, and --target require --merc on `optimize craft`"
        );
        return Ok(ExitCode::from(2));
    }
    if args.rolls == 0 {
        eprintln!("Error: --rolls must be >= 1");
        return Ok(ExitCode::from(2));
    }
    let confidence = if args.confidence >= 1.0 && args.confidence < 100.0 {
        args.confidence / 100.0
    } else if args.confidence > 0.0 && args.confidence < 1.0 {
        args.confidence
    } else {
        eprintln!(
            "Error: --confidence must be in (0, 1) or [1, 100), got {}",
            args.confidence
        );
        return Ok(ExitCode::from(2));
    };
    let required_auras = match parse_required_auras(&args.require_aura) {
        Ok(mask) => mask,
        Err(err) => {
            eprintln!("Error: {err}");
            return Ok(ExitCode::from(2));
        }
    };
    let prep = match prepare_optimize(&args.shared, args.level, args.merc)? {
        PrepareOutcome::Ready(p) => *p,
        PrepareOutcome::Exit(code) => return Ok(code),
    };
    let resolver = prep.ctx.resolver(prep.primary.version.or_default_d2r());
    warn_unmatched_exclude_equipped(
        &args.shared.exclude_equipped,
        &prep.primary,
        &prep.extras,
        args.merc,
    );

    let crafter_level = match args
        .crafter
        .as_deref()
        .map(|s| resolve_craft_actor_level("--crafter", s, &prep.primary, &prep.extras))
        .transpose()
    {
        Ok(lvl) => lvl,
        Err(msg) => {
            eprintln!("Error: {msg}");
            return Ok(ExitCode::from(2));
        }
    };
    let gambler_level = match args
        .gambler
        .as_deref()
        .map(|s| resolve_craft_actor_level("--gambler", s, &prep.primary, &prep.extras))
        .transpose()
    {
        Ok(lvl) => lvl,
        Err(msg) => {
            eprintln!("Error: {msg}");
            return Ok(ExitCode::from(2));
        }
    };

    if !args.merc {
        let eff_level = args
            .level
            .unwrap_or_else(|| effective_char_level(&prep.primary));
        emit_player_optimize_warnings(&prep, &args.shared.build, eff_level, args.theoretical);
    }

    let craft_config_path = (!args.shared.common.no_config).then(get_craft_config_path);
    let report = match optimize_crafts(
        &prep.primary,
        &prep.extras,
        &prep.stashes,
        resolver,
        &prep.formulas,
        &CraftOptimizeOptions {
            build: &args.shared.build,
            max_charm_slots: args.shared.charm_slots,
            limit: args.limit,
            keep_equipped: prep.keep_gear,
            targets: args.shared.targets,
            target_type: prep.target_type,
            monsters: Some(&prep.monsters),
            merc_target: args.target,
            left_skill: prep.left_skill,
            right_skill: prep.right_skill,
            overrides: prep.overrides.as_ref(),
            theoretical: args.theoretical,
            level: args.level,
            crafter_level,
            gambler_level,
            rolls: args.rolls,
            confidence,
            families: &args.family,
            slots: &args.slot,
            merc: args.merc,
            required_auras,
            include_merc_procs: !args.no_procs,
            exclude_equipped: &args.shared.exclude_equipped,
            include_merc_equipped: !args.shared.no_merc_gear,
            ignore_ids: &args.shared.ignore_ids,
            user_presets_dir: prep.user_presets_dir.as_deref(),
            craft_config_path: craft_config_path.as_deref(),
        },
    ) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("Error: {err}");
            return Ok(ExitCode::FAILURE);
        }
    };

    let palette = Palette::for_color(resolve_use_color(&args.shared));
    let output = if args.recommend {
        format_craft_recommendations_styled(&report, &palette)
    } else {
        format_craft_report_styled(&report, &palette)
    };
    let _ = writeln_stdout(format_args!("{output}"))?;
    Ok(ExitCode::SUCCESS)
}

fn run_optimize_respec(args: &OptimizeRespecArgs) -> Result<ExitCode> {
    let mut prep = match prepare_optimize(&args.shared, args.level, false)? {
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

    let palette = Palette::for_color(resolve_use_color(&args.shared));
    if let Some(code) = apply_respec_skill_plan(&mut prep, respec.char_level, &palette)? {
        return Ok(code);
    }

    run_profile_optimize(prep, &args.shared, args.limit, Some(&respec))
}

pub(crate) fn run_optimize(cmd: OptimizeCommand) -> Result<ExitCode> {
    match cmd.subcommand {
        Some(OptimizeSubcommand::Merc(args)) => run_optimize_merc(&args),
        Some(OptimizeSubcommand::Socket(args)) => run_optimize_socket(&args),
        Some(OptimizeSubcommand::Craft(args)) => run_optimize_craft(&args),
        Some(OptimizeSubcommand::Respec(args)) => run_optimize_respec(&args),
        None => {
            let prep = match prepare_optimize(&cmd.args.shared, None, false)? {
                PrepareOutcome::Ready(p) => *p,
                PrepareOutcome::Exit(code) => return Ok(code),
            };
            run_profile_optimize(prep, &cmd.args.shared, cmd.args.limit, None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_gear_flag_parses_bare_and_equals_syntax() {
        // Bare --keep-gear before positional character name defaults to "all".
        let bare = TestOptimize::parse_from(["d2savior optimize", "--keep-gear", "smite"]);
        assert_eq!(
            bare.args.shared.keep_gear,
            Some(KeepGearSpec::Expr("all".to_owned()))
        );
        assert_eq!(
            bare.args.shared.common.file_path,
            vec![PathBuf::from("smite")]
        );

        // Explicit --keep-gear=weapon+helm parses slot expression.
        let explicit =
            TestOptimize::parse_from(["d2savior optimize", "--keep-gear=weapon+helm", "smite"]);
        assert_eq!(
            explicit.args.shared.keep_gear,
            Some(KeepGearSpec::Expr("weapon+helm".to_owned()))
        );
        assert_eq!(
            explicit.args.shared.common.file_path,
            vec![PathBuf::from("smite")]
        );

        // Invalid expression is rejected by clap's value_parser.
        let invalid =
            TestOptimize::try_parse_from(["d2savior optimize", "--keep-gear=foo+bar", "smite"]);
        assert!(invalid.is_err());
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

    use clap::Parser;

    #[derive(Parser)]
    struct TestOptimize {
        #[command(flatten)]
        args: OptimizeArgs,
    }

    #[test]
    fn build_overrides_handles_flags_and_shorthands() {
        let parsed = TestOptimize::parse_from([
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
            "--min-fire-abs",
            "15",
            "--min-ow",
            "10",
        ]);
        let ov = build_overrides(&parsed.args.shared)
            .expect("valid overrides")
            .expect("non-empty overrides");
        assert_eq!(ov.require_cbf, Some(false));
        assert_eq!(ov.allow_mf, Some(true));
        assert_eq!(ov.min_block, Some(75)); // --max-block overrides --min-block
        assert_eq!(ov.ignore_pr, Some(true));
        assert_eq!(ov.min_pr, None); // --ignore-pr clears --min-pr and disables PR floor in engine
        assert_eq!(ov.min_fr, Some(-10));
        assert_eq!(ov.min_fire_abs, Some(15));
        assert_eq!(ov.min_ow, Some(10));

        let empty = TestOptimize::parse_from(["d2savior optimize"]);
        assert!(
            build_overrides(&empty.args.shared)
                .expect("valid")
                .is_none()
        );
    }

    #[test]
    fn build_overrides_handles_ctc_teleport_flags() {
        let disallowed = TestOptimize::parse_from(["d2savior optimize", "--no-ctc-teleport"]);
        let ov = build_overrides(&disallowed.args.shared)
            .expect("valid")
            .expect("non-empty overrides");
        assert_eq!(ov.no_ctc_teleport, Some(true));

        let allowed = TestOptimize::parse_from(["d2savior optimize", "--ctc-teleport"]);
        let ov = build_overrides(&allowed.args.shared)
            .expect("valid")
            .expect("non-empty overrides");
        assert_eq!(ov.no_ctc_teleport, Some(false));

        let last_wins =
            TestOptimize::parse_from(["d2savior optimize", "--no-ctc-teleport", "--ctc-teleport"]);
        let ov = build_overrides(&last_wins.args.shared)
            .expect("valid")
            .expect("non-empty overrides");
        assert_eq!(ov.no_ctc_teleport, Some(false));
    }

    #[test]
    fn build_overrides_handles_life_tap_override_flags() {
        let disallowed = TestOptimize::parse_from(["d2savior optimize", "--no-life-tap-override"]);
        let ov = build_overrides(&disallowed.args.shared)
            .expect("valid")
            .expect("non-empty overrides");
        assert_eq!(ov.no_life_tap_override, Some(true));

        let allowed = TestOptimize::parse_from(["d2savior optimize", "--life-tap-override"]);
        let ov = build_overrides(&allowed.args.shared)
            .expect("valid")
            .expect("non-empty overrides");
        assert_eq!(ov.no_life_tap_override, Some(false));

        let last_wins = TestOptimize::parse_from([
            "d2savior optimize",
            "--no-life-tap-override",
            "--life-tap-override",
        ]);
        let ov = build_overrides(&last_wins.args.shared)
            .expect("valid")
            .expect("non-empty overrides");
        assert_eq!(ov.no_life_tap_override, Some(false));
    }

    #[test]
    fn build_overrides_handles_lifetap_ctc_flags() {
        let req = TestOptimize::parse_from(["d2savior optimize", "--require-lifetap"]);
        let ov = build_overrides(&req.args.shared)
            .expect("valid")
            .expect("non-empty overrides");
        assert_eq!(ov.min_lifetap_ctc, Some(1));

        let no_req = TestOptimize::parse_from(["d2savior optimize", "--no-require-lifetap"]);
        let ov = build_overrides(&no_req.args.shared)
            .expect("valid")
            .expect("non-empty overrides");
        assert_eq!(ov.min_lifetap_ctc, Some(0));

        let req_overrides_no_req = TestOptimize::parse_from([
            "d2savior optimize",
            "--no-require-lifetap",
            "--require-lifetap",
        ]);
        let ov = build_overrides(&req_overrides_no_req.args.shared)
            .expect("valid")
            .expect("non-empty overrides");
        assert_eq!(ov.min_lifetap_ctc, Some(1));

        let explicit = TestOptimize::parse_from(["d2savior optimize", "--min-lifetap-ctc", "15"]);
        let ov = build_overrides(&explicit.args.shared)
            .expect("valid")
            .expect("non-empty overrides");
        assert_eq!(ov.min_lifetap_ctc, Some(15));

        let both = TestOptimize::parse_from([
            "d2savior optimize",
            "--require-lifetap",
            "--min-lifetap-ctc",
            "5",
        ]);
        let ov = build_overrides(&both.args.shared)
            .expect("valid")
            .expect("non-empty overrides");
        assert_eq!(ov.min_lifetap_ctc, Some(5));

        let both_zero = TestOptimize::parse_from([
            "d2savior optimize",
            "--require-lifetap",
            "--min-lifetap-ctc",
            "0",
        ]);
        let ov = build_overrides(&both_zero.args.shared)
            .expect("valid")
            .expect("non-empty overrides");
        assert_eq!(ov.min_lifetap_ctc, Some(1));
    }

    #[test]
    fn build_overrides_handles_fade_proc_flags() {
        let enabled = TestOptimize::parse_from(["d2savior optimize", "--with-fade-proc"]);
        let ov = build_overrides(&enabled.args.shared)
            .expect("valid")
            .expect("non-empty overrides");
        assert_eq!(ov.fade_proc, Some(true));

        let disabled = TestOptimize::parse_from(["d2savior optimize", "--no-fade-proc"]);
        let ov = build_overrides(&disabled.args.shared)
            .expect("valid")
            .expect("non-empty overrides");
        assert_eq!(ov.fade_proc, Some(false));

        let last_wins =
            TestOptimize::parse_from(["d2savior optimize", "--with-fade-proc", "--no-fade-proc"]);
        let ov = build_overrides(&last_wins.args.shared)
            .expect("valid")
            .expect("non-empty overrides");
        assert_eq!(ov.fade_proc, Some(false));
    }

    #[test]
    fn build_overrides_handles_rip_and_require_flag() {
        let rip = TestOptimize::parse_from(["d2savior optimize", "--rip"]);
        let ov = build_overrides(&rip.args.shared)
            .expect("valid")
            .expect("non-empty overrides");
        assert_eq!(ov.required_flags, d2savior_opt::gear_flag::RIP);
        assert_eq!(ov.cleared_flags, 0);

        let no_rip = TestOptimize::parse_from(["d2savior optimize", "--no-rip"]);
        let ov = build_overrides(&no_rip.args.shared)
            .expect("valid")
            .expect("non-empty overrides");
        assert_eq!(ov.required_flags, 0);
        assert_eq!(ov.cleared_flags, d2savior_opt::gear_flag::RIP);

        let via_generic = TestOptimize::parse_from(["d2savior optimize", "--require-flag", "rip"]);
        let ov = build_overrides(&via_generic.args.shared)
            .expect("valid")
            .expect("non-empty overrides");
        assert_eq!(ov.required_flags, d2savior_opt::gear_flag::RIP);

        let bad = TestOptimize::parse_from(["d2savior optimize", "--require-flag", "bogus"]);
        assert!(build_overrides(&bad.args.shared).is_err());

        let multi =
            TestOptimize::parse_from(["d2savior optimize", "--rip", "--teleport", "--no-pmh"]);
        let ov = build_overrides(&multi.args.shared)
            .expect("valid")
            .expect("non-empty overrides");
        assert_eq!(
            ov.required_flags,
            d2savior_opt::gear_flag::RIP | d2savior_opt::gear_flag::TELEPORT
        );
        assert_eq!(ov.cleared_flags, d2savior_opt::gear_flag::PMH);

        let via_csv = TestOptimize::parse_from(["d2savior optimize", "--require-flag", "tele,pmh"]);
        let ov = build_overrides(&via_csv.args.shared)
            .expect("valid")
            .expect("non-empty overrides");
        assert_eq!(
            ov.required_flags,
            d2savior_opt::gear_flag::TELEPORT | d2savior_opt::gear_flag::PMH
        );
    }

    #[derive(Parser)]
    struct TestOptimizeCmd {
        #[command(flatten)]
        cmd: OptimizeCommand,
    }

    #[test]
    fn optimize_craft_cli_flags_parse() {
        let parsed = TestOptimizeCmd::parse_from([
            "d2savior optimize",
            "craft",
            "--rolls",
            "100",
            "--confidence",
            "75",
            "--theoretical",
            "--level",
            "93",
            "--gambler",
            "95",
            "--crafter",
            "sork",
            "--family",
            "caster,blood",
            "--slot",
            "amulet,gloves",
            "--merc",
            "--recommend",
            "--limit",
            "3",
        ]);
        let Some(OptimizeSubcommand::Craft(craft)) = parsed.cmd.subcommand else {
            panic!("expected craft subcommand");
        };
        assert_eq!(craft.rolls, 100);
        assert!((craft.confidence - 75.0).abs() < 1e-9);
        assert!(craft.theoretical);
        assert_eq!(craft.level, Some(93));
        assert_eq!(craft.gambler.as_deref(), Some("95"));
        assert_eq!(craft.crafter.as_deref(), Some("sork"));
        assert_eq!(craft.family, vec![CraftFamily::Caster, CraftFamily::Blood]);
        assert_eq!(craft.slot, vec![CraftSlot::Amulet, CraftSlot::Gloves]);
        assert!(craft.merc);
        assert!(craft.recommend);
        assert_eq!(craft.limit, 3);
    }

    #[test]
    fn resolve_socket_respec_level_respects_theoretical_default() {
        assert_eq!(resolve_socket_respec_level(None, false), None);
        assert_eq!(
            resolve_socket_respec_level(None, true),
            Some(THEORETICAL_CHAR_LEVEL)
        );
        assert_eq!(resolve_socket_respec_level(Some(85), false), Some(85));
        assert_eq!(resolve_socket_respec_level(Some(85), true), Some(85));
    }

    #[test]
    fn color_flags_and_no_color_env_follow_precedence() {
        // Mutual overrides_with: last flag wins.
        let no_then_always =
            TestOptimize::parse_from(["d2savior optimize", "--no-color", "--color=always"]);
        assert!(!no_then_always.args.shared.no_color);
        assert_eq!(no_then_always.args.shared.color, Some(ColorArg::Always));

        let always_then_no =
            TestOptimize::parse_from(["d2savior optimize", "--color=always", "--no-color"]);
        assert!(always_then_no.args.shared.no_color);
        assert_eq!(always_then_no.args.shared.color, None);

        // NO_COLOR="" is ignored per no-color.org; non-empty disables color.
        assert!(!is_no_color_env_set(None));
        assert!(!is_no_color_env_set(Some(OsStr::new(""))));
        assert!(is_no_color_env_set(Some(OsStr::new("1"))));

        // Non-UTF-8 non-empty NO_COLOR is still treated as set.
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt as _;
            assert!(is_no_color_env_set(Some(OsStr::from_bytes(&[0xFF]))));
        }

        // --color=always ignores NO_COLOR and config.
        assert!(resolve_use_color_with(
            false,
            Some(ColorArg::Always),
            true,
            ColorPreference::Never,
            false
        ));
        // --color=auto defers to NO_COLOR, overrides config when NO_COLOR unset.
        assert!(!resolve_use_color_with(
            false,
            Some(ColorArg::Auto),
            true,
            ColorPreference::Always,
            true
        ));
        assert!(resolve_use_color_with(
            false,
            Some(ColorArg::Auto),
            false,
            ColorPreference::Never,
            true
        ));
        assert!(!resolve_use_color_with(
            false,
            Some(ColorArg::Auto),
            false,
            ColorPreference::Always,
            false
        ));
        // --color=never and --no-color disable color.
        assert!(!resolve_use_color_with(
            true,
            Some(ColorArg::Always),
            false,
            ColorPreference::Always,
            true
        ));
        assert!(!resolve_use_color_with(
            false,
            Some(ColorArg::Never),
            false,
            ColorPreference::Always,
            true
        ));
        // Fallback: NO_COLOR > config.toml > TTY.
        assert!(!resolve_use_color_with(
            false,
            None,
            true,
            ColorPreference::Always,
            true
        ));
        assert!(resolve_use_color_with(
            false,
            None,
            false,
            ColorPreference::Always,
            false
        ));
        assert!(!resolve_use_color_with(
            false,
            None,
            false,
            ColorPreference::Never,
            true
        ));
        assert!(resolve_use_color_with(
            false,
            None,
            false,
            ColorPreference::Auto,
            true
        ));
    }
}
