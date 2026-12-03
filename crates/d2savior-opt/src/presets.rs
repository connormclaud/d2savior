//! Built-in and user TOML build presets with inheritance (`extends`) and CLI merging (`+` / `,`).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use d2savior_core::enums::CharClass;
use engine::BuildConstraints;
use thiserror::Error;
use toml_edit::{DocumentMut, Item, Table, Value};

use crate::common::SUPPORTED_OPTIMIZER_CLASSES;

/// Supported optimizer search mode names.
pub const VALID_MODES: [&str; 6] = [
    "power",
    "mf",
    "max-res",
    "speed",
    "leveling",
    "leveling-res",
];
/// Supported class names in presets.
pub const VALID_CLASSES: [&str; 2] = ["sorceress", "paladin"];
/// Supported special strategy names in presets.
pub const VALID_STRATEGIES: [&str; 1] = ["leveling-probe"];
/// Supported difficulty names in presets.
pub const VALID_DIFFICULTIES: [&str; 3] = ["normal", "nightmare", "hell"];
/// Supported target type names in presets.
pub const VALID_TARGET_TYPES: [&str; 3] = ["boss", "champion", "trash"];

const BUILTIN_PRESETS: [(&str, &str); 13] = [
    ("all", include_str!("../presets/all.toml")),
    ("base", include_str!("../presets/base.toml")),
    ("glass", include_str!("../presets/glass.toml")),
    ("leveling", include_str!("../presets/leveling.toml")),
    ("lk", include_str!("../presets/lk.toml")),
    ("max-res", include_str!("../presets/max-res.toml")),
    ("mf-pure", include_str!("../presets/mf-pure.toml")),
    ("mf-speed", include_str!("../presets/mf-speed.toml")),
    ("mf", include_str!("../presets/mf.toml")),
    ("power", include_str!("../presets/power.toml")),
    ("tz", include_str!("../presets/tz.toml")),
    (
        "uber-mephisto",
        include_str!("../presets/uber-mephisto.toml"),
    ),
    ("uber", include_str!("../presets/uber.toml")),
];

/// Errors returned while loading, validating, or resolving build presets.
#[derive(Debug, Error)]
pub enum PresetError {
    #[error("{0}")]
    Invalid(String),
}

/// Optional CLI or programmatic overrides layered on top of a resolved preset.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConstraintOverrides {
    pub mode: Option<String>,
    pub allow_mf: Option<bool>,
    pub min_fcr: Option<i32>,
    pub min_fhr: Option<i32>,
    pub min_fr: Option<i32>,
    pub min_lr: Option<i32>,
    pub min_cr: Option<i32>,
    pub min_pr: Option<i32>,
    pub ignore_pr: Option<bool>,
    pub no_ctc_teleport: Option<bool>,
    pub require_cbf: Option<bool>,
    pub min_frw: Option<i32>,
    pub min_ias: Option<i32>,
    pub min_cb: Option<i32>,
    pub min_ll: Option<i32>,
    pub min_pdr: Option<i32>,
    pub min_mf: Option<i32>,
    pub min_dps: Option<i32>,
    pub min_block: Option<i32>,
}

impl ConstraintOverrides {
    /// Return short human-readable tags for active overrides (for report titles).
    #[must_use]
    pub fn summary_tags(&self) -> Vec<String> {
        let mut tags = Vec::new();
        if let Some(mode) = &self.mode {
            tags.push(format!("mode={mode}"));
        }
        if self.allow_mf == Some(false) {
            tags.push("no-mf".to_owned());
        }
        match self.require_cbf {
            Some(true) => tags.push("CBF".to_owned()),
            Some(false) => tags.push("no-CBF".to_owned()),
            None => {}
        }
        if self.ignore_pr == Some(true) {
            tags.push("ignore-PR".to_owned());
        }
        if self.no_ctc_teleport == Some(true) {
            tags.push("no-ctc-tele".to_owned());
        }
        let int_fields: [(&str, Option<i32>); 14] = [
            ("FCR", self.min_fcr),
            ("FHR", self.min_fhr),
            ("FR", self.min_fr),
            ("LR", self.min_lr),
            ("CR", self.min_cr),
            ("PR", self.min_pr),
            ("FRW", self.min_frw),
            ("IAS", self.min_ias),
            ("CB", self.min_cb),
            ("LL", self.min_ll),
            ("PDR", self.min_pdr),
            ("MF", self.min_mf),
            ("DPS", self.min_dps),
            ("Block", self.min_block),
        ];
        for (label, val) in int_fields {
            if let Some(v) = val {
                tags.push(format!("{label}>={v}"));
            }
        }
        tags
    }

