//! Render the central 72 dp viewport of a 108 dp adaptive icon. The
//! artwork is immutable in the launcher cache. No composition per frame.
use super::{Arc, BitmapWallpaper, over};

impl BitmapWallpaper {
    /// Android's drawing store exposes immutable premultiplied native pixels.
    pub(crate) fn from_android_drawing(image: &orbita_apk::CanvasBitmap) -> Self {
        let (width, height) = image.dimensions();
        Self {
            width,
            height,
            pixels: image.pixels(),
            opaque: false,
        }
    }

    pub(crate) fn shares_android_pixels(&self, image: &orbita_apk::CanvasBitmap) -> bool {
        self.dimensions() == image.dimensions() && Arc::ptr_eq(&self.pixels, &image.pixels())
    }

    pub(crate) fn adaptive_icon(mut self, background: u32) -> Option<Self> {
        if self.width != self.height || !(3..=256).contains(&self.width) || background >> 24 != 255
        {
            return None;
        }
        let margin = (self.width + 3) / 6;
        let size = self.width - 2 * margin;
        // The PNG decoder produced this one buffer. Crop and composite
        // into its prefix, always behind the current source position.
        let pixels = Arc::get_mut(&mut self.pixels)?;
        for y in 0..size {
            let from = (y + margin) * self.width + margin;
            for x in 0..size {
                pixels[y * size + x] = over(pixels[from + x], background);
            }
        }
        pixels.truncate(size * size);
        self.width = size;
        self.height = size;
        self.opaque = true;
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn android_adaptive_icon_crops_premultiplied_pixels_in_place() {
        let mut input = vec![0xff00aa22; 108 * 108];
        input[18 * 108 + 18] = 0;
        input[18 * 108 + 19] = 0x80800000;
        input[89 * 108 + 89] = 0xff66aabb;
        let address = input.as_ptr();
        let image = BitmapWallpaper {
            width: 108,
            height: 108,
            opaque: false,
            pixels: Arc::new(input),
        }
        .adaptive_icon(0xff0000ff)
        .unwrap();
        assert!(image.opaque);
        assert_eq!(image.dimensions(), (72, 72));
        assert_eq!(image.pixels.len(), 72 * 72);
        assert_eq!(image.pixels.as_ptr(), address);
        assert_eq!(&image.pixels[..3], &[0xff0000ff, 0xff80007f, 0xff00aa22]);
        assert_eq!(image.pixels.last(), Some(&0xff66aabb));
    }

    #[test]
    fn android_adaptive_icon_requires_a_square_and_an_opaque_background() {
        for (w, h, bg) in [
            (64, 32, 0xffffffff),
            (64, 64, 0x7fffffff),
            (1, 1, 0xffffffff),
            (257, 257, 0xffffffff),
        ] {
            let image = BitmapWallpaper {
                width: w,
                height: h,
                opaque: false,
                pixels: Arc::new(vec![0; w * h]),
            };
            assert!(image.adaptive_icon(bg).is_none());
        }
    }

    #[test]
    fn android_vector_launcher_review_and_install_share_pixels() {
        use crate::apps::icon_pack::{android_artwork, android_package};
        let sample = include_bytes!("../../../../orbita-apk/tests/gauge/Gauge.apk");
        let review = orbita_apk::Package::inspect(sample.to_vec()).unwrap();
        let tile = android_package(&review).unwrap();
        let shortcut = orbita_apk::Shortcut::inspect(sample, "dev.orbita.gauge", "en").unwrap();
        let home = android_artwork(
            shortcut.png.as_deref(),
            shortcut.vector_icon.as_deref(),
            shortcut.icon_background,
        )
        .unwrap();
        assert_eq!(tile.0, home.0);
        assert_eq!(tile.1.dimensions(), (96, 96));
        assert_eq!(tile.1.pixels, home.1.pixels);
        assert_eq!(tile.1.pixels[0], 0);
        assert_eq!(tile.1.pixels[86 * 96 + 48], 0xff0c4a6e);
        assert!(android_artwork(Some(b"invalid"), shortcut.vector_icon.as_deref(), None).is_none());
        assert!(android_artwork(None, shortcut.vector_icon.as_deref(), Some(0xff112233)).is_none());
        assert!(android_artwork(None, Some(&vec![0; 16385]), None).is_none());
    }

    #[cfg(any(unix, windows))]
    #[test]
    #[ignore = "requires the original app.lightmeter 1.0 APK"]
    fn android_light_meter_vector_reads_launcher_art_only() {
        extern crate std;
        let sample = std::fs::read(std::env::var_os("ORBITA_LIGHT_METER_APK").unwrap()).unwrap();
        let shortcut = orbita_apk::Shortcut::inspect(&sample, "app.lightmeter", "en").unwrap();
        let tile = crate::apps::icon_pack::android_artwork(
            shortcut.png.as_deref(),
            shortcut.vector_icon.as_deref(),
            shortcut.icon_background,
        )
        .unwrap()
        .1;
        assert_eq!(tile.dimensions(), (96, 96));
        assert_eq!(tile.pixels[0], 0);
        assert_eq!(tile.pixels[48 * 96 + 48], 0xfffbbf24);
        assert_eq!(tile.pixels[86 * 96 + 48], 0xff1f2937);
    }

    #[test]
    fn reviewed_and_installed_android_tiles_share_pixels_and_color_cache_key() {
        use crate::apps::icon_pack::android;
        use orbita_apk::{Package, Shortcut};
        let bytes = include_bytes!("../../../../orbita-apk/tests/counter/Counter-adaptive.apk");
        let review = Package::inspect(bytes.to_vec()).unwrap();
        let tile = android(review.icon().unwrap(), review.icon_background()).unwrap();
        let shortcut = Shortcut::inspect(bytes, "dev.orbita.counter", "en").unwrap();
        let home = android(shortcut.png.as_deref().unwrap(), shortcut.icon_background).unwrap();
        assert_eq!(home.0, tile.0);
        assert_eq!(home.1.pixels, tile.1.pixels);
        assert_eq!(home.1.dimensions(), (86, 86));
        assert_ne!(home.0, android(review.icon().unwrap(), None).unwrap().0);
        assert_ne!(
            home.0,
            android(review.icon().unwrap(), Some(0xff000000)).unwrap().0
        );
    }
}
