//! Shared CLI target resolution, save-file classification, and parse error reporting.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use d2savior_core::io::LoadError;

use crate::config::{load_save_dir, update_save_dir};

/// Recognized Diablo II save file kind based on filename extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SaveFileKind {
    /// Character save file (`.d2s`).
    Char,
    /// Shared stash or standalone item file (`.d2i`).
    Stash,
}

impl SaveFileKind {
    /// Classify `path` by its ASCII case-insensitive extension (`.d2s` or `.d2i`).
    #[must_use]
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?;
        if ext.eq_ignore_ascii_case("d2s") {
            Some(Self::Char)
        } else if ext.eq_ignore_ascii_case("d2i") {
            Some(Self::Stash)
        } else {
            None
        }
    }
}

/// Print a standardized parse error to stderr, matching Python's `cli_common.report_parse_error`.
pub fn report_parse_error(file_path: &Path, err: &LoadError, debug: bool) {
    match err {
        LoadError::EmptyStash { .. } => {
            eprintln!("Error: {err}");
        }
        _ => {
            eprintln!("Error parsing '{}': {err}", file_path.display());
        }
    }
    if debug {
        eprintln!("Debug details: {err:?}");
    }
}

/// Return sorted list of save files in `dir_path`: character files (`.d2s`) first, then stash files (`.d2i`).
#[must_use]
pub fn find_saves_in_dir(dir_path: &Path) -> Vec<PathBuf> {
    if !dir_path.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(dir_path) else {
        return Vec::new();
    };
    let mut saves: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && SaveFileKind::from_path(path).is_some())
        .collect();
    saves.sort_by_cached_key(|p| {
        let rank = match SaveFileKind::from_path(p) {
            Some(SaveFileKind::Char) => 0u8,
            _ => 1u8,
        };
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        (rank, name)
    });
    saves
}

fn resolve_default_dir_files(configured_dir: Option<&Path>, no_config: bool) -> Vec<PathBuf> {
    if no_config {
        eprintln!("Error: No save path provided and --no-config was specified");
        return Vec::new();
    }
    let Some(dir) = configured_dir.filter(|d| d.is_dir()) else {
        eprintln!(
            "Error: No save path provided and no save directory configured. Provide a path to a save file or directory."
        );
        return Vec::new();
    };
    let files = find_saves_in_dir(dir);
    if files.is_empty() {
        eprintln!("Error: No .d2s or .d2i files found in '{}'", dir.display());
    }
    files
}

fn lookup_in_configured_dir(configured_dir: Option<&Path>, raw_path: &OsStr) -> Option<PathBuf> {
    let dir = configured_dir.filter(|d| d.is_dir())?;
    let raw_str = raw_path.to_str()?;
    for candidate in [
        raw_str.to_owned(),
        format!("{raw_str}.d2s"),
        format!("{raw_str}.d2i"),
    ] {
        let cand_path = dir.join(&candidate);
        if cand_path.is_file() {
            return Some(cand_path);
        }
    }
    let lower = raw_str.to_lowercase();
    let lower_d2s = format!("{lower}.d2s");
    let lower_d2i = format!("{lower}.d2i");

    let Ok(entries) = fs::read_dir(dir) else {
        return None;
    };
    let mut items: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    items.sort();
    for item in items {
        if !item.is_file() {
            continue;
        }
        let Some(name) = item.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let name_lower = name.to_lowercase();
        if name_lower == lower || name_lower == lower_d2s || name_lower == lower_d2i {
            return Some(item);
        }
    }
    None
}

fn resolve_abs(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Resolve file paths and determine if a directory should be saved to config (when unset).
///
/// Returns `(files_to_process, dir_to_save)`.
#[must_use]
pub fn resolve_target_files(
    input_paths: &[PathBuf],
    no_config: bool,
    config_path: Option<&Path>,
) -> (Vec<PathBuf>, Option<PathBuf>) {
    let configured_dir = if no_config {
        None
    } else {
        load_save_dir(config_path)
    };

    if input_paths.is_empty() {
        return (
            resolve_default_dir_files(configured_dir.as_deref(), no_config),
            None,
        );
    }

    let mut resolved_files = Vec::new();
    let mut dir_to_save: Option<PathBuf> = None;
    let should_remember = configured_dir.is_none() && !no_config;

    for p in input_paths {
        if p.is_dir() {
            let dir_files = find_saves_in_dir(p);
            if dir_files.is_empty() {
                eprintln!("Error: No .d2s or .d2i files found in '{}'", p.display());
            } else {
                resolved_files.extend(dir_files);
                if should_remember && dir_to_save.is_none() {
                    dir_to_save = Some(resolve_abs(p));
                }
            }
        } else if p.is_file() {
            resolved_files.push(p.clone());
            if should_remember
                && dir_to_save.is_none()
                && let Some(parent) = resolve_abs(p).parent()
            {
                dir_to_save = Some(parent.to_path_buf());
            }
        } else {
            let matched = lookup_in_configured_dir(configured_dir.as_deref(), p.as_os_str());
            resolved_files.push(matched.unwrap_or_else(|| p.clone()));
        }
    }

    (resolved_files, dir_to_save)
}

/// Resolve input targets and persist the inferred save directory if not yet configured.
#[must_use]
pub fn resolve_and_save_targets(input_paths: &[PathBuf], no_config: bool) -> Vec<PathBuf> {
    let (files, dir_to_save) = resolve_target_files(input_paths, no_config, None);
    if !no_config && let Some(dir) = dir_to_save {
        update_save_dir(&dir, None, true);
    }
    files
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "d2savior_common_test_{}_{}_{}",
                std::process::id(),
                label,
                n
            ));
            fs::create_dir_all(&dir).expect("temp dir should be created");
            Self { path: dir }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn find_saves_sorts_d2s_before_d2i_case_insensitively() {
        let tmp = TempDir::new("sort");
        fs::write(tmp.path().join("z_stash.d2i"), b"").unwrap();
        fs::write(tmp.path().join("a_stash.d2i"), b"").unwrap();
        fs::write(tmp.path().join("Sorc.d2s"), b"").unwrap();
        fs::write(tmp.path().join("ama.d2s"), b"").unwrap();
        fs::write(tmp.path().join("notes.txt"), b"").unwrap();

        let found = find_saves_in_dir(tmp.path());
        let names: Vec<String> = found
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            vec!["ama.d2s", "Sorc.d2s", "a_stash.d2i", "z_stash.d2i"]
        );
    }

    #[test]
    fn resolve_target_files_matches_by_stem_case_insensitively_in_config_dir() {
        let tmp = TempDir::new("lookup");
        let save_dir = tmp.path().join("saves");
        fs::create_dir_all(&save_dir).unwrap();
        let sorc = save_dir.join("Sorc.d2s");
        fs::write(&sorc, b"").unwrap();

        let cfg = tmp.path().join("config.toml");
        update_save_dir(&save_dir, Some(&cfg), false);

        let (files, dir_to_save) =
            resolve_target_files(&[PathBuf::from("sorc")], false, Some(&cfg));
        assert_eq!(files, vec![sorc]);
        assert_eq!(dir_to_save, None);
    }
}
