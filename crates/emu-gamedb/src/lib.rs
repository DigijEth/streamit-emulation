//! Per-game fixes for StreamIt's libretro frontend.
//!
//! Some games only run correctly with settings an emulator would never pick
//! by default: a clamping mode, a half-pixel offset, a disabled widescreen
//! hack, a forced software renderer. The emulator projects themselves have
//! spent years recording those settings, per game, in their own databases.
//! This crate carries converted copies of three of them — PCSX2's
//! `GameIndex.yaml`, DuckStation's `gamedb.yaml` and Dolphin's
//! `GameSettings` — plus a small hand-written overlay of StreamIt's own, and
//! resolves them into one merged answer for one game.
//!
//! # Keyed by what the server says, never by what the client guesses
//!
//! The lookup key is a [`GameKey`]: a [`System`] and the publisher's own
//! serial or disc id (`SLUS-20062`, `GALE01`). The StreamIt *server* is the
//! one that identifies a ROM; the client hands its answer straight through.
//! Those ids are exactly what the three upstream databases are indexed by, so
//! nothing is derived, hashed or fuzzily matched on this side, and a game the
//! server could not identify simply resolves to core defaults — the ordinary,
//! non-error outcome for most cartridge games.
//!
//! # Resolution
//!
//! An entry is keyed either by an exact `game_id` or by a `game_id_prefix`
//! (Dolphin keys whole families of discs by their first one or three
//! characters). For one key, every matching entry contributes, in this order:
//!
//! 1. sources in load order — PCSX2, DuckStation, Dolphin, then the overlay,
//!    so the overlay always has the last word;
//! 2. within one source, prefix entries from the shortest prefix to the
//!    longest, and the exact entry last, so the most specific entry wins.
//!
//! See [`Resolver`] for how settings from several entries are merged.
//!
//! # Licensing
//!
//! The crate's code is MIT. The bundled data is converted from GPL-licensed
//! upstream databases and keeps their licences; [`Resolved::credits`] carries
//! the attribution those licences require alongside every result.

mod database;
mod error;
mod resolve;
mod schema;
mod system;

pub use database::{FixesDatabase, BUNDLED_FILES};
pub use error::Error;
pub use resolve::{GameKey, MatchKind, MatchedEntry, Resolved, Resolver};
pub use schema::{
    AspectRatio, BiosRequirement, Compatibility, FixesEntry, FixesFile, Hack, HackValue, Renderer,
    Settings, SourceInfo, VideoSettings,
};
pub use system::System;

/// Result alias for this crate's fallible operations.
pub type Result<T, E = Error> = std::result::Result<T, E>;
