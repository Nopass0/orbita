use super::*;
use crate::context::Stop;
use crate::memory::PAGE;
use crate::runtime::tasks::Tasks;

#[test]
fn fork_summary_ignores_absent_pages_and_excludes_inheritance_exceptions() {
    use crate::memory::Memory;

    let mut vm = Memory::default();
    for (size, rights) in [(PAGE, 3), (65536, 1), (262144, 3), (2 << 20, 3)] {
        let at = vm.allocate(size, PAGE, rights).unwrap();
        vm.anonymous(at, size).unwrap();
        // Split otherwise adjacent anonymous extents without affecting the count.
        vm.allocate(PAGE, PAGE, 0).unwrap();
    }
    let p = vm.allocate(2 * PAGE, PAGE, 3).unwrap();
    vm.anonymous(p, 2 * PAGE).unwrap();
    vm.advise(p, PAGE, 10).unwrap();
    vm.advise(p + PAGE, PAGE, 18).unwrap();
    vm.allocate(PAGE, PAGE, 3).unwrap();
    let child = vm.fork(1).unwrap();
    let mut m = Monitor::default();
    m.forked(&child);
    m.begin(|| 0);
    m.forked(&child);
    let p = m.finish().unwrap();
    assert_eq!((p.forks, p.max_anonymous_copy), (1, 2 << 20));
    assert_eq!(p.anonymous_copies.iter().map(|a| a.0).sum::<u64>(), 4);
    for (i, bytes) in [(0, PAGE), (1, 65536), (2, 262144), (4, 2 << 20)] {
        assert_eq!(p.anonymous_copies[i], (1, bytes));
    }
}

#[test]
fn disjoint_elapsed_times_stop_at_finish_and_rank_by_cost() {
    let mut m = Monitor::default();
    assert!(m.start().is_none());
    m.begin(|| 100);
    m.record(90, Part::Enter);
    m.record(105, Part::Enter);
    m.record(95, Part::Service);
    m.record(96, Part::RotateTimer);
    m.record(97, Part::RotateSyscall);
    m.record(98, Part::Parked);
    m.begin(|| panic!("already profiling"));
    for (number, cost) in [
        (202, 7),
        (9, 20),
        (202, 13),
        (0, 5),
        (511, 21),
        (512, 40),
        (u64::MAX, 1),
    ] {
        m.record(100 - cost, Part::Dispatch(number));
    }
    let p = m.finish().unwrap();
    assert_eq!(
        [
            p.enter,
            p.service,
            p.rotate_timer,
            p.rotate_syscall,
            p.parked
        ],
        [10, 5, 4, 3, 2]
    );
    assert_eq!(p.dispatch, 107);
    assert_eq!(
        p.top,
        [
            (511, 21),
            (9, 20),
            (202, 20),
            (0, 5),
            (0, 0),
            (0, 0),
            (0, 0),
            (0, 0)
        ]
    );
    assert!(m.start().is_none());
    assert!(m.finish().is_none());
    m.begin(|| u64::MAX);
    m.record(0, Part::Dispatch(42));
    m.record(0, Part::Dispatch(42));
    let p = m.finish().unwrap();
    assert_eq!(p.dispatch, u64::MAX);
    assert_eq!(p.top[0], (42, u64::MAX));
    assert_eq!(p.top[1], (0, 0));
}

