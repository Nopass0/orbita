//! Nonblocking TCP connects. std::net::TcpStream::connect_timeout waits
//! for SYN/ACK before returning, which would suspend every ELF thread.
//! The Orbita ABI already separates creating a socket from polling it.
use super::{
    Result,
    events::{ERR, HUP, IN, OUT},
};
use orbita_sdk::abi::AbiStatus;
use std::{
    net::{Ipv6Addr, SocketAddrV6},
    time::{Duration, Instant},
};

// QEMU and physical machines may have a link-local IPv6 address but no
// global route. An unroutable AAAA must not block a working IPv4 fallback.
fn endpoints6(
    peer: SocketAddrV6,
    source: impl FnOnce(bool) -> Result<Ipv6Addr>,
) -> Result<([u8; 18], [u8; 18])> {
    let remote = *peer.ip();
    if peer.port() == 0 || remote.is_unspecified() || remote.is_multicast() {
        return Err(22);
    }
    let local = if remote.is_loopback() {
        Ipv6Addr::LOCALHOST
    } else {
        let link_local = remote.is_unicast_link_local();
        let addr = source(link_local)?;
        if addr.is_unspecified()
            || addr.is_loopback()
            || addr.is_multicast()
            || addr.is_unicast_link_local() != link_local
        {
            return Err(101);
        }
        addr
    };
    let mut from = [0; 18];
    from[..16].copy_from_slice(&local.octets());
    let mut to = [0; 18];
    to[..16].copy_from_slice(&remote.octets());
    to[16..].copy_from_slice(&peer.port().to_be_bytes());
    Ok((from, to))
}

fn status(raw: u64) -> Result<u64> {
    if (raw as i64) >= 0 {
        return Ok(raw);
    }
    Err(match 0u64.wrapping_sub(raw) {
        n if n == AbiStatus::Busy as u64 => 11,
        n if n == AbiStatus::BadDescriptor as u64 => 9,
        n if n == AbiStatus::Unsupported as u64 => 95,
        n if n == AbiStatus::InvalidArgument as u64 => 22,
        n if n == AbiStatus::DescriptorLimit as u64 => 24,
        n if n == AbiStatus::ConnectionReset as u64 => 104,
        n if n == AbiStatus::TimedOut as u64 => 110,
        n if n == AbiStatus::PermissionDenied as u64 => 13,
        _ => 5,
    })
}

struct State {
    until: Option<Instant>,
    failed: bool,
    error: Option<i32>,
}

impl State {
    fn start(now: Instant) -> Self {
        Self {
            until: Some(now + Duration::from_secs(8)),
            failed: false,
            error: None,
        }
    }

    fn observe(&mut self, raw: u64, now: Instant) -> u32 {
        if self.failed {
            return HUP | OUT | if self.error.is_some() { ERR } else { 0 };
        }
        let ready = status(raw);
        let error = match ready {
            Ok(bits) if self.until.is_some() && bits & 7 == 0 => {
                if now < self.until.unwrap() {
                    return 0;
                }
                110
            }
            Ok(bits) => {
                self.until = None;
                let mut events = 0;
                if bits & 1 != 0 {
                    events |= IN;
                }
                if bits & 2 != 0 {
                    events |= OUT;
                }
                if bits & 4 != 0 {
                    events |= IN | HUP | 0x2000;
                }
                if bits & 8 != 0 {
                    events |= 2;
                }
                return events;
            }
            Err(9 | 104) if self.until.is_some() => 111,
            Err(error) => error,
        };
        self.until = None;
        self.failed = true;
        self.error = Some(error);
        ERR | HUP | OUT
    }
}

#[cfg(target_os = "orbita")]
use {
    orbita_sdk::abi::{call, nr},
    std::net::{Ipv4Addr, SocketAddr},
};

// SOCKET_READ consumes at most 16 KiB per ABI transition. Linux callers
// often submit 64 KiB TLS buffers and interpret a short read as drained
// readiness. Never conflate the ABI limit with a stalled stream.
fn receive(
    bytes: &mut [u8],
    peek: bool,
    epoch: &mut u64,
    mut read: impl FnMut(&mut [u8]) -> Result<usize>,
) -> Result<usize> {
    let mut total = 0;
    let limit = bytes.len().min(64 * 1024);
    for chunk in bytes[..limit].chunks_mut(16 * 1024) {
        let n = match read(chunk) {
            Ok(n) if n <= chunk.len() => n,
            _ if total != 0 => break,
            Ok(_) => return Err(5),
            Err(error) => return Err(error),
        };
        total += n;
        // A second MSG_PEEK would copy the same prefix again.
        if peek || n < chunk.len() {
            break;
        }
    }
    // Data can arrive between consuming a prefix and reset_edge's poll.
    // Notify dup/SCM_RIGHTS watches even if they missed the empty instant.
    // EPOLLET still requires actual ready data and wakes once per epoch.
    if total != 0 && !peek {
        *epoch = epoch.wrapping_add(1);
    }
    Ok(total)
}

