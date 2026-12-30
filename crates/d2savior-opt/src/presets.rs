//! Built-in and user TOML build presets with inheritance (`extends`) and CLI merging (`+` / `,`).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use d2savior_core::constants::Difficulty;
use d2savior_core::enums::CharClass;
pub use engine::SearchMode;
use engine::{BuildConstraints, TargetType};
use serde::Deserialize;
use thiserror::Error;

use crate::common::{OptClass, SUPPORTED_OPTIMIZER_CLASSES};

const BUILTIN_PRESETS: [(&str, &str); 16] = [
    ("all", include_str!("../presets/all.toml")),
    ("base", include_str!("../presets/base.toml")),
    ("dclone", include_str!("../presets/dclone.toml")),
    ("glass", include_str!("../presets/glass.toml")),
    ("leveling", include_str!("../presets/leveling.toml")),
    ("lk", include_str!("../presets/lk.toml")),
    ("max-res", include_str!("../presets/max-res.toml")),
    ("mf-pure", include_str!("../presets/mf-pure.toml")),
    ("mf-speed", include_str!("../presets/mf-speed.toml")),
    ("mf", include_str!("../presets/mf.toml")),
    ("power", include_str!("../presets/power.toml")),
    ("trav", include_str!("../presets/trav.toml")),
    ("tz", include_str!("../presets/tz.toml")),
    ("uber-lilith", include_str!("../presets/uber-lilith.toml")),
    (
        "uber-mephisto",
        include_str!("../presets/uber-mephisto.toml"),
    ),
    ("uber", include_str!("../presets/uber.toml")),
];

/// Special preset execution strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PresetStrategy {
    LevelingProbe,
}

/// Errors returned while loading, validating, or resolving build presets.
#[derive(Debug, Error)]
pub enum PresetError {
    #[error("{0}")]
    Invalid(String),
}

/// Invoke `$mac` with every preset constraint field that maps 1:1 onto [`BuildConstraints`].
macro_rules! for_each_bc_constraint_field {
    ($mac:ident) => {
        $mac! {
            mode: SearchMode,
            allow_mf: bool,
            min_fcr: i32,
            min_fhr: i32,
            min_fr: i32,
            min_lr: i32,
            min_cr: i32,
            min_pr: i32,
            ignore_pr: bool,
            no_ctc_teleport: bool,
            no_life_tap_override: bool,
            require_cbf: bool,
            min_frw: i32,
            min_ias: i32,
            min_cb: i32,
            min_ow: i32,
            min_ll: i32,
            min_lifetap_ctc: i32,
            min_pdr: i32,
            min_fire_abs: i32,
            min_mf: i32,
            min_dps: i32,
            min_life: i32,
            min_block: i32,
        }
    };
}

/// Invoke `$mac` with every overridable preset constraint field `(name: Type)`.
macro_rules! for_each_constraint_field {
    ($mac:ident) => {
        $mac! {
            mode: SearchMode,
            allow_mf: bool,
            min_fcr: i32,
            min_fhr: i32,
            min_fr: i32,
            min_lr: i32,
            min_cr: i32,
            min_pr: i32,
            ignore_pr: bool,
            no_ctc_teleport: bool,
            no_life_tap_override: bool,
            fade_proc: bool,
            require_cbf: bool,
            min_frw: i32,
            min_ias: i32,
            min_cb: i32,
            min_ow: i32,
            min_ll: i32,
            min_lifetap_ctc: i32,
            min_pdr: i32,
            min_fire_abs: i32,
            min_mf: i32,
            min_dps: i32,
            min_life: i32,
            min_block: i32,
        }
    };
}

macro_rules! define_constraint_overrides {
    ($($field:ident: $ty:ty,)*) => {
        /// Optional CLI or programmatic overrides layered on top of a resolved preset.
        #[derive(Debug, Clone, Default, PartialEq, Eq)]
        pub struct ConstraintOverrides {
            $(pub $field: Option<$ty>,)*
            pub required_flags: u32,
            pub cleared_flags: u32,
        }

        impl ConstraintOverrides {
            fn merge_from(&mut self, other: &Self) {
                $(
                    if other.$field.is_some() {
                        self.$field = other.$field;
                    }
                )*
                self.required_flags =
                    (self.required_flags & !other.cleared_flags) | other.required_flags;
                self.cleared_flags =
                    (self.cleared_flags & !other.required_flags) | other.cleared_flags;
            }
        }
    };
}

