//! The cache itself: layout, budget, eviction, and the whole-image path.
//!
//! # Layout
//!
//! ```text
//! <root>/index.json              what is cached, how big, how recently used
//! <root>/<content hash>/<name>   the image, under the server's own file name
//! <root>/<content hash>/.parts   present ranges, while an image is partial
//! ```
//!
//! # One state per directory
//!
//! Every [`RomCache::open`] of the same root within a process shares one
//! in-memory state. A frontend opens the cache once per launch, and the pins
//! and in-flight transfers of one launch must be visible to the next — or a
//! second launch could evict the image the first is still playing, or start
//! a second download of the image the first is already fetching.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::Duration;

use crate::index::{Index, IndexEntry};
use crate::progress::{FetchProgress, FetchState, ProgressSink};
use crate::progressive::ProgressiveRom;
use crate::transport::{RomTransport, TransportError};
use crate::verify::{sha256_bytes, validate_content_hash, validate_file_name};
use crate::{Error, Result, RomRequest};

/// Tunables. The defaults suit a LAN server and a desktop disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheConfig {
    /// The byte budget for everything cached. An image larger than this is
    /// refused with [`Error::CacheTooSmall`].
    pub capacity_bytes: u64,
    /// Images at least this large are fetched progressively; smaller ones
    /// whole. A cartridge has nothing to gain from ranges, and a whole fetch
    /// is one request instead of many.
    pub progressive_threshold: u64,
    /// The size of each range request. Large enough to keep a LAN link busy,
    /// small enough that a priority read waits for at most one chunk ahead of
    /// it.
    pub chunk_bytes: u64,
    /// How much of the head of an image must be present before
    /// [`ProgressiveRom::wait_for_launch`] returns. A disc boots from its
    /// front: the volume descriptor, the boot file, the executable.
    pub launch_bytes: u64,
    /// How long a read, or a wait, may see no new bytes before it fails with
    /// [`Error::ReadTimeout`].
    pub read_timeout: Duration,
    /// Attempts per range (or per whole fetch) before the transport's error
    /// is final.
    pub max_attempts: u32,
    /// Backoff after the first failed attempt; grows linearly per attempt.
    pub retry_backoff: Duration,
}

impl Default for CacheConfig {
    fn default() -> Self {
        CacheConfig {
            capacity_bytes: 64 << 30,
            progressive_threshold: 64 << 20,
            chunk_bytes: 8 << 20,
            launch_bytes: 32 << 20,
            read_timeout: Duration::from_secs(120),
            max_attempts: 5,
            retry_backoff: Duration::from_millis(500),
        }
    }
}

/// What a load produced.
pub enum Loaded {
    /// Every byte is present and verified.
    Complete(CachedRom),
    /// The image is arriving in the background. See [`ProgressiveRom`].
    Progressive(Arc<ProgressiveRom>),
}

impl std::fmt::Debug for Loaded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Loaded::Complete(rom) => f.debug_tuple("Complete").field(rom).finish(),
            Loaded::Progressive(rom) => f.debug_tuple("Progressive").field(&rom.path()).finish(),
        }
    }
}

/// A complete, verified image, pinned against eviction while this lives.
#[derive(Debug)]
pub struct CachedRom {
    path: PathBuf,
    size_bytes: u64,
    content_hash: String,
    _pin: Pin,
}

impl CachedRom {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn size_bytes(&self) -> u64 {
        self.size_bytes
    }

    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}

/// A listing row, for a cache management screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheEntry {
    pub content_hash: String,
    pub rom_id: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub complete: bool,
    pub in_use: bool,
}

/// The process-wide state of one cache directory.
pub(crate) struct Shared {
    pub(crate) root: PathBuf,
    state: Mutex<SharedState>,
    /// Pin counts per hash. A lock of its own, always taken *after* `state`
    /// when both are needed, so a [`Pin`] can be dropped anywhere — including
    /// while `state` is held — without deadlocking.
    pins: Mutex<HashMap<String, usize>>,
}

pub(crate) struct SharedState {
    pub(crate) index: Index,
    active: HashMap<String, Weak<ProgressiveRom>>,
}

