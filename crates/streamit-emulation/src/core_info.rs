//! What each core is: libretro's own core info files, embedded and parsed.
//!
//! # Where the data comes from
//!
//! Every libretro core has a `<name>_libretro.info` file in the libretro
//! project's [`libretro-core-info`](https://github.com/libretro/libretro-core-info)
//! repository — the same files RetroArch's core downloader and "Core
//! Information" screen read. They carry the display name, the authors, the
//! licence, a description, the supported file extensions and, most usefully
//! for a frontend, the firmware (BIOS) list: which file names a core looks for
//! in the system directory, whether each is optional, and, in the `notes`
//! field, the MD5 of the known-good dump.
//!
//! The files for every core in [`crate::PUBLISHED_CORES`] are copied into
//! `data/core-info/` and compiled in, so the store can describe a core before
//! it is installed and without a network round trip. They are byte-identical
//! to `libretro-core-info` at commit `949b1ff9db5ff6790e78c874c6a16dbe5cf3bb21`
//! (also what the buildbot's `assets/frontend/info.zip` held, December 2026).
//!
//! # Licence
//!
//! `libretro-core-info` is MIT-licensed ("Copyright (c) 2019 The RetroArch
//! team"); its licence text ships beside the data as
//! `data/core-info/COPYING`, as MIT requires. The `license` field *inside*
//! each file is something else: it is the licence of the core it describes,
//! shown to the user so they know what they are installing.
//!
//! # The format
//!
//! One `key = "value"` per line, `#` comments, values usually quoted. Lists
//! (`authors`, `supported_extensions`, `license`, `notes`) are `|`-separated
//! inside one value. Firmware is `firmware_count` plus `firmwareN_desc`,
//! `firmwareN_path` and `firmwareN_opt` for each N. MD5s live in `notes` as
//! `(!) file.bin (md5): <hex>` items, keyed by file name rather than by N.

use std::collections::HashMap;
use std::sync::OnceLock;

/// The info files compiled into this crate: `(core short name, contents)`.
pub const BUNDLED_CORE_INFO: &[(&str, &str)] = &[
    ("blastem", include_str!("../data/core-info/blastem_libretro.info")),
    ("bsnes", include_str!("../data/core-info/bsnes_libretro.info")),
    (
        "bsnes_mercury_accuracy",
        include_str!("../data/core-info/bsnes_mercury_accuracy_libretro.info"),
    ),
    ("dolphin", include_str!("../data/core-info/dolphin_libretro.info")),
    ("duckstation", include_str!("../data/core-info/duckstation_libretro.info")),
    ("fceumm", include_str!("../data/core-info/fceumm_libretro.info")),
    ("flycast", include_str!("../data/core-info/flycast_libretro.info")),
    ("gambatte", include_str!("../data/core-info/gambatte_libretro.info")),
    ("genesis_plus_gx", include_str!("../data/core-info/genesis_plus_gx_libretro.info")),
    ("kronos", include_str!("../data/core-info/kronos_libretro.info")),
    ("mednafen_psx_hw", include_str!("../data/core-info/mednafen_psx_hw_libretro.info")),
    ("mednafen_psx", include_str!("../data/core-info/mednafen_psx_libretro.info")),
    ("mednafen_saturn", include_str!("../data/core-info/mednafen_saturn_libretro.info")),
    ("mesen", include_str!("../data/core-info/mesen_libretro.info")),
    ("mgba", include_str!("../data/core-info/mgba_libretro.info")),
    ("mupen64plus_next", include_str!("../data/core-info/mupen64plus_next_libretro.info")),
    ("nestopia", include_str!("../data/core-info/nestopia_libretro.info")),
    ("parallel_n64", include_str!("../data/core-info/parallel_n64_libretro.info")),
    ("pcsx2", include_str!("../data/core-info/pcsx2_libretro.info")),
    ("pcsx_rearmed", include_str!("../data/core-info/pcsx_rearmed_libretro.info")),
    ("picodrive", include_str!("../data/core-info/picodrive_libretro.info")),
    ("ppsspp", include_str!("../data/core-info/ppsspp_libretro.info")),
    ("quicknes", include_str!("../data/core-info/quicknes_libretro.info")),
    ("sameboy", include_str!("../data/core-info/sameboy_libretro.info")),
    ("smsplus", include_str!("../data/core-info/smsplus_libretro.info")),
    ("snes9x2010", include_str!("../data/core-info/snes9x2010_libretro.info")),
    ("snes9x", include_str!("../data/core-info/snes9x_libretro.info")),
    ("stella2014", include_str!("../data/core-info/stella2014_libretro.info")),
    ("stella", include_str!("../data/core-info/stella_libretro.info")),
    ("swanstation", include_str!("../data/core-info/swanstation_libretro.info")),
    ("vba_next", include_str!("../data/core-info/vba_next_libretro.info")),
    ("vbam", include_str!("../data/core-info/vbam_libretro.info")),
    ("yabause", include_str!("../data/core-info/yabause_libretro.info")),
];

