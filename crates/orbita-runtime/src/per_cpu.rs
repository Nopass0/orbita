//! Cooperative thread lifecycle over the per-CPU scheduler.

use core::num::NonZeroUsize;

use orbita_scheduler::{PerCpuScheduler, QueueError};
use orbita_threading::{
    ThreadContext, ThreadEntry, ThreadExit, ThreadHandle, ThreadId, ThreadRecord, ThreadRegistry,
    ThreadSpec, ThreadState,
};

use crate::runtime::map_priority;

/// Result of running one cooperative thread step.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ThreadStep {
    /// Thread selected by the scheduler.
    pub thread: ThreadHandle,
    /// The disposition returned by its entry function.
    pub outcome: ThreadExit,
}

/// Why a blocked thread could not be made runnable.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WakeError {
    /// This runtime has no thread with the supplied handle.
    UnknownThread(ThreadHandle),
    /// The thread cannot be woken from its current state.
    NotBlocked(ThreadState),
    /// The ready queue rejected the requested placement.
    Queue(QueueError),
}

/// Opt-in cooperative execution on explicitly selected logical CPUs.
///
/// CPU indices are zero-based and CPU zero is the bootstrap CPU. The caller
/// supplies the topology and serializes access through the mutable runtime.
/// Each step invokes the chosen thread's entry synchronously on the caller's
/// stack. A yielding thread is invoked again from its entry on its next step.
/// AP startup, stack switching and preemption belong to the execution platform.
///
/// ```
/// use core::num::NonZeroUsize;
/// use orbita_runtime::{CpuAffinity, PerCpuRuntime, ThreadBuilder, ThreadExit};
/// use orbita_threading::StackBounds;
///
/// let mut runtime = PerCpuRuntime::new(NonZeroUsize::new(2).unwrap());
/// let spec = ThreadBuilder::new("sample", StackBounds::new(0, 0))
///     .affinity(CpuAffinity::Exact(1))
///     .build(|_| ThreadExit::Finished);
/// let thread = runtime.register_thread_on(spec, 0).unwrap();
/// assert!(runtime.step_on(0).unwrap().is_none());
/// assert_eq!(runtime.step_on(1).unwrap().unwrap().thread, thread);
/// ```
pub struct PerCpuRuntime {
    threads: ThreadRegistry,
    scheduler: PerCpuScheduler,
}

impl PerCpuRuntime {
    /// Creates empty ready queues and a thread registry.
    pub fn new(cpu_count: NonZeroUsize) -> Self {
        Self {
            threads: ThreadRegistry::new(),
            scheduler: PerCpuScheduler::new(cpu_count),
        }
    }

    /// Registers and queues a thread after checking its affinity.
    ///
    /// `preferred_cpu` is used for movable work. A rejected placement
    /// leaves the registry and every queue untouched.
    pub fn register_thread_on(
        &mut self,
        spec: ThreadSpec,
        preferred_cpu: usize,
    ) -> Result<ThreadHandle, QueueError> {
        self.scheduler.target_cpu(spec.affinity, preferred_cpu)?;
        let thread = ThreadHandle {
            id: self.threads.register(spec),
        };
        self.enqueue(thread, spec, preferred_cpu)
            .expect("a newly registered thread has valid placement and no ready entry");
        Ok(thread)
    }

    /// Selects work for `cpu` and executes one step on the caller's stack.
    ///
    /// Yielded work goes back to that CPU's queue. Blocked work waits for
    /// [Self::wake_on], and finished work stays only in the registry.
    /// An idle CPU returns `Ok(None)`.
    ///
    /// If the entry panics and the platform unwinds, the panic propagates
    /// after the thread's state changes to [ThreadState::Panicked].
    pub fn step_on(&mut self, cpu: usize) -> Result<Option<ThreadStep>, QueueError> {
        let Some(id) = self.scheduler.next_on(cpu)?.next else {
            return Ok(None);
        };
        let spec = self
            .threads
            .get(id)
            .expect("ready queue contains only registered threads")
            .spec;
        let thread = ThreadHandle { id };
        let outcome = run_entry(&mut self.threads, id, spec.entry);
        match outcome {
            ThreadExit::Yield => self
                .enqueue(thread, spec, cpu)
                .expect("the dispatched CPU satisfies the thread's affinity"),
            ThreadExit::Blocked => self.threads.mark_blocked(id),
            ThreadExit::Finished => self.threads.mark_finished(id),
        }
        Ok(Some(ThreadStep { thread, outcome }))
    }

