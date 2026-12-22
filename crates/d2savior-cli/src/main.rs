//! Native CLI binary for Diablo II: Resurrected save and shared stash inspection.

mod common;
mod config;
mod optimize;

use std::env;
use std::fmt;
use std::fs;
use std::io::{self, IsTerminal as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::UNIX_EPOCH;

use anyhow::{Context, Result};
use clap::{Args, Parser, Subcommand, ValueEnum};
use d2savior_core::bitstream_debug::{search_bits, search_bytes};
use d2savior_core::char_formatter::{
    CharListRow, format_char_find, format_char_info, format_char_list, format_char_summary,
    format_timestamp,
};
use d2savior_core::d2s_struct::D2SStruct;
use d2savior_core::ibitstream::IBitStream;
use d2savior_core::io::{D2iContent, load_d2i, load_d2s};
use d2savior_core::item::D2Item;
use d2savior_core::item_formatter::{
    FindPattern, format_item_find, format_item_info, format_item_summary,
};
use d2savior_core::keybinds::{format_keybindings, parse_key_file, resolve_key_file_path};
#[cfg(feature = "embed-data")]
use d2savior_core::loader::EmbeddedDataSource;
use d2savior_core::loader::{DataError, DataSource, FsDataSource};
use d2savior_core::resolver::{GameDataContext, GameDataResolver};
use d2savior_core::stash::SharedStash;
use d2savior_core::stash_formatter::{
    format_stash_find, format_stash_info, format_stash_summary, format_stash_tab_find,
    format_stash_tab_info, format_stash_tab_summary,
};
use d2savior_core::versions::SaveVersion;

use crate::common::{SaveFileKind, report_parse_error, resolve_and_save_targets};
use crate::config::{ColorPreference, load_color_preference};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum ColorArg {
    Auto,
    Always,
    Never,
}

#[derive(Debug, Args)]
pub(crate) struct CommonArgs {
    /// Path to the .d2s save file(s), directory, or .d2i stash/item file(s)
    pub(crate) file_path: Vec<PathBuf>,

    /// Do not read from or write to the configuration file
    #[arg(long)]
    pub(crate) no_config: bool,

    /// Set language (e.g. enUS, zhCN, zhTW)
    #[arg(long, value_name = "LANG_KEY")]
    pub(crate) lang: Option<String>,

    /// Path to Diablo II game data directory (overrides default discovery / embedded data)
    #[arg(long, value_name = "DIR")]
    pub(crate) data_dir: Option<PathBuf>,

    /// Disable ANSI color output (overrides --color, NO_COLOR, and config.toml)
    #[arg(long, overrides_with = "color")]
    pub(crate) no_color: bool,

    /// Control ANSI color output: auto (TTY only), always, or never
    #[arg(long, value_enum, value_name = "WHEN", overrides_with = "no_color")]
    pub(crate) color: Option<ColorArg>,
}

/// Resolve whether ANSI colors should be emitted using precedence:
/// `--no-color` / `--color` > `NO_COLOR` > `config.toml` (`color`) > stdout TTY.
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
            ColorArg::Auto => is_tty,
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

pub(crate) fn resolve_use_color(common: &CommonArgs) -> bool {
    let no_color_env = env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
    let cfg_pref = if common.no_config {
        ColorPreference::Auto
    } else {
        load_color_preference(None)
    };
    resolve_use_color_with(
        common.no_color,
        common.color,
        no_color_env,
        cfg_pref,
        io::stdout().is_terminal(),
    )
}

#[derive(Debug, Parser)]
#[command(
    name = "d2savior",
    about = "Diablo II Save and Shared Stash File Parser",
    args_conflicts_with_subcommands = true
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,

    #[command(flatten)]
    parse: ParseArgs,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// List Diablo II characters in save directory
    List(ListArgs),
    /// Display Diablo II shared stash in save directory
    Stash(StashArgs),
    /// Show character skill hotkeys and .key bindings
    Keybindings(KeybindingsArgs),
    /// Optimize character gear and charms across saves and shared stash
    Optimize(Box<optimize::OptimizeCommand>),
}

