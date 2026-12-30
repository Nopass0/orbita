//! Resolve only the two manifest-selected resource IDs. Do not materialize
//! the whole string table, inflate layouts or follow references in a preview.
use super::*;
use crate::Info;

pub(super) struct Strings<'a> {
    offsets: &'a [u8],
    values: &'a [u8],
    utf8: bool,
}

impl<'a> Strings<'a> {
    pub(super) fn take(rest: &mut &'a [u8]) -> Result<Self> {
        let chunk = take(rest, 1)?;
        let b = chunk.bytes;
        if chunk.header != 28 || word(b, 12)? != 0 || word(b, 24)? != 0 {
            return Err(Bad);
        }
        let count = word(b, 8)? as usize;
        let start = word(b, 20)? as usize;
        if count > 262_144 || start < 28 + 4 * count || start > b.len() {
            return Err(Bad);
        }
        Ok(Self {
            offsets: &b[28..28 + 4 * count],
            values: &b[start..],
            utf8: word(b, 16)? & 0x100 != 0,
        })
    }

    pub(super) fn read(&self, i: usize) -> Result<String> {
        let at = word(self.offsets, i.checked_mul(4).ok_or(Bad)?)? as usize;
        let raw = self.values.get(at..).ok_or(Bad)?;
        // Restrict each materialized string to a short path or caption.
        xml::decode(&raw[..raw.len().min(516)], self.utf8)
    }
}

pub(super) fn entry_offset(
    offsets: &[u8],
    flags: u8,
    count: usize,
    slot: usize,
) -> Result<Option<usize>> {
    if count > 65_536 || slot > 65_535 {
        return Err(Bad);
    }
    match flags {
        0 if offsets.len() == count * 4 && slot < count => {
            let n = word(offsets, 4 * slot)?;
            Ok((n != u32::MAX).then_some(n as usize))
        }
        // AAPT2 sparse map. Slots are unique and strictly increasing.
        1 if offsets.len() == count * 4 => {
            let mut last = None;
            let mut at = None;
            for pair in offsets.as_chunks::<4>().0 {
                let index = short(pair, 0)?;
                if last.is_some_and(|old| old >= index) {
                    return Err(Bad);
                }
                last = Some(index);
                if index == slot {
                    at = Some(short(pair, 2)? * 4);
                }
            }
            Ok(at)
        }
        2 if offsets.len() == (count * 2).next_multiple_of(4) && slot < count => {
            let n = short(offsets, 2 * slot)?;
            Ok((n != 65535).then_some(n * 4))
        }
        _ => Err(Bad),
    }
}

fn string_id(chunk: &Chunk<'_>, slot: usize, keys: usize) -> Result<Option<(usize, usize)>> {
    let b = chunk.bytes;
    let count = word(b, 12)? as usize;
    let start = word(b, 16)? as usize;
    let offsets = b.get(chunk.header..start).ok_or(Bad)?;
    let Some(at) = entry_offset(offsets, b[9], count, slot)? else {
        return Ok(None);
    };
    let e = b[start..].get(at..).and_then(|v| v.get(..16)).ok_or(Bad)?;
    let key = word(e, 4)? as usize;
    if at % 4 != 0 || key >= keys || short(e, 0)? != 8 || short(e, 2)? & !6 != 0 {
        return Err(Bad);
    }
    if short(e, 8)? != 8 || e[10] != 0 || e[11] != 3 {
        return Ok(None);
    }
    Ok(Some((key, word(e, 12)? as usize)))
}

#[derive(Default)]
struct Choice {
    key: Option<usize>,
    selected: Option<(u16, String)>,
}

impl Choice {
    fn select(&mut self, key: usize, distance: u16, text: String) -> Result<()> {
        if self.key.replace(key).is_some_and(|old| old != key) {
            return Err(Bad);
        }
        if self.selected.as_ref().is_none_or(|(d, _)| distance < *d) {
            self.selected = Some((distance, text));
        }
        Ok(())
    }
}

