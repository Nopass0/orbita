//! Minimal IPv6 plumbing for loopback UDP/TCP.
//!
//! The current port has no IPv6 address configuration or neighbour discovery
//! yet. This module implements the on-wire pieces that the stack needs for
//! loopback tests and future ABI work: fixed-header IPv6 parsing/building,
//! IPv6 pseudo-header checksums, UDP6 endpoints and TCP6 demultiplexing.

use core::net::Ipv6Addr;

use alloc::vec::Vec;

use crate::ethernet::{EtherType, EthernetFrame, MacAddress};
use crate::tcp::TcpSegment;
use crate::tcp_state::TcpState;

/// Marks a UDP endpoint id that belongs to the IPv6 table.
/// Bit 30 keeps the id positive in the C SDK's signed 64-bit status space.
pub const UDP6: usize = 1usize << 30;

const HEADER_LEN: usize = 40;
const UDP_HEADER_LEN: usize = 8;
const TCP_HEADER_LEN: usize = 20;
const MAX_PAYLOAD: usize = super::ETHERNET_MTU as usize - HEADER_LEN - TCP_HEADER_LEN;

/// One received IPv6 UDP datagram.
#[derive(Debug, Clone)]
pub struct Udp6Datagram {
    pub source: Ipv6Addr,
    pub source_port: u16,
    pub payload: Vec<u8>,
}

/// A bound IPv6 UDP endpoint.
#[derive(Debug)]
pub struct Udp6Endpoint {
    pub local: Ipv6Addr,
    pub port: u16,
    pub peer: Option<(Ipv6Addr, u16)>,
    pub rx: Vec<Udp6Datagram>,
    pub open: bool,
    pub multicast: Vec<Ipv6Addr>,
    pub multicast_loop: bool,
}

/// One resolved IPv6 neighbour.
#[derive(Debug, Clone)]
pub struct Neighbor {
    pub address: Ipv6Addr,
    pub mac: MacAddress,
}

/// An IPv6 frame waiting for neighbour discovery.
#[derive(Debug)]
struct Pending6 {
    next_hop: Ipv6Addr,
    source: Ipv6Addr,
    destination: Ipv6Addr,
    next: u8,
    hop_limit: u8,
    upper: Vec<u8>,
}

/// IPv6 next-header values understood by the extension-header walker.
pub const NEXT_HOP_BY_HOP: u8 = 0;
pub const NEXT_ROUTING: u8 = 43;
pub const NEXT_FRAGMENT: u8 = 44;
pub const NEXT_AH: u8 = 51;
pub const NEXT_NO_NEXT: u8 = 59;
pub const NEXT_DESTINATION: u8 = 60;

const MAX_EXTENSION_HEADERS: usize = 8;
const MAX_FRAGMENT_PAYLOAD: usize = 16384;
const MAX_FRAGMENT_SLOTS: usize = 8;

/// One in-progress IPv6 fragment reassembly slot.
#[derive(Debug)]
struct FragmentBuffer {
    source: Ipv6Addr,
    destination: Ipv6Addr,
    id: u32,
    next: u8,
    hop_limit: u8,
    /// Final payload length; set only when the M=0 (last) fragment arrives.
    total: Option<usize>,
    data: Vec<u8>,
    present: Vec<bool>,
}

impl FragmentBuffer {
    fn new(source: Ipv6Addr, destination: Ipv6Addr, id: u32, next: u8, hop_limit: u8) -> Self {
        Self {
            source,
            destination,
            id,
            next,
            hop_limit,
            total: None,
            data: Vec::new(),
            present: Vec::new(),
        }
    }

    /// Adds one fragment. Returns `None` for malformed/overlapping input,
    /// `Some(None)` while incomplete, and `Some(Some((next, payload)))` once
    /// the M=0 fragment and every byte in `0..total` have been received.
    fn insert(
        &mut self,
        offset: usize,
        more: bool,
        payload: &[u8],
    ) -> Option<Option<(u8, Vec<u8>)>> {
        if payload.is_empty() || (more && payload.len() % 8 != 0) {
            return None;
        }
        let end = offset.checked_add(payload.len())?;
        if end > MAX_FRAGMENT_PAYLOAD {
            return None;
        }
        if let Some(total) = self.total {
            if end > total || (more && end >= total) {
                return None;
            }
        }
        if more {
            // Non-last fragments never establish the final datagram length.
        } else {
            match self.total {
                Some(total) if total != end => return None,
                _ => self.total = Some(end),
            }
        }
        let total = self.total.unwrap_or(end);
        if total > MAX_FRAGMENT_PAYLOAD || end > total {
            return None;
        }
        // RFC 8200/5722: reject any overlap (even identical bytes) before
        // mutating the buffer so a rejected fragment cannot poison the slot.
        for at in offset..end {
            if at < self.present.len() && self.present[at] {
                return None;
            }
        }
        if self.data.len() < total {
            self.data.resize(total, 0);
            self.present.resize(total, false);
        }
        self.data[offset..end].copy_from_slice(payload);
        self.present[offset..end].fill(true);
        if let Some(total) = self.total {
            if self.present.len() == total && self.present.iter().all(|seen| *seen) {
                return Some(Some((self.next, self.data[..total].to_vec())));
            }
        }
        Some(None)
    }
}

/// Result of walking the IPv6 extension-header chain.
#[derive(Debug)]
enum Payload6<'a> {
    Upper { next: u8, body: &'a [u8] },
    Fragment {
        next: u8,
        offset: usize,
        more: bool,
        id: u32,
        data: &'a [u8],
    },
}

/// Walks Hop-by-Hop, Routing, Fragment, AH and Destination Options headers.
/// Returns the upper-layer protocol and its slice, or one non-atomic
/// fragment that needs reassembly. Rejects truncated headers, a repeated
/// Hop-by-Hop header and chains deeper than `MAX_EXTENSION_HEADERS`.
fn classify_payload(
    mut next: u8,
    mut body: &[u8],
    allow_hop_by_hop: bool,
) -> Option<Payload6<'_>> {
    let mut depth = 0usize;
    let mut first = true;
    let mut seen_routing = false;
    loop {
        match next {
            NEXT_NO_NEXT => return Some(Payload6::Upper { next, body: &[] }),
            NEXT_HOP_BY_HOP | NEXT_DESTINATION => {
                if next == NEXT_HOP_BY_HOP && (!first || !allow_hop_by_hop) {
                    return None;
                }
                if body.len() < 8 {
                    return None;
                }
                let length = (usize::from(body[1]) + 1) * 8;
                if length > body.len() {
                    return None;
                }
                // Validate option TLVs (Pad1, PadN and generic option lengths).
                let mut at = 2usize;
                while at < length {
                    let kind = body[at];
                    if kind == 0 {
                        at += 1;
                        continue;
                    }
                    if at + 2 > length {
                        return None;
                    }
                    let skip = usize::from(body[at + 1]);
                    at += 2 + skip;
                    if at > length {
                        return None;
                    }
                }
                next = body[0];
                body = &body[length..];
            }
            NEXT_ROUTING => {
                if seen_routing || body.len() < 8 || body[3] != 0 {
                    // Multiple routing headers or a non-zero Segments Left
                    // for an unsupported routing type are invalid for a host.
                    return None;
                }
                seen_routing = true;
                let length = (usize::from(body[1]) + 1) * 8;
                if length > body.len() {
                    return None;
                }
                next = body[0];
                body = &body[length..];
            }
            NEXT_AH => {
                if body.len() < 12 {
                    return None;
                }
                let length = (usize::from(body[1]) + 2) * 4;
                if length > body.len() {
                    return None;
                }
                next = body[0];
                body = &body[length..];
            }
            NEXT_FRAGMENT => {
                if body.len() < 8 {
                    return None;
                }
                let fragment_next = body[0];
                let raw = u16::from_be_bytes([body[2], body[3]]);
                let offset = usize::from(raw >> 3) * 8;
                let more = raw & 1 != 0;
                let id = u32::from_be_bytes([body[4], body[5], body[6], body[7]]);
                let data = &body[8..];
                if offset + data.len() > MAX_FRAGMENT_PAYLOAD {
                    return None;
                }
                if offset == 0 && !more {
                    // Atomic fragment: continue walking the chain.
                    next = fragment_next;
                    body = data;
                } else {
                    return Some(Payload6::Fragment { next: fragment_next, offset, more, id, data });
                }
            }
            _ => return Some(Payload6::Upper { next, body }),
        }
        depth += 1;
        if depth > MAX_EXTENSION_HEADERS {
            return None;
        }
        first = false;
    }
}

/// IPv6-owned state attached to [`crate::stack::NetworkStack`].
#[derive(Debug, Default)]
pub struct State {
    pub udp: Vec<Udp6Endpoint>,
    pub neighbors: Vec<Neighbor>,
    pending: Vec<Pending6>,
    fragments: Vec<FragmentBuffer>,
}

impl State {
    /// Preserve numeric socket ownership and local traffic across a carrier
    /// transition. Dropping the endpoint table would let a stale DNS or SDK
    /// handle close a new, unrelated socket at the same index.
    pub(super) fn reset_link(&mut self) {
        self.neighbors.clear();
        self.pending.clear();
        self.fragments.clear();
        for socket in &mut self.udp {
            if !socket.local.is_loopback() {
                socket.open = false;
                socket.rx.clear();
                socket.multicast.clear();
                socket.peer = None;
            }
        }
    }
}

fn add_words(sum: &mut u32, data: &[u8]) {
    let mut index = 0;
    while index + 1 < data.len() {
        *sum += u32::from(u16::from_be_bytes([data[index], data[index + 1]]));
        index += 2;
    }
    if index < data.len() {
        *sum += u32::from(data[index]) << 8;
    }
}

