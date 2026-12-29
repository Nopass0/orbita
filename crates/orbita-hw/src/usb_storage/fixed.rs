//! Restrict the existing BOT state machine to a non-removable logical unit
//! that affirms write protection. A trusted owner still has to check the
//! boot path, device connection and identity before and after every request.
use super::{Bulk, Disk, Phase};

#[cfg(feature = "protected-csw")]
pub(super) mod csw;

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

    /// Read 129–256 consecutive sectors in one READ(10). The fixed DMA
    /// buffer still receives at most 128 sectors at a time. Check the
    /// original connection before each stage and after status. As for
    /// [Self::read_with_work], work may run once on disjoint earlier bytes.
    /// A failed transport or lost identity permanently stops this session.
    #[cfg(feature = "protected-read-pair")]
    pub fn read_pair_with_work(
        &mut self,
        lba: u32,
        dst: &mut [u8],
        work: &mut dyn FnMut(),
        live: &dyn Fn() -> bool,
    ) -> Result<(), &'static str> {
        const HALF: usize = 128 * 512;
        let disk = &mut self.0;
        let result = (|| {
            // Preserve the normal per-transfer and range checks on each
            // half. Even an invalid last sector must cause no command.
            let next = lba.checked_add(128).ok_or("USB out of range")?;
            let rest = dst.len().checked_sub(HALF).ok_or("USB out of range")?;
            let mut cdb = disk.block_cdb(lba, HALF, false)?;
            disk.block_cdb(next, rest, false)?;
            cdb[7..9].copy_from_slice(&((dst.len() / 512) as u16).to_be_bytes());
            if !live() {
                disk.online = false;
                return Err("USB source retired");
            }
            // start() marks the disk offline. No retries and no return
            // to service until the status of the entire pair is known.
            disk.start(&cdb, Phase::Stream(dst.len()))?;
            let (head, tail) = dst.split_at_mut(HALF);
            if !live() || disk.bulk.recv_with_work(head, work)? != head.len()
                || !live() || disk.bulk.recv(tail)? != tail.len()
            {
                return Err("incomplete USB pair");
            }
            let mut csw = [0; 13];
            if !live() || disk.bulk.recv(&mut csw)? != csw.len()
                || !Disk::<B>::status(disk.tag, &csw)? || !live()
            {
                return Err("USB pair status failed");
            }
            disk.online = true;
            Ok(())
        })();
        result.inspect_err(|_| dst.fill(0))
    }
}

#[cfg(feature = "protected-read-quad")]
mod quad;

#[cfg(test)]
mod tests;
