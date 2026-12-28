//! Reuse lower layers when a large foreground surface moves. The cache has
//! one rectangular valid region per worker, independent of the target pitch.
//! Its optional hole is covered by the frontmost opaque window. Only newly
//! exposed strips of that hole need the lower display list on the next move.
use super::{Frame, Kind, Rect, Rows, SoftRenderer, Vec, outside_core};
use super::window::{Repairs, changed_spans};
use core::ops::Range;

const MIN_AREA: f32 = 48.0 * 1024.0;

/// A software backdrop reads the cached wallpaper, not the windows under
/// it. When the entire suffix starting at an opaque edge strip is unchanged,
/// a moving window shadow cannot affect any visible pixel of the strip.
/// Reject animated, clipped or rounded coverage and reordered overlays.
pub(super) fn visible_rows(
    frame: &Frame,
    background: Option<(usize, usize)>,
    old: &[u64],
    new: &[u64],
    screen: Rect,
) -> Rect {
    let Some((0, start)) = background else { return screen };
    let mut visible = screen;
    let suffix = old.iter().rev().zip(new.iter().rev()).take_while(|(a, b)| a == b);
    for ((i, inst), _) in frame.instances.iter().enumerate().skip(start).rev().zip(suffix) {
        if inst.params[0] != Kind::Backdrop as u32 as f32 || inst.params[2] > 0. || inst.color0[3] != 1. {
            continue;
        }
        let bounds = super::inst_bounds(inst).intersect(&screen);
        if bounds.x != 0. || bounds.w != screen.w || bounds.is_empty()
            || !super::fully_covered_rect(inst, bounds)
            || frame.previews.iter().any(|p| p.position == i)
        {
            continue;
        }
        if bounds.y == 0. {
            let top = visible.y.max(bounds.bottom());
            visible.h = (visible.bottom() - top).max(0.);
            visible.y = top;
        } else if bounds.bottom() == screen.bottom() {
            visible.h = (visible.bottom().min(bounds.y) - visible.y).max(0.);
        }
    }
    visible
}

/// Replay a moving front surface, or a full-screen fade over a window,
/// using the lower display list and its changes as the retained prefix.
pub(super) fn stable_prefix(
    frame: &Frame,
    background: Option<(usize, usize)>,
    old: &[u64],
    new: &[u64],
) -> Option<(usize, usize)> {
    let offset = match background {
        None => 0,
        Some((0, end)) => end,
        _ => return None,
    };
    // A changing full-screen tint forces full damage, including the dock
    // and top bar. Retain the scene immediately before the tint. Retained
    // still repairs every changed lower command, including a moving window.
    // The tint, sheet and pointer are composited anew over those pixels.
    if let Some(window) = &frame.foreground {
        let screen = Rect::new(0., 0., frame.width as f32, frame.height as f32);
        for (split, pair) in frame.instances.windows(2).enumerate().skip(window.end.max(offset)) {
            let (tint, shadow) = (&pair[0], &pair[1]);
            if shadow.params[0] == Kind::Shadow as u32 as f32
                && shadow.grad0[2] * shadow.grad0[3] >= MIN_AREA
                && tint.params[0] == Kind::Rect as u32 as f32
                && tint.grad0[0] == 0. && tint.params[1] == 0. && tint.extra[3] == 0.
                && tint.color0[3] > 0. && tint.color0[3] < 1.
                && super::fully_covered_rect(tint, screen)
                && !frame.previews.iter().any(|p| p.position == split)
            {
                return Some((split, split - offset));
            }
        }
    }
    // At 150% scale the dock and wide popups can exceed MIN_AREA. They
    // are painted after the window and must not become the cache split:
    // their "stable" prefix would include the moving window itself.
    let limit = frame.foreground.as_ref().map_or(frame.instances.len(), |r| r.start.saturating_add(1));
    let mut layers = frame
        .instances
        .iter()
        .enumerate()
        .take(limit)
        .skip(offset)
        .rev()
        .filter(|(_, i)| {
            i.params[0] == Kind::Shadow as u32 as f32 && i.grad0[2] * i.grad0[3] >= MIN_AREA
        });
    let (end, _) = layers.next()?;
    layers.next()?;
    let count = end - offset;
    // A changing label behind a moving window may perturb the prefix.
    // A retained layer can repair that span without discarding all rows.
    let explicit = frame.foreground.as_ref().is_some_and(|r| r.start == end);
    (explicit || old.get(..count)? == new.get(..count)?).then_some((end, count))
}

