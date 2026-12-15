//! Raw FFI declarations for the libretro API.
//!
//! Declared directly so that building requires neither `libretro.h` on
//! the system nor a bindgen/libclang toolchain. The API has been stable at
//! v1 since 2012.
//!
//! # Licensing
//!
//! `libretro.h` itself is MIT-licensed and explicitly permits use in both
//! free and proprietary software — implementing a frontend against it does
//! **not** make the frontend GPL. RetroArch (the reference frontend) is
//! GPLv3, but none of its code is used here. Individual *cores* carry their
//! own licenses (frequently GPL), which is exactly why this project loads
//! them at runtime from files the user supplies rather than bundling any.
//!
//! # Scope
//!
//! Covers lifecycle, A/V info, the six frontend callbacks, game
//! load/unload, save states, memory regions, and the environment commands
//! the host handles. [`env`] carries the numeric values for the rest so
//! unhandled commands are identifiable in logs and can be added when a core
//! needs one.

#![allow(non_camel_case_types)]

use std::ffi::{c_char, c_uint, c_void};

/// The only API version any released core reports. A core returning
/// anything else is either from the future or broken; the host refuses it
/// rather than guessing at ABI compatibility.
pub const RETRO_API_VERSION: c_uint = 1;

// ---------------------------------------------------------------------------
// Callback types the frontend supplies to the core
// ---------------------------------------------------------------------------

/// Catch-all core→frontend channel. Returns `true` if the command was
/// understood and handled. Returning `false` for unimplemented commands is
/// normal; cores are written to cope with it.
pub type retro_environment_t = unsafe extern "C" fn(cmd: c_uint, data: *mut c_void) -> bool;

/// One video frame. `data` is null when the core is telling us to re-show
/// the previous frame (a "dupe", only sent if the frontend advertised
/// support via [`env::GET_CAN_DUPE`]), and is
/// [`HW_FRAME_BUFFER_VALID`] when the frame lives in the hardware
/// framebuffer rather than in system memory. `pitch` is the row stride in
/// *bytes*, which is not necessarily `width * bytes_per_pixel`.
pub type retro_video_refresh_t =
    unsafe extern "C" fn(data: *const c_void, width: c_uint, height: c_uint, pitch: usize);

/// A single stereo audio frame. Cores that use this instead of the batch
/// variant call it once per sample, which is why the batch form is
/// strongly preferred where a core offers both.
pub type retro_audio_sample_t = unsafe extern "C" fn(left: i16, right: i16);

/// Interleaved stereo samples. `frames` counts *frames*, so the buffer
/// holds `frames * 2` `i16` values. Returns how many frames were consumed.
pub type retro_audio_sample_batch_t =
    unsafe extern "C" fn(data: *const i16, frames: usize) -> usize;

/// Called once per `retro_run` before any input is queried; the frontend
/// should latch its input state here so every [`retro_input_state_t`] call
/// within one frame sees a consistent snapshot.
pub type retro_input_poll_t = unsafe extern "C" fn();

/// Queries one input. For [`device::JOYPAD`], `id` is a `RETRO_DEVICE_ID_JOYPAD_*`
/// and the result is 0 or 1. For [`device::ANALOG`], `index` selects the
/// stick and the result is a signed axis in `-32768..=32767`.
pub type retro_input_state_t =
    unsafe extern "C" fn(port: c_uint, device: c_uint, index: c_uint, id: c_uint) -> i16;

/// Sentinel passed as `data` to [`retro_video_refresh_t`] when the frame
/// was rendered into the hardware framebuffer instead of system memory.
/// It is a marker value, never a readable pointer — dereferencing it is a
/// crash.
pub const HW_FRAME_BUFFER_VALID: *const c_void = usize::MAX as *const c_void;

// ---------------------------------------------------------------------------
// Structs shared across the ABI
// ---------------------------------------------------------------------------

