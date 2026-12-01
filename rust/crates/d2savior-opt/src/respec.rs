//! Respec stat budget and pre-respec skill allocation planner for D2R optimizer builds.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use d2savior_core::constants::CLASS_SKILL_BASES;
use d2savior_core::d2s_struct::D2SStruct;
use d2savior_core::enums::{CharClass, SkillId};
use d2savior_core::loader::{DataError, DataSource, TsvTable};
use thiserror::Error;

/// Errors returned while computing respec budgets or skill plans.
#[derive(Debug, Error)]
pub enum RespecError {
    #[error("Unsupported respec class '{class}'")]
    UnsupportedClass { class: CharClass },
    #[error("Target level must be between 1 and 99 (got {level})")]
    InvalidTargetLevel { level: i32 },
    #[error("Unsupported respec skill spec '{spec}' for {class}")]
    UnsupportedSpec { spec: String, class: CharClass },
    #[error(transparent)]
    Data(#[from] DataError),
}

/// Level-1 starting attributes and per-point/per-level growth (in half-units for mana).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassStatGrowth {
    pub start_str: i32,
    pub start_dex: i32,
    pub start_vit: i32,
    pub start_ene: i32,
    pub life_per_vit: i32,
    pub life_per_lvl: i32,
    pub mana_per_ene_2x: i32,
    pub mana_per_lvl_2x: i32,
}

pub const SORCERESS_GROWTH: ClassStatGrowth = ClassStatGrowth {
    start_str: 10,
    start_dex: 25,
    start_vit: 10,
    start_ene: 35,
    life_per_vit: 2,
    life_per_lvl: 1,
    mana_per_ene_2x: 4,
    mana_per_lvl_2x: 4,
};

pub const PALADIN_GROWTH: ClassStatGrowth = ClassStatGrowth {
    start_str: 25,
    start_dex: 20,
    start_vit: 25,
    start_ene: 15,
    life_per_vit: 3,
    life_per_lvl: 2,
    mana_per_ene_2x: 3,
    mana_per_lvl_2x: 3,
};

/// Return starting stats and per-level growth for a supported optimizer class.
pub const fn class_stat_growth(char_class: CharClass) -> Result<ClassStatGrowth, RespecError> {
    match char_class {
        CharClass::Sorceress => Ok(SORCERESS_GROWTH),
        CharClass::Paladin => Ok(PALADIN_GROWTH),
        other => Err(RespecError::UnsupportedClass { class: other }),
    }
}

/// Stat point budget and zero-investment baselines for an `optimize respec` run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RespecBudget {
    pub char_level: i32,
    pub stat_budget: i32,
    pub start_str: i32,
    pub start_dex: i32,
    pub start_vit: i32,
    pub start_ene: i32,
    pub zero_vit_life: i32,
    pub zero_ene_mana: i32,
}

/// Compute total allocatable stat points and zero-investment life/mana for a respec.
///
/// Works identically whether the character has already reset stats or still has old stats
/// invested (pre-respec preview), preserving quest rewards such as Lam Esen's Tome (+5 stats)
/// and The Golden Bird (+20 life).
pub fn compute_respec_budget(
    char_data: &D2SStruct,
    target_level: Option<i32>,
) -> Result<RespecBudget, RespecError> {
    let growth = class_stat_growth(char_data.char_class())?;
    let ps = &char_data.player_stats;
    let ps_level = i32::try_from(ps.level()).unwrap_or(0);
    let cur_level = if ps_level > 0 {
        ps_level
    } else {
        i32::from(char_data.char_level())
    }
    .max(1);
    let eff_level = target_level.unwrap_or(cur_level);
    if !(1..=99).contains(&eff_level) {
        return Err(RespecError::InvalidTargetLevel { level: eff_level });
    }

    let level_delta = eff_level - cur_level;
    let invested_str = (ps.strength() as i32 - growth.start_str).max(0);
    let invested_dex = (ps.dexterity() as i32 - growth.start_dex).max(0);
    let invested_vit = (ps.vitality() as i32 - growth.start_vit).max(0);
    let invested_ene = (ps.energy() as i32 - growth.start_ene).max(0);

    let stat_budget = (invested_str
        + invested_dex
        + invested_vit
        + invested_ene
        + ps.stat_points_remaining() as i32
        + 5 * level_delta)
        .max(0);

    let zero_vit_life = (ps.max_life() as i32 - growth.life_per_vit * invested_vit
        + growth.life_per_lvl * level_delta)
        .max(1);

    // Fixed-point half-units from stat_values[9] (1/256ths >> 7 = 1/2ths) keep Paladin's
    // 1.5 mana/ene and 1.5 mana/lvl exact across odd invested_ene and negative level_delta.
    let raw_mana_2x = (ps.stat_values[9] >> 7) as i32;
    let zero_ene_mana_2x =
        raw_mana_2x - growth.mana_per_ene_2x * invested_ene + growth.mana_per_lvl_2x * level_delta;
    let zero_ene_mana = zero_ene_mana_2x.div_euclid(2).max(1);

    Ok(RespecBudget {
        char_level: eff_level,
        stat_budget,
        start_str: growth.start_str,
        start_dex: growth.start_dex,
        start_vit: growth.start_vit,
        start_ene: growth.start_ene,
        zero_vit_life,
        zero_ene_mana,
    })
}

