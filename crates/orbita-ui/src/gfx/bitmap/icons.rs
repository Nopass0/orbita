//! Prefilter the transparent artwork before it is sampled by either renderer.
//! Theme transitions, the dock and the launcher all share the same levels.
//! In particular, pointer motion never allocates a raster per destination size.
use super::{Arc, BitmapWallpaper, Vec};
use alloc::{collections::BTreeMap, sync::Weak};

// 63 application layers and 26 file layers. Even if every symbol is
// displayed at every size, at most 96 * (64² + 32² + 16²) pixels are kept.
const LIMIT: usize = 96;
type Picture = Arc<BitmapWallpaper>;
type Levels = [Option<Picture>; 3];

#[derive(Default)]
pub(crate) struct IconFilter {
    levels: BTreeMap<usize, (Weak<BitmapWallpaper>, Levels)>,
}

impl IconFilter {
    /// Only used for immutable, shell-bundled images. The owning Icons keeps
    /// those Arcs live for the entire lifetime of this filter. Imported icons
    /// and their potentially changing assignments never enter this cache.
    pub(crate) fn sample(&mut self, source: &Picture, physical_side: f32) -> Picture {
        if physical_side > 74. || !physical_side.is_finite() || source.dimensions() != (128, 128) {
            return source.clone();
        }
        let count = if physical_side > 36. {
            1
        } else if physical_side > 18. {
            2
        } else {
            3
        };
        let key = Arc::as_ptr(source) as usize;
        if self.levels.len() >= LIMIT && !self.levels.contains_key(&key) {
            return source.clone();
        }
        // Hold the allocation (not the image data) against ABA if an
        // icon set is eventually reloaded independently of this cache.
        let (_, levels) = self
            .levels
            .entry(key)
            .or_insert_with(|| (Arc::downgrade(source), Levels::default()));
        if let Some(hit) = &levels[count - 1] {
            return hit.clone();
        }
        let mut current = source;
        for level in &mut levels[..count] {
            if level.is_none() {
                *level = half(current);
            }
            match level {
                Some(reduced) => current = reduced,
                None => break,
            }
        }
        current.clone()
    }
}

// In a premultiplied buffer transparent neighbours contribute no colour.
// Two independent 16-bit lanes per sum, including the rounding bias.
#[inline]
fn box4(a: u32, b: u32, c: u32, d: u32) -> u32 {
    const MASK: u32 = 0x00ff_00ff;
    let pair = |a: u32, b: u32, c: u32, d: u32| {
        (((a & MASK) + (b & MASK) + (c & MASK) + (d & MASK) + 0x0002_0002) >> 2) & MASK
    };
    pair(a, b, c, d) | (pair(a >> 8, b >> 8, c >> 8, d >> 8) << 8)
}

fn half(src: &BitmapWallpaper) -> Option<Picture> {
    let (width, height) = (src.width / 2, src.height / 2);
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(width * height).ok()?;
    for pair in src.pixels.chunks_exact(src.width * 2) {
        let (top, bottom) = pair.split_at(src.width);
        let (top, _) = top.as_chunks::<2>();
        let (bottom, _) = bottom.as_chunks::<2>();
        pixels.extend(
            top.iter()
                .zip(bottom)
                .map(|(&[a, b], &[c, d])| box4(a, b, c, d)),
        );
    }
    Some(Arc::new(BitmapWallpaper {
        width,
        height,
        pixels: Arc::new(pixels),
        opaque: src.opaque,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_lanes_preserve_premultiplication_and_round_independently() {
        assert_eq!(box4(0xffff_0000, 0, 0, 0), 0x4040_0000);
        assert_eq!(
            box4(0xffff_ffff, 0xffff_ffff, 0xffff_ffff, 0xffff_ffff),
            u32::MAX
        );
        for i in 0..256u32 {
            let data = [i * 0x01010101, 0x4321_0143, 0xf000_c048, 0xa187_3399];
            let expected = [0, 8, 16, 24].into_iter().fold(0, |value, shift| {
                let sum = data.iter().map(|n| (n >> shift) & 255u32).sum::<u32>();
                value | ((sum + 2) / 4) << shift
            });
            assert_eq!(box4(data[0], data[1], data[2], data[3]), expected);
        }
    }

    #[test]
    fn tiny_high_frequency_symbol_filters_once_and_hidpi_uses_original() {
        let src = Arc::new(BitmapWallpaper {
            width: 128,
            height: 128,
            opaque: false,
            pixels: Arc::new(
                (0..128 * 128)
                    .map(|n| if n % 2 == 0 { 0 } else { 0xff0066ee })
                    .collect(),
            ),
        });
        let mut filter = IconFilter::default();
        let small = filter.sample(&src, 15.);
        assert_eq!(small.dimensions(), (16, 16));
        assert!(small.pixels.iter().all(|&p| p == 0x80003377));
        let dock = filter.sample(&src, 45.);
        assert_eq!(dock.dimensions(), (64, 64));
        assert!(Arc::ptr_eq(&dock, &filter.sample(&src, 61.)));
        assert!(Arc::ptr_eq(&src, &filter.sample(&src, 90.)));
        assert_eq!(filter.levels.len(), 1);
    }
}
