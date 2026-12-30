//! Monster stats parsed from `d2r/monstats.txt` and `d2r/monlvl.txt`, plus route presets for `mf-speed`.

use std::collections::HashMap;
use std::str::FromStr;

use d2savior_core::constants::Difficulty;
use d2savior_core::loader::{DataError, DataSource, TsvTable};
use engine::{LkMonsterStats, LkSurvivalProfile, MfSpeedRoute, TargetType};

/// Parsed row from `d2r/monstats.txt` across `[Normal, Nightmare, Hell]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonStatsEntry {
    pub id: String,
    pub level: [i32; 3],
    pub min_hp: [i32; 3],
    pub max_hp: [i32; 3],
    pub a1_min_d: [i32; 3],
    pub a1_max_d: [i32; 3],
    pub a1_th: [i32; 3],
    pub res_dm: [i32; 3],
    pub res_fi: [i32; 3],
    pub res_co: [i32; 3],
    pub res_li: [i32; 3],
    pub to_block: [i32; 3],
    /// When true (`noRatio = 1`), HP/damage/TH are flat values rather than `monlvl.txt` percentages.
    pub no_ratio: bool,
}

impl MonStatsEntry {
    #[must_use]
    pub const fn fire_res(&self, diff: Difficulty) -> i32 {
        self.res_fi[diff_index(diff)]
    }

    #[must_use]
    pub const fn cold_res(&self, diff: Difficulty) -> i32 {
        self.res_co[diff_index(diff)]
    }

    #[must_use]
    pub const fn light_res(&self, diff: Difficulty) -> i32 {
        self.res_li[diff_index(diff)]
    }

    /// Return elemental resistance for `element` (`1` = Cold, `2` = Lightning, `3` = Fire).
    #[must_use]
    pub const fn element_res(&self, diff: Difficulty, element: u8) -> i32 {
        match element {
            2 => self.light_res(diff),
            3 => self.fire_res(diff),
            _ => self.cold_res(diff),
        }
    }

    #[must_use]
    pub const fn phys_res(&self, diff: Difficulty) -> i32 {
        self.res_dm[diff_index(diff)]
    }

    #[must_use]
    pub const fn block_pct(&self, diff: Difficulty) -> i32 {
        self.to_block[diff_index(diff)]
    }

    #[must_use]
    pub const fn level_for(&self, diff: Difficulty) -> i32 {
        self.level[diff_index(diff)]
    }
}

const fn diff_index(diff: Difficulty) -> usize {
    match diff {
        Difficulty::Normal => 0,
        Difficulty::Nightmare => 1,
        Difficulty::Hell => 2,
    }
}

/// Lookup table parsed from `d2r/monstats.txt` and `d2r/monlvl.txt`.
#[derive(Debug, Clone, Default)]
pub struct MonsterTable {
    by_id: HashMap<String, MonStatsEntry>,
    /// `L-HP` scaling by monster level (`[Normal, Nightmare, Hell]`) from `d2r/monlvl.txt`.
    l_hp_by_lvl: HashMap<i32, [i32; 3]>,
    /// `L-DM` scaling by monster level (`[Normal, Nightmare, Hell]`) from `d2r/monlvl.txt`.
    l_dm_by_lvl: HashMap<i32, [i32; 3]>,
    /// `L-TH` scaling by monster level (`[Normal, Nightmare, Hell]`) from `d2r/monlvl.txt`.
    l_th_by_lvl: HashMap<i32, [i32; 3]>,
}

impl MonsterTable {
    /// Load `d2r/monstats.txt` and `d2r/monlvl.txt` from `source`.
    pub fn load(source: &dyn DataSource) -> Result<Self, DataError> {
        let monstats = source.read_file("d2r/monstats.txt")?;
        let monlvl = source.read_file("d2r/monlvl.txt")?;
        Ok(Self::parse(&monstats, &monlvl))
    }

