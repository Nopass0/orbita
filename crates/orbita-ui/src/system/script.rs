//! One private, nonblocking exchange per browser document. Owned buffers
//! cross the two endpoints. Neither ever stores a borrowed user pointer.
use super::{V8_LARGE_REQUEST_LIMIT, V8_REPLY_LIMIT, V8_REQUEST_LIMIT};
use alloc::vec::Vec;
use core::task::Poll;

mod startup;
#[cfg(feature = "web-timing")]
pub use startup::WireTrace;

/// Check physical and heap reserves before allocating a private process.
pub fn worker_capacity(frames: u64, heap_bytes: usize) -> bool {
    orbita_compat::native::ScriptMemory::default()
        .admit(frames, heap_bytes)
        .is_some()
}

/// Check the origin independently of the specific executable's memory budget.
pub fn browser_address(url: &str) -> bool {
    orbita_web::Address::parse(url).is_some()
}

/// Only a web document with enough capacity may start a regular page worker.
pub fn browser_candidate(url: &str, frames: u64, heap_bytes: usize) -> bool {
    worker_capacity(frames, heap_bytes) && browser_address(url)
}

enum State {
    Idle,
    Ready(Vec<u8>),
    Running,
    Reply(Vec<u8>),
    Closed,
}

/// A single in-flight request. Use a monotonic millisecond clock at both ends.
pub struct Exchange {
    request_limit: usize,
    state: State,
    deadline: Option<u64>,
    startup_until: Option<u64>,
    fragment: Option<startup::Fragment>,
    inspect: bool,
    pausing: bool,
    parked_at: Option<u64>,
}

// The first batch can suspend for browser callbacks before the framework
// has started. Bound that entire batch to a single nonrenewable deadline.
const BOOT_MS: u64 = 120_000;
const STEP_MS: u64 = 10_000;

impl Exchange {
    /// Open a new channel, including a limit on startup with no messages.
    pub fn new(now: u64) -> Self {
        Self {
            request_limit: V8_REQUEST_LIMIT,
            state: State::Idle,
            deadline: Some(now.saturating_add(BOOT_MS)),
            startup_until: Some(now.saturating_add(BOOT_MS)),
            fragment: None,
            inspect: false,
            pausing: false,
            parked_at: None,
        }
    }

    /// Use only for a separately admitted native document. The normal
    /// channel retains its old limit even when both workers are present.
    pub fn large_document(now: u64) -> Self {
        Self { request_limit: V8_LARGE_REQUEST_LIMIT, ..Self::new(now) }
    }

    /// Cancel and discard any outstanding request or reply.
    pub fn close(&mut self) {
        self.state = State::Closed;
        self.deadline = None;
    }

    /// The worker can be reaped, even if its last call was a parked read.
    pub fn closed(&mut self, now: u64) -> bool {
        if self.deadline.is_some_and(|end| now >= end) {
            self.close();
        }
        matches!(self.state, State::Closed)
    }

    /// Enqueue exactly one request. A failed send closes this document.
    pub fn send(&mut self, packet: Vec<u8>, now: u64) -> bool {
        if self.closed(now)
            || !matches!(self.state, State::Idle)
            || !(1..=self.request_limit).contains(&packet.len())
        {
            self.close();
            return false;
        }
        if let Some(frame) = &mut self.fragment {
            if !frame.advance(&packet) {
                self.close();
                return false;
            }
        } else if self.startup_until.is_some() {
            self.fragment = startup::Fragment::first(&packet);
        }
        if let Some(parked) = self.parked_at.take()
            && let Some(end) = &mut self.startup_until
        {
            *end = end.saturating_add(now.saturating_sub(parked));
        }
        self.pausing = false;
        if packet.starts_with(b"OBV1") && packet.get(8) == Some(&1) {
            self.inspect = packet.get(9).is_some_and(|byte| byte & 0x80 != 0);
        }
        self.deadline = Some(self.startup_until.unwrap_or_else(|| now.saturating_add(STEP_MS)));
        self.state = State::Ready(packet);
        true
    }

    /// The caller may wake a parked read when data arrives or at shutdown.
    pub fn ready(&mut self, now: u64) -> bool {
        self.closed(now) || matches!(self.state, State::Ready(_))
    }

