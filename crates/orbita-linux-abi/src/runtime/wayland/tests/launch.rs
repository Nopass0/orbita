//! Exercise the real display protocol with controlled user-entry durations.
use super::*;
use crate::{
    context::Stop,
    memory::PAGE,
    runtime::{WaylandStats, launch::Part},
};

fn record(m: &mut Machine<'_>, pid: u64, tid: u64, stop: Stop, replies: u16, us: u64) {
    m.launch.record(100 - us, Part::Enter);
    m.launch.entry(pid, tid, stop, replies, (PAGE, PAGE), &m.tasks);
    if stop == Stop::Timer {
        m.launch.timer(pid, PAGE);
    }
}

#[test]
fn display_milestones_split_entries_without_sampling_the_clock_again() {
    use core::sync::atomic::{AtomicU64, Ordering};
    static READS: AtomicU64 = AtomicU64::new(0);
    let mut fs = Store::new();
    let (mut m, stream, p) = connected(&mut fs);
    m.display.as_mut().unwrap().frame.metrics = Some(Box::default());
    m.launch.loaded(PAGE..2 * PAGE, 0..0);
    m.launch.begin(|| {
        READS.fetch_add(1, Ordering::Relaxed);
        100
    });
    // Connecting a socket is not the same as the server accepting it.
    record(&mut m, 1, 1, Stop::Syscall, 4, 9);
    m.service_display();
    record(&mut m, 1, 2, Stop::Timer, 0, 7);
    let second = connect(&mut m, p).unwrap();
    m.service_display();
    drop(second);
    record(&mut m, 2, 2, Stop::Timer, 3, 5);
    begin(&mut m, &stream);
    m.service_display();
    record(&mut m, 1, 1, Stop::Timer, 1, 13);
    send(&stream, &[Word(1)], 8, 4); // ack_configure
    send(&stream, &[], 7, 6); // no buffer
    m.service_display();
    record(&mut m, 1, 2, Stop::Syscall, 64, 4);
    let (fd, _) = shared(&mut m, p);
    let mut create = Vec::new();
    event(&mut create, 4, 0, &[Word(10), Word(8192)]).unwrap();
    stream
        .enqueue(&create, vec![m.capture(fd as i32).unwrap()], 1)
        .unwrap();
    send(&stream, &[11, 0, 6, 4, 32, 0].map(Word), 10, 0);
    for us in [2, 1] {
        send(&stream, &[11, 0, 0].map(Word), 7, 1);
        send(&stream, &[], 7, 6);
        m.service_display();
        record(&mut m, 1, 1, Stop::Timer, 0, us);
    }
    let queue = &mut m.display.as_mut().unwrap().frame;
    let metrics = queue.metrics.as_ref().unwrap();
    assert_eq!(
        (
            metrics.connected,
            metrics.commits,
            metrics.replaced,
            metrics.errors
        ),
        (2, 2, 1, 0)
    );
    let frame = queue.take_window(&mut None).unwrap();
    queue.recycle_window(frame);
    let profile = m.launch.finish().unwrap();
    m.service_display();
    assert_eq!(READS.load(Ordering::Relaxed), 7);
    assert_eq!((profile.enter, profile.client), (41, 4));
    let phases = profile.by_wayland;
    assert_eq!(
        phases.map(|p| p.role_us),
        [[9, 0, 0], [0, 7, 5], [13, 4, 0], [3, 0, 0]]
    );
    assert_eq!(phases.map(|p| p.timers), [0, 2, 1, 2]);
    assert_eq!(phases.map(|p| p.syscalls), [1, 0, 1, 0]);
    assert_eq!(phases.map(|p| p.local), [4, 3, 65, 0]);
    assert_eq!(phases.map(|p| p.client), [0, 1, 1, 2]);
    // The synthetic entries above have no corresponding queued leader.
    assert_eq!(phases.map(|p| p.worker_wait_us[6]), [0, 7, 4, 0]);
    assert!(phases.iter().all(|p| p.queued_full_us == 0));
}