for_each_constraint_field!(define_constraint_overrides);

impl ConstraintOverrides {
    /// Return short human-readable tags for active overrides (for report titles).
    #[must_use]
    pub fn summary_tags(&self) -> Vec<String> {
        let mut tags = Vec::new();
        if let Some(mode) = self.mode {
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
        for name in engine::gear_flag::format_mask(self.required_flags) {
            tags.push(name.to_owned());
        }
        for name in engine::gear_flag::format_mask(self.cleared_flags) {
            tags.push(format!("no-{name}"));
        }
        if self.ignore_pr == Some(true) {
            tags.push("ignore-PR".to_owned());
        }
        match self.no_ctc_teleport {
            Some(true) => tags.push("no-ctc-tele".to_owned()),
            Some(false) => tags.push("ctc-tele".to_owned()),
            None => {}
        }
        match self.no_life_tap_override {
            Some(true) => tags.push("no-LT-override".to_owned()),
            Some(false) => tags.push("LT-override".to_owned()),
            None => {}
        }
        match self.fade_proc {
            Some(true) => tags.push("Fade".to_owned()),
            Some(false) => tags.push("no-Fade".to_owned()),
            None => {}
        }
        let int_fields: [(&str, Option<i32>); 17] = [
            ("FCR", self.min_fcr),
            ("FHR", self.min_fhr),
            ("FR", self.min_fr),
            ("LR", self.min_lr),
            ("CR", self.min_cr),
            ("PR", self.min_pr),
            ("FRW", self.min_frw),
            ("IAS", self.min_ias),
            ("CB", self.min_cb),
            ("OW", self.min_ow),
            ("LL", self.min_ll),
            ("PDR", self.min_pdr),
            ("FireAbs", self.min_fire_abs),
            ("MF", self.min_mf),
            ("DPS", self.min_dps),
            ("Life", self.min_life),
            ("Block", self.min_block),
        ];
        for (label, val) in int_fields {
            if let Some(v) = val {
                tags.push(format!("{label}>={v}"));
            }
        }
        if let Some(lt) = self.min_lifetap_ctc {
            if lt > 0 {
                tags.push(format!("LT>={lt}"));
            } else {
                tags.push("no-LT".to_owned());
            }
        }
        tags
    }

    /// Apply non-None override fields directly onto a [`BuildConstraints`].
    ///
    /// Note: `fade_proc` is intentionally applied during character baseline construction
    /// (`build_paladin_baseline` / `select_sorc_presets`) rather than here to avoid
    /// double-counting when `apply_to` is called multiple times.
    pub fn apply_to(&self, bc: &mut BuildConstraints) {
        macro_rules! apply_bc_fields {
            ($($field:ident: $ty:ty,)*) => {
                $(
                    if let Some(v) = self.$field {
                        bc.$field = v;
                    }
                )*
            };
        }
        for_each_bc_constraint_field!(apply_bc_fields);
        bc.required_flags = (bc.required_flags & !self.cleared_flags) | self.required_flags;
    }
}

/// Concrete, validated build preset ready to construct [`BuildConstraints`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPreset {
    pub name: String,
    pub title: Option<String>,
    pub char_class: Option<Vec<engine::CharClass>>,
    pub strategy: Option<PresetStrategy>,
    pub mode: SearchMode,
    pub allow_mf: bool,
    pub min_fcr: i32,
    pub min_fhr: i32,
    pub min_fr: i32,
    pub min_lr: i32,
    pub min_cr: i32,
    pub min_pr: i32,
    pub ignore_pr: bool,
    pub no_ctc_teleport: bool,
    pub no_life_tap_override: bool,
    pub fade_proc: bool,
    pub require_cbf: bool,
    pub min_frw: i32,
    pub min_ias: i32,
    pub min_cb: i32,
    pub min_ow: i32,
    pub min_ll: i32,
    pub min_lifetap_ctc: i32,
    pub min_pdr: i32,
    pub min_fire_abs: i32,
    pub min_mf: i32,
    pub min_dps: i32,
    pub min_life: i32,
    pub min_block: i32,
    pub required_flags: u32,
    pub difficulty: Option<Difficulty>,
    pub target_type: Option<TargetType>,
    pub monster_id: Option<String>,
    pub enemy_conviction: i32,
    pub charm_slots: Option<i32>,
}