pub(crate) fn resolve(
    index: &orbita_zip::Index<'_>,
    info: &mut Info,
    label: Option<u32>,
) -> Result<()> {
    let data = index.android_resources()?.ok_or(Bad)?;
    let mut bytes = data.as_ref();
    let root = take(&mut bytes, 2)?;
    if !bytes.is_empty() || root.header != 12 || word(root.bytes, 8)? != 1 {
        return Err(Bad);
    }
    let mut rest = &root.bytes[12..];
    let values = Strings::take(&mut rest)?;
    let pkg = take(&mut rest, 0x200)?;
    let raw = pkg.bytes;
    if !rest.is_empty()
        || pkg.header != 288
        || word(raw, 8)? != 0x7f
        || word(raw, 284)? != 0
        || word(raw, 268)? != 288
    {
        return Err(Bad);
    }
    let name = raw[12..268]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&v| u16::from_le_bytes(v))
        .take_while(|&v| v != 0);
    if !name.eq(info.id.encode_utf16()) {
        return Err(Bad);
    }
    let mut rest = &raw[288..];
    let types = Strings::take(&mut rest)?;
    if word(raw, 276)? as usize != raw.len() - rest.len() {
        return Err(Bad);
    }
    let keys = Strings::take(&mut rest)?.offsets.len() / 4;
    let mut title = Choice::default();
    let mut raster = Choice::default();
    let mut seen = [false; 256];
    let mut budget = 4096usize;
    while !rest.is_empty() {
        let spec = take(&mut rest, 0x202)?;
        if spec.header != 16 {
            return Err(Bad);
        }
        let id = spec.bytes[8];
        let count = word(spec.bytes, 12)? as usize;
        if id == 0
            || core::mem::replace(&mut seen[usize::from(id)], true)
            || count > 65_536
            || spec.bytes.len() != 16 + count * 4
        {
            return Err(Bad);
        }
        let kind = types.read(usize::from(id - 1))?;
        let caption = kind == "string";
        let wanted = match kind.as_str() {
            "string" => label,
            "mipmap" | "drawable" => info.icon,
            _ => None,
        };
        let slot = wanted
            .filter(|&v| (v >> 16) == (0x7f00 | u32::from(id)))
            .map(|v| (v & 0xffff) as usize)
            .filter(|&v| v < count);
        while rest.starts_with(&0x201u16.to_le_bytes()) {
            budget = budget.checked_sub(1).ok_or(Error::Limit)?;
            let variant = take(&mut rest, 0x201)?;
            let b = variant.bytes;
            let h = variant.header;
            if !(48..=128).contains(&h) || b[8] != id || word(b, 20)? as usize != h - 20 {
                return Err(Bad);
            }
            let Some(slot) = slot else { continue };
            let config = &b[24..h];
            if config
                .iter()
                .enumerate()
                .any(|(i, &c)| c != 0 && (caption || !matches!(i, 10 | 11 | 20 | 21)))
                || short(config, 20)? > 37
            {
                continue;
            }
            let Some((key, idx)) = string_id(&variant, slot, keys)? else {
                continue;
            };
            let value = values.read(idx)?;
            if caption {
                if xml::visible(&value, 96) {
                    title.select(key, 0, value)?;
                }
            } else if icon::path(&value, &kind, ".png") {
                let density = short(config, 10)? as u16;
                let rank = match density {
                    65534 => continue,
                    0 | 65535 => 160,
                    v => v.abs_diff(320),
                };
                raster.select(key, rank, value)?;
            }
        }
    }
    if let Some((_, value)) = title.selected {
        info.label = value;
    }
    if let Some((_, path)) = raster.selected
        && let Some(png) = index.metadata(&path)?
        && png.len() <= 160 * 1024
        && png.starts_with(b"\x89PNG\r\n\x1a\n")
    {
        info.preview_png = Some(png);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offset_forms_are_bounded_and_sparse_slots_are_strictly_ordered() {
        assert_eq!(entry_offset(&[8, 0, 0, 0], 0, 1, 0), Ok(Some(8)));
        assert_eq!(entry_offset(&[255; 4], 0, 1, 0), Ok(None));
        assert_eq!(entry_offset(&[2, 0, 0, 0], 2, 1, 0), Ok(Some(8)));
        assert_eq!(entry_offset(&[255; 4], 2, 1, 0), Ok(None));
        let sparse = [2, 0, 3, 0, 4, 0, 5, 0];
        assert_eq!(entry_offset(&sparse, 1, 2, 2), Ok(Some(12)));
        assert_eq!(entry_offset(&sparse, 1, 2, 4), Ok(Some(20)));
        assert_eq!(entry_offset(&sparse, 1, 2, 3), Ok(None));
        for i in [1, 2] {
            let mut bad = sparse;
            bad[4] = i;
            assert!(entry_offset(&bad, 1, 2, 2).is_err());
        }
        for flag in 0..=3 {
            assert!(entry_offset(&sparse, flag, usize::MAX, 0).is_err());
            assert!(entry_offset(&sparse[..7], flag, 2, 0).is_err());
        }
    }

    #[test]
    fn indexed_strings_check_range_terminator_and_decoder_limit() {
        let mut table = Strings {
            offsets: &[1, 0, 0, 0],
            values: &[0, 2, 2, b'o', b'k', 0],
            utf8: true,
        };
        assert_eq!(table.read(0).unwrap(), "ok");
        assert!(table.read(1).is_err());
        assert!(table.read(usize::MAX).is_err());
        table.values = &table.values[..5];
        assert!(table.read(0).is_err());
        table.offsets = &[255; 4];
        assert!(table.read(0).is_err());
    }
}
