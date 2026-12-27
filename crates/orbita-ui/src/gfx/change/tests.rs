use super::*;
use crate::{
    Color,
    gfx::{Frame, Paint, Painter, soft::SoftRenderer},
};
use alloc::{sync::Arc, vec, vec::Vec};

const W: u32 = 360;
const H: u32 = 248;
const STRIDE: usize = W as usize + 11;
const LEN: usize = STRIDE * H as usize;

fn image(w: usize, h: usize, regions: &[[usize; 4]]) -> Arc<BitmapWallpaper> {
    let mut px = vec![0xff345678; w * h];
    for &[x, y, width, height] in regions {
        for row in y..y + height {
            px[row * w + x..row * w + x + width].fill(0xffed3050);
        }
    }
    Arc::new(BitmapWallpaper::task_surface(w, h, px).unwrap())
}

#[test]
fn exact_bounds_include_disjoint_edits_and_reject_unsafe_surfaces() {
    let a = image(81, 60, &[]);
    let b = image(81, 60, &[[41, 5, 1, 1], [1, 23, 3, 10], [50, 42, 31, 1]]);
    let delta = WindowChange::between(1, &a, 2, &b).unwrap();
    assert_eq!(delta.pixels, [1, 5, 81, 43]);
    assert!(WindowChange::between(2, &a, 2, &b).is_none());
    assert!(WindowChange::between(2, &a, 3, &image(80, 60, &[])).is_none());
    assert!(WindowChange::between(2, &a, 3, &image(81, 60, &[[0, 0, 81, 60]])).is_none());
    let rgba = BitmapWallpaper::from_canvas_rgba(81, 60, &vec![0; 81 * 60 * 4]).unwrap();
    assert!(WindowChange::between(1, &a, 2, &rgba).is_none());
    assert!(WindowChange::between(1, &rgba, 2, &a).is_none());
}

