//! Affine replay of real, already painted window content for live dock cards.

use super::{Instance, Kind};
use crate::geom::Rect;

/// Fits a physical source rectangle into a destination without stretching.
pub(super) fn fit(source: Rect, dst: Rect) -> Option<Rect> {
    if source.is_empty() || dst.is_empty() { return None }
    let k = (dst.w / source.w).min(dst.h / source.h);
    if !k.is_finite() || k <= 0.0 { return None }
    let (w, h) = (source.w * k, source.h * k);
    Some(Rect::new(dst.x + (dst.w - w) * 0.5, dst.y + (dst.h - h) * 0.5, w, h))
}

/// Maps one supported primitive. Glyph UVs and path segment indices stay
/// unchanged because replay is limited to the same painter frame and atlas.
pub(super) fn transform(mut i: Instance, source: Rect, dst: Rect) -> Option<Instance> {
    let kind = i.params[0] as u32;
    if !matches!(kind, 0 | 2 | 3) { return None }
    let k = dst.w / source.w;
    let x = |x| dst.x + (x - source.x) * k;
    let y = |y| dst.y + (y - source.y) * k;
    let clipped = Rect::new(i.clip[0], i.clip[1], i.clip[2] - i.clip[0], i.clip[3] - i.clip[1])
        .intersect(&source);
    let bounds = Rect::new(i.rect[0], i.rect[1], i.rect[2], i.rect[3]);
    if clipped.intersect(&bounds).is_empty() { return None }
    i.rect = [x(i.rect[0]), y(i.rect[1]), i.rect[2] * k, i.rect[3] * k];
    i.clip = [x(clipped.x), y(clipped.y), x(clipped.right()), y(clipped.bottom())];
    for r in &mut i.radii { *r *= k }
    i.params[1] *= k;
    i.extra[0] *= k;
    if kind == Kind::Path as u32 {
        i.params[3] *= k;
        i.extra[2] *= k;
        i.uv[0] = x(i.uv[0]);
        i.uv[1] = y(i.uv[1]);
        i.uv[2] *= k;
    }
    if i.grad0[0] > 0.0 {
        i.grad0[1] = x(i.grad0[1]);
        i.grad0[2] = y(i.grad0[2]);
        if i.grad0[0] == 1.0 {
            i.grad1[0] = x(i.grad1[0]);
            i.grad1[1] = y(i.grad1[1]);
        } else {
            i.grad1[0] *= k;
            i.grad1[1] *= k;
        }
    }
    Some(i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_aspect_and_preserves_glyph_uv_and_clips_outside_source() {
        let src = Rect::new(100.0, 50.0, 800.0, 400.0);
        let dst = fit(src, Rect::new(10.0, 10.0, 160.0, 100.0)).unwrap();
        assert_eq!(dst, Rect::new(10.0, 20.0, 160.0, 80.0));
        let i = Instance {
            rect: [100.0, 50.0, 40.0, 20.0],
            clip: [0.0, 0.0, 1920.0, 1080.0],
            uv: [0.1, 0.3, 0.2, 0.4],
            params: [Kind::Glyph as u32 as f32, 0.0, 0.0, 0.0],
            ..Default::default()
        };
        let y = transform(i, src, dst).unwrap();
        assert_eq!(y.rect, [10.0, 20.0, 8.0, 4.0]);
        assert_eq!(y.clip, [10.0, 20.0, 170.0, 100.0]);
        assert_eq!(y.uv, i.uv);
    }

    #[test]
    fn scales_strokes_and_gradients_and_drops_backdrop() {
        let src = Rect::new(50.0, 40.0, 100.0, 100.0);
        let dst = Rect::new(0.0, 0.0, 50.0, 50.0);
        let i = Instance {
            rect: [50.0, 40.0, 100.0, 100.0],
            clip: [50.0, 40.0, 150.0, 140.0],
            uv: [50.0, 40.0, 2.0, 1.0],
            seg: [11.0, 2.0, 0.0, 0.0],
            grad0: [1.0, 50.0, 40.0, 0.5],
            grad1: [150.0, 100.0, 1.0, 0.0],
            params: [Kind::Path as u32 as f32, 0.0, 0.0, 2.0],
            ..Default::default()
        };
        let j = transform(i, src, dst).unwrap();
        assert_eq!(j.seg, i.seg);
        assert_eq!(j.uv, [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(j.params[3], 1.0);
        assert_eq!(j.grad1, [50.0, 30.0, 1.0, 0.0]);
        let mut backdrop = i;
        backdrop.params[0] = Kind::Backdrop as u32 as f32;
        assert!(transform(backdrop, src, dst).is_none());
    }
}
