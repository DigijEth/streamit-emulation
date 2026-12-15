//! The device model: what a backend knows about a connected controller.
//!
//! Two identifiers, with deliberately different lifetimes:
//!
//! - [`DeviceId`] is the backend's handle. It names one *connection* and is
//!   meaningless after a disconnect, so nothing stored is keyed on it.
//! - [`DeviceKey`] names a *model* and survives replugs and reboots. It is
//!   what bindings and pinned ports are filed under. Two identical pads
//!   share a key on purpose: a layout set up for one DualSense is the layout
//!   for every DualSense.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

/// The backend's handle on one connected device. Valid until that device
/// disconnects; a reconnect may or may not get the same value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DeviceId(pub u64);

impl fmt::Display for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// The stable name bindings are stored under. See [`DeviceIdentity::key`]
/// for the formats.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DeviceKey(pub String);

impl DeviceKey {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DeviceKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What a backend can say about who a device is.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct DeviceIdentity {
    /// The product string, unmodified.
    pub name: String,
    pub vendor_id: Option<u16>,
    pub product_id: Option<u16>,
    /// A backend-specific stable identifier for devices with no USB ids —
    /// SDL's joystick GUID, for instance.
    pub guid: Option<String>,
}

impl DeviceIdentity {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    pub fn with_usb_ids(mut self, vendor_id: u16, product_id: u16) -> Self {
        self.vendor_id = Some(vendor_id);
        self.product_id = Some(product_id);
        self
    }

    pub fn with_guid(mut self, guid: impl Into<String>) -> Self {
        self.guid = Some(guid.into());
        self
    }

    /// The stable key for this device, strongest identifier first:
    ///
    /// - `usb:vvvv:pppp` — lower-case hex USB vendor and product ids. The
    ///   only form that means the same thing on every OS and backend.
    /// - `id:<guid>` — a backend's own stable id, lower-cased.
    /// - `name:<hash>` — FNV-1a of the product string, as eight hex digits.
    ///   The last resort: it survives a replug, but a firmware update that
    ///   renames the device starts it afresh.
    pub fn key(&self) -> DeviceKey {
        if let (Some(vendor), Some(product)) = (self.vendor_id, self.product_id) {
            return DeviceKey(format!("usb:{vendor:04x}:{product:04x}"));
        }
        if let Some(guid) = self.guid.as_deref().filter(|guid| !guid.is_empty()) {
            return DeviceKey(format!("id:{}", guid.to_ascii_lowercase()));
        }
        DeviceKey(format!("name:{:08x}", fnv1a32(self.name.as_bytes())))
    }
}

/// 32-bit FNV-1a. Chosen because it is tiny, has no dependency and is
/// stable across Rust versions — `std`'s hasher is explicitly not, and a key
/// that changed with the compiler would orphan every stored binding.
fn fnv1a32(bytes: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for &byte in bytes {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

/// What kind of device this is, as far as binding goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeviceClass {
    /// A controller whose physical layout the backend knows, reported at
    /// positional indices (see [`GamepadProfile`]).
    Gamepad,
    /// Anything else — wheels, pedals, flight sticks, button boxes. Its
    /// indices are the hardware's own, and nobody knows what they mean
    /// until the user binds them.
    Generic,
}

impl DeviceClass {
    /// Whether the router can derive a working RetroPad mapping with no
    /// configuration at all. Only a gamepad: its layout is known, so its
    /// south button can become the RetroPad's B without asking.
    pub fn is_auto_bindable(self) -> bool {
        matches!(self, DeviceClass::Gamepad)
    }
}

/// What a device has, as counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DeviceCapabilities {
    pub class: DeviceClass,
    pub buttons: u32,
    pub axes: u32,
    pub hats: u32,
    /// Whether the backend can drive any motor on it.
    pub force_feedback: bool,
}

/// A physical position on a standard gamepad, named by where it is rather
/// than what it is lettered: the bottom face button is `South` whether the
/// vendor printed A, B or a cross on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PadButton {
    South,
    East,
    West,
    North,
    DpadUp,
    DpadDown,
    DpadLeft,
    DpadRight,
    ShoulderLeft,
    ShoulderRight,
    TriggerLeft,
    TriggerRight,
    StickLeft,
    StickRight,
    Start,
    Select,
    Guide,
}

