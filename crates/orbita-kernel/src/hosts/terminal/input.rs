//! Disposable terminal test only. Capture a bounded stdout candidate and
//! compare it with public fixture digests after recording terminal readiness.
//! No stdout bytes, hashes or command text enter the diagnostic queue.
use super::ResultRecord;
use core::{cell::Cell, fmt};
use sha2::{Digest, Sha256};

const RECEIPTS: [[u8; 32]; 3] = [
    [
        0xc2, 0xec, 0x9e, 0x19, 0x7e, 0x6b, 0x0f, 0x85, 0xc4, 0x0d, 0xce, 0xde, 0x40, 0x18, 0xac,
        0x1b, 0xc9, 0x1f, 0x9c, 0x90, 0x23, 0x5d, 0x12, 0x5e, 0xcc, 0xbe, 0xa6, 0x0a, 0x83, 0x87,
        0x9e, 0xe2,
    ],
    [
        0x1c, 0xd7, 0x61, 0x2d, 0x23, 0xe2, 0x47, 0x64, 0x11, 0x15, 0x94, 0xc0, 0x2e, 0x2a, 0x3b,
        0xfc, 0x20, 0xb3, 0xf6, 0x99, 0xd7, 0x12, 0xee, 0x4a, 0x07, 0xee, 0x0c, 0x58, 0xd1, 0x95,
        0xbb, 0xbf,
    ],
    [
        0xc9, 0xd0, 0x38, 0x27, 0x7f, 0xde, 0xf9, 0x6a, 0x4d, 0xd6, 0x8d, 0xa2, 0xbe, 0x2f, 0x7f,
        0xcf, 0xf4, 0x79, 0x69, 0x2e, 0x30, 0xe9, 0xb1, 0x6a, 0xa4, 0xfb, 0x6f, 0x2f, 0x4f, 0x17,
        0x5e, 0x50,
    ],
];

pub(super) struct Output {
    data: [u8; 21],
    len: usize,
}

impl Output {
    pub(super) fn new(status: i32, stdout: &[u8], stderr: &[u8]) -> Option<Self> {
        let len = stdout.len();
        if status != 0 || !stderr.is_empty() || !matches!(len, 12 | 14 | 21) {
            return None;
        }
        let mut data = [0; 21];
        data[..len].copy_from_slice(stdout);
        Some(Self { data, len })
    }

    pub(super) fn receipt(self) -> Option<u8> {
        let digest: [u8; 32] = Sha256::digest(&self.data[..self.len]).into();
        RECEIPTS
            .iter()
            .position(|d| *d == digest)
            .map(|i| i as u8 + 1)
    }
}

fn micros(time: f64) -> u64 {
    (time * 1_000_000.) as u64
}

#[derive(Clone, Copy)]
struct Input {
    poll: f64,
    enter: f64,
    frame: f64,
}

#[derive(Clone, Copy)]
struct Completed {
    input: Input,
    begin: u64,
    ready: u64,
    sample: u8,
}

/// Only the foreground GUI thread owns the probe. A prior AP frame can
/// complete later than the terminal; never attribute it to this command.
#[derive(Default)]
pub(crate) struct InputProbe {
    input: Cell<Option<Input>>,
    pending: Cell<Option<Completed>>,
}

impl InputProbe {
    pub(crate) fn record(&self, press: Option<(f64, f64)>, frame: f64) {
        self.input.set(press.and_then(|(poll, enter)| {
            (poll > 0. && poll <= enter && enter <= frame && frame.is_finite()).then_some(Input {
                poll,
                enter,
                frame,
            })
        }));
    }

    pub(crate) fn completed(&self, record: &ResultRecord) {
        let Some(input) = self.input.take() else {
            return;
        };
        let Some(sample) = record.sample else { return };
        if record.commands == 1
            && record.status == 0
            && micros(input.frame) <= record.begin
            && record.begin <= record.returned
            && record.returned <= record.ready
        {
            self.pending.set(Some(Completed {
                input,
                begin: record.begin,
                ready: record.ready,
                sample,
            }));
        }
    }