#[derive(Debug, Args)]
struct KeybindingsArgs {
    #[command(flatten)]
    common: CommonArgs,

    /// Show compact summary (assigned skill hotkeys, active skills, and core keys)
    #[arg(long)]
    summary: bool,
}

#[derive(Debug, Args)]
struct ListArgs {
    #[command(flatten)]
    common: CommonArgs,
}

#[derive(Debug, Args)]
struct StashArgs {
    #[command(flatten)]
    common: CommonArgs,

    /// Find items matching regex pattern in name or type (case-insensitive)
    #[arg(short = 'f', long, value_name = "PATTERN")]
    find: Option<String>,

    /// Show compact summary instead of full dump
    #[arg(long)]
    summary: bool,

    /// Show only a specific 1-based stash tab (in --summary mode, includes item properties)
    #[arg(short = 't', long, value_name = "N")]
    tab: Option<usize>,

    /// Show debug info
    #[arg(short = 'd', long)]
    debug: bool,
}

#[derive(Debug, Args)]
struct ParseArgs {
    #[command(flatten)]
    common: CommonArgs,

    /// Find items matching regex pattern in name or type (case-insensitive)
    #[arg(short = 'f', long, value_name = "PATTERN")]
    find: Option<String>,

    /// Show compact summary instead of full dump
    #[arg(long)]
    summary: bool,

    /// Show only a specific 1-based stash tab (in --summary mode, includes item properties)
    #[arg(short = 't', long, value_name = "N")]
    tab: Option<usize>,

    /// Show debug info
    #[arg(short = 'd', long)]
    debug: bool,

    /// Search bit pattern (e.g. "10110011")
    #[arg(short = 's', long, value_name = "PATTERN")]
    search: Option<String>,

    /// Search byte pattern (e.g. "4a4d")
    #[arg(long, value_name = "HEX")]
    search_bytes: Option<String>,
}

struct InspectOptions<'a> {
    summary: bool,
    debug: bool,
    find: Option<&'a FindPattern>,
    tab: Option<usize>,
    search: Option<&'a str>,
    search_bytes: Option<&'a str>,
}

fn compile_find_pattern(pattern: Option<&str>) -> Result<Option<FindPattern>> {
    pattern
        .map(|p| FindPattern::new(p).with_context(|| format!("invalid --find regex pattern '{p}'")))
        .transpose()
}

enum ParsedFile {
    Char(Box<D2SStruct>),
    Stash(SharedStash),
    Item(Box<D2Item>),
}

/// Write a line to stdout, returning `Ok(false)` if downstream closed the pipe (`BrokenPipe`).
pub(crate) fn writeln_stdout(args: fmt::Arguments<'_>) -> io::Result<bool> {
    let mut out = io::stdout().lock();
    match out.write_fmt(args).and_then(|()| out.write_all(b"\n")) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::BrokenPipe => Ok(false),
        Err(err) => Err(err),
    }
}