    /// Parse raw `monstats.txt` and `monlvl.txt` TSV content.
    #[must_use]
    pub fn parse(monstats_content: &str, monlvl_content: &str) -> Self {
        let mut l_hp_by_lvl = HashMap::new();
        let mut l_dm_by_lvl = HashMap::new();
        let mut l_th_by_lvl = HashMap::new();
        let lvl_table = TsvTable::parse(monlvl_content, true, true, None);
        if lvl_table.has_columns(&["Level", "L-HP", "L-HP(N)", "L-HP(H)"]) {
            let has_dm = lvl_table.has_columns(&["L-DM", "L-DM(N)", "L-DM(H)"]);
            let has_th = lvl_table.has_columns(&["L-TH", "L-TH(N)", "L-TH(H)"]);
            for row in lvl_table.rows() {
                let lvl = row.get_int("Level", -1);
                if lvl >= 0 {
                    l_hp_by_lvl.insert(
                        lvl,
                        [
                            row.get_int("L-HP", 0),
                            row.get_int("L-HP(N)", 0),
                            row.get_int("L-HP(H)", 0),
                        ],
                    );
                    if has_dm {
                        l_dm_by_lvl.insert(
                            lvl,
                            [
                                row.get_int("L-DM", 0),
                                row.get_int("L-DM(N)", 0),
                                row.get_int("L-DM(H)", 0),
                            ],
                        );
                    }
                    if has_th {
                        l_th_by_lvl.insert(
                            lvl,
                            [
                                row.get_int("L-TH", 0),
                                row.get_int("L-TH(N)", 0),
                                row.get_int("L-TH(H)", 0),
                            ],
                        );
                    }
                }
            }
        }

        let mut by_id = HashMap::new();
        let table = TsvTable::parse(monstats_content, true, true, None);
        if !table.has_columns(&["Id"]) {
            return Self {
                by_id,
                l_hp_by_lvl,
                l_dm_by_lvl,
                l_th_by_lvl,
            };
        }
        for row in table.rows() {
            let id = row.get("Id").trim();
            if id.is_empty() || id.eq_ignore_ascii_case("expansion") {
                continue;
            }
            let entry = MonStatsEntry {
                id: id.to_ascii_lowercase(),
                level: [
                    row.get_int("Level", 0),
                    row.get_int("Level(N)", 0),
                    row.get_int("Level(H)", 0),
                ],
                min_hp: [
                    row.get_int("minHP", 0),
                    row.get_int("MinHP(N)", 0),
                    row.get_int("MinHP(H)", 0),
                ],
                max_hp: [
                    row.get_int("maxHP", 0),
                    row.get_int("MaxHP(N)", 0),
                    row.get_int("MaxHP(H)", 0),
                ],
                a1_min_d: [
                    row.get_int("A1MinD", 0),
                    row.get_int("A1MinD(N)", 0),
                    row.get_int("A1MinD(H)", 0),
                ],
                a1_max_d: [
                    row.get_int("A1MaxD", 0),
                    row.get_int("A1MaxD(N)", 0),
                    row.get_int("A1MaxD(H)", 0),
                ],
                a1_th: [
                    row.get_int("A1TH", 0),
                    row.get_int("A1TH(N)", 0),
                    row.get_int("A1TH(H)", 0),
                ],
                res_dm: [
                    row.get_int("ResDm", 0),
                    row.get_int("ResDm(N)", 0),
                    row.get_int("ResDm(H)", 0),
                ],
                res_fi: [
                    row.get_int("ResFi", 0),
                    row.get_int("ResFi(N)", 0),
                    row.get_int("ResFi(H)", 0),
                ],
                res_co: [
                    row.get_int("ResCo", 0),
                    row.get_int("ResCo(N)", 0),
                    row.get_int("ResCo(H)", 0),
                ],
                res_li: [
                    row.get_int("ResLi", 0),
                    row.get_int("ResLi(N)", 0),
                    row.get_int("ResLi(H)", 0),
                ],
                to_block: [
                    row.get_int("ToBlock", 0),
                    row.get_int("ToBlock(N)", 0),
                    row.get_int("ToBlock(H)", 0),
                ],
                no_ratio: row.get_int("noRatio", 0) != 0,
            };
            by_id.insert(entry.id.clone(), entry);
        }
        Self {
            by_id,
            l_hp_by_lvl,
            l_dm_by_lvl,
            l_th_by_lvl,
        }
    }

