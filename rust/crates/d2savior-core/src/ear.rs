//! PvP ear item representation and bitstream serialization.

use crate::bit_io::{CharBits, read_null_terminated_str, write_null_terminated_str};
use crate::enums::CharClass;
use crate::ibitstream::{BitStreamError, IBitStream};
use crate::obitstream::OBitStream;
use crate::versions::SaveVersion;

/// PvP ear item payload storing the defeated player's class, level, and name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ear {
    pub class: CharClass,
    pub level: u8,
    pub name: String,
}

impl Default for Ear {
    fn default() -> Self {
        Self {
            class: CharClass::Amazon,
            level: 1,
            name: String::new(),
        }
    }
}

impl Ear {
    /// Deserialize an [`Ear`] payload from `bs` for the given save `version`.
    pub fn read(bs: &mut IBitStream<'_>, version: SaveVersion) -> Result<Self, BitStreamError> {
        let class = CharClass::from(bs.read_bits(3)? as u8);
        let level = bs.read_bits(7)? as u8;
        let (char_bits, max_len) = if version.is_ptr24_and_above() {
            (CharBits::Bits8, 60)
        } else {
            (CharBits::Bits7, 15)
        };
        let name = read_null_terminated_str(bs, char_bits, max_len)?;
        Ok(Self { class, level, name })
    }

    /// Serialize this [`Ear`] payload to `bs` for the given save `version`.
    pub fn write(&self, bs: &mut OBitStream, version: SaveVersion) -> Result<(), BitStreamError> {
        bs.write_bits(3, u64::from(self.class.raw()))?;
        bs.write_bits(7, u64::from(self.level))?;
        let char_bits = if version.is_ptr24_and_above() {
            CharBits::Bits8
        } else {
            CharBits::Bits7
        };
        write_null_terminated_str(bs, char_bits, &self.name)
    }

    /// Return `true` if the ear has a positive character level.
    #[must_use]
    pub const fn is_valid(&self) -> bool {
        self.level > 0
    }
}

#[cfg(test)]
mod tests {
    use super::Ear;
    use crate::enums::CharClass;
    use crate::ibitstream::IBitStream;
    use crate::obitstream::OBitStream;
    use crate::versions::SaveVersion;

    #[test]
    fn ear_roundtrip_legacy_and_d2r() {
        let ear = Ear {
            class: CharClass::Paladin,
            level: 88,
            name: "Smiter".into(),
        };
        assert!(ear.is_valid());

        for version in [SaveVersion::LOD, SaveVersion::D2R_1X, SaveVersion::D2R_3X] {
            let mut out = OBitStream::new();
            ear.write(&mut out, version).unwrap();
            let bytes = out.into_bytes();
            let mut inp = IBitStream::new(&bytes);
            assert_eq!(Ear::read(&mut inp, version).unwrap(), ear);
        }
    }
}
