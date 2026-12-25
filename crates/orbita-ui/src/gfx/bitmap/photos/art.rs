//! One bounded, oriented image from an embedded audio tag. A gallery
//! thumbnail uses the same limits as a photo. The full player can retain
//! at most 512 × 512 pixels, including its system transport.
use super::{BitmapWallpaper, crc32, decode};
use crate::{color::Color, system::Thumbnail};
use alloc::{sync::Arc, vec};

pub(crate) fn cover(raw: &[u8], small: bool) -> Option<(Thumbnail, [Color; 2])> {
    let (image, info, _) = decode::web(raw, 1024 * 1024)?;
    let image = image.oriented(info.orientation);
    let (w, h) = image.dimensions();
    if w.min(h) < 8 || w.max(h) > w.min(h) * 6 {
        return None;
    }
    let id = crc32(raw) as usize;
    if small {
        return Some((image.library_card(id), [Color::BLACK; 2]));
    }
    let image = if w.max(h) > 512 {
        let scale = 512. / w.max(h) as f32;
        let width = ((w as f32 * scale) as usize).max(1);
        let height = ((h as f32 * scale) as usize).max(1);
        let mut pixels = vec![0; width * height];
        image.fill_cover(&mut pixels, width, height);
        BitmapWallpaper {
            width,
            height,
            pixels: pixels.into(),
            opaque: image.opaque,
        }
    } else {
        image
    };
    let mut texels = [0; 16 * 16];
    image.fill_cover(&mut texels, 16, 16);
    let colors = [tone(&texels[..128]), tone(&texels[128..])];
    Some(((id ^ 0x636f_7672, Arc::new(image)), colors))
}

/// Give saturated, midtone pixels more influence than white borders,
/// compressed black bars or transparent padding. This runs once on the AP.
fn tone(row: &[u32]) -> Color {
    let mut sums = [0u32; 3];
    let mut total = 0u32;
    for &texel in row {
        let [alpha, r, g, b] = texel.to_be_bytes();
        if alpha < 160 {
            continue;
        }
        let chroma = r.max(g).max(b) - r.min(g).min(b);
        let strength = 16 + u32::from(chroma);
        for (sum, channel) in sums.iter_mut().zip([r, g, b]) {
            *sum += u32::from(channel) * strength;
        }
        total += strength;
    }
    let [r, g, b] = sums.map(|v| v as f32 / (total.max(1) * 255) as f32);
    Color::rgba(r, g, b, 1.)
}
