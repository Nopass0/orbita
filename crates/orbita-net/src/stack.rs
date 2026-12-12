//! The network stack: interfaces, IPv4 configuration, routing, and RX
//! frame dispatch.
//!
//! The stack is transport-agnostic: a driver hands raw Ethernet frames to
//! [`NetworkStack::receive`] and gets [`StackEvent`]s back; outbound
//! packets returned by build helpers are the driver's to transmit.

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
use orbita_std::{String, Vec, format};

/// Interface medium.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum InterfaceKind {
    Loopback,
    Ethernet,
}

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
}

impl SocketReadiness {
    /// Bit 0 readable, bit 1 writable, bit 2 hangup.
    pub fn bits(self) -> u8 {
        u8::from(self.readable) | (u8::from(self.writable) << 1) | (u8::from(self.hangup) << 2)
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

/// The kernel network stack.
#[derive(Debug)]
pub struct NetworkStack {
    pub interfaces: Vec<NetworkInterface>,
    pub arp: ArpCache,
    /// Echo replies awaiting transmission (destination MAC is resolved via
    /// the ARP cache by the driver).
    pub pending_tx: Vec<Vec<u8>>,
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
}

impl NetworkStack {
    pub fn new() -> Self {
        let mut stack = Self {
            interfaces: Vec::new(),
            arp: ArpCache::new(),
            pending_tx: Vec::new(),
            pending_arp: Vec::new(),
            tcp: Vec::new(),
            udp: Vec::new(),
            dhcp: None,
            dhcp_bound: false,
            isolated_link: false,
            tcp_accepted: Vec::new(),
            loopback_rx: Vec::new(),
            next_ip_id: 1,
            next_ephemeral: 49152,
            tcp_isn: 0x1D00_0000,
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
        if self.isolated_link || self.dhcp.is_some() || self.dhcp_bound {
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
        self.interfaces.iter().find(|i| i.address.same_network(ip, i.prefix))
    }

    /// Routes a destination to the best interface + next hop.
    pub fn route(&self, destination: Ipv4Address) -> Option<(&NetworkInterface, Ipv4Address)> {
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
            EtherType::Ipv4 => self.receive_ipv4(frame.payload, &mut events),
            EtherType::Ipv6 => events.push(StackEvent::FrameDropped { reason: "ipv6-unhandled" }),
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
                    self.pending_tx.push(frame_buf[..total].to_vec());
                }
            }
        }
    }

    fn receive_ipv4(&mut self, payload: &[u8], events: &mut Vec<StackEvent>) {
        let header = match Ipv4Header::parse(payload) {
            Some(header) => header,
            None => {
                events.push(StackEvent::FrameDropped { reason: "ipv4-checksum" });
                return;
            }
        };
        let is_local = self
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
                    UdpDatagram::parse(header.payload(payload), header.source, header.destination, false)
                {
                    events.push(StackEvent::UdpReceived {
                        source: header.source,
                        source_port: datagram.source_port,
                        destination_port: datagram.destination_port,
                        payload_length: datagram.payload.len(),
                    });
                    // Deliver to a bound endpoint (exact address, broadcast,
                    // or a joined multicast group).
                    for endpoint in self.udp.iter_mut() {
                        if !endpoint.open || endpoint.local_port != datagram.destination_port {
                            continue;
                        }
                        if endpoint.peer.is_some_and(|peer| peer != (header.source, datagram.source_port)) {
                            continue;
                        }
                        let direct = endpoint.local_ip == header.destination
                            || header.destination.is_broadcast();
                        let group = header.destination.is_multicast()
                            && (endpoint.multicast.contains(&header.destination)
                                || endpoint.local_ip == header.destination);
                        if !(direct || group) {
                            continue;
                        }
                        endpoint.rx.push(UdpReceived {
                            source_ip: header.source,
                            source_port: datagram.source_port,
                            payload: datagram.payload.to_vec(),
                        });
                        break;
                    }
                    // DHCP client (stage D.1): server → client port 68.
                    if datagram.source_port == crate::dhcp::SERVER_PORT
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
        self.pending_tx.push(frame_buf[..total].to_vec());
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
                self.pending_tx.push(frame_buf[..total].to_vec());
            }
        }
    }

