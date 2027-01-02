#![no_std]
//! Power, radio and telephony. Input and time are supplied by the platform.
//! This crate does not access physical ports or firmware directly.

extern crate alloc;
pub mod camera;
pub mod haptics;
pub mod nearby;
pub mod ports;
pub mod sensors;
mod power;
pub use power::{Battery, Direction, Source};
mod cellular;
pub use cellular::{
    Access, Action, Call, End, Number, Operator, Phase, Radio, Registration, Sim, Tone,
};

/// Live device state, excluding any fabricated fallback values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Devices {
    /// Main battery if the current platform reports it.
    pub battery: Option<Battery>,
    /// A validated cellular modem, even when its SIM slot is empty.
    pub radio: Option<Radio>,
    /// Recent readings from a separately identified sensor port.
    pub sensors: Option<sensors::Snapshot>,
    /// Provenance for the snapshot when the driver can timestamp its samples.
    pub sensor_stamp: Option<sensors::Stamp>,
    /// Recently confirmed actuator, scoped to this transport session.
    pub vibrator: Option<haptics::Device>,
}
mod at;
mod line;
pub use at::Modem;
