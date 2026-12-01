//! Multi-language localization loader for Diablo II: Resurrected JSON string tables.

use std::collections::HashMap;

use serde::Deserialize;

use crate::enums::{CharClass, SkillId};
use crate::loader::{DataError, DataSource};
use crate::models::LocalizedEntry;

/// Known D2R localization JSON tables under `d2r/local/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum LocTable {
    ItemModifiers = 0,
    Skills = 1,
    ItemNames = 2,
    ItemNameAffixes = 3,
    ItemGems = 4,
    ItemRunes = 5,
    Monsters = 6,
    Npcs = 7,
    Quests = 8,
    Shrines = 9,
    Levels = 10,
    Objects = 11,
    Mercenaries = 12,
    Commands = 13,
    Keybinds = 14,
    TooltipUi = 15,
    Ui = 16,
}

impl LocTable {
    pub const ALL: [Self; 17] = [
        Self::ItemModifiers,
        Self::Skills,
        Self::ItemNames,
        Self::ItemNameAffixes,
        Self::ItemGems,
        Self::ItemRunes,
        Self::Monsters,
        Self::Npcs,
        Self::Quests,
        Self::Shrines,
        Self::Levels,
        Self::Objects,
        Self::Mercenaries,
        Self::Commands,
        Self::Keybinds,
        Self::TooltipUi,
        Self::Ui,
    ];

    #[must_use]
    pub const fn filename(self) -> &'static str {
        match self {
            Self::ItemModifiers => "item-modifiers.json",
            Self::Skills => "skills.json",
            Self::ItemNames => "item-names.json",
            Self::ItemNameAffixes => "item-nameaffixes.json",
            Self::ItemGems => "item-gems.json",
            Self::ItemRunes => "item-runes.json",
            Self::Monsters => "monsters.json",
            Self::Npcs => "npcs.json",
            Self::Quests => "quests.json",
            Self::Shrines => "shrines.json",
            Self::Levels => "levels.json",
            Self::Objects => "objects.json",
            Self::Mercenaries => "mercenaries.json",
            Self::Commands => "commands.json",
            Self::Keybinds => "keybinds.json",
            Self::TooltipUi => "tooltip-ui.json",
            Self::Ui => "ui.json",
        }
    }
}

/// Extract localized text from a [`LocalizedEntry`] with `zhCN`/`zhTW` and optional `enUS` fallback.
#[must_use]
pub fn resolve_localized_text<'a>(
    entry: &'a LocalizedEntry,
    lang_key: &str,
    fallback_to_english: bool,
) -> Option<&'a str> {
    let zh_fallback = match lang_key {
        "zhCN" => Some("zhTW"),
        "zhTW" => Some("zhCN"),
        _ => None,
    };
    let candidates = [
        Some(lang_key),
        zh_fallback,
        fallback_to_english.then_some("enUS"),
    ];
    for candidate in candidates.into_iter().flatten() {
        if let Some(val) = entry.strings.get(candidate)
            && !val.is_empty()
        {
            return Some(val.as_str());
        }
    }
    None
}

/// Clean Diablo II localized text by extracting the first grammatical form after tags like
/// `[ms]`, `[fs]`, `[ns]`, `[pl]`, `[mp]`, `[fp]`, `[nl]`.
#[must_use]
pub fn clean_d2_text(text: &str) -> &str {
    const TAGS: [&str; 7] = ["[ms]", "[fs]", "[ns]", "[pl]", "[mp]", "[fp]", "[nl]"];
    let mut best_start: Option<usize> = None;
    for tag in TAGS {
        if let Some(pos) = text.find(tag) {
            let content_start = pos + tag.len();
            if best_start.is_none_or(|prev| pos < prev.saturating_sub(4)) {
                // Keep the earliest tag occurrence in the string.
                best_start = Some(content_start);
            }
        }
    }
    if let Some(start) = best_start {
        let rest = &text[start..];
        let end = rest.find('[').unwrap_or(rest.len());
        let extracted = &rest[..end];
        if !extracted.is_empty() {
            return extracted.trim();
        }
    }
    text.trim()
}

