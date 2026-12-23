//! Native browser chrome and reader. All filesystem and network operations
//! require an explicit navigation, settings change or save action.

use super::{Find, Media, PREFS, Panel, Problem, Tab, bookmarks, location};
use crate::{
    apps::{AppCx, Request},
    geom::Rect,
    gfx::Paint,
    icons::Icon,
    input::Key,
    shell::{Notice, Status},
    tokens::{radius, text},
    ui::{ButtonKind, ButtonSize, CursorKind, TextEdit, Ui, id2},
};
use alloc::{format, string::String, vec::Vec};

fn icon(ui: &mut Ui, id: u64, rect: Rect, image: Icon, tip: &str, enabled: bool) -> bool {
    if !enabled {
        ui.icon(
            image,
            rect.center_box(16., 16.),
            ui.theme.ink_faint.fade(0.55),
        );
        return false;
    }
    let r = ui.icon_button(id, rect, image, false);
    if r.hovered {
        ui.show_tooltip(tip, rect);
    }
    r.clicked
}

impl Tab {
    /// Render the navigation bar, selected panel and any live transfer.
    /// Network progress is driven separately by [`Self::poll`].
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        if body.w < 164. || body.h < 110. {
            return;
        }
        if self.language != cx.settings.language {
            self.language = cx.settings.language;
            if self.url() == location::HOME {
                self.problem = self.start_page().err();
            }
        }
        let lang = self.language;
        let scope = cx.id("browser");
        let address = id2(scope, 1);
        let search = id2(scope, 2);
        let mut back = false;
        let mut next = false;
        let mut go = false;
        let mut save = false;
        let mut bookmark = false;
        let mut search_toggle = false;
        let mut stop = false;
        let mut reload = false;
        let mut panel = self.panel;
        let ui = &mut cx.ui;
        let keyboard = cx.focused && ui.popup.is_none() && !ui.keys_taken;
        if !cx.focused && (ui.focus == Some(address) || ui.focus == Some(search)) {
            ui.focus = None;
        }
        if keyboard {
            let input = &ui.input;
            if input.ctrl('l') {
                ui.focus = Some(address);
                self.address.anchor = 0;
                self.address.cursor = self.address.text.chars().count();
                ui.keys_taken = true;
            }
            if input.pressed(Key::Escape) {
                if self.find.is_some() {
                    self.find = None;
                } else if ui.focus == Some(address) {
                    self.address = TextEdit::new(self.url());
                } else if self.panel != Panel::Page {
                    panel = Panel::Page;
                } else {
                    stop = true;
                }
                ui.focus = None;
                ui.keys_taken = true;
            }
            if input.ctrl('h') {
                panel = Panel::History;
            }
            if input.ctrl('j') {
                panel = Panel::Downloads;
            }
            search_toggle = input.ctrl('f');
            bookmark = input.ctrl('d');
            save = input.ctrl('s');
            reload = input.ctrl('r') || input.pressed(Key::F(5));
            back = input.mods.alt && input.pressed(Key::Left);
            next = input.mods.alt && input.pressed(Key::Right);
            if ui.focus != Some(address) && ui.focus != Some(search) {
                let target = if panel == Panel::Page {
                    &mut self.scroll
                } else {
                    &mut self.list_scroll
                };
                if input.pressed(Key::PageDown) {
                    *target += body.h * 0.72;
                }
                if input.pressed(Key::PageUp) {
                    *target -= body.h * 0.72;
                }
                if input.pressed(Key::Down) {
                    *target += 42.;
                }
                if input.pressed(Key::Up) {
                    *target -= 42.;
                }
                if input.pressed(Key::Home) {
                    *target = 0.;
                }
                if input.pressed(Key::End) {
                    *target = f32::MAX;
                }
            }
        }
        let (toolbar, rest) = body.inset_xy(10., 8.).split_top(40.);
        let mut bar = Rect::new(toolbar.x, toolbar.y, toolbar.w, 32.);
        let wide = bar.w >= 420.;
        let (left, rest_bar) = bar.split_left(32.);
        bar = rest_bar;
        back |= icon(
            ui,
            id2(scope, 10),
            left,
            Icon::IChevL,
            lang.text("Назад", "Back"),
            self.current > 0,
        );
        if wide {
            let (right, after) = bar.split_left(32.);
            next |= icon(
                ui,
                id2(scope, 11),
                right,
                Icon::IChevR,
                lang.text("Вперёд", "Forward"),
                self.current + 1 < self.history.len(),
            );
            let (home, after) = after.split_left(36.);
            if icon(
                ui,
                id2(scope, 12),
                home,
                Icon::IHome,
                lang.text("Начало", "Home"),
                true,
            ) {
                self.navigate(location::HOME, cx.sys);
            }
            bar = after;
            let (after, f) = bar.split_right(32.);
            search_toggle |= icon(
                ui,
                id2(scope, 13),
                f,
                Icon::ISearch,
                lang.text("Поиск  Ctrl+F", "Find  Ctrl+F"),
                true,
            );
            let (after, d) = after.split_right(32.);
            save |= icon(
                ui,
                id2(scope, 14),
                d,
                Icon::IDownload,
                lang.text("Сохранить  Ctrl+S", "Save  Ctrl+S"),
                self.source.is_some(),
            );
            bar = after;
        }
        if bar.w >= 210. {
            let (after, star) = bar.split_right(32.);
            let pinned = self.bookmarks.iter().any(|v| v == self.url());
            if pinned {
                ui.p.rect(star, radius::SM, Paint::Solid(ui.theme.accent_soft));
            }
            let tip = if pinned {
                lang.text("Убрать закладку", "Remove bookmark")
            } else {
                lang.text("В закладки  Ctrl+D", "Bookmark  Ctrl+D")
            };
            bookmark |= icon(ui, id2(scope, 15), star, Icon::IStar, tip, true);
            bar = after;
        }
        let (field, submit) = bar.split_right(32.);
        if self.pending.is_some() {
            stop |= icon(
                ui,
                id2(scope, 16),
                submit,
                Icon::IClose,
                lang.text("Остановить", "Stop"),
                true,
            );
        } else {
            go |= icon(
                ui,
                id2(scope, 17),
                submit,
                Icon::IChevR,
                lang.text("Открыть", "Open"),
                true,
            );
        }
        let glyph = if self.url().starts_with('/') {
            Icon::IFile
        } else {
            Icon::IGlobe
        };
        ui.text_field(
            address,
            field.inset_xy(4., 0.),
            &mut self.address,
            lang.text("Путь или HTTP", "Path or HTTP"),
            (field.w > 150.).then_some(glyph),
        );
        go |= keyboard && ui.focus == Some(address) && ui.input.pressed(Key::Enter);
        if self.address.text.len() > location::LIMIT {
            // Never navigate a truncated URL.
            self.address = TextEdit::new(self.url());
            go = false;
            cx.requests.push(Request::Notify(Notice::new(
                lang.text("Адрес", "Address"),
                lang.text("Слишком длинный адрес", "Address too long"),
                Status::Warning,
            )));
        }
        if let Some(job) = &self.pending {
            let line = Rect::new(field.x + 4., field.bottom() + 2., field.w - 8., 2.);
            ui.p.rect(line, 1., Paint::Solid(ui.theme.accent_soft));
            let (x, w) = if let Some(n) = job.total.filter(|&n| n > 0) {
                (0., (job.received as f32 / n as f32).min(1.))
            } else {
                let phase = if ui.look.animations {
                    0.5 + 0.5 * libm::sinf(ui.now as f32 * 5.)
                } else {
                    0.5
                };
                (phase * 0.72, 0.28)
            };
            ui.p.rect(
                Rect::new(line.x + line.w * x, line.y, line.w * w, 2.),
                1.,
                Paint::Solid(ui.theme.accent),
            );
        }

