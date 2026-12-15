//! Opening one libretro core.
//!
//! [`Core::load`] resolves every entry point a frontend drives up front, so
//! a truncated or mismatched library fails here, with the name of the symbol
//! it lacks, rather than mid-game when that function is first called.
//!
//! Only the two calls libretro specifies as safe before `retro_init` —
//! `retro_api_version` and `retro_get_system_info` — have safe wrappers.
//! Everything else is exposed as raw function pointers on [`CoreApi`]:
//! the ordering rules (callbacks before init, init before load, one core
//! instance per process because most cores keep global state) belong to
//! whoever runs the game, and a safe-looking wrapper here could not enforce
//! them.

use std::ffi::{c_char, c_uint, c_void, CStr};
use std::path::{Path, PathBuf};

use libloading::Library;
use libretro_sys::{
    retro_audio_sample_batch_t, retro_audio_sample_t, retro_environment_t, retro_game_info,
    retro_input_poll_t, retro_input_state_t, retro_system_av_info, retro_system_info,
    retro_video_refresh_t, RETRO_API_VERSION,
};

/// Why a core could not be opened.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("could not load core library {}: {source}", path.display())]
    Library {
        path: PathBuf,
        #[source]
        source: libloading::Error,
    },
    #[error("{} is not a libretro core: missing symbol `{symbol}`", path.display())]
    MissingSymbol {
        path: PathBuf,
        symbol: &'static str,
        #[source]
        source: libloading::Error,
    },
    #[error("{} reports libretro API version {found}, but only version {expected} exists", path.display())]
    ApiVersion {
        path: PathBuf,
        found: c_uint,
        expected: c_uint,
    },
}

/// Every libretro entry point, resolved.
///
/// The pointers stay valid for as long as the [`Core`] they came from is
/// alive; that is the only reason this struct is reachable solely through a
/// borrow of one.
#[derive(Clone, Copy, Debug)]
pub struct CoreApi {
    pub retro_set_environment: unsafe extern "C" fn(retro_environment_t),
    pub retro_set_video_refresh: unsafe extern "C" fn(retro_video_refresh_t),
    pub retro_set_audio_sample: unsafe extern "C" fn(retro_audio_sample_t),
    pub retro_set_audio_sample_batch: unsafe extern "C" fn(retro_audio_sample_batch_t),
    pub retro_set_input_poll: unsafe extern "C" fn(retro_input_poll_t),
    pub retro_set_input_state: unsafe extern "C" fn(retro_input_state_t),
    pub retro_init: unsafe extern "C" fn(),
    pub retro_deinit: unsafe extern "C" fn(),
    pub retro_api_version: unsafe extern "C" fn() -> c_uint,
    pub retro_get_system_info: unsafe extern "C" fn(*mut retro_system_info),
    pub retro_get_system_av_info: unsafe extern "C" fn(*mut retro_system_av_info),
    pub retro_set_controller_port_device: unsafe extern "C" fn(c_uint, c_uint),
    pub retro_reset: unsafe extern "C" fn(),
    pub retro_run: unsafe extern "C" fn(),
    pub retro_serialize_size: unsafe extern "C" fn() -> usize,
    pub retro_serialize: unsafe extern "C" fn(*mut c_void, usize) -> bool,
    pub retro_unserialize: unsafe extern "C" fn(*const c_void, usize) -> bool,
    pub retro_load_game: unsafe extern "C" fn(*const retro_game_info) -> bool,
    pub retro_unload_game: unsafe extern "C" fn(),
    pub retro_get_region: unsafe extern "C" fn() -> c_uint,
    pub retro_get_memory_data: unsafe extern "C" fn(c_uint) -> *mut c_void,
    pub retro_get_memory_size: unsafe extern "C" fn(c_uint) -> usize,
}

/// A core's static identity, copied out of `retro_get_system_info`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemInfo {
    pub library_name: String,
    pub library_version: String,
    /// Lower-cased, dot-less extensions — `["sfc", "smc"]` — split from the
    /// core's pipe-separated list.
    pub valid_extensions: Vec<String>,
    pub need_fullpath: bool,
    pub block_extract: bool,
}

impl SystemInfo {
    /// Whether the core claims files with this extension (with or without
    /// a leading dot, any case).
    pub fn accepts_extension(&self, ext: &str) -> bool {
        let ext = ext.trim_start_matches('.');
        self.valid_extensions
            .iter()
            .any(|valid| valid.eq_ignore_ascii_case(ext))
    }
}

/// A loaded libretro core.
pub struct Core {
    path: PathBuf,
    api: CoreApi,
    info: SystemInfo,
    // Declared last so it is dropped last: the function pointers in `api`
    // point into it.
    _library: Library,
}

impl std::fmt::Debug for Core {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Core")
            .field("path", &self.path)
            .field("info", &self.info)
            .finish_non_exhaustive()
    }
}

