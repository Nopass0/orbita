//! Non-blocking client TCP endpoints for native kernel-owned tasks. These
//! must never be addressable by guessing a numeric SDK socket descriptor.
//! The last file description can disappear outside the network owner's
//! poll, so closing the transport itself is deferred to that owner's tick.
use super::{Ipv4Address, NetworkStack, TcpState, resolve};
use alloc::sync::{Arc, Weak};
use core::net::{IpAddr, Ipv4Addr, SocketAddr};

// Includes connections finishing the TCP close handshake. These slots
// never consume HTTP jobs, DNS sockets or browser connection capacity.
const SLOTS: usize = 96;

#[derive(Debug)]
pub(super) struct Slot {
    pub(super) endpoint: usize,
    lease: Option<Weak<()>>,
}

/// An exclusive TCP stream for a kernel task. Keeping this value alive
/// retains the stream until the link changes. Drop to schedule a close.
#[derive(Debug)]
pub struct PrivateTcp {
    slot: usize,
    key: Arc<()>,
}

impl PrivateTcp {
    /// Resolve within the owning stack only, including after link changes
    /// and slot reuse. The endpoint must never cross the user ABI.
    pub fn endpoint(&self, net: &NetworkStack) -> Option<usize> {
        let slot = net.fetch.streams.get(self.slot)?;
        let key = slot.lease.as_ref()?.upgrade()?;
        Arc::ptr_eq(&key, &self.key).then_some(slot.endpoint)
    }
}

/// Why the stack could not begin a connection.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum ConnectError {
    /// Empty port, unspecified address, multicast or broadcast.
    Invalid,
    /// No eligible source interface or the active VPN excludes this route.
    NoRoute,
    /// The private stream table is full.
    Full,
}

impl NetworkStack {
    /// Start a private connection. The caller must enforce app-specific
    /// destination policy before calling. The stack still applies IP routing
    /// and the active VPN, including the IPv4-only full-tunnel IPv6 guard.
    pub fn connect_private_tcp(
        &mut self,
        remote: SocketAddr,
    ) -> Result<(PrivateTcp, SocketAddr), ConnectError> {
        let port = remote.port();
        let addr = remote.ip();
        if port == 0
            || addr.is_unspecified()
            || addr.is_multicast()
            || addr == IpAddr::V4(Ipv4Addr::BROADCAST)
            || addr.to_canonical() != addr
            || matches!(remote, SocketAddr::V6(v) if v.scope_id() != 0 || v.flowinfo() != 0)
        {
            return Err(ConnectError::Invalid);
        }
        self.reap_private_tcp(false);
        let index = self.fetch.streams.iter().position(|slot| {
            slot.lease.is_none() && self.tcp_state(slot.endpoint) == TcpState::Closed
        });
        if index.is_none() && self.fetch.streams.len() >= SLOTS {
            return Err(ConnectError::Full);
        }
        let fresh = match addr {
            IpAddr::V4(ip) => self.tcp_connect(Ipv4Address(ip.octets()), port),
            IpAddr::V6(ip) => {
                if !ip.is_loopback() && self.vpn.as_ref().is_some_and(|c| c.plan.full_ipv4()) {
                    return Err(ConnectError::NoRoute);
                }
                let local = resolve::source6(self, ip).map_err(|_| ConnectError::NoRoute)?;
                self.tcp6_connect(local, ip, port)
            }
        }
        .ok_or(ConnectError::NoRoute)?;
        let local = match addr {
            IpAddr::V4(_) => {
                let (ip, port) = self.tcp_local(fresh).ok_or(ConnectError::NoRoute)?;
                SocketAddr::from((ip.0, port))
            }
            IpAddr::V6(_) => {
                let (ip, port) = self.tcp6_local(fresh).ok_or(ConnectError::NoRoute)?;
                SocketAddr::from((ip, port))
            }
        };
        let key = Arc::new(());
        let lease = Some(Arc::downgrade(&key));
        let slot = if let Some(i) = index {
            let item = &mut self.fetch.streams[i];
            // tcp_connect always appends one endpoint. Recycle only a
            // previously private, fully closed entry, leaving all other
            // descriptor numbers and HTTP reservations untouched.
            debug_assert_eq!(fresh + 1, self.tcp.len());
            self.tcp.swap_remove(item.endpoint);
            item.lease = lease;
            i
        } else {
            self.fetch.streams.push(Slot {
                endpoint: fresh,
                lease,
            });
            self.fetch.streams.len() - 1
        };
        Ok((PrivateTcp { slot, key }, local))
    }

