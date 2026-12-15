//! Discovering a core's options by asking the core.
//!
//! # Why load the core at all
//!
//! A libretro core's options — renderer, upscaling, audio interpolation,
//! speed hacks — are not written down anywhere a frontend can read without
//! running it. They are declared by the core itself, through the environment
//! callback, while it is being set up: some cores declare them from inside
//! `retro_set_environment`, others during `retro_init`. The libretro info
//! files carry no option lists, and copying RetroArch's would be stale the
//! day a core added one. So [`probe_core_options`] does what a frontend does
//! when it opens a core, and stops before a game is ever involved:
//!
//! 1. load the library ([`Core::load`] — API version and system info);
//! 2. `retro_set_environment` with a callback that records the options;
//! 3. only if nothing was declared yet: `retro_init`, the other callbacks
//!    (after init, RetroArch's order), then `retro_deinit`;
//! 4. unload the library.
//!
//! Every core in the catalogue is checked this way, each in its own process,
//! by `examples/probe_core.rs`.
//!
//! The callback answers `GET_CORE_OPTIONS_VERSION` with 2, so a modern core
//! declares its options *with categories* (`SET_CORE_OPTIONS_V2`). Older
//! cores declare v1 definitions or the original `"Label; a|b|c"` variables,
//! and all three shapes are normalised into one [`CoreOptions`].
//!
//! # One probe at a time, by construction
//!
//! The environment callback is a bare C function pointer with no user-data
//! argument, so whatever it records has to live in a static. A process-wide
//! lock is held for the whole probe, which also honours the libretro rule
//! that matters most here: most cores keep global state, so two instances of
//! one core — or one core being probed while another is mid-`retro_init` —
//! is not something they survive. Unloading the library at the end resets a
//! core's statics, so a probe leaves nothing behind for the game that is
//! later run with the same core.
//!
//! # What the callback does not do
//!
//! It answers only what a core asks during setup: directories, the language,
//! the options handshake, a logging shim. Every command that only makes
//! sense with a game running (hardware rendering, rumble, cameras) is
//! answered `false`, which every core is written to tolerate. Nothing here
//! loads a game, and nothing here touches the network.

use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_uint, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use libretro_sys::{
    env, retro_core_option_definition, retro_core_option_display, retro_core_option_v2_category,
    retro_core_option_v2_definition, retro_core_option_value, retro_core_options_intl,
    retro_core_options_v2, retro_core_options_v2_intl, retro_log_callback, retro_variable,
    NUM_CORE_OPTION_VALUES_MAX,
};

use crate::core::{Core, LoadError, SystemInfo};

/// Which options API a core used to declare its options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OptionsApi {
    /// The core declared no options at all — common for small cores.
    None,
    /// `SET_VARIABLES`: `"Label; value1|value2"` strings, no descriptions.
    Variables,
    /// `SET_CORE_OPTIONS` / `_INTL`: labelled values and help text.
    V1,
    /// `SET_CORE_OPTIONS_V2` / `_INTL`: v1 plus categories.
    V2,
}

/// A v2 option category.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionCategory {
    pub key: String,
    pub desc: String,
    pub info: String,
}

/// One selectable value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionValue {
    /// What is stored in the `.opt` file and handed back to the core.
    pub value: String,
    /// What a person reads. The value itself when the core gave no label.
    pub label: String,
}

/// One core option, normalised across the three APIs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreOption {
    /// The key, e.g. `snes9x_overclock`. This is the `.opt` file key.
    pub key: String,
    /// The full label, e.g. `"Video > Aspect Ratio"`-style strings in v2.
    pub desc: String,
    /// The shorter label for display under the category heading (v2 only).
    pub desc_categorized: Option<String>,
    /// Help text; empty for `SET_VARIABLES` cores.
    pub info: String,
    pub info_categorized: Option<String>,
    /// The v2 category key, when the core filed the option under one.
    pub category: Option<String>,
    pub values: Vec<OptionValue>,
    /// The core's own default value.
    pub default: String,
    /// `false` when the core asked the frontend to hide the option
    /// (`SET_CORE_OPTIONS_DISPLAY`), usually because it does nothing in the
    /// core's default configuration.
    pub visible: bool,
}

