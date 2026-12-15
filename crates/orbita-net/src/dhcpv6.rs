//! DHCPv6 client subset (RFC 8415): DUID-LLT, Solicit/Advertise/Request/Reply,
//! Information-Request, Renew/Rebind, IA_NA/IAADDR, status codes and DNS
//! servers option (23). Pure packet codec + state machine; the stack feeds
//! server datagrams to [`Dhcp6Client::on_packet`] and transmits actions.

use core::net::Ipv6Addr;
use orbita_std::Vec;

/// Client UDP port.
pub const CLIENT_PORT: u16 = 546;
/// Server UDP port.
pub const SERVER_PORT: u16 = 547;
/// All_DHCP_Relay_Agents_and_Servers multicast address.
pub const ALL_SERVERS: Ipv6Addr = Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 1, 2);

pub const MSG_SOLICIT: u8 = 1;
pub const MSG_ADVERTISE: u8 = 2;
pub const MSG_REQUEST: u8 = 3;
pub const MSG_CONFIRM: u8 = 4;
pub const MSG_RENEW: u8 = 5;
pub const MSG_REBIND: u8 = 6;
pub const MSG_REPLY: u8 = 7;
pub const MSG_RELEASE: u8 = 8;
pub const MSG_DECLINE: u8 = 9;
pub const MSG_RECONFIGURE: u8 = 10;
pub const MSG_INFORMATION_REQUEST: u8 = 11;

pub const OPT_CLIENTID: u16 = 1;
pub const OPT_SERVERID: u16 = 2;
pub const OPT_IA_NA: u16 = 3;
pub const OPT_IAADDR: u16 = 5;
pub const OPT_ORO: u16 = 6;
pub const OPT_PREFERENCE: u16 = 7;
pub const OPT_ELAPSED_TIME: u16 = 8;
pub const OPT_STATUS_CODE: u16 = 13;
pub const OPT_RAPID_COMMIT: u16 = 14;
pub const OPT_DNS_SERVERS: u16 = 23;
pub const OPT_DOMAIN_LIST: u16 = 24;
pub const OPT_SOL_MAX_RT: u16 = 82;

pub const STATUS_SUCCESS: u16 = 0;

/// A parsed IAADDR option.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IaAddress {
    pub address: Ipv6Addr,
    pub preferred: u32,
    pub valid: u32,
    pub status: u16,
}

/// One parsed IA_NA option with its IAID, timers, status and addresses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IaNa {
    pub iaid: u32,
    pub t1: u32,
    pub t2: u32,
    pub status: u16,
    pub addresses: Vec<IaAddress>,
}

/// Parsed server message (Advertise/Reply) with the options we consume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dhcp6Reply {
    pub msg_type: u8,
    pub transaction: [u8; 3],
    pub server_id: Option<Vec<u8>>,
    pub client_id: Option<Vec<u8>>,
    pub ia_nas: Vec<IaNa>,
    pub dns: Vec<Ipv6Addr>,
    /// Top-level Status Code option (nested IA_NA/IAADDR statuses live in
    /// their respective structs).
    pub status: u16,
    pub rapid_commit: bool,
    pub preference: u8,
}

/// Lease/configuration result produced by the client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lease6 {
    pub address: Option<Ipv6Addr>,
    pub preferred: u32,
    pub valid: u32,
    pub dns: Vec<Ipv6Addr>,
}

/// Client states.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Dhcp6State {
    Init,
    Soliciting,
    Requesting,
    Renewing,
    Rebinding,
    InformationRequesting,
    Bound,
    InfoBound,
}

/// What the stack should do next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dhcp6Action {
    None,
    Transmit(Vec<u8>),
    Bound(Lease6),
}

fn push_option(out: &mut Vec<u8>, code: u16, data: &[u8]) -> bool {
    if data.len() > u16::MAX as usize {
        return false;
    }
    out.extend_from_slice(&code.to_be_bytes());
    out.extend_from_slice(&(data.len() as u16).to_be_bytes());
    out.extend_from_slice(data);
    true
}

fn push_iaaddr(out: &mut Vec<u8>, address: Ipv6Addr, preferred: u32, valid: u32) -> bool {
    let mut body = Vec::with_capacity(24);
    body.extend_from_slice(&address.octets());
    body.extend_from_slice(&preferred.to_be_bytes());
    body.extend_from_slice(&valid.to_be_bytes());
    push_option(out, OPT_IAADDR, &body)
}

fn push_ia_na(
    out: &mut Vec<u8>,
    iaid: u32,
    t1: u32,
    t2: u32,
    address: Option<(Ipv6Addr, u32, u32)>,
) -> bool {
    let mut body = Vec::with_capacity(40);
    body.extend_from_slice(&iaid.to_be_bytes());
    body.extend_from_slice(&t1.to_be_bytes());
    body.extend_from_slice(&t2.to_be_bytes());
    if let Some((address, preferred, valid)) = address {
        if !push_iaaddr(&mut body, address, preferred, valid) {
            return false;
        }
    }
    push_option(out, OPT_IA_NA, &body)
}

