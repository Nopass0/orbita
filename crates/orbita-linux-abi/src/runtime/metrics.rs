//! Aggregate counters for --stats. No arguments, paths, titles, text or
//! input coordinates are captured. Context returns include only real CPU
//! transitions; a restarted, previously deferred operation is not a new trap.
#[derive(Default)]
pub(super) struct Counters {
    #[cfg(not(feature = "tools"))]
    pub(super) ip: crate::kernel::tcp::Calls,
    pub(super) calls: u64,
    #[cfg(not(feature = "tools"))]
    pub(super) local: u64,
    #[cfg(not(feature = "tools"))]
    pub(super) child_faults: u64,
    #[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
    pub(super) breakpoints: Breakpoints,
    // Created only when explicitly requested by a test-kit window.
    #[cfg(not(feature = "tools"))]
    scheduled: Option<alloc::boxed::Box<[u64; 512]>>,
    pub(super) timers: u64,
    pub(super) deferred: u64,
    pub(super) unsupported: u64,
    pub(super) missing: [(u16, u64); 16],
    io: u64,
    mapping: u64,
    sockets: u64,
    tasks: u64,
    clock: u64,
    other: u64,
    #[cfg(feature = "tools")]
    pub(super) presented: u64,
    #[cfg(feature = "tools")]
    pub(super) rgb: u64,
}

/// Family totals, without registers, thread identities or user bytes.
#[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
#[derive(Default)]
pub(super) struct Breakpoints {
    pub(super) frames: u64,
    pub(super) restored: u64,
    pub(super) terminated: u64,
    pub(super) invalid: u64,
    pub(super) origin: alloc::string::String,
    pub(super) queued_self: u64,
}

#[cfg(all(feature = "syscall-tail", not(feature = "tools")))]
impl core::fmt::Display for Breakpoints {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "frames={} restored={} terminated={} invalid={}",
               self.frames, self.restored, self.terminated, self.invalid)
    }
}

impl Counters {
    pub(super) fn unimplemented(&mut self, n: u64) {
        self.unsupported += 1;
        // Only standard syscall numbers go into the histogram. Unknown
        // or out-of-range values count towards the total without storing
        // arbitrary guest register contents. A full table never grows.
        if n <= 511
            && let Some(entry) = self
                .missing
                .iter_mut()
                .find(|(nr, count)| *count == 0 || u64::from(*nr) == n)
        {
            *entry = (n as u16, entry.1 + 1);
        }
    }

    #[cfg(not(feature = "tools"))]
    pub(super) fn count_scheduled(&mut self) {
        self.scheduled
            .get_or_insert_with(|| alloc::boxed::Box::new([0; 512]));
    }

    #[cfg(not(feature = "tools"))]
    pub(super) fn busiest(&self) -> [(u16, u64); 8] {
        self.scheduled.as_deref().map_or([(0, 0); 8], Self::ranking)
    }

    #[cfg(not(feature = "tools"))]
    pub(super) fn ranking(totals: &[u64; 512]) -> [(u16, u64); 8] {
        let mut top = [(0, 0); 8];
        for (nr, &count) in totals.iter().enumerate() {
            if count <= top[7].1 {
                continue;
            }
            let index = top.partition_point(|entry| entry.1 >= count);
            top.copy_within(index..7, index + 1);
            top[index] = (nr as u16, count);
        }
        top
    }

    pub(super) fn trap(&mut self, n: u64) {
        self.calls += 1;
        #[cfg(not(feature = "tools"))]
        if n <= 511
            && let Some(totals) = &mut self.scheduled
        {
            totals[n as usize] += 1;
        }
        let category = match n {
            0..=8
            | 16..=23
            | 32
            | 33
            | 72..=95
            | 137
            | 138
            | 217
            | 221
            | 257..=269
            | 292
            | 295
            | 296
            | 332 => &mut self.io,
            9..=12 | 25..=28 | 149..=152 | 319 | 330 => &mut self.mapping,
            41..=55 | 288 | 299 | 307 => &mut self.sockets,
            13..=15
            | 24
            | 34
            | 39
            | 56..=62
            | 186
            | 200
            | 202
            | 218
            | 231
            | 234
            | 247
            | 273
            | 274
            | 297
            | 334
            | 435 => &mut self.tasks,
            35 | 96 | 98 | 201 | 228..=230 | 283 | 286 | 287 => &mut self.clock,
            _ => &mut self.other,
        };
        *category += 1;
    }

