//! Android binary XML. Only explicit Android attributes and a MAIN/LAUNCHER
//! pair nested under the same activity and intent-filter select an entry.
use super::{Error, Error::Manifest as Bad, Info, Result, segment};
use alloc::{collections::BTreeMap, format, string::String, vec::Vec};

const NONE: u32 = u32::MAX;
const ANDROID: &str = "http://schemas.android.com/apk/res/android";

fn short(b: &[u8], p: usize) -> Result<usize> {
    let v = b.get(p..p + 2).ok_or(Bad)?;
    Ok(u16::from_le_bytes([v[0], v[1]]) as usize)
}
fn word(b: &[u8], p: usize) -> Result<u32> {
    let v = b.get(p..p + 4).ok_or(Bad)?;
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

fn decode(b: &[u8], utf8: bool) -> Result<String> {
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
                .chunks_exact(2)
                .map(|v| u16::from_le_bytes([v[0], v[1]])),
        )
        .collect::<core::result::Result<String, _>>()
        .map_err(|_| Bad)
    }
}

fn pool(chunk: &[u8], header: usize) -> Result<Vec<String>> {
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

fn visible(s: &str, n: usize) -> bool {
    !s.is_empty()
        && s.len() <= n
        && !s.chars().any(|ch| {
            ch.is_control() || matches!(ch,'\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

#[derive(Clone, Copy)]
enum Value<'a> {
    String(&'a str),
    Integer(u32),
    Unknown,
}
struct Attrs<'a>(BTreeMap<&'a str, Value<'a>>);

impl<'a> Attrs<'a> {
    fn text(&self, name: &str) -> Option<&'a str> {
        match self.0.get(name)? {
            Value::String(s) => Some(*s),
            _ => None,
        }
    }
    fn number(&self, name: &str) -> Option<u32> {
        match self.0.get(name)? {
            Value::Integer(v) => Some(*v),
            Value::String(s) => s.parse().ok(),
            _ => None,
        }
    }
    fn yes(&self, name: &str) -> bool {
        match self.0.get(name) {
            None => true,
            Some(Value::Integer(n)) => *n != 0,
            Some(Value::String("true" | "1")) => true,
            // An unresolved resource cannot grant a launch capability.
            _ => false,
        }
    }
    fn read(data: &[u8], strings: &'a [String]) -> Result<Self> {
        let get = |n: u32| strings.get(n as usize).map(String::as_str).ok_or(Bad);
        let p = short(data, 8)?;
        let n = short(data, 12)?;
        if p < 20 || short(data, 10)? != 20 || n > 64 || p + n * 20 != data.len() {
            return Err(Bad);
        }
        let mut map = BTreeMap::new();
        for a in data[p..].chunks_exact(20) {
            let ns = word(a, 0)?;
            let name = get(word(a, 4)?)?;
            if !visible(name, 128) || short(a, 12)? != 8 || a[14] != 0 {
                return Err(Bad);
            }
            if !matches!(word(a, 8)?, NONE) {
                get(word(a, 8)?)?;
            }
            let raw = word(a, 16)?;
            let value = match a[15] {
                3 => Value::String(get(raw)?),
                0x10..=0x12 => Value::Integer(raw),
                _ => Value::Unknown,
            };
            let android = ns != NONE && get(ns)? == ANDROID;
            if (android && name != "package" || ns == NONE && name == "package")
                && map.insert(name, value).is_some()
            {
                return Err(Bad);
            }
        }
        Ok(Self(map))
    }
}

#[derive(Default)]
struct Context {
    info: Info,
    manifest: bool,
    application: bool,
    disabled: bool,
    activity: Option<String>,
    main: bool,
    launcher: bool,
}

impl Context {
    fn enter(&mut self, parent: &str, tag: &str, attrs: Attrs<'_>, depth: usize) -> Result<()> {
        let info = &mut self.info;
        match (depth, parent, tag) {
            (0, "", "manifest") if !self.manifest => {
                self.manifest = true;
                let id = attrs.text("package").ok_or(Bad)?;
                if id.len() > 220 || !id.contains('.') || !id.split('.').all(segment) {
                    return Err(Bad);
                }
                info.id = String::from(id);
                info.version_code = attrs.number("versionCode").unwrap_or(0);
                info.version = attrs
                    .text("versionName")
                    .filter(|v| visible(v, 80))
                    .map_or_else(|| format!("{}", info.version_code), String::from);
            }
            (0, _, _) | (_, _, "manifest") => return Err(Bad),
            (1, "manifest", "uses-sdk") => {
                info.min_sdk = attrs.number("minSdkVersion");
                info.target_sdk = attrs.number("targetSdkVersion");
            }
            (
                1,
                "manifest",
                "uses-permission" | "uses-permission-sdk-23" | "uses-permission-sdk-m",
            ) => {
                let name = attrs.text("name").filter(|v| visible(v, 220)).ok_or(Bad)?;
                if info.permissions.len() >= 256 {
                    return Err(Error::Limit);
                }
                if !info.permissions.iter().any(|p| p == name) {
                    info.permissions.push(String::from(name));
                }
            }
            (1, "manifest", "application") if !self.application => {
                self.application = true;
                self.disabled = !attrs.yes("enabled");
                info.label = String::from(
                    attrs
                        .text("label")
                        .filter(|s| visible(s, 96))
                        .unwrap_or(&info.id),
                );
                info.custom_application = attrs.0.contains_key("name")
                    && attrs.text("name") != Some("android.app.Application");
            }
            (_, _, "application") => return Err(Bad),
            (2, "application", "activity") => {
                self.activity = None;
                if self.disabled || !attrs.yes("enabled") || !attrs.yes("exported") {
                    return Ok(());
                }
                let name = attrs.text("name").filter(|n| visible(n, 192)).ok_or(Bad)?;
                self.activity = Some(if name.starts_with('.') {
                    format!("{}{name}", info.id)
                } else if !name.contains('.') {
                    format!("{}.{name}", info.id)
                } else {
                    String::from(name)
                });
            }
            (3, "activity", "intent-filter") => {
                self.main = false;
                self.launcher = false;
            }
            (4, "intent-filter", "action") => {
                self.main |= attrs.text("name") == Some("android.intent.action.MAIN")
            }
            (4, "intent-filter", "category") => {
                self.launcher |= attrs.text("name") == Some("android.intent.category.LAUNCHER")
            }
            _ => {}
        }
        Ok(())
    }

    fn leave(&mut self, tag: &str, depth: usize) {
        if depth == 3
            && tag == "intent-filter"
            && self.main
            && self.launcher
            && self.info.launcher.is_none()
        {
            self.info.launcher = self.activity.clone();
        }
        if depth == 2 && tag == "activity" {
            self.activity = None
        }
    }
}

pub(super) fn read(data: &[u8]) -> Result<Info> {
    if short(data, 0)? != 3 || short(data, 2)? != 8 || word(data, 4)? as usize != data.len() {
        return Err(Bad);
    }
    let mut remaining = &data[8..];
    let mut strings = Vec::new();
    let mut stack: Vec<u32> = Vec::new();
    let mut ns = Vec::new();
    let mut context = Context::default();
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
            0x0180 if header == 8 && !context.manifest => {}
            0x100 | 0x101 if header == 16 && d.len() == 8 => {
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
                let parent = stack.last().map(|&n| get(n)).transpose()?.unwrap_or("");
                context.enter(parent, get(key)?, Attrs::read(d, &strings)?, stack.len())?;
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
    if !stack.is_empty() || !ns.is_empty() || !context.application {
        return Err(Bad);
    }
    Ok(context.info)
}
