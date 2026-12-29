//! The beginning of a chain is frequently contiguous. Keep its start and
//! length inline. A fragmented suffix still supports constant-time lookups.
//! Entries are appended only after the chain walker checks each predecessor.
use super::ChainError;
use alloc::vec::Vec;

pub(in crate::diskfs) struct SectorMap {
    first: u32,
    contiguous: u32,
    suffix: Vec<u32>,
}

impl SectorMap {
    pub(super) fn new(first: u32) -> Self {
        Self {
            first,
            contiguous: 0,
            suffix: Vec::new(),
        }
    }

    pub(super) fn record(&mut self, block: u32, blocks: usize) -> Result<(), ChainError> {
        if self.suffix.is_empty() {
            if self.first.checked_add(self.contiguous) == Some(block) {
                self.contiguous = self.contiguous.checked_add(1).ok_or(ChainError::Invalid)?;
                return Ok(());
            }
            // Reserve once, only for the suffix. Never materialize copies
            // of the verified prefix, even if the last sector is disjoint.
            let left = blocks
                .checked_sub(self.contiguous as usize)
                .ok_or(ChainError::Invalid)?;
            self.suffix
                .try_reserve_exact(left)
                .map_err(|_| ChainError::Allocation)?;
        }
        self.suffix.push(block);
        Ok(())
    }

    pub(in crate::diskfs) fn sector(&self, index: usize) -> Option<u32> {
        if index < self.contiguous as usize {
            self.first.checked_add(index as u32)
        } else {
            self.suffix.get(index - self.contiguous as usize).copied()
        }
    }

    /// The first sector is already known. Do not extend a request past a
    /// discontinuity. The caller checks each successor again on reread.
    pub(in crate::diskfs) fn run(&self, index: usize, first: u32, max: usize) -> usize {
        if index < self.contiguous as usize {
            return max.min(self.contiguous as usize - index);
        }
        let mut count = 1;
        while count < max
            && first
                .checked_add(count as u32)
                .is_some_and(|next| self.sector(index + count) == Some(next))
        {
            count += 1;
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contiguous_large_chain_and_a_disjoint_tail_do_not_duplicate_the_prefix() {
        let n = 125_978_938usize.div_ceil(crate::diskfs::BLOCK_PAYLOAD);
        let mut map = SectorMap::new(2000);
        for i in 0..n {
            assert!(map.record(2000 + i as u32, n + 1).is_ok());
        }
        assert_eq!(map.suffix.capacity(), 0);
        assert_eq!(map.sector(n), None);
        assert_eq!(map.sector(usize::MAX), None);
        assert!(map.record(1050, n + 1).is_ok());
        assert_eq!(map.contiguous, n as u32);
        assert_eq!(&map.suffix[..], &[1050]);
        assert_eq!(map.sector(n), Some(1050));
        assert_eq!(map.sector(n + 1), None);
        assert_eq!(map.run(n - 10, 2000 + n as u32 - 10, 128), 10);
    }

    #[test]
    fn every_split_and_request_limit_agrees_with_explicit_addresses() {
        for split in 1..=19 {
            let sectors: Vec<u32> = (0..19)
                .map(|i| {
                    if i < split {
                        u32::MAX - 19 + i
                    } else {
                        200 - (i / 4) * 8 + i % 4
                    }
                })
                .collect();
            let mut map = SectorMap::new(sectors[0]);
            for &block in &sectors {
                assert!(map.record(block, sectors.len()).is_ok());
            }
            assert_eq!(map.contiguous, split);
            for (index, &first) in sectors.iter().enumerate() {
                assert_eq!(map.sector(index), Some(first));
                for max in 1..=20 {
                    let expected = sectors[index..]
                        .iter()
                        .take(max)
                        .enumerate()
                        .take_while(|&(n, &lba)| first.checked_add(n as u32) == Some(lba))
                        .count();
                    assert_eq!(map.run(index, first, max), expected);
                }
            }
            assert_eq!(map.sector(sectors.len()), None);
        }
    }
}
