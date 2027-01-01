//! Inject only the two-CPU entry service. The actual wait queue, dispatcher,
//! guest memory, signal handling, process switches and counters are used.
use super::*;
use crate::{image::tests::sample, store::Store, time::Duration};

mod restart;
mod seccomp;
const SIG: u32 = 0x5305_3053;

fn desktop(fs: &mut Store) -> (Machine<'_>, Registers, u64) {
    let mut m = Machine::new(fs, false);
    m.start_display(&mut Vec::new()).unwrap();
    m.metrics = Some(Box::default());
    m.clock_origin = Some(47);
    m.begin_parallel(|| true).unwrap();
    let p = m.vm.allocate(16384, 4096, 3).unwrap();
    let r = Registers {
        fs_base: p + 64,
        rip: 0x1000,
        rsp: p + 12288,
        ..Default::default()
    };
    m.local.set_name(b"leader");
    m.clear_tid = p + 96;
    let worker = m
        .thread(&r, [0x290100, p + 16384, 0, p + 100, p + 128, 0])
        .unwrap();
    assert_eq!(worker, 2);
    m.tasks.pending[0].local.set_name(b"worker");
    (m, r, p)
}

fn call(regs: &mut Registers, nr: u64, args: [u64; 3]) {
    regs.rax = nr;
    [regs.rdi, regs.rsi, regs.rdx] = args;
    [regs.r10, regs.r8, regs.r9] = [0; 3];
}

fn calls() -> PairResult {
    PairResult::Completed {
        current: Stop::Syscall,
        local: 0,
        peer: Stop::Syscall,
        overlap: true,
        cpu: Default::default(),
    }
}

#[test]
fn unavailable_keeps_the_queue_and_failed_is_terminal_even_on_another_resume() {
    let mut fs = Store::new();
    let (mut m, mut r, p) = desktop(&mut fs);
    assert!(
        !m.with_pair(&mut r, |bsp, local, ap| {
            assert_eq!(local, Linux::new(1, 2, 47));
            assert_eq!((bsp.fs_base, ap.fs_base), (p + 128, p + 64));
            PairResult::Unavailable
        })
        .unwrap()
    );
    assert_eq!((m.tid, m.clear_tid, m.local.cpu), (1, p + 96, 1));
    assert_eq!(m.tasks.siblings().collect::<Vec<_>>(), [2]);
    assert_eq!(m.metrics.as_ref().unwrap().calls, 0);
    assert!(
        m.with_pair(&mut r, |_, _, ap| {
            ap.rax = 231;
            PairResult::Failed
        })
        .is_err()
    );
    assert_eq!(m.resume(&mut r), Err(FAILED.into()));
    assert_eq!(m.exit, None);
    assert_eq!(m.metrics.as_ref().unwrap().calls, 0);
}

#[test]
fn both_queue_orders_preserve_tls_vectors_ids_and_local_batch_accounting() {
    for first in [1, 2] {
        let mut fs = Store::new();
        let (mut m, mut r, p) = desktop(&mut fs);
        if first == 2 {
            m.rotate(&mut r, true).unwrap();
        }
        let ran = m
            .with_pair(&mut r, |worker, local, leader| {
                assert_eq!(local, Linux::new(1, 2, 47));
                assert_eq!((worker.fs_base, leader.fs_base), (p + 128, p + 64));
                assert_eq!((worker.rsp, leader.rsp), (p + 16384, p + 12288));
                for (t, id) in [(worker, 2), (leader, 1)] {
                    t.fpu[250] = id;
                    t.ymm_hi.fill(3 * id);
                    call(t, 186, [0; 3]);
                }
                PairResult::Completed {
                    current: Stop::Syscall,
                    local: 64,
                    peer: Stop::Syscall,
                    overlap: false,
                    cpu: Default::default(),
                }
            })
            .unwrap();
        assert!(ran);
        let stats = m.metrics.as_ref().unwrap();
        assert_eq!((stats.calls, stats.local, stats.timers), (66, 64, 0));
        for tid in [first, 3 - first] {
            assert_eq!((m.tid, r.rax), (tid, tid));
            assert_eq!(m.local.cpu, u32::from(tid == 1));
            assert_eq!(r.fs_base, p + 64 * tid);
            assert_eq!(m.clear_tid, p + 92 + tid * 4);
            assert_eq!(r.fpu[250], tid as u8);
            assert_eq!(r.ymm_hi, [3 * tid as u8; 256]);
            assert_eq!(
                &m.local.name[..6],
                if tid == 1 { b"leader" } else { b"worker" }
            );
            m.rotate(&mut r, true).unwrap();
        }
    }
}

