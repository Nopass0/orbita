//! Read ORBFS1 chains with bounded lookahead. Both the boot workspace and
//! installed applications must follow exactly the same links on disk.
use super::{BLOCK_PAYLOAD, Inode, OrbitaDiskFs, SECTOR, SectorDevice, bit_set};
use alloc::vec::Vec;

// A short contiguous run fits a single 32 KiB request on the AHCI backend.
// Small configuration files and low-memory fallback need no heap scratch.
const RUN: usize = 64;

pub(super) enum ChainError {
    Invalid,
    Storage,
    Allocation,
}

impl OrbitaDiskFs {
    /// Caller validates kind and size policy first. Check each sector against
    /// the allocation map before issuing I/O, then use only payloads whose
    /// predecessor actually linked to them. Never cache speculative bytes.
    pub(super) fn read_chain<D: SectorDevice>(
        &self,
        device: &mut D,
        inode: &Inode,
    ) -> Result<Vec<u8>, ChainError> {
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
        out.try_reserve_exact(length)
            .map_err(|_| ChainError::Allocation)?;
        let mut sector = [0u8; SECTOR];
        let mut scratch = Vec::new();
        let size = RUN.min(blocks) * SECTOR;
        let buf = if size > SECTOR && scratch.try_reserve_exact(size).is_ok() {
            scratch.resize(size, 0);
            &mut scratch[..]
        } else {
            &mut sector[..]
        };
        let mut max = buf.len() / SECTOR;
        let mut window = max;
        let mut block = inode.first_block;
        while out.len() < length {
            if !allocated(block) {
                return Err(ChainError::Invalid);
            }
            let cap = window.min((length - out.len()).div_ceil(BLOCK_PAYLOAD));
            let mut count = 1;
            while count < cap && block.checked_add(count as u32).is_some_and(allocated) {
                count += 1;
            }
            // An error may concern an unrelated sector in the lookahead.
            // Retry just the required sector. Once a bulk transfer fails,
            // avoid repeating it on every subsequent block of this file.
            if count > 1 && !device.read_sectors(block, &mut buf[..count * SECTOR]) {
                max = 1;
                count = 1;
            }
            if count == 1 && !device.read_sector(block, (&mut buf[..SECTOR]).try_into().unwrap()) {
                return Err(ChainError::Storage);
            }
            for data in buf[..count * SECTOR].as_chunks::<SECTOR>().0 {
                let next = u32::try_from(u64::from_le_bytes(data[..8].try_into().unwrap()))
                    .map_err(|_| ChainError::Invalid)?;
                let take = BLOCK_PAYLOAD.min(length - out.len());
                out.extend_from_slice(&data[8..8 + take]);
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
            Ok(out)
        } else {
            Err(ChainError::Invalid)
        }
    }
}
