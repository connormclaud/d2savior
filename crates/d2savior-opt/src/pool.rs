//! Item pool traversal, locality ranking, and pool-wide CTA/Fade scanners.

use d2savior_core::constants::StashTabType;
use d2savior_core::d2s_struct::D2SStruct;
use d2savior_core::enums::{EquipSlot, ItemLocation, SkillId, StatId, StoredIn};
use d2savior_core::item::D2Item;
use d2savior_core::resolver::GameDataResolver;
use d2savior_core::stash::SharedStash;
use d2savior_core::stats::collect_item_properties;
use d2savior_core::versions::SaveVersion;

use crate::common::{inactive_weapon_slots, item_levelreq};

/// Return Call to Arms Battle Orders effective bonus (`oskill + all_skills + BC`), or `None`.
///
/// Accounts for Battle Command (+1 all skills) on the same CTA item, which is always cast
/// before Battle Orders in-game.
#[must_use]
pub fn item_cta_bo(
    item: &D2Item,
    resolver: &GameDataResolver<'_>,
    version: SaveVersion,
) -> Option<i32> {
    let mut bo_oskill: Option<i32> = None;
    let mut has_bc = false;
    let mut all_skills = 0i32;
    for prop in collect_item_properties(item, resolver, version, None, false) {
        if prop.stat_id == StatId::OSKILL && prop.params.len() >= 2 {
            if prop.params[0] == i64::from(SkillId::BATTLE_ORDERS.raw()) {
                bo_oskill = Some(bo_oskill.unwrap_or(0) + prop.params[1] as i32);
            } else if prop.params[0] == i64::from(SkillId::BATTLE_COMMAND.raw())
                && prop.params[1] > 0
            {
                has_bc = true;
            }
        } else if prop.stat_id == StatId::ALL_SKILLS {
            let val = prop.params.first().copied().unwrap_or(prop.value) as i32;
            all_skills += val;
        }
    }
    bo_oskill.map(|bo| bo + all_skills + i32::from(has_bc))
}

fn item_all_skills(item: &D2Item, resolver: &GameDataResolver<'_>, version: SaveVersion) -> i32 {
    collect_item_properties(item, resolver, version, None, false)
        .into_iter()
        .filter(|p| p.stat_id == StatId::ALL_SKILLS)
        .map(|p| p.params.first().copied().unwrap_or(p.value) as i32)
        .sum()
}

/// Format a character item's human-readable location label.
#[must_use]
pub fn format_item_location(char_name: &str, item: &D2Item, swap_slots: [EquipSlot; 2]) -> String {
    if item.location == ItemLocation::Equipped {
        let slot = EquipSlot::from(item.position);
        if swap_slots.contains(&slot) {
            return format!("{char_name} Swap");
        }
        return format!("{char_name} Equipped");
    }
    match item.stored_in {
        StoredIn::Stash => format!("{char_name} Stash"),
        StoredIn::Inventory => format!("{char_name} Inv"),
        _ => char_name.to_owned(),
    }
}

/// Return per-character locality rank (0 equipped, 1 swap, 2 inv, 3 stash, 4 other).
#[must_use]
pub fn char_item_locality_rank(item: &D2Item, swap_slots: [EquipSlot; 2]) -> i32 {
    if item.location == ItemLocation::Equipped {
        let slot = EquipSlot::from(item.position);
        return if swap_slots.contains(&slot) { 1 } else { 0 };
    }
    match item.stored_in {
        StoredIn::Inventory => 2,
        StoredIn::Stash => 3,
        _ => 4,
    }
}

/// An item yielded from a character or shared stash during pool traversal.
#[derive(Debug, Clone)]
pub struct PoolItem<'a> {
    pub item: &'a D2Item,
    pub loc: String,
    pub version: SaveVersion,
    pub resolver: GameDataResolver<'a>,
    pub locality_rank: i32,
    pub stack_count: usize,
    pub is_primary: bool,
    pub is_active_primary: bool,
    pub is_stash: bool,
    pub source_idx: usize,
}

