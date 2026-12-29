//! Optional evidence from one native video surface. The clock can advance
//! through a stall, so only genuinely submitted pictures extend a run.

#[derive(Default)]
pub(super) struct Probe {
    pub(super) started: bool,
    pub(super) failed: bool,
    run: Option<Run>,
    best: [u32; 3],
}

struct Run {
    first: (u64, u64),
    last: (u64, u64),
    count: u32,
}

fn ms(value: u64) -> u32 {
    value.min(u64::from(u32::MAX)) as u32
}

impl Probe {
    pub(super) fn begin(&mut self) {
        self.started = true;
        self.split();
    }

    pub(super) fn split(&mut self) {
        self.run = None;
    }

    pub(super) fn submitted(&mut self, playing: bool, wall_ms: u64, pts_us: u64) {
        if !self.started || !playing {
            self.split();
            return;
        }
        let point = (wall_ms, pts_us);
        let run = match &mut self.run {
            Some(r) if wall_ms > r.last.0 && pts_us > r.last.1 => {
                r.last = point;
                r.count = r.count.saturating_add(1);
                r
            }
            _ => self.run.insert(Run {
                first: point,
                last: point,
                count: 1,
            }),
        };
        // Keep all three values from one contiguous run, even after looping.
        let candidate = [
            run.count,
            ms((pts_us - run.first.1) / 1000),
            ms(wall_ms - run.first.0),
        ];
        let rank = |[count, media, wall]: [u32; 3]| (count >= 3, media.min(wall), count);
        if rank(candidate) > rank(self.best) {
            self.best = candidate;
        }
    }

    pub(super) fn sample(&self) -> [u32; 3] {
        self.best
    }
}

#[test]
fn posters_pauses_seeks_and_repeated_timestamps_cannot_make_a_run() {
    let mut probe = Probe::default();
    for i in 1..=5 {
        probe.submitted(true, i * 100, i * 100_000);
    }
    assert_eq!(probe.sample(), [0; 3]);
    probe.begin();
    for i in 1..=5 {
        probe.submitted(false, i * 100, i * 100_000);
    }
    assert_eq!(probe.sample(), [0; 3]);
    for i in 1..=5 {
        probe.split();
        probe.submitted(true, i * 100, i * 100_000);
    }
    for i in 1..=5 {
        probe.submitted(true, 500 + i, 500_000);
    }
    for i in 1..=5 {
        probe.submitted(true, 505, 500_000 + i);
    }
    assert_eq!(probe.sample(), [1, 0, 0]);
    probe.submitted(true, 605, 600_005);
    probe.submitted(true, 705, 710_005);
    assert_eq!(probe.sample(), [3, 210, 200]);
    probe.submitted(true, 800, 0);
    probe.submitted(true, 1800, 1_000_000);
    assert_eq!(probe.sample(), [3, 210, 200]);
    probe.submitted(true, u64::MAX, u64::MAX);
    assert_eq!(probe.sample(), [3, u32::MAX, u32::MAX]);
}