/// One parsed core info file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreInfo {
    /// The buildbot short name, e.g. `snes9x`.
    pub short_name: String,
    /// libretro's long name, e.g. `Nintendo - SNES / SFC (Snes9x)`.
    pub display_name: String,
    /// The core's own name, e.g. `Snes9x` — what a store card leads with.
    pub core_name: String,
    pub authors: Vec<String>,
    pub manufacturer: String,
    /// The console, as libretro names it (`Super Nintendo Entertainment System`).
    pub system_name: String,
    /// The core's own licence(s) — not the licence of this data.
    pub licenses: Vec<String>,
    pub description: String,
    /// Lower-case, dot-less.
    pub supported_extensions: Vec<String>,
    pub firmware: Vec<Firmware>,
    /// The info file's `cheats` flag: whether the core implements libretro's
    /// cheat interface (`retro_cheat_set`). `false` also when upstream does
    /// not say.
    pub supports_cheats: bool,
    /// The `notes` items that are not hash lines: usage hints from upstream.
    pub notes: Vec<String>,
}

/// One firmware (BIOS) file a core looks for in the system directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Firmware {
    /// Relative to the system directory, `/`-separated (`dc/dc_boot.bin`).
    /// A few entries name a directory instead (`pcsx2/bios`).
    pub path: String,
    /// Upstream's description, e.g. `scph5501.bin (PS1 US BIOS)`.
    pub description: String,
    /// `firmwareN_opt`. Upstream marks many BIOS files optional even where
    /// most games need one, because the core can run *something* without
    /// it; the flag is reported as written rather than second-guessed.
    pub optional: bool,
    /// Known-good MD5s, lower-case hex, from the `notes` field. Empty when
    /// upstream records none — then any file under the name counts.
    pub md5: Vec<String>,
}

impl Firmware {
    /// The part of the description worth showing beside the file name:
    /// `PS1 US BIOS` out of `scph5501.bin (PS1 US BIOS)`.
    pub fn label(&self) -> &str {
        let desc = self.description.trim();
        match (desc.find(" ("), desc.ends_with(')')) {
            (Some(open), true) => &desc[open + 2..desc.len() - 1],
            _ => desc,
        }
    }

    /// The file name without any directory, which is how `notes` names it.
    pub fn file_name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

impl CoreInfo {
    pub fn requires_firmware(&self) -> bool {
        self.firmware.iter().any(|f| !f.optional)
    }
}

/// Why an info file did not parse.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CoreInfoError {
    #[error("line {line} of the info file for {core} is not `key = value`")]
    Malformed { core: String, line: usize },
    #[error("the info file for {core} names no core (`corename` is missing)")]
    NoName { core: String },
}

/// The bundled info for one core, parsed once per process.
pub fn core_info(short_name: &str) -> Option<&'static CoreInfo> {
    bundled().iter().find(|info| info.short_name == short_name)
}

