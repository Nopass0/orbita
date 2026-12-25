//! A scoped dispatch from a single producer to up to three permanent CPUs.
//! Only the job descriptor crosses this boundary. Scratch space stays local.
use core::{
    marker::PhantomData,
    ptr::null_mut,
    sync::atomic::{AtomicBool, AtomicPtr, AtomicU8, AtomicU32, Ordering::*},
};

const IDLE: u8 = 0;
const POSTED: u8 = 1;
const RUNNING: u8 = 2;
const LIMIT: usize = 3;

type Work<'a, T> = dyn Fn(&mut T) -> bool + Sync + 'a;
struct Job<'a, T>(&'a Work<'a, T>);

#[repr(align(64))]
struct Slot {
    state: AtomicU8,
    job: AtomicPtr<()>,
    done: AtomicU32,
}

pub(super) struct Team<T> {
    active: AtomicBool,
    slots: [Slot; LIMIT],
    _local: PhantomData<fn(&mut T)>,
}

struct Pending<'a, T>(&'a Team<T>);

impl<T> Drop for Pending<'_, T> {
    fn drop(&mut self) {
        // Also covers an unwinding producer in host tests. On the bare metal
        // target no stack is unwound. A running helper may never be abandoned.
        for slot in &self.0.slots {
            let _ = slot.state.compare_exchange(POSTED, IDLE, AcqRel, Acquire);
            while slot.state.load(Acquire) != IDLE {
                core::hint::spin_loop();
            }
            slot.job.store(null_mut(), Relaxed);
        }
        self.0.active.store(false, Release);
    }
}

impl<T> Team<T> {
    pub(super) const fn new() -> Self {
        Self {
            active: AtomicBool::new(false),
            slots: [const {
                Slot {
                    state: AtomicU8::new(IDLE),
                    job: AtomicPtr::new(null_mut()),
                    done: AtomicU32::new(0),
                }
            }; LIMIT],
            _local: PhantomData,
        }
    }

    pub(super) fn accept(&self, id: usize, scratch: &mut T) -> bool {
        let slot = &self.slots[id - 1];
        if slot
            .state
            .compare_exchange(POSTED, RUNNING, Acquire, Relaxed)
            .is_err()
        {
            return false;
        }
        let count = {
            // SAFETY: Only the winner of the above transition can borrow this
            // descriptor. Acquire observes the publication for *this* job, even
            // when the stack address was reused. Pending keeps it alive until
            // the Release below. Work is Sync and T never crosses a CPU boundary.
            let job = unsafe { &*slot.job.load(Relaxed).cast::<Job<'_, T>>() };
            let mut count = 0u32;
            while (job.0)(scratch) {
                count = count.saturating_add(1);
            }
            count
        };
        slot.done.store(count, Relaxed);
        slot.state.store(IDLE, Release);
        true
    }

    pub(super) fn dispatch(
        &self,
        mask: u8,
        work: &Work<'_, T>,
        scratch: &mut T,
        signal: impl FnOnce(u8),
        mut service: impl FnMut(bool),
    ) -> u32 {
        let job = Job(work);
        let descriptor = (&raw const job).cast_mut().cast::<()>();
        assert!(!self.active.swap(true, AcqRel), "nested dispatch");
        // Dropped before the stack descriptor and any of its borrowed data.
        let _pending = Pending(self);
        for (i, slot) in self.slots.iter().enumerate() {
            slot.done.store(0, Relaxed);
            if mask & (2 << i) != 0 {
                slot.job.store(descriptor, Relaxed);
                slot.state.store(POSTED, Release);
            }
        }
        signal(mask);
        while work(scratch) {
            service(false);
        }
        // A descheduled CPU need not run at all. Cancel work which has not
        // been claimed yet. An already claimed strip has to finish first.
        for slot in &self.slots {
            let _ = slot.state.compare_exchange(POSTED, IDLE, AcqRel, Acquire);
        }
        let mut total = 0u32;
        for slot in &self.slots {
            while slot.state.load(Acquire) != IDLE {
                service(true);
            }
            total = total.saturating_add(slot.done.load(Relaxed));
        }
        total
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{panic::catch_unwind, sync::Barrier, thread};

    #[test]
    fn late_helper_cannot_borrow_a_cancelled_frame_or_cross_a_panic() {
        let team = Team::<u32>::new();
        let mut tick = 3;
        assert_eq!(team.dispatch(14, &|_| false, &mut tick, |_| {}, |_| {}), 0);
        assert!(!team.accept(1, &mut tick));
        let result = catch_unwind(|| team.dispatch(14, &|_| false, &mut 0, |_| panic!(), |_| {}));
        assert!(result.is_err());
        assert!(!team.accept(3, &mut tick));
        team.dispatch(
            0,
            &|v| {
                *v -= 1;
                *v != 0
            },
            &mut tick,
            |_| {},
            |_| {},
        );
        assert_eq!(tick, 0);
    }

    #[test]
    fn helpers_reuse_private_scratch_over_scoped_frames() {
        let team = Team::<usize>::new();
        let gate = Barrier::new(4);
        thread::scope(|scope| {
            for id in 1..=3 {
                let t = &team;
                let g = &gate;
                scope.spawn(move || {
                    let mut scratch = 0;
                    for _ in 0..128 {
                        g.wait();
                        assert!(t.accept(id, &mut scratch));
                    }
                    assert_eq!(scratch, 128);
                });
            }
            let mut primary = 0;
            for n in 0..128 {
                let frame = [n; 2];
                let count = team.dispatch(
                    14,
                    &|local| {
                        if *local > frame[0] {
                            return false;
                        }
                        gate.wait();
                        *local = frame[1] + 1;
                        true
                    },
                    &mut primary,
                    |_| {
                        gate.wait();
                    },
                    |_| {
                        thread::yield_now();
                    },
                );
                assert_eq!(count, 3);
                assert_eq!(primary, n + 1);
            }
        });
    }
}
