use super::*;
use core::cell::Cell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    Never,
    Sample(u8),
    LostController(u8),
    Short(u8),
    Timeout(u8),
}

// PORTSC.CSC is sticky. A replacement on the same physical port cannot
// restore the generation, even when the connected/enabled bits are set.
struct Model {
    change: Change,
    reads: Cell<u8>,
    issued: u8,
    copied: u8,
    live: bool,
}

impl Model {
    fn new(change: Change) -> Self {
        Self {
            change,
            reads: Cell::new(0),
            issued: 0,
            copied: 0,
            live: true,
        }
    }
}

impl Port for Model {
    fn guarded(&mut self, stage: Stage<'_>, work: Option<&mut dyn FnMut()>) -> Result<usize> {
        if !self.attached() {
            return Err("before");
        }
        self.issued += 1;
        if let Some(run) = work {
            run();
        }
        if self.change == Change::Timeout(self.issued) {
            return Err("timeout");
        }
        self.live = self.change != Change::LostController(self.issued);
        if !self.attached() {
            return Err("completion");
        }
        let len = match stage {
            Stage::Command(data) => data.len(),
            Stage::Input(dst) => {
                self.copied += 1;
                dst.fill(0x5a);
                dst.len()
            }
        };
        Ok(len - usize::from(self.change == Change::Short(self.issued)))
    }

    fn failed(&self) -> bool {
        !self.live
    }

    fn attached(&self) -> bool {
        let n = self.reads.get() + 1;
        self.reads.set(n);
        !matches!(self.change, Change::Sample(at) if n >= at)
    }
}

fn read(bus: &mut Model, work: &mut u8, baseline: bool) -> Result<()> {
    let mut data = [0; 512];
    let mut status = [0; 13];
    let mut callback = || *work += 1;
    for (step, expected) in [
        (Stage::Command(&[0; 31]), 31),
        (Stage::Input(&mut data), 512),
        (Stage::Input(&mut status), 13),
    ] {
        let run: Option<&mut dyn FnMut()> = if expected == 512 {
            Some(&mut callback)
        } else {
            None
        };
        let done = if baseline {
            if !bus.attached() {
                return Err("before");
            }
            let count = bus.guarded(step, run)?;
            if bus.failed() || !bus.attached() {
                return Err("after");
            }
            count
        } else {
            complete(bus, step, run)?
        };
        if done != expected {
            return Err("short");
        }
    }
    assert_eq!(data, [0x5a; 512]);
    assert_eq!(status, [0x5a; 13]);
    Ok(())
}

#[test]
fn three_stages_count_real_boundaries_without_carrying_a_sample() {
    for (baseline, reads) in [(true, 12), (false, 8)] {
        let mut bus = Model::new(Change::Never);
        let mut work = 0;
        read(&mut bus, &mut work, baseline).unwrap();
        assert_eq!(
            (bus.reads.get(), bus.issued, bus.copied, work),
            (reads, 3, 2, 1)
        );
    }
}

#[test]
fn changing_connection_between_any_two_checks_prevents_admission() {
    // Before/after CBW, before/after data and copy, before/after status and copy.
    for (at, issued, copied) in [
        (1, 0, 0),
        (2, 1, 0),
        (3, 1, 0),
        (4, 2, 0),
        (5, 2, 1),
        (6, 2, 1),
        (7, 3, 1),
        (8, 3, 2),
    ] {
        let mut bus = Model::new(Change::Sample(at));
        let mut work = 0;
        assert!(read(&mut bus, &mut work, false).is_err());
        assert_eq!(
            (bus.reads.get(), bus.issued, bus.copied),
            (at, issued, copied)
        );
        assert_eq!(work, u8::from(issued >= 2));
    }
}

#[test]
fn short_timeout_or_controller_loss_never_runs_the_next_stage() {
    for stage in 1..=3 {
        for change in [
            Change::Short(stage),
            Change::Timeout(stage),
            Change::LostController(stage),
        ] {
            let mut bus = Model::new(change);
            let mut work = 0;
            assert!(read(&mut bus, &mut work, false).is_err(), "{change:?}");
            assert_eq!(bus.issued, stage);
            assert_eq!(work, u8::from(stage >= 2));
        }
    }
}

#[cfg(feature = "desktop-usb-pair-port")]
mod paired;
