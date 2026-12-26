//! Nonblocking, separately budgeted WSS connections. A document owns its
//! sockets but never receives a raw TCP handle or supplies Origin headers.
mod frames;
#[cfg(all(test, not(target_os = "uefi")))]
mod tests;
mod upgrade;

use super::{DNS_MS, Endpoint, IDLE_MS, NetworkStack, Scope, TlsStream, parse};
use crate::resolver::FetchDns;
use alloc::{boxed::Box, format, string::String, vec::Vec};
use core::fmt;
use frames::Frames;
use orbita_web::{
    Address, BrowserClient, CorsOrigin,
    socket::{DOCUMENT_LIMIT, Event, MESSAGE_LIMIT, Send},
};
use upgrade::Upgrade;

const INVALID: &str = "Недопустимый адрес WebSocket";
const ABSENT: &str = "Соединение WebSocket не найдено";
const TIMEOUT: &str = "Истекло время ожидания WebSocket";
const RECLAIM: u64 = 90_000;
const SLOTS: usize = 8;
const BATCH: usize = 4096;
const CLOSE_MS: u64 = 5000;

pub(super) struct Connection {
    id: u64,
    document: u64,
    resource: Address,
    scope: Scope,
    endpoint: Endpoint,
    #[cfg(all(target_os = "uefi", feature = "https-egress-probe"))]
    tunnel: Option<super::proxy::Tunnel>,
    tls: Box<TlsStream>,
    opening: Option<Upgrade>,
    frames: Frames,
    input: Vec<u8>,
    cursor: usize,
    searched: usize,
    event: Option<Result<Event, &'static str>>,
    deadline: Option<u64>,
    last_poll: u64,
}

impl fmt::Debug for Connection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebSocket")
            .field("ticket", &self.id)
            .finish_non_exhaustive()
    }
}

impl Connection {
    pub(super) fn owns(&self, id: usize) -> bool {
        match &self.endpoint {
            Endpoint::Tcp(socket) => *socket == id,
            Endpoint::Dns(q) => q.owns_stream(id),
            _ => false,
        }
    }

    fn release(self, net: &mut NetworkStack, graceful: bool) {
        match self.endpoint {
            Endpoint::Dns(mut q) => q.close(net),
            Endpoint::Tcp(id) if graceful => net.release_fetch_socket(id),
            Endpoint::Tcp(id) => {
                net.tcp_abort(id);
            }
            _ => {}
        }
    }

