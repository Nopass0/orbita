//! Cooperative HTTP GET client. Each poll advances at most one DNS response,
//! a single TCP write and one bounded read. The kernel drives TCP separately.
mod decode;
#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
mod secure;
use super::{Ipv4Address, NetworkStack, TcpState};
use alloc::{format, string::String, vec::Vec};
use core::net::Ipv4Addr;
use decode::Decoder;

const REQUESTS: usize = 4;
const IDLE_MS: u64 = 15_000;
const DNS_MS: u64 = 6_000;
const INVALID_URL: &str = "Некорректный адрес HTTP";
const NO_ROUTE: &str = "Нет маршрута к серверу";

/// Result of polling an HTTP GET ticket.
#[derive(Debug)]
pub enum FetchProgress {
    /// DNS, the TCP handshake or body transfer is still in progress.
    Receiving {
        /// Bytes of decoded response payload already received.
        received: usize,
        /// Content-Length if supplied and supported.
        total: Option<usize>,
    },
    /// Completed HTTP message. The ticket has been consumed.
    Complete {
        /// HTTP response status, including 4xx and 5xx.
        status: u16,
        /// Raw Content-Type value or an empty string.
        content_type: String,
        /// Body with transfer framing removed.
        body: Vec<u8>,
    },
}

#[derive(Default, Debug)]
pub(super) struct Fetches {
    next: u64,
    clock: Option<fn() -> Option<u64>>,
    jobs: Vec<Job>,
    shell: Option<(u64, Result<FetchProgress, &'static str>)>,
    tcp: Vec<usize>,
    pub(super) udp: Vec<usize>,
    closing: Vec<(usize, u64)>,
}

#[derive(Debug)]
struct Job {
    ticket: u64,
    expires: u64,
    endpoint: Endpoint,
    port: u16,
    request: Vec<u8>,
    sent: usize,
    decoder: Decoder,
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    tls: Option<alloc::boxed::Box<secure::Client>>,
}

#[derive(Debug)]
enum Endpoint {
    Dns {
        udp: usize,
        id: u16,
        question: Vec<u8>,
    },
    Tcp(usize),
}

struct Target<'a> {
    tls: bool,
    host: &'a str,
    port: u16,
    address: Option<Ipv4Address>,
    request: Vec<u8>,
}

