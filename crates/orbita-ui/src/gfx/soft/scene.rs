//! Pair the inactive theme's display-list history with its actual pixels.
use super::{Atlas, Frame, HEAP_RESERVE, Kind, MAX_CACHE_PIXELS, RasterScratch, SoftRenderer, Vec};
use crate::{gfx::bands::Bands, tokens::Theme};
use core::mem::swap;

/// One inactive display surface. On return to a previously displayed theme
/// the compositor compares against the last frame of that theme. Changes
/// to text, layout, z-order or the font atlas are handled by ordinary damage.
pub struct SavedScene {
    pub(super) renderer: SoftRenderer,
    pixels: Vec<Vec<u32>>,
    layers: Vec<Layers>,
    pub(super) displayed: bool,
    completed_layout: Option<u64>,
}

// Keep scene-dependent rows with their owning display list. Brush, grain,
// shadow and stroke scratch remain with the worker, as do its counters.
#[derive(Default)]
struct Layers {
    lower: super::layer::Retained,
    window: super::window::Cache,
}

impl Layers {
    fn exchange(&mut self, scratch: &mut RasterScratch) {
        let (hits, misses) = scratch.take_window_stats();
        swap(&mut self.lower, &mut scratch.layer);
        swap(&mut self.window, &mut scratch.window);
        scratch.window.hits = hits;
        scratch.window.misses = misses;
    }
}

/// Immutable inputs for a requested wallpaper or a predicted opposite theme.
/// A preview is only a starting point for damage tracking. The real desktop
/// always supplies a new frame before any of these pixels can be displayed.
pub struct ThemePreview {
    frame: Frame,
    atlas: Atlas,
    palette: Option<(Theme, Theme)>,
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

    /// Capture the actual display list for a newly requested background.
    /// Reserve room for the new wallpaper and its blur in addition to the
    /// private screen bands. The caller can still load only the wallpaper
    /// when the optional snapshot would exceed the budget.
    pub fn requested(frame: &Frame, atlas: &Atlas, free_bytes: usize) -> Option<Self> {
        frame.foreground.as_ref()?;
        let batch = frame.batches.iter().find(|b| b.cache_key != 0)?;
        let size = frame.width.checked_mul(frame.height)? as usize;
        let native = frame.bitmap_background.as_ref().is_some_and(|image|
            image.dimensions() == (frame.width as usize, frame.height as usize)
        ) && batch.start == batch.end;
        // An uncropped photo without static overlays shares the decoder's
        // immutable surface. Only blur construction and bands remain.
        let overhead = size.checked_mul(if native { 2 } else if frame.bitmap_background.is_some() { 6 } else { 10 })?;
        Self::capture(frame, atlas, free_bytes.checked_sub(overhead)?, true)
    }

    /// Build the selected wallpaper and its exact initial desktop on a
    /// helper. A changed request can cancel at any band boundary. If the
    /// extra bands cannot be allocated, return the completed background
    /// with its full-repaint flag intact.
    pub fn compose_requested(
        self,
        workers: usize,
        free_bytes: impl FnOnce() -> usize,
        cancelled: impl Fn() -> bool,
    ) -> Option<SavedScene> {
        if self.palette.is_some() || cancelled() { return None; }
        let frame = &self.frame;
        let batch = frame.batches.iter().find(|b| b.cache_key != 0)?;
        let renderer = if let Some(image) = &frame.bitmap_background && batch.start == batch.end {
            SoftRenderer::prepare_image(frame.width, frame.height, batch.cache_key, image)?
        } else {
            SoftRenderer::prepare_background(frame, &self.atlas)?
        };
        let mut scene = SavedScene::new(renderer);
        scene.precompose(self, workers, free_bytes(), &cancelled);
        (!cancelled()).then_some(scene)
    }

