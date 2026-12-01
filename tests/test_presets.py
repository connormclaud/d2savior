"""Unit tests for built-in and user TOML build presets, inheritance, and CLI merging."""

from pathlib import Path

import pytest

from d2savior.core.enums import CharClass
from d2savior.optimizer.common import supported_classes_label
from d2savior.optimizer.presets import (
    ConstraintOverrides,
    allowed_classes_for_expr,
    list_presets,
    resolve_build_expr,
)
from d2savior.optimizer.profiles import CLASS_PROFILES, get_class_profile


def test_builtin_sorc_and_paladin_presets(tmp_path: Path) -> None:
    sorc_all = resolve_build_expr("all", CharClass.SORCERESS, user_dir=tmp_path)
    assert [p.name for p in sorc_all] == ["base", "mf-speed", "mf-pure", "tz", "max-res"]
    assert sorc_all[0].allow_mf is False
    assert (sorc_all[0].min_fcr, sorc_all[0].min_fhr, sorc_all[0].min_pr) == (105, 86, 75)
    assert (sorc_all[1].mode, sorc_all[1].min_pr) == ("mf", 0)
    assert (sorc_all[4].mode, sorc_all[4].min_fcr, sorc_all[4].min_fhr) == ("max-res", 63, 60)

    pal_all = resolve_build_expr("all", CharClass.PALADIN, user_dir=tmp_path)
    assert len(pal_all) == 1
    assert pal_all[0].name == "leveling"
    assert pal_all[0].strategy == "leveling-probe"

    pal_max_res = resolve_build_expr("max-res", CharClass.PALADIN, user_dir=tmp_path)
    assert len(pal_max_res) == 1
    assert (pal_max_res[0].mode, pal_max_res[0].min_fcr, pal_max_res[0].min_fhr) == (
        "max-res",
        0,
        0,
    )

    power = resolve_build_expr("power", CharClass.SORCERESS, user_dir=tmp_path)
    assert len(power) == 1
    assert (power[0].mode, power[0].min_fcr, power[0].min_fhr) == ("power", 105, 86)

    pal_glass = resolve_build_expr("glass", CharClass.PALADIN, user_dir=tmp_path)
    assert len(pal_glass) == 1
    assert (
        pal_glass[0].mode,
        pal_glass[0].strategy,
        pal_glass[0].min_fhr,
        pal_glass[0].min_fr,
        pal_glass[0].min_lr,
        pal_glass[0].min_cr,
        pal_glass[0].min_pr,
    ) == ("leveling", None, 0, 0, 0, 0, 0)

    sorc_glass = resolve_build_expr("glass", CharClass.SORCERESS, user_dir=tmp_path)
    assert len(sorc_glass) == 1
    assert (
        sorc_glass[0].mode,
        sorc_glass[0].min_fcr,
        sorc_glass[0].min_fhr,
        sorc_glass[0].min_fr,
        sorc_glass[0].min_lr,
        sorc_glass[0].min_cr,
        sorc_glass[0].min_pr,
    ) == ("power", 0, 0, 0, 0, 0, 0)
    assert allowed_classes_for_expr("glass", user_dir=tmp_path) == (
        CharClass.SORCERESS,
        CharClass.PALADIN,
    )


def test_user_presets_extends_and_merge_syntax(tmp_path: Path) -> None:
    (tmp_path / "fast.toml").write_text(
        "require_cbf = true\nmin_frw = 55\nmin_ias = 30\n",
        encoding="utf-8",
    )
    (tmp_path / "tz-fast.toml").write_text(
        'extends = ["tz", "fast"]\nmin_pr = 0\n',
        encoding="utf-8",
    )
    (tmp_path / "bundle.toml").write_text(
        'presets = ["tz+fast", "mf-speed"]\n',
        encoding="utf-8",
    )

    # 1. extends inherits tz and overlays fast + local min_pr = 0.
    ext = resolve_build_expr("tz-fast", CharClass.SORCERESS, user_dir=tmp_path)
    assert len(ext) == 1
    p = ext[0]
    assert (p.mode, p.min_fcr, p.min_fhr, p.min_fr, p.min_pr) == ("power", 105, 86, 75, 0)
    assert (p.require_cbf, p.min_frw, p.min_ias) == (True, 55, 30)

    # 2. Ad-hoc CLI merge (+) and multi-select (,).
    multi = resolve_build_expr("leveling+fast,max-res", CharClass.PALADIN, user_dir=tmp_path)
    assert [x.name for x in multi] == ["leveling+fast", "max-res"]
    assert multi[0].strategy == "leveling-probe"
    assert (multi[0].require_cbf, multi[0].min_frw, multi[0].min_ias) == (True, 55, 30)

    # 3. Group preset referencing a merged expression.
    bundled = resolve_build_expr("bundle", CharClass.SORCERESS, user_dir=tmp_path)
    assert [x.name for x in bundled] == ["tz+fast", "mf-speed"]
    assert bundled[0].require_cbf is True
    assert bundled[0].title is not None
    assert "(+fast)" in bundled[0].title

    # 4. User preset can override a built-in preset of the same name.
    (tmp_path / "tz.toml").write_text(
        'class = "sorceress"\nmode = "power"\nmin_fcr = 63\nmin_fhr = 42\n',
        encoding="utf-8",
    )
    overridden = resolve_build_expr("tz", CharClass.SORCERESS, user_dir=tmp_path)
    assert (overridden[0].min_fcr, overridden[0].min_fhr) == (63, 42)
    entries = {e.name: e.source for e in list_presets(user_dir=tmp_path)}
    assert entries["tz"] == "user"
    assert entries["fast"] == "user"
    assert entries["base"] == "built-in"


