//! TSV/JSON table loaders, [`DataSource`] abstraction, and versioned [`GameData`] store.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use thiserror::Error;

use crate::constants::SET_ITEM_NAMES;
use crate::enums::{SkillId, StatId};
use crate::models::{
    GemInfo, GemMod, HirelingInfo, HirelingLevelInfo, ItemCode, ItemMetaData, ItemMetaDataManager,
    ItemTypeInfo, MagicAffixInfo, MaxSocketSpec, PropertyField, PropertyInfo, PropertyMetaData,
    PropertyMetaDataItem, PropertySlot, RuneWordInfo, SetBonusMod, SetInfo, SetItemInfo, StatInfo,
    UniqueItemInfo, VersionData,
};
use crate::versions::SaveVersion;

/// Errors returned while loading Diablo II game data tables or localization JSON.
#[derive(Debug, Error)]
pub enum DataError {
    #[error("required data file not found: {}", path.display())]
    MissingFile { path: PathBuf },
    #[error("failed to read data file '{}': {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse JSON data file '{}': {source}", path.display())]
    Json {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
}

/// Abstract read-only source of Diablo II game data files (disk or embedded).
pub trait DataSource {
    /// Read a relative path (e.g. `"d2r/ItemStatCost.txt"`) as UTF-8 text (BOM stripped).
    fn read_file(&self, rel_path: &str) -> Result<Cow<'_, str>, DataError>;

    /// Return `true` if `rel_path` exists in this data source.
    fn exists(&self, rel_path: &str) -> bool;
}

/// Filesystem-backed [`DataSource`] rooted at a data directory (e.g. `--data-dir`).
#[derive(Debug, Clone)]
pub struct FsDataSource {
    root: PathBuf,
}

impl FsDataSource {
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }
}

impl DataSource for FsDataSource {
    fn read_file(&self, rel_path: &str) -> Result<Cow<'_, str>, DataError> {
        let full = self.root.join(rel_path);
        if !full.is_file() {
            return Err(DataError::MissingFile { path: full });
        }
        let bytes = fs::read(&full).map_err(|source| DataError::Io { path: full, source })?;
        let mut text = match String::from_utf8(bytes) {
            Ok(s) => s,
            Err(err) => String::from_utf8_lossy(&err.into_bytes()).into_owned(),
        };
        if text.starts_with('\u{feff}') {
            text.drain(..'\u{feff}'.len_utf8());
        }
        Ok(Cow::Owned(text))
    }

    fn exists(&self, rel_path: &str) -> bool {
        self.root.join(rel_path).is_file()
    }
}

/// Embedded [`DataSource`] compiled into the binary when `--features embed-data` is enabled.
#[cfg(feature = "embed-data")]
#[derive(Debug, Clone, Copy, Default)]
pub struct EmbeddedDataSource;

#[cfg(feature = "embed-data")]
static EMBEDDED_DATA_DIR: include_dir::Dir<'_> =
    include_dir::include_dir!("$CARGO_MANIFEST_DIR/../../data");

#[cfg(feature = "embed-data")]
impl DataSource for EmbeddedDataSource {
    fn read_file(&self, rel_path: &str) -> Result<Cow<'_, str>, DataError> {
        let file = EMBEDDED_DATA_DIR
            .get_file(rel_path)
            .ok_or_else(|| DataError::MissingFile {
                path: PathBuf::from(rel_path),
            })?;
        let raw = match file.contents_utf8() {
            Some(s) => Cow::Borrowed(s),
            None => Cow::Owned(String::from_utf8_lossy(file.contents()).into_owned()),
        };
        Ok(match raw {
            Cow::Borrowed(s) => Cow::Borrowed(s.strip_prefix('\u{feff}').unwrap_or(s)),
            Cow::Owned(mut s) => {
                if s.starts_with('\u{feff}') {
                    s.drain(..'\u{feff}'.len_utf8());
                }
                Cow::Owned(s)
            }
        })
    }

    fn exists(&self, rel_path: &str) -> bool {
        EMBEDDED_DATA_DIR.get_file(rel_path).is_some()
    }
}

/// Single row from a tab-separated Diablo II game table, borrowing cells directly from the file.
pub struct TsvRow<'a> {
    pub index: usize,
    col_map: &'a HashMap<String, usize>,
    parts: Vec<&'a str>,
    strip_cells: bool,
}

impl<'a> TsvRow<'a> {
    #[must_use]
    pub fn get(&self, col_name: &str) -> &'a str {
        let key = col_name.trim().to_ascii_lowercase();
        let Some(&idx) = self.col_map.get(&key) else {
            return "";
        };
        let Some(&val) = self.parts.get(idx) else {
            return "";
        };
        if self.strip_cells { val.trim() } else { val }
    }

    #[must_use]
    pub fn get_int(&self, col_name: &str, default: i32) -> i32 {
        let raw = self.get(col_name).trim();
        if raw.is_empty() {
            return default;
        }
        parse_int_i64(raw)
            .and_then(|v| i32::try_from(v).ok())
            .unwrap_or(default)
    }

    #[must_use]
    pub fn get_u64(&self, col_name: &str, default: u64) -> u64 {
        let raw = self.get(col_name).trim();
        if raw.is_empty() {
            return default;
        }
        parse_int_i64(raw)
            .and_then(|v| u64::try_from(v).ok())
            .unwrap_or(default)
    }

    #[must_use]
    pub fn get_i64(&self, col_name: &str, default: i64) -> i64 {
        let raw = self.get(col_name).trim();
        if raw.is_empty() {
            return default;
        }
        parse_int_i64(raw).unwrap_or(default)
    }

    #[must_use]
    pub fn get_u16(&self, col_name: &str, default: u16) -> u16 {
        let raw = self.get(col_name).trim();
        if raw.is_empty() {
            return default;
        }
        parse_int_i64(raw)
            .and_then(|v| u16::try_from(v).ok())
            .unwrap_or(default)
    }

    #[must_use]
    pub fn get_u8(&self, col_name: &str, default: u8) -> u8 {
        let raw = self.get(col_name).trim();
        if raw.is_empty() {
            return default;
        }
        parse_int_i64(raw)
            .and_then(|v| u8::try_from(v).ok())
            .unwrap_or(default)
    }

    #[must_use]
    pub fn get_bool(&self, col_name: &str) -> bool {
        self.get(col_name).trim() == "1"
    }
}

