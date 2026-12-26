//! The CORS-safelisted single byte range and verified HTTP range metadata.
//! Only the canonical output of these types is included in a wire header.
use core::fmt::{self, Display, Formatter};

const MAX_SAFE: u64 = (1 << 53) - 1;

fn number(s: &str) -> Option<u64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok().filter(|&x| x <= MAX_SAFE)
}

/// RFC 9110 first-last-pos (or first-pos to end). No multipart, suffix or
/// whitespace variants. This deliberately stays inside Fetch's safelist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    first: u64,
    last: Option<u64>,
}

/// A Content-Range value validated against a particular request and status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentRange {
    interval: Option<(u64, u64)>,
    total: Option<u64>,
}

impl ByteRange {
    pub fn parse(value: &str) -> Option<Self> {
        if value.len() > 128 {
            return None;
        }
        let (unit, positions) = value.split_once('=')?;
        if !unit.eq_ignore_ascii_case("bytes") {
            return None;
        }
        let (first, last) = positions.split_once('-')?;
        let first = number(first)?;
        let last = if last.is_empty() {
            None
        } else {
            Some(number(last)?)
        };
        if last.is_some_and(|n| n < first) {
            return None;
        }
        Some(Self { first, last })
    }

    /// Check both the offset and actual end. If the response reports a
    /// length it may clip the request only at the end of the resource.
    pub fn response(self, status: u16, value: &str) -> Option<ContentRange> {
        if value.len() > 128 {
            return None;
        }
        let (unit, spec) = value.split_once(' ')?;
        if !unit.eq_ignore_ascii_case("bytes") {
            return None;
        }
        let (positions, total) = spec.split_once('/')?;
        let total = if total == "*" {
            None
        } else {
            Some(number(total)?)
        };
        let interval = match status {
            416 if positions == "*" && self.first >= total? => None,
            206 => {
                let (first, last) = positions.split_once('-')?;
                let first = number(first)?;
                let last = number(last)?;
                if first != self.first || last < first || self.last.is_some_and(|end| end < last) {
                    return None;
                }
                if let Some(n) = total {
                    if n == 0 || self.last.unwrap_or(n - 1).min(n - 1) != last {
                        return None;
                    }
                } else if self.last.is_some_and(|end| end != last) {
                    return None;
                }
                Some((first, last))
            }
            _ => return None,
        };
        Some(ContentRange { interval, total })
    }
}

impl ContentRange {
    /// None for an unsatisfied request, whose body may be an error message.
    pub fn bytes(self) -> Option<u64> {
        self.interval.map(|(first, last)| last - first + 1)
    }
}

impl Display for ByteRange {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "bytes={}-", self.first)?;
        if let Some(end) = self.last {
            write!(f, "{end}")?;
        }
        Ok(())
    }
}

impl Display for ContentRange {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self.interval {
            Some((first, last)) => write!(f, "bytes {first}-{last}/")?,
            None => f.write_str("bytes */")?,
        }
        match self.total {
            Some(n) => write!(f, "{n}"),
            None => f.write_str("*"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    #[test]
    fn only_single_consistent_intervals_on_the_wire() {
        let range = ByteRange::parse("Bytes=0001024-1299").unwrap();
        assert_eq!(range.to_string(), "bytes=1024-1299");
        let full = range.response(206, "bytes 1024-1299/1300").unwrap();
        assert_eq!(full.bytes(), Some(276));
        assert_eq!(full.to_string(), "bytes 1024-1299/1300");
        assert_eq!(
            range.response(206, "bytes 1024-1299/*").unwrap().bytes(),
            Some(276)
        );
        let shorter = range.response(206, "bytes 1024-1079/1080").unwrap();
        assert_eq!(shorter.bytes(), Some(56));
        assert_eq!(
            range.response(416, "bytes */1024").unwrap().to_string(),
            "bytes */1024"
        );
        assert_eq!(range.response(416, "bytes */0").unwrap().bytes(), None);
        let open = ByteRange::parse("bytes=4096-").unwrap();
        assert_eq!(open.to_string(), "bytes=4096-");
        assert_eq!(
            open.response(206, "bytes 4096-4096/4097").unwrap().bytes(),
            Some(1)
        );
        assert!(open.response(206, "bytes 4096-4096/*").is_some());
    }

    #[test]
    fn unsupported_ranges_and_lies_about_the_result_are_rejected() {
        for s in [
            "bytes=-12",
            "bytes=1--",
            "bytes=0-2,3-6",
            "bytes=9-0",
            "bytes=+1-",
            "bytes =1-2",
            "bytes=1-2\r\nCookie: x",
            "bytes=9007199254740992-",
            "other=5-9",
            "bytes= 0-5",
        ] {
            assert!(ByteRange::parse(s).is_none(), "{s:?}");
        }
        let range = ByteRange::parse("bytes=6-10").unwrap();
        for (code, s) in [
            (200, "bytes 6-10/50"),
            (206, "bytes 7-10/50"),
            (206, "bytes 6-11/50"),
            (206, "bytes 6-10/10"),
            (206, "bytes 6-9/50"),
            (206, "bytes 6-5/*"),
            (206, "bytes */5"),
            (416, "bytes */11"),
            (416, "bytes */*"),
            (206, "bytes 6-10/0"),
        ] {
            assert!(range.response(code, s).is_none(), "{s:?}");
        }
    }
}
