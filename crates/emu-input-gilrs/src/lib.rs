//! A gilrs-backed [`emu_input::InputBackend`].
//!
//! gilrs is the default backend because it is pure Rust (XInput and
//! Windows.Gaming.Input on Windows, evdev on Linux, IOKit on macOS) with the
//! SDL controller database compiled in, so an ordinary pad is mapped with no
//! system library and no question asked of the user.
//!
//! Its limits are real and are reported rather than papered over:
//!
//! - It cannot enumerate a device's elements. A device it has no mapping
//!   for — every wheel, HOTAS and button box — is known only by the
//!   controls that have been touched, so such a device reports
//!   `enumeration_is_complete == Some(false)` and counts that grow.
//! - It resolves every hat into d-pad buttons, so no hat is ever reported.
//! - Its force feedback is two-motor rumble only.
//!
//! [`layout`] fixes the index space: the W3C "standard gamepad" numbering
//! for every control gilrs can name, and [`EXTRA_CONTROL_BASE`] plus the
//! platform's own code for every control it cannot.

pub mod backend;
pub mod layout;

pub use backend::GilrsBackend;
pub use layout::{AxisSlot, ButtonSlot, AXES, BUTTONS, EXTRA_CONTROL_BASE};