fn parse_int_i64(raw: &str) -> Option<i64> {
    raw.strip_prefix("0x")
        .or_else(|| raw.strip_prefix("0X"))
        .map_or_else(
            || raw.parse::<i64>().ok(),
            |hex| i64::from_str_radix(hex, 16).ok(),
        )
}

/// Zero-copy tab-separated reader matching Diablo II `.txt` table conventions.
pub struct TsvTable<'a> {
    col_map: HashMap<String, usize>,
    data_lines: Vec<&'a str>,
    skip_expansion: bool,
    strip_cells: bool,
}

impl<'a> TsvTable<'a> {
    #[must_use]
    pub fn parse(
        content: &'a str,
        skip_expansion: bool,
        strip_cells: bool,
        header_prefix: Option<&str>,
    ) -> Self {
        let lines: Vec<&'a str> = content.lines().collect();
        if lines.is_empty() {
            return Self {
                col_map: HashMap::new(),
                data_lines: Vec::new(),
                skip_expansion,
                strip_cells,
            };
        }

        let header_idx = match header_prefix {
            Some(prefix) => {
                let Some(found) = lines.iter().position(|l| l.trim().starts_with(prefix)) else {
                    return Self {
                        col_map: HashMap::new(),
                        data_lines: Vec::new(),
                        skip_expansion,
                        strip_cells,
                    };
                };
                found
            }
            None => 0,
        };

        let col_map: HashMap<String, usize> = lines[header_idx]
            .trim_end_matches(['\r', '\n'])
            .split('\t')
            .enumerate()
            .map(|(i, col)| (col.trim().to_ascii_lowercase(), i))
            .collect();

        Self {
            col_map,
            data_lines: lines[header_idx + 1..].to_vec(),
            skip_expansion,
            strip_cells,
        }
    }

    #[must_use]
    pub fn has_columns(&self, names: &[&str]) -> bool {
        names
            .iter()
            .all(|name| self.col_map.contains_key(&name.trim().to_ascii_lowercase()))
    }

    pub fn rows(&self) -> impl Iterator<Item = TsvRow<'_>> {
        self.data_lines
            .iter()
            .enumerate()
            .filter_map(|(idx, &line)| {
                let raw_line = line.trim_end_matches(['\r', '\n']);
                let stripped = raw_line.trim();
                if stripped.is_empty() || stripped.starts_with('*') {
                    return None;
                }
                if self.skip_expansion && stripped.starts_with("Expansion") {
                    return None;
                }
                Some(TsvRow {
                    index: idx,
                    col_map: &self.col_map,
                    parts: raw_line.split('\t').collect(),
                    strip_cells: self.strip_cells,
                })
            })
    }
}

#[derive(Debug, Deserialize)]
struct JsonNameEntry {
    #[serde(default)]
    id: u16,
    #[serde(rename = "Key", default)]
    key: String,
    #[serde(rename = "enUS", default)]
    en_us: String,
}

fn parse_json_by_key(
    content: &str,
    path: &str,
) -> Result<HashMap<String, JsonNameEntry>, DataError> {
    let entries: Vec<JsonNameEntry> =
        serde_json::from_str(content).map_err(|source| DataError::Json {
            path: PathBuf::from(path),
            source,
        })?;
    let mut map = HashMap::with_capacity(entries.len());
    for entry in entries {
        if !entry.key.is_empty() {
            map.insert(entry.key.clone(), entry);
        }
    }
    Ok(map)
}

fn read_overlay<'a>(
    source: &'a dyn DataSource,
    overlays: &[&str],
    rel_file: &str,
) -> Result<(String, Cow<'a, str>), DataError> {
    for prefix in overlays {
        let candidate = if prefix.is_empty() {
            rel_file.to_owned()
        } else {
            format!("{prefix}/{rel_file}")
        };
        match source.read_file(&candidate) {
            Ok(content) => return Ok((candidate, content)),
            Err(DataError::MissingFile { .. }) => continue,
            Err(err) => return Err(err),
        }
    }
    Err(DataError::MissingFile {
        path: PathBuf::from(format!("{rel_file} (overlays: {overlays:?})")),
    })
}

fn bodyloc_id(code: &str) -> u8 {
    match code {
        "head" => 1,
        "neck" => 2,
        "tors" => 3,
        "rarm" => 4,
        "larm" => 5,
        "rrin" => 6,
        "lrin" => 7,
        "belt" => 8,
        "feet" => 9,
        "glov" => 10,
        _ => 0,
    }
}

fn belt_rows_for_col(val: i32) -> u8 {
    match val {
        0 | 5 => 3,
        1 | 4 => 2,
        3 | 6 => 4,
        _ => 0,
    }
}

fn load_itemstatcost(content: &str) -> (HashMap<StatId, StatInfo>, HashMap<String, StatId>) {
    let mut stats = HashMap::new();
    let mut stats_by_name = HashMap::new();

    for row in TsvTable::parse(content, true, true, None).rows() {
        let raw_id = row.get_int("*ID", -1);
        let Ok(id_u16) = u16::try_from(raw_id) else {
            continue;
        };
        let stat_id = StatId(id_u16);
        let stat_name = row.get("Stat").to_owned();
        let stat = StatInfo {
            stat_id: id_u16,
            stat_name: stat_name.clone(),
            send_bits: row.get_u8("Send Bits", 0),
            send_param_bits: row.get_u8("Send Param Bits", 0),
            save_bits: row.get_u8("Save Bits", 0),
            save_add: row.get_int("Save Add", 0),
            save_param_bits: row.get_u8("Save Param Bits", 0),
            val_shift: row.get_u8("ValShift", 0),
            op: row.get_int("op", 0),
            op_param: row.get_int("op param", 0),
            op_base: row.get_int("op base", 0),
            op_stat1: row.get_int("op stat1", 0),
            op_stat2: row.get_int("op stat2", 0),
            op_stat3: row.get_int("op stat3", 0),
            descpriority: row.get_int("descpriority", 0),
            descfunc: row.get_int("descfunc", 0),
            descval: row.get_int("descval", 0),
            descstrpos: row.get("descstrpos").to_owned(),
            descstrneg: row.get("descstrneg").to_owned(),
            descstr2: row.get("descstr2").to_owned(),
        };
        stats.insert(stat_id, stat);
        if !stat_name.is_empty() {
            stats_by_name.insert(stat_name, stat_id);
        }
    }
    (stats, stats_by_name)
}

