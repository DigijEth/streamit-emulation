//! Fetching a large image in ranges while it is already being played.
//!
//! # How it works
//!
//! The image file is created at its full size up front, so every byte has a
//! fixed home and a read never has to wonder where its bytes will land. One
//! background thread then fills it, a chunk at a time:
//!
//! 1. If a reader is parked waiting for a region, the first missing chunk of
//!    that region is fetched next. This is what makes a game playable before
//!    the download has finished: a disc seeks around, and each seek jumps the
//!    queue rather than waiting for the sequential fetch to get there.
//! 2. Otherwise, the first missing chunk of the image from the front.
//!
//! Each chunk is retried with backoff, written and synced, and only then
//! recorded as present — in memory, where parked readers are woken, and in
//! the entry's `.parts` file, so an interrupted download resumes from what it
//! already has instead of starting over.
//!
//! When every byte is present the whole file is hashed and compared with the
//! catalogue. Only then is the entry complete. A mismatch discards the bytes:
//! a corrupt image produces glitches that get blamed on the emulator.
//!
//! # Why everything blocks
//!
//! The reader on the other side of this is a libretro core calling into a
//! VFS callback from C. It cannot await; it can only wait. So reads block
//! (with a timeout, so a dead transfer surfaces as an error instead of a
//! frozen game), and the waits are on a condition variable that every
//! arriving chunk signals.

use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::cache::{transport_error, CacheConfig, Pin, Shared};
use crate::index::{load_parts, save_parts, PARTS_FILE};
use crate::progress::{FetchProgress, FetchState, ProgressSink};
use crate::ranges::RangeSet;
use crate::transport::RomTransport;
use crate::verify::sha256_file;
use crate::{Error, Result, RomRequest};

/// An image that is arriving in the background.
///
/// Shared (`Arc`) between whoever launches the game, whoever reads it and
/// whoever may cancel it. Holding one pins the entry against eviction.
/// Dropping the last handle cancels the transfer — nobody is left to use the
/// bytes — but keeps what arrived, so the next load resumes.
pub struct ProgressiveRom {
    inner: Arc<Inner>,
}

struct Inner {
    shared: Arc<Shared>,
    /// Released when both the handle and the fetch thread are gone.
    _pin: Pin,
    request: RomRequest,
    path: PathBuf,
    parts_path: PathBuf,
    config: CacheConfig,
    state: Mutex<State>,
    /// Signalled whenever `state` changes in a way a waiter could care about.
    changed: Condvar,
    /// A read handle, opened on first read and reused.
    reader: Mutex<Option<File>>,
    sinks: Mutex<Vec<Arc<dyn ProgressSink>>>,
}

struct State {
    present: RangeSet,
    /// Regions readers are parked on, oldest first.
    wanted: VecDeque<(u64, u64)>,
    phase: FetchState,
    cancelled: bool,
    failure: Option<Failure>,
    /// When a byte last arrived (or verification last began or ended); what
    /// the stall detector in the waits measures from.
    last_arrival: Instant,
}

/// A terminal failure. The original error goes to the first `wait_*` caller
/// (it may carry a transport error the caller wants to downcast); everyone
/// else gets a duplicate.
struct Failure {
    original: Option<Error>,
    copy: Error,
}