#[test]
fn the_next_normal_frame_cannot_bypass_a_wake_signal_or_uncertain_wait() {
    let mut fs = Store::new();
    let (mut m, r, p) = desktop(&mut fs);
    let third = m.thread(&r, [0x10100, p + 2048, 0, 0, 0, 0]).unwrap();
    assert_eq!(m.pair_candidate(), Some(0));
    m.tasks.pending[0].wait = Some(Block::Sleep(Instant::now() + Duration::from_secs(60)));
    assert_eq!(m.pair_candidate(), Some(1));
    for wait in [
        Block::Sleep(Instant::now()),
        Block::LocalIo {
            fd: -1,
            endpoint: crate::runtime::events::Endpoint::Shared(0),
            mask: 0,
        },
        Block::Audio {
            fd: -1,
            id: 0,
            retry: Instant::now(),
        },
        Block::Signal {
            mask: 1,
            info: 0,
            deadline: None,
        },
    ] {
        m.tasks.pending[0].wait = Some(wait);
        assert!(m.pair_candidate().is_none());
        assert!(m.tasks.pending[0].wait.is_some());
    }
    m.tasks.pending[0].wait = None;
    m.tasks.pending[0].was_blocked = true;
    assert!(m.pair_candidate().is_none());
    m.tasks.pending[0].was_blocked = false;
    m.tasks.retry_io = true;
    assert!(m.pair_candidate().is_none());
    assert!(m.tasks.take_io_retry());
    m.tasks.notify(2, 1 << 9);
    assert!(m.pair_candidate().is_none());
    assert_eq!(m.tasks.siblings().collect::<Vec<_>>(), [2, third]);
}

#[test]
fn futex_wait_is_visible_to_the_second_trap_and_a_pi_reorder_cannot_change_its_owner() {
    let mut fs = Store::new();
    let (mut m, mut r, p) = desktop(&mut fs);
    assert!(
        m.with_pair(&mut r, |worker, _, leader| {
            call(leader, 202, [p, 128, 0]);
            call(worker, 202, [p, 129, 1]);
            calls()
        })
        .unwrap()
    );
    assert_eq!((m.tid, r.rax, m.tasks.pending[0].regs.rax), (1, 0, 1));
    let third = m.thread(&r, [0x10100, p + 2048, 0, 0, 0, 0]).unwrap();
    m.vm.put(p, 1).unwrap();
    m.tasks.pending[1].wait = Some(Block::Pi {
        key: p,
        timeout: None,
    });
    assert!(
        m.with_pair(&mut r, |worker, _, leader| {
            call(leader, 202, [p, 7, 0]);
            call(worker, 186, [0; 3]);
            calls()
        })
        .unwrap()
    );
    assert_eq!((m.tid, r.rax, m.vm.word(p).unwrap()), (third, 0, third));
    assert_eq!(m.tasks.siblings().collect::<Vec<_>>(), [1, 2]);
    assert_eq!(m.tasks.pending[1].regs.rax, 2);
}

#[test]
fn deferred_pipe_read_retries_once_without_another_user_stop() {
    let mut fs = Store::new();
    let (mut m, mut r, p) = desktop(&mut fs);
    m.event_syscall(22, [p, 0, 0, 0, 0, 0]).unwrap();
    let pipe = m.vm.word(p).unwrap();
    let fd = pipe & u64::from(u32::MAX);
    m.vm.write(p + 24, b"k").unwrap();
    assert!(
        m.with_pair(&mut r, |worker, _, leader| {
            call(leader, 0, [fd, p + 16, 1]);
            call(worker, 1, [pipe >> 32, p + 24, 1]);
            calls()
        })
        .unwrap()
    );
    assert_eq!((m.tid, r.rax, r.rdi, r.rsi, r.rdx), (1, 0, fd, p + 16, 1));
    assert!(m.pair_candidate().is_none());
    assert!(m.tasks.take_io_retry());
    assert!(!m.tasks.take_io_retry());
    assert_eq!(m.dispatch(&mut r, [fd, p + 16, 1, 0, 0, 0]), Some(Ok(1)));
    assert_eq!(m.vm.read(p + 16, 1).unwrap(), b"k");
    assert_eq!(m.events.read(&mut m.vm, fd as i32, p + 16, 1), Err(11));
    let stats = m.metrics.as_ref().unwrap();
    assert_eq!((stats.calls, stats.deferred, stats.local), (2, 1, 0));
}

