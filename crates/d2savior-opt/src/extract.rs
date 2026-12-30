//! Item and charm spec extraction across characters and shared stashes.

use std::collections::{BTreeSet, HashMap};

use d2savior_core::d2s_struct::D2SStruct;
use d2savior_core::enums::{CharClass, ItemLocation, ItemQuality, StatId};
use d2savior_core::item::D2Item;
use d2savior_core::item_formatter::{get_item_canonical_name, get_item_display_name};
use d2savior_core::models::ItemTypeInfo;
use d2savior_core::property::{ScaledValue, adjust_property_values};
use d2savior_core::property_list::ParsedProperty;
use d2savior_core::resolver::GameDataResolver;
use d2savior_core::stash::SharedStash;
use d2savior_core::stats::{
    calculate_effective_defence, collect_item_properties, resolve_set_group_key,
};
use d2savior_core::versions::SaveVersion;
use engine::{CharmSpec, ItemRarity, ItemSpec};

pub(crate) const fn map_item_rarity(quality: ItemQuality) -> ItemRarity {
    match quality {
        ItemQuality::Low => ItemRarity::Low,
        ItemQuality::Normal | ItemQuality::Unknown(_) => ItemRarity::Normal,
        ItemQuality::High => ItemRarity::High,
        ItemQuality::Magic => ItemRarity::Magic,
        ItemQuality::Set => ItemRarity::Set,
        ItemQuality::Rare => ItemRarity::Rare,
        ItemQuality::Unique => ItemRarity::Unique,
        ItemQuality::Crafted => ItemRarity::Crafted,
    }
}

use crate::common::{
    ALL_GEAR_SLOTS, CommonError, KeepGearSpec, collect_merc_pool_items,
    collect_pool_items_with_options, effective_char_level, is_ignored_item, item_levelreq,
    parse_keep_gear,
};
use crate::extract_props::{
    ExtractionContext, ItemSpecMeta, PalAuraMode, PropAcc, apply_props_to_acc,
};
use crate::paladin::{detect_paladin_spec, paladin_offense_profile};
use crate::skill_tables::{
    SkillFormulas, SkillOverride, resolve_paladin_aura_id_for_offense, resolve_sorc_cold_armor,
    resolve_sorc_filler_skill,
};

const STAT_REPAIR_DURABILITY: StatId = StatId(252);
const STAT_REPLENISH_QUANTITY: StatId = StatId(253);
const ETH_SAFE_STAT_IDS: [StatId; 3] = [
    StatId::INDESTRUCTIBLE,
    STAT_REPAIR_DURABILITY,
    STAT_REPLENISH_QUANTITY,
];

const CLASS_EXCLUSIVE_TYPES: [(&str, CharClass); 12] = [
    ("abow", CharClass::Amazon),
    ("ajav", CharClass::Amazon),
    ("aspe", CharClass::Amazon),
    ("orb", CharClass::Sorceress),
    ("head", CharClass::Necromancer),
    ("ashd", CharClass::Paladin),
    ("phlm", CharClass::Barbarian),
    ("pelt", CharClass::Druid),
    ("h2h", CharClass::Assassin),
    ("h2h2", CharClass::Assassin),
    ("cloa", CharClass::Assassin),
    ("grim", CharClass::Warlock),
];

const SLOT_ANCESTORS: [(&str, &str); 7] = [
    ("belt", "belt"),
    ("boot", "boots"),
    ("glov", "gloves"),
    ("tors", "armor"),
    ("helm", "helm"),
    ("circ", "helm"),
    ("shld", "shield"),
];

const ARMOR_SLOTS: [&str; 6] = ["helm", "armor", "shield", "belt", "gloves", "boots"];

/// Return the inventory height (in cells) of a charm item code, or `None` for non-charms.
#[must_use]
pub fn charm_size(code: &str) -> Option<i32> {
    let trimmed = code.trim();
    if trimmed.eq_ignore_ascii_case("cm1") {
        Some(1)
    } else if trimmed.eq_ignore_ascii_case("cm2") {
        Some(2)
    } else if trimmed.eq_ignore_ascii_case("cm3") || trimmed.eq_ignore_ascii_case("cs2") {
        Some(3)
    } else {
        None
    }
}

/// Output of [`item_to_spec`]: either an equippable gear item or an inventory charm.
#[derive(Debug, Clone)]
pub enum ExtractedSpec {
    Item(Box<ItemSpec>),
    Charm(CharmSpec),
}

/// Shared cache key for global set bonuses (set group name + save version).
///
/// Entries are scoped to a single [`ExtractionContext`]; do not share a cache across
/// different character classes, specs, or levels.
pub type GlobalSetCacheKey = (String, SaveVersion);

/// Shared cache for set-wide bonuses across extracted items.
pub type GlobalSetCache = HashMap<GlobalSetCacheKey, Vec<(i32, engine::Stats)>>;

/// Result of [`extract_pool_with_context`].
#[derive(Debug, Clone, Default)]
pub struct ExtractedPool {
    pub items: Vec<ItemSpec>,
    pub charms: Vec<CharmSpec>,
    pub set_group_ids: HashMap<String, engine::SetId>,
    pub global_set_cache: GlobalSetCache,
}

/// Optional overrides for converting a single [`D2Item`] into an [`ExtractedSpec`].
#[derive(Debug, Clone, Default)]
pub struct ItemToSpecOptions<'a> {
    pub skip_useful_check: bool,
    pub skip_useful_slots: Option<&'a BTreeSet<&'static str>>,
    pub exclude_slots: Option<&'a BTreeSet<&'static str>>,
    pub allow_eth_melee: bool,
    pub extra_props: &'a [ParsedProperty],
    pub extra_levelreq: i32,
    pub name_override: Option<&'a str>,
    pub ignore_reqs: bool,
}

