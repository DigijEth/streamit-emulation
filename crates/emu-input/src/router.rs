//! The RetroPad router: devices in, one RetroPad per player port out.
//!
//! The router is the part of the emulator that turns "these devices are
//! connected and this is the binding file" into what a core asks for in
//! `retro_input_state`. Its rules, in order:
//!
//! 1. A device's rules come from the binding file — the running game's
//!    override for that device if there is one, the global entry otherwise.
//! 2. A device with no entry at all is bound automatically **if** it is a
//!    gamepad, from its physical layout ([`auto_bindings`]). That is the
//!    plug-and-play promise: an ordinary pad works with nothing configured.
//!    A generic device with no entry drives nothing and takes no port.
//! 3. A device whose entry pins a port gets that port, shared or not — a
//!    wheel and its pedals are two devices driving one player.
//! 4. Anything else takes the port it had last time this session if that is
//!    free, or the first port with nothing on it. So a pad that drops off
//!    Bluetooth and comes back is still player 2.

use std::collections::BTreeMap;
use std::ffi::c_uint;

use crate::backend::InputEvent;
use crate::binding::{AnalogAxis, AxisHalf, AxisTransform, Binding, BindingConfig, Digital, HatDirection, RetroButton};
use crate::device::{DeviceId, DeviceInfo, DeviceKey, GamepadProfile, PadAxis};
use crate::state::DeviceState;

/// How many player ports the router drives. Eight covers every multitap a
/// libretro core emulates for a home console.
pub const MAX_PLAYERS: usize = 8;

/// `RETRO_DEVICE_ID_JOYPAD_MASK`: asks for every button at once as a
/// bitmask, which modern cores prefer over sixteen separate calls.
pub const RETRO_DEVICE_ID_JOYPAD_MASK: c_uint = 256;
/// `RETRO_DEVICE_INDEX_ANALOG_BUTTON`: asks for a button's analog pressure.
pub const RETRO_DEVICE_INDEX_ANALOG_BUTTON: c_uint = 2;
/// Device-type subclasses live above this mask.
const RETRO_DEVICE_TYPE_MASK: c_uint = 0xff;

/// The rules an ordinary gamepad gets with no configuration.
///
/// Positional: the south button becomes the RetroPad's B, the east button
/// its A, exactly as the SNES-shaped RetroPad lays them out. Analog
/// triggers feed L2/R2 past half travel as well as by their digital click,
/// because many pads report only one of the two.
pub fn auto_bindings(profile: &GamepadProfile) -> Vec<Binding> {
    let mut rules = Vec::new();
    for (&index, &position) in &profile.buttons {
        if let Some(button) = position.retro_button() {
            rules.push(Binding::Button {
                source: Digital::Button(index),
                button,
            });
        }
    }
    for (&index, &axis) in &profile.axes {
        let rule = match axis {
            PadAxis::LeftX => analog(index, AnalogAxis::LeftX),
            PadAxis::LeftY => analog(index, AnalogAxis::LeftY),
            PadAxis::RightX => analog(index, AnalogAxis::RightX),
            PadAxis::RightY => analog(index, AnalogAxis::RightY),
            PadAxis::TriggerLeft => trigger(index, RetroButton::L2),
            PadAxis::TriggerRight => trigger(index, RetroButton::R2),
        };
        rules.push(rule);
    }
    // Hats are not auto-bound: a backend that knows a pad's layout reports
    // its d-pad as the four `Dpad*` positions above, and a hat on a generic
    // device means whatever its user says it means.
    rules
}

fn analog(axis: u32, target: AnalogAxis) -> Binding {
    Binding::Axis {
        axis,
        target,
        transform: AxisTransform::stick(),
    }
}

fn trigger(axis: u32, button: RetroButton) -> Binding {
    Binding::AxisButton {
        axis,
        half: AxisHalf::Positive,
        threshold: 0.5,
        button,
    }
}

/// One player's RetroPad, evaluated.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RetroPadState {
    /// One bit per [`RetroButton::id`].
    pub buttons: u16,
    /// Indexed in [`AnalogAxis::ALL`] order, libretro units.
    pub analog: [i16; 4],
    /// Analog pressure per button, `0..=0x7fff`, in [`RetroButton::ALL`]
    /// order — for cores that read `RETRO_DEVICE_INDEX_ANALOG_BUTTON`.
    pub pressure: [i16; 16],
}

impl RetroPadState {
    pub fn pressed(&self, button: RetroButton) -> bool {
        self.buttons & button.mask() != 0
    }

    pub fn analog(&self, axis: AnalogAxis) -> i16 {
        self.analog[axis as usize]
    }
}