impl Failure {
    fn take(&mut self) -> Error {
        self.original
            .take()
            .unwrap_or_else(|| self.copy.duplicate())
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn size(&self) -> u64 {
        self.request.size_bytes
    }

    fn snapshot(&self, state: &State) -> FetchProgress {
        FetchProgress {
            rom_id: self.request.rom_id.clone(),
            file_name: self.request.file_name.clone(),
            state: state.phase,
            fetched_bytes: state.present.covered(),
            total_bytes: self.size(),
        }
    }

    /// Reports to every sink, with no lock held.
    fn report(&self) {
        let progress = self.snapshot(&self.lock());
        let sinks: Vec<_> = self.sinks.lock().unwrap_or_else(|e| e.into_inner()).clone();
        for sink in sinks {
            sink.report(&progress);
        }
    }

    fn read_timeout(&self, offset: u64, len: u64, waited: Duration) -> Error {
        Error::ReadTimeout {
            file: self.request.file_name.clone(),
            offset,
            len,
            waited,
        }
    }
}

impl ProgressiveRom {
    /// Opens (or resumes) the partial file and starts the fetch thread.
    ///
    /// Must not take the shared cache lock: the caller holds it.
    pub(crate) fn start(
        shared: Arc<Shared>,
        pin: Pin,
        request: RomRequest,
        path: PathBuf,
        config: CacheConfig,
        transport: Arc<dyn RomTransport>,
        sink: Arc<dyn ProgressSink>,
    ) -> Result<Arc<ProgressiveRom>> {
        let size = request.size_bytes;
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, e))?;
        let parts_path = dir.join(PARTS_FILE);

        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|e| Error::io(&path, e))?;
        let existing = file.metadata().map_err(|e| Error::io(&path, e))?.len();
        let present = if existing == size {
            load_parts(&parts_path, size)
        } else {
            // A file of the wrong length is not one these ranges describe.
            file.set_len(size).map_err(|e| Error::io(&path, e))?;
            RangeSet::new()
        };
        save_parts(&parts_path, &present).map_err(|e| Error::io(&parts_path, e))?;

        let resumed = present.covered();
        if resumed > 0 {
            tracing::info!(
                rom = %request.rom_id,
                resumed,
                size,
                "resuming a partially fetched rom"
            );
        }

        // The launch head is the first thing anyone will wait on; a resumed
        // file with a hole near the front gets it filled first.
        let head = config.launch_bytes.min(size);
        let mut wanted = VecDeque::new();
        if !present.contains(0, head) {
            wanted.push_back((0, head));
        }

        let inner = Arc::new(Inner {
            shared,
            _pin: pin,
            request,
            path: path.clone(),
            parts_path,
            config,
            state: Mutex::new(State {
                present,
                wanted,
                phase: FetchState::Fetching,
                cancelled: false,
                failure: None,
                last_arrival: Instant::now(),
            }),
            changed: Condvar::new(),
            reader: Mutex::new(None),
            sinks: Mutex::new(vec![sink]),
        });

        let worker = Arc::clone(&inner);
        std::thread::Builder::new()
            .name("emu-romfetch".to_string())
            .spawn(move || fetch_thread(worker, file, transport))
            .map_err(|e| Error::io(&path, e))?;

        Ok(Arc::new(ProgressiveRom { inner }))
    }

    /// Where the image is. Valid from the start; regions not yet present read
    /// as whatever the filesystem put there, which is why reads go through
    /// [`ProgressiveRom::read_at`] until [`ProgressiveRom::is_complete`].
    pub fn path(&self) -> &Path {
        &self.inner.path
    }

    pub fn size_bytes(&self) -> u64 {
        self.inner.size()
    }

    pub fn rom_id(&self) -> &str {
        &self.inner.request.rom_id
    }

    pub fn content_hash(&self) -> &str {
        &self.inner.request.content_hash
    }

    /// Present and verified.
    pub fn is_complete(&self) -> bool {
        self.inner.lock().phase == FetchState::Complete
    }

    pub(crate) fn has_failed(&self) -> bool {
        self.inner.lock().failure.is_some()
    }

    /// The current state, as a sink would see it.
    pub fn progress(&self) -> FetchProgress {
        self.inner.snapshot(&self.inner.lock())
    }

    /// Whether every byte of `start..end` is present.
    pub fn is_present(&self, start: u64, end: u64) -> bool {
        self.inner
            .lock()
            .present
            .contains(start, end.min(self.inner.size()))
    }

    /// Adds another observer, which is told the current state at once.
    pub fn add_sink(&self, sink: Arc<dyn ProgressSink>) {
        let progress = self.progress();
        sink.report(&progress);
        self.inner
            .sinks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(sink);
    }

    /// Stops the transfer. Bytes already written, and the record of them,
    /// stay for the next load. Parked readers wake with
    /// [`Error::Cancelled`] unless their bytes are already present.
    pub fn cancel(&self) {
        let mut state = self.inner.lock();
        state.cancelled = true;
        drop(state);
        self.inner.changed.notify_all();
    }

    /// Blocks until the head of the image ([`CacheConfig::launch_bytes`]) is
    /// present, which is when a disc can boot.
    ///
    /// Fails with the transfer's error if it fails first, or with
    /// [`Error::ReadTimeout`] if no bytes arrive for the read timeout.
    pub fn wait_for_launch(&self) -> Result<()> {
        let head = self.inner.config.launch_bytes.min(self.inner.size());
        self.wait_until(|state| {
            state.phase == FetchState::Complete || state.present.contains(0, head)
        })
    }

    /// Blocks until the image is present *and* verified.
    pub fn wait_until_complete(&self) -> Result<()> {
        self.wait_until(|state| state.phase == FetchState::Complete)
    }

    fn wait_until(&self, done: impl Fn(&State) -> bool) -> Result<()> {
        let inner = &self.inner;
        let timeout = inner.config.read_timeout;
        let mut state = inner.lock();
        loop {
            if done(&state) {
                return Ok(());
            }
            if let Some(failure) = state.failure.as_mut() {
                return Err(failure.take());
            }
            let quiet = state.last_arrival.elapsed();
            let wait = if state.phase == FetchState::Verifying {
                // Hashing a disc image legitimately takes a while and moves
                // no bytes; it is not a stall.
                timeout
            } else if quiet >= timeout {
                let offset = state.present.first_gap(0, inner.size()).unwrap_or(0);
                let len = inner.config.chunk_bytes.min(inner.size() - offset);
                return Err(inner.read_timeout(offset, len, quiet));
            } else {
                timeout - quiet
            };
            state = inner
                .changed
                .wait_timeout(state, wait)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    /// Reads at `offset`, blocking until those bytes are present.
    ///
    /// A region not yet present is queued ahead of the sequential fetch, and
    /// the call parks until it arrives — up to [`CacheConfig::read_timeout`],
    /// then [`Error::ReadTimeout`]. Returns the bytes read, which is short
    /// only at the end of the image (and zero past it).
    pub fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize> {
        let size = self.inner.size();
        if offset >= size || buf.is_empty() {
            return Ok(0);
        }
        let end = size.min(offset.saturating_add(buf.len() as u64));
        self.wait_for_range(offset, end)?;

        let len = (end - offset) as usize;
        let path = &self.inner.path;
        let mut reader = self.inner.reader.lock().unwrap_or_else(|e| e.into_inner());
        if reader.is_none() {
            *reader = Some(File::open(path).map_err(|e| Error::io(path, e))?);
        }
        let file = reader.as_mut().expect("reader was just opened");
        file.seek(SeekFrom::Start(offset))
            .and_then(|_| file.read_exact(&mut buf[..len]))
            .map_err(|e| Error::io(path, e))?;
        Ok(len)
    }

    /// Fills `buf` exactly, or fails.
    pub fn read_exact_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        let read = self.read_at(offset, buf)?;
        if read < buf.len() {
            return Err(Error::io(
                &self.inner.path,
                io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "read past the end of the image",
                ),
            ));
        }
        Ok(())
    }

    /// A `Read + Seek` view, for code that wants a stream rather than offsets.
    pub fn reader(self: &Arc<Self>) -> RomReader {
        RomReader {
            rom: Arc::clone(self),
            position: 0,
        }
    }

    fn wait_for_range(&self, start: u64, end: u64) -> Result<()> {
        let inner = &self.inner;
        let mut state = inner.lock();
        if state.present.contains(start, end) {
            return Ok(());
        }
        if let Some(failure) = state.failure.as_ref() {
            return Err(failure.copy.duplicate());
        }
        state.wanted.push_back((start, end));
        inner.changed.notify_all();

        let timeout = inner.config.read_timeout;
        let deadline = Instant::now() + timeout;
        let forget = |state: &mut State| {
            if let Some(i) = state.wanted.iter().position(|&w| w == (start, end)) {
                state.wanted.remove(i);
            }
        };
        loop {
            if state.present.contains(start, end) {
                forget(&mut state);
                return Ok(());
            }
            if let Some(failure) = state.failure.as_ref() {
                let error = failure.copy.duplicate();
                forget(&mut state);
                return Err(error);
            }
            let now = Instant::now();
            if now >= deadline {
                forget(&mut state);
                tracing::warn!(
                    rom = %inner.request.rom_id,
                    offset = start,
                    len = end - start,
                    "a read timed out waiting for its bytes"
                );
                return Err(inner.read_timeout(start, end - start, timeout));
            }
            state = inner
                .changed
                .wait_timeout(state, deadline - now)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}

impl Drop for ProgressiveRom {
    fn drop(&mut self) {
        if !self.is_complete() {
            self.cancel();
        }
    }
}

impl std::fmt::Debug for ProgressiveRom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProgressiveRom")
            .field("path", &self.inner.path)
            .field("progress", &self.progress())
            .finish()
    }
}

