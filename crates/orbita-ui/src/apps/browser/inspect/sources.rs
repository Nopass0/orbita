//! Read original page and script text. An explicit reload can attach
//! document-local statement probes without rewriting the source.
mod lines;
mod trace;
use super::*;
use crate::apps::{
    browser::{MAX_DOCUMENT, Media, script::CallStep},
    editor::syntax::Syntax,
};
use alloc::sync::Arc;
use lines::Lines;
use orbita_js::Point;

const PREVIOUS: usize = 0;
const NEXT: usize = 1;
const RESTART: usize = 2;
const RUN: usize = 3;
const STEP: usize = 4;
const MARK: usize = 5;
const COPY: usize = 6;
const INTO: usize = 7;
const OUT: usize = 8;

#[derive(Default)]
pub(super) struct Sources {
    index: usize,
    cached: Option<usize>,
    title: String,
    lines: Lines,
    scroll: f32,
    column: usize,
    selected: usize,
    stopped: Option<Point>,
    reveal: bool,
    pub restart: bool,
    warning: bool,
    trace: trace::TraceView,
    code_height: f32,
}

fn can_restart(tab: &Tab) -> bool {
    tab.prefs.scripts
        && tab
            .source
            .as_ref()
            .is_some_and(|source| source.kind == Media::Html)
        && (tab.session.enabled || tab.session.fault.is_some())
}

fn name(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    label(path.rsplit('/').next().unwrap_or_default(), 80)
}

impl Sources {
    pub fn dismiss_trace(&mut self, ui: &mut Ui, scope: u64) -> bool {
        if !self.trace.open {
            return false;
        }
        self.trace.toggle(ui, scope);
        self.reveal = true;
        true
    }

    pub fn paused(&mut self, tab: &Tab) -> bool {
        let point = tab.session.paused_at();
        if self.stopped == point {
            return false;
        }
        self.stopped = point;
        self.trace.reset();
        if let Some(at) = point {
            self.index = usize::from(at.source);
            self.selected = (at.line - 1) as usize;
            self.reveal = true;
            self.column = 0;
            return true;
        }
        false
    }
    fn program(&self) -> Option<Point> {
        (self.index > 0 && self.selected < self.lines.len).then_some(Point {
            source: self.index as u16,
            line: (self.selected + 1) as u32,
        })
    }
    fn update(&mut self, tab: &Tab) {
        if self.index > Self::count(tab) {
            self.choose(0);
        }
        if self.cached == Some(self.index) {
            return;
        }
        let l = tab.language;
        let text = if self.index == 0 {
            let filename = name(tab.url());
            self.title = if filename.is_empty() {
                String::from("index.html")
            } else {
                filename
            };
            tab.source
                .as_ref()
                .filter(|s| matches!(s.kind, Media::Html | Media::Text))
                .and_then(|s| s.charset.read(&s.bytes, MAX_DOCUMENT).ok())
                .map(|s| Arc::from(s.as_ref()))
        } else {
            tab.session
                .recording
                .as_ref()
                .and_then(|rec| rec.programs.get(self.index - 1))
                .map(|program| {
                    let filename = name(&program.url);
                    self.title = if program.external && !filename.is_empty() {
                        filename
                    } else {
                        format!(
                            "{} {}.{}",
                            l.text("Скрипт", "Script"),
                            self.index,
                            if program.module { "mjs" } else { "js" }
                        )
                    };
                    program.text.clone()
                })
        };
        self.lines = text.map(Lines::index).unwrap_or_default();
        self.cached = (self.lines.len > 0).then_some(self.index);
    }

