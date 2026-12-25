//! Single client Ethernet, ARP and DHCP for the VM's 10.0.2.0/24 LAN.
use super::{DNS, Flow, GUEST, MTU, Packet, ROUTER};
use orbita_proto::vm::NET_MAC;
use smoltcp::{phy::ChecksumCapabilities, wire::*};
use std::net::{Ipv4Addr, SocketAddrV4};

const HOST: EthernetAddress = EthernetAddress([0x52, 0x54, 0, 0x4f, 0x52, 2]);
const CLIENT: EthernetAddress = EthernetAddress(NET_MAC);

pub(super) enum Input<'a> {
    Reply(Packet),
    Udp(Flow, &'a [u8]),
    Tcp(Flow, bool, &'a [u8]),
    Control(&'a [u8]),
}

fn header(packet: &mut [u8], protocol: EthernetProtocol) {
    let mut frame = EthernetFrame::new_unchecked(packet);
    frame.set_src_addr(HOST);
    frame.set_dst_addr(CLIENT);
    frame.set_ethertype(protocol);
}

pub(super) fn tcp_frame(len: usize) -> Packet {
    let mut out = vec![0; 14 + len];
    header(&mut out, EthernetProtocol::Ipv4);
    out
}

pub(super) fn udp(flow: Flow, data: &[u8]) -> Packet {
    datagram(
        *flow.destination.ip(),
        flow.destination.port(),
        GUEST,
        flow.guest_port,
        data,
    )
}

pub(super) fn datagram(
    src: Ipv4Addr,
    sport: u16,
    dst: Ipv4Addr,
    dport: u16,
    data: &[u8],
) -> Packet {
    let udp = UdpRepr {
        src_port: sport,
        dst_port: dport,
    };
    let ip = Ipv4Repr {
        src_addr: src,
        dst_addr: dst,
        next_header: IpProtocol::Udp,
        payload_len: 8 + data.len(),
        hop_limit: 64,
    };
    let mut out = tcp_frame(ip.buffer_len() + ip.payload_len);
    let mut packet = Ipv4Packet::new_unchecked(&mut out[14..]);
    let caps = ChecksumCapabilities::default();
    ip.emit(&mut packet, &caps);
    udp.emit(
        &mut UdpPacket::new_unchecked(packet.payload_mut()),
        &src.into(),
        &dst.into(),
        data.len(),
        |payload| payload.copy_from_slice(data),
        &caps,
    );
    out
}

fn arp(payload: &[u8]) -> Option<Packet> {
    let packet = ArpPacket::new_checked(payload).ok()?;
    let ArpRepr::EthernetIpv4 {
        operation,
        source_hardware_addr,
        source_protocol_addr,
        target_protocol_addr,
        ..
    } = ArpRepr::parse(&packet).ok()?
    else {
        return None;
    };
    if operation != ArpOperation::Request
        || source_hardware_addr != CLIENT
        || !matches!(target_protocol_addr, ROUTER | DNS)
        || !(source_protocol_addr.is_unspecified() || source_protocol_addr == GUEST)
    {
        return None;
    }
    let reply = ArpRepr::EthernetIpv4 {
        operation: ArpOperation::Reply,
        source_hardware_addr: HOST,
        source_protocol_addr: target_protocol_addr,
        target_hardware_addr: CLIENT,
        target_protocol_addr: source_protocol_addr,
    };
    let mut out = vec![0; 14 + reply.buffer_len()];
    header(&mut out, EthernetProtocol::Arp);
    reply.emit(&mut ArpPacket::new_unchecked(&mut out[14..]));
    Some(out)
}

fn dhcp(payload: &[u8]) -> Option<Packet> {
    let packet = DhcpPacket::new_checked(payload).ok()?;
    let q = DhcpRepr::parse(&packet).ok()?;
    if q.client_hardware_address != CLIENT
        || q.server_identifier.is_some_and(|s| s != ROUTER)
        || !q.relay_agent_ip.is_unspecified()
    {
        return None;
    }
    let message_type = match q.message_type {
        DhcpMessageType::Discover => DhcpMessageType::Offer,
        DhcpMessageType::Request if q.requested_ip.is_none_or(|ip| ip == GUEST) => {
            DhcpMessageType::Ack
        }
        _ => return None,
    };
    let reply = DhcpRepr {
        message_type,
        transaction_id: q.transaction_id,
        secs: 0,
        client_hardware_address: CLIENT,
        client_ip: Ipv4Addr::UNSPECIFIED,
        your_ip: GUEST,
        server_ip: ROUTER,
        router: Some(ROUTER),
        subnet_mask: Some(Ipv4Addr::new(255, 255, 255, 0)),
        relay_agent_ip: Ipv4Addr::UNSPECIFIED,
        broadcast: true,
        requested_ip: None,
        client_identifier: None,
        server_identifier: Some(ROUTER),
        parameter_request_list: None,
        dns_servers: Some([DNS].into_iter().collect()),
        max_size: None,
        lease_duration: Some(86400),
        renew_duration: Some(43200),
        rebind_duration: Some(75600),
        additional_options: &[],
    };
    let mut bytes = vec![0; reply.buffer_len().max(300)];
    reply
        .emit(&mut DhcpPacket::new_unchecked(&mut bytes[..]))
        .ok()?;
    let mut frame = datagram(ROUTER, 67, Ipv4Addr::BROADCAST, 68, &bytes);
    frame[..6].fill(255);
    Some(frame)
}

pub(super) fn decode(frame: &[u8]) -> Option<Input<'_>> {
    let eth = EthernetFrame::new_checked(frame).ok()?;
    if eth.src_addr() != CLIENT || !(eth.dst_addr() == HOST || eth.dst_addr().is_broadcast()) {
        return None;
    }
    match eth.ethertype() {
        EthernetProtocol::Arp => return arp(eth.payload()).map(Input::Reply),
        EthernetProtocol::Ipv4 => {}
        _ => return None,
    }
    let raw = eth.payload();
    let packet = Ipv4Packet::new_checked(raw).ok()?;
    let caps = ChecksumCapabilities::default();
    let ip = Ipv4Repr::parse(&packet, &caps).ok()?;
    if packet.total_len() as usize > MTU || ip.hop_limit == 0 {
        return None;
    }
    let raw = &raw[..packet.total_len() as usize];
    let src = ip.src_addr;
    let dest = ip.dst_addr;
    let ports = |s, p| Flow {
        guest_port: s,
        destination: SocketAddrV4::new(dest, p),
    };
    match ip.next_header {
        IpProtocol::Udp => {
            let udp = UdpPacket::new_checked(packet.payload()).ok()?;
            let repr = UdpRepr::parse(&udp, &src.into(), &dest.into(), &caps).ok()?;
            if repr.src_port == 68
                && repr.dst_port == 67
                && (src.is_unspecified() || src == GUEST)
                && (dest == ROUTER || dest.is_broadcast())
            {
                return dhcp(udp.payload()).map(Input::Reply);
            }
            (src == GUEST && repr.src_port != 0)
                .then(|| Input::Udp(ports(repr.src_port, repr.dst_port), udp.payload()))
        }
        IpProtocol::Tcp if src == GUEST => {
            let tcp = TcpPacket::new_checked(packet.payload()).ok()?;
            let repr = TcpRepr::parse(&tcp, &src.into(), &dest.into(), &caps).ok()?;
            Some(Input::Tcp(
                ports(repr.src_port, repr.dst_port),
                repr.control == TcpControl::Syn && repr.ack_number.is_none(),
                raw,
            ))
        }
        IpProtocol::Icmp if src == GUEST && (dest == ROUTER || dest == DNS) => {
            Some(Input::Control(raw))
        }
        _ => None,
    }
}
