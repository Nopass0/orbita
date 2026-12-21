//! One bounded HTTP/1.1 request per connection, inside the browser process.
//! Keep transport and URL validation here, including for redirects and forms.
use flate2::read::{DeflateDecoder, MultiGzDecoder, ZlibDecoder};
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned, pki_types::ServerName};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    sync::Arc,
    time::{Duration, Instant},
};
use url::{Position, Url};

#[cfg(test)]
mod tests;

const MAX_BODY: usize = 1536 * 1024;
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
        && (authority.contains(['.', ':']) || authority == "localhost")
    {
        let host = authority.split(':').next()?;
        let local = host == "localhost"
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
    pub scripts_blocked: bool,
    pub cache_seconds: u32,
    pub redirects: Vec<(u16, String)>,
    pub headers: Vec<(String, String)>,
    pub elapsed_ms: u64,
    pub protocol: String,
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
                            if self.ttl.replace(n).is_some() { self.forbid = true; }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn seconds(&self) -> u32 {
        if self.forbid { return 0; }
        self.ttl.unwrap_or(0).saturating_sub(self.age).min(300)
    }
}

struct Head {
    status: u16,
    meta: Meta,
    length: Option<usize>,
    chunked: bool,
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
            meta: Meta { protocol: protocol.into(), ..Default::default() },
            length: None,
            chunked: false,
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
            if name.trim() != name || name.is_empty() { return Err(invalid("Invalid HTTP field")); }
            policy.header(&name, v);
            if head.meta.headers.len() < 48 && matches!(name.as_str(), "age" | "date" |
                "content-type" | "content-length" | "content-encoding" | "transfer-encoding" |
                "server" | "vary" | "content-language" | "cache-control" | "expires" |
                "last-modified" | "strict-transport-security" | "x-content-type-options") {
                head.meta.headers.push((name.clone(), v[..v.floor_char_boundary(384)].into()));
            }
            match name.as_str() {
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
                "content-security-policy" => head.meta.scripts_blocked = true,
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

fn chunks(input: &mut impl BufRead) -> io::Result<Vec<u8>> {
    let mut remaining = MAX_HEADER;
    let mut data = vec![];
    loop {
        let line = line(input, &mut remaining)?;
        let len = usize::from_str_radix(line.split(';').next().unwrap_or("").trim(), 16)
            .map_err(|_| invalid("Invalid HTTP chunk length"))?;
        if len == 0 {
            break;
        }
        if len > MAX_BODY - data.len() {
            return Err(invalid("Document exceeds 1536 KiB"));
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

fn bounded(input: impl Read) -> io::Result<Vec<u8>> {
    let mut body = Vec::new();
    input.take(MAX_BODY as u64 + 1).read_to_end(&mut body)?;
    if body.len() > MAX_BODY {
        return Err(invalid("Document exceeds 1536 KiB"));
    }
    Ok(body)
}

fn read_body(input: &mut impl BufRead, head: &Head) -> io::Result<Vec<u8>> {
    if matches!(head.status, 204 | 205 | 304) {
        return Ok(Vec::new());
    }
    let bytes = if head.chunked {
        chunks(input)?
    } else if let Some(n) = head.length {
        if n > MAX_BODY {
            return Err(invalid("Document exceeds 1536 KiB"));
        }
        let mut bytes = vec![0; n];
        input.read_exact(&mut bytes)?;
        bytes
    } else {
        bounded(input)?
    };
    match head.encoding.as_str() {
        "" | "identity" => Ok(bytes),
        "gzip" | "x-gzip" => bounded(MultiGzDecoder::new(bytes.as_slice())),
        "deflate" => bounded(ZlibDecoder::new(bytes.as_slice()))
            .or_else(|_| bounded(DeflateDecoder::new(bytes.as_slice()))),
        _ => Err(invalid("Unsupported Content-Encoding")),
    }
}

enum Reply {
    Page(Response),
    Redirect(Url, u16, u32),
}

fn request(mut stream: impl Read + Write, url: Url) -> io::Result<Reply> {
    let path = &url[Position::BeforePath..Position::AfterQuery];
    let host = &url[Position::BeforeHost..Position::AfterPort];
    // Send a single TLS record / TCP write for the entire request.
    let message = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: OrbitaBrowser/1.0\r\nAccept: text/html,application/xhtml+xml,text/plain;q=0.9,*/*;q=0.1\r\nAccept-Language: ru,en;q=0.8\r\nAccept-Encoding: gzip, deflate\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(message.as_bytes())?;
    stream.flush()?;
    let mut input = BufReader::new(stream);
    let head = headers(&mut input)?;
    if matches!(head.status, 301 | 302 | 303 | 307 | 308) && !head.location.is_empty() {
        let mut next =
            link(&url, &head.location).ok_or_else(|| invalid("Invalid HTTP redirect"))?;
        if url.scheme() == "https" && next.scheme() != "https" {
            return Err(invalid("Redirect from HTTPS to HTTP was blocked"));
        }
        if next.fragment().is_none() {
            next.set_fragment(url.fragment());
        }
        return Ok(Reply::Redirect(next, head.status, head.meta.cache_seconds));
    }
    let body = read_body(&mut input, &head)?;
    Ok(Reply::Page(Response {
        url,
        meta: head.meta,
        status: head.status,
        content_type: head.content_type,
        body,
    }))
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
                Err(e) if matches!(e.kind(), io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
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

fn connect(host: &str, port: u16, start: Instant) -> io::Result<Timed> {
    let mut addresses: Vec<_> = (host, port).to_socket_addrs()?.take(8).collect();
    addresses.sort_by_key(|a| a.is_ipv6());
    let mut last = io::Error::new(io::ErrorKind::NotFound, "DNS: no address");
    for address in addresses.into_iter().take(4) {
        if start.elapsed() >= TOTAL_TIME {
            return Err(io::ErrorKind::TimedOut.into());
        }
        match TcpStream::connect_timeout(&address, Duration::from_secs(6)) {
            Ok(socket) => {
                socket.set_read_timeout(Some(Duration::from_millis(500)))?;
                socket.set_write_timeout(Some(Duration::from_secs(10)))?;
                return Ok(Timed { socket, start });
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn tls(roots: RootCertStore) -> io::Result<Arc<ClientConfig>> {
    // On Orbita getrandom uses its checked x86 RDRAND backend. Never substitute
    // a timestamp, weaker generator, or plaintext on a machine without entropy.
    getrandom::fill(&mut [0; 32])
        .map_err(|_| invalid("TLS: random source unavailable (RDRAND)"))?;
    let config = ClientConfig::builder_with_provider(rustls_rustcrypto::provider().into())
        .with_safe_default_protocol_versions()
        .map_err(io::Error::other)?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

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
    if let Some(config) = CONFIG.get() { return Ok(config.clone()); }
    let config = tls(RootCertStore::from_iter(
        webpki_roots::TLS_SERVER_ROOTS.iter().cloned(),
    ))?;
    Ok(CONFIG.get_or_init(|| config).clone())
}

fn fetch_with(
    mut url: Url,
    origin: Option<&Url>,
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
        let host = url.host_str().unwrap_or("").trim_matches(['[', ']']);
        let port = url
            .port_or_known_default()
            .ok_or_else(|| invalid("Invalid port"))?;
        let reply = if url.scheme() == "https" {
            let server = ServerName::try_from(host.to_string())
                .map_err(|_| invalid("TLS: invalid server name"))?;
            if config.is_none() {
                config = Some(configure()?);
            }
            let connection = ClientConnection::new(config.as_ref().unwrap().clone(), server)
                .map_err(io::Error::other)?;
            let stream = StreamOwned::new(connection, connect(host, port, start)?);
            request(stream, url)?
        } else {
            request(connect(host, port, start)?, url)?
        };
        match reply {
            Reply::Page(mut page) => {
                page.meta.redirects = redirects;
                page.meta.elapsed_ms = start.elapsed().as_millis() as u64;
                page.meta.cache_seconds = if page.status == 200 {
                    cache_seconds.min(page.meta.cache_seconds)
                } else { 0 };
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
            let value = format!("HTTP/1.1 200 OK\r\nCache-Control: public, max-age=60\r\n{extra}\r\n\r\n");
            headers(&mut value.as_bytes()).unwrap().meta
        };
        assert_eq!(inspect("Age: 15").cache_seconds, 45);
        for field in ["Age: 90", "Age: invalid", "Cache-Control: No-Store",
                      "Cache-Control: private", "Cache-Control: max-age=8", "Vary: *"] {
            assert_eq!(inspect(field).cache_seconds, 0);
        }
        let cookie = inspect("Set-Cookie: private-value");
        assert_eq!(cookie.cache_seconds, 0);
        assert_eq!(cookie.headers.len(), 1);
        assert_eq!(cookie.headers[0].0, "cache-control");
    }
}
