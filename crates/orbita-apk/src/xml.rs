//! Shared binary XML parser for Android manifest and layout resources.
use super::{Error, Error::Manifest as Bad, Result};
use alloc::{collections::BTreeMap, string::String, vec::Vec};

const NONE: u32 = u32::MAX;
const ANDROID: &str = "http://schemas.android.com/apk/res/android";

pub(super) fn short(b: &[u8], p: usize) -> Result<usize> {
    let v = b.get(p..p.checked_add(2).ok_or(Bad)?).ok_or(Bad)?;
    Ok(u16::from_le_bytes([v[0], v[1]]) as usize)
}
pub(super) fn word(b: &[u8], p: usize) -> Result<u32> {
    let v = b.get(p..p.checked_add(4).ok_or(Bad)?).ok_or(Bad)?;
    Ok(u32::from_le_bytes([v[0], v[1], v[2], v[3]]))
}
fn len8(b: &[u8], p: &mut usize) -> Result<usize> {
    let first = *b.get(*p).ok_or(Bad)? as usize;
    *p += 1;
    if first & 128 == 0 {
        return Ok(first);
    }
    let last = *b.get(*p).ok_or(Bad)? as usize;
    *p += 1;
    Ok(((first & 127) << 8) | last)
}

pub(super) fn decode(b: &[u8], utf8: bool) -> Result<String> {
    if utf8 {
        let mut p = 0;
        let units = len8(b, &mut p)?;
        let n = len8(b, &mut p)?;
        if n > 4096 {
            return Err(Error::Limit);
        }
        let s = core::str::from_utf8(b.get(p..p + n).ok_or(Bad)?).map_err(|_| Bad)?;
        if b.get(p + n) != Some(&0) || s.encode_utf16().count() != units {
            return Err(Bad);
        }
        Ok(String::from(s))
    } else {
        let n = short(b, 0)?;
        if n > 4096 {
            return Err(Error::Limit);
        }
        if short(b, 2 + n * 2)? != 0 {
            return Err(Bad);
        }
        char::decode_utf16(
            b[2..2 + n * 2]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&v| u16::from_le_bytes(v)),
        )
        .collect::<core::result::Result<String, _>>()
        .map_err(|_| Bad)
    }
}

pub(super) fn pool(chunk: &[u8], header: usize) -> Result<Vec<String>> {
    if header != 28 || word(chunk, 12)? != 0 {
        return Err(Bad);
    }
    let count = word(chunk, 8)? as usize;
    if count > 4096 {
        return Err(Error::Limit);
    }
    let utf8 = word(chunk, 16)? & 0x100 != 0;
    let start = word(chunk, 20)? as usize;
    if start < header + count * 4 || start > chunk.len() {
        return Err(Bad);
    }
    let mut strings = Vec::with_capacity(count);
    let mut bytes = 0;
    for i in 0..count {
        let offset = word(chunk, header + i * 4)? as usize;
        let s = decode(chunk[start..].get(offset..).ok_or(Bad)?, utf8)?;
        bytes += s.len();
        if bytes > 512 * 1024 {
            return Err(Error::Limit);
        }
        strings.push(s);
    }
    Ok(strings)
}

