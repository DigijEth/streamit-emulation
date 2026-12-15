//! The DualSense's reports: output (rumble, light bar, player LEDs, mute
//! light, adaptive triggers) and input.
//!
//! # Output report layout
//!
//! Both links carry the same 47-byte block; only the framing differs.
//!
//! - **USB**: report `0x02`, 48 bytes: id, then the block.
//! - **Bluetooth**: report `0x31`, 78 bytes: id, a sequence/tag byte, the
//!   `0x10` tag, the block, 24 bytes of padding, then a CRC-32 seeded with
//!   `0xa2` (see [`crate::crc`]). A bad CRC is dropped silently by the pad.
//!
//! The block opens with three "valid" flag bytes (two at the start, one at
//! offset 38) saying which fields the pad should act on. Every field whose
//! flag is clear is ignored, which is what lets [`OutputState`] use `None`
//! for "leave it as it is" — a report that changes the light bar does not
//! also stop the motors.

use emu_input::Rumble;

use crate::crc;
use crate::report::{hat_from_nibble, imu, need, parse_reduced, touch_point, Battery, ChargeState, PadButtons, PadInput, ReportError};
use crate::{probe::Transport, Rgb};

pub const USB_OUTPUT_REPORT_ID: u8 = 0x02;
pub const USB_OUTPUT_REPORT_LEN: usize = 48;
pub const BT_OUTPUT_REPORT_ID: u8 = 0x31;
pub const BT_OUTPUT_REPORT_LEN: usize = 78;
pub const USB_INPUT_REPORT_ID: u8 = 0x01;
pub const USB_INPUT_REPORT_LEN: usize = 64;
pub const BT_INPUT_REPORT_ID: u8 = 0x31;
pub const BT_INPUT_REPORT_LEN: usize = 78;

const COMMON_LEN: usize = 47;
const BT_OUTPUT_TAG: u8 = 0x10;

// Offsets within the common block.
const VALID_FLAG0: usize = 0;
const VALID_FLAG1: usize = 1;
const MOTOR_RIGHT: usize = 2;
const MOTOR_LEFT: usize = 3;
const MUTE_LED: usize = 8;
const TRIGGER_RIGHT: usize = 10;
const TRIGGER_LEFT: usize = 21;
const VALID_FLAG2: usize = 38;
const LIGHTBAR_SETUP: usize = 41;
const PLAYER_LEDS: usize = 43;
const LIGHTBAR_RGB: usize = 44;

// valid_flag0
const FLAG0_COMPATIBLE_VIBRATION: u8 = 0x01;
const FLAG0_HAPTICS_SELECT: u8 = 0x02;
const FLAG0_RIGHT_TRIGGER: u8 = 0x04;
const FLAG0_LEFT_TRIGGER: u8 = 0x08;
// valid_flag1
const FLAG1_MIC_MUTE_LED: u8 = 0x01;
const FLAG1_LIGHTBAR: u8 = 0x04;
const FLAG1_PLAYER_INDICATOR: u8 = 0x10;
// valid_flag2
const FLAG2_LIGHTBAR_SETUP: u8 = 0x02;
const FLAG2_COMPATIBLE_VIBRATION2: u8 = 0x04;
/// `lightbar_setup` value that ends the blue power-on animation. Until it is
/// sent, the firmware owns the light bar and ignores colour changes.
const LIGHTBAR_SETUP_LIGHT_OUT: u8 = 0x02;

/// A trigger parameter outside what the firmware accepts.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TriggerError {
    #[error("{field} {value} is out of range {min}..={max}")]
    OutOfRange {
        field: &'static str,
        value: u8,
        min: u8,
        max: u8,
    },
}

fn check(field: &'static str, value: u8, min: u8, max: u8) -> Result<(), TriggerError> {
    if (min..=max).contains(&value) {
        Ok(())
    } else {
        Err(TriggerError::OutOfRange { field, value, min, max })
    }
}

