//! Diablo II / Diablo II: Resurrected character save (`.d2s`) structures and bit-exact codec.

use std::borrow::Cow;

use bitflags::bitflags;
use thiserror::Error;

use crate::bit_io::write_padded_bytes;
use crate::enums::{
    CharClass, DEMON_MAGIC, GOLEM_MAGIC_1, GOLEM_MAGIC_2, ITEM_LIST_MAGIC, MERCENARY_MAGIC,
    PLAYER_STATS_BITS_COUNT, PLAYER_STATS_MAGIC,
};
use crate::ibitstream::{BitStreamError, IBitStream};
use crate::item::{D2Item, ItemList};
use crate::loader::{DataError, GameData};
use crate::models::VersionData;
use crate::obitstream::OBitStream;
use crate::versions::SaveVersion;

/// Standard `.d2s` file header magic (`0xAA55AA55`).
pub const D2S_MAGIC: u32 = 0xAA55_AA55;
/// Quest section magic (`"Woo!"`).
pub const QUEST_INFO_MAGIC: u32 = 0x216F_6F57;
/// Waypoints section magic (`"WS"`).
pub const WAYPOINTS_MAGIC: u16 = 0x5357;
/// Character skills section magic (`"if"`).
pub const CHAR_SKILLS_MAGIC: u16 = 0x6669;

/// Errors returned while parsing or serializing `.d2s` character save files.
#[derive(Debug, Error)]
pub enum SaveError {
    #[error("invalid .d2s file magic: 0x{found:08X} (expected 0x{D2S_MAGIC:08X})")]
    InvalidMagic { found: u32 },
    #[error(transparent)]
    BitStream(#[from] BitStreamError),
    #[error(transparent)]
    Data(#[from] DataError),
}

bitflags! {
    /// Character status bitflags stored in `.d2s` headers.
    ///
    /// Constructed via [`CharStatus::from_bits_retain`] so title and reserved bits round-trip.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub struct CharStatus: u32 {
        const HARDCORE  = 0x04;
        const DIED      = 0x08;
        const EXPANSION = 0x20;
        const LADDER    = 0x40;
    }
}

/// Quest progress block for a single difficulty (96 bytes).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QuestInfoData {
    pub introduced_1: u16,
    pub act_1: [u16; 6],
    pub travel_1: u16,
    pub introduced_2: u16,
    pub act_2: [u16; 6],
    pub travel_2: u16,
    pub introduced_3: u16,
    pub act_3: [u16; 6],
    pub travel_3: u16,
    pub introduced_4: u16,
    pub act_4: [u16; 3],
    pub travel_4: u16,
    pub unknown1: [u16; 3],
    pub introduced_5: u16,
    pub unknown2: [u16; 2],
    pub act_5: [u16; 6],
    pub reset_stats: u8,
    pub unknown3: u8,
    pub unknown4: [u16; 6],
}

impl QuestInfoData {
    fn read(bs: &mut IBitStream<'_>) -> Result<Self, BitStreamError> {
        let mut q = Self {
            introduced_1: bs.read_u16()?,
            ..Self::default()
        };
        for slot in &mut q.act_1 {
            *slot = bs.read_u16()?;
        }
        q.travel_1 = bs.read_u16()?;
        q.introduced_2 = bs.read_u16()?;
        for slot in &mut q.act_2 {
            *slot = bs.read_u16()?;
        }
        q.travel_2 = bs.read_u16()?;
        q.introduced_3 = bs.read_u16()?;
        for slot in &mut q.act_3 {
            *slot = bs.read_u16()?;
        }
        q.travel_3 = bs.read_u16()?;
        q.introduced_4 = bs.read_u16()?;
        for slot in &mut q.act_4 {
            *slot = bs.read_u16()?;
        }
        q.travel_4 = bs.read_u16()?;
        for slot in &mut q.unknown1 {
            *slot = bs.read_u16()?;
        }
        q.introduced_5 = bs.read_u16()?;
        for slot in &mut q.unknown2 {
            *slot = bs.read_u16()?;
        }
        for slot in &mut q.act_5 {
            *slot = bs.read_u16()?;
        }
        q.reset_stats = bs.read_u8()?;
        q.unknown3 = bs.read_u8()?;
        for slot in &mut q.unknown4 {
            *slot = bs.read_u16()?;
        }
        Ok(q)
    }

    fn write(&self, bs: &mut OBitStream) {
        bs.write_u16(self.introduced_1);
        for &v in &self.act_1 {
            bs.write_u16(v);
        }
        bs.write_u16(self.travel_1);
        bs.write_u16(self.introduced_2);
        for &v in &self.act_2 {
            bs.write_u16(v);
        }
        bs.write_u16(self.travel_2);
        bs.write_u16(self.introduced_3);
        for &v in &self.act_3 {
            bs.write_u16(v);
        }
        bs.write_u16(self.travel_3);
        bs.write_u16(self.introduced_4);
        for &v in &self.act_4 {
            bs.write_u16(v);
        }
        bs.write_u16(self.travel_4);
        for &v in &self.unknown1 {
            bs.write_u16(v);
        }
        bs.write_u16(self.introduced_5);
        for &v in &self.unknown2 {
            bs.write_u16(v);
        }
        for &v in &self.act_5 {
            bs.write_u16(v);
        }
        bs.write_u8(self.reset_stats);
        bs.write_u8(self.unknown3);
        for &v in &self.unknown4 {
            bs.write_u16(v);
        }
    }
}

