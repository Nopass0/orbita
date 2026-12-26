//! A bounded line and block layout. Retain display runs, never a second
//! editable source buffer. Rebuild only after an edit, zoom or resize.
use crate::{
    geom::Rect,
    gfx::text::{Face, Fonts},
    tokens::TextStyle,
};
use alloc::{string::String, vec::Vec};
use core::ops::Range;
use orbita_abi::appearance::Language;

const MAX_RUNS: usize = 12_288;
const MAX_BLOCKS: usize = 4096;
const MAX_LINKS: usize = 512;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tone {
    Body,
    Heading,
    Emphasis,
    InlineCode,
    Code,
    Link(usize),
    Strike,
}

pub(super) struct Run {
    pub bounds: Rect,
    pub text: String,
    pub font: TextStyle,
    pub tone: Tone,
}

pub(super) enum Shape {
    Bullet,
    Number(String),
    Check(bool),
    Aside {
        warning: bool,
    },
    Code {
        language: String,
        lines: Range<usize>,
    },
    Divider,
}

pub(super) struct Block {
    pub bounds: Rect,
    pub shape: Shape,
}

pub(super) type Key = (f32, f32, u64, Language);

pub(super) struct Page {
    pub key: Key,
    pub height: f32,
    pub runs: Vec<Run>,
    pub blocks: Vec<Block>,
    pub links: Vec<String>,
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.bytes().take_while(|b| *b == b'#').count();
    if !(1..=6).contains(&level) || !line[level..].starts_with(char::is_whitespace) {
        return None;
    }
    let title = line[level..].trim();
    let stripped = title.trim_end_matches('#');
    Some((
        level,
        if stripped.ends_with(char::is_whitespace) {
            stripped.trim_end()
        } else {
            title
        },
    ))
}

fn marker(line: &str) -> Option<(Shape, &str)> {
    let sign = *line.as_bytes().first()?;
    if matches!(sign, b'*' | b'-' | b'+') && line[1..].starts_with(char::is_whitespace) {
        let after = line[1..].trim_start();
        if let Some(first) = after.get(..3)
            && matches!(first, "[x]" | "[X]" | "[ ]")
            && (after.len() == 3 || after[3..].starts_with(char::is_whitespace))
        {
            return Some((Shape::Check(first != "[ ]"), after[3..].trim_start()));
        }
        return Some((Shape::Bullet, after));
    }
    let n = line.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=9).contains(&n)
        && line[n..].starts_with(['.', ')'])
        && line[n + 1..].starts_with(char::is_whitespace)
    {
        return Some((
            Shape::Number(String::from(&line[..=n])),
            line[n + 1..].trim_start(),
        ));
    }
    None
}

fn divider(line: &str) -> bool {
    let Some(first) = line.as_bytes().first() else {
        return false;
    };
    matches!(first, b'-' | b'_' | b'*')
        && line.bytes().filter(|b| b == first).count() >= 3
        && line.bytes().all(|b| b == *first || b.is_ascii_whitespace())
}

fn fence(line: &str) -> Option<(&str, &str)> {
    let first = *line.as_bytes().first()?;
    if !matches!(first, b'`' | b'~') {
        return None;
    }
    let n = line.bytes().take_while(|b| *b == first).count();
    (n >= 3).then(|| (&line[..n], line[n..].trim()))
}

fn annotation(line: &str, lang: Language) -> Option<(&'static str, bool, &str)> {
    let (name, rest) = line.strip_prefix("[!")?.split_once(']')?;
    let (title, warn) = match name {
        "NOTE" => (lang.text("Примечание", "Note"), false),
        "TIP" => (lang.text("Совет", "Tip"), false),
        "IMPORTANT" => (lang.text("Важно", "Important"), true),
        "WARNING" => (lang.text("Внимание", "Warning"), true),
        "CAUTION" => (lang.text("Осторожно", "Caution"), true),
        _ => return None,
    };
    Some((title, warn, rest.trim()))
}

fn font(size: f32, face: Face) -> TextStyle {
    TextStyle {
        face,
        size,
        line: size * 1.55,
        tracking: 0.,
    }
}

struct Line<'a> {
    fonts: &'a mut Fonts,
    page: &'a mut Page,
    left: f32,
    right: f32,
    x: f32,
    base: TextStyle,
}

