//! Cooperative chain validation and copy-on-write payload preparation.
//! No RAM pointer lives across ticks. The owner checks the file identity
//! before every call and either publishes once or abandons the reservation.
use super::*;

#[derive(Default)]
pub(super) struct ChainEdit {
    pub(super) old: Vec<u32>,
    next: u32,
    pub(super) chain: Vec<u32>,
    written: usize,
}

pub(super) enum Failure {
    Invalid,
    Io,
}

impl ChainEdit {
    pub(super) fn new(previous: Option<Inode>) -> Self {
        Self {
            next: previous.map_or(0, |inode| inode.first_block),
            ..Self::default()
        }
    }

    pub(super) fn abandon<D: SectorDevice>(&self, fs: &mut OrbitaDiskFs, dev: &mut D) -> bool {
        fs.free_blocks(&self.chain);
        fs.flush_bitmap(dev)
    }

    // None means prepared, Some(percent) asks the owner to yield to input.
    pub(super) fn advance<D: SectorDevice>(
        &mut self,
        fs: &mut OrbitaDiskFs,
        dev: &mut D,
        previous: Option<Inode>,
        bytes: &[u8],
        mut budget: usize,
    ) -> Result<Option<u8>, Failure> {
        let old = previous.map_or(0, |i| (i.size as usize).div_ceil(BLOCK_PAYLOAD));
        let count = bytes.len().div_ceil(BLOCK_PAYLOAD);
        if old > (fs.total_blocks - fs.data_start_block) as usize
            || u32::try_from(bytes.len()).is_err()
        {
            return Err(Failure::Invalid);
        }
        while budget > 0 && self.old.len() < old {
            let block = self.next;
            let mut sector = [0; SECTOR];
            if block < fs.data_start_block
                || block >= fs.total_blocks
                || bit_set(&fs.bitmap, block as usize)
                || fs.names.has_block(block)
                || !dev.read_sector(block, &mut sector)
            {
                return Err(Failure::Invalid);
            }
            self.old.push(block);
            self.next = u32::try_from(u64::from_le_bytes(sector[..8].try_into().unwrap()))
                .map_err(|_| Failure::Invalid)?;
            budget -= 1;
        }
        if self.old.len() == old {
            if self.next != 0 {
                return Err(Failure::Invalid);
            }
            if self.chain.is_empty() {
                self.chain = fs.alloc_blocks(count).ok_or(Failure::Io)?;
            }
            while budget > 0 && self.written < count {
                let n = OrbitaDiskFs::write_run(dev, &self.chain, self.written, bytes, budget)
                    .ok_or(Failure::Io)?;
                self.written += n;
                budget -= n;
            }
        }
        if self.old.len() != old || self.written != count {
            let percent = (self.old.len() + self.written) * 100 / (old + count);
            return Ok(Some(percent as u8));
        }
        Ok(None)
    }
}
