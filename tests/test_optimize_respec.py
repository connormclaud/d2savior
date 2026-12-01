"""Unit and CLI tests for `d2savior optimize respec`."""

from pathlib import Path
from typing import cast

import pytest

from d2savior.cli_optimize import cmd_optimize
from d2savior.core.d2s_struct import CharSkills, D2SStruct
from d2savior.core.enums import CharClass
from d2savior.core.io import load_d2s
from d2savior.optimizer import (
    HAS_NATIVE,
    BuildResult,
    apply_skill_plan,
    compute_respec_budget,
    format_build_report,
    format_skill_plan,
    plan_respec_skills,
    resolve_respec_skill_spec,
)

FIXTURES = Path(__file__).parent / "fixtures"


def _make_char(
    char_class: CharClass,
    *,
    level: int,
    strength: int,
    dexterity: int,
    vitality: int,
    energy: int,
    statpts: int,
    max_life: int,
    max_mana: int,
) -> D2SStruct:
    ch = D2SStruct()
    ch.char_class = int(char_class)
    ch.char_level = level
    ps = ch.player_stats
    ps.stat_values[0] = strength
    ps.stat_values[1] = energy
    ps.stat_values[2] = dexterity
    ps.stat_values[3] = vitality
    ps.stat_values[4] = statpts
    ps.stat_values[7] = max_life << 8
    ps.stat_values[9] = max_mana << 8
    ps.stat_values[0xC] = level
    return ch


def test_compute_respec_budget_paladin_pre_and_post_respec_parity() -> None:
    # Level 55 Paladin with 1x Lam Esen (+5 stats -> 275 total) and 1x Golden Bird (+20 life).
    # Base zero-vit life = 55 + 54*2 + 20 = 183. Base zero-ene mana = 15 + 54*1.5 = 96.
    invested = _make_char(
        CharClass.PALADIN,
        level=55,
        strength=100,  # +75
        dexterity=95,  # +75
        vitality=140,  # +115 -> +345 life
        energy=25,  # +10 -> +15 mana
        statpts=0,
        max_life=183 + 345,
        max_mana=96 + 15,
    )
    fresh_reset = _make_char(
        CharClass.PALADIN,
        level=55,
        strength=25,
        dexterity=20,
        vitality=25,
        energy=15,
        statpts=275,
        max_life=183,
        max_mana=96,
    )

    b_pre = compute_respec_budget(invested)
    b_post = compute_respec_budget(fresh_reset)
    assert b_pre == b_post
    assert b_pre.char_level == 55
    assert b_pre.stat_budget == 275
    assert b_pre.start_str == 25
    assert b_pre.start_dex == 20
    assert b_pre.start_vit == 25
    assert b_pre.start_ene == 15
    assert b_pre.zero_vit_life == 183
    assert b_pre.zero_ene_mana == 96

    # Scaling to level 75 (+20 levels -> +100 stats, +40 life, +30 mana).
    b_75 = compute_respec_budget(invested, target_level=75)
    assert b_75.char_level == 75
    assert b_75.stat_budget == 375
    assert b_75.zero_vit_life == 223
    assert b_75.zero_ene_mana == 126

    # Fractional Paladin mana (1.5/lvl): lvl 30 Paladin has 15 + 29*1.5 = 58.5 mana (14976/256).
    frac_pal = _make_char(
        CharClass.PALADIN,
        level=30,
        strength=25,
        dexterity=20,
        vitality=25,
        energy=15,
        statpts=145,
        max_life=113,
        max_mana=58,
    )
    frac_pal.player_stats.stat_values[9] = 14976  # 58.5 * 256
    assert compute_respec_budget(frac_pal, target_level=30).zero_ene_mana == 58
    assert compute_respec_budget(frac_pal, target_level=31).zero_ene_mana == 60
    assert compute_respec_budget(frac_pal, target_level=29).zero_ene_mana == 57

    with pytest.raises(ValueError, match="between 1 and 99"):
        compute_respec_budget(invested, target_level=100)


