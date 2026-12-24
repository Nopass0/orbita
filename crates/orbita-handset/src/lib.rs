//! Board policy shared by the ARM64 firmware and host tests.
#![no_std]
#![deny(missing_docs)]

pub mod board;
pub mod calendar;
pub mod panel;

#[cfg(test)]
extern crate std;
#[cfg(test)]
mod tests;
