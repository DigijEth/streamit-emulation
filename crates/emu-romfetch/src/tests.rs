//! End-to-end tests over an in-memory transport.

use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use crate::index::PARTS_FILE;
use crate::verify::sha256_bytes;
use crate::*;

#[derive(Debug)]
struct Unplugged;

impl fmt::Display for Unplugged {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the test transport is unplugged")
    }
}

impl std::error::Error for Unplugged {}

/// Serves a byte vector, records every range asked for, and can be made to
/// fail, to stall, or to fail beyond a given offset.
struct MemTransport {
    data: Vec<u8>,
    log: Mutex<Vec<(u64, u64)>>,
    started: AtomicUsize,
    fail_next: AtomicUsize,
    fail_from: Option<u64>,
    paused: Mutex<bool>,
    resume: Condvar,
}

impl MemTransport {
    fn new(data: Vec<u8>) -> MemTransport {
        MemTransport {
            data,
            log: Mutex::new(Vec::new()),
            started: AtomicUsize::new(0),
            fail_next: AtomicUsize::new(0),
            fail_from: None,
            paused: Mutex::new(false),
            resume: Condvar::new(),
        }
    }

    fn paused(self) -> MemTransport {
        *self.paused.lock().unwrap() = true;
        self
    }

    fn unpause(&self) {
        *self.paused.lock().unwrap() = false;
        self.resume.notify_all();
    }

    fn log(&self) -> Vec<(u64, u64)> {
        self.log.lock().unwrap().clone()
    }

    fn wait_for_calls(&self, n: usize) {
        for _ in 0..500 {
            if self.started.load(Ordering::SeqCst) >= n {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("transport was never called");
    }
}

impl RomTransport for MemTransport {
    fn fetch_range(&self, _rom: &RomRequest, start: u64, end: u64) -> TransportResult<Vec<u8>> {
        self.started.fetch_add(1, Ordering::SeqCst);
        let mut paused = self.paused.lock().unwrap();
        while *paused {
            paused = self.resume.wait(paused).unwrap();
        }
        drop(paused);
        // Only the one fetch thread calls this, so load-then-store is enough.
        let failures = self.fail_next.load(Ordering::SeqCst);
        if failures > 0 {
            self.fail_next.store(failures - 1, Ordering::SeqCst);
            return Err(Box::new(Unplugged));
        }
        if self.fail_from.is_some_and(|from| start >= from) {
            return Err(Box::new(Unplugged));
        }
        self.log.lock().unwrap().push((start, end));
        Ok(self.data[start as usize..=end as usize].to_vec())
    }
}

fn data(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 31 % 251) as u8).collect()
}

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("emu-romfetch-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    root
}

fn config() -> CacheConfig {
    CacheConfig {
        capacity_bytes: 1 << 20,
        progressive_threshold: 1024,
        chunk_bytes: 256,
        launch_bytes: 512,
        read_timeout: Duration::from_secs(10),
        max_attempts: 3,
        retry_backoff: Duration::from_millis(1),
    }
}

fn request(id: &str, bytes: &[u8], name: &str) -> RomRequest {
    RomRequest::new(id, sha256_bytes(bytes), bytes.len() as u64, name)
}

type Seen = Arc<Mutex<Vec<FetchProgress>>>;

fn recorder() -> (Arc<dyn ProgressSink>, Seen) {
    let seen: Seen = Arc::default();
    let sink = {
        let seen = Arc::clone(&seen);
        Arc::new(move |p: &FetchProgress| seen.lock().unwrap().push(p.clone()))
    };
    (sink, seen)
}

fn progressive(loaded: Loaded) -> Arc<ProgressiveRom> {
    match loaded {
        Loaded::Progressive(rom) => rom,
        other => panic!("expected a progressive load, got {other:?}"),
    }
}

fn complete(loaded: Loaded) -> CachedRom {
    match loaded {
        Loaded::Complete(rom) => rom,
        other => panic!("expected a complete load, got {other:?}"),
    }
}

#[test]
fn a_cartridge_is_fetched_whole_verified_and_then_served_from_cache() {
    let root = temp_root("whole");
    let cache = RomCache::open(&root, config()).unwrap();
    let bytes = data(600);
    let transport = Arc::new(MemTransport::new(bytes.clone()));
    let (sink, seen) = recorder();
    let req = request("cart", &bytes, "Game.sfc");

    let rom = complete(cache.load(&req, transport.clone(), sink.clone()).unwrap());
    assert_eq!(std::fs::read(rom.path()).unwrap(), bytes);
    assert_eq!(rom.path(), root.join(&req.content_hash).join("Game.sfc"));
    let states: Vec<_> = seen.lock().unwrap().iter().map(|p| p.state).collect();
    assert_eq!(
        states,
        [
            FetchState::Fetching,
            FetchState::Verifying,
            FetchState::Complete
        ]
    );
    drop(rom);

    let again = complete(cache.load(&req, transport.clone(), sink).unwrap());
    assert_eq!(transport.log().len(), 1, "the second load must not refetch");
    assert_eq!(std::fs::read(again.path()).unwrap(), bytes);
}

