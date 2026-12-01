//! Diablo II: Resurrected Huffman codec for 4-character item codes.

use std::sync::OnceLock;

use crate::ibitstream::{BitStreamError, IBitStream};
use crate::models::ItemCode;
use crate::obitstream::OBitStream;

/// Pre-order serialized D2R Huffman tree (`1` = internal node, `0` = null child, other = ASCII leaf).
const HUFFMAN_TREE: &[u8] = &[
    1, 1, 1, 1, 1, b'w', 0, 0, b'u', 0, 0, 1, 1, b'8', 0, 0, 1, b'y', 0, 0, 1, b'5', 0, 0, 1, b'j',
    0, 0, 1, 0, 0, b'h', 0, 0, 1, b's', 0, 0, 1, 1, b'2', 0, 0, b'n', 0, 0, b'x', 0, 0, 1, 1, 1,
    b'c', 0, 0, 1, b'k', 0, 0, b'f', 0, 0, b'b', 0, 0, 1, 1, b't', 0, 0, b'm', 0, 0, 1, b'9', 0, 0,
    b'7', 0, 0, 1, b' ', 0, 0, 1, 1, 1, 1, b'e', 0, 0, b'd', 0, 0, b'p', 0, 0, 1, b'g', 0, 0, 1, 1,
    1, b'z', 0, 0, b'q', 0, 0, b'3', 0, 0, 1, b'v', 0, 0, b'6', 0, 0, 1, 1, b'r', 0, 0, b'l', 0, 0,
    1, b'a', 0, 0, 1, 1, b'1', 0, 0, 1, b'4', 0, 0, b'0', 0, 0, 1, b'i', 0, 0, b'o', 0,
];

/// Encoded LSB-first Huffman bit pattern and its bit length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HuffmanCode {
    pub code: u16,
    pub bits: u8,
}

#[derive(Debug, Clone, Copy)]
enum Node {
    Branch { left: Option<u8>, right: Option<u8> },
    Leaf(u8),
}

/// Flat-arena Huffman encoder/decoder for D2R item codes.
#[derive(Debug)]
pub struct HuffmanCodec {
    nodes: Vec<Node>,
    root: Option<u8>,
    codes: [Option<HuffmanCode>; 128],
}

impl HuffmanCodec {
    /// Build the canonical D2R Huffman codec from [`HUFFMAN_TREE`].
    #[must_use]
    pub fn d2r() -> Self {
        let mut nodes = Vec::with_capacity(80);
        let mut cursor = 0usize;
        let root = build_node(HUFFMAN_TREE, &mut cursor, &mut nodes);
        let mut codes = [None; 128];
        if let Some(root_idx) = root {
            collect_codes(&nodes, root_idx, 0, 0, &mut codes);
        }
        Self { nodes, root, codes }
    }

    /// Return the global canonical D2R Huffman codec instance.
    #[must_use]
    pub fn global() -> &'static Self {
        static INSTANCE: OnceLock<HuffmanCodec> = OnceLock::new();
        INSTANCE.get_or_init(Self::d2r)
    }

    /// Look up the Huffman code for an ASCII byte.
    #[must_use]
    pub fn code_for(&self, ch: u8) -> Option<HuffmanCode> {
        self.codes.get(usize::from(ch)).copied().flatten()
    }

    /// Decode a single character from `bs`, returning [`BitStreamError::InvalidHuffmanCode`] if a
    /// corrupt bitstream hits a missing branch.
    pub fn read_char(&self, bs: &mut IBitStream<'_>) -> Result<u8, BitStreamError> {
        let mut current = self.root;
        while let Some(idx) = current {
            match self.nodes[usize::from(idx)] {
                Node::Leaf(ch) => return Ok(ch),
                Node::Branch { left, right } => {
                    let bit = bs.read_bool()?;
                    current = if bit { right } else { left };
                }
            }
        }
        Err(BitStreamError::InvalidHuffmanCode)
    }

    /// Encode a single ASCII byte to `bs`, returning [`BitStreamError::UnsupportedHuffmanChar`]
    /// for bytes outside the D2R item-code alphabet.
    pub fn write_char(&self, bs: &mut OBitStream, ch: u8) -> Result<(), BitStreamError> {
        let hc = self
            .code_for(ch)
            .ok_or(BitStreamError::UnsupportedHuffmanChar(ch))?;
        bs.write_bits(usize::from(hc.bits), u64::from(hc.code))
    }

    /// Decode a 4-character D2R [`ItemCode`] from `bs`.
    pub fn read_item_code(&self, bs: &mut IBitStream<'_>) -> Result<ItemCode, BitStreamError> {
        let mut bytes = [0u8; 4];
        for slot in &mut bytes {
            *slot = self.read_char(bs)?;
        }
        Ok(ItemCode::from_bytes(bytes))
    }

    /// Encode a 4-character D2R [`ItemCode`] to `bs`.
    pub fn write_item_code(
        &self,
        bs: &mut OBitStream,
        code: ItemCode,
    ) -> Result<(), BitStreamError> {
        for &b in code.as_bytes() {
            self.write_char(bs, b)?;
        }
        Ok(())
    }
}

