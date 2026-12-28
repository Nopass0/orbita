//! One explicitly published document. Parsing never accesses the filesystem,
//! invokes a process or evaluates a URL as code. All progress is made by
//! NetworkStack::tcp_tick, with a fixed work budget per connection.
use super::{InterfaceKind, Ipv4Address, NetworkStack, TcpEndpoint, TcpState};
use alloc::{format, sync::Arc, vec::Vec};

/// Maximum size of a document published by the built-in HTTP service.
pub const MAX_HTTP_DOCUMENT: usize = 64 * 1024;
const HEADER_LIMIT: usize = 4096;
const REQUEST_MS: u64 = 10_000;
const IDLE_MS: u64 = 15_000;
const MAX_ACTIVE: usize = 16;
const MAX_SLOTS: usize = 256; // includes TIME_WAIT
const WELCOME: &[u8] = b"Orbita OS\n";

/// Snapshot of the native service since the last start.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HttpStatus {
    /// Bound interface address.
    pub address: Ipv4Address,
    /// Listening TCP port.
    pub port: u16,
    /// Pending handshakes, requests and responses.
    pub active: usize,
    /// Responses handed to TCP, including error responses.
    pub responses: u64,
    /// Expired handshakes and stalled exchanges.
    pub timeouts: u64,
    /// Length of the current home document, excluding headers.
    pub document_bytes: usize,
}

#[derive(Debug, Clone)]
struct Reply {
    bytes: Arc<[u8]>,
    headers: usize,
}

impl Reply {
    fn new(status: &str, body: &[u8], html: bool) -> Self {
        let mime = if html { "text/html" } else { "text/plain" };
        let allow = if status.starts_with("405") {
            "Allow: GET, HEAD\r\n"
        } else {
            ""
        };
        let mut wire = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {mime}; charset=utf-8\r\nContent-Length: {}\r\n{allow}Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
            body.len()
        ).into_bytes();
        let headers = wire.len();
        wire.extend_from_slice(body);
        Self {
            bytes: wire.into(),
            headers,
        }
    }

    fn error(status: &str) -> Self {
        Self::new(status, status.as_bytes(), false)
    }

    fn send(&self, head: bool) -> Phase {
        Phase::Sending {
            bytes: self.bytes.clone(),
            end: if head { self.headers } else { self.bytes.len() },
            sent: 0,
        }
    }
}

#[derive(Debug)]
enum Phase {
    Reading {
        checked: usize,
    },
    Sending {
        bytes: Arc<[u8]>,
        sent: usize,
        end: usize,
    },
    Closing,
}

#[derive(Debug)]
struct Client {
    id: usize,
    expires: u64,
    phase: Phase,
}

#[derive(Default, Debug)]
pub(super) struct Service {
    listener: Option<usize>,
    // Only service-owned ids are recycled, never public application sockets.
    slots: Vec<usize>,
    clients: Vec<Client>,
    document: Option<Reply>,
    responses: u64,
    timeouts: u64,
}

impl Service {
    pub(super) fn owns(&self, id: usize) -> bool {
        self.listener == Some(id) || self.slots.contains(&id)
    }

    pub(super) fn listening_on(&self, id: usize) -> bool {
        self.document.is_some() && self.listener == Some(id)
    }

    // Reserve capacity on the initial SYN, before the TCP endpoint is added.
    pub(super) fn admit(
        &mut self,
        tcp: &mut Vec<TcpEndpoint>,
        child: TcpEndpoint,
        now: u64,
    ) -> Option<usize> {
        if self.clients.len() >= MAX_ACTIVE {
            return None;
        }
        let free = self.slots.iter().copied().find(|id| {
            tcp[*id].cb.state == TcpState::Closed && !self.clients.iter().any(|c| c.id == *id)
        });
        let id = if let Some(id) = free {
            tcp[id] = child;
            id
        } else {
            if self.slots.len() >= MAX_SLOTS {
                return None;
            }
            self.slots.push(tcp.len());
            tcp.push(child);
            tcp.len() - 1
        };
        self.clients.push(Client {
            id,
            expires: now.saturating_add(REQUEST_MS),
            phase: Phase::Reading { checked: 0 },
        });
        Some(id)
    }

    pub(super) fn deadline(&self) -> Option<u64> {
        self.clients.iter().map(|c| c.expires).min()
    }
}

