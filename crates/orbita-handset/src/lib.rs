//! Board policy shared by the ARM64 firmware and host tests.
#![no_std]
#![deny(missing_docs)]

pub mod board;
pub mod calendar;
pub mod panel;
pub mod pcm;
pub mod scanout;

#[cfg(test)]
extern crate std;
#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "arch/accounts/store.rs"]
mod account_store;

#[cfg(test)]
#[path = "arch/fanout.rs"]
mod fanout;

#[cfg(test)]
#[path = "arch/input/evdev.rs"]
mod evdev;
