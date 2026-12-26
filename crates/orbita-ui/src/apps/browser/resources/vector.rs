//! Turn the passive SVG subset of an HTML tree into a private image
//! source. The decoder is shared with external image/svg+xml responses.
//! The bridge never supplies XML tokens directly. Element and attribute
//! names are allowlisted and attribute values are escaped as XML.
use super::{Document, Viewport};
use crate::gfx::bitmap::svg;
use alloc::{collections::BTreeMap, string::String, vec::Vec};
use base64ct::{Base64, Encoding};
use core::fmt::Write;

// Bound a single vector scan and the lifetime reserve for local vectors.
// Reconciliation and resizes cannot renew this allowance.
pub(super) const INLINE_SVGS: usize = 32;

pub(super) fn looks_like_svg(bytes: &[u8]) -> bool {
    if bytes.len() > svg::MAX_BYTES {
        return false;
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let Some(start) = bytes.iter().position(|v| !v.is_ascii_whitespace()) else {
        return false;
    };
    let head = &bytes[start..];
    head.starts_with(b"<svg") || head.starts_with(b"<?xml") || head.starts_with(b"<!--")
}

pub(super) fn unescape(s: &str) -> Option<Vec<u8>> {
    let mut it = s.bytes();
    let mut decoded = Vec::with_capacity(s.len().min(svg::MAX_BYTES));
    while let Some(v) = it.next() {
        if decoded.len() >= svg::MAX_BYTES {
            return None;
        }
        decoded.push(if v == b'%' {
            let a = char::from(it.next()?).to_digit(16)?;
            let b = char::from(it.next()?).to_digit(16)?;
            (a * 16 + b) as u8
        } else {
            v
        });
    }
    Some(decoded)
}

fn element(tag: &str) -> bool {
    matches!(
        tag,
        "svg"
            | "path"
            | "rect"
            | "circle"
            | "ellipse"
            | "line"
            | "polyline"
            | "polygon"
            | "g"
            | "use"
            | "defs"
            | "symbol"
            | "lineargradient"
            | "radialgradient"
            | "stop"
    )
}

fn attr(name: &str) -> bool {
    matches!(
        name,
        "id" | "d"
            | "points"
            | "x"
            | "y"
            | "x1"
            | "y1"
            | "x2"
            | "y2"
            | "cx"
            | "cy"
            | "r"
            | "rx"
            | "ry"
            | "fx"
            | "fy"
            | "width"
            | "height"
            | "viewbox"
            | "preserveaspectratio"
            | "href"
            | "style"
            | "color"
            | "transform"
            | "fill"
            | "fill-rule"
            | "fill-opacity"
            | "opacity"
            | "stroke"
            | "stroke-width"
            | "stroke-opacity"
            | "stroke-linecap"
            | "stroke-linejoin"
            | "gradientunits"
            | "gradienttransform"
            | "offset"
            | "stop-color"
            | "stop-opacity"
            | "visibility"
            | "display"
    )
}

fn serialize(doc: &Document, index: usize, view: Viewport, budget: usize) -> Option<String> {
    let rows = &doc.tree.nodes;
    let root = &rows[index];
    let mut stack: Vec<(&str, usize)> = Vec::new();
    let mut xml = String::new();
    let mut i = index;
    while i < root.end {
        while stack.last().is_some_and(|v| v.1 <= i) {
            let (tag, _) = stack.pop()?;
            write!(xml, "</{tag}>").ok()?;
        }
        let node = &rows[i];
        if !element(&node.tag) {
            i = node.end;
            continue;
        }
        let tag = node.tag.as_str();
        write!(xml, "<{tag}").ok()?;
        if i == index && !node.has("color") {
            let ink = doc
                .boxes
                .iter()
                .find(|b| b.node == i)
                .and_then(|b| b.ink.color)
                .unwrap_or(if view.dark {
                    crate::Color::WHITE
                } else {
                    crate::Color::BLACK
                });
            write!(xml, " color=\"#{:06x}\"", ink.to_bgra_u32() & 0x00ff_ffff).ok()?;
        }
        for (key, value) in &node.attrs {
            let key = if key == "xlink:href" && !node.has("href") {
                "href"
            } else {
                key.as_str()
            };
            if !attr(key) || key == "href" && !value.starts_with('#') {
                continue;
            }
            if value.len() > 96 * 1024 || value.len() + xml.len() > budget {
                return None;
            }
            write!(xml, " {key}=\"").ok()?;
            for c in value.chars() {
                match c {
                    '"' => xml.push_str("&quot;"),
                    '&' => xml.push_str("&amp;"),
                    '<' => xml.push_str("&lt;"),
                    '>' => xml.push_str("&gt;"),
                    _ => xml.push(c),
                }
                if xml.len() > budget {
                    return None;
                }
            }
            xml.push('"');
        }
        if node.end == i + 1 {
            xml.push_str("/>");
        } else {
            xml.push('>');
            stack.push((tag, node.end));
        }
        if xml.len() > budget {
            return None;
        }
        i += 1;
    }
    for (tag, _) in stack.into_iter().rev() {
        write!(xml, "</{tag}>").ok()?;
    }
    (xml.len() <= budget).then_some(xml)
}

pub(super) fn inline(doc: &Document, view: Option<Viewport>) -> BTreeMap<u32, String> {
    let mut sources = BTreeMap::new();
    let Some(view) = view else {
        return sources;
    };
    let mut budget = 768 * 1024;
    let mut end = 0;
    for (i, node) in doc.tree.nodes.iter().enumerate() {
        if i < end || node.tag != "svg" {
            continue;
        }
        end = node.end;
        if sources.len() >= INLINE_SVGS || budget == 0 {
            break;
        }
        if let Some(xml) = serialize(doc, i, view, budget.min(svg::MAX_BYTES)) {
            budget -= xml.len();
            let mut url = String::from("data:image/svg+xml;base64,");
            url.push_str(&Base64::encode_string(xml.as_bytes()));
            sources.insert(node.key, url);
        }
    }
    sources
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::browser::resources::{Preferences, REQUESTS, Resources, Role};
    use alloc::format;

    const URL: &str = "https://site.test/";

    fn resources() -> Resources {
        Resources {
            viewport: Some(Viewport::default()),
            ..Resources::default()
        }
    }

    #[test]
    fn native_icons_leave_the_network_slots_for_navigation() {
        let html = format!(
            "{}<img src='data:image/png;base64,AAAA'><img src='/poster.jpg'>",
            "<svg><path d='M1 1L2 2'/></svg>".repeat(INLINE_SVGS + 1)
        );
        let mut r = resources();
        let mut doc = Document::html(&html, true).unwrap();
        r.scan(&mut doc, URL, Preferences::default());
        assert_eq!(r.vector_jobs, INLINE_SVGS);
        assert_eq!(r.attempts, 2);
        assert_eq!(r.queue.len(), INLINE_SVGS + 2);
        assert_eq!(
            r.queue.iter().filter(|q| q.role == Role::Image
                && q.url.starts_with("data:image/svg+xml;base64,")).count(),
            INLINE_SVGS
        );
        r.module(URL, "next.js");
        assert_eq!(r.reserved_imports, 1);
        assert_eq!(r.attempts, 2);
        assert!(r.queue.iter().any(|q| q.url == "https://site.test/next.js"));
    }

    #[test]
    fn repeated_replacements_cannot_recharge_either_pool() {
        let mut r = resources();
        r.attempts = REQUESTS;
        for k in 0..=INLINE_SVGS {
            let markup = format!(
                "<svg><path d='M1 1L2 {k}'/></svg><img src='/art{k}.svg'><img src='data:image/png;base64,AAAA'>"
            );
            let mut doc = Document::html(&markup, true).unwrap();
            r.scan(&mut doc, URL, Preferences::default());
            if k < INLINE_SVGS {
                let q = r.queue.pop_front().unwrap();
                assert!(q.url.starts_with("data:image/svg+xml;base64,"));
                assert!(!q.anonymous);
            }
            assert!(r.queue.is_empty());
            assert_eq!(r.vector_jobs, (k + 1).min(INLINE_SVGS));
            assert_eq!(r.attempts, REQUESTS);
        }
    }
}