    #[must_use]
    pub fn get(&self, id: &str) -> Option<&MonStatsEntry> {
        self.by_id.get(&id.to_ascii_lowercase())
    }

    /// Compute average monster HP for `entry` at `diff` (optionally overriding `mlvl`)
    /// using `monlvl.txt` `L-HP` scaling (unless `entry.no_ratio` is set).
    #[must_use]
    pub fn avg_hp_at_level(
        &self,
        entry: &MonStatsEntry,
        diff: Difficulty,
        mlvl_override: Option<i32>,
        fallback_hp: i32,
    ) -> i32 {
        let idx = diff_index(diff);
        let lo = entry.min_hp[idx];
        let hi = entry.max_hp[idx];
        if lo <= 0 && hi <= 0 {
            return fallback_hp;
        }
        if entry.no_ratio {
            return (lo + hi) / 2;
        }
        let mlvl = mlvl_override.unwrap_or(entry.level[idx]);
        let Some(lhp_row) = self.l_hp_by_lvl.get(&mlvl) else {
            return fallback_hp;
        };
        let lhp = lhp_row[idx];
        if lhp <= 0 {
            return fallback_hp;
        }
        ((i64::from(lhp) * i64::from(lo + hi)) / 200) as i32
    }

    /// Compute average monster HP for `entry` at `diff` using `monlvl.txt` `L-HP` scaling
    /// (unless `entry.no_ratio` is set), falling back to `fallback_hp`.
    #[must_use]
    pub fn avg_hp(&self, entry: &MonStatsEntry, diff: Difficulty, fallback_hp: i32) -> i32 {
        self.avg_hp_at_level(entry, diff, None, fallback_hp)
    }

    /// Compute monster A1 physical hit damage range `(min_dmg, max_dmg)` at `diff` (with optional
    /// `mlvl_override`) using `monlvl.txt` `L-DM` scaling unless `entry.no_ratio` is set.
    #[must_use]
    pub fn dmg_range_at_level(
        &self,
        entry: &MonStatsEntry,
        diff: Difficulty,
        mlvl_override: Option<i32>,
    ) -> Option<(i32, i32)> {
        let idx = diff_index(diff);
        let lo = entry.a1_min_d[idx];
        let hi = entry.a1_max_d[idx];
        if lo <= 0 && hi <= 0 {
            return None;
        }
        if entry.no_ratio {
            return Some((lo, hi.max(lo)));
        }
        let mlvl = mlvl_override.unwrap_or(entry.level[idx]);
        let ldm = self.l_dm_by_lvl.get(&mlvl)?[idx];
        if ldm <= 0 {
            return None;
        }
        let min_d = ((i64::from(lo) * i64::from(ldm)) / 100) as i32;
        let max_d = ((i64::from(hi) * i64::from(ldm)) / 100) as i32;
        Some((min_d, max_d.max(min_d)))
    }

    /// Compute monster A1 attack rating at `diff` (with optional `mlvl_override`)
    /// using `monlvl.txt` `L-TH` scaling unless `entry.no_ratio` is set.
    #[must_use]
    pub fn ar_at_level(
        &self,
        entry: &MonStatsEntry,
        diff: Difficulty,
        mlvl_override: Option<i32>,
    ) -> Option<i32> {
        let idx = diff_index(diff);
        let th = entry.a1_th[idx];
        if th <= 0 {
            return None;
        }
        if entry.no_ratio {
            return Some(th);
        }
        let mlvl = mlvl_override.unwrap_or(entry.level[idx]);
        let lth = self.l_th_by_lvl.get(&mlvl)?[idx];
        if lth <= 0 {
            return None;
        }
        Some(((i64::from(th) * i64::from(lth)) / 100) as i32)
    }
}

