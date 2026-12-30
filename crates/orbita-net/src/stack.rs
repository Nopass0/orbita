//! The network stack: interfaces, IPv4 configuration, routing, and RX
//! frame dispatch.
//!
//! The stack is transport-agnostic: a driver hands raw Ethernet frames to
//! [`NetworkStack::receive`] and gets [`StackEvent`]s back; outbound
//! packets returned by build helpers are the driver's to transmit.

mod dhcp4;
mod v6;
mod http;
mod fetch;
mod tunnel;
pub use fetch::{ConnectError, DnsAnswer, DnsFamily, FetchProgress, PrivateDns, PrivateTcp};
#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
pub use fetch::TlsStream;
pub use http::{HttpStatus, MAX_HTTP_DOCUMENT};

use crate::arp::{ArpCache, ArpOperation, ArpPacket};
use crate::ethernet::{EthernetFrame, EtherType, MacAddress};
use crate::icmp::{IcmpKind, IcmpMessage};
use crate::ipv4::{protocol, Ipv4Address, Ipv4Header};
use crate::isolated_link::VmLinkRole;
use crate::nic::{NicDriverKind, NicInfo};
use crate::tcp::{TcpFlags, TcpSegment};
use crate::tcp_socket::{find_endpoint, TcpEndpoint};
use crate::tcp_state::{SendPlan, TcpAction, TcpState};
use crate::udp::UdpDatagram;
use alloc::{collections::VecDeque, format, string::String, vec::Vec};
use core::net::Ipv6Addr;

/// Derive an RFC 4291 modified EUI-64 link-local address from a MAC.
pub fn link_local_from_mac(mac: MacAddress) -> Option<Ipv6Addr> {
    if mac == MacAddress::ZERO || mac.is_multicast() {
        return None;
    }
    let mut octets = [0u8; 16];
    octets[0] = 0xfe;
    octets[1] = 0x80;
    octets[8] = mac.0[0] ^ 0x02;
    octets[9] = mac.0[1];
    octets[10] = mac.0[2];
    octets[11] = 0xff;
    octets[12] = 0xfe;
    octets[13] = mac.0[3];
    octets[14] = mac.0[4];
    octets[15] = mac.0[5];
    Some(Ipv6Addr::from(octets))
}

/// Interface medium.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum InterfaceKind {
    Loopback,
    Ethernet,
    /// An authenticated, point-to-point IP link without Ethernet framing.
    Tunnel,
}

/// Maximum IP packet accepted on the current Ethernet drivers.
const ETHERNET_MTU: u16 = 1500;

/// One configured network interface.
#[derive(Debug, Clone)]
pub struct NetworkInterface {
    pub name: String,
    pub kind: InterfaceKind,
    pub mac: MacAddress,
    pub address: Ipv4Address,
    pub gateway: Option<Ipv4Address>,
    pub prefix: u8,
    pub up: bool,
    pub link_local: Option<Ipv6Addr>,
    /// Global address learned from a router advertisement and its prefix length.
    pub ipv6_global: Option<(Ipv6Addr, u8)>,
    /// Default IPv6 router and its lifetime in seconds.
    pub ipv6_router: Option<Ipv6Addr>,
    pub ipv6_router_lifetime: u16,
    /// IPv4 link MTU, updated from DHCP option 26.
    pub ipv4_mtu: u16,
    /// IPv6 link MTU, updated independently from router advertisements.
    pub ipv6_mtu: u16,
    /// Recursive IPv4 DNS servers in the current DHCPv4 lease (option 6).
    pub ipv4_dns: Vec<Ipv4Address>,
    /// Recursive DNS servers learned from RA RDNSS or DHCPv6.
    pub ipv6_dns: Vec<Ipv6Addr>,
}

impl NetworkInterface {
    pub fn loopback() -> Self {
        Self {
            name: String::from("lo"),
            kind: InterfaceKind::Loopback,
            mac: MacAddress::ZERO,
            address: Ipv4Address::LOCALHOST,
            gateway: None,
            prefix: 8,
            up: true,
            link_local: None,
            ipv6_global: None,
            ipv6_router: None,
            ipv6_router_lifetime: 0,
            ipv4_mtu: ETHERNET_MTU,
            ipv6_mtu: ETHERNET_MTU,
            ipv4_dns: Vec::new(),
            ipv6_dns: Vec::new(),
        }
    }

    /// Builds an Ethernet interface from a NIC inventory record.
    pub fn from_nic(nic: &NicInfo, address: Ipv4Address, gateway: Option<Ipv4Address>, prefix: u8) -> Self {
        let name = match nic.driver {
            NicDriverKind::Loopback => String::from("lo"),
            _ => format!("eth-{}", nic.pci_address),
        };
        Self {
            name,
            kind: InterfaceKind::Ethernet,
            mac: nic.mac,
            address,
            gateway,
            prefix,
            up: nic.status.is_up(),
            link_local: link_local_from_mac(nic.mac),
            ipv6_global: None,
            ipv6_router: None,
            ipv6_router_lifetime: 0,
            ipv4_mtu: ETHERNET_MTU,
            ipv6_mtu: ETHERNET_MTU,
            ipv4_dns: Vec::new(),
            ipv6_dns: Vec::new(),
        }
    }

    /// Configured summary, e.g. `eth0 10.0.2.15/24 gw=10.0.2.2 up`.
    pub fn summary(&self) -> String {
        format!(
            "{} {}/{} {}{}",
            self.name,
            self.address.text(),
            self.prefix,
            match self.gateway {
                Some(gw) => format!("gw={} ", gw.text()),
                None => String::new(),
            },
            if self.up { "up" } else { "down" }
        )
    }
}

/// Events surfaced by the stack to the rest of the kernel.
#[derive(Debug, Clone)]
pub enum StackEvent {
    ArpResolved { ip: Ipv4Address, mac: MacAddress },
    ArpRequestForUs { sender: Ipv4Address, target: Ipv4Address },
    IcmpEchoRequest { source: Ipv4Address, identifier: u16, sequence: u16 },
    IcmpEchoReply { source: Ipv4Address, sequence: u16 },
    UdpReceived { source: Ipv4Address, source_port: u16, destination_port: u16, payload_length: usize },
    TcpSegment { source: Ipv4Address, flags_text: String, destination_port: u16 },
    FrameDropped { reason: &'static str },
}

/// Poll-style readiness for one TCP or UDP endpoint.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SocketReadiness {
    /// A read returns data now, or the stream has reached EOF.
    pub readable: bool,
    /// A send can make progress now.
    pub writable: bool,
    /// The peer closed; unread data may still remain.
    pub hangup: bool,
    /// TCP urgent data is pending.
    pub priority: bool,
}

impl SocketReadiness {
    /// Bit 0 readable, bit 1 writable, bit 2 hangup, bit 3 urgent.
    pub fn bits(self) -> u8 {
        u8::from(self.readable) | (u8::from(self.writable) << 1) | (u8::from(self.hangup) << 2) | (u8::from(self.priority) << 3)
    }
}

/// One received UDP datagram.
#[derive(Debug, Clone)]
pub struct UdpReceived {
    pub source_ip: Ipv4Address,
    pub source_port: u16,
    pub payload: Vec<u8>,
}

/// A bound UDP endpoint owned by the socket layer.
#[derive(Debug)]
pub struct UdpEndpoint {
    /// Select the outgoing route for each peer when bound to INADDR_ANY.
    pub wildcard: bool,
    pub local_ip: Ipv4Address,
    pub local_port: u16,
    pub rx: Vec<UdpReceived>,
    /// When connected, accept datagrams from this source only.
    pub peer: Option<(Ipv4Address, u16)>,
    pub open: bool,
    pub ttl: u8,
    /// Multicast groups joined through the socket ABI.
    pub multicast: Vec<Ipv4Address>,
    /// Deliver sent multicast datagrams locally (IP_MULTICAST_LOOP).
    pub multicast_loop: bool,
}

/// An IPv4 packet waiting for the next hop's MAC address.
#[derive(Debug)]
struct PendingArp {
    next_hop: Ipv4Address,
    source_mac: MacAddress,
    packet: Vec<u8>,
}

// Backpressure can now return a suffix from the NIC's DMA and retry
// queues. Bound extra storage to two complete 128-frame RX rounds.
const MAX_PENDING_TX: usize = 256;
// One receive burst of Ethernet + IPv6 + TCP headers. Shorter IPv4
// acknowledgments reuse the same storage. Never retain payload-sized buffers.
const CONTROL_BYTES: usize = 14 + 40 + crate::tcp::HEADER_LEN;
const CONTROL_BUFFERS: usize = 128;

/// The kernel network stack.
#[derive(Debug)]
pub struct NetworkStack {
    pub interfaces: Vec<NetworkInterface>,
    pub arp: ArpCache,
    /// Ordered Ethernet frames waiting for the NIC or its retry FIFO.
    pub pending_tx: VecDeque<Vec<u8>>,
    control_buffers: Vec<Vec<u8>>,
    /// IPv4 packets held until their next hop answers ARP.
    pending_arp: Vec<PendingArp>,
    /// TCP endpoints (connections + listeners), stage D.2.
    pub tcp: Vec<TcpEndpoint>,
    /// Bound UDP endpoints.
    pub udp: Vec<UdpEndpoint>,
    /// DHCP client (stage D.1): Some once `dhcp_start` ran.
    pub dhcp: Option<crate::dhcp::DhcpClient>,
    /// True after the DHCP lease configured an interface (marker).
    pub dhcp_bound: bool,
    dhcp4_timers: dhcp4::Timers,
    dhcp_nonce: u32,
    /// DHCPv6 client (stateful IA_NA + stateless DNS).
    pub dhcp6: Option<crate::dhcpv6::Dhcp6Client>,
    /// True after a DHCPv6 lease/configuration was applied.
    pub dhcp6_bound: bool,
    dhcp6_next_ms: u64,
    dhcp6_interval_ms: u64,
    /// Explicit lab roles suppress automatic lease discovery.
    isolated_link: bool,
    /// Accepted child connections per listener, ready for `tcp_accept`.
    tcp_accepted: Vec<(usize, usize)>,
    /// Frames addressed to our own IP: software-looped back into
    /// `receive` by `tcp_pump` (no NIC round-trip).
    loopback_rx: Vec<Vec<u8>>,
    next_ip_id: u16,
    next_ephemeral: u16,
    tcp_isn: u32,
    tcp_now: u64,
    network_changed: bool,
    v6: v6::State,
    http: http::Service,
    fetch: fetch::Fetches,
    vpn: Option<alloc::boxed::Box<tunnel::Client>>,
}

impl NetworkStack {
    pub fn new() -> Self {
        let mut stack = Self {
            interfaces: Vec::new(),
            arp: ArpCache::new(),
            pending_tx: VecDeque::new(),
            control_buffers: Vec::new(),
            pending_arp: Vec::new(),
            tcp: Vec::new(),
            udp: Vec::new(),
            dhcp: None,
            dhcp_bound: false,
            dhcp4_timers: dhcp4::Timers::default(),
            dhcp_nonce: 0,
            dhcp6: None,
            dhcp6_bound: false,
            dhcp6_next_ms: 0,
            dhcp6_interval_ms: 0,
            isolated_link: false,
            tcp_accepted: Vec::new(),
            loopback_rx: Vec::new(),
            next_ip_id: 1,
            next_ephemeral: 49152,
            tcp_isn: 0x1D00_0000,
            tcp_now: 0,
            network_changed: false,
            v6: Default::default(),
            http: Default::default(),
            fetch: Default::default(),
            vpn: None,
        };
        stack.interfaces.push(NetworkInterface::loopback());
        stack
    }

    /// Adds an interface.
    pub fn add_interface(&mut self, interface: NetworkInterface) {
        self.interfaces.push(interface);
    }

    /// Apply a disposable VM role before network polling starts.
    /// Returns false without changes if DHCP has started, a role is set,
    /// or there is not exactly one active Ethernet interface.
    pub fn configure_vm_link(&mut self, role: VmLinkRole) -> bool {
        if self.isolated_link
            || self.dhcp.is_some()
            || self.dhcp_bound
            || self.dhcp6.is_some()
            || self.dhcp6_bound
        {
            return false;
        }
        let mut ethernet = self.interfaces.iter_mut().filter(|i| i.kind == InterfaceKind::Ethernet);
        let Some(interface) = ethernet.next() else { return false };
        if ethernet.next().is_some() || !interface.up {
            return false;
        }
        interface.address = role.address();
        interface.prefix = 24;
        interface.gateway = None;
        self.isolated_link = true;
        true
    }

    /// The interface holding `ip`, if any.
    pub fn interface_for(&self, ip: Ipv4Address) -> Option<&NetworkInterface> {
        if let Some(c) = &self.vpn && ip == c.interface.address {
            return Some(&c.interface);
        }
        self.interfaces.iter().find(|i| i.address.same_network(ip, i.prefix))
    }

    /// Routes a destination to the best interface + next hop.
    pub fn route(&self, destination: Ipv4Address) -> Option<(&NetworkInterface, Ipv4Address)> {
        if let Some(c) = &self.vpn && c.plan.covers(destination) {
            return Some((&c.interface, destination));
        }
        self.route_physical(destination)
    }

    fn route_physical(&self, destination: Ipv4Address) -> Option<(&NetworkInterface, Ipv4Address)> {
        for interface in &self.interfaces {
            if !interface.up {
                continue;
            }
            if interface.address.same_network(destination, interface.prefix) {
                return Some((interface, destination));
            }
        }
        // otherwise: default gateway of the first up interface
        for interface in &self.interfaces {
            if interface.up {
                if let Some(gw) = interface.gateway {
                    return Some((interface, gw));
                }
            }
        }
        None
    }

    /// Feeds one received Ethernet frame in; returns generated events and
    /// queues any replies in `pending_tx`.
    pub fn receive(&mut self, frame_data: &[u8]) -> Vec<StackEvent> {
        self.receive_frame(frame_data, false)
    }

    fn receive_frame(&mut self, frame_data: &[u8], loopback: bool) -> Vec<StackEvent> {
        self.network_changed = true;
        let mut events = Vec::new();
        let frame = match EthernetFrame::parse(frame_data) {
            Some(frame) => frame,
            None => {
                events.push(StackEvent::FrameDropped { reason: "short-frame" });
                return events;
            }
        };

        match frame.ether_type {
            EtherType::Arp => self.receive_arp(frame.payload, &mut events),
            EtherType::Ipv4 => self.receive_ipv4(frame.payload, &mut events, loopback, false),
            EtherType::Ipv6 => {
                if !loopback && self.vpn.as_ref().is_some_and(|c| c.plan.full_ipv4()) { return events; }
                if !self.input6(&frame, false) {
                    events.push(StackEvent::FrameDropped { reason: "ipv6-invalid-or-unsupported" });
                }
            }
            EtherType::Unknown(_) => events.push(StackEvent::FrameDropped { reason: "ethertype" }),
        }
        events
    }

    fn receive_arp(&mut self, payload: &[u8], events: &mut Vec<StackEvent>) {
        let packet = match ArpPacket::parse(payload) {
            Some(packet) => packet,
            None => {
                events.push(StackEvent::FrameDropped { reason: "arp-malformed" });
                return;
            }
        };
        // Learn whatever the sender claims.
        self.arp.insert(packet.sender_ip, packet.sender_mac);
        events.push(StackEvent::ArpResolved {
            ip: Ipv4Address::new(packet.sender_ip),
            mac: packet.sender_mac,
        });
        self.flush_pending_arp(packet.sender_ip);

        let target = Ipv4Address::new(packet.target_ip);
        let for_us = self.interfaces.iter().any(|i| i.address == target);
        if packet.operation == ArpOperation::Request && for_us {
            events.push(StackEvent::ArpRequestForUs {
                sender: Ipv4Address::new(packet.sender_ip),
                target,
            });
            let interface = self
                .interfaces
                .iter()
                .find(|i| i.address == target)
                .expect("checked above");
            let reply = packet.make_reply(interface.mac, packet.target_ip);
            let mut buf = [0u8; crate::arp::PACKET_LEN];
            if let Some(len) = reply.build(&mut buf) {
                let mut frame_buf = [0u8; 14 + crate::arp::PACKET_LEN];
                if let Some(total) = EthernetFrame::build(
                    packet.sender_mac,
                    interface.mac,
                    EtherType::Arp,
                    &buf[..len],
                    &mut frame_buf,
                ) {
                    self.enqueue_tx(frame_buf[..total].to_vec());
                }
            }
        }
    }

