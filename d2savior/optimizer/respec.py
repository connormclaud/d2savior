"""Respec stat budget and pre-respec skill allocation planner for D2R optimizer builds."""

import copy
from dataclasses import dataclass
from functools import lru_cache
from importlib.resources import files

from d2savior.core.constants import CLASS_SKILL_BASES
from d2savior.core.d2s_struct import CharSkills, D2SStruct
from d2savior.core.enums import CharClass, SkillId
from d2savior.core.loader import TsvReader


@dataclass(frozen=True, slots=True)
class ClassStatGrowth:
    """Level-1 starting attributes and per-point/per-level growth (in half-units for mana)."""

    start_str: int
    start_dex: int
    start_vit: int
    start_ene: int
    life_per_vit: int
    life_per_lvl: int
    mana_per_ene_2x: int
    mana_per_lvl_2x: int


CLASS_STAT_GROWTH: frozendict[CharClass, ClassStatGrowth] = frozendict(
    {
        CharClass.SORCERESS: ClassStatGrowth(
            start_str=10,
            start_dex=25,
            start_vit=10,
            start_ene=35,
            life_per_vit=2,
            life_per_lvl=1,
            mana_per_ene_2x=4,
            mana_per_lvl_2x=4,
        ),
        CharClass.PALADIN: ClassStatGrowth(
            start_str=25,
            start_dex=20,
            start_vit=25,
            start_ene=15,
            life_per_vit=3,
            life_per_lvl=2,
            mana_per_ene_2x=3,
            mana_per_lvl_2x=3,
        ),
    }
)


@dataclass(frozen=True, slots=True)
class RespecBudget:
    """Stat point budget and zero-investment baselines for an `optimize respec` run."""

    char_level: int
    stat_budget: int
    start_str: int
    start_dex: int
    start_vit: int
    start_ene: int
    zero_vit_life: int
    zero_ene_mana: int


def get_class_stat_growth(char_class: int | CharClass) -> ClassStatGrowth:
    """Return starting stats and per-level growth for a supported optimizer class."""
    cls_enum = CharClass(char_class)
    growth = CLASS_STAT_GROWTH.get(cls_enum)
    if growth is None:
        raise ValueError(f"Unsupported respec class '{cls_enum.display_name}'")
    return growth