/// `"Woo!"` quest section covering Normal, Nightmare, and Hell.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QuestInfo {
    pub magic: u32,
    pub acts: u32,
    pub size: u16,
    pub qi_data: [QuestInfoData; 3],
}

impl QuestInfo {
    #[must_use]
    pub const fn is_valid(&self) -> bool {
        self.magic == QUEST_INFO_MAGIC
    }

    fn read(bs: &mut IBitStream<'_>) -> Result<Self, BitStreamError> {
        let magic = bs.read_u32()?;
        let acts = bs.read_u32()?;
        let size = bs.read_u16()?;
        let q0 = QuestInfoData::read(bs)?;
        let q1 = QuestInfoData::read(bs)?;
        let q2 = QuestInfoData::read(bs)?;
        Ok(Self {
            magic,
            acts,
            size,
            qi_data: [q0, q1, q2],
        })
    }

    fn write(&self, bs: &mut OBitStream) {
        bs.write_u32(self.magic);
        bs.write_u32(self.acts);
        bs.write_u16(self.size);
        for q in &self.qi_data {
            q.write(bs);
        }
    }
}

/// Waypoint bitmap for a single difficulty (24 bytes).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WaypointData {
    pub unknown: u16,
    pub waypoints: [u8; 5],
    pub unknown2: [u8; 17],
}

impl WaypointData {
    fn read(bs: &mut IBitStream<'_>) -> Result<Self, BitStreamError> {
        let unknown = bs.read_u16()?;
        let mut waypoints = [0u8; 5];
        for b in &mut waypoints {
            *b = bs.read_u8()?;
        }
        let mut unknown2 = [0u8; 17];
        for b in &mut unknown2 {
            *b = bs.read_u8()?;
        }
        Ok(Self {
            unknown,
            waypoints,
            unknown2,
        })
    }

    fn write(&self, bs: &mut OBitStream) {
        bs.write_u16(self.unknown);
        bs.write_bytes(&self.waypoints);
        bs.write_bytes(&self.unknown2);
    }
}

/// `"WS"` waypoints section covering Normal, Nightmare, and Hell.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Waypoints {
    pub magic: u16,
    pub unknown: u32,
    pub size: u16,
    pub wp: [WaypointData; 3],
}

impl Waypoints {
    #[must_use]
    pub const fn is_valid(&self) -> bool {
        self.magic == WAYPOINTS_MAGIC
    }

    fn read(bs: &mut IBitStream<'_>) -> Result<Self, BitStreamError> {
        let magic = bs.read_u16()?;
        let unknown = bs.read_u32()?;
        let size = bs.read_u16()?;
        let w0 = WaypointData::read(bs)?;
        let w1 = WaypointData::read(bs)?;
        let w2 = WaypointData::read(bs)?;
        Ok(Self {
            magic,
            unknown,
            size,
            wp: [w0, w1, w2],
        })
    }

    fn write(&self, bs: &mut OBitStream) {
        bs.write_u16(self.magic);
        bs.write_u32(self.unknown);
        bs.write_u16(self.size);
        for w in &self.wp {
            w.write(bs);
        }
    }
}

/// `"gf"` character base attributes section (16 canonical stats).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlayerStats {
    pub magic: u16,
    pub stat_values: [u32; 16],
}

impl PlayerStats {
    fn read(bs: &mut IBitStream<'_>) -> Result<Self, BitStreamError> {
        let magic = bs.read_u16()?;
        let mut stat_values = [0u32; 16];
        if magic != PLAYER_STATS_MAGIC {
            return Ok(Self { magic, stat_values });
        }
        while let Ok(id) = bs.read_bits_u16(9) {
            let idx = usize::from(id);
            if idx >= 16 {
                break;
            }
            let Ok(val) = bs.read_bits_u32(usize::from(PLAYER_STATS_BITS_COUNT[idx])) else {
                break;
            };
            stat_values[idx] = val;
        }
        bs.align_byte();
        Ok(Self { magic, stat_values })
    }

    fn write(&self, bs: &mut OBitStream) -> Result<(), BitStreamError> {
        bs.write_u16(self.magic);
        for (i, &val) in self.stat_values.iter().enumerate() {
            if val != 0 {
                bs.write_bits(9, i as u64)?;
                bs.write_bits(usize::from(PLAYER_STATS_BITS_COUNT[i]), u64::from(val))?;
            }
        }
        bs.write_bits(9, 0x1FF)?;
        bs.align_byte();
        Ok(())
    }