#[test]
fn signal_sent_before_a_captured_wait_is_delivered_without_parking_the_handler() {
    let mut fs = Store::new();
    let (mut m, mut r, p) = desktop(&mut fs);
    assert!(
        m.with_pair(&mut r, |worker, _, leader| {
            call(leader, 234, [1, 2, 10]);
            call(worker, 202, [p, 0, 0]);
            calls()
        })
        .unwrap()
    );
    assert_eq!(m.tid, 1);
    let second = &m.tasks.pending[0];
    assert_eq!((second.tid, second.regs.rax as i64), (2, -4));
    assert!(second.wait.is_none());
    assert_eq!(second.local.ready_signals(), 1 << 9);
    assert!(m.pair_candidate().is_none());
    m.rotate(&mut r, true).unwrap();
    m.deliver(&mut r).unwrap();
    assert_eq!(m.exit, Some(138));
}

#[test]
fn first_thread_exit_releases_its_own_clear_tid_and_group_exit_cancels_the_second_call() {
    for nr in [60, 231] {
        let mut fs = Store::new();
        let (mut m, mut r, p) = desktop(&mut fs);
        m.vm.put(p + 96, 1 | 2 << 32).unwrap();
        assert!(
            m.with_pair(&mut r, |worker, _, leader| {
                call(leader, nr, [9, 0, 0]);
                call(worker, 60, [11, 0, 0]);
                calls()
            })
            .unwrap()
        );
        if nr == 60 {
            assert_eq!(m.exit, Some(11));
            assert_eq!(m.vm.word(p + 96), Ok(0));
        } else {
            assert_eq!(m.exit, Some(9));
            assert_eq!(m.vm.word(p + 96), Ok(1 | 2 << 32));
        }
        assert_eq!(m.metrics.as_ref().unwrap().calls, 2);
    }
}

#[test]
fn only_successful_exec_discards_the_other_trap_and_its_old_tls() {
    for success in [false, true] {
        let mut fs = Store::new();
        if success {
            fs.insert("/bin/program", sample());
        }
        let (mut m, mut r, p) = desktop(&mut fs);
        m.vm.write(p, b"/bin/program\0").unwrap();
        m.rseq(p + 256, 32, 0, SIG).unwrap();
        assert!(
            m.with_pair(&mut r, |worker, _, leader| {
                call(leader, 59, [p, 0, 0]);
                call(worker, 231, [33, 0, 0]);
                calls()
            })
            .unwrap()
        );
        if success {
            assert_eq!((m.exit, m.tid, m.local.cpu, r.fs_base), (None, 1, 1, 0));
            assert!(m.local.rseq.is_none() && !m.tasks.has_siblings());
            assert_eq!(m.vm.read(r.rip, 1).unwrap(), [0xcc]);
        } else {
            assert_eq!(m.exit, Some(33));
            assert!(m.tasks.pending[0].local.rseq.is_some());
            assert_eq!(m.tasks.pending[0].regs.rax as i64, -2);
        }
    }
}

#[test]
fn both_traps_are_resolved_before_a_slice_can_park_their_registers() {
    let mut fs = Store::new();
    let (mut m, mut r, _) = desktop(&mut fs);
    call(&mut r, 186, [0; 3]);
    call(&mut m.tasks.pending[0].regs, 186, [0; 3]);
    m.slice_deadline = Some(Instant::now());
    m.finish_pair(&mut r, 0, 2, Stop::Syscall, Stop::Syscall)
        .unwrap();
    assert!(m.scheduler_parked && !m.waiting_for_events);
    assert_eq!(m.tasks.siblings().collect::<Vec<_>>(), [1, 2]);
    assert_eq!(m.tasks.pending[0].regs.rax, 1);
    assert_eq!(m.tasks.pending[1].regs.rax, 2);
    assert_eq!(m.resume(&mut r), Ok(None));
    m.slice_deadline = None;
    m.poll_runnable(&mut r).unwrap();
    assert_eq!((m.tid, r.rax), (1, 1));
}

