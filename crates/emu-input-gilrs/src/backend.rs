//! [`GilrsBackend`]: gilrs events in, `emu_input` events out.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use emu_input::{
    BackendError, DeviceCapabilities, DeviceClass, DeviceId, DeviceIdentity, DeviceInfo,
    GamepadProfile, InputBackend, InputEvent, PadFamily, Rumble,
};
use gilrs::ff::{BaseEffect, BaseEffectType, EffectBuilder, Repeat, Replay, Ticks};
use gilrs::{EventType, Gamepad, GamepadId, Gilrs, MappingSource};

use crate::layout::{self, AXES, BUTTONS};

/// Product-string fragments that mark a device as something other than a
/// gamepad even when the SDL database maps it like one.
///
/// Many wheels and flight sticks ship an SDL mapping that squeezes them into
/// the gamepad layout — a wheel's rim becomes the left stick, its pedals the
/// triggers. Auto-binding that would be playable in the narrowest sense and
/// wrong in every way a driver cares about (no separate clutch, a brake
/// that is also a trigger click), so such devices are demoted to generic and
/// bound by the user. ("joystick" is deliberately absent: half the cheap
/// pads on sale call themselves "USB Joystick".) Their controls still arrive
/// at the positional indices the mapping gives them, which is fine: the
/// user binds whatever moves.
const NOT_A_GAMEPAD: &[&str] = &[
    "wheel", "racing", "pedal", "shifter", "hotas", "throttle", "flight", "rudder", "yoke",
    "button box", "t.16000", "x52", "x56",
];

/// Classifies a device from what gilrs knows about it.
pub fn classify(name: &str, mapping: MappingSource) -> DeviceClass {
    let lower = name.to_ascii_lowercase();
    if mapping == MappingSource::None || NOT_A_GAMEPAD.iter().any(|word| lower.contains(word)) {
        DeviceClass::Generic
    } else {
        DeviceClass::Gamepad
    }
}

/// The positional layout every mapped gamepad gets on this backend.
fn standard_profile(family: PadFamily) -> GamepadProfile {
    let profile = BUTTONS
        .iter()
        .fold(GamepadProfile::new(family), |p, slot| p.with_button(slot.index, slot.position));
    AXES.iter().fold(profile, |p, slot| p.with_axis(slot.index, slot.axis))
}

fn device_id(id: GamepadId) -> DeviceId {
    DeviceId(usize::from(id) as u64)
}

#[derive(Debug)]
struct Tracked {
    gamepad: GamepadId,
    info: DeviceInfo,
    /// Every control index that has reported. For a gamepad this starts as
    /// the whole positional layout; for a generic device it starts empty.
    buttons: BTreeSet<u32>,
    axes: BTreeSet<u32>,
    complete: bool,
}

impl Tracked {
    fn new(gamepad: &Gamepad<'_>) -> Self {
        let name = gamepad.name().to_string();
        let mut identity = DeviceIdentity::new(name.clone());
        if let (Some(vendor), Some(product)) = (gamepad.vendor_id(), gamepad.product_id()) {
            identity = identity.with_usb_ids(vendor, product);
        } else {
            // gilrs's UUID is SDL-GUID-shaped and stable per model, which is
            // exactly what a key needs when there are no USB ids.
            let guid: String = gamepad.uuid().iter().map(|b| format!("{b:02x}")).collect();
            if guid.bytes().any(|b| b != b'0') {
                identity = identity.with_guid(guid);
            }
        }

        let class = classify(&name, gamepad.mapping_source());
        let complete = class == DeviceClass::Gamepad;
        let (profile, buttons, axes) = if complete {
            (
                Some(standard_profile(PadFamily::from_name(&name))),
                BUTTONS.iter().map(|s| s.index).collect(),
                AXES.iter().map(|s| s.index).collect(),
            )
        } else {
            (None, BTreeSet::new(), BTreeSet::new())
        };
        let info = DeviceInfo {
            id: device_id(gamepad.id()),
            identity,
            capabilities: DeviceCapabilities {
                class,
                buttons: buttons.len() as u32,
                axes: axes.len() as u32,
                // gilrs folds every hat into the d-pad.
                hats: 0,
                force_feedback: gamepad.is_ff_supported(),
            },
            profile,
        };
        Self {
            gamepad: gamepad.id(),
            info,
            buttons,
            axes,
            complete,
        }
    }

    fn saw_button(&mut self, index: u32) {
        if self.buttons.insert(index) {
            self.info.capabilities.buttons = self.buttons.len() as u32;
        }
    }

    fn saw_axis(&mut self, index: u32) {
        if self.axes.insert(index) {
            self.info.capabilities.axes = self.axes.len() as u32;
        }
    }
}

