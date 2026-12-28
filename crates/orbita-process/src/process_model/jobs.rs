//! Job control in a single native process family.
use super::{Pid, ProcessTable, SlotState, Vec};

/// Uncatchable process stop.
pub const SIGSTOP: u32 = 19;
/// Resume execution independently of the handler's disposition.
pub const SIGCONT: u32 = 18;
/// Return immediately if no event matches.
pub const WNOHANG: u32 = 1;
/// Report an unconsumed stop.
pub const WUNTRACED: u32 = 2;
/// Report an unconsumed continuation.
pub const WCONTINUED: u32 = 8;

/// Errors from process group and session changes.
#[derive(Debug, PartialEq, Eq)]
pub enum GroupError {
    /// Missing process or unrelated target.
    Missing,
    /// Session boundary or session leader.
    Forbidden,
    /// A child has already executed a new image.
    Executed,
}

/// Process-local dispositions. Handler addresses remain in the SDK.
#[derive(Clone, Copy, Debug)]
pub struct Job {
    /// Process group identifier.
    pub group: Pid,
    /// Session identifier.
    pub session: Pid,
    executed: bool,
    blocked: u32,
    caught: u32,
    ignored: u32,
    pending: u32,
    // One bounded notification per kind, independent of SIGCHLD delivery.
    changes: u32,
    suppress_stop_notice: bool,
}

/// Result of applying a signal to one selected process.
#[derive(Debug, PartialEq, Eq)]
pub enum SignalAction {
    /// No action, including signal zero.
    Ignore,
    /// Delivery awaits a user-space signal checkpoint.
    Pending,
    /// The process can run again only after SIGCONT.
    Stop,
    /// The kernel must terminate the process even if it never makes a syscall.
    Terminate,
}

const SIGCHLD: u32 = 17;
const KILL: u32 = 1 << 8;
const STOP: u32 = 1 << (SIGSTOP - 1);
const CONT: u32 = 1 << (SIGCONT - 1);
const DEFAULT_IGNORE: u32 = (1 << (SIGCHLD - 1)) | CONT | (1 << 27);

impl Job {
    pub(super) fn root(pid: Pid) -> Self {
        Self {
            group: pid,
            session: pid,
            executed: false,
            blocked: 0,
            caught: 0,
            ignored: 0,
            pending: 0,
            changes: 0,
            suppress_stop_notice: false,
        }
    }

    pub(super) fn inherit(self) -> Self {
        Self {
            executed: false,
            pending: 0,
            changes: 0,
            ..self
        }
    }

    /// Exec keeps the mask, pending signals and ignored dispositions.
    pub fn exec(&mut self) {
        self.executed = true;
        self.caught = 0;
        self.suppress_stop_notice = false;
    }

    /// Update SDK policy without allowing SIGKILL or SIGSTOP to be caught.
    pub fn policy(&mut self, blocked: u32, caught: u32, ignored: u32) {
        let allowed = !(KILL | STOP);
        self.blocked = blocked & allowed;
        self.caught = caught & allowed;
        self.ignored = ignored & allowed;
        self.pending &= !self.ignored;
    }

    /// Set SA_NOCLDSTOP without suppressing waitpid events or exit signals.
    pub fn suppress_stop_notice(&mut self, suppress: bool) {
        self.suppress_stop_notice = suppress;
    }

    /// Deliver or coalesce a validated standard signal.
    pub fn send(&mut self, signo: u32) -> SignalAction {
        if !(1..32).contains(&signo) {
            return SignalAction::Ignore;
        }
        if signo == SIGSTOP {
            self.pending &= !CONT;
            return SignalAction::Stop;
        }
        let bit = 1 << (signo - 1);
        if self.ignored & bit != 0 {
            return SignalAction::Ignore;
        }
        if (self.caught | self.blocked) & bit != 0 {
            self.pending |= bit;
            SignalAction::Pending
        } else if DEFAULT_IGNORE & bit != 0 {
            SignalAction::Ignore
        } else {
            SignalAction::Terminate
        }
    }

    /// Whether the SDK needs control before retrying a blocking syscall.
    pub fn deliverable(&self) -> bool {
        self.pending & !self.blocked != 0
    }

    /// Transfer coalesced signals to the current SDK instance.
    pub fn take_pending(&mut self) -> u32 {
        core::mem::take(&mut self.pending)
    }

