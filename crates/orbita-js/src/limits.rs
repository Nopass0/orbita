//! Linear memory is charged to the whole browser. Charging the declared
//! maximum up front kept even tiny documents from opening a fourth tab.
//! Wasmi 2.0.6 allocates the initial buffer at its exact size and expands
//! it via Vec::try_reserve. Include the spare capacity from that doubling
//! in the budget, not just the bytes currently addressable by JavaScript.
use core::sync::atomic::{AtomicUsize, Ordering};
use wasmi::{
    ResourceLimiter,
    errors::{LimiterError, MemoryError},
};

const MIB: usize = 1 << 20;
const PAGE: usize = 16 * MIB;
const SHARED: usize = 48 * MIB;

pub(super) static TOTAL: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, Default)]
struct Charge {
    bytes: usize,
    capacity: usize,
}

pub(super) struct Limits {
    pool: &'static AtomicUsize,
    charge: Charge,
    previous: Charge,
}

impl Limits {
    pub(super) fn new(pool: &'static AtomicUsize) -> Self {
        Self {
            pool,
            charge: Charge::default(),
            previous: Charge::default(),
        }
    }

    fn undo(&mut self, previous: Charge) {
        let release = self.charge.capacity - previous.capacity;
        self.charge = previous;
        if release > 0 {
            self.pool.fetch_sub(release, Ordering::Relaxed);
        }
    }

    pub(super) fn pool(&self) -> &'static AtomicUsize {
        self.pool
    }

    /// Include the temporary output while the original store still exists.
    /// A failed reservation leaves the live realm and its allocation intact.
    pub(super) fn reserve_image(&self, size: usize) -> Option<Self> {
        let max = self.charge.capacity.checked_div(2)?.min(size);
        let mut used = self.pool.load(Ordering::Relaxed);
        loop {
            let bytes = max.min(SHARED.saturating_sub(used));
            if bytes < 64 * 1024 {
                return None;
            }
            match self.pool.compare_exchange_weak(
                used,
                used + bytes,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => {
                    return Some(Self {
                        pool: self.pool,
                        charge: Charge {
                            bytes,
                            capacity: bytes,
                        },
                        previous: Charge::default(),
                    });
                }
                Err(next) => used = next,
            }
        }
    }

    pub(super) fn shrink_image(&mut self, size: usize) {
        debug_assert!(size <= self.charge.capacity);
        self.undo(Charge {
            bytes: size,
            capacity: size,
        });
    }
    pub(super) fn reserved(&self) -> usize {
        self.charge.capacity
    }
}

impl Drop for Limits {
    fn drop(&mut self) {
        self.undo(Charge::default());
    }
}

impl ResourceLimiter for Limits {
    fn memory_growing(
        &mut self,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> Result<bool, LimiterError> {
        self.previous = self.charge;
        if current != self.charge.bytes
            || desired < current
            || desired > PAGE
            || maximum.is_some_and(|max| desired > max)
        {
            return Ok(false);
        }
        let mut capacity = self.charge.capacity;
        if desired > capacity {
            capacity = desired.max(capacity * 2);
            let extra = capacity - self.charge.capacity;
            if self
                .pool
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                    (used <= SHARED - extra).then_some(used + extra)
                })
                .is_err()
            {
                return Ok(false);
            }
        }
        self.charge = Charge {
            bytes: desired,
            capacity,
        };
        Ok(true)
    }

    fn memory_grow_failed(&mut self, _: &MemoryError) -> Result<(), LimiterError> {
        // Wasmi also calls this when a memory.grow crosses a fuel boundary.
        // A resumed instruction may then request exactly the same pages.
        self.undo(self.previous);
        Ok(())
    }

    fn table_growing(
        &mut self,
        _: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> Result<bool, LimiterError> {
        Ok(desired <= 4096 && maximum.is_none_or(|max| desired <= max))
    }

    fn instances(&self) -> usize {
        1
    }
    fn memories(&self) -> usize {
        1
    }
    fn tables(&self) -> usize {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charge_is_shared_and_a_failed_growth_can_resume_without_leaking_pages() {
        static USED: AtomicUsize = AtomicUsize::new(0);
        let usage = || USED.load(Ordering::Relaxed);
        let mut a = Limits::new(&USED);
        let mut b = Limits::new(&USED);
        let mut c = Limits::new(&USED);
        let mut d = Limits::new(&USED);
        for memory in [&mut a, &mut b, &mut c] {
            assert!(memory.memory_growing(0, 8 * MIB, Some(PAGE)).unwrap());
            assert!(memory.memory_growing(8 * MIB, 9 * MIB, Some(PAGE)).unwrap());
        }
        assert_eq!(usage(), SHARED);
        assert!(!d.memory_growing(0, MIB, None).unwrap());
        assert!(c.memory_growing(9 * MIB, PAGE, Some(PAGE)).unwrap());
        assert!(!c.memory_growing(PAGE, PAGE + 65536, None).unwrap());
        drop(c);
        assert_eq!(usage(), 2 * PAGE);
        assert!(d.memory_growing(0, 4 * MIB, None).unwrap());
        assert!(!d.memory_growing(4 * MIB, 5 * MIB, Some(4 * MIB)).unwrap());
        assert!(d.memory_growing(4 * MIB, 6 * MIB, None).unwrap());
        d.memory_grow_failed(&MemoryError::OutOfFuel { required_fuel: 32 })
            .unwrap();
        assert_eq!(usage(), 36 * MIB);
        assert!(d.memory_growing(4 * MIB, 6 * MIB, None).unwrap());
        assert_eq!(usage(), 40 * MIB);
        drop((a, b, d));
        assert_eq!(usage(), 0);
    }
}
