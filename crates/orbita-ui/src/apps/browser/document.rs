//! Bounded UTF-8 text and HTML reader. This parser emits styled text and
//! inert references only. Nothing in a document initiates IO or runs code.

use super::{Problem, location};
use crate::{
    color::Color,
    gfx::text::Face,
    tokens::{TextStyle, text},
};
use alloc::{string::String, vec::Vec};

#[derive(Clone, Copy)]
pub(super) struct Style {
    pub text: TextStyle,
    pub color: Option<Color>,
    pub background: Option<Color>,
    pub link: Option<usize>,
    pub underline: bool,
    hidden: bool,
    pre: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            text: text::BODY_LG,
            color: None,
            background: None,
            link: None,
            underline: false,
            hidden: false,
            pre: false,
        }
    }
}

pub(super) struct Span {
    pub content: String,
    pub style: Style,
    pub break_before: Option<f32>,
}

#[derive(Default)]
pub(super) struct Document {
    pub title: String,
    pub spans: Vec<Span>,
    pub links: Vec<String>,
}

fn entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut pieces = input.split('&');
    out.push_str(pieces.next().unwrap_or(""));
    for piece in pieces {
        let Some((name, tail)) = piece.split_once(';').filter(|(name, _)| name.len() <= 12) else {
            out.push('&');
            out.push_str(piece);
            continue;
        };
        let ch = match name {
            "gt" => Some('>'),
            "lt" => Some('<'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "amp" => Some('&'),
            "nbsp" => Some(' '),
            "mdash" => Some('—'),
            "ndash" => Some('–'),
            "copy" => Some('©'),
            _ if name.starts_with("#x") || name.starts_with("#X") => {
                u32::from_str_radix(&name[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ => name
                .strip_prefix('#')
                .and_then(|s| s.parse::<u32>().ok())
                .and_then(char::from_u32),
        };
        if let Some(ch) = ch.filter(|c| !c.is_control()) {
            out.push(ch);
            out.push_str(tail);
        } else {
            out.push('&');
            out.push_str(piece);
        }
    }
    out
}

fn tag_end(input: &str) -> Option<usize> {
    let mut quote = None;
    for (i, b) in input.bytes().enumerate() {
        match (quote, b) {
            (None, b'>') => return Some(i),
            (None, b'\'' | b'"') => quote = Some(b),
            (Some(q), _) if b == q => quote = None,
            _ => {}
        }
    }
    None
}

#[derive(Default)]
struct Attrs<'a> {
    href: Option<&'a str>,
    style: &'a str,
    id: &'a str,
    class: &'a str,
    alt: &'a str,
    hidden: bool,
}

fn attrs(mut input: &str) -> Attrs<'_> {
    let mut result = Attrs::default();
    while !input.trim_start().is_empty() {
        input = input.trim_start();
        let len = input
            .find(|c: char| c.is_whitespace() || c == '=')
            .unwrap_or(input.len());
        if len == 0 {
            break;
        }
        let name = &input[..len];
        input = input[len..].trim_start();
        if name.eq_ignore_ascii_case("hidden") {
            result.hidden = true;
        }
        let Some(after) = input.strip_prefix('=') else {
            continue;
        };
        input = after.trim_start();
        let value;
        if let Some(q @ ('\'' | '"')) = input.chars().next() {
            let Some((body, rest)) = input[1..].split_once(q) else {
                break;
            };
            value = body;
            input = rest;
        } else {
            let len = input.find(char::is_whitespace).unwrap_or(input.len());
            value = &input[..len];
            input = &input[len..];
        }
        match name.to_ascii_lowercase().as_str() {
            "href" if value.len() <= location::LIMIT => result.href = Some(value),
            "style" => result.style = value,
            "class" => result.class = value,
            "id" => result.id = value,
            "alt" => result.alt = value,
            _ => {}
        }
    }
    result
}

fn color(value: &str) -> Option<Color> {
    let hex = value.strip_prefix('#')?;
    let n = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        3 => Some(Color::rgb_hex(
            (((n >> 8) << 16) | ((n & 0xf0) << 4) | (n & 15)) * 17,
        )),
        6 => Some(Color::rgb_hex(n)),
        _ => None,
    }
}

fn style(mut style: Style, rules: &str) -> Style {
    for decl in rules.split(';').take(32) {
        let Some((key, value)) = decl.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "display" if value == "none" => style.hidden = true,
            "color" => style.color = color(value).or(style.color),
            "background" | "background-color" => {
                style.background = color(value).or(style.background)
            }
            "font-weight" if matches!(value, "bold" | "600" | "700" | "800" | "900") => {
                style.text.face = Face::Sans700
            }
            "font-family" if value == "monospace" => style.text.face = Face::Mono400,
            "text-decoration" if value == "underline" => style.underline = true,
            "font-size" => {
                if let Some(px) = value.strip_suffix("px").and_then(|s| s.parse::<u16>().ok()) {
                    style.text.size = px.clamp(10, 48) as f32;
                    style.text.line = style.text.size * 1.4;
                }
            }
            _ => {}
        }
    }
    style
}

fn block(tag: &str) -> Option<f32> {
    Some(match tag {
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => 16.0,
        "p" | "pre" | "blockquote" | "section" | "article" => 8.0,
        "div" | "main" | "ul" | "ol" | "li" | "tr" | "hr" | "br" | "header" | "footer" => 0.0,
        _ => return None,
    })
}

impl Document {
    pub fn plain(input: &str) -> Self {
        let mut doc = Self::default();
        doc.spans.push(Span {
            content: input.replace('\r', ""),
            break_before: None,
            style: Style {
                text: text::MONO_MD,
                pre: true,
                ..Style::default()
            },
        });
        doc
    }