impl CoreOption {
    /// The label to show beneath a category heading.
    pub fn short_label(&self) -> &str {
        self.desc_categorized.as_deref().filter(|s| !s.is_empty()).unwrap_or(&self.desc)
    }

    /// The help text to show beneath a category heading.
    pub fn short_info(&self) -> &str {
        self.info_categorized.as_deref().filter(|s| !s.is_empty()).unwrap_or(&self.info)
    }

    /// Whether the option is an on/off switch: exactly two values, which are
    /// `enabled`/`disabled` (the libretro convention), `true`/`false`,
    /// `on`/`off` or `yes`/`no`, in any case. Returns the "on" value when it is.
    pub fn toggle_on_value(&self) -> Option<&str> {
        if self.values.len() != 2 {
            return None;
        }
        let pair = |on: &str, off: &str| {
            let a = &self.values[0].value;
            let b = &self.values[1].value;
            if a.eq_ignore_ascii_case(on) && b.eq_ignore_ascii_case(off) {
                Some(a.as_str())
            } else if b.eq_ignore_ascii_case(on) && a.eq_ignore_ascii_case(off) {
                Some(b.as_str())
            } else {
                None
            }
        };
        pair("enabled", "disabled")
            .or_else(|| pair("true", "false"))
            .or_else(|| pair("on", "off"))
            .or_else(|| pair("yes", "no"))
    }

    /// The label of a value, or the value itself if it is not one of ours.
    pub fn label_of<'a>(&'a self, value: &'a str) -> &'a str {
        self.values
            .iter()
            .find(|v| v.value == value)
            .map(|v| v.label.as_str())
            .unwrap_or(value)
    }
}

/// Everything a core declared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreOptions {
    pub api: OptionsApi,
    /// v2 categories, in the core's order. Empty for older APIs.
    pub categories: Vec<OptionCategory>,
    /// Options in the core's order.
    pub options: Vec<CoreOption>,
}

impl CoreOptions {
    fn none() -> Self {
        Self { api: OptionsApi::None, categories: Vec::new(), options: Vec::new() }
    }

    pub fn option(&self, key: &str) -> Option<&CoreOption> {
        self.options.iter().find(|o| o.key == key)
    }

    pub fn category(&self, key: &str) -> Option<&OptionCategory> {
        self.categories.iter().find(|c| c.key == key)
    }
}

/// What one probe learned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeReport {
    /// From `retro_get_system_info`. `library_name` is what RetroArch names
    /// a core's config directory and `.opt` file after.
    pub system_info: SystemInfo,
    pub options: CoreOptions,
}

/// Directories handed to the core while it initialises.
///
/// Cores ask for these during `retro_init` and some remember the pointer, so
/// real directories are supplied rather than refusals: the BIOS directory the
/// game will later run with, and a save directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeDirs {
    pub system: PathBuf,
    pub save: PathBuf,
}

