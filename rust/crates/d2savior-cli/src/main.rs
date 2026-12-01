//! Native CLI binary for Diablo II: Resurrected save and shared stash inspection.

mod common;
mod config;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::UNIX_EPOCH;

use anyhow::{Context, Result};
use clap::{Args, Parser};
use d2savior_core::bitstream_debug::{search_bits, search_bytes};
use d2savior_core::char_formatter::{
    CharListRow, format_char_find, format_char_info, format_char_list, format_char_summary,
    format_timestamp,
};
use d2savior_core::d2s_struct::D2SStruct;
use d2savior_core::ibitstream::IBitStream;
use d2savior_core::io::{D2iContent, load_d2i, load_d2s};
use d2savior_core::item::D2Item;
use d2savior_core::item_formatter::{format_item_find, format_item_info, format_item_summary};
use d2savior_core::resolver::{GameDataContext, GameDataResolver};
use d2savior_core::stash::SharedStash;
use d2savior_core::stash_formatter::{format_stash_find, format_stash_info, format_stash_summary};
use d2savior_core::versions::SaveVersion;

use crate::common::{report_parse_error, resolve_and_save_targets};

#[derive(Debug, Args)]
struct CommonArgs {
    /// Path to the .d2s save file(s), directory, or .d2i stash/item file(s)
    file_path: Vec<String>,

    /// Do not read from or write to the configuration file
    #[arg(long)]
    no_config: bool,

    /// Set language (e.g. enUS, zhCN, zhTW)
    #[arg(long, value_name = "LANG_KEY")]
    lang: Option<String>,

    /// Find items matching pattern in name or type
    #[arg(short = 'f', long, value_name = "PATTERN")]
    find: Option<String>,

    /// Path to Diablo II game data directory (overrides default discovery / embedded data)
    #[arg(long, value_name = "DIR")]
    data_dir: Option<PathBuf>,
}

#[derive(Debug, Parser)]
#[command(
    name = "d2savior-rs list",
    about = "List Diablo II characters in save directory"
)]
struct ListArgs {
    #[command(flatten)]
    common: CommonArgs,
}

#[derive(Debug, Parser)]
#[command(
    name = "d2savior-rs stash",
    about = "Display Diablo II shared stash in save directory"
)]
struct StashArgs {
    #[command(flatten)]
    common: CommonArgs,

    /// Show compact summary instead of full dump
    #[arg(long)]
    summary: bool,

    /// Show debug info
    #[arg(short = 'd', long)]
    debug: bool,
}

#[derive(Debug, Parser)]
#[command(
    name = "d2savior-rs",
    about = "Diablo II Save and Shared Stash File Parser"
)]
struct ParseArgs {
    #[command(flatten)]
    common: CommonArgs,

    /// Show compact summary instead of full dump
    #[arg(long)]
    summary: bool,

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
    find: Option<&'a str>,
    search: Option<&'a str>,
    search_bytes: Option<&'a str>,
}

enum ParsedFile {
    Char(Box<D2SStruct>),
    Stash(SharedStash),
    Item(Box<D2Item>),
}

