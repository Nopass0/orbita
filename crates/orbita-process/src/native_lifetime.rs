//! Lifetime identities for the current single-slot native ELF runtime.
//!
//! These are kernel-generated reservations, not PIDs, syscall handles or
//! proof of an initialized user address space.

use core::{
    num::NonZeroU64,
    sync::atomic::{AtomicU64, Ordering},
};

const RESERVED: u64 = u64::MAX;

/// Identity assigned to an attempted native run within one kernel boot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExecutionId(NonZeroU64);

impl ExecutionId {
    /// Return the nonzero sequential value for trusted kernel diagnostics.
    pub const fn get(self) -> u64 { self.0.get() }
}

/// An execution reservation could not be issued.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BeginError {
    /// Another run owns the shared image region.
    Busy,
    /// No fresh, nonreserved identifier remains.
    Exhausted,
}

/// Serializes native runs while they use a single load region and ABI globals.
///
/// The identifying counter never wraps. A failed begin never alters an
/// existing reservation. Returning from the owner, including an ordinary
/// error path, drops the guard and makes the region available again.
pub struct ExecutionGate {
    last: AtomicU64,
    active: AtomicU64,
}

impl Default for ExecutionGate {
    /// Build a gate in the idle state.
    fn default() -> Self { Self::new() }
}

impl ExecutionGate {
    /// Create an idle gate with no identities allocated.
    pub const fn new() -> Self {
        Self { last: AtomicU64::new(0), active: AtomicU64::new(0) }
    }

    /// Reserve the only slot before touching the shared image region.
    ///
    /// Returns a guard with a fresh ID or an explicit busy/exhausted error.
    /// A guard is not an authority to accept guest pointers; the exec
    /// adapter must separately verify ring-3 state before doing so.
    pub fn begin(&self) -> Result<Execution<'_>, BeginError> {
        self.active.compare_exchange(0, RESERVED, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| BeginError::Busy)?;
        let next = self.last.load(Ordering::Relaxed).checked_add(1)
            .filter(|&id| id != RESERVED).and_then(NonZeroU64::new);
        let Some(next) = next else {
            self.active.store(0, Ordering::Release);
            return Err(BeginError::Exhausted);
        };
        self.last.store(next.get(), Ordering::Relaxed);
        self.active.store(next.get(), Ordering::Release);
        Ok(Execution { gate: self, id: ExecutionId(next) })
    }

    /// Observe the current reservation, excluding the internal transition.
    ///
    /// This is a snapshot, not a lease or proof that guest code has entered.
    pub fn current(&self) -> Option<ExecutionId> {
        let id = self.active.load(Ordering::Acquire);
        (id != RESERVED).then_some(id).and_then(NonZeroU64::new).map(ExecutionId)
    }
}

/// Exclusive owner of the shared native load slot for a scoped run.
#[must_use = "dropping the guard releases the native execution slot"]
pub struct Execution<'a> {
    gate: &'a ExecutionGate,
    id: ExecutionId,
}

impl Execution<'_> {
    /// Return the kernel-owned identity for this reservation.
    pub const fn id(&self) -> ExecutionId { self.id }
}

impl Drop for Execution<'_> {
    /// Release the slot after the owner has finished teardown.
    fn drop(&mut self) {
        self.gate.active.store(0, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ownership_is_exclusive_and_next_run_has_a_new_identity() {
        let gate = ExecutionGate::new();
        let first = gate.begin().unwrap();
        assert_eq!(gate.current(), Some(first.id()));
        assert_eq!(gate.begin().err(), Some(BeginError::Busy));
        let previous = first.id();
        drop(first);
        assert_eq!(gate.current(), None);
        let next = gate.begin().unwrap();
        assert!(next.id().get() > previous.get());
    }

    #[test]
    fn error_path_releases_the_slot_and_does_not_reuse_its_id() {
        fn reject_after_reserve(gate: &ExecutionGate) -> Result<(), ExecutionId> {
            let run = gate.begin().unwrap();
            Err(run.id())
        }
        let gate = ExecutionGate::new();
        let rejected = reject_after_reserve(&gate).unwrap_err();
        assert_eq!(gate.current(), None);
        assert_ne!(gate.begin().unwrap().id(), rejected);
    }

    #[test]
    fn exhaustion_never_publishes_a_reserved_or_recycled_value() {
        let gate = ExecutionGate::new();
        gate.last.store(RESERVED - 2, Ordering::Relaxed);
        let run = gate.begin().unwrap();
        assert_eq!(run.id().get(), RESERVED - 1);
        drop(run);
        assert_eq!(gate.begin().err(), Some(BeginError::Exhausted));
        assert_eq!(gate.current(), None);
        assert_eq!(gate.begin().err(), Some(BeginError::Exhausted));
    }
}