fn load_properties(content: &str) -> (HashMap<u16, PropertyInfo>, HashMap<String, u16>) {
    let mut properties = HashMap::new();
    let mut by_code = HashMap::new();

    for row in TsvTable::parse(content, true, true, None).rows() {
        let code = row.get("code");
        let raw_id = row.get_int("*Id", -1);
        let Ok(prop_id) = u16::try_from(raw_id) else {
            continue;
        };
        if code.is_empty() {
            continue;
        }
        let slots = std::array::from_fn(|idx| {
            let n = idx + 1;
            PropertySlot {
                func: row.get_int(&format!("func{n}"), 0),
                stat: row.get(&format!("stat{n}")).to_owned(),
                set: row.get_int(&format!("set{n}"), 0),
                val: row.get_int(&format!("val{n}"), 0),
            }
        });
        let code_owned = code.to_owned();
        by_code.insert(code_owned.clone(), prop_id);
        properties.insert(
            prop_id,
            PropertyInfo {
                prop_id,
                code: code_owned,
                slots,
            },
        );
    }
    (properties, by_code)
}

fn load_items_txt(content: &str, item_category: &str) -> HashMap<ItemCode, ItemTypeInfo> {
    let mut items = HashMap::new();

    for row in TsvTable::parse(content, true, false, None).rows() {
        let code = row.get("code");
        if code.is_empty() || code == "xxx" {
            continue;
        }
        let item_type_col = row.get("type").trim().to_ascii_lowercase();
        let belt_rows = if item_type_col == "belt" {
            belt_rows_for_col(row.get_int("belt", -1))
        } else {
            0
        };
        let item = ItemTypeInfo {
            code: code.to_owned(),
            name: row.get("name").to_owned(),
            item_type: item_category.to_owned(),
            item_type2: row.get("type").to_owned(),
            invwidth: row.get_u8("invwidth", 1),
            invheight: row.get_u8("invheight", 1),
            hasinv: row.get_bool("hasinv"),
            gemsockets: row.get_u8("gemsockets", 0),
            stackable: row.get_bool("stackable"),
            useable: row.get_bool("useable"),
            throw: false,
            compactsave: row.get_bool("compactsave"),
            version: row.get_int("version", 0),
            rarity: row.get_int("rarity", 0),
            spawnable: row.get_bool("spawnable"),
            nodurability: row.get_bool("nodurability"),
            durability: row.get_int("durability", 0),
            mindam: row.get_int("mindam", 0),
            maxdam: row.get_int("maxdam", 0),
            two_hand_mindam: row.get_int("2handmindam", 0),
            two_hand_maxdam: row.get_int("2handmaxdam", 0),
            minmisdam: row.get_int("minmisdam", 0),
            maxmisdam: row.get_int("maxmisdam", 0),
            str_bonus: row.get_int("StrBonus", 0),
            dex_bonus: row.get_int("DexBonus", 0),
            speed: row.get_int("speed", 0),
            reqstr: row.get_int("reqstr", 0),
            reqdex: row.get_int("reqdex", 0),
            block: row.get_int("block", 0),
            level: row.get_int("level", 0),
            levelreq: row.get_int("levelreq", 0),
            cost: row.get_int("cost", 0),
            component: row.get_int("component", 0),
            item_class: row.get("type").to_owned(),
            item_class2: row.get("type2").to_owned(),
            minstack: row.get_int("minstack", 0),
            maxstack: row.get_int("maxstack", 0),
            spawnstack: row.get_int("spawnstack", 0),
            quest: row.get_int("quest", 0),
            questdiffcheck: row.get_bool("questdiffcheck"),
            spellicon: row.get_int("spellicon", 0),
            spell_id: row.get_int("pSpell", 0),
            belt_rows,
            two_handed: row.get_bool("2handed"),
            one_or_two_handed: row.get_bool("1or2handed"),
            wclass: row.get("wclass").trim().to_ascii_lowercase(),
            two_handed_wclass: row.get("2handedwclass").trim().to_ascii_lowercase(),
            minac: row.get_int("minac", 0),
            maxac: row.get_int("maxac", 0),
            magic_lvl: row.get_int("magic lvl", 0),
        };

        for alias_col in ["normcode", "ubercode", "ultracode"] {
            let alias = row.get(alias_col);
            if !alias.is_empty() && alias != "xxx" && alias != code {
                items
                    .entry(ItemCode::from_str_normalized(alias))
                    .or_insert_with(|| item.clone());
            }
        }
        items.insert(ItemCode::from_str_normalized(code), item);
    }
    items
}

fn load_magic_affix(content: &str) -> HashMap<u16, MagicAffixInfo> {
    let mut map = HashMap::new();
    for row in TsvTable::parse(content, false, true, None).rows() {
        let name = row.get("Name");
        if name.is_empty() {
            continue;
        }
        if let Ok(affix_id) = u16::try_from(row.index) {
            let mods: Vec<SetBonusMod> = (1..=3)
                .filter_map(|i| {
                    let code = row.get(&format!("mod{i}code"));
                    if code.is_empty() {
                        return None;
                    }
                    Some(SetBonusMod {
                        code: code.to_owned(),
                        param: row.get(&format!("mod{i}param")).to_owned(),
                        min_val: row.get_int(&format!("mod{i}min"), 0),
                        max_val: row.get_int(&format!("mod{i}max"), 0),
                    })
                })
                .collect();
            let itypes: Vec<String> = (1..=7)
                .filter_map(|i| {
                    let t = row.get(&format!("itype{i}"));
                    (!t.is_empty()).then(|| t.to_ascii_lowercase())
                })
                .collect();
            let etypes: Vec<String> = (1..=5)
                .filter_map(|i| {
                    let t = row.get(&format!("etype{i}"));
                    (!t.is_empty()).then(|| t.to_ascii_lowercase())
                })
                .collect();
            map.insert(
                affix_id,
                MagicAffixInfo {
                    name: name.to_owned(),
                    affix_id,
                    version: row.get_int("version", 0),
                    spawnable: row.get_bool("spawnable"),
                    rare: row.get_bool("rare"),
                    level: row.get_int("level", 0),
                    maxlevel: row.get_int("maxlevel", 0),
                    levelreq: row.get_int("levelreq", 0),
                    classspecific: row.get("classspecific").to_ascii_lowercase(),
                    frequency: row.get_int("frequency", 0),
                    group: row.get_int("group", 0),
                    mods,
                    itypes,
                    etypes,
                },
            );
        }
    }
    map
}

