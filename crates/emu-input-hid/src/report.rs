//! What a Sony pad's input report says, in a form shared by both models.
//!
//! The DualSense and DualShock 4 lay their input reports out differently
//! but report the same things — the same button set (bar the DualSense's
//! mute key), a hat-encoded d-pad, two sticks, two analog triggers, a
//! two-finger touchpad, a six-axis IMU and a battery gauge — so both
//! decoders produce a [`PadInput`].

use emu_input::HatState;

/// Why a report could not be decoded.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReportError {
    #[error("empty report")]
    Empty,
    #[error("unknown report id {0:#04x}")]
    UnknownReport(u8),
    #[error("report {id:#04x} is {len} bytes, expected at least {need}")]
    TooShort { id: u8, len: usize, need: usize },
    #[error("report {id:#04x} failed its CRC check")]
    BadCrc { id: u8 },
}

/// The buttons both pads share, by Sony's names, plus the DualSense's mute
/// key. A plain bit set, because a report is decoded into one per frame
/// and a struct of seventeen bools is not worth the bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PadButtons(pub u32);

impl PadButtons {
    pub const SQUARE: u32 = 1 << 0;
    pub const CROSS: u32 = 1 << 1;
    pub const CIRCLE: u32 = 1 << 2;
    pub const TRIANGLE: u32 = 1 << 3;
    pub const L1: u32 = 1 << 4;
    pub const R1: u32 = 1 << 5;
    /// The digital click at the bottom of the trigger's travel.
    pub const L2: u32 = 1 << 6;
    pub const R2: u32 = 1 << 7;
    /// "Share" on a DualShock 4, "Create" on a DualSense.
    pub const SHARE: u32 = 1 << 8;
    pub const OPTIONS: u32 = 1 << 9;
    pub const L3: u32 = 1 << 10;
    pub const R3: u32 = 1 << 11;
    pub const PS: u32 = 1 << 12;
    pub const TOUCHPAD: u32 = 1 << 13;
    /// DualSense only.
    pub const MUTE: u32 = 1 << 14;

    pub fn contains(self, bits: u32) -> bool {
        self.0 & bits == bits
    }

    /// Decodes the three button bytes both pads use: face buttons in the
    /// high nibble of the first byte (its low nibble is the hat), then
    /// shoulders and menu keys, then the system keys.
    pub(crate) fn from_bytes(b0: u8, b1: u8, b2: u8) -> Self {
        let mut bits = u32::from(b0 >> 4); // square, cross, circle, triangle
        bits |= u32::from(b1) << 4; // L1 R1 L2 R2 share options L3 R3
        bits |= u32::from(b2 & 0x07) << 12; // PS, touchpad, mute
        PadButtons(bits)
    }
}

/// Decodes a hat nibble: 0 is up, clockwise in eighths, 8 (or anything
/// larger) is released.
pub fn hat_from_nibble(nibble: u8) -> HatState {
    let (up, right, down, left) = match nibble & 0x0f {
        0 => (true, false, false, false),
        1 => (true, true, false, false),
        2 => (false, true, false, false),
        3 => (false, true, true, false),
        4 => (false, false, true, false),
        5 => (false, false, true, true),
        6 => (false, false, false, true),
        7 => (true, false, false, true),
        _ => (false, false, false, false),
    };
    HatState { up, down, left, right }
}

/// One finger on the touchpad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TouchPoint {
    /// Tracking id, incremented by the pad for each new contact.
    pub id: u8,
    /// `0..=1919` across the pad on both models.
    pub x: u16,
    /// `0..=1079` on a DualSense, `0..=942` on a DualShock 4.
    pub y: u16,
}

