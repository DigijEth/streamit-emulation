//! Checking what comes in: content hashes, file names, and the bytes
//! themselves.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::{Error, Result};

/// Normalises a catalogued SHA-256 to lowercase hex, or refuses it.
///
/// The hash becomes a directory name, so this is also what keeps a malformed
/// catalogue row from naming a path outside the cache.
pub fn validate_content_hash(hash: &str) -> Result<String> {
    let trimmed = hash.trim();
    if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(trimmed.to_ascii_lowercase())
    } else {
        Err(Error::BadContentHash(hash.to_string()))
    }
}

/// Windows' reserved device names, refused whatever extension follows them.
/// Checked on every platform: a cache directory may be synced or copied to a
/// Windows machine, and the client is not Windows-only either way.
const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Whether a name can be exactly one path component under the cache root and
/// be read back under the same name. Returns the trimmed name.
///
/// The StreamIt client applies the identical rule before it ever builds a
/// request (so it can fall back to another name instead of failing); the two
/// must agree. Refused:
///
/// * empty, or longer than 200 bytes;
/// * a leading dot (hidden on Unix, and `.`/`..`), a trailing dot or space
///   (silently stripped by Windows, so the file would exist under a name the
///   index does not know);
/// * separators, `: * ? " < > |`, or control characters;
/// * no letter or digit at all;
/// * a Windows device name, with or without an extension.
pub fn validate_file_name(name: &str) -> Result<String> {
    let bad = || Error::BadFileName(name.to_string());
    let candidate = name.trim();
    if candidate.is_empty() || candidate.len() > 200 {
        return Err(bad());
    }
    if candidate.starts_with('.') || candidate.ends_with('.') || candidate.ends_with(' ') {
        return Err(bad());
    }
    let rejected = |c: char| {
        c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
    };
    if candidate.chars().any(rejected) {
        return Err(bad());
    }
    if !candidate.chars().any(char::is_alphanumeric) {
        return Err(bad());
    }
    let stem = candidate
        .split('.')
        .next()
        .unwrap_or(candidate)
        .to_ascii_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        return Err(bad());
    }
    Ok(candidate.to_string())
}

/// Lowercase hex of a digest.
pub(crate) fn to_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 0x0f) as usize] as char);
    }
    out
}

pub(crate) fn sha256_bytes(bytes: &[u8]) -> String {
    to_hex(&Sha256::digest(bytes))
}

/// SHA-256 of a file, streamed: disc images do not fit in memory.
pub(crate) fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(to_hex(&hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_are_normalised_or_refused() {
        let upper = "A".repeat(64);
        assert_eq!(validate_content_hash(&upper).unwrap(), "a".repeat(64));
        assert!(matches!(
            validate_content_hash("../../etc"),
            Err(Error::BadContentHash(_))
        ));
        assert!(validate_content_hash(&"g".repeat(64)).is_err());
        assert!(validate_content_hash(&"a".repeat(63)).is_err());
    }

    #[test]
    fn file_names_that_escape_or_vanish_are_refused() {
        for bad in [
            "",
            "..",
            ".hidden",
            "a/b.iso",
            "a\\b.iso",
            "C:game.iso",
            "game.",
            "game. ",
            "CON",
            "nul.txt",
            "Com1.bin",
            "___",
            "a\u{0}b",
        ] {
            assert!(
                matches!(validate_file_name(bad), Err(Error::BadFileName(_))),
                "{bad:?} should be refused"
            );
        }
        assert!(validate_file_name(&"a".repeat(201)).is_err());
        assert_eq!(
            validate_file_name(" Final Fantasy VII (Disc 1).cue ").unwrap(),
            "Final Fantasy VII (Disc 1).cue"
        );
        assert!(validate_file_name("CONSOLE.iso").is_ok());
    }

    #[test]
    fn sha256_matches_a_known_vector() {
        assert_eq!(
            sha256_bytes(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
