//! Turning a key into one merged set of settings.

use std::fmt;
use std::sync::Arc;

use crate::schema::{BiosRequirement, Hack, Settings, SourceInfo};
use crate::{FixesDatabase, System};

/// What a game is looked up by: its system and the publisher's id for it.
///
/// The id comes from the StreamIt server, which identified the file; nothing
/// here derives one. It is normalised on construction — trimmed, uppercased,
/// and for PlayStation serials the disc's own `SLUS_200.62` spelling folded
/// to the `SLUS-20062` form the databases use — so the three spellings a
/// server might hand over all find the same entry.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct GameKey {
    system: System,
    id: String,
}

impl GameKey {
    pub fn new(system: System, id: impl AsRef<str>) -> GameKey {
        let id = normalise_id(&system, id.as_ref());
        GameKey { system, id }
    }

    pub fn system(&self) -> &System {
        &self.system
    }

    /// The normalised id.
    pub fn id(&self) -> &str {
        &self.id
    }
}

impl fmt::Display for GameKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.system, self.id)
    }
}

/// The single normalisation rule, shared by keys and by the database's own
/// entries so the two can never disagree.
///
/// Applied identically to a `game_id_prefix`: folding `_` and `.` is just as
/// right part-way through a serial.
pub(crate) fn normalise_id(system: &System, raw: &str) -> String {
    let upper = raw.trim().to_ascii_uppercase();
    if system.uses_sony_serials() {
        // `SLUS_200.62` (as printed in SYSTEM.CNF) -> `SLUS-20062`.
        upper
            .chars()
            .filter(|&c| c != '.')
            .map(|c| if c == '_' { '-' } else { c })
            .collect()
    } else {
        upper
    }
}

/// How an entry matched.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum MatchKind {
    /// Its `game_id` is the key's id.
    Exact,
    /// Its `game_id_prefix` (carried here) starts the key's id.
    Prefix(String),
}

impl MatchKind {
    /// Application order within one source: shorter prefixes first, exact last.
    pub(crate) fn rank(&self) -> usize {
        match self {
            MatchKind::Prefix(prefix) => prefix.chars().count(),
            MatchKind::Exact => usize::MAX,
        }
    }
}

/// One entry that contributed to a result.
#[derive(Debug, Clone, PartialEq)]
pub struct MatchedEntry {
    pub source: SourceInfo,
    pub kind: MatchKind,
    pub title: Option<String>,
}

/// The merged answer for one game.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Resolved {
    /// The key resolved, if there was one.
    pub key: Option<GameKey>,
    /// The title of the most specific entry that matched.
    pub title: Option<String>,
    /// Every matched entry's settings, merged. Empty when nothing matched,
    /// which means "core defaults" and is not an error.
    pub settings: Settings,
    /// The entries that contributed, in application order.
    pub matched: Vec<MatchedEntry>,
    /// One explanation line per effective setting, in application order,
    /// each naming the source it came from.
    explanations: Vec<(String, String)>,
}

impl Resolved {
    /// Whether any entry matched.
    pub fn is_default(&self) -> bool {
        self.matched.is_empty()
    }

    /// One human-readable line per setting that took effect, already merged
    /// (an overridden value does not appear) and in application order.
    pub fn explain(&self) -> Vec<String> {
        self.explanations
            .iter()
            .map(|(_, line)| line.clone())
            .collect()
    }

    /// Attribution for every source that contributed, once each.
    ///
    /// The upstream databases are GPL; their data may be used here because it
    /// travels with this attribution, so a frontend should show it wherever
    /// it shows the settings.
    pub fn credits(&self) -> Vec<String> {
        let mut seen: Vec<&str> = Vec::new();
        let mut credits = Vec::new();
        for matched in &self.matched {
            let source = &matched.source;
            if seen.contains(&source.id.as_str()) {
                continue;
            }
            seen.push(&source.id);
            credits.push(format!(
                "{} ({}), {}",
                source.name, source.url, source.license
            ));
        }
        credits
    }

    fn explain_as(&mut self, subject: String, line: String) {
        match self.explanations.iter_mut().find(|(s, _)| *s == subject) {
            Some(existing) => existing.1 = line,
            None => self.explanations.push((subject, line)),
        }
    }

