//! Core Diablo II: Resurrected save/stash parsing, game data loading, and formatting.

pub mod bit_io;
pub mod bitstream_debug;
pub mod char_formatter;
pub mod constants;
pub mod d2s_struct;
pub mod ear;
pub mod enums;
pub mod huffman;
pub mod ibitstream;
pub mod io;
pub mod item;
pub mod item_formatter;
pub mod item_name;
pub mod loader;
pub mod localized_data;
pub mod models;
pub mod obitstream;
pub mod property;
pub mod property_list;
pub mod resolver;
pub mod stash;
pub mod stash_formatter;
pub mod stats;
pub mod versions;

pub use constants::{AdvancedSubtype, Difficulty, GemTier, StashTabType};
pub use d2s_struct::{
    CharSkills, CharStatus, Corpse, D2SStruct, Demon, Golem, HeaderVariant, Mercenary, PlayerStats,
    QuestInfo, SaveError, Waypoints, calculate_checksum, update_checksum,
};
pub use ear::Ear;
pub use enums::{CharClass, EquipSlot, ItemLocation, ItemQuality, SkillId, StatId, StoredIn};
pub use huffman::{HuffmanCode, HuffmanCodec};
pub use ibitstream::{BitStreamError, IBitStream};
pub use io::{D2iContent, LoadError, load_d2i, load_d2s};
pub use item::{
    CategorizedItems, ChronicleData, D2Item, ExtItemInfo, ItemFlags, ItemInfo, ItemList,
    ItemPayload, QualityData, TypeSpecificInfo,
};
pub use item_name::{GoldQuantity, LongName};
pub use loader::{DataError, DataSource, FsDataSource, GameData};
pub use localized_data::{LocTable, LocalizedData};
pub use models::{ItemCode, VersionData};
pub use obitstream::OBitStream;
pub use property::format_property;
pub use property_list::{ParsedProperty, PropertyList, RawProperty};
pub use resolver::{GameDataContext, GameDataResolver};
pub use stash::{SharedStash, StashError, StashTab, StashTabBody};
pub use stats::{
    AdvancedStats, AggregatedSummaryProps, GroupedDamageValues, GroupedElementalDamage,
    MercenaryStats, PaladinPassiveMaxRes, ResistanceStats, SummaryPropKey,
    calculate_advanced_stats, calculate_effective_defence, calculate_mercenary_stats,
    current_difficulty, difficulty_resist_penalty,
};
pub use versions::SaveVersion;
