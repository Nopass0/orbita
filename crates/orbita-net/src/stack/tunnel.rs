//! Native, explicitly activated, single-peer IPv4 WireGuard interface.
//! Only this adapter and the DHCP client can construct underlay datagrams.
//! Policy is installed before the first packet leaves the machine and
//! remains active if the handshake, path or randomness source fails.

mod engine;
mod transport;

use super::{InterfaceKind, NetworkInterface, NetworkStack, TcpState};
use crate::ipv4::{Ipv4Address, Ipv4Header};
use crate::vpn::{Config, Error, Plan, State, Status};
use alloc::{boxed::Box, collections::VecDeque, string::String, vec, vec::Vec};
use core::fmt;
use wireguard_sans_io::Tunnel;
use zeroize::Zeroizing;

const MAX_WIRE: usize = 1472;
const MAX_OUT: usize = 64;
const DEFAULT_PORT: u16 = 51820;
const MIN_INNER_MTU: u16 = 576;
// Outer IPv4 + UDP + WireGuard transport header and authentication tag.
const TUNNEL_OVERHEAD: u16 = 20 + 8 + 32;

pub(super) struct Client {
    wire: Tunnel,
    pub(super) plan: Plan,
    pub(super) interface: NetworkInterface,
    pub(super) port: u16,
    // Only authenticated and encrypted protocol output is queued here.
    out: VecDeque<Vec<u8>>,
    pending: VecDeque<(u64, Zeroizing<Vec<u8>>)>,
    scratch: Zeroizing<Vec<u8>>,
    state: State,
    utc: u64,
    started: u64,
    handshake: Option<u64>,
    retry: Option<u64>,
    arp_after: u64,
    handshakes: u8,
    limit_start: u64,
    sent: u64,
    received: u64,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WireGuard")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

impl Client {
    fn start(config: Config, ms: u64, utc: u64, physical_mtu: u16) -> Result<Box<Self>, Error> {
        if !(1_577_836_800..=4_102_444_800).contains(&utc) {
            return Err(Error::Clock);
        }
        let (mut plan, mut wg) = config.into_parts();
        plan.mtu = plan.mtu.min(physical_mtu.saturating_sub(TUNNEL_OVERHEAD));
        if plan.mtu < MIN_INNER_MTU {
            return Err(Error::Mtu);
        }
        wg.mtu = core::num::NonZeroU16::new(plan.mtu);
        let port = plan.listen_port.map_or(DEFAULT_PORT, |p| p.get());
        let interface = NetworkInterface {
            name: String::from("wg0"),
            kind: InterfaceKind::Tunnel,
            address: plan.local.address,
            prefix: plan.local.prefix,
            ipv4_mtu: plan.mtu,
            ipv4_dns: plan.dns.into_iter().collect(),
            ..NetworkInterface::loopback()
        };
        let mut client = Box::new(Self {
            wire: Tunnel::new(wg).map_err(|_| Error::Key)?,
            plan,
            port,
            interface,
            out: VecDeque::new(),
            pending: VecDeque::new(),
            scratch: Zeroizing::new(vec![0; MAX_WIRE + 64]),
            state: State::Connecting,
            utc,
            started: ms,
            handshake: None,
            retry: None,
            arp_after: 0,
            handshakes: 0,
            limit_start: ms,
            sent: 0,
            received: 0,
        });
        client.initiate(ms)?;
        Ok(client)
    }

    fn allowed(&self, peer: Ipv4Address) -> bool {
        self.plan.covers(peer)
            && peer != self.interface.address
            && !matches!(peer.0[0], 0 | 127 | 224..=255)
    }

    fn valid_inner(&self, packet: &[u8]) -> bool {
        let Some(h) = Ipv4Header::parse(packet) else {
            return false;
        };
        h.header_len == 20
            && h.flags_fragment & !0x4000 == 0
            && usize::from(h.total_length) == packet.len()
            && h.ttl != 0
            && h.destination == self.interface.address
            && self.allowed(h.source)
    }
}

impl NetworkStack {
    /// Install a single WireGuard profile, using a trusted Unix clock in seconds.
    /// A successful return means the handshake has started, not that the remote
    /// endpoint has replied. Observe `vpn_status` for the actual state.
    pub fn vpn_connect(&mut self, config: Config, utc: u64) -> Result<(), Error> {
        if self.vpn.is_some() {
            return Err(Error::Busy);
        }
        let plan = config.plan();
        let port = plan.listen_port.map_or(DEFAULT_PORT, |p| p.get());
        if self.udp.iter().any(|s| s.open && s.local_port == port) {
            return Err(Error::InUse);
        }
        let path = self.tunnel_path(plan)?;
        let client = Client::start(config, self.tcp_now, utc, path.mtu)?;
        self.vpn = Some(client);
        self.change_tunnel_routes();
        self.flush_tunnel(path);
        Ok(())
    }

    /// Drop queued traffic and sessions before releasing the protected routes.
    /// Only explicit disconnection permits the old physical paths again.
    pub fn vpn_disconnect(&mut self) -> bool {
        if self.vpn.is_none() {
            return false;
        }
        self.change_tunnel_routes();
        self.vpn = None;
        true
    }

