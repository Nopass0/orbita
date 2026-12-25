//! TCP retransmission queue driven by monotonic milliseconds.
use crate::tcp::TcpFlags;
use crate::tcp_state::{SendPlan, TcpState};
use alloc::collections::VecDeque;
use alloc::vec::Vec;

const INITIAL_RTO: u64 = 1000;
const MAX_RETRIES: u8 = 6;
const TIME_WAIT: u64 = 60_000;

#[derive(Clone, Debug)]
struct Outstanding {
    plan: SendPlan,
    data: Vec<u8>,
    end: u32,
}

#[derive(Clone, Default, Debug)]
pub(crate) struct Timers {
    unacked: VecDeque<Outstanding>,
    deadline: u64,
    retries: u8,
    expires: Option<u64>,
    pub timed_out: bool,
    keepalive: Option<Keepalive>,
}

#[derive(Clone, Debug)]
struct Keepalive {
    idle_ms: u64,
    interval_ms: u64,
    count: u8,
    sent: u8,
    next: u64,
}

pub(crate) enum Due {
    None,
    Retry(SendPlan, Vec<u8>),
    Close,
}

impl Timers {
    pub fn set_keepalive(&mut self, now: u64, idle: u32, interval: u32, count: u8) {
        self.keepalive = (idle != 0).then_some(Keepalive {
            idle_ms: u64::from(idle) * 1000,
            interval_ms: u64::from(interval) * 1000,
            count,
            sent: 0,
            next: now.saturating_add(u64::from(idle) * 1000),
        });
    }

    pub fn heard_peer(&mut self, now: u64) {
        if let Some(k) = self.keepalive.as_mut() {
            k.sent = 0;
            k.next = now.saturating_add(k.idle_ms);
        }
    }

    pub fn probe(&mut self, now: u64, seq: u32, ack: u32) -> Due {
        let Some(k) = self.keepalive.as_mut() else { return Due::None };
        if !self.unacked.is_empty() || now < k.next {
            return Due::None;
        }
        if k.sent >= k.count {
            self.timed_out = true;
            return Due::Close;
        }
        k.sent += 1;
        k.next = now.saturating_add(k.interval_ms);
        Due::Retry(SendPlan {
            flags: TcpFlags(TcpFlags::ACK),
            sequence: seq.wrapping_sub(1),
            acknowledgment: ack,
        }, Vec::new())
    }

    pub fn next_deadline(&self, state: TcpState) -> Option<u64> {
        if state == TcpState::Closed {
            None
        } else if !self.unacked.is_empty() {
            Some(self.deadline)
        } else if state == TcpState::Established {
            self.keepalive.as_ref().map(|k| k.next)
        } else {
            self.expires
        }
    }

    pub fn flight(&self) -> usize {
        match (self.unacked.front(), self.unacked.back()) {
            (Some(first), Some(last)) => last.end.wrapping_sub(first.plan.sequence) as usize,
            _ => 0,
        }
    }

    pub fn available(&self, limit: usize) -> usize {
        // Bound descriptor memory even for a stream of single-byte writes.
        if self.unacked.len() >= 256 {
            return 0;
        }
        limit.saturating_sub(self.flight())
    }

    fn restart(&mut self, now: u64) {
        self.deadline = now.saturating_add(INITIAL_RTO);
        self.retries = 0;
    }

    pub fn track(&mut self, plan: SendPlan, data: &[u8], now: u64) {
        let len = data.len() as u32
            + u32::from(plan.flags.has(TcpFlags::SYN))
            + u32::from(plan.flags.has(TcpFlags::FIN));
        if len == 0 {
            return;
        }
        if self.unacked.is_empty() {
            self.restart(now);
        } else if self
            .unacked
            .back()
            .is_some_and(|p| p.plan.sequence == plan.sequence)
        {
            // Re-answering a duplicate SYN must not add another sequence number.
            self.unacked.back_mut().unwrap().plan = plan;
            return;
        }
        self.unacked.push_back(Outstanding {
            plan,
            data: data.to_vec(),
            end: plan.sequence.wrapping_add(len),
        });
    }

    pub fn ack(&mut self, ack: u32, now: u64) {
        let Some(first) = self.unacked.front() else {
            return;
        };
        let start = first.plan.sequence;
        let end = self.unacked.back().unwrap().end;
        if ack == start || ack.wrapping_sub(start) > end.wrapping_sub(start) {
            return;
        }
        while let Some(item) = self.unacked.front_mut() {
            let n = ack.wrapping_sub(item.plan.sequence);
            if n < item.end.wrapping_sub(item.plan.sequence) {
                // Control packets are tracked separately from data.
                item.data.drain(..n as usize);
                item.plan.sequence = ack;
                break;
            }
            self.unacked.pop_front();
        }
        self.restart(now);
    }

    pub fn transition(&mut self, state: TcpState, now: u64) {
        if state == TcpState::Closed || state == TcpState::TimeWait {
            self.unacked.clear();
        }
        if state == TcpState::TimeWait {
            self.expires = Some(now.saturating_add(TIME_WAIT));
        }
    }

    pub fn due(&mut self, now: u64) -> Due {
        if self.expires.is_some_and(|end| now >= end) {
            self.expires = None;
            return Due::Close;
        }
        if now < self.deadline || self.unacked.is_empty() {
            return Due::None;
        }
        if self.retries == MAX_RETRIES {
            self.unacked.clear();
            self.timed_out = true;
            return Due::Close;
        }
        self.retries += 1;
        self.deadline = now.saturating_add((INITIAL_RTO << self.retries).min(60_000));
        let oldest = self.unacked.front().unwrap();
        Due::Retry(oldest.plan, oldest.data.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_ack_wrap_and_backoff() {
        let mut t = Timers::default();
        let mut plan = SendPlan {
            flags: TcpFlags(TcpFlags::ACK),
            sequence: u32::MAX - 1,
            acknowledgment: 9,
        };
        t.track(plan, b"abcd", 0);
        plan.sequence = 2;
        t.track(plan, b"xy", 5);
        t.ack(5, 900);
        assert!(matches!(t.due(1000), Due::Retry(_, _)));
        t.ack(u32::MAX - 1, 2000);
        assert!(matches!(t.due(2999), Due::None));
        t.ack(0, 3100);
        let Due::Retry(p, bytes) = t.due(4100) else {
            panic!()
        };
        assert_eq!((p.sequence, bytes.as_slice()), (0, &b"cd"[..]));
        t.ack(4, 4200);
        assert!(matches!(t.due(100000), Due::None));
    }
}
