//! Sector-level writers used by Orbita Setup. No host device enumeration.
#![no_std]
extern crate alloc;

mod fat;
#[cfg(feature = "wizard")]
pub mod install;
pub mod media;
pub mod payload;
#[cfg(feature = "wizard")]
pub mod pointer;
#[cfg(feature = "wizard")]
pub mod settings;
#[cfg(feature = "wizard")]
pub mod ui;
#[cfg(feature = "wizard")]
pub mod wizard;

/// Reasons for refusing or aborting an installation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The supplied boot image has the wrong role, format or fingerprint.
    Payload,
    /// Only directly attached SATA disks of the supported size are eligible.
    Unsupported,
    /// The target, capacity, controller or media generation changed.
    Changed,
    /// At least one byte was not zero. No sectors have been written.
    Occupied,
    /// The user cancelled before writing started.
    Cancelled,
    /// Selected sizes cannot hold the supplied contents.
    Capacity,
    /// Failed to read a block.
    Read,
    /// Failed to write or flush a block.
    Write,
    /// Readback did not match.
    Verify,
    /// Invalid or unavailable account or preference record.
    Profile,
    /// Firmware has no working secure random provider.
    Entropy,
    /// A required bounded buffer did not fit in RAM.
    Memory,
}

/// Successful result or the first installation error.
pub type Result<T> = core::result::Result<T, Error>;

/// A sector device that can durably flush its writes.
pub trait Volume: orbita_fs::diskfs::SectorDevice {
    /// Flush the entire device, including cached metadata.
    fn flush(&mut self) -> bool;
}

fn buffer(size: usize) -> Result<alloc::vec::Vec<u8>> {
    let mut bytes = alloc::vec::Vec::new();
    bytes.try_reserve_exact(size).map_err(|_| Error::Memory)?;
    bytes.resize(size, 0);
    Ok(bytes)
}