    fn choose(&mut self, index: usize) {
        self.index = index;
        self.trace.open = false;
        self.selected = 0;
        self.scroll = 0.;
        self.column = 0;
        self.warning = false;
    }
    fn count(tab: &Tab) -> usize {
        tab.session
            .recording
            .as_ref()
            .map_or(0, |rec| rec.programs.len())
    }
    fn marked(&self, tab: &Tab) -> bool {
        self.program().is_some_and(|point| {
            tab.session
                .recording
                .as_ref()
                .is_some_and(|rec| rec.controls.points().any(|p| p == point))
        })
    }
    fn perform(&mut self, ui: &mut Ui, tab: &mut Tab, what: usize) {
        self.warning = false;
        match what {
            PREVIOUS | NEXT => {
                let n = Self::count(tab) + 1;
                self.choose((self.index + if what == NEXT { 1 } else { n - 1 }) % n);
            }
            RESTART if can_restart(tab) => self.restart = true,
            RUN if tab.session.recording.is_none() && can_restart(tab) => self.restart = true,
            RUN | STEP => {
                let step = what == STEP || tab.session.paused_at().is_none();
                tab.session.resume_debugger(step);
                self.stopped = None;
            }
            INTO | OUT => {
                let step = if what == INTO { CallStep::Into } else { CallStep::Out };
                if tab.session.step_call(step) {
                    self.stopped = None;
                }
            }
            MARK => {
                if let Some(point) = self.program()
                    && let Some(rec) = &tab.session.recording
                {
                    self.warning = !rec.controls.set(point, !self.marked(tab));
                }
            }
            COPY if self.trace.open => {
                if let Some(value) = tab
                    .session
                    .trace()
                    .and_then(|trace| self.trace.selected(trace))
                {
                    self.warning = ui.clipboard.set_text(&value).is_err();
                }
            }
            COPY => {
                if let Some(line) = self.lines.from(self.selected).next() {
                    self.warning = ui.clipboard.set_text(line).is_err();
                }
            }
            _ => {}
        }
        ui.anims.mark_active();
    }

