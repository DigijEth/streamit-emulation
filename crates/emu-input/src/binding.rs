//! The binding vocabulary: what a user's controls are wired to.
//!
//! These types *are* the on-disk format. The emulator reads them straight
//! out of the controller file and a settings screen writes them straight
//! back, so the serde spelling here is a compatibility promise: kebab-case
//! everywhere, externally tagged enums (`{"axis-button": {...}}`), and every
//! field that has a sensible default marked `#[serde(default)]` so a
//! hand-written or older file still parses.
//!
//! The target side is always the libretro RetroPad — a SNES-shaped pad with
//! two analog sticks — because that is the one controller every core
//! speaks. The source side is a device's own numbering: button and axis
//! *indices* as the input backend reports them, which is why a binding is
//! always filed under a [`DeviceKey`].

use std::collections::BTreeMap;
use std::ffi::c_uint;

use serde::{Deserialize, Serialize};

use crate::device::DeviceKey;

/// One RetroPad button.
///
/// Declared — and therefore ordered — in libretro's own numbering, so
/// `RetroButton::ALL[i].id() == i`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RetroButton {
    B,
    Y,
    Select,
    Start,
    Up,
    Down,
    Left,
    Right,
    A,
    X,
    L,
    R,
    L2,
    R2,
    L3,
    R3,
}

impl RetroButton {
    /// Every button, in libretro id order.
    pub const ALL: [RetroButton; 16] = [
        RetroButton::B,
        RetroButton::Y,
        RetroButton::Select,
        RetroButton::Start,
        RetroButton::Up,
        RetroButton::Down,
        RetroButton::Left,
        RetroButton::Right,
        RetroButton::A,
        RetroButton::X,
        RetroButton::L,
        RetroButton::R,
        RetroButton::L2,
        RetroButton::R2,
        RetroButton::L3,
        RetroButton::R3,
    ];

    /// The `RETRO_DEVICE_ID_JOYPAD_*` value a core asks for this button by.
    pub const fn id(self) -> c_uint {
        use libretro_sys::joypad;
        match self {
            RetroButton::B => joypad::B,
            RetroButton::Y => joypad::Y,
            RetroButton::Select => joypad::SELECT,
            RetroButton::Start => joypad::START,
            RetroButton::Up => joypad::UP,
            RetroButton::Down => joypad::DOWN,
            RetroButton::Left => joypad::LEFT,
            RetroButton::Right => joypad::RIGHT,
            RetroButton::A => joypad::A,
            RetroButton::X => joypad::X,
            RetroButton::L => joypad::L,
            RetroButton::R => joypad::R,
            RetroButton::L2 => joypad::L2,
            RetroButton::R2 => joypad::R2,
            RetroButton::L3 => joypad::L3,
            RetroButton::R3 => joypad::R3,
        }
    }

    /// The button a core means by a joypad id, if it is one.
    pub fn from_id(id: c_uint) -> Option<Self> {
        Self::ALL.iter().copied().find(|button| button.id() == id)
    }

    /// This button's bit in a 16-bit RetroPad mask
    /// (`RETRO_DEVICE_ID_JOYPAD_MASK` layout).
    pub const fn mask(self) -> u16 {
        1 << self.id()
    }
}

/// One of the RetroPad's four analog axis positions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AnalogAxis {
    LeftX,
    LeftY,
    RightX,
    RightY,
}

impl AnalogAxis {
    pub const ALL: [AnalogAxis; 4] = [
        AnalogAxis::LeftX,
        AnalogAxis::LeftY,
        AnalogAxis::RightX,
        AnalogAxis::RightY,
    ];

    /// `(index, id)` as a core passes them to `input_state` for
    /// `RETRO_DEVICE_ANALOG`: index 0 is the left stick, 1 the right; id 0
    /// is X, 1 is Y.
    pub const fn retro_index_id(self) -> (c_uint, c_uint) {
        match self {
            AnalogAxis::LeftX => (0, 0),
            AnalogAxis::LeftY => (0, 1),
            AnalogAxis::RightX => (1, 0),
            AnalogAxis::RightY => (1, 1),
        }
    }

