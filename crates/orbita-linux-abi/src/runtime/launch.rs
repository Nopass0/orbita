//! Test-kit only. Time disjoint operations while the desktop owns this
//! process. The timer already provides the interrupted user PC. Classify
//! it immediately, retaining only counts in the report.
use super::{BTreeMap, Descriptor, metrics::Counters};
use crate::memory::up;
use alloc::{boxed::Box, vec::Vec};
use core::ops::Range;

mod entry;
#[cfg(all(feature = "launch-groups", not(target_os = "orbita")))]
pub(super) mod groups;
#[cfg(all(feature = "launch-touch", not(target_os = "orbita")))]
pub(super) mod touch;
mod leader;
mod wayland;
pub use entry::EntryStats;
pub use leader::LeaderTimers;
pub use wayland::WaylandStats;

/// Elapsed microseconds and timer sample counts from mapping to the first
/// accepted window. The desktop's own work between turns is excluded.
#[derive(Default)]
pub struct LaunchProfile {
    #[cfg(all(feature = "launch-groups", not(target_os = "orbita")))]
    /// Successful primary reads, grouped by rights in the original file.
    pub groups: Option<groups::GroupReport>,
    #[cfg(all(feature = "launch-touch", not(target_os = "orbita")))]
    /// Final hardware primary use for this activation, when observed by the stopped owner.
    pub touch: Option<touch::Touch>,
    /// Calls to Memory::fork, including failures before publication.
    #[cfg(feature = "fork-profile")]
    pub fork_attempts: u64,
    /// Total microseconds inside Memory::fork, already included in dispatch.
    #[cfg(feature = "fork-profile")]
    pub fork_us: u64,
    /// Charged CPU intervals for the primary leader, workers and descendants.
    /// Hardware-entry times exclude page resolution and normal dispatch.
    #[cfg(feature = "fork-profile")]
    pub charged: [crate::kernel::CpuTime; 3],
    #[cfg(feature = "fork-profile")]
    fork_layout: crate::memory::fork_profile::Layout,
    /// Successful private address-space forks before the first frame.
    pub forks: u64,
    /// Private copied anonymous extents by size, in (count, bytes) pairs.
    /// Lower bounds in KiB are 0, 64, 256, 1024, 2048, 4096, 8192,
    /// 16384, 32768 and 65536. No addresses or data enter the report.
    pub anonymous_copies: [(u64, u64); 10],
    /// Largest copied private anonymous extent in bytes.
    pub max_anonymous_copy: u64,
    /// Full entry service, including register checks, traps and local replies.
    pub enter: u64,
    /// Breakdown of `enter` by stop (timer, syscall), then by thread
    /// (primary leader, primary worker, any descendant). No IDs are retained.
    /// In a paired turn both stops count. Wall time is charged once to
    /// the BSP worker, including any time waiting for the leader.
    pub entries: [[EntryStats; 3]; 2],
    /// Entry costs up to the first accepted connection, initial top-level
    /// configure, buffer snapshot and acceptance by the window owner.
    /// Each row excludes the preceding rows.
    pub by_wayland: [WaylandStats; 4],
    /// Eligible entries, short entries issued, matching successful stops,
    /// completed short FIFO transfers and those won by the primary leader.
    #[cfg(feature = "repeat-profile")]
    pub repeat: [u16; 5],
    /// Subset of successful matches from two identical adjacent pairs
    /// of distinct local call numbers. This does not extend the budget.
    #[cfg(feature = "repeat-profile")]
    pub repeat_pairs: u16,
    /// Exclusive reasons an issued short entry did not match. In order:
    /// timer, other stop, I/O retry, wrong owner or local count, error,
    /// blocked call, other nonlocal call, PID→TID, TID→PID, PID→time,
    /// time→PID, TID→time, time→TID, time→time, other local transition.
    #[cfg(feature = "repeat-profile")]
    pub repeat_misses: [u16; 15],
    /// Linux syscall handlers, including retries of deferred operations.
    pub dispatch: u64,
    /// Wayland service and the notification pump, outside syscall handlers.
    pub service: u64,
    /// Scheduler work following a timer stop, including wait scans.
    pub rotate_timer: u64,
    /// Scheduler work following a syscall or process exit, including wait scans.
    pub rotate_syscall: u64,
    /// Rechecking a parked queue at the start of a turn. Excludes idle time.
    pub parked: u64,
    /// Up to eight (syscall number, summed dispatch microseconds) pairs.
    /// Numbers outside 0..=511 are excluded. Zero durations are unused slots.
    pub top: [(u16, u64); 8],
    /// Timer samples in the main program, including statically linked code.
    pub client: u64,
    /// Samples in the image interpreter.
    pub linker: u64,
    /// Samples in dynamically mapped libc.
    pub libc: u64,
    /// Samples in dynamically mapped Qt libraries.
    pub qt: u64,
    /// Samples in dynamically mapped font and text layout libraries.
    pub text: u64,
    /// Samples in dynamically mapped Wayland and keyboard libraries.
    pub wayland: u64,
    /// Remaining samples, including child processes and unclassified code.
    pub other: u64,
}

