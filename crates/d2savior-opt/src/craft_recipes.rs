//! D2R Horadric Cube crafting recipes (Blood, Caster, Hit Power, Safety) and owned material scanning.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::Path;
use std::str::FromStr;

use d2savior_core::d2s_struct::D2SStruct;
use d2savior_core::enums::{ItemLocation, ItemQuality};
use d2savior_core::models::ItemTypeInfo;
use d2savior_core::resolver::GameDataResolver;
use d2savior_core::stash::SharedStash;

use crate::common::{collect_merc_pool_items, collect_pool_items_excluding};

/// The four D2R Horadric Cube crafting families.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CraftFamily {
    Blood,
    Caster,
    HitPower,
    Safety,
}

impl CraftFamily {
    pub const ALL: [Self; 4] = [Self::Blood, Self::Caster, Self::HitPower, Self::Safety];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Blood => "Blood",
            Self::Caster => "Caster",
            Self::HitPower => "Hit Power",
            Self::Safety => "Safety",
        }
    }

    /// Canonical kebab-case TOML key for this family (e.g. `"hit-power"`).
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Blood => "blood",
            Self::Caster => "caster",
            Self::HitPower => "hit-power",
            Self::Safety => "safety",
        }
    }

    #[must_use]
    pub const fn gem_code(self) -> &'static str {
        match self {
            Self::Blood => "gpr",
            Self::Caster => "gpv",
            Self::HitPower => "gpb",
            Self::Safety => "gpg",
        }
    }

    #[must_use]
    pub const fn gem_name(self) -> &'static str {
        match self {
            Self::Blood => "Perfect Ruby",
            Self::Caster => "Perfect Amethyst",
            Self::HitPower => "Perfect Sapphire",
            Self::Safety => "Perfect Emerald",
        }
    }
}

impl fmt::Display for CraftFamily {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CraftFamily {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let norm = s.trim().to_ascii_lowercase().replace(['_', ' '], "-");
        match norm.as_str() {
            "blood" => Ok(Self::Blood),
            "caster" => Ok(Self::Caster),
            "hit-power" | "hitpower" | "hit" => Ok(Self::HitPower),
            "safety" | "safe" => Ok(Self::Safety),
            _ => Err(format!(
                "unknown craft family '{s}' (expected: blood, caster, hit-power, safety)"
            )),
        }
    }
}

/// Equipment slot for a crafting recipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CraftSlot {
    Helm,
    Boots,
    Gloves,
    Belt,
    Shield,
    Armor,
    Amulet,
    Ring,
    Weapon,
}

impl CraftSlot {
    pub const ALL: [Self; 9] = [
        Self::Helm,
        Self::Boots,
        Self::Gloves,
        Self::Belt,
        Self::Shield,
        Self::Armor,
        Self::Amulet,
        Self::Ring,
        Self::Weapon,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Helm => "helm",
            Self::Boots => "boots",
            Self::Gloves => "gloves",
            Self::Belt => "belt",
            Self::Shield => "shield",
            Self::Armor => "armor",
            Self::Amulet => "amulet",
            Self::Ring => "ring",
            Self::Weapon => "weapon",
        }
    }

    /// Optimizer engine slot name (`"weapon"` / `"weapon2h"` determined by base item for weapons).
    #[must_use]
    pub const fn engine_slot(self) -> &'static str {
        self.as_str()
    }

    /// Whether an Act 2 mercenary can equip items in this slot.
    #[must_use]
    pub const fn is_merc_slot(self) -> bool {
        matches!(self, Self::Helm | Self::Armor | Self::Weapon)
    }
}

impl fmt::Display for CraftSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CraftSlot {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let norm = s.trim().to_ascii_lowercase().replace(['_', ' '], "-");
        match norm.as_str() {
            "helm" | "head" => Ok(Self::Helm),
            "boots" | "boot" => Ok(Self::Boots),
            "gloves" | "glove" => Ok(Self::Gloves),
            "belt" => Ok(Self::Belt),
            "shield" => Ok(Self::Shield),
            "armor" | "body" | "body-armor" => Ok(Self::Armor),
            "amulet" | "ammy" | "amu" => Ok(Self::Amulet),
            "ring" => Ok(Self::Ring),
            "weapon" | "wep" => Ok(Self::Weapon),
            _ => Err(format!(
                "unknown craft slot '{s}' (expected: helm, boots, gloves, belt, shield, armor, amulet, ring, weapon)"
            )),
        }
    }
}

/// One guaranteed (fixed) property on a crafted item recipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CraftFixedMod {
    /// `Properties.txt` property code (e.g. `"cast1"`, `"crush"`, `"lifesteal"`, `"hp"`).
    pub code: &'static str,
    /// Optional parameter string (usually `""`).
    pub param: &'static str,
    /// Minimum roll value.
    pub min: i32,
    /// Maximum roll value.
    pub max: i32,
    /// Short human-readable label (e.g. `"FCR"`, `"CB"`, `"LL"`, `"Life"`).
    pub label: &'static str,
    /// Whether to display a `%` sign after the value.
    pub is_pct: bool,
}

