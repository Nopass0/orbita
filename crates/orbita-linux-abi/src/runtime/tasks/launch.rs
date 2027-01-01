//! Observe the scheduler's own queue before dispatch or rotation. A wait
//! record describes the last poll. Only the scheduler may recheck readiness.
use super::{Block, Tasks};

// Matches the public order of WaylandStats::worker_wait_us. No wait
// arguments, task names or user registers are copied into the report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::runtime) enum MainWait {
    Queued,
    Futex,
    Poll,
    Io,
    Sleep,
    Other,
    Missing,
}

impl Tasks {
    pub(in crate::runtime) fn main_wait(&self) -> MainWait {
        let Some(main) = self.pending.iter().find(|t| t.tid == 1) else {
            return MainWait::Missing;
        };
        match &main.wait {
            None => MainWait::Queued,
            Some(Block::Futex { .. } | Block::Pi { .. }) => MainWait::Futex,
            Some(Block::Events(_)) => MainWait::Poll,
            Some(Block::Audio { .. } | Block::LocalIo { .. }) => MainWait::Io,
            Some(Block::Sleep(_)) => MainWait::Sleep,
            Some(Block::Child(_) | Block::FileLock { .. } | Block::Signal { .. }) => {
                MainWait::Other
            }
        }
    }

    pub(in crate::runtime) fn has_ready_peer(&self) -> bool {
        self.pending.iter().any(|t| t.wait.is_none())
    }
}

#[test]
fn classify_last_recorded_wait_without_polling_or_reordering() {
    use crate::{
        context::{Registers, Stop},
        runtime::{
            events::Waiting,
            launch::{Monitor, Part},
        },
        time::Instant,
    };

    let mut profile = Monitor::default();
    profile.begin(|| 1);
    let mut observe = |tasks: &Tasks| {
        profile.record(0, Part::Enter);
        profile.entry(1, 3, Stop::Timer, 64, (0, 0), tasks);
        // Classifying the same stop twice must never double-charge it.
        profile.entry(1, 3, Stop::Timer, 64, (0, 0), tasks);
    };
    let mut tasks = Tasks::forked(Registers::default(), Default::default(), 2, 0);
    assert_eq!(tasks.main_wait(), MainWait::Missing);
    observe(&tasks);
    tasks.pending[0].wait = Some(Block::Sleep(Instant::now()));
    let mut leader = Tasks::forked(Registers::default(), Default::default(), 1, 0);
    tasks.pending.append(&mut leader.pending);
    assert_eq!(tasks.main_wait(), MainWait::Queued);
    assert!(tasks.has_ready_peer());
    observe(&tasks);

    let now = Instant::now();
    let poll = Waiting {
        ep: -1,
        address: u64::MAX,
        count: 1,
        deadline: Some(now),
    };
    for (wait, state) in [
        (
            Block::Pi {
                key: 0,
                timeout: None,
            },
            MainWait::Futex,
        ),
        (Block::Events(poll), MainWait::Poll),
        (Block::Events(Waiting { ep: 3, ..poll }), MainWait::Poll),
        (
            Block::LocalIo {
                fd: -1,
                endpoint: crate::runtime::events::Endpoint::Shared(0),
                mask: 1,
            },
            MainWait::Io,
        ),
        (
            Block::Audio {
                fd: -1,
                id: 0,
                retry: now,
            },
            MainWait::Io,
        ),
        (Block::Sleep(now), MainWait::Sleep),
        (
            Block::Signal {
                mask: 1,
                info: 0,
                deadline: None,
            },
            MainWait::Other,
        ),
    ] {
        tasks.pending[1].wait = Some(wait);
        assert_eq!(tasks.main_wait(), state);
        observe(&tasks);
        // The queue is still intact, including expired and invalid waits.
        assert!(!tasks.has_ready_peer());
        assert_eq!((tasks.pending[0].tid, tasks.pending[1].tid), (2, 1));
    }
    let row = profile.finish().unwrap().by_wayland[0];
    assert_eq!(row.worker_wait_us, [1, 1, 2, 2, 1, 1, 1]);
    assert_eq!((row.queued_full_us, row.role_us[1]), (1, 9));
}
