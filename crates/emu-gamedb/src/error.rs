//! What can go wrong loading a fixes file.
//!
//! Resolution itself cannot fail — an unknown game is core defaults — so every
//! error here is about a *file*, and names the file and the entry so the line
//! to fix can be found.

use crate::System;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The YAML did not parse, or did not fit the schema.
    #[error("{file}: {source}")]
    Parse {
        file: String,
        #[source]
        source: serde_yaml_ng::Error,
    },

    /// A schema version this build does not understand. Refused rather than
    /// guessed at: a renamed field read as absent silently drops fixes.
    #[error(
        "{file}: schema version {version} is not supported (this build reads version {supported})"
    )]
    UnsupportedVersion {
        file: String,
        version: u32,
        supported: u32,
    },

    #[error("{file}: entry {index} ({title}) sets neither game_id nor game_id_prefix, so nothing could ever match it")]
    Unkeyed {
        file: String,
        index: usize,
        title: String,
    },

    #[error("{file}: entry {index} ({title}) sets both game_id and game_id_prefix; an entry is keyed one way or the other")]
    DoublyKeyed {
        file: String,
        index: usize,
        title: String,
    },

    /// An empty or whitespace-only key would match nothing (exact) or
    /// everything (prefix); both are mistakes.
    #[error("{file}: entry {index} ({title}) has an empty game id")]
    EmptyKey {
        file: String,
        index: usize,
        title: String,
    },

    /// Two entries in one file claim the same key, so which one applies would
    /// depend on file order — an accident rather than a decision.
    #[error("{file}: entry {index} repeats the {kind} `{key}` for {system}, already used by entry {first}")]
    DuplicateKey {
        file: String,
        index: usize,
        first: usize,
        system: System,
        kind: &'static str,
        key: String,
    },
}
