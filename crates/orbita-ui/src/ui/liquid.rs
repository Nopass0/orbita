//! Glass controls respond to the owning pointer. Geometry and displayed
//! values are separate, so momentum never changes a setting or emits clicks.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ControlStyle {
    pub(crate) liquid: bool,
    pub(crate) duration: f32,
    pub(crate) transmission: f32,
}

impl Default for ControlStyle {
    fn default() -> Self {
        Self {
            liquid: false,
            duration: 0.32,
            transmission: 0.82,
        }
    }
}

pub(crate) struct SelectionMotion {
    pub position: f32,
    pub target: f32,
    pub pressure: f32,
}

impl Ui {
    fn control_glass(&self) -> f32 {
        self.controls.transmission * self.app_icons.depth
    }

    fn pressure(&mut self, key: Id, resp: Resp) -> f32 {
        let target = if resp.down {
            1.
        } else if resp.hovered && !self.touch {
            0.13
        } else {
            0.
        };
        let duration = self.controls.duration * if resp.down { 0.36 } else { 0.8 };
        self.anim(id2(key, 0xCF02), target, duration, Ease::Out)
    }

    fn contact(&mut self, key: Id, hit: Rect) -> (Resp, Option<Vec2>) {
        let resp = self.interact(key, hit);
        if resp.pressed {
            self.control_origin = Some((key, self.mouse));
        }
        if resp.hovered || resp.down {
            self.cursor = CursorKind::Hand;
        }
        let start = self.control_origin.filter(|&(owner, _)| {
            owner == key && self.active == Some(key) && self.input.mouse.is_some()
        });
        (resp, start.map(|(_, p)| self.mouse.sub(p)))
    }

    // Blend over the actual track. A white capsule becomes translucent
    // under pressure. The magnified track below is still visible through it.
    fn thumb(&mut self, r: Rect, press: f32) {
        let glass = self.control_glass();
        let radius = r.h * 0.5;
        let bright = Color::WHITE;
        let shine = if r.w > 0. {
            ((self.mouse.x - r.x) / r.w).clamp(0., 1.)
        } else {
            0.5
        };
        let angle = 144. + (shine - 0.5) * press * 82.;
        self.p.shadow(
            r,
            radius,
            Shadow::new(
                0.,
                1.4 + press,
                5. + 4. * press,
                0.,
                Color::BLACK.fade(0.22),
            ),
        );
        self.p.rect_ex(
            r,
            Radii::all(radius),
            Paint::linear(
                angle,
                bright.fade(1. - press * glass * 0.59),
                Color::rgb_hex(0xf1f5ff).fade(1. - press * glass * 0.99),
            ),
            1.,
            bright.fade(0.72 + glass * 0.28),
        );
        if glass * press > 0.02 {
            let inside = r.inset(1.2);
            self.p.stroke_rect(
                inside,
                inside.h * 0.5,
                1.,
                self.theme.shadow.fade(0.16 * glass * press),
            );
        }
    }

    pub(super) fn liquid_switch(&mut self, key: Id, r: Rect, on: &mut bool) -> Resp {
        let hit = if self.touch { r.inset_xy(-4., -9.) } else { r };
        let (mut resp, delta) = self.contact(key, hit);
        let press = self.pressure(key, resp);
        let dragging = delta.is_some_and(|d| d.x.abs() > 6. && d.x.abs() > d.y.abs());
        let slide = dragging && hit.inset_xy(-18., -2.).contains(self.mouse);
        if slide && self.left_released() {
            let wanted = self.mouse.x > r.center().x;
            resp.clicked = *on != wanted;
            *on = wanted;
        } else if resp.clicked {
            *on = !*on;
        }
        let travel = (r.w - r.h).max(1.);
        let tracking = slide && resp.down;
        let target = if tracking {
            ((self.mouse.x - r.center().x) / travel + 0.5).clamp(0., 1.)
        } else {
            u8::from(*on) as f32
        };
        let pos = self.anim(
            id2(key, 0xCF01),
            target,
            if tracking { 0. } else { self.controls.duration },
            Ease::Settle,
        );
        let k = pos.clamp(0., 1.);
        let t = self.theme;
        let off = t.surface_sunken.mix(t.ink, 0.21);
        let base = off.mix(t.accent, k);
        let cap = r.h * 0.5;
        self.p.rect_ex(
            r,
            Radii::all(cap),
            Paint::linear(165., base, base.mix(t.shadow, 0.06)),
            0.75,
            t.ink.fade(0.08),
        );
        let h = (r.h - 4.).max(1.) + press * 4.;
        let stretch = if tracking {
            0.
        } else {
            (pos - target).abs().min(1.) * 3.
        };
        let w = (h + r.h * 0.17 + press * 3. + stretch).min(r.w + 4.);
        let x = r.center().x + (pos - 0.5) * (r.w - r.h * 1.17).max(0.);
        self.thumb(Rect::new(x - w * 0.5, r.center().y - h * 0.5, w, h), press);
        resp
    }

