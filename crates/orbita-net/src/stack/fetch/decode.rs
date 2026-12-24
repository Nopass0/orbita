//! Incremental HTTP/1.0 and 1.1 response framing for a single GET request.
use super::{encoding::Coding, scope::DENIED};
use alloc::{string::String, vec::Vec};
use orbita_web::CorsOrigin;

const HEADERS: usize = 16 * 1024;
const BODY: usize = 2 * 1024 * 1024;
const INVALID: &str = "Некорректный ответ HTTP";
const LARGE: &str = "Размер ответа превышает 2 МиБ";

#[derive(Debug, Default, PartialEq, Eq)]
enum Framing {
    #[default]
    Headers,
    Fixed,
    UntilClose,
    ChunkSize,
    Chunk(usize),
    ChunkEnd,
    Trailers,
    Complete,
}

#[derive(Debug, Default)]
pub(super) struct Decoder {
    pub(super) status: u16,
    pub(super) content_type: String,
    pub(super) total: Option<usize>,
    pub(super) body: Vec<u8>,
    pub(super) encoding: Option<Coding>,
    pub(super) location: Option<String>,
    origin: Option<CorsOrigin>,
    pub(super) reusable: bool,
    interim: u8,
    framing: Framing,
    line: Vec<u8>,
    trailer_bytes: usize,
}

impl Decoder {
    pub(super) fn with_origin(origin: Option<CorsOrigin>) -> Self {
        Self {
            origin,
            ..Self::default()
        }
    }

