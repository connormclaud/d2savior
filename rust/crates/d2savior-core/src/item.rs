//! Diablo II item and item-list data structures and bit-exact codecs.

use std::borrow::Cow;
use std::collections::HashMap;

use bitflags::bitflags;

use crate::bit_io::{CharBits, decode_utf8_or_latin1, read_opt_bits, write_opt_bits};
use crate::constants::{is_gem_code, is_material_code, is_rune_code};
use crate::ear::Ear;
use crate::enums::{EquipSlot, ITEM_LIST_MAGIC, ItemLocation, ItemQuality, StatId, StoredIn};
use crate::huffman::HuffmanCodec;
use crate::ibitstream::{BitStreamError, IBitStream};
use crate::item_name::{GoldQuantity, LongName};
use crate::models::{ItemCode, ItemMetaData, VersionData};
use crate::obitstream::OBitStream;
use crate::property_list::{ParsedProperty, PropertyList};
use crate::resolver::GameDataResolver;
use crate::versions::SaveVersion;

bitflags! {
    /// 32-bit item flags word shared across Classic/LoD and D2R item headers.
    ///
    /// Constructed via [`ItemFlags::from_bits_retain`] so any reserved or unknown bits
    /// round-trip losslessly.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub struct ItemFlags: u32 {
        const QUEST             = 0x0000_0001;
        const IDENTIFIED        = 0x0000_0010;
        const HAS_QUANTITY      = 0x0000_0020;
        const DISABLED          = 0x0000_0100;
        const SOCKETED          = 0x0000_0800;
        const NO_SELL           = 0x0000_1000;
        const NEW               = 0x0000_2000;
        const BAD_EQUIPPED      = 0x0000_4000;
        const NAMED             = 0x0000_8000;
        const EAR               = 0x0001_0000;
        const NEWBIE            = 0x0002_0000;
        const SIMPLE            = 0x0020_0000;
        const ETHEREAL          = 0x0040_0000;
        const JUST_SAVED        = 0x0080_0000;
        const PERSONALIZED      = 0x0100_0000;
        const LOW_QUALITY       = 0x0200_0000;
        const RUNEWORD          = 0x0400_0000;
        const CHRONICLE         = 0x1000_0000;
        const CHRONICLE_COMPACT = 0x2000_0000;
    }
}

impl ItemFlags {
    /// Human-readable flag labels matching `d2savior`'s item detail formatter.
    #[must_use]
    pub fn labels(self) -> Vec<&'static str> {
        const TABLE: [(ItemFlags, &str); 14] = [
            (ItemFlags::IDENTIFIED, "Identified"),
            (ItemFlags::SOCKETED, "Socketed"),
            (ItemFlags::ETHEREAL, "Ethereal"),
            (ItemFlags::RUNEWORD, "RuneWord"),
            (ItemFlags::PERSONALIZED, "Personalized"),
            (ItemFlags::QUEST, "Quest"),
            (ItemFlags::NO_SELL, "NoSell"),
            (ItemFlags::NAMED, "Named"),
            (ItemFlags::JUST_SAVED, "JustSaved"),
            (ItemFlags::LOW_QUALITY, "LowQuality"),
            (ItemFlags::DISABLED, "Broken"),
            (ItemFlags::NEW, "InStore"),
            (ItemFlags::BAD_EQUIPPED, "NoEquip"),
            (ItemFlags::NEWBIE, "StarterItem"),
        ];
        TABLE
            .into_iter()
            .filter_map(|(flag, label)| self.contains(flag).then_some(label))
            .collect()
    }
}

/// Quality-specific extended payload inside [`ExtItemInfo`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QualityData {
    None,
    LowQuality(u8),
    Charm(u16),
    BodyPart(u16),
    ScrollOrBook(u8),
    HighQuality(u8),
    Magic { prefix: u16, suffix: u16 },
    Set(u16),
    Rare(LongName),
    Unique(u16),
    Crafted(LongName),
}

/// Extended item fields present on non-simple items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtItemInfo {
    pub gems: u8,
    pub guid: u32,
    pub drop_level: u8,
    pub quality: ItemQuality,
    pub var_gfx: Option<u8>,
    pub item_class: Option<u16>,
    pub quality_data: QualityData,
    pub rune_id: Option<u16>,
    pub person_name: Vec<u8>,
    pub monster_id: Option<u16>,
    pub spell_id: Option<u8>,
}

