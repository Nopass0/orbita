//! Recognized direct Holo and Material parents affect Activity colors.
//! Unsupported, well-formed styles are never returned by setTheme. No
//! inheritance chains, resources from other packages or version guessing.
use super::*;

const HOLO: u32 = 0x0103_006b;
const HOLO_LIGHT: u32 = 0x0103_006e;
const HOLO_LIGHT_DARK_BAR: u32 = 0x0103_0119;
const MATERIAL: u32 = 0x0103_0224;
const MATERIAL_NO_BAR: u32 = 0x0103_022e;
const MATERIAL_LIGHT: u32 = 0x0103_0237;
const MATERIAL_LIGHT_DARK_BAR: u32 = 0x0103_0238;
const MATERIAL_LIGHT_NO_BAR: u32 = 0x0103_0241;
const WINDOW_BACKGROUND: u32 = 0x0101_0054;

fn parent_theme(id: u32) -> Option<WindowTheme> {
    match id {
        HOLO | MATERIAL | MATERIAL_NO_BAR => Some(WindowTheme::Dark),
        HOLO_LIGHT
        | HOLO_LIGHT_DARK_BAR
        | MATERIAL_LIGHT
        | MATERIAL_LIGHT_DARK_BAR
        | MATERIAL_LIGHT_NO_BAR => Some(WindowTheme::Light),
        _ => None,
    }
}

pub(super) fn read(
    offsets: &[u8],
    body: &[u8],
    type_id: u8,
    keys: &[String],
    res: &mut Resources,
) -> Result<()> {
    let (offsets, rest) = offsets.as_chunks::<4>();
    if !rest.is_empty() || offsets.len() > MAX_ENTRIES {
        return Err(Bad);
    }
    let mut cursor = 0;
    let mut names = BTreeSet::new();
    for (index, &off) in offsets.iter().enumerate() {
        let off = u32::from_le_bytes(off);
        if off == u32::MAX {
            continue;
        }
        if off as usize != cursor {
            return Err(Bad);
        }
        let entry = body.get(cursor..).ok_or(Bad)?;
        if short(entry, 0)? != 16 || !matches!(short(entry, 2)?, 1 | 3) {
            return Err(Bad);
        }
        let name = keys.get(word(entry, 4)? as usize).ok_or(Bad)?;
        if !xml::visible(name, 128) || !names.insert(name) {
            return Err(Bad);
        }
        let parent = word(entry, 8)?;
        let count = word(entry, 12)? as usize;
        if count > MAX_ENTRIES {
            return Err(Error::Limit);
        }
        let size = 16 + 12 * count;
        let maps = entry.get(16..size).ok_or(Bad)?;
        let mut names = BTreeSet::new();
        for attr in maps.chunks_exact(12) {
            let id = word(attr, 0)?;
            if id == 0 || !names.insert(id) || short(attr, 4)? != 8 || attr[6] != 0 {
                return Err(Bad);
            }
        }
        cursor += size;
        let Some(base) = parent_theme(parent) else {
            continue;
        };
        let background = match count {
            0 => None,
            1 if word(maps, 0)? == WINDOW_BACKGROUND && maps[7] == 1 => Some(word(maps, 8)?),
            _ => continue,
        };
        let id = 0x7f00_0000 | (u32::from(type_id) << 16) | index as u32;
        if res.themes.insert(id, (base, background)).is_some() {
            return Err(Bad);
        }
    }
    if cursor != body.len() {
        return Err(Bad);
    }
    Ok(())
}

impl Resources {
    pub(crate) fn theme(&self, id: u32) -> Result<WindowTheme> {
        if let Some(theme) = parent_theme(id) {
            return Ok(theme);
        }
        let &(base, background) = self.themes.get(&id).ok_or(Bad)?;
        let Some(color) = background else {
            return Ok(base);
        };
        // Preserve foreground contrast. Do not silently substitute a
        // different background for an unresolved alias or unknown color.
        match (base, self.colors.get(&color).copied()) {
            (WindowTheme::Dark, Some(0xff00_0000)) => Ok(WindowTheme::Black),
            (WindowTheme::Light, Some(0xffff_ffff)) => Ok(WindowTheme::White),
            _ => Err(Bad),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: u32 = 0x7f0a_0000;
    const COLOR: u32 = 0x7f02_0001;
    const BLACK: [u8; 28] = [
        16, 0, 1, 0, 0, 0, 0, 0, 0x6b, 0, 3, 1, 1, 0, 0, 0, 0x54, 0, 1, 1, 8, 0, 0, 1, 1, 0, 2,
        0x7f,
    ];
    fn parse(offsets: &[u8], body: &[u8]) -> Result<Resources> {
        let mut res = Resources::default();
        read(offsets, body, 10, &["Theme.Example".into()], &mut res)?;
        Ok(res)
    }

    #[test]
    fn window_theme_checks_bag_coverage_keys_and_map_types() {
        for n in 0..BLACK.len() {
            assert!(parse(&[0; 4], &BLACK[..n]).is_err());
        }
        assert!(parse(&[0; 8], &BLACK).is_err());
        assert!(parse(&4u32.to_le_bytes(), &BLACK).is_err());
        for (at, value) in [(0, 8), (2, 0), (4, 1), (12, 0), (12, 255), (20, 4), (22, 1)] {
            let mut bad = BLACK;
            bad[at] = value;
            assert!(parse(&[0; 4], &bad).is_err());
        }
        for (at, value) in [(8, 0x6c), (16, 0x55), (23, 3)] {
            let mut unsupported = BLACK;
            unsupported[at] = value;
            let mut res = parse(&[0; 4], &unsupported).unwrap();
            res.colors.insert(COLOR, 0xff00_0000);
            assert_eq!(res.theme(ID), Err(Bad));
        }
    }

    #[test]
    fn window_theme_rejects_unknown_foreign_and_translucent_backgrounds() {
        let mut res = parse(&[0; 4], &BLACK).unwrap();
        assert_eq!(res.theme(ID), Err(Bad));
        for color in [0, 0x3300_0000, 0xffff_ffff, 0xff00_0001] {
            res.colors.insert(COLOR, color);
            assert_eq!(res.theme(ID), Err(Bad));
        }
        res.colors.insert(COLOR, 0xff00_0000);
        assert_eq!(res.theme(ID), Ok(WindowTheme::Black));
        for id in [MATERIAL, MATERIAL_NO_BAR] {
            assert_eq!(res.theme(id), Ok(WindowTheme::Dark));
        }
        for id in [
            MATERIAL_LIGHT,
            MATERIAL_LIGHT_DARK_BAR,
            MATERIAL_LIGHT_NO_BAR,
        ] {
            assert_eq!(res.theme(id), Ok(WindowTheme::Light));
        }
        for bad in [0, ID + 1, 0x0103_0225, 0x0103_0239, COLOR] {
            assert_eq!(res.theme(bad), Err(Bad));
        }
        let mut other = BLACK;
        other[27] = 1;
        let mut res = parse(&[0; 4], &other).unwrap();
        res.colors.insert(COLOR, 0xff00_0000);
        assert_eq!(res.theme(ID), Err(Bad));
    }
}