    pub fn display(&mut self, ui: &mut Ui, scope: u64, tab: &mut Tab, area: Rect) {
        let id = id2(scope, 0x501);
        let focus = journal::table(scope, SOURCES);
        let d = ui.views.browser;
        let l = tab.language;
        let t = ui.theme;
        let active = tab.session.recording.is_some();
        let paused = tab.session.paused_at();
        let n = Self::count(tab);
        let details = tab
            .session
            .trace()
            .is_some_and(|trace| !trace.frames.is_empty());
        if !details {
            self.trace.open = false;
        }
        self.update(tab);
        let (toolbar, rest) = area.split_top(35.);
        let running = paused.is_none();
        let marked = self.marked(tab);
        let ink = if !running { t.accent_text } else { t.ink_muted };
        let available = toolbar.inset_xy(5., 1.);
        let depth = tab.session.can_step_call(CallStep::Into);
        let caller = depth && tab.session.can_step_call(CallStep::Out);
        let visible = |a: &usize| depth || !matches!(*a, INTO | OUT);
        let items = d.debug.iter().filter(visible).count();
        let unit = (available.w / items.max(1) as f32).min(39.);
        let mut command = None;
        for (pos, a) in d.debug.iter().filter(visible).enumerate() {
            let (symbol, tip, enabled) = match a {
                PREVIOUS => (
                    Icon::IChevL,
                    l.text("Предыдущий файл", "Previous source"),
                    n > 0,
                ),
                NEXT => (Icon::IChevR, l.text("Следующий файл", "Next source"), n > 0),
                RESTART => (
                    Icon::IRefresh,
                    l.text("Перезагрузить с остановкой", "Reload and pause"),
                    can_restart(tab),
                ),
                RUN if !active => (
                    Icon::IPlay,
                    l.text(
                        "Начать отладку с перезагрузкой  F8",
                        "Reload with debugger  F8",
                    ),
                    can_restart(tab),
                ),
                RUN if running => (
                    Icon::IPause,
                    l.text(
                        "Остановить на следующей инструкции  F8",
                        "Pause at next statement  F8",
                    ),
                    true,
                ),
                RUN => (Icon::IPlay, l.text("Продолжить  F8", "Resume  F8"), true),
                STEP => (
                    Icon::IStepNext,
                    l.text("Следующая инструкция  Ctrl+F10", "Next statement  Ctrl+F10"),
                    !running,
                ),
                INTO => (
                    Icon::IChevD,
                    l.text("Войти в функцию  Ctrl+F11", "Step into  Ctrl+F11"),
                    depth,
                ),
                OUT => (
                    Icon::IChevU,
                    l.text("Выйти из функции  Ctrl+Shift+F11", "Step out  Ctrl+Shift+F11"),
                    caller,
                ),
                MARK => (
                    Icon::IFlag,
                    l.text("Точка останова  F9", "Toggle breakpoint  F9"),
                    self.program().is_some(),
                ),
                COPY if self.trace.open => (
                    Icon::ICopy,
                    l.text("Копировать значение", "Copy value"),
                    details,
                ),
                _ => (
                    Icon::ICopy,
                    l.text("Копировать строку", "Copy selected line"),
                    self.lines.len > 0,
                ),
            };
            let r = Rect::new(
                available.x + pos as f32 * unit,
                available.y,
                unit,
                available.h,
            );
            if enabled {
                if action(
                    ui,
                    id2(id, a as u64),
                    r,
                    symbol,
                    tip,
                    (a == MARK && marked) || (a == RUN && !running),
                ) {
                    command = Some(a);
                    ui.focus = Some(focus);
                    ui.hide_keyboard = true;
                }
            } else {
                ui.icon(symbol, r.center_box(16., 16.), t.ink_faint);
            }
        }
        let (_, count) = available.split_left(unit * items as f32);
        if count.w > 49. {
            ui.p.text_in(
                count.inset_xy(4., 0.),
                &text::LABEL_SM,
                &format!("{} / {}", self.index + 1, n + 1),
                t.ink_muted,
                1.,
            );
        }
        let (head, body) = rest.split_top(30.);
        let head = head.inset_xy(9., 0.);
        let state = if self.warning {
            String::from(l.text("Превышен лимит", "Limit reached"))
        } else if let Some(p) = paused {
            format!("{} · {} {}", tab.session.inspector_engine(), l.text("Пауза", "Paused"), p.line)
        } else if active {
            format!("{} · {}", tab.session.inspector_engine(), l.text("Отладка", "Debugging"))
        } else if can_restart(tab) {
            String::from(l.text("F8 · Перезапуск", "F8 · Reload"))
        } else {
            String::from(l.text("Просмотр", "Read only"))
        };
        let w = if details && !self.warning {
            // Reserve both insets, the arrow and rounding room. Measuring
            // only the paused line truncated the localized stack action.
            ui.p.measure(&text::LABEL_SM, &trace::TraceView::label(&state, l)) + 38.
        } else {
            ui.p.measure(&text::LABEL_SM, &state) + 10.
        };
        let (file, status) = head.split_right(w.min(head.w * 0.65));
        ui.p.text_in(file, &text::LABEL_MD, &self.title, t.ink, 0.);
        if details && !self.warning {
            self.trace.control(ui, scope, l, status, &state);
            if ui.focus == Some(focus) && !ui.keys_taken && ui.input.pressed(Key::F(7)) {
                self.trace.toggle(ui, scope);
                self.reveal = true;
            }
        } else {
            ui.p.text_in(status, &text::LABEL_SM, &state, ink, 1.);
        }
        if ui.focus == Some(focus) && !ui.keys_taken {
            let input = &ui.input;
            let key = if input.pressed(Key::F(8)) {
                Some(RUN)
            } else if input.pressed(Key::F(10)) && !running {
                Some(STEP)
            } else if caller && input.pressed_with(Key::F(11), |m| m.ctrl && m.shift && !m.alt && !m.logo) {
                Some(OUT)
            } else if depth && input.pressed_with(Key::F(11), |m| m.ctrl && !m.shift && !m.alt && !m.logo) {
                Some(INTO)
            } else if input.pressed(Key::F(9)) {
                Some(MARK)
            } else if input.ctrl('c') {
                Some(COPY)
            } else if input.pressed_with(Key::Left, |m| m.ctrl && !m.alt) {
                Some(PREVIOUS)
            } else if input.pressed_with(Key::Right, |m| m.ctrl && !m.alt) {
                Some(NEXT)
            } else {
                None
            };
            if let Some(key) = key.filter(|k| d.debug.contains(*k)) {
                command = Some(key);
                ui.keys_taken = true;
            }
        }
        if let Some(a) = command {
            self.perform(ui, tab, a);
            self.update(tab);
        }
        let body = if let Some(trace) = tab.session.trace() {
            let code = self.trace.panel(ui, scope, body, trace, l);
            if self.code_height != code.h {
                self.code_height = code.h;
                self.reveal = true;
            }
            code
        } else {
            body
        };
        if body.h < 9. {
            return;
        }
        if self.lines.len == 0 {
            ui.p.text_in(
                body,
                &text::LABEL_MD,
                l.text("Нет исходного текста", "No text source"),
                t.ink_muted,
                0.5,
            );
            return;
        }
        self.code(ui, id, focus, tab, body);
    }