#[cfg(feature = "launch-profile")]
#[test]
fn two_stop_samples_share_one_wall_interval_even_with_the_leader_in_the_active_slot() {
    use core::sync::atomic::{AtomicU64, Ordering};
    static CLOCK: AtomicU64 = AtomicU64::new(0);
    let mut fs = Store::new();
    let (mut m, mut r, _) = desktop(&mut fs);
    m.launch.loaded(0x1000..0x2000, 0..0);
    m.launch.begin(|| CLOCK.fetch_add(7, Ordering::Relaxed));
    for current in [Stop::Syscall, Stop::Timer] {
        assert!(
            m.with_pair(&mut r, |worker, _, _| {
                call(worker, 186, [0; 3]);
                PairResult::Completed {
                    current,
                    local: if current == Stop::Timer { 0 } else { 64 },
                    peer: Stop::Timer,
                    overlap: true,
                    cpu: Default::default(),
                }
            })
            .unwrap()
        );
        m.rotate(&mut r, true).unwrap();
    }
    let profile = m.launch.finish().unwrap();
    assert_eq!((profile.enter, profile.client), (14, 3));
    let row = profile.by_wayland[0];
    assert_eq!(row.role_us, [0, 14, 0]);
    assert_eq!(row.worker_wait_us, [14, 0, 0, 0, 0, 0, 0]);
    assert_eq!(row.queued_full_us, 7);
    assert_eq!((row.timers, row.syscalls, row.local), (3, 1, 64));
    let leader = profile.entries[0][0];
    assert_eq!(
        (leader.zero, leader.zero_us, leader.compared, leader.same),
        (2, 0, 1, 1)
    );
    let stats = m.metrics.as_ref().unwrap();
    assert_eq!((stats.calls, stats.timers, stats.local), (65, 3, 64));
}