fn collect_char_pool_items<'a>(
    out: &mut Vec<PoolItem<'a>>,
    ch: &'a D2SStruct,
    is_primary: bool,
    source_idx: usize,
    resolver: GameDataResolver<'a>,
    skip_swap_cta: bool,
    skip_equipped: bool,
) {
    let ver = ch.version.or_default_d2r();
    let ver_res = resolver.for_version(ver);
    let char_name = ch.char_name();
    let swap_slots = inactive_weapon_slots(ch);
    let has_swap_cta = skip_swap_cta
        && ch.item_list.items.iter().any(|it| {
            it.location == ItemLocation::Equipped
                && swap_slots.contains(&EquipSlot::from(it.position))
                && item_cta_bo(it, &ver_res, ver).is_some()
        });
    let rank_offset = if is_primary { 0 } else { 100 };

    for it in &ch.item_list.items {
        if skip_equipped
            && (it.location == ItemLocation::Equipped
                || (it.location == ItemLocation::Stored && it.stored_in == StoredIn::Inventory))
        {
            continue;
        }
        let is_swap = it.location == ItemLocation::Equipped
            && swap_slots.contains(&EquipSlot::from(it.position));
        if has_swap_cta && is_swap {
            continue;
        }
        let is_active_primary = is_primary && it.location == ItemLocation::Equipped && !is_swap;
        out.push(PoolItem {
            item: it,
            loc: format_item_location(&char_name, it, swap_slots),
            version: ver,
            resolver: ver_res,
            locality_rank: rank_offset + char_item_locality_rank(it, swap_slots),
            stack_count: 1,
            is_primary,
            is_active_primary,
            is_stash: false,
            source_idx,
        });
    }
}

/// Collect items across `primary_char`, `stashes`, and `extra_chars` with locality metadata.
#[must_use]
pub fn collect_pool_items<'a>(
    primary_char: Option<&'a D2SStruct>,
    extra_chars: &'a [D2SStruct],
    stashes: &'a [SharedStash],
    resolver: GameDataResolver<'a>,
    skip_swap_cta: bool,
) -> Vec<PoolItem<'a>> {
    collect_pool_items_excluding(
        primary_char,
        extra_chars,
        stashes,
        resolver,
        skip_swap_cta,
        &[],
    )
}

/// Collect items across `primary_char`, `stashes`, and `extra_chars`, omitting equipped gear and
/// inventory items from any *extra* character matching `exclude_equipped` (case-insensitive name
/// or `"all"`).
///
/// Includes mercenary-equipped gear by default (`include_merc_equipped = true`).
#[must_use]
pub fn collect_pool_items_excluding<'a>(
    primary_char: Option<&'a D2SStruct>,
    extra_chars: &'a [D2SStruct],
    stashes: &'a [SharedStash],
    resolver: GameDataResolver<'a>,
    skip_swap_cta: bool,
    exclude_equipped: &[String],
) -> Vec<PoolItem<'a>> {
    collect_pool_items_with_options(
        primary_char,
        extra_chars,
        stashes,
        resolver,
        skip_swap_cta,
        exclude_equipped,
        true,
    )
}