    /// Apply non-None override fields directly onto a [`BuildConstraints`].
    pub fn apply_to(&self, bc: &mut BuildConstraints) {
        if let Some(mode) = &self.mode
            && let Ok(parsed) = mode.parse::<engine::SearchMode>()
        {
            bc.mode = parsed;
        }
        if let Some(v) = self.allow_mf {
            bc.allow_mf = v;
        }
        if let Some(v) = self.min_fcr {
            bc.min_fcr = v;
        }
        if let Some(v) = self.min_fhr {
            bc.min_fhr = v;
        }
        if let Some(v) = self.min_fr {
            bc.min_fr = v;
        }
        if let Some(v) = self.min_lr {
            bc.min_lr = v;
        }
        if let Some(v) = self.min_cr {
            bc.min_cr = v;
        }
        if let Some(v) = self.min_pr {
            bc.min_pr = v;
        }
        if let Some(v) = self.ignore_pr {
            bc.ignore_pr = v;
        }
        if let Some(v) = self.no_ctc_teleport {
            bc.no_ctc_teleport = v;
        }
        if let Some(v) = self.require_cbf {
            bc.require_cbf = v;
        }
        if let Some(v) = self.min_frw {
            bc.min_frw = v;
        }
        if let Some(v) = self.min_ias {
            bc.min_ias = v;
        }
        if let Some(v) = self.min_cb {
            bc.min_cb = v;
        }
        if let Some(v) = self.min_ll {
            bc.min_ll = v;
        }
        if let Some(v) = self.min_pdr {
            bc.min_pdr = v;
        }
        if let Some(v) = self.min_mf {
            bc.min_mf = v;
        }
        if let Some(v) = self.min_dps {
            bc.min_dps = v;
        }
        if let Some(v) = self.min_block {
            bc.min_block = v;
        }
    }
}

/// Concrete, validated build preset ready to construct [`BuildConstraints`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPreset {
    pub name: String,
    pub title: Option<String>,
    pub char_class: Option<String>,
    pub strategy: Option<String>,
    pub mode: String,
    pub allow_mf: bool,
    pub min_fcr: i32,
    pub min_fhr: i32,
    pub min_fr: i32,
    pub min_lr: i32,
    pub min_cr: i32,
    pub min_pr: i32,
    pub ignore_pr: bool,
    pub no_ctc_teleport: bool,
    pub require_cbf: bool,
    pub min_frw: i32,
    pub min_ias: i32,
    pub min_cb: i32,
    pub min_ll: i32,
    pub min_pdr: i32,
    pub min_mf: i32,
    pub min_dps: i32,
    pub min_block: i32,
    pub difficulty: Option<String>,
    pub target_type: Option<String>,
    pub enemy_conviction: i32,
}

impl ResolvedPreset {
    /// Return a copy with any non-None override fields applied.
    pub fn apply_overrides(
        mut self,
        overrides: Option<&ConstraintOverrides>,
    ) -> Result<Self, PresetError> {
        let Some(ov) = overrides else {
            return Ok(self);
        };
        if let Some(mode) = &ov.mode {
            let mode_low = mode.trim().to_ascii_lowercase();
            if !VALID_MODES.contains(&mode_low.as_str()) {
                return Err(PresetError::Invalid(format!(
                    "Invalid mode '{mode}'; expected one of: leveling, leveling-res, max-res, mf, power, speed"
                )));
            }
            self.mode = mode_low;
        }
        if let Some(v) = ov.allow_mf {
            self.allow_mf = v;
        }
        if let Some(v) = ov.min_fcr {
            self.min_fcr = v;
        }
        if let Some(v) = ov.min_fhr {
            self.min_fhr = v;
        }
        if let Some(v) = ov.min_fr {
            self.min_fr = v;
        }
        if let Some(v) = ov.min_lr {
            self.min_lr = v;
        }
        if let Some(v) = ov.min_cr {
            self.min_cr = v;
        }
        if let Some(v) = ov.min_pr {
            self.min_pr = v;
        }
        if let Some(v) = ov.ignore_pr {
            self.ignore_pr = v;
        }
        if let Some(v) = ov.no_ctc_teleport {
            self.no_ctc_teleport = v;
        }
        if let Some(v) = ov.require_cbf {
            self.require_cbf = v;
        }
        if let Some(v) = ov.min_frw {
            self.min_frw = v;
        }
        if let Some(v) = ov.min_ias {
            self.min_ias = v;
        }
        if let Some(v) = ov.min_cb {
            self.min_cb = v;
        }
        if let Some(v) = ov.min_ll {
            self.min_ll = v;
        }
        if let Some(v) = ov.min_pdr {
            self.min_pdr = v;
        }
        if let Some(v) = ov.min_mf {
            self.min_mf = v;
        }
        if let Some(v) = ov.min_dps {
            self.min_dps = v;
        }
        if let Some(v) = ov.min_block {
            self.min_block = v;
        }
        Ok(self)
    }