/// Why a probe failed.
#[derive(Debug, thiserror::Error)]
pub enum ProbeError {
    #[error(transparent)]
    Load(#[from] LoadError),
    #[error("a path handed to the core contains a NUL byte: {}", .0.display())]
    NulInPath(PathBuf),
}

/// Loads the core at `core_path`, records the options it declares, and
/// unloads it. Blocking; run it off any UI thread.
///
/// Probes are serialised process-wide (see the module documentation), so a
/// second caller waits for the first.
///
/// # Trust
///
/// This executes the core's initialisation code, exactly as running a game
/// with it would. That is the same trust decision the user made when they
/// installed the core.
pub fn probe_core_options(core_path: &Path, dirs: &ProbeDirs) -> Result<ProbeReport, ProbeError> {
    let _one_at_a_time = lock(&PROBE_LOCK);

    let to_c = |path: &Path| {
        CString::new(path.to_string_lossy().into_owned())
            .map_err(|_| ProbeError::NulInPath(path.to_path_buf()))
    };
    let state = ProbeState {
        core_path: to_c(core_path)?,
        system_dir: to_c(&dirs.system)?,
        save_dir: to_c(&dirs.save)?,
        captured: None,
        hidden: HashSet::new(),
        defaults: HashMap::new(),
    };
    *lock(&STATE) = Some(state);
    // Clears the state on every exit path, including a load failure. Declared
    // before the core so it drops *after* the library is unloaded: the core
    // may hold on to the directory pointers until then.
    let _clear = ClearState;

    let core = Core::load(core_path)?;
    let api = *core.api();
    // SAFETY: RetroArch's setup order — set_environment, init, then the
    // video/audio/input callbacks — on a library `Core::load` has verified;
    // the callbacks are `extern "C"` functions that never unwind.
    //
    // The order matters: cores are written against RetroArch, and some
    // (Mesen) create the objects their `retro_set_video_refresh` writes into
    // during `retro_init`, so setting the callbacks first crashes them.
    unsafe {
        (api.retro_set_environment)(environment);
    }
    // Nearly every core declares its options from `retro_set_environment`,
    // and then there is nothing more to learn. `retro_init` is called only
    // for a core that has declared nothing yet: running init and deinit with
    // no game is not something RetroArch ever does, and some cores' deinit
    // assumes a game was loaded (VBA-M shuts down a sound driver that only
    // exists once a game runs, and crashes).
    let declared_already = lock(&STATE).as_ref().is_some_and(|state| state.captured.is_some());
    if !declared_already {
        // SAFETY: as above.
        unsafe {
            trace_step("init");
            (api.retro_init)();
            (api.retro_set_video_refresh)(video_refresh);
            (api.retro_set_audio_sample)(audio_sample);
            (api.retro_set_audio_sample_batch)(audio_sample_batch);
            (api.retro_set_input_poll)(input_poll);
            (api.retro_set_input_state)(input_state);
            trace_step("deinit");
            (api.retro_deinit)();
        }
    }
    let system_info = core.system_info().clone();
    trace_step("unload");
    drop(core);
    trace_step("done");

    let mut guard = lock(&STATE);
    let state = guard.as_mut().expect("probe state is set for the whole probe");
    let mut options = state.captured.take().unwrap_or_else(CoreOptions::none);
    for option in &mut options.options {
        option.visible = !state.hidden.contains(&option.key);
    }
    Ok(ProbeReport { system_info, options })
}

// ---------------------------------------------------------------------------
// The static half: what the C callbacks can reach
// ---------------------------------------------------------------------------

static PROBE_LOCK: Mutex<()> = Mutex::new(());
static STATE: Mutex<Option<ProbeState>> = Mutex::new(None);

struct ProbeState {
    core_path: CString,
    system_dir: CString,
    save_dir: CString,
    captured: Option<CoreOptions>,
    hidden: HashSet<String>,
    defaults: HashMap<String, CString>,
}

struct ClearState;

impl Drop for ClearState {
    fn drop(&mut self) {
        *lock(&STATE) = None;
    }
}

/// Locks without panicking on poison: the data is plain, a poisoned lock only
/// means an earlier probe panicked mid-way, and panicking inside an
/// `extern "C"` callback would abort the process.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Upper bound on any null-terminated array walked here, so a core handing
/// over a corrupt pointer produces a truncated list rather than a hang.
const MAX_ENTRIES: usize = 4096;

unsafe extern "C" fn environment(cmd: c_uint, data: *mut c_void) -> bool {
    trace_step(&format!("environment command {cmd}"));
    match cmd {
        env::GET_CORE_OPTIONS_VERSION => {
            if data.is_null() {
                return false;
            }
            *(data as *mut c_uint) = 2;
            true
        }
        env::SET_VARIABLES => {
            if !data.is_null() {
                store(read_variables(data as *const retro_variable));
            }
            true
        }
        env::SET_CORE_OPTIONS => {
            if !data.is_null() {
                store(read_v1(data as *const retro_core_option_definition));
            }
            true
        }
        env::SET_CORE_OPTIONS_INTL => {
            // `us` is complete; `local` may be a partial translation. The
            // client is English, so `us` is the one to record.
            if let Some(intl) = (data as *const retro_core_options_intl).as_ref() {
                if !intl.us.is_null() {
                    store(read_v1(intl.us));
                }
            }
            true
        }
        env::SET_CORE_OPTIONS_V2 => {
            if !data.is_null() {
                store(read_v2(data as *const retro_core_options_v2));
            }
            // `true` tells the core categories will be shown.
            true
        }
        env::SET_CORE_OPTIONS_V2_INTL => {
            if let Some(intl) = (data as *const retro_core_options_v2_intl).as_ref() {
                if !intl.us.is_null() {
                    store(read_v2(intl.us));
                }
            }
            true
        }
        env::SET_CORE_OPTIONS_DISPLAY => {
            if let Some(display) = (data as *const retro_core_option_display).as_ref() {
                if let Some(key) = text(display.key) {
                    if let Some(state) = lock(&STATE).as_mut() {
                        if display.visible {
                            state.hidden.remove(&key);
                        } else {
                            state.hidden.insert(key);
                        }
                    }
                }
            }
            true
        }
        env::GET_VARIABLE => {
            // Answered with the option's default, as every frontend does.
            // Saved values are not handed over: what is being discovered is
            // the core's own defaults. Answering "no value" is allowed by the
            // API, but some cores (Mesen, VBA-M) read the value without
            // checking and crash on it.
            let Some(var) = (data as *mut retro_variable).as_mut() else {
                return false;
            };
            let Some(key) = text(var.key) else {
                var.value = std::ptr::null();
                return false;
            };
            match lock(&STATE).as_ref().and_then(|state| state.defaults.get(&key)) {
                Some(value) => {
                    var.value = value.as_ptr();
                    true
                }
                None => {
                    var.value = std::ptr::null();
                    false
                }
            }
        }
        env::GET_VARIABLE_UPDATE => {
            if data.is_null() {
                return false;
            }
            *(data as *mut bool) = false;
            true
        }
        env::GET_SYSTEM_DIRECTORY | env::GET_CORE_ASSETS_DIRECTORY => {
            give_path(data, |state| state.system_dir.as_ptr())
        }
        env::GET_SAVE_DIRECTORY => give_path(data, |state| state.save_dir.as_ptr()),
        env::GET_LIBRETRO_PATH => give_path(data, |state| state.core_path.as_ptr()),
        env::GET_LANGUAGE => {
            if data.is_null() {
                return false;
            }
            *(data as *mut c_uint) = 0; // RETRO_LANGUAGE_ENGLISH
            true
        }
        env::GET_CAN_DUPE => {
            if data.is_null() {
                return false;
            }
            *(data as *mut bool) = true;
            true
        }
        env::GET_LOG_INTERFACE => {
            let Some(callback) = (data as *mut retro_log_callback).as_mut() else {
                return false;
            };
            callback.log = Some(log_callback());
            true
        }
        // Declarations the core makes about itself. Accepting them changes
        // nothing — no game is loaded — and some cores treat a refusal of
        // e.g. the pixel format as fatal.
        env::SET_ROTATION
        | env::SET_PERFORMANCE_LEVEL
        | env::SET_PIXEL_FORMAT
        | env::SET_INPUT_DESCRIPTORS
        | env::SET_SUPPORT_NO_GAME
        | env::SET_SUBSYSTEM_INFO
        | env::SET_CONTROLLER_INFO
        | env::SET_MEMORY_MAPS
        | env::SET_SERIALIZATION_QUIRKS
        | env::SET_SUPPORT_ACHIEVEMENTS
        | env::SET_CONTENT_INFO_OVERRIDE
        | env::SET_MINIMUM_AUDIO_LATENCY => true,
        // Everything else — hardware rendering, rumble, VFS, perf counters,
        // message interfaces — is a refusal, which libretro defines as
        // "not supported" and every core handles.
        other => {
            tracing::trace!(cmd = other, "core options probe: environment command not handled");
            false
        }
    }
}

unsafe fn give_path(data: *mut c_void, pick: impl FnOnce(&ProbeState) -> *const c_char) -> bool {
    if data.is_null() {
        return false;
    }
    match lock(&STATE).as_ref() {
        Some(state) => {
            *(data as *mut *const c_char) = pick(state);
            true
        }
        None => false,
    }
}

/// With `STREAMIT_PROBE_TRACE` set, prints each step of a probe and every
/// environment command to stderr, so a core that crashes the process shows
/// where it stopped (see `examples/probe_core.rs`).
fn trace_step(step: &str) {
    if std::env::var_os("STREAMIT_PROBE_TRACE").is_some() {
        eprintln!("probe: {step}");
    }
}

fn store(options: CoreOptions) {
    if let Some(state) = lock(&STATE).as_mut() {
        // Defaults handed out by GET_VARIABLE. Entries are only ever added:
        // a core may still hold a pointer from an earlier answer, and a
        // CString's buffer stays put while the map grows.
        for option in &options.options {
            if !state.defaults.contains_key(&option.key) {
                if let Ok(value) = CString::new(option.default.clone()) {
                    state.defaults.insert(option.key.clone(), value);
                }
            }
        }
        state.captured = Some(options);
    }
}

unsafe extern "C" fn video_refresh(_: *const c_void, _: c_uint, _: c_uint, _: usize) {}
unsafe extern "C" fn audio_sample(_: i16, _: i16) {}
unsafe extern "C" fn audio_sample_batch(_: *const i16, frames: usize) -> usize {
    frames
}
unsafe extern "C" fn input_poll() {}
unsafe extern "C" fn input_state(_: c_uint, _: c_uint, _: c_uint, _: c_uint) -> i16 {
    0
}

/// The log callback handed to the core.
///
/// libretro's log function is variadic `printf`, which stable Rust cannot
/// define. This one takes only the two fixed arguments and records the
/// format string unformatted. That is sound at the ABI level on every
/// platform the buildbot targets: the fixed arguments arrive where a
/// non-variadic callee expects them (registers on Windows x64, SysV x86-64
/// and AArch64 alike), and the variadic ones, which the caller cleans up,
/// are simply never read. Answering the request at all matters because some
/// cores store whatever the frontend wrote and call it unconditionally.
fn log_callback() -> unsafe extern "C" fn(c_uint, *const c_char, ...) {
    unsafe extern "C" fn log_fixed(level: c_uint, fmt: *const c_char) {
        if let Some(message) = text(fmt) {
            tracing::trace!(level, message = message.trim_end(), "core log during options probe");
        }
    }
    // SAFETY: see above — both are C function pointers of the same size, and
    // the callee reads only the fixed parameters.
    unsafe {
        std::mem::transmute::<
            unsafe extern "C" fn(c_uint, *const c_char),
            unsafe extern "C" fn(c_uint, *const c_char, ...),
        >(log_fixed)
    }
}

// ---------------------------------------------------------------------------
// Reading the three option shapes
// ---------------------------------------------------------------------------

/// Copies a C string out, or `None` for null.
unsafe fn text(ptr: *const c_char) -> Option<String> {
    (!ptr.is_null()).then(|| CStr::from_ptr(ptr).to_string_lossy().into_owned())
}

unsafe fn read_values(values: &[retro_core_option_value; NUM_CORE_OPTION_VALUES_MAX]) -> Vec<OptionValue> {
    values
        .iter()
        .map_while(|v| {
            let value = text(v.value)?;
            let label = text(v.label).filter(|l| !l.is_empty()).unwrap_or_else(|| value.clone());
            Some(OptionValue { value, label })
        })
        .collect()
}

/// The declared default, or the first value when the core gave none or gave
/// one that is not in its own list (libretro's rule).
fn resolve_default(declared: Option<String>, values: &[OptionValue]) -> String {
    match declared {
        Some(d) if values.iter().any(|v| v.value == d) => d,
        _ => values.first().map(|v| v.value.clone()).unwrap_or_default(),
    }
}

unsafe fn read_variables(mut var: *const retro_variable) -> CoreOptions {
    let mut options = Vec::new();
    for _ in 0..MAX_ENTRIES {
        let Some(entry) = var.as_ref() else { break };
        let Some(key) = text(entry.key) else { break };
        if let Some(option) = text(entry.value).and_then(|value| parse_variable(key, &value)) {
            options.push(option);
        }
        var = var.add(1);
    }
    CoreOptions { api: OptionsApi::Variables, categories: Vec::new(), options }
}

/// Parses one `SET_VARIABLES` value: `"Label; first|second|third"`, where the
/// first value is the default.
pub(crate) fn parse_variable(key: String, value: &str) -> Option<CoreOption> {
    let (desc, list) = value.split_once(';')?;
    let values: Vec<OptionValue> = list
        .trim_start()
        .split('|')
        .filter(|v| !v.is_empty())
        .map(|v| OptionValue { value: v.to_string(), label: v.to_string() })
        .collect();
    let default = resolve_default(None, &values);
    Some(CoreOption {
        key,
        desc: desc.trim().to_string(),
        desc_categorized: None,
        info: String::new(),
        info_categorized: None,
        category: None,
        values,
        default,
        visible: true,
    })
}

unsafe fn read_v1(mut def: *const retro_core_option_definition) -> CoreOptions {
    let mut options = Vec::new();
    for _ in 0..MAX_ENTRIES {
        let Some(entry) = def.as_ref() else { break };
        let Some(key) = text(entry.key) else { break };
        let values = read_values(&entry.values);
        let default = resolve_default(text(entry.default_value), &values);
        options.push(CoreOption {
            desc: text(entry.desc).unwrap_or_else(|| key.clone()),
            key,
            desc_categorized: None,
            info: text(entry.info).unwrap_or_default(),
            info_categorized: None,
            category: None,
            values,
            default,
            visible: true,
        });
        def = def.add(1);
    }
    CoreOptions { api: OptionsApi::V1, categories: Vec::new(), options }
}

unsafe fn read_v2(set: *const retro_core_options_v2) -> CoreOptions {
    let Some(set) = set.as_ref() else { return CoreOptions::none() };

    let mut categories = Vec::new();
    let mut cat: *const retro_core_option_v2_category = set.categories;
    for _ in 0..MAX_ENTRIES {
        let Some(entry) = cat.as_ref() else { break };
        let Some(key) = text(entry.key) else { break };
        categories.push(OptionCategory {
            desc: text(entry.desc).unwrap_or_else(|| key.clone()),
            key,
            info: text(entry.info).unwrap_or_default(),
        });
        cat = cat.add(1);
    }

    let mut options = Vec::new();
    let mut def: *const retro_core_option_v2_definition = set.definitions;
    for _ in 0..MAX_ENTRIES {
        let Some(entry) = def.as_ref() else { break };
        let Some(key) = text(entry.key) else { break };
        let values = read_values(&entry.values);
        let default = resolve_default(text(entry.default_value), &values);
        // A category key that names no declared category is dropped, so the
        // option lands with the uncategorised ones instead of under a
        // heading that does not exist.
        let category = text(entry.category_key)
            .filter(|k| !k.is_empty() && categories.iter().any(|c: &OptionCategory| &c.key == k));
        options.push(CoreOption {
            desc: text(entry.desc).unwrap_or_else(|| key.clone()),
            key,
            desc_categorized: text(entry.desc_categorized),
            info: text(entry.info).unwrap_or_default(),
            info_categorized: text(entry.info_categorized),
            category,
            values,
            default,
            visible: true,
        });
        def = def.add(1);
    }

    CoreOptions { api: OptionsApi::V2, categories, options }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(v: &CStr, l: Option<&CStr>) -> retro_core_option_value {
        retro_core_option_value {
            value: v.as_ptr(),
            label: l.map_or(std::ptr::null(), CStr::as_ptr),
        }
    }

    fn values(list: &[retro_core_option_value]) -> [retro_core_option_value; NUM_CORE_OPTION_VALUES_MAX] {
        let mut out = [retro_core_option_value { value: std::ptr::null(), label: std::ptr::null() };
            NUM_CORE_OPTION_VALUES_MAX];
        out[..list.len()].copy_from_slice(list);
        out
    }

    #[test]
    fn variables_take_the_first_value_as_default() {
        let option = parse_variable("snes9x_overclock".into(), "SuperFX Overclock; 100%|150%|200%")
            .expect("parses");
        assert_eq!(option.desc, "SuperFX Overclock");
        assert_eq!(option.default, "100%");
        assert_eq!(option.values.len(), 3);
        assert!(parse_variable("broken".into(), "no separator").is_none());
    }

    #[test]
    fn variable_arrays_are_read_up_to_the_null_key() {
        let vars = [
            retro_variable { key: c"a_mode".as_ptr(), value: c"Mode; fast|accurate".as_ptr() },
            retro_variable { key: c"a_flag".as_ptr(), value: c"Flag; disabled|enabled".as_ptr() },
            retro_variable { key: std::ptr::null(), value: std::ptr::null() },
        ];
        let options = unsafe { read_variables(vars.as_ptr()) };
        assert_eq!(options.api, OptionsApi::Variables);
        assert_eq!(options.options.len(), 2);
        assert_eq!(options.options[1].toggle_on_value(), Some("enabled"));
        assert_eq!(options.options[0].toggle_on_value(), None);
    }

    #[test]
    fn v1_definitions_use_labels_and_fall_back_to_the_first_value() {
        let defs = [
            retro_core_option_definition {
                key: c"core_renderer".as_ptr(),
                desc: c"Renderer".as_ptr(),
                info: c"Which renderer to use.".as_ptr(),
                values: values(&[value(c"hw", Some(c"Hardware")), value(c"sw", None)]),
                default_value: c"sw".as_ptr(),
            },
            retro_core_option_definition {
                key: c"core_bad_default".as_ptr(),
                desc: c"Odd".as_ptr(),
                info: std::ptr::null(),
                values: values(&[value(c"x", None), value(c"y", None)]),
                default_value: c"not-listed".as_ptr(),
            },
            retro_core_option_definition {
                key: std::ptr::null(),
                desc: std::ptr::null(),
                info: std::ptr::null(),
                values: values(&[]),
                default_value: std::ptr::null(),
            },
        ];
        let options = unsafe { read_v1(defs.as_ptr()) };
        assert_eq!(options.api, OptionsApi::V1);
        assert_eq!(options.options.len(), 2);
        let renderer = &options.options[0];
        assert_eq!(renderer.default, "sw");
        assert_eq!(renderer.values[0].label, "Hardware");
        assert_eq!(renderer.values[1].label, "sw", "missing label falls back to the value");
        assert_eq!(renderer.label_of("hw"), "Hardware");
        assert_eq!(options.options[1].default, "x");
    }

    #[test]
    fn v2_options_keep_their_categories() {
        let cats = [
            retro_core_option_v2_category {
                key: c"video".as_ptr(),
                desc: c"Video".as_ptr(),
                info: c"Picture settings.".as_ptr(),
            },
            retro_core_option_v2_category { key: std::ptr::null(), desc: std::ptr::null(), info: std::ptr::null() },
        ];
        let defs = [
            retro_core_option_v2_definition {
                key: c"c_scale".as_ptr(),
                desc: c"Video > Internal Resolution".as_ptr(),
                desc_categorized: c"Internal Resolution".as_ptr(),
                info: c"Renders at a multiple of native.".as_ptr(),
                info_categorized: std::ptr::null(),
                category_key: c"video".as_ptr(),
                values: values(&[value(c"1x", None), value(c"2x", None)]),
                default_value: std::ptr::null(),
            },
            retro_core_option_v2_definition {
                key: c"c_orphan".as_ptr(),
                desc: c"Orphan".as_ptr(),
                desc_categorized: std::ptr::null(),
                info: std::ptr::null(),
                info_categorized: std::ptr::null(),
                category_key: c"missing".as_ptr(),
                values: values(&[value(c"on", None), value(c"off", None)]),
                default_value: c"off".as_ptr(),
            },
            retro_core_option_v2_definition {
                key: std::ptr::null(),
                desc: std::ptr::null(),
                desc_categorized: std::ptr::null(),
                info: std::ptr::null(),
                info_categorized: std::ptr::null(),
                category_key: std::ptr::null(),
                values: values(&[]),
                default_value: std::ptr::null(),
            },
        ];
        let set = retro_core_options_v2 { categories: cats.as_ptr(), definitions: defs.as_ptr() };
        let options = unsafe { read_v2(&set) };
        assert_eq!(options.api, OptionsApi::V2);
        assert_eq!(options.categories.len(), 1);
        let scale = options.option("c_scale").unwrap();
        assert_eq!(scale.category.as_deref(), Some("video"));
        assert_eq!(scale.short_label(), "Internal Resolution");
        assert_eq!(scale.short_info(), "Renders at a multiple of native.");
        assert_eq!(scale.default, "1x");
        let orphan = options.option("c_orphan").unwrap();
        assert_eq!(orphan.category, None, "an unknown category key is dropped");
        assert_eq!(orphan.toggle_on_value(), Some("on"));
        // mGBA spells its switches ON/OFF and yes/no; case does not matter.
        let mut upper = orphan.clone();
        upper.values = vec![
            OptionValue { value: "no".into(), label: "no".into() },
            OptionValue { value: "YES".into(), label: "YES".into() },
        ];
        assert_eq!(upper.toggle_on_value(), Some("YES"));
    }

    #[test]
    fn a_missing_library_is_a_load_error_and_leaves_no_state_behind() {
        let dirs = ProbeDirs { system: std::env::temp_dir(), save: std::env::temp_dir() };
        let err = probe_core_options(Path::new("definitely/not/a/core.dll"), &dirs).unwrap_err();
        assert!(matches!(err, ProbeError::Load(LoadError::Library { .. })));
        assert!(lock(&STATE).is_none());
    }

    /// Probes real buildbot cores: snes9x (v1 options via the INTL call) and
    /// mGBA (v2, with categories). Downloads them into `target/probe-test`.
    /// Run with `cargo test -p libretro-host -- --ignored`.
    #[test]
    #[ignore = "downloads cores from buildbot.libretro.com"]
    fn probes_real_cores() {
        let platform = if cfg!(all(windows, target_arch = "x86_64")) {
            "windows/x86_64"
        } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            "linux/x86_64"
        } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            "apple/osx/arm64"
        } else {
            eprintln!("no buildbot nightlies verified for this platform");
            return;
        };
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/probe-test");
        std::fs::create_dir_all(&dir).unwrap();
        let dirs = ProbeDirs { system: dir.join("system"), save: dir.join("saves") };
        std::fs::create_dir_all(&dirs.system).unwrap();
        std::fs::create_dir_all(&dirs.save).unwrap();