    #[must_use]
    pub const fn is_valid(&self) -> bool {
        self.magic == PLAYER_STATS_MAGIC
    }

    #[must_use]
    pub const fn strength(&self) -> u32 {
        self.stat_values[0]
    }
    #[must_use]
    pub const fn energy(&self) -> u32 {
        self.stat_values[1]
    }
    #[must_use]
    pub const fn dexterity(&self) -> u32 {
        self.stat_values[2]
    }
    #[must_use]
    pub const fn vitality(&self) -> u32 {
        self.stat_values[3]
    }
    #[must_use]
    pub const fn stat_points_remaining(&self) -> u32 {
        self.stat_values[4]
    }
    #[must_use]
    pub const fn skill_points_remaining(&self) -> u32 {
        self.stat_values[5]
    }
    #[must_use]
    pub const fn current_life(&self) -> u32 {
        self.stat_values[6] >> 8
    }
    #[must_use]
    pub const fn max_life(&self) -> u32 {
        self.stat_values[7] >> 8
    }
    #[must_use]
    pub const fn current_mana(&self) -> u32 {
        self.stat_values[8] >> 8
    }
    #[must_use]
    pub const fn max_mana(&self) -> u32 {
        self.stat_values[9] >> 8
    }
    #[must_use]
    pub const fn current_stamina(&self) -> u32 {
        self.stat_values[10] >> 8
    }
    #[must_use]
    pub const fn max_stamina(&self) -> u32 {
        self.stat_values[11] >> 8
    }
    #[must_use]
    pub const fn level(&self) -> u32 {
        self.stat_values[12]
    }
    #[must_use]
    pub const fn experience(&self) -> u32 {
        self.stat_values[13]
    }
    #[must_use]
    pub const fn gold(&self) -> u32 {
        self.stat_values[14]
    }
    #[must_use]
    pub const fn gold_stash(&self) -> u32 {
        self.stat_values[15]
    }
}

/// `"if"` character 30-skill allocation section.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CharSkills {
    pub magic: u16,
    pub skill_levels: [u8; 30],
}

impl CharSkills {
    #[must_use]
    pub const fn is_valid(&self) -> bool {
        self.magic == CHAR_SKILLS_MAGIC
    }

    fn read(bs: &mut IBitStream<'_>) -> Result<Self, BitStreamError> {
        let magic = bs.read_u16()?;
        let mut skill_levels = [0u8; 30];
        for s in &mut skill_levels {
            *s = bs.read_u8()?;
        }
        Ok(Self {
            magic,
            skill_levels,
        })
    }

    fn write(&self, bs: &mut OBitStream) {
        bs.write_u16(self.magic);
        bs.write_bytes(&self.skill_levels);
    }
}

/// Corpse payload when a character died and left a corpse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorpseData {
    pub unknown: [u8; 12],
    pub items: ItemList,
}

/// Corpse section (`"JM"` + count + optional [`CorpseData`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Corpse {
    pub magic: u16,
    pub count: u16,
    pub corpse_data: Option<CorpseData>,
}

impl Corpse {
    fn read(
        bs: &mut IBitStream<'_>,
        version: SaveVersion,
        data: &VersionData,
    ) -> Result<Self, BitStreamError> {
        let magic = bs.read_u16()?;
        let count = bs.read_u16()?;
        if magic != ITEM_LIST_MAGIC {
            bs.seek_back_bytes(4)?;
            return Ok(Self::default());
        }
        let corpse_data = if count > 0 {
            let raw = bs.read_bytes(12)?;
            let mut unknown = [0u8; 12];
            unknown.copy_from_slice(raw);
            let items = ItemList::read(bs, version, data)?;
            Some(CorpseData { unknown, items })
        } else {
            None
        };
        Ok(Self {
            magic,
            count,
            corpse_data,
        })
    }

    fn write(
        &self,
        bs: &mut OBitStream,
        version: SaveVersion,
        data: &VersionData,
    ) -> Result<(), BitStreamError> {
        if self.magic != ITEM_LIST_MAGIC {
            return Ok(());
        }
        bs.write_u16(self.magic);
        bs.write_u16(self.count);
        if let Some(cd) = &self.corpse_data {
            bs.write_bytes(&cd.unknown);
            cd.items.write(bs, version, data)?;
        }
        Ok(())
    }

    #[must_use]
    pub const fn has_corpse(&self) -> bool {
        self.count > 0 && self.corpse_data.is_some()
    }
}

/// Mercenary equipment section (`"jf"` + optional [`ItemList`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Mercenary {
    pub magic: u16,
    pub items: Option<ItemList>,
}

impl Mercenary {
    fn read(
        bs: &mut IBitStream<'_>,
        has_mercenary: bool,
        version: SaveVersion,
        data: &VersionData,
    ) -> Result<Self, BitStreamError> {
        let magic = bs.read_u16()?;
        if magic != MERCENARY_MAGIC {
            bs.seek_back_bytes(2)?;
            return Ok(Self::default());
        }
        let items = if has_mercenary {
            Some(ItemList::read(bs, version, data)?)
        } else {
            None
        };
        Ok(Self { magic, items })
    }

