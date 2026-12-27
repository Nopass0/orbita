//! Bounded HTTP/1.1 with per-window connection reuse inside the browser process.
//! Keep transport and URL validation here, including for redirects and forms.
#[path = "../../../crates/orbita-net/certs/policy.rs"]
mod certificates;

use crate::Language;
use flate2::read::{DeflateDecoder, MultiGzDecoder, ZlibDecoder};
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned, pki_types::ServerName};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    sync::Arc,
    time::{Duration, Instant},
};
use url::{Position, Url};

mod cdn;
mod pool;
pub(crate) use cdn::permitted as public_asset;
pub(crate) use pool::Client;
#[cfg(test)]
mod tests;

pub(crate) const USER_AGENT: &str = "OrbitaBrowser/1.0";
const MAX_BODY: usize = 1536 * 1024;
const MAX_MP4: usize = 8 * 1024 * 1024;
// The transport allows 6 MiB minus wrappers. Each engine also caps input.
// Reserve space for its request wrappers. Parser scripts, stylesheets
// and module imports apply their own smaller limits before calling here.
const MAX_ASSET: usize = 6 * 1024 * 1024 - 64 * 1024;
const MAX_HEADER: usize = 64 * 1024;
const MAX_LINE: usize = 8192;
const TOTAL_TIME: Duration = Duration::from_secs(40);
pub const SEARCH: &str = "https://html.duckduckgo.com/html/";

/// Only web URLs are passed to TCP. Browser-internal pages are never reached
/// through untrusted HTML, error pages, redirects, or GET form actions.
pub fn valid(u: &Url) -> bool {
    matches!(u.scheme(), "http" | "https")
        && u.host().is_some()
        && u.username().is_empty()
        && u.password().is_none()
        && u.as_str().len() <= 4096
}

pub fn link(base: &Url, relative: &str) -> Option<Url> {
    if relative.len() > 4096 {
        return None;
    }
    base.join(relative).ok().filter(valid)
}

// RFC 6761 section 6.3. Match a complete DNS label, including absolute
// spellings. Keep the original host for HTTP, SNI and the document origin.
fn localhost(host: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host);
    host.rsplit('.')
        .next()
        .is_some_and(|label| label.eq_ignore_ascii_case("localhost"))
}

pub fn address(input: &str) -> Option<Url> {
    let s = input.trim();
    if s.is_empty() || s.len() > 4096 || s.chars().any(char::is_control) {
        return None;
    }
    let authority = s.split(['/', '?', '#']).next()?;
    let candidate = if s.contains("://") {
        Url::parse(s).ok()?
    } else if s.starts_with("//") {
        Url::parse(&format!("https:{s}")).ok()?
    } else if !authority.contains(char::is_whitespace)
        && (authority.contains(['.', ':']) || localhost(authority))
    {
        let host = authority.split(':').next()?;
        let local = localhost(host)
            || host == "127.0.0.1"
            || host == "10.0.2.2"
            || authority.starts_with("[::1]");
        let scheme = if local { "http" } else { "https" };
        Url::parse(&format!("{scheme}://{s}")).ok()?
    } else {
        let mut url = Url::parse(SEARCH).ok()?;
        url.query_pairs_mut().append_pair("q", s);
        url
    };
    valid(&candidate).then_some(candidate)
}

#[derive(Debug)]
pub struct Response {
    pub url: Url,
    pub meta: Meta,
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
}

/// Navigation diagnostics shared with the inspector. Never retain credentials.
#[derive(Debug, Default, Clone)]
pub struct Meta {
    pub(crate) policy: crate::policy::Policy,
    pub cache_seconds: u32,
    pub redirects: Vec<(u16, String)>,
    pub headers: Vec<(String, String)>,
    /// Navigation-relative instant before submitting the final HTTP request.
    pub request_ms: u64,
    /// First byte available from the final server response.
    pub response_ms: u64,
    pub elapsed_ms: u64,
    pub protocol: String,
    pub reused: bool,
    /// The peer closed the first connection before a response byte arrived.
    pub retried: bool,
}

#[derive(Default)]
struct CachePolicy {
    forbid: bool,
    age: u32,
    ttl: Option<u32>,
}