def test_compute_respec_budget_sorceress_and_report_line() -> None:
    sorc = _make_char(
        CharClass.SORCERESS,
        level=80,
        strength=156,  # +146
        dexterity=25,  # +0
        vitality=259,  # +249 -> +498 life
        energy=35,  # +0
        statpts=0,
        max_life=40 + 79 + 498,
        max_mana=35 + 158,
    )
    b = compute_respec_budget(sorc)
    assert b.stat_budget == 395
    assert b.zero_vit_life == 119
    assert b.zero_ene_mana == 193

    class _FakeRes:
        skills = 10
        primary_skill_bonus = 0
        action_skill_bonus = 0
        aura_skill_bonus = 0
        dps = 0.0
        used_zeal = False
        blizz_avg = 0.0
        cm_pierce = 0
        fcr = 105
        fcr_bp = 105
        fhr = 86
        fhr_bp = 86
        frw = 0
        ias = 0
        ias_bp = 0
        ias_frames = 0
        ias_last_frames = 0
        cb = 0
        cbf = False
        pdr_pct = 0
        life_leech = 0
        mf = 0
        fr = 75
        fr_raw = 75
        max_fr = 75
        lr = 75
        lr_raw = 75
        max_lr = 75
        cr = 75
        cr_raw = 75
        max_cr = 75
        pr = 0
        pr_raw = 0
        max_pr = 75
        life_no_bo = 900
        life_bo = 900
        mana_bo = 300
        bo_lvl = 0
        charm_slots = 0
        gear_defense = 500
        defense = 500
        enemy_cth = 50
        block_pct = 75
        fbr = 0
        fbr_bp = 0
        fbr_frames = 2
        has_shield = True
        hs_active = True
        alloc_str = 86
        alloc_dex = 100
        alloc_vit = 159
        alloc_ene = 15
        gear_str = 12
        gear_dex = 8
        charm_str = 5
        charm_dex = 3
        respec_stat_budget = 275
        items: tuple[object, ...] = ()
        charms: tuple[object, ...] = ()
        evaluated_candidates = 1

    report = format_build_report(
        "Respec Test",
        [cast(BuildResult, _FakeRes())],
        char_class=int(CharClass.PALADIN),
        diff_name="Nightmare",
    )
    assert (
        "  Stats (275 pts): Str 86 (+61) | Dex 100 (+80) | Vit 159 (+134) | Ene 15 (+0)" in report
    )
    assert (
        "  Str/Dex from gear/inv: Str +12 gear, +5 inv (total 103) | Dex +8 gear, +3 inv (total 111)"
        in report
    )
    assert "Block: 75% (FBR 0%, 2f w/ HS)" in report


@pytest.mark.skipif(not HAS_NATIVE, reason="d2savior._native Rust extension not built")
def test_cli_optimize_respec_runs_on_sorc_fixture(capsys: pytest.CaptureFixture[str]) -> None:
    sorc_path = FIXTURES / "sork.d2s"
    stash_path = FIXTURES / "ModernSharedStashSoftCoreV2.d2i"
    char_data, _ = load_d2s(str(sorc_path))
    expected_budget = compute_respec_budget(char_data, target_level=85).stat_budget

    rc = cmd_optimize(
        [
            "respec",
            "-b",
            "max-res",
            "--limit",
            "1",
            "--level",
            "85",
            str(sorc_path),
            str(stash_path),
        ]
    )
    assert rc == 0
    out = capsys.readouterr().out
    assert f"Stats ({expected_budget} pts):" in out
    assert "Str " in out
    assert "Dex " in out
    assert "Vit " in out
    assert "Ene 35 (+0)" in out


def test_plan_respec_skills_hammerdin_61_pts_and_clvl_cap() -> None:
    pal = _make_char(
        CharClass.PALADIN,
        level=58,
        strength=25,
        dexterity=20,
        vitality=25,
        energy=15,
        statpts=285,
        max_life=169,
        max_mana=100,
    )
    pal.player_stats.stat_values[5] = 61  # 57 lvl-up + 4 quest skill points
    assert resolve_respec_skill_spec(CharClass.PALADIN, left_skill=112) == "hammer"
    # Elemental aura on right_skill takes precedence over zeal/smite on left_skill.
    assert (
        resolve_respec_skill_spec(CharClass.PALADIN, left_skill=106, right_skill=102) == "holy-fire"
    )

    plan = plan_respec_skills(pal, "hammer")
    assert plan.total_points == 61
    assert plan.spent_points == 61
    assert plan.unspent_points == 0
    assert dict(plan.core_allocations) == {
        "Blessed Hammer": 20,
        "Concentration": 20,
        "Vigor": 12,
        "Blessed Aim": 1,
        "Holy Shield": 1,
    }
    assert sum(pts for _, pts in plan.prereq_allocations) == 7
    assert sum(plan.skill_levels) == 61

    sim = apply_skill_plan(pal, plan)
    assert sim.skills.skill_levels[16] == 20  # Blessed Hammer
    assert sim.skills.skill_levels[21] == 1  # Holy Shield
    # Original character skills must not be mutated.
    assert pal.skills.skill_levels != sim.skills.skill_levels

    formatted = format_skill_plan(plan)
    assert "=== Respec Skill Plan — Hammer (61 pts) ===" in formatted
    assert (
        "Blessed Hammer 20, Concentration 20, Vigor 12, Blessed Aim 1, Holy Shield 1" in formatted
    )
    assert "(7 pts)" in formatted

    # Level 25 clvl cap: Blessed Hammer capped at 25 - 18 + 1 = 8, Holy Shield = 1.
    low_plan = plan_respec_skills(pal, "hammer", target_level=25)
    assert dict(low_plan.core_allocations)["Blessed Hammer"] == 8
    assert dict(low_plan.core_allocations)["Holy Shield"] == 1

    # apply_skill_plan works defensively when char_data.skills is None.
    pal.skills = cast(CharSkills, None)
    sim_none = apply_skill_plan(pal, plan)
    assert sim_none.skills.skill_levels[16] == 20