    /// Applies one entry's settings over what is already merged.
    ///
    /// Scalars are replaced when the later entry sets them; hacks merge by
    /// id (a later value replaces an earlier one in place, so the order of
    /// first mention is kept); BIOS requirements merge by filename; known
    /// issues accumulate without repeats, because every source's warning is
    /// worth showing.
    fn apply(&mut self, settings: &Settings, source: &SourceInfo) {
        let from = &source.name;
        let merged = &mut self.settings;
        let mut lines: Vec<(String, String)> = Vec::new();

        if let Some(core) = &settings.preferred_core {
            merged.preferred_core = Some(core.clone());
            lines.push(("core".into(), format!("Preferred core: {core} ({from})")));
        }
        if let Some(rating) = settings.compatibility {
            merged.compatibility = Some(rating);
            lines.push((
                "compatibility".into(),
                format!("Compatibility: {} ({from})", rating.label()),
            ));
        }
        for requirement in &settings.bios {
            upsert_bios(&mut merged.bios, requirement);
            lines.push((
                format!("bios:{}", requirement.filename),
                format!("Needs firmware {} ({from})", requirement.filename),
            ));
        }
        for issue in &settings.known_issues {
            if !merged.known_issues.contains(issue) {
                merged.known_issues.push(issue.clone());
            }
        }

        let video = &settings.video;
        if let Some(allowed) = video.widescreen_patch {
            merged.video.widescreen_patch = Some(allowed);
            let text = if allowed { "allowed" } else { "disabled" };
            lines.push((
                "video.widescreen_patch".into(),
                format!("Widescreen patch {text} ({from})"),
            ));
        }
        if let Some(ratio) = video.aspect_ratio {
            merged.video.aspect_ratio = Some(ratio);
            lines.push((
                "video.aspect_ratio".into(),
                format!("Aspect ratio {ratio} ({from})"),
            ));
        }
        if let Some(renderer) = video.renderer {
            merged.video.renderer = Some(renderer);
            lines.push((
                "video.renderer".into(),
                format!("Uses the {renderer} renderer ({from})"),
            ));
        }
        if let Some(scale) = video.internal_scale {
            merged.video.internal_scale = Some(scale);
            lines.push((
                "video.internal_scale".into(),
                format!("Internal resolution {scale}x ({from})"),
            ));
        }

        for hack in &settings.hacks {
            upsert_hack(&mut merged.hacks, hack);
            let line = match &hack.reason {
                Some(reason) => format!("{} = {} — {reason} ({from})", hack.id, hack.value),
                None => format!("{} = {} ({from})", hack.id, hack.value),
            };
            lines.push((format!("hack:{}", hack.id), line));
        }

        for (subject, line) in lines {
            self.explain_as(subject, line);
        }
    }
}

fn upsert_hack(hacks: &mut Vec<Hack>, hack: &Hack) {
    match hacks.iter_mut().find(|h| h.id == hack.id) {
        Some(existing) => *existing = hack.clone(),
        None => hacks.push(hack.clone()),
    }
}

fn upsert_bios(bios: &mut Vec<BiosRequirement>, requirement: &BiosRequirement) {
    match bios
        .iter_mut()
        .find(|b| b.filename.eq_ignore_ascii_case(&requirement.filename))
    {
        Some(existing) => *existing = requirement.clone(),
        None => bios.push(requirement.clone()),
    }
}

/// Resolves keys against one database.
///
/// Cheap to construct and to clone; the database is shared.
#[derive(Debug, Clone)]
pub struct Resolver {
    database: Arc<FixesDatabase>,
}

impl Default for Resolver {
    /// A resolver over the bundled database.
    fn default() -> Self {
        Resolver::with_database(FixesDatabase::bundled())
    }
}

impl Resolver {
    /// A resolver over the bundled database.
    pub fn new() -> Resolver {
        Resolver::default()
    }

    pub fn with_database(database: impl Into<Arc<FixesDatabase>>) -> Resolver {
        Resolver {
            database: database.into(),
        }
    }

    pub fn database(&self) -> &FixesDatabase {
        &self.database
    }