#[derive(Default)]
pub(super) struct Retained {
    pixels: Vec<u32>,
    order: Vec<u64>,
    bounds: Vec<Rect>,
    valid: Rect,
    hidden: Rect,
    dimensions: (usize, usize, usize),
    background: (u32, Option<u32>, u32, usize),
}

impl Retained {
    // Only the old hole can contain unknown pixels within a valid lower
    // layer. Do not discard the opposite edge on every direction change.
    // If a translation exposes a narrow strip, prepare a few more columns
    // or rows with the same display-list traversal, inside the opaque core.
    fn uncovered_next(&self, covered: Rect, changed: bool) -> Rect {
        if changed || covered.is_empty() || self.hidden.is_empty()
            || self.valid.intersect(&covered) != covered
        {
            return covered;
        }
        let mut hole = covered.intersect(&self.hidden);
        let step = |delta: f32, size: f32| {
            if delta > 0. && delta < 24. && size > 96. { 24. } else { 0. }
        };
        if hole.is_empty() { return Rect::ZERO; }
        let left = step(hole.x - self.hidden.x, hole.w);
        let right = step(self.hidden.right() - hole.right(), hole.w);
        let top = step(hole.y - self.hidden.y, hole.h);
        let bottom = step(self.hidden.bottom() - hole.bottom(), hole.h);
        hole.x += left;
        hole.w -= left + right;
        hole.y += top;
        hole.h -= top + bottom;
        hole
    }