impl Core {
    /// Loads the library at `path`, resolves every entry point, checks the
    /// API version and reads the system info.
    ///
    /// # Safety considerations
    ///
    /// Loading a library runs its initialisers, so this executes code from
    /// the file. It is safe in Rust's sense only insofar as the file really
    /// is a libretro core; that is the caller's trust decision, made when
    /// the user installed it.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, LoadError> {
        let path = path.as_ref().to_path_buf();
        // SAFETY: see the doc comment — loading a library is inherently a
        // trust decision about its contents.
        let library = unsafe { Library::new(&path) }.map_err(|source| LoadError::Library {
            path: path.clone(),
            source,
        })?;

        macro_rules! sym {
            ($name:ident) => {{
                let symbol = concat!(stringify!($name), "\0");
                // SAFETY: the type is the one libretro.h declares for this
                // symbol; the pointer is copied out and kept valid by holding
                // `library` for the lifetime of `Core`.
                match unsafe { library.get(symbol.as_bytes()) } {
                    Ok(f) => *f,
                    Err(source) => {
                        return Err(LoadError::MissingSymbol {
                            path,
                            symbol: stringify!($name),
                            source,
                        })
                    }
                }
            }};
        }

        let api = CoreApi {
            retro_set_environment: sym!(retro_set_environment),
            retro_set_video_refresh: sym!(retro_set_video_refresh),
            retro_set_audio_sample: sym!(retro_set_audio_sample),
            retro_set_audio_sample_batch: sym!(retro_set_audio_sample_batch),
            retro_set_input_poll: sym!(retro_set_input_poll),
            retro_set_input_state: sym!(retro_set_input_state),
            retro_init: sym!(retro_init),
            retro_deinit: sym!(retro_deinit),
            retro_api_version: sym!(retro_api_version),
            retro_get_system_info: sym!(retro_get_system_info),
            retro_get_system_av_info: sym!(retro_get_system_av_info),
            retro_set_controller_port_device: sym!(retro_set_controller_port_device),
            retro_reset: sym!(retro_reset),
            retro_run: sym!(retro_run),
            retro_serialize_size: sym!(retro_serialize_size),
            retro_serialize: sym!(retro_serialize),
            retro_unserialize: sym!(retro_unserialize),
            retro_load_game: sym!(retro_load_game),
            retro_unload_game: sym!(retro_unload_game),
            retro_get_region: sym!(retro_get_region),
            retro_get_memory_data: sym!(retro_get_memory_data),
            retro_get_memory_size: sym!(retro_get_memory_size),
        };

        // SAFETY: libretro specifies both calls as valid before retro_init.
        let found = unsafe { (api.retro_api_version)() };
        if found != RETRO_API_VERSION {
            return Err(LoadError::ApiVersion {
                path,
                found,
                expected: RETRO_API_VERSION,
            });
        }
        let mut raw = retro_system_info::default();
        unsafe { (api.retro_get_system_info)(&mut raw) };
        // SAFETY: the strings are owned by the core and valid while the
        // library is loaded; they are copied out immediately.
        let info = unsafe { SystemInfo::from_raw(&raw) };

        Ok(Self {
            path,
            api,
            info,
            _library: library,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn system_info(&self) -> &SystemInfo {
        &self.info
    }

    /// The raw entry points, for the code that runs the game. See the
    /// module documentation for why these are not wrapped.
    pub fn api(&self) -> &CoreApi {
        &self.api
    }
}

impl SystemInfo {
    /// Copies the strings out of a raw `retro_system_info`.
    ///
    /// # Safety
    ///
    /// Every non-null pointer must point at a NUL-terminated string.
    pub unsafe fn from_raw(raw: &retro_system_info) -> Self {
        let text = |ptr: *const c_char| {
            if ptr.is_null() {
                String::new()
            } else {
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            }
        };
        Self {
            library_name: text(raw.library_name),
            library_version: text(raw.library_version),
            valid_extensions: parse_extensions(&text(raw.valid_extensions)),
            need_fullpath: raw.need_fullpath,
            block_extract: raw.block_extract,
        }
    }
}

/// Splits a libretro `"sfc|SMC| fig"` list into clean, lower-cased entries.
fn parse_extensions(list: &str) -> Vec<String> {
    list.split('|')
        .map(|ext| ext.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|ext| !ext.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_lists_are_normalised() {
        assert_eq!(parse_extensions("sfc|SMC| .fig||"), ["sfc", "smc", "fig"]);
        assert!(parse_extensions("").is_empty());
    }

    #[test]
    fn system_info_is_copied_out_of_the_raw_struct() {
        let raw = retro_system_info {
            library_name: c"Snes9x".as_ptr(),
            library_version: c"1.62".as_ptr(),
            valid_extensions: c"smc|sfc".as_ptr(),
            need_fullpath: false,
            block_extract: true,
        };
        let info = unsafe { SystemInfo::from_raw(&raw) };
        assert_eq!(info.library_name, "Snes9x");
        assert!(info.accepts_extension(".SFC"));
        assert!(!info.accepts_extension("nes"));
        assert!(info.block_extract);
        let empty = unsafe { SystemInfo::from_raw(&retro_system_info::default()) };
        assert_eq!(empty.library_name, "");
    }

    #[test]
    fn loading_something_that_is_not_a_library_fails_cleanly() {
        let err = Core::load("definitely/not/a/core.dll").unwrap_err();
        assert!(matches!(err, LoadError::Library { .. }));
    }
}