    fn write(
        &self,
        bs: &mut OBitStream,
        has_mercenary: bool,
        version: SaveVersion,
        data: &VersionData,
    ) -> Result<(), BitStreamError> {
        if self.magic != MERCENARY_MAGIC {
            return Ok(());
        }
        bs.write_u16(self.magic);
        if has_mercenary && let Some(items) = &self.items {
            items.write(bs, version, data)?;
        }
        Ok(())
    }
}

/// Iron Golem section (`"kf"` / `"if"` + presence flag + optional [`D2Item`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Golem {
    pub magic: u16,
    pub has_golem: u8,
    pub item: Option<Box<D2Item>>,
}

impl Golem {
    fn read(
        bs: &mut IBitStream<'_>,
        version: SaveVersion,
        data: &VersionData,
    ) -> Result<Self, BitStreamError> {
        let magic = bs.read_u16()?;
        let has_golem = bs.read_u8()?;
        if magic != GOLEM_MAGIC_1 && magic != GOLEM_MAGIC_2 {
            bs.seek_back_bytes(3)?;
            return Ok(Self::default());
        }
        let item = if has_golem != 0 {
            Some(Box::new(D2Item::read(bs, version, false, data)?))
        } else {
            None
        };
        Ok(Self {
            magic,
            has_golem,
            item,
        })
    }

    fn write(
        &self,
        bs: &mut OBitStream,
        version: SaveVersion,
        data: &VersionData,
    ) -> Result<(), BitStreamError> {
        if self.magic != GOLEM_MAGIC_1 && self.magic != GOLEM_MAGIC_2 {
            return Ok(());
        }
        bs.write_u16(self.magic);
        bs.write_u8(self.has_golem);
        if self.has_golem != 0
            && let Some(item) = &self.item
        {
            item.write(bs, version, false, data)?;
        }
        Ok(())
    }
}

/// Warlock Demon section (`"lf"`, D2R 3.x / `game_version >= 3`), preserved losslessly.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Demon {
    pub section_version: u16,
    pub magic: u16,
    pub has_demon: bool,
    pub padding: u8,
    pub raw_data: Vec<u8>,
}

impl Demon {
    fn read(bs: &mut IBitStream<'_>) -> Result<Self, BitStreamError> {
        let start_offset = bs.offset();
        let section_version = bs.read_u16()?;
        let magic = bs.read_u16()?;
        if magic != DEMON_MAGIC {
            bs.seek_back_bytes(4)?;
            return Ok(Self::default());
        }
        let has_demon = bs.read_u8()? != 0;
        let padding = bs.read_u8()?;
        if has_demon {
            let stat_data_size = usize::from(bs.read_u16()?);
            // Fixed demon header body: 5*u16 + 2*u8 + u16 + 28 + 5*u32 + 16 + 10 + 2 = 90 bytes
            bs.skip(90 * 8)?;
            if stat_data_size > 0 {
                bs.skip(stat_data_size * 8)?;
            }
        }
        let end_offset = bs.offset();
        bs.seek_bits(start_offset)?;
        let raw_data = bs.read_bytes((end_offset - start_offset) / 8)?.to_vec();
        Ok(Self {
            section_version,
            magic,
            has_demon,
            padding,
            raw_data,
        })
    }

    fn write(&self, bs: &mut OBitStream) {
        if !self.raw_data.is_empty() {
            bs.write_bytes(&self.raw_data);
        }
    }
}

/// Hotkeys, active skills, character appearance, and map seed shared by all save versions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HotkeysAndAppearance {
    pub skill_keys: [u32; 16],
    pub left_skill_1: u32,
    pub right_skill_1: u32,
    pub left_skill_2: u32,
    pub right_skill_2: u32,
    pub outfit: [u8; 16],
    pub colors: [u8; 16],
    pub town: [u8; 3],
    pub map_seed: u32,
}

impl HotkeysAndAppearance {
    fn read(bs: &mut IBitStream<'_>) -> Result<Self, BitStreamError> {
        let mut h = Self::default();
        for k in &mut h.skill_keys {
            *k = bs.read_u32()?;
        }
        h.left_skill_1 = bs.read_u32()?;
        h.right_skill_1 = bs.read_u32()?;
        h.left_skill_2 = bs.read_u32()?;
        h.right_skill_2 = bs.read_u32()?;
        h.outfit.copy_from_slice(bs.read_bytes(16)?);
        h.colors.copy_from_slice(bs.read_bytes(16)?);
        h.town.copy_from_slice(bs.read_bytes(3)?);
        h.map_seed = bs.read_u32()?;
        Ok(h)
    }

