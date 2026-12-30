//! Keep one verified, immutable system volume alive briefly across process
//! exits. CheckedSource remains the only lookup, including its live mount
//! and ownership checks. There is deliberately no getter on this type.
use alloc::{sync::Arc, vec::Vec};

type Volume = Arc<Vec<u8>>;
const GRACE_MS: u64 = 30_000;

pub(super) struct Hold<const SIZE: usize> {
    volume: Option<Volume>,
    idle_since: Option<u64>,
}

impl<const SIZE: usize> Hold<SIZE> {
    pub(super) const fn empty() -> Self {
        Self { volume: None, idle_since: None }
    }

    // Return any displaced buffer to the caller for destruction *after*
    // releasing the slot lock. Never copy the contents or grow a collection.
    pub(super) fn remember(&mut self, version: &Volume, free: usize) -> Option<Volume> {
        self.idle_since = None;
        if free < SIZE.saturating_mul(4) || version.len() != SIZE || version.capacity() > SIZE {
            return self.volume.take();
        }
        self.volume.replace(Arc::clone(version))
    }

    pub(super) fn collect(&mut self, now_ms: u64, free: usize) -> Option<Volume> {
        let version = self.volume.as_ref()?;
        if free >= SIZE.saturating_mul(4) {
            if Arc::strong_count(version) > 1 {
                self.idle_since = None;
                return None;
            }
            let start = *self.idle_since.get_or_insert(now_ms);
            if now_ms.checked_sub(start).is_some_and(|elapsed| elapsed < GRACE_MS) {
                return None;
            }
        }
        self.idle_since = None;
        self.volume.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn verified_reference_survives_close_then_expires_without_another_launch() {
        let mut slot = Hold::<4>::empty();
        let version = Arc::new(vec![7; 4]);
        let witness = Arc::downgrade(&version);
        assert!(slot.remember(&version, 16).is_none());
        assert!(Arc::ptr_eq(&version, &witness.upgrade().unwrap()));
        assert_eq!(Arc::strong_count(&version), 2);
        drop(version);
        assert!(slot.collect(10, 16).is_none());
        assert!(slot.collect(10 + GRACE_MS - 1, 16).is_none());
        let displaced = slot.collect(10 + GRACE_MS, 16).unwrap();
        assert!(witness.upgrade().is_some());
        drop(displaced);
        assert!(witness.upgrade().is_none());
        assert!(slot.collect(u64::MAX, 16).is_none());
    }

    #[test]
    fn active_reader_resets_idle_timer_and_retains_its_own_version_under_pressure() {
        let mut slot = Hold::<4>::empty();
        let v = Arc::new(vec![9; 4]);
        let witness = Arc::downgrade(&v);
        drop(slot.remember(&v, 16));
        drop(v);
        assert!(slot.collect(0, 16).is_none());
        let reader = witness.upgrade().unwrap();
        assert!(slot.collect(GRACE_MS, 16).is_none());
        drop(reader);
        assert!(slot.collect(GRACE_MS + 1, 16).is_none());
        let reader = witness.upgrade().unwrap();
        let displaced = slot.collect(GRACE_MS + 2, 15).unwrap();
        assert!(Arc::ptr_eq(&reader, &displaced));
        drop(displaced);
        assert_eq!(reader.as_slice(), &[9; 4]);
        drop(reader);
        assert!(witness.upgrade().is_none());
    }

    #[test]
    fn one_slot_only_and_no_admission_with_extra_capacity_or_a_small_heap() {
        let mut slot = Hold::<4>::empty();
        let a = Arc::new(vec![1; 4]);
        let b = Arc::new(vec![2; 4]);
        assert!(slot.remember(&a, 15).is_none());
        assert_eq!(Arc::strong_count(&a), 1);
        assert!(slot.remember(&a, 16).is_none());
        assert!(Arc::ptr_eq(&a, &slot.remember(&b, 16).unwrap()));
        let mut large = Vec::with_capacity(8);
        large.resize(4, 1);
        let large = Arc::new(large);
        assert!(Arc::ptr_eq(&b, &slot.remember(&large, 16).unwrap()));
        assert_eq!(Arc::strong_count(&large), 1);
        let short = Arc::new(vec![3; 3]);
        assert!(slot.remember(&short, 16).is_none());
        assert_eq!(Arc::strong_count(&short), 1);
    }

    #[test]
    fn backwards_clock_cannot_pin_idle_bytes_indefinitely() {
        let mut slot = Hold::<4>::empty();
        drop(slot.remember(&Arc::new(vec![1; 4]), 16));
        assert!(slot.collect(50, 16).is_none());
        assert!(slot.collect(49, 16).is_some());
    }
}
