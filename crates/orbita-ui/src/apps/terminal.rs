//! Терминал (`ob-term`): настоящий shell Orbita OS в окне дизайн-системы.
//!
//! Команды выполняет [`SystemPort::exec`] —
//! тот же интерпретатор, что и в консоли ядра (пайпы, перенаправления,
//! переменные, `if/for/while`, `sh script.sh`, `pkg`, `ping`). Дополнительно
//! терминал понимает команды оболочки: `theme`, `wallpaper`, `layout`, `accent`,
//! `blur`, `anim`, `fps`, `vsync`, `open <приложение>`, `notify <текст>`,
//! `exit`.

extern crate alloc;

mod completion;
mod history;
mod search;
mod selection;

use self::{history::History, search::{HistorySearch, SearchAction}};

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::{AppCx, AppKind, Request};
use crate::color::Color;
use crate::geom::{Rect, Vec2};
use crate::gfx::Paint;
use crate::input::Key;
use crate::math;
use crate::shell::{Desktop, Notice, Status};
use crate::system::SystemPort;
use crate::tokens::{radius, text};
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

/// Состояние терминала.
pub struct TerminalApp {
    /// Буфер вывода.
    pub lines: Vec<Line>,
    /// Строка ввода.
    pub input: TextEdit,
    owner: Option<u64>,
    pub(crate) installing: Option<u8>,
    history: History,
    search: Option<HistorySearch>,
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
        push("Введите help — список команд shell'а. Команды оболочки: theme, wallpaper, accent, blur, fps, vsync, open, notify, layout, locale.", Tone::Dim);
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
            lines,
            input: TextEdit::default(),
            owner: None, installing: None,
            history: History::default(),
            search: None,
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
        self.submit(line,cx_sys,settings,requests,None)
    }

    pub(crate) fn submit(&mut self, line: &str, cx_sys: &mut dyn SystemPort, settings: &mut crate::shell::Settings, requests: &mut Vec<Request>, icons:Option<&super::icon_pack::Icons>) {
        self.lines.push(Line { text: String::from(line), tone: Tone::Prompt, cwd: self.cwd.clone() });
        let trimmed = line.trim();
        self.history.submit(trimmed);
        self.search = None;
        self.search_enter_held = false;
        self.output_selection = None;
        self.follow = true;
        self.run_command(trimmed, cx_sys, settings, requests,icons);
        self.trim_scrollback();
    }

    /// Drops oldest logical output lines beyond the terminal's limit.
    /// Returns `()`; history and the editable prompt are unchanged.
    fn trim_scrollback(&mut self) {
        let overflow = self.lines.len().saturating_sub(MAX_SCROLL_LINES);
        if overflow != 0 {
            self.lines.drain(..overflow);
        }
    }

    /// Processes an already trimmed command through desktop commands or the
    /// interpreter. Returns `()` and appends any output to this terminal.
    fn run_command(&mut self, trimmed: &str, cx_sys: &mut dyn SystemPort, settings: &mut crate::shell::Settings, requests: &mut Vec<Request>, icons: Option<&super::icon_pack::Icons>) {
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
            "play" => {
                if rest.is_empty() {
                    self.lines.push(Line { text: "play <file.wav>|stop".into(), tone: Tone::Error, cwd: String::new() });
                    return;
                }
                let path = (rest != "stop").then(|| if rest.starts_with('/') {
                    String::from(rest)
                } else {
                    crate::system::join_path(&self.cwd, rest)
                });
                requests.push(Request::Play(crate::shell::sound::Source::Terminal, path));
                return;
            }
            "exit" => {
                requests.push(Request::CloseSelf);
                return;
            }
            "open" => {
                match AppKind::from_key(rest.split(' ').next().unwrap_or("")) {
                    Some(k) => {
                        let arg = rest.splitn(2, ' ').nth(1).map(String::from);
                        requests.push(Request::Open(k, arg));
                        self.lines.push(Line { text: format!("ok: открыто «{}»", k.title()), tone: Tone::Ok, cwd: String::new() });
                    }
                    None => self.lines.push(Line {
                        text: String::from("error: неизвестное приложение (files, terminal, editor, monitor, settings, calculator, browser, video, packages, about)"),
                        tone: Tone::Error,
                        cwd: String::new(),
                    }),
                }
                return;
            }
            "scale" => {
                match rest {
                    "auto" => requests.push(Request::DisplayScale(0)),
                    "100" | "125" | "150" | "175" | "200" => requests.push(Request::DisplayScale(rest.parse().unwrap_or_default())),
                    _ => self.lines.push(Line {text:"scale auto|100|125|150|175|200".into(),tone:Tone::Dim,cwd:String::new()}),
                }
                return;
            }
            "ui" => {
                if let Some(request) = crate::shell::skin_views::Views::command(rest) {
                    requests.push(request);
                    return;
                }
                match rest {
                    "edit" | "reload" => requests.push(Request::ViewDesign { edit: rest == "edit" }),
                    "settings edit" => requests.push(Request::SettingsDesign(super::ShellDesign::Edit)),
                    "settings reload" => requests.push(Request::SettingsDesign(super::ShellDesign::Reload)),
                    "settings reset" => requests.push(Request::SettingsDesign(super::ShellDesign::Reset)),
                    "shell edit" => requests.push(Request::ShellDesign(super::ShellDesign::Edit)),
                    "shell reload" => requests.push(Request::ShellDesign(super::ShellDesign::Reload)),
                    "shell reset" => requests.push(Request::ShellDesign(super::ShellDesign::Reset)),
                    _ => self.lines.push(Line { text: "ui edit | ui reload | ui shell|settings|files|calculator edit|reload|reset".into(), tone: Tone::Error, cwd: String::new() }),
                }
                return;
            }
            "icon" => {
                if let Some(path)=rest.strip_prefix("add ") {
                    requests.push(Request::InstallIcon(path.trim().into()));
                    return;
                }
                if let Some((key,icon))=rest.strip_prefix("tag ").and_then(|r|r.split_once(' ')) {
                    requests.push(Request::TagIcon(key.into(),icon.trim().into()));
                    return;
                }
                if rest=="list" {
                    let names = if let Some(icons) = icons {
                        icons.names()
                    } else {
                        let mut icons = super::icon_pack::Icons::default();
                        icons.load_library(cx_sys);
                        icons.names()
                    };
                    for name in &names {
                        self.lines.push(Line{text:format!("@{name}"),tone:Tone::Normal,cwd:String::new()});
                    }
                    if names.is_empty() {
                        self.lines.push(Line{text:"icon add /home/user/icon.png".into(),tone:Tone::Dim,cwd:String::new()});
                    }
                    return;
                }
                if let Some((name, path)) = rest.split_once(' ') {
                    if let Some(kind) = AppKind::from_key(name) {
                        requests.push(Request::Icon(kind, path.trim().into()));
                        return;
                    }
                }
                self.lines.push(Line { text: "icon add /home/user/file.png | icon list | icon <app> default|@name|/path | icon tag work star|@name".into(), tone: Tone::Error, cwd: String::new() });
                return;
            }
            "locale" => {
                if matches!(rest, "" | "help") {
                    for command in [
                        "locale new de-DE   ·   locale edit de-DE",
                        "locale load de-DE  ·   locale use builtin",
                        "locale import /home/user/de-DE.orblang",
                    ] {
                        self.lines.push(Line { text: command.into(), tone: Tone::Dim, cwd: String::new() });
                    }
                } else {
                    requests.push(Request::Locale(rest.into()));
                }
                return;
            }
            "layout" => {
                if matches!(rest, "" | "help") {
                    for command in [
                        "layout new <id>   ·   layout edit <id>   ·   layout load <id>",
                        "layout import /home/user/demo.orblayout",
                        "layout use <id>   ·   layout use en   ·   layout use ru",
                    ] {
                        self.lines.push(Line { text: command.into(), tone: Tone::Dim, cwd: String::new() });
                    }
                } else {
                    requests.push(Request::Layout(rest.into()));
                }
                return;
            }
            "wallpaper" if rest.starts_with('/') => {
                requests.push(Request::Wallpaper(String::from(rest)));
                return;
            }
            "notify" => {
                let text = if rest.is_empty() { "Тестовое уведомление" } else { rest };
                requests.push(Request::Notify(Notice::new("Терминал", text, Status::Info)));
                return;
            }
            "edit" | "nano" | "vim" => {
                let path = if rest.starts_with('/') { String::from(rest) } else { crate::system::join_path(&self.cwd, rest) };
                requests.push(Request::Open(AppKind::Editor, Some(path)));
                return;
            }
            _ => {}
        }
        if let Some(owner) = self.owner {
            if let Some(start) = cx_sys.begin_install(trimmed) {
                match start {
                    Ok(name) => {
                        self.installing = Some(0);
                        requests.push(Request::Installing(owner, name));
                    }
                    Err(error) => self.lines.push(Line { text: error, tone: Tone::Error, cwd: String::new() }),
                }
                return;
            }
        }
        let out = cx_sys.exec_at(&mut self.cwd, trimmed);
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
        match search.update(input, clipboard, &self.history, started) {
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
        if let Some(text) = completion::complete(&mut self.input, &self.cwd, system) {
            self.lines.push(Line { text, tone: Tone::Dim, cwd: String::new() });
            self.trim_scrollback();
            self.follow = true;
        }
    }

    pub(crate) fn install_result(&mut self, text: String, success: bool) {
        self.installing = None;
        self.lines.push(Line { text, tone: if success { Tone::Ok } else { Tone::Error }, cwd: String::new() });
        self.trim_scrollback();
        self.follow = true;
    }

    /// Рисует терминал.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        let t = cx.ui.theme;
        let style = text::MONO_MD;
        // `.ob-term`: padding 8 20 20, без жёстких границ с окном.
        self.owner = Some(cx.wid);
        let mut area = Rect::new(body.x + 20.0, body.y + 4.0, body.w - 40.0, body.h - 24.0);
        if let Some(percent) = self.installing {
            area.h -= 38.;
            let track = Rect::new(area.x, area.bottom()+9., area.w, 4.);
            cx.ui.p.rect(track, 2., crate::gfx::Paint::Solid(t.stroke_default));
            cx.ui.p.rect(Rect { w: track.w * f32::from(percent) / 100., ..track }, 2., crate::gfx::Paint::Solid(t.accent_text));
            let label = cx.settings.language.text("Установка", "Installing");
            cx.ui.p.text(Vec2::new(area.x, track.bottom()+6.), &text::MONO_SM,
                &format!("{label}  {percent}%    Ctrl+C"), t.term_fg);
            if cx.focused && !cx.ui.keys_taken && cx.ui.popup.is_none() && cx.ui.input.ctrl('c') && !cx.ui.input.mods.shift
                && self.input.anchor == self.input.cursor && self.output_selection.is_none() {
                cx.requests.push(Request::CancelInstall(cx.wid));
                cx.ui.keys_taken = true;
            }
        }
        let line_h = style.line;
        // Ввод.
        if cx.focused && !cx.ui.keys_taken && cx.ui.popup.is_none() {
            let input = cx.ui.input.clone();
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
                        _ => {}
                    }
                }
                let tab = completion::pressed(&input);
                let mut edit_input = input;
                if tab {
                    edit_input.keys.retain(|key| key.key != Key::Enter);
                }
                if let Some(line) = self.edit_frame(&edit_input, &mut cx.ui.clipboard) {
                    let (sys, settings, reqs) = (&mut *cx.sys, &mut *cx.settings, &mut *cx.requests);
                    self.submit(&line, sys, settings, reqs, Some(&cx.ui.app_icons));
                } else if tab {
                    self.complete_prompt(cx.sys);
                }
            }
            cx.ui.keys_taken = true;
        }

        // Раскладка: строки → визуальные строки с переносом по ширине.
        let char_w = cx.ui.p.measure(&style, "M");
        let cols = math::max(10.0, math::floor(area.w / char_w)) as usize;
        let mode = self.search.as_ref().map(|s| s.display(&self.history));
        let prompt_text = if mode.is_some() { String::from("Поиск: ") } else { prompt(&self.cwd) };
        let edit = mode.map_or(&self.input, |(query, _)| query);
        let mut rows: Vec<(usize, usize, usize)> = Vec::new(); // (line, start char, end char)
        for (i, l) in self.lines.iter().enumerate() {
            let full_len = l.text.chars().count() + if l.tone == Tone::Prompt { prompt(&l.cwd).chars().count() } else { 0 };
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
        let input_len = prompt_text.chars().count() + edit.text.chars().count();
        let input_rows = input_len / cols + 1;
        let content_h = (rows.len() + input_rows + usize::from(mode.is_some())) as f32 * line_h;
        let max = math::max(0.0, content_h - area.h);
        // Start at the last reachable row so the first wheel delta survives clamping.
        if self.follow { self.scroll = max; }
        let id = cx.id("term-scroll");
        let off = cx.ui.scroll(id, area, content_h, &mut self.scroll);
        self.follow = self.scroll >= max - 1.0;
        let plen = prompt_text.chars().count();
        if mode.is_none() && cx.focused && cx.ui.popup.is_none() {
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
        for (vi, (li, s, e)) in rows.iter().enumerate().skip(first).take(visible) {
            let y = area.y + vi as f32 * line_h - off;
            let l = &self.lines[*li];
            if let Some((a, b)) = self.output_selection.and_then(|sel| sel.row(*li, *s, *e)) {
                cx.ui.p.rect(Rect::new(area.x + (a - s) as f32 * char_w, y,
                    (b - a) as f32 * char_w, line_h), 2.0, Paint::Solid(t.term_selection));
            }
            if l.tone == Tone::Prompt {
                let p = prompt(&l.cwd);
                let full: String = p.chars().chain(l.text.chars()).collect();
                draw_prompt_row(cx, &full, &p, *s, *e, Vec2::new(area.x, y));
            } else {
                let seg: String = l.text.chars().skip(*s).take(e - s).collect();
                let c = match l.tone {
                    Tone::Normal | Tone::Prompt => t.term_fg,
                    Tone::Dim => t.term_dim,
                    Tone::Error => t.term_red,
                    Tone::Ok => t.term_green,
                    Tone::Warn => t.term_yellow,
                };
                cx.ui.p.text(Vec2::new(area.x, y), &style, &seg, c);
            }
        }
        // Строка ввода с приглашением и курсором-блоком.
        let full: String = prompt_text.chars().chain(input.text.chars()).collect();
        let base_row = rows.len();
        let (a, b) = (input.cursor.min(input.anchor), input.cursor.max(input.anchor));
        for r in 0..input_rows {
            let y = area.y + (base_row + r) as f32 * line_h - off;
            let s = r * cols;
            let e = ((r + 1) * cols).min(full.chars().count());
            let lo = s.max(plen + a);
            let hi = e.min(plen + b);
            if lo < hi {
                cx.ui.p.rect(Rect::new(area.x + (lo - s) as f32 * char_w, y,
                    (hi - lo) as f32 * char_w, line_h), 2.0, Paint::Solid(t.term_selection));
            }
            if s <= e {
                if mode.is_some() {
                    let segment: String = full.chars().skip(s).take(e - s).collect();
                    cx.ui.p.text(Vec2::new(area.x, y), &style, &segment, t.term_fg);
                } else {
                    draw_prompt_row(cx, &full, &prompt_text, s, e, Vec2::new(area.x, y));
                }
            }
        }
        let cur = plen + input.cursor;
        let cy = area.y + (base_row + cur / cols) as f32 * line_h - off;
        let cx_ = area.x + (cur % cols) as f32 * char_w;
        if cx.focused {
            let blink = (cx.ui.now / 1.1).fract_f() < 0.56 || !cx.ui.look.animations;
            // The idle heartbeat is sufficient for a 550 ms caret blink.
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
        let _ = radius::XS;
        let _ = Color::WHITE;
    }
}

/// Приглашение `orbita@node:~/путь $ `.
fn prompt(cwd: &str) -> String {
    format!("orbita@node:{} $ ", short_path(cwd))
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
fn draw_prompt_row(cx: &mut AppCx, full: &str, prompt: &str, s: usize, e: usize, pos: Vec2) {
    let t = cx.ui.theme;
    let style = text::MONO_MD;
    let char_w = cx.ui.p.measure(&style, "M");
    let user_end = prompt.find(':').map(|b| prompt[..b].chars().count()).unwrap_or(0);
    let path_end = prompt.chars().count().saturating_sub(3);
    let plen = prompt.chars().count();
    let spans = [
        (0, user_end, t.term_green),
        (user_end, user_end + 1, t.term_dim),
        (user_end + 1, path_end, t.term_blue),
        (path_end, plen, t.term_dim),
        (plen, usize::MAX, t.term_fg),
    ];
    for (a, b, c) in spans {
        let a2 = a.max(s);
        let b2 = b.min(e);
        if a2 >= b2 {
            continue;
        }
        let seg: String = full.chars().skip(a2).take(b2 - a2).collect();
        cx.ui.p.text(Vec2::new(pos.x + (a2 - s) as f32 * char_w, pos.y), &style, &seg, c);
    }
}

#[cfg(all(test, feature = "system"))]
mod tests {
    use super::*;
    use crate::shell::Settings;
    use crate::system::ShellPort;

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
    fn locale_preserves_tag_case_and_does_not_change_the_keyboard() {
        let mut sys = ShellPort::demo("test", "gpu");
        let mut term = TerminalApp::new(&mut sys);
        let mut settings = Settings::default();
        let layout = settings.keyboard_layout;
        let mut requests = Vec::new();
        term.run("locale help", &mut sys, &mut settings, &mut requests);
        assert!(requests.is_empty());
        term.run("locale load de-DE", &mut sys, &mut settings, &mut requests);
        assert_eq!(requests, [Request::Locale("load de-DE".into())]);
        assert_eq!(settings.keyboard_layout, layout);
    }

    #[test]
    fn interface_commands_keep_view_shell_and_settings_isolated() {
        use crate::apps::ShellDesign::{Edit, Reload, Reset};
        let mut sys = ShellPort::demo("test", "gpu");
        let mut term = TerminalApp::new(&mut sys);
        let mut settings = Settings::default();
        let mut requests = Vec::new();
        for (cmd, request) in [
            ("ui edit", Request::ViewDesign { edit: true }),
            ("ui reload", Request::ViewDesign { edit: false }),
            ("ui shell edit", Request::ShellDesign(Edit)),
            ("ui shell reload", Request::ShellDesign(Reload)),
            ("ui shell reset", Request::ShellDesign(Reset)),
            ("ui settings edit", Request::SettingsDesign(Edit)),
            ("ui settings reload", Request::SettingsDesign(Reload)),
            ("ui settings reset", Request::SettingsDesign(Reset)),
            ("ui files edit", Request::AppDesign(AppKind::Files, Edit)),
            ("ui files reload", Request::AppDesign(AppKind::Files, Reload)),
            ("ui files reset", Request::AppDesign(AppKind::Files, Reset)),
            ("ui calculator edit", Request::AppDesign(AppKind::Calculator, Edit)) ,
        ] {
            term.run(cmd, &mut sys, &mut settings, &mut requests);
            assert_eq!(requests, [request], "{cmd}");
            requests.clear();
        }
        for cmd in ["ui reset", "ui shell edit extra", "ui settings exec", "ui files /tmp", "ui files edit extra", "ui ../files edit"] {
            term.run(cmd, &mut sys, &mut settings, &mut requests);
            assert!(requests.is_empty());
        }
    }

    #[test]
    fn layout_help_stays_local_and_import_keeps_spaces_in_path() {
        let mut sys = ShellPort::demo("test", "gpu");
        let mut term = TerminalApp::new(&mut sys);
        let mut settings = Settings::default();
        let mut requests = Vec::new();
        term.run("layout help", &mut sys, &mut settings, &mut requests);
        assert!(requests.is_empty());
        assert!(term.lines.iter().any(|l| l.text.contains("layout new <id>")));
        term.run("layout import /home/user/my keys.orblayout", &mut sys, &mut settings, &mut requests);
        assert_eq!(requests, [Request::Layout("import /home/user/my keys.orblayout".into())]);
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
