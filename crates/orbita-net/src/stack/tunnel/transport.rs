//! Physical delivery, path-MTU feedback and the final egress check.
use super::super::{MAX_PENDING_TX, NetworkStack, StackEvent};
use crate::ethernet::{EtherType, EthernetFrame};
use crate::ipv4::{Ipv4Address, Ipv4Header, internet_checksum, protocol};
use crate::udp::UdpDatagram;
use alloc::{vec, vec::Vec};
use core::num::NonZeroU16;

impl NetworkStack {
    // Never send packets to the tunnel endpoint through the tunnel itself.
    // Only protocol output reaches this path. Normal socket sends to the
    // exact same address or port still have to satisfy AllowedIPs.
    pub(super) fn flush_tunnel(&mut self) {
        let Some(c) = &self.vpn else { return };
        if c.out.is_empty() {
            return;
        }
        let endpoint = c.plan.endpoint;
        let port = c.port;
        let Some((iface, next)) = self.route_physical(endpoint.0) else {
            return;
        };
        let source = iface.address;
        if source == Ipv4Address::ZERO
            || source == c.interface.address
            || next == c.interface.address
        {
            return;
        }
        let mac = iface.mac;
        let mtu = iface.ipv4_mtu;
        let Some(dst) = self.arp.lookup(next.0) else {
            if self.tcp_now >= c.arp_after {
                self.vpn.as_mut().unwrap().arp_after = self.tcp_now.saturating_add(750);
                self.arp_physical(next);
            }
            return;
        };
        let c = self.vpn.as_mut().unwrap();
        while self.pending_tx.len() < MAX_PENDING_TX {
            let Some(wire) = c.out.pop_front() else { break };
            let ip_size = 28 + wire.len();
            if ip_size > usize::from(mtu) {
                c.shrink(mtu);
                continue;
            }
            let mut frame = vec![0; 14 + ip_size];
            let Some(len) = UdpDatagram::build(
                source,
                port,
                endpoint.0,
                endpoint.1,
                &wire,
                &mut frame[34..],
            ) else {
                continue;
            };
            if Ipv4Header::build(
                source,
                endpoint.0,
                protocol::UDP,
                len,
                self.next_ip_id,
                64,
                &mut frame[14..],
            )
            .is_none()
            {
                continue;
            }
            self.next_ip_id = self.next_ip_id.wrapping_add(1);
            EthernetFrame::build(dst, mac, EtherType::Ipv4, &[], &mut frame[..14]);
            self.pending_tx.push_back(frame);
        }
    }

    // Authority-based exceptions only cover packets of the specific TCP
    // connection. No global "direct IP" cache, no matching fragments or
    // listener, no permission to send UDP alongside the stream.
    fn direct_stream(&self, h: &Ipv4Header, packet: &[u8], incoming: bool) -> bool {
        if h.protocol != protocol::TCP || h.flags_fragment & !0x4000 != 0 {
            return false;
        }
        let payload = h.payload(packet);
        if payload.len() < crate::tcp::HEADER_LEN {
            return false;
        }
        let src = (h.source, u16::from_be_bytes([payload[0], payload[1]]));
        let dst = (h.destination, u16::from_be_bytes([payload[2], payload[3]]));
        let (local, peer) = if incoming { (dst, src) } else { (src, dst) };
        self.tcp.iter().any(|ep| {
            ep.direct_origin
                && ep.addresses6.is_none()
                && !matches!(
                    ep.cb.state,
                    crate::tcp_state::TcpState::Closed | crate::tcp_state::TcpState::Listen
                )
                && (ep.local_ip, ep.local_port) == local
                && (ep.remote_ip, ep.remote_port) == peer
        })
    }

    // Last line of defence for egress, including delayed ARP transmissions
    // and IPv6 selected by a dual-stack application. Loopback has no NIC.
    pub(in crate::stack) fn blocked_egress(&self, raw: &[u8]) -> bool {
        let Some(c) = &self.vpn else { return false };
        let Some(frame) = EthernetFrame::parse(raw) else {
            return true;
        };
        match frame.ether_type {
            EtherType::Arp => false,
            EtherType::Ipv6 => c.plan.full_ipv4(),
            EtherType::Ipv4 => Ipv4Header::parse(frame.payload).is_none_or(|h| {
                h.source == c.interface.address
                    || (c.plan.covers(h.destination)
                        && !self.direct_stream(&h, frame.payload, false))
            }),
            _ => true,
        }
    }

