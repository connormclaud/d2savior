"""Precomputed D2R skill DPS lookup tables parsed from skills.txt."""

import re
from dataclasses import dataclass
from functools import lru_cache
from importlib.resources import files

from d2savior.core.constants import CLASS_SKILL_BASES
from d2savior.core.d2s_struct import D2SStruct
from d2savior.core.enums import CharClass, SkillId
from d2savior.core.loader import TsvReader
from d2savior.optimizer.common import active_skill_bindings

DEFAULT_MAX_SKILL_BONUS = 40

_SORC_SKILL_BASE = CLASS_SKILL_BASES[int(CharClass.SORCERESS)]
_PAL_SKILL_BASE = CLASS_SKILL_BASES[int(CharClass.PALADIN)]

_ELEMENTAL_AURA_SPECS: frozendict[str, int] = frozendict(
    {
        "holy-fire": SkillId.HOLY_FIRE,
        "holy-freeze": SkillId.HOLY_FREEZE,
        "holy-shock": SkillId.HOLY_SHOCK,
    }
)

_SYNERGY_RE = re.compile(r"skill\('([^']+)'\.blvl\)\s*\*\s*par(\d+)")
_SYNERGY_GROUP_RE = re.compile(r"\((.+)\)\s*\*\s*par(\d+)")
_SKILL_BLVL_RE = re.compile(r"skill\('([^']+)'\.blvl\)")
_SORC_FILLER_NAMES: frozendict[int, str] = frozendict(
    {SkillId.ICE_BLAST: "Ice Blast", SkillId.GLACIAL_SPIKE: "Glacial Spike"}
)


def _parse_synergies(syn_expr: str, params: dict[int, int]) -> tuple[tuple[str, int], ...]:
    if not syn_expr:
        return ()
    direct = tuple(
        (m.group(1), params.get(int(m.group(2)), 0)) for m in _SYNERGY_RE.finditer(syn_expr)
    )
    if direct:
        return direct
    out: list[tuple[str, int]] = []
    for grp in _SYNERGY_GROUP_RE.finditer(syn_expr):
        pct = params.get(int(grp.group(2)), 0)
        for sname in _SKILL_BLVL_RE.findall(grp.group(1)):
            out.append((sname, pct))
    return tuple(out)


@dataclass(frozen=True, slots=True)
class _SkillFormula:
    skill_id: int
    name: str
    hit_shift: int
    perdelay: int
    emin: int
    emin_lev: tuple[int, int, int, int, int]
    emax: int
    emax_lev: tuple[int, int, int, int, int]
    params: dict[int, int]
    passivecalc1: str
    passivecalc2: str
    synergies: tuple[tuple[str, int], ...]  # (skill_name, pct_per_blvl)
    tohit: int = 0
    lev_tohit: int = 0


@dataclass(frozen=True, slots=True)
class ConvictionAuraEffect:
    """D2R Conviction aura penalties at a given skill level (from skills.txt).

    Conviction reduces Fire, Lightning, and Cold resistances (never Poison) and
    applies a negative `skill_armor_percent` defense modifier.
    """

    slvl: int
    ele_res_reduction: int
    def_reduction_pct: int


def compute_conviction_effect(slvl: int) -> ConvictionAuraEffect:
    """Compute Conviction's elemental resist and defense reductions at `slvl` from skills.txt."""
    if slvl <= 0:
        return ConvictionAuraEffect(slvl=0, ele_res_reduction=0, def_reduction_pct=0)
    formulas, _ = _load_skill_formulas()
    cf = formulas.get(SkillId.CONVICTION)
    par3 = cf.params.get(3, 30) if cf is not None else 30
    par4 = cf.params.get(4, 5) if cf is not None else 5
    par5 = cf.params.get(5, 40) if cf is not None else 40
    par6 = cf.params.get(6, 100) if cf is not None else 100
    ele_res_reduction = min(par3 + (slvl - 1) * par4, 150)
    def_reduction_pct = _diminishing_returns(par5, par6, slvl)
    return ConvictionAuraEffect(
        slvl=slvl,
        ele_res_reduction=ele_res_reduction,
        def_reduction_pct=def_reduction_pct,
    )