/// Decodes the 4-byte contact record both pads use. Bit 7 of the first byte
/// set means "no finger".
pub(crate) fn touch_point(bytes: &[u8]) -> Option<TouchPoint> {
    let contact = bytes[0];
    if contact & 0x80 != 0 {
        return None;
    }
    Some(TouchPoint {
        id: contact & 0x7f,
        x: u16::from(bytes[1]) | (u16::from(bytes[2] & 0x0f) << 8),
        y: (u16::from(bytes[2]) >> 4) | (u16::from(bytes[3]) << 4),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChargeState {
    Discharging,
    Charging,
    Full,
    /// The pad reported a charging fault (temperature, voltage) or a
    /// status code this decoder does not know.
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    /// `0..=100`. The pads report in tenths, so this moves in steps of ten.
    pub percent: u8,
    pub state: ChargeState,
}

/// One decoded input report.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PadInput {
    /// `0..=255`, 128 centred, Y increasing downwards — the hardware's
    /// own units, untouched.
    pub left_stick: (u8, u8),
    pub right_stick: (u8, u8),
    /// Analog trigger travel, `0..=255`.
    pub l2: u8,
    pub r2: u8,
    pub buttons: PadButtons,
    pub dpad: HatState,
    /// Raw gyroscope and accelerometer counts, or `None` from a reduced
    /// Bluetooth report that carries no motion block. Uncalibrated: the
    /// per-unit calibration lives in a feature report.
    pub gyro: Option<[i16; 3]>,
    pub accel: Option<[i16; 3]>,
    pub touch: [Option<TouchPoint>; 2],
    pub battery: Option<Battery>,
}

impl PadInput {
    /// A stick or trigger byte as `-1.0..=1.0` (sticks) — Y stays positive
    /// down, which is already `emu_input`'s convention.
    pub fn stick_axis(raw: u8) -> f32 {
        ((f32::from(raw) - 127.5) / 127.5).clamp(-1.0, 1.0)
    }

    /// A trigger byte as `0.0..=1.0`.
    pub fn trigger_axis(raw: u8) -> f32 {
        f32::from(raw) / 255.0
    }
}

pub(crate) fn le_i16(bytes: &[u8], at: usize) -> i16 {
    i16::from_le_bytes([bytes[at], bytes[at + 1]])
}

pub(crate) fn imu(bytes: &[u8], at: usize) -> [i16; 3] {
    [le_i16(bytes, at), le_i16(bytes, at + 2), le_i16(bytes, at + 4)]
}

pub(crate) fn need(report: &[u8], len: usize) -> Result<(), ReportError> {
    if report.len() < len {
        Err(ReportError::TooShort {
            id: report[0],
            len: report.len(),
            need: len,
        })
    } else {
        Ok(())
    }
}

/// Decodes the reduced report both pads send over Bluetooth before the host
/// asks for full reports: id `0x01`, sticks, buttons and triggers only.
pub(crate) fn parse_reduced(report: &[u8]) -> Result<PadInput, ReportError> {
    need(report, 10)?;
    Ok(PadInput {
        left_stick: (report[1], report[2]),
        right_stick: (report[3], report[4]),
        buttons: PadButtons::from_bytes(report[5], report[6], report[7]),
        dpad: hat_from_nibble(report[5]),
        l2: report[8],
        r2: report[9],
        ..PadInput::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hat_nibble_goes_clockwise_from_up() {
        assert!(hat_from_nibble(0).up && !hat_from_nibble(0).right);
        let ne = hat_from_nibble(1);
        assert!(ne.up && ne.right);
        let sw = hat_from_nibble(5);
        assert!(sw.down && sw.left);
        assert!(hat_from_nibble(8).is_centered());
        assert!(hat_from_nibble(0x0f).is_centered());
    }

    #[test]
    fn button_bytes_decode_to_sony_names() {
        let b = PadButtons::from_bytes(0x20 | 0x08, 0x01 | 0x20, 0x01 | 0x04);
        assert!(b.contains(PadButtons::CROSS));
        assert!(!b.contains(PadButtons::SQUARE));
        assert!(b.contains(PadButtons::L1 | PadButtons::OPTIONS));
        assert!(b.contains(PadButtons::PS | PadButtons::MUTE));
        assert!(!b.contains(PadButtons::TOUCHPAD));
    }

    #[test]
    fn a_touch_record_decodes_its_twelve_bit_coordinates() {
        // id 5, x = 0x3a7 = 935, y = 0x1f2 = 498
        let p = touch_point(&[0x05, 0xa7, 0x23, 0x1f]).unwrap();
        assert_eq!(p, TouchPoint { id: 5, x: 0x3a7, y: 0x1f2 });
        assert_eq!(touch_point(&[0x85, 0, 0, 0]), None);
    }

    #[test]
    fn axis_bytes_scale_to_unit_ranges() {
        assert_eq!(PadInput::stick_axis(0), -1.0);
        assert_eq!(PadInput::stick_axis(255), 1.0);
        assert!(PadInput::stick_axis(128).abs() < 0.01);
        assert_eq!(PadInput::trigger_axis(255), 1.0);
    }
}