fn discover_data_dir() -> Option<PathBuf> {
    if let Some(env_dir) = env::var_os("D2SAVIOR_DATA_DIR") {
        let p = PathBuf::from(env_dir);
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Ok(cwd) = env::current_dir() {
        let candidate = cwd.join("data");
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    if let Ok(exe) = env::current_exe() {
        for ancestor in exe.ancestors().skip(1) {
            let candidate = ancestor.join("data");
            if candidate.is_dir() {
                return Some(candidate);
            }
        }
    }
    None
}

pub(crate) enum CliDataSource {
    Fs(FsDataSource),
    #[cfg(feature = "embed-data")]
    Embedded(EmbeddedDataSource),
}

impl CliDataSource {
    pub(crate) fn describe(&self) -> String {
        match self {
            Self::Fs(fs) => format!("'{}'", fs.root().display()),
            #[cfg(feature = "embed-data")]
            Self::Embedded(_) => "embedded game data".to_owned(),
        }
    }
}

impl DataSource for CliDataSource {
    fn read_file(
        &self,
        rel_path: &str,
    ) -> std::result::Result<std::borrow::Cow<'_, str>, DataError> {
        match self {
            Self::Fs(fs) => fs.read_file(rel_path),
            #[cfg(feature = "embed-data")]
            Self::Embedded(emb) => emb.read_file(rel_path),
        }
    }

    fn exists(&self, rel_path: &str) -> bool {
        match self {
            Self::Fs(fs) => fs.exists(rel_path),
            #[cfg(feature = "embed-data")]
            Self::Embedded(emb) => emb.exists(rel_path),
        }
    }
}

pub(crate) fn open_data_source(data_dir: Option<&Path>) -> Result<CliDataSource> {
    if let Some(dir) = data_dir {
        return Ok(CliDataSource::Fs(FsDataSource::new(dir)));
    }
    if let Some(dir) = discover_data_dir() {
        return Ok(CliDataSource::Fs(FsDataSource::new(dir)));
    }
    #[cfg(feature = "embed-data")]
    {
        Ok(CliDataSource::Embedded(EmbeddedDataSource))
    }
    #[cfg(not(feature = "embed-data"))]
    {
        anyhow::bail!(
            "Could not locate game data directory. Pass --data-dir <PATH> or set D2SAVIOR_DATA_DIR."
        );
    }
}

fn load_context(data_dir: Option<&Path>, lang: Option<&str>) -> Result<GameDataContext> {
    let lang_key = lang.unwrap_or("enUS");
    let source = open_data_source(data_dir)?;
    GameDataContext::load(&source, lang_key)
        .with_context(|| format!("failed to load game data from {}", source.describe()))
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    let trimmed = hex.trim();
    let (chunks, rem) = trimmed.as_bytes().as_chunks::<2>();
    if chunks.is_empty() || !rem.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(chunks.len());
    for &[hi, lo] in chunks {
        let h = hex_nibble(hi)?;
        let l = hex_nibble(lo)?;
        out.push((h << 4) | l);
    }
    Some(out)
}

fn run_bitstream_searches(bytes: &[u8], opts: &InspectOptions<'_>) -> io::Result<bool> {
    let bs = IBitStream::new(bytes);
    if let Some(pattern) = opts.search {
        let matches = search_bits(&bs, pattern, 16);
        if !writeln_stdout(format_args!(
            "\n=== Bit Search: {pattern} ({} matches) ===",
            matches.len()
        ))? {
            return Ok(false);
        }
        for m in matches {
            if !writeln_stdout(format_args!(
                "  Offset {} (byte {}, bit {}): {}",
                m.offset, m.byte, m.bit, m.context
            ))? {
                return Ok(false);
            }
        }
    }
    if let Some(hex) = opts.search_bytes {
        match decode_hex(hex) {
            Some(pat) => {
                let matches = search_bytes(&bs, &pat, 4);
                if !writeln_stdout(format_args!(
                    "\n=== Byte Search: {hex} ({} matches) ===",
                    matches.len()
                ))? {
                    return Ok(false);
                }
                for m in matches {
                    if !writeln_stdout(format_args!(
                        "  Offset 0x{:X} ({}): {}",
                        m.offset, m.offset, m.context
                    ))? {
                        return Ok(false);
                    }
                }
            }
            None => {
                eprintln!("Error: Invalid hex byte pattern '{hex}'");
            }
        }
    }
    Ok(true)
}

fn print_bitstream_final_state(byte_len: usize) -> io::Result<bool> {
    let total_bits = byte_len.saturating_mul(8);
    writeln_stdout(format_args!(
        "\n=== BitStream Final State ===\nTotal bits: {total_bits}\nFinal offset: {total_bits}\nRemaining: 0"
    ))
}

fn parse_file(
    file_path: &Path,
    kind: SaveFileKind,
    ctx: &GameDataContext,
    debug: bool,
) -> io::Result<Option<(ParsedFile, Vec<u8>)>> {
    match kind {
        SaveFileKind::Stash => match load_d2i(file_path, &ctx.game_data) {
            Ok((D2iContent::Stash(stash), bytes)) => {
                if debug && bytes.starts_with(&[0x55, 0xAA, 0x55, 0xAA]) {
                    let _ = print_bitstream_final_state(bytes.len())?;
                }
                Ok(Some((ParsedFile::Stash(stash), bytes)))
            }
            Ok((D2iContent::Item(item), bytes)) => Ok(Some((ParsedFile::Item(item), bytes))),
            Err(err) => {
                report_parse_error(file_path, &err, debug);
                Ok(None)
            }
        },
        SaveFileKind::Char => match load_d2s(file_path, &ctx.game_data) {
            Ok((char_data, bytes)) => {
                if debug {
                    let _ = print_bitstream_final_state(bytes.len())?;
                }
                Ok(Some((ParsedFile::Char(Box::new(char_data)), bytes)))
            }
            Err(err) => {
                report_parse_error(file_path, &err, debug);
                Ok(None)
            }
        },
    }
}

fn format_parsed(
    parsed: &ParsedFile,
    summary: bool,
    resolver: &GameDataResolver<'_>,
    find_pattern: Option<&FindPattern>,
    tab: Option<usize>,
) -> Option<String> {
    if let Some(pattern) = find_pattern {
        return match parsed {
            ParsedFile::Char(char_data) => format_char_find(char_data, pattern, resolver, summary),
            ParsedFile::Stash(stash) => tab.map_or_else(
                || format_stash_find(stash, pattern, resolver, summary),
                |tab_num| format_stash_tab_find(stash, tab_num, pattern, resolver, summary),
            ),
            ParsedFile::Item(item) => format_item_find(item, pattern, resolver, summary),
        };
    }

    match (parsed, summary) {
        (ParsedFile::Char(char_data), false) => Some(format_char_info(char_data, resolver)),
        (ParsedFile::Char(char_data), true) => Some(format_char_summary(char_data, resolver)),
        (ParsedFile::Stash(stash), false) => tab.map_or_else(
            || Some(format_stash_info(stash, resolver)),
            |tab_num| format_stash_tab_info(stash, tab_num, resolver),
        ),
        (ParsedFile::Stash(stash), true) => tab.map_or_else(
            || Some(format_stash_summary(stash, resolver)),
            |tab_num| format_stash_tab_summary(stash, tab_num, resolver),
        ),
        (ParsedFile::Item(item), false) => Some(format!(
            "=== Item Info ===\n{}",
            format_item_info(item, resolver, "  ", None, None)
        )),
        (ParsedFile::Item(item), true) => {
            let ver = item.version.or_default_d2r();
            Some(format!(
                "=== Item Summary ===\n- {}",
                format_item_summary(item, resolver, ver, true, None)
            ))
        }
    }
}

fn evaluate_file(
    file_path: &Path,
    opts: &InspectOptions<'_>,
    ctx: &GameDataContext,
    resolver: &GameDataResolver<'_>,
) -> io::Result<(bool, Option<String>)> {
    if !file_path.exists() {
        eprintln!("Error: File '{}' does not exist", file_path.display());
        return Ok((false, None));
    }
    let Some(kind) = SaveFileKind::from_path(file_path) else {
        eprintln!(
            "Error: File '{}' is not a .d2s or .d2i file",
            file_path.display()
        );
        return Ok((false, None));
    };

    let Some((parsed, bytes)) = parse_file(file_path, kind, ctx, opts.debug)? else {
        return Ok((false, None));
    };

    if let Some(tab_num) = opts.tab {
        match &parsed {
            ParsedFile::Stash(stash) => {
                if tab_num == 0 || tab_num > stash.tab_count() {
                    let plural = if stash.tab_count() == 1 {
                        "tab"
                    } else {
                        "tabs"
                    };
                    eprintln!(
                        "Error: Tab {tab_num} out of range (stash '{}' has {} {plural})",
                        file_path.display(),
                        stash.tab_count()
                    );
                    return Ok((false, None));
                }
            }
            ParsedFile::Item(_) => {
                eprintln!(
                    "Error: --tab cannot be used with standalone item file '{}'",
                    file_path.display()
                );
                return Ok((false, None));
            }
            ParsedFile::Char(_) => {}
        }
    }

    if !run_bitstream_searches(&bytes, opts)? {
        return Ok((true, None));
    }
    let output = format_parsed(&parsed, opts.summary, resolver, opts.find, opts.tab);
    Ok((true, output))
}

fn process_files(
    files: &[PathBuf],
    opts: &InspectOptions<'_>,
    ctx: &GameDataContext,
    resolver: &GameDataResolver<'_>,
) -> Result<ExitCode> {
    let mut has_error = false;
    if opts.find.is_some() {
        let mut printed_count = 0usize;
        for path in files {
            let (ok, output) = evaluate_file(path, opts, ctx, resolver)?;
            if !ok {
                has_error = true;
                continue;
            }
            if let Some(text) = output {
                if files.len() > 1 {
                    if printed_count > 0 && !writeln_stdout(format_args!(""))? {
                        return Ok(ExitCode::SUCCESS);
                    }
                    if !writeln_stdout(format_args!("=== File: {} ===", path.display()))? {
                        return Ok(ExitCode::SUCCESS);
                    }
                }
                if !writeln_stdout(format_args!("{text}"))? {
                    return Ok(ExitCode::SUCCESS);
                }
                printed_count += 1;
            }
        }
        if printed_count == 0 && !has_error {
            let _ = writeln_stdout(format_args!("No matching items found"))?;
        }
        return Ok(if has_error {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        });
    }

    for (idx, path) in files.iter().enumerate() {
        if files.len() > 1 {
            if idx > 0 && !writeln_stdout(format_args!(""))? {
                return Ok(ExitCode::SUCCESS);
            }
            if !writeln_stdout(format_args!("=== File: {} ===", path.display()))? {
                return Ok(ExitCode::SUCCESS);
            }
        }
        let (ok, output) = evaluate_file(path, opts, ctx, resolver)?;
        if !ok {
            has_error = true;
        } else if let Some(text) = output
            && !writeln_stdout(format_args!("{text}"))?
        {
            return Ok(ExitCode::SUCCESS);
        }
    }

    Ok(if has_error {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

fn file_mtime_secs(path: &Path) -> u32 {
    fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| u32::try_from(d.as_secs()).ok())
        .unwrap_or(0)
}

fn cmd_list(args: &ListArgs) -> Result<ExitCode> {
    let files = resolve_and_save_targets(&args.common.file_path, args.common.no_config);
    if files.is_empty() {
        return Ok(ExitCode::FAILURE);
    }

    let char_files: Vec<PathBuf> = files
        .into_iter()
        .filter(|p| SaveFileKind::from_path(p) == Some(SaveFileKind::Char))
        .collect();
    if char_files.is_empty() {
        eprintln!("Error: No .d2s character files found");
        return Ok(ExitCode::FAILURE);
    }

    let ctx = load_context(args.common.data_dir.as_deref(), args.common.lang.as_deref())?;
    let base_resolver = ctx.resolver(SaveVersion::D2R_1X);

    let mut records = Vec::new();
    for path in &char_files {
        match load_d2s(path, &ctx.game_data) {
            Ok((char_data, _)) => {
                let raw_name = char_data.char_name();
                let trimmed = raw_name.trim();
                let name = if trimmed.is_empty() {
                    path.file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default()
                } else {
                    trimmed.to_owned()
                };
                let char_resolver = base_resolver.for_version(char_data.version.or_default_d2r());
                let class_name = char_resolver
                    .get_localized_class_name(char_data.char_class())
                    .to_owned();
                let level = char_data.char_level();
                let mode = if char_data.is_hardcore() {
                    "Hardcore".to_owned()
                } else {
                    "Softcore".to_owned()
                };

                let mut ts = char_data.last_save_time();
                if ts == 0 || ts == u32::MAX {
                    ts = file_mtime_secs(path);
                }
                records.push(CharListRow {
                    name,
                    class_name,
                    level,
                    mode,
                    last_played: format_timestamp(ts),
                    sort_ts: ts,
                });
            }
            Err(err) => {
                report_parse_error(path, &err, false);
            }
        }
    }

    if records.is_empty() {
        eprintln!("Error: No characters could be parsed");
        return Ok(ExitCode::FAILURE);
    }

    records.sort_by_cached_key(|r| (std::cmp::Reverse(r.sort_ts), r.name.to_lowercase()));

    let _ = writeln_stdout(format_args!("{}", format_char_list(&records)))?;
    Ok(ExitCode::SUCCESS)
}

fn cmd_stash(args: &StashArgs) -> Result<ExitCode> {
    if args.tab == Some(0) {
        anyhow::bail!("--tab must be >= 1");
    }
    let find = compile_find_pattern(args.find.as_deref())?;
    let files = resolve_and_save_targets(&args.common.file_path, args.common.no_config);
    if files.is_empty() {
        return Ok(ExitCode::FAILURE);
    }

    let stash_files: Vec<PathBuf> = files
        .into_iter()
        .filter(|p| SaveFileKind::from_path(p) == Some(SaveFileKind::Stash))
        .collect();
    if stash_files.is_empty() {
        eprintln!("Error: No .d2i stash files found");
        return Ok(ExitCode::FAILURE);
    }

    let ctx = load_context(args.common.data_dir.as_deref(), args.common.lang.as_deref())?;
    let resolver = ctx.resolver(SaveVersion::D2R_1X);
    let opts = InspectOptions {
        summary: args.summary,
        debug: args.debug,
        find: find.as_ref(),
        tab: args.tab,
        search: None,
        search_bytes: None,
    };
    process_files(&stash_files, &opts, &ctx, &resolver)
}

fn cmd_parse(args: &ParseArgs) -> Result<ExitCode> {
    let find = compile_find_pattern(args.find.as_deref())?;
    let files = resolve_and_save_targets(&args.common.file_path, args.common.no_config);
    if files.is_empty() {
        return Ok(ExitCode::FAILURE);
    }

    let ctx = load_context(args.common.data_dir.as_deref(), args.common.lang.as_deref())?;
    let resolver = ctx.resolver(SaveVersion::D2R_1X);
    let opts = InspectOptions {
        summary: args.summary,
        debug: args.debug,
        find: find.as_ref(),
        tab: None,
        search: args.search.as_deref(),
        search_bytes: args.search_bytes.as_deref(),
    };
    process_files(&files, &opts, &ctx, &resolver)
}

fn cmd_keybindings(args: &KeybindingsArgs) -> Result<ExitCode> {
    let files = resolve_and_save_targets(&args.common.file_path, args.common.no_config);
    if files.is_empty() {
        return Ok(ExitCode::FAILURE);
    }

    let char_files: Vec<PathBuf> = files
        .into_iter()
        .filter(|p| SaveFileKind::from_path(p) == Some(SaveFileKind::Char))
        .collect();
    if char_files.is_empty() {
        eprintln!("Error: No .d2s character files found");
        return Ok(ExitCode::FAILURE);
    }

    let ctx = load_context(args.common.data_dir.as_deref(), args.common.lang.as_deref())?;
    let base_resolver = ctx.resolver(SaveVersion::D2R_1X);

    let mut had_success = false;
    let mut first = true;
    for path in &char_files {
        match load_d2s(path, &ctx.game_data) {
            Ok((char_data, _)) => {
                let char_resolver = base_resolver.for_version(char_data.version.or_default_d2r());
                let key_path = resolve_key_file_path(path);
                let (key_file, key_source) =
                    key_path
                        .as_deref()
                        .map_or((None, None), |kp| match fs::read(kp) {
                            Ok(bytes) => match parse_key_file(&bytes) {
                                Ok(kf) => {
                                    let label = kp
                                        .file_name()
                                        .map(|s| s.to_string_lossy().into_owned())
                                        .unwrap_or_default();
                                    (Some(kf), Some(label))
                                }
                                Err(err) => {
                                    eprintln!(
                                        "Warning: failed to parse key file {}: {err}",
                                        kp.display()
                                    );
                                    (None, None)
                                }
                            },
                            Err(err) => {
                                eprintln!(
                                    "Warning: failed to read key file {}: {err}",
                                    kp.display()
                                );
                                (None, None)
                            }
                        });

                if !first && !writeln_stdout(format_args!(""))? {
                    return Ok(ExitCode::SUCCESS);
                }
                first = false;
                let text = format_keybindings(
                    &char_data,
                    &char_resolver,
                    key_file.as_ref(),
                    key_source.as_deref(),
                    args.summary,
                );
                if !writeln_stdout(format_args!("{text}"))? {
                    return Ok(ExitCode::SUCCESS);
                }
                had_success = true;
            }
            Err(err) => {
                report_parse_error(path, &err, false);
            }
        }
    }

    if !had_success {
        return Ok(ExitCode::FAILURE);
    }
    Ok(ExitCode::SUCCESS)
}

fn run() -> Result<ExitCode> {
    let cli = Cli::parse();
    match cli.command {
        Some(Command::List(args)) => cmd_list(&args),
        Some(Command::Stash(args)) => cmd_stash(&args),
        Some(Command::Keybindings(args)) => cmd_keybindings(&args),
        Some(Command::Optimize(cmd)) => optimize::run_optimize(*cmd),
        None => cmd_parse(&cli.parse),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(err) => {
            eprintln!("Error: {err:#}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_hex_rejects_signs_and_odd_lengths() {
        assert_eq!(decode_hex("4a4d"), Some(vec![0x4A, 0x4D]));
        assert_eq!(decode_hex("  FF00  "), Some(vec![0xFF, 0x00]));
        assert_eq!(decode_hex("+a"), None);
        assert_eq!(decode_hex("4a+d"), None);
        assert_eq!(decode_hex("abc"), None);
        assert_eq!(decode_hex(""), None);
    }

    #[test]
    fn resolve_use_color_follows_precedence() {
        // Explicit --no-color always wins.
        assert!(!resolve_use_color_with(
            true,
            Some(ColorArg::Always),
            false,
            ColorPreference::Always,
            true
        ));
        // --color=always overrides NO_COLOR, config, and non-TTY.
        assert!(resolve_use_color_with(
            false,
            Some(ColorArg::Always),
            true,
            ColorPreference::Never,
            false
        ));
        // --color=never overrides config and TTY.
        assert!(!resolve_use_color_with(
            false,
            Some(ColorArg::Never),
            false,
            ColorPreference::Always,
            true
        ));
        // Explicit --color=auto overrides NO_COLOR and config, following TTY.
        assert!(resolve_use_color_with(
            false,
            Some(ColorArg::Auto),
            true,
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
        // NO_COLOR overrides config and TTY when no CLI flag is passed.
        assert!(!resolve_use_color_with(
            false,
            None,
            true,
            ColorPreference::Always,
            true
        ));
        // config.toml overrides TTY when no CLI flag or NO_COLOR is set.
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
        // Default Auto falls back to TTY.
        assert!(resolve_use_color_with(
            false,
            None,
            false,
            ColorPreference::Auto,
            true
        ));
        assert!(!resolve_use_color_with(
            false,
            None,
            false,
            ColorPreference::Auto,
            false
        ));
    }
}