impl ExtItemInfo {
    /// Decode personalized name bytes as UTF-8 with Latin-1 fallback.
    #[must_use]
    pub fn personalized_name(&self) -> Cow<'_, str> {
        decode_utf8_or_latin1(&self.person_name)
    }

    /// Return the set item ID if this is a Set item.
    #[must_use]
    pub const fn set_id(&self) -> Option<u16> {
        match self.quality_data {
            QualityData::Set(id) => Some(id),
            _ => None,
        }
    }

    /// Return the unique item ID if this is a Unique item.
    #[must_use]
    pub const fn unique_id(&self) -> Option<u16> {
        match self.quality_data {
            QualityData::Unique(id) => Some(id),
            _ => None,
        }
    }

    /// Return the runeword ID if present (or 0).
    #[must_use]
    pub const fn rune_word_id(&self) -> u16 {
        match self.rune_id {
            Some(id) => id,
            None => 0,
        }
    }

    fn read(
        bs: &mut IBitStream<'_>,
        version: SaveVersion,
        meta: Option<&ItemMetaData>,
        is_runeword: bool,
        is_personalized: bool,
    ) -> Result<Self, BitStreamError> {
        let gems = bs.read_bits(3)? as u8;
        let guid = bs.read_u32()?;
        let drop_level = bs.read_bits(7)? as u8;
        let quality = ItemQuality::from(bs.read_bits(4)? as u8);
        let var_gfx = read_opt_bits(bs, 3)?.map(|v| v as u8);
        let item_class = read_opt_bits(bs, 11)?.map(|v| v as u16);

        let quality_data = match quality {
            ItemQuality::Low => QualityData::LowQuality(bs.read_bits(3)? as u8),
            ItemQuality::Normal if meta.is_some_and(|m| m.is_charm) => {
                QualityData::Charm(bs.read_bits(12)? as u16)
            }
            ItemQuality::Normal
                if meta.is_some_and(|m| m.is_body_part && !m.is_player_body_part) =>
            {
                QualityData::BodyPart(bs.read_bits(10)? as u16)
            }
            ItemQuality::Normal if meta.is_some_and(|m| m.is_scroll_or_book) => {
                QualityData::ScrollOrBook(bs.read_bits(5)? as u8)
            }
            ItemQuality::High => QualityData::HighQuality(bs.read_bits(3)? as u8),
            ItemQuality::Magic => QualityData::Magic {
                prefix: bs.read_bits(11)? as u16,
                suffix: bs.read_bits(11)? as u16,
            },
            ItemQuality::Set => QualityData::Set(bs.read_bits(12)? as u16),
            ItemQuality::Rare => QualityData::Rare(LongName::read(bs)?),
            ItemQuality::Unique => QualityData::Unique(bs.read_bits(12)? as u16),
            ItemQuality::Crafted => QualityData::Crafted(LongName::read(bs)?),
            _ => QualityData::None,
        };

        let rune_id = if is_runeword {
            Some(bs.read_u16()?)
        } else {
            None
        };

        let mut person_name = Vec::new();
        if is_personalized {
            let bits = if version.is_ptr24_and_above() {
                CharBits::Bits8
            } else {
                CharBits::Bits7
            }
            .as_usize();
            for _ in 0..16 {
                let c = bs.read_bits(bits)? as u8;
                if c == 0 {
                    break;
                }
                person_name.push(c);
            }
        }

        let (monster_id, spell_id) = if meta.is_some_and(|m| m.has_monster_id) {
            (Some(bs.read_bits(10)? as u16), None)
        } else if meta.is_some_and(|m| m.spell_id > 0) {
            (None, Some(bs.read_bits(5)? as u8))
        } else {
            (None, None)
        };

        Ok(Self {
            gems,
            guid,
            drop_level,
            quality,
            var_gfx,
            item_class,
            quality_data,
            rune_id,
            person_name,
            monster_id,
            spell_id,
        })
    }

    fn write(
        &self,
        bs: &mut OBitStream,
        version: SaveVersion,
        meta: Option<&ItemMetaData>,
        is_runeword: bool,
        is_personalized: bool,
    ) -> Result<(), BitStreamError> {
        bs.write_bits(3, u64::from(self.gems))?;
        bs.write_u32(self.guid);
        bs.write_bits(7, u64::from(self.drop_level))?;
        bs.write_bits(4, u64::from(self.quality.raw()))?;
        write_opt_bits(bs, 3, self.var_gfx.map(u64::from))?;
        write_opt_bits(bs, 11, self.item_class.map(u64::from))?;

        match (&self.quality, &self.quality_data) {
            (ItemQuality::Low, QualityData::LowQuality(v)) => bs.write_bits(3, u64::from(*v))?,
            (ItemQuality::Low, _) => bs.write_bits(3, 0)?,
            (ItemQuality::Normal, QualityData::Charm(v)) if meta.is_some_and(|m| m.is_charm) => {
                bs.write_bits(12, u64::from(*v))?;
            }
            (ItemQuality::Normal, _) if meta.is_some_and(|m| m.is_charm) => {
                bs.write_bits(12, 0)?;
            }
            (ItemQuality::Normal, QualityData::BodyPart(v))
                if meta.is_some_and(|m| m.is_body_part && !m.is_player_body_part) =>
            {
                bs.write_bits(10, u64::from(*v))?;
            }
            (ItemQuality::Normal, _)
                if meta.is_some_and(|m| m.is_body_part && !m.is_player_body_part) =>
            {
                bs.write_bits(10, 0)?;
            }
            (ItemQuality::Normal, QualityData::ScrollOrBook(v))
                if meta.is_some_and(|m| m.is_scroll_or_book) =>
            {
                bs.write_bits(5, u64::from(*v))?;
            }
            (ItemQuality::Normal, _) if meta.is_some_and(|m| m.is_scroll_or_book) => {
                bs.write_bits(5, 0)?;
            }
            (ItemQuality::High, QualityData::HighQuality(v)) => {
                bs.write_bits(3, u64::from(*v))?;
            }
            (ItemQuality::High, _) => bs.write_bits(3, 0)?,
            (ItemQuality::Magic, QualityData::Magic { prefix, suffix }) => {
                bs.write_bits(11, u64::from(*prefix))?;
                bs.write_bits(11, u64::from(*suffix))?;
            }
            (ItemQuality::Magic, _) => {
                bs.write_bits(11, 0)?;
                bs.write_bits(11, 0)?;
            }
            (ItemQuality::Set, QualityData::Set(v)) => bs.write_bits(12, u64::from(*v))?,
            (ItemQuality::Set, _) => bs.write_bits(12, 0)?,
            (ItemQuality::Rare, QualityData::Rare(ln)) => ln.write(bs)?,
            (ItemQuality::Rare, _) => LongName::default().write(bs)?,
            (ItemQuality::Unique, QualityData::Unique(v)) => bs.write_bits(12, u64::from(*v))?,
            (ItemQuality::Unique, _) => bs.write_bits(12, 0)?,
            (ItemQuality::Crafted, QualityData::Crafted(ln)) => ln.write(bs)?,
            (ItemQuality::Crafted, _) => LongName::default().write(bs)?,
            _ => {}
        }

        if is_runeword {
            bs.write_u16(self.rune_id.unwrap_or(0));
        }
        if is_personalized {
            let bits = if version.is_ptr24_and_above() {
                CharBits::Bits8
            } else {
                CharBits::Bits7
            }
            .as_usize();
            for &b in &self.person_name {
                bs.write_bits(bits, u64::from(b))?;
            }
            bs.write_bits(bits, 0)?;
        }

        if meta.is_some_and(|m| m.has_monster_id) {
            bs.write_bits(10, u64::from(self.monster_id.unwrap_or(0)))?;
        } else if meta.is_some_and(|m| m.spell_id > 0) {
            bs.write_bits(5, u64::from(self.spell_id.unwrap_or(0)))?;
        }

        Ok(())
    }
}

fn stat_save_bits(
    data: &VersionData,
    stat_id: StatId,
    default: usize,
    use_stat_cost: bool,
) -> usize {
    if !use_stat_cost {
        return default;
    }
    data.get_stat(stat_id)
        .map_or(default, |s| usize::from(s.save_bits))
}

