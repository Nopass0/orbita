//! Read ORBFS1 chains with bounded lookahead. Both the boot workspace and
//! installed applications must follow exactly the same links on disk.
use super::{
    BLOCK_PAYLOAD, INODE_KIND_FILE, Inode, OrbitaDiskFs, ReadFileError, SECTOR, SectorDevice, bit_set,
};
use alloc::vec::Vec;

// A short contiguous run fits a single 32 KiB request on the AHCI backend.
// Small configuration files and low-memory fallback need no heap scratch.
const RUN: usize = 64;

pub(super) enum ChainError {
    Invalid,
    Storage,
    Allocation,
}

/// Sector-device requests made while reading a complete checked file.
/// A device may split one request into multiple physical commands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScanCounts {
    /// Includes failed lookahead attempts and single-sector retries.
    pub requests: u64,
    /// Requested sectors, including headers and any speculative lookahead.
    pub sectors: u64,
    /// Bytes processed in device callbacks, excluding synchronous completion.
    pub callback_bytes: u64,
}

impl OrbitaDiskFs {
    /// Read an exact-size file, feeding each linked payload to an incremental
    /// digest in order. Only the previous completed transfer can be observed
    /// while the next read is active. Never call the device from the digest.
    /// On error, discard the digest as well as any partial observation. No
    /// input or result is trusted until the caller verifies the final digest.
    pub fn read_file_observed<D: SectorDevice>(
        &self, device: &mut D, name: &str, exact: usize, digest: &mut dyn FnMut(&[u8]),
    ) -> Result<(Vec<u8>, ScanCounts), ReadFileError> {
        let inode = self.find_inode(name).ok_or(ReadFileError::NotFound)?;
        if inode.kind != INODE_KIND_FILE {
            return Err(ReadFileError::NotAFile);
        }
        match (inode.size as usize).cmp(&exact) {
            core::cmp::Ordering::Less => return Err(ReadFileError::Incomplete),
            core::cmp::Ordering::Greater => return Err(ReadFileError::TooLarge),
            core::cmp::Ordering::Equal => {}
        }
        self.scan_chain::<true, _>(device, inode, digest, None).map_err(|error| match error {
            ChainError::Allocation => ReadFileError::TooLarge,
            ChainError::Invalid | ChainError::Storage => ReadFileError::Incomplete,
        })
    }

    /// Caller validates kind and size policy first. Check each sector against
    /// the allocation map before issuing I/O, then use only payloads whose
    /// predecessor actually linked to them. Never cache speculative bytes.
    pub(super) fn read_chain<D: SectorDevice>(
        &self,
        device: &mut D,
        inode: &Inode,
    ) -> Result<Vec<u8>, ChainError> {
        self.scan_chain::<false, _>(device, inode, &mut |_| {}, None).map(|(bytes, _)| bytes)
    }

    // ORBFS1 keeps the successor in each payload sector. A frozen file can
    // retain only the checked addresses and copy its first requested range
    // during the same scan. Never publish the map until the final link is 0.
    pub(super) fn index_range<D: SectorDevice>(
        &self, device: &mut D, inode: &Inode, offset: usize, dst: &mut [u8],
    ) -> Result<Vec<u32>, ChainError> {
        let mut map = Vec::new();
        self.scan_chain::<false, _>(device, inode, &mut |_| {}, Some((&mut map, offset, dst)))?;
        Ok(map)
    }

