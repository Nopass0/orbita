//! Cooperative HTTP client. Each poll advances at most one DNS response,
//! one bounded write batch and one bounded read. The kernel drives TCP separately.
#[cfg(test)]
mod cors_tests;
#[cfg(test)]
mod closing_tests;
mod address_cache;
mod cache;
mod client;
mod decode;
mod hsts;
mod encoding;
mod preflight;
mod request;
mod resolve;
mod persistent;
mod parallel_dns;
mod scope;
mod measure;
mod private_dns;
pub use private_dns::{DnsAnswer, DnsFamily, PrivateDns};
mod private_tcp;
pub use private_tcp::{ConnectError, PrivateTcp};
#[cfg(any(test, all(target_os = "uefi", feature = "https-egress-probe")))]
mod proxy;
#[cfg(all(target_os = "uefi", feature = "https-probe", feature = "https-egress-probe"))]
compile_error!("Online and offline HTTPS probes require different guests");
#[cfg(test)]
mod request_tests;
#[cfg(test)]
mod script_tests;
#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
mod secure;
#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
mod sockets;
#[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
pub use secure::TlsStream;
use super::{Ipv4Address, NetworkStack, TcpState};
use alloc::{string::String, vec::Vec};
#[cfg(test)]
use alloc::format;
use core::net::{IpAddr, Ipv4Addr};
use crate::resolver::FetchDns;
use address_cache::Profile;
use decode::Decoder;
use encoding::{Coding, Inflating};
use orbita_web::{Address, BrowserClient, BrowserRequest, Post};
use request::Wire;
use scope::Scope;

const REQUESTS: usize = orbita_web::HTTP_SLOTS;
const REDIRECTS: u8 = 6;
const IDLE_MS: u64 = 15_000;
const DNS_MS: u64 = 6_000;
const INVALID_URL: &str = "Некорректный адрес HTTP";
use orbita_web::network::{DNS_TIMEOUT, NO_ROUTE};

/// Result of polling an HTTP ticket.
#[derive(Debug)]
pub enum FetchProgress {
    /// DNS, the TCP handshake or body transfer is still in progress.
    Receiving {
        /// Response bytes received after transfer framing, before decompression.
        received: usize,
        /// Content-Length if supplied and supported.
        total: Option<usize>,
    },
    /// Completed HTTP message. The ticket has been consumed.
    Complete {
        /// Canonical final address, used to resolve links after redirects.
        url: String,
        /// HTTP response status, including 4xx and 5xx.
        status: u16,
        /// Raw Content-Type value or an empty string.
        content_type: String,
        /// Content-Length exactly as declared on the wire, when present.
        wire_length: Option<usize>,
        /// Validated and CORS-exposed Content-Range, if any.
        content_range: Option<orbita_web::ContentRange>,
        /// Timing is present only for a measurement, which has an empty body.
        measurement: Option<orbita_web::network::TransferSample>,
        /// Body after transfer framing and content decompression.
        body: Vec<u8>,
    },
}

#[derive(Default, Debug)]
pub(super) struct Fetches {
    next: u64,
    clock: Option<fn() -> Option<u64>>,
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    https: secure::Policy,
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    sockets: Vec<sockets::Connection>,
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    socket_serviced: u64,
    jobs: Vec<Job>,
    serviced: u64,
    #[cfg(feature = "web-timing")]
    observer: Option<fn(u64, &'static str, usize)>,
    ready: Vec<Ready>,
    shell: Option<(u64, Result<FetchProgress, &'static str>)>,
    tcp: Vec<usize>,
    streams: Vec<private_tcp::Slot>,
    queries: Vec<private_dns::Slot>,
    pub(super) udp: Vec<usize>,
    udp6: Vec<usize>,
    dns_id: u16,
    addresses: address_cache::Cache,
    closing: Vec<(usize, u64)>,
    idle: Vec<persistent::Idle>,
    cache: cache::Cache,
    grants: client::Grants,
    hsts: hsts::Store,
}

#[derive(Debug)]
struct Ready {
    ticket: u64,
    cached: Option<u64>,
    expires: u64,
    result: Result<FetchProgress, &'static str>,
}

#[derive(Debug)]
struct Job {
    ticket: u64,
    permit: Option<cache::Permit>,
    url: Address,
    scope: Scope,
    dns: FetchDns,
    hops: u8,
    expires: u64,
    endpoint: Endpoint,
    port: u16,
    request: Wire,
    #[cfg(all(target_os = "uefi", feature = "https-egress-probe"))]
    tunnel: Option<proxy::Tunnel>,
    reused: u8,
    sent: usize,
    decoder: Decoder,
    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
    tls: Option<alloc::boxed::Box<secure::Client>>,
}

#[derive(Debug)]
enum Endpoint {
    Dns(alloc::boxed::Box<resolve::Lookup>),
    /// Ticket that currently owns the exact matching DNS query.
    DnsPeer(u64),
    Tcp(usize),
    Decoding(Inflating),
}

struct Target {
    url: Address,
    address: Option<Ipv4Address>,
}

fn parse(url: &str) -> Result<Target, &'static str> {
    // Command-line clients supply an explicit URI. The address bar
    // percent-encodes user-entered spaces before calling the transport.
    if url.contains(char::is_whitespace) {
        return Err(INVALID_URL);
    }
    let url = Address::parse(url).ok_or(INVALID_URL)?;
    // RFC 6761 section 6.3. A subdomain of localhost is a loopback origin
    // just like localhost itself. Never send it to a network resolver.
    let address = if url.host() == "localhost" || url.host().ends_with(".localhost") {
        Some(Ipv4Address::LOCALHOST)
    } else {
        url.host()
            .parse::<Ipv4Addr>()
            .ok()
            .map(|ip| Ipv4Address(ip.octets()))
    };
    Ok(Target { url, address })
}

impl NetworkStack {
    fn redirect(
        &self,
        base: &Address,
        location: &str,
        hops: u8,
        changing_to_get: bool,
        client: Option<BrowserClient>,
    ) -> Result<Address, &'static str> {
        let next = base
            .resolve(location)
            .ok_or("Недопустимый адрес перенаправления")?;
        let next = self.fetch.hsts.enforce(next, self.tcp_now, client)?;
        if base.secure() && !next.secure() {
            return Err("Перенаправление с HTTPS на HTTP заблокировано");
        }
        if hops >= REDIRECTS || (base == &next && !changing_to_get) {
            return Err("Слишком много перенаправлений HTTP");
        }
        Ok(next)
    }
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
    /// Returns true for kernel-only HTTP and private TCP endpoints, including idle slots.
    pub fn http_owns_tcp(&self, id: usize) -> bool {
        self.http.owns(id) || self.fetch.tcp.contains(&id)
            || self.fetch.streams.iter().any(|slot| slot.endpoint == id)
    }

