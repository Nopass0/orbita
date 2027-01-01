//! File discovery is confined to the single immutable --input snapshot.
//! The pattern is compared in memory. It never names a VFS directory.
use super::{ACCESS_DENIED, BAD_HANDLE, Console, Document, Error, Memory, Reply, Result, Selected};

const FILE_NOT_FOUND: u32 = 2;
const INVALID_PARAMETER: u32 = 87;
const READONLY: u32 = 1;
const SEARCH_BASE: u64 = 0x3_0000;
const MAX_PATH: usize = 260;

// Search tokens, open document tokens and pipe handles are disjoint. Each
// search is exhausted by the first result. Never recycle a closed token.
#[derive(Default)]
pub(super) struct Searches {
    issued: u32,
    live: u64,
}

impl Document {
    pub(in crate::platform) fn search_token(handle: u64) -> bool {
        (SEARCH_BASE..SEARCH_BASE + u64::from(u64::BITS)).contains(&handle)
    }
}

impl Searches {
    fn active(&self, handle: u64) -> bool {
        Document::search_token(handle) && self.live & (1 << (handle - SEARCH_BASE)) != 0
    }
}

// WIN32_FILE_ATTRIBUTE_DATA is also the first 36 bytes of WIN32_FIND_DATAW
// on both ABIs. The snapshot has no filesystem times, aliases or reparse tag.
pub(super) fn metadata(source: &Selected) -> [u8; 36] {
    let mut data = [0; 36];
    let length = source.data.len() as u64;
    data[..4].copy_from_slice(&READONLY.to_le_bytes());
    data[28..32].copy_from_slice(&((length >> 32) as u32).to_le_bytes());
    data[32..].copy_from_slice(&(length as u32).to_le_bytes());
    data
}

// Match the literal, case-preserving root and basename used by CreateFileW.
// One row of prefix matches bounds the cost even for repeated *? sequences.
fn matches_mask(name: &str, mask: &[u16]) -> bool {
    let mask = match mask {
        [67, 58, 47 | 92, tail @ ..] => tail, // C:/ or C:\
        _ => mask,
    };
    matches_name(name, mask, core::convert::identity)
}

// Both profiles supply a zero-filled record with the metadata in place.
// WIN32_FIND_DATAA includes two trailing alignment bytes after the alias.
// A desktop leaf fits in 255 UTF-8 bytes, a selected input in 128.
pub(in crate::platform) fn find_record<'a>(
    record: &'a mut [u8; 592],
    name: &str,
    wide: bool,
) -> &'a [u8] {
    if wide {
        for (slot, unit) in record[44..564].chunks_exact_mut(2).zip(name.encode_utf16()) {
            slot.copy_from_slice(&unit.to_le_bytes());
        }
        record
    } else {
        record[44..44 + name.len()].copy_from_slice(name.as_bytes());
        &record[..320]
    }
}

// A reviewed document never resolves a directory or opens a search
// against the live desktop.
pub(in crate::platform) fn matches_name(
    name: &str,
    mut mask: &[u16],
    fold: impl Fn(u16) -> u16,
) -> bool {
    const STAR: u16 = b'*' as u16;
    const ANY: u16 = b'?' as u16;
    const DOT: u16 = b'.' as u16;
    if mask.is_empty() || mask.len() >= MAX_PATH {
        return false;
    }
    // A trailing .* also matches an absent extension, including *.*.
    if !name.contains('.') {
        if let Some(prefix) = mask.strip_suffix(&[DOT, STAR]) {
            mask = prefix;
        } else if mask.ends_with(&[STAR, DOT]) {
            mask = &mask[..mask.len() - 1];
        }
    }
    if mask == [STAR] {
        return true;
    }
    let chars = name.encode_utf16().map(fold);
    if !mask.iter().any(|u| matches!(*u, STAR | ANY)) {
        return chars.eq(mask.iter().copied());
    }
    let mut row = [false; MAX_PATH];
    row[0] = true;
    for (i, &unit) in mask.iter().enumerate() {
        row[i + 1] = row[i] && unit == STAR;
    }
    for ch in chars {
        let mut previous = row[0];
        row[0] = false;
        for (i, &unit) in mask.iter().enumerate() {
            let above = row[i + 1];
            row[i + 1] = if unit == STAR {
                row[i] || above
            } else {
                previous && (unit == ANY || unit == ch)
            };
            previous = above;
        }
    }
    row[mask.len()]
}