impl NetworkStack {
    /// Start one HTTP/1.x service on loopback, or explicitly on an active
    /// Ethernet interface. No fallback to another address or occupied port.
    pub fn http_start(&mut self, port: u16, lan: bool) -> Result<(), &'static str> {
        if self.http.document.is_some() {
            return Err("already running");
        }
        if port == 0 {
            return Err("invalid port");
        }
        let kind = if lan {
            InterfaceKind::Ethernet
        } else {
            InterfaceKind::Loopback
        };
        let address = self
            .interfaces
            .iter()
            .find(|i| i.kind == kind && i.up && i.address != Ipv4Address::ZERO)
            .ok_or("interface unavailable")?
            .address;
        let new = self.tcp_listen_at(address, port).ok_or("address in use")?;
        let listener = if let Some(id) = self.http.listener {
            // tcp_listen_at appends a fresh listener. Reuse our private slot.
            self.tcp[id] = self.tcp.pop().unwrap();
            id
        } else {
            self.http.listener = Some(new);
            new
        };
        self.tcp_receive_limit(listener, HEADER_LIMIT as u16);
        self.tcp_nodelay(listener, true);
        self.http.responses = 0;
        self.http.timeouts = 0;
        self.http.document = Some(Reply::new("200 OK", WELCOME, false));
        Ok(())
    }

    /// Atomically replace the home document. In-flight requests retain their
    /// original bytes through an Arc. The service holds no guest file handles.
    pub fn http_publish(&mut self, bytes: &[u8], html: bool) -> Result<(), &'static str> {
        let document = self.http.document.as_mut().ok_or("not running")?;
        if bytes.len() > MAX_HTTP_DOCUMENT {
            return Err("document too large");
        }
        *document = Reply::new("200 OK", bytes, html);
        Ok(())
    }

    /// Current address and counters, or None when the listener is stopped.
    pub fn http_status(&self) -> Option<HttpStatus> {
        let document = self.http.document.as_ref()?;
        let (address, port) = self.tcp_local(self.http.listener?)?;
        Some(HttpStatus {
            address,
            port,
            active: self.http.clients.len(),
            responses: self.http.responses,
            timeouts: self.http.timeouts,
            document_bytes: document.bytes.len() - document.headers,
        })
    }

    /// Stop accepting requests and immediately abort outstanding exchanges.
    /// Discard the published document so a subsequent bind starts cleanly.
    pub fn http_stop(&mut self) -> bool {
        if self.http.document.take().is_none() {
            return false;
        }
        while let Some(client) = self.http.clients.pop() {
            self.tcp_abort(client.id);
        }
        if let Some(listener) = self.http.listener {
            self.tcp_release(listener);
        }
        true
    }

    pub(super) fn http_tick(&mut self) {
        let Some(listener) = self.http.listener else {
            return;
        };
        if self.http.document.is_none() {
            return;
        }
        if self.tcp_state(listener) != TcpState::Listen
            || !self
                .interfaces
                .iter()
                .any(|i| i.up && i.address == self.tcp[listener].local_ip)
        {
            self.http_stop();
            return;
        }
        // The service slots are reserved at SYN. Detach established sockets
        // from the ordinary accept queue so that only the service owns them.
        while self.tcp_accept(listener).is_some() {}
        let mut clients = core::mem::take(&mut self.http.clients);
        clients.retain_mut(|c| {
            match self.tcp_state(c.id) {
                TcpState::TimeWait | TcpState::Closed => return false,
                _ if self.tcp_now >= c.expires => {
                    self.tcp_abort(c.id);
                    self.http.timeouts = self.http.timeouts.saturating_add(1);
                    return false;
                }
                TcpState::Established | TcpState::CloseWait => {}
                _ => return true,
            }
            if let Phase::Reading { checked } = &mut c.phase {
                let request = self.tcp[c.id].rx.make_contiguous();
                let old = (*checked).min(request.len());
                *checked = request.len();
                if old != request.len()
                    && let Some(pos) = request[old.saturating_sub(3)..]
                        .windows(4)
                        .position(|w| w == b"\r\n\r\n")
                {
                    let end = old.saturating_sub(3) + pos;
                    let home = self.http.document.as_ref().unwrap();
                    c.phase = response(&request[..end], home);
                } else if request.len() >= HEADER_LIMIT {
                    c.phase = Reply::error("431 Request Header Fields Too Large").send(false);
                } else if self.tcp_state(c.id) == TcpState::CloseWait {
                    c.phase = Reply::error("400 Bad Request").send(false);
                } else {
                    return true;
                }
                self.tcp_shutdown(c.id, true, false);
                c.expires = self.tcp_now.saturating_add(IDLE_MS);
            }
            if let Phase::Sending { bytes, sent, end } = &mut c.phase {
                // At most one segment per client per tick. Advance only when
                // the TCP stack actually accepted the bytes.
                let size = (*end - *sent)
                    .min(crate::tcp_flow::MSS)
                    .min(self.tcp_send_space(c.id));
                if size != 0 && self.tcp_send(c.id, &bytes[*sent..*sent + size]) {
                    *sent += size;
                    c.expires = self.tcp_now.saturating_add(IDLE_MS);
                }
                if *sent == *end && self.tcp_close(c.id) {
                    c.phase = Phase::Closing;
                    self.http.responses = self.http.responses.saturating_add(1);
                }
            }
            true
        });
        self.http.clients = clients;
    }
}

