//! Bounded, polling PCM transport shared by the phone and its host tests.
//!
//! The device owns a token until the used-ring entry has been reclaimed.
//! A full queue never pulls samples from the UI mixer. Neither temporary
//! back-pressure nor out-of-order completion can spin in the frame loop.

/// Signed, little-endian stereo, always at the mixer's native rate.
pub const RATE: usize = 48_000;
/// Each transfer represents one twenty-millisecond period.
pub const SAMPLES: usize = RATE / 50 * 2;
/// Wire length excluding the VirtIO stream identifier and response.
pub const BYTES: usize = SAMPLES * core::mem::size_of::<i16>();
/// Maximum submitted playback data, including the period being consumed.
pub const DEPTH: usize = 6;
/// A non-responding output must not disable input or frame rendering.
const STALL_MS: u64 = 2_000;

/// Driver result for one outstanding period.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Reception {
    /// The matching descriptor chain was reclaimed.
    Done,
    /// There are no completions yet.
    Pending,
    /// A different completion is at the head of the used ring.
    Other,
}

/// A permanent transport error. Do not submit further periods to this sink.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Fault {
    /// A DMA or device command failed.
    Device,
    /// The driver returned a duplicate or unowned descriptor.
    Token,
    /// An individual period was never acknowledged.
    Timeout,
}

/// Device interface for one output stream.
pub trait Sink {
    /// Check only the current used-ring head. Never wait for it to move.
    fn reclaim(&mut self, token: u16) -> Result<Reception, Fault>;
    /// Submit an owned copy. The caller reuses the source after this returns.
    fn submit(&mut self, frames: &[u8; BYTES]) -> Result<u16, Fault>;
}

#[derive(Default, Clone, Copy)]
struct Period {
    token: u16,
    submitted: u64,
}

/// Transfers owned by the device, bounded independently of the input file.
#[derive(Default)]
pub struct Queue {
    periods: [Period; DEPTH],
    count: usize,
}

impl Queue {
    /// Number of outstanding descriptors.
    pub fn pending(&self) -> usize {
        self.count
    }

    fn take(&mut self, sink: &mut impl Sink) -> Result<bool, Fault> {
        for i in 0..self.count {
            match sink.reclaim(self.periods[i].token)? {
                Reception::Pending => return Ok(false),
                Reception::Other => continue,
                Reception::Done => {
                    self.periods.copy_within(i + 1..self.count, i);
                    self.count -= 1;
                    return Ok(true);
                }
            }
        }
        Err(Fault::Token)
    }

    /// Retire finished periods first. Fill only the resulting free slots.
    /// The mixer returns false on silence with no active producer. The
    /// return value counts acknowledgements made during this call.
    pub fn pump(
        &mut self,
        now_ms: u64,
        sink: &mut impl Sink,
        mut render: impl FnMut(&mut [i16; SAMPLES]) -> bool,
    ) -> Result<usize, Fault> {
        let before = self.count;
        while self.count > 0 && self.take(sink)? {}
        if self.periods[..self.count]
            .iter()
            .any(|p| now_ms.saturating_sub(p.submitted) >= STALL_MS)
        {
            return Err(Fault::Timeout);
        }
        let completed = before - self.count;
        if self.count < DEPTH {
            let mut samples = [0i16; SAMPLES];
            let mut bytes = [0u8; BYTES];
            while self.count < DEPTH && render(&mut samples) {
                for (s, dst) in samples.iter().zip(bytes.chunks_exact_mut(2)) {
                    dst.copy_from_slice(&s.to_le_bytes());
                }
                let token = sink.submit(&bytes)?;
                if self.periods[..self.count].iter().any(|p| p.token == token) {
                    return Err(Fault::Token);
                }
                self.periods[self.count] = Period {
                    token,
                    submitted: now_ms,
                };
                self.count += 1;
            }
        }
        Ok(completed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[derive(Default)]
    struct Output {
        issued: u16,
        done: VecDeque<u16>,
        first: [u8; 4],
        failed: bool,
    }

    impl Sink for Output {
        fn reclaim(&mut self, token: u16) -> Result<Reception, Fault> {
            if self.failed {
                return Err(Fault::Device);
            }
            match self.done.front() {
                None => Ok(Reception::Pending),
                Some(t) if *t != token => Ok(Reception::Other),
                Some(_) => {
                    self.done.pop_front();
                    Ok(Reception::Done)
                }
            }
        }

        fn submit(&mut self, frames: &[u8; BYTES]) -> Result<u16, Fault> {
            self.issued += 1;
            self.first.copy_from_slice(&frames[..4]);
            Ok(self.issued)
        }
    }

    #[test]
    fn busy_sink_never_consumes_ahead_of_the_bounded_window() {
        let mut queue = Queue::default();
        let mut output = Output::default();
        assert_eq!(queue.pump(0, &mut output, |_| false), Ok(0));
        assert_eq!(queue.pending(), 0);
        let mut pulls = 0;
        assert_eq!(
            queue.pump(50, &mut output, |samples| {
                pulls += 1;
                // Byte-order sentinels. This test has no audio device.
                samples[0] = 0x1234;
                samples[1] = -2;
                true
            }),
            Ok(0)
        );
        assert_eq!(output.first, [0x34, 0x12, 0xfe, 0xff]);
        assert_eq!(queue.pending(), DEPTH);
        assert_eq!(pulls, DEPTH);
        assert_eq!(queue.pump(80, &mut output, |_| panic!()), Ok(0));
        output.done.extend([4, 2, 3]);
        assert_eq!(queue.pump(90, &mut output, |_| false), Ok(3));
        assert_eq!(queue.pending(), DEPTH - 3);
        output.done.extend([1, 6, 5]);
        assert_eq!(queue.pump(5_000, &mut output, |_| false), Ok(3));
        assert_eq!(queue.pending(), 0);
    }

    #[test]
    fn stale_period_is_detected_even_if_later_transfers_complete() {
        let mut queue = Queue::default();
        let mut output = Output::default();
        queue.pump(10, &mut output, |_| true).unwrap();
        output.done.extend([3, 5, 6]);
        queue
            .pump(10 + STALL_MS - 1, &mut output, |_| true)
            .unwrap();
        output.done.push_back(7);
        assert_eq!(
            queue.pump(10 + STALL_MS, &mut output, |_| panic!()),
            Err(Fault::Timeout)
        );
    }

    #[test]
    fn duplicate_unowned_and_failed_tokens_are_terminal() {
        let mut queue = Queue::default();
        let mut output = Output::default();
        queue.pump(0, &mut output, |_| true).unwrap();
        output.done.push_back(99);
        assert_eq!(queue.pump(1, &mut output, |_| panic!()), Err(Fault::Token));
        output.failed = true;
        assert_eq!(queue.pump(1, &mut output, |_| panic!()), Err(Fault::Device));
        let mut queue = Queue::default();
        let mut output = Output::default();
        queue.pump(0, &mut output, |_| true).unwrap();
        output.done.push_back(2);
        output.issued = 0;
        assert_eq!(queue.pump(1, &mut output, |_| true), Err(Fault::Token));
    }
}
