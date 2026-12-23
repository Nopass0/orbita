//! Терминал (`ob-term`): настоящий shell Orbita OS в окне дизайн-системы.
//!
//! Команды выполняет [`SystemPort::exec`] —
//! тот же интерпретатор, что и в консоли ядра (пайпы, перенаправления,
//! переменные, `if/for/while`, `sh script.sh`, `pkg`, `ping`). Дополнительно
//! терминал понимает команды оболочки: `theme`, `wallpaper`, `accent`,
//! `blur`, `anim`, `fps`, `vsync`, `open <приложение>`, `notify <текст>`,
//! `exit`.

extern crate alloc;

mod completion;
mod find;
mod history;
mod search;
mod selection;

use self::{history::History, search::{HistorySearch, SearchAction}};

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::{AppCx, AppKind, Request, hosted::Panel};
use crate::color::Color;
use crate::geom::{Rect, Vec2};
use crate::gfx::Paint;
use crate::input::Key;
use crate::math;
use crate::shell::{Desktop, Notice, Status};
use crate::system::SystemPort;
use crate::tokens::TextStyle;
use crate::ui::{CursorKind, FloatExt, TextEdit};

/// Цвет строки вывода (ANSI-палитра дизайн-системы).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Обычный текст `term-fg`.
    Normal,
    /// Приглушённый `term-dim`.
    Dim,
    /// Ошибка `term-red` (строка содержит `error`).
    Error,
    /// Успех `term-green` (`ok`/`done`).
    Ok,
    /// Предупреждение `term-yellow`.
    Warn,
    /// Строка-приглашение с командой.
    Prompt,
}

/// Строка буфера терминала.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// Текст.
    pub text: String,
    /// Тон.
    pub tone: Tone,
    /// Для приглашения: каталог на момент команды.
    pub cwd: String,
}

/// Классифицирует строку вывода по ключевым словам (статус всегда словом).
///
/// ```
/// use orbita_ui::apps::terminal::{classify, Tone};
/// assert_eq!(classify("error: not found"), Tone::Error);
/// assert_eq!(classify("build ok"), Tone::Ok);
/// assert_eq!(classify("plain"), Tone::Normal);
/// ```
pub fn classify(s: &str) -> Tone {
    let l = s.to_lowercase();
    if l.contains("error") || l.contains("ошибка") || l.contains("fail") || l.contains("not found") || l.contains("unknown") {
        Tone::Error
    } else if l.contains("warn") || l.contains("внимание") {
        Tone::Warn
    } else if l.contains(" ok") || l.starts_with("ok") || l.contains("done") || l.contains("готово") {
        Tone::Ok
    } else {
        Tone::Normal
    }
}

const MAX_SCROLL_LINES: usize = 2000;

#[derive(Clone, Copy)]
pub(super) enum Action { Older, Newer, Search, Clear, Find, Folder, Bottom }

/// Состояние терминала.
pub struct TerminalApp {
    pub(super) remote: Option<super::workspace::Endpoint>,
    pub(super) panel: Panel<Action>,
    rows: Vec<(usize, usize, usize)>,
    /// Буфер вывода.
    pub lines: Vec<Line>,
    /// Строка ввода.
    pub input: TextEdit,
    history: History,
    search: Option<HistorySearch>,
    find: Option<find::Find>,
    killed: String,
    search_enter_held: bool,
    output_selection: Option<selection::OutputSelection>,
    dragging_input: bool,
    scroll: f32,
    follow: bool,
    cwd: String,
}

impl TerminalApp {
    /// Новый терминал с приветствием.
    pub fn new(sys: &mut dyn SystemPort) -> TerminalApp {
        Self::new_at(None, sys)
    }

    /// Opens a terminal at the optional absolute `path`.
    ///
    /// `sys` provides the filesystem and default directory. Returns a new
    /// window; a missing or invalid path is reported in its output.
    pub fn new_at(path: Option<&str>, sys: &mut dyn SystemPort) -> TerminalApp {
        let info = sys.info();
        let mut lines = Vec::new();
        let mut push = |t: &str, tone: Tone| lines.push(Line { text: String::from(t), tone, cwd: String::new() });
        push(&format!("{} — {}", info.os, info.machine), Tone::Dim);
        push("help  ·  Tab — дополнить  ·  Ctrl+R — история  ·  Ctrl+F — найти", Tone::Dim);
        push("", Tone::Normal);
        let cwd = match path {
            Some(p) if p.starts_with('/') && sys.list_dir(p).is_ok() => String::from(p),
            Some(p) => {
                lines.push(Line { text: format!("Каталог недоступен: {p}"), tone: Tone::Error, cwd: String::new() });
                sys.cwd()
            }
            None => sys.cwd(),
        };
        TerminalApp {
            remote: None,
            panel: Panel::new(
                include_str!("../../../../assets/ui/terminal/layout.html"),
                include_str!("../../../../assets/ui/terminal/style.css"),
                &[("terminal.older", Action::Older), ("terminal.newer", Action::Newer),
                  ("terminal.search", Action::Search), ("terminal.clear", Action::Clear),
                  ("terminal.find", Action::Find), ("terminal.folder", Action::Folder),
                  ("terminal.bottom", Action::Bottom)],
            ),
            rows: Vec::new(),
            lines,
            input: TextEdit::default(),
            history: History::default(),
            search: None,
            find: None,
            killed: String::new(),
            search_enter_held: false,
            output_selection: None,
            dragging_input: false,
            scroll: 0.0,
            follow: true,
            cwd,
        }
    }

    /// Заголовок окна: `user@orbita — ~/путь`.
    pub fn title(&self) -> String {
        format!("orbita — {}", short_path(&self.cwd))
    }

    /// Submits `line: &str`, executing via `cx_sys: &mut dyn SystemPort` or
    /// updating desktop `settings` and queuing desktop `requests`. Returns
    /// `()`; records a prompt line and trims the output on every exit path.
    pub fn run(&mut self, line: &str, cx_sys: &mut dyn SystemPort, settings: &mut crate::shell::Settings, requests: &mut Vec<Request>) {
        let trimmed = line.trim();
        self.search = None;
        self.find = None;
        self.search_enter_held = false;
        self.output_selection = None;
        self.follow = true;
        if let Some(remote) = &mut self.remote {
            if !remote.post(format!("execute\n{line}")) {
                self.input.set(line);
                self.output("Команда слишком длинная или очередь занята", Tone::Error);
            } else {
                self.history.submit(trimmed);
            }
        } else {
            self.history.submit(trimmed);
            self.echo(line);
            self.run_command(trimmed, cx_sys, settings, requests);
        }
        self.trim_scrollback();
    }

