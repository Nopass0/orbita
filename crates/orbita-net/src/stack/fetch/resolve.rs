//! Cooperative address resolution for browser and shell HTTP tickets.
//! A ticket owns one socket at a time. Explicit name servers are exclusive,
//! and CNAME transitions do not change the HTTP Host, TLS name or origin.
mod answer;
#[cfg(test)]
mod tests;
mod transport;

use super::{Endpoint, FetchDns, INVALID_URL, Ipv4Address, NetworkStack};
use crate::dns::{QTYPE_A, QTYPE_AAAA, build_query_type};
use crate::{resolver::NameServer, stack::InterfaceKind};
use alloc::{boxed::Box, string::String, vec::Vec};
use answer::Answer;
use core::net::{IpAddr, Ipv4Addr};
pub(super) use transport::source6;

use orbita_web::network::{
    ALIAS_LIMIT, BAD_ANSWER, LINK_DOWN, NAME_MISSING, NO_ADAPTER, NO_ADDRESS, NO_DNS, NO_REPLY,
    NO_REQUEST,
};

type Server = (IpAddr, u16);

#[derive(Debug)]
enum Stage {
    Waiting(u64),
    Udp { socket: usize, since: u64 },
    Tcp(transport::Stream),
    Closed,
}

#[derive(Debug)]
pub(super) struct Lookup {
    stage: Stage,
    servers: Vec<Server>,
    index: usize,
    name: String,
    aliases: usize,
    qtype: u16,
    fallback: bool,
    pub(super) valid_until: u64,
    id: u16,
    plain: bool,
    wire: Vec<u8>,
}

fn v4(ip: Ipv4Address) -> IpAddr {
    IpAddr::V4(Ipv4Addr::from(ip.0))
}

/// Choose the DNS identifier and the UDP source port independently.
/// Keep DNS available for plain HTTP on early boots without an entropy
/// provider. TLS still checks the provider separately before any request.
fn query_pair(net: &mut NetworkStack) -> (u16, u16) {
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    {
        let mut bytes = [0u8; 4];
        if getrandom::getrandom(&mut bytes).is_ok() {
            let [a, b, c, d] = bytes;
            return (u16::from_be_bytes([a, b]), u16::from_be_bytes([c, d]));
        }
    }
    net.fetch.dns_id = net.fetch.dns_id.wrapping_add(1);
    let counter = net.fetch.dns_id;
    (counter ^ (net.tcp_now.rotate_left(7) as u16), counter)
}

impl NetworkStack {
    fn learned_dns(&self) -> FetchDns {
        let servers = self.interfaces.iter().filter(|nic| nic.up).flat_map(|nic| {
            nic.ipv4_dns
                .iter()
                .copied()
                .map(|ip| NameServer::V4(ip, 53))
                .chain(
                    nic.ipv6_dns
                        .iter()
                        .copied()
                        .map(|ip| NameServer::V6(ip, 53)),
                )
        });
        let profile = FetchDns::learned(servers);
        if profile.servers().next().is_some() {
            return profile;
        }
        let gateway = self
            .interfaces
            .iter()
            .filter(|i| i.up)
            .find_map(|i| i.gateway)
            .map(|ip| NameServer::V4(ip, 53));
        FetchDns::learned(gateway.into_iter())
    }

    /// Capture the actual resolver order in every cache and pool key.
    /// Leave a pending DHCP bootstrap to the pollable lookup.
    pub(super) fn effective_dns(&self, dns: FetchDns) -> FetchDns {
        if let Some(ip) = self.vpn.as_ref().and_then(|c| c.plan.dns) {
            return FetchDns::learned(core::iter::once(NameServer::V4(ip, 53)));
        }
        if dns.servers().next().is_some() || self.awaiting_boot_dns() {
            dns
        } else {
            self.learned_dns()
        }
    }