    pub(super) fn reap_private_tcp(&mut self, link_lost: bool) {
        for i in 0..self.fetch.streams.len() {
            let slot = &mut self.fetch.streams[i];
            let Some(lease) = slot.lease.as_ref() else {
                continue;
            };
            let id = slot.endpoint;
            if link_lost
                && self
                    .tcp
                    .get(id)
                    .is_some_and(|socket| match socket.addresses6 {
                        Some((_, peer)) => !peer.is_loopback(),
                        None => !socket.remote_ip.is_loopback(),
                    })
            {
                slot.lease = None;
                self.tcp_abort(id);
            } else if lease.strong_count() == 0 {
                slot.lease = None;
                self.tcp_release(id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stack::tests::stack_with_nic;
    const LOCAL: &str = "127.0.0.1:8080";

    #[test]
    fn private_slots_are_distinct_from_sdk_and_browser_socket_numbers() {
        let mut net = NetworkStack::new();
        let mut other = NetworkStack::new();
        let listener = net.tcp_listen(8080);
        let (stream, local) = net.connect_private_tcp(LOCAL.parse().unwrap()).unwrap();
        let (second, _) = other.connect_private_tcp(LOCAL.parse().unwrap()).unwrap();
        let id = stream.endpoint(&net).unwrap();
        assert_eq!(stream.endpoint(&other), None);
        assert_eq!(second.endpoint(&net), None);
        assert!(net.http_owns_tcp(id));
        assert!(!net.http_owns_tcp(listener));
        net.tcp_pump();
        let server = net.tcp_accept(listener).unwrap();
        assert_eq!(local.port(), net.tcp_peer(server).unwrap().1);
        assert!(net.tcp_send(id, b"private"));
        net.tcp_pump();
        assert_eq!(net.tcp_take_rx(server), b"private");
        net.reset_fetch_link();
        assert_eq!(stream.endpoint(&net), Some(id));
        let browser = net.fetch_start("http://localhost:8080/", None).unwrap();
        assert!(!net.fetch.tcp.contains(&id));
        net.fetch_cancel(browser);
        drop(stream);
        net.tcp_tick(100);
        net.tcp_pump();
        assert_eq!(net.tcp_eof(server), Some(true));
        assert!(net.http_owns_tcp(id));
    }

    #[test]
    fn revocation_and_reuse_do_not_restore_old_leases() {
        let mut net = stack_with_nic();
        let addr = "10.0.2.2:8080".parse().unwrap();
        let (old, _) = net.connect_private_tcp(addr).unwrap();
        let id = old.endpoint(&net).unwrap();
        net.reset_fetch_link();
        assert_eq!(old.endpoint(&net), None);
        let (new, _) = net.connect_private_tcp(addr).unwrap();
        assert_eq!(old.endpoint(&net), None);
        assert_eq!(new.endpoint(&net), Some(id));
        drop(old);
        net.tcp_tick(1);
        assert_eq!(new.endpoint(&net), Some(id));
        drop(new);
        for _ in 0..SLOTS * 2 {
            let (item, _) = net.connect_private_tcp(LOCAL.parse().unwrap()).unwrap();
            assert_eq!(item.endpoint(&net), Some(id));
            net.loopback_rx.clear();
        }
        assert_eq!(net.tcp.len(), 1);
    }

    #[test]
    fn invalid_or_excess_streams_reserve_nothing() {
        let mut net = NetworkStack::new();
        for address in [
            "0.0.0.0:10",
            "224.1.1.1:80",
            "127.0.0.1:0",
            "255.255.255.255:1",
            "[::ffff:127.0.0.1]:1",
            "[::]:9",
            "[ff02::1]:80",
        ] {
            assert_eq!(
                net.connect_private_tcp(address.parse().unwrap())
                    .unwrap_err(),
                ConnectError::Invalid
            );
        }
        assert!(net.tcp.is_empty());
        let mut streams = alloc::vec::Vec::new();
        for _ in 0..SLOTS {
            streams.push(net.connect_private_tcp(LOCAL.parse().unwrap()).unwrap());
        }
        assert_eq!(
            net.connect_private_tcp(LOCAL.parse().unwrap()).unwrap_err(),
            ConnectError::Full
        );
        assert_eq!(net.tcp.len(), SLOTS);
    }
}
