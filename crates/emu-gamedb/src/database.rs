//! Loading and indexing fixes files.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use crate::resolve::{normalise_id, MatchKind};
use crate::schema::{FixesEntry, FixesFile, SourceInfo};
use crate::{Error, Result, System};

/// The fixes files compiled into the crate, in load order: `(file name,
/// contents)`.
///
/// Order is precedence — later files win — so the hand-written overlay is
/// last. The data is GPL-licensed upstream material (see the crate docs).
pub const BUNDLED_FILES: [(&str, &str); 4] = [
    ("pcsx2-ps2.yaml", include_str!("../data/pcsx2-ps2.yaml")),
    (
        "duckstation-ps1.yaml",
        include_str!("../data/duckstation-ps1.yaml"),
    ),
    (
        "dolphin-gc-wii.yaml",
        include_str!("../data/dolphin-gc-wii.yaml"),
    ),
    (
        "streamit-overlay.yaml",
        include_str!("../data/streamit-overlay.yaml"),
    ),
];

/// One loaded file.
#[derive(Debug, Clone)]
pub(crate) struct LoadedSource {
    pub(crate) file: String,
    pub(crate) info: SourceInfo,
    pub(crate) entries: Vec<FixesEntry>,
}

/// Where one entry lives: `(source index, entry index)`.
type Slot = (usize, usize);

/// Every loaded fixes file, indexed for lookup by key.
///
/// Built once and shared: the bundled database is about nine thousand entries,
/// which is cheap to look up and not free to parse, so
/// [`FixesDatabase::bundled`] parses it on first use and hands out the same
/// instance afterwards.
#[derive(Debug, Clone, Default)]
pub struct FixesDatabase {
    sources: Vec<LoadedSource>,
    exact: HashMap<(System, String), Vec<Slot>>,
    prefixes: HashMap<System, HashMap<String, Vec<Slot>>>,
    longest_prefix: usize,
}

impl FixesDatabase {
    /// A database with no files: every key resolves to defaults.
    pub fn empty() -> FixesDatabase {
        FixesDatabase::default()
    }

    /// The bundled database, parsed once per process.
    ///
    /// # Panics
    ///
    /// If the bundled data does not load. It is compiled in and every file is
    /// loaded by this crate's tests, so this cannot happen in a tested build;
    /// [`FixesDatabase::try_bundled`] is the non-panicking form.
    pub fn bundled() -> Arc<FixesDatabase> {
        static BUNDLED: OnceLock<Arc<FixesDatabase>> = OnceLock::new();
        Arc::clone(BUNDLED.get_or_init(|| {
            Arc::new(
                FixesDatabase::try_bundled()
                    .unwrap_or_else(|err| panic!("bundled fixes data failed to load: {err}")),
            )
        }))
    }

    /// Parses the bundled files afresh.
    pub fn try_bundled() -> Result<FixesDatabase> {
        FixesDatabase::from_yaml_files(BUNDLED_FILES)
    }

    /// Loads several YAML files in precedence order (later wins).
    pub fn from_yaml_files<'a>(
        files: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<FixesDatabase> {
        let mut database = FixesDatabase::empty();
        for (name, text) in files {
            database.add_yaml(name, text)?;
        }
        Ok(database)
    }

    /// Parses one YAML file and adds it on top of everything loaded so far.
    pub fn add_yaml(&mut self, file: &str, text: &str) -> Result<()> {
        let parsed: FixesFile = serde_yaml_ng::from_str(text).map_err(|source| Error::Parse {
            file: file.to_string(),
            source,
        })?;
        self.add_file(file, parsed)
    }