@pytest.mark.skipif(not HAS_NATIVE, reason="d2savior._native Rust extension not built")
def test_cli_optimize_respec_pre_respec_smiter_to_hammerdin(
    capsys: pytest.CaptureFixture[str],
) -> None:
    smite_path = FIXTURES / "paladin_snapshot" / "smite.d2s"
    stash_path = FIXTURES / "ModernSharedStashSoftCoreV2.d2i"
    rc = cmd_optimize(
        [
            "respec",
            "--left-skill",
            "blessed-hammer",
            "--max-block",
            "--level",
            "58",
            "--limit",
            "1",
            str(smite_path),
            str(stash_path),
        ]
    )
    assert rc == 0
    out = capsys.readouterr().out
    assert "=== Respec Skill Plan — Hammer (" in out
    assert "Blessed Hammer 20" in out
    assert "Holy Shield 1" in out
    assert "Paladin Leveling — Blessed Hammer (lvl 58" in out
    assert "Stats (" in out
    assert "Str/Dex from gear/inv: Str " in out
    assert "Block: 75% (" in out
    assert "w/ HS)" in out
    assert "(Blessed Hammer)" in out
    assert "DPS: " in out
    assert "Crushing Blow" not in out


def test_build_paladin_caster_dps_tables_hammer_holy_bolt_and_foh() -> None:
    from d2savior.optimizer.skill_tables import build_paladin_caster_dps_tables

    pal = _make_char(
        CharClass.PALADIN,
        level=56,
        strength=25,
        dexterity=20,
        vitality=25,
        energy=15,
        statpts=285,
        max_life=165,
        max_mana=97,
    )
    pal.player_stats.stat_values[5] = 61  # skill_points_remaining
    # Hammerdin: Blessed Hammer 20, Concentration 20, Vigor 12, Blessed Aim 1
    plan = plan_respec_skills(pal, "hammer")
    hammer_pal = apply_skill_plan(pal, plan)
    tbl = build_paladin_caster_dps_tables(hammer_pal, "hammer", max_bonus=10)
    assert tbl.spell_is_aoe is True
    assert tbl.spell_cooldown_frames == 0
    assert len(tbl.spell_dmg) == 11
    assert len(tbl.spell_aura_mult) == 11
    # Concentration lvl 20 ED% = 60 + 19*15 = 345% -> 50% share = 172% -> 2.72x
    assert tbl.spell_aura_mult[0] == pytest.approx(2.72)
    # Concentration lvl 26 (+6 skills) ED% = 60 + 25*15 = 435% -> 50% share = 217% -> 3.17x
    assert tbl.spell_aura_mult[6] == pytest.approx(3.17)
    assert tbl.spell_dmg[6] > tbl.spell_dmg[0] > 0.0

    # Explicitly disabling right-hand aura suppresses Concentration multiplier.
    tbl_no_aura = build_paladin_caster_dps_tables(hammer_pal, "hammer", right_skill=-1, max_bonus=5)
    assert tbl_no_aura.spell_aura_mult == ()

    # FoH has a 10-frame cooldown and non-empty lightning damage table.
    foh_plan = plan_respec_skills(pal, "foh")
    foh_pal = apply_skill_plan(pal, foh_plan)
    foh_tbl = build_paladin_caster_dps_tables(foh_pal, "foh", max_bonus=5)
    assert foh_tbl.spell_cooldown_frames == 10
    assert foh_tbl.spell_is_aoe is False
    assert foh_tbl.spell_dmg[5] > foh_tbl.spell_dmg[0] > 0.0