impl Shared {
    pub(crate) fn lock(&self) -> MutexGuard<'_, SharedState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Saves the index, logging rather than failing: the index lags the data
    /// safely (see the `index` module), and a transfer should not die
    /// because bookkeeping could not be written once.
    pub(crate) fn persist(&self, state: &SharedState) {
        if let Err(error) = state.index.save(&self.root) {
            tracing::warn!(root = %self.root.display(), %error, "could not save the rom cache index");
        }
    }

    fn pins(&self) -> MutexGuard<'_, HashMap<String, usize>> {
        self.pins.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn pin(self: &Arc<Self>, hash: &str) -> Pin {
        *self.pins().entry(hash.to_string()).or_insert(0) += 1;
        Pin {
            shared: Arc::clone(self),
            hash: hash.to_string(),
        }
    }

    pub(crate) fn pin_count(&self, hash: &str) -> usize {
        self.pins().get(hash).copied().unwrap_or(0)
    }

    pub(crate) fn is_pinned(&self, hash: &str) -> bool {
        self.pin_count(hash) > 0
    }

    /// Marks a partial entry complete once its hash has been verified.
    pub(crate) fn mark_complete(&self, hash: &str) {
        let mut state = self.lock();
        if let Some(entry) = state.index.entries.get_mut(hash) {
            entry.complete = true;
        }
        self.persist(&state);
    }
}

/// Holds an entry in use. Eviction skips pinned entries.
pub(crate) struct Pin {
    shared: Arc<Shared>,
    hash: String,
}

impl std::fmt::Debug for Pin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Pin").field(&self.hash).finish()
    }
}

impl Drop for Pin {
    fn drop(&mut self) {
        let mut pins = self.shared.pins();
        if let Some(count) = pins.get_mut(&self.hash) {
            *count -= 1;
            if *count == 0 {
                pins.remove(&self.hash);
            }
        }
    }
}

fn registry() -> &'static Mutex<HashMap<PathBuf, Weak<Shared>>> {
    static REGISTRY: OnceLock<Mutex<HashMap<PathBuf, Weak<Shared>>>> = OnceLock::new();
    REGISTRY.get_or_init(Default::default)
}

/// The cache. Cheap to clone; clones and other opens of the same directory
/// share state.
#[derive(Clone)]
pub struct RomCache {
    shared: Arc<Shared>,
    config: CacheConfig,
}

impl std::fmt::Debug for RomCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RomCache")
            .field("root", &self.shared.root)
            .field("config", &self.config)
            .finish()
    }
}

impl RomCache {
    /// Opens (creating if needed) the cache at `root`.
    ///
    /// The first open of a directory in a process reads its index and
    /// reconciles it with what is on disk; later opens share that state.
    pub fn open(root: impl Into<PathBuf>, config: CacheConfig) -> Result<RomCache> {
        let root = root.into();
        fs::create_dir_all(&root).map_err(|e| Error::io(&root, e))?;
        let key = fs::canonicalize(&root).map_err(|e| Error::io(&root, e))?;

        let mut registry = registry().lock().unwrap_or_else(|e| e.into_inner());
        registry.retain(|_, weak| weak.strong_count() > 0);
        if let Some(shared) = registry.get(&key).and_then(Weak::upgrade) {
            return Ok(RomCache { shared, config });
        }

        let mut index = Index::load(&root).map_err(|e| Error::io(&root, e))?;
        index.reconcile(&root);
        index.save(&root).map_err(|e| Error::io(&root, e))?;
        let shared = Arc::new(Shared {
            root,
            state: Mutex::new(SharedState {
                index,
                active: HashMap::new(),
            }),
            pins: Mutex::new(HashMap::new()),
        });
        registry.insert(key, Arc::downgrade(&shared));
        Ok(RomCache { shared, config })
    }

    pub fn root(&self) -> &Path {
        &self.shared.root
    }

    pub fn config(&self) -> &CacheConfig {
        &self.config
    }

    /// Bytes accounted to cached images, partial ones at their full size.
    pub fn used_bytes(&self) -> u64 {
        self.shared.lock().index.used_bytes(None)
    }

