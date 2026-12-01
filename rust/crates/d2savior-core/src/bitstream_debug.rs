//! Bitstream inspection and pattern search utilities for reverse engineering and debugging.

use std::fmt::{self, Write as _};

use crate::ibitstream::IBitStream;

/// Match location and surrounding context from a bit-pattern search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BitSearchResult {
    pub offset: usize,
    pub byte: usize,
    pub bit: usize,
    pub context: String,
}

/// Match location and surrounding hex context from a byte-pattern search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ByteSearchResult {
    pub offset: usize,
    pub context: String,
}

fn format_hex_compact(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn write_bit_range<W: fmt::Write>(w: &mut W, data: &[u8], start: usize, end: usize) -> fmt::Result {
    for bit_idx in start..end {
        let byte = data[bit_idx >> 3];
        let bit = (byte >> (bit_idx & 7)) & 1;
        w.write_char(if bit != 0 { '1' } else { '0' })?;
    }
    Ok(())
}

/// Write a diagnostic snapshot of `bs` around its current cursor position into `w`.
pub fn write_debug_bitstream<W: fmt::Write>(
    w: &mut W,
    bs: &IBitStream<'_>,
    context_bits: usize,
    label: &str,
) -> fmt::Result {
    let offset = bs.offset();
    let bit_len = bs.bit_len();
    let start = offset.saturating_sub(context_bits);
    let end = offset.saturating_add(context_bits).min(bit_len);

    let byte_pos = bs.bytes_pos();
    let bit_pos = bs.bits_pos();
    let data = bs.as_bytes();
    let hex_start = byte_pos.saturating_sub(4);
    let hex_end = byte_pos.saturating_add(8).min(data.len());
    let hex_ctx = format_hex_compact(&data[hex_start..hex_end]);

    writeln!(w, "\n=== BitStream Debug {label} ===")?;
    writeln!(w, "Offset: {offset} (byte {byte_pos}, bit {bit_pos})")?;
    w.write_str("Position marker: ...")?;
    write_bit_range(w, data, start, offset)?;
    w.write_str("[HERE]")?;
    write_bit_range(w, data, offset, end)?;
    writeln!(w, "...")?;
    writeln!(w, "Byte context: {hex_ctx}")?;
    writeln!(w, "{}", "=".repeat(40))
}

/// Format a diagnostic snapshot of `bs` around its current cursor position.
#[must_use]
pub fn format_debug_bitstream(bs: &IBitStream<'_>, context_bits: usize, label: &str) -> String {
    let mut out = String::new();
    let _ = write_debug_bitstream(&mut out, bs, context_bits, label);
    out
}

/// Search `bs` for all occurrences (including overlapping) of an ASCII bit pattern (`'0'`/`'1'`).
#[must_use]
pub fn search_bits(bs: &IBitStream<'_>, pattern: &str, context: usize) -> Vec<BitSearchResult> {
    if pattern.is_empty() {
        return Vec::new();
    }
    let bits_str = bs.to_bit_string();
    let mut results = Vec::new();
    let mut start = 0;

    while let Some(rel) = bits_str[start..].find(pattern) {
        let pos = start + rel;
        let before_start = pos.saturating_sub(context);
        let after_start = pos + pattern.len();
        let after_end = after_start.saturating_add(context).min(bits_str.len());
        let before = &bits_str[before_start..pos];
        let after = &bits_str[after_start..after_end];
        results.push(BitSearchResult {
            offset: pos,
            byte: pos / 8,
            bit: pos % 8,
            context: format!("...{before}[{pattern}]{after}..."),
        });
        start = pos + 1;
    }

    results
}

/// Search `bs` for all occurrences (including overlapping) of a byte pattern.
#[must_use]
pub fn search_bytes(
    bs: &IBitStream<'_>,
    byte_pattern: &[u8],
    context: usize,
) -> Vec<ByteSearchResult> {
    if byte_pattern.is_empty() || byte_pattern.len() > bs.as_bytes().len() {
        return Vec::new();
    }
    let data = bs.as_bytes();
    let pat_hex = format_hex_compact(byte_pattern);
    let mut results = Vec::new();

    for (pos, window) in data.windows(byte_pattern.len()).enumerate() {
        if window == byte_pattern {
            let before = format_hex_compact(&data[pos.saturating_sub(context)..pos]);
            let after_start = pos + byte_pattern.len();
            let after_end = after_start.saturating_add(context).min(data.len());
            let after = format_hex_compact(&data[after_start..after_end]);
            results.push(ByteSearchResult {
                offset: pos,
                context: format!("...{before}[{pat_hex}]{after}..."),
            });
        }
    }

    results
}

#[cfg(test)]
mod tests {
    use super::{format_debug_bitstream, search_bits, search_bytes};
    use crate::ibitstream::IBitStream;

    #[test]
    fn search_bits_finds_overlapping_matches_and_ignores_empty() {
        let bs = IBitStream::new(&[0xFF]);
        assert!(search_bits(&bs, "", 4).is_empty());
        let matches = search_bits(&bs, "111", 2);
        assert_eq!(matches.len(), 6);
        assert_eq!(matches[0].offset, 0);
        assert_eq!(matches[0].byte, 0);
        assert_eq!(matches[0].bit, 0);
        assert_eq!(matches[0].context, "...[111]11...");
    }

    #[test]
    fn search_bytes_finds_matches_with_hex_context() {
        let bs = IBitStream::new(&[0x00, 0x4D, 0x4A, 0x01, 0x4D, 0x4A]);
        assert!(search_bytes(&bs, &[], 4).is_empty());
        let matches = search_bytes(&bs, b"MJ", 1);
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].offset, 1);
        assert_eq!(matches[0].context, "...00[4d4a]01...");
        assert_eq!(matches[1].offset, 4);
        assert_eq!(matches[1].context, "...01[4d4a]...");
    }

    #[test]
    fn debug_bitstream_formats_expected_sections_and_handles_large_context() {
        let mut bs = IBitStream::new(&[0x4D, 0x4A]);
        bs.skip(4).unwrap();
        let text = format_debug_bitstream(&bs, usize::MAX, "hdr");
        assert!(text.contains("=== BitStream Debug hdr ==="));
        assert!(text.contains("Offset: 4 (byte 0, bit 4)"));
        assert!(text.contains("[HERE]"));
        assert!(text.contains("Byte context: 4d4a"));
    }
}