    fn receive_ipv4(&mut self, payload: &[u8], events: &mut Vec<StackEvent>, loopback: bool, tunnel: bool) {
        let header = match Ipv4Header::parse(payload) {
            Some(header) => header,
            None => {
                events.push(StackEvent::FrameDropped { reason: "ipv4-checksum" });
                return;
            }
        };
        if !loopback && (header.destination.is_loopback() || header.source.is_loopback()) {
            events.push(StackEvent::FrameDropped { reason: "loopback-on-wire" });
            return;
        }
        if !tunnel && !loopback && self.vpn.is_some() && self.tunnel_input(&header, payload, events) {
            return;
        }
        let is_local = tunnel || self
            .interfaces
            .iter()
            .any(|i| i.address == header.destination)
            || header.destination.is_broadcast()
            || header.destination.is_multicast();

        match header.protocol {
            protocol::ICMP => {
                if let Some(message) = IcmpMessage::parse(header.payload(payload)) {
                    match message.kind {
                        IcmpKind::EchoRequest if is_local => {
                            events.push(StackEvent::IcmpEchoRequest {
                                source: header.source,
                                identifier: message.identifier,
                                sequence: message.sequence,
                            });
                            if let Some(event) = self.build_echo_reply(&header, &message) {
                                events.push(event);
                            }
                        }
                        IcmpKind::EchoReply => events.push(StackEvent::IcmpEchoReply {
                            source: header.source,
                            sequence: message.sequence,
                        }),
                        _ => events.push(StackEvent::FrameDropped { reason: "icmp-kind" }),
                    }
                } else {
                    events.push(StackEvent::FrameDropped { reason: "icmp-malformed" });
                }
            }
            protocol::UDP => {
                if let Some(datagram) =
                    UdpDatagram::parse(header.payload(payload), header.source, header.destination, tunnel)
                {
                    events.push(StackEvent::UdpReceived {
                        source: header.source,
                        source_port: datagram.source_port,
                        destination_port: datagram.destination_port,
                        payload_length: datagram.payload.len(),
                    });
                    // Deliver to a bound endpoint (exact address, broadcast,
                    // or a joined multicast group).
                    for (id, endpoint) in self.udp.iter_mut().enumerate() {
                        if !endpoint.open || endpoint.local_port != datagram.destination_port {
                            continue;
                        }
                        if endpoint.peer.is_some_and(|peer| peer != (header.source, datagram.source_port)) {
                            continue;
                        }
                        let direct = (tunnel && endpoint.wildcard) || endpoint.local_ip == header.destination
                            || header.destination.is_broadcast();
                        let group = header.destination.is_multicast()
                            && (endpoint.multicast.contains(&header.destination)
                                || endpoint.local_ip == header.destination);
                        if !(direct || group) {
                            continue;
                        }
                        if self.fetch.udp.contains(&id) && (endpoint.rx.len() >= 4 || datagram.payload.len() > 1472) {
                            break;
                        }
                        endpoint.rx.push(UdpReceived {
                            source_ip: header.source,
                            source_port: datagram.source_port,
                            payload: datagram.payload.to_vec(),
                        });
                        break;
                    }
                    // DHCP client (stage D.1): server → client port 68.
                    if !tunnel && datagram.source_port == crate::dhcp::SERVER_PORT
                        && datagram.destination_port == crate::dhcp::CLIENT_PORT
                        && self.dhcp.is_some()
                    {
                        self.dhcp_input(datagram.payload);
                    }
                } else {
                    events.push(StackEvent::FrameDropped { reason: "udp-malformed" });
                }
            }
            protocol::TCP => {
                if let Some(segment) = TcpSegment::parse(header.payload(payload), header.source, header.destination) {
                    events.push(StackEvent::TcpSegment {
                        source: header.source,
                        flags_text: segment.flags.text(),
                        destination_port: segment.destination_port,
                    });
                    self.receive_tcp(&header, &segment);
                } else {
                    events.push(StackEvent::FrameDropped { reason: "tcp-checksum" });
                }
            }
            _ => events.push(StackEvent::FrameDropped { reason: "protocol" }),
        }
    }

    fn build_echo_reply(&mut self, request_header: &Ipv4Header, message: &IcmpMessage<'_>) -> Option<StackEvent> {
        let (ident, seq, payload) = IcmpMessage::echo_reply_for(message);
        let mut icmp_buf = [0u8; 8 + 64];
        let icmp_len = IcmpMessage::build_echo(IcmpKind::EchoReply, ident, seq, payload, &mut icmp_buf)?;

        let mut ip_buf = [0u8; 20];
        let ip_len = Ipv4Header::build(
            request_header.destination,
            request_header.source,
            protocol::ICMP,
            icmp_len,
            self.next_ip_id,
            64,
            &mut ip_buf,
        )?;
        self.next_ip_id = self.next_ip_id.wrapping_add(1);

        let dst_mac = self
            .arp
            .lookup(request_header.source.0)
            .unwrap_or(MacAddress::BROADCAST);
        let src_mac = self
            .interface_for(request_header.destination)
            .map(|i| i.mac)
            .unwrap_or(MacAddress::ZERO);

        let mut frame_buf = [0u8; 14 + 20 + 8 + 64];
        frame_buf[14..14 + ip_len].copy_from_slice(&ip_buf[..ip_len]);
        let end = 14 + ip_len + icmp_len;
        frame_buf[14 + ip_len..end].copy_from_slice(&icmp_buf[..icmp_len]);

        if let Some(sent) = self.via_tunnel(request_header.destination, request_header.source,
                                             &frame_buf[14..end]) {
            return sent.then_some(StackEvent::IcmpEchoReply {
                source: request_header.destination, sequence: seq,
            });
        }
        // Copy the assembled packet out first: `build` borrows the output
        // buffer mutably, so it cannot source from it in place.
        let packet = frame_buf[14..end].to_vec();
        let total = EthernetFrame::build(
            dst_mac,
            src_mac,
            EtherType::Ipv4,
            &packet,
            &mut frame_buf,
        )?;
        if !self.enqueue_tx(frame_buf[..total].to_vec()) { return None; }
        Some(StackEvent::IcmpEchoReply {
            source: request_header.destination,
            sequence: seq,
        })
    }

    /// Requeue held IPv4 packets once `resolved` has a MAC address.
    fn flush_pending_arp(&mut self, resolved: [u8; 4]) {
        let Some(mac) = self.arp.lookup(resolved) else { return };
        let mut index = 0;
        while index < self.pending_arp.len() {
            if self.pending_arp[index].next_hop.0 != resolved {
                index += 1;
                continue;
            }
            let pending = self.pending_arp.remove(index);
            let mut frame_buf = Vec::new();
            frame_buf.resize(14 + pending.packet.len(), 0);
            if let Some(total) = EthernetFrame::build(
                mac,
                pending.source_mac,
                EtherType::Ipv4,
                &pending.packet,
                &mut frame_buf,
            ) {
                self.enqueue_tx(frame_buf[..total].to_vec());
            }
        }
    }

    /// Queue an ARP request for `target` on the interface routing to it.
    pub fn send_arp_request(&mut self, target: Ipv4Address) -> bool {
        if self.vpn_routes(target) { return false; }
        self.arp_physical(target)
    }

    fn arp_physical(&mut self, target: Ipv4Address) -> bool {
        let Some((interface, _next_hop)) = self.route_physical(target) else {
            return false;
        };
        let our_mac = interface.mac;
        let our_ip = interface.address;
        let request = ArpPacket {
            operation: ArpOperation::Request,
            sender_mac: our_mac,
            sender_ip: our_ip.0,
            target_mac: MacAddress::ZERO,
            target_ip: target.0,
        };
        let mut buf = [0u8; crate::arp::PACKET_LEN];
        let Some(len) = request.build(&mut buf) else {
            return false;
        };
        let mut frame_buf = [0u8; 14 + crate::arp::PACKET_LEN];
        let Some(total) =
            EthernetFrame::build(MacAddress::BROADCAST, our_mac, EtherType::Arp, &buf[..len], &mut frame_buf)
        else {
            return false;
        };
        self.enqueue_tx(frame_buf[..total].to_vec())
    }

    /// Queue an ICMP echo request to `target` after resolving the next-hop MAC
    /// with [`NetworkStack::send_arp_request`].
    pub fn send_icmp_echo_request(&mut self, target: Ipv4Address, identifier: u16, sequence: u16) -> bool {
        let Some((src_ip, src_mac, hop)) = self.route(target).map(|(i, hop)| (i.address, i.mac, hop)) else {
            return false;
        };
        let mut icmp_buf = [0u8; 8 + 32];
        let icmp_len = match IcmpMessage::build_echo(
            IcmpKind::EchoRequest,
            identifier,
            sequence,
            b"orbita-ping-0123456789abcdef",
            &mut icmp_buf,
        ) {
            Some(len) => len,
            None => return false,
        };

        let mut ip_buf = [0u8; 20];
        let ip_len = match Ipv4Header::build(
            src_ip,
            target,
            protocol::ICMP,
            icmp_len,
            self.next_ip_id,
            64,
            &mut ip_buf,
        ) {
            Some(len) => len,
            None => return false,
        };
        self.next_ip_id = self.next_ip_id.wrapping_add(1);

        let mut frame_buf = [0u8; 14 + 20 + 8 + 32];
        let end = 14 + ip_len + icmp_len;
        frame_buf[14..14 + ip_len].copy_from_slice(&ip_buf[..ip_len]);
        frame_buf[14 + ip_len..end].copy_from_slice(&icmp_buf[..icmp_len]);
        if let Some(sent) = self.via_tunnel(src_ip, target, &frame_buf[14..end]) { return sent; }
        let Some(dst_mac) = self.arp.lookup(hop.0) else { return false; };
        let packet = frame_buf[14..end].to_vec();
        let Some(total) = EthernetFrame::build(dst_mac, src_mac, EtherType::Ipv4, &packet, &mut frame_buf) else {
            return false;
        };
        self.enqueue_tx(frame_buf[..total].to_vec())
    }

    fn enqueue_tx(&mut self, frame: Vec<u8>) -> bool {
        if self.blocked_egress(&frame) { return false; }
        self.enqueue_control(frame)
    }

    fn enqueue_control(&mut self, frame: Vec<u8>) -> bool {
        if self.pending_tx.len() >= MAX_PENDING_TX { return false; }
        self.pending_tx.push_back(frame);
        true
    }

    fn enqueue_bytes(&mut self, bytes: &[u8]) -> bool {
        if self.blocked_egress(bytes) { return false; }
        if self.pending_tx.len() >= MAX_PENDING_TX || self.pending_tx.try_reserve(1).is_err() {
            return false;
        }
        let mut frame = if bytes.len() <= CONTROL_BYTES {
            self.control_buffers.pop().unwrap_or_default()
        } else {
            Vec::new()
        };
        if frame.try_reserve_exact(bytes.len().max(CONTROL_BYTES)).is_err() { return false; }
        frame.extend_from_slice(bytes);
        self.pending_tx.push_back(frame);
        true
    }

    /// Send queued frames in FIFO order through a driver. The second
    /// argument recycles buffers only after the driver copied their bytes.
    /// Leave unaccepted frames queued. A blocked frame owned by the driver's
    /// retry FIFO must not be handed to the recycler.
    pub fn dispatch_tx(
        &mut self,
        send: impl FnOnce(&mut VecDeque<Vec<u8>>, &mut dyn FnMut(Vec<u8>)),
    ) {
        if self.pending_tx.is_empty() { return; }
        let buffers = &mut self.control_buffers;
        send(&mut self.pending_tx, &mut |mut frame| {
            if frame.capacity() == CONTROL_BYTES && buffers.len() < CONTROL_BUFFERS
                && buffers.try_reserve(1).is_ok()
            {
                frame.clear();
                buffers.push(frame);
            }
        });
    }

    /// Take one queued TX frame (caller transmits it through the NIC).
    pub fn take_tx_frame(&mut self) -> Option<Vec<u8>> {
        self.pending_tx.pop_front()
    }

    // -----------------------------------------------------------------------
    // TCP socket layer (stage D.2): demux → state machine → frame.
    // -----------------------------------------------------------------------

    /// Demuxes one inbound segment into an endpoint and executes the
    /// state machine's action. A SYN to a listener spawns the accepted
    /// child connection (with a fresh ISN — both sides' sequence spaces
    /// must be independent).
    fn receive_tcp(&mut self, header: &Ipv4Header, segment: &TcpSegment<'_>) {
        let Some(index) = find_endpoint(
            &self.tcp,
            header.destination,
            segment.destination_port,
            header.source,
            segment.source_port,
        ) else {
            // No socket for the tuple: silently drop (RST is a later
            // hardening step).
            return;
        };
        self.dispatch_tcp(index, header.destination, header.source, None, segment);
    }

    fn dispatch_tcp(&mut self, mut index: usize, local: Ipv4Address, remote: Ipv4Address,
                    addresses6: Option<(core::net::Ipv6Addr, core::net::Ipv6Addr)>, segment: &TcpSegment<'_>) {
        if self.tcp[index].cb.state == TcpState::Listen && segment.flags.has(TcpFlags::SYN) {
            // Seed the child's ISN before feeding the SYN so the Listen
            // branch answers from a proper sequence space.
            let isn = self.tcp_isn;
            self.tcp_isn = self.tcp_isn.wrapping_add(64_000);
            let mut child = TcpEndpoint {
                local_ip: local,
                addresses6,
                local_port: segment.destination_port,
                remote_ip: remote,
                remote_port: segment.source_port,
                cb: crate::tcp_state::TcpControlBlock::listen(),
                rx: VecDeque::new(),
                read_shutdown: false,
                urgent: Default::default(),
                flow: self.tcp[index].flow.clone(),
                send_limit: self.tcp[index].send_limit,
                timers: self.tcp[index].timers.clone(),
                parent: Some(index),
                ttl: self.tcp[index].ttl,
                direct_origin: false,
            };
            child.urgent.inline = self.tcp[index].urgent.inline;
            child.cb.snd_isn = isn;
            if self.http.listening_on(index) {
                let Some(id) = self.http.admit(&mut self.tcp, child, self.tcp_now) else { return };
                index = id;
            } else {
                index = self.tcp.len();
                self.tcp.push(child);
            }
        }

        let endpoint = &mut self.tcp[index];
        let previous = endpoint.cb.state;
        let receiving = matches!(
            endpoint.cb.state,
            TcpState::Established | TcpState::FinWait1 | TcpState::FinWait2
        );
        let in_order = segment.sequence == endpoint.cb.rcv_nxt;
        if (receiving || previous == TcpState::SynReceived) && in_order
            && !segment.flags.has(TcpFlags::RST) && !endpoint.prepare_receive(segment.payload.len()) {
            // Do not advance RCV.NXT past data we cannot retain.
            let plan = endpoint.ack_plan();
            self.emit_endpoint(index, plan, &[]);
            return;
        }
        let mut action = endpoint.cb.on_segment(
            segment.sequence,
            segment.acknowledgment,
            segment.flags,
            segment.payload.len(),
        );
        // The last handshake ACK can carry application data and FIN.
        let opened = matches!(action, TcpAction::Opened);
        if opened && (!segment.payload.is_empty() || segment.flags.has(TcpFlags::FIN)) {
            action = endpoint.cb.on_segment(
                segment.sequence, segment.acknowledgment, segment.flags, segment.payload.len(),
            );
        }
        if segment.flags.has(TcpFlags::RST) && endpoint.cb.state == TcpState::Closed {
            endpoint.flow.reset = true;
            endpoint.flow.pending.clear();
        }
        if previous == TcpState::Listen && segment.flags.has(TcpFlags::SYN) {
            endpoint.flow.update_window(segment.window, self.tcp_now);
        }
        let delivers_data = (receiving || opened) && in_order
            && !endpoint.read_shutdown
            && !segment.flags.has(TcpFlags::RST)
            && !segment.payload.is_empty();
        if segment.flags.has(TcpFlags::ACK) && in_order && (receiving || opened
            || matches!(previous, TcpState::CloseWait | TcpState::Closing | TcpState::LastAck)) {
            let flight = endpoint.timers.flight();
            if endpoint.cb.snd_nxt.wrapping_sub(segment.acknowledgment) as usize <= flight {
                endpoint.flow.update_window(segment.window, self.tcp_now);
                endpoint.timers.heard_peer(self.tcp_now);
                endpoint.timers.ack(segment.acknowledgment, self.tcp_now);
                if !opened { endpoint.flow.acknowledged(flight - endpoint.timers.flight()); }
            }
        }
        if previous == TcpState::SynSent && endpoint.cb.state == TcpState::Established {
            endpoint.flow.update_window(segment.window, self.tcp_now);
            endpoint.timers.heard_peer(self.tcp_now);
            endpoint.timers.ack(segment.acknowledgment, self.tcp_now);
        }
        if previous != endpoint.cb.state ||
            (previous == TcpState::TimeWait && segment.flags.has(TcpFlags::FIN)) {
            endpoint.timers.transition(endpoint.cb.state, self.tcp_now);
        }
        if (receiving || opened) && in_order && !endpoint.read_shutdown
            && segment.flags.has(TcpFlags::URG) && segment.urgent_pointer != 0 {
            endpoint.urgent.announce(endpoint.rx.len() + usize::from(segment.urgent_pointer) - 1);
        }
        if delivers_data {
            endpoint.rx.extend(segment.payload);
        }
        if opened {
            if let Some(parent) = endpoint.parent {
                self.tcp_accepted.push((parent, index));
            }
        }
        match action {
            TcpAction::Send(plan) => {
                if self.emit_endpoint(index, plan, &[]) {
                    self.tcp[index].timers.track(plan, &[], self.tcp_now);
                }
            }
            TcpAction::Opened | TcpAction::Closed | TcpAction::Drop => {}
        }
        if !self.tcp[index].flow.pending.is_empty() && self.tcp[index].timers.flight() == 0 {
            if self.flush_nagle(index) && self.tcp[index].flow.closing {
                self.tcp_close(index);
            }
        }
    }