#[test]
fn a_disc_arrives_in_ranges_becomes_playable_then_complete() {
    let root = temp_root("progressive");
    let cache = RomCache::open(&root, config()).unwrap();
    let bytes = data(8000);
    let transport = Arc::new(MemTransport::new(bytes.clone()));
    let (sink, seen) = recorder();
    let req = request("disc", &bytes, "Disc.iso");

    let rom = progressive(cache.load(&req, transport.clone(), sink).unwrap());
    rom.wait_for_launch().unwrap();
    assert!(rom.is_present(0, 512));
    rom.wait_until_complete().unwrap();
    assert!(rom.is_complete());

    assert_eq!(std::fs::read(rom.path()).unwrap(), bytes);
    // Every request was at most one chunk, and the ranges tile the image.
    let mut log = transport.log();
    log.sort();
    assert!(log.iter().all(|&(s, e)| e - s < 256));
    assert_eq!(log.iter().map(|&(s, e)| e - s + 1).sum::<u64>(), 8000);

    let seen = seen.lock().unwrap();
    assert!(seen.iter().any(|p| p.state == FetchState::Verifying));
    let last = seen.last().unwrap();
    assert_eq!(last.state, FetchState::Complete);
    assert_eq!(last.fetched_bytes, 8000);
    assert!(!root.join(&req.content_hash).join(PARTS_FILE).exists());

    let mut via_read = vec![0u8; 100];
    assert_eq!(rom.read_at(7950, &mut via_read).unwrap(), 50);
    assert_eq!(&via_read[..50], &bytes[7950..]);
    drop(rom);

    let (sink, _) = recorder();
    complete(cache.load(&req, transport, sink).unwrap());
}

#[test]
fn a_read_far_ahead_jumps_the_queue() {
    let root = temp_root("priority");
    let cache = RomCache::open(
        &root,
        CacheConfig {
            // A head of one chunk: satisfied by the request already in flight,
            // so the next request is free to be the parked read.
            launch_bytes: 256,
            ..config()
        },
    )
    .unwrap();
    let bytes = data(16_000);
    let transport = Arc::new(MemTransport::new(bytes.clone()).paused());
    let (sink, _) = recorder();
    let req = request("disc", &bytes, "Disc.iso");

    let rom = progressive(cache.load(&req, transport.clone(), sink).unwrap());
    // The first chunk is in flight, held by the paused transport.
    transport.wait_for_calls(1);

    let reader = {
        let rom = Arc::clone(&rom);
        std::thread::spawn(move || {
            let mut buf = vec![0u8; 100];
            rom.read_exact_at(15_000, &mut buf).map(|_| buf)
        })
    };
    // Let the reader park and register what it wants.
    std::thread::sleep(Duration::from_millis(100));
    transport.unpause();

    let read = reader.join().unwrap().unwrap();
    assert_eq!(read, &bytes[15_000..15_100]);
    let log = transport.log();
    assert_eq!(
        log[0],
        (0, 255),
        "the request already in flight finishes first"
    );
    assert!(
        log[1].0 <= 15_000 && 15_000 <= log[1].1,
        "the parked read is served next, got {:?}",
        log[1]
    );
    rom.wait_until_complete().unwrap();
    assert_eq!(std::fs::read(rom.path()).unwrap(), bytes);
}

#[test]
fn a_progressive_image_with_the_wrong_hash_is_discarded() {
    let root = temp_root("mismatch");
    let cache = RomCache::open(&root, config()).unwrap();
    let bytes = data(3000);
    let transport = Arc::new(MemTransport::new(bytes.clone()));
    let (sink, seen) = recorder();
    let mut req = request("disc", &bytes, "Disc.iso");
    req.content_hash = "0".repeat(64);

    let rom = progressive(cache.load(&req, transport, sink).unwrap());
    match rom.wait_until_complete() {
        Err(Error::HashMismatch {
            file,
            expected,
            actual,
        }) => {
            assert_eq!(file, "Disc.iso");
            assert_eq!(expected, "0".repeat(64));
            assert_eq!(actual, sha256_bytes(&bytes));
        }
        other => panic!("expected a hash mismatch, got {other:?}"),
    }
    assert!(!rom.is_present(0, 1), "nothing may still count as present");
    let mut buf = [0u8; 4];
    assert!(matches!(
        rom.read_at(0, &mut buf),
        Err(Error::HashMismatch { .. })
    ));
    assert_eq!(
        seen.lock().unwrap().last().unwrap().state,
        FetchState::Failed
    );
    assert!(!cache.entries()[0].complete);
}