    /// Mask and ignored dispositions retained for a new SDK image.
    pub fn masks(&self) -> (u32, u32) {
        (self.blocked, self.ignored)
    }
}

/// POSIX target selection. The caller handles kill(-1)'s self exclusion.
pub fn matches_selector(selector: i32, own_group: Pid, pid: Pid, group: Pid) -> bool {
    match selector {
        -1 => true,
        0 => own_group == group,
        n if n > 0 => pid.0 == n as u64,
        n => group.0 == u64::from(n.unsigned_abs()),
    }
}

/// Root or matching sender real/effective and receiver real/saved UIDs.
pub fn may_signal(real: u32, effective: u32, target_real: u32, target_saved: u32) -> bool {
    effective == 0
        || [target_real, target_saved]
            .iter()
            .any(|&id| id == real || id == effective)
}

impl ProcessTable {
    /// Iterate records without exposing the backing vector.
    pub fn records(&self) -> impl Iterator<Item = &super::ProcessSlot> {
        self.slots.iter()
    }

    /// A closed launch family needs at least one peer to send a later
    /// SIGCONT. Check all recipients before committing a group stop.
    pub fn can_stop(&self, targets: &[Pid]) -> bool {
        self.slots.iter().any(|slot| {
            !targets.contains(&slot.pid)
                && matches!(
                    slot.state,
                    SlotState::Ready | SlotState::Running | SlotState::Blocked
                )
        })
    }

    /// Apply a validated signal. A stopped slot retains its saved context.
    /// A blocked syscall already points back to its retry instruction.
    pub fn signal(&mut self, pid: Pid, signo: u32) -> SignalAction {
        self.apply_signal(pid, signo, None)
    }

    /// Signal a family whose blocked slots hold rewound, interruptible syscalls.
    /// A handler can run and drain pending bits before the first resumed instruction.
    /// Commit the interruption on wake so the SDK can still decide on SA_RESTART.
    pub fn signal_interrupting(&mut self, pid: Pid, signo: u32, result: u64) -> SignalAction {
        self.apply_signal(pid, signo, Some(result))
    }

    fn apply_signal(&mut self, pid: Pid, signo: u32, interrupted: Option<u64>) -> SignalAction {
        let Some(slot) = self.slot_mut(pid) else {
            return SignalAction::Ignore;
        };
        if matches!(slot.state, SlotState::Exited(_)) {
            return SignalAction::Ignore;
        }
        let action = slot.job.send(signo);
        let change = match (signo, slot.state) {
            (SIGSTOP, SlotState::Stopped) => return SignalAction::Ignore,
            (SIGSTOP, _) => {
                slot.state = SlotState::Stopped;
                WUNTRACED
            }
            (SIGCONT, SlotState::Stopped) => {
                slot.state = SlotState::Ready;
                WCONTINUED
            }
            _ => {
                if action == SignalAction::Pending && slot.state == SlotState::Blocked {
                    // Let wait consume a ready child status first. Job control
                    // and masked signals also keep the original retry frame.
                    if let Some(result) = interrupted
                        && !matches!(signo, SIGCHLD | SIGCONT)
                        && slot.job.blocked & (1 << (signo - 1)) == 0
                    {
                        slot.context.interrupt_syscall(result);
                    }
                    slot.state = SlotState::Ready;
                }
                return action;
            }
        };
        slot.job.changes |= change;
        if let Some(parent) = slot.parent {
            if let Some(owner) = self.slot_mut(parent) {
                if !owner.job.suppress_stop_notice {
                    owner.job.send(SIGCHLD);
                }
            }
            self.wake(parent);
        }
        action
    }

    /// Consume at most one selected transition without reaping a live slot.
    /// If both kinds are pending, the most recent state identifies the newer one.
    pub fn take_change(&mut self, parent: Pid, selector: i32, options: u32) -> Option<(Pid, u32)> {
        let group = self.slot(parent)?.job.group;
        for child in &mut self.slots {
            let events = child.job.changes & options;
            if events == 0
                || child.parent != Some(parent)
                || matches!(child.state, SlotState::Exited(_))
                || !matches_selector(selector, group, child.pid, child.job.group)
            {
                continue;
            }
            let stop = events == WUNTRACED
                || (events == (WUNTRACED | WCONTINUED) && child.state != SlotState::Stopped);
            let (flag, status) = if stop {
                (WUNTRACED, (SIGSTOP << 8) | 0x7f)
            } else {
                (WCONTINUED, 0xffff)
            };
            child.job.changes &= !flag;
            return Some((child.pid, status));
        }
        None
    }

