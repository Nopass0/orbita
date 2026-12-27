#![no_std]
//! Document-scoped script data, import maps and debugger controls.
//!
//! Without the default `reactor` feature the crate includes no executable
//! JavaScript engine, bytecode, Wasm interpreter or reactor memory manager.
//! A native browser worker can still share this protocol with the UI.

extern crate alloc;

mod controls;
mod imports;
mod protocol;

pub use controls::{Debugger, Point};
pub use imports::ImportMap;
pub use protocol::*;

#[cfg(feature = "reactor")]
mod reactor;
#[cfg(feature = "reactor")]
pub use reactor::{Error, Packing, Parked, Parking, Realm, STEP};