    /// Convert all constraint fields of this resolved preset into [`ConstraintOverrides`].
    #[must_use]
    pub fn to_overrides(&self) -> ConstraintOverrides {
        ConstraintOverrides {
            mode: Some(self.mode.clone()),
            allow_mf: Some(self.allow_mf),
            min_fcr: Some(self.min_fcr),
            min_fhr: Some(self.min_fhr),
            min_fr: Some(self.min_fr),
            min_lr: Some(self.min_lr),
            min_cr: Some(self.min_cr),
            min_pr: Some(self.min_pr),
            ignore_pr: Some(self.ignore_pr),
            no_ctc_teleport: Some(self.no_ctc_teleport),
            require_cbf: Some(self.require_cbf),
            min_frw: Some(self.min_frw),
            min_ias: Some(self.min_ias),
            min_cb: Some(self.min_cb),
            min_ll: Some(self.min_ll),
            min_pdr: Some(self.min_pdr),
            min_mf: Some(self.min_mf),
            min_dps: Some(self.min_dps),
            min_block: Some(self.min_block),
        }
    }

    /// Apply this preset's constraint fields directly onto a [`BuildConstraints`].
    pub fn apply_to_constraints(&self, bc: &mut BuildConstraints) {
        self.to_overrides().apply_to(bc);
    }
}

/// Origin of a discovered preset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresetSource {
    BuiltIn(&'static str),
    User(PathBuf),
}

/// Metadata for listing available built-in and user presets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetEntry {
    pub name: String,
    pub source_label: &'static str,
    pub char_class: Option<String>,
    pub path: Option<PathBuf>,
}

/// Load catalog of built-in and user `<name>.toml` presets (user files override built-ins).
#[must_use]
pub fn load_preset_catalog(user_dir: Option<&Path>) -> BTreeMap<String, PresetSource> {
    let mut catalog = BTreeMap::new();
    for (name, content) in BUILTIN_PRESETS {
        catalog.insert(name.to_owned(), PresetSource::BuiltIn(content));
    }
    if let Some(dir) = user_dir.filter(|d| d.is_dir())
        && let Ok(entries) = fs::read_dir(dir)
    {
        let mut paths: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("toml"))
            })
            .collect();
        paths.sort();
        for path in paths {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                catalog.insert(stem.to_ascii_lowercase(), PresetSource::User(path));
            }
        }
    }
    catalog
}

fn read_preset_source(source: &PresetSource, name: &str) -> Result<DocumentMut, PresetError> {
    match source {
        PresetSource::BuiltIn(content) => content
            .parse::<DocumentMut>()
            .map_err(|e| PresetError::Invalid(format!("Failed to parse preset '{name}': {e}"))),
        PresetSource::User(path) => {
            let text = fs::read_to_string(path).map_err(|e| {
                PresetError::Invalid(format!("Failed to parse preset '{}': {e}", path.display()))
            })?;
            text.parse::<DocumentMut>().map_err(|e| {
                PresetError::Invalid(format!("Failed to parse preset '{}': {e}", path.display()))
            })
        }
    }
}

fn parse_class_item(
    item: Option<&Item>,
    source_label: &str,
) -> Result<Option<Vec<String>>, PresetError> {
    let Some(item) = item else {
        return Ok(None);
    };
    if let Some(s) = item.as_str() {
        let low = s.to_ascii_lowercase();
        if !VALID_CLASSES.contains(&low.as_str()) {
            return Err(PresetError::Invalid(format!(
                "Invalid class '{s}' in preset '{source_label}'; expected one of: paladin, sorceress"
            )));
        }
        return Ok(Some(vec![low]));
    }
    if let Some(arr) = item.as_array()
        && !arr.is_empty()
    {
        let mut out = Vec::new();
        for val in arr {
            let Some(s) = val.as_str() else {
                return Err(PresetError::Invalid(format!(
                    "Invalid class in preset '{source_label}'; expected one of: paladin, sorceress (or a non-empty list)"
                )));
            };
            let low = s.to_ascii_lowercase();
            if !VALID_CLASSES.contains(&low.as_str()) {
                return Err(PresetError::Invalid(format!(
                    "Invalid class '{s}' in preset '{source_label}'; expected one of: paladin, sorceress"
                )));
            }
            if !out.contains(&low) {
                out.push(low);
            }
        }
        return Ok(Some(out));
    }
    Err(PresetError::Invalid(format!(
        "Invalid class in preset '{source_label}'; expected one of: paladin, sorceress (or a non-empty list)"
    )))
}

