//! Pair the inactive theme's display-list history with its actual pixels.
use super::{Atlas, Frame, Kind, RasterScratch, SoftRenderer, Vec};
use crate::{gfx::bands::Bands, tokens::Theme};
use core::mem::swap;

/// One inactive display surface. On return to a previously displayed theme
/// the compositor compares against the last frame of that theme. Changes
/// to text, layout, z-order or the font atlas are handled by ordinary damage.
pub struct SavedScene {
    renderer: SoftRenderer,
    pixels: Vec<Vec<u32>>,
    displayed: bool,
    completed_layout: Option<u64>,
}

/// Immutable inputs for a best-effort first render of the opposite theme.
/// A preview is only a starting point for damage tracking. The real desktop
/// always supplies a new frame before any of these pixels can be displayed.
pub struct ThemePreview {
    frame: Frame,
    atlas: Atlas,
    source: Theme,
    target: Theme,
}

impl ThemePreview {
    /// A scheduling hint based on the location of large surfaces. Label
    /// updates alone should not repeatedly start background rendering.
    pub fn layout_key(frame: &Frame) -> Option<u64> {
        frame.foreground.as_ref()?;
        let mut key = 0xcbf2_9ce4_8422_2325_u64;
        for inst in &frame.instances {
            if inst.params[0] == Kind::Shadow as u32 as f32
                && inst.grad0[2] * inst.grad0[3] >= 32768.
            {
                for v in inst.grad0 {
                    key = (key ^ v.to_bits() as u64).wrapping_mul(0x0100_0000_01b3);
                }
            }
        }
        Some(key)
    }