#[derive(Debug, Clone)]
struct SkillNode {
    skill_id: u16,
    name: String,
    char_class: CharClass,
    reqlevel: i32,
    prereq_names: Vec<String>,
}

/// Loaded skill prerequisite & required-level tree for supported optimizer classes.
#[derive(Debug, Clone)]
pub struct SkillTree {
    nodes: HashMap<(CharClass, String), SkillNode>,
}

impl SkillTree {
    /// Load Paladin and Sorceress skill reqlevels and prerequisites from `d2r/skills.txt`.
    pub fn load(source: &dyn DataSource) -> Result<Self, RespecError> {
        let content = source.read_file("d2r/skills.txt")?;
        let table = TsvTable::parse(&content, false, true, None);
        let mut nodes = HashMap::new();
        for row in table.rows() {
            let cc = match row.get("charclass") {
                "sor" => CharClass::Sorceress,
                "pal" => CharClass::Paladin,
                _ => continue,
            };
            let sid_raw = row.get_int("*Id", -1);
            let Ok(skill_id) = u16::try_from(sid_raw) else {
                continue;
            };
            let name = row.get("skill");
            if name.is_empty() {
                continue;
            }
            let prereq_names: Vec<String> = ["reqskill1", "reqskill2", "reqskill3"]
                .into_iter()
                .map(|col| row.get(col))
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            nodes.insert(
                (cc, name.to_owned()),
                SkillNode {
                    skill_id,
                    name: name.to_owned(),
                    char_class: cc,
                    reqlevel: row.get_int("reqlevel", 1),
                    prereq_names,
                },
            );
        }
        Ok(Self { nodes })
    }
}

/// Planned hard skill point allocation for a pre-respec preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillPlan {
    pub spec: String,
    pub total_points: i32,
    pub spent_points: i32,
    pub unspent_points: i32,
    pub skill_levels: [u8; 30],
    pub core_allocations: Vec<(String, u8)>,
    pub prereq_allocations: Vec<(String, u8)>,
}

