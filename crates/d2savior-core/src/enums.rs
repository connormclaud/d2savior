//! Core Diablo II binary constants, typed enums, and skill/stat ID newtypes.

use std::fmt;

/// Magic header for the character player-stats section (`"gf"`).
pub const PLAYER_STATS_MAGIC: u16 = 0x6667;
/// Magic header for item lists (`"JM"`).
pub const ITEM_LIST_MAGIC: u16 = 0x4D4A;
/// Magic header for the mercenary item section (`"jf"`).
pub const MERCENARY_MAGIC: u16 = 0x666A;
/// Magic header for the iron golem section (`"kf"`).
pub const GOLEM_MAGIC_1: u16 = 0x666B;
/// Alternate magic header for the iron golem section (`"if"`).
pub const GOLEM_MAGIC_2: u16 = 0x6669;
/// Magic header for the Warlock demon section (`"lf"`).
pub const DEMON_MAGIC: u16 = 0x666C;

/// Bit widths for the 16 canonical character base stats (IDs 0–15).
pub const PLAYER_STATS_BITS_COUNT: [u8; 16] =
    [10, 10, 10, 10, 10, 8, 21, 21, 21, 21, 21, 21, 7, 32, 25, 25];

/// Canonical English names for the 8 playable classes, indexed by class ID.
pub const CLASS_NAMES: [&str; 8] = [
    "Amazon",
    "Sorceress",
    "Necromancer",
    "Paladin",
    "Barbarian",
    "Druid",
    "Assassin",
    "Warlock",
];

/// Playable Diablo II character class ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CharClass {
    Amazon,
    Sorceress,
    Necromancer,
    Paladin,
    Barbarian,
    Druid,
    Assassin,
    Warlock,
    Unknown(u8),
}

impl CharClass {
    /// Return the raw class ID byte stored in `.d2s` files.
    #[must_use]
    pub const fn raw(self) -> u8 {
        match self {
            Self::Amazon => 0,
            Self::Sorceress => 1,
            Self::Necromancer => 2,
            Self::Paladin => 3,
            Self::Barbarian => 4,
            Self::Druid => 5,
            Self::Assassin => 6,
            Self::Warlock => 7,
            Self::Unknown(v) => v,
        }
    }

    /// Return the canonical English display name if this is a known class.
    #[must_use]
    pub const fn name(self) -> Option<&'static str> {
        let idx = self.raw() as usize;
        if idx < CLASS_NAMES.len() {
            Some(CLASS_NAMES[idx])
        } else {
            None
        }
    }
}

impl From<u8> for CharClass {
    fn from(raw: u8) -> Self {
        match raw {
            0 => Self::Amazon,
            1 => Self::Sorceress,
            2 => Self::Necromancer,
            3 => Self::Paladin,
            4 => Self::Barbarian,
            5 => Self::Druid,
            6 => Self::Assassin,
            7 => Self::Warlock,
            v => Self::Unknown(v),
        }
    }
}

impl From<CharClass> for u8 {
    fn from(class: CharClass) -> Self {
        class.raw()
    }
}

impl fmt::Display for CharClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.name() {
            Some(name) => f.write_str(name),
            None => write!(f, "Unknown({})", self.raw()),
        }
    }
}

/// Container where a stored item resides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StoredIn {
    Inventory,
    Equip,
    Trade,
    Cube,
    Stash,
    Belt,
    Unknown(u8),
}

impl StoredIn {
    /// Return the raw 3-bit container code.
    #[must_use]
    pub const fn raw(self) -> u8 {
        match self {
            Self::Inventory => 0,
            Self::Equip => 1,
            Self::Trade => 2,
            Self::Cube => 3,
            Self::Stash => 4,
            Self::Belt => 5,
            Self::Unknown(v) => v,
        }
    }
}

impl From<u8> for StoredIn {
    fn from(raw: u8) -> Self {
        match raw {
            0 => Self::Inventory,
            1 => Self::Equip,
            2 => Self::Trade,
            3 => Self::Cube,
            4 => Self::Stash,
            5 => Self::Belt,
            v => Self::Unknown(v),
        }
    }
}

impl From<StoredIn> for u8 {
    fn from(stored: StoredIn) -> Self {
        stored.raw()
    }
}