    fn echo(&mut self, line: &str) {
        self.lines.push(Line { text: String::from(line), tone: Tone::Prompt, cwd: self.cwd.clone() });
    }

    fn output(&mut self, text: &str, tone: Tone) {
        self.lines.push(Line { text: String::from(text), tone, cwd: String::new() });
    }

    // Only the original command entered in this window may reach a privileged
    // service. A worker can select a compatible operation, never supply a script.
    fn apply_reply(&mut self, request: &str, response: &str, cx: &mut AppCx) {
        use orbita_sdk::view::workspace::split;
        if let Some(path) = request.strip_prefix("start\n") {
            if response == "ready" && path.starts_with('/') && !path.chars().any(char::is_control) {
                self.cwd = String::from(path);
            } else {
                self.output(&format!("Каталог недоступен: {path}"), Tone::Error);
            }
            return;
        }
        if let Some(query) = request.strip_prefix("reverse\n") {
            if let Some(search) = self.search.as_mut()
                && let Some(command) = search.accept(query, response, &self.history) {
                self.input.set(command);
                self.history.cancel();
                self.search = None;
            }
            return;
        }
        if request.starts_with("complete\n") {
            if let Some(hint) = completion::finish(&mut self.input, &self.cwd, request, response) {
                self.output(&hint, Tone::Dim);
                self.trim_scrollback();
            }
            return;
        }
        let ("execute", line) = split(request) else { return };
        self.echo(line);
        let line = line.trim();
        let (cmd, args) = line.split_once(' ').unwrap_or((line, ""));
        let (action, value) = split(response);
        match action {
            "close" if cmd == "exit" => cx.requests.push(Request::CloseSelf),
            "launch" if cmd == "open" && args.trim() == value => self.launch(value, cx.requests),
            "edit" if matches!(cmd, "edit" | "nano" | "vim") && args.trim() == value =>
                self.edit(value, cx.requests),
            "notify" if cmd == "notify" && args.trim() == value => Self::notify(value, cx.requests),
            "output" => for text in value.lines() { self.output(text, classify(text)); },
            "empty" if line.is_empty() => {}
            "desktop" => {
                if let Some(lines) = Desktop::shell_command(cx.settings, line) {
                    for text in lines { self.output(&text, Tone::Ok); }
                }
            }
            "interpreter" => self.interpret(line, cx.sys, cx.settings),
            _ => self.output("error: invalid terminal response", Tone::Error),
        }
        self.trim_scrollback();
    }

    /// Drops oldest logical output lines beyond the terminal's limit.
    /// Returns `()`; history and the editable prompt are unchanged.
    fn trim_scrollback(&mut self) {
        if let Some(find) = self.find.as_mut() { find.dirty = true; }
        let overflow = self.lines.len().saturating_sub(MAX_SCROLL_LINES);
        if overflow != 0 {
            self.lines.drain(..overflow);
        }
    }

    /// Processes an already trimmed command through desktop commands or the
    /// interpreter. Returns `()` and appends any output to this terminal.
    fn run_command(&mut self, trimmed: &str, cx_sys: &mut dyn SystemPort, settings: &mut crate::shell::Settings, requests: &mut Vec<Request>) {
        if trimmed.is_empty() {
            return;
        }
        // Команды оболочки рабочего стола.
        if let Some(out) = Desktop::shell_command(settings, trimmed) {
            for l in out {
                self.lines.push(Line { tone: Tone::Ok, text: l, cwd: String::new() });
            }
            return;
        }
        let mut parts = trimmed.splitn(2, ' ');
        let cmd = parts.next().unwrap_or("");
        let rest = parts.next().unwrap_or("").trim();
        match cmd {
            "history" => {
                for text in self.history.listing(rest).lines() { self.output(text, Tone::Normal); }
            }
            "exit" => requests.push(Request::CloseSelf),
            "open" => self.launch(rest, requests),
            "notify" => Self::notify(rest, requests),
            "edit" | "nano" | "vim" => self.edit(rest, requests),
            _ => self.interpret(trimmed, cx_sys, settings),
        }
    }

    fn launch(&mut self, rest: &str, requests: &mut Vec<Request>) {
        match AppKind::from_key(rest.split(' ').next().unwrap_or("")) {
            Some(k) => {
                let arg = rest.split_once(' ').map(|(_, value)| String::from(value));
                requests.push(Request::Open(k, arg));
                self.output(&format!("ok: открыто «{}»", k.title()), Tone::Ok);
            }
            None => self.output("error: неизвестное приложение (files, terminal, editor, settings, calculator, browser, images, video)", Tone::Error),
        }
    }

    fn notify(rest: &str, requests: &mut Vec<Request>) {
        let text = if rest.is_empty() { "Тестовое уведомление" } else { rest };
        requests.push(Request::Notify(Notice::new("Терминал", text, Status::Info)));
    }

    fn edit(&self, rest: &str, requests: &mut Vec<Request>) {
        let path = if rest.starts_with('/') { String::from(rest) } else { crate::system::join_path(&self.cwd, rest) };
        requests.push(Request::Open(AppKind::Editor, Some(path)));
    }

    fn interpret(&mut self, trimmed: &str, cx_sys: &mut dyn SystemPort, settings: &mut crate::shell::Settings) {
        let out = cx_sys.exec_session(&mut self.cwd, trimmed, settings);
        if out.clear {
            self.lines.clear();
        }
        for l in out.lines {
            let tone = classify(&l);
            self.lines.push(Line { text: l, tone, cwd: String::new() });
        }
        if out.status != 0 && !out.clear {
            self.lines.push(Line { text: format!("exit {}", out.status), tone: Tone::Dim, cwd: String::new() });
        }
    }

