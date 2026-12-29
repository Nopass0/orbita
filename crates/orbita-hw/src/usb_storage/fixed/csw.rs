//! Synchronous, fixed-medium READ(10). Only the position of the copy
//! relative to submission of the status stage differs between policies.
use super::{Bulk, Disk, Phase, ReadOnlyDisk};

/// A transport with distinct, exclusively leased buffers for data and CSW.
pub trait StatusBulk: Bulk {
    /// Receive data, check its completion, then call `accepted` once with the
    /// exact count. On rejection, submit no status transfer. Otherwise ring
    /// for a CSW in separate storage, copy the completed data to `dst` before
    /// polling, and return the exact status length. Neither buffer may escape.
    /// `work` is only for the data transfer, just as for [Bulk::recv_with_work].
    fn recv_staged(
        &mut self,
        dst: &mut [u8],
        work: Option<&mut dyn FnMut()>,
        accepted: &mut dyn FnMut(usize) -> Result<(), &'static str>,
        csw: &mut [u8; 13],
    ) -> Result<usize, &'static str>;
}

/// Timings of a successful request. Recording cannot change I/O semantics.
#[derive(Debug)]
pub struct ReadStages {
    /// Byte count of the completed READ(10).
    pub bytes: usize,
    /// Copy took place between CSW submission and completion polling.
    pub staged: bool,
    /// Command, data and status in ns. None for a missing or regressing clock.
    pub elapsed: Option<[u64; 3]>,
}

impl<B: StatusBulk> ReadOnlyDisk<B> {
    /// Same private destination and bounded work requirements as
    /// [Self::read_with_work]. Check the generation between each phase.
    /// A failed issued command cannot be resumed or retried on this disk.
    pub fn read_csw(
        &mut self,
        lba: u32,
        dst: &mut [u8],
        work: Option<&mut dyn FnMut()>,
        staged: bool,
        live: &dyn Fn() -> bool,
        mut now_ns: impl FnMut() -> u64,
    ) -> Result<ReadStages, &'static str> {
        let disk = &mut self.0;
        let size = dst.len();
        let result = (|| {
            let cdb = disk.block_cdb(lba, size, false)?;
            if !live() {
                disk.online = false;
                return Err("USB source retired");
            }
            let a = now_ns();
            disk.start(&cdb, Phase::Stream(size))?;
            if !live() {
                return Err("USB source retired after command");
            }
            let b = now_ns();
            let mut csw = [0; 13];
            let mut boundary = None;
            let mut accepted = |count| {
                if count != size || boundary.is_some() || !live() {
                    return Err("incomplete USB read");
                }
                boundary = Some(now_ns());
                Ok(())
            };
            let n = if staged {
                disk.bulk.recv_staged(dst, work, &mut accepted, &mut csw)?
            } else {
                let count = match work {
                    Some(work) => disk.bulk.recv_with_work(dst, work)?,
                    None => disk.bulk.recv(dst)?,
                };
                accepted(count)?;
                disk.bulk.recv(&mut csw)?
            };
            let c = boundary.ok_or("missing USB data completion")?;
            if n != csw.len() || !Disk::<B>::status(disk.tag, &csw)? || !live() {
                return Err("USB read status failed");
            }
            disk.online = true;
            let d = now_ns();
            let elapsed = (0 < a && a <= b && b <= c && c <= d).then(|| [b - a, c - b, d - c]);
            Ok(ReadStages {
                bytes: size,
                staged,
                elapsed,
            })
        })();
        result.inspect_err(|_| dst.fill(0))
    }
}