    fn capture(frame: &Frame, atlas: &Atlas, free_bytes: usize, new_bands: bool) -> Option<Self> {
        let size = frame.width.checked_mul(frame.height)? as usize;
        if size == 0 || size > MAX_CACHE_PIXELS
            || frame.instances.len() > 8192
            || frame.segments.len() > 32768
            || frame.batches.len() > 512
            || frame.previews.len() > 64
        {
            return None;
        }
        // The standby bands may already exist. Reserve the actual atlas
        // rows and command arrays, not another full atlas for every check.
        // The worker independently checks the 16 MiB floor before it
        // allocates any missing bands, accounting for concurrent app loads.
        let reserve = HEAP_RESERVE + 512 * 1024;
        let bands = if new_bands { size * 4 } else { 0 };
        if free_bytes < reserve + bands { return None; }
        let snapshot = atlas.snapshot_len(frame)
            + core::mem::size_of_val(frame.instances.as_slice())
            + core::mem::size_of_val(frame.segments.as_slice())
            + core::mem::size_of_val(frame.batches.as_slice())
            + core::mem::size_of_val(frame.previews.as_slice());
        if free_bytes < reserve + bands + snapshot { return None; }
        let mut copy = Frame::default();
        copy.instances
            .try_reserve_exact(frame.instances.len())
            .ok()?;
        copy.segments.try_reserve_exact(frame.segments.len()).ok()?;
        copy.batches.try_reserve_exact(frame.batches.len()).ok()?;
        copy.previews.try_reserve_exact(frame.previews.len()).ok()?;
        copy.clone_from(frame);
        Some(Self { frame: copy, atlas: atlas.try_snapshot(frame)?, palette: None })
    }