    pub(crate) fn presented(&self, frame: f64, end: f64) -> Option<impl fmt::Display> {
        let command = self.pending.get()?;
        if frame < command.input.frame {
            return None;
        }
        self.pending.set(None);
        // A coalesced or replaced frame has a different start timestamp.
        // Do not report a later unrelated animation as terminal output.
        if frame.to_bits() != command.input.frame.to_bits()
            || !end.is_finite()
            || end < frame
            || micros(end) < command.ready
        {
            return None;
        }
        Some(Presentation {
            command,
            submitted: micros(end),
        })
    }
}

struct Presentation {
    command: Completed,
    submitted: u64,
}

impl fmt::Display for Presentation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Completed {
            input,
            begin,
            ready,
            sample,
        } = self.command;
        write!(
            f,
            "terminal-input: poll_us={} enter_us={} frame_us={} begin_us={begin} ready_us={ready} submitted_us={} sample={sample}",
            micros(input.poll),
            micros(input.enter),
            micros(input.frame),
            self.submitted,
        )
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::format;

    fn term() -> ResultRecord {
        let mut line = super::super::TerminalTiming::default();
        line.arm(1300);
        let begin = line.claim().unwrap();
        line.completed(begin);
        line.sample(0, b"Orbita copy\n", b"");
        assert!(line.finish(begin, 1900));
        line.take(0, || 2000).unwrap()
    }

    #[test]
    fn only_three_exact_streams_have_public_receipts() {
        let inputs: [&[u8]; 3] = [
            b"Orbita copy\n",
            b"2338217840 12 sample\n",
            b"1 2 12 sample\n",
        ];
        for (i, &input) in inputs.iter().enumerate() {
            assert_eq!(
                Output::new(0, input, b"").unwrap().receipt(),
                Some(i as u8 + 1)
            );
            for j in 0..input.len() {
                let mut wrong = input.to_vec();
                wrong[j] ^= 1;
                assert_eq!(Output::new(0, &wrong, b"").unwrap().receipt(), None);
            }
            assert!(Output::new(1, input, b"").is_none());
            assert!(Output::new(0, input, b"stderr").is_none());
        }
        assert!(Output::new(0, &[0; 22], b"").is_none());
    }

    #[test]
    fn only_a_new_matching_frame_may_report_after_consumption() {
        let probe = InputProbe::default();
        let clock = || probe.record(Some((0.001, 0.0011)), 0.0012);
        clock();
        let output = term();
        probe.completed(&output);
        assert!(probe.presented(0.0009, 0.0023).is_none());
        let shown = probe.presented(0.0012, 0.003).unwrap();
        assert_eq!(
            format!("{shown}"),
            "terminal-input: poll_us=1000 enter_us=1100 frame_us=1200 begin_us=1300 ready_us=2000 submitted_us=3000 sample=1"
        );
        assert!(probe.presented(0.0012, 0.004).is_none());
        probe.completed(&output);
        assert!(probe.presented(0.0012, 0.004).is_none());
        clock();
        probe.completed(&output);
        assert!(probe.presented(0.0015, 0.003).is_none());
        assert!(probe.presented(0.0012, 0.003).is_none());
    }

    #[test]
    fn no_stamp_for_a_failed_mixed_missing_or_unrelated_line() {
        let probe = InputProbe::default();
        for i in 0..8 {
            let mut record = term();
            let mut press = Some((0.001, 0.0011));
            match i {
                0 => record.status = 1,
                1 => record.sample = None,
                2 => record.commands = 2,
                3 => record.begin = 1000,
                4 => record.returned = 2200,
                5 => press = None,
                6 => press = Some((0.0011, 0.001)),
                _ => press = Some((0.001, f64::NAN)),
            }
            probe.record(press, 0.0012);
            probe.completed(&record);
            assert!(probe.presented(0.0012, 0.003).is_none());
        }
    }
}
