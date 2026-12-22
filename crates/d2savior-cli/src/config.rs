//! User configuration file (`config.toml`) loading and comment-preserving updates.

use std::borrow::Cow;
use std::fs;
use std::path::{Path, PathBuf};

use directories::{BaseDirs, UserDirs};
use toml_edit::{DocumentMut, value};

/// User preference for ANSI color output loaded from `config.toml`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ColorPreference {
    #[default]
    Auto,
    Always,
    Never,
}

/// Load `color` preference (`"auto"`, `"always"`, `"never"`, or bool) from `config.toml`.
#[must_use]
pub fn load_color_preference(config_path: Option<&Path>) -> ColorPreference {
    let path: Cow<'_, Path> =
        config_path.map_or_else(|| Cow::Owned(get_config_path()), Cow::Borrowed);
    if !path.is_file() {
        return ColorPreference::Auto;
    }

    let Ok(content) = fs::read_to_string(path.as_ref()) else {
        return ColorPreference::Auto;
    };
    let Ok(doc) = content.parse::<DocumentMut>() else {
        return ColorPreference::Auto;
    };
    let Some(item) = doc.get("color") else {
        return ColorPreference::Auto;
    };
    if let Some(b) = item.as_bool() {
        return if b {
            ColorPreference::Always
        } else {
            ColorPreference::Never
        };
    }
    match item
        .as_str()
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("always" | "true") => ColorPreference::Always,
        Some("never" | "false" | "none") => ColorPreference::Never,
        Some("auto") => ColorPreference::Auto,
        _ => {
            eprintln!(
                "Warning: Invalid 'color' setting in {}; expected \"auto\", \"always\", \"never\", or bool. Using \"auto\".",
                path.display()
            );
            ColorPreference::Auto
        }
    }
}

/// Return the platform-specific path to `config.toml`.
#[must_use]
pub fn get_config_path() -> PathBuf {
    BaseDirs::new().map_or_else(
        || PathBuf::from("config.toml"),
        |dirs| dirs.config_dir().join("d2savior").join("config.toml"),
    )
}

/// Return the platform-specific directory for user preset TOML files.
#[must_use]
pub fn get_presets_dir() -> PathBuf {
    get_config_path()
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("presets")
}

/// Return the platform-specific path to the optional user `craft.toml` threshold overrides.
#[must_use]
pub fn get_craft_config_path() -> PathBuf {
    get_config_path()
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("craft.toml")
}

fn expand_tilde(raw: &str) -> PathBuf {
    if raw == "~" {
        if let Some(user_dirs) = UserDirs::new() {
            return user_dirs.home_dir().to_path_buf();
        }
    } else if let Some(rest) = raw.strip_prefix("~/")
        && let Some(user_dirs) = UserDirs::new()
    {
        return user_dirs.home_dir().join(rest);
    }
    PathBuf::from(raw)
}

/// Load `save_dir` from `config.toml` if present and valid.
#[must_use]
pub fn load_save_dir(config_path: Option<&Path>) -> Option<PathBuf> {
    let path: Cow<'_, Path> =
        config_path.map_or_else(|| Cow::Owned(get_config_path()), Cow::Borrowed);
    if !path.is_file() {
        return None;
    }

    let content = fs::read_to_string(path.as_ref()).ok()?;
    let doc = content.parse::<DocumentMut>().ok()?;
    let val = doc.get("save_dir")?.as_str()?.trim();
    if val.is_empty() {
        return None;
    }
    Some(expand_tilde(val))
}

