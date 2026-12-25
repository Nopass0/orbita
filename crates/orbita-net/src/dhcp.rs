//! DHCP client (stage D.1): packet codec + the DISCOVER→OFFER→REQUEST→ACK
//! state machine over UDP ports 67/68.
//!
//! Pure logic — host-tested; the stack feeds inbound datagrams into
//! [`DhcpClient::on_packet`] and schedules retransmission, renewal and
//! rebinding using its monotonic network clock.

use crate::ipv4::Ipv4Address;
use alloc::vec::Vec;
#[allow(unused_imports)]
use alloc::vec;

/// Server port.
pub const SERVER_PORT: u16 = 67;
/// Client port.
pub const CLIENT_PORT: u16 = 68;

/// BOOTP/DHCP message operations (option 53).
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum DhcpOp {
    Discover,
    Offer,
    Request,
    Decline,
    Ack,
    Nak,
    Release,
    Inform,
}

impl DhcpOp {
    fn code(self) -> u8 {
        match self {
            DhcpOp::Discover => 1,
            DhcpOp::Offer => 2,
            DhcpOp::Request => 3,
            DhcpOp::Decline => 4,
            DhcpOp::Ack => 5,
            DhcpOp::Nak => 6,
            DhcpOp::Release => 7,
            DhcpOp::Inform => 8,
        }
    }

    fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            1 => DhcpOp::Discover,
            2 => DhcpOp::Offer,
            3 => DhcpOp::Request,
            4 => DhcpOp::Decline,
            5 => DhcpOp::Ack,
            6 => DhcpOp::Nak,
            7 => DhcpOp::Release,
            8 => DhcpOp::Inform,
            _ => return None,
        })
    }
}

/// A parsed DHCP message (the fields we care about).
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct DhcpMessage {
    pub op: DhcpOp,
    /// Offered/acknowledged client address (`yiaddr`).
    pub your_address: Ipv4Address,
    /// Server identifier (option 54).
    pub server_id: Option<Ipv4Address>,
    /// Lease time seconds (option 51).
    pub lease_seconds: Option<u32>,
    /// Renewal delay in seconds (option 58).
    pub renewal_seconds: Option<u32>,
    /// Rebinding delay in seconds (option 59).
    pub rebind_seconds: Option<u32>,
    /// Router (option 3).
    pub router: Option<Ipv4Address>,
    /// Recursive IPv4 name servers from option 6, in preference order.
    pub dns_servers: Vec<Ipv4Address>,
    /// Link MTU from option 26, bounded by the Ethernet adapter when applied.
    pub interface_mtu: Option<u16>,
    /// Subnet mask (option 1).
    pub subnet_mask: Option<Ipv4Address>,
}

/// Client transaction id (fixed per exchange in v1).
pub type TransactionId = u32;

/// Builds a DHCPDISCOVER or DHCPREQUEST wire message into `out`.
#[allow(clippy::too_many_arguments)]
pub fn build_message(
    op: DhcpOp,
    transaction: TransactionId,
    client_mac: [u8; 6],
    requested_ip: Option<Ipv4Address>,
    server_id: Option<Ipv4Address>,
    out: &mut [u8],
) -> Option<usize> {
    const BASE: usize = 240; // BOOTP header + magic cookie
    let optional = 6 * (usize::from(requested_ip.is_some()) + usize::from(server_id.is_some()));
    if out.len() < BASE + 10 + optional {
        return None;
    }
    out[..BASE].fill(0);
    out[0] = 1; // BOOTREQUEST
    out[1] = 1; // Ethernet
    out[2] = 6; // hardware address length
    out[4..8].copy_from_slice(&transaction.to_be_bytes());
    out[10] = 0x80; // broadcast flag (no ARP for the reply yet)
    out[28..34].copy_from_slice(&client_mac);
    // Magic cookie.
    out[236..240].copy_from_slice(&[0x63, 0x82, 0x53, 0x63]);
    let mut at = BASE;
    // Option 53: message type.
    out[at..at + 3].copy_from_slice(&[53, 1, op.code()]);
    at += 3;
    // Option 50: requested IP (REQUEST / DISCOVER hint).
    if let Some(ip) = requested_ip {
        out[at] = 50;
        out[at + 1] = 4;
        out[at + 2..at + 6].copy_from_slice(&ip.0);
        at += 6;
    }
    // Option 54: server identifier (REQUEST).
    if let Some(server) = server_id {
        out[at] = 54;
        out[at + 1] = 4;
        out[at + 2..at + 6].copy_from_slice(&server.0);
        at += 6;
    }
    // Option 55: request mask, router, DNS servers and interface MTU.
    out[at..at + 6].copy_from_slice(&[55, 4, 1, 3, 6, 26]);
    at += 6;
    // End marker + padding.
    out[at] = 255;
    at += 1;
    Some(at)
}

