//! Android ResTable (resources.arsc), one 0x7f package with dense
//! type tables and optional translations. Sizes and offsets are relative to their chunk.
use super::*;
mod arrays;
mod icon;
pub(in crate::resources) mod preview;
#[cfg(feature = "stream-launch")]
pub(crate) mod provider;
mod styles;
use locale::{Locale, MAX_VARIANTS};
use xml::{pool, short, word};

#[derive(Default)]
pub(super) struct Table {
    pub res: Resources,
    pub ids: BTreeSet<u32>,
    pub paths: BTreeMap<(u32, Qualifiers), String>,
    pub menus: BTreeMap<u32, String>,
    pub icons: icon::Candidates,
}

struct Chunk<'a> {
    bytes: &'a [u8],
    header: usize,
}
fn take<'a>(rest: &mut &'a [u8], expected: usize) -> Result<Chunk<'a>> {
    let header = short(rest, 2)?;
    let size = word(rest, 4)? as usize;
    if short(rest, 0)? != expected
        || size % 4 != 0
        || header < 8
        || header > size
        || size > rest.len()
    {
        return Err(Bad);
    }
    let (bytes, tail) = rest.split_at(size);
    *rest = tail;
    Ok(Chunk { bytes, header })
}

fn strings(rest: &mut &[u8]) -> Result<Vec<String>> {
    let chunk = take(rest, 1)?;
    pool(chunk.bytes, chunk.header)
}

