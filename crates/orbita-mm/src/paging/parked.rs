//! Bounded inactive address spaces. The last index is reserved for
//! atomic image replacement. Ordinary children pay for storage on demand.
use super::alloc::vec::Vec;

/// Stable slot numbers for a stopped family. A process with no children
/// and an image replacement need no allocation for the slot table.
pub struct Slots<T, const N: usize> {
    children: Vec<Option<T>>,
    exchange: Option<T>,
}

impl<T, const N: usize> Default for Slots<T, N> {
    fn default() -> Self {
        Self {
            children: Vec::new(),
            exchange: None,
        }
    }
}

impl<T, const N: usize> Slots<T, N> {
    /// Look up a zero-based slot without growing the table. Only an
    /// allocated entry or the reserved exchange position can be returned.
    pub fn get(&self, index: usize) -> Option<&Option<T>> {
        if index >= N {
            return None;
        }
        if index + 1 == N {
            Some(&self.exchange)
        } else {
            self.children.get(index)
        }
    }

    /// Reserve a position for a root, retaining all earlier owners if
    /// allocation fails. No stored root contains a pointer into this vector.
    pub fn get_mut(&mut self, index: usize) -> Option<&mut Option<T>> {
        if index >= N {
            return None;
        }
        if index + 1 == N {
            return Some(&mut self.exchange);
        }
        let end = index + 1;
        if end > self.children.len() {
            self.children.try_reserve(end - self.children.len()).ok()?;
            self.children.resize_with(end, || None);
        }
        self.children.get_mut(index)
    }

    /// Release an occupied root once. Discard of a valid but unallocated
    /// child succeeds without an allocation, even during rollback.
    pub fn discard(&mut self, index: usize) -> Option<()> {
        if index >= N {
            return None;
        }
        if index + 1 == N {
            drop(self.exchange.take());
        } else if let Some(slot) = self.children.get_mut(index) {
            drop(slot.take());
        }
        Some(())
    }

    /// Enumerate allocated positions and the exchange slot for accounting.
    /// The indices of this iterator are not external slot numbers.
    pub fn iter(&self) -> impl Iterator<Item = &Option<T>> {
        self.children.iter().chain(core::iter::once(&self.exchange))
    }

    /// Allow all roots to be dropped before their common lease is returned.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Option<T>> {
        self.children
            .iter_mut()
            .chain(core::iter::once(&mut self.exchange))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::Cell;

    #[test]
    fn probes_discard_and_atomic_exchange_keep_a_childless_table_small() {
        type Table = Slots<[u64; 8], 128>;
        let mut slots = Table::default();
        assert_eq!(size_of::<Table>(), size_of::<Slots<[u64; 8], 7>>());
        assert!(slots.get(126).is_none());
        assert_eq!(slots.discard(126), Some(()));
        *slots.get_mut(127).unwrap() = Some([31; 8]);
        assert_eq!(slots.get(127), Some(&Some([31; 8])));
        assert_eq!(slots.iter().flatten().count(), 1);
        assert_eq!(slots.children.capacity(), 0);
        for bad in [128, 4096, usize::MAX] {
            assert!(slots.get(bad).is_none());
            assert!(slots.get_mut(bad).is_none());
            assert_eq!(slots.discard(bad), None);
        }
        assert_eq!(slots.children.capacity(), 0);
        assert_eq!(slots.discard(127), Some(()));
        assert!(!slots.iter().any(Option::is_some));
        let mut empty = Slots::<u8, 0>::default();
        assert!(empty.get_mut(0).is_none());
        assert!(empty.discard(0).is_none());
    }

    #[test]
    fn growth_holes_reuse_and_teardown_do_not_misattribute_or_double_drop_roots() {
        struct Root<'a>(usize, &'a Cell<usize>);
        impl Drop for Root<'_> {
            fn drop(&mut self) {
                self.1.set(self.1.get() + 1);
            }
        }
        let drops = Cell::new(0);
        let mut slots = Slots::<Root<'_>, 128>::default();
        for n in [127, 0, 5, 6, 24, 126] {
            *slots.get_mut(n).unwrap() = Some(Root(n, &drops));
        }
        for n in [0, 5, 6, 24, 126, 127] {
            assert_eq!(slots.get(n).unwrap().as_ref().unwrap().0, n);
        }
        assert_eq!(slots.iter().flatten().count(), 6);
        assert_eq!(drops.get(), 0);
        assert_eq!(slots.discard(6), Some(()));
        assert_eq!(slots.discard(6), Some(()));
        assert_eq!(drops.get(), 1);
        *slots.get_mut(6).unwrap() = Some(Root(200, &drops));
        assert_eq!(slots.get(6).unwrap().as_ref().unwrap().0, 200);
        for root in slots.iter_mut() {
            drop(root.take());
        }
        assert_eq!(drops.get(), 7);
        drop(slots);
        assert_eq!(drops.get(), 7);
    }
}
