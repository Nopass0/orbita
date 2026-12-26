//! Window library. Removing a row never deletes a downloaded file. The reader
//! never passes a raw profile string to the installer. A user click on
//! an Orbita-generated APK entry reconstructs just its numbered basename.
use super::{BOOKMARKS, DOWNLOADS, Panel, Tab, TabAction, chrome, location, profile};
use crate::{
    apps::{AppCx, AppKind, Request},
    geom::Rect,
    gfx::Paint,
    icons::Icon,
    shell::{Notice, Status},
    tokens::text,
    ui::{ButtonKind, ButtonSize, CursorKind, id2},
};
use orbita_abi::shell_actions as sdk;

impl Tab {
    pub(super) fn library(&mut self, cx: &mut AppCx, area: Rect) {
        let l = self.language;
        let scope = id2(cx.id("browser-lib"), self.slot);
        let ui = &mut *cx.ui;
        let t = ui.theme;
        let d = ui.views.browser;
        let wide = area.w >= 640. && area.h >= 288.;
        let (rail, page) = if wide {
            area.split_left((area.w * 0.24).clamp(172., 230.))
        } else {
            area.split_top(55.)
        };
        let original = self.panel;
        let mut panel = original;
        ui.p.rect(rail, 0., Paint::Solid(d.bar.color(t)));
        if wide {
            let title = rail.inset_xy(d.inset + 10., 0.).split_top(69.).0;
            ui.p.text_in(
                title,
                &text::TITLE_MD,
                l.text("Библиотека", "Library"),
                t.ink,
                0.,
            );
            ui.p.rect(rail.split_right(1.).1, 0., Paint::Solid(t.stroke_subtle));
        }
        let items = rail.inset_xy(d.inset.min(rail.w * 0.06), 0.);
        let step = items.w / d.library.iter().len() as f32;
        for (i, key) in d.library.iter().enumerate() {
            let action = sdk::BROWSER_LIBRARY[key];
            let Some(next) = chrome::panel_for(action) else {
                continue;
            };
            let (name, glyph, _) = chrome::label(l, action);
            let id = id2(scope, key as u64);
            let selected = self.panel == next;
            if wide {
                let r = Rect::new(items.x, items.y + 68. + i as f32 * 43., items.w, 40.);
                if ui.nav_item(id, r, Some(glyph), name, selected).clicked {
                    panel = next;
                }
            } else {
                let r = Rect::new(items.x + i as f32 * step, items.y, step, items.h);
                let hit = ui.interact(id, r);
                let k = ui.hover_t(id, hit.hovered);
                if selected || k > 0.01 {
                    ui.p.rect(
                        r.inset_xy(3., 6.),
                        13.,
                        Paint::Solid(if selected {
                            t.accent_soft
                        } else {
                            t.stroke_subtle.fade(k)
                        }),
                    );
                }
                let ink = if selected { t.accent_text } else { t.ink_muted };
                if step >= 76. {
                    ui.icon(glyph, r.split_top(34.).0.center_box(18., 18.), ink);
                    ui.p.text_in(r.split_bottom(23.).1, &text::LABEL_SM, name, ink, 0.5);
                } else {
                    ui.icon(glyph, r.center_box(22., 22.), ink);
                }
                if hit.hovered {
                    ui.cursor = CursorKind::Hand;
                    if !ui.touch {
                        ui.show_tooltip(name, r);
                    }
                }
                if hit.clicked {
                    panel = next;
                }
            }
        }
        let margin = if wide { d.inset * 1.8 } else { d.inset };
        let width = page.w.min(d.reading);
        let pane = page.center_box(width, page.h).inset_xy(margin, 0.);
        let (head, body) = pane.split_top(if wide { 69. } else { 59. });
        let (title, close) = head.split_right(42.);
        let (name, _, _) = chrome::label(l, original.key());
        ui.p.text_in(title, &text::TITLE_LG, name, t.ink, 0.);
        let hit = ui.icon_button(
            id2(scope, 10),
            close.center_box(37., 37.),
            Icon::IClose,
            false,
        );
        if hit.hovered {
            ui.show_tooltip(l.text("Вернуться на страницу", "Return to page"), close);
        }
        if hit.clicked {
            panel = Panel::Page;
        }
        if body.h >= 24. {
            ui.push_clip(body.inset_xy(-margin * 0.8, 0.), 0.);
            match self.panel {
                Panel::Settings => self.settings(cx, body),
                Panel::Extensions => self.extensions_view(cx, body),
                _ => self.list(cx, body),
            }
            cx.ui.pop_clip();
        }
        if panel != original {
            self.show_panel(cx, panel);
        }
    }

