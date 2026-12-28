//! Process descriptors refer only to this loader's process family. The event
//! is shared by aliases, but the right to wait always belongs to the parent.
#[cfg(all(test, not(feature = "tools")))]
use crate::prelude::*;
use super::{Machine, Report, Result, Target, WNOHANG, Wait};
use crate::runtime::events::{HUP, IN};
use core::cell::Cell;
use alloc::rc::Rc;

const NONBLOCK: u64 = 0x800;
const WEXITED: u64 = 4;
const WNOWAIT: u64 = 0x0100_0000;

#[derive(Clone, Copy)]
enum State {
    Running,
    Exited,
    Reaped,
}

pub(in crate::runtime) struct Handle {
    pub(in crate::runtime) pid: u64,
    state: Cell<State>,
}

impl Handle {
    fn new(pid: u64, exited: bool) -> Rc<Self> {
        Rc::new(Self {
            pid,
            state: Cell::new(if exited {
                State::Exited
            } else {
                State::Running
            }),
        })
    }

    pub(super) fn exited(&self) {
        self.state.set(State::Exited);
    }

    pub(super) fn reaped(&self) {
        self.state.set(State::Reaped);
    }

    pub(in crate::runtime) fn ready(&self) -> u32 {
        match self.state.get() {
            State::Running => 0,
            State::Exited => IN,
            State::Reaped => IN | HUP,
        }
    }
}

