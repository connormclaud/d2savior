//! Diablo II: Resurrected shared stash (`.d2i`) structures and bit-exact codec.

use std::collections::HashSet;

use thiserror::Error;

use crate::bit_io::write_padded_bytes;
use crate::constants::{
    AdvancedSubtype, GEM_LAYOUT, GEM_SLOT_ORDER, MATERIAL_LAYOUT, MATERIAL_SLOT_ORDER,
    NORMAL_LAYOUT, RUNE_LAYOUT, RUNE_SLOT_ORDER, STASH_TAB_HEADER_SIZE, STASH_TAB_MAGIC,
    StashTabType, is_gem_code, is_material_code, is_rune_code,
};
use crate::ibitstream::{BitStreamError, IBitStream};
use crate::item::{D2Item, ItemList};
use crate::loader::{DataError, GameData};
use crate::models::ItemCode;
use crate::obitstream::OBitStream;
use crate::versions::SaveVersion;

/// Errors returned while parsing or serializing shared stash (`.d2i`) files.
#[derive(Debug, Error)]
pub enum StashError {
    #[error("invalid stash tab magic: 0x{found:08X} (expected 0x{STASH_TAB_MAGIC:08X})")]
    InvalidMagic { found: u32 },
    #[error("invalid stash tab size: {size} bytes (minimum {STASH_TAB_HEADER_SIZE})")]
    InvalidTabSize { size: usize },
    #[error("serialized stash tab exceeds maximum u16 size: {size} bytes")]
    TabTooLarge { size: usize },
    #[error(transparent)]
    BitStream(#[from] BitStreamError),
    #[error(transparent)]
    Data(#[from] DataError),
}

/// Classify an Advanced (currency) stash tab's subtype from its items.
#[must_use]
pub fn classify_advanced_tab(items: &[D2Item]) -> AdvancedSubtype {
    let mut rune_count = 0usize;
    let mut gem_count = 0usize;
    let mut material_count = 0usize;
    for item in items {
        let code = item.code();
        if is_rune_code(code) {
            rune_count += 1;
        } else if is_gem_code(code) {
            gem_count += 1;
        } else if is_material_code(code) {
            material_count += 1;
        }
    }
    if rune_count == 0 && gem_count == 0 && material_count == 0 {
        return AdvancedSubtype::Unknown;
    }
    if rune_count >= gem_count && rune_count >= material_count {
        AdvancedSubtype::Rune
    } else if gem_count >= material_count {
        AdvancedSubtype::Gem
    } else {
        AdvancedSubtype::Material
    }
}

/// Return the base `(cols, rows)` grid layout for an [`AdvancedSubtype`].
#[must_use]
pub const fn advanced_layout(subtype: AdvancedSubtype) -> (usize, usize) {
    match subtype {
        AdvancedSubtype::Gem => GEM_LAYOUT,
        AdvancedSubtype::Rune => RUNE_LAYOUT,
        AdvancedSubtype::Material => MATERIAL_LAYOUT,
        AdvancedSubtype::Unknown => NORMAL_LAYOUT,
    }
}

/// Return the canonical ordered slot list for an [`AdvancedSubtype`].
#[must_use]
pub fn advanced_slot_order(subtype: AdvancedSubtype) -> Vec<ItemCode> {
    match subtype {
        AdvancedSubtype::Gem => GEM_SLOT_ORDER.to_vec(),
        AdvancedSubtype::Rune => RUNE_SLOT_ORDER.to_vec(),
        AdvancedSubtype::Material => MATERIAL_SLOT_ORDER.to_vec(),
        AdvancedSubtype::Unknown => GEM_SLOT_ORDER
            .iter()
            .chain(RUNE_SLOT_ORDER.iter())
            .chain(MATERIAL_SLOT_ORDER.iter())
            .copied()
            .collect(),
    }
}

/// Compute `(cols, rows, slot_order)` for rendering an advanced currency tab.
#[must_use]
pub fn compute_advanced_grid(
    items: &[D2Item],
    subtype: AdvancedSubtype,
) -> (usize, usize, Vec<ItemCode>) {
    let slot_order = advanced_slot_order(subtype);
    let (cols, base_rows) = advanced_layout(subtype);
    if items.is_empty() {
        return (cols, base_rows, slot_order);
    }

    let item_codes: HashSet<ItemCode> = items.iter().map(D2Item::code).collect();
    let matched = slot_order
        .iter()
        .filter(|code| item_codes.contains(code))
        .count();
    let unmatched = item_codes.len().saturating_sub(matched);
    let total_slots_needed = matched + unmatched;
    let min_rows = total_slots_needed.div_ceil(cols);
    (cols, base_rows.max(min_rows), slot_order)
}

/// Mutually exclusive body of a [`StashTab`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StashTabBody {
    Items(ItemList),
    Chronicle(Vec<u8>),
}

/// Single tab inside a D2R shared stash file (`.d2i`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StashTab {
    pub stash_format: u32,
    pub item_format: SaveVersion,
    pub gold: u32,
    pub season: u16,
    pub tab_type: StashTabType,
    pub reserved: [u8; 43],
    pub body: StashTabBody,
}