    /// Start a new session and process group unless already a group leader.
    pub fn setsid(&mut self, caller: Pid) -> Result<Pid, GroupError> {
        if self.slots.iter().any(|s| s.job.group == caller) {
            return Err(GroupError::Forbidden);
        }
        let job = &mut self.slot_mut(caller).ok_or(GroupError::Missing)?.job;
        job.group = caller;
        job.session = caller;
        Ok(caller)
    }

    /// Move self or an unexecuted child into a group in the same session.
    pub fn setpgid(&mut self, caller: Pid, target: Pid, group: Pid) -> Result<(), GroupError> {
        let session = self.slot(caller).ok_or(GroupError::Missing)?.job.session;
        let slot = self.slot(target).ok_or(GroupError::Missing)?;
        if matches!(slot.state, SlotState::Exited(_))
            || (caller != target && slot.parent != Some(caller))
        {
            return Err(GroupError::Missing);
        }
        if caller != target && slot.job.executed {
            return Err(GroupError::Executed);
        }
        if slot.job.session != session
            || target == session
            || (target != group
                && !self
                    .slots
                    .iter()
                    .any(|s| s.job.session == session && s.job.group == group))
        {
            return Err(GroupError::Forbidden);
        }
        self.slot_mut(target).unwrap().job.group = group;
        Ok(())
    }

    /// Adopt live and zombie children, leaving their groups and sessions intact.
    pub fn reparent(&mut self, old: Pid, adopter: Option<Pid>) {
        for slot in &mut self.slots {
            if slot.parent == Some(old) {
                slot.parent = adopter;
            }
        }
    }

    /// Wake waiters to retry after pipe progress or closure.
    pub fn retry_blocked(&mut self) {
        for slot in &mut self.slots {
            if slot.state == SlotState::Blocked {
                slot.state = SlotState::Ready;
            }
        }
    }
}

/// Per-process ownership of inherited pipe endpoints.
pub struct PipeEnds([Vec<(u32, bool)>; 2], [bool; 2]);

impl PipeEnds {
    /// Both ends initially belong to the creator.
    pub fn new(pid: u32) -> Self {
        Self([alloc::vec![(pid, false)], alloc::vec![(pid, false)]], [false; 2])
    }
    /// Descriptor-local CLOEXEC and shared endpoint nonblocking mode.
    pub fn flags(&mut self, pid: u32, writer: bool, set: Option<u64>) -> Option<u64> {
        let i = writer as usize;
        let owner = self.0[i].iter_mut().find(|o| o.0 == pid)?;
        if let Some(flags) = set {
            owner.1 = flags & 0x80000 != 0;
            self.1[i] = flags & 0x800 != 0;
        }
        Some(i as u64 | (owner.1 as u64) << 19 | (self.1[i] as u64) << 11)
    }

    /// Remove only marked endpoints of the replacing process.
    pub fn exec(&mut self, pid: u32) {
        for owners in &mut self.0 {
            owners.retain(|o| o.0 != pid || !o.1);
        }
    }