    fn write(&self, bs: &mut OBitStream) {
        for &k in &self.skill_keys {
            bs.write_u32(k);
        }
        bs.write_u32(self.left_skill_1);
        bs.write_u32(self.right_skill_1);
        bs.write_u32(self.left_skill_2);
        bs.write_u32(self.right_skill_2);
        bs.write_bytes(&self.outfit);
        bs.write_bytes(&self.colors);
        bs.write_bytes(&self.town);
        bs.write_u32(self.map_seed);
    }
}

/// D2R 3.x (`>= 0x69`) character header layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct V69Header {
    pub char_flags: CharStatus,
    pub char_class: CharClass,
    pub num_stats: u8,
    pub num_skills: u8,
    pub char_level: u8,
    pub create_time: u32,
    pub last_save_time: u32,
    pub play_time: u32,
    pub hotkeys: HotkeysAndAppearance,
    pub merc_flags: u32,
    pub merc_seed: u32,
    pub merc_name_index: u16,
    pub merc_hireling_id: u16,
    pub merc_experience: u32,
    pub preview_data: Vec<u8>,
}

/// Pre-3.x (`< 0x69`, including `0x63` and LoD) character header layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommonHeader {
    pub name: [u8; 16],
    pub char_type: u8,
    pub char_title: u8,
    pub num_stats_num_skills: u16,
    pub char_class: CharClass,
    pub padding1: u16,
    pub char_level: u8,
    pub create_time: u32,
    pub dw_time: u32,
    pub play_time: u32,
    pub hotkeys: HotkeysAndAppearance,
    pub merc_flags_low: u16,
    pub merc_dead: u8,
    pub merc_flags_high: u8,
    pub merc_control: u32,
    pub merc_name: u16,
    pub merc_type: u16,
    pub merc_exp: u32,
    pub preview_prefix: Vec<u8>,
    pub name_ptr: Vec<u8>,
    pub preview_suffix: u32,
}

/// Version-specific character header layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeaderVariant {
    V69(Box<V69Header>),
    Common(Box<CommonHeader>),
}

/// Complete parsed Diablo II / D2R `.d2s` character save file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct D2SStruct {
    pub magic: u32,
    pub version: SaveVersion,
    pub size: u32,
    pub crc: u32,
    pub weapon_set: u32,
    pub header: HeaderVariant,
    pub quests: QuestInfo,
    pub waypoints: Waypoints,
    pub npc: Vec<u8>,
    pub player_stats: PlayerStats,
    pub skills: CharSkills,
    pub item_list: ItemList,
    pub corpse: Corpse,
    pub mercenary: Mercenary,
    pub golem: Golem,
    pub demon: Demon,
}

impl D2SStruct {
    /// Parse a `.d2s` character save from raw bytes.
    pub fn from_bytes(bytes: &[u8], game_data: &GameData) -> Result<Self, SaveError> {
        let mut bs = IBitStream::new(bytes);
        Self::read(&mut bs, game_data)
    }

