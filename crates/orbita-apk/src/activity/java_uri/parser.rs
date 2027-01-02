//! A single bounded pass over the original Java string. Raw components
//! preserve case, escapes, empty delimiters and the exact form of IPv6
//! literals. Parsing a URI never resolves a host or grants permission to it.
use super::Component;
use alloc::{borrow::Cow, string::String, sync::Arc, vec::Vec};
use core::ops::Range;

pub(super) const MAX_BYTES: usize = 8192;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Syntax;

type Part = Option<Range<usize>>;

#[derive(Debug)]
pub(super) struct Uri {
    source: Arc<str>,
    scheme: Part,
    specific: Range<usize>,
    authority: Part,
    original_authority: Option<Arc<str>>,
    user: Part,
    host: Part,
    port: i32,
    path: Part,
    query: Part,
    fragment: Part,
}

impl Uri {
    pub(super) fn parse(source: &str) -> Result<Self, Syntax> {
        if source.len() > MAX_BYTES {
            return Err(Syntax);
        }
        let mut end = source.len();
        let fragment = if let Some(pos) = source.find('#') {
            let range = pos + 1..end;
            check(&source[range.clone()], Kind::Uric)?;
            end = pos;
            Some(range)
        } else {
            None
        };

        let mut start = 0;
        let scheme = if let Some(pos) = source[..end].find([':', '/', '?'])
            && source.as_bytes()[pos] == b':'
        {
            let scheme = &source[..pos];
            if !scheme
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphabetic)
                || scheme
                    .bytes()
                    .any(|c| !c.is_ascii_alphanumeric() && !b"+-.".contains(&c))
            {
                return Err(Syntax);
            }
            start = pos + 1;
            Some(0..pos)
        } else {
            None
        };
        let specific = start..end;
        let mut authority = None;
        let mut user = None;
        let mut host = None;
        let mut port = -1;
        let mut query = None;
        let path = if scheme.is_some() && !source[start..end].starts_with('/') {
            if start == end {
                return Err(Syntax);
            }
            check(&source[start..end], Kind::Uric)?;
            None
        } else {
            if let Some(relative) = source[start..end].find('?') {
                let pos = start + relative;
                check(&source[pos + 1..end], Kind::Uric)?;
                query = Some(pos + 1..end);
                end = pos;
            }
            if source[start..end].starts_with("//") {
                start += 2;
                let len = source[start..end].find('/').unwrap_or(end - start);
                if len != 0 {
                    let range = start..start + len;
                    let raw = &source[range.clone()];
                    if let Some(server) = parse_server(raw) {
                        let offset = if let Some(length) = server.user {
                            user = Some(start..start + length);
                            start + length + 1
                        } else {
                            start
                        };
                        host = Some(offset..offset + server.host);
                        port = server.port;
                    } else {
                        // An otherwise legal registry authority (e.g. a host
                        // containing "_") does not provide a server host,
                        // user-info or port. Brackets require valid IPv6.
                        check(raw, Kind::Registry)?;
                    }
                    authority = Some(range);
                } else if start == source.len() {
                    return Err(Syntax);
                }
                start += len;
            }
            check(&source[start..end], Kind::Path)?;
            Some(start..end)
        };
        Ok(Self {
            source: Arc::from(source),
            scheme,
            specific,
            authority,
            original_authority: None,
            user,
            host,
            port,
            path,
            query,
            fragment,
        })
    }

    pub(super) fn raw(&self, component: Component) -> Option<&str> {
        use Component::*;
        let range = match component {
            Full => return Some(&self.source),
            Scheme => self.scheme.as_ref(),
            SchemeSpecific => Some(&self.specific),
            Authority if self.original_authority.is_some() => {
                return self.original_authority.as_deref();
            }
            Authority => self.authority.as_ref(),
            Host => self.host.as_ref(),
            UserInfo => self.user.as_ref(),
            Path => self.path.as_ref(),
            Query => self.query.as_ref(),
            Fragment => self.fragment.as_ref(),
        }?;
        self.source.get(range.clone())
    }

    /// Construct components directly. A relativized path such as "a:b"
    /// must retain a null scheme, even though parsing that displayed text
    /// from scratch would produce an opaque URI.
    pub(super) fn compose(
        scheme: Option<&str>,
        server: Option<&Self>,
        path: &str,
        query: Option<&str>,
        fragment: Option<&str>,
    ) -> Option<Self> {
        use Component::*;
        use alloc::string::ToString;
        fn append(s: &mut String, text: &str) -> Range<usize> {
            let start = s.len();
            s.push_str(text);
            start..s.len()
        }
        let mut source = String::new();
        let scheme = scheme.map(|text| {
            let span = append(&mut source, text);
            source.push(':');
            span
        });
        let start = source.len();
        let mut authority = None;
        let mut original_authority = None;
        let mut user = None;
        let mut host = None;
        let mut port = -1;
        if let Some(server) = server
            && let Some(raw) = server.raw(Authority)
        {
            source.push_str("//");
            let pos = source.len();
            if let Some(name) = server.raw(Host) {
                if let Some(info) = server.raw(UserInfo) {
                    user = Some(append(&mut source, info));
                    source.push('@');
                }
                host = Some(append(&mut source, name));
                port = server.port;
                if port >= 0 {
                    source.push(':');
                    source.push_str(&port.to_string());
                }
            } else {
                source.push_str(raw);
            }
            // Newly composed text displays a decimal port, although
            // getRawAuthority() still exposes the original spelling.
            if &source[pos..] != raw {
                original_authority = Some(Arc::from(raw));
            }
            authority = Some(pos..source.len());
        }
        let path = Some(append(&mut source, path));
        let query = query.map(|text| {
            source.push('?');
            append(&mut source, text)
        });
        let specific = start..source.len();
        let fragment = fragment.map(|text| {
            source.push('#');
            append(&mut source, text)
        });
        if source.len() > MAX_BYTES {
            return None;
        }
        Some(Self {
            source: Arc::from(source),
            scheme,
            specific,
            authority,
            original_authority,
            user,
            host,
            port,
            path,
            query,
            fragment,
        })
    }

    pub(super) fn weight(&self) -> usize {
        self.source.len() + self.original_authority.as_deref().map_or(0, str::len)
    }

    pub(super) fn absolute(&self) -> bool {
        self.scheme.is_some()
    }
    pub(super) fn opaque(&self) -> bool {
        self.path.is_none()
    }
    pub(super) fn port(&self) -> i32 {
        self.port
    }
    pub(super) fn server(&self) -> bool {
        self.authority.is_none() || self.host.is_some()
    }
}