    /// Resolves one game.
    ///
    /// `None` — a game the server could not identify, or a system with no
    /// fixes at all — resolves to an empty [`Resolved`]: core defaults. That
    /// is the normal case for most games, not a failure.
    pub fn resolve(&self, key: Option<&GameKey>) -> Resolved {
        let mut resolved = Resolved {
            key: key.cloned(),
            ..Resolved::default()
        };
        let Some(key) = key else {
            return resolved;
        };

        for (source_index, entry_index, kind) in self.database.matches(&key.system, &key.id) {
            let source = self.database.source(source_index);
            let entry = &source.entries[entry_index];
            resolved.apply(&entry.settings, &source.info);
            if entry.title.is_some() {
                resolved.title = entry.title.clone();
            }
            resolved.matched.push(MatchedEntry {
                source: source.info.clone(),
                kind,
                title: entry.title.clone(),
            });
        }

        if resolved.matched.is_empty() {
            tracing::debug!(key = %key, "no fixes recorded; using core defaults");
        } else {
            tracing::debug!(
                key = %key,
                entries = resolved.matched.len(),
                hacks = resolved.settings.hacks.len(),
                "resolved per-game fixes"
            );
        }
        resolved
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Compatibility, HackValue, Renderer};

    fn bundled() -> Resolver {
        Resolver::new()
    }

    #[test]
    fn nothing_to_resolve_is_core_defaults() {
        let resolved = bundled().resolve(None);
        assert!(resolved.is_default());
        assert!(resolved.settings.is_empty());
        assert!(resolved.explain().is_empty());
        assert!(resolved.credits().is_empty());

        let snes = GameKey::new(System::Other("snes".into()), "SNS-CT-USA");
        assert!(bundled().resolve(Some(&snes)).is_default());
    }

    #[test]
    fn a_bundled_ps2_game_resolves_with_attribution() {
        // The first entry of the PCSX2 file.
        let key = GameKey::new(System::Ps2, "cpcs-01005");
        let resolved = bundled().resolve(Some(&key));
        assert!(!resolved.is_default());
        assert_eq!(resolved.matched[0].kind, MatchKind::Exact);
        assert_eq!(resolved.matched[0].source.id, "pcsx2");
        assert_eq!(resolved.credits().len(), 1);
        assert!(resolved.credits()[0].contains("GPL-3.0-or-later"));
    }

    #[test]
    fn sony_serial_spellings_are_folded() {
        assert_eq!(
            GameKey::new(System::Ps2, " slus_200.62 ").id(),
            "SLUS-20062"
        );
        // Not on Nintendo systems, whose ids contain no such punctuation.
        assert_eq!(GameKey::new(System::Wii, "rsbe01").id(), "RSBE01");
    }

    #[test]
    fn the_same_id_on_another_system_does_not_match() {
        let key = GameKey::new(System::Ps1, "CPCS-01005");
        assert!(bundled().resolve(Some(&key)).is_default());
    }

    #[test]
    fn a_bundled_prefix_applies_beneath_a_longer_prefix() {
        // Dolphin keys every GameCube disc starting `C` with a 4:3 default,
        // and `D43` more specifically.
        let key = GameKey::new(System::GameCube, "D43E01");
        let resolved = bundled().resolve(Some(&key));
        let kinds: Vec<_> = resolved.matched.iter().map(|m| m.kind.clone()).collect();
        assert_eq!(kinds, [MatchKind::Prefix("D43".into())]);
        assert_eq!(
            resolved
                .settings
                .hack("dolphin.video_hacks.EFBToTextureEnable"),
            Some(&HackValue::Bool(false))
        );

        let other = GameKey::new(System::GameCube, "CXXE01");
        let resolved = bundled().resolve(Some(&other));
        assert_eq!(resolved.matched[0].kind, MatchKind::Prefix("C".into()));
        assert_eq!(
            resolved.settings.video.aspect_ratio.unwrap().to_string(),
            "4:3"
        );
    }

