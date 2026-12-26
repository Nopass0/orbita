//! Parse only USB hardware IDs and class triples, independent of translated labels.
use super::{Devices, Error, Hint, Result, hints};

fn value<'s, T>(
    text: &'s str,
    prefix: &str,
    size: usize,
    parse: impl FnOnce(&str) -> Option<T>,
) -> Option<(T, &'s str)> {
    let s = text.strip_prefix(prefix)?;
    let digits = s.get(..size)?;
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some((parse(digits)?, &s[size..]))
}

fn id(line: &str) -> Option<(u16, u16)> {
    let hex = |s: &str| u16::from_str_radix(s, 16).ok();
    let (v, s) = value(line, "VID_", 4, hex)?;
    let (p, tail) = value(s, "&PID_", 4, hex)?;
    if !tail.is_empty() && !tail.starts_with(['\\', '&']) {
        return None;
    }
    Some((v, p))
}

fn class(line: &str) -> Option<(u8, u8, u8)> {
    let hex = |s: &str| u8::from_str_radix(s, 16).ok();
    let (c, line) = value(line, "CLASS_", 2, hex)?;
    let (s, line) = value(line, "&SUBCLASS_", 2, hex)?;
    let (p, tail) = value(line, "&PROT_", 2, hex)?;
    tail.is_empty().then_some((c, s, p))
}

pub(super) fn scan(data: &str) -> Result<Vec<Hint>> {
    let mut devices = Devices::new();
    let mut current = None;
    for line in data.lines() {
        if line.len() > 8192 {
            return Err(Error("Слишком длинная строка в PnPUtil."));
        }
        let line = line.trim();
        if line.is_empty() {
            current = None;
            continue;
        }
        let uppercase = line.to_ascii_uppercase();
        let Some((_, suffix)) = uppercase.split_once("USB\\") else {
            continue;
        };
        if suffix.starts_with("VID_") {
            current = id(suffix);
            continue;
        }
        if let (Some(key), Some((c, s, p))) = (current, class(suffix)) {
            devices.entry(key).or_default().observe(c, s, p);
        }
    }
    Ok(hints(devices))
}