/// Options for [`extract_pool_with_context`] and [`extract_pool`].
#[derive(Debug, Clone)]
pub struct ExtractPoolOptions<'a> {
    pub ctx: Option<&'a ExtractionContext>,
    pub pal_spec: Option<&'a str>,
    pub keep_equipped: KeepGearSpec,
    pub allow_eth_melee: bool,
    pub left_skill: Option<SkillOverride>,
    pub right_skill: Option<SkillOverride>,
    pub targets: i32,
    pub char_level_override: Option<i32>,
    pub ignore_reqs: bool,
    pub exclude_equipped: &'a [String],
    pub include_merc_equipped: bool,
    pub ignore_ids: &'a [u32],
}

impl Default for ExtractPoolOptions<'_> {
    fn default() -> Self {
        Self {
            ctx: None,
            pal_spec: None,
            keep_equipped: KeepGearSpec::None,
            allow_eth_melee: false,
            left_skill: None,
            right_skill: None,
            targets: 1,
            char_level_override: None,
            ignore_reqs: false,
            exclude_equipped: &[],
            include_merc_equipped: true,
            ignore_ids: &[],
        }
    }
}

/// Classify an item into `(slot, reqstr, reqdex)` for `char_class`, or `None` if unequippable.
#[must_use]
pub fn classify_slot(
    item: &D2Item,
    resolver: &GameDataResolver<'_>,
    char_class: CharClass,
) -> Option<(&'static str, i32, i32)> {
    classify_slot_by_code(item.code_str().trim(), resolver, char_class)
}

/// Classify a base item code into `(slot, reqstr, reqdex)` for `char_class`, or `None`.
#[must_use]
pub fn classify_slot_by_code(
    code: &str,
    resolver: &GameDataResolver<'_>,
    char_class: CharClass,
) -> Option<(&'static str, i32, i32)> {
    let info = resolver.data().get_item(code)?;
    let raw_type = info.item_class.trim();
    if raw_type.is_empty() {
        return None;
    }
    let t = raw_type.to_ascii_lowercase();
    if CLASS_EXCLUSIVE_TYPES
        .iter()
        .any(|&(cls_t, owner)| owner != char_class && resolver.is_descendant(&t, cls_t))
    {
        return None;
    }

    let slot = if t == "amul" {
        Some("amulet")
    } else if t == "ring" {
        Some("ring")
    } else {
        SLOT_ANCESTORS
            .iter()
            .find_map(|&(anc, candidate)| resolver.is_descendant(&t, anc).then_some(candidate))
            .or_else(|| {
                (info.item_type == "weapon").then_some(
                    if info.two_handed || info.one_or_two_handed {
                        "weapon2h"
                    } else {
                        "weapon"
                    },
                )
            })
    }?;

    Some((slot, info.reqstr, info.reqdex))
}

/// Classify an item into `(slot, reqstr, reqdex)` for a mercenary archetype, or `None`.
#[must_use]
pub fn classify_merc_slot(
    item: &D2Item,
    resolver: &GameDataResolver<'_>,
    merc_kind: crate::extract_props::MercKind,
) -> Option<(&'static str, i32, i32)> {
    classify_merc_slot_by_code(item.code_str().trim(), resolver, merc_kind)
}

/// Classify a base item code into `(slot, reqstr, reqdex)` for a mercenary archetype, or `None`.
#[must_use]
pub fn classify_merc_slot_by_code(
    code: &str,
    resolver: &GameDataResolver<'_>,
    merc_kind: crate::extract_props::MercKind,
) -> Option<(&'static str, i32, i32)> {
    use crate::extract_props::MercKind;

    let info = resolver.data().get_item(code)?;
    let raw_type = info.item_class.trim();
    if raw_type.is_empty() {
        return None;
    }
    let t = raw_type.to_ascii_lowercase();
    let is_barb_helm = merc_kind.is_act5() && resolver.is_descendant(&t, "phlm");
    if !is_barb_helm
        && CLASS_EXCLUSIVE_TYPES
            .iter()
            .any(|&(cls_t, _)| resolver.is_descendant(&t, cls_t))
    {
        return None;
    }

    let slot =
        if is_barb_helm || resolver.is_descendant(&t, "helm") || resolver.is_descendant(&t, "circ")
        {
            Some("helm")
        } else if resolver.is_descendant(&t, "tors") {
            Some("armor")
        } else {
            match merc_kind {
                MercKind::Act2 => {
                    if resolver.is_descendant(&t, "pole")
                        || resolver.is_descendant(&t, "spea")
                        || resolver.is_descendant(&t, "jave")
                    {
                        Some("weapon2h")
                    } else {
                        None
                    }
                }
                MercKind::Act5Frenzy => {
                    if resolver.is_descendant(&t, "swor") && !info.two_handed {
                        Some("weapon")
                    } else {
                        None
                    }
                }
                MercKind::Act5TwoHand => {
                    if resolver.is_descendant(&t, "swor") {
                        Some("weapon2h")
                    } else {
                        None
                    }
                }
            }
        }?;

    Some((slot, info.reqstr, info.reqdex))
}

