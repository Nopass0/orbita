//! Host-tested ring-3 scheduling, process relationships and signal state.
use alloc::vec::Vec;

use crate::exec::Pid;

/// Complete ring-3 state saved on a kernel stack.
///
/// `cr3` is the process PML4 physical address, so a context switch is
/// `mov cr3` plus a register restore. The FPU/SIMD state is separate
/// (owned by the thread runtime) and intentionally not duplicated here.
#[derive(Debug, Default, Clone, Copy, Eq, PartialEq)]
pub struct SavedUserContext {
    pub rax: u64,
    pub rbx: u64,
    pub rcx: u64,
    pub rdx: u64,
    pub rsi: u64,
    pub rdi: u64,
    pub rbp: u64,
    pub r8: u64,
    pub r9: u64,
    pub r10: u64,
    pub r11: u64,
    pub r12: u64,
    pub r13: u64,
    pub r14: u64,
    pub r15: u64,
    pub rip: u64,
    pub rsp: u64,
    pub rflags: u64,
}

impl SavedUserContext {
    const SYSCALL_BYTES: u64 = 2;

    /// Prepares a cooperative re-execution of a blocking syscall: the saved
    /// context resumes at the two-byte `syscall` instruction with the same
    /// operation number and request pointer. The user wrapper is none the
    /// wiser when the kernel retries the operation after a switch.
    pub fn restart_syscall(
        &mut self,
        operation: u64,
        request_pointer: u64,
        rip_after_syscall: u64,
    ) {
        self.rax = operation;
        self.rdi = request_pointer;
        self.rip = rip_after_syscall.saturating_sub(Self::SYSCALL_BYTES);
    }

    // Complete an already rewound syscall before its caller becomes runnable.
    fn interrupt_syscall(&mut self, result: u64) {
        self.rip = self.rip.saturating_add(Self::SYSCALL_BYTES);
        self.rax = result;
    }

    /// Child half of a fork: same registers and user stack, return value 0.
    pub fn fork_child(mut self) -> Self {
        self.rax = 0;
        self
    }

    /// Fresh ring-3 state of a replaced process image (`execve`): zeroed
    /// registers, new entry/stack, interrupts enabled.
    pub fn exec_image(rip: u64, rsp: u64) -> Self {
        Self {
            rip,
            rsp,
            rflags: 0x202,
            ..Self::default()
        }
    }
}

/// Slot state independent of the shell's line-oriented `ProcessState`.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum SlotState {
    Ready,
    Running,
    Blocked,
    /// Descheduled by SIGSTOP until SIGCONT or termination.
    Stopped,
    Exited(i32),
}

mod jobs;
pub use jobs::{
    GroupError, Job, PipeEnds, SignalAction, matches_selector, may_signal,
    SIGSTOP, SIGCONT, WNOHANG, WUNTRACED, WCONTINUED,
};

/// One schedulable address space.
#[derive(Debug, Clone)]
pub struct ProcessSlot {
    pub pid: Pid,
    pub parent: Option<Pid>,
    /// Session, process group and signal state inherited on fork.
    pub job: Job,
    /// Root of the process page tables (physical frame).
    pub pml4: u64,
    /// Top of the private kernel stack used for this process's syscalls.
    pub kernel_stack_top: u64,
    pub context: SavedUserContext,
    /// FXSAVE64 bytes. Restoration uses the aligned architecture frame.
    pub fpu: [u8; 512],
    /// Upper 128 bits of YMM0–YMM15, or zero on legacy CPUs.
    pub ymm_hi: [u8; 256],
    pub state: SlotState,
}

/// Fixed-capacity process table. Slot reuse happens only after a child was
/// reaped, so PML4/kernel-stack frames stay owned until then.
#[derive(Debug)]
pub struct ProcessTable {
    slots: Vec<ProcessSlot>,
    next_pid: u64,
    capacity: usize,
    last_scheduled: usize,
}