/// The gilrs input backend.
///
/// Not `Send`: gilrs's context is tied to the thread that created it on
/// some platforms, so the backend lives where it was opened.
pub struct GilrsBackend {
    gilrs: Gilrs,
    devices: BTreeMap<DeviceId, Tracked>,
    /// The running effect per device. Dropping a gilrs `Effect` stops it,
    /// so replacing an entry is also how an effect is cancelled.
    effects: HashMap<DeviceId, gilrs::ff::Effect>,
}

impl std::fmt::Debug for GilrsBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GilrsBackend")
            .field("devices", &self.devices)
            .finish_non_exhaustive()
    }
}

impl GilrsBackend {
    /// Opens gilrs and records the devices already connected.
    ///
    /// Those devices are *not* announced as [`InputEvent::Connected`] later —
    /// gilrs replays connection events for them on some platforms, and a
    /// consumer that reads [`InputBackend::devices`] first would otherwise
    /// see each one twice.
    pub fn new() -> Result<Self, BackendError> {
        let gilrs = Gilrs::new().map_err(|error| match error {
            gilrs::Error::NotImplemented(_) => {
                BackendError::Unavailable("gilrs does not support this platform".to_string())
            }
            other => BackendError::Unavailable(other.to_string()),
        })?;
        let mut backend = Self {
            gilrs,
            devices: BTreeMap::new(),
            effects: HashMap::new(),
        };
        let initial: Vec<GamepadId> = backend.gilrs.gamepads().map(|(id, _)| id).collect();
        for id in initial {
            backend.track(id);
        }
        Ok(backend)
    }

    fn track(&mut self, id: GamepadId) -> Option<DeviceInfo> {
        let gamepad = self.gilrs.connected_gamepad(id)?;
        let tracked = Tracked::new(&gamepad);
        let info = tracked.info.clone();
        if !tracked.complete {
            tracing::info!(
                device = %info.identity.name,
                "gilrs cannot enumerate this device's controls; its axis and button counts are a lower bound that grows as controls are used"
            );
        }
        self.devices.insert(info.id, tracked);
        Some(info)
    }

    fn translate(&mut self, id: GamepadId, event: EventType, out: &mut Vec<InputEvent>) {
        let device = device_id(id);
        match event {
            EventType::Connected => {
                if !self.devices.contains_key(&device) {
                    if let Some(info) = self.track(id) {
                        out.push(InputEvent::Connected(info));
                    }
                }
                return;
            }
            EventType::Disconnected => {
                self.effects.remove(&device);
                if self.devices.remove(&device).is_some() {
                    out.push(InputEvent::Disconnected(device));
                }
                return;
            }
            _ => {}
        }

        let Some(tracked) = self.devices.get_mut(&device) else {
            // An event for a device gilrs has not announced yet; its
            // `Connected` is still queued and will pick up the state.
            return;
        };
        match event {
            EventType::ButtonPressed(button, code) | EventType::ButtonReleased(button, code) => {
                let index = layout::button_index(button, code.into_u32());
                tracked.saw_button(index);
                out.push(InputEvent::Button {
                    device,
                    index,
                    pressed: matches!(event, EventType::ButtonPressed(..)),
                });
            }
            // Analog triggers: gilrs reports them as buttons with a value.
            // The travel goes out on the trigger's axis; the press itself
            // already arrives as ButtonPressed/Released.
            EventType::ButtonChanged(button, value, _) => {
                if let Some(index) = layout::trigger_axis(button) {
                    tracked.saw_axis(index);
                    out.push(InputEvent::Axis { device, index, value });
                }
            }
            EventType::AxisChanged(axis, value, code) => {
                if let Some(index) = layout::axis_index(axis, code.into_u32()) {
                    tracked.saw_axis(index);
                    out.push(InputEvent::Axis {
                        device,
                        index,
                        value: layout::normalise_axis(axis, value),
                    });
                }
            }
            _ => {}
        }
    }
}

fn ff_error(error: gilrs::ff::Error) -> BackendError {
    match error {
        gilrs::ff::Error::FfNotSupported(_) => BackendError::NoForceFeedback,
        gilrs::ff::Error::Disconnected(_) => BackendError::DeviceGone,
        other => BackendError::Backend(other.to_string()),
    }
}