    /// Duplicate the parent's open endpoints only.
    pub fn inherit(&mut self, parent: u32, child: u32) {
        for owners in &mut self.0 {
            if let Some(&(_, flag)) = owners.iter().find(|o| o.0 == parent) {
                if !owners.iter().any(|o| o.0 == child) { owners.push((child, flag)); }
            }
        }
    }
    /// Whether this process can use the specified endpoint.
    pub fn owns(&self, pid: u32, writer: bool) -> bool {
        self.0[writer as usize].iter().any(|o| o.0 == pid)
    }
    /// Whether any process still holds the specified endpoint.
    pub fn open(&self, writer: bool) -> bool {
        !self.0[writer as usize].is_empty()
    }
    /// Close just the caller's copy.
    pub fn close(&mut self, pid: u32, writer: bool) -> bool {
        let owners = &mut self.0[writer as usize];
        let Some(i) = owners.iter().position(|o| o.0 == pid) else {
            return false;
        };
        owners.swap_remove(i);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SavedUserContext;

    fn spawn(table: &mut ProcessTable, parent: Option<Pid>) -> Pid {
        table
            .spawn(parent, 4096, 8192, SavedUserContext::default())
            .unwrap()
    }

    #[test]
    fn pipe_exec_keeps_unmarked_child_and_parent_ends() {
        let mut ends = PipeEnds::new(5);
        ends.flags(5, true, Some(0x80800));
        ends.inherit(5, 6);
        assert_eq!(ends.flags(6, true, None), Some(0x80801));
        ends.exec(6);
        assert!(ends.owns(5, true) && ends.owns(6, false));
        assert!(!ends.owns(6, true));
    }

    #[test]
    fn pending_signal_drained_before_resume_still_interrupts_wait_and_pipes() {
        const INTERRUPTED: u64 = (-13_i64) as u64;
        for (operation, signo) in [(140, 14), (136, 10), (137, 14)] {
            let mut t = ProcessTable::new(2);
            let waiter = spawn(&mut t, None);
            let peer = spawn(&mut t, Some(waiter));
            let bit = 1 << (signo - 1);
            t.slot_mut(waiter).unwrap().job.policy(0, bit, 0);
            t.mark_running(waiter);
            let mut frame = SavedUserContext::exec_image(0x9002, 0x7000);
            frame.restart_syscall(operation, 0x1240, 0x9002);
            t.save_frame(waiter, frame, &[42; 512], &[19; 256]);
            assert_eq!(t.block(waiter), Some(peer));
            t.mark_running(peer);
            assert_eq!(t.signal_interrupting(waiter, signo, INTERRUPTED), SignalAction::Pending);
            assert_eq!(t.next_ready(), Some(waiter));
            // A second tick may enter the trampoline before the SDK sees RAX.
            t.mark_ready(peer);
            t.mark_running(waiter);
            let slot = t.slot_mut(waiter).unwrap();
            assert_eq!(slot.job.take_pending(), bit);
            assert!(!slot.job.deliverable());
            frame.rip = 0x9002;
            frame.rax = INTERRUPTED;
            assert_eq!(slot.context, frame);
            assert_eq!(slot.fpu, [42; 512]);
            assert_eq!(slot.ymm_hi, [19; 256]);
        }
    }

    #[test]
    fn masked_signals_child_status_and_normal_wakeup_preserve_retry() {
        for (signo, masked) in [(14, true), (SIGCHLD, false), (SIGCONT, false)] {
            let mut t = ProcessTable::new(2);
            let waiter = spawn(&mut t, None);
            let peer = spawn(&mut t, Some(waiter));
            let bit = 1 << (signo - 1);
            let blocked = if masked { bit } else { 0 };
            t.slot_mut(waiter).unwrap().job.policy(blocked, bit, 0);
            t.mark_running(waiter);
            let mut frame = SavedUserContext::default();
            frame.restart_syscall(140, 0x1240, 0x9002);
            t.save_context(waiter, frame);
            assert_eq!(t.block(waiter), Some(peer));
            t.mark_running(peer);
            assert_eq!(t.signal_interrupting(waiter, signo, 99), SignalAction::Pending);
            assert_eq!(t.context(waiter), Some(frame));
            assert_eq!(t.slot(waiter).unwrap().job.deliverable(), !masked);
            // A normal wake can also win the race before a later signal.
            let slot = t.slot_mut(waiter).unwrap();
            slot.job.take_pending();
            slot.job.policy(0, 1 << 13, 0);
            t.mark_running(waiter);
            t.mark_ready(peer);
            assert_eq!(t.block(waiter), Some(peer));
            t.retry_blocked();
            assert_eq!(t.signal_interrupting(waiter, 14, 99), SignalAction::Pending);
            assert_eq!(t.context(waiter), Some(frame));
        }
    }

    #[test]
    fn stop_prevents_timer_and_pipe_wakeup_and_preserves_retry_frame() {
        let mut t = ProcessTable::new(3);
        let parent = spawn(&mut t, None);
        let child = spawn(&mut t, Some(parent));
        t.mark_running(child);
        let mut frame = SavedUserContext::default();
        frame.restart_syscall(136, 0x1240, 0x9002);
        t.save_frame(child, frame, &[42; 512], &[0x4b; 256]);
        assert_eq!(t.block(child), Some(parent));
        t.mark_running(parent);
        assert_eq!(t.signal_interrupting(child, SIGSTOP, 99), SignalAction::Stop);
        assert_eq!(t.live_count(), 2);
        assert!(!t.wake(child));
        t.retry_blocked();
        assert_eq!(t.next_ready(), None);
        assert_eq!(t.signal_interrupting(child, SIGCONT, 99), SignalAction::Ignore);
        assert_eq!(t.next_ready(), Some(child));
        let slot = t.slot(child).unwrap();
        assert_eq!(slot.context, frame);
        assert_eq!(slot.fpu, [42; 512]);
        assert_eq!(slot.ymm_hi, [0x4b; 256]);
        assert_eq!(slot.state, SlotState::Ready);
    }

    #[test]
    fn wait_changes_are_filtered_reported_once_and_never_reap() {
        let mut t = ProcessTable::new(3);
        let parent = spawn(&mut t, None);
        let child = spawn(&mut t, Some(parent));
        let other = spawn(&mut t, Some(parent));
        t.setpgid(parent, child, child).unwrap();
        t.signal(child, SIGSTOP);
        t.signal(child, SIGSTOP);
        assert_eq!(t.take_change(parent, -1, WNOHANG), None);
        assert_eq!(t.take_change(parent, -1, WCONTINUED), None);
        assert_eq!(t.take_change(parent, 0, WUNTRACED), None);
        assert_eq!(t.take_change(other, -1, WUNTRACED), None);
        assert_eq!(
            t.take_change(parent, -(child.0 as i32), WUNTRACED),
            Some((child, 0x137f))
        );
        assert_eq!(t.take_change(parent, -1, WUNTRACED), None);
        assert_eq!(t.reap(child), None);
        t.signal(child, SIGCONT);
        t.signal(child, SIGCONT);
        assert_eq!(
            t.take_change(parent, child.0 as i32, WCONTINUED),
            Some((child, 0xffff))
        );
        assert_eq!(t.take_change(parent, -1, WCONTINUED), None);
        t.signal(child, SIGSTOP);
        t.exit(child, 137);
        assert_eq!(t.take_change(parent, -1, WUNTRACED), None);
        assert_eq!(t.reap(child), Some(137));
    }

    #[test]
    fn stop_and_continue_wake_parent_even_when_sigchld_is_suppressed() {
        let mut t = ProcessTable::new(2);
        let parent = spawn(&mut t, None);
        let child = spawn(&mut t, Some(parent));
        t.slot_mut(parent).unwrap().job.policy(0, 1 << 16, 0);
        t.mark_running(parent);
        t.block(parent);
        t.mark_running(child);
        assert!(t.can_stop(&[child]));
        assert!(!t.can_stop(&[parent, child]));
        t.signal(child, SIGSTOP);
        assert_eq!(t.next_ready(), Some(parent));
        assert_eq!(t.slot_mut(parent).unwrap().job.take_pending(), 1 << 16);
        t.slot_mut(parent).unwrap().job.suppress_stop_notice(true);
        t.mark_running(parent);
        t.block(parent);
        t.signal(child, SIGCONT);
        assert_eq!(t.slot(parent).unwrap().state, SlotState::Ready);
        assert_eq!(t.slot_mut(parent).unwrap().job.take_pending(), 0);
        let both = WUNTRACED | WCONTINUED;
        assert_eq!(t.take_change(parent, -1, both), Some((child, 0x137f)));
        assert_eq!(t.take_change(parent, -1, both), Some((child, 0xffff)));
    }

    #[test]
    fn continue_resumes_even_if_blocked_or_ignored_and_stop_discards_pending_cont() {
        let mut t = ProcessTable::new(2);
        let parent = spawn(&mut t, None);
        let child = spawn(&mut t, Some(parent));
        t.slot_mut(child)
            .unwrap()
            .job
            .policy(STOP | CONT, STOP, STOP);
        t.signal(child, SIGSTOP);
        assert_eq!(t.signal(child, SIGCONT), SignalAction::Pending);
        assert_eq!(t.slot(child).unwrap().state, SlotState::Ready);
        assert!(!t.slot(child).unwrap().job.deliverable());
        t.signal(child, SIGSTOP);
        assert_eq!(t.slot_mut(child).unwrap().job.take_pending(), 0);
        t.slot_mut(child).unwrap().job.policy(0, 0, CONT);
        t.signal(child, SIGCONT);
        assert_eq!(t.slot(child).unwrap().state, SlotState::Ready);
        assert_eq!(t.slot_mut(child).unwrap().job.take_pending(), 0);
        t.signal(child, SIGSTOP);
        assert_eq!(t.signal(child, 9), SignalAction::Terminate);
    }

    #[test]
    fn session_and_group_boundaries_survive_fork_and_exec() {
        let mut table = ProcessTable::new(5);
        let root = spawn(&mut table, None);
        let leader = spawn(&mut table, Some(root));
        let child = spawn(&mut table, Some(root));
        assert_eq!(table.setsid(root), Err(GroupError::Forbidden));
        assert_eq!(
            table.setpgid(root, child, Pid(100)),
            Err(GroupError::Forbidden)
        );
        table.setpgid(root, leader, leader).unwrap();
        table.setpgid(root, child, leader).unwrap();
        assert_eq!(table.setsid(leader), Err(GroupError::Forbidden));
        assert_eq!(table.setsid(child), Ok(child));
        assert_eq!(table.setpgid(root, child, root), Err(GroupError::Forbidden));
        let nested = spawn(&mut table, Some(child));
        assert_eq!(table.slot(nested).unwrap().job.group, child);
        assert_eq!(table.slot(nested).unwrap().job.session, child);
        assert_eq!(table.setpgid(root, nested, root), Err(GroupError::Missing));
        table.slot_mut(nested).unwrap().job.exec();
        assert_eq!(
            table.setpgid(child, nested, nested),
            Err(GroupError::Executed)
        );
        assert_eq!(table.setpgid(nested, nested, nested), Ok(()));
    }

    #[test]
    fn adopts_live_and_zombie_children_and_retains_session() {
        let mut t = ProcessTable::new(4);
        let root = spawn(&mut t, None);
        let child = spawn(&mut t, Some(root));
        t.setsid(child).unwrap();
        let a = spawn(&mut t, Some(child));
        let b = spawn(&mut t, Some(child));
        t.exit(b, 47);
        t.exit(child, 0);
        t.reparent(child, Some(root));
        for pid in [a, b] {
            let slot = t.slot(pid).unwrap();
            assert_eq!(slot.parent, Some(root));
            assert_eq!(slot.job.session, child);
            assert_eq!(slot.job.group, child);
        }
        assert_eq!(t.reap(b), Some(47));
        t.reparent(root, None);
        assert_eq!(t.slot(a).unwrap().parent, None);
    }

    #[test]
    fn selectors_and_permissions_cover_groups_and_uid_transitions() {
        for (selector, expected) in [
            (0, false),
            (-1, true),
            (7, true),
            (4, false),
            (-4, true),
            (i32::MIN, false),
        ] {
            assert_eq!(matches_selector(selector, Pid(3), Pid(7), Pid(4)), expected);
        }
        assert!(matches_selector(0, Pid(4), Pid(7), Pid(4)));
        assert!(may_signal(1, 0, 3, 4));
        assert!(may_signal(1, 2, 2, 4));
        assert!(may_signal(1, 2, 3, 1));
        assert!(!may_signal(1, 2, 3, 4));
    }

    #[test]
    fn policy_coalesces_pending_and_resets_caught_dispositions_on_exec() {
        use SignalAction::*;
        let mut job = Job::root(Pid(42));
        assert_eq!(job.send(17), Ignore);
        assert_eq!(job.send(13), Terminate);
        job.policy(1 << 12, (1 << 16) | KILL, 1 << 9);
        assert_eq!(job.send(13), Pending);
        assert!(!job.deliverable());
        assert_eq!(job.send(17), Pending);
        assert!(job.deliverable());
        assert_eq!(job.send(17), Pending);
        assert_eq!(job.send(10), Ignore);
        assert_eq!(job.send(9), Terminate);
        assert_eq!(job.inherit().take_pending(), 0);
        assert_eq!(job.take_pending(), (1 << 12) | (1 << 16));
        job.exec();
        assert_eq!(job.send(17), Ignore);
        assert_eq!(job.send(13), Pending);
        assert_eq!(job.send(10), Ignore);
    }

    #[test]
    fn pipe_closes_only_on_last_reader_and_does_not_reopen_on_fork() {
        let mut ends = PipeEnds::new(1);
        ends.inherit(1, 2);
        assert!(ends.close(1, false));
        assert!(!ends.close(1, false));
        assert!(ends.open(false));
        ends.inherit(1, 3);
        assert!(!ends.owns(3, false));
        assert!(ends.owns(3, true));
        assert!(ends.close(2, false));
        assert!(!ends.open(false));
    }
}
