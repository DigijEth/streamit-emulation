//! The system a game runs on, as the fixes files spell it.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A console family.
///
/// The same disc id can mean different games on different systems (a
/// GameCube and a Wii id share one namespace shape, and PS1 and PS2 serials
/// share another), so every lookup is scoped to one of these.
///
/// Only the four systems with an upstream fixes database have their own
/// variant. Everything else is [`System::Other`] carrying the server's own
/// token, which keeps the type total — a cartridge system is a perfectly
/// valid key that simply has no fixes — and still lets the overlay add an
/// entry for such a system by name if one is ever needed.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum System {
    Ps1,
    Ps2,
    GameCube,
    Wii,
    /// Any other system, by its lowercase wire token (`snes`, `n64`, ...).
    Other(String),
}

impl System {
    /// Parses a token as the fixes files and the server write it.
    ///
    /// Case-insensitive and tolerant of the common spellings, because the
    /// token is a boundary value; never fails, because an unknown system is
    /// [`System::Other`] rather than an error.
    pub fn from_token(token: &str) -> System {
        let normalised = token.trim().to_ascii_lowercase();
        match normalised.as_str() {
            "ps1" | "psx" | "playstation" => System::Ps1,
            "ps2" | "playstation2" => System::Ps2,
            "gamecube" | "gc" | "ngc" => System::GameCube,
            "wii" => System::Wii,
            _ => System::Other(normalised),
        }
    }

    /// The canonical token, as written in the YAML files.
    pub fn as_str(&self) -> &str {
        match self {
            System::Ps1 => "ps1",
            System::Ps2 => "ps2",
            System::GameCube => "gamecube",
            System::Wii => "wii",
            System::Other(token) => token,
        }
    }

    /// Whether ids on this system are Sony-style serials (`SLUS-20062`).
    ///
    /// Those arrive in several spellings — the disc's own `SLUS_200.62`, a
    /// lowercase copy — and are normalised to the one the databases use.
    pub(crate) fn uses_sony_serials(&self) -> bool {
        matches!(self, System::Ps1 | System::Ps2)
    }
}

impl fmt::Display for System {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for System {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for System {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let token = String::deserialize(deserializer)?;
        Ok(System::from_token(&token))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_round_trip() {
        for system in [System::Ps1, System::Ps2, System::GameCube, System::Wii] {
            assert_eq!(System::from_token(system.as_str()), system);
        }
        assert_eq!(
            System::from_token("SNES"),
            System::Other("snes".to_string())
        );
    }
}