/// Parses a DHCP message (OFFER/ACK/NAK from the server).
pub fn parse_message(data: &[u8], want_transaction: TransactionId) -> Option<DhcpMessage> {
    if data.len() < 240 || data[0] != 2 {
        return None; // BOOTREPLY only
    }
    if &data[236..240] != &[0x63, 0x82, 0x53, 0x63] {
        return None;
    }
    let transaction = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
    if transaction != want_transaction {
        return None;
    }
    let your_address = Ipv4Address::new([data[16], data[17], data[18], data[19]]);

    let mut op = None;
    let mut server_id = None;
    let mut lease = None;
    let mut renewal = None;
    let mut rebind = None;
    let mut router = None;
    let mut dns_servers = Vec::new();
    let mut mask = None;
    let mut interface_mtu = None;
    let mut at = 240usize;
    loop {
        let kind = *data.get(at)?;
        if kind == 0 {
            at += 1;
            continue;
        }
        if kind == 255 {
            break;
        }
        let len = *data.get(at + 1)? as usize;
        let value = data.get(at + 2..at + 2 + len)?;
        match (kind, len) {
            (53, 1) => op = DhcpOp::from_code(value[0]),
            (54, 4) => server_id = Some(Ipv4Address::new([value[0], value[1], value[2], value[3]])),
            (51, 4) => {
                lease = Some(u32::from_be_bytes([value[0], value[1], value[2], value[3]]))
            }
            (58, 4) => renewal = Some(u32::from_be_bytes(value.try_into().ok()?)),
            (59, 4) => rebind = Some(u32::from_be_bytes(value.try_into().ok()?)),
            (3, n) if n >= 4 && n % 4 == 0 => {
                router = Some(Ipv4Address::new([value[0], value[1], value[2], value[3]]));
            }
            (6, n) if n >= 4 && n % 4 == 0 => {
                // Do not let a long list amplify the resolver's timeout.
                // Reject incomplete groups rather than using a partial address.
                for raw in value.chunks_exact(4) {
                    if dns_servers.len() == 3 { break; }
                    let ip = Ipv4Address::new([raw[0], raw[1], raw[2], raw[3]]);
                    if ip != Ipv4Address::ZERO && !ip.is_broadcast() && !ip.is_multicast()
                        && !dns_servers.contains(&ip) {
                        dns_servers.push(ip);
                    }
                }
            }
            (26, 2) => {
                let mtu = u16::from_be_bytes([value[0], value[1]]);
                if mtu >= 68 { interface_mtu = Some(mtu); }
            }
            (1, 4) => mask = Some(Ipv4Address::new([value[0], value[1], value[2], value[3]])),
            _ => {}
        }
        at += 2 + len;
    }
    Some(DhcpMessage {
        op: op?,
        your_address,
        server_id,
        lease_seconds: lease,
        renewal_seconds: renewal,
        rebind_seconds: rebind,
        router,
        dns_servers,
        interface_mtu,
        subnet_mask: mask,
    })
}

/// Client states.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum DhcpState {
    /// Nothing sent yet.
    Init,
    /// DISCOVER sent, waiting for an OFFER.
    Selecting,
    /// REQUEST sent, waiting for an ACK.
    Requesting,
    /// Lease acquired.
    Bound,
    /// Unicast DHCPREQUEST to the original server at T1.
    Renewing,
    /// Broadcast DHCPREQUEST to any server at T2.
    Rebinding,
}

