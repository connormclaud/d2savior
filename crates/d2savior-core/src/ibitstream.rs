//! Zero-copy little-endian binary input bit stream.

use std::fmt;

use thiserror::Error;

/// Errors returned by bit-stream read/write and Huffman codec operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum BitStreamError {
    /// Fewer bits remain in the stream than requested.
    #[error("not enough bits remaining: requested {requested}, remaining {remaining}")]
    UnexpectedEof { requested: usize, remaining: usize },
    /// Requested bit width exceeds the supported range.
    #[error("bit width {num_bits} exceeds maximum {max_bits}")]
    BitWidthOutOfRange { num_bits: usize, max_bits: usize },
    /// Seek target lies outside `[0, bit_len]`.
    #[error("bit offset {offset} out of range [0, {max_bits}]")]
    OffsetOutOfRange { offset: usize, max_bits: usize },
    /// Byte-aligned slice read attempted while cursor was mid-byte.
    #[error("byte-aligned read attempted at sub-byte bit offset {bits_pos}")]
    UnalignedRead { bits_pos: usize },
    /// Corrupt bitstream hit an invalid branch in the D2R Huffman tree.
    #[error("invalid Huffman bit sequence")]
    InvalidHuffmanCode,
    /// Attempted to Huffman-encode a character outside the D2R item-code alphabet.
    #[error("character 0x{0:02x} has no D2R Huffman encoding")]
    UnsupportedHuffmanChar(u8),
}

/// Little-endian bit-level reader borrowing a byte slice.
///
/// Intentionally `Clone` (for speculative parsing/bookmarking) but not `Copy`, so passing
/// a stream by value cannot silently discard cursor advancement.
#[derive(Debug, Clone)]
pub struct IBitStream<'a> {
    data: &'a [u8],
    offset: usize,
}

impl<'a> IBitStream<'a> {
    /// Create a new bit reader over `data` positioned at bit 0.
    #[must_use]
    pub const fn new(data: &'a [u8]) -> Self {
        Self { data, offset: 0 }
    }