/// An adaptive-trigger resistance effect.
///
/// Units are the firmware's own: positions are one of ten zones across the
/// trigger's travel (`0..=9`), strengths `0..=8` where 0 means no effect.
/// [`TriggerEffect::validate`] is the authority on what the pad accepts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TriggerEffect {
    /// No resistance.
    #[default]
    Off,
    /// Constant resistance from zone `start` to the end of travel.
    Feedback { start: u8, strength: u8 },
    /// Resistance from `start` that snaps away at `end` — a trigger break.
    /// The firmware only accepts `start` in `2..=7` and `end` in
    /// `start+1..=8`.
    Weapon { start: u8, end: u8, strength: u8 },
    /// The actuator oscillates at `frequency` Hz from `start` onward.
    Vibration { start: u8, strength: u8, frequency: u8 },
}

const MODE_OFF: u8 = 0x05;
const MODE_FEEDBACK: u8 = 0x21;
const MODE_WEAPON: u8 = 0x25;
const MODE_VIBRATION: u8 = 0x26;

impl TriggerEffect {
    /// Checks every parameter against the firmware's limits.
    pub fn validate(&self) -> Result<(), TriggerError> {
        match *self {
            TriggerEffect::Off => Ok(()),
            TriggerEffect::Feedback { start, strength } => {
                check("trigger effect start zone", start, 0, 9)?;
                check("trigger effect strength", strength, 0, 8)
            }
            TriggerEffect::Weapon { start, end, strength } => {
                check("trigger effect start zone", start, 2, 7)?;
                check("trigger effect end zone", end, start + 1, 8)?;
                check("trigger effect strength", strength, 0, 8)
            }
            TriggerEffect::Vibration { start, strength, .. } => {
                check("trigger effect start zone", start, 0, 9)?;
                check("trigger effect strength", strength, 0, 8)
                // Any u8 frequency is accepted; 0 encodes as off.
            }
        }
    }

    /// The 11-byte block the pad reads for one trigger: a mode byte and ten
    /// parameter bytes.
    ///
    /// The zone encodings are bit fields: a 10-bit mask of the zones the
    /// effect is active in, and a 3-bit strength per zone packed into 30
    /// bits. A strength of zero is sent as [`TriggerEffect::Off`] — the
    /// firmware would otherwise treat the 3-bit field's zero as "weakest",
    /// not "none".
    pub fn encode(&self) -> Result<[u8; 11], TriggerError> {
        self.validate()?;
        let mut block = [0u8; 11];
        match *self {
            TriggerEffect::Feedback { start, strength } if strength > 0 => {
                let (zones, forces) = zone_fields(start, strength);
                block[0] = MODE_FEEDBACK;
                block[1..3].copy_from_slice(&zones.to_le_bytes());
                block[3..7].copy_from_slice(&forces.to_le_bytes());
            }
            TriggerEffect::Weapon { start, end, strength } if strength > 0 => {
                let zones: u16 = (1 << start) | (1 << end);
                block[0] = MODE_WEAPON;
                block[1..3].copy_from_slice(&zones.to_le_bytes());
                block[3] = strength - 1;
            }
            TriggerEffect::Vibration { start, strength, frequency } if strength > 0 && frequency > 0 => {
                let (zones, amplitudes) = zone_fields(start, strength);
                block[0] = MODE_VIBRATION;
                block[1..3].copy_from_slice(&zones.to_le_bytes());
                block[3..7].copy_from_slice(&amplitudes.to_le_bytes());
                block[9] = frequency;
            }
            _ => block[0] = MODE_OFF,
        }
        Ok(block)
    }
}

/// Active-zone mask and packed per-zone strengths for zones `start..10`.
fn zone_fields(start: u8, strength: u8) -> (u16, u32) {
    let value = u32::from(strength - 1) & 0x07;
    let mut zones = 0u16;
    let mut packed = 0u32;
    for zone in start..10 {
        zones |= 1 << zone;
        packed |= value << (3 * u32::from(zone));
    }
    (zones, packed)
}

/// The microphone-mute light.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MicLed {
    Off,
    On,
    Pulse,
}