    /// Returns true for DNS endpoints reserved by the HTTP client.
    pub fn http_owns_udp(&self, id: usize) -> bool {
        if id & super::v6::UDP6 != 0 {
            self.fetch.udp6.contains(&(id & !super::v6::UDP6))
        } else {
            self.fetch.udp.contains(&id)
        }
    }

    fn fetch_connect(&mut self, address: Ipv4Address, port: u16) -> Result<Endpoint, &'static str> {
        self.fetch_socket(IpAddr::V4(Ipv4Addr::from(address.0)), port).map(Endpoint::Tcp)
    }

    fn fetch_socket(&mut self, address: IpAddr, port: u16) -> Result<usize, &'static str> {
        self.fetch_origin(address, port, None)
    }

    fn fetch_origin(&mut self, address: IpAddr, port: u16, host: Option<&str>) -> Result<usize, &'static str> {
        if address.is_unspecified() || address.is_multicast() || address == IpAddr::V4(Ipv4Addr::BROADCAST) {
            return Err(INVALID_URL);
        }
        let free = self.fetch_tcp_slot()?;
        match address {
            IpAddr::V4(ip) => match host {
                Some(name) => self.tcp_connect_origin(Ipv4Address(ip.octets()), port, name),
                None => self.tcp_connect(Ipv4Address(ip.octets()), port),
            },
            IpAddr::V6(ip) => {
                // An IPv4-only provider cannot carry a protected AAAA result.
                if !ip.is_loopback() && self.vpn.as_ref().is_some_and(|c| {
                    c.plan.full_ipv4()
                        || host.and_then(|name| c.plan.rules.for_host(name)) == Some(crate::vpn::Path::Tunnel)
                }) {
                    return Err(NO_ROUTE);
                }
                self.tcp6_connect(resolve::source6(self, ip)?, ip, port)
            }
        }.ok_or(NO_ROUTE)?;
        let id = reserve(&mut self.tcp, &mut self.fetch.tcp, free);
        self.tcp_nodelay(id, true);
        Ok(id)
    }

    /// Observe timing boundaries in a diagnostic VM. Fields are a ticket, a
    /// constant phase name and a byte count, never content or credentials.
    #[cfg(feature = "web-timing")]
    pub fn set_download_observer(&mut self, observer: fn(u64, &'static str, usize)) {
        self.fetch.observer = Some(observer);
    }

    /// Supply wall-clock time as Unix seconds in UTC. If the clock is
    /// absent or unavailable an HTTPS request fails before opening a socket.
    pub fn set_fetch_clock(&mut self, clock: fn() -> Option<u64>) {
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        {
            self.fetch.https = secure::Policy::default();
        }
        self.fetch.clock = Some(clock);
    }

    /// Start an HTTP or HTTPS GET. An explicit IPv4 server or [FetchDns]
    /// profile takes precedence over DHCP. Numeric addresses bypass DNS.
    pub fn fetch_start(
        &mut self,
        url: &str,
        dns: impl Into<FetchDns>,
    ) -> Result<u64, &'static str> {
        self.fetch_typed(url, dns, BrowserRequest::Navigate, None)
    }

    /// Fetch a resource on behalf of an untrusted page. Check the request
    /// before the first DNS lookup and every redirect before opening another
    /// endpoint. The ordinary navigation API retains cross-origin redirects.
    pub fn fetch_resource(
        &mut self,
        url: &str,
        document: &str,
        dns: impl Into<FetchDns>,
    ) -> Result<u64, &'static str> {
        self.fetch_typed(url, dns, BrowserRequest::Resource(document), None)
    }

    /// Submit data to the origin of a web document. Credentials and header
    /// names cannot be supplied by the page. Redirects keep the original
    /// origin restriction even if the method changes to GET.
    pub fn fetch_post(
        &mut self,
        url:&str,
        document:&str,
        dns: impl Into<FetchDns>,
        body:Post,
    )->Result<u64,&'static str>{
        self.fetch_typed(url, dns, BrowserRequest::Post(document, body), None)
    }

    fn fetch_with_scope(
        &mut self,
        url: &str,
        dns: FetchDns,
        scope: Scope,
        post:Option<Post>,
        client: Option<BrowserClient>,
    ) -> Result<u64, &'static str> {
        if self.fetch.jobs.len() + self.fetch.ready.len() >= REQUESTS {
            return Err("Нет свободных сетевых запросов");
        }
        self.fetch.next = self.fetch.next.wrapping_add(1).max(1);
        let ticket = self.fetch.next;
        let mutating = post.is_some();
        self.begin_fetch(url, dns, ticket, 0, scope, post, client)?;
        if mutating {
            self.invalidate_representations();
        }
        Ok(ticket)
    }

    fn begin_fetch(
        &mut self,
        url: &str,
        dns: FetchDns,
        ticket: u64,
        hops: u8,
        scope: Scope,
        post:Option<Post>,
        client: Option<BrowserClient>,
    ) -> Result<(), &'static str> {
        let target = parse(url)?;
        #[cfg(feature = "web-timing")]
        if let Some(observe) = self.fetch.observer
            && !matches!(scope, Scope::Script { granted: true, .. })
        {
            observe(ticket, if hops == 0 { "start" } else { "redirect" }, 0);
        }
        #[cfg(all(target_os = "uefi", not(target_feature = "sse2")))]
        if target.url.secure() {
            return Err("Для HTTPS выберите сборку Orbita с SSE2");
        }
        let dns = self.effective_dns(dns);
        // A request queued before the DHCP ACK has no stable profile yet.
        // Do not use an empty key to share the result with a later lease.
        let mut scope = if scope.group().is_some() && target.address.is_none()
            && dns.servers().next().is_none() && self.awaiting_boot_dns() {
            match scope {
                Scope::ClassicScript { origin, max_bytes, .. } => {
                    Scope::ClassicScript { group: 0, origin, max_bytes }
                }
                _ => Scope::SameOrigin,
            }
        } else { scope };
        let group = scope.group().filter(|_| hops == 0 && post.is_none());
        let identity = self.fetch.grants.identity(&target.url, &scope, client);
        let permit = self.cache_permit(group);
        if permit.is_some()
            && let Some(group) = group
            && self.cached_asset(group, dns, &target.url, ticket, identity)
        {
            return Ok(());
        }
        // An idle socket contributes no state to the response decoder.
        // Apply the request's own origin and size policy on both paths.
        let mut decoder = Decoder::with_origin(scope.cors().cloned());
        decoder.range = scope.range();
        if let Scope::ClassicScript { max_bytes, .. } = &scope {
            decoder.browser_script(*max_bytes);
        }
        let profile = group.map(|group| Profile { group, dns, identity });
        if let Some(idle) = profile.and_then(|key| self.take_idle(&target.url, key)) {
            self.fetch.jobs.push(Job {
                ticket,
                permit,
                expires: self.tcp_now.saturating_add(IDLE_MS),
                endpoint: Endpoint::Tcp(idle.id),
                port: target.url.port(),
                request: Wire::encode(&target.url, None, "keep-alive", None, None, identity, None),
                url: target.url,
                scope,
                dns,
                hops,
                #[cfg(all(target_os = "uefi", feature = "https-egress-probe"))]
                tunnel: None,
                reused: idle.count,
                sent: 0,
                decoder,
                #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
                tls: idle.tls,
            });
            return Ok(());
        }
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        let tls = if target.url.secure() {
            Some(alloc::boxed::Box::new(self.fetch.https.client(
                target.url.host(),
                self.fetch.clock,
            )?))
        } else {
            None
        };
        let connection = if group.is_some() { "keep-alive" } else { "close" };
        if let Scope::Measure { first, .. } = &mut scope {
            *first = None;
            decoder.measure();
        }
        if matches!(scope, Scope::Navigation) && post.is_none() && client.is_some() {
            decoder.browser_navigation(target.url.target());
        }
        let fields = match &mut scope {
            Scope::Script { origin, headers, range, granted } => {
                // Check again at the wire boundary, before any socket is opened.
                let needs_grant = origin.is_some()
                    && (post.is_some() || headers.preflight().next().is_some());
                if needs_grant != *granted || post.is_some() && range.is_some()
                    || headers.get("authorization").is_some() && !target.url.secure()
                    || client.is_none_or(|c| c.document == 0)
                {
                    return Err(scope::DENIED);
                }
                // No redirects or retries can reuse a script grant. Release
                // the typed values as soon as the wire message is encoded.
                Some(core::mem::take(headers))
            }
            Scope::SameOrigin => None,
            _ if post.is_some() => return Err(scope::DENIED),
            _ => None,
        };
        let request = if let Scope::Preflight(origin, data) = &scope {
            let permit = preflight::Permit::new(data);
            let options = Wire::options(&target.url, origin, identity.ok_or(scope::DENIED)?, &permit)?;
            decoder.preflight = Some(permit);
            options
        } else {
            Wire::encode(&target.url, post, connection, scope.cors(), scope.range(), identity, fields.as_ref())
        };
        drop(fields);
        let port = target.url.port();
        #[cfg(all(target_os = "uefi", feature = "https-egress-probe"))]
        let (proxied, tunnel) = {
            let (socket, tunnel) = proxy::Tunnel::begin(self, &target.url)?;
            (Some(socket), tunnel)
        };
        #[cfg(not(all(target_os = "uefi", feature = "https-egress-probe")))]
        let proxied = None;
        let endpoint = if let Some(socket) = proxied {
            socket
        } else if let Some(address) = target.address {
            scope.destination(self,address)?;
            self.fetch_connect(address, port)?
        } else if let Some(cached) = profile.and_then(|key|
            self.fetch.addresses.get(key, &target.url, self.tcp_now)
        ) {
            let address = cached?;
            scope.destination_ip(self, address)?;
            Endpoint::Tcp(self.fetch_origin(address, port, Some(target.url.host()))?)
        } else if let Some(owner) = profile.and_then(|key| self.pending_lookup(key, &target.url)) {
            Endpoint::DnsPeer(owner)
        } else {
            self.fetch_resolve(target.url.host(), dns)?
        };
        let expires = self.tcp_now.saturating_add(if endpoint.resolving() {
            DNS_MS
        } else {
            IDLE_MS
        });
        self.fetch.jobs.push(Job {
            ticket,
            permit,
            expires,
            endpoint,
            port,
            url: target.url,
            scope,
            dns,
            hops,
            request,
            #[cfg(all(target_os = "uefi", feature = "https-egress-probe"))]
            tunnel: Some(tunnel),
            reused: 0,
            sent: 0,
            decoder,
            #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
            tls,
        });
        Ok(())
    }

    fn advance(&mut self, job: &mut Job) -> Result<bool, &'static str> {
        if let Endpoint::Decoding(ref mut decoder) = job.endpoint {
            job.expires = self.tcp_now.saturating_add(IDLE_MS);
            return decoder.step(&mut job.decoder.body);
        }
        if self.tcp_now >= job.expires {
            return Err(if job.endpoint.resolving() {
                DNS_TIMEOUT
            } else {
                "Истекло время ожидания HTTP"
            });
        }
        if job.endpoint.resolving() {
            let Some(address) = self.advance_lookup(job)? else {
                return Ok(false);
            };
            job.scope.destination_ip(self, address)?;
            job.endpoint = Endpoint::Tcp(self.fetch_origin(address, job.port, Some(job.url.host()))?);
            job.expires = self.tcp_now.saturating_add(IDLE_MS);
        }
        let Endpoint::Tcp(id) = job.endpoint else {
            return Ok(false);
        };
        if self.renew_idle(job, id)? {
            return Ok(false);
        }
        match self.tcp_state(id) {
            TcpState::SynSent | TcpState::SynReceived => return Ok(false),
            TcpState::Established | TcpState::CloseWait => {}
            _ => return Err("Сервер закрыл соединение TCP"),
        }
        #[cfg(all(target_os = "uefi", feature = "https-egress-probe"))]
        if let Some(tunnel) = job.tunnel.as_mut() {
            if tunnel.poll(self, id)? {
                job.tunnel = None;
                job.expires = self.tcp_now.saturating_add(IDLE_MS);
            }
            return Ok(false);
        }
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        if let Some(tls) = job.tls.as_mut() {
            // Consume an available record on this visit. Waiting an extra
            // turn for each handshake flight or final HTTP record costs a
            // whole round of every parallel job on the cooperative stack.
            // Still at most one bounded receive and one send per visit.
            let mut step = tls.advance(&job.request, &mut job.decoder)?;
            if matches!(step, secure::Step::Receive) {
                if self.feed_tcp(id, 18 * 1024, |bytes| tls.receive(bytes))?.is_some() {
                    job.expires = self.tcp_now.saturating_add(IDLE_MS);
                    step = tls.advance(&job.request, &mut job.decoder)?;
                } else if self.tcp_eof(id) == Some(true) {
                    return Err("Соединение HTTPS оборвалось до конца ответа");
                }
            }
            return match step {
                secure::Step::Send => {
                    let n = tls.queue(self, id);
                    if n > 0 {
                        job.sent = job.sent.saturating_add(n);
                        job.expires = self.tcp_now.saturating_add(IDLE_MS);
                    }
                    Ok(false)
                }
                secure::Step::Receive | secure::Step::Yield => Ok(false),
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
        let result = self.feed_tcp(id, 16 * 1024, |bytes| job.decoder.feed(bytes, false))?;
        if result.is_some() {
            job.expires = self.tcp_now.saturating_add(IDLE_MS);
        }
        let complete = result.unwrap_or(false);
        if !complete && self.tcp_eof(id) == Some(true) {
            return job.decoder.feed(&[], true);
        }
        Ok(complete)
    }

    /// Perform at most one step for a desktop transfer outside the frame
    /// loop. Call after processing NIC data and timers. Round-robin by
    /// ticket, since advancing a job can reorder the job vector. Finished
    /// results stay bounded by the same slots as active requests.
    /// Returns true when the UI has a new result to collect.
    pub fn service_downloads(&mut self) -> bool {
        let ready = self.service_http();
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        let ready = self.service_sockets() || ready;
        ready
    }

    fn service_http(&mut self) -> bool {
        let shell = self.fetch.shell.as_ref().map(|entry| entry.0);
        let Some(ticket) = self
            .fetch
            .jobs
            .iter()
            .map(|job| job.ticket)
            .filter(|id| Some(*id) != shell)
            .min_by_key(|id| id.wrapping_sub(self.fetch.serviced.wrapping_add(1)))
        else {
            return false;
        };
        self.fetch.serviced = ticket;
        let result = self.fetch_poll(ticket);
        if matches!(result, Ok(FetchProgress::Receiving { .. })) {
            return false;
        }
        self.fetch.ready.push(Ready {
            ticket,
            cached: None,
            expires: self.tcp_now.saturating_add(60_000),
            result,
        });
        true
    }

    /// Leave a slot for direct navigation, shell transfers or a new tab.
    /// This runs on the network owner immediately before issuing a request.
    pub fn fetch_resource_slots(&self) -> usize {
        (REQUESTS - 1).saturating_sub(self.fetch.jobs.len() + self.fetch.ready.len())
    }

    /// Only meaningful for pending top-level requests. No path, suggested
    /// name, or header value is passed to the shell.
    pub fn fetch_downloading(&self, ticket: u64) -> bool {
        self.fetch.jobs.iter()
            .any(|job| job.ticket == ticket && job.decoder.downloading())
    }

    // Record only the local ceiling and an optional coarse band. Header
    // and gzip lengths are untrusted claims, never counts of decoded bytes.
    #[cfg(feature = "web-timing")]
    fn script_overflow(&self, ticket: u64, stage: &'static str, limit: usize, declared: Option<usize>) {
        if let Some(observe) = self.fetch.observer {
            observe(ticket, stage, limit);
            if let Some(bytes) = declared.filter(|&n| n > limit) {
                observe(ticket, "script_declared_mib", bytes.div_ceil(1 << 20).min(17));
            }
        }
    }

    /// Collect a result or advance one ticket. Success and failure both consume the ticket.
    pub fn fetch_poll(&mut self, ticket: u64) -> Result<FetchProgress, &'static str> {
        if let Some(pos) = self
            .fetch
            .ready
            .iter()
            .position(|item| item.ticket == ticket)
        {
            return self.fetch.ready.swap_remove(pos).result;
        }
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
        #[cfg(feature = "web-timing")]
        let waiting = job.decoder.received() == 0 && matches!(job.endpoint, Endpoint::Tcp(_));
        let advanced = self.advance(&mut job);
        if let Scope::Measure { first, .. } = &mut job.scope
            && job.decoder.received() != 0
        {
            first.get_or_insert(self.tcp_now);
        }
        #[cfg(feature = "web-timing")]
        if let Some(observe) = self.fetch.observer
            && matches!(job.endpoint, Endpoint::Tcp(_))
            && !matches!(job.scope, Scope::Preflight(..))
            && advanced.is_ok()
        {
            if waiting && job.decoder.received() != 0 {
                observe(ticket, "first_body", job.decoder.received());
            }
            if matches!(advanced, Ok(true)) {
                observe(ticket, "transfer", job.decoder.received());
            }
        }
        match advanced {
            Ok(false) => {
                // A background poll can cross an entire redirect. Never let
                // an intermediate body increase the measured byte counter.
                let redirect = matches!(job.scope, Scope::Preflight(..))
                    || matches!(job.scope, Scope::Measure { .. }) && job.decoder.location.is_some();
                let progress = FetchProgress::Receiving {
                    received: match &job.endpoint {
                        Endpoint::Decoding(stream) => stream.wire_size(),
                        _ if redirect => 0,
                        _ => job.decoder.received(),
                    },
                    total: if redirect { None } else { job.decoder.total },
                };
                self.fetch.jobs.push(job);
                Ok(progress)
            }
            Ok(true) => {
                if let Endpoint::Tcp(id) = job.endpoint {
                    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
                    self.remember_transport(&job);
                    if !self.park(id, &mut job) {
                        self.release_fetch_socket(id);
                    }
                }
                if matches!(job.scope, Scope::Preflight(..)) {
                    return self.submit_preflighted(job);
                }
                if let Some(location) = &job.decoder.location {
                    // A POST -> GET transition may legitimately point back
                    // at the submitted URL. A repeated GET is still a loop.
                    let get=job.request.post.is_some() && matches!(job.decoder.status,301|302|303);
                    let client = job.request.identity.map(|id| id.client);
                    let next = self.redirect(&job.url, location, job.hops, get, client)?;
                    if !job.scope.allows_redirect(&job.url,&next) {
                        return Err("Перенаправление ресурса на другой источник заблокировано");
                    }
                    let post=if !get && matches!(job.decoder.status,307|308){job.request.post.take()}else{None};
                    self.begin_fetch(next.as_str(),job.dns,ticket,job.hops+1,job.scope,post,client)?;
                    return Ok(FetchProgress::Receiving {
                        received: 0,
                        total: None,
                    });
                }
                let measurement = job.scope.measurement(job.decoder.received(), self.tcp_now);
                if measurement.is_none()
                    && let Some(coding @ (Coding::Gzip | Coding::Deflate | Coding::Brotli)) = job.decoder.encoding.take()
                {
                    let raw = core::mem::take(&mut job.decoder.body);
                    let received = raw.len();
                    let total = job.decoder.total;
                    let limit = job.decoder.script_limit();
                    #[cfg(feature = "web-timing")]
                    let declared = if coding == Coding::Gzip && limit.is_some() {
                        raw.last_chunk::<4>().map(|n| u32::from_le_bytes(*n) as usize)
                    } else {
                        None
                    };
                    let stream = Inflating::new(raw, coding, limit);
                    #[cfg(feature = "web-timing")]
                    if let Err(decode::SCRIPT_LARGE) = &stream && let Some(limit) = limit {
                        self.script_overflow(ticket, "script_gzip", limit, declared);
                    }
                    job.endpoint = Endpoint::Decoding(stream?);
                    #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
                    {
                        job.tls = None;
                    }
                    self.fetch.jobs.push(job);
                    return Ok(FetchProgress::Receiving { received, total });
                }
                #[cfg(feature = "web-timing")]
                if let Some(observe) = self.fetch.observer && measurement.is_none() {
                    observe(ticket, "decoded", job.decoder.received());
                }
                self.learn_hints(&job);
                self.remember_asset(&job);
                Ok(FetchProgress::Complete {
                    url: job.url.into_string(),
                    status: job.decoder.status,
                    wire_length: job.decoder.total,
                    content_range: job.decoder.content_range,
                    content_type: job.decoder.content_type,
                    measurement,
                    body: job.decoder.body,
                })
            }
            Err(error) => {
                #[cfg(feature = "web-timing")]
                if error == decode::SCRIPT_LARGE && let Some(limit) = job.decoder.script_limit() {
                    let (stage, declared) = if matches!(job.endpoint, Endpoint::Decoding(_)) {
                        ("script_inflate", None)
                    } else {
                        ("script_wire", job.decoder.total)
                    };
                    self.script_overflow(ticket, stage, limit, declared);
                }
                self.cancel_job(job);
                Err(error)
            }
        }
    }

    /// Revoke reusable state at a carrier transition, even when the next
    /// network hands out the same gateway and DNS addresses. Preserve files
    /// already downloaded and local services independent of the link.
    pub(super) fn reset_fetch_link(&mut self) {
        self.reap_private_tcp(true);
        self.reap_private_dns(true);
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        self.reap_sockets(true);
        self.fetch.addresses = address_cache::Cache::default();
        self.invalidate_representations();
        while let Some(conn) = self.fetch.idle.pop() {
            self.tcp_abort(conn.id);
        }
        for index in (0..self.fetch.jobs.len()).rev() {
            let job = &self.fetch.jobs[index];
            let lost = match &job.endpoint {
                Endpoint::Dns(lookup) => lookup.uses_link(),
                Endpoint::DnsPeer(_) => job.peer_uses_link(),
                Endpoint::Tcp(id) => self.tcp.get(*id).is_some_and(|socket| {
                    match socket.addresses6 {
                        Some((_, peer)) => !peer.is_loopback(),
                        None => !socket.remote_ip.is_loopback(),
                    }
                }),
                Endpoint::Decoding(_) => false,
            };
            if lost {
                let job = self.fetch.jobs.swap_remove(index);
                self.fetch.ready.push(Ready {
                    ticket: job.ticket,
                    cached: None,
                    expires: self.tcp_now.saturating_add(60_000),
                    result: Err(orbita_web::network::LINK_DOWN),
                });
                self.cancel_job(job);
            }
        }
    }

    fn cancel_job(&mut self, job: Job) {
        match job.endpoint {
            Endpoint::Dns(mut lookup) => lookup.close(self),
            Endpoint::Tcp(id) => {
                self.tcp_abort(id);
            }
            Endpoint::DnsPeer(_) | Endpoint::Decoding(_) => {}
        }
    }

    /// Cancel DNS or TCP and release any partial response. Idempotent.
    pub fn fetch_cancel(&mut self, ticket: u64) {
        if let Some(pos) = self
            .fetch
            .ready
            .iter()
            .position(|item| item.ticket == ticket)
        {
            self.fetch.ready.swap_remove(pos);
            return;
        }
        if self
            .fetch
            .shell
            .as_ref()
            .is_some_and(|(id, _)| *id == ticket)
        {
            return;
        }
        if let Some(pos) = self.fetch.jobs.iter().position(|j| j.ticket == ticket) {
            let mut job = self.fetch.jobs.swap_remove(pos);
            self.preserve_lookup(&mut job);
            self.cancel_job(job);
        }
    }

    /// Start the machine's single shell download. The shell never sees or
    /// supplies a numeric ticket and cannot inspect other applications' data.
    pub fn shell_fetch_start(
        &mut self,
        url: &str,
        dns: impl Into<FetchDns>,
    ) -> Result<(), &'static str> {
        self.shell_fetch_begin(url, dns.into(), false)
    }

    /// Use the shell slot for a streaming speed sample. No body can be saved.
    pub fn shell_fetch_measure(
        &mut self,
        url: &str,
        dns: impl Into<FetchDns>,
    ) -> Result<(), &'static str> {
        self.shell_fetch_begin(url, dns.into(), true)
    }

    fn shell_fetch_begin(&mut self, url: &str, dns: FetchDns, measure: bool) -> Result<(), &'static str> {
        // Preserve active work and completed files until saved or cancelled.
        // A terminal error has no payload and can be retried immediately.
        if matches!(self.fetch.shell, Some((_, Ok(_)))) {
            return Err("Уже есть загрузка. Выполните fetch save или fetch cancel");
        }
        let ticket = if measure {
            self.fetch_measure(url, dns)?
        } else {
            self.fetch_start(url, dns)?
        };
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
        self.reap_private_tcp(false);
        self.reap_private_dns(false);
        self.reap_idle();
        #[cfg(any(not(target_os = "uefi"), target_feature = "sse2"))]
        self.reap_sockets(false);
        if matches!(
            self.fetch.shell,
            Some((_, Ok(FetchProgress::Receiving { .. })))
        ) && let Some((ticket, _)) = self.fetch.shell.take()
        {
            self.fetch.shell = Some((ticket, self.fetch_poll(ticket)));
        }
        // Protect the finite queue even if an owning window disappears.
        self.fetch.ready.retain(|item| self.tcp_now < item.expires);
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
                    ..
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
    fn localhost_subdomains_are_loopback_without_dns_and_keep_their_origin() {
        let url = "http://Page.Tools.LocalHost:8080/";
        let target = parse(url).unwrap();
        assert_eq!(target.address, Some(Ipv4Address::LOCALHOST));
        assert_eq!(target.url.host(), "page.tools.localhost");
        for other in ["http://notlocalhost/", "http://localhost.example/"] {
            assert_eq!(parse(other).unwrap().address, None);
        }
        let mut net = NetworkStack::new();
        net.http_start(8080, false).unwrap();
        let ticket = net.fetch_start(url, None).unwrap();
        assert_eq!(drive(&mut net, ticket).2, b"Orbita OS
");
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
    fn shell_measurement_occupies_its_slot_until_cleared() {
        let mut net = NetworkStack::new();
        net.http_start(8080, false).unwrap();
        let url = "http://localhost:8080/";
        net.shell_fetch_measure(url, None).unwrap();
        assert!(net.shell_fetch_start(url, None).is_err());
        for _ in 0..10 {
            net.tcp_pump();
            net.tcp_tick(net.tcp_now + 50);
        }
        let Some(Ok(FetchProgress::Complete { body, measurement: Some(sample), .. })) = net.shell_fetch_status() else {
            panic!()
        };
        assert_eq!(sample.bytes, b"Orbita OS\n".len());
        assert!(sample.mean_kbps().is_some());
        assert_eq!(body.capacity(), 0);
        assert!(net.shell_fetch_measure(url, None).is_err());
        assert!(net.shell_fetch_clear());
        net.shell_fetch_start(url, None).unwrap();
        assert!(net.shell_fetch_measure(url, None).is_err());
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
        assert_eq!(t.url.port(), 8000);
        assert!(
            Wire::new(&t.url,None)
                .starts_with(b"GET /?x=a HTTP/1.1\r\nHost: 127.0.0.1:8000\r\n")
        );
        let secure = parse("HTTPS://example.org").unwrap();
        assert_eq!(secure.url.port(), 443);
        assert!(secure.url.secure());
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

    pub(super) fn request(net: &mut NetworkStack, listener: usize, ticket: u64, path: &str) -> usize {
        net.tcp_pump();
        let server = net.tcp_accept(listener).unwrap();
        assert!(matches!(
            net.fetch_poll(ticket),
            Ok(FetchProgress::Receiving { .. })
        ));
        net.tcp_pump();
        let wire = String::from_utf8(net.tcp_take_rx(server)).unwrap();
        assert!(
            wire.starts_with(&format!("GET {path} HTTP/1.1\r\nHost: localhost:8080\r\n")),
            "{wire}"
        );
        assert!(wire.contains("\r\nAccept-Encoding: gzip, deflate, br\r\n"));
        server
    }

    #[test]
    fn wrapped_http_reads_keep_one_budget_and_check_both_sides_of_the_ring() {
        const WINDOW: usize = 24 * 1024;
        const POLL: usize = 16 * 1024;
        const TAIL: usize = 12 * 1024;
        let header_len = b"HTTP/1.1 200 OK\r\nContent-Length: 00000\r\n\r\n".len();
        for trailing in [false, true] {
            let mut net = NetworkStack::new();
            let listener = net.tcp_listen(8080);
            let ticket = net.fetch_start("http://localhost:8080/file", None).unwrap();
            let peer = request(&mut net, listener, ticket, "/file");
            let Endpoint::Tcp(client) = net.fetch.jobs[0].endpoint else { panic!() };
            assert!(net.tcp_receive_limit(client, WINDOW as u16));
            net.tcp_pump();
            let size = WINDOW - header_len + if trailing { 0 } else { TAIL };
            let mut wire = format!("HTTP/1.1 200 OK\r\nContent-Length: {size}\r\n\r\n").into_bytes();
            assert_eq!(wire.len(), header_len);
            wire.extend((header_len..WINDOW + TAIL).map(|pos| (pos % 251) as u8));
            let send = |net: &mut NetworkStack, data: &[u8]| {
                for part in data.chunks(512) {
                    assert!(net.tcp_send(peer, part));
                    net.tcp_pump();
                }
            };
            send(&mut net, &wire[..WINDOW]);
            let unread = core::ptr::from_ref(&net.tcp[client].rx[POLL]);
            assert!(matches!(net.fetch_poll(ticket),
                Ok(FetchProgress::Receiving { received, .. }) if received == POLL - header_len));
            // Reading a prefix must not move any of the unread suffix.
            assert_eq!(core::ptr::from_ref(&net.tcp[client].rx[0]), unread);
            net.tcp_pump();
            send(&mut net, &wire[WINDOW..]);
            let (first, second) = net.tcp[client].rx.as_slices();
            assert_eq!((first.len(), second.len()), (WINDOW - POLL, TAIL));
            if trailing {
                // Content-Length ends exactly at the end of the first slice.
                assert!(net.fetch_poll(ticket).is_err());
                continue;
            }
            assert!(matches!(net.fetch_poll(ticket),
                Ok(FetchProgress::Receiving { received, .. }) if received == 2 * POLL - header_len));
            let FetchProgress::Complete { body, .. } = net.fetch_poll(ticket).unwrap() else { panic!() };
            assert_eq!(body, wire[header_len..]);
        }
    }

    #[test]
    fn chunked_brotli_can_be_cancelled_and_completed_on_independent_tickets() {
        // lgwin 22, quality 4, ASCII 'a' repeated 98304 times.
        const BR: &[u8] = &[91, 255, 127, 1, 64, 34, 44, 30, 11, 36, 247, 46, 0];
        let mut net=NetworkStack::new();
        let listener=net.tcp_listen(8080);
        let start=|net:&mut NetworkStack| {
            let ticket=net.fetch_start("http://localhost:8080/reading",None).unwrap();
            let peer=request(net,listener,ticket,"/reading");
            let mut response=b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Encoding: br\r\nContent-Type: text/plain\r\n\r\n5\r\n".to_vec();
            response.extend_from_slice(&BR[..5]);
            response.extend_from_slice(b"\r\n8\r\n");
            response.extend_from_slice(&BR[5..]);
            response.extend_from_slice(b"\r\n0\r\n\r\n");
            assert!(net.tcp_send(peer,&response));
            net.tcp_pump();
            for _ in 0..2 {
                let FetchProgress::Receiving{received,..}=net.fetch_poll(ticket).unwrap() else{panic!("published a partial body")};
                assert_eq!(received,BR.len());
            }
            ticket
        };
        let first=start(&mut net);
        let second=start(&mut net);
        net.fetch_cancel(first);
        assert!(net.fetch_poll(first).is_err());
        assert_eq!(net.fetch.jobs.len(),1);
        for _ in 0..8 {
            match net.fetch_poll(second).unwrap() {
                FetchProgress::Receiving{received,..}=>assert_eq!(received,BR.len()),
                FetchProgress::Complete{body,content_type,..}=>{
                    assert_eq!(content_type,"text/plain");
                    assert_eq!(body.len(),98_304);
                    assert!(body.iter().all(|&b|b==b'a'));
                    assert!(net.fetch.jobs.is_empty());
                    return;
                }
            }
        }
        panic!("decoder stalled");
    }
    #[test]
    fn follow_relative_redirect_then_decompress_response_on_the_same_ticket() {
        let mut net = NetworkStack::new();
        let listener = net.tcp_listen(8080);
        let ticket = net
            .fetch_start("http://localhost:8080/a/b?q=1", None)
            .unwrap();
        let first = request(&mut net, listener, ticket, "/a/b?q=1");
        assert!(net.tcp_send(
            first,
            b"HTTP/1.1 302 Found\r\nLocation: ../home?c=1#section\r\nContent-Length: 0\r\n\r\n"
        ));
        net.tcp_pump();
        assert!(matches!(
            net.fetch_poll(ticket),
            Ok(FetchProgress::Receiving {
                received: 0,
                total: None
            })
        ));
        let second = request(&mut net, listener, ticket, "/home?c=1");
        let text = b"data".repeat(18_000);
        let bin = encoding::tests::packed(&text);
        let mut response=format!("HTTP/1.1 103 Early Hints\r\nLink: </v1.css>\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Encoding: GZip\r\n\r\n",bin.len()).into_bytes();
        response.extend_from_slice(&bin);
        assert!(net.tcp_send(second, &response));
        net.tcp_pump();
        for _ in 0..5 {
            let FetchProgress::Receiving { received, total } = net.fetch_poll(ticket).unwrap()
            else {
                panic!("exceeded per-poll output budget")
            };
            assert_eq!((received, total), (bin.len(), Some(bin.len())));
        }
        let FetchProgress::Complete {
            body, url, status, ..
        } = net.fetch_poll(ticket).unwrap()
        else {
            panic!()
        };
        assert_eq!(body, text);
        assert_eq!(status, 200);
        assert_eq!(url, "http://localhost:8080/home?c=1");
        assert!(net.fetch.jobs.is_empty());
    }

    #[test]
    fn subresource_stays_confined_through_relative_redirects() {
        let mut net = NetworkStack::new();
        let listener = net.tcp_listen(8080);
        let other = net.tcp_listen(9090);
        let page = "http://localhost:8080/";
        for invalid in ["http://localhost:9090/", "http://127.0.0.1:8080/", "file:///local"] {
            assert!(net.fetch_resource(invalid, page, None).is_err());
        }
        assert!(net.fetch.jobs.is_empty());
        let ticket = net.fetch_resource("http://localhost:8080/a.js", page, None).unwrap();
        let first = request(&mut net, listener, ticket, "/a.js");
        assert!(net.tcp_send(first,
            b"HTTP/1.1 302 Found\r\nLocation: /b.js\r\nContent-Length: 0\r\n\r\n"
        ));
        net.tcp_pump();
        assert!(matches!(net.fetch_poll(ticket), Ok(FetchProgress::Receiving { .. })));
        let second = request(&mut net, listener, ticket, "/b.js");
        assert!(net.tcp_send(second,
            b"HTTP/1.1 307 Temporary Redirect\r\nLocation: http://localhost:9090/external.js\r\nContent-Length: 0\r\n\r\n"
        ));
        net.tcp_pump();
        assert!(net.fetch_poll(ticket).unwrap_err().contains("другой источник"));
        net.tcp_pump();
        assert!(net.tcp_accept(other).is_none());
        assert!(net.fetch.jobs.is_empty());
    }

    #[test]
    fn redirects_refuse_downgrade_invalid_urls_and_loops() {
        let net = NetworkStack::new();
        let base = Address::parse("https://example.org/test").unwrap();
        for name in [
            "http://example.org/",
            "//name:pass@example.org/",
            "file:///etc/a",
            "javascript:1",
            "/test#same",
            "https://example.org/test",
        ] {
            assert!(net.redirect(&base, name, 0, false, None).is_err(), "{name}");
        }
        assert!(net.redirect(&base, "/different", REDIRECTS, false, None).is_err());
        assert_eq!(
            net.redirect(&base, "//other.org/path", 1, false, None).unwrap().as_str(),
            "https://other.org/path"
        );
        let mut d = Decoder::default();
        assert!(
            d.feed(
                b"HTTP/1.1 301 Moved\r\nLocation: /a\r\nLocation: /b\r\nContent-Length: 0\r\n\r\n",
                false
            )
            .is_err()
        );
        let mut d = Decoder::default();
        for _ in 0..4 {
            assert_eq!(
                d.feed(b"HTTP/1.1 103 Early Hints\r\n\r\n", false),
                Ok(false)
            );
        }
        assert!(d.feed(b"HTTP/1.1 103 Early Hints\r\n\r\n", false).is_err());
    }

    fn with_slow_frames(background: bool, period: u64) -> u64 {
        let mut net = NetworkStack::new();
        let data = vec![42; 65536];
        net.http_start(8080, false).unwrap();
        net.http_publish(&data, false).unwrap();
        let ticket = net.fetch_start("http://localhost:8080/", None).unwrap();
        for tick in 1..4000 {
            net.tcp_pump();
            net.tcp_tick(tick);
            let ready = background && net.service_downloads();
            if ready || tick % period == 0 {
                match net.fetch_poll(ticket).unwrap() {
                    FetchProgress::Complete { body, .. } => {
                        assert_eq!(body.len(), data.len());
                        assert!(body == data);
                        return tick;
                    }
                    FetchProgress::Receiving { .. } => assert!(!ready),
                }
            }
        }
        panic!("stalled transfer")
    }

    #[test]
    fn network_ticks_move_payload_independently_of_slow_frames() {
        // The UI now drains up to 16 KiB per read too. Bound both paths
        // directly so slowing down the foreground cannot improve a ratio.
        for period in [50, 100] {
            let ui = with_slow_frames(false, period);
            let background = with_slow_frames(true, period);
            extern crate std;
            std::println!("64 KiB loopback, frame every {period} ticks: {ui} -> {background}");
            assert!(ui <= 6 * period, "UI transfer took {ui} ticks");
            assert!(background <= 131, "background transfer took {background} ticks");
            assert!(background * if period == 50 { 2 } else { 3 } < ui);
        }
    }

    #[test]
    fn inactive_windows_share_a_bounded_result_queue_and_can_cancel_ready_data() {
        let mut net = NetworkStack::new();
        net.http_start(8080, false).unwrap();
        let url = "http://localhost:8080/";
        let ids: Vec<_> = (0..REQUESTS)
            .map(|_| net.fetch_start(url, None).unwrap())
            .collect();
        let mut completions = 0;
        for now in 1..80 {
            net.tcp_pump();
            net.tcp_tick(now);
            completions += usize::from(net.service_downloads());
        }
        assert_eq!(completions, REQUESTS);
        assert_eq!(net.fetch.ready.len(), REQUESTS);
        assert_eq!(net.fetch_resource_slots(), 0);
        assert!(net.fetch_start(url, None).is_err());
        net.fetch_cancel(ids[0]);
        assert!(net.fetch_poll(ids[0]).is_err());
        assert!(matches!(
            net.fetch_poll(ids[1]),
            Ok(FetchProgress::Complete { .. })
        ));
        assert!(net.fetch_poll(ids[1]).is_err());
        net.shell_fetch_start(url, None).unwrap();
        for now in 80..104 {
            net.tcp_pump();
            net.tcp_tick(now);
            assert!(!net.service_downloads());
        }
        assert!(matches!(
            net.shell_fetch_status(),
            Some(Ok(FetchProgress::Complete { .. }))
        ));
        net.tcp_tick(65_000);
        assert!(net.fetch.ready.is_empty());
        assert!(net.fetch_poll(ids[2]).is_err());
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
        let tickets: Vec<_> = (0..REQUESTS)
            .map(|used| {
                assert_eq!(net.fetch_resource_slots(), (REQUESTS - 1).saturating_sub(used));
                net.fetch_start("http://localhost:8080/", None).unwrap()
            })
            .collect();
        assert_eq!(net.fetch_resource_slots(), 0);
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
