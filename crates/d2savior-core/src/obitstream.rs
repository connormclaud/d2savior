//! Little-endian binary output bit stream.

use std::fmt::{self, Write as _};
use std::io;

use crate::ibitstream::BitStreamError;

/// Little-endian bit-level writer backed by a `Vec<u8>`.
#[derive(Debug, Clone, Default)]
pub struct OBitStream {
    bytes: Vec<u8>,
    buffer: u128,
    bits_pos: usize,
}

impl OBitStream {
    /// Create an empty output bit stream.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            bytes: Vec::new(),
            buffer: 0,
            bits_pos: 0,
        }
    }

    /// Create an empty output bit stream with pre-allocated byte capacity.
    #[must_use]
    pub fn with_capacity(bytes_capacity: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(bytes_capacity),
            buffer: 0,
            bits_pos: 0,
        }
    }

    /// Total number of written bits (committed bytes + pending partial byte).
    #[must_use]
    pub const fn bit_len(&self) -> usize {
        self.bytes.len() * 8 + self.bits_pos
    }

    /// Number of uncommitted bits currently buffered (`0..8`).
    #[must_use]
    pub const fn bits_pos(&self) -> usize {
        self.bits_pos
    }

    /// Write the lowest `num_bits` (0..=64) of `value` in little-endian bit order.
    pub fn write_bits(&mut self, num_bits: usize, value: u64) -> Result<(), BitStreamError> {
        if num_bits == 0 {
            return Ok(());
        }
        if num_bits > 64 {
            return Err(BitStreamError::BitWidthOutOfRange {
                num_bits,
                max_bits: 64,
            });
        }

        let mask: u128 = if num_bits == 64 {
            u128::from(u64::MAX)
        } else {
            (1u128 << num_bits) - 1
        };
        self.buffer |= (u128::from(value) & mask) << self.bits_pos;
        self.bits_pos += num_bits;

        while self.bits_pos >= 8 {
            self.bytes.push((self.buffer & 0xFF) as u8);
            self.buffer >>= 8;
            self.bits_pos -= 8;
        }
        Ok(())
    }

    /// Write a single bit from a `bool`.
    pub fn write_bool(&mut self, value: bool) {
        let _ = self.write_bits(1, u64::from(value));
    }

    /// Write an 8-bit unsigned integer.
    pub fn write_u8(&mut self, value: u8) {
        if self.bits_pos == 0 {
            self.bytes.push(value);
        } else {
            let _ = self.write_bits(8, u64::from(value));
        }
    }

    /// Write a 16-bit little-endian unsigned integer.
    pub fn write_u16(&mut self, value: u16) {
        let _ = self.write_bits(16, u64::from(value));
    }

    /// Write a 32-bit little-endian unsigned integer.
    pub fn write_u32(&mut self, value: u32) {
        let _ = self.write_bits(32, u64::from(value));
    }

    /// Write a slice of bytes (8 bits per byte).
    pub fn write_bytes(&mut self, data: &[u8]) {
        if self.bits_pos == 0 {
            self.bytes.extend_from_slice(data);
        } else {
            for &b in data {
                self.write_u8(b);
            }
        }
    }

    /// Write the UTF-8/ASCII bytes of `s`.
    pub fn write_str(&mut self, s: &str) {
        self.write_bytes(s.as_bytes());
    }

    /// Pad with zero bits up to the next byte boundary if not already aligned.
    pub fn align_byte(&mut self) {
        if self.bits_pos > 0 {
            self.bytes.push((self.buffer & 0xFF) as u8);
            self.buffer = 0;
            self.bits_pos = 0;
        }
    }

    /// Return a copy of all written bytes, including any trailing partial byte padded with 0s.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.bytes.len() + usize::from(self.bits_pos > 0));
        out.extend_from_slice(&self.bytes);
        if self.bits_pos > 0 {
            out.push((self.buffer & 0xFF) as u8);
        }
        out
    }

    /// Consume the stream and return its underlying bytes, flushing any partial trailing byte.
    #[must_use]
    pub fn into_bytes(mut self) -> Vec<u8> {
        self.align_byte();
        self.bytes
    }

    /// Write all bytes (including any trailing partial byte) to an [`io::Write`] sink.
    pub fn write_to<W: io::Write>(&self, writer: &mut W) -> io::Result<()> {
        writer.write_all(&self.bytes)?;
        if self.bits_pos > 0 {
            writer.write_all(&[(self.buffer & 0xFF) as u8])?;
        }
        Ok(())
    }

    /// Construct the LSB-first ASCII bit string (`'0'` / `'1'`) for debugging.
    #[must_use]
    pub fn to_bit_string(&self) -> String {
        let mut out = String::with_capacity(self.bit_len());
        for &byte in &self.bytes {
            for bit in 0..8 {
                out.push(if (byte >> bit) & 1 != 0 { '1' } else { '0' });
            }
        }
        for bit in 0..self.bits_pos {
            out.push(if (self.buffer >> bit) & 1 != 0 {
                '1'
            } else {
                '0'
            });
        }
        out
    }

    /// Format the stream bytes as space-separated lowercase hex (e.g. `"76 01"`).
    #[must_use]
    pub fn to_hex_string(&self) -> String {
        let total = self.bytes.len() + usize::from(self.bits_pos > 0);
        let mut out = String::with_capacity(total.saturating_mul(3));
        let trailing = (self.bits_pos > 0).then_some((self.buffer & 0xFF) as u8);
        for (i, b) in self.bytes.iter().copied().chain(trailing).enumerate() {
            if i > 0 {
                out.push(' ');
            }
            let _ = write!(out, "{b:02x}");
        }
        out
    }
}