impl Line<'_> {
    fn newline(&mut self) {
        self.x = self.left;
        self.page.height += self.base.line;
    }

    fn push(&mut self, value: &str, font: TextStyle, tone: Tone, w: f32) -> Option<()> {
        if value.is_empty() {
            return Some(());
        }
        let bounds = Rect::new(self.x, self.page.height, w, self.base.line);
        self.x += w;
        if let Some(last) = self.page.runs.last_mut()
            && last.tone == tone
            && last.font == font
            && last.bounds.y == bounds.y
            && (last.bounds.right() - bounds.x).abs() < 0.01
        {
            last.text.push_str(value);
            last.bounds.w += w;
            return Some(());
        }
        if self.page.runs.len() >= MAX_RUNS {
            return None;
        }
        self.page.runs.push(Run {
            bounds,
            text: String::from(value),
            font,
            tone,
        });
        Some(())
    }

    fn text(&mut self, raw: &str, face: Face, tone: Tone) -> Option<()> {
        let code = tone == Tone::InlineCode;
        let font = if code {
            TextStyle {
                face: Face::Mono400,
                size: self.base.size * 0.89,
                ..self.base
            }
        } else {
            TextStyle { face, ..self.base }
        };
        let pad = if code { 4. } else { 0. };
        if code {
            self.x += pad
        }
        for token in raw.split_inclusive(char::is_whitespace) {
            let mut word = token;
            if tone != Tone::Code && self.x == self.left {
                word = word.trim_start();
            }
            if word.is_empty() {
                continue;
            }
            let w = self.fonts.measure(&font, word, 1.);
            if self.x + w + pad > self.right && self.x > self.left + pad {
                self.newline();
                self.x += pad;
            }
            if self.x + w + pad <= self.right {
                self.push(word, font, tone, w)?;
                continue;
            }
            // Split very long commands or URLs only at Unicode boundaries,
            // measuring the complete word once rather than each prefix.
            let caret = self.fonts.caret_positions(&font, word);
            let (mut first, mut start) = (0, 0);
            for (i, (byte, _)) in word.char_indices().enumerate() {
                if byte > start && self.x + caret[i + 1] - caret[first] + pad > self.right {
                    self.push(&word[start..byte], font, tone, caret[i] - caret[first])?;
                    self.newline();
                    self.x += pad;
                    first = i;
                    start = byte;
                }
            }
            self.push(
                &word[start..],
                font,
                tone,
                caret.last().copied()? - caret[first],
            )?;
        }
        self.x += pad;
        Some(())
    }

    fn link(&mut self, label: &str, address: &str) -> Option<()> {
        if self.page.links.len() < MAX_LINKS
            && let Some(url) = orbita_web::Address::parse(address)
        {
            let index = self.page.links.len();
            self.page.links.push(url.into_string());
            self.text(label, Face::Sans600, Tone::Link(index))
        } else {
            self.text(label, self.base.face, Tone::Body)
        }
    }

    fn inline(&mut self, mut s: &str, main: Tone) -> Option<()> {
        // Bound unmatched delimiter work even on generated punctuation.
        for _ in 0..256 {
            let Some(i) = s.find(['[', '!', '<', '*', '_', '`', '~', '\\']) else {
                break;
            };
            let adjacent = i > 0 && s[..i].ends_with(char::is_alphanumeric);
            self.text(&s[..i], self.base.face, main)?;
            s = &s[i..];
            if let Some(other) = s.strip_prefix('\\')
                && let Some(c) = other.chars().next().filter(char::is_ascii_punctuation)
            {
                self.text(&other[..c.len_utf8()], self.base.face, main)?;
                s = &other[c.len_utf8()..];
                continue;
            }
            if s.starts_with('<')
                && let Some((url, tail)) = s[1..].split_once('>')
                && orbita_web::Address::parse(url).is_some()
            {
                self.link(url, url)?;
                s = tail;
                continue;
            }
            let image = s.starts_with("![");
            let start = if image { 2 } else { 1 };
            if (image || s.starts_with('['))
                && let Some((label, dest)) = s[start..].split_once("](")
                && !label.contains('[')
                && let Some((url, tail)) = dest.split_once(')')
            {
                if image {
                    self.text(label, self.base.face, main)?;
                } else {
                    self.link(label, url)?;
                }
                s = tail;
                continue;
            }
            let (delimiter, face, tone) = if s.starts_with("**") || s.starts_with("__") {
                (&s[..2], Face::Sans700, main)
            } else if s.starts_with("~~") {
                ("~~", self.base.face, Tone::Strike)
            } else if s.starts_with('`') {
                ("`", Face::Mono400, Tone::InlineCode)
            } else if s.starts_with('*') || s.starts_with('_') && !adjacent {
                (&s[..1], Face::Sans500, Tone::Emphasis)
            } else {
                ("", self.base.face, main)
            };
            if !delimiter.is_empty()
                && let Some((value, tail)) = s[delimiter.len()..].split_once(delimiter)
                && !value.is_empty()
                && (tone == Tone::InlineCode || value.trim() == value)
            {
                self.text(value, face, tone)?;
                s = tail;
            } else {
                self.text(&s[..1], self.base.face, main)?;
                s = &s[1..];
            }
        }
        self.text(s, self.base.face, main)
    }
}