        let (tabs, area) = rest.split_top(38.);
        let tabs = Rect::new(tabs.x, tabs.y, tabs.w, 30.);
        if search_toggle {
            if self.find.is_some() {
                self.find = None;
                ui.focus = None;
            } else {
                panel = Panel::Page;
                self.find = Some(Find {
                    edit: TextEdit::new(""),
                    query: String::new(),
                    matches: Vec::new(),
                    selected: 0,
                });
                ui.focus = Some(search);
            }
            ui.keys_taken = true;
        }
        let mut advance = None;
        if let Some(find) = &mut self.find {
            let (line, close) = tabs.split_right(28.);
            let (line, down) = line.split_right(28.);
            let (line, up) = line.split_right(28.);
            ui.text_field(
                search,
                line,
                &mut find.edit,
                lang.text("Найти на странице", "Find on page"),
                None,
            );
            if find.edit.text.len() > location::LIMIT {
                find.edit = TextEdit::default();
                cx.requests.push(Request::Notify(Notice::new(
                    lang.text("Поиск", "Find"),
                    lang.text("Слишком длинный запрос", "Query too long"),
                    Status::Warning,
                )));
            }
            if icon(
                ui,
                id2(scope, 20),
                up,
                Icon::IChevU,
                lang.text("Предыдущее", "Previous match"),
                true,
            ) {
                advance = Some(false);
            }
            if icon(
                ui,
                id2(scope, 21),
                down,
                Icon::IChevD,
                lang.text("Следующее", "Next match"),
                true,
            ) || (keyboard && ui.focus == Some(search) && ui.input.pressed(Key::Enter))
            {
                advance = Some(!ui.input.mods.shift);
            }
            if icon(
                ui,
                id2(scope, 22),
                close,
                Icon::IClose,
                lang.text("Закрыть", "Close"),
                true,
            ) {
                self.find = None;
                ui.focus = None;
            }
        } else {
            let labels = [
                lang.text("Страница", "Page"),
                lang.text("Закладки", "Bookmarks"),
                lang.text("История", "History"),
                lang.text("Загрузки", "Downloads"),
                lang.text("Настройки", "Settings"),
            ];
            let choices = [
                Panel::Page,
                Panel::Bookmarks,
                Panel::History,
                Panel::Downloads,
                Panel::Settings,
            ];
            let mut choice = choices.iter().position(|&p| p == panel).unwrap_or_default();
            if tabs.w >= 450. {
                ui.segmented(id2(scope, 3), tabs, &labels, &mut choice);
            } else if let Some(i) = ui.select(id2(scope, 3), tabs, &labels, choice) {
                choice = i;
            }
            panel = choices[choice];
        }
        if panel != self.panel {
            self.panel = panel;
            self.list_scroll = 0.;
            if panel == Panel::Bookmarks {
                self.bookmarks = bookmarks(cx.sys);
            }
            if panel != Panel::Page {
                self.find = None;
                ui.focus = None;
            }
        }
        if stop {
            self.cancel(cx.sys);
        } else if go {
            self.navigate(&self.address.text.clone(), cx.sys);
            ui.focus = None;
        } else if back && self.current > 0 {
            self.current -= 1;
            self.load(cx.sys);
        } else if next && self.current + 1 < self.history.len() {
            self.current += 1;
            self.load(cx.sys);
        } else if reload {
            self.load(cx.sys);
        }
        if bookmark && let Err(error) = self.toggle_bookmark(cx.sys) {
            cx.notify(Notice::new(
                lang.text("Закладки", "Bookmarks"),
                &error,
                Status::Warning,
            ));
        }
        if save {
            let result = self.save(cx.sys);
            cx.notify(match result {
                Ok(path) => Notice::new(
                    lang.text("Файл сохранён", "File saved"),
                    &path,
                    Status::Success,
                )
                .with_file(&path),
                Err(error) => Notice::new(
                    lang.text("Не удалось сохранить", "Save failed"),
                    &error,
                    Status::Warning,
                ),
            });
        }

