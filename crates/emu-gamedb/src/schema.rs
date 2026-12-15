//! The on-disk schema of a fixes file.
//!
//! One schema serves all four bundled files: the three converted upstream
//! databases and the hand-written overlay. Every struct denies unknown fields.
//! A misspelt key in a hand-edited overlay (`known_issue:`) would otherwise
//! parse as "no known issues" and the fix would silently never apply; failing
//! the load — which the bundled-data tests do at build time — is the only way
//! such a typo gets noticed.
//!
//! [`Settings`] doubles as the *merged* result of a resolution (see
//! [`crate::Resolved::settings`]): the merged answer has exactly the shape of
//! one entry's answer, so code consuming it does not care how many entries
//! contributed.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::System;

/// A whole fixes file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixesFile {
    /// Schema version. Only [`FixesFile::SUPPORTED_VERSION`] is read.
    pub version: u32,
    pub source: SourceInfo,
    #[serde(default)]
    pub entries: Vec<FixesEntry>,
}

impl FixesFile {
    pub const SUPPORTED_VERSION: u32 = 1;
}

/// Where a file's data came from. Carried into every result that used it,
/// because the upstream licences require attribution to travel with the data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceInfo {
    /// Short stable identifier (`pcsx2`, `duckstation`, `dolphin`, `streamit`).
    pub id: String,
    /// Human-readable name, used in explanations and credits.
    pub name: String,
    pub url: String,
    /// SPDX licence expression of the *data*.
    pub license: String,
    /// The upstream file this was converted from.
    pub upstream_file: String,
    /// The upstream commit converted, when there is an upstream.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_revision: Option<String>,
    /// The date of the conversion, as written (`2026-08-24`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported: Option<String>,
}

/// One game, or one family of games sharing an id prefix.
///
/// Exactly one of `game_id` and `game_id_prefix` must be set; that is checked
/// when the file is loaded (see [`crate::Error::Unkeyed`] and
/// [`crate::Error::DoublyKeyed`]) rather than encoded in the type, so the
/// error can name the offending entry instead of being a generic serde
/// "data did not match any variant".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixesEntry {
    pub system: System,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_id_prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default)]
    pub settings: Settings,
}

/// The settings one entry contributes — or, after resolution, the merged
/// settings of every entry that matched.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// The libretro core (by short name, e.g. `pcsx2`) this game runs best
    /// under. Advisory: a frontend uses it only if that core is installed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preferred_core: Option<String>,
    /// Firmware files the game needs in the system directory.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bios: Vec<BiosRequirement>,
    /// How well upstream says the game runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compatibility: Option<Compatibility>,
    /// Problems recorded against the game, shown to the player before launch.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub known_issues: Vec<String>,
    #[serde(skip_serializing_if = "VideoSettings::is_empty")]
    pub video: VideoSettings,
    /// Emulator-specific switches, keyed by a dotted id naming the emulator
    /// and its own setting (`pcsx2.gs_hw_fix.halfPixelOffset`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hacks: Vec<Hack>,
}

impl Settings {
    /// Whether these settings change nothing.
    pub fn is_empty(&self) -> bool {
        self == &Settings::default()
    }

    /// The value of one hack, by id.
    pub fn hack(&self, id: &str) -> Option<&HackValue> {
        self.hacks.iter().find(|h| h.id == id).map(|h| &h.value)
    }
}

/// A firmware file the game will not boot without.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BiosRequirement {
    /// The file name the core looks for in its system directory.
    pub filename: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Upstream's compatibility rating, worst to best.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Compatibility {
    /// Does not boot.
    Nothing,
    /// Reaches the intro and no further.
    Intro,
    /// Reaches the menus.
    Menu,
    /// Gets in-game with significant problems.
    InGame,
    /// Playable through, with minor problems.
    Playable,
    /// No known problems.
    Perfect,
}

impl Compatibility {
    /// A short phrase for display.
    pub fn label(self) -> &'static str {
        match self {
            Compatibility::Nothing => "Doesn't boot",
            Compatibility::Intro => "Reaches the intro only",
            Compatibility::Menu => "Reaches the menus only",
            Compatibility::InGame => "Gets in-game, with problems",
            Compatibility::Playable => "Playable",
            Compatibility::Perfect => "Perfect",
        }
    }
}

/// Picture settings, applied individually: an entry that sets only the aspect
/// ratio leaves an earlier entry's widescreen choice alone.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VideoSettings {
    /// Whether a widescreen patch may be applied. `false` means the game
    /// breaks with one (a 2D game, or one whose HUD is pre-rendered).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widescreen_patch: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aspect_ratio: Option<AspectRatio>,
    /// A renderer the game needs, when hardware rendering breaks it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub renderer: Option<Renderer>,
    /// An upscaling factor the game needs (usually `1`: native resolution,
    /// for games whose effects break when upscaled).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub internal_scale: Option<u32>,
}

impl VideoSettings {
    pub fn is_empty(&self) -> bool {
        self == &VideoSettings::default()
    }
}

/// A display aspect ratio, as a fraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AspectRatio {
    pub num: u32,
    pub den: u32,
}

impl fmt::Display for AspectRatio {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.num, self.den)
    }
}

/// Which kind of renderer a game needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Renderer {
    Software,
    Hardware,
}

impl fmt::Display for Renderer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Renderer::Software => "software",
            Renderer::Hardware => "hardware",
        })
    }
}

/// One emulator-specific setting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hack {
    pub id: String,
    pub value: HackValue,
    /// What was observed that made this necessary. Mandatory by convention
    /// in the overlay; often absent in converted upstream data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// A hack's value. Upstream settings are booleans, integers, the odd float,
/// and strings (named presets such as `GSC_MetalGearSolid3`, hex masks such
/// as `'0xFFFFFF82'`, which are kept verbatim rather than reinterpreted).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum HackValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
}

impl fmt::Display for HackValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HackValue::Bool(v) => write!(f, "{v}"),
            HackValue::Int(v) => write!(f, "{v}"),
            HackValue::Float(v) => write!(f, "{v}"),
            HackValue::Text(v) => f.write_str(v),
        }
    }
}