impl StashTab {
    /// Borrow the items in this tab (empty slice for Chronicle tabs).
    #[must_use]
    pub fn items(&self) -> &[D2Item] {
        match &self.body {
            StashTabBody::Items(list) => &list.items,
            StashTabBody::Chronicle(_) => &[],
        }
    }

    /// Deserialize a single [`StashTab`] from `bs`.
    pub fn read(bs: &mut IBitStream<'_>, game_data: &GameData) -> Result<Self, StashError> {
        let start_pos = bs.bytes_pos();

        let magic = bs.read_u32()?;
        if magic != STASH_TAB_MAGIC {
            return Err(StashError::InvalidMagic { found: magic });
        }

        let stash_format = bs.read_u32()?;
        let item_format = SaveVersion::new(bs.read_u32()?);
        let gold = bs.read_u32()?;
        let tab_size = usize::from(bs.read_u16()?);
        if tab_size < STASH_TAB_HEADER_SIZE {
            return Err(StashError::InvalidTabSize { size: tab_size });
        }
        let end_pos = start_pos
            .checked_add(tab_size)
            .filter(|&end| end <= bs.as_bytes().len())
            .ok_or(StashError::InvalidTabSize { size: tab_size })?;

        let season = bs.read_u16()?;
        let raw_tab_type = bs.read_u8()?;
        let reserved_slice = bs.read_bytes(43)?;
        let mut reserved = [0u8; 43];
        reserved.copy_from_slice(reserved_slice);

        let tab_type = if stash_format < 2 {
            StashTabType::Normal
        } else {
            StashTabType::from(raw_tab_type)
        };

        let vd = game_data.for_version(item_format);

        let body = if tab_type == StashTabType::Chronicle {
            let body_size = tab_size - STASH_TAB_HEADER_SIZE;
            StashTabBody::Chronicle(bs.read_bytes(body_size)?.to_vec())
        } else {
            let list = ItemList::read(bs, item_format, vd)?;
            StashTabBody::Items(list)
        };

        bs.seek_bytes(end_pos)?;

        Ok(Self {
            stash_format,
            item_format,
            gold,
            season,
            tab_type,
            reserved,
            body,
        })
    }

    /// Serialize this [`StashTab`] into bytes with its 16-bit `tab_size` field patched at offset 16.
    pub fn to_bytes(&self, game_data: &GameData) -> Result<Vec<u8>, StashError> {
        let mut bs = OBitStream::new();
        bs.write_u32(STASH_TAB_MAGIC);
        bs.write_u32(self.stash_format);
        bs.write_u32(self.item_format.raw());
        bs.write_u32(self.gold);
        bs.write_u16(0); // patched below
        bs.write_u16(self.season);
        bs.write_u8(self.tab_type.raw());
        write_padded_bytes(&mut bs, 43, &self.reserved);

        let vd = game_data.for_version(self.item_format);
        match &self.body {
            StashTabBody::Chronicle(raw) => bs.write_bytes(raw),
            StashTabBody::Items(list) => list.write(&mut bs, self.item_format, vd)?,
        }

        let mut bytes = bs.into_bytes();
        let tab_size = u16::try_from(bytes.len())
            .map_err(|_| StashError::TabTooLarge { size: bytes.len() })?;
        bytes[16..18].copy_from_slice(&tab_size.to_le_bytes());
        Ok(bytes)
    }
}

