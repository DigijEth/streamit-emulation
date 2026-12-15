//! The index space this backend reports controls in.
//!
//! Positional controls use the W3C Gamepad API's "standard" mapping —
//! south face button 0, start 9, d-pad 12–15, guide 16; sticks on axes
//! 0–3 — because it is the numbering most people (and most tools) already
//! know, and because it is stable: index 3 is the north face button on every
//! pad, whether or not this pad has one.
//!
//! Controls gilrs cannot name are reported at [`EXTRA_CONTROL_BASE`] plus
//! the platform's own event code (an evdev code, a HID usage), which keeps
//! them stable across sessions and out of the positional range.

use emu_input::{PadAxis, PadButton};
use gilrs::{Axis, Button};

/// One positional button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ButtonSlot {
    pub index: u32,
    pub position: PadButton,
    pub button: Button,
}

/// One positional axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AxisSlot {
    pub index: u32,
    pub axis: PadAxis,
    /// The gilrs element that feeds it. Triggers are gilrs *buttons* with an
    /// analog value, so they have no `Axis` here; see [`trigger_axis`].
    pub source: Option<Axis>,
}

/// First index used for a control gilrs has no name for. Above every
/// positional index, with room to spare for the standard mapping to grow.
pub const EXTRA_CONTROL_BASE: u32 = 256;

pub const BUTTONS: &[ButtonSlot] = &[
    ButtonSlot { index: 0, position: PadButton::South, button: Button::South },
    ButtonSlot { index: 1, position: PadButton::East, button: Button::East },
    ButtonSlot { index: 2, position: PadButton::West, button: Button::West },
    ButtonSlot { index: 3, position: PadButton::North, button: Button::North },
    ButtonSlot { index: 4, position: PadButton::ShoulderLeft, button: Button::LeftTrigger },
    ButtonSlot { index: 5, position: PadButton::ShoulderRight, button: Button::RightTrigger },
    ButtonSlot { index: 6, position: PadButton::TriggerLeft, button: Button::LeftTrigger2 },
    ButtonSlot { index: 7, position: PadButton::TriggerRight, button: Button::RightTrigger2 },
    ButtonSlot { index: 8, position: PadButton::Select, button: Button::Select },
    ButtonSlot { index: 9, position: PadButton::Start, button: Button::Start },
    ButtonSlot { index: 10, position: PadButton::StickLeft, button: Button::LeftThumb },
    ButtonSlot { index: 11, position: PadButton::StickRight, button: Button::RightThumb },
    ButtonSlot { index: 12, position: PadButton::DpadUp, button: Button::DPadUp },
    ButtonSlot { index: 13, position: PadButton::DpadDown, button: Button::DPadDown },
    ButtonSlot { index: 14, position: PadButton::DpadLeft, button: Button::DPadLeft },
    ButtonSlot { index: 15, position: PadButton::DpadRight, button: Button::DPadRight },
    ButtonSlot { index: 16, position: PadButton::Guide, button: Button::Mode },
];

pub const AXES: &[AxisSlot] = &[
    AxisSlot { index: 0, axis: PadAxis::LeftX, source: Some(Axis::LeftStickX) },
    AxisSlot { index: 1, axis: PadAxis::LeftY, source: Some(Axis::LeftStickY) },
    AxisSlot { index: 2, axis: PadAxis::RightX, source: Some(Axis::RightStickX) },
    AxisSlot { index: 3, axis: PadAxis::RightY, source: Some(Axis::RightStickY) },
    AxisSlot { index: 4, axis: PadAxis::TriggerLeft, source: None },
    AxisSlot { index: 5, axis: PadAxis::TriggerRight, source: None },
];

/// The index for a control past the positional range.
///
/// Saturating rather than wrapping: a wrapped code would land in the
/// positional range and be named as a face button it is not.
pub fn extra_index(code: u32) -> u32 {
    EXTRA_CONTROL_BASE.saturating_add(code)
}

/// The index a gilrs button is reported at.
pub fn button_index(button: Button, code: u32) -> u32 {
    BUTTONS
        .iter()
        .find(|slot| slot.button == button)
        .map_or_else(|| extra_index(code), |slot| slot.index)
}

/// The index a gilrs axis is reported at, or `None` for the d-pad axes,
/// which gilrs also delivers as d-pad button presses and which would
/// otherwise arrive twice.
pub fn axis_index(axis: Axis, code: u32) -> Option<u32> {
    match axis {
        Axis::DPadX | Axis::DPadY => None,
        _ => Some(
            AXES.iter()
                .find(|slot| slot.source == Some(axis))
                .map_or_else(|| extra_index(code), |slot| slot.index),
        ),
    }
}

/// gilrs reports stick Y positive *up*; `emu_input`'s convention (and
/// libretro's) is positive *down*.
pub fn normalise_axis(axis: Axis, value: f32) -> f32 {
    match axis {
        Axis::LeftStickY | Axis::RightStickY => -value,
        _ => value,
    }
}

/// The analog axis an analog trigger's travel is also reported on.
pub fn trigger_axis(button: Button) -> Option<u32> {
    match button {
        Button::LeftTrigger2 => Some(4),
        Button::RightTrigger2 => Some(5),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_standard_layout_is_dense_and_below_the_extra_range() {
        for (i, slot) in BUTTONS.iter().enumerate() {
            assert_eq!(slot.index as usize, i);
            assert!(slot.index < EXTRA_CONTROL_BASE);
        }
        for (i, slot) in AXES.iter().enumerate() {
            assert_eq!(slot.index as usize, i);
        }
        assert_eq!(BUTTONS[0].position, PadButton::South);
        assert_eq!(BUTTONS[9].position, PadButton::Start);
        assert_eq!(AXES[4].axis, PadAxis::TriggerLeft);
    }

    #[test]
    fn unnamed_controls_land_past_the_base() {
        assert_eq!(button_index(Button::South, 999), 0);
        assert_eq!(button_index(Button::Unknown, 7), EXTRA_CONTROL_BASE + 7);
        assert_eq!(button_index(Button::C, 3), EXTRA_CONTROL_BASE + 3);
        assert_eq!(button_index(Button::Unknown, u32::MAX), u32::MAX);
        assert_eq!(axis_index(Axis::RightStickY, 0), Some(3));
        assert_eq!(axis_index(Axis::Unknown, 2), Some(EXTRA_CONTROL_BASE + 2));
        assert_eq!(axis_index(Axis::DPadX, 2), None);
    }

    #[test]
    fn stick_y_is_flipped_to_positive_down() {
        assert_eq!(normalise_axis(Axis::LeftStickY, 1.0), -1.0);
        assert_eq!(normalise_axis(Axis::LeftStickX, 1.0), 1.0);
        assert_eq!(normalise_axis(Axis::Unknown, -0.5), -0.5);
        assert_eq!(trigger_axis(Button::RightTrigger2), Some(5));
        assert_eq!(trigger_axis(Button::RightTrigger), None);
    }
}
