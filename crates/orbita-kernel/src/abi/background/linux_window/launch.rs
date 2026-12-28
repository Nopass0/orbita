//! Test-kit accounting up to the first real surface. Intervals use the
//! same calibrated clock, and each boundary ends one interval and starts
//! the next. No user addresses, frame bytes or client strings are logged.
use orbita_platform::{log_line, log_line_fmt};
use crate::gui::{between, telegram_log::LaunchIntervals};
use super::desktop::{measure_replies, now_us as now};

#[derive(Default)]
pub(in crate::abi::background) struct Launch {
    started: u64,
    last: u64,
    max_gap: u64,
    turns: u64,
    outside: u64,
    enter: u64,
    inside: u64,
    leave: u64,
    local_reply: u64,
    pub(super) intervals: Option<LaunchIntervals>,
    pub(super) first_report: crate::gui::telegram_log::FirstReport,
}

impl Launch {
    // At the end of the registration turn, before returning to the desktop.
    pub(in crate::abi::background) fn begin(&mut self) {
        self.started = now();
        self.last = self.started;
        between::begin(self.last);
    }

    // These phases never overlap. The first command is already complete
    // when we adopt its timestamp. Start charging desktop work only after
    // this turn exits, excluding the header and the first window transition.
    pub(super) fn begin_reading(&mut self, first: u64) {
        if self.started == 0 {
            self.started = first;
            self.last = first;
            between::begin(0);
        }
    }

    pub(super) fn finish_reading(&mut self, last: u64) {
        self.inside += last.saturating_sub(self.last);
        self.last = last;
        self.finish().emit("reading ", log_line_fmt);
        // First-frame profiling starts later, after mapping. Neither the
        // final checks nor subsequent turns inherit the reading counters.
        *self = Self::default();
    }

    fn interval(&mut self) -> u64 {
        let next = now();
        let delta = next.saturating_sub(self.last);
        self.last = next;
        delta
    }

    pub(in crate::abi::background) fn admitted(&mut self) {
        // Drain on the BSP before switching roots, outside the measured
        // interval. An AP may have completed a previous recording instead.
        if self.first_report.pending() {
            if let Some(sample) = between::SUBMISSION.take() {
                self.first_report.line(format_args!("{sample}"));
            }
            self.first_report.presented(between::displayed_start(), log_line);
        }
        if self.started == 0 { return; }
        let gap = self.interval();
        between::pause(self.last);
        self.outside += gap;
        self.max_gap = self.max_gap.max(gap);
        self.turns += 1;
    }

    pub(in crate::abi::background) fn entered(&mut self) {
        if self.started != 0 { self.enter += self.interval(); }
    }

    pub(super) fn run<T>(&mut self, step: impl FnOnce() -> T) -> T {
        if self.started == 0 { return step(); }
        let (value, local) = measure_replies(step);
        self.local_reply = self.local_reply.saturating_add(local);
        value
    }

    pub(super) fn report(&self, p: orbita_linux_abi::runtime::LaunchProfile, report: &mut super::Report) {
        // local_reply is a subset of enter. Common trap assembly and
        // same-root register restoration remain in the inclusive total.
        report.line(format_args!(
            "linux: Telegram runtime us first enter={} dispatch={} service={} rotate_timer={} rotate_syscall={} parked={} local_reply={}",
            p.enter, p.dispatch, p.service, p.rotate_timer, p.rotate_syscall, p.parked, self.local_reply
        ));
        report.line(format_args!(
            "linux: Telegram fork first count={} max_anon_bytes={} anon_histogram={:?}",
            p.forks, p.max_anonymous_copy, p.anonymous_copies
        ));
        report.line(format_args!("linux: Telegram dispatch us first top={:?}", p.top));
        report.line(format_args!(
            "linux: Telegram timer samples first client={} linker={} libc={} qt={} text={} wayland={} other={}",
            p.client, p.linker, p.libc, p.qt, p.text, p.wayland, p.other
        ));
        for (cause, group) in ["timer", "syscall"].into_iter().zip(&p.entries) {
            for (role, row) in ["main", "worker", "child"].into_iter().zip(group) {
                report.line(format_args!(
                    "linux: Telegram enter first {cause} {role} zero={} zero_us={} partial={} partial_us={} full={} full_us={} local={} compared={} same={}",
                    row.zero, row.zero_us, row.partial, row.partial_us, row.full, row.full_us,
                    row.local, row.compared, row.same
                ));
            }
        }
        let phases = ["connect", "configure", "snapshot", "accept"];
        for (phase, row) in phases.into_iter().zip(&p.by_wayland) {
            let [main, worker, child] = row.role_us;
            report.line(format_args!(
                "linux: Telegram Wayland phase first {phase} main_us={main} worker_us={worker} child_us={child} timers={} syscalls={} local={} client={}",
                row.timers, row.syscalls, row.local, row.client
            ));
            // These counters partition existing worker time. No user
            // addresses, thread names, descriptors or extra clock reads.
            let [queued, futex, poll, io, sleep, other, missing] = row.worker_wait_us;
            report.line(format_args!(
                "linux: Telegram peer first {phase} queued={queued} futex={futex} poll={poll} io={io} sleep={sleep} other={other} missing={missing} queued_full={} main_ready={}",
                row.queued_full_us, row.main_with_ready_peer_us
            ));
            let timers = &row.leader_timers;
            let [exact, block, page, cross] = &timers.groups;
            report.line(format_args!(
                "linux: Telegram burst first {phase} paired={} runs={} redirected={} longest_us={} block_us={} exact={exact:?} block={block:?} page={page:?} cross={cross:?}",
                timers.paired, timers.runs, timers.redirected, timers.longest_us, timers.block_us
            ));
        }
    }

    pub(in crate::abi::background) fn yielded(&mut self) {
        if self.started != 0 { self.inside += self.interval(); }
    }

    pub(in crate::abi::background) fn returned(&mut self) {
        if self.started != 0 {
            self.leave += self.interval();
            between::resume(self.last);
        }
    }

    pub(in crate::abi::background) fn first(&mut self) {
        if self.started == 0 { return; }
        self.yielded();
        self.intervals = Some(self.finish());
    }

    fn finish(&mut self) -> LaunchIntervals {
        let elapsed = self.last.saturating_sub(self.started);
        self.started = 0;
        between::finish([
            elapsed, self.turns, self.outside, self.enter, self.inside, self.leave, self.max_gap,
        ])
    }
}

impl Drop for Launch {
    fn drop(&mut self) {
        // A forced cancellation can bypass the ordinary stop report.
        self.first_report.flush(log_line);
        if self.started != 0 {
            between::pause(self.last);
        }
    }
}
