//! Reusable bit-level read/write helpers shared across save, item, and stash codecs.
//!
//! Unlike Python's bidirectional `BitIO` ABC (which required `NotImplementedError` stubs on
//! writers), Rust codecs use [`IBitStream`] for reading (`-> Result<Self, _>`) and
//! [`OBitStream`] for immutable writing (`&self -> Result<(), _>`), sharing these focused helpers.

use std::borrow::Cow;

use crate::ibitstream::{BitStreamError, IBitStream};
use crate::obitstream::OBitStream;

/// Character bit width used by null-terminated Diablo II bitstream strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CharBits {
    /// Legacy 7-bit ASCII encoding (pre-D2R 2.4).
    Bits7,
    /// Modern 8-bit UTF-8 encoding (D2R 2.4+).
    Bits8,
}

impl CharBits {
    #[must_use]
    pub const fn as_usize(self) -> usize {
        match self {
            Self::Bits7 => 7,
            Self::Bits8 => 8,
        }
    }
}

/// Write a 1-bit presence flag followed by `num_bits` when `value` is `Some`.
pub fn write_opt_bits(
    bs: &mut OBitStream,
    num_bits: usize,
    value: Option<u64>,
) -> Result<(), BitStreamError> {
    match value {
        Some(v) => {
            bs.write_bool(true);
            bs.write_bits(num_bits, v)
        }
        None => {
            bs.write_bool(false);
            Ok(())
        }
    }
}

/// Read a 1-bit presence flag followed by `num_bits` (<= 8) if present.
pub fn read_opt_bits_u8(
    bs: &mut IBitStream<'_>,
    num_bits: usize,
) -> Result<Option<u8>, BitStreamError> {
    if bs.read_bool()? {
        Ok(Some(bs.read_bits_u8(num_bits)?))
    } else {
        Ok(None)
    }
}

/// Read a 1-bit presence flag followed by `num_bits` (<= 16) if present.
pub fn read_opt_bits_u16(
    bs: &mut IBitStream<'_>,
    num_bits: usize,
) -> Result<Option<u16>, BitStreamError> {
    if bs.read_bool()? {
        Ok(Some(bs.read_bits_u16(num_bits)?))
    } else {
        Ok(None)
    }
}

/// Read a null-terminated string encoded with `char_bits` (`Bits7` for legacy, `Bits8` for
/// D2R 2.4+), reading at most `max_len` characters. Decodes as UTF-8 with Latin-1 fallback.
pub fn read_null_terminated_str(
    bs: &mut IBitStream<'_>,
    char_bits: CharBits,
    max_len: usize,
) -> Result<String, BitStreamError> {
    let width = char_bits.as_usize();
    let mut raw = Vec::with_capacity(max_len.min(64));
    for _ in 0..max_len {
        let ch = bs.read_bits_u8(width)?;
        if ch == 0 {
            break;
        }
        raw.push(ch);
    }
    match String::from_utf8(raw) {
        Ok(s) => Ok(s),
        Err(err) => Ok(err.into_bytes().into_iter().map(char::from).collect()),
    }
}

/// Write a null-terminated UTF-8 byte string using `char_bits` per byte.
pub fn write_null_terminated_str(
    bs: &mut OBitStream,
    char_bits: CharBits,
    s: &str,
) -> Result<(), BitStreamError> {
    let width = char_bits.as_usize();
    for &b in s.as_bytes() {
        bs.write_bits(width, u64::from(b))?;
    }
    bs.write_bits(width, 0)
}

/// Write exactly `count` bytes from `data`, right-padding with `0x00` or truncating as needed.
pub fn write_padded_bytes(bs: &mut OBitStream, count: usize, data: &[u8]) {
    let n = data.len().min(count);
    bs.write_bytes(&data[..n]);
    for _ in n..count {
        bs.write_u8(0);
    }
}

/// Decode bytes as UTF-8 (borrowing when valid), falling back to Latin-1 (ISO-8859-1).
#[must_use]
pub fn decode_utf8_or_latin1(bytes: &[u8]) -> Cow<'_, str> {
    match std::str::from_utf8(bytes) {
        Ok(s) => Cow::Borrowed(s),
        Err(_) => Cow::Owned(bytes.iter().map(|&b| char::from(b)).collect()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opt_bits_roundtrip() {
        let mut out = OBitStream::new();
        write_opt_bits(&mut out, 11, None).unwrap();
        write_opt_bits(&mut out, 11, Some(0x5A5)).unwrap();
        let bytes = out.into_bytes();

        let mut inp = IBitStream::new(&bytes);
        assert_eq!(read_opt_bits_u16(&mut inp, 11).unwrap(), None);
        assert_eq!(read_opt_bits_u16(&mut inp, 11).unwrap(), Some(0x5A5));
    }

    #[test]
    fn null_terminated_str_7bit_and_8bit_roundtrip() {
        let mut out7 = OBitStream::new();
        write_null_terminated_str(&mut out7, CharBits::Bits7, "Hero").unwrap();
        let bytes7 = out7.into_bytes();
        let mut inp7 = IBitStream::new(&bytes7);
        assert_eq!(
            read_null_terminated_str(&mut inp7, CharBits::Bits7, 15).unwrap(),
            "Hero"
        );

        let mut out8 = OBitStream::new();
        write_null_terminated_str(&mut out8, CharBits::Bits8, "Sorc™").unwrap();
        let bytes8 = out8.into_bytes();
        let mut inp8 = IBitStream::new(&bytes8);
        assert_eq!(
            read_null_terminated_str(&mut inp8, CharBits::Bits8, 60).unwrap(),
            "Sorc™"
        );
    }

    #[test]
    fn latin1_fallback_and_padded_bytes() {
        assert_eq!(decode_utf8_or_latin1(b"ascii"), Cow::Borrowed("ascii"));
        assert_eq!(decode_utf8_or_latin1(&[0xE9]), "é");

        let mut out = OBitStream::new();
        write_padded_bytes(&mut out, 4, b"AB");
        assert_eq!(out.into_bytes(), b"AB\0\0");
    }
}