def test_overrides_and_validation_errors(tmp_path: Path) -> None:
    ov = ConstraintOverrides(
        require_cbf=True,
        min_frw=55,
        min_pr=0,
        min_cb=35,
        min_ll=7,
        min_pdr=15,
        min_mf=100,
        min_dps=25000,
    )
    res = resolve_build_expr("tz", CharClass.SORCERESS, overrides=ov, user_dir=tmp_path)[0]
    assert (res.require_cbf, res.min_frw, res.min_pr) == (True, 55, 0)
    assert (res.min_cb, res.min_ll, res.min_pdr, res.min_mf, res.min_dps) == (
        35,
        7,
        15,
        100,
        25000,
    )
    assert "CBF" in ov.summary_tags()
    assert "FRW>=55" in ov.summary_tags()
    assert "DPS>=25000" in ov.summary_tags()

    # to_overrides preserves resolved preset fields.
    round_ov = res.to_overrides()
    assert (round_ov.mode, round_ov.allow_mf, round_ov.require_cbf, round_ov.min_frw) == (
        "power",
        True,
        True,
        55,
    )

    # Invalid override mode rejected.
    with pytest.raises(ValueError, match="Invalid mode"):
        resolve_build_expr(
            "leveling",
            CharClass.PALADIN,
            overrides=ConstraintOverrides(mode="bogus"),  # ty: ignore[invalid-argument-type]
            user_dir=tmp_path,
        )

    # Class mismatch rejected.
    with pytest.raises(ValueError, match="only supported for Paladin"):
        resolve_build_expr("leveling", CharClass.SORCERESS, user_dir=tmp_path)
    with pytest.raises(ValueError, match="only supported for Sorceress"):
        resolve_build_expr("tz", CharClass.PALADIN, user_dir=tmp_path)

    # Unknown preset rejected.
    with pytest.raises(ValueError, match="Unknown build preset"):
        resolve_build_expr("nonexistent", CharClass.SORCERESS, user_dir=tmp_path)

    # Unknown TOML key rejected.
    (tmp_path / "typo.toml").write_text("min_fwr = 55\n", encoding="utf-8")
    with pytest.raises(ValueError, match="Unknown key"):
        resolve_build_expr("typo", CharClass.SORCERESS, user_dir=tmp_path)

    # Circular extends rejected.
    (tmp_path / "a.toml").write_text('extends = ["b"]\n', encoding="utf-8")
    (tmp_path / "b.toml").write_text('extends = ["a"]\n', encoding="utf-8")
    with pytest.raises(ValueError, match="Circular preset inheritance"):
        resolve_build_expr("a", CharClass.SORCERESS, user_dir=tmp_path)


def test_multiclass_preset_and_profile_lookup(tmp_path: Path) -> None:
    # Multi-class list syntax in TOML presets (prep for shared leveling presets).
    (tmp_path / "shared.toml").write_text(
        'class = ["paladin", "sorceress"]\nmode = "max-res"\n',
        encoding="utf-8",
    )
    assert allowed_classes_for_expr("tz", user_dir=tmp_path) == (CharClass.SORCERESS,)
    assert allowed_classes_for_expr("leveling", user_dir=tmp_path) == (CharClass.PALADIN,)
    assert allowed_classes_for_expr("shared", user_dir=tmp_path) == (
        CharClass.SORCERESS,
        CharClass.PALADIN,
    )
    assert allowed_classes_for_expr("nonexistent", user_dir=tmp_path) == (
        CharClass.SORCERESS,
        CharClass.PALADIN,
    )

    entries = {e.name: e for e in list_presets(user_dir=tmp_path)}
    assert entries["shared"].char_class == "paladin, sorceress"
    assert resolve_build_expr("shared", CharClass.PALADIN, user_dir=tmp_path)[0].mode == "max-res"

    # Invalid empty or unknown class list rejected.
    (tmp_path / "bad_cls.toml").write_text("class = []\n", encoding="utf-8")
    with pytest.raises(ValueError, match="Invalid class"):
        resolve_build_expr("bad_cls", CharClass.SORCERESS, user_dir=tmp_path)

    # Class profile registry and label formatting.
    assert set(CLASS_PROFILES) == {CharClass.SORCERESS, CharClass.PALADIN}
    assert get_class_profile(CharClass.SORCERESS).char_class == CharClass.SORCERESS
    assert get_class_profile(int(CharClass.PALADIN)).char_class == CharClass.PALADIN
    with pytest.raises(ValueError, match="Unsupported optimizer class 'Amazon'"):
        get_class_profile(CharClass.AMAZON)
    assert (
        supported_classes_label((CharClass.SORCERESS, CharClass.PALADIN, CharClass.AMAZON))
        == "Sorceress, Paladin, or Amazon"
    )


