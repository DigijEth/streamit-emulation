//! Press-to-bind: turning "the user just actuated something" into a rule.
//!
//! The hard case is an axis that does not rest at centre. A pedal rests at
//! one end of its travel, so "moved away from zero" is true of it while
//! nobody is touching it, and a naive capture binds the brake the instant it
//! starts listening. [`CaptureListener`] therefore measures every axis from
//! where it was *resting when listening began*, and reports the travel it
//! saw — rest and extreme — so the rule built from it can put a threshold
//! above rest and leave the deadzone off an axis that has no centre.

use std::collections::BTreeMap;

use crate::backend::InputEvent;
use crate::binding::{AnalogAxis, AxisHalf, AxisTransform, Binding, Digital, HatDirection, RetroButton};
use crate::device::DeviceId;
use crate::state::DeviceState;

/// How an axis moved during a capture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxisTravel {
    pub axis: u32,
    /// Which way it moved from rest.
    pub half: AxisHalf,
    /// Where it was resting.
    pub rest: f32,
    /// The furthest point it reached.
    pub extreme: f32,
}

impl AxisTravel {
    /// Rest further than this from centre means the axis has no centre —
    /// a pedal, a throttle — and gets no deadzone.
    const CENTRED_REST: f32 = 0.5;

    /// Whether the axis rests at centre, like a stick.
    pub fn rests_at_centre(&self) -> bool {
        self.rest.abs() < Self::CENTRED_REST
    }

    /// The threshold an axis-as-button rule should fire at: halfway between
    /// where the axis rests and where the user pushed it, measured in the
    /// half's own travel. Never at or below rest, which would hold the
    /// button down while nobody touches anything.
    pub fn threshold(&self) -> f32 {
        let from = self.half.travel(self.rest);
        let to = self.half.travel(self.extreme).max(from);
        let mid = from + (to - from) / 2.0;
        // A reading at rest must never satisfy the threshold, so it sits
        // strictly above `from` even when the observed swing was tiny.
        mid.max(from + 0.05).clamp(0.05, 1.0)
    }

    /// The transform a freshly bound analog rule starts with.
    pub fn transform(&self) -> AxisTransform {
        if self.rests_at_centre() {
            AxisTransform::stick()
        } else {
            AxisTransform::direct()
        }
    }
}

/// A control a capture settled on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Control {
    Button(u32),
    Hat { hat: u32, direction: HatDirection },
    Axis(AxisTravel),
}

impl Control {
    /// The rule that makes this control press `button`. Always possible:
    /// an axis becomes an axis-to-button rule.
    pub fn to_button(&self, button: RetroButton) -> Binding {
        match *self {
            Control::Button(index) => Binding::Button {
                source: Digital::Button(index),
                button,
            },
            Control::Hat { hat, direction } => Binding::Button {
                source: Digital::Hat { hat, direction },
                button,
            },
            Control::Axis(travel) => Binding::AxisButton {
                axis: travel.axis,
                half: travel.half,
                threshold: travel.threshold(),
                button,
            },
        }
    }