    #[cfg(feature = "tools")]
    pub(super) fn report(
        &self,
        phase: &str,
        output: &Frames,
        notifications: u32,
        elapsed_ms: u128,
    ) {
        println!(
            "elf: stats phase={phase} elapsed_ms={elapsed_ms} sdk_context={} timers={} linux_calls={} io={} memory={} sockets={} tasks={} time={} other={} deferred={} enosys={}",
            self.calls + self.timers,
            self.timers,
            self.calls,
            self.io,
            self.mapping,
            self.sockets,
            self.tasks,
            self.clock,
            self.other,
            self.deferred,
            self.unsupported
        );
        println!(
            "elf: window phase={phase} connections={} requests={} protocol_errors={} last_error={}",
            output.connected,
            output.requests,
            output.errors,
            output.last.unwrap_or("none")
        );
        println!(
            "elf: pointer phase={phase} motion={} presses={} releases={} delivered={} minimized={} maximized={} restored={} unmapped={}",
            output.motion,
            output.presses,
            output.releases,
            output.delivered,
            output.minimized,
            output.maximized,
            output.restored,
            output.unmapped
        );
        println!(
            "elf: output phase={phase} shm_commits={} shm_bytes={} reused={} replaced={} sdk_frames={} rgb_bytes={} sdk_notifications={notifications}",
            output.commits, output.bytes, output.reused, output.replaced, self.presented, self.rgb
        );
    }
}

#[derive(Default)]
pub(super) struct Frames {
    #[cfg(feature = "tools")]
    pub(super) motion: u64,
    #[cfg(feature = "tools")]
    pub(super) presses: u64,
    #[cfg(feature = "tools")]
    pub(super) releases: u64,
    #[cfg(feature = "tools")]
    pub(super) delivered: u64,
    #[cfg(feature = "tools")]
    pub(super) minimized: u64,
    #[cfg(feature = "tools")]
    pub(super) maximized: u64,
    #[cfg(feature = "tools")]
    pub(super) restored: u64,
    #[cfg(feature = "tools")]
    pub(super) unmapped: u64,
    pub(super) connected: u64,
    // At least one initial xdg_surface.configure was queued for a top-level.
    pub(super) initial_configure: bool,
    // At most one extra timer turn per regular leader turn during startup.
    pub(super) leader_turns: u16,
    #[cfg(not(feature = "tools"))]
    pub(super) batch_handoffs: u16,
    #[cfg(all(feature = "worker-budget", not(feature = "tools")))]
    pub(super) short_handoffs: u16,
    #[cfg(all(feature = "batch-turn", not(feature = "tools")))]
    pub(super) batch_turns: u16,
    pub(super) requests: u64,
    #[cfg(feature = "source-child-proof")]
    pub(super) rejection: Option<[u8; 3]>,
    pub(super) errors: u64,
    pub(super) last: Option<&'static str>,
    pub(super) commits: u64,
    pub(super) peer_commits: u64,
    pub(super) bytes: u64,
    pub(super) replaced: u64,
    pub(super) reused: u64,
}

#[test]
fn all_traps_have_exactly_one_group_and_retries_do_not_increment_the_trap_total() {
    let mut s = Counters::default();
    for n in [0, 9, 42, 56, 228, 999] {
        s.trap(n);
    }
    s.deferred += 1;
    assert_eq!(s.calls, 6);
    assert_eq!(
        [s.io, s.mapping, s.sockets, s.tasks, s.clock, s.other],
        [1; 6]
    );
    assert_eq!(s.deferred, 1);
}

#[test]
fn aggregate_missing_calls_without_leaking_arguments_or_growing_the_table() {
    let mut metrics = Counters::default();
    metrics.unimplemented(u64::MAX);
    for nr in 0..32 {
        metrics.unimplemented(nr);
    }
    metrics.unimplemented(0);
    metrics.unimplemented(15);
    assert_eq!(metrics.unsupported, 35);
    assert_eq!(metrics.missing[0], (0, 2));
    assert_eq!(metrics.missing[15], (15, 2));
    assert_eq!(metrics.missing.iter().map(|p| p.1).sum::<u64>(), 18);
}

#[cfg(all(test, not(feature = "tools")))]
mod scheduled_tests {
    use super::Counters;

    #[test]
    fn only_enabled_numbered_stops_enter_the_bounded_ranking() {
        let mut c = Counters::default();
        c.trap(0);
        assert!(c.scheduled.is_none());
        assert_eq!(c.busiest(), [(0, 0); 8]);
        c.count_scheduled();
        for n in (0..10).rev() {
            c.trap(n);
        }
        assert_eq!(c.busiest(), core::array::from_fn(|i| (i as u16, 1)));
        c.count_scheduled();
        for n in [511, 0, 511, 9, 511, 512, u64::MAX] {
            c.trap(n);
        }
        assert_eq!(
            c.busiest(),
            [
                (511, 3),
                (0, 2),
                (9, 2),
                (1, 1),
                (2, 1),
                (3, 1),
                (4, 1),
                (5, 1)
            ]
        );
        assert_eq!(c.calls, 18);
    }
}