fn parse(url: &str) -> Result<Target<'_>, &'static str> {
    if url.len() > 2048 || !url.bytes().all(|b| b.is_ascii_graphic() && b != b'\\') {
        return Err(INVALID_URL);
    }
    let (scheme, raw) = url.split_once("://").ok_or(INVALID_URL)?;
    let tls = scheme.eq_ignore_ascii_case("https");
    if !tls && !scheme.eq_ignore_ascii_case("http") {
        return Err("Поддерживаются только адреса HTTP и HTTPS");
    }
    let raw = raw.split('#').next().unwrap_or("");
    let (authority, path) = raw.split_at(raw.find(['/', '?']).unwrap_or(raw.len()));
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) => (
            host,
            port.parse::<u16>()
                .ok()
                .filter(|n| *n != 0)
                .ok_or(INVALID_URL)?,
        ),
        Some(_) => return Err(INVALID_URL),
        None => (authority, if tls { 443 } else { 80 }),
    };
    let address = if host.eq_ignore_ascii_case("localhost") {
        Some(Ipv4Address::LOCALHOST)
    } else if let Ok(ip) = host.parse::<Ipv4Addr>() {
        Some(Ipv4Address(ip.octets()))
    } else {
        if host.len() > crate::dns::MAX_HOST
            || host.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            || host.split('.').any(|label| {
                label.is_empty()
                    || label.len() > 63
                    || label.starts_with('-')
                    || label.ends_with('-')
                    || !label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        {
            return Err(INVALID_URL);
        }
        None
    };
    let slash = if path.starts_with('/') { "" } else { "/" };
    let request = format!("GET {slash}{path} HTTP/1.1\r\nHost: {authority}\r\nUser-Agent: Orbita/0.1\r\nAccept: */*\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n").into_bytes();
    Ok(Target {
        tls,
        host,
        port,
        address,
        request,
    })
}

/// Move the new endpoint to an unused slot owned by the client, if available.
/// No public socket ids are ever reused or renumbered.
fn reserve<T>(items: &mut Vec<T>, ids: &mut Vec<usize>, free: Option<usize>) -> usize {
    if let Some(id) = free {
        items[id] = items.pop().unwrap();
        id
    } else {
        let id = items.len() - 1;
        ids.push(id);
        id
    }
}

impl NetworkStack {
    /// Returns true for private kernel HTTP endpoints, including idle slots.
    pub fn http_owns_tcp(&self, id: usize) -> bool {
        self.http.owns(id) || self.fetch.tcp.contains(&id)
    }

    /// Returns true for DNS endpoints reserved by the HTTP client.
    pub fn http_owns_udp(&self, id: usize) -> bool {
        self.fetch.udp.contains(&id)
    }

    fn fetch_connect(&mut self, address: Ipv4Address, port: u16) -> Result<Endpoint, &'static str> {
        if address == Ipv4Address::ZERO || address.is_multicast() || address.is_broadcast() {
            return Err(INVALID_URL);
        }
        let free = self.fetch.tcp.iter().copied().find(|id| {
            self.tcp_state(*id) == TcpState::Closed
                && !self
                    .fetch
                    .jobs
                    .iter()
                    .any(|j| matches!(j.endpoint, Endpoint::Tcp(sock) if sock == *id))
                && !self.fetch.closing.iter().any(|(sock, _)| *sock == *id)
        });
        if self.fetch.tcp.len() >= 32 && free.is_none() {
            return Err("Ожидание закрытия соединений HTTP");
        }
        self.tcp_connect(address, port).ok_or(NO_ROUTE)?;
        let id = reserve(&mut self.tcp, &mut self.fetch.tcp, free);
        self.tcp_nodelay(id, true);
        Ok(Endpoint::Tcp(id))
    }

    fn fetch_resolve(
        &mut self,
        host: &str,
        dns: Option<(Ipv4Address, u16)>,
    ) -> Result<Endpoint, &'static str> {
        let (ip, port) = dns
            .or_else(|| {
                self.interfaces
                    .iter()
                    .filter(|i| i.up)
                    .find_map(|i| i.ipv4_dns.or(i.gateway))
                    .map(|ip| (ip, 53))
            })
            .ok_or("Нет DNS-сервера")?;
        let local = self.route(ip).ok_or(NO_ROUTE)?.0.address;
        let id = (self.fetch.next ^ self.tcp_now.rotate_left(7)) as u16;
        let mut packet = [0; 512];
        let n = crate::dns::build_query(id, host, &mut packet).ok_or(INVALID_URL)?;
        let source = 49152 + id % 16384;
        let _ = (0..32)
            .find_map(|offset| self.udp_bind(local, 49152 + source.wrapping_add(offset) % 16384))
            .ok_or("Нет свободного порта DNS")?;
        let free = self
            .fetch
            .udp
            .iter()
            .copied()
            .find(|id| !self.udp[*id].open);
        let udp = reserve(&mut self.udp, &mut self.fetch.udp, free);
        if !self.udp_connect(udp, ip, port) || !self.udp_send_to(udp, ip, port, &packet[..n]) {
            self.udp_close(udp);
            return Err("Ошибка отправки запроса DNS");
        }
        // Match the encoded QNAME, QTYPE and QCLASS, excluding the EDNS OPT RR.
        Ok(Endpoint::Dns {
            udp,
            id,
            question: packet[12..12 + host.len() + 6].to_vec(),
        })
    }

    /// Supply wall-clock time as Unix seconds in UTC. If the clock is
    /// absent or unavailable an HTTPS request fails before opening a socket.
    pub fn set_fetch_clock(&mut self, clock: fn() -> Option<u64>) {
        self.fetch.clock = Some(clock);
    }

    /// Start an HTTP or HTTPS GET. An optional IPv4 DNS server takes precedence
    /// over the DHCP option 6 address. Numeric addresses bypass DNS.
    pub fn fetch_start(
        &mut self,
        url: &str,
        dns: Option<(Ipv4Address, u16)>,
    ) -> Result<u64, &'static str> {
        if self.fetch.jobs.len() >= REQUESTS {
            return Err("Одновременно доступны четыре загрузки");
        }
        let target = parse(url)?;
        #[cfg(all(target_os = "uefi", not(target_feature = "sse2")))]
        if target.tls {
            return Err("Для HTTPS выберите сборку Orbita с SSE2");
        }
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        let tls = if target.tls {
            Some(alloc::boxed::Box::new(secure::Client::start(
                target.host,
                self.fetch.clock,
            )?))
        } else {
            None
        };
        self.fetch.next = self.fetch.next.wrapping_add(1).max(1);
        let ticket = self.fetch.next;
        let endpoint = if let Some(address) = target.address {
            self.fetch_connect(address, target.port)?
        } else {
            self.fetch_resolve(target.host, dns)?
        };
        let expires = self.tcp_now.saturating_add(if target.address.is_some() {
            IDLE_MS
        } else {
            DNS_MS
        });
        self.fetch.jobs.push(Job {
            ticket,
            expires,
            endpoint,
            port: target.port,
            request: target.request,
            sent: 0,
            decoder: Decoder::default(),
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            tls,
        });
        Ok(ticket)
    }

    fn advance(&mut self, job: &mut Job) -> Result<bool, &'static str> {
        if self.tcp_now >= job.expires {
            return Err(match job.endpoint {
                Endpoint::Dns { .. } => "Истекло время ожидания DNS",
                Endpoint::Tcp(_) => "Истекло время ожидания HTTP",
            });
        }
        if let Endpoint::Dns {
            udp,
            id,
            ref question,
        } = job.endpoint
        {
            let mut data = [0; 1472];
            let Some((n, _, _)) = self.udp_recv(udp, &mut data) else {
                return Ok(false);
            };
            let reply = &data[..n];
            if n < 12
                || reply[..2] != id.to_be_bytes()
                || reply[4..6] != [0, 1]
                || !reply[12..].starts_with(question)
                || reply[2] & 0x80 == 0
            {
                return Ok(false);
            }
            if reply[2] & 0x02 != 0 {
                return Err("Ответ DNS обрезан");
            }
            let addr = crate::dns::parse_response(id, reply).ok_or("DNS не вернул адрес IPv4")?;
            self.udp_close(udp);
            job.endpoint = self.fetch_connect(addr, job.port)?;
            job.expires = self.tcp_now.saturating_add(IDLE_MS);
        }
        let Endpoint::Tcp(id) = job.endpoint else {
            return Ok(false);
        };
        match self.tcp_state(id) {
            TcpState::SynSent | TcpState::SynReceived => return Ok(false),
            TcpState::Established | TcpState::CloseWait => {}
            _ => return Err("Сервер закрыл соединение TCP"),
        }
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        if let Some(tls) = job.tls.as_mut() {
            return match tls.advance(&job.request, &mut job.decoder)? {
                secure::Step::Send => {
                    let n = tls
                        .pending()
                        .len()
                        .min(crate::tcp_flow::MSS)
                        .min(self.tcp_send_space(id));
                    if n > 0 && self.tcp_send(id, &tls.pending()[..n]) {
                        tls.sent(n);
                        job.expires = self.tcp_now.saturating_add(IDLE_MS);
                    }
                    Ok(false)
                }
                secure::Step::Receive => {
                    let mut buf = [0; 4096];
                    let n = self.tcp_read(id, &mut buf);
                    if n > 0 {
                        tls.receive(&buf[..n])?;
                        job.expires = self.tcp_now.saturating_add(IDLE_MS);
                    } else if self.tcp_eof(id) == Some(true) {
                        return Err("Соединение HTTPS оборвалось до конца ответа");
                    }
                    Ok(false)
                }
                secure::Step::Yield => Ok(false),
                secure::Step::Complete => Ok(true),
            };
        }
        if job.sent < job.request.len() {
            let size = (job.request.len() - job.sent)
                .min(crate::tcp_flow::MSS)
                .min(self.tcp_send_space(id));
            if size > 0 && self.tcp_send(id, &job.request[job.sent..job.sent + size]) {
                job.sent += size;
                job.expires = self.tcp_now.saturating_add(IDLE_MS);
            }
            if job.sent < job.request.len() {
                return Ok(false);
            }
        }
        let mut buf = [0; 4096];
        let n = self.tcp_read(id, &mut buf);
        if n > 0 {
            job.expires = self.tcp_now.saturating_add(IDLE_MS);
        }
        job.decoder.feed(&buf[..n], self.tcp_eof(id) == Some(true))
    }

    /// Advance one ticket. Success and failure both consume the ticket.
    pub fn fetch_poll(&mut self, ticket: u64) -> Result<FetchProgress, &'static str> {
        if self
            .fetch
            .shell
            .as_ref()
            .is_some_and(|(id, _)| *id == ticket)
        {
            return Err("Загрузка не найдена");
        }
        let pos = self
            .fetch
            .jobs
            .iter()
            .position(|j| j.ticket == ticket)
            .ok_or("Загрузка не найдена")?;
        let mut job = self.fetch.jobs.swap_remove(pos);
        match self.advance(&mut job) {
            Ok(false) => {
                let progress = FetchProgress::Receiving {
                    received: job.decoder.body.len(),
                    total: job.decoder.total,
                };
                self.fetch.jobs.push(job);
                Ok(progress)
            }
            Ok(true) => {
                if let Endpoint::Tcp(id) = job.endpoint {
                    self.tcp_release(id);
                    self.fetch
                        .closing
                        .push((id, self.tcp_now.saturating_add(IDLE_MS)));
                }
                Ok(FetchProgress::Complete {
                    status: job.decoder.status,
                    content_type: job.decoder.content_type,
                    body: job.decoder.body,
                })
            }
            Err(error) => {
                self.cancel_job(job);
                Err(error)
            }
        }
    }

    fn cancel_job(&mut self, job: Job) {
        match job.endpoint {
            Endpoint::Dns { udp, .. } => {
                self.udp_close(udp);
            }
            Endpoint::Tcp(id) => {
                self.tcp_abort(id);
            }
        }
    }

    /// Cancel DNS or TCP and release any partial response. Idempotent.
    pub fn fetch_cancel(&mut self, ticket: u64) {
        if self
            .fetch
            .shell
            .as_ref()
            .is_some_and(|(id, _)| *id == ticket)
        {
            return;
        }
        if let Some(pos) = self.fetch.jobs.iter().position(|j| j.ticket == ticket) {
            let job = self.fetch.jobs.swap_remove(pos);
            self.cancel_job(job);
        }
    }

    /// Start the machine's single shell download. The shell never sees or
    /// supplies a numeric ticket and cannot inspect other applications' data.
    pub fn shell_fetch_start(
        &mut self,
        url: &str,
        dns: Option<(Ipv4Address, u16)>,
    ) -> Result<(), &'static str> {
        // Preserve active work and completed files until saved or cancelled.
        // A terminal error has no payload and can be retried immediately.
        if matches!(self.fetch.shell, Some((_, Ok(_)))) {
            return Err("Уже есть загрузка. Выполните fetch save или fetch cancel");
        }
        let ticket = self.fetch_start(url, dns)?;
        self.fetch.shell = Some((
            ticket,
            Ok(FetchProgress::Receiving {
                received: 0,
                total: None,
            }),
        ));
        Ok(())
    }

    /// Borrow the latest progress or retained response until explicitly cleared.
    pub fn shell_fetch_status(&self) -> Option<Result<&FetchProgress, &'static str>> {
        self.fetch
            .shell
            .as_ref()
            .map(|(_, state)| state.as_ref().map_err(|e| *e))
    }

    /// Drop the shell result or cancel a pending request, leaving GUI jobs alone.
    pub fn shell_fetch_clear(&mut self) -> bool {
        let Some((ticket, _)) = self.fetch.shell.take() else {
            return false;
        };
        self.fetch_cancel(ticket);
        true
    }

    pub(super) fn reap_fetches(&mut self) {
        if matches!(
            self.fetch.shell,
            Some((_, Ok(FetchProgress::Receiving { .. })))
        ) && let Some((ticket, _)) = self.fetch.shell.take()
        {
            self.fetch.shell = Some((ticket, self.fetch_poll(ticket)));
        }
        // Protect the finite queue even if an owning window disappears.
        while let Some(pos) = self
            .fetch
            .jobs
            .iter()
            .position(|j| self.tcp_now >= j.expires.saturating_add(60_000))
        {
            let job = self.fetch.jobs.swap_remove(pos);
            self.cancel_job(job);
        }
        let mut closing = core::mem::take(&mut self.fetch.closing);
        closing.retain(|&(id, expiry)| {
            if matches!(self.tcp_state(id), TcpState::Closed | TcpState::TimeWait) {
                return false;
            }
            if self.tcp_now >= expiry {
                self.tcp_abort(id);
                return false;
            }
            true
        });
        self.fetch.closing = closing;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn drive(net: &mut NetworkStack, ticket: u64) -> (u16, String, Vec<u8>) {
        let mut previous = 0;
        for _ in 0..300 {
            net.tcp_pump();
            net.tcp_tick(net.tcp_now + 1);
            match net.fetch_poll(ticket).unwrap() {
                FetchProgress::Receiving { received, total } => {
                    assert!(received >= previous);
                    assert!(total.is_none_or(|len| received <= len));
                    previous = received;
                }
                FetchProgress::Complete {
                    status,
                    content_type,
                    body,
                } => {
                    assert!(net.fetch_poll(ticket).is_err());
                    net.tcp_pump();
                    net.tcp_tick(net.tcp_now + 1);
                    return (status, content_type, body);
                }
            }
        }
        panic!("request never completed")
    }

    #[test]
    fn shell_and_window_tickets_are_independent() {
        let mut net = NetworkStack::new();
        net.http_start(8080, false).unwrap();
        let url = "http://localhost:8080/";
        let browser = net.fetch_start(url, None).unwrap();
        net.shell_fetch_start(url, None).unwrap();
        assert!(net.shell_fetch_start(url, None).is_err());
        let private = net.fetch.shell.as_ref().unwrap().0;
        net.fetch_cancel(private);
        assert!(net.fetch_poll(private).is_err());
        assert_eq!(drive(&mut net, browser).2, b"Orbita OS\n");
        for _ in 0..5 {
            net.tcp_pump();
            net.tcp_tick(net.tcp_now + 1);
        }
        let Some(Ok(FetchProgress::Complete { body, .. })) = net.shell_fetch_status() else {
            panic!()
        };
        assert_eq!(body, b"Orbita OS\n");
        assert!(net.shell_fetch_start(url, None).is_err());
        net.shell_fetch_clear();
        let browser = net.fetch_start(url, None).unwrap();
        net.shell_fetch_start(url, None).unwrap();
        assert!(net.shell_fetch_clear());
        assert!(!net.shell_fetch_clear());
        assert_eq!(drive(&mut net, browser).2, b"Orbita OS\n");
    }

    #[test]
    fn shell_can_retry_after_a_timeout_without_discarding_other_jobs() {
        let mut net = NetworkStack::new();
        let url = "http://localhost:8080/";
        net.shell_fetch_start(url, None).unwrap();
        net.tcp_tick(net.tcp_now + IDLE_MS + 1);
        assert!(matches!(net.shell_fetch_status(), Some(Err(_))));
        net.http_start(8080, false).unwrap();
        net.shell_fetch_start(url, None).unwrap();
        assert!(matches!(
            net.shell_fetch_status(),
            Some(Ok(FetchProgress::Receiving { .. }))
        ));
    }

    #[test]
    fn validates_authority_removes_fragment_and_never_falls_back_to_http() {
        let t = parse("http://127.0.0.1:8000?x=a#b").unwrap();
        assert_eq!(t.address, Some(Ipv4Address::LOCALHOST));
        assert_eq!(t.port, 8000);
        assert!(
            t.request
                .starts_with(b"GET /?x=a HTTP/1.1\r\nHost: 127.0.0.1:8000\r\n")
        );
        let secure = parse("HTTPS://example.org").unwrap();
        assert_eq!(secure.port, 443);
        assert!(secure.tls);
        let mut stack = NetworkStack::new();
        assert!(
            stack
                .fetch_start("https://127.0.0.1", None)
                .unwrap_err()
                .contains("UTC")
        );
        assert!(stack.fetch.jobs.is_empty());
        for url in [
            "https://username@localhost",
            "file:///etc/orbita.conf",
            "http://u:p@host",
            "http://",
            "http://1.2.3.999",
            "http://x:65536",
            "http://x:0",
            "http://x/a b",
            "http://x/\r\nX:bad",
        ] {
            assert!(parse(url).is_err(), "{url}");
        }
    }

    #[test]
    fn repeated_get_reuses_private_tcp_and_returns_exact_snapshot() {
        let mut net = NetworkStack::new();
        net.http_start(8080, false).unwrap();
        let page = vec![b'%'; 65536];
        net.http_publish(&page, true).unwrap();
        let ticket = net.fetch_start("http://127.0.0.1:8080/", None).unwrap();
        let (code, mime, body) = drive(&mut net, ticket);
        assert_eq!(code, 200);
        assert!(mime.starts_with("text/html"));
        assert_eq!(body, page);
        for _ in 0..100 {
            let ticket = net
                .fetch_start("http://localhost:8080/health", None)
                .unwrap();
            assert_eq!(drive(&mut net, ticket).2, b"ok\n");
            net.tcp_tick(net.tcp_now + 60_001);
        }
        assert_eq!(net.http_status().unwrap().responses, 101);
        assert_eq!(net.fetch.tcp.len(), 1);
        assert!(net.tcp.len() <= 4); // listener, client, two TIME_WAIT slots
        assert!((0..net.tcp.len()).all(|id| net.http_owns_tcp(id)));
    }

    #[test]
    fn limits_timeout_cancellation_and_stale_ticket_are_independent() {
        let mut net = NetworkStack::new();
        let tickets: Vec<_> = (0..4)
            .map(|_| net.fetch_start("http://localhost:8080/", None).unwrap())
            .collect();
        assert!(net.fetch_start("http://localhost:8080/", None).is_err());
        net.fetch_cancel(tickets[1]);
        net.fetch_cancel(tickets[1]);
        let next = net.fetch_start("http://localhost:8080/", None).unwrap();
        assert_ne!(tickets[1], next);
        assert!(net.fetch_poll(tickets[1]).is_err());
        net.tcp_tick(IDLE_MS + 1);
        assert!(net.fetch_poll(next).is_err());
        net.tcp_tick(IDLE_MS + 60_001);
        assert!(net.fetch.jobs.is_empty());
        assert!(net.tcp.iter().all(|ep| ep.cb.state == TcpState::Closed));
    }

    #[test]
    fn server_stop_then_rebind_does_not_reassign_an_uncollected_ticket() {
        let mut net = NetworkStack::new();
        net.http_start(8080, false).unwrap();
        let first = net.fetch_start("http://localhost:8080/", None).unwrap();
        net.tcp_pump();
        net.http_stop();
        net.tcp_pump();
        net.http_start(8080, false).unwrap();
        let second = net
            .fetch_start("http://localhost:8080/health", None)
            .unwrap();
        assert!(net.fetch_poll(first).is_err());
        assert_eq!(drive(&mut net, second).2, b"ok\n");
    }

    #[test]
    fn udp_question_then_http_without_synchronous_wait_or_leaked_endpoint() {
        let mut net = NetworkStack::new();
        net.http_start(8080, false).unwrap();
        let dns = net.udp_bind(Ipv4Address::LOCALHOST, 5300).unwrap();
        assert!(!net.http_owns_udp(dns));
        for _ in 0..3 {
            let ticket = net
                .fetch_start(
                    "http://orbita.test:8080/health",
                    Some((Ipv4Address::LOCALHOST, 5300)),
                )
                .unwrap();
            net.tcp_pump();
            let mut query = [0; 512];
            let (_, source, port) = net.udp_recv(dns, &mut query).unwrap();
            let mut reply = query[..29].to_vec();
            reply[2..4].copy_from_slice(&[0x81, 0x80]);
            reply[6..8].copy_from_slice(&[0, 1]);
            reply[10..12].fill(0);
            reply.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 10, 0, 4, 127, 0, 0, 1]);
            let mut bad = reply.clone();
            bad[13] = b'x';
            assert!(net.udp_send_to(dns, source, port, &bad));
            assert!(net.udp_send_to(dns, source, port, &reply));
            assert_eq!(drive(&mut net, ticket).2, b"ok\n");
        }
        assert_eq!(net.udp.len(), 2);
        assert!(net.http_owns_udp(1));
        assert!(!net.udp[1].open);
    }
}