    /// Adds an already-parsed file on top of everything loaded so far.
    ///
    /// The file is validated as a whole before any of it is indexed, so a
    /// failed add leaves the database as it was.
    pub fn add_file(&mut self, file: &str, parsed: FixesFile) -> Result<()> {
        if parsed.version != FixesFile::SUPPORTED_VERSION {
            return Err(Error::UnsupportedVersion {
                file: file.to_string(),
                version: parsed.version,
                supported: FixesFile::SUPPORTED_VERSION,
            });
        }

        let source_index = self.sources.len();
        let mut exact: Vec<((System, String), usize)> = Vec::new();
        let mut prefixes: Vec<(System, String, usize)> = Vec::new();
        let mut seen: HashMap<(System, &'static str, String), usize> = HashMap::new();

        for (index, entry) in parsed.entries.iter().enumerate() {
            let title = || {
                entry
                    .title
                    .clone()
                    .unwrap_or_else(|| "untitled".to_string())
            };
            let (kind, raw) = match (&entry.game_id, &entry.game_id_prefix) {
                (Some(id), None) => ("game_id", id),
                (None, Some(prefix)) => ("game_id_prefix", prefix),
                (None, None) => {
                    return Err(Error::Unkeyed {
                        file: file.to_string(),
                        index,
                        title: title(),
                    })
                }
                (Some(_), Some(_)) => {
                    return Err(Error::DoublyKeyed {
                        file: file.to_string(),
                        index,
                        title: title(),
                    })
                }
            };
            let key = normalise_id(&entry.system, raw);
            if key.is_empty() {
                return Err(Error::EmptyKey {
                    file: file.to_string(),
                    index,
                    title: title(),
                });
            }
            if let Some(&first) = seen.get(&(entry.system.clone(), kind, key.clone())) {
                return Err(Error::DuplicateKey {
                    file: file.to_string(),
                    index,
                    first,
                    system: entry.system.clone(),
                    kind,
                    key,
                });
            }
            seen.insert((entry.system.clone(), kind, key.clone()), index);
            if kind == "game_id" {
                exact.push(((entry.system.clone(), key), index));
            } else {
                prefixes.push((entry.system.clone(), key, index));
            }
        }

        for (key, index) in exact {
            self.exact
                .entry(key)
                .or_default()
                .push((source_index, index));
        }
        for (system, prefix, index) in prefixes {
            self.longest_prefix = self.longest_prefix.max(prefix.chars().count());
            self.prefixes
                .entry(system)
                .or_default()
                .entry(prefix)
                .or_default()
                .push((source_index, index));
        }

        tracing::debug!(
            file,
            source = %parsed.source.id,
            entries = parsed.entries.len(),
            "loaded fixes file"
        );
        self.sources.push(LoadedSource {
            file: file.to_string(),
            info: parsed.source,
            entries: parsed.entries,
        });
        Ok(())
    }

    /// The loaded sources, in precedence order (later wins).
    pub fn sources(&self) -> impl Iterator<Item = &SourceInfo> {
        self.sources.iter().map(|s| &s.info)
    }

    /// The file names loaded, in precedence order.
    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.sources.iter().map(|s| s.file.as_str())
    }