/// Collect items across `primary_char`, `stashes`, and `extra_chars`, omitting equipped gear and
/// inventory items from any *extra* character matching `exclude_equipped` (case-insensitive name
/// or `"all"`), and optionally including mercenary-equipped gear (`include_merc_equipped`, marked
/// non-active for character `--keep-gear` and ordered behind character-owned gear on locality
/// ties).
///
/// `primary_char`'s own equipped gear and inventory are never excluded here so target character
/// optimization keeps its active loadout (and `"self"` only applies to mercenary optimization).
#[must_use]
pub fn collect_pool_items_with_options<'a>(
    primary_char: Option<&'a D2SStruct>,
    extra_chars: &'a [D2SStruct],
    stashes: &'a [SharedStash],
    resolver: GameDataResolver<'a>,
    skip_swap_cta: bool,
    exclude_equipped: &[String],
    include_merc_equipped: bool,
) -> Vec<PoolItem<'a>> {
    let mut out = Vec::new();
    if let Some(primary) = primary_char {
        collect_char_pool_items(&mut out, primary, true, 0, resolver, skip_swap_cta, false);
        if include_merc_equipped {
            let start = out.len();
            collect_merc_equipped_items(&mut out, primary, true, 0, resolver);
            for pi in &mut out[start..] {
                pi.is_active_primary = false;
                pi.locality_rank = 5;
            }
        }
    }

    for (stash_idx, stash) in stashes.iter().enumerate() {
        let stash_source_idx = 1 + stash_idx;
        for (idx, tab) in stash.tabs.iter().enumerate() {
            let tab_num = idx + 1;
            let ver = tab.item_format.or_default_d2r();
            let ver_res = resolver.for_version(ver);
            let loc = format!("Stash Tab {tab_num}");
            let is_adv = tab.tab_type == StashTabType::Advanced;
            for it in tab.items() {
                let cnt = if is_adv {
                    usize::from(it.stash_stack_size())
                } else {
                    1
                };
                if is_adv && cnt == 0 {
                    continue;
                }
                out.push(PoolItem {
                    item: it,
                    loc: loc.clone(),
                    version: ver,
                    resolver: ver_res,
                    locality_rank: 10 + tab_num as i32,
                    stack_count: cnt,
                    is_primary: false,
                    is_active_primary: false,
                    is_stash: true,
                    source_idx: stash_source_idx,
                });
            }
        }
    }

    let extra_base_idx = 1 + stashes.len();
    for (i, ch) in extra_chars.iter().enumerate() {
        let skip_ch_eq = should_exclude_char_equipped(&ch.char_name(), false, exclude_equipped);
        collect_char_pool_items(
            &mut out,
            ch,
            false,
            extra_base_idx + i,
            resolver,
            skip_swap_cta,
            skip_ch_eq,
        );
        if include_merc_equipped && !skip_ch_eq {
            let start = out.len();
            collect_merc_equipped_items(&mut out, ch, false, extra_base_idx + i, resolver);
            for pi in &mut out[start..] {
                pi.locality_rank = 105;
            }
        }
    }
    out
}

fn collect_merc_equipped_items<'a>(
    out: &mut Vec<PoolItem<'a>>,
    ch: &'a D2SStruct,
    is_primary: bool,
    source_idx: usize,
    resolver: GameDataResolver<'a>,
) {
    if !ch.is_expansion() || !ch.has_mercenary() {
        return;
    }
    let Some(merc_items) = &ch.mercenary.items else {
        return;
    };
    let ver = ch.version.or_default_d2r();
    let ver_res = resolver.for_version(ver);
    let char_name = ch.char_name();
    let loc = format!("{char_name} Merc Equipped");
    let locality_rank = if is_primary { 0 } else { 100 };
    for it in &merc_items.items {
        out.push(PoolItem {
            item: it,
            loc: loc.clone(),
            version: ver,
            resolver: ver_res,
            locality_rank,
            stack_count: 1,
            is_primary,
            is_active_primary: is_primary,
            is_stash: false,
            source_idx,
        });
    }
}

/// Return `true` if `char_name`'s equipped and inventory items should be excluded based on
/// `exclude_equipped`.
#[must_use]
pub fn should_exclude_char_equipped(
    char_name: &str,
    is_primary: bool,
    exclude_equipped: &[String],
) -> bool {
    exclude_equipped.iter().any(|entry| {
        entry.split(',').any(|raw| {
            let tok = raw.trim();
            !tok.is_empty()
                && (tok.eq_ignore_ascii_case("all")
                    || (is_primary && tok.eq_ignore_ascii_case("self"))
                    || tok.eq_ignore_ascii_case(char_name))
        })
    })
}

