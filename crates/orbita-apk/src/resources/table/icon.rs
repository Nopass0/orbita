//! Bounded raster, adaptive and vector icons. Skip arbitrary XML and nine-patches,
//! paths outside the resource type, and unrecognized Android qualifiers.
use super::*;
mod vector;

pub(super) fn path(name: &str, kind: &str, extension: &str) -> bool {
    let Some(stem) = name
        .strip_prefix("res/")
        .and_then(|p| p.strip_suffix(extension))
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
fn entry<'a>(
    raw: &[u8],
    h: usize,
    start: usize,
    index: u16,
    configuration: &[u8],
    values: &'a [String],
    kind: &str,
    keys: usize,
) -> Option<(u16, &'a str)> {
    if configuration
        .iter()
        .enumerate()
        .any(|(i, &b)| !matches!(i, 10 | 11 | 20 | 21) && b != 0)
    {
        return None;
    }
    let density = short(configuration, 10).ok()? as u16;
    let sdk = short(configuration, 20).ok()?;
    if sdk > 36 {
        return None;
    }
    let offset = word(raw.get(..start)?, h + usize::from(index) * 4).ok()? as usize;
    if !offset.is_multiple_of(4) {
        return None;
    }
    let item = raw.get(start..)?.get(offset..)?.get(..16)?;
    if short(item, 0).ok()? != 8
        || short(item, 2).ok()? & !6 != 0
        || word(item, 4).ok()? as usize >= keys
        || short(item, 8).ok()? != 8
        || item[10] != 0
        || item[11] != 3
    {
        return None;
    }
    let name = values.get(word(item, 12).ok()? as usize)?;
    if path(name, kind, ".xml") && matches!(density, 0 | 65534) {
        return Some((u16::MAX, name.as_str()));
    }
    let distance = match density {
        0 | 65535 => 160,
        65534 => return None,
        n => n.abs_diff(320),
    };
    path(name, kind, ".png").then_some((distance, name.as_str()))
}

#[derive(Default)]
pub(in crate::resources) struct Candidates {
    adaptive: Option<String>,
    rasters: BTreeMap<u32, (u16, String)>,
}

pub(super) struct Variant<'a> {
    pub raw: &'a [u8],
    pub header: usize,
    pub start: usize,
    pub kind: &'a str,
    pub base: u32,
    pub count: usize,
    pub keys: usize,
}

impl Candidates {
    // At most MAX_ENTRIES optional paths, bounded by the type table. No
    // image data is read until the final selection. Adaptive XML may
    // reference another type and that entry can precede the icon itself.
    pub(super) fn consider(&mut self, wanted: u32, variant: Variant<'_>, values: &[String]) {
        let Variant {
            raw,
            header,
            start,
            kind,
            base,
            count,
            keys,
        } = variant;
        let configuration = &raw[24..header];
        for i in 0..count {
            let id = base | i as u32;
            let Some((distance, name)) = entry(
                raw,
                header,
                start,
                i as u16,
                configuration,
                values,
                kind,
                keys,
            ) else {
                continue;
            };
            if distance == u16::MAX {
                if id == wanted && self.adaptive.is_none() {
                    self.adaptive = Some(name.into());
                }
            } else if self
                .rasters
                .get(&id)
                .is_none_or(|(best, _)| distance < *best)
            {
                self.rasters.insert(id, (distance, name.into()));
            }
        }
    }

    pub(in crate::resources) fn raster(&self, id: u32) -> Option<&str> {
        self.rasters.get(&id).map(|(_, name)| name.as_str())
    }

    pub(in crate::resources) fn select(
        &self,
        zip: &Archive<'_>,
        id: Option<u32>,
        res: &Resources,
    ) -> Option<IconFile> {
        let id = id?;
        let read = |key: &u32| {
            let (_, path) = self.rasters.get(key)?;
            let data = zip.extract(path, 160 * 1024).ok()??;
            data.starts_with(b"\x89PNG\r\n\x1a\n").then_some(data)
        };
        let adaptive = || {
            let bytes = zip
                .extract_cow(self.adaptive.as_deref()?, 16 * 1024)
                .ok()??;
            if let Some(vector) = vector::read(&bytes, res) {
                return Some(vector);
            }
            let mut icon = Adaptive::default();
            xml::walk(&bytes, &mut icon).ok()?;
            let color = match icon.background? {
                Background::Direct(color) => color,
                Background::Reference(key) => *res.colors.get(&key)?,
            };
            if color >> 24 != 0xff {
                return None;
            }
            Some(IconFile::Raster {
                png: read(&icon.foreground?)?,
                background: Some(color),
            })
        };
        adaptive().or_else(|| {
            Some(IconFile::Raster {
                png: read(&id)?,
                background: None,
            })
        })
    }
}

enum Background {
    Direct(u32),
    Reference(u32),
}

#[derive(Default)]
struct Adaptive {
    background: Option<Background>,
    foreground: Option<u32>,
    monochrome: bool,
}

impl xml::Visitor for Adaptive {
    fn enter(
        &mut self,
        parent: &str,
        tag: &str,
        attrs: xml::Attrs<'_>,
        depth: usize,
    ) -> Result<()> {
        if (depth, parent, tag) == (0, "", "adaptive-icon") && attrs.0.is_empty() {
            return Ok(());
        }
        if depth != 1 || parent != "adaptive-icon" || attrs.0.len() != 1 {
            return Err(Bad);
        }
        let attribute = *attrs.0.get("drawable").ok_or(Bad)?;
        match (tag, attribute) {
            ("background", xml::Value::Color(value)) if self.background.is_none() => {
                self.background = Some(Background::Direct(value))
            }
            ("background", xml::Value::Reference(key)) if self.background.is_none() => {
                self.background = Some(Background::Reference(key))
            }
            ("foreground", xml::Value::Reference(key)) if self.foreground.is_none() => {
                self.foreground = Some(key)
            }
            // The optional mask is not followed. It may be a nested vector.
            ("monochrome", xml::Value::Reference(_)) if !self.monochrome => self.monochrome = true,
            _ => return Err(Bad),
        }
        Ok(())
    }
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
        let read = |bytes: &[u8], slot, config: &[u8]| {
            entry(bytes, 0, 8, slot, config, &names, "mipmap", 1)
        };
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
            assert!(!path(name, "mipmap", ".png"));
        }
    }
}