/// What the client wants from the stack right now.
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum DhcpAction {
    /// Nothing to transmit.
    None,
    /// Transmit this DHCP payload (UDP 68 → 67, unicast only while renewing).
    Transmit(Vec<u8>),
    /// Lease acquired — configure the interface.
    Bound {
        address: Ipv4Address,
        router: Option<Ipv4Address>,
        /// Recursive IPv4 DNS servers confirmed by the DHCPACK.
        dns_servers: Vec<Ipv4Address>,
        /// Interface MTU confirmed by the DHCPACK.
        interface_mtu: Option<u16>,
        subnet_mask: Option<Ipv4Address>,
        lease_seconds: Option<u32>,
        /// Requested renewal delay in seconds.
        renewal_seconds: Option<u32>,
        /// Requested rebinding delay in seconds.
        rebind_seconds: Option<u32>,
    },
}

/// The DHCP client state machine.
#[derive(Debug)]
pub struct DhcpClient {
    pub state: DhcpState,
    transaction: TransactionId,
    client_mac: [u8; 6],
    offered: Option<Ipv4Address>,
    server: Option<Ipv4Address>,
}

impl DhcpClient {
    pub fn new(client_mac: [u8; 6], transaction: TransactionId) -> Self {
        Self {
            state: DhcpState::Init,
            transaction,
            client_mac,
            offered: None,
            server: None,
        }
    }

    /// Begin a fresh exchange. Retransmissions use the same transaction ID.
    pub fn start(&mut self) -> DhcpAction {
        if self.state != DhcpState::Init {
            self.advance_id();
        }
        self.offered = None;
        self.server = None;
        self.state = DhcpState::Selecting;
        self.retransmit()
    }

    fn advance_id(&mut self) {
        self.transaction = self.transaction.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    }

    /// Address of the lease server for unicast renewal.
    pub(crate) fn server(&self) -> Option<Ipv4Address> {
        self.server
    }

    /// Enter RENEWING or REBINDING, keeping the client's current address.
    pub(crate) fn renew(&mut self, broadcast: bool) -> DhcpAction {
        if self.state == DhcpState::Bound {
            self.advance_id();
        } else if !matches!(self.state, DhcpState::Renewing | DhcpState::Rebinding) {
            return DhcpAction::None;
        }
        self.state = if broadcast { DhcpState::Rebinding } else { DhcpState::Renewing };
        self.retransmit()
    }

    /// Repeat a pending request without renegotiating or losing the selected server.
    pub(crate) fn retransmit(&self) -> DhcpAction {
        let (op, offer, server) = match self.state {
            DhcpState::Selecting => (DhcpOp::Discover, None, None),
            DhcpState::Requesting => (DhcpOp::Request, self.offered, self.server),
            DhcpState::Renewing | DhcpState::Rebinding => (DhcpOp::Request, None, None),
            _ => return DhcpAction::None,
        };
        // BOOTP servers may expect the full 300-byte packet with zero padding.
        let mut payload = vec![0u8; 300];
        if build_message(op, self.transaction, self.client_mac, offer, server, &mut payload).is_none() {
            return DhcpAction::None;
        }
        if matches!(self.state, DhcpState::Renewing | DhcpState::Rebinding) {
            let Some(ip) = self.offered else {return DhcpAction::None};
            payload[10] = 0;
            payload[12..16].copy_from_slice(&ip.0);
        }
        DhcpAction::Transmit(payload)
    }