#[test]
fn every_timer_gets_one_bucket_before_rotation_and_only_in_the_current_image() {
    let mut m = Monitor::default();
    m.loaded(5 * PAGE..8 * PAGE, PAGE..2 * PAGE);
    m.timer(1, PAGE); // profiling has not started yet
    m.begin(|| 0);
    let mut fds = BTreeMap::new();
    let libraries = [
        "/lib/libc.so.6",
        "/usr/lib/libQt6Core.so.6",
        "/usr/lib/libharfbuzz.so.0",
        "/usr/lib/libwayland-client.so.0",
        "/lib/libc.so.6/unclassified",
    ];
    for (i, path) in libraries.into_iter().enumerate() {
        let addr = (20 + 2 * i as u64) * PAGE;
        fds.insert(3, Descriptor::new(path.into(), 0, 0));
        m.mapping(1, 9, [0, PAGE - 1, 5, 2, 3, 0], addr, &fds);
        m.timer(1, addr + PAGE - 1);
    }
    m.timer(1, PAGE);
    m.timer(1, 2 * PAGE);
    m.timer(1, 5 * PAGE);
    m.timer(2, 5 * PAGE);
    m.mapping(2, 11, [5 * PAGE, PAGE, 0, 0, 0, 0], 0, &fds);
    m.timer(1, 5 * PAGE);
    m.mapping(1, 11, [6 * PAGE, 1, 0, 0, 0, 0], 0, &fds);
    for page in [5, 6, 7] {
        m.timer(1, page * PAGE);
    }
    m.mapping(1, 10, [5 * PAGE, PAGE, 3, 0, 0, 0], 0, &fds);
    m.mapping(1, 10, [5 * PAGE, PAGE, 5, 0, 0, 0], 0, &fds);
    m.timer(1, 5 * PAGE);
    m.loaded(12 * PAGE..14 * PAGE, 0..0);
    m.timer(1, PAGE);
    m.timer(1, 20 * PAGE);
    m.timer(1, 12 * PAGE);
    let p = m.finish().unwrap();
    let counts = [p.client, p.linker, p.libc, p.qt, p.text, p.wayland, p.other];
    assert_eq!(counts, [5, 1, 1, 1, 1, 1, 7]);
    assert_eq!(counts.iter().sum::<u64>(), 17);
}

#[test]
fn fixed_overlays_and_remapping_retire_hints_without_growing_storage() {
    let mut m = Monitor::default();
    m.begin(|| 0);
    let fds = BTreeMap::from([(4, Descriptor::new("/lib/libfreetype.so.6".into(), 0, 0))]);
    let initial = m.active.as_ref().unwrap().code.spans.as_ptr();
    for i in 1..=MAX_SPANS as u64 + 1 {
        m.mapping(1, 9, [0, PAGE, 5, 2, 4, 0], i * PAGE, &fds);
    }
    m.timer(1, MAX_SPANS as u64 * PAGE);
    m.timer(1, (MAX_SPANS as u64 + 1) * PAGE);
    m.mapping(1, 9, [PAGE, PAGE, 5, 0x32, 4, 0], PAGE, &fds);
    m.timer(1, PAGE);
    m.mapping(1, 25, [2 * PAGE, PAGE, PAGE, 0, 0, 0], 3 * PAGE, &fds);
    m.timer(1, 2 * PAGE);
    m.timer(1, 3 * PAGE);
    let code = &m.active.as_ref().unwrap().code;
    assert_eq!(code.spans.as_ptr(), initial);
    assert_eq!(code.spans.len(), MAX_SPANS - 3);
    let p = m.finish().unwrap();
    assert_eq!((p.text, p.other), (1, 4));
}

#[test]
fn all_six_entry_groups_partition_the_same_clock_intervals_and_replies() {
    let mut m = Monitor::default();
    m.begin(|| 1_000);
    for stop in [Stop::Timer, Stop::Syscall] {
        for (pid, tid) in [(1, 1), (1, 2), (3, 4)] {
            for (completed, us, pc) in [
                (0, 0, 1),
                (1, 7, PAGE - 1),
                (63, 5, PAGE),
                (64, 10, PAGE + 3),
            ] {
                m.record(1_000 - us, Part::Enter);
                m.entry(pid, tid, stop, completed, (pc, pc), &Tasks::default());
                if stop == Stop::Timer {
                    m.timer(pid, pc);
                }
            }
        }
    }
    let p = m.finish().unwrap();
    let syscall = EntryStats {
        zero: 1,
        zero_us: 0,
        partial: 2,
        partial_us: 12,
        full: 1,
        full_us: 10,
        local: 128,
        compared: 0,
        same: 0,
    };
    let timer = EntryStats {
        compared: 3,
        same: 2,
        ..syscall
    };
    assert_eq!(p.entries, [[timer; 3], [syscall; 3]]);
    let rows = p.entries.iter().flatten();
    assert_eq!(
        rows.clone()
            .map(|e| e.zero_us + e.partial_us + e.full_us)
            .sum::<u64>(),
        p.enter
    );
    assert_eq!(rows.clone().map(|e| e.local).sum::<u64>(), 6 * 128);
    assert_eq!(
        p.entries[0]
            .iter()
            .map(|e| e.zero + e.partial + e.full)
            .sum::<u64>(),
        p.other
    );
    assert!(rows.into_iter().all(|e| {
        (e.full * 64 + e.partial..=e.full * 64 + e.partial * 63).contains(&e.local)
            && e.same <= e.compared
    }));
}