fn load_rare_affix(content: &str, offset: u16) -> HashMap<u16, String> {
    let mut map = HashMap::new();
    for row in TsvTable::parse(content, false, true, None).rows() {
        let name = row.get("name");
        if !name.is_empty()
            && let Ok(idx) = u16::try_from(row.index)
            && let Some(id) = offset.checked_add(idx).and_then(|v| v.checked_add(1))
        {
            map.insert(id, name.to_owned());
        }
    }
    map
}

fn load_unique_items(content: &str) -> HashMap<u16, UniqueItemInfo> {
    let mut map = HashMap::new();
    for row in TsvTable::parse(content, true, true, None).rows() {
        let raw_id = row.get_int("*ID", -1);
        if raw_id < 0 {
            continue;
        }
        if let Ok(unique_id) = u16::try_from(raw_id) {
            let mods: Vec<SetBonusMod> = (1..=12)
                .filter_map(|i| {
                    let code = row.get(&format!("prop{i}"));
                    if code.is_empty() || code.starts_with('*') {
                        return None;
                    }
                    Some(SetBonusMod {
                        code: code.to_owned(),
                        param: row.get(&format!("par{i}")).to_owned(),
                        min_val: row.get_int(&format!("min{i}"), 0),
                        max_val: row.get_int(&format!("max{i}"), 0),
                    })
                })
                .collect();
            map.insert(
                unique_id,
                UniqueItemInfo {
                    index: row.get("index").to_owned(),
                    unique_id,
                    code: row.get("code").to_owned(),
                    levelreq: row.get_int("lvl req", 0),
                    spawnable: row.get_bool("spawnable"),
                    disabled: row.get_bool("disabled"),
                    mods,
                },
            );
        }
    }
    map
}

struct LoadedSetItems {
    set_items: HashMap<u16, SetItemInfo>,
    piece_counts: HashMap<String, u8>,
}

fn load_set_items(
    setitems_content: Option<&str>,
    json_content: &str,
    json_path: &str,
) -> Result<LoadedSetItems, DataError> {
    let json_by_key = parse_json_by_key(json_content, json_path)?;
    let mut set_items = HashMap::new();
    let mut piece_counts: HashMap<String, u8> = HashMap::new();

    if let Some(content) = setitems_content {
        for row in TsvTable::parse(content, true, true, None).rows() {
            let name = row.get("index");
            let raw_id = row.get_int("*ID", -1);
            let Ok(row_id) = u16::try_from(raw_id) else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            let levelreq = row.get_int("lvl req", 0);
            let set_name = row.get("set").to_owned();
            if !set_name.is_empty() {
                let count = piece_counts.entry(set_name.clone()).or_insert(0);
                *count = count.saturating_add(1);
            }
            let d2r_id = json_by_key.get(name).map_or(0, |e| e.id);
            let info = SetItemInfo {
                name: name.to_owned(),
                set_id: d2r_id,
                levelreq,
                set_name,
            };
            if d2r_id > 0 {
                set_items.entry(d2r_id).or_insert_with(|| info.clone());
            }
            set_items.insert(row_id, info);
        }
    } else {
        for (idx, &name) in SET_ITEM_NAMES.iter().enumerate() {
            let Ok(row_id) = u16::try_from(idx) else {
                break;
            };
            let d2r_id = json_by_key.get(name).map_or(0, |e| e.id);
            let info = SetItemInfo {
                name: name.to_owned(),
                set_id: d2r_id,
                levelreq: 0,
                set_name: String::new(),
            };
            if d2r_id > 0 {
                set_items.entry(d2r_id).or_insert_with(|| info.clone());
            }
            set_items.insert(row_id, info);
        }
    }

    Ok(LoadedSetItems {
        set_items,
        piece_counts,
    })
}

fn load_sets(content: &str, piece_counts: &HashMap<String, u8>) -> HashMap<String, SetInfo> {
    let mut sets = HashMap::new();
    for row in TsvTable::parse(content, true, true, None).rows() {
        let index = row.get("index");
        if index.is_empty() || index == "Expansion" {
            continue;
        }
        let mut partial_bonuses: HashMap<u8, Vec<SetBonusMod>> = HashMap::new();
        for req_pieces in 2u8..=5 {
            let mut mods = Vec::new();
            for suffix in ['a', 'b'] {
                let code = row.get(&format!("PCode{req_pieces}{suffix}"));
                if !code.is_empty() {
                    mods.push(SetBonusMod {
                        code: code.to_owned(),
                        param: row.get(&format!("PParam{req_pieces}{suffix}")).to_owned(),
                        min_val: row.get_int(&format!("PMin{req_pieces}{suffix}"), 0),
                        max_val: row.get_int(&format!("PMax{req_pieces}{suffix}"), 0),
                    });
                }
            }
            if !mods.is_empty() {
                partial_bonuses.insert(req_pieces, mods);
            }
        }
        let mut full_bonuses = Vec::new();
        for i in 1..=8 {
            let code = row.get(&format!("FCode{i}"));
            if !code.is_empty() {
                full_bonuses.push(SetBonusMod {
                    code: code.to_owned(),
                    param: row.get(&format!("FParam{i}")).to_owned(),
                    min_val: row.get_int(&format!("FMin{i}"), 0),
                    max_val: row.get_int(&format!("FMax{i}"), 0),
                });
            }
        }
        let name = index.to_owned();
        let piece_count = piece_counts.get(&name).copied().unwrap_or(0);
        sets.insert(
            name.clone(),
            SetInfo {
                name,
                piece_count,
                partial_bonuses,
                full_bonuses,
            },
        );
    }
    sets
}

