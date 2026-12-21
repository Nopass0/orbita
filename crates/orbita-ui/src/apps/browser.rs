//! Browser workspace. Network, URL handling, image decoding and HTML parsing
//! run in the browser process. Only native controls and text flow live here.
use super::{AppCx, hosted::Panel, workspace::Endpoint};
use crate::{
    Rect, Vec2,
    gfx::{Paint, bitmap::BitmapWallpaper},
    icons::Icon,
    input::Key,
    ui::{ButtonKind, ButtonSize, CursorKind, TextEdit, id2},
};
use alloc::{collections::BTreeMap, format, string::String, sync::Arc, vec::Vec};
use flow::{Flow, Styles};
use orbita_abi::appearance::Language;
use orbita_sdk::view::workspace::document::{self, Page, Role};

mod flow;
mod home;
mod inspector;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy)]
pub(super) enum Action {
    Back,
    Forward,
    Reload,
    Home,
    Go,
    Star,
    History,
    Favorites,
    Find,
    Smaller,
    Reset,
    Larger,
    Tools,
    Elements,
    Network,
    Source,
    Prev,
    Next,
    Copy,
    Style,
}

const CONTROLS: &[(&str, Action)] = &[
    ("browser.back", Action::Back),
    ("browser.forward", Action::Forward),
    ("browser.reload", Action::Reload),
    ("browser.home", Action::Home),
    ("browser.go", Action::Go),
    ("browser.star", Action::Star),
    ("browser.history", Action::History),
    ("browser.favorites", Action::Favorites),
    ("browser.search", Action::Find),
    ("browser.smaller", Action::Smaller),
    ("browser.reset", Action::Reset),
    ("browser.larger", Action::Larger),
    ("browser.tools", Action::Tools),
    ("inspect.elements", Action::Elements),
    ("inspect.network", Action::Network),
    ("inspect.source", Action::Source),
    ("inspect.prev", Action::Prev),
    ("inspect.next", Action::Next),
    ("inspect.copy", Action::Copy),
    ("heading", Action::Style),
    ("section", Action::Style),
    ("paragraph", Action::Style),
    ("strong", Action::Style),
    ("quote", Action::Style),
    ("code", Action::Style),
    ("link", Action::Style),
    ("note", Action::Style),
    ("field", Action::Style),
    ("submit", Action::Style),
    ("picture", Action::Style),
    ("welcome", Action::Style),
    ("wordmark", Action::Style),
    ("shortcut", Action::Style),
    ("status", Action::Style),
    ("loader", Action::Style),
    ("inspector", Action::Style),
    ("source-line", Action::Style),
    ("gutter", Action::Style),
];

#[derive(Default)]
struct Entry {
    edit: TextEdit,
    offset: f32,
}

#[derive(Default)]
struct Search {
    entry: Entry,
    last: String,
    hits: Vec<(usize, usize, usize)>,
    current: usize,
}

impl Search {
    // Fold case once per changed query. Keep a mapping back to original UTF-8
    // byte boundaries, including scalars whose lowercase expands in length.
    fn update(&mut self, page: &Page) {
        self.current = 0;
        self.last = self.entry.edit.text.clone();
        self.hits.clear();
        let needle = self.last.to_lowercase();
        if needle.is_empty() {
            return;
        }
        let mut folded = String::new();
        let mut offsets = Vec::new();
        for (i, run) in page.runs.iter().enumerate() {
            if matches!(run.role, Role::Image | Role::Field | Role::Submit) {
                continue;
            }
            folded.clear();
            offsets.clear();
            for (byte, ch) in run.text.char_indices() {
                folded.extend(ch.to_lowercase());
                offsets.resize(folded.len(), byte);
            }
            for (start, found) in folded.match_indices(&needle) {
                let end = offsets[start + found.len() - 1];
                let len = run.text[end..].chars().next().map_or(0, char::len_utf8);
                self.hits.push((i, offsets[start], end + len));
                if self.hits.len() >= 4096 {
                    return;
                }
            }
        }
    }
}