macro_rules! impl_resolved_preset_overrides {
    ($($field:ident: $ty:ty,)*) => {
        impl ResolvedPreset {
            /// Return a copy with any non-None override fields applied.
            #[must_use]
            pub fn apply_overrides(mut self, overrides: Option<&ConstraintOverrides>) -> Self {
                let Some(ov) = overrides else {
                    return self;
                };
                $(
                    if let Some(v) = ov.$field {
                        self.$field = v;
                    }
                )*
                self.required_flags =
                    (self.required_flags & !ov.cleared_flags) | ov.required_flags;
                self
            }

            /// Convert all constraint fields of this resolved preset into [`ConstraintOverrides`].
            #[must_use]
            pub fn to_overrides(&self) -> ConstraintOverrides {
                ConstraintOverrides {
                    $($field: Some(self.$field),)*
                    required_flags: self.required_flags,
                    cleared_flags: 0,
                }
            }

            /// Apply this preset's constraint fields directly onto a [`BuildConstraints`].
            pub fn apply_to_constraints(&self, bc: &mut BuildConstraints) {
                self.to_overrides().apply_to(bc);
                bc.required_flags = self.required_flags;
            }
        }
    };
}

for_each_constraint_field!(impl_resolved_preset_overrides);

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

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum OneOrMany<T> {
    One(T),
    Many(Vec<T>),
}

impl<T: PartialEq> OneOrMany<T> {
    fn into_dedup_vec(self) -> Vec<T> {
        match self {
            Self::One(item) => vec![item],
            Self::Many(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    if !out.contains(&item) {
                        out.push(item);
                    }
                }
                out
            }
        }
    }
}

#[derive(Debug, Default, Clone, Deserialize)]
struct RawPreset {
    title: Option<String>,
    #[serde(rename = "class")]
    classes: Option<OneOrMany<engine::CharClass>>,
    strategy: Option<PresetStrategy>,
    #[serde(default)]
    extends: Vec<String>,
    #[serde(default)]
    presets: Vec<String>,
    mode: Option<SearchMode>,
    difficulty: Option<Difficulty>,
    target_type: Option<TargetType>,
    monster_id: Option<String>,
    enemy_conviction: Option<i32>,
    charm_slots: Option<i32>,
    allow_mf: Option<bool>,
    require_cbf: Option<bool>,
    ignore_pr: Option<bool>,
    no_ctc_teleport: Option<bool>,
    no_life_tap_override: Option<bool>,
    fade_proc: Option<bool>,
    min_fcr: Option<i32>,
    min_fhr: Option<i32>,
    min_fr: Option<i32>,
    min_lr: Option<i32>,
    min_cr: Option<i32>,
    min_pr: Option<i32>,
    min_frw: Option<i32>,
    min_ias: Option<i32>,
    min_cb: Option<i32>,
    min_ow: Option<i32>,
    min_ll: Option<i32>,
    min_lifetap_ctc: Option<i32>,
    min_pdr: Option<i32>,
    min_fire_abs: Option<i32>,
    min_mf: Option<i32>,
    min_dps: Option<i32>,
    min_life: Option<i32>,
    min_block: Option<i32>,
    #[serde(default)]
    require_flags: Vec<String>,
    #[serde(flatten)]
    extra: BTreeMap<String, toml::Value>,
}

#[derive(Debug, Default, Clone)]
struct PartialPreset {
    title: Option<String>,
    classes: Option<Vec<engine::CharClass>>,
    strategy: Option<PresetStrategy>,
    extends: Vec<String>,
    presets: Vec<String>,
    difficulty: Option<Difficulty>,
    target_type: Option<TargetType>,
    monster_id: Option<String>,
    enemy_conviction: Option<i32>,
    charm_slots: Option<i32>,
    constraints: ConstraintOverrides,
}

macro_rules! extract_raw_constraints {
    ($($field:ident: $ty:ty,)*) => {
        impl RawPreset {
            fn extract_constraints(&self, required_flags: u32) -> ConstraintOverrides {
                ConstraintOverrides {
                    $($field: self.$field,)*
                    required_flags,
                    cleared_flags: 0,
                }
            }
        }
    };
}