fn build_node(tree: &[u8], cursor: &mut usize, nodes: &mut Vec<Node>) -> Option<u8> {
    let &token = tree.get(*cursor)?;
    *cursor += 1;
    if token == 0 {
        return None;
    }
    let idx = u8::try_from(nodes.len()).ok()?;
    if token == 1 {
        nodes.push(Node::Branch {
            left: None,
            right: None,
        });
        let left = build_node(tree, cursor, nodes);
        let right = build_node(tree, cursor, nodes);
        nodes[usize::from(idx)] = Node::Branch { left, right };
    } else {
        nodes.push(Node::Leaf(token));
        // Consume the two trailing zero markers for leaf nodes in the pre-order array.
        let _ = build_node(tree, cursor, nodes);
        let _ = build_node(tree, cursor, nodes);
    }
    Some(idx)
}

fn collect_codes(
    nodes: &[Node],
    idx: u8,
    bits: u8,
    code: u16,
    out: &mut [Option<HuffmanCode>; 128],
) {
    match nodes[usize::from(idx)] {
        Node::Leaf(ch) => {
            if let Some(slot) = out.get_mut(usize::from(ch)) {
                *slot = Some(HuffmanCode { code, bits });
            }
        }
        Node::Branch { left, right } => {
            if let Some(l) = left {
                collect_codes(nodes, l, bits + 1, code, out);
            }
            if let Some(r) = right {
                collect_codes(nodes, r, bits + 1, code | (1u16 << bits), out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::HuffmanCodec;
    use crate::ibitstream::IBitStream;
    use crate::models::ItemCode;
    use crate::obitstream::OBitStream;

    const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz ";

    #[test]
    fn all_expected_chars_have_unique_valid_codes() {
        let codec = HuffmanCodec::global();
        let mut seen = HashSet::new();
        for &ch in ALPHABET {
            let hc = codec
                .code_for(ch)
                .unwrap_or_else(|| panic!("missing code for {:?}", ch as char));
            assert!(hc.bits > 0 && hc.bits <= 16);
            assert!(u32::from(hc.code) < (1u32 << hc.bits));
            assert!(seen.insert((hc.code, hc.bits)));
        }
        assert_eq!(seen.len(), ALPHABET.len());
    }

    #[test]
    fn single_char_and_item_code_roundtrip() {
        let codec = HuffmanCodec::global();
        for &ch in ALPHABET {
            let mut out = OBitStream::new();
            codec.write_char(&mut out, ch).unwrap();
            let bytes = out.into_bytes();
            let mut inp = IBitStream::new(&bytes);
            assert_eq!(codec.read_char(&mut inp).unwrap(), ch);
        }

        for raw in ["cap ", "elx ", "gld ", "box ", "rin ", "r01 "] {
            let expected = ItemCode::from_str_padded(raw);
            let mut out = OBitStream::new();
            codec.write_item_code(&mut out, expected).unwrap();
            let bytes = out.into_bytes();
            let mut inp = IBitStream::new(&bytes);
            assert_eq!(codec.read_item_code(&mut inp).unwrap(), expected);
        }
    }

    #[test]
    fn eof_and_unsupported_char_return_errors() {
        let codec = HuffmanCodec::global();
        let mut empty = IBitStream::new(&[]);
        assert!(codec.read_char(&mut empty).is_err());

        let mut out = OBitStream::new();
        assert_eq!(
            codec.write_char(&mut out, b'A'),
            Err(crate::ibitstream::BitStreamError::UnsupportedHuffmanChar(
                b'A'
            ))
        );
    }
}
