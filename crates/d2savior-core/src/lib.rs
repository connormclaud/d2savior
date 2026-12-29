//! Core Diablo II: Resurrected save/stash parsing, game data loading, and formatting.

#![warn(clippy::cast_possible_truncation, clippy::cast_sign_loss)]

pub(crate) mod bit_io;
pub mod bitstream_debug;
pub mod char_formatter;
pub mod constants;
pub mod d2s_struct;
pub(crate) mod ear;
pub mod enums;
pub(crate) mod huffman;
pub mod ibitstream;
pub mod io;
pub mod item;
pub mod item_formatter;
pub mod item_name;
pub mod keybinds;
pub mod loader;
pub mod localized_data;
pub mod models;
pub(crate) mod obitstream;
pub mod property;
pub mod property_list;
pub mod resolver;
pub mod stash;
pub mod stash_formatter;
pub mod stats;
pub mod versions;