        cx.ui
            .p
            .rect(area, radius::MD, Paint::Solid(cx.ui.theme.surface_base));
        let pane = area.inset_xy(if area.w > 600. { 28. } else { 10. }, 10.);
        // Leave room for the first glyph's bearing and the inherited
        // rounded clip of the native window at both header and page edges.
        cx.ui.push_clip(pane.inset_xy(-8., 0.), 0.);
        match self.panel {
            Panel::Page => self.page(cx, pane, advance),
            Panel::Settings => self.settings(cx, pane),
            _ => self.list(cx, pane),
        }
        cx.ui.pop_clip();
    }

    fn page(&mut self, cx: &mut AppCx, pane: Rect, advance: Option<bool>) {
        let scope = id2(cx.id("document"), self.slot);
        let lang = self.language;
        let ui = &mut cx.ui;
        let t = ui.theme;
        if let Some(job) = &self.pending {
            let message = format!("{}  {} B", lang.text("Получено", "Received"), job.received);
            ui.p.text_in(pane, &text::TITLE_MD, &message, t.ink_muted, 0.5);
            return;
        }
        if let Some(error) = &self.problem {
            let status;
            let message = match error {
                Problem::Invalid => lang.text(
                    "Введите путь /… или адрес http://IPv4/",
                    "Enter a path /… or an http://IPv4/ address",
                ),
                Problem::Tls => lang.text(
                    "HTTPS не поддерживается. Запрос не отправлен.",
                    "HTTPS unavailable. No request sent.",
                ),
                Problem::Limit => lang.text(
                    "Документ слишком большой или сложный",
                    "Document too large or complex",
                ),
                Problem::Cancelled => lang.text("Загрузка остановлена", "Loading stopped"),
                Problem::Binary => lang.text(
                    "Просмотр недоступен. Сохраните файл через Ctrl+S.",
                    "Preview unavailable. Use Ctrl+S to save.",
                ),
                Problem::Status(code) => {
                    status = format!("HTTP {code}");
                    &status
                }
                Problem::Transport(reason) => reason,
            };
            ui.p.text_in(pane, &text::BODY_LG, message, t.ink, 0.5);
            return;
        }
        let (header, viewport) = pane.split_top(28.);
        let width = (viewport.w - 14.).max(1.);
        let changed = self.layout.changed(width, self.zoom);
        if self
            .layout
            .reflow(&self.document, &mut ui.p.fonts, width, self.zoom)
            .is_err()
        {
            self.problem = Some(Problem::Limit);
            return;
        }
        let mut selected = None;
        let title = if self.document.title.is_empty() {
            self.url()
        } else {
            &self.document.title
        };
        ui.p.text_in(
            header.split_right(96.).0,
            &text::LABEL_SM,
            title,
            t.ink_muted,
            0.,
        );
        if let Some(find) = &mut self.find {
            let new_query = changed || find.query != find.edit.text;
            if new_query {
                find.query.clone_from(&find.edit.text);
                find.matches.clear();
                find.selected = 0;
                let needle = find.query.to_lowercase();
                if !needle.is_empty() {
                    for (i, f) in self.layout.fragments.iter().enumerate() {
                        if self.document.spans[f.span].content[f.range.clone()]
                            .to_lowercase()
                            .contains(&needle)
                        {
                            find.matches.push(i);
                        }
                    }
                }
            } else if let Some(forward) = advance
                && !find.matches.is_empty()
            {
                let n = find.matches.len();
                find.selected = (find.selected + if forward { 1 } else { n - 1 }) % n;
            }
            selected = find.matches.get(find.selected).copied();
            if let Some(i) = selected
                && (advance.is_some() || new_query)
            {
                self.scroll = (self.layout.fragments[i].bounds.y - 32.).max(0.);
            }
            let counter = format!(
                "{} / {}",
                usize::from(selected.is_some()) + find.selected,
                find.matches.len()
            );
            ui.p.text_in(
                header.split_right(96.).1,
                &text::LABEL_SM,
                &counter,
                t.accent_text,
                1.,
            );
        }
        let offset = ui.scroll(
            id2(scope, 1),
            viewport,
            self.layout.height,
            &mut self.scroll,
        );
        ui.push_clip(viewport.inset_xy(-8., 0.), 0.);
        let clicked = self
            .layout
            .draw(ui, scope, &self.document, viewport, offset, selected);
        ui.pop_clip();
        if let Some(link) = clicked {
            match location::follow(self.url(), &self.document.links[link]) {
                Ok(url) => self.navigate(&url, cx.sys),
                Err(_) => cx.notify(Notice::new(
                    lang.text("Ссылка недоступна", "Unsupported link"),
                    &self.document.links[link],
                    Status::Warning,
                )),
            }
        }
    }

    fn list(&mut self, cx: &mut AppCx, pane: Rect) {
        let lang = self.language;
        let scope = id2(cx.id("browser-list"), self.slot);
        let ui = &mut cx.ui;
        let (items, image) = match self.panel {
            Panel::History => (&self.history, Icon::IClock),
            Panel::Bookmarks => (&self.bookmarks, Icon::IStar),
            _ => (&self.downloads, Icon::IDownload),
        };
        if items.is_empty() {
            ui.p.text_in(
                pane,
                &text::BODY_LG,
                lang.text("Здесь пока пусто", "No entries yet"),
                ui.theme.ink_muted,
                0.5,
            );
            return;
        }
        let offset = ui.scroll(scope, pane, items.len() as f32 * 42., &mut self.list_scroll);
        let mut open = None;
        for (i, url) in items.iter().rev().enumerate() {
            let rect = Rect::new(pane.x, pane.y + i as f32 * 42. - offset, pane.w - 12., 38.);
            if rect.bottom() < pane.y || rect.y > pane.bottom() {
                continue;
            }
            let resp = ui.interact(id2(scope, i as u64 + 10), rect);
            if resp.hovered {
                ui.cursor = CursorKind::Hand;
                ui.p.rect(rect, radius::SM, Paint::Solid(ui.theme.accent_soft));
            }
            let (lead, body) = rect.split_left(40.);
            ui.icon(image, lead.center_box(18., 18.), ui.theme.accent_text);
            ui.p.text_in(body, &text::BODY_MD, url, ui.theme.ink, 0.);
            if resp.clicked {
                open = Some(url.clone());
            }
        }
        if let Some(path) = open {
            self.navigate(&path, cx.sys);
        }
    }

    fn settings(&mut self, cx: &mut AppCx, pane: Rect) {
        let lang = self.language;
        let scope = id2(cx.id("browser-settings"), self.slot);
        let ui = &mut cx.ui;
        let offset = ui.scroll(scope, pane, 212., &mut self.list_scroll);
        let rect = |y, h| Rect::new(pane.x, pane.y + y - offset, pane.w.min(470.) - 10., h);
        ui.p.text_in(
            rect(0., 32.),
            &text::TITLE_MD,
            lang.text("Масштаб страницы", "Page zoom"),
            ui.theme.ink,
            0.,
        );
        let levels = [80, 100, 125, 150];
        let mut level = levels.iter().position(|&v| v == self.zoom).unwrap_or(1);
        let zoomed = ui.segmented(
            id2(scope, 1),
            rect(40., 34.),
            &["80%", "100%", "125%", "150%"],
            &mut level,
        );
        let (label, toggle) = rect(90., 36.).split_right(48.);
        ui.p.text_in(
            label,
            &text::BODY_MD,
            lang.text("Стили страницы", "Page styles"),
            ui.theme.ink,
            0.,
        );
        let mut css = self.use_css;
        let changed = ui
            .toggle(id2(scope, 2), toggle.center_box(44., 26.), &mut css)
            .clicked;
        if ui
            .button(
                id2(scope, 3),
                rect(146., 36.),
                lang.text("Очистить историю", "Clear history"),
                ButtonKind::Neutral,
                ButtonSize::Sm,
                Some(Icon::ITrash),
            )
            .clicked
        {
            self.history = alloc::vec![self.url().into()];
            self.current = 0;
        }
        if zoomed || changed {
            let zoom = levels[level];
            if let Err(error) = cx.sys.write_file(PREFS, &[1, zoom as u8, css as u8]) {
                cx.notify(Notice::new(
                    lang.text("Настройки", "Settings"),
                    &error,
                    Status::Warning,
                ));
                return;
            }
            self.zoom = zoom;
            self.use_css = css;
            if changed && self.source.as_ref().is_some_and(|s| s.kind == Media::Html) {
                self.problem = self.parse().err();
            }
        }
    }
}