#[cfg(target_os = "orbita")]
pub(super) struct Tcp {
    id: u64,
    peer: SocketAddr,
    state: State,
}

#[cfg(target_os = "orbita")]
impl Drop for Tcp {
    fn drop(&mut self) {
        call(nr::SOCKET_CLOSE, self.id, 0, 0, 0);
    }
}

#[cfg(target_os = "orbita")]
impl Tcp {
    pub(super) fn open(peer: SocketAddr) -> Result<(Self, SocketAddr)> {
        let id = match peer {
            SocketAddr::V4(peer) => status(call(
                nr::SOCKET_CONNECT,
                u32::from(*peer.ip()).into(),
                peer.port().into(),
                0,
                0,
            ))?,
            SocketAddr::V6(peer) => {
                let (local, remote) = endpoints6(peer, |link_local| {
                    let mut bytes = [0; 16];
                    let op = if link_local {
                        nr::NET_IPV6_LINK_LOCAL
                    } else {
                        nr::NET_IPV6_GLOBAL
                    };
                    if status(call(op, bytes.as_mut_ptr() as u64, 16, 0, 0))? != 1 {
                        return Err(101);
                    }
                    Ok(Ipv6Addr::from(bytes))
                })?;
                status(call(
                    nr::SOCKET6_TCP_CONNECT,
                    local.as_ptr() as u64,
                    remote.as_ptr() as u64,
                    64,
                    0,
                ))?
            }
        };
        let socket = Self {
            id,
            peer,
            state: State::start(Instant::now()),
        };
        let local = if peer.is_ipv4() {
            let mut bytes = [0u8; 6];
            if status(call(nr::SOCKET_LOCAL, id, bytes.as_mut_ptr() as u64, 6, 0))? != 6 {
                return Err(5);
            }
            SocketAddr::from((
                Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]),
                u16::from_be_bytes([bytes[4], bytes[5]]),
            ))
        } else {
            let mut bytes = [0u8; 18];
            if status(call(nr::SOCKET6_LOCAL, id, bytes.as_mut_ptr() as u64, 0, 0))? != 18 {
                return Err(5);
            }
            let mut ip = [0; 16];
            ip.copy_from_slice(&bytes[..16]);
            SocketAddr::from((
                Ipv6Addr::from(ip),
                u16::from_be_bytes([bytes[16], bytes[17]]),
            ))
        };
        Ok((socket, local))
    }
    pub(super) fn ready(&mut self) -> u32 {
        self.state
            .observe(call(nr::SOCKET_TCP_POLL, self.id, 0, 0, 0), Instant::now())
    }
    pub(super) fn take_error(&mut self) -> u32 {
        self.ready();
        self.state.error.take().unwrap_or(0) as u32
    }
    pub(super) fn connected(&mut self) -> Result<()> {
        if self.state.until.is_some() {
            self.ready();
        }
        if self.state.until.is_some() {
            return Err(115);
        }
        if self.state.failed {
            return Err(self.state.error.unwrap_or(107));
        }
        Ok(())
    }
    pub(super) fn peer(&mut self) -> Result<SocketAddr> {
        self.connected().map_err(|_| 107)?;
        Ok(self.peer)
    }
    fn can_transfer(&mut self) -> Result<()> {
        self.connected().map_err(|e| if e == 115 { 11 } else { e })
    }
    pub(super) fn read(&mut self, out: &mut [u8], peek: bool, epoch: &mut u64) -> Result<usize> {
        self.can_transfer()?;
        receive(out, peek, epoch, |part| {
            let raw = call(
                nr::SOCKET_READ,
                self.id,
                part.as_mut_ptr() as u64,
                part.len() as u64,
                peek as u64,
            );
            status(raw).map(|n| n as usize)
        })
    }
    pub(super) fn write(&mut self, bytes: &[u8]) -> Result<u64> {
        self.can_transfer()?;
        let mut sent = 0;
        // Kernel accepts at most 512 per call. Batch a TLS record while
        // leaving a scheduling point for other transfers.
        let len = bytes.len().min(16384);
        while sent < len {
            let part = &bytes[sent..len];
            let raw = call(
                nr::SOCKET_SEND,
                self.id,
                part.as_ptr() as u64,
                part.len() as u64,
                0,
            );
            match status(raw) {
                Ok(n) if n > 0 && n <= part.len() as u64 => sent += n as usize,
                _ if sent != 0 => break,
                Err(e) => return Err(e),
                Ok(0) => return Err(11),
                _ => return Err(5),
            }
        }
        Ok(sent as u64)
    }
    pub(super) fn nodelay(&mut self, set: bool) -> Result<()> {
        status(call(nr::SOCKET_TCP_CONTROL, self.id, 1, set as u64, 0)).map(|_| ())
    }
    pub(super) fn shutdown(&mut self, how: u64) -> Result<u64> {
        if how > 2 {
            return Err(22);
        }
        status(call(nr::SOCKET_SHUTDOWN, self.id, how + 1, 0, 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receive_batches_tls_records_and_limits_the_number_of_transitions() {
        let mut bytes = vec![0; 128 * 1024];
        let mut calls = 0;
        let mut epoch = 0;
        let n = receive(&mut bytes, false, &mut epoch, |part| {
            calls += 1;
            part.fill(calls);
            Ok(part.len())
        });
        assert_eq!(n, Ok(65536));
        assert_eq!((calls, epoch), (4, 1));
        assert_eq!(
            (bytes[0], bytes[32768], bytes[65535], bytes[65536]),
            (1, 3, 4, 0)
        );
    }

    #[test]
    fn partial_tcp_reads_preserve_progress_without_consuming_peeks() {
        let mut bytes = vec![0; 65536];
        let mut epoch = 17;
        let mut replies = [Ok(16384), Err(11), Ok(9)].into_iter();
        assert_eq!(
            receive(&mut bytes, false, &mut epoch, |_| replies.next().unwrap()),
            Ok(16384)
        );
        assert_eq!(epoch, 18);
        assert_eq!(
            receive(&mut bytes, false, &mut epoch, |_| replies.next().unwrap()),
            Ok(9)
        );
        assert_eq!(epoch, 19);
        assert_eq!(
            receive(&mut bytes, true, &mut epoch, |p| Ok(p.len())),
            Ok(16384)
        );
        assert_eq!(receive(&mut bytes, false, &mut epoch, |_| Ok(0)), Ok(0));
        assert_eq!(receive(&mut bytes, false, &mut epoch, |_| Err(11)), Err(11));
        assert_eq!(
            receive(&mut bytes, false, &mut epoch, |p| Ok(p.len() + 1)),
            Err(5)
        );
        assert_eq!(epoch, 19);
    }
    #[test]
    fn addresses_match_scope_and_reject_global_aaaa_without_a_route() {
        let global = "2001:db8::1".parse::<Ipv6Addr>().unwrap();
        let local = "fe80::a".parse::<Ipv6Addr>().unwrap();
        let remote = "[2001:db8::2]:443".parse().unwrap();
        let loopback = "[::1]:8000".parse().unwrap();
        let (src, dst) = endpoints6(loopback, |_| panic!()).unwrap();
        assert_eq!(&src[..16], &Ipv6Addr::LOCALHOST.octets());
        assert_eq!(&dst[16..], &8000u16.to_be_bytes());
        assert_eq!(endpoints6(remote, |_| Ok(local)), Err(101));
        assert_eq!(endpoints6(remote, |_| Err(101)), Err(101));
        let (src, dst) = endpoints6(remote, |link| {
            assert!(!link);
            Ok(global)
        })
        .unwrap();
        assert_eq!(&src[..16], &global.octets());
        assert_eq!(&dst[16..], &443u16.to_be_bytes());
        assert!(
            endpoints6("[fe80::2]:443".parse().unwrap(), |link| {
                assert!(link);
                Ok(local)
            })
            .is_ok()
        );
    }
    #[test]
    fn handshake_does_not_signal_writable_before_syn_ack() {
        let now = Instant::now();
        let mut connection = State::start(now);
        assert_eq!(connection.observe(0, now), 0);
        assert!(connection.until.is_some());
        assert_eq!(connection.observe(2, now), OUT);
        assert!(connection.until.is_none());
        assert_eq!(connection.observe(0, now + Duration::from_secs(12)), 0);
        assert_eq!(connection.observe(3, now), IN | OUT);
        assert_eq!(connection.observe(4, now), IN | HUP | 0x2000);
        assert_eq!(connection.observe(8, now), 2);
        assert!(!connection.failed);
    }
    #[test]
    fn refused_and_timed_out_connections_expose_one_pending_socket_error() {
        let now = Instant::now();
        for (raw, expected) in [((-11i64) as u64, 111), ((-10i64) as u64, 110), (0, 110)] {
            let mut connection = State::start(now);
            assert_eq!(
                connection.observe(raw, now + Duration::from_secs(8)),
                ERR | HUP | OUT
            );
            assert_eq!(connection.error.take(), Some(expected));
            assert_eq!(connection.observe(raw, now), HUP | OUT);
            assert!(connection.error.is_none());
        }
        let mut established = State::start(now);
        assert_eq!(established.observe(2, now), OUT);
        assert_eq!(established.observe((-11i64) as u64, now), ERR | HUP | OUT);
        assert_eq!(established.error, Some(104));
        assert_eq!(status((-8i64) as u64), Err(11));
    }
}