/// Return sorted metadata entries for all discoverable presets.
#[must_use]
pub fn list_presets(user_dir: Option<&Path>) -> Vec<PresetEntry> {
    let mut entries = Vec::new();
    for (name, source) in load_preset_catalog(user_dir) {
        let char_class = read_preset_source(&source, &name)
            .ok()
            .and_then(|doc| parse_class_item(doc.get("class"), &name).ok().flatten())
            .map(|classes| classes.join(", "));
        let (source_label, path) = match source {
            PresetSource::BuiltIn(_) => ("built-in", None),
            PresetSource::User(p) => ("user", Some(p)),
        };
        entries.push(PresetEntry {
            name,
            source_label,
            char_class,
            path,
        });
    }
    entries
}

#[derive(Debug, Default, Clone)]
struct PartialPreset {
    title: Option<String>,
    classes: Option<Vec<String>>,
    strategy: Option<String>,
    extends: Vec<String>,
    presets: Vec<String>,
    mode: Option<String>,
    difficulty: Option<String>,
    target_type: Option<String>,
    enemy_conviction: Option<i32>,
    allow_mf: Option<bool>,
    require_cbf: Option<bool>,
    ignore_pr: Option<bool>,
    no_ctc_teleport: Option<bool>,
    min_fcr: Option<i32>,
    min_fhr: Option<i32>,
    min_fr: Option<i32>,
    min_lr: Option<i32>,
    min_cr: Option<i32>,
    min_pr: Option<i32>,
    min_frw: Option<i32>,
    min_ias: Option<i32>,
    min_cb: Option<i32>,
    min_ll: Option<i32>,
    min_pdr: Option<i32>,
    min_mf: Option<i32>,
    min_dps: Option<i32>,
    min_block: Option<i32>,
}

impl PartialPreset {
    fn merge_from(&mut self, other: &Self, include_extends: bool) {
        if other.title.is_some() {
            self.title.clone_from(&other.title);
        }
        if other.classes.is_some() {
            self.classes.clone_from(&other.classes);
        }
        if other.strategy.is_some() {
            self.strategy.clone_from(&other.strategy);
        }
        if include_extends && !other.extends.is_empty() {
            self.extends.clone_from(&other.extends);
        }
        if !other.presets.is_empty() {
            self.presets.clone_from(&other.presets);
        }
        if other.mode.is_some() {
            self.mode.clone_from(&other.mode);
        }
        if other.difficulty.is_some() {
            self.difficulty.clone_from(&other.difficulty);
        }
        if other.target_type.is_some() {
            self.target_type.clone_from(&other.target_type);
        }
        if other.enemy_conviction.is_some() {
            self.enemy_conviction = other.enemy_conviction;
        }
        if other.allow_mf.is_some() {
            self.allow_mf = other.allow_mf;
        }
        if other.require_cbf.is_some() {
            self.require_cbf = other.require_cbf;
        }
        if other.ignore_pr.is_some() {
            self.ignore_pr = other.ignore_pr;
        }
        if other.no_ctc_teleport.is_some() {
            self.no_ctc_teleport = other.no_ctc_teleport;
        }
        if other.min_fcr.is_some() {
            self.min_fcr = other.min_fcr;
        }
        if other.min_fhr.is_some() {
            self.min_fhr = other.min_fhr;
        }
        if other.min_fr.is_some() {
            self.min_fr = other.min_fr;
        }
        if other.min_lr.is_some() {
            self.min_lr = other.min_lr;
        }
        if other.min_cr.is_some() {
            self.min_cr = other.min_cr;
        }
        if other.min_pr.is_some() {
            self.min_pr = other.min_pr;
        }
        if other.min_frw.is_some() {
            self.min_frw = other.min_frw;
        }
        if other.min_ias.is_some() {
            self.min_ias = other.min_ias;
        }
        if other.min_cb.is_some() {
            self.min_cb = other.min_cb;
        }
        if other.min_ll.is_some() {
            self.min_ll = other.min_ll;
        }
        if other.min_pdr.is_some() {
            self.min_pdr = other.min_pdr;
        }
        if other.min_mf.is_some() {
            self.min_mf = other.min_mf;
        }
        if other.min_dps.is_some() {
            self.min_dps = other.min_dps;
        }
        if other.min_block.is_some() {
            self.min_block = other.min_block;
        }
    }
}

fn expect_str_list(item: &Item, key: &str, source_label: &str) -> Result<Vec<String>, PresetError> {
    let Some(arr) = item.as_array() else {
        return Err(PresetError::Invalid(format!(
            "Invalid '{key}' in preset '{source_label}': expected list of strings"
        )));
    };
    let mut out = Vec::with_capacity(arr.len());
    for v in arr {
        let Some(s) = v.as_str() else {
            return Err(PresetError::Invalid(format!(
                "Invalid '{key}' in preset '{source_label}': expected list of strings"
            )));
        };
        out.push(s.to_owned());
    }
    Ok(out)
}

