//! The seam between this crate and a platform input library.
//!
//! A backend (gilrs, SDL2, …) turns whatever its library reports into
//! [`InputEvent`]s in this crate's vocabulary — positional indices for
//! gamepads, the hardware's own numbering for everything else, axes in
//! `-1.0..=1.0` with Y positive down — so that everything above it, the
//! router and a settings screen alike, is backend-agnostic.

use crate::device::{DeviceId, DeviceInfo};
use crate::state::HatState;

/// One thing that happened on one device.
#[derive(Clone, Debug, PartialEq)]
pub enum InputEvent {
    /// A device appeared *after* the backend was opened. Devices present at
    /// open time are read from [`InputBackend::devices`] instead, so a
    /// consumer never sees a device twice.
    Connected(DeviceInfo),
    Disconnected(DeviceId),
    Button {
        device: DeviceId,
        index: u32,
        pressed: bool,
    },
    Axis {
        device: DeviceId,
        index: u32,
        value: f32,
    },
    Hat {
        device: DeviceId,
        index: u32,
        state: HatState,
    },
}

impl InputEvent {
    /// The device this event concerns.
    pub fn device(&self) -> DeviceId {
        match self {
            InputEvent::Connected(info) => info.id,
            InputEvent::Disconnected(id) => *id,
            InputEvent::Button { device, .. }
            | InputEvent::Axis { device, .. }
            | InputEvent::Hat { device, .. } => *device,
        }
    }
}

/// Why a backend call failed.
#[derive(Debug, thiserror::Error)]
pub enum BackendError {
    /// The device disconnected between being listed and being used.
    #[error("the device is no longer connected")]
    DeviceGone,
    /// The device has no motor this backend can reach.
    #[error("this device has no force feedback")]
    NoForceFeedback,
    /// The platform library could not be opened at all.
    #[error("input backend is unavailable: {0}")]
    Unavailable(String),
    /// Anything else the platform library reported.
    #[error("input backend: {0}")]
    Backend(String),
}

/// A vibration command: two motor strengths and how long to run.
///
/// The two-motor model is what every pad since the DualShock has: a heavy
/// low-frequency motor (`strong`) and a light high-frequency one (`weak`).
/// libretro's rumble interface uses the same split.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rumble {
    /// `0.0..=1.0`.
    pub strong: f32,
    /// `0.0..=1.0`.
    pub weak: f32,
    /// `None` runs until replaced or stopped. Bounded effects are preferred
    /// wherever there is no game loop to stop them: an open-ended effect on
    /// a pad nobody is holding buzzes until the battery dies.
    pub duration_ms: Option<u32>,
}

impl Rumble {
    /// Strengths are clamped to `0.0..=1.0`; NaN reads as off.
    pub fn new(strong: f32, weak: f32) -> Self {
        let clamp = |v: f32| if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
        Self {
            strong: clamp(strong),
            weak: clamp(weak),
            duration_ms: None,
        }
    }

    pub fn off() -> Self {
        Self::default()
    }

    pub fn for_ms(mut self, ms: u32) -> Self {
        self.duration_ms = Some(ms);
        self
    }

    pub fn is_off(&self) -> bool {
        self.strong == 0.0 && self.weak == 0.0
    }

    /// From libretro's `retro_set_rumble_state` units (`0..=0xffff`).
    pub fn from_retro(strong: u16, weak: u16) -> Self {
        Self::new(
            f32::from(strong) / f32::from(u16::MAX),
            f32::from(weak) / f32::from(u16::MAX),
        )
    }

    /// The strengths as 8-bit motor values, which is what HID pads take.
    pub fn as_u8(&self) -> (u8, u8) {
        let to = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        (to(self.strong), to(self.weak))
    }

    /// The strengths as 16-bit magnitudes, which is what most platform
    /// force-feedback APIs take.
    pub fn as_u16(&self) -> (u16, u16) {
        let to = |v: f32| (v.clamp(0.0, 1.0) * f32::from(u16::MAX)).round() as u16;
        (to(self.strong), to(self.weak))
    }
}

/// A platform input library, seen through this crate's vocabulary.
pub trait InputBackend {
    /// A short name for logs and settings screens.
    fn name(&self) -> &'static str;

    /// Every device connected right now.
    fn devices(&self) -> Vec<DeviceInfo>;

    /// Appends every event since the last poll to `events`.
    ///
    /// Contract: events appended before an error are real and must still be
    /// applied by the caller. An `Err` means the backend itself has failed,
    /// not that the batch is void.
    fn poll(&mut self, events: &mut Vec<InputEvent>) -> Result<(), BackendError>;

    /// Starts — or, for [`Rumble::off`], stops — vibration on one device,
    /// replacing whatever it was doing.
    fn set_force_feedback(&mut self, device: DeviceId, rumble: Rumble) -> Result<(), BackendError>;

    /// Silences every motor this backend started.
    fn stop_all_force_feedback(&mut self) -> Result<(), BackendError>;

    /// Whether the device's control counts are the whole story, or just
    /// the controls seen so far. `None` if the device is not connected.
    ///
    /// The default is right for any backend that reports a device's full
    /// element list up front.
    fn enumeration_is_complete(&self, device: DeviceId) -> Option<bool> {
        self.devices()
            .iter()
            .any(|info| info.id == device)
            .then_some(true)
    }

    /// The button indices known to exist on a device, ascending. Empty if
    /// it is not connected.
    fn observed_buttons(&self, device: DeviceId) -> Vec<u32> {
        self.devices()
            .into_iter()
            .find(|info| info.id == device)
            .map(|info| match info.profile {
                Some(profile) => profile.buttons.keys().copied().collect(),
                None => (0..info.capabilities.buttons).collect(),
            })
            .unwrap_or_default()
    }

    /// The axis indices known to exist on a device, ascending.
    fn observed_axes(&self, device: DeviceId) -> Vec<u32> {
        self.devices()
            .into_iter()
            .find(|info| info.id == device)
            .map(|info| match info.profile {
                Some(profile) => profile.axes.keys().copied().collect(),
                None => (0..info.capabilities.axes).collect(),
            })
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rumble_strengths_are_clamped_and_converted() {
        let rumble = Rumble::new(1.5, f32::NAN).for_ms(600);
        assert_eq!(rumble.strong, 1.0);
        assert_eq!(rumble.weak, 0.0);
        assert_eq!(rumble.duration_ms, Some(600));
        assert_eq!(rumble.as_u8(), (255, 0));
        assert_eq!(Rumble::from_retro(0xffff, 0x8000).as_u16().0, 0xffff);
        assert!(Rumble::off().is_off());
    }

    #[test]
    fn errors_read_as_sentences() {
        assert_eq!(BackendError::DeviceGone.to_string(), "the device is no longer connected");
        assert_eq!(
            BackendError::Unavailable("no driver".into()).to_string(),
            "input backend is unavailable: no driver"
        );
    }
}