/// Resolve the 5 Lower Kurast monster classes (Unique/Minion area level per difficulty:
/// Normal 24, Nightmare 53, Hell 83) from `monsters`, falling back to exact Hell mlvl 83 values
/// when `monsters` is `None` or rows are missing.
#[must_use]
pub fn lk_monster_stats(diff: Difficulty, monsters: Option<&MonsterTable>) -> LkSurvivalProfile {
    let default = LkSurvivalProfile::default_hell_mlvl83();
    let specs: [(&str, &str, bool); 5] = [
        ("baboon4", "DoomApe", true),
        ("thornhulk3", "Hulk", true),
        ("zealot3", "Zealot", false),
        ("mosquito3", "BloodHook", false),
        ("cantor3", "Hierophant", false),
    ];
    let mlvl = match diff {
        Difficulty::Normal => 24,
        Difficulty::Nightmare => 53,
        Difficulty::Hell => 83,
    };
    let Some(table) = monsters else {
        return default;
    };
    let resolved: Vec<LkMonsterStats> = specs
        .iter()
        .zip(default.monsters.iter())
        .map(|(&(id, label, is_heavy), fallback)| {
            if let Some(entry) = table.get(id)
                && let (Some((min_dmg, max_dmg)), Some(ar)) = (
                    table.dmg_range_at_level(entry, diff, Some(mlvl)),
                    table.ar_at_level(entry, diff, Some(mlvl)),
                )
            {
                LkMonsterStats {
                    name: label.to_owned(),
                    min_dmg,
                    max_dmg,
                    ar,
                    mlvl,
                    is_heavy,
                }
            } else {
                fallback.clone()
            }
        })
        .collect();
    LkSurvivalProfile {
        monsters: resolved,
        ..default
    }
}

/// Named farming route presets for `mf-speed` (single target class per route, no mixing).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MfRoutePreset {
    Andariel,
    Mephisto,
    Diablo,
    Baal,
    Pindle,
    Boss,
    Champion,
    Trash,
}