    fn consume(&mut self) -> Result<Option<Event>, &'static str> {
        if let Some(upgrade) = &self.opening {
            let Some(last) = self.input[self.searched..]
                .windows(4)
                .position(|s| s == b"\r\n\r\n")
            else {
                if self.input.len() >= upgrade::HEAD {
                    return Err(upgrade::ERROR);
                }
                self.searched = self.input.len().saturating_sub(3);
                return Ok(None);
            };
            let end = last + self.searched;
            if end + 4 > upgrade::HEAD {
                return Err(upgrade::ERROR);
            }
            let selected = upgrade.validate(&self.input[..end])?;
            self.cursor = end + 4;
            self.opening = None;
            self.deadline = None;
            return Ok(Some(Event::Open(selected)));
        }
        // One script event or at most 32 control/continuation frames per turn.
        for _ in 0..32 {
            if self.frames.end.is_some() {
                break;
            }
            let (n, event) = self.frames.receive(&self.input[self.cursor..])?;
            self.cursor += n;
            if event.is_some() || n == 0 {
                return Ok(event);
            }
        }
        Ok(None)
    }

    fn advance(&mut self, net: &mut NetworkStack) -> Result<Option<Event>, &'static str> {
        if self.deadline.is_some_and(|t| net.tcp_now >= t) {
            return Err(TIMEOUT);
        }
        if let Endpoint::Dns(q) = &mut self.endpoint {
            let Some(ip) = q.advance(net)? else {
                return Ok(None);
            };
            self.scope.destination_ip(net, ip)?;
            self.endpoint = Endpoint::Tcp(net.fetch_origin(
                ip,
                self.resource.port(),
                Some(self.resource.host()),
            )?);
            self.deadline = Some(net.tcp_now.saturating_add(IDLE_MS));
        }
        let Endpoint::Tcp(id) = self.endpoint else {
            return Err(ABSENT);
        };
        #[cfg(all(target_os = "uefi", feature = "https-egress-probe"))]
        if let Some(tunnel) = self.tunnel.as_mut() {
            if matches!(
                net.tcp_state(id),
                super::TcpState::SynSent | super::TcpState::SynReceived
            ) {
                return Ok(None);
            }
            if tunnel.poll(net, id)? {
                self.tunnel = None;
            }
            return Ok(None);
        }
        let n = self.tls.write(self.frames.pending());
        self.frames.sent(n);
        if self.frames.end.is_some() && self.frames.pending().is_empty() {
            self.tls.finish();
        }
        // Consume already authenticated data before interpreting a later TCP EOF.
        // Keep control writes moving even when many frames fit in one TLS record.
        if self.cursor == self.input.len() {
            self.input.clear();
            self.cursor = 0;
        }
        if self.cursor > 0 && self.cursor >= self.input.len() / 2 {
            self.input.drain(..self.cursor);
            self.cursor = 0;
        }
        if self.tls.available() == 0
            && (self.input.is_empty()
                || !self.frames.pending().is_empty()
                || self.frames.end.is_some()
                || self.tls.write_space() == 0)
        {
            self.tls.poll(net, id)?;
        }
        if self.frames.end.is_some() {
            if self.tls.finished() {
                return Ok(self.frames.end.take());
            }
            let mut discard = [0u8; BATCH];
            self.tls.read(&mut discard);
            return Ok(None);
        }
        if let Some(event) = self.consume()? {
            return Ok(Some(event));
        }
        if self.frames.closing && self.deadline.is_none() {
            self.deadline = Some(net.tcp_now.saturating_add(CLOSE_MS));
        }
        if self.frames.end.is_some() {
            return Ok(None);
        }
        if self.tls.available() == 0 && !self.input.is_empty() {
            self.tls.poll(net, id)?;
        }
        if self.tls.available() > 0 {
            let mut batch = [0u8; BATCH];
            let n = self.tls.read(&mut batch);
            if self.input.len() - self.cursor + n > MESSAGE_LIMIT + 10 + BATCH {
                return Err("Буфер WebSocket переполнен");
            }
            self.input.try_reserve(n).map_err(|_| INVALID)?;
            self.input.extend_from_slice(&batch[..n]);
        } else if self.tls.eof() {
            return Err("Сервер закрыл соединение без кадра WebSocket");
        }
        Ok(None)
    }
}