pub(super) fn visible(s: &str, n: usize) -> bool {
    !s.is_empty()
        && s.len() <= n
        && !s.chars().any(|ch| {
            ch.is_control() || matches!(ch,'\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

#[derive(Clone, Copy)]
pub(super) enum Value<'a> {
    String(&'a str),
    Integer(u32),
    Color(u32),
    Attribute(u32),
    Reference(u32),
    Dimension(u32),
    Float(u32),
    Unknown,
}
pub(super) struct Attrs<'a>(pub BTreeMap<&'a str, Value<'a>>);

impl<'a> Attrs<'a> {
    pub(super) fn text(&self, name: &str) -> Option<&'a str> {
        match self.0.get(name)? {
            Value::String(s) => Some(*s),
            _ => None,
        }
    }
    pub(super) fn number(&self, name: &str) -> Option<u32> {
        match self.0.get(name)? {
            Value::Integer(v) => Some(*v),
            Value::String(s) => s.parse().ok(),
            _ => None,
        }
    }
    pub(super) fn yes(&self, name: &str) -> bool {
        match self.0.get(name) {
            None => true,
            Some(Value::Integer(n)) => *n != 0,
            Some(Value::String("true" | "1")) => true,
            // An unresolved resource cannot grant a launch capability.
            _ => false,
        }
    }
    fn read<V: Visitor>(
        data: &[u8],
        strings: &'a [String],
        ids: &[u8],
        parent: &str,
        tag: &str,
    ) -> Result<Self> {
        let get = |n: u32| strings.get(n as usize).map(String::as_str).ok_or(Bad);
        let p = short(data, 8)?;
        let n = short(data, 12)?;
        if p < 20 || short(data, 10)? != 20 || n > 64 || p + n * 20 != data.len() {
            return Err(Bad);
        }
        let mut map = BTreeMap::new();
        let style = short(data, 18)?;
        let progress =
            V::LAYOUT_STYLE && matches!(tag, "ProgressBar" | "android.widget.ProgressBar");
        if progress && style > n {
            return Err(Bad);
        }
        for (at, a) in data[p..].as_chunks::<20>().0.iter().enumerate() {
            let ns = word(a, 0)?;
            let index = word(a, 4)?;
            let name = get(index)?;
            if !visible(name, 128) || short(a, 12)? != 8 || a[14] != 0 {
                return Err(Bad);
            }
            if !matches!(word(a, 8)?, NONE) {
                get(word(a, 8)?)?;
            }
            let raw = word(a, 16)?;
            let value = match a[15] {
                1 => Value::Reference(raw),
                2 if progress && name == "style" => Value::Attribute(raw),
                3 => Value::String(get(raw)?),
                4 => Value::Float(raw),
                5 => Value::Dimension(raw),
                0x10..=0x12 => Value::Integer(raw),
                0x1c..=0x1f => Value::Color(raw),
                _ => Value::Unknown,
            };
            let android = ns != NONE && get(ns)? == ANDROID;
            if progress && (name == "style" || style == at + 1) {
                // AAPT2 emits the special, unqualified style attribute with
                // a one-based index, outside the framework resource map.
                if name != "style"
                    || style != at + 1
                    || ns != NONE
                    || !matches!(a[15], 1 | 2)
                    || word(a, 8)? != NONE
                    || (index as usize) < ids.len() / 4
                    || map.insert(name, value).is_some()
                {
                    return Err(Bad);
                }
                continue;
            }
            if V::PLAIN_STRINGS {
                // FileProvider paths use unqualified, literal attributes.
                // No Android IDs, second raw spelling or namespace aliases.
                if ns != NONE
                    || a[15] != 3
                    || (word(a, 8)? != NONE && word(a, 8)? != raw)
                    || map.insert(name, value).is_some()
                {
                    return Err(Bad);
                }
                continue;
            }
            if let Some(required) = V::attributes(parent, tag) {
                // Numeric resource IDs and names must agree. Do not silently
                // discard custom attributes or permit unqualified handlers.
                let id = word(ids, (index as usize).checked_mul(4).ok_or(Bad)?)?;
                if !android || !required.contains(&(name, id)) || !V::accepts_type(name, a[15]) {
                    return Err(Bad);
                }
            }
            if (android && name != "package" || ns == NONE && name == "package")
                && map.insert(name, value).is_some()
            {
                return Err(Bad);
            }
        }
        Ok(Self(map))
    }
}

/// Receives only decoded and validated Android XML nodes. Layouts cannot
/// authorize Android permissions, and manifests cannot construct widgets.
pub(super) trait Visitor {
    const ANDROID_ATTRIBUTES: Option<&'static [(&'static str, u32)]> = None;
    const CHECK_MAP: bool = Self::ANDROID_ATTRIBUTES.is_some();
    const PLAIN_STRINGS: bool = false;
    const LAYOUT_STYLE: bool = false;
    fn attributes(_parent: &str, _tag: &str) -> Option<&'static [(&'static str, u32)]> {
        Self::ANDROID_ATTRIBUTES
    }
    fn accepts_type(_name: &str, _kind: u8) -> bool {
        true
    }
    fn enter(&mut self, parent: &str, tag: &str, attrs: Attrs<'_>, depth: usize) -> Result<()>;
    fn leave(&mut self, _tag: &str, _depth: usize) {}
}

