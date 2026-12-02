//! Native CLI binary for Diablo II: Resurrected save and shared stash inspection.

mod common;
mod config;
mod optimize;

use std::env;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::io::{self, Write as _};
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

use crate::common::{SaveFileKind, report_parse_error, resolve_and_save_targets};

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

    /// Find items matching pattern in name or type
    #[arg(short = 'f', long, value_name = "PATTERN")]
    find: Option<String>,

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

    /// Find items matching pattern in name or type
    #[arg(short = 'f', long, value_name = "PATTERN")]
    find: Option<String>,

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

pub(crate) enum CliDataSource {
    Fs(d2savior_core::loader::FsDataSource),
    #[cfg(feature = "embed-data")]
    Embedded(d2savior_core::loader::EmbeddedDataSource),
}

impl d2savior_core::loader::DataSource for CliDataSource {
    fn read_file(
        &self,
        rel_path: &str,
    ) -> std::result::Result<std::borrow::Cow<'_, str>, d2savior_core::loader::DataError> {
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
        return Ok(CliDataSource::Fs(d2savior_core::loader::FsDataSource::new(
            dir,
        )));
    }
    if let Some(dir) = discover_data_dir() {
        return Ok(CliDataSource::Fs(d2savior_core::loader::FsDataSource::new(
            dir,
        )));
    }
    #[cfg(feature = "embed-data")]
    {
        Ok(CliDataSource::Embedded(
            d2savior_core::loader::EmbeddedDataSource,
        ))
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
            let ver = item.version.or_default_d2r();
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

    if !run_bitstream_searches(&bytes, opts)? {
        return Ok((true, None));
    }
    let output = format_parsed(&parsed, opts.summary, resolver, opts.find);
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

fn cmd_list(argv: &[OsString]) -> Result<ExitCode> {
    let args = ListArgs::parse_from(
        std::iter::once(OsStr::new("d2savior-rs list")).chain(argv.iter().map(OsString::as_os_str)),
    );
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

fn cmd_stash(argv: &[OsString]) -> Result<ExitCode> {
    let args = StashArgs::parse_from(
        std::iter::once(OsStr::new("d2savior-rs stash"))
            .chain(argv.iter().map(OsString::as_os_str)),
    );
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
        find: args.find.as_deref(),
        search: None,
        search_bytes: None,
    };
    process_files(&stash_files, &opts, &ctx, &resolver)
}

fn cmd_parse(argv: &[OsString]) -> Result<ExitCode> {
    let args = ParseArgs::parse_from(
        std::iter::once(OsStr::new("d2savior-rs")).chain(argv.iter().map(OsString::as_os_str)),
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
        find: args.find.as_deref(),
        search: args.search.as_deref(),
        search_bytes: args.search_bytes.as_deref(),
    };
    process_files(&files, &opts, &ctx, &resolver)
}

fn run() -> Result<ExitCode> {
    let argv: Vec<OsString> = env::args_os().skip(1).collect();
    match argv.first().and_then(|s| s.to_str()) {
        Some("list") => cmd_list(&argv[1..]),
        Some("stash") => cmd_stash(&argv[1..]),
        Some("optimize") => optimize::cmd_optimize(&argv[1..]),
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
}