fn expect_bool(item: &Item, key: &str, source_label: &str) -> Result<bool, PresetError> {
    item.as_bool().ok_or_else(|| {
        PresetError::Invalid(format!(
            "Invalid '{key}' in preset '{source_label}': expected boolean"
        ))
    })
}

fn expect_i32(item: &Item, key: &str, source_label: &str) -> Result<i32, PresetError> {
    match item.as_value() {
        Some(Value::Integer(n)) => i32::try_from(*n.value()).map_err(|_| {
            PresetError::Invalid(format!(
                "Invalid '{key}' in preset '{source_label}': integer out of range"
            ))
        }),
        _ => Err(PresetError::Invalid(format!(
            "Invalid '{key}' in preset '{source_label}': expected integer"
        ))),
    }
}

fn expect_enum_str(
    item: &Item,
    key: &str,
    allowed: &[&str],
    source_label: &str,
) -> Result<String, PresetError> {
    let Some(s) = item.as_str() else {
        return Err(PresetError::Invalid(format!(
            "Invalid {key} in preset '{source_label}'; expected one of: {}",
            allowed.join(", ")
        )));
    };
    let low = s.to_ascii_lowercase();
    if !allowed.contains(&low.as_str()) {
        return Err(PresetError::Invalid(format!(
            "Invalid {key} '{s}' in preset '{source_label}'; expected one of: {}",
            allowed.join(", ")
        )));
    }
    Ok(low)
}

fn parse_section(
    table: &Table,
    source_label: &str,
    allow_class_tables: bool,
) -> Result<PartialPreset, PresetError> {
    let mut out = PartialPreset::default();
    let mut unknown = Vec::new();

    for (key, item) in table {
        if allow_class_tables && VALID_CLASSES.contains(&key) {
            if !item.is_table() {
                return Err(PresetError::Invalid(format!(
                    "Invalid [{key}] section in preset '{source_label}'"
                )));
            }
            continue;
        }
        match key {
            "title" => {
                let s = item.as_str().ok_or_else(|| {
                    PresetError::Invalid(format!(
                        "Invalid title in preset '{source_label}': expected string"
                    ))
                })?;
                out.title = Some(s.to_owned());
            }
            "class" => {
                out.classes = parse_class_item(Some(item), source_label)?;
            }
            "strategy" => {
                out.strategy = Some(expect_enum_str(
                    item,
                    "strategy",
                    &VALID_STRATEGIES,
                    source_label,
                )?);
            }
            "extends" => {
                out.extends = expect_str_list(item, "extends", source_label)?;
            }
            "presets" => {
                out.presets = expect_str_list(item, "presets", source_label)?;
            }
            "mode" => {
                out.mode = Some(expect_enum_str(item, "mode", &VALID_MODES, source_label)?);
            }
            "difficulty" => {
                out.difficulty = Some(expect_enum_str(
                    item,
                    "difficulty",
                    &VALID_DIFFICULTIES,
                    source_label,
                )?);
            }
            "target_type" => {
                out.target_type = Some(expect_enum_str(
                    item,
                    "target_type",
                    &VALID_TARGET_TYPES,
                    source_label,
                )?);
            }
            "enemy_conviction" => {
                let v = expect_i32(item, key, source_label)?;
                if v < 0 {
                    return Err(PresetError::Invalid(format!(
                        "Invalid 'enemy_conviction' in preset '{source_label}': must be non-negative"
                    )));
                }
                out.enemy_conviction = Some(v);
            }
            "allow_mf" => out.allow_mf = Some(expect_bool(item, key, source_label)?),
            "require_cbf" => out.require_cbf = Some(expect_bool(item, key, source_label)?),
            "ignore_pr" => out.ignore_pr = Some(expect_bool(item, key, source_label)?),
            "no_ctc_teleport" => out.no_ctc_teleport = Some(expect_bool(item, key, source_label)?),
            "min_fcr" => out.min_fcr = Some(expect_i32(item, key, source_label)?),
            "min_fhr" => out.min_fhr = Some(expect_i32(item, key, source_label)?),
            "min_fr" => out.min_fr = Some(expect_i32(item, key, source_label)?),
            "min_lr" => out.min_lr = Some(expect_i32(item, key, source_label)?),
            "min_cr" => out.min_cr = Some(expect_i32(item, key, source_label)?),
            "min_pr" => out.min_pr = Some(expect_i32(item, key, source_label)?),
            "min_frw" => out.min_frw = Some(expect_i32(item, key, source_label)?),
            "min_ias" => out.min_ias = Some(expect_i32(item, key, source_label)?),
            "min_cb" => out.min_cb = Some(expect_i32(item, key, source_label)?),
            "min_ll" => out.min_ll = Some(expect_i32(item, key, source_label)?),
            "min_pdr" => out.min_pdr = Some(expect_i32(item, key, source_label)?),
            "min_mf" => out.min_mf = Some(expect_i32(item, key, source_label)?),
            "min_dps" => out.min_dps = Some(expect_i32(item, key, source_label)?),
            "min_block" => out.min_block = Some(expect_i32(item, key, source_label)?),
            other => unknown.push(other.to_owned()),
        }
    }

    if !unknown.is_empty() {
        unknown.sort();
        return Err(PresetError::Invalid(format!(
            "Unknown key(s) in preset '{source_label}': {}",
            unknown.join(", ")
        )));
    }
    Ok(out)
}