/// Every bundled core's info, in short-name order.
///
/// # Panics
///
/// If a bundled file fails to parse. They are compiled in and every one is
/// parsed by this crate's tests, so a tested build cannot hit this.
pub fn all_core_info() -> &'static [CoreInfo] {
    bundled()
}

fn bundled() -> &'static [CoreInfo] {
    static PARSED: OnceLock<Vec<CoreInfo>> = OnceLock::new();
    PARSED.get_or_init(|| {
        BUNDLED_CORE_INFO
            .iter()
            .map(|(name, text)| {
                parse_core_info(name, text)
                    .unwrap_or_else(|err| panic!("bundled core info failed to parse: {err}"))
            })
            .collect()
    })
}

/// Parses one `.info` file.
pub fn parse_core_info(short_name: &str, text: &str) -> Result<CoreInfo, CoreInfoError> {
    let mut fields: HashMap<String, String> = HashMap::new();
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(CoreInfoError::Malformed { core: short_name.to_string(), line: index + 1 });
        };
        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .unwrap_or(value);
        fields.insert(key.trim().to_string(), value.to_string());
    }

    let get = |key: &str| fields.get(key).cloned().unwrap_or_default();
    let list = |key: &str| -> Vec<String> {
        get(key)
            .split('|')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    };

    let core_name = get("corename");
    if core_name.is_empty() {
        return Err(CoreInfoError::NoName { core: short_name.to_string() });
    }

    let (md5s, notes) = split_notes(&get("notes"));

    // `firmware_count` is authoritative for how many entries to read; an
    // index with no path is skipped rather than producing an empty row.
    let count: usize = get("firmware_count").trim().parse().unwrap_or(0);
    let firmware = (0..count)
        .filter_map(|n| {
            let path = get(&format!("firmware{n}_path"));
            if path.is_empty() {
                return None;
            }
            // RetroArch treats a missing `_opt` as required.
            let optional = get(&format!("firmware{n}_opt")).trim().eq_ignore_ascii_case("true");
            let file = path.rsplit('/').next().unwrap_or(&path).to_string();
            let md5 = md5s
                .iter()
                .filter(|(name, _)| *name == path || *name == file)
                .map(|(_, hash)| hash.clone())
                .collect();
            Some(Firmware {
                description: get(&format!("firmware{n}_desc")),
                path,
                optional,
                md5,
            })
        })
        .collect();

    Ok(CoreInfo {
        short_name: short_name.to_string(),
        display_name: get("display_name"),
        core_name,
        authors: list("authors"),
        manufacturer: get("manufacturer"),
        system_name: get("systemname"),
        licenses: list("license"),
        description: get("description"),
        supported_extensions: list("supported_extensions")
            .into_iter()
            .map(|e| e.trim_start_matches('.').to_ascii_lowercase())
            .collect(),
        firmware,
        supports_cheats: get("cheats").trim().eq_ignore_ascii_case("true"),
        notes,
    })
}

