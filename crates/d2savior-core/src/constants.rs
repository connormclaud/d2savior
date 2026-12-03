//! Static Diablo II game constants, stash tab definitions, waypoints, quests, and skill tables.

use std::fmt;
use std::str::FromStr;

use crate::enums::CharClass;
use crate::models::ItemCode;

/// Magic header for each shared stash tab (`0xAA55AA55`).
pub const STASH_TAB_MAGIC: u32 = 0xAA55_AA55;
/// Fixed header size of a shared stash tab in bytes.
pub const STASH_TAB_HEADER_SIZE: usize = 64;

/// Grid dimensions `(cols, rows)` for each stash tab layout.
pub const GEM_LAYOUT: (usize, usize) = (7, 5);
pub const RUNE_LAYOUT: (usize, usize) = (9, 4);
pub const MATERIAL_LAYOUT: (usize, usize) = (10, 3);
pub const NORMAL_LAYOUT: (usize, usize) = (10, 10);

/// Shared stash tab type stored in the tab header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StashTabType {
    Normal,
    Advanced,
    Chronicle,
    Unknown(u8),
}

impl StashTabType {
    #[must_use]
    pub const fn raw(self) -> u8 {
        match self {
            Self::Normal => 0,
            Self::Advanced => 1,
            Self::Chronicle => 2,
            Self::Unknown(v) => v,
        }
    }
}

impl From<u8> for StashTabType {
    fn from(raw: u8) -> Self {
        match raw {
            0 => Self::Normal,
            1 => Self::Advanced,
            2 => Self::Chronicle,
            v => Self::Unknown(v),
        }
    }
}

impl From<StashTabType> for u8 {
    fn from(tab_type: StashTabType) -> Self {
        tab_type.raw()
    }
}

impl fmt::Display for StashTabType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Normal => f.write_str("Normal"),
            Self::Advanced => f.write_str("Advanced (Currency)"),
            Self::Chronicle => f.write_str("Chronicle"),
            Self::Unknown(v) => write!(f, "Unknown({v})"),
        }
    }
}

/// Subtype classification of an Advanced (currency) shared stash tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AdvancedSubtype {
    Gem,
    Rune,
    Material,
    Unknown,
}

/// Difficulty tier in Diablo II.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Difficulty {
    Normal = 0,
    Nightmare = 1,
    Hell = 2,
}

impl Difficulty {
    /// All three difficulties in progression order.
    pub const ALL: [Self; 3] = [Self::Normal, Self::Nightmare, Self::Hell];

    /// Base resistance penalty for this difficulty (Expansion vs Classic).
    #[must_use]
    pub const fn resist_penalty(self, expansion: bool) -> i32 {
        match (self, expansion) {
            (Self::Normal, _) => 0,
            (Self::Nightmare, true) => -40,
            (Self::Nightmare, false) => -20,
            (Self::Hell, true) => -100,
            (Self::Hell, false) => -50,
        }
    }
}

impl fmt::Display for Difficulty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Normal => f.write_str("Normal"),
            Self::Nightmare => f.write_str("Nightmare"),
            Self::Hell => f.write_str("Hell"),
        }
    }
}

/// Error returned when parsing a [`Difficulty`] from a string fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseDifficultyError {
    pub value: String,
}

impl fmt::Display for ParseDifficultyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "invalid difficulty '{}'; expected 'normal', 'nightmare', or 'hell'",
            self.value
        )
    }
}

impl std::error::Error for ParseDifficultyError {}

impl FromStr for Difficulty {
    type Err = ParseDifficultyError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let trimmed = s.trim();
        if trimmed.eq_ignore_ascii_case("normal") {
            Ok(Self::Normal)
        } else if trimmed.eq_ignore_ascii_case("nightmare") {
            Ok(Self::Nightmare)
        } else if trimmed.eq_ignore_ascii_case("hell") {
            Ok(Self::Hell)
        } else {
            Err(ParseDifficultyError {
                value: s.to_owned(),
            })
        }
    }
}