impl fmt::Display for StoredIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Inventory => f.write_str("INVENTORY"),
            Self::Equip => f.write_str("EQUIP"),
            Self::Trade => f.write_str("TRADE"),
            Self::Cube => f.write_str("CUBE"),
            Self::Stash => f.write_str("STASH"),
            Self::Belt => f.write_str("BELT"),
            Self::Unknown(v) => write!(f, "Unknown({})", *v as i8),
        }
    }
}

/// Top-level item location code in the item bitstream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ItemLocation {
    Stored,
    Equipped,
    Belt,
    Cursor,
    Item,
    Socket,
    Unknown(u8),
}

impl ItemLocation {
    /// Return the raw 3-bit location code.
    #[must_use]
    pub const fn raw(self) -> u8 {
        match self {
            Self::Stored => 0,
            Self::Equipped => 1,
            Self::Belt => 2,
            Self::Cursor => 3,
            Self::Item => 4,
            Self::Socket => 6,
            Self::Unknown(v) => v,
        }
    }
}

impl From<u8> for ItemLocation {
    fn from(raw: u8) -> Self {
        match raw {
            0 => Self::Stored,
            1 => Self::Equipped,
            2 => Self::Belt,
            3 => Self::Cursor,
            4 => Self::Item,
            6 => Self::Socket,
            v => Self::Unknown(v),
        }
    }
}

impl From<ItemLocation> for u8 {
    fn from(loc: ItemLocation) -> Self {
        loc.raw()
    }
}

impl fmt::Display for ItemLocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stored => f.write_str("STORED"),
            Self::Equipped => f.write_str("EQUIPPED"),
            Self::Belt => f.write_str("BELT"),
            Self::Cursor => f.write_str("CURSOR"),
            Self::Item => f.write_str("ITEM"),
            Self::Socket => f.write_str("SOCKET"),
            Self::Unknown(v) => write!(f, "Unknown({v})"),
        }
    }
}

/// Item quality tier stored as a 4-bit field in extended items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ItemQuality {
    Low,
    Normal,
    High,
    Magic,
    Set,
    Rare,
    Unique,
    Crafted,
    Unknown(u8),
}

impl ItemQuality {
    /// Return the raw 4-bit quality code.
    #[must_use]
    pub const fn raw(self) -> u8 {
        match self {
            Self::Low => 1,
            Self::Normal => 2,
            Self::High => 3,
            Self::Magic => 4,
            Self::Set => 5,
            Self::Rare => 6,
            Self::Unique => 7,
            Self::Crafted => 8,
            Self::Unknown(v) => v,
        }
    }
}

impl From<u8> for ItemQuality {
    fn from(raw: u8) -> Self {
        match raw {
            1 => Self::Low,
            2 => Self::Normal,
            3 => Self::High,
            4 => Self::Magic,
            5 => Self::Set,
            6 => Self::Rare,
            7 => Self::Unique,
            8 => Self::Crafted,
            v => Self::Unknown(v),
        }
    }
}

impl From<ItemQuality> for u8 {
    fn from(quality: ItemQuality) -> Self {
        quality.raw()
    }
}

impl fmt::Display for ItemQuality {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Low => f.write_str("LOW"),
            Self::Normal => f.write_str("NORMAL"),
            Self::High => f.write_str("HIGH"),
            Self::Magic => f.write_str("MAGIC"),
            Self::Set => f.write_str("SET"),
            Self::Rare => f.write_str("RARE"),
            Self::Unique => f.write_str("UNIQUE"),
            Self::Crafted => f.write_str("CRAFTED"),
            Self::Unknown(v) => write!(f, "Unknown({v})"),
        }
    }
}

/// Character equipment slot ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EquipSlot {
    Helmet,
    Amulet,
    Armor,
    WeaponI,
    ShieldI,
    RingRight,
    RingLeft,
    Belt,
    Boots,
    Gloves,
    WeaponII,
    ShieldII,
    Unknown(u8),
}

impl EquipSlot {
    /// All 12 canonical equipment slots in display order.
    pub const ALL: [Self; 12] = [
        Self::Helmet,
        Self::Amulet,
        Self::Armor,
        Self::WeaponI,
        Self::ShieldI,
        Self::RingRight,
        Self::RingLeft,
        Self::Belt,
        Self::Boots,
        Self::Gloves,
        Self::WeaponII,
        Self::ShieldII,
    ];

