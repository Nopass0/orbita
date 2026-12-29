//! Restrict the existing BOT state machine to a non-removable logical unit
//! that affirms write protection. A trusted owner still has to check the
//! boot path, device connection and identity before and after every request.
use super::{Bulk, Disk, Phase};

/// A fixed-media read-only view. No underlying mutable disk or endpoint
/// pair is handed back to the caller.
pub struct ReadOnlyDisk<B>(Disk<B>);

impl<B: Bulk> ReadOnlyDisk<B> {
    /// Require direct-access SCSI, no removable medium, and an affirmative
    /// write-protect bit in the MODE SENSE(6) header. The caller must first
    /// verify the BOT interface and its single logical unit.
    pub fn open(bulk: B) -> Result<Self, &'static str> {
        let (mut disk, id) = Disk::identify(bulk)?;
        if id[1] & 0x80 != 0 || id[4] < 31 {
            return Err("USB removable or unverified medium");
        }
        // DBD, current values, all supported pages, header only. The
        // available mode data can exceed the requested four-byte prefix.
        let mut header = [0; 4];
        if !disk.command(&[0x1a, 8, 0x3f, 0, 4, 0], Phase::In(&mut header))?
            || header[0] < 3 || header[1] != 0 || header[2] & 0x80 == 0 || header[3] != 0
        {
            return Err("USB write protection unconfirmed");
        }
        Ok(Self(disk))
    }

    /// Capacity of the entire logical unit, counted in 512-byte sectors.
    pub fn capacity(&self) -> u32 {
        self.0.capacity()
    }

    /// Read exactly one command. Discard any partial bytes on failure.
    pub fn read(&mut self, lba: u32, dst: &mut [u8]) -> Result<(), &'static str> {
        self.0.read(lba, dst).inspect_err(|_| dst.fill(0))
    }

    /// Run a bounded operation on an earlier, disjoint buffer while this
    /// READ(10) is in flight. Completion and status checks remain mandatory.
    /// The work may be skipped or run before an error. It must not allocate,
    /// access the device or publish unverified data.
    pub fn read_with_work(
        &mut self,
        lba: u32,
        dst: &mut [u8],
        work: &mut dyn FnMut(),
    ) -> Result<(), &'static str> {
        self.0.read_with_work(lba, dst, work).inspect_err(|_| dst.fill(0))
    }
}

#[cfg(test)]
mod tests;