impl<'de> serde::Deserialize<'de> for Difficulty {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

pub const BASE_MAX_RESIST: i32 = 75;
pub const HARD_MAX_RESIST: i32 = 95;
pub const MIN_EFFECTIVE_RESIST: i32 = -100;

/// Gem quality tier used in currency stash summaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GemTier {
    /// Chipped, flawed, or standard (`"o"`).
    Ordinary,
    /// Flawless (`"f"`).
    Flawless,
    /// Perfect (`"p"`).
    Perfect,
}

impl GemTier {
    #[must_use]
    pub const fn short_code(self) -> &'static str {
        match self {
            Self::Ordinary => "o",
            Self::Flawless => "f",
            Self::Perfect => "p",
        }
    }
}

/// Canonical gem family display names in stash column order.
pub const GEM_TYPE_NAMES: [&str; 7] = [
    "Amethyst", "Topaz", "Sapphire", "Emerald", "Ruby", "Diamond", "Skull",
];

/// Look up `(gem_family_name, tier)` for a gem item code (3-byte or 4-byte padded).
#[must_use]
pub const fn gem_info_for_code(code: ItemCode) -> Option<(&'static str, GemTier)> {
    let b = code.as_bytes();
    match [b[0], b[1], b[2]] {
        [b'g', b'c' | b'f' | b's', b'v'] => Some(("Amethyst", GemTier::Ordinary)),
        [b'g', b'z', b'v'] => Some(("Amethyst", GemTier::Flawless)),
        [b'g', b'p', b'v'] => Some(("Amethyst", GemTier::Perfect)),

        [b'g', b'c' | b'f' | b's', b'y'] => Some(("Topaz", GemTier::Ordinary)),
        [b'g', b'l', b'y'] => Some(("Topaz", GemTier::Flawless)),
        [b'g', b'p', b'y'] => Some(("Topaz", GemTier::Perfect)),

        [b'g', b'c' | b'f' | b's', b'b'] => Some(("Sapphire", GemTier::Ordinary)),
        [b'g', b'l', b'b'] => Some(("Sapphire", GemTier::Flawless)),
        [b'g', b'p', b'b'] => Some(("Sapphire", GemTier::Perfect)),

        [b'g', b'c' | b'f' | b's', b'g'] => Some(("Emerald", GemTier::Ordinary)),
        [b'g', b'l', b'g'] => Some(("Emerald", GemTier::Flawless)),
        [b'g', b'p', b'g'] => Some(("Emerald", GemTier::Perfect)),

        [b'g', b'c' | b'f' | b's', b'r'] => Some(("Ruby", GemTier::Ordinary)),
        [b'g', b'l', b'r'] => Some(("Ruby", GemTier::Flawless)),
        [b'g', b'p', b'r'] => Some(("Ruby", GemTier::Perfect)),

        [b'g', b'c' | b'f' | b's', b'w'] => Some(("Diamond", GemTier::Ordinary)),
        [b'g', b'l', b'w'] => Some(("Diamond", GemTier::Flawless)),
        [b'g', b'p', b'w'] => Some(("Diamond", GemTier::Perfect)),

        [b's', b'k', b'c' | b'f' | b'u'] => Some(("Skull", GemTier::Ordinary)),
        [b's', b'k', b'l'] => Some(("Skull", GemTier::Flawless)),
        [b's', b'k', b'z'] => Some(("Skull", GemTier::Perfect)),

        _ => None,
    }
}