impl Console {
    pub(in crate::platform) fn attributes(
        &mut self,
        mem: &mut Memory,
        name: u64,
        extended: Option<(u32, u64)>,
        wide: bool,
    ) -> Result<Reply> {
        let invalid = if extended.is_some() {
            0
        } else {
            u64::from(u32::MAX)
        };
        if self.document.source.is_none() {
            self.last_error = ACCESS_DENIED;
            return Ok(Reply::Value(invalid));
        }
        if name == 0 || extended.is_some_and(|(level, out)| level != 0 || out == 0) {
            self.last_error = INVALID_PARAMETER;
            return Ok(Reply::Value(invalid));
        }
        self.document.check_name()?;
        let source = self.document.source.as_ref().ok_or(Error::Service)?;
        if !Document::matches(source, mem, name, wide)? {
            self.last_error = FILE_NOT_FOUND;
            return Ok(Reply::Value(invalid));
        }
        if let Some((_, out)) = extended {
            mem.write(out, &metadata(source))?;
            Ok(Reply::Value(1))
        } else {
            Ok(Reply::Value(u64::from(READONLY)))
        }
    }

    pub(in crate::platform) fn find_first(
        &mut self,
        mem: &mut Memory,
        name: u64,
        out: u64,
        extended: Option<(u32, u32, u64)>,
        wide: bool,
    ) -> Result<Reply> {
        if self.document.source.is_none() {
            return self.open_error(ACCESS_DENIED);
        }
        if name == 0 || out == 0 {
            return self.open_error(INVALID_PARAMETER);
        }
        if let Some((level, operation, sp)) = extended {
            // Standard or basic name data, FindExSearchNameMatch. There
            // are no short names. A large fetch still returns one entry.
            if level > 1
                || operation != 0
                || mem.stack_arg(sp, 4)? != 0
                || mem.stack_arg(sp, 5)? as u32 & !3 != 0
            {
                return self.open_error(INVALID_PARAMETER);
            }
        }
        self.document.check_name()?;
        let mut mask = [0u16; MAX_PATH];
        let mut len = 0;
        if wide {
            for unit in &mut mask {
                let at = name.checked_add(len as u64 * 2).ok_or(Error::Address)?;
                *unit = mem.number(at, 2)? as u16;
                if *unit == 0 {
                    break;
                }
                len += 1;
            }
        } else {
            let bytes = match mem.text(name, MAX_PATH, false) {
                Err(Error::Limit) => return self.open_error(206),
                data => data?,
            };
            let Ok(input) = core::str::from_utf8(bytes) else {
                return self.open_error(1113);
            };
            for (slot, unit) in mask.iter_mut().zip(input.encode_utf16()) {
                *slot = unit;
                len += 1;
            }
        }
        if len == MAX_PATH {
            return self.open_error(206); // ERROR_FILENAME_EXCED_RANGE
        }
        let source = self.document.source.as_ref().ok_or(Error::Service)?;
        if !matches_mask(&source.name, &mask[..len]) {
            return self.open_error(FILE_NOT_FOUND);
        }
        let index = self.document.searches.issued;
        if index == u64::BITS {
            return self.open_error(4); // ERROR_TOO_MANY_OPEN_FILES
        }
        let mut result = [0u8; 592];
        result[..36].copy_from_slice(&metadata(source));
        mem.write(out, find_record(&mut result, &source.name, wide))?;
        self.document.searches.live |= 1 << index;
        self.document.searches.issued += 1;
        Ok(Reply::Value(SEARCH_BASE + u64::from(index)))
    }

    pub(in crate::platform) fn find_next(&mut self, handle: u64) -> Result<Reply> {
        if !self.document.searches.active(handle) {
            return self.failure(BAD_HANDLE);
        }
        self.failure(18) // ERROR_NO_MORE_FILES
    }

    pub(in crate::platform) fn find_close(&mut self, handle: u64) -> Result<Reply> {
        if !self.document.searches.active(handle) {
            return self.failure(BAD_HANDLE);
        }
        self.document.searches.live &= !(1 << (handle - SEARCH_BASE));
        Ok(Reply::Value(1))
    }
}
