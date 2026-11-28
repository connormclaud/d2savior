"""Property accumulation and class-specific stat mapping for optimizer extraction."""

from collections.abc import Callable, Sequence
from dataclasses import dataclass

from d2savior.core.enums import CharClass, SkillId, StatId
from d2savior.core.property import adjust_property_values
from d2savior.core.resolver import GameDataResolver
from d2savior.optimizer.native import CharmSpec, ItemSpec
from d2savior.optimizer.paladin import PALADIN_SPEC_INFO
from d2savior.optimizer.skill_tables import frozen_orb_avg_dmg_2x, venom_dps_2x


@dataclass(frozen=True, slots=True)
class ExtractionContext:
    """Per-character class/skill context threaded through item and charm extraction."""

    char_class: int = int(CharClass.SORCERESS)
    char_level: int = 1
    pal_spec: str = "leveling"
    pal_offense: str = "caster"
    sorc_filler_id: int | None = None
    sorc_armor_id: int | None = None
    pal_aura_id: int | None = -1


_FLAT_FIRE_PIDS: frozenset[int] = frozenset({48, 49})
_FLAT_ELEM_PIDS: frozenset[int] = frozenset({50, 51, 52, 53, 54, 55})
_ELEMENTAL_AURA_SPECS: frozenset[str] = frozenset({"holy-fire", "holy-freeze", "holy-shock"})
_MELEE_ACTION_SPECS: frozenset[str] = frozenset({"sacrifice", "charge", "vengeance"})
_SUPPORT_AURA_IDS: frozendict[str, int] = frozendict(
    {
        "hammer": SkillId.CONCENTRATION,
        "smite": SkillId.FANATICISM,
        "zeal": SkillId.FANATICISM,
        "sacrifice": SkillId.FANATICISM,
        "charge": SkillId.FANATICISM,
        "leveling": SkillId.FANATICISM,
        "vengeance": SkillId.CONVICTION,
    }
)

_SIMPLE_ITEM_STAT_MAP: frozendict[int, str] = frozendict(
    {
        0: "str_bonus",
        1: "ene",
        2: "dex_bonus",
        3: "vit",
        7: "life",
        9: "mana",
        20: "block_pct",
        34: "dr_flat",
        35: "mdr",
        36: "pdr_pct",
        39: "fr",
        40: "max_fr",
        41: "lr",
        42: "max_lr",
        43: "cr",
        44: "max_cr",
        45: "pr",
        46: "max_pr",
        76: "pct_life",
        77: "pct_mana",
        80: "mf",
        91: "req_pct",
        96: "frw",
        99: "fhr",
        102: "fbr",
        105: "fcr",
        127: "all_skills",
        142: "fire_abs_pct",
        187: "cold_sunder",
    }
)

_PER_LEVEL_STAT_MAP: frozendict[int, str] = frozendict(
    {
        216: "life_per_lvl",
        217: "mana_per_lvl",
        220: "str_bonus",
        221: "dex_bonus",
        222: "ene",
        223: "vit",
        230: "cr",
        231: "fr",
        232: "lr",
        233: "pr",
        240: "mf",
    }
)

_PAL_SIMPLE_STAT_MAP: frozendict[int, str] = frozendict({93: "ias", 136: "cb", 60: "life_leech"})

_USEFUL_ITEM_STATS: tuple[str, ...] = (
    "all_skills",
    "class_skills",
    "blizz_skills",
    "cm_skills",
    "primary_skill",
    "action_skill_bonus",
    "aura_skill_bonus",
    "off_ed",
    "flat_phys_2x",
    "flat_fire_2x",
    "flat_elem_2x",
    "cold_dmg_pct",
    "ds",
    "cs_oskill",
    "ow",
    "ed_demon",
    "ed_undead",
    "psn_dps_2x",
    "pierce",
    "ctc_static_pct",
    "ctc_venom_dps_2x",
    "ctc_decrep_pct",
    "ctc_lifetap_pct",
    "ctc_orb_dmg_2x",
    "ar",
    "ar_pct",
    "itd",
    "target_def_pct",
    "fcr",
    "fhr",
    "frw",
    "ias",
    "cb",
    "cbf",
    "pdr_pct",
    "life_leech",
    "fr",
    "lr",
    "cr",
    "pr",
    "max_fr",
    "max_lr",
    "max_cr",
    "max_pr",
    "mf",
    "life",
    "life_per_lvl",
    "mana",
    "mana_per_lvl",
    "vit",
    "ene",
    "pct_life",
    "pct_mana",
    "mdr",
    "dr_flat",
    "fire_abs_pct",
    "str_bonus",
    "dex_bonus",
)


