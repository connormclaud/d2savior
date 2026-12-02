//! Rare/crafted item affix name structures and gold pile quantity codec.

use crate::bit_io::{read_opt_bits, write_opt_bits};
use crate::ibitstream::{BitStreamError, IBitStream};
use crate::obitstream::OBitStream;

/// Rare and crafted item name/affix structure (two 8-bit name IDs + up to 3 prefix/suffix pairs).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LongName {
    pub name_1: u8,
    pub name_2: u8,
    pub prefixes: [Option<u16>; 3],
    pub suffixes: [Option<u16>; 3],
}

impl LongName {
    /// Deserialize a [`LongName`] from `bs`.
    pub fn read(bs: &mut IBitStream<'_>) -> Result<Self, BitStreamError> {
        let name_1 = bs.read_u8()?;
        let name_2 = bs.read_u8()?;
        let mut prefixes = [None; 3];
        let mut suffixes = [None; 3];
        for i in 0..3 {
            prefixes[i] = read_opt_bits(bs, 11)?.map(|v| v as u16);
            suffixes[i] = read_opt_bits(bs, 11)?.map(|v| v as u16);
        }
        Ok(Self {
            name_1,
            name_2,
            prefixes,
            suffixes,
        })
    }

    /// Serialize this [`LongName`] to `bs`.
    pub fn write(&self, bs: &mut OBitStream) -> Result<(), BitStreamError> {
        bs.write_u8(self.name_1);
        bs.write_u8(self.name_2);
        for i in 0..3 {
            write_opt_bits(bs, 11, self.prefixes[i].map(u64::from))?;
            write_opt_bits(bs, 11, self.suffixes[i].map(u64::from))?;
        }
        Ok(())
    }
}

/// Gold pile quantity structure (1-bit flag + 12-bit quantity).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GoldQuantity {
    pub is_not_gold: bool,
    pub quantity: u16,
}

impl GoldQuantity {
    /// Deserialize a [`GoldQuantity`] from `bs`.
    pub fn read(bs: &mut IBitStream<'_>) -> Result<Self, BitStreamError> {
        let is_not_gold = bs.read_bool()?;
        let quantity = bs.read_bits(12)? as u16;
        Ok(Self {
            is_not_gold,
            quantity,
        })
    }

    /// Serialize this [`GoldQuantity`] to `bs`.
    pub fn write(&self, bs: &mut OBitStream) -> Result<(), BitStreamError> {
        bs.write_bool(self.is_not_gold);
        bs.write_bits(12, u64::from(self.quantity))
    }
}

#[cfg(test)]
mod tests {
    use super::{GoldQuantity, LongName};
    use crate::ibitstream::IBitStream;
    use crate::obitstream::OBitStream;

    #[test]
    fn long_name_roundtrip() {
        let name = LongName {
            name_1: 12,
            name_2: 34,
            prefixes: [Some(101), None, Some(2047)],
            suffixes: [None, Some(512), Some(7)],
        };
        let mut out = OBitStream::new();
        name.write(&mut out).unwrap();
        let bytes = out.into_bytes();

        let mut inp = IBitStream::new(&bytes);
        assert_eq!(LongName::read(&mut inp).unwrap(), name);
    }

    #[test]
    fn gold_quantity_roundtrip() {
        let gold = GoldQuantity {
            is_not_gold: true,
            quantity: 2500,
        };
        let mut out = OBitStream::new();
        gold.write(&mut out).unwrap();
        let bytes = out.into_bytes();

        let mut inp = IBitStream::new(&bytes);
        assert_eq!(GoldQuantity::read(&mut inp).unwrap(), gold);
    }
}