    /// Everything in the cache, most recently used first.
    pub fn entries(&self) -> Vec<CacheEntry> {
        let state = self.shared.lock();
        let mut rows: Vec<(u64, CacheEntry)> = state
            .index
            .entries
            .iter()
            .map(|(hash, entry)| {
                (
                    entry.last_used,
                    CacheEntry {
                        content_hash: hash.clone(),
                        rom_id: entry.rom_id.clone(),
                        file_name: entry.file_name.clone(),
                        size_bytes: entry.size_bytes,
                        complete: entry.complete,
                        in_use: self.shared.is_pinned(hash),
                    },
                )
            })
            .collect();
        rows.sort_by_key(|row| std::cmp::Reverse(row.0));
        rows.into_iter().map(|(_, row)| row).collect()
    }

    /// A complete image by hash, pinned, without touching the network.
    pub fn cached(&self, content_hash: &str) -> Result<Option<CachedRom>> {
        let hash = validate_content_hash(content_hash)?;
        let mut state = self.shared.lock();
        let Some(entry) = state.index.entries.get(&hash).cloned() else {
            return Ok(None);
        };
        if !entry.complete {
            return Ok(None);
        }
        let stamp = state.index.stamp();
        if let Some(e) = state.index.entries.get_mut(&hash) {
            e.last_used = stamp;
        }
        self.shared.persist(&state);
        drop(state);
        Ok(Some(CachedRom {
            path: self.entry_path(&hash, &entry.file_name),
            size_bytes: entry.size_bytes,
            content_hash: hash.clone(),
            _pin: self.shared.pin(&hash),
        }))
    }

    /// Deletes one image. Returns `false` if it is in use or not cached.
    pub fn remove(&self, content_hash: &str) -> Result<bool> {
        let hash = validate_content_hash(content_hash)?;
        let mut state = self.shared.lock();
        if self.shared.is_pinned(&hash) || !state.index.entries.contains_key(&hash) {
            return Ok(false);
        }
        let dir = self.shared.root.join(&hash);
        match fs::remove_dir_all(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(Error::io(dir, e)),
        }
        state.index.entries.remove(&hash);
        self.shared.persist(&state);
        Ok(true)
    }

    fn entry_path(&self, hash: &str, file_name: &str) -> PathBuf {
        self.shared.root.join(hash).join(file_name)
    }