    /// Deserialize a `.d2s` character save from an [`IBitStream`].
    pub fn read(bs: &mut IBitStream<'_>, game_data: &GameData) -> Result<Self, SaveError> {
        let magic = bs.read_u32()?;
        if magic != D2S_MAGIC {
            return Err(SaveError::InvalidMagic { found: magic });
        }
        let version = SaveVersion::new(bs.read_u32()?);
        let size = bs.read_u32()?;
        let crc = bs.read_u32()?;
        let weapon_set = bs.read_u32()?;

        let vd = game_data.for_version(version);

        let header = if version.is_d2r_3x() {
            let char_flags = CharStatus::from_bits_retain(bs.read_u32()?);
            let char_class = CharClass::from(bs.read_u8()?);
            let num_stats = bs.read_u8()?;
            let num_skills = bs.read_u8()?;
            let char_level = bs.read_u8()?;
            let create_time = bs.read_u32()?;
            let last_save_time = bs.read_u32()?;
            let play_time = bs.read_u32()?;
            let hotkeys = HotkeysAndAppearance::read(bs)?;
            let merc_flags = bs.read_u32()?;
            let merc_seed = bs.read_u32()?;
            let merc_name_index = bs.read_u16()?;
            let merc_hireling_id = bs.read_u16()?;
            let merc_experience = bs.read_u32()?;
            let preview_data = bs.read_bytes(228)?.to_vec();
            HeaderVariant::V69(Box::new(V69Header {
                char_flags,
                char_class,
                num_stats,
                num_skills,
                char_level,
                create_time,
                last_save_time,
                play_time,
                hotkeys,
                merc_flags,
                merc_seed,
                merc_name_index,
                merc_hireling_id,
                merc_experience,
                preview_data,
            }))
        } else {
            let mut name = [0u8; 16];
            name.copy_from_slice(bs.read_bytes(16)?);
            let char_type = bs.read_u8()?;
            let char_title = bs.read_u8()?;
            let num_stats_num_skills = bs.read_u16()?;
            let char_class = CharClass::from(bs.read_u8()?);
            let padding1 = bs.read_u16()?;
            let char_level = bs.read_u8()?;
            let create_time = bs.read_u32()?;
            let dw_time = bs.read_u32()?;
            let play_time = bs.read_u32()?;
            let hotkeys = HotkeysAndAppearance::read(bs)?;
            let merc_flags_low = bs.read_u16()?;
            let merc_dead = bs.read_u8()?;
            let merc_flags_high = bs.read_u8()?;
            let merc_control = bs.read_u32()?;
            let merc_name = bs.read_u16()?;
            let merc_type = bs.read_u16()?;
            let merc_exp = bs.read_u32()?;
            let preview_prefix = bs.read_bytes(0x4C)?.to_vec();
            let name_ptr = bs.read_bytes(0x40)?.to_vec();
            let preview_suffix = bs.read_u32()?;
            HeaderVariant::Common(Box::new(CommonHeader {
                name,
                char_type,
                char_title,
                num_stats_num_skills,
                char_class,
                padding1,
                char_level,
                create_time,
                dw_time,
                play_time,
                hotkeys,
                merc_flags_low,
                merc_dead,
                merc_flags_high,
                merc_control,
                merc_name,
                merc_type,
                merc_exp,
                preview_prefix,
                name_ptr,
                preview_suffix,
            }))
        };

        let quests = QuestInfo::read(bs)?;
        let waypoints = Waypoints::read(bs)?;
        let npc = bs.read_bytes(0x34)?.to_vec();
        let player_stats = PlayerStats::read(bs)?;
        let skills = CharSkills::read(bs)?;
        let item_list = ItemList::read(bs, version, vd)?;
        let corpse = Corpse::read(bs, version, vd)?;

        let is_exp = header_is_expansion(version, &header, &quests);
        let has_merc = header_has_mercenary(version, &header);

        let (mercenary, golem) = if is_exp {
            let m = Mercenary::read(bs, has_merc, version, vd)?;
            let g = Golem::read(bs, version, vd)?;
            (m, g)
        } else {
            (Mercenary::default(), Golem::default())
        };

        let demon = if version.is_d2r_3x() && header_game_version(&header) >= 3 {
            Demon::read(bs)?
        } else {
            Demon::default()
        };

        bs.align_byte();

        Ok(Self {
            magic,
            version,
            size,
            crc,
            weapon_set,
            header,
            quests,
            waypoints,
            npc,
            player_stats,
            skills,
            item_list,
            corpse,
            mercenary,
            golem,
            demon,
        })
    }

    /// Serialize this [`D2SStruct`] back to `.d2s` bytes (preserving stored size/CRC fields).
    pub fn to_bytes(&self, game_data: &GameData) -> Result<Vec<u8>, SaveError> {
        let cap = (self.size as usize).min(1024 * 1024);
        let mut bs = OBitStream::with_capacity(cap);
        self.write(&mut bs, game_data)?;
        Ok(bs.into_bytes())
    }

    /// Serialize this [`D2SStruct`] to an [`OBitStream`].
    pub fn write(&self, bs: &mut OBitStream, game_data: &GameData) -> Result<(), SaveError> {
        let vd = game_data.for_version(self.version);
        bs.write_u32(self.magic);
        bs.write_u32(self.version.raw());
        bs.write_u32(self.size);
        bs.write_u32(self.crc);
        bs.write_u32(self.weapon_set);

        match &self.header {
            HeaderVariant::V69(h) => {
                bs.write_u32(h.char_flags.bits());
                bs.write_u8(h.char_class.raw());
                bs.write_u8(h.num_stats);
                bs.write_u8(h.num_skills);
                bs.write_u8(h.char_level);
                bs.write_u32(h.create_time);
                bs.write_u32(h.last_save_time);
                bs.write_u32(h.play_time);
                h.hotkeys.write(bs);
                bs.write_u32(h.merc_flags);
                bs.write_u32(h.merc_seed);
                bs.write_u16(h.merc_name_index);
                bs.write_u16(h.merc_hireling_id);
                bs.write_u32(h.merc_experience);
                write_padded_bytes(bs, 228, &h.preview_data);
            }
            HeaderVariant::Common(h) => {
                bs.write_bytes(&h.name);
                bs.write_u8(h.char_type);
                bs.write_u8(h.char_title);
                bs.write_u16(h.num_stats_num_skills);
                bs.write_u8(h.char_class.raw());
                bs.write_u16(h.padding1);
                bs.write_u8(h.char_level);
                bs.write_u32(h.create_time);
                bs.write_u32(h.dw_time);
                bs.write_u32(h.play_time);
                h.hotkeys.write(bs);
                bs.write_u16(h.merc_flags_low);
                bs.write_u8(h.merc_dead);
                bs.write_u8(h.merc_flags_high);
                bs.write_u32(h.merc_control);
                bs.write_u16(h.merc_name);
                bs.write_u16(h.merc_type);
                bs.write_u32(h.merc_exp);
                write_padded_bytes(bs, 0x4C, &h.preview_prefix);
                write_padded_bytes(bs, 0x40, &h.name_ptr);
                bs.write_u32(h.preview_suffix);
            }
        }

        self.quests.write(bs);
        self.waypoints.write(bs);
        write_padded_bytes(bs, 0x34, &self.npc);
        self.player_stats.write(bs)?;
        self.skills.write(bs);
        self.item_list.write(bs, self.version, vd)?;
        self.corpse.write(bs, self.version, vd)?;

        if self.is_expansion() {
            self.mercenary
                .write(bs, self.has_mercenary(), self.version, vd)?;
            self.golem.write(bs, self.version, vd)?;
        }

        if self.version.is_d2r_3x() && self.game_version() >= 3 {
            self.demon.write(bs);
        }

        bs.align_byte();
        Ok(())
    }

