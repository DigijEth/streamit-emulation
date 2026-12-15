//! The cache's persisted bookkeeping: `index.json` and each entry's `.parts`.
//!
//! Both are written atomically (a temporary file renamed over the old one),
//! so a crash leaves either the old state or the new one, never half of each.
//! Both may lag the data on disk but never lead it: bytes are written and
//! synced before the ranges recording them are, so the worst a crash costs is
//! fetching some bytes twice.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::ranges::RangeSet;

pub(crate) const INDEX_FILE: &str = "index.json";
pub(crate) const PARTS_FILE: &str = ".parts";
const INDEX_VERSION: u32 = 1;

/// One cached image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct IndexEntry {
    pub(crate) rom_id: String,
    pub(crate) file_name: String,
    pub(crate) size_bytes: u64,
    /// Every byte present *and* the hash verified.
    pub(crate) complete: bool,
    /// A use counter, not a clock: a clock can step backwards, and only the
    /// order matters for least-recently-used eviction.
    pub(crate) last_used: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Index {
    version: u32,
    next_use: u64,
    /// Keyed by lowercase content hash.
    pub(crate) entries: BTreeMap<String, IndexEntry>,
}

impl Default for Index {
    fn default() -> Self {
        Index {
            version: INDEX_VERSION,
            next_use: 1,
            entries: BTreeMap::new(),
        }
    }
}

impl Index {
    /// Reads `index.json`. A missing file is an empty cache; an unreadable
    /// or foreign one is logged and treated as empty, after which
    /// [`Index::reconcile`] removes the directories nothing accounts for.
    /// Losing a cache is a re-download; refusing to start is a broken client.
    pub(crate) fn load(root: &Path) -> io::Result<Index> {
        let path = root.join(INDEX_FILE);
        let text = match fs::read(&path) {
            Ok(text) => text,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Index::default()),
            Err(err) => return Err(err),
        };
        match serde_json::from_slice::<Index>(&text) {
            Ok(index) if index.version == INDEX_VERSION => Ok(index),
            Ok(index) => {
                tracing::warn!(
                    path = %path.display(),
                    version = index.version,
                    "rom cache index has an unknown version; starting the cache afresh"
                );
                Ok(Index::default())
            }
            Err(error) => {
                tracing::warn!(
                    path = %path.display(),
                    %error,
                    "rom cache index is unreadable; starting the cache afresh"
                );
                Ok(Index::default())
            }
        }
    }

    pub(crate) fn save(&self, root: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        write_atomically(&root.join(INDEX_FILE), &bytes)
    }

    /// Hands out the next use stamp.
    pub(crate) fn stamp(&mut self) -> u64 {
        let stamp = self.next_use;
        self.next_use += 1;
        stamp
    }

    /// Bytes accounted to every entry except `except`. A partial entry counts
    /// at its full size: it is going to grow into it.
    pub(crate) fn used_bytes(&self, except: Option<&str>) -> u64 {
        self.entries
            .iter()
            .filter(|(hash, _)| Some(hash.as_str()) != except)
            .map(|(_, entry)| entry.size_bytes)
            .sum()
    }

    /// Makes the index and the directory agree, after a crash or a lost
    /// index: entries whose file is gone are dropped, complete entries whose
    /// file is the wrong length are dropped, and hash directories (and stray
    /// temporaries) that no entry accounts for are deleted, since space the
    /// budget cannot see is space it cannot manage.
    pub(crate) fn reconcile(&mut self, root: &Path) {
        self.entries.retain(|hash, entry| {
            let path = root.join(hash).join(&entry.file_name);
            match fs::metadata(&path) {
                Ok(meta) if !entry.complete || meta.len() == entry.size_bytes => true,
                Ok(meta) => {
                    tracing::warn!(
                        path = %path.display(),
                        expected = entry.size_bytes,
                        actual = meta.len(),
                        "cached rom has the wrong length; dropping it"
                    );
                    false
                }
                Err(_) => false,
            }
        });

        let Ok(listing) = fs::read_dir(root) else {
            return;
        };
        for item in listing.flatten() {
            let name = item.file_name();
            let name = name.to_string_lossy();
            if name == INDEX_FILE {
                continue;
            }
            let is_hash_dir = name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit());
            if is_hash_dir && self.entries.contains_key(name.as_ref()) {
                continue;
            }
            let path = item.path();
            let result = if path.is_dir() {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_file(&path)
            };
            match result {
                Ok(()) => {
                    tracing::info!(path = %path.display(), "removed untracked rom cache item")
                }
                Err(error) => tracing::warn!(
                    path = %path.display(),
                    %error,
                    "could not remove untracked rom cache item"
                ),
            }
        }
    }
}

/// Reads an entry's `.parts`. Missing or unreadable means nothing is known to
/// be present, which is always safe.
pub(crate) fn load_parts(path: &Path, size: u64) -> RangeSet {
    let mut set = fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<RangeSet>(&bytes).ok())
        .unwrap_or_default();
    set.clamp(size);
    set
}

pub(crate) fn save_parts(path: &Path, parts: &RangeSet) -> io::Result<()> {
    let bytes = serde_json::to_vec(parts).map_err(io::Error::other)?;
    write_atomically(path, &bytes)
}

fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut tmp = PathBuf::from(path);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    tmp.set_file_name(name);
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)
}