#[cfg(feature = "fork-profile")]
impl LaunchProfile {
    /// Page counts from the child mappings of completed memory forks.
    pub fn fork_pages(&self) -> impl core::fmt::Display {
        self.fork_layout
    }
}

pub(super) enum Part {
    #[cfg(feature = "fork-profile")]
    Fork,
    Enter,
    Dispatch(u64),
    Service,
    RotateTimer,
    RotateSyscall,
    Parked,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Client,
    Linker,
    Libc,
    Qt,
    Text,
    Wayland,
    Other,
}

impl Kind {
    // A diagnostic hint only. Never use a basename to grant access, check
    // identity or execute code. Do not copy the path into the profile.
    fn library(path: &str) -> Self {
        let name = path.rsplit('/').next().unwrap_or_default();
        if name.starts_with("libc.so.") {
            Self::Libc
        } else if name.starts_with("libQt") {
            Self::Qt
        } else if [
            "libfontconfig",
            "libfreetype",
            "libharfbuzz",
            "libpango",
            "libfribidi",
        ]
        .iter()
        .any(|&prefix| name.starts_with(prefix))
        {
            Self::Text
        } else if name.starts_with("libwayland-") || name.starts_with("libxkbcommon") {
            Self::Wayland
        } else {
            Self::Other
        }
    }
}

// Sorted, disjoint ranges for the original process only. The loader and
// program are known before profiling starts. Changes to a mapping can
// invalidate a hint but never affect the process's actual memory metadata.
const MAX_SPANS: usize = 512;

struct Code {
    spans: Vec<(Range<u64>, Kind)>,
    recent: usize,
}

#[cfg(test)]
mod tests;

impl Code {
    fn sample(&mut self, pc: u64) -> Kind {
        if let Some((span, kind)) = self.spans.get(self.recent)
            && span.contains(&pc)
        {
            return *kind;
        }
        self.recent = self.spans.partition_point(|(span, _)| span.end <= pc);
        self.spans
            .get(self.recent)
            .filter(|(span, _)| span.start <= pc)
            .map_or(Kind::Other, |(_, kind)| *kind)
    }

    fn insert(&mut self, span: Range<u64>, kind: Kind) {
        if !span.is_empty() && kind != Kind::Other && self.spans.len() < MAX_SPANS {
            let i = self
                .spans
                .partition_point(|(old, _)| old.start < span.start);
            self.spans.insert(i, (span, kind));
        }
    }

    fn replace(&mut self, at: u64, len: u64, kind: Kind) {
        let Some(end) = up(len).and_then(|n| at.checked_add(n)) else {
            return;
        };
        if at >= end {
            return;
        }
        let first = self.spans.partition_point(|(s, _)| s.end <= at);
        let last = self.spans.partition_point(|(s, _)| s.start < end);
        if first < last {
            let (left, a) = self.spans[first].clone();
            let (right, b) = self.spans[last - 1].clone();
            self.spans.drain(first..last);
            self.insert(left.start..at, a);
            self.insert(end..right.end, b);
        }
        // Overflow drops a hint. Future samples there count as "other".
        self.insert(at..end, kind);
    }
}

struct Active {
    #[cfg(all(feature = "launch-touch", not(target_os = "orbita")))]
    touch: Option<touch::Trace>,
    now: fn() -> u64,
    totals: Box<[u64; 512]>,
    entries: entry::Tracker,
    closed_phases: usize,
    code: Code,
    report: LaunchProfile,
}

#[derive(Default)]
pub(super) struct Monitor {
    primary: Range<u64>,
    interpreter: Range<u64>,
    active: Option<Box<Active>>,
}

#[cfg(feature = "repeat-profile")]
pub(super) enum Repeat {
    Eligible,
    Issued,
    Matched,
    Handoff,
    Leader,
}

#[cfg(feature = "repeat-profile")]
pub(super) enum Miss {
    Timer,
    Stopped,
    Deferred,
    Invalid,
    Failed,
    Blocked,
    Other,
    PidTid,
    TidPid,
    PidTime,
    TimePid,
    TidTime,
    TimeTid,
    TimeTime,
    OtherLocal,
}

#[cfg(feature = "repeat-profile")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Offer {
    pub worker: u64,
    pub number: u64,
    pub tail: [u8; 2],
}