impl fmt::Display for OBitStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<OBitStream len={}>", self.bit_len())
    }
}

#[cfg(test)]
mod tests {
    use super::OBitStream;
    use crate::ibitstream::{BitStreamError, IBitStream};

    #[test]
    fn empty_and_zero_bit_writes() {
        let mut s = OBitStream::new();
        assert_eq!(s.to_bit_string(), "");
        assert_eq!(s.to_string(), "<OBitStream len=0>");
        assert_eq!(s.to_hex_string(), "");
        s.write_bits(0, 0xF).unwrap();
        assert_eq!(s.bit_len(), 0);
    }

    #[test]
    fn bit_packing_matches_python_spec() {
        let mut s = OBitStream::new();
        s.write_bits(1, 0xF).unwrap();
        assert_eq!(s.to_bit_string(), "1");
        assert_eq!(s.to_hex_string(), "01");

        let mut s9 = OBitStream::new();
        s9.write_bits(9, 0x776).unwrap();
        assert_eq!(s9.to_bit_string(), "011011101");
        assert_eq!(s9.to_hex_string(), "76 01");

        let mut s32 = OBitStream::new();
        s32.write_bits(32, 0x1_F1F2_F4F8).unwrap();
        assert_eq!(s32.to_hex_string(), "f8 f4 f2 f1");

        let mut s_seq = OBitStream::new();
        s_seq.write_bits(3, 0b001).unwrap();
        s_seq.write_bits(6, 0b00_0011).unwrap();
        s_seq.write_bits(4, 0b0111).unwrap();
        assert_eq!(s_seq.to_hex_string(), "19 0e");
    }

    #[test]
    fn write_to_align_and_roundtrip_with_ibitstream() {
        let mut out = OBitStream::new();
        out.write_bits(3, 5).unwrap();
        out.write_u16(0xBEEF);
        out.write_str("012 ");
        out.align_byte();
        out.write_u32(0xDEAD_C0DE);

        let mut sink = Vec::new();
        out.write_to(&mut sink).unwrap();
        assert_eq!(sink, out.to_bytes());

        let bytes = out.into_bytes();
        let mut inp = IBitStream::new(&bytes);
        assert_eq!(inp.read_bits(3).unwrap(), 5);
        assert_eq!(inp.read_u16().unwrap(), 0xBEEF);
        assert_eq!(inp.read_latin1_string(4).unwrap(), "012 ");
        inp.align_byte();
        assert_eq!(inp.read_u32().unwrap(), 0xDEAD_C0DE);
        assert!(inp.is_end());
    }

    #[test]
    fn rejects_width_above_64() {
        let mut s = OBitStream::new();
        assert_eq!(
            s.write_bits(65, 0),
            Err(BitStreamError::BitWidthOutOfRange {
                num_bits: 65,
                max_bits: 64,
            })
        );
    }
}