/// Static identity of a core, from `retro_get_system_info`.
///
/// Every pointer here is owned by the core and must remain valid for the
/// lifetime of the library, so the host copies the strings out rather than
/// borrowing them.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct retro_system_info {
    pub library_name: *const c_char,
    pub library_version: *const c_char,
    /// Pipe-separated, no dots — e.g. `"nes|fds|unf"`. This is what lets
    /// the library scanner map a ROM to the core that can play it.
    pub valid_extensions: *const c_char,
    /// When true the core insists on a filesystem path and will not accept
    /// a ROM loaded into memory (typical for disc-based systems that need
    /// to seek, or cores that open adjacent files themselves).
    pub need_fullpath: bool,
    /// When true the frontend must not transparently extract archives.
    pub block_extract: bool,
}

impl Default for retro_system_info {
    fn default() -> Self {
        Self {
            library_name: std::ptr::null(),
            library_version: std::ptr::null(),
            valid_extensions: std::ptr::null(),
            need_fullpath: false,
            block_extract: false,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct retro_game_geometry {
    /// Nominal frame size. Cores may emit smaller frames than this.
    pub base_width: c_uint,
    pub base_height: c_uint,
    /// Largest frame the core will ever emit — the size the frontend must
    /// allocate textures for, since resizing mid-stream is not allowed.
    pub max_width: c_uint,
    pub max_height: c_uint,
    /// `0.0` means "derive it from base_width/base_height", which is not
    /// the same as square pixels: many systems are anamorphic.
    pub aspect_ratio: f32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct retro_system_timing {
    /// Emulated refresh rate, e.g. 60.0988 for NTSC NES — deliberately not
    /// a round 60, and honouring the difference is what avoids periodic
    /// audio crackle and judder.
    pub fps: f64,
    pub sample_rate: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct retro_system_av_info {
    pub geometry: retro_game_geometry,
    pub timing: retro_system_timing,
}

/// A game handed to `retro_load_game`.
///
/// Either `path` is set (when the core reported `need_fullpath`) or
/// `data`/`size` point at the ROM already in memory. Setting both is
/// allowed; setting neither is only valid for cores that advertised
/// [`env::SET_SUPPORT_NO_GAME`].
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct retro_game_info {
    pub path: *const c_char,
    pub data: *const c_void,
    pub size: usize,
    /// Implementation-specific; effectively always null in practice.
    pub meta: *const c_char,
}

impl Default for retro_game_info {
    fn default() -> Self {
        Self {
            path: std::ptr::null(),
            data: std::ptr::null(),
            size: 0,
            meta: std::ptr::null(),
        }
    }
}

/// A core option, as supplied via [`env::SET_VARIABLES`].
///
/// The array is terminated by an entry with a null `key`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct retro_variable {
    pub key: *const c_char,
    /// `"Human readable label; value1|value2|value3"` — the first value
    /// after the semicolon is the core's own default.
    pub value: *const c_char,
}

/// Hardware-rendering setup, negotiated through [`env::SET_HW_RENDER`].
///
/// The core fills in what it wants and the frontend fills in
/// `get_current_framebuffer`/`get_proc_address` before returning true.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct retro_hw_render_callback {
    /// One of [`hw_context`].
    pub context_type: c_uint,
    /// Called after the context is created or recreated; the core
    /// (re)uploads its GPU resources here.
    pub context_reset: Option<unsafe extern "C" fn()>,
    /// Frontend-provided: returns the FBO the core should render into.
    pub get_current_framebuffer: Option<unsafe extern "C" fn() -> usize>,
    /// Frontend-provided: GL-style symbol lookup.
    pub get_proc_address: Option<unsafe extern "C" fn(sym: *const c_char) -> *mut c_void>,
    pub depth: bool,
    pub stencil: bool,
    /// Whether the core renders bottom-up (OpenGL convention) — the
    /// frontend flips if this disagrees with its own presentation.
    pub bottom_left_origin: bool,
    pub version_major: c_uint,
    pub version_minor: c_uint,
    /// Whether the frontend must keep the framebuffer contents intact
    /// between frames rather than treating each frame as a fresh target.
    pub cache_context: bool,
    pub context_destroy: Option<unsafe extern "C" fn()>,
    pub debug_context: bool,
}

impl Default for retro_hw_render_callback {
    fn default() -> Self {
        Self {
            context_type: hw_context::NONE,
            context_reset: None,
            get_current_framebuffer: None,
            get_proc_address: None,
            depth: false,
            stencil: false,
            bottom_left_origin: false,
            version_major: 0,
            version_minor: 0,
            cache_context: false,
            context_destroy: None,
            debug_context: false,
        }
    }
}

/// Frontend-provided logging, requested via [`env::GET_LOG_INTERFACE`].
///
/// The callback is variadic C (`printf`-style), which Rust cannot define
/// safely — the host supplies a shim that handles the common
/// no-extra-arguments case and is honest in its own docs about the rest.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct retro_log_callback {
    pub log: Option<unsafe extern "C" fn(level: c_uint, fmt: *const c_char, ...)>,
}

// ---------------------------------------------------------------------------
// Enumerations
// ---------------------------------------------------------------------------

/// Pixel format for software-rendered frames, set by the core through
/// [`env::SET_PIXEL_FORMAT`].
pub mod pixel_format {
    use super::c_uint;
    /// 16-bit, 5 bits each RGB, top bit ignored. The libretro *default*,
    /// which is a trap: it is also the format almost nothing wants, so a
    /// core that never calls `SET_PIXEL_FORMAT` really does mean this.
    pub const ORGB1555: c_uint = 0;
    /// 32-bit, 8 bits each, alpha ignored. What most modern cores pick.
    pub const XRGB8888: c_uint = 1;
    /// 16-bit, 5-6-5. Common on cores targeting embedded hardware.
    pub const RGB565: c_uint = 2;
}

/// Hardware rendering context types for [`retro_hw_render_callback`].
pub mod hw_context {
    use super::c_uint;
    pub const NONE: c_uint = 0;
    pub const OPENGL: c_uint = 1;
    pub const OPENGLES2: c_uint = 2;
    /// Core-profile GL — what modern desktop cores request.
    pub const OPENGL_CORE: c_uint = 3;
    pub const OPENGLES3: c_uint = 4;
    pub const OPENGLES_VERSION: c_uint = 5;
    pub const VULKAN: c_uint = 6;
    pub const D3D11: c_uint = 7;
    pub const D3D10: c_uint = 8;
    pub const D3D12: c_uint = 9;
    pub const D3D9: c_uint = 10;
}

/// Input device classes. Ports are per-player.
pub mod device {
    use super::c_uint;
    pub const NONE: c_uint = 0;
    /// The "RetroPad" — a SNES-style abstract controller every core speaks,
    /// which is what makes one input-mapping UI work across all of them.
    pub const JOYPAD: c_uint = 1;
    pub const MOUSE: c_uint = 2;
    pub const KEYBOARD: c_uint = 3;
    pub const LIGHTGUN: c_uint = 4;
    /// RetroPad plus analog sticks; queried with `index`/`id` rather than
    /// a flat button id.
    pub const ANALOG: c_uint = 5;
    pub const POINTER: c_uint = 6;
}

/// `RETRO_DEVICE_ID_JOYPAD_*` — button ids for [`device::JOYPAD`].
///
/// Note the layout is SNES-ordered, not Xbox-ordered: `B` is the bottom
/// face button and `A` is the right one, which is why mapping straight
/// from an Xbox pad by name gives players a swapped A/B.
pub mod joypad {
    use super::c_uint;
    pub const B: c_uint = 0;
    pub const Y: c_uint = 1;
    pub const SELECT: c_uint = 2;
    pub const START: c_uint = 3;
    pub const UP: c_uint = 4;
    pub const DOWN: c_uint = 5;
    pub const LEFT: c_uint = 6;
    pub const RIGHT: c_uint = 7;
    pub const A: c_uint = 8;
    pub const X: c_uint = 9;
    pub const L: c_uint = 10;
    pub const R: c_uint = 11;
    pub const L2: c_uint = 12;
    pub const R2: c_uint = 13;
    pub const L3: c_uint = 14;
    pub const R3: c_uint = 15;
}

/// Memory regions for `retro_get_memory_data`/`_size`.
pub mod memory {
    use super::c_uint;
    /// Battery-backed cartridge save. This is the region that must be
    /// persisted and synced back to the server — losing it loses the
    /// player's actual save file.
    pub const SAVE_RAM: c_uint = 0;
    pub const RTC: c_uint = 1;
    pub const SYSTEM_RAM: c_uint = 2;
    pub const VIDEO_RAM: c_uint = 3;
}

/// Environment command numbers.
///
/// Only the ones a frontend realistically has to handle are named. The
/// numbering is sparse and stable; unknown commands must be answered with
/// `false`, which every core tolerates.
pub mod env {
    use super::c_uint;
    pub const SET_ROTATION: c_uint = 1;
    pub const GET_OVERSCAN: c_uint = 2;
    /// Whether the frontend can repeat the previous frame when handed a
    /// null frame pointer. Answering true lets cores skip redundant work.
    pub const GET_CAN_DUPE: c_uint = 3;
    pub const SET_MESSAGE: c_uint = 6;
    pub const SHUTDOWN: c_uint = 7;
    pub const SET_PERFORMANCE_LEVEL: c_uint = 8;
    /// Where BIOS/firmware lives. Cores that need a BIOS look here — and
    /// the frontend must never ship one, only point at a directory the
    /// user populates themselves.
    pub const GET_SYSTEM_DIRECTORY: c_uint = 9;
    pub const SET_PIXEL_FORMAT: c_uint = 10;
    pub const SET_INPUT_DESCRIPTORS: c_uint = 11;
    pub const SET_KEYBOARD_CALLBACK: c_uint = 12;
    pub const SET_DISK_CONTROL_INTERFACE: c_uint = 13;
    pub const SET_HW_RENDER: c_uint = 14;
    pub const GET_VARIABLE: c_uint = 15;
    pub const SET_VARIABLES: c_uint = 16;
    pub const GET_VARIABLE_UPDATE: c_uint = 17;
    pub const SET_SUPPORT_NO_GAME: c_uint = 18;
    pub const GET_LIBRETRO_PATH: c_uint = 19;
    pub const SET_FRAME_TIME_CALLBACK: c_uint = 21;
    pub const SET_AUDIO_CALLBACK: c_uint = 22;
    pub const GET_RUMBLE_INTERFACE: c_uint = 23;
    pub const GET_INPUT_DEVICE_CAPABILITIES: c_uint = 24;
    pub const GET_LOG_INTERFACE: c_uint = 27;
    pub const GET_PERF_INTERFACE: c_uint = 28;
    pub const GET_CORE_ASSETS_DIRECTORY: c_uint = 30;
    /// Where save files and save states go.
    pub const GET_SAVE_DIRECTORY: c_uint = 31;
    /// Mid-run A/V change — the frontend must reconfigure its output.
    pub const SET_SYSTEM_AV_INFO: c_uint = 32;
    pub const SET_PROC_ADDRESS_CALLBACK: c_uint = 33;
    pub const SET_SUBSYSTEM_INFO: c_uint = 34;
    pub const SET_CONTROLLER_INFO: c_uint = 35;
    /// Carries the experimental flag in `libretro.h`; a frontend matching
    /// the bare 36 would never see the command.
    pub const SET_MEMORY_MAPS: c_uint = 36 | EXPERIMENTAL;
    /// Geometry-only change (aspect/size) that does not disturb timing.
    pub const SET_GEOMETRY: c_uint = 37;
    pub const GET_USERNAME: c_uint = 38;
    pub const GET_LANGUAGE: c_uint = 39;
    /// Lets the frontend state which hardware context it would rather
    /// provide, so a core that can do both Vulkan and GL picks the one we
    /// actually support well.
    pub const GET_PREFERRED_HW_RENDER: c_uint = 56;
    /// Asks which core-options API the frontend speaks. The answer decides
    /// which of `SET_VARIABLES`, `SET_CORE_OPTIONS*` or
    /// `SET_CORE_OPTIONS_V2*` the core then uses to declare its options, so
    /// a frontend that wants option categories must answer 2.
    pub const GET_CORE_OPTIONS_VERSION: c_uint = 52;
    /// Options API v1: a flat [`retro_core_option_definition`] array.
    pub const SET_CORE_OPTIONS: c_uint = 53;
    /// v1 with a translated array beside the US English one.
    pub const SET_CORE_OPTIONS_INTL: c_uint = 54;
    /// Asks the frontend to show or hide one option in its menu.
    pub const SET_CORE_OPTIONS_DISPLAY: c_uint = 55;
    pub const GET_DISK_CONTROL_INTERFACE_VERSION: c_uint = 57;
    pub const SET_DISK_CONTROL_EXT_INTERFACE: c_uint = 58;
    pub const GET_MESSAGE_INTERFACE_VERSION: c_uint = 59;
    pub const SET_MESSAGE_EXT: c_uint = 60;
    pub const GET_INPUT_MAX_USERS: c_uint = 61;
    pub const SET_AUDIO_BUFFER_STATUS_CALLBACK: c_uint = 62;
    pub const SET_MINIMUM_AUDIO_LATENCY: c_uint = 63;
    pub const SET_FASTFORWARDING_OVERRIDE: c_uint = 64;
    pub const SET_CONTENT_INFO_OVERRIDE: c_uint = 65;
    pub const GET_GAME_INFO_EXT: c_uint = 66;
    /// Options API v2: [`retro_core_options_v2`], options grouped into
    /// categories. The call returns `true` only when the frontend shows
    /// categories, which tells the core whether to use the short
    /// `desc_categorized` labels.
    pub const SET_CORE_OPTIONS_V2: c_uint = 67;
    /// v2 with a translated set beside the US English one.
    pub const SET_CORE_OPTIONS_V2_INTL: c_uint = 68;
    pub const SET_CORE_OPTIONS_UPDATE_DISPLAY_CALLBACK: c_uint = 69;
    /// The core changing one of its own option values.
    pub const SET_VARIABLE: c_uint = 70;
    pub const GET_JIT_CAPABLE: c_uint = 74;
    pub const GET_PLAYLIST_DIRECTORY: c_uint = 79;

    /// Flag OR-ed into commands `libretro.h` marks experimental.
    pub const EXPERIMENTAL: c_uint = 0x10000;
    pub const SET_SERIALIZATION_QUIRKS: c_uint = 44;
    pub const SET_SUPPORT_ACHIEVEMENTS: c_uint = 42 | EXPERIMENTAL;
    pub const GET_VFS_INTERFACE: c_uint = 45 | EXPERIMENTAL;
    pub const GET_AUDIO_VIDEO_ENABLE: c_uint = 47 | EXPERIMENTAL;
    pub const GET_FASTFORWARDING: c_uint = 49 | EXPERIMENTAL;
    pub const GET_INPUT_BITMASKS: c_uint = 51 | EXPERIMENTAL;
}

// ---------------------------------------------------------------------------
// Core options
// ---------------------------------------------------------------------------

/// The most values one option may list (`RETRO_NUM_CORE_OPTION_VALUES_MAX`).
///
/// The value arrays below are fixed-size in the C structs, so this number is
/// part of the ABI: getting it wrong misplaces every field after `values`.
pub const NUM_CORE_OPTION_VALUES_MAX: usize = 128;

/// One selectable value of an option. The list is terminated by an entry
/// with a null `value`; `label` is optional and falls back to `value`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct retro_core_option_value {
    pub value: *const c_char,
    pub label: *const c_char,
}

/// Options API v1: one option. Arrays end with a null `key`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct retro_core_option_definition {
    pub key: *const c_char,
    pub desc: *const c_char,
    pub info: *const c_char,
    pub values: [retro_core_option_value; NUM_CORE_OPTION_VALUES_MAX],
    /// Null means "the first value".
    pub default_value: *const c_char,
}