@dataclass
class _PropAcc:
    all_skills: int = 0
    class_skills: int = 0
    blizz_skills: int = 0
    cm_skills: int = 0
    primary_skill: int = 0
    action_skill_bonus: int = 0
    aura_skill_bonus: int = 0
    off_ed: int = 0
    flat_phys_2x: int = 0
    flat_fire_2x: int = 0
    flat_elem_2x: int = 0
    cold_dmg_pct: int = 0
    ds: int = 0
    cs_oskill: int = 0
    ow: int = 0
    ed_demon: int = 0
    ed_undead: int = 0
    psn_dps_2x: int = 0
    pierce: int = 0
    ctc_static_pct: int = 0
    ctc_venom_dps_2x: int = 0
    ctc_decrep_pct: int = 0
    ctc_lifetap_pct: int = 0
    ctc_orb_dmg_2x: int = 0
    ar: int = 0
    ar_pct: int = 0
    itd: int = 0
    target_def_pct: int = 0
    fcr: int = 0
    fhr: int = 0
    frw: int = 0
    ias: int = 0
    cb: int = 0
    cbf: int = 0
    pdr_pct: int = 0
    life_leech: int = 0
    fr: int = 0
    lr: int = 0
    cr: int = 0
    pr: int = 0
    max_fr: int = 0
    max_lr: int = 0
    max_cr: int = 0
    max_pr: int = 0
    mf: int = 0
    life: int = 0
    life_per_lvl: int = 0
    mana: int = 0
    mana_per_lvl: int = 0
    vit: int = 0
    ene: int = 0
    pct_life: int = 0
    pct_mana: int = 0
    mdr: int = 0
    dr_flat: int = 0
    fire_abs_pct: int = 0
    light_skills: int = 0
    str_bonus: int = 0
    dex_bonus: int = 0
    req_pct: int = 0
    defense: int = 0
    block_pct: int = 0
    fbr: int = 0
    def_skill: int = 0
    cold_sunder: int = 0

    def to_item_spec(
        self,
        name: str,
        slot: str,
        loc: str,
        req_str: int,
        req_dex: int,
        belt_slots: int = 0,
        *,
        set_group: int = 0,
        set_item_id: int = 0,
        set_bonuses: Sequence[tuple[int, ItemSpec]] = (),
        global_set_bonuses: Sequence[tuple[int, ItemSpec]] = (),
        wsm: int = 0,
        wclass: str = "",
        wep_phys_2x: int = 0,
        wep_str_pct: int = 0,
        wep_dex_pct: int = 0,
        can_zeal: bool = False,
        splash_fire: bool = False,
        splash_fire_2x: int = 0,
    ) -> ItemSpec:
        return ItemSpec(
            name=name,
            slot=slot,
            loc=loc,
            all_skills=self.all_skills,
            class_skills=self.class_skills,
            fcr=self.fcr,
            fhr=self.fhr,
            frw=self.frw,
            fr=self.fr,
            lr=self.lr,
            cr=self.cr,
            pr=self.pr,
            mf=self.mf,
            life=self.life,
            mana=self.mana,
            vit=self.vit,
            ene=self.ene,
            pct_mana=self.pct_mana,
            mdr=self.mdr,
            dr_flat=self.dr_flat,
            fire_abs_pct=self.fire_abs_pct,
            str_bonus=self.str_bonus,
            dex_bonus=self.dex_bonus,
            req_str=req_str,
            req_dex=req_dex,
            max_fr=self.max_fr,
            max_lr=self.max_lr,
            max_cr=self.max_cr,
            max_pr=self.max_pr,
            life_per_lvl=self.life_per_lvl,
            mana_per_lvl=self.mana_per_lvl,
            blizz_skills=self.blizz_skills,
            cm_skills=self.cm_skills,
            defense=self.defense,
            belt_slots=belt_slots,
            primary_skill=self.primary_skill,
            ias=self.ias,
            cb=self.cb,
            cbf=self.cbf,
            pdr_pct=self.pdr_pct,
            life_leech=self.life_leech,
            set_group=set_group,
            set_item_id=set_item_id,
            set_bonuses=list(set_bonuses),
            wsm=wsm,
            wclass=wclass,
            action_skill_bonus=self.action_skill_bonus,
            aura_skill_bonus=self.aura_skill_bonus,
            off_ed=self.off_ed,
            flat_phys_2x=self.flat_phys_2x,
            flat_elem_2x=self.flat_elem_2x,
            wep_phys_2x=wep_phys_2x,
            wep_str_pct=wep_str_pct,
            wep_dex_pct=wep_dex_pct,
            can_zeal=can_zeal,
            splash_fire=splash_fire,
            splash_fire_2x=splash_fire_2x,
            cold_dmg_pct=self.cold_dmg_pct,
            global_set_bonuses=list(global_set_bonuses),
            pct_life=self.pct_life,
            ar=self.ar,
            ar_pct=self.ar_pct,
            itd=self.itd,
            target_def_pct=self.target_def_pct,
            flat_fire_2x=self.flat_fire_2x,
            ds=self.ds,
            cs_oskill=self.cs_oskill,
            ow=self.ow,
            ed_demon=self.ed_demon,
            ed_undead=self.ed_undead,
            psn_dps_2x=self.psn_dps_2x,
            pierce=self.pierce,
            ctc_static_pct=self.ctc_static_pct,
            ctc_venom_dps_2x=self.ctc_venom_dps_2x,
            ctc_decrep_pct=self.ctc_decrep_pct,
            ctc_lifetap_pct=self.ctc_lifetap_pct,
            ctc_orb_dmg_2x=self.ctc_orb_dmg_2x,
            block_pct=self.block_pct,
            fbr=self.fbr,
            def_skill=self.def_skill,
        )

    def to_charm_spec(
        self,
        name: str,
        size: int,
        loc: str,
        unique_id: int | None,
        char_class: int = int(CharClass.SORCERESS),
    ) -> CharmSpec:
        return CharmSpec(
            name=name,
            size=size,
            loc=loc,
            fhr=self.fhr,
            fr=self.fr,
            lr=self.lr,
            cr=self.cr,
            pr=self.pr,
            mf=self.mf,
            life=self.life,
            mana=self.mana,
            frw=self.frw,
            light_skills=self.light_skills,
            str_bonus=self.str_bonus,
            dex_bonus=self.dex_bonus,
            skills=self.class_skills,
            unique_id=unique_id,
            cold_sunder=bool(self.cold_sunder) and char_class == int(CharClass.SORCERESS),
            action_skills=self.action_skill_bonus,
            aura_skills=self.aura_skill_bonus,
            all_skills=self.all_skills,
            vit=self.vit,
            ene=self.ene,
            ar=self.ar,
            flat_phys_2x=self.flat_phys_2x,
            flat_fire_2x=self.flat_fire_2x,
            flat_elem_2x=self.flat_elem_2x,
            psn_dps_2x=self.psn_dps_2x,
        )