fn extract_class_doc(
    doc: &DocumentMut,
    class_name: &str,
    source_label: &str,
) -> Result<PartialPreset, PresetError> {
    let mut base = parse_section(doc.as_table(), source_label, true)?;
    if let Some(overlay_item) = doc.get(class_name) {
        let Some(overlay_table) = overlay_item.as_table() else {
            return Err(PresetError::Invalid(format!(
                "Invalid [{class_name}] section in preset '{source_label}'"
            )));
        };
        let overlay = parse_section(
            overlay_table,
            &format!("{source_label}[{class_name}]"),
            false,
        )?;
        base.merge_from(&overlay, true);
    }
    Ok(base)
}

fn title_case_word(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => {
            let mut out = first.to_uppercase().to_string();
            out.push_str(chars.as_str());
            out
        }
    }
}

fn check_class_compatibility(
    partial: &PartialPreset,
    preset_name: &str,
    class_name: &str,
    char_name: Option<&str>,
) -> Result<(), PresetError> {
    let Some(req_classes) = &partial.classes else {
        return Ok(());
    };
    if req_classes.iter().any(|c| c == class_name) {
        return Ok(());
    }
    let names: Vec<String> = req_classes.iter().map(|c| title_case_word(c)).collect();
    let allowed_label = if names.len() <= 2 {
        names.join(" or ")
    } else {
        format!(
            "{}, or {}",
            names[..names.len() - 1].join(", "),
            names[names.len() - 1]
        )
    };
    let target = match char_name {
        Some(cn) => format!("'{cn}' is {}", title_case_word(class_name)),
        None => format!("class is {class_name}"),
    };
    Err(PresetError::Invalid(format!(
        "Build preset '{preset_name}' is only supported for {allowed_label}; {target}"
    )))
}

fn resolve_single(
    name: &str,
    class_name: &str,
    catalog: &BTreeMap<String, PresetSource>,
    stack: &mut Vec<String>,
    char_name: Option<&str>,
) -> Result<PartialPreset, PresetError> {
    let key = name.trim().to_ascii_lowercase();
    if stack.contains(&key) {
        let mut chain = stack.clone();
        chain.push(key);
        return Err(PresetError::Invalid(format!(
            "Circular preset inheritance detected: {}",
            chain.join(" -> ")
        )));
    }
    let Some(source) = catalog.get(&key) else {
        let valid: Vec<&str> = catalog.keys().map(String::as_str).collect();
        return Err(PresetError::Invalid(format!(
            "Unknown build preset '{name}'; available presets: {}",
            valid.join(", ")
        )));
    };
    let raw = read_preset_source(source, &key)?;
    let doc = extract_class_doc(&raw, class_name, &key)?;
    check_class_compatibility(&doc, &key, class_name, char_name)?;

    if doc.extends.is_empty() {
        return Ok(doc);
    }

    stack.push(key.clone());
    let mut merged = PartialPreset::default();
    let res = (|| -> Result<(), PresetError> {
        for parent in &doc.extends {
            let parent_doc = resolve_single(parent, class_name, catalog, stack, char_name)?;
            if !parent_doc.presets.is_empty() {
                return Err(PresetError::Invalid(format!(
                    "Preset '{key}' cannot extend group preset '{parent}'"
                )));
            }
            merged.merge_from(&parent_doc, false);
        }
        Ok(())
    })();
    stack.pop();
    res?;
    merged.merge_from(&doc, false);
    Ok(merged)
}

