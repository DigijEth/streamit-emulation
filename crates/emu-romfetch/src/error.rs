//! Everything a load or a read can fail with.
//!
//! The variants are deliberately specific: a frontend gives different advice
//! for "the server is off", "the bytes are wrong", "the bytes stopped coming"
//! and "the disk is full", and it can only do that if they arrive as different
//! things. In particular the transport's own error is kept as a boxed
//! [`std::error::Error`] rather than flattened to a string, so the caller can
//! downcast it back to its own type.

use std::path::PathBuf;
use std::time::Duration;
use std::{fmt, io};

use crate::transport::TransportError;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The transport failed, after every retry.
    #[error("fetching rom {rom_id} failed: {source}")]
    Transport {
        rom_id: String,
        #[source]
        source: TransportError,
    },

    /// The complete image does not hash to the catalogued `content_hash`.
    /// The bytes have been discarded.
    #[error("{file} does not match its catalogued hash (expected {expected}, got {actual}); it was discarded")]
    HashMismatch {
        file: String,
        expected: String,
        actual: String,
    },

    /// A whole-image fetch returned a different number of bytes than the
    /// catalogue says the image has.
    #[error("{file} should be {expected} bytes but {actual} arrived")]
    SizeMismatch {
        file: String,
        expected: u64,
        actual: u64,
    },

    /// A range fetch for `start..=end` returned a different number of bytes.
    #[error("{file}: asked for bytes {start}..={end} and received {received} bytes")]
    ShortRange {
        file: String,
        start: u64,
        end: u64,
        received: u64,
    },

    /// Bytes stopped arriving: a read, or a wait for the launch head or for
    /// completion, saw nothing new for the configured read timeout.
    #[error("{file}: waited {waited:?} for {len} bytes at offset {offset} and none arrived")]
    ReadTimeout {
        file: String,
        offset: u64,
        len: u64,
        waited: Duration,
    },

    /// The fetch was cancelled. What arrived is kept for the next attempt.
    #[error("fetching rom {rom_id} was cancelled")]
    Cancelled { rom_id: String },

    /// The image is larger than the whole cache budget; no eviction helps.
    #[error("the rom needs {needed} bytes and the rom cache is capped at {capacity}")]
    CacheTooSmall { needed: u64, capacity: u64 },

    /// The image would fit an empty cache, but what is in the way is in use.
    #[error("the rom cache cannot make room; everything that would fit is in use (needed {needed} bytes, {available} available)")]
    CacheBusy { needed: u64, available: u64 },

    /// The requested file name cannot be one path component under the cache
    /// root (see [`crate::validate_file_name`]).
    #[error("`{0}` cannot be used as a file name in the rom cache")]
    BadFileName(String),

    /// The catalogued hash is not 64 hex digits.
    #[error("`{0}` is not a SHA-256 content hash (64 hex digits)")]
    BadContentHash(String),

    /// A local filesystem failure.
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

impl Error {
    pub(crate) fn io(path: impl Into<PathBuf>, source: io::Error) -> Error {
        Error::Io {
            path: path.into(),
            source,
        }
    }

    /// A copy of this error for a second recipient.
    ///
    /// A progressive fetch fails once but may have several threads waiting
    /// on it. Only one of them can have the original transport error (it is
    /// not `Clone`); the rest get this copy, which keeps the variant and every
    /// field and replaces an inner error with one carrying the same message.
    pub(crate) fn duplicate(&self) -> Error {
        match self {
            Error::Transport { rom_id, source } => Error::Transport {
                rom_id: rom_id.clone(),
                source: Box::new(Detached(source.to_string())),
            },
            Error::HashMismatch {
                file,
                expected,
                actual,
            } => Error::HashMismatch {
                file: file.clone(),
                expected: expected.clone(),
                actual: actual.clone(),
            },
            Error::SizeMismatch {
                file,
                expected,
                actual,
            } => Error::SizeMismatch {
                file: file.clone(),
                expected: *expected,
                actual: *actual,
            },
            Error::ShortRange {
                file,
                start,
                end,
                received,
            } => Error::ShortRange {
                file: file.clone(),
                start: *start,
                end: *end,
                received: *received,
            },
            Error::ReadTimeout {
                file,
                offset,
                len,
                waited,
            } => Error::ReadTimeout {
                file: file.clone(),
                offset: *offset,
                len: *len,
                waited: *waited,
            },
            Error::Cancelled { rom_id } => Error::Cancelled {
                rom_id: rom_id.clone(),
            },
            Error::CacheTooSmall { needed, capacity } => Error::CacheTooSmall {
                needed: *needed,
                capacity: *capacity,
            },
            Error::CacheBusy { needed, available } => Error::CacheBusy {
                needed: *needed,
                available: *available,
            },
            Error::BadFileName(name) => Error::BadFileName(name.clone()),
            Error::BadContentHash(hash) => Error::BadContentHash(hash.clone()),
            Error::Io { path, source } => Error::Io {
                path: path.clone(),
                source: io::Error::new(source.kind(), source.to_string()),
            },
        }
    }
}

/// An error that has been separated from its original type. See
/// [`Error::duplicate`].
#[derive(Debug)]
struct Detached(String);

impl fmt::Display for Detached {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Detached {}
