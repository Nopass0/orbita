//! Fixed records from the trusted QuickJS reactor. Everything the page
//! controls is read as bounded text and is never evaluated in the host.
use alloc::{format, string::String, vec::Vec};

const RECORD: usize = 176;
const FRAMES: usize = 8;
const LOCALS: usize = 16;

/// A synchronous JavaScript caller. No paths or URL secrets are copied.
pub struct CallSite {
    pub function: String,
    pub line: u32,
}

/// A top-frame parameter or local slot, with an inert preview.
pub struct Local {
    pub argument: bool,
    pub name: String,
    pub value: String,
}

/// Read-only debugger data held only while the owning call is paused.
#[derive(Default)]
pub struct Trace {
    pub frames: Vec<CallSite>,
    pub locals: Vec<Local>,
}

fn visible(c: char) -> char {
    if c.is_control()
        || matches!(c, '\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
    {
        '\u{fffd}'
    } else {
        c
    }
}

fn value(kind: u32, detail: u32, row: &[u8]) -> Option<String> {
    Some(match kind {
        1 => String::from("undefined"),
        2 => String::from("null"),
        3 => String::from("true"),
        4 => String::from("false"),
        5 => format!("{}", f64::from_le_bytes(row[8..16].try_into().ok()?)),
        6 => {
            let units = row[80..]
                .chunks_exact(2)
                .take(detail as usize)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]));
            let mut result = String::from("\"");
            for ch in char::decode_utf16(units) {
                match ch.unwrap_or(char::REPLACEMENT_CHARACTER) {
                    '"' => result.push_str("\\\""),
                    '\\' => result.push_str("\\\\"),
                    '\n' => result.push_str("\\n"),
                    '\r' => result.push_str("\\r"),
                    '\t' => result.push_str("\\t"),
                    c => result.push(visible(c)),
                }
            }
            if detail > 48 {
                result.push('…');
            }
            result.push('"');
            result
        }
        7 => String::from("Object"),
        8 => String::from("Symbol"),
        9 => String::from("BigInt"),
        10 => format!("String({detail})"),
        11 => String::from("…"),
        _ => return None,
    })
}

impl Trace {
    pub(super) fn read(data: &[u8], ptr: i32, count: i32) -> Option<Self> {
        let count = usize::try_from(count).ok()?;
        if count > FRAMES + LOCALS {
            return None;
        }
        let bytes = data.get(ptr as usize..)?.get(..count * RECORD)?;
        let mut trace = Self::default();
        for row in bytes.chunks_exact(RECORD) {
            let kind = u32::from_le_bytes(row[0..4].try_into().ok()?);
            let detail = u32::from_le_bytes(row[4..8].try_into().ok()?);
            let name = row[16..80].split(|c| *c == 0).next()?;
            let name = String::from_utf8_lossy(name).chars().map(visible).collect();
            if kind == 0 {
                if trace.frames.len() >= FRAMES || !trace.locals.is_empty() {
                    return None;
                }
                trace.frames.push(CallSite {
                    function: name,
                    line: detail,
                });
            } else {
                if trace.locals.len() >= LOCALS || trace.frames.is_empty() {
                    return None;
                }
                trace.locals.push(Local {
                    argument: kind & 256 != 0,
                    name,
                    value: value(kind & !256, detail, row)?,
                });
            }
        }
        Some(trace)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_records_reject_truncation_and_escape_control_characters() {
        let mut buffer = [0u8; 2 * RECORD];
        let local = &mut buffer[RECORD..];
        local[0] = 6;
        local[4] = 3;
        local[16..20].copy_from_slice(b"name");
        local[80..86].copy_from_slice(&[10, 0, 0x2e, 0x20, 65, 0]);
        let trace = Trace::read(&buffer, 0, 2).unwrap();
        assert_eq!(trace.locals[0].value, "\"\\n\u{fffd}A\"");
        assert!(Trace::read(&buffer, 1, 2).is_none());
        assert!(Trace::read(&buffer, -1, 1).is_none());
        assert!(Trace::read(&buffer, 0, i32::MAX).is_none());
        assert!(Trace::read(&buffer, RECORD as i32, 1).is_none());
    }
}