/// Static definition of one of the 36 D2R Horadric Cube crafting recipes.
#[derive(Debug, Clone, Copy)]
pub struct CraftRecipe {
    pub family: CraftFamily,
    pub slot: CraftSlot,
    pub name: &'static str,
    pub rune_code: &'static str,
    pub rune_name: &'static str,
    /// Normal, exceptional, and elite item codes accepted by this recipe.
    /// Empty for weapon recipes that accept an item type class instead.
    pub base_codes: &'static [&'static str],
    /// Item type code(s) for weapon recipes (e.g. `&["axe"]`, `&["rod"]`, `&["blun"]`, `&["spea", "jave"]`).
    pub weapon_types: &'static [&'static str],
    /// Human-readable description of accepted base item(s).
    pub base_label: &'static str,
    /// Guaranteed fixed properties of the recipe.
    pub fixed_mods: &'static [CraftFixedMod],
}

impl CraftRecipe {
    #[must_use]
    pub const fn gem_code(&self) -> &'static str {
        self.family.gem_code()
    }

    #[must_use]
    pub const fn gem_name(&self) -> &'static str {
        self.family.gem_name()
    }

    /// Whether an Act 2 mercenary can use this recipe.
    #[must_use]
    pub const fn is_merc_eligible(&self) -> bool {
        match self.slot {
            CraftSlot::Helm | CraftSlot::Armor => true,
            // Act 2 mercenaries can equip Spears (Safety Weapon), not Axes/Rods/Blunts.
            CraftSlot::Weapon => matches!(self.family, CraftFamily::Safety),
            _ => false,
        }
    }

    /// Canonical kebab-case TOML key for this recipe (e.g. `"caster-belt"`, `"hit-power-gloves"`).
    #[must_use]
    pub fn slug(&self) -> String {
        format!("{}-{}", self.family.slug(), self.slot.as_str())
    }

    /// Human-readable Horadric Cube formula.
    #[must_use]
    pub fn formula_label(&self) -> String {
        format!(
            "Magic {} + Jewel + {} + {}",
            self.base_label,
            self.rune_name,
            self.gem_name()
        )
    }
}

/// Built-in default minimum keep thresholds TOML (`presets/craft.toml`).
pub const BUILTIN_CRAFT_TOML: &str = include_str!("../presets/craft.toml");

/// Map a `CraftFixedMod` `Properties.txt` code to its canonical `craft.toml` key.
#[must_use]
pub fn fixed_mod_toml_key(code: &str) -> &'static str {
    match code {
        "cast1" => "fcr",
        "crush" => "cb",
        "deadly" => "ds",
        "openwounds" => "ow",
        "lifesteal" => "ll",
        "manasteal" => "ml",
        "block" => "block",
        "balance2" => "fhr",
        "move1" => "frw",
        "dmg%" => "ed",
        "ac%" => "edef",
        "str" => "str",
        "dex" => "dex",
        "vit" => "vit",
        "enr" => "enr",
        "hp" => "life",
        "mana" => "mana",
        "mana%" => "max_mana",
        "regen-mana" => "mana_regen",
        "mana-kill" => "maek",
        "res-fire" => "fr",
        "res-ltng" => "lr",
        "res-cold" => "cr",
        "res-pois" => "pr",
        "res-mag" => "magic_res",
        "red-dmg" => "dr",
        "red-mag" => "mdr",
        "regen" => "replenish",
        "dmg-to-mana" => "dtm",
        "thorns" => "atd",
        "knock" => "knockback",
        _ => "",
    }
}

/// Stat keys supported as random-affix / total-item minimum floors in `craft.toml`.
const STAT_FLOOR_KEYS: &[&str] = &[
    "fcr", "ias", "fhr", "frw", "cb", "ds", "ow", "ll", "block", "str", "dex", "vit", "enr",
    "life", "mana", "mf", "fr", "lr", "cr", "pr", "all_res", "skills", "dr", "mdr",
];

fn is_stat_floor_key(key: &str) -> bool {
    STAT_FLOOR_KEYS.contains(&key)
}

/// Per-recipe minimum fixed-mod and random-affix keep thresholds loaded from built-in + optional user `craft.toml`.
#[derive(Debug, Clone, Default)]
pub struct CraftThresholds {
    /// Map from recipe slug (e.g. `"caster-belt"`) to `(mod_key -> min_val)`.
    pub by_recipe: HashMap<String, HashMap<String, i32>>,
}

impl CraftThresholds {
    /// Parse and merge a TOML string into `self`, validating recipe slugs and mod keys.
    pub fn merge_toml(&mut self, content: &str, source_label: &str) -> Result<(), String> {
        let parsed: HashMap<String, HashMap<String, i32>> = toml::from_str(content)
            .map_err(|err| format!("failed to parse {source_label}: {err}"))?;
        for (raw_recipe, mods) in parsed {
            let slug = raw_recipe
                .trim()
                .to_ascii_lowercase()
                .replace(['_', ' '], "-");
            let Some(recipe) = ALL_CRAFT_RECIPES.iter().find(|r| r.slug() == slug) else {
                return Err(format!(
                    "{source_label}: unknown recipe table '[{raw_recipe}]' (expected e.g. [caster-belt], [blood-gloves])"
                ));
            };
            let entry = self.by_recipe.entry(slug).or_default();
            for (raw_key, val) in mods {
                let key = raw_key.trim().to_ascii_lowercase().replace('-', "_");
                let valid_fixed = recipe
                    .fixed_mods
                    .iter()
                    .any(|fm| fixed_mod_toml_key(fm.code) == key);
                if !valid_fixed && !is_stat_floor_key(&key) {
                    let mut allowed: Vec<&str> = recipe
                        .fixed_mods
                        .iter()
                        .map(|fm| fixed_mod_toml_key(fm.code))
                        .filter(|k| !k.is_empty())
                        .collect();
                    for &sk in STAT_FLOOR_KEYS {
                        if !allowed.contains(&sk) {
                            allowed.push(sk);
                        }
                    }
                    return Err(format!(
                        "{source_label}: unknown mod key '{raw_key}' for '[{raw_recipe}]' (valid keys: {})",
                        allowed.join(", ")
                    ));
                }
                entry.insert(key, val);
            }
        }
        Ok(())
    }

