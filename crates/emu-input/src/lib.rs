//! The binding vocabulary, the device model and the RetroPad router for the
//! StreamIt emulator.
//!
//! This crate is deliberately platform-free: it opens no device and links
//! no input library. Backends (`emu-input-gilrs`, `emu-input-sdl2`) report
//! devices and events through [`InputBackend`]; this crate says what those
//! mean.
//!
//! - [`binding`] — the rules a user writes: which control feeds which
//!   RetroPad input. These types are the controller file's format, so a
//!   settings screen edits the emulator's own file rather than a
//!   translation of it.
//! - [`device`] — identities, keys, classes and gamepad layouts.
//! - [`capture`] — press-to-bind, including axes that rest at one end.
//! - [`router`] — evaluates the rules into one RetroPad per player for a
//!   core's `retro_input_state`.
//!
//! It carries no user-facing prose: a frontend knows what language it
//! speaks, and this crate does not.

pub mod backend;
pub mod binding;
pub mod capture;
pub mod device;
pub mod router;
pub mod state;

pub use backend::{BackendError, InputBackend, InputEvent, Rumble};
pub use binding::{
    AnalogAxis, AxisHalf, AxisTransform, Binding, BindingConfig, BindingProfile, Curve,
    DeviceBinding, Digital, HatDirection, RetroButton,
};
pub use capture::{AxisTravel, CaptureListener, Control};
pub use device::{
    DeviceCapabilities, DeviceClass, DeviceId, DeviceIdentity, DeviceInfo, DeviceKey,
    GamepadProfile, PadAxis, PadButton, PadFamily,
};
pub use router::{auto_bindings, RetroPadState, Router, MAX_PLAYERS};
pub use state::{DeviceState, HatState};