fn load_runewords(
    runes_content: &str,
    json_content: &str,
    json_path: &str,
) -> Result<(HashMap<u16, RuneWordInfo>, Vec<RuneWordInfo>), DataError> {
    let json_by_key = parse_json_by_key(json_content, json_path)?;
    let mut runewords = HashMap::new();
    let mut active_runewords = Vec::new();

    let table = TsvTable::parse(runes_content, true, true, None);
    let has_complete = table.has_columns(&["complete"]);
    for row in table.rows() {
        let key = row.get("Name");
        if !key.starts_with("Runeword") {
            continue;
        }
        let canonical_name = match row.get("*Rune Name") {
            "" => key,
            s => s,
        };
        let rune_codes: Vec<String> = (1..=6)
            .map(|i| row.get(&format!("Rune{i}")))
            .filter(|c| !c.is_empty())
            .map(str::to_ascii_lowercase)
            .collect();
        let complete = if has_complete {
            row.get_bool("complete")
        } else {
            true
        };
        let itypes: Vec<String> = (1..=6)
            .map(|i| row.get(&format!("itype{i}")))
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
            .collect();
        let etypes: Vec<String> = (1..=3)
            .map(|i| row.get(&format!("etype{i}")))
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
            .collect();
        let mods: Vec<SetBonusMod> = (1..=7)
            .filter_map(|i| {
                let code = row.get(&format!("T1Code{i}"));
                if code.is_empty() {
                    return None;
                }
                Some(SetBonusMod {
                    code: code.to_owned(),
                    param: row.get(&format!("T1Param{i}")).to_owned(),
                    min_val: row.get_int(&format!("T1Min{i}"), 0),
                    max_val: row.get_int(&format!("T1Max{i}"), 0),
                })
            })
            .collect();

        let rw_num = key
            .strip_prefix("Runeword")
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);
        let json_entry = json_by_key.get(key);
        let d2r_id = json_entry.map_or(rw_num, |e| if e.id > 0 { e.id } else { rw_num });
        let display_name = json_entry
            .filter(|e| !e.en_us.is_empty())
            .map_or_else(|| canonical_name.to_owned(), |e| e.en_us.clone());

        let rw_info = RuneWordInfo {
            name: display_name,
            runeword_id: d2r_id,
            rune_codes,
            key: key.to_owned(),
            complete,
            itypes,
            etypes,
            mods,
        };

        if rw_info.complete && !rw_info.rune_codes.is_empty() {
            active_runewords.push(rw_info.clone());
        }
        if d2r_id > 0 {
            runewords.insert(d2r_id, rw_info.clone());
        }
        if rw_num > 0 {
            runewords.entry(rw_num).or_insert(rw_info);
        }
    }

    for (key, entry) in json_by_key {
        if key.starts_with("Runeword") && entry.id > 0 {
            runewords.entry(entry.id).or_insert_with(|| RuneWordInfo {
                name: entry.en_us,
                runeword_id: entry.id,
                key,
                ..RuneWordInfo::default()
            });
        }
    }

    Ok((runewords, active_runewords))
}

fn load_gems(content: &str) -> HashMap<ItemCode, GemInfo> {
    let mut gems = HashMap::new();
    for row in TsvTable::parse(content, true, true, None).rows() {
        let code = row.get("code").to_ascii_lowercase();
        if code.is_empty() {
            continue;
        }
        let read_mods = |prefix: &str| -> Vec<GemMod> {
            (1..=3)
                .filter_map(|i| {
                    let mod_code = row.get(&format!("{prefix}{i}code"));
                    if mod_code.is_empty() {
                        return None;
                    }
                    Some(GemMod {
                        code: mod_code.to_owned(),
                        param: row.get_int(&format!("{prefix}{i}param"), 0),
                        min_val: row.get_int(&format!("{prefix}{i}min"), 0),
                        max_val: row.get_int(&format!("{prefix}{i}max"), 0),
                    })
                })
                .collect()
        };
        gems.insert(
            ItemCode::from_str_normalized(&code),
            GemInfo {
                code,
                name: row.get("name").to_owned(),
                weapon_mods: read_mods("weaponmod"),
                helm_mods: read_mods("helmmod"),
                shield_mods: read_mods("shieldmod"),
            },
        );
    }
    gems
}

fn load_hirelings(content: &str) -> HashMap<u16, HirelingInfo> {
    let mut grouped: HashMap<u16, HashMap<i32, (HirelingInfo, Vec<HirelingLevelInfo>)>> =
        HashMap::new();

    for row in TsvTable::parse(content, true, true, None).rows() {
        let raw_id = row.get_int("Id", -1);
        let Ok(hireling_id) = u16::try_from(raw_id) else {
            continue;
        };
        let version = row.get_int("Version", 0);
        let ver_map = grouped.entry(hireling_id).or_default();
        let entry = ver_map.entry(version).or_insert_with(|| {
            (
                HirelingInfo {
                    hireling_id,
                    hireling: row.get("Hireling").to_owned(),
                    act: row.get_u8("Act", 0),
                    difficulty: row.get_u8("Difficulty", 0),
                    name_first: row.get("NameFirst").to_owned(),
                    name_last: row.get("NameLast").to_owned(),
                    hire_desc: row.get("HireDesc").to_owned(),
                    skill_1: row.get("Skill1").to_owned(),
                    skill_2: row.get("Skill2").to_owned(),
                    skill_3: row.get("Skill3").to_owned(),
                    levels: Vec::new(),
                },
                Vec::new(),
            )
        });
        entry.1.push(HirelingLevelInfo {
            level: row.get_int("Level", 0),
            exp_per_lvl: row.get_int("Exp/Lvl", 0),
            hp_base: row.get_int("HP", 0),
            hp_per_lvl: row.get_int("HP/Lvl", 0),
            def_base: row.get_int("Defense", 0),
            def_per_lvl: row.get_int("Def/Lvl", 0),
            str_base: row.get_int("Str", 0),
            str_per_lvl: row.get_int("Str/Lvl", 0),
            dex_base: row.get_int("Dex", 0),
            dex_per_lvl: row.get_int("Dex/Lvl", 0),
            ar_base: row.get_int("AR", 0),
            ar_per_lvl: row.get_int("AR/Lvl", 0),
            dmg_min: row.get_int("Dmg-Min", 0),
            dmg_max: row.get_int("Dmg-Max", 0),
            dmg_per_lvl: row.get_int("Dmg/Lvl", 0),
            resist_fire: row.get_int("ResistFire", 0),
            resist_fire_per_lvl: row.get_int("ResistFire/Lvl", 0),
            resist_cold: row.get_int("ResistCold", 0),
            resist_cold_per_lvl: row.get_int("ResistCold/Lvl", 0),
            resist_lightning: row.get_int("ResistLightning", 0),
            resist_lightning_per_lvl: row.get_int("ResistLightning/Lvl", 0),
            resist_poison: row.get_int("ResistPoison", 0),
            resist_poison_per_lvl: row.get_int("ResistPoison/Lvl", 0),
            skill_1_lvl: row.get_int("Level1", 0),
            skill_1_lvl_per_lvl: row.get_int("LvlPerLvl1", 0),
            skill_2_lvl: row.get_int("Level2", 0),
            skill_2_lvl_per_lvl: row.get_int("LvlPerLvl2", 0),
            skill_3_lvl: row.get_int("Level3", 0),
            skill_3_lvl_per_lvl: row.get_int("LvlPerLvl3", 0),
        });
    }

    let mut hirelings = HashMap::with_capacity(grouped.len());
    for (hireling_id, mut ver_map) in grouped {
        if let Some((mut info, mut levels)) = ver_map
            .remove(&100)
            .or_else(|| ver_map.into_values().next())
        {
            levels.sort_by_key(|e| e.level);
            info.levels = levels;
            hirelings.insert(hireling_id, info);
        }
    }
    hirelings
}