/// Classify an item into `(slot, reqstr, reqdex)` for an Act 2 Desert Mercenary, or `None`.
///
/// Act 2 mercenaries can equip non-class-exclusive helms/circlets, body armors, and
/// polearms/spears/javelins (modeled as `"weapon2h"` since Act 2 mercs cannot use shields).
#[must_use]
pub fn classify_act2_merc_slot(
    item: &D2Item,
    resolver: &GameDataResolver<'_>,
) -> Option<(&'static str, i32, i32)> {
    classify_merc_slot(item, resolver, crate::extract_props::MercKind::Act2)
}

/// Classify a base item code into `(slot, reqstr, reqdex)` for an Act 2 Mercenary, or `None`.
#[must_use]
pub fn classify_act2_merc_slot_by_code(
    code: &str,
    resolver: &GameDataResolver<'_>,
) -> Option<(&'static str, i32, i32)> {
    classify_merc_slot_by_code(code, resolver, crate::extract_props::MercKind::Act2)
}

fn sum_weapon_prop_sources(
    sources: &[&[ParsedProperty]],
    resolver: &GameDataResolver<'_>,
    char_level: i32,
    slot: &str,
) -> (i32, i32, i32, i32, i32) {
    let mut ed_max = 0i32;
    let mut ed_min = 0i32;
    let mut add_min = 0i32;
    let mut add_max = 0i32;
    let mut flat_dmg = 0i32;
    let lvl = u32::try_from(char_level.max(0)).ok();

    for src in sources {
        let mut src_min_1h = 0i32;
        let mut src_max_1h = 0i32;
        let mut src_min_2h = 0i32;
        let mut src_max_2h = 0i32;
        for prop in *src {
            let pval_i64 = prop.params.first().copied().unwrap_or(prop.value);
            let pval = pval_i64 as i32;
            match prop.stat_id {
                StatId::MAX_DAMAGE_PERCENT => ed_max += pval,
                StatId::MIN_DAMAGE_PERCENT => ed_min += pval,
                StatId::MIN_DAMAGE => src_min_1h += pval,
                StatId::MAX_DAMAGE => src_max_1h += pval,
                StatId::SECONDARY_MIN_DAMAGE => src_min_2h += pval,
                StatId::SECONDARY_MAX_DAMAGE => src_max_2h += pval,
                StatId::NORMAL_DAMAGE => flat_dmg += pval,
                StatId::MAX_DAMAGE_PER_LEVEL | StatId::MAX_DAMAGE_PERCENT_PER_LEVEL => {
                    let mut a = [pval_i64, 0, 0, 0];
                    if let Some(ScaledValue::Int(s)) = adjust_property_values(
                        prop.stat_id,
                        &mut a,
                        resolver.get_stat(prop.stat_id),
                        lvl,
                    ) {
                        let s32 = s as i32;
                        if prop.stat_id == StatId::MAX_DAMAGE_PER_LEVEL {
                            add_max += s32;
                        } else {
                            ed_max += s32;
                            ed_min += s32;
                        }
                    }
                }
                _ => {}
            }
        }
        add_min += if slot == "weapon2h" && src_min_2h > 0 {
            src_min_2h
        } else {
            src_min_1h
        };
        add_max += if slot == "weapon2h" && src_max_2h > 0 {
            src_max_2h
        } else {
            src_max_1h
        };
    }

    if ed_min == 0 && ed_max > 0 {
        ed_min = ed_max;
    }
    (ed_min, ed_max, add_min, add_max, flat_dmg)
}

fn weapon_base_minmax(w_info: &ItemTypeInfo, slot: &str, is_ethereal: bool) -> (i32, i32) {
    let (mut base_min, mut base_max) = if slot == "weapon2h" {
        (
            if w_info.two_hand_mindam != 0 {
                w_info.two_hand_mindam
            } else {
                w_info.mindam
            },
            if w_info.two_hand_maxdam != 0 {
                w_info.two_hand_maxdam
            } else {
                w_info.maxdam
            },
        )
    } else {
        (w_info.mindam, w_info.maxdam)
    };
    if is_ethereal {
        base_min = (base_min * 3) / 2;
        base_max = (base_max * 3) / 2;
    }
    (base_min, base_max)
}

/// Shared game-data, skill-formula, version, and character extraction environment.
#[derive(Clone, Copy)]
pub struct ExtractEnv<'a> {
    pub resolver: &'a GameDataResolver<'a>,
    pub formulas: &'a SkillFormulas,
    pub version: SaveVersion,
    pub ctx: &'a ExtractionContext,
}

#[derive(Clone, Copy, Default)]
struct WeaponPhysInfo {
    phys_2x: i32,
    str_pct: i32,
    dex_pct: i32,
    can_zeal: bool,
}