fn partial_to_resolved(name: String, doc: PartialPreset, class_name: &str) -> ResolvedPreset {
    let default_mode = if class_name == "sorceress" {
        "power"
    } else {
        "leveling-res"
    };
    ResolvedPreset {
        name,
        title: doc.title,
        char_class: doc.classes.map(|c| c.join(", ")),
        strategy: doc.strategy,
        mode: doc.mode.unwrap_or_else(|| default_mode.to_owned()),
        allow_mf: doc.allow_mf.unwrap_or(true),
        min_fcr: doc.min_fcr.unwrap_or(0),
        min_fhr: doc.min_fhr.unwrap_or(0),
        min_fr: doc.min_fr.unwrap_or(0),
        min_lr: doc.min_lr.unwrap_or(0),
        min_cr: doc.min_cr.unwrap_or(0),
        min_pr: doc.min_pr.unwrap_or(0),
        ignore_pr: doc.ignore_pr.unwrap_or(false),
        no_ctc_teleport: doc.no_ctc_teleport.unwrap_or(false),
        require_cbf: doc.require_cbf.unwrap_or(false),
        min_frw: doc.min_frw.unwrap_or(0),
        min_ias: doc.min_ias.unwrap_or(0),
        min_cb: doc.min_cb.unwrap_or(0),
        min_ll: doc.min_ll.unwrap_or(0),
        min_pdr: doc.min_pdr.unwrap_or(0),
        min_mf: doc.min_mf.unwrap_or(0),
        min_dps: doc.min_dps.unwrap_or(0),
        min_block: doc.min_block.unwrap_or(0),
        difficulty: doc.difficulty,
        target_type: doc.target_type,
        enemy_conviction: doc.enemy_conviction.unwrap_or(0),
    }
}

fn expand_term(
    term: &str,
    class_name: &str,
    catalog: &BTreeMap<String, PresetSource>,
    stack: &mut Vec<String>,
    char_name: Option<&str>,
) -> Result<Vec<ResolvedPreset>, PresetError> {
    let parts: Vec<&str> = term.split('+').map(str::trim).collect();
    if parts.is_empty() || parts.iter().any(|p| p.is_empty()) {
        return Err(PresetError::Invalid(format!(
            "Invalid build preset expression '{term}'"
        )));
    }
    if parts.len() > 1 {
        let mut merged = PartialPreset::default();
        let mut extra_labels = Vec::new();
        let mut single_stack = Vec::new();
        for (idx, part) in parts.iter().enumerate() {
            single_stack.clear();
            let p_doc = resolve_single(part, class_name, catalog, &mut single_stack, char_name)?;
            if !p_doc.presets.is_empty() {
                return Err(PresetError::Invalid(format!(
                    "Cannot merge group preset '{part}' in '{term}'"
                )));
            }
            if idx > 0 && p_doc.title.is_none() {
                extra_labels.push(part.to_ascii_lowercase());
            }
            merged.merge_from(&p_doc, false);
        }
        if !extra_labels.is_empty()
            && let Some(title) = merged.title.as_mut()
        {
            *title = format!("{title} (+{})", extra_labels.join(" +"));
        }
        let merged_name = parts
            .iter()
            .map(|p| p.to_ascii_lowercase())
            .collect::<Vec<_>>()
            .join("+");
        return Ok(vec![partial_to_resolved(merged_name, merged, class_name)]);
    }

    let single_name = parts[0].to_ascii_lowercase();
    if stack.contains(&single_name) {
        let mut chain = stack.clone();
        chain.push(single_name);
        return Err(PresetError::Invalid(format!(
            "Circular preset group detected: {}",
            chain.join(" -> ")
        )));
    }
    let mut single_stack = Vec::new();
    let doc = resolve_single(
        &single_name,
        class_name,
        catalog,
        &mut single_stack,
        char_name,
    )?;
    if !doc.presets.is_empty() {
        stack.push(single_name);
        let mut expanded = Vec::new();
        let res = (|| -> Result<(), PresetError> {
            for member in &doc.presets {
                expanded.extend(expand_term(member, class_name, catalog, stack, char_name)?);
            }
            Ok(())
        })();
        stack.pop();
        res?;
        return Ok(expanded);
    }
    Ok(vec![partial_to_resolved(single_name, doc, class_name)])
}

fn normalize_class(char_class: CharClass) -> Result<&'static str, PresetError> {
    match char_class {
        CharClass::Sorceress => Ok("sorceress"),
        CharClass::Paladin => Ok("paladin"),
        other => Err(PresetError::Invalid(format!(
            "Unsupported optimizer class '{other}'; expected one of: paladin, sorceress"
        ))),
    }
}

/// Resolve a `-b` expression (`name`, `a+b`, `a,b`) into concrete presets with optional overrides.
pub fn resolve_build_expr(
    expr: &str,
    char_class: CharClass,
    overrides: Option<&ConstraintOverrides>,
    user_dir: Option<&Path>,
    char_name: Option<&str>,
) -> Result<Vec<ResolvedPreset>, PresetError> {
    let class_name = normalize_class(char_class)?;
    let catalog = load_preset_catalog(user_dir);
    let terms: Vec<&str> = expr.split(',').map(str::trim).collect();
    if terms.is_empty() || terms.iter().any(|t| t.is_empty()) {
        return Err(PresetError::Invalid(format!(
            "Invalid build preset expression '{expr}'"
        )));
    }
    let mut resolved = Vec::new();
    let mut stack = Vec::new();
    for term in terms {
        stack.clear();
        for preset in expand_term(term, class_name, &catalog, &mut stack, char_name)? {
            resolved.push(preset.apply_overrides(overrides)?);
        }
    }
    Ok(resolved)
}

