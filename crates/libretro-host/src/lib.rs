//! Loads libretro cores at run time and finds the ones a user has installed.
//!
//! Three jobs, kept deliberately separate:
//!
//! - [`discovery`] lists the cores in a directory **by file name alone**. It
//!   never loads a library: loading a DLL runs its initialisers, and a
//!   settings screen that wants to know "is there a SNES core?" has no
//!   business executing every binary in a folder to find out.
//! - [`core`] opens one core with `libloading`, resolves the libretro entry
//!   points, checks the API version and reads `retro_get_system_info` — the
//!   two calls libretro guarantees are safe before `retro_init`.
//! - [`options`] goes one step further for one core the user asked about:
//!   it initialises the core, records the options it declares and unloads it
//!   again, so a settings screen can offer the core's real options.
//!
//! Nothing here downloads, bundles or installs a core. Cores are supplied by
//! the user (frequently under the GPL), which is exactly why they are loaded
//! dynamically rather than linked.

pub mod core;
pub mod discovery;
pub mod options;

pub use crate::core::{Core, LoadError, SystemInfo};
pub use crate::discovery::{core_short_name, discover_cores, DiscoveryError, InstalledCore};
pub use crate::options::{
    probe_core_options, CoreOption, CoreOptions, OptionCategory, OptionValue, OptionsApi,
    ProbeDirs, ProbeError, ProbeReport,
};
