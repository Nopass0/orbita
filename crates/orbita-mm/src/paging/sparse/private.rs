//! Private fork state is kept in the software-defined PTE bits. The CPU
//! never sees a writable leaf while two roots still share the same bytes.
use super::{ADDR_MASK, NO_EXEC, USER, WRITABLE};

// A protected private page may stay shared across PROT_NONE, R or RX. Only
// a subsequent request for private write permission may restore ON_WRITE.
const FORK: u64 = 1 << 10;
const ON_WRITE: u64 = 1 << 11;
const ACCESS: u64 = USER | WRITABLE | NO_EXEC;
const STATE: u64 = FORK | ON_WRITE;

pub(super) fn borrowed(entry: u64) -> bool {
    cfg!(any(test, feature = "private-fork")) && entry & STATE != 0
}

// An independent, eager copy has no alias left. Restore the logical
// RW permission only when this specific leaf would trap a first write.
pub(super) fn copy_flags(entry: u64) -> u64 {
    let flags = entry & super::COPY_FLAGS;
    if borrowed(entry) && pending(entry) {
        flags | WRITABLE
    } else {
        flags
    }
}

pub(super) fn permissions(old: u64, mut flags: u64) -> u64 {
    if borrowed(old) {
        flags |= FORK;
        if flags & WRITABLE != 0 {
            flags = (flags & !WRITABLE) | ON_WRITE | NO_EXEC;
        }
    }
    (old & ADDR_MASK) | flags
}

// Only a sole, writable NX leaf or a previously protected RW leaf can
// participate. A writable shared alias is never a private source.
pub(super) fn fork_source(entry: u64, extra: usize) -> bool {
    (entry & (ACCESS | STATE) == ACCESS && extra == 0) || pending(entry)
}

pub(super) fn pending(entry: u64) -> bool {
    entry & (ACCESS | STATE) == USER | NO_EXEC | STATE
}

#[cfg(any(test, feature = "private-fork"))]
pub(super) const DEFERRED: u64 = super::PRESENT | super::PRIVATE | USER | NO_EXEC | STATE;

#[cfg(any(test, feature = "private-fork"))]
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

#[cfg(any(test, feature = "private-fork"))]
static RESERVED: AtomicUsize = AtomicUsize::new(0);

/// Committed future copies in active and parked sparse families.
/// The BSP owns all allocation decisions. Subtract this from unreserved
/// capacity at admission, including when swapping to a new active root.
#[cfg(any(test, feature = "private-fork"))]
pub fn pending_writes() -> usize {
    RESERVED.load(Relaxed)
}

#[cfg(any(test, feature = "private-fork"))]
#[derive(Default)]
pub(super) struct Reservations(pub(super) usize);

#[cfg(any(test, feature = "private-fork"))]
impl Reservations {
    pub(super) fn reserve(&mut self, count: usize) {
        // Only reached after admission and the alias count overflow check.
        RESERVED.fetch_add(count, Relaxed);
        self.0 += count;
    }

    pub(super) fn release(&mut self) {
        self.0 -= 1;
        RESERVED.fetch_sub(1, Relaxed);
    }
}

#[cfg(any(test, feature = "private-fork"))]
impl Drop for Reservations {
    fn drop(&mut self) {
        RESERVED.fetch_sub(self.0, Relaxed);
    }
}