fn fold(mut sum: u32) -> u16 {
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

/// IPv6 upper-layer checksum (next header 6 for TCP, 17 for UDP).
fn checksum6(source: &Ipv6Addr, destination: &Ipv6Addr, next: u8, data: &[u8]) -> u16 {
    let mut sum = 0u32;
    add_words(&mut sum, &source.octets());
    add_words(&mut sum, &destination.octets());
    add_words(&mut sum, &(data.len() as u32).to_be_bytes());
    add_words(&mut sum, &[0, 0, 0, next]);
    add_words(&mut sum, data);
    fold(sum)
}

fn build_ipv6(
    source: Ipv6Addr,
    destination: Ipv6Addr,
    next: u8,
    payload_len: usize,
    hop_limit: u8,
    out: &mut [u8],
) -> Option<usize> {
    let total = HEADER_LEN + payload_len;
    if out.len() < total || payload_len > u16::MAX as usize {
        return None;
    }
    out[..HEADER_LEN].fill(0);
    out[0] = 0x60;
    out[4..6].copy_from_slice(&(payload_len as u16).to_be_bytes());
    out[6] = next;
    out[7] = hop_limit;
    out[8..24].copy_from_slice(&source.octets());
    out[24..40].copy_from_slice(&destination.octets());
    Some(total)
}

fn parse_ipv6(payload: &[u8]) -> Option<(Ipv6Addr, Ipv6Addr, u8, usize, &[u8])> {
    if payload.len() < HEADER_LEN || payload[0] >> 4 != 6 {
        return None;
    }
    let payload_len = usize::from(u16::from_be_bytes([payload[4], payload[5]]));
    if payload_len > payload.len() - HEADER_LEN {
        return None;
    }
    let mut source = [0u8; 16];
    let mut destination = [0u8; 16];
    source.copy_from_slice(&payload[8..24]);
    destination.copy_from_slice(&payload[24..40]);
    Some((
        Ipv6Addr::from(source),
        Ipv6Addr::from(destination),
        payload[6],
        payload[7] as usize,
        &payload[HEADER_LEN..HEADER_LEN + payload_len],
    ))
}

fn build_udp6(
    source: Ipv6Addr,
    destination: Ipv6Addr,
    source_port: u16,
    destination_port: u16,
    payload: &[u8],
    out: &mut [u8],
) -> Option<usize> {
    let total = UDP_HEADER_LEN + payload.len();
    if out.len() < total || total > u16::MAX as usize {
        return None;
    }
    out[..2].copy_from_slice(&source_port.to_be_bytes());
    out[2..4].copy_from_slice(&destination_port.to_be_bytes());
    out[4..6].copy_from_slice(&(total as u16).to_be_bytes());
    out[6..8].fill(0);
    out[8..total].copy_from_slice(payload);
    let checksum = checksum6(&source, &destination, 17, &out[..total]);
    out[6..8].copy_from_slice(&(if checksum == 0 { 0xffff } else { checksum }).to_be_bytes());
    Some(total)
}

fn link_local(address: &Ipv6Addr) -> bool {
    address.octets()[0] == 0xfe && (address.octets()[1] & 0xc0) == 0x80
}

fn solicited_node(target: &Ipv6Addr) -> Ipv6Addr {
    let octets = target.octets();
    Ipv6Addr::from([
        0xff, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x01, 0xff,
        octets[13], octets[14], octets[15],
    ])
}

fn multicast_mac(destination: &Ipv6Addr) -> MacAddress {
    let octets = destination.octets();
    MacAddress([0x33, 0x33, octets[12], octets[13], octets[14], octets[15]])
}

fn prefix_matches(address: &Ipv6Addr, prefix: &Ipv6Addr, length: u8) -> bool {
    let left = address.octets();
    let right = prefix.octets();
    let full = usize::from(length / 8);
    let bits = length % 8;
    if left[..full] != right[..full] {
        return false;
    }
    if bits == 0 {
        return true;
    }
    let mask = 0xffu8 << (8 - bits);
    (left[full] & mask) == (right[full] & mask)
}

fn add_ipv6_dns(existing: &mut Vec<Ipv6Addr>, learned: &[Ipv6Addr]) {
    for address in learned {
        if existing.len() >= 3 {
            break;
        }
        if !existing.contains(address) {
            existing.push(*address);
        }
    }
}

fn send_router_solicitation(stack: &mut super::NetworkStack, index: usize) -> bool {
    let interface = &stack.interfaces[index];
    let Some(source) = interface.link_local else { return false };
    let mac = interface.mac;
    let all_routers = Ipv6Addr::from([
        0xff, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2,
    ]);
    let mut message = [0u8; 16];
    message[0] = 133;
    message[8] = 1;
    message[9] = 1;
    message[10..16].copy_from_slice(&mac.0);
    let checksum = checksum6(&source, &all_routers, 58, &message);
    message[2..4].copy_from_slice(&(if checksum == 0 { 0xffff } else { checksum }).to_be_bytes());
    let mut ip = [0u8; HEADER_LEN + 16];
    let Some(ip_len) = build_ipv6(source, all_routers, 58, message.len(), 255, &mut ip) else {
        return false;
    };
    ip[HEADER_LEN..ip_len].copy_from_slice(&message);
    let mut frame = [0u8; 14 + HEADER_LEN + 16];
    let Some(total) = EthernetFrame::build(
        multicast_mac(&all_routers),
        mac,
        EtherType::Ipv6,
        &ip[..ip_len],
        &mut frame,
    ) else {
        return false;
    };
    stack.enqueue_tx(frame[..total].to_vec())
}

impl super::NetworkStack {
    /// Link-local address of the first Ethernet interface.
    pub fn ipv6_link_local(&self) -> Option<Ipv6Addr> {
        self.interfaces
            .iter()
            .find(|interface| interface.kind == super::InterfaceKind::Ethernet && interface.up)
            .and_then(|interface| interface.link_local)
    }

    /// Global IPv6 address learned from a router advertisement.
    pub fn ipv6_global(&self) -> Option<Ipv6Addr> {
        self.interfaces
            .iter()
            .find(|interface| interface.kind == super::InterfaceKind::Ethernet && interface.up)
            .and_then(|interface| interface.ipv6_global.map(|(address, _)| address))
    }

    /// Current IPv6 default router.
    pub fn ipv6_router(&self) -> Option<Ipv6Addr> {
        self.interfaces
            .iter()
            .find(|interface| interface.kind == super::InterfaceKind::Ethernet && interface.up)
            .and_then(|interface| interface.ipv6_router)
    }

    /// Send one router solicitation on the first Ethernet interface.
    pub fn router_solicit(&mut self) -> bool {
        let Some(index) = self.interfaces.iter().position(|interface| {
            interface.kind == super::InterfaceKind::Ethernet && interface.up
        }) else {
            return false;
        };
        send_router_solicitation(self, index)
    }

    /// Resolved neighbour MAC for tests and diagnostics.
    pub fn neighbor6_mac(&self, address: Ipv6Addr) -> Option<MacAddress> {
        self.v6
            .neighbors
            .iter()
            .find(|neighbor| neighbor.address == address)
            .map(|neighbor| neighbor.mac)
    }

    /// Number of IPv6 frames waiting for neighbour discovery.
    pub fn pending6_len(&self) -> usize {
        self.v6.pending.len()
    }

    /// Recursive DNS servers learned via RA RDNSS or DHCPv6 (in order).
    pub fn ipv6_dns_servers(&self) -> Vec<Ipv6Addr> {
        self.interfaces
            .iter()
            .find(|interface| interface.kind == super::InterfaceKind::Ethernet && interface.up)
            .map(|interface| interface.ipv6_dns.clone())
            .unwrap_or_default()
    }

    /// Starts a DHCPv6 exchange from the first up Ethernet interface.
    pub fn dhcp6_start(&mut self) -> bool {
        if self.isolated_link || self.dhcp6.is_some() || self.dhcp6_bound {
            return false;
        }
        let Some(interface) = self
            .interfaces
            .iter()
            .find(|i| {
                i.kind == super::InterfaceKind::Ethernet && i.up && i.link_local.is_some()
            })
            .cloned()
        else {
            return false;
        };
        let seconds = (self.tcp_now / 1000) as u32;
        let mut client =
            crate::dhcpv6::Dhcp6Client::new(interface.mac.0, seconds, 1, 0x0B17_0006);
        let action = client.start();
        match action {
            crate::dhcpv6::Dhcp6Action::Transmit(payload) => {
                self.dhcp6 = Some(client);
                if !self.dhcp6_transmit(&payload) {
                    self.dhcp6 = None;
                    return false;
                }
                self.dhcp6_interval_ms = 1000;
                self.dhcp6_next_ms = self.tcp_now.saturating_add(self.dhcp6_interval_ms);
                true
            }
            _ => false,
        }
    }

    fn dhcp6_schedule_retry(&mut self) {
        self.dhcp6_interval_ms = 1000;
        self.dhcp6_next_ms = self.tcp_now.saturating_add(self.dhcp6_interval_ms);
    }

    pub(super) fn dhcp6_tick(&mut self, now_ms: u64) {
        if self.dhcp6_bound || self.dhcp6.is_none() || now_ms < self.dhcp6_next_ms {
            return;
        }
        let mut client = self.dhcp6.take().unwrap();
        let action = if client.state == crate::dhcpv6::Dhcp6State::Init {
            client.start()
        } else {
            client.retransmit()
        };
        self.dhcp6 = Some(client);
        if let crate::dhcpv6::Dhcp6Action::Transmit(payload) = action {
            if self.dhcp6_transmit(&payload) {
                self.network_changed = true;
            }
        }
        self.dhcp6_interval_ms = if self.dhcp6_interval_ms == 0 {
            1000
        } else {
            (self.dhcp6_interval_ms.saturating_mul(2)).min(8000)
        };
        self.dhcp6_next_ms = now_ms.saturating_add(self.dhcp6_interval_ms);
    }

    fn dhcp6_transmit(&mut self, payload: &[u8]) -> bool {
        let Some(interface) = self
            .interfaces
            .iter()
            .find(|i| {
                i.kind == super::InterfaceKind::Ethernet && i.up && i.link_local.is_some()
            })
            .cloned()
        else {
            return false;
        };
        let source = interface.link_local.unwrap();
        let mut udp = [0u8; UDP_HEADER_LEN + 1280];
        let Some(len) = build_udp6(
            source,
            crate::dhcpv6::ALL_SERVERS,
            crate::dhcpv6::CLIENT_PORT,
            crate::dhcpv6::SERVER_PORT,
            payload,
            &mut udp,
        ) else {
            return false;
        };
        emit_ipv6(
            self,
            source,
            crate::dhcpv6::ALL_SERVERS,
            17,
            &udp[..len],
            1,
        )
    }

    fn dhcp6_input(&mut self, payload: &[u8]) {
        let Some(mut client) = self.dhcp6.take() else { return };
        match client.on_packet(payload) {
            crate::dhcpv6::Dhcp6Action::Transmit(reply) => {
                self.dhcp6 = Some(client);
                if self.dhcp6_transmit(&reply) {
                    self.dhcp6_schedule_retry();
                }
            }
            crate::dhcpv6::Dhcp6Action::Bound(lease) => {
                self.dhcp6 = Some(client);
                self.dhcp6_bound = true;
                self.dhcp6_next_ms = 0;
                self.dhcp6_interval_ms = 0;
                if let Some(interface) = self
                    .interfaces
                    .iter_mut()
                    .find(|i| i.kind == super::InterfaceKind::Ethernet && i.up)
                {
                    if let Some(address) = lease.address {
                        interface.ipv6_global = Some((address, 128));
                    }
                    if !lease.dns.is_empty() {
                        interface.ipv6_dns.clear();
                        add_ipv6_dns(&mut interface.ipv6_dns, &lease.dns);
                    }
                }
            }
            crate::dhcpv6::Dhcp6Action::None => {
                if client.state == crate::dhcpv6::Dhcp6State::Init {
                    // NoAddrsAvail/NoBinding: immediately start a fresh Solicit.
                    if let crate::dhcpv6::Dhcp6Action::Transmit(payload) = client.start() {
                        self.dhcp6 = Some(client);
                        if self.dhcp6_transmit(&payload) {
                            self.dhcp6_schedule_retry();
                        }
                    } else {
                        self.dhcp6 = Some(client);
                    }
                } else {
                    self.dhcp6 = Some(client);
                }
            }
        }
    }
}

fn emit_ipv6(
    stack: &mut super::NetworkStack,
    source: Ipv6Addr,
    destination: Ipv6Addr,
    next: u8,
    upper: &[u8],
    hop_limit: u8,
) -> bool {
    if source.is_loopback() && destination.is_loopback() {
        return emit_loopback_frame(stack, source, destination, next, upper, hop_limit);
    }
    if upper.len() + HEADER_LEN > 1600 {
        return false;
    }
    let Some(index) = stack
        .interfaces
        .iter()
        .position(|interface| interface.kind == super::InterfaceKind::Ethernet && interface.up)
    else {
        return false;
    };
    let source = if source.is_unspecified() {
        let interface = &stack.interfaces[index];
        if link_local(&destination) {
            let Some(link) = interface.link_local else { return false };
            link
        } else {
            interface
                .ipv6_global
                .map(|(address, _)| address)
                .or(interface.link_local)
                .unwrap_or_else(|| Ipv6Addr::UNSPECIFIED)
        }
    } else {
        source
    };
    if source.is_unspecified() {
        return false;
    }
    let interface = &stack.interfaces[index];
    let source_mac = interface.mac;
    let own_link = interface.link_local;
    let next_hop = if destination.is_multicast() || link_local(&destination) {
        destination
    } else if let Some((prefix, length)) = interface.ipv6_global {
        if prefix_matches(&destination, &prefix, length) {
            destination
        } else {
            interface.ipv6_router.unwrap_or(destination)
        }
    } else {
        interface.ipv6_router.unwrap_or(destination)
    };
    let destination_mac = if destination.is_multicast() {
        multicast_mac(&destination)
    } else if own_link == Some(destination) {
        source_mac
    } else {
        match stack
            .v6
            .neighbors
            .iter()
            .find(|neighbor| neighbor.address == next_hop)
        {
            Some(neighbor) => neighbor.mac,
            None => {
                stack.v6.pending.push(Pending6 {
                    next_hop,
                    source,
                    destination,
                    next,
                    hop_limit,
                    upper: upper.to_vec(),
                });
                send_neighbor_solicitation(stack, index, next_hop);
                return true;
            }
        }
    };
    let mut ip = [0u8; HEADER_LEN + 1600];
    let Some(ip_len) = build_ipv6(source, destination, next, upper.len(), hop_limit, &mut ip)
    else {
        return false;
    };
    ip[HEADER_LEN..ip_len].copy_from_slice(upper);
    let mut frame = [0u8; 14 + HEADER_LEN + 1600];
    let Some(total) = EthernetFrame::build(
        destination_mac,
        source_mac,
        EtherType::Ipv6,
        &ip[..ip_len],
        &mut frame,
    ) else {
        return false;
    };
    if own_link == Some(destination) && !destination.is_multicast() {
        stack.loopback_rx.push(frame[..total].to_vec());
        true
    } else {
        stack.enqueue_bytes(&frame[..total])
    }
}

fn send_neighbor_solicitation(stack: &mut super::NetworkStack, index: usize, target: Ipv6Addr) {
    let interface = &stack.interfaces[index];
    let Some(source) = interface.link_local else { return };
    let mac = interface.mac;
    let solicited = solicited_node(&target);
    let mut message = [0u8; 32];
    message[0] = 135;
    message[8..24].copy_from_slice(&target.octets());
    message[24] = 1;
    message[25] = 1;
    message[26..32].copy_from_slice(&mac.0);
    let checksum = checksum6(&source, &solicited, 58, &message);
    message[2..4].copy_from_slice(&(if checksum == 0 { 0xffff } else { checksum }).to_be_bytes());
    let mut ip = [0u8; HEADER_LEN + 32];
    let Some(ip_len) = build_ipv6(source, solicited, 58, message.len(), 255, &mut ip) else {
        return;
    };
    ip[HEADER_LEN..ip_len].copy_from_slice(&message);
    let mut frame = [0u8; 14 + HEADER_LEN + 32];
    let Some(total) = EthernetFrame::build(
        multicast_mac(&solicited),
        mac,
        EtherType::Ipv6,
        &ip[..ip_len],
        &mut frame,
    ) else {
        return;
    };
    stack.enqueue_tx(frame[..total].to_vec());
}

fn flush_pending6(stack: &mut super::NetworkStack, next_hop: Ipv6Addr, mac: MacAddress) {
    let Some(index) = stack.interfaces.iter().position(|interface| {
        interface.kind == super::InterfaceKind::Ethernet && interface.up
    }) else {
        return;
    };
    let source_mac = stack.interfaces[index].mac;
    let mut position = 0;
    while position < stack.v6.pending.len() {
        if stack.v6.pending[position].next_hop != next_hop {
            position += 1;
            continue;
        }
        let pending = stack.v6.pending.remove(position);
        let mut ip = [0u8; HEADER_LEN + 1600];
        let Some(ip_len) = build_ipv6(
            pending.source,
            pending.destination,
            pending.next,
            pending.upper.len(),
            pending.hop_limit,
            &mut ip,
        ) else {
            continue;
        };
        ip[HEADER_LEN..ip_len].copy_from_slice(&pending.upper);
        let mut frame = [0u8; 14 + HEADER_LEN + 1600];
        if let Some(total) = EthernetFrame::build(
            mac,
            source_mac,
            EtherType::Ipv6,
            &ip[..ip_len],
            &mut frame,
        ) {
            stack.enqueue_tx(frame[..total].to_vec());
        }
    }
}

fn send_neighbor_advertisement(
    stack: &mut super::NetworkStack,
    index: usize,
    target: Ipv6Addr,
    destination: Ipv6Addr,
    destination_mac: MacAddress,
) {
    let interface = &stack.interfaces[index];
    let Some(source) = interface.link_local else { return };
    let mac = interface.mac;
    let mut message = [0u8; 32];
    message[0] = 136;
    message[4..8].copy_from_slice(&0x6000_0000u32.to_be_bytes());
    message[8..24].copy_from_slice(&target.octets());
    message[24] = 2;
    message[25] = 1;
    message[26..32].copy_from_slice(&mac.0);
    let checksum = checksum6(&source, &destination, 58, &message);
    message[2..4].copy_from_slice(&(if checksum == 0 { 0xffff } else { checksum }).to_be_bytes());
    let mut ip = [0u8; HEADER_LEN + 32];
    let Some(ip_len) = build_ipv6(source, destination, 58, message.len(), 255, &mut ip) else {
        return;
    };
    ip[HEADER_LEN..ip_len].copy_from_slice(&message);
    let mut frame = [0u8; 14 + HEADER_LEN + 32];
    let Some(total) = EthernetFrame::build(
        destination_mac,
        mac,
        EtherType::Ipv6,
        &ip[..ip_len],
        &mut frame,
    ) else {
        return;
    };
    stack.enqueue_tx(frame[..total].to_vec());
}

fn send_mld(
    stack: &mut super::NetworkStack,
    index: usize,
    group: Ipv6Addr,
    leave: bool,
) {
    let Some(source) = stack.interfaces[index].link_local else { return };
    let mac = stack.interfaces[index].mac;
    let destination = if leave {
        Ipv6Addr::from([
            0xff, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2,
        ])
    } else {
        group
    };
    let mut message = [0u8; 24];
    message[0] = if leave { 132 } else { 131 };
    message[8..24].copy_from_slice(&group.octets());
    let checksum = checksum6(&source, &destination, 58, &message);
    message[2..4].copy_from_slice(&(if checksum == 0 { 0xffff } else { checksum }).to_be_bytes());
    let mut ip = [0u8; HEADER_LEN + 24];
    let Some(ip_len) = build_ipv6(source, destination, 58, message.len(), 1, &mut ip) else {
        return;
    };
    ip[HEADER_LEN..ip_len].copy_from_slice(&message);
    let mut frame = [0u8; 14 + HEADER_LEN + 24];
    let Some(total) = EthernetFrame::build(
        multicast_mac(&destination),
        mac,
        EtherType::Ipv6,
        &ip[..ip_len],
        &mut frame,
    ) else {
        return;
    };
    stack.enqueue_tx(frame[..total].to_vec());
}

fn emit_loopback_frame(
    stack: &mut super::NetworkStack,
    source: Ipv6Addr,
    destination: Ipv6Addr,
    next: u8,
    upper: &[u8],
    hop_limit: u8,
) -> bool {
    if !source.is_loopback() || !destination.is_loopback() {
        return false;
    }
    let mut ip = [0u8; HEADER_LEN + 1600];
    let Some(ip_len) = build_ipv6(source, destination, next, upper.len(), hop_limit, &mut ip)
    else {
        return false;
    };
    ip[HEADER_LEN..ip_len].copy_from_slice(upper);
    let mut frame = [0u8; 14 + HEADER_LEN + 1600];
    let Some(total) = EthernetFrame::build(
        MacAddress::ZERO,
        MacAddress::ZERO,
        EtherType::Ipv6,
        &ip[..ip_len],
        &mut frame,
    ) else {
        return false;
    };
    stack.loopback_rx.push(frame[..total].to_vec());
    true
}

impl super::NetworkStack {
    /// Bind an IPv6 UDP endpoint on a local address and port.
    pub fn udp6_bind(&mut self, local: Ipv6Addr, port: u16) -> Option<usize> {        if port == 0 || self.v6.udp.iter().any(|e| e.open && e.local == local && e.port == port) {
            return None;
        }
        self.v6.udp.push(Udp6Endpoint {
            local,
            port,
            peer: None,
            rx: Vec::new(),
            open: true,
            multicast: Vec::new(),
            multicast_loop: true,
        });
        Some(UDP6 | (self.v6.udp.len() - 1))
    }

    /// Join an IPv6 multicast group on a bound UDP endpoint.
    pub fn udp6_join_multicast(&mut self, id: usize, group: Ipv6Addr) -> bool {
        if !group.is_multicast() {
            return false;
        }
        let index = id & !UDP6;
        let Some(endpoint) = self.v6.udp.get_mut(index).filter(|e| e.open) else {
            return false;
        };
        if endpoint.multicast.contains(&group) {
            return true;
        }
        endpoint.multicast.push(group);
        let Some(interface) = self.interfaces.iter().position(|interface| {
            interface.kind == super::InterfaceKind::Ethernet && interface.up
        }) else {
            return true;
        };
        send_mld(self, interface, group, false);
        true
    }

    /// Leave an IPv6 multicast group.
    pub fn udp6_leave_multicast(&mut self, id: usize, group: Ipv6Addr) -> bool {
        let index = id & !UDP6;
        let Some(endpoint) = self.v6.udp.get_mut(index).filter(|e| e.open) else {
            return false;
        };
        let Some(position) = endpoint.multicast.iter().position(|entry| *entry == group) else {
            return false;
        };
        endpoint.multicast.remove(position);
        let Some(interface) = self.interfaces.iter().position(|interface| {
            interface.kind == super::InterfaceKind::Ethernet && interface.up
        }) else {
            return true;
        };
        send_mld(self, interface, group, true);
        true
    }

    /// Enable or disable local delivery of sent multicast datagrams.
    pub fn udp6_set_multicast_loop(&mut self, id: usize, enabled: bool) -> bool {
        let Some(endpoint) = self.v6.udp.get_mut(id & !UDP6).filter(|e| e.open) else {
            return false;
        };
        endpoint.multicast_loop = enabled;
        true
    }

    /// Restrict an IPv6 UDP endpoint to one peer.
    pub fn udp6_connect(&mut self, id: usize, peer: Ipv6Addr, port: u16) -> bool {        let index = id & !UDP6;
        let Some(endpoint) = self.v6.udp.get_mut(index).filter(|e| e.open) else {
            return false;
        };
        if port == 0 {
            return false;
        }
        endpoint.peer = Some((peer, port));
        endpoint.rx.retain(|d| d.source == peer && d.source_port == port);
        true
    }

    /// Send one datagram from an IPv6 UDP endpoint (loopback only for now).
    pub fn udp6_send_to(
        &mut self,
        id: usize,
        destination: Ipv6Addr,
        port: u16,
        payload: &[u8],
    ) -> bool {
        let index = id & !UDP6;
        let Some(endpoint) = self.v6.udp.get(index).filter(|e| e.open) else {
            return false;
        };
        let (source, source_port) = (endpoint.local, endpoint.port);
        let loop_local = destination.is_multicast()
            && endpoint.multicast_loop
            && endpoint.multicast.contains(&destination);
        if let Some((peer, peer_port)) = endpoint.peer {
            if destination != peer || port != peer_port {
                return false;
            }
        }
        let mut udp = [0u8; UDP_HEADER_LEN + 1472];
        let Some(len) = build_udp6(source, destination, source_port, port, payload, &mut udp)
        else {
            return false;
        };
        let emitted = emit_ipv6(self, source, destination, 17, &udp[..len], 64);
        if loop_local {
            let mut ip = [0u8; HEADER_LEN + 1600];
            if let Some(ip_len) =
                build_ipv6(source, destination, 17, len, 64, &mut ip)
            {
                ip[HEADER_LEN..ip_len].copy_from_slice(&udp[..len]);
                let mut frame = [0u8; 14 + HEADER_LEN + 1600];
                if let Some(total) = EthernetFrame::build(
                    MacAddress::ZERO,
                    MacAddress::ZERO,
                    EtherType::Ipv6,
                    &ip[..ip_len],
                    &mut frame,
                ) {
                    self.loopback_rx.push(frame[..total].to_vec());
                }
            }
        }
        emitted
    }

    /// Sends one IPv6 DNS query with EDNS0 DO bit and raw EDNS options.
    #[allow(clippy::too_many_arguments)]
    pub fn dns6_send_type_edns(
        &mut self,
        endpoint: usize,
        server: Ipv6Addr,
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
        self.udp6_send_to(endpoint, server, server_port, &packet[..length])
    }

    /// Copy the front IPv6 UDP datagram without consuming it.
    pub fn udp6_peek(
        &self,
        id: usize,
        out: &mut [u8],
    ) -> Option<(usize, Ipv6Addr, u16)> {
        let endpoint = self.v6.udp.get(id & !UDP6).filter(|e| e.open)?;
        let datagram = endpoint.rx.first()?;
        let count = datagram.payload.len().min(out.len());
        out[..count].copy_from_slice(&datagram.payload[..count]);
        Some((count, datagram.source, datagram.source_port))
    }

    /// Take the oldest IPv6 UDP datagram.
    pub fn udp6_recv(
        &mut self,
        id: usize,
        out: &mut [u8],
    ) -> Option<(usize, Ipv6Addr, u16)> {
        let result = self.udp6_peek(id, out)?;
        self.v6.udp[id & !UDP6].rx.remove(0);
        Some(result)
    }

    /// Poll readiness for a bound IPv6 UDP endpoint.
    pub fn udp6_readiness(&self, id: usize) -> Option<super::SocketReadiness> {
        self.udp6_ready(id)
    }

    pub(super) fn udp6_ready(&self, id: usize) -> Option<super::SocketReadiness> {
        let endpoint = self.v6.udp.get(id & !UDP6).filter(|e| e.open)?;
        Some(super::SocketReadiness {
            readable: !endpoint.rx.is_empty(),
            writable: true,
            hangup: false,
            priority: false,
        })
    }

    /// Release an IPv6 UDP endpoint.
    pub fn udp6_close(&mut self, id: usize) -> bool {
        let index = id & !UDP6;
        match self.v6.udp.get_mut(index) {
            Some(endpoint) => {
                endpoint.open = false;
                endpoint.rx.clear();
                true
            }
            None => false,
        }
    }

    /// Open an IPv6 listener. `backlog` is intentionally not modelled.
    pub fn tcp6_listen_at(&mut self, local: Ipv6Addr, port: u16) -> Option<usize> {
        if port == 0
            || self.tcp.iter().any(|e| {
                e.addresses6 == Some((local, Ipv6Addr::UNSPECIFIED))
                    && e.local_port == port
                    && e.cb.state == TcpState::Listen
            })
        {
            return None;
        }
        let mut endpoint = crate::tcp_socket::TcpEndpoint::listener(super::Ipv4Address::ZERO, port);
        endpoint.addresses6 = Some((local, Ipv6Addr::UNSPECIFIED));
        self.tcp.push(endpoint);
        Some(self.tcp.len() - 1)
    }

    /// Active-open an IPv6 stream. Only loopback is wired for now.
    pub fn tcp6_connect(&mut self, local: Ipv6Addr, peer: Ipv6Addr, port: u16) -> Option<usize> {
        if port == 0 {
            return None;
        }
        self.open_stream(
            super::Ipv4Address::ZERO,
            super::Ipv4Address::ZERO,
            Some((local, peer)),
            port,
            64,
            false,
        )
    }

    /// Local IPv6 endpoint of a TCP6 stream or listener.
    pub fn tcp6_local(&self, id: usize) -> Option<(Ipv6Addr, u16)> {
        let endpoint = self.tcp.get(id)?;
        let (local, _) = endpoint.addresses6?;
        Some((local, endpoint.local_port))
    }

    /// IPv6 peer endpoint of a connected TCP6 stream.
    pub fn tcp6_peer(&self, id: usize) -> Option<(Ipv6Addr, u16)> {
        let endpoint = self.tcp.get(id)?;
        let (_, peer) = endpoint.addresses6?;
        Some((peer, endpoint.remote_port))
    }

    /// Receives one already parsed IPv6 payload, including extension headers
    /// and fragment reassembly.
    fn receive_ipv6_payload(
        &mut self,
        source: Ipv6Addr,
        destination: Ipv6Addr,
        next: u8,
        body: &[u8],
        allow_fragment: bool,
        hop_limit: u8,
    ) -> bool {
        match classify_payload(next, body, true) {
            Some(Payload6::Upper { next, body }) => {
                self.dispatch_ipv6_upper(source, destination, next, body, hop_limit)
            }
            Some(Payload6::Fragment { next, offset, more, id, data }) => {
                if !allow_fragment {
                    return false;
                }
                let mut assembled_hop = hop_limit;
                let assembled = {
                    let fragments = &mut self.v6.fragments;
                    let existing = fragments.iter().position(|buffer| {
                        buffer.source == source
                            && buffer.destination == destination
                            && buffer.id == id
                            && buffer.next == next
                    });
                    let result = if let Some(index) = existing {
                        let buffer = &mut fragments[index];
                        assembled_hop = buffer.hop_limit;
                        let result = buffer.insert(offset, more, data);
                        if result.is_none() {
                            fragments.remove(index);
                        }
                        result
                    } else {
                        if fragments.len() >= MAX_FRAGMENT_SLOTS {
                            fragments.remove(0);
                        }
                        let mut buffer =
                            FragmentBuffer::new(source, destination, id, next, hop_limit);
                        let result = buffer.insert(offset, more, data);
                        match result {
                            None => None,
                            Some(complete) => {
                                if complete.is_none() {
                                    fragments.push(buffer);
                                }
                                Some(complete)
                            }
                        }
                    };
                    match result {
                        Some(Some(complete)) => {
                            fragments.retain(|buffer| {
                                !(buffer.source == source
                                    && buffer.destination == destination
                                    && buffer.id == id
                                    && buffer.next == next)
                            });
                            Some(complete)
                        }
                        _ => None,
                    }
                };
                let Some((next, payload)) = assembled else {
                    return false;
                };
                match classify_payload(next, &payload, false) {
                    Some(Payload6::Upper { next, body }) => {
                        self.dispatch_ipv6_upper(source, destination, next, body, assembled_hop)
                    }
                    _ => false,
                }
            }
            None => false,
        }
    }

    fn dispatch_ipv6_upper(
        &mut self,
        source: Ipv6Addr,
        destination: Ipv6Addr,
        next: u8,
        body: &[u8],
        hop_limit: u8,
    ) -> bool {
        match next {
            17 => self.input6_udp(source, destination, body),
            6 => self.input6_tcp(source, destination, body),
            58 => self.input6_icmp(source, destination, body, hop_limit),
            _ => false,
        }
    }

    /// Parse and dispatch one IPv6 Ethernet frame.
    pub(super) fn input6(&mut self, frame: &EthernetFrame<'_>, _loopback: bool) -> bool {
        if frame.ether_type != EtherType::Ipv6 {
            return false;
        }
        let Some((source, destination, next, hop, body)) = parse_ipv6(frame.payload)
        else {
            return false;
        };
        if hop == 0 {
            return false;
        }
        self.receive_ipv6_payload(source, destination, next, body, true, hop as u8)
    }

    fn input6_icmp(
        &mut self,
        source: Ipv6Addr,
        destination: Ipv6Addr,
        body: &[u8],
        hop_limit: u8,
    ) -> bool {
        if body.len() < 8 || checksum6(&source, &destination, 58, body) != 0 {
            return false;
        }
        // RFC 4861: RS/RA/NS/NA/Redirect must arrive with hop limit 255.
        if matches!(body[0], 133..=137) && hop_limit != 255 {
            return false;
        }
        match body[0] {
            135 => {
                if body.len() < 24 {
                    return false;
                }
                let mut target_octets = [0u8; 16];
                target_octets.copy_from_slice(&body[8..24]);
                let target = Ipv6Addr::from(target_octets);
                let mut source_mac = None;
                if body.len() >= 32 && body[24] == 1 && body[25] == 1 {
                    let mut mac = [0u8; 6];
                    mac.copy_from_slice(&body[26..32]);
                    source_mac = Some(MacAddress(mac));
                }
                if let Some(mac) = source_mac {
                    if !source.is_unspecified() {
                        self.learn_neighbor(source, mac);
                    }
                }
                let index = self.interfaces.iter().position(|interface| {
                    interface.link_local == Some(target)
                });
                if let Some(index) = index {
                    let (reply_destination, reply_mac) = match source_mac {
                        Some(mac) if !source.is_unspecified() => (source, mac),
                        _ => {
                            let all_nodes = Ipv6Addr::from([
                                0xff, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1,
                            ]);
                            (all_nodes, multicast_mac(&all_nodes))
                        }
                    };
                    send_neighbor_advertisement(
                        self, index, target, reply_destination, reply_mac,
                    );
                }
                true
            }
            136 => {
                if body.len() < 32 {
                    return false;
                }
                let mut target_octets = [0u8; 16];
                target_octets.copy_from_slice(&body[8..24]);
                let target = Ipv6Addr::from(target_octets);
                if body[24] == 2 && body[25] == 1 {
                    let mut mac = [0u8; 6];
                    mac.copy_from_slice(&body[26..32]);
                    self.learn_neighbor(target, MacAddress(mac));
                }
                true
            }
            133 => true,
            134 => {
                if body.len() < 16 || !link_local(&source) {
                    return false;
                }
                let lifetime = u16::from_be_bytes([body[6], body[7]]);
                let Some(index) = self.interfaces.iter().position(|interface| {
                    interface.kind == super::InterfaceKind::Ethernet && interface.up
                }) else {
                    return false;
                };
                let mut router_mac = None;
                let mut link_mtu = None;
                let mut global = None;
                let mut rdnss = Vec::new();
                let mut position = 16;
                while position + 2 <= body.len() {
                    let kind = body[position];
                    let length = usize::from(body[position + 1]) * 8;
                    if length == 0 || position + length > body.len() {
                        return false;
                    }
                    if kind == 1 && length >= 8 {
                        let mut mac = [0u8; 6];
                        mac.copy_from_slice(&body[position + 2..position + 8]);
                        router_mac = Some(MacAddress(mac));
                    } else if kind == 3 && length >= 32 && body[position + 2] == 64 {
                        let interface = &self.interfaces[index];
                        let mut address = [0u8; 16];
                        address[..8].copy_from_slice(&body[position + 16..position + 24]);
                        if let Some(link) = interface.link_local {
                            address[8..].copy_from_slice(&link.octets()[8..]);
                        }
                        global = Some((Ipv6Addr::from(address), 64));
                    } else if kind == 5 && length == 8 {
                        // RFC 4861: ignore values below the IPv6 minimum
                        // or larger than the physical interface supports.
                        let mtu = u32::from_be_bytes([
                            body[position + 4],
                            body[position + 5],
                            body[position + 6],
                            body[position + 7],
                        ]);
                        if (1280..=u32::from(super::ETHERNET_MTU)).contains(&mtu) {
                            link_mtu = Some(mtu as u16);
                        }
                    } else if kind == 25 && length >= 24 {
                        let lifetime = u32::from_be_bytes([
                            body[position + 4],
                            body[position + 5],
                            body[position + 6],
                            body[position + 7],
                        ]);
                        if lifetime > 0 {
                            let mut at = position + 8;
                            while at + 16 <= position + length {
                                let mut octets = [0u8; 16];
                                octets.copy_from_slice(&body[at..at + 16]);
                                rdnss.push(Ipv6Addr::from(octets));
                                at += 16;
                            }
                        }
                    }
                    position += length;
                }
                if position != body.len() {
                    return false;
                }
                if let Some(mtu) = link_mtu {
                    self.interfaces[index].ipv6_mtu = mtu;
                }
                if let Some(mac) = router_mac {
                    self.learn_neighbor(source, mac);
                }
                if lifetime > 0 {
                    self.interfaces[index].ipv6_router = Some(source);
                    self.interfaces[index].ipv6_router_lifetime = lifetime;
                } else {
                    self.interfaces[index].ipv6_router = None;
                    self.interfaces[index].ipv6_router_lifetime = 0;
                }
                if let Some((address, length)) = global {
                    self.interfaces[index].ipv6_global = Some((address, length));
                }
                if !rdnss.is_empty() {
                    add_ipv6_dns(&mut self.interfaces[index].ipv6_dns, &rdnss);
                }
                true
            }
            _ => false,
        }
    }

    fn learn_neighbor(&mut self, address: Ipv6Addr, mac: MacAddress) {
        if let Some(neighbor) = self
            .v6
            .neighbors
            .iter_mut()
            .find(|neighbor| neighbor.address == address)
        {
            neighbor.mac = mac;
        } else {
            self.v6.neighbors.push(Neighbor { address, mac });
        }
        flush_pending6(self, address, mac);
    }

    fn input6_udp(&mut self, source: Ipv6Addr, destination: Ipv6Addr, body: &[u8]) -> bool {
        if body.len() < UDP_HEADER_LEN {
            return false;
        }
        let source_port = u16::from_be_bytes([body[0], body[1]]);
        let destination_port = u16::from_be_bytes([body[2], body[3]]);
        let length = usize::from(u16::from_be_bytes([body[4], body[5]]));
        if length < UDP_HEADER_LEN || length > body.len() {
            return false;
        }
        if checksum6(&source, &destination, 17, &body[..length]) != 0 {
            return false;
        }
        if source_port == crate::dhcpv6::SERVER_PORT
            && destination_port == crate::dhcpv6::CLIENT_PORT
            && self.dhcp6.is_some()
        {
            self.dhcp6_input(&body[UDP_HEADER_LEN..length]);
            return true;
        }
        let Some(index) = self.v6.udp.iter().position(|endpoint| {
            endpoint.open
                && (endpoint.local == destination
                    || endpoint.multicast.contains(&destination))
                && endpoint.port == destination_port
                && endpoint.peer.map_or(true, |(peer, port)| peer == source && port == source_port)
        }) else {
            return false;
        };
        if self.http_owns_udp(UDP6 | index)
            && (self.v6.udp[index].rx.len() >= 4 || length - UDP_HEADER_LEN > 1472)
        {
            return false;
        }
        self.v6.udp[index].rx.push(Udp6Datagram {
            source,
            source_port,
            payload: body[UDP_HEADER_LEN..length].to_vec(),
        });
        true
    }

    fn input6_tcp(&mut self, source: Ipv6Addr, destination: Ipv6Addr, body: &[u8]) -> bool {
        if checksum6(&source, &destination, 6, body) != 0 {
            return false;
        }
        let Some(segment) = TcpSegment::parse_checked(body) else {
            return false;
        };
        let Some(index) = self.tcp.iter().position(|endpoint| {
            !endpoint.cb.state.is_closed()
                && endpoint.addresses6 == Some((destination, source))
                && endpoint.local_port == segment.destination_port
                && endpoint.remote_port == segment.source_port
        }).or_else(|| {
            self.tcp.iter().position(|endpoint| {
                endpoint.addresses6.map(|(local, _)| local) == Some(destination)
                    && endpoint.local_port == segment.destination_port
                    && endpoint.cb.state == TcpState::Listen
            })
        }) else {
            return false;
        };
        self.dispatch_tcp(
            index,
            super::Ipv4Address::ZERO,
            super::Ipv4Address::ZERO,
            Some((destination, source)),
            &segment,
        );
        true
    }

    /// Emit one TCP segment for an IPv6 endpoint.
    pub(super) fn emit_tcp6(
        &mut self,
        id: usize,
        local: Ipv6Addr,
        peer: Ipv6Addr,
        plan: crate::tcp_state::SendPlan,
        data: &[u8],
    ) -> bool {
        if data.len() > MAX_PAYLOAD {
            return false;
        }
        let window = self.tcp[id].window();
        let ttl = self.tcp[id].ttl;
        let mut segment = [0u8; TCP_HEADER_LEN + MAX_PAYLOAD];
        let mss = if plan.flags.has(crate::tcp::TcpFlags::SYN) {
            self.interfaces.iter()
                .find(|i| i.up && i.kind == super::InterfaceKind::Ethernet &&
                    (local.is_unspecified() || i.link_local == Some(local)
                        || i.ipv6_global.is_some_and(|(ip, _)| ip == local)))
                .map(|i| i.ipv6_mtu.clamp(1280, super::ETHERNET_MTU) - 60)
        } else { None };
        let Some(len) = TcpSegment::encode(
            self.tcp[id].local_port,
            self.tcp[id].remote_port,
            plan.sequence,
            plan.acknowledgment,
            plan.flags,
            window,
            mss,
            data,
            &mut segment,
        ) else {
            return false;
        };
        let checksum = checksum6(&local, &peer, 6, &segment[..len]);
        segment[16..18]
            .copy_from_slice(&(if checksum == 0 { 0xffff } else { checksum }).to_be_bytes());
        emit_ipv6(self, local, peer, 6, &segment[..len], ttl)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipv6_link_local_and_ndp_resolution() {
        use crate::nic::{NicDriverKind, NicInfo, NicStatus};
        use crate::stack::{InterfaceKind, NetworkInterface};
        let mut stack = super::super::NetworkStack::new();
        let nic = NicInfo {
            pci_address: alloc::string::String::from("00:03.0"),
            driver: NicDriverKind::IntelE1000,
            mac: MacAddress([0x52, 0x54, 0x00, 0x12, 0x34, 0x56]),
            status: NicStatus::Up { speed_mbps: 1000 },
        };
        stack.add_interface(NetworkInterface::from_nic(
            &nic,
            super::super::Ipv4Address::new([10, 0, 2, 15]),
            Some(super::super::Ipv4Address::new([10, 0, 2, 2])),
            24,
        ));
        let link = stack.ipv6_link_local().expect("link-local");
        assert_eq!(
            link.octets(),
            [0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0x50, 0x54, 0, 0xff, 0xfe, 0x12, 0x34, 0x56]
        );
        assert_eq!(
            stack.interfaces.last().map(|i| i.kind),
            Some(InterfaceKind::Ethernet)
        );

        let id = stack.udp6_bind(link, 50000).unwrap();
        let target = Ipv6Addr::from([
            0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0x02, 0, 0, 0, 0, 0, 0, 0x99,
        ]);
        assert!(stack.udp6_send_to(id, target, 50000, b"ndp"));
        assert_eq!(stack.pending6_len(), 1);
        let solicitation = stack.pending_tx.back().unwrap().clone();
        let frame = EthernetFrame::parse(&solicitation).unwrap();
        assert_eq!(frame.ether_type, EtherType::Ipv6);
        let (source, destination, next, hop, body) = parse_ipv6(frame.payload).unwrap();
        assert_eq!(source, link);
        assert_eq!(destination, solicited_node(&target));
        assert_eq!(next, 58);
        assert_eq!(hop, 255);
        assert_eq!(body[0], 135);
        assert_eq!(&body[8..24], &target.octets());
        assert_eq!(checksum6(&source, &destination, 58, body), 0);

        let target_mac = MacAddress([0x02, 0x00, 0x00, 0x00, 0x00, 0x99]);
        let mut advertisement = [0u8; 32];
        advertisement[0] = 136;
        advertisement[4..8].copy_from_slice(&0x6000_0000u32.to_be_bytes());
        advertisement[8..24].copy_from_slice(&target.octets());
        advertisement[24] = 2;
        advertisement[25] = 1;
        advertisement[26..32].copy_from_slice(&target_mac.0);
        let checksum = checksum6(&target, &link, 58, &advertisement);
        advertisement[2..4]
            .copy_from_slice(&(if checksum == 0 { 0xffff } else { checksum }).to_be_bytes());
        let mut ip = [0u8; HEADER_LEN + 32];
        let ip_len = build_ipv6(target, link, 58, 32, 255, &mut ip).unwrap();
        ip[HEADER_LEN..ip_len].copy_from_slice(&advertisement);
        let mut wire = [0u8; 14 + HEADER_LEN + 32];
        let total = EthernetFrame::build(
            stack.interfaces.last().unwrap().mac,
            target_mac,
            EtherType::Ipv6,
            &ip[..ip_len],
            &mut wire,
        )
        .unwrap();
        stack.receive(&wire[..total]);
        assert_eq!(stack.neighbor6_mac(target), Some(target_mac));
        assert_eq!(stack.pending6_len(), 0);
        let resolved = stack.pending_tx.back().unwrap().clone();
        let resolved_frame = EthernetFrame::parse(&resolved).unwrap();
        assert_eq!(resolved_frame.destination, target_mac);
        let (_, _, next, _, udp) = parse_ipv6(resolved_frame.payload).unwrap();
        assert_eq!(next, 17);
        assert_eq!(&udp[8..11], b"ndp");
    }

    #[test]
    fn ndp_neighbor_solicitation_gets_advertisement() {
        use crate::nic::{NicDriverKind, NicInfo, NicStatus};
        use crate::stack::NetworkInterface;
        let mut stack = super::super::NetworkStack::new();
        let nic = NicInfo {
            pci_address: alloc::string::String::from("00:04.0"),
            driver: NicDriverKind::IntelE1000,
            mac: MacAddress([0x52, 0x54, 0x00, 0xaa, 0xbb, 0xcc]),
            status: NicStatus::Up { speed_mbps: 1000 },
        };
        stack.add_interface(NetworkInterface::from_nic(
            &nic,
            super::super::Ipv4Address::new([10, 0, 2, 16]),
            None,
            24,
        ));
        let link = stack.ipv6_link_local().unwrap();
        let peer = Ipv6Addr::from([
            0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0x02, 0, 0, 0, 0, 0, 0, 0x42,
        ]);
        let peer_mac = MacAddress([0x02, 0x00, 0x00, 0x00, 0x00, 0x42]);
        let mut solicitation = [0u8; 32];
        solicitation[0] = 135;
        solicitation[8..24].copy_from_slice(&link.octets());
        solicitation[24] = 1;
        solicitation[25] = 1;
        solicitation[26..32].copy_from_slice(&peer_mac.0);
        let checksum = checksum6(&peer, &solicited_node(&link), 58, &solicitation);
        solicitation[2..4]
            .copy_from_slice(&(if checksum == 0 { 0xffff } else { checksum }).to_be_bytes());
        let mut ip = [0u8; HEADER_LEN + 32];
        let ip_len = build_ipv6(peer, solicited_node(&link), 58, 32, 255, &mut ip).unwrap();
        ip[HEADER_LEN..ip_len].copy_from_slice(&solicitation);
        let mut wire = [0u8; 14 + HEADER_LEN + 32];
        let total = EthernetFrame::build(
            multicast_mac(&solicited_node(&link)),
            peer_mac,
            EtherType::Ipv6,
            &ip[..ip_len],
            &mut wire,
        )
        .unwrap();
        let mut events = stack.receive(&wire[..total]);
        events.clear();
        assert_eq!(stack.neighbor6_mac(peer), Some(peer_mac));
        let reply = stack.pending_tx.back().unwrap().clone();
        let reply_frame = EthernetFrame::parse(&reply).unwrap();
        assert_eq!(reply_frame.destination, peer_mac);
        let (source, destination, next, _, body) = parse_ipv6(reply_frame.payload).unwrap();
        assert_eq!(source, link);
        assert_eq!(destination, peer);
        assert_eq!(next, 58);
        assert_eq!(body[0], 136);
        assert_eq!(checksum6(&source, &destination, 58, body), 0);
    }

    #[test]
    fn router_solicitation_and_advertisement_configure_routing() {
        use crate::nic::{NicDriverKind, NicInfo, NicStatus};
        use crate::stack::NetworkInterface;
        let mut stack = super::super::NetworkStack::new();
        let nic = NicInfo {
            pci_address: alloc::string::String::from("00:05.0"),
            driver: NicDriverKind::IntelE1000,
            mac: MacAddress([0x52, 0x54, 0x00, 0x11, 0x22, 0x33]),
            status: NicStatus::Up { speed_mbps: 1000 },
        };
        stack.add_interface(NetworkInterface::from_nic(
            &nic,
            super::super::Ipv4Address::new([10, 0, 2, 17]),
            None,
            24,
        ));
        let link = stack.ipv6_link_local().unwrap();
        assert!(stack.router_solicit());
        let solicitation = stack.pending_tx.back().unwrap().clone();
        let frame = EthernetFrame::parse(&solicitation).unwrap();
        let (source, destination, next, hop, body) = parse_ipv6(frame.payload).unwrap();
        assert_eq!(source, link);
        assert_eq!(next, 58);
        assert_eq!(hop, 255);
        assert_eq!(body[0], 133);
        let all_routers = Ipv6Addr::from([
            0xff, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2,
        ]);
        assert_eq!(destination, all_routers);
        assert_eq!(checksum6(&source, &destination, 58, body), 0);

        let router = Ipv6Addr::from([
            0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0x02, 0, 0, 0, 0, 0, 0, 1,
        ]);
        let router_mac = MacAddress([0x02, 0x00, 0x00, 0x00, 0x00, 0x01]);
        let mut advertisement = [0u8; 56];
        advertisement[0] = 134;
        advertisement[4] = 64;
        advertisement[6..8].copy_from_slice(&1800u16.to_be_bytes());
        advertisement[16] = 1;
        advertisement[17] = 1;
        advertisement[18..24].copy_from_slice(&router_mac.0);
        advertisement[24] = 3;
        advertisement[25] = 4;
        advertisement[26] = 64;
        advertisement[27] = 0xc0;
        advertisement[40..48].copy_from_slice(&[0x20, 0x01, 0x0d, 0xb8, 0, 1, 0, 0]);
        let all_nodes = Ipv6Addr::from([
            0xff, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1,
        ]);
        let checksum = checksum6(&router, &all_nodes, 58, &advertisement);
        advertisement[2..4]
            .copy_from_slice(&(if checksum == 0 { 0xffff } else { checksum }).to_be_bytes());
        let mut ip = [0u8; HEADER_LEN + 56];
        let ip_len = build_ipv6(router, all_nodes, 58, 56, 255, &mut ip).unwrap();
        ip[HEADER_LEN..ip_len].copy_from_slice(&advertisement);
        let mut wire = [0u8; 14 + HEADER_LEN + 56];
        let total = EthernetFrame::build(
            multicast_mac(&all_nodes),
            router_mac,
            EtherType::Ipv6,
            &ip[..ip_len],
            &mut wire,
        )
        .unwrap();
        stack.receive(&wire[..total]);
        let mut global_octets = [0u8; 16];
        global_octets[..8].copy_from_slice(&[0x20, 0x01, 0x0d, 0xb8, 0, 1, 0, 0]);
        global_octets[8..].copy_from_slice(&link.octets()[8..]);
        assert_eq!(stack.ipv6_global(), Some(Ipv6Addr::from(global_octets)));
        assert_eq!(stack.ipv6_router(), Some(router));
        assert_eq!(stack.neighbor6_mac(router), Some(router_mac));

        let id = stack.udp6_bind(link, 50001).unwrap();
        let remote = Ipv6Addr::from([
            0x20, 0x01, 0x0d, 0xb8, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x42,
        ]);
        assert!(stack.udp6_send_to(id, remote, 50001, b"wan"));
        let routed = stack.pending_tx.back().unwrap().clone();
        let routed_frame = EthernetFrame::parse(&routed).unwrap();
        assert_eq!(routed_frame.destination, router_mac);
        let (_, destination, next, _, udp) = parse_ipv6(routed_frame.payload).unwrap();
        assert_eq!(destination, remote);
        assert_eq!(next, 17);
        assert_eq!(&udp[8..11], b"wan");
    }

    #[test]
    fn ipv6_mss_follows_only_valid_mtu_advertisements() {
        let mut stack = crate::stack::tests::stack_with_nic();
        let link = stack.ipv6_link_local().unwrap();
        let router = "fe80::1".parse::<Ipv6Addr>().unwrap();
        let all_nodes = "ff02::1".parse::<Ipv6Addr>().unwrap();
        let mac = MacAddress([2, 0, 0, 0, 0, 1]);
        stack.learn_neighbor(router, mac);
        for (option, hop, expected) in [
            (1400u32, 254, 1500u16), (1400, 255, 1400), (9000, 255, 1400),
            (1279, 255, 1400), (1280, 255, 1280),
        ] {
            let mut ra = [0; 24];
            ra[0] = 134;
            ra[16..18].copy_from_slice(&[5, 1]);
            ra[20..24].copy_from_slice(&option.to_be_bytes());
            let checksum = checksum6(&router, &all_nodes, 58, &ra);
            ra[2..4].copy_from_slice(&checksum.to_be_bytes());
            assert_eq!(stack.input6_icmp(router, all_nodes, &ra, hop), hop == 255);
            assert!(stack.interfaces.iter().all(|i| i.ipv4_mtu == 1500));
            stack.pending_tx.clear();
            stack.tcp6_connect(link, router, 443).unwrap();
            let data = stack.take_tx_frame().unwrap();
            let frame = EthernetFrame::parse(&data).unwrap();
            let (source, destination, protocol, _, raw) = parse_ipv6(frame.payload).unwrap();
            assert_eq!((source, destination, protocol), (link, router, 6));
            assert_eq!(checksum6(&source, &destination, 6, raw), 0);
            let syn = TcpSegment::parse_checked(raw).unwrap();
            assert!(syn.flags.has(crate::tcp::TcpFlags::SYN) && syn.payload.is_empty());
            assert_eq!(syn.data_offset, 24);
            assert_eq!(&raw[20..22], &[2, 4]);
            assert_eq!(&raw[22..24], &(expected - 60).to_be_bytes());
        }
        stack.ethernet_carrier(false);
        assert!(stack.interfaces.iter().all(|i| i.ipv6_mtu == 1500));
    }

    #[test]
    fn tcp6_link_local_connect_and_accept() {
        use crate::nic::{NicDriverKind, NicInfo, NicStatus};
        use crate::stack::NetworkInterface;
        let mut stack = super::super::NetworkStack::new();
        let nic = NicInfo {
            pci_address: alloc::string::String::from("00:07.0"),
            driver: NicDriverKind::IntelE1000,
            mac: MacAddress([0x52, 0x54, 0x00, 0x12, 0x34, 0x57]),
            status: NicStatus::Up { speed_mbps: 1000 },
        };
        stack.add_interface(NetworkInterface::from_nic(
            &nic,
            super::super::Ipv4Address::new([10, 0, 2, 19]),
            None,
            24,
        ));
        let link = stack.ipv6_link_local().unwrap();
        let listener = stack.tcp6_listen_at(link, 49020).unwrap();
        let client = stack.tcp6_connect(link, link, 49020).unwrap();
        for _ in 0..8 {
            stack.tcp_pump();
            if stack.tcp_state(client) == TcpState::Established { break; }
        }
        assert_eq!(stack.tcp_state(client), TcpState::Established);
        assert_eq!(stack.tcp6_local(listener).map(|(_, port)| port), Some(49020));
        let accepted = stack.tcp_accept(listener).expect("accepted link-local child");
        assert_eq!(stack.tcp_state(accepted), TcpState::Established);
        assert_eq!(stack.tcp6_peer(client), Some((link, 49020)));
    }

    #[test]
    fn udp6_multicast_join_leave_and_loopback() {
        use crate::nic::{NicDriverKind, NicInfo, NicStatus};
        use crate::stack::NetworkInterface;
        let mut stack = super::super::NetworkStack::new();
        let nic = NicInfo {
            pci_address: alloc::string::String::from("00:06.0"),
            driver: NicDriverKind::IntelE1000,
            mac: MacAddress([0x52, 0x54, 0x00, 0x12, 0x34, 0x56]),
            status: NicStatus::Up { speed_mbps: 1000 },
        };
        stack.add_interface(NetworkInterface::from_nic(
            &nic,
            super::super::Ipv4Address::new([10, 0, 2, 18]),
            None,
            24,
        ));
        let link = stack.ipv6_link_local().unwrap();
        let id = stack.udp6_bind(link, 50010).unwrap();
        let group = Ipv6Addr::from([
            0xff, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x12, 0x34,
        ]);
        assert!(stack.udp6_join_multicast(id, group));
        let join = stack.pending_tx.back().unwrap().clone();
        let frame = EthernetFrame::parse(&join).unwrap();
        let (_, destination, next, hop, body) = parse_ipv6(frame.payload).unwrap();
        assert_eq!(destination, group);
        assert_eq!(next, 58);
        assert_eq!(hop, 1);
        assert_eq!(body[0], 131);
        assert_eq!(checksum6(&link, &destination, 58, body), 0);
        assert!(stack.udp6_send_to(id, group, 50010, b"mld"));
        stack.tcp_pump();
        let mut buffer = [0u8; 8];
        let received = stack.udp6_recv(id, &mut buffer).unwrap();
        assert_eq!(received.0, 3);
        assert_eq!(&buffer[..3], b"mld");
        assert!(stack.udp6_leave_multicast(id, group));
        let leave = stack.pending_tx.back().unwrap().clone();
        let frame = EthernetFrame::parse(&leave).unwrap();
        let (_, _, _, _, body) = parse_ipv6(frame.payload).unwrap();
        assert_eq!(body[0], 132);
    }

    #[test]
    fn udp6_frame_reaches_input() {
        let mut stack = crate::stack::NetworkStack::new();
        let id = stack.udp6_bind(Ipv6Addr::LOCALHOST, 49000).unwrap();
        assert!(stack.udp6_send_to(id, Ipv6Addr::LOCALHOST, 49000, b"v6"));
        assert_eq!(stack.loopback_rx.len(), 1);
        let frame_bytes = stack.loopback_rx[0].clone();
        {
            let frame = EthernetFrame::parse(&frame_bytes).unwrap();
            assert_eq!(frame.ether_type, EtherType::Ipv6);
            let (source, destination, next, _hop, body) = parse_ipv6(frame.payload).unwrap();
            assert_eq!(next, 17);
            let mut expected = [0u8; 32];
            let expected_len = build_udp6(
                Ipv6Addr::LOCALHOST,
                Ipv6Addr::LOCALHOST,
                49000,
                49000,
                b"v6",
                &mut expected,
            )
            .unwrap();
            assert_eq!(&expected[..expected_len], body);
            assert_eq!(checksum6(&source, &destination, 17, body), 0);
        }
        stack.tcp_pump();
        assert_eq!(stack.v6.udp[0].rx.len(), 1);
    }

    #[test]
    fn udp6_checksum_roundtrips() {
        let source = Ipv6Addr::LOCALHOST;
        let destination = Ipv6Addr::LOCALHOST;
        let mut buffer = [0u8; 32];
        let length =
            build_udp6(source, destination, 1234, 1234, b"v6", &mut buffer).unwrap();
        assert_eq!(
            checksum6(&source, &destination, 17, &buffer[..length]),
            0
        );
    }

    fn receive_v6_payload(
        stack: &mut super::super::NetworkStack,
        source: Ipv6Addr,
        destination: Ipv6Addr,
        next: u8,
        payload: &[u8],
    ) {
        let mut ip = [0u8; HEADER_LEN + 2048];
        let ip_len = build_ipv6(source, destination, next, payload.len(), 255, &mut ip).unwrap();
        ip[HEADER_LEN..ip_len].copy_from_slice(payload);
        let mut wire = [0u8; 14 + HEADER_LEN + 2048];
        let total = EthernetFrame::build(
            MacAddress::ZERO,
            MacAddress::ZERO,
            EtherType::Ipv6,
            &ip[..ip_len],
            &mut wire,
        )
        .unwrap();
        stack.receive(&wire[..total]);
    }

    fn udp_payload_bytes(source: Ipv6Addr, destination: Ipv6Addr, payload: &[u8]) -> Vec<u8> {
        let mut udp = [0u8; UDP_HEADER_LEN + 1472];
        let len = build_udp6(source, destination, 50000, 50001, payload, &mut udp).unwrap();
        udp[..len].to_vec()
    }

    #[test]
    fn extension_header_chain_delivers_udp() {
        let mut stack = crate::stack::NetworkStack::new();
        let id = stack.udp6_bind(Ipv6Addr::LOCALHOST, 50001).unwrap();
        let udp = udp_payload_bytes(Ipv6Addr::LOCALHOST, Ipv6Addr::LOCALHOST, b"ext-chain");
        let mut body = Vec::new();
        // Hop-by-Hop (next 60, one PadN option), Destination Options (next 17).
        body.extend_from_slice(&[60, 0, 1, 4, 0, 0, 0, 0]);
        body.extend_from_slice(&[17, 0, 1, 4, 0, 0, 0, 0]);
        body.extend_from_slice(&udp);
        receive_v6_payload(
            &mut stack,
            Ipv6Addr::LOCALHOST,
            Ipv6Addr::LOCALHOST,
            0,
            &body,
        );
        let mut buffer = [0u8; 16];
        let (count, source, port) = stack.udp6_recv(id, &mut buffer).unwrap();
        assert_eq!(&buffer[..count], b"ext-chain");
        assert_eq!((source, port), (Ipv6Addr::LOCALHOST, 50000));

        // Routing header + Authentication Header + UDP also reaches the socket.
        let udp = udp_payload_bytes(Ipv6Addr::LOCALHOST, Ipv6Addr::LOCALHOST, b"auth-route");
        let mut body = Vec::new();
        body.extend_from_slice(&[51, 0, 0, 0, 0, 0, 0, 0]); // routing, seg left 0
        body.extend_from_slice(&[17, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 2]); // AH length 12
        body.extend_from_slice(&udp);
        receive_v6_payload(
            &mut stack,
            Ipv6Addr::LOCALHOST,
            Ipv6Addr::LOCALHOST,
            43,
            &body,
        );
        let (count, _, _) = stack.udp6_recv(id, &mut buffer).unwrap();
        assert_eq!(&buffer[..count], b"auth-route");
    }

    #[test]
    fn fragmented_udp6_is_reassembled_in_either_order() {
        let mut stack = crate::stack::NetworkStack::new();
        let id = stack.udp6_bind(Ipv6Addr::LOCALHOST, 50001).unwrap();
        let udp = udp_payload_bytes(Ipv6Addr::LOCALHOST, Ipv6Addr::LOCALHOST, b"fragmented-payload!");
        let split = 16usize;
        let make_fragment = |offset: usize, more: bool, part: &[u8]| {
            let mut body = Vec::new();
            body.push(17); // next header
            body.push(0); // reserved
            let raw = ((offset / 8) as u16) << 3 | u16::from(more);
            body.extend_from_slice(&raw.to_be_bytes());
            body.extend_from_slice(&0x1122_3344u32.to_be_bytes());
            body.extend_from_slice(part);
            body
        };
        let second = make_fragment(split, false, &udp[split..]);
        let first = make_fragment(0, true, &udp[..split]);
        receive_v6_payload(&mut stack, Ipv6Addr::LOCALHOST, Ipv6Addr::LOCALHOST, 44, &second);
        let mut buffer = [0u8; 32];
        assert!(stack.udp6_recv(id, &mut buffer).is_none());
        receive_v6_payload(&mut stack, Ipv6Addr::LOCALHOST, Ipv6Addr::LOCALHOST, 44, &first);
        let (count, _, _) = stack.udp6_recv(id, &mut buffer).unwrap();
        assert_eq!(&buffer[..count], b"fragmented-payload!");

        // First fragment before last, overlapping fragment rejected, and the
        // completed datagram is delivered.
        let udp = udp_payload_bytes(Ipv6Addr::LOCALHOST, Ipv6Addr::LOCALHOST, b"ordered-payload!");
        let second = make_fragment(split, false, &udp[split..]);
        let first = make_fragment(0, true, &udp[..split]);
        receive_v6_payload(&mut stack, Ipv6Addr::LOCALHOST, Ipv6Addr::LOCALHOST, 44, &first);
        assert!(stack.udp6_recv(id, &mut buffer).is_none());
        receive_v6_payload(&mut stack, Ipv6Addr::LOCALHOST, Ipv6Addr::LOCALHOST, 44, &second);
        let (count, _, _) = stack.udp6_recv(id, &mut buffer).unwrap();
        assert_eq!(&buffer[..count], b"ordered-payload!");

        let overlap_id = 0x5566_7788u32.to_be_bytes();
        let mut first_part = make_fragment(0, true, &udp[..split]);
        first_part[4..8].copy_from_slice(&overlap_id);
        let mut last_part = make_fragment(split, false, &udp[split..]);
        last_part[4..8].copy_from_slice(&overlap_id);
        let mut overlapping = make_fragment(8, true, &udp[8..24]);
        overlapping[4..8].copy_from_slice(&overlap_id);
        receive_v6_payload(&mut stack, Ipv6Addr::LOCALHOST, Ipv6Addr::LOCALHOST, 44, &first_part);
        // Overlapping fragment discards the partial slot instead of poisoning it.
        receive_v6_payload(&mut stack, Ipv6Addr::LOCALHOST, Ipv6Addr::LOCALHOST, 44, &overlapping);
        receive_v6_payload(&mut stack, Ipv6Addr::LOCALHOST, Ipv6Addr::LOCALHOST, 44, &last_part);
        assert!(stack.udp6_recv(id, &mut buffer).is_none());
        receive_v6_payload(&mut stack, Ipv6Addr::LOCALHOST, Ipv6Addr::LOCALHOST, 44, &first_part);
        let (count, _, _) = stack.udp6_recv(id, &mut buffer).unwrap();
        assert_eq!(&buffer[..count], b"ordered-payload!");

        // Atomic fragments are processed directly without reassembly state.
        let atomic = make_fragment(0, false, &udp);
        assert_eq!(stack.v6.fragments.len(), 0);
        receive_v6_payload(&mut stack, Ipv6Addr::LOCALHOST, Ipv6Addr::LOCALHOST, 44, &atomic);
        let (count, _, _) = stack.udp6_recv(id, &mut buffer).unwrap();
        assert_eq!(&buffer[..count], b"ordered-payload!");
    }

    #[test]
    fn malformed_or_excessive_extension_headers_are_rejected() {
        let mut stack = crate::stack::NetworkStack::new();
        let id = stack.udp6_bind(Ipv6Addr::LOCALHOST, 50001).unwrap();
        let udp = udp_payload_bytes(Ipv6Addr::LOCALHOST, Ipv6Addr::LOCALHOST, b"bad");
        // Header length points past the payload.
        let mut body = Vec::from(&[17u8, 4, 1, 4, 0, 0, 0, 0][..]);
        body.extend_from_slice(&udp);
        receive_v6_payload(&mut stack, Ipv6Addr::LOCALHOST, Ipv6Addr::LOCALHOST, 60, &body);
        let mut buffer = [0u8; 16];
        assert!(stack.udp6_recv(id, &mut buffer).is_none());

        // More than eight chained extension headers exceeds the walker budget.
        let mut body = Vec::new();
        for _ in 0..9 {
            body.extend_from_slice(&[60, 0, 0, 0, 0, 0, 0, 0]);
        }
        body.extend_from_slice(&udp);
        receive_v6_payload(&mut stack, Ipv6Addr::LOCALHOST, Ipv6Addr::LOCALHOST, 60, &body);
        assert!(stack.udp6_recv(id, &mut buffer).is_none());

        // Hop-by-Hop is only legal as the first extension header.
        let mut bad = Vec::from(&[60u8, 0, 0, 0, 0, 0, 0, 0][..]);
        bad.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
        bad.extend_from_slice(&udp);
        receive_v6_payload(&mut stack, Ipv6Addr::LOCALHOST, Ipv6Addr::LOCALHOST, 60, &bad);
        assert!(stack.udp6_recv(id, &mut buffer).is_none());
    }

    #[test]
    fn dhcpv6_exchange_configures_address_and_dns_over_ethernet() {
        use crate::nic::{NicDriverKind, NicInfo, NicStatus};
        use crate::stack::NetworkInterface;
        let mut stack = super::super::NetworkStack::new();
        let nic = NicInfo {
            pci_address: alloc::string::String::from("00:08.0"),
            driver: NicDriverKind::IntelE1000,
            mac: MacAddress([0x52, 0x54, 0x00, 0x12, 0x34, 0x58]),
            status: NicStatus::Up { speed_mbps: 1000 },
        };
        stack.add_interface(NetworkInterface::from_nic(
            &nic,
            super::super::Ipv4Address::new([10, 0, 2, 20]),
            None,
            24,
        ));
        let guest_link = stack.ipv6_link_local().unwrap();
        assert!(stack.dhcp6_start());
        let solicit_frame = stack.take_tx_frame().expect("solicit frame");
        let parsed = EthernetFrame::parse(&solicit_frame).unwrap();
        assert_eq!(
            parsed.destination,
            multicast_mac(&crate::dhcpv6::ALL_SERVERS)
        );
        let (source, destination, next, hop, udp) = parse_ipv6(parsed.payload).unwrap();
        assert_eq!(source, guest_link);
        assert_eq!(destination, crate::dhcpv6::ALL_SERVERS);
        assert_eq!((next, hop), (17, 1));
        assert_eq!(u16::from_be_bytes([udp[0], udp[1]]), crate::dhcpv6::CLIENT_PORT);
        assert_eq!(u16::from_be_bytes([udp[2], udp[3]]), crate::dhcpv6::SERVER_PORT);
        assert_eq!(checksum6(&source, &destination, 17, &udp[..usize::from(u16::from_be_bytes([udp[4], udp[5]]))]), 0);
        let solicit = crate::dhcpv6::parse_message(&udp[8..]).unwrap();
        assert_eq!(solicit.msg_type, crate::dhcpv6::MSG_SOLICIT);
        let mut tx = solicit.transaction;
        let client_id = solicit.client_id.clone().expect("client id");
        assert!(!stack.dhcp6_start());
        stack.tcp_tick(999);
        assert!(stack.take_tx_frame().is_none());
        stack.tcp_tick(1000);
        let retry_frame = stack.take_tx_frame().expect("dhcp6 retry");
        let retry_parsed = EthernetFrame::parse(&retry_frame).unwrap();
        let (_, _, _, _, retry_udp) = parse_ipv6(retry_parsed.payload).unwrap();
        let retry = crate::dhcpv6::parse_message(&retry_udp[8..]).unwrap();
        assert_eq!(retry.msg_type, crate::dhcpv6::MSG_SOLICIT);
        assert_eq!(retry.transaction, tx);

        let server_link = Ipv6Addr::from([
            0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0x02, 0, 0, 0, 0, 0, 0, 0x53,
        ]);
        // NoAddrsAvail resets the client and immediately emits a new Solicit.
        let mut error_reply = Vec::new();
        error_reply.push(crate::dhcpv6::MSG_ADVERTISE);
        error_reply.extend_from_slice(&tx);
        let push_err = |packet: &mut Vec<u8>, code: u16, data: &[u8]| {
            packet.extend_from_slice(&code.to_be_bytes());
            packet.extend_from_slice(&(data.len() as u16).to_be_bytes());
            packet.extend_from_slice(data);
        };
        push_err(&mut error_reply, crate::dhcpv6::OPT_CLIENTID, &client_id);
        push_err(&mut error_reply, crate::dhcpv6::OPT_SERVERID, b"srv");
        push_err(&mut error_reply, crate::dhcpv6::OPT_STATUS_CODE, &[0, 2]);
        let mut err_udp = [0u8; 512];
        let err_len = build_udp6(
            server_link,
            guest_link,
            crate::dhcpv6::SERVER_PORT,
            crate::dhcpv6::CLIENT_PORT,
            &error_reply,
            &mut err_udp,
        )
        .unwrap();
        receive_v6_payload(&mut stack, server_link, guest_link, 17, &err_udp[..err_len]);
        assert!(!stack.dhcp6_bound);
        let restart_frame = stack.take_tx_frame().expect("restarted solicit");
        let restart_parsed = EthernetFrame::parse(&restart_frame).unwrap();
        let (_, _, _, _, restart_udp) = parse_ipv6(restart_parsed.payload).unwrap();
        let restart = crate::dhcpv6::parse_message(&restart_udp[8..]).unwrap();
        assert_eq!(restart.msg_type, crate::dhcpv6::MSG_SOLICIT);
        assert_ne!(restart.transaction, tx);
        tx = restart.transaction;
        let address = Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0x77);
        let dns = Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0x99);
        let mut ia_body = Vec::new();
        ia_body.extend_from_slice(&1u32.to_be_bytes());
        ia_body.extend_from_slice(&0u32.to_be_bytes());
        ia_body.extend_from_slice(&0u32.to_be_bytes());
        ia_body.extend_from_slice(&crate::dhcpv6::OPT_IAADDR.to_be_bytes());
        ia_body.extend_from_slice(&24u16.to_be_bytes());
        ia_body.extend_from_slice(&address.octets());
        ia_body.extend_from_slice(&1800u32.to_be_bytes());
        ia_body.extend_from_slice(&3600u32.to_be_bytes());
        let build_reply = |msg_type: u8, tx: [u8; 3]| {
            let mut packet = Vec::new();
            packet.push(msg_type);
            packet.extend_from_slice(&tx);
            let push = |packet: &mut Vec<u8>, code: u16, data: &[u8]| {
                packet.extend_from_slice(&code.to_be_bytes());
                packet.extend_from_slice(&(data.len() as u16).to_be_bytes());
                packet.extend_from_slice(data);
            };
            push(&mut packet, crate::dhcpv6::OPT_CLIENTID, &client_id);
            push(&mut packet, crate::dhcpv6::OPT_SERVERID, b"srv");
            push(&mut packet, crate::dhcpv6::OPT_IA_NA, &ia_body);
            push(&mut packet, crate::dhcpv6::OPT_DNS_SERVERS, &dns.octets());
            packet
        };
        let advertise = build_reply(crate::dhcpv6::MSG_ADVERTISE, tx);
        let mut udp_buf = [0u8; 512];
        let len = build_udp6(
            server_link,
            guest_link,
            crate::dhcpv6::SERVER_PORT,
            crate::dhcpv6::CLIENT_PORT,
            &advertise,
            &mut udp_buf,
        )
        .unwrap();
        receive_v6_payload(
            &mut stack,
            server_link,
            guest_link,
            17,
            &udp_buf[..len],
        );
        let request_frame = stack.take_tx_frame().expect("request frame");
        let parsed = EthernetFrame::parse(&request_frame).unwrap();
        let (_, _, _, _, udp) = parse_ipv6(parsed.payload).unwrap();
        let request = crate::dhcpv6::parse_message(&udp[8..]).unwrap();
        assert_eq!(request.msg_type, crate::dhcpv6::MSG_REQUEST);
        assert_ne!(request.transaction, tx);

        let reply = build_reply(crate::dhcpv6::MSG_REPLY, request.transaction);
        let len = build_udp6(
            server_link,
            guest_link,
            crate::dhcpv6::SERVER_PORT,
            crate::dhcpv6::CLIENT_PORT,
            &reply,
            &mut udp_buf,
        )
        .unwrap();
        receive_v6_payload(&mut stack, server_link, guest_link, 17, &udp_buf[..len]);
        assert!(stack.dhcp6_bound);
        assert_eq!(stack.ipv6_global(), Some(address));
        assert_eq!(stack.ipv6_dns_servers(), alloc::vec![dns]);
    }

    #[test]
    fn dns6_query_roundtrip_uses_edns_and_parses_response() {
        let mut stack = crate::stack::NetworkStack::new();
        let client = stack.udp6_bind(Ipv6Addr::LOCALHOST, 53100).unwrap();
        let server = stack.udp6_bind(Ipv6Addr::LOCALHOST, 53101).unwrap();
        let cookie = [1u8, 2, 3, 4, 5, 6, 7, 8];
        let options = [(crate::dns::EDNS_OPTION_COOKIE, &cookie[..])];
        assert!(stack.dns6_send_type_edns(
            client,
            Ipv6Addr::LOCALHOST,
            53101,
            0x3344,
            "orbita.test",
            crate::dns::QTYPE_AAAA,
            true,
            &options,
        ));
        stack.tcp_pump();
        let mut query = [0u8; 512];
        let (query_len, source, source_port) = stack.udp6_recv(server, &mut query).unwrap();
        assert_eq!((source, source_port), (Ipv6Addr::LOCALHOST, 53100));
        assert_eq!(&query[..2], &[0x33, 0x44]);
        let opt = 12 + 13 + 4;
        assert_eq!(query[opt], 0);
        assert_eq!(&query[opt + 1..opt + 3], &crate::dns::QTYPE_OPT.to_be_bytes());
        assert_eq!(&query[opt + 5..opt + 9], &[0, 0, 0x80, 0]);
        assert_eq!(&query[opt + 9..opt + 11], &12u16.to_be_bytes());
        assert_eq!(&query[opt + 11..opt + 15], &[0, 10, 0, 8]);
        assert_eq!(&query[opt + 15..opt + 23], &cookie);
        assert_eq!(query_len, opt + 11 + 12);
        let mut response = Vec::new();
        response.extend_from_slice(&[0x33, 0x44, 0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 1]);
        response.extend_from_slice(&query[12..opt]);
        response.extend_from_slice(&[
            0xC0, 0x0C, 0, 28, 0, 1, 0, 0, 0, 60, 0, 16,
            0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2,
        ]);
        response.extend_from_slice(&[
            0, 0, 41, 0x04, 0xd0, 0, 0, 0x80, 0, 0, 7,
            0, 3, 0, 3, b'a', b'b', b'c',
        ]);
        assert!(stack.udp6_send_to(server, Ipv6Addr::LOCALHOST, 53100, &response));
        stack.tcp_pump();
        let mut answer = [0u8; 512];
        let (answer_len, _, _) = stack.udp6_recv(client, &mut answer).unwrap();
        let mut records = [0u8; 64];
        let details = crate::dns::parse_outcome_details(
            0x3344,
            &answer[..answer_len],
            crate::dns::QTYPE_AAAA,
            &mut records,
        )
        .unwrap();
        assert_eq!(details.outcome, crate::dns::QueryOutcome::Records { used: 18, ttl: 60 });
        assert_eq!(
            &records[..18],
            &[6, 16, 0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2]
        );
        let edns = details.edns.unwrap();
        assert!(edns.dnssec_ok);
        assert_eq!(edns.option(crate::dns::EDNS_OPTION_NSID), Some(b"abc".as_slice()));
    }

    #[test]
    fn router_advertisement_rdnss_populates_ipv6_dns() {
        use crate::nic::{NicDriverKind, NicInfo, NicStatus};
        use crate::stack::NetworkInterface;
        let mut stack = super::super::NetworkStack::new();
        let nic = NicInfo {
            pci_address: alloc::string::String::from("00:09.0"),
            driver: NicDriverKind::IntelE1000,
            mac: MacAddress([0x52, 0x54, 0x00, 0x12, 0x34, 0x59]),
            status: NicStatus::Up { speed_mbps: 1000 },
        };
        stack.add_interface(NetworkInterface::from_nic(
            &nic,
            super::super::Ipv4Address::new([10, 0, 2, 21]),
            None,
            24,
        ));
        let router = Ipv6Addr::from([
            0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0x02, 0, 0, 0, 0, 0, 0, 1,
        ]);
        let router_mac = MacAddress([0x02, 0x00, 0x00, 0x00, 0x00, 0x01]);
        let dns = Ipv6Addr::from([
            0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0x02, 0, 0, 0, 0, 0, 0, 0x53,
        ]);
        let mut advertisement = [0u8; 48];
        advertisement[0] = 134;
        advertisement[4] = 64;
        advertisement[6..8].copy_from_slice(&1800u16.to_be_bytes());
        advertisement[16] = 1;
        advertisement[17] = 1;
        advertisement[18..24].copy_from_slice(&router_mac.0);
        // RDNSS option 25, len 3 (24 bytes): reserved 2, lifetime 4, address 16.
        advertisement[24] = 25;
        advertisement[25] = 3;
        advertisement[26..28].copy_from_slice(&0u16.to_be_bytes());
        advertisement[28..32].copy_from_slice(&3600u32.to_be_bytes());
        advertisement[32..48].copy_from_slice(&dns.octets());
        let all_nodes = Ipv6Addr::from([
            0xff, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1,
        ]);
        let checksum = checksum6(&router, &all_nodes, 58, &advertisement);
        advertisement[2..4]
            .copy_from_slice(&(if checksum == 0 { 0xffff } else { checksum }).to_be_bytes());
        receive_v6_payload(
            &mut stack,
            router,
            all_nodes,
            58,
            &advertisement,
        );
        assert_eq!(stack.ipv6_dns_servers(), alloc::vec![dns]);
        assert_eq!(stack.ipv6_router(), Some(router));
    }
}