    fn append(&mut self, raw: &str, style: Style, gap: &mut Option<f32>) -> Result<(), Problem> {
        if style.hidden || raw.is_empty() {
            return Ok(());
        }
        let mut content = entities(raw);
        if !style.pre {
            let mut was_space =
                gap.is_some() || self.spans.last().is_none_or(|s| s.content.ends_with(' '));
            content.retain(|ch| {
                let keep = !ch.is_whitespace() || !was_space;
                was_space = ch.is_whitespace();
                keep
            });
            if content.contains(['\n', '\r', '\t']) {
                content = content.replace(['\n', '\r', '\t'], " ");
            }
        }
        if !content.is_empty() {
            if self.spans.len() >= 2048 {
                return Err(Problem::Limit);
            }
            self.spans.push(Span {
                content,
                style,
                break_before: gap.take(),
            });
        }
        Ok(())
    }

    pub fn html(mut input: &str, use_css: bool) -> Result<Self, Problem> {
        let mut doc = Self::default();
        let mut inherited = Style::default();
        let mut stack: Vec<(String, Style)> = Vec::new();
        let mut gap = None;
        let mut rules: Vec<(&str, &str)> = Vec::new();
        let mut count = 0;
        while let Some((before, rest)) = input.split_once('<') {
            doc.append(before, inherited, &mut gap)?;
            count += 1;
            if count > 8192 {
                return Err(Problem::Limit);
            }
            if let Some(rest) = rest.strip_prefix("!--") {
                input = rest.split_once("-->").map_or("", |(_, tail)| tail);
                continue;
            }
            let Some(end) = tag_end(rest) else {
                return Ok(doc);
            };
            input = &rest[end + 1..];
            let token = rest[..end].trim();
            let closing = token.starts_with('/');
            let raw = token.trim_start_matches('/');
            let len = raw
                .find(|c: char| c.is_whitespace() || c == '/')
                .unwrap_or(raw.len());
            let tag = raw[..len].to_ascii_lowercase();
            let name = tag.as_str();
            if closing {
                if let Some(i) = stack.iter().rposition(|(tag, _)| tag == name) {
                    inherited = stack[i].1;
                    stack.truncate(i);
                    if let Some(space) = block(name) {
                        gap = Some(space);
                    }
                }
                continue;
            }
            if matches!(name, "script" | "style" | "title" | "iframe" | "template") {
                // Skip raw text without tokenizing its contents as HTML.
                let close = alloc::format!("</{name}>");
                let Some(i) = input
                    .as_bytes()
                    .windows(close.len())
                    .position(|w| w.eq_ignore_ascii_case(close.as_bytes()))
                else {
                    return Ok(doc);
                };
                let body = &input[..i];
                if name == "title" {
                    doc.title = entities(body.trim()).chars().take(120).collect();
                }
                if name == "style" && use_css {
                    for rule in body.split('}').take(64) {
                        if let Some((selector, declarations)) = rule.split_once('{')
                            && rules.len() < 64
                            && selector.len() <= 64
                            && declarations.len() <= 512
                        {
                            rules.push((selector.trim(), declarations));
                        }
                    }
                }
                input = &input[i + close.len()..];
                continue;
            }
            if matches!(
                name,
                "" | "!doctype" | "link" | "meta" | "input" | "source" | "base" | "wbr"
            ) {
                continue;
            }
            let attr = attrs(&raw[len..]);
            let mut next = inherited;
            next.hidden |= attr.hidden || name == "head";
            match name {
                "h1" => {
                    next.text = TextStyle {
                        size: 32.,
                        line: 42.,
                        ..text::TITLE_LG
                    }
                }
                "h2" => next.text = text::TITLE_LG,
                "h3" | "h4" | "h5" | "h6" => next.text = text::TITLE_MD,
                "strong" | "b" => next.text.face = Face::Sans700,
                "u" => next.underline = true,
                "pre" | "code" | "kbd" => {
                    next.pre |= name == "pre";
                    next.text = text::MONO_MD;
                }
                "a" => {
                    if let Some(link) = attr.href {
                        next.link = Some(doc.links.len());
                        next.underline = true;
                        doc.links.push(entities(link));
                    }
                }
                _ => {}
            }
            if use_css {
                for &(selector, declarations) in &rules {
                    if selector == name
                        || selector.strip_prefix('#') == Some(attr.id)
                        || selector
                            .strip_prefix('.')
                            .is_some_and(|c| attr.class.split_whitespace().any(|v| v == c))
                    {
                        next = style(next, declarations);
                    }
                }
                next = style(next, attr.style);
            }
            if !next.hidden
                && let Some(space) = block(name)
            {
                // A separator between inline runs is significant, but an
                // indentation-only span before a new block is not.
                if doc
                    .spans
                    .last()
                    .is_some_and(|s| !s.style.pre && s.content == " ")
                {
                    doc.spans.pop();
                }
                gap = Some(space.max(gap.unwrap_or(0.)));
            }
            match name {
                "li" => doc.append("• ", next, &mut gap)?,
                "img" => doc.append(attr.alt, next, &mut gap)?,
                "td" | "th" => doc.append(" ", next, &mut gap)?,
                _ => {}
            }
            if !matches!(name, "br" | "hr" | "img") && !token.ends_with('/') {
                if stack.len() >= 48 {
                    return Err(Problem::Limit);
                }
                stack.push((tag, inherited));
                inherited = next;
            }
        }
        doc.append(input, inherited, &mut gap)?;
        Ok(doc)
    }
}