    /// Underlying borrowed byte slice.
    #[must_use]
    pub const fn as_bytes(&self) -> &'a [u8] {
        self.data
    }

    /// Total length of the stream in bits.
    #[must_use]
    pub const fn bit_len(&self) -> usize {
        self.data.len() * 8
    }

    /// Current bit offset from the start of the stream.
    #[must_use]
    pub const fn offset(&self) -> usize {
        self.offset
    }

    /// Current byte index (`offset / 8`).
    #[must_use]
    pub const fn bytes_pos(&self) -> usize {
        self.offset >> 3
    }

    /// Current bit index within the current byte (`offset % 8`).
    #[must_use]
    pub const fn bits_pos(&self) -> usize {
        self.offset & 7
    }

    /// Number of unread bits remaining.
    #[must_use]
    pub const fn remaining(&self) -> usize {
        self.bit_len().saturating_sub(self.offset)
    }

    /// Return `true` if all bits have been consumed.
    #[must_use]
    pub const fn is_end(&self) -> bool {
        self.offset >= self.bit_len()
    }

    /// Seek to an absolute bit offset within `[0, bit_len()]`.
    pub fn seek_bits(&mut self, bit_offset: usize) -> Result<(), BitStreamError> {
        let max_bits = self.bit_len();
        if bit_offset > max_bits {
            return Err(BitStreamError::OffsetOutOfRange {
                offset: bit_offset,
                max_bits,
            });
        }
        self.offset = bit_offset;
        Ok(())
    }

    /// Seek to an absolute byte offset.
    pub fn seek_bytes(&mut self, byte_offset: usize) -> Result<(), BitStreamError> {
        let bit_offset = byte_offset
            .checked_mul(8)
            .ok_or(BitStreamError::OffsetOutOfRange {
                offset: usize::MAX,
                max_bits: self.bit_len(),
            })?;
        self.seek_bits(bit_offset)
    }

    /// Seek backward by `num_bytes` bytes (preserving sub-byte bit offset).
    pub fn seek_back_bytes(&mut self, num_bytes: usize) -> Result<(), BitStreamError> {
        let delta = num_bytes
            .checked_mul(8)
            .ok_or(BitStreamError::OffsetOutOfRange {
                offset: 0,
                max_bits: self.bit_len(),
            })?;
        let new_offset =
            self.offset
                .checked_sub(delta)
                .ok_or(BitStreamError::OffsetOutOfRange {
                    offset: 0,
                    max_bits: self.bit_len(),
                })?;
        self.offset = new_offset;
        Ok(())
    }

    /// Advance to the next byte boundary if not already byte-aligned.
    pub fn align_byte(&mut self) {
        let rem = self.bits_pos();
        if rem > 0 {
            self.offset = (self.offset + (8 - rem)).min(self.bit_len());
        }
    }

    /// Peek `num_bits` (0..=64) in little-endian bit order without advancing the cursor.
    pub fn peek(&self, num_bits: usize) -> Result<u64, BitStreamError> {
        if num_bits == 0 {
            return Ok(0);
        }
        if num_bits > 64 {
            return Err(BitStreamError::BitWidthOutOfRange {
                num_bits,
                max_bits: 64,
            });
        }
        let remaining = self.remaining();
        if num_bits > remaining {
            return Err(BitStreamError::UnexpectedEof {
                requested: num_bits,
                remaining,
            });
        }

        let byte_start = self.offset >> 3;
        let bit_shift = self.offset & 7;
        let byte_end = (self.offset + num_bits).div_ceil(8);
        let chunk = &self.data[byte_start..byte_end];

        let mut acc: u128 = 0;
        for (i, &b) in chunk.iter().enumerate() {
            acc |= u128::from(b) << (i * 8);
        }
        let shifted = acc >> bit_shift;
        let mask: u128 = if num_bits == 64 {
            u128::from(u64::MAX)
        } else {
            (1u128 << num_bits) - 1
        };
        Ok(u64::try_from(shifted & mask).expect("masked to <= 64 bits"))
    }

    /// Read `num_bits` (0..=64) in little-endian bit order and advance the cursor.
    pub fn read_bits(&mut self, num_bits: usize) -> Result<u64, BitStreamError> {
        let val = self.peek(num_bits)?;
        self.offset += num_bits;
        Ok(val)
    }

    /// Read `num_bits` (0..=8) as a `u8`.
    pub fn read_bits_u8(&mut self, num_bits: usize) -> Result<u8, BitStreamError> {
        if num_bits > 8 {
            return Err(BitStreamError::BitWidthOutOfRange {
                num_bits,
                max_bits: 8,
            });
        }
        Ok(u8::try_from(self.read_bits(num_bits)?).expect("num_bits <= 8"))
    }

    /// Read `num_bits` (0..=16) as a `u16`.
    pub fn read_bits_u16(&mut self, num_bits: usize) -> Result<u16, BitStreamError> {
        if num_bits > 16 {
            return Err(BitStreamError::BitWidthOutOfRange {
                num_bits,
                max_bits: 16,
            });
        }
        Ok(u16::try_from(self.read_bits(num_bits)?).expect("num_bits <= 16"))
    }

    /// Read `num_bits` (0..=32) as a `u32`.
    pub fn read_bits_u32(&mut self, num_bits: usize) -> Result<u32, BitStreamError> {
        if num_bits > 32 {
            return Err(BitStreamError::BitWidthOutOfRange {
                num_bits,
                max_bits: 32,
            });
        }
        Ok(u32::try_from(self.read_bits(num_bits)?).expect("num_bits <= 32"))
    }

    /// Read a single bit as `bool`.
    pub fn read_bool(&mut self) -> Result<bool, BitStreamError> {
        Ok(self.read_bits(1)? != 0)
    }

    /// Read an 8-bit unsigned integer.
    pub fn read_u8(&mut self) -> Result<u8, BitStreamError> {
        self.read_bits_u8(8)
    }

    /// Read a 16-bit little-endian unsigned integer.
    pub fn read_u16(&mut self) -> Result<u16, BitStreamError> {
        self.read_bits_u16(16)
    }

    /// Read a 32-bit little-endian unsigned integer.
    pub fn read_u32(&mut self) -> Result<u32, BitStreamError> {
        self.read_bits_u32(32)
    }

    /// Read `count` bytes as a zero-copy borrowed slice. Requires the cursor to be byte-aligned.
    pub fn read_bytes(&mut self, count: usize) -> Result<&'a [u8], BitStreamError> {
        if self.bits_pos() != 0 {
            return Err(BitStreamError::UnalignedRead {
                bits_pos: self.bits_pos(),
            });
        }
        if count == 0 {
            return Ok(&[]);
        }
        let start = self.bytes_pos();
        let end = start
            .checked_add(count)
            .ok_or(BitStreamError::UnexpectedEof {
                requested: count.saturating_mul(8),
                remaining: self.remaining(),
            })?;
        if end > self.data.len() {
            return Err(BitStreamError::UnexpectedEof {
                requested: count.saturating_mul(8),
                remaining: self.remaining(),
            });
        }
        self.offset += count * 8;
        Ok(&self.data[start..end])
    }

    /// Read `length` bytes (8 bits each, supporting unaligned offsets) into a `Vec<u8>`.
    pub fn read_unaligned_bytes(&mut self, length: usize) -> Result<Vec<u8>, BitStreamError> {
        let remaining_bytes = self.remaining() / 8;
        if length > remaining_bytes {
            return Err(BitStreamError::UnexpectedEof {
                requested: length.saturating_mul(8),
                remaining: self.remaining(),
            });
        }
        let mut out = Vec::with_capacity(length);
        for _ in 0..length {
            out.push(self.read_u8()?);
        }
        Ok(out)
    }

    /// Read `length` 8-bit Latin-1 (ISO-8859-1) characters.
    pub fn read_latin1_string(&mut self, length: usize) -> Result<String, BitStreamError> {
        let remaining_bytes = self.remaining() / 8;
        if length > remaining_bytes {
            return Err(BitStreamError::UnexpectedEof {
                requested: length.saturating_mul(8),
                remaining: self.remaining(),
            });
        }
        let mut out = String::with_capacity(length);
        for _ in 0..length {
            out.push(char::from(self.read_u8()?));
        }
        Ok(out)
    }

    /// Skip `num_bits` forward without decoding them.
    pub fn skip(&mut self, num_bits: usize) -> Result<(), BitStreamError> {
        let remaining = self.remaining();
        if num_bits > remaining {
            return Err(BitStreamError::UnexpectedEof {
                requested: num_bits,
                remaining,
            });
        }
        self.offset += num_bits;
        Ok(())
    }

    /// Construct the LSB-first ASCII bit string (`'0'` / `'1'`) for debugging.
    #[must_use]
    pub fn to_bit_string(&self) -> String {
        let mut out = String::with_capacity(self.bit_len());
        for &byte in self.data {
            for bit in 0..8 {
                out.push(if (byte >> bit) & 1 != 0 { '1' } else { '0' });
            }
        }
        out
    }
}