fn spec_skill_template(
    char_class: CharClass,
    spec: &str,
) -> Option<(&'static [&'static str], &'static [&'static str])> {
    match (char_class, spec) {
        (CharClass::Paladin, "hammer") => Some((
            &["Holy Shield"],
            &[
                "Blessed Hammer",
                "Concentration",
                "Vigor",
                "Blessed Aim",
                "Holy Shield",
            ],
        )),
        (CharClass::Paladin, "foh") => Some((
            &["Holy Shield"],
            &[
                "Fist of the Heavens",
                "Holy Bolt",
                "Conviction",
                "Holy Shield",
            ],
        )),
        (CharClass::Paladin, "holy-bolt") => Some((
            &["Holy Shield"],
            &["Holy Bolt", "Fist of the Heavens", "Holy Shield"],
        )),
        (CharClass::Paladin, "smite") => Some((
            &["Holy Shield"],
            &["Smite", "Fanaticism", "Holy Shield", "Defiance"],
        )),
        (CharClass::Paladin, "zeal") => Some((
            &["Holy Shield"],
            &["Zeal", "Fanaticism", "Sacrifice", "Holy Shield"],
        )),
        (CharClass::Paladin, "holy-fire") => Some((
            &["Holy Shield", "Zeal"],
            &[
                "Holy Fire",
                "Resist Fire",
                "Salvation",
                "Zeal",
                "Holy Shield",
            ],
        )),
        (CharClass::Paladin, "holy-freeze") => Some((
            &["Holy Shield", "Zeal"],
            &[
                "Holy Freeze",
                "Resist Cold",
                "Salvation",
                "Zeal",
                "Holy Shield",
            ],
        )),
        (CharClass::Paladin, "holy-shock") => Some((
            &["Holy Shield", "Zeal"],
            &[
                "Holy Shock",
                "Resist Lightning",
                "Salvation",
                "Zeal",
                "Holy Shield",
            ],
        )),
        (CharClass::Paladin, "vengeance") => Some((
            &["Holy Shield"],
            &[
                "Vengeance",
                "Conviction",
                "Resist Fire",
                "Resist Cold",
                "Resist Lightning",
                "Holy Shield",
            ],
        )),
        (CharClass::Sorceress, "blizzard") => Some((
            &["Teleport", "Static Field", "Warmth", "Frozen Armor"],
            &[
                "Blizzard",
                "Cold Mastery",
                "Ice Blast",
                "Glacial Spike",
                "Ice Bolt",
            ],
        )),
        (CharClass::Sorceress, "frozen-orb") => Some((
            &["Teleport", "Static Field", "Warmth", "Frozen Armor"],
            &["Frozen Orb", "Cold Mastery", "Ice Bolt"],
        )),
        _ => None,
    }
}

const fn skill_id_to_spec(char_class: CharClass, skill_id: SkillId) -> Option<&'static str> {
    match (char_class, skill_id.raw()) {
        (CharClass::Paladin, 112) => Some("hammer"),
        (CharClass::Paladin, 121) => Some("foh"),
        (CharClass::Paladin, 101) => Some("holy-bolt"),
        (CharClass::Paladin, 97) => Some("smite"),
        (CharClass::Paladin, 106) => Some("zeal"),
        (CharClass::Paladin, 102) => Some("holy-fire"),
        (CharClass::Paladin, 114) => Some("holy-freeze"),
        (CharClass::Paladin, 118) => Some("holy-shock"),
        (CharClass::Paladin, 111) => Some("vengeance"),
        (CharClass::Sorceress, 59) => Some("blizzard"),
        (CharClass::Sorceress, 64) => Some("frozen-orb"),
        _ => None,
    }
}

/// Resolve a pre-respec skill template spec from explicit `--left-skill` / `--right-skill`.
#[must_use]
pub fn resolve_respec_skill_spec(
    char_class: CharClass,
    left_skill: Option<SkillId>,
    right_skill: Option<SkillId>,
) -> Option<&'static str> {
    if char_class == CharClass::Paladin
        && let Some(rs) = right_skill
        && matches!(
            rs,
            SkillId::HOLY_FIRE | SkillId::HOLY_FREEZE | SkillId::HOLY_SHOCK
        )
    {
        return skill_id_to_spec(char_class, rs);
    }
    for sid in [left_skill, right_skill].into_iter().flatten() {
        if sid.raw() > 0
            && let Some(spec) = skill_id_to_spec(char_class, sid)
        {
            return Some(spec);
        }
    }
    None
}

/// Compute total available skill points (allocated + unspent + level delta).
pub fn compute_skill_point_budget(
    char_data: &D2SStruct,
    target_level: Option<i32>,
) -> Result<i32, RespecError> {
    let ps_level = i32::try_from(char_data.player_stats.level()).unwrap_or(0);
    let cur_level = if ps_level > 0 {
        ps_level
    } else {
        i32::from(char_data.char_level())
    }
    .max(1);
    let eff_level = target_level.unwrap_or(cur_level);
    if !(1..=99).contains(&eff_level) {
        return Err(RespecError::InvalidTargetLevel { level: eff_level });
    }
    let allocated: i32 = if char_data.skills.is_valid() {
        char_data
            .skills
            .skill_levels
            .iter()
            .map(|&v| i32::from(v))
            .sum()
    } else {
        0
    };
    let unspent = char_data.player_stats.skill_points_remaining() as i32;
    Ok((allocated + unspent + (eff_level - cur_level)).max(0))
}

