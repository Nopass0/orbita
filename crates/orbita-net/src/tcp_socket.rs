//! TCP endpoint bookkeeping over [`crate::tcp_state`] (stage D.2).
//!
//! [`TcpEndpoint`] pairs a connection's [`TcpControlBlock`] with its
//! address tuple and an in-order receive buffer; the `NetworkStack`
//! (stack.rs) owns the endpoints, demuxes segments into them and turns
//! the state machine's [`TcpAction`](crate::tcp_state::TcpAction)s into frames. Pure data — no I/O,
//! fully host-testable through the stack.

use crate::ipv4::Ipv4Address;
use crate::tcp_state::TcpControlBlock;
use alloc::collections::VecDeque;

/// One TCP connection (or listening slot) owned by the stack.
#[derive(Debug, Clone)]
pub struct TcpEndpoint {
    /// Our address (the interface the connection lives on).
    pub local_ip: Ipv4Address,
    /// Native IPv6 address pair for an IPv6 socket. IPv4 demux excludes these.
    pub addresses6: Option<(core::net::Ipv6Addr, core::net::Ipv6Addr)>,
    pub local_port: u16,
    /// Peer address; meaningless for a listener.
    pub remote_ip: Ipv4Address,
    pub remote_port: u16,
    /// Connection state machine.
    pub cb: TcpControlBlock,
    /// In-order bytes received from the peer. The queue can wrap on a partial read.
    pub rx: VecDeque<u8>,
    /// Local read shutdown discards subsequent payload while still ACKing it.
    pub read_shutdown: bool,
    pub(crate) urgent: Urgent,
    pub(crate) flow: crate::tcp_flow::Flow,
    pub(crate) send_limit: usize,
    pub(crate) timers: crate::tcp_timers::Timers,
    /// Listener that spawned this endpoint (accepted children).
    pub parent: Option<usize>,
    /// IPv4 time-to-live for outgoing segments.
    pub ttl: u8,
    /// An exception authorized for this stream's authority, never for
    /// other users of the peer address (e.g. other tenants of a CDN).
    pub(crate) direct_origin: bool,
}

/// The mark is relative to the unread stream. Keeping the byte in the
/// queue also lets a newer urgent pointer supersede the previous one.
#[derive(Debug, Clone, Default)]
pub(crate) struct Urgent {
    pub inline: bool,
    mark: Option<usize>,
    taken: bool,
}

impl Urgent {
    pub fn announce(&mut self, offset: usize) {
        if self.mark != Some(offset) {
            self.mark = Some(offset);
            self.taken = false;
        }
    }

    pub fn pending(&self, len: usize) -> bool {
        !self.taken && self.mark.is_some_and(|pos| pos < len)
    }

    pub fn skip(&self) -> usize {
        usize::from(self.mark == Some(0) && (!self.inline || self.taken))
    }

    pub fn consume(&mut self, count: usize) {
        self.mark = self.mark.and_then(|n| n.checked_sub(count));
    }
}

impl TcpEndpoint {
    // Reserve BEFORE advancing RCV.NXT. Grow only on payload, never for a
    // pure ACK, and cap geometric growth at the current receive limit.
    // A read shutdown still accepts and ACKs bytes without retaining them.
    pub(crate) fn prepare_receive(&mut self, len: usize) -> bool {
        if len > self.window() as usize { return false; }
        if len == 0 || self.read_shutdown { return true; }
        let held = self.rx.len();
        let needed = held + len;
        if self.rx.capacity() >= needed { return true; }
        let target = self.rx.capacity().saturating_mul(2).max(needed)
            .min(self.flow.receive_limit as usize);
        self.rx.try_reserve_exact(target - held).is_ok()
            || (target > needed && self.rx.try_reserve_exact(len).is_ok())
    }

    pub(crate) fn window(&self) -> u16 {
        if self.read_shutdown { return u16::MAX; }
        (self.flow.receive_limit as usize).saturating_sub(self.rx.len()) as u16
    }

    pub(crate) fn ack_plan(&self) -> crate::tcp_state::SendPlan {
        crate::tcp_state::SendPlan {
            sequence: self.cb.snd_nxt,
            acknowledgment: self.cb.rcv_nxt,
            flags: crate::tcp::TcpFlags(crate::tcp::TcpFlags::ACK),
        }
    }

    pub(crate) fn normal(&self) -> core::ops::Range<usize> {
        let start = self.urgent.skip().min(self.rx.len());
        let end = match self.urgent.mark {
            Some(pos) if pos > 0 => pos.min(self.rx.len()),
            _ => self.rx.len(),
        };
        start..end
    }

    /// Borrow the readable prefix in wire order, even when it crosses the
    /// end of the ring. A single byte limit applies to both slices together.
    pub(crate) fn normal_slices(&self, limit: usize) -> [&[u8]; 2] {
        let range = self.normal();
        let start = range.start;
        let end = start + range.len().min(limit);
        let (first, second) = self.rx.as_slices();
        let split = first.len();
        [
            &first[start.min(split)..end.min(split)],
            &second[start.saturating_sub(split)..end.saturating_sub(split)],
        ]
    }

    pub(crate) fn at_boundary(&self) -> bool {
        self.urgent
            .mark
            .is_some_and(|pos| pos > 0 && pos < self.rx.len())
            || self.read_shutdown
            || matches!(
                self.cb.state,
                crate::tcp_state::TcpState::CloseWait
                    | crate::tcp_state::TcpState::Closing
                    | crate::tcp_state::TcpState::LastAck
                    | crate::tcp_state::TcpState::TimeWait
                    | crate::tcp_state::TcpState::Closed
            )
    }

    pub(crate) fn take_urgent(&mut self, peek: bool) -> Option<u8> {
        if self.urgent.inline || self.urgent.taken {
            return None;
        }
        let byte = *self.rx.get(self.urgent.mark?)?;
        self.urgent.taken = !peek;
        Some(byte)
    }

    /// A fresh listener slot on `(ip, port)`.
    pub fn listener(ip: Ipv4Address, port: u16) -> Self {
        Self {
            local_ip: ip,
            addresses6: None,
            local_port: port,
            remote_ip: Ipv4Address::new([0, 0, 0, 0]),
            remote_port: 0,
            cb: TcpControlBlock::listen(),
            rx: VecDeque::new(),
            read_shutdown: false,
            urgent: Urgent::default(),
            flow: Default::default(),
            send_limit: u16::MAX as usize,
            timers: Default::default(),
            parent: None,
            ttl: 64,
            direct_origin: false,
        }
    }
}

/// Address-tuple demux for the stack's endpoint list: exact connection
/// matches first, listeners (any peer) last.
pub fn find_endpoint(
    endpoints: &[TcpEndpoint],
    local_ip: Ipv4Address,
    local_port: u16,
    remote_ip: Ipv4Address,
    remote_port: u16,
) -> Option<usize> {
    endpoints
        .iter()
        .position(|e| {
            e.addresses6.is_none() && e.local_port == local_port
                && !e.cb.state.is_closed()
                && e.local_ip == local_ip
                && e.remote_port == remote_port
                && e.remote_ip == remote_ip
        })
        .or_else(|| {
            endpoints.iter().position(|e| {
                e.addresses6.is_none() && e.cb.state == crate::tcp_state::TcpState::Listen
                    && e.local_ip == local_ip
                    && e.local_port == local_port
            })
        })
}