    /// Load built-in defaults (`presets/craft.toml`), optionally overlaid with a user `craft.toml`.
    pub fn load(user_path: Option<&Path>) -> Result<Self, String> {
        let mut out = Self::default();
        out.merge_toml(BUILTIN_CRAFT_TOML, "built-in craft.toml")?;
        if let Some(path) = user_path
            && path.is_file()
        {
            let content = fs::read_to_string(path)
                .map_err(|err| format!("failed to read '{}': {err}", path.display()))?;
            out.merge_toml(&content, &path.display().to_string())?;
        }
        Ok(out)
    }

    /// Effective minimum value to require for `fixed_mod` on `recipe`.
    #[must_use]
    pub fn min_for_mod(&self, recipe: &CraftRecipe, fixed_mod: &CraftFixedMod) -> i32 {
        let key = fixed_mod_toml_key(fixed_mod.code);
        if key.is_empty() {
            return fixed_mod.min;
        }
        let slug = recipe.slug();
        let Some(val) = self.by_recipe.get(&slug).and_then(|m| m.get(key)).copied() else {
            return fixed_mod.min;
        };
        if val <= fixed_mod.min {
            fixed_mod.min
        } else if val > fixed_mod.max && is_stat_floor_key(key) {
            // Threshold exceeds the fixed-mod max (e.g. fcr = 15 on Caster Amulet); keep the
            // fixed mod unconstrained so fixed + random affixes can combine, and enforce `val`
            // on the final item via `stats_meet_floors`.
            fixed_mod.min
        } else {
            val.min(fixed_mod.max)
        }
    }

    /// Return `true` if a synthesized candidate's total `stats` satisfy all configured
    /// random-affix / total-item stat floors for `recipe`.
    #[must_use]
    pub fn stats_meet_floors(&self, recipe: &CraftRecipe, stats: &engine::Stats) -> bool {
        let slug = recipe.slug();
        let Some(mods) = self.by_recipe.get(&slug) else {
            return true;
        };
        for (key, &min_val) in mods {
            if min_val <= 0 {
                continue;
            }
            let actual = match key.as_str() {
                "fcr" => stats.fcr,
                "ias" => stats.ias,
                "fhr" => stats.fhr,
                "frw" => stats.frw,
                "cb" => stats.cb,
                "ds" => stats.ds,
                "ow" => stats.ow,
                "ll" => stats.life_leech,
                "block" => stats.block_pct,
                "str" => stats.str_bonus,
                "dex" => stats.dex_bonus,
                "vit" => stats.vit,
                "enr" => stats.ene,
                "life" => stats.life,
                "mana" => stats.mana,
                "mf" => stats.mf,
                "fr" => stats.fr,
                "lr" => stats.lr,
                "cr" => stats.cr,
                "pr" => stats.pr,
                "all_res" => stats.fr.min(stats.lr).min(stats.cr).min(stats.pr),
                "skills" => stats.all_skills + stats.class_skills,
                "dr" => stats.dr_flat,
                "mdr" => stats.mdr,
                _ => continue,
            };
            if actual < min_val {
                return false;
            }
        }
        true
    }

    /// Return `true` if `stats` satisfies at least one active positive stat floor for `recipe`
    /// on a stat that `stats` actually provides (non-zero). Used to keep middle-tier affixes
    /// (e.g. `+20% FRW` when `frw = 20`) during affix-group pruning.
    #[must_use]
    pub fn stats_meet_any_nonzero_floor(
        &self,
        recipe: &CraftRecipe,
        stats: &engine::Stats,
    ) -> bool {
        let slug = recipe.slug();
        let Some(mods) = self.by_recipe.get(&slug) else {
            return false;
        };
        for (key, &min_val) in mods {
            if min_val <= 0 {
                continue;
            }
            let actual = match key.as_str() {
                "fcr" => stats.fcr,
                "ias" => stats.ias,
                "fhr" => stats.fhr,
                "frw" => stats.frw,
                "cb" => stats.cb,
                "ds" => stats.ds,
                "ow" => stats.ow,
                "ll" => stats.life_leech,
                "block" => stats.block_pct,
                "str" => stats.str_bonus,
                "dex" => stats.dex_bonus,
                "vit" => stats.vit,
                "enr" => stats.ene,
                "life" => stats.life,
                "mana" => stats.mana,
                "mf" => stats.mf,
                "fr" => stats.fr,
                "lr" => stats.lr,
                "cr" => stats.cr,
                "pr" => stats.pr,
                "all_res" => stats.fr.min(stats.lr).min(stats.cr).min(stats.pr),
                "skills" => stats.all_skills + stats.class_skills,
                "dr" => stats.dr_flat,
                "mdr" => stats.mdr,
                _ => continue,
            };
            if actual > 0 && actual >= min_val {
                return true;
            }
        }
        false
    }
}