fn push_oro(out: &mut Vec<u8>, codes: &[u16]) -> bool {
    let mut body = Vec::with_capacity(codes.len() * 2);
    for code in codes {
        body.extend_from_slice(&code.to_be_bytes());
    }
    push_option(out, OPT_ORO, &body)
}

/// Builds a DUID-LLT (type 1, Ethernet hardware type 1) into `out`.
pub fn build_duid_llt(mac: [u8; 6], seconds: u32, out: &mut Vec<u8>) -> bool {
    out.clear();
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&seconds.to_be_bytes());
    out.extend_from_slice(&mac);
    out.len() == 14
}

fn option_list(data: &[u8]) -> Option<Vec<(u16, &[u8])>> {
    let mut options = Vec::new();
    let mut at = 0usize;
    while at < data.len() {
        if at + 4 > data.len() {
            return None;
        }
        let code = u16::from_be_bytes([data[at], data[at + 1]]);
        let length = usize::from(u16::from_be_bytes([data[at + 2], data[at + 3]]));
        at += 4;
        if at + length > data.len() {
            return None;
        }
        options.push((code, &data[at..at + length]));
        at += length;
    }
    Some(options)
}

fn parse_iaaddr(data: &[u8]) -> Option<IaAddress> {
    if data.len() < 24 {
        return None;
    }
    let mut octets = [0u8; 16];
    octets.copy_from_slice(&data[..16]);
    let preferred = u32::from_be_bytes([data[16], data[17], data[18], data[19]]);
    let valid = u32::from_be_bytes([data[20], data[21], data[22], data[23]]);
    let mut status = STATUS_SUCCESS;
    if data.len() > 24 {
        let nested = option_list(&data[24..])?;
        for (code, value) in nested {
            if code == OPT_STATUS_CODE {
                if value.len() < 2 {
                    return None;
                }
                status = u16::from_be_bytes([value[0], value[1]]);
            }
        }
    }
    Some(IaAddress { address: Ipv6Addr::from(octets), preferred, valid, status })
}

/// Parses one DHCPv6 client/server message. Returns `None` when the header or
/// any option TLV is truncated or has a bad nested length, or when duplicate
/// Client/Server Identifier options are present.
pub fn parse_message(data: &[u8]) -> Option<Dhcp6Reply> {
    if data.len() < 4 {
        return None;
    }
    let msg_type = data[0];
    let transaction = [data[1], data[2], data[3]];
    let options = option_list(&data[4..])?;
    let mut server_id = None;
    let mut client_id = None;
    let mut ia_nas = Vec::new();
    let mut dns = Vec::new();
    let mut status = STATUS_SUCCESS;
    let mut rapid_commit = false;
    let mut preference = 0;
    for (code, value) in options {
        match code {
            OPT_CLIENTID => {
                if client_id.is_some() || value.is_empty() {
                    return None;
                }
                client_id = Some(value.to_vec());
            }
            OPT_SERVERID => {
                if server_id.is_some() || value.is_empty() {
                    return None;
                }
                server_id = Some(value.to_vec());
            }
            OPT_IA_NA => {
                if value.len() < 12 {
                    return None;
                }
                let iaid = u32::from_be_bytes([value[0], value[1], value[2], value[3]]);
                let t1 = u32::from_be_bytes([value[4], value[5], value[6], value[7]]);
                let t2 = u32::from_be_bytes([value[8], value[9], value[10], value[11]]);
                let mut ia = IaNa {
                    iaid,
                    t1,
                    t2,
                    status: STATUS_SUCCESS,
                    addresses: Vec::new(),
                };
                for (nested_code, nested_value) in option_list(&value[12..])? {
                    match nested_code {
                        OPT_IAADDR => ia.addresses.push(parse_iaaddr(nested_value)?),
                        OPT_STATUS_CODE => {
                            if nested_value.len() < 2 {
                                return None;
                            }
                            ia.status = u16::from_be_bytes([nested_value[0], nested_value[1]]);
                        }
                        _ => {}
                    }
                }
                ia_nas.push(ia);
            }
            OPT_STATUS_CODE => {
                if value.len() < 2 {
                    return None;
                }
                let parsed = u16::from_be_bytes([value[0], value[1]]);
                if parsed != STATUS_SUCCESS {
                    status = parsed;
                }
            }
            OPT_DNS_SERVERS => {
                if value.len() % 16 != 0 {
                    return None;
                }
                for chunk in value.chunks_exact(16) {
                    let mut octets = [0u8; 16];
                    octets.copy_from_slice(chunk);
                    dns.push(Ipv6Addr::from(octets));
                }
            }
            OPT_RAPID_COMMIT => {
                if !value.is_empty() {
                    return None;
                }
                rapid_commit = true;
            }
            OPT_PREFERENCE => {
                if value.len() != 1 {
                    return None;
                }
                preference = value[0];
            }
            _ => {}
        }
    }
    Some(Dhcp6Reply {
        msg_type,
        transaction,
        server_id,
        client_id,
        ia_nas,
        dns,
        status,
        rapid_commit,
        preference,
    })
}