    fn emit_endpoint(&mut self, id: usize, plan: SendPlan, data: &[u8]) -> bool {
        let ep = &self.tcp[id];
        let window = ep.window();
        let sent = if let Some((local, peer)) = ep.addresses6 {
            self.emit_tcp6(id, local, peer, plan, data)
        } else {
            self.tcp_emit(ep.local_ip, ep.local_port, ep.remote_ip, ep.remote_port,
                          plan, data, ep.ttl, window, ep.direct_origin)
        };
        if plan.flags.has(TcpFlags::ACK) {
            self.tcp[id].flow.advertised = sent.then_some((plan.acknowledgment, window));
        }
        sent
    }

    /// Builds one TCP segment (+IP +Ethernet) and dispatches it: frames to
    /// our own address loop back through `loopback_rx`, everything else
    /// goes to `pending_tx` (MAC via the ARP cache).
    fn tcp_emit(
        &mut self,
        src_ip: Ipv4Address,
        src_port: u16,
        dst_ip: Ipv4Address,
        dst_port: u16,
        plan: SendPlan,
        payload: &[u8],
        ttl: u8,
        window: u16,
        direct_origin: bool,
    ) -> bool {
        const MTU: usize = 14 + 20 + crate::tcp::HEADER_LEN + crate::tcp_flow::MSS;
        let mut frame_buf = [0u8; MTU];
        let mss = if plan.flags.has(TcpFlags::SYN) {
            self.interfaces.iter()
                .chain(self.vpn.iter().map(|c| &c.interface))
                .find(|i| i.up && i.kind != InterfaceKind::Loopback && i.address == src_ip)
                .map(|i| i.ipv4_mtu.clamp(68, ETHERNET_MTU) - 40)
        } else { None };
        let segment = &mut frame_buf[14 + 20..];
        let tcp_len = match TcpSegment::encode(
            src_port,
            dst_port,
            plan.sequence,
            plan.acknowledgment,
            plan.flags,
            window,
            mss,
            payload,
            segment,
        ) {
            Some(len) => len,
            None => return false,
        };
        TcpSegment::checksum_v4(src_ip, dst_ip, &mut segment[..tcp_len]);
        let ip_len = match Ipv4Header::build(
            src_ip,
            dst_ip,
            protocol::TCP,
            tcp_len,
            self.next_ip_id,
            ttl,
            &mut frame_buf[14..],
        ) {
            Some(len) => len,
            None => return false,
        };
        self.next_ip_id = self.next_ip_id.wrapping_add(1);

        if !direct_origin
            && let Some(sent) = self.via_tunnel(src_ip, dst_ip, &frame_buf[14..14 + ip_len + tcp_len])
        {
            return sent;
        }
        let loopback = self.interfaces.iter().any(|i| i.address == dst_ip);
        let (dst_mac, src_mac) = if loopback {
            let mac = self
                .interface_for(dst_ip)
                .map(|i| i.mac)
                .unwrap_or(MacAddress::ZERO);
            (mac, mac)
        } else {
            let src = self
                .interface_for(src_ip)
                .map(|i| i.mac)
                .unwrap_or(MacAddress::ZERO);
            // Every packet that reaches the NIC must use the physical
            // gateway, even when the gateway address is itself protected.
            let Some((_, next_hop)) = self.route_physical(dst_ip) else { return false };
            match self.arp.lookup(next_hop.0) {
                Some(mac) => (mac, src),
                None => {
                    // Hold the packet until ARP answers instead of sending it
                    // to the broadcast MAC (which a router discards).
                    let end = 14 + ip_len + tcp_len;
                    let packet = frame_buf[14..end].to_vec();
                    if self.pending_arp.len() >= 8 { self.pending_arp.remove(0); }
                    self.pending_arp.push(PendingArp { next_hop, source_mac: src, packet });
                    self.arp_physical(next_hop);
                    return true;
                }
            }
        };
        let end = 14 + ip_len + tcp_len;
        // The payload is already in place. Fill just the Ethernet header.
        if EthernetFrame::build(dst_mac, src_mac, EtherType::Ipv4, &[], &mut frame_buf[..14]).is_none() {
            return false;
        }
        if loopback {
            self.loopback_rx.push(frame_buf[..end].to_vec());
            true
        } else {
            self.enqueue_bytes(&frame_buf[..end])
        }
    }

    // -----------------------------------------------------------------------
    // DHCP client (stage D.1).
    // -----------------------------------------------------------------------

    /// Queues an Ethernet broadcast frame carrying a UDP datagram
    /// (255.255.255.255 — the DHCP transport).
    fn udp_broadcast_frame(
        &mut self,
        dhcp_source: Ipv4Address,
        source_port: u16,
        destination_port: u16,
        payload: &[u8],
    ) -> bool {
        let Some(interface) = self
            .interfaces
            .iter()
            .find(|i| i.kind == InterfaceKind::Ethernet && i.up)
            .cloned()
        else {
            return false;
        };
        let mut frame_buf = [0u8; 14 + 20 + 8 + 300];
        let udp_len = match crate::udp::UdpDatagram::build(
            dhcp_source,
            source_port,
            Ipv4Address::new([255, 255, 255, 255]),
            destination_port,
            payload,
            &mut frame_buf[14 + 20..],
        ) {
            Some(len) => len,
            None => return false,
        };
        let ip_len = match Ipv4Header::build(
            dhcp_source,
            Ipv4Address::new([255, 255, 255, 255]),
            protocol::UDP,
            udp_len,
            self.next_ip_id,
            64,
            &mut frame_buf[14..],
        ) {
            Some(len) => len,
            None => return false,
        };
        self.next_ip_id = self.next_ip_id.wrapping_add(1);
        let end = 14 + ip_len + udp_len;
        let packet = frame_buf[14..end].to_vec();
        // DHCP DISCOVER goes to the link-layer broadcast.
        let Some(total) = EthernetFrame::build(
            MacAddress::BROADCAST,
            interface.mac,
            EtherType::Ipv4,
            &packet,
            &mut frame_buf,
        ) else {
            return false;
        };
        self.enqueue_control(frame_buf[..total].to_vec())
    }

    /// Queues (or loops back) a unicast UDP datagram from a bound endpoint.
    fn udp_emit(
        &mut self,
        source_ip: Ipv4Address,
        source_port: u16,
        destination_ip: Ipv4Address,
        destination_port: u16,
        payload: &[u8],
        ttl: u8,
        multicast_loop: bool,
        lease: bool,
    ) -> bool {
        const FRAME_MAX: usize = 14 + 20 + 8 + 1472;
        if payload.len() > 1472 {
            return false;
        }
        let mut frame_buf = [0u8; FRAME_MAX];
        let Some(udp_len) = UdpDatagram::build(
            source_ip,
            source_port,
            destination_ip,
            destination_port,
            payload,
            &mut frame_buf[14 + 20..],
        ) else {
            return false;
        };
        let Some(ip_len) = Ipv4Header::build(
            source_ip,
            destination_ip,
            protocol::UDP,
            udp_len,
            self.next_ip_id,
            ttl,
            &mut frame_buf[14..],
        ) else {
            return false;
        };
        self.next_ip_id = self.next_ip_id.wrapping_add(1);
        let end = 14 + ip_len + udp_len;
        if !lease && let Some(sent) = self.via_tunnel(source_ip, destination_ip, &frame_buf[14..end]) {
            return sent;
        }
        let packet = frame_buf[14..end].to_vec();
        if destination_ip.is_multicast() {
            let multicast_mac = MacAddress::new([
                0x01,
                0x00,
                0x5e,
                destination_ip.0[1] & 0x7f,
                destination_ip.0[2],
                destination_ip.0[3],
            ]);
            let source_mac = self
                .interface_for(source_ip)
                .map(|i| i.mac)
                .unwrap_or(MacAddress::ZERO);
            let Some(total) = EthernetFrame::build(
                multicast_mac,
                source_mac,
                EtherType::Ipv4,
                &packet,
                &mut frame_buf,
            ) else {
                return false;
            };
            let frame = frame_buf[..total].to_vec();
            if self.pending_tx.len() >= MAX_PENDING_TX { return false; }
            if multicast_loop {
                self.loopback_rx.push(frame.clone());
            }
            return self.enqueue_tx(frame);
        }
        let loopback = self.interfaces.iter().any(|i| i.address == destination_ip);
        if loopback {
            let mac = self
                .interface_for(destination_ip)
                .map(|i| i.mac)
                .unwrap_or(MacAddress::ZERO);
            let Some(total) =
                EthernetFrame::build(mac, mac, EtherType::Ipv4, &packet, &mut frame_buf)
            else {
                return false;
            };
            self.loopback_rx.push(frame_buf[..total].to_vec());
            return true;
        }
        let source_mac = self
            .interface_for(source_ip)
            .map(|i| i.mac)
            .unwrap_or(MacAddress::ZERO);
        let next_hop = self.route_physical(destination_ip).map(|(_, hop)| hop).unwrap_or(destination_ip);
        match self.arp.lookup(next_hop.0) {
            Some(mac) => {
                let Some(total) =
                    EthernetFrame::build(mac, source_mac, EtherType::Ipv4, &packet, &mut frame_buf)
                else {
                    return false;
                };
                if lease { return self.enqueue_control(frame_buf[..total].to_vec()); }
                return self.enqueue_tx(frame_buf[..total].to_vec());
            }
            None if lease && self.vpn_routes(destination_ip) => {
                // DHCP renews on its own timer. Do not put unicast renewal
                // packets into the general pending queue under a VPN.
                self.arp_physical(next_hop);
                return false;
            }
            None => {
                if self.pending_arp.len() >= 8 {
                    self.pending_arp.remove(0);
                }
                self.pending_arp.push(PendingArp {
                    next_hop,
                    source_mac,
                    packet,
                });
                self.arp_physical(next_hop);
            }
        }
        true
    }

    /// Drains the software-loopback queue: every queued frame re-enters
    /// [`NetworkStack::receive`], which may queue more (bounded by the
    /// protocol's frame count, not by data size).
    pub fn tcp_pump(&mut self) {
        let mut steps = 0usize;
        while !self.loopback_rx.is_empty() && steps < 64 {
            let frame = self.loopback_rx.remove(0);
            if let Some(ip6) = EthernetFrame::parse(&frame).filter(|f| f.ether_type == EtherType::Ipv6) {
                self.network_changed = true;
                self.input6(&ip6, true);
            } else {
                let _ = self.receive_frame(&frame, true);
            }
            steps += 1;
        }
    }

    /// Opens a listening slot on `port` of the loopback interface and
    /// returns its endpoint id.
    pub fn tcp_listen(&mut self, port: u16) -> usize {
        let ip = self
            .interfaces
            .iter()
            .find(|i| i.kind == InterfaceKind::Loopback)
            .map(|i| i.address)
            .unwrap_or(Ipv4Address::LOCALHOST);
        self.tcp.push(TcpEndpoint::listener(ip, port));
        self.tcp.len() - 1
    }

    /// Opens a listening slot bound to one of our addresses (or the first
    /// Ethernet address for the unspecified address). Returns its id.
    pub fn tcp_listen_at(&mut self, address: Ipv4Address, port: u16) -> Option<usize> {
        if port == 0 {
            return None;
        }
        let local = if address == Ipv4Address::ZERO {
            self.interfaces
                .iter()
                .find(|i| i.kind == InterfaceKind::Ethernet)
                .or_else(|| self.interfaces.first())?
                .address
        } else if self.interfaces.iter().any(|i| i.address == address)
            || self.vpn.as_ref().is_some_and(|c| c.interface.address == address) {
            address
        } else {
            return None;
        };
        if self.tcp.iter().any(|ep| ep.local_ip == local && ep.local_port == port
            && ep.cb.state == TcpState::Listen) {
            return None;
        }
        self.tcp.push(TcpEndpoint::listener(local, port));
        Some(self.tcp.len() - 1)
    }

    /// Local address selected during bind or connect.
    pub fn tcp_local(&self, id: usize) -> Option<(Ipv4Address, u16)> {
        self.tcp.get(id).filter(|ep| ep.addresses6.is_none()).map(|ep| (ep.local_ip, ep.local_port))
    }

    /// Peer address of an established connection.
    pub fn tcp_peer(&self, id: usize) -> Option<(Ipv4Address, u16)> {
        self.tcp.get(id).filter(|ep| ep.addresses6.is_none()).map(|endpoint| (endpoint.remote_ip, endpoint.remote_port))
    }

    /// IPv4 TTL of a TCP endpoint.
    pub fn tcp_ttl(&self, id: usize) -> Option<u8> {
        self.tcp.get(id).map(|endpoint| endpoint.ttl)
    }

    /// Sets a TCP endpoint's TTL; zero and unknown ids are rejected.
    pub fn set_tcp_ttl(&mut self, id: usize, ttl: u8) -> bool {
        if ttl == 0 {
            return false;
        }
        match self.tcp.get_mut(id) {
            Some(endpoint) => {
                endpoint.ttl = ttl;
                true
            }
            None => false,
        }
    }

    /// IPv4 TTL of a bound UDP endpoint.
    pub fn udp_ttl(&self, id: usize) -> Option<u8> {
        self.udp.get(id).filter(|endpoint| endpoint.open).map(|endpoint| endpoint.ttl)
    }

    /// Sets a UDP endpoint's TTL; zero and unknown ids are rejected.
    pub fn set_udp_ttl(&mut self, id: usize, ttl: u8) -> bool {
        if ttl == 0 {
            return false;
        }
        match self.udp.get_mut(id) {
            Some(endpoint) if endpoint.open => {
                endpoint.ttl = ttl;
                true
            }
            _ => false,
        }
    }

    /// Joins a multicast group on a bound UDP endpoint.
    pub fn join_multicast(&mut self, id: usize, group: Ipv4Address) -> bool {
        if !group.is_multicast() {
            return false;
        }
        match self.udp.get_mut(id) {
            Some(endpoint) if endpoint.open => {
                if !endpoint.multicast.contains(&group) {
                    endpoint.multicast.push(group);
                }
                true
            }
            _ => false,
        }
    }

    /// Leaves a multicast group.
    pub fn leave_multicast(&mut self, id: usize, group: Ipv4Address) -> bool {
        match self.udp.get_mut(id) {
            Some(endpoint) if endpoint.open => {
                if let Some(position) = endpoint.multicast.iter().position(|entry| *entry == group) {
                    endpoint.multicast.remove(position);
                }
                true
            }
            _ => false,
        }
    }

