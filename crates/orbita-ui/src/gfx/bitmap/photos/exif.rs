//! Read only the camera fields shown by Photos. No pointer chains,
//! embedded thumbnails, GPS data, or metadata copied into exports.
use alloc::string::String;
use core::str;

#[derive(Clone, Debug, Default)]
pub(crate) struct Camera {
    pub orientation: u16,
    pub make: String,
    pub model: String,
    pub time: String,
    pub exposure: Option<(u32, u32)>,
    pub aperture: Option<(u32, u32)>,
    pub focal: Option<(u32, u32)>,
    pub iso: Option<u16>,
}

struct Tags<'a> {
    data: &'a [u8],
    le: bool,
}

impl Tags<'_> {
    fn word(&self, at: usize) -> Option<u16> {
        let a = self.data.get(at..at + 2)?.try_into().ok()?;
        Some(if self.le {
            u16::from_le_bytes(a)
        } else {
            u16::from_be_bytes(a)
        })
    }

    fn number(&self, at: usize) -> Option<u32> {
        let a = self.data.get(at..at + 4)?.try_into().ok()?;
        Some(if self.le {
            u32::from_le_bytes(a)
        } else {
            u32::from_be_bytes(a)
        })
    }

    // Validate the entire range independently of the declared number of items.
    fn offset(&self, value: usize, n: usize) -> Option<usize> {
        let pos = self.number(value)? as usize;
        self.data.get(pos..pos.checked_add(n)?)?;
        Some(pos)
    }

    fn label(&self, value: usize, n: usize) -> Option<String> {
        if !(1..=96).contains(&n) {
            return None;
        }
        let pos = if n <= 4 {
            value
        } else {
            self.offset(value, n)?
        };
        let label = self.data.get(pos..pos + n)?.split(|&c| c == 0).next()?;
        if !label.iter().all(|c| c.is_ascii_graphic() || *c == b' ') {
            return None;
        }
        Some(str::from_utf8(label).ok()?.trim().into())
    }

    fn fraction(&self, value: usize) -> Option<(u32, u32)> {
        let p = self.offset(value, 8)?;
        let pair = (self.number(p)?, self.number(p + 4)?);
        (pair.0 != 0 && pair.1 != 0).then_some(pair)
    }

    fn table(&self, base: usize, values: &mut Camera, sub: bool) -> Option<usize> {
        let count = self.word(base)?.min(256) as usize;
        let mut nested = None;
        for i in 0..count {
            let pos = base + 2 + i * 12;
            let tag = self.word(pos)?;
            let ty = self.word(pos + 2)?;
            let n = self.number(pos + 4)? as usize;
            let value = pos + 8;
            match (tag, ty, n) {
                (0x112, 3, 1) if !sub => {
                    values.orientation = self
                        .word(value)
                        .filter(|v| (1..=8).contains(v))
                        .unwrap_or(1)
                }
                (0x10f, 2, _) => values.make = self.label(value, n).unwrap_or_default(),
                (0x110, 2, _) => values.model = self.label(value, n).unwrap_or_default(),
                (0x132 | 0x9003, 2, _) if values.time.is_empty() || tag == 0x9003 => {
                    if let Some(label) = self.label(value, n) {
                        values.time = label;
                    }
                }
                (0x8769, 4, 1) if !sub => nested = self.offset(value, 2),
                (0x829a, 5, 1) => values.exposure = self.fraction(value),
                (0x829d, 5, 1) => values.aperture = self.fraction(value),
                (0x8827, 3, 1) => values.iso = self.word(value).filter(|v| *v > 0),
                (0x920a, 5, 1) => values.focal = self.fraction(value),
                _ => {}
            }
        }
        nested
    }
}

pub(super) fn parse(bytes: &[u8]) -> Camera {
    let mut camera = Camera::default();
    let data = bytes.strip_prefix(b"Exif\0\0").unwrap_or(bytes);
    let le = match data.get(..4) {
        Some(b"II*\0") => true,
        Some(b"MM\0*") => false,
        _ => return camera,
    };
    let tags = Tags { data, le };
    if let Some(pos) = tags.offset(4, 2)
        && let Some(sub) = tags.table(pos, &mut camera, false)
    {
        tags.table(sub, &mut camera, true);
    }
    camera
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_both_byte_orders_and_bounds_metadata() {
        let le=b"Exif\0\0II*\0\x08\0\0\0\x02\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\x10\x01\x02\0\x06\0\0\0\x26\0\0\0\0\0\0\0Orbit\0";
        let exif = parse(le);
        assert_eq!(exif.model, "Orbit");
        assert_eq!(exif.orientation, 6);
        assert_eq!(
            parse(b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x08\0\0").orientation,
            8
        );
        for end in 0..le.len() {
            let _ = parse(&le[..end]);
        }
        let mut invalid = le.to_vec();
        invalid[36..40].fill(255);
        assert!(parse(&invalid).model.is_empty());
    }
}