fn next_transaction(counter: &mut u32) -> [u8; 3] {
    *counter = counter.wrapping_add(1) & 0x00ff_ffff;
    let value = *counter;
    [(value >> 16) as u8, (value >> 8) as u8, value as u8]
}

fn valid_address(address: &IaAddress) -> bool {
    address.status == STATUS_SUCCESS
        && !address.address.is_unspecified()
        && address.valid != 0
}

fn selected_address(reply: &Dhcp6Reply, iaid: u32) -> Option<IaAddress> {
    let ia = reply.ia_nas.iter().find(|ia| ia.iaid == iaid)?;
    if ia.status != STATUS_SUCCESS {
        return None;
    }
    ia.addresses.iter().find(|address| valid_address(address)).cloned()
}

/// Stateless/stateful DHCPv6 client.
#[derive(Debug, Clone)]
pub struct Dhcp6Client {
    pub state: Dhcp6State,
    client_id: Vec<u8>,
    server_id: Option<Vec<u8>>,
    iaid: u32,
    counter: u32,
    transaction: [u8; 3],
    address: Option<Ipv6Addr>,
    preferred: u32,
    valid: u32,
    dns: Vec<Ipv6Addr>,
    last_packet: Vec<u8>,
}

impl Dhcp6Client {
    /// Creates a client with DUID-LLT built from `mac`, `seconds` since
    /// 2000-01-01 and an IAID.
    pub fn new(mac: [u8; 6], seconds: u32, iaid: u32, transaction_seed: u32) -> Self {
        let mut client_id = Vec::new();
        let _ = build_duid_llt(mac, seconds, &mut client_id);
        let counter = transaction_seed & 0x00ff_ffff;
        Self {
            state: Dhcp6State::Init,
            client_id,
            server_id: None,
            iaid,
            counter,
            transaction: [0; 3],
            address: None,
            preferred: 0,
            valid: 0,
            dns: Vec::new(),
            last_packet: Vec::new(),
        }
    }

    /// Client identifier (DUID-LLT) sent in every message.
    pub fn client_id(&self) -> &[u8] {
        &self.client_id
    }

    /// Retransmits the last emitted message (used by stack timers).
    pub fn retransmit(&mut self) -> Dhcp6Action {
        if self.last_packet.is_empty() {
            return Dhcp6Action::None;
        }
        Dhcp6Action::Transmit(self.last_packet.clone())
    }

    fn reset_to_init(&mut self) {
        self.state = Dhcp6State::Init;
        self.server_id = None;
        self.address = None;
        self.preferred = 0;
        self.valid = 0;
        self.last_packet.clear();
    }

    /// Current 24-bit transaction identifier.
    pub fn transaction_id(&self) -> u32 {
        (u32::from(self.transaction[0]) << 16)
            | (u32::from(self.transaction[1]) << 8)
            | u32::from(self.transaction[2])
    }

    /// Current server identifier, when a server has answered.
    pub fn server_id(&self) -> Option<&[u8]> {
        self.server_id.as_deref()
    }

    /// Parsed DNS servers from the last successful exchange.
    pub fn dns_servers(&self) -> &[Ipv6Addr] {
        &self.dns
    }

    fn base_options(&self, out: &mut Vec<u8>) -> bool {
        if !push_option(out, OPT_CLIENTID, &self.client_id) {
            return false;
        }
        push_option(out, OPT_ELAPSED_TIME, &0u16.to_be_bytes())
    }

    /// Starts the exchange: emits DHCPv6 SOLICIT with IA_NA, ORO(DNS) and
    /// Rapid Commit.
    pub fn start(&mut self) -> Dhcp6Action {
        self.transaction = next_transaction(&mut self.counter);
        let mut packet = Vec::with_capacity(128);
        packet.push(MSG_SOLICIT);
        packet.extend_from_slice(&self.transaction);
        let mut ok = self.base_options(&mut packet);
        ok = ok && push_ia_na(&mut packet, self.iaid, 0, 0, Some((Ipv6Addr::UNSPECIFIED, 0, 0)));
        ok = ok && push_oro(&mut packet, &[OPT_DNS_SERVERS, OPT_DOMAIN_LIST]);
        ok = ok && push_option(&mut packet, OPT_RAPID_COMMIT, &[]);
        if !ok {
            return Dhcp6Action::None;
        }
        self.reset_to_init();
        self.server_id = None;
        self.dns.clear();
        self.state = Dhcp6State::Soliciting;
        self.last_packet = packet.clone();
        Dhcp6Action::Transmit(packet)
    }

