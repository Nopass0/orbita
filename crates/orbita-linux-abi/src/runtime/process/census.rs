//! Stable order across rotations, without publishing any task identifiers.
//! Counters cover completed dispatch attempts only, excluding local replies.
use super::*;
use core::fmt::Write;

// Chromium can create the first visible window before its document
// renderer starts. Keep later service and renderer groups observable,
// without letting a fork storm expand a serial record without bound.
const SAMPLES: usize = 24;

impl Machine<'_> {
    // A group tail may end on a sibling or a child. Record the role
    // of the actual stopped primary task separately, before any teardown.
    // Keep the selected task in the pre-fault runnable count, without
    // inspecting its registers or resolving any further guest data.
    pub(in crate::runtime) fn resume_failure(&self, fault: bool) -> String {
        let mut text = self.tail.failure();
        if !fault || self.family.pid() != 1 || self.scheduler_parked || text.try_reserve(896).is_err() {
            return text;
        }
        let leader = self.family.local_pid();
        let role = if self.tid == leader { "Main" } else { "Worker" };
        let active = &self.family.active;
        let _ = write!(text, " primary_fault={role} lookups={}", active.diagnostics);
        active.activity.progress(&mut text, self.family.scope(), true, leader == 1);
        self.tasks.append_waits(&mut text, leader, Some(self.tid));
        if self.tid == leader && text.try_reserve(288).is_ok() {
            self.append_primary_io(&mut text);
        }
        text
    }

    // Freeze only the first CPU breakpoint, before creating its signal
    // frame. A later crash reporter may queue a separate signal, issue
    // new calls or reap this group before the window is closed.
    pub(in crate::runtime) fn note_breakpoint(&mut self) {
        if !self.metrics.as_ref().is_some_and(|m| m.breakpoints.origin.is_empty()) {
            return;
        }
        let (action, mask) = self.trap_status();
        let primary = self.family.pid() == 1;
        let leader = self.tid == self.family.local_pid();
        let role = match (primary, leader) {
            (true, true) => "Main", (true, false) => "Worker",
            (false, true) => "ChildMain", (false, false) => "ChildWorker",
        };
        let Some(stats) = &mut self.metrics else { return };
        let text = &mut stats.breakpoints.origin;
        if text.try_reserve(640).is_err() {
            return;
        }
        let _ = write!(text, "role={role} sigtrap={action}/{mask}");
        self.family.active.activity.before_breakpoint(text);
        if let Some(capture) = &mut self.capture
            && let Some(stage) = capture.before_breakpoint()
        {
            let _ = write!(text, " stderr={stage}");
            capture.append_last_write(text, self.family.pid(), self.tid);
        }
    }

    pub(in crate::runtime) fn task_activity(&self) -> Option<String> {
        let mut text = String::new();
        let count = self.family.queue.len() + 1;
        text.try_reserve(32 + 400 * count.min(SAMPLES)).ok()?;
        write!(text, "groups={count} limit={SAMPLES}").ok()?;
        // The active group rotates at every handoff. Select the oldest
        // groups in creation order, including the primary, without sorting
        // or modifying the real scheduler queue.
        let mut previous = 0;
        for _ in 0..count.min(SAMPLES) {
            let current = (!self.scheduler_parked).then_some(self.tid);
            let active = (&self.family.active, &self.tasks, current);
            let queued = self.family.queue.iter().map(|b| (&b.identity, &b.tasks, None));
            let (identity, tasks, selected) = core::iter::once(active)
                .chain(queued)
                .filter(|(identity, ..)| identity.pid > previous)
                .min_by_key(|(identity, ..)| identity.pid)?;
            previous = identity.pid;
            let leader = identity.scope.local(identity.pid);
            identity.activity.progress(&mut text, identity.scope, identity.pid == 1, leader == 1);
            tasks.append_waits(&mut text, leader, selected);
        }
        Some(text)
    }
}

