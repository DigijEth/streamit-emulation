//! A core's own configuration files, beside its libretro options.
//!
//! Some cores keep most of their settings in files of their own rather than
//! in libretro options: Dolphin has `Dolphin.ini` and `GFX.ini` with hundreds
//! of keys. The settings window edits those files too, via this module.
//!
//! # Keys the core overwrites
//!
//! A core may set some of its own config keys from its libretro options
//! every time a game starts. Editing such a key in the file changes
//! nothing; the libretro option wins. Each [`NativeConfigFile`] lists those
//! keys ([`NativeConfigFile::forced`]) so the window can mark them and point
//! at the option that controls them, instead of letting an edit silently
//! vanish.
//!
//! The lists are read from each core's source, not guessed. Dolphin's come
//! from `libretro/dolphin` at commit `255dd775a` (2026-12-13): every
//! `Config::SetBase`/`SetCurrent` call in `DolphinLibretro/Boot.cpp` and
//! `Main.cpp`, mapped to its file, section and key through
//! `Core/Config/MainSettings.cpp` and `GraphicsSettings.cpp`.
//!
//! # Which cores need a custom settings menu
//!
//! Checked in each catalogued core's libretro source (December 2026):
//!
//! - **Needs one:** Dolphin. Most of its settings live in `Dolphin.ini` and
//!   `GFX.ini`, not in libretro options.
//! - **Libretro options only, no menu needed:** PPSSPP (its libretro build
//!   calls `g_Config.Load("", "")` with no file and never saves), Flycast, the
//!   PS2 core (`libretro/ps2`), and every smaller core in the catalogue
//!   (Snes9x, Mesen, mGBA and the rest), none of which write config files.
//!
//! A core added to the catalogue gets the same check before it ships.
//!
//! # Where the files are
//!
//! A core picks its folder from the directories the frontend hands it, so
//! [`NativeConfigFile::candidates`] lists every place the core might use, in
//! its own order of preference. The first that exists is the live file; if
//! none exists yet, the core has not run a game and will create the first
//! one.

use std::path::{Path, PathBuf};

/// The directories a core is given when it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreDirs {
    pub system: PathBuf,
    pub save: PathBuf,
}

/// One of a core's own config files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeConfigFile {
    /// What the file is, e.g. "Graphics (GFX.ini)".
    pub label: &'static str,
    /// The file name, e.g. `GFX.ini`.
    pub file_name: &'static str,
    /// Paths the core may use, relative to [`CoreDirs`], in its order.
    locations: &'static [Location],
    /// `(section, key)` pairs the core sets from its libretro options at
    /// every launch.
    pub forced: &'static [(&'static str, &'static str)],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Location {
    /// Under the save directory.
    Save(&'static str),
    /// Under the system directory.
    System(&'static str),
}

impl NativeConfigFile {
    /// Every path the core may keep this file at, in the core's order.
    pub fn candidates(&self, dirs: &CoreDirs) -> Vec<PathBuf> {
        self.locations
            .iter()
            .map(|location| match location {
                Location::Save(rel) => dirs.save.join(rel),
                Location::System(rel) => dirs.system.join(rel),
            })
            .map(|dir| dir.join(self.file_name))
            .collect()
    }

    /// The file the core uses: the first candidate that exists, else the
    /// first candidate (where the core will create it).
    pub fn resolve(&self, dirs: &CoreDirs) -> (PathBuf, bool) {
        let candidates = self.candidates(dirs);
        match candidates.iter().find(|path| path.is_file()) {
            Some(found) => (found.clone(), true),
            None => (candidates[0].clone(), false),
        }
    }

    /// Whether the core overwrites `section`/`key` from its libretro options
    /// at launch. Case-insensitive, as the cores read these files.
    pub fn is_forced(&self, section: &str, key: &str) -> bool {
        self.forced
            .iter()
            .any(|(s, k)| s.eq_ignore_ascii_case(section) && k.eq_ignore_ascii_case(key))
    }
}

/// A core's own config files, for the cores that have them.
pub fn native_config_files(short_name: &str) -> &'static [NativeConfigFile] {
    match short_name {
        "dolphin" => DOLPHIN,
        _ => &[],
    }
}