    /// Emits a stateless INFORMATION-REQUEST asking only for DNS servers.
    pub fn information_request(&mut self) -> Dhcp6Action {
        self.transaction = next_transaction(&mut self.counter);
        let mut packet = Vec::with_capacity(64);
        packet.push(MSG_INFORMATION_REQUEST);
        packet.extend_from_slice(&self.transaction);
        let mut ok = self.base_options(&mut packet);
        ok = ok && push_oro(&mut packet, &[OPT_DNS_SERVERS, OPT_DOMAIN_LIST]);
        if !ok {
            return Dhcp6Action::None;
        }
        self.reset_to_init();
        self.state = Dhcp6State::InformationRequesting;
        self.last_packet = packet.clone();
        Dhcp6Action::Transmit(packet)
    }

    fn request(&mut self) -> Dhcp6Action {
        let Some(server_id) = self.server_id.clone().filter(|id| !id.is_empty()) else {
            return Dhcp6Action::None;
        };
        self.transaction = next_transaction(&mut self.counter);
        let mut packet = Vec::with_capacity(128);
        packet.push(MSG_REQUEST);
        packet.extend_from_slice(&self.transaction);
        let mut ok = self.base_options(&mut packet);
        ok = ok && push_option(&mut packet, OPT_SERVERID, &server_id);
        let requested = self.address.unwrap_or(Ipv6Addr::UNSPECIFIED);
        ok = ok && push_ia_na(&mut packet, self.iaid, 0, 0, Some((requested, self.preferred, self.valid)));
        ok = ok && push_oro(&mut packet, &[OPT_DNS_SERVERS, OPT_DOMAIN_LIST]);
        if !ok {
            return Dhcp6Action::None;
        }
        self.state = Dhcp6State::Requesting;
        self.last_packet = packet.clone();
        Dhcp6Action::Transmit(packet)
    }

    fn renewal(&mut self, rebind: bool) -> Dhcp6Action {
        if self.state != Dhcp6State::Bound {
            return Dhcp6Action::None;
        }
        let Some(address) = self.address else {
            return Dhcp6Action::None;
        };
        let server_id = if rebind { None } else { self.server_id.clone() };
        if !rebind && server_id.as_deref().map_or(true, |id| id.is_empty()) {
            return Dhcp6Action::None;
        }
        self.transaction = next_transaction(&mut self.counter);
        let mut packet = Vec::with_capacity(128);
        packet.push(if rebind { MSG_REBIND } else { MSG_RENEW });
        packet.extend_from_slice(&self.transaction);
        let mut ok = self.base_options(&mut packet);
        if let Some(server_id) = server_id {
            ok = ok && push_option(&mut packet, OPT_SERVERID, &server_id);
        }
        ok = ok
            && push_ia_na(
                &mut packet,
                self.iaid,
                0,
                0,
                Some((address, self.preferred, self.valid)),
            );
        ok = ok && push_oro(&mut packet, &[OPT_DNS_SERVERS, OPT_DOMAIN_LIST]);
        if !ok {
            return Dhcp6Action::None;
        }
        self.state = if rebind { Dhcp6State::Rebinding } else { Dhcp6State::Renewing };
        self.last_packet = packet.clone();
        Dhcp6Action::Transmit(packet)
    }

    /// Emits RENEW for the bound lease.
    pub fn renew(&mut self) -> Dhcp6Action {
        self.renewal(false)
    }

    /// Emits REBIND for the bound lease.
    pub fn rebind(&mut self) -> Dhcp6Action {
        self.renewal(true)
    }

    fn bound(&mut self, address: Option<Ipv6Addr>, preferred: u32, valid: u32, dns: Vec<Ipv6Addr>) -> Dhcp6Action {
        if !dns.is_empty() {
            self.dns = dns.clone();
        }
        if let Some(address) = address {
            self.address = Some(address);
            self.preferred = preferred;
            self.valid = valid;
            self.state = Dhcp6State::Bound;
            Dhcp6Action::Bound(Lease6 {
                address: Some(address),
                preferred,
                valid,
                dns: self.dns.clone(),
            })
        } else {
            self.address = None;
            self.preferred = 0;
            self.valid = 0;
            self.state = Dhcp6State::InfoBound;
            Dhcp6Action::Bound(Lease6 { address: None, preferred: 0, valid: 0, dns: self.dns.clone() })
        }
    }

