//! Larzuk Socket Quest eligibility, socketable scanning, and candidate discovery.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;

use d2savior_core::constants::{Difficulty, is_gem_code, is_rune_code};
use d2savior_core::d2s_struct::D2SStruct;
use d2savior_core::enums::{CharClass, ItemLocation, ItemQuality, StatId, StoredIn};
use d2savior_core::item::{
    D2Item, ExtItemInfo, ItemFlags, ItemInfo, ItemPayload, QualityData, TypeSpecificInfo,
};
use d2savior_core::item_formatter::{format_summary_properties, get_item_display_name};
use d2savior_core::models::{ItemCode, ItemTypeInfo, RuneWordInfo, SetBonusMod, UniqueItemInfo};
use d2savior_core::property_list::{ParsedProperty, PropertyList, RawProperty};
use d2savior_core::resolver::GameDataResolver;
use d2savior_core::stash::SharedStash;
use d2savior_core::stats::collect_item_properties;
use d2savior_core::versions::SaveVersion;
use engine::{ItemRarity, ItemSpec};

use crate::common::{
    ALL_GEAR_SLOTS, collect_merc_pool_items, collect_pool_items_excluding,
    collect_pool_items_with_options, is_ignored_item, item_levelreq,
};
use crate::cube::plan_runeword_cube_up;
use crate::extract::{
    ExtractEnv, ExtractedSpec, GlobalSetCache, ItemToSpecOptions, classify_merc_slot,
    classify_merc_slot_by_code, classify_slot, classify_slot_by_code, has_eth_safe_prop,
    item_to_spec, map_item_rarity,
};
use crate::extract_props::ExtractionContext;
use crate::skill_tables::SkillFormulas;

/// Character level assumed for `--theoretical` socket evaluation.
pub const THEORETICAL_CHAR_LEVEL: i32 = 99;

const SOCKETABLE_SLOTS: [&str; 5] = ["helm", "armor", "shield", "weapon", "weapon2h"];
const THEORETICAL_GEM_CODES: [&str; 7] = ["gpv", "gpb", "gpg", "gpr", "gpw", "gpy", "skz"];
const RUNE_CODES_STR: [&str; 33] = [
    "r01", "r02", "r03", "r04", "r05", "r06", "r07", "r08", "r09", "r10", "r11", "r12", "r13",
    "r14", "r15", "r16", "r17", "r18", "r19", "r20", "r21", "r22", "r23", "r24", "r25", "r26",
    "r27", "r28", "r29", "r30", "r31", "r32", "r33",
];
const QUESTS_MAGIC: u32 = 0x216F_6F57;

/// Completion status of Larzuk's Act 5 "Siege on Harrogath" socket quest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SocketQuestStatus {
    Locked,
    Used,
    Unclaimed,
}

impl fmt::Display for SocketQuestStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Locked => f.write_str("Locked"),
            Self::Used => f.write_str("Used"),
            Self::Unclaimed => f.write_str("Unclaimed"),
        }
    }
}

/// Return `(difficulty, status)` for Larzuk's "Siege on Harrogath" quest across all 3 difficulties.
#[must_use]
pub fn get_socket_quest_status(char_data: &D2SStruct) -> [(Difficulty, SocketQuestStatus); 3] {
    let has_quests = char_data.quests.magic == QUESTS_MAGIC;
    let status_for = |idx: usize| -> SocketQuestStatus {
        if !has_quests {
            return SocketQuestStatus::Locked;
        }
        let w = char_data.quests.qi_data[idx].act_5[0];
        if (w & 1) != 0 {
            SocketQuestStatus::Used
        } else if (w & 2) != 0 {
            SocketQuestStatus::Unclaimed
        } else {
            SocketQuestStatus::Locked
        }
    };
    [
        (Difficulty::Normal, status_for(0)),
        (Difficulty::Nightmare, status_for(1)),
        (Difficulty::Hell, status_for(2)),
    ]
}

/// Return `(char_name, difficulty)` for every unclaimed Larzuk socket quest across `chars`.
#[must_use]
pub fn find_unclaimed_socket_quests<'a>(
    chars: impl IntoIterator<Item = &'a D2SStruct>,
) -> Vec<(String, Difficulty)> {
    let mut unclaimed = Vec::new();
    for ch in chars {
        let name = ch.char_name();
        for (diff, status) in get_socket_quest_status(ch) {
            if status == SocketQuestStatus::Unclaimed {
                unclaimed.push((name.as_ref().to_owned(), diff));
            }
        }
    }
    unclaimed
}

/// Return `(min_sockets, max_sockets)` Larzuk can add to `item`, or `(0, 0)` if ineligible.
#[must_use]
pub fn get_larzuk_socket_range(item: &D2Item, resolver: &GameDataResolver<'_>) -> (u8, u8) {
    if item.is_socketed()
        || item.is_simple()
        || item.is_ear()
        || item.is_runeword()
        || item.flags.contains(ItemFlags::DISABLED)
        || item.location == ItemLocation::Socket
    {
        return (0, 0);
    }

    let ilvl = item.ext_info().map_or(99, |ext| ext.drop_level);
    let code = item.code_str();
    let max_sock = resolver.get_max_sockets(code.as_ref(), ilvl);
    if max_sock == 0 {
        return (0, 0);
    }

    match item.quality(Some(resolver.data())) {
        ItemQuality::Low | ItemQuality::Normal | ItemQuality::High => (max_sock, max_sock),
        ItemQuality::Magic => (1, max_sock.min(2)),
        ItemQuality::Set | ItemQuality::Rare | ItemQuality::Unique | ItemQuality::Crafted => (1, 1),
        ItemQuality::Unknown(_) => (0, 0),
    }
}

/// Return `(open_sockets, total_sockets)` for an already-socketed item, or `(0, 0)`.
#[must_use]
pub fn get_open_socket_info(item: &D2Item) -> (u8, u8) {
    if !item.is_socketed()
        || item.is_simple()
        || item.is_ear()
        || item.is_runeword()
        || item.flags.contains(ItemFlags::DISABLED)
        || item.location == ItemLocation::Socket
    {
        return (0, 0);
    }

    let total = item.sockets();
    let filled = item
        .gems_count()
        .max(u8::try_from(item.gem_items.len()).unwrap_or(u8::MAX));
    let open = total.saturating_sub(filled);
    if total == 0 || open == 0 {
        return (0, 0);
    }
    (open, total)
}

/// Category of socket filler used for semantic display coloring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SocketableKind {
    Rune,
    Gem,
    Jewel(ItemRarity),
}

/// A gem, rune, or jewel candidate that can be placed into a single socket.
#[derive(Debug, Clone)]
pub struct SocketableOption {
    pub label: String,
    pub code: String,
    pub loc: String,
    pub levelreq: i32,
    pub owned: bool,
    pub is_jewel: bool,
    pub kind: SocketableKind,
    pub jewel_props: Vec<ParsedProperty>,
    pub count: usize,
}

impl SocketableOption {
    /// Return properties granted by this socketable inside `parent_item`.
    #[must_use]
    pub fn props_for_item(
        &self,
        parent_item: &D2Item,
        resolver: &GameDataResolver<'_>,
    ) -> Vec<ParsedProperty> {
        if self.is_jewel {
            return self.jewel_props.clone();
        }
        let parent_code = parent_item.code_str();
        resolver.get_socket_properties_for_code(Some(parent_code.as_ref()), &self.code)
    }
}

