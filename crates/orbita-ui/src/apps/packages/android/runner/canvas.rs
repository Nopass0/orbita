//! A drawing is already a completed native bitmap. Retain only the shared
//! frame descriptor between paints. DEX is never called while presenting it.
use super::*;
use crate::{gfx::bitmap::BitmapWallpaper, system::Thumbnail};
use alloc::sync::Arc;

#[derive(Default)]
pub(super) struct Cache {
    frames: Vec<(usize, Thumbnail)>,
    generation: usize,
}

impl Cache {
    pub(super) fn retain_views(&mut self, app: &Activity) {
        self.frames
            .retain(|(owner, _)| app.drawing_image(*owner).is_some());
    }

    pub(super) fn get(
        &mut self,
        object: usize,
        image: &orbita_apk::CanvasBitmap,
        key: u64,
    ) -> &Thumbnail {
        let index = self.frames.iter().position(|(owner, _)| *owner == object);
        if let Some(i) = index
            && self.frames[i].1.1.shares_android_pixels(image)
        {
            return &self.frames[i].1;
        }
        self.generation = self.generation.wrapping_add(1);
        let id = key as usize ^ self.generation.rotate_left(16);
        let frame = (id, Arc::new(BitmapWallpaper::from_android_drawing(image)));
        let i = index.unwrap_or(self.frames.len());
        if index.is_some() {
            self.frames[i].1 = frame;
        } else {
            self.frames.push((object, frame));
        }
        &self.frames[i].1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn android_canvas_aliases_one_frame_and_replaces_only_changed_pixels() {
        let mut apk = orbita_apk::Package::inspect(
            include_bytes!("../../../../../../orbita-apk/tests/plot/Plot.apk").to_vec(),
        )
        .unwrap();
        apk.set_drawing_font(crate::gfx::text::ONEST_TTF);
        let mut app = apk.launch().unwrap();
        let mut cache = Cache::default();
        let object = app.views()[3].identity();
        let plot = app.drawing_image(object).unwrap();
        let (identity, image) = cache.get(object, plot, 3400).clone();
        assert_eq!(image.dimensions(), (320, 184));
        assert!(image.shares_android_pixels(plot));
        assert!(Arc::ptr_eq(&image, &cache.get(object, plot, 3400).1));
        app.click(5).unwrap();
        cache.retain_views(&app);
        let changed = app.drawing_image(object).unwrap();
        assert!(!image.shares_android_pixels(changed));
        let next = cache.get(object, changed, 3400);
        assert_ne!(next.0, identity);
        assert!(next.1.shares_android_pixels(changed));
        assert_eq!(cache.frames.len(), 1);
    }
}