fn compute_weapon_phys_2x(
    item: &D2Item,
    props: &[ParsedProperty],
    env: &ExtractEnv<'_>,
    slot: &str,
    code: &str,
    extra_props: &[ParsedProperty],
) -> WeaponPhysInfo {
    let resolver = env.resolver;
    let version = env.version;
    let char_level = env.ctx.char_level;
    let Some(w_info) = resolver.data().get_item(code) else {
        return WeaponPhysInfo::default();
    };

    let owned_sources: Vec<Vec<ParsedProperty>>;
    let (ed_min, ed_max, add_min, add_max, flat_dmg) = if let Some(tp) = item.type_specific_info()
        && (!item.gem_items.is_empty() || !extra_props.is_empty())
    {
        let mut srcs = Vec::new();
        let base_props = tp
            .property_list
            .parsed_properties_for(version, resolver.data());
        if !base_props.is_empty() {
            srcs.push(base_props);
        }
        if let Some(rw) = &tp.runeword_property_list {
            let rw_props = rw.parsed_properties_for(version, resolver.data());
            if !rw_props.is_empty() {
                srcs.push(rw_props);
            }
        }
        for gem in &item.gem_items {
            srcs.push(item.socket_properties(gem, resolver));
        }
        if !extra_props.is_empty() {
            srcs.push(extra_props.to_vec());
        }
        owned_sources = srcs;
        let slices: Vec<&[ParsedProperty]> = owned_sources.iter().map(Vec::as_slice).collect();
        sum_weapon_prop_sources(&slices, resolver, char_level, slot)
    } else {
        sum_weapon_prop_sources(&[props], resolver, char_level, slot)
    };

    let (base_min, base_max) = weapon_base_minmax(w_info, slot, item.is_ethereal());
    let eff_min = (base_min * (100 + ed_min)).div_euclid(100) + add_min + flat_dmg;
    let eff_max = (base_max * (100 + ed_max)).div_euclid(100) + add_max + flat_dmg;

    let w_type = w_info.item_class.trim().to_ascii_lowercase();
    let can_zeal = !w_type.is_empty() && resolver.is_descendant(&w_type, "mele");
    WeaponPhysInfo {
        phys_2x: (eff_min + eff_max).max(0),
        str_pct: w_info.str_bonus,
        dex_pct: w_info.dex_bonus,
        can_zeal,
    }
}

fn compute_item_defense(
    item: &D2Item,
    props: &[ParsedProperty],
    resolver: &GameDataResolver<'_>,
    char_level: i32,
) -> i32 {
    let lvl = u32::try_from(char_level.max(0)).ok();
    if let Some(tp) = item.type_specific_info()
        && tp.defence.is_some()
    {
        return calculate_effective_defence(
            tp.defence_value(resolver.data()),
            props,
            lvl,
            Some(resolver),
        );
    }
    if props
        .iter()
        .any(|p| matches!(p.stat_id, StatId::ARMOR_CLASS | StatId::ARMOR_PER_LEVEL))
    {
        return calculate_effective_defence(0, props, lvl, Some(resolver));
    }
    0
}

fn acc_has_any_set_bonus_stat(acc: &PropAcc) -> bool {
    acc.defense != 0
        || acc.block_pct != 0
        || acc.fbr != 0
        || acc.def_skill != 0
        || acc.has_useful_stats()
}

fn extract_set_bonuses(
    item: &D2Item,
    env: &ExtractEnv<'_>,
    is_weapon: bool,
    slot: &str,
    code: &str,
) -> Vec<(i32, engine::Stats)> {
    let resolver = env.resolver;
    let formulas = env.formulas;
    let version = env.version;
    let ctx = env.ctx;
    let Some(tp) = item.type_specific_info() else {
        return Vec::new();
    };
    let w_info = if is_weapon && !code.is_empty() {
        resolver.data().get_item(code)
    } else {
        None
    };
    let mut bonuses = Vec::new();
    for (idx, set_prop_list) in tp.set_properties.iter().enumerate() {
        let Some(plist) = set_prop_list else {
            continue;
        };
        let req_pieces = (idx + 2) as i32;
        let props = plist.parsed_properties_for(version, resolver.data());
        let mut b_acc = PropAcc::default();
        apply_props_to_acc(&mut b_acc, &props, resolver, formulas, ctx, is_weapon, true);
        if is_weapon
            && ctx.char_class == CharClass::Paladin
            && matches!(
                ctx.pal_offense,
                engine::OffenseProfile::Zeal | engine::OffenseProfile::Melee
            )
        {
            let (b_ed_min, b_ed_max, b_add_min, b_add_max, b_flat) =
                sum_weapon_prop_sources(&[&props], resolver, ctx.char_level, slot);
            let (base_min, base_max) = w_info.map_or((0, 0), |info| {
                weapon_base_minmax(info, slot, item.is_ethereal())
            });
            b_acc.flat_phys_2x += (base_min * b_ed_min).div_euclid(100)
                + (base_max * b_ed_max).div_euclid(100)
                + b_add_min
                + b_add_max
                + 2 * b_flat;
        }
        if acc_has_any_set_bonus_stat(&b_acc) {
            bonuses.push((req_pieces, b_acc.to_stats(0)));
        }
    }
    bonuses
}

fn extract_global_set_bonuses(
    set_name: &str,
    resolver: &GameDataResolver<'_>,
    formulas: &SkillFormulas,
    ctx: &ExtractionContext,
) -> Vec<(i32, engine::Stats)> {
    let tiers = resolver.get_set_bonus_tiers(set_name);
    if tiers.is_empty() {
        return Vec::new();
    }
    let mut bonuses = Vec::new();
    for (req_pieces, props) in tiers {
        let mut b_acc = PropAcc::default();
        apply_props_to_acc(&mut b_acc, &props, resolver, formulas, ctx, false, true);
        if acc_has_any_set_bonus_stat(&b_acc) {
            let req = i32::from(req_pieces);
            bonuses.push((req, b_acc.to_stats(0)));
        }
    }
    bonuses
}

const fn effective_req(base_req: i32, is_ethereal: bool, req_pct: i32) -> i32 {
    if base_req <= 0 {
        return 0;
    }
    let adj = if is_ethereal {
        if base_req > 10 { base_req - 10 } else { 0 }
    } else {
        base_req
    };
    let scaled = (adj * (100 + req_pct)).div_euclid(100);
    if scaled > 0 { scaled } else { 0 }
}

#[derive(Default)]
struct SetResolution {
    group_id: Option<engine::SetId>,
    set_item_id: i32,
    bonuses: Vec<(i32, engine::Stats)>,
    global_bonuses: Vec<(i32, engine::Stats)>,
}