/// A reader surface paired with one process-bound navigation session.
pub struct BrowserApp {
    pub(super) panel: Panel<Action>,
    pub(super) remote: Option<Endpoint>,
    address: Entry,
    search: Option<Search>,
    inspector: inspector::Inspector,
    zoom_until: f64,
    forms: BTreeMap<usize, Entry>,
    pictures: BTreeMap<usize, Option<Arc<BitmapWallpaper>>>,
    page: Page,
    flow: Flow,
    language: Option<Language>,
    zoom: i32,
    scroll: f32,
    jump: Option<usize>,
    tab: Option<usize>,
    busy: bool,
    select_all: bool,
    hovered: Option<usize>,
    generation: u64,
}

impl BrowserApp {
    /// Construct the UI. Only App::remote attaches an endpoint.
    pub fn new(arg: Option<&str>) -> Self {
        Self {
            panel: Panel::new(
                include_str!("../../../../assets/ui/browser/layout.html"),
                include_str!("../../../../assets/ui/browser/style.css"),
                CONTROLS,
            ),
            remote: None,
            address: Entry {
                edit: TextEdit::new(arg.unwrap_or("")),
                offset: 0.,
            },
            search: None,
            inspector: inspector::Inspector::default(),
            zoom_until: 0.,
            forms: BTreeMap::new(),
            pictures: BTreeMap::new(),
            page: Page::default(),
            flow: Flow::default(),
            language: None,
            zoom: 100,
            scroll: 0.,
            jump: None,
            tab: None,
            busy: false,
            select_all: false,
            hovered: None,
            generation: 0,
        }
    }

    pub(super) fn connect(arg: Option<&str>) -> Self {
        let mut app = Self::new(arg);
        app.remote = Some(Endpoint::default());
        app.command(format!("open\n{}", arg.unwrap_or("orbita:home")));
        app
    }

    /// Restore the current URL, never the pending input.
    pub fn session_arg(&self) -> Option<String> {
        (!self.page.url.is_empty()).then(|| self.page.url.clone())
    }

    fn command(&mut self, command: String) {
        if let Some(channel) = &mut self.remote {
            // A link/form index belongs to the document the user clicked.
            // It must never be replayed against the next URL in the queue.
            if command.starts_with("open\n") {
                self.busy |= channel.latest("open\n", command);
            } else if !self.busy {
                self.busy = channel.post(command);
            }
        }
    }

    fn poll(&mut self, cx: &mut AppCx) {
        let Some(channel) = &mut self.remote else {
            return;
        };
        let Some((request, value)) = channel.received() else {
            return;
        };
        if request.starts_with("devtools\n") {
            self.inspector.reply(&request, &value, cx.settings.language);
            return;
        }
        if let Some(index) = request.strip_prefix("image\n") {
            if let Ok(i) = index.parse::<usize>() {
                let image = document::read_picture(&value)
                    .and_then(|(w, h, rgb)| BitmapWallpaper::from_rgb24(w as u64, h as u64, &rgb))
                    .map(Arc::new);
                self.pictures.insert(i, image);
                self.inspector.network_changed();
            }
            return;
        }
        self.busy = channel.has_work();
        let Some(page) = Page::decode(&value) else {
            self.page.status = cx
                .settings
                .language
                .text("Ошибка чтения страницы", "Cannot read page")
                .into();
            return;
        };
        if !self.busy && cx.ui.focus != Some(cx.id("address")) {
            self.address.edit.set(if page.url == "orbita:home" {
                ""
            } else {
                &page.url
            });
        }
        if request == "reload" {
            self.pictures.clear();
        }
        if page.url != self.page.url || page.runs != self.page.runs {
            let updated = page.url == self.page.url
                && (request.starts_with("event\n") || request.starts_with("link\n"));
            self.flow = Flow::default();
            self.forms.clear();
            self.select_all = false;
            self.hovered = None;
            if updated {
                // A script can insert content above the button being activated.
                // Preserve reading position and previews for unchanged image URLs.
                self.pictures
                    .retain(|&index, _| page.runs.get(index) == self.page.runs.get(index));
                self.tab = self.tab.filter(|&i| {
                    page.runs
                        .get(i)
                        .zip(self.page.runs.get(i))
                        .is_some_and(|(a, b)| {
                            a.role == b.role
                                && a.target.split('\t').next() == b.target.split('\t').next()
                        })
                });
                if let Some(search) = &mut self.search {
                    search.update(&page);
                }
                self.jump = None;
            } else {
                self.pictures.clear();
                self.tab = None;
                self.search = None;
                self.scroll = 0.;
                self.generation = self.generation.wrapping_add(1);
                self.jump = page.scroll_to;
            }
        }
        self.page = page;
        if self.inspector.open && request != "bookmark" {
            self.inspector.refresh();
        }
    }