for_each_constraint_field!(extract_raw_constraints);

impl RawPreset {
    fn into_partial(
        self,
        source_label: &str,
        allow_class_tables: bool,
    ) -> Result<PartialPreset, PresetError> {
        for (key, value) in &self.extra {
            if OptClass::from_slug(key).is_some() {
                if !allow_class_tables {
                    return Err(PresetError::Invalid(format!(
                        "Nested class section is not allowed in preset '{source_label}'"
                    )));
                }
                let nested: Self = value.clone().try_into().map_err(|e| {
                    PresetError::Invalid(format!(
                        "Invalid '[{key}]' section in preset '{source_label}': {e}"
                    ))
                })?;
                nested.into_partial(&format!("{source_label}[{key}]"), false)?;
            } else {
                return Err(PresetError::Invalid(format!(
                    "Unknown field '{key}' in preset '{source_label}'"
                )));
            }
        }
        let required_flags = engine::gear_flag::parse_list(&self.require_flags).map_err(|msg| {
            PresetError::Invalid(format!(
                "Invalid 'require_flags' in preset '{source_label}': {msg}"
            ))
        })?;
        let constraints = self.extract_constraints(required_flags);
        let classes = match self.classes {
            Some(raw) => {
                let dedup = raw.into_dedup_vec();
                if dedup.is_empty() {
                    return Err(PresetError::Invalid(format!(
                        "Invalid class in preset '{source_label}'; expected a non-empty list"
                    )));
                }
                Some(dedup)
            }
            None => None,
        };
        if let Some(v) = self.enemy_conviction
            && v < 0
        {
            return Err(PresetError::Invalid(format!(
                "Invalid 'enemy_conviction' in preset '{source_label}': must be non-negative"
            )));
        }
        if let Some(v) = self.charm_slots
            && !(0..=40).contains(&v)
        {
            return Err(PresetError::Invalid(format!(
                "Invalid 'charm_slots' in preset '{source_label}': must be between 0 and 40"
            )));
        }
        if let Some(v) = self.min_lifetap_ctc
            && !(0..=100).contains(&v)
        {
            return Err(PresetError::Invalid(format!(
                "Invalid 'min_lifetap_ctc' in preset '{source_label}': must be between 0 and 100"
            )));
        }
        Ok(PartialPreset {
            title: self.title,
            classes,
            strategy: self.strategy,
            extends: self.extends,
            presets: self.presets,
            difficulty: self.difficulty,
            target_type: self.target_type,
            monster_id: self.monster_id,
            enemy_conviction: self.enemy_conviction,
            charm_slots: self.charm_slots,
            constraints,
        })
    }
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
            self.strategy = other.strategy;
        }
        if include_extends && !other.extends.is_empty() {
            self.extends.clone_from(&other.extends);
        }
        if !other.presets.is_empty() {
            self.presets.clone_from(&other.presets);
        }
        if other.difficulty.is_some() {
            self.difficulty = other.difficulty;
        }
        if other.target_type.is_some() {
            self.target_type = other.target_type;
        }
        if other.monster_id.is_some() {
            self.monster_id.clone_from(&other.monster_id);
        }
        if other.enemy_conviction.is_some() {
            self.enemy_conviction = other.enemy_conviction;
        }
        if other.charm_slots.is_some() {
            self.charm_slots = other.charm_slots;
        }
        self.constraints.merge_from(&other.constraints);
    }
}

fn read_preset_source(source: &PresetSource, name: &str) -> Result<RawPreset, PresetError> {
    match source {
        PresetSource::BuiltIn(content) => toml::from_str::<RawPreset>(content)
            .map_err(|e| PresetError::Invalid(format!("Failed to parse preset '{name}': {e}"))),
        PresetSource::User(path) => {
            let text = fs::read_to_string(path).map_err(|e| {
                PresetError::Invalid(format!("Failed to parse preset '{}': {e}", path.display()))
            })?;
            toml::from_str::<RawPreset>(&text).map_err(|e| {
                PresetError::Invalid(format!("Failed to parse preset '{}': {e}", path.display()))
            })
        }
    }
}