struct Server {
    user: Option<usize>,
    host: usize,
    port: i32,
}

fn parse_server(authority: &str) -> Option<Server> {
    let (user, server) = match authority.split_once('@') {
        Some((user, server)) => {
            check(user, Kind::User).ok()?;
            (Some(user.len()), server)
        }
        None => (None, authority),
    };
    let (host, suffix) = if let Some(body) = server.strip_prefix('[') {
        let (literal, suffix) = body.split_once(']')?;
        let address = if let Some((address, scope)) = literal.split_once('%') {
            if scope.is_empty()
                || scope
                    .bytes()
                    .any(|c| !c.is_ascii_alphanumeric() && !b"_.".contains(&c))
            {
                return None;
            }
            address
        } else {
            literal
        };
        if !ipv6(address) {
            return None;
        }
        (literal.len() + 2, suffix)
    } else {
        let end = server.find(':').unwrap_or(server.len());
        let host = &server[..end];
        if !ipv4(host) && !hostname(host) {
            return None;
        }
        (end, &server[end..])
    };
    let port = if suffix.is_empty() || suffix == ":" {
        -1
    } else {
        let digits = suffix.strip_prefix(':')?;
        if !digits.as_bytes().iter().all(u8::is_ascii_digit) {
            return None;
        }
        digits.parse().ok()?
    };
    Some(Server { user, host, port })
}

fn hostname(name: &str) -> bool {
    let trimmed = name.strip_suffix('.').unwrap_or(name);
    let mut last = "";
    for part in trimmed.split('.') {
        let Some((first, _)) = part.as_bytes().split_first() else {
            return false;
        };
        if !first.is_ascii_alphanumeric()
            || part.ends_with('-')
            || part
                .bytes()
                .any(|ch| !ch.is_ascii_alphanumeric() && ch != b'-')
        {
            return false;
        }
        last = part;
    }
    !trimmed.contains('.') || last.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
}