fn collect_prereq_chain<'a>(
    tree: &'a SkillTree,
    char_class: CharClass,
    eff_level: i32,
    name: &'a str,
    out: &mut Vec<&'a str>,
    seen: &mut HashSet<&'a str>,
) -> bool {
    let Some(node) = tree.nodes.get(&(char_class, name.to_owned())) else {
        return false;
    };
    if eff_level < node.reqlevel {
        return false;
    }
    for pname in &node.prereq_names {
        if !collect_prereq_chain(tree, char_class, eff_level, pname, out, seen) {
            return false;
        }
    }
    if seen.insert(node.name.as_str()) {
        out.push(node.name.as_str());
    }
    true
}

/// Allocate hard skill points for `spec` respecting D2R prereqs and character-level caps.
pub fn plan_respec_skills(
    char_data: &D2SStruct,
    spec: &str,
    tree: &SkillTree,
    target_level: Option<i32>,
) -> Result<SkillPlan, RespecError> {
    let char_class = char_data.char_class();
    let Some((one_pointers, max_order)) = spec_skill_template(char_class, spec) else {
        return Err(RespecError::UnsupportedSpec {
            spec: spec.to_owned(),
            class: char_class,
        });
    };

    let ps_level = i32::try_from(char_data.player_stats.level()).unwrap_or(0);
    let cur_level = if ps_level > 0 {
        ps_level
    } else {
        i32::from(char_data.char_level())
    }
    .max(1);
    let eff_level = target_level.unwrap_or(cur_level);
    let total_points = compute_skill_point_budget(char_data, Some(eff_level))?;

    let base_id = *CLASS_SKILL_BASES
        .get(usize::from(char_class.raw()))
        .ok_or(RespecError::UnsupportedClass { class: char_class })?;

    let mut levels = [0u8; 30];
    let mut remaining = total_points;

    let unlock = |name: &str, levels: &mut [u8; 30], remaining: &mut i32| -> bool {
        let mut chain = Vec::new();
        let mut seen = HashSet::new();
        if !collect_prereq_chain(tree, char_class, eff_level, name, &mut chain, &mut seen) {
            return false;
        }
        let needed: Vec<usize> = chain
            .into_iter()
            .filter_map(|s| {
                let node = tree.nodes.get(&(char_class, s.to_owned()))?;
                let idx = usize::from(node.skill_id.checked_sub(base_id)?);
                (idx < 30 && levels[idx] == 0).then_some(idx)
            })
            .collect();
        if needed.len() as i32 > *remaining {
            return false;
        }
        for idx in needed {
            levels[idx] = 1;
            *remaining -= 1;
        }
        true
    };

    // 1. Unlock 1-point utility skills.
    for &name in one_pointers {
        let _ = unlock(name, &mut levels, &mut remaining);
    }

    // 2. Invest in core & synergy skills in priority order, respecting clvl cap.
    for &name in max_order {
        if remaining <= 0 {
            break;
        }
        if !unlock(name, &mut levels, &mut remaining) {
            continue;
        }
        if let Some(node) = tree.nodes.get(&(char_class, name.to_owned()))
            && let Some(idx) = node.skill_id.checked_sub(base_id).map(usize::from)
            && idx < 30
        {
            let cap = 20.min(eff_level - node.reqlevel + 1);
            let add = remaining.min((cap - i32::from(levels[idx])).max(0));
            levels[idx] = levels[idx].saturating_add(add as u8);
            remaining -= add;
        }
    }

    let mut core_order: Vec<&str> = Vec::new();
    let mut core_set: HashSet<&str> = HashSet::new();
    for &name in max_order.iter().chain(one_pointers.iter()) {
        if core_set.insert(name) {
            core_order.push(name);
        }
    }

    let mut core_allocations = Vec::new();
    for name in core_order {
        if let Some(node) = tree.nodes.get(&(char_class, name.to_owned()))
            && let Some(idx) = node.skill_id.checked_sub(base_id).map(usize::from)
            && idx < 30
            && levels[idx] > 0
        {
            core_allocations.push((name.to_owned(), levels[idx]));
        }
    }

    let mut class_nodes: Vec<&SkillNode> = tree
        .nodes
        .values()
        .filter(|n| n.char_class == char_class && !core_set.contains(n.name.as_str()))
        .collect();
    class_nodes.sort_unstable_by_key(|n| n.skill_id);

    let mut prereq_allocations = Vec::new();
    for node in class_nodes {
        if let Some(idx) = node.skill_id.checked_sub(base_id).map(usize::from)
            && idx < 30
            && levels[idx] > 0
        {
            prereq_allocations.push((node.name.clone(), levels[idx]));
        }
    }

    let spent_points = total_points - remaining;
    Ok(SkillPlan {
        spec: spec.to_owned(),
        total_points,
        spent_points,
        unspent_points: remaining,
        skill_levels: levels,
        core_allocations,
        prereq_allocations,
    })
}

