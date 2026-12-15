//! Job control in a single native process family.
use super::{Pid, ProcessTable, SlotState, Vec};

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
}

/// Result of applying a signal to one selected process.
#[derive(Debug, PartialEq, Eq)]
pub enum SignalAction {
    /// No action, including signal zero.
    Ignore,
    /// Delivery awaits a user-space signal checkpoint.
    Pending,
    /// The kernel must terminate the process even if it never makes a syscall.
    Terminate,
}

const KILL: u32 = 1 << 8;
const STOP: u32 = 1 << 18;
const DEFAULT_IGNORE: u32 = (1 << 16) | (1 << 27);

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
        }
    }

    pub(super) fn inherit(self) -> Self {
        Self {
            executed: false,
            pending: 0,
            ..self
        }
    }

    /// Exec keeps the mask, pending signals and ignored dispositions.
    pub fn exec(&mut self) {
        self.executed = true;
        self.caught = 0;
    }

    /// Update SDK policy without allowing SIGKILL or SIGSTOP to be caught.
    pub fn policy(&mut self, blocked: u32, caught: u32, ignored: u32) {
        let allowed = !(KILL | STOP);
        self.blocked = blocked & allowed;
        self.caught = caught & allowed;
        self.ignored = ignored & allowed;
        self.pending &= !self.ignored;
    }

    /// Deliver or coalesce a validated standard signal.
    pub fn send(&mut self, signo: u32) -> SignalAction {
        if !(1..32).contains(&signo) {
            return SignalAction::Ignore;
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
pub struct PipeEnds([Vec<u32>; 2]);

impl PipeEnds {
    /// Both ends initially belong to the creator.
    pub fn new(pid: u32) -> Self {
        Self([alloc::vec![pid], alloc::vec![pid]])
    }
    /// Duplicate the parent's open endpoints only.
    pub fn inherit(&mut self, parent: u32, child: u32) {
        for owners in &mut self.0 {
            if owners.contains(&parent) && !owners.contains(&child) {
                owners.push(child);
            }
        }
    }
    /// Whether this process can use the specified endpoint.
    pub fn owns(&self, pid: u32, writer: bool) -> bool {
        self.0[writer as usize].contains(&pid)
    }
    /// Whether any process still holds the specified endpoint.
    pub fn open(&self, writer: bool) -> bool {
        !self.0[writer as usize].is_empty()
    }
    /// Close just the caller's copy.
    pub fn close(&mut self, pid: u32, writer: bool) -> bool {
        let owners = &mut self.0[writer as usize];
        let Some(i) = owners.iter().position(|id| *id == pid) else {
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
