//! Optional, single-BSP observation of a fatal CPL3 exception. The fault
//! handler never follows user pointers or stores the faulting addresses.
//! Only one fixed-size category tuple survives a return through the gate.
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

static OWNER: AtomicU64 = AtomicU64::new(0);
static BOTTOM: AtomicU64 = AtomicU64::new(0);
static SIZE: AtomicU64 = AtomicU64::new(0);
static RESULT: AtomicU32 = AtomicU32::new(0);

/// A single entry into a private root, including any timer preemption.
pub struct Watch(());

impl Watch {
    /// # Safety
    /// Only the BSP may arm this gate, once per non-nested user entry.
    /// The root and fixed stack bounds must belong to that entry. Drop the
    /// guard before another address space is allowed to run on the BSP.
    pub unsafe fn begin(root: u64, bottom: u64, size: u64) -> Self {
        RESULT.store(0, Ordering::Relaxed);
        BOTTOM.store(bottom, Ordering::Relaxed);
        SIZE.store(size, Ordering::Relaxed);
        OWNER.store(root, Ordering::Release);
        Self(())
    }

    /// Kind, access, target zone and stack-pointer zone. All zeroes if the
    /// entry returned without an observed CPU exception.
    pub fn finish(self) -> [u8; 4] {
        RESULT.load(Ordering::Acquire).to_le_bytes()
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        OWNER.store(0, Ordering::Release);
        BOTTOM.store(0, Ordering::Relaxed);
        SIZE.store(0, Ordering::Relaxed);
        RESULT.store(0, Ordering::Relaxed);
    }
}

// Distinguish low-page accesses and the 64 KiB on each side of the fixed
// stack's lower edge. A stack-relative zone is not proof of stack exhaustion.
fn zone(address: u64, bottom: u64, size: u64) -> u8 {
    const EDGE: u64 = 64 << 10;
    if address < 4096 {
        1
    } else if address < bottom && bottom - address <= EDGE {
        2
    } else if let Some(offset) = address.checked_sub(bottom).filter(|&n| n < size) {
        if offset < EDGE { 3 } else { 4 }
    } else {
        5
    }
}

// Called only on the fatal CPL3 path, after any ordinary page repair failed.
pub(crate) fn record(root: u64, vector: u64, error: u64, address: u64, rsp: u64) -> bool {
    if root == 0 || OWNER.load(Ordering::Acquire) != root {
        return false;
    }
    let bottom = BOTTOM.load(Ordering::Relaxed);
    let size = SIZE.load(Ordering::Relaxed);
    let kind = match vector {
        6 => 1,                    // #UD
        13 if error == 0x1a => 2,  // #GP referring to IDT entry 3
        13 => 3,                   // other #GP
        14 if error & 1 == 0 => 4, // #PF, non-present
        14 => 5,                   // #PF, protection
        _ => 6,
    };
    let (access, target) = if vector == 14 {
        let access = if error & 16 != 0 {
            3
        } else if error & 2 != 0 {
            2
        } else {
            1
        };
        (access, zone(address, bottom, size))
    } else {
        (0, 0)
    };
    let summary = [kind, access, target, zone(rsp, bottom, size)];
    RESULT.store(u32::from_le_bytes(summary), Ordering::Release);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: u64 = 4 << 20;
    const SIZE_BYTES: u64 = 2 << 20;

    #[test]
    fn stack_zones_are_half_open_and_wrap_safe() {
        let classify = |address| zone(address, BASE, SIZE_BYTES);
        for (address, expected) in [
            (0, 1),
            (4095, 1),
            (4096, 5),
            (BASE - 65537, 5),
            (BASE - 65536, 2),
            (BASE - 1, 2),
            (BASE, 3),
            (BASE + 65535, 3),
            (BASE + 65536, 4),
            (BASE + SIZE_BYTES - 1, 4),
            (BASE + SIZE_BYTES, 5),
            (u64::MAX, 5),
        ] {
            assert_eq!(classify(address), expected);
        }
    }

    #[test]
    fn only_the_armed_entry_can_supply_a_fatal_category() {
        // SAFETY: a single test owns all simulated entries in this module.
        let begin = || unsafe { Watch::begin(0x1000, BASE, SIZE_BYTES) };
        assert!(!record(0x1000, 6, 0, 0, BASE));
        let empty = begin();
        assert!(!record(0x2000, 14, 6, BASE - 8, BASE));
        assert_eq!(empty.finish(), [0; 4]);
        for (vector, error, addr, rsp, expected) in [
            (14, 6, BASE - 8, BASE, [4, 2, 2, 3]),
            (14, 4, 8, BASE - 32, [4, 1, 1, 2]),
            (14, 21, BASE, BASE + 65536, [5, 3, 3, 4]),
            (14, 7, u64::MAX, BASE, [5, 2, 5, 3]),
            (13, 0x1a, 0, BASE + 65536, [2, 0, 0, 4]),
            (13, 0, u64::MAX, BASE, [3, 0, 0, 3]),
            (6, 0, BASE, BASE, [1, 0, 0, 3]),
            (8, 0, BASE, BASE, [6, 0, 0, 3]),
        ] {
            let watch = begin();
            assert!(record(0x1000, vector, error, addr, rsp));
            assert_eq!(watch.finish(), expected);
            assert!(!record(0x1000, vector, error, addr, rsp));
        }
        drop(begin());
        assert_eq!(begin().finish(), [0; 4]);
    }
}