fn resolve_item_set_info(
    item: &D2Item,
    env: &ExtractEnv<'_>,
    set_group_ids: Option<&mut HashMap<String, engine::SetId>>,
    global_set_cache: Option<&mut GlobalSetCache>,
    is_weapon: bool,
    slot: &str,
    code: &str,
) -> SetResolution {
    let resolver = env.resolver;
    let formulas = env.formulas;
    let ctx = env.ctx;
    let Some(set_id) = item.ext_info().and_then(|ext| ext.set_id()) else {
        return SetResolution::default();
    };
    let Some(group_key) = resolve_set_group_key(item, resolver) else {
        return SetResolution::default();
    };

    let group_id = set_group_ids.map_or(Some(engine::SetId::ONE), |ids| {
        let next = engine::SetId::new((ids.len() + 1) as u16).unwrap_or(engine::SetId::ONE);
        Some(*ids.entry(group_key.clone()).or_insert(next))
    });

    let bonuses = extract_set_bonuses(item, env, is_weapon, slot, code);

    let cache_key = (group_key.clone(), resolver.version());
    let global_bonuses = global_set_cache.map_or_else(
        || extract_global_set_bonuses(&group_key, resolver, formulas, ctx),
        |cache| {
            cache
                .entry(cache_key)
                .or_insert_with(|| extract_global_set_bonuses(&group_key, resolver, formulas, ctx))
                .clone()
        },
    );

    SetResolution {
        group_id,
        set_item_id: i32::from(set_id) + 1,
        bonuses,
        global_bonuses,
    }
}

/// Return `true` if `props` contains an indestructible or self-repair/replenish stat.
#[must_use]
pub fn has_eth_safe_prop(props: &[ParsedProperty]) -> bool {
    props.iter().any(|p| ETH_SAFE_STAT_IDS.contains(&p.stat_id))
}

fn is_eth_breakable(item: &D2Item, item_info: &ItemTypeInfo, props: &[ParsedProperty]) -> bool {
    if !item.is_ethereal() || item_info.nodurability {
        return false;
    }
    !has_eth_safe_prop(props)
}

fn apply_shield_base_stats(
    acc: &mut PropAcc,
    slot: &str,
    item_info: Option<&ItemTypeInfo>,
    ctx: &ExtractionContext,
) {
    if slot != "shield" {
        return;
    }
    let Some(info) = item_info else {
        return;
    };
    acc.block_pct += info.block;
    if ctx.char_class == CharClass::Paladin && ctx.pal_offense == engine::OffenseProfile::Smite {
        acc.flat_phys_2x += info.mindam + info.maxdam;
    }
}

/// Qualify unique charms that roll a random class skill (e.g. Hellfire Torch) with their class
/// name so off-class stat-stick Torches remain distinguishable in reports.
fn qualify_unique_charm_name(name: String, props: &[ParsedProperty]) -> String {
    let class_name = props.iter().find_map(|p| {
        if p.stat_id == StatId::CLASS_SKILLS && p.params.len() >= 2 {
            u8::try_from(p.params[0])
                .ok()
                .and_then(|raw| CharClass::from(raw).name())
        } else {
            None
        }
    });
    let Some(class_name) = class_name else {
        return name;
    };
    for suffix in [" (Large Charm)", " (Grand Charm)", " (Small Charm)"] {
        if let Some(base) = name.strip_suffix(suffix) {
            return format!("{base} ({class_name}){suffix}");
        }
    }
    format!("{name} ({class_name})")
}

