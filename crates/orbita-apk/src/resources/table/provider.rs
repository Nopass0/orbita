//! Resolve a literal manifest XML reference in the same signed package.
//! A qualifier for *another* entry does not shadow this one. Never pick
//! a fallback when this ID itself has a configuration-specific override.
use super::*;

use super::preview::{Strings, entry_offset};

// The optional string and XML path use the same verified table bytes and
// one structural traversal. No locale or alias resolution is implied.
pub(crate) fn provider_values(
    mut bytes: &[u8],
    package: &str,
    resource: u32,
    marker: Option<(u32, &str)>,
) -> Result<(String, Option<(u32, String)>)> {
    let kind = ((resource >> 16) & 0xff) as usize;
    let slot = (resource & 0xffff) as usize;
    let root = take(&mut bytes, 2)?;
    if !bytes.is_empty()
        || resource >> 24 != 0x7f
        || kind == 0
        || root.header != 12
        || word(root.bytes, 8)? != 1
    {
        return Err(Bad);
    }
    let mut data = &root.bytes[12..];
    let values = Strings::take(&mut data)?;
    let pkg = take(&mut data, 0x200)?;
    let raw = pkg.bytes;
    if !data.is_empty()
        || pkg.header != 288
        || word(raw, 8)? != 0x7f
        || word(raw, 268)? != 288
        || word(raw, 284)? != 0
    {
        return Err(Bad);
    }
    let name = raw[12..268]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&v| u16::from_le_bytes(v));
    if package.encode_utf16().count() >= 128
        || !name.eq(package
            .encode_utf16()
            .chain(core::iter::repeat(0))
            .take(128))
    {
        return Err(Bad);
    }
    let mut rest = &raw[288..];
    let types = Strings::take(&mut rest)?;
    if types.read(kind - 1)? != "xml" || word(raw, 276)? as usize != raw.len() - rest.len() {
        return Err(Bad);
    }
    let text_kind = if let Some((id, key)) = marker {
        let index = ((id >> 16) & 0xff) as usize;
        if id >> 24 != 0x7f
            || index == 0
            || index == kind
            || key.len() > 96
            || !crate::segment(key)
            || types.read(index - 1)? != "string"
        {
            return Err(Bad);
        }
        Some((index, (id & 0xffff) as usize))
    } else {
        None
    };
    let keys = Strings::take(&mut rest)?;
    let mut text = None;
    let mut found = None;
    let mut seen = [false; 256];
    let mut blocks = 0;
    while !rest.is_empty() {
        let spec = take(&mut rest, 0x202)?;
        if spec.header != 16 {
            return Err(Bad);
        }
        let id = spec.bytes[8] as usize;
        let count = word(spec.bytes, 12)? as usize;
        if id == 0
            || core::mem::replace(&mut seen[id], true)
            || count > 65_536
            || spec.bytes.len() != 16 + count * 4
        {
            return Err(Bad);
        }
        loop {
            blocks += 1;
            if blocks > 4096 {
                return Err(Error::Limit);
            }
            let chunk = take(&mut rest, 0x201)?;
            let raw = chunk.bytes;
            let h = chunk.header;
            if h < 24 || raw[8] as usize != id || word(raw, 20)? as usize != h - 20 {
                return Err(Bad);
            }
            if id == kind || text_kind.is_some_and(|(index, _)| id == index) {
                let slot = if id == kind {
                    slot
                } else {
                    text_kind.ok_or(Bad)?.1
                };
                let result = if id == kind { &mut found } else { &mut text };
                let start = word(raw, 16)? as usize;
                let n = word(raw, 12)? as usize;
                let offsets = raw.get(h..start).ok_or(Bad)?;
                if slot >= count
                    || short(raw, 10)? != 0
                    || n > count
                    || (raw[9] != 1 && n != count)
                    || (raw[9] == 1 && n > 0 && short(offsets, (n - 1) * 4)? >= count)
                {
                    return Err(Bad);
                }
                if let Some(offset) = entry_offset(offsets, raw[9], n, slot)? {
                    if result.is_some() || offset % 4 != 0 || raw[24..h].iter().any(|&b| b != 0) {
                        return Err(Bad);
                    }
                    let entry = raw[start..].get(offset..).ok_or(Bad)?;
                    // Simple entry, optional PUBLIC flag, literal TYPE_STRING.
                    if !matches!(word(entry, 0)?, 8 | 0x0002_0008) || word(entry, 8)? != 0x0300_0008
                    {
                        return Err(Bad);
                    }
                    let key = keys.read(word(entry, 4)? as usize)?;
                    let value = values.read(word(entry, 12)? as usize)?;
                    if key.len() > 96 || !crate::segment(&key) {
                        return Err(Bad);
                    }
                    if id == kind {
                        if !xml_path(&value, &key, "xml") {
                            return Err(Bad);
                        }
                    } else if key != marker.ok_or(Bad)?.1 || !crate::xml::visible(&value, 256) {
                        return Err(Bad);
                    }
                    *result = Some(value);
                }
            }
            if !rest.starts_with(&0x201u16.to_le_bytes()) {
                break;
            }
        }
    }
    let resolved = if let Some((id, _)) = marker {
        Some((id, text.ok_or(Bad)?))
    } else {
        None
    };
    Ok((found.ok_or(Bad)?, resolved))
}