    /// Applies the frame's text editing to the current prompt. If Enter
    /// arrived in the same frame, submits the resulting command (once),
    /// rather than leaving the last characters for the next prompt.
    fn edit_frame(&mut self, input: &crate::input::FrameInput, clipboard: &mut crate::clipboard::Clipboard) -> Option<String> {
        // Apply edits in key order so Ctrl+A followed by Ctrl+C in the
        // same frame copies rather than treating Ctrl+C as an interrupt.
        let mut part = crate::input::FrameInput::default();
        for key in &input.keys {
            if !key.down || matches!(key.key, Key::Up | Key::Down | Key::Enter)
                || key.key == Key::Char('l') && key.mods.ctrl {
                continue;
            }
            if key.key == Key::Char('c') && key.mods.ctrl {
                if let Some(selected) = self.output_selection.and_then(|s| s.range().map(|_| s)) {
                    if let Some(text) = selected.text(&self.lines) {
                        let _ = clipboard.set_text(&text);
                    }
                    continue;
                }
                if !key.mods.shift && self.input.cursor == self.input.anchor {
                    let text = format!("{}^C", self.input.text);
                    self.lines.push(Line { text, tone: Tone::Prompt, cwd: self.cwd.clone() });
                    self.input.set("");
                    self.history.cancel();
                    self.output_selection = None;
                    self.trim_scrollback();
                    continue;
                }
            }
            self.output_selection = None;
            if key.mods.ctrl && !key.mods.alt && !key.mods.logo {
                match key.key {
                    Key::Char('u' | 'k') => {
                        if self.input.anchor == self.input.cursor {
                            self.input.anchor = if key.key == Key::Char('u') { 0 }
                                else { self.input.text.chars().count() };
                        }
                        if self.input.cursor != self.input.anchor {
                            self.killed = String::from(self.input.selected());
                            part.keys.push(crate::input::KeyEvent { key: Key::Backspace, ..*key });
                            self.input.apply(&part, clipboard);
                            part.keys.clear();
                        }
                        continue;
                    }
                    Key::Char('y') if !self.killed.is_empty() => {
                        part.text.clone_from(&self.killed);
                        self.input.apply(&part, clipboard);
                        part.text.clear();
                        continue;
                    }
                    Key::Left | Key::Right => {
                        let cursor = self.input.cursor;
                        let chars = self.input.text.chars();
                        if key.key == Key::Left {
                            let mut head = char_range(&self.input.text, 0, cursor).chars().rev().peekable();
                            while head.next_if(|c| c.is_whitespace()).is_some() { self.input.cursor -= 1; }
                            while head.next_if(|c| !c.is_whitespace()).is_some() { self.input.cursor -= 1; }
                        } else {
                            let mut tail = chars.skip(cursor).peekable();
                            while tail.next_if(|c| !c.is_whitespace()).is_some() { self.input.cursor += 1; }
                            while tail.next_if(|c| c.is_whitespace()).is_some() { self.input.cursor += 1; }
                        }
                        if !key.mods.shift { self.input.anchor = self.input.cursor; }
                        continue;
                    }
                    _ => {}
                }
            }
            if key.key == Key::Right && !key.mods.ctrl && !key.mods.alt && !key.mods.shift && !key.mods.logo
                && let Some(suffix) = self.history.suggestion(&self.input) {
                self.input.insert(suffix);
                continue;
            }
            part.keys.push(*key);
            self.input.apply(&part, clipboard);
            part.keys.clear();
        }
        if !input.text.is_empty() {
            self.output_selection = None;
            part.text.clone_from(&input.text);
            self.input.apply(&part, clipboard);
        }
        let mut submit = false;
        for k in input.keys.iter().filter(|k| k.key == Key::Enter) {
            if !k.down {
                self.search_enter_held = false;
            } else if !self.search_enter_held {
                submit = true;
            }
        }
        if !submit {
            return None;
        }
        let line = core::mem::take(&mut self.input.text);
        self.input.set("");
        Some(line)
    }

    /// Routes the frame to history search when active, returning true if
    /// consumed. Recall replaces the prompt but never executes a command.
    fn search_frame(&mut self, input: &crate::input::FrameInput, clipboard: &mut crate::clipboard::Clipboard) -> bool {
        let started = self.search.is_none() && search::shortcut(input);
        if started {
            self.search = Some(HistorySearch::default());
            self.follow = true;
        }
        let Some(search) = &mut self.search else { return false };
        if input.keys.iter().any(|k| k.key == Key::Enter && !k.down) {
            self.search_enter_held = false;
        }
        match search.update(input, clipboard, &self.history, started, self.remote.as_mut()) {
            SearchAction::Wait => self.search_enter_held = true,
            SearchAction::Stay => {}
            SearchAction::Cancel => self.search = None,
            SearchAction::Recall(command) => {
                self.input.set(command);
                // A held search Enter must not run the recalled command via
                // auto-repeat. PS/2 and host input both provide break events.
                self.search_enter_held = input.keys.iter().rev().find(|k| k.key == Key::Enter)
                    .is_some_and(|k| k.down);
                self.history.cancel();
                self.search = None;
            }
        }
        true
    }

    /// Completes the prompt without executing it, appending bounded hints
    /// as dim output when multiple candidates remain.
    fn complete_prompt(&mut self, system: &mut dyn SystemPort) {
        self.output_selection = None;
        let result = if let Some(remote) = &mut self.remote {
            completion::begin(&mut self.input, &self.cwd, remote)
        } else { completion::complete(&mut self.input, &self.cwd, system) };
        if let Some(text) = result {
            self.lines.push(Line { text, tone: Tone::Dim, cwd: String::new() });
            self.trim_scrollback();
            self.follow = true;
        }
    }

    fn toggle_find(&mut self) {
        if let Some(f) = self.find.take() {
            (self.scroll, self.follow) = f.original;
        } else {
            self.search = None;
            self.output_selection = None;
            self.find = Some(find::Find::new(self.scroll, self.follow));
        }
    }

    fn find_frame(&mut self, input: &crate::FrameInput, clipboard: &mut crate::clipboard::Clipboard) -> bool {
        let start = input.ctrl('f');
        if start && self.find.is_none() { self.toggle_find(); }
        let Some(find) = &mut self.find else { return false; };
        if let Some(k) = input.keys.iter().rev().find(|k| k.key == Key::Enter) {
            self.search_enter_held = k.down;
        }
        if input.pressed(Key::Escape) {
            self.toggle_find();
        } else {
            find.update(input, clipboard, &self.lines);
        }
        true
    }

