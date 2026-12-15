//! Which of a core's BIOS files the user has supplied, and whether they are
//! the right dumps.
//!
//! The project never ships or downloads firmware (see the README), so the
//! most useful thing a frontend can do is say precisely what is missing:
//! which file name, in which directory, and whether a file that *is* there
//! matches the dump the core expects. A wrong BIOS is worse than a missing
//! one — the core finds a file, starts, and fails in some game-specific way
//! nobody connects to the BIOS — so files are hashed, not just looked for.
//!
//! The expected names and hashes come from libretro's core info files
//! ([`crate::core_info`]). Paths are relative to the system directory and
//! case-sensitive where the filesystem is, which is how the cores open them.

use std::io::Read;
use std::path::{Component, Path, PathBuf};

use md5::{Digest, Md5};

use crate::core_info::{CoreInfo, Firmware};

/// What was found for one firmware entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FirmwareState {
    /// The file is there and matches a known MD5 (or upstream records none).
    Present,
    /// Nothing under that name.
    Missing,
    /// A file is there but its MD5 matches none of the known dumps — a
    /// different revision, a bad dump, or a different file renamed.
    WrongVersion { found_md5: String },
    /// Something is there that could not be read.
    Unreadable { reason: String },
}

impl FirmwareState {
    /// Whether a file exists under the name, right or wrong.
    pub fn exists(&self) -> bool {
        !matches!(self, FirmwareState::Missing)
    }
}

/// One firmware entry and what was found for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirmwareCheck {
    pub firmware: Firmware,
    /// Where the core will look.
    pub location: PathBuf,
    pub state: FirmwareState,
}

/// Every firmware entry of one core, checked.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BiosReport {
    pub checks: Vec<FirmwareCheck>,
}

/// Counts for a one-line summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BiosSummary {
    pub required_total: usize,
    /// Required files present *and* verified.
    pub required_ok: usize,
    pub optional_total: usize,
    pub optional_ok: usize,
    /// Files that exist but are not a known dump, required or not.
    pub wrong_version: usize,
}

impl BiosSummary {
    pub fn total(&self) -> usize {
        self.required_total + self.optional_total
    }
    pub fn ok(&self) -> usize {
        self.required_ok + self.optional_ok
    }
    /// Whether the core needs no firmware at all.
    pub fn none_needed(&self) -> bool {
        self.total() == 0
    }
    /// Whether every required file is present and verified.
    pub fn required_satisfied(&self) -> bool {
        self.required_ok == self.required_total
    }
}

impl BiosReport {
    pub fn summary(&self) -> BiosSummary {
        let mut s = BiosSummary::default();
        for check in &self.checks {
            let ok = check.state == FirmwareState::Present;
            if check.firmware.optional {
                s.optional_total += 1;
                s.optional_ok += usize::from(ok);
            } else {
                s.required_total += 1;
                s.required_ok += usize::from(ok);
            }
            if matches!(check.state, FirmwareState::WrongVersion { .. }) {
                s.wrong_version += 1;
            }
        }
        s
    }
}

/// Checks every firmware entry of `info` against `system_dir`.
///
/// Blocking: it reads and hashes each file that exists. BIOS files are small
/// (kilobytes to a few megabytes), but a frontend checking many cores should
/// still do it off its UI thread.
pub fn check_bios(system_dir: &Path, info: &CoreInfo) -> BiosReport {
    let checks = info
        .firmware
        .iter()
        .map(|firmware| {
            let location = firmware_location(system_dir, &firmware.path);
            let state = match &location {
                Some(path) => check_one(path, firmware),
                // A path that would leave the system directory is not
                // something a core would open either; report it as absent.
                None => FirmwareState::Missing,
            };
            FirmwareCheck {
                firmware: firmware.clone(),
                location: location.unwrap_or_else(|| system_dir.join(&firmware.path)),
                state,
            }
        })
        .collect();
    BiosReport { checks }
}

/// Joins a `/`-separated relative path onto the system directory, refusing
/// anything absolute or containing `..`.
fn firmware_location(system_dir: &Path, relative: &str) -> Option<PathBuf> {
    let mut out = system_dir.to_path_buf();
    for part in relative.split('/').filter(|p| !p.is_empty()) {
        let mut components = Path::new(part).components();
        match (components.next(), components.next()) {
            (Some(Component::Normal(name)), None) => out.push(name),
            _ => return None,
        }
    }
    Some(out)
}