def test_min_block_preset_override_and_cli_flags(tmp_path: Path) -> None:
    from d2savior.cli_optimize import _build_optimize_parser

    ov = ConstraintOverrides(min_block=75)
    assert ov.summary_tags() == ["Block>=75"]
    assert ov.as_kwargs() == {"min_block": 75}

    resolved = resolve_build_expr("leveling", CharClass.PALADIN, overrides=ov, user_dir=tmp_path)[0]
    assert resolved.min_block == 75
    assert resolved.constraint_kwargs()["min_block"] == 75
    assert resolved.to_overrides().min_block == 75

    (tmp_path / "maxblock.toml").write_text(
        'class = "paladin"\nmode = "leveling"\nmin_block = 75\n', encoding="utf-8"
    )
    from_toml = resolve_build_expr("maxblock", CharClass.PALADIN, user_dir=tmp_path)[0]
    assert from_toml.min_block == 75

    parser = _build_optimize_parser()
    args = parser.parse_args(["--min-block", "60"])
    assert args.min_block == 60
    assert args.max_block is False

    args_max = parser.parse_args(["--max-block"])
    assert args_max.max_block is True


def test_uber_and_uber_mephisto_presets(tmp_path: Path) -> None:
    from d2savior.core.d2s_struct import CharSkills, D2SStruct, PlayerStats
    from d2savior.optimizer.paladin import build_paladin_preset_constraints

    uber, meph = resolve_build_expr("uber,uber-mephisto", CharClass.PALADIN, user_dir=tmp_path)
    assert uber.mode == "leveling"
    assert uber.difficulty == "hell"
    assert uber.target_type == "boss"
    assert uber.enemy_conviction == 0
    assert uber.require_cbf is True
    assert uber.min_block == 75
    assert uber.min_cb == 50
    assert uber.min_fhr == 48
    assert (uber.min_fr, uber.min_lr, uber.min_cr, uber.min_pr, uber.ignore_pr) == (
        75,
        75,
        75,
        -100,
        True,
    )

    assert meph.mode == "leveling"
    assert meph.difficulty == "hell"
    assert meph.target_type == "boss"
    assert meph.enemy_conviction == 20
    assert meph.require_cbf is True
    assert meph.min_block == 75
    assert meph.min_cb == 50
    assert meph.min_fhr == 27
    assert (meph.min_fr, meph.min_lr, meph.min_cr, meph.min_pr, meph.ignore_pr) == (
        75,
        75,
        75,
        -100,
        True,
    )

    with pytest.raises(ValueError, match="only supported for Paladin"):
        resolve_build_expr("uber", CharClass.SORCERESS, user_dir=tmp_path)

    (tmp_path / "bad_conv.toml").write_text(
        'mode = "leveling"\nenemy_conviction = -5\n', encoding="utf-8"
    )
    with pytest.raises(ValueError, match="must be non-negative"):
        resolve_build_expr("bad_conv", CharClass.PALADIN, user_dir=tmp_path)

    from d2savior.optimizer.native import HAS_NATIVE

    if not HAS_NATIVE:
        return

    # Even on a Normal-difficulty Paladin save, uber/uber-mephisto evaluate against Hell (-100)
    # and Hell + Conviction (-225) resist penalties.
    pal = D2SStruct()
    pal.version = 99
    pal.char_flags = 0x20  # Expansion (Hell -100 res penalty)
    pal.char_class = int(CharClass.PALADIN)
    pal.char_level = 90
    pal.player_stats = PlayerStats()
    pal.player_stats.stat_values[0] = 100
    pal.player_stats.stat_values[1] = 15
    pal.player_stats.stat_values[2] = 100
    pal.player_stats.stat_values[3] = 200
    pal.player_stats.stat_values[12] = 90
    pal.skills = CharSkills()
    pal.skills.skill_levels = [0] * 30
    _, c_uber, _, diff_uber = build_paladin_preset_constraints(
        pal, uber, target_type="boss", bo_base_bonus=0
    )
    assert diff_uber == "Hell"
    assert c_uber.character.base_hell_res == -100
    assert c_uber.character.enemy_ele_res_penalty == 0
    assert c_uber.character.enemy_def_pct == 0
    assert c_uber.target.target_type == "boss"

    _, c_meph, _, diff_meph = build_paladin_preset_constraints(
        pal, meph, target_type="boss", bo_base_bonus=0
    )
    assert diff_meph == "Hell (Conviction Lv20)"
    assert c_meph.character.base_hell_res == -100
    assert c_meph.character.enemy_ele_res_penalty == -125
    assert c_meph.character.enemy_def_pct == -90
    assert c_meph.target.target_type == "boss"