    /// Рисует терминал.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        if let Some((request, response)) = self.remote.as_mut().and_then(|r| r.received()) {
            self.apply_reply(&request, &response, cx);
        }
        let t = cx.ui.theme;
        let keyboard = cx.focused && !cx.ui.keys_taken && cx.ui.popup.is_none();
        let found = keyboard && self.find_frame(&cx.ui.input, &mut cx.ui.clipboard);
        let lang = cx.settings.language;
        self.panel.active("find", self.find.is_some());
        self.panel.active("search", self.search.is_some());
        self.panel.text("find", self.find.as_ref().map_or_else(
            || String::from(lang.text("Найти в выводе · Ctrl+F", "Find in output · Ctrl+F")),
            |find| find.label(lang.text("Введите текст · Esc", "Type to find · Esc"))));
        let workspace = self.panel.draw_panel(cx, body);
        let style = workspace.style;
        let area = workspace.rect;
        if let Some(action) = self.panel.take() {
            self.output_selection = None;
            match action {
                Action::Find => self.toggle_find(),
                Action::Folder => cx.requests.push(Request::Open(AppKind::Files, Some(self.cwd.clone()))),
                Action::Bottom => {
                    self.find = None;
                    self.follow = true;
                }
                Action::Older | Action::Newer if self.find.is_some() => {
                    self.find.as_mut().unwrap().step(matches!(action, Action::Older));
                }
                Action::Older => {
                    self.follow = true;
                    self.search = None;
                    self.history.older(&mut self.input);
                }
                Action::Newer => {
                    self.follow = true;
                    self.search = None;
                    self.history.newer(&mut self.input);
                }
                Action::Search => {
                    self.follow = true;
                    self.find = None;
                    self.search = if self.search.is_some() { None } else { Some(HistorySearch::default()) };
                }
                Action::Clear => {
                    self.find = None;
                    self.lines.clear();
                    self.follow = true;
                }
            }
        }
        let line_h = style.line;
        // Ввод.
        if keyboard && !found {
            let input = cx.ui.input.clone();
            if !input.text.is_empty() || input.keys.iter().any(|k| k.down &&
                matches!(k.key, Key::Up | Key::Down | Key::Enter | Key::Tab | Key::Backspace)) {
                self.follow = true;
            }
            if !self.search_frame(&input, &mut cx.ui.clipboard) {
                for k in &input.keys {
                    if !k.down {
                        continue;
                    }
                    match k.key {
                        Key::Up if !k.mods.ctrl && !k.mods.alt && !k.mods.logo && !k.mods.shift => {
                            self.history.older(&mut self.input);
                        }
                        Key::Down if !k.mods.ctrl && !k.mods.alt && !k.mods.logo && !k.mods.shift => {
                            self.history.newer(&mut self.input);
                        }
                        Key::Char('l') if k.mods.ctrl => {
                            self.lines.clear();
                            self.output_selection = None;
                        }
                        Key::PageUp => {
                            self.scroll -= area.h * 0.8;
                            self.follow = false;
                        }
                        Key::PageDown => self.scroll += area.h * 0.8,
                        Key::Home if k.mods.ctrl => {
                            self.scroll = 0.;
                            self.follow = false;
                        }
                        Key::End if k.mods.ctrl => self.follow = true,
                        _ => {}
                    }
                }
                let tab = completion::pressed(&input);
                let mut edit_input = input;
                edit_input.keys.retain(|k| !(k.mods.ctrl && matches!(k.key, Key::Home | Key::End)));
                if tab {
                    edit_input.keys.retain(|key| key.key != Key::Enter);
                }
                if let Some(line) = self.edit_frame(&edit_input, &mut cx.ui.clipboard) {
                    let (sys, settings, reqs) = (&mut *cx.sys, &mut *cx.settings, &mut *cx.requests);
                    self.run(&line, sys, settings, reqs);
                } else if tab {
                    self.complete_prompt(cx.sys);
                }
            }
        }
        if keyboard { cx.ui.keys_taken = true; }

        // Раскладка: строки → визуальные строки с переносом по ширине.
        let char_w = cx.ui.p.measure(&style, "M");
        let cols = math::max(10.0, math::floor(area.w / char_w)) as usize;
        let mode = self.search.as_ref().map(|s| s.display(&self.history));
        let prompt_text = if mode.is_some() { String::from("Поиск: ") } else { prompt(&self.cwd) };
        let edit = mode.map_or(&self.input, |(query, _)| query);
        let rows = &mut self.rows;
        rows.clear();
        for (i, l) in self.lines.iter().enumerate() {
            let full_len = l.text.chars().count() + if l.tone == Tone::Prompt { prompt_len(&l.cwd) } else { 0 };
            if full_len == 0 {
                rows.push((i, 0, 0));
                continue;
            }
            let mut s = 0;
            while s < full_len {
                let e = (s + cols).min(full_len);
                rows.push((i, s, e));
                s = e;
            }
        }
        let plen = prompt_text.chars().count();
        let input_len = plen + edit.text.chars().count();
        let input_rows = input_len / cols + 1;
        let content_h = (rows.len() + input_rows + usize::from(mode.is_some())) as f32 * line_h;
        let max = math::max(0.0, content_h - area.h);
        // Start at the last reachable row so the first wheel delta survives clamping.
        if self.follow { self.scroll = max; }
        if let Some(row) = self.find.as_mut().and_then(|f| f.reveal_row(rows)) {
            self.scroll = (row as f32 * line_h - (area.h - line_h) * 0.5).clamp(0., max);
        }
        let id = cx.id("term-scroll");
        let off = cx.ui.scroll(id, area, content_h, &mut self.scroll);
        self.follow = self.scroll >= max - 1.0;
        if mode.is_none() && self.find.is_none() && cx.focused && cx.ui.popup.is_none() {
            let select = cx.ui.interact(cx.id("term-select"), area);
            if select.hovered {
                cx.ui.cursor = CursorKind::Text;
            }
            if select.pressed || select.down {
                let mouse = cx.ui.mouse;
                let row = math::max(0.0, (mouse.y - area.y + off) / line_h) as usize;
                let col = math::max(0.0, math::round((mouse.x - area.x) / char_w)) as usize;
                if select.pressed {
                    self.dragging_input = row >= rows.len();
                    if !cx.ui.input.mods.shift || self.dragging_input {
                        self.output_selection = None;
                    }
                }
                if self.dragging_input {
                    let hit = selection::input_column(row.saturating_sub(rows.len()), col,
                        cols, plen, self.input.text.chars().count());
                    if select.pressed && !cx.ui.input.mods.shift {
                        self.input.anchor = hit;
                    }
                    self.input.cursor = hit;
                } else if let Some(&(line, lo, hi)) = rows.get(row.min(rows.len().saturating_sub(1))) {
                    let hit = (line, if row >= rows.len() { hi } else { lo + col.min(hi - lo) });
                    if let Some(selection) = &mut self.output_selection {
                        selection.cursor = hit;
                    } else {
                        self.input.anchor = self.input.cursor;
                        self.output_selection = Some(selection::OutputSelection { anchor: hit, cursor: hit });
                    }
                }
            }
        }
        let input = self.search.as_ref().map_or(&self.input, |s| s.display(&self.history).0);


        cx.ui.push_clip(Rect::new(area.x - 6.0, area.y - 2.0, area.w + 12.0, area.h + 4.0), 0.0);
        let first = (off / line_h) as usize;
        let visible = (area.h / line_h) as usize + 2;
        let selection = self.find.as_ref().and_then(find::Find::hit).or(self.output_selection);
        for (vi, (li, s, e)) in rows.iter().enumerate().skip(first).take(visible) {
            let y = area.y + vi as f32 * line_h - off;
            let l = &self.lines[*li];
            if let Some((a, b)) = selection.and_then(|sel| sel.row(*li, *s, *e)) {
                cx.ui.p.rect(Rect::new(area.x + (a - s) as f32 * char_w, y,
                    (b - a) as f32 * char_w, line_h), 2.0, Paint::Solid(t.term_selection));
            }
            if l.tone == Tone::Prompt {
                let p = prompt(&l.cwd);
                draw_prompt_row(cx, &l.text, &p, *s, *e, Vec2::new(area.x, y), &style, workspace.ink);
            } else {
                let seg = char_range(&l.text, *s, *e);
                let c = match l.tone {
                    Tone::Normal | Tone::Prompt => workspace.ink,
                    Tone::Dim => t.term_dim,
                    Tone::Error => t.term_red,
                    Tone::Ok => t.term_green,
                    Tone::Warn => t.term_yellow,
                };
                cx.ui.p.text(Vec2::new(area.x, y), &style, seg, c);
            }
        }
        // Строка ввода с приглашением и курсором-блоком.
        let base_row = rows.len();
        let query = mode.map(|_| format!("{prompt_text}{}", input.text));
        let (a, b) = (input.cursor.min(input.anchor), input.cursor.max(input.anchor));
        for r in visible_input_rows(base_row, input_rows, first, visible) {
            let y = area.y + (base_row + r) as f32 * line_h - off;
            let s = r * cols;
            let e = ((r + 1) * cols).min(input_len);
            let lo = s.max(plen + a);
            let hi = e.min(plen + b);
            if lo < hi {
                cx.ui.p.rect(Rect::new(area.x + (lo - s) as f32 * char_w, y,
                    (hi - lo) as f32 * char_w, line_h), 2.0, Paint::Solid(t.term_selection));
            }
            if s <= e {
                if let Some(query) = &query {
                    cx.ui.p.text(Vec2::new(area.x, y), &style, char_range(query, s, e), workspace.ink);
                } else {
                    draw_prompt_row(cx, &input.text, &prompt_text, s, e, Vec2::new(area.x, y), &style, workspace.ink);
                }
            }
        }
        let cur = plen + input.cursor;
        let cy = area.y + (base_row + cur / cols) as f32 * line_h - off;
        let cx_ = area.x + (cur % cols) as f32 * char_w;
        if self.find.is_some() {
            cx.ui.pop_clip();
            return;
        }
        if cx.focused && mode.is_none() && self.output_selection.is_none()
            && let Some(suffix) = self.history.suggestion(input) {
            let hint = char_range(suffix, 0, cols - cur % cols);
            cx.ui.p.text(Vec2::new(cx_, cy), &style, hint, t.term_dim);
        }
        if cx.focused {
            let blink = (cx.ui.now / 1.1).fract_f() < 0.56 || !cx.ui.look.animations;
            // The desktop's idle heartbeat advances the blink phase.
            if blink {
                cx.ui.p.rect(Rect::new(cx_, cy + 3.0, char_w, line_h - 5.0), 1.0, Paint::Solid(t.term_cursor));
                if let Some(ch) = input.text.chars().nth(input.cursor) {
                    let mut b = [0u8; 4];
                    cx.ui.p.text(Vec2::new(cx_, cy), &style, ch.encode_utf8(&mut b), t.term_bg);
                }
            }
        } else {
            cx.ui.p.stroke_rect(Rect::new(cx_, cy + 3.0, char_w, line_h - 5.0), 1.0, 1.5, t.term_cursor);
        }
        if let Some((query, hit)) = mode {
            let hint = hit.unwrap_or(if query.text.is_empty() {
                "Введите часть команды · Esc: отменить"
            } else {
                "Нет совпадений · Esc: отменить"
            });
            let visible: String = hint.chars().take(cols).collect();
            let y = area.y + (base_row + input_rows) as f32 * line_h - off;
            cx.ui.p.text(Vec2::new(area.x, y), &style, &visible, t.term_dim);
        }
        cx.ui.pop_clip();
    }
}