    pub(super) fn liquid_slider(&mut self, key: Id, r: Rect, v: f32, resp: Resp) {
        let press = self.pressure(key, resp);
        if r.w <= 0. || r.h <= 0. {
            return;
        }
        let value = v.clamp(0., 1.);
        let target = self.anim(
            id2(key, 0xCF03),
            value,
            if resp.down {
                0.
            } else {
                self.controls.duration * 0.67
            },
            Ease::Out,
        );
        let t = self.theme;
        let h = (r.h * 0.28).clamp(4., 8.);
        let track = r.center_box(r.w, h);
        self.p.rect(track, h * 0.5, Paint::Solid(t.ink.fade(0.20)));
        let x = r.x + r.w * target;
        if target > 0. {
            self.p.rect(
                Rect::new(r.x, track.y, (r.w * target).max(h).min(r.w), h),
                h * 0.5,
                Paint::Solid(t.accent),
            );
        }
        let y = r.center().y;
        let h = (r.h - 5.).clamp(16., 23.) + 5. * press;
        let w = (h * 1.54 + 3. * press).min(r.w.max(16.));
        let thumb = Rect::new(x - w * 0.5, y - h * 0.5, w, h);
        if press > 0.01 {
            // Keep the value seam on the pointer. The part under the lens
            // widens while the track leading up to the lens stays still.
            let inside = thumb.inset(1.);
            self.p.push_clip(inside, inside.h * 0.5);
            let magnified = track.h * (1. + 0.62 * self.control_glass() * press);
            self.p.rect(
                Rect::new(inside.x, y - magnified * 0.5, w * 0.5, magnified),
                0.,
                Paint::Solid(t.accent),
            );
            self.p.pop_clip();
        }
        self.thumb(thumb, press);
    }

    pub(super) fn liquid_text_segments(
        &mut self,
        key: Id,
        r: Rect,
        options: &[&str],
        selected: &mut usize,
    ) -> bool {
        let Some((inner, pos, changed)) = self.segment_track(key, r, options.len(), selected)
        else {
            return false;
        };
        let width = inner.w / options.len() as f32;
        let t = self.theme;
        let style = tokens::TextStyle {
            face: crate::gfx::text::Face::Sans500,
            size: if self.touch { 14. } else { 13. },
            line: 18.,
            tracking: 0.,
        };
        for (i, label) in options.iter().enumerate() {
            let amount = (1. - (pos - i as f32).abs()).clamp(0., 1.);
            let cell = Rect::new(inner.x + i as f32 * width, inner.y, width, inner.h);
            let text = self.p.ellipsize(&style, label, (width - 7.).max(1.));
            self.p.text_in(
                cell,
                &style,
                &text,
                t.ink_muted.mix(t.ink, 0.42 + 0.58 * amount),
                0.5,
            );
        }
        changed
    }

    /// Icon-only variant, with the same tracking, cancellation and reduced
    /// motion semantics as the labelled control.
    pub(crate) fn icon_segments(
        &mut self,
        key: Id,
        r: Rect,
        options: &[Icon],
        selected: &mut usize,
    ) -> bool {
        let Some((inner, pos, changed)) = self.segment_track(key, r, options.len(), selected)
        else {
            return false;
        };
        let width = inner.w / options.len() as f32;
        let t = self.theme;
        for (i, &glyph) in options.iter().enumerate() {
            let amount = (1. - (pos - i as f32).abs()).clamp(0., 1.);
            let cell = Rect::new(inner.x + i as f32 * width, inner.y, width, inner.h);
            let size = (16. + 1.5 * amount).min(cell.h).min(cell.w);
            self.icon(
                glyph,
                cell.center_box(size, size),
                t.ink_muted.mix(t.accent_text, amount),
            );
        }
        changed
    }

    /// One pointer owner for the entire row. During a horizontal slide the
    /// highlight follows at the native input rate. A release outside the
    /// row leaves the selection intact. Text and icon pickers use this path.
    pub(crate) fn selection_motion(
        &mut self,
        key: Id,
        r: Rect,
        inner: Rect,
        count: usize,
        selected: &mut usize,
    ) -> Option<SelectionMotion> {
        if count == 0 || inner.w <= 0. || inner.h <= 0. {
            return None;
        }
        let (resp, delta) = self.contact(key, r);
        let press = self.pressure(key, resp);
        let width = inner.w / count as f32;
        let last = count - 1;
        let index = ((self.mouse.x - inner.x) / width - 0.5).clamp(0., last as f32);
        if resp.clicked {
            *selected = (index + 0.5) as usize;
        }
        let dragging = resp.down && delta.is_some_and(|d| d.x.abs() > 5. && d.x.abs() > d.y.abs());
        let wanted = if dragging {
            index
        } else {
            (*selected).min(last) as f32
        };
        let pos = self.anim(
            id2(key, 0xCF04),
            wanted,
            if dragging { 0. } else { self.controls.duration },
            Ease::Settle,
        );
        Some(SelectionMotion { position: pos, target: wanted, pressure: press })
    }