impl MfRoutePreset {
    pub const ALL_NAMES: &'static [&'static str] = &[
        "andariel", "mephisto", "diablo", "baal", "pindle", "boss", "champion", "trash",
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Andariel => "andariel",
            Self::Mephisto => "mephisto",
            Self::Diablo => "diablo",
            Self::Baal => "baal",
            Self::Pindle => "pindle",
            Self::Boss => "boss",
            Self::Champion => "champion",
            Self::Trash => "trash",
        }
    }

    #[must_use]
    pub const fn monster_id(self) -> Option<&'static str> {
        match self {
            Self::Andariel => Some("andariel"),
            Self::Mephisto => Some("mephisto"),
            Self::Diablo => Some("diablo"),
            Self::Baal => Some("baalcrab"),
            Self::Pindle => Some("reanimatedhorde5"),
            Self::Boss | Self::Champion | Self::Trash => None,
        }
    }

    #[must_use]
    pub const fn target_type(self) -> TargetType {
        match self {
            Self::Andariel | Self::Mephisto | Self::Diablo | Self::Baal | Self::Boss => {
                TargetType::Boss
            }
            Self::Pindle | Self::Champion => TargetType::Champion,
            Self::Trash => TargetType::Trash,
        }
    }

    /// Default cold resistance % when no specific `monstats.txt` monster is attached.
    #[must_use]
    pub const fn default_cold_res(self, diff: Difficulty) -> i32 {
        match (self, diff) {
            (Self::Boss, Difficulty::Hell) => 50,
            (Self::Boss, Difficulty::Nightmare) | (Self::Champion, Difficulty::Hell) => 33,
            (Self::Boss, Difficulty::Normal)
            | (Self::Champion, Difficulty::Nightmare)
            | (Self::Trash, Difficulty::Hell) => 20,
            _ => 0,
        }
    }

    /// Resolve `(MfSpeedRoute, single_target_hp, cold_res, phys_res, block_pct, mlvl_override)`.
    #[must_use]
    pub fn resolve(
        self,
        diff: Difficulty,
        monsters: &MonsterTable,
        fallback_hp: i32,
    ) -> (MfSpeedRoute, i32, i32, i32, i32, Option<i32>) {
        self.resolve_for_element(diff, monsters, fallback_hp, 1)
    }

    /// Resolve route parameters using the target's resistance for `element` (`1`=Cold, `2`=Light, `3`=Fire).
    #[must_use]
    pub fn resolve_for_element(
        self,
        diff: Difficulty,
        monsters: &MonsterTable,
        fallback_hp: i32,
        element: u8,
    ) -> (MfSpeedRoute, i32, i32, i32, i32, Option<i32>) {
        let entry = self.monster_id().and_then(|id| monsters.get(id));
        // Nihlathak's Temple area-derived level for Pindleskin is 86 in Hell (vs monstats Level(H)=85).
        let mlvl_ov = match (self, diff) {
            (Self::Pindle, Difficulty::Hell) => Some(86),
            _ => None,
        };
        let base_hp = entry.map_or(fallback_hp, |e| {
            monsters.avg_hp_at_level(e, diff, mlvl_ov, fallback_hp)
        });
        let (su_mult, minions) = match (self, diff) {
            // D2R SuperUnique HP is 4x Normal / 3x Nightmare / 2x Hell; Pindle spawns with 6 minions.
            (Self::Pindle, Difficulty::Normal) => (4, 6),
            (Self::Pindle, Difficulty::Nightmare) => (3, 6),
            (Self::Pindle, Difficulty::Hell) => (2, 6),
            _ => (1, 0),
        };
        let single_hp = base_hp.saturating_mul(su_mult);
        let cold_res = entry.map_or_else(
            || self.default_cold_res(diff),
            |e| e.element_res(diff, element),
        );
        let phys_res = entry.map_or(0, |e| e.phys_res(diff));
        let block_pct = entry.map_or(0, |e| e.block_pct(diff));
        let mlvl = mlvl_ov.or_else(|| entry.map(|e| e.level_for(diff)).filter(|&l| l > 0));
        let route = match self {
            Self::Andariel => MfSpeedRoute {
                t_fixed_ms: 10_000,
                t_tele_ms: 14_000,
                tele_ref_frames: 8,
                t_walk_ms: 2_000,
                total_hp: if single_hp > 0 { single_hp } else { 60_031 },
            },
            Self::Mephisto => MfSpeedRoute {
                t_fixed_ms: 10_000,
                t_tele_ms: 12_000,
                tele_ref_frames: 8,
                t_walk_ms: 6_000,
                total_hp: if single_hp > 0 { single_hp } else { 94_320 },
            },
            Self::Diablo => MfSpeedRoute {
                t_fixed_ms: 12_000,
                t_tele_ms: 25_000,
                tele_ref_frames: 8,
                t_walk_ms: 3_000,
                total_hp: if single_hp > 0 { single_hp } else { 113_812 },
            },
            Self::Baal => MfSpeedRoute {
                t_fixed_ms: 15_000,
                t_tele_ms: 25_000,
                tele_ref_frames: 8,
                t_walk_ms: 4_000,
                total_hp: if single_hp > 0 { single_hp } else { 493_701 },
            },
            Self::Pindle => MfSpeedRoute {
                t_fixed_ms: 6_000,
                t_tele_ms: 3_000,
                tele_ref_frames: 8,
                t_walk_ms: 7_000,
                total_hp: if base_hp > 0 {
                    base_hp.saturating_mul(su_mult + minions)
                } else {
                    61_710
                },
            },
            Self::Boss => MfSpeedRoute::default_for(
                TargetType::Boss,
                if single_hp > 0 { single_hp } else { 94_320 },
                1,
            ),
            Self::Champion => MfSpeedRoute::default_for(TargetType::Champion, 0, 1),
            Self::Trash => MfSpeedRoute::default_for(TargetType::Trash, 0, 1),
        };
        (route, single_hp, cold_res, phys_res, block_pct, mlvl)
    }
}