impl PadButton {
    /// The RetroPad button this position maps to by default.
    ///
    /// Positional, so the face diamond lines up with the SNES layout the
    /// RetroPad copies: south is B, east is A. `Guide` has no RetroPad
    /// counterpart — frontends reserve it for their own menu.
    pub fn retro_button(self) -> Option<crate::RetroButton> {
        use crate::RetroButton as R;
        Some(match self {
            PadButton::South => R::B,
            PadButton::East => R::A,
            PadButton::West => R::Y,
            PadButton::North => R::X,
            PadButton::DpadUp => R::Up,
            PadButton::DpadDown => R::Down,
            PadButton::DpadLeft => R::Left,
            PadButton::DpadRight => R::Right,
            PadButton::ShoulderLeft => R::L,
            PadButton::ShoulderRight => R::R,
            PadButton::TriggerLeft => R::L2,
            PadButton::TriggerRight => R::R2,
            PadButton::StickLeft => R::L3,
            PadButton::StickRight => R::R3,
            PadButton::Start => R::Start,
            PadButton::Select => R::Select,
            PadButton::Guide => return None,
        })
    }
}

/// A standard gamepad axis.
///
/// Sign convention, which every backend normalises to: X is positive to
/// the right, Y is positive **down** (libretro's and SDL's convention), and
/// triggers run `0.0` released to `1.0` fully pulled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PadAxis {
    LeftX,
    LeftY,
    RightX,
    RightY,
    TriggerLeft,
    TriggerRight,
}

/// Which vendor's face-button convention a pad follows.
///
/// Only matters for what a frontend *calls* things; bindings are positional
/// and never depend on it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PadFamily {
    /// A, B, X, Y with A at the bottom.
    Xbox,
    /// Cross, circle, square, triangle.
    PlayStation,
    /// A, B, X, Y with A on the right — the mirror of Xbox lettering.
    Nintendo,
    #[default]
    Unknown,
}

impl PadFamily {
    /// Best guess from a product string. Case-insensitive substring match.
    /// Xbox is checked first: "Xbox Wireless Controller" also contains the
    /// generic "wireless controller" Sony pads report, and third-party pads
    /// sold "for Xbox" use Xbox lettering whatever else their name says.
    pub fn from_name(name: &str) -> Self {
        let name = name.to_ascii_lowercase();
        let has = |needles: &[&str]| needles.iter().any(|needle| name.contains(needle));
        if has(&["xbox", "x-box", "xinput", "steam", "stadia"]) {
            PadFamily::Xbox
        } else if has(&["switch", "joy-con", "pro controller", "nintendo", "8bitdo", "8bit do", "sn30", "sf30", "nes30"]) {
            PadFamily::Nintendo
        } else if has(&["dualsense", "dualshock", "playstation", "ps3", "ps4", "ps5", "wireless controller"]) {
            PadFamily::PlayStation
        } else {
            PadFamily::Unknown
        }
    }
}

/// Which physical position sits at which index on one device.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GamepadProfile {
    pub family: PadFamily,
    pub buttons: BTreeMap<u32, PadButton>,
    pub axes: BTreeMap<u32, PadAxis>,
}

impl GamepadProfile {
    pub fn new(family: PadFamily) -> Self {
        Self {
            family,
            buttons: BTreeMap::new(),
            axes: BTreeMap::new(),
        }
    }

    pub fn with_button(mut self, index: u32, position: PadButton) -> Self {
        self.buttons.insert(index, position);
        self
    }

    pub fn with_axis(mut self, index: u32, axis: PadAxis) -> Self {
        self.axes.insert(index, axis);
        self
    }

