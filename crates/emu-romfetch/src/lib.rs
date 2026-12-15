//! The local ROM cache for StreamIt's libretro frontend, and the progressive
//! fetcher that fills it.
//!
//! A StreamIt server holds the player's own ROMs and disc images. To play one
//! the client needs it as a local file, because a libretro core opens a path.
//! This crate owns that local copy:
//!
//! * **Hash-keyed.** Every image lives under its SHA-256 `content_hash`, as
//!   catalogued by the server, so two library entries for the same bytes
//!   share one copy, a renamed file is not fetched twice, and a finished
//!   download is verified against the catalogue before anything may open it.
//! * **Bounded.** The cache has a byte budget. Making room evicts the least
//!   recently played images first, and never one that is in use (pinned by a
//!   live [`CachedRom`] or [`ProgressiveRom`]).
//! * **Progressive.** A cartridge is a few megabytes and is fetched whole. A
//!   disc image is gigabytes, and a game reads only a small part of it to
//!   boot, so large images are fetched in ranges on a background thread and
//!   become playable as soon as their head has arrived. A read of a region
//!   that has not arrived yet *parks* until it does, and jumps the queue so
//!   the game waits for the bytes it needs rather than for the ones the
//!   sequential fetch would have fetched next. Fetched ranges are persisted
//!   (`<hash>/.parts`), so a stopped download resumes where it stopped.
//!
//! # No HTTP in here
//!
//! The crate declares [`RomTransport`] and never implements it. The client
//! already has an authenticated API client with its own runtime; a second one
//! in here would be a second set of credentials, proxies and TLS settings to
//! keep in step. The transport is blocking because its caller is: the fetch
//! thread, and readers parked on behalf of a C core that cannot await.
//!
//! # Nothing is acquired here
//!
//! The only bytes this crate ever writes are the ones the user's own server
//! sends for the user's own library. It has no notion of where else a ROM
//! might come from.

mod cache;
mod error;
mod index;
mod progress;
mod progressive;
mod ranges;
mod request;
mod transport;
mod verify;

#[cfg(test)]
mod tests;

pub use cache::{CacheConfig, CacheEntry, CachedRom, Loaded, RomCache};
pub use error::Error;
pub use progress::{FetchProgress, FetchState, ProgressSink};
pub use progressive::{ProgressiveRom, RomReader};
pub use request::RomRequest;
pub use transport::{RomTransport, TransportError, TransportResult};
pub use verify::{validate_content_hash, validate_file_name};

/// Result alias for this crate's fallible operations.
pub type Result<T, E = Error> = std::result::Result<T, E>;
