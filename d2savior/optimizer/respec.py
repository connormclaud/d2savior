"""Respec stat budget calculation for Diablo II: Resurrected optimizer builds."""

from dataclasses import dataclass

from d2savior.core.d2s_struct import D2SStruct
from d2savior.core.enums import CharClass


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