    pub fn from_retro(index: c_uint, id: c_uint) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|axis| axis.retro_index_id() == (index, id))
    }
}

/// Which way along an axis counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AxisHalf {
    Positive,
    Negative,
}

impl AxisHalf {
    /// How far a raw `-1.0..=1.0` reading has travelled into this half,
    /// `0.0..=1.0`. A reading in the other half is no travel at all.
    pub fn travel(self, raw: f32) -> f32 {
        let signed = match self {
            AxisHalf::Positive => raw,
            AxisHalf::Negative => -raw,
        };
        if signed.is_nan() {
            0.0
        } else {
            signed.clamp(0.0, 1.0)
        }
    }

    /// The half a signed movement went into. Zero counts as positive.
    pub fn of(delta: f32) -> Self {
        if delta < 0.0 {
            AxisHalf::Negative
        } else {
            AxisHalf::Positive
        }
    }
}

/// One direction of a hat switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HatDirection {
    Up,
    Down,
    Left,
    Right,
}

impl HatDirection {
    pub const ALL: [HatDirection; 4] = [
        HatDirection::Up,
        HatDirection::Down,
        HatDirection::Left,
        HatDirection::Right,
    ];
}

/// A control that is either on or off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Digital {
    /// A button, by the backend's index.
    Button(u32),
    /// One direction of a hat switch.
    Hat { hat: u32, direction: HatDirection },
}

/// The response curve applied after the deadzone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Curve {
    /// Straight through.
    #[default]
    Linear,
    /// `output = input^exponent`. Above 1.0 gives finer control near
    /// centre at the cost of coarser control near full lock — what a
    /// steering wheel driving a gamepad-tuned game usually wants.
    Exponential { exponent: f32 },
}

impl Curve {
    /// Applies the curve to a magnitude in `0.0..=1.0`.
    pub fn apply(self, magnitude: f32) -> f32 {
        match self {
            Curve::Linear => magnitude,
            Curve::Exponential { exponent } if exponent.is_finite() && exponent > 0.0 => {
                magnitude.powf(exponent)
            }
            // A nonsensical exponent in a hand-edited file degrades to
            // linear rather than producing NaN on every frame.
            Curve::Exponential { .. } => magnitude,
        }
    }
}

/// How a raw axis reading is shaped before it reaches the RetroPad.
///
/// Applied in a fixed order — invert, deadzone, saturation, curve,
/// sensitivity — and documented as such, because a settings screen previews
/// exactly [`AxisTransform::apply`] and the order changes the result.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AxisTransform {
    /// Fraction of travel, from centre, that reads as zero. Scaled rather
    /// than cut: the output still starts at 0.0 just past the deadzone, so
    /// there is no jump.
    pub deadzone: f32,
    /// Fraction of travel that already counts as full deflection. Below 1.0
    /// for worn sticks that no longer reach the rim, or pedals that bottom
    /// out early.
    pub saturation: f32,
    /// Multiplier applied last; the result is clamped to ±1.0.
    pub sensitivity: f32,
    pub curve: Curve,
    pub invert: bool,
}

impl Default for AxisTransform {
    fn default() -> Self {
        Self::direct()
    }
}

impl AxisTransform {
    /// The deadzone given to an axis that rests at centre: enough to hide
    /// the drift of an ordinary worn stick.
    pub const STICK_DEADZONE: f32 = 0.15;

    /// The reading passed through untouched. What a pedal, throttle or any
    /// axis that rests at one end of its travel needs: a deadzone would eat
    /// the first part of its stroke.
    pub const fn direct() -> Self {
        Self {
            deadzone: 0.0,
            saturation: 1.0,
            sensitivity: 1.0,
            curve: Curve::Linear,
            invert: false,
        }
    }

    /// The defaults for a self-centring stick.
    pub const fn stick() -> Self {
        Self {
            deadzone: Self::STICK_DEADZONE,
            ..Self::direct()
        }
    }