    /// Wake the owner only when the reply is complete or the channel has
    /// closed. Looking for a wakeup must not consume any bytes.
    pub fn readable(&mut self, now: u64) -> bool {
        self.closed(now) || matches!(self.state, State::Reply(_))
    }

    /// Returns a request once. A pending result asks the scheduler to park.
    pub fn request(&mut self, capacity: usize, now: u64) -> Poll<Option<Vec<u8>>> {
        if self.closed(now) || !(1..=self.request_limit).contains(&capacity) {
            self.close();
            return Poll::Ready(None);
        }
        match &self.state {
            State::Idle | State::Reply(_) => {
                // Only an actually parked read can suspend the cold budget.
                // A reply followed by a spin still hits the short watchdog.
                if self.pausing {
                    self.parked_at.get_or_insert(now);
                    self.deadline = None;
                } else {
                    self.deadline = self.startup_until;
                }
                Poll::Pending
            }
            State::Ready(packet) if packet.len() <= capacity => {
                let State::Ready(bytes) = core::mem::replace(&mut self.state, State::Running)
                else {
                    unreachable!()
                };
                Poll::Ready(Some(bytes))
            }
            _ => {
                self.close();
                Poll::Ready(None)
            }
        }
    }

    /// Match a response only to the outstanding request. A parked worker
    /// may sleep indefinitely between user actions after the initial reply.
    pub fn reply(&mut self, bytes: &[u8], now: u64) -> bool {
        if self.closed(now)
            || !matches!(self.state, State::Running)
            || !(1..=V8_REPLY_LIMIT).contains(&bytes.len())
        {
            self.close();
            return false;
        }
        let intermediate = if let Some(frame) = &mut self.fragment {
            let Some(more) = frame.reply(bytes) else {
                self.close();
                return false;
            };
            more
        } else {
            bytes.starts_with(b"OBV1") && matches!(bytes.get(8), Some(16..=22))
        };
        let mut result = Vec::new();
        if result.try_reserve_exact(bytes.len()).is_err() {
            self.close();
            return false;
        }
        result.extend_from_slice(bytes);
        self.state = State::Reply(result);
        // A worker must return to a parked read after replying. Never
        // leave a running user context with no deadline.
        // Callbacks and non-final DONEs spend the same cold deadline. Only
        // a real inspector stop can suspend it, and only on a parked read.
        self.pausing = self.inspect && bytes.starts_with(b"OBV1") && bytes.get(8) == Some(&22);
        if !intermediate {
            self.startup_until = None;
            self.fragment = None;
        }
        let spin = now.saturating_add(STEP_MS);
        self.deadline = Some(self.startup_until.map_or(spin, |end| end.min(spin)));
        true
    }

    /// Return the sequence of the current short URL or CSS request.
    /// Peeking neither consumes the packet nor changes its cold deadline.
    /// The normal receiver must still validate and handle the whole packet.
    #[cfg(feature = "v8-callbacks")]
    pub fn short_callback_sequence(&self) -> Option<u32> {
        let State::Reply(bytes) = &self.state else { return None };
        if !(9..=1033).contains(&bytes.len()) || !bytes.starts_with(b"OBV1")
            || !matches!(bytes[8], 16 | 17)
        {
            return None;
        }
        let sequence = u32::from_le_bytes(bytes[4..8].try_into().ok()?);
        (sequence != 0).then_some(sequence)
    }

