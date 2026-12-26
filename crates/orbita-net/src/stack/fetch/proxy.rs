//! Opt-in, disposable online VM builds on networks requiring HTTP CONNECT.
//! The proxy, not a local HTTP server, resolves approved public names.
//! TLS still runs entirely in the guest and uses the original HTTP origin.
use super::Address;
use alloc::{format, vec::Vec};

const DENIED: &str = "Сайт не входит в профиль сетевого теста";
const INVALID: &str = "Некорректный ответ HTTPS-прокси";
const LIMIT: usize = 8192;

#[derive(Debug)]
pub(super) struct Tunnel {
    request: Vec<u8>,
    sent: usize,
    reply: Vec<u8>,
}

impl Tunnel {
    fn new(url: &Address, names: &str) -> Result<Self, &'static str> {
        let name = url.host();
        if !url.secure()
            || url.port() != 443
            || name.len() > 253
            || !name.contains('.')
            || name.ends_with(".localhost")
            || !name
                .rsplit('.')
                .next()
                .is_some_and(|s| s.bytes().any(|b| b.is_ascii_alphabetic()))
            || !name.split('.').all(|s| {
                (1..=63).contains(&s.len())
                    && !s.starts_with('-')
                    && !s.ends_with('-')
                    && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
            || !names.split(',').any(|n| n == name)
        {
            return Err(DENIED);
        }
        Ok(Self {
            request: format!("CONNECT {name}:443 HTTP/1.1\r\nHost: {name}:443\r\n\r\n")
                .into_bytes(),
            sent: 0,
            reply: Vec::new(),
        })
    }

    fn feed(&mut self, bytes: &[u8]) -> Result<bool, &'static str> {
        if bytes.len() > LIMIT - self.reply.len() {
            return Err(INVALID);
        }
        let start = self.reply.len().saturating_sub(3);
        self.reply.extend_from_slice(bytes);
        let Some(at) = self.reply[start..]
            .windows(4)
            .position(|s| s == b"\r\n\r\n")
        else {
            return Ok(false);
        };
        let status = self.reply.split(|b| *b == b'\r').next().unwrap_or_default();
        if status.len() < 12
            || !matches!(&status[..9], b"HTTP/1.0 " | b"HTTP/1.1 ")
            || status.get(12).is_some_and(|b| *b != b' ')
        {
            return Err(INVALID);
        }
        match &status[9..12] {
            // A successful response cannot contain TLS data yet. A denial
            // may carry a body in the same TCP segment; never display it.
            b"200" if start + at + 4 == self.reply.len() => Ok(true),
            b"200" => Err(INVALID),
            b"403" => Err("Прокси запретил соединение с сайтом"),
            b"407" => Err("Прокси требует входа"),
            _ => Err("Прокси не открыл соединение с сайтом"),
        }
    }

    #[cfg(all(target_os = "uefi", feature = "https-egress-probe"))]
    pub(super) fn begin(
        net: &mut super::NetworkStack,
        url: &Address,
    ) -> Result<(super::Endpoint, Self), &'static str> {
        let tunnel = Self::new(url, env!("ORBITA_HTTPS_PROXY_HOSTS"))?;
        let proxy = env!("ORBITA_HTTPS_PROXY_ADDR")
            .parse::<core::net::SocketAddrV4>()
            .map_err(|_| DENIED)?;
        let stream = net.fetch_connect(super::Ipv4Address(proxy.ip().octets()), proxy.port())?;
        Ok((stream, tunnel))
    }

    #[cfg(all(target_os = "uefi", feature = "https-egress-probe"))]
    pub(super) fn poll(
        &mut self,
        net: &mut super::NetworkStack,
        id: usize,
    ) -> Result<bool, &'static str> {
        if self.sent < self.request.len() {
            let size = (self.request.len() - self.sent)
                .min(net.tcp_send_space(id))
                .min(crate::tcp_flow::MSS);
            if size > 0 && net.tcp_send(id, &self.request[self.sent..self.sent + size]) {
                self.sent += size;
            }
            return Ok(false);
        }
        let mut buf = [0; 1024];
        let n = net.tcp_read(id, &mut buf);
        if n == 0 && net.tcp_eof(id) == Some(true) {
            return Err("Прокси закрыл соединение");
        }
        self.feed(&buf[..n])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HOST: &str = "pypi.org";

    fn sample() -> Tunnel {
        Tunnel::new(
            &Address::parse("https://pypi.org/project/requests/?v=1").unwrap(),
            HOST,
        )
        .unwrap()
    }

    #[test]
    fn only_the_absolute_dns_authority_leaves_tls() {
        let t = sample();
        assert_eq!(t.sent, 0);
        assert_eq!(
            t.request,
            b"CONNECT pypi.org:443 HTTP/1.1\r\nHost: pypi.org:443\r\n\r\n"
        );
        for url in [
            "https://a.pypi.org/",
            "https://pypi.org.test/",
            "https://pypi.org:8888/",
            "http://pypi.org/",
            "https://127.0.0.1/",
            "https://a.localhost/",
        ] {
            let address = Address::parse(url).unwrap();
            assert!(Tunnel::new(&address, "pypi.org,127.0.0.1,a.localhost").is_err());
        }
    }

    #[test]
    fn fragmented_proxy_reply_precedes_any_tls_data() {
        let reply = b"HTTP/1.1 200 Connection established\r\nProxy-Agent: Example\r\n\r\n";
        for n in 0..reply.len() {
            let mut tunnel = sample();
            assert!(!tunnel.feed(&reply[..n]).unwrap());
            assert!(tunnel.feed(&reply[n..]).unwrap());
        }
        assert_eq!(
            sample().feed(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 6\r\n\r\ndenied"),
            Err("Прокси запретил соединение с сайтом")
        );
        for data in [
            b"HTTP/1.1 200 OK\r\n\r\nx".as_slice(),
            b"HTTP/1.1 403 Forbidden\r\n\r\n",
            b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n",
            b"HTTP/1.1 2000\r\n\r\n",
            b"\r\n\r\n",
        ] {
            assert!(sample().feed(data).is_err());
        }
        assert!(sample().feed(&[b' '; LIMIT + 1]).is_err());
    }
}