#[test]
fn a_cartridge_with_the_wrong_hash_leaves_nothing_behind() {
    let root = temp_root("mismatch-whole");
    let cache = RomCache::open(&root, config()).unwrap();
    let bytes = data(500);
    let transport = Arc::new(MemTransport::new(bytes));
    let (sink, _) = recorder();
    let req = RomRequest::new("cart", "f".repeat(64), 500, "Game.gba");

    let err = cache.load(&req, transport, sink).unwrap_err();
    assert!(matches!(err, Error::HashMismatch { .. }));
    assert!(cache.entries().is_empty());
    assert!(!root.join("f".repeat(64)).exists());
}

#[test]
fn transient_failures_are_retried_and_persistent_ones_keep_the_transport_error() {
    let root = temp_root("retry");
    let cache = RomCache::open(&root, config()).unwrap();
    let bytes = data(3000);
    let (sink, _) = recorder();

    let flaky = MemTransport::new(bytes.clone());
    flaky.fail_next.store(2, Ordering::SeqCst);
    let rom = progressive(
        cache
            .load(
                &request("a", &bytes, "A.iso"),
                Arc::new(flaky),
                sink.clone(),
            )
            .unwrap(),
    );
    rom.wait_until_complete().unwrap();

    let other = data(2500);
    let dead = MemTransport::new(other.clone());
    dead.fail_next.store(usize::MAX, Ordering::SeqCst);
    let rom = progressive(
        cache
            .load(&request("b", &other, "B.iso"), Arc::new(dead), sink)
            .unwrap(),
    );
    match rom.wait_until_complete() {
        Err(Error::Transport { rom_id, source }) => {
            assert_eq!(rom_id, "b");
            // The caller can recover its own error type.
            assert!(source.downcast_ref::<Unplugged>().is_some());
        }
        other => panic!("expected a transport error, got {other:?}"),
    }
    // A second waiter still learns what happened.
    assert!(matches!(
        rom.wait_until_complete(),
        Err(Error::Transport { .. })
    ));
}

#[test]
fn an_interrupted_download_resumes_from_its_persisted_ranges() {
    let root = temp_root("resume");
    let bytes = data(4096);
    let req = request("disc", &bytes, "Disc.iso");
    {
        let cache = RomCache::open(&root, config()).unwrap();
        let mut broken = MemTransport::new(bytes.clone());
        broken.fail_from = Some(2048);
        let (sink, _) = recorder();
        let rom = progressive(cache.load(&req, Arc::new(broken), sink).unwrap());
        rom.wait_for_launch().unwrap();
        assert!(matches!(
            rom.wait_until_complete(),
            Err(Error::Transport { .. })
        ));
        assert_eq!(rom.progress().fetched_bytes, 2048);
    }
    let parts = std::fs::read_to_string(root.join(&req.content_hash).join(PARTS_FILE)).unwrap();
    assert_eq!(parts, "[[0,2048]]");

    let cache = RomCache::open(&root, config()).unwrap();
    let transport = Arc::new(MemTransport::new(bytes.clone()));
    let (sink, seen) = recorder();
    let rom = progressive(cache.load(&req, transport.clone(), sink).unwrap());
    rom.wait_until_complete().unwrap();
    assert_eq!(std::fs::read(rom.path()).unwrap(), bytes);
    assert!(
        transport.log().iter().all(|&(start, _)| start >= 2048),
        "nothing already present may be fetched again: {:?}",
        transport.log()
    );
    assert_eq!(seen.lock().unwrap()[0].fetched_bytes, 2048);
}