    /// Feeds one server datagram and returns the next action.
    pub fn on_packet(&mut self, data: &[u8]) -> Dhcp6Action {
        let Some(reply) = parse_message(data) else {
            return Dhcp6Action::None;
        };
        if matches!(
            self.state,
            Dhcp6State::Init | Dhcp6State::Bound | Dhcp6State::InfoBound
        ) {
            return Dhcp6Action::None;
        }
        if reply.transaction != self.transaction {
            return Dhcp6Action::None;
        }
        // RFC 8415: Advertise/Reply must echo our Client Identifier.
        if reply.client_id.as_deref() != Some(self.client_id.as_slice()) {
            return Dhcp6Action::None;
        }
        if reply.status != STATUS_SUCCESS
            && (reply.msg_type == MSG_REPLY || reply.msg_type == MSG_ADVERTISE)
        {
            self.reset_to_init();
            return Dhcp6Action::None;
        }
        let server = match reply.server_id.as_deref() {
            Some(id) if !id.is_empty() => Some(id),
            _ => None,
        };
        match self.state {
            Dhcp6State::Soliciting => {
                let Some(server) = server else {
                    return Dhcp6Action::None;
                };
                if reply.msg_type == MSG_REPLY && reply.rapid_commit {
                    let Some(chosen) = selected_address(&reply, self.iaid) else {
                        return Dhcp6Action::None;
                    };
                    self.server_id = Some(server.to_vec());
                    return self.bound(
                        Some(chosen.address),
                        chosen.preferred,
                        chosen.valid,
                        reply.dns,
                    );
                }
                if reply.msg_type == MSG_ADVERTISE {
                    let Some(chosen) = selected_address(&reply, self.iaid) else {
                        return Dhcp6Action::None;
                    };
                    self.server_id = Some(server.to_vec());
                    self.address = Some(chosen.address);
                    self.preferred = chosen.preferred;
                    self.valid = chosen.valid;
                    if !reply.dns.is_empty() {
                        self.dns = reply.dns;
                    }
                    return self.request();
                }
                Dhcp6Action::None
            }
            Dhcp6State::Requesting | Dhcp6State::Renewing => {
                if reply.msg_type != MSG_REPLY {
                    return Dhcp6Action::None;
                }
                let Some(received) = server else {
                    return Dhcp6Action::None;
                };
                if self.server_id.as_deref() != Some(received) {
                    return Dhcp6Action::None;
                }
                let Some(chosen) = selected_address(&reply, self.iaid) else {
                    return Dhcp6Action::None;
                };
                self.bound(Some(chosen.address), chosen.preferred, chosen.valid, reply.dns)
            }
            Dhcp6State::Rebinding => {
                if reply.msg_type != MSG_REPLY {
                    return Dhcp6Action::None;
                }
                let Some(server) = server else {
                    return Dhcp6Action::None;
                };
                let Some(chosen) = selected_address(&reply, self.iaid) else {
                    return Dhcp6Action::None;
                };
                self.server_id = Some(server.to_vec());
                self.bound(Some(chosen.address), chosen.preferred, chosen.valid, reply.dns)
            }
            Dhcp6State::InformationRequesting => {
                if reply.msg_type != MSG_REPLY || server.is_none() {
                    return Dhcp6Action::None;
                }
                self.bound(None, 0, 0, reply.dns)
            }
            _ => Dhcp6Action::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_std::vec;

    fn server_reply(
        client: &Dhcp6Client,
        msg_type: u8,
        tx: [u8; 3],
        server: &[u8],
        body: impl FnOnce(&mut Vec<u8>),
    ) -> Vec<u8> {
        let mut packet = Vec::new();
        packet.push(msg_type);
        packet.extend_from_slice(&tx);
        push_option(&mut packet, OPT_CLIENTID, client.client_id());
        push_option(&mut packet, OPT_SERVERID, server);
        body(&mut packet);
        packet
    }

    fn ia_body(iaid: u32, t1: u32, t2: u32, addresses: &[IaAddress]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&iaid.to_be_bytes());
        body.extend_from_slice(&t1.to_be_bytes());
        body.extend_from_slice(&t2.to_be_bytes());
        for address in addresses {
            push_iaaddr(&mut body, address.address, address.preferred, address.valid);
        }
        body
    }

    fn lease(_iaid: u32, address: Ipv6Addr, preferred: u32, valid: u32) -> IaAddress {
        IaAddress { address, preferred, valid, status: STATUS_SUCCESS }
    }

    #[test]
    fn duid_and_solicit_layout() {
        let mut duid = Vec::new();
        assert!(build_duid_llt([0x52, 0x54, 0, 0x12, 0x34, 0x56], 0x1122_3344, &mut duid));
        assert_eq!(
            &duid[..],
            &[0, 1, 0, 1, 0x11, 0x22, 0x33, 0x44, 0x52, 0x54, 0, 0x12, 0x34, 0x56]
        );
        let mut client = Dhcp6Client::new([0x52, 0x54, 0, 0x12, 0x34, 0x56], 0x1122_3344, 0x01020304, 0x123456);
        let Dhcp6Action::Transmit(packet) = client.start() else { panic!("solicit") };
        assert_eq!(packet[0], MSG_SOLICIT);
        assert_eq!(&packet[1..4], &[0x12, 0x34, 0x57]);
        assert_eq!(client.state, Dhcp6State::Soliciting);
        let parsed = parse_message(&packet).unwrap();
        assert_eq!(parsed.transaction, [0x12, 0x34, 0x57]);
        assert_eq!(parsed.client_id.as_deref(), Some(duid.as_slice()));
        assert_eq!(parsed.status, STATUS_SUCCESS);
        assert!(packet.windows(2).any(|pair| pair == OPT_RAPID_COMMIT.to_be_bytes()));
    }

    #[test]
    fn solicit_advertise_request_reply_binds_address_and_dns() {
        let mut client = Dhcp6Client::new([2, 0, 0, 0, 0, 1], 5, 7, 0);
        let Dhcp6Action::Transmit(solicit) = client.start() else { panic!() };
        let tx = [solicit[1], solicit[2], solicit[3]];
        let offered = Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0x1234);
        let dns = Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0x53);
        let advertise = server_reply(&client, MSG_ADVERTISE, tx, b"srv", |packet| {
            let body = ia_body(7, 0, 0, &[lease(7, offered, 3600, 7200)]);
            push_option(packet, OPT_IA_NA, &body);
            push_option(packet, OPT_DNS_SERVERS, &dns.octets());
        });
        let Dhcp6Action::Transmit(request) = client.on_packet(&advertise) else { panic!("request") };
        assert_eq!(request[0], MSG_REQUEST);
        assert_eq!(client.state, Dhcp6State::Requesting);
        assert!(request.windows(2).any(|pair| pair == OPT_SERVERID.to_be_bytes()));
        let tx = [request[1], request[2], request[3]];
        let reply = server_reply(&client, MSG_REPLY, tx, b"srv", |packet| {
            let body = ia_body(7, 0, 0, &[lease(7, offered, 1800, 3600)]);
            push_option(packet, OPT_IA_NA, &body);
            push_option(packet, OPT_DNS_SERVERS, &dns.octets());
        });
        let Dhcp6Action::Bound(lease) = client.on_packet(&reply) else { panic!("bound") };
        assert_eq!(lease.address, Some(offered));
        assert_eq!(lease.preferred, 1800);
        assert_eq!(lease.valid, 3600);
        assert_eq!(lease.dns, vec![dns]);
        assert_eq!(client.state, Dhcp6State::Bound);
        assert_eq!(client.server_id(), Some(b"srv".as_slice()));
    }

    #[test]
    fn rapid_commit_and_information_request_and_renew_work() {
        let mut client = Dhcp6Client::new([2, 0, 0, 0, 0, 2], 0, 1, 9);
        let Dhcp6Action::Transmit(solicit) = client.start() else { panic!() };
        let tx = [solicit[1], solicit[2], solicit[3]];
        let address = Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, 0, 2);
        let reply = server_reply(&client, MSG_REPLY, tx, b"s", |packet| {
            let body = ia_body(1, 0, 0, &[lease(1, address, 60, 120)]);
            push_option(packet, OPT_IA_NA, &body);
            push_option(packet, OPT_RAPID_COMMIT, &[]);
        });
        let Dhcp6Action::Bound(lease_result) = client.on_packet(&reply) else { panic!() };
        assert_eq!(lease_result.address, Some(address));
        let Dhcp6Action::Transmit(renew) = client.renew() else { panic!("renew") };
        assert_eq!(renew[0], MSG_RENEW);
        let tx = [renew[1], renew[2], renew[3]];
        let reply = server_reply(&client, MSG_REPLY, tx, b"s", |packet| {
            let body = ia_body(1, 0, 0, &[lease(1, address, 90, 180)]);
            push_option(packet, OPT_IA_NA, &body);
        });
        let Dhcp6Action::Bound(lease_result) = client.on_packet(&reply) else { panic!() };
        assert_eq!(lease_result.valid, 180);

        let mut info = Dhcp6Client::new([2, 0, 0, 0, 0, 3], 0, 2, 0);
        let Dhcp6Action::Transmit(request) = info.information_request() else { panic!() };
        let tx = [request[1], request[2], request[3]];
        let dns = Ipv6Addr::new(0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8888);
        let reply = server_reply(&info, MSG_REPLY, tx, b"s", |packet| {
            push_option(packet, OPT_DNS_SERVERS, &dns.octets());
        });
        let Dhcp6Action::Bound(lease_result) = info.on_packet(&reply) else { panic!("info bound") };
        assert_eq!(lease_result.address, None);
        assert_eq!(lease_result.dns, vec![dns]);
        assert_eq!(info.state, Dhcp6State::InfoBound);
    }

    #[test]
    fn rebind_accepts_new_server_and_state_guards_hold() {
        let mut client = Dhcp6Client::new([2, 0, 0, 0, 0, 6], 0, 1, 0);
        assert_eq!(client.renew(), Dhcp6Action::None);
        assert_eq!(client.rebind(), Dhcp6Action::None);
        let Dhcp6Action::Transmit(solicit) = client.start() else { panic!() };
        let tx = [solicit[1], solicit[2], solicit[3]];
        let address = Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, 0, 9);
        let reply = server_reply(&client, MSG_REPLY, tx, b"srv1", |packet| {
            let body = ia_body(1, 0, 0, &[lease(1, address, 60, 120)]);
            push_option(packet, OPT_IA_NA, &body);
            push_option(packet, OPT_RAPID_COMMIT, &[]);
        });
        assert!(matches!(client.on_packet(&reply), Dhcp6Action::Bound(_)));
        let Dhcp6Action::Transmit(rebind) = client.rebind() else { panic!("rebind") };
        assert_eq!(rebind[0], MSG_REBIND);
        assert!(parse_message(&rebind).unwrap().server_id.is_none());
        let tx = [rebind[1], rebind[2], rebind[3]];
        let new_address = Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, 0, 10);
        let reply = server_reply(&client, MSG_REPLY, tx, b"srv2", |packet| {
            let body = ia_body(1, 0, 0, &[lease(1, new_address, 80, 160)]);
            push_option(packet, OPT_IA_NA, &body);
        });
        let Dhcp6Action::Bound(lease_result) = client.on_packet(&reply) else { panic!("rebound") };
        assert_eq!(lease_result.address, Some(new_address));
        assert_eq!(client.server_id(), Some(b"srv2".as_slice()));

        // Starting over clears the old lease and blocks stale renew/rebind.
        let Dhcp6Action::Transmit(_) = client.start() else { panic!() };
        assert_eq!(client.state, Dhcp6State::Soliciting);
        assert_eq!(client.renew(), Dhcp6Action::None);
        assert_eq!(client.rebind(), Dhcp6Action::None);
    }

    #[test]
    fn rejects_mismatched_ids_wrong_iaid_invalid_addresses_and_malformed_options() {
        let mut client = Dhcp6Client::new([2, 0, 0, 0, 0, 4], 0, 1, 0);
        let Dhcp6Action::Transmit(solicit) = client.start() else { panic!() };
        let _tx = [solicit[1], solicit[2], solicit[3]];
        let offered = Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0x2222);
        let good_body = |packet: &mut Vec<u8>| {
            let body = ia_body(1, 0, 0, &[lease(1, offered, 60, 120)]);
            push_option(packet, OPT_IA_NA, &body);
        };
        let wrong = server_reply(&client, MSG_ADVERTISE, [0, 0, 0], b"s", good_body);
        assert_eq!(client.on_packet(&wrong), Dhcp6Action::None);

        // Missing Client Identifier and mismatched Client Identifier are rejected.
        let tx = {
            let Dhcp6Action::Transmit(s) = client.start() else { panic!() };
            [s[1], s[2], s[3]]
        };
        let mut no_client = Vec::new();
        no_client.push(MSG_ADVERTISE);
        no_client.extend_from_slice(&tx);
        push_option(&mut no_client, OPT_SERVERID, b"s");
        let body = ia_body(1, 0, 0, &[lease(1, offered, 60, 120)]);
        push_option(&mut no_client, OPT_IA_NA, &body);
        assert_eq!(client.on_packet(&no_client), Dhcp6Action::None);
        let mut wrong_client = no_client.clone();
        push_option(&mut wrong_client, OPT_CLIENTID, b"other");
        assert_eq!(client.on_packet(&wrong_client), Dhcp6Action::None);

        // Wrong IAID is rejected.
        let wrong_iaid = server_reply(&client, MSG_ADVERTISE, tx, b"s", |packet| {
            let body = ia_body(99, 0, 0, &[lease(99, offered, 60, 120)]);
            push_option(packet, OPT_IA_NA, &body);
        });
        assert_eq!(client.on_packet(&wrong_iaid), Dhcp6Action::None);

        // Invalid/expired IAADDR is skipped; a later valid address is chosen.
        let valid = Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0x3333);
        let mixed = server_reply(&client, MSG_ADVERTISE, tx, b"s", |packet| {
            let body = ia_body(
                1,
                0,
                0,
                &[
                    lease(1, Ipv6Addr::UNSPECIFIED, 60, 120),
                    lease(1, offered, 60, 0),
                    lease(1, valid, 60, 120),
                ],
            );
            push_option(packet, OPT_IA_NA, &body);
        });
        let Dhcp6Action::Transmit(request) = client.on_packet(&mixed) else { panic!("request") };
        assert_eq!(request[0], MSG_REQUEST);

        // Malformed options are rejected by parse_message.
        assert!(parse_message(&[MSG_REPLY, 0, 0, 0, 0, 1, 0, 10]).is_none());
        assert!(parse_message(&[MSG_REPLY, 0, 0, 0]).is_some());
        assert!(parse_message(&[MSG_REPLY, 0, 0, 0, 0, 13, 0, 1, 0]).is_none());
        let mut duplicate = Vec::new();
        duplicate.extend_from_slice(&[MSG_REPLY, 0, 0, 0]);
        push_option(&mut duplicate, OPT_CLIENTID, b"a");
        push_option(&mut duplicate, OPT_CLIENTID, b"b");
        assert!(parse_message(&duplicate).is_none());
        let mut bad_dns = Vec::new();
        bad_dns.extend_from_slice(&[MSG_REPLY, 0, 0, 0]);
        push_option(&mut bad_dns, OPT_DNS_SERVERS, &[0; 15]);
        assert!(parse_message(&bad_dns).is_none());
        let mut rapid = Vec::new();
        rapid.extend_from_slice(&[MSG_REPLY, 0, 0, 0]);
        push_option(&mut rapid, OPT_RAPID_COMMIT, &[0]);
        assert!(parse_message(&rapid).is_none());
        let mut pref = Vec::new();
        pref.extend_from_slice(&[MSG_REPLY, 0, 0, 0]);
        push_option(&mut pref, OPT_PREFERENCE, &[1, 2]);
        assert!(parse_message(&pref).is_none());
        let mut short_ia = Vec::new();
        short_ia.extend_from_slice(&[MSG_REPLY, 0, 0, 0]);
        push_option(&mut short_ia, OPT_IA_NA, &[0; 11]);
        assert!(parse_message(&short_ia).is_none());
        let mut short_addr = Vec::new();
        short_addr.extend_from_slice(&[MSG_REPLY, 0, 0, 0]);
        let mut nested = Vec::new();
        push_option(&mut nested, OPT_IAADDR, &[0; 23]);
        let mut body = Vec::new();
        body.extend_from_slice(&[0; 12]);
        body.extend_from_slice(&nested);
        push_option(&mut short_addr, OPT_IA_NA, &body);
        assert!(parse_message(&short_addr).is_none());

        // Server status NoAddrsAvail resets the state instead of binding.
        let mut client = Dhcp6Client::new([2, 0, 0, 0, 0, 5], 0, 1, 0);
        let Dhcp6Action::Transmit(solicit) = client.start() else { panic!() };
        let tx = [solicit[1], solicit[2], solicit[3]];
        let reply = server_reply(&client, MSG_ADVERTISE, tx, b"s", |packet| {
            push_option(packet, OPT_STATUS_CODE, &[0, 2]);
        });
        assert_eq!(client.on_packet(&reply), Dhcp6Action::None);
        assert_eq!(client.state, Dhcp6State::Init);
    }

    #[test]
    fn renew_rejects_wrong_server_and_missing_or_failed_lease() {
        let mut client = Dhcp6Client::new([2, 0, 0, 0, 0, 7], 0, 1, 0);
        let Dhcp6Action::Transmit(solicit) = client.start() else { panic!() };
        let tx = [solicit[1], solicit[2], solicit[3]];
        let address = Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, 0, 7);
        let reply = server_reply(&client, MSG_REPLY, tx, b"good", |packet| {
            let body = ia_body(1, 0, 0, &[lease(1, address, 60, 120)]);
            push_option(packet, OPT_IA_NA, &body);
            push_option(packet, OPT_RAPID_COMMIT, &[]);
        });
        assert!(matches!(client.on_packet(&reply), Dhcp6Action::Bound(_)));
        let Dhcp6Action::Transmit(renew) = client.renew() else { panic!() };
        let tx = [renew[1], renew[2], renew[3]];
        let wrong_server = server_reply(&client, MSG_REPLY, tx, b"other", |packet| {
            let body = ia_body(1, 0, 0, &[lease(1, address, 60, 120)]);
            push_option(packet, OPT_IA_NA, &body);
        });
        assert_eq!(client.on_packet(&wrong_server), Dhcp6Action::None);
        let no_lease = server_reply(&client, MSG_REPLY, tx, b"good", |_| {});
        assert_eq!(client.on_packet(&no_lease), Dhcp6Action::None);
        let failed_ia = server_reply(&client, MSG_REPLY, tx, b"good", |packet| {
            let body = ia_body(1, 0, 0, &[lease(1, address, 60, 120)]);
            push_option(packet, OPT_IA_NA, &body);
            push_option(packet, OPT_STATUS_CODE, &[0, 3]);
        });
        assert_eq!(client.on_packet(&failed_ia), Dhcp6Action::None);
    }

    #[test]
    fn information_request_clears_previous_lease() {
        let mut client = Dhcp6Client::new([2, 0, 0, 0, 0, 8], 0, 1, 0);
        let Dhcp6Action::Transmit(solicit) = client.start() else { panic!() };
        let tx = [solicit[1], solicit[2], solicit[3]];
        let address = Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, 0, 8);
        let reply = server_reply(&client, MSG_REPLY, tx, b"s", |packet| {
            let body = ia_body(1, 0, 0, &[lease(1, address, 60, 120)]);
            push_option(packet, OPT_IA_NA, &body);
            push_option(packet, OPT_RAPID_COMMIT, &[]);
        });
        assert!(matches!(client.on_packet(&reply), Dhcp6Action::Bound(_)));
        let Dhcp6Action::Transmit(request) = client.information_request() else { panic!() };
        let tx = [request[1], request[2], request[3]];
        let dns = Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0x44);
        let reply = server_reply(&client, MSG_REPLY, tx, b"s", |packet| {
            push_option(packet, OPT_DNS_SERVERS, &dns.octets());
        });
        let Dhcp6Action::Bound(lease_result) = client.on_packet(&reply) else { panic!() };
        assert_eq!(lease_result.address, None);
        assert_eq!(lease_result.dns, vec![dns]);
        assert_eq!(client.state, Dhcp6State::InfoBound);
    }
}
