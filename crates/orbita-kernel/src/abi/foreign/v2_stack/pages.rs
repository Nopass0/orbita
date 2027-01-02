//! One 2 MiB leaf table. Each bit tracks a complete group of private
//! pages. The two highest groups may share a shifted boundary. The bitmap
//! is local to a stopped process and never shared between CPUs.
use core::{
    cell::Cell,
    sync::atomic::{AtomicU64, Ordering},
};

#[cfg(feature = "test-win-bss")]
#[path = "pages/bss.rs"]
pub(crate) mod bss;

pub(crate) const BLOCK: u64 = 32 << 10;
pub(crate) const SIZE: u64 = BLOCK * u64::BITS as u64;

pub(crate) struct Pages {
    live: Cell<u64>,
    #[cfg(any(test, feature = "test-v2-stack-profile"))]
    faults: Cell<u32>,
    #[cfg(feature = "test-v2-stack-extent")]
    extended: bool,
}

impl Pages {
    /// The argument suffix must be present before the first user instruction.
    pub(crate) fn new(data: usize) -> Option<Self> {
        let count = (data as u64).max(1).div_ceil(BLOCK);
        let first = u64::from(u64::BITS).checked_sub(count)?;
        Some(Self {
            live: Cell::new(u64::MAX << first),
            #[cfg(any(test, feature = "test-v2-stack-profile"))]
            faults: Cell::new(0),
            #[cfg(feature = "test-v2-stack-extent")]
            extended: false,
        })
    }

    /// Called once on an uninstalled private stack, after image publication.
    /// Thirteen pages plus three ancestors fit one inline address buffer.
    /// Leave the old geometry when even a full logical stack would not fit.
    /// The fresh allocator still checks the actual budget at publication.
    #[cfg(feature = "test-v2-stack-extent")]
    pub(crate) fn for_command(arguments: usize, available: u64) -> Option<Self> {
        let mut plan = Self::new(arguments)?;
        plan.extended = (1..=4096).contains(&arguments) && available >= SIZE / 4096 + 3;
        Some(plan)
    }

    #[inline]
    fn extra(&self) -> u64 {
        #[cfg(feature = "test-v2-stack-extent")]
        if self.extended {
            return 5 * 4096;
        }
        0
    }

    /// Group 63 grows downwards into group 62. All earlier boundaries,
    /// the top of the stack and both guard regions remain fixed.
    #[inline]
    fn start(&self, group: u64) -> u64 {
        group * BLOCK - if group == 63 { self.extra() } else { 0 }
    }

    #[inline]
    fn group(&self, offset: u64) -> u64 {
        #[cfg(feature = "test-v2-stack-extent")]
        if offset >= self.start(63) {
            return 63;
        }
        offset / BLOCK
    }

    pub(crate) fn bytes(&self) -> u64 {
        let live = self.live.get();
        // The top group is always present. Once bit 62 becomes live,
        // both groups again contribute exactly two blocks in total.
        u64::from(live.count_ones()) * BLOCK
            + if live & (1 << 62) == 0 {
                self.extra()
            } else {
                0
            }
    }

    #[cfg(any(test, feature = "test-v2-stack-profile"))]
    pub(crate) fn faults(&self) -> u32 {
        self.faults.get()
    }

    /// Fill all missing groups of a previously authorized kernel transfer.
    /// No data pointer is exposed until every needed mapping has succeeded.
    pub(crate) fn transfer(
        &self,
        offset: u64,
        len: usize,
        mut publish: impl FnMut(u64, u64) -> bool,
    ) -> bool {
        let Some(end) = offset.checked_add(len as u64).filter(|end| *end <= SIZE) else {
            return false;
        };
        if len == 0 {
            return true;
        }
        let first = self.group(offset);
        let last = self.group(end - 1);
        let span = (u64::MAX << first) & (u64::MAX >> (63 - last));
        let mut missing = span & !self.live.get();
        while missing != 0 {
            let at = missing.trailing_zeros();
            let groups = (missing >> at).trailing_ones();
            let mask = (u64::MAX >> (64 - groups)) << at;
            let start = self.start(u64::from(at));
            let limit = self.start(u64::from(at + groups));
            if !publish(start, limit - start) {
                return false;
            }
            // Each publication is transactional. Retain prior successes on
            // allocation failure, but never mark the failed group present.
            self.live.set(self.live.get() | mask);
            missing &= !mask;
        }
        true
    }

    /// A miss in an already-present group cannot be repaired by retrying.
    pub(crate) fn fault(&self, offset: u64, publish: impl FnMut(u64, u64) -> bool) -> bool {
        if offset >= SIZE
            || self.live.get() & (1 << self.group(offset)) != 0
            || !self.transfer(offset, 1, publish)
        {
            return false;
        }
        #[cfg(any(test, feature = "test-v2-stack-profile"))]
        self.faults.set(self.faults.get() + 1);
        true
    }
}

/// The exception stack may only post one address to the active BSP owner.
/// Encode offset + 1 so the very first stack byte is representable.
pub(crate) struct Gate {
    owner: AtomicU64,
    pending: AtomicU64,
    #[cfg(feature = "test-win-bss")]
    bss_base: AtomicU64,
    #[cfg(feature = "test-win-bss")]
    bss_end: AtomicU64,
}

impl Gate {
    pub(crate) const fn new() -> Self {
        Self {
            owner: AtomicU64::new(0),
            pending: AtomicU64::new(0),
            #[cfg(feature = "test-win-bss")]
            bss_base: AtomicU64::new(0),
            #[cfg(feature = "test-win-bss")]
            bss_end: AtomicU64::new(0),
        }
    }

    pub(crate) fn arm(&self, root: u64) -> Option<Ticket<'_>> {
        if root == 0 || !root.is_multiple_of(4096) {
            return None;
        }
        self.owner
            .compare_exchange(0, root, Ordering::AcqRel, Ordering::Relaxed)
            .ok()?;
        Some(Ticket(self))
    }

    pub(crate) fn capture(&self, root: u64, offset: u64, error: u64) -> bool {
        offset < SIZE && self.post(root, offset, error)
    }

    fn post(&self, root: u64, offset: u64, error: u64) -> bool {
        matches!(error, 4 | 6)
            && root != 0
            && self.owner.load(Ordering::Acquire) == root
            && self
                .pending
                .compare_exchange(0, offset + 1, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
    }
}

pub(crate) struct Ticket<'a>(&'a Gate);

impl Ticket<'_> {
    pub(crate) fn take(&self) -> Option<u64> {
        // Only this BSP owns the stopped frame, with interrupts masked.
        let offset = self.0.pending.load(Ordering::Relaxed).checked_sub(1)?;
        self.0.pending.store(0, Ordering::Relaxed);
        Some(offset)
    }
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        self.0.pending.store(0, Ordering::Relaxed);
        #[cfg(feature = "test-win-bss")]
        {
            self.0.bss_end.store(0, Ordering::Release);
            self.0.bss_base.store(0, Ordering::Relaxed);
        }
        self.0.owner.store(0, Ordering::Release);
    }
}

#[cfg(test)]
#[path = "pages/tests.rs"]
mod tests;