#[cfg(feature = "repeat-profile")]
impl Offer {
    // Entries 63 and 64 were answered locally. Only use this evidence
    // after entries 65 and 66 were each dispatched in full for this TID.
    pub(super) fn alternating(self, number: u64) -> bool {
        self.number != number && self.tail.map(u64::from) == [self.number, number]
    }
}

impl Monitor {
    #[cfg(feature = "repeat-profile")]
    pub(super) fn paired_match(&mut self) {
        if let Some(active) = &mut self.active {
            let count = &mut active.report.repeat_pairs;
            *count = count.saturating_add(1);
        }
    }

    #[cfg(feature = "repeat-profile")]
    pub(super) fn missed(&mut self, event: Miss) {
        if let Some(active) = &mut self.active {
            let count = &mut active.report.repeat_misses[event as usize];
            *count = count.saturating_add(1);
        }
    }

    #[cfg(feature = "repeat-profile")]
    pub(super) fn repeat_stop(&mut self, stop: Option<crate::kernel::Stop>) {
        use crate::kernel::Stop;
        match stop {
            Some(Stop::Syscall) => {}
            Some(Stop::Timer) => self.missed(Miss::Timer),
            _ => self.missed(Miss::Stopped),
        }
    }

    #[cfg(feature = "repeat-profile")]
    pub(super) fn other_local(&mut self, offer: Offer, number: u64) {
        let transition = match (offer.number, number) {
            (39, 186) => Miss::PidTid,
            (186, 39) => Miss::TidPid,
            (39, 96 | 201 | 228 | 229) => Miss::PidTime,
            (96 | 201 | 228 | 229, 39) => Miss::TimePid,
            (186, 96 | 201 | 228 | 229) => Miss::TidTime,
            (96 | 201 | 228 | 229, 186) => Miss::TimeTid,
            (96 | 201 | 228 | 229, 96 | 201 | 228 | 229) => Miss::TimeTime,
            _ => Miss::OtherLocal,
        };
        self.missed(transition);
    }

    #[cfg(feature = "repeat-profile")]
    pub(super) fn repeat(&mut self, event: Repeat) {
        if let Some(active) = &mut self.active {
            let count = &mut active.report.repeat[event as usize];
            *count = count.saturating_add(1);
        }
    }

    pub(super) fn loaded(&mut self, primary: Range<u64>, interpreter: Range<u64>) {
        self.primary = primary;
        self.interpreter = interpreter;
        if let Some(p) = &mut self.active {
            // Successful exec replaces the whole active address space.
            p.entries.clear_samples();
            p.code.spans.clear();
            #[cfg(all(feature = "launch-touch", not(target_os = "orbita")))]
            if let Some(t) = &mut p.touch { t.clear(); }
            p.code.insert(self.primary.clone(), Kind::Client);
            p.code.insert(self.interpreter.clone(), Kind::Linker);
        }
    }

    pub(super) fn begin(&mut self, now: fn() -> u64) {
        if self.active.is_some() {
            return;
        }
        let mut code = Code {
            spans: Vec::with_capacity(MAX_SPANS),
            recent: 0,
        };
        code.insert(self.primary.clone(), Kind::Client);
        code.insert(self.interpreter.clone(), Kind::Linker);
        self.active = Some(Box::new(Active {
            #[cfg(all(feature = "launch-touch", not(target_os = "orbita")))]
            touch: Some(touch::Trace::default()),
            now,
            totals: Box::new([0; 512]),
            entries: entry::Tracker::default(),
            closed_phases: 0,
            code,
            report: LaunchProfile::default(),
        }));
    }

    #[cfg(all(feature = "launch-touch", not(target_os = "orbita")))]
    pub(super) fn touch_fault(&mut self, p: touch::Publication, fetch: bool) {
        if let Some(t) = self.active.as_mut().and_then(|a| a.touch.as_mut()) {
            t.fault(p, fetch);
        }
    }

    #[cfg(all(feature = "launch-touch", not(target_os = "orbita")))]
    pub(super) fn inspect_primary(&mut self, vm: &crate::memory::Memory, leader: bool,
        mut read: impl FnMut(u64, u8, u32) -> Option<u16>,
    ) {
        let Some(active) = self.active.as_mut() else { return };
        let Some(t) = active.touch.take() else { return };
        active.report.touch = Some(t.finish(|first, count, rights| {
            if !leader { return None; }
            let (at, width) = vm.observed_span(self.primary.start, first, count, rights)?;
            Some((read(at, count, rights)?, width))
        }));
    }

    pub(super) fn finish(&mut self) -> Option<LaunchProfile> {
        let mut p = self.active.take()?;
        p.finish_phases();
        p.report.top = Counters::ranking(&p.totals);
        Some(p.report)
    }

    #[inline]
    pub(super) fn start(&self) -> Option<u64> {
        self.active.as_ref().map(|p| (p.now)())
    }