    /// Queue an ARP request for `target` on the interface routing to it.
    pub fn send_arp_request(&mut self, target: Ipv4Address) -> bool {
        let Some((interface, _next_hop)) = self.route(target) else {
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
        self.pending_tx.push(frame_buf[..total].to_vec());
        true
    }

    /// Queue an ICMP echo request to `target` (requires the target MAC in
    /// the ARP cache; call [`NetworkStack::send_arp_request`] first).
    pub fn send_icmp_echo_request(&mut self, target: Ipv4Address, identifier: u16, sequence: u16) -> bool {
        let Some(dst_mac) = self.arp.lookup(target.0) else {
            return false;
        };
        let Some((src_ip, src_mac)) = self.route(target).map(|(i, _)| (i.address, i.mac)) else {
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
        let packet = frame_buf[14..end].to_vec();
        let Some(total) = EthernetFrame::build(dst_mac, src_mac, EtherType::Ipv4, &packet, &mut frame_buf) else {
            return false;
        };
        self.pending_tx.push(frame_buf[..total].to_vec());
        true
    }

    /// Take one queued TX frame (caller transmits it through the NIC).
    pub fn take_tx_frame(&mut self) -> Option<Vec<u8>> {
        if self.pending_tx.is_empty() {
            None
        } else {
            Some(self.pending_tx.remove(0))
        }
    }

    // -----------------------------------------------------------------------
    // TCP socket layer (stage D.2): demux → state machine → frame.
    // -----------------------------------------------------------------------

    /// Demuxes one inbound segment into an endpoint and executes the
    /// state machine's action. A SYN to a listener spawns the accepted
    /// child connection (with a fresh ISN — both sides' sequence spaces
    /// must be independent).
    fn receive_tcp(&mut self, header: &Ipv4Header, segment: &TcpSegment<'_>) {
        let Some(mut index) = find_endpoint(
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
        if self.tcp[index].cb.state == TcpState::Listen && segment.flags.has(TcpFlags::SYN) {
            // Seed the child's ISN before feeding the SYN so the Listen
            // branch answers from a proper sequence space.
            let isn = self.tcp_isn;
            self.tcp_isn = self.tcp_isn.wrapping_add(64_000);
            let mut child = TcpEndpoint {
                local_ip: header.destination,
                local_port: segment.destination_port,
                remote_ip: header.source,
                remote_port: segment.source_port,
                cb: crate::tcp_state::TcpControlBlock::listen(),
                rx: Vec::new(),
                read_shutdown: false,
                parent: Some(index),
                ttl: 64,
            };
            child.cb.snd_isn = isn;
            index = self.tcp.len();
            self.tcp.push(child);
        }

        let endpoint = &mut self.tcp[index];
        let receiving = matches!(
            endpoint.cb.state,
            TcpState::Established | TcpState::FinWait1 | TcpState::FinWait2
        );
        let in_order = segment.sequence == endpoint.cb.rcv_nxt;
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
        let delivers_data = (receiving || opened) && in_order
            && !endpoint.read_shutdown
            && !segment.flags.has(TcpFlags::RST)
            && !segment.payload.is_empty();
        if delivers_data {
            endpoint.rx.extend_from_slice(segment.payload);
        }
        let local_ip = endpoint.local_ip;
        let local_port = endpoint.local_port;
        let remote_ip = endpoint.remote_ip;
        let remote_port = endpoint.remote_port;
        let ttl = endpoint.ttl;

        if opened {
            if let Some(parent) = endpoint.parent {
                self.tcp_accepted.push((parent, index));
            }
        }
        match action {
            TcpAction::Send(plan) => {
                self.tcp_emit(local_ip, local_port, remote_ip, remote_port, plan, &[], ttl);
            }
            TcpAction::Opened | TcpAction::Closed | TcpAction::Drop => {}
        }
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
    ) -> bool {
        const MTU: usize = 14 + 20 + crate::tcp::HEADER_LEN + 512;
        let mut frame_buf = [0u8; MTU];
        let tcp_len = match TcpSegment::build(
            src_ip,
            src_port,
            dst_ip,
            dst_port,
            plan.sequence,
            plan.acknowledgment,
            plan.flags,
            8192,
            payload,
            &mut frame_buf[14 + 20..],
        ) {
            Some(len) => len,
            None => return false,
        };
        let ip_len = match Ipv4Header::build(
            src_ip,
            dst_ip,
            protocol::TCP,
            crate::tcp::HEADER_LEN + payload.len(),
            self.next_ip_id,
            ttl,
            &mut frame_buf[14..],
        ) {
            Some(len) => len,
            None => return false,
        };
        self.next_ip_id = self.next_ip_id.wrapping_add(1);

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
            let next_hop = self.route(dst_ip).map(|(_, hop)| hop).unwrap_or(dst_ip);
            match self.arp.lookup(next_hop.0) {
                Some(mac) => (mac, src),
                None => {
                    // Hold the packet until ARP answers instead of sending it
                    // to the broadcast MAC (which a router discards).
                    let end = 14 + ip_len + tcp_len;
                    let packet = frame_buf[14..end].to_vec();
                    if self.pending_arp.len() >= 8 { self.pending_arp.remove(0); }
                    self.pending_arp.push(PendingArp { next_hop, source_mac: src, packet });
                    self.send_arp_request(next_hop);
                    return true;
                }
            }
        };
        let end = 14 + ip_len + tcp_len;
        let packet = frame_buf[14..end].to_vec();
        let Some(total) =
            EthernetFrame::build(dst_mac, src_mac, EtherType::Ipv4, &packet, &mut frame_buf)
        else {
            return false;
        };
        let frame = frame_buf[..total].to_vec();
        if loopback {
            self.loopback_rx.push(frame);
        } else {
            self.pending_tx.push(frame);
        }
        true
    }

    // -----------------------------------------------------------------------
    // DHCP client (stage D.1).
    // -----------------------------------------------------------------------

    /// Starts a DHCP exchange from the first up Ethernet interface (its
    /// MAC becomes the client id). Safe to call once at boot.
    pub fn dhcp_start(&mut self) -> bool {
        if self.isolated_link {
            return false;
        }
        let Some(interface) = self
            .interfaces
            .iter()
            .find(|i| i.kind == InterfaceKind::Ethernet && i.up)
            .cloned()
        else {
            return false;
        };
        let mut client = crate::dhcp::DhcpClient::new(interface.mac.0, 0x0B17_0001);
        let action = client.start();
        self.dhcp = Some(client);
        match action {
            crate::dhcp::DhcpAction::Transmit(payload) => {
                self.udp_broadcast_frame(crate::dhcp::CLIENT_PORT, crate::dhcp::SERVER_PORT, &payload)
            }
            _ => false,
        }
    }

    /// Feeds one inbound DHCP datagram (called from the UDP receive path).
    fn dhcp_input(&mut self, payload: &[u8]) {
        let Some(mut client) = self.dhcp.take() else { return };
        match client.on_packet(payload) {
            crate::dhcp::DhcpAction::Transmit(reply) => {
                self.udp_broadcast_frame(crate::dhcp::CLIENT_PORT, crate::dhcp::SERVER_PORT, &reply);
                self.dhcp = Some(client);
            }
            crate::dhcp::DhcpAction::Bound { address, router, subnet_mask, .. } => {
                self.dhcp = Some(client);
                self.dhcp_bound = true;
                // Configure the requesting interface with the lease.
                let prefix = subnet_mask
                    .map(|m| m.0.iter().map(|b| b.count_ones()).sum::<u32>() as u8)
                    .unwrap_or(24);
                if let Some(interface) = self
                    .interfaces
                    .iter_mut()
                    .find(|i| i.kind == InterfaceKind::Ethernet)
                {
                    interface.address = address;
                    interface.gateway = router;
                    interface.prefix = prefix;
                }
            }
            crate::dhcp::DhcpAction::None => {
                self.dhcp = Some(client);
            }
        }
    }

    /// Queues an Ethernet broadcast frame carrying a UDP datagram
    /// (255.255.255.255 — the DHCP transport).
    fn udp_broadcast_frame(
        &mut self,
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
        let mut frame_buf = [0u8; 14 + 20 + 8 + 288];
        // RFC 2131: DHCP INIT-Reboot uses IP source 0.0.0.0 (no address
        // yet) — SLIRP rejects DISCOVERs from an already-owned address.
        let dhcp_source = Ipv4Address::new([0, 0, 0, 0]);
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
        self.pending_tx.push(frame_buf[..total].to_vec());
        true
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
            if multicast_loop {
                self.loopback_rx.push(frame.clone());
            }
            self.pending_tx.push(frame);
            return true;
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
        let next_hop = self.route(destination_ip).map(|(_, hop)| hop).unwrap_or(destination_ip);
        match self.arp.lookup(next_hop.0) {
            Some(mac) => {
                let Some(total) =
                    EthernetFrame::build(mac, source_mac, EtherType::Ipv4, &packet, &mut frame_buf)
                else {
                    return false;
                };
                self.pending_tx.push(frame_buf[..total].to_vec());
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
                self.send_arp_request(next_hop);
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
            let _ = self.receive(&frame);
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
        } else if self.interfaces.iter().any(|i| i.address == address) {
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
        self.tcp.get(id).map(|ep| (ep.local_ip, ep.local_port))
    }

    /// Peer address of an established connection.
    pub fn tcp_peer(&self, id: usize) -> Option<(Ipv4Address, u16)> {
        self.tcp.get(id).map(|endpoint| (endpoint.remote_ip, endpoint.remote_port))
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
        let (interface, _) = self.route(remote)?;
        let local_ip = interface.address;
        let local_port = self.next_ephemeral;
        self.next_ephemeral = self.next_ephemeral.wrapping_add(1).max(49152);
        let isn = self.tcp_isn;
        self.tcp_isn = self.tcp_isn.wrapping_add(64_000);
        let (cb, action) = crate::tcp_state::TcpControlBlock::active_open(isn);
        self.tcp.push(TcpEndpoint {
            local_ip,
            local_port,
            remote_ip: remote,
            remote_port,
            cb,
            rx: Vec::new(),
            read_shutdown: false,
            parent: None,
            ttl: 64,
        });
        let id = self.tcp.len() - 1;
        if let TcpAction::Send(plan) = action {
            self.tcp_emit(local_ip, local_port, remote, remote_port, plan, &[], 64);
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
        let Some(endpoint) = self.tcp.get(id) else { return false };
        if !endpoint.cb.state.can_send_data() || data.is_empty() || data.len() > 512 {
            return false;
        }
        let (src_ip, src_port) = (endpoint.local_ip, endpoint.local_port);
        let (dst_ip, dst_port) = (endpoint.remote_ip, endpoint.remote_port);
        let ttl = endpoint.ttl;
        let (sequence, acknowledgment) = endpoint.cb.send_header();
        let plan = SendPlan {
            flags: TcpFlags::default().set(TcpFlags::ACK).set(TcpFlags::PSH),
            sequence,
            acknowledgment,
        };
        let ok = self.tcp_emit(src_ip, src_port, dst_ip, dst_port, plan, data, ttl);
        if ok {
            if let Some(endpoint) = self.tcp.get_mut(id) {
                endpoint.cb.data_sent(data.len());
            }
        }
        ok
    }

    /// Drains the endpoint's receive buffer.
    pub fn tcp_take_rx(&mut self, id: usize) -> Vec<u8> {
        let mut out = Vec::new();
        if let Some(endpoint) = self.tcp.get_mut(id) {
            core::mem::swap(&mut out, &mut endpoint.rx);
        }
        out
    }

    /// Copies at most `buf.len()` bytes from endpoint `id` in stream order.
    ///
    /// Returns the copied byte count. An empty slice or an unknown endpoint
    /// returns zero without changing any receive queue. The unread suffix
    /// stays queued for the next call; unused output bytes stay unchanged.
    pub fn tcp_read(&mut self, id: usize, buf: &mut [u8]) -> usize {
        let Some(endpoint) = self.tcp.get_mut(id) else { return 0 };
        let n = endpoint.rx.len().min(buf.len());
        if n != 0 {
            buf[..n].copy_from_slice(&endpoint.rx[..n]);
            drop(endpoint.rx.drain(..n));
        }
        n
    }

    /// Copies at most `buf.len()` queued bytes without consuming them.
    pub fn tcp_peek(&self, id: usize, buf: &mut [u8]) -> usize {
        let Some(endpoint) = self.tcp.get(id) else { return 0 };
        let count = endpoint.rx.len().min(buf.len());
        buf[..count].copy_from_slice(&endpoint.rx[..count]);
        count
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
        Some(ep.read_shutdown || (ep.rx.is_empty() && matches!(ep.cb.state,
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
            });
        }
        if endpoint.cb.state == TcpState::Closed {
            return None;
        }
        let eof = self.tcp_eof(id)?;
        Some(SocketReadiness {
            readable: eof || !endpoint.rx.is_empty(),
            writable: endpoint.cb.state.can_send_data(),
            hangup: eof,
        })
    }

    /// Poll readiness for a bound UDP endpoint. Closed or unknown ids return
    /// `None`; a live endpoint is always writable.
    pub fn udp_readiness(&self, id: usize) -> Option<SocketReadiness> {
        let endpoint = self.udp.get(id).filter(|endpoint| endpoint.open)?;
        Some(SocketReadiness {
            readable: !endpoint.rx.is_empty(),
            writable: true,
            hangup: false,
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
            self.tcp[id].rx = Vec::new();
        }
        true
    }

    /// Release the last handle. Cancel an unfinished connect or send FIN,
    /// and stop retaining incoming data for a reader that no longer exists.
    pub fn tcp_release(&mut self, id: usize) -> bool {
        let Some(ep) = self.tcp.get_mut(id) else { return false };
        ep.read_shutdown = true;
        ep.rx = Vec::new();
        match ep.cb.state {
            TcpState::SynSent | TcpState::SynReceived => {
                ep.cb.state = TcpState::Closed;
                true
            }
            TcpState::Listen | TcpState::Established | TcpState::CloseWait => self.tcp_close(id),
            _ => true,
        }
    }

    /// Active close (FIN) or release a listener and its unaccepted children.
    pub fn tcp_close(&mut self, id: usize) -> bool {
        let Some(endpoint) = self.tcp.get_mut(id) else { return false };
        if endpoint.cb.state == TcpState::Listen {
            endpoint.cb.state = TcpState::Closed;
            self.tcp_accepted.retain(|(parent, _)| *parent != id);
            for child in &mut self.tcp {
                if child.parent == Some(id) {
                    child.cb.state = TcpState::Closed;
                    child.rx = Vec::new();
                }
            }
            return true;
        }
        let previous = endpoint.cb;
        let action = endpoint.cb.close();
        let (src_ip, src_port) = (endpoint.local_ip, endpoint.local_port);
        let (dst_ip, dst_port) = (endpoint.remote_ip, endpoint.remote_port);
        let ttl = endpoint.ttl;
        if let TcpAction::Send(plan) = action {
            if self.tcp_emit(src_ip, src_port, dst_ip, dst_port, plan, &[], ttl) {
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
        if port == 0 {
            return None;
        }
        let local = if address == Ipv4Address::ZERO {
            self.interfaces
                .iter()
                .find(|i| i.kind == InterfaceKind::Ethernet)
                .or_else(|| self.interfaces.first())?
                .address
        } else if self.interfaces.iter().any(|i| i.address == address) {
            address
        } else {
            return None;
        };
        if self.udp.iter().any(|endpoint| endpoint.open && endpoint.local_port == port) {
            return None;
        }
        self.udp.push(UdpEndpoint {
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
        let (source_ip, source_port) = (endpoint.local_ip, endpoint.local_port);
        self.udp_emit(source_ip, source_port, destination, port, payload, endpoint.ttl, endpoint.multicast_loop)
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

    fn nic() -> NicInfo {
        NicInfo {
            pci_address: String::from("00:02.0"),
            driver: NicDriverKind::IntelE1000,
            mac: MacAddress::new([0x52, 0x54, 0x00, 0x12, 0x34, 0x56]),
            status: crate::nic::NicStatus::Up { speed_mbps: 1000 },
        }
    }

    fn stack_with_nic() -> NetworkStack {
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
        let (length, source, port) = stack.udp_recv(server, &mut query).unwrap();
        assert_eq!(port, 47600);
        assert_eq!(u16::from_be_bytes([query[0], query[1]]), 0x4242);

        let mut response = [0u8; 512];
        response[..length].copy_from_slice(&query[..length]);
        response[2] = 0x81;
        response[3] = 0x80;
        response[6] = 0;
        response[7] = 1; // one answer
        let tail = length;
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
