//! The DualShock 4's reports: output (rumble, light bar and its flash) and
//! input.
//!
//! The DualShock 4 has no player LEDs, adaptive triggers or microphone
//! light, so its output state is a strict subset of the DualSense's.
//!
//! - **USB**: output report `0x05`, 32 bytes.
//! - **Bluetooth**: output report `0x11`, 78 bytes, ending in the same
//!   `0xa2`-seeded CRC-32 as the DualSense's.
//!
//! The 10-byte block that matters is identical on both links: three flag
//! bytes, the two motors (weak first), the colour and the flash timing.

use emu_input::Rumble;

use crate::crc;
use crate::report::{hat_from_nibble, imu, need, parse_reduced, touch_point, Battery, ChargeState, PadButtons, PadInput, ReportError};
use crate::{probe::Transport, Rgb};

pub const USB_OUTPUT_REPORT_ID: u8 = 0x05;
pub const USB_OUTPUT_REPORT_LEN: usize = 32;
pub const BT_OUTPUT_REPORT_ID: u8 = 0x11;
pub const BT_OUTPUT_REPORT_LEN: usize = 78;
pub const USB_INPUT_REPORT_ID: u8 = 0x01;
pub const USB_INPUT_REPORT_LEN: usize = 64;
pub const BT_INPUT_REPORT_ID: u8 = 0x11;
pub const BT_INPUT_REPORT_LEN: usize = 78;

const FLAG_MOTOR: u8 = 0x01;
const FLAG_LED: u8 = 0x02;
const FLAG_LED_BLINK: u8 = 0x04;
/// Bluetooth `hw_control`: "this is a HID report" and "it carries a CRC".
const BT_HWCTL: u8 = 0x80 | 0x40;

/// Light-bar flashing, in the pad's units of 10 ms.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Flash {
    pub on: u8,
    pub off: u8,
}

/// What to change on the pad. `None` leaves a field as the pad has it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OutputState {
    pub rumble: Option<Rumble>,
    pub lightbar: Option<Rgb>,
    /// `Some(Flash::default())` stops a flash in progress.
    pub flash: Option<Flash>,
}

fn encode_common(state: &OutputState, block: &mut [u8]) {
    debug_assert_eq!(block.len(), 10);
    if let Some(rumble) = state.rumble {
        block[0] |= FLAG_MOTOR;
        let (strong, weak) = rumble.as_u8();
        block[3] = weak;
        block[4] = strong;
    }
    if let Some(colour) = state.lightbar {
        block[0] |= FLAG_LED;
        block[5..8].copy_from_slice(&[colour.r, colour.g, colour.b]);
    }
    if let Some(flash) = state.flash {
        block[0] |= FLAG_LED_BLINK;
        block[8] = flash.on;
        block[9] = flash.off;
    }
}

/// The USB output report for `state`.
pub fn encode_usb(state: &OutputState) -> [u8; USB_OUTPUT_REPORT_LEN] {
    let mut report = [0u8; USB_OUTPUT_REPORT_LEN];
    report[0] = USB_OUTPUT_REPORT_ID;
    encode_common(state, &mut report[1..11]);
    report
}

/// The Bluetooth output report for `state`, CRC included.
pub fn encode_bluetooth(state: &OutputState) -> [u8; BT_OUTPUT_REPORT_LEN] {
    let mut report = [0u8; BT_OUTPUT_REPORT_LEN];
    report[0] = BT_OUTPUT_REPORT_ID;
    report[1] = BT_HWCTL;
    // report[2] is audio control, left zero.
    encode_common(state, &mut report[3..13]);
    crc::seal(crc::SEED_OUTPUT, &mut report);
    report
}

/// The bytes to write for `state` on `transport`.
pub fn encode(state: &OutputState, transport: Transport) -> Vec<u8> {
    match transport {
        Transport::Usb => encode_usb(state).to_vec(),
        Transport::Bluetooth => encode_bluetooth(state).to_vec(),
    }
}

/// Decodes a DualShock 4 input report — USB `0x01`, Bluetooth `0x11`, or
/// the reduced Bluetooth `0x01`.
pub fn parse_input(report: &[u8]) -> Result<PadInput, ReportError> {
    let id = *report.first().ok_or(ReportError::Empty)?;
    match id {
        USB_INPUT_REPORT_ID if report.len() >= USB_INPUT_REPORT_LEN => {
            // common block at 1, touch count at 33, first touch report at 34.
            Ok(parse_common(&report[1..], &report[35..43]))
        }
        USB_INPUT_REPORT_ID => parse_reduced(report),
        BT_INPUT_REPORT_ID => {
            need(report, BT_INPUT_REPORT_LEN)?;
            if !crc::verify(crc::SEED_INPUT, &report[..BT_INPUT_REPORT_LEN]) {
                return Err(ReportError::BadCrc { id });
            }
            Ok(parse_common(&report[3..], &report[37..45]))
        }
        other => Err(ReportError::UnknownReport(other)),
    }
}