    /// Return the raw 4-bit equipped slot ID.
    #[must_use]
    pub const fn raw(self) -> u8 {
        match self {
            Self::Helmet => 1,
            Self::Amulet => 2,
            Self::Armor => 3,
            Self::WeaponI => 4,
            Self::ShieldI => 5,
            Self::RingRight => 6,
            Self::RingLeft => 7,
            Self::Belt => 8,
            Self::Boots => 9,
            Self::Gloves => 10,
            Self::WeaponII => 11,
            Self::ShieldII => 12,
            Self::Unknown(v) => v,
        }
    }
}

impl From<u8> for EquipSlot {
    fn from(raw: u8) -> Self {
        match raw {
            1 => Self::Helmet,
            2 => Self::Amulet,
            3 => Self::Armor,
            4 => Self::WeaponI,
            5 => Self::ShieldI,
            6 => Self::RingRight,
            7 => Self::RingLeft,
            8 => Self::Belt,
            9 => Self::Boots,
            10 => Self::Gloves,
            11 => Self::WeaponII,
            12 => Self::ShieldII,
            v => Self::Unknown(v),
        }
    }
}

impl From<EquipSlot> for u8 {
    fn from(slot: EquipSlot) -> Self {
        slot.raw()
    }
}

impl fmt::Display for EquipSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Helmet => f.write_str("Helmet"),
            Self::Amulet => f.write_str("Amulet"),
            Self::Armor => f.write_str("Armor"),
            Self::WeaponI => f.write_str("Weapon I"),
            Self::ShieldI => f.write_str("Shield I"),
            Self::RingRight => f.write_str("Ring (Right)"),
            Self::RingLeft => f.write_str("Ring (Left)"),
            Self::Belt => f.write_str("Belt"),
            Self::Boots => f.write_str("Boots"),
            Self::Gloves => f.write_str("Gloves"),
            Self::WeaponII => f.write_str("Weapon II"),
            Self::ShieldII => f.write_str("Shield II"),
            Self::Unknown(v) => write!(f, "Unknown({v})"),
        }
    }
}

/// Diablo II skill ID (matching `skills.txt`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SkillId(pub u16);

impl SkillId {
    pub const CRITICAL_STRIKE: Self = Self(9);
    pub const JAB: Self = Self(10);
    pub const EXPLODING_ARROW: Self = Self(16);
    pub const FIRE_BOLT: Self = Self(36);
    pub const CHARGED_BOLT: Self = Self(38);
    pub const ICE_BOLT: Self = Self(39);
    pub const FROZEN_ARMOR: Self = Self(40);
    pub const STATIC_FIELD: Self = Self(42);
    pub const FROST_NOVA: Self = Self(44);
    pub const ICE_BLAST: Self = Self(45);
    pub const FIRE_BALL: Self = Self(47);
    pub const NOVA: Self = Self(48);
    pub const LIGHTNING: Self = Self(49);
    pub const SHIVER_ARMOR: Self = Self(50);
    pub const FIRE_WALL: Self = Self(51);
    pub const CHAIN_LIGHTNING: Self = Self(53);
    pub const TELEPORT: Self = Self(54);
    pub const GLACIAL_SPIKE: Self = Self(55);
    pub const METEOR: Self = Self(56);
    pub const BLIZZARD: Self = Self(59);
    pub const CHILLING_ARMOR: Self = Self(60);
    pub const FIRE_MASTERY: Self = Self(61);
    pub const HYDRA: Self = Self(62);
    pub const LIGHTNING_MASTERY: Self = Self(63);
    pub const FROZEN_ORB: Self = Self(64);
    pub const COLD_MASTERY: Self = Self(65);
    pub const AMPLIFY_DAMAGE: Self = Self(66);
    pub const DIM_VISION: Self = Self(71);
    pub const WEAKEN: Self = Self(72);
    pub const IRON_MAIDEN: Self = Self(76);
    pub const TERROR: Self = Self(77);
    pub const CONFUSE: Self = Self(81);
    pub const LIFE_TAP: Self = Self(82);
    pub const ATTRACT: Self = Self(86);
    pub const DECREPIFY: Self = Self(87);
    pub const LOWER_RESIST: Self = Self(91);
    pub const SACRIFICE: Self = Self(96);
    pub const SMITE: Self = Self(97);
    pub const MIGHT: Self = Self(98);
    pub const PRAYER: Self = Self(99);
    pub const RESIST_FIRE: Self = Self(100);
    pub const HOLY_BOLT: Self = Self(101);
    pub const HOLY_FIRE: Self = Self(102);
    pub const THORNS: Self = Self(103);
    pub const DEFIANCE: Self = Self(104);
    pub const RESIST_COLD: Self = Self(105);
    pub const ZEAL: Self = Self(106);
    pub const CHARGE: Self = Self(107);
    pub const BLESSED_AIM: Self = Self(108);
    pub const CLEANSING: Self = Self(109);
    pub const RESIST_LIGHT: Self = Self(110);
    pub const VENGEANCE: Self = Self(111);
    pub const BLESSED_HAMMER: Self = Self(112);
    pub const CONCENTRATION: Self = Self(113);
    pub const HOLY_FREEZE: Self = Self(114);
    pub const VIGOR: Self = Self(115);
    pub const HOLY_SHIELD: Self = Self(117);
    pub const HOLY_SHOCK: Self = Self(118);
    pub const SANCTUARY: Self = Self(119);
    pub const MEDITATION: Self = Self(120);
    pub const FIST_OF_THE_HEAVENS: Self = Self(121);
    pub const FANATICISM: Self = Self(122);
    pub const CONVICTION: Self = Self(123);
    pub const SALVATION: Self = Self(125);
    pub const HOWL: Self = Self(130);
    pub const TAUNT: Self = Self(137);
    pub const BATTLE_CRY: Self = Self(146);
    pub const BATTLE_ORDERS: Self = Self(149);
    pub const GRIM_WARD: Self = Self(150);
    pub const BATTLE_COMMAND: Self = Self(155);
    pub const CLOAK_OF_SHADOWS: Self = Self(264);
    pub const FADE: Self = Self(267);
    pub const VENOM: Self = Self(278);