/// The five white player LEDs, as a bit pattern (bit 0 leftmost).
///
/// [`player_leds_for`] gives the console's own patterns.
pub type PlayerLeds = u8;

/// The pattern the console lights for a player port: one centre LED for
/// player 1, the inner pair for 2, and so on out to all five. The hardware
/// has five LEDs, so ports past the fifth show the five-LED pattern.
pub fn player_leds_for(port: u32) -> PlayerLeds {
    const PATTERNS: [u8; 5] = [
        0b00100,
        0b01010,
        0b10101,
        0b11011,
        0b11111,
    ];
    PATTERNS[(port as usize).min(PATTERNS.len() - 1)]
}

/// What to change on the pad. `None` leaves a field as the pad has it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OutputState {
    pub rumble: Option<Rumble>,
    pub lightbar: Option<Rgb>,
    pub player_leds: Option<PlayerLeds>,
    pub mic_led: Option<MicLed>,
    pub trigger_left: Option<TriggerEffect>,
    pub trigger_right: Option<TriggerEffect>,
}

/// Fills the 47-byte common block.
fn encode_common(state: &OutputState, block: &mut [u8]) -> Result<(), TriggerError> {
    debug_assert_eq!(block.len(), COMMON_LEN);
    if let Some(rumble) = state.rumble {
        // "Compatible" vibration: the pad emulates the classic two motors
        // with its voice-coil actuators. Both firmware generations' flags
        // are set; each ignores the one it does not know.
        block[VALID_FLAG0] |= FLAG0_COMPATIBLE_VIBRATION | FLAG0_HAPTICS_SELECT;
        block[VALID_FLAG2] |= FLAG2_COMPATIBLE_VIBRATION2;
        let (strong, weak) = rumble.as_u8();
        // The left actuator is the heavy one.
        block[MOTOR_LEFT] = strong;
        block[MOTOR_RIGHT] = weak;
    }
    if let Some(effect) = state.trigger_right {
        block[VALID_FLAG0] |= FLAG0_RIGHT_TRIGGER;
        block[TRIGGER_RIGHT..TRIGGER_RIGHT + 11].copy_from_slice(&effect.encode()?);
    }
    if let Some(effect) = state.trigger_left {
        block[VALID_FLAG0] |= FLAG0_LEFT_TRIGGER;
        block[TRIGGER_LEFT..TRIGGER_LEFT + 11].copy_from_slice(&effect.encode()?);
    }
    if let Some(mic) = state.mic_led {
        block[VALID_FLAG1] |= FLAG1_MIC_MUTE_LED;
        block[MUTE_LED] = match mic {
            MicLed::Off => 0,
            MicLed::On => 1,
            MicLed::Pulse => 2,
        };
    }
    if let Some(colour) = state.lightbar {
        block[VALID_FLAG1] |= FLAG1_LIGHTBAR;
        block[VALID_FLAG2] |= FLAG2_LIGHTBAR_SETUP;
        block[LIGHTBAR_SETUP] = LIGHTBAR_SETUP_LIGHT_OUT;
        block[LIGHTBAR_RGB..LIGHTBAR_RGB + 3].copy_from_slice(&[colour.r, colour.g, colour.b]);
    }
    if let Some(leds) = state.player_leds {
        block[VALID_FLAG1] |= FLAG1_PLAYER_INDICATOR;
        block[PLAYER_LEDS] = leds & 0x1f;
    }
    Ok(())
}

/// The USB output report for `state`.
pub fn encode_usb(state: &OutputState) -> Result<[u8; USB_OUTPUT_REPORT_LEN], TriggerError> {
    let mut report = [0u8; USB_OUTPUT_REPORT_LEN];
    report[0] = USB_OUTPUT_REPORT_ID;
    encode_common(state, &mut report[1..1 + COMMON_LEN])?;
    Ok(report)
}