/// The 32-byte common block, plus the two contact records of the most
/// recent touch report.
fn parse_common(b: &[u8], touch: &[u8]) -> PadInput {
    PadInput {
        left_stick: (b[0], b[1]),
        right_stick: (b[2], b[3]),
        buttons: PadButtons::from_bytes(b[4], b[5], b[6] & 0x03),
        dpad: hat_from_nibble(b[4]),
        l2: b[7],
        r2: b[8],
        gyro: Some(imu(b, 12)),
        accel: Some(imu(b, 18)),
        touch: [touch_point(&touch[0..4]), touch_point(&touch[4..8])],
        battery: Some(battery(b[29])),
    }
}

fn battery(status: u8) -> Battery {
    let level = status & 0x0f;
    let cable = status & 0x10 != 0;
    if cable {
        match level {
            0..=9 => Battery { percent: level * 10 + 5, state: ChargeState::Charging },
            10 => Battery { percent: 100, state: ChargeState::Charging },
            11 => Battery { percent: 100, state: ChargeState::Full },
            _ => Battery { percent: 0, state: ChargeState::Error },
        }
    } else {
        Battery {
            percent: (level * 10 + 5).min(100),
            state: ChargeState::Discharging,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> OutputState {
        OutputState {
            rumble: Some(Rumble::new(1.0, 0.0)),
            lightbar: Some(Rgb::new(1, 2, 3)),
            flash: Some(Flash { on: 50, off: 25 }),
        }
    }

    #[test]
    fn the_usb_report_matches_the_documented_layout() {
        let r = encode_usb(&state());
        assert_eq!(
            &r[..11],
            &[0x05, 0x07, 0x00, 0x00, 0, 255, 1, 2, 3, 50, 25]
        );
        assert!(r[11..].iter().all(|b| *b == 0));
        assert_eq!(encode_usb(&OutputState::default())[1], 0, "nothing flagged, nothing changed");
    }

    #[test]
    fn the_bluetooth_report_carries_the_same_block_and_a_seeded_crc() {
        let r = encode_bluetooth(&state());
        assert_eq!(r.len(), 78);
        assert_eq!(&r[..3], &[0x11, 0xc0, 0x00]);
        assert_eq!(&r[3..13], &encode_usb(&state())[1..11]);
        assert_eq!(
            u32::from_le_bytes(r[74..].try_into().unwrap()),
            crc::crc32(0xa2, &r[..74])
        );
        assert_eq!(encode(&state(), Transport::Usb).len(), 32);
    }

    fn common() -> [u8; 32] {
        let mut b = [0u8; 32];
        b[0] = 10;
        b[4] = 0x80 | 0x04; // triangle, hat south
        b[5] = 0x10; // share
        b[6] = 0x02 | 0xfc; // touchpad click, counter bits ignored
        b[7] = 33;
        b[12..14].copy_from_slice(&100i16.to_le_bytes());
        b[29] = 0x10 | 11; // on cable, full
        b
    }

    #[test]
    fn a_usb_input_report_decodes() {
        let mut r = [0u8; 64];
        r[0] = 0x01;
        r[1..33].copy_from_slice(&common());
        r[33] = 1;
        r[35..39].copy_from_slice(&[0x02, 0xff, 0x0f, 0x00]);
        r[39] = 0x80;
        let input = parse_input(&r).unwrap();
        assert_eq!(input.left_stick.0, 10);
        assert_eq!(input.l2, 33);
        assert!(input.buttons.contains(PadButtons::TRIANGLE | PadButtons::SHARE | PadButtons::TOUCHPAD));
        assert!(!input.buttons.contains(PadButtons::MUTE));
        assert!(input.dpad.down);
        assert_eq!(input.gyro.unwrap()[0], 100);
        assert_eq!(input.touch[0].map(|t| t.x), Some(0xfff));
        assert_eq!(input.touch[1], None);
        assert_eq!(input.battery, Some(Battery { percent: 100, state: ChargeState::Full }));
    }

    #[test]
    fn a_bluetooth_input_report_is_checked_then_decoded() {
        let mut r = [0u8; 78];
        r[0] = 0x11;
        r[1] = 0xc0;
        r[3..35].copy_from_slice(&common());
        crc::seal(crc::SEED_INPUT, &mut r);
        assert_eq!(parse_input(&r).unwrap().l2, 33);
        r[1] = 0;
        assert_eq!(parse_input(&r), Err(ReportError::BadCrc { id: 0x11 }));
    }

    #[test]
    fn battery_levels_follow_the_cable_bit() {
        assert_eq!(battery(0x04), Battery { percent: 45, state: ChargeState::Discharging });
        assert_eq!(battery(0x14), Battery { percent: 45, state: ChargeState::Charging });
        assert_eq!(battery(0x1e).state, ChargeState::Error);
    }
}