    pub(super) fn fetch_resolve(
        &mut self,
        host: &str,
        profile: FetchDns,
    ) -> Result<Endpoint, &'static str> {
        self.start_lookup(host, profile, QTYPE_A, true).map(Endpoint::Dns)
    }

    // HTTP tries AAAA after an empty A result. A caller which requested
    // a specific address family must instead receive the empty answer.
    pub(super) fn start_lookup(
        &mut self,
        host: &str,
        profile: FetchDns,
        qtype: u16,
        fallback: bool,
    ) -> Result<Box<Lookup>, &'static str> {
        let mut lookup = Box::new(Lookup {
            stage: Stage::Closed,
            servers: Vec::new(),
            index: 0,
            name: String::from(host),
            aliases: 0,
            qtype,
            fallback,
            valid_until: u64::MAX,
            id: 0,
            plain: false,
            wire: Vec::new(),
        });
        if profile.servers().next().is_none() && self.awaiting_boot_dns() {
            // Do not send the first URL to the gateway while a DHCP ACK is
            // in flight. Unlike the synchronous SDK resolver, yield the GUI.
            lookup.stage = Stage::Waiting(self.tcp_now.saturating_add(750));
        } else {
            lookup.configure(profile);
            lookup.start(self)?;
        }
        Ok(lookup)
    }
}

impl Lookup {
    fn server(&mut self, ip: IpAddr, port: u16) {
        if self.servers.len() < FetchDns::MAX_SERVERS
            && port != 0
            && !ip.is_multicast()
            && !ip.is_unspecified()
            && ip != IpAddr::V4(Ipv4Addr::BROADCAST)
            && !self.servers.contains(&(ip, port))
        {
            self.servers.push((ip, port));
        }
    }

    fn configure(&mut self, profile: FetchDns) {
        for server in profile.servers() {
            match server {
                NameServer::V4(ip, port) => self.server(v4(ip), port),
                NameServer::V6(ip, port) => self.server(IpAddr::V6(ip).to_canonical(), port),
            }
        }
    }

