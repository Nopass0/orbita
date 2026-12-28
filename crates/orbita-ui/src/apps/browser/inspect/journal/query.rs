//! Resolve predicates only against the sanitized request retained by the
//! inspector. Do not consult the page URL or the underlying transfer.
use super::network::Entry;
use alloc::{string::String, vec::Vec};
use core::ops::RangeInclusive;

enum Predicate<'a> {
    Method(&'a str),
    Kind(&'a str),
    Status(RangeInclusive<u16>),
    Domain(&'a str),
    Mime(&'a str),
    Elapsed(RangeInclusive<u64>),
    Bytes(RangeInclusive<u64>),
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
    fn matches(&self, row: &Entry) -> bool {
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
            Self::Elapsed(range) => row.elapsed.is_some_and(|ms| range.contains(&u64::from(ms))),
            Self::Bytes(range) => row.failure.is_none() && range.contains(&(row.bytes as u64)),
            Self::State(state) => match *state {
                "ok" => (200..300).contains(&row.status),
                "error" => error(row),
                "http-error" => row.status >= 400,
                "blocked" => row.failure == Some("BLOCKED"),
                "network" => row.failure.is_some_and(|e| e != "BLOCKED"),
                "redirect" => row.target.is_some(),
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
                "ms" => Predicate::Elapsed(amount(value)?),
                "is" if matches!(
                    value,
                    "ok" | "error" | "http-error" | "network" | "blocked" | "redirect"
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

    pub(super) fn matches(&self, row: &Entry) -> bool {
        if !self
            .fields
            .iter()
            .all(|(positive, predicate)| predicate.matches(row) == *positive)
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