    /// Return the raw numeric skill ID.
    #[must_use]
    pub const fn raw(self) -> u16 {
        self.0
    }

    /// Return true if this skill occupies the D2R curse slot and overwrites Life Tap.
    #[must_use]
    pub const fn overwrites_life_tap(self) -> bool {
        matches!(
            self,
            Self::AMPLIFY_DAMAGE
                | Self::DIM_VISION
                | Self::WEAKEN
                | Self::IRON_MAIDEN
                | Self::TERROR
                | Self::CONFUSE
                | Self::ATTRACT
                | Self::DECREPIFY
                | Self::LOWER_RESIST
                | Self::HOWL
                | Self::TAUNT
                | Self::BATTLE_CRY
                | Self::GRIM_WARD
                | Self::CLOAK_OF_SHADOWS
        )
    }

    /// Return true if this skill is a non-Decrepify boss-applicable curse that overwrites
    /// Decrepify in the shared D2R curse slot (excludes AI curses that bosses/champions ignore).
    #[must_use]
    pub const fn overwrites_decrepify(self) -> bool {
        matches!(
            self,
            Self::AMPLIFY_DAMAGE
                | Self::WEAKEN
                | Self::IRON_MAIDEN
                | Self::LIFE_TAP
                | Self::LOWER_RESIST
                | Self::BATTLE_CRY
        )
    }
}

impl From<u16> for SkillId {
    fn from(raw: u16) -> Self {
        Self(raw)
    }
}

impl From<SkillId> for u16 {
    fn from(id: SkillId) -> Self {
        id.0
    }
}