pub(super) fn read(mut bytes: &[u8], package: &str, icon_id: Option<u32>) -> Result<Table> {
    let root = take(&mut bytes, 2)?;
    if !bytes.is_empty() || root.header != 12 {
        return Err(Bad);
    }
    let count = word(root.bytes, 8)?;
    let mut data = &root.bytes[12..];
    let values = strings(&mut data)?;
    if count == 0 && data.is_empty() {
        return Ok(Table::default());
    }
    let pkg = take(&mut data, 0x200)?;
    let raw = pkg.bytes;
    if count != 1
        || !data.is_empty()
        || pkg.header != 288
        || word(raw, 8)? != 0x7f
        || word(raw, 284)? != 0
    {
        return Err(Bad);
    }
    let name = raw[12..268]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&b| u16::from_le_bytes(b))
        .take_while(|&c| c != 0);
    if !name.eq(package.encode_utf16()) || word(raw, 268)? as usize != pkg.header {
        return Err(Bad);
    }
    let mut rest = &raw[pkg.header..];
    let types = strings(&mut rest)?;
    if types.len() > MAX_ENTRIES || word(raw, 276)? as usize != raw.len() - rest.len() {
        return Err(Bad);
    }
    let keys = strings(&mut rest)?;
    if keys.len() > MAX_ENTRIES {
        return Err(Error::Limit);
    }
    let has_menu = types.iter().any(|kind| kind == "menu");
    let mut table = Table::default();
    let mut seen = BTreeSet::new();
    let mut total = 0;
    while !rest.is_empty() {
        let spec = take(&mut rest, 0x202)?;
        if spec.header != 16 {
            return Err(Bad);
        }
        let id = spec.bytes[8];
        if id == 0 || !seen.insert(id) {
            return Err(Bad);
        }
        let kind = types.get(usize::from(id - 1)).ok_or(Bad)?;
        let count = word(spec.bytes, 12)? as usize;
        if count > MAX_ENTRIES - total {
            return Err(Error::Limit);
        }
        total += count;
        if spec.bytes.len() != 16 + 4 * count {
            return Err(Bad);
        }
        // Resolve default resource indices first. Each translated entry must
        // point back to the same key and index in this type.
        let mut base = BTreeMap::new();
        let mut variants = BTreeSet::new();
        let mut layout_variants = BTreeSet::new();
        let mut ignored = BTreeSet::new();
        loop {
            let typ = take(&mut rest, 0x201)?;
            let raw = typ.bytes;
            let h = typ.header;
            if h < 24
                || word(raw, 8)? != u32::from(id)
                || word(raw, 12)? as usize != count
                || word(raw, 20)? as usize != h - 20
            {
                return Err(Bad);
            }
            let start = word(raw, 16)? as usize;
            if start != h + count * 4 || start > raw.len() {
                return Err(Bad);
            }
            let configuration = &raw[24..h];
            // Unknown SDK-specific layouts and styles never provide fallback
            // UI. Only validated qualifiers and supported default themes are
            // bound. Icons and auxiliary XML are never interpreted as code.
            // Resolve auxiliary XML only for a single, unqualified type.
            // No default is selected in the presence of SDK overlays.
            let default_xml = kind == "xml"
                && ignored.is_empty()
                && configuration.iter().all(|&byte| byte == 0)
                && !rest.starts_with(&0x201u16.to_le_bytes());
            let unused = matches!(kind.as_str(), "mipmap" | "drawable" | "style")
                || kind == "xml" && !default_xml;
            let later_sdk = kind == "layout"
                && configuration.len() >= 22
                && configuration[20..22] != [0, 0]
                && configuration[..20]
                    .iter()
                    .chain(&configuration[22..])
                    .all(|&b| b == 0);
            if unused || later_sdk {
                if later_sdk && layout_variants.is_empty() || !ignored.insert(configuration) {
                    return Err(Bad);
                }
                if ignored.len() > MAX_VARIANTS {
                    return Err(Error::Limit);
                }
                if kind == "style" && configuration.iter().all(|&byte| byte == 0) {
                    styles::read(&raw[h..start], &raw[start..], id, &keys, &mut table.res)?;
                }
                if (icon_id.is_some() || has_menu) && matches!(kind.as_str(), "mipmap" | "drawable")
                {
                    table.icons.consider(
                        icon_id.unwrap_or_default(),
                        icon::Variant {
                            raw,
                            header: h,
                            start,
                            kind,
                            base: 0x7f00_0000 | (u32::from(id) << 16),
                            count,
                            keys: keys.len(),
                        },
                        &values,
                    );
                }
                if !rest.starts_with(&0x201u16.to_le_bytes()) {
                    break;
                }
                continue;
            }
            let (locale, variant) = if kind == "layout" {
                let q = Qualifiers::read(configuration)?;
                if layout_variants.is_empty() && q != Qualifiers::default()
                    || !layout_variants.insert(q)
                {
                    return Err(Bad);
                }
                if layout_variants.len() > MAX_VARIANTS {
                    return Err(Error::Limit);
                }
                (Locale::default(), q)
            } else {
                let locale = Locale::configuration(configuration)?;
                if locale != Locale::default()
                    && (!matches!(kind.as_str(), "string" | "array") || variants.is_empty())
                    || !variants.insert(locale)
                {
                    return Err(Bad);
                }
                if variants.len() > locale::MAX_LANGUAGES + 1 {
                    return Err(Error::Limit);
                }
                (locale, Qualifiers::default())
            };
            let translated = locale != Locale::default();
            let body = &raw[start..];
            if kind == "array" {
                arrays::read(
                    &raw[h..start],
                    body,
                    id,
                    locale,
                    &keys,
                    &values,
                    &mut table.res,
                )?;
                if !rest.starts_with(&0x201u16.to_le_bytes()) {
                    break;
                }
                continue;
            }
            let mut offsets = BTreeSet::new();
            for i in 0..count {
                let off = word(raw, h + 4 * i)?;
                if off == u32::MAX {
                    continue;
                }
                let off = off as usize;
                if off % 16 != 0 || off >= body.len() || !offsets.insert(off) {
                    return Err(Bad);
                }
                let entry = body.get(off..off + 16).ok_or(Bad)?;
                // Only simple ResTable_entry and Res_value, never bags/aliases.
                if short(entry, 0)? != 8
                    || short(entry, 2)? & !6 != 0
                    || short(entry, 8)? != 8
                    || entry[10] != 0
                {
                    return Err(Bad);
                }
                let key_id = word(entry, 4)?;
                let key = keys.get(key_id as usize).ok_or(Bad)?;
                let rid = 0x7f00_0000 | (u32::from(id) << 16) | i as u32;
                let value = word(entry, 12)?;
                let text = || values.get(value as usize).ok_or(Bad);
                match (kind.as_str(), entry[11]) {
                    ("dimen", 5) => {
                        table.res.dimensions.insert(rid, Dimension::new(value)?);
                    }
                    ("color", 0x1c..=0x1f) => {
                        table.res.colors.insert(rid, value);
                    }
                    ("id", 0x12) if value == 0 => {
                        table.ids.insert(rid);
                    }
                    ("string", 3) if translated => {
                        let &(original_key, index) = base.get(&rid).ok_or(Bad)?;
                        if original_key != key_id {
                            return Err(Bad);
                        }
                        table.res.translations.insert(locale, index, text()?)?;
                    }
                    ("string", 3) => {
                        let index = table.res.literal(text()?)?;
                        base.insert(rid, (key_id, index));
                        table.res.strings.insert(rid, index);
                    }
                    ("layout" | "menu" | "xml", 3) => {
                        let path = text()?;
                        let folder = (kind == "layout").then(|| variant.folder());
                        if !crate::segment(key)
                            || key.len() > 96
                            || !xml_path(path, key, folder.as_deref().unwrap_or(kind))
                            || table.menus.values().any(|p| p == path)
                            || table.res.xml_files.values().any(|p| p == path)
                            || kind != "layout" && table.paths.values().any(|p| p == path)
                        {
                            return Err(Bad);
                        }
                        if kind == "layout" {
                            if variant == Qualifiers::default() {
                                base.insert(rid, (key_id, 0));
                            } else if base.get(&rid) != Some(&(key_id, 0)) {
                                return Err(Bad);
                            }
                            if table.paths.len() >= MAX_LAYOUTS {
                                return Err(Error::Limit);
                            }
                            table.paths.insert((rid, variant), path.clone());
                        } else {
                            let (files, limit) = if kind == "menu" {
                                (&mut table.menus, menu::MAX_MENUS)
                            } else {
                                (&mut table.res.xml_files, MAX_ENTRIES)
                            };
                            if files.len() >= limit {
                                return Err(Error::Limit);
                            }
                            files.insert(rid, path.clone());
                        }
                    }
                    _ => return Err(Bad),
                }
            }
            if offsets.len() * 16 != body.len() {
                return Err(Bad);
            }
            if !rest.starts_with(&0x201u16.to_le_bytes()) {
                break;
            }
        }
    }
    Ok(table)
}

/// Resolve only the canonical layout, menu or XML entry or AAPT's shortened res/NAME.xml.
/// This path is never interpreted as a filesystem location.
pub(super) fn xml_path(path: &str, key: &str, kind: &str) -> bool {
    let Some(stem) = path
        .strip_prefix("res/")
        .and_then(|p| p.strip_suffix(".xml"))
    else {
        return false;
    };
    if let Some((folder, name)) = stem.split_once('/') {
        return folder == kind && name == key;
    }
    (1..=64).contains(&stem.len())
        && stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}