impl NetworkStack {
    /// Open an authenticated, credential-free socket for a secure document.
    /// Cross-origin connections require an approved public destination.
    pub fn wss_open(
        &mut self,
        url: &str,
        document: &str,
        client: BrowserClient,
        protocols: &[String],
        dns: impl Into<FetchDns>,
    ) -> Result<u64, &'static str> {
        if self.fetch.sockets.len() >= SLOTS
            || self
                .fetch
                .sockets
                .iter()
                .filter(|s| s.document == client.document)
                .count()
                >= DOCUMENT_LIMIT
        {
            return Err("Лимит соединений WebSocket");
        }
        let origin = Address::parse(document)
            .filter(Address::secure)
            .ok_or(INVALID)?;
        let (scheme, rest) = url.split_once("://").ok_or(INVALID)?;
        if !scheme.eq_ignore_ascii_case("wss")
            || url.contains('#')
            || url.len() > orbita_web::URL_LIMIT
        {
            return Err(INVALID);
        }
        let target = parse(&format!("https://{rest}"))?;
        let scope = if origin.same_origin(&target.url) {
            Scope::SameOrigin
        } else {
            Scope::Anonymous(CorsOrigin::between(&origin, &target.url).ok_or(super::scope::DENIED)?)
        };
        let tls = Box::new(TlsStream::from_http(
            self.fetch
                .https
                .client(target.url.host(), self.fetch.clock)?,
        ));
        let (upgrade, header) =
            Upgrade::request(&target.url, &origin, client, protocols, frames::random()?)?;
        #[cfg(all(target_os = "uefi", feature = "https-egress-probe"))]
        let (proxy, tunnel) = {
            let (socket, tunnel) = super::proxy::Tunnel::begin(self, &target.url)?;
            (Some(socket), tunnel)
        };
        #[cfg(not(all(target_os = "uefi", feature = "https-egress-probe")))]
        let proxy = None;
        let endpoint = if let Some(socket) = proxy {
            socket
        } else if let Some(ip) = target.address {
            scope.destination(self, ip)?;
            self.fetch_connect(ip, target.url.port())?
        } else {
            self.fetch_resolve(target.url.host(), dns.into())?
        };
        let id = self.fetch.next.wrapping_add(1).max(1);
        self.fetch.next = id;
        let timeout = if matches!(endpoint, Endpoint::Dns(_)) {
            DNS_MS
        } else {
            IDLE_MS
        };
        self.fetch.sockets.push(Connection {
            id,
            document: client.document,
            resource: target.url,
            scope,
            endpoint,
            #[cfg(all(target_os = "uefi", feature = "https-egress-probe"))]
            tunnel: Some(tunnel),
            tls,
            opening: Some(upgrade),
            frames: Frames::new(header),
            input: Vec::new(),
            cursor: 0,
            searched: 0,
            event: None,
            deadline: Some(self.tcp_now.saturating_add(timeout)),
            last_poll: self.tcp_now,
        });
        Ok(id)
    }

    /// Queue a validated application message without blocking.
    pub fn wss_send(&mut self, id: u64, message: Send<'_>) -> Result<(), &'static str> {
        let socket = self
            .fetch
            .sockets
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or(ABSENT)?;
        if socket.opening.is_some() || matches!(socket.event, Some(Err(_))) {
            return Err(ABSENT);
        }
        socket.frames.queue(message)?;
        if socket.frames.closing {
            socket.deadline = Some(self.tcp_now.saturating_add(CLOSE_MS));
        }
        Ok(())
    }

    /// Advance at most one receive batch. A close or error consumes the ticket.
    pub fn wss_poll(&mut self, id: u64) -> Result<Option<Event>, &'static str> {
        let pos = self
            .fetch
            .sockets
            .iter()
            .position(|s| s.id == id)
            .ok_or(ABSENT)?;
        let mut socket = self.fetch.sockets.swap_remove(pos);
        socket.last_poll = self.tcp_now;
        let result = match socket.event.take() {
            Some(result) => result.map(Some),
            None => socket.advance(self),
        };
        match &result {
            Ok(Some(Event::Closed(..))) => socket.release(self, true),
            Err(_) => socket.release(self, false),
            _ => self.fetch.sockets.push(socket),
        }
        result
    }

    /// Destroy the socket and reclaim its TCP or DNS state on navigation.
    pub fn wss_cancel(&mut self, id: u64) {
        if let Some(pos) = self.fetch.sockets.iter().position(|s| s.id == id) {
            self.fetch.sockets.swap_remove(pos).release(self, false);
        }
    }

    pub(super) fn service_sockets(&mut self) -> bool {
        let Some(pos) = self
            .fetch
            .sockets
            .iter()
            .enumerate()
            .filter(|(_, s)| s.event.is_none())
            .min_by_key(|(_, s)| {
                s.id.wrapping_sub(self.fetch.socket_serviced.wrapping_add(1))
            })
            .map(|(p, _)| p)
        else {
            return false;
        };
        let mut socket = self.fetch.sockets.swap_remove(pos);
        self.fetch.socket_serviced = socket.id;
        socket.event = socket.advance(self).transpose();
        let ready = socket.event.is_some();
        self.fetch.sockets.push(socket);
        ready
    }

    pub(super) fn reap_sockets(&mut self, link_reset: bool) {
        for i in (0..self.fetch.sockets.len()).rev() {
            if link_reset || self.tcp_now.saturating_sub(self.fetch.sockets[i].last_poll) >= RECLAIM
            {
                self.fetch.sockets.swap_remove(i).release(self, false);
            }
        }
    }
}