impl fmt::Display for SkillId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Diablo II item/character stat ID (matching `ItemStatCost.txt`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StatId(pub u16);

impl StatId {
    pub const STRENGTH: Self = Self(0);
    pub const DEXTERITY: Self = Self(2);
    pub const ARMOR_PERCENT: Self = Self(16);
    pub const MAX_DAMAGE_PERCENT: Self = Self(17);
    pub const MIN_DAMAGE_PERCENT: Self = Self(18);
    pub const MIN_DAMAGE: Self = Self(21);
    pub const MAX_DAMAGE: Self = Self(22);
    pub const SECONDARY_MIN_DAMAGE: Self = Self(23);
    pub const SECONDARY_MAX_DAMAGE: Self = Self(24);
    pub const DAMAGE_PERCENT: Self = Self(25);
    pub const ARMOR_CLASS: Self = Self(31);
    pub const FIRE_RESIST: Self = Self(39);
    pub const MAX_FIRE_RESIST: Self = Self(40);
    pub const LIGHTNING_RESIST: Self = Self(41);
    pub const MAX_LIGHTNING_RESIST: Self = Self(42);
    pub const COLD_RESIST: Self = Self(43);
    pub const MAX_COLD_RESIST: Self = Self(44);
    pub const POISON_RESIST: Self = Self(45);
    pub const MAX_POISON_RESIST: Self = Self(46);
    pub const FIRE_MIN_DAM: Self = Self(48);
    pub const FIRE_MAX_DAM: Self = Self(49);
    pub const LIGHT_MIN_DAM: Self = Self(50);
    pub const LIGHT_MAX_DAM: Self = Self(51);
    pub const MAGIC_MIN_DAM: Self = Self(52);
    pub const MAGIC_MAX_DAM: Self = Self(53);
    pub const COLD_MIN_DAM: Self = Self(54);
    pub const COLD_MAX_DAM: Self = Self(55);
    pub const COLD_LENGTH: Self = Self(56);
    pub const POISON_MIN_DAM: Self = Self(57);
    pub const POISON_MAX_DAM: Self = Self(58);
    pub const POISON_LENGTH: Self = Self(59);
    pub const DURABILITY: Self = Self(72);
    pub const MAX_DURABILITY: Self = Self(73);
    pub const MAGIC_FIND: Self = Self(80);
    pub const CLASS_SKILLS: Self = Self(83);
    pub const DOUBLE_POTION_DURATION: Self = Self(88);
    pub const LEVEL_REQ: Self = Self(92);
    pub const IAS: Self = Self(93);
    pub const FRW: Self = Self(96);
    pub const OSKILL: Self = Self(97);
    pub const STATE: Self = Self(98);
    pub const FHR: Self = Self(99);
    pub const FCR: Self = Self(105);
    pub const SINGLE_SKILL: Self = Self(107);
    pub const NORMAL_DAMAGE: Self = Self(111);
    pub const HIT_CAUSES_MONSTER_TO_FLEE: Self = Self(112);
    pub const IGNORE_TARGET_AC: Self = Self(115);
    pub const DEMON_TOHIT: Self = Self(123);
    pub const UNDEAD_TOHIT: Self = Self(124);
    pub const ELEM_SKILL: Self = Self(126);
    pub const ALL_SKILLS: Self = Self(127);
    pub const OPEN_WOUNDS: Self = Self(135);
    pub const SLOW_TARGET: Self = Self(150);
    pub const ITEM_AURA: Self = Self(151);
    pub const INDESTRUCTIBLE: Self = Self(152);
    pub const CANNOT_BE_FROZEN: Self = Self(153);
    pub const REANIMATE: Self = Self(155);
    pub const EXPLOSIVE_ARROW: Self = Self(158);
    pub const THROW_MIN_DAMAGE: Self = Self(159);
    pub const THROW_MAX_DAMAGE: Self = Self(160);
    pub const TOHIT_VERSUS_MONSTER: Self = Self(179);
    pub const DAMAGE_VERSUS_MONSTER: Self = Self(180);
    pub const SKILL_TAB: Self = Self(188);
    pub const NUM_SOCKETS: Self = Self(194);
    pub const SKILL_ON_ATTACK: Self = Self(195);
    pub const SKILL_ON_KILL: Self = Self(196);
    pub const SKILL_ON_DEATH: Self = Self(197);
    pub const SKILL_ON_HIT: Self = Self(198);
    pub const SKILL_ON_LEVELUP: Self = Self(199);
    pub const SKILL_ON_GETHIT: Self = Self(201);
    pub const CHARGED_SKILL: Self = Self(204);
    pub const ARMOR_PER_LEVEL: Self = Self(214);
    pub const ARMOR_PERCENT_PER_LEVEL: Self = Self(215);
    pub const MAX_DAMAGE_PER_LEVEL: Self = Self(218);
    pub const MAX_DAMAGE_PERCENT_PER_LEVEL: Self = Self(219);
    pub const STRENGTH_PER_LEVEL: Self = Self(220);
    pub const DEXTERITY_PER_LEVEL: Self = Self(221);
    pub const COLD_RESIST_PER_LEVEL: Self = Self(230);
    pub const FIRE_RESIST_PER_LEVEL: Self = Self(231);
    pub const LIGHTNING_RESIST_PER_LEVEL: Self = Self(232);
    pub const POISON_RESIST_PER_LEVEL: Self = Self(233);
    pub const POISON_ABSORB_PER_LEVEL: Self = Self(237);
    pub const MAGIC_FIND_PER_LEVEL: Self = Self(240);
    pub const CRUSHING_BLOW_PER_LEVEL: Self = Self(247);
    pub const OPEN_WOUNDS_PER_LEVEL: Self = Self(248);
    pub const DEADLY_STRIKE_PER_LEVEL: Self = Self(250);
    pub const REPAIR_DURABILITY: Self = Self(252);
    pub const REPLENISH_QUANTITY: Self = Self(253);
    pub const TIMED_STAT_FIRST: Self = Self(268);
    pub const TIMED_STAT_LAST: Self = Self(303);
    pub const PIERCE_COLD: Self = Self(305);
    pub const PIERCE_FIRE: Self = Self(306);
    pub const PIERCE_LTNG: Self = Self(307);
    pub const PIERCE_POIS: Self = Self(308);
    pub const PASSIVE_FIRE_MASTERY: Self = Self(329);
    pub const PASSIVE_LTNG_MASTERY: Self = Self(330);
    pub const PASSIVE_COLD_MASTERY: Self = Self(331);
    pub const PASSIVE_FIRE_PIERCE: Self = Self(333);
    pub const PASSIVE_LTNG_PIERCE: Self = Self(334);
    pub const PASSIVE_COLD_PIERCE: Self = Self(335);
    pub const PASSIVE_POIS_PIERCE: Self = Self(336);
    pub const QUEST_ITEM_DIFFICULTY: Self = Self(356);

    /// Return `true` if this stat scales per character level (`214..=250`).
    #[must_use]
    pub const fn is_per_level(self) -> bool {
        self.0 >= Self::ARMOR_PER_LEVEL.0 && self.0 <= Self::DEADLY_STRIKE_PER_LEVEL.0
    }

    /// Return `true` if this stat is a time-of-day stat (`268..=303`).
    #[must_use]
    pub const fn is_timed(self) -> bool {
        self.0 >= Self::TIMED_STAT_FIRST.0 && self.0 <= Self::TIMED_STAT_LAST.0
    }

    /// Return the raw numeric stat ID.
    #[must_use]
    pub const fn raw(self) -> u16 {
        self.0
    }
}

impl From<u16> for StatId {
    fn from(raw: u16) -> Self {
        Self(raw)
    }
}

impl From<StatId> for u16 {
    fn from(id: StatId) -> Self {
        id.0
    }
}

impl fmt::Display for StatId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn char_class_roundtrip_and_display() {
        for (idx, expected_name) in CLASS_NAMES.iter().enumerate() {
            let raw = u8::try_from(idx).expect("class index fits in u8");
            let class = CharClass::from(raw);
            assert_eq!(class.raw(), raw);
            assert_eq!(class.to_string(), *expected_name);
        }
        let unknown = CharClass::from(99);
        assert_eq!(unknown, CharClass::Unknown(99));
        assert_eq!(unknown.raw(), 99);
        assert_eq!(unknown.to_string(), "Unknown(99)");
    }

    #[test]
    fn equip_slot_roundtrip_and_display() {
        assert_eq!(EquipSlot::from(4), EquipSlot::WeaponI);
        assert_eq!(EquipSlot::WeaponI.to_string(), "Weapon I");
        assert_eq!(EquipSlot::RingRight.to_string(), "Ring (Right)");
        assert_eq!(EquipSlot::from(0).to_string(), "Unknown(0)");
    }

    #[test]
    fn stored_location_and_quality_roundtrip() {
        for raw in 0..=10u8 {
            assert_eq!(u8::from(StoredIn::from(raw)), raw);
            assert_eq!(u8::from(ItemLocation::from(raw)), raw);
            assert_eq!(u8::from(ItemQuality::from(raw)), raw);
        }
        assert_eq!(ItemLocation::from(5), ItemLocation::Unknown(5));
        assert_eq!(ItemLocation::from(6), ItemLocation::Socket);
        assert_eq!(ItemQuality::Unique.to_string(), "UNIQUE");
    }

    #[test]
    fn skill_and_stat_id_constants() {
        assert_eq!(SkillId::BLIZZARD.raw(), 59);
        assert_eq!(StatId::ALL_SKILLS.raw(), 127);
        assert_eq!(PLAYER_STATS_BITS_COUNT.len(), 16);
    }
}