/// Ordered rune item codes in the currency stash tab (`r01 `..=`r33 `).
pub const RUNE_SLOT_ORDER: [ItemCode; 33] = [
    ItemCode::from_bytes(*b"r01 "),
    ItemCode::from_bytes(*b"r02 "),
    ItemCode::from_bytes(*b"r03 "),
    ItemCode::from_bytes(*b"r04 "),
    ItemCode::from_bytes(*b"r05 "),
    ItemCode::from_bytes(*b"r06 "),
    ItemCode::from_bytes(*b"r07 "),
    ItemCode::from_bytes(*b"r08 "),
    ItemCode::from_bytes(*b"r09 "),
    ItemCode::from_bytes(*b"r10 "),
    ItemCode::from_bytes(*b"r11 "),
    ItemCode::from_bytes(*b"r12 "),
    ItemCode::from_bytes(*b"r13 "),
    ItemCode::from_bytes(*b"r14 "),
    ItemCode::from_bytes(*b"r15 "),
    ItemCode::from_bytes(*b"r16 "),
    ItemCode::from_bytes(*b"r17 "),
    ItemCode::from_bytes(*b"r18 "),
    ItemCode::from_bytes(*b"r19 "),
    ItemCode::from_bytes(*b"r20 "),
    ItemCode::from_bytes(*b"r21 "),
    ItemCode::from_bytes(*b"r22 "),
    ItemCode::from_bytes(*b"r23 "),
    ItemCode::from_bytes(*b"r24 "),
    ItemCode::from_bytes(*b"r25 "),
    ItemCode::from_bytes(*b"r26 "),
    ItemCode::from_bytes(*b"r27 "),
    ItemCode::from_bytes(*b"r28 "),
    ItemCode::from_bytes(*b"r29 "),
    ItemCode::from_bytes(*b"r30 "),
    ItemCode::from_bytes(*b"r31 "),
    ItemCode::from_bytes(*b"r32 "),
    ItemCode::from_bytes(*b"r33 "),
];

/// Ordered gem item codes in the currency stash tab.
pub const GEM_SLOT_ORDER: [ItemCode; 35] = [
    ItemCode::from_bytes(*b"gcv "),
    ItemCode::from_bytes(*b"gcy "),
    ItemCode::from_bytes(*b"gcb "),
    ItemCode::from_bytes(*b"gcg "),
    ItemCode::from_bytes(*b"gcr "),
    ItemCode::from_bytes(*b"gcw "),
    ItemCode::from_bytes(*b"skc "),
    ItemCode::from_bytes(*b"gfv "),
    ItemCode::from_bytes(*b"gfy "),
    ItemCode::from_bytes(*b"gfb "),
    ItemCode::from_bytes(*b"gfg "),
    ItemCode::from_bytes(*b"gfr "),
    ItemCode::from_bytes(*b"gfw "),
    ItemCode::from_bytes(*b"skf "),
    ItemCode::from_bytes(*b"gsv "),
    ItemCode::from_bytes(*b"gsy "),
    ItemCode::from_bytes(*b"gsb "),
    ItemCode::from_bytes(*b"gsg "),
    ItemCode::from_bytes(*b"gsr "),
    ItemCode::from_bytes(*b"gsw "),
    ItemCode::from_bytes(*b"sku "),
    ItemCode::from_bytes(*b"gzv "),
    ItemCode::from_bytes(*b"gly "),
    ItemCode::from_bytes(*b"glb "),
    ItemCode::from_bytes(*b"glg "),
    ItemCode::from_bytes(*b"glr "),
    ItemCode::from_bytes(*b"glw "),
    ItemCode::from_bytes(*b"skl "),
    ItemCode::from_bytes(*b"gpv "),
    ItemCode::from_bytes(*b"gpy "),
    ItemCode::from_bytes(*b"gpb "),
    ItemCode::from_bytes(*b"gpg "),
    ItemCode::from_bytes(*b"gpr "),
    ItemCode::from_bytes(*b"gpw "),
    ItemCode::from_bytes(*b"skz "),
];