fn load_monsters(content: &str) -> HashMap<u16, String> {
    let mut monsters = HashMap::new();
    let table = TsvTable::parse(content, true, true, None);
    if !table.has_columns(&["*hcIdx", "NameStr"]) {
        return monsters;
    }
    for row in table.rows() {
        let raw_id = row.get_int("*hcIdx", -1);
        let Ok(monster_id) = u16::try_from(raw_id) else {
            continue;
        };
        let name_str = row.get("NameStr");
        if !name_str.is_empty() && name_str != "unused" {
            monsters.insert(monster_id, name_str.to_owned());
        }
    }
    monsters
}

struct LoadedSkills {
    skills: HashMap<SkillId, String>,
    skills_by_name: HashMap<String, SkillId>,
    skill_desc_aliases: HashMap<SkillId, SkillId>,
    aura_ids: HashSet<SkillId>,
    fire_ids: HashSet<SkillId>,
}

fn load_skills(content: &str) -> LoadedSkills {
    let mut skills = HashMap::new();
    let mut skills_by_name = HashMap::new();
    let mut canonical_by_desc: HashMap<String, SkillId> = HashMap::new();
    let mut non_class_descs: Vec<(SkillId, String)> = Vec::new();
    let mut aura_ids = HashSet::new();
    let mut fire_ids = HashSet::new();

    for row in TsvTable::parse(content, true, true, None).rows() {
        let raw_id = row.get_int("*Id", -1);
        let Ok(id_u16) = u16::try_from(raw_id) else {
            continue;
        };
        let skill_id = SkillId(id_u16);
        let name = row.get("skill");
        if !name.is_empty() {
            skills_by_name.insert(name.trim().to_ascii_lowercase(), skill_id);
            skills.insert(skill_id, name.to_owned());
        }
        let skilldesc = row.get("skilldesc").trim();
        if !skilldesc.is_empty() {
            let desc_key = skilldesc.to_ascii_lowercase();
            if row.get("charclass").trim().is_empty() {
                non_class_descs.push((skill_id, desc_key));
            } else {
                canonical_by_desc.entry(desc_key).or_insert(skill_id);
            }
        }
        if row.get_int("aura", 0) == 1 {
            aura_ids.insert(skill_id);
        }
        if row.get("EType") == "fire" {
            fire_ids.insert(skill_id);
        }
    }

    let skill_desc_aliases = non_class_descs
        .into_iter()
        .filter_map(|(skill_id, desc_key)| {
            canonical_by_desc
                .get(&desc_key)
                .map(|&canonical_id| (skill_id, canonical_id))
        })
        .collect();

    LoadedSkills {
        skills,
        skills_by_name,
        skill_desc_aliases,
        aura_ids,
        fire_ids,
    }
}

struct ItemTypesLoaded {
    ancestors: HashMap<String, HashSet<String>>,
    descendants: HashMap<String, HashSet<String>>,
    bodyloc: HashMap<String, (u8, u8)>,
    beltable: HashSet<String>,
    max_sockets: HashMap<String, MaxSocketSpec>,
    type_class: HashMap<String, String>,
}

fn load_itemtypes(content: &str) -> ItemTypesLoaded {
    let mut type_equivs: HashMap<String, (String, String)> = HashMap::new();
    let mut all_codes: HashSet<String> = HashSet::new();
    let mut bodyloc: HashMap<String, (u8, u8)> = HashMap::new();
    let mut beltable: HashSet<String> = HashSet::new();
    let mut max_sockets: HashMap<String, MaxSocketSpec> = HashMap::new();
    let mut type_class: HashMap<String, String> = HashMap::new();

    for row in TsvTable::parse(content, true, true, None).rows() {
        let type_name = row.get("itemtype");
        if type_name.is_empty() {
            continue;
        }
        let code = row.get("code");
        let equiv1 = row.get("equiv1").to_ascii_lowercase();
        let equiv2 = row.get("equiv2").to_ascii_lowercase();
        let bl = (
            bodyloc_id(&row.get("bodyloc1").to_ascii_lowercase()),
            bodyloc_id(&row.get("bodyloc2").to_ascii_lowercase()),
        );
        let sock_spec = MaxSocketSpec {
            max_low: row.get_u8("MaxSockets1", 0),
            threshold_low: row.get_u8("MaxSocketsLevelThreshold1", 25),
            max_mid: row.get_u8("MaxSockets2", 0),
            threshold_mid: row.get_u8("MaxSocketsLevelThreshold2", 40),
            max_high: row.get_u8("MaxSockets3", 0),
        };
        let is_beltable = row.get_bool("beltable");
        let item_class = row.get("class").to_ascii_lowercase();

        let key = type_name.to_ascii_lowercase();
        type_equivs.insert(key.clone(), (equiv1.clone(), equiv2.clone()));
        all_codes.insert(key.clone());
        bodyloc.insert(key.clone(), bl);
        max_sockets.insert(key.clone(), sock_spec);
        if !item_class.is_empty() {
            type_class.insert(key.clone(), item_class.clone());
        }
        if is_beltable {
            beltable.insert(key);
        }

        if !code.is_empty() {
            let code_lower = code.to_ascii_lowercase();
            type_equivs.insert(code_lower.clone(), (equiv1, equiv2));
            all_codes.insert(code_lower.clone());
            bodyloc.insert(code_lower.clone(), bl);
            max_sockets.insert(code_lower.clone(), sock_spec);
            if !item_class.is_empty() {
                type_class.insert(code_lower.clone(), item_class);
            }
            if is_beltable {
                beltable.insert(code_lower);
            }
        }
    }

    let mut ancestors: HashMap<String, HashSet<String>> = HashMap::with_capacity(all_codes.len());
    for key in &all_codes {
        let mut visited = HashSet::new();
        ancestors.insert(
            key.clone(),
            collect_ancestors(key, &type_equivs, &mut visited),
        );
    }

    let mut descendants: HashMap<String, HashSet<String>> = HashMap::with_capacity(all_codes.len());
    for key in &all_codes {
        descendants
            .entry(key.clone())
            .or_default()
            .insert(key.clone());
    }
    for (code, anc_set) in &ancestors {
        for anc in anc_set {
            descendants
                .entry(anc.clone())
                .or_default()
                .insert(code.clone());
        }
    }

    ItemTypesLoaded {
        ancestors,
        descendants,
        bodyloc,
        beltable,
        max_sockets,
        type_class,
    }
}

