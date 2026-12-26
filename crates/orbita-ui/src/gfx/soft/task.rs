//! Rasterize one submitted app display list at reduced resolution, before
//! its atlas or image references change. System overlays never enter the range.
use super::*;
use crate::gfx::{Painter, bitmap::BitmapWallpaper, thumbnail};
use core::ops::Range;

const MAX_WIDTH: usize = 232;
const MAX_HEIGHT: usize = 480;

// A lens owns its colors. Replaying just its white glyph would lose
// contrast on light pages. Flatten that lens to a two-stop tint without
// ever sampling the wallpaper, another window or the system overlays.
// A plain backdrop has no tint of its own and is still skipped.
fn local_paint(mut cmd: Instance) -> Instance {
    if cmd.params[0] as u32 == Kind::Backdrop as u32 && cmd.params[2] > 0. {
        let [x, y, _, height] = cmd.rect;
        let opacity = cmd.color0[3];
        cmd.color0 = cmd.color1;
        cmd.color0[3] *= opacity;
        cmd.color2[3] *= opacity;
        cmd.color1 = core::array::from_fn(|i| (cmd.color0[i] + cmd.color2[i]) * 0.5);
        cmd.params = [Kind::Rect as u32 as f32, 0., 0., 0.];
        cmd.grad0 = [1., x, y, 0.5];
        cmd.grad1 = [x, y + height, 1., 0.];
        cmd.extra = [cmd.extra[0], 1., 0., 0.];
    }
    cmd
}

pub(crate) fn thumbnail(p: &Painter, bounds: Range<usize>) -> Option<Arc<BitmapWallpaper>> {
    let frame = p.frame();
    if !(2..=8192).contains(&bounds.len()) {
        return None;
    }
    let commands = frame.instances.get(bounds.clone())?;
    let [x, y, w, h] = commands[0].rect;
    if ![x, y, w, h].into_iter().all(f32::is_finite) || w < 16. || h < 16. {
        return None;
    }
    let src = Rect::new(x, y, w, h);
    let scale = (MAX_WIDTH as f32 / w).min(MAX_HEIGHT as f32 / h).min(1.);
    let width = (math::round(w * scale) as usize).clamp(1, MAX_WIDTH);
    let height = (math::round(h * scale) as usize).clamp(1, MAX_HEIGHT);
    let count = width * height;
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(count).ok()?;
    pixels.resize(count, 0xff000000);
    let dst = Rect::new(0., 0., width as f32, height as f32);
    let mut scratch = Vec::new();
    let mut preview = frame.previews.partition_point(|v| v.position < bounds.start);
    let none = |_: f32, _: f32| Px::default();
    for (n, cmd) in commands.iter().enumerate() {
        let pos = n + bounds.start;
        let surface = frame.previews.get(preview).filter(|v| v.position == pos);
        preview += usize::from(surface.is_some());
        let Some(item) = thumbnail::transform(local_paint(*cmd), src, dst) else {
            continue;
        };
        let rect = inst_bounds(&item).intersect(&dst);
        if rect.is_empty() {
            continue;
        }
        if let Some(surface) = surface {
            let [x, y, w, h] = item.rect;
            let card = [x, y, w, h].map(|v| math::round(v) as i32);
            let clip = item.clip.map(|v| math::round(v) as i32);
            let radius = math::round(surface.radius as f32 * scale) as u16;
            surface.image.blit_faded_preview(
                &mut pixels,
                (width, height, width),
                card,
                clip,
                radius,
                item.color0[3],
                (item.extra[0] > 0.).then_some((&item, 0)),
                [item.uv[0] * scale, item.uv[1] * scale],
            );
        } else {
            draw_instance(
                &item,
                &frame.segments,
                &p.fonts.atlas,
                snap_out(rect),
                &mut pixels,
                width.into(),
                &none,
                &mut scratch,
            );
        }
    }
    BitmapWallpaper::task_surface(width, height, pixels).map(Arc::new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Color, gfx::Paint};
    #[test]
    fn colored_lenses_survive_on_light_cards_and_obey_app_clips() {
        let mut painter = Painter::new();
        painter.begin_frame(320, 640, 1., Color::WHITE);
        let r = Rect::new(0., 0., 320., 640.);
        painter.rect(r, 0., Paint::Solid(Color::WHITE));
        painter.push_clip(Rect::new(0., 0., 160., 640.), 0.);
        painter.lens(
            r.center_box(180., 180.),
            12.,
            [Color::rgb_hex(0x084bec), Color::rgb_hex(0x158ece)],
            0.8,
        );
        painter.pop_clip();
        painter.backdrop(r, 0., 15., 1.);
        let end = painter.instance_count();
        painter.end_frame();
        let image = thumbnail(&painter, 0..end).unwrap();
        let (w, h) = image.dimensions();
        let data = image.native_surface(w as u32, h as u32).unwrap();
        let [_, red, _, blue] = data[(h / 2) * w + w / 2 - 20].to_be_bytes();
        assert!(blue > 195 && red < 35);
        assert_eq!(data[(h / 2) * w + w / 2 + 20] & 0xffffff, 0xffffff);
    }

    #[test]
    fn snapshot_excludes_both_overlays_and_other_windows_and_copies_bitmaps() {
        let mut painter = Painter::new();
        painter.begin_frame(640, 1480, 2., Color::BLACK);
        let r = Rect::new(0., 50., 320., 640.);
        painter.rect(r, 0., Paint::Solid(Color::rgb_hex(0xff0000)));
        let start = painter.instance_count();
        painter.rect(r, 0., Paint::Solid(Color::WHITE));
        let source = BitmapWallpaper::from_rgb24(1, 1, &[3, 207, 190]).unwrap();
        let source = Arc::new(source);
        painter.media_card(r.center_box(120., 120.), 0., Color::BLACK, (1, source.clone()));
        let end = painter.instance_count();
        painter.rect(r, 0., Paint::Solid(Color::BLACK));
        painter.end_frame();
        let image = thumbnail(&painter, start..end).unwrap();
        let (w, h) = image.dimensions();
        assert!(w <= MAX_WIDTH && h <= MAX_HEIGHT);
        let px = image.native_surface(w as u32, h as u32).unwrap();
        assert_eq!(px[w * h / 2 + w / 2] & 0xffffff, 0x03cfbe);
        assert_eq!(px[w * 8 + 8] & 0xffffff, 0xffffff);
        painter.begin_frame(320, 720, 1., Color::BLACK);
        assert_eq!(Arc::strong_count(&source), 1);
        assert!(thumbnail(&painter, start..end).is_none());
        assert!(thumbnail(&painter, 0..8193).is_none());
    }
}