    // A DHCP update can precede the next timer tick. Report the usable
    // route and packet limit even before the next send applies the change.
    fn observed_tunnel(&self, c: &Client) -> (State, u16) {
        if c.state == State::Blocked {
            return (c.state, c.plan.mtu);
        }
        let Ok(path) = self.tunnel_path(&c.plan) else {
            return (State::Waiting, c.plan.mtu);
        };
        let mtu = c.plan.mtu.min(path.mtu.saturating_sub(TUNNEL_OVERHEAD));
        if mtu < MIN_INNER_MTU {
            return (State::Blocked, c.plan.mtu);
        }
        (c.state, mtu)
    }

    /// Cheap header indicator without cloning profile data or counters.
    pub fn vpn_state(&self) -> Option<State> {
        self.vpn.as_ref().map(|c| self.observed_tunnel(c).0)
    }

    /// Active default transport, without cloning any profile or resolver
    /// details. This is a route observation, never a connectivity probe.
    /// A whole-IPv4 tunnel waiting for a peer remains unavailable rather
    /// than advertising a fallback that routing policy does not allow.
    pub fn default_transport(&self) -> Option<InterfaceKind> {
        if let Some(client) = &self.vpn
            && client.plan.full_ipv4()
        {
            return (self.vpn_state() == Some(State::Connected)).then_some(InterfaceKind::Tunnel);
        }
        self.interfaces
            .iter()
            .any(|i| {
                i.kind == InterfaceKind::Ethernet
                    && i.up
                    && ((i.address != Ipv4Address::ZERO
                        && i.gateway.is_some_and(|gw| gw != Ipv4Address::ZERO))
                        || (i.ipv6_global.is_some()
                            && i.ipv6_router.is_some()
                            && i.ipv6_router_lifetime != 0))
            })
            .then_some(InterfaceKind::Ethernet)
    }

    /// Non-secret connection information for the current user.
    pub fn vpn_status(&self) -> Option<Status> {
        let c = self.vpn.as_ref()?;
        let (state, mtu) = self.observed_tunnel(c);
        let mut plan = c.plan.clone();
        plan.mtu = mtu;
        Some(Status {
            state,
            plan,
            sent: c.sent,
            received: c.received,
            handshake_age_ms: c.handshake.map(|t| self.tcp_now.saturating_sub(t)),
        })
    }

    /// Whether the selected interface for this destination is the active
    /// tunnel. This remains true while the peer is offline.
    pub fn vpn_routes(&self, ip: Ipv4Address) -> bool {
        self.vpn.as_ref().is_some_and(|c| c.plan.covers(ip))
    }

    fn change_tunnel_routes(&mut self) {
        self.reset_fetch_link();
        let c = self
            .vpn
            .as_ref()
            .expect("route transition with active profile");
        let local = c.interface.address;
        let full = c.plan.full_ipv4();
        if full {
            self.v6.reset_link();
        }
        for ep in &mut self.tcp {
            // Existing handles remain valid identifiers, but no pending
            // plaintext write can survive a route change.
            if ep.local_ip == local
                || ep.addresses6.map_or_else(
                    || c.plan.covers(ep.remote_ip) && ep.cb.state != TcpState::Listen,
                    |(_, remote)| full && !remote.is_loopback() && ep.cb.state != TcpState::Listen,
                )
            {
                ep.cb.state = TcpState::Closed;
                ep.rx = Default::default();
                ep.flow.pending = Vec::new();
                ep.timers = Default::default();
            }
        }
        self.tcp_accepted.retain(|(_, id)| {
            self.tcp
                .get(*id)
                .is_some_and(|ep| ep.cb.state != TcpState::Closed)
        });
        for ep in &mut self.udp {
            if ep.local_ip == local || ep.peer.is_some_and(|(ip, _)| c.plan.covers(ip)) {
                ep.open = false;
                ep.rx.clear();
            } else {
                ep.rx.retain(|datagram| !c.plan.covers(datagram.source_ip));
            }
        }
        self.pending_tx.clear();
        self.pending_arp.clear();
        self.network_changed = true;
    }

    pub(super) fn suspend_tunnel(&mut self) {
        if let Some(c) = &mut self.vpn {
            c.out.clear();
            c.pending.clear();
            c.arp_after = 0;
            if c.state != State::Blocked {
                self.network_changed |= c.state != State::Waiting;
                c.state = State::Waiting;
                c.retry = Some(self.tcp_now.saturating_add(6000));
            }
        }
    }

    pub(super) fn vpn_tick(&mut self) {
        let Some(path) = self.prepare_tunnel() else {
            return;
        };
        let Some(client) = &mut self.vpn else { return };
        let before = client.state;
        client.tick(self.tcp_now);
        self.network_changed |= before != client.state;
        self.flush_tunnel(path);
    }

    /// Route an IP packet before Ethernet encapsulation. A protected
    /// destination or a tunnel source must never fall through to L2.
    pub(super) fn via_tunnel(
        &mut self,
        src: Ipv4Address,
        dst: Ipv4Address,
        packet: &[u8],
    ) -> Option<bool> {
        let client = self.vpn.as_ref()?;
        let local = client.interface.address;
        if !client.plan.covers(dst) && src != local {
            return None;
        }
        if src != local || !client.allowed(dst) {
            return Some(false);
        }
        let Some(path) = self.prepare_tunnel() else {
            return Some(false);
        };
        let ok = self.vpn.as_mut().unwrap().send(self.tcp_now, packet);
        self.flush_tunnel(path);
        Some(ok)
    }
}

#[cfg(test)]
mod tests;