/// Приглашение `orbita@node:~/путь $ `.
fn prompt(cwd: &str) -> String {
    format!("orbita@node:{} $ ", short_path(cwd))
}

/// Count the displayed prefix without allocating a string for every offscreen line.
fn prompt_len(cwd: &str) -> usize {
    let path_len = cwd.strip_prefix("/home/user").map_or_else(
        || cwd.chars().count(), |rest| 1 + rest.chars().count(),
    );
    "orbita@node:".len() + path_len + " $ ".len()
}

/// A pasted command can fill thousands of rows. Shape only the rows in view.
fn visible_input_rows(base: usize, count: usize, first: usize, visible: usize) -> core::ops::Range<usize> {
    let start = first.saturating_sub(base).min(count);
    let end = first.saturating_add(visible).saturating_sub(base).min(count);
    start..end
}

/// Borrow a range of Unicode scalars without allocating a display string.
fn char_range(s: &str, start: usize, end: usize) -> &str {
    if start >= end { return ""; }
    if s.is_ascii() { return &s[start.min(s.len())..end.min(s.len())]; }
    let mut chars = s.chars();
    if start > 0 { chars.nth(start - 1); }
    let tail = chars.as_str();
    chars.nth(end - start - 1);
    &tail[..tail.len() - chars.as_str().len()]
}

/// Сокращает домашний каталог до `~`.
///
/// ```
/// assert_eq!(orbita_ui::apps::terminal::short_path("/home/user/Проекты"), "~/Проекты");
/// assert_eq!(orbita_ui::apps::terminal::short_path("/etc"), "/etc");
/// ```
pub fn short_path(p: &str) -> String {
    if let Some(rest) = p.strip_prefix("/home/user") {
        format!("~{rest}")
    } else {
        String::from(p)
    }
}