/// Return the subset of supported classes compatible with a `-b` preset expression.
#[must_use]
pub fn allowed_classes_for_expr(expr: &str, user_dir: Option<&Path>) -> Vec<CharClass> {
    let catalog = load_preset_catalog(user_dir);
    let terms: Vec<&str> = expr.split(',').map(str::trim).collect();
    if terms.is_empty() || terms.iter().any(|t| t.is_empty()) {
        return SUPPORTED_OPTIMIZER_CLASSES.to_vec();
    }
    let mut compatible = Vec::new();
    for cls in SUPPORTED_OPTIMIZER_CLASSES {
        let Ok(cls_name) = normalize_class(cls) else {
            continue;
        };
        let ok = terms.iter().all(|term| {
            let mut stack = Vec::new();
            expand_term(term, cls_name, &catalog, &mut stack, None).is_ok()
        });
        if ok {
            compatible.push(cls);
        }
    }
    if compatible.is_empty() {
        SUPPORTED_OPTIMIZER_CLASSES.to_vec()
    } else {
        compatible
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_presets_list_and_resolve_for_sorc_and_paladin() {
        let entries = list_presets(None);
        assert!(entries.len() >= 13);
        assert!(entries.iter().any(|e| e.name == "power"));
        assert!(entries.iter().any(|e| e.name == "lk"));
        assert!(entries.iter().any(|e| e.name == "uber-mephisto"));

        let lk = resolve_build_expr("lk", CharClass::Sorceress, None, None, None).unwrap();
        assert_eq!(lk.len(), 1);
        assert_eq!(lk[0].mode, "speed");
        assert_eq!(lk[0].min_fcr, 105);
        assert!(lk[0].no_ctc_teleport);
        assert_eq!(lk[0].min_fhr, 60);
        assert!(lk[0].ignore_pr);
        assert!(resolve_build_expr("lk", CharClass::Paladin, None, None, None).is_err());

        let sorc_all = resolve_build_expr("all", CharClass::Sorceress, None, None, None).unwrap();
        assert!(sorc_all.len() >= 3);

        let uber =
            resolve_build_expr("uber-mephisto", CharClass::Paladin, None, None, None).unwrap();
        assert_eq!(uber.len(), 1);
        assert!(uber[0].enemy_conviction > 0);
        assert_eq!(
            allowed_classes_for_expr("uber-mephisto", None),
            vec![CharClass::Paladin]
        );

        assert!(resolve_build_expr("power+mf", CharClass::Sorceress, None, None, None).is_err());

        let merged = resolve_build_expr(
            "power+mf-speed",
            CharClass::Sorceress,
            Some(&ConstraintOverrides {
                min_fcr: Some(105),
                ..ConstraintOverrides::default()
            }),
            None,
            None,
        )
        .unwrap();
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].min_fcr, 105);
    }

    #[test]
    fn user_presets_override_inheritance_cycles_and_class_guards() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("d2savior_presets_test_{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();

        // User preset extending built-in 'power'.
        std::fs::write(
            dir.join("custom-power.toml"),
            "extends = [\"power\"]\nmin_mf = 123\n",
        )
        .unwrap();
        let resolved =
            resolve_build_expr("custom-power", CharClass::Sorceress, None, Some(&dir), None)
                .unwrap();
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].min_fcr, 105);
        assert_eq!(resolved[0].min_mf, 123);

        // Circular extends must error cleanly.
        std::fs::write(dir.join("cyc-a.toml"), "extends = [\"cyc-b\"]\n").unwrap();
        std::fs::write(dir.join("cyc-b.toml"), "extends = [\"cyc-a\"]\n").unwrap();
        let err = resolve_build_expr("cyc-a", CharClass::Sorceress, None, Some(&dir), None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("Circular preset inheritance"), "got: {err}");

        // Circular group must error cleanly.
        std::fs::write(dir.join("grp-a.toml"), "presets = [\"grp-b\"]\n").unwrap();
        std::fs::write(dir.join("grp-b.toml"), "presets = [\"grp-a\"]\n").unwrap();
        let gerr = resolve_build_expr("grp-a", CharClass::Sorceress, None, Some(&dir), None)
            .unwrap_err()
            .to_string();
        assert!(gerr.contains("Circular preset group"), "got: {gerr}");

        // Class-restricted preset rejects wrong class.
        let cerr = resolve_build_expr("uber", CharClass::Sorceress, None, None, Some("Sorc"))
            .unwrap_err()
            .to_string();
        assert!(cerr.contains("only supported for"), "got: {cerr}");

        // allowed_classes_for_expr narrows 'uber' to Paladin only.
        assert_eq!(
            allowed_classes_for_expr("uber", None),
            vec![CharClass::Paladin]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