#[test]
fn every_contributing_bilinear_tap_is_in_the_projected_interval() {
    for src in [1, 2, 3, 17, 81, 176] {
        for dest in [1, 7, 81, 176, 519] {
            for scale in [dest as f32 / src as f32, 1.324, 2.75] {
                for pixel in 0..src {
                    let (lo, hi) = extent(pixel, pixel + 1, dest, src, scale);
                    assert!(lo <= hi && hi <= dest);
                    for i in 0..dest {
                        let (a, b, weight) = crate::gfx::bitmap::sample_axis(i, dest, src, scale);
                        if a == pixel || (weight > 0 && b == pixel) {
                            assert!((lo..hi).contains(&i));
                        }
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Scene {
    owner: u64,
    card: Rect,
    clip: Rect,
    alpha: f32,
    cursor: f32,
    cursor_below: bool,
    twice: bool,
}

impl Scene {
    fn new(card: Rect) -> Self {
        Self {
            owner: 77,
            card,
            clip: Rect::new(1., 1., 358., 246.),
            alpha: 1.,
            cursor: 87.,
            cursor_below: false,
            twice: false,
        }
    }

    fn draw(
        &self,
        p: &mut Painter,
        seq: usize,
        surface: &Arc<BitmapWallpaper>,
        delta: Option<WindowChange>,
    ) -> Frame {
        p.begin_frame(W, H, 1., Color::BLACK);
        p.rect(
            Rect::new(7., 8., 345., 222.),
            0.,
            Paint::Solid(Color::WHITE),
        );
        let cursor = |p: &mut Painter| {
            p.rect(
                Rect::new(self.cursor, 55., 24., 44.),
                4.,
                Paint::Solid(Color::BLACK),
            )
        };
        if self.cursor_below {
            cursor(p);
        }
        p.push_clip(self.clip, 4.);
        p.push_opacity(self.alpha);
        p.window_frame(self.owner, self.card, seq, surface, delta);
        if self.twice {
            p.window_frame(self.owner, self.card, seq, surface, delta);
        }
        p.pop_opacity();
        p.pop_clip();
        if !self.cursor_below {
            cursor(p);
        }
        let current = p.end_frame();
        let mut frame = Frame::new(0, 0);
        frame.clone_from(current);
        assert_eq!(frame.window_change.is_some(), delta.is_some());
        frame
    }
}

fn paint(renderer: &mut SoftRenderer, dst: &mut [u32], frame: &Frame, p: &Painter) -> Vec<Rect> {
    let damage = renderer.render(frame, &p.fonts.atlas, dst, STRIDE);
    let mut reference = vec![0xaced; LEN];
    SoftRenderer::new(W, H).render(frame, &p.fonts.atlas, &mut reference, STRIDE);
    if let Some(k) = reference.iter().zip(dst.iter()).position(|(a, b)| a != b) {
        panic!(
            "different pixel at {},{} in {:?} with {damage:?}",
            k % STRIDE,
            k / STRIDE,
            frame.window_change
        );
    }
    damage
}

fn area(damage: &[Rect]) -> f32 {
    damage.iter().map(|r| r.w * r.h).sum()
}

#[test]
fn local_updates_and_changed_overlays_match_full_repaint_including_padding() {
    let mut p = Painter::new();
    for card in [
        Rect::new(10., 9., 320., 202.),
        Rect::new(10., 16., 275., 165.),
        Rect::new(0., 0., 350., 232.),
        Rect::new(-29., -42., 378., 355.),
        Rect::new(2., 7., 221., 96.),
    ] {
        let mut scene = Scene::new(card);
        let mut renderer = SoftRenderer::new(W, H);
        let mut dst = vec![0xaced; LEN];
        let mut prev = image(320, 202, &[]);
        let first = scene.draw(&mut p, 1, &prev, None);
        assert_eq!(
            area(&paint(&mut renderer, &mut dst, &first, &p)),
            (W * H) as f32
        );
        let mut edits = Vec::new();
        for (index, pixels) in [
            [148, 88, 8, 11],
            [319, 201, 1, 1],
            [0, 0, 3, 8],
            [18, 83, 1, 7],
            [74, 54, 91, 4],
            [150, 100, 1, 1],
        ]
        .into_iter()
        .enumerate()
        {
            if index == 3 {
                scene.cursor = 170.;
            }
            edits.push(pixels);
            let next = image(320, 202, &edits);
            let delta = WindowChange::between(index + 1, &prev, index + 2, &next).unwrap();
            let frame = scene.draw(&mut p, index + 2, &next, Some(delta));
            let damage = paint(&mut renderer, &mut dst, &frame, &p);
            if index == 0 {
                assert!(!damage.is_empty());
            }
            assert!(
                area(&damage) < card.w * card.h * 0.25,
                "unexpected {damage:?}"
            );
            prev = next;
        }
        let delta = WindowChange::between(7, &prev, 8, &prev).unwrap();
        let mut same = scene.draw(&mut p, 8, &prev, Some(delta));
        assert!(paint(&mut renderer, &mut dst, &same, &p).is_empty());
        same.reset(W, H, [0.; 4]);
        assert!(same.window_change.is_none());
    }
}

#[test]
fn geometry_identity_reordering_duplicates_or_a_skipped_generation_fall_back() {
    let mut p = Painter::new();
    let scene = Scene::new(Rect::new(10., 9., 320., 202.));
    let before = image(320, 202, &[]);
    let after = image(320, 202, &[[148, 88, 8, 11]]);
    for (prior, next) in [
        (2, scene),
        (1, Scene { owner: 88, ..scene }),
        (
            1,
            Scene {
                card: Rect::new(16., 2., 311., 189.),
                ..scene
            },
        ),
        (
            1,
            Scene {
                clip: Rect::new(19., 21., 199., 165.),
                ..scene
            },
        ),
        (
            1,
            Scene {
                alpha: 0.7,
                ..scene
            },
        ),
        (
            1,
            Scene {
                cursor_below: true,
                ..scene
            },
        ),
        (
            1,
            Scene {
                twice: true,
                ..scene
            },
        ),
    ] {
        let mut renderer = SoftRenderer::new(W, H);
        let mut dst = vec![0xaced; LEN];
        let first = scene.draw(&mut p, 1, &before, None);
        paint(&mut renderer, &mut dst, &first, &p);
        let delta = WindowChange::between(prior, &before, 3, &after).unwrap();
        let current = next.draw(&mut p, 3, &after, Some(delta));
        let damage = paint(&mut renderer, &mut dst, &current, &p);
        assert!(area(&damage) >= 30000., "unexpected {damage:?}");
    }
}