/// Collect items across `primary_char` (including its mercenary's gear as active), `stashes`,
/// and `extra_chars` (including their mercenaries' gear) for mercenary optimization.
///
/// Any character matching `exclude_equipped` (case-insensitive name, `"self"`, or `"all"`)
/// has its own equipped gear and inventory items omitted (its stash, cube, and mercenary gear
/// remain eligible).
#[must_use]
pub fn collect_merc_pool_items<'a>(
    primary_char: &'a D2SStruct,
    extra_chars: &'a [D2SStruct],
    stashes: &'a [SharedStash],
    resolver: GameDataResolver<'a>,
    exclude_equipped: &[String],
) -> Vec<PoolItem<'a>> {
    let mut out = Vec::new();
    collect_merc_equipped_items(&mut out, primary_char, true, 0, resolver);

    // Character's own items (stash, inv, equipped) are eligible in the full pool,
    // but NOT marked `is_active_primary` because `--keep-gear` targets the mercenary's gear.
    let skip_primary_eq =
        should_exclude_char_equipped(&primary_char.char_name(), true, exclude_equipped);
    let mut char_items = Vec::new();
    collect_char_pool_items(
        &mut char_items,
        primary_char,
        true,
        0,
        resolver,
        false,
        skip_primary_eq,
    );
    for mut pi in char_items {
        pi.is_active_primary = false;
        pi.locality_rank += 1;
        out.push(pi);
    }

    for (stash_idx, stash) in stashes.iter().enumerate() {
        let stash_source_idx = 1 + stash_idx;
        for (idx, tab) in stash.tabs.iter().enumerate() {
            let tab_num = idx + 1;
            let ver = tab.item_format.or_default_d2r();
            let ver_res = resolver.for_version(ver);
            let loc = format!("Stash Tab {tab_num}");
            let is_adv = tab.tab_type == StashTabType::Advanced;
            for it in tab.items() {
                let cnt = if is_adv {
                    usize::from(it.stash_stack_size())
                } else {
                    1
                };
                if is_adv && cnt == 0 {
                    continue;
                }
                out.push(PoolItem {
                    item: it,
                    loc: loc.clone(),
                    version: ver,
                    resolver: ver_res,
                    locality_rank: 10 + tab_num as i32,
                    stack_count: cnt,
                    is_primary: false,
                    is_active_primary: false,
                    is_stash: true,
                    source_idx: stash_source_idx,
                });
            }
        }
    }

    let extra_base_idx = 1 + stashes.len();
    for (i, ch) in extra_chars.iter().enumerate() {
        collect_merc_equipped_items(&mut out, ch, false, extra_base_idx + i, resolver);
        let skip_ch_eq = should_exclude_char_equipped(&ch.char_name(), false, exclude_equipped);
        let mut extra_items = Vec::new();
        collect_char_pool_items(
            &mut extra_items,
            ch,
            false,
            extra_base_idx + i,
            resolver,
            false,
            skip_ch_eq,
        );
        for mut pi in extra_items {
            pi.locality_rank += 1;
            out.push(pi);
        }
    }
    out
}

/// Skill level, all-resist bonus, and physical damage reduction % granted by a Treachery Fade proc.
pub const FADE_PROC_SLVL: i32 = 15;
pub const FADE_PROC_ALL_RES: i32 = 60;
pub const FADE_PROC_PDR_PCT: i32 = 15;

/// Return `true` if `item` grants Chance to Cast Fade when struck (e.g. Treachery).
#[must_use]
pub fn item_has_fade_proc(
    item: &D2Item,
    resolver: &GameDataResolver<'_>,
    version: SaveVersion,
) -> bool {
    collect_item_properties(item, resolver, version, None, false)
        .into_iter()
        .any(|prop| {
            prop.stat_id == StatId::SKILL_ON_GETHIT
                && prop.params.len() >= 3
                && prop.params[2] > 0
                && prop.params[1] == i64::from(SkillId::FADE.raw())
        })
}

/// Return `true` if any item in the character/stash/merc pool grants CtC Fade when struck
/// (e.g. Treachery) and meets `max_level` (when set).
#[must_use]
pub fn has_fade_proc_item(
    primary_char: Option<&D2SStruct>,
    extra_chars: &[D2SStruct],
    stashes: &[SharedStash],
    resolver: GameDataResolver<'_>,
    max_level: Option<i32>,
) -> bool {
    let pool = collect_pool_items(primary_char, extra_chars, stashes, resolver, false);
    pool.into_iter().any(|entry| {
        max_level.is_none_or(|ml| item_levelreq(entry.item, &entry.resolver) <= ml)
            && item_has_fade_proc(entry.item, &entry.resolver, entry.version)
    })
}