    /// Makes an image available locally.
    ///
    /// * Already complete: returned immediately as [`Loaded::Complete`].
    /// * Smaller than [`CacheConfig::progressive_threshold`]: fetched whole,
    ///   verified, then returned as [`Loaded::Complete`]. Blocks meanwhile.
    /// * Otherwise: a background fetch is started (or resumed from whatever
    ///   an earlier attempt left, or joined if one for the same image is
    ///   already running) and [`Loaded::Progressive`] is returned at once.
    ///
    /// The request's hash and file name are validated first, and room is made
    /// in the budget by evicting least recently used images that are not in
    /// use.
    pub fn load(
        &self,
        request: &RomRequest,
        transport: Arc<dyn RomTransport>,
        sink: Arc<dyn ProgressSink>,
    ) -> Result<Loaded> {
        let hash = validate_content_hash(&request.content_hash)?;
        let file_name = validate_file_name(&request.file_name)?;
        let request = RomRequest {
            content_hash: hash.clone(),
            file_name: file_name.clone(),
            ..request.clone()
        };
        let size = request.size_bytes;
        if size > self.config.capacity_bytes {
            return Err(Error::CacheTooSmall {
                needed: size,
                capacity: self.config.capacity_bytes,
            });
        }

        let mut state = self.shared.lock();

        // Join a transfer already running for these bytes.
        if let Some(rom) = state.active.get(&hash).and_then(Weak::upgrade) {
            if !rom.has_failed() && rom.size_bytes() == size {
                drop(state);
                rom.add_sink(sink);
                return Ok(Loaded::Progressive(rom));
            }
        }
        state.active.remove(&hash);

        let pinned = self.shared.is_pinned(&hash);
        let mut file_name = file_name;
        if let Some(existing) = state.index.entries.get(&hash).cloned() {
            if existing.size_bytes != size {
                if pinned {
                    // In use at the old size: someone is playing bytes the
                    // catalogue now disagrees about. Leave them be.
                    return Err(Error::CacheBusy {
                        needed: size,
                        available: 0,
                    });
                }
                tracing::warn!(
                    hash,
                    cached = existing.size_bytes,
                    catalogued = size,
                    "cached rom size disagrees with the catalogue; refetching"
                );
                let dir = self.shared.root.join(&hash);
                let _ = fs::remove_dir_all(&dir);
                state.index.entries.remove(&hash);
            } else if existing.file_name != file_name {
                let from = self.entry_path(&hash, &existing.file_name);
                let to = self.entry_path(&hash, &file_name);
                // An image open under its old name cannot be renamed on every
                // platform; keep the old name then, it is the same bytes.
                if pinned || fs::rename(&from, &to).is_err() {
                    file_name = existing.file_name.clone();
                } else {
                    // The partial state belongs to the bytes, not the name.
                    if let Some(entry) = state.index.entries.get_mut(&hash) {
                        entry.file_name = file_name.clone();
                    }
                }
            }
        }

        if let Some(existing) = state.index.entries.get(&hash) {
            if existing.complete {
                let stamp = state.index.stamp();
                if let Some(entry) = state.index.entries.get_mut(&hash) {
                    entry.last_used = stamp;
                    entry.rom_id = request.rom_id.clone();
                }
                self.shared.persist(&state);
                drop(state);
                sink.report(&FetchProgress {
                    rom_id: request.rom_id.clone(),
                    file_name: file_name.clone(),
                    state: FetchState::Complete,
                    fetched_bytes: size,
                    total_bytes: size,
                });
                return Ok(Loaded::Complete(CachedRom {
                    path: self.entry_path(&hash, &file_name),
                    size_bytes: size,
                    content_hash: hash.clone(),
                    _pin: self.shared.pin(&hash),
                }));
            }
        }

        self.make_room(&mut state, &hash, size)?;
        let stamp = state.index.stamp();
        state.index.entries.insert(
            hash.clone(),
            IndexEntry {
                rom_id: request.rom_id.clone(),
                file_name: file_name.clone(),
                size_bytes: size,
                complete: false,
                last_used: stamp,
            },
        );
        self.shared.persist(&state);
        let request = RomRequest {
            file_name: file_name.clone(),
            ..request
        };
        let path = self.entry_path(&hash, &file_name);

        if size < self.config.progressive_threshold {
            drop(state);
            let pin = self.shared.pin(&hash);
            return match self.fetch_whole(&request, &path, transport.as_ref(), sink.as_ref()) {
                Ok(()) => {
                    self.shared.mark_complete(&hash);
                    Ok(Loaded::Complete(CachedRom {
                        path,
                        size_bytes: size,
                        content_hash: hash,
                        _pin: pin,
                    }))
                }
                Err(error) => {
                    // Nothing partial is worth keeping from a whole fetch.
                    let mut state = self.shared.lock();
                    let others = self.shared.pin_count(&hash) > 1;
                    if !others && state.index.entries.get(&hash).is_some_and(|e| !e.complete) {
                        state.index.entries.remove(&hash);
                        let _ = fs::remove_dir_all(self.shared.root.join(&hash));
                        self.shared.persist(&state);
                    }
                    drop(state);
                    sink.report(&FetchProgress {
                        rom_id: request.rom_id.clone(),
                        file_name: request.file_name.clone(),
                        state: if matches!(error, Error::Cancelled { .. }) {
                            FetchState::Cancelled
                        } else {
                            FetchState::Failed
                        },
                        fetched_bytes: 0,
                        total_bytes: size,
                    });
                    Err(error)
                }
            };
        }

        let pin = self.shared.pin(&hash);
        let rom = ProgressiveRom::start(
            Arc::clone(&self.shared),
            pin,
            request,
            path,
            self.config.clone(),
            transport,
            sink,
        )?;
        state.active.insert(hash, Arc::downgrade(&rom));
        Ok(Loaded::Progressive(rom))
    }