    /// Whether sent multicast datagrams are delivered locally.
    pub fn multicast_loop(&self, id: usize) -> Option<bool> {
        self.udp
            .get(id)
            .filter(|endpoint| endpoint.open)
            .map(|endpoint| endpoint.multicast_loop)
    }

    /// Sets local multicast delivery for a UDP endpoint.
    pub fn set_multicast_loop(&mut self, id: usize, enabled: bool) -> bool {
        match self.udp.get_mut(id) {
            Some(endpoint) if endpoint.open => {
                endpoint.multicast_loop = enabled;
                true
            }
            _ => false,
        }
    }

    /// Active open to `(remote, remote_port)` from the interface routing
    /// there; returns the endpoint id after queueing the SYN.
    pub fn tcp_connect(&mut self, remote: Ipv4Address, remote_port: u16) -> Option<usize> {
        self.tcp_connect_ttl(remote, remote_port, 64)
    }

    /// Open a stream with the selected IPv4 TTL on the first SYN and all retries.
    pub fn tcp_connect_ttl(&mut self, remote: Ipv4Address, remote_port: u16, ttl: u8) -> Option<usize> {
        if ttl == 0 { return None; }
        let (interface, _) = self.route(remote)?;
        self.open_stream(interface.address, remote, None, remote_port, ttl, false)
    }

    /// Only the HTTP resolver supplies a name, parsed from the actual URL.
    /// Local policy can choose a different path from the IP-only decision
    /// without changing routing for literal addresses, DNS or other tabs.
    fn tcp_connect_origin(&mut self, remote: Ipv4Address, port: u16, host: &str) -> Option<usize> {
        if let Some(c) = &self.vpn {
            match c.plan.path(remote, Some(host)) {
                crate::vpn::Path::Unavailable => return None,
                crate::vpn::Path::Direct if c.plan.covers(remote) => {
                    let (iface, _) = self.route_physical(remote)?;
                    let local = iface.address;
                    if local == Ipv4Address::ZERO || local == c.interface.address {
                        return None;
                    }
                    return self.open_stream(local, remote, None, port, 64, true);
                }
                _ => {}
            }
        }
        self.tcp_connect(remote, port)
    }

    fn open_stream(&mut self, local_ip: Ipv4Address, remote: Ipv4Address,
                   addresses6: Option<(core::net::Ipv6Addr, core::net::Ipv6Addr)>,
                   remote_port: u16, ttl: u8, direct_origin: bool) -> Option<usize> {
        let local_port = self.next_ephemeral;
        self.next_ephemeral = self.next_ephemeral.wrapping_add(1).max(49152);
        let isn = self.tcp_isn;
        self.tcp_isn = self.tcp_isn.wrapping_add(64_000);
        let (cb, action) = crate::tcp_state::TcpControlBlock::active_open(isn);
        self.tcp.push(TcpEndpoint {
            local_ip,
            addresses6,
            local_port,
            remote_ip: remote,
            remote_port,
            cb,
            rx: VecDeque::new(),
            read_shutdown: false,
            urgent: Default::default(),
            flow: Default::default(),
            send_limit: u16::MAX as usize,
            timers: Default::default(),
            parent: None,
            ttl,
            direct_origin,
        });
        let id = self.tcp.len() - 1;
        if let TcpAction::Send(plan) = action {
            if !self.emit_endpoint(id, plan, &[]) {
                self.tcp.pop();
                return None;
            }
            self.tcp[id].timers.track(plan, &[], self.tcp_now);
        }
        Some(id)
    }

    /// Current state of an endpoint.
    pub fn tcp_state(&self, id: usize) -> TcpState {
        self.tcp.get(id).map(|e| e.cb.state).unwrap_or(TcpState::Closed)
    }

    /// Sends `data` on an established connection (v1: one segment,
    /// ≤512 bytes per call).
    pub fn tcp_send(&mut self, id: usize, data: &[u8]) -> bool {
        self.tcp_send_flags(id, data, false)
    }

    /// Configure the maximum number of unacknowledged stream bytes.
    pub fn tcp_set_send_limit(&mut self, id: usize, limit: usize) -> bool {
        let Some(ep) = self.tcp.get_mut(id) else { return false };
        if !(1..=65535).contains(&limit) { return false; }
        ep.send_limit = limit;
        true
    }

    /// Space for stream data before the peer must acknowledge more bytes.
    pub fn tcp_send_space(&self, id: usize) -> usize {
        self.tcp.get(id).map_or(0, |ep| {
            if ep.flow.closing { return 0; }
            ep.timers.available(ep.flow.allowance(ep.send_limit)).saturating_sub(ep.flow.pending.len())
        })
    }

    /// Enable immediate transmission of small writes and flush buffered bytes.
    pub fn tcp_nodelay(&mut self, id: usize, enabled: bool) -> bool {
        let Some(ep) = self.tcp.get_mut(id) else { return false };
        ep.flow.nodelay = enabled;
        if enabled { self.flush_nagle(id); }
        true
    }

    /// Set the unscaled receive limit and report changes to the peer.
    pub fn tcp_receive_limit(&mut self, id: usize, limit: u16) -> bool {
        let Some(ep) = self.tcp.get_mut(id) else { return false };
        if limit == 0 { return false; }
        ep.flow.receive_limit = limit;
        if ep.cb.state.can_send_data() {
            let plan = ep.ack_plan();
            self.emit_endpoint(id, plan, &[]);
        }
        true
    }

    fn flush_nagle(&mut self, id: usize) -> bool {
        let ep = &self.tcp[id];
        if ep.flow.pending.is_empty() { return true; }
        if !ep.cb.state.can_send_data() { return false; }
        let allowed = ep.timers.available(ep.flow.allowance(ep.send_limit));
        let n = ep.flow.pending.len().min(allowed);
        if n == 0 { return false; }
        let mut queued = core::mem::take(&mut self.tcp[id].flow.pending);
        if self.send_now(id, &queued[..n], false) { queued.drain(..n); }
        self.tcp[id].flow.pending = queued;
        self.tcp[id].flow.pending.is_empty()
    }

    /// Send an in-order payload, optionally marking its last byte urgent.
    pub fn tcp_send_flags(&mut self, id: usize, data: &[u8], urgent: bool) -> bool {
        let Some(endpoint) = self.tcp.get(id) else { return false };
        if endpoint.flow.closing || !endpoint.cb.state.can_send_data() || data.is_empty() || data.len() > 512
            || data.len() > self.tcp_send_space(id) {
            return false;
        }
        if !urgent && !endpoint.flow.nodelay && endpoint.timers.flight() != 0
            && endpoint.flow.pending.len() + data.len() < crate::tcp_flow::MSS {
            self.tcp[id].flow.pending.extend_from_slice(data);
            return true;
        }
        if !self.flush_nagle(id) { return false; }
        self.send_now(id, data, urgent)
    }

    fn send_now(&mut self, id: usize, data: &[u8], urgent: bool) -> bool {
        let endpoint = &self.tcp[id];
        let (sequence, acknowledgment) = endpoint.cb.send_header();
        let plan = SendPlan {
            flags: TcpFlags(TcpFlags::ACK | TcpFlags::PSH | if urgent { TcpFlags::URG } else { 0 }),
            sequence,
            acknowledgment,
        };
        let ok = self.emit_endpoint(id, plan, data);
        if ok {
            if let Some(endpoint) = self.tcp.get_mut(id) {
                endpoint.cb.data_sent(data.len());
                endpoint.timers.track(plan, data, self.tcp_now);
            }
        }
        ok
    }

    /// Drains the endpoint's receive buffer.
    pub fn tcp_take_rx(&mut self, id: usize) -> Vec<u8> {
        let mut out = Vec::new();
        if let Some(endpoint) = self.tcp.get_mut(id) {
            if endpoint.normal().len() != endpoint.rx.len() {
                out.resize(endpoint.normal().len(), 0);
                self.tcp_read(id, &mut out);
            } else {
                let urgent = endpoint.urgent.pending(endpoint.rx.len());
                endpoint.urgent.consume(endpoint.rx.len());
                out = core::mem::take(&mut endpoint.rx).into();
                if !out.is_empty() { self.update_receive_window(id, urgent); }
            }
        }
        out
    }

    /// Copies at most `buf.len()` bytes from endpoint `id` in stream order.
    ///
    /// Returns the copied byte count. An empty slice or an unknown endpoint
    /// returns zero without changing any receive queue. The unread suffix
    /// stays queued for the next call; unused output bytes stay unchanged.
    pub fn tcp_read(&mut self, id: usize, buf: &mut [u8]) -> usize {
        self.consume_tcp(id, buf.len(), |parts| Self::copy_tcp(parts, buf))
    }

    fn copy_tcp([first, second]: [&[u8]; 2], buf: &mut [u8]) {
        let (head, tail) = buf.split_at_mut(first.len());
        head.copy_from_slice(first);
        tail[..second.len()].copy_from_slice(second);
    }

    /// Consume both slices as one bounded read. The callback cannot retain
    /// them or re-enter the stack. Drop the prefix and update the window once.
    fn consume_tcp(&mut self, id: usize, limit: usize, receive: impl FnOnce([&[u8]; 2])) -> usize {
        let Some(endpoint) = self.tcp.get_mut(id) else { return 0 };
        let parts = endpoint.normal_slices(limit);
        let n = parts[0].len() + parts[1].len();
        if n != 0 {
            receive(parts);
            let consumed = n + endpoint.urgent.skip();
            let urgent = consumed != n || endpoint.urgent.pending(endpoint.rx.len());
            endpoint.urgent.consume(consumed);
            drop(endpoint.rx.drain(..consumed));
            self.update_receive_window(id, urgent);
        }
        n
    }