/// A streaming view of a [`ProgressiveRom`]; reads block like
/// [`ProgressiveRom::read_at`]. A read timeout surfaces as
/// [`io::ErrorKind::TimedOut`].
pub struct RomReader {
    rom: Arc<ProgressiveRom>,
    position: u64,
}

impl Read for RomReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.rom.read_at(self.position, buf).map_err(|error| {
            let kind = match error {
                Error::ReadTimeout { .. } => io::ErrorKind::TimedOut,
                Error::Cancelled { .. } => io::ErrorKind::Interrupted,
                _ => io::ErrorKind::Other,
            };
            io::Error::new(kind, error)
        })?;
        self.position += read as u64;
        Ok(read)
    }
}

impl Seek for RomReader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let size = self.rom.size_bytes() as i128;
        let target = match to {
            SeekFrom::Start(n) => n as i128,
            SeekFrom::End(n) => size + n as i128,
            SeekFrom::Current(n) => self.position as i128 + n as i128,
        };
        if target < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "seek before the start of the image",
            ));
        }
        self.position = target as u64;
        Ok(self.position)
    }
}

// ---- the fetch thread -----------------------------------------------------

fn fetch_thread(inner: Arc<Inner>, mut file: File, transport: Arc<dyn RomTransport>) {
    inner.report();
    match fetch_and_verify(&inner, &mut file, transport.as_ref()) {
        Ok(()) => {
            tracing::info!(rom = %inner.request.rom_id, "rom fetched and verified");
        }
        Err(error) => {
            let cancelled = matches!(error, Error::Cancelled { .. });
            if cancelled {
                tracing::info!(rom = %inner.request.rom_id, "rom fetch cancelled; progress kept");
            } else {
                tracing::warn!(rom = %inner.request.rom_id, %error, "rom fetch failed");
            }
            let mut state = inner.lock();
            state.phase = if cancelled {
                FetchState::Cancelled
            } else {
                FetchState::Failed
            };
            state.failure = Some(Failure {
                copy: error.duplicate(),
                original: Some(error),
            });
            drop(state);
            inner.changed.notify_all();
            inner.report();
        }
    }
}

