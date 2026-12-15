//! The CRC-32 every Bluetooth report from or to a Sony pad carries.
//!
//! It is ordinary CRC-32 (the zlib/IEEE polynomial), but computed over the
//! report **prefixed with the Bluetooth HID transaction header byte** —
//! which never appears in the buffer the host writes. Leave the seed byte
//! out and the pad silently discards every report; that is the single most
//! common reason a hand-rolled DualSense driver "does nothing" over
//! Bluetooth.

/// `DATA | OUTPUT` — the seed for reports the host sends.
pub const SEED_OUTPUT: u8 = 0xa2;
/// `DATA | INPUT` — the seed for reports the pad sends.
pub const SEED_INPUT: u8 = 0xa1;
/// `SET_REPORT | FEATURE` — the seed for feature reports.
pub const SEED_FEATURE: u8 = 0xa3;

/// CRC-32 of `seed` followed by `data`.
pub fn crc32(seed: u8, data: &[u8]) -> u32 {
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(&[seed]);
    hasher.update(data);
    hasher.finalize()
}

/// Writes the CRC of everything before the last four bytes into those four
/// bytes, little-endian.
///
/// # Panics
///
/// If `report` is shorter than four bytes — a programming error, since
/// every caller passes a fixed-size report buffer.
pub fn seal(seed: u8, report: &mut [u8]) {
    let body = report.len() - 4;
    let crc = crc32(seed, &report[..body]);
    report[body..].copy_from_slice(&crc.to_le_bytes());
}

/// Whether the last four bytes of `report` are the CRC of the rest.
pub fn verify(seed: u8, report: &[u8]) -> bool {
    let Some(body) = report.len().checked_sub(4) else {
        return false;
    };
    let stored = u32::from_le_bytes(report[body..].try_into().expect("four bytes"));
    crc32(seed, &report[..body]) == stored
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_seed_is_part_of_the_checksum() {
        // Standard check value for CRC-32/ISO-HDLC.
        let mut h = crc32fast::Hasher::new();
        h.update(b"123456789");
        assert_eq!(h.finalize(), 0xcbf4_3926);
        // With the seed, it is CRC-32 of the concatenation.
        let mut joined = vec![SEED_OUTPUT];
        joined.extend_from_slice(b"123456789");
        assert_eq!(crc32(SEED_OUTPUT, b"123456789"), crc32fast::hash(&joined));
        assert_ne!(crc32(SEED_OUTPUT, b"x"), crc32(SEED_INPUT, b"x"));
    }

    #[test]
    fn a_sealed_report_verifies_and_a_flipped_bit_does_not() {
        let mut report = [0u8; 78];
        report[0] = 0x31;
        report[10] = 0x55;
        seal(SEED_OUTPUT, &mut report);
        assert!(verify(SEED_OUTPUT, &report));
        assert!(!verify(SEED_INPUT, &report));
        report[10] ^= 1;
        assert!(!verify(SEED_OUTPUT, &report));
        assert!(!verify(SEED_OUTPUT, &[1, 2]));
    }
}