#[test]
fn sampling_is_per_thread_and_collisions_only_drop_comparisons() {
    let mut m = Monitor::default();
    m.begin(|| 100);
    for (pid, tid, pc) in [
        (1, 1, PAGE),
        (1, 2, 2 * PAGE),
        (1, 1, PAGE + 5),
        (1, 66, 2 * PAGE),
        (1, 2, 2 * PAGE),
        (1, 2, 2 * PAGE + 6),
        (3, 2, 2 * PAGE),
        (3, 2, 3 * PAGE),
    ] {
        m.record(96, Part::Enter);
        m.entry(pid, tid, Stop::Timer, 0, (pc, pc), &Tasks::default());
    }
    let p = m.finish().unwrap();
    assert_eq!(
        p.entries[0].map(|r| (r.zero, r.compared, r.same)),
        [(2, 1, 1), (4, 1, 1), (2, 1, 0)]
    );
    assert_eq!(p.entries[1], [EntryStats::default(); 3]);
}

#[test]
fn replacing_or_removing_a_sampled_page_restarts_the_comparison() {
    let mut m = Monitor::default();
    let at = 16 * PAGE;
    let sample = |m: &mut Monitor| {
        m.record(99, Part::Enter);
        m.entry(1, 1, Stop::Timer, 0, (at + 42, at + 42), &Tasks::default());
    };
    m.begin(|| 100);
    sample(&mut m);
    for (pid, n, args, value) in [
        (2, 11, [at, PAGE, 0, 0, 0, 0], 0),        // another process
        (1, 10, [at - PAGE, PAGE, 1, 0, 0, 0], 0), // adjacent
        (1, 9, [0, 1, 5, 32, 0, 0], at),
        (1, 10, [at, PAGE, 3, 0, 0, 0], 0),
        (1, 11, [at, PAGE, 0, 0, 0, 0], 0),
        (1, 25, [at, PAGE, PAGE, 0, 0, 0], 42 * PAGE),
        (1, 25, [42 * PAGE, PAGE, PAGE + 1, 0, 0, 0], at - PAGE),
    ] {
        m.mapping(pid, n, args, value, &BTreeMap::new());
        sample(&mut m);
    }
    m.loaded(at..at + PAGE, 0..0);
    sample(&mut m);
    m.record(90, Part::Dispatch(59));
    sample(&mut m);
    let row = m.finish().unwrap().entries[0][0];
    assert_eq!((row.zero, row.compared, row.same), (10, 2, 2));
}

#[test]
fn classifying_a_stop_consumes_one_entry_without_additional_clock_reads() {
    use core::sync::atomic::{AtomicU64, Ordering};
    static READS: AtomicU64 = AtomicU64::new(0);
    let mut m = Monitor::default();
    m.begin(|| READS.fetch_add(1, Ordering::Relaxed) * 7);
    let start = m.start().unwrap();
    m.record(start, Part::Enter);
    m.entry(1, 1, Stop::Syscall, 64, (PAGE, PAGE), &Tasks::default());
    m.entry(1, 2, Stop::Timer, 5, (PAGE, PAGE), &Tasks::default());
    let p = m.finish().unwrap();
    m.entry(1, 1, Stop::Timer, 0, (PAGE, PAGE), &Tasks::default());
    assert_eq!(READS.load(Ordering::Relaxed), 2);
    assert_eq!((p.enter, p.entries[1][0].full_us), (7, 7));
    assert_eq!(p.entries[0], [EntryStats::default(); 3]);
    m.begin(|| 10);
    m.entry(1, 1, Stop::Timer, 0, (PAGE, PAGE), &Tasks::default());
    assert_eq!(m.finish().unwrap().entries, [[EntryStats::default(); 3]; 2]);
}

