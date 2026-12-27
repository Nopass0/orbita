//! Settings shared by every duplicate of one Linux stream descriptor.
//! Keep settings on a fresh socket until connect creates a real endpoint.
//! Subsequent updates take effect on that endpoint before publication.
use super::{Endpoint, Result, Socket, SocketAddr};
use crate::kernel::tcp::{Setting, Stream};
use core::net::{IpAddr, SocketAddrV6};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Options {
    send: u16,
    receive: u16,
    inline: bool,
    keepalive: bool,
    delay: u32,
    interval: u32,
    probes: u8,
    nodelay: bool,
    v6only: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            send: u16::MAX,
            receive: u16::MAX,
            inline: false,
            keepalive: false,
            delay: 7200,
            interval: 75,
            probes: 9,
            nodelay: false,
            v6only: false,
        }
    }
}

impl Options {
    pub(super) fn apply(self, old: Self, stream: &mut dyn Stream) -> Result<()> {
        if self.send != old.send {
            stream.configure(Setting::SendLimit(self.send))?;
        }
        if self.receive != old.receive {
            stream.configure(Setting::ReceiveLimit(self.receive))?;
        }
        if self.inline != old.inline {
            stream.configure(Setting::Inline(self.inline))?;
        }
        if self.keepalive != old.keepalive
            || self.keepalive
                && (self.delay, self.interval, self.probes) != (old.delay, old.interval, old.probes)
        {
            stream.configure(Setting::Keepalive {
                idle: if self.keepalive { self.delay } else { 0 },
                interval: self.interval,
                count: self.probes,
            })?;
        }
        if self.nodelay != old.nodelay {
            stream.nodelay(self.nodelay)?;
        }
        Ok(())
    }
}

impl Socket {
    pub(super) fn ip_stream(&self) -> bool {
        !self.udp && self.named.is_none() && self.pair().is_none()
    }

    pub(super) fn set_ip_option(&mut self, level: u64, key: u64, value: u32) -> Result<()> {
        let mut next = self.options;
        // Linux reports twice the requested buffer, subject to transport
        // limits. Orbita's windows are not scaled. Never wrap on large hints.
        let buffer = |min| value.saturating_mul(2).clamp(min, u16::MAX.into()) as u16;
        match (level, key) {
            (1, 7) => next.send = buffer(4608),
            (1, 8) => next.receive = buffer(2304),
            (1, 9) => next.keepalive = value != 0,
            (1, 10) => next.inline = value != 0,
            (6, 1) => next.nodelay = value != 0,
            (6, 4) if (1..=32767).contains(&value) => next.delay = value,
            (6, 5) if (1..=32767).contains(&value) => next.interval = value,
            (6, 6) if (1..=127).contains(&value) => next.probes = value as u8,
            (6, 4..=6) => return Err(22),
            (41, 26) if self.local.is_ipv6() => {
                if !matches!(self.connected, Endpoint::New) {
                    return Err(22);
                }
                next.v6only = value != 0;
            }
            _ => return Err(92),
        }
        if let Endpoint::Tcp(stream) = &mut self.connected {
            stream.options(self.options, next)?;
        }
        self.options = next;
        Ok(())
    }

    pub(super) fn ip_option(&self, level: u64, key: u64) -> Result<u32> {
        let s = self.options;
        Ok(match (level, key) {
            (1, 7) => s.send.into(),
            (1, 8) => s.receive.into(),
            (1, 9) => s.keepalive.into(),
            (1, 10) => s.inline.into(),
            (6, 1) => s.nodelay.into(),
            (6, 4) => s.delay,
            (6, 5) => s.interval,
            (6, 6) => s.probes.into(),
            (41, 26) if self.local.is_ipv6() => s.v6only.into(),
            _ => return Err(92),
        })
    }

    /// Normalize mapped IPv4 *before* destination policy, including checks
    /// for the local LAN and VPN. Keep the original family in getpeername.
    pub(super) fn destination(&self, address: SocketAddr) -> Result<SocketAddr> {
        if self.local.is_ipv4() != address.is_ipv4() {
            return Err(97);
        }
        if let SocketAddr::V6(v6) = address
            && let Some(v4) = v6.ip().to_ipv4_mapped()
        {
            if self.options.v6only || v6.scope_id() != 0 || v6.flowinfo() != 0 {
                return Err(101);
            }
            return Ok(SocketAddr::new(IpAddr::V4(v4), v6.port()));
        }
        Ok(address)
    }

    pub(super) fn local_address(&self, addr: SocketAddr) -> Result<SocketAddr> {
        if self.local.is_ipv6()
            && let SocketAddr::V4(v4) = addr
            && !self.options.v6only
        {
            return Ok(SocketAddr::V6(SocketAddrV6::new(
                v4.ip().to_ipv6_mapped(),
                v4.port(),
                0,
                0,
            )));
        }
        if self.local.is_ipv4() != addr.is_ipv4() {
            return Err(97);
        }
        Ok(addr)
    }
}