    // --- Unified accessors across header variants ---

    #[must_use]
    pub fn char_flags(&self) -> CharStatus {
        match &self.header {
            HeaderVariant::V69(h) => h.char_flags,
            HeaderVariant::Common(h) => CharStatus::from_bits_retain(u32::from(h.char_type)),
        }
    }

    #[must_use]
    pub fn char_class(&self) -> CharClass {
        match &self.header {
            HeaderVariant::V69(h) => h.char_class,
            HeaderVariant::Common(h) => h.char_class,
        }
    }

    #[must_use]
    pub fn char_level(&self) -> u8 {
        match &self.header {
            HeaderVariant::V69(h) => h.char_level,
            HeaderVariant::Common(h) => h.char_level,
        }
    }

    #[must_use]
    pub fn char_title(&self) -> u8 {
        match &self.header {
            HeaderVariant::V69(h) => ((h.char_flags.bits() >> 8) & 0x1F) as u8,
            HeaderVariant::Common(h) => h.char_title,
        }
    }

    #[must_use]
    pub fn char_title_name(&self) -> Cow<'static, str> {
        let title = self.char_title();
        if title == 0 {
            return Cow::Borrowed("None");
        }
        if title >= 0xF {
            let is_female = matches!(
                self.char_class(),
                CharClass::Amazon | CharClass::Sorceress | CharClass::Assassin
            );
            return Cow::Borrowed(if is_female { "Matriarch" } else { "Patriarch" });
        }
        if title >= 0xA {
            return Cow::Borrowed("Champion");
        }
        if title >= 5 {
            return Cow::Borrowed("Slayer");
        }
        Cow::Owned(format!("Unknown({title})"))
    }

    #[must_use]
    pub fn char_name(&self) -> Cow<'_, str> {
        let raw: &[u8] = match &self.header {
            HeaderVariant::V69(h) => h.preview_data.get(0x7C..0x7C + 96).unwrap_or(&[]),
            HeaderVariant::Common(h) => {
                if self.version.is_ptr24_and_above() {
                    &h.name_ptr
                } else {
                    &h.name
                }
            }
        };
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        let slice = &raw[..end];
        if self.version.is_ptr24_and_above() {
            String::from_utf8_lossy(slice)
        } else if let Ok(s) = std::str::from_utf8(slice)
            && s.is_ascii()
        {
            Cow::Borrowed(s)
        } else {
            Cow::Owned(
                slice
                    .iter()
                    .map(|&b| {
                        if b.is_ascii() {
                            char::from(b)
                        } else {
                            '\u{FFFD}'
                        }
                    })
                    .collect(),
            )
        }
    }

    #[must_use]
    pub fn last_save_time(&self) -> u32 {
        match &self.header {
            HeaderVariant::V69(h) => h.last_save_time,
            HeaderVariant::Common(h) => h.dw_time,
        }
    }

    #[must_use]
    pub fn game_version(&self) -> u8 {
        header_game_version(&self.header)
    }

    #[must_use]
    pub fn is_ladder(&self) -> bool {
        self.char_flags().contains(CharStatus::LADDER)
    }

    #[must_use]
    pub fn is_hardcore(&self) -> bool {
        self.char_flags().contains(CharStatus::HARDCORE)
    }

    #[must_use]
    pub fn is_died_before(&self) -> bool {
        self.char_flags().contains(CharStatus::DIED)
    }

    #[must_use]
    pub fn is_expansion(&self) -> bool {
        header_is_expansion(self.version, &self.header, &self.quests)
    }

    #[must_use]
    pub fn has_mercenary(&self) -> bool {
        header_has_mercenary(self.version, &self.header)
    }

    #[must_use]
    pub fn merc_name_id(&self) -> u16 {
        match &self.header {
            HeaderVariant::V69(h) => h.merc_name_index,
            HeaderVariant::Common(h) => h.merc_name,
        }
    }

    #[must_use]
    pub fn merc_type_id(&self) -> u16 {
        match &self.header {
            HeaderVariant::V69(h) => h.merc_hireling_id,
            HeaderVariant::Common(h) => h.merc_type,
        }
    }

    #[must_use]
    pub fn merc_experience(&self) -> u32 {
        match &self.header {
            HeaderVariant::V69(h) => h.merc_experience,
            HeaderVariant::Common(h) => h.merc_exp,
        }
    }

    #[must_use]
    pub fn merc_is_dead(&self) -> bool {
        match &self.header {
            HeaderVariant::V69(_) => false,
            HeaderVariant::Common(h) => h.merc_dead != 0,
        }
    }
}