    fn activate(&mut self, cx: &mut AppCx, action: Action) {
        let old_zoom = self.zoom;
        match action {
            Action::Tools
            | Action::Source
            | Action::Network
            | Action::Elements
            | Action::Copy
            | Action::Prev
            | Action::Next => self.inspector.action(cx, action),
            Action::Back if self.page.back => self.command("back".into()),
            Action::Forward if self.page.forward => self.command("forward".into()),
            Action::Reload => self.command("reload".into()),
            Action::Home => self.command("open\norbita:home".into()),
            Action::Go => {
                if let Some(search) = &mut self.search {
                    if !search.hits.is_empty() {
                        let n = search.hits.len();
                        let add = if cx.ui.input.mods.shift { n - 1 } else { 1 };
                        search.current = (search.current + add) % n;
                        self.jump = Some(search.hits[search.current].0);
                    }
                    cx.ui.focus = Some(cx.id("find"));
                } else {
                    self.command(format!("open\n{}", self.address.edit.text));
                    cx.ui.focus = None;
                }
            }
            Action::Star => self.command("bookmark".into()),
            Action::History => self.command("open\norbita:history".into()),
            Action::Favorites => self.command("open\norbita:bookmarks".into()),
            Action::Smaller => self.zoom = (self.zoom - 10).max(60),
            Action::Larger => self.zoom = (self.zoom + 10).min(200),
            Action::Reset => self.zoom = 100,
            Action::Find => {
                if self.search.is_some() {
                    self.search = None;
                    cx.ui.focus = None;
                } else {
                    self.search = Some(Search::default());
                    cx.ui.focus = Some(cx.id("find"));
                }
            }
            _ => {}
        }
        if old_zoom != self.zoom {
            self.zoom_until = cx.ui.now + 1.2;
        }
    }

    fn controls(&mut self, cx: &mut AppCx) {
        while let Some(action) = self.panel.take() {
            self.activate(cx, action);
        }
    }

    fn navigate_keys(&mut self, cx: &mut AppCx) {
        if !cx.focused || cx.ui.keys_taken {
            return;
        }
        let input = &cx.ui.input;
        let action = if input.pressed(Key::F(12)) || (input.ctrl('i') && input.mods.shift) {
            Action::Tools
        } else if self.inspector.open
            && input.ctrl('f')
            && (self.inspector.filter_focused(cx) || cx.ui.focus == Some(cx.id("dev.lines")))
        {
            cx.ui.focus = Some(cx.id("dev.filter"));
            cx.ui.keys_taken = true;
            return;
        } else if input.mods.alt && input.pressed(Key::Left) {
            Action::Back
        } else if input.mods.alt && input.pressed(Key::Right) {
            Action::Forward
        } else if input.mods.alt && input.pressed(Key::Home) {
            Action::Home
        } else if input.ctrl('r') || input.pressed(Key::F(5)) {
            Action::Reload
        } else if input.ctrl('d') {
            Action::Star
        } else if input.ctrl('h') {
            Action::History
        } else if input.ctrl('b') {
            Action::Favorites
        } else if input.ctrl('f') {
            Action::Find
        } else if input.ctrl('+') || input.ctrl('=') {
            Action::Larger
        } else if input.ctrl('-') {
            Action::Smaller
        } else if input.ctrl('0') {
            Action::Reset
        } else if input.ctrl('l') || input.pressed(Key::F(6)) {
            self.search = None;
            self.tab = None;
            cx.ui.focus = Some(cx.id("address"));
            self.address.edit.anchor = 0;
            self.address.edit.cursor = self.address.edit.text.chars().count();
            cx.ui.keys_taken = true;
            return;
        } else if input.pressed(Key::Escape) {
            self.search = None;
            self.tab = None;
            self.select_all = false;
            cx.ui.focus = None;
            self.address.edit.set(if self.page.url == "orbita:home" {
                ""
            } else {
                &self.page.url
            });
            cx.ui.keys_taken = true;
            return;
        } else if input.pressed(Key::Tab) {
            let can_focus =
                |run: &&document::Run| matches!(run.role, Role::Link | Role::Field | Role::Submit);
            let range = self
                .page
                .runs
                .iter()
                .enumerate()
                .filter(|(_, r)| can_focus(r));
            let current = self.tab;
            self.tab = if input.mods.shift {
                range.rev().find(|(i, _)| current.is_none_or(|p| *i < p))
            } else {
                range
                    .into_iter()
                    .find(|(i, _)| current.is_none_or(|p| *i > p))
            }
            .map(|(i, _)| i);
            cx.ui.focus = Some(
                self.tab
                    .map_or(cx.id("address"), |i| id2(cx.id("doc.run"), i as u64)),
            );
            self.jump = self.tab;
            cx.ui.keys_taken = true;
            return;
        } else {
            return;
        };
        self.activate(cx, action);
        cx.ui.keys_taken = true;
    }

