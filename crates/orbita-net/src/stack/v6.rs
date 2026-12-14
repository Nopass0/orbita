//! Minimal IPv6 plumbing for loopback UDP/TCP.
//!
//! The current port has no IPv6 address configuration or neighbour discovery
//! yet. This module implements the on-wire pieces that the stack needs for
//! loopback tests and future ABI work: fixed-header IPv6 parsing/building,
//! IPv6 pseudo-header checksums, UDP6 endpoints and TCP6 demultiplexing.

use core::net::Ipv6Addr;

use orbita_std::Vec;

use crate::ethernet::{EtherType, EthernetFrame, MacAddress};
use crate::tcp::TcpSegment;
use crate::tcp_state::TcpState;

/// Marks a UDP endpoint id that belongs to the IPv6 table.
/// Bit 30 keeps the id positive in the C SDK's signed 64-bit status space.
pub const UDP6: usize = 1usize << 30;

const HEADER_LEN: usize = 40;
const UDP_HEADER_LEN: usize = 8;
const TCP_HEADER_LEN: usize = 20;
const MAX_PAYLOAD: usize = 1500 - HEADER_LEN - TCP_HEADER_LEN;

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

/// IPv6-owned state attached to [`crate::stack::NetworkStack`].
#[derive(Debug, Default)]
pub struct State {
    pub udp: Vec<Udp6Endpoint>,
    pub neighbors: Vec<Neighbor>,
    pending: Vec<Pending6>,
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
    stack.pending_tx.push(frame[..total].to_vec());
    true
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
    } else {
        stack.pending_tx.push(frame[..total].to_vec());
    }
    true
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
    stack.pending_tx.push(frame[..total].to_vec());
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
            stack.pending_tx.push(frame[..total].to_vec());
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
    stack.pending_tx.push(frame[..total].to_vec());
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
    stack.pending_tx.push(frame[..total].to_vec());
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
    pub(super) fn udp6_close(&mut self, id: usize) -> bool {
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

    /// Parse and dispatch one IPv6 Ethernet frame.
    pub(super) fn input6(&mut self, frame: &EthernetFrame<'_>, _loopback: bool) -> bool {
        if frame.ether_type != EtherType::Ipv6 {
            return false;
        }
        let Some((source, destination, next, _hop, body)) = parse_ipv6(frame.payload)
        else {
            return false;
        };
        match next {
            17 => self.input6_udp(source, destination, body),
            6 => self.input6_tcp(source, destination, body),
            58 => self.input6_icmp(source, destination, body),
            _ => false,
        }
    }

    fn input6_icmp(&mut self, source: Ipv6Addr, destination: Ipv6Addr, body: &[u8]) -> bool {
        if body.len() < 8 || checksum6(&source, &destination, 58, body) != 0 {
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
                let mut global = None;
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
                    }
                    position += length;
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
        let Some(index) = self.v6.udp.iter().position(|endpoint| {
            endpoint.open
                && (endpoint.local == destination
                    || endpoint.multicast.contains(&destination))
                && endpoint.port == destination_port
                && endpoint.peer.map_or(true, |(peer, port)| peer == source && port == source_port)
        }) else {
            return false;
        };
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
        let Some(len) = TcpSegment::encode(
            self.tcp[id].local_port,
            self.tcp[id].remote_port,
            plan.sequence,
            plan.acknowledgment,
            plan.flags,
            window,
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
        let solicitation = stack.pending_tx.last().unwrap().clone();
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
        let resolved = stack.pending_tx.last().unwrap().clone();
        let resolved_frame = EthernetFrame::parse(&resolved).unwrap();
        assert_eq!(resolved_frame.destination, target_mac);
        let (_, _, next, _, udp) = parse_ipv6(resolved_frame.payload).unwrap();
        assert_eq!(next, 17);
        assert_eq!(&udp[8..11], b"ndp");
    }

    #[test]
    fn ndp_neighbor_solicitation_gets_advertisement() {
        use crate::nic::{NicDriverKind, NicInfo, NicStatus};
        use crate::stack::{InterfaceKind, NetworkInterface};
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
        let reply = stack.pending_tx.last().unwrap().clone();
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
        let solicitation = stack.pending_tx.last().unwrap().clone();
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
        let routed = stack.pending_tx.last().unwrap().clone();
        let routed_frame = EthernetFrame::parse(&routed).unwrap();
        assert_eq!(routed_frame.destination, router_mac);
        let (_, destination, next, _, udp) = parse_ipv6(routed_frame.payload).unwrap();
        assert_eq!(destination, remote);
        assert_eq!(next, 17);
        assert_eq!(&udp[8..11], b"wan");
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
        let join = stack.pending_tx.last().unwrap().clone();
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
        let leave = stack.pending_tx.last().unwrap().clone();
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
}