#[test]
fn leader_timer_endpoints_distinguish_reentry_and_partition_the_actual_entry_time() {
    let mut m = Monitor::default();
    m.begin(|| 100);
    let queued = Tasks::forked(Default::default(), Default::default(), 2, 0);
    let idle = Tasks::default();
    for (tid, start, stop, us, tasks) in [
        (1, 1, 1, 7, &idle),
        (2, 0, 0, 5, &idle), // interleaved worker does not break the run
        (1, 1, 63, 11, &queued),
        (1, 63, 64, 13, &idle),
        (1, 64, PAGE, 17, &idle),
        (1, PAGE + 42, PAGE + 42, 19, &idle), // same page, different resume PC
        (1, PAGE + 42, PAGE + 42, 0, &idle),
    ] {
        m.record(100 - us, Part::Enter);
        m.entry(1, tid, Stop::Timer, 0, (start, stop), tasks);
    }
    m.wayland(&crate::runtime::metrics::Frames {
        commits: 1,
        ..Default::default()
    });
    m.record(91, Part::Enter);
    m.entry(1, 1, Stop::Timer, 0, (PAGE + 42, PAGE + 42), &idle);
    let p = m.finish().unwrap();
    let [connect, configure, snapshot, accept] = p.by_wayland.map(|row| row.leader_timers);
    assert_eq!(
        connect.groups,
        [[3, 26, 0], [1, 11, 11], [1, 13, 0], [1, 17, 0]]
    );
    assert_eq!((connect.runs, connect.redirected), (2, 1));
    assert_eq!((connect.longest_us, connect.block_us), (48, 19));
    assert_eq!([configure, snapshot], [LeaderTimers::default(); 2]);
    assert_eq!((accept.runs, accept.longest_us, accept.block_us), (1, 9, 9));
    assert_eq!((p.entries[0][0].zero_us, p.enter), (76, 81));
}

#[test]
fn leader_syscalls_replies_and_lost_history_break_runs_without_reporting_redirects() {
    let mut m = Monitor::default();
    m.begin(|| 10);
    let idle = Tasks::default();
    let mut entry = |tid, stop, replies| {
        m.record(7, Part::Enter);
        m.entry(1, tid, stop, replies, (PAGE, PAGE), &idle);
    };
    entry(1, Stop::Timer, 0);
    entry(1, Stop::Syscall, 0);
    entry(1, Stop::Timer, 0);
    entry(1, Stop::Timer, 1);
    entry(1, Stop::Timer, 0);
    entry(65, Stop::Timer, 0); // collision with the leader slot
    entry(1, Stop::Timer, 0);
    m.mapping(1, 11, [PAGE, 1, 0, 0, 0, 0], 0, &BTreeMap::new());
    m.record(7, Part::Enter);
    m.entry(1, 1, Stop::Timer, 0, (PAGE, PAGE), &idle);
    let row = m.finish().unwrap().by_wayland[0].leader_timers;
    assert_eq!((row.runs, row.redirected, row.longest_us), (5, 0, 3));
    assert_eq!(row.groups[0], [5, 15, 0]);
}

#[cfg(feature = "parallel-quantum")]
#[test]
fn paired_leader_timers_break_runs_without_stealing_worker_time() {
    let mut m = Monitor::default();
    m.begin(|| 10);
    let idle = Tasks::default();
    m.record(8, Part::Enter);
    m.entry(1, 1, Stop::Timer, 0, (PAGE, PAGE), &idle);
    m.record(4, Part::Enter);
    m.pair_entry(2, Stop::Timer, 0, PAGE, Stop::Timer, PAGE);
    m.record(7, Part::Enter);
    m.entry(1, 1, Stop::Timer, 0, (PAGE, PAGE), &idle);
    let p = m.finish().unwrap();
    let row = p.by_wayland[0].leader_timers;
    assert_eq!((row.paired, row.runs, row.longest_us), (1, 2, 3));
    assert_eq!(row.groups[0], [2, 5, 0]);
    assert_eq!(
        (p.entries[0][0].zero, p.entries[0][0].zero_us, p.enter),
        (3, 5, 11)
    );
}