/// Argument of [`env::SET_CORE_OPTIONS_INTL`]: the US English definitions,
/// which are complete, and an optional translated set, which may be partial.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct retro_core_options_intl {
    pub us: *const retro_core_option_definition,
    pub local: *const retro_core_option_definition,
}

/// Options API v2: a category options can be filed under. Arrays end with
/// a null `key`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct retro_core_option_v2_category {
    pub key: *const c_char,
    pub desc: *const c_char,
    pub info: *const c_char,
}

/// Options API v2: one option.
///
/// `desc_categorized`/`info_categorized` are shorter labels for a frontend
/// that shows the category heading above the option, so the label need not
/// repeat it. Either may be null.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct retro_core_option_v2_definition {
    pub key: *const c_char,
    pub desc: *const c_char,
    pub desc_categorized: *const c_char,
    pub info: *const c_char,
    pub info_categorized: *const c_char,
    /// Null, or the key of one of the [`retro_core_option_v2_category`]s.
    pub category_key: *const c_char,
    pub values: [retro_core_option_value; NUM_CORE_OPTION_VALUES_MAX],
    pub default_value: *const c_char,
}

/// Argument of [`env::SET_CORE_OPTIONS_V2`].
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct retro_core_options_v2 {
    /// May be null when the core declares no categories.
    pub categories: *const retro_core_option_v2_category,
    pub definitions: *const retro_core_option_v2_definition,
}

