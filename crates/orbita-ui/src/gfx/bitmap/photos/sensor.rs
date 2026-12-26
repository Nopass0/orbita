//! The viewfinder and snapshot operate on the same immutable pixels.
use super::{BitmapWallpaper, Output, web_photo};
use crate::color::Color;
use alloc::{sync::Arc, vec::Vec};

/// User-selected framing for a virtual camera image.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framing {
    /// Keep the entire sensor image.
    #[default]
    Sensor,
    /// Central square, suitable for an avatar.
    Square,
    /// Portrait crop, three units wide by four high.
    Portrait,
}

impl Framing {
    fn size(self, w: usize, h: usize) -> (usize, usize) {
        match self {
            Self::Sensor => (w, h),
            Self::Square => (w.min(h), w.min(h)),
            Self::Portrait => {
                let units = (w / 3).min(h / 4);
                if units == 0 {
                    (w, h)
                } else {
                    (units * 3, units * 4)
                }
            }
        }
    }
}

/// Map a position in the unzoomed crop back into the oriented camera
/// buffer. Clamping avoids padding a shot that was taken near an edge.
fn offset(full: usize, initial: usize, zoomed: usize, target: u16) -> usize {
    if initial <= zoomed {
        return (full - zoomed) / 2;
    }
    let base = (full - initial) / 2;
    let point = usize::from(target) * initial / 65535;
    base + point.saturating_sub(zoomed / 2).min(initial - zoomed)
}

pub(super) fn exposure(
    data: &[u8],
    zoom: u8,
    mirror: bool,
    framing: Framing,
    anchor: Option<[u16; 2]>,
) -> Option<Output> {
    if !matches!(zoom, 1 | 2)
        || data.len() > orbita_mobile::camera::FRAME_LIMIT
        || !data.starts_with(&[0xff, 0xd8])
        || !data.ends_with(&[0xff, 0xd9])
    {
        return None;
    }
    let (id, source) = web_photo(data, orbita_mobile::camera::PIXEL_LIMIT)?;
    let (w, h) = source.dimensions();
    if w > 1920 || h > 1920 {
        return None;
    }
    if zoom == 1 && !mirror && framing == Framing::Sensor {
        return Some(Output::Exposure((id, source)));
    }
    let (width, height) = framing.size(
        (w / usize::from(zoom)).max(1),
        (h / usize::from(zoom)).max(1),
    );
    let (x0, y0) = if let Some([ax, ay]) = anchor.filter(|_| zoom == 2) {
        let (base_w, base_h) = framing.size(w, h);
        (offset(w, base_w, width, ax), offset(h, base_h, height, ay))
    } else {
        ((w - width) / 2, (h - height) / 2)
    };
    let mut pixels = Vec::with_capacity(width * height);
    for y in y0..y0 + height {
        let first = y * w + x0;
        let row = &source.pixels[first..first + width];
        if mirror {
            pixels.extend(row.iter().rev().copied());
        } else {
            pixels.extend_from_slice(row);
        }
    }
    let mode = ((framing as usize) << 3) ^ ((zoom as usize) << 1) ^ usize::from(mirror);
    let identity = id.rotate_left(5) ^ mode ^ (x0 << 5) ^ (y0 << 16);
    let image = BitmapWallpaper {
        width,
        height,
        pixels: pixels.into(),
        opaque: source.opaque,
    };
    Some(Output::Exposure((identity, Arc::new(image))))
}

impl BitmapWallpaper {
    /// Copy at most 256² texels on the shutter event. No JPEG, EXIF, live
    /// source, full-size backing allocation or device capability enters DEX.
    pub(crate) fn android_photo(&self) -> Option<orbita_apk::CameraThumbnail> {
        let limit = orbita_apk::CameraThumbnail::MAX_EDGE;
        let large = self.width.max(self.height);
        if self.width == 0 || self.height == 0 || large > 1920 {
            return None;
        }
        let scale = |n: usize| ((n * large.min(limit) + large / 2) / large).max(1);
        let w = scale(self.width);
        let h = scale(self.height);
        let mut pixels = Vec::with_capacity(w * h);
        for y in 0..h {
            let row = (2 * y + 1) * self.height / (2 * h) * self.width;
            for x in 0..w {
                let src = row + (2 * x + 1) * self.width / (2 * w);
                pixels.push(self.pixels[src] | 0xff00_0000);
            }
        }
        orbita_apk::CameraThumbnail::new(w, h, pixels)
    }