    /// The position at a button index, if the layout names one.
    pub fn position_of(&self, index: u32) -> Option<PadButton> {
        self.buttons.get(&index).copied()
    }

    /// The index a position is reported at.
    pub fn button_index(&self, position: PadButton) -> Option<u32> {
        self.buttons
            .iter()
            .find(|(_, p)| **p == position)
            .map(|(index, _)| *index)
    }

    pub fn axis_index(&self, axis: PadAxis) -> Option<u32> {
        self.axes
            .iter()
            .find(|(_, a)| **a == axis)
            .map(|(index, _)| *index)
    }
}

/// Everything a backend reports about one connected device.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceInfo {
    pub id: DeviceId,
    pub identity: DeviceIdentity,
    pub capabilities: DeviceCapabilities,
    /// The layout, for a [`DeviceClass::Gamepad`]. Always `None` for a
    /// generic device — that is what generic means.
    pub profile: Option<GamepadProfile>,
}

impl DeviceInfo {
    pub fn key(&self) -> DeviceKey {
        self.identity.key()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usb_ids_make_a_lower_case_hex_key() {
        let wheel = DeviceIdentity::new("G29 Driving Force Racing Wheel").with_usb_ids(0x046d, 0xc24f);
        assert_eq!(wheel.key(), DeviceKey("usb:046d:c24f".into()));
        assert_eq!(
            DeviceIdentity::new("x").with_usb_ids(0x54C, 0xCE6).key().as_str(),
            "usb:054c:0ce6"
        );
    }

    #[test]
    fn without_usb_ids_the_key_falls_back_to_guid_then_name() {
        let guid = DeviceIdentity::new("Pad").with_guid("DEADBEEF");
        assert_eq!(guid.key().as_str(), "id:deadbeef");
        let named = DeviceIdentity::new("Some Button Box");
        let key = named.key();
        assert!(key.as_str().starts_with("name:"));
        assert_eq!(key.as_str().len(), "name:".len() + 8);
        // Stable across calls and runs: the hash is not std's.
        assert_eq!(key, DeviceIdentity::new("Some Button Box").key());
        assert_ne!(key, DeviceIdentity::new("Another Box").key());
        assert_eq!(fnv1a32(b""), 0x811c_9dc5);
        assert_eq!(fnv1a32(b"a"), 0xe40c_292c);
    }

    #[test]
    fn a_device_key_serialises_as_a_bare_string() {
        let key = DeviceKey("usb:046d:c24f".into());
        assert_eq!(serde_json::to_string(&key).unwrap(), "\"usb:046d:c24f\"");
    }

    #[test]
    fn families_are_guessed_from_product_strings() {
        assert_eq!(PadFamily::from_name("Xbox Wireless Controller"), PadFamily::Xbox);
        assert_eq!(PadFamily::from_name("DualSense Wireless Controller"), PadFamily::PlayStation);
        assert_eq!(PadFamily::from_name("Nintendo Switch Pro Controller"), PadFamily::Nintendo);
        assert_eq!(PadFamily::from_name("8BitDo SN30 Pro"), PadFamily::Nintendo);
        assert_eq!(PadFamily::from_name("Thrustmaster T.16000M"), PadFamily::Unknown);
    }

    #[test]
    fn a_profile_answers_both_ways() {
        let profile = GamepadProfile::new(PadFamily::Unknown)
            .with_button(0, PadButton::South)
            .with_axis(4, PadAxis::TriggerLeft);
        assert_eq!(profile.position_of(0), Some(PadButton::South));
        assert_eq!(profile.position_of(1), None);
        assert_eq!(profile.button_index(PadButton::South), Some(0));
        assert_eq!(profile.axis_index(PadAxis::TriggerLeft), Some(4));
        assert!(DeviceClass::Gamepad.is_auto_bindable());
        assert!(!DeviceClass::Generic.is_auto_bindable());
    }
}