def test_paladin_caster_skill_prop_routing_splits_combat_and_offensive_tabs() -> None:
    from d2savior.core.enums import SkillId, StatId
    from d2savior.optimizer.extract_props import _apply_paladin_skill_prop, _PropAcc
    from d2savior.optimizer.skill_tables import resolve_paladin_aura_id

    pal = _make_char(
        CharClass.PALADIN,
        level=56,
        strength=25,
        dexterity=20,
        vitality=25,
        energy=15,
        statpts=285,
        max_life=165,
        max_mana=97,
    )
    pal.player_stats.stat_values[5] = 61
    hammer_pal = apply_skill_plan(pal, plan_respec_skills(pal, "hammer"))
    assert resolve_paladin_aura_id(hammer_pal, "hammer") == SkillId.CONCENTRATION
    assert resolve_paladin_aura_id(hammer_pal, "hammer", right_skill=-1) is None

    acc = _PropAcc()
    pal_id = int(CharClass.PALADIN)
    # +2 Combat Skills (tab 0) -> action_skill_bonus & def_skill (NOT class_skills)
    _apply_paladin_skill_prop(
        acc,
        StatId.SKILL_TAB,
        [0, pal_id, 2],
        "hammer",
        SkillId.BLESSED_HAMMER,
        frozenset({0}),
        "caster",
    )
    # +1 Offensive Auras (tab 1) -> aura_skill_bonus
    _apply_paladin_skill_prop(
        acc,
        StatId.SKILL_TAB,
        [1, pal_id, 1],
        "hammer",
        SkillId.BLESSED_HAMMER,
        frozenset({0}),
        "caster",
    )
    # +3 Blessed Hammer staffmod -> action_skill_bonus
    _apply_paladin_skill_prop(
        acc,
        StatId.SINGLE_SKILL,
        [SkillId.BLESSED_HAMMER, 3],
        "hammer",
        SkillId.BLESSED_HAMMER,
        frozenset({0}),
        "caster",
    )
    # +2 Concentration staffmod -> aura_skill_bonus
    _apply_paladin_skill_prop(
        acc,
        StatId.SINGLE_SKILL,
        [SkillId.CONCENTRATION, 2],
        "hammer",
        SkillId.BLESSED_HAMMER,
        frozenset({0}),
        "caster",
    )
    assert acc.class_skills == 0
    assert acc.action_skill_bonus == 5
    assert acc.def_skill == 2
    assert acc.aura_skill_bonus == 3


def test_native_optimize_builds_handles_sigint() -> None:
    import os
    import signal
    import sys
    import threading
    import time

    from d2savior.optimizer.native import (
        HAS_NATIVE,
        BuildConstraints,
        CharacterStats,
        ItemSpec,
        optimize_builds,
    )

    if not HAS_NATIVE or sys.platform == "win32":
        pytest.skip("requires native extension on POSIX")

    items: list[ItemSpec] = []
    for slot in ("weapon", "shield", "helm", "armor", "amulet", "belt", "gloves", "boots", "ring"):
        for i in range(6):
            items.append(
                ItemSpec(
                    name=f"{slot}-{i}",
                    slot=slot,
                    fcr=i * 5,
                    fhr=(5 - i) * 5,
                    fr=i * 4,
                    lr=(5 - i) * 4,
                    cr=(i % 3) * 6,
                    pr=((5 - i) % 3) * 6,
                    req_str=20 + i * 10,
                    life=10 + i * 5,
                )
            )
    c = BuildConstraints(
        mode="leveling",
        offense="caster",
        min_fcr=0,
        min_fhr=0,
        min_fr=0,
        min_lr=0,
        min_cr=0,
        min_pr=0,
        limit=0,
        character=CharacterStats(base_str=200, base_dex=200, base_hell_res=0),
    )

    timer = threading.Timer(0.01, os.kill, args=(os.getpid(), signal.SIGINT))
    timer.start()
    t0 = time.monotonic()
    try:
        with pytest.raises(KeyboardInterrupt):
            optimize_builds(items, [], c)
    finally:
        timer.cancel()
    assert time.monotonic() - t0 < 2.0