/// Result of [`extract_socketables`].
#[derive(Debug, Clone, Default)]
pub struct ExtractedSocketables {
    pub options: Vec<SocketableOption>,
    pub rune_counts: HashMap<String, usize>,
    pub gem_counts: HashMap<String, usize>,
    pub gem_types_count: usize,
    pub jewel_count: usize,
}

/// An eligible unsocketed or open-socket item discovered in the character/stash pool.
#[derive(Debug, Clone)]
pub struct CandidateItem<'a> {
    pub item: &'a D2Item,
    pub base_name: String,
    pub loc: String,
    pub slot: &'static str,
    pub version: SaveVersion,
    pub resolver: GameDataResolver<'a>,
    pub sockets_range: (u8, u8),
    pub locality_rank: i32,
    pub base_spec: Option<ItemSpec>,
    pub open_sockets: u8,
    pub total_sockets: u8,
    pub is_theoretical_base: bool,
    pub is_theoretical_unique: bool,
    pub extra_props: &'a [ParsedProperty],
}

/// Owned metadata + synthetic [`D2Item`] for a theoretical runeword base.
#[derive(Debug, Clone)]
pub struct SyntheticBase {
    pub item: D2Item,
    pub base_name: String,
    pub loc: String,
    pub slot: &'static str,
    pub sockets: u8,
}

impl SyntheticBase {
    /// Borrow this synthetic base as a [`CandidateItem`] for runeword synthesis.
    #[must_use]
    pub fn as_candidate<'a>(
        &'a self,
        version: SaveVersion,
        resolver: GameDataResolver<'a>,
    ) -> CandidateItem<'a> {
        CandidateItem {
            item: &self.item,
            base_name: self.base_name.clone(),
            loc: self.loc.clone(),
            slot: self.slot,
            version,
            resolver,
            sockets_range: (self.sockets, self.sockets),
            locality_rank: 10_000,
            base_spec: None,
            open_sockets: self.sockets,
            total_sockets: self.sockets,
            is_theoretical_base: true,
            is_theoretical_unique: false,
            extra_props: &[],
        }
    }
}

/// Owned metadata + synthetic [`D2Item`] and resolved properties for a theoretical unique item.
#[derive(Debug, Clone)]
pub struct SyntheticUnique {
    pub item: D2Item,
    pub base_name: String,
    pub loc: String,
    pub slot: &'static str,
    pub open_sockets: u8,
    pub max_larzuk_sockets: u8,
    pub extra_props: Vec<ParsedProperty>,
}

impl SyntheticUnique {
    /// Borrow this synthetic unique as a [`CandidateItem`] for standalone + socket evaluation.
    #[must_use]
    pub fn as_candidate<'a>(
        &'a self,
        version: SaveVersion,
        resolver: GameDataResolver<'a>,
    ) -> CandidateItem<'a> {
        let sockets_range = if self.open_sockets > 0 {
            (self.open_sockets, self.open_sockets)
        } else {
            (self.max_larzuk_sockets, self.max_larzuk_sockets)
        };
        CandidateItem {
            item: &self.item,
            base_name: self.base_name.clone(),
            loc: self.loc.clone(),
            slot: self.slot,
            version,
            resolver,
            sockets_range,
            locality_rank: 10_001,
            base_spec: None,
            open_sockets: self.open_sockets,
            total_sockets: self.open_sockets.max(self.max_larzuk_sockets),
            is_theoretical_base: false,
            is_theoretical_unique: true,
            extra_props: &self.extra_props,
        }
    }
}

type PropKey = Vec<(u16, i64, Vec<i64>)>;

fn item_props_key(props: &[ParsedProperty]) -> PropKey {
    props
        .iter()
        .map(|p| (p.stat_id.raw(), p.value, p.params.clone()))
        .collect()
}

fn is_jewel_code(code: &str) -> bool {
    code.eq_ignore_ascii_case("jew") || code.eq_ignore_ascii_case("cjw")
}

fn format_jewel_label(
    item: &D2Item,
    resolver: &GameDataResolver<'_>,
    version: SaveVersion,
) -> String {
    let base_title = get_item_display_name(item, resolver);
    let props = collect_item_properties(item, resolver, version, None, true);
    let prop_strs = format_summary_properties(&props, resolver, None);
    if prop_strs.is_empty() {
        base_title
    } else {
        format!("{base_title} ({})", prop_strs.join(", "))
    }
}

/// Options controlling socketable extraction in [`extract_socketables_excluding`].
#[derive(Debug, Default)]
pub struct ExtractSocketablesOptions<'a> {
    pub theoretical: bool,
    pub ignore_ids: &'a [u32],
    pub exclude_equipped: &'a [String],
    pub is_merc: bool,
}

/// Collect owned (and optionally theoretical) gems, runes, and jewels from the pool.
#[must_use]
pub fn extract_socketables(
    primary_char: &D2SStruct,
    extra_chars: &[D2SStruct],
    stashes: &[SharedStash],
    resolver: GameDataResolver<'_>,
    theoretical: bool,
) -> ExtractedSocketables {
    extract_socketables_excluding(
        primary_char,
        extra_chars,
        stashes,
        resolver,
        &ExtractSocketablesOptions {
            theoretical,
            ..ExtractSocketablesOptions::default()
        },
    )
}