#[test]
fn the_least_recently_played_unpinned_rom_is_evicted() {
    let root = temp_root("evict");
    let cache = RomCache::open(
        &root,
        CacheConfig {
            capacity_bytes: 3000,
            progressive_threshold: u64::MAX,
            ..config()
        },
    )
    .unwrap();
    let (sink, _) = recorder();
    let roms: Vec<(Vec<u8>, RomRequest)> = (0..5)
        .map(|i| {
            let bytes: Vec<u8> = data(1000).into_iter().map(|b| b ^ i as u8).collect();
            let req = request(&format!("rom{i}"), &bytes, &format!("Game{i}.sfc"));
            (bytes, req)
        })
        .collect();
    let load = |i: usize| {
        let transport = Arc::new(MemTransport::new(roms[i].0.clone()));
        cache.load(&roms[i].1, transport, sink.clone())
    };
    let cached = |i: usize| root.join(&roms[i].1.content_hash).exists();

    drop(load(0).unwrap());
    drop(load(1).unwrap());
    drop(load(2).unwrap());
    // Play 0 again: 1 is now the least recently played.
    drop(load(0).unwrap());
    let three = load(3).unwrap();
    assert!(cached(0) && !cached(1) && cached(2) && cached(3));
    assert_eq!(cache.used_bytes(), 3000);

    // With everything that remains in use, nothing can make room.
    let zero = load(0).unwrap();
    let two = load(2).unwrap();
    assert!(matches!(
        load(4),
        Err(Error::CacheBusy {
            needed: 1000,
            available: 0
        })
    ));
    drop((zero, two, three));
    load(4).unwrap();

    let huge = RomRequest::new("huge", "a".repeat(64), 3001, "Huge.iso");
    assert!(matches!(
        cache.load(&huge, Arc::new(MemTransport::new(Vec::new())), sink.clone()),
        Err(Error::CacheTooSmall {
            needed: 3001,
            capacity: 3000
        })
    ));
}

#[test]
fn cancelling_stops_the_transfer_and_keeps_its_bytes() {
    let root = temp_root("cancel");
    let cache = RomCache::open(&root, config()).unwrap();
    let bytes = data(8000);
    let transport = Arc::new(MemTransport::new(bytes.clone()).paused());
    let (sink, seen) = recorder();
    let rom = progressive(
        cache
            .load(
                &request("disc", &bytes, "Disc.iso"),
                transport.clone(),
                sink,
            )
            .unwrap(),
    );
    transport.wait_for_calls(1);
    rom.cancel();
    transport.unpause();
    assert!(matches!(
        rom.wait_until_complete(),
        Err(Error::Cancelled { .. })
    ));
    assert_eq!(
        seen.lock().unwrap().last().unwrap().state,
        FetchState::Cancelled
    );
    // The chunk that was in flight when cancelled still landed and is kept.
    let mut buf = [0u8; 16];
    rom.read_exact_at(0, &mut buf).unwrap();
    assert_eq!(buf, bytes[..16]);
}

#[test]
fn a_read_nobody_answers_times_out() {
    let root = temp_root("timeout");
    let cache = RomCache::open(
        &root,
        CacheConfig {
            read_timeout: Duration::from_millis(100),
            ..config()
        },
    )
    .unwrap();
    let bytes = data(8000);
    let transport = Arc::new(MemTransport::new(bytes.clone()).paused());
    let (sink, _) = recorder();
    let rom = progressive(
        cache
            .load(
                &request("disc", &bytes, "Disc.iso"),
                transport.clone(),
                sink,
            )
            .unwrap(),
    );
    let mut buf = [0u8; 10];
    match rom.read_at(4000, &mut buf) {
        Err(Error::ReadTimeout {
            file, offset, len, ..
        }) => {
            assert_eq!(file, "Disc.iso");
            assert_eq!((offset, len), (4000, 10));
        }
        other => panic!("expected a read timeout, got {other:?}"),
    }
    assert!(matches!(
        rom.wait_for_launch(),
        Err(Error::ReadTimeout { .. })
    ));
    rom.cancel();
    transport.unpause();
}

#[test]
fn malformed_catalogue_rows_are_refused_before_touching_disk() {
    let root = temp_root("refuse");
    let cache = RomCache::open(&root, config()).unwrap();
    let (sink, _) = recorder();
    let transport = Arc::new(MemTransport::new(Vec::new()));
    let bad_hash = RomRequest::new("r", "../../escape", 1, "Game.sfc");
    assert!(matches!(
        cache.load(&bad_hash, transport.clone(), sink.clone()),
        Err(Error::BadContentHash(_))
    ));
    let bad_name = RomRequest::new("r", "a".repeat(64), 1, "../Game.sfc");
    assert!(matches!(
        cache.load(&bad_name, transport, sink),
        Err(Error::BadFileName(_))
    ));
    assert!(cache.entries().is_empty());
}

#[test]
fn an_empty_image_completes_without_a_request() {
    let root = temp_root("empty");
    let cache = RomCache::open(&root, config()).unwrap();
    let (sink, _) = recorder();
    let transport = Arc::new(MemTransport::new(Vec::new()));
    let rom = complete(
        cache
            .load(&request("e", &[], "Empty.bin"), transport.clone(), sink)
            .unwrap(),
    );
    assert_eq!(std::fs::metadata(rom.path()).unwrap().len(), 0);
    assert!(transport.log().is_empty());
}