fn header_game_version(header: &HeaderVariant) -> u8 {
    match header {
        HeaderVariant::V69(h) => h.preview_data.get(73).copied().unwrap_or(0),
        HeaderVariant::Common(_) => 0,
    }
}

fn header_is_expansion(version: SaveVersion, header: &HeaderVariant, quests: &QuestInfo) -> bool {
    if version.is_d2r_3x() {
        return header_game_version(header) > 1;
    }
    match header {
        HeaderVariant::V69(h) => h.char_flags.contains(CharStatus::EXPANSION),
        HeaderVariant::Common(h) => {
            CharStatus::from_bits_retain(u32::from(h.char_type)).contains(CharStatus::EXPANSION)
                || quests.acts >= 5
        }
    }
}

fn header_has_mercenary(version: SaveVersion, header: &HeaderVariant) -> bool {
    match header {
        HeaderVariant::V69(h) => {
            h.merc_seed != 0 || h.merc_name_index != 0 || h.merc_experience != 0
        }
        HeaderVariant::Common(h) => {
            if version.is_d2r() {
                h.merc_control != 0
            } else {
                h.merc_name > 0
            }
        }
    }
}

/// Compute the 32-bit Diablo II save-file checksum (treating bytes `0x0C..0x10` as zero).
#[must_use]
pub fn calculate_checksum(data: &[u8]) -> u32 {
    let mut checksum = 0u32;
    for (i, &byte) in data.iter().enumerate() {
        let b = if (0x0C..0x10).contains(&i) { 0 } else { byte };
        checksum = checksum.rotate_left(1).wrapping_add(u32::from(b));
    }
    checksum
}

/// Return a copy of `data` with its 32-bit checksum written at bytes `0x0C..0x10`.
#[must_use]
pub fn update_checksum(data: &[u8]) -> Vec<u8> {
    let mut out = data.to_vec();
    if out.len() >= 0x10 {
        let crc = calculate_checksum(&out);
        out[0x0C..0x10].copy_from_slice(&crc.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn all_d2s_fixtures_roundtrip_byte_for_byte() {
        let root = repo_root();
        let gd = GameData::load_from_dir(root.join("data")).unwrap();

        let fixtures = [
            "tests/fixtures/Sorc.d2s",
            "tests/fixtures/sork.d2s",
            "tests/fixtures/mule_unique.d2s",
            "tests/fixtures/paladin_snapshot/Pal.d2s",
            "tests/fixtures/paladin_snapshot/Sorc.d2s",
        ];

        for rel in fixtures {
            let path = root.join(rel);
            if !path.is_file() {
                continue;
            }
            let raw = fs::read(&path).unwrap();
            let parsed = D2SStruct::from_bytes(&raw, &gd)
                .unwrap_or_else(|e| panic!("failed to parse {rel}: {e}"));
            assert!(!parsed.char_name().is_empty(), "{rel} char_name empty");
            assert_eq!(
                calculate_checksum(&raw),
                parsed.crc,
                "{rel} checksum mismatch"
            );

            let reserialized = parsed
                .to_bytes(&gd)
                .unwrap_or_else(|e| panic!("failed to serialize {rel}: {e}"));
            assert_eq!(reserialized, raw, "{rel} did not round-trip byte-for-byte");
        }
    }

    #[test]
    fn malformed_and_truncated_d2s_return_errors_without_panicking() {
        let root = repo_root();
        let gd = GameData::load_from_dir(root.join("data")).unwrap();

        assert!(D2SStruct::from_bytes(&[], &gd).is_err());
        assert!(D2SStruct::from_bytes(b"NOPE_NOT_A_D2S_FILE_AT_ALL", &gd).is_err());

        let raw = fs::read(root.join("tests/fixtures/Sorc.d2s")).unwrap();
        for &cut in &[4usize, 16, 64, 256, 512] {
            assert!(
                D2SStruct::from_bytes(&raw[..cut], &gd).is_err(),
                "expected error for Sorc.d2s truncated to {cut} bytes"
            );
        }
        // Truncation inside item list / trailing sections must never panic.
        let _ = D2SStruct::from_bytes(&raw[..raw.len() / 2], &gd);

        // update_checksum recalculates CRC after mutating a byte.
        let mut mutated = raw.clone();
        mutated[0x20] ^= 0xFF;
        assert_ne!(calculate_checksum(&mutated), calculate_checksum(&raw));
        let fixed = update_checksum(&mutated);
        let stored_crc = u32::from_le_bytes(fixed[0x0C..0x10].try_into().unwrap());
        assert_eq!(stored_crc, calculate_checksum(&fixed));
    }
}
