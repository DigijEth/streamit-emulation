//! The face the StreamIt client sees of the emulation workspace.
//!
//! The individual crates (`libretro-host`, `emu-input*`, `emu-gamedb`,
//! `emu-romfetch`) each own one concern. This crate is where the pieces a
//! client needs to *drive* them meet:
//!
//! - [`buildbot`] — the libretro buildbot core catalogue the client's core
//!   installer uses;
//! - [`core_info`] — libretro's own description of every catalogued core
//!   (name, authors, licence, BIOS list), embedded;
//! - [`bios`] — which of a core's BIOS files are in the system directory,
//!   and whether they are the right dumps;
//! - [`core_options`] — per-core option values in RetroArch's `.opt` format.
//! - [`native_config`] — a core's own config files (Dolphin's `Dolphin.ini`
//!   and `GFX.ini`), and which of their keys the core overwrites at launch.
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

pub mod bios;
pub mod buildbot;
pub mod core_info;
pub mod core_options;
pub mod native_config;

pub use bios::{check_bios, md5_file, BiosReport, BiosSummary, FirmwareCheck, FirmwareState};
pub use buildbot::{
    buildbot_core, buildbot_core_for, buildbot_core_on, extract_from_bundle, stable_available,
    BuildbotCore, BuildbotPlatform, BundleError, CoreChannel, CoreFetcher, CoreSource,
    StableBundle, ARCHIVED_STABLE, LATEST_STABLE, PUBLISHED_CORES,
};
pub use core_info::{
    all_core_info, core_info, parse_core_info, CoreInfo, CoreInfoError, Firmware,
    BUNDLED_CORE_INFO,
};
pub use core_options::{core_config_dir, core_options_path, OptFile};
pub use native_config::{native_config_files, CoreDirs, IniEntry, IniFile, NativeConfigFile};