    /// Evicts least recently used, unpinned entries until `needed` more bytes
    /// fit the budget beside everything else.
    fn make_room(&self, state: &mut SharedState, hash: &str, needed: u64) -> Result<()> {
        let capacity = self.config.capacity_bytes;
        let mut used = state.index.used_bytes(Some(hash));
        if used + needed <= capacity {
            return Ok(());
        }

        let mut candidates: Vec<(u64, String, u64)> = state
            .index
            .entries
            .iter()
            .filter(|(h, _)| h.as_str() != hash && !self.shared.is_pinned(h))
            .map(|(h, e)| (e.last_used, h.clone(), e.size_bytes))
            .collect();
        candidates.sort();

        for (_, victim, victim_size) in candidates {
            if used + needed <= capacity {
                break;
            }
            let dir = self.shared.root.join(&victim);
            match fs::remove_dir_all(&dir) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    // Open by another process, most likely. It stays in the
                    // index so the budget still sees it.
                    tracing::warn!(rom = %victim, %error, "could not evict a cached rom");
                    continue;
                }
            }
            tracing::info!(
                rom = %victim,
                bytes = victim_size,
                "evicting the least recently played rom to make room"
            );
            state.index.entries.remove(&victim);
            used -= victim_size;
        }
        self.shared.persist(state);

        if used + needed <= capacity {
            Ok(())
        } else {
            tracing::warn!(
                needed,
                used,
                capacity,
                "the rom cache cannot make room; everything that would fit is in use"
            );
            Err(Error::CacheBusy {
                needed,
                available: capacity.saturating_sub(used),
            })
        }
    }

    /// The cartridge path: one request, verified in memory, written under a
    /// temporary name and renamed into place so a half-written file never
    /// sits at the final path.
    fn fetch_whole(
        &self,
        request: &RomRequest,
        path: &Path,
        transport: &dyn RomTransport,
        sink: &dyn ProgressSink,
    ) -> Result<()> {
        let size = request.size_bytes;
        let progress = |state, fetched| FetchProgress {
            rom_id: request.rom_id.clone(),
            file_name: request.file_name.clone(),
            state,
            fetched_bytes: fetched,
            total_bytes: size,
        };
        sink.report(&progress(FetchState::Fetching, 0));

        let mut attempt = 0;
        let bytes = loop {
            attempt += 1;
            let failure = match transport.fetch_all(request) {
                Ok(bytes) if bytes.len() as u64 == size => break bytes,
                Ok(bytes) => Error::SizeMismatch {
                    file: request.file_name.clone(),
                    expected: size,
                    actual: bytes.len() as u64,
                },
                Err(source) => transport_error(request, source),
            };
            tracing::warn!(
                rom = %request.rom_id,
                attempt,
                error = %failure,
                "whole rom fetch failed"
            );
            if attempt >= self.config.max_attempts.max(1) {
                return Err(failure);
            }
            std::thread::sleep(self.config.retry_backoff * attempt);
        };

        sink.report(&progress(FetchState::Verifying, size));
        let actual = sha256_bytes(&bytes);
        if actual != request.content_hash {
            return Err(Error::HashMismatch {
                file: request.file_name.clone(),
                expected: request.content_hash.clone(),
                actual,
            });
        }

        let dir = path.parent().unwrap_or(&self.shared.root);
        fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
        static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
        let temp = dir.join(format!(
            "{}.{}.download",
            request.file_name,
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let write = || -> std::io::Result<()> {
            let mut file = File::create(&temp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, path)
        };
        if let Err(error) = write() {
            let _ = fs::remove_file(&temp);
            // A concurrent load of the same bytes may have put them in place
            // first (and be holding them open). Identical bytes are fine.
            if fs::metadata(path).is_ok_and(|m| m.len() == size)
                && crate::verify::sha256_file(path).is_ok_and(|h| h == request.content_hash)
            {
                return Ok(());
            }
            return Err(Error::io(path, error));
        }

        sink.report(&progress(FetchState::Complete, size));
        Ok(())
    }
}

pub(crate) fn transport_error(request: &RomRequest, source: TransportError) -> Error {
    Error::Transport {
        rom_id: request.rom_id.clone(),
        source,
    }
}
