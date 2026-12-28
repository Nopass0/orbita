//! Test-kit timing for one foreground reader. The header, final checks and
//! worker CPU time are outside these synchronous body transfer intervals.
#[cfg(feature = "test-paired-buffer")]
use alloc::vec::Vec;
use core::fmt;

#[derive(Default)]
pub(crate) struct Transfers {
    pub commands: usize,
    pub paired: usize,
    pub quads: usize,
    pub bytes: usize,
    requests: usize,
    work_calls: usize,
    pub first: u64,
    pub last: u64,
    stream: u64,
    work: u64,
    receive: u64,
}

impl Transfers {
    // A leased pair has exactly one complete transfer and one consuming
    // receive. Time the actual append, never a placeholder notification.
    #[cfg(feature = "test-paired-buffer")]
    pub(crate) fn measure_pair(
        &mut self,
        now: impl Fn() -> u64,
        work: &mut dyn FnMut(),
        receive: &mut dyn FnMut(&mut Vec<u16>) -> bool,
        stream: impl FnOnce(&mut dyn FnMut(), &mut dyn FnMut(&mut Vec<u16>) -> bool) -> bool,
    ) -> bool {
        let start = now();
        if self.requests == 0 {
            self.first = start;
        }
        self.requests += 1;
        let ok = stream(
            &mut || {
                let began = now();
                work();
                self.work += now().saturating_sub(began);
                self.work_calls += 1;
            },
            &mut |words| {
                let bytes = size_of_val(words.as_slice());
                let began = now();
                let accepted = receive(words);
                self.receive += now().saturating_sub(began);
                self.commands += 1;
                self.paired += usize::from(bytes == 512 << 10);
                self.bytes += bytes;
                accepted
            },
        );
        self.last = now();
        self.stream += self.last.saturating_sub(start);
        ok
    }

    // One request may be split into several commands. Count work invocations
    // even when no preceding block is ready. A skipped callback costs zero.
    pub(crate) fn measure(
        &mut self,
        now: impl Fn() -> u64,
        work: &mut dyn FnMut(),
        receive: &mut dyn FnMut(&[u8]) -> bool,
        stream: impl FnOnce(&mut dyn FnMut(), &mut dyn FnMut(&[u8]) -> bool) -> bool,
    ) -> bool {
        let start = now();
        if self.requests == 0 {
            self.first = start;
        }
        self.requests += 1;
        let ok = stream(
            &mut || {
                let began = now();
                work();
                self.work += now().saturating_sub(began);
                self.work_calls += 1;
            },
            &mut |chunk| {
                let began = now();
                let accepted = receive(chunk);
                self.receive += now().saturating_sub(began);
                self.commands += 1;
                self.paired += usize::from(chunk.len() == 512 << 10);
                self.quads += usize::from(chunk.len() == 1 << 20);
                self.bytes += chunk.len();
                accepted
            },
        );
        self.last = now();
        self.stream += self.last.saturating_sub(start);
        ok
    }
}

impl fmt::Display for Transfers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // DMA can proceed during work. The remainder includes locking,
        // command submission, polling and status checks, not device latency.
        let transport = self
            .stream
            .saturating_sub(self.work)
            .saturating_sub(self.receive);
        write!(
            f,
            "requests={} work_calls={} receive_calls={} elapsed={} stream={} work={} receive={} transport={}",
            self.requests,
            self.work_calls,
            self.commands,
            self.last.saturating_sub(self.first),
            self.stream,
            self.work,
            self.receive,
            transport
        )
    }
}

#[cfg(test)]
mod tests {
    extern crate alloc;
    use super::Transfers;
    use alloc::format;
    use core::cell::Cell;

    #[cfg(feature = "test-paired-buffer")]
    #[test]
    fn owned_and_borrowed_receives_share_the_same_clock_and_byte_accounting() {
        let clock = Cell::new(10_u64);
        let now = || clock.get();
        let advance = |us| clock.set(now() + us);
        let mut body = Transfers::default();
        let mut pair = alloc::vec![0; 256 << 10];
        let origin = pair.as_ptr();
        assert!(body.measure_pair(now, &mut || advance(5), &mut |words| {
            assert_eq!(words.as_ptr(), origin);
            advance(3);
            true
        }, |work, receive| {
            work();
            advance(2);
            receive(&mut pair)
        }));
        advance(11);
        assert!(body.measure(now, &mut || advance(4), &mut |_| {
            advance(2);
            true
        }, |work, receive| {
            work();
            receive(&[0; 512])
        }));
        assert_eq!((body.commands, body.paired, body.bytes), (2, 1, (512 << 10) + 512));
        assert_eq!((body.first, body.last, body.stream, body.work, body.receive), (10, 37, 16, 9, 5));
        assert!(!body.measure_pair(now, &mut || panic!("no work"),
            &mut |_| panic!("invalid delivery"), |_, _| false));
        assert_eq!(body.commands, 2);
    }

    #[test]
    fn split_commands_count_each_copy_and_exclude_gaps_from_stream_time() {
        static PIECE: [u8; 64 << 10] = [0; 64 << 10];
        static PAIR: [u8; 512 << 10] = [0; 512 << 10];
        let mut body = Transfers::default();
        let clock = Cell::new(0_u64);
        let now = || clock.get();
        let advance = |us| clock.set(now() + us);
        let mut sink = |_: &[u8]| {
            advance(5);
            true
        };
        assert!(
            body.measure(now, &mut || advance(3), &mut sink, |work, receive| {
                advance(4);
                work();
                advance(2);
                assert!(receive(&PIECE));
                advance(1);
                receive(&PIECE)
            })
        );
        advance(13);
        assert!(
            body.measure(now, &mut || panic!(), &mut sink, |_, receive| {
                advance(3);
                receive(&PAIR)
            })
        );
        assert_eq!((body.commands, body.paired, body.bytes), (3, 1, 640 << 10));
        assert_eq!(
            format!("{body}"),
            "requests=2 work_calls=1 receive_calls=3 elapsed=41 stream=28 work=3 receive=15 transport=10"
        );
    }

    #[test]
    fn one_mebibyte_is_one_command_and_never_counted_as_two_pairs() {
        static QUAD: [u8; 1 << 20] = [0; 1 << 20];
        let mut body = Transfers::default();
        assert!(body.measure(|| 0, &mut || {}, &mut |_| true, |work, receive| {
            work();
            receive(&QUAD)
        }));
        assert_eq!((body.commands, body.quads, body.paired, body.bytes), (1, 1, 0, 1 << 20));
    }

    #[test]
    fn receiver_rejection_and_device_failure_propagate_without_retry() {
        for accept in [true, false] {
            let mut body = Transfers::default();
            let mut calls = 0;
            let mut sink = |_: &[u8]| {
                calls += 1;
                accept
            };
            assert!(!body.measure(
                || 7,
                &mut || {},
                &mut sink,
                |work, receive| {
                    work();
                    assert_eq!(receive(&[0; 512]), accept);
                    false
                }
            ));
            assert_eq!((body.requests, body.work_calls, calls), (1, 1, 1));
        }
    }
}