/// Ordered material/key/essence/uber item codes in the currency stash tab.
pub const MATERIAL_SLOT_ORDER: [ItemCode; 23] = [
    ItemCode::from_bytes(*b"rvs "),
    ItemCode::from_bytes(*b"rvl "),
    ItemCode::from_bytes(*b"pk1 "),
    ItemCode::from_bytes(*b"pk2 "),
    ItemCode::from_bytes(*b"pk3 "),
    ItemCode::from_bytes(*b"dhn "),
    ItemCode::from_bytes(*b"bey "),
    ItemCode::from_bytes(*b"mbr "),
    ItemCode::from_bytes(*b"toa "),
    ItemCode::from_bytes(*b"tes "),
    ItemCode::from_bytes(*b"ceh "),
    ItemCode::from_bytes(*b"bet "),
    ItemCode::from_bytes(*b"fed "),
    ItemCode::from_bytes(*b"xa1 "),
    ItemCode::from_bytes(*b"xa2 "),
    ItemCode::from_bytes(*b"xa3 "),
    ItemCode::from_bytes(*b"xa4 "),
    ItemCode::from_bytes(*b"xa5 "),
    ItemCode::from_bytes(*b"ua1 "),
    ItemCode::from_bytes(*b"ua2 "),
    ItemCode::from_bytes(*b"ua3 "),
    ItemCode::from_bytes(*b"ua4 "),
    ItemCode::from_bytes(*b"ua5 "),
];

/// Return `true` if `code` is a rune code (`r01 `..=`r33 `).
#[must_use]
pub const fn is_rune_code(code: ItemCode) -> bool {
    let b = code.as_bytes();
    if b[0] != b'r' || b[3] != b' ' {
        return false;
    }
    if !b[1].is_ascii_digit() || !b[2].is_ascii_digit() {
        return false;
    }
    let num = (b[1] - b'0') * 10 + (b[2] - b'0');
    num >= 1 && num <= 33
}

/// Return `true` if `code` is a currency-tab gem or skull code.
#[must_use]
pub const fn is_gem_code(code: ItemCode) -> bool {
    code.as_bytes()[3] == b' ' && gem_info_for_code(code).is_some()
}

/// Return `true` if `code` is a currency-tab material/key/essence/uber code.
#[must_use]
pub fn is_material_code(code: ItemCode) -> bool {
    MATERIAL_SLOT_ORDER.contains(&code)
}

/// Base `skills.txt` ID for each playable class's 30 class skills (indexed by `CharClass::raw()`).
pub const CLASS_SKILL_BASES: [u16; 8] = [
    6,   // Amazon (0)
    36,  // Sorceress (1)
    66,  // Necromancer (2)
    96,  // Paladin (3)
    126, // Barbarian (4)
    221, // Druid (5)
    251, // Assassin (6)
    373, // Warlock (7)
];

/// Skill tab index (`0..=2`) for each class's 30 skill slots (matching stat 188 tab indices).
pub const SKILL_TAB_MAP: [[u8; 30]; 8] = [
    // 0 Amazon: 0=Bow & Crossbow, 1=Passive & Magic, 2=Javelin & Spear
    [
        0, 0, 1, 1, 2, 0, 0, 1, 2, 2, 0, 1, 1, 2, 2, 0, 0, 1, 2, 2, 0, 0, 1, 1, 2, 0, 1, 1, 2, 2,
    ],
    // 1 Sorceress: 0=Fire, 1=Lightning, 2=Cold
    [
        0, 0, 1, 2, 2, 0, 1, 1, 2, 2, 0, 0, 1, 1, 2, 0, 0, 1, 1, 2, 0, 1, 1, 2, 2, 0, 0, 1, 2, 2,
    ],
    // 2 Necromancer: 0=Curses, 1=Poison & Bone, 2=Summoning
    [
        0, 1, 1, 2, 2, 0, 0, 1, 1, 2, 0, 0, 1, 2, 2, 0, 0, 1, 1, 2, 0, 0, 1, 2, 2, 0, 1, 1, 2, 2,
    ],
    // 3 Paladin: 0=Combat, 1=Offensive Auras, 2=Defensive Auras
    [
        0, 0, 1, 2, 2, 0, 1, 1, 2, 2, 0, 0, 1, 2, 2, 0, 0, 1, 1, 2, 0, 0, 1, 1, 2, 0, 1, 1, 2, 2,
    ],
    // 4 Barbarian: 0=Combat, 1=Masteries, 2=Warcries
    [
        0, 1, 1, 1, 2, 2, 0, 0, 1, 1, 1, 2, 2, 0, 0, 1, 2, 0, 0, 1, 2, 0, 1, 2, 2, 0, 0, 1, 2, 2,
    ],
    // 5 Druid: 0=Summoning, 1=Shape Shifting, 2=Elemental
    [
        0, 0, 1, 1, 2, 0, 0, 1, 2, 2, 0, 1, 1, 2, 2, 0, 0, 1, 1, 2, 0, 1, 1, 2, 2, 0, 0, 1, 2, 2,
    ],
    // 6 Assassin: 0=Traps, 1=Shadow Disciplines, 2=Martial Arts
    [
        0, 1, 1, 2, 2, 0, 0, 1, 2, 2, 0, 0, 1, 1, 2, 0, 1, 1, 2, 2, 0, 0, 1, 2, 2, 0, 0, 1, 1, 2,
    ],
    // 7 Warlock: 0=Demon, 1=Eldritch, 2=Chaos
    [
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2,
    ],
];

