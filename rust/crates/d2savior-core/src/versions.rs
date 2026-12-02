//! Save-format version representation and capability predicates.

use std::fmt;

/// Diablo II / Diablo II: Resurrected save-file format version.
///
/// Stored as a 32-bit unsigned integer in `.d2s` and `.d2i` headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SaveVersion(u32);

impl SaveVersion {
    /// Diablo II 1.00–1.06 (`0x47`, 71).
    pub const CLASSIC_100: Self = Self(0x47);
    /// D2R realm data threshold (`0x56`, 86): versions above this use realm data vs timestamp.
    pub const REALM_DATA: Self = Self(0x56);
    /// Diablo II 1.07–1.08 (`0x57`, 87).
    pub const CLASSIC_107: Self = Self(0x57);
    /// Diablo II 1.09 (`0x59`, 89).
    pub const CLASSIC_109: Self = Self(0x59);
    /// LoD 1.09 (`0x5C`, 92): versions above this add compact quest difficulty checks.
    pub const LOD_109: Self = Self(0x5C);
    /// Realm-word threshold (`0x5D`, 93): versions above this store 3 realm dwords instead of 2.
    pub const REALM_3: Self = Self(0x5D);
    /// LoD 1.10–1.14d (`0x60`, 96): versions above this store 4 realm dwords and drop gem magic.
    pub const LOD: Self = Self(0x60);

    /// D2R 1.0 (`0x61`, 97): Huffman item codes and `ItemStatCost` property widths.
    pub const D2R: Self = Self(0x61);
    /// D2R 2.4+ (`0x62`, 98): 8-bit UTF-8 character, ear, and personalized names.
    pub const D2R_PTR24: Self = Self(0x62);
    /// D2R 2.5+ / v1.x (`0x63`, 99): versions above this add stash stack size.
    pub const D2R_1X: Self = Self(0x63);
    /// Stash stack presence-bit threshold (`0x65`, 101): versions above this prefix stash stack size with a presence bit.
    pub const D2R_STASH_STACK_FLAG: Self = Self(0x65);
    /// D2R 3.x / Reign of the Warlock (`0x69`, 105).
    pub const D2R_3X: Self = Self(0x69);

    /// Known valid Diablo II / D2R save versions, newest first.
    pub const VALID_VERSIONS: [Self; 9] = [
        Self::D2R_3X,
        Self::D2R_1X,
        Self::D2R_PTR24,
        Self::D2R,
        Self::LOD,
        Self::LOD_109,
        Self::CLASSIC_109,
        Self::CLASSIC_107,
        Self::CLASSIC_100,
    ];

    /// Construct a `SaveVersion` from its raw 32-bit header value.
    #[must_use]
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    /// Return the underlying 32-bit version number.
    #[must_use]
    pub const fn raw(self) -> u32 {
        self.0
    }

    /// Return `true` if this is one of the known valid save versions.
    #[must_use]
    pub const fn is_valid(self) -> bool {
        matches!(
            self,
            Self::D2R_3X
                | Self::D2R_1X
                | Self::D2R_PTR24
                | Self::D2R
                | Self::LOD
                | Self::LOD_109
                | Self::CLASSIC_109
                | Self::CLASSIC_107
                | Self::CLASSIC_100
        )
    }

    /// Return `self` if valid, otherwise fall back to [`SaveVersion::D2R_1X`].
    #[must_use]
    pub const fn or_default_d2r(self) -> Self {
        if self.is_valid() { self } else { Self::D2R_1X }
    }

    /// Return `true` for Diablo II: Resurrected save versions (`>= 0x61`).
    #[must_use]
    pub const fn is_d2r(self) -> bool {
        self.0 >= Self::D2R.0
    }

    /// Return `true` for D2R 2.4+ versions (`>= 0x62`).
    #[must_use]
    pub const fn is_ptr24_and_above(self) -> bool {
        self.0 >= Self::D2R_PTR24.0
    }

    /// Return `true` for D2R 3.x / Reign of the Warlock versions (`>= 0x69`).
    #[must_use]
    pub const fn is_d2r_3x(self) -> bool {
        self.0 >= Self::D2R_3X.0
    }

    /// Return the number of 32-bit realm-data words stored for this save version.
    #[must_use]
    pub const fn realm_data_word_count(self) -> usize {
        if self.0 > Self::LOD.0 {
            4
        } else if self.0 > Self::REALM_3.0 {
            3
        } else {
            2
        }
    }
}

impl From<u32> for SaveVersion {
    fn from(raw: u32) -> Self {
        Self(raw)
    }
}

impl From<SaveVersion> for u32 {
    fn from(version: SaveVersion) -> Self {
        version.0
    }
}

impl fmt::Display for SaveVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "0x{:02x}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::SaveVersion;

    #[test]
    fn valid_versions_recognized() {
        for version in SaveVersion::VALID_VERSIONS {
            assert!(version.is_valid(), "{version} should be valid");
        }
        assert!(!SaveVersion::new(0).is_valid());
        assert!(!SaveVersion::new(0x64).is_valid());
        assert!(!SaveVersion::new(0xFF).is_valid());
    }

    #[test]
    fn capability_predicates() {
        assert!(!SaveVersion::LOD.is_d2r());
        assert!(SaveVersion::D2R.is_d2r());
        assert!(!SaveVersion::D2R.is_ptr24_and_above());
        assert!(SaveVersion::D2R_PTR24.is_ptr24_and_above());
        assert!(!SaveVersion::D2R_1X.is_d2r_3x());
        assert!(SaveVersion::D2R_3X.is_d2r_3x());

        // Legacy 0x60..=0x62 boundaries and unknown fallback.
        assert_eq!(SaveVersion::new(0x60), SaveVersion::LOD);
        assert_eq!(SaveVersion::new(0x61), SaveVersion::D2R);
        assert_eq!(SaveVersion::new(0x62), SaveVersion::D2R_PTR24);
        assert_eq!(SaveVersion::new(0x60).or_default_d2r(), SaveVersion::LOD);
        assert_eq!(SaveVersion::new(0x99).or_default_d2r(), SaveVersion::D2R_1X);
    }

    #[test]
    fn realm_data_word_counts() {
        assert_eq!(SaveVersion::CLASSIC_100.realm_data_word_count(), 2);
        assert_eq!(SaveVersion::REALM_3.realm_data_word_count(), 2);
        assert_eq!(SaveVersion::LOD.realm_data_word_count(), 3);
        assert_eq!(SaveVersion::D2R.realm_data_word_count(), 4);
        assert_eq!(SaveVersion::D2R_3X.realm_data_word_count(), 4);
    }

    #[test]
    fn display_and_conversions() {
        let v = SaveVersion::from(0x69);
        assert_eq!(v, SaveVersion::D2R_3X);
        assert_eq!(u32::from(v), 0x69);
        assert_eq!(v.to_string(), "0x69");
    }
}