/// Complete Diablo II: Resurrected shared stash file (`.d2i`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SharedStash {
    pub tabs: Vec<StashTab>,
}

impl SharedStash {
    /// Parse a `.d2i` shared stash from raw bytes.
    pub fn from_bytes(bytes: &[u8], game_data: &GameData) -> Result<Self, StashError> {
        let mut bs = IBitStream::new(bytes);
        let mut tabs = Vec::new();
        while bs.remaining() >= STASH_TAB_HEADER_SIZE * 8 {
            tabs.push(StashTab::read(&mut bs, game_data)?);
        }
        Ok(Self { tabs })
    }

    /// Serialize this [`SharedStash`] back to `.d2i` bytes.
    pub fn to_bytes(&self, game_data: &GameData) -> Result<Vec<u8>, StashError> {
        let mut out = Vec::new();
        for tab in &self.tabs {
            out.extend_from_slice(&tab.to_bytes(game_data)?);
        }
        Ok(out)
    }

    #[must_use]
    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    #[must_use]
    pub fn tab(&self, index: usize) -> Option<&StashTab> {
        self.tabs.get(index)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    #[test]
    fn shared_stash_fixture_roundtrips_byte_for_byte() {
        let root = repo_root();
        let gd = GameData::load_from_dir(root.join("data")).unwrap();
        let raw = fs::read(root.join("tests/fixtures/ModernSharedStashSoftCoreV2.d2i")).unwrap();

        let stash = SharedStash::from_bytes(&raw, &gd).expect("stash fixture should parse");
        assert!(stash.tab_count() >= 3);
        let total_items: usize = stash.tabs.iter().map(|t| t.items().len()).sum();
        assert!(total_items > 0);

        let reserialized = stash.to_bytes(&gd).expect("stash should reserialize");
        assert_eq!(
            reserialized, raw,
            "ModernSharedStashSoftCoreV2.d2i must round-trip byte-for-byte"
        );
    }

    #[test]
    fn corrupt_zero_tab_size_returns_error_instead_of_looping() {
        let root = repo_root();
        let gd = GameData::load_from_dir(root.join("data")).unwrap();
        let mut corrupt = vec![0u8; STASH_TAB_HEADER_SIZE];
        corrupt[0..4].copy_from_slice(&STASH_TAB_MAGIC.to_le_bytes());
        let err = SharedStash::from_bytes(&corrupt, &gd).unwrap_err();
        assert!(matches!(err, StashError::InvalidTabSize { size: 0 }));
    }

    #[test]
    fn truncated_and_bad_magic_stash_inputs_return_errors() {
        let root = repo_root();
        let gd = GameData::load_from_dir(root.join("data")).unwrap();

        // Bad magic at start of stash tab.
        let bad_magic = vec![0xABu8; STASH_TAB_HEADER_SIZE];
        assert!(SharedStash::from_bytes(&bad_magic, &gd).is_err());

        // Fewer than a full tab header yields 0 tabs without panicking.
        let raw = fs::read(root.join("tests/fixtures/ModernSharedStashSoftCoreV2.d2i")).unwrap();
        assert_eq!(
            SharedStash::from_bytes(&raw[..8], &gd).unwrap().tab_count(),
            0
        );
        assert_eq!(
            SharedStash::from_bytes(&raw[..STASH_TAB_HEADER_SIZE - 1], &gd)
                .unwrap()
                .tab_count(),
            0
        );

        // Truncated inside a tab body (past header) must error cleanly.
        assert!(SharedStash::from_bytes(&raw[..STASH_TAB_HEADER_SIZE + 4], &gd).is_err());
    }
}
