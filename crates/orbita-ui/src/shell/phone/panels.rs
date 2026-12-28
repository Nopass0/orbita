//! Phone sheets share the desktop settings and notification actions.
//! The hit layer becomes interactive only when its coordinates are stable.
use super::{pull::Page, *};

mod controls;
mod history;

const PANEL_LAYER: u32 = 60_000;

/// Move only within the header's spare padding. Fade in after the entire
/// control row clears the leading edge, including in landscape. Hit testing
/// remains at the final coordinates and stays suspended during the drag.
fn header_motion(screen: Rect, header: Rect, k: f32) -> (f32, f32) {
    let slack = ((header.h - 46.) * 0.5 - 2.).clamp(0., 16.);
    let shift = -slack * (1. - k) * (1. - k);
    let edge = header.center().y + 23. + shift;
    let t = ((screen.bottom() * k - edge) / 36.).clamp(0., 1.);
    (shift, t * t * (3. - 2. * t))
}

impl Desktop {
    pub(in crate::shell) fn draw_phone_panel(&mut self) {
        // A dismissal must finish even after closing the shade or changing pages.
        let exit = history::dismissing(self);
        let Some(panel) = self.phone.as_ref().map(|p| &p.panel) else {
            return;
        };
        if !panel.visible() {
            self.notice_drag = None;
            return;
        }
        let k = panel.progress;
        let page = panel.page;
        let switching = panel.switch;
        let inert = panel.switching();
        let screen = self.ui.screen();
        self.ui.layer(PANEL_LAYER, screen);
        let held = inert.then(|| self.ui.hold_input());
        let t = self.ui.theme;
        let l = self.settings.language;
        let style = self.skin.style;
        let now = self.sys.clock().map(|c| self.settings.local_clock(c));
        let time = now
            .map(|c| format!("{:02}:{:02}", c.hour, c.minute))
            .unwrap_or_else(|| {
                format!(
                    "{:02}:{:02}",
                    self.stats.uptime as u64 / 3600,
                    self.stats.uptime as u64 / 60 % 60
                )
            });
        let gap = style.phone_panel_gap.min(screen.w * 0.045);
        let inset = (screen.w * 0.048).clamp(14., 32.);
        let tint = if t.mode == ThemeMode::Dark { 0.12 } else { 0.085 };
        let bg = t.surface_base.mix(t.accent, tint);
        // In flow mode the top row is the first thing to appear under the
        // finger. The reveal edge follows the gesture without a trailing
        // spring. Inertia belongs to the content alone.
        let flow = style.phone_panel_flow && self.ui.look.animations;
        let body = Rect::new(
            inset,
            TOP,
            screen.w - 2. * inset,
            (screen.h - TOP - BOTTOM).max(60.),
        );
        let header_h = (body.h * 0.105).clamp(54., 80.);
        let (header, area) = body.split_top(header_h);
        let (shift, fade) = if flow {
            header_motion(screen, header, k)
        } else {
            (-screen.h * (1. - k), (2. * k).min(1.))
        };
        let reveal = Rect::new(0., 0., screen.w, screen.h * k);
        // One backdrop shared across the entire grid. Cap material clipping
        // to the part already uncovered, including the bottom corners.
        let mut material = self.ui.glass_style();
        material.highlight = Color::TRANSPARENT;
        material.border = Color::TRANSPARENT;
        material.fill = bg.with_alpha(style.phone_panel_opacity);
        material.noise = 0.;
        let radius = style.phone_panel_radius * ((1. - k) * 7.).min(1.);
        self.ui
            .p
            .rect(screen, 0., Paint::Solid(Color::BLACK.fade(0.24 * k)));
        self.ui
            .p
            .glass(reveal, crate::geom::Radii::bottom(radius), &material, &[]);
        self.ui
            .push_clip(Rect::new(0., TOP, screen.w, (reveal.h - TOP).max(0.)), 0.);
        self.ui.p.push_transform(Vec2::ZERO, 1., Vec2::new(0., shift));
        self.ui.p.push_opacity(fade);
        let close = Rect::new(header.right() - 46., header.center().y - 23., 46., 46.);
        if round(&mut self.ui, id("pane-dismiss"), close, Icon::IClose) {
            self.center_open = false;
        }
        let adjustable = self.center_can_edit(page == Page::Notices);
        let room = if adjustable {
            let edit = close.translate(Vec2::new(-52., 0.));
            if round(&mut self.ui, id("pane-customize"), edit, if page == Page::Controls { Icon::IPlus } else { Icon::IPencil }) {
                self.edit_center(page == Page::Notices);
            }
            header.w - 106.
        } else { header.w - 55. };
        let label = if page == Page::Notices {
            l.text("Уведомления", "Notifications")
        } else {
            self.ui
                .locale
                .get("center.title", l.text("Центр управления", "Control Center"))
        };
        let font = tokens::TextStyle {
            size: (room * 0.099).clamp(17., 27.),
            line: 34.,
            tracking: -0.65,
            ..text::TITLE_LG
        };
        let label = self.ui.p.ellipsize(&font, label, room);
        self.ui.p.text_in(header, &font, &label, t.ink, 0.);
        // Staggered controls must never pass across the status row or
        // cover the edit button, even if the pull is held mid-animation.
        let clip_rows = flow && k < 1.;
        if clip_rows { self.ui.p.push_clip(area, 0.); }
        // Ease the new page into place if the opposite side of the status
        // bar is tapped while the shade is already open.
        self.ui.p.push_transform(
            area.center(),
            0.985 + 0.015 * switching,
            Vec2::new(
                (1. - switching) * if page == Page::Notices { -54. } else { 54. },
                0.,
            ),
        );
        self.ui.p.push_opacity(0.45 + 0.55 * switching);
        match page {
            Page::Notices => history::show(self, area, gap, now, exit),
            Page::Controls => controls::show(self, area, gap),
        }
        self.ui.p.pop_opacity();
        self.ui.p.pop_transform();
        if clip_rows { self.ui.p.pop_clip(); }
        self.ui.p.pop_opacity();
        self.ui.p.pop_transform();
        self.ui.pop_clip();
        if k > 0.001 {
            let status = Rect::new(0., 0., screen.w, TOP);
            self.phone_status(
                &time,
                status,
                false,
                t.ink,
                if reveal.h < TOP { bg } else { Color::TRANSPARENT },
                None,
            );
        }
        if let Some(input) = held {
            self.ui.resume_input(input);
        }
        if !self.center_open && k > 0. && !inert {
            self.ui.anims.mark_active();
        }
    }
}