    fn list(&mut self, cx: &mut AppCx, pane: Rect) {
        let scope = id2(cx.id("browser-items"), self.slot * 8 + self.panel as u64);
        let live = if self.panel == Panel::Downloads && !self.files.empty() {
            let Some(view) = self.file_rows(cx, pane, scope) else {
                return;
            };
            if self.downloads.is_empty() {
                return;
            }
            Some(view)
        } else {
            None
        };
        let l = self.language;
        let ui = &mut *cx.ui;
        let t = ui.theme;
        let d = ui.views.browser;
        let downloads = self.panel == Panel::Downloads;
        let (items, file, icon, empty) = match self.panel {
            Panel::History => (
                &self.visited,
                profile::VISITS,
                Icon::IHistory,
                if self.prefs.record {
                    l.text(
                        "Здесь появятся посещённые страницы",
                        "Pages you visit appear here",
                    )
                } else {
                    l.text("Запись истории отключена", "History is off")
                },
            ),
            Panel::Bookmarks => (
                &self.bookmarks,
                BOOKMARKS,
                Icon::IBook,
                l.text(
                    "Добавьте страницу в закладки",
                    "Save a page to your bookmarks",
                ),
            ),
            _ => (
                &self.downloads,
                profile::SAVED,
                Icon::IDownload,
                l.text(
                    "Здесь появятся сохранённые файлы",
                    "Your saved files appear here",
                ),
            ),
        };
        if items.is_empty() {
            let r = pane.center_box(pane.w, 96.);
            let (lead, msg) = r.split_top(49.);
            ui.icon(icon, lead.center_box(38., 38.), t.ink_faint);
            ui.p.text_in(msg, &text::BODY_MD, empty, t.ink_muted, 0.5);
            return;
        }
        let step = 65.;
        let (height, offset) = live.unwrap_or_else(|| {
            let height = items.len() as f32 * step + 14.;
            (
                height,
                ui.scroll(scope, pane, height, &mut self.list_scroll),
            )
        });
        let mut open = None;
        let mut remove = None;
        for (i, url) in items
            .iter()
            .rev()
            .enumerate()
            .skip((offset / step) as usize)
        {
            let r = Rect::new(
                pane.x,
                pane.y + i as f32 * step - offset,
                pane.w - if height > pane.h { 12. } else { 0. },
                step - 3.,
            );
            if r.y >= pane.bottom() {
                break;
            }
            let id = id2(scope, i as u64 + 10);
            let (body, x) = r.split_right(40.);
            let (body, reveal) = body.split_right(if downloads { 40. } else { 0. });
            let hit = ui.interact(id, body);
            let k = ui.hover_t(id, hit.hovered);
            if k > 0.001 {
                ui.p.rect(
                    r,
                    d.home_radius.min(12.),
                    Paint::Solid(t.stroke_subtle.fade(k)),
                );
            }
            let (lead, rest) = body.split_left(50.);
            let surface = lead.center_box(36., 36.);
            ui.p.rect(surface, 11., Paint::Solid(t.accent_soft));
            let item = if url.starts_with('/') {
                Icon::IFile
            } else if url == location::HELP {
                Icon::ICompass
            } else {
                Icon::IGlobe
            };
            ui.icon(item, lead.center_box(19., 19.), t.accent_text);
            let (name, value) = rest.inset_xy(4., 10.).split_top(22.);
            ui.p.text_in(name, &text::LABEL_MD, profile::short_title(url), t.ink, 0.);
            ui.p.text_in(value, &text::BODY_SM, url, t.ink_muted, 0.);
            if i + 1 < items.len() {
                ui.p.rect(
                    Rect::new(rest.x, r.bottom() + 1., r.right() - rest.x, 1.),
                    0.,
                    Paint::Solid(t.stroke_subtle),
                );
            }
            if hit.hovered {
                ui.cursor = CursorKind::Hand;
                ui.show_tooltip(url, r);
            }
            if hit.clicked {
                open = Some(url.clone());
            }
            if downloads {
                let hit = ui.icon_button(
                    id2(id, 1),
                    reveal.center_box(36., 38.),
                    Icon::IFolder,
                    false,
                );
                if hit.hovered {
                    ui.show_tooltip(l.text("Открыть папку", "Open folder"), reveal);
                }
                if hit.clicked {
                    cx.requests
                        .push(Request::Open(AppKind::Files, Some(DOWNLOADS.into())));
                }
            }
            let hit = ui.icon_button(id2(id, 2), x.center_box(36., 38.), Icon::IClose, true);
            if hit.hovered {
                ui.show_tooltip(l.text("Убрать из списка", "Remove from list"), x);
            }
            if hit.clicked {
                remove = Some(url.clone());
            }
        }
        if let Some(url) = remove {
            if let Err(error) = self.remove_item(cx.sys, file, &url) {
                cx.notify(Notice::new("Orbita", &error, Status::Warning));
            }
        } else if let Some(path) = open {
            if downloads
                && let Some(request) =
                    super::download::Android::saved(&path).and_then(|entry| entry.request())
            {
                cx.requests.push(request);
            } else {
                self.navigate(&path, cx.sys);
            }
        }
    }