impl CachePolicy {
    fn header(&mut self, name: &str, value: &str) {
        match name {
            "set-cookie" | "set-cookie2" | "www-authenticate" | "vary" => self.forbid = true,
            "age" => self.age = self.age.max(value.parse().unwrap_or(u32::MAX)),
            "pragma" if value.eq_ignore_ascii_case("no-cache") => self.forbid = true,
            "cache-control" => {
                for token in value.split(',') {
                    let (key, v) = token.trim().split_once('=').unwrap_or((token.trim(), ""));
                    match key.trim().to_ascii_lowercase().as_str() {
                        "no-store" | "no-cache" | "private" => self.forbid = true,
                        "max-age" => {
                            let n = v.trim().trim_matches('"').parse::<u32>().unwrap_or(0);
                            if self.ttl.replace(n).is_some() {
                                self.forbid = true;
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn seconds(&self) -> u32 {
        if self.forbid {
            return 0;
        }
        self.ttl.unwrap_or(0).saturating_sub(self.age).min(300)
    }
}

struct Head {
    status: u16,
    meta: Meta,
    length: Option<usize>,
    chunked: bool,
    close: bool,
    cors: cdn::Permission,
    encoding: String,
    content_type: String,
    location: String,
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn line(input: &mut impl BufRead, remaining: &mut usize) -> io::Result<String> {
    let mut buffer = Vec::new();
    let n = input
        .take((*remaining).min(MAX_LINE) as u64)
        .read_until(b'\n', &mut buffer)?;
    *remaining -= n;
    if buffer.pop() != Some(b'\n') {
        return Err(invalid("Incomplete or oversized HTTP header"));
    }
    if buffer.last() == Some(&b'\r') {
        buffer.pop();
    }
    if buffer.contains(&0) || buffer.contains(&b'\r') {
        return Err(invalid("Invalid HTTP header"));
    }
    Ok(String::from_utf8_lossy(&buffer).into_owned())
}

fn headers(input: &mut impl BufRead) -> io::Result<Head> {
    let mut remaining = MAX_HEADER;
    loop {
        let status = line(input, &mut remaining)?;
        let mut parts = status.split_ascii_whitespace();
        let protocol = parts.next().unwrap_or("");
        if !matches!(protocol, "HTTP/1.0" | "HTTP/1.1") {
            return Err(invalid("Unsupported HTTP version"));
        }
        let status = parts
            .next()
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|s| (100..=599).contains(s))
            .ok_or_else(|| invalid("Invalid HTTP status"))?;
        let mut head = Head {
            status,
            meta: Meta {
                protocol: protocol.into(),
                ..Default::default()
            },
            length: None,
            chunked: false,
            close: protocol == "HTTP/1.0",
            cors: Default::default(),
            encoding: String::new(),
            content_type: String::new(),
            location: String::new(),
        };
        let mut policy = CachePolicy::default();
        loop {
            let header = line(input, &mut remaining)?;
            if header.is_empty() {
                head.meta.cache_seconds = policy.seconds();
                break;
            }
            let (name, v) = header
                .split_once(':')
                .ok_or_else(|| invalid("Invalid HTTP header"))?;
            let v = v.trim();
            let name = name.to_ascii_lowercase();
            if name.trim() != name || name.is_empty() {
                return Err(invalid("Invalid HTTP field"));
            }
            policy.header(&name, v);
            if head.meta.headers.len() < 48
                && matches!(
                    name.as_str(),
                    "age"
                        | "date"
                        | "content-type"
                        | "content-length"
                        | "content-encoding"
                        | "transfer-encoding"
                        | "server"
                        | "vary"
                        | "content-language"
                        | "cache-control"
                        | "expires"
                        | "last-modified"
                        | "strict-transport-security"
                        | "x-content-type-options"
                )
            {
                head.meta
                    .headers
                    .push((name.clone(), v[..v.floor_char_boundary(384)].into()));
            }
            match name.as_str() {
                "connection" => {
                    head.close |= v.split(',').any(|t| t.trim().eq_ignore_ascii_case("close"))
                }
                "access-control-allow-origin" => head.cors.set(v),
                "content-length" => {
                    let n = v
                        .parse::<usize>()
                        .map_err(|_| invalid("Invalid Content-Length"))?;
                    if head.length.replace(n).is_some_and(|prev| prev != n) {
                        return Err(invalid("Conflicting Content-Length headers"));
                    }
                }
                "transfer-encoding" => {
                    if head.chunked || !v.eq_ignore_ascii_case("chunked") {
                        return Err(invalid("Unsupported Transfer-Encoding"));
                    }
                    head.chunked = true;
                }
                "content-security-policy" => head.meta.policy.header(v),
                "content-encoding" => head.encoding = v.to_ascii_lowercase(),
                "content-type" => head.content_type = v.to_ascii_lowercase(),
                "location" => head.location = v.into(),
                _ => {}
            }
        }
        if head.chunked && head.length.is_some() {
            return Err(invalid("Ambiguous HTTP framing"));
        }
        if status == 101 {
            return Err(invalid("Unsupported protocol upgrade"));
        }
        if status >= 200 {
            return Ok(head);
        }
    }
}

fn chunks(input: &mut impl BufRead, limit: usize) -> io::Result<Vec<u8>> {
    let mut remaining = MAX_HEADER;
    let mut data = vec![];
    loop {
        let line = line(input, &mut remaining)?;
        let len = usize::from_str_radix(line.split(';').next().unwrap_or("").trim(), 16)
            .map_err(|_| invalid("Invalid HTTP chunk length"))?;
        if len == 0 {
            break;
        }
        if len > limit - data.len() {
            return Err(oversize(limit));
        }
        let start = data.len();
        data.resize(start + len, 0);
        input.read_exact(&mut data[start..])?;
        let mut delimiter = [0; 2];
        input.read_exact(&mut delimiter)?;
        if &delimiter != b"\r\n" {
            return Err(invalid("Invalid HTTP chunk delimiter"));
        }
    }
    while !line(input, &mut remaining)?.is_empty() {}
    Ok(data)
}

fn oversize(limit: usize) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("Response exceeds {} KiB", limit.div_ceil(1024)),
    )
}

fn bounded(input: impl Read, limit: usize) -> io::Result<Vec<u8>> {
    let mut body = Vec::new();
    input.take(limit as u64 + 1).read_to_end(&mut body)?;
    if body.len() > limit {
        return Err(oversize(limit));
    }
    Ok(body)
}

#[cfg(test)]
fn read_body(input: &mut impl BufRead, head: &Head) -> io::Result<Vec<u8>> {
    let bytes = read_payload(input, head, MAX_BODY)?;
    decode_payload(bytes, head, MAX_BODY)
}

fn read_payload(input: &mut impl BufRead, head: &Head, limit: usize) -> io::Result<Vec<u8>> {
    if matches!(head.status, 204 | 205 | 304) {
        return Ok(Vec::new());
    }
    let bytes = if head.chunked {
        chunks(input, limit)?
    } else if let Some(n) = head.length {
        if n > limit {
            return Err(oversize(limit));
        }
        let mut bytes = vec![0; n];
        input.read_exact(&mut bytes)?;
        bytes
    } else {
        bounded(input, limit)?
    };
    Ok(bytes)
}

fn decode_payload(bytes: Vec<u8>, head: &Head, limit: usize) -> io::Result<Vec<u8>> {
    if matches!(head.status, 204 | 205 | 304) {
        return Ok(Vec::new());
    }
    match head.encoding.as_str() {
        "" | "identity" => Ok(bytes),
        "gzip" | "x-gzip" => bounded(MultiGzDecoder::new(bytes.as_slice()), limit),
        "deflate" => bounded(ZlibDecoder::new(bytes.as_slice()), limit)
            .or_else(|_| bounded(DeflateDecoder::new(bytes.as_slice()), limit)),
        // Exclude the optional non-RFC large window extension before
        // allocating its history. Standard Brotli windows are <= 16 MiB.
        "br" if bytes.first().is_some_and(|&n| n != 0x11) => bounded(
            brotli_decompressor::Decompressor::new(bytes.as_slice(), 16 * 1024),
            limit,
        ),
        _ => Err(invalid("Unsupported Content-Encoding")),
    }
}

enum Reply {
    Page(Response),
    Redirect(Url, u16, u32),
    DecodeError(io::Error),
}

pub(crate) fn is_mp4(mime: &str) -> bool {
    matches!(mime, "video/mp4" | "video/x-m4v" | "application/mp4")
}

fn request(
    mut stream: impl Read + Write,
    url: Url,
    start: Instant,
    started: &mut bool,
    initiator: Option<&str>,
    subresource: Option<usize>,
    [primary, fallback]: [&'static str; 2],
) -> io::Result<(Reply, bool)> {
    let path = &url[Position::BeforePath..Position::AfterQuery];
    let host = &url[Position::BeforeHost..Position::AfterPort];
    let cors = initiator.map_or_else(String::new, |page| format!("Origin: {page}\r\n"));
    let message = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: {USER_AGENT}\r\nAccept: text/html,application/xhtml+xml,text/plain;q=0.9,*/*;q=0.1\r\nAccept-Language: {primary},{fallback};q=0.8\r\nAccept-Encoding: gzip, deflate, br\r\n{cors}Connection: keep-alive\r\n\r\n"
    );
    let request_ms = start.elapsed().as_millis() as u64;
    stream.write_all(message.as_bytes())?;
    stream.flush()?;
    let mut input = BufReader::with_capacity(16 * 1024, stream);
    if input.fill_buf()?.is_empty() {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    *started = true;
    let response_ms = start.elapsed().as_millis() as u64;
    let mut head = headers(&mut input)?;
    head.meta.request_ms = request_ms;
    head.meta.response_ms = response_ms;
    if initiator.is_some_and(|s| !head.cors.allows(s)) {
        return Err(invalid("Origin is not allowed by the asset server"));
    }
    if matches!(head.status, 301 | 302 | 303 | 307 | 308) && !head.location.is_empty() {
        let mut next =
            link(&url, &head.location).ok_or_else(|| invalid("Invalid HTTP redirect"))?;
        if url.scheme() == "https" && next.scheme() != "https" {
            return Err(invalid("Redirect from HTTPS to HTTP was blocked"));
        }
        if next.fragment().is_none() {
            next.set_fragment(url.fragment());
        }
        // Do not read an arbitrary redirect body just to reuse a socket.
        let keep = !head.close && head.length == Some(0) && input.buffer().is_empty();
        return Ok((
            Reply::Redirect(next, head.status, head.meta.cache_seconds),
            keep,
        ));
    }
    // Only direct navigation to an MP4 gets the larger handoff budget.
    // An image, script or XHR cannot opt in by changing its Content-Type.
    let limit = subresource.unwrap_or_else(|| {
        let mime = head.content_type.split(';').next().unwrap_or("").trim();
        if head.status == 200 && is_mp4(mime) {
            MAX_MP4
        } else {
            MAX_BODY
        }
    });
    // Only a fully framed response can leave its stream in the idle pool.
    // A rejected or oversized *decoded* payload does not consume more I/O.
    let encoded = read_payload(&mut input, &head, limit.max(MAX_BODY))?;
    let keep = !head.close
        && (head.length.is_some() || head.chunked)
        && !matches!(head.status, 204 | 205 | 304)
        && input.buffer().is_empty();
    let body = match decode_payload(encoded, &head, limit) {
        Ok(body) if body.len() <= limit => body,
        Ok(_) => return Ok((Reply::DecodeError(oversize(limit)), keep)),
        Err(error) => return Ok((Reply::DecodeError(error), keep)),
    };
    Ok((
        Reply::Page(Response {
            url,
            meta: head.meta,
            status: head.status,
            content_type: head.content_type,
            body,
        }),
        keep,
    ))
}

// In addition to per-operation timeouts, stop trickling streams from holding
// the worker indefinitely, including during a TLS handshake.
struct Timed {
    socket: TcpStream,
    start: Instant,
}

impl Timed {
    fn check(&self) -> io::Result<()> {
        if self.start.elapsed() >= TOTAL_TIME {
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(())
    }
}

impl Read for Timed {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        self.check()?;
        loop {
            match self.socket.read(bytes) {
                // SO_RCVTIMEO may report TimedOut on Windows and WouldBlock
                // on Unix. Both are polling intervals within TOTAL_TIME.
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::Interrupted
                            | io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                    ) =>
                {
                    self.check()?;
                    std::thread::yield_now();
                }
                result => return result,
            }
        }
    }
}
impl Write for Timed {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.check()?;
        self.socket.write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}

fn connect(host: &str, port: u16, start: Instant, public: bool, retry: bool) -> io::Result<Timed> {
    let mut addresses: Vec<_> = if localhost(host) {
        vec![
            std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port)),
            std::net::SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, port)),
        ]
    } else {
        (host, port)
            .to_socket_addrs()
            .map_err(|e| io::Error::new(e.kind(), format!("DNS lookup for {host} failed ({e})")))?
            .take(8)
            .collect()
    };
    if public {
        addresses.retain(|a| cdn::public(a.ip()));
        if addresses.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "No public address for external asset",
            ));
        }
    }
    addresses.sort_by_key(|a| a.is_ipv6());
    // Prefer another address from the same family after an early close. A
    // fresh DNS answer still passes the external-resource filter above.
    if retry && addresses.len() > 1 && addresses[0].is_ipv4() == addresses[1].is_ipv4() {
        addresses.swap(0, 1);
    }
    let mut last = io::Error::new(io::ErrorKind::NotFound, "DNS: no address");
    for address in addresses.into_iter().take(4) {
        let remaining = TOTAL_TIME.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        match TcpStream::connect_timeout(&address, remaining.min(Duration::from_secs(6))) {
            Ok(socket) => {
                socket.set_read_timeout(Some(Duration::from_millis(500)))?;
                socket.set_write_timeout(Some(Duration::from_secs(10)))?;
                return Ok(Timed { socket, start });
            }
            Err(e) => {
                last = io::Error::new(
                    e.kind(),
                    format!("TCP connect to {host}:{port} failed ({e})"),
                )
            }
        }
    }
    Err(last)
}

fn tls(roots: RootCertStore) -> io::Result<Arc<ClientConfig>> {
    // Preflight the same provider as rustls before starting a handshake.
    getrandom::fill(&mut [0; 32])
        .map_err(|_| invalid("TLS: secure random source unavailable"))?;
    let provider = Arc::new(rustls_rustcrypto::provider());
    let verifier = certificates::verifier(roots, provider.clone()).map_err(io::Error::other)?;
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(io::Error::other)?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

#[cfg(test)]
pub fn fetch(url: Url) -> io::Result<Response> {
    fetch_with(url, None, configured)
}

pub fn resource(base: &Url, url: Url) -> io::Result<Response> {
    fetch_with(url, Some(base), configured)
}

fn configured() -> io::Result<Arc<ClientConfig>> {
    // Reuse the validated trust roots and rustls' own in-memory resumption
    // cache for navigations and images within this browser process only.
    static CONFIG: std::sync::OnceLock<Arc<ClientConfig>> = std::sync::OnceLock::new();
    if let Some(config) = CONFIG.get() {
        return Ok(config.clone());
    }
    let config = tls(certificates::roots().map_err(io::Error::other)?)?;
    Ok(CONFIG.get_or_init(|| config).clone())
}

fn fetch_with(
    url: Url,
    origin: Option<&Url>,
    configure: impl Fn() -> io::Result<Arc<ClientConfig>>,
) -> io::Result<Response> {
    fetch_using(
        &mut Client::new(crate::system_language()),
        url,
        origin,
        None,
        MAX_BODY,
        configure,
    )
}

fn fetch_using(
    client: &mut Client,
    mut url: Url,
    origin: Option<&Url>,
    initiator: Option<&str>,
    limit: usize,
    configure: impl Fn() -> io::Result<Arc<ClientConfig>>,
) -> io::Result<Response> {
    let start = Instant::now();
    let mut config = None;
    let mut visited = Vec::new();
    let mut redirects = Vec::new();
    let mut cache_seconds = 300;
    for _ in 0..8 {
        if !valid(&url) {
            return Err(invalid("Unsupported address"));
        }
        if origin.is_some_and(|base| base.origin() != url.origin()) {
            return Err(invalid("Cross-origin resource"));
        }
        if visited.contains(&url) {
            return Err(invalid("Redirect loop"));
        }
        visited.push(url.clone());
        if url.scheme() == "https" && config.is_none() {
            config = Some(configure()?);
        }
        let reply =
            client.exchange(url, start, config.clone(), initiator, origin.map(|_| limit))?;
        match reply {
            Reply::DecodeError(error) => return Err(error),
            Reply::Page(mut page) => {
                page.meta.redirects = redirects;
                page.meta.elapsed_ms = start.elapsed().as_millis() as u64;
                page.meta.cache_seconds = if page.status == 200 {
                    cache_seconds.min(page.meta.cache_seconds)
                } else {
                    0
                };
                return Ok(page);
            }
            Reply::Redirect(next, status, ttl) => {
                redirects.push((status, visited.last().unwrap().to_string()));
                cache_seconds = cache_seconds.min(ttl);
                url = next;
            }
        }
    }
    Err(invalid("Too many redirects"))
}

#[cfg(test)]
mod cache_tests {
    use super::*;
    #[test]
    fn inspector_omits_secrets_and_honors_private_and_expired_responses() {
        let inspect = |extra: &str| {
            let value =
                format!("HTTP/1.1 200 OK\r\nCache-Control: public, max-age=60\r\n{extra}\r\n\r\n");
            headers(&mut value.as_bytes()).unwrap().meta
        };
        assert_eq!(inspect("Age: 15").cache_seconds, 45);
        for field in [
            "Age: 90",
            "Age: invalid",
            "Cache-Control: No-Store",
            "Cache-Control: private",
            "Cache-Control: max-age=8",
            "Vary: *",
        ] {
            assert_eq!(inspect(field).cache_seconds, 0);
        }
        let cookie = inspect("Set-Cookie: private-value");
        assert_eq!(cookie.cache_seconds, 0);
        assert_eq!(cookie.headers.len(), 1);
        assert_eq!(cookie.headers[0].0, "cache-control");
    }
}