/// Armor/weapon/stackable stats and magical property lists for non-simple items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeSpecificInfo {
    pub defence: Option<u32>,
    pub max_durability: Option<u32>,
    pub current_durability: Option<u32>,
    pub sockets_count: Option<u8>,
    pub quantity: Option<u16>,
    pub property_list: PropertyList,
    pub set_properties: [Option<PropertyList>; 5],
    pub runeword_property_list: Option<PropertyList>,
}

struct TypeSpecificCtx<'a> {
    version: SaveVersion,
    meta: Option<&'a ItemMetaData>,
    flags: ItemFlags,
    is_set: bool,
    data: &'a VersionData,
}

impl TypeSpecificInfo {
    /// Return `(base_sockets, bonus_stat_sockets)`.
    #[must_use]
    pub fn sockets(&self) -> (u8, i64) {
        let base = self.sockets_count.map_or(0, |s| s.max(1));
        (base, self.property_list.ext_sockets())
    }

    /// Return effective total socket count capped at 7.
    #[must_use]
    pub fn total_sockets(&self) -> u8 {
        let (base, ext) = self.sockets();
        (i64::from(base) + ext).clamp(0, 7) as u8
    }

    /// Return adjusted base defense (`raw_defence - save_add`), or 0 if not armor.
    #[must_use]
    pub fn defence_value(&self, data: &VersionData) -> i32 {
        let Some(raw) = self.defence else {
            return 0;
        };
        let save_add = data
            .get_stat(StatId::ARMOR_CLASS)
            .map_or(10, |s| s.save_add);
        (raw as i32) - save_add
    }

    /// Return `true` if `max_durability == Some(0)` or `INDESTRUCTIBLE` stat is present.
    #[must_use]
    pub fn is_indestructible(&self) -> bool {
        self.max_durability == Some(0) || self.property_list.is_indestructible()
    }

    fn read(bs: &mut IBitStream<'_>, ctx: &TypeSpecificCtx<'_>) -> Result<Self, BitStreamError> {
        let version = ctx.version;
        let meta = ctx.meta;
        let data = ctx.data;
        let is_socketed = ctx.flags.contains(ItemFlags::SOCKETED);
        let is_set = ctx.is_set;
        let is_runeword = ctx.flags.contains(ItemFlags::RUNEWORD);
        let use_stat_cost = version.is_d2r();
        let defence = if meta.is_some_and(|m| m.has_def) {
            let bits = stat_save_bits(data, StatId::ARMOR_CLASS, 11, use_stat_cost);
            Some(bs.read_bits(bits)? as u32)
        } else {
            None
        };

        let (max_durability, current_durability) = if meta.is_some_and(|m| m.has_dur) {
            let max_bits = stat_save_bits(data, StatId(73), 8, use_stat_cost);
            let cur_bits = stat_save_bits(data, StatId(72), 9, use_stat_cost);
            let max_d = bs.read_bits(max_bits)? as u32;
            let cur_d = if max_d > 0 {
                Some(bs.read_bits(cur_bits)? as u32)
            } else {
                None
            };
            (Some(max_d), cur_d)
        } else {
            (None, None)
        };

        let is_stacked = meta.is_some_and(|m| m.is_stacked);
        let (quantity, sockets_count) = if use_stat_cost {
            let qty = if version.is_d2r_3x() {
                read_opt_bits(bs, 9)?.map(|v| v as u16)
            } else if is_stacked {
                Some(bs.read_bits(9)? as u16)
            } else {
                None
            };
            let socks = if is_socketed {
                let bits = stat_save_bits(data, StatId::NUM_SOCKETS, 3, true);
                Some(bs.read_bits(bits)? as u8)
            } else {
                None
            };
            (qty, socks)
        } else {
            let socks = if is_socketed {
                Some(bs.read_bits(4)? as u8)
            } else {
                None
            };
            let qty = if is_stacked {
                Some(bs.read_bits(9)? as u16)
            } else {
                None
            };
            (qty, socks)
        };

        let mut set_flags = [false; 5];
        if is_set {
            for flag in &mut set_flags {
                *flag = bs.read_bool()?;
            }
        }

        let property_list = PropertyList::read(bs, version, data)?;

        let mut set_properties: [Option<PropertyList>; 5] = [None, None, None, None, None];
        if is_set {
            for (slot, &has_prop) in set_properties.iter_mut().zip(set_flags.iter()) {
                if has_prop {
                    *slot = Some(PropertyList::read(bs, version, data)?);
                }
            }
        }

        let runeword_property_list = if is_runeword {
            Some(PropertyList::read(bs, version, data)?)
        } else {
            None
        };

        Ok(Self {
            defence,
            max_durability,
            current_durability,
            sockets_count,
            quantity,
            property_list,
            set_properties,
            runeword_property_list,
        })
    }

    fn write(&self, bs: &mut OBitStream, ctx: &TypeSpecificCtx<'_>) -> Result<(), BitStreamError> {
        let version = ctx.version;
        let meta = ctx.meta;
        let data = ctx.data;
        let is_socketed = ctx.flags.contains(ItemFlags::SOCKETED);
        let is_set = ctx.is_set;
        let is_runeword = ctx.flags.contains(ItemFlags::RUNEWORD);
        let use_stat_cost = version.is_d2r();
        if meta.is_some_and(|m| m.has_def) {
            let bits = stat_save_bits(data, StatId::ARMOR_CLASS, 11, use_stat_cost);
            bs.write_bits(bits, u64::from(self.defence.unwrap_or(0)))?;
        }
        if meta.is_some_and(|m| m.has_dur) {
            let max_bits = stat_save_bits(data, StatId(73), 8, use_stat_cost);
            let cur_bits = stat_save_bits(data, StatId(72), 9, use_stat_cost);
            let max_d = self.max_durability.unwrap_or(0);
            bs.write_bits(max_bits, u64::from(max_d))?;
            if max_d > 0 {
                bs.write_bits(cur_bits, u64::from(self.current_durability.unwrap_or(0)))?;
            }
        }

        let is_stacked = meta.is_some_and(|m| m.is_stacked);
        let write_qty = |bs: &mut OBitStream| -> Result<(), BitStreamError> {
            if version.is_d2r_3x() {
                write_opt_bits(bs, 9, self.quantity.map(u64::from))
            } else if is_stacked {
                bs.write_bits(9, u64::from(self.quantity.unwrap_or(0)))
            } else {
                Ok(())
            }
        };
        let write_socks = |bs: &mut OBitStream| -> Result<(), BitStreamError> {
            if is_socketed {
                let bits = if use_stat_cost {
                    stat_save_bits(data, StatId::NUM_SOCKETS, 3, true)
                } else {
                    4
                };
                bs.write_bits(bits, u64::from(self.sockets_count.unwrap_or(1)))?;
            }
            Ok(())
        };

        if use_stat_cost {
            write_qty(bs)?;
            write_socks(bs)?;
        } else {
            write_socks(bs)?;
            write_qty(bs)?;
        }

        if is_set {
            for slot in &self.set_properties {
                bs.write_bool(slot.is_some());
            }
        }

        self.property_list.write(bs, version, data)?;

        if is_set {
            for slot in self.set_properties.iter().flatten() {
                slot.write(bs, version, data)?;
            }
        }

        if is_runeword {
            if let Some(rw_props) = &self.runeword_property_list {
                rw_props.write(bs, version, data)?;
            } else {
                PropertyList::new(version).write(bs, version, data)?;
            }
        }

        Ok(())
    }
}