/// Argument of [`env::SET_CORE_OPTIONS_DISPLAY`]: show or hide one option.
/// Cores use it to hide options that do nothing in the current mode.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct retro_core_option_display {
    pub key: *const c_char,
    pub visible: bool,
}

/// Argument of [`env::SET_CORE_OPTIONS_V2_INTL`].
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct retro_core_options_v2_intl {
    pub us: *const retro_core_options_v2,
    pub local: *const retro_core_options_v2,
}

/// Log levels used by [`retro_log_callback`].
pub mod log_level {
    use super::c_uint;
    pub const DEBUG: c_uint = 0;
    pub const INFO: c_uint = 1;
    pub const WARN: c_uint = 2;
    pub const ERROR: c_uint = 3;
}

/// The platform-native dynamic library extension for libretro cores.
///
/// Cores ship as `.dll`, `.so`, or `.dylib` depending on the host. The
/// official libretro buildbot names them `<name>_libretro.<ext>` on every
/// platform, which is the convention core discovery relies on.
pub const CORE_EXTENSION: &str = if cfg!(target_os = "windows") {
    "dll"
} else if cfg!(target_os = "macos") {
    "dylib"
} else {
    "so"
};

/// The `_libretro` filename suffix every buildbot core carries, ahead of
/// the extension.
pub const CORE_SUFFIX: &str = "_libretro";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_extension_matches_this_platform() {
        #[cfg(target_os = "windows")]
        assert_eq!(CORE_EXTENSION, "dll");
        #[cfg(target_os = "macos")]
        assert_eq!(CORE_EXTENSION, "dylib");
        #[cfg(all(unix, not(target_os = "macos")))]
        assert_eq!(CORE_EXTENSION, "so");
    }

    /// The hardware-framebuffer sentinel must never be mistaken for a real
    /// pointer — if this ever equalled a plausible address, a software
    /// frame would be treated as a hardware one and dereferenced.
    #[test]
    fn hw_framebuffer_sentinel_is_not_a_plausible_pointer() {
        assert_eq!(HW_FRAME_BUFFER_VALID as usize, usize::MAX);
    }

    /// The option structs embed a fixed 128-entry value array, so a wrong
    /// size here shifts `default_value` and every array element after the
    /// first — the probe would read garbage rather than fail.
    #[test]
    fn core_option_structs_match_the_c_layout() {
        use std::mem::size_of;
        let ptr = size_of::<*const c_char>();
        assert_eq!(size_of::<retro_core_option_value>(), 2 * ptr);
        assert_eq!(
            size_of::<retro_core_option_definition>(),
            3 * ptr + NUM_CORE_OPTION_VALUES_MAX * 2 * ptr + ptr
        );
        assert_eq!(
            size_of::<retro_core_option_v2_definition>(),
            6 * ptr + NUM_CORE_OPTION_VALUES_MAX * 2 * ptr + ptr
        );
        assert_eq!(size_of::<retro_core_options_v2>(), 2 * ptr);
    }

    #[test]
    fn experimental_commands_carry_the_flag() {
        assert_eq!(env::SET_MEMORY_MAPS, 0x10024);
        assert_eq!(env::GET_INPUT_BITMASKS, 0x10033);
    }

    /// Guards the SNES-vs-Xbox face-button trap documented on [`joypad`].
    #[test]
    fn joypad_layout_is_snes_ordered() {
        assert_eq!(joypad::B, 0, "B is the bottom face button, not the right one");
        assert_eq!(joypad::A, 8, "A is the right face button, not the bottom one");
    }
}
