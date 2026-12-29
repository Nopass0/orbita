//! AAPT's dense, unparented string-array bags. Each configuration owns
//! whole arrays, never a mixture of entries from different languages.
use super::*;

pub(super) fn read(
    offsets: &[u8],
    body: &[u8],
    type_id: u8,
    locale: Locale,
    keys: &[String],
    values: &[String],
    resources: &mut Resources,
) -> Result<()> {
    let (offsets, rest) = offsets.as_chunks::<4>();
    if !rest.is_empty() || offsets.len() > MAX_ENTRIES {
        return Err(Bad);
    }
    let mut cursor = 0;
    let mut names = BTreeSet::new();
    for (index, &offset) in offsets.iter().enumerate() {
        let offset = u32::from_le_bytes(offset);
        if offset == u32::MAX {
            continue;
        }
        // Only dense bags emitted in resource order. No overlap, padding
        // or fallback through another entry's map values.
        if offset as usize != cursor {
            return Err(Bad);
        }
        let entry = body.get(cursor..).ok_or(Bad)?;
        if short(entry, 0)? != 16 || !matches!(short(entry, 2)?, 1 | 3) || word(entry, 8)? != 0 {
            return Err(Bad);
        }
        let key = word(entry, 4)?;
        let name = keys.get(key as usize).ok_or(Bad)?;
        if !xml::visible(name, 128) || !names.insert(name) {
            return Err(Bad);
        }
        let count = word(entry, 12)? as usize;
        if count > MAX_ARRAY_ITEMS {
            return Err(Error::Limit);
        }
        let size = 16 + 12 * count;
        let maps = entry.get(16..size).ok_or(Bad)?;
        let id = 0x7f00_0000 | (u32::from(type_id) << 16) | index as u32;
        let texts = maps.chunks_exact(12).enumerate().map(|(i, item)| {
            if word(item, 0)? != 0x0100_0001 + i as u32
                || short(item, 4)? != 8
                || item[6] != 0
                || item[7] != 3
            {
                return Err(Bad);
            }
            values
                .get(word(item, 8)? as usize)
                .map(String::as_str)
                .ok_or(Bad)
        });
        if locale == Locale::default() {
            let base = texts
                .map(|text| resources.literal(text?))
                .collect::<Result<Vec<_>>>()?;
            if resources.arrays.insert(id, (key, base)).is_some() {
                return Err(Bad);
            }
        } else {
            let (original, slots) = resources.arrays.get(&id).ok_or(Bad)?;
            if *original != key || slots.len() != count {
                return Err(Bad);
            }
            for (&slot, text) in slots.iter().zip(texts) {
                resources.translations.insert(locale, slot, text?)?;
            }
        }
        cursor += size;
    }
    if cursor != body.len() {
        return Err(Bad);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
