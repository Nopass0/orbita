//! RFC 6455 section 4. No cookies, redirects, compression or optional extensions.
use alloc::{format, string::String, vec::Vec};
use base64ct::{Base64, Encoding};
use orbita_web::{Address, BrowserClient};
use sha1::{Digest, Sha1};

const GUID: &[u8] = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
pub(super) const HEAD: usize = 16384;
pub(super) const ERROR: &str = "Сервер не подтвердил переход на WebSocket";
const PROTOCOLS: &str = "Некорректный список протоколов WebSocket";

fn token(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_\x60|~".contains(&b))
}

pub(super) struct Upgrade {
    accept: [u8; 28],
    offered: Vec<String>,
}

impl Upgrade {
    pub(super) fn request(
        url: &Address,
        origin: &Address,
        client: BrowserClient,
        offered: &[String],
        nonce: [u8; 16],
    ) -> Result<(Self, Vec<u8>), &'static str> {
        if offered.len() > 16
            || offered
                .iter()
                .enumerate()
                .any(|(i, s)| s.len() > 128 || !token(s) || offered[..i].contains(s))
        {
            return Err(PROTOCOLS);
        }
        let mut encoded = [0u8; 24];
        let key = Base64::encode(&nonce, &mut encoded).map_err(|_| ERROR)?;
        // The standard's fixed handshake challenge only. TLS authenticates the server.
        let digest = Sha1::new()
            .chain_update(key.as_bytes())
            .chain_update(GUID)
            .finalize();
        let mut accept = [0u8; 28];
        Base64::encode(&digest, &mut accept).map_err(|_| ERROR)?;
        let mut bytes = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nOrigin: https://{}\r\nUser-Agent: {}\r\n\
             Connection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: {key}\r\n",
            url.target(),
            url.authority(),
            origin.authority(),
            client.user_agent()
        );
        if !offered.is_empty() {
            bytes.push_str("Sec-WebSocket-Protocol: ");
            bytes.push_str(&offered.join(", "));
            bytes.push_str("\r\n");
        }
        bytes.push_str("\r\n");
        Ok((
            Self {
                accept,
                offered: offered.to_vec(),
            },
            bytes.into_bytes(),
        ))
    }

    pub(super) fn validate(&self, head: &[u8]) -> Result<String, &'static str> {
        let raw = core::str::from_utf8(head).map_err(|_| ERROR)?;
        let mut lines = raw.split("\r\n");
        let status = lines.next().ok_or(ERROR)?;
        if !(status == "HTTP/1.1 101" || status.starts_with("HTTP/1.1 101 "))
            || status.contains(char::is_control)
        {
            return Err(ERROR);
        }
        let mut connection = false;
        let mut upgrade = false;
        let mut valid = false;
        let mut selected = None;
        for line in lines {
            let (name, value) = line.split_once(':').ok_or(ERROR)?;
            if !token(name) || value.bytes().any(|b| b.is_ascii_control() && b != b'\t') {
                return Err(ERROR);
            }
            let v = value.trim_matches([' ', '\t']);
            if name.eq_ignore_ascii_case("connection") {
                for option in v.split(',') {
                    let token = option.trim_matches([' ', '\t']);
                    if token.eq_ignore_ascii_case("close") {
                        return Err(ERROR);
                    }
                    connection |= token.eq_ignore_ascii_case("upgrade");
                }
            } else if name.eq_ignore_ascii_case("upgrade") {
                if upgrade || !v.eq_ignore_ascii_case("websocket") {
                    return Err(ERROR);
                }
                upgrade = true;
            } else if name.eq_ignore_ascii_case("sec-websocket-accept") {
                if valid || v.as_bytes() != self.accept {
                    return Err(ERROR);
                }
                valid = true;
            } else if name.eq_ignore_ascii_case("sec-websocket-protocol") {
                if selected.is_some() || !self.offered.iter().any(|s| s == v) {
                    return Err(ERROR);
                }
                selected = Some(v);
            } else if name.eq_ignore_ascii_case("sec-websocket-extensions")
                || name.eq_ignore_ascii_case("transfer-encoding")
                || name.eq_ignore_ascii_case("content-length")
            {
                return Err(ERROR);
            }
        }
        if !connection || !upgrade || !valid || (selected.is_none() && !self.offered.is_empty()) {
            return Err(ERROR);
        }
        Ok(String::from(selected.unwrap_or_default()))
    }
}