/// Return a cloned [`D2SStruct`] with `skills.skill_levels` replaced by `plan`.
#[must_use]
pub fn apply_skill_plan(char_data: &D2SStruct, plan: &SkillPlan) -> D2SStruct {
    let mut sim = char_data.clone();
    sim.skills.skill_levels = plan.skill_levels;
    sim
}

fn title_case_spec(spec: &str) -> String {
    spec.split('-')
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => {
                    let mut s = first.to_uppercase().to_string();
                    s.push_str(&chars.as_str().to_lowercase());
                    s
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Format a pre-respec [`SkillPlan`] as a concise multi-line report block.
#[must_use]
pub fn format_skill_plan(plan: &SkillPlan) -> String {
    let spec_label = title_case_spec(&plan.spec);
    let mut out = format!(
        "=== Respec Skill Plan — {spec_label} ({} pts) ===",
        plan.total_points
    );
    if !plan.core_allocations.is_empty() {
        out.push_str("\n  Core   : ");
        for (i, (name, pts)) in plan.core_allocations.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            let _ = write!(out, "{name} {pts}");
        }
    }
    if !plan.prereq_allocations.is_empty() {
        let prereq_pts: usize = plan
            .prereq_allocations
            .iter()
            .map(|(_, pts)| usize::from(*pts))
            .sum();
        out.push_str("\n  Prereqs: ");
        for (i, (name, pts)) in plan.prereq_allocations.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            let _ = write!(out, "{name} {pts}");
        }
        let _ = write!(out, " ({prereq_pts} pts)");
    }
    if plan.unspent_points > 0 {
        let _ = write!(out, "\n  Unspent: {} pts", plan.unspent_points);
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use d2savior_core::io::load_d2s;
    use d2savior_core::loader::{FsDataSource, GameData};

    use super::*;

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    #[test]
    fn respec_budget_and_skill_plan_on_sorc_and_paladin_fixtures() {
        let root = repo_root();
        let data_dir = root.join("d2savior/data");
        let source = FsDataSource::new(&data_dir);
        let gd = GameData::load(&source).unwrap();
        let tree = SkillTree::load(&source).unwrap();

        let (sorc, _) = load_d2s(root.join("tests/fixtures/Sorc.d2s"), &gd).unwrap();
        let budget = compute_respec_budget(&sorc, None).unwrap();
        assert_eq!(budget.char_level, i32::from(sorc.char_level()));
        assert_eq!(budget.start_str, 10);
        assert!(budget.stat_budget > 0);
        assert!(budget.zero_vit_life >= 1);
        assert!(budget.zero_ene_mana >= 1);

        let plan = plan_respec_skills(&sorc, "blizzard", &tree, Some(45)).unwrap();
        assert_eq!(plan.spent_points + plan.unspent_points, plan.total_points);
        assert!(plan.core_allocations.iter().any(|(n, _)| n == "Blizzard"));
        let formatted = format_skill_plan(&plan);
        assert!(formatted.contains("=== Respec Skill Plan — Blizzard"));

        let (pal, _) =
            load_d2s(root.join("tests/fixtures/paladin_snapshot/smite.d2s"), &gd).unwrap();
        let pal_plan = plan_respec_skills(&pal, "hammer", &tree, Some(75)).unwrap();
        assert!(
            pal_plan
                .core_allocations
                .iter()
                .any(|(n, _)| n == "Blessed Hammer")
        );
        assert_eq!(
            resolve_respec_skill_spec(
                CharClass::Paladin,
                Some(SkillId::ZEAL),
                Some(SkillId::HOLY_FIRE)
            ),
            Some("holy-fire")
        );
    }
}