/// Collect owned (and optionally theoretical) gems, runes, and jewels from the pool,
/// omitting any item (such as a jewel) whose GUID is in `opts.ignore_ids` and omitting inventory
/// items of characters matched by `opts.exclude_equipped`.
#[must_use]
pub fn extract_socketables_excluding(
    primary_char: &D2SStruct,
    extra_chars: &[D2SStruct],
    stashes: &[SharedStash],
    resolver: GameDataResolver<'_>,
    opts: &ExtractSocketablesOptions<'_>,
) -> ExtractedSocketables {
    let theoretical = opts.theoretical;
    let ignore_ids = opts.ignore_ids;
    let exclude_equipped = opts.exclude_equipped;
    let is_merc = opts.is_merc;
    let resolver = resolver.for_version(primary_char.version.or_default_d2r());
    let mut rune_counts: HashMap<String, usize> = HashMap::new();
    let mut gem_counts: HashMap<String, usize> = HashMap::new();
    let mut code_locs: HashMap<String, (i32, String)> = HashMap::new();
    let mut jewel_map: HashMap<(PropKey, i32), (i32, SocketableOption)> = HashMap::new();
    let mut jewel_count = 0usize;

    let mut record_loc = |code: String, rank: i32, loc: String| {
        if code_locs
            .get(&code)
            .is_none_or(|(prev_rank, _)| rank < *prev_rank)
        {
            code_locs.insert(code, (rank, loc));
        }
    };

    let pool_entries = if is_merc {
        collect_merc_pool_items(
            primary_char,
            extra_chars,
            stashes,
            resolver,
            exclude_equipped,
        )
    } else {
        collect_pool_items_excluding(
            Some(primary_char),
            extra_chars,
            stashes,
            resolver,
            false,
            exclude_equipped,
        )
    };
    for entry in pool_entries {
        if matches!(
            entry.item.location,
            ItemLocation::Equipped | ItemLocation::Socket
        ) || is_ignored_item(entry.item, ignore_ids)
        {
            continue;
        }
        let raw_code = entry.item.code_str();
        let code_trimmed = raw_code.trim();
        let code = code_trimmed.to_ascii_lowercase();
        let item_code = ItemCode::from_str_padded(code_trimmed);

        if is_jewel_code(&code) {
            jewel_count += 1;
            let raw_props = entry.item.type_specific_info().map_or_else(Vec::new, |tp| {
                tp.property_list
                    .parsed_properties_for(entry.version, entry.resolver.data())
            });
            if raw_props.is_empty() {
                continue;
            }
            let props_key = item_props_key(&raw_props);
            let lvlreq = item_levelreq(entry.item, &entry.resolver);
            let dedup_key = (props_key, lvlreq);
            match jewel_map.get_mut(&dedup_key) {
                Some((prev_rank, prev_opt)) => {
                    prev_opt.count += 1;
                    if entry.locality_rank < *prev_rank {
                        let new_count = prev_opt.count;
                        *prev_rank = entry.locality_rank;
                        *prev_opt = SocketableOption {
                            label: format_jewel_label(entry.item, &entry.resolver, entry.version),
                            code,
                            loc: entry.loc,
                            levelreq: lvlreq,
                            owned: true,
                            is_jewel: true,
                            kind: SocketableKind::Jewel(map_item_rarity(entry.item.quality(None))),
                            jewel_props: raw_props,
                            count: new_count,
                        };
                    }
                }
                None => {
                    let label = format_jewel_label(entry.item, &entry.resolver, entry.version);
                    let kind = SocketableKind::Jewel(map_item_rarity(entry.item.quality(None)));
                    jewel_map.insert(
                        dedup_key,
                        (
                            entry.locality_rank,
                            SocketableOption {
                                label,
                                code,
                                loc: entry.loc,
                                levelreq: lvlreq,
                                owned: true,
                                is_jewel: true,
                                kind,
                                jewel_props: raw_props,
                                count: 1,
                            },
                        ),
                    );
                }
            }
        } else if is_rune_code(item_code) || RUNE_CODES_STR.contains(&code.as_str()) {
            *rune_counts.entry(code.clone()).or_insert(0) += entry.stack_count;
            record_loc(code, entry.locality_rank, entry.loc);
        } else if is_gem_code(item_code) {
            *gem_counts.entry(code.clone()).or_insert(0) += entry.stack_count;
            record_loc(code, entry.locality_rank, entry.loc);
        }
    }

    let mut combined: BTreeMap<&str, usize> = BTreeMap::new();
    for (k, &v) in &rune_counts {
        combined.insert(k.as_str(), v);
    }
    for (k, &v) in &gem_counts {
        combined.insert(k.as_str(), v);
    }

    let mut options: Vec<SocketableOption> = Vec::new();
    for (code, count) in combined {
        if count == 0 {
            continue;
        }
        let info = resolver.data().get_item(code);
        let fallback = info.map_or(code, |i| i.name.as_str());
        let label = resolver.get_localized_item_name(code, fallback).to_owned();
        let loc = code_locs.remove(code).map(|(_, l)| l).unwrap_or_default();
        let kind = if rune_counts.contains_key(code) {
            SocketableKind::Rune
        } else {
            SocketableKind::Gem
        };
        options.push(SocketableOption {
            label,
            code: code.to_owned(),
            loc,
            levelreq: info.map_or(0, |i| i.levelreq),
            owned: true,
            is_jewel: false,
            kind,
            jewel_props: Vec::new(),
            count,
        });
    }

    let mut jewels: Vec<(i32, SocketableOption)> = jewel_map.into_values().collect();
    jewels.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.label.cmp(&b.1.label)));
    options.extend(jewels.into_iter().map(|(_, opt)| opt));

    if theoretical {
        for &code in THEORETICAL_GEM_CODES.iter().chain(RUNE_CODES_STR.iter()) {
            if rune_counts.contains_key(code) || gem_counts.contains_key(code) {
                continue;
            }
            let Some(info) = resolver.data().get_item(code) else {
                continue;
            };
            let label = resolver
                .get_localized_item_name(code, &info.name)
                .to_owned();
            let kind = if RUNE_CODES_STR.contains(&code) {
                SocketableKind::Rune
            } else {
                SocketableKind::Gem
            };
            options.push(SocketableOption {
                label,
                code: code.to_owned(),
                loc: "Theoretical".to_owned(),
                levelreq: info.levelreq,
                owned: false,
                is_jewel: false,
                kind,
                jewel_props: Vec::new(),
                count: 0,
            });
        }
    }

    let gem_types_count = gem_counts.len();
    ExtractedSocketables {
        options,
        rune_counts,
        gem_counts,
        gem_types_count,
        jewel_count,
    }
}

#[derive(Debug, PartialEq, Eq, Hash)]
enum CandidateDedupKey {
    Base {
        code: String,
        is_ethereal: bool,
        sock_range: (u8, u8),
        total_sockets: u8,
        defence: i32,
        props: PropKey,
    },
    MagicPlus {
        display_name: String,
        code: String,
        is_ethereal: bool,
        quality: ItemQuality,
        sock_range: (u8, u8),
        total_sockets: u8,
        defence: i32,
        props: PropKey,
    },
}

fn candidate_dedup_key(
    item: &D2Item,
    display_name: &str,
    sock_range: (u8, u8),
    resolver: &GameDataResolver<'_>,
    version: SaveVersion,
    total_sockets: u8,
) -> CandidateDedupKey {
    let base_props = collect_item_properties(item, resolver, version, None, false);
    let defence = item
        .type_specific_info()
        .filter(|tp| tp.defence.is_some())
        .map_or(0, |tp| tp.defence_value(resolver.data()));
    let quality = item.quality(Some(resolver.data()));
    let code = item.code_str().trim().to_ascii_lowercase();
    let props = item_props_key(&base_props);
    if matches!(
        quality,
        ItemQuality::Low | ItemQuality::Normal | ItemQuality::High
    ) {
        CandidateDedupKey::Base {
            code,
            is_ethereal: item.is_ethereal(),
            sock_range,
            total_sockets,
            defence,
            props,
        }
    } else {
        CandidateDedupKey::MagicPlus {
            display_name: display_name.to_owned(),
            code,
            is_ethereal: item.is_ethereal(),
            quality,
            sock_range,
            total_sockets,
            defence,
            props,
        }
    }
}

/// Options and shared extraction state for [`collect_eligible_items`].
pub struct CollectEligibleOptions<'a> {
    pub kept_slots: &'a BTreeSet<&'static str>,
    pub ctx: &'a ExtractionContext,
    pub formulas: &'a SkillFormulas,
    pub set_group_ids: &'a mut HashMap<String, engine::SetId>,
    pub global_set_cache: &'a mut GlobalSetCache,
    pub ignore_reqs: bool,
    pub no_quest: bool,
    pub exclude_equipped: &'a [String],
    pub include_merc_equipped: bool,
    pub ignore_ids: &'a [u32],
}

