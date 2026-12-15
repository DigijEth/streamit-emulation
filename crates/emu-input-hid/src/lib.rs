//! Raw-HID extras for the pads whose platform drivers hide them: a device
//! probe and the report codecs for Sony's DualSense and DualShock 4.
//!
//! An ordinary backend (gilrs, SDL2) reads these pads perfectly well as
//! gamepads, but reaches none of what makes them distinctive — the light
//! bar, the player LEDs, the DualSense's adaptive triggers and microphone
//! light — because those live in vendor-specific output reports. This crate
//! knows those reports byte for byte.
//!
//! It opens no device. The codecs turn a desired state into the exact bytes
//! to write (and parse the bytes a pad sends), so whoever *does* hold a HID
//! handle — the emulator, when a game starts — can use them, and a settings
//! screen can ask [`probe`] what a model has without touching hardware at
//! all. That is also why there is no C toolchain or `libudev` anywhere in
//! this crate's build.
//!
//! - [`probe`] — which model is this, and which extras does it have?
//! - [`dualsense`] / [`dualshock4`] — output and input report codecs.
//! - [`crc`] — the CRC-32 that every Bluetooth report carries.

pub mod crc;
pub mod dualsense;
pub mod dualshock4;
pub mod probe;
pub mod report;

pub use probe::{Availability, DeviceProbe, Feature, Profile, Transport};
pub use report::{Battery, ChargeState, PadButtons, PadInput, ReportError, TouchPoint};

/// Sony's USB vendor id, shared by every pad this crate speaks to.
pub const SONY_VENDOR_ID: u16 = 0x054c;

/// A light-bar colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub const OFF: Rgb = Rgb::new(0, 0, 0);

    /// The colour a player port is shown in, following the console's own
    /// convention for the first four — blue, red, green, pink — so a pad
    /// lights the colour its owner already associates with their seat.
    /// Ports past the fourth continue with colours chosen to stay
    /// distinguishable from those four and each other; past the eighth the
    /// table repeats.
    pub const fn for_player(port: u32) -> Rgb {
        const TABLE: [Rgb; 8] = [
            Rgb::new(0x00, 0x00, 0x40), // blue
            Rgb::new(0x40, 0x00, 0x00), // red
            Rgb::new(0x00, 0x40, 0x00), // green
            Rgb::new(0x20, 0x00, 0x20), // pink
            Rgb::new(0x00, 0x30, 0x30), // cyan
            Rgb::new(0x40, 0x18, 0x00), // orange
            Rgb::new(0x30, 0x30, 0x00), // yellow
            Rgb::new(0x18, 0x00, 0x40), // violet
        ];
        TABLE[(port % 8) as usize]
    }

    /// Scales the colour, `0.0..=1.0`, for a brightness setting.
    pub fn scaled(self, brightness: f32) -> Rgb {
        let k = if brightness.is_nan() { 0.0 } else { brightness.clamp(0.0, 1.0) };
        let f = |c: u8| (f32::from(c) * k).round() as u8;
        Rgb::new(f(self.r), f(self.g), f(self.b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_colours_are_distinct_and_wrap() {
        let colours: Vec<Rgb> = (0..8).map(Rgb::for_player).collect();
        for (i, a) in colours.iter().enumerate() {
            for b in &colours[i + 1..] {
                assert_ne!(a, b);
            }
        }
        assert_eq!(Rgb::for_player(8), Rgb::for_player(0));
        assert_eq!(Rgb::new(1, 2, 3), Rgb { r: 1, g: 2, b: 3 });
        assert_eq!(Rgb::new(200, 100, 0).scaled(0.5), Rgb::new(100, 50, 0));
    }
}