fn collect_ancestors(
    code: &str,
    type_equivs: &HashMap<String, (String, String)>,
    visited: &mut HashSet<String>,
) -> HashSet<String> {
    if !visited.insert(code.to_owned()) {
        return HashSet::new();
    }
    let mut out = HashSet::new();
    if let Some((e1, e2)) = type_equivs.get(code) {
        for equiv in [e1, e2] {
            if !equiv.is_empty() {
                out.insert(equiv.clone());
                out.extend(collect_ancestors(equiv, type_equivs, visited));
            }
        }
    }
    out
}

fn load_property_meta(content: &str) -> HashMap<StatId, PropertyMetaData> {
    let mut props: HashMap<StatId, PropertyMetaData> = HashMap::new();
    for row in TsvTable::parse(content, true, true, Some("*ID")).rows() {
        let raw_id = row.get_int("*ID", -1);
        let Ok(id_u16) = u16::try_from(raw_id) else {
            continue;
        };
        let stat_id = StatId(id_u16);
        let ver_min =
            SaveVersion::new(u32::try_from(row.get_u64("VersionMin", 0)).unwrap_or(u32::MAX));
        let default_value = row.get_u64("DefaultValue", 0);

        let mut fields = Vec::with_capacity(4);
        let mut bits_sum: u16 = 0;
        for i in 1..=4 {
            let bits_str = row.get(&format!("Arg{i}Bits"));
            if bits_str.is_empty() {
                break;
            }
            let Ok(bits) = bits_str.parse::<u8>() else {
                break;
            };
            fields.push(PropertyField {
                bits,
                base: row.get_i64(&format!("Base{i}"), 0),
                min_val: row.get_i64(&format!("Min{i}"), 0),
                max_val: row.get_i64(&format!("Max{i}"), 0),
            });
            bits_sum = bits_sum.saturating_add(u16::from(bits));
        }
        while fields.len() < 4 {
            fields.push(PropertyField::default());
        }

        props
            .entry(stat_id)
            .or_default()
            .add_item(PropertyMetaDataItem {
                ver_min,
                fields,
                default_value,
                bits_sum,
            });
    }
    props
}

fn load_itemdata(content: &str) -> ItemMetaDataManager {
    let mut manager = ItemMetaDataManager::default();
    for row in TsvTable::parse(content, true, true, Some("*ID")).rows() {
        let raw_type_id = row.get("*ID");
        if raw_type_id.is_empty() {
            continue;
        }
        let item = ItemMetaData {
            type_id: ItemCode::from_str_padded(raw_type_id),
            ver_min: SaveVersion::new(
                u32::try_from(row.get_u64("VersionMin", 0)).unwrap_or(u32::MAX),
            ),
            pic_index: row.get_int("Pic", 0),
            name_index: row.get_int("Name", 0),
            range_val: row.get_int("Range", 0),
            equip: row.get_int("Equip", 0),
            simple: row.get_bool("bSimple"),
            normal: row.get_bool("bNormal"),
            white: row.get_bool("bWhite"),
            is_new: row.get_bool("bNew"),
            has_def: row.get_bool("bDef"),
            has_dur: row.get_bool("bDur"),
            is_stacked: row.get_bool("bStack"),
            has_monster_id: row.get_bool("bMonst"),
            is_charm: row.get_bool("bCharm"),
            spell_id: row.get_int("iSpell", 0),
            is_unique: row.get_bool("bUnique"),
            is_craft: row.get_bool("bCraft"),
            is_gem: row.get_bool("bGem"),
            dmg1_min: row.get_int("Dmg1Min", 0),
            dmg1_max: row.get_int("Dmg1Max", 0),
            dmg2_min: row.get_int("Dmg2Min", 0),
            dmg2_max: row.get_int("Dmg2Max", 0),
            ipad_bits: row.get_int("iPadBits", 0),
            ipad: row.get_int("bPad", 0),
            ..ItemMetaData::default()
        };
        manager.add_item(item);
    }
    manager
}