/// Find deduplicated, class-equippable items eligible for Larzuk or open-socket filling.
#[must_use]
pub fn collect_eligible_items<'a>(
    primary_char: &'a D2SStruct,
    extra_chars: &'a [D2SStruct],
    stashes: &'a [SharedStash],
    resolver: GameDataResolver<'a>,
    opts: &mut CollectEligibleOptions<'_>,
) -> Vec<CandidateItem<'a>> {
    let keep_all = opts.kept_slots.len() == ALL_GEAR_SLOTS.len();
    let mut dedup: HashMap<CandidateDedupKey, CandidateItem<'a>> = HashMap::new();

    let pool_entries = if opts.ctx.is_merc() {
        collect_merc_pool_items(
            primary_char,
            extra_chars,
            stashes,
            resolver,
            opts.exclude_equipped,
        )
    } else {
        collect_pool_items_with_options(
            Some(primary_char),
            extra_chars,
            stashes,
            resolver,
            true,
            opts.exclude_equipped,
            opts.include_merc_equipped,
        )
    };
    for entry in pool_entries {
        if entry.item.location == ItemLocation::Socket
            || (keep_all && !entry.is_active_primary)
            || is_ignored_item(entry.item, opts.ignore_ids)
        {
            continue;
        }
        if item_levelreq(entry.item, &entry.resolver) > opts.ctx.char_level {
            continue;
        }
        let (sock_range, open_s, total_s) = if opts.no_quest {
            let (open, total) = get_open_socket_info(entry.item);
            if open == 0 {
                continue;
            }
            ((open, open), open, total)
        } else {
            let range = get_larzuk_socket_range(entry.item, &entry.resolver);
            if range.1 == 0 {
                continue;
            }
            (range, 0, 0)
        };

        let Some((slot, _, _)) = (if let Some(mk) = opts.ctx.merc_kind {
            classify_merc_slot(entry.item, &entry.resolver, mk)
        } else {
            classify_slot(entry.item, &entry.resolver, opts.ctx.char_class)
        }) else {
            continue;
        };
        if !SOCKETABLE_SLOTS.contains(&slot)
            || (!entry.is_active_primary && opts.kept_slots.contains(slot))
        {
            continue;
        }

        let display_name = get_item_display_name(entry.item, &entry.resolver);
        let d_key = candidate_dedup_key(
            entry.item,
            &display_name,
            sock_range,
            &entry.resolver,
            entry.version,
            total_s,
        );
        if dedup
            .get(&d_key)
            .is_some_and(|prev| entry.locality_rank >= prev.locality_rank)
        {
            continue;
        }

        let item_opts = ItemToSpecOptions {
            skip_useful_check: true,
            ignore_reqs: opts.ignore_reqs,
            ..ItemToSpecOptions::default()
        };
        let extract_env = ExtractEnv {
            resolver: &entry.resolver,
            formulas: opts.formulas,
            version: entry.version,
            ctx: opts.ctx,
        };
        let base_spec = match item_to_spec(
            entry.item,
            &entry.loc,
            &extract_env,
            Some(&mut *opts.set_group_ids),
            Some(&mut *opts.global_set_cache),
            &item_opts,
        ) {
            Some(ExtractedSpec::Item(spec)) => Some(*spec),
            _ => None,
        };

        dedup.insert(
            d_key,
            CandidateItem {
                item: entry.item,
                base_name: display_name,
                loc: entry.loc,
                slot,
                version: entry.version,
                resolver: entry.resolver,
                sockets_range: sock_range,
                locality_rank: entry.locality_rank,
                base_spec,
                open_sockets: open_s,
                total_sockets: total_s,
                is_theoretical_base: false,
                is_theoretical_unique: false,
                extra_props: &[],
            },
        );
    }

    let mut out: Vec<CandidateItem<'a>> = dedup.into_values().collect();
    out.sort_by(|a, b| {
        a.locality_rank
            .cmp(&b.locality_rank)
            .then_with(|| a.base_name.cmp(&b.base_name))
    });
    out
}

/// Best-in-slot automod all-resistance value for synthetic white Paladin shields (`ashd`).
const THEORETICAL_PALADIN_SHIELD_ALL_RES: i32 = 45;

fn rw_matches_base_type(
    rw: &RuneWordInfo,
    item_type: &str,
    resolver: &GameDataResolver<'_>,
) -> bool {
    if rw.itypes.is_empty() {
        return false;
    }
    if !rw
        .itypes
        .iter()
        .any(|it_code| resolver.is_descendant(item_type, it_code))
    {
        return false;
    }
    !rw.etypes
        .iter()
        .any(|et_code| resolver.is_descendant(item_type, et_code))
}

fn rw_is_eth_safe(rw: &RuneWordInfo, resolver: &GameDataResolver<'_>) -> bool {
    if rw.rune_codes.iter().any(|rc| rc == "r33") {
        return true;
    }
    let props: Vec<ParsedProperty> = rw
        .mods
        .iter()
        .flat_map(|m| resolver.set_mod_to_properties(m))
        .collect();
    has_eth_safe_prop(&props)
}

fn rw_is_affordable(
    rw: &RuneWordInfo,
    rune_counts: &HashMap<String, usize>,
    gem_counts: &HashMap<String, usize>,
) -> bool {
    let mut req_order: Vec<(&str, usize)> = Vec::new();
    for rc in &rw.rune_codes {
        if let Some((_, cnt)) = req_order.iter_mut().find(|(k, _)| *k == rc.as_str()) {
            *cnt += 1;
        } else {
            req_order.push((rc.as_str(), 1));
        }
    }
    let has_runes = req_order
        .iter()
        .all(|&(rc, needed)| rune_counts.get(rc).copied().unwrap_or(0) >= needed);
    has_runes || plan_runeword_cube_up(&req_order, rune_counts, gem_counts).is_some()
}

fn build_synthetic_base_item(
    info: &ItemTypeInfo,
    sockets: u8,
    is_ethereal: bool,
    paladin_shield_res: i32,
    resolver: &GameDataResolver<'_>,
    version: SaveVersion,
) -> D2Item {
    let mut flags = ItemFlags::IDENTIFIED | ItemFlags::SOCKETED;
    if is_ethereal {
        flags |= ItemFlags::ETHEREAL;
    }
    let defence = if info.maxac > 0 {
        let base_def = if is_ethereal {
            (info.maxac * 3) / 2
        } else {
            info.maxac
        };
        let save_add = resolver
            .data()
            .get_stat(StatId::ARMOR_CLASS)
            .map_or(10, |s| s.save_add);
        u32::try_from((base_def + save_add).max(0)).ok()
    } else {
        None
    };
    let max_durability = if info.nodurability {
        Some(0)
    } else if info.durability > 0 {
        u32::try_from(info.durability).ok()
    } else {
        None
    };
    let mut property_list = PropertyList::new(version);
    if paladin_shield_res > 0 {
        for stat_id in [StatId(39), StatId(41), StatId(43), StatId(45)] {
            property_list.properties.push(RawProperty {
                stat_id,
                layer: 0,
                value: i64::from(paladin_shield_res),
            });
        }
    }
    D2Item {
        version,
        flags,
        item_version: 101,
        location: ItemLocation::Stored,
        position: 0,
        column: 0,
        row: 0,
        stored_in: StoredIn::Stash,
        payload: ItemPayload::Item(Box::new(ItemInfo {
            code: ItemCode::from_str_padded(&info.code),
            ext_info: Some(ExtItemInfo {
                gems: 0,
                guid: 0,
                drop_level: 85,
                quality: ItemQuality::Normal,
                var_gfx: None,
                item_class: None,
                quality_data: QualityData::None,
                rune_id: None,
                person_name: Vec::new(),
                monster_id: None,
                spell_id: None,
            }),
            gold: None,
            has_rand: false,
            timestamp_flag: Vec::new(),
            realm_data: Vec::new(),
            stash_stack_size: None,
            quest_difficulty: 0,
            type_specific_info: Some(TypeSpecificInfo {
                defence,
                max_durability,
                current_durability: max_durability,
                sockets_count: Some(sockets),
                quantity: None,
                property_list,
                set_properties: [None, None, None, None, None],
                runeword_property_list: None,
            }),
        })),
        chronicle: None,
        gem_items: Vec::new(),
    }
}

