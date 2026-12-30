//! Resolve predicates only against the sanitized request retained by the
//! inspector. Do not consult the page URL or the underlying transfer.
use super::network::{Entry, Network};
use alloc::{string::String, vec::Vec};
use core::ops::RangeInclusive;

enum Predicate<'a> {
    Method(&'a str),
    Kind(&'a str),
    Status(RangeInclusive<u16>),
    Domain(&'a str),
    Mime(&'a str),
    Elapsed(RangeInclusive<u64>),
    Start(RangeInclusive<u64>),
    End(RangeInclusive<u64>),
    At(u64),
    Bytes(RangeInclusive<u64>),
    Length(RangeInclusive<u64>),
    RangeSize(RangeInclusive<u64>),
    HasType,
    HasLength,
    HasRange,
    State(&'a str),
}

/// The query borrows the lower-case search text for one journal update.
/// Plain words still match the same line that Copy and Export produce.
#[derive(Default)]
pub(super) struct Query<'a> {
    fields: Vec<(bool, Predicate<'a>)>,
    words: Vec<&'a str>,
}

fn status(s: &str) -> Option<RangeInclusive<u16>> {
    if s.len() != 3 {
        return None;
    }
    if let Some(prefix) = s.strip_suffix("xx") {
        let base = prefix.parse::<u16>().ok()?.checked_mul(100)?;
        return (100..=500).contains(&base).then_some(base..=base + 99);
    }
    let code = s.parse::<u16>().ok()?;
    (100..=599).contains(&code).then_some(code..=code)
}

fn amount(s: &str) -> Option<RangeInclusive<u64>> {
    let pos = s.bytes().position(|b| b.is_ascii_digit())?;
    let (op, decimal) = s.split_at(pos);
    let n = decimal.parse::<u64>().ok()?;
    Some(match op {
        "" | "=" => n..=n,
        ">" => n.checked_add(1)?..=u64::MAX,
        "<" => 0..=n.checked_sub(1)?,
        ">=" => n..=u64::MAX,
        "<=" => 0..=n,
        _ => return None,
    })
}

fn domain(address: &str, wanted: &str) -> bool {
    // The browser accepts HTTP(S) with a DNS name or IPv4 and optional
    // explicit port. A path, query or sibling domain cannot match here.
    let Some((_, rest)) = address.split_once("://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    let host = authority.split(':').next().unwrap_or("");
    if let Some(suffix) = wanted.strip_prefix("*.") {
        return host.len() > suffix.len() + 1
            && host.as_bytes()[host.len() - suffix.len() - 1] == b'.'
            && host.as_bytes()[host.len() - suffix.len()..]
                .eq_ignore_ascii_case(suffix.as_bytes());
    }
    host.eq_ignore_ascii_case(wanted) || authority.eq_ignore_ascii_case(wanted)
}

pub(super) fn error(row: &Entry) -> bool {
    row.failure.is_some() || row.status >= 400
}

impl Predicate<'_> {
    fn matches(&self, row: &Entry, network: &Network) -> bool {
        match self {
            Self::Method(name) => row.verb.eq_ignore_ascii_case(name),
            Self::Kind(name) => row.kind.eq_ignore_ascii_case(name),
            Self::Status(codes) => codes.contains(&row.status),
            Self::Domain(name) => {
                domain(&row.url, name) || row.target.as_deref().is_some_and(|url| domain(url, name))
            }
            Self::Mime(name) => {
                if let Some(major) = name.strip_suffix("/*") {
                    row.mime
                        .split_once('/')
                        .is_some_and(|(kind, _)| kind == major)
                } else {
                    row.mime == *name
                }
            }
            Self::Elapsed(range) => row.elapsed.is_some_and(|ms| range.contains(&ms)),
            Self::Start(range) => network.span(row).is_some_and(|s| range.contains(&s.start)),
            Self::End(range) => network.span(row).is_some_and(|s| range.contains(&s.end)),
            Self::At(ms) => network.span(row).is_some_and(|s| s.contains(*ms)),
            Self::Bytes(range) => row.failure.is_none() && range.contains(&(row.bytes as u64)),
            // Test only the normalized fields in the card. In particular,
            // a 206 status does not imply an exposed Content-Range.
            Self::Length(range) => row.length.is_some_and(|n| range.contains(&(n as u64))),
            Self::RangeSize(range) => row
                .range
                .and_then(|r| r.bytes())
                .is_some_and(|n| range.contains(&n)),
            Self::HasType => !row.mime.is_empty(),
            Self::HasLength => row.length.is_some(),
            Self::HasRange => row.range.is_some(),
            Self::State(state) => match *state {
                "ok" => (200..300).contains(&row.status),
                "error" => error(row),
                "http-error" => row.status >= 400,
                "blocked" => row.failure == Some("BLOCKED"),
                "network" => row.failure.is_some_and(|e| e != "BLOCKED"),
                "redirect" => row.target.is_some(),
                "overlap" => network.overlaps(row) > 0,
                _ => false,
            },
        }
    }
}

impl<'a> Query<'a> {
    pub(super) fn parse(lower: &'a str) -> Option<Self> {
        let mut query = Self::default();
        for word in lower.split_whitespace() {
            let positive = !word.starts_with('-');
            let Some((key, value)) = word.strip_prefix('-').unwrap_or(word).split_once(':') else {
                query.words.push(word);
                continue;
            };
            let field = match key {
                "method" => Predicate::Method(value),
                "type" | "resource-type" => Predicate::Kind(value),
                "status" | "status-code" => Predicate::Status(status(value)?),
                "domain" => Predicate::Domain(value),
                "mime" | "mime-type" => Predicate::Mime(value),
                "size" => Predicate::Bytes(amount(value)?),
                "length" => Predicate::Length(amount(value)?),
                "range-size" => Predicate::RangeSize(amount(value)?),
                "has-response-header" => match value {
                    "content-type" => Predicate::HasType,
                    "content-length" => Predicate::HasLength,
                    "content-range" => Predicate::HasRange,
                    _ => return None,
                },
                "ms" => Predicate::Elapsed(amount(value)?),
                "start" => Predicate::Start(amount(value)?),
                "end" => Predicate::End(amount(value)?),
                "at" => {
                    if !value.bytes().all(|c| c.is_ascii_digit()) {
                        return None;
                    }
                    Predicate::At(value.parse().ok()?)
                }
                "is" if matches!(
                    value,
                    "ok" | "error" | "http-error" | "network" | "blocked" | "redirect" | "overlap"
                ) =>
                {
                    Predicate::State(value)
                }
                "is" => return None,
                // Unknown prefixes include URLs. Preserve the original
                // substring syntax, including leading hyphens in paths.
                _ => {
                    query.words.push(word);
                    continue;
                }
            };
            if value.is_empty() {
                return None;
            }
            query.fields.push((positive, field));
        }
        Some(query)
    }

    pub(super) fn matches(&self, row: &Entry, network: &Network) -> bool {
        if !self
            .fields
            .iter()
            .all(|(positive, predicate)| predicate.matches(row, network) == *positive)
        {
            return false;
        }
        if self.words.is_empty() {
            return true;
        }
        let text: String = row.line().to_lowercase();
        self.words.iter().all(|word| text.contains(word))
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::Reply;
    use super::*;
    use alloc::{vec, vec::Vec};

    #[test]
    fn relative_filters_and_overlap_intersect_without_exposing_hidden_time_or_urls() {
        let mut net = Network::default();
        for (kind, start, end) in [
            ("Doc", 83000, 83100),
            ("CSS", 83100, 83110),
            ("Fetch", 83110, 83110),
            ("Media", 83105, 83125),
            ("Fetch", 0, 83126),
        ] {
            net.record(
                "https://data.test/report?secret",
                kind,
                "GET",
                Reply::Failed("private"),
                (start, end),
            );
        }
        for (raw, expected) in [
            ("at:0", &[0][..]),
            ("at:100", &[1]),
            ("at:105", &[1, 3]),
            ("at:110", &[3]),
            ("at:125", &[]),
            ("start:>=100 end:<=110", &[1, 2]),
            ("is:overlap", &[1, 3]),
            ("type:css is:overlap -at:104", &[]),
            ("type:css is:overlap start:100 end:110", &[1]),
            ("-is:overlap ms:0", &[2]),
            ("-start:>=0", &[4]),
            ("secret", &[]),
            ("83000", &[]),
        ] {
            let query = Query::parse(raw).unwrap();
            let found: Vec<_> = net
                .rows
                .iter()
                .enumerate()
                .filter_map(|(i, row)| query.matches(row, &net).then_some(i))
                .collect();
            assert_eq!(found, expected, "{raw}");
        }
        for bad in [
            "-start:",
            "-end:>18446744073709551615",
            "-at:-1",
            "-at:12ms",
            "-at:+1",
            "-at:>1",
            "-at:18446744073709551616",
        ] {
            assert!(Query::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn only_card_headers_can_match_and_range_size_does_not_guess_from_the_body() {
        use super::super::super::super::HttpProgress;
        use orbita_web::ByteRange;
        let part = ByteRange::parse("bytes=5-279")
            .unwrap()
            .response(206, "bytes 5-279/300")
            .unwrap();
        let past = ByteRange::parse("bytes=300-")
            .unwrap()
            .response(416, "bytes */300")
            .unwrap();
        let mut net = Network::default();
        let url = "https://test.example/file?token";
        for (status, mime, declared, range, decoded) in [
            (200, "text/plain; private=token", Some(7), None, 128),
            (206, "video/webm", Some(275), Some(part), 275),
            (206, "video/webm", Some(275), None, 275),
            (416, "text/plain", Some(0), Some(past), 0),
            (200, "text/plain\nSet-Cookie: token", None, None, 0),
        ] {
            net.record(
                url,
                "Fetch",
                "GET",
                Reply::Response(&HttpProgress::Complete {
                    status,
                    url: url.into(),
                    content_type: mime.into(),
                    wire_length: declared,
                    content_range: range,
                    body: vec![0; decoded],
                }),
                (1, 7),
            );
        }
        net.record(url, "Fetch", "GET", Reply::Blocked, (3, 8));
        for (raw, rows) in [
            ("length:7 size:128", &[0][..]),
            ("length:>=275", &[1, 2]),
            ("range-size:275", &[1]),
            ("has-response-header:content-range", &[1, 3]),
            ("status:206 -has-response-header:content-range", &[2]),
            ("has-response-header:content-length", &[0, 1, 2, 3]),
            ("has-response-header:content-type", &[0, 1, 2, 3]),
            ("length:0", &[3]),
            ("size:0", &[3, 4]),
            ("range-size:0", &[]),
            ("status:416 range-size:>=0", &[]),
            ("is:blocked has-response-header:content-length", &[]),
            ("token", &[]),
        ] {
            let query = Query::parse(raw).unwrap();
            let found: Vec<_> = net
                .rows
                .iter()
                .enumerate()
                .filter_map(|(i, row)| query.matches(row, &net).then_some(i))
                .collect();
            assert_eq!(found, rows, "{raw}");
        }
        for bad in [
            "has-response-header:",
            "-has-response-header:set-cookie",
            "has-response-header:authorization",
            "-length:5k",
            "-range-size:>18446744073709551615",
        ] {
            assert!(Query::parse(bad).is_none(), "{bad}");
        }
    }
}
