//! The seam where bytes come from.

use crate::RomRequest;

/// A transport's own failure, boxed so the caller can downcast it back to its
/// concrete type (see [`crate::Error::Transport`]).
pub type TransportError = Box<dyn std::error::Error + Send + Sync>;

pub type TransportResult<T> = Result<T, TransportError>;

/// Fetches bytes of a ROM from wherever the library lives.
///
/// Blocking, and shared across threads: the cache calls it from its fetch
/// thread, possibly while other threads are parked waiting on the result.
/// An implementation that is async underneath bridges on its own side.
///
/// Implementations should not retry; the cache already does, with backoff,
/// and logs each attempt. A failure should be returned promptly.
pub trait RomTransport: Send + Sync {
    /// Bytes `start..=end` of the image. **`end` is inclusive**, as in an
    /// HTTP `Range` header. Must return exactly `end - start + 1` bytes; any
    /// other length is reported as [`crate::Error::ShortRange`].
    fn fetch_range(&self, rom: &RomRequest, start: u64, end: u64) -> TransportResult<Vec<u8>>;

    /// The whole image.
    ///
    /// The default is one range covering everything. Override it when the
    /// backend has a cheaper whole-file path. A zero-length image must not
    /// produce a request: there is no valid range for it.
    fn fetch_all(&self, rom: &RomRequest) -> TransportResult<Vec<u8>> {
        if rom.size_bytes == 0 {
            return Ok(Vec::new());
        }
        self.fetch_range(rom, 0, rom.size_bytes - 1)
    }
}