/// D2R 3.x Chronicle item metadata payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChronicleData {
    Compact {
        id: u16,
        data: u64,
    },
    Full {
        id: u16,
        header: u32,
        entries: Vec<u64>,
    },
}

/// Non-ear item payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemInfo {
    pub code: ItemCode,
    pub ext_info: Option<ExtItemInfo>,
    pub gold: Option<GoldQuantity>,
    pub has_rand: bool,
    pub timestamp_flag: Vec<u32>,
    pub realm_data: Vec<u32>,
    pub stash_stack_size: Option<u8>,
    pub quest_difficulty: i64,
    pub type_specific_info: Option<TypeSpecificInfo>,
}

impl ItemInfo {
    #[must_use]
    pub fn is_gold(&self) -> bool {
        self.code == ItemCode::from_bytes(*b"gld ")
    }

    #[must_use]
    pub fn is_box(&self) -> bool {
        self.code == ItemCode::from_bytes(*b"box ")
    }

    #[must_use]
    pub fn is_set(&self) -> bool {
        self.ext_info
            .as_ref()
            .is_some_and(|ext| ext.quality == ItemQuality::Set)
    }

    #[must_use]
    pub fn is_stackable_for_stash(&self) -> bool {
        is_rune_code(self.code) || is_gem_code(self.code) || is_material_code(self.code)
    }
}

/// Mutually exclusive payload of a [`D2Item`]: either a PvP [`Ear`] or standard [`ItemInfo`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemPayload {
    Ear(Ear),
    Item(Box<ItemInfo>),
}

/// A parsed Diablo II item (character inventory, equipped, stash, mercenary, or socketed gem/rune).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct D2Item {
    pub version: SaveVersion,
    pub flags: ItemFlags,
    pub item_version: u16,
    pub location: ItemLocation,
    pub position: u8,
    pub column: u16,
    pub row: u16,
    pub stored_in: StoredIn,
    pub payload: ItemPayload,
    pub chronicle: Option<ChronicleData>,
    pub gem_items: Vec<D2Item>,
}

impl D2Item {
    /// Return the 4-byte padded [`ItemCode`] (or `b"ear "` for ears).
    #[must_use]
    pub fn code(&self) -> ItemCode {
        match &self.payload {
            ItemPayload::Ear(_) => ItemCode::from_bytes(*b"ear "),
            ItemPayload::Item(info) => info.code,
        }
    }

