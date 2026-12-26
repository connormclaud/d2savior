//! Larzuk Socket Quest eligibility, socketable scanning, and candidate discovery.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;

use d2savior_core::constants::{Difficulty, is_gem_code, is_rune_code};
use d2savior_core::d2s_struct::D2SStruct;
use d2savior_core::enums::{ItemLocation, ItemQuality};
use d2savior_core::item::{D2Item, ItemFlags};
use d2savior_core::item_formatter::{format_summary_properties, get_item_display_name};
use d2savior_core::models::ItemCode;
use d2savior_core::property_list::ParsedProperty;
use d2savior_core::resolver::GameDataResolver;
use d2savior_core::stash::SharedStash;
use d2savior_core::stats::collect_item_properties;
use d2savior_core::versions::SaveVersion;
use engine::{ItemRarity, ItemSpec};

use crate::common::{
    ALL_GEAR_SLOTS, collect_merc_pool_items, collect_pool_items, collect_pool_items_with_options,
    is_ignored_item, item_levelreq,
};
use crate::extract::{
    ExtractEnv, ExtractedSpec, GlobalSetCache, ItemToSpecOptions, classify_act2_merc_slot,
    classify_slot, item_to_spec, map_item_rarity,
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
        theoretical,
        &[],
    )
}

/// Collect owned (and optionally theoretical) gems, runes, and jewels from the pool,
/// omitting any item (such as a jewel) whose GUID is in `ignore_ids`.
#[must_use]
pub fn extract_socketables_excluding(
    primary_char: &D2SStruct,
    extra_chars: &[D2SStruct],
    stashes: &[SharedStash],
    resolver: GameDataResolver<'_>,
    theoretical: bool,
    ignore_ids: &[u32],
) -> ExtractedSocketables {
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

    for entry in collect_pool_items(Some(primary_char), extra_chars, stashes, resolver, false) {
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

    let pool_entries = if opts.ctx.is_act2_merc {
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

        let Some((slot, _, _)) = (if opts.ctx.is_act2_merc {
            classify_act2_merc_slot(entry.item, &entry.resolver)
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
}
