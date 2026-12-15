//! Per-core option values, stored the way RetroArch stores them.
//!
//! # Why RetroArch's format and layout
//!
//! RetroArch keeps a core's option values in
//! `<config>/<library name>/<library name>.opt`, one `key = "value"` line per
//! option — `config/Snes9x/Snes9x.opt`. Using the same format and layout
//! means a user who already tuned a core in RetroArch can copy that file in
//! and keep their settings, and a file written here means the same thing to
//! RetroArch. It is also the simplest format that could work: the values are
//! strings the core itself defined, so there is nothing to type or validate
//! beyond what the core will do with them.
//!
//! The library name is the one the core reports in `retro_get_system_info`
//! (`Snes9x`, `mGBA`, `Beetle PSX HW`), not the buildbot short name, because
//! that is what RetroArch keys the directory on.
//!
//! # Keys the client does not know are kept
//!
//! [`OptFile`] preserves every line it read, in order, including keys for
//! options the current core build no longer declares. Dropping them on save
//! would silently discard a user's setting the moment they opened a settings
//! window with an older or newer build of the core.

use std::path::{Path, PathBuf};

/// The directory RetroArch keeps one core's configuration in:
/// `<config_root>/<library_name>`.
///
/// Characters that cannot appear in a file name on some platform are
/// replaced with `_`, so a core with an unusual name still gets a directory.
pub fn core_config_dir(config_root: &Path, library_name: &str) -> PathBuf {
    config_root.join(file_safe(library_name))
}

/// `<config_root>/<library_name>/<library_name>.opt`.
pub fn core_options_path(config_root: &Path, library_name: &str) -> PathBuf {
    let name = file_safe(library_name);
    config_root.join(&name).join(format!("{name}.opt"))
}

fn file_safe(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let cleaned = cleaned.trim_matches(['.', ' ']).to_string();
    if cleaned.is_empty() {
        "core".to_string()
    } else {
        cleaned
    }
}

/// The contents of one `.opt` file, in file order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OptFile {
    entries: Vec<(String, String)>,
}

impl OptFile {
    pub fn new() -> Self {
        Self::default()
    }

    /// Parses `key = "value"` lines. Blank lines and `#` comments are
    /// skipped; a value without quotes is accepted as written; a line with no
    /// `=` is ignored, as RetroArch's config reader does. A key that appears
    /// twice keeps its last value.
    pub fn parse(text: &str) -> Self {
        let mut file = Self::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            let key = key.trim();
            if key.is_empty() {
                continue;
            }
            let value = value.trim();
            let value = value
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .unwrap_or(value);
            file.set(key, value);
        }
        file
    }

    /// Reads a file; a file that does not exist yet is an empty set.
    pub fn load(path: &Path) -> std::io::Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(Self::parse(&text)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::new()),
            Err(err) => Err(err),
        }
    }

    /// Writes the file, creating its directory. Written to a temporary file
    /// and renamed over the old one, so a crash mid-write leaves the previous
    /// settings intact rather than a half-written file.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let partial = path.with_extension("opt.tmp");
        std::fs::write(&partial, self.to_text())?;
        std::fs::rename(&partial, path)
    }

    /// The file's text: `key = "value"` per line, in order.
    ///
    /// libretro values never contain a double quote (RetroArch could not
    /// read one back either), so one that somehow does is dropped from the
    /// value rather than producing a line that misparses.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for (key, value) in &self.entries {
            out.push_str(key);
            out.push_str(" = \"");
            out.push_str(&value.replace('"', ""));
            out.push_str("\"\n");
        }
        out
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// Sets a value, keeping the key's position if it was already present.
    pub fn set(&mut self, key: &str, value: &str) {
        match self.entries.iter_mut().find(|(k, _)| k == key) {
            Some(entry) => entry.1 = value.to_string(),
            None => self.entries.push((key.to_string(), value.to_string())),
        }
    }

    pub fn remove(&mut self, key: &str) -> Option<String> {
        let index = self.entries.iter().position(|(k, _)| k == key)?;
        Some(self.entries.remove(index).1)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_matches_retroarch() {
        let root = Path::new("config");
        assert_eq!(
            core_options_path(root, "Snes9x"),
            Path::new("config").join("Snes9x").join("Snes9x.opt")
        );
        assert_eq!(
            core_options_path(root, "Beetle PSX HW"),
            Path::new("config").join("Beetle PSX HW").join("Beetle PSX HW.opt")
        );
        assert_eq!(core_config_dir(root, "a/b:c"), Path::new("config").join("a_b_c"));
        assert_eq!(core_config_dir(root, ".."), Path::new("config").join("core"));
    }

    #[test]
    fn parses_retroarch_lines_and_tolerates_odd_ones() {
        let file = OptFile::parse(
            "# written by RetroArch\n\
             snes9x_overclock_superfx = \"150%\"\n\
             \n\
             snes9x_region=\"auto\"\n\
             unquoted = value with spaces\n\
             garbage line\n\
             snes9x_region = \"ntsc\"\n",
        );
        assert_eq!(file.get("snes9x_overclock_superfx"), Some("150%"));
        assert_eq!(file.get("snes9x_region"), Some("ntsc"), "last value wins");
        assert_eq!(file.get("unquoted"), Some("value with spaces"));
        assert_eq!(file.len(), 3);
    }

    #[test]
    fn round_trips_in_order_and_keeps_unknown_keys() {
        let mut file = OptFile::parse("b_key = \"1\"\na_key = \"2\"\nold_key = \"kept\"\n");
        file.set("a_key", "3");
        file.set("new_key", "enabled");
        assert_eq!(
            file.to_text(),
            "b_key = \"1\"\na_key = \"3\"\nold_key = \"kept\"\nnew_key = \"enabled\"\n"
        );
        assert_eq!(OptFile::parse(&file.to_text()), file);
        assert_eq!(file.remove("old_key").as_deref(), Some("kept"));
        assert_eq!(file.get("old_key"), None);
    }

    #[test]
    fn save_and_load_through_the_filesystem() {
        let root = std::env::temp_dir().join(format!("streamit-opt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let path = core_options_path(&root, "mGBA");
        assert!(OptFile::load(&path).unwrap().is_empty(), "missing file is empty");

        let mut file = OptFile::new();
        file.set("mgba_skip_bios", "ON");
        file.save(&path).unwrap();
        assert_eq!(OptFile::load(&path).unwrap(), file);
        assert!(!path.with_extension("opt.tmp").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