#[derive(Debug, Deserialize)]
struct RawJsonEntry {
    #[serde(default)]
    id: Option<i64>,
    #[serde(rename = "Key", default)]
    key: Option<String>,
    #[serde(flatten)]
    extra: HashMap<String, serde_json::Value>,
}

fn parse_localized_entries(content: &str, path: &str) -> Result<Vec<LocalizedEntry>, DataError> {
    let raw: Vec<RawJsonEntry> =
        serde_json::from_str(content).map_err(|source| DataError::Json {
            path: path.to_owned(),
            source,
        })?;
    Ok(raw
        .into_iter()
        .map(|item| {
            let strings = item
                .extra
                .into_iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_owned())))
                .collect();
            LocalizedEntry {
                id: item.id,
                key: item.key,
                strings,
            }
        })
        .collect())
}

/// Multi-language localization store loaded from `d2r/local/*.json`.
#[derive(Debug, Clone)]
pub struct LocalizedData {
    raw: [Vec<LocalizedEntry>; 17],
    tables: [HashMap<String, String>; 17],
    item_names_by_id: HashMap<i64, String>,
    mercenary_key_index: HashMap<String, usize>,
    lang: String,
}

impl LocalizedData {
    /// Load all 17 localization JSON tables from `source` (`d2r/local/*.json`) for `lang`.
    pub fn load(source: &dyn DataSource, lang: &str) -> Result<Self, DataError> {
        let mut raw: [Vec<LocalizedEntry>; 17] = std::array::from_fn(|_| Vec::new());
        for table in LocTable::ALL {
            let rel_path = format!("d2r/local/{}", table.filename());
            let content = source.read_file(&rel_path)?;
            raw[table as usize] = parse_localized_entries(&content, &rel_path)?;
        }

        let mercenary_key_index: HashMap<String, usize> = raw[LocTable::Mercenaries as usize]
            .iter()
            .enumerate()
            .filter_map(|(idx, entry)| entry.key.as_ref().map(|k| (k.clone(), idx)))
            .collect();

        let mut store = Self {
            raw,
            tables: std::array::from_fn(|_| HashMap::new()),
            item_names_by_id: HashMap::new(),
            mercenary_key_index,
            lang: lang.to_owned(),
        };
        store.rebuild_indexes();
        Ok(store)
    }

    /// Current language code (e.g. `"enUS"`, `"zhCN"`).
    #[must_use]
    pub fn lang(&self) -> &str {
        &self.lang
    }

    /// Switch active language and rebuild all lookup indexes.
    pub fn set_language(&mut self, lang: &str) {
        if self.lang == lang {
            return;
        }
        self.lang = lang.to_owned();
        self.rebuild_indexes();
    }

    fn rebuild_indexes(&mut self) {
        for table in LocTable::ALL {
            let idx = table as usize;
            let map = &mut self.tables[idx];
            map.clear();
            for entry in &self.raw[idx] {
                let Some(key) = entry.key.as_deref().filter(|k| !k.is_empty()) else {
                    continue;
                };
                if let Some(text) = resolve_localized_text(entry, &self.lang, true) {
                    map.insert(key.to_owned(), text.to_owned());
                }
                if self.lang != "enUS"
                    && let Some(en_us) = entry.strings.get("enUS")
                    && !en_us.is_empty()
                    && en_us != key
                    && let Some(translated) = resolve_localized_text(entry, &self.lang, false)
                {
                    map.insert(en_us.clone(), translated.to_owned());
                }
            }
        }

        self.item_names_by_id.clear();
        for entry in &self.raw[LocTable::ItemNames as usize] {
            if let Some(id) = entry.id
                && let Some(text) = resolve_localized_text(entry, &self.lang, true)
            {
                self.item_names_by_id.insert(id, text.to_owned());
            }
        }
    }

    /// Look up a raw localized string in `table`, returning `None` if absent.
    #[must_use]
    pub fn get(&self, table: LocTable, key: &str) -> Option<&str> {
        self.tables[table as usize].get(key).map(String::as_str)
    }