    /// Return the trimmed ASCII item code string (e.g. `"uap"`, `"rin"`, `"ear"`).
    #[must_use]
    pub fn code_str(&self) -> Cow<'_, str> {
        match &self.payload {
            ItemPayload::Ear(_) => Cow::Borrowed("ear"),
            ItemPayload::Item(info) => info.code.trimmed(),
        }
    }

    /// Borrow the [`ItemInfo`] payload if this is not an ear.
    #[must_use]
    pub fn item_info(&self) -> Option<&ItemInfo> {
        match &self.payload {
            ItemPayload::Item(info) => Some(info.as_ref()),
            ItemPayload::Ear(_) => None,
        }
    }

    /// Borrow the [`ExtItemInfo`] if present.
    #[must_use]
    pub fn ext_info(&self) -> Option<&ExtItemInfo> {
        self.item_info()?.ext_info.as_ref()
    }

    /// Borrow the [`TypeSpecificInfo`] if present.
    #[must_use]
    pub fn type_specific_info(&self) -> Option<&TypeSpecificInfo> {
        self.item_info()?.type_specific_info.as_ref()
    }

    /// Return the currency stash stack size (0 if absent).
    #[must_use]
    pub fn stash_stack_size(&self) -> u8 {
        self.item_info()
            .and_then(|info| info.stash_stack_size)
            .unwrap_or(0)
    }

    /// Return the effective [`ItemQuality`] (resolving simple/ear items using `data`).
    #[must_use]
    pub fn quality(&self, data: Option<&VersionData>) -> ItemQuality {
        if self.flags.contains(ItemFlags::EAR) || self.flags.contains(ItemFlags::SIMPLE) {
            if let Some(d) = data
                && d.get_item_meta(self.code()).is_some_and(|m| m.is_unique)
            {
                return ItemQuality::Unique;
            }
            return ItemQuality::Normal;
        }
        self.ext_info()
            .map_or(ItemQuality::Normal, |ext| ext.quality)
    }

    #[must_use]
    pub fn is_identified(&self) -> bool {
        self.flags.contains(ItemFlags::IDENTIFIED)
    }

    #[must_use]
    pub fn is_socketed(&self) -> bool {
        self.flags.contains(ItemFlags::SOCKETED)
    }

    #[must_use]
    pub fn is_ethereal(&self) -> bool {
        self.flags.contains(ItemFlags::ETHEREAL)
    }

    #[must_use]
    pub fn is_runeword(&self) -> bool {
        self.flags.contains(ItemFlags::RUNEWORD)
    }

    #[must_use]
    pub fn is_personalized(&self) -> bool {
        self.flags.contains(ItemFlags::PERSONALIZED)
    }

    #[must_use]
    pub fn is_simple(&self) -> bool {
        self.flags.contains(ItemFlags::SIMPLE)
    }

    #[must_use]
    pub fn is_ear(&self) -> bool {
        self.flags.contains(ItemFlags::EAR)
    }

    #[must_use]
    pub fn is_set(&self) -> bool {
        self.item_info().is_some_and(ItemInfo::is_set)
    }

    #[must_use]
    pub fn rune_word_id(&self) -> u16 {
        if self.is_runeword() {
            self.ext_info().map_or(0, ExtItemInfo::rune_word_id)
        } else {
            0
        }
    }

    #[must_use]
    pub fn gems_count(&self) -> u8 {
        self.ext_info().map_or(0, |ext| ext.gems)
    }

    #[must_use]
    pub fn sockets(&self) -> u8 {
        if self.is_socketed() {
            self.type_specific_info()
                .map_or(0, TypeSpecificInfo::total_sockets)
        } else {
            0
        }
    }

    /// Return parsed properties granted by `socket_item` when socketed into `self`.
    #[must_use]
    pub fn socket_properties(
        &self,
        socket_item: &D2Item,
        resolver: &GameDataResolver<'_>,
    ) -> Vec<ParsedProperty> {
        if let Some(tp) = socket_item.type_specific_info() {
            let props = tp
                .property_list
                .parsed_properties_for(resolver.version(), resolver.data());
            if !props.is_empty() {
                return props;
            }
        }
        let parent_code = self.code_str();
        let gem_code = socket_item.code_str();
        resolver.get_socket_properties_for_code(Some(parent_code.as_ref()), gem_code.as_ref())
    }

    /// Deserialize a [`D2Item`] from `bs` for `version`.
    pub fn read(
        bs: &mut IBitStream<'_>,
        version: SaveVersion,
        read_magic: bool,
        data: &VersionData,
    ) -> Result<Self, BitStreamError> {
        let item_version_hdr = if read_magic {
            bs.align_byte();
            let magic = bs.read_u16()?;
            if magic != ITEM_LIST_MAGIC {
                bs.seek_back_bytes(2)?;
            }
            let raw_ver = SaveVersion::new(bs.read_u32()?);
            if raw_ver.is_valid() {
                raw_ver
            } else {
                bs.seek_back_bytes(4)?;
                version
            }
        } else {
            version
        };

        if item_version_hdr.is_d2r() {
            Self::read_d2r(bs, item_version_hdr, data)
        } else {
            Self::read_classic(bs, item_version_hdr, data)
        }
    }

    /// Serialize this [`D2Item`] to `bs` for `version`.
    pub fn write(
        &self,
        bs: &mut OBitStream,
        version: SaveVersion,
        write_magic: bool,
        data: &VersionData,
    ) -> Result<(), BitStreamError> {
        let out_ver = if self.version.is_valid() {
            self.version
        } else {
            version
        };
        if write_magic {
            bs.align_byte();
            bs.write_u16(ITEM_LIST_MAGIC);
            bs.write_u32(out_ver.raw());
        }
        if out_ver.is_d2r() {
            self.write_d2r(bs, out_ver, data)
        } else {
            self.write_classic(bs, out_ver, data)
        }
    }

    fn read_d2r(
        bs: &mut IBitStream<'_>,
        version: SaveVersion,
        data: &VersionData,
    ) -> Result<Self, BitStreamError> {
        let flags = ItemFlags::from_bits_retain(bs.read_u32()?);
        let hf = bs.read_bool()?;
        let vv = bs.read_bits(2)? as u16;
        let item_version = if hf { vv + 99 } else { vv };

        let loc_raw = bs.read_bits(3)? as u8;
        let location = ItemLocation::from(loc_raw);
        let (position, column, row, stored_in) = if loc_raw == 3 || loc_raw == 5 {
            let col = bs.read_u16()?;
            let r = bs.read_u16()?;
            (0, col, r, StoredIn::Inventory)
        } else {
            let pos = bs.read_bits(4)? as u8;
            let col = bs.read_bits(4)? as u16;
            let r = bs.read_bits(4)? as u16;
            let stored = StoredIn::from((bs.read_bits(3)? as u8).wrapping_sub(1));
            (pos, col, r, stored)
        };

        let mut chronicle = None;
        let payload = if flags.contains(ItemFlags::EAR) {
            ItemPayload::Ear(Ear::read(bs, version)?)
        } else {
            let code = HuffmanCodec::global().read_item_code(bs)?;
            let meta = data.get_item_meta(code);
            let mut info = ItemInfo {
                code,
                ext_info: None,
                gold: None,
                has_rand: false,
                timestamp_flag: Vec::new(),
                realm_data: Vec::new(),
                stash_stack_size: None,
                quest_difficulty: 0,
                type_specific_info: None,
            };

            if flags.contains(ItemFlags::SIMPLE) {
                read_compact_d2r(bs, version, &mut info, data)?;
            } else {
                chronicle = read_complete_d2r(bs, version, flags, meta.as_ref(), &mut info, data)?;
            }
            ItemPayload::Item(Box::new(info))
        };

        bs.align_byte();
        let gems_n = match &payload {
            ItemPayload::Item(info) => info.ext_info.as_ref().map_or(0, |e| e.gems),
            ItemPayload::Ear(_) => 0,
        };
        let mut gem_items = Vec::with_capacity(usize::from(gems_n));
        let gem_magic = version <= SaveVersion::LOD;
        for _ in 0..gems_n {
            gem_items.push(Self::read(bs, version, gem_magic, data)?);
        }

        Ok(Self {
            version,
            flags,
            item_version,
            location,
            position,
            column,
            row,
            stored_in,
            payload,
            chronicle,
            gem_items,
        })
    }

    fn write_d2r(
        &self,
        bs: &mut OBitStream,
        version: SaveVersion,
        data: &VersionData,
    ) -> Result<(), BitStreamError> {
        bs.write_u32(self.flags.bits());
        if self.item_version >= 99 {
            bs.write_bool(true);
            bs.write_bits(2, u64::from(self.item_version - 99))?;
        } else {
            bs.write_bool(false);
            bs.write_bits(2, u64::from(self.item_version))?;
        }

        let loc_raw = self.location.raw();
        bs.write_bits(3, u64::from(loc_raw))?;
        if loc_raw == 3 || loc_raw == 5 {
            bs.write_u16(self.column);
            bs.write_u16(self.row);
        } else {
            bs.write_bits(4, u64::from(self.position))?;
            bs.write_bits(4, u64::from(self.column))?;
            bs.write_bits(4, u64::from(self.row))?;
            bs.write_bits(3, u64::from(self.stored_in.raw().wrapping_add(1)))?;
        }

        match &self.payload {
            ItemPayload::Ear(ear) => ear.write(bs, version)?,
            ItemPayload::Item(info) => {
                HuffmanCodec::global().write_item_code(bs, info.code)?;
                let meta = data.get_item_meta(info.code);
                if self.flags.contains(ItemFlags::SIMPLE) {
                    write_compact_d2r(bs, version, info, data)?;
                } else {
                    write_complete_d2r(
                        bs,
                        version,
                        self.flags,
                        meta.as_ref(),
                        info,
                        self.chronicle.as_ref(),
                        data,
                    )?;
                }
            }
        }

        bs.align_byte();
        let gem_magic = version <= SaveVersion::LOD;
        for gem in &self.gem_items {
            gem.write(bs, version, gem_magic, data)?;
        }
        Ok(())
    }

    fn read_classic(
        bs: &mut IBitStream<'_>,
        version: SaveVersion,
        data: &VersionData,
    ) -> Result<Self, BitStreamError> {
        let flags = ItemFlags::from_bits_retain(bs.read_u32()?);
        let item_version = bs.read_bits(10)? as u16;
        let location = ItemLocation::from(bs.read_bits(3)? as u8);
        let position = bs.read_bits(4)? as u8;
        let column = bs.read_bits(4)? as u16;
        let row = bs.read_bits(4)? as u16;
        let stored_in = StoredIn::from(bs.read_bits(3)? as u8);

        let payload = if flags.contains(ItemFlags::EAR) {
            ItemPayload::Ear(Ear::read(bs, version)?)
        } else {
            let mut raw_code = [0u8; 4];
            for b in &mut raw_code {
                *b = bs.read_u8()?;
            }
            let code = ItemCode::from_bytes(raw_code);
            let meta = data.get_item_meta(code);
            let is_simple = flags.contains(ItemFlags::SIMPLE);
            let is_runeword = flags.contains(ItemFlags::RUNEWORD);
            let is_personalized = flags.contains(ItemFlags::PERSONALIZED);

            let ext_info = if !is_simple && meta.is_some() {
                Some(ExtItemInfo::read(
                    bs,
                    version,
                    meta.as_ref(),
                    is_runeword,
                    is_personalized,
                )?)
            } else {
                None
            };

            let gold = if code == ItemCode::from_bytes(*b"gld ") {
                Some(GoldQuantity::read(bs)?)
            } else {
                None
            };

            let has_rand = bs.read_bool()?;
            let mut timestamp_flag = Vec::new();
            if has_rand && !is_simple {
                for _ in 0..4 {
                    timestamp_flag.push(bs.read_u32()?);
                }
            }

            let is_set = ext_info
                .as_ref()
                .is_some_and(|e| e.quality == ItemQuality::Set);
            let type_specific_info = if !is_simple && meta.is_some() {
                let ctx = TypeSpecificCtx {
                    version,
                    meta: meta.as_ref(),
                    flags,
                    is_set,
                    data,
                };
                Some(TypeSpecificInfo::read(bs, &ctx)?)
            } else {
                None
            };

            ItemPayload::Item(Box::new(ItemInfo {
                code,
                ext_info,
                gold,
                has_rand,
                timestamp_flag,
                realm_data: Vec::new(),
                stash_stack_size: None,
                quest_difficulty: 0,
                type_specific_info,
            }))
        };

        bs.align_byte();
        let gems_n = match &payload {
            ItemPayload::Item(info) => info.ext_info.as_ref().map_or(0, |e| e.gems),
            ItemPayload::Ear(_) => 0,
        };
        let mut gem_items = Vec::with_capacity(usize::from(gems_n));
        for _ in 0..gems_n {
            gem_items.push(Self::read(bs, version, true, data)?);
        }

        Ok(Self {
            version,
            flags,
            item_version,
            location,
            position,
            column,
            row,
            stored_in,
            payload,
            chronicle: None,
            gem_items,
        })
    }

    fn write_classic(
        &self,
        bs: &mut OBitStream,
        version: SaveVersion,
        data: &VersionData,
    ) -> Result<(), BitStreamError> {
        bs.write_u32(self.flags.bits());
        bs.write_bits(10, u64::from(self.item_version))?;
        bs.write_bits(3, u64::from(self.location.raw()))?;
        bs.write_bits(4, u64::from(self.position))?;
        bs.write_bits(4, u64::from(self.column))?;
        bs.write_bits(4, u64::from(self.row))?;
        bs.write_bits(3, u64::from(self.stored_in.raw()))?;

        match &self.payload {
            ItemPayload::Ear(ear) => ear.write(bs, version)?,
            ItemPayload::Item(info) => {
                bs.write_bytes(info.code.as_bytes());
                let meta = data.get_item_meta(info.code);
                let is_simple = self.flags.contains(ItemFlags::SIMPLE);
                let is_runeword = self.flags.contains(ItemFlags::RUNEWORD);
                let is_personalized = self.flags.contains(ItemFlags::PERSONALIZED);

                if !is_simple && let Some(ext) = &info.ext_info {
                    ext.write(bs, version, meta.as_ref(), is_runeword, is_personalized)?;
                }
                if info.is_gold() {
                    info.gold.unwrap_or_default().write(bs)?;
                }
                let has_rand = info.has_rand || !info.timestamp_flag.is_empty();
                bs.write_bool(has_rand);
                if has_rand && !is_simple {
                    for &ts in &info.timestamp_flag {
                        bs.write_u32(ts);
                    }
                }
                if !is_simple && let Some(tp) = &info.type_specific_info {
                    let ctx = TypeSpecificCtx {
                        version,
                        meta: meta.as_ref(),
                        flags: self.flags,
                        is_set: info.is_set(),
                        data,
                    };
                    tp.write(bs, &ctx)?;
                }
            }
        }

        bs.align_byte();
        for gem in &self.gem_items {
            gem.write(bs, version, true, data)?;
        }
        Ok(())
    }
}