    /// Apply a decoded server message after verifying transaction and client identity.
    pub fn on_message(&mut self, message: &DhcpMessage) -> DhcpAction {
        let usable = |ip: Ipv4Address| ip != Ipv4Address::ZERO && !ip.is_broadcast()
            && !ip.is_multicast() && !ip.is_loopback();
        if !message.server_id.is_some_and(usable)
            || matches!(self.state, DhcpState::Requesting | DhcpState::Renewing)
                && message.server_id != self.server
        {
            return DhcpAction::None;
        }
        match (self.state, message.op) {
            (DhcpState::Selecting, DhcpOp::Offer) if usable(message.your_address) => {
                self.offered = Some(message.your_address);
                self.server = message.server_id;
                self.state = DhcpState::Requesting;
                self.retransmit()
            }
            (DhcpState::Requesting | DhcpState::Renewing | DhcpState::Rebinding, DhcpOp::Ack) => {
                let Some(address) = self.offered else {return DhcpAction::None};
                if (message.your_address != address
                    && !(self.state != DhcpState::Requesting && message.your_address == Ipv4Address::ZERO))
                    || message.lease_seconds == Some(0)
                    || message.subnet_mask.is_some_and(|m| {
                        let bits = u32::from_be_bytes(m.0);
                        bits == 0 || bits.leading_ones() != bits.count_ones()
                    }) {
                    return DhcpAction::None;
                }
                self.state = DhcpState::Bound;
                self.server = message.server_id;
                DhcpAction::Bound {
                    address,
                    router: message.router.filter(|ip| usable(*ip)),
                    dns_servers: message.dns_servers.clone(),
                    interface_mtu: message.interface_mtu,
                    subnet_mask: message.subnet_mask,
                    lease_seconds: message.lease_seconds,
                    renewal_seconds: message.renewal_seconds,
                    rebind_seconds: message.rebind_seconds,
                }
            }
            (DhcpState::Requesting | DhcpState::Renewing | DhcpState::Rebinding, DhcpOp::Nak) => self.start(),
            _ => DhcpAction::None,
        }
    }

    /// Dispatch replies only when both transaction ID and Ethernet identity match.
    pub fn on_packet(&mut self, data: &[u8]) -> DhcpAction {
        if data.get(1..3) != Some(&[1, 6]) || data.get(28..34) != Some(&self.client_mac) {
            return DhcpAction::None;
        }
        match parse_message(data, self.transaction) {
            Some(message) => self.on_message(&message),
            None => DhcpAction::None,
        }
    }