    /// Look up a localized string in `table`, falling back to `key` itself if absent.
    #[must_use]
    pub fn get_or_key<'a>(&'a self, table: LocTable, key: &'a str) -> &'a str {
        self.get(table, key).unwrap_or(key)
    }

    /// Look up and clean a localized string in `table`, falling back to `key`.
    #[must_use]
    pub fn get_clean<'a>(&'a self, table: LocTable, key: &'a str) -> &'a str {
        clean_d2_text(self.get_or_key(table, key))
    }

    #[must_use]
    pub fn get_item_modifier<'a>(&'a self, key: &'a str) -> &'a str {
        self.get_or_key(LocTable::ItemModifiers, key)
    }

    #[must_use]
    pub fn get_skill_name<'a>(&'a self, key: &'a str) -> &'a str {
        self.get_or_key(LocTable::Skills, key)
    }

    #[must_use]
    pub fn get_item_name<'a>(&'a self, key: &'a str) -> &'a str {
        self.get_clean(LocTable::ItemNames, key)
    }

    #[must_use]
    pub fn get_item_name_by_id(&self, item_id: i64) -> Option<&str> {
        self.item_names_by_id.get(&item_id).map(String::as_str)
    }

    #[must_use]
    pub fn get_item_nameaffix<'a>(&'a self, key: &'a str) -> &'a str {
        self.get_clean(LocTable::ItemNameAffixes, key)
    }

    /// Resolve a rare affix key across `item-nameaffixes`, `item-names`, `monsters`, and `ui`.
    #[must_use]
    pub fn get_rare_affix_name<'a>(&'a self, key: &'a str) -> &'a str {
        for table in [
            LocTable::ItemNameAffixes,
            LocTable::ItemNames,
            LocTable::Monsters,
            LocTable::Ui,
        ] {
            if let Some(val) = self.get(table, key) {
                return clean_d2_text(val);
            }
        }
        key
    }

    #[must_use]
    pub fn get_rune_name<'a>(&'a self, key: &'a str) -> &'a str {
        self.get_clean(LocTable::ItemRunes, key)
    }

    #[must_use]
    pub fn get_monster_name<'a>(&'a self, key: &'a str) -> &'a str {
        self.get_or_key(LocTable::Monsters, key)
    }

    #[must_use]
    pub fn get_ui_string<'a>(&'a self, key: &'a str) -> &'a str {
        self.get_or_key(LocTable::Ui, key)
    }

    /// Resolve a localized mercenary name by 0-based index within `[name_first..=name_last]`.
    #[must_use]
    pub fn get_mercenary_name_in_range(
        &self,
        name_first: &str,
        name_last: &str,
        index: usize,
    ) -> Option<&str> {
        let &start = self.mercenary_key_index.get(name_first)?;
        let &end = self.mercenary_key_index.get(name_last)?;
        if start > end {
            return None;
        }
        let target = start.checked_add(index)?;
        if target > end {
            return None;
        }
        let key = self.raw[LocTable::Mercenaries as usize]
            .get(target)?
            .key
            .as_deref()?;
        if key.is_empty() {
            return None;
        }
        Some(self.get_or_key(LocTable::Mercenaries, key))
    }

    /// Resolve localized playable class display name.
    #[must_use]
    pub fn get_class_name(&self, class: CharClass) -> Option<&str> {
        let canonical = class.name()?;
        let localized = self.get(LocTable::Ui, canonical)?;
        (localized != canonical).then_some(localized)
    }

    /// Resolve localized skill name by [`SkillId`].
    #[must_use]
    pub fn get_skill_name_by_id(&self, skill_id: SkillId) -> Option<&str> {
        let raw = skill_id.raw();
        let candidates = if (221..=280).contains(&raw) {
            let n = raw + 1;
            [
                format!("Skillname{n}"),
                format!("Skillan{n}"),
                format!("skillname{n}"),
                format!("skillan{n}"),
            ]
        } else {
            [
                format!("skillname{raw}"),
                format!("Skillname{raw}"),
                format!("skillan{raw}"),
                format!("Skillan{raw}"),
            ]
        };
        for key in &candidates {
            if let Some(val) = self.get(LocTable::Skills, key)
                && !val.is_empty()
                && val != key
            {
                return Some(val);
            }
        }
        None
    }

