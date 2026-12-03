//! File loaders for `.d2s` character saves and `.d2i` shared stash / standalone item files.

use std::fs;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::d2s_struct::{D2SStruct, SaveError};
use crate::ibitstream::{BitStreamError, IBitStream};
use crate::item::D2Item;
use crate::loader::{DataError, GameData};
use crate::stash::{SharedStash, StashError};
use crate::versions::SaveVersion;

/// Errors returned while loading `.d2s` or `.d2i` files from disk.
#[derive(Debug, Error)]
pub enum LoadError {
    #[error("failed to read file '{}': {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("'{}' contains no parseable stash tabs", path.display())]
    EmptyStash { path: PathBuf },
    #[error(transparent)]
    Save(#[from] SaveError),
    #[error(transparent)]
    Stash(#[from] StashError),
    #[error(transparent)]
    BitStream(#[from] BitStreamError),
    #[error(transparent)]
    Data(#[from] DataError),
}

/// Decoded contents of a `.d2i` file (either a standalone item or a shared stash).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum D2iContent {
    Item(Box<D2Item>),
    Stash(SharedStash),
}

impl D2iContent {
    /// Consume this `.d2i` payload and return the [`SharedStash`] if it is one.
    #[must_use]
    pub fn into_stash(self) -> Option<SharedStash> {
        match self {
            Self::Stash(stash) => Some(stash),
            Self::Item(_) => None,
        }
    }
}

/// Load a `.d2s` character save file from `path`, returning the parsed save and its raw bytes.
pub fn load_d2s(
    path: impl AsRef<Path>,
    game_data: &GameData,
) -> Result<(D2SStruct, Vec<u8>), LoadError> {
    let path_ref = path.as_ref();
    let bytes = fs::read(path_ref).map_err(|source| LoadError::Io {
        path: path_ref.to_path_buf(),
        source,
    })?;
    let parsed = D2SStruct::from_bytes(&bytes, game_data)?;
    Ok((parsed, bytes))
}

/// Load a `.d2i` file (either a `"JM"`-prefixed standalone item or a shared stash) from `path`.
pub fn load_d2i(
    path: impl AsRef<Path>,
    game_data: &GameData,
) -> Result<(D2iContent, Vec<u8>), LoadError> {
    let path_ref = path.as_ref();
    let bytes = fs::read(path_ref).map_err(|source| LoadError::Io {
        path: path_ref.to_path_buf(),
        source,
    })?;

    if bytes.starts_with(b"JM") {
        let item_ver = bytes
            .get(2..6)
            .and_then(|s| <[u8; 4]>::try_from(s).ok())
            .map(|b| SaveVersion::new(u32::from_le_bytes(b)))
            .filter(|v| v.is_valid())
            .unwrap_or(SaveVersion::D2R_1X);
        let mut bs = IBitStream::new(&bytes);
        let vd = game_data.for_version(item_ver);
        let item = D2Item::read(&mut bs, item_ver, true, vd)?;
        return Ok((D2iContent::Item(Box::new(item)), bytes));
    }

    let stash = SharedStash::from_bytes(&bytes, game_data)?;
    if stash.tabs.is_empty() {
        return Err(LoadError::EmptyStash {
            path: path_ref.to_path_buf(),
        });
    }
    Ok((D2iContent::Stash(stash), bytes))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn loads_d2s_and_d2i_fixtures() {
        let root = repo_root();
        let gd = GameData::load_from_dir(root.join("data")).unwrap();

        let (sorc, bytes) = load_d2s(root.join("tests/fixtures/Sorc.d2s"), &gd).unwrap();
        assert_eq!(sorc.char_name(), "Sorc");
        assert!(!bytes.is_empty());

        let (content, _) = load_d2i(
            root.join("tests/fixtures/ModernSharedStashSoftCoreV2.d2i"),
            &gd,
        )
        .unwrap();
        assert!(matches!(content, D2iContent::Stash(s) if s.tab_count() >= 3));
    }

    #[test]
    fn standalone_jm_d2i_roundtrips_and_error_paths_fail_cleanly() {
        use crate::obitstream::OBitStream;

        let root = repo_root();
        let gd = GameData::load_from_dir(root.join("data")).unwrap();
        let (sork, _) = load_d2s(root.join("tests/fixtures/sork.d2s"), &gd).unwrap();

        let orig = sork
            .item_list
            .items
            .iter()
            .find(|it| it.ext_info().is_some())
            .expect("extended item in sork.d2s");
        let vd = gd.for_version(SaveVersion::D2R_1X);
        let mut obs = OBitStream::new();
        orig.write(&mut obs, SaveVersion::D2R_1X, true, vd).unwrap();
        let item_bytes = obs.into_bytes();
        assert!(item_bytes.starts_with(b"JM"));

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp_dir = std::env::temp_dir().join(format!("d2savior_io_test_{nanos}"));
        fs::create_dir_all(&tmp_dir).unwrap();

        let item_path = tmp_dir.join("standalone.d2i");
        fs::write(&item_path, &item_bytes).unwrap();
        let (loaded, _) = load_d2i(&item_path, &gd).unwrap();
        match loaded {
            D2iContent::Item(it) => {
                assert_eq!(it.code(), orig.code());
                assert_eq!(it.flags, orig.flags);
            }
            D2iContent::Stash(_) => panic!("expected standalone Item"),
        }

        // Truncated JM item -> BitStream error.
        let trunc_path = tmp_dir.join("trunc.d2i");
        fs::write(&trunc_path, b"JM\x01").unwrap();
        assert!(matches!(
            load_d2i(&trunc_path, &gd),
            Err(LoadError::BitStream(_))
        ));

        // Empty stash -> EmptyStash error.
        let empty_path = tmp_dir.join("empty.d2i");
        fs::write(&empty_path, b"").unwrap();
        assert!(matches!(
            load_d2i(&empty_path, &gd),
            Err(LoadError::EmptyStash { .. })
        ));

        // Missing file -> Io error.
        assert!(matches!(
            load_d2s(tmp_dir.join("does_not_exist.d2s"), &gd),
            Err(LoadError::Io { .. })
        ));

        let _ = fs::remove_dir_all(&tmp_dir);
    }
}