    /// The client's transaction id (diagnostics).
    pub fn transaction_id(&self) -> TransactionId {
        self.transaction
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    /// Builds a synthetic server OFFER/ACK wire message.
    fn server_reply(op: DhcpOp, transaction: u32, yiaddr: [u8; 4], server: [u8; 4]) -> Vec<u8> {
        let mut data = vec![0u8; 288];
        data[0] = 2; // BOOTREPLY
        data[1..3].copy_from_slice(&[1, 6]);
        data[28..34].copy_from_slice(&[1,2,3,4,5,6]);
        data[4..8].copy_from_slice(&transaction.to_be_bytes());
        data[16..20].copy_from_slice(&yiaddr);
        data[236..240].copy_from_slice(&[0x63, 0x82, 0x53, 0x63]);
        let mut at = 240;
        data[at..at + 3].copy_from_slice(&[53, 1, op.code()]);
        at += 3;
        data[at] = 54;
        data[at + 1] = 4;
        data[at + 2..at + 6].copy_from_slice(&server);
        at += 6;
        data[at] = 51;
        data[at + 1] = 4;
        data[at + 2..at + 6].copy_from_slice(&3600u32.to_be_bytes());
        at += 6;
        data[at] = 1; // subnet mask
        data[at + 1] = 4;
        data[at + 2..at + 6].copy_from_slice(&[255, 255, 255, 0]);
        data[at + 6..at + 16].copy_from_slice(&[6, 8, 10, 0, 2, 3, 10, 0, 2, 4]);
        data[at + 16] = 255; // end
        data
    }

    #[test]
    fn dns_list_is_ordered_bounded_and_ignores_malformed_options() {
        let mut reply = server_reply(DhcpOp::Ack, 9, [10, 1, 2, 3], [10, 1, 2, 1]);
        reply.truncate(261); // Keep the DHCP options before the end marker.
        reply.extend_from_slice(&[6, 5, 1, 2, 3, 4, 5]); // Not a list of IPv4 addresses.
        reply.extend_from_slice(&[6, 12, 0, 0, 0, 0, 192, 0, 2, 53, 192, 0, 2, 53]);
        reply.extend_from_slice(&[6, 12, 192, 0, 2, 9, 192, 0, 2, 8, 192, 0, 2, 7, 255]);
        let ack = parse_message(&reply, 9).unwrap();
        assert_eq!(ack.dns_servers, [53, 9, 8].map(|n| Ipv4Address::new([192, 0, 2, n])));
        let server = ack.server_id;
        assert!(build_message(DhcpOp::Request, 9, [0; 6], Some(ack.your_address), server,
            &mut [0; 260]).is_none());
    }

    #[test]
    fn discover_builds_and_parses_back() {
        let mut out = [0u8; 256];
        let len = build_message(DhcpOp::Discover, 0x11223344, [1, 2, 3, 4, 5, 6], None, None, &mut out).unwrap();
        let parsed = parse_message(&out[..len], 0x11223344);
        // Discover is a client message: BOOTREQUEST — not parseable as a reply.
        assert!(parsed.is_none());
        assert_eq!(out[0], 1);
        assert_eq!(&out[236..240], &[0x63, 0x82, 0x53, 0x63]);
        assert_eq!(&out[28..34], &[1, 2, 3, 4, 5, 6]);
        assert!(out[..len].windows(6).any(|v| v == [55, 4, 1, 3, 6, 26]));
    }

    #[test]
    fn full_exchange_selecting_to_bound() {
        let mut client = DhcpClient::new([1, 2, 3, 4, 5, 6], 7);
        assert_eq!(client.state, DhcpState::Init);
        let DhcpAction::Transmit(discover) = client.start() else { panic!() };
        assert!(discover.len() >= 240);
        assert_eq!(client.state, DhcpState::Selecting);

        // Server OFFER 10.0.2.15 from 10.0.2.2.
        let offer = server_reply(DhcpOp::Offer, 7, [10, 0, 2, 15], [10, 0, 2, 2]);
        let DhcpAction::Transmit(request) = client.on_packet(&offer) else { panic!() };
        assert_eq!(client.state, DhcpState::Requesting);
        // The REQUEST carries the requested-IP option.
        assert!(request.windows(4).any(|w| w == [50, 4, 10, 0]));

        // ACK completes the lease.
        let ack = server_reply(DhcpOp::Ack, 7, [10, 0, 2, 15], [10, 0, 2, 2]);
        let DhcpAction::Bound { address, lease_seconds, subnet_mask, dns_servers, .. } = client.on_packet(&ack)
        else {
            panic!("expected bound")
        };
        assert_eq!(client.state, DhcpState::Bound);
        assert_eq!(address, Ipv4Address::new([10, 0, 2, 15]));
        assert_eq!(lease_seconds, Some(3600));
        assert_eq!(dns_servers, [Ipv4Address::new([10, 0, 2, 3]), Ipv4Address::new([10, 0, 2, 4])]);
        assert_eq!(subnet_mask, Some(Ipv4Address::new([255, 255, 255, 0])));
    }

    #[test]
    fn foreign_transaction_is_ignored() {
        let mut client = DhcpClient::new([1, 2, 3, 4, 5, 6], 7);
        client.start();
        let offer = server_reply(DhcpOp::Offer, 999, [10, 0, 2, 15], [10, 0, 2, 2]);
        assert_eq!(client.on_packet(&offer), DhcpAction::None);
        assert_eq!(client.state, DhcpState::Selecting);
    }

    #[test]
    fn nak_restarts_exchange() {
        let mut client = DhcpClient::new([1, 2, 3, 4, 5, 6], 7);
        client.start();
        let offer = server_reply(DhcpOp::Offer, 7, [10, 0, 2, 15], [10, 0, 2, 2]);
        let DhcpAction::Transmit(_) = client.on_packet(&offer) else { panic!() };
        let nak = server_reply(DhcpOp::Nak, 7, [0, 0, 0, 0], [10, 0, 2, 2]);
        let DhcpAction::Transmit(discover) = client.on_packet(&nak) else { panic!() };
        // Back to selecting with a fresh DISCOVER.
        assert_eq!(client.state, DhcpState::Selecting);
        assert!(discover.len() >= 240);
    }

    #[test]
    fn garbage_and_bootrequest_rejected() {
        let mut client = DhcpClient::new([1, 2, 3, 4, 5, 6], 7);
        client.start();
        assert_eq!(client.on_packet(&[0u8; 16]), DhcpAction::None);
        // A BOOTREQUEST aimed at us: rejected by the op check.
        let mut request = vec![0u8; 250];
        request[0] = 1;
        request[4..8].copy_from_slice(&7u32.to_be_bytes());
        request[236..240].copy_from_slice(&[0x63, 0x82, 0x53, 0x63]);
        assert_eq!(client.on_packet(&request), DhcpAction::None);
    }
}