@dataclass(frozen=True, slots=True)
class PaladinDpsTables:
    """1D skill tables indexed by bonus skill level (0..=max_bonus)."""

    aura_hit_dmg: tuple[float, ...]
    aura_pulse_dps: tuple[float, ...]
    action_ed: tuple[int, ...]
    action_hits: tuple[int, ...]
    has_aura: bool
    aura_is_fire: bool = False
    action_ar_pct: tuple[int, ...] = (0,)
    aura_ar_pct: tuple[int, ...] = (0,)
    aura_target_def_pct: tuple[int, ...] = (0,)
    aura_ed: tuple[int, ...] = (0,)
    aura_ias: tuple[int, ...] = (0,)


def _skill_tohit_pct(sf: _SkillFormula, slvl: int) -> int:
    return 0 if slvl <= 0 else sf.tohit + (slvl - 1) * sf.lev_tohit


def _diminishing_returns(low: int, high: int, slvl: int) -> int:
    return 0 if slvl <= 0 else low + ((high - low) * ((110 * slvl) // (slvl + 6))) // 100


def _piecewise_linear(base: int, levs: tuple[int, int, int, int, int], slvl: int) -> int:
    """Evaluate D2's 5-tier piecewise-linear skill progression at `slvl >= 1`."""
    if slvl <= 0:
        return 0
    total = base
    rem = slvl - 1
    for tier_len, inc in zip((7, 8, 6, 6), levs[:4], strict=True):
        step = min(rem, tier_len)
        total += step * inc
        rem -= step
        if rem <= 0:
            return total
    return total + rem * levs[4]


@lru_cache(maxsize=1)
def _load_skill_formulas() -> tuple[dict[int, _SkillFormula], dict[str, int]]:
    """Parse skills.txt once and return (id -> _SkillFormula, name -> id)."""
    skills_path = files("d2savior.data") / "d2r" / "skills.txt"
    formulas: dict[int, _SkillFormula] = {}
    name_to_id: dict[str, int] = {}
    wanted = {
        SkillId.EXPLODING_ARROW,
        SkillId.ICE_BLAST,
        SkillId.GLACIAL_SPIKE,
        SkillId.BLIZZARD,
        SkillId.FROZEN_ORB,
        SkillId.SACRIFICE,
        SkillId.SMITE,
        SkillId.HOLY_BOLT,
        SkillId.HOLY_FIRE,
        SkillId.ZEAL,
        SkillId.CHARGE,
        SkillId.BLESSED_AIM,
        SkillId.VENGEANCE,
        SkillId.BLESSED_HAMMER,
        SkillId.CONCENTRATION,
        SkillId.HOLY_FREEZE,
        SkillId.HOLY_SHOCK,
        SkillId.FIST_OF_THE_HEAVENS,
        SkillId.FANATICISM,
        SkillId.CONVICTION,
        SkillId.VENOM,
    }

    for row in TsvReader(skills_path):
        sid = row.get_int("*Id", -1)
        if sid < 0:
            continue
        name = row.get("skill")
        if name:
            name_to_id[name] = sid
        if sid not in wanted:
            continue

        params = {i: row.get_int(f"Param{i}") for i in range(1, 9)}
        syn_expr = row.get("EDmgSymPerCalc") or row.get("calc2")
        synergies = _parse_synergies(syn_expr, params)
        formulas[sid] = _SkillFormula(
            skill_id=sid,
            name=name,
            hit_shift=row.get_int("HitShift", 8),
            perdelay=row.get_int("perdelay", 50),
            emin=row.get_int("EMin"),
            emin_lev=(
                row.get_int("EMinLev1"),
                row.get_int("EMinLev2"),
                row.get_int("EMinLev3"),
                row.get_int("EMinLev4"),
                row.get_int("EMinLev5"),
            ),
            emax=row.get_int("EMax"),
            emax_lev=(
                row.get_int("EMaxLev1"),
                row.get_int("EMaxLev2"),
                row.get_int("EMaxLev3"),
                row.get_int("EMaxLev4"),
                row.get_int("EMaxLev5"),
            ),
            params=params,
            passivecalc1=row.get("passivecalc1"),
            passivecalc2=row.get("passivecalc2"),
            synergies=synergies,
            tohit=row.get_int("ToHit"),
            lev_tohit=row.get_int("LevToHit"),
        )
    return formulas, name_to_id


def exploding_arrow_fire_2x(slvl: int) -> int:
    """Return 2x average base fire damage of Exploding Arrow at `slvl` (from skills.txt)."""
    if slvl <= 0:
        return 0
    formulas, _ = _load_skill_formulas()
    ef = formulas.get(SkillId.EXPLODING_ARROW)
    if ef is None:
        return 0
    scale = 2.0 ** (ef.hit_shift - 8)
    f_min = _piecewise_linear(ef.emin, ef.emin_lev, slvl) * scale
    f_max = _piecewise_linear(ef.emax, ef.emax_lev, slvl) * scale
    return round(f_min + f_max)


def venom_dps_2x(slvl: int) -> int:
    """Return 2x average poison DPS of Venom at `slvl` (from skills.txt)."""
    if slvl <= 0:
        return 0
    formulas, _ = _load_skill_formulas()
    vf = formulas.get(SkillId.VENOM)
    if vf is None:
        return 0
    scale = 2.0 ** (vf.hit_shift - 8)
    min_dps = _piecewise_linear(vf.emin, vf.emin_lev, slvl) * scale * 25.0
    max_dps = _piecewise_linear(vf.emax, vf.emax_lev, slvl) * scale * 25.0
    return round(min_dps + max_dps)


def frozen_orb_avg_dmg_2x(slvl: int) -> int:
    """Return 2x estimated average cold damage of a Frozen Orb cast at `slvl` (~6 bolt hits)."""
    if slvl <= 0:
        return 0
    formulas, _ = _load_skill_formulas()
    ff = formulas.get(SkillId.FROZEN_ORB)
    if ff is None:
        return 0
    scale = 2.0 ** (ff.hit_shift - 8)
    min_b = _piecewise_linear(ff.emin, ff.emin_lev, slvl) * scale
    max_b = _piecewise_linear(ff.emax, ff.emax_lev, slvl) * scale
    return round((min_b + max_b) * 6.0)


def _pal_hard_pts(skill_levels: tuple[int, ...] | list[int], skill_id: int) -> int:
    offset = skill_id - _PAL_SKILL_BASE
    return skill_levels[offset] if 0 <= offset < len(skill_levels) else 0


def resolve_paladin_aura_id(
    char_data: D2SStruct,
    spec: str,
    *,
    right_skill: int | None = None,
) -> int | None:
    """Return the active elemental or support aura skill ID modeled for a Paladin `spec`."""
    skill_levels = char_data.skills.skill_levels if char_data.skills else ()
    aura_id = _ELEMENTAL_AURA_SPECS.get(spec)
    if aura_id is not None:
        return aura_id if _pal_hard_pts(skill_levels, aura_id) > 0 else None
    if right_skill == -1:
        return None
    if spec == "hammer":
        if right_skill in (None, SkillId.CONCENTRATION) and (
            _pal_hard_pts(skill_levels, SkillId.CONCENTRATION) > 0
        ):
            return SkillId.CONCENTRATION
        return None
    eff_right = right_skill if right_skill is not None else active_skill_bindings(char_data)[1]
    if eff_right in (SkillId.FANATICISM, SkillId.BLESSED_AIM, SkillId.CONVICTION) and (
        _pal_hard_pts(skill_levels, eff_right) > 0
    ):
        return eff_right
    if spec in ("smite", "zeal", "sacrifice", "charge", "leveling") and (
        _pal_hard_pts(skill_levels, SkillId.FANATICISM) > 0
    ):
        return SkillId.FANATICISM
    if spec == "vengeance" and _pal_hard_pts(skill_levels, SkillId.CONVICTION) > 0:
        return SkillId.CONVICTION
    return None


def build_paladin_dps_tables(
    char_data: D2SStruct,
    spec: str,
    offense: str,
    *,
    right_skill: int | None = None,
    max_bonus: int = DEFAULT_MAX_SKILL_BONUS,
) -> PaladinDpsTables:
    """Build 1D aura/action DPS lookup tables from skills.txt for a Paladin."""
    formulas, name_to_id = _load_skill_formulas()
    skill_levels = char_data.skills.skill_levels if char_data.skills else ()

    if offense == "smite":
        support_aura_id = (
            None
            if right_skill == -1
            else resolve_paladin_aura_id(char_data, spec, right_skill=right_skill)
        )
        if support_aura_id == SkillId.FANATICISM and SkillId.FANATICISM in formulas:
            ff = formulas[SkillId.FANATICISM]
            base_f = _pal_hard_pts(skill_levels, SkillId.FANATICISM)
            par3, par4 = ff.params.get(3, 10), ff.params.get(4, 40)
            par5, par6 = ff.params.get(5, 50), ff.params.get(6, 17)
            aura_ed_t = tuple(par5 + (base_f + b - 1) * par6 for b in range(max_bonus + 1))
            aura_ias_t = tuple(
                _diminishing_returns(par3, par4, base_f + b) for b in range(max_bonus + 1)
            )
        else:
            aura_ed_t = (0,)
            aura_ias_t = (0,)
        base_smite = _pal_hard_pts(skill_levels, SkillId.SMITE)
        if base_smite > 0 and SkillId.SMITE in formulas:
            smf = formulas[SkillId.SMITE]
            par3, par4 = smf.params.get(3, 15), smf.params.get(4, 15)
            action_ed_t = tuple(par3 + (base_smite + b - 1) * par4 for b in range(max_bonus + 1))
        else:
            action_ed_t = (0,)
        return PaladinDpsTables(
            aura_hit_dmg=(0.0,),
            aura_pulse_dps=(0.0,),
            action_ed=action_ed_t,
            action_hits=(1,),
            has_aura=False,
            aura_is_fire=False,
            action_ar_pct=(0,),
            aura_ar_pct=(0,),
            aura_target_def_pct=(0,),
            aura_ed=aura_ed_t,
            aura_ias=aura_ias_t,
        )

    # --- Aura tables (Holy Fire / Holy Freeze / Holy Shock) ---
    aura_id = _ELEMENTAL_AURA_SPECS.get(spec)
    base_aura = _pal_hard_pts(skill_levels, aura_id) if aura_id is not None else 0
    if aura_id is not None and base_aura > 0 and aura_id in formulas:
        af = formulas[aura_id]
        scale = 2.0 ** (af.hit_shift - 8)
        syn_pct = sum(
            _pal_hard_pts(skill_levels, name_to_id[sname]) * pct
            for sname, pct in af.synergies
            if sname in name_to_id
        )
        syn_mult = 1.0 + syn_pct / 100.0
        on_hit_mult = af.params.get(5, 1)
        pulse_melee_mult = 1.0 + af.params.get(6, 0) / 100.0
        flat_min_one = af.passivecalc1 == "1"
        ticks_per_sec = 25.0 / af.perdelay if af.perdelay > 0 else 0.0

        aura_hit: list[float] = []
        aura_pulse: list[float] = []
        for b in range(max_bonus + 1):
            slvl = base_aura + b
            p_min = _piecewise_linear(af.emin, af.emin_lev, slvl) * scale * syn_mult
            p_max = _piecewise_linear(af.emax, af.emax_lev, slvl) * scale * syn_mult
            aura_pulse.append(((p_min + p_max) / 2.0) * ticks_per_sec * pulse_melee_mult)
            h_min = 1.0 if flat_min_one else p_min * on_hit_mult
            h_max = p_max * on_hit_mult
            aura_hit.append((h_min + h_max) / 2.0)
        aura_hit_t = tuple(aura_hit)
        aura_pulse_t = tuple(aura_pulse)
        has_aura = True
    else:
        aura_hit_t = (0.0,)
        aura_pulse_t = (0.0,)
        has_aura = False

    # --- Passive Blessed Aim & non-elemental support aura AR / -Target Defense ---
    ba_pts = _pal_hard_pts(skill_levels, SkillId.BLESSED_AIM)
    ba_par8 = (
        formulas[SkillId.BLESSED_AIM].params.get(8, 5) if SkillId.BLESSED_AIM in formulas else 5
    )
    passive_ar_pct = ba_pts * ba_par8

    support_aura_id = (
        None
        if (right_skill == -1 or has_aura or spec in _ELEMENTAL_AURA_SPECS)
        else resolve_paladin_aura_id(char_data, spec, right_skill=right_skill)
    )

    if support_aura_id == SkillId.FANATICISM and SkillId.FANATICISM in formulas:
        ff = formulas[SkillId.FANATICISM]
        base_f = _pal_hard_pts(skill_levels, SkillId.FANATICISM)
        aura_ar_pct_t = tuple(
            passive_ar_pct + _skill_tohit_pct(ff, base_f + b) for b in range(max_bonus + 1)
        )
        aura_tdef_t: tuple[int, ...] = (0,)
    elif support_aura_id == SkillId.BLESSED_AIM and SkillId.BLESSED_AIM in formulas:
        bf = formulas[SkillId.BLESSED_AIM]
        base_ba = _pal_hard_pts(skill_levels, SkillId.BLESSED_AIM)
        par3, par4 = bf.params.get(3, 75), bf.params.get(4, 15)
        # In D2R, Blessed Aim's passive (`penetrate`) stacks with its active `blessedaim` state.
        aura_ar_pct_t = tuple(
            passive_ar_pct + par3 + (base_ba + b - 1) * par4 for b in range(max_bonus + 1)
        )
        aura_tdef_t = (0,)
    elif support_aura_id == SkillId.CONVICTION and SkillId.CONVICTION in formulas:
        base_c = _pal_hard_pts(skill_levels, SkillId.CONVICTION)
        aura_ar_pct_t = (passive_ar_pct,)
        aura_tdef_t = tuple(
            compute_conviction_effect(base_c + b).def_reduction_pct for b in range(max_bonus + 1)
        )
    else:
        aura_ar_pct_t = (passive_ar_pct,)
        aura_tdef_t = (0,)

    # --- Action tables (Zeal vs Sacrifice/Charge/Vengeance vs normal Attack) ---
    base_zeal = _pal_hard_pts(skill_levels, SkillId.ZEAL)
    melee_action_ids = {
        "sacrifice": SkillId.SACRIFICE,
        "charge": SkillId.CHARGE,
        "vengeance": SkillId.VENGEANCE,
    }
    if offense == "zeal" and base_zeal > 0 and SkillId.ZEAL in formulas:
        zf = formulas[SkillId.ZEAL]
        par4 = zf.params.get(4, 6)
        par5 = zf.params.get(5, 2)
        par6 = zf.params.get(6, 5)
        sac_pct = next((pct for _, pct in zf.synergies), zf.params.get(8, 12))
        sac_ed = _pal_hard_pts(skill_levels, SkillId.SACRIFICE) * sac_pct

        action_ed_list: list[int] = []
        action_hits_list: list[int] = []
        action_ar_list: list[int] = []
        for b in range(max_bonus + 1):
            slvl = base_zeal + b
            action_hits_list.append(min(par5 + slvl - 1, par6))
            lvl_ed = 0 if slvl < 5 else (slvl - 4) * par4
            action_ed_list.append(lvl_ed + sac_ed)
            action_ar_list.append(_skill_tohit_pct(zf, slvl))
        action_ed_t = tuple(action_ed_list)
        action_hits_t = tuple(action_hits_list)
        action_ar_t: tuple[int, ...] = tuple(action_ar_list)
    else:
        action_ed_t = (0,)
        action_hits_t = (1,)
        act_id = melee_action_ids.get(spec) if offense == "melee" else None
        base_act = _pal_hard_pts(skill_levels, act_id) if act_id is not None else 0
        if act_id is not None and base_act > 0 and act_id in formulas:
            sf = formulas[act_id]
            action_ar_t = tuple(_skill_tohit_pct(sf, base_act + b) for b in range(max_bonus + 1))
        else:
            action_ar_t = (0,)

    return PaladinDpsTables(
        aura_hit_dmg=aura_hit_t,
        aura_pulse_dps=aura_pulse_t,
        action_ed=action_ed_t,
        action_hits=action_hits_t,
        has_aura=has_aura,
        aura_is_fire=has_aura and aura_id == SkillId.HOLY_FIRE,
        action_ar_pct=action_ar_t,
        aura_ar_pct=aura_ar_pct_t,
        aura_target_def_pct=aura_tdef_t,
    )


@dataclass(frozen=True, slots=True)
class SorcDpsTables:
    """1D Blizzard + filler (Ice Blast / Glacial Spike) damage tables from skills.txt."""

    blizz_dmg: tuple[float, ...]
    filler_dmg: tuple[float, ...]
    filler_is_aoe: bool
    filler_skill_id: int | None
    filler_skill_name: str | None


def _norm_skill_key(name: str) -> str:
    return re.sub(r"[\s_-]+", "", name.strip().lower())


def resolve_skill_override(name: str) -> int:
    """Resolve a CLI skill override name (e.g. 'ice-blast', 'zeal', 'attack', 'none') to a skill ID."""
    key = _norm_skill_key(name)
    if key == "none":
        return -1
    if key in ("attack", "normalattack"):
        return 0
    _, name_to_id = _load_skill_formulas()
    for sname, sid in name_to_id.items():
        if _norm_skill_key(sname) == key:
            return sid
    raise ValueError(f"Unknown skill '{name}'")


def _sorc_hard_pts(skill_levels: tuple[int, ...] | list[int], skill_id: int) -> int:
    offset = skill_id - _SORC_SKILL_BASE
    return skill_levels[offset] if 0 <= offset < len(skill_levels) else 0


def resolve_sorc_filler_skill(
    char_data: D2SStruct,
    *,
    left_skill: int | None = None,
    right_skill: int | None = None,
    targets: int = 1,
) -> int | None:
    """Resolve active Blizzard Sorceress filler skill (Ice Blast or Glacial Spike)."""
    if left_skill == -1:
        return None
    skill_levels = char_data.skills.skill_levels if char_data.skills else ()
    ib_pts = _sorc_hard_pts(skill_levels, SkillId.ICE_BLAST)
    gs_pts = _sorc_hard_pts(skill_levels, SkillId.GLACIAL_SPIKE)

    active_left, active_right = active_skill_bindings(char_data)
    eff_left = left_skill if left_skill is not None else active_left
    eff_right = right_skill if right_skill is not None else active_right
    for sid, explicit in ((eff_left, left_skill is not None), (eff_right, right_skill is not None)):
        if sid in _SORC_FILLER_NAMES and (explicit or _sorc_hard_pts(skill_levels, sid) > 0):
            return sid

    if ib_pts <= 0 and gs_pts <= 0:
        return None
    if gs_pts > ib_pts:
        return SkillId.GLACIAL_SPIKE
    if ib_pts > gs_pts:
        return SkillId.ICE_BLAST
    return SkillId.GLACIAL_SPIKE if targets > 1 else SkillId.ICE_BLAST


def resolve_sorc_cold_armor(char_data: D2SStruct) -> tuple[int, int, int | None]:
    """Return `(kind, base_lvl, skill_id)` for the active or strongest Sorceress Cold Armor.

    Kinds: `0 = none`, `1 = Frozen Armor`, `2 = Shiver Armor`, `3 = Chilling Armor`.
    Prefers an active bound Cold Armor if allocated; when no Cold Armor has hard points, preserves
    a bound Cold Armor or defaults to Chilling Armor (`base_lvl=0`) so Snowclash/staffmods apply.
    """
    armors = (
        (1, SkillId.FROZEN_ARMOR, 30, 5),
        (2, SkillId.SHIVER_ARMOR, 45, 6),
        (3, SkillId.CHILLING_ARMOR, 60, 9),
    )
    armor_by_id = {sid: kind for kind, sid, _, _ in armors}
    skill_levels = char_data.skills.skill_levels if char_data.skills else ()
    active_left, active_right = active_skill_bindings(char_data)
    bound_cold: list[tuple[int, int]] = []
    for sid in (active_right, active_left):
        if (kind := armor_by_id.get(sid)) is not None:
            lvl = _sorc_hard_pts(skill_levels, sid)
            if lvl > 0:
                return kind, lvl, sid
            bound_cold.append((kind, sid))

    best: tuple[int, int, int, int] | None = None
    for kind, sid, base_ed, per_lvl in armors:
        lvl = _sorc_hard_pts(skill_levels, sid)
        if lvl > 0:
            ed = base_ed + (lvl - 1) * per_lvl
            cand = (ed, kind, lvl, sid)
            if best is None or cand > best:
                best = cand
    if best is not None:
        return best[1], best[2], best[3]
    if bound_cold:
        return bound_cold[0][0], 0, bound_cold[0][1]
    return 3, 0, SkillId.CHILLING_ARMOR


def _eval_skill_dmg_table(
    sf: _SkillFormula,
    base_lvl: int,
    syn_mult: float,
    max_bonus: int,
) -> tuple[float, ...]:
    scale = 2.0 ** (sf.hit_shift - 8)
    out: list[float] = []
    for b in range(max_bonus + 1):
        slvl = base_lvl + b
        d_min = _piecewise_linear(sf.emin, sf.emin_lev, slvl) * scale * syn_mult
        d_max = _piecewise_linear(sf.emax, sf.emax_lev, slvl) * scale * syn_mult
        out.append((d_min + d_max) / 2.0)
    return tuple(out)


@dataclass(frozen=True, slots=True)
class PaladinCasterDpsTables:
    """1D Paladin caster skill tables indexed by bonus skill level (0..=max_bonus)."""

    spell_dmg: tuple[float, ...]
    spell_aura_mult: tuple[float, ...]
    spell_is_aoe: bool = False
    spell_cooldown_frames: int = 0


_PALADIN_CASTER_SPEC_CONFIG: frozendict[str, tuple[int, bool, int]] = frozendict(
    {
        # spec -> (skill_id, is_aoe, cooldown_frames)
        "hammer": (SkillId.BLESSED_HAMMER, True, 0),
        "holy-bolt": (SkillId.HOLY_BOLT, False, 0),
        "foh": (SkillId.FIST_OF_THE_HEAVENS, False, 10),
    }
)


def build_paladin_caster_dps_tables(
    char_data: D2SStruct,
    spec: str,
    *,
    right_skill: int | None = None,
    max_bonus: int = DEFAULT_MAX_SKILL_BONUS,
) -> PaladinCasterDpsTables:
    """Build 1D Paladin caster spell damage and aura multiplier tables from skills.txt."""
    cfg = _PALADIN_CASTER_SPEC_CONFIG.get(spec)
    if cfg is None:
        return PaladinCasterDpsTables((), ())
    skill_id, is_aoe, cooldown_frames = cfg
    formulas, name_to_id = _load_skill_formulas()
    sf = formulas.get(skill_id)
    if sf is None:
        return PaladinCasterDpsTables((), ())
    skill_levels = char_data.skills.skill_levels if char_data.skills else ()
    base_lvl = _pal_hard_pts(skill_levels, skill_id)
    if base_lvl <= 0:
        return PaladinCasterDpsTables((), ())

    syn_pct = sum(
        _pal_hard_pts(skill_levels, name_to_id[sname]) * pct
        for sname, pct in sf.synergies
        if sname in name_to_id
    )
    spell_dmg = _eval_skill_dmg_table(sf, base_lvl, 1.0 + syn_pct / 100.0, max_bonus)

    spell_aura_mult: tuple[float, ...] = ()
    if spec == "hammer" and right_skill in (None, SkillId.CONCENTRATION):
        conc_base = _pal_hard_pts(skill_levels, SkillId.CONCENTRATION)
        conc_sf = formulas.get(SkillId.CONCENTRATION)
        if conc_base > 0 and conc_sf is not None:
            conc_share_eighths = sf.params.get(1, 4)
            ed_base = conc_sf.params.get(3, 60)
            ed_per_lvl = conc_sf.params.get(4, 15)
            mults: list[float] = []
            for b in range(max_bonus + 1):
                slvl = conc_base + b
                conc_ed = ed_base + (slvl - 1) * ed_per_lvl
                hammer_ed = (conc_ed * conc_share_eighths) // 8
                mults.append(1.0 + hammer_ed / 100.0)
            spell_aura_mult = tuple(mults)

    return PaladinCasterDpsTables(
        spell_dmg=spell_dmg,
        spell_aura_mult=spell_aura_mult,
        spell_is_aoe=is_aoe,
        spell_cooldown_frames=cooldown_frames,
    )


def build_sorc_dps_tables(
    char_data: D2SStruct,
    *,
    left_skill: int | None = None,
    right_skill: int | None = None,
    targets: int = 1,
    max_bonus: int = DEFAULT_MAX_SKILL_BONUS,
) -> SorcDpsTables:
    """Build 1D Blizzard + filler (Ice Blast / Glacial Spike) damage tables from skills.txt."""
    formulas, name_to_id = _load_skill_formulas()
    skill_levels = char_data.skills.skill_levels if char_data.skills else ()

    base_blizz = _sorc_hard_pts(skill_levels, SkillId.BLIZZARD)
    if base_blizz <= 0 or SkillId.BLIZZARD not in formulas:
        return SorcDpsTables((), (), False, None, None)

    bf = formulas[SkillId.BLIZZARD]
    blizz_syn = sum(
        _sorc_hard_pts(skill_levels, name_to_id[sname]) * pct
        for sname, pct in bf.synergies
        if sname in name_to_id
    )
    blizz_tbl = _eval_skill_dmg_table(bf, base_blizz, 1.0 + blizz_syn / 100.0, max_bonus)

    filler_id = resolve_sorc_filler_skill(
        char_data, left_skill=left_skill, right_skill=right_skill, targets=targets
    )
    if filler_id is not None and filler_id in formulas:
        base_filler = max(1, _sorc_hard_pts(skill_levels, filler_id))
        ff = formulas[filler_id]
        filler_syn = sum(
            _sorc_hard_pts(skill_levels, name_to_id[sname]) * pct
            for sname, pct in ff.synergies
            if sname in name_to_id
        )
        filler_tbl = _eval_skill_dmg_table(ff, base_filler, 1.0 + filler_syn / 100.0, max_bonus)
        return SorcDpsTables(
            blizz_dmg=blizz_tbl,
            filler_dmg=filler_tbl,
            filler_is_aoe=(filler_id == SkillId.GLACIAL_SPIKE),
            filler_skill_id=filler_id,
            filler_skill_name=_SORC_FILLER_NAMES.get(filler_id),
        )

    return SorcDpsTables(blizz_tbl, (), False, None, None)