/// Return sorted metadata entries for all discoverable presets.
#[must_use]
pub fn list_presets(user_dir: Option<&Path>) -> Vec<PresetEntry> {
    let mut entries = Vec::new();
    for (name, source) in load_preset_catalog(user_dir) {
        let char_class = read_preset_source(&source, &name)
            .ok()
            .and_then(|raw| raw.into_partial(&name, true).ok())
            .and_then(|partial| partial.classes)
            .map(|classes| {
                classes
                    .into_iter()
                    .map(|c| c.as_str().to_ascii_lowercase())
                    .collect::<Vec<_>>()
                    .join(", ")
            });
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

fn extract_class_doc(
    mut raw: RawPreset,
    class: engine::CharClass,
    source_label: &str,
) -> Result<PartialPreset, PresetError> {
    let overlay_raw = match OptClass::from_engine(class) {
        Some(opt_cls) => {
            let slug = opt_cls.slug();
            raw.extra
                .remove(slug)
                .map(|val| {
                    val.try_into::<RawPreset>()
                        .map(|parsed| (slug, parsed))
                        .map_err(|e| {
                            PresetError::Invalid(format!(
                                "Invalid '[{slug}]' section in preset '{source_label}': {e}"
                            ))
                        })
                })
                .transpose()?
        }
        None => None,
    };
    let mut base = raw.into_partial(source_label, true)?;
    if let Some((class_key, overlay)) = overlay_raw {
        let parsed = overlay.into_partial(&format!("{source_label}[{class_key}]"), false)?;
        base.merge_from(&parsed, true);
    }
    Ok(base)
}

fn check_class_compatibility(
    partial: &PartialPreset,
    preset_name: &str,
    class: engine::CharClass,
    char_name: Option<&str>,
) -> Result<(), PresetError> {
    let Some(req_classes) = &partial.classes else {
        return Ok(());
    };
    if req_classes.contains(&class) {
        return Ok(());
    }
    let names: Vec<&str> = req_classes.iter().map(|c| c.as_str()).collect();
    let allowed_label = if names.len() <= 2 {
        names.join(" or ")
    } else {
        format!(
            "{}, or {}",
            names[..names.len() - 1].join(", "),
            names[names.len() - 1]
        )
    };
    let target = char_name.map_or_else(
        || format!("class is {}", class.as_str().to_ascii_lowercase()),
        |cn| format!("'{cn}' is {class}"),
    );
    Err(PresetError::Invalid(format!(
        "Build preset '{preset_name}' is only supported for {allowed_label}; {target}"
    )))
}

fn resolve_single(
    name: &str,
    class: engine::CharClass,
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
    let doc = extract_class_doc(raw, class, &key)?;
    check_class_compatibility(&doc, &key, class, char_name)?;

    if doc.extends.is_empty() {
        return Ok(doc);
    }

    stack.push(key.clone());
    let mut merged = PartialPreset::default();
    let res = (|| -> Result<(), PresetError> {
        for parent in &doc.extends {
            let parent_doc = resolve_single(parent, class, catalog, stack, char_name)?;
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

fn partial_to_resolved(
    name: String,
    doc: PartialPreset,
    class: engine::CharClass,
) -> ResolvedPreset {
    let default_mode = match class {
        engine::CharClass::Sorceress => SearchMode::Power,
        engine::CharClass::Paladin => SearchMode::LevelingRes,
        engine::CharClass::Act2Merc
        | engine::CharClass::Act5FrenzyMerc
        | engine::CharClass::Act5TwoHandMerc => SearchMode::Survival,
    };
    ResolvedPreset {
        name,
        title: doc.title,
        char_class: doc.classes,
        strategy: doc.strategy,
        mode: default_mode,
        allow_mf: true,
        min_fcr: 0,
        min_fhr: 0,
        min_fr: 0,
        min_lr: 0,
        min_cr: 0,
        min_pr: 0,
        ignore_pr: false,
        no_ctc_teleport: false,
        no_life_tap_override: false,
        fade_proc: false,
        require_cbf: false,
        min_frw: 0,
        min_ias: 0,
        min_cb: 0,
        min_ow: 0,
        min_ll: 0,
        min_lifetap_ctc: 0,
        min_pdr: 0,
        min_fire_abs: 0,
        min_mf: 0,
        min_dps: 0,
        min_life: 0,
        min_block: 0,
        required_flags: 0,
        difficulty: doc.difficulty,
        target_type: doc.target_type,
        monster_id: doc.monster_id,
        enemy_conviction: doc.enemy_conviction.unwrap_or(0),
        charm_slots: doc.charm_slots,
    }
    .apply_overrides(Some(&doc.constraints))
}

fn expand_term(
    term: &str,
    class: engine::CharClass,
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
            let p_doc = resolve_single(part, class, catalog, &mut single_stack, char_name)?;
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
        return Ok(vec![partial_to_resolved(merged_name, merged, class)]);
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
    let doc = resolve_single(&single_name, class, catalog, &mut single_stack, char_name)?;
    if !doc.presets.is_empty() {
        stack.push(single_name);
        let mut expanded = Vec::new();
        let res = (|| -> Result<(), PresetError> {
            for member in &doc.presets {
                expanded.extend(expand_term(member, class, catalog, stack, char_name)?);
            }
            Ok(())
        })();
        stack.pop();
        res?;
        return Ok(expanded);
    }
    Ok(vec![partial_to_resolved(single_name, doc, class)])
}

fn to_engine_class(char_class: CharClass) -> Result<engine::CharClass, PresetError> {
    crate::profiles::engine_class(char_class).map_err(|e| PresetError::Invalid(e.to_string()))
}

/// Resolve a `-b` expression (`name`, `a+b`, `a,b`) into concrete presets with optional overrides.
pub fn resolve_build_expr(
    expr: &str,
    char_class: CharClass,
    overrides: Option<&ConstraintOverrides>,
    user_dir: Option<&Path>,
    char_name: Option<&str>,
) -> Result<Vec<ResolvedPreset>, PresetError> {
    let class = to_engine_class(char_class)?;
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
        for preset in expand_term(term, class, &catalog, &mut stack, char_name)? {
            resolved.push(preset.apply_overrides(overrides));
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
        let Ok(eng_cls) = to_engine_class(cls) else {
            continue;
        };
        let ok = terms.iter().all(|term| {
            let mut stack = Vec::new();
            expand_term(term, eng_cls, &catalog, &mut stack, None).is_ok()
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
        assert!(entries.len() >= 14);
        assert!(entries.iter().any(|e| e.name == "power"));
        assert!(entries.iter().any(|e| e.name == "lk"));
        assert!(entries.iter().any(|e| e.name == "trav"));
        assert!(entries.iter().any(|e| e.name == "uber-mephisto"));

        let lk = resolve_build_expr("lk", CharClass::Sorceress, None, None, None).unwrap();
        assert_eq!(lk.len(), 1);
        assert_eq!(lk[0].mode, SearchMode::Lk);
        assert_eq!(lk[0].charm_slots, Some(12));
        assert_eq!(lk[0].min_fcr, 200);
        assert!(lk[0].no_ctc_teleport);
        assert_eq!(lk[0].min_fhr, 86);
        assert_eq!(lk[0].min_frw, 40);
        assert!(lk[0].ignore_pr);
        assert!(resolve_build_expr("lk", CharClass::Paladin, None, None, None).is_err());

        let uber = resolve_build_expr("uber", CharClass::Paladin, None, None, None).unwrap();
        assert_eq!(uber.len(), 1);
        assert!(uber[0].no_life_tap_override);
        assert_eq!(uber[0].min_ow, 10);

        let uber_meph =
            resolve_build_expr("uber-mephisto", CharClass::Paladin, None, None, None).unwrap();
        assert_eq!(uber_meph.len(), 1);
        assert!(uber_meph[0].no_life_tap_override);
        assert_eq!(uber_meph[0].min_ow, 10);

        let uber_lilith =
            resolve_build_expr("uber-lilith", CharClass::Paladin, None, None, None).unwrap();
        assert_eq!(uber_lilith.len(), 1);
        assert_eq!(uber_lilith[0].monster_id.as_deref(), Some("uberandariel"));
        assert_eq!(uber_lilith[0].min_pr, 75);
        assert!(!uber_lilith[0].ignore_pr);
        assert_eq!(uber_lilith[0].enemy_conviction, 0);
        assert!(uber_lilith[0].no_life_tap_override);

        let dclone = resolve_build_expr("dclone", CharClass::Paladin, None, None, None).unwrap();
        assert_eq!(dclone.len(), 1);
        assert_eq!(dclone[0].monster_id.as_deref(), Some("diabloclone"));
        assert_eq!(dclone[0].min_fr, 75);
        assert_eq!(dclone[0].min_lr, 75);
        assert_eq!(dclone[0].min_cr, 75);
        assert!(dclone[0].ignore_pr);
        assert_eq!(dclone[0].min_cb, 50);
        assert_eq!(dclone[0].min_ow, 10);
        assert_eq!(dclone[0].min_block, 75);
        assert_eq!(dclone[0].enemy_conviction, 0);
        assert!(dclone[0].no_life_tap_override);
        assert!(resolve_build_expr("dclone", CharClass::Sorceress, None, None, None).is_err());

        let pal_tz = resolve_build_expr("tz", CharClass::Paladin, None, None, None).unwrap();
        assert_eq!(pal_tz.len(), 1);
        assert_eq!(pal_tz[0].mode, SearchMode::Power);
        assert_eq!(pal_tz[0].min_fcr, 0);
        assert_eq!(pal_tz[0].min_fhr, 48);
        assert_eq!(pal_tz[0].min_fr, 75);
        assert_eq!(pal_tz[0].min_pr, 75);

        let pal_power = resolve_build_expr("power", CharClass::Paladin, None, None, None).unwrap();
        assert_eq!(pal_power.len(), 1);
        assert_eq!(pal_power[0].mode, SearchMode::Power);
        assert_eq!(pal_power[0].min_fhr, 48);

        let pal_mf_speed =
            resolve_build_expr("mf-speed", CharClass::Paladin, None, None, None).unwrap();
        assert_eq!(pal_mf_speed.len(), 1);
        assert_eq!(pal_mf_speed[0].mode, SearchMode::MfSpeed);
        assert_eq!(pal_mf_speed[0].target_type, Some(TargetType::Champion));
        assert_eq!(pal_mf_speed[0].min_fcr, 125);
        assert_eq!(pal_mf_speed[0].min_fhr, 48);
        assert_eq!(pal_mf_speed[0].min_fr, 75);
        assert_eq!(pal_mf_speed[0].min_pr, 0);

        let trav = resolve_build_expr("trav", CharClass::Sorceress, None, None, None).unwrap();
        assert_eq!(trav.len(), 1);
        assert_eq!(trav[0].mode, SearchMode::Power);
        assert_eq!(trav[0].min_fcr, 105);
        assert_eq!(trav[0].min_fhr, 60);
        assert_eq!(trav[0].min_frw, 0);
        assert_eq!(trav[0].min_fr, 75);
        assert_eq!(trav[0].min_lr, 75);
        assert_eq!(trav[0].min_cr, 75);
        assert_eq!(trav[0].min_fire_abs, 15);
        assert!(trav[0].ignore_pr);
        assert!(resolve_build_expr("trav", CharClass::Paladin, None, None, None).is_err());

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
            "extends = [\"power\"]\nmin_mf = 123\nfade_proc = true\n",
        )
        .unwrap();
        let resolved =
            resolve_build_expr("custom-power", CharClass::Sorceress, None, Some(&dir), None)
                .unwrap();
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].min_fcr, 105);
        assert_eq!(resolved[0].min_mf, 123);
        assert!(resolved[0].fade_proc);

        // CLI override can disable fade_proc set by a preset.
        let disabled = resolve_build_expr(
            "custom-power",
            CharClass::Sorceress,
            Some(&ConstraintOverrides {
                fade_proc: Some(false),
                ..ConstraintOverrides::default()
            }),
            Some(&dir),
            None,
        )
        .unwrap();
        assert!(!disabled[0].fade_proc);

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

        // Wrong-case class section is rejected as an unknown field (not silently dropped).
        std::fs::write(dir.join("bad-case.toml"), "[Paladin]\nmin_fcr = 75\n").unwrap();
        let case_err = resolve_build_expr("bad-case", CharClass::Paladin, None, Some(&dir), None)
            .unwrap_err()
            .to_string();
        assert!(
            case_err.contains("Unknown field 'Paladin'"),
            "got: {case_err}"
        );

        // Unknown fields and nested class tables in inactive sibling sections are still rejected.
        std::fs::write(dir.join("bad-sibling.toml"), "[sorceress]\nbogus = 1\n").unwrap();
        let sib_err = resolve_build_expr("bad-sibling", CharClass::Paladin, None, Some(&dir), None)
            .unwrap_err()
            .to_string();
        assert!(sib_err.contains("Unknown field 'bogus'"), "got: {sib_err}");

        std::fs::write(
            dir.join("bad-nested.toml"),
            "[sorceress.paladin]\nmin_fcr = 75\n",
        )
        .unwrap();
        let nest_err = resolve_build_expr("bad-nested", CharClass::Paladin, None, Some(&dir), None)
            .unwrap_err()
            .to_string();
        assert!(
            nest_err.contains("Nested class section is not allowed"),
            "got: {nest_err}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preset_require_flags_parse_merge_clear_and_summary_tags() {
        use engine::gear_flag;

        let dir =
            std::env::temp_dir().join(format!("d2savior_preset_flags_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        std::fs::write(
            dir.join("nihl.toml"),
            "title = \"Nihlathak\"\nmode = \"power\"\nrequire_flags = [\"rip\", \"tele\"]\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("bad-flag.toml"),
            "title = \"Bad\"\nrequire_flags = [\"nonexistent\"]\n",
        )
        .unwrap();

        // Valid preset parses require_flags bitmask.
        let resolved =
            resolve_build_expr("nihl", CharClass::Paladin, None, Some(&dir), None).unwrap();
        assert_eq!(
            resolved[0].required_flags,
            gear_flag::RIP | gear_flag::TELEPORT
        );

        // CLI --no-rip clears RIP while preserving TELEPORT, and --pmh adds PMH.
        let ov = ConstraintOverrides {
            required_flags: gear_flag::PMH,
            cleared_flags: gear_flag::RIP,
            ..ConstraintOverrides::default()
        };
        let tags = ov.summary_tags();
        assert!(tags.contains(&"PMH".to_owned()), "got: {tags:?}");
        assert!(tags.contains(&"no-RIP".to_owned()), "got: {tags:?}");

        let overridden =
            resolve_build_expr("nihl", CharClass::Paladin, Some(&ov), Some(&dir), None).unwrap();
        assert_eq!(
            overridden[0].required_flags,
            gear_flag::TELEPORT | gear_flag::PMH
        );

        // apply_to_constraints overwrites pre-existing required_flags on BuildConstraints.
        let mut bc = BuildConstraints {
            required_flags: gear_flag::RIP,
            ..BuildConstraints::default()
        };
        overridden[0].apply_to_constraints(&mut bc);
        assert_eq!(bc.required_flags, gear_flag::TELEPORT | gear_flag::PMH);

        // Unknown flag in TOML errors cleanly.
        let err = resolve_build_expr("bad-flag", CharClass::Paladin, None, Some(&dir), None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("Invalid 'require_flags'"), "got: {err}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preset_charm_slots_inherit_merge_and_validate() {
        let dir = std::env::temp_dir().join(format!(
            "d2savior_preset_charm_slots_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        std::fs::write(
            dir.join("lk-child.toml"),
            "extends = [\"lk\"]\nmin_frw = 50\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("lk-wide.toml"),
            "extends = [\"lk\"]\ncharm_slots = 16\n",
        )
        .unwrap();
        std::fs::write(dir.join("bad-neg.toml"), "charm_slots = -1\n").unwrap();
        std::fs::write(dir.join("bad-big.toml"), "charm_slots = 41\n").unwrap();

        let child =
            resolve_build_expr("lk-child", CharClass::Sorceress, None, Some(&dir), None).unwrap();
        assert_eq!(child[0].charm_slots, Some(12));

        let wide =
            resolve_build_expr("lk-wide", CharClass::Sorceress, None, Some(&dir), None).unwrap();
        assert_eq!(wide[0].charm_slots, Some(16));

        let merged =
            resolve_build_expr("lk+power", CharClass::Sorceress, None, Some(&dir), None).unwrap();
        assert_eq!(merged[0].charm_slots, Some(12));

        let neg_err = resolve_build_expr("bad-neg", CharClass::Sorceress, None, Some(&dir), None)
            .unwrap_err()
            .to_string();
        assert!(neg_err.contains("Invalid 'charm_slots'"), "got: {neg_err}");

        let big_err = resolve_build_expr("bad-big", CharClass::Sorceress, None, Some(&dir), None)
            .unwrap_err()
            .to_string();
        assert!(big_err.contains("Invalid 'charm_slots'"), "got: {big_err}");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