/// Convert a single [`D2Item`] into an [`ItemSpec`] or [`CharmSpec`], or `None` if filtered out.
#[must_use]
pub fn item_to_spec(
    item: &D2Item,
    loc: &str,
    env: &ExtractEnv<'_>,
    set_group_ids: Option<&mut HashMap<String, engine::SetId>>,
    global_set_cache: Option<&mut GlobalSetCache>,
    opts: &ItemToSpecOptions<'_>,
) -> Option<ExtractedSpec> {
    let resolver = env.resolver;
    let formulas = env.formulas;
    let version = env.version;
    let ctx = env.ctx;
    if item.location == ItemLocation::Socket {
        return None;
    }
    if item_levelreq(item, resolver).max(opts.extra_levelreq) > ctx.char_level {
        return None;
    }

    let code = item.code_str().trim().to_ascii_lowercase();
    if let Some(size) = charm_size(&code) {
        if ctx.is_merc() {
            return None;
        }
        let props = collect_item_properties(item, resolver, version, None, false);
        let mut acc = PropAcc::default();
        apply_props_to_acc(&mut acc, &props, resolver, formulas, ctx, false, false);
        acc.defense = compute_item_defense(item, &props, resolver, ctx.char_level);
        let unique_id = item
            .ext_info()
            .and_then(|ext| ext.unique_id())
            .map(i32::from);
        let raw_name = get_item_display_name(item, resolver);
        let name = if unique_id.is_some() {
            qualify_unique_charm_name(raw_name, &props)
        } else {
            raw_name
        };
        let guid = item.ext_info().map_or(0, |ext| ext.guid);
        return Some(ExtractedSpec::Charm(acc.to_charm_spec(
            name,
            size,
            loc.to_owned(),
            guid,
            unique_id,
            map_item_rarity(item.quality(None)),
            ctx.char_class,
        )));
    }

    let (slot, base_req_str, base_req_dex) = if let Some(mk) = ctx.merc_kind {
        classify_merc_slot(item, resolver, mk)?
    } else {
        classify_slot(item, resolver, ctx.char_class)?
    };
    if opts.exclude_slots.is_some_and(|ex| ex.contains(slot)) {
        return None;
    }

    let is_weapon = matches!(slot, "weapon" | "weapon2h");
    let mut props = collect_item_properties(item, resolver, version, None, false);
    if !opts.extra_props.is_empty() {
        props.extend_from_slice(opts.extra_props);
    }

    let mut acc = PropAcc::default();
    apply_props_to_acc(&mut acc, &props, resolver, formulas, ctx, is_weapon, false);
    acc.defense = compute_item_defense(item, &props, resolver, ctx.char_level);

    let set_res = resolve_item_set_info(
        item,
        env,
        set_group_ids,
        global_set_cache,
        is_weapon,
        slot,
        &code,
    );

    let keep_kept_slot = opts.skip_useful_slots.is_some_and(|s| s.contains(slot));
    let keep_slot = opts.skip_useful_check || keep_kept_slot;
    let item_info = resolver.data().get_item(code.as_str());

    if is_weapon
        && let Some(info) = item_info
        && !info.item_class.trim().is_empty()
        && ctx.char_class == CharClass::Paladin
        && matches!(
            ctx.pal_offense,
            engine::OffenseProfile::Zeal | engine::OffenseProfile::Melee
        )
        && resolver.is_descendant(&info.item_class.trim().to_ascii_lowercase(), "blun")
    {
        acc.ed_undead += 50;
    }

    if !keep_kept_slot
        && !ctx.is_merc()
        && let Some(info) = item_info
        && is_eth_breakable(item, info, &props)
    {
        if ARMOR_SLOTS.contains(&slot) {
            return None;
        }
        if is_weapon
            && !opts.allow_eth_melee
            && matches!(
                ctx.pal_offense,
                engine::OffenseProfile::Zeal
                    | engine::OffenseProfile::Melee
                    | engine::OffenseProfile::Smite
            )
        {
            return None;
        }
    }

    apply_shield_base_stats(&mut acc, slot, item_info, ctx);

    let belt_slots = if slot == "belt" {
        i32::from(resolver.get_belt_rows(&code)) * 4
    } else {
        0
    };

    let mut wsm = 0i32;
    let mut wclass = String::new();
    let mut wep_phys_2x = 0i32;
    let mut wep_str_pct = 0i32;
    let mut wep_dex_pct = 0i32;
    let mut can_zeal = false;
    let mut splash_fire = false;
    let mut splash_fire_2x = 0i32;

    if is_weapon && let Some(info) = item_info {
        wsm = info.speed;
        wclass = if !info.two_handed_wclass.is_empty() {
            info.two_handed_wclass.clone()
        } else {
            info.wclass.clone()
        };
        let wp = compute_weapon_phys_2x(item, &props, env, slot, &code, opts.extra_props);
        wep_phys_2x = wp.phys_2x;
        wep_str_pct = wp.str_pct;
        wep_dex_pct = wp.dex_pct;
        can_zeal = wp.can_zeal;
        let exp_lvl = props
            .iter()
            .filter(|p| p.stat_id == StatId::EXPLOSIVE_ARROW)
            .map(|p| p.params.first().copied().unwrap_or(p.value) as i32)
            .max()
            .unwrap_or(0);
        if exp_lvl > 0 {
            splash_fire = true;
            splash_fire_2x = formulas.exploding_arrow_fire_2x(exp_lvl);
        }
    }

    let has_useful_stat = acc.has_useful_stats();
    let has_weapon_dps = is_weapon
        && wep_phys_2x > 0
        && (ctx.is_merc()
            || (matches!(
                ctx.pal_offense,
                engine::OffenseProfile::Zeal | engine::OffenseProfile::Melee
            ) && ctx.char_class == CharClass::Paladin));
    if !keep_slot && set_res.group_id.is_none() && !has_useful_stat && !has_weapon_dps {
        return None;
    }

    let (mut display_name, canonical_name) = opts.name_override.map_or_else(
        || {
            (
                get_item_display_name(item, resolver),
                get_item_canonical_name(item, resolver),
            )
        },
        |name| (name.to_owned(), name.to_owned()),
    );
    if item.is_ethereal() && !display_name.ends_with(" (eth)") {
        display_name.push_str(" (eth)");
    }
    if opts.name_override.is_none() && !item.is_runeword() && !item.gem_items.is_empty() {
        let mut counts: Vec<(String, usize)> = Vec::new();
        for gem in &item.gem_items {
            let gname = get_item_display_name(gem, resolver);
            if let Some((_, cnt)) = counts.iter_mut().find(|(n, _)| *n == gname) {
                *cnt += 1;
            } else {
                counts.push((gname, 1));
            }
        }
        let summary: Vec<String> = counts
            .into_iter()
            .map(|(n, cnt)| if cnt > 1 { format!("{cnt}x {n}") } else { n })
            .collect();
        display_name.push_str(" [");
        display_name.push_str(&summary.join(", "));
        display_name.push(']');
    }

    let eff_req_str = if opts.ignore_reqs {
        0
    } else {
        effective_req(base_req_str, item.is_ethereal(), acc.req_pct)
    };
    let eff_req_dex = if opts.ignore_reqs {
        0
    } else {
        effective_req(base_req_dex, item.is_ethereal(), acc.req_pct)
    };

    Some(ExtractedSpec::Item(Box::new(acc.to_item_spec(
        ItemSpecMeta {
            name: display_name,
            canonical_name,
            slot: slot.to_owned(),
            loc: loc.to_owned(),
            guid: item.ext_info().map_or(0, |ext| ext.guid),
            req_str: eff_req_str,
            req_dex: eff_req_dex,
            rarity: map_item_rarity(item.quality(None)),
            is_runeword: item.is_runeword(),
            is_ethereal: item.is_ethereal(),
            belt_slots,
            set_group: set_res.group_id,
            set_item_id: set_res.set_item_id,
            set_bonuses: set_res.bonuses,
            global_set_bonuses: set_res.global_bonuses,
            wsm,
            wclass,
            wep_phys_2x,
            wep_str_pct,
            wep_dex_pct,
            can_zeal,
            splash_fire,
            splash_fire_2x,
        },
    ))))
}