def _apply_per_lvl_prop(
    acc: _PropAcc, pid: int, pval: int, resolver: GameDataResolver, char_level: int
) -> None:
    per_lvl_attr = _PER_LEVEL_STAT_MAP[pid]
    scaled = adjust_property_values(pid, [pval], resolver.data.get_stat(pid), char_level=char_level)
    if isinstance(scaled, int):
        setattr(acc, per_lvl_attr, getattr(acc, per_lvl_attr) + scaled)


def _apply_sorc_prop(
    acc: _PropAcc,
    pid: int,
    params: list[int],
    *,
    pval: int | None = None,
    sorc_filler_id: int | None = None,
    sorc_armor_id: int | None = None,
) -> None:
    sorc_id = int(CharClass.SORCERESS)
    if pid == StatId.CLASS_SKILLS and len(params) >= 2 and params[0] == sorc_id:
        acc.class_skills += params[1]
    elif pid == StatId.PASSIVE_COLD_MASTERY:
        acc.cold_dmg_pct += pval if pval is not None else (params[0] if params else 0)
    elif pid == StatId.SINGLE_SKILL and len(params) >= 2:
        if params[0] == SkillId.BLIZZARD:
            acc.blizz_skills += params[1]
        elif params[0] == SkillId.COLD_MASTERY:
            acc.cm_skills += params[1]
        elif sorc_filler_id is not None and params[0] == sorc_filler_id:
            acc.action_skill_bonus += params[1]
        if sorc_armor_id is not None and params[0] == sorc_armor_id:
            acc.def_skill += params[1]
    elif pid == StatId.SKILL_TAB and len(params) >= 3 and params[1] == sorc_id:
        # Sorceress skill tab: 0=Fire, 1=Lightning, 2=Cold
        if params[0] == 1:
            acc.light_skills += params[2]
        elif params[0] == 2:
            acc.class_skills += params[2]