    /// Navigation buttons and address entry in the window title bar.
    pub fn title_bar(&mut self, cx: &mut AppCx, area: Rect) {
        self.poll(cx);
        self.navigate_keys(cx);
        for (id, min) in [
            ("back", 122.),
            ("forward", 240.),
            ("reload", 185.),
            ("home", 406.),
            ("go", 650.),
            ("star", 290.),
            ("history", 570.),
            ("favorites", 604.),
            ("search", 488.),
            ("tools", 344.),
        ] {
            self.panel.compact(id, area.w < min);
        }
        self.panel.active("tools", self.inspector.open);
        self.panel.enabled("smaller", self.zoom > 60);
        self.panel.enabled("larger", self.zoom < 200);
        self.panel.active("search", self.search.is_some());
        self.panel.text("scale", format!("{}%", self.zoom));
        self.panel.enabled("back", self.page.back && !self.busy);
        self.panel
            .enabled("forward", self.page.forward && !self.busy);
        self.panel
            .enabled("star", !self.busy && self.page.url.starts_with("http"));
        self.panel.enabled("reload", !self.busy);
        self.panel.active("star", self.page.saved);
        let Some(slot) = self.panel.draw_titlebar(cx, area) else {
            return;
        };
        self.controls(cx);
        let lang = cx.settings.language;
        let location_icon = if self.page.secure && self.address.edit.text == self.page.url {
            Icon::ILock
        } else {
            Icon::IGlobe
        };
        let (id, entry, hint, icon, limit) = if let Some(search) = &mut self.search {
            (
                cx.id("find"),
                &mut search.entry,
                lang.text("На странице", "Find on page"),
                Icon::ISearch,
                256,
            )
        } else {
            (
                cx.id("address"),
                &mut self.address,
                lang.text("Адрес или поиск", "Address or search"),
                location_icon,
                4096,
            )
        };
        let rect = slot.rect;
        if rect.w < 28. {
            return;
        }
        let response = cx.ui.scrolling_field(
            id,
            rect,
            &mut entry.edit,
            hint,
            (rect.w >= 90.).then_some(icon),
            &mut entry.offset,
            limit,
        );
        if response.pressed {
            self.tab = None;
        }
        if response.hovered
            && cx.ui.focus != Some(id)
            && self.search.is_none()
            && !self.page.title.is_empty()
        {
            let tooltip = format!("{}   ·   {}", self.page.title, self.page.status);
            cx.ui.show_tooltip(&tooltip, rect);
        }
        if response.clicked && cx.ui.input.pressed(Key::Enter) && cx.focused {
            self.activate(cx, Action::Go);
        }
    }

    fn status(&mut self, lang: Language) -> String {
        if self.busy {
            return lang.text("Загрузка…", "Loading…").into();
        }
        if let Some(search) = &mut self.search {
            if search.last != search.entry.edit.text {
                search.update(&self.page);
                self.jump = search.hits.first().map(|x| x.0);
            }
            if search.last.is_empty() {
                return lang
                    .text(
                        "Поиск на странице   ·   Esc   Закрыть",
                        "Find on page   ·   Esc   Close",
                    )
                    .into();
            }
            return format!(
                "{} / {}   ·   Enter   ·   Shift+Enter   ·   Esc",
                usize::from(!search.hits.is_empty()) + search.current,
                search.hits.len()
            );
        }
        if let Some(link) = self.hovered.and_then(|i| self.page.runs.get(i)) {
            return link.target.clone();
        }
        self.page.status.clone()
    }

