//! Exercise the real display protocol with controlled user-entry durations.
use super::*;
use crate::{
    context::Stop,
    memory::PAGE,
    runtime::{WaylandStats, launch::Part},
};

fn record(m: &mut Machine<'_>, pid: u64, tid: u64, stop: Stop, replies: u16, us: u64) {
    m.launch.record(100 - us, Part::Enter);
    m.launch.entry(pid, tid, stop, replies, PAGE);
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