    fn scan_chain<const OBSERVE: bool, D: SectorDevice>(
        &self, device: &mut D, inode: &Inode, digest: &mut dyn FnMut(&[u8]),
        mut range: Option<(&mut Vec<u32>, usize, &mut [u8])>,
    ) -> Result<(Vec<u8>, ScanCounts), ChainError> {
        let mut counts = ScanCounts::default();
        let mut observed = 0;
        let length = inode.size as usize;
        let blocks = length.div_ceil(BLOCK_PAYLOAD);
        if blocks > (self.total_blocks - self.data_start_block) as usize {
            return Err(ChainError::Invalid);
        }
        let allocated = |block: u32| {
            block >= self.data_start_block
                && block < self.total_blocks
                && !bit_set(&self.bitmap, block as usize)
                && !self.names.has_block(block)
        };
        let mut out = Vec::new();
        if let Some((map, offset, dst)) = &mut range {
            if offset.checked_add(dst.len()).is_none_or(|end| end > length) {
                return Err(ChainError::Invalid);
            }
            map.try_reserve_exact(blocks).map_err(|_| ChainError::Allocation)?;
        } else {
            out.try_reserve_exact(length).map_err(|_| ChainError::Allocation)?;
        }
        let mut sector = [0u8; SECTOR];
        let mut scratch = Vec::new();
        let run = if OBSERVE { device.preferred_read_sectors().clamp(1, 512) } else { RUN };
        let size = run.min(blocks) * SECTOR;
        let buf = if size > SECTOR && scratch.try_reserve_exact(size).is_ok() {
            scratch.resize(size, 0);
            &mut scratch[..]
        } else {
            &mut sector[..]
        };
        let mut max = buf.len() / SECTOR;
        let mut window = max;
        let mut block = inode.first_block;
        let mut done = 0;
        while done < length {
            if !allocated(block) {
                return Err(ChainError::Invalid);
            }
            let cap = window.min((length - done).div_ceil(BLOCK_PAYLOAD));
            let mut count = 1;
            while count < cap && block.checked_add(count as u32).is_some_and(allocated) {
                count += 1;
            }
            // An error may concern an unrelated sector in the lookahead.
            // Retry just the required sector. Once a bulk transfer fails,
            // avoid repeating it on every subsequent block of this file.
            if count > 1 {
                let dst = &mut buf[..count * SECTOR];
                let ok = if OBSERVE {
                    counts.requests += 1;
                    counts.sectors += count as u64;
                    device.read_sectors_with_work(block, dst, &mut || {
                        if observed < out.len() {
                            digest(&out[observed..]);
                            counts.callback_bytes += (out.len() - observed) as u64;
                            observed = out.len();
                        }
                    })
                } else {
                    device.read_sectors(block, dst)
                };
                if !ok {
                    max = 1;
                    count = 1;
                }
            }
            if count == 1 {
                if OBSERVE {
                    counts.requests += 1;
                    counts.sectors += 1;
                }
                if !device.read_sector(block, (&mut buf[..SECTOR]).try_into().unwrap()) {
                    return Err(ChainError::Storage);
                }
            }
            // Synchronous devices can omit the callback. A skipped or
            // repeated callback must not alter the set of hashed bytes.
            if OBSERVE && observed < out.len() {
                digest(&out[observed..]);
                observed = out.len();
            }
            for data in buf[..count * SECTOR].as_chunks::<SECTOR>().0 {
                let next = u32::try_from(u64::from_le_bytes(data[..8].try_into().unwrap()))
                    .map_err(|_| ChainError::Invalid)?;
                let take = BLOCK_PAYLOAD.min(length - done);
                if let Some((map, offset, dst)) = &mut range {
                    map.push(block);
                    let start = (*offset).max(done);
                    let end = (*offset + dst.len()).min(done + take);
                    if start < end {
                        dst[start - *offset..end - *offset]
                            .copy_from_slice(&data[8 + (start - done)..8 + (end - done)]);
                    }
                } else {
                    out.extend_from_slice(&data[8..8 + take]);
                }
                done += take;
                let sequential = block.checked_add(1) == Some(next);
                block = next;
                if !sequential {
                    window = 1;
                    break;
                }
                window = (window * 2).min(max);
            }
        }
        if block == 0 {
            if OBSERVE && observed < out.len() {
                digest(&out[observed..]);
            }
            Ok((out, counts))
        } else {
            Err(ChainError::Invalid)
        }
    }
}

#[cfg(test)]
mod observed_tests;