const fn fm(
    code: &'static str,
    min: i32,
    max: i32,
    label: &'static str,
    is_pct: bool,
) -> CraftFixedMod {
    CraftFixedMod {
        code,
        param: "",
        min,
        max,
        label,
        is_pct,
    }
}

/// All 36 D2R Horadric Cube crafting recipes.
pub const ALL_CRAFT_RECIPES: &[CraftRecipe] = &[
    // =========================== BLOOD ===========================
    CraftRecipe {
        family: CraftFamily::Blood,
        slot: CraftSlot::Helm,
        name: "Blood Helm",
        rune_code: "r08",
        rune_name: "Ral",
        base_codes: &["hlm", "xlm", "ulm"],
        weapon_types: &[],
        base_label: "Helm/Casque/Armet",
        fixed_mods: &[
            fm("deadly", 5, 10, "DS", true),
            fm("lifesteal", 1, 3, "LL", true),
            fm("hp", 10, 20, "Life", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Blood,
        slot: CraftSlot::Boots,
        name: "Blood Boots",
        rune_code: "r05",
        rune_name: "Eth",
        base_codes: &["tbt", "xtb", "utb"],
        weapon_types: &[],
        base_label: "Light Plated/Battle/Mirrored Boots",
        fixed_mods: &[
            fm("regen", 5, 10, "Replenish Life", false),
            fm("lifesteal", 1, 3, "LL", true),
            fm("hp", 10, 20, "Life", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Blood,
        slot: CraftSlot::Gloves,
        name: "Blood Gloves",
        rune_code: "r04",
        rune_name: "Nef",
        base_codes: &["vgl", "xvg", "uvg"],
        weapon_types: &[],
        base_label: "Heavy/Sharkskin/Vampirebone Gloves",
        fixed_mods: &[
            fm("crush", 5, 10, "CB", true),
            fm("lifesteal", 1, 3, "LL", true),
            fm("hp", 10, 20, "Life", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Blood,
        slot: CraftSlot::Belt,
        name: "Blood Belt",
        rune_code: "r07",
        rune_name: "Tal",
        base_codes: &["mbl", "zmb", "umc"],
        weapon_types: &[],
        base_label: "Belt/Mesh Belt/Mithril Coil",
        fixed_mods: &[
            fm("openwounds", 5, 10, "OW", true),
            fm("lifesteal", 1, 3, "LL", true),
            fm("hp", 10, 20, "Life", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Blood,
        slot: CraftSlot::Shield,
        name: "Blood Shield",
        rune_code: "r06",
        rune_name: "Ith",
        base_codes: &["spk", "xpk", "upk"],
        weapon_types: &[],
        base_label: "Spiked/Barbed/Blade Barrier",
        fixed_mods: &[
            fm("thorns", 4, 7, "ATD", false),
            fm("lifesteal", 1, 3, "LL", true),
            fm("hp", 10, 20, "Life", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Blood,
        slot: CraftSlot::Armor,
        name: "Blood Body",
        rune_code: "r10",
        rune_name: "Thul",
        base_codes: &["plt", "xlt", "ult"],
        weapon_types: &[],
        base_label: "Plate Mail/Templar Coat/Hellforge Plate",
        fixed_mods: &[
            fm("lifesteal", 1, 3, "LL", true),
            fm("hp", 10, 20, "Life", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Blood,
        slot: CraftSlot::Amulet,
        name: "Blood Amulet",
        rune_code: "r11",
        rune_name: "Amn",
        base_codes: &["amu"],
        weapon_types: &[],
        base_label: "Amulet",
        fixed_mods: &[
            fm("move1", 5, 10, "FRW", true),
            fm("lifesteal", 1, 4, "LL", true),
            fm("hp", 10, 20, "Life", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Blood,
        slot: CraftSlot::Ring,
        name: "Blood Ring",
        rune_code: "r12",
        rune_name: "Sol",
        base_codes: &["rin"],
        weapon_types: &[],
        base_label: "Ring",
        fixed_mods: &[
            fm("str", 1, 5, "Str", false),
            fm("lifesteal", 1, 3, "LL", true),
            fm("hp", 10, 20, "Life", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Blood,
        slot: CraftSlot::Weapon,
        name: "Blood Weapon",
        rune_code: "r09",
        rune_name: "Ort",
        base_codes: &[],
        weapon_types: &["axe"],
        base_label: "Axe",
        fixed_mods: &[
            fm("dmg%", 30, 60, "ED", true),
            fm("lifesteal", 1, 4, "LL", true),
            fm("hp", 10, 20, "Life", false),
        ],
    },
    // =========================== CASTER ===========================
    CraftRecipe {
        family: CraftFamily::Caster,
        slot: CraftSlot::Helm,
        name: "Caster Mask",
        rune_code: "r04",
        rune_name: "Nef",
        base_codes: &["msk", "xsk", "usk"],
        weapon_types: &[],
        base_label: "Mask/Death Mask/Demonhead",
        fixed_mods: &[
            fm("manasteal", 1, 4, "ML", true),
            fm("regen-mana", 4, 10, "Mana Regen", true),
            fm("mana", 10, 20, "Mana", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Caster,
        slot: CraftSlot::Boots,
        name: "Caster Boots",
        rune_code: "r10",
        rune_name: "Thul",
        base_codes: &["lbt", "xlb", "ulb"],
        weapon_types: &[],
        base_label: "Boots/Demonhide/Wyrmhide Boots",
        fixed_mods: &[
            fm("mana%", 2, 5, "Max Mana", true),
            fm("regen-mana", 4, 10, "Mana Regen", true),
            fm("mana", 10, 20, "Mana", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Caster,
        slot: CraftSlot::Gloves,
        name: "Caster Gloves",
        rune_code: "r09",
        rune_name: "Ort",
        base_codes: &["lgl", "xlg", "ulg"],
        weapon_types: &[],
        base_label: "Leather/Demonhide/Bramble Mitts",
        fixed_mods: &[
            fm("mana-kill", 1, 3, "MAEK", false),
            fm("regen-mana", 4, 10, "Mana Regen", true),
            fm("mana", 10, 20, "Mana", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Caster,
        slot: CraftSlot::Belt,
        name: "Caster Belt",
        rune_code: "r06",
        rune_name: "Ith",
        base_codes: &["vbl", "zvb", "uvc"],
        weapon_types: &[],
        base_label: "Light/Sharkskin/Vampirefang Belt",
        fixed_mods: &[
            fm("cast1", 5, 10, "FCR", true),
            fm("regen-mana", 4, 10, "Mana Regen", true),
            fm("mana", 10, 20, "Mana", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Caster,
        slot: CraftSlot::Shield,
        name: "Caster Shield",
        rune_code: "r05",
        rune_name: "Eth",
        base_codes: &["sml", "xml", "uml"],
        weapon_types: &[],
        base_label: "Small/Round Shield/Luna",
        fixed_mods: &[
            fm("block", 5, 10, "Block", true),
            fm("regen-mana", 4, 10, "Mana Regen", true),
            fm("mana", 10, 20, "Mana", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Caster,
        slot: CraftSlot::Armor,
        name: "Caster Body",
        rune_code: "r07",
        rune_name: "Tal",
        base_codes: &["ltp", "xtp", "utp"],
        weapon_types: &[],
        base_label: "Light/Mage/Archon Plate",
        fixed_mods: &[
            fm("mana-kill", 1, 3, "MAEK", false),
            fm("regen-mana", 4, 10, "Mana Regen", true),
            fm("mana", 10, 20, "Mana", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Caster,
        slot: CraftSlot::Amulet,
        name: "Caster Amulet",
        rune_code: "r08",
        rune_name: "Ral",
        base_codes: &["amu"],
        weapon_types: &[],
        base_label: "Amulet",
        fixed_mods: &[
            fm("cast1", 5, 10, "FCR", true),
            fm("regen-mana", 4, 10, "Mana Regen", true),
            fm("mana", 10, 20, "Mana", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Caster,
        slot: CraftSlot::Ring,
        name: "Caster Ring",
        rune_code: "r11",
        rune_name: "Amn",
        base_codes: &["rin"],
        weapon_types: &[],
        base_label: "Ring",
        fixed_mods: &[
            fm("enr", 1, 5, "Energy", false),
            fm("regen-mana", 4, 10, "Mana Regen", true),
            fm("mana", 10, 20, "Mana", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Caster,
        slot: CraftSlot::Weapon,
        name: "Caster Weapon",
        rune_code: "r03",
        rune_name: "Tir",
        base_codes: &[],
        weapon_types: &["rod"],
        base_label: "Rod (Scepter/Wand/Staff)",
        fixed_mods: &[
            fm("mana%", 1, 5, "Max Mana", true),
            fm("regen-mana", 4, 10, "Mana Regen", true),
            fm("mana", 10, 20, "Mana", false),
        ],
    },
    // =========================== HIT POWER ===========================
    CraftRecipe {
        family: CraftFamily::HitPower,
        slot: CraftSlot::Helm,
        name: "Hit Power Helm",
        rune_code: "r06",
        rune_name: "Ith",
        base_codes: &["fhl", "xhl", "uhl"],
        weapon_types: &[],
        base_label: "Full Helm/Basinet/Giant Conch",
        fixed_mods: &[fm("thorns", 3, 7, "ATD", false)],
    },
    CraftRecipe {
        family: CraftFamily::HitPower,
        slot: CraftSlot::Boots,
        name: "Hit Power Boots",
        rune_code: "r08",
        rune_name: "Ral",
        base_codes: &["mbt", "xmb", "umb"],
        weapon_types: &[],
        base_label: "Chain/Mesh/Boneweave Boots",
        fixed_mods: &[fm("thorns", 3, 7, "ATD", false)],
    },
    CraftRecipe {
        family: CraftFamily::HitPower,
        slot: CraftSlot::Gloves,
        name: "Hit Power Gloves",
        rune_code: "r09",
        rune_name: "Ort",
        base_codes: &["mgl", "xmg", "umg"],
        weapon_types: &[],
        base_label: "Chain Gloves/Heavy Bracers/Vambraces",
        fixed_mods: &[
            fm("knock", 1, 1, "Knockback", false),
            fm("thorns", 3, 7, "ATD", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::HitPower,
        slot: CraftSlot::Belt,
        name: "Hit Power Belt",
        rune_code: "r07",
        rune_name: "Tal",
        base_codes: &["tbl", "ztb", "utc"],
        weapon_types: &[],
        base_label: "Heavy/Battle/Troll Belt",
        fixed_mods: &[
            fm("dmg-to-mana", 5, 10, "DTM", true),
            fm("thorns", 3, 7, "ATD", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::HitPower,
        slot: CraftSlot::Shield,
        name: "Hit Power Shield",
        rune_code: "r05",
        rune_name: "Eth",
        base_codes: &["gts", "xts", "uts"],
        weapon_types: &[],
        base_label: "Gothic/Ancient Shield/Ward",
        fixed_mods: &[
            fm("block", 5, 10, "Block", true),
            fm("thorns", 3, 10, "ATD", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::HitPower,
        slot: CraftSlot::Armor,
        name: "Hit Power Body",
        rune_code: "r04",
        rune_name: "Nef",
        base_codes: &["fld", "xld", "uld"],
        weapon_types: &[],
        base_label: "Field Plate/Sharktooth/Kraken Shell",
        fixed_mods: &[
            fm("balance2", 10, 20, "FHR", true),
            fm("thorns", 3, 7, "ATD", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::HitPower,
        slot: CraftSlot::Amulet,
        name: "Hit Power Amulet",
        rune_code: "r10",
        rune_name: "Thul",
        base_codes: &["amu"],
        weapon_types: &[],
        base_label: "Amulet",
        fixed_mods: &[fm("thorns", 3, 10, "ATD", false)],
    },
    CraftRecipe {
        family: CraftFamily::HitPower,
        slot: CraftSlot::Ring,
        name: "Hit Power Ring",
        rune_code: "r11",
        rune_name: "Amn",
        base_codes: &["rin"],
        weapon_types: &[],
        base_label: "Ring",
        fixed_mods: &[
            fm("dex", 1, 5, "Dex", false),
            fm("thorns", 3, 6, "ATD", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::HitPower,
        slot: CraftSlot::Weapon,
        name: "Hit Power Weapon",
        rune_code: "r03",
        rune_name: "Tir",
        base_codes: &[],
        weapon_types: &["blun"],
        base_label: "Blunt",
        fixed_mods: &[
            fm("dmg%", 35, 60, "ED", true),
            fm("thorns", 3, 7, "ATD", false),
        ],
    },
    // =========================== SAFETY ===========================
    CraftRecipe {
        family: CraftFamily::Safety,
        slot: CraftSlot::Helm,
        name: "Safety Helm",
        rune_code: "r06",
        rune_name: "Ith",
        base_codes: &["crn", "xrn", "urn"],
        weapon_types: &[],
        base_label: "Crown/Grand Crown/Corona",
        fixed_mods: &[
            fm("ac%", 10, 30, "EDef", true),
            fm("res-ltng", 5, 10, "LR", true),
            fm("red-dmg", 1, 4, "DR", false),
            fm("red-mag", 1, 2, "MDR", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Safety,
        slot: CraftSlot::Boots,
        name: "Safety Boots",
        rune_code: "r09",
        rune_name: "Ort",
        base_codes: &["hbt", "xhb", "uhb"],
        weapon_types: &[],
        base_label: "Greaves/War Boots/Myrmidon Greaves",
        fixed_mods: &[
            fm("ac%", 10, 30, "EDef", true),
            fm("res-fire", 5, 10, "FR", true),
            fm("red-dmg", 1, 4, "DR", false),
            fm("red-mag", 1, 2, "MDR", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Safety,
        slot: CraftSlot::Gloves,
        name: "Safety Gloves",
        rune_code: "r08",
        rune_name: "Ral",
        base_codes: &["hgl", "xhg", "uhg"],
        weapon_types: &[],
        base_label: "Gauntlets/War/Ogre Gauntlets",
        fixed_mods: &[
            fm("ac%", 10, 30, "EDef", true),
            fm("res-cold", 5, 10, "CR", true),
            fm("red-dmg", 1, 4, "DR", false),
            fm("red-mag", 1, 2, "MDR", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Safety,
        slot: CraftSlot::Belt,
        name: "Safety Belt",
        rune_code: "r07",
        rune_name: "Tal",
        base_codes: &["lbl", "zlb", "ulc"],
        weapon_types: &[],
        base_label: "Sash/Demonhide/Spiderweb Sash",
        fixed_mods: &[
            fm("ac%", 10, 30, "EDef", true),
            fm("res-pois", 5, 10, "PR", true),
            fm("red-dmg", 1, 4, "DR", false),
            fm("red-mag", 1, 2, "MDR", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Safety,
        slot: CraftSlot::Shield,
        name: "Safety Shield",
        rune_code: "r04",
        rune_name: "Nef",
        base_codes: &["kit", "xit", "uit"],
        weapon_types: &[],
        base_label: "Kite/Dragon Shield/Monarch",
        fixed_mods: &[
            fm("ac%", 10, 30, "EDef", true),
            fm("res-mag", 5, 10, "Magic Res", true),
            fm("red-dmg", 1, 4, "DR", false),
            fm("red-mag", 1, 2, "MDR", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Safety,
        slot: CraftSlot::Armor,
        name: "Safety Body",
        rune_code: "r05",
        rune_name: "Eth",
        base_codes: &["brs", "xrs", "urs"],
        weapon_types: &[],
        base_label: "Breast Plate/Cuirass/Great Hauberk",
        fixed_mods: &[
            fm("ac%", 10, 100, "EDef", true),
            fm("red-dmg", 1, 4, "DR", false),
            fm("red-mag", 1, 2, "MDR", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Safety,
        slot: CraftSlot::Amulet,
        name: "Safety Amulet",
        rune_code: "r10",
        rune_name: "Thul",
        base_codes: &["amu"],
        weapon_types: &[],
        base_label: "Amulet",
        fixed_mods: &[
            fm("block", 1, 10, "Block", true),
            fm("red-dmg", 1, 4, "DR", false),
            fm("red-mag", 1, 2, "MDR", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Safety,
        slot: CraftSlot::Ring,
        name: "Safety Ring",
        rune_code: "r11",
        rune_name: "Amn",
        base_codes: &["rin"],
        weapon_types: &[],
        base_label: "Ring",
        fixed_mods: &[
            fm("vit", 1, 5, "Vit", false),
            fm("red-dmg", 1, 4, "DR", false),
            fm("red-mag", 1, 2, "MDR", false),
        ],
    },
    CraftRecipe {
        family: CraftFamily::Safety,
        slot: CraftSlot::Weapon,
        name: "Safety Weapon",
        rune_code: "r12",
        rune_name: "Sol",
        base_codes: &[],
        weapon_types: &["spea", "jave"],
        base_label: "Spear/Javelin",
        fixed_mods: &[
            fm("ac%", 5, 10, "EDef", true),
            fm("red-dmg", 1, 4, "DR", false),
            fm("red-mag", 1, 2, "MDR", false),
        ],
    },
];

/// Owned crafting materials scanned across characters and shared stash.
#[derive(Debug, Clone, Default)]
pub struct OwnedCraftMats {
    /// Count of owned runes by lowercase code (`"r03"`..`"r12"`).
    pub runes: HashMap<String, usize>,
    /// Count of owned perfect gems by lowercase code (`"gpr"`, `"gpv"`, `"gpb"`, `"gpg"`).
    pub pgems: HashMap<String, usize>,
    /// Count of all owned gem tiers by lowercase code (for cube-up calculations).
    pub gems: HashMap<String, usize>,
    /// Count of owned unequipped non-unique jewels (`"jew"`).
    pub jewels: usize,
}

impl OwnedCraftMats {
    /// Scan `primary_char`, `extra_chars`, and `stashes` for owned crafting materials,
    /// omitting inventory items of characters matched by `exclude_equipped`.
    #[must_use]
    pub fn scan(
        primary_char: &D2SStruct,
        extra_chars: &[D2SStruct],
        stashes: &[SharedStash],
        resolver: GameDataResolver<'_>,
        exclude_equipped: &[String],
        is_merc: bool,
    ) -> Self {
        let mut mats = Self::default();
        let ver_resolver = resolver.for_version(primary_char.version.or_default_d2r());
        let pool_entries = if is_merc {
            collect_merc_pool_items(
                primary_char,
                extra_chars,
                stashes,
                ver_resolver,
                exclude_equipped,
            )
        } else {
            collect_pool_items_excluding(
                Some(primary_char),
                extra_chars,
                stashes,
                ver_resolver,
                false,
                exclude_equipped,
            )
        };
        for entry in pool_entries {
            if matches!(
                entry.item.location,
                ItemLocation::Equipped | ItemLocation::Socket
            ) {
                continue;
            }
            let code = entry.item.code_str().trim().to_ascii_lowercase();
            let item_code = d2savior_core::models::ItemCode::from_str_normalized(&code);
            if d2savior_core::constants::is_gem_code(item_code) {
                *mats.gems.entry(code.clone()).or_insert(0) += entry.stack_count;
            }
            match code.as_str() {
                "r03" | "r04" | "r05" | "r06" | "r07" | "r08" | "r09" | "r10" | "r11" | "r12" => {
                    *mats.runes.entry(code).or_insert(0) += entry.stack_count;
                }
                "gpr" | "gpv" | "gpb" | "gpg" => {
                    *mats.pgems.entry(code).or_insert(0) += entry.stack_count;
                }
                "jew" => {
                    // Exclude unique jewels (Rainbow Facets) from crafting fodder.
                    if entry.item.quality(Some(entry.resolver.data())) != ItemQuality::Unique {
                        mats.jewels += entry.stack_count;
                    }
                }
                _ => {}
            }
        }
        mats
    }

    /// Number of gems of `target_code` obtainable by cubing lower tiers 3:1.
    #[must_use]
    pub fn gem_count_with_cube_up(&self, target_code: &str) -> usize {
        crate::cube::cube_up_gem_count(&self.gems, target_code)
    }

    /// Number of crafts of `recipe` that can be performed right now with owned materials
    /// (including lower-tier gems cubed 3:1 to perfect gems).
    #[must_use]
    pub fn crafts_available(&self, recipe: &CraftRecipe) -> usize {
        let r = self.runes.get(recipe.rune_code).copied().unwrap_or(0);
        let g = self.gem_count_with_cube_up(recipe.gem_code());
        r.min(g).min(self.jewels)
    }

    /// Human-readable material availability summary for `recipe`.
    #[must_use]
    pub fn format_recipe_status(&self, recipe: &CraftRecipe) -> String {
        let r = self.runes.get(recipe.rune_code).copied().unwrap_or(0);
        let g_direct = self.pgems.get(recipe.gem_code()).copied().unwrap_or(0);
        let g_total = self.gem_count_with_cube_up(recipe.gem_code());
        let j = self.jewels;
        let avail = r.min(g_total).min(j);
        let gem_part = if g_total > g_direct {
            format!(
                "{g_direct}x {} (+{} via cube)",
                recipe.gem_name(),
                g_total - g_direct
            )
        } else {
            format!("{g_direct}x {}", recipe.gem_name())
        };
        format!(
            "owned: {avail} craft{} ({}x {}, {gem_part}, {}x Jewel)",
            if avail == 1 { "" } else { "s" },
            r,
            recipe.rune_name,
            j
        )
    }
}

/// Representative base items to evaluate for a crafting recipe.
///
/// In normal mode, returns distinct equippable base tiers (`levelreq <= char_level`) for the recipe.
/// In theoretical mode, returns the highest-tier base (with Str/Dex ignored downstream).
/// `char_class_code` is the 3-letter D2R class code (`"sor"`, `"pal"`, etc.) or `None` for mercs;
/// class-specific weapon bases (e.g. Amazon spears/javelins) are excluded unless matching.
#[must_use]
pub fn resolve_recipe_bases<'a>(
    recipe: &CraftRecipe,
    resolver: &GameDataResolver<'a>,
    char_level: i32,
    theoretical: bool,
    is_merc: bool,
    char_class_code: Option<&str>,
) -> Vec<&'a ItemTypeInfo> {
    if !recipe.base_codes.is_empty() {
        let mut bases: Vec<&'a ItemTypeInfo> = recipe
            .base_codes
            .iter()
            .filter_map(|code| resolver.get_item(*code))
            .filter(|info| info.levelreq <= char_level)
            .collect();
        if bases.is_empty() {
            return bases;
        }
        if theoretical {
            // Best tier (highest level / defense / belt rows).
            if let Some(best) = bases.pop() {
                return vec![best];
            }
        }
        // For rings/amulets there is only 1 base.
        if bases.len() <= 1 {
            return bases;
        }
        // For belts, skip 2/3-row normal belts whenever a 4-row tier is equippable.
        if recipe.slot == CraftSlot::Belt && bases.iter().any(|b| b.belt_rows >= 4) {
            bases.retain(|b| b.belt_rows >= 4);
        }
        return bases;
    }

    // Weapon recipes: select representative spawnable bases matching weapon_types.
    let mut candidates: Vec<&'a ItemTypeInfo> = resolver
        .all_items()
        .values()
        .filter(|info| {
            let class_ok = resolver
                .item_type_class(&info.item_class)
                .is_none_or(|req_cls| !is_merc && char_class_code == Some(req_cls));
            info.item_type == "weapon"
                && info.spawnable
                && !info.code.is_empty()
                && info.levelreq <= char_level
                && class_ok
                && (!is_merc || resolver.is_descendant(&info.item_class, "spea"))
                && recipe.weapon_types.iter().any(|wt| {
                    info.item_class.eq_ignore_ascii_case(wt)
                        || resolver.is_descendant(&info.item_class, wt)
                })
        })
        .collect();

    // Deduplicate by item code (aliases may map to the same ItemTypeInfo).
    candidates.sort_by(|a, b| a.code.cmp(&b.code));
    candidates.dedup_by(|a, b| a.code == b.code);

    if candidates.is_empty() {
        return Vec::new();
    }

    // Rank by average weapon damage (for melee/merc) or lowest reqs (for caster rods).
    if recipe.family == CraftFamily::Caster {
        // Pick lowest-req 1H rod (wand/scepter) for caster weapon.
        candidates.sort_by_key(|i| {
            (
                i.two_handed,
                i.reqstr + i.reqdex,
                -i.magic_lvl,
                i.code.clone(),
            )
        });
        candidates.truncate(if theoretical { 1 } else { 2 });
        return candidates;
    }

    // For melee/merc weapons (Blood Axe, Hit Power Blunt, Safety Spear):
    // Keep top 2 bases by DPS proxy (avg_dmg / speed_factor), preferring 1H for characters (unless merc).
    let score_wep = |info: &ItemTypeInfo| -> i32 {
        let (min_d, max_d) = if info.two_handed || is_merc {
            if info.two_hand_maxdam > 0 {
                (info.two_hand_mindam, info.two_hand_maxdam)
            } else {
                (info.mindam, info.maxdam)
            }
        } else {
            (info.mindam, info.maxdam)
        };
        let avg = min_d + max_d;
        // Faster (more negative) WSM is better.
        avg * 10 - info.speed * 4
    };

    if is_merc {
        candidates.retain(|i| i.two_handed || i.two_hand_maxdam > 0);
    } else {
        // Prefer 1-handed melee weapons for Paladin/Sorc if available.
        let has_1h = candidates.iter().any(|i| !i.two_handed);
        if has_1h {
            candidates.retain(|i| !i.two_handed);
        }
    }

    candidates.sort_by(|a, b| {
        score_wep(b)
            .cmp(&score_wep(a))
            .then_with(|| a.reqstr.cmp(&b.reqstr))
            .then_with(|| a.code.cmp(&b.code))
    });
    candidates.truncate(if theoretical { 1 } else { 2 });
    candidates
}