def compute_respec_budget(char_data: D2SStruct, *, target_level: int | None = None) -> RespecBudget:
    """Compute total allocatable stat points and zero-investment life/mana for a respec.

    Works identically whether the character has already reset stats (all points in `statpts`)
    or still has old stats invested (pre-respec preview), preserving quest rewards such as
    Lam Esen's Tome (+5 stats) and The Golden Bird (+20 life).
    """
    growth = get_class_stat_growth(char_data.char_class)
    ps = char_data.player_stats
    cur_level = max(1, ps.level or char_data.char_level)
    eff_level = target_level if target_level is not None else cur_level
    if not (1 <= eff_level <= 99):
        raise ValueError(f"Target level must be between 1 and 99 (got {eff_level})")

    level_delta = eff_level - cur_level
    invested_str = max(0, ps.strength - growth.start_str)
    invested_dex = max(0, ps.dexterity - growth.start_dex)
    invested_vit = max(0, ps.vitality - growth.start_vit)
    invested_ene = max(0, ps.energy - growth.start_ene)

    stat_budget = max(
        0,
        invested_str
        + invested_dex
        + invested_vit
        + invested_ene
        + ps.stat_points_remaining
        + 5 * level_delta,
    )
    zero_vit_life = max(
        1,
        ps.max_life - growth.life_per_vit * invested_vit + growth.life_per_lvl * level_delta,
    )
    # Use fixed-point half-units from stat_values[9] (1/256ths >> 7 = 1/2ths) so Paladin
    # 1.5 mana/ene and 1.5 mana/lvl stay exact across odd invested_ene and negative level_delta.
    raw_mana_2x = ps.stat_values[9] >> 7
    zero_ene_mana_2x = (
        raw_mana_2x - growth.mana_per_ene_2x * invested_ene + growth.mana_per_lvl_2x * level_delta
    )
    zero_ene_mana = max(1, zero_ene_mana_2x // 2)

    return RespecBudget(
        char_level=eff_level,
        stat_budget=stat_budget,
        start_str=growth.start_str,
        start_dex=growth.start_dex,
        start_vit=growth.start_vit,
        start_ene=growth.start_ene,
        zero_vit_life=zero_vit_life,
        zero_ene_mana=zero_ene_mana,
    )


@dataclass(frozen=True, slots=True)
class _SkillNode:
    skill_id: int
    name: str
    char_class: CharClass
    reqlevel: int
    prereq_names: tuple[str, ...]


@dataclass(frozen=True, slots=True)
class SkillPlan:
    """Planned hard skill point allocation for a pre-respec preview."""

    spec: str
    total_points: int
    spent_points: int
    unspent_points: int
    skill_levels: tuple[int, ...]
    core_allocations: tuple[tuple[str, int], ...]
    prereq_allocations: tuple[tuple[str, int], ...]


_CHARCLASS_MAP: frozendict[str, CharClass] = frozendict(
    {
        "sor": CharClass.SORCERESS,
        "pal": CharClass.PALADIN,
    }
)

# (one_pointers, max_priority_order) per (CharClass, spec).
# Paladin specs assume 1 pt in Holy Shield without requiring an extra flag.
_SPEC_SKILL_TEMPLATES: frozendict[
    tuple[CharClass, str], tuple[tuple[str, ...], tuple[str, ...]]
] = frozendict(
    {
        (CharClass.PALADIN, "hammer"): (
            ("Holy Shield",),
            ("Blessed Hammer", "Concentration", "Vigor", "Blessed Aim", "Holy Shield"),
        ),
        (CharClass.PALADIN, "foh"): (
            ("Holy Shield",),
            ("Fist of the Heavens", "Holy Bolt", "Conviction", "Holy Shield"),
        ),
        (CharClass.PALADIN, "holy-bolt"): (
            ("Holy Shield",),
            ("Holy Bolt", "Fist of the Heavens", "Holy Shield"),
        ),
        (CharClass.PALADIN, "smite"): (
            ("Holy Shield",),
            ("Smite", "Fanaticism", "Holy Shield", "Defiance"),
        ),
        (CharClass.PALADIN, "zeal"): (
            ("Holy Shield",),
            ("Zeal", "Fanaticism", "Sacrifice", "Holy Shield"),
        ),
        (CharClass.PALADIN, "holy-fire"): (
            ("Holy Shield", "Zeal"),
            ("Holy Fire", "Resist Fire", "Salvation", "Zeal", "Holy Shield"),
        ),
        (CharClass.PALADIN, "holy-freeze"): (
            ("Holy Shield", "Zeal"),
            ("Holy Freeze", "Resist Cold", "Salvation", "Zeal", "Holy Shield"),
        ),
        (CharClass.PALADIN, "holy-shock"): (
            ("Holy Shield", "Zeal"),
            ("Holy Shock", "Resist Lightning", "Salvation", "Zeal", "Holy Shield"),
        ),
        (CharClass.PALADIN, "vengeance"): (
            ("Holy Shield",),
            (
                "Vengeance",
                "Conviction",
                "Resist Fire",
                "Resist Cold",
                "Resist Lightning",
                "Holy Shield",
            ),
        ),
        (CharClass.SORCERESS, "blizzard"): (
            ("Teleport", "Static Field", "Warmth", "Frozen Armor"),
            ("Blizzard", "Cold Mastery", "Ice Blast", "Glacial Spike", "Ice Bolt"),
        ),
        (CharClass.SORCERESS, "frozen-orb"): (
            ("Teleport", "Static Field", "Warmth", "Frozen Armor"),
            ("Frozen Orb", "Cold Mastery", "Ice Bolt"),
        ),
    }
)

_SKILL_ID_TO_SPEC: frozendict[tuple[CharClass, int], str] = frozendict(
    {
        (CharClass.PALADIN, 112): "hammer",
        (CharClass.PALADIN, 121): "foh",
        (CharClass.PALADIN, 101): "holy-bolt",
        (CharClass.PALADIN, 97): "smite",
        (CharClass.PALADIN, 106): "zeal",
        (CharClass.PALADIN, 102): "holy-fire",
        (CharClass.PALADIN, 114): "holy-freeze",
        (CharClass.PALADIN, 118): "holy-shock",
        (CharClass.PALADIN, 111): "vengeance",
        (CharClass.SORCERESS, 59): "blizzard",
        (CharClass.SORCERESS, 64): "frozen-orb",
    }
)


@lru_cache(maxsize=1)
def _load_skill_tree() -> dict[tuple[CharClass, str], _SkillNode]:
    """Load Paladin and Sorceress skill reqlevels and prerequisites from D2R skills.txt."""
    skills_path = files("d2savior.data") / "d2r" / "skills.txt"
    nodes: dict[tuple[CharClass, str], _SkillNode] = {}
    for row in TsvReader(skills_path):
        cc = _CHARCLASS_MAP.get(row.get("charclass"))
        if cc is None:
            continue
        sid = row.get_int("*Id", -1)
        name = row.get("skill")
        if sid < 0 or not name:
            continue
        prereqs = tuple(
            p for p in (row.get("reqskill1"), row.get("reqskill2"), row.get("reqskill3")) if p
        )
        nodes[(cc, name)] = _SkillNode(
            skill_id=sid,
            name=name,
            char_class=cc,
            reqlevel=row.get_int("reqlevel", 1),
            prereq_names=prereqs,
        )
    return nodes


_PALADIN_ELEMENTAL_AURAS: frozenset[int] = frozenset(
    {SkillId.HOLY_FIRE, SkillId.HOLY_FREEZE, SkillId.HOLY_SHOCK}
)


def resolve_respec_skill_spec(
    char_class: int | CharClass,
    *,
    left_skill: int | None = None,
    right_skill: int | None = None,
) -> str | None:
    """Resolve a pre-respec skill template spec from explicit `--left-skill` / `--right-skill`."""
    cls_enum = CharClass(char_class)
    if cls_enum == CharClass.PALADIN and right_skill in _PALADIN_ELEMENTAL_AURAS:
        return _SKILL_ID_TO_SPEC[(cls_enum, right_skill)]
    for sid in (left_skill, right_skill):
        if sid is not None and sid > 0:
            spec = _SKILL_ID_TO_SPEC.get((cls_enum, sid))
            if spec is not None:
                return spec
    return None


def compute_skill_point_budget(char_data: D2SStruct, *, target_level: int | None = None) -> int:
    """Compute total available skill points (allocated + unspent + level delta)."""
    cur_level = max(1, char_data.player_stats.level or char_data.char_level)
    eff_level = target_level if target_level is not None else cur_level
    if not (1 <= eff_level <= 99):
        raise ValueError(f"Target level must be between 1 and 99 (got {eff_level})")
    allocated = sum(char_data.skills.skill_levels) if char_data.skills else 0
    unspent = char_data.player_stats.skill_points_remaining
    return max(0, allocated + unspent + (eff_level - cur_level))


def plan_respec_skills(
    char_data: D2SStruct,
    spec: str,
    *,
    target_level: int | None = None,
) -> SkillPlan:
    """Allocate hard skill points for `spec` respecting D2R prereqs and character-level caps."""
    cls_enum = CharClass(char_data.char_class)
    template = _SPEC_SKILL_TEMPLATES.get((cls_enum, spec))
    if template is None:
        raise ValueError(f"Unsupported respec skill spec '{spec}' for {cls_enum.display_name}")

    cur_level = max(1, char_data.player_stats.level or char_data.char_level)
    eff_level = target_level if target_level is not None else cur_level
    total_points = compute_skill_point_budget(char_data, target_level=eff_level)
    one_pointers, max_order = template

    tree = _load_skill_tree()
    base_id = CLASS_SKILL_BASES[int(cls_enum)]
    levels = [0] * 30
    remaining = total_points

    def _collect_prereq_chain(name: str, out: list[str], seen: set[str]) -> bool:
        node = tree.get((cls_enum, name))
        if node is None or eff_level < node.reqlevel:
            return False
        for pname in node.prereq_names:
            if not _collect_prereq_chain(pname, out, seen):
                return False
        if name not in seen:
            seen.add(name)
            out.append(name)
        return True

    def _unlock(name: str) -> bool:
        nonlocal remaining
        chain: list[str] = []
        if not _collect_prereq_chain(name, chain, set()):
            return False
        needed = [s for s in chain if levels[tree[(cls_enum, s)].skill_id - base_id] == 0]
        if len(needed) > remaining:
            return False
        for s in needed:
            levels[tree[(cls_enum, s)].skill_id - base_id] = 1
            remaining -= 1
        return True

    # 1. Unlock 1-point utility skills (e.g. Holy Shield for Paladin, Teleport/Static for Sorc).
    for name in one_pointers:
        _unlock(name)

    # 2. Invest in core & synergy skills in priority order, respecting clvl cap.
    for name in max_order:
        if remaining <= 0:
            break
        if not _unlock(name):
            continue
        node = tree[(cls_enum, name)]
        cap = min(20, eff_level - node.reqlevel + 1)
        idx = node.skill_id - base_id
        add = min(remaining, max(0, cap - levels[idx]))
        levels[idx] += add
        remaining -= add

    core_order = list(dict.fromkeys((*max_order, *one_pointers)))
    core_set = set(core_order)
    core_allocs = tuple(
        (name, levels[tree[(cls_enum, name)].skill_id - base_id])
        for name in core_order
        if (cls_enum, name) in tree and levels[tree[(cls_enum, name)].skill_id - base_id] > 0
    )
    prereq_allocs = tuple(
        (node.name, levels[node.skill_id - base_id])
        for (_, _), node in sorted(tree.items(), key=lambda kv: kv[1].skill_id)
        if node.char_class == cls_enum
        and node.name not in core_set
        and levels[node.skill_id - base_id] > 0
    )
    spent = total_points - remaining
    return SkillPlan(
        spec=spec,
        total_points=total_points,
        spent_points=spent,
        unspent_points=remaining,
        skill_levels=tuple(levels),
        core_allocations=core_allocs,
        prereq_allocations=prereq_allocs,
    )


def apply_skill_plan(char_data: D2SStruct, plan: SkillPlan) -> D2SStruct:
    """Return a shallow copy of `char_data` with `skills.skill_levels` replaced by `plan`."""
    sim = copy.copy(char_data)
    sim_skills = copy.copy(char_data.skills) if char_data.skills is not None else CharSkills()
    sim_skills.skill_levels = list(plan.skill_levels)
    sim.skills = sim_skills
    return sim


def format_skill_plan(plan: SkillPlan) -> str:
    """Format a pre-respec `SkillPlan` as a concise multi-line report block."""
    spec_label = plan.spec.replace("-", " ").title()
    lines = [f"=== Respec Skill Plan — {spec_label} ({plan.total_points} pts) ==="]
    if plan.core_allocations:
        core_str = ", ".join(f"{name} {pts}" for name, pts in plan.core_allocations)
        lines.append(f"  Core   : {core_str}")
    if plan.prereq_allocations:
        prereq_pts = sum(pts for _, pts in plan.prereq_allocations)
        prereq_str = ", ".join(f"{name} {pts}" for name, pts in plan.prereq_allocations)
        lines.append(f"  Prereqs: {prereq_str} ({prereq_pts} pts)")
    if plan.unspent_points > 0:
        lines.append(f"  Unspent: {plan.unspent_points} pts")
    return "\n".join(lines)