/// Resolve class-specific skill/spec context once for item and socket extraction.
#[must_use]
pub fn resolve_extraction_context(
    primary_char: &D2SStruct,
    pal_spec: Option<&str>,
    left_skill: Option<SkillOverride>,
    right_skill: Option<SkillOverride>,
    targets: i32,
    char_level_override: Option<i32>,
) -> ExtractionContext {
    let char_level = char_level_override.unwrap_or_else(|| effective_char_level(primary_char));
    let char_class = primary_char.char_class();
    let is_pal = char_class == CharClass::Paladin;
    let is_sorc = char_class == CharClass::Sorceress;

    let resolved_pal_spec = match pal_spec {
        Some(spec) => spec.to_owned(),
        None if is_pal => detect_paladin_spec(primary_char, left_skill, right_skill).to_owned(),
        None => "leveling".to_owned(),
    };
    let resolved_pal_offense = if is_pal {
        paladin_offense_profile(
            &resolved_pal_spec,
            Some(primary_char),
            left_skill,
            right_skill,
        )
    } else {
        engine::OffenseProfile::Caster
    };
    let sorc_spec = if is_sorc {
        crate::sorc::detect_sorc_spec(primary_char, left_skill, right_skill).to_owned()
    } else {
        "blizzard".to_owned()
    };
    let sorc_filler_id = if is_sorc && sorc_spec == "blizzard" {
        resolve_sorc_filler_skill(primary_char, left_skill, right_skill, targets.max(1))
    } else {
        None
    };
    let sorc_armor_id = if is_sorc {
        resolve_sorc_cold_armor(primary_char).skill_id
    } else {
        None
    };
    let pal_aura = if is_pal {
        resolve_paladin_aura_id_for_offense(
            primary_char,
            &resolved_pal_spec,
            resolved_pal_offense,
            right_skill,
        )
        .map_or(PalAuraMode::Disabled, PalAuraMode::Skill)
    } else {
        PalAuraMode::Disabled
    };

    ExtractionContext {
        char_class,
        char_level,
        pal_spec: resolved_pal_spec,
        pal_offense: resolved_pal_offense,
        sorc_spec,
        sorc_filler_id,
        sorc_armor_id,
        pal_aura,
        merc_kind: None,
        include_merc_procs: false,
    }
}

/// Extract pool specs plus shared set-group ID and global set-bonus caches.
pub fn extract_pool_with_context(
    primary_char: &D2SStruct,
    extra_chars: &[D2SStruct],
    stashes: &[SharedStash],
    resolver: GameDataResolver<'_>,
    formulas: &SkillFormulas,
    opts: &ExtractPoolOptions<'_>,
) -> Result<ExtractedPool, CommonError> {
    let kept_slots = parse_keep_gear(&opts.keep_equipped)?;
    let keep_all = kept_slots.len() == ALL_GEAR_SLOTS.len();
    let owned_ctx = opts.ctx.is_none().then(|| {
        resolve_extraction_context(
            primary_char,
            opts.pal_spec,
            opts.left_skill,
            opts.right_skill,
            opts.targets,
            opts.char_level_override,
        )
    });
    let eff_ctx = opts.ctx.or(owned_ctx.as_ref()).expect("context resolved");

    let mut set_group_ids: HashMap<String, engine::SetId> = HashMap::new();
    let mut global_set_cache: GlobalSetCache = HashMap::new();
    let mut items_ranked: Vec<((usize, i32), ItemSpec)> = Vec::new();
    let mut charms_ranked: Vec<((usize, i32, u16, u16), CharmSpec)> = Vec::new();

    let pool_entries = if eff_ctx.is_merc() {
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
        if is_ignored_item(entry.item, opts.ignore_ids) {
            continue;
        }
        let code = entry.item.code_str();
        let is_charm = charm_size(code.as_ref()).is_some();
        if keep_all && !(entry.is_active_primary || is_charm) {
            continue;
        }
        let item_opts = ItemToSpecOptions {
            skip_useful_slots: if entry.is_active_primary {
                Some(&kept_slots)
            } else {
                None
            },
            exclude_slots: if entry.is_active_primary {
                None
            } else {
                Some(&kept_slots)
            },
            allow_eth_melee: opts.allow_eth_melee,
            ignore_reqs: opts.ignore_reqs,
            ..ItemToSpecOptions::default()
        };
        let env = ExtractEnv {
            resolver: &entry.resolver,
            formulas,
            version: entry.version,
            ctx: eff_ctx,
        };
        let spec = item_to_spec(
            entry.item,
            &entry.loc,
            &env,
            Some(&mut set_group_ids),
            Some(&mut global_set_cache),
            &item_opts,
        );
        match spec {
            Some(ExtractedSpec::Item(item_spec)) => {
                items_ranked.push(((entry.source_idx, entry.locality_rank), *item_spec));
            }
            Some(ExtractedSpec::Charm(charm_spec)) => {
                charms_ranked.push((
                    (
                        entry.source_idx,
                        entry.locality_rank,
                        entry.item.column,
                        entry.item.row,
                    ),
                    charm_spec,
                ));
            }
            None => {}
        }
    }

    items_ranked.sort_by_key(|(key, _)| *key);
    charms_ranked.sort_by_key(|(key, _)| *key);

    Ok(ExtractedPool {
        items: items_ranked.into_iter().map(|(_, s)| s).collect(),
        charms: charms_ranked.into_iter().map(|(_, s)| s).collect(),
        set_group_ids,
        global_set_cache,
    })
}