    /// Resolve localized skill tab name for `(class, tab)` (`tab` in `0..=2`).
    #[must_use]
    pub fn get_skill_tab_name(&self, tab: u8, class: CharClass) -> Option<&str> {
        let key = skill_tab_key(class, tab)?;
        let val = self.get(LocTable::Skills, key)?;
        (!val.is_empty() && val != key).then_some(val)
    }
}

const fn skill_tab_key(class: CharClass, tab: u8) -> Option<&'static str> {
    match (class, tab) {
        (CharClass::Amazon, 0) => Some("SkillCategoryAm3"),
        (CharClass::Amazon, 1) => Some("SkillCategoryAm2"),
        (CharClass::Amazon, 2) => Some("SkillCategoryAm1"),
        (CharClass::Sorceress, 0) => Some("SkillCategorySo3"),
        (CharClass::Sorceress, 1) => Some("SkillCategorySo2"),
        (CharClass::Sorceress, 2) => Some("SkillCategorySo1"),
        (CharClass::Necromancer, 0) => Some("SkillCategoryNe3"),
        (CharClass::Necromancer, 1) => Some("SkillCategoryNe2"),
        (CharClass::Necromancer, 2) => Some("SkillCategoryNe1"),
        (CharClass::Paladin, 0) => Some("SkillCategoryPa3"),
        (CharClass::Paladin, 1) => Some("SkillCategoryPa2"),
        (CharClass::Paladin, 2) => Some("SkillCategoryPa1"),
        (CharClass::Barbarian, 0) => Some("SkillCategoryBa3"),
        (CharClass::Barbarian, 1) => Some("SkillCategoryBa2"),
        (CharClass::Barbarian, 2) => Some("SkillCategoryBa1"),
        (CharClass::Druid, 0) => Some("SkillCategoryDr3"),
        (CharClass::Druid, 1) => Some("SkillCategoryDr2"),
        (CharClass::Druid, 2) => Some("SkillCategoryDr1"),
        (CharClass::Assassin, 0) => Some("SkillCategoryAs3"),
        (CharClass::Assassin, 1) => Some("SkillCategoryAs2"),
        (CharClass::Assassin, 2) => Some("SkillCategoryAs1"),
        (CharClass::Warlock, 0) => Some("SkillCategoryWa1"),
        (CharClass::Warlock, 1) => Some("SkillCategoryWa2"),
        (CharClass::Warlock, 2) => Some("SkillCategoryWa3"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::loader::FsDataSource;

    fn repo_data_source() -> FsDataSource {
        FsDataSource::new(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../d2savior/data"))
    }

    #[test]
    fn clean_d2_text_extracts_first_grammatical_form() {
        assert_eq!(clean_d2_text("[ms]Shako[fs]Shaka"), "Shako");
        assert_eq!(clean_d2_text("  Plain Name  "), "Plain Name");
        assert_eq!(clean_d2_text("[pl]Boots[ms]Boot"), "Boots");
    }

    #[test]
    fn loads_english_and_switches_to_chinese() {
        let src = repo_data_source();
        let mut loc = LocalizedData::load(&src, "enUS").expect("enUS local data should load");
        assert_eq!(loc.get_item_name("uap"), "Shako");
        assert_eq!(
            loc.get_skill_name_by_id(SkillId::BLIZZARD),
            Some("Blizzard")
        );
        assert!(loc.get_skill_tab_name(2, CharClass::Sorceress).is_some());

        loc.set_language("zhCN");
        assert_eq!(loc.lang(), "zhCN");
        assert_ne!(loc.get_item_name("uap"), "Shako");
        assert!(loc.get_skill_name_by_id(SkillId::BLIZZARD).is_some());
    }
}