    /// Browser-side poll. None indicates a terminal error, never a replay.
    pub fn receive(&mut self, now: u64) -> Poll<Option<Vec<u8>>> {
        if self.closed(now) {
            return Poll::Ready(None);
        }
        if !matches!(self.state, State::Reply(_)) {
            return Poll::Pending;
        }
        let State::Reply(bytes) = core::mem::replace(&mut self.state, State::Idle) else {
            unreachable!()
        };
        Poll::Ready(Some(bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[cfg(feature = "v8-callbacks")]
    #[test]
    fn an_idle_callback_hint_only_describes_the_live_bounded_reply() {
        for (kind, n, seq, expected) in [
            (16, 9, 7u32, Some(7)), (17, 1033, 9, Some(9)),
            (16, 1034, 3, None), (18, 10, 3, None), (19, 9, 3, None),
            (22, 9, 3, None), (16, 9, 0, None), (17, 8, 11, None),
        ] {
            let mut c = Exchange::new(0);
            assert!(c.send(vec![1], 1));
            assert_eq!(c.short_callback_sequence(), None);
            assert_eq!(c.request(32, 2), Poll::Ready(Some(vec![1])));
            let mut bytes = Vec::from(*b"OBV1");
            bytes.extend(seq.to_le_bytes());
            bytes.push(kind);
            bytes.resize(n, 0);
            assert!(c.reply(&bytes, 3));
            let deadline = c.deadline;
            assert_eq!(c.short_callback_sequence(), expected);
            assert_eq!(c.short_callback_sequence(), expected);
            assert_eq!(c.deadline, deadline);
            assert_eq!(c.receive(4), Poll::Ready(Some(bytes)));
            assert_eq!(c.short_callback_sequence(), None);
            c.close();
            assert_eq!(c.short_callback_sequence(), None);
        }
    }

    #[test]
    fn a_parked_sender_only_wakes_for_a_reply_cancellation_or_expiry() {
        let mut channel = Exchange::new(0);
        assert!(channel.send(vec![1], 1));
        assert!(!channel.readable(2));
        assert_eq!(channel.request(1, 3), Poll::Ready(Some(vec![1])));
        assert!(!channel.readable(4));
        assert!(channel.reply(&[5], 5));
        assert!(channel.readable(6) && channel.readable(7));
        assert_eq!(channel.receive(8), Poll::Ready(Some(vec![5])));
        assert!(!channel.readable(9));
        assert!(channel.send(vec![2], 10));
        assert!(channel.readable(10 + STEP_MS));
        assert_eq!(channel.receive(10 + STEP_MS), Poll::Ready(None));
        let mut cancelled = Exchange::new(10);
        cancelled.close();
        assert!(cancelled.readable(11));
    }

    #[test]
    fn browser_process_requires_a_web_origin_and_memory_headroom() {
        for url in ["https://example.org/news?q=1", "http://localhost:8080/app", "https://пример.рф/"] {
            assert!(browser_candidate(url, 131072, 48 << 20), "{url}");
            assert!(!browser_candidate(url, 131071, 256 << 20));
            assert!(!browser_candidate(url, 262144, 47 << 20));
        }
        for url in ["about:blank", "orbita://settings", "file:///home/note", "data:text/html,hello",
                    "https://user:password@example.org/", "https://example.org:0/"] {
            assert!(!browser_candidate(url, u64::MAX, usize::MAX), "{url}");
        }
    }

    #[test]
    fn waiting_never_touches_a_different_document_or_replays() {
        let mut one = Exchange::new(0);
        let mut two = Exchange::new(0);
        assert_eq!(one.request(64, 3), Poll::Pending);
        assert!(one.send(vec![42], 6));
        assert_eq!(one.request(64, 9), Poll::Ready(Some(vec![42])));
        assert!(!two.ready(9));
        assert_eq!(two.receive(9), Poll::Pending);
        assert!(one.reply(&[5], 10));
        assert_eq!(one.request(64, 11), Poll::Pending);
        assert_eq!(one.receive(12), Poll::Ready(Some(vec![5])));
        assert_eq!(one.receive(13), Poll::Pending);
        assert!(!one.ready(999_999));
        assert!(one.send(vec![1], 1_000_000));
        assert!(one.ready(1_000_001));
        one.close();
        assert_eq!(one.request(64, 1_000_002), Poll::Ready(None));
        assert!(!one.send(vec![8], 1_000_003));
    }

    #[test]
    fn deadlines_cover_queued_and_running_work_and_do_not_restart() {
        let mut x = Exchange::new(10);
        assert!(x.send(vec![1], BOOT_MS));
        assert!(x.closed(BOOT_MS + 10));
        let mut y = Exchange::new(50);
        assert!(y.send(vec![1], 70));
        assert!(y.request(1, 80).is_ready());
        assert!(y.reply(&[1], 90));
        assert!(y.receive(100).is_ready());
        assert!(y.send(vec![1], 120));
        assert!(y.request(1, 200).is_ready());
        assert!(!y.reply(&[2], 120 + STEP_MS));
        assert_eq!(y.receive(121 + STEP_MS), Poll::Ready(None));
    }

    #[test]
    fn intermediate_services_keep_one_cold_deadline_and_a_short_park_watchdog() {
        let mut x = Exchange::new(0);
        let mut service = *b"OBV1\x01\0\0\0\x10";
        let mut now = 0;
        for kind in 16..=22 {
            service[8] = kind;
            assert!(x.send(vec![1], now));
            assert!(x.request(1, now).is_ready());
            now += STEP_MS + 1;
            assert!(x.reply(&service, now));
            assert!(x.receive(now).is_ready());
            assert!(x.request(1, now).is_pending());
        }
        assert!(x.send(vec![1], BOOT_MS - 1));
        assert!(x.closed(BOOT_MS));

        let mut y = Exchange::new(0);
        assert!(y.send(vec![1], 0));
        assert!(y.request(1, 0).is_ready());
        assert!(y.reply(&service, 1));
        assert!(y.closed(1 + STEP_MS));

        let mut z = Exchange::new(0);
        assert!(z.send(vec![1], 0));
        assert!(z.request(1, 0).is_ready());
        service[8] = 0;
        assert!(z.reply(&service, 1));
        assert!(z.receive(2).is_ready());
        assert!(z.request(1, 2).is_pending());
        assert!(z.send(vec![1], 3));
        assert!(z.closed(3 + STEP_MS));
    }

    #[test]
    fn only_a_parked_inspected_document_can_wait_for_a_user() {
        let start = b"OBV1\x01\0\0\0\x01\x81";
        let pause = b"OBV1\x01\0\0\0\x16";
        let mut x = Exchange::new(0);
        assert!(x.send(start.to_vec(), 5));
        assert!(x.request(32, 6).is_ready());
        assert!(x.reply(pause, 10));
        assert!(x.request(32, 20).is_pending());
        assert!(x.receive(30).is_ready());
        assert!(!x.closed(BOOT_MS * 10));
        assert!(x.send(vec![1], BOOT_MS * 10));
        assert!(!x.closed(BOOT_MS * 11 - 21));
        assert!(x.closed(BOOT_MS * 11 - 20));

        let mut y = Exchange::new(0);
        assert!(y.send(start.to_vec(), 0));
        assert!(y.request(32, 0).is_ready());
        assert!(y.reply(pause, 5));
        assert!(y.receive(6).is_ready());
        assert!(y.closed(5 + STEP_MS));
    }

    #[test]
    fn a_worker_spinning_after_reply_still_expires() {
        let mut x = Exchange::new(0);
        assert!(x.send(vec![1], 0));
        assert!(x.request(1, 1).is_ready());
        assert!(x.reply(&[1], 2));
        assert!(x.receive(3).is_ready());
        assert!(x.closed(2 + STEP_MS));
    }

    #[test]
    fn large_document_grant_is_local_to_the_exchange_and_does_not_expand_replies() {
        let mut normal = Exchange::new(0);
        assert_eq!(normal.request(V8_LARGE_REQUEST_LIMIT, 0), Poll::Ready(None));
        let mut x = Exchange::large_document(0);
        assert!(x.send(vec![1; V8_LARGE_REQUEST_LIMIT], 1));
        let Poll::Ready(Some(data)) = x.request(V8_LARGE_REQUEST_LIMIT, 2) else { panic!() };
        assert_eq!(data.len(), V8_LARGE_REQUEST_LIMIT);
        assert!(!x.reply(&vec![0; V8_REPLY_LIMIT + 1], 3));
        assert!(x.closed(3));
        let mut other = Exchange::large_document(0);
        assert!(!other.send(vec![1; V8_LARGE_REQUEST_LIMIT + 1], 1));
        assert!(other.closed(1));
    }

    #[test]
    fn invalid_order_and_oversized_messages_fail_closed() {
        let mut x = Exchange::new(0);
        assert!(!x.reply(&[1], 1));
        assert!(x.closed(1));
        let mut x = Exchange::new(0);
        assert!(!x.send(vec![0; V8_REQUEST_LIMIT + 1], 0));
        let mut x = Exchange::new(0);
        assert!(x.send(vec![1, 2], 0));
        assert_eq!(x.request(1, 1), Poll::Ready(None));
        let mut x = Exchange::new(0);
        assert!(x.send(vec![4], 0));
        assert!(!x.send(vec![5], 1));
        let mut x = Exchange::new(0);
        assert!(x.send(vec![4], 0));
        assert!(x.request(1, 1).is_ready());
        assert!(!x.reply(&vec![0; V8_REPLY_LIMIT + 1], 1));
        assert!(x.closed(2));
    }
}
