//! Optional raster icon. Skip theme aliases, arbitrary XML, nine-patches,
//! paths outside the resource type, and unrecognized Android qualifiers.
use super::*;

fn path(name: &str, kind: &str) -> bool {
    let Some(stem) = name
        .strip_prefix("res/")
        .and_then(|p| p.strip_suffix(".png"))
    else {
        return false;
    };
    let basename = if let Some((folder, file)) = stem.split_once('/') {
        let mut parts = folder.split('-');
        if parts.next() != Some(kind)
            || parts.any(|v| v.is_empty() || !v.bytes().all(|b| b.is_ascii_alphanumeric()))
        {
            return false;
        }
        file
    } else {
        stem
    };
    !basename.is_empty()
        && basename.len() <= 96
        && basename
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Only simple TYPE_STRING values in the exact selected type index.
/// 320 dpi targets ~96px artwork. Prefer the nearest available density.
pub(super) fn png<'a>(
    raw: &[u8],
    h: usize,
    start: usize,
    index: u16,
    configuration: &[u8],
    values: &'a [String],
    kind: &str,
) -> Option<(u16, &'a str)> {
    if configuration
        .iter()
        .enumerate()
        .any(|(i, &b)| !matches!(i, 10 | 11 | 20 | 21) && b != 0)
    {
        return None;
    }
    let density = short(configuration, 10).ok()? as u16;
    let distance = match density {
        0 | 65535 => 160,
        65534 => return None,
        n => n.abs_diff(320),
    };
    let offset = word(raw.get(..start)?, h + usize::from(index) * 4).ok()? as usize;
    if !offset.is_multiple_of(4) {
        return None;
    }
    let item = raw.get(start..)?.get(offset..)?.get(..16)?;
    if short(item, 0).ok()? != 8
        || short(item, 2).ok()? & !6 != 0
        || short(item, 8).ok()? != 8
        || item[10] != 0
        || item[11] != 3
    {
        return None;
    }
    let name = values.get(word(item, 12).ok()? as usize)?;
    path(name, kind).then_some((distance, name.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_selects_only_a_simple_png_from_the_requested_resource_slot() {
        let mut data = [0u8; 24];
        data[8] = 8;
        data[16] = 8;
        data[19] = 3;
        let mut config = [0u8; 24];
        config[10..12].copy_from_slice(&320u16.to_le_bytes());
        let names = [String::from("res/mipmap-xhdpi-v4/ic_launcher.png")];
        let read =
            |bytes: &[u8], slot, config: &[u8]| png(bytes, 0, 8, slot, config, &names, "mipmap");
        assert_eq!(read(&data, 1, &config), Some((0, names[0].as_str())));
        assert!(read(&data, 2, &config).is_none());
        assert!(read(&data[..23], 0, &config).is_none());
        config[6] = 1;
        assert!(read(&data, 0, &config).is_none());
        config[6] = 0;
        data[19] = 1;
        assert!(read(&data, 0, &config).is_none());
        for name in [
            "../icon.png",
            "res/layout/icon.png",
            "res/a.9.png",
            "res/a.xml",
            "res/mipmap//icon.png",
            "res/mipmap/../icon.png",
            "res/mipmap/a.png.exe",
        ] {
            assert!(!path(name, "mipmap"));
        }
    }
}