    /// Requeues a blocked thread, moving unpinned work to `preferred_cpu`.
    ///
    /// The thread remains blocked if placement is rejected.
    pub fn wake_on(&mut self, thread: ThreadHandle, preferred_cpu: usize) -> Result<(), WakeError> {
        let record = self
            .threads
            .get(thread.id)
            .ok_or(WakeError::UnknownThread(thread))?;
        if record.state != ThreadState::Blocked {
            return Err(WakeError::NotBlocked(record.state));
        }
        self.enqueue(thread, record.spec, preferred_cpu)
            .map_err(WakeError::Queue)
    }

    /// Retrieves the specification and lifecycle state of a known thread.
    pub fn thread(&self, thread: ThreadHandle) -> Option<&ThreadRecord> {
        self.threads.get(thread.id)
    }

    /// Counts runnable work across all CPUs.
    pub fn ready_count(&self) -> usize {
        self.scheduler.len()
    }

    fn enqueue(
        &mut self,
        thread: ThreadHandle,
        spec: ThreadSpec,
        preferred_cpu: usize,
    ) -> Result<(), QueueError> {
        self.scheduler.enqueue(
            thread.id,
            map_priority(spec.priority),
            spec.affinity,
            preferred_cpu,
        )?;
        self.threads.mark_ready(thread.id);
        Ok(())
    }
}

