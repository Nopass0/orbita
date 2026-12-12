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
}

/// IPv6-owned state attached to [`crate::stack::NetworkStack`].
#[derive(Debug, Default)]
pub struct State {
    pub udp: Vec<Udp6Endpoint>,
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

fn emit_loopback_frame(
    stack: &mut super::NetworkStack,
    source: Ipv6Addr,
    destination: Ipv6Addr,
    next: u8,
    upper: &[u8],
    hop_limit: u8,
) -> bool {
    if !source.is_loopback() && !destination.is_loopback() {
        // No IPv6 neighbour discovery yet: only loopback is wired.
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
    pub fn udp6_bind(&mut self, local: Ipv6Addr, port: u16) -> Option<usize> {
        if port == 0 || self.v6.udp.iter().any(|e| e.open && e.local == local && e.port == port) {
            return None;
        }
        self.v6.udp.push(Udp6Endpoint {
            local,
            port,
            peer: None,
            rx: Vec::new(),
            open: true,
        });
        Some(UDP6 | (self.v6.udp.len() - 1))
    }

    /// Restrict an IPv6 UDP endpoint to one peer.
    pub fn udp6_connect(&mut self, id: usize, peer: Ipv6Addr, port: u16) -> bool {
        let index = id & !UDP6;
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
        emit_loopback_frame(self, source, destination, 17, &udp[..len], 64)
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
            _ => false,
        }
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
                && endpoint.local == destination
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
        emit_loopback_frame(self, local, peer, 6, &segment[..len], ttl)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