    /// Shapes one raw reading in `-1.0..=1.0`.
    pub fn apply(&self, raw: f32) -> f32 {
        if !raw.is_finite() {
            return 0.0;
        }
        let raw = if self.invert { -raw } else { raw };
        let magnitude = raw.abs().min(1.0);
        let deadzone = self.deadzone.clamp(0.0, 0.99);
        let saturation = self.saturation.clamp(deadzone + 0.01, 1.0);
        if magnitude <= deadzone {
            return 0.0;
        }
        let scaled = ((magnitude - deadzone) / (saturation - deadzone)).clamp(0.0, 1.0);
        let shaped = self.curve.apply(scaled) * self.sensitivity.max(0.0);
        shaped.min(1.0).copysign(raw)
    }
}

/// One rule: a device control feeding one RetroPad input.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Binding {
    /// A button or hat direction presses a RetroPad button.
    Button { source: Digital, button: RetroButton },
    /// An axis drives a RetroPad analog axis.
    Axis {
        axis: u32,
        target: AnalogAxis,
        #[serde(default)]
        transform: AxisTransform,
    },
    /// One half of an axis presses a RetroPad button once it has travelled
    /// past `threshold` (`0.0..=1.0` of that half). How a pedal becomes a
    /// button, and how analog triggers reach cores that only read digital
    /// L2/R2.
    AxisButton {
        axis: u32,
        half: AxisHalf,
        threshold: f32,
        button: RetroButton,
    },
    /// A hat switch drives the whole RetroPad d-pad.
    HatDpad { hat: u32 },
}

/// Every rule for one device, plus the player port it is pinned to.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceBinding {
    pub bindings: Vec<Binding>,
    /// Zero-based player port. `None` means "first free port", which is
    /// what almost everybody wants; pinning exists for the wheel-plus-pedals
    /// case where two devices must drive one player.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u32>,
}

impl DeviceBinding {
    pub fn new(bindings: Vec<Binding>) -> Self {
        Self {
            bindings,
            port: None,
        }
    }

    pub fn with_port(mut self, port: u32) -> Self {
        self.port = Some(port);
        self
    }
}

/// A set of device bindings — the global set, or one game's overrides.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BindingProfile {
    pub devices: BTreeMap<DeviceKey, DeviceBinding>,
}

/// The whole binding file.
///
/// A per-game profile overrides the global one **per device**: a game that
/// rebinds the wheel leaves the pad's global rules in force. Whole-device
/// granularity rather than per-rule merging, because half of one layout and
/// half of another is never what anybody meant.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BindingConfig {
    pub global: BindingProfile,
    /// Keyed by whatever game identifier the frontend uses (a content hash
    /// in StreamIt). Opaque to this crate.
    pub games: BTreeMap<String, BindingProfile>,
}