    fn segment_track(
        &mut self,
        key: Id,
        r: Rect,
        count: usize,
        selected: &mut usize,
    ) -> Option<(Rect, f32, bool)> {
        if count == 0 || r.w < 9. || r.h < 7. {
            return None;
        }
        let t = self.theme;
        let dark = t.mode == ThemeMode::Dark;
        let glass = self.control_glass();
        let inner = r.inset(3.);
        let old = *selected;
        let width = inner.w / count as f32;
        let last = count - 1;
        let SelectionMotion { position: pos, target: wanted, pressure: press } =
            self.selection_motion(key, r, inner, count, selected)?;
        let color = if dark {
            Color::BLACK.fade(0.29)
        } else {
            t.shadow.fade(0.11)
        };
        self.p.rect_ex(
            r,
            Radii::all(r.h * 0.5),
            Paint::Solid(color),
            0.8,
            t.ink.fade(0.06),
        );
        let stretch = (wanted - pos).abs().min(1.) * 0.05 * width;
        let w = width + 4. * press + stretch;
        let h = inner.h + 4. * press;
        let x = inner.x + width * (pos.clamp(0., last as f32) + 0.5);
        let pill = Rect::new(x - w * 0.5, inner.center().y - h * 0.5, w, h);
        self.p.shadow(
            pill,
            h * 0.5,
            Shadow::new(0., 1.3, 5., 0., t.shadow.fade(0.15)),
        );
        let top = if dark { 0.20 } else { 0.96 };
        let base = if dark { 0.11 } else { 0.80 };
        let white = Color::WHITE;
        self.p.rect_ex(
            pill,
            Radii::all(h * 0.5),
            Paint::linear(
                168.,
                white.fade((top + 0.10 * glass * press).min(1.)),
                white.fade(base * (1. - 0.30 * press * glass)),
            ),
            0.9,
            white.fade(0.05 + 0.31 * glass),
        );
        Some((inner, pos, *selected != old))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ui: &mut Ui, x: f32, y: f32, button: bool, n: usize) {
        ui.controls.liquid = true;
        ui.app_icons.depth = 0.86;
        ui.touch = true;
        ui.begin(&FrameInput {
            width: 420,
            height: 260,
            scale: 1.,
            mouse: Some(Vec2::new(x, y)),
            buttons: MouseButtons(button as u8),
            time: n as f64 / 60.,
            ..Default::default()
        });
        ui.layer(1, ui.screen());
    }

    #[test]
    fn settling_has_bounded_overshoot_and_finishes_at_all_refresh_rates() {
        assert_eq!(Ease::Settle.apply(0.), 0.);
        for rate in [30, 60, 90, 120, 144] {
            let mut peak: f32 = 0.;
            for tick in 0..=rate {
                let v = Ease::Settle.apply(tick as f32 / rate as f32);
                peak = peak.max(v);
                assert!((0.0..=1.044).contains(&v));
            }
            assert!(peak > 1.039);
        }
        assert_eq!(Ease::Settle.apply(1.), 1.);
    }

    #[test]
    fn toggle_accepts_taps_and_dragging_past_an_edge_exactly_once() {
        let mut ui = Ui::new();
        let r = Rect::new(30., 43., 44., 26.);
        let mut on = false;
        for (n, (x, pressed, expected, change)) in [
            (45., false, false, false),
            (45., true, false, false),
            (45., false, true, true),
            (44., true, true, false),
            (85., true, true, false),
            (85., false, true, false),
            (65., true, true, false),
            (20., true, true, false),
            (20., false, false, true),
        ]
        .into_iter()
        .enumerate()
        {
            frame(&mut ui, x, 55., pressed, n);
            let response = ui.toggle(id("switch"), r, &mut on);
            assert_eq!(on, expected, "frame {n}");
            assert_eq!(response.clicked, change, "frame {n}");
            ui.end();
        }
    }

