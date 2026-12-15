//! The last reading of every control on one device.

use std::collections::BTreeMap;

use crate::binding::HatDirection;

/// Which directions of a hat switch are held. Diagonals hold two.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct HatState {
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
}

impl HatState {
    pub const CENTERED: HatState = HatState {
        up: false,
        down: false,
        left: false,
        right: false,
    };

    pub fn is_centered(self) -> bool {
        self == Self::CENTERED
    }

    pub fn contains(self, direction: HatDirection) -> bool {
        match direction {
            HatDirection::Up => self.up,
            HatDirection::Down => self.down,
            HatDirection::Left => self.left,
            HatDirection::Right => self.right,
        }
    }

    pub fn with(mut self, direction: HatDirection, held: bool) -> Self {
        match direction {
            HatDirection::Up => self.up = held,
            HatDirection::Down => self.down = held,
            HatDirection::Left => self.left = held,
            HatDirection::Right => self.right = held,
        }
        self
    }

    /// Directions held now that were not held in `before` — the edges a
    /// press-to-bind capture cares about.
    pub fn newly_held(self, before: HatState) -> impl Iterator<Item = HatDirection> {
        HatDirection::ALL
            .into_iter()
            .filter(move |d| self.contains(*d) && !before.contains(*d))
    }
}

/// Every control's last reading on one device.
///
/// A control that has never reported is *absent*, not zero. Those are
/// different facts: a pedal resting at `-1.0` and a pedal nobody has
/// touched yet must not look alike, or a capture would measure movement
/// from the wrong place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeviceState {
    buttons: BTreeMap<u32, bool>,
    axes: BTreeMap<u32, f32>,
    hats: BTreeMap<u32, HatState>,
}

impl DeviceState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_button(&mut self, index: u32, pressed: bool) {
        self.buttons.insert(index, pressed);
    }

    pub fn set_axis(&mut self, index: u32, value: f32) {
        self.axes.insert(index, value);
    }

    pub fn set_hat(&mut self, index: u32, state: HatState) {
        self.hats.insert(index, state);
    }

    /// Whether a button is held. Never-reported reads as released.
    pub fn button(&self, index: u32) -> bool {
        self.buttons.get(&index).copied().unwrap_or(false)
    }

    /// The last reading of an axis, or `None` if it has never reported.
    pub fn axis(&self, index: u32) -> Option<f32> {
        self.axes.get(&index).copied()
    }

    /// A hat's last state. Never-reported reads as centred.
    pub fn hat(&self, index: u32) -> HatState {
        self.hats.get(&index).copied().unwrap_or_default()
    }

    /// Every axis that has reported, with its last value, in index order.
    pub fn reported_axes(&self) -> impl Iterator<Item = (u32, f32)> + '_ {
        self.axes.iter().map(|(index, value)| (*index, *value))
    }

    pub fn reported_buttons(&self) -> impl Iterator<Item = (u32, bool)> + '_ {
        self.buttons.iter().map(|(index, value)| (*index, *value))
    }

    /// Forgets everything — for when a device reconnects and its old
    /// readings no longer describe it.
    pub fn clear(&mut self) {
        self.buttons.clear();
        self.axes.clear();
        self.hats.clear();
    }

    /// Applies one event's reading, if the event is a control reading.
    pub fn apply(&mut self, event: &crate::InputEvent) {
        match *event {
            crate::InputEvent::Button { index, pressed, .. } => self.set_button(index, pressed),
            crate::InputEvent::Axis { index, value, .. } => self.set_axis(index, value),
            crate::InputEvent::Hat { index, state, .. } => self.set_hat(index, state),
            crate::InputEvent::Connected(_) | crate::InputEvent::Disconnected(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_untouched_axis_is_absent_not_zero() {
        let mut state = DeviceState::new();
        assert_eq!(state.axis(0), None);
        state.set_axis(3, -1.0);
        state.set_axis(1, 0.25);
        assert_eq!(state.reported_axes().collect::<Vec<_>>(), [(1, 0.25), (3, -1.0)]);
        assert!(!state.button(7));
    }

    #[test]
    fn hat_edges_are_only_the_new_directions() {
        let before = HatState::CENTERED.with(HatDirection::Up, true);
        let now = before.with(HatDirection::Right, true);
        assert_eq!(now.newly_held(before).collect::<Vec<_>>(), [HatDirection::Right]);
        assert!(HatState::default().is_centered());
    }
}