        let fetch = |name: &str| -> PathBuf {
            let file = format!("{name}_libretro.{}", libretro_sys::CORE_EXTENSION);
            let core = dir.join(&file);
            if !core.is_file() {
                let zip = dir.join(format!("{file}.zip"));
                let url = format!("https://buildbot.libretro.com/nightly/{platform}/latest/{file}.zip");
                let ok = std::process::Command::new("curl")
                    .args(["-sSfL", "-o"])
                    .arg(&zip)
                    .arg(&url)
                    .status()
                    .expect("curl")
                    .success();
                assert!(ok, "download {url}");
                let mut archive = zip::ZipArchive::new(std::fs::File::open(&zip).unwrap()).unwrap();
                let mut member = archive.by_name(&file).expect("core in zip");
                let mut out = std::fs::File::create(&core).unwrap();
                std::io::copy(&mut member, &mut out).unwrap();
            }
            core
        };

        let snes9x = probe_core_options(&fetch("snes9x"), &dirs).expect("probe snes9x");
        assert_eq!(snes9x.system_info.library_name, "Snes9x");
        assert!(snes9x.options.options.len() > 10, "{:?}", snes9x.options.api);
        assert!(snes9x.options.option("snes9x_overclock_superfx").is_some());

        let mgba = probe_core_options(&fetch("mgba"), &dirs).expect("probe mgba");
        assert_eq!(mgba.system_info.library_name, "mGBA");
        assert_eq!(mgba.options.api, OptionsApi::V2);
        assert!(!mgba.options.categories.is_empty());
        assert!(mgba.options.options.iter().any(|o| o.category.is_some()));

        // Probing the same core twice in one process must work: the library
        // is unloaded between probes, so its statics start fresh.
        let again = probe_core_options(&fetch("snes9x"), &dirs).expect("second probe");
        assert_eq!(again.options, snes9x.options);
    }
}
