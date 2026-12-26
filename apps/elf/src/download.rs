//! Strict HTTPS downloads of pinned port artifacts. The only URLs accepted
//! by the CLI are compiled-in catalog entries. Follow only the release host's
//! signed asset handoff. No installation script or native binary ever runs
//! during a download.
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned, pki_types::ServerName};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    sync::Arc,
    time::Duration,
};

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

// This host is used only for the pinned Linux build, never a mutable
// "current" redirect. A catalog pin also verifies byte count and SHA-256.
fn chrome_package(path: &str) -> bool {
    let Some((version, revision)) = path
        .strip_prefix("linux/chrome/deb/pool/main/g/google-chrome-stable/google-chrome-stable_")
        .and_then(|s| s.strip_suffix("_amd64.deb"))
        .and_then(|s| s.split_once('-'))
    else {
        return false;
    };
    let number = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    let mut parts = version.split('.');
    number(revision)
        && (0..4).all(|_| parts.next().is_some_and(number))
        && parts.next().is_none()
}

pub fn location(url: &str) -> io::Result<(&str, &str)> {
    let (host, path) = url
        .strip_prefix("https://")
        .and_then(|s| s.split_once('/'))
        .ok_or_else(|| invalid("HTTPS URL required"))?;
    if !matches!(
        host,
        "dl-cdn.alpinelinux.org"
            | "registry.npmjs.org"
            | "distfiles.alpinelinux.org"
            | "github.com"
            | "nodejs.org"
            | "codeload.github.com"
            | "static.crates.io"
            | "deb.debian.org"
            | "dl.google.com"
    ) || (host == "dl.google.com" && !chrome_package(path))
        || path.is_empty()
        || path
            .bytes()
            .any(|b| !b.is_ascii_graphic() || b == b'#' || b == b'\\')
    {
        return Err(invalid("unknown package location"));
    }
    Ok((host, path))
}

fn line(r: &mut impl BufRead, budget: &mut u64) -> io::Result<String> {
    let mut buf = String::new();
    let n = r.take((*budget).min(8192)).read_line(&mut buf)? as u64;
    if !buf.ends_with("\r\n") {
        return Err(invalid("short or oversized HTTP header"));
    }
    *budget -= n;
    buf.truncate(buf.len() - 2);
    Ok(buf)
}

fn transfer(
    r: &mut impl BufRead,
    mut size: u64,
    sink: &mut impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<()> {
    while size != 0 {
        let bytes = r.fill_buf()?;
        if bytes.is_empty() {
            return Err(invalid("truncated artifact"));
        }
        let count = bytes.len().min(size as usize);
        sink(&bytes[..count])?;
        r.consume(count);
        size -= count as u64;
    }
    Ok(())
}

enum Answer {
    Complete { keep: bool },
    Moved(String),
}

/// Only a catalogued GitHub release can point to a signed asset. Reject
/// additional redirects and avoid printing the query string in diagnostics.
fn release_location<'a>(from: &str, url: &'a str) -> io::Result<(&'static str, &'a str)> {
    let path = url
        .strip_prefix("https://release-assets.githubusercontent.com/")
        .filter(|p| {
            from == "github.com"
                && p.starts_with("github-production-release-asset/")
                && p.bytes()
                    .all(|b| b.is_ascii_graphic() && b != b'#' && b != b'\\')
        })
        .ok_or_else(|| invalid("unexpected release location"))?;
    Ok(("release-assets.githubusercontent.com", path))
}