/// The Bluetooth output report for `state`, CRC included.
///
/// `sequence` is a 4-bit counter the host increments per report; the pad
/// uses it to discard duplicates. [`OutputEncoder`] keeps it.
pub fn encode_bluetooth(state: &OutputState, sequence: u8) -> Result<[u8; BT_OUTPUT_REPORT_LEN], TriggerError> {
    let mut report = [0u8; BT_OUTPUT_REPORT_LEN];
    report[0] = BT_OUTPUT_REPORT_ID;
    report[1] = (sequence & 0x0f) << 4;
    report[2] = BT_OUTPUT_TAG;
    encode_common(state, &mut report[3..3 + COMMON_LEN])?;
    crc::seal(crc::SEED_OUTPUT, &mut report);
    Ok(report)
}

/// Encodes output reports for one pad on one link, keeping the Bluetooth
/// sequence counter.
#[derive(Clone, Debug)]
pub struct OutputEncoder {
    transport: Transport,
    sequence: u8,
}

impl OutputEncoder {
    pub fn new(transport: Transport) -> Self {
        Self { transport, sequence: 0 }
    }

    pub fn transport(&self) -> Transport {
        self.transport
    }

    /// The bytes to write for `state`.
    pub fn encode(&mut self, state: &OutputState) -> Result<Vec<u8>, TriggerError> {
        match self.transport {
            Transport::Usb => Ok(encode_usb(state)?.to_vec()),
            Transport::Bluetooth => {
                let report = encode_bluetooth(state, self.sequence)?;
                self.sequence = (self.sequence + 1) & 0x0f;
                Ok(report.to_vec())
            }
        }
    }
}

/// Decodes a DualSense input report — USB `0x01`, Bluetooth `0x31`, or the
/// reduced Bluetooth `0x01` the pad sends before it has been switched to
/// full reports. The two `0x01` forms are told apart by length.
pub fn parse_input(report: &[u8]) -> Result<PadInput, ReportError> {
    let id = *report.first().ok_or(ReportError::Empty)?;
    match id {
        USB_INPUT_REPORT_ID if report.len() >= USB_INPUT_REPORT_LEN => Ok(parse_common(&report[1..])),
        USB_INPUT_REPORT_ID => parse_reduced(report),
        BT_INPUT_REPORT_ID => {
            need(report, BT_INPUT_REPORT_LEN)?;
            if !crc::verify(crc::SEED_INPUT, &report[..BT_INPUT_REPORT_LEN]) {
                return Err(ReportError::BadCrc { id });
            }
            Ok(parse_common(&report[2..]))
        }
        other => Err(ReportError::UnknownReport(other)),
    }
}

/// The 63-byte input block shared by both links.
fn parse_common(b: &[u8]) -> PadInput {
    PadInput {
        left_stick: (b[0], b[1]),
        right_stick: (b[2], b[3]),
        l2: b[4],
        r2: b[5],
        // b[6] is a sequence number.
        buttons: PadButtons::from_bytes(b[7], b[8], b[9]),
        dpad: hat_from_nibble(b[7]),
        gyro: Some(imu(b, 15)),
        accel: Some(imu(b, 21)),
        touch: [touch_point(&b[32..36]), touch_point(&b[36..40])],
        battery: Some(battery(b[52])),
    }
}