impl InputBackend for GilrsBackend {
    fn name(&self) -> &'static str {
        "gilrs"
    }

    fn devices(&self) -> Vec<DeviceInfo> {
        self.devices.values().map(|t| t.info.clone()).collect()
    }

    fn poll(&mut self, events: &mut Vec<InputEvent>) -> Result<(), BackendError> {
        while let Some(gilrs::Event { id, event, .. }) = self.gilrs.next_event() {
            self.translate(id, event, events);
        }
        // Advances gilrs's state counter; without it `Gamepad::state`
        // change tracking (used by its own filters) goes stale.
        self.gilrs.inc();
        Ok(())
    }

    fn set_force_feedback(&mut self, device: DeviceId, rumble: Rumble) -> Result<(), BackendError> {
        let gamepad_id = self.devices.get(&device).ok_or(BackendError::DeviceGone)?.gamepad;
        let gamepad = self
            .gilrs
            .connected_gamepad(gamepad_id)
            .ok_or(BackendError::DeviceGone)?;
        if !gamepad.is_ff_supported() {
            return Err(BackendError::NoForceFeedback);
        }
        // Replacing: dropping the old effect stops it.
        self.effects.remove(&device);
        if rumble.is_off() {
            return Ok(());
        }

        let (strong, weak) = rumble.as_u16();
        // A zero-length replay would make gilrs divide by zero when it
        // wraps the effect's clock, so the shortest effect is 1 ms.
        let (play_for, repeat) = match rumble.duration_ms {
            Some(ms) => (Ticks::from_ms(ms.max(1)), Repeat::For(Ticks::from_ms(ms.max(1)))),
            None => (Ticks::from_ms(1000), Repeat::Infinitely),
        };
        let scheduling = Replay {
            after: Ticks::from_ms(0),
            play_for,
            with_delay: Ticks::from_ms(0),
        };
        let effect = EffectBuilder::new()
            .add_effect(BaseEffect {
                kind: BaseEffectType::Strong { magnitude: strong },
                scheduling,
                ..BaseEffect::default()
            })
            .add_effect(BaseEffect {
                kind: BaseEffectType::Weak { magnitude: weak },
                scheduling,
                ..BaseEffect::default()
            })
            .gamepads(&[gamepad_id])
            .repeat(repeat)
            .finish(&mut self.gilrs)
            .map_err(ff_error)?;
        effect.play().map_err(ff_error)?;
        self.effects.insert(device, effect);
        Ok(())
    }

    fn stop_all_force_feedback(&mut self) -> Result<(), BackendError> {
        let mut first_error = None;
        for (_, effect) in self.effects.drain() {
            if let Err(error) = effect.stop() {
                first_error.get_or_insert(ff_error(error));
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    fn enumeration_is_complete(&self, device: DeviceId) -> Option<bool> {
        self.devices.get(&device).map(|t| t.complete)
    }

    fn observed_buttons(&self, device: DeviceId) -> Vec<u32> {
        self.devices
            .get(&device)
            .map(|t| t.buttons.iter().copied().collect())
            .unwrap_or_default()
    }

    fn observed_axes(&self, device: DeviceId) -> Vec<u32> {
        self.devices
            .get(&device)
            .map(|t| t.axes.iter().copied().collect())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapped_pads_are_gamepads_and_everything_else_is_generic() {
        assert_eq!(classify("Xbox Wireless Controller", MappingSource::SdlMappings), DeviceClass::Gamepad);
        assert_eq!(classify("DualSense Wireless Controller", MappingSource::Driver), DeviceClass::Gamepad);
        assert_eq!(classify("Xbox Wireless Controller", MappingSource::None), DeviceClass::Generic);
        assert_eq!(
            classify("G29 Driving Force Racing Wheel", MappingSource::SdlMappings),
            DeviceClass::Generic,
            "a wheel with a gamepad mapping is still a wheel"
        );
        assert_eq!(classify("Saitek X52 Flight Control System", MappingSource::SdlMappings), DeviceClass::Generic);
    }

    #[test]
    fn the_standard_profile_names_every_slot() {
        let profile = standard_profile(PadFamily::Xbox);
        assert_eq!(profile.buttons.len(), BUTTONS.len());
        assert_eq!(profile.axes.len(), AXES.len());
        assert_eq!(profile.position_of(0), Some(emu_input::PadButton::South));
        assert_eq!(profile.family, PadFamily::Xbox);
    }

    /// Opening the backend must not fail on a machine with no pads, and
    /// whatever is connected must be reported with a consistent identity.
    /// Skipped quietly where the platform has no gilrs support.
    #[test]
    fn opening_the_backend_enumerates_consistently() {
        let Ok(mut backend) = GilrsBackend::new() else {
            return;
        };
        let mut events = Vec::new();
        backend.poll(&mut events).unwrap();
        for info in backend.devices() {
            assert!(backend.enumeration_is_complete(info.id).is_some());
            assert_eq!(info.capabilities.hats, 0);
        }
        assert!(matches!(
            backend.set_force_feedback(DeviceId(u64::MAX), Rumble::new(1.0, 1.0)),
            Err(BackendError::DeviceGone)
        ));
        backend.stop_all_force_feedback().unwrap();
    }
}