#[test]
fn worker_intervals_follow_the_queued_leader_across_wayland_milestones() {
    use crate::context::Registers;
    use core::sync::atomic::{AtomicU64, Ordering};
    static READS: AtomicU64 = AtomicU64::new(0);
    let mut fs = Store::new();
    let (mut m, stream, p) = connected(&mut fs);
    let mut regs = Registers::default();
    m.display.as_mut().unwrap().frame.metrics = Some(Box::default());
    m.launch.begin(|| {
        READS.fetch_add(1, Ordering::Relaxed);
        100
    });
    record(&mut m, 1, 1, Stop::Syscall, 0, 1);
    let worker = m.thread(&regs, [0x10100, p + PAGE, 0, 0, 0, 0]).unwrap();
    record(&mut m, 1, 1, Stop::Timer, 0, 2);
    m.rotate(&mut regs, true).unwrap();
    assert_eq!(m.tid, worker);
    record(&mut m, 1, worker, Stop::Syscall, 64, 3);
    m.service_display();
    m.rotate(&mut regs, true).unwrap();
    assert_eq!(m.tid, 1);
    let key = p + 512;
    m.futex([key, 128, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.tid, worker);
    record(&mut m, 1, worker, Stop::Syscall, 64, 5);
    assert_eq!(m.futex([key, 129, 1, 0, 0, 0]), Ok(1));
    record(&mut m, 1, worker, Stop::Timer, 63, 7);
    begin(&mut m, &stream);
    m.service_display();
    record(&mut m, 1, worker, Stop::Timer, 64, 11);
    m.rotate(&mut regs, true).unwrap();
    assert_eq!(m.tid, 1);
    record(&mut m, 1, 1, Stop::Timer, 0, 13);
    let profile = m.launch.finish().unwrap();
    assert_eq!(READS.load(Ordering::Relaxed), 7);
    let phases = profile.by_wayland;
    assert_eq!(phases.map(|p| p.worker_wait_us[0]), [3, 7, 11, 0]);
    assert_eq!(phases.map(|p| p.worker_wait_us[1]), [0, 5, 0, 0]);
    assert_eq!(phases.map(|p| p.queued_full_us), [3, 0, 11, 0]);
    assert_eq!(phases.map(|p| p.main_with_ready_peer_us), [2, 0, 13, 0]);
    for row in phases {
        assert_eq!(row.worker_wait_us.iter().sum::<u64>(), row.role_us[1]);
        assert!(row.queued_full_us <= row.worker_wait_us[0]);
        assert!(row.main_with_ready_peer_us <= row.role_us[0]);
    }
    let full = profile.entries[0][1].full_us + profile.entries[1][1].full_us;
    assert_eq!(full, 19);
    assert!(phases.iter().map(|p| p.queued_full_us).sum::<u64>() <= full);
}

#[test]
fn simultaneous_accept_and_configure_then_a_stale_ack_leave_empty_intervals() {
    let mut fs = Store::new();
    let (mut m, stream, _) = connected(&mut fs);
    m.display.as_mut().unwrap().frame.metrics = Some(Box::default());
    m.launch.begin(|| 100);
    record(&mut m, 1, 1, Stop::Syscall, 0, 8);
    begin(&mut m, &stream);
    m.service_display();
    send(&stream, &[Word(42)], 8, 4); // stale serial
    m.service_display();
    assert!(m.display.as_ref().unwrap().clients.is_empty());
    record(&mut m, 1, 1, Stop::Syscall, 0, 3);
    let phases = m.launch.finish().unwrap().by_wayland;
    assert_eq!(phases[0].role_us, [8, 0, 0]);
    assert_eq!(phases[1], WaylandStats::default());
    assert_eq!(phases[2].role_us, [3, 0, 0]);
    assert_eq!(phases[3], WaylandStats::default());
}