    fn headers(&mut self) -> Result<(), &'static str> {
        let text = core::str::from_utf8(&self.line[..self.line.len() - 4]).map_err(|_| INVALID)?;
        let mut lines = text.split("\r\n");
        let mut status = lines.next().ok_or(INVALID)?.split_whitespace();
        let version = status.next();
        if !matches!(version, Some("HTTP/1.0" | "HTTP/1.1")) {
            return Err(INVALID);
        }
        self.status = status
            .next()
            .filter(|s| s.len() == 3)
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|n| (200..600).contains(n) || matches!(n, 100 | 102 | 103))
            .ok_or(INVALID)?;
        let mut chunked = false;
        let mut persistent = version == Some("HTTP/1.1") && self.status == 200 && self.interim==0;
        let mut allowed = false;
        let mut typed = false;
        for line in lines {
            let (key, value) = line.split_once(':').ok_or(INVALID)?;
            if key.is_empty()
                || !key.bytes().all(|b| b.is_ascii_graphic())
                || value.bytes().any(|b| b.is_ascii_control() && b != b'\t')
            {
                return Err(INVALID);
            }
            if self.status >= 200
                && let Some(origin) = &self.origin
            {
                if key.eq_ignore_ascii_case("Access-Control-Allow-Origin") {
                    if allowed || !origin.permits(value) {
                        return Err(DENIED);
                    }
                    allowed = true;
                } else if key.eq_ignore_ascii_case("Content-Type") {
                    if typed {
                        return Err(INVALID);
                    }
                    typed = true;
                }
            }
            let value = value.trim();
            if key.eq_ignore_ascii_case("Connection") {
                persistent &= value.split(',').all(|v| v.trim().eq_ignore_ascii_case("keep-alive"));
            } else if key.eq_ignore_ascii_case("Upgrade")
                || key.eq_ignore_ascii_case("Proxy-Connection")
                || key.eq_ignore_ascii_case("WWW-Authenticate")
                || key.eq_ignore_ascii_case("Set-Cookie") {
                persistent = false;
            } else if key.eq_ignore_ascii_case("Content-Length") {
                if self.total.is_some() || !value.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(INVALID);
                }
                let n = value.parse::<usize>().map_err(|_| INVALID)?;
                if n > BODY {
                    return Err(LARGE);
                }
                self.total = Some(n);
            } else if key.eq_ignore_ascii_case("Location")
                && matches!(self.status, 301 | 302 | 303 | 307 | 308)
            {
                if self.location.is_some()
                    || value.is_empty()
                    || value.len() > orbita_web::URL_LIMIT
                {
                    return Err(INVALID);
                }
                self.location = Some(String::from(value));
            } else if key.eq_ignore_ascii_case("Content-Type") {
                self.content_type = String::from(value);
            } else if key.eq_ignore_ascii_case("Transfer-Encoding") {
                if chunked || !value.eq_ignore_ascii_case("chunked") {
                    return Err("Неподдерживаемая передача HTTP");
                }
                chunked = true;
            } else if key.eq_ignore_ascii_case("Content-Encoding") {
                if self.encoding.is_some() {
                    return Err(INVALID);
                }
                self.encoding = Some(Coding::parse(value)?);
            }
        }
        if chunked && self.total.is_some() {
            return Err(INVALID);
        }
        if self.status < 200 {
            if self.interim >= 4 || self.total.is_some() || chunked {
                return Err(INVALID);
            }
            self.interim += 1;
            self.content_type.clear();
            self.encoding = None;
            return Ok(());
        }
        // Interim and trailer fields cannot grant access. Reject before
        // the first byte of an unapproved body enters the decoder buffer.
        if self.origin.is_some() && !allowed {
            return Err(DENIED);
        }
        if matches!(self.status, 204 | 304) {
            self.encoding = None;
        }
        self.reusable = persistent && (chunked || self.total.is_some()) && self.origin.is_none();
        self.framing = match (self.status, chunked, self.total) {
            (204 | 304, _, _) | (_, _, Some(0)) => Framing::Complete,
            (_, true, _) => Framing::ChunkSize,
            (_, _, Some(_)) => Framing::Fixed,
            _ => Framing::UntilClose,
        };
        Ok(())
    }

    pub(super) fn untouched(&self) -> bool {
        self.status == 0 && self.line.is_empty() && self.framing == Framing::Headers
    }

    /// Consume a bounded receive slice. Never allocate using an unchecked size.
    pub(super) fn feed(&mut self, mut input: &[u8], eof: bool) -> Result<bool, &'static str> {
        while !input.is_empty() {
            match self.framing {
                Framing::Complete => return Err(INVALID),
                Framing::Headers | Framing::ChunkSize | Framing::ChunkEnd | Framing::Trailers => {
                    if self.line.len() >= HEADERS {
                        return Err("Заголовки HTTP превышают 16 КиБ");
                    }
                    self.line.push(input[0]);
                    input = &input[1..];
                    if self.framing == Framing::Headers {
                        if !self.line.ends_with(b"\r\n\r\n") {
                            continue;
                        }
                        self.headers()?;
                    } else {
                        if !self.line.ends_with(b"\r\n") {
                            continue;
                        }
                        let line = &self.line[..self.line.len() - 2];
                        match self.framing {
                            Framing::ChunkSize => {
                                let digits = line.split(|b| *b == b';').next().ok_or(INVALID)?;
                                if !digits.iter().all(u8::is_ascii_hexdigit) {
                                    return Err(INVALID);
                                }
                                let hex = core::str::from_utf8(digits).map_err(|_| INVALID)?;
                                let n = usize::from_str_radix(hex, 16).map_err(|_| INVALID)?;
                                if n > BODY - self.body.len() {
                                    return Err(LARGE);
                                }
                                self.framing = if n == 0 {
                                    Framing::Trailers
                                } else {
                                    Framing::Chunk(n)
                                };
                            }
                            Framing::ChunkEnd if line.is_empty() => {
                                self.framing = Framing::ChunkSize
                            }
                            Framing::Trailers => {
                                self.trailer_bytes += self.line.len();
                                if self.trailer_bytes > HEADERS {
                                    return Err(INVALID);
                                }
                                if line.is_empty() {
                                    self.framing = Framing::Complete;
                                } else if !line.contains(&b':') {
                                    return Err(INVALID);
                                }
                            }
                            _ => return Err(INVALID),
                        }
                    }
                    self.line.clear();
                }
                Framing::Fixed | Framing::UntilClose | Framing::Chunk(_) => {
                    let n = match self.framing {
                        Framing::Fixed => input.len().min(self.total.unwrap() - self.body.len()),
                        Framing::Chunk(remaining) => input.len().min(remaining),
                        _ => input.len(),
                    };
                    if n > BODY - self.body.len() {
                        return Err(LARGE);
                    }
                    self.body.extend_from_slice(&input[..n]);
                    input = &input[n..];
                    match self.framing {
                        Framing::Fixed if self.total == Some(self.body.len()) => {
                            self.framing = Framing::Complete
                        }
                        Framing::Chunk(left) if n == left => self.framing = Framing::ChunkEnd,
                        Framing::Chunk(left) => self.framing = Framing::Chunk(left - n),
                        _ => {}
                    }
                }
            }
        }
        if eof && self.framing == Framing::UntilClose {
            self.framing = Framing::Complete;
        }
        if eof && self.framing != Framing::Complete {
            return Err("Обрыв ответа HTTP");
        }
        Ok(self.framing == Framing::Complete)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn split_chunk_headers_extensions_trailers_and_binary() {
        let raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: a/b\r\n\r\n4;foo\r\na\0bc\r\n3\r\ndef\r\n0\r\nX-Final: ok\r\n\r\n";
        for split in 0..=raw.len() {
            let mut d = Decoder::default();
            d.feed(&raw[..split], false).unwrap();
            assert!(d.feed(&raw[split..], true).unwrap());
            assert_eq!(d.status, 200);
            assert_eq!(d.content_type, "a/b");
            assert_eq!(d.body, b"a\0bcdef");
        }
    }

    #[test]
    fn rejects_ambiguous_incomplete_and_oversized_results() {
        for wire in [
            "HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nhi",
            "HTTP/1.1 200 OK\r\nContent-Length: 2097153\r\n\r\n",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Length: 0\r\n\r\n",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n200001\r\n",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n",
            "HTTP/1.1 200 OK\r\nContent-Encoding: gzip, deflate\r\n\r\n",
            "HTTP/1.1 200 OK\r\nContent-Encoding: identity\r\nContent-Encoding: gzip\r\n\r\n",
        ] {
            assert!(Decoder::default().feed(wire.as_bytes(), true).is_err());
        }
        assert!(
            Decoder::default()
                .feed(&vec![b'x'; HEADERS + 1], false)
                .is_err()
        );
        let mut d = Decoder::default();
        assert!(
            !d.feed(b"HTTP/1.0 404 Not Found\r\n\r\nmissing", false)
                .unwrap()
        );
        assert!(d.feed(b"", true).unwrap());
        assert_eq!(d.body, b"missing");
    }
}