/// Return the skill tab index (`0..=2`) for a class skill offset (`0..30`).
#[must_use]
pub const fn skill_tab_index(char_class: CharClass, skill_offset: usize) -> Option<u8> {
    let class_idx = char_class.raw() as usize;
    if class_idx < SKILL_TAB_MAP.len() && skill_offset < 30 {
        Some(SKILL_TAB_MAP[class_idx][skill_offset])
    } else {
        None
    }
}

/// Waypoint names grouped by act in `.d2s` bit order (39 total).
pub const WAYPOINTS_BY_ACT: [(&str, &[&str]); 5] = [
    (
        "Act I",
        &[
            "Rogue Encampment",
            "Cold Plains",
            "Stony Field",
            "Dark Wood",
            "Black Marsh",
            "Outer Cloister",
            "Jail Level 1",
            "Inner Cloister",
            "Catacombs Level 2",
        ],
    ),
    (
        "Act II",
        &[
            "Lut Gholein",
            "Sewers Level 2",
            "Dry Hills",
            "Halls of the Dead Level 2",
            "Far Oasis",
            "Lost City",
            "Palace Cellar Level 1",
            "Arcane Sanctuary",
            "Canyon of the Magi",
        ],
    ),
    (
        "Act III",
        &[
            "Kurast Docks",
            "Spider Forest",
            "Great Marsh",
            "Flayer Jungle",
            "Lower Kurast",
            "Kurast Bazaar",
            "Upper Kurast",
            "Travincal",
            "Durance of Hate Level 2",
        ],
    ),
    (
        "Act IV",
        &[
            "The Pandemonium Fortress",
            "City of the Damned",
            "River of Flame",
        ],
    ),
    (
        "Act V",
        &[
            "Harrogath",
            "Frigid Highlands",
            "Arreat Plateau",
            "Crystalline Passage",
            "Glacial Trail",
            "Halls of Pain",
            "Frozen Tundra",
            "The Ancients' Way",
            "Worldstone Keep Level 2",
        ],
    ),
];

/// Quest `(display_name, slot_index)` pairs grouped by act.
pub const QUESTS_BY_ACT: [(&str, &[(&str, usize)]); 5] = [
    (
        "Act I",
        &[
            ("Den of Evil", 0),
            ("Sisters' Burial Grounds", 1),
            ("The Search for Cain", 3),
            ("The Forgotten Tower", 4),
            ("Tools of the Trade", 2),
            ("Sisters to the Slaughter", 5),
        ],
    ),
    (
        "Act II",
        &[
            ("Radament's Lair", 0),
            ("The Horadric Staff", 1),
            ("Tainted Sun", 2),
            ("Arcane Sanctuary", 3),
            ("The Summoner", 4),
            ("The Seven Tombs", 5),
        ],
    ),
    (
        "Act III",
        &[
            ("The Golden Bird", 3),
            ("Blade of the Old Religion", 2),
            ("Khalim's Will", 1),
            ("Lam Esen's Tome", 0),
            ("The Blackened Temple", 4),
            ("The Guardian", 5),
        ],
    ),
    (
        "Act IV",
        &[
            ("The Fallen Angel", 0),
            ("Hell's Forge", 2),
            ("Terror's End", 1),
        ],
    ),
    (
        "Act V",
        &[
            ("Siege on Harrogath", 0),
            ("Rescue on Mount Arreat", 1),
            ("Prison of Ice", 2),
            ("Betrayal of Harrogath", 3),
            ("Rite of Passage", 4),
            ("Eve of Destruction", 5),
        ],
    ),
];