fn fetch_and_verify(inner: &Inner, file: &mut File, transport: &dyn RomTransport) -> Result<()> {
    let size = inner.size();
    let request = &inner.request;

    loop {
        let (start, end) = {
            let mut state = inner.lock();
            if state.cancelled {
                return Err(Error::Cancelled {
                    rom_id: request.rom_id.clone(),
                });
            }
            match next_range(&mut state, size, inner.config.chunk_bytes.max(1)) {
                Some(range) => range,
                None => break,
            }
        };

        let bytes = fetch_with_retry(inner, transport, start, end)?;
        file.seek(SeekFrom::Start(start))
            .and_then(|_| file.write_all(&bytes))
            .and_then(|_| file.sync_data())
            .map_err(|e| Error::io(&inner.path, e))?;

        {
            let mut state = inner.lock();
            state.present.insert(start, end);
            state.last_arrival = Instant::now();
            if let Err(error) = save_parts(&inner.parts_path, &state.present) {
                // The bytes are safely written; losing the record of them
                // costs a refetch after a restart, not correctness.
                tracing::warn!(path = %inner.parts_path.display(), %error, "could not save fetched ranges");
            }
        }
        inner.changed.notify_all();
        inner.report();
    }

    {
        let mut state = inner.lock();
        state.phase = FetchState::Verifying;
        state.last_arrival = Instant::now();
    }
    inner.changed.notify_all();
    inner.report();

    let actual = sha256_file(&inner.path).map_err(|e| Error::io(&inner.path, e))?;
    if actual != request.content_hash {
        tracing::warn!(
            rom = %request.rom_id,
            expected = %request.content_hash,
            actual = %actual,
            "fetched rom does not match its catalogued hash; discarding it"
        );
        // Discard: nothing is recorded as present, and the bytes themselves
        // are zeroed so nothing can mistake them for the game.
        let mut state = inner.lock();
        state.present = RangeSet::new();
        let _ = save_parts(&inner.parts_path, &state.present);
        drop(state);
        let _ = file.set_len(0).and_then(|_| file.set_len(size));
        return Err(Error::HashMismatch {
            file: request.file_name.clone(),
            expected: request.content_hash.clone(),
            actual,
        });
    }

    match fs::remove_file(&inner.parts_path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(error) => {
            tracing::warn!(path = %inner.parts_path.display(), %error, "could not remove a stale .parts file")
        }
    }
    inner.shared.mark_complete(&request.content_hash);
    {
        let mut state = inner.lock();
        state.phase = FetchState::Complete;
        state.last_arrival = Instant::now();
    }
    inner.changed.notify_all();
    inner.report();
    Ok(())
}