fn round(ui: &mut Ui, key: u64, r: Rect, glyph: Icon) -> bool {
    let t = ui.theme;
    let resp = ui.interact(key, r);
    let k = ui.hover_t(key, resp.down);
    let bg = t.surface_overlay.mix(t.accent_soft, k).with_alpha(0.8);
    let hit = r.inset(2. + 2. * k);
    ui.lens(hit, hit.h / 2., bg);
    ui.icon_w(glyph, hit.center_box(21., 21.), t.ink, 1.14);
    resp.clicked
}

fn caption(ui: &mut Ui, bounds: Rect, label: &str, style: &tokens::TextStyle, color: Color, align: f32) {
    let value = ui.p.ellipsize(style, label, bounds.w.max(0.));
    ui.p.text_in(bounds, style, &value, color, align);
}

fn card(ui: &mut Ui, rect: Rect, radius: f32, pressed: f32, active: f32) {
    let t = ui.theme;
    let base = t.surface_overlay.with_alpha(0.85 - 0.19 * ui.app_icons.depth);
    let fill = base
        .mix(t.accent_soft.with_alpha(0.98), active)
        .mix(t.ink, 0.085 * pressed);
    ui.lens(rect, radius.min(rect.h / 2.), fill);
}

#[cfg(test)]
mod tests;