    #[test]
    fn dragging_a_segment_only_commits_on_release_and_can_be_canceled() {
        let mut ui = Ui::new();
        let mut selection = 0;
        for (n, (x, y, pressed, expected)) in [
            (35., 42., false, 0),
            (35., 42., true, 0),
            (221., 42., true, 0),
            (221., 42., false, 2),
            (221., 42., true, 2),
            (54., 42., true, 2),
            (54., 120., false, 2),
        ]
        .into_iter()
        .enumerate()
        {
            frame(&mut ui, x, y, pressed, n);
            let changed = ui.segmented(
                id("accent"),
                Rect::new(10., 20., 294., 45.),
                &["A", "B", "C"],
                &mut selection,
            );
            assert_eq!(selection, expected, "frame {n}");
            assert_eq!(changed, n == 3);
            ui.end();
        }
    }

    #[test]
    fn switch_surrenders_vertical_pans_and_reduced_motion_tracks_directly() {
        let mut ui = Ui::new();
        ui.look.animations = false;
        let key = id("wifi");
        let mut on = false;
        let mut offset = 0.;
        let r = Rect::new(30., 95., 44., 26.);
        for (n, (x, y, down)) in [
            (48., 107., false),
            (48., 107., true),
            (49., 61., true),
            (46., 106., false),
        ]
        .into_iter()
        .enumerate()
        {
            frame(&mut ui, x, y, down, n);
            ui.scroll(id("list"), ui.screen(), 650., &mut offset);
            ui.toggle(key, r, &mut on);
            ui.end();
        }
        assert!(!on);
        assert_eq!(ui.anims.get(id2(key, 0xCF01), ui.now), Some(0.));
        frame(&mut ui, 39., 110., false, 5);
        on = true;
        ui.toggle(key, r, &mut on);
        assert_eq!(ui.anims.get(id2(key, 0xCF01), ui.now), Some(1.));
    }

    #[test]
    fn sheets_separate_icon_captures_and_opaque_surfaces_need_none() {
        let mut ui = Ui::new();
        let panel = Rect::new(8., 4., 330., 221.);
        for (i, (alpha, blur, icons, expected)) in [
            (1., 32., false, 0),
            (0.73, 0., false, 0),
            (0.73, 32., false, 1),
            (1., 32., true, 1),
            (0.73, 32., true, 2),
        ]
        .into_iter()
        .enumerate()
        {
            frame(&mut ui, 22., 43., false, i);
            let mut surface = ui.menu_style();
            surface.fill = surface.fill.with_alpha(alpha);
            surface.blur = blur;
            ui.sheet(panel, 36., &surface, &[]);
            if icons {
                for n in 0..4 {
                    ui.lens(
                        Rect::new(25. + 70. * n as f32, 42., 58., 58.),
                        14.,
                        surface.fill,
                    );
                }
            }
            let frame = ui.p.end_frame();
            assert_eq!(
                frame.batches.iter().map(|b| b.capture).sum::<u32>(),
                expected
            );
            ui.end();
        }
    }

    #[test]
    fn glyph_selector_tracks_in_both_directions_and_releases_outside() {
        let mut ui = Ui::new();
        let r = Rect::new(30., 43., 86., 36.);
        let mut choice = 0;
        let glyphs = [Icon::IGrid, Icon::IList];
        for (n, (x, down, expected)) in [
            (45., false, 0),
            (45., true, 0),
            (89., true, 0),
            (89., false, 1),
            (85., true, 1),
            (24., false, 1),
            (83., true, 1),
            (43., false, 0),
        ]
        .into_iter()
        .enumerate()
        {
            frame(&mut ui, x, 56., down, n);
            let changed = ui.icon_segments(id("view"), r, &glyphs, &mut choice);
            assert_eq!(choice, expected, "frame {n}");
            assert_eq!(changed, matches!(n, 3 | 7));
            ui.end();
        }
    }

    #[test]
    fn slider_animation_preserves_model_and_very_narrow_tracks_are_safe() {
        let mut ui = Ui::new();
        let mut value = 0.15;
        let mut selection = 0;
        for (n, x) in [110., 210., 270., 295., 296., 312.].into_iter().enumerate() {
            frame(&mut ui, x, 60., (1..4).contains(&n), n);
            let changed = ui.slider(id("music"), Rect::new(10., 47., 300., 26.), &mut value);
            // Touch release at x=296 is the last measurement. Hovering
            // after release and letting the lens settle cannot move it.
            assert_eq!(changed, (1..=4).contains(&n), "frame {n}");
            let mut narrow = 0.5;
            ui.slider(id("narrow"), Rect::new(0., 139., 0., 8.), &mut narrow);
            for w in [0.1_f32, 11.9, 93.8] {
                ui.segmented(
                    id("solo"),
                    Rect::new(117.92, 191., w, 26.),
                    &["solo"],
                    &mut selection,
                );
            }
            ui.end();
        }
        assert!((value - 286. / 300.).abs() < 0.0001);
        assert_eq!(selection, 0);
    }
}
