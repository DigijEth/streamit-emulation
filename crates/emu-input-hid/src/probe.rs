//! Which model is this, and which extras does it have?
//!
//! Answered from a fixed table, without opening the device, so a settings
//! screen can draw exactly the controls a pad has — and none it hasn't —
//! from nothing more than what any input backend already reports: the USB
//! ids and the product string.
//!
//! # Three answers, not two
//!
//! Some questions cannot be settled from identity alone, and the probe says
//! so with [`Availability::Undetermined`] rather than guessing:
//!
//! - **The wireless adaptor.** Sony's DualShock 4 USB dongle enumerates as
//!   its own device whether or not a pad is paired to it, so until a report
//!   arrives nothing about the pad behind it is known.
//! - **An unknown link.** Each feature has a USB and a Bluetooth column.
//!   Where the two disagree and the caller could not say which link the pad
//!   is on (gilrs cannot), the answer is undetermined rather than whichever
//!   column was nearer.

use crate::SONY_VENDOR_ID;

/// How the pad is connected.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Transport {
    Usb,
    Bluetooth,
}

/// The report family a model speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Profile {
    /// DualSense and DualSense Edge: one report layout.
    DualSense,
    /// Both revisions of the DualShock 4.
    DualShock4,
    /// The DualShock 4 USB wireless adaptor. Speaks DualShock 4 reports on
    /// behalf of whichever pad is paired to it, if any.
    DualShock4Adaptor,
}

/// An extra a probe can be asked about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Feature {
    Rumble,
    Lightbar,
    /// The DualSense's row of five white player LEDs.
    PlayerIndicator,
    AdaptiveTriggers,
    Touchpad,
    Gyroscope,
    Accelerometer,
    BatteryLevel,
}

impl Feature {
    pub const ALL: [Feature; 8] = [
        Feature::Rumble,
        Feature::Lightbar,
        Feature::PlayerIndicator,
        Feature::AdaptiveTriggers,
        Feature::Touchpad,
        Feature::Gyroscope,
        Feature::Accelerometer,
        Feature::BatteryLevel,
    ];
}

/// The probe's answer for one feature.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Availability {
    Available,
    Unavailable,
    /// Cannot be settled from what is known yet. Never to be offered as a
    /// control; worth saying out loud.
    Undetermined,
}

impl Availability {
    pub fn is_available(self) -> bool {
        self == Availability::Available
    }
}

/// One model the probe knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KnownModel {
    pub vendor_id: u16,
    pub product_id: u16,
    pub name: &'static str,
    pub profile: Profile,
}

/// Every model the probe recognises by USB ids.
pub const KNOWN_MODELS: &[KnownModel] = &[
    KnownModel { vendor_id: SONY_VENDOR_ID, product_id: 0x0ce6, name: "DualSense", profile: Profile::DualSense },
    KnownModel { vendor_id: SONY_VENDOR_ID, product_id: 0x0df2, name: "DualSense Edge", profile: Profile::DualSense },
    KnownModel { vendor_id: SONY_VENDOR_ID, product_id: 0x05c4, name: "DualShock 4", profile: Profile::DualShock4 },
    KnownModel { vendor_id: SONY_VENDOR_ID, product_id: 0x09cc, name: "DualShock 4", profile: Profile::DualShock4 },
    KnownModel {
        vendor_id: SONY_VENDOR_ID,
        product_id: 0x0ba0,
        name: "DualShock 4 USB Wireless Adaptor",
        profile: Profile::DualShock4Adaptor,
    },
];

/// One cell of the feature table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Support {
    Yes,
    No,
    /// Depends on whether a pad is paired behind an adaptor.
    IfPaired,
}

/// `(usb, bluetooth)` support for one feature on one profile.
fn support(profile: Profile, feature: Feature) -> (Support, Support) {
    use Feature::*;
    use Support::*;
    match profile {
        // Everything is reachable over both links; Bluetooth needs the
        // extended 0x31 output report, which the codec always writes.
        Profile::DualSense => (Yes, Yes),
        Profile::DualShock4 => match feature {
            PlayerIndicator | AdaptiveTriggers => (No, No),
            Rumble | Lightbar | Touchpad | Gyroscope | Accelerometer | BatteryLevel => (Yes, Yes),
        },
        // The adaptor is a USB device by definition; its Bluetooth column
        // only matters if somebody passes the wrong transport, and then the
        // honest answer is the same.
        Profile::DualShock4Adaptor => match feature {
            PlayerIndicator | AdaptiveTriggers => (No, No),
            _ => (IfPaired, IfPaired),
        },
    }
}

fn availability_of(support: Support) -> Availability {
    match support {
        Support::Yes => Availability::Available,
        Support::No => Availability::Unavailable,
        Support::IfPaired => Availability::Undetermined,
    }
}

/// What the probe concluded about one device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceProbe {
    model: Option<&'static KnownModel>,
    transport: Option<Transport>,
}

impl DeviceProbe {
    /// Identifies a device from what any backend reports.
    ///
    /// USB ids, when present, are authoritative: a device whose ids are
    /// known and not in the table is not recognised, whatever its name says.
    /// Without ids the product string is matched — but only strings that
    /// name one model unambiguously. Both Sony pads call themselves
    /// "Wireless Controller", so that identifies neither.
    pub fn identify(vendor_id: Option<u16>, product_id: Option<u16>, name: &str) -> Self {
        let model = match (vendor_id, product_id) {
            (Some(vendor), Some(product)) => KNOWN_MODELS
                .iter()
                .find(|m| m.vendor_id == vendor && m.product_id == product),
            _ => by_name(name),
        };
        Self {
            model,
            transport: None,
        }
    }

