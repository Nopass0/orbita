//! Temporary allowance for the pinned primary. No new buffers are created
//! here. A slot can grow only on a miss, after checking the heap reserve.
use super::{BLOCK, Recent, SECTOR, Slot};

const NORMAL: usize = 256;
const COLD: usize = 512;
const BUDGET: usize = 170 << 20;
// Round each transfer buffer up to a frame and allow space for the
// transient old and new directories while the deque grows.
const COST: usize = (BLOCK + SECTOR).next_multiple_of(4096) + 2 * size_of::<Slot>();

impl Recent {
    pub(in crate::profile::pages) fn blocks(&self) -> usize {
        self.slots.len() + 1
    }

    pub(in crate::profile::pages) fn extend_cold(&mut self, saved: usize, used: usize) -> bool {
        if self.limit != NORMAL - 1
            || saved < (COLD - NORMAL) * COST
            || used.checked_add(COLD * COST).is_none_or(|n| n > BUDGET)
        {
            return false;
        }
        self.limit = COLD - 1;
        true
    }

    pub(super) fn has_space(&self, free: usize) -> bool {
        free >= BUDGET + COST
    }

    pub(in crate::profile::pages) fn finish_first(&mut self) {
        self.limit = self.limit.min(NORMAL - 1);
        // Drop the least recent buffers. Keep directory capacity to avoid
        // a fallible allocation on the frame submission path.
        self.slots.truncate(self.limit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primary_window512_needs_real_savings_and_never_reserves_ahead() {
        let mut w = Recent::new(NORMAL);
        let room = (COLD - NORMAL) * COST;
        assert!(!w.extend_cold(room - 1, 0));
        assert!(!w.extend_cold(room, usize::MAX));
        assert!(!w.extend_cold(room, BUDGET - COLD * COST + 1));
        assert!(w.extend_cold(room, BUDGET - COLD * COST));
        assert_eq!(w.blocks(), 1);
        assert_eq!(w.slots.capacity(), 0);
        assert!(!w.has_space(BUDGET + COST - 1));
        assert!(w.has_space(BUDGET + COST));
        assert!(!w.extend_cold(room, 0));
        w.finish_first();
        assert_eq!(w.limit, NORMAL - 1);
        assert_eq!(w.blocks(), 1);
    }
}