// One request per connection. Never reflect user input or open filesystem
// paths derived from HTTP. Reject unsupported framing instead of parsing a body.
fn response(input: &[u8], home: &Reply) -> Phase {
    let bad = || Reply::error("400 Bad Request").send(false);
    let Ok(text) = core::str::from_utf8(input) else {
        return bad();
    };
    let mut lines = text.split("\r\n");
    let mut request = lines.next().unwrap_or("").split(' ');
    let (Some(method), Some(path), Some(version), None) = (
        request.next(),
        request.next(),
        request.next(),
        request.next(),
    ) else {
        return bad();
    };
    if !matches!(version, "HTTP/1.0" | "HTTP/1.1")
        || !path.starts_with('/')
        || !path.bytes().all(|b| b.is_ascii_graphic())
        || method.is_empty()
        || !method.bytes().all(|b| b.is_ascii_uppercase())
    {
        return bad();
    }
    let mut host = false;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            return bad();
        };
        if name.is_empty()
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || value.bytes().any(|b| b.is_ascii_control() && b != b'\t')
            || name.eq_ignore_ascii_case("Transfer-Encoding")
            || (name.eq_ignore_ascii_case("Content-Length") && value.trim() != "0")
        {
            return bad();
        }
        if name.eq_ignore_ascii_case("Host") {
            if host || value.trim().is_empty() {
                return bad();
            }
            host = true;
        }
    }
    if version == "HTTP/1.1" && !host {
        return bad();
    }
    if !matches!(method, "GET" | "HEAD") {
        return Reply::error("405 Method Not Allowed").send(false);
    }
    let head = method == "HEAD";
    match path.split('?').next() {
        Some("/") => home.send(head),
        Some("/health") => Reply::new("200 OK", b"ok\n", false).send(head),
        _ => Reply::error("404 Not Found").send(head),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn server() -> NetworkStack {
        let mut s = NetworkStack::new();
        s.http_start(8080, false).unwrap();
        s
    }

    fn client(s: &mut NetworkStack) -> usize {
        let peer = s.tcp_connect(Ipv4Address::LOCALHOST, 8080).unwrap();
        s.tcp_pump();
        peer
    }

    fn reply(s: &mut NetworkStack, peer: usize) -> Vec<u8> {
        let mut data = Vec::new();
        for _ in 0..200 {
            s.tcp_pump();
            s.tcp_tick(s.tcp_now + 1);
            s.tcp_pump();
            data.extend(s.tcp_take_rx(peer));
            if s.tcp_eof(peer) == Some(true) {
                s.tcp_release(peer);
                s.tcp_pump();
                s.tcp_tick(s.tcp_now + 1);
                return data;
            }
        }
        panic!("missing response");
    }

    #[test]
    fn split_header_half_close_and_health() {
        let mut s = server();
        let peer = client(&mut s);
        for part in [
            b"GET /health HTTP/1.1\r\nHost: localhost\r".as_slice(),
            b"\n\r",
        ] {
            assert!(s.tcp_send(peer, part));
            s.tcp_pump();
            s.tcp_tick(1);
            assert!(s.tcp_take_rx(peer).is_empty());
        }
        assert!(s.tcp_send(peer, b"\n"));
        assert!(s.tcp_shutdown(peer, false, true));
        assert!(reply(&mut s, peer).ends_with(b"\r\n\r\nok\n"));
        assert_eq!(s.http_status().unwrap().responses, 1);
    }

    #[test]
    fn publish_is_atomic_and_slow_reader_does_not_block_head() {
        let mut s = server();
        let doc = vec![b'a'; MAX_HTTP_DOCUMENT];
        s.http_publish(&doc, true).unwrap();
        let slow = client(&mut s);
        assert!(s.tcp_receive_limit(slow, 512));
        assert!(s.tcp_send(slow, b"GET / HTTP/1.0\r\n\r\n"));
        s.tcp_pump();
        s.tcp_tick(1);
        s.tcp_pump();
        s.http_publish(b"new", false).unwrap();
        assert!(
            s.http_publish(&vec![0; MAX_HTTP_DOCUMENT + 1], false)
                .is_err()
        );
        let fast = client(&mut s);
        assert!(s.tcp_send(fast, b"HEAD / HTTP/1.0\r\n\r\n"));
        let head = reply(&mut s, fast);
        assert!(head.ends_with(b"\r\n\r\n"));
        assert!(
            core::str::from_utf8(&head)
                .unwrap()
                .contains("Content-Length: 3\r\n")
        );
        let original = reply(&mut s, slow);
        assert!(original.ends_with(&doc));
        assert!(original.starts_with(b"HTTP/1.1 200 OK\r\nContent-Type: text/html"));
    }

    #[test]
    fn reject_bad_framing_unknown_routes_and_overflow() {
        let mut s = server();
        for (request, status) in [
            ("POST / HTTP/1.0", "405"),
            ("GET /etc/orbita.conf HTTP/1.0", "404"),
            ("GET / HTTP/1.1", "400"),
            ("GET / HTTP/1.1\r\nHost: a\r\nHost: b", "400"),
            ("GET / HTTP/1.0\r\nTransfer-Encoding: chunked", "400"),
        ] {
            let peer = client(&mut s);
            assert!(s.tcp_send(peer, format!("{request}\r\n\r\n").as_bytes()));
            assert!(reply(&mut s, peer).starts_with(format!("HTTP/1.1 {status}").as_bytes()));
        }
        let peer = client(&mut s);
        for _ in 0..HEADER_LIMIT / 512 {
            assert!(s.tcp_send(peer, &[b'a'; 512]));
            s.tcp_pump();
        }
        assert!(reply(&mut s, peer).starts_with(b"HTTP/1.1 431"));
    }

    #[test]
    fn capacity_timeouts_and_private_slot_reuse() {
        let mut s = server();
        for _ in 0..=MAX_ACTIVE {
            client(&mut s);
        }
        assert_eq!(s.http_status().unwrap().active, MAX_ACTIVE);
        s.tcp_tick(REQUEST_MS);
        assert_eq!(s.http_status().unwrap().timeouts, MAX_ACTIVE as u64);
        assert_eq!(s.http_status().unwrap().active, 0);
        let count = s.tcp.len();
        let peer = client(&mut s);
        assert_eq!(s.tcp.len(), count + 1); // new public client, recycled service endpoint
        assert!(s.http_stop());
        s.tcp_pump();
        assert_eq!(s.tcp_state(peer), TcpState::Closed);
        assert!(!s.http_stop());
        assert!(s.http_start(8080, true).is_err());
        s.http_start(8080, false).unwrap();
        assert_eq!(s.tcp.len(), count + 1);
        assert_eq!(s.http_status().unwrap().timeouts, 0);
    }

    #[test]
    fn loopback_service_is_not_exposed_on_ethernet() {
        let mut s = server();
        s.tcp_connect(Ipv4Address::LOCALHOST, 8080).unwrap();
        let wire = s.loopback_rx.pop().unwrap();
        s.receive(&wire);
        assert_eq!(s.http_status().unwrap().active, 0);
        s.http_stop();
        let listener = s.tcp_listen(8080);
        assert!(s.http_start(8080, false).is_err());
        assert_eq!(s.tcp_state(listener), TcpState::Listen);
        assert!(s.http_start(0, false).is_err());
    }
}