fn to_retro(value: f32) -> i16 {
    (value.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

#[derive(Clone, Debug)]
struct Seated {
    info: DeviceInfo,
    state: DeviceState,
    rules: Vec<Binding>,
    pinned: Option<u32>,
    port: Option<u32>,
}

/// Routes device input onto player ports.
#[derive(Clone, Debug, Default)]
pub struct Router {
    config: BindingConfig,
    game: Option<String>,
    devices: BTreeMap<DeviceId, Seated>,
    /// The port each device model last had, so a replug gets it back.
    remembered: BTreeMap<DeviceKey, u32>,
}

impl Router {
    pub fn new(config: BindingConfig) -> Self {
        Self {
            config,
            ..Self::default()
        }
    }

    pub fn config(&self) -> &BindingConfig {
        &self.config
    }

    /// Replaces the binding file and re-derives every device's rules.
    pub fn set_config(&mut self, config: BindingConfig) {
        self.config = config;
        self.reseat();
    }

    /// Selects which game's overrides apply.
    pub fn set_game(&mut self, game: Option<String>) {
        self.game = game;
        self.reseat();
    }

    /// Applies one backend event.
    pub fn handle(&mut self, event: &InputEvent) {
        match event {
            InputEvent::Connected(info) => self.connect(info.clone()),
            InputEvent::Disconnected(id) => self.disconnect(*id),
            other => {
                if let Some(seated) = self.devices.get_mut(&other.device()) {
                    seated.state.apply(other);
                }
            }
        }
    }

    /// Adds a device — one already present when the backend opened, or one
    /// announced by [`InputEvent::Connected`].
    pub fn connect(&mut self, info: DeviceInfo) {
        let id = info.id;
        let (rules, pinned) = self.rules_for(&info);
        let seated = Seated {
            info,
            state: DeviceState::new(),
            rules,
            pinned,
            port: None,
        };
        self.devices.insert(id, seated);
        self.seat(id);
    }

    pub fn disconnect(&mut self, id: DeviceId) {
        if let Some(seated) = self.devices.remove(&id) {
            tracing::debug!(device = %id, key = %seated.info.key(), port = ?seated.port, "device left");
        }
    }

    /// The port a device drives, if any.
    pub fn port_of(&self, id: DeviceId) -> Option<u32> {
        self.devices.get(&id).and_then(|seated| seated.port)
    }

    /// Every device driving a port — for routing a core's rumble back out.
    pub fn devices_on(&self, port: u32) -> Vec<DeviceId> {
        self.devices
            .iter()
            .filter(|(_, seated)| seated.port == Some(port))
            .map(|(id, _)| *id)
            .collect()
    }

    fn rules_for(&self, info: &DeviceInfo) -> (Vec<Binding>, Option<u32>) {
        match self.config.device_for(self.game.as_deref(), &info.key()) {
            Some(entry) => (
                entry.bindings.clone(),
                entry.port.filter(|port| (*port as usize) < MAX_PLAYERS),
            ),
            None => match (&info.profile, info.capabilities.class.is_auto_bindable()) {
                (Some(profile), true) => (auto_bindings(profile), None),
                _ => (Vec::new(), None),
            },
        }
    }

    fn seat(&mut self, id: DeviceId) {
        let Some(seated) = self.devices.get(&id) else {
            return;
        };
        if seated.rules.is_empty() {
            return;
        }
        let key = seated.info.key();
        let port = match seated.pinned {
            Some(port) => Some(port),
            None => {
                let taken = |port: u32| {
                    self.devices
                        .iter()
                        .any(|(other, s)| *other != id && s.port == Some(port))
                };
                self.remembered
                    .get(&key)
                    .copied()
                    .filter(|port| !taken(*port))
                    .or_else(|| (0..MAX_PLAYERS as u32).find(|port| !taken(*port)))
            }
        };
        match port {
            Some(port) => {
                self.remembered.insert(key, port);
                tracing::debug!(device = %id, port, "device seated");
            }
            None => tracing::warn!(device = %id, "every player port is taken; device left unseated"),
        }
        if let Some(seated) = self.devices.get_mut(&id) {
            seated.port = port;
        }
    }

    fn reseat(&mut self) {
        let ids: Vec<DeviceId> = self.devices.keys().copied().collect();
        // Rules first, for everyone, so the seating pass sees final rules.
        for id in &ids {
            let (rules, pinned) = self.rules_for(&self.devices[id].info);
            let seated = self.devices.get_mut(id).expect("listed above");
            seated.rules = rules;
            seated.pinned = pinned;
            seated.port = None;
        }
        for id in ids {
            self.seat(id);
        }
    }

    /// Evaluates one player's RetroPad from every device on that port.
    ///
    /// Buttons are OR'ed across devices and rules. For an analog axis the
    /// strongest deflection wins, so a wheel and a pad on one port do not
    /// cancel each other out. An axis that has never reported contributes
    /// nothing rather than a zero — a pedal resting at `-1.0` is not "half
    /// pressed" just because no event has arrived yet.
    pub fn pad(&self, port: u32) -> RetroPadState {
        let mut pad = RetroPadState::default();
        let mut analog = [0.0f32; 4];
        let mut pressure = [0.0f32; 16];
        for seated in self.devices.values().filter(|s| s.port == Some(port)) {
            let state = &seated.state;
            for rule in &seated.rules {
                match rule {
                    Binding::Button { source, button } => {
                        let held = match *source {
                            Digital::Button(index) => state.button(index),
                            Digital::Hat { hat, direction } => state.hat(hat).contains(direction),
                        };
                        if held {
                            pressure[button.id() as usize] = 1.0;
                        }
                    }
                    Binding::AxisButton { axis, half, threshold, button } => {
                        if let Some(raw) = state.axis(*axis) {
                            let travel = half.travel(raw);
                            let slot = &mut pressure[button.id() as usize];
                            if travel >= *threshold {
                                *slot = slot.max(travel.max(f32::MIN_POSITIVE));
                            }
                        }
                    }
                    Binding::Axis { axis, target, transform } => {
                        if let Some(raw) = state.axis(*axis) {
                            let value = transform.apply(raw);
                            let slot = &mut analog[*target as usize];
                            if value.abs() > slot.abs() {
                                *slot = value;
                            }
                        }
                    }
                    Binding::HatDpad { hat } => {
                        let hat = state.hat(*hat);
                        for (direction, button) in [
                            (HatDirection::Up, RetroButton::Up),
                            (HatDirection::Down, RetroButton::Down),
                            (HatDirection::Left, RetroButton::Left),
                            (HatDirection::Right, RetroButton::Right),
                        ] {
                            if hat.contains(direction) {
                                pressure[button.id() as usize] = 1.0;
                            }
                        }
                    }
                }
            }
        }
        for button in RetroButton::ALL {
            let p = pressure[button.id() as usize];
            if p > 0.0 {
                pad.buttons |= button.mask();
                pad.pressure[button.id() as usize] = to_retro(p).max(1);
            }
        }
        for axis in AnalogAxis::ALL {
            pad.analog[axis as usize] = to_retro(analog[axis as usize]);
        }
        pad
    }

    /// Answers a core's `retro_input_state` call.
    pub fn input_state(&self, port: c_uint, device: c_uint, index: c_uint, id: c_uint) -> i16 {
        if port as usize >= MAX_PLAYERS {
            return 0;
        }
        let pad = self.pad(port);
        match device & RETRO_DEVICE_TYPE_MASK {
            libretro_sys::device::JOYPAD => {
                if id == RETRO_DEVICE_ID_JOYPAD_MASK {
                    pad.buttons as i16
                } else {
                    RetroButton::from_id(id).map_or(0, |b| i16::from(pad.pressed(b)))
                }
            }
            libretro_sys::device::ANALOG => {
                if index == RETRO_DEVICE_INDEX_ANALOG_BUTTON {
                    RetroButton::from_id(id).map_or(0, |b| pad.pressure[b.id() as usize])
                } else {
                    AnalogAxis::from_retro(index, id).map_or(0, |axis| pad.analog(axis))
                }
            }
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{DeviceCapabilities, DeviceClass, DeviceIdentity, PadButton, PadFamily};
    use crate::{DeviceBinding, HatState};

    fn pad_profile() -> GamepadProfile {
        GamepadProfile::new(PadFamily::Xbox)
            .with_button(0, PadButton::South)
            .with_button(1, PadButton::East)
            .with_button(16, PadButton::Guide)
            .with_axis(0, PadAxis::LeftX)
            .with_axis(1, PadAxis::LeftY)
            .with_axis(4, PadAxis::TriggerLeft)
    }

    fn info(id: u64, class: DeviceClass, product: u16) -> DeviceInfo {
        DeviceInfo {
            id: DeviceId(id),
            identity: DeviceIdentity::new("test").with_usb_ids(0x1234, product),
            capabilities: DeviceCapabilities {
                class,
                buttons: 17,
                axes: 6,
                hats: 0,
                force_feedback: false,
            },
            profile: (class == DeviceClass::Gamepad).then(pad_profile),
        }
    }

    fn button(id: u64, index: u32, pressed: bool) -> InputEvent {
        InputEvent::Button { device: DeviceId(id), index, pressed }
    }

    #[test]
    fn a_gamepad_works_with_nothing_configured() {
        let mut router = Router::new(BindingConfig::default());
        router.connect(info(1, DeviceClass::Gamepad, 1));
        assert_eq!(router.port_of(DeviceId(1)), Some(0));
        router.handle(&button(1, 0, true));
        router.handle(&InputEvent::Axis { device: DeviceId(1), index: 0, value: 1.0 });
        router.handle(&InputEvent::Axis { device: DeviceId(1), index: 4, value: 0.8 });
        let pad = router.pad(0);
        assert!(pad.pressed(RetroButton::B), "south is the RetroPad's B");
        assert!(!pad.pressed(RetroButton::A));
        assert!(pad.pressed(RetroButton::L2));
        assert_eq!(pad.analog(AnalogAxis::LeftX), 32767);
        assert_eq!(router.input_state(0, libretro_sys::device::JOYPAD, 0, libretro_sys::joypad::B), 1);
        assert_eq!(
            router.input_state(0, libretro_sys::device::JOYPAD, 0, RETRO_DEVICE_ID_JOYPAD_MASK) as u16,
            pad.buttons
        );
        assert_eq!(router.input_state(0, libretro_sys::device::ANALOG, 0, 0), 32767);
        assert!(router.input_state(0, libretro_sys::device::ANALOG, 2, libretro_sys::joypad::L2) > 0);
    }

    #[test]
    fn a_generic_device_with_no_rules_takes_no_port() {
        let mut router = Router::new(BindingConfig::default());
        router.connect(info(1, DeviceClass::Generic, 1));
        assert_eq!(router.port_of(DeviceId(1)), None);
        router.connect(info(2, DeviceClass::Gamepad, 2));
        assert_eq!(router.port_of(DeviceId(2)), Some(0));
    }

    #[test]
    fn ports_are_first_free_pinned_and_kept_across_a_replug() {
        let wheel = info(3, DeviceClass::Generic, 3);
        let mut config = BindingConfig::default();
        config.global.devices.insert(
            wheel.key(),
            DeviceBinding::new(vec![Binding::HatDpad { hat: 0 }]).with_port(0),
        );
        let mut router = Router::new(config);
        router.connect(info(1, DeviceClass::Gamepad, 1));
        router.connect(info(2, DeviceClass::Gamepad, 2));
        assert_eq!(router.port_of(DeviceId(2)), Some(1));
        // Pinned: shares port 0 with the first pad.
        router.connect(wheel);
        assert_eq!(router.port_of(DeviceId(3)), Some(0));
        router.handle(&InputEvent::Hat {
            device: DeviceId(3),
            index: 0,
            state: HatState::CENTERED.with(HatDirection::Left, true),
        });
        assert!(router.pad(0).pressed(RetroButton::Left));
        assert_eq!(router.devices_on(0), [DeviceId(1), DeviceId(3)]);

        // Player 1 drops out and comes back with a new handle.
        router.handle(&InputEvent::Disconnected(DeviceId(1)));
        router.connect(info(9, DeviceClass::Gamepad, 2 + 100));
        assert_eq!(router.port_of(DeviceId(9)), Some(2), "a new model gets the next free port");
        router.handle(&InputEvent::Disconnected(DeviceId(2)));
        router.connect(info(10, DeviceClass::Gamepad, 2));
        assert_eq!(router.port_of(DeviceId(10)), Some(1), "a replugged model gets its old port");
    }

    #[test]
    fn an_unreported_axis_contributes_nothing() {
        let pedal = info(4, DeviceClass::Generic, 4);
        let mut config = BindingConfig::default();
        config.global.devices.insert(
            pedal.key(),
            DeviceBinding::new(vec![
                Binding::Axis { axis: 2, target: AnalogAxis::RightY, transform: AxisTransform::direct() },
                Binding::AxisButton { axis: 2, half: AxisHalf::Positive, threshold: 0.5, button: RetroButton::R2 },
            ]),
        );
        let mut router = Router::new(config);
        router.connect(pedal);
        assert_eq!(router.pad(0), RetroPadState::default());
        router.handle(&InputEvent::Axis { device: DeviceId(4), index: 2, value: -1.0 });
        assert_eq!(router.pad(0).analog(AnalogAxis::RightY), -32767);
        assert!(!router.pad(0).pressed(RetroButton::R2));
        router.handle(&InputEvent::Axis { device: DeviceId(4), index: 2, value: 0.75 });
        assert!(router.pad(0).pressed(RetroButton::R2));
    }

    #[test]
    fn a_game_override_takes_effect_when_the_game_is_selected() {
        let pad = info(1, DeviceClass::Gamepad, 1);
        let mut config = BindingConfig::default();
        let mut game = crate::BindingProfile::default();
        game.devices.insert(
            pad.key(),
            DeviceBinding::new(vec![Binding::Button { source: Digital::Button(0), button: RetroButton::Start }]),
        );
        config.games.insert("g".into(), game);
        let mut router = Router::new(config);
        router.connect(pad);
        router.handle(&button(1, 0, true));
        assert!(router.pad(0).pressed(RetroButton::B));
        router.set_game(Some("g".into()));
        assert!(router.pad(0).pressed(RetroButton::Start));
        assert!(!router.pad(0).pressed(RetroButton::B));
    }
}
