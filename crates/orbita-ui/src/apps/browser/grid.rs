//! Tab overview uses the first few real document runs. It never reloads a
//! page, requests a thumbnail from a site, or duplicates a page framebuffer.
use super::{BrowserApp, Tab, TabAction, location, profile};
use crate::{
    apps::{AppCx, AppKind, draw_app_icon},
    geom::Rect,
    gfx::Paint,
    icons::Icon,
    tokens::text,
    ui::{CursorKind, Ui, id2},
};
use orbita_abi::appearance::Language;

impl Tab {
    pub(super) fn caption(&self, l: Language) -> &str {
        if self.url() == location::HOME {
            l.text("Новая вкладка", "New tab")
        } else if self.document.title.is_empty() {
            profile::short_title(self.url())
        } else {
            &self.document.title
        }
    }

    pub(super) fn symbol(&self, ui: &mut Ui, r: Rect) {
        let t = ui.theme;
        if self.pending.is_some() {
            let phase = if ui.look.animations {
                ui.anims.mark_active();
                (ui.now * 10.) as usize
            } else {
                0
            };
            let center = r.center();
            for n in 0..8 {
                let a = (n as f32) * core::f32::consts::FRAC_PI_4;
                let x = center.x + libm::cosf(a) * r.w * 0.38;
                let y = center.y + libm::sinf(a) * r.h * 0.38;
                let size = r.w * 0.18;
                let weight = ((n + 8 - (phase % 8)) % 8) as f32;
                ui.p.rect(
                    Rect::new(x - size / 2., y - size / 2., size, size),
                    size / 2.,
                    Paint::Solid(t.accent_text.fade(0.18 + weight * 0.115)),
                );
            }
        } else if self.url() == location::HOME {
            draw_app_icon(ui, AppKind::Browser, r, false);
        } else {
            let glyph = if self.url().starts_with('/') {
                Icon::IFile
            } else {
                Icon::IGlobe
            };
            ui.icon(glyph, r, t.ink_muted);
        }
    }

    fn preview(&self, ui: &mut Ui, pane: Rect, l: Language) {
        let t = ui.theme;
        if self.url() == location::HOME {
            let s = pane.h.min(46.);
            draw_app_icon(ui, AppKind::Browser, pane.center_box(s, s), false);
        } else if self.document.spans.is_empty() {
            self.symbol(ui, pane.center_box(24., 24.));
        } else {
            let mut y = pane.y;
            for span in self
                .document
                .spans
                .iter()
                .filter(|s| !s.content.trim().is_empty())
                .take(6)
            {
                if y + 16. > pane.bottom() {
                    break;
                }
                let label = if y == pane.y {
                    text::LABEL_13
                } else {
                    text::LABEL_SM
                };
                let line = span
                    .content
                    .trim()
                    .lines()
                    .next()
                    .unwrap_or(self.caption(l));
                let line = line
                    .get(..line.floor_char_boundary(192))
                    .unwrap_or_default();
                let title = ui.p.ellipsize(&label, line, pane.w);
                let ink = if span.style.link.is_some() {
                    t.accent_text
                } else if y == pane.y {
                    t.ink
                } else {
                    t.ink_muted
                };
                ui.p.text_in(Rect::new(pane.x, y, pane.w, 16.), &label, &title, ink, 0.);
                y += 18.;
            }
        }
    }
}

