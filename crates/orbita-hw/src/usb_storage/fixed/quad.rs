//! A single protected READ(10) for a verified multi-transfer extent.
//! Each transfer uses the ordinary 64 KiB DMA buffer, including a short tail.
use super::{Bulk, Disk, Phase, ReadOnlyDisk};

const SECTOR: usize = 512;
const STAGE: usize = 128 * SECTOR;

impl<B: Bulk> ReadOnlyDisk<B> {
    /// Read an exact 257–512 sector extent. As for [Self::read_pair_with_work],
    /// only earlier disjoint data may be processed during the first transfer.
    /// No retry or partial output is possible after starting the command.
    pub fn read_quad_with_work(
        &mut self,
        lba: u32,
        dst: &mut [u8],
        work: &mut dyn FnMut(),
        live: &dyn Fn() -> bool,
    ) -> Result<(), &'static str> {
        self.read_extent(lba, dst, work, live, 257..=512)
    }

    /// Receive exactly 1024 sectors in eight bounded transfers. The command
    /// and status are shared. On any failure no bytes may reach the caller.
    #[cfg(feature = "protected-read-512k")]
    pub fn read_512k_with_work(
        &mut self,
        lba: u32,
        dst: &mut [u8],
        work: &mut dyn FnMut(),
        live: &dyn Fn() -> bool,
    ) -> Result<(), &'static str> {
        self.read_extent(lba, dst, work, live, 1024..=1024)
    }

    fn read_extent(
        &mut self,
        lba: u32,
        dst: &mut [u8],
        work: &mut dyn FnMut(),
        live: &dyn Fn() -> bool,
        allowed: core::ops::RangeInclusive<usize>,
    ) -> Result<(), &'static str> {
        let disk = &mut self.0;
        let result = (|| {
            // Validate the entire range before sending even the first byte.
            // Both the BE sector count and LE byte count must fit in the CBW.
            let sectors = dst.len() / SECTOR;
            if !allowed.contains(&sectors) || !dst.len().is_multiple_of(SECTOR) {
                return Err("USB out of range");
            }
            let mut cdb = disk.block_cdb(lba, STAGE, false)?;
            let mut next = lba;
            for part in dst[STAGE..].chunks(STAGE) {
                next = next.checked_add(128).ok_or("USB out of range")?;
                disk.block_cdb(next, part.len(), false)?;
            }
            cdb[7..9].copy_from_slice(&(sectors as u16).to_be_bytes());
            if !live() {
                disk.online = false;
                return Err("USB source retired");
            }
            // start() poisons the session until the last status and lease check.
            disk.start(&cdb, Phase::Stream(dst.len()))?;
            let (first, tail) = dst.split_at_mut(STAGE);
            if !live() || disk.bulk.recv_with_work(first, work)? != first.len() {
                return Err("incomplete USB read");
            }
            for part in tail.chunks_mut(STAGE) {
                if !live() || disk.bulk.recv(part)? != part.len() {
                    return Err("incomplete USB read");
                }
            }
            let mut csw = [0; 13];
            if !live() || disk.bulk.recv(&mut csw)? != csw.len()
                || !Disk::<B>::status(disk.tag, &csw)? || !live()
            {
                return Err("USB read status failed");
            }
            disk.online = true;
            Ok(())
        })();
        result.inspect_err(|_| dst.fill(0))
    }
}