/// Dolphin (libretro): `<save>/User/Config`, else
/// `<system>/dolphin-emu/User/Config` (`DolphinLibretro/Boot.cpp`).
const DOLPHIN_LOCATIONS: &[Location] =
    &[Location::Save("User/Config"), Location::System("dolphin-emu/User/Config")];

const DOLPHIN: &[NativeConfigFile] = &[
    NativeConfigFile {
        label: "Emulation (Dolphin.ini)",
        file_name: "Dolphin.ini",
        locations: DOLPHIN_LOCATIONS,
        forced: DOLPHIN_MAIN_FORCED,
    },
    NativeConfigFile {
        label: "Graphics (GFX.ini)",
        file_name: "GFX.ini",
        locations: DOLPHIN_LOCATIONS,
        forced: DOLPHIN_GFX_FORCED,
    },
];

/// `Dolphin.ini` keys the libretro core sets at every launch.
const DOLPHIN_MAIN_FORCED: &[(&str, &str)] = &[
    ("BluetoothPassthrough", "Enabled"),
    ("Core", "AccurateCPUCache"),
    ("Core", "AudioFillGaps"),
    ("Core", "AudioLatency"),
    ("Core", "CPUCore"),
    ("Core", "CPUThread"),
    ("Core", "DPL2Decoder"),
    ("Core", "DSPHLE"),
    ("Core", "DefaultISO"),
    ("Core", "EmulationSpeed"),
    ("Core", "EnableCheats"),
    ("Core", "FallbackRegion"),
    ("Core", "FastDiscSpeed"),
    ("Core", "Fastmem"),
    ("Core", "FastmemArena"),
    ("Core", "LoadGameIntoMemory"),
    ("Core", "MMU"),
    ("Core", "Overclock"),
    ("Core", "OverclockEnable"),
    ("Core", "PrecisionFrameTiming"),
    ("Core", "RushFramePresentation"),
    ("Core", "SelectedLanguage"),
    ("Core", "SerialPort1"),
    ("Core", "SkipIPL"),
    ("Core", "SmoothEarlyPresentation"),
    ("Core", "SyncGPU"),
    ("Core", "WiimoteContinuousScanning"),
    ("DSP", "Backend"),
    ("DSP", "DumpAudio"),
    ("DSP", "EnableJIT"),
    ("EmulatedUSBDevices", "EmulateWiiSpeak"),
    ("EmulatedUSBDevices", "WiiSpeakMuted"),
    ("GBA", "SavesInRomPath"),
    ("GBA", "SavesPath"),
    ("General", "EnablePlayTimeTracking"),
    ("Interface", "DebugModeEnabled"),
    ("Interface", "OnScreenDisplayMessages"),
];

/// `GFX.ini` keys the libretro core sets at every launch.
const DOLPHIN_GFX_FORCED: &[(&str, &str)] = &[
    ("Enhancements", "ArbitraryMipmapDetection"),
    ("Enhancements", "DisableCopyFilter"),
    ("Enhancements", "ForceTextureFiltering"),
    ("Enhancements", "ForceTrueColor"),
    ("Enhancements", "HDROutput"),
    ("Enhancements", "MaxAnisotropy"),
    ("Enhancements", "OutputResampling"),
    ("GameSpecific", "PerfQueriesEnable"),
    ("Hacks", "BBoxEnable"),
    ("Hacks", "DeferEFBCopies"),
    ("Hacks", "DisableCopyToVRAM"),
    ("Hacks", "EFBAccessDeferInvalidation"),
    ("Hacks", "EFBAccessEnable"),
    ("Hacks", "EFBAccessTileSize"),
    ("Hacks", "EFBEmulateFormatChanges"),
    ("Hacks", "EFBScaledCopy"),
    ("Hacks", "EFBToTextureEnable"),
    ("Hacks", "EarlyXFBOutput"),
    ("Hacks", "FastTextureSampling"),
    ("Hacks", "ForceProgressive"),
    ("Hacks", "ImmediateXFBEnable"),
    ("Hacks", "NoMipmapping"),
    ("Hacks", "SkipDuplicateXFBs"),
    ("Hacks", "VISkip"),
    ("Hacks", "VertexRounding"),
    ("Hacks", "XFBToTextureEnable"),
    ("Hardware", "VSync"),
    ("Settings", "AspectRatio"),
    ("Settings", "BackendMultithreading"),
    ("Settings", "CacheHiresTextures"),
    ("Settings", "DisableFog"),
    ("Settings", "EnableGPUTextureDecoding"),
    ("Settings", "EnableMods"),
    ("Settings", "EnablePixelLighting"),
    ("Settings", "FastDepthCalc"),
    ("Settings", "HiresTextures"),
    ("Settings", "InternalResolution"),
    ("Settings", "MSAA"),
    ("Settings", "SSAA"),
    ("Settings", "SafeTextureCacheColorSamples"),
    ("Settings", "ShaderCache"),
    ("Settings", "ShaderCompilationMode"),
    ("Settings", "VertexLoaderType"),
    ("Settings", "WaitForShadersBeforeStarting"),
    ("Settings", "wideScreenHack"),
];

