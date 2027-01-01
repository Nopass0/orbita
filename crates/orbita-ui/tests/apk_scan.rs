//! Run the kernel's own AP queue with controlled admission and a slow read.
extern crate alloc;
#[path = "../../orbita-kernel/src/gui/apk_scan/queue.rs"]
mod queue;

use queue::Queue;
use std::{
    sync::{Arc, mpsc::sync_channel},
    task::Poll,
    time::{Duration, Instant},
};

#[test]
fn two_cpus_leave_the_presenter_alone_and_three_yield_after_every_page() {
    let queue = Queue::new();
    for workers in 0..=1 {
        assert_eq!(
            queue
                .start(workers, 0, |_| panic!("AP0 belongs to presentation"))
                .err(),
            Some(0)
        );
    }
    let mut turns = 0;
    let mut submit = |cpu| {
        assert_eq!(cpu, 1);
        turns += 1;
        true
    };
    let ticket = queue.start(2, 0, &mut submit).unwrap();
    for _ in 0..1923 {
        assert!(ticket.poll().is_pending());
        queue.step(
            |count| {
                *count += 1;
                *count == 1923
            },
            &mut submit,
        );
    }
    assert_eq!(turns, 1923);
    assert_eq!(ticket.poll(), Poll::Ready(1923));
    assert!(ticket.poll().is_pending());
}

#[test]
fn busy_admission_and_failed_requeue_return_the_same_partial_check() {
    let queue = Queue::new();
    let job = Box::new(0);
    let pointer = &*job as *const _;
    let job = queue.start(2, job, |_| false).err().unwrap();
    let ticket = queue.start(2, job, |_| true).unwrap();
    assert!(queue.start(2, Box::new(3), |_| panic!("occupied")).is_err());
    queue.step(
        |v| {
            **v += 1;
            false
        },
        |_| false,
    );
    let Poll::Ready(done) = ticket.poll() else {
        panic!()
    };
    assert_eq!(pointer, &*done as *const _);
    assert_eq!(*done, 1);
}

#[test]
fn cancelling_a_queued_turn_immediately_releases_the_source() {
    let queue = Queue::new();
    let source = Arc::new(());
    let weak = Arc::downgrade(&source);
    let ticket = queue.start(2, source, |_| true).unwrap();
    drop(ticket);
    assert!(weak.upgrade().is_none());
    queue.step(|_| panic!("cancelled"), |_| panic!("cancelled"));
    assert!(queue.start(2, Arc::new(()), |_| true).is_ok());
}

#[test]
fn a_slow_read_cannot_hold_a_poll_lock_or_issue_another_read_after_cancel() {
    let queue = Arc::new(Queue::new());
    let source = Arc::new(());
    let weak = Arc::downgrade(&source);
    let ticket = queue.start(2, source, |_| true).unwrap();
    let (began, blocked) = sync_channel(0);
    let (release, wait) = sync_channel(0);
    let worker = std::thread::spawn(move || {
        queue.step(
            |_| {
                began.send(()).unwrap();
                wait.recv_timeout(Duration::from_secs(10)).unwrap();
                false
            },
            |_| panic!("must not enqueue after cancellation"),
        );
        Instant::now()
    });
    blocked.recv_timeout(Duration::from_secs(10)).unwrap();
    let cancel = Instant::now();
    assert!(ticket.poll().is_pending());
    drop(ticket);
    let cancelled = Instant::now();
    assert!(weak.upgrade().is_some());
    release.send(()).unwrap();
    let finished = worker.join().unwrap();
    assert!(weak.upgrade().is_none());
    println!(
        "blocked read: poll and cancel {:?}, source dropped by {:?} after gate release request",
        cancelled - cancel,
        finished - cancelled
    );
}

#[test]
fn four_cpus_leave_ap_zero_free_and_keep_each_cursor_on_its_own_worker() {
    let content = Queue::new();
    let file = Queue::new();
    let primary = Queue::<u32>::worker(3).unwrap();
    let first = content.start(3, 0u32, |cpu| cpu == 2).unwrap();
    let second = file.start(primary, 0u32, |cpu| cpu == 1).unwrap();
    for step in 1..=3 {
        file.step(
            |cursor| {
                *cursor += 1;
                false
            },
            |cpu| {
                assert_eq!(cpu, 1);
                step < 3
            },
        );
    }
    assert_eq!(second.poll(), Poll::Ready(3));
    assert!(first.poll().is_pending());
    content.step(
        |cursor| {
            *cursor += 1;
            true
        },
        |_| panic!("already finished"),
    );
    assert_eq!(first.poll(), Poll::Ready(1));
}

#[test]
fn closing_the_parent_ticket_cancels_both_queued_turns() {
    let content = Queue::new();
    let file = Queue::new();
    let source = Arc::new(());
    let weak = Arc::downgrade(&source);
    let ticket = content.start(3, None, |cpu| cpu == 2).ok().unwrap();
    content.step(
        |child| {
            *child = Some(file.start(2, source, |cpu| cpu == 1).unwrap());
            false
        },
        |cpu| cpu == 2,
    );
    assert!(ticket.poll().is_pending());
    assert!(weak.upgrade().is_some());
    drop(ticket);
    assert!(weak.upgrade().is_none());
    content.step(|_| panic!("cancelled"), |_| panic!("cancelled"));
    file.step(|_| panic!("cancelled"), |_| panic!("cancelled"));
}