pub(super) fn walk<V: Visitor>(data: &[u8], context: &mut V) -> Result<()> {
    if short(data, 0)? != 3 || short(data, 2)? != 8 || word(data, 4)? as usize != data.len() {
        return Err(Bad);
    }
    let mut remaining = &data[8..];
    let mut strings = Vec::new();
    let mut stack: Vec<u32> = Vec::new();
    let mut ns = Vec::new();
    let mut started = false;
    let mut ids = None;
    let mut chunks = 0;
    while !remaining.is_empty() {
        chunks += 1;
        if chunks > 4096 || stack.len() > 24 || ns.len() > 24 {
            return Err(Error::Limit);
        }
        let tag = short(remaining, 0)?;
        let header = short(remaining, 2)?;
        let size = word(remaining, 4)? as usize;
        if size % 4 != 0 || header < 8 || header > size || size > remaining.len() {
            return Err(Bad);
        }
        let (chunk, rest) = remaining.split_at(size);
        remaining = rest;
        let d = &chunk[header..];
        let get = |n: u32| strings.get(n as usize).map(String::as_str).ok_or(Bad);
        match tag {
            1 if chunks == 1 => strings = pool(chunk, header)?,
            0x0180 if header == 8 && !started => {
                if (V::PLAIN_STRINGS && !d.is_empty())
                    || ((V::CHECK_MAP || V::PLAIN_STRINGS)
                        && (ids.is_some() || d.len() / 4 > strings.len()))
                {
                    return Err(Bad);
                }
                ids = Some(d);
            }
            0x100 | 0x101 if !V::PLAIN_STRINGS && header == 16 && d.len() == 8 => {
                let pair = (word(d, 0)?, word(d, 4)?);
                if pair.0 != NONE {
                    get(pair.0)?;
                }
                get(pair.1)?;
                if tag == 0x100 {
                    ns.push(pair)
                } else if ns.pop() != Some(pair) {
                    return Err(Bad);
                }
            }
            0x102 if header == 16 && word(d, 0)? == NONE => {
                let key = word(d, 4)?;
                if stack.is_empty() && core::mem::replace(&mut started, true) {
                    return Err(Bad);
                }
                let parent = stack.last().map(|&n| get(n)).transpose()?.unwrap_or("");
                context.enter(
                    parent,
                    get(key)?,
                    Attrs::read::<V>(d, &strings, ids.unwrap_or_default(), parent, get(key)?)?,
                    stack.len(),
                )?;
                stack.push(key);
            }
            0x103 if header == 16 && d.len() == 8 && word(d, 0)? == NONE => {
                let key = word(d, 4)?;
                if stack.pop() != Some(key) {
                    return Err(Bad);
                }
                context.leave(get(key)?, stack.len());
            }
            _ => return Err(Bad),
        }
    }
    if !stack.is_empty() || !ns.is_empty() || !started {
        return Err(Bad);
    }
    Ok(())
}

#[cfg(test)]
mod strict_tests {
    use super::*;

    struct Strict;
    impl Visitor for Strict {
        const ANDROID_ATTRIBUTES: Option<&'static [(&'static str, u32)]> =
            Some(&[("title", 0x0101_01e1)]);
        fn enter(&mut self, _: &str, _: &str, _: Attrs<'_>, _: usize) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn menu_xml_rejects_custom_namespaces_and_conflicting_resource_maps() {
        let strings = ["title".into(), ANDROID.into(), "other".into()];
        let mut data = [0; 40];
        data[8] = 20;
        data[10] = 20;
        data[12] = 1;
        data[20] = 1;
        data[28..32].copy_from_slice(&u32::MAX.to_le_bytes());
        data[32] = 8;
        data[35] = 1;
        let title = 0x0101_01e1u32.to_le_bytes();
        assert!(Attrs::read::<Strict>(&data, &strings, &title, "", "").is_ok());
        assert!(Attrs::read::<Strict>(&data, &strings, &[], "", "").is_err());
        assert!(
            Attrs::read::<Strict>(&data, &strings, &0x0101_00d0u32.to_le_bytes(), "", "").is_err()
        );
        data[20] = 2;
        assert!(Attrs::read::<Strict>(&data, &strings, &title, "", "").is_err());
        data[20..24].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Attrs::read::<Strict>(&data, &strings, &title, "", "").is_err());
    }
}