impl FromStr for MfRoutePreset {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "andariel" | "andy" => Ok(Self::Andariel),
            "mephisto" | "meph" => Ok(Self::Mephisto),
            "diablo" => Ok(Self::Diablo),
            "baal" => Ok(Self::Baal),
            "pindle" | "pindleskin" => Ok(Self::Pindle),
            "boss" => Ok(Self::Boss),
            "champion" | "champ" => Ok(Self::Champion),
            "trash" => Ok(Self::Trash),
            other => Err(format!(
                "unknown route '{other}'; expected one of: {}",
                Self::ALL_NAMES.join(", ")
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2savior_core::loader::FsDataSource;
    use std::path::PathBuf;

    #[test]
    fn loads_bosses_from_monstats_and_monlvl() {
        let data_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data");
        let source = FsDataSource::new(&data_dir);
        let monsters = MonsterTable::load(&source).expect("monstats.txt and monlvl.txt load");

        let meph = monsters.get("mephisto").expect("mephisto row");
        assert_eq!(meph.level_for(Difficulty::Hell), 87);
        assert_eq!(meph.cold_res(Difficulty::Hell), 75);
        assert_eq!(meph.phys_res(Difficulty::Hell), 20);
        assert_eq!(meph.block_pct(Difficulty::Hell), 50);
        assert_eq!(monsters.avg_hp(meph, Difficulty::Normal, 0), 6_036);
        assert_eq!(monsters.avg_hp(meph, Difficulty::Nightmare, 0), 74_547);
        assert_eq!(monsters.avg_hp(meph, Difficulty::Hell, 0), 94_320);

        let andy = monsters.get("andariel").expect("andariel row");
        assert_eq!(andy.cold_res(Difficulty::Hell), 66);
        assert_eq!(monsters.avg_hp(andy, Difficulty::Hell, 0), 60_031);

        let diablo = monsters.get("diablo").expect("diablo row");
        assert_eq!(monsters.avg_hp(diablo, Difficulty::Hell, 0), 113_812);

        let dclone = monsters.get("diabloclone").expect("diabloclone row");
        assert_eq!(dclone.level_for(Difficulty::Hell), 110);
        assert_eq!(dclone.phys_res(Difficulty::Hell), 50);
        assert_eq!(dclone.fire_res(Difficulty::Hell), 95);
        assert_eq!(dclone.light_res(Difficulty::Hell), 95);
        assert_eq!(dclone.cold_res(Difficulty::Hell), 95);
        assert_eq!(monsters.avg_hp(dclone, Difficulty::Hell, 0), 642_700);
        assert_eq!(
            monsters.ar_at_level(dclone, Difficulty::Hell, None),
            Some(14_043)
        );

        let baal = monsters.get("baalcrab").expect("baalcrab row");
        assert_eq!(baal.cold_res(Difficulty::Hell), 50);
        assert_eq!(monsters.avg_hp(baal, Difficulty::Hell, 0), 493_701);

        let (pindle_route, pindle_single_hp, pindle_cr, _, _, pindle_mlvl) =
            MfRoutePreset::Pindle.resolve(Difficulty::Hell, &monsters, 0);
        assert_eq!(pindle_cr, 50);
        assert_eq!(pindle_mlvl, Some(86));
        // Hell mlvl 86: L-HP(H)=6297, avg=(110+135)/2=122.5 -> base=7713, SU=2x (15426), +6 minions = 8x (61704).
        assert_eq!(pindle_single_hp, 15_426);
        assert_eq!(pindle_route.total_hp, 61_704);
        let (pindle_nm, _, _, _, _, _) =
            MfRoutePreset::Pindle.resolve(Difficulty::Nightmare, &monsters, 0);
        // NM mlvl 65: L-HP(N)=1515, avg=122.5 -> base=1855, total=9x=16695.
        assert_eq!(pindle_nm.total_hp, 16_695);
    }

    #[test]
    fn loads_lk_monster_dmg_and_ar_at_mlvl_83_with_fallback_and_no_ratio() {
        let data_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data");
        let source = FsDataSource::new(&data_dir);
        let monsters = MonsterTable::load(&source).expect("monstats.txt and monlvl.txt load");

        let from_data = lk_monster_stats(Difficulty::Hell, Some(&monsters));
        let fallback = lk_monster_stats(Difficulty::Hell, None);
        assert_eq!(from_data, fallback);

        let by_name = |p: &LkSurvivalProfile, name: &str| {
            p.monsters.iter().find(|m| m.name == name).unwrap().clone()
        };
        let ape = by_name(&from_data, "DoomApe");
        assert_eq!(
            (ape.min_dmg, ape.max_dmg, ape.ar, ape.mlvl),
            (47, 122, 3998, 83)
        );
        assert!(ape.is_heavy);
        let hulk = by_name(&from_data, "Hulk");
        assert_eq!(
            (hulk.min_dmg, hulk.max_dmg, hulk.ar, hulk.mlvl),
            (84, 150, 3498, 83)
        );
        assert!(hulk.is_heavy);
        let zealot = by_name(&from_data, "Zealot");
        assert_eq!((zealot.min_dmg, zealot.max_dmg, zealot.ar), (56, 94, 3332));
        let mosq = by_name(&from_data, "BloodHook");
        assert_eq!((mosq.min_dmg, mosq.max_dmg, mosq.ar), (47, 89, 2998));
        let cantor = by_name(&from_data, "Hierophant");
        assert_eq!((cantor.min_dmg, cantor.max_dmg, cantor.ar), (37, 79, 2998));

        // Verify noRatio=1 uses flat A1MinD/A1MaxD/A1TH instead of monlvl.txt L-DM/L-TH.
        let monstats = "Id\tLevel\tLevel(N)\tLevel(H)\tminHP\tmaxHP\tMinHP(N)\tMaxHP(N)\tMinHP(H)\tMaxHP(H)\tA1MinD\tA1MaxD\tA1TH\tA1MinD(N)\tA1MaxD(N)\tA1TH(N)\tA1MinD(H)\tA1MaxD(H)\tA1TH(H)\tResDm\tResDm(N)\tResDm(H)\tResCo\tResCo(N)\tResCo(H)\tToBlock\tToBlock(N)\tToBlock(H)\tnoRatio\n\
flatmob\t10\t20\t83\t10\t20\t10\t20\t100\t200\t5\t10\t50\t10\t20\t100\t61\t99\t1234\t0\t0\t0\t0\t0\t0\t0\t0\t0\t1\n";
        let monlvl = "Level\tL-HP\tL-HP(N)\tL-HP(H)\tL-DM\tL-DM(N)\tL-DM(H)\tL-TH\tL-TH(N)\tL-TH(H)\n\
83\t100\t100\t5952\t100\t100\t94\t100\t100\t3332\n";
        let parsed = MonsterTable::parse(monstats, monlvl);
        let flat = parsed.get("flatmob").expect("flatmob row");
        assert_eq!(
            parsed.dmg_range_at_level(flat, Difficulty::Hell, Some(83)),
            Some((61, 99))
        );
        assert_eq!(
            parsed.ar_at_level(flat, Difficulty::Hell, Some(83)),
            Some(1234)
        );
    }
}