fn read_optional_realm_data(
    bs: &mut IBitStream<'_>,
    version: SaveVersion,
) -> Result<Vec<u32>, BitStreamError> {
    if bs.read_bool()? {
        let count = version.realm_data_word_count();
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            out.push(bs.read_u32()?);
        }
        Ok(out)
    } else {
        Ok(Vec::new())
    }
}

fn write_optional_realm_data(bs: &mut OBitStream, version: SaveVersion, realm_data: &[u32]) {
    if realm_data.is_empty() {
        bs.write_bool(false);
    } else {
        bs.write_bool(true);
        let count = version.realm_data_word_count();
        for i in 0..count {
            bs.write_u32(realm_data.get(i).copied().unwrap_or(0));
        }
    }
}

fn read_stash_stack_size(
    bs: &mut IBitStream<'_>,
    version: SaveVersion,
    info: &ItemInfo,
) -> Result<Option<u8>, BitStreamError> {
    if !version.is_d2r() || version <= SaveVersion::D2R_1X {
        return Ok(None);
    }
    if version <= SaveVersion::D2R_STASH_STACK_FLAG {
        if info.is_stackable_for_stash() {
            Ok(Some(bs.read_u8()?))
        } else {
            Ok(None)
        }
    } else if bs.read_bool()? {
        Ok(Some(bs.read_u8()?))
    } else {
        Ok(None)
    }
}