#[test]
fn the_same_poll_can_supply_a_second_frame_without_reexamining_signal_waiters() {
    let mut fs = Store::new();
    let (mut m, mut r, p) = desktop(&mut fs);
    let sleeping = m.thread(&r, [0x10100, p + 2048, 0, 0, 0, 0]).unwrap();
    m.tasks.pending[1].wait = Some(Block::Signal {
        mask: 1,
        info: 0,
        deadline: None,
    });
    m.tasks.pending[1].was_blocked = true;
    m.rotate(&mut r, true).unwrap();
    assert_eq!((m.tid, m.tasks.next_polled), (2, Some(1)));
    assert_eq!(m.pair_candidate(), Some(1));
    // An intervening desktop turn invalidates the previous observation.
    m.begin_parallel(|| unreachable!()).unwrap();
    assert!(m.pair_candidate().is_none());
    let fourth = m.thread(&r, [0x10100, p + 1024, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut r, true).unwrap();
    assert_eq!((m.tid, m.tasks.next_polled), (1, Some(fourth)));
    assert_eq!(m.pair_candidate(), Some(1));
    assert!(
        m.with_pair(&mut r, |worker, local, leader| {
            assert_eq!(local, Linux::new(1, fourth, 47));
            call(leader, 186, [0; 3]);
            call(worker, 186, [0; 3]);
            calls()
        })
        .unwrap()
    );
    assert_eq!(m.tid, 2);
    assert_eq!(
        m.tasks.siblings().collect::<Vec<_>>(),
        [sleeping, 1, fourth]
    );
    assert!(matches!(
        m.tasks.pending[0].wait,
        Some(Block::Signal { .. })
    ));
    assert_eq!(
        (m.tasks.pending[1].regs.rax, m.tasks.pending[2].regs.rax),
        (1, fourth)
    );
}

#[test]
fn the_second_polled_slot_includes_retries_that_have_not_consumed_their_bytes() {
    let mut fs = Store::new();
    let (mut m, mut r, p) = desktop(&mut fs);
    m.event_syscall(22, [p, 0, 0, 0, 0, 0]).unwrap();
    let pipe = m.vm.word(p).unwrap();
    let fd = pipe as u32 as i32;
    let third = m.thread(&r, [0x10100, p + 2048, 0, 0, 0, 0]).unwrap();
    let t = &mut m.tasks.pending[1];
    call(&mut t.regs, 0, [fd as u64, p + 16, 1]);
    t.wait = Some(Block::LocalIo {
        fd,
        endpoint: m.events.local_endpoint(fd).unwrap(),
        mask: 1,
    });
    t.was_blocked = true;
    assert_eq!(m.events.write((pipe >> 32) as i32, b"x", 1), Ok(1));
    m.rotate(&mut r, true).unwrap();
    assert_eq!((m.tid, m.tasks.next_polled), (2, Some(third)));
    assert!(m.pair_candidate().is_none());
    m.rotate(&mut r, true).unwrap();
    assert_eq!(m.tid, third);
    assert!(m.tasks.take_io_retry());
    assert_eq!(
        m.dispatch(&mut r, [fd as u64, p + 16, 1, 0, 0, 0]),
        Some(Ok(1))
    );
    assert_eq!(m.vm.read(p + 16, 1).unwrap(), b"x");
    assert!(m.tasks.next_polled.is_none());
}

#[test]
fn a_fault_on_either_cpu_forbids_dispatch_and_replay_of_both_frames() {
    for (current, peer) in [
        (Stop::UserFault, Stop::Syscall),
        (Stop::Timer, Stop::UserFault),
        (Stop::Breakpoint, Stop::Syscall),
        (Stop::Timer, Stop::Breakpoint),
    ] {
        let mut fs = Store::new();
        let (mut m, mut r, _) = desktop(&mut fs);
        let outcome = m.with_pair(&mut r, |worker, _, leader| {
            worker.rax = 231;
            leader.rax = 231;
            PairResult::Completed { current, local: 0, peer, overlap: true, cpu: Default::default() }
        });
        assert_eq!(outcome, Err(FAILED.into()));
        assert_eq!(m.resume(&mut r), Err(FAILED.into()));
        assert_eq!(m.exit, None);
        let stats = m.metrics.as_ref().unwrap();
        assert_eq!((stats.calls, stats.timers, stats.child_faults), (0, 0, 0));
    }
}

#[test]
fn cpu_intervals_follow_their_threads_in_both_dispatch_orders() {
    use crate::kernel::CpuTime;
    for first in [1, 2] {
        let mut fs = Store::new();
        let (mut m, mut r, p) = desktop(&mut fs);
        if first == 2 {
            m.rotate(&mut r, true).unwrap();
        }
        #[cfg(feature = "fork-profile")]
        m.launch.begin(|| 0);
        let ran = m.with_pair(&mut r, |worker, _, leader| {
            // Query RUSAGE_THREAD on each CPU before either frame resumes.
            call(worker, 98, [1, p + 512, 0]);
            call(leader, 98, [1, p + 768, 0]);
            PairResult::Completed {
                current: Stop::Syscall,
                local: 0,
                peer: Stop::Syscall,
                overlap: true,
                cpu: [
                    CpuTime { user_ns: 123_000, system_ns: 7_000 },
                    CpuTime { user_ns: 33_000, system_ns: 0 },
                ],
            }
        }).unwrap();
        assert!(ran);
        #[cfg(feature = "fork-profile")]
        assert_eq!(
            m.launch.finish().unwrap().charged.map(|c| (c.user_ns, c.system_ns)),
            [(33_000, 0), (123_000, 7_000), (0, 0)]
        );
        assert_eq!(m.vm.word(p + 512 + 8), Ok(123));
        assert_eq!(m.vm.word(p + 512 + 24), Ok(7));
        assert_eq!(m.vm.word(p + 768 + 8), Ok(33));
        assert_eq!(m.vm.word(p + 768 + 24), Ok(0));
        assert_eq!(m.getrusage(0, p + 1024), Ok(0));
        assert_eq!(m.vm.word(p + 1024 + 8), Ok(156));
    }
}