// ---------------------------------------------------------------------------
// INI files, edited in place
// ---------------------------------------------------------------------------

/// An INI file kept line by line, so saving changes only the values that
/// were edited: comments, blank lines, ordering and keys this module knows
/// nothing about all survive.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IniFile {
    lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Line {
    Section(String),
    Entry { key: String, value: String },
    /// Comments, blank lines, anything else: kept verbatim.
    Other(String),
}

/// One `key = value` with the section it is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IniEntry {
    pub section: String,
    pub key: String,
    pub value: String,
}

impl IniFile {
    pub fn parse(text: &str) -> IniFile {
        let lines = text
            .lines()
            .map(|raw| {
                let trimmed = raw.trim();
                if let Some(name) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                    Line::Section(name.trim().to_string())
                } else if trimmed.starts_with(';') || trimmed.starts_with('#') {
                    Line::Other(raw.to_string())
                } else if let Some((key, value)) = trimmed.split_once('=') {
                    Line::Entry { key: key.trim().to_string(), value: value.trim().to_string() }
                } else {
                    Line::Other(raw.to_string())
                }
            })
            .collect();
        IniFile { lines }
    }

    /// Reads a file; a missing file is an empty one.
    pub fn load(path: &Path) -> std::io::Result<IniFile> {
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(IniFile::parse(&text)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(IniFile::default()),
            Err(err) => Err(err),
        }
    }

    /// Every entry, in file order.
    pub fn entries(&self) -> Vec<IniEntry> {
        let mut section = String::new();
        let mut out = Vec::new();
        for line in &self.lines {
            match line {
                Line::Section(name) => section = name.clone(),
                Line::Entry { key, value } => out.push(IniEntry {
                    section: section.clone(),
                    key: key.clone(),
                    value: value.clone(),
                }),
                Line::Other(_) => {}
            }
        }
        out
    }

    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        let mut current = "";
        for line in &self.lines {
            match line {
                Line::Section(name) => current = name,
                Line::Entry { key: k, value } if current.eq_ignore_ascii_case(section) && k.eq_ignore_ascii_case(key) => {
                    return Some(value);
                }
                _ => {}
            }
        }
        None
    }

    /// Sets a value in place, or appends it to its section (creating the
    /// section at the end of the file if it is new).
    pub fn set(&mut self, section: &str, key: &str, value: &str) {
        let mut current: Option<&str> = None;
        let mut section_end: Option<usize> = None;
        for (index, line) in self.lines.iter_mut().enumerate() {
            match line {
                Line::Section(name) => {
                    current = Some(name.as_str());
                    if name.eq_ignore_ascii_case(section) {
                        section_end = Some(index + 1);
                    }
                }
                Line::Entry { key: k, value: v } => {
                    if current.is_some_and(|c| c.eq_ignore_ascii_case(section)) {
                        if k.eq_ignore_ascii_case(key) {
                            *v = value.to_string();
                            return;
                        }
                        section_end = Some(index + 1);
                    }
                }
                Line::Other(_) => {}
            }
        }
        let entry = Line::Entry { key: key.to_string(), value: value.to_string() };
        match section_end {
            Some(at) => self.lines.insert(at, entry),
            None => {
                self.lines.push(Line::Section(section.to_string()));
                self.lines.push(entry);
            }
        }
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for line in &self.lines {
            match line {
                Line::Section(name) => out.push_str(&format!("[{name}]")),
                Line::Entry { key, value } => out.push_str(&format!("{key} = {value}")),
                Line::Other(raw) => out.push_str(raw),
            }
            out.push('\n');
        }
        out
    }

    /// Writes the file via a temporary file and a rename, so a crash cannot
    /// leave half a file for the core to read.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let partial = path.with_extension("ini.tmp");
        std::fs::write(&partial, self.to_text())?;
        std::fs::rename(&partial, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
; written by Dolphin
[Core]
CPUThread = True
SlotA = 8

[Interface]
ConfirmStop = False
";

    #[test]
    fn values_are_read_by_section_and_key() {
        let ini = IniFile::parse(SAMPLE);
        assert_eq!(ini.get("Core", "CPUThread"), Some("True"));
        assert_eq!(ini.get("core", "slota"), Some("8"), "case-insensitive, as Dolphin reads it");
        assert_eq!(ini.get("Interface", "CPUThread"), None);
        assert_eq!(ini.entries().len(), 3);
        assert_eq!(ini.entries()[2].section, "Interface");
    }

    #[test]
    fn editing_keeps_comments_order_and_other_keys() {
        let mut ini = IniFile::parse(SAMPLE);
        ini.set("Core", "SlotA", "1");
        ini.set("Core", "NewKey", "x");
        ini.set("Brand New", "A", "b");
        let text = ini.to_text();
        assert!(text.starts_with("; written by Dolphin\n[Core]\nCPUThread = True\nSlotA = 1\nNewKey = x\n"), "{text}");
        assert!(text.contains("[Interface]\nConfirmStop = False\n"));
        assert!(text.ends_with("[Brand New]\nA = b\n"));
        assert_eq!(IniFile::parse(&text).get("Core", "NewKey"), Some("x"));
    }

    #[test]
    fn save_and_load_round_trip_and_missing_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("User/Config/GFX.ini");
        assert_eq!(IniFile::load(&path).unwrap(), IniFile::default());
        let mut ini = IniFile::default();
        ini.set("Settings", "InternalResolution", "3");
        ini.save(&path).unwrap();
        assert_eq!(IniFile::load(&path).unwrap().get("Settings", "InternalResolution"), Some("3"));
    }

    #[test]
    fn dolphin_files_resolve_save_dir_first_then_system() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = CoreDirs { system: dir.path().join("system"), save: dir.path().join("saves") };
        let gfx = native_config_files("dolphin").iter().find(|f| f.file_name == "GFX.ini").unwrap();

        let (path, exists) = gfx.resolve(&dirs);
        assert!(!exists);
        assert_eq!(path, dirs.save.join("User/Config/GFX.ini"));

        let in_system = dirs.system.join("dolphin-emu/User/Config/GFX.ini");
        std::fs::create_dir_all(in_system.parent().unwrap()).unwrap();
        std::fs::write(&in_system, "").unwrap();
        assert_eq!(gfx.resolve(&dirs), (in_system, true));
    }

    /// The forced lists come from Dolphin's source; spot-check settings that
    /// libretro options are known to drive.
    #[test]
    fn dolphin_forced_keys_match_its_libretro_options() {
        let files = native_config_files("dolphin");
        let main = files.iter().find(|f| f.file_name == "Dolphin.ini").unwrap();
        let gfx = files.iter().find(|f| f.file_name == "GFX.ini").unwrap();
        assert!(main.is_forced("Core", "CPUCore"));
        assert!(main.is_forced("core", "dsphle"));
        assert!(gfx.is_forced("Settings", "InternalResolution"));
        assert!(gfx.is_forced("Settings", "MSAA"));
        assert!(!main.is_forced("Interface", "ConfirmStop"));
        assert_eq!(main.forced.len(), 37);
        assert_eq!(gfx.forced.len(), 45);
        assert!(native_config_files("snes9x").is_empty());
    }
}