fn write_stash_stack_size(bs: &mut OBitStream, version: SaveVersion, info: &ItemInfo) {
    if !version.is_d2r() || version <= SaveVersion::D2R_1X {
        return;
    }
    if version <= SaveVersion::D2R_STASH_STACK_FLAG {
        if info.is_stackable_for_stash() {
            bs.write_u8(info.stash_stack_size.unwrap_or(0));
        }
    } else if let Some(sz) = info.stash_stack_size {
        bs.write_bool(true);
        bs.write_u8(sz);
    } else {
        bs.write_bool(false);
    }
}

fn read_compact_d2r(
    bs: &mut IBitStream<'_>,
    version: SaveVersion,
    info: &mut ItemInfo,
    data: &VersionData,
) -> Result<(), BitStreamError> {
    if version > SaveVersion::LOD_109 {
        let code = info.code.trimmed();
        if let Some(type_info) = data.get_item(&code)
            && type_info.quest > 0
            && type_info.questdiffcheck
            && let Some(qd_stat) = data.get_stat(StatId(356))
            && qd_stat.save_bits > 0
        {
            let raw = bs.read_bits(usize::from(qd_stat.save_bits))?.cast_signed();
            let diff = raw.wrapping_sub(i64::from(qd_stat.save_add));
            info.quest_difficulty = if qd_stat.val_shift >= 64 {
                0
            } else {
                diff.wrapping_shl(u32::from(qd_stat.val_shift))
            };
        }
    }
    info.realm_data = read_optional_realm_data(bs, version)?;
    info.stash_stack_size = read_stash_stack_size(bs, version, info)?;
    Ok(())
}

fn write_compact_d2r(
    bs: &mut OBitStream,
    version: SaveVersion,
    info: &ItemInfo,
    data: &VersionData,
) -> Result<(), BitStreamError> {
    if version > SaveVersion::LOD_109 {
        let code = info.code.trimmed();
        if let Some(type_info) = data.get_item(&code)
            && type_info.quest > 0
            && type_info.questdiffcheck
            && let Some(qd_stat) = data.get_stat(StatId(356))
            && qd_stat.save_bits > 0
        {
            let shifted = if qd_stat.val_shift >= 64 {
                0
            } else {
                info.quest_difficulty >> u32::from(qd_stat.val_shift)
            };
            let raw = shifted.wrapping_add(i64::from(qd_stat.save_add));
            bs.write_bits(usize::from(qd_stat.save_bits), raw.cast_unsigned())?;
        }
    }
    write_optional_realm_data(bs, version, &info.realm_data);
    write_stash_stack_size(bs, version, info);
    Ok(())
}

fn read_complete_d2r(
    bs: &mut IBitStream<'_>,
    version: SaveVersion,
    flags: ItemFlags,
    meta: Option<&ItemMetaData>,
    info: &mut ItemInfo,
    data: &VersionData,
) -> Result<Option<ChronicleData>, BitStreamError> {
    let is_runeword = flags.contains(ItemFlags::RUNEWORD);
    let is_personalized = flags.contains(ItemFlags::PERSONALIZED);

    let ext = ExtItemInfo::read(bs, version, meta, is_runeword, is_personalized)?;
    let is_set = ext.quality == ItemQuality::Set;
    info.ext_info = Some(ext);

    info.realm_data = read_optional_realm_data(bs, version)?;

    if info.is_gold() {
        info.gold = Some(GoldQuantity::read(bs)?);
    }

    let tp_ctx = TypeSpecificCtx {
        version,
        meta,
        flags,
        is_set,
        data,
    };
    info.type_specific_info = Some(TypeSpecificInfo::read(bs, &tp_ctx)?);

    let chronicle = if flags.contains(ItemFlags::CHRONICLE) {
        let id = bs.read_u16()?;
        if flags.contains(ItemFlags::CHRONICLE_COMPACT) {
            Some(ChronicleData::Compact {
                id,
                data: bs.read_bits(64)?,
            })
        } else {
            let header = bs.read_u32()?;
            let count = bs.read_bits(4)? as usize;
            let mut entries = Vec::with_capacity(count);
            for _ in 0..count {
                entries.push(bs.read_bits(64)?);
            }
            Some(ChronicleData::Full {
                id,
                header,
                entries,
            })
        }
    } else {
        None
    };

    info.stash_stack_size = read_stash_stack_size(bs, version, info)?;
    Ok(chronicle)
}