    pub(super) fn compose(
        &mut self,
        renderer: &SoftRenderer,
        area: Rect,
        target: &mut [u32],
        rows: Rows,
        height: usize,
        pixel_budget: usize,
        mut paint: impl FnMut(&mut [u32], Rect, Range<usize>),
        frame: &Frame,
    ) {
        let total = frame.instances.len();
        let Some((split, count)) = renderer.layer_end else {
            self.valid = Rect::ZERO;
            self.hidden = Rect::ZERO;
            paint(target, area, 0..total);
            return;
        };
        let width = renderer.width as usize;
        // Thin bands at the ends of a large shadow still overlap several
        // lower windows. Keep them cached even for short exposed strips.
        if area.w * area.h < 8192. || width.saturating_mul(renderer.height as usize) > pixel_budget
        {
            paint(target, area, 0..total);
            return;
        }
        let dimensions = (width, rows.first, height);
        let background = (
            renderer.cache_key,
            renderer.previous_clear,
            renderer.atlas_gen,
            renderer.background_generation,
        );
        let prefix = &renderer.prev_order[..count];
        if self.dimensions != dimensions || self.background != background {
            self.valid = Rect::ZERO;
            self.hidden = Rect::ZERO;
            let len = width * height;
            if self
                .pixels
                .try_reserve_exact(len.saturating_sub(self.pixels.len()))
                .is_err()
            {
                paint(target, area, 0..total);
                return;
            }
            self.pixels.resize(len, 0);
            self.dimensions = dimensions;
            self.background = background;
        }
        let overlap = area.intersect(&self.valid);
        // Never infer opacity from a shadow alone. A translated surface is
        // eligible only if its actual solid fill and clip prove coverage.
        let hidden = renderer.foreground.as_ref()
            .filter(|s| s.start == split)
            .map_or(Rect::ZERO, |s| area.intersect(&s.opaque));
        let exposed = overlap.intersect(&self.hidden);
        let changed = self.order != prefix;
        let mut repair = Repairs::default();
        if changed {
            if self
                .order
                .try_reserve_exact(count.saturating_sub(self.order.len()))
                .is_err()
                || self
                    .bounds
                    .try_reserve_exact(count.saturating_sub(self.bounds.len()))
                    .is_err()
            {
                paint(target, area, 0..total);
                return;
            }
            let bounds = |key: &u64| renderer.prev[key].bounds;
            if !overlap.is_empty() {
                let mut add = |r: Rect| {
                    if r.is_empty() { return; }
                    let r = super::snap_out(r.inset(-1.)).intersect(&overlap);
                    // changed=true records this entire hidden core as
                    // missing until it is actually exposed again.
                    if !r.is_empty() && r.intersect(&hidden) != r { repair.add(r); }
                };
                if self.order.len() == count {
                    // Distant labels can change without altering any
                    // intervening commands. A reorder is still covered by
                    // the old AND new bounds at every changed index.
                    for (i, (old, new)) in self.order.iter().zip(prefix).enumerate() {
                        if old != new {
                            add(self.bounds[i]);
                            add(bounds(new));
                        }
                    }
                } else {
                    let (old, new) = changed_spans(&self.order, prefix, |a, b| a == b);
                    for &r in &self.bounds[old] { add(r); }
                    for key in &prefix[new] { add(bounds(key)); }
                }
            }
            self.order.clear();
            self.order.extend_from_slice(prefix);
            self.bounds.clear();
            self.bounds.extend(prefix.iter().map(bounds));
        }
        let copy = |rect: Rect, dst: &mut [u32], out: Rows, src: &[u32], input: Rows| {
            let (x, end) = (rect.x as usize, rect.right() as usize);
            for y in rect.y as usize..rect.bottom() as usize {
                dst[out.at(y) + x..out.at(y) + end]
                    .copy_from_slice(&src[input.at(y) + x..input.at(y) + end]);
            }
        };
        let cache_rows = Rows {
            first: rows.first,
            stride: width,
        };
        // A tint split is a full-coverage plain rectangle over the entire
        // desktop (see stable_prefix). Repair the undimmed cache first. When
        // restoring a large repeated area we can then apply the new shade
        // directly, without copying stale pixels and rereading every row.
        let tint = if overlap == area && hidden.is_empty() && area.w * area.h >= 131_072.
            && frame.foreground.as_ref().is_some_and(|window| split >= window.end)
            && let Some(i) = frame.instances.get(split)
            && i.params[0] == Kind::Rect as u32 as f32 && i.color0[3] > 0.0005
        {
            Some(super::Px::premul(i.color0))
        } else {
            None
        };
        if tint.is_none() && !overlap.is_empty() {
            // These pixels are overwritten by an opaque window later in
            // this same pass. Avoid loading the stale interior into cache
            // lines and writing the whole surface twice on every move.
            let covered = hidden.intersect(&overlap);
            let mut restore = |r| copy(r, target, rows, &self.pixels, cache_rows);
            if covered.is_empty() {
                restore(overlap);
            } else {
                outside_core(overlap, covered, restore);
            }
        }
        let next_hole = self.uncovered_next(hidden, changed);
        let mut fill = |rect: Rect| {
            let mut visible = |r| {
                if tint.is_some() && rows.stride == width {
                    // The display pass below will replace the entire output
                    // area. Repair the matching packed cache in place instead
                    // of first using the display buffer as a staging surface.
                    paint(&mut self.pixels, r, 0..split);
                } else {
                    paint(target, r, 0..split);
                    copy(r, &mut self.pixels, cache_rows, target, rows);
                }
            };
            let covered = rect.intersect(&next_hole);
            if covered.is_empty() {
                visible(rect);
            } else {
                outside_core(rect, covered, visible);
            }
        };
        if overlap.is_empty() {
            fill(area);
        } else {
            outside_core(area, overlap, &mut fill);
            if !exposed.is_empty() {
                fill(exposed);
            }
            for &r in repair.areas() { fill(r); }
        }
        // Preserve previously exposed rows across direction reversals only
        // if the union is a solid rectangle without missing corner pixels.
        self.valid = if !changed
            && !overlap.is_empty()
            && (self.hidden.is_empty() || self.hidden == exposed)
            && ((self.valid.y == area.y && self.valid.h == area.h)
                || (self.valid.x == area.x && self.valid.w == area.w))
        {
            self.valid.union(&area)
        } else {
            area
        };
        self.hidden = next_hole;
        if let Some(tint) = tint {
            // The lower cache must keep the original colors for the next
            // alpha value and for the first frame after the menu closes.
            super::restore_tinted(tint, area, target, rows, &self.pixels, cache_rows);
            paint(target, area, split + 1..total);
        } else {
            paint(target, area, split..total);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Color, Vec2,
        gfx::{Paint, Painter, Shadow, soft::RasterScratch},
        shell::{Wallpaper, wallpaper::PreviewCache},
        tokens::text,
    };
    use alloc::vec;

    #[test]
    fn prefilled_strips_survive_reversal_until_a_lower_layer_changes() {
        let mut cache = Retained {
            valid: Rect::new(10., 20., 1200., 300.),
            hidden: Rect::new(140., 40., 800., 220.),
            ..Retained::default()
        };
        let first = Rect::new(143., 40., 800., 220.);
        cache.hidden = cache.uncovered_next(first, false);
        assert_eq!(cache.hidden, Rect::new(167., 40., 773., 220.));
        for x in [149., 162., 151., 140.] {
            assert_eq!(cache.uncovered_next(Rect::new(x, 40., 800., 220.), false), cache.hidden);
        }
        assert_eq!(cache.uncovered_next(first, true), first);
        let outside = Rect::new(180., 40., 1200., 220.);
        assert_eq!(cache.uncovered_next(outside, false), outside);
        let below = cache.uncovered_next(Rect::new(143., 44., 800., 220.), false);
        assert_eq!((below.y, below.bottom()), (68., 260.));
    }

    #[test]
    fn only_an_unchanged_wallpaper_backdrop_can_hide_a_moving_lower_layer() {
        let (w, h) = (440, 240);
        let mut p = Painter::new();
        let mut renderer = SoftRenderer::new(w, h);
        let mut actual = vec![0; (w * h) as usize];
        let mut expected = actual.clone();
        for i in 0..7 {
            p.begin_frame(w, h, 1., Color::BLACK);
            p.begin_cached(42);
            p.rect(Rect::new(0., 0., 440., 240.), 0., Paint::Solid(Color::BLACK));
            p.end_cached();
            p.rect(Rect::new(80. + i as f32 * 8., 9., 50., 80.), 0., Paint::Solid(Color::WHITE));
            if i == 3 || i == 4 { p.push_opacity(0.55); }
            p.backdrop(Rect::new(0., 0., 440., 38.), if i >= 5 { 8. } else { 0. }, 20., 1.);
            if i == 3 || i == 4 { p.pop_opacity(); }
            let x = if i < 2 { 22. } else { 32. };
            p.rect(Rect::new(x, 12., 16., 16.), 2., Paint::Solid(Color::WHITE));
            p.end_frame();
            let (frame, atlas) = (p.frame(), &p.fonts.atlas);
            let damage = renderer.render(frame, atlas, &mut actual, w as usize);
            SoftRenderer::new(w, h).render(frame, atlas, &mut expected, w as usize);
            assert!(actual == expected, "frame {i}");
            assert_eq!(damage.iter().all(|r| r.y >= 38.), i == 1, "frame {i}");
        }
    }

    #[test]
    fn full_screen_fade_repairs_the_moving_window_without_replaying_the_whole_desktop() {
        for stride in [772, 779] {
            check_full_screen_fade(stride);
        }
    }

    fn check_full_screen_fade(stride: usize) {
        let (w, h) = (772, 432);
        let mut p = Painter::new();
        let mut renderer = SoftRenderer::new(w, h);
        let mut actual = vec![7; stride * h as usize];
        let mut expected = actual.clone();
        let mut trial = actual.clone();
        let mut retained = Retained::default();
        let shadow = Shadow::new(0., 3., 12., -1., Color::BLACK);
        for (step, alpha) in [0.9, 0.72, 0.54, 0.32, 0.71, 0.42, 0.2, 0.1, 0.].into_iter().enumerate() {
            p.begin_frame(w, h, 1., Color::BLACK);
            let key = if step < 5 { 91 } else { 92 };
            p.begin_cached(key);
            p.rect(p.screen, 0., Paint::Solid(if key == 91 { Color::BLACK } else { Color::WHITE }));
            p.end_cached();
            let start = p.instance_count();
            let window = Rect::new(116.5 + step as f32 * 1.5, 69.25, 275., 189.);
            p.push_opacity(1. - alpha);
            p.shadow(window, 16., shadow);
            p.rect(window, 16., Paint::Solid(Color::WHITE));
            p.pop_opacity();
            p.window_surface(start);
            p.rect(Rect::new(0., 0., 772., 31.), 0., Paint::Solid(Color::hex(0x2277bb88)));
            if step == 3 {
                p.rect(Rect::new(661., 12., 38., 16.), 3., Paint::Solid(Color::WHITE));
            }
            let split = p.instance_count();
            if alpha > 0. {
                p.push_opacity(alpha);
                p.rect(p.screen, 0., Paint::Solid(Color::hex(0x03091765)));
                let menu = Rect::new(211., 92.25 + step as f32, 326., 225.);
                p.shadow(menu, 19., shadow);
                p.rect(menu, 19., Paint::Solid(Color::hex(0x73a8e5ac)));
                p.pop_opacity();
            }
            p.rect(Rect::new(42. + step as f32, 71., 8., 12.), 2., Paint::Solid(Color::WHITE));
            p.end_frame();
            let (frame, atlas) = (p.frame(), &p.fonts.atlas);
            let damage = renderer.render(frame, atlas, &mut actual, stride);
            SoftRenderer::new(w, h).render(frame, atlas, &mut expected, stride);
            assert!(actual == expected, "frame {step}");
            assert_eq!(damage, [p.screen]);
            let active = !matches!(step, 0 | 5) && alpha > 0.;
            assert_eq!(renderer.layer_end, active.then_some((split, split - 1)));
            let mut replay = 0.;
            retained.compose(&renderer, p.screen, &mut trial, stride.into(), h as usize, usize::MAX,
                |_, area, commands| {
                    if commands.start == 0 { replay += area.w * area.h; }
                }, frame);
            if matches!(step, 2 | 3 | 4 | 7) {
                assert!(replay >= window.w * window.h && replay < p.screen.w * p.screen.h * 0.4);
            }
        }
    }

    #[test]
    fn foreground_split_precedes_large_shell_overlays_at_fractional_scale() {
        let mut p = Painter::new();
        p.begin_frame(3440, 1440, 1.5, Color::BLACK);
        let shadow = Shadow::new(0., 5., 20., -1., Color::BLACK);
        let back = Rect::new(700., 100., 360., 420.);
        p.shadow(back, 18., shadow);
        p.rect(back, 18., Paint::Solid(Color::BLACK));
        let front = Rect::new(370., 68., 360., 420.);
        let split = p.instance_count();
        p.shadow(front, 18., shadow);
        p.rect(front, 18., Paint::Solid(Color::WHITE));
        p.window_surface(split);
        let dock = Rect::new(928., 884., 436., 64.);
        p.shadow(dock, 16., shadow);
        p.rect(dock, 16., Paint::Solid(Color::BLACK));
        p.end_frame();
        let frame = p.frame();
        let order = vec![0; frame.instances.len()];
        assert_eq!(stable_prefix(frame, Some((0, 0)), &[], &order), Some((split, split)));
    }

    #[test]
    fn ultrawide_band_caches_follow_heap_budget_without_changing_pixels() {
        let (width, height, stride, lines) = (3440, 1440, 3447, 31);
        let mut p = Painter::new();
        let mut renderer = SoftRenderer::new(width, height);
        let mut cached = RasterScratch::for_desktop(192 << 20);
        let mut limited = RasterScratch::for_desktop(32 << 20);
        let mut actual = vec![0xdeadbeef; stride * lines];
        let mut expected = actual.clone();
        let shadow = Shadow::new(0., 4., 18., -2., Color::BLACK);
        for x in [150., 180., 320., 151.] {
            p.begin_frame(width, height, 1., Color::BLACK);
            let back = Rect::new(24., 15., 2900., 1100.);
            p.shadow(back, 12., shadow);
            p.rect(back, 12., Paint::Solid(Color::rgb_hex(0x264154)));
            let start = p.instance_count();
            let front = Rect::new(x, 60., 2400., 920.);
            p.shadow(front, 12., shadow);
            p.rect(front, 12., Paint::Solid(Color::WHITE));
            p.window_surface(start);
            p.end_frame();
            let (frame, atlas) = (p.frame(), &p.fonts.atlas);
            let damage = renderer.prepare_frame(frame, atlas);
            renderer.paint_rows(frame, atlas, &damage, 180, &mut actual, stride, &mut cached);
            renderer.paint_rows(frame, atlas, &damage, 180, &mut expected, stride, &mut limited);
            assert!(expected == actual);
            assert_eq!(cached.layer.pixels.len(), width as usize * lines);
            assert!(limited.layer.pixels.is_empty());
        }
        assert!(cached.take_window_stats().0 > 0);
        assert_eq!(limited.take_window_stats(), (0, 0));
    }

    #[test]
    fn newly_exposed_strips_replay_hidden_edits_on_moves_fades_and_reversals() {
        let (w, h, split, stride) = (546, 321, 147, 553);
        let mut p = Painter::new();
        let mut renderer = SoftRenderer::new(w, h);
        let mut actual = vec![0; stride * h as usize];
        let mut expected = actual.clone();
        let (mut upper, mut lower) = (RasterScratch::default(), RasterScratch::default());
        let shadow = Shadow::new(0., 4., 18., -2., Color::BLACK);
        for (i, (x, y, opaque)) in [
            (36., 20., true), (44., 34., true), (47., 38., true),
            (178., 71., true), (120., 47., true), (65., 19., false),
            (39., 38., true), (39., 39., true), (76., 50., false),
        ].into_iter().enumerate() {
            p.begin_frame(w, h, 1., Color::rgb_hex(0x284160));
            let back = Rect::new(9., 14., 500., 280.);
            p.shadow(back, 12., shadow);
            p.rect(back, 12., Paint::linear(61., Color::BLACK, Color::WHITE));
            let changes = if i < 2 { Color::WHITE } else { Color::rgb_hex(0xd92f5c) };
            p.rect(Rect::new(107., 95., 61., 112.), 9., Paint::Solid(changes));
            let start = p.instance_count();
            let front = Rect::new(x, y, 332., 213.);
            p.shadow(front, 18., shadow);
            let color = if opaque { Color::WHITE } else { Color::hex(0x99bbdd77) };
            p.rect(front, 18., Paint::Solid(color));
            p.window_surface(start);
            p.end_frame();
            let (frame, atlas) = (p.frame(), &p.fonts.atlas);
            let damage = renderer.prepare_frame(frame, atlas);
            let (a, b) = actual.split_at_mut(stride * split);
            renderer.paint_rows(frame, atlas, &damage, 0, a, stride, &mut upper);
            renderer.paint_rows(frame, atlas, &damage, split, b, stride, &mut lower);
            SoftRenderer::new(w, h).render(frame, atlas, &mut expected, stride);
            let mismatch = actual.iter().zip(&expected).position(|(a, b)| a != b);
            assert!(mismatch.is_none(), "frame {i} pixel {mismatch:?}");
            if i > 0 {
                for band in [&upper, &lower] {
                    assert_eq!(!band.layer.hidden.is_empty(), opaque, "frame {i}");
                }
            }
        }
    }

    #[test]
    fn distant_lower_updates_skip_the_unchanged_middle_and_reveal_hidden_edits() {
        let (w, h) = (748u32, 394u32);
        let mut renderer = SoftRenderer::new(w, h);
        let mut p = Painter::new();
        let mut cache = Retained::default();
        let mut scratch = RasterScratch::default();
        let mut pixels = vec![0; w as usize * h as usize];
        let mut expected = pixels.clone();
        let mut mock = pixels.clone();
        let shadow = Shadow::new(0., 2., 12., -1., Color::BLACK);
        // Keep the foreground moving while changing the labels so its
        // opaque core still hides the middle edit on the second frame.
        for (i, x) in [197., 199., 386., 146., 197.].into_iter().enumerate() {
            p.begin_frame(w, h, 1., Color::BLACK);
            let back = Rect::new(10., 8., 723., 372.);
            p.shadow(back, 12., shadow);
            p.rect(back, 12., Paint::Solid(Color::WHITE));
            let color = Color::rgb_hex(if i == 0 { 0x124838 } else { 0xfe7112 });
            p.rect(Rect::new(27., 25., 14., 14.), 1., Paint::Solid(color));
            p.rect(Rect::new(92., 56., 552., 274.), 12., Paint::Solid(Color::BLACK));
            p.rect(Rect::new(247., 130., 28., 26.), 1., Paint::Solid(color));
            p.rect(Rect::new(681., 353., 14., 14.), 1., Paint::Solid(color));
            let start = p.instance_count();
            let panel = Rect::new(x, 70., 305., 219.);
            p.shadow(panel, 9., shadow);
            p.rect(panel, 9., Paint::Solid(Color::WHITE));
            p.window_surface(start);
            p.end_frame();
            let (frame, atlas) = (p.frame(), &p.fonts.atlas);
            let damage = renderer.prepare_frame(frame, atlas);
            let mut lower_area = 0.;
            cache.compose(&renderer, p.screen, &mut mock, Rows { first: 0, stride: w as usize },
                h as usize, usize::MAX, |_, r, commands| {
                    if commands.start == 0 { lower_area += r.w * r.h; }
                }, frame);
            if i == 1 { assert!(lower_area > 0. && lower_area < 4096., "area {lower_area}"); }
            renderer.paint_rows(frame, atlas, &damage, 0, &mut pixels, w as usize, &mut scratch);
            SoftRenderer::new(w, h).render(frame, atlas, &mut expected, w as usize);
            assert!(pixels == expected, "step {i}");
        }
    }

    #[test]
    fn small_label_changes_repair_a_moving_prefix_across_direction_reversals() {
        let (w, h) = (560usize, 277usize);
        let mut painter = Painter::new();
        let mut fast = SoftRenderer::new(w as u32, h as u32);
        let mut slow = SoftRenderer::new(w as u32, h as u32);
        let mut actual = vec![0; w * h];
        let mut oracle = actual.clone();
        let mut scratch = [RasterScratch::default(), RasterScratch::default()];
        let shadow = Shadow::new(0., 2., 12., -1., Color::BLACK);
        for (i, x) in [38., 50., 65., 88., 108., 84., 55., 45., 66.]
            .into_iter()
            .enumerate()
        {
            painter.begin_frame(w as u32, h as u32, 1., Color::BLACK);
            let back = Rect::new(15., 14., 432., 242.);
            painter.shadow(back, 12., shadow);
            painter.rect(back, 12., Paint::Solid(Color::WHITE));
            painter.text(
                Vec2::new(55., 140.),
                &text::BODY_MD,
                if (3..6).contains(&i) {
                    "updated label"
                } else {
                    "old"
                },
                Color::BLACK,
            );
            let first = painter.instance_count();
            let window = Rect::new(x, 50., 306., 184.);
            painter.shadow(window, 10., shadow);
            painter.rect(window, 10., Paint::Solid(Color::hex(0x25397fbe)));
            painter.window_surface(first);
            painter.end_frame();
            let (frame, atlas) = (painter.frame(), &painter.fonts.atlas);
            let damage = fast.prepare_frame(frame, atlas);
            for (n, band) in actual.chunks_mut(161 * w).enumerate() {
                fast.paint_rows(frame, atlas, &damage, n * 161, band, w, &mut scratch[n]);
            }
            if i >= 1 {
                assert!(scratch.iter().all(|s| !s.layer.valid.is_empty()));
            }
            slow.force_full = true;
            slow.render(frame, atlas, &mut oracle, w);
            assert!(actual == oracle, "frame {i}");
        }
    }

    #[test]
    fn moving_translucent_window_matches_fresh_raster_in_both_bands() {
        let (width, height, stride, split) = (900, 421, 907, 193);
        let mut painter = Painter::new();
        let mut previews = PreviewCache::default();
        let mut renderer = SoftRenderer::new(width, height);
        let mut oracle = SoftRenderer::new(width, height);
        let mut upper = RasterScratch::default();
        let mut lower = RasterScratch::default();
        let mut output = vec![7; height as usize * stride];
        let mut expected = output.clone();
        let mut reuse = 0;
        let shadow = Shadow::new(1.5, 3.5, 9., 0., Color::BLACK);
        for (step, x) in [
            80., 88.5, 112., 132., 154., 232., 310., 328., 340., 371., 375., 381.,
        ]
        .into_iter()
        .enumerate()
        {
            let p = &mut painter;
            let shifted = (3..=6).contains(&step);
            let clear = if step < 8 { Color::BLACK } else { Color::WHITE };
            p.begin_frame(width, height, 1., clear);
            if step < 10 {
                p.begin_cached(1 + u32::from(step == 7));
                p.rect(
                    p.screen,
                    0.,
                    Paint::Solid(Color::hex(if step == 7 { 0xd32f24bb } else { 0x17462dcc })),
                );
                p.end_cached();
            }
            let back = Rect::new(91., 45., 501., 331.);
            p.shadow(back, 9., shadow);
            p.rect(back, 9., Paint::linear(73., Color::BLACK, Color::WHITE));
            p.text(
                Vec2::new(264., 110.),
                &text::BODY_MD,
                if shifted { "longer" } else { "one" },
                Color::WHITE,
            );
            p.wallpaper_preview(
                Rect::new(178., 158., 240., 100.),
                6.,
                Color::BLACK,
                Wallpaper::Alpine,
                &mut previews,
            );
            if step != 5 {
                let front = Rect::new(x, 42.5 + step as f32 * 2., 396., 317.);
                p.shadow(front, 12., shadow);
                p.rect(front, 12., Paint::Solid(Color::hex(0x724fc788)));
                p.noise(front, 12., 0.03);
            }
            p.end_frame();
            let (frame, atlas) = (p.frame(), &p.fonts.atlas);
            oracle.force_full = true;
            oracle.render(frame, atlas, &mut expected, stride);
            let damage = renderer.prepare_frame(frame, atlas);
            if renderer.layer_end.is_some()
                && !upper.layer.valid.is_empty()
                && !lower.layer.valid.is_empty()
            {
                reuse += 1;
            }
            let (a, b) = output.split_at_mut(split * stride);
            renderer.paint_rows(frame, atlas, &damage, 0, a, stride, &mut upper);
            renderer.paint_rows(frame, atlas, &damage, split, b, stride, &mut lower);
            if let Some(i) = output.iter().zip(&expected).position(|(a, b)| a != b) {
                panic!(
                    "step {step} at ({}, {}) got {:x}, expected {:x}",
                    i % stride,
                    i / stride,
                    output[i],
                    expected[i]
                );
            }
        }
        assert!(reuse > 0, "must exercise overlapping cached bands");
    }
}