    fn code(&mut self, ui: &mut Ui, id: u64, focus: u64, tab: &mut Tab, body: Rect) {
        let d = ui.views.browser;
        let t = ui.theme;
        let step = d.code_line;
        let cell = ui.p.measure(&text::MONO_SM, "0").max(1.);
        let columns = (((body.w - d.code_gutter - 12.) / cell) as usize).max(1);
        if !self.trace.open && ui.focus == Some(focus) && !ui.keys_taken {
            let keys = &ui.input;
            let last = self.lines.len - 1;
            let page = ((body.h / step) as usize).max(1);
            let next = if keys.pressed(Key::Up) {
                Some(self.selected.saturating_sub(1))
            } else if keys.pressed(Key::Down) {
                Some((self.selected + 1).min(last))
            } else if keys.pressed(Key::Home) {
                Some(0)
            } else if keys.pressed(Key::End) {
                Some(last)
            } else if keys.pressed(Key::PageUp) {
                Some(self.selected.saturating_sub(page))
            } else if keys.pressed(Key::PageDown) {
                Some((self.selected + page).min(last))
            } else {
                None
            };
            if let Some(next) = next {
                self.selected = next;
                self.column = 0;
                self.reveal = true;
                ui.keys_taken = true;
            } else if keys.pressed(Key::Left) || keys.pressed(Key::Right) {
                let stride = (columns / 2).max(1);
                self.column = if keys.pressed(Key::Left) {
                    self.column.saturating_sub(stride)
                } else {
                    let max = self
                        .lines
                        .from(self.selected)
                        .next()
                        .map_or(0, |s| s.chars().count().saturating_sub(columns));
                    (self.column + stride).min(max)
                };
                ui.keys_taken = true;
                ui.anims.mark_active();
            }
        }
        if self.reveal {
            let y = self.selected as f32 * step;
            self.scroll = self.scroll.min(y).max(y + step - body.h);
            self.reveal = false;
            ui.anims.mark_active();
        }
        let syntax = if self.index == 0 {
            Syntax::Markup
        } else {
            Syntax::Source
        };
        let paused = tab.session.paused_at();
        let controls = tab.session.recording.as_ref().map(|rec| &rec.controls);
        let mut toggle = false;
        ui.push_clip(body, 0.);
        let mut rows = content(
            ui,
            id2(id, 32),
            body,
            &mut self.scroll,
            self.lines.len,
            step,
        )
        .peekable();
        let from = rows.peek().map_or(0, |(i, _)| *i);
        for ((i, r), line) in rows.zip(self.lines.from(from)) {
            let point = Point {
                source: self.index as u16,
                line: (i + 1) as u32,
            };
            let here = paused == Some(point);
            let marked = controls.is_some_and(|c| c.points().any(|p| p == point));
            let (gutter, text) = r.split_left(d.code_gutter);
            let line_id = id2(id, 0x1000 + i as u64);
            let hit = ui.interact(line_id, r);
            let hover = ui.hover_t(line_id, hit.hovered);
            if hit.hovered {
                ui.cursor = CursorKind::Hand;
            }
            if hit.clicked && !ui.panning() {
                ui.focus = Some(focus);
                ui.hide_keyboard = true;
                self.selected = i;
                toggle = self.index > 0 && gutter.contains(ui.mouse) && d.debug.contains(MARK);
            }
            let alpha = if here {
                0.17
            } else if i == self.selected {
                0.085
            } else {
                0.
            };
            ui.p.rect(r, 0., Paint::Solid(t.accent.fade(alpha + hover * 0.05)));
            let (marker, count) = gutter.inset_xy(4., 0.).split_left(10.);
            if marked {
                ui.p.rect(marker.center_box(8., 8.), 4., Paint::Solid(t.accent_text));
            }
            if here {
                ui.p.rect(r.split_left(2.5).0, 1., Paint::Solid(t.accent_text));
            }
            ui.p.text_in(
                count,
                &text::MONO_SM,
                &format!("{}", i + 1),
                if here { t.accent_text } else { t.ink_muted },
                1.,
            );
            let text = text.inset_xy(6., 0.);
            let raw = line
                .chars()
                .skip(self.column)
                .take(columns)
                .collect::<String>();
            let visible = label(&raw.replace('\t', "    "), columns);
            syntax.paint(
                ui,
                Vec2::new(text.x, text.y + (step - text::MONO_SM.line) * 0.5),
                &text::MONO_SM,
                cell,
                &visible,
            );
        }
        ui.pop_clip();
        if toggle {
            self.perform(ui, tab, MARK);
        }
    }
}
