//! Incremental HTTP/1.0 and 1.1 response framing for a single request.
use super::encoding::Coding;
use alloc::{string::String, vec::Vec};
use orbita_web::network::{CORS_DUPLICATE, CORS_MISMATCH, CORS_MISSING};
use orbita_web::{ByteRange, ContentRange, CorsOrigin};

const HEADERS: usize = 16 * 1024;
const BODY: usize = orbita_web::HTTP_BODY_BYTES;
pub(super) const SCRIPT_LARGE: &str = "Превышен размер внешнего скрипта";

#[cfg(test)]
mod scripts;

// Matches orbita_apk::MAX_APK. The transport does not depend on DEX or ZIP.
// The browser still validates the ZIP directory before offering a download.
const APK_BODY: usize = 8 * 1024 * 1024;
const APK_LARGE: &str = "Размер APK превышает 8 МиБ";
const INVALID: &str = "Некорректный ответ HTTP";
const LARGE: &str = "Размер ответа превышает 2 МиБ";

// Exposed response names and preflight lists use the same HTTP token syntax.
pub(super) fn cors_token(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_|~\x60".contains(&b))
}

#[derive(Debug, Default, PartialEq, Eq)]
enum Apk {
    #[default]
    Disabled,
    Navigation,
    Filename,
    Framed,
}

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
    pub(super) policy: super::cache::Policy,
    pub(super) hints: super::client::Hints,
    pub(super) hsts: Option<super::hsts::Policy>,
    pub(super) content_type: String,
    pub(super) total: Option<usize>,
    pub(super) body: Vec<u8>,
    counted: Option<usize>,
    pub(super) encoding: Option<Coding>,
    pub(super) location: Option<String>,
    pub(super) preflight: Option<super::preflight::Permit>,
    origin: Option<CorsOrigin>,
    pub(super) reusable: bool,
    pub(super) range: Option<ByteRange>,
    pub(super) content_range: Option<ContentRange>,
    partial_length: Option<usize>,
    apk: Apk,
    script: Option<usize>,
    attachment: bool,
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

    /// Completing the final frame and checking its headers are both required.
    pub(super) fn approved_fetch(&self) -> bool {
        self.framing == Framing::Complete
            && self.location.is_none()
            && self.preflight.as_ref().is_some_and(|p| p.granted())
    }

    /// Only a typed browser request can opt in. Final response headers
    /// must also qualify before a single byte enters the body buffer.
    pub(super) fn browser_script(&mut self, max_bytes: usize) {
        self.script =
            (max_bytes > BODY).then_some(max_bytes.min(orbita_web::LARGE_CLASSIC_SCRIPT_BYTES));
    }

    pub(super) fn script_limit(&self) -> Option<usize> {
        self.script
    }

    /// Discard incoming bytes immediately after validating HTTP framing.
    pub(super) fn measure(&mut self) {
        self.counted = Some(0);
    }

    pub(super) fn received(&self) -> usize {
        self.counted.unwrap_or_else(|| self.body.len())
    }

    /// Called only for a top-level browser GET, after redirect resolution.
    /// An extension in the query string or Content-Disposition never counts.
    pub(super) fn browser_navigation(&mut self, target: &str) {
        let path = target.split('?').next().unwrap_or("");
        self.apk = if path
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("apk"))
        {
            Apk::Filename
        } else {
            Apk::Navigation
        };
    }

    /// Classify a top-level response from the final headers. The address or
    /// an interim hint cannot turn navigation into a desktop download.
    pub(super) fn downloading(&self) -> bool {
        // Only browser_navigation leaves Disabled. A fetch() response,
        // subresource, media range or package check never owns a toast,
        // even if a CDN sends an attachment header or binary MIME type.
        if self.apk == Apk::Disabled || self.status != 200 || self.framing == Framing::Headers {
            return false;
        }
        if self.attachment {
            return true;
        }
        let mime = self.content_type.split(';').next().unwrap_or("").trim();
        [
            "application/octet-stream",
            "binary/octet-stream",
            "application/zip",
            "application/x-zip-compressed",
            "application/gzip",
            "application/x-tar",
            "application/x-7z-compressed",
            "application/x-rar-compressed",
            "application/vnd.rar",
            "application/vnd.android.package-archive",
            "application/x-msdownload",
            "application/vnd.microsoft.portable-executable",
            "application/x-executable",
            "application/x-debian-package",
        ]
        .iter()
        .any(|kind| mime.eq_ignore_ascii_case(kind))
    }

    fn permits_apk(&self) -> bool {
        if self.status != 200
            || self.origin.is_some()
            || self.range.is_some()
            || !matches!(self.encoding, None | Some(Coding::Identity))
            || !matches!(self.apk, Apk::Navigation | Apk::Filename)
        {
            return false;
        }
        let mime = self.content_type.split(';').next().unwrap_or("").trim();
        mime.eq_ignore_ascii_case("application/vnd.android.package-archive")
            || self.apk == Apk::Filename
                && [
                    "application/octet-stream",
                    "application/zip",
                    "application/x-zip-compressed",
                ]
                .iter()
                .any(|name| mime.eq_ignore_ascii_case(name))
    }

    fn body_end(&self, n: usize) -> Result<usize, &'static str> {
        if let Some(bytes) = self.counted {
            return bytes.checked_add(n).ok_or(INVALID);
        }
        let (limit, error) = if self.apk == Apk::Framed {
            (APK_BODY, APK_LARGE)
        } else if let Some(bytes) = self.script {
            (bytes, SCRIPT_LARGE)
        } else {
            (BODY, LARGE)
        };
        self.body
            .len()
            .checked_add(n)
            .filter(|&size| size <= limit)
            .ok_or(error)
    }

    fn append_body(&mut self, bytes: &[u8]) -> Result<(), &'static str> {
        let end = self.body_end(bytes.len())?;
        if self.partial_length.is_some_and(|limit| end > limit) {
            return Err(INVALID);
        }
        if self.counted.is_some() {
            self.counted = Some(end);
            return Ok(());
        }
        let large_apk = self.apk == Apk::Framed && end > BODY;
        if large_apk && self.body.len() <= BODY
            && !self.body.iter().chain(bytes).take(4).copied().eq(*b"PK\x03\x04")
        {
            return Err(INVALID);
        }
        if self.body.capacity() < end {
            // Grow from bytes actually received. Doubling a capacity seeded
            // by an arbitrary packet length can overshoot even the body cap.
            // Only a checked APK crossing 2 MiB may reserve its full length.
            let target = if large_apk {
                self.total.unwrap_or_else(|| end.next_power_of_two())
            } else {
                let limit = self.script.unwrap_or(BODY);
                let bound = self.total.or(self.partial_length).unwrap_or(limit).min(limit);
                end.max(8).next_power_of_two().min(bound)
            };
            let extra = target.checked_sub(self.body.len()).ok_or(INVALID)?;
            self.body.try_reserve_exact(extra).map_err(|_| {
                if large_apk { "Недостаточно памяти для APK" }
                else { "Недостаточно памяти для ответа HTTP" }
            })?;
        }
        self.body.extend_from_slice(bytes);
        Ok(())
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
        let mut persistent = version == Some("HTTP/1.1") && self.status == 200 && self.interim == 0;
        let mut allowed = false;
        let mut typed = false;
        let mut duplicate_type = false;
        let mut grants = super::preflight::Grants::default();
        let mut saw_hsts = false;
        let mut content_range = None;
        let mut expose = false;
        let mut valid_names = true;
        for line in lines {
            let (key, value) = line.split_once(':').ok_or(INVALID)?;
            if key.is_empty()
                || !key.bytes().all(|b| b.is_ascii_graphic())
                || value.bytes().any(|b| b.is_ascii_control() && b != b'\t')
            {
                return Err(INVALID);
            }
            // RFC 6797 section 8.1 uses only the first field, even if
            // malformed. Interim hints and trailers cannot set policy.
            if self.status >= 200
                && !saw_hsts
                && key.eq_ignore_ascii_case("Strict-Transport-Security")
            {
                saw_hsts = true;
                self.hsts = super::hsts::Policy::parse(value);
            }
            if self.status >= 200
                && let Some(origin) = &self.origin
            {
                if self.preflight.is_some() {
                    grants.observe(key, value)?;
                }
                if key.eq_ignore_ascii_case("Access-Control-Allow-Origin") {
                    if allowed {
                        return Err(CORS_DUPLICATE);
                    }
                    if !origin.permits(value) {
                        return Err(CORS_MISMATCH);
                    }
                    allowed = true;
                } else if key.eq_ignore_ascii_case("Access-Control-Expose-Headers") {
                    for name in value.split(',') {
                        let name = name.trim_matches([' ', '\t']);
                        valid_names &= cors_token(name);
                        expose |= name == "*" || name.eq_ignore_ascii_case("Content-Range");
                    }
                }
            }
            if self.status == 200 {
                self.policy.observe(key, value);
                if key.eq_ignore_ascii_case("Content-Disposition") {
                    self.attachment |= value.split(';').next().unwrap_or("")
                        .trim().eq_ignore_ascii_case("attachment");
                }
                if key.eq_ignore_ascii_case("Accept-CH") {
                    self.hints.observe(value);
                }
            }
            let value = value.trim();
            if key.eq_ignore_ascii_case("Connection") {
                persistent &= value
                    .split(',')
                    .all(|v| v.trim().eq_ignore_ascii_case("keep-alive"));
            } else if key.eq_ignore_ascii_case("Upgrade")
                || key.eq_ignore_ascii_case("Proxy-Connection")
                || key.eq_ignore_ascii_case("WWW-Authenticate")
                || key.eq_ignore_ascii_case("Set-Cookie")
            {
                persistent = false;
            } else if key.eq_ignore_ascii_case("Content-Length") {
                if self.total.is_some() || !value.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(INVALID);
                }
                // Delay the bound until the final header. Content-Type can
                // follow Content-Length; no payload allocation happens here.
                self.total = Some(value.parse::<usize>().map_err(|_| INVALID)?);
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
                if typed && (self.origin.is_some() || self.range.is_some()) {
                    return Err(INVALID);
                }
                duplicate_type |= typed;
                typed = true;
                self.content_type = String::from(value);
            } else if key.eq_ignore_ascii_case("Content-Range") && self.status >= 200 {
                if content_range.is_some() {
                    return Err(INVALID);
                }
                content_range = Some(
                    self.range
                        .and_then(|range| range.response(self.status, value))
                        .ok_or(INVALID)?,
                );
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
            // Metadata belongs to one response block.  A 103 response may
            // carry arbitrary extension fields, but it must never leak a
            // Location, range or representation into the final response.
            // Without this reset a harmless Early Hints block could turn a
            // following 200 into an unintended redirect.
            self.content_type.clear();
            self.location = None;
            self.content_range = None;
            self.partial_length = None;
            self.encoding = None;
            return Ok(());
        }
        // Interim and trailer fields cannot grant access. Reject before
        // the first byte of an unapproved body enters the decoder buffer.
        if self.origin.is_some() && !allowed {
            return Err(CORS_MISSING);
        }
        if let Some(permit) = self.preflight.as_mut() {
            // A 204 ends at the blank line. Contradictory framing cannot
            // grant permission while the peer still promises a payload.
            if self.status == 204 && (chunked || self.total.is_some_and(|n| n != 0)) {
                return Err(INVALID);
            }
            permit.check(self.status, allowed, grants)?;
        }
        // A URL suffix, a 103 hint or a redirect cannot select the script
        // budget. Require one authoritative MIME type and unambiguous framing.
        if self.script.is_some()
            && (self.status != 200
                || !chunked && self.total.is_none()
                || duplicate_type
                || self.attachment
                || self.range.is_some()
                || self.counted.is_some()
                || self.apk != Apk::Disabled
                || !orbita_web::javascript_mime(&self.content_type))
        {
            self.script = None;
        }
        // A connection closed midway through an unframed response must
        // never turn a partial transfer into a large install candidate.
        if !duplicate_type && (chunked || self.total.is_some()) && self.permits_apk() {
            self.apk = Apk::Framed;
            self.policy.deny();
        }
        // EOF alone cannot distinguish a truncated measurement. Count
        // encoded bytes only on a complete, explicitly framed response.
        if self.counted.is_some()
            && self.location.is_none()
            && (self.status != 200 || !chunked && self.total.is_none())
        {
            return Err(INVALID);
        }
        if let Some(length) = self.total {
            self.body_end(length)?;
        }
        // Even when Content-Range is hidden by CORS, its interval must
        // match this request before any bytes can be consumed by a page.
        if self.status == 206 {
            if !matches!(self.encoding, None | Some(Coding::Identity))
                || self
                    .content_type
                    .split(';')
                    .next()
                    .is_some_and(|v| v.trim().eq_ignore_ascii_case("multipart/byteranges"))
            {
                return Err(INVALID);
            }
            let length = content_range.and_then(ContentRange::bytes).ok_or(INVALID)?;
            if length > BODY as u64 {
                return Err(LARGE);
            }
            let expected = length as usize;
            if self.total.is_some_and(|n| n != expected) {
                return Err(INVALID);
            }
            self.partial_length = Some(expected);
        }
        if self.origin.is_none() || expose && valid_names {
            self.content_range = content_range;
        }
        if matches!(self.status, 204 | 304) {
            self.encoding = None;
        }
        // A read terminated only by EOF cannot establish whether a
        // representation was complete. Never store ambiguous bodies.
        if self.status != 200 || self.interim != 0 || !chunked && self.total.is_none() {
            self.policy.deny();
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
                                self.body_end(n)?;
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
                                } else {
                                    self.policy.deny();
                                }
                            }
                            _ => return Err(INVALID),
                        }
                    }
                    self.line.clear();
                }
                Framing::Fixed | Framing::UntilClose | Framing::Chunk(_) => {
                    let n = match self.framing {
                        Framing::Fixed => input.len().min(self.total.unwrap() - self.received()),
                        Framing::Chunk(remaining) => input.len().min(remaining),
                        _ => input.len(),
                    };
                    self.append_body(&input[..n])?;
                    input = &input[n..];
                    match self.framing {
                        Framing::Fixed if self.total == Some(self.received()) => {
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
        if self.framing == Framing::Complete
            && self
                .partial_length
                .is_some_and(|limit| self.received() != limit)
        {
            return Err(INVALID);
        }
        Ok(self.framing == Framing::Complete)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    const TYPE: &str = "Content-Type: application/vnd.android.package-archive";

    fn navigation(path: &str) -> Decoder {
        let mut decoder = Decoder::default();
        decoder.browser_navigation(path);
        decoder
    }

    #[test]
    fn only_final_file_responses_are_downloads() {
        for (status, headers, download) in [
            ("200 OK", "Content-Type: text/html; charset=utf-8", false),
            ("200 OK", "Content-Type: text/css", false),
            ("200 OK", "Content-Type: text/javascript", false),
            ("200 OK", "Content-Type: video/webm", false),
            ("200 OK", "Content-Disposition: inline; filename=attachment", false),
            ("200 OK", "Content-Disposition: attachmentXYZ", false),
            ("200 OK", "Content-Disposition: Attachment ; filename=\"report.csv\"", true),
            ("200 OK", "Content-Type: Application/Octet-Stream; v=1", true),
            ("200 OK", "Content-Type: Binary/Octet-Stream; version=1", true),
            ("200 OK", "Content-Type: binary/octet-stream2", false),
            ("200 OK", TYPE, true),
            ("404 Error", "Content-Disposition: attachment", false),
            ("302 Found", "Location: /report\r\nContent-Type: application/zip", false),
        ] {
            let mut d = navigation("/report.zip");
            assert!(!d.downloading());
            let h = alloc::format!("HTTP/1.1 {status}\r\n{headers}\r\nContent-Length: 8\r\n");
            d.feed(h.as_bytes(), false).unwrap();
            assert!(!d.downloading(), "incomplete {headers}");
            d.feed(b"\r\n12", false).unwrap();
            assert_eq!(d.downloading(), download, "{headers}");
        }
        let mut d = navigation("/page");
        d.feed(b"HTTP/1.1 103 Early Hints\r\nContent-Disposition: attachment\r\nContent-Type: application/zip\r\n\r\nHTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n", false).unwrap();
        assert!(!d.downloading());
    }

    #[test]
    fn subresources_cannot_publish_download_notifications() {
        for header in [
            "Content-Type: binary/octet-stream",
            "Content-Type: application/octet-stream",
            "Content-Disposition: attachment; filename=sample.tar.gz",
            TYPE,
        ] {
            let wire = alloc::format!("HTTP/1.1 200 OK\r\n{header}\r\nContent-Length: 8\r\n\r\n123");
            let mut resource = Decoder::default();
            assert_eq!(resource.feed(wire.as_bytes(), false), Ok(false));
            assert!(!resource.downloading(), "{header}");
            let mut file = navigation("/sample.tar.gz");
            assert_eq!(file.feed(wire.as_bytes(), false), Ok(false));
            assert!(file.downloading(), "{header}");
        }
    }

    #[test]
    fn apk_budget_only_for_explicit_top_level_framed_responses() {
        use alloc::format;
        let size = BODY + 1;
        let start = format!("HTTP/1.1 200 OK\r\nContent-Length: {size}\r\n");
        let apk = format!("{start}{TYPE}\r\n\r\n");
        assert_eq!(Decoder::default().feed(apk.as_bytes(), false), Err(LARGE));
        let binary = format!("{start}Content-Type: Application/Octet-Stream; q=1\r\n\r\n");
        assert_eq!(
            navigation("/page?name=.apk").feed(binary.as_bytes(), false),
            Err(LARGE)
        );
        assert_eq!(
            navigation("/file.ApK?latest").feed(binary.as_bytes(), false),
            Ok(false)
        );
        for bad in [
            format!("{start}Content-Type: text/html\r\n\r\n"),
            format!("{start}Content-Type: text/html\r\n{TYPE}\r\n\r\n"),
            format!("{start}{TYPE}\r\nContent-Encoding: gzip\r\n\r\n"),
            format!("HTTP/1.1 404 Missing\r\n{TYPE}\r\nContent-Length: {size}\r\n\r\n"),
            format!("HTTP/1.1 103 Early Hints\r\n{TYPE}\r\n\r\n{start}\r\n"),
        ] {
            assert_eq!(
                navigation("/file.apk").feed(bad.as_bytes(), false),
                Err(LARGE)
            );
        }
        let mut eof = navigation("/a.apk");
        assert!(
            !eof.feed(
                format!("HTTP/1.1 200 OK\r\n{TYPE}\r\n\r\n").as_bytes(),
                false
            )
            .unwrap()
        );
        assert_eq!(eof.feed(&vec![0; size], true), Err(LARGE));
        let mut fake = navigation("/a.apk");
        assert!(!fake.feed(apk.as_bytes(), false).unwrap());
        assert_eq!(fake.feed(&vec![0; size], true), Err(INVALID));
        let mut next = navigation("/file");
        for chunk in apk.as_bytes().chunks(5) {
            assert!(!next.feed(chunk, false).unwrap());
        }
        assert_eq!(next.body.capacity(), 0);
        assert!(!next.feed(b"PK\x03\x04", false).unwrap());
        assert!(next.feed(&vec![0; size - 4], true).unwrap());
        assert_eq!(next.body.len(), size);
    }

    #[test]
    fn apk_lengths_never_wrap_and_interrupted_downloads_do_not_complete() {
        use alloc::format;
        let start = format!("HTTP/1.1 200 OK\r\n{TYPE}\r\nContent-Length: ");
        for size in [usize::MAX, APK_BODY + 1] {
            let wire = format!("{start}{size}\r\n\r\n");
            let mut d = navigation("/a.apk");
            assert_eq!(d.feed(wire.as_bytes(), false), Err(APK_LARGE));
            assert_eq!(d.body.capacity(), 0);
        }
        let mut interrupted = navigation("/a.apk");
        let wire = format!("{start}{APK_BODY}\r\n\r\nPK\x03\x04");
        assert_eq!(
            interrupted.feed(wire.as_bytes(), true),
            Err("Обрыв ответа HTTP")
        );
        let chunked = format!(
            "HTTP/1.1 200 OK\r\n{TYPE}\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nPK\x03\x04\r\n"
        );
        for n in [usize::MAX, APK_BODY - 3] {
            let mut d = navigation("/a.apk");
            assert!(!d.feed(chunked.as_bytes(), false).unwrap());
            assert_eq!(
                d.feed(format!("{n:x}\r\n").as_bytes(), false),
                Err(APK_LARGE)
            );
            assert_eq!(d.body.len(), 4);
        }
        let mut d = navigation("/a.apk");
        let next = format!("{chunked}{:x}\r\n", APK_BODY - 4);
        assert!(!d.feed(next.as_bytes(), false).unwrap());
        assert!(!d.feed(&vec![0; APK_BODY - 4], false).unwrap());
        assert_eq!(d.feed(b"\r\n0\r\n", true), Err("Обрыв ответа HTTP"));
        let mut d = navigation("/a.apk");
        assert!(!d.feed(next.as_bytes(), false).unwrap());
        assert!(!d.feed(&vec![0; APK_BODY - 4], false).unwrap());
        assert!(d.feed(b"\r\n0\r\n\r\n", true).unwrap());
        assert_eq!(d.body.len(), APK_BODY);
    }

    #[test]
    fn fragmented_bodies_grow_with_payload_and_stay_within_their_bounds() {
        use alloc::format;
        let payload = vec![0x5a; BODY - 73];
        for chunked in [false, true] {
            let mut reader = Decoder::default();
            let header = if chunked {
                format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n", payload.len())
            } else {
                format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", payload.len())
            };
            assert!(!reader.feed(header.as_bytes(), false).unwrap());
            assert_eq!(reader.body.capacity(), 0);
            let bound = if chunked { BODY } else { payload.len() };
            for part in payload.chunks(1460) {
                let done = reader.feed(part, false).unwrap();
                assert_eq!(done, !chunked && reader.received() == payload.len());
                assert!(reader.body.capacity() <= bound);
                assert!(reader.body.capacity() <= reader.received().next_power_of_two());
            }
            if chunked {
                assert!(reader.feed(b"\r\n0\r\n\r\n", true).unwrap());
            }
            assert_eq!(reader.body, payload);
        }
    }

    #[test]
    fn apk_reserves_the_checked_length_only_after_crossing_the_ordinary_budget() {
        use alloc::format;
        let size = BODY + 12345;
        let header = format!("HTTP/1.1 200 OK\r\n{TYPE}\r\nContent-Length: {size}\r\n\r\n");
        let mut reader = navigation("/a.apk");
        assert!(!reader.feed(header.as_bytes(), false).unwrap());
        assert_eq!(reader.body.capacity(), 0);
        assert!(!reader.feed(b"PK\x03\x04", false).unwrap());
        for part in vec![0; BODY - 4].chunks(1460) {
            assert!(!reader.feed(part, false).unwrap());
            assert!(reader.body.capacity() <= BODY);
        }
        assert!(!reader.feed(b"x", false).unwrap());
        assert_eq!(reader.body.capacity(), size);
        assert!(reader.feed(&vec![1; size - BODY - 1], true).unwrap());
        assert_eq!(reader.body.len(), size);
    }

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

    #[test]
    fn interim_location_cannot_redirect_the_final_response() {
        let wire = b"HTTP/1.1 103 Early Hints\r\nLocation: /untrusted\r\nContent-Type: text/html\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Type: text/plain\r\n\r\nok";
        let mut decoder = Decoder::default();
        assert!(decoder.feed(wire, true).unwrap());
        assert_eq!(decoder.status, 200);
        assert_eq!(decoder.location, None);
        assert_eq!(decoder.content_type, "text/plain");
        assert_eq!(decoder.body, b"ok");
    }
}

#[cfg(test)]
mod range_tests {
    use super::*;
    use alloc::format;
    const HEADER: &str = "Content-Range: bytes 2-4/9\r\n";
    fn partial() -> Decoder {
        Decoder {
            range: ByteRange::parse("bytes=2-4"),
            ..Default::default()
        }
    }

    #[test]
    fn chunked_and_fixed_and_eof_paths_require_the_same_offset_and_length() {
        for transfer in [
            "Content-Length: 3\r\n\r\nabc",
            "\r\nabc",
            "Transfer-Encoding: chunked\r\n\r\n1\r\na\r\n2\r\nbc\r\n0\r\n\r\n",
        ] {
            let data = format!("HTTP/1.1 206 OK\r\n{HEADER}{transfer}");
            for at in 0..=data.len() {
                let mut d = partial();
                d.feed(&data.as_bytes()[..at], false).unwrap();
                assert_eq!(d.feed(&data.as_bytes()[at..], true), Ok(true));
                assert_eq!(d.content_range.unwrap().bytes(), Some(3));
                assert_eq!(d.body, b"abc");
            }
        }
        for malformed in [
            "Content-Range: bytes 1-3/9\r\n\r\nabc",
            "Content-Range: bytes 2-4/9\r\nContent-Range: bytes 2-4/9\r\n\r\nabc",
            "Content-Range: bytes 2-4/9\r\nContent-Type: multipart/byteranges; boundary=b\r\n\r\nabc",
            "Content-Range: bytes 2-4/9\r\nContent-Encoding: gzip\r\n\r\nabc",
            "Content-Range: bytes 2-4/9\r\nContent-Length: 2\r\n\r\nab",
            "Content-Range: bytes 2-4/9\r\nContent-Length: 3\r\n\r\nab",
            "Content-Range: bytes 2-4/9\r\n\r\nab",
            "Content-Range: bytes 2-4/9\r\n\r\nabcd",
            "Content-Range: bytes 2-4/9\r\nTransfer-Encoding: chunked\r\n\r\n1\r\na\r\n0\r\n\r\n",
            "Content-Range: bytes 2-4/9\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nabcd\r\n0\r\n\r\n",
            "Content-Length: 3\r\n\r\nabc",
        ] {
            let data = format!("HTTP/1.1 206 OK\r\n{malformed}");
            assert!(
                partial().feed(data.as_bytes(), true).is_err(),
                "{malformed:?}"
            );
        }
        let raw = format!("HTTP/1.1 206 OK\r\n{HEADER}\r\nabc");
        assert!(Decoder::default().feed(raw.as_bytes(), true).is_err());
    }

    #[test]
    fn ignored_and_unsatisfiable_intervals_are_real_responses_not_206() {
        let mut ignored = partial();
        assert!(
            ignored
                .feed(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nabcde", true)
                .unwrap()
        );
        assert!(ignored.content_range.is_none());
        assert_eq!(ignored.status, 200);
        assert_eq!(ignored.body, b"abcde");
        let mut empty = partial();
        assert!(
            empty
                .feed(
                    b"HTTP/1.1 416 Empty\r\nContent-Range: bytes */2\r\n\r\nno",
                    true
                )
                .unwrap()
        );
        assert_eq!(empty.status, 416);
        assert_eq!(empty.content_range.unwrap().bytes(), None);
        assert_eq!(empty.body, b"no");
    }
}