fn ipv4(address: &str) -> bool {
    let mut count = 0;
    for part in address.split('.') {
        if count == 4
            || !part.as_bytes().iter().all(u8::is_ascii_digit)
            || part.parse::<u8>().is_err()
        {
            return false;
        }
        count += 1;
    }
    count == 4
}

fn ipv6(address: &str) -> bool {
    // Count words directly so a dotted tail can retain leading zeroes,
    // which java.net.URI accepts but modern IP literal parsers reject.
    fn words(text: &str, tail: bool) -> Option<usize> {
        if text.is_empty() {
            return Some(0);
        }
        let mut n = 0;
        let mut parts = text.split(':').peekable();
        while let Some(part) = parts.next() {
            if tail && parts.peek().is_none() && part.contains('.') && ipv4(part) {
                n += 2;
            } else if (1..=4).contains(&part.len())
                && part.as_bytes().iter().all(u8::is_ascii_hexdigit)
            {
                n += 1;
            } else {
                return None;
            }
        }
        Some(n)
    }
    if let Some((left, right)) = address.split_once("::") {
        matches!((words(left, false), words(right, true)), (Some(a), Some(b)) if a + b < 8)
    } else {
        words(address, true) == Some(8)
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Registry,
    User,
    Path,
    Uric,
}

fn check(text: &str, kind: Kind) -> Result<(), Syntax> {
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch == '%' {
            for _ in 0..2 {
                if !chars.next().is_some_and(|d| d.is_ascii_hexdigit()) {
                    return Err(Syntax);
                }
            }
        } else if !ch.is_ascii() {
            if ch.is_control() || ch.is_whitespace() {
                return Err(Syntax);
            }
        } else if !(ch.is_ascii_alphanumeric()
            || "-_.!~*'();:&=+$,".contains(ch)
            || (ch == '@' && !matches!(kind, Kind::User))
            || (ch == '/' && matches!(kind, Kind::Path | Kind::Uric))
            || ("?[]".contains(ch) && matches!(kind, Kind::Uric)))
        {
            return Err(Syntax);
        }
    }
    Ok(())
}

pub(super) fn decode(raw: &str, component: Component) -> Cow<'_, str> {
    if !raw.as_bytes().contains(&b'%') {
        return Cow::Borrowed(raw);
    }
    let mut result = String::with_capacity(raw.len());
    let mut bytes = Vec::new();
    // Java treats brackets as IPv6 scope delimiters only for authority
    // and the combined scheme-specific part. Query/fragment decode them.
    let scopes = matches!(component, Component::Authority | Component::SchemeSpecific);
    let mut literal = false;
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '%' && !literal {
            bytes.clear();
            loop {
                // `check` verified all escapes outside literal IPv6 scopes.
                let hi = chars.next().and_then(|c| c.to_digit(16));
                let lo = chars.next().and_then(|c| c.to_digit(16));
                let (Some(hi), Some(lo)) = (hi, lo) else {
                    return Cow::Borrowed(raw);
                };
                bytes.push(((hi << 4) | lo) as u8);
                if chars.next_if_eq(&'%').is_none() {
                    break;
                }
            }
            push_utf8(&mut result, &bytes);
        } else {
            if scopes && ch == '[' {
                literal = true;
            }
            if ch == ']' {
                literal = false;
            }
            result.push(ch);
        }
    }
    Cow::Owned(result)
}

fn push_utf8(result: &mut String, mut bytes: &[u8]) {
    while !bytes.is_empty() {
        match core::str::from_utf8(bytes) {
            Ok(valid) => {
                result.push_str(valid);
                return;
            }
            Err(error) => {
                let (good, rest) = bytes.split_at(error.valid_up_to());
                if let Ok(good) = core::str::from_utf8(good) {
                    result.push_str(good);
                }
                result.push('\u{FFFD}');
                // The Java UTF-8 decoder consumes a surrogate triplet
                // together, while Rust reports its lead byte in isolation.
                let invalid = match rest {
                    [0xed, 0xa0..=0xbf, 0x80..=0xbf, ..] => 3,
                    [0xed, 0xa0..=0xbf, ..] => 2,
                    _ => error.error_len().unwrap_or(rest.len()),
                };
                bytes = &rest[invalid..];
            }
        }
    }
}