/// Precompute the Pareto-optimal theoretical white/grey base items across all applicable runewords.
///
/// For each active runeword matching `ctx.char_level` (and affordable when `!theoretical_runes`),
/// selects only non-dominated bases along the relevant stat frontier (defense/block/smite/damage/
/// speed vs Str/Dex requirements) and deduplicates the resulting `(code, sockets, ethereal)` set.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn synthesize_theoretical_bases(
    resolver: GameDataResolver<'_>,
    version: SaveVersion,
    ctx: &ExtractionContext,
    kept_slots: &BTreeSet<&'static str>,
    rune_counts: &HashMap<String, usize>,
    gem_counts: &HashMap<String, usize>,
    theoretical_runes: bool,
    ignore_reqs: bool,
) -> Vec<SyntheticBase> {
    struct BaseEntry<'a> {
        info: &'a ItemTypeInfo,
        item_type: String,
        slot: &'static str,
        max_sock: u8,
        is_paladin_shield: bool,
    }

    let mut all_bases: Vec<BaseEntry<'_>> = Vec::new();
    for info in resolver.data().items.values() {
        if !info.spawnable
            || info.quest != 0
            || info.gemsockets < 2
            || info.levelreq > ctx.char_level
        {
            continue;
        }
        let raw_type = info.item_class.trim();
        if raw_type.is_empty() {
            continue;
        }
        let Some((slot, _, _)) = ctx.merc_kind.map_or_else(
            || classify_slot_by_code(&info.code, &resolver, ctx.char_class),
            |mk| classify_merc_slot_by_code(&info.code, &resolver, mk),
        ) else {
            continue;
        };
        if !SOCKETABLE_SLOTS.contains(&slot) || kept_slots.contains(slot) {
            continue;
        }
        let max_sock = resolver
            .get_max_sockets(&info.code, 85)
            .min(info.gemsockets);
        if max_sock < 2 {
            continue;
        }
        let item_type = raw_type.to_ascii_lowercase();
        let is_paladin_shield = slot == "shield" && resolver.is_descendant(&item_type, "ashd");
        all_bases.push(BaseEntry {
            info,
            item_type,
            slot,
            max_sock,
            is_paladin_shield,
        });
    }
    all_bases.sort_by(|a, b| a.info.code.cmp(&b.info.code));

    let is_caster = !ctx.is_merc()
        && (ctx.char_class == CharClass::Sorceress
            || ctx.pal_offense == engine::OffenseProfile::Caster);
    let is_smite = !ctx.is_merc()
        && ctx.char_class == CharClass::Paladin
        && ctx.pal_offense == engine::OffenseProfile::Smite;

    // Key: (base_code, sockets, is_ethereal) -> (info, slot, is_paladin_shield)
    let mut selected: BTreeMap<(String, u8, bool), (&ItemTypeInfo, &'static str, bool)> =
        BTreeMap::new();

    for rw in &resolver.data().active_runewords {
        let Ok(n_sock) = u8::try_from(rw.rune_codes.len()) else {
            continue;
        };
        if n_sock < 2 || rw.itypes.is_empty() {
            continue;
        }
        let rw_lvlreq = rw
            .rune_codes
            .iter()
            .map(|rc| {
                resolver
                    .data()
                    .get_item(rc.as_str())
                    .map_or(0, |info| info.levelreq)
            })
            .max()
            .unwrap_or(0);
        if rw_lvlreq > ctx.char_level {
            continue;
        }
        if !theoretical_runes && !rw_is_affordable(rw, rune_counts, gem_counts) {
            continue;
        }

        let eth_modes: &[bool] = if ctx.is_merc() || rw_is_eth_safe(rw, &resolver) {
            &[false, true]
        } else {
            &[false]
        };

        for &want_eth in eth_modes {
            type BaseGroupMap<'a, 'b> =
                BTreeMap<(&'static str, String), Vec<(&'b BaseEntry<'a>, [i32; 5])>>;
            let mut groups: BaseGroupMap<'_, '_> = BTreeMap::new();
            for base in &all_bases {
                if base.max_sock < n_sock
                    || (want_eth && base.info.nodurability)
                    || (ctx.is_merc() && !want_eth && !base.info.nodurability)
                    || !rw_matches_base_type(rw, &base.item_type, &resolver)
                {
                    continue;
                }
                let info = base.info;
                let eff_reqstr = if ignore_reqs {
                    0
                } else {
                    (info.reqstr - if want_eth { 10 } else { 0 }).max(0)
                };
                let eff_reqdex = if ignore_reqs {
                    0
                } else {
                    (info.reqdex - if want_eth { 10 } else { 0 }).max(0)
                };
                let eff_def = if want_eth {
                    (info.maxac * 3) / 2
                } else {
                    info.maxac
                };

                let (group_key, score) = match base.slot {
                    "armor" | "helm" => (String::new(), [eff_def, -eff_reqstr, 0, 0, 0]),
                    "shield" => {
                        let smite_2x = if is_smite {
                            info.mindam + info.maxdam
                        } else {
                            0
                        };
                        (
                            String::new(),
                            [
                                eff_def,
                                info.block,
                                smite_2x,
                                i32::from(base.is_paladin_shield),
                                -eff_reqstr,
                            ],
                        )
                    }
                    _ => {
                        if is_caster {
                            (String::new(), [-eff_reqstr, -eff_reqdex, 0, 0, 0])
                        } else if is_smite {
                            // Smite requires a shield and ignores weapon base damage; only WSM and reqs matter.
                            if base.slot == "weapon2h" {
                                continue;
                            }
                            (String::new(), [-info.speed, -eff_reqstr, -eff_reqdex, 0, 0])
                        } else {
                            // Skip bows/crossbows for melee Paladin.
                            if !ctx.is_merc()
                                && (resolver.is_descendant(&base.item_type, "bow")
                                    || resolver.is_descendant(&base.item_type, "xbw"))
                            {
                                continue;
                            }
                            let avg_dmg_2x = if base.slot == "weapon2h" {
                                info.two_hand_mindam + info.two_hand_maxdam
                            } else {
                                info.mindam + info.maxdam
                            };
                            let eff_dmg_2x = if want_eth {
                                (avg_dmg_2x * 3) / 2
                            } else {
                                avg_dmg_2x
                            };
                            let wclass = if ctx.is_merc() {
                                String::new()
                            } else if base.slot == "weapon2h" && !info.two_handed_wclass.is_empty()
                            {
                                info.two_handed_wclass.clone()
                            } else {
                                info.wclass.clone()
                            };
                            (
                                wclass,
                                [eff_dmg_2x, -info.speed, -eff_reqstr, -eff_reqdex, 0],
                            )
                        }
                    }
                };
                groups
                    .entry((base.slot, group_key))
                    .or_default()
                    .push((base, score));
            }

            // Pareto-prune each group: keep only bases not dominated by another base in the group.
            for ((_slot, _gk), mut entries) in groups {
                entries.sort_by(|(ba, sa), (bb, sb)| {
                    sb.cmp(sa)
                        .then_with(|| ba.info.reqstr.cmp(&bb.info.reqstr))
                        .then_with(|| ba.info.reqdex.cmp(&bb.info.reqdex))
                        .then_with(|| ba.info.code.cmp(&bb.info.code))
                });
                let mut frontier: Vec<(&BaseEntry<'_>, [i32; 5])> = Vec::new();
                for (base, score) in entries {
                    let dominated = frontier
                        .iter()
                        .any(|(_, fs)| fs.iter().zip(score.iter()).all(|(a, b)| a >= b));
                    if !dominated {
                        frontier.push((base, score));
                    }
                }
                for (base, _) in frontier {
                    selected
                        .entry((base.info.code.clone(), n_sock, want_eth))
                        .or_insert((base.info, base.slot, base.is_paladin_shield));
                }
            }
        }
    }

    selected
        .into_iter()
        .map(
            |((code, sockets, is_eth), (info, slot, is_paladin_shield))| {
                let pal_res = if is_paladin_shield {
                    THEORETICAL_PALADIN_SHIELD_ALL_RES
                } else {
                    0
                };
                let item =
                    build_synthetic_base_item(info, sockets, is_eth, pal_res, &resolver, version);
                let base_name = resolver
                    .get_localized_item_name(&code, &info.name)
                    .to_owned();
                let loc = match (is_eth, is_paladin_shield) {
                    (true, true) => format!("Theoretical Eth Base, +{pal_res} Res"),
                    (false, true) => format!("Theoretical Base, +{pal_res} Res"),
                    (true, false) => "Theoretical Eth Base".to_owned(),
                    (false, false) => "Theoretical Base".to_owned(),
                };
                SyntheticBase {
                    item,
                    base_name,
                    loc,
                    slot,
                    sockets,
                }
            },
        )
        .collect()
}

fn roll_unique_mod_value(min_val: i32, max_val: i32, max_rolls: bool) -> i32 {
    let lo = min_val.min(max_val);
    let hi = min_val.max(max_val);
    if max_rolls { hi } else { lo + (hi - lo) / 2 }
}

fn is_fixed_range_unique_mod(code: &str, resolver: GameDataResolver<'_>) -> bool {
    if matches!(
        code,
        "dmg-fire" | "dmg-ltng" | "dmg-cold" | "dmg-pois" | "dmg-norm" | "dmg-elem" | "dmg-mag"
    ) {
        return true;
    }
    resolver
        .data()
        .get_property_by_code(code)
        .and_then(|p| p.slots.first())
        .is_some_and(|s0| matches!(s0.func, 11 | 17 | 19))
}

fn build_synthetic_unique_item(
    u: &UniqueItemInfo,
    info: &ItemTypeInfo,
    max_sock: u8,
    max_rolls: bool,
    resolver: GameDataResolver<'_>,
    version: SaveVersion,
) -> (D2Item, u8, Vec<ParsedProperty>) {
    let mut is_ethereal = false;
    let mut has_ed_def = false;
    let mut open_sockets = 0u8;
    let mut props: Vec<ParsedProperty> = Vec::new();

    for m in &u.mods {
        match m.code.as_str() {
            "ethereal" => {
                is_ethereal = true;
            }
            "sock" => {
                let rolled = roll_unique_mod_value(m.min_val, m.max_val, max_rolls);
                open_sockets = u8::try_from(rolled.clamp(0, i32::from(max_sock))).unwrap_or(0);
            }
            "skill-rand" => {}
            _ => {
                if m.code == "ac%" {
                    has_ed_def = true;
                }
                let rolled_mod = if is_fixed_range_unique_mod(&m.code, resolver) {
                    m.clone()
                } else {
                    let v = roll_unique_mod_value(m.min_val, m.max_val, max_rolls);
                    SetBonusMod {
                        min_val: v,
                        max_val: v,
                        ..m.clone()
                    }
                };
                props.extend(resolver.set_mod_to_properties(&rolled_mod));
            }
        }
    }

    let mut flags = ItemFlags::IDENTIFIED;
    if is_ethereal {
        flags |= ItemFlags::ETHEREAL;
    }
    if open_sockets > 0 {
        flags |= ItemFlags::SOCKETED;
    }

    let defence = if info.maxac > 0 {
        // D2R rule: unique/set/rare armor with +% Enhanced Defense rolls maxac + 1 base defense.
        let base_ac = if has_ed_def {
            info.maxac + 1
        } else if max_rolls {
            info.maxac
        } else {
            info.minac + (info.maxac - info.minac) / 2
        };
        let eff_ac = if is_ethereal {
            (base_ac * 3) / 2
        } else {
            base_ac
        };
        let save_add = resolver
            .data()
            .get_stat(StatId::ARMOR_CLASS)
            .map_or(10, |s| s.save_add);
        u32::try_from((eff_ac + save_add).max(0)).ok()
    } else {
        None
    };

    let max_durability = if info.nodurability {
        Some(0)
    } else if info.durability > 0 {
        u32::try_from(info.durability).ok()
    } else {
        None
    };

    let item = D2Item {
        version,
        flags,
        item_version: 101,
        location: ItemLocation::Stored,
        position: 0,
        column: 0,
        row: 0,
        stored_in: StoredIn::Stash,
        payload: ItemPayload::Item(Box::new(ItemInfo {
            code: ItemCode::from_str_padded(&info.code),
            ext_info: Some(ExtItemInfo {
                gems: 0,
                guid: 0,
                drop_level: 85,
                quality: ItemQuality::Unique,
                var_gfx: None,
                item_class: None,
                quality_data: QualityData::Unique(u.unique_id),
                rune_id: None,
                person_name: Vec::new(),
                monster_id: None,
                spell_id: None,
            }),
            gold: None,
            has_rand: false,
            timestamp_flag: Vec::new(),
            realm_data: Vec::new(),
            stash_stack_size: None,
            quest_difficulty: 0,
            type_specific_info: Some(TypeSpecificInfo {
                defence,
                max_durability,
                current_durability: max_durability,
                sockets_count: (open_sockets > 0).then_some(open_sockets),
                quantity: None,
                property_list: PropertyList::new(version),
                set_properties: [None, None, None, None, None],
                runeword_property_list: None,
            }),
        })),
        chronicle: None,
        gem_items: Vec::new(),
    };

    (item, open_sockets, props)
}

/// Synthesize all spawnable unique items applicable to `ctx` with either average (midpoint) or
/// maximum rolls (`max_rolls == true`).
///
/// Includes both socketable slots (helms, armors, shields, weapons) and non-socketable equipment
/// slots (amulets, rings, belts, gloves, boots), skipping charms, jewels, and `kept_slots`.
#[must_use]
pub fn synthesize_theoretical_uniques(
    resolver: GameDataResolver<'_>,
    version: SaveVersion,
    ctx: &ExtractionContext,
    kept_slots: &BTreeSet<&'static str>,
    max_rolls: bool,
) -> Vec<SyntheticUnique> {
    let mut uniques: Vec<&UniqueItemInfo> = resolver
        .data()
        .unique_items
        .values()
        .filter(|u| {
            u.spawnable && !u.disabled && !u.code.is_empty() && u.levelreq <= ctx.char_level
        })
        .collect();
    uniques.sort_by_key(|u| u.unique_id);

    let loc = if max_rolls {
        "Theoretical Unique (max)".to_owned()
    } else {
        "Theoretical Unique".to_owned()
    };

    let mut out = Vec::new();
    for u in uniques {
        let Some(info) = resolver.data().get_item(u.code.as_str()) else {
            continue;
        };
        if info.quest != 0 {
            continue;
        }
        let Some((slot, _, _)) = ctx.merc_kind.map_or_else(
            || classify_slot_by_code(&info.code, &resolver, ctx.char_class),
            |mk| classify_merc_slot_by_code(&info.code, &resolver, mk),
        ) else {
            continue;
        };
        if kept_slots.contains(slot) {
            continue;
        }
        let max_sock = if SOCKETABLE_SLOTS.contains(&slot) {
            resolver
                .get_max_sockets(&info.code, 85)
                .min(info.gemsockets)
        } else {
            0
        };
        let (item, open_sockets, extra_props) =
            build_synthetic_unique_item(u, info, max_sock, max_rolls, resolver, version);
        let max_larzuk_sockets = if open_sockets == 0 && max_sock > 0 {
            1
        } else {
            0
        };
        let unique_name = resolver.get_localized_unique_name(u.unique_id);
        let unique_display = if unique_name.is_empty() {
            u.index.as_str()
        } else {
            unique_name
        };
        let base_type_name = resolver
            .get_localized_item_name(&info.code, &info.name)
            .to_owned();
        let base_name = format!("{unique_display} ({base_type_name})");
        out.push(SyntheticUnique {
            item,
            base_name,
            loc: loc.clone(),
            slot,
            open_sockets,
            max_larzuk_sockets,
            extra_props,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use d2savior_core::io::{load_d2i, load_d2s};
    use d2savior_core::loader::{FsDataSource, GameData};

    use super::*;
    use crate::extract::resolve_extraction_context;

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("workspace root")
    }

    #[test]
    fn scans_socket_quests_socketables_and_candidates() {
        let root = workspace_root();
        let src = FsDataSource::new(root.join("data"));
        let game_data = GameData::load(&src).expect("load game data");
        let formulas = SkillFormulas::load(&src).expect("load skill formulas");
        let resolver = GameDataResolver::new(&game_data, None, SaveVersion::D2R_3X);

        let (sorc, _) =
            load_d2s(root.join("tests/fixtures/Sorc.d2s"), &game_data).expect("load Sorc.d2s");
        let stash = load_d2i(
            root.join("tests/fixtures/ModernSharedStashSoftCoreV2.d2i"),
            &game_data,
        )
        .expect("load stash")
        .0
        .into_stash()
        .expect("expected stash");

        let quests = get_socket_quest_status(&sorc);
        assert_eq!(quests.len(), 3);

        let sock = extract_socketables(&sorc, &[], std::slice::from_ref(&stash), resolver, false);
        assert!(!sock.options.is_empty(), "expected owned runes/gems/jewels");

        let sock_theo =
            extract_socketables(&sorc, &[], std::slice::from_ref(&stash), resolver, true);
        assert!(sock_theo.options.len() > sock.options.len());

        let ctx = resolve_extraction_context(&sorc, None, None, None, 1, None);
        let kept = BTreeSet::new();
        let mut sg = HashMap::new();
        let mut gsc = GlobalSetCache::new();
        let cands = collect_eligible_items(
            &sorc,
            &[],
            std::slice::from_ref(&stash),
            resolver,
            &mut CollectEligibleOptions {
                kept_slots: &kept,
                ctx: &ctx,
                formulas: &formulas,
                set_group_ids: &mut sg,
                global_set_cache: &mut gsc,
                ignore_reqs: false,
                no_quest: false,
                exclude_equipped: &[],
                include_merc_equipped: true,
                ignore_ids: &[],
            },
        );
        assert!(!cands.is_empty(), "expected Larzuk-eligible candidates");
    }

    #[test]
    fn larzuk_range_and_open_socket_edge_cases() {
        use d2savior_core::item::ItemPayload;

        let root = workspace_root();
        let src = FsDataSource::new(root.join("data"));
        let game_data = GameData::load(&src).expect("load game data");
        let resolver = GameDataResolver::new(&game_data, None, SaveVersion::D2R_3X);
        let (sorc, _) =
            load_d2s(root.join("tests/fixtures/Sorc.d2s"), &game_data).expect("load Sorc.d2s");

        let template = sorc
            .item_list
            .items
            .iter()
            .find(|it| it.ext_info().is_some() && it.type_specific_info().is_some())
            .expect("at least one extended item")
            .clone();

        let make_monarch = |quality: ItemQuality, socketed: bool, sockets: u8, filled: u8| {
            let mut item = template.clone();
            item.flags = ItemFlags::IDENTIFIED;
            if socketed {
                item.flags |= ItemFlags::SOCKETED;
            }
            item.location = ItemLocation::Stored;
            item.gem_items.clear();
            if let ItemPayload::Item(ref mut info) = item.payload {
                info.code = ItemCode::from_str_padded("uit");
                let ext = info.ext_info.as_mut().expect("ext_info");
                ext.drop_level = 85;
                ext.quality = quality;
                ext.gems = filled;
                let ts = info
                    .type_specific_info
                    .as_mut()
                    .expect("type_specific_info");
                ts.sockets_count = if socketed { Some(sockets) } else { None };
            }
            item
        };

        // Unsocketed Monarch: Normal -> (4, 4), Magic -> (1, 2), Unique -> (1, 1).
        assert_eq!(
            get_larzuk_socket_range(&make_monarch(ItemQuality::Normal, false, 0, 0), &resolver),
            (4, 4)
        );
        assert_eq!(
            get_larzuk_socket_range(&make_monarch(ItemQuality::Magic, false, 0, 0), &resolver),
            (1, 2)
        );
        assert_eq!(
            get_larzuk_socket_range(&make_monarch(ItemQuality::Unique, false, 0, 0), &resolver),
            (1, 1)
        );

        // Already-socketed item is ineligible for Larzuk, reports open sockets.
        let open_item = make_monarch(ItemQuality::Normal, true, 4, 1);
        assert_eq!(get_larzuk_socket_range(&open_item, &resolver), (0, 0));
        assert_eq!(get_open_socket_info(&open_item), (3, 4));

        // Fully filled or runeword items have no open sockets.
        let full_item = make_monarch(ItemQuality::Normal, true, 4, 4);
        assert_eq!(get_open_socket_info(&full_item), (0, 0));

        let mut rw = make_monarch(ItemQuality::Normal, true, 4, 0);
        rw.flags |= ItemFlags::RUNEWORD;
        assert_eq!(get_larzuk_socket_range(&rw, &resolver), (0, 0));
        assert_eq!(get_open_socket_info(&rw), (0, 0));
    }

    #[test]
    fn synthesizes_pareto_optimal_theoretical_bases() {
        let root = workspace_root();
        let src = FsDataSource::new(root.join("data"));
        let game_data = GameData::load(&src).expect("load game data");
        let resolver = GameDataResolver::new(&game_data, None, SaveVersion::D2R_3X);

        let (pal, _) = load_d2s(
            root.join("tests/fixtures/paladin_snapshot/smite.d2s"),
            &game_data,
        )
        .expect("load smite.d2s");

        // Smite paladin with --theoretical --theoretical-bases (lvl 99, ignore_reqs).
        let ctx = resolve_extraction_context(&pal, Some("smite"), None, None, 1, Some(99));
        let bases = synthesize_theoretical_bases(
            resolver,
            SaveVersion::D2R_3X,
            &ctx,
            &BTreeSet::new(),
            &HashMap::new(),
            &HashMap::new(),
            true,
            true,
        );
        assert!(
            bases.len() < 80,
            "expected compact Pareto-pruned base set, got {}",
            bases.len()
        );
        // Must include a 4os Paladin shield with +45 All Res (e.g. Sacred Targe / Vortex Shield)
        // and an ethereal 4os Paladin shield for Exile (rep-dur).
        assert!(
            bases.iter().any(|b| b.slot == "shield"
                && b.sockets == 4
                && b.loc.contains("+45 Res")
                && !b.item.is_ethereal()),
            "expected non-eth 4os Paladin shield with +45 Res"
        );
        assert!(
            bases.iter().any(|b| b.slot == "shield"
                && b.sockets == 4
                && b.loc.contains("Eth Base")
                && b.loc.contains("+45 Res")),
            "expected ethereal 4os Paladin shield with +45 Res for Exile"
        );
        // Must include 5os Phase Blade for Grief.
        assert!(
            bases
                .iter()
                .any(|b| b.item.code_str().trim() == "7cr" && b.sockets == 5),
            "expected 5os Phase Blade (7cr)"
        );

        // Owned-runes-only mode with empty rune counts yields zero theoretical bases.
        let empty = synthesize_theoretical_bases(
            resolver,
            SaveVersion::D2R_3X,
            &ctx,
            &BTreeSet::new(),
            &HashMap::new(),
            &HashMap::new(),
            false,
            false,
        );
        assert!(
            empty.is_empty(),
            "owned-runes-only with no runes should synthesize no bases"
        );

        // Owned-runes-only with Spirit runes (Tal+Thul+Ort+Amn) synthesizes 4os bases.
        let mut spirit_runes = HashMap::new();
        for rc in ["r07", "r10", "r09", "r11"] {
            spirit_runes.insert(rc.to_owned(), 1);
        }
        let spirit_bases = synthesize_theoretical_bases(
            resolver,
            SaveVersion::D2R_3X,
            &ctx,
            &BTreeSet::new(),
            &spirit_runes,
            &HashMap::new(),
            false,
            false,
        );
        assert!(
            !spirit_bases.is_empty() && spirit_bases.iter().all(|b| b.sockets == 4),
            "only 4os bases should be synthesized for Spirit runes"
        );
    }

    #[test]
    fn synthesizes_theoretical_uniques_avg_and_max_rolls() {
        let root = workspace_root();
        let src = FsDataSource::new(root.join("data"));
        let gd = GameData::load(&src).expect("load data");
        let (sork, _) = load_d2s(root.join("tests/fixtures/sork.d2s"), &gd).expect("load sork");
        let ver = sork.version.or_default_d2r();
        let res = GameDataResolver::new(&gd, None, ver);

        let ctx = resolve_extraction_context(&sork, None, None, None, 1, Some(99));
        let kept = BTreeSet::new();

        let avg = synthesize_theoretical_uniques(res, ver, &ctx, &kept, false);
        let max = synthesize_theoretical_uniques(res, ver, &ctx, &kept, true);
        assert!(
            avg.len() > 200,
            "expected >200 spawnable uniques, got {}",
            avg.len()
        );
        assert_eq!(avg.len(), max.len());

        // Check Death's Fathom (+15-30% cold skill dmg: avg 22%, max 30%).
        let fathom_avg = avg
            .iter()
            .find(|u| {
                u.base_name.starts_with("Death's Fathom") || u.base_name.starts_with("Fathom")
            })
            .expect("Death's Fathom synthesized");
        let fathom_max = max
            .iter()
            .find(|u| {
                u.base_name.starts_with("Death's Fathom") || u.base_name.starts_with("Fathom")
            })
            .expect("Death's Fathom (max) synthesized");
        assert_eq!(fathom_avg.slot, "weapon");
        assert_eq!(fathom_avg.loc, "Theoretical Unique");
        assert_eq!(fathom_max.loc, "Theoretical Unique (max)");
        let cold_avg = fathom_avg
            .extra_props
            .iter()
            .find(|p| p.stat_id == StatId(331))
            .map_or(0, |p| p.value);
        let cold_max = fathom_max
            .extra_props
            .iter()
            .find(|p| p.stat_id == StatId(331))
            .map_or(0, |p| p.value);
        assert_eq!(cold_avg, 22, "expected midpoint 22% cold dmg on avg Fathom");
        assert_eq!(cold_max, 30, "expected max 30% cold dmg on max Fathom");

        // Check non-socketable slots are included (e.g. Thundergod's Vigor / Arachnid Mesh belt, Dracul's Grasp gloves).
        assert!(
            avg.iter()
                .any(|u| u.slot == "belt" && u.base_name.contains("Arachnid Mesh")),
            "expected Arachnid Mesh in belt slot"
        );
        assert!(
            avg.iter().any(|u| u.slot == "belt"
                && (u.base_name.contains("Thundergod") || u.base_name.contains("Thudergod"))),
            "expected Thundergod's Vigor in belt slot"
        );
        assert!(
            avg.iter()
                .any(|u| u.slot == "gloves" && u.base_name.contains("Dracul")),
            "expected Dracul's Grasp in gloves slot"
        );
        // Check innate sockets on Crown of Ages (1-2 sockets: avg 1, max 2).
        let coa_avg = avg
            .iter()
            .find(|u| u.base_name.contains("Crown of Ages"))
            .expect("Crown of Ages synthesized");
        let coa_max = max
            .iter()
            .find(|u| u.base_name.contains("Crown of Ages"))
            .expect("Crown of Ages (max) synthesized");
        assert_eq!(coa_avg.open_sockets, 1);
        assert_eq!(coa_max.open_sockets, 2);
    }
}