#[cfg(all(feature = "source-key-proof", feature = "source-origin"))]
mod clock;

// Borrow only the original group, irrespective of the last scheduled
// group or its namespace. Do not resolve a wait or read registers.
#[cfg(all(feature = "source-key-proof", feature = "source-origin"))]
pub(in crate::runtime) struct Startup<'a> {
    #[cfg(not(target_os = "orbita"))]
    tail: &'a crate::runtime::tail::Tail,
    owner: Option<&'a Identity>,
    waits: [usize; 13],
    epolls: [u64; 2],
    #[cfg(not(target_os = "orbita"))]
    resumed: Option<&'a crate::runtime::events::resume::Resumed>,
    pub(in crate::runtime) poll: Option<&'a crate::runtime::events::Interests>,
    clock: clock::Sample,
    groups: usize,
    peers: usize,
    runnable: usize,
}

#[cfg(all(feature = "source-key-proof", feature = "source-origin"))]
impl Machine<'_> {
    pub(in crate::runtime) fn display_watchers(
        &self,
        server: &crate::runtime::unix::Local,
        observed: &mut crate::runtime::unix::observed::Observed,
    ) {
        let current = (!self.scheduler_parked).then_some(&self.local);
        let active = (&self.events, &self.tasks, current);
        let saved = self.family.queue.iter().map(|b| (&b.events, &b.tasks, None));
        for (events, tasks, selected) in core::iter::once(active).chain(saved) {
            events.display_interests(server, observed);
            observed.other_poll |= tasks.other_poll_has(server, selected);
        }
    }

    pub(in crate::runtime) fn startup_activity(&self) -> Startup<'_> {
        self.startup_activity_at(crate::time::Instant::now())
    }

    fn startup_activity_at(&self, now: crate::time::Instant) -> Startup<'_> {
        let current = (!self.scheduler_parked).then_some(self.tid);
        let active = (&self.family.active, &self.tasks, current, &self.events);
        let queued = self.family.queue.iter().map(|b| (&b.identity, &b.tasks, None, &b.events));
        let mut sample = Startup {
            #[cfg(not(target_os = "orbita"))]
            tail: &self.tail,
            owner: None,
            waits: [0; 13],
            epolls: [0; 2],
            #[cfg(not(target_os = "orbita"))]
            resumed: None,
            poll: None,
            clock: clock::Sample::new(self.start, now),
            groups: 1 + self.family.queue.len(),
            peers: 0,
            runnable: 0,
        };
        for (identity, tasks, selected, events) in core::iter::once(active).chain(queued) {
            let (waits, polling) = tasks.startup_waits(identity.scope.local(identity.pid), selected, |leader, at| {
                sample.clock.record(identity.pid == 1, leader, at);
            });
            if identity.pid == 1 {
                sample.owner = Some(identity);
                sample.waits = waits;
                sample.epolls = events.1;
                #[cfg(not(target_os = "orbita"))]
                { sample.resumed = Some(&events.3); }
                if polling {
                    sample.poll = events.2.as_ref();
                }
            } else {
                sample.peers += waits[2..12].iter().sum::<usize>();
                sample.runnable += waits[2];
            }
        }
        sample
    }
}