    /// The rule that makes this control drive `target`, or `None` for a
    /// switch, which has no travel to give an analog axis.
    pub fn to_analog(&self, target: AnalogAxis) -> Option<Binding> {
        match *self {
            Control::Axis(travel) => Some(Binding::Axis {
                axis: travel.axis,
                target,
                transform: travel.transform(),
            }),
            Control::Button(_) | Control::Hat { .. } => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Tracked {
    rest: f32,
    /// Furthest distance from rest seen so far, signed.
    peak: f32,
}

/// Watches one device for the next control the user actuates.
#[derive(Clone, Debug)]
pub struct CaptureListener {
    device: DeviceId,
    state: DeviceState,
    axes: BTreeMap<u32, Tracked>,
}

impl CaptureListener {
    /// An axis must cover this fraction of the travel available to it
    /// before it counts as deliberately moved rather than brushed.
    const ARM_FRACTION: f32 = 0.5;
    /// …and is reported straight away once it covers this much.
    const FULL_FRACTION: f32 = 0.9;

    /// Starts listening on `device`, taking `baseline` as where its controls
    /// are resting now.
    pub fn new(device: DeviceId, baseline: &DeviceState) -> Self {
        let axes = baseline
            .reported_axes()
            .map(|(index, value)| (index, Tracked { rest: value, peak: 0.0 }))
            .collect();
        Self {
            device,
            state: baseline.clone(),
            axes,
        }
    }

    pub fn device(&self) -> DeviceId {
        self.device
    }

    /// Feeds one event; returns the control once one has clearly been
    /// actuated. Events for other devices are ignored.
    pub fn feed(&mut self, event: &InputEvent) -> Option<Control> {
        if event.device() != self.device {
            return None;
        }
        match *event {
            InputEvent::Button { index, pressed, .. } => {
                let was = self.state.button(index);
                self.state.set_button(index, pressed);
                (pressed && !was).then_some(Control::Button(index))
            }
            InputEvent::Hat { index, state, .. } => {
                let before = self.state.hat(index);
                self.state.set_hat(index, state);
                state
                    .newly_held(before)
                    .next()
                    .map(|direction| Control::Hat { hat: index, direction })
            }
            InputEvent::Axis { index, value, .. } => {
                self.state.set_axis(index, value);
                self.feed_axis(index, value)
            }
            InputEvent::Connected(_) | InputEvent::Disconnected(_) => None,
        }
    }

    fn feed_axis(&mut self, index: u32, value: f32) -> Option<Control> {
        if !value.is_finite() {
            return None;
        }
        // An axis nobody had touched when listening began has no measured
        // rest. Its first reading is close to where it was resting (motion
        // is continuous), and every real axis rests at centre or at one end,
        // so that reading is snapped to the nearest of the three.
        let tracked = self.axes.entry(index).or_insert_with(|| Tracked {
            rest: value.round().clamp(-1.0, 1.0),
            peak: 0.0,
        });
        let delta = value - tracked.rest;
        if delta.abs() > tracked.peak.abs() {
            tracked.peak = delta;
        }
        let peak = tracked.peak;
        let half = AxisHalf::of(peak);
        let available = match half {
            AxisHalf::Positive => 1.0 - tracked.rest,
            AxisHalf::Negative => 1.0 + tracked.rest,
        };
        if available <= f32::EPSILON {
            return None;
        }

        let reached_full = peak.abs() >= available * Self::FULL_FRACTION;
        // Armed and now coming back: the user pushed it as far as they meant
        // to and let go, so the peak is the extreme they intended.
        let armed = peak.abs() >= available * Self::ARM_FRACTION;
        let returning = AxisHalf::of(delta) != half || delta.abs() <= peak.abs() * 0.5;
        if reached_full || (armed && returning) {
            let travel = AxisTravel {
                axis: index,
                half,
                rest: tracked.rest,
                extreme: (tracked.rest + peak).clamp(-1.0, 1.0),
            };
            // Re-baselined, so a listener that is kept and re-armed does not
            // report the same push twice.
            self.axes.insert(index, Tracked { rest: value, peak: 0.0 });
            return Some(Control::Axis(travel));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEV: DeviceId = DeviceId(7);

    fn axis(index: u32, value: f32) -> InputEvent {
        InputEvent::Axis { device: DEV, index, value }
    }

    #[test]
    fn a_held_button_is_not_captured_but_a_new_press_is() {
        let mut baseline = DeviceState::new();
        baseline.set_button(2, true);
        let mut listener = CaptureListener::new(DEV, &baseline);
        let press = |index, pressed| InputEvent::Button { device: DEV, index, pressed };
        assert_eq!(listener.feed(&press(2, true)), None);
        assert_eq!(listener.feed(&press(3, false)), None);
        assert_eq!(
            listener.feed(&InputEvent::Button { device: DeviceId(8), index: 4, pressed: true }),
            None
        );
        assert_eq!(listener.feed(&press(4, true)), Some(Control::Button(4)));
    }

    #[test]
    fn a_pedal_is_measured_from_its_resting_end() {
        let mut baseline = DeviceState::new();
        baseline.set_axis(2, -1.0);
        let mut listener = CaptureListener::new(DEV, &baseline);
        assert_eq!(listener.feed(&axis(2, -0.9)), None);
        assert_eq!(listener.feed(&axis(2, 0.2)), None);
        let Some(Control::Axis(travel)) = listener.feed(&axis(2, 0.85)) else {
            panic!("a full press should settle");
        };
        assert_eq!(travel.half, AxisHalf::Positive);
        assert_eq!(travel.rest, -1.0);
        assert!(!travel.rests_at_centre());
        assert_eq!(travel.transform().deadzone, 0.0);
        let threshold = travel.threshold();
        assert!(threshold > AxisHalf::Positive.travel(-1.0) && threshold <= 1.0);
    }

    #[test]
    fn a_stick_pushed_halfway_and_released_settles_on_release() {
        let mut listener = CaptureListener::new(DEV, &DeviceState::new());
        assert_eq!(listener.feed(&axis(0, -0.05)), None); // first sight: rest snaps to 0
        assert_eq!(listener.feed(&axis(0, -0.6)), None);
        let Some(Control::Axis(travel)) = listener.feed(&axis(0, -0.2)) else {
            panic!("releasing an armed stick should settle");
        };
        assert_eq!(travel.half, AxisHalf::Negative);
        assert_eq!(travel.rest, 0.0);
        assert!((travel.extreme + 0.6).abs() < 1e-6);
        assert!(travel.transform().deadzone > 0.0);
        assert!((travel.threshold() - 0.3).abs() < 1e-6);
    }

    #[test]
    fn a_hat_edge_is_captured_with_its_direction() {
        let mut listener = CaptureListener::new(DEV, &DeviceState::new());
        let state = crate::HatState::CENTERED.with(HatDirection::Down, true);
        assert_eq!(
            listener.feed(&InputEvent::Hat { device: DEV, index: 1, state }),
            Some(Control::Hat { hat: 1, direction: HatDirection::Down })
        );
    }

    #[test]
    fn controls_become_rules() {
        assert_eq!(
            Control::Button(5).to_button(RetroButton::A),
            Binding::Button { source: Digital::Button(5), button: RetroButton::A }
        );
        assert_eq!(Control::Button(5).to_analog(AnalogAxis::LeftX), None);
        let travel = AxisTravel { axis: 300, half: AxisHalf::Positive, rest: -1.0, extreme: 1.0 };
        let Binding::AxisButton { threshold, .. } = Control::Axis(travel).to_button(RetroButton::R2) else {
            panic!()
        };
        assert!(threshold > 0.05);
        assert!(matches!(
            Control::Axis(travel).to_analog(AnalogAxis::RightY),
            Some(Binding::Axis { axis: 300, transform, .. }) if transform.deadzone == 0.0
        ));
    }
}