/// Рисует фрагмент `[s, e)` строки «приглашение + команда» с подсветкой:
/// пользователь — зелёный, путь — синий, `$` — приглушённый.
fn draw_prompt_row(cx: &mut AppCx, command: &str, prompt: &str, s: usize, e: usize, pos: Vec2, style: &TextStyle, ink: Color) {
    let t = cx.ui.theme;
    let char_w = cx.ui.p.measure(style, "M");
    let user_end = prompt.find(':').map(|b| prompt[..b].chars().count()).unwrap_or(0);
    let path_end = prompt.chars().count().saturating_sub(3);
    let plen = prompt.chars().count();
    let spans = [
        (0, user_end, t.term_green),
        (user_end, user_end + 1, t.term_dim),
        (user_end + 1, path_end, t.term_blue),
        (path_end, plen, t.term_dim),
        (plen, usize::MAX, ink),
    ];
    for (a, b, c) in spans {
        let a2 = a.max(s);
        let b2 = b.min(e);
        if a2 >= b2 {
            continue;
        }
        let seg = if a2 >= plen {
            char_range(command, a2 - plen, b2 - plen)
        } else {
            char_range(prompt, a2, b2)
        };
        cx.ui.p.text(Vec2::new(pos.x + (a2 - s) as f32 * char_w, pos.y), style, seg, c);
    }
}

#[cfg(all(test, feature = "system"))]
mod tests {
    use super::*;
    use crate::shell::Settings;
    use crate::system::ShellPort;

    #[test]
    fn wrapped_input_borrows_unicode_ranges_and_limits_work_to_the_viewport() {
        for path in ["/", "/home/user", "/home/user/Привет", "/Документы/💫"] {
            assert_eq!(prompt_len(path), prompt(path).chars().count());
        }
        for text in ["", "abcdef", "два✨abcЯ"] {
            for start in 0..12 {
                for end in start..12 {
                    let expected: String = text.chars().skip(start).take(end - start).collect();
                    assert_eq!(char_range(text, start, end), expected);
                }
            }
        }
        assert_eq!(visible_input_rows(16, 4000, 0, 14), 0..0);
        assert_eq!(visible_input_rows(16, 4000, 10, 14), 0..8);
        assert_eq!(visible_input_rows(16, 4000, 4003, 14), 3987..4000);
        assert_eq!(visible_input_rows(16, 4000, 6000, 14), 4000..4000);
    }

    #[test]
    fn terminal_draws_only_a_screenful_of_a_long_paste_and_keeps_the_cursor() {
        let mut sys = crate::system::NullSystem;
        let mut term = TerminalApp::new(&mut sys);
        let prompt = "я".repeat(32 * 1024);
        term.input.set(&prompt);
        let mut ui = crate::ui::Ui::new();
        ui.begin(&crate::FrameInput { width: 620, height: 240, scale: 1., ..Default::default() });
        term.ui(&mut AppCx {
            ui: &mut ui, sys: &mut sys, settings: &mut Default::default(), stats: &Default::default(),
            requests: &mut Vec::new(), focused: true, wid: 1,
        }, Rect::new(0., 0., 620., 240.));
        ui.end();
        assert!(term.scroll > 1000.);
        assert_eq!(term.input.text, prompt);
        assert_eq!(term.input.cursor, 32 * 1024);
        assert!((100..2000).contains(&ui.p.instance_count()));
    }

    #[test]
    fn first_wheel_event_leaves_follow_mode() {
        use crate::apps::{App, AppKind};
        use crate::input::FrameInput;
        let mut d = crate::Desktop::new(alloc::boxed::Box::new(ShellPort::demo("test","test")));
        d.open(AppKind::Terminal,None);
        let App::Terminal(term) = &mut d.windows[0].app else { panic!() };
        for _ in 0..45 { term.run("echo scroll", &mut *d.sys, &mut d.settings, &mut Vec::new()); }
        let mut input = FrameInput { width: 1024, height: 768, scale: 1., mouse: Some(Vec2::new(512.,384.)), ..Default::default() };
        for time in [1.,2.,3.] { input.time = time; d.frame(&input); }
        let App::Terminal(term) = &d.windows[0].app else { panic!() };
        let bottom = term.scroll;
        input.time = 4.;
        input.wheel.y = -48.;
        d.frame(&input);
        let App::Terminal(term) = &d.windows[0].app else { panic!() };
        assert_eq!(term.scroll,bottom-48.);
        assert!(!term.follow);
    }

    #[test]
    fn same_frame_text_and_enter_submit_the_complete_command() {
        let mut term = TerminalApp::new(&mut ShellPort::demo("test", "test"));
        term.input.set("echo ");
        let mut clip = crate::clipboard::Clipboard::default();
        let frame = crate::input::FrameInput {
            text: "done".into(),
            keys: alloc::vec![crate::input::KeyEvent { key: Key::Enter, down: true, mods: Default::default() }],
            ..Default::default()
        };
        assert_eq!(term.edit_frame(&frame, &mut clip).as_deref(), Some("echo done"));
        assert_eq!(term.input.text, "");
    }