def _apply_paladin_staffmod(
    acc: _PropAcc,
    params: list[int],
    pal_spec: str,
    pal_primary_id: int | None,
    pal_offense: str,
    pal_aura_id: int | None,
    split_skills: bool,
) -> None:
    if params[0] == SkillId.HOLY_SHIELD:
        acc.def_skill += params[1]
    if not split_skills:
        if pal_primary_id is not None and params[0] == pal_primary_id:
            acc.primary_skill += params[1]
        return
    eff_aura_id = (
        (pal_primary_id if pal_spec in _ELEMENTAL_AURA_SPECS else _SUPPORT_AURA_IDS.get(pal_spec))
        if pal_aura_id == -1
        else pal_aura_id
    )
    is_action = (
        (params[0] == SkillId.ZEAL and pal_offense == "zeal")
        or (params[0] == SkillId.SMITE and pal_offense == "smite")
        or (
            pal_offense == "melee"
            and pal_spec in _MELEE_ACTION_SPECS
            and params[0] == pal_primary_id
        )
        or (pal_offense == "caster" and pal_primary_id is not None and params[0] == pal_primary_id)
    )
    if is_action:
        acc.action_skill_bonus += params[1]
    if eff_aura_id is not None and params[0] == eff_aura_id:
        acc.aura_skill_bonus += params[1]


def _apply_paladin_skill_prop(
    acc: _PropAcc,
    pid: int,
    params: list[int],
    pal_spec: str,
    pal_primary_id: int | None,
    pal_tabs: frozenset[int],
    pal_offense: str,
    pal_aura_id: int | None = -1,
) -> bool:
    pal_id = int(CharClass.PALADIN)
    split_skills = pal_offense in ("zeal", "melee", "smite", "caster")
    if pid == StatId.CLASS_SKILLS and len(params) >= 2 and params[0] == pal_id:
        acc.class_skills += params[1]
        return True
    if pid == StatId.SKILL_TAB and len(params) >= 3 and params[1] == pal_id:
        if split_skills:
            if params[0] == 0:
                acc.action_skill_bonus += params[2]
                acc.def_skill += params[2]
            elif params[0] == 1:
                acc.aura_skill_bonus += params[2]
        elif params[0] in pal_tabs:
            acc.class_skills += params[2]
            if params[0] != 0:
                acc.def_skill -= params[2]
        elif params[0] == 0:
            acc.def_skill += params[2]
        return True
    if pid == StatId.ELEM_SKILL and len(params) >= 2 and params[0] == 1 and pal_spec == "holy-fire":
        if split_skills:
            acc.aura_skill_bonus += params[1]
        else:
            acc.class_skills += params[1]
            acc.def_skill -= params[1]
        return True
    if pid == StatId.SINGLE_SKILL and len(params) >= 2:
        _apply_paladin_staffmod(
            acc, params, pal_spec, pal_primary_id, pal_offense, pal_aura_id, split_skills
        )
        return True
    return False


_PAL_MELEE_STAT_MAP: frozendict[int, str] = frozendict(
    {
        19: "ar",
        119: "ar_pct",
        116: "target_def_pct",
        121: "ed_demon",
        122: "ed_undead",
        135: "ow",
        141: "ds",
        156: "pierce",
    }
)
_PAL_MELEE_PER_LVL_MAP: frozendict[int, str] = frozendict(
    {224: "ar", 225: "ar_pct", 243: "ed_demon", 244: "ed_undead", 248: "ow", 250: "ds"}
)
_PAL_CTC_CHANCE_MAP: frozendict[int, str] = frozendict(
    {SkillId.STATIC_FIELD: "ctc_static_pct", SkillId.DECREPIFY: "ctc_decrep_pct"}
)


def _apply_scaled_stat(
    acc: _PropAcc,
    pid: int,
    pval: int,
    attr: str,
    resolver: GameDataResolver,
    char_level: int,
) -> None:
    scaled = adjust_property_values(pid, [pval], resolver.data.get_stat(pid), char_level=char_level)
    if isinstance(scaled, int):
        setattr(acc, attr, getattr(acc, attr) + scaled)