fn check_one(path: &Path, firmware: &Firmware) -> FirmwareState {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return FirmwareState::Missing,
        Err(err) => return FirmwareState::Unreadable { reason: err.to_string() },
    };
    // A few entries name a directory (`pcsx2/bios`): the core picks any BIOS
    // inside, so a non-empty directory is the most that can be checked.
    if meta.is_dir() {
        return match std::fs::read_dir(path) {
            Ok(mut entries) => {
                if entries.next().is_some() {
                    FirmwareState::Present
                } else {
                    FirmwareState::Missing
                }
            }
            Err(err) => FirmwareState::Unreadable { reason: err.to_string() },
        };
    }
    if firmware.md5.is_empty() {
        return FirmwareState::Present;
    }
    match md5_file(path) {
        Ok(found) if firmware.md5.iter().any(|known| known.eq_ignore_ascii_case(&found)) => {
            FirmwareState::Present
        }
        Ok(found) => FirmwareState::WrongVersion { found_md5: found },
        Err(err) => FirmwareState::Unreadable { reason: err.to_string() },
    }
}

/// The lower-case hex MD5 of a file, read in chunks.
pub fn md5_file(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Md5::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core_info::parse_core_info;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("streamit-bios-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn md5_matches_the_reference_value() {
        let dir = temp_dir("md5");
        let file = dir.join("abc");
        std::fs::write(&file, b"abc").unwrap();
        assert_eq!(md5_file(&file).unwrap(), "900150983cd24fb0d6963f7d28e17f72");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn present_missing_and_wrong_version_are_told_apart() {
        let dir = temp_dir("states");
        // md5("abc") is the right dump; "xyz" is the wrong one.
        let info = parse_core_info(
            "t",
            r#"corename = "T"
firmware_count = 4
firmware0_path = "good.bin"
firmware0_opt = "false"
firmware1_path = "sub/wrong.bin"
firmware1_opt = "false"
firmware2_path = "missing.bin"
firmware2_opt = "true"
firmware3_path = "folder"
firmware3_opt = "true"
notes = "(!) good.bin (md5): 900150983cd24fb0d6963f7d28e17f72|(!) wrong.bin (md5): 900150983cd24fb0d6963f7d28e17f72"
"#,
        )
        .unwrap();
        std::fs::write(dir.join("good.bin"), b"abc").unwrap();
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub").join("wrong.bin"), b"xyz").unwrap();
        std::fs::create_dir_all(dir.join("folder")).unwrap();
        std::fs::write(dir.join("folder").join("any.bin"), b"1").unwrap();

        let report = check_bios(&dir, &info);
        assert_eq!(report.checks[0].state, FirmwareState::Present);
        assert!(matches!(report.checks[1].state, FirmwareState::WrongVersion { .. }));
        assert!(report.checks[1].state.exists());
        assert_eq!(report.checks[2].state, FirmwareState::Missing);
        assert_eq!(report.checks[3].state, FirmwareState::Present);
        assert_eq!(report.checks[1].location, dir.join("sub").join("wrong.bin"));

        let summary = report.summary();
        assert_eq!(summary.required_total, 2);
        assert_eq!(summary.required_ok, 1);
        assert_eq!(summary.optional_total, 2);
        assert_eq!(summary.optional_ok, 1);
        assert_eq!(summary.wrong_version, 1);
        assert!(!summary.required_satisfied());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_core_with_no_firmware_needs_none() {
        let info = crate::core_info("quicknes").unwrap();
        let summary = check_bios(Path::new("does/not/exist"), info).summary();
        assert!(summary.none_needed());
        assert!(summary.required_satisfied());
    }

    #[test]
    fn paths_cannot_escape_the_system_directory() {
        let root = Path::new("sys");
        assert_eq!(firmware_location(root, "dc/dc_boot.bin"), Some(root.join("dc").join("dc_boot.bin")));
        assert_eq!(firmware_location(root, "../secret"), None);
        assert_eq!(firmware_location(root, "a/../../b"), None);
    }
}
