//! The face the StreamIt client sees of the emulation workspace.
//!
//! The individual crates (`libretro-host`, `emu-input*`, `emu-gamedb`,
//! `emu-romfetch`) each own one concern. This crate is where the pieces a
//! client needs to *drive* them meet — today, the libretro buildbot core
//! catalogue the client's core installer uses.
//!
//! # No network access here, on purpose
//!
//! [`buildbot_core`] says *where* a core lives; it never downloads one. The
//! download is done by a [`CoreFetcher`] the client supplies, because the
//! client is where the user's own request to download originates, and where
//! its HTTP stack, proxy settings and error reporting already live. This
//! crate does the offline half: [`extract_from_bundle`] takes a core out of
//! a stable bundle the client has already downloaded.
//!
//! Nothing in this workspace ever fetches a ROM, a BIOS or a firmware image —
//! see the repository README. Cores are different: they are the emulators
//! themselves, published by the libretro project for exactly this use.

pub mod buildbot;

pub use buildbot::{
    buildbot_core, buildbot_core_for, buildbot_core_on, extract_from_bundle, stable_available,
    BuildbotCore, BuildbotPlatform, BundleError, CoreChannel, CoreFetcher, CoreSource,
    StableBundle, ARCHIVED_STABLE, LATEST_STABLE, PUBLISHED_CORES,
};