/// Update or set `save_dir` in `config.toml`, preserving other keys and comments.
///
/// If `if_empty` is `true`, `save_dir` is only written when not already set in config.
/// Returns `true` if written, `false` otherwise.
pub fn update_save_dir(save_dir: &Path, config_path: Option<&Path>, if_empty: bool) -> bool {
    let Some(save_dir_str) = save_dir.to_str() else {
        eprintln!(
            "Warning: Save directory '{}' is not valid UTF-8. Skipping save_dir update.",
            save_dir.display()
        );
        return false;
    };

    let path: Cow<'_, Path> =
        config_path.map_or_else(|| Cow::Owned(get_config_path()), Cow::Borrowed);

    let mut doc = if path.is_file() {
        let content = match fs::read_to_string(path.as_ref()) {
            Ok(c) => c,
            Err(err) => {
                eprintln!(
                    "Warning: Configuration file {} could not be read: {err}. Skipping save_dir update.",
                    path.display()
                );
                return false;
            }
        };
        let parsed = match content.parse::<DocumentMut>() {
            Ok(d) => d,
            Err(err) => {
                eprintln!(
                    "Warning: Configuration file {} could not be parsed: {err}. Skipping save_dir update.",
                    path.display()
                );
                return false;
            }
        };
        if let Some(existing) = parsed.get("save_dir").and_then(|v| v.as_str()) {
            if if_empty && !existing.trim().is_empty() {
                return false;
            }
            if existing == save_dir_str {
                return false;
            }
        }
        parsed
    } else {
        DocumentMut::new()
    };

    doc["save_dir"] = value(save_dir_str);

    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty())
        && let Err(err) = fs::create_dir_all(parent)
    {
        eprintln!(
            "Warning: Could not write configuration to {}: {err}",
            path.display()
        );
        return false;
    }
    match fs::write(path.as_ref(), doc.to_string()) {
        Ok(()) => {
            eprintln!("Saved save_dir = '{save_dir_str}' in {}", path.display());
            true
        }
        Err(err) => {
            eprintln!(
                "Warning: Could not write configuration to {}: {err}",
                path.display()
            );
            false
        }
    }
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
                "d2savior_cfg_test_{}_{}_{}",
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
    fn config_and_presets_paths_have_expected_names() {
        let cfg = get_config_path();
        assert_eq!(
            cfg.file_name().and_then(|n| n.to_str()),
            Some("config.toml")
        );
        assert_eq!(get_presets_dir(), cfg.parent().unwrap().join("presets"));
    }

    #[test]
    fn load_save_dir_handles_missing_corrupt_and_valid_files() {
        let tmp = TempDir::new("load");
        let cfg = tmp.path().join("config.toml");

        assert_eq!(load_save_dir(Some(&cfg)), None);

        fs::write(&cfg, "invalid toml [[[]").unwrap();
        assert_eq!(load_save_dir(Some(&cfg)), None);

        fs::write(&cfg, "lang = \"enUS\"\n").unwrap();
        assert_eq!(load_save_dir(Some(&cfg)), None);

        fs::write(&cfg, "save_dir = \"/tmp/my_saves\"\n").unwrap();
        assert_eq!(
            load_save_dir(Some(&cfg)),
            Some(PathBuf::from("/tmp/my_saves"))
        );
    }

    #[test]
    fn update_save_dir_creates_preserves_comments_and_respects_if_empty() {
        let tmp = TempDir::new("update");
        let cfg = tmp.path().join("subdir").join("config.toml");
        let target = tmp.path().join("game_saves");

        assert!(update_save_dir(&target, Some(&cfg), false));
        assert!(cfg.is_file());
        assert_eq!(load_save_dir(Some(&cfg)), Some(target.clone()));

        // No-op when unchanged.
        assert!(!update_save_dir(&target, Some(&cfg), false));

        // Preserves comments and other keys.
        let cfg2 = tmp.path().join("comments.toml");
        fs::write(
            &cfg2,
            "# User configuration\nlang = \"zhCN\"\n[custom]\nkey = \"value\"\n",
        )
        .unwrap();
        assert!(update_save_dir(
            Path::new("/path/to/saves"),
            Some(&cfg2),
            false
        ));
        let text = fs::read_to_string(&cfg2).unwrap();
        assert!(text.contains("# User configuration"));
        assert!(text.contains("lang = \"zhCN\""));
        assert!(text.contains("save_dir = \"/path/to/saves\""));
        assert_eq!(
            load_save_dir(Some(&cfg2)),
            Some(PathBuf::from("/path/to/saves"))
        );

        // Corrupt config is never overwritten.
        let cfg3 = tmp.path().join("corrupt.toml");
        let corrupt = "corrupt [[[]]] content";
        fs::write(&cfg3, corrupt).unwrap();
        assert!(!update_save_dir(Path::new("/new/path"), Some(&cfg3), false));
        assert_eq!(fs::read_to_string(&cfg3).unwrap(), corrupt);

        // if_empty writes only when unset.
        let cfg4 = tmp.path().join("if_empty.toml");
        assert!(update_save_dir(Path::new("/first/path"), Some(&cfg4), true));
        assert!(!update_save_dir(
            Path::new("/second/path"),
            Some(&cfg4),
            true
        ));
        assert_eq!(
            load_save_dir(Some(&cfg4)),
            Some(PathBuf::from("/first/path"))
        );
    }

    #[test]
    fn load_color_preference_handles_strings_bools_and_defaults() {
        let tmp = TempDir::new("color");
        let cfg = tmp.path().join("config.toml");

        assert_eq!(load_color_preference(Some(&cfg)), ColorPreference::Auto);

        fs::write(&cfg, "color = \"always\"\n").unwrap();
        assert_eq!(load_color_preference(Some(&cfg)), ColorPreference::Always);

        fs::write(&cfg, "color = \"never\"\n").unwrap();
        assert_eq!(load_color_preference(Some(&cfg)), ColorPreference::Never);

        fs::write(&cfg, "color = \"auto\"\n").unwrap();
        assert_eq!(load_color_preference(Some(&cfg)), ColorPreference::Auto);

        fs::write(&cfg, "color = false\n").unwrap();
        assert_eq!(load_color_preference(Some(&cfg)), ColorPreference::Never);

        fs::write(&cfg, "color = true\n").unwrap();
        assert_eq!(load_color_preference(Some(&cfg)), ColorPreference::Always);

        fs::write(&cfg, "color = \"bogus\"\n").unwrap();
        assert_eq!(load_color_preference(Some(&cfg)), ColorPreference::Auto);

        fs::write(&cfg, "color = \"  ALWAYS  \"\n").unwrap();
        assert_eq!(load_color_preference(Some(&cfg)), ColorPreference::Always);

        fs::write(&cfg, "color = \"None\"\n").unwrap();
        assert_eq!(load_color_preference(Some(&cfg)), ColorPreference::Never);

        fs::write(&cfg, "color = 1\n").unwrap();
        assert_eq!(load_color_preference(Some(&cfg)), ColorPreference::Auto);

        fs::write(&cfg, "color = []\n").unwrap();
        assert_eq!(load_color_preference(Some(&cfg)), ColorPreference::Auto);

        fs::write(&cfg, "invalid toml [[[]").unwrap();
        assert_eq!(load_color_preference(Some(&cfg)), ColorPreference::Auto);
    }
}
