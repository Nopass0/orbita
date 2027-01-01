//! A faulted user frame can never be scheduled again. Reap only its
//! process group when another private process can take ownership.
use super::*;

impl Machine<'_> {
    #[cfg(feature = "syscall-tail")]
    pub(in crate::runtime) fn record_call(&mut self, nr: u64, error: Option<i32>) {
        let primary = self.family.pid() == 1;
        let call = self.tail.push(nr, self.tid == self.family.local_pid(), primary, error);
        self.family.active.activity.push(call);
        #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
        if primary && self.tid == self.family.local_pid() {
            self.events.3.after(nr, error);
        }
    }

    pub(in crate::runtime) fn retire_faulted_child(
        &mut self,
        regs: &mut Registers,
    ) -> core::result::Result<bool, String> {
        if self.family.pid() == 1 || self.family.count() == 0 {
            return Ok(false);
        }
        // FAULT_KILL_SENTINEL has Orbita's conventional signal 11 status.
        // Keep it distinct from an application returning exit code 139.
        #[cfg(feature = "source-outcome")]
        self.tail.freeze_wait(&self.family.active.request);
        #[cfg(feature = "syscall-tail")]
        self.tail.record_fault(
            self.family.active.diagnostics,
            &self.family.active.activity,
            self.family.scope(),
            self.family.local_pid() == 1,
            self.tasks.has_siblings(),
        );
        self.terminate_signal(11);
        self.flush(true);
        self.rotate(regs, false)?;
        if let Some(stats) = &mut self.metrics {
            stats.child_faults += 1;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "syscall-tail")]
    #[test]
    fn first_fault_keeps_only_its_own_resolved_file_categories() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/proc\0self/task/\0").unwrap();
        for n in 0..2 {
            m.fork_process(&r, [SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
            m.rotate(&mut r, false).unwrap();
            if n == 0 {
                let dir = m.files(257, [(-100i64) as u64, p, 65536, 0, 0, 0]).unwrap();
                assert_eq!(m.files(262, [dir, p + 6, p + 128, 0, 0, 0]), Ok(0));
                m.vm.write(p + 20, b"/home/secret\0").unwrap();
                assert_eq!(m.files(21, [p + 20, 0, 0, 0, 0, 0]), Err(2));
            }
            assert!(m.retire_faulted_child(&mut r).unwrap());
            assert_eq!(m.family.pid(), 1);
            assert_eq!(
                m.tail.child.unwrap().to_string(),
                "Open/Proc,Metadata/TaskList,Access/Home"
            );
        }
    }

    #[test]
    fn parent_waits_for_a_signal_and_never_executes_the_stale_frame() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        m.metrics = Some(Box::default());
        let mut r = Registers {
            rip: 0x1000,
            ..Default::default()
        };
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.put(p, 13).unwrap();
        let id = m.fork_process(&r, [SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
        r.rax = id;
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.pid(), id);
        m.vm.put(p, 17).unwrap();
        m.rotate(&mut r, true).unwrap();
        assert_eq!(m.family.pid(), 1);
        assert_eq!(m.wait4([id, p + 8, 0, 0, 0, 0]), Ok(0));
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.pid(), id);
        r.rip = u64::MAX;
        r.rax = 231; // No exit_group from the dead frame.
        assert_eq!(m.retire_faulted_child(&mut r), Ok(true));
        assert_eq!((m.family.pid(), r.rip, r.rax), (1, 0x1000, id));
        assert_eq!(m.family.count(), 0);
        assert_eq!(m.vm.word(p), Ok(13));
        assert_eq!(m.vm.word(p + 8), Ok(11));
        assert_eq!(m.wait4([id, 0, 0, 0, 0, 0]), Err(10));
        assert_eq!(m.exit, None);
        let stats = m.metrics.as_ref().unwrap();
        assert_eq!((stats.calls, stats.timers, stats.child_faults), (0, 0, 1));
    }

    #[test]
    fn primary_fault_is_terminal_even_with_a_queued_child() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers::default();
        assert!(!m.retire_faulted_child(&mut r).unwrap());
        m.fork_process(&r, [SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
        assert!(!m.retire_faulted_child(&mut r).unwrap());
        assert_eq!((m.family.pid(), m.family.count(), m.exit), (1, 1, None));
    }

    #[test]
    fn all_child_threads_are_retired_without_terminating_the_parent() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let id = m.fork_process(&r, [SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
        r.rax = id;
        m.rotate(&mut r, false).unwrap();
        m.thread(&r, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.tasks.siblings().len(), 1);
        assert!(m.retire_faulted_child(&mut r).unwrap());
        assert_eq!(
            (m.family.pid(), m.family.count(), m.tasks.siblings().len()),
            (1, 0, 0)
        );
        assert_eq!(m.wait4([id, p, 0, 0, 0, 0]), Ok(id));
        assert_eq!(m.vm.word(p), Ok(11));
    }

    #[test]
    fn vfork_parent_resumes_with_its_shared_image_and_one_child_status() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let id = m
            .fork_process(&r, [VM | VFORK | SIGCHLD, p + 4096, 0, 0, 0, 0])
            .unwrap();
        r.rax = id;
        m.rotate(&mut r, false).unwrap();
        m.vm.put(p, 77).unwrap();
        assert!(m.retire_faulted_child(&mut r).unwrap());
        assert_eq!((m.family.pid(), r.rax), (1, id));
        assert_eq!(m.vm.word(p), Ok(77));
        assert_eq!(m.wait4([id, p + 8, 0, 0, 0, 0]), Ok(id));
        assert_eq!(m.vm.word(p + 8), Ok(11));
        assert_eq!(m.wait4([id, 0, 0, 0, 0, 0]), Err(10));
    }

    #[test]
    fn no_surviving_branch_means_no_attempt_to_rotate() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers::default();
        let id = m.fork_process(&r, [SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
        m.rotate(&mut r, false).unwrap();
        // Simulate the last owner being lost. No queue means no live
        // process to wake, even if the current identity is not PID 1.
        m.family.queue.clear();
        assert_eq!((m.family.pid(), m.family.count()), (id, 0));
        assert_eq!(m.retire_faulted_child(&mut r), Ok(false));
        assert_eq!(m.exit, None);
        assert!(m.family.zombies.is_empty());
    }

    #[test]
    fn orphaned_grandchild_remains_waitable_by_the_surviving_root() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let parent = m.fork_process(&r, [SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
        r.rax = parent;
        m.rotate(&mut r, false).unwrap();
        let child = m.fork_process(&r, [SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
        r.rax = child;
        m.rotate(&mut r, false).unwrap();
        assert_eq!((m.family.pid(), m.family.parent()), (child, parent));
        m.rotate(&mut r, true).unwrap();
        assert_eq!(m.family.pid(), 1);
        assert_eq!(m.wait4([parent, p, 0, 0, 0, 0]), Ok(0));
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.pid(), parent);
        assert!(m.retire_faulted_child(&mut r).unwrap());
        assert_eq!((m.family.pid(), m.family.parent()), (child, 1));
        m.exit = Some(27);
        m.rotate(&mut r, false).unwrap();
        assert_eq!((m.family.pid(), r.rax, m.vm.word(p)), (1, parent, Ok(11)));
        assert_eq!(m.wait4([child, p + 8, 0, 0, 0, 0]), Ok(child));
        assert_eq!(m.vm.word(p + 8), Ok(27 << 8));
        assert!(m.family.zombies.is_empty());
    }
}
