//! Windows private allocations use virtual page numbers as map keys.
//! Untouched bytes read as zero. A page materializes only when a write
//! would change it. No address in this range is ever executable.
use super::{Error, HEAP_BASE, PAGE, Reservation, Result};
use alloc::{collections::BTreeMap, vec::Vec};

pub(super) const BASE: u64 = HEAP_BASE - 64 * 1024 * 1024;
const GRANULARITY: u64 = 65536;
const BLOCK: usize = PAGE as usize;

#[derive(Default)]
pub(super) struct Sparse {
    ranges: Vec<Reservation>,
    pages: BTreeMap<u64, Vec<u8>>,
}

impl Sparse {
    pub fn reserve(&mut self, bytes: u64) -> Result<u64> {
        self.insert(bytes, true)
    }

    pub fn reserve_empty(&mut self, bytes: u64) -> Result<u64> {
        self.insert(bytes, false)
    }

    fn insert(&mut self, bytes: u64, committed: bool) -> Result<u64> {
        if self.ranges.len() >= 64 || bytes == 0 {
            return Err(Error::Limit);
        }
        let last = self.ranges.last().map_or(BASE, |span| span.range.end);
        let start = (last + GRANULARITY - 1) & !(GRANULARITY - 1);
        let size = bytes.checked_add(PAGE - 1).ok_or(Error::Limit)? & !(PAGE - 1);
        let end = start
            .checked_add(size)
            .filter(|end| *end <= HEAP_BASE)
            .ok_or(Error::Limit)?;
        self.ranges.try_reserve(1).map_err(|_| Error::Limit)?;
        self.ranges.push(Reservation::new(start..end, committed));
        Ok(start)
    }

    pub fn commit(&mut self, address: u64, length: u64) -> Result<u64> {
        let i = self.ranges.partition_point(|r| r.range.end <= address);
        let span = self.ranges.get_mut(i).ok_or(Error::Address)?;
        // Backing pages remain implicit zeroes until a nonzero write.
        span.commit(address, length, |_, _| true)
    }

    // Never recycle guest pointers. Keep a zero-length tombstone at
    // the prior end so the cumulative count and address bounds stand.
    pub fn release(&mut self, base: u64) -> bool {
        let Some(span) = self
            .ranges
            .iter_mut()
            .find(|span| span.range.start == base && !span.range.is_empty())
        else {
            return false;
        };
        let pages = span.range.start / PAGE..span.range.end / PAGE;
        self.pages.retain(|key, _| !pages.contains(key));
        *span = Reservation::new(span.range.end..span.range.end, false);
        true
    }

    pub fn committed(&self) -> u64 {
        self.pages.len() as u64 * PAGE
    }

    fn validate(&self, address: u64, len: usize) -> Result<()> {
        let index = self.ranges.partition_point(|r| r.range.end <= address);
        let range = self.ranges.get(index).ok_or(Error::Address)?;
        if !range.allows(address, len) {
            return Err(Error::Address);
        }
        Ok(())
    }

    pub fn load(&self, mut address: u64, mut output: &mut [u8]) -> Result<()> {
        self.validate(address, output.len())?;
        while !output.is_empty() {
            let offset = (address % PAGE) as usize;
            let n = output.len().min(BLOCK - offset);
            let (dst, rest) = output.split_at_mut(n);
            if let Some(page) = self.pages.get(&(address / PAGE)) {
                dst.copy_from_slice(&page[offset..offset + n])
            } else {
                dst.fill(0);
            }
            address += n as u64;
            output = rest;
        }
        Ok(())
    }

    pub fn store(&mut self, mut address: u64, mut input: &[u8], limit: u64) -> Result<()> {
        self.validate(address, input.len())?;
        while !input.is_empty() {
            let page_number = address / PAGE;
            let offset = (address % PAGE) as usize;
            let n = input.len().min(BLOCK - offset);
            let (src, rest) = input.split_at(n);
            if let Some(page) = self.pages.get_mut(&page_number) {
                page[offset..offset + n].copy_from_slice(src);
            } else if src.iter().any(|&v| v != 0) {
                if self.committed() + PAGE > limit {
                    return Err(Error::Limit);
                }
                let mut page = Vec::new();
                page.try_reserve_exact(BLOCK).map_err(|_| Error::Limit)?;
                page.resize(BLOCK, 0);
                page[offset..offset + n].copy_from_slice(src);
                self.pages.insert(page_number, page);
            }
            address += n as u64;
            input = rest;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_ranges_share_a_physical_budget_and_are_zeroed_on_demand() {
        let mut mem = Sparse::default();
        assert!(mem.reserve(u64::MAX).is_err());
        let base = mem.reserve(64 << 20).unwrap();
        assert_eq!(base, BASE);
        assert_eq!(mem.reserve(1), Err(Error::Limit));
        assert_eq!(mem.committed(), 0);
        let mut data = [9; 16];
        mem.load(HEAP_BASE - 16, &mut data).unwrap();
        assert_eq!(data, [0; 16]);
        mem.store(base + 1, &[0; 20], PAGE).unwrap();
        assert_eq!(mem.committed(), 0);
        mem.store(base + PAGE - 3, &[1; 16], 2 * PAGE).unwrap();
        mem.load(base + PAGE - 3, &mut data).unwrap();
        assert_eq!(data, [1; 16]);
        assert_eq!(mem.committed(), 2 * PAGE);
        assert_eq!(
            mem.store(HEAP_BASE - 5, b"other", 2 * PAGE),
            Err(Error::Limit)
        );
        assert_eq!(mem.load(HEAP_BASE - 15, &mut data), Err(Error::Address));
        assert_eq!(mem.load(u64::MAX, &mut data), Err(Error::Address));
    }

    #[test]
    fn independent_windows_allocations_do_not_overlap_or_bridge_gaps() {
        let mut mem = Sparse::default();
        let first = mem.reserve(3).unwrap();
        let second = mem.reserve(1).unwrap();
        assert_eq!(second - first, GRANULARITY);
        assert_eq!(mem.load(first + PAGE - 2, &mut [0; 3]), Err(Error::Address));
        assert_eq!(mem.store(second - 4, &[3; 7], PAGE), Err(Error::Address));
        mem.store(second, b"original", PAGE).unwrap();
        let mut bytes = [0; 8];
        mem.load(second, &mut bytes).unwrap();
        assert_eq!(&bytes, b"original");
    }
}
