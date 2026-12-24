//! Tab overview. The preview paints a bounded sample from the existing
//! layout. Switching views does not wake a hidden player or submit input.
use super::{BrowserApp, Tab, TabAction, location, profile};
use crate::{
    anim::Ease,
    apps::{AppCx, AppKind, draw_app_icon},
    geom::{Rect, Vec2},
    gfx::{Paint, Shadow},
    icons::Icon,
    tokens::{motion, text},
    ui::{CursorKind, Ui, id2},
};
use orbita_abi::appearance::Language;

impl Tab {
    pub(super) fn caption(&self, l: Language) -> &str {
        if self.panel != super::Panel::Page {
            self.panel.visual(l).0
        } else if self.private && self.url() == location::HOME {
            l.text("Инкогнито", "Private tab")
        } else if self.url() == location::HOME {
            l.text("Новая вкладка", "New tab")
        } else if self.document.title.is_empty() {
            profile::short_title(self.url())
        } else {
            &self.document.title
        }
    }

    pub(super) fn symbol(&self, ui: &mut Ui, r: Rect) {
        let t = ui.theme;
        if self.private {
            ui.icon(Icon::IShield, r, t.accent_text);
        } else if self.panel != super::Panel::Page {
            ui.icon(self.panel.visual(self.language).1, r, t.ink_muted);
        } else if self.pending.is_some() {
            ui.activity(r, t.accent_text);
        } else if self.session.asleep() {
            ui.icon(Icon::IMoon, r, t.ink_muted);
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

    fn summary(&self, ui: &mut Ui, pane: Rect, l: Language) {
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
        let reveal = if ui.look.animations && d.overview_motion > 0. {
            ui.anim(id2(id, 0x340), 1., d.overview_motion, Ease::Out)
        } else {
            1.
        };
        let base = d.surface.color(t);
        ui.p.rect(
            body,
            0.,
            Paint::linear(160., base.mix(t.amb_blue, 0.13), base),
        );
        if d.toolbar_glass {
            ui.p.fresh_lenses();
            ui.lens(bar, 0., d.bar.color(t).fade(0.86));
        } else {
            ui.p.rect(bar, 0., Paint::Solid(d.bar.color(t)));
        }
        let mut action = None;
        let restore = !self.tabs[self.active].private && !self.closed.is_empty() && bar.w >= 282.;
        let (plus, rest) = bar
            .inset_xy(d.inset, 0.)
            .split_left(if restore { 84. } else { 68. });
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
        if restore {
            let button = plus.split_right(40.).1.center_box(38., 38.);
            let action_restore = ui.icon_button(id2(id, 4), button, Icon::IHistory, false);
            if action_restore.hovered {
                ui.show_tooltip(
                    l.text(
                        "Вернуть закрытую вкладку  Ctrl Shift T",
                        "Reopen closed tab  Ctrl Shift T",
                    ),
                    button,
                );
            }
            if action_restore.clicked {
                action = Some(TabAction::Restore);
            }
        }
        let label = alloc::format!("{}  {}", l.text("Вкладки", "Tabs"), self.tabs.len());
        ui.p.text_in(title, &text::TITLE_SM, &label, t.ink, 0.5);
        let hit = ui.interact(id2(id, 2), done);
        let done_hover = ui.hover_t(id2(id, 8), hit.hovered);
        let pill = done.center_box(done.w, (done.h - 12.).clamp(32., 42.));
        ui.p.rect(
            pill,
            pill.h / 2.,
            Paint::Solid(t.accent.with_alpha(0.12 + done_hover * 0.1)),
        );
        if hit.hovered {
            ui.cursor = CursorKind::Hand;
        }
        ui.p.text_in(
            done,
            &text::TITLE_SM,
            l.text("Готово", "Done"),
            t.accent_text,
            0.5,
        );
        if hit.clicked {
            action = Some(TabAction::Overview);
        }
        let margin = d.inset;
        let bounds = area.inset_xy(margin / 2., 0.);
        let cols = if phone && bounds.w >= 260. && bounds.w < 600. {
            2.min(d.overview_columns)
        } else {
            ((bounds.w / 210.) as usize).clamp(1, d.overview_columns)
        };
        let cols = if phone { cols.min(2) } else { cols };
        let step = bounds.w / cols as f32;
        let row = (if phone { step * 1.28 } else { step * 0.81 }).clamp(154., 268.);
        let height = self.tabs.len().div_ceil(cols) as f32 * row + margin;
        let offset = ui.scroll(id2(id, 3), bounds, height, &mut self.scroll);
        ui.push_clip(area, 0.);
        for (i, tab) in self.tabs.iter().enumerate() {
            let key = id2(id, tab.slot + 100);
            let left = ui.anim(
                id2(key, 5),
                (i % cols) as f32 * step,
                motion::BASE,
                Ease::Out,
            );
            let top = ui.anim(
                id2(key, 6),
                (i / cols) as f32 * row,
                motion::BASE,
                Ease::Out,
            );
            let cell = Rect::new(
                bounds.x + left,
                bounds.y + margin / 2. + top - offset,
                step,
                row,
            );
            if cell.bottom() < bounds.y || cell.y > bounds.bottom() {
                continue;
            }
            let selected = i == self.active;
            let card = cell.inset(margin / 2.);
            let appear = if selected {
                reveal
            } else {
                (reveal * 1.09 - 0.09).max(0.)
            };
            let card = card
                .translate(Vec2::new(0., (1. - appear) * 17.))
                .inset((1. - appear) * if selected { 1. } else { 6. });
            ui.p.push_opacity(0.58 + 0.42 * appear);
            let head_height = if phone { 44. } else { 40. };
            let x = card.split_top(head_height).0.split_right(head_height).1;
            let close = ui.interact(id2(key, 2), x.inset(1.));
            let hit = ui.interact(key, card);
            let hover = ui.hover_t(key, hit.hovered);
            let drag = if phone && self.tabs.len() > 1 {
                self.drag.track(ui, key, hit.pressed, card.w)
            } else {
                Default::default()
            };
            if close.clicked || drag.commit {
                action = Some(TabAction::Close(i));
            } else if hit.clicked && !drag.block_click && !ui.panning() {
                action = Some(TabAction::Show(i));
            }
            if hit.hovered || close.hovered {
                ui.cursor = CursorKind::Hand;
            }
            let radius = d.overview_radius.min(card.w.min(card.h) * 0.32);
            let press = ui.anim(
                id2(key, 7),
                if hit.down && !drag.block_click {
                    2.
                } else {
                    0.
                },
                motion::FAST,
                Ease::Out,
            );
            ui.push_clip(cell, 0.);
            if drag.x.abs() > 1. {
                let reveal = drag.x.abs();
                let alpha = (reveal / 64.).clamp(0., 1.);
                ui.p.rect(
                    card,
                    radius,
                    Paint::Solid(t.danger.fade(0.08 + alpha * 0.12)),
                );
                if reveal > 30. {
                    let strip = if drag.x < 0. {
                        card.split_right(reveal).1
                    } else {
                        card.split_left(reveal).0
                    };
                    ui.icon(
                        Icon::ITrash,
                        strip.center_box(21., 21.),
                        t.danger.fade(alpha),
                    );
                }
            }
            let card = card.translate(Vec2::new(drag.x, 0.)).inset(press);
            let (head, body) = card.split_top(head_height);
            let (title, x) = head.split_right(head.h);
            let paper = d.paper.color(t);
            ui.p.shadow(
                card,
                radius,
                Shadow::new(
                    0.,
                    2.5,
                    8.,
                    -2.,
                    crate::Color::BLACK.with_alpha(0.12 + 0.05 * hover),
                ),
            );
            ui.p.rect(card, radius, Paint::Solid(paper));
            let fill = d
                .bar
                .color(t)
                .mix(t.accent, 0.03 * hover + if selected { 0.09 } else { 0. });
            ui.p.rect(head, crate::geom::Radii::top(radius), Paint::Solid(fill));
            let private = tab.private || d.overview_preview == 2;
            let is_home = tab.url() == location::HOME;
            let (lead, title) = title.split_left(36.);
            if private {
                ui.icon(Icon::ILock, lead.center_box(15., 15.), t.ink_muted);
            } else {
                tab.symbol(ui, lead.center_box(18., 18.));
            }
            let name = if private {
                alloc::format!("{} {}", l.text("Вкладка", "Tab"), i + 1)
            } else {
                ui.p.ellipsize(&text::LABEL_13, tab.caption(l), title.w)
            };
            ui.p.text_in(title, &text::LABEL_13, &name, t.ink, 0.);
            ui.icon(
                Icon::IClose,
                x.center_box(16., 16.),
                if close.hovered { t.danger } else { t.ink_muted },
            );
            let (preview, site) = if is_home || private {
                (body, Rect::default())
            } else {
                body.split_bottom(27.)
            };
            ui.push_clip(preview, 0.);
            if private || is_home {
                ui.p.rect(
                    preview,
                    crate::geom::Radii::bottom(radius),
                    Paint::linear(
                        152.,
                        paper.mix(t.amb_blue, 0.24),
                        paper.mix(t.amb_indigo, 0.08),
                    ),
                );
                if private {
                    ui.icon(Icon::ILock, preview.center_box(30., 30.), t.ink_muted);
                } else {
                    tab.summary(ui, preview, l);
                }
            } else if d.overview_preview != 0 || !tab.thumbnail(ui, preview) {
                tab.summary(ui, preview.inset_xy(12., 6.), l);
            }
            ui.pop_clip();
            if !is_home && !private {
                ui.p.rect(site, crate::geom::Radii::bottom(radius), Paint::Solid(fill));
                let r = site.inset_xy(12., 0.);
                let address =
                    ui.p.ellipsize(&text::LABEL_SM, profile::short_title(tab.url()), r.w);
                ui.p.text_in(r, &text::LABEL_SM, &address, t.ink_muted, 0.5);
            }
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
            ui.pop_clip();
            ui.p.pop_opacity();
        }
        ui.pop_clip();
        if let Some(cmd) = action {
            self.action(cx, cmd);
        }
    }
}