/// Load a complete [`VersionData`] store by resolving files across `overlays` in priority order.
pub fn load_version_data(
    source: &dyn DataSource,
    version: SaveVersion,
    overlays: &[&str],
) -> Result<VersionData, DataError> {
    let mut vd = VersionData {
        version,
        ..VersionData::default()
    };

    let (_, itemtypes_txt) = read_overlay(source, overlays, "itemtypes.txt")?;
    let loaded_types = load_itemtypes(&itemtypes_txt);
    vd.type_ancestors = loaded_types.ancestors;
    vd.type_descendants = loaded_types.descendants;
    vd.type_bodyloc = loaded_types.bodyloc;
    vd.type_beltable = loaded_types.beltable;
    vd.type_max_sockets = loaded_types.max_sockets;
    vd.type_class = loaded_types.type_class;

    let (_, isc_txt) = read_overlay(source, overlays, "ItemStatCost.txt")?;
    (vd.stats, vd.stats_by_name) = load_itemstatcost(&isc_txt);

    let (_, props_txt) = read_overlay(source, overlays, "Properties.txt")?;
    (vd.properties, vd.properties_by_code) = load_properties(&props_txt);

    for (filename, category) in [
        ("Armor.txt", "armor"),
        ("Weapons.txt", "weapon"),
        ("Misc.txt", "misc"),
    ] {
        let (_, txt) = read_overlay(source, overlays, filename)?;
        vd.items.extend(load_items_txt(&txt, category));
    }

    let (_, mp_txt) = read_overlay(source, overlays, "magicprefix.txt")?;
    vd.magic_prefixes = load_magic_affix(&mp_txt);

    let (_, ms_txt) = read_overlay(source, overlays, "magicsuffix.txt")?;
    vd.magic_suffixes = load_magic_affix(&ms_txt);

    let (_, rp_txt) = read_overlay(source, overlays, "rareprefix.txt")?;
    vd.rare_prefixes = load_rare_affix(&rp_txt, 155);

    let (_, rs_txt) = read_overlay(source, overlays, "raresuffix.txt")?;
    vd.rare_suffixes = load_rare_affix(&rs_txt, 0);

    let (_, uniq_txt) = read_overlay(source, overlays, "uniqueitems.txt")?;
    vd.unique_items = load_unique_items(&uniq_txt);

    let (_, setitems_txt) = read_overlay(source, overlays, "setitems.txt")?;
    let (item_names_path, item_names_json) =
        read_overlay(source, overlays, "local/item-names.json")?;
    let loaded_sets = load_set_items(Some(&setitems_txt), &item_names_json, &item_names_path)?;
    vd.set_items = loaded_sets.set_items;

    let (_, sets_txt) = read_overlay(source, overlays, "sets.txt")?;
    vd.sets = load_sets(&sets_txt, &loaded_sets.piece_counts);

    let (_, runes_txt) = read_overlay(source, overlays, "runes.txt")?;
    let (item_runes_path, item_runes_json) =
        read_overlay(source, overlays, "local/item-runes.json")?;
    (vd.runewords, vd.active_runewords) =
        load_runewords(&runes_txt, &item_runes_json, &item_runes_path)?;

    let (_, gems_txt) = read_overlay(source, overlays, "gems.txt")?;
    vd.gems = load_gems(&gems_txt);

    let (_, hireling_txt) = read_overlay(source, overlays, "hireling.txt")?;
    vd.hirelings = load_hirelings(&hireling_txt);

    let (_, monstats_txt) = read_overlay(source, overlays, "monstats.txt")?;
    vd.monsters = load_monsters(&monstats_txt);

    let (_, skills_txt) = read_overlay(source, overlays, "skills.txt")?;
    let loaded_skills = load_skills(&skills_txt);
    vd.skills = loaded_skills.skills;
    vd.skills_by_name = loaded_skills.skills_by_name;
    vd.skill_desc_aliases = loaded_skills.skill_desc_aliases;
    vd.aura_skill_ids = loaded_skills.aura_ids;
    vd.fire_skill_ids = loaded_skills.fire_ids;

    let (_, itemdata_txt) = read_overlay(source, overlays, "itemdata.txt")?;
    vd.item_manager = Some(load_itemdata(&itemdata_txt));

    let (_, prop_txt) = read_overlay(source, overlays, "property.txt")?;
    vd.prop_meta = load_property_meta(&prop_txt);

    Ok(vd)
}

/// Versioned container of all loaded [`VersionData`] stores (`0x63` and `0x69`).
#[derive(Debug, Clone)]
pub struct GameData {
    v63: VersionData,
    v69: VersionData,
}

impl GameData {
    /// Load all supported save versions from any [`DataSource`].
    pub fn load(source: &dyn DataSource) -> Result<Self, DataError> {
        let v63 = load_version_data(source, SaveVersion::D2R_1X, &["0x63", "d2r"])?;
        let v69 = load_version_data(source, SaveVersion::D2R_3X, &["d2r"])?;
        Ok(Self { v63, v69 })
    }

    /// Load all supported save versions from a filesystem data directory.
    pub fn load_from_dir(base_dir: impl Into<PathBuf>) -> Result<Self, DataError> {
        let source = FsDataSource::new(base_dir);
        Self::load(&source)
    }

    /// Load all supported save versions from the embedded data directory (`embed-data` feature).
    #[cfg(feature = "embed-data")]
    pub fn load_embedded() -> Result<Self, DataError> {
        Self::load(&EmbeddedDataSource)
    }

    /// Return the [`VersionData`] matching `version` (`0x69` for `>= 0x69`, otherwise `0x63`).
    #[must_use]
    pub const fn for_version(&self, version: SaveVersion) -> &VersionData {
        if version.is_d2r_3x() {
            &self.v69
        } else {
            &self.v63
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn repo_data_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data")
    }

    #[test]
    fn loads_both_0x63_and_0x69_from_repo_data() {
        let gd = GameData::load_from_dir(repo_data_dir()).expect("repo data should load");

        let v63 = gd.for_version(SaveVersion::D2R_1X);
        let v69 = gd.for_version(SaveVersion::D2R_3X);

        assert!(v63.items.len() > 500);
        assert!(v69.items.len() > 500);
        assert!(v63.stats.len() > 300);
        assert!(v69.stats.len() > 300);
        assert_eq!(v69.get_skill_name(SkillId::BLIZZARD), Some("Blizzard"));
        assert_eq!(
            v69.get_skill_id_by_name("blizzard"),
            Some(SkillId::BLIZZARD)
        );
        assert!(v69.get_item("uap").is_some());
        assert!(v69.get_item("rin").is_some());
        assert!(v69.active_runewords.iter().any(|rw| rw.name == "Spirit"));
        assert!(v69.active_runewords.iter().any(|rw| rw.name == "Stealth"));
        assert!(v69.get_set("Tal Rasha's Wrappings").is_some());
        assert!(
            v69.get_item_meta(ItemCode::from_str_padded("rin"))
                .is_some()
        );
        assert!(v69.get_property_meta(StatId::ALL_SKILLS).is_some());
    }

    #[cfg(feature = "embed-data")]
    #[test]
    fn embedded_data_loads_identically() {
        let gd = GameData::load_embedded().expect("embedded data should load");
        let v69 = gd.for_version(SaveVersion::D2R_3X);
        assert_eq!(v69.get_skill_name(SkillId::BLIZZARD), Some("Blizzard"));
    }
}