    /// Inspect physical frames only. Do not recursively accept a second
    /// outer datagram or a DHCP lease from the virtual link.
    pub(in crate::stack) fn tunnel_input(
        &mut self,
        h: &Ipv4Header,
        packet: &[u8],
        events: &mut Vec<StackEvent>,
    ) -> bool {
        let Some(c) = self.vpn.as_ref() else {
            return false;
        };
        if h.source == c.interface.address || h.destination == c.interface.address {
            return true;
        }
        let payload = h.payload(packet);
        let protected = c.plan.covers(h.source);
        if h.flags_fragment & !0x4000 != 0 {
            return true;
        }
        if h.protocol == protocol::ICMP && payload.starts_with(&[3, 4]) {
            self.tunnel_mtu(h, payload);
            return true;
        }
        if h.protocol != protocol::UDP {
            return protected && !self.direct_stream(h, packet, true);
        }
        let Some(udp) = UdpDatagram::parse(payload, h.source, h.destination, true) else {
            return true;
        };
        if udp.destination_port != c.port {
            // Only the physical DHCP client may renew an address.
            return protected
                && !(self.dhcp.is_some()
                    && udp.source_port == crate::dhcp::SERVER_PORT
                    && udp.destination_port == crate::dhcp::CLIENT_PORT);
        }
        if (h.source, udp.source_port) != c.plan.endpoint
            || self
                .route_physical(h.source)
                .is_none_or(|(nic, _)| nic.address != h.destination)
        {
            return true;
        }
        let c = self.vpn.as_mut().unwrap();
        if let Some(ip) = c.receive(self.tcp_now, udp.payload)
            && c.valid_inner(&ip)
        {
            c.received = c.received.saturating_add(ip.len() as u64);
            self.receive_ipv4(&ip, events, false, true);
        }
        self.flush_tunnel();
        true
    }

    // Accept only a complete quote of a DF IPv4/UDP header for our
    // physical address, the fixed peer and the two reserved UDP ports.
    fn tunnel_mtu(&mut self, h: &Ipv4Header, msg: &[u8]) {
        let Some(c) = self.vpn.as_ref() else { return };
        if msg.len() < 36 || internet_checksum(msg) != 0 {
            return;
        }
        let ip = &msg[8..];
        let mtu = u16::from_be_bytes([msg[6], msg[7]]);
        let len = u16::from_be_bytes([ip[2], ip[3]]);
        let (peer, port) = c.plan.endpoint;
        if ip[0] != 0x45
            || ip[9] != protocol::UDP
            || ip[6..8] != [0x40, 0]
            || internet_checksum(&ip[..20]) != 0
            || ip[12..16] != h.destination.0
            || ip[16..20] != peer.0
            || ip[20..22] != c.port.to_be_bytes()
            || ip[22..24] != port.to_be_bytes()
            || mtu >= len
            || len > 1500
            || u16::from_be_bytes([ip[24], ip[25]]).checked_add(20) != Some(len)
            || self
                .route_physical(peer)
                .is_none_or(|(i, _)| i.address != h.destination)
        {
            return;
        }
        self.vpn.as_mut().unwrap().shrink(mtu);
    }
}

impl super::Client {
    fn shrink(&mut self, outer: u16) {
        let inner = outer.saturating_sub(60);
        if inner >= self.interface.ipv4_mtu {
            return;
        }
        if inner < 576 {
            self.block();
            return;
        }
        self.interface.ipv4_mtu = inner;
        self.plan.mtu = inner;
        self.wire.set_mtu(NonZeroU16::new(inner));
        self.pending.retain(|(_, p)| p.len() <= usize::from(inner));
        self.out
            .retain(|bytes| bytes.len() + 28 <= usize::from(outer));
    }
}
