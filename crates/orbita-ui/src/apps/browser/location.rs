//! Literal file paths and HTTP references. A link from a remote page can
//! never request a file, a shell command or a privileged internal route.

use alloc::{format, string::String, vec::Vec};

use super::Problem;

pub(super) const HOME: &str = "orbita:home";
pub(super) const LIMIT: usize = 1024;

fn validate(input: &str) -> Result<(), Problem> {
    if input.is_empty()
        || input.len() > LIMIT
        || input.contains(char::is_control)
        || input.contains('\\')
    {
        return Err(Problem::Invalid);
    }
    Ok(())
}

/// Normalize a path without interpreting file names as shell syntax.
fn normalize(path: &str) -> String {
    let mut parts = Vec::new();
    for piece in path.split('/') {
        match piece {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    let mut result = format!("/{}", parts.join("/"));
    if !parts.is_empty() && (path.ends_with('/') || path.ends_with("/.") || path.ends_with("/..")) {
        result.push('/');
    }
    result
}

fn web(scheme: &str, raw: &str) -> Result<String, Problem> {
    let raw = raw.split('#').next().unwrap_or("");
    let (server, tail) = raw.split_at(raw.find(['/', '?']).unwrap_or(raw.len()));
    if server.is_empty()
        || server.contains('@')
        || !server.is_ascii()
        || server.contains(char::is_whitespace)
    {
        return Err(Problem::Invalid);
    }
    let path = tail.split_once('?').map_or(tail, |(path, _)| path);
    let mut address = format!("{scheme}://{}", server.to_ascii_lowercase());
    for byte in normalize(path).bytes().chain(tail[path.len()..].bytes()) {
        if byte.is_ascii_graphic() && !matches!(byte, b'<' | b'>' | b'"') {
            address.push(char::from(byte));
        } else {
            let hex = b"0123456789ABCDEF";
            address.push('%');
            address.push(char::from(hex[(byte >> 4) as usize]));
            address.push(char::from(hex[(byte & 15) as usize]));
        }
        if address.len() > LIMIT {
            return Err(Problem::Invalid);
        }
    }
    validate(&address)?;
    Ok(address)
}

/// Interpret only an explicit user address or a previously stored address.
pub(super) fn typed(input: &str) -> Result<String, Problem> {
    let input = input.trim();
    validate(input)?;
    if input == HOME {
        return Ok(HOME.into());
    }
    let path = input.strip_prefix("file://").unwrap_or(input);
    if path.starts_with('/') {
        return Ok(normalize(path));
    }
    if let Some((scheme, raw)) = input.split_once("://") {
        if scheme.eq_ignore_ascii_case("https") {
            return web("https", raw);
        }
        if scheme.eq_ignore_ascii_case("http") {
            return web("http", raw);
        }
        return Err(Problem::Invalid);
    }
    let server = input.split(['/', '?', '#']).next().unwrap_or("");
    let host = server.split(':').next().unwrap_or("");
    if host.eq_ignore_ascii_case("localhost") || host.parse::<core::net::Ipv4Addr>().is_ok() {
        return web("http", input);
    }
    if host.contains('.')
        && host.split('.').all(|piece| {
            !piece.is_empty()
                && piece
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return web("https", input);
    }
    Err(Problem::Invalid)
}

/// Resolve a link relative to a trusted origin. Never apply the address bar's
/// local-path shortcut to a reference in a fetched HTTP document.
pub(super) fn follow(base: &str, href: &str) -> Result<String, Problem> {
    let href = href.trim();
    validate(href)?;
    if href
        .split_once("://")
        .is_some_and(|(s, _)| s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https"))
    {
        return typed(href);
    }
    if href.starts_with("//") {
        let scheme = if base.starts_with("http://") {
            "http"
        } else {
            "https"
        };
        return typed(&format!("{scheme}:{href}"));
    }
    if href
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .contains(':')
    {
        return Err(Problem::Invalid);
    }
    let href = href.split('#').next().unwrap_or("");
    if href.is_empty() {
        return Ok(base.into());
    }
    let (prefix, path) = if let Some((scheme, raw)) = base
        .split_once("://")
        .filter(|(s, _)| matches!(*s, "http" | "https"))
    {
        let pos = raw.find('/').ok_or(Problem::Invalid)? + scheme.len() + 3;
        base.split_at(pos)
    } else {
        ("", base)
    };
    let path = path.split('?').next().unwrap_or("");
    let resolved = if href.starts_with('/') {
        format!("{prefix}{href}")
    } else if href.starts_with('?') {
        format!("{prefix}{path}{href}")
    } else {
        let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
        format!("{prefix}{dir}/{href}")
    };
    typed(&resolved)
}
