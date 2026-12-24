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

const NO_ADAPTER: &str = "Нет сетевого адаптера. Подключите сеть и повторите попытку";
const LINK_DOWN: &str = "Сетевое подключение отключено";
const NO_DNS: &str = "Нет DNS-сервера. Проверьте подключение к сети";
const NO_REPLY: &str = "DNS-сервер не отвечает. Проверьте подключение к сети";
const NO_REQUEST: &str = "Ошибка отправки запроса DNS";
const BAD_ANSWER: &str = "Не удалось получить адрес от DNS-сервера";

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
    id: u16,
    plain: bool,
    wire: Vec<u8>,
}

fn v4(ip: Ipv4Address) -> IpAddr {
    IpAddr::V4(Ipv4Addr::from(ip.0))
}

impl NetworkStack {
    pub(super) fn fetch_resolve(
        &mut self,
        host: &str,
        explicit: FetchDns,
    ) -> Result<Endpoint, &'static str> {
        let mut lookup = Box::new(Lookup {
            stage: Stage::Closed,
            servers: Vec::new(),
            index: 0,
            name: String::from(host),
            aliases: 0,
            qtype: QTYPE_A,
            id: 0,
            plain: false,
            wire: Vec::new(),
        });
        if explicit.servers().next().is_some() {
            for server in explicit.servers() {
                match server {
                    NameServer::V4(ip, port) => lookup.server(v4(ip), port),
                    NameServer::V6(ip, port) => lookup.server(IpAddr::V6(ip).to_canonical(), port),
                }
            }
            lookup.start(self)?;
        } else if self.awaiting_boot_dns() {
            // Do not send the first URL to the gateway while a DHCP ACK is
            // in flight. Unlike the synchronous SDK resolver, yield the GUI.
            lookup.stage = Stage::Waiting(self.tcp_now.saturating_add(750));
        } else {
            lookup.configure(self);
            lookup.start(self)?;
        }
        Ok(Endpoint::Dns(lookup))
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

    fn configure(&mut self, net: &NetworkStack) {
        for nic in net.interfaces.iter().filter(|nic| nic.up) {
            for &ip in &nic.ipv4_dns {
                self.server(v4(ip), 53);
            }
            for &ip in &nic.ipv6_dns {
                self.server(IpAddr::V6(ip).to_canonical(), 53);
            }
        }
        if self.servers.is_empty()
            && let Some(gateway) = net
                .interfaces
                .iter()
                .filter(|i| i.up)
                .find_map(|i| i.gateway)
        {
            self.server(v4(gateway), 53);
        }
    }

    fn query(&mut self, net: &mut NetworkStack) -> Result<(), &'static str> {
        let server = self.servers[self.index];
        net.fetch.dns_id = net.fetch.dns_id.wrapping_add(1);
        self.id = net.fetch.dns_id ^ (net.tcp_now.rotate_left(7) as u16);
        self.wire.resize(512, 0);
        let len =
            build_query_type(self.id, &self.name, self.qtype, &mut self.wire).ok_or(INVALID_URL)?;
        self.wire.truncate(len);
        self.plain = false;
        let socket = transport::bind(net, server, self.id)?;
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
        if self.servers.is_empty() {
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
                self.configure(net);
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
        match answer {
            Answer::Address(address) => return Ok(Some(address)),
            Answer::Alias(alias, count) => {
                self.aliases += count;
                if self.aliases > answer::MAX_ALIASES {
                    return Err("Слишком длинная цепочка CNAME в DNS");
                }
                self.name = alias;
            }
            Answer::Empty if self.qtype == QTYPE_A => self.qtype = QTYPE_AAAA,
            Answer::Empty => return Err("У сайта нет адресов IPv4 или IPv6"),
            Answer::Missing => return Err("Имя сайта не найдено (DNS NXDOMAIN)"),
            _ => return self.next_server(net, BAD_ANSWER),
        }
        self.start(net)?;
        Ok(None)
    }
}