def _apply_paladin_ctc_prop(acc: _PropAcc, params: list[int], pal_offense: str) -> None:
    if len(params) < 3:
        return
    slvl, sid, chance = params[0], params[1], params[2]
    if sid == SkillId.LIFE_TAP:
        acc.ctc_lifetap_pct += chance
        return
    if pal_offense not in ("zeal", "melee", "smite"):
        return
    if attr := _PAL_CTC_CHANCE_MAP.get(sid):
        setattr(acc, attr, getattr(acc, attr) + chance)
    elif sid == SkillId.VENOM and pal_offense != "smite":
        acc.ctc_venom_dps_2x = max(acc.ctc_venom_dps_2x, venom_dps_2x(slvl))
    elif sid == SkillId.FROZEN_ORB:
        acc.ctc_orb_dmg_2x += round((chance / 100.0) * frozen_orb_avg_dmg_2x(slvl))


def _apply_paladin_melee_combat_prop(
    acc: _PropAcc,
    pid: int,
    pval: int,
    params: list[int],
    resolver: GameDataResolver,
    char_level: int,
    *,
    is_weapon: bool,
) -> None:
    if attr := _PAL_MELEE_STAT_MAP.get(pid):
        setattr(acc, attr, getattr(acc, attr) + pval)
    elif lvl_attr := _PAL_MELEE_PER_LVL_MAP.get(pid):
        _apply_scaled_stat(acc, pid, pval, lvl_attr, resolver, char_level)
    elif pid in _FLAT_FIRE_PIDS:
        acc.flat_fire_2x += pval
    elif pid in _FLAT_ELEM_PIDS:
        acc.flat_elem_2x += pval
    elif not is_weapon and pid in (StatId.MAX_DAMAGE_PERCENT, StatId.DAMAGE_PERCENT):
        acc.off_ed += pval
    elif not is_weapon and pid in (StatId.MIN_DAMAGE, StatId.MAX_DAMAGE):
        acc.flat_phys_2x += pval
    elif not is_weapon and pid in (
        StatId.MAX_DAMAGE_PER_LEVEL,
        StatId.MAX_DAMAGE_PERCENT_PER_LEVEL,
    ):
        _apply_scaled_stat(
            acc,
            pid,
            pval,
            "flat_phys_2x" if pid == StatId.MAX_DAMAGE_PER_LEVEL else "off_ed",
            resolver,
            char_level,
        )
    elif pid == StatId.OSKILL and len(params) >= 2 and params[0] == SkillId.CRITICAL_STRIKE:
        acc.cs_oskill += params[1]
    elif pid == StatId.POISON_MIN_DAM:
        rate_sum = (params[0] + params[1]) if len(params) >= 2 else (params[0] if params else 0)
        acc.psn_dps_2x += round(rate_sum * 25.0 / 256.0)
    elif pid == StatId.POISON_MAX_DAM:
        acc.psn_dps_2x += round(pval * 25.0 / 256.0)
    elif pid == StatId.IGNORE_TARGET_AC and pval > 0:
        acc.itd = 1
    elif pid in (StatId.DEMON_TOHIT, StatId.UNDEAD_TOHIT) and pval > 0:
        acc.ar += max(1, pval // 3)


def _apply_paladin_prop(
    acc: _PropAcc,
    pid: int,
    pval: int,
    params: list[int],
    resolver: GameDataResolver,
    char_level: int,
    pal_spec: str,
    pal_primary_id: int | None,
    pal_tabs: frozenset[int],
    *,
    pal_offense: str = "caster",
    is_weapon: bool = False,
    pal_aura_id: int | None = -1,
) -> None:
    if pal_attr := _PAL_SIMPLE_STAT_MAP.get(pid):
        setattr(acc, pal_attr, getattr(acc, pal_attr) + pval)
    elif _apply_paladin_skill_prop(
        acc, pid, params, pal_spec, pal_primary_id, pal_tabs, pal_offense, pal_aura_id
    ):
        return
    elif pid == StatId.CRUSHING_BLOW_PER_LEVEL:
        _apply_scaled_stat(acc, pid, pval, "cb", resolver, char_level)
    elif pid in (StatId.SKILL_ON_ATTACK, StatId.SKILL_ON_HIT):
        _apply_paladin_ctc_prop(acc, params, pal_offense)
    elif pal_offense in ("zeal", "melee"):
        _apply_paladin_melee_combat_prop(
            acc, pid, pval, params, resolver, char_level, is_weapon=is_weapon
        )
    elif pal_offense == "smite":
        if pid == StatId.OPEN_WOUNDS:
            acc.ow += pval
        elif pid == StatId.OPEN_WOUNDS_PER_LEVEL:
            _apply_scaled_stat(acc, pid, pval, "ow", resolver, char_level)
        elif not is_weapon and pid in (StatId.MAX_DAMAGE_PERCENT, StatId.DAMAGE_PERCENT):
            acc.off_ed += pval
        elif not is_weapon and pid == StatId.MAX_DAMAGE_PERCENT_PER_LEVEL:
            _apply_scaled_stat(acc, pid, pval, "off_ed", resolver, char_level)
        elif pid == StatId.NORMAL_DAMAGE:
            acc.flat_phys_2x += pval * 2


def _apply_sorc_prop_ctx(
    acc: _PropAcc,
    pid: int,
    pval: int,
    params: list[int],
    _resolver: GameDataResolver,
    ctx: ExtractionContext,
    *,
    is_weapon: bool,
) -> None:
    del is_weapon
    _apply_sorc_prop(
        acc,
        pid,
        params,
        pval=pval,
        sorc_filler_id=ctx.sorc_filler_id,
        sorc_armor_id=ctx.sorc_armor_id,
    )


def _apply_paladin_prop_ctx(
    acc: _PropAcc,
    pid: int,
    pval: int,
    params: list[int],
    resolver: GameDataResolver,
    ctx: ExtractionContext,
    *,
    is_weapon: bool,
) -> None:
    pal_primary_id, _, pal_tabs = PALADIN_SPEC_INFO.get(
        ctx.pal_spec, (None, None, frozenset({0, 1}))
    )
    _apply_paladin_prop(
        acc,
        pid,
        pval,
        params,
        resolver,
        ctx.char_level,
        ctx.pal_spec,
        pal_primary_id,
        pal_tabs,
        pal_offense=ctx.pal_offense,
        is_weapon=is_weapon,
        pal_aura_id=ctx.pal_aura_id,
    )


_CLASS_PROP_HANDLERS: frozendict[int, Callable[..., None]] = frozendict(
    {
        int(CharClass.SORCERESS): _apply_sorc_prop_ctx,
        int(CharClass.PALADIN): _apply_paladin_prop_ctx,
    }
)


def _apply_props_to_acc(
    acc: _PropAcc,
    props: Sequence[tuple[int, int, list[int]]],
    resolver: GameDataResolver,
    char_level: int = 1,
    *,
    ctx: ExtractionContext | None = None,
    char_class: int = int(CharClass.SORCERESS),
    pal_spec: str = "leveling",
    pal_offense: str = "caster",
    is_weapon: bool = False,
    include_defense_props: bool = False,
    sorc_filler_id: int | None = None,
    sorc_armor_id: int | None = None,
    pal_aura_id: int | None = -1,
) -> None:
    eff_ctx = (
        ctx
        if ctx is not None
        else ExtractionContext(
            char_class=char_class,
            char_level=char_level,
            pal_spec=pal_spec,
            pal_offense=pal_offense,
            sorc_filler_id=sorc_filler_id,
            sorc_armor_id=sorc_armor_id,
            pal_aura_id=pal_aura_id,
        )
    )
    eff_level = eff_ctx.char_level
    class_handler = _CLASS_PROP_HANDLERS.get(eff_ctx.char_class)
    for pid, val, params in props:
        pval = params[0] if params else val
        if attr := _SIMPLE_ITEM_STAT_MAP.get(pid):
            setattr(acc, attr, getattr(acc, attr) + pval)
        elif pid in _PER_LEVEL_STAT_MAP:
            _apply_per_lvl_prop(acc, pid, pval, resolver, eff_level)
        elif pid == StatId.CANNOT_BE_FROZEN and pval > 0:
            acc.cbf = 1
        elif include_defense_props and pid == StatId.ARMOR_CLASS:
            acc.defense += pval
        elif include_defense_props and pid == StatId.ARMOR_PER_LEVEL:
            scaled = adjust_property_values(
                pid, [pval], resolver.data.get_stat(pid), char_level=eff_level
            )
            if isinstance(scaled, int):
                acc.defense += scaled
        elif class_handler is not None:
            class_handler(
                acc,
                pid,
                pval,
                params,
                resolver,
                eff_ctx,
                is_weapon=is_weapon,
            )