    const BASE: &str = r#"
version: 1
source: { id: base, name: Base DB, url: https://base, license: GPL-3.0-or-later, upstream_file: base.yaml }
entries:
- system: wii
  game_id_prefix: R
  settings:
    video: { aspect_ratio: { num: 4, den: 3 }, widescreen_patch: true }
    hacks:
    - { id: x.family, value: 1 }
    - { id: x.shared, value: from-R }
- system: wii
  game_id_prefix: RSB
  title: Smash family
  settings:
    hacks:
    - { id: x.shared, value: from-RSB }
- system: wii
  game_id: RSBE01
  title: Super Smash Bros. Brawl
  settings:
    compatibility: playable
    known_issues: [Upstream issue]
    hacks:
    - { id: x.shared, value: exact }
    - { id: x.exact_only, value: true, reason: base reason }
"#;

    const OVERLAY: &str = r#"
version: 1
source: { id: streamit, name: StreamIt overlay, url: https://overlay, license: GPL-3.0-or-later, upstream_file: o.yaml }
entries:
- system: wii
  game_id_prefix: RS
  settings:
    preferred_core: dolphin
    bios: [{ filename: wii_nand.bin }]
    known_issues: [Overlay issue]
    video: { renderer: software, internal_scale: 1 }
    hacks:
    - { id: x.exact_only, value: false, reason: The core already does this. }
"#;

    fn layered() -> Resolver {
        Resolver::with_database(
            FixesDatabase::from_yaml_files([("base.yaml", BASE), ("overlay.yaml", OVERLAY)])
                .unwrap(),
        )
    }

    #[test]
    fn exact_beats_prefix_and_longer_prefix_beats_shorter() {
        let resolved = layered().resolve(Some(&GameKey::new(System::Wii, "rsbe01")));
        assert_eq!(
            resolved.settings.hack("x.shared"),
            Some(&HackValue::Text("exact".into()))
        );
        assert_eq!(resolved.settings.hack("x.family"), Some(&HackValue::Int(1)));
        assert_eq!(
            resolved.settings.compatibility,
            Some(Compatibility::Playable)
        );

        // A sibling disc gets the families but not the exact entry.
        let sibling = layered().resolve(Some(&GameKey::new(System::Wii, "RSBJ01")));
        assert_eq!(
            sibling.settings.hack("x.shared"),
            Some(&HackValue::Text("from-RSB".into()))
        );
        assert_eq!(sibling.settings.compatibility, None);
        assert_eq!(sibling.title.as_deref(), Some("Smash family"));
    }

    #[test]
    fn the_overlay_wins_even_with_a_less_specific_key() {
        let resolved = layered().resolve(Some(&GameKey::new(System::Wii, "RSBE01")));
        // The overlay's `RS` prefix overrides the base file's exact entry.
        assert_eq!(
            resolved.settings.hack("x.exact_only"),
            Some(&HackValue::Bool(false))
        );
        assert_eq!(resolved.settings.preferred_core.as_deref(), Some("dolphin"));
        assert_eq!(resolved.settings.bios[0].filename, "wii_nand.bin");
        assert_eq!(resolved.settings.video.renderer, Some(Renderer::Software));
        // Untouched fields survive from the base file.
        assert_eq!(resolved.settings.video.widescreen_patch, Some(true));
        assert_eq!(
            resolved.settings.known_issues,
            ["Upstream issue", "Overlay issue"]
        );

        let kinds: Vec<_> = resolved
            .matched
            .iter()
            .map(|m| (m.source.id.as_str(), m.kind.clone()))
            .collect();
        assert_eq!(
            kinds,
            [
                ("base", MatchKind::Prefix("R".into())),
                ("base", MatchKind::Prefix("RSB".into())),
                ("base", MatchKind::Exact),
                ("streamit", MatchKind::Prefix("RS".into())),
            ]
        );

        // The explanation shows only the effective value, with its source.
        let lines = resolved.explain();
        let exact_only: Vec<_> = lines
            .iter()
            .filter(|l| l.contains("x.exact_only"))
            .collect();
        assert_eq!(exact_only.len(), 1);
        assert!(exact_only[0].contains("false"));
        assert!(exact_only[0].contains("StreamIt overlay"));
        assert!(exact_only[0].contains("The core already does this."));

        assert_eq!(resolved.credits().len(), 2);
    }

    #[test]
    fn a_prefix_never_matches_a_shorter_id() {
        let resolved = layered().resolve(Some(&GameKey::new(System::Wii, "RS")));
        let kinds: Vec<_> = resolved.matched.iter().map(|m| m.kind.clone()).collect();
        assert_eq!(
            kinds,
            [
                MatchKind::Prefix("R".into()),
                MatchKind::Prefix("RS".into())
            ]
        );
    }
}