    /// The trusted preview and the installed Activity use the same pixels.
    pub(crate) fn from_android_photo(photo: &orbita_apk::CameraThumbnail) -> Self {
        let (width, height) = photo.dimensions();
        Self { width, height, pixels: photo.pixels(), opaque: true }
    }

    /// Sample the outer thirds at a fixed cost. The camera uses these two
    /// colors to soften empty margins without blurring full-size frames.
    pub(crate) fn sensor_tints(&self) -> [Color; 2] {
        core::array::from_fn(|part| {
            let mut channels = [0u32; 3];
            for i in 0..4 {
                let row = (self.height * (part * 16 + 2 * i + 1) / 24) * self.width;
                for j in 0..8 {
                    let x = self.width * (2 * j + 1) / 16;
                    let pixel = self.pixels[row + x].to_be_bytes();
                    for (sum, c) in channels.iter_mut().zip(&pixel[1..]) {
                        *sum += u32::from(*c);
                    }
                }
            }
            Color::rgb_hex(
                ((channels[0] / 32) << 16) | ((channels[1] / 32) << 8) | (channels[2] / 32),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensor_tints_and_every_mirrored_pixel_are_consistent() {
        let avi = include_bytes!("../../../apps/video/spiral.avi");
        let start = avi.windows(4).position(|w| w == b"movi").unwrap() + 4;
        let len = u32::from_le_bytes(avi[start + 4..start + 8].try_into().unwrap()) as usize;
        let jpg = &avi[start + 8..start + 8 + len];
        let (_, source) = web_photo(jpg, 192 * 108).unwrap();
        let tints = source.sensor_tints();
        assert_ne!(tints[0], tints[1]);
        for (mode, zoom, w, h) in [
            (Framing::Sensor, 2, 96, 54),
            (Framing::Square, 1, 108, 108),
            (Framing::Portrait, 1, 81, 108),
            (Framing::Portrait, 2, 39, 52),
        ] {
            let Some(Output::Exposure((_, preview))) = exposure(jpg, zoom, true, mode, None) else {
                panic!()
            };
            assert_eq!(preview.dimensions(), (w, h));
            for y in 0..h {
                for x in 0..w {
                    let src = (y + (108 - h) / 2) * 192 + (192 - w) / 2 + w - 1 - x;
                    assert_eq!(preview.pixels[y * w + x], source.pixels[src]);
                }
            }
        }
    }
    #[test]
    fn zoom_anchor_is_clamped_to_the_visible_unzoomed_crop() {
        let avi = include_bytes!("../../../apps/video/spiral.avi");
        let start = avi.windows(4).position(|w| w == b"movi").unwrap() + 4;
        let len = u32::from_le_bytes(avi[start + 4..start + 8].try_into().unwrap()) as usize;
        let jpg = &avi[start + 8..start + 8 + len];
        let (_, source) = web_photo(jpg, 192 * 108).unwrap();
        let mut identities = alloc::collections::BTreeSet::new();
        for (mode, ax, ay, x0, y0, w, h) in [
            (Framing::Sensor, 0, 0, 0, 0, 96, 54),
            (Framing::Sensor, 65535, 65535, 96, 54, 96, 54),
            (Framing::Square, 0, 65535, 42, 54, 54, 54),
            (Framing::Square, 65535, 0, 96, 0, 54, 54),
            (Framing::Portrait, 65535, 65535, 97, 56, 39, 52),
        ] {
            for mirror in [true, false] {
                let Some(Output::Exposure((id, crop))) =
                    exposure(jpg, 2, mirror, mode, Some([ax, ay]))
                else {
                    panic!()
                };
                assert!(identities.insert(id));
                assert_eq!(crop.dimensions(), (w, h));
                for y in 0..h {
                    for x in 0..w {
                        let col = if mirror { w - 1 - x } else { x };
                        assert_eq!(
                            crop.pixels[y * w + x],
                            source.pixels[(y0 + y) * 192 + x0 + col]
                        );
                    }
                }
            }
        }
        // A source too short to form another 3:4 group may revert to
        // sensor dimensions. The offset still has to fit the full bitmap.
        assert_eq!(offset(600, 3, 300, 65535), 150);
    }
}