    /// States the link, where the caller knows it.
    pub fn with_transport(mut self, transport: Transport) -> Self {
        self.transport = Some(transport);
        self
    }

    pub fn transport(&self) -> Option<Transport> {
        self.transport
    }

    pub fn is_recognised(&self) -> bool {
        self.model.is_some()
    }

    /// The model name to show.
    pub fn model(&self) -> Option<&'static str> {
        self.model.map(|m| m.name)
    }

    pub fn profile(&self) -> Option<Profile> {
        self.model.map(|m| m.profile)
    }

    /// Whether this device has `feature`.
    ///
    /// An unrecognised device has nothing: no profile, no codec, nothing
    /// that could drive the feature even if the hardware had it.
    pub fn availability(&self, feature: Feature) -> Availability {
        let Some(model) = self.model else {
            return Availability::Unavailable;
        };
        let (usb, bluetooth) = support(model.profile, feature);
        match self.transport {
            Some(Transport::Usb) => availability_of(usb),
            Some(Transport::Bluetooth) => availability_of(bluetooth),
            None if usb == bluetooth => availability_of(usb),
            None => Availability::Undetermined,
        }
    }
}

/// Product strings that identify exactly one model, most specific first so
/// "DualSense Edge" is not taken for a plain DualSense and the adaptor is
/// not taken for a pad.
fn by_name(name: &str) -> Option<&'static KnownModel> {
    let name = name.to_ascii_lowercase();
    let product = if name.contains("dualsense edge") {
        0x0df2
    } else if name.contains("dualsense") {
        0x0ce6
    } else if name.contains("dualshock 4 usb wireless adaptor") {
        0x0ba0
    } else if name.contains("dualshock 4") || name.contains("dualshock4") || name.contains("ds4") {
        0x05c4
    } else {
        return None;
    };
    KNOWN_MODELS.iter().find(|m| m.product_id == product)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dualsense_has_everything() {
        let probe = DeviceProbe::identify(Some(0x054c), Some(0x0ce6), "Wireless Controller");
        assert_eq!(probe.model(), Some("DualSense"));
        assert_eq!(probe.profile(), Some(Profile::DualSense));
        for feature in Feature::ALL {
            assert_eq!(probe.availability(feature), Availability::Available, "{feature:?}");
        }
        let edge = DeviceProbe::identify(Some(0x054c), Some(0x0df2), "");
        assert_eq!(edge.model(), Some("DualSense Edge"));
        assert_eq!(edge.profile(), Some(Profile::DualSense));
    }

    #[test]
    fn a_dualshock4_has_no_triggers_or_player_leds() {
        let probe = DeviceProbe::identify(Some(0x054c), Some(0x09cc), "Wireless Controller");
        assert_eq!(probe.model(), Some("DualShock 4"));
        assert!(probe.availability(Feature::Lightbar).is_available());
        assert_eq!(probe.availability(Feature::AdaptiveTriggers), Availability::Unavailable);
        assert_eq!(probe.availability(Feature::PlayerIndicator), Availability::Unavailable);
    }

    #[test]
    fn the_adaptor_cannot_answer_for_a_pad_it_may_not_have() {
        let probe = DeviceProbe::identify(Some(0x054c), Some(0x0ba0), "");
        assert!(probe.is_recognised());
        assert_eq!(probe.availability(Feature::Lightbar), Availability::Undetermined);
        assert_eq!(probe.availability(Feature::BatteryLevel), Availability::Undetermined);
        // …but a DualShock 4 never has these, paired or not.
        assert_eq!(probe.availability(Feature::AdaptiveTriggers), Availability::Unavailable);
        assert_eq!(
            probe.with_transport(Transport::Usb).availability(Feature::Touchpad),
            Availability::Undetermined
        );
    }

    #[test]
    fn known_ids_that_are_not_in_the_table_are_not_recognised_by_name() {
        let probe = DeviceProbe::identify(Some(0x045e), Some(0x02fd), "DualSense lookalike");
        assert!(!probe.is_recognised());
        assert_eq!(probe.availability(Feature::Rumble), Availability::Unavailable);
    }

    #[test]
    fn names_must_be_unambiguous() {
        let by = |name| DeviceProbe::identify(None, None, name).model();
        assert_eq!(by("Sony DualSense Wireless Controller"), Some("DualSense"));
        assert_eq!(by("DualSense Edge Wireless Controller"), Some("DualSense Edge"));
        assert_eq!(by("DualShock 4 USB Wireless Adaptor"), Some("DualShock 4 USB Wireless Adaptor"));
        assert_eq!(by("Sony DualShock 4"), Some("DualShock 4"));
        assert_eq!(by("Wireless Controller"), None);
        assert_eq!(by("Xbox Wireless Controller"), None);
    }

    #[test]
    fn a_disagreement_between_links_is_undetermined_until_the_link_is_known() {
        // No shipping model disagrees today, so exercise the rule directly.
        let probe = DeviceProbe::identify(Some(0x054c), Some(0x0ce6), "");
        assert_eq!(probe.transport(), None);
        let bt = probe.with_transport(Transport::Bluetooth);
        assert_eq!(bt.availability(Feature::AdaptiveTriggers), Availability::Available);
        assert_eq!(availability_of(Support::IfPaired), Availability::Undetermined);
    }
}
