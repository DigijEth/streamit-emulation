//! Finding the cores a user has installed.
//!
//! The libretro buildbot names every core `<short>_libretro.<ext>` on every
//! platform — `snes9x_libretro.dll`, `mgba_libretro.so` — and that short name
//! is the identifier the rest of the system (the per-game fixes database,
//! the buildbot catalogue) uses to talk about a core. So discovery is a
//! directory listing filtered on that convention, and nothing more: no
//! library is loaded, no code in a core is run.
//!
//! Files that merely have the right extension but not the `_libretro`
//! suffix are skipped on purpose. Core directories routinely hold helper
//! DLLs a core depends on, and offering `SDL2.dll` as an emulator would be
//! worse than useless.

use std::path::{Path, PathBuf};

use libretro_sys::{CORE_EXTENSION, CORE_SUFFIX};

/// A core found on disk, identified by its file name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InstalledCore {
    /// The buildbot short name — `snes9x` for `snes9x_libretro.dll`.
    pub short_name: String,
    /// Where the library is. Pass this to [`crate::Core::load`].
    pub path: PathBuf,
}

/// Why a core directory could not be listed at all.
///
/// Individual unreadable entries are not errors: they are logged and
/// skipped, because one bad entry should not hide every good core beside it.
#[derive(Debug, thiserror::Error)]
pub enum DiscoveryError {
    #[error("could not read core directory {}: {source}", dir.display())]
    ReadDir {
        dir: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// The short name a core file is installed under, or `None` if the file is
/// not a libretro core for this platform by the buildbot naming convention.
///
/// The extension comparison is case-insensitive because Windows file names
/// are, and a core copied in as `SNES9X_LIBRETRO.DLL` is still a core.
pub fn core_short_name(file_name: &str) -> Option<&str> {
    let (stem, ext) = file_name.rsplit_once('.')?;
    if !ext.eq_ignore_ascii_case(CORE_EXTENSION) {
        return None;
    }
    let cut = stem.len().checked_sub(CORE_SUFFIX.len())?;
    if !stem.is_char_boundary(cut) || !stem[cut..].eq_ignore_ascii_case(CORE_SUFFIX) {
        return None;
    }
    let short = &stem[..cut];
    (!short.is_empty()).then_some(short)
}

/// Lists the libretro cores installed in `dir`, sorted by short name.
///
/// A missing or unreadable directory is an `Err`; callers that treat "no
/// directory" the same as "no cores" (the usual case) can
/// `unwrap_or_default()` it. Subdirectories are not searched: the buildbot
/// layout is flat, and recursing would pick up cores a user moved aside on
/// purpose.
pub fn discover_cores(dir: &Path) -> Result<Vec<InstalledCore>, DiscoveryError> {
    let entries = std::fs::read_dir(dir).map_err(|source| DiscoveryError::ReadDir {
        dir: dir.to_path_buf(),
        source,
    })?;

    let mut cores = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(source) => {
                tracing::warn!(dir = %dir.display(), %source, "skipping unreadable entry in core directory");
                continue;
            }
        };
        // A directory named like a core is not a core.
        if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            continue;
        }
        let file_name = entry.file_name();
        let Some(file_name) = file_name.to_str() else {
            continue;
        };
        if let Some(short) = core_short_name(file_name) {
            cores.push(InstalledCore {
                short_name: short.to_string(),
                path: entry.path(),
            });
        }
    }
    cores.sort();
    // Case-variant duplicates (only possible on case-sensitive file systems)
    // would otherwise list one core twice.
    cores.dedup_by(|a, b| a.short_name == b.short_name);
    Ok(cores)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn core_file(short: &str) -> String {
        format!("{short}{CORE_SUFFIX}.{CORE_EXTENSION}")
    }

    #[test]
    fn short_names_follow_the_buildbot_convention() {
        assert_eq!(core_short_name(&core_file("snes9x")), Some("snes9x"));
        assert_eq!(
            core_short_name(&core_file("mupen64plus_next")),
            Some("mupen64plus_next")
        );
        assert_eq!(
            core_short_name(&format!("MGBA_LIBRETRO.{}", CORE_EXTENSION.to_uppercase())),
            Some("MGBA")
        );
        // Helper libraries and stray files are not cores.
        assert_eq!(core_short_name(&format!("SDL2.{CORE_EXTENSION}")), None);
        assert_eq!(core_short_name(&core_file("")), None);
        assert_eq!(core_short_name("snes9x_libretro.zip"), None);
        assert_eq!(core_short_name("snes9x_libretro"), None);
    }

    #[test]
    fn a_directory_listing_finds_only_cores() {
        let dir = std::env::temp_dir().join(format!("libretro-host-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(core_file("nested"))).unwrap();
        for name in [
            core_file("snes9x"),
            core_file("genesis_plus_gx"),
            format!("zlib1.{CORE_EXTENSION}"),
            "readme.txt".to_string(),
        ] {
            std::fs::write(dir.join(name), b"").unwrap();
        }
        let cores = discover_cores(&dir).unwrap();
        let names: Vec<&str> = cores.iter().map(|c| c.short_name.as_str()).collect();
        assert_eq!(names, ["genesis_plus_gx", "snes9x"]);
        assert!(cores[1].path.ends_with(core_file("snes9x")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_missing_directory_is_an_error_not_a_panic() {
        let missing = std::env::temp_dir().join("libretro-host-definitely-missing-dir");
        assert!(matches!(
            discover_cores(&missing),
            Err(DiscoveryError::ReadDir { .. })
        ));
        assert!(discover_cores(&missing).unwrap_or_default().is_empty());
    }
}