    /// Deliver both parts of one read to an incremental decoder. Stop on
    /// the first error. Even a complete HTTP message must check any trailing
    /// bytes in the second part before its connection can be reused.
    fn feed_tcp<T>(
        &mut self,
        id: usize,
        limit: usize,
        mut feed: impl FnMut(&[u8]) -> Result<T, &'static str>,
    ) -> Result<Option<T>, &'static str> {
        let mut result = Ok(None);
        self.consume_tcp(id, limit, |parts| {
            for part in parts {
                if !part.is_empty() {
                    result = feed(part).map(Some);
                    if result.is_err() { break; }
                }
            }
        });
        result
    }

    fn update_receive_window(&mut self, id: usize, urgent: bool) {
        let ep = &self.tcp[id];
        if !matches!(ep.cb.state, TcpState::Established | TcpState::FinWait1 | TcpState::FinWait2) {
            return;
        }
        // Incoming data already triggered an ACK. Piggyback the free space
        // on the next ACK if that one was queued and the sender can still
        // use at least half the window and two full-sized segments.
        if !urgent && ep.flow.advertised.is_some_and(|(ack, space)| {
            ack == ep.cb.rcv_nxt && space >= ep.flow.receive_limit.div_ceil(2)
                && space >= 2 * (ETHERNET_MTU - 40)
        }) {
            return;
        }
        self.emit_endpoint(id, ep.ack_plan(), &[]);
    }

    /// Copies at most `buf.len()` queued bytes without consuming them.
    pub fn tcp_peek(&self, id: usize, buf: &mut [u8]) -> usize {
        let Some(endpoint) = self.tcp.get(id) else { return 0 };
        let parts = endpoint.normal_slices(buf.len());
        Self::copy_tcp(parts, buf);
        parts[0].len() + parts[1].len()
    }

    /// A single snapshot for MSG_PEEK | MSG_WAITALL, including short EOF.
    pub fn tcp_peek_ready(&self, id: usize, requested: usize) -> Option<bool> {
        let endpoint = self.tcp.get(id)?;
        Some(endpoint.normal().len() >= requested || endpoint.at_boundary() || endpoint.window() == 0)
    }

    /// Return the latest marked byte without advancing the regular stream.
    pub fn tcp_urgent(&mut self, id: usize, peek: bool) -> Option<u8> {
        self.tcp.get_mut(id)?.take_urgent(peek)
    }

    /// Select whether urgent bytes appear in the normal stream.
    pub fn tcp_inline(&mut self, id: usize, inline: bool) -> bool {
        let Some(ep) = self.tcp.get_mut(id) else { return false };
        ep.urgent.inline = inline;
        true
    }

    /// Abort a connected stream without sending buffered data or FIN.
    pub fn tcp_abort(&mut self, id: usize) -> bool {
        let Some(ep) = self.tcp.get(id) else { return false };
        if matches!(ep.cb.state, TcpState::Listen | TcpState::SynSent | TcpState::Closed) {
            return self.tcp_release(id);
        }
        if ep.cb.state != TcpState::TimeWait {
            let mut reset = ep.ack_plan();
            reset.flags = reset.flags.set(TcpFlags::RST);
            self.emit_endpoint(id, reset, &[]);
        }
        let ep = &mut self.tcp[id];
        ep.cb.state = TcpState::Closed;
        ep.rx = VecDeque::new();
        ep.flow.pending = Vec::new();
        ep.timers = Default::default();
        self.network_changed = true;
        true
    }

    /// Whether a graceful close still has queued data or an unacknowledged FIN.
    pub fn tcp_lingering(&self, id: usize) -> bool {
        self.tcp.get(id).is_some_and(|ep| ep.cb.state != TcpState::Closed
            && (!ep.flow.pending.is_empty() || ep.timers.flight() != 0))
    }

    /// Report a peer reset separately from an orderly end of stream.
    pub fn tcp_reset(&self, id: usize) -> bool {
        self.tcp.get(id).is_some_and(|ep| ep.flow.reset)
    }

    /// Configure idle probing in seconds. Zero idle disables probes.
    pub fn tcp_keepalive(&mut self, id: usize, idle: u32, interval: u32, count: u8) -> bool {
        let Some(ep) = self.tcp.get_mut(id) else { return false };
        if idle != 0 && (interval == 0 || count == 0) { return false; }
        ep.timers.set_keepalive(self.tcp_now, idle, interval, count);
        true
    }

    /// Earliest absolute network timer, in the same clock domain as tcp_tick.
    pub fn network_deadline(&self) -> Option<u64> {
        self.tcp.iter().filter(|ep| ep.cb.state != TcpState::Closed).flat_map(|ep| {
            ep.timers.next_deadline(ep.cb.state).into_iter()
                .chain(ep.flow.persist.filter(|_| ep.cb.state == TcpState::Established))
        }).chain(self.http.deadline()).chain(self.idle_fetch_deadline())
          .chain(self.dhcp4_timers.next)
          .chain((self.dhcp6.is_some() && !self.dhcp6_bound).then_some(self.dhcp6_next_ms))
          .min()
    }

    /// Consume the activity latch when entering a blocking network wait.
    pub fn take_network_change(&mut self) -> bool {
        core::mem::take(&mut self.network_changed) || !self.loopback_rx.is_empty()
    }

    /// Advance the oldest outstanding segment and TIME_WAIT from the hardware clock.
    pub fn tcp_tick(&mut self, now: u64) {
        use crate::tcp_timers::Due;
        self.tcp_now = self.tcp_now.max(now);
        if self.vpn.is_some() { self.vpn_tick(); }
        for id in 0..self.tcp.len() {
            let ep = &mut self.tcp[id];
            if ep.cb.state == TcpState::Closed { continue; }
            let mut due = ep.timers.due(self.tcp_now);
            if matches!(due, Due::Retry(_, _)) {
                ep.flow.loss(ep.timers.flight());
            }
            if matches!(due, Due::None) && ep.cb.state == TcpState::Established
                && ep.flow.persist.is_some_and(|t| self.tcp_now >= t) {
                ep.flow.persist = Some(self.tcp_now.saturating_add(5000));
                let mut probe = ep.ack_plan();
                probe.sequence = probe.sequence.wrapping_sub(1);
                due = Due::Retry(probe, Vec::new());
            }
            if matches!(due, Due::None) && ep.cb.state == TcpState::Established {
                let (seq, ack) = ep.cb.send_header();
                due = ep.timers.probe(self.tcp_now, seq, ack);
            }
            if !matches!(due, Due::None) { self.network_changed = true; }
            match due {
                Due::None => {}
                Due::Close => {
                    ep.cb.state = TcpState::Closed;
                    self.tcp_accepted.retain(|(_, child)| *child != id);
                }
                Due::Retry(mut plan, data) => {
                    if plan.flags.has(TcpFlags::ACK) {
                        plan.acknowledgment = ep.cb.rcv_nxt;
                    }
                    self.emit_endpoint(id, plan, &data);
                }
            }
        }
        self.dhcp4_tick(self.tcp_now);
        self.dhcp6_tick(self.tcp_now);
        self.http_tick();
        self.reap_fetches();
    }

    /// Whether the connection exhausted its retransmission budget.
    pub fn tcp_timed_out(&self, id: usize) -> bool {
        self.tcp.get(id).is_some_and(|ep| ep.timers.timed_out)
    }

    /// Takes one accepted connection from a listener.
    pub fn tcp_accept(&mut self, listener: usize) -> Option<usize> {
        let position = self.tcp_accepted.iter().position(|(l, _)| *l == listener)?;
        let (_, child) = self.tcp_accepted.remove(position);
        self.tcp[child].parent = None;
        Some(child)
    }

    /// True only after all pre-FIN data has been consumed, or a local
    /// read shutdown. An empty live queue is not EOF.
    pub fn tcp_eof(&self, id: usize) -> Option<bool> {
        let ep = self.tcp.get(id)?;
        Some(ep.read_shutdown || (ep.normal().is_empty() && matches!(ep.cb.state,
            TcpState::CloseWait | TcpState::Closing | TcpState::LastAck
                | TcpState::TimeWait | TcpState::Closed)))
    }

    /// Poll readiness for a TCP stream or listener.
    ///
    /// Returns `None` for an unknown id and for a fully released (`Closed`)
    /// endpoint, so callers can report a POSIX `POLLNVAL`. A listener is
    /// readable while an accepted child is waiting.
    pub fn tcp_readiness(&self, id: usize) -> Option<SocketReadiness> {
        let endpoint = self.tcp.get(id)?;
        if endpoint.cb.state == TcpState::Listen {
            return Some(SocketReadiness {
                readable: self.tcp_accepted.iter().any(|(listener, _)| *listener == id),
                writable: false,
                hangup: false,
                priority: false,
            });
        }
        if endpoint.cb.state == TcpState::Closed {
            return None;
        }
        let eof = self.tcp_eof(id)?;
        Some(SocketReadiness {
            readable: eof || !endpoint.normal().is_empty(),
            writable: endpoint.cb.state.can_send_data() && self.tcp_send_space(id) > 0,
            hangup: eof,
            priority: endpoint.urgent.pending(endpoint.rx.len()),
        })
    }

    /// Poll readiness for a bound UDP endpoint. Closed or unknown ids return
    /// `None`; a live endpoint is always writable.
    pub fn udp_readiness(&self, id: usize) -> Option<SocketReadiness> {
        if id & v6::UDP6 != 0 { return self.udp6_ready(id); }
        let endpoint = self.udp.get(id).filter(|endpoint| endpoint.open)?;
        Some(SocketReadiness {
            readable: !endpoint.rx.is_empty(),
            writable: true,
            hangup: false,
                priority: false,
        })
    }

    /// Shut down one or both directions. A write shutdown sends FIN once.
    pub fn tcp_shutdown(&mut self, id: usize, read: bool, write: bool) -> bool {
        if !read && !write { return false; }
        let state = self.tcp_state(id);
        if matches!(state, TcpState::Listen | TcpState::SynSent | TcpState::SynReceived | TcpState::Closed) {
            return false;
        }
        if write && state.can_send_data() && !self.tcp_close(id) {
            return false;
        }
        if read {
            self.tcp[id].read_shutdown = true;
            self.tcp[id].rx = VecDeque::new();
            self.tcp[id].urgent = Default::default();
        }
        true
    }

    /// Release the last handle. Cancel an unfinished connect or send FIN,
    /// and stop retaining incoming data for a reader that no longer exists.
    pub fn tcp_release(&mut self, id: usize) -> bool {
        let Some(ep) = self.tcp.get_mut(id) else { return false };
        ep.read_shutdown = true;
        ep.rx = VecDeque::new();
        match ep.cb.state {
            TcpState::SynSent | TcpState::SynReceived => {
                ep.cb.state = TcpState::Closed;
                ep.timers = Default::default();
                true
            }
            TcpState::Listen | TcpState::Established | TcpState::CloseWait => self.tcp_close(id),
            _ => true,
        }
    }

    /// Active close (FIN) or release a listener and its unaccepted children.
    pub fn tcp_close(&mut self, id: usize) -> bool {
        if id >= self.tcp.len() { return false; }
        if !self.flush_nagle(id) {
            self.tcp[id].flow.closing = true;
            return true;
        }
        let Some(endpoint) = self.tcp.get_mut(id) else { return false };
        if endpoint.cb.state == TcpState::Listen {
            endpoint.cb.state = TcpState::Closed;
            self.tcp_accepted.retain(|(parent, _)| *parent != id);
            for child in &mut self.tcp {
                if child.parent == Some(id) {
                    child.cb.state = TcpState::Closed;
                    child.rx = VecDeque::new();
                    child.timers = Default::default();
                }
            }
            return true;
        }
        let previous = endpoint.cb;
        let action = endpoint.cb.close();
        if let TcpAction::Send(plan) = action {
            if self.emit_endpoint(id, plan, &[]) {
                self.tcp[id].timers.track(plan, &[], self.tcp_now);
                true
            } else {
                self.tcp[id].cb = previous;
                false
            }
        } else {
            false
        }
    }

    // -----------------------------------------------------------------------
    // UDP socket layer
    // -----------------------------------------------------------------------

    /// Binds a UDP endpoint to one of our addresses (zero = first Ethernet)
    /// and a nonzero port. Returns its id.
    pub fn udp_bind(&mut self, address: Ipv4Address, port: u16) -> Option<usize> {
        if self.vpn.as_ref().is_some_and(|c| port == c.port) { return None; }
        if port == 0 {
            return None;
        }
        let local = if address == Ipv4Address::ZERO {
            self.interfaces
                .iter()
                .find(|i| i.kind == InterfaceKind::Ethernet)
                .or_else(|| self.interfaces.first())?
                .address
        } else if self.interfaces.iter().any(|i| i.address == address)
            || self.vpn.as_ref().is_some_and(|c| c.interface.address == address) {
            address
        } else {
            return None;
        };
        if self.udp.iter().any(|endpoint| endpoint.open && endpoint.local_port == port) {
            return None;
        }
        self.udp.push(UdpEndpoint {
            wildcard: address == Ipv4Address::ZERO,
            local_ip: local,
            local_port: port,
            rx: Vec::new(),
            open: true,
            peer: None,
            ttl: 64,
            multicast: Vec::new(),
            multicast_loop: true,
        });
        Some(self.udp.len() - 1)
    }

    /// Restrict a socket to one peer, including already queued datagrams.
    pub fn udp_connect(&mut self, id: usize, address: Ipv4Address, port: u16) -> bool {
        let Some(ep) = self.udp.get_mut(id).filter(|ep| ep.open) else { return false };
        if port == 0 { return false; }
        ep.peer = Some((address, port));
        ep.rx.retain(|packet| packet.source_ip == address && packet.source_port == port);
        true
    }

    /// Connected peer of a live UDP endpoint, if `udp_connect` was called.
    pub fn udp_peer(&self, id: usize) -> Option<(Ipv4Address, u16)> {
        self.udp.get(id).filter(|endpoint| endpoint.open).and_then(|endpoint| endpoint.peer)
    }

    /// Releases a UDP endpoint and its queued datagrams.
    pub fn udp_close(&mut self, id: usize) -> bool {
        if id & v6::UDP6 != 0 { return self.udp6_close(id); }
        match self.udp.get_mut(id) {
            Some(endpoint) => {
                endpoint.open = false;
                endpoint.rx.clear();
                true
            }
            None => false,
        }
    }

    /// Sends one datagram from a bound endpoint.
    pub fn udp_send_to(
        &mut self,
        id: usize,
        destination: Ipv4Address,
        port: u16,
        payload: &[u8],
    ) -> bool {
        let Some(endpoint) = self.udp.get(id) else { return false };
        if !endpoint.open {
            return false;
        }
        let source_ip = if endpoint.wildcard && self.vpn_routes(destination) {
            self.vpn.as_ref().unwrap().interface.address
        } else { endpoint.local_ip };
        self.udp_emit(source_ip, endpoint.local_port, destination, port, payload, endpoint.ttl, endpoint.multicast_loop, false)
    }

    /// Takes the oldest datagram: (copied length, source address, source
    /// port). A short buffer truncates the datagram as UDP allows.
    pub fn udp_recv(
        &mut self,
        id: usize,
        buffer: &mut [u8],
    ) -> Option<(usize, Ipv4Address, u16)> {
        let result = self.udp_peek(id, buffer)?;
        self.udp[id].rx.remove(0);
        Some(result)
    }

    /// Copy the front datagram without consuming it, even on truncation.
    pub fn udp_peek(
        &self,
        id: usize,
        buffer: &mut [u8],
    ) -> Option<(usize, Ipv4Address, u16)> {
        let endpoint = self.udp.get(id).filter(|endpoint| endpoint.open)?;
        let packet = endpoint.rx.first()?;
        let count = packet.payload.len().min(buffer.len());
        buffer[..count].copy_from_slice(&packet.payload[..count]);
        Some((count, packet.source_ip, packet.source_port))
    }

    /// Sends one DNS A query from a bound UDP endpoint.
    pub fn dns_send(
        &mut self,
        endpoint: usize,
        server: Ipv4Address,
        server_port: u16,
        id: u16,
        host: &str,
    ) -> bool {
        let mut packet = [0u8; 512];
        let Some(length) = crate::dns::build_query(id, host, &mut packet) else {
            return false;
        };
        self.udp_send_to(endpoint, server, server_port, &packet[..length])
    }

    /// Sends one DNS query of `qtype` from a bound UDP endpoint.
    pub fn dns_send_type(
        &mut self,
        endpoint: usize,
        server: Ipv4Address,
        server_port: u16,
        id: u16,
        host: &str,
        qtype: u16,
    ) -> bool {
        self.dns_send_type_edns(endpoint, server, server_port, id, host, qtype, false, &[])
    }

    /// Sends one DNS query of `qtype` with EDNS0 DO bit and raw EDNS options.
    #[allow(clippy::too_many_arguments)]
    pub fn dns_send_type_edns(
        &mut self,
        endpoint: usize,
        server: Ipv4Address,
        server_port: u16,
        id: u16,
        host: &str,
        qtype: u16,
        dnssec_ok: bool,
        options: &[(u16, &[u8])],
    ) -> bool {
        let mut packet = [0u8; 512];
        let Some(length) =
            crate::dns::build_query_type_edns(id, host, qtype, dnssec_ok, options, &mut packet)
        else {
            return false;
        };
        self.udp_send_to(endpoint, server, server_port, &packet[..length])
    }

    /// Takes a matching DNS response and encodes matching records into `out`.
    /// Returns the byte count, or None when no matching response arrived.
    pub fn dns_take_records(
        &mut self,
        endpoint: usize,
        id: u16,
        qtype: u16,
        out: &mut [u8],
    ) -> Option<usize> {
        loop {
            let mut packet = [0u8; 512];
            let (length, _, _) = self.udp_recv(endpoint, &mut packet)?;
            if let Some(used) = crate::dns::parse_records(id, &packet[..length], qtype, out) {
                return Some(used);
            }
        }
    }

    /// Takes a matching DNS response from the endpoint; unrelated datagrams
    /// are discarded.
    pub fn dns_take(&mut self, endpoint: usize, id: u16) -> Option<Ipv4Address> {
        loop {
            let mut packet = [0u8; 512];
            let (length, _, _) = self.udp_recv(endpoint, &mut packet)?;
            if let Some(address) = crate::dns::parse_response(id, &packet[..length]) {
                return Some(address);
            }
        }
    }

    /// Boot summary for the kernel log.
    pub fn summary(&self) -> String {
        let mut out = format!("net: interfaces={}", self.interfaces.len());
        for interface in &self.interfaces {
            out.push_str(&format!(" [{}]", interface.summary()));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn warmed_ack_burst_reuses_every_buffer_and_keeps_sequence_window_and_flags() {
        let mut stack = stack_with_nic();
        let local = Ipv4Address::new([10, 0, 2, 15]);
        let peer = Ipv4Address::new([10, 0, 2, 2]);
        let gateway = MacAddress::new([2, 1, 2, 3, 4, 5]);
        stack.arp.insert(peer.0, gateway);
        let mut buffers = Vec::new();
        for round in 0..3 {
            for i in 0..CONTROL_BUFFERS {
                let plan = SendPlan {
                    sequence: 700 + round,
                    acknowledgment: 12_345 + i as u32,
                    flags: TcpFlags(TcpFlags::ACK),
                };
                assert!(stack.tcp_emit(local, 5123, peer, 443, plan, &[], 64, (49152 - i) as u16, false));
                let bytes = stack.pending_tx.back().unwrap();
                if round == 0 {
                    buffers.push(bytes.as_ptr());
                } else {
                    assert!(buffers.contains(&bytes.as_ptr()));
                }
                let frame = EthernetFrame::parse(bytes).unwrap();
                assert_eq!(frame.destination, gateway);
                let tcp = TcpSegment::parse(&frame.payload[20..], local, peer).unwrap();
                assert_eq!(tcp.sequence, plan.sequence);
                assert_eq!(tcp.acknowledgment, plan.acknowledgment);
                assert_eq!(tcp.flags, plan.flags);
                assert_eq!(tcp.window, (49152 - i) as u16);
                assert!(tcp.payload.is_empty());
            }
            assert!(stack.control_buffers.is_empty());
            stack.dispatch_tx(|queue, recycle| {
                for _ in 0..3 { recycle(queue.pop_front().unwrap()); }
            });
            assert_eq!(stack.pending_tx.len(), CONTROL_BUFFERS - 3);
            assert_eq!(stack.control_buffers.len(), 3);
            stack.dispatch_tx(|queue, recycle| {
                while let Some(bytes) = queue.pop_front() { recycle(bytes); }
            });
            assert_eq!(stack.control_buffers.len(), CONTROL_BUFFERS);
        }
        assert!(stack.enqueue_bytes(&[0x5a; 512]));
        stack.dispatch_tx(|queue, recycle| recycle(queue.pop_front().unwrap()));
        assert_eq!(stack.control_buffers.len(), CONTROL_BUFFERS);
        assert!(stack.control_buffers.iter().all(|v| v.capacity() == CONTROL_BYTES && v.is_empty()));
    }

    #[test]
    fn nic_backpressure_bounds_new_work_and_preserves_the_entire_accepted_prefix() {
        let mut stack = stack_with_nic();
        let peer = Ipv4Address::new([10, 0, 2, 2]);
        for i in 0..MAX_PENDING_TX {
            assert!(stack.enqueue_tx(vec![i as u8; 60]));
        }
        assert!(!stack.send_arp_request(peer));
        assert_eq!(stack.pending_tx.len(), MAX_PENDING_TX);
        assert_eq!(stack.take_tx_frame(), Some(vec![0; 60]));
        assert!(stack.send_arp_request(peer));
        for i in 1..MAX_PENDING_TX {
            assert_eq!(stack.take_tx_frame(), Some(vec![i as u8; 60]));
        }
        let request = stack.take_tx_frame().unwrap();
        assert_eq!(EthernetFrame::parse(&request).unwrap().ether_type, EtherType::Arp);
        assert!(stack.pending_tx.is_empty());
    }

    pub(super) fn nic() -> NicInfo {
        NicInfo {
            pci_address: String::from("00:02.0"),
            driver: NicDriverKind::IntelE1000,
            mac: MacAddress::new([0x52, 0x54, 0x00, 0x12, 0x34, 0x56]),
            status: crate::nic::NicStatus::Up { speed_mbps: 1000 },
        }
    }

    pub(super) fn stack_with_nic() -> NetworkStack {
        let mut stack = NetworkStack::new();
        stack.add_interface(NetworkInterface::from_nic(
            &nic(),
            Ipv4Address::new([10, 0, 2, 15]),
            Some(Ipv4Address::new([10, 0, 2, 2])),
            24,
        ));
        stack
    }

    #[test]
    fn remote_icmp_uses_gateway_mac_without_changing_ip_destination() {
        let mut stack = stack_with_nic();
        let remote = Ipv4Address::new([192, 0, 2, 77]);
        let gateway = MacAddress::new([2, 1, 2, 3, 4, 5]);
        assert!(!stack.send_icmp_echo_request(remote, 1, 1));
        stack.arp.insert([10, 0, 2, 2], gateway);
        assert!(stack.send_icmp_echo_request(remote, 1, 2));
        let bytes = stack.take_tx_frame().unwrap();
        let frame = EthernetFrame::parse(&bytes).unwrap();
        assert_eq!(frame.destination, gateway);
        assert_eq!(Ipv4Header::parse(frame.payload).unwrap().destination, remote);
        assert!(stack.take_tx_frame().is_none());
    }

    #[test]
    fn isolated_roles_route_to_each_other_without_a_gateway_or_dhcp() {
        for (local, peer) in [(VmLinkRole::Server, VmLinkRole::Client), (VmLinkRole::Client, VmLinkRole::Server)] {
            let mut stack = stack_with_nic();
            assert!(stack.configure_vm_link(local));
            assert!(!stack.configure_vm_link(peer));
            let (interface, next) = stack.route(peer.address()).unwrap();
            assert_eq!(interface.address, local.address());
            assert_eq!(next, peer.address());
            assert_eq!(interface.gateway, None);
            assert!(stack.route(Ipv4Address::new([10, 0, 2, 2])).is_none());
            assert!(stack.route(Ipv4Address::LOCALHOST).is_some());
            assert!(!stack.dhcp_start());
            assert!(stack.dhcp.is_none());
            assert!(stack.take_tx_frame().is_none());
        }
    }

    #[test]
    fn dhcp_dns_servers_are_installed_on_ack_and_replaced_with_the_lease() {
        use crate::dhcp::{DhcpOp, build_message};
        let mut stack = stack_with_nic();
        for dns in [Some([192, 0, 2, 53]), None] {
            assert!(stack.dhcp_start());
            let xid = stack.dhcp.as_ref().unwrap().transaction_id();
            let mut packet = [0u8; 288];
            for op in [DhcpOp::Offer, DhcpOp::Ack] {
                let n = build_message(op, xid, nic().mac.0, None, Some(Ipv4Address::new([10, 0, 2, 2])),
                    &mut packet).unwrap();
                packet[0] = 2;
                packet[16..20].copy_from_slice(&[10, 0, 2, 15]);
                let mut end = n - 1;
                if let Some(ip) = dns {
                    packet[end..end + 2].copy_from_slice(&[6, 4]);
                    packet[end+2..end+6].copy_from_slice(&ip);
                    end += 6;
                }
                packet[end] = 255;
                stack.dhcp_input(&packet[..=end]);
                if op == DhcpOp::Offer && dns.is_some() {
                    assert!(stack.interfaces.iter().all(|i| i.ipv4_dns.is_empty()));
                }
            }
            let eth = stack.interfaces.iter().find(|i| i.kind == InterfaceKind::Ethernet).unwrap();
            assert_eq!(eth.ipv4_dns, dns.map(Ipv4Address::new).as_slice());
        }
    }

    #[test]
    fn default_route_and_dhcp_keep_their_normal_behavior() {
        let mut stack = stack_with_nic();
        let (_, next) = stack.route(Ipv4Address::new([192, 0, 2, 10])).unwrap();
        assert_eq!(next, Ipv4Address::new([10, 0, 2, 2]));
        assert!(stack.dhcp_start());
        assert!(!stack.configure_vm_link(VmLinkRole::Server));
        assert!(stack.take_tx_frame().is_some());
    }

    #[test]
    fn absent_or_ambiguous_ethernet_never_marks_the_static_role_active() {
        let mut empty = NetworkStack::new();
        assert!(!empty.configure_vm_link(VmLinkRole::Server));
        let mut multiple = stack_with_nic();
        multiple.add_interface(NetworkInterface::from_nic(&nic(), Ipv4Address::new([10, 0, 2, 16]), None, 24));
        assert!(!multiple.configure_vm_link(VmLinkRole::Server));
        assert_eq!(multiple.interfaces[1].address, Ipv4Address::new([10, 0, 2, 15]));
    }

    /// Builds a full ARP request frame aimed at our IP.
    fn arp_request_frame() -> Vec<u8> {
        let request = ArpPacket {
            operation: ArpOperation::Request,
            sender_mac: MacAddress::new([0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA]),
            sender_ip: [10, 0, 2, 2],
            target_mac: MacAddress::ZERO,
            target_ip: [10, 0, 2, 15],
        };
        let mut arp_buf = [0u8; crate::arp::PACKET_LEN];
        let arp_len = request.build(&mut arp_buf).unwrap();
        let mut frame_buf = vec![0u8; 14 + crate::arp::PACKET_LEN];
        let total = EthernetFrame::build(
            MacAddress::BROADCAST,
            request.sender_mac,
            EtherType::Arp,
            &arp_buf[..arp_len],
            &mut frame_buf,
        )
        .unwrap();
        frame_buf.truncate(total);
        frame_buf
    }

    #[test]
    fn arp_request_generates_reply() {
        let mut stack = stack_with_nic();
        let events = stack.receive(&arp_request_frame());
        assert!(events
            .iter()
            .any(|e| matches!(e, StackEvent::ArpRequestForUs { .. })));
        assert_eq!(stack.pending_tx.len(), 1);
        // The queued reply must parse back as ARP reply.
        let reply_frame = EthernetFrame::parse(&stack.pending_tx[0]).unwrap();
        assert_eq!(reply_frame.ether_type, EtherType::Arp);
        let reply = ArpPacket::parse(reply_frame.payload).unwrap();
        assert_eq!(reply.operation, ArpOperation::Reply);
        assert_eq!(reply.target_ip, [10, 0, 2, 2]);
        assert_eq!(reply.sender_mac.0, [0x52, 0x54, 0x00, 0x12, 0x34, 0x56]);
    }

    #[test]
    fn listener_accepts_a_loopback_client_and_reports_the_peer() {
        let mut stack = NetworkStack::new();
        let listener = stack.tcp_listen_at(Ipv4Address::LOCALHOST, 47400).unwrap();
        let client = stack.tcp_connect(Ipv4Address::LOCALHOST, 47400).unwrap();
        let mut server = None;
        for _ in 0..16 {
            stack.tcp_pump();
            if server.is_none() {
                server = stack.tcp_accept(listener);
            }
        }
        let server = server.expect("accepted connection");
        assert_eq!(stack.tcp_state(client), crate::tcp_state::TcpState::Established);
        assert_eq!(stack.tcp_state(server), crate::tcp_state::TcpState::Established);
        let (peer_ip, _peer_port) = stack.tcp_peer(server).unwrap();
        assert_eq!(peer_ip, Ipv4Address::LOCALHOST);

        assert!(stack.tcp_send(client, b"ping"));
        stack.tcp_pump();
        let mut buffer = [0u8; 8];
        assert_eq!(stack.tcp_peek(server, &mut buffer), 4);
        assert_eq!(&buffer[..4], b"ping");
        assert_eq!(stack.tcp_read(server, &mut buffer), 4);
        assert_eq!(&buffer[..4], b"ping");
        assert!(stack.tcp_send(server, b"pong"));
        stack.tcp_pump();
        assert_eq!(stack.tcp_read(client, &mut buffer), 4);
        assert_eq!(&buffer[..4], b"pong");
    }

    #[test]
    fn write_shutdown_drains_reply_and_reports_eof_after_last_byte() {
        let mut stack = NetworkStack::new();
        let listener = stack.tcp_listen(8083);
        let client = stack.tcp_connect(Ipv4Address::LOCALHOST, 8083).unwrap();
        stack.tcp_pump();
        let server = stack.tcp_accept(listener).unwrap();
        assert_eq!(stack.tcp_local(client), stack.tcp_peer(server));
        assert!(stack.tcp_send(client, b"request"));
        assert!(stack.tcp_shutdown(client, false, true));
        assert!(stack.tcp_shutdown(client, false, true));
        assert!(!stack.tcp_send(client, b"late"));
        stack.tcp_pump();
        assert_eq!(stack.tcp_eof(client), Some(false));
        assert_eq!(stack.tcp_eof(server), Some(false));
        assert_eq!(stack.tcp_take_rx(server), b"request");
        assert_eq!(stack.tcp_eof(server), Some(true));
        assert!(stack.tcp_send(server, b"reply"));
        stack.tcp_pump();
        assert_eq!(stack.tcp[server].timers.flight(), 0);
        assert_eq!(stack.tcp_send_space(server), 4 * crate::tcp_flow::MSS + 5);
        assert!(stack.tcp_shutdown(server, false, true));
        stack.tcp_pump();
        let mut buf = [0; 2];
        assert_eq!(stack.tcp_peek(client, &mut buf), 2);
        assert_eq!(stack.tcp_read(client, &mut buf), 2);
        assert_eq!(&buf, b"re");
        assert_eq!(stack.tcp_eof(client), Some(false));
        assert_eq!(stack.tcp_take_rx(client), b"ply");
        assert_eq!(stack.tcp_eof(client), Some(true));
    }

    #[test]
    fn read_shutdown_discards_payload_but_allows_writes() {
        let mut stack = NetworkStack::new();
        let listener = stack.tcp_listen(8084);
        let client = stack.tcp_connect(Ipv4Address::LOCALHOST, 8084).unwrap();
        stack.tcp_pump();
        let server = stack.tcp_accept(listener).unwrap();
        assert!(stack.tcp_send(server, b"pending"));
        stack.tcp_pump();
        assert!(stack.tcp_shutdown(client, true, false));
        assert!(stack.tcp_send(server, b"ignored"));
        stack.tcp_pump();
        assert_eq!(stack.tcp_eof(client), Some(true));
        assert!(stack.tcp_take_rx(client).is_empty());
        assert!(stack.tcp_send(client, b"ok"));
        stack.tcp_pump();
        assert_eq!(stack.tcp_take_rx(server), b"ok");
        assert!(!stack.tcp_shutdown(listener, true, true));
        assert_eq!(stack.tcp_eof(usize::MAX), None);
    }

    #[test]
    fn last_handle_release_cancels_connect_and_discards_late_data() {
        let mut stack = NetworkStack::new();
        let ip = Ipv4Address::LOCALHOST;
        let pending = stack.tcp_connect(ip, 8086).unwrap();
        assert!(stack.tcp_release(pending));
        assert_eq!(stack.tcp_state(pending), TcpState::Closed);
        let listener = stack.tcp_listen(8087);
        let client = stack.tcp_connect(ip, 8087).unwrap();
        stack.tcp_pump();
        let server = stack.tcp_accept(listener).unwrap();
        assert!(stack.tcp_send(server, b"unread"));
        stack.tcp_pump();
        assert!(stack.tcp_release(client));
        stack.tcp_pump();
        assert!(stack.tcp_send(server, b"late"));
        assert!(stack.tcp_release(server));
        stack.tcp_pump();
        assert!(stack.tcp_take_rx(client).is_empty());
        assert_eq!(stack.tcp_state(client), TcpState::TimeWait);
    }

    #[test]
    fn closing_listener_preserves_accepted_connections_and_releases_port() {
        let mut stack = NetworkStack::new();
        let ip = Ipv4Address::LOCALHOST;
        let listener = stack.tcp_listen_at(ip, 8085).unwrap();
        assert!(stack.tcp_listen_at(ip, 8085).is_none());
        let client = stack.tcp_connect(ip, 8085).unwrap();
        stack.tcp_pump();
        let server = stack.tcp_accept(listener).unwrap();
        stack.tcp_connect(ip, 8085).unwrap();
        stack.tcp_pump();
        assert!(stack.tcp_close(listener));
        assert!(stack.tcp_accept(listener).is_none());
        assert!(stack.tcp_listen_at(ip, 8085).is_some());
        assert!(stack.tcp_send(client, b"still open"));
        stack.tcp_pump();
        assert_eq!(stack.tcp_take_rx(server), b"still open");
    }

    #[test]
    fn listener_rejects_foreign_addresses_and_zero_ports() {
        let mut stack = NetworkStack::new();
        assert!(stack.tcp_listen_at(Ipv4Address::new([192, 0, 2, 1]), 80).is_none());
        assert!(stack.tcp_listen_at(Ipv4Address::LOCALHOST, 0).is_none());
        assert!(stack.tcp_listen_at(Ipv4Address::ZERO, 80).is_some());
    }

    #[test]
    fn connected_udp_filters_queued_and_future_packets_by_ip_and_port() {
        let mut stack = NetworkStack::new();
        let ip = Ipv4Address::LOCALHOST;
        let rx = stack.udp_bind(ip, 47600).unwrap();
        let a = stack.udp_bind(ip, 47601).unwrap();
        let b = stack.udp_bind(ip, 47602).unwrap();
        assert!(stack.udp_send_to(b, ip, 47600, b"skip"));
        assert!(stack.udp_send_to(a, ip, 47600, b"ok"));
        stack.tcp_pump();
        assert!(stack.udp_connect(rx, ip, 47601));
        assert!(stack.udp_send_to(b, ip, 47600, b"skip"));
        assert!(stack.udp_send_to(a, ip, 47600, b""));
        stack.tcp_pump();
        let mut buf = [0; 8];
        assert_eq!(stack.udp_recv(rx, &mut buf), Some((2, ip, 47601)));
        assert_eq!(&buf[..2], b"ok");
        assert_eq!(stack.udp_recv(rx, &mut buf), Some((0, ip, 47601)));
        assert_eq!(stack.udp_recv(rx, &mut buf), None);
        assert!(stack.udp_connect(rx, Ipv4Address::new([192, 0, 2, 1]), 47601));
        assert!(stack.udp_send_to(a, ip, 47600, b"wrong ip"));
        stack.tcp_pump();
        assert_eq!(stack.udp_peek(rx, &mut buf), None);
        assert!(stack.udp_connect(rx, ip, 47602));
        assert!(stack.udp_send_to(b, ip, 47600, b"next"));
        stack.tcp_pump();
        assert_eq!(stack.udp_recv(rx, &mut buf), Some((4, ip, 47602)));
        assert!(stack.udp_close(rx));
        assert!(!stack.udp_connect(rx, ip, 47601));
    }

    #[test]
    fn udp_peek_preserves_the_whole_front_datagram() {
        let mut stack = NetworkStack::new();
        let ip = Ipv4Address::LOCALHOST;
        let rx = stack.udp_bind(ip, 47500).unwrap();
        let tx = stack.udp_bind(ip, 47501).unwrap();
        assert!(stack.udp_peek(rx, &mut []).is_none());
        assert!(stack.udp_send_to(tx, ip, 47500, b"first"));
        assert!(stack.udp_send_to(tx, ip, 47500, b"next"));
        stack.tcp_pump();
        let mut buf = [0; 5];
        assert_eq!(stack.udp_peek(rx, &mut []), Some((0, ip, 47501)));
        assert_eq!(stack.udp_peek(rx, &mut buf[..2]), Some((2, ip, 47501)));
        assert_eq!(&buf[..2], b"fi");
        assert_eq!(stack.udp_recv(rx, &mut buf), Some((5, ip, 47501)));
        assert_eq!(&buf, b"first");
        assert_eq!(stack.udp_peek(rx, &mut buf), Some((4, ip, 47501)));
        assert_eq!(&buf[..4], b"next");
        assert!(stack.udp_close(rx));
        assert!(stack.udp_peek(rx, &mut buf).is_none());
    }

    #[test]
    fn udp_loopback_delivers_datagrams_and_reports_the_source() {
        let mut stack = NetworkStack::new();
        let server = stack.udp_bind(Ipv4Address::LOCALHOST, 47500).unwrap();
        let client = stack.udp_bind(Ipv4Address::LOCALHOST, 47501).unwrap();
        assert!(stack.udp_bind(Ipv4Address::LOCALHOST, 47500).is_none());
        assert!(stack.udp_bind(Ipv4Address::new([192, 0, 2, 1]), 47502).is_none());
        assert!(stack.udp_send_to(client, Ipv4Address::LOCALHOST, 47500, b"hello"));
        stack.tcp_pump();
        let mut buffer = [0u8; 8];
        let (count, source, port) = stack.udp_recv(server, &mut buffer).unwrap();
        assert_eq!(&buffer[..count], b"hello");
        assert_eq!(source, Ipv4Address::LOCALHOST);
        assert_eq!(port, 47501);
        assert!(stack.udp_recv(server, &mut buffer).is_none());
        assert!(stack.udp_close(server));
        assert!(!stack.udp_send_to(server, Ipv4Address::LOCALHOST, 47501, b"gone"));
    }

    #[test]
    fn udp_loopback_readiness_survives_an_ethernet_interface() {
        let mut stack = stack_with_nic();
        let id = stack.udp_bind(Ipv4Address::LOCALHOST, 48000).unwrap();
        assert!(stack.udp_send_to(id, Ipv4Address::LOCALHOST, 48000, b"P"));
        stack.tcp_pump();
        let ready = stack.udp_readiness(id).unwrap();
        assert!(ready.readable && ready.writable);
        let mut byte = [0u8; 1];
        assert_eq!(stack.udp_recv(id, &mut byte), Some((1, Ipv4Address::LOCALHOST, 48000)));
        assert_eq!(byte, *b"P");
    }

    #[test]
    fn ipv6_udp_loopback_reports_readiness_and_payload() {
        use core::net::Ipv6Addr;
        let mut stack = NetworkStack::new();
        let id = stack.udp6_bind(Ipv6Addr::LOCALHOST, 49000).unwrap();
        assert!(stack.udp6_send_to(id, Ipv6Addr::LOCALHOST, 49000, b"v6"));
        for _ in 0..4 {
            stack.tcp_pump();
        }
        let ready = stack.udp6_readiness(id).unwrap();
        assert!(ready.readable && ready.writable);
        let mut buffer = [0u8; 4];
        assert_eq!(
            stack.udp6_recv(id, &mut buffer),
            Some((2, Ipv6Addr::LOCALHOST, 49000))
        );
        assert_eq!(&buffer[..2], b"v6");
        assert!(stack.udp6_close(id));
        assert!(stack.udp6_readiness(id).is_none());
    }

    #[test]
    fn ipv6_tcp_loopback_handshake_and_data() {
        use core::net::Ipv6Addr;
        let mut stack = NetworkStack::new();
        let listener = stack.tcp6_listen_at(Ipv6Addr::LOCALHOST, 49001).unwrap();
        let client = stack
            .tcp6_connect(Ipv6Addr::LOCALHOST, Ipv6Addr::LOCALHOST, 49001)
            .unwrap();
        for _ in 0..8 {
            stack.tcp_pump();
            if stack.tcp_readiness(listener).map(|r| r.readable).unwrap_or(false) {
                break;
            }
        }
        assert!(stack.tcp_readiness(listener).unwrap().readable);
        let child = stack.tcp_accept(listener).unwrap();
        assert!(stack.tcp_send(client, b"v6tcp"));
        for _ in 0..8 {
            stack.tcp_pump();
            if stack.tcp_readiness(child).map(|r| r.readable).unwrap_or(false) {
                break;
            }
        }
        let mut buffer = [0u8; 8];
        let count = stack.tcp_read(child, &mut buffer);
        assert_eq!(&buffer[..count], b"v6tcp");
    }

    #[test]
    fn udp_readiness_tracks_pending_datagrams_and_close() {
        let mut stack = NetworkStack::new();
        let server = stack.udp_bind(Ipv4Address::LOCALHOST, 47700).unwrap();
        let client = stack.udp_bind(Ipv4Address::LOCALHOST, 47701).unwrap();
        let mut ready = stack.udp_readiness(server).unwrap();
        assert!(!ready.readable && ready.writable && !ready.hangup);
        assert_eq!(ready.bits(), 2);
        assert!(stack.udp_send_to(client, Ipv4Address::LOCALHOST, 47700, b"x"));
        stack.tcp_pump();
        ready = stack.udp_readiness(server).unwrap();
        assert!(ready.readable && ready.writable && !ready.hangup);
        assert_eq!(ready.bits(), 3);
        assert!(stack.udp_connect(client, Ipv4Address::LOCALHOST, 47700));
        assert_eq!(stack.udp_peer(client), Some((Ipv4Address::LOCALHOST, 47700)));
        assert_eq!(stack.udp_peer(9999), None);
        assert!(stack.udp_close(server));
        assert!(stack.udp_readiness(server).is_none());
        assert!(stack.udp_readiness(9999).is_none());
    }

    #[test]
    fn nagle_defers_second_write_until_ack_or_nodelay() {
        for nodelay in [false, true] {
            let mut stack = NetworkStack::new();
            let listener = stack.tcp_listen(47789);
            let client = stack.tcp_connect(Ipv4Address::LOCALHOST, 47789).unwrap();
            stack.tcp_pump();
            let peer = stack.tcp_accept(listener).unwrap();
            assert!(stack.tcp_send(client, b"a"));
            assert!(stack.tcp_send(client, b"b"));
            assert_eq!(stack.loopback_rx.len(), 1);
            assert!(stack.tcp_nodelay(client, nodelay));
            assert_eq!(stack.loopback_rx.len(), if nodelay { 2 } else { 1 });
            stack.tcp_pump();
            assert_eq!(stack.tcp_take_rx(peer), b"ab");
        }
    }

    #[test]
    fn parallel_streams_hold_no_receive_storage_until_data_and_release_their_peak() {
        const STREAMS: usize = 32;
        for limit in [8192usize, u16::MAX as usize] {
            let mut stack = NetworkStack::new();
            let listener = stack.tcp_listen(47610);
            assert!(stack.tcp_receive_limit(listener, limit as u16));
            let mut peers = Vec::new();
            for _ in 0..STREAMS {
                let client = stack.tcp_connect(Ipv4Address::LOCALHOST, 47610).unwrap();
                stack.tcp_pump();
                let peer = stack.tcp_accept(listener).unwrap();
                assert_eq!(stack.tcp[client].rx.capacity(), 0);
                assert_eq!(stack.tcp[peer].rx.capacity(), 0);
                peers.push(peer);
            }
            for &id in &peers {
                let ep = &mut stack.tcp[id];
                // Simulate Ethernet-sized in-order chunks after handshake.
                while ep.window() != 0 {
                    let len = (ep.window() as usize).min(1440);
                    assert!(ep.prepare_receive(len));
                    ep.rx.resize(ep.rx.len() + len, 1);
                }
            }
            let held = |s: &NetworkStack| s.tcp.iter().map(|ep| ep.rx.capacity()).sum::<usize>();
            assert_eq!(held(&stack), STREAMS * limit);
            for id in peers {
                assert!(stack.tcp_shutdown(id, true, false));
                assert!(stack.tcp[id].prepare_receive(1440));
            }
            assert_eq!(held(&stack), 0);
        }
    }

    #[test]
    fn bulk_stream_lazily_fills_the_unscaled_window_and_frees_it_on_release() {
        for limit in [8192usize, u16::MAX as usize] {
            let mut stack = NetworkStack::new();
            let listener = stack.tcp_listen(47789);
            if limit != u16::MAX as usize {
                assert!(stack.tcp_receive_limit(listener, limit as u16));
            }
            let client = stack.tcp_connect(Ipv4Address::LOCALHOST, 47789).unwrap();
            stack.tcp_pump();
            let peer = stack.tcp_accept(listener).unwrap();
            assert_eq!(stack.tcp[client].flow.peer_window as usize, limit);
            assert_eq!(stack.tcp[client].rx.capacity(), 0);
            assert_eq!(stack.tcp[peer].rx.capacity(), 0);
            let content = (0..limit).map(|i| (i / 89) as u8).collect::<Vec<_>>();
            for block in content.chunks(512) {
                assert!(stack.tcp_send(client, block));
                stack.tcp_pump();
                assert!(stack.tcp[peer].rx.capacity() <= limit);
            }
            assert_eq!(stack.tcp[client].rx.capacity(), 0);
            assert_eq!(stack.tcp_send_space(client), 0);
            assert!(!stack.tcp[peer].prepare_receive(1));
            let mut prefix = [0; 4079];
            assert_eq!(stack.tcp_read(peer, &mut prefix), prefix.len());
            assert_eq!(prefix, content[..prefix.len()]);
            stack.tcp_pump();
            assert_eq!(stack.tcp[client].flow.peer_window as usize, prefix.len());
            assert_eq!(stack.tcp[peer].rx, &content[prefix.len()..]);
            if limit == 8192 {
                assert!(stack.tcp_abort(peer));
            } else {
                assert!(stack.tcp_release(peer));
            }
            assert_eq!(stack.tcp[peer].rx.capacity(), 0);
        }
    }

    #[test]
    fn reads_do_not_repeat_an_ack_when_the_peer_has_ample_window() {
        let mut stack = NetworkStack::new();
        let listener = stack.tcp_listen(47789);
        let client = stack.tcp_connect(Ipv4Address::LOCALHOST, 47789).unwrap();
        stack.tcp_pump();
        let peer = stack.tcp_accept(listener).unwrap();
        assert!(stack.tcp_send(client, b"abcdef"));
        stack.tcp_pump();
        assert!(stack.loopback_rx.is_empty());
        assert_eq!(stack.tcp_read(peer, &mut [0; 1]), 1);
        assert_eq!(stack.tcp_take_rx(peer), b"bcdef");
        assert!(stack.loopback_rx.is_empty());
        // The next ordinary ACK includes space reclaimed by these reads.
        assert!(stack.tcp_send(client, b"new"));
        stack.tcp_pump();
        assert_eq!(stack.tcp[client].flow.peer_window, u16::MAX - 3);
        // A failed enqueue must never suppress a subsequent window update.
        stack.tcp[peer].flow.advertised = None;
        assert_eq!(stack.tcp_take_rx(peer), b"new");
        assert_eq!(stack.loopback_rx.len(), 1);
        stack.tcp_pump();
        assert_eq!(stack.tcp[client].flow.peer_window, u16::MAX);
    }

    #[test]
    fn reads_reopen_small_or_depleted_receive_windows_immediately() {
        for (limit, chunks) in [(2048, 1), (8192, 9)] {
            let mut stack = NetworkStack::new();
            let listener = stack.tcp_listen(47789);
            assert!(stack.tcp_receive_limit(listener, limit));
            let client = stack.tcp_connect(Ipv4Address::LOCALHOST, 47789).unwrap();
            stack.tcp_pump();
            let peer = stack.tcp_accept(listener).unwrap();
            for _ in 0..chunks {
                assert!(stack.tcp_send(client, &[1; 512]));
                stack.tcp_pump();
            }
            assert_eq!(stack.tcp_take_rx(peer).len(), 512 * chunks);
            assert_eq!(stack.loopback_rx.len(), 1);
            stack.tcp_pump();
            assert_eq!(stack.tcp[client].flow.peer_window, limit);
        }
    }

    #[test]
    fn zero_window_blocks_until_window_update_and_linger_tracks_fin() {
        let mut stack = NetworkStack::new();
        let listener = stack.tcp_listen(47789);
        assert!(stack.tcp_receive_limit(listener, 2));
        let client = stack.tcp_connect(Ipv4Address::LOCALHOST, 47789).unwrap();
        stack.tcp_pump();
        let peer = stack.tcp_accept(listener).unwrap();
        assert_eq!(stack.tcp_send_space(client), 2);
        assert!(stack.tcp_send(client, b"ab"));
        stack.tcp_pump();
        assert!(!stack.tcp_readiness(client).unwrap().writable);
        assert!(!stack.tcp_send(client, b"c"));
        assert_eq!(stack.tcp_take_rx(peer), b"ab");
        stack.loopback_rx.clear(); // Lost window update.
        stack.tcp_tick(1000);
        stack.tcp_pump();
        assert_eq!(stack.tcp_send_space(client), 2);
        assert!(stack.tcp_release(client));
        assert!(stack.tcp_lingering(client));
        stack.tcp_pump();
        assert!(!stack.tcp_lingering(client));
        assert!(stack.tcp_abort(peer));
        stack.tcp_pump();
        assert!(stack.tcp_reset(client));
    }

    #[test]
    fn network_wait_tracks_ack_probe_and_expiry() {
        let mut stack = NetworkStack::new();
        let listener = stack.tcp_listen(47789);
        assert_eq!(stack.network_deadline(), None);
        let client = stack.tcp_connect(Ipv4Address::LOCALHOST, 47789).unwrap();
        assert_eq!(stack.network_deadline(), Some(1000));
        stack.tcp_pump();
        assert!(stack.take_network_change());
        assert!(!stack.take_network_change());
        let server = stack.tcp_accept(listener).unwrap();
        assert!(stack.tcp_keepalive(client, 2, 1, 2));
        assert_eq!(stack.network_deadline(), Some(2000));
        assert!(stack.tcp_send(server, b"data"));
        assert_eq!(stack.network_deadline(), Some(1000));
        stack.tcp_pump();
        assert_eq!(stack.network_deadline(), Some(2000));
        stack.tcp_tick(2000);
        assert_eq!(stack.network_deadline(), Some(3000));
    }

    #[test]
    fn keepalive_resets_on_ack_and_times_out_after_lost_probes() {
        let mut stack = NetworkStack::new();
        let listener = stack.tcp_listen(47800);
        assert!(stack.tcp_keepalive(listener, 2, 1, 2));
        let client = stack.tcp_connect(Ipv4Address::LOCALHOST, 47800).unwrap();
        stack.tcp_pump();
        let server = stack.tcp_accept(listener).unwrap();
        stack.tcp_tick(1999);
        assert!(stack.loopback_rx.is_empty());
        stack.tcp_tick(2000);
        assert_eq!(stack.loopback_rx.len(), 1);
        stack.tcp_pump();
        assert!(stack.tcp_take_rx(client).is_empty());
        stack.tcp_tick(3000);
        assert!(stack.loopback_rx.is_empty());
        for t in [4000, 5000] {
            stack.tcp_tick(t);
            assert_eq!(stack.loopback_rx.len(), 1);
            stack.loopback_rx.clear();
        }
        stack.tcp_tick(6000);
        assert!(stack.tcp_timed_out(server));
        assert_eq!(stack.tcp_state(server), TcpState::Closed);
    }

    #[test]
    fn tcp_send_limit_blocks_until_ack_and_is_inherited() {
        let mut stack = NetworkStack::new();
        let listener = stack.tcp_listen(47800);
        assert!(stack.tcp_set_send_limit(listener, 3));
        let client = stack.tcp_connect(Ipv4Address::LOCALHOST, 47800).unwrap();
        stack.tcp_pump();
        let server = stack.tcp_accept(listener).unwrap();
        assert!(!stack.tcp_set_send_limit(server, 0));
        assert!(stack.tcp_send(server, b"abc"));
        assert!(!stack.tcp_send(server, b"x"));
        assert!(!stack.tcp_readiness(server).unwrap().writable);
        stack.tcp_pump();
        assert_eq!(stack.tcp_take_rx(client), b"abc");
        assert!(stack.tcp_readiness(server).unwrap().writable);
        assert_eq!(stack.tcp_send_space(server), 3);
    }

    #[test]
    fn urgent_mark_preserves_prefix_peek_priority_and_inline_delivery() {
        let mut stack = NetworkStack::new();
        let listener = stack.tcp_listen(47800);
        let client = stack.tcp_connect(Ipv4Address::LOCALHOST, 47800).unwrap();
        stack.tcp_pump();
        let server = stack.tcp_accept(listener).unwrap();
        assert!(stack.tcp_send_flags(client, b"abc!", true));
        assert!(stack.tcp_send(client, b"def"));
        stack.tcp_pump();
        assert_eq!(stack.tcp_readiness(server).unwrap().bits(), 11);
        assert_eq!(stack.tcp_urgent(server, true), Some(b'!'));
        assert_eq!(stack.tcp_urgent(server, false), Some(b'!'));
        assert_eq!(stack.tcp_urgent(server, false), None);
        assert_eq!(stack.tcp_readiness(server).unwrap().bits(), 3);
        assert_eq!(stack.tcp_take_rx(server), b"abc");
        assert_eq!(stack.tcp_take_rx(server), b"def");
        assert!(stack.tcp_inline(server, true));
        assert!(stack.tcp_send_flags(client, b"?", true));
        stack.tcp_pump();
        assert_eq!(stack.tcp_urgent(server, false), None);
        assert_eq!(stack.tcp_take_rx(server), b"?");
        assert_eq!(stack.tcp_readiness(server).unwrap().bits(), 2);
    }

    #[test]
    fn retransmit_lost_syn_data_and_fin_then_expire_time_wait() {
        let mut stack = NetworkStack::new();
        let listener = stack.tcp_listen(47801);
        let client = stack.tcp_connect(Ipv4Address::LOCALHOST, 47801).unwrap();
        stack.loopback_rx.clear();
        stack.tcp_tick(999);
        assert!(stack.loopback_rx.is_empty());
        stack.tcp_tick(1000);
        stack.tcp_pump();
        let server = stack.tcp_accept(listener).unwrap();
        assert!(stack.tcp_send(client, &[7; 512]));
        stack.loopback_rx.clear();
        stack.tcp_tick(2000);
        stack.tcp_pump();
        assert_eq!(stack.tcp_peek_ready(server, 513), Some(false));
        assert!(stack.tcp_send(client, b"x"));
        stack.tcp_pump();
        let mut bytes = [0; 513];
        assert_eq!(stack.tcp_peek_ready(server, 513), Some(true));
        assert_eq!(stack.tcp_peek(server, &mut bytes), 513);
        assert_eq!(bytes[512], b'x');
        assert!(stack.tcp_close(client));
        stack.loopback_rx.clear();
        stack.tcp_tick(3000);
        stack.tcp_pump();
        assert_eq!(stack.tcp_peek_ready(server, 514), Some(true));
        assert_eq!(stack.tcp_take_rx(server), bytes);
        assert!(stack.tcp_close(server));
        stack.tcp_pump();
        assert_eq!(stack.tcp_state(client), TcpState::TimeWait);
        stack.tcp_tick(63000);
        assert_eq!(stack.tcp_state(client), TcpState::Closed);
        assert!(stack.loopback_rx.is_empty());
    }

    #[test]
    fn failed_connect_has_bounded_retry_budget() {
        let mut stack = NetworkStack::new();
        let client = stack.tcp_connect(Ipv4Address::LOCALHOST, 47802).unwrap();
        for now in [1000, 3000, 7000, 15000, 31000, 63000] {
            stack.tcp_tick(now);
            assert_eq!(stack.tcp_state(client), TcpState::SynSent);
        }
        stack.tcp_tick(123000);
        assert!(stack.tcp_timed_out(client));
        assert_eq!(stack.tcp_state(client), TcpState::Closed);
    }

    #[test]
    fn tcp_readiness_reports_connecting_and_released_endpoints() {
        let mut stack = NetworkStack::new();
        let id = stack.tcp_connect(Ipv4Address::LOCALHOST, 47702).unwrap();
        let ready = stack.tcp_readiness(id).unwrap();
        assert!(!ready.readable && !ready.writable && !ready.hangup);
        assert!(stack.tcp_release(id));
        assert!(stack.tcp_readiness(id).is_none());
        assert!(stack.tcp_readiness(9999).is_none());
    }

    #[test]
    fn dns_query_roundtrips_through_loopback() {
        let mut stack = NetworkStack::new();
        let client = stack.udp_bind(Ipv4Address::LOCALHOST, 47600).unwrap();
        let server = stack.udp_bind(Ipv4Address::LOCALHOST, 47601).unwrap();
        assert!(stack.dns_send(client, Ipv4Address::LOCALHOST, 47601, 0x4242, "orbita.test"));
        stack.tcp_pump();
        let mut query = [0u8; 512];
        let (_length, source, port) = stack.udp_recv(server, &mut query).unwrap();
        assert_eq!(port, 47600);
        assert_eq!(u16::from_be_bytes([query[0], query[1]]), 0x4242);

        let mut response = [0u8; 512];
        // Echo the question only and drop the query's EDNS OPT record.
        let tail = 12 + 13 + 4;
        response[..tail].copy_from_slice(&query[..tail]);
        response[2] = 0x81;
        response[3] = 0x80;
        response[6] = 0;
        response[7] = 1; // one answer
        response[10..12].fill(0);
        response[tail..tail + 2].copy_from_slice(&[0xC0, 0x0C]);
        response[tail + 2..tail + 4].copy_from_slice(&1u16.to_be_bytes());
        response[tail + 4..tail + 6].copy_from_slice(&1u16.to_be_bytes());
        response[tail + 6..tail + 10].copy_from_slice(&60u32.to_be_bytes());
        response[tail + 10..tail + 12].copy_from_slice(&4u16.to_be_bytes());
        response[tail + 12..tail + 16].copy_from_slice(&[192, 0, 2, 9]);
        assert!(stack.udp_send_to(server, source, port, &response[..tail + 16]));
        stack.tcp_pump();
        assert_eq!(stack.dns_take(client, 0x4242), Some(Ipv4Address::new([192, 0, 2, 9])));
    }

    #[test]
    fn ttl_is_stored_and_written_to_the_ip_header() {
        let mut stack = stack_with_nic();
        let udp = stack.udp_bind(Ipv4Address::new([10, 0, 2, 15]), 47700).unwrap();
        stack.arp.insert([10, 0, 2, 2], MacAddress::new([0x52, 0x55, 0x0a, 0x00, 0x02, 0x02]));
        assert_eq!(stack.udp_ttl(udp), Some(64));
        assert!(stack.set_udp_ttl(udp, 7));
        assert!(!stack.set_udp_ttl(udp, 0));
        assert!(stack.udp_send_to(udp, Ipv4Address::new([10, 0, 2, 2]), 53, b"ttl"));
        let frame = stack.take_tx_frame().unwrap();
        let parsed = EthernetFrame::parse(&frame).unwrap();
        assert_eq!(parsed.payload[8], 7, "IPv4 TTL byte");

        stack.tcp_connect_ttl(Ipv4Address::new([10, 0, 2, 2]), 80, 17).unwrap();
        for now in [0, 1000] {
            stack.tcp_tick(now);
            let frame = stack.take_tx_frame().unwrap();
            assert_eq!(EthernetFrame::parse(&frame).unwrap().payload[8], 17);
        }

        let tcp = stack.tcp_connect(Ipv4Address::LOCALHOST, 80).unwrap();
        assert_eq!(stack.tcp_ttl(tcp), Some(64));
        assert!(stack.set_tcp_ttl(tcp, 9));
        assert_eq!(stack.tcp_ttl(tcp), Some(9));
        assert!(!stack.set_tcp_ttl(usize::MAX, 9));
    }

    #[test]
    fn udp_multicast_reaches_joined_endpoints_and_honors_loop() {
        let mut stack = NetworkStack::new();
        let receiver = stack.udp_bind(Ipv4Address::ZERO, 47800).unwrap();
        let sender = stack.udp_bind(Ipv4Address::ZERO, 47801).unwrap();
        let group = Ipv4Address::new([224, 0, 0, 251]);
        assert!(stack.join_multicast(receiver, group));
        assert!(!stack.join_multicast(receiver, Ipv4Address::LOCALHOST));
        assert!(stack.udp_send_to(sender, group, 47800, b"group"));
        stack.tcp_pump();
        let mut buffer = [0u8; 8];
        let (count, source, port) = stack.udp_recv(receiver, &mut buffer).unwrap();
        assert_eq!(&buffer[..count], b"group");
        assert_eq!(source, Ipv4Address::LOCALHOST);
        assert_eq!(port, 47801);
        assert!(stack.set_multicast_loop(sender, false));
        assert!(!stack.multicast_loop(sender).unwrap());
        assert!(stack.udp_send_to(sender, group, 47800, b"quiet"));
        stack.tcp_pump();
        assert!(stack.udp_recv(receiver, &mut buffer).is_none());
        assert!(stack.leave_multicast(receiver, group));
        assert!(stack.set_multicast_loop(sender, true));
        assert!(stack.udp_send_to(sender, group, 47800, b"left"));
        stack.tcp_pump();
        assert!(stack.udp_recv(receiver, &mut buffer).is_none());
    }

    #[test]
    fn tcp_syn_waits_for_arp_then_transmits() {
        let mut stack = stack_with_nic();
        let id = stack.tcp_connect(Ipv4Address::new([10, 0, 2, 2]), 80).unwrap();
        assert_eq!(stack.tcp_state(id), crate::tcp_state::TcpState::SynSent);
        // The SYN is held and an ARP request for the gateway is queued.
        assert_eq!(stack.pending_tx.len(), 1);
        let request = EthernetFrame::parse(&stack.pending_tx[0]).unwrap();
        assert_eq!(request.ether_type, EtherType::Arp);
        let gateway_mac = MacAddress::new([0x52, 0x54, 0x00, 0x12, 0x34, 0x56]);
        stack.arp.insert([10, 0, 2, 2], gateway_mac);
        assert!(stack.take_tx_frame().is_some());
        stack.flush_pending_arp([10, 0, 2, 2]);
        assert_eq!(stack.pending_tx.len(), 1);
        let syn = EthernetFrame::parse(&stack.pending_tx[0]).unwrap();
        assert_eq!(syn.ether_type, EtherType::Ipv4);
        assert_eq!(syn.destination, gateway_mac);
    }

    #[test]
    fn routing_prefers_on_link_then_gateway() {
        let stack = stack_with_nic();
        let (interface, next) = stack.route(Ipv4Address::new([10, 0, 2, 99])).unwrap();
        assert_eq!(interface.name.as_str(), "eth-00:02.0");
        assert_eq!(next, Ipv4Address::new([10, 0, 2, 99]));
        let (_, next) = stack.route(Ipv4Address::new([8, 8, 8, 8])).unwrap();
        assert_eq!(next, Ipv4Address::new([10, 0, 2, 2]));
    }

    #[test]
    fn summary_lists_interfaces() {
        let stack = stack_with_nic();
        let s = stack.summary();
        assert!(s.contains("interfaces=2"));
        assert!(s.contains("lo 127.0.0.1/8"));
        assert!(s.contains("10.0.2.15/24 gw=10.0.2.2"));
    }

    // --- TCP software loopback (stage D.2) ---------------------------------

    #[test]
    fn tcp_loopback_handshake() {
        let mut stack = stack_with_nic();
        let listener = stack.tcp_listen(8080);
        let client = stack.tcp_connect(Ipv4Address::LOCALHOST, 8080).unwrap();
        assert_eq!(stack.tcp_state(client), TcpState::SynSent);
        stack.tcp_pump();
        let server = stack.tcp_accept(listener).expect("accepted");
        assert_eq!(stack.tcp_state(client), TcpState::Established);
        assert_eq!(stack.tcp_state(server), TcpState::Established);
        // Both sequence spaces aligned: client's next byte matches the
        // server's expectation.
        assert_eq!(stack.tcp[server].cb.rcv_nxt, stack.tcp[client].cb.snd_nxt);
    }

    #[test]
    fn tcp_loopback_echo_roundtrip() {
        let mut stack = stack_with_nic();
        let listener = stack.tcp_listen(8081);
        let client = stack.tcp_connect(Ipv4Address::LOCALHOST, 8081).unwrap();
        stack.tcp_pump();
        let server = stack.tcp_accept(listener).unwrap();

        assert!(stack.tcp_send(client, b"orbita-tcp-loopback"));
        stack.tcp_pump();
        let received = stack.tcp_take_rx(server);
        assert_eq!(received, b"orbita-tcp-loopback");

        // Echo back.
        assert!(stack.tcp_send(server, &received));
        stack.tcp_pump();
        let echoed = stack.tcp_take_rx(client);
        assert_eq!(echoed, b"orbita-tcp-loopback");
    }

    #[test]
    fn tcp_short_reads_keep_the_suffix_and_do_not_touch_unused_bytes() {
        let mut stack = stack_with_nic();
        let listener = stack.tcp_listen(8091);
        let client = stack.tcp_connect(Ipv4Address::LOCALHOST, 8091).unwrap();
        stack.tcp_pump();
        let server = stack.tcp_accept(listener).unwrap();

        assert!(stack.tcp_send(client, b"ab\0cd"));
        stack.tcp_pump();
        assert!(stack.tcp_send(client, b"ef"));
        stack.tcp_pump();
        assert_eq!(stack.tcp_read(server, &mut []), 0);
        let mut buf = [255; 3];
        assert_eq!(stack.tcp_read(usize::MAX, &mut buf), 0);
        assert_eq!(buf, [255; 3]);
        assert_eq!(stack.tcp_read(server, &mut buf), 3);
        assert_eq!(&buf, b"ab\0");
        assert_eq!(stack.tcp_read(server, &mut buf), 3);
        assert_eq!(&buf, b"cde");
        assert_eq!(stack.tcp_read(server, &mut buf), 1);
        assert_eq!(&buf, b"fde");
        assert_eq!(stack.tcp_read(server, &mut buf), 0);
        assert_eq!(&buf, b"fde");
    }

    #[test]
    fn short_reads_leave_each_unread_suffix_in_place_across_a_full_window() {
        let size = usize::from(u16::MAX);
        let wire: Vec<_> = (0..size).map(|pos| (pos % 251) as u8).collect();
        for block in [512, 16 * 1024, 18 * 1024] {
            let mut net = NetworkStack::new();
            let listener = net.tcp_listen(8091);
            let client = net.tcp_connect(Ipv4Address::LOCALHOST, 8091).unwrap();
            net.tcp_pump();
            let peer = net.tcp_accept(listener).unwrap();
            for part in wire.chunks(512) {
                assert!(net.tcp_send(client, part));
                net.tcp_pump();
            }
            assert_eq!(net.tcp_send_space(client), 0);
            let mut buf = alloc::vec![0; block];
            for part in wire.chunks(block) {
                let next = net.tcp[peer].rx.get(part.len()).map(core::ptr::from_ref);
                let read = net.tcp_read(peer, &mut buf);
                assert_eq!(&buf[..read], part);
                assert_eq!(net.tcp[peer].rx.front().map(core::ptr::from_ref), next);
                assert_eq!(net.tcp[peer].rx.capacity(), size);
                net.tcp_pump();
            }
            assert!(net.tcp[peer].rx.is_empty());
        }
    }

    #[test]
    fn wrapped_reads_preserve_peek_urgent_marks_and_window_updates() {
        let mut stack = NetworkStack::new();
        let listener = stack.tcp_listen(8091);
        assert!(stack.tcp_receive_limit(listener, 8));
        let client = stack.tcp_connect(Ipv4Address::LOCALHOST, 8091).unwrap();
        stack.tcp_pump();
        let server = stack.tcp_accept(listener).unwrap();
        assert!(stack.tcp_send(client, b"abcdefgh"));
        stack.tcp_pump();
        assert_eq!(stack.tcp_read(server, &mut [0; 5]), 5);
        stack.tcp_pump();
        assert!(stack.tcp_send_flags(client, b"ij!", true));
        stack.tcp_pump();
        assert!(stack.tcp_send(client, b"kl"));
        stack.tcp_pump();
        assert_eq!(stack.tcp[server].rx.as_slices(), (&b"fgh"[..], &b"ij!kl"[..]));
        assert_eq!(stack.tcp_send_space(client), 0);
        let mut out = [0xff; 8];
        assert_eq!(stack.tcp_peek(server, &mut out), 5);
        assert_eq!(&out, b"fghij\xff\xff\xff");
        assert_eq!(stack.tcp_urgent(server, true), Some(b'!'));
        assert_eq!(stack.tcp_read(server, &mut out[..4]), 4);
        assert_eq!(&out[..4], b"fghi");
        assert_eq!(stack.loopback_rx.len(), 1);
        stack.tcp_pump();
        assert_eq!(stack.tcp_send_space(client), 4);
        assert_eq!(stack.tcp_take_rx(server), b"j");
        assert_eq!(stack.tcp_urgent(server, false), Some(b'!'));
        assert_eq!(stack.tcp_take_rx(server), b"kl");
    }

    #[test]
    fn tcp_loopback_close_both_sides() {
        let mut stack = stack_with_nic();
        let listener = stack.tcp_listen(8082);
        let client = stack.tcp_connect(Ipv4Address::LOCALHOST, 8082).unwrap();
        stack.tcp_pump();
        let server = stack.tcp_accept(listener).unwrap();

        stack.tcp_close(client);
        stack.tcp_pump();
        assert_eq!(stack.tcp_state(server), TcpState::CloseWait);
        assert_eq!(stack.tcp_state(client), TcpState::FinWait2);

        stack.tcp_close(server);
        stack.tcp_pump();
        assert_eq!(stack.tcp_state(client), TcpState::TimeWait);
        // The client's final ACK already completed the server's LAST-ACK.
        assert_eq!(stack.tcp_state(server), TcpState::Closed);
    }

    #[test]
    fn tcp_no_listener_is_dropped_silently() {
        let mut stack = stack_with_nic();
        let client = stack.tcp_connect(Ipv4Address::LOCALHOST, 9999).unwrap();
        stack.tcp_pump();
        assert_eq!(stack.tcp_state(client), TcpState::SynSent);
        assert!(stack.loopback_rx.is_empty());
    }
}
