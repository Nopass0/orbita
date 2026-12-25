//! A wallpaper-only eyedropper. Never reads the scene behind an app.
use super::*;

#[derive(Default)]
pub(super) struct Picker {
    active: bool,
    point: Option<Vec2>,
    pub(super) fade: f32,
}

impl Picker {
    pub(super) fn available(d: &Desktop) -> bool {
        d.skin.customize.contains(&7) && d.ui.p.frame().bitmap_background.is_some()
    }

    pub(super) fn progress(&mut self, d: &mut Desktop, open: bool) -> bool {
        let cancel = self.active && d.ui.input.pressed(Key::Escape);
        if !open || cancel || !Self::available(d) {
            self.active = false;
            self.point = None;
        }
        self.fade = d.ui.anim(
            id("wallpaper-sampling"),
            if self.active { 1. } else { 0. },
            if open {
                d.skin.style.customize_duration
            } else {
                0.
            },
            Ease::Soft,
        );
        cancel
    }

    pub(super) fn button(&mut self, d: &mut Desktop, rect: Rect) {
        let ui = &mut d.ui;
        let key = id("wallpaper-sampler");
        let hit = ui.interact(key, rect);
        let pressure = ui.hover_t(key, hit.down);
        let face = rect.inset(4. + pressure * 2.);
        ui.p.rect_ex(
            face,
            crate::geom::Radii::all(face.h * 0.5),
            Paint::linear(
                162.,
                ui.theme.ink.fade(0.14 + pressure * 0.12),
                ui.theme.ink.fade(0.065),
            ),
            0.9,
            ui.theme.ink.fade(0.14),
        );
        ui.icon_w(Icon::IPipette, face.inset(7.5), ui.theme.ink, 1.17);
        if hit.clicked {
            self.active = true;
            self.point = None;
            ui.anims.mark_active();
        }
    }

    pub(super) fn draw(&mut self, d: &mut Desktop) {
        let Some(wall) = d.ui.p.frame().bitmap_background.clone() else {
            return;
        };
        let ui = &mut d.ui;
        let screen = ui.screen();
        let margin = 16.;
        let bar = Rect::new(
            margin,
            screen.bottom() - BOTTOM - 62.,
            screen.w - 2. * margin,
            58.,
        );
        let cancel = Rect::new(bar.x + 6., bar.y + 5., 48., 48.);
        let sample = Rect::new(screen.x, TOP, screen.w, (bar.y - TOP - 8.).max(0.));
        let live = self.active && self.fade > 0.92;
        if live && ui.left_pressed() && sample.contains(ui.mouse) {
            self.point = Some(ui.mouse);
        }
        if let Some(p) = &mut self.point {
            if ui.input.mouse.is_none() {
                self.point = None;
            } else {
                if sample.contains(ui.mouse) {
                    *p = ui.mouse;
                }
                if ui.left_released() {
                    if sample.contains(ui.mouse) {
                        d.settings.accent =
                            AccentChoice::from_wallpaper(wall.cover_color(screen, *p));
                        self.active = false;
                    }
                    self.point = None;
                    ui.anims.mark_active();
                }
            }
        }
        if self.fade <= 0.001 {
            return;
        }
        let held = (!live).then(|| ui.hold_input());
        let t = ui.theme;
        ui.p.push_opacity(self.fade);
        ui.lens(
            bar,
            bar.h * 0.5,
            t.surface_raised.with_alpha(d.skin.style.customize_opacity),
        );
        if ui
            .icon_button(id("cancel-wallpaper-sampler"), cancel, Icon::IClose, false)
            .clicked
        {
            self.active = false;
            self.point = None;
            ui.anims.mark_active();
        }
        let label = bar.inset_xy(59., 0.);
        let msg = d.settings.language.text("Цвет с обоев", "Sample wallpaper");
        ui.p.text_in(label, &text::TITLE_SM, msg, t.ink, 0.5);
        if let Some(p) = self.point {
            let c = wall.cover_color(screen, p);
            let circle = Rect::new(p.x - 12., p.y - 12., 24., 24.);
            ui.p.stroke_rect(circle, 12., 3., Color::BLACK.fade(0.57));
            ui.p.stroke_rect(circle.inset(1.), 11., 2., Color::WHITE);
            let x = p.x.clamp(screen.x + 50., screen.right() - 50.);
            let y = if p.y < TOP + 132. {
                p.y + 83.
            } else {
                p.y - 83.
            };
            let loupe = Rect::new(x - 40., y - 40., 80., 80.);
            ui.p.shadow(
                loupe,
                40.,
                crate::gfx::Shadow::new(0., 5., 14., 0., Color::BLACK.fade(0.31)),
            );
            ui.p.rect(loupe, 40., Paint::Solid(c));
            ui.push_clip(loupe.inset(9.), 31.);
            for j in -4..=4 {
                for i in -4..=4 {
                    let offset = Vec2::new(i as f32, j as f32);
                    let cell = Rect::new(x - 4. + offset.x * 8., y - 4. + offset.y * 8., 8., 8.);
                    ui.p.rect(
                        cell,
                        0.,
                        Paint::Solid(wall.cover_color(screen, p.add(offset.scale(2.)))),
                    );
                }
            }
            ui.p.stroke_rect(loupe.center_box(10., 10.), 1., 1.5, Color::BLACK.fade(0.66));
            ui.p.stroke_rect(loupe.center_box(8., 8.), 1., 1., Color::WHITE);
            ui.pop_clip();
            ui.p.stroke_rect(loupe, 40., 2.3, Color::WHITE);
            ui.p.stroke_rect(loupe.inset(9.), 31., 1., Color::WHITE.fade(0.65));
            let color = bar.split_right(49.).1.center_box(30., 30.);
            ui.p.rect(color, 15., Paint::Solid(c));
            ui.p.stroke_rect(color, 15., 1.4, Color::WHITE);
        }
        ui.p.pop_opacity();
        if let Some(held) = held {
            ui.resume_input(held);
        }
    }
}