impl Page {
    pub fn compose(lines: &[String], key: Key, fonts: &mut Fonts) -> Option<Self> {
        if lines.len() > 8192
            || lines.iter().any(|s| s.len() > 16_384)
            || lines.iter().map(String::len).sum::<usize>() > 256 * 1024
        {
            return None;
        }
        let (width, size, _, lang) = key;
        let body = font(size, Face::Sans400);
        let mut page = Self {
            key,
            height: if width < 500. { 18. } else { 25. },
            runs: Vec::new(),
            blocks: Vec::new(),
            links: Vec::new(),
        };
        let mut i = 0;
        while i < lines.len() {
            let raw = &lines[i];
            let s = raw.trim();
            i += 1;
            if s.is_empty() {
                if i > 1 && !lines[i - 2].trim().is_empty() {
                    page.height += size * 0.45;
                }
                continue;
            }
            if page.blocks.len() >= MAX_BLOCKS {
                return None;
            }
            let top = page.height;
            if let Some((mark, spec)) = fence(s) {
                let language = spec
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .chars()
                    .take(30)
                    .collect();
                let first = i;
                page.height += 42.;
                let code = font((size * 0.9).max(12.), Face::Mono400);
                while i < lines.len() {
                    let value = lines[i].trim_end();
                    if value.trim_start().starts_with(mark)
                        && value
                            .trim_start()
                            .trim_matches(mark.as_bytes()[0] as char)
                            .is_empty()
                    {
                        break;
                    }
                    let mut row = page.line(fonts, code, 15., 15.);
                    row.text(&value.replace('\t', "    "), Face::Mono400, Tone::Code)?;
                    row.newline();
                    i += 1;
                }
                page.height += 12.;
                page.panel(
                    top,
                    Shape::Code {
                        language,
                        lines: first..i,
                    },
                );
                i += 1;
                page.height += 9.;
                continue;
            }
            if s.starts_with('>') {
                let content = s[1..].trim();
                let mut warn = false;
                page.height += 11.;
                let mut leading = content;
                if let Some((title, warning, rest)) = annotation(content, lang) {
                    warn = warning;
                    leading = rest;
                    let mut row = page.line(fonts, body, 17., 12.);
                    row.text(title, Face::Sans700, Tone::Heading)?;
                    row.newline();
                }
                if !leading.is_empty() {
                    let mut row = page.line(fonts, body, 17., 12.);
                    row.inline(leading, Tone::Body)?;
                    row.newline();
                }
                while let Some(part) = lines.get(i).and_then(|s| s.trim().strip_prefix('>')) {
                    let mut row = page.line(fonts, body, 17., 12.);
                    row.inline(part.trim(), Tone::Body)?;
                    row.newline();
                    i += 1;
                }
                page.height += 11.;
                page.panel(top, Shape::Aside { warning: warn });
                page.height += 8.;
                continue;
            }
            let setext = lines.get(i).map(|s| s.trim()).filter(|s| {
                s.len() >= 3 && (s.bytes().all(|b| b == b'=') || s.bytes().all(|b| b == b'-'))
            });
            if let Some((level, title)) = heading(s).or_else(|| {
                setext.map(|rule| {
                    i += 1;
                    (if rule.starts_with('=') { 1 } else { 2 }, s)
                })
            }) {
                if !page.runs.is_empty() {
                    page.height += size * 0.5;
                }
                let factor = match level {
                    1 => 1.85,
                    2 => 1.4,
                    3 => 1.18,
                    _ => 1.04,
                };
                let h = size * factor;
                let heading = TextStyle {
                    face: Face::Sans700,
                    size: h,
                    line: h * 1.23,
                    tracking: -0.25,
                };
                let mut row = page.line(fonts, heading, 0., 0.);
                row.inline(title, Tone::Heading)?;
                row.newline();
                page.height += size * 0.42;
                continue;
            }
            if divider(s) {
                page.height += 17.;
                page.panel(top, Shape::Divider);
                continue;
            }
            if let Some((shape, value)) = marker(s) {
                let indent = ((raw.len() - raw.trim_start().len()) as f32 * 6.).min(width * 0.26);
                let gutter = match &shape {
                    Shape::Number(n) => fonts
                        .measure(&body, n, 1.)
                        .max((body.line - 2.).clamp(16., 26.)),
                    Shape::Check(_) => 26.,
                    _ => 21.,
                };
                let bounds = Rect::new(indent, top, gutter, body.line);
                let gap = if matches!(shape, Shape::Number(_)) {
                    10.
                } else {
                    2.
                };
                page.blocks.push(Block { bounds, shape });
                let mut row = page.line(fonts, body, indent + gutter + gap, 0.);
                row.inline(value, Tone::Body)?;
                row.newline();
                page.height += 4.;
                continue;
            }
            let mut row = page.line(fonts, body, 0., 0.);
            row.inline(s, Tone::Body)?;
            row.newline();
            page.height += 3.;
        }
        page.height += 26.;
        Some(page)
    }

    fn panel(&mut self, top: f32, shape: Shape) {
        self.blocks.push(Block {
            bounds: Rect::new(0., top, self.key.0, self.height - top),
            shape,
        });
    }

    fn line<'a>(
        &'a mut self,
        fonts: &'a mut Fonts,
        base: TextStyle,
        left: f32,
        right: f32,
    ) -> Line<'a> {
        let left = left.min((self.key.0 - 1.).max(0.));
        let right = (self.key.0 - right).max(left + 1.);
        Line {
            page: self,
            fonts,
            base,
            left,
            right,
            x: left,
        }
    }
}