    /// Consume a completed document without blocking on network I/O.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        self.poll(cx);
        let lang = cx.settings.language;
        if self.language.replace(lang).is_some_and(|last| last != lang)
            && self.page.url.starts_with("orbita:")
        {
            self.command("language".into());
        }
        let (bg, radius, padding, _, _) = self
            .panel
            .document_box("workspace", &cx.ui.theme)
            .unwrap_or((cx.ui.theme.surface_base, 0., 0., 0., 0.));
        let area = self.inspector.draw(cx, &mut self.panel, body);
        self.controls(cx);
        self.inspector.dispatch(self.remote.as_mut());
        let rect = area.inset(padding);
        if rect.w < 8. || rect.h < 8. {
            return;
        }
        cx.ui.p.rect(rect, radius, Paint::Solid(bg));
        let status = if self.search.is_some() {
            self.status(lang)
        } else {
            String::new()
        };
        self.document_keys(cx, rect.h);
        cx.ui.push_clip(rect, radius);
        if self.start_page(cx, rect) {
            self.overlay(cx, rect, status);
            cx.ui.pop_clip();
            return;
        }
        let styles = Styles::new(&self.panel, cx.ui, self.zoom);
        self.flow.measure(&self.page, &styles, cx.ui, rect.w);
        if let Some(i) = self.jump.take()
            && let Some(y) = self.flow.y.get(i)
        {
            let byte = self
                .search
                .as_ref()
                .and_then(|s| s.hits.get(s.current))
                .filter(|h| h.0 == i)
                .map_or(0, |h| h.1);
            let y = self
                .flow
                .pieces
                .iter()
                .find(|p| p.run == i && p.bytes.contains(&byte))
                .map_or(*y, |p| p.rect.y);
            self.scroll = (y - rect.h * 0.12).max(0.);
        }
        let scroll_id = id2(cx.id("browser.scroll"), self.generation);
        let offset = cx
            .ui
            .scroll(scroll_id, rect, self.flow.height, &mut self.scroll)
            .clamp(0., (self.flow.height - rect.h).max(0.));
        self.canvas(cx, rect, offset, &styles);
        self.overlay(cx, rect, status);
        cx.ui.pop_clip();
    }

    fn overlay(&mut self, cx: &mut AppCx, area: Rect, mut status: String) {
        let theme = cx.ui.theme;
        if self.busy
            && let Some((color, _, _, height, duration)) = self.panel.document_box("loader", &theme)
        {
            let span = area.w * 0.32;
            let mut x = area.x;
            if cx.ui.look.animations && duration > 0. {
                let elapsed = cx.ui.now / f64::from(duration);
                x += ((elapsed - elapsed as u64 as f64) as f32) * (area.w + span) - span;
                cx.ui.anims.mark_active();
            }
            cx.ui
                .p
                .rect(Rect::new(x, area.y, span, height), 0., Paint::Solid(color));
        }
        if cx.ui.now < self.zoom_until {
            status = format!("{}%", self.zoom);
            cx.ui.anims.mark_active();
        } else if status.is_empty() && self.hovered.is_some() {
            status = self.status(cx.settings.language);
        }
        if status.is_empty() {
            return;
        }
        if let Some((bg, radius, pad, height, _)) = self.panel.document_box("status", &theme)
            && let Some((style, ink, _, _)) = self.panel.document_style("status", &theme)
        {
            let s = cx
                .ui
                .p
                .ellipsize(&style, &status, (area.w - 2. * pad - 18.).max(0.));
            let width = cx.ui.p.measure(&style, &s) + 2. * pad;
            let r = Rect::new(area.x + 6., area.bottom() - height - 5., width, height);
            cx.ui.p.rect(r, radius, Paint::Solid(bg));
            cx.ui.p.stroke_rect(r, radius, 1., theme.stroke_subtle);
            cx.ui.p.text_in(r.inset_xy(pad, 0.), &style, &s, ink, 0.);
        }
    }

    fn document_keys(&mut self, cx: &mut AppCx, height: f32) {
        if cx.ui.left_pressed() {
            self.select_all = false;
            self.tab = None;
        }
        if !cx.focused || cx.ui.keys_taken {
            return;
        }
        if self
            .forms
            .keys()
            .any(|i| cx.ui.focus == Some(id2(cx.id("doc.run"), *i as u64)))
        {
            return;
        }
        let input = &cx.ui.input;
        if input.ctrl('a') {
            self.select_all = true;
        } else if input.ctrl('c') && self.select_all {
            let mut all = String::new();
            for r in &self.page.runs {
                if matches!(r.role, Role::Gap | Role::Break) {
                    all.push('\n');
                } else {
                    all.push_str(&r.text);
                }
            }
            let _ = cx.ui.clipboard.set_text(&all);
        } else if input.pressed(Key::Home) {
            self.scroll = 0.;
        } else if input.pressed(Key::End) {
            self.scroll = self.flow.height;
        } else if input.pressed(Key::Down) {
            self.scroll += 48.;
        } else if input.pressed(Key::Up) {
            self.scroll -= 48.;
        } else if input.pressed(Key::PageDown) || input.pressed(Key::Space) {
            self.scroll += height * 0.85;
        } else if input.pressed(Key::PageUp) {
            self.scroll -= height * 0.85;
        } else if input.pressed(Key::Enter)
            && let Some(i) = self.tab
        {
            self.follow(i);
        } else {
            return;
        }
        cx.ui.keys_taken = true;
    }

    fn follow(&mut self, index: usize) {
        let Some(run) = self.page.runs.get(index) else {
            return;
        };
        match run.role {
            Role::Link | Role::Field | Role::Submit
                if run.role == Role::Link || run.target.starts_with("dom:") =>
            {
                let verb = if run.role == Role::Link {
                    "link"
                } else {
                    "event"
                };
                let mut command = format!("{verb}\n{index}");
                for (&i, e) in &self.forms {
                    if self
                        .page
                        .runs
                        .get(i)
                        .is_some_and(|r| r.role == Role::Field && r.target.starts_with("dom:"))
                    {
                        command.push_str(&format!(
                            "\n{i}\t{}",
                            e.edit.text.replace(['\n', '\r'], " ")
                        ));
                    }
                }
                self.command(command);
            }
            Role::Submit | Role::Field => {
                let form = run.target.split(':').next().unwrap_or("");
                if form.parse::<usize>().is_err() {
                    return;
                }
                let mut command = format!("submit\n{form}");
                for (&i, e) in &self.forms {
                    if let Some((owner, field)) = self.page.runs[i].target.split_once(':')
                        && owner == form
                        && field.parse::<usize>().is_ok()
                    {
                        command.push_str(&format!(
                            "\n{field}\t{}",
                            e.edit.text.replace(['\n', '\r'], " ")
                        ));
                    }
                }
                self.command(command);
            }
            _ => {}
        }
    }

    fn canvas(&mut self, cx: &mut AppCx, area: Rect, offset: f32, styles: &Styles) {
        let mut clicked = None;
        let mut next_image = None;
        self.hovered = None;
        let start = self
            .flow
            .pieces
            .partition_point(|p| p.rect.y < offset - 720.);
        for (idx, piece) in self.flow.pieces.iter().enumerate().skip(start) {
            if piece.rect.y > offset + area.h {
                break;
            }
            if piece.rect.bottom() < offset {
                continue;
            }
            let r = piece.rect.translate(Vec2::new(area.x, area.y - offset));
            let i = piece.run;
            let run = &self.page.runs[i];
            let (style, ink) = styles.get(run.role);
            let id = id2(cx.id("doc.run"), i as u64);
            let ui = &mut cx.ui;
            let selected = self.tab == Some(i);
            if selected {
                ui.focus_ring(r, 4., 2.);
            }
            match run.role {
                Role::Field => {
                    let entry = self.forms.entry(i).or_insert_with(|| {
                        let initial = run
                            .target
                            .strip_prefix("dom:")
                            .and_then(|v| v.split_once('\t'))
                            .map_or("", |(_, v)| v);
                        Entry {
                            edit: TextEdit::new(initial),
                            offset: 0.,
                        }
                    });
                    let resp = ui.scrolling_field(
                        id,
                        r,
                        &mut entry.edit,
                        &run.text,
                        None,
                        &mut entry.offset,
                        2048,
                    );
                    if resp.clicked && cx.focused && ui.input.pressed(Key::Enter) {
                        clicked = Some(i);
                    }
                }
                Role::Submit => {
                    let label = ui.p.ellipsize(&style, &run.text, (r.w - 20.).max(0.));
                    if ui
                        .button(id, r, &label, ButtonKind::Primary, ButtonSize::Md, None)
                        .clicked
                    {
                        clicked = Some(i);
                    }
                }
                Role::Image => {
                    let (bg, round, pad, _, _) = self
                        .panel
                        .document_box("picture", &ui.theme)
                        .unwrap_or((ui.theme.surface_raised, 0., 0., 0., 0.));
                    ui.p.rect(
                        r,
                        round,
                        Paint::linear(125., bg.mix(ui.theme.accent_soft, 0.45), bg),
                    );
                    let content = r.inset(pad.min(r.h * 0.2).min(r.w * 0.2));
                    if let Some(Some(image)) = self.pictures.get(&i) {
                        let (w, h) = image.dimensions();
                        let fit = (content.w / w as f32).min(content.h / h as f32).min(4.);
                        let rect = content.center_box(w as f32 * fit, h as f32 * fit);
                        ui.p.media_card(
                            rect,
                            round * 0.6,
                            bg,
                            (Arc::as_ptr(image) as usize, image.clone()),
                        );
                    } else {
                        if !self.pictures.contains_key(&i) && next_image.is_none() {
                            next_image = Some(i);
                        }
                        let alt = ui.p.ellipsize(&style, &run.text, (r.w - 12.).max(0.));
                        ui.p.text_in(r, &style, &alt, ink, 0.5);
                    }
                }
                _ => {
                    let label = &run.text[piece.bytes.clone()];
                    if self.select_all {
                        ui.p.rect(r, 3., Paint::Solid(ui.theme.selection_bg));
                    } else if let Some(s) = &self.search {
                        let from = s.hits.partition_point(|&(run, _, end)| {
                            run < i || (run == i && end <= piece.bytes.start)
                        });
                        for (n, &(run_id, a, b)) in s.hits.iter().enumerate().skip(from) {
                            if run_id != i || a >= piece.bytes.end {
                                break;
                            }
                            let a = a.max(piece.bytes.start);
                            let b = b.min(piece.bytes.end);
                            let x = ui.p.measure(&style, &run.text[piece.bytes.start..a]);
                            let w = ui.p.measure(&style, &run.text[a..b]);
                            let color = if n == s.current {
                                ui.theme.selection_bg
                            } else {
                                ui.theme.accent_soft
                            };
                            ui.p.rect(Rect::new(r.x + x, r.y, w, r.h), 3., Paint::Solid(color));
                        }
                    }
                    if run.role == Role::Link {
                        let key = id2(id, idx as u64);
                        let response = ui.interact(key, r.intersect(&area));
                        if response.hovered {
                            self.hovered = Some(i);
                            ui.cursor = CursorKind::Hand;
                        }
                        if response.clicked {
                            clicked = Some(i);
                        }
                        if response.right_clicked {
                            let _ = ui.clipboard.set_text(&run.target);
                        }
                        let hover = ui.hover_t(key, response.hovered || selected);
                        ui.p.rect(
                            Rect::new(r.x, r.bottom() - 2., r.w, 1.),
                            0.,
                            Paint::Solid(ink.fade(0.3 + 0.7 * hover)),
                        );
                    }
                    ui.p.text(Vec2::new(r.x, r.y), &style, label, ink);
                }
            }
        }
        if let Some(i) = clicked {
            cx.ui.focus = None;
            self.follow(i);
        } else if !self.busy
            && self.pictures.len() < 12
            && let Some(i) = next_image
            && let Some(channel) = &mut self.remote
            && channel.idle()
        {
            channel.post(format!("image\n{i}"));
        }
    }
}