#[cfg(all(feature = "source-key-proof", feature = "source-origin"))]
impl core::fmt::Display for Startup<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, " origin={}/{}/{} waits=", self.groups, self.peers, self.runnable)?;
        let Some(owner) = self.owner else { return f.write_str("-") };
        let mut sep = "";
        for field in self.waits {
            write!(f, "{sep}{field}")?;
            sep = "/";
        }
        owner.activity.startup(f, &owner.diagnostics)?;
        write!(f, " clock={}", self.clock)?;
        #[cfg(not(target_os = "orbita"))]
        if let Some(resumed) = self.resumed {
            resumed.write(f)?;
        }
        if let Some([slots, all, reads, writes, normal, services]) = self.poll.map(|p| p.fields) {
            write!(f, " interests={slots}/{all}/{reads}/{writes}/{normal}/{services}")?;
        }
        let [checks, ready] = self.epolls;
        if checks != 0 {
            write!(f, " epolls={checks}/{ready}")?;
        }
        #[cfg(not(target_os = "orbita"))]
        self.tail.advice.write(f)?;
        #[cfg(not(target_os = "orbita"))]
        if self.tail.origin.opened_archive() {
            self.tail.probes.write(f)?;
            self.tail.forks.write(f)?;
        }
        #[cfg(not(target_os = "orbita"))]
        self.tail.origin.write(f)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primary_fault_observes_selected_task_without_guessing_from_the_latest_call() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/home/secret-name\0").unwrap();
        assert_eq!(m.files(21, [p, 0, 0, 0, 0, 0]), Err(2));
        m.local.set_name(b"private-leader");
        m.thread(&r, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
        m.record_call(21, Some(2));
        let initial = m.task_activity().unwrap();
        assert_eq!(m.resume_failure(false), m.tail.failure());
        assert!(m.resume_failure(true).contains(" primary_fault=Main lookups=Access/Home group=Primary "));
        // An ordinary syscall return does not preempt a runnable leader.
        // Request the same handoff as sched_yield before sampling its peer.
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.tid, m.family.local_pid());
        m.yield_thread();
        m.rotate(&mut r, false).unwrap();
        assert_ne!(m.tid, m.family.local_pid());
        let text = m.resume_failure(true);
        assert!(text.contains(" primary_fault=Worker lookups=Access/Home group=Primary "));
        assert!(text.contains(" recent M21/2 errors M21/2 main=Ready deadline=0 ready=2 "));
        assert!(!text.contains("secret-name") && !text.contains("private-leader"));
        assert_eq!(m.task_activity(), Some(initial));
        assert_eq!(m.resume_failure(true), text);
    }

    #[test]
    fn parked_epoll_does_not_invent_a_leader_or_consume_an_edge() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let ep = m.event_syscall(291, [0; 6]).unwrap();
        let fd = m.event_syscall(290, [0; 6]).unwrap();
        m.vm.put(p, 1 | (1 << 31)).unwrap();
        m.vm.put(p + 4, 0x1122334455667788).unwrap();
        m.event_syscall(233, [ep, 1, fd, p, 0, 0]).unwrap();
        m.event_syscall(232, [ep, p + 32, 1, 60_000, 0, 0]).unwrap();
        m.rotate(&mut r, false).unwrap();
        assert!(m.scheduler_parked);
        let text = m.task_activity().unwrap();
        assert!(text.contains("main=Epoll deadline=1 ready=0 futex=0 poll=0 epoll=1"));
        assert!(text.ends_with("timed=1"));
        #[cfg(all(feature = "source-key-proof", feature = "source-origin"))]
        let saved = m.startup_activity_at(m.start).to_string();
        #[cfg(all(feature = "source-key-proof", feature = "source-origin"))]
        assert!(saved.starts_with(concat!(
            " origin=1/0/0 waits=3/1/0/0/0/1/0/0/0/0/0/0/1",
            " seen=0 leader=0 recent=- errors=- files=- clock=0/"
        )));
        m.events.write(fd as i32, &1u64.to_le_bytes(), 1).unwrap();
        assert_eq!(m.task_activity(), Some(text));
        #[cfg(all(feature = "source-key-proof", feature = "source-origin"))]
        assert_eq!(m.startup_activity_at(m.start).to_string(), saved);
        assert_eq!(m.vm.word(p + 36), Ok(0));
        m.poll_runnable(&mut r).unwrap();
        assert!(!m.scheduler_parked);
        assert_eq!(r.rax, 1);
        assert_eq!(m.vm.word(p + 36), Ok(0x1122334455667788));
        assert_eq!(m.event_syscall(232, [ep, p + 32, 1, 0, 0, 0]), Ok(0));
    }

    #[test]
    fn runnable_worker_and_parked_main_have_separate_progress() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let mut r = Registers::default();
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.thread(&r, [0x10100, p + 4096, 0, 0, 0, 0]).unwrap();
        m.local.set_name(b"private-main");
        m.futex([p, 128, 0, 0, 0, 0]).unwrap();
        m.record_call(202, None);
        m.rotate(&mut r, false).unwrap();
        m.record_call(444, Some(38));
        m.record_call(46, Some(11));
        m.record_call(47, None);
        let sample = m.task_activity().unwrap();
        assert_eq!(sample, concat!(
            "groups=1 limit=24 group=Primary calls=4 main_calls=1 recent W444/38 W46/11 W47",
            " errors W444/38 W46/11 main=Futex deadline=0 ready=1 futex=1",
            " poll=0 epoll=0 read=0 write=0 child=0 signal=0 sleep=0 other=0 timed=0"
        ));
        assert_eq!(m.futex([p, 129, 1, 0, 0, 0]), Ok(1));
        assert!(m.task_activity().unwrap().contains("main=Ready deadline=0 ready=2 futex=0"));
    }

    #[test]
    fn private_init_is_local_and_rotation_preserves_order() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let mut r = Registers::default();
        m.record_call(56, None);
        m.fork_process(&r, [NEWUSER | NEWPID | SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
        let before = m.task_activity().unwrap();
        assert!(before.starts_with("groups=2 limit=24 group=Primary calls=1 main_calls=1 recent M56 errors main=Ready"));
        assert!(before.contains(" group=PrivateInit calls=0 main_calls=0 recent errors main=Ready"));
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.local_pid(), 1);
        // A private PID-namespace init is never the primary application.
        assert_eq!(m.resume_failure(true), m.tail.failure());
        assert_eq!(m.task_activity(), Some(before));
        m.record_call(u64::MAX, Some(i32::MAX));
        let after = m.task_activity().unwrap();
        assert!(after.contains(" group=PrivateInit calls=1 main_calls=1 recent C?/? errors C?/? main=Ready"));
        assert!(!after.contains("2147483647"));
    }

    #[cfg(all(feature = "source-key-proof", feature = "source-origin"))]
    #[test]
    fn startup_uses_parked_primary_not_a_local_init_and_omits_contents() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let mut r = Registers::default();
        let page = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(page, b"/home/private-name\0").unwrap();
        assert_eq!(m.files(21, [page, 0, 0, 0, 0, 0]), Err(2));
        m.record_call(21, Some(2));
        m.fork_process(&r, [NEWUSER | NEWPID | SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
        let before = m.startup_activity_at(m.start).to_string();
        assert!(before.starts_with(concat!(
            " origin=2/1/1 waits=0/0/1/0/0/0/0/0/0/0/0/0/0",
            " seen=1 leader=1 recent=1/21/2/1 errors=1/21/2/1 files="
        )));
        assert!(!before.contains("private-name"));
        m.rotate(&mut r, false).unwrap();
        assert_eq!(m.family.local_pid(), 1);
        m.record_call(59, Some(13));
        assert_eq!(m.startup_activity_at(m.start).to_string(), before);
    }

    #[test]
    fn stop_at_the_sample_limit_but_preserve_real_population() {
        let mut store = Store::new();
        let mut m = Machine::new(&mut store, false);
        let r = Registers::default();
        for _ in 0..SAMPLES {
            m.fork_process(&r, [SIGCHLD, 0, 0, 0, 0, 0]).unwrap();
        }
        let sample = m.task_activity().unwrap();
        assert!(sample.starts_with("groups=25 limit=24 group=Primary "));
        assert_eq!(sample.matches(" group=").count(), SAMPLES);
        assert_eq!(sample.matches(" group=Outer ").count(), SAMPLES - 1);
    }
}
