//! Literal file paths and HTTP references. A link from a remote page can
//! never request a file, a shell command or a privileged internal route.

use alloc::{format, string::String, vec::Vec};

use super::Problem;

pub(super) const HELP: &str = "orbita:help";
pub(super) const HOME: &str = "orbita:home";
pub(super) const LIMIT: usize = orbita_web::URL_LIMIT;
use orbita_web::Address;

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

fn web(raw: &str) -> Result<String, Problem> {
    Address::parse(raw)
        .map(Address::into_string)
        .ok_or(Problem::Invalid)
}

/// Migrate the retired prefix at a trusted launch boundary. Keep invalid
/// addresses intact so normal validation rejects them. Never use this for
/// links, redirects or requests initiated by a document.
pub(super) fn launch_address(input: &str) -> &str {
    if let Some(url) = input.strip_prefix("servo:")
        && validate(input).is_ok()
        && (url.starts_with("https://") || url.starts_with("http://"))
        && Address::parse(url).is_some()
    {
        return url;
    }
    input
}

/// Interpret only an explicit user address or a previously stored address.
pub(super) fn typed(input: &str) -> Result<String, Problem> {
    let input = input.trim();
    validate(input)?;
    if let Some(panel) = super::Panel::route(input) {
        return Ok(panel.address().into());
    }
    if input == HOME || input == HELP {
        return Ok(input.into());
    }
    let path = input.strip_prefix("file://").unwrap_or(input);
    if path.starts_with('/') {
        return Ok(normalize(path));
    }
    let server = input.split(['/', '?', '#']).next().unwrap_or("");
    let host = server.split(':').next().unwrap_or("");
    if input.starts_with("http://") || input.starts_with("https://") || server.ends_with(':') {
        return web(input);
    }
    if host.eq_ignore_ascii_case("localhost") || host.parse::<core::net::Ipv4Addr>().is_ok() {
        return web(&format!("http://{input}"));
    }
    if host.contains('.') {
        return web(&format!("https://{input}"));
    }
    Err(Problem::Invalid)
}

/// Keep fragments for same-document navigation and bookmarks. Network
/// endpoints always use the separate typed()/follow() normalization.
pub(super) fn display(input: &str) -> Result<String, Problem> {
    let url = typed(input)?;
    with_anchor(url, input.trim())
}

pub(super) fn with_anchor(mut url: String, raw: &str) -> Result<String, Problem> {
    if let Some((_, name)) = raw.split_once('#')
        && Address::parse(&url).is_some()
    {
        if name.contains(char::is_control) || name.contains('\\') || name.len() > LIMIT {
            return Err(Problem::Invalid);
        }
        url.push('#');
        url.push_str(&name.replace(' ', "%20"));
        if url.len() > LIMIT {
            return Err(Problem::Invalid);
        }
    }
    Ok(url)
}

/// Resolve a link relative to a trusted origin. Never apply the address bar's
/// local-path shortcut to a reference in a fetched HTTP document.
pub(super) fn follow(base: &str, href: &str) -> Result<String, Problem> {
    let href = href.trim();
    validate(href)?;
    if let Some(url) = Address::parse(base) {
        return url
            .resolve(href)
            .map(Address::into_string)
            .ok_or(Problem::Invalid);
    }
    if href.starts_with("//") {
        return web(&format!("https:{href}"));
    }
    if href.contains("://") {
        return web(href);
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
    let path = base.split('?').next().unwrap_or("");
    let resolved = if href.starts_with('/') {
        String::from(href)
    } else if href.starts_with('?') {
        format!("{path}{href}")
    } else {
        let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
        format!("{dir}/{href}")
    };
    typed(&resolved)
}

#[cfg(test)]
#[test]
fn legacy_launch_prefix_only_migrates_a_valid_web_address() {
    for raw in [
        "servo:/home/user/doc", "servo:file:///home/user/doc", "servo:orbita:settings",
        "servo:https://example.org/\nopen editor", "servo:servo:https://example.org/",
        "servo:https://example.org/\\file", "servo:bad", "servo:http://",
    ] {
        assert_eq!(launch_address(raw), raw);
        assert!(typed(raw).is_err());
    }
    let raw = "servo:https://example.org/page#section";
    assert_eq!(launch_address(raw), "https://example.org/page#section");
    assert_eq!(launch_address("servo:http://example.org/"), "http://example.org/");
    assert!(follow("https://example.test/", raw).is_err());
}
