//! Geometry for the reserved xHCI DMA area below the 4 GiB boundary.
//! No allocations or memory accesses are made by this module. The owner
//! supplies an exclusive range of firmware-reserved physical pages.

/// xHCI page size supported by the current host driver.
pub const PAGE: usize = 4096;
/// More than one controller may share the low-memory reservation.
pub const MAX_PAGES: usize = 2048;

/// Number of 4 KiB scratchpad buffers encoded by HCSPARAMS2.
pub const fn scratchpads(hcs2: u32) -> usize {
    (((hcs2 >> 21) & 31) << 5 | (hcs2 >> 27)) as usize
}

/// Additional reserve for one xHCI function with a high kernel heap.
/// Missing capabilities require a conservative reservation. HCCPARAMS1.AC64
/// is checked again by the controller after ownership transfer.
pub fn reserve_pages(hcc: Option<u32>, hcs2: Option<u32>, force_32: bool) -> usize {
    if !force_32 && hcc.is_some_and(|cap| cap != u32::MAX && cap & 1 != 0) {
        return 0;
    }
    // 2 MiB for slot/command/event rings, endpoint buffers, and contexts.
    512 + hcs2.filter(|&cap| cap != u32::MAX).map_or(0, scratchpads)
}

/// Exclusive reservation within a [Pool]. Move it back to the pool only
/// after the controller has stopped accessing these physical pages.
#[must_use]
pub struct Lease {
    base: u64,
    first: usize,
    count: usize,
}

impl Lease {
    /// Physical address of this contiguous, page-aligned span.
    pub fn address(&self) -> u64 {
        self.base + (self.first * PAGE) as u64
    }
}

/// Reusable low-memory frames for control, interrupt and bulk transfers.
pub struct Pool {
    base: u64,
    pages: usize,
    used: [u64; MAX_PAGES / 64],
}

impl Pool {
    /// Validate an entire reservation including the last byte of the last page.
    pub fn new(base: u64, pages: usize) -> Option<Self> {
        if !(1..=MAX_PAGES).contains(&pages)
            || base == 0
            || !base.is_multiple_of(PAGE as u64)
            || base.checked_add((pages * PAGE) as u64)? > 1 << 32
        {
            return None;
        }
        Some(Self {
            base,
            pages,
            used: [0; MAX_PAGES / 64],
        })
    }

    /// Allocate a physically aligned span, returning no partial reservation
    /// when the pool is exhausted or fragmented.
    pub fn take(&mut self, size: usize, align: usize) -> Option<Lease> {
        if !(1..=65536).contains(&size)
            || !(PAGE..=65536).contains(&align)
            || !align.is_power_of_two()
        {
            return None;
        }
        let count = size.div_ceil(PAGE);
        let stride = align / PAGE;
        let start = (self.base as usize).wrapping_neg() % align / PAGE;
        let end = self.pages.checked_sub(count)?;
        for first in (start..=end).step_by(stride) {
            if (first..first + count).any(|i| self.used[i / 64] & (1 << (i % 64)) != 0) {
                continue;
            }
            for i in first..first + count {
                self.used[i / 64] |= 1 << (i % 64);
            }
            return Some(Lease {
                base: self.base,
                first,
                count,
            });
        }
        None
    }

    /// Recycle the lease. A lease from another reservation is rejected.
    pub fn release(&mut self, lease: Lease) {
        assert_eq!(self.base, lease.base);
        assert!(lease.first + lease.count <= self.pages);
        for i in lease.first..lease.first + lease.count {
            self.used[i / 64] &= !(1 << (i % 64));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    #[test]
    fn reserves_only_for_a_narrow_or_unknown_controller() {
        assert_eq!(reserve_pages(Some(1), Some(0), false), 0);
        assert_eq!(reserve_pages(None, None, false), 512);
        assert_eq!(reserve_pages(Some(u32::MAX), Some(u32::MAX), false), 512);
        assert_eq!(reserve_pages(Some(1), Some(1 << 27), true), 513);
        assert_eq!(reserve_pages(Some(0), Some(1 << 21 | 7 << 27), false), 551);
        assert_eq!(scratchpads(u32::MAX), 1023);
    }

    #[test]
    fn never_crosses_four_gib_or_a_bulk_transfer_boundary() {
        assert!(Pool::new(0, 32).is_none());
        assert!(Pool::new(1, 32).is_none());
        assert!(Pool::new(0xffff_f000, 2).is_none());
        assert!(Pool::new(0x1000, MAX_PAGES + 1).is_none());
        assert!(Pool::new(u64::MAX - 4095, 1).is_none());
        let mut pool = Pool::new(0xfffe_1000, 31).unwrap();
        let bulk = pool.take(65536, 65536).unwrap();
        assert_eq!(bulk.address(), 0xffff_0000);
        assert!(pool.take(65536, 65536).is_none());
        let small = pool.take(4097, PAGE).unwrap();
        assert_eq!(small.address(), 0xfffe_1000);
        pool.release(bulk);
        assert_eq!(pool.take(65536, 65536).unwrap().address(), 0xffff_0000);
        pool.release(small);
    }

    #[test]
    fn burst_hotplug_reuses_pages_without_overlapping_live_leases() {
        let mut pool = Pool::new(0x11000, 87).unwrap();
        assert!(pool.take(0, PAGE).is_none());
        assert!(pool.take(65537, PAGE).is_none());
        assert!(pool.take(PAGE, 6000).is_none());
        let pages: Vec<_> = (0..87).map(|_| pool.take(PAGE, PAGE).unwrap()).collect();
        assert!(pool.take(1, PAGE).is_none());
        for (i, lease) in pages.into_iter().enumerate() {
            assert_eq!(lease.address(), 0x11000 + (i * PAGE) as u64);
            if (63..79).contains(&i) {
                pool.release(lease);
            }
        }
        for _ in 0..500 {
            let burst = pool.take(65536, 65536).unwrap();
            assert_eq!(burst.address(), 0x50000);
            assert!(pool.take(PAGE, PAGE).is_none());
            pool.release(burst);
        }
    }
}