/// Return the short reward label for quests with notable unclaimed rewards.
#[must_use]
pub fn quest_reward(quest_name: &str) -> Option<&'static str> {
    match quest_name {
        "Den of Evil" => Some("+1 Skill & Reset"),
        "Sisters' Burial Grounds" => Some("Rogue Merc"),
        "The Search for Cain" | "Blade of the Old Religion" => Some("Rare Ring"),
        "Tools of the Trade" => Some("Imbue"),
        "Radament's Lair" => Some("+1 Skill"),
        "The Golden Bird" => Some("+20 Life"),
        "Lam Esen's Tome" => Some("+5 Stats"),
        "The Fallen Angel" => Some("+2 Skills"),
        "Siege on Harrogath" => Some("Socket"),
        "Rescue on Mount Arreat" => Some("Ral+Ort+Tal"),
        "Prison of Ice" => Some("+10 All Res"),
        "Betrayal of Harrogath" => Some("Personalize"),
        _ => None,
    }
}

/// Fallback set-item names indexed by `set_id` when `setitems.txt` is unavailable.
pub const SET_ITEM_NAMES: &[&str] = &[
    "Civerb's Ward",
    "Civerb's Icon",
    "Civerb's Cudgel",
    "Hsarus' Iron Heel",
    "Hsarus' Iron Fist",
    "Hsarus' Iron Stay",
    "Cleglaw's Tooth",
    "Cleglaw's Claw",
    "Cleglaw's Pincers",
    "Iratha's Collar",
    "Iratha's Cuff",
    "Iratha's Coil",
    "Iratha's Cord",
    "Isenhart's Lightbrand",
    "Isenhart's Parry",
    "Isenhart's Case",
    "Isenhart's Horns",
    "Vidala's Barb",
    "Vidala's Fetlock",
    "Vidala's Ambush",
    "Vidala's Snare",
    "Milabrega's Orb",
    "Milabrega's Rod",
    "Milabrega's Diadem",
    "Milabrega's Robe",
    "Cathan's Rule",
    "Cathan's Mesh",
    "Cathan's Visage",
    "Cathan's Sigil",
    "Cathan's Seal",
    "Tancred's Crowbill",
    "Tancred's Spine",
    "Tancred's Hobnails",
    "Tancred's Weird",
    "Tancred's Skull",
    "Sigon's Gage",
    "Sigon's Visor",
    "Sigon's Shelter",
    "Sigon's Sabot",
    "Sigon's Wrap",
    "Sigon's Guard",
    "Infernal Cranium",
    "Infernal Torch",
    "Infernal Sign",
    "Berserker's Headgear",
    "Berserker's Hauberk",
    "Berserker's Hatchet",
    "Death's Hand",
    "Death's Guard",
    "Death's Touch",
    "Angelic Sickle",
    "Angelic Mantle",
    "Angelic Halo",
    "Angelic Wings",
    "Arctic Horn",
    "Arctic Furs",
    "Arctic Binding",
    "Arctic Mitts",
    "Arcanna's Sign",
    "Arcanna's Deathwand",
    "Arcanna's Head",
    "Arcanna's Flesh",
    "Natalya's Totem",
    "Natalya's Mark",
    "Natalya's Shadow",
    "Natalya's Soul",
    "Aldur's Stony Gaze",
    "Aldur's Deception",
    "Aldur's Gauntlet",
    "Aldur's Advance",
    "Immortal King's Will",
    "Immortal King's Soul Cage",
    "Immortal King's Detail",
    "Immortal King's Forge",
    "Immortal King's Pillar",
    "Immortal King's Stone Crusher",
    "Tal Rasha's Fine-Spun Cloth",
    "Tal Rasha's Adjudication",
    "Tal Rasha's Lidless Eye",
    "Tal Rasha's Guardianship",
    "Tal Rasha's Horadric Crest",
    "Griswold's Valor",
    "Griswold's Heart",
    "Griswold's Redemption",
    "Griswold's Honor",
    "Trang-Oul's Guise",
    "Trang-Oul's Scales",
    "Trang-Oul's Wing",
    "Trang-Oul's Claws",
    "Trang-Oul's Girth",
    "M'avina's True Sight",
    "M'avina's Embrace",
    "M'avina's Icy Clutch",
    "M'avina's Tenet",
    "M'avina's Caster",
    "Telling of Beads",
    "Laying of Hands",
    "Rite of Passage",
    "Spiritual Custodian",
    "Credendum",
    "Dangoon's Teaching",
    "Heaven's Taebaek",
    "Haemosu's Adament",
    "Ondal's Almighty",
    "Guillaume's Face",
    "Wilhelm's Pride",
    "Magnus' Skin",
    "Wihtstan's Guard",
    "Hwanin's Splendor",
    "Hwanin's Refuge",
    "Hwanin's Seal",
    "Hwanin's Justice",
    "Sazabi's Cobalt Redeemer",
    "Sazabi's Ghost Liberator",
    "Sazabi's Mental Sheath",
    "Bul-Kathos' Sacred Charge",
    "Bul-Kathos' Tribal Guardian",
    "Cow King's Horns",
    "Cow King's Hide",
    "Cow King's Hoofs",
    "Naj's Puzzler",
    "Naj's Light Plate",
    "Naj's Circlet",
    "McAuley's Paragon",
    "McAuley's Riprap",
    "McAuley's Taboo",
    "McAuley's Superstition",
    "Warlord's Lust",
    "Warlord's Conquest",
    "Warlord's Mantle",
    "Warlord's Crushers",
    "Warlord's Authority",
    "Bane's Oathmaker",
    "Bane's Wraithskin",
    "Bane's Authority",
    "Horazon's Countenance",
    "Horazon's Dominion",
    "Horazon's Hold",
    "Horazon's Legacy",
    "Horazon's Secrets",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rune_gem_and_material_classifiers_match_slot_orders() {
        for code in RUNE_SLOT_ORDER {
            assert!(is_rune_code(code), "{code} should be rune");
            assert!(!is_gem_code(code));
            assert!(!is_material_code(code));
        }
        assert!(!is_rune_code(ItemCode::from_str_padded("r00")));
        assert!(!is_rune_code(ItemCode::from_str_padded("r34")));

        for code in GEM_SLOT_ORDER {
            assert!(is_gem_code(code), "{code} should be gem");
            assert!(!is_rune_code(code));
        }
        for code in MATERIAL_SLOT_ORDER {
            assert!(is_material_code(code), "{code} should be material");
            assert!(!is_rune_code(code));
        }
    }

    #[test]
    fn difficulty_and_skill_tabs() {
        assert_eq!(Difficulty::Hell.resist_penalty(true), -100);
        assert_eq!(Difficulty::Hell.resist_penalty(false), -50);
        assert_eq!(skill_tab_index(CharClass::Sorceress, 23), Some(2));
        assert_eq!(skill_tab_index(CharClass::Unknown(9), 0), None);
        assert_eq!(
            WAYPOINTS_BY_ACT
                .iter()
                .map(|(_, wps)| wps.len())
                .sum::<usize>(),
            39
        );
    }
}