    // Multiple tokens can share a source colour and user CSS can override
    // any of them. Never rely on this guess to decide which pixels are valid.
    fn recolor(&mut self) {
        let Some((from, to)) = &self.palette else { return; };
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
            amb_blue,
            amb_cyan,
            amb_teal,
            amb_indigo,
            amb_rose,
            amb_amber,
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
        let overlay = from.surface_overlay.to_array();
        let other_control = to.control_overlay().to_array();
        let muted = from.ink_muted.to_array();
        let other_muted = to.ink_muted.to_array();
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
                } else if *color == overlay && inst.params[0] == Kind::Rect as u32 as f32
                    && from.surface_overlay != from.surface_base
                {
                    // This is a prediction only. The real frame still tests
                    // every hash, including custom CSS and popup backgrounds.
                    *color = other_control;
                } else if color[3] > 0. {
                    if let Some((_, next)) = tokens.iter().find(|(old, _)| *old == *color) {
                        *color = *next;
                    } else if color[..3] == muted[..3] {
                        color[..3].copy_from_slice(&other_muted[..3]);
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
    fn preview_tracks_flat_controls_ambient_gradients_and_faded_ink() {
        use crate::tokens::{DARK, LIGHT};
        assert_eq!(DARK.control_overlay(), DARK.surface_overlay);
        assert_eq!(LIGHT.control_overlay(), LIGHT.surface_raised);
        let mut p = Painter::new();
        p.begin_frame(320, 200, 1., DARK.surface_base);
        for (i, color) in [
            DARK.control_overlay(), DARK.amb_blue, DARK.amb_cyan, DARK.amb_indigo,
            DARK.amb_teal, DARK.amb_rose, DARK.amb_amber, DARK.ink_muted.with_alpha(0.42),
        ].into_iter().enumerate() {
            p.rect(Rect::new(25. * i as f32, 10., 20., 24.), 3., Paint::Solid(color));
        }
        p.end_frame();
        let mut preview = ThemePreview::capture(p.frame(), &p.fonts.atlas, usize::MAX, true).unwrap();
        preview.palette = Some((DARK, LIGHT));
        preview.recolor();
        let actual: Vec<_> = preview.frame.instances.iter().map(|i| i.color0).collect();
        let expected = [
            LIGHT.control_overlay(), LIGHT.amb_blue, LIGHT.amb_cyan, LIGHT.amb_indigo,
            LIGHT.amb_teal, LIGHT.amb_rose, LIGHT.amb_amber, LIGHT.ink_muted.with_alpha(0.42),
        ];
        assert_eq!(actual, expected.map(|c| c.to_array()));
        assert_eq!(p.frame().instances[0].color0, DARK.surface_overlay.to_array());
    }

    #[test]
    fn ultrawide_preview_accounts_for_missing_bands_and_rejects_oversized_modes() {
        let mut p = Painter::new();
        for (w, h, free, bands, fits) in [
            (3440, 1440, 32, false, true),
            (3440, 1440, 32, true, false),
            (3440, 1440, 40, true, true),
            (4096, 2160, 64, true, true),
            (4097, 2160, 128, true, false),
        ] {
            p.begin_frame(w, h, 1.5, Color::BLACK);
            p.rect(Rect::new(12., 32., 20., 20.), 1., Paint::Solid(Color::WHITE));
            p.end_frame();
            let snapshot = ThemePreview::capture(p.frame(), &p.fonts.atlas, free << 20, bands);
            assert_eq!(snapshot.is_some(), fits, "{w}×{h}, {free} MiB, fresh bands {bands}");
        }
    }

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
            assert_eq!(small.pixels.len(), atlas.snapshot_len(painter.frame()));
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
            assert_eq!(fallback.pixels.len(), atlas.snapshot_len(&unusual));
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
    fn photo_themes_share_background_and_preserve_exact_dynamic_damage() {
        use crate::{gfx::bitmap::BitmapWallpaper, tokens::{DARK, LIGHT}};
        use alloc::sync::Arc;
        let mut p = Painter::new();
        let image = Arc::new(BitmapWallpaper::from_rgb24(2, 1, &[60, 70, 80, 9, 11, 17]).unwrap());
        let draw = |p: &mut Painter, theme: Theme, dx: f32| {
            p.begin_frame(210, 111, 1., theme.surface_base);
            p.begin_cached(73);
            p.bitmap_background(image.clone());
            p.end_cached();
            p.rect(Rect::new(21. + dx, 9., 42., 37.), 5., Paint::Solid(theme.surface_raised));
            p.end_frame();
        };
        let mut current = SoftRenderer::new(210, 111);
        let mut bands = [vec![0; 210 * 111]];
        let mut expected = bands[0].clone();
        draw(&mut p, DARK, 0.);
        assert!(SavedScene::for_bitmap(&current, p.frame(), LIGHT).is_none());
        current.render(p.frame(), &p.fonts.atlas, &mut bands[0], 210);
        let mut spare = SavedScene::for_bitmap(&current, p.frame(), LIGHT).unwrap();
        assert!(Arc::ptr_eq(&spare.renderer.cache, &current.cache));
        assert!(Arc::ptr_eq(&spare.renderer.blur, &current.blur));
        for (mib, fits) in [(0, false), (16, false), (18, true)] {
            let snapshot = spare.preview(p.frame(), &p.fonts.atlas, DARK, LIGHT, 73, mib * 1024 * 1024);
            assert_eq!(snapshot.is_some(), fits);
        }
        for interrupted in [true, false] {
            let snap = spare.preview(p.frame(), &p.fonts.atlas, DARK, LIGHT, 73, usize::MAX).unwrap();
            assert_eq!(spare.precompose(snap, 1, usize::MAX, || interrupted), !interrupted);
            assert_eq!(spare.ready_for(73, LIGHT.surface_base.to_array()), !interrupted);
        }
        assert!(!spare.ready_for(73, DARK.surface_base.to_array()));
        assert!(!spare.ready_for(74, LIGHT.surface_base.to_array()));
        for (theme, dx) in [(LIGHT, 3.), (DARK, 0.), (LIGHT, 4.), (DARK, 1.)] {
            draw(&mut p, theme, dx);
            let (frame, atlas) = (p.frame(), &p.fonts.atlas);
            assert!(spare.ready_for(73, frame.clear));
            assert!(spare.exchange_with_budget(73, &mut current, &mut bands, |b| b, || panic!("already warm")));
            let damage = current.render(frame, atlas, &mut bands[0], 210);
            assert!(damage.iter().all(|r| r.w < 64.));
            SoftRenderer::new(210, 111).render(frame, atlas, &mut expected, 210);
            assert!(expected == bands[0]);
        }
        // If the prediction is busy or memory is low, a direct switch can
        // still preserve the unchanged background and redraw just the pane.
        draw(&mut p, LIGHT, 1.);
        let damage = current.render(p.frame(), &p.fonts.atlas, &mut bands[0], 210);
        assert!(!damage.is_empty() && damage.iter().all(|r| r.w < 64.));
        SoftRenderer::new(210, 111).render(p.frame(), &p.fonts.atlas, &mut expected, 210);
        assert!(expected == bands[0]);

        // A later wallpaper replacement cannot mutate another AP's inputs.
        let old = spare.renderer.cache[0];
        let old_blur = spare.renderer.blur[0];
        current.seed_static_cache(74, vec![0xff00_0000; 210 * 111]);
        assert_ne!(old, current.cache[0]);
        assert_ne!(old_blur, current.blur[0]);
        assert_eq!(spare.renderer.cache[0], old);
        assert_eq!(spare.renderer.blur[0], old_blur);
    }

    #[test]
    fn selected_wallpaper_composes_real_windows_and_rechecks_their_latest_content() {
        use crate::{gfx::bitmap::BitmapWallpaper, tokens::DARK};
        use alloc::sync::Arc;
        use core::cell::Cell;
        let mut p = Painter::new();
        let image = Arc::new(BitmapWallpaper::from_rgb24(2, 1, &[5, 11, 130, 192, 80, 3]).unwrap());
        for photo in [false, true] {
            let draw = |p: &mut Painter, offset: f32| {
                p.begin_frame(382, 241, 1., DARK.surface_base);
                p.begin_cached(193);
                if photo {
                    p.bitmap_background(image.clone());
                } else {
                    p.rect(p.screen, 0., Paint::Solid(DARK.surface_sunken));
                }
                p.end_cached();
                let first = p.instance_count();
                let panel = Rect::new(30., 14., 195., 189.);
                p.shadow(panel, 13., crate::shell::window_shadow(DARK.mode, 1.));
                p.rect(panel, 13., Paint::Solid(DARK.surface_raised));
                p.rect(Rect::new(81. + offset, 72., 48., 12.), 4., Paint::Solid(DARK.ink));
                p.window_surface(first);
                p.end_frame();
            };
            draw(&mut p, 0.);
            let (frame, atlas) = (p.frame(), &p.fonts.atlas);
            assert!(ThemePreview::requested(frame, atlas, 0).is_none());
            let capture = || ThemePreview::requested(frame, atlas, usize::MAX).unwrap();
            let checks = Cell::new(0);
            assert!(capture().compose_requested(3, || usize::MAX, || {
                checks.set(checks.get() + 1);
                checks.get() >= 4
            }).is_none());
            let fallback = capture().compose_requested(3, || 0, || false).unwrap();
            assert!(fallback.renderer.force_full && fallback.pixels.is_empty());
            let mut ready = capture().compose_requested(3, || usize::MAX, || false).unwrap();
            let mut full = vec![0; 382 * 241];
            SoftRenderer::new(382, 241).render(frame, atlas, &mut full, 382);
            assert!(ready.pixels.concat() == full);
            draw(&mut p, 5.);
            let (frame, atlas) = (p.frame(), &p.fonts.atlas);
            let damage = ready.renderer.prepare_frame(frame, atlas);
            assert!(!damage.is_empty() && damage.iter().all(|r| r.w < 64.));
            let plan = Bands::new(241, 3);
            for (i, band) in ready.pixels.iter_mut().enumerate() {
                ready.renderer.paint_rows(frame, atlas, &damage, plan.rows(i).start,
                    band, 382, &mut RasterScratch::default());
            }
            SoftRenderer::new(382, 241).render(frame, atlas, &mut full, 382);
            assert!(ready.pixels.concat() == full);
        }
    }

    #[test]
    fn alternating_photo_drag_preserves_band_rows_edits_and_counters_within_budget() {
        use crate::{gfx::bitmap::BitmapWallpaper, tokens::{DARK, LIGHT}};
        use alloc::sync::Arc;
        const W: usize = 493;
        const H: usize = 303;
        let photo = Arc::new(BitmapWallpaper::from_rgb24(1, 1, &[21, 65, 155]).unwrap());
        let mut p = Painter::new();
        let draw = |p: &mut Painter, theme: Theme, i: f32| {
            p.begin_frame(W as u32, H as u32, 1., theme.surface_base);
            p.begin_cached(16);
            p.bitmap_background(photo.clone());
            p.end_cached();
            let shadow = crate::shell::window_shadow(theme.mode, 1.);
            let lower = Rect::new(95., 51., 334., 205.);
            p.shadow(lower, 13., shadow);
            p.rect(lower, 13., Paint::Solid(theme.surface_sunken));
            let start = p.instance_count();
            let front = Rect::new(34. + 13. * i, 19. + 8. * i, 313., 214.);
            p.shadow(front, 12., shadow);
            p.rect(front, 12., Paint::Solid(theme.surface_raised));
            p.rect(Rect::new(front.x + 52. + i, front.y + 38., 41., 14.),
                3., Paint::Solid(theme.ink));
            p.window_surface(start);
            p.end_frame();
        };
        let plan = Bands::new(H, 2);
        for retain in [false, true] {
            let mut active = SoftRenderer::new(W as u32, H as u32);
            let mut bands = (0..plan.count())
                .map(|i| (vec![0; plan.rows(i).len() * W], RasterScratch::default()))
                .collect::<Vec<_>>();
            let paint = |r: &mut SoftRenderer, p: &Painter, bands: &mut [(Vec<u32>, RasterScratch)]| {
                let (frame, atlas) = (p.frame(), &p.fonts.atlas);
                let damage = r.prepare_frame(frame, atlas);
                let mut reference = vec![0; W * H];
                SoftRenderer::new(W as u32, H as u32).render(frame, atlas, &mut reference, W);
                for (i, (pixels, scratch)) in bands.iter_mut().enumerate() {
                    let rows = plan.rows(i);
                    r.paint_rows(frame, atlas, &damage, rows.start, pixels, W, scratch);
                    assert!(pixels[..] == reference[rows.start * W..rows.end * W]);
                }
            };
            draw(&mut p, DARK, 0.);
            paint(&mut active, &p, &mut bands);
            let mut spare = SavedScene::for_bitmap(&active, p.frame(), LIGHT).unwrap();
            let snap = spare.preview(p.frame(), &p.fonts.atlas, DARK, LIGHT, 16, usize::MAX).unwrap();
            let free = if retain { usize::MAX } else { HEAP_RESERVE + 4 * W * H };
            assert!(spare.precompose(snap, 2, free, || false));
            assert_eq!(spare.layers.len() == plan.count(), retain);
            for i in 1..=6 {
                draw(&mut p, if i % 2 == 0 { DARK } else { LIGHT }, i as f32);
                assert!(spare.exchange(16, &mut active, &mut bands, |b| &mut b.0, 0));
                let swapped = spare.exchange_layers(&mut bands, |b| &mut b.1, || {
                    assert!(!retain, "warm switches must not walk the heap");
                    0
                });
                assert_eq!(swapped, retain);
                paint(&mut active, &p, &mut bands);
            }
            for (_, scratch) in &mut bands {
                assert_eq!(scratch.take_window_stats(), if retain { (6, 1) } else { (0, 7) });
            }
            spare.trim_layers(|| HEAP_RESERVE);
            assert_eq!(spare.layers.len() == plan.count(), retain);
            spare.trim_layers(|| HEAP_RESERVE - 1);
            spare.trim_layers(|| panic!("no cache left"));
            assert!(spare.layers.is_empty());
            draw(&mut p, LIGHT, 7.);
            assert!(spare.exchange(16, &mut active, &mut bands, |b| &mut b.0, 0));
            assert!(!spare.exchange_layers(&mut bands, |b| &mut b.1, || 0));
            paint(&mut active, &p, &mut bands);
        }
    }

    #[test]
    fn cold_photo_switch_survives_busy_workers_and_preserves_the_back_buffer_on_failure() {
        use crate::{gfx::bitmap::BitmapWallpaper, tokens::{DARK, LIGHT}};
        use alloc::sync::Arc;
        let mut p = Painter::new();
        let image = Arc::new(BitmapWallpaper::from_rgb24(1, 1, &[57, 78, 99]).unwrap());
        let draw = |p: &mut Painter, theme: Theme, key| {
            p.begin_frame(134, 87, 1., theme.surface_base);
            p.begin_cached(key);
            p.bitmap_background(image.clone());
            p.end_cached();
            p.rect(Rect::new(13., 12., 72., 41.), 8., Paint::Solid(theme.ink));
            p.end_frame();
        };
        let mut active = SoftRenderer::new(134, 87);
        let mut bands = [vec![0; 134 * 87]];
        draw(&mut p, DARK, 7);
        active.render(p.frame(), &p.fonts.atlas, &mut bands[0], 134);
        let original = bands[0].clone();
        for (theme, key, free) in [(DARK, 7, usize::MAX), (LIGHT, 8, usize::MAX), (LIGHT, 7, 0)] {
            draw(&mut p, theme, key);
            assert!(SavedScene::switch_bitmap(&mut active, p.frame(), &mut bands, |v| v, free).is_none());
            assert!(original == bands[0]);
        }
        let mut spare = SavedScene::switch_bitmap(&mut active, p.frame(), &mut bands, |v| v, usize::MAX).unwrap();
        assert!(spare.ready_for(7, DARK.surface_base.to_array()));
        assert!(active.render(p.frame(), &p.fonts.atlas, &mut bands[0], 134) == [p.screen]);
        let mut display = bands[0].clone();
        for theme in [DARK, LIGHT, DARK, LIGHT] {
            draw(&mut p, theme, 7);
            assert!(spare.ready_for(7, p.frame().clear));
            assert!(spare.exchange(7, &mut active, &mut bands, |v| v, 0));
            assert!(active.render(p.frame(), &p.fonts.atlas, &mut bands[0], 134).is_empty());
            let mut reference = vec![0; bands[0].len()];
            SoftRenderer::new(134, 87).render(p.frame(), &p.fonts.atlas, &mut reference, 134);
            assert!(bands[0] == reference);
            let regions = spare.photo_display_regions(&active).unwrap();
            assert!(regions.iter().map(|r| r.w * r.h).sum::<f32>() < 134. * 87.);
            for rect in regions {
                for y in rect.y as usize..rect.bottom() as usize {
                    let span = y * 134 + rect.x as usize..y * 134 + rect.right() as usize;
                    display[span.clone()].copy_from_slice(&bands[0][span]);
                }
            }
            assert!(display == reference);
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
    /// Start a second theme over an already composed opaque photo. The
    /// immutable scaled wallpaper and blur are shared. Dynamic pixels are
    /// reserved only by [Self::precompose] after the idle memory check.
    pub fn for_bitmap(current: &SoftRenderer, frame: &Frame, target: Theme) -> Option<Self> {
        if current.previous_clear != Some(super::pack(super::Px::premul(frame.clear))) {
            return None;
        }
        Self::bitmap_pair(current, frame, target.surface_base.to_array())
    }

    /// Preserve the visibly complete photo scene on the first switch if all
    /// idle workers were busy. The next frame must fill the new private
    /// bands. Running out of memory leaves the old display and history intact.
    pub fn switch_bitmap<B>(
        current: &mut SoftRenderer,
        frame: &Frame,
        bands: &mut [B],
        pixels: fn(&mut B) -> &mut Vec<u32>,
        free_bytes: usize,
    ) -> Option<Self> {
        if current.force_full || current.previous_clear == Some(super::pack(super::Px::premul(frame.clear))) {
            return None;
        }
        let mut next = Self::bitmap_pair(current, frame, frame.clear)?;
        if !next.allocate(bands.iter_mut().map(|b| pixels(b).len()), free_bytes) {
            return None;
        }
        next.exchange(current.cache_key, current, bands, pixels, 0).then_some(next)
    }

    fn bitmap_pair(current: &SoftRenderer, frame: &Frame, clear: [f32; 4]) -> Option<Self> {
        let batch = frame.batches.iter().find(|b| b.cache_key != 0)?;
        let size = frame.width.checked_mul(frame.height)? as usize;
        if frame.bitmap_background.is_none()
            || batch.start != batch.end
            || batch.cache_key != current.cache_key
            || current.wall_fade.active()
            || current.home.is_some()
            || frame.fresh_background
            || (frame.width, frame.height) != (current.width, current.height)
            || size == 0 || size > MAX_CACHE_PIXELS
            || current.cache.len() != size
            || current.previous_clear.is_none()
        {
            return None;
        }
        let mut next = SoftRenderer::new(frame.width, frame.height);
        next.cache = current.cache.clone();
        next.blur = current.blur.clone();
        next.background_generation = current.background_generation;
        next.blur_w = current.blur_w;
        next.blur_h = current.blur_h;
        next.cache_key = current.cache_key;
        next.previous_clear = Some(super::pack(super::Px::premul(clear)));
        Some(Self::new(next))
    }

    /// An opaque photo has the same background key in both themes.
    /// Distinguish the scenes by their clear colour and reject an unfinished
    /// prediction even if its background is correct.
    pub fn ready_for(&self, key: u32, clear: [f32; 4]) -> bool {
        !self.renderer.force_full
            && key != 0
            && self.renderer.cache_key == key
            && self.renderer.previous_clear == Some(super::pack(super::Px::premul(clear)))
    }

    /// A new wallpaper has no corresponding frame yet.
    pub fn new(mut renderer: SoftRenderer) -> Self {
        renderer.force_full = true;
        Self {
            renderer,
            pixels: Vec::new(),
            layers: Vec::new(),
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
        if self.displayed
            || source.mode == target.mode
            || self.renderer.cache_key != target_key
            || target_key == 0
            || frame.width != self.renderer.width
            || frame.height != self.renderer.height
            || frame.clear != source.surface_base.to_array()
            || self.renderer.previous_clear
                != Some(super::pack(super::Px::premul(
                    target.surface_base.to_array(),
                )))
        {
            return None;
        }
        let mut preview = ThemePreview::capture(frame, atlas, free_bytes, self.pixels.is_empty())?;
        preview.frame.clear = target.surface_base.to_array();
        preview.frame.batches.iter_mut().find(|b| b.cache_key != 0)?.cache_key = target_key;
        preview.palette = Some((source, target));
        Some(preview)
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
        let alloc = !self.pixels.iter().map(Vec::len).eq(lengths.clone());
        if alloc && !self.allocate(lengths, free_bytes) {
            return false;
        }
        // A complete projection already has matching history and band
        // pixels. Reconcile only changed windows when their positions move.
        // Fresh allocations and interrupted work retain force_full.
        self.completed_layout = None;
        let opposite = preview.palette.is_some();
        preview.recolor();
        let (frame, atlas) = (&preview.frame, &preview.atlas);
        let size = width * frame.height as usize;
        let retain = opposite && frame.bitmap_background.is_some()
            && frame.foreground.is_some()
            && self.reserve_layers(|| free_bytes.saturating_sub(if alloc { 4 * size } else { 0 }));
        let damage = self.renderer.prepare(frame, atlas, retain, |_| {});
        let mut scratch = RasterScratch::default();
        if retain {
            scratch.layer_budget = Some(size);
        }
        for (i, pixels) in self.pixels.iter_mut().enumerate() {
            if cancel() {
                self.renderer.force_full = true;
                return false;
            }
            if retain { self.layers[i].exchange(&mut scratch); }
            self.renderer.paint_rows(
                frame,
                atlas,
                &damage,
                plan.rows(i).start,
                pixels,
                width,
                &mut scratch,
            );
            if retain { self.layers[i].exchange(&mut scratch); }
        }
        self.completed_layout = ThemePreview::layout_key(frame);
        true
    }

    fn allocate(
        &mut self,
        lengths: impl ExactSizeIterator<Item = usize>,
        free_bytes: usize,
    ) -> bool {
        self.layers.clear();
        self.pixels.clear();
        self.completed_layout = None;
        self.renderer.force_full = true;
        let size = (self.renderer.width as usize).saturating_mul(self.renderer.height as usize);
        let reserve = || {
            if size == 0 || size > MAX_CACHE_PIXELS || free_bytes < HEAP_RESERVE + 4 * size {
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

    fn reserve_layers(&mut self, free_bytes: impl FnOnce() -> usize) -> bool {
        let count = self.pixels.len();
        if count == 0 { return false; }
        if self.layers.len() == count { return true; }
        // At most one screen for the lower windows and one for the
        // foreground, divided into non-overlapping strips. The pixels
        // themselves use fallible allocation on demand, as on first draw.
        let size = self.renderer.width as usize * self.renderer.height as usize;
        if size > MAX_CACHE_PIXELS || free_bytes() < HEAP_RESERVE + 512 * 1024 + 8 * size
            || self.layers.try_reserve_exact(count).is_err()
        {
            return false;
        }
        self.layers.resize_with(count, Layers::default);
        true
    }

    /// Drop inactive window rows on a low-memory idle check. The scene's
    /// display pixels and history remain usable on the very next exchange.
    pub fn trim_layers(&mut self, free_bytes: impl FnOnce() -> usize) {
        if !self.layers.is_empty() && free_bytes() < HEAP_RESERVE {
            self.layers.clear();
        }
    }

    /// After a successful photo theme exchange, also exchange retained
    /// window rows for all bands in the same order. Only the first use
    /// consults the heap, and a failed reservation keeps single-scene
    /// caching. Returns whether the caches were exchanged. Every reused
    /// row is still checked against the real frame.
    pub fn exchange_layers<B>(
        &mut self,
        bands: &mut [B],
        scratch: fn(&mut B) -> &mut RasterScratch,
        free_bytes: impl FnOnce() -> usize,
    ) -> bool {
        if bands.len() != self.pixels.len() || !self.reserve_layers(free_bytes) {
            return false;
        }
        for (saved, band) in self.layers.iter_mut().zip(bands) {
            saved.exchange(scratch(band));
        }
        true
    }

    /// Switch to a prepared scene, storing the old surface without copying.
    /// Call only between completed frames, with all bands in display order.
    /// After painting the returned renderer's damage, present the entire
    /// screen or the regions from [Self::photo_display_regions] even when
    /// there was no raster damage. A missing key or a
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