impl fmt::Display for IBitStream<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "<IBitStream offset={} len={}>",
            self.offset,
            self.bit_len()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{BitStreamError, IBitStream};

    #[test]
    fn empty_stream() {
        let stream = IBitStream::new(&[]);
        assert_eq!(stream.to_bit_string(), "");
        assert_eq!(stream.to_string(), "<IBitStream offset=0 len=0>");
        assert_eq!(stream.bit_len(), 0);
        assert_eq!(stream.offset(), 0);
        assert_eq!(stream.remaining(), 0);
        assert!(stream.is_end());
    }

    #[test]
    fn single_and_multi_bit_reads() {
        let mut s = IBitStream::new(&[0x76]);
        assert_eq!(s.to_bit_string(), "01101110");
        assert_eq!(s.read_bits(0).unwrap(), 0);
        assert_eq!(s.offset(), 0);
        assert_eq!(s.peek(8).unwrap(), 0x76);
        assert_eq!(s.read_u8().unwrap(), 0x76);
        assert!(s.is_end());

        let mut s9 = IBitStream::new(&[0x76, 0x07]);
        assert_eq!(s9.read_bits(9).unwrap(), 374);
        assert_eq!(s9.offset(), 9);

        let mut s32 = IBitStream::new(&[0xF8, 0xF4, 0xF2, 0xF1]);
        assert_eq!(s32.read_u32().unwrap(), 4_059_231_480);

        let mut s_seq = IBitStream::new(&[0x19, 0x0E]);
        assert_eq!(s_seq.read_bits(3).unwrap(), 0b001);
        assert_eq!(s_seq.read_bits(6).unwrap(), 0b000011);
        assert_eq!(s_seq.read_bits(4).unwrap(), 0b0111);
    }

    #[test]
    fn read_64_bits_unaligned() {
        let data = [0xAA, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];
        let mut s = IBitStream::new(&data);
        let _ = s.read_bits(4).unwrap();
        let val = s.read_bits(64).unwrap();
        assert_eq!(val, 0x8776_6554_4332_211A);
    }

    #[test]
    fn string_bytes_seek_and_align() {
        let mut s = IBitStream::new(&[0x30, 0x31, 0x32, 0x20]);
        assert_eq!(s.read_latin1_string(4).unwrap(), "012 ");
        assert_eq!(s.offset(), 32);

        s.seek_bytes(1).unwrap();
        assert_eq!(s.read_bytes(2).unwrap(), &[0x31, 0x32]);
        s.seek_back_bytes(1).unwrap();
        assert_eq!(s.bytes_pos(), 2);

        s.seek_bits(3).unwrap();
        assert_eq!(s.bits_pos(), 3);
        assert_eq!(
            s.read_bytes(1),
            Err(BitStreamError::UnalignedRead { bits_pos: 3 })
        );
        s.align_byte();
        assert_eq!(s.offset(), 8);
        s.align_byte();
        assert_eq!(s.offset(), 8);
    }

    #[test]
    fn errors_and_huge_lengths_never_panic() {
        let mut s = IBitStream::new(&[0x76]);
        assert_eq!(
            s.read_bits(9),
            Err(BitStreamError::UnexpectedEof {
                requested: 9,
                remaining: 8,
            })
        );
        assert_eq!(
            s.read_bits(65),
            Err(BitStreamError::BitWidthOutOfRange {
                num_bits: 65,
                max_bits: 64,
            })
        );
        assert_eq!(
            s.seek_bits(9),
            Err(BitStreamError::OffsetOutOfRange {
                offset: 9,
                max_bits: 8,
            })
        );
        assert!(s.read_bytes(usize::MAX / 2).is_err());
        assert!(s.read_unaligned_bytes(usize::MAX).is_err());
        assert!(s.read_latin1_string(usize::MAX).is_err());
        assert!(s.seek_back_bytes(1).is_err());
        assert!(s.skip(9).is_err());
    }
}