fn run_entry(threads: &mut ThreadRegistry, id: ThreadId, entry: ThreadEntry) -> ThreadExit {
    struct Running<'a> {
        threads: &'a mut ThreadRegistry,
        id: ThreadId,
        unwinding: bool,
    }

    impl Drop for Running<'_> {
        fn drop(&mut self) {
            if self.unwinding {
                self.threads.mark_panicked(self.id);
            }
        }
    }

    threads.mark_running(id);
    let mut active = Running {
        threads,
        id,
        unwinding: true,
    };
    let outcome = entry(ThreadContext { id });
    active.unwinding = false;
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_threading::{CpuAffinity, StackBounds, ThreadBuilder};

    extern crate std;

    fn runtime() -> PerCpuRuntime {
        PerCpuRuntime::new(NonZeroUsize::new(3).unwrap())
    }

    fn spec(affinity: CpuAffinity, entry: ThreadEntry) -> ThreadSpec {
        ThreadBuilder::new("test", StackBounds::new(0, 0))
            .affinity(affinity)
            .build(entry)
    }

    #[test]
    fn rejected_admission_and_invalid_dispatch_leave_ready_work_intact() {
        let mut runtime = runtime();
        let any = spec(CpuAffinity::Any, |_| ThreadExit::Finished);
        let absent = spec(CpuAffinity::Exact(3), |_| ThreadExit::Finished);
        assert_eq!(
            runtime.register_thread_on(any, 3),
            Err(QueueError::UnknownCpu(3))
        );
        assert_eq!(
            runtime.register_thread_on(absent, 0),
            Err(QueueError::UnknownCpu(3))
        );
        assert_eq!(runtime.ready_count(), 0);
        let first = runtime.register_thread_on(any, 0).unwrap();
        assert_eq!(first.id, ThreadId::new(0));
        assert_eq!(runtime.step_on(3), Err(QueueError::UnknownCpu(3)));
        assert_eq!(runtime.ready_count(), 1);
        assert_eq!(runtime.step_on(0).unwrap().unwrap().thread, first);
    }

    #[test]
    fn dispatch_calls_entry_and_only_steals_unpinned_work() {
        let mut runtime = runtime();
        let pinned = spec(CpuAffinity::Exact(1), |cx| {
            assert_eq!(cx.id, ThreadId::new(0));
            ThreadExit::Finished
        });
        let movable = spec(CpuAffinity::Any, |_| ThreadExit::Finished);
        let pinned = runtime.register_thread_on(pinned, 0).unwrap();
        let movable = runtime.register_thread_on(movable, 1).unwrap();
        assert_eq!(runtime.step_on(0).unwrap().unwrap().thread, movable);
        assert_eq!(runtime.step_on(0).unwrap(), None);
        assert_eq!(runtime.step_on(1).unwrap().unwrap().thread, pinned);
        assert_eq!(runtime.thread(pinned).unwrap().state, ThreadState::Finished);
        assert_eq!(
            runtime.wake_on(pinned, 1),
            Err(WakeError::NotBlocked(ThreadState::Finished))
        );
        assert_eq!(runtime.ready_count(), 0);
    }

    #[test]
    fn yield_requeues_after_existing_peers_on_the_dispatching_cpu() {
        let mut runtime = runtime();
        let first = spec(CpuAffinity::Any, |_| ThreadExit::Yield);
        let next = spec(CpuAffinity::BootstrapCpu, |_| ThreadExit::Finished);
        let first = runtime.register_thread_on(first, 0).unwrap();
        let next = runtime.register_thread_on(next, 1).unwrap();
        let step = runtime.step_on(0).unwrap().unwrap();
        assert_eq!(
            step,
            ThreadStep {
                thread: first,
                outcome: ThreadExit::Yield
            }
        );
        assert_eq!(runtime.thread(first).unwrap().state, ThreadState::Ready);
        assert_eq!(runtime.step_on(0).unwrap().unwrap().thread, next);
        assert_eq!(runtime.step_on(2).unwrap().unwrap().thread, first);

        let local = spec(CpuAffinity::Exact(2), |_| ThreadExit::Finished);
        runtime.register_thread_on(local, 0).unwrap();
        assert_eq!(runtime.step_on(2).unwrap().unwrap().thread, first);
        assert_eq!(runtime.ready_count(), 2);
    }

    #[test]
    fn blocked_thread_requires_a_successful_wake_and_queues_only_once() {
        let mut runtime = runtime();
        let work = spec(CpuAffinity::Any, |_| ThreadExit::Blocked);
        let thread = runtime.register_thread_on(work, 0).unwrap();
        assert_eq!(
            runtime.step_on(0).unwrap().unwrap().outcome,
            ThreadExit::Blocked
        );
        assert_eq!(runtime.ready_count(), 0);
        assert_eq!(runtime.step_on(1).unwrap(), None);
        assert_eq!(
            runtime.wake_on(thread, 3),
            Err(WakeError::Queue(QueueError::UnknownCpu(3)))
        );
        assert_eq!(runtime.thread(thread).unwrap().state, ThreadState::Blocked);
        runtime.wake_on(thread, 1).unwrap();
        assert_eq!(
            runtime.wake_on(thread, 1),
            Err(WakeError::NotBlocked(ThreadState::Ready))
        );
        assert_eq!(runtime.ready_count(), 1);
        assert_eq!(runtime.step_on(1).unwrap().unwrap().thread, thread);
        assert_eq!(runtime.ready_count(), 0);

        let absent = ThreadHandle {
            id: ThreadId::new(10),
        };
        assert_eq!(
            runtime.wake_on(absent, 1),
            Err(WakeError::UnknownThread(absent))
        );
    }

    #[test]
    fn an_unwind_retires_the_thread_and_keeps_the_cpu_dispatchable() {
        use std::panic::{AssertUnwindSafe, catch_unwind};

        let mut runtime = runtime();
        let panicking = spec(CpuAffinity::Exact(1), |_| panic!("thread panicked"));
        let finished = spec(CpuAffinity::Exact(1), |_| ThreadExit::Finished);
        let panicking = runtime.register_thread_on(panicking, 0).unwrap();
        let finished = runtime.register_thread_on(finished, 0).unwrap();
        let result = catch_unwind(AssertUnwindSafe(|| runtime.step_on(1)));
        assert!(result.is_err());
        assert_eq!(
            runtime.thread(panicking).unwrap().state,
            ThreadState::Panicked
        );
        assert_eq!(
            runtime.wake_on(panicking, 1),
            Err(WakeError::NotBlocked(ThreadState::Panicked))
        );
        assert_eq!(runtime.step_on(1).unwrap().unwrap().thread, finished);
        assert_eq!(runtime.ready_count(), 0);
    }
}