/// The next half-open range to fetch: the first missing chunk of the oldest
/// region a reader is waiting on, else the first missing chunk of the image.
/// A chunk stops early at the next present byte so nothing is fetched twice.
fn next_range(state: &mut State, size: u64, chunk: u64) -> Option<(u64, u64)> {
    let span = |present: &RangeSet, gap: u64| {
        let limit = present.next_present_after(gap).unwrap_or(size).min(size);
        (gap, gap.saturating_add(chunk).min(limit))
    };
    while let Some(&(start, end)) = state.wanted.front() {
        if let Some(gap) = state.present.first_gap(start, end) {
            return Some(span(&state.present, gap));
        }
        state.wanted.pop_front();
    }
    let gap = state.present.first_gap(0, size)?;
    Some(span(&state.present, gap))
}

fn fetch_with_retry(
    inner: &Inner,
    transport: &dyn RomTransport,
    start: u64,
    end: u64,
) -> Result<Vec<u8>> {
    let request = &inner.request;
    let attempts = inner.config.max_attempts.max(1);
    let mut attempt = 0u32;
    loop {
        attempt += 1;
        // The transport speaks inclusive ends.
        let error = match transport.fetch_range(request, start, end - 1) {
            Ok(bytes) if bytes.len() as u64 == end - start => return Ok(bytes),
            Ok(bytes) => Error::ShortRange {
                file: request.file_name.clone(),
                start,
                end: end - 1,
                received: bytes.len() as u64,
            },
            Err(source) => transport_error(request, source),
        };
        tracing::warn!(
            rom = %request.rom_id,
            start,
            end = end - 1,
            attempt,
            error = %error,
            "rom range fetch failed"
        );
        if attempt >= attempts {
            return Err(error);
        }

        // Back off, but wake at once for a cancel.
        let state = inner.lock();
        let state = inner
            .changed
            .wait_timeout_while(state, inner.config.retry_backoff * attempt, |s| {
                !s.cancelled
            })
            .unwrap_or_else(|e| e.into_inner())
            .0;
        if state.cancelled {
            return Err(Error::Cancelled {
                rom_id: request.rom_id.clone(),
            });
        }
    }
}