fn discover_data_dir() -> Option<PathBuf> {
    if let Ok(env_dir) = env::var("D2SAVIOR_DATA_DIR") {
        let p = PathBuf::from(env_dir);
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Ok(cwd) = env::current_dir() {
        let candidate = cwd.join("d2savior/data");
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    if let Ok(exe) = env::current_exe() {
        for ancestor in exe.ancestors().skip(1) {
            let candidate = ancestor.join("d2savior/data");
            if candidate.is_dir() {
                return Some(candidate);
            }
        }
    }
    None
}

fn load_context(data_dir: Option<&Path>, lang: Option<&str>) -> Result<GameDataContext> {
    let lang_key = lang.unwrap_or("enUS");
    if let Some(dir) = data_dir {
        return GameDataContext::load_from_dir(dir, lang_key)
            .with_context(|| format!("failed to load game data from '{}'", dir.display()));
    }
    if let Some(dir) = discover_data_dir() {
        return GameDataContext::load_from_dir(&dir, lang_key)
            .with_context(|| format!("failed to load game data from '{}'", dir.display()));
    }
    #[cfg(feature = "embed-data")]
    {
        GameDataContext::load_embedded(lang_key).context("failed to load embedded game data")
    }
    #[cfg(not(feature = "embed-data"))]
    {
        anyhow::bail!(
            "Could not locate game data directory. Pass --data-dir <PATH> or set D2SAVIOR_DATA_DIR."
        );
    }
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    let trimmed = hex.trim();
    let (chunks, rem) = trimmed.as_bytes().as_chunks::<2>();
    if chunks.is_empty() || !rem.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(chunks.len());
    for chunk in chunks {
        let s = std::str::from_utf8(chunk).ok()?;
        let byte = u8::from_str_radix(s, 16).ok()?;
        out.push(byte);
    }
    Some(out)
}

fn run_bitstream_searches(bytes: &[u8], opts: &InspectOptions<'_>) {
    let bs = IBitStream::new(bytes);
    if let Some(pattern) = opts.search {
        let matches = search_bits(&bs, pattern, 16);
        println!(
            "\n=== Bit Search: {pattern} ({} matches) ===",
            matches.len()
        );
        for m in matches {
            println!(
                "  Offset {} (byte {}, bit {}): {}",
                m.offset, m.byte, m.bit, m.context
            );
        }
    }
    if let Some(hex) = opts.search_bytes {
        match decode_hex(hex) {
            Some(pat) => {
                let matches = search_bytes(&bs, &pat, 4);
                println!("\n=== Byte Search: {hex} ({} matches) ===", matches.len());
                for m in matches {
                    println!("  Offset 0x{:X} ({}): {}", m.offset, m.offset, m.context);
                }
            }
            None => {
                eprintln!("Error: Invalid hex byte pattern '{hex}'");
            }
        }
    }
}

fn has_extension_ci(path: &Path, ext: &str) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

fn parse_file(
    file_path: &Path,
    ctx: &GameDataContext,
    debug: bool,
) -> Option<(ParsedFile, Vec<u8>)> {
    if has_extension_ci(file_path, "d2i") {
        match load_d2i(file_path, &ctx.game_data) {
            Ok((D2iContent::Stash(stash), bytes)) => {
                if debug && bytes.starts_with(&[0x55, 0xAA, 0x55, 0xAA]) {
                    let total_bits = bytes.len() * 8;
                    println!("\n=== BitStream Final State ===");
                    println!("Total bits: {total_bits}");
                    println!("Final offset: {total_bits}");
                    println!("Remaining: 0");
                }
                Some((ParsedFile::Stash(stash), bytes))
            }
            Ok((D2iContent::Item(item), bytes)) => Some((ParsedFile::Item(item), bytes)),
            Err(err) => {
                report_parse_error(file_path, &err, debug);
                None
            }
        }
    } else if has_extension_ci(file_path, "d2s") {
        match load_d2s(file_path, &ctx.game_data) {
            Ok((char_data, bytes)) => {
                if debug {
                    let total_bits = bytes.len() * 8;
                    println!("\n=== BitStream Final State ===");
                    println!("Total bits: {total_bits}");
                    println!("Final offset: {total_bits}");
                    println!("Remaining: 0");
                }
                Some((ParsedFile::Char(Box::new(char_data)), bytes))
            }
            Err(err) => {
                report_parse_error(file_path, &err, debug);
                None
            }
        }
    } else {
        None
    }
}

fn format_parsed(
    parsed: &ParsedFile,
    summary: bool,
    resolver: &GameDataResolver<'_>,
    find_pattern: Option<&str>,
) -> Option<String> {
    if let Some(pattern) = find_pattern {
        return match parsed {
            ParsedFile::Char(char_data) => format_char_find(char_data, pattern, resolver, summary),
            ParsedFile::Stash(stash) => format_stash_find(stash, pattern, resolver, summary),
            ParsedFile::Item(item) => format_item_find(item, pattern, resolver, summary),
        };
    }

    Some(match (parsed, summary) {
        (ParsedFile::Char(char_data), false) => format_char_info(char_data, resolver),
        (ParsedFile::Char(char_data), true) => format_char_summary(char_data, resolver),
        (ParsedFile::Stash(stash), false) => format_stash_info(stash, resolver),
        (ParsedFile::Stash(stash), true) => format_stash_summary(stash, resolver),
        (ParsedFile::Item(item), false) => {
            format!(
                "=== Item Info ===\n{}",
                format_item_info(item, resolver, "  ", None, None)
            )
        }
        (ParsedFile::Item(item), true) => {
            let ver = if item.version.is_valid() {
                item.version
            } else {
                SaveVersion::D2R_1X
            };
            format!(
                "=== Item Summary ===\n- {}",
                format_item_summary(item, resolver, ver, true, None)
            )
        }
    })
}

fn evaluate_file(
    file_path: &Path,
    opts: &InspectOptions<'_>,
    ctx: &GameDataContext,
    resolver: &GameDataResolver<'_>,
) -> (bool, Option<String>) {
    if !file_path.exists() {
        eprintln!("Error: File '{}' does not exist", file_path.display());
        return (false, None);
    }
    if !(has_extension_ci(file_path, "d2s") || has_extension_ci(file_path, "d2i")) {
        eprintln!(
            "Error: File '{}' is not a .d2s or .d2i file",
            file_path.display()
        );
        return (false, None);
    }

    let Some((parsed, bytes)) = parse_file(file_path, ctx, opts.debug) else {
        return (false, None);
    };

    run_bitstream_searches(&bytes, opts);
    let output = format_parsed(&parsed, opts.summary, resolver, opts.find);
    (true, output)
}

fn process_files(
    files: &[PathBuf],
    opts: &InspectOptions<'_>,
    ctx: &GameDataContext,
    resolver: &GameDataResolver<'_>,
) -> ExitCode {
    let mut has_error = false;
    if opts.find.is_some() {
        let mut printed_count = 0usize;
        for path in files {
            let (ok, output) = evaluate_file(path, opts, ctx, resolver);
            if !ok {
                has_error = true;
                continue;
            }
            if let Some(text) = output {
                if files.len() > 1 {
                    if printed_count > 0 {
                        println!();
                    }
                    println!("=== File: {} ===", path.display());
                }
                println!("{text}");
                printed_count += 1;
            }
        }
        if printed_count == 0 && !has_error {
            println!("No matching items found");
        }
        return if has_error {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        };
    }

    for (idx, path) in files.iter().enumerate() {
        if files.len() > 1 {
            if idx > 0 {
                println!();
            }
            println!("=== File: {} ===", path.display());
        }
        let (ok, output) = evaluate_file(path, opts, ctx, resolver);
        if !ok {
            has_error = true;
        } else if let Some(text) = output {
            println!("{text}");
        }
    }

    if has_error {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn file_mtime_secs(path: &Path) -> u32 {
    fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| u32::try_from(d.as_secs()).ok())
        .unwrap_or(0)
}

fn cmd_list(argv: &[String]) -> Result<ExitCode> {
    let args = ListArgs::parse_from(
        std::iter::once("d2savior-rs list".to_owned()).chain(argv.iter().cloned()),
    );
    let files = resolve_and_save_targets(&args.common.file_path, args.common.no_config);
    if files.is_empty() {
        return Ok(ExitCode::FAILURE);
    }

    let char_files: Vec<PathBuf> = files
        .into_iter()
        .filter(|p| has_extension_ci(p, "d2s"))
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
                let char_resolver = base_resolver.for_version(char_data.version);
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
                    file_path: path.display().to_string(),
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

    records.sort_by(|a, b| {
        b.sort_ts
            .cmp(&a.sort_ts)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    println!("{}", format_char_list(&records));
    Ok(ExitCode::SUCCESS)
}

fn cmd_stash(argv: &[String]) -> Result<ExitCode> {
    let args = StashArgs::parse_from(
        std::iter::once("d2savior-rs stash".to_owned()).chain(argv.iter().cloned()),
    );
    let files = resolve_and_save_targets(&args.common.file_path, args.common.no_config);
    if files.is_empty() {
        return Ok(ExitCode::FAILURE);
    }

    let stash_files: Vec<PathBuf> = files
        .into_iter()
        .filter(|p| has_extension_ci(p, "d2i"))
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
        find: args.common.find.as_deref(),
        search: None,
        search_bytes: None,
    };
    Ok(process_files(&stash_files, &opts, &ctx, &resolver))
}

fn cmd_parse(argv: &[String]) -> Result<ExitCode> {
    let args = ParseArgs::parse_from(
        std::iter::once("d2savior-rs".to_owned()).chain(argv.iter().cloned()),
    );
    let files = resolve_and_save_targets(&args.common.file_path, args.common.no_config);
    if files.is_empty() {
        return Ok(ExitCode::FAILURE);
    }

    let ctx = load_context(args.common.data_dir.as_deref(), args.common.lang.as_deref())?;
    let resolver = ctx.resolver(SaveVersion::D2R_1X);
    let opts = InspectOptions {
        summary: args.summary,
        debug: args.debug,
        find: args.common.find.as_deref(),
        search: args.search.as_deref(),
        search_bytes: args.search_bytes.as_deref(),
    };
    Ok(process_files(&files, &opts, &ctx, &resolver))
}

fn run() -> Result<ExitCode> {
    let argv: Vec<String> = env::args().skip(1).collect();
    match argv.first().map(String::as_str) {
        Some("list") => cmd_list(&argv[1..]),
        Some("stash") => cmd_stash(&argv[1..]),
        _ => cmd_parse(&argv),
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