fn write_complete_d2r(
    bs: &mut OBitStream,
    version: SaveVersion,
    flags: ItemFlags,
    meta: Option<&ItemMetaData>,
    info: &ItemInfo,
    chronicle: Option<&ChronicleData>,
    data: &VersionData,
) -> Result<(), BitStreamError> {
    let is_runeword = flags.contains(ItemFlags::RUNEWORD);
    let is_personalized = flags.contains(ItemFlags::PERSONALIZED);

    if let Some(ext) = &info.ext_info {
        ext.write(bs, version, meta, is_runeword, is_personalized)?;
    }

    write_optional_realm_data(bs, version, &info.realm_data);

    if info.is_gold() {
        info.gold.unwrap_or_default().write(bs)?;
    }

    if let Some(tp) = &info.type_specific_info {
        let tp_ctx = TypeSpecificCtx {
            version,
            meta,
            flags,
            is_set: info.is_set(),
            data,
        };
        tp.write(bs, &tp_ctx)?;
    }

    if flags.contains(ItemFlags::CHRONICLE) {
        match chronicle {
            Some(ChronicleData::Compact { id, data: val }) => {
                bs.write_u16(*id);
                bs.write_bits(64, *val)?;
            }
            Some(ChronicleData::Full {
                id,
                header,
                entries,
            }) => {
                bs.write_u16(*id);
                bs.write_u32(*header);
                bs.write_bits(4, entries.len() as u64)?;
                for &entry in entries {
                    bs.write_bits(64, entry)?;
                }
            }
            None => {
                bs.write_u16(0);
                if flags.contains(ItemFlags::CHRONICLE_COMPACT) {
                    bs.write_bits(64, 0)?;
                } else {
                    bs.write_u32(0);
                    bs.write_bits(4, 0)?;
                }
            }
        }
    }

    write_stash_stack_size(bs, version, info);
    Ok(())
}

/// Zero-copy view partitioning an [`ItemList`] by equipment slot and storage container.
#[derive(Debug, Default)]
pub struct CategorizedItems<'a> {
    pub equipped: HashMap<EquipSlot, &'a D2Item>,
    pub inventory: Vec<&'a D2Item>,
    pub stash: Vec<&'a D2Item>,
    pub cube: Vec<&'a D2Item>,
    pub belt: Vec<&'a D2Item>,
    pub cursor: Vec<&'a D2Item>,
}

/// `"JM"`-prefixed item list section used in `.d2s` characters, mercenaries, and `.d2i` stashes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemList {
    pub magic: u16,
    pub items: Vec<D2Item>,
}

impl Default for ItemList {
    fn default() -> Self {
        Self {
            magic: ITEM_LIST_MAGIC,
            items: Vec::new(),
        }
    }
}

impl ItemList {
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Partition items into equipped slots, inventory, stash, cube, belt, and cursor.
    #[must_use]
    pub fn categorize(&self) -> CategorizedItems<'_> {
        let mut cats = CategorizedItems::default();
        if self.magic != ITEM_LIST_MAGIC {
            return cats;
        }
        for item in &self.items {
            match (item.location, item.stored_in) {
                (ItemLocation::Equipped, _) => {
                    cats.equipped.insert(EquipSlot::from(item.position), item);
                }
                (ItemLocation::Belt, _) => cats.belt.push(item),
                (ItemLocation::Stored, StoredIn::Inventory) => cats.inventory.push(item),
                (ItemLocation::Stored, StoredIn::Stash) => cats.stash.push(item),
                (ItemLocation::Stored, StoredIn::Cube) => cats.cube.push(item),
                (ItemLocation::Stored, _) => cats.inventory.push(item),
                (ItemLocation::Cursor, _) => cats.cursor.push(item),
                _ => {}
            }
        }
        cats
    }

    /// Deserialize an [`ItemList`] from `bs` for `version`.
    pub fn read(
        bs: &mut IBitStream<'_>,
        version: SaveVersion,
        data: &VersionData,
    ) -> Result<Self, BitStreamError> {
        let magic = bs.read_u16()?;
        let count = bs.read_u16()?;
        if magic != ITEM_LIST_MAGIC {
            return Ok(Self {
                magic,
                items: Vec::new(),
            });
        }

        let read_magic = !version.is_d2r();
        let mut items = Vec::with_capacity(usize::from(count).min(256));
        for _ in 0..count {
            if bs.remaining() < 16 * 8 {
                break;
            }
            let start_offset = bs.offset();
            match D2Item::read(bs, version, read_magic, data) {
                Ok(item) => items.push(item),
                Err(_) => {
                    let _ = bs.seek_bits(start_offset);
                    break;
                }
            }
        }

        Ok(Self { magic, items })
    }

    /// Serialize this [`ItemList`] to `bs` for `version`.
    pub fn write(
        &self,
        bs: &mut OBitStream,
        version: SaveVersion,
        data: &VersionData,
    ) -> Result<(), BitStreamError> {
        bs.align_byte();
        bs.write_u16(self.magic);
        bs.write_u16(self.items.len() as u16);
        let write_magic = !version.is_d2r();
        for item in &self.items {
            item.write(bs, version, write_magic, data)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::loader::GameData;

    fn repo_data_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../d2savior/data")
    }

    #[test]
    fn item_flags_labels_and_retain() {
        let flags = ItemFlags::IDENTIFIED | ItemFlags::SOCKETED | ItemFlags::ETHEREAL;
        assert_eq!(flags.labels(), vec!["Identified", "Socketed", "Ethereal"]);

        let raw = 0x8000_0010u32;
        let retained = ItemFlags::from_bits_retain(raw);
        assert_eq!(retained.bits(), raw);
        assert!(retained.contains(ItemFlags::IDENTIFIED));
    }

    #[test]
    fn simple_and_extended_d2r_item_roundtrip() {
        let gd = GameData::load_from_dir(repo_data_dir()).unwrap();
        let vd = gd.for_version(SaveVersion::D2R_3X).unwrap();

        let simple = D2Item {
            version: SaveVersion::D2R_3X,
            flags: ItemFlags::IDENTIFIED | ItemFlags::SIMPLE,
            item_version: 101,
            location: ItemLocation::Stored,
            position: 0,
            column: 2,
            row: 3,
            stored_in: StoredIn::Inventory,
            payload: ItemPayload::Item(Box::new(ItemInfo {
                code: ItemCode::from_str_padded("r08"),
                ext_info: None,
                gold: None,
                has_rand: false,
                timestamp_flag: Vec::new(),
                realm_data: Vec::new(),
                stash_stack_size: Some(5),
                quest_difficulty: 0,
                type_specific_info: None,
            })),
            chronicle: None,
            gem_items: Vec::new(),
        };

        let mut out = OBitStream::new();
        simple
            .write(&mut out, SaveVersion::D2R_3X, false, vd)
            .unwrap();
        let bytes = out.into_bytes();

        let mut inp = IBitStream::new(&bytes);
        let decoded = D2Item::read(&mut inp, SaveVersion::D2R_3X, false, vd).unwrap();
        assert_eq!(decoded, simple);
        assert_eq!(decoded.code_str(), "r08");
        assert_eq!(decoded.stash_stack_size(), 5);
    }
}
