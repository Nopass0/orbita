//! Native browser chrome and reader. All filesystem and network operations
//! require an explicit navigation, settings change or save action.

mod network;

use super::{Find, Panel, Problem, Tab, TabAction, chrome, location, profile};
use crate::{
    apps::{AppCx, AppKind, Request, ShellDesign},
    geom::Rect,
    gfx::Paint,
    icons::Icon,
    input::Key,
    shell::{Notice, Status},
    tokens::text,
    ui::{ButtonKind, ButtonSize, TextEdit, Ui, id2},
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
    pub(super) fn content(&mut self, cx: &mut AppCx, body: Rect) {
        self.device = super::client::Device::read(cx.settings, cx.ui.touch);
        self.session.now = (cx.ui.now * 1000.) as u64;
        if self.session.timed() {
            cx.ui.anims.mark_active();
        }
        if self.panel != Panel::Page {
            self.resources.freeze();
        }
        if body.w < 164. || body.h < 110. {
            return;
        }
        if self.language != cx.settings.language {
            self.language = cx.settings.language;
            if self.url() == location::HELP {
                self.problem = self.help().err();
            }
        }
        let lang = self.language;
        let scope = cx.id("browser");
        let address = id2(scope, 1);
        let search = id2(scope, 2);
        let home = id2(scope, 3);
        let mut back = false;
        let mut next = false;
        let mut go = false;
        let mut zoom = None;
        let mut save = false;
        let mut bookmark = false;
        let mut search_toggle = false;
        let mut stop = false;
        let mut reload = false;
        let mut panel = self.panel;
        let ui = &mut cx.ui;
        let can_type = cx.focused && ui.popup.is_none() && !ui.keys_taken;
        let keyboard = can_type && !self.inspect_keys(ui, scope) && !ui.keys_taken;
        if !cx.focused
            && (ui.focus == Some(address) || ui.focus == Some(search) || ui.focus == Some(home))
        {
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
                ui.hide_keyboard = true;
                if self.find.is_some() {
                    self.find = None;
                } else if ui.focus == Some(address) {
                    self.address = TextEdit::new(if self.url() == location::HOME {
                        ""
                    } else {
                        self.url()
                    });
                } else if ui.focus == Some(home) {
                    self.query = TextEdit::default();
                } else if self.panel != Panel::Page {
                    panel = Panel::Page;
                } else {
                    stop = true;
                }
                ui.focus = None;
                ui.keys_taken = true;
            }
            if input.ctrl('0') || input.ctrl('=') || input.ctrl('-') || input.ctrl('+') {
                let levels = profile::LEVELS;
                let level = levels
                    .iter()
                    .position(|&x| x == self.prefs.zoom)
                    .unwrap_or(1);
                let index = if input.ctrl('0') {
                    1
                } else if input.ctrl('-') {
                    level.saturating_sub(1)
                } else {
                    (level + 1).min(levels.len() - 1)
                };
                zoom = Some(levels[index]);
                ui.keys_taken = true;
            }
            if input.ctrl(',') {
                panel = Panel::Settings;
            }
            if input.ctrl('h') {
                panel = Panel::History;
            }
            if input.ctrl('j') {
                panel = Panel::Downloads;
            }
            if input.ctrl('o') && input.mods.shift {
                panel = Panel::Bookmarks;
            }
            search_toggle = input.ctrl('f');
            bookmark = input.ctrl('d');
            save = input.ctrl('s');
            reload = input.ctrl('r') || input.pressed(Key::F(5));
            back = input.mods.alt && input.pressed(Key::Left);
            next = input.mods.alt && input.pressed(Key::Right);
            if ui.focus != Some(address)
                && ui.focus != Some(search)
                && ui.focus != Some(home)
                && !self.forms.field_handles_arrows(&self.document.tree)
            {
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
        if let Some(zoom) = zoom
            && zoom != self.prefs.zoom
            && let Err(error) =
                self.save_preferences(cx.sys, profile::Preferences { zoom, ..self.prefs })
        {
            cx.notify(Notice::new(
                lang.text("Масштаб", "Zoom"),
                &error,
                Status::Warning,
            ));
        }
        let (mut area, action) = self.toolbar(cx, body);
        if let Some(key) = action {
            cx.ui.hide_keyboard = key != "find";
            if let Some(p) = chrome::panel_for(key) {
                panel = p;
            }
            match key {
                "back" => back = true,
                "forward" => next = true,
                "go" => go = true,
                "home" => {
                    self.navigate(location::HOME, cx.sys);
                    panel = Panel::Page;
                }
                "refresh" if self.is_loading() => stop = true,
                "refresh" => reload = true,
                "save" => save = true,
                "bookmark" => bookmark = true,
                "find" => search_toggle = true,
                "inspect" => self.inspect_toggle(cx.ui, scope, None),
                "copy" => {
                    let _ = cx.ui.clipboard.set_text(self.url());
                }
                "style" => cx
                    .requests
                    .push(Request::AppDesign(AppKind::Browser, ShellDesign::Edit)),
                "tabs" => self.outgoing = Some(TabAction::Overview),
                "new" => self.outgoing = Some(TabAction::New),
                "private" => self.outgoing = Some(TabAction::Mode(!self.private)),
                _ => {}
            }
        }
        if self.address.text.len() > location::LIMIT {
            self.address = TextEdit::new(if self.url() == location::HOME {
                ""
            } else {
                self.url()
            });
            go = false;
            cx.notify(Notice::new(
                lang.text("Адрес", "Address"),
                lang.text("Слишком длинный адрес", "Address too long"),
                Status::Warning,
            ));
        }
        let ui = &mut *cx.ui;
        if search_toggle && self.panel == Panel::Page && self.url() != location::HOME {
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
                ui.show_keyboard |= ui.touch;
            }
            ui.keys_taken = true;
        }
        let mut advance = None;
        if let Some(find) = &mut self.find {
            let (bar, rest) = area.split_top(44.);
            area = rest;
            ui.p.rect(bar, 0., Paint::Solid(ui.views.browser.bar.color(ui.theme)));
            let tabs = bar.inset_xy(10., 6.).split_right((bar.w - 20.).min(432.)).1;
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
        }
        if back
            && self.panel != Panel::Page
            && self.current <= usize::from(self.library_parent.is_some())
        {
            panel = Panel::Page;
            back = false;
        }
        if panel != self.panel {
            self.show_panel(cx, panel);
            if self.outgoing.is_some() {
                return;
            }
        }
        if stop && self.is_loading() {
            self.cancel(cx.sys);
        } else if go {
            cx.ui.hide_keyboard = true;
            if !self.address.text.trim().is_empty() {
                self.navigate(&self.prefs.submission(&self.address.text), cx.sys);
            }
            cx.ui.focus = None;
        } else if back && self.current > 0 {
            self.move_history(self.current - 1, cx.sys);
        } else if next && self.current + 1 < self.history.len() {
            self.move_history(self.current + 1, cx.sys);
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
            self.save_notice(cx);
        }
        if area.h < 24. {
            return;
        }
        let d = cx.ui.views.browser;
        cx.ui
            .p
            .rect(area, 0., Paint::Solid(d.paper.color(cx.ui.theme)));
        let opacity = self.motion.reveal(cx.ui, self.panel, self.awaiting_page());
        cx.ui.p.push_opacity(opacity);
        match self.panel {
            Panel::Page if self.url() == location::HOME => self.home(cx, area),
            Panel::Page if self.inspector.is_some() => self.inspect_page(cx, scope, area, advance),
            Panel::Page => {
                let pane = self.page_viewport(area, d);
                cx.ui.push_clip(area, 0.);
                self.page(cx, pane, advance);
                cx.ui.pop_clip();
            }
            _ => self.library(cx, area),
        }
        cx.ui.p.pop_opacity();
    }

    pub(super) fn save_notice(&mut self, cx: &mut AppCx) {
        let l = self.language;
        let result = self.save(cx.sys);
        cx.notify(match result {
            Ok(path) => Notice::new(
                l.text("Файл сохранён", "File saved"),
                &path,
                Status::Success,
            )
            .with_file(&path),
            Err(error) => Notice::new(
                l.text("Не удалось сохранить", "Save failed"),
                &error,
                Status::Warning,
            ),
        });
    }

    pub(super) fn page_viewport(&self, area: Rect, d: super::design::Design) -> Rect {
        if self.prefs.css && !self.document.tree.nodes.is_empty() {
            area
        } else {
            let width = area.w.min(d.reading);
            area.center_box(width, area.h)
                .inset_xy(if area.w > 600. { 28. } else { d.inset }, 14.)
        }
    }

    pub(super) fn page(&mut self, cx: &mut AppCx, pane: Rect, advance: Option<bool>) {
        let scope = id2(id2(cx.id("document"), self.slot), self.epoch);
        let lang = self.language;
        let ui = &mut cx.ui;
        let t = ui.theme;
        if self.awaiting_page() {
            let msg = match &self.pending {
                Some(job) if job.received == 0 => lang.text("Загрузка…", "Loading…").into(),
                Some(job) => format!(
                    "{}  {} KiB",
                    lang.text("Получено", "Received"),
                    job.received.div_ceil(1024)
                ),
                None => format!(
                    "{}  {}",
                    lang.text("Осталось файлов стилей", "Stylesheets remaining"),
                    self.resources.remaining_styles()
                ),
            };
            let r = pane.center_box(pane.w, 87.);
            let (spinner, label) = r.split_top(48.);
            self.symbol(ui, spinner.center_box(32., 32.));
            ui.p.text_in(label, &text::BODY_MD, &msg, t.ink_muted, 0.5);
            return;
        }
        if matches!(self.problem, Some(Problem::Binary))
            && let Some(source) = &self.source
            && let super::Media::Android(state) = source.kind
        {
            self.apk_card(cx, pane, scope, state, source.bytes.len());
            return;
        }
        if let Some(error) = &self.problem {
            let details = match error {
                Problem::Transport(reason) => network::explain(reason, lang),
                _ => None,
            };
            let status;
            let message = match error {
                Problem::Invalid => lang.text(
                    "Введите адрес сайта или путь к файлу",
                    "Enter a web address or file path",
                ),
                Problem::Limit => lang.text(
                    "Документ слишком большой или сложный",
                    "Document too large or complex",
                ),
                Problem::Cancelled => lang.text("Загрузка остановлена", "Loading stopped"),
                Problem::Binary => {
                    lang.text("Файл доступен для загрузки", "File ready to download")
                }
                Problem::Status(code) => {
                    status = format!("HTTP {code}");
                    &status
                }
                Problem::Transport(reason) => details.map_or(reason.as_str(), |d| d.title),
            };
            let download = matches!(error, Problem::Binary) && self.source.is_some();
            let bounds = pane.center_box(pane.w, pane.h.min(158.));
            let (glyph, rest) = bounds.split_top(50.);
            ui.icon(
                if download {
                    Icon::IDownload
                } else {
                    details.map_or(Icon::ICompass, |d| d.icon)
                },
                glyph.center_box(36., 36.),
                t.ink_muted,
            );
            let (title, rest) = rest.split_top(34.);
            ui.p.text_in(title, &text::TITLE_MD, message, t.ink, 0.5);
            let (caption, rest) = rest.split_top(26.);
            let hint = details.map_or_else(|| self.url(), |d| d.hint);
            ui.p.text_in(caption, &text::BODY_SM, hint, t.ink_muted, 0.5);
            let (name, glyph) = if download {
                (lang.text("Сохранить", "Save file"), Icon::IDownload)
            } else {
                (lang.text("Повторить", "Retry"), Icon::IRefresh)
            };
            if rest.h >= 32.
                && ui
                    .button(
                        id2(scope, 8),
                        rest.center_box(rest.w.min(166.), 34.),
                        name,
                        ButtonKind::Neutral,
                        ButtonSize::Sm,
                        Some(glyph),
                    )
                    .clicked
            {
                if download {
                    self.save_notice(cx);
                } else {
                    self.load(cx.sys);
                }
            }
            return;
        }
        let (header, viewport) = pane.split_top(if self.find.is_some() { 24. } else { 0. });
        let width = (viewport.w
            - if self.document.tree.nodes.is_empty() {
                14.
            } else {
                0.
            })
        .max(1.);
        let scale = self.prefs.zoom as f32 / 100.;
        let view = super::css::Viewport {
            width: width / scale,
            height: viewport.h / scale,
            ratio: (ui.input.scale * scale).clamp(0.1, 8.),
            dark: t.mode == crate::tokens::ThemeMode::Dark,
            coarse: ui.touch,
            reduced_motion: !ui.look.animations,
            hover: self.forms.hover,
            focus: self.forms.focus,
            focus_visible: self.forms.focus_visible(&self.document.tree),
            active: self.forms.active,
        };
        self.resources.viewport(
            cx.sys,
            &mut self.document,
            &self.history[self.current],
            self.prefs,
            view,
        );
        match self.document.prepare(view) {
            Ok(true) => self.layout = super::Layout::default(),
            Ok(false) => {}
            Err(problem) => {
                self.problem = Some(problem);
                return;
            }
        }
        self.resources.sync_backgrounds(
            cx.sys,
            &mut self.document,
            &self.history[self.current],
            self.prefs,
        );
        let changed = self.layout.changed(width, self.prefs.zoom);
        if self
            .layout
            .reflow(&self.document, &mut ui.p.fonts, width, self.prefs.zoom)
            .is_err()
        {
            self.problem = Some(Problem::Limit);
            return;
        }
        self.anchor_scroll();
        let mut selected = None;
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
        let owns_keys =
            cx.focused && self.find.is_none() && !self.session.hidden && ui.popup.is_none();
        let held = ui.keys_taken;
        ui.keys_taken |= !owns_keys;
        self.forms.keyboard(
            ui,
            scope,
            &self.document,
            &self.layout,
            &mut self.scroll,
            viewport,
            owns_keys,
            self.session.enabled,
            changed,
        );
        let offset = ui.scroll(
            id2(scope, 1),
            viewport,
            self.layout.height,
            &mut self.scroll,
        );
        self.visible_scroll = offset;
        ui.push_clip(viewport.inset_xy(-8., 0.), 0.);
        let colors = self.layout.draw(
            cx,
            scope,
            &self.document,
            &mut self.resources,
            &mut self.forms,
            &mut self.motion,
            self.session.enabled,
            viewport,
            offset,
            selected,
        );
        if self.colors != colors {
            self.colors = colors;
            cx.ui.anims.mark_active();
        }
        if !owns_keys {
            cx.ui.keys_taken = held;
        }
        self.forms.message(cx.ui, viewport, lang);
        cx.ui.pop_clip();
        self.dispatch(cx.sys);
    }
}
