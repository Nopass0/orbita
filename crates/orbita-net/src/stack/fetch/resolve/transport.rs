//! Pollable DNS transports. There is no NIC polling or busy wait inside a
//! browser callback. DNS over TCP and HTTP use separate socket lifetimes.
use super::super::{Ipv4Address, NO_ROUTE, NetworkStack, TcpState, reserve};
use super::{Answer, Server, answer};
use crate::stack::v6::UDP6;
use alloc::vec::Vec;
use core::net::{IpAddr, Ipv6Addr};

const RESPONSE_LIMIT: usize = 16 * 1024;
const BAD_STREAM: &str = "Не удалось прочитать ответ DNS по TCP";

pub(in super::super) fn source6(
    net: &NetworkStack,
    addr: Ipv6Addr,
) -> Result<Ipv6Addr, &'static str> {
    if addr.is_unspecified() || addr.is_multicast() {
        return Err(NO_ROUTE);
    }
    if addr.is_loopback() {
        return Ok(Ipv6Addr::LOCALHOST);
    }
    if addr.is_unicast_link_local() {
        return net.ipv6_link_local().ok_or(NO_ROUTE);
    }
    net.ipv6_global()
        .ok_or("У сайта есть только адрес IPv6, у устройства нет маршрута IPv6")
}

pub(super) fn bind(
    net: &mut NetworkStack,
    server: Server,
    seed: u16,
) -> Result<usize, &'static str> {
    let ports = (0..32).map(|offset| 49152 + (seed.wrapping_add(offset) & 0x3fff));
    let (address, port) = server;
    let busy = "Нет свободного порта DNS";
    match address {
        IpAddr::V4(ip) => {
            let ip = Ipv4Address(ip.octets());
            let local = net.route(ip).ok_or(NO_ROUTE)?.0.address;
            let mut ports = ports;
            ports
                .find_map(|port| net.udp_bind(local, port))
                .ok_or(busy)?;
            let free = net.fetch.udp.iter().copied().find(|id| !net.udp[*id].open);
            let socket = reserve(&mut net.udp, &mut net.fetch.udp, free);
            if !net.udp_connect(socket, ip, port) {
                net.udp_close(socket);
                return Err(NO_ROUTE);
            }
            Ok(socket)
        }
        IpAddr::V6(ip) => {
            let local = source6(net, ip)?;
            let mut ports = ports;
            ports
                .find_map(|port| net.udp6_bind(local, port))
                .ok_or(busy)?;
            let free = net
                .fetch
                .udp6
                .iter()
                .copied()
                .find(|id| !net.v6.udp[*id].open);
            let socket = reserve(&mut net.v6.udp, &mut net.fetch.udp6, free) | UDP6;
            if !net.udp6_connect(socket, ip, port) {
                net.udp6_close(socket);
                return Err(NO_ROUTE);
            }
            Ok(socket)
        }
    }
}

pub(super) fn send(
    net: &mut NetworkStack,
    socket: usize,
    (addr, port): Server,
    wire: &[u8],
) -> bool {
    match addr {
        IpAddr::V4(ip) => net.udp_send_to(socket, Ipv4Address(ip.octets()), port, wire),
        IpAddr::V6(ip) => net.udp6_send_to(socket, ip, port, wire),
    }
}

pub(super) fn receive(
    net: &mut NetworkStack,
    socket: usize,
    id: u16,
    name: &str,
    qtype: u16,
) -> Option<Answer> {
    let mut buffer = [0u8; 1472];
    // The connected socket filters both source address and source port.
    let size = if socket & UDP6 == 0 {
        net.udp_recv(socket, &mut buffer)?.0
    } else {
        net.udp6_recv(socket, &mut buffer)?.0
    };
    answer::parse(&buffer[..size], id, name, qtype)
}

#[derive(Debug)]
pub(super) struct Stream {
    pub socket: usize,
    request: Vec<u8>,
    sent: usize,
    response: Vec<u8>,
    have: usize,
    until: u64,
}

impl Stream {
    pub fn start(
        net: &mut NetworkStack,
        (addr, port): Server,
        wire: &[u8],
    ) -> Result<Self, &'static str> {
        let mut request = Vec::with_capacity(wire.len() + 2);
        request.extend_from_slice(&(wire.len() as u16).to_be_bytes());
        request.extend_from_slice(wire);
        Ok(Self {
            socket: net.fetch_socket(addr, port)?,
            request,
            sent: 0,
            response: alloc::vec![0;2],
            have: 0,
            until: net.tcp_now.saturating_add(2500),
        })
    }

    pub fn advance(&mut self, net: &mut NetworkStack) -> Result<Option<&[u8]>, &'static str> {
        if net.tcp_now >= self.until {
            return Err("Истекло время ожидания DNS по TCP");
        }
        let socket = self.socket;
        match net.tcp_state(socket) {
            TcpState::SynSent | TcpState::SynReceived => return Ok(None),
            TcpState::Established | TcpState::CloseWait => {}
            _ => return Err(BAD_STREAM),
        }
        if self.sent < self.request.len() {
            let count = net
                .tcp_send_space(socket)
                .min(self.request.len() - self.sent);
            if count != 0 && net.tcp_send(socket, &self.request[self.sent..self.sent + count]) {
                self.sent += count;
            }
            return Ok(None);
        }
        let end = self.response.len().min(self.have + 1472);
        let n = net.tcp_read(socket, &mut self.response[self.have..end]);
        self.have += n;
        if n == 0 && net.tcp_eof(socket) == Some(true) {
            return Err(BAD_STREAM);
        }
        if self.have != self.response.len() {
            return Ok(None);
        }
        if self.response.len() == 2 {
            let size = usize::from(u16::from_be_bytes([self.response[0], self.response[1]]));
            if !(12..=RESPONSE_LIMIT).contains(&size) {
                return Err(BAD_STREAM);
            }
            self.response
                .try_reserve_exact(size - 2)
                .map_err(|_| BAD_STREAM)?;
            self.response.resize(size, 0);
            self.have = 0;
            return Ok(None);
        }
        Ok(Some(&self.response))
    }
}