    // Multiple tokens can share a source colour and user CSS can override
    // any of them. Never rely on this guess to decide which pixels are valid.
    fn recolor(&mut self) {
        let (from, to) = (&self.source, &self.target);
        macro_rules! palette {
            ($($name:ident),+) => {
                [ $((from.$name.to_array(), to.$name.to_array())),+ ]
            };
        }
        let tokens = palette!(
            surface_base,
            surface_raised,
            surface_sunken,
            surface_overlay,
            glass_fill,
            glass_fill_strong,
            glass_fill_accent,
            glass_border,
            glass_highlight,
            stroke_subtle,
            stroke_default,
            stroke_strong,
            ink,
            ink_muted,
            ink_faint,
            on_accent,
            accent,
            accent_hover,
            accent_pressed,
            accent_deep,
            accent_text,
            accent_soft,
            accent_line,
            focus_ring,
            selection_bg,
            success,
            warning,
            danger,
            term_bg,
            term_fg,
            term_dim,
            term_red,
            term_green,
            term_yellow,
            term_blue,
            term_magenta,
            term_cyan,
            term_selection,
            term_cursor,
            cursor_fill,
            cursor_outline,
            cursor_accent_fill
        );
        let shadow_colors = |t: &Theme| {
            [
                crate::shell::window_shadow(t.mode, 0.).color.to_array(),
                crate::shell::window_shadow(t.mode, 1.).color.to_array(),
                crate::ui::Ui::menu_shadow_for(t.mode)[0].color.to_array(),
            ]
        };
        let shadows = shadow_colors(from);
        let other_shadows = shadow_colors(to);
        let panel = crate::shell::chrome::panel_tint(from).to_array();
        let other_panel = crate::shell::chrome::panel_tint(to).to_array();
        for inst in &mut self.frame.instances {
            if inst.params[0] == Kind::Shadow as u32 as f32 {
                if let Some(i) = shadows.iter().position(|&old| old == inst.color0) {
                    inst.color0 = other_shadows[i];
                }
                continue;
            }
            for color in [
                &mut inst.color0,
                &mut inst.color1,
                &mut inst.color2,
                &mut inst.border,
            ] {
                if *color == panel {
                    *color = other_panel;
                } else if color[3] > 0. {
                    if let Some((_, next)) = tokens.iter().find(|(old, _)| *old == *color) {
                        *color = *next;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Color, Rect,
        gfx::{Paint, Painter},
    };
    use alloc::vec;

    #[test]
    fn idle_snapshot_keeps_uploaded_glyphs_and_handles_nonstandard_uvs() {
        use crate::{Vec2, tokens::text};
        let mut painter = Painter::new();
        let mut uploaded = None;
        for label in ["A", "Буквы"] {
            painter.begin_frame(256, 96, 1., Color::BLACK);
            painter.text(Vec2::new(5., 14.), &text::BODY_MD, label, Color::WHITE);
            painter.end_frame();
            painter.fonts.atlas.sync_raster(&mut uploaded);
            let atlas = uploaded.as_ref().unwrap();
            let small = atlas.try_snapshot(painter.frame()).unwrap();
            assert!(small.pixels.len() < atlas.pixels.len() / 4);
            assert_eq!(small.pixels, atlas.pixels[..small.pixels.len()]);
            let mut full = vec![0; 256 * 96];
            let mut compact = full.clone();
            SoftRenderer::new(256, 96).render(painter.frame(), atlas, &mut full, 256);
            SoftRenderer::new(256, 96).render(painter.frame(), &small, &mut compact, 256);
            assert!(full == compact);
            let mut unusual = painter.frame().clone();
            unusual.instances[0].uv[3] = 1.;
            let fallback = atlas.try_snapshot(&unusual).unwrap();
            assert_eq!(fallback.pixels.len(), atlas.pixels.len());
        }
    }

    #[test]
    fn precomposed_theme_rechecks_every_edit_and_discards_interrupted_frames() {
        use crate::{
            Vec2,
            tokens::{DARK, LIGHT, text},
        };
        use core::cell::Cell;
        let mut p = Painter::new();
        let paint = |p: &mut Painter, t: Theme, key, edit| {
            p.begin_frame(240, 191, 1., t.surface_base);
            p.begin_cached(key);
            p.rect(p.screen, 0., Paint::Solid(t.surface_sunken));
            p.end_cached();
            let start = p.instance_count();
            let panel = Rect::new(20., 15., 195., 149.);
            p.shadow(panel, 14., crate::shell::window_shadow(t.mode, 1.));
            p.rect(panel, 14., Paint::Solid(t.surface_base));
            // A literal CSS colour coincides with a theme token. It must
            // stay literal when the real frame replaces the prediction.
            p.rect(
                Rect::new(25., 124., 14., 12.),
                2.,
                Paint::Solid(DARK.accent),
            );
            p.text(
                Vec2::new(34., 45.),
                &text::BODY_MD,
                if edit { "edited" } else { "old" },
                t.ink,
            );
            p.window_surface(start);
            p.end_frame();
        };
        for interrupted in [false, true] {
            paint(&mut p, LIGHT, 2, false);
            let mut saved = SavedScene::new(
                SoftRenderer::prepare_background(p.frame(), &p.fonts.atlas).unwrap(),
            );
            paint(&mut p, DARK, 1, false);
            let mut active = SoftRenderer::new(240, 191);
            let plan = Bands::new(191, 2);
            let mut output: Vec<_> = (0..plan.count())
                .map(|i| vec![0; 240 * plan.rows(i).len()])
                .collect();
            let (f, a) = (p.frame(), &p.fonts.atlas);
            let signature = ThemePreview::layout_key(f).unwrap();
            assert!(saved.needs_preview(signature));
            assert!(saved.preview(f, a, DARK, LIGHT, 2, 0).is_none());
            assert!(saved.preview(f, a, DARK, LIGHT, 3, usize::MAX).is_none());
            let job = saved.preview(f, a, DARK, LIGHT, 2, usize::MAX).unwrap();
            let checks = Cell::new(0);
            let complete = saved.precompose(job, 2, usize::MAX, || {
                checks.set(checks.get() + 1);
                interrupted && checks.get() == 3
            });
            assert_eq!(complete, !interrupted);
            assert_eq!(saved.needs_preview(signature), interrupted);
            assert!(saved.exchange_with_budget(
                2,
                &mut active,
                &mut output,
                |v| v,
                || panic!("already allocated scenes must not scan the free list")
            ));
            paint(&mut p, LIGHT, 2, true);
            let (f, a) = (p.frame(), &p.fonts.atlas);
            assert_eq!(ThemePreview::layout_key(f), Some(signature));
            let damage = active.prepare_frame(f, a);
            assert_eq!(damage == [p.screen], interrupted);
            assert!(!damage.is_empty());
            for (i, pixels) in output.iter_mut().enumerate() {
                active.paint_rows(
                    f,
                    a,
                    &damage,
                    plan.rows(i).start,
                    pixels,
                    240,
                    &mut RasterScratch::default(),
                );
            }
            let mut oracle = vec![0; 240 * 191];
            SoftRenderer::new(240, 191).render(f, a, &mut oracle, 240);
            assert!(output.concat() == oracle);
            assert!(saved.preview(f, a, LIGHT, DARK, 1, usize::MAX).is_none());
            assert!(!saved.needs_preview(signature.wrapping_add(1)));
        }
    }

    #[test]
    fn alternate_scene_retries_a_cancelled_move_and_repairs_the_next_move() {
        use crate::tokens::{DARK, LIGHT};
        let mut p = Painter::new();
        let draw = |p: &mut Painter, x: f32, theme: Theme, key| {
            p.begin_frame(390, 270, 1., theme.surface_base);
            p.begin_cached(key);
            p.rect(p.screen, 0., Paint::Solid(theme.surface_sunken));
            p.end_cached();
            let start = p.instance_count();
            let r = Rect::new(x, 30., 205., 162.);
            p.shadow(r, 12., crate::shell::window_shadow(theme.mode, 1.));
            p.rect(r, 12., Paint::Solid(theme.surface_raised));
            p.window_surface(start);
            p.end_frame();
        };
        draw(&mut p, 20., LIGHT, 2);
        let mut saved =
            SavedScene::new(SoftRenderer::prepare_background(p.frame(), &p.fonts.atlas).unwrap());
        for (x, cancel) in [(20., false), (49., true), (49., false), (55., false)] {
            draw(&mut p, x, DARK, 1);
            let key = ThemePreview::layout_key(p.frame()).unwrap();
            assert!(saved.needs_preview(key));
            let preview = saved
                .preview(p.frame(), &p.fonts.atlas, DARK, LIGHT, 2, usize::MAX)
                .unwrap();
            let checks = core::cell::Cell::new(0);
            let completed = saved.precompose(preview, 2, usize::MAX, || {
                checks.set(checks.get() + 1);
                cancel && checks.get() == 3
            });
            assert_eq!(completed, !cancel);
            assert_eq!(saved.needs_preview(key), cancel);
            if !cancel {
                draw(&mut p, x, LIGHT, 2);
                let mut expected = vec![0; 390 * 270];
                SoftRenderer::new(390, 270).render(p.frame(), &p.fonts.atlas, &mut expected, 390);
                assert!(saved.pixels.concat() == expected);
            }
        }
    }

    #[test]
    fn saved_pixels_track_each_themes_own_damage_and_fall_back_on_low_memory() {
        for free in [0, usize::MAX] {
            let record = |p: &mut Painter, key, dx: f32| {
                p.begin_frame(
                    120,
                    96,
                    1.,
                    if key == 1 { Color::WHITE } else { Color::BLACK },
                );
                p.begin_cached(key);
                p.rect(
                    Rect::new(0., 12., 98., 58.),
                    12.,
                    Paint::Solid(Color::hex(0xc5303044)),
                );
                p.end_cached();
                p.rect(
                    Rect::new(20. + dx, 13., 24., 10.),
                    3.,
                    Paint::Solid(Color::hex(0x3d71a1ff)),
                );
                p.end_frame();
            };
            let mut p = Painter::new();
            record(&mut p, 2, 0.);
            let mut spare = SavedScene::new(
                SoftRenderer::prepare_background(p.frame(), &p.fonts.atlas).unwrap(),
            );
            let mut current = SoftRenderer::new(120, 96);
            let mut out = [vec![0; 120 * 96]];
            assert!(!spare.exchange(3, &mut current, &mut out, |b| b, free));
            for (step, (key, dx)) in [(1, 0.), (2, 0.), (1, 0.), (2, 4.), (1, 8.)]
                .into_iter()
                .enumerate()
            {
                record(&mut p, key, dx);
                if step > 0 {
                    assert!(spare.exchange(key, &mut current, &mut out, |b| b, free));
                }
                let (frame, atlas) = (p.frame(), &p.fonts.atlas);
                let damage = current.render(frame, atlas, &mut out[0], 120);
                if free == 0 || step < 2 {
                    assert_eq!(damage, [p.screen]);
                } else if step == 2 {
                    assert!(damage.is_empty());
                } else {
                    assert_eq!(damage.len(), 1);
                    assert!(damage[0].w < 48.);
                }
                let mut want = vec![0; 120 * 96];
                SoftRenderer::new(120, 96).render(frame, atlas, &mut want, 120);
                assert!(want == out[0]);
            }
        }
    }
}

impl SavedScene {
    /// A new wallpaper has no corresponding frame yet.
    pub fn new(mut renderer: SoftRenderer) -> Self {
        renderer.force_full = true;
        Self {
            renderer,
            pixels: Vec::new(),
            displayed: false,
            completed_layout: None,
        }
    }

    /// Suppress repeated speculative work only for a completed layout.
    /// A cancelled render must remain eligible after the next idle period.
    /// A real displayed scene always takes precedence over a prediction.
    pub fn needs_preview(&self, layout: u64) -> bool {
        !self.displayed && self.completed_layout != Some(layout)
    }

    /// Snapshot a settled desktop for an unused alternate wallpaper. Bound
    /// the display list, leave headroom for processes and skip a fragmented
    /// heap. The source is borrowed only while taking this copy.
    pub fn preview(
        &self,
        frame: &Frame,
        atlas: &Atlas,
        source: Theme,
        target: Theme,
        target_key: u32,
        free_bytes: usize,
    ) -> Option<ThemePreview> {
        let size = frame.width.checked_mul(frame.height)? as usize;
        if self.displayed
            || source.mode == target.mode
            || self.renderer.cache_key != target_key
            || target_key == 0
            || frame.width != self.renderer.width
            || frame.height != self.renderer.height
            || size == 0
            || size > 2 * 1024 * 1024
            || free_bytes < 24 * 1024 * 1024 + size * 4
            || frame.instances.len() > 8192
            || frame.segments.len() > 32768
            || frame.batches.len() > 512
            || frame.previews.len() > 64
            || frame.clear != source.surface_base.to_array()
            || self.renderer.previous_clear
                != Some(super::pack(super::Px::premul(
                    target.surface_base.to_array(),
                )))
        {
            return None;
        }
        let mut copy = Frame::default();
        copy.instances
            .try_reserve_exact(frame.instances.len())
            .ok()?;
        copy.segments.try_reserve_exact(frame.segments.len()).ok()?;
        copy.batches.try_reserve_exact(frame.batches.len()).ok()?;
        copy.previews.try_reserve_exact(frame.previews.len()).ok()?;
        copy.clone_from(frame);
        copy.clear = target.surface_base.to_array();
        copy.batches
            .iter_mut()
            .find(|b| b.cache_key != 0)?
            .cache_key = target_key;
        Some(ThemePreview {
            frame: copy,
            atlas: atlas.try_snapshot(frame)?,
            source,
            target,
        })
    }

    /// Render into private alternate buffers between user interactions.
    /// If interrupted, a subsequent exchange must fully redraw the scene.
    pub fn precompose(
        &mut self,
        mut preview: ThemePreview,
        workers: usize,
        free_bytes: usize,
        cancel: impl Fn() -> bool,
    ) -> bool {
        if self.displayed
            || cancel()
            || self.renderer.width != preview.frame.width
            || self.renderer.height != preview.frame.height
            || !preview
                .frame
                .batches
                .iter()
                .any(|b| b.cache_key == self.renderer.cache_key)
        {
            return false;
        }
        let plan = Bands::new(preview.frame.height as usize, workers);
        let width = preview.frame.width as usize;
        let lengths = (0..plan.count()).map(|i| plan.rows(i).len() * width);
        if !self.pixels.iter().map(Vec::len).eq(lengths.clone())
            && !self.allocate(lengths, free_bytes)
        {
            return false;
        }
        // A complete projection already has matching history and band
        // pixels. Reconcile only changed windows when their positions move.
        // Fresh allocations and interrupted work retain force_full.
        self.completed_layout = None;
        preview.recolor();
        let (frame, atlas) = (&preview.frame, &preview.atlas);
        let damage = self.renderer.prepare_frame(frame, atlas);
        let mut scratch = RasterScratch::default();
        for (i, pixels) in self.pixels.iter_mut().enumerate() {
            if cancel() {
                self.renderer.force_full = true;
                return false;
            }
            self.renderer.paint_rows(
                frame,
                atlas,
                &damage,
                plan.rows(i).start,
                pixels,
                width,
                &mut scratch,
            );
        }
        self.completed_layout = ThemePreview::layout_key(frame);
        true
    }

    fn allocate(
        &mut self,
        lengths: impl ExactSizeIterator<Item = usize>,
        free_bytes: usize,
    ) -> bool {
        self.pixels.clear();
        self.completed_layout = None;
        self.renderer.force_full = true;
        let size = (self.renderer.width as usize).saturating_mul(self.renderer.height as usize);
        let reserve = || {
            if size == 0 || size > 2 * 1024 * 1024 || free_bytes < 16 * 1024 * 1024 + 4 * size {
                return None;
            }
            let mut left = size;
            self.pixels.try_reserve_exact(lengths.len()).ok()?;
            for len in lengths {
                left = left.checked_sub(len)?;
                let mut saved = Vec::new();
                saved.try_reserve_exact(len).ok()?;
                saved.resize(len, 0);
                self.pixels.push(saved);
            }
            (left == 0).then_some(())
        };
        let ok = reserve().is_some();
        if !ok {
            self.pixels.clear();
        }
        ok
    }

    /// Switch to a prepared scene, storing the old surface without copying.
    /// Call only between completed frames, with all bands in display order.
    /// On success present the *entire* screen after painting the returned
    /// renderer's damage, even if there was no damage. A missing key or a
    /// size mismatch leaves both scenes intact. If allocating the inactive
    /// surface fails, exchange just the wallpapers and force full repaint.
    pub fn exchange<B>(
        &mut self,
        key: u32,
        current: &mut SoftRenderer,
        bands: &mut [B],
        pixels: fn(&mut B) -> &mut Vec<u32>,
        free_bytes: usize,
    ) -> bool {
        self.exchange_with_budget(key, current, bands, pixels, || free_bytes)
    }

    /// Same as [Self::exchange], querying the free heap only when a new
    /// surface is necessary. Switching prepared scenes stays independent of
    /// heap fragmentation and concurrent allocations on application CPUs.
    pub fn exchange_with_budget<B>(
        &mut self,
        key: u32,
        current: &mut SoftRenderer,
        bands: &mut [B],
        pixels: fn(&mut B) -> &mut Vec<u32>,
        free_bytes: impl FnOnce() -> usize,
    ) -> bool {
        let other = &mut self.renderer;
        if key == 0
            || key != other.cache_key
            || (current.width, current.height) != (other.width, other.height)
        {
            return false;
        }
        self.displayed = true;
        let aligned = self.pixels.len() == bands.len()
            && !bands.is_empty()
            && self
                .pixels
                .iter()
                .zip(bands.iter_mut())
                .all(|(v, band)| v.len() == pixels(band).len());
        if !aligned && !self.allocate(bands.iter_mut().map(|b| pixels(b).len()), free_bytes()) {
            return current.exchange_background(key, &mut self.renderer);
        }
        for (saved, band) in self.pixels.iter_mut().zip(bands) {
            swap(saved, pixels(band));
        }
        swap(&mut self.renderer, current);
        true
    }
}