    #[inline]
    pub(super) fn record(&mut self, started: u64, part: Part) {
        let Some(p) = &mut self.active else { return };
        let elapsed = (p.now)().saturating_sub(started);
        let total = match part {
            #[cfg(feature = "fork-profile")]
            Part::Fork => {
                p.report.fork_attempts = p.report.fork_attempts.saturating_add(1);
                &mut p.report.fork_us
            }
            Part::Enter => {
                p.entries.elapsed = Some(elapsed);
                &mut p.report.enter
            }
            Part::Dispatch(n) => {
                // This covers exec in descendants as well. A failed
                // attempt may drop comparisons but cannot add stale ones.
                if matches!(n, 59 | 322) {
                    p.entries.clear_samples();
                }
                if n <= 511 {
                    let slot = &mut p.totals[n as usize];
                    *slot = slot.saturating_add(elapsed);
                }
                &mut p.report.dispatch
            }
            Part::Service => &mut p.report.service,
            Part::RotateTimer => &mut p.report.rotate_timer,
            Part::RotateSyscall => &mut p.report.rotate_syscall,
            Part::Parked => &mut p.report.parked,
        };
        *total = total.saturating_add(elapsed);
    }

    #[cfg(feature = "fork-profile")]
    pub(super) fn charge(&mut self, pid: u64, tid: u64, cpu: crate::kernel::CpuTime) {
        let Some(p) = &mut self.active else { return };
        let index = if pid != 1 { 2 } else { usize::from(tid != 1) };
        p.report.charged[index].add(cpu);
    }

    pub(super) fn forked(&mut self, vm: &crate::memory::Memory) {
        let Some(p) = &mut self.active else { return };
        let report = &mut p.report;
        report.forks = report.forks.saturating_add(1);
        const LOWER_KIB: [u64; 9] = [64, 256, 1024, 2048, 4096, 8192, 16384, 32768, 65536];
        vm.private_fork_sizes(
            |bytes| {
                let i = LOWER_KIB.partition_point(|&kib| kib * 1024 <= bytes);
                let (count, total) = &mut report.anonymous_copies[i];
                *count = count.saturating_add(1);
                *total = total.saturating_add(bytes);
                report.max_anonymous_copy = report.max_anonymous_copy.max(bytes);
            },
            #[cfg(feature = "fork-profile")]
            &mut report.fork_layout,
        );
    }

    pub(super) fn timer(&mut self, pid: u64, pc: u64) {
        let Some(p) = &mut self.active else { return };
        let kind = if pid == 1 {
            p.code.sample(pc)
        } else {
            Kind::Other
        };
        let total = match kind {
            Kind::Client => &mut p.report.client,
            Kind::Linker => &mut p.report.linker,
            Kind::Libc => &mut p.report.libc,
            Kind::Qt => &mut p.report.qt,
            Kind::Text => &mut p.report.text,
            Kind::Wayland => &mut p.report.wayland,
            Kind::Other => &mut p.report.other,
        };
        *total += 1;
    }

    pub(super) fn mapping(
        &mut self,
        pid: u64,
        n: u64,
        [at, len, prot, flags, fd, _]: [u64; 6],
        value: u64,
        fds: &BTreeMap<i32, Descriptor>,
    ) {
        let Some(p) = &mut self.active else { return };
        p.entries.mapping(pid, n, at, len, prot, value);
        if pid != 1 {
            return;
        }
        #[cfg(all(feature = "launch-touch", not(target_os = "orbita")))]
        if let Some(t) = &mut p.touch {
            // Never inspect a stale VMA after a successful replacement.
            // Keep this out of the common unrelated anonymous mmap path.
            let primary = self.primary.clone();
            let mut retire = |start: u64, length: u64| {
                if start < primary.end && start.saturating_add(length) > primary.start {
                    t.invalidate(primary.start, start, length);
                }
            };
            match n {
                9 => retire(value, len),
                10 | 11 => retire(at, len),
                25 => { retire(at, len); retire(value, prot); }
                _ => {}
            }
        }
        match n {
            9 => {
                let kind = if flags & 32 == 0 && prot & 2 == 0 {
                    fds.get(&(fd as i32))
                        .map_or(Kind::Other, |d| Kind::library(&d.path))
                } else {
                    Kind::Other
                };
                p.code.replace(value, len, kind);
            }
            // A write grant invalidates provenance even if RX is restored.
            10 if prot & 2 != 0 => p.code.replace(at, len, Kind::Other),
            11 => p.code.replace(at, len, Kind::Other),
            25 => {
                p.code.replace(at, len, Kind::Other);
                p.code.replace(value, prot, Kind::Other); // mremap's new size
            }
            _ => {}
        }
    }
}