impl BrowserApp {
    pub(super) fn grid(&mut self, cx: &mut AppCx, body: Rect) {
        let l = cx.settings.language;
        let id = cx.id("browser-grid");
        let ui = &mut *cx.ui;
        let t = ui.theme;
        let d = ui.views.browser;
        let phone = ui.touch;
        let (area, bar) = if phone {
            body.split_bottom(d.phone_height)
        } else {
            let (bar, area) = body.split_top(d.height);
            (area, bar)
        };
        ui.p.rect(body, 0., Paint::Solid(d.surface.color(t)));
        ui.p.rect(bar, 0., Paint::Solid(d.bar.color(t)));
        let mut action = None;
        let (plus, rest) = bar.inset_xy(d.inset, 0.).split_left(68.);
        let (title, done) = rest.split_right(68.);
        if ui
            .icon_button(
                id2(id, 1),
                plus.split_left(40.).0.center_box(38., 38.),
                Icon::IPlus,
                false,
            )
            .clicked
        {
            action = Some(TabAction::New);
        }
        let label = alloc::format!("{}  {}", l.text("Вкладки", "Tabs"), self.tabs.len());
        ui.p.text_in(title, &text::TITLE_SM, &label, t.ink, 0.5);
        let hit = ui.interact(id2(id, 2), done);
        if hit.hovered {
            ui.cursor = CursorKind::Hand;
        }
        ui.p.text_in(
            done,
            &text::TITLE_SM,
            l.text("Готово", "Done"),
            t.accent_text,
            0.85,
        );
        if hit.clicked {
            action = Some(TabAction::Overview);
        }
        let margin = d.inset;
        let bounds = area.inset_xy(margin / 2., 0.);
        let cols = if phone && bounds.w >= 260. {
            2
        } else {
            ((bounds.w / 220.) as usize).clamp(1, 4)
        };
        let step = bounds.w / cols as f32;
        let row = (if phone { step * 1.28 } else { step * 0.81 }).clamp(154., 268.);
        let height = self.tabs.len().div_ceil(cols) as f32 * row + margin;
        let offset = ui.scroll(id2(id, 3), bounds, height, &mut self.scroll);
        ui.push_clip(area, 0.);
        for (i, tab) in self.tabs.iter().enumerate() {
            let cell = Rect::new(
                bounds.x + (i % cols) as f32 * step,
                bounds.y + margin / 2. + (i / cols) as f32 * row - offset,
                step,
                row,
            );
            if cell.bottom() < bounds.y || cell.y > bounds.bottom() {
                continue;
            }
            let card = cell.inset(margin / 2.);
            let (head, body) = card.split_top(if phone { 44. } else { 40. });
            let (title, x) = head.split_right(head.h);
            let key = id2(id, tab.slot + 100);
            let close = ui.interact(id2(key, 2), x.inset(1.));
            let hit = ui.interact(key, card);
            let hover = ui.hover_t(key, hit.hovered);
            if close.clicked {
                action = Some(TabAction::Close(i));
            } else if hit.clicked {
                action = Some(TabAction::Show(i));
            }
            if hit.hovered || close.hovered {
                ui.cursor = CursorKind::Hand;
            }
            let radius = d.home_radius.min(18.);
            ui.p.rect(
                card,
                radius,
                Paint::Solid(d.paper.color(t).mix(t.accent, 0.035 * hover)),
            );
            ui.p.rect(
                head,
                crate::geom::Radii::top(radius),
                Paint::Solid(d.bar.color(t)),
            );
            let selected = i == self.active;
            ui.p.stroke_rect(
                card,
                radius,
                if selected { 2.5 } else { 1. },
                if selected {
                    t.accent_line
                } else {
                    t.stroke_default
                },
            );
            let (lead, title) = title.split_left(36.);
            tab.symbol(ui, lead.center_box(18., 18.));
            let name = ui.p.ellipsize(&text::LABEL_13, tab.caption(l), title.w);
            ui.p.text_in(title, &text::LABEL_13, &name, t.ink, 0.);
            ui.icon(
                Icon::IClose,
                x.center_box(16., 16.),
                if close.hovered { t.danger } else { t.ink_muted },
            );
            let (preview, site) = body.inset_xy(14., 8.).split_bottom(23.);
            tab.preview(ui, preview, l);
            if tab.url() != location::HOME {
                let address =
                    ui.p.ellipsize(&text::LABEL_SM, profile::short_title(tab.url()), site.w);
                ui.p.text_in(site, &text::LABEL_SM, &address, t.ink_muted, 0.5);
            }
        }
        ui.pop_clip();
        if let Some(cmd) = action {
            self.action(cx, cmd);
        }
    }
}