impl Machine<'_> {
    pub(super) fn clone_pidfd(&mut self, pid: u64, address: u64) -> Result<()> {
        let handle = Handle::new(pid, false);
        let fd = self.process_event(handle.clone(), 0)? as i32;
        if let Err(error) = self.vm.write(address, &fd.to_le_bytes()) {
            self.close_fd(fd);
            return Err(error);
        }
        self.family.pidfds.insert(pid, handle);
        Ok(())
    }

    pub(in crate::runtime) fn pidfd_open(&mut self, pid: u64, flags: u64) -> Result<u64> {
        if pid == 0 || pid > i32::MAX as u64 || flags & !NONBLOCK != 0 {
            return Err(22);
        }
        let caller = self.family.pid();
        let pid = self.family.scope().candidate(pid);
        let exited = self.family.zombies.get(&pid).is_some_and(|z| z.parent == caller);
        if !exited
            && pid != caller
            && !self
                .family
                .queue
                .iter()
                .any(|p| p.identity.pid == pid && p.identity.parent == caller)
        {
            return Err(3);
        }
        if let Some(handle) = self.family.pidfds.get(&pid) {
            return self.process_event(handle.clone(), flags);
        }
        let handle = Handle::new(pid, exited);
        let fd = self.process_event(handle.clone(), flags)?;
        self.family.pidfds.insert(pid, handle);
        Ok(fd)
    }

    pub(in crate::runtime) fn waitid(
        &mut self,
        [kind, id, address, options, usage, _]: [u64; 6],
    ) -> Result<u64> {
        // This runtime reports child exits. Accept stop and continue flags
        // alongside WEXITED, never claim a stop-only observation.
        if options & WEXITED == 0
            || options & !(WNOHANG | 2 | WEXITED | 8 | WNOWAIT | 0x2000_0000 | 0x4000_0000) != 0
        {
            return Err(22);
        }
        let mut nonblocking = false;
        let target = match kind {
            0 => Target::Any,
            1 if id > 0 && id <= i32::MAX as u64 => Target::Pid(self.family.scope().candidate(id)),
            2 if id == 0 => Target::Group(self.family.active.group.id()),
            2 if id <= i32::MAX as u64 => Target::Group(self.family.scope().candidate(id)),
            3 => {
                let fd = i32::try_from(id).map_err(|_| 9)?;
                let desc = self.fds.get(&fd).ok_or(9)?;
                let pid = self.events.process(fd).ok_or(22)?;
                nonblocking = desc.status() & NONBLOCK != 0;
                Target::Pid(pid)
            }
            _ => return Err(22),
        };
        let req = Wait {
            target,
            report: Report::Info {
                address,
                keep: options & WNOWAIT != 0,
            },
            usage,
        };
        if let Some(result) = self.family.collect(&mut self.vm, req)? {
            return Ok(result);
        }
        if options & WNOHANG != 0 {
            if address != 0 {
                self.vm.write(address, &[0; 128])?;
            }
        } else if nonblocking {
            return Err(11);
        } else {
            self.wait_child(req);
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::process::{PARENT_TID, PIDFD, SIGCHLD};
    use crate::{runtime::Registers, store::Store};

    fn clone_with_fd(m: &mut Machine<'_>, r: &mut Registers, address: u64) -> (u64, u64) {
        r.rax = 56;
        let child = m
            .syscall(r, [PIDFD | SIGCHLD, 0, address, 0, 0, 0])
            .unwrap();
        let fd = m.vm.word(address).unwrap() & 0xffff_ffff;
        (child, fd)
    }

    fn poll(m: &mut Machine<'_>, p: u64, fd: u64) -> u32 {
        m.vm.put(p, fd | ((IN as u64) << 32)).unwrap();
        let n = m.event_syscall(7, [p, 1, 0, 0, 0, 0]).unwrap();
        let result = (m.vm.word(p).unwrap() >> 48) as u32;
        assert_eq!(n, u64::from(result != 0));
        result
    }

    #[test]
    fn qt_probe_distinguishes_invalid_fds_and_unsupported_options() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers {
            rax: 247,
            ..Registers::default()
        };
        assert_eq!(
            m.syscall(&mut r, [3, i32::MAX as u64, 0, WEXITED | WNOHANG, 0, 0]),
            Err(9)
        );
        assert_eq!(m.waitid([3, 0, 0, WEXITED, 0, 0]), Err(22));
        assert_eq!(m.waitid([1, 0, 0, WEXITED, 0, 0]), Err(22));
        assert_eq!(m.waitid([0, 0, 0, WNOHANG, 0, 0]), Err(22));
        assert_eq!(m.waitid([0, 0, 0, WEXITED | 0x100, 0, 0]), Err(22));
        assert_eq!(m.waitid([0, 0, 0, WEXITED, 0, 0]), Err(10));
        assert_eq!(m.pidfd_open(0, 0), Err(22));
        assert_eq!(m.pidfd_open(1, 1), Err(22));
        assert_eq!(m.pidfd_open(88, 0), Err(3));
        r.rax = 434;
        let fd = m.syscall(&mut r, [1, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.waitid([3, fd, 0, WEXITED | WNOHANG, 0, 0]), Err(10));
    }

    #[test]
    fn pidfd_poll_dup_and_wnowait_share_one_exit_but_cannot_reap_twice() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let guard = 0x5a5a5a5a_ffffffff;
        m.vm.put(p, guard).unwrap();
        let (pid, fd) = clone_with_fd(&mut m, &mut r, p);
        assert!(m.fds[&(fd as i32)].cloexec);
        assert_eq!(m.vm.word(p).unwrap() >> 32, guard >> 32);
        let alias = m.duplicate_fd(fd as i32, None, 0, false).unwrap();
        assert_eq!(poll(&mut m, p + 8, fd), 0);
        assert!(m.close_fd(fd as i32));
        let info = p + 24;
        m.vm.write(info, &[0xcc; 128]).unwrap();
        assert_eq!(m.waitid([3, alias, info, WEXITED | WNOHANG, 0, 0]), Ok(0));
        assert_eq!(m.vm.read(info, 128).unwrap(), vec![0; 128]);
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.pid(), pid);
        assert_eq!(m.vm.word(p), Ok(guard));
        assert!(!m.fds.contains_key(&(fd as i32)));
        assert!(!m.fds.contains_key(&(alias as i32)));
        m.exit = Some(73);
        m.rotate(&mut r, false).unwrap();
        assert_eq!(poll(&mut m, p + 8, alias), IN);
        let reopened = m.pidfd_open(pid, 0).unwrap();
        assert_eq!(poll(&mut m, p + 8, reopened), IN);
        assert_eq!(m.waitid([3, alias, info, WEXITED | WNOWAIT, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(info), Ok(17));
        assert_eq!(m.vm.word(info + 8), Ok(1));
        assert_eq!(m.vm.word(info + 16), Ok(pid | (1000u64 << 32)));
        assert_eq!(m.vm.word(info + 24), Ok(73));
        assert_eq!(m.waitid([3, alias, p + 4090, WEXITED, 0, 0]), Err(14));
        assert_eq!(m.waitid([3, alias, info, WEXITED, p + 4095, 0]), Err(14));
        assert_eq!(poll(&mut m, p + 8, reopened), IN);
        assert_eq!(m.wait4([pid, p + 200, 0, 0, 0, 0]), Ok(pid));
        assert_eq!(m.vm.word(p + 200), Ok(73 << 8));
        assert_eq!(poll(&mut m, p + 8, alias), IN | HUP);
        assert_eq!(poll(&mut m, p + 8, reopened), IN | HUP);
        assert_eq!(m.waitid([3, alias, info, WEXITED, 0, 0]), Err(10));
        assert_eq!(m.pidfd_open(pid, 0), Err(3));
        assert!(m.family.pidfds.is_empty());
    }

    #[test]
    fn edge_triggered_pidfd_reports_exit_then_hangup_and_no_reuse() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let (child, fd) = clone_with_fd(&mut m, &mut r, p);
        let ep = m.event_syscall(291, [0; 6]).unwrap();
        let wait = [ep, p + 24, 4, 0, 0, 0];
        let data = 0x123456789abcdef0;
        m.vm.put(p, u64::from(IN) | (1 << 31)).unwrap();
        m.vm.put(p + 4, data).unwrap();
        assert_eq!(m.event_syscall(233, [ep, 1, fd, p, 0, 0]), Ok(0));
        assert_eq!(m.event_syscall(232, wait), Ok(0));
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.pid(), child);
        m.exit = Some(0);
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.event_syscall(232, wait), Ok(1));
        assert_eq!(m.vm.word(p + 24).unwrap() as u32, IN);
        assert_eq!(m.vm.word(p + 28), Ok(data));
        assert_eq!(m.event_syscall(232, wait), Ok(0));
        assert_eq!(m.waitid([3, fd, 0, WEXITED | WNOWAIT, 0, 0]), Ok(0));
        assert_eq!(m.event_syscall(232, wait), Ok(0));
        assert_eq!(m.waitid([3, fd, 0, WEXITED, 0, 0]), Ok(0));
        assert_eq!(m.event_syscall(232, wait), Ok(1));
        assert_ne!(m.vm.word(p + 24).unwrap() as u32 & HUP, 0);
        assert_eq!(m.vm.word(p + 28), Ok(data));
        assert_eq!(m.event_syscall(232, wait), Ok(0));
        assert!(m.close_fd(fd as i32));
        let next = m.event_syscall(290, [1, 0, 0, 0, 0, 0]).unwrap();
        if next != fd {
            m.duplicate_fd(next as i32, Some(fd as i32), 0, false)
                .unwrap();
        }
        assert_eq!(m.event_syscall(232, wait), Ok(0));
        assert_eq!(m.waitid([3, fd, 0, WEXITED, 0, 0]), Err(22));
    }

    #[test]
    fn blocking_waitid_resumes_with_zero_and_child_siginfo() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let pid = m.fork_process(&r, [SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
        let fd = m.pidfd_open(pid, NONBLOCK).unwrap();
        assert_eq!(m.waitid([3, fd, p, WEXITED, 0, 0]), Err(11));
        assert_eq!(m.waitid([3, fd, p, WEXITED | WNOHANG, 0, 0]), Ok(0));
        let other = m.pidfd_open(pid, 0).unwrap();
        assert_eq!(m.waitid([3, other, p, WEXITED, 0, 0]), Ok(0));
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.pid(), pid);
        m.exit = Some(46);
        m.rotate(&mut r, false).unwrap();
        assert_eq!((r.rax, m.family.pid()), (0, 1));
        assert_eq!(m.vm.word(p + 16).unwrap() & 0xffff_ffff, pid);
        assert_eq!(m.vm.word(p + 24), Ok(46));
        assert_eq!(m.wait4([pid, 0, 0, 0, 0, 0]), Err(10));
        assert_eq!(poll(&mut m, p + 160, fd), IN | HUP);
    }

    #[test]
    fn an_inherited_descriptor_cannot_reap_a_sibling() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let (pid, fd) = clone_with_fd(&mut m, &mut r, p);
        let sibling = m.fork_process(&r, [SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.pid(), sibling);
        assert!(m.events.has(fd as i32));
        assert_eq!(m.waitid([3, fd, p, WEXITED | WNOHANG, 0, 0]), Err(10));
        assert_eq!(m.pidfd_open(pid, 0), Err(3));
        m.exit = Some(1);
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.pid(), pid);
        assert_eq!(m.family.groups(112, 0, 0), Ok(pid));
        m.exit = Some(2);
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.pid(), 1);
        assert_eq!(m.waitid([2, 1, p, WEXITED, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(p + 16).unwrap() & 0xffff_ffff, sibling);
        assert_eq!(m.waitid([1, pid, p, WEXITED, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(p + 16).unwrap() & 0xffff_ffff, pid);
        assert_eq!(m.waitid([0, 0, p, WEXITED, 0, 0]), Err(10));
    }

    #[test]
    fn clone_pidfd_rejects_conflicting_or_unwritable_outputs_without_publishing() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers {
            rax: 56,
            ..Registers::default()
        };
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let flags = PIDFD | SIGCHLD;
        assert_eq!(
            m.syscall(&mut r, [flags | PARENT_TID, 0, p, 0, 0, 0]),
            Err(22)
        );
        assert_eq!(m.syscall(&mut r, [flags | 0x10100, 0, p, 0, 0, 0]), Err(22));
        assert_eq!(m.syscall(&mut r, [flags, 0, p + 4094, 0, 0, 0]), Err(14));
        m.limits[7].0 = 3;
        assert_eq!(m.syscall(&mut r, [flags, 0, p, 0, 0, 0]), Err(24));
        assert_eq!(m.fds.len(), 3);
        assert_eq!(m.family.count(), 0);
        assert!(m.family.pidfds.is_empty());
        assert_eq!(m.vm.word(p), Ok(0));
    }
}