fn battery(status: u8) -> Battery {
    let level = status & 0x0f;
    let percent = (level * 10 + 5).min(100);
    match status >> 4 {
        0x0 => Battery { percent, state: ChargeState::Discharging },
        0x1 => Battery { percent, state: ChargeState::Charging },
        0x2 => Battery { percent: 100, state: ChargeState::Full },
        _ => Battery { percent: 0, state: ChargeState::Error },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_parameter_is_checked_against_the_firmware_limits() {
        assert!(TriggerEffect::Feedback { start: 9, strength: 8 }.validate().is_ok());
        assert!(TriggerEffect::Feedback { start: 10, strength: 8 }.validate().is_err());
        assert!(TriggerEffect::Weapon { start: 2, end: 3, strength: 1 }.validate().is_ok());
        let err = TriggerEffect::Weapon { start: 1, end: 3, strength: 1 }.validate().unwrap_err();
        assert_eq!(err.to_string(), "trigger effect start zone 1 is out of range 2..=7");
        let err = TriggerEffect::Weapon { start: 5, end: 5, strength: 1 }.validate().unwrap_err();
        assert_eq!(err.to_string(), "trigger effect end zone 5 is out of range 6..=8");
        assert!(TriggerEffect::Vibration { start: 0, strength: 9, frequency: 1 }.validate().is_err());
        assert!(TriggerEffect::Off.validate().is_ok());
    }

    #[test]
    fn trigger_blocks_match_the_firmware_encoding() {
        // Feedback from zone 3 at strength 6: zones 3..=9 active, value 5
        // packed three bits per zone.
        let block = TriggerEffect::Feedback { start: 3, strength: 6 }.encode().unwrap();
        assert_eq!(block[0], 0x21);
        assert_eq!(u16::from_le_bytes([block[1], block[2]]), 0b11_1111_1000);
        let packed = u32::from_le_bytes([block[3], block[4], block[5], block[6]]);
        for zone in 0..10 {
            let expected = if zone >= 3 { 5 } else { 0 };
            assert_eq!((packed >> (3 * zone)) & 7, expected, "zone {zone}");
        }

        let block = TriggerEffect::Weapon { start: 3, end: 7, strength: 7 }.encode().unwrap();
        assert_eq!(block, [0x25, 0x88, 0x00, 6, 0, 0, 0, 0, 0, 0, 0]);

        let block = TriggerEffect::Vibration { start: 2, strength: 6, frequency: 20 }.encode().unwrap();
        assert_eq!(block[0], 0x26);
        assert_eq!(block[9], 20);

        // Zero strength is off, not "weakest".
        assert_eq!(TriggerEffect::Feedback { start: 3, strength: 0 }.encode().unwrap()[0], 0x05);
        assert_eq!(TriggerEffect::Off.encode().unwrap(), [0x05, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(TriggerEffect::Weapon { start: 9, end: 9, strength: 1 }.encode().is_err());
    }

    fn everything() -> OutputState {
        OutputState {
            rumble: Some(Rumble::new(1.0, 0.5)),
            lightbar: Some(Rgb::new(0x11, 0x22, 0x33)),
            player_leds: Some(player_leds_for(1)),
            mic_led: Some(MicLed::Pulse),
            trigger_left: Some(TriggerEffect::Weapon { start: 3, end: 7, strength: 7 }),
            trigger_right: Some(TriggerEffect::Off),
        }
    }

    #[test]
    fn the_usb_report_puts_every_field_where_the_pad_reads_it() {
        let r = encode_usb(&everything()).unwrap();
        assert_eq!(r.len(), 48);
        assert_eq!(r[0], 0x02);
        assert_eq!(r[1], 0x01 | 0x02 | 0x04 | 0x08, "valid_flag0");
        assert_eq!(r[2], 0x01 | 0x04 | 0x10, "valid_flag1");
        assert_eq!((r[3], r[4]), (128, 255), "right (weak) then left (strong) motor");
        assert_eq!(r[9], 2, "mute LED pulsing");
        assert_eq!(r[11], 0x05, "right trigger off");
        assert_eq!(&r[22..25], &[0x25, 0x88, 0x00], "left trigger weapon");
        assert_eq!(r[39], 0x02 | 0x04, "valid_flag2");
        assert_eq!(r[42], 0x02, "lightbar released from the boot animation");
        assert_eq!(r[44], 0b01010, "player 2 pattern");
        assert_eq!(&r[45..48], &[0x11, 0x22, 0x33]);
    }

    #[test]
    fn an_empty_state_changes_nothing() {
        let r = encode_usb(&OutputState::default()).unwrap();
        assert!(r[1..].iter().all(|b| *b == 0));
    }

    #[test]
    fn the_bluetooth_report_is_framed_and_sealed_with_the_output_seed() {
        let usb = encode_usb(&everything()).unwrap();
        let bt = encode_bluetooth(&everything(), 0x13).unwrap();
        assert_eq!(bt.len(), 78);
        assert_eq!(&bt[..3], &[0x31, 0x30, 0x10]);
        assert_eq!(&bt[3..50], &usb[1..], "same block on both links");
        assert!(bt[50..74].iter().all(|b| *b == 0));
        let expected = crc::crc32(0xa2, &bt[..74]);
        assert_eq!(u32::from_le_bytes(bt[74..].try_into().unwrap()), expected);
        assert!(crc::verify(crc::SEED_OUTPUT, &bt));
    }

    #[test]
    fn the_encoder_advances_the_bluetooth_sequence() {
        let mut encoder = OutputEncoder::new(Transport::Bluetooth);
        let seqs: Vec<u8> = (0..17).map(|_| encoder.encode(&OutputState::default()).unwrap()[1] >> 4).collect();
        assert_eq!(&seqs[..3], &[0, 1, 2]);
        assert_eq!(seqs[16], 0, "wraps at sixteen");
        let mut usb = OutputEncoder::new(Transport::Usb);
        assert_eq!(usb.encode(&OutputState::default()).unwrap().len(), 48);
    }

    fn sample_common() -> [u8; 63] {
        let mut b = [0u8; 63];
        b[0] = 0;
        b[1] = 255;
        b[2] = 128;
        b[3] = 128;
        b[4] = 10;
        b[5] = 200;
        b[7] = 0x20 | 0x02; // cross, hat east
        b[8] = 0x02; // R1
        b[9] = 0x04; // mute
        b[15..17].copy_from_slice(&(-5i16).to_le_bytes());
        b[21..23].copy_from_slice(&8192i16.to_le_bytes());
        b[32..36].copy_from_slice(&[0x01, 0x10, 0x20, 0x03]);
        b[36] = 0x80;
        b[52] = 0x17; // charging, 75%
        b
    }

    #[test]
    fn a_usb_input_report_decodes() {
        let mut report = [0u8; 64];
        report[0] = 0x01;
        report[1..].copy_from_slice(&sample_common());
        let input = parse_input(&report).unwrap();
        assert_eq!(input.left_stick, (0, 255));
        assert_eq!((input.l2, input.r2), (10, 200));
        assert!(input.buttons.contains(PadButtons::CROSS | PadButtons::R1 | PadButtons::MUTE));
        assert!(input.dpad.right && !input.dpad.up);
        assert_eq!(input.gyro.unwrap()[0], -5);
        assert_eq!(input.accel.unwrap()[0], 8192);
        assert_eq!(input.touch[0].map(|t| (t.id, t.x, t.y)), Some((1, 0x010, 0x032)));
        assert_eq!(input.touch[1], None);
        assert_eq!(input.battery, Some(Battery { percent: 75, state: ChargeState::Charging }));
    }

    #[test]
    fn a_bluetooth_input_report_is_checked_then_decoded() {
        let mut report = [0u8; 78];
        report[0] = 0x31;
        report[2..65].copy_from_slice(&sample_common());
        crc::seal(crc::SEED_INPUT, &mut report);
        let input = parse_input(&report).unwrap();
        assert_eq!(input.r2, 200);
        report[5] ^= 0xff;
        assert_eq!(parse_input(&report), Err(ReportError::BadCrc { id: 0x31 }));
        assert!(matches!(parse_input(&report[..40]), Err(ReportError::TooShort { .. })));
    }

    #[test]
    fn the_reduced_bluetooth_report_has_no_motion() {
        let report = [0x01, 1, 2, 3, 4, 0x17, 0x00, 0x01, 9, 10];
        let input = parse_input(&report).unwrap();
        assert_eq!(input.right_stick, (3, 4));
        assert!(input.buttons.contains(PadButtons::SQUARE | PadButtons::PS));
        assert!(input.dpad.left && input.dpad.up);
        assert_eq!(input.gyro, None);
        assert_eq!(parse_input(&[0x99]), Err(ReportError::UnknownReport(0x99)));
        assert_eq!(parse_input(&[]), Err(ReportError::Empty));
    }
}