/// Return max Battle Orders bonus (`oskill + all_skills + BC + swap shield all_skills`) from any
/// CTA in pool, else `default`.
#[must_use]
pub fn detect_cta_bo_bonus(
    primary_char: Option<&D2SStruct>,
    extra_chars: &[D2SStruct],
    stashes: &[SharedStash],
    resolver: GameDataResolver<'_>,
    max_level: Option<i32>,
    default: i32,
) -> i32 {
    let swap_offhand_all_skills = primary_char.map_or(0, |ch| {
        let ver = ch.version.or_default_d2r();
        let ver_res = resolver.for_version(ver);
        let swap_slots = inactive_weapon_slots(ch);
        ch.item_list
            .items
            .iter()
            .filter(|it| {
                it.location == ItemLocation::Equipped
                    && swap_slots.contains(&EquipSlot::from(it.position))
                    && max_level.is_none_or(|ml| item_levelreq(it, &ver_res) <= ml)
                    && item_cta_bo(it, &ver_res, ver).is_none()
            })
            .map(|it| item_all_skills(it, &ver_res, ver))
            .sum()
    });
    let mut best: Option<i32> = None;
    for entry in collect_pool_items(primary_char, extra_chars, stashes, resolver, false) {
        if let Some(max_lvl) = max_level
            && item_levelreq(entry.item, &entry.resolver) > max_lvl
        {
            continue;
        }
        if let Some(mut bonus) = item_cta_bo(entry.item, &entry.resolver, entry.version) {
            let is_two_handed = entry
                .resolver
                .data()
                .get_item(entry.item.code_str().trim())
                .is_some_and(|info| info.two_handed);
            if !is_two_handed {
                bonus += swap_offhand_all_skills;
            }
            best = Some(best.map_or(bonus, |b| b.max(bonus)));
        }
    }
    best.unwrap_or(default)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_exclude_char_equipped_handles_names_self_all_and_csv() {
        let empty: Vec<String> = Vec::new();
        assert!(!should_exclude_char_equipped("sork", true, &empty));

        let csv = vec![" Sork , , smite ".to_owned()];
        assert!(should_exclude_char_equipped("sork", true, &csv));
        assert!(should_exclude_char_equipped("SMITE", false, &csv));
        assert!(!should_exclude_char_equipped("mule", false, &csv));

        let self_only = vec!["SELF".to_owned()];
        assert!(should_exclude_char_equipped("sork", true, &self_only));
        assert!(!should_exclude_char_equipped("smite", false, &self_only));

        let all = vec!["all".to_owned()];
        assert!(should_exclude_char_equipped("sork", true, &all));
        assert!(should_exclude_char_equipped("mule", false, &all));

        let multi = vec!["sork".to_owned(), "javazon".to_owned()];
        assert!(should_exclude_char_equipped("sork", true, &multi));
        assert!(should_exclude_char_equipped("Javazon", false, &multi));
        assert!(!should_exclude_char_equipped("smite", false, &multi));
    }

    #[test]
    fn has_fade_proc_item_checks_merc_gear_and_max_level() {
        use std::path::PathBuf;

        use d2savior_core::io::load_d2s;
        use d2savior_core::loader::FsDataSource;
        use d2savior_core::resolver::GameDataContext;

        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let source = FsDataSource::new(root.join("data"));
        let ctx = GameDataContext::load(&source, "enUS").unwrap();

        let (smite, _) = load_d2s(
            root.join("tests/fixtures/uber_snapshot/smite.d2s"),
            &ctx.game_data,
        )
        .unwrap();
        let res = ctx.resolver(smite.version.or_default_d2r());
        assert!(has_fade_proc_item(Some(&smite), &[], &[], res, None));
        assert!(has_fade_proc_item(Some(&smite), &[], &[], res, Some(43)));
        assert!(!has_fade_proc_item(Some(&smite), &[], &[], res, Some(42)));

        let (sork, _) = load_d2s(root.join("tests/fixtures/sork.d2s"), &ctx.game_data).unwrap();
        let sork_res = ctx.resolver(sork.version.or_default_d2r());
        assert!(!has_fade_proc_item(Some(&sork), &[], &[], sork_res, None));
        assert!(has_fade_proc_item(
            Some(&sork),
            std::slice::from_ref(&smite),
            &[],
            sork_res,
            Some(75),
        ));
    }

    #[test]
    fn collect_pool_items_excluding_omits_only_extra_equipped() {
        use std::path::PathBuf;

        use d2savior_core::io::load_d2s;
        use d2savior_core::loader::FsDataSource;
        use d2savior_core::resolver::GameDataContext;

        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let source = FsDataSource::new(root.join("data"));
        let ctx = GameDataContext::load(&source, "enUS").unwrap();

        let (smite, _) = load_d2s(
            root.join("tests/fixtures/uber_snapshot/smite.d2s"),
            &ctx.game_data,
        )
        .unwrap();
        let (sork, _) = load_d2s(root.join("tests/fixtures/sork.d2s"), &ctx.game_data).unwrap();
        let res = ctx.resolver(smite.version.or_default_d2r());

        let baseline = collect_pool_items_excluding(
            Some(&smite),
            std::slice::from_ref(&sork),
            &[],
            res,
            true,
            &[],
        );
        assert!(
            baseline
                .iter()
                .any(|p| p.is_primary && p.item.location == ItemLocation::Equipped)
        );
        assert!(
            baseline
                .iter()
                .any(|p| !p.is_primary && p.item.location == ItemLocation::Equipped)
        );
        assert!(baseline.iter().any(|p| {
            !p.is_primary
                && p.item.location == ItemLocation::Stored
                && p.item.stored_in == StoredIn::Inventory
        }));

        let excl_sork = collect_pool_items_excluding(
            Some(&smite),
            std::slice::from_ref(&sork),
            &[],
            res,
            true,
            &["sork".to_owned()],
        );
        assert!(
            excl_sork
                .iter()
                .any(|p| p.is_primary && p.item.location == ItemLocation::Equipped)
        );
        assert!(excl_sork.iter().any(|p| {
            p.is_primary
                && p.item.location == ItemLocation::Stored
                && p.item.stored_in == StoredIn::Inventory
        }));
        assert!(
            !excl_sork
                .iter()
                .any(|p| !p.is_primary && p.item.location == ItemLocation::Equipped)
        );
        assert!(!excl_sork.iter().any(|p| {
            !p.is_primary
                && p.item.location == ItemLocation::Stored
                && p.item.stored_in == StoredIn::Inventory
        }));
        assert!(excl_sork.iter().any(|p| {
            !p.is_primary
                && p.item.location == ItemLocation::Stored
                && p.item.stored_in == StoredIn::Stash
        }));

        let excl_all = collect_pool_items_excluding(
            Some(&smite),
            std::slice::from_ref(&sork),
            &[],
            res,
            true,
            &["all".to_owned()],
        );
        assert!(
            excl_all
                .iter()
                .any(|p| p.is_primary && p.item.location == ItemLocation::Equipped)
        );
        assert!(excl_all.iter().any(|p| {
            p.is_primary
                && p.item.location == ItemLocation::Stored
                && p.item.stored_in == StoredIn::Inventory
        }));
        assert!(
            !excl_all
                .iter()
                .any(|p| !p.is_primary && p.item.location == ItemLocation::Equipped)
        );
        assert!(!excl_all.iter().any(|p| {
            !p.is_primary
                && p.item.location == ItemLocation::Stored
                && p.item.stored_in == StoredIn::Inventory
        }));

        let merc_excl_self = collect_merc_pool_items(
            &smite,
            std::slice::from_ref(&sork),
            &[],
            res,
            &["self".to_owned()],
        );
        assert!(!merc_excl_self.iter().any(|p| {
            p.is_primary
                && !p.loc.ends_with("Merc Equipped")
                && p.item.location == ItemLocation::Equipped
        }));
        assert!(!merc_excl_self.iter().any(|p| {
            p.is_primary
                && p.item.location == ItemLocation::Stored
                && p.item.stored_in == StoredIn::Inventory
        }));
        assert!(merc_excl_self.iter().any(|p| {
            !p.is_primary
                && p.item.location == ItemLocation::Stored
                && p.item.stored_in == StoredIn::Inventory
        }));

        assert!(
            baseline
                .iter()
                .any(|p| p.loc.ends_with("Merc Equipped") && !p.is_active_primary),
            "expected mercenary-equipped items in default character pool"
        );
        let no_merc = collect_pool_items_with_options(
            Some(&smite),
            std::slice::from_ref(&sork),
            &[],
            res,
            true,
            &[],
            false,
        );
        assert!(
            !no_merc.iter().any(|p| p.loc.ends_with("Merc Equipped")),
            "include_merc_equipped=false must exclude all merc-equipped items"
        );
        assert!(
            !excl_sork
                .iter()
                .any(|p| !p.is_primary && p.loc.ends_with("Merc Equipped")),
            "excluding extra char must also exclude its merc-equipped items"
        );
    }
}