/// Splits a `notes` value into `(file, md5)` pairs and the remaining
/// human-readable items. Hash lines for other algorithms (`(sha1)`) are
/// dropped from the readable notes too: they are data, not advice.
fn split_notes(notes: &str) -> (Vec<(String, String)>, Vec<String>) {
    let mut hashes = Vec::new();
    let mut readable = Vec::new();
    for item in notes.split('|').map(str::trim).filter(|s| !s.is_empty()) {
        let body = item.strip_prefix("(!)").map(str::trim);
        if let Some((name, hash)) = body.and_then(|b| b.split_once(" (md5):")) {
            hashes.push((name.trim().to_string(), hash.trim().to_ascii_lowercase()));
            continue;
        }
        if body.is_some_and(|b| b.contains(" (sha1):") || b.contains(" (crc):")) {
            continue;
        }
        readable.push(item.to_string());
    }
    (hashes, readable)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PUBLISHED_CORES;

    /// The store describes every core it offers from this data, so a core in
    /// the catalogue with no info file would be a card with no description,
    /// no licence and no BIOS list.
    #[test]
    fn every_published_core_has_info() {
        for (name, ..) in PUBLISHED_CORES {
            let info = core_info(name).unwrap_or_else(|| panic!("{name} has no core info"));
            assert!(!info.core_name.is_empty(), "{name}");
            assert!(!info.description.is_empty(), "{name} has no description");
            assert!(!info.licenses.is_empty(), "{name} has no licence");
            assert!(!info.authors.is_empty(), "{name} has no authors");
        }
        assert_eq!(all_core_info().len(), BUNDLED_CORE_INFO.len());
    }

    #[test]
    fn snes9x_firmware_and_md5s_are_parsed() {
        let info = core_info("snes9x").unwrap();
        assert_eq!(info.core_name, "Snes9x");
        assert_eq!(info.licenses, ["Non-commercial"]);
        assert!(info.supported_extensions.contains(&"sfc".to_string()));
        assert_eq!(info.firmware.len(), 2);
        let bsx = &info.firmware[0];
        assert_eq!(bsx.path, "BS-X.bin");
        assert!(bsx.optional);
        assert_eq!(bsx.md5, ["fed4d8242cfbed61343d53d48432aced"]);
        assert!(!info.requires_firmware());
        assert!(info.supports_cheats);
        // The hash items are taken out of the readable notes; the hint stays.
        assert_eq!(info.notes.len(), 1);
        assert!(info.notes[0].contains("BS-X games"));
    }

    /// Flycast's notes name `dc_boot.bin` while the path is `dc/dc_boot.bin`;
    /// the hash has to attach by file name.
    #[test]
    fn md5s_attach_to_firmware_in_subdirectories() {
        let info = core_info("flycast").unwrap();
        let boot = info.firmware.iter().find(|f| f.path == "dc/dc_boot.bin").unwrap();
        assert_eq!(boot.md5, ["e10c53c2f8b90bab96ead2d368858623"]);
        assert_eq!(boot.file_name(), "dc_boot.bin");
        assert_eq!(boot.label(), "Dreamcast BIOS");
    }

    #[test]
    fn a_missing_opt_means_required_and_sha1_lines_are_not_notes() {
        let text = r#"
            # comment
            corename = "Test"
            authors = "A|B"
            license = "GPLv2|MAME"
            supported_extensions = "BIN|.cue"
            firmware_count = 2
            firmware0_desc = "bios.bin (Main BIOS)"
            firmware0_path = "bios.bin"
            firmware1_path = "extra.bin"
            firmware1_opt = "true"
            notes = "(!) bios.bin (md5): ABCDEF|(!) bios.bin (md5): 012345|(!) rom.db (sha1): 99|Use a good dump."
        "#;
        let info = parse_core_info("test", text).unwrap();
        assert_eq!(info.authors, ["A", "B"]);
        assert_eq!(info.licenses, ["GPLv2", "MAME"]);
        assert_eq!(info.supported_extensions, ["bin", "cue"]);
        assert!(!info.firmware[0].optional);
        assert_eq!(info.firmware[0].md5, ["abcdef", "012345"]);
        assert!(info.firmware[1].optional);
        assert!(info.firmware[1].md5.is_empty());
        assert!(info.requires_firmware());
        assert_eq!(info.notes, ["Use a good dump."]);
    }

    #[test]
    fn malformed_and_nameless_files_are_errors() {
        assert_eq!(
            parse_core_info("x", "corename = \"X\"\nnot a field\n"),
            Err(CoreInfoError::Malformed { core: "x".into(), line: 2 })
        );
        assert_eq!(
            parse_core_info("x", "authors = \"A\"\n"),
            Err(CoreInfoError::NoName { core: "x".into() })
        );
    }
}