/// Extract class-equippable [`ItemSpec`]s and [`CharmSpec`]s across characters and shared stashes.
pub fn extract_pool(
    primary_char: &D2SStruct,
    extra_chars: &[D2SStruct],
    stashes: &[SharedStash],
    resolver: GameDataResolver<'_>,
    formulas: &SkillFormulas,
    opts: &ExtractPoolOptions<'_>,
) -> Result<(Vec<ItemSpec>, Vec<CharmSpec>), CommonError> {
    let pool =
        extract_pool_with_context(primary_char, extra_chars, stashes, resolver, formulas, opts)?;
    Ok((pool.items, pool.charms))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use d2savior_core::io::{load_d2i, load_d2s};
    use d2savior_core::loader::{FsDataSource, GameData};
    use d2savior_core::versions::SaveVersion;

    use super::*;

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("workspace root")
    }

    #[test]
    fn extracts_sorc_and_shared_stash_pool() {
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
        .expect("load shared stash")
        .0
        .into_stash()
        .expect("expected shared stash");

        let (items, charms) = extract_pool(
            &sorc,
            &[],
            &[stash],
            resolver,
            &formulas,
            &ExtractPoolOptions::default(),
        )
        .expect("extract pool");

        assert!(!items.is_empty(), "expected extracted gear items");
        assert!(!charms.is_empty(), "expected extracted charms");
        assert!(items.iter().any(|i| i.slot == engine::Slot::Weapon));
        assert!(items.iter().any(|i| i.slot == engine::Slot::Armor));
        let stealths: Vec<_> = items
            .iter()
            .filter(|i| i.name.starts_with("Stealth ("))
            .collect();
        assert!(
            stealths.len() >= 2,
            "expected multiple Stealth bases in fixture pool"
        );
        for s in &stealths {
            assert_eq!(s.canonical_key(), "Stealth");
            assert!(s.is_runeword, "expected Stealth to be flagged as runeword");
        }
        assert!(
            items.iter().any(|i| i.rarity == ItemRarity::Unique),
            "expected at least one Unique item in fixture pool"
        );
        assert!(
            charms.iter().any(|c| c.rarity == ItemRarity::Magic),
            "expected at least one Magic charm in fixture pool"
        );
    }

    #[test]
    fn extracts_paladin_smite_pool() {
        let root = workspace_root();
        let src = FsDataSource::new(root.join("data"));
        let game_data = GameData::load(&src).expect("load game data");
        let formulas = SkillFormulas::load(&src).expect("load skill formulas");
        let resolver = GameDataResolver::new(&game_data, None, SaveVersion::D2R_3X);

        let (pal, _) = load_d2s(
            root.join("tests/fixtures/paladin_snapshot/smite.d2s"),
            &game_data,
        )
        .expect("load smite.d2s");

        let ctx = resolve_extraction_context(&pal, None, None, None, 1, None);
        assert_eq!(ctx.char_class, CharClass::Paladin);

        let (items, charms) = extract_pool(
            &pal,
            &[],
            &[],
            resolver,
            &formulas,
            &ExtractPoolOptions::default(),
        )
        .expect("extract paladin pool");
        assert!(!items.is_empty(), "expected extracted paladin gear");

        // Every extracted item and charm from a real save carries a non-zero GUID, and
        // passing those GUIDs via `ignore_ids` omits them from the extracted pool.
        let sample_item_guid = items
            .iter()
            .find(|i| i.guid != 0)
            .expect("expected item with non-zero guid")
            .guid;
        let sample_charm_guid = charms
            .iter()
            .find(|c| c.guid != 0)
            .expect("expected charm with non-zero guid")
            .guid;
        let ignored = [sample_item_guid, sample_charm_guid];
        let (filtered_items, filtered_charms) = extract_pool(
            &pal,
            &[],
            &[],
            resolver,
            &formulas,
            &ExtractPoolOptions {
                ignore_ids: &ignored,
                ..ExtractPoolOptions::default()
            },
        )
        .expect("extract filtered paladin pool");
        assert!(!filtered_items.iter().any(|i| i.guid == sample_item_guid));
        assert!(!filtered_charms.iter().any(|c| c.guid == sample_charm_guid));
        assert!(filtered_items.len() < items.len());
        assert!(filtered_charms.len() < charms.len());
    }

    #[test]
    fn qualify_unique_charm_name_tags_class_for_torch_and_leaves_others_unchanged() {
        let druid_props = [ParsedProperty {
            stat_id: StatId::CLASS_SKILLS,
            value: 3,
            params: vec![i64::from(CharClass::Druid.raw()), 3],
        }];
        assert_eq!(
            qualify_unique_charm_name("Hellfire Torch (Large Charm)".to_owned(), &druid_props),
            "Hellfire Torch (Druid) (Large Charm)"
        );

        let anni_props = [ParsedProperty {
            stat_id: StatId::ALL_SKILLS,
            value: 1,
            params: vec![1],
        }];
        assert_eq!(
            qualify_unique_charm_name("Annihilus (Small Charm)".to_owned(), &anni_props),
            "Annihilus (Small Charm)"
        );
    }
}