impl BindingConfig {
    /// The rules in force for `device` while `game` is running.
    pub fn device_for(&self, game: Option<&str>, device: &DeviceKey) -> Option<&DeviceBinding> {
        game.and_then(|game| self.games.get(game))
            .and_then(|profile| profile.devices.get(device))
            .or_else(|| self.global.devices.get(device))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retro_buttons_are_in_libretro_order() {
        for (i, button) in RetroButton::ALL.iter().enumerate() {
            assert_eq!(button.id() as usize, i);
            assert_eq!(RetroButton::from_id(i as c_uint), Some(*button));
        }
        assert_eq!(RetroButton::from_id(16), None);
        assert_eq!(RetroButton::A.mask(), 1 << 8);
    }

    #[test]
    fn analog_axes_round_trip_through_libretro_indices() {
        for axis in AnalogAxis::ALL {
            let (index, id) = axis.retro_index_id();
            assert_eq!(AnalogAxis::from_retro(index, id), Some(axis));
        }
    }

    #[test]
    fn an_axis_half_measures_only_its_own_side() {
        assert_eq!(AxisHalf::Positive.travel(0.5), 0.5);
        assert_eq!(AxisHalf::Positive.travel(-0.5), 0.0);
        assert_eq!(AxisHalf::Negative.travel(-0.75), 0.75);
        assert_eq!(AxisHalf::Negative.travel(2.0), 0.0);
        assert_eq!(AxisHalf::Positive.travel(f32::NAN), 0.0);
    }

    #[test]
    fn the_transform_scales_past_the_deadzone_without_a_jump() {
        let stick = AxisTransform::stick();
        assert_eq!(stick.apply(0.1), 0.0);
        assert!(stick.apply(0.16) > 0.0 && stick.apply(0.16) < 0.05);
        assert_eq!(stick.apply(1.0), 1.0);
        assert_eq!(stick.apply(-1.0), -1.0);

        let direct = AxisTransform::direct();
        assert_eq!(direct.apply(0.3), 0.3);
        assert_eq!(AxisTransform { invert: true, ..direct }.apply(0.3), -0.3);
        let saturated = AxisTransform { saturation: 0.5, ..direct };
        assert_eq!(saturated.apply(0.6), 1.0);
        let curved = AxisTransform {
            curve: Curve::Exponential { exponent: 2.0 },
            ..direct
        };
        assert!((curved.apply(-0.5) + 0.25).abs() < 1e-6);
        assert_eq!(direct.apply(f32::NAN), 0.0);
    }

    #[test]
    fn the_wire_format_is_kebab_case_and_externally_tagged() {
        let rules = vec![
            Binding::Button {
                source: Digital::Hat {
                    hat: 0,
                    direction: HatDirection::Left,
                },
                button: RetroButton::L2,
            },
            Binding::AxisButton {
                axis: 2,
                half: AxisHalf::Negative,
                threshold: 0.5,
                button: RetroButton::R2,
            },
            Binding::HatDpad { hat: 1 },
        ];
        let json = serde_json::to_value(&rules).unwrap();
        assert_eq!(json[0]["button"]["source"]["hat"]["direction"], "left");
        assert_eq!(json[0]["button"]["button"], "l2");
        assert_eq!(json[1]["axis-button"]["half"], "negative");
        assert_eq!(json[2]["hat-dpad"]["hat"], 1);
        let back: Vec<Binding> = serde_json::from_value(json).unwrap();
        assert_eq!(back, rules);
    }

    #[test]
    fn a_hand_written_axis_rule_may_omit_its_transform() {
        let rule: Binding =
            serde_json::from_str(r#"{"axis": {"axis": 1, "target": "right-y"}}"#).unwrap();
        assert_eq!(
            rule,
            Binding::Axis {
                axis: 1,
                target: AnalogAxis::RightY,
                transform: AxisTransform::direct(),
            }
        );
        let curve: Curve = serde_json::from_str(r#"{"exponential": {"exponent": 2.0}}"#).unwrap();
        assert_eq!(curve, Curve::Exponential { exponent: 2.0 });
    }

    #[test]
    fn a_game_override_replaces_the_global_rules_for_that_device_only() {
        let pad = DeviceKey("usb:054c:0ce6".into());
        let wheel = DeviceKey("usb:046d:c24f".into());
        let mut config = BindingConfig::default();
        config.global.devices.insert(pad.clone(), DeviceBinding::new(vec![]).with_port(0));
        config.global.devices.insert(wheel.clone(), DeviceBinding::new(vec![]));
        let mut game = BindingProfile::default();
        game.devices.insert(wheel.clone(), DeviceBinding::new(vec![]).with_port(1));
        config.games.insert("sha256:abc".into(), game);

        assert_eq!(config.device_for(Some("sha256:abc"), &wheel).unwrap().port, Some(1));
        assert_eq!(config.device_for(Some("sha256:abc"), &pad).unwrap().port, Some(0));
        assert_eq!(config.device_for(None, &wheel).unwrap().port, None);
        assert!(config.device_for(None, &DeviceKey("x".into())).is_none());
    }
}