impl ProcessTable {
    pub fn new(capacity: usize) -> Self {
        Self {
            slots: Vec::new(),
            next_pid: 1,
            capacity: capacity.max(1),
            last_scheduled: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Allocates a slot for a freshly built address space.
    pub fn spawn(
        &mut self,
        parent: Option<Pid>,
        pml4: u64,
        kernel_stack_top: u64,
        context: SavedUserContext,
    ) -> Option<Pid> {
        self.spawn_at(Pid(self.next_pid), parent, pml4, kernel_stack_top, context)
    }

    /// Registers a slot under a caller-chosen pid (the root process keeps the
    /// pid assigned at exec/startup). Future allocations start above it.
    pub fn spawn_at(
        &mut self,
        pid: Pid,
        parent: Option<Pid>,
        pml4: u64,
        kernel_stack_top: u64,
        context: SavedUserContext,
    ) -> Option<Pid> {
        if self.slots.len() >= self.capacity
            || pml4 == 0
            || kernel_stack_top == 0
            || pid.0 == 0
            || self.slots.iter().any(|slot| slot.pid == pid)
        {
            return None;
        }
        let next_pid = pid.0.checked_add(1)?;
        self.next_pid = self.next_pid.max(next_pid);
        let job = parent.and_then(|id| self.slot(id)).map_or_else(
            || Job::root(pid), |slot| slot.job.inherit(),
        );
        self.slots.push(ProcessSlot {
            job,
            pid,
            parent,
            pml4,
            kernel_stack_top,
            context,
            fpu: [0; 512],
            ymm_hi: [0; 256],
            state: SlotState::Ready,
        });
        Some(pid)
    }

    fn clone_context(
        &mut self,
        parent: Pid,
        pml4: u64,
        kernel_stack_top: u64,
        context: SavedUserContext,
    ) -> Option<Pid> {
        let slot = self.slot(parent)?;
        let (fpu, ymm_hi) = (slot.fpu, slot.ymm_hi);
        let pid = self.spawn(Some(parent), pml4, kernel_stack_top, context)?;
        let child = self.slot_mut(pid)?;
        child.fpu = fpu;
        child.ymm_hi = ymm_hi;
        Some(pid)
    }

    /// Fork-style slot clone: same context, new address space and stack.
    pub fn clone_from(
        &mut self,
        parent: Pid,
        pml4: u64,
        kernel_stack_top: u64,
    ) -> Option<Pid> {
        let context = self.slot(parent)?.context;
        self.clone_context(parent, pml4, kernel_stack_top, context)
    }

    /// Cooperative fork of a running process: the parent keeps running with
    /// the new pid in `rax`, while the child is ready with the same user
    /// context (return value 0) in a separate address space.
    pub fn fork_from_running(
        &mut self,
        parent: Pid,
        child_pml4: u64,
        child_stack_top: u64,
    ) -> Option<Pid> {
        let parent_context = {
            let parent_slot = self.slot(parent)?;
            if parent_slot.state != SlotState::Running || child_pml4 == 0 {
                return None;
            }
            parent_slot.context
        };
        let child_pid = self.clone_context(parent, child_pml4, child_stack_top, parent_context.fork_child())?;
        if let Some(parent_slot) = self.slot_mut(parent) {
            parent_slot.context.rax = child_pid.0;
        }
        Some(child_pid)
    }

    /// Fork a running process using the live syscall-entry context: the
    /// child gets `context.fork_child()` (rax = 0), the parent keeps
    /// running. Unlike [`Self::fork_from_running`], the caller supplies the
    /// captured user context instead of the (possibly stale) slot copy.
    pub fn fork_with_context(
        &mut self,
        parent: Pid,
        child_pml4: u64,
        child_stack_top: u64,
        parent_context: SavedUserContext,
    ) -> Option<Pid> {
        if self.slot(parent)?.state != SlotState::Running || child_pml4 == 0 {
            return None;
        }
        self.clone_context(parent, child_pml4, child_stack_top, parent_context.fork_child())
    }

    /// Whether `parent` has at least one child that has not exited yet.
    pub fn has_live_child(&self, parent: Pid) -> bool {
        self.slots.iter().any(|slot| {
            slot.parent == Some(parent) && !matches!(slot.state, SlotState::Exited(_))
        })
    }

    /// Saves the complete user context and FPU image atomically.
    pub fn save_frame(
        &mut self,
        pid: Pid,
        context: SavedUserContext,
        fpu: &[u8; 512],
        ymm_hi: &[u8; 256],
    ) -> bool {
        match self.slot_mut(pid) {
            Some(slot) => {
                slot.context = context;
                slot.fpu = *fpu;
                slot.ymm_hi = *ymm_hi;
                true
            }
            None => false,
        }
    }

    /// Save an interrupted user frame and yield to a ready peer. The caller
    /// commits the returned slot with mark_running before returning to user mode.
    pub fn preempt(
        &mut self,
        pid: Pid,
        cr3: u64,
        context: SavedUserContext,
        fpu: &[u8; 512],
        ymm_hi: &[u8; 256],
    ) -> Option<Pid> {
        let slot = self.slot(pid)?;
        if slot.state != SlotState::Running || slot.pml4 != cr3 {
            return None;
        }
        let next = self.next_ready()?;
        self.save_frame(pid, context, fpu, ymm_hi);
        self.mark_ready(pid);
        Some(next)
    }

    /// Blocks `pid` until an external event wakes it, returning the next
    /// ready process after `pid` (round-robin). The blocked slot keeps its
    /// possibly rewound syscall context for restart on resume.
    pub fn block(&mut self, pid: Pid) -> Option<Pid> {
        if let Some(slot) = self.slot_mut(pid) {
            if slot.state != SlotState::Running {
                return None;
            }
            slot.state = SlotState::Blocked;
        } else {
            return None;
        }
        self.next_ready()
    }

    pub fn wake(&mut self, pid: Pid) -> bool {
        match self.slot_mut(pid) {
            Some(slot) if slot.state == SlotState::Blocked => {
                slot.state = SlotState::Ready;
                true
            }
            _ => false,
        }
    }

    pub fn slot(&self, pid: Pid) -> Option<&ProcessSlot> {
        self.slots.iter().find(|slot| slot.pid == pid)
    }

    pub fn slot_mut(&mut self, pid: Pid) -> Option<&mut ProcessSlot> {
        self.slots.iter_mut().find(|slot| slot.pid == pid)
    }

    pub fn context(&self, pid: Pid) -> Option<SavedUserContext> {
        self.slot(pid).map(|slot| slot.context)
    }

    pub fn save_context(&mut self, pid: Pid, context: SavedUserContext) -> bool {
        match self.slot_mut(pid) {
            Some(slot) => {
                slot.context = context;
                true
            }
            None => false,
        }
    }

    pub fn mark_running(&mut self, pid: Pid) -> bool {
        self.set_state(pid, SlotState::Running)
    }

    pub fn mark_ready(&mut self, pid: Pid) -> bool {
        self.set_state(pid, SlotState::Ready)
    }

    pub fn set_state(&mut self, pid: Pid, state: SlotState) -> bool {
        match self.slot_mut(pid) {
            Some(slot) => {
                slot.state = state;
                true
            }
            None => false,
        }
    }

    pub fn exit(&mut self, pid: Pid, code: i32) -> bool {
        self.set_state(pid, SlotState::Exited(code))
    }

    /// Removes an exited slot and returns its status, making the slot
    /// available for a new process.
    pub fn reap(&mut self, pid: Pid) -> Option<i32> {
        let index = self.slots.iter().position(|slot| slot.pid == pid)?;
        let SlotState::Exited(code) = self.slots[index].state else {
            return None;
        };
        self.slots.remove(index);
        if !self.slots.is_empty() && self.last_scheduled >= self.slots.len() {
            self.last_scheduled = 0;
        }
        Some(code)
    }

    pub fn live_count(&self) -> usize {
        self.slots
            .iter()
            .filter(|slot| !matches!(slot.state, SlotState::Exited(_)))
            .count()
    }

    /// Round-robin pick of the next ready slot. Stage 1 only models the
    /// choice; switching is added with the cooperative scheduler.
    pub fn next_ready(&mut self) -> Option<Pid> {
        if self.slots.is_empty() {
            return None;
        }
        for step in 0..self.slots.len() {
            let index = (self.last_scheduled + step) % self.slots.len();
            if self.slots[index].state == SlotState::Ready {
                self.last_scheduled = (index + 1) % self.slots.len();
                return Some(self.slots[index].pid);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(rip: u64) -> SavedUserContext {
        SavedUserContext { rip, rsp: 0x2000, rflags: 0x202, ..Default::default() }
    }

    #[test]
    fn spawn_assigns_unique_pids_and_rejects_empty_spaces() {
        let mut table = ProcessTable::new(2);
        let first = table.spawn(None, 0x1000, 0x9000, context(0x100)).unwrap();
        let second = table.spawn(Some(first), 0x2000, 0x9000, context(0x200)).unwrap();
        assert_ne!(first, second);
        assert!(table.spawn(None, 0, 0x9000, context(0)).is_none());
        assert!(table.spawn(None, 0x3000, 0, context(0)).is_none());
        assert!(table.spawn(None, 0x3000, 0x9000, context(0)).is_none());
        assert_eq!(table.len(), 2);
    }

    #[test]
    fn clone_copies_context_but_keeps_private_spaces() {
        let mut table = ProcessTable::new(4);
        let parent = table.spawn(None, 0x1000, 0x9000, context(0x1234)).unwrap();
        let child = table.clone_from(parent, 0x4000, 0x8000).unwrap();
        assert_eq!(table.context(child), Some(context(0x1234)));
        assert_eq!(table.slot(child).unwrap().pml4, 0x4000);
        assert_eq!(table.slot(child).unwrap().parent, Some(parent));
        let mut changed = context(0x9999);
        changed.rax = 7;
        assert!(table.save_context(child, changed));
        assert_eq!(table.context(parent), Some(context(0x1234)));
        assert_eq!(table.context(child).unwrap().rax, 7);
    }

    #[test]
    fn round_robin_skips_running_and_exited_slots() {
        let mut table = ProcessTable::new(4);
        let a = table.spawn(None, 0x1000, 0x9000, context(0)).unwrap();
        let b = table.spawn(None, 0x2000, 0x9000, context(0)).unwrap();
        let c = table.spawn(None, 0x3000, 0x9000, context(0)).unwrap();
        assert_eq!(table.next_ready(), Some(a));
        assert_eq!(table.next_ready(), Some(b));
        assert!(table.mark_running(b));
        assert_eq!(table.next_ready(), Some(c));
        assert!(table.exit(c, 42));
        assert_eq!(table.next_ready(), Some(a));
        assert_eq!(table.live_count(), 2);
        assert_eq!(table.reap(c), Some(42));
        assert_eq!(table.len(), 2);
        assert!(table.reap(c).is_none());
    }

    #[test]
    fn exited_slots_are_reused_after_reap() {
        let mut table = ProcessTable::new(1);
        let first = table.spawn(None, 0x1000, 0x9000, context(0)).unwrap();
        assert!(table.spawn(None, 0x2000, 0x9000, context(0)).is_none());
        assert!(table.exit(first, 3));
        assert_eq!(table.reap(first), Some(3));
        let second = table.spawn(None, 0x3000, 0x9000, context(0)).unwrap();
        assert_eq!(table.slot(second).unwrap().pml4, 0x3000);
    }

    #[test]
    fn fork_duplicates_context_and_sets_return_values() {
        let mut table = ProcessTable::new(4);
        let parent = table.spawn(None, 0x1000, 0x9000, context(0x5000)).unwrap();
        assert!(table.mark_running(parent));
        let child = table.fork_from_running(parent, 0x8000, 0x7000).unwrap();
        let parent_slot = table.slot(parent).unwrap();
        let child_slot = table.slot(child).unwrap();
        assert_eq!(parent_slot.context.rip, 0x5000);
        assert_eq!(parent_slot.context.rsp, child_slot.context.rsp);
        assert_eq!(parent_slot.context.rax, child.0);
        assert_eq!(child_slot.context.rax, 0);
        assert_eq!(child_slot.context.rip, 0x5000);
        assert_eq!(child_slot.pml4, 0x8000);
        assert_eq!(child_slot.state, SlotState::Ready);
        assert_eq!(parent_slot.state, SlotState::Running);
    }

    #[test]
    fn blocking_parent_yields_to_child_and_wake_resumes() {
        let mut table = ProcessTable::new(4);
        let parent = table.spawn(None, 0x1000, 0x9000, context(0x6000)).unwrap();
        assert!(table.mark_running(parent));
        let child = table.fork_from_running(parent, 0x2000, 0x9000).unwrap();
        let mut parent_context = table.context(parent).unwrap();
        parent_context.restart_syscall(136, 0xdead_0000, 0x6000);
        assert!(table.save_context(parent, parent_context));
        assert_eq!(table.block(parent), Some(child));
        assert_eq!(table.slot(parent).unwrap().state, SlotState::Blocked);
        let restarted = table.context(parent).unwrap();
        assert_eq!(restarted.rip, 0x6000 - 2);
        assert_eq!(restarted.rax, 136);
        assert_eq!(restarted.rdi, 0xdead_0000);
        assert_eq!(table.next_ready(), Some(child));
        assert!(table.mark_running(child));
        assert!(table.exit(child, 7));
        assert_eq!(table.reap(child), Some(7));
        assert!(table.wake(parent));
        assert_eq!(table.next_ready(), Some(parent));
        assert_eq!(table.context(parent).unwrap().rip, 0x6000 - 2);
    }

    #[test]
    fn block_requires_running_and_wake_requires_blocked() {
        let mut table = ProcessTable::new(2);
        let pid = table.spawn(None, 0x1000, 0x9000, context(0)).unwrap();
        assert_eq!(table.block(pid), None);
        assert!(!table.wake(pid));
        assert!(table.mark_running(pid));
        assert_eq!(table.block(pid), None);
        assert_eq!(table.slot(pid).unwrap().state, SlotState::Blocked);
        assert!(table.wake(pid));
        assert!(!table.wake(pid));
        assert!(table.exit(pid, 1));
        assert_eq!(table.block(pid), None);
    }

    #[test]
    fn fork_with_context_uses_captured_frame() {
        let mut table = ProcessTable::new(4);
        let parent = table.spawn(None, 0x1000, 0x9000, context(0x100)).unwrap();
        assert!(table.mark_running(parent));
        let mut live = context(0x1234);
        live.rax = 142;
        live.rdi = 0xABCD_0000;
        let child = table
            .fork_with_context(parent, 0x8000, 0x9000, live)
            .unwrap();
        let child_slot = table.slot(child).unwrap();
        assert_eq!(child_slot.context.rip, 0x1234);
        assert_eq!(child_slot.context.rdi, 0xABCD_0000);
        assert_eq!(child_slot.context.rax, 0);
        assert_eq!(child_slot.pml4, 0x8000);
        assert_eq!(child_slot.state, SlotState::Ready);
        assert!(child_slot.parent == Some(parent));
        assert!(table.has_live_child(parent));
        assert!(table.exit(child, 9));
        assert!(!table.has_live_child(parent));
    }

    #[test]
    fn save_frame_keeps_context_and_fpu_together() {
        let mut table = ProcessTable::new(2);
        let pid = table.spawn(None, 0x1000, 0x9000, context(0)).unwrap();
        let mut fpu = [0u8; 512];
        fpu[0] = 0x7f;
        fpu[511] = 0x3f;
        assert!(table.save_frame(pid, context(0x4242), &fpu, &[0x5a; 256]));
        assert_eq!(table.context(pid).unwrap().rip, 0x4242);
        assert_eq!(table.slot(pid).unwrap().fpu[0], 0x7f);
        assert_eq!(table.slot(pid).unwrap().fpu[511], 0x3f);
        assert_eq!(table.slot(pid).unwrap().ymm_hi, [0x5a; 256]);
    }

    #[test]
    fn spawn_at_keeps_startup_pid_and_advances_sequence() {
        let mut table = ProcessTable::new(4);
        let root = table
            .spawn_at(Pid(7), None, 0x1000, 0x9000, context(0x100))
            .unwrap();
        assert_eq!(root, Pid(7));
        assert!(table.spawn_at(Pid(7), None, 0x1000, 0x9000, context(0)).is_none());
        assert!(table.mark_running(root));
        let child = table.fork_with_context(root, 0x8000, 0x9000, context(0x200)).unwrap();
        assert_eq!(child, Pid(8));
        assert!(table.has_live_child(root));
    }

    #[test]
    fn exec_image_starts_with_clean_registers() {
        let context = SavedUserContext::exec_image(0x1000_0100, 0x107f_f000);
        assert_eq!(context.rip, 0x1000_0100);
        assert_eq!(context.rsp, 0x107f_f000);
        assert_eq!(context.rflags, 0x202);
        assert_eq!(context.rax, 0);
        assert_eq!(context.rdi, 0);
        assert_eq!(context.r15, 0);
    }

    #[test]
    fn fork_copies_the_whole_vector_image_but_a_new_slot_starts_clean() {
        let mut table = ProcessTable::new(5);
        let parent = table.spawn(None, 0x1000, 0x9000, context(1)).unwrap();
        table.mark_running(parent);
        assert!(table.save_frame(parent, context(2), &[0xaa; 512], &[0x55; 256]));
        let a = table.clone_from(parent, 0x2000, 0xa000).unwrap();
        let b = table.fork_from_running(parent, 0x3000, 0xb000).unwrap();
        let c = table.fork_with_context(parent, 0x4000, 0xc000, context(3)).unwrap();
        let d = table.spawn(Some(parent), 0x5000, 0xd000, context(4)).unwrap();
        table.slot_mut(parent).unwrap().ymm_hi.fill(0);
        for child in [a, b, c] {
            let slot = table.slot(child).unwrap();
            assert_eq!(slot.fpu, [0xaa; 512]);
            assert_eq!(slot.ymm_hi, [0x55; 256]);
        }
        assert_eq!(table.slot(d).unwrap().ymm_hi, [0; 256]);
    }

    #[test]
    fn timer_rotates_peers_and_preserves_interrupted_registers() {
        let mut table = ProcessTable::new(3);
        let a = table.spawn(None, 0x1000, 0x9000, context(1)).unwrap();
        table.mark_running(a);
        let mut live = context(123);
        live.rcx = 7;
        live.r11 = 42;
        assert_eq!(table.preempt(a, 0x1000, live, &[9; 512], &[19; 256]), None);
        assert_eq!(table.slot(a).unwrap().state, SlotState::Running);
        let b = table.fork_with_context(a, 0x2000, 0x9000, live).unwrap();
        let c = table.fork_with_context(a, 0x3000, 0x9000, live).unwrap();
        assert_eq!(table.preempt(a, 0x2000, live, &[9; 512], &[19; 256]), None);
        assert_eq!(table.preempt(b, 0x2000, live, &[9; 512], &[19; 256]), None);
        assert_eq!(table.preempt(a, 0x1000, live, &[9; 512], &[19; 256]), Some(b));
        let saved = table.slot(a).unwrap();
        assert_eq!(saved.state, SlotState::Ready);
        assert_eq!(saved.context, live);
        assert_eq!(saved.fpu, [9; 512]);
        assert_eq!(saved.ymm_hi, [19; 256]);
        assert_eq!(table.slot(b).unwrap().ymm_hi, [0; 256]);
        table.mark_running(b);
        assert_eq!(table.preempt(b, 0x2000, live, &[8; 512], &[18; 256]), Some(c));
        table.mark_running(c);
        assert_eq!(table.preempt(c, 0x3000, live, &[7; 512], &[17; 256]), Some(a));
        assert_eq!(table.slot(a).unwrap().ymm_hi, [19; 256]);
        assert_eq!(table.slot(b).unwrap().ymm_hi, [18; 256]);
        assert_eq!(table.slot(c).unwrap().ymm_hi, [17; 256]);
    }
}
