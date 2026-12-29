//! Only one protected disk may ever be opened. Count completed commands
//! on that disk, then reconcile with the *file's* independently measured
//! interval. Any extra reads make the attribution ambiguous.
use core::fmt;
use orbita_hw::usb_storage::ReadStages;
use spin::Mutex;

#[derive(Clone, Copy)]
pub(crate) struct Sample {
    totals: [u64; 6],
    invalid: u64,
}

const EMPTY: Sample = Sample {
    totals: [0; 6],
    invalid: 0,
};
static TOTAL: Mutex<Sample> = Mutex::new(EMPTY);

pub(super) fn note(stages: ReadStages) {
    TOTAL.lock().add(stages);
}

pub(crate) fn sample() -> Sample {
    *TOTAL.lock()
}

impl Sample {
    fn add(&mut self, stages: ReadStages) {
        let Some([send, data, status]) = stages.elapsed else {
            self.invalid = self.invalid.saturating_add(1);
            return;
        };
        let parts = [
            1,
            stages.bytes as u64,
            u64::from(stages.staged),
            send,
            data,
            status,
        ];
        for (slot, n) in self.totals.iter_mut().zip(parts) {
            *slot = slot.saturating_add(n);
        }
    }

    pub(crate) fn since(mut self, start: Self, commands: u64, sectors: u64, wait_ns: u64) -> Option<Self> {
        if self.invalid == u64::MAX || self.invalid != start.invalid {
            return None;
        }
        for (slot, n) in self.totals.iter_mut().zip(start.totals) {
            if *slot == u64::MAX {
                return None;
            }
            *slot = slot.checked_sub(n)?;
        }
        let [calls, bytes, copies, send, data, status] = self.totals;
        (calls > 0
            && calls == commands
            && bytes == sectors.checked_mul(512)?
            && copies
                == if cfg!(feature = "desktop-usb-csw") {
                    calls
                } else {
                    0
                }
            && send.checked_add(data)?.checked_add(status)? <= wait_ns)
            .then_some(self)
    }
}

impl fmt::Display for Sample {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [commands, bytes, copies, cbw, data, csw] = self.totals;
        let mode = u8::from(cfg!(feature = "desktop-usb-csw"));
        write!(
            f,
            "mode={mode} commands={commands} bytes={bytes} copies={copies} "
        )?;
        write!(f, "cbw_ns={cbw} data_ns={data} csw_ns={csw}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command() -> ReadStages {
        ReadStages {
            bytes: 65536,
            staged: cfg!(feature = "desktop-usb-csw"),
            elapsed: Some([4, 5, 6]),
        }
    }

    #[test]
    fn excludes_setup_and_refuses_unattributed_traffic_or_clock_errors() {
        let mut s = EMPTY;
        s.add(ReadStages {
            elapsed: None,
            ..command()
        });
        s.add(command());
        let before = s;
        s.add(command());
        let good = s.since(before, 1, 128, 15).unwrap();
        assert_eq!(good.totals, [1, 65536, u64::from(command().staged), 4, 5, 6]);
        assert!(s.since(before, 1, 127, 15).is_none());
        assert!(s.since(before, 1, 128, 14).is_none());
        assert!(s.since(before, 2, 128, 15).is_none());
        assert!(before.since(s, 1, 128, 15).is_none());
        s.add(command());
        assert!(s.since(before, 1, 128, 45).is_none());
        s.add(ReadStages {
            elapsed: None,
            ..command()
        });
        assert!(s.since(before, 2, 256, 45).is_none());
    }

    #[test]
    fn never_presents_a_mixed_or_saturated_series() {
        let mut s = EMPTY;
        s.add(ReadStages {
            staged: !command().staged,
            ..command()
        });
        assert!(s.since(EMPTY, 1, 128, 20).is_none());
        let mut s = EMPTY;
        s.totals[3] = u64::MAX - 1;
        let start = s;
        s.add(command());
        assert!(s.since(start, 1, 128, 20).is_none());
    }
}