    /// Total entries across all sources.
    pub fn len(&self) -> usize {
        self.sources.iter().map(|s| s.entries.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// How many games the database has fixes for on one system: the number
    /// of distinct keys, where a key is an exact game id or an id prefix.
    ///
    /// A prefix (Dolphin's family keys) covers every region of one game and
    /// counts once; the same id in two sources (an upstream database and the
    /// overlay) also counts once. This is the figure a settings screen means
    /// by "per-game fixes for N games".
    pub fn game_count(&self, system: &System) -> usize {
        let exact = self.exact.keys().filter(|(s, _)| s == system).count();
        let prefixes = self.prefixes.get(system).map_or(0, HashMap::len);
        exact + prefixes
    }

    pub(crate) fn source(&self, index: usize) -> &LoadedSource {
        &self.sources[index]
    }

    /// Every entry matching an already-normalised id, in application order:
    /// by source, and within a source shortest prefix first and the exact
    /// entry last.
    pub(crate) fn matches(&self, system: &System, id: &str) -> Vec<(usize, usize, MatchKind)> {
        let mut found: Vec<(usize, usize, MatchKind)> = Vec::new();

        if let Some(by_prefix) = self.prefixes.get(system) {
            // Walk the id's own leading substrings rather than every prefix in
            // the database: at most `longest_prefix` hash lookups.
            let ends = id
                .char_indices()
                .skip(1)
                .map(|(i, _)| i)
                .chain(std::iter::once(id.len()))
                .take(self.longest_prefix);
            for end in ends {
                let prefix = &id[..end];
                if let Some(slots) = by_prefix.get(prefix) {
                    for &(source, entry) in slots {
                        found.push((source, entry, MatchKind::Prefix(prefix.to_string())));
                    }
                }
            }
        }
        if let Some(slots) = self.exact.get(&(system.clone(), id.to_string())) {
            for &(source, entry) in slots {
                found.push((source, entry, MatchKind::Exact));
            }
        }

        // Stable: preserves shortest-prefix-first, then exact, within a source.
        found.sort_by_key(|&(source, _, ref kind)| (source, kind.rank()));
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bundled_file_parses_and_validates() {
        let expected = [6141, 1392, 1459, 0];
        for ((name, text), count) in BUNDLED_FILES.iter().zip(expected) {
            let mut db = FixesDatabase::empty();
            db.add_yaml(name, text)
                .unwrap_or_else(|err| panic!("{name} failed to load: {err}"));
            assert_eq!(db.len(), count, "{name}");
        }
        let db = FixesDatabase::try_bundled().unwrap();
        assert_eq!(db.len(), 6141 + 1392 + 1459);
        let ids: Vec<_> = db.sources().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["pcsx2", "duckstation", "dolphin", "streamit"]);
        // Every source carries what attribution needs.
        for source in db.sources() {
            assert!(source.license.starts_with("GPL"), "{}", source.id);
            assert!(!source.url.is_empty());
        }
    }

    #[test]
    fn game_counts_are_per_system_and_count_each_key_once() {
        let db = FixesDatabase::bundled();
        let ps2 = db.game_count(&System::Ps2);
        let ps1 = db.game_count(&System::Ps1);
        assert!(ps2 > 5000, "PCSX2's index covers thousands of games, got {ps2}");
        assert!(ps1 > 1000, "{ps1}");
        assert!(db.game_count(&System::GameCube) + db.game_count(&System::Wii) > 0);
        assert_eq!(db.game_count(&System::Other("snes".into())), 0);
        // Never more keys than PS2 entries exist across every source.
        assert!(ps2 <= 6141, "{ps2}");
        assert!(FixesDatabase::empty().game_count(&System::Ps2) == 0);
    }

    #[test]
    fn bundled_is_shared() {
        let a = FixesDatabase::bundled();
        let b = FixesDatabase::bundled();
        assert!(Arc::ptr_eq(&a, &b));
    }

    const HEADER: &str =
        "version: 1\nsource:\n  id: t\n  name: T\n  url: u\n  license: MIT\n  upstream_file: f\n";

    #[test]
    fn an_entry_with_no_key_is_refused() {
        let text = format!("{HEADER}entries:\n- system: ps2\n  title: Nobody\n");
        let err = FixesDatabase::from_yaml_files([("t.yaml", text.as_str())]).unwrap_err();
        assert!(matches!(err, Error::Unkeyed { index: 0, .. }));
        assert!(err
            .to_string()
            .contains("sets neither game_id nor game_id_prefix, so nothing could ever match it"));
    }

    #[test]
    fn an_entry_with_both_keys_is_refused() {
        let text = format!(
            "{HEADER}entries:\n- system: ps2\n  game_id: SLUS-1\n- system: wii\n  game_id: RSB\n  game_id_prefix: RS\n"
        );
        let err = FixesDatabase::from_yaml_files([("t.yaml", text.as_str())]).unwrap_err();
        assert!(matches!(err, Error::DoublyKeyed { index: 1, .. }));
        assert!(err.to_string().contains(
            "sets both game_id and game_id_prefix; an entry is keyed one way or the other"
        ));
    }

    #[test]
    fn unknown_keys_and_versions_and_duplicates_are_refused() {
        let typo = format!(
            "{HEADER}entries:\n- system: ps2\n  game_id: A\n  settings:\n    known_issue: [x]\n"
        );
        assert!(matches!(
            FixesDatabase::from_yaml_files([("t.yaml", typo.as_str())]),
            Err(Error::Parse { .. })
        ));

        let v2 = HEADER.replace("version: 1", "version: 2") + "entries: []\n";
        assert!(matches!(
            FixesDatabase::from_yaml_files([("t.yaml", v2.as_str())]),
            Err(Error::UnsupportedVersion { version: 2, .. })
        ));

        let dup = format!(
            "{HEADER}entries:\n- system: ps2\n  game_id: SLUS-20062\n- system: ps2\n  game_id: slus_200.62\n"
        );
        assert!(matches!(
            FixesDatabase::from_yaml_files([("t.yaml", dup.as_str())]),
            Err(Error::DuplicateKey {
                index: 1,
                first: 0,
                ..
            })
        ));
    }
}