    /// Constructs a frame with typed text and an optional pressed key.
    fn frame(text: &str, key: Option<(Key, bool)>) -> crate::input::FrameInput {
        crate::input::FrameInput {
            text: text.into(),
            keys: key.into_iter().map(|(key, ctrl)| crate::input::KeyEvent {
                key, down: true, mods: crate::input::Modifiers { ctrl, ..Default::default() },
            }).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn find_handles_held_enter_without_submitting_and_restores_the_draft_and_scroll() {
        let mut term = TerminalApp::new(&mut crate::system::NullSystem);
        let mut clip = crate::clipboard::Clipboard::default();
        term.input.set("echo draft");
        term.input.anchor = 3;
        term.output("Первая строка", Tone::Ok);
        term.scroll = 87.;
        term.follow = false;
        let lines = term.lines.len();
        assert!(term.find_frame(&frame("строка", Some((Key::Char('f'), true))), &mut clip));
        assert!(term.find_frame(&frame("", Some((Key::Enter, false))), &mut clip));
        assert!(term.find_frame(&frame("", Some((Key::Char('c'), true))), &mut clip));
        assert_eq!(clip.text(), "строка");
        term.scroll = 0.;
        assert!(term.find_frame(&frame("", Some((Key::Escape, false))), &mut clip));
        assert!(term.edit_frame(&frame("", Some((Key::Enter, false))), &mut clip).is_none());
        assert_eq!(term.scroll, 87.);
        assert_eq!(term.input.text, "echo draft");
        assert_eq!(term.input.anchor, 3);
        assert_eq!(term.lines.len(), lines);
    }

    #[test]
    fn prompt_word_motion_kill_yank_and_completion_preserve_unicode_boundaries() {
        let mut term = TerminalApp::new(&mut crate::system::NullSystem);
        let mut clip = crate::clipboard::Clipboard::default();
        term.history.submit("echo пчёлы");
        term.input.set("echo п");
        assert_eq!(term.history.suggestion(&term.input), Some("чёлы"));
        for (key, ctrl, text, cursor) in [
            (Key::Right, false, "echo пчёлы", 10),
            (Key::Left, true, "echo пчёлы", 5),
            (Key::Char('k'), true, "echo ", 5),
            (Key::Char('y'), true, "echo пчёлы", 10),
            (Key::Left, true, "echo пчёлы", 5),
            (Key::Char('u'), true, "пчёлы", 0),
            (Key::Char('y'), true, "echo пчёлы", 5),
            (Key::Right, true, "echo пчёлы", 10),
        ] {
            assert!(term.edit_frame(&frame("", Some((key, ctrl))), &mut clip).is_none());
            assert_eq!(term.input.text, text);
            assert_eq!(term.input.cursor, cursor);
            assert_eq!(term.input.anchor, cursor);
        }
        term.history.submit("history -c");
        term.input.set("echo п");
        assert_eq!(term.history.suggestion(&term.input), None);
    }

    #[test]
    fn worker_search_drops_stale_results_and_recalls_only_a_matching_local_entry() {
        let mut sys = ShellPort::demo("test", "test");
        let mut t = TerminalApp::new(&mut sys);
        t.remote = Some(Default::default());
        let mut clip = crate::clipboard::Clipboard::default();
        for command in ["echo abc", "echo def", "echo abc newer"] { t.history.submit(command); }
        let repeat = frame("", Some((Key::Char('r'), true)));
        t.search_frame(&repeat, &mut clip);
        t.search_frame(&frame("a", None), &mut clip);
        assert_eq!(t.remote.as_mut().unwrap().take().unwrap(), b"reverse\na");
        t.search_frame(&frame("b", None), &mut clip);
        t.search_frame(&frame("c", None), &mut clip);
        t.search_frame(&repeat, &mut clip);
        t.search_frame(&frame("", Some((Key::Enter, false))), &mut clip);
        let mut ui = crate::ui::Ui::new();
        let mut requests = Vec::new();
        let mut cx = crate::apps::AppCx {
            ui: &mut ui, sys: &mut sys, settings: &mut Settings::default(),
            stats: &Default::default(), requests: &mut requests, focused: true, wid: 1,
        };
        let mut reply = |t: &mut TerminalApp| {
            let r = t.remote.as_mut().unwrap();
            r.reply(b"matches\nffff".to_vec());
            let (request, response) = r.received().unwrap();
            t.apply_reply(&request, &response, &mut cx);
        };
        reply(&mut t);
        assert!(t.search.is_some());
        assert_eq!(t.remote.as_mut().unwrap().take().unwrap(), b"reverse\nabc");
        reply(&mut t);
        assert!(t.search.is_none());
        assert_eq!(t.input.text, "echo abc");
        assert!(t.remote.as_ref().unwrap().idle());
        assert!(requests.is_empty());
    }

    #[test]
    fn reverse_search_can_recall_an_older_command_without_submitting_it() {
        let mut sys = ShellPort::demo("test", "test");
        let mut term = TerminalApp::new(&mut sys);
        let mut clip = crate::clipboard::Clipboard::default();
        term.history.submit("echo поиск > /home/user/accidental.txt");
        term.history.submit("echo поиск newer");
        term.input.set("draft");
        let start = frame("", Some((Key::Char('r'), true)));
        assert!(term.search_frame(&start, &mut clip));
        term.search_frame(&frame("поиск", None), &mut clip);
        assert_eq!(term.search.as_ref().unwrap().display(&term.history).1, Some("echo поиск newer"));
        term.search_frame(&start, &mut clip);
        term.search_frame(&start, &mut clip); // oldest stays selected
        assert!(term.search_frame(&frame("", Some((Key::Enter, false))), &mut clip));
        assert!(term.search.is_none());
        assert_eq!(term.input.text, "echo поиск > /home/user/accidental.txt");
        assert!(sys.read_file("/home/user/accidental.txt").is_err());
        let press = frame("", Some((Key::Enter, false)));
        assert_eq!(term.edit_frame(&press, &mut clip), None, "auto-repeat must not submit");
        let mut release = press.clone();
        release.keys[0].down = false;
        assert_eq!(term.edit_frame(&release, &mut clip), None);
        assert_eq!(term.edit_frame(&frame("", Some((Key::Enter, false))), &mut clip).as_deref(),
            Some("echo поиск > /home/user/accidental.txt"));
    }

    #[test]
    fn same_frame_select_and_copy_preserves_prompt_and_accepts_new_text_with_ctrl_held() {
        let mut term = TerminalApp::new(&mut ShellPort::demo("test", "test"));
        let mut clip = crate::clipboard::Clipboard::default();
        term.input.set("echo test");
        let mut f = frame("", Some((Key::Char('a'), true)));
        f.keys.extend(frame("", Some((Key::Char('c'), true))).keys);
        assert_eq!(term.edit_frame(&f, &mut clip), None);
        assert_eq!(clip.text(), "echo test");
        assert_eq!(term.input.text, "echo test");
        let mut f = frame("echo newer", Some((Key::Enter, false)));
        f.mods.ctrl = true;
        assert_eq!(term.edit_frame(&f, &mut clip).as_deref(), Some("echo newer"));
    }

    #[test]
    fn no_match_does_not_submit_and_escape_preserves_exact_draft() {
        let mut term = TerminalApp::new(&mut ShellPort::demo("test", "test"));
        let mut clip = crate::clipboard::Clipboard::default();
        let draft = TextEdit { text: "эхо проба".into(), cursor: 2, anchor: 1 };
        term.input = draft.clone();
        term.history.submit("echo hello");
        term.search_frame(&frame("", Some((Key::Char('r'), true))), &mut clip);
        term.search_frame(&frame("nomatch", Some((Key::Enter, false))), &mut clip);
        assert!(term.search.is_some());
        assert_eq!(term.input, draft);
        term.search_frame(&frame("", Some((Key::Escape, false))), &mut clip);
        assert!(term.search.is_none());
        assert_eq!(term.input, draft);
    }

    #[test]
    fn search_rejects_an_over_limit_unicode_query_but_remains_editable() {
        let mut term = TerminalApp::new(&mut ShellPort::demo("test", "test"));
        let mut clip = crate::clipboard::Clipboard::default();
        term.history.submit("echo ёж");
        term.search_frame(&frame("", Some((Key::Char('r'), true))), &mut clip);
        term.search_frame(&frame("ёж", None), &mut clip);
        term.search_frame(&frame(&"ё".repeat(129), None), &mut clip);
        let (query, found) = term.search.as_ref().unwrap().display(&term.history);
        assert_eq!(query.text, "ёж");
        assert_eq!(found, Some("echo ёж"));
        term.search_frame(&frame("", Some((Key::Backspace, false))), &mut clip);
        assert_eq!(term.search.as_ref().unwrap().display(&term.history).0.text, "ё");
    }

    #[test]
    fn nested_terminal_runs_relative_script_and_keeps_window_directory() {
        const NESTED: &str = "/home/user/!workflow/nested space";
        let mut sys = ShellPort::demo("test", "gpu");
        sys.mkdir(NESTED).unwrap();
        sys.write_file(&format!("{NESTED}/a.txt"), b"xorbita-workflow\n").unwrap();
        sys.write_file(&format!("{NESTED}/run.sh"),
            include_bytes!("../../../orbita-build/examples/fixtures/gui-workflow.sh")).unwrap();
        let original = sys.cwd();
        let mut first = TerminalApp::new_at(Some(NESTED), &mut sys);
        let mut second = TerminalApp::new(&mut sys);
        let mut settings = Settings::default();
        let mut reqs = Vec::new();
        first.run("sh run.sh", &mut sys, &mut settings, &mut reqs);
        for (file, expected) in [("proof.txt", NESTED), ("loop.txt", "beta"), ("copy.txt", "xorbita-workflow\n")] {
            assert_eq!(
                sys.read_file(&format!("{NESTED}/{file}")).unwrap_or_else(|e| panic!("{file}: {e}: {:?}", first.lines)),
                expected.as_bytes(),
            );
        }
        second.run("pwd", &mut sys, &mut settings, &mut reqs);
        assert_eq!(second.lines.last().unwrap().text, original);
        first.run("cd ..", &mut sys, &mut settings, &mut reqs);
        first.run("false", &mut sys, &mut settings, &mut reqs);
        assert_eq!(first.cwd, "/home/user/!workflow");
        assert_eq!(sys.cwd(), original);
        assert_eq!(second.cwd, original);
    }

    #[test]
    fn ordinary_and_early_return_commands_share_the_scrollback_limit() {
        let mut sys = ShellPort::demo("test", "gpu");
        let mut term = TerminalApp::new(&mut sys);
        let mut settings = Settings::default();
        let mut reqs = Vec::new();
        for _ in 0..(MAX_SCROLL_LINES + 5) {
            term.run("", &mut sys, &mut settings, &mut reqs);
        }
        assert_eq!(term.lines.len(), MAX_SCROLL_LINES);
        term.run("open calculator", &mut sys, &mut settings, &mut reqs);
        assert_eq!(term.lines.len(), MAX_SCROLL_LINES);
        assert!(matches!(reqs.last(), Some(Request::Open(AppKind::Calculator, _))));
        assert!(term.lines.last().unwrap().text.contains("открыто"));
    }

    #[test]
    fn remote_terminal_only_runs_its_original_command_once_after_a_reply() {
        let mut sys = ShellPort::demo("test", "gpu");
        let mut settings = Settings::default();
        let mut requests = Vec::new();
        let Some(crate::apps::App::Terminal(mut t)) =
            crate::apps::App::remote("terminal", Some("/home/user"), &mut sys) else { panic!() };
        let mut ui = crate::ui::Ui::new();
        let mut exchange = |t: &mut TerminalApp, input: &str, reply: &str| {
            let e = t.remote.as_mut().unwrap();
            assert_eq!(e.take().unwrap(), input.as_bytes());
            e.reply(reply.as_bytes().to_vec());
            e.reply(reply.as_bytes().to_vec());
            ui.begin(&crate::FrameInput { width: 640, height: 450, scale: 1., ..Default::default() });
            t.ui(&mut AppCx {
                ui: &mut ui, sys: &mut sys, settings: &mut settings, stats: &Default::default(),
                requests: &mut requests, focused: true, wid: 1,
            }, Rect::new(0., 0., 620., 420.));
            ui.end();
        };
        let mut other_sys = crate::system::NullSystem;
        let mut local_requests = Vec::new();
        for line in ["echo single", "open editor /a", "open files"] {
            t.run(line, &mut other_sys, &mut Settings::default(), &mut local_requests);
        }
        assert!(local_requests.is_empty());
        assert!(t.lines.iter().all(|l| l.tone != Tone::Prompt));
        exchange(&mut t, "start\n/home/user", "ready");
        assert_eq!(t.cwd, "/home/user");
        exchange(&mut t, "execute\necho single", "interpreter\necho forged");
        assert_eq!(t.lines.iter().filter(|l| l.text == "single").count(), 1);
        assert!(!t.lines.iter().any(|l| l.text == "forged"));
        exchange(&mut t, "execute\nopen editor /a", "launch\neditor /forged");
        exchange(&mut t, "execute\nopen files", "launch\nfiles");
        assert!(matches!(&requests[..], [Request::Open(AppKind::Files, None)]));
        assert!(!t.remote.unwrap().has_work());
    }

    #[test]
    fn runs_real_shell_commands() {
        let mut sys = ShellPort::demo("test", "gpu");
        let mut term = TerminalApp::new(&mut sys);
        let mut settings = Settings::default();
        let mut reqs = Vec::new();
        term.run("echo один | cat", &mut sys, &mut settings, &mut reqs);
        assert!(term.lines.iter().any(|l| l.text == "один"));
        term.run("theme light", &mut sys, &mut settings, &mut reqs);
        assert_eq!(settings.mode, crate::tokens::ThemeMode::Light);
        term.run("open files", &mut sys, &mut settings, &mut reqs);
        assert!(matches!(reqs.last(), Some(Request::Open(AppKind::Files, _))));
    }
}