/// Bound both the HTTP metadata and the decompressor input. Preserve the
/// exact artifact bytes, including gzip framing, for the digest check.
fn response(
    mut r: impl BufRead,
    expected: u64,
    mut sink: impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<Answer> {
    let mut budget = 32768;
    let status = line(&mut r, &mut budget)?;
    let mut fields = status.split_whitespace();
    let mut keep = match fields.next() {
        Some("HTTP/1.1") => true,
        Some("HTTP/1.0") => false,
        _ => return Err(invalid("package server protocol")),
    };
    let moved = match fields.next() {
        Some("200") => false,
        Some("302" | "307") => true,
        Some(code) if code.len() == 3 && code.bytes().all(|b| b.is_ascii_digit()) => {
            return Err(io::Error::other(format!("package server status {code}")));
        }
        _ => return Err(invalid("package server status")),
    };
    let mut next = None;
    let mut chunked = false;
    let mut length = None;
    loop {
        let s = line(&mut r, &mut budget)?;
        if s.is_empty() {
            break;
        }
        let (key, value) = s.split_once(':').ok_or_else(|| invalid("bad HTTP field"))?;
        let value = value.trim();
        match key.to_ascii_lowercase().as_str() {
            "location" if moved => {
                if next.replace(value.to_owned()).is_some() {
                    return Err(invalid("multiple locations"));
                }
            }
            "connection"
                if value
                    .split(',')
                    .any(|part| part.trim().eq_ignore_ascii_case("close")) =>
            {
                keep = false
            }
            "transfer-encoding" if !chunked && value.eq_ignore_ascii_case("chunked") => {
                chunked = true
            }
            "content-length" if length.is_none() => {
                length = Some(value.parse::<u64>().map_err(|_| invalid("bad length"))?)
            }
            "transfer-encoding" | "content-length" => {
                return Err(invalid("ambiguous transfer framing"));
            }
            "content-encoding" if !value.eq_ignore_ascii_case("identity") => {
                return Err(invalid("unexpected encoding"));
            }
            _ => {}
        }
    }
    if moved {
        return Ok(Answer::Moved(
            next.ok_or_else(|| invalid("missing release location"))?,
        ));
    }
    if !chunked {
        if length != Some(expected) {
            return Err(invalid("wrong artifact length"));
        }
        transfer(&mut r, expected, &mut sink)?;
        return Ok(Answer::Complete { keep });
    }
    if length.is_some() {
        return Err(invalid("ambiguous length"));
    }
    let mut remaining = expected;
    let mut meta_limit = 4 << 20;
    loop {
        let size = line(&mut r, &mut meta_limit)?;
        let size = size.split(';').next().unwrap();
        let count = u64::from_str_radix(size, 16).map_err(|_| invalid("invalid chunk size"))?;
        if count == 0 {
            while !line(&mut r, &mut budget)?.is_empty() {}
            return if remaining == 0 {
                Ok(Answer::Complete { keep })
            } else {
                Err(invalid("short artifact"))
            };
        }
        remaining = remaining
            .checked_sub(count)
            .ok_or_else(|| invalid("oversized artifact"))?;
        transfer(&mut r, count, &mut sink)?;
        if !line(&mut r, &mut meta_limit)?.is_empty() {
            return Err(invalid("bad chunk terminator"));
        }
    }
}

type Transport = BufReader<StreamOwned<ClientConnection, TcpStream>>;

pub struct Client {
    config: Arc<ClientConfig>,
    reuse: Option<(String, Transport)>,
}
impl Client {
    pub fn new() -> io::Result<Self> {
        getrandom::fill(&mut [0; 32]).map_err(|_| invalid("TLS: secure random source unavailable"))?;
        let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let cfg = ClientConfig::builder_with_provider(rustls_rustcrypto::provider().into())
            .with_safe_default_protocol_versions()
            .map_err(io::Error::other)?
            .with_root_certificates(roots)
            .with_no_client_auth();
        Ok(Self {
            config: Arc::new(cfg),
            reuse: None,
        })
    }

    fn connect(&self, host: &str) -> io::Result<Transport> {
        let mut last = io::Error::new(io::ErrorKind::NotFound, "no server IPv4 address");
        for address in (host, 443)
            .to_socket_addrs()
            .map_err(|e| io::Error::new(e.kind(), format!("resolve {host}: {e}")))?
            .filter(|a| a.is_ipv4())
            .take(4)
        {
            let tcp = match TcpStream::connect_timeout(&address, Duration::from_secs(8)) {
                Ok(s) => s,
                Err(e) => {
                    last = e;
                    continue;
                }
            };
            tcp.set_read_timeout(Some(Duration::from_secs(30)))?;
            tcp.set_write_timeout(Some(Duration::from_secs(15)))?;
            let name =
                ServerName::try_from(host.to_owned()).map_err(|_| invalid("bad DNS name"))?;
            let session =
                ClientConnection::new(self.config.clone(), name).map_err(io::Error::other)?;
            return Ok(BufReader::with_capacity(
                65536,
                StreamOwned::new(session, tcp),
            ));
        }
        Err(last)
    }

    fn request(
        &mut self,
        host: &str,
        path: &str,
        size: u64,
        output: &mut impl Write,
    ) -> io::Result<Answer> {
        let cached = self.reuse.take().filter(|(server, _)| server == host);
        let mut retry = cached.is_some();
        let mut conn = if let Some((_, conn)) = cached {
            conn
        } else {
            self.connect(host)?
        };
        loop {
            let mut started = false;
            let result = (|| {
                let stream = conn.get_mut();
                write!(
                    stream,
                    "GET /{path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: Orbita/1.0\r\nAccept-Encoding: identity\r\nConnection: keep-alive\r\n\r\n"
                )?;
                stream.flush()?;
                response(&mut conn, size, |chunk| {
                    started = true;
                    output.write_all(chunk)
                })
            })();
            match result {
                Ok(answer) => {
                    if matches!(&answer, Answer::Complete { keep: true })
                        && conn.buffer().is_empty()
                    {
                        self.reuse = Some((host.to_owned(), conn));
                    }
                    return Ok(answer);
                }
                Err(_) if retry && !started => {
                    // The peer may have timed out its idle socket. Only an
                    // idempotent GET with zero output can be restarted.
                    retry = false;
                    conn = self.connect(host)?;
                }
                Err(e) => return Err(e),
            }
        }
    }

    pub fn get(&mut self, url: &str, size: u64, output: &mut impl Write) -> io::Result<()> {
        let (host, path) = location(url)?;
        if let Answer::Moved(next) = self.request(host, path, size, output)? {
            let (asset, path) = release_location(host, &next)?;
            if let Answer::Moved(_) = self.request(asset, path, size, output)? {
                return Err(invalid("unexpected second redirect"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_download_is_limited_to_the_release_provider() {
        let url = "https://release-assets.githubusercontent.com/github-production-release-asset/id/file?a=1&b=2";
        assert!(release_location("github.com", url).is_ok());
        assert!(release_location("deb.debian.org", url).is_err());
        assert!(release_location("github.com", &url.replace(".com/", ".com.evil/")).is_err());
        assert!(release_location("github.com", &format!("{url}\r\nOther: 1")).is_err());
        assert!(location(url).is_err());
        let moved = b"HTTP/1.1 302 Found\r\nLocation: asset\r\nContent-Length: 0\r\n\r\n";
        assert!(matches!(response(&moved[..],10,|_|panic!()),Ok(Answer::Moved(s)) if s=="asset"));
    }

    #[test]
    fn pooled_transport_reads_exactly_one_response_at_a_time() {
        let mut input=&b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\nAHTTP/1.1 200 OK\r\nConnection: Close\r\nTransfer-Encoding: chunked\r\n\r\n1\r\nB\r\n0\r\n\r\n"[..];
        let mut bytes = Vec::new();
        for keep in [true, false] {
            let answer = response(&mut input, 1, |part| {
                bytes.extend_from_slice(part);
                Ok(())
            })
            .unwrap();
            assert!(matches!(answer,Answer::Complete{keep:k} if k==keep));
        }
        assert_eq!(bytes, b"AB");
        assert!(input.is_empty());
    }

    #[test]
    fn only_versioned_chrome_debs_are_eligible_for_the_catalog() {
        let prefix = "https://dl.google.com/linux/chrome/deb/pool/main/g/google-chrome-stable/google-chrome-stable_";
        assert!(location(&format!("{prefix}159.0.8154.112-1_amd64.deb")).is_ok());
        for suffix in [
            "current_amd64.deb",
            "1.2.3.4-1_arm64.deb",
            "1.2.3.4-1_amd64.deb?file",
            "1/other_amd64.deb",
            "1.2.3.4-_amd64.deb",
            "1..3.4-1_amd64.deb",
            "1.2.3-1_amd64.deb",
            "1.2.3.4.5-1_amd64.deb",
            "1.2.3.4-1-2_amd64.deb",
        ] {
            assert!(location(&format!("{prefix}{suffix}")).is_err());
        }
        assert!(location("https://dl.google.com/other.exe").is_err());
    }

    #[test]
    fn no_redirect_ambiguous_length_or_short_package() {
        for msg in [
            "HTTP/1.1 301 Redirect\r\n\r\nabc",
            "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nContent-Length: 3\r\n\r\nabc",
            "HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nab",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nabcd\r\n0\r\n\r\n",
        ] {
            assert!(response(msg.as_bytes(), 3, |_| Ok(())).is_err())
        }
        assert!(location("https://registry.npmjs.org.evil.invalid/x").is_err());
    }
    #[test]
    fn body_can_cross_every_transport_buffer_boundary() {
        for msg in [
            "HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabc",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1\r\na\r\n2;ext=123\r\nbc\r\n0\r\n\r\n",
        ] {
            for cap in 1..12 {
                let mut data = vec![];
                response(BufReader::with_capacity(cap, msg.as_bytes()), 3, |b| {
                    data.write_all(b)
                })
                .unwrap();
                assert_eq!(data, b"abc");
            }
        }
    }
}