    fn query(&mut self, net: &mut NetworkStack) -> Result<(), &'static str> {
        let server = self.servers[self.index];
        let (id, port_seed) = query_pair(net);
        self.id = id;
        self.wire.resize(512, 0);
        let len =
            build_query_type(self.id, &self.name, self.qtype, &mut self.wire).ok_or(INVALID_URL)?;
        self.wire.truncate(len);
        self.plain = false;
        let socket = transport::bind(net, server, port_seed)?;
        if !transport::send(net, socket, server, &self.wire) {
            net.udp_close(socket);
            return Err(NO_REQUEST);
        }
        self.stage = Stage::Udp {
            socket,
            since: net.tcp_now,
        };
        Ok(())
    }

    fn start(&mut self, net: &mut NetworkStack) -> Result<(), &'static str> {
        let mut last = NO_DNS;
        // Explicit loopback resolvers still work on an isolated machine.
        if !self.servers.iter().any(|(ip, _)| ip.is_loopback()) {
            let mut links = net
                .interfaces
                .iter()
                .filter(|nic| nic.kind != InterfaceKind::Loopback)
                .peekable();
            if links.peek().is_none() {
                return Err(NO_ADAPTER);
            }
            if !links.any(|nic| nic.up) {
                return Err(LINK_DOWN);
            }
        }
        while self.index < self.servers.len() {
            match self.query(net) {
                Ok(()) => return Ok(()),
                Err(error) => last = error,
            }
            self.index += 1;
        }
        Err(last)
    }

    pub(super) fn close(&mut self, net: &mut NetworkStack) {
        match core::mem::replace(&mut self.stage, Stage::Closed) {
            Stage::Udp { socket, .. } => {
                net.udp_close(socket);
            }
            Stage::Tcp(stream) => {
                net.tcp_abort(stream.socket);
            }
            _ => {}
        }
    }

    pub(super) fn uses_link(&self) -> bool {
        self.servers
            .get(self.index)
            .is_some_and(|(ip, _)| !ip.is_loopback())
    }

    pub(super) fn owns_stream(&self, id: usize) -> bool {
        matches!(&self.stage,Stage::Tcp(stream) if stream.socket==id)
    }

    fn next_server(
        &mut self,
        net: &mut NetworkStack,
        error: &'static str,
    ) -> Result<Option<IpAddr>, &'static str> {
        self.close(net);
        self.index += 1;
        if self.index == self.servers.len() {
            return Err(error);
        }
        self.start(net)?;
        Ok(None)
    }

    fn plain(
        &mut self,
        net: &mut NetworkStack,
        socket: usize,
    ) -> Result<Option<IpAddr>, &'static str> {
        // The encoder emits one fixed-size, empty OPT. Keep the same
        // connected socket and transaction ID so a late answer still counts.
        self.wire.truncate(self.wire.len() - 11);
        self.wire[10..12].fill(0);
        self.plain = true;
        if !transport::send(net, socket, self.servers[self.index], &self.wire) {
            return self.next_server(net, NO_REQUEST);
        }
        Ok(None)
    }

    pub(super) fn advance(
        &mut self,
        net: &mut NetworkStack,
    ) -> Result<Option<IpAddr>, &'static str> {
        let answer = match &mut self.stage {
            Stage::Waiting(deadline) => {
                if net.awaiting_boot_dns() && net.tcp_now < *deadline {
                    return Ok(None);
                }
                self.configure(net.learned_dns());
                self.start(net)?;
                return Ok(None);
            }
            Stage::Udp { socket, since } => {
                let socket = *socket;
                let response = transport::receive(net, socket, self.id, &self.name, self.qtype);
                let elapsed = net.tcp_now.saturating_sub(*since);
                match response {
                    Some(Answer::Truncated) => {
                        self.close(net);
                        let stream =
                            transport::Stream::start(net, self.servers[self.index], &self.wire);
                        match stream {
                            Ok(stream) => self.stage = Stage::Tcp(stream),
                            Err(problem) => return self.next_server(net, problem),
                        }
                        return Ok(None);
                    }
                    Some(Answer::RetryPlain | Answer::Failed) if !self.plain => {
                        return self.plain(net, socket);
                    }
                    Some(other) => other,
                    None if elapsed >= 2500 => return self.next_server(net, NO_REPLY),
                    None if !self.plain && elapsed >= 1000 => return self.plain(net, socket),
                    None => return Ok(None),
                }
            }
            Stage::Tcp(stream) => match stream.advance(net) {
                Ok(None) => return Ok(None),
                Ok(Some(message)) => answer::parse(message, self.id, &self.name, self.qtype)
                    .unwrap_or(Answer::Failed),
                Err(error) => return self.next_server(net, error),
            },
            Stage::Closed => return Err(BAD_ANSWER),
        };
        self.close(net);
        // Apply the shortest remaining TTL over all packets. In particular
        // a late A response must not extend a previously received CNAME.
        let (count, ttl) = match answer {
            Answer::Address(_, count, ttl) | Answer::Alias(_, count, ttl) => (count, ttl),
            Answer::Empty(ttl) | Answer::Missing(ttl) => (0, ttl),
            _ => return self.next_server(net, BAD_ANSWER),
        };
        self.aliases += count;
        if self.aliases > answer::MAX_ALIASES {
            return Err(ALIAS_LIMIT);
        }
        self.valid_until = self
            .valid_until
            .min(net.tcp_now.saturating_add(u64::from(ttl) * 1_000));
        match answer {
            Answer::Address(address, _, _) => return Ok(Some(address)),
            Answer::Alias(alias, _, _) => self.name = alias,
            Answer::Empty(_) if self.fallback && self.qtype == QTYPE_A => self.qtype = QTYPE_AAAA,
            Answer::Empty(_) => return Err(NO_ADDRESS),
            Answer::Missing(_) => return Err(NAME_MISSING),
            _ => return self.next_server(net, BAD_ANSWER),
        }
        self.start(net)?;
        Ok(None)
    }
}