    fn settings(&mut self, cx: &mut AppCx, pane: Rect) {
        let l = self.language;
        let scope = id2(cx.id("browser-prefs"), self.slot);
        let ui = &mut *cx.ui;
        let d = ui.views.browser;
        let t = ui.theme;
        let mut p = self.prefs;
        let strip = pane.w < 290.;
        let height = |i| {
            if self.private && matches!(i, 3 | 8 | 9) {
                0.
            } else if strip && i < 2 {
                d.settings_height + 27.
            } else {
                d.settings_height
            }
        };
        let content = d.preferences().map(height).sum::<f32>() + 83.;
        let offset = ui.scroll(scope, pane, content, &mut self.list_scroll);
        let w = pane.w - if content > pane.h { 14. } else { 0. };
        let mut y = pane.y - offset;
        for i in d.preferences() {
            let h = height(i);
            if h == 0. {
                continue;
            }
            let bounds = Rect::new(pane.x, y, w, h - 4.);
            y += h;
            let id = id2(scope, i as u64 + 20);
            let (label, icon) = match i {
                0 => (l.text("Поиск", "Search"), Icon::ISearch),
                1 => (l.text("Масштаб", "Page zoom"), Icon::IDisplay),
                2 => (l.text("Стили страниц", "Page styles"), Icon::IPalette),
                3 => (l.text("Запись истории", "Record history"), Icon::IHistory),
                4 => (l.text("Быстрые ссылки", "Quick links"), Icon::IGrid),
                5 => ("JavaScript", Icon::ICode),
                6 => (l.text("Фото и видео", "Images and video"), Icon::IImage),
                8 => (
                    l.text("Страна в языке сайта", "Region in site language"),
                    Icon::IGlobe,
                ),
                9 => (
                    l.text("Тема для сайтов HTTPS", "HTTPS theme hints"),
                    Icon::IPalette,
                ),
                _ => (
                    l.text("Внешние ресурсы", "External resources"),
                    Icon::IGlobe,
                ),
            };
            ui.p.rect(bounds, d.home_radius.min(13.), Paint::Solid(d.bar.color(t)));
            let r = bounds.inset_xy(13., 0.);
            let (head, value) = if i < 2 && strip {
                r.split_top(37.)
            } else {
                r.split_right(if i == 0 {
                    150.
                } else if i == 1 {
                    99.
                } else {
                    46.
                })
            };
            let (lead, title) = head.split_left(if head.w >= 148. { 31. } else { 0. });
            if lead.w > 0. {
                ui.icon(
                    icon,
                    lead.split_left(19.).0.center_box(18., 18.),
                    t.ink_muted,
                );
            }
            ui.p.text_in(title, &text::LABEL_MD, label, t.ink, 0.);
            let value = value.center_box(value.w, 36.);
            match i {
                0 => {
                    let [a, b, c] = profile::ENGINES;
                    if let Some(next) = ui.select(
                        id,
                        value,
                        &[a, b, c, l.text("Без поиска", "No search")],
                        p.engine,
                    ) {
                        p.engine = next;
                    }
                }
                1 => {
                    let level = profile::LEVELS
                        .iter()
                        .position(|&n| n == p.zoom)
                        .unwrap_or(1);
                    if let Some(next) =
                        ui.select(id, value, &["80%", "100%", "125%", "150%", "200%"], level)
                    {
                        p.zoom = profile::LEVELS[next];
                    }
                }
                _ => {
                    let value_ref = match i {
                        2 => &mut p.css,
                        3 => &mut p.record,
                        4 => &mut p.shortcuts,
                        5 => &mut p.scripts,
                        6 => &mut p.images,
                        8 => &mut p.regional,
                        9 => &mut p.hints,
                        _ => &mut p.external,
                    };
                    ui.toggle(id, value.center_box(44., 26.), value_ref);
                }
            }
        }
        if self.private {
            let notice = Rect::new(pane.x, y + 12., w, 44.);
            ui.p.text_in(
                notice,
                &text::BODY_SM,
                l.text(
                    "Настройки действуют до закрытия вкладок инкогнито",
                    "Settings last until you close private tabs",
                ),
                t.ink_muted,
                0.,
            );
            self.apply_preferences(p);
            return;
        }
        let clear = Rect::new(pane.x, y + 13., w.min(220.), 38.);
        let erase = ui
            .button(
                id2(scope, 5),
                clear,
                if self.confirm_clear {
                    l.text("Удалить всю историю?", "Delete all history?")
                } else {
                    l.text("Очистить историю", "Clear history")
                },
                if self.confirm_clear {
                    ButtonKind::Danger
                } else {
                    ButtonKind::Neutral
                },
                ButtonSize::Md,
                Some(Icon::ITrash),
            )
            .clicked;
        if self.confirm_clear && w >= 272. {
            let cancel = Rect::new(clear.right() + 5., clear.y, 42., 38.);
            if ui
                .icon_button(id2(scope, 6), cancel, Icon::IClose, false)
                .clicked
            {
                self.confirm_clear = false;
            }
        }
        if erase {
            if self.confirm_clear {
                match self.clear_visits(cx.sys) {
                    Err(error) => cx.notify(Notice::new("Orbita", &error, Status::Warning)),
                    Ok(()) => {
                        self.outgoing = Some(TabAction::Forget);
                        cx.notify(Notice::new(
                            "Orbita",
                            l.text("История очищена", "History cleared"),
                            Status::Success,
                        ));
                    }
                }
                self.confirm_clear = false;
            } else {
                self.confirm_clear = true;
            }
        }
        if self.prefs != p
            && let Err(error) = self.save_preferences(cx.sys, p)
        {
            cx.notify(Notice::new(
                l.text("Настройки", "Settings"),
                &error,
                Status::Warning,
            ));
        }
    }
}
