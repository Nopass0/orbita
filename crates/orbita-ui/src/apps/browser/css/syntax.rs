//! Small linear scans used by selectors, media conditions and CSS values.
//! Only ASCII punctuation is sliced, preserving UTF-8 boundaries.

use alloc::{borrow::Cow, string::String};

/// A hexadecimal escape owns one following CSS whitespace character.
/// Treat CRLF as one character whether scanning or decoding a name.
pub(super) fn hex_escape(tail: &[u8]) -> Option<(usize, usize)> {
    let digits = tail
        .iter()
        .take(6)
        .take_while(|c| c.is_ascii_hexdigit())
        .count();
    if digits == 0 {
        return None;
    }
    let extra = match &tail[digits..] {
        [b'\r', b'\n', ..] => 2,
        [b' ' | b'\t' | b'\r' | b'\n' | 0x0c, ..] => 1,
        _ => 0,
    };
    Some((digits, digits + extra))
}

/// Prefix before the first requested delimiter at depth zero.
pub(super) fn boundary(input: &str, delimiter: impl Fn(u8) -> bool) -> usize {
    let mut depth = 0u32;
    let mut quote = None;
    let mut escaped_until = 0;
    for (i, c) in input.bytes().enumerate() {
        if i < escaped_until {
            continue;
        }
        if c == b'\\' {
            escaped_until =
                i + 1 + hex_escape(&input.as_bytes()[i + 1..]).map_or(1, |(_, span)| span);
            continue;
        }
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            continue;
        }
        if depth == 0 && delimiter(c) {
            return i;
        }
        match c {
            b'\'' | b'"' => quote = Some(c),
            b'(' | b'[' | b'{' => depth = depth.saturating_add(1),
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    input.len()
}

pub(super) fn split(input: &str, delimiter: u8) -> impl Iterator<Item = &str> {
    let mut input = input.trim();
    core::iter::from_fn(move || {
        if input.is_empty() {
            return None;
        }
        let end = boundary(input, |b| {
            b == delimiter || delimiter == b' ' && b.is_ascii_whitespace()
        });
        let term = input[..end].trim();
        input = input.get(end + 1..).unwrap_or("").trim_start();
        Some(term)
    })
}

pub(super) fn arg<'a>(term: &'a str, name: &str) -> Option<&'a str> {
    Some(
        term.strip_prefix(name)?
            .strip_prefix('(')?
            .strip_suffix(')')?
            .trim(),
    )
}

pub(super) fn unquote(s: &str) -> &str {
    if let Some(q @ ('\'' | '"')) = s.chars().next() {
        s[1..].strip_suffix(q).unwrap_or(s)
    } else {
        s
    }
}

pub(super) fn uncomment(input: &str) -> Cow<'_, str> {
    if !input.contains("/*") {
        return Cow::Borrowed(input);
    }
    let mut out = String::with_capacity(input.len());
    let mut quote = None;
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            out.push(c);
            if let Some(next) = chars.next() {
                out.push(next);
            }
            continue;
        }
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
        } else if matches!(c, '"' | '\'') {
            quote = Some(c);
        } else if c == '/' && chars.peek() == Some(&'*') {
            chars.next();
            while let Some(c) = chars.next() {
                if c == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    break;
                }
            }
            continue;
        }
        out.push(c);
    }
    Cow::Owned(out)
}

pub(super) fn words(value: &str) -> impl Iterator<Item = &str> {
    split(value, b' ')
}

/// Preserve statement order, including declarations following nested rules.
/// Quoted punctuation, escaped names and data URLs do not end a statement.
#[derive(Debug, PartialEq)]
pub(super) enum Section<'a> {
    Rule(&'a str, &'a str),
    Statement(&'a str),
    Declarations(&'a str),
}

pub(super) fn sections(input: &str) -> impl Iterator<Item = Section<'_>> {
    let mut s = input.trim();
    core::iter::from_fn(move || {
        if s.is_empty() {
            return None;
        }
        let original = s;
        loop {
            let at = boundary(s, |c| matches!(c, b'{' | b';'));
            let title = s[..at].trim();
            let separator = s.as_bytes().get(at);
            if separator == Some(&b'{') || title.starts_with('@') {
                if original.len() != s.len() {
                    return Some(Section::Declarations(&original[..original.len() - s.len()]));
                }
                s = s.get(at + 1..).unwrap_or("");
                if separator == Some(&b'{') {
                    let end = boundary(s, |c| c == b'}');
                    let body = s[..end].trim();
                    s = s.get(end + 1..).unwrap_or("").trim_start();
                    return Some(Section::Rule(title, body));
                }
                s = s.trim_start();
                return Some(Section::Statement(title));
            }
            s = s.get(at + 1..).unwrap_or("").trim_start();
            if s.is_empty() {
                return Some(Section::Declarations(original));
            }
        }
    })
}

pub(super) fn pairs(input: &str) -> impl Iterator<Item = (&str, &str)> {
    sections(input).filter_map(|section| match section {
        Section::Rule(title, body) => Some((title, body)),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;
    #[test]
    fn declarations_surrounding_nested_rules_and_layer_statements_stay_in_place() {
        let input =
            "@layer x,y; color:red; opacity:1; &:hover{--a:'{'}b:c;@media screen{d:e} color:blue";
        let parts: Vec<_> = sections(input).collect();
        assert_eq!(
            parts,
            [
                Section::Statement("@layer x,y"),
                Section::Declarations("color:red; opacity:1; "),
                Section::Rule("&:hover", "--a:'{'"),
                Section::Declarations("b:c;"),
                Section::Rule("@media screen", "d:e"),
                Section::Declarations("color:blue"),
            ]
        );
    }

    #[test]
    fn grouping_survives_data_strings_gradients_and_nested_rules() {
        let sheet = uncomment(
            "/* } */@charset 'utf-8';@media (min-width: 300px) { p { color:blue } } .b{content:'a; /* x */';color:red}",
        );
        let chunks: Vec<_> = pairs(&sheet).collect();
        assert_eq!(chunks[0].1, "p { color:blue }");
        assert_eq!(chunks[1].1, "content:'a; /* x */';color:red");
        assert_eq!(split(chunks[1].1, b';').count(), 2);
        assert_eq!(words("2px 3px rgb(11 22 33 / .2)").count(), 3);
        assert_eq!(split("p:is(.a, .b),body", b',').count(), 2);
    }
}
