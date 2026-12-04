//! Терминал (`ob-term`): настоящий shell Orbita OS в окне дизайн-системы.
//!
//! Команды выполняет [`SystemPort::exec`] —
//! тот же интерпретатор, что и в консоли ядра (пайпы, перенаправления,
//! переменные, `if/for/while`, `sh script.sh`, `pkg`, `ping`). Дополнительно
//! терминал понимает команды оболочки: `theme`, `wallpaper`, `accent`,
//! `blur`, `anim`, `fps`, `vsync`, `open <приложение>`, `notify <текст>`,
//! `exit`.

extern crate alloc;

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::ops::Range;

use super::{AppCx, AppKind, Request};
use crate::geom::{Rect, Vec2};
use crate::gfx::Paint;
use crate::input::Key;
use crate::math;
use crate::shell::{Desktop, Notice, Status};
use crate::system::SystemPort;
use crate::tokens::text;
use crate::ui::TextEdit;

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

const SCROLLBACK_LIMIT: usize = 2_000;

struct BufferedLine {
    source: Line,
    prompt: String,
}

#[derive(Clone)]
struct VisualRow {
    line: usize,
    bytes: Range<usize>,
}

#[derive(Default)]
struct Scrollback {
    lines: VecDeque<BufferedLine>,
    rows: VecDeque<VisualRow>,
    first_line: usize,
    wrapped_until: usize,
    cols: usize,
}

impl Scrollback {
    /// Append a logical line and report the number of wrapped rows evicted.
    fn push(&mut self, source: Line) -> usize {
        let prompt = if source.tone == Tone::Prompt { prompt(&source.cwd) } else { String::new() };
        self.lines.push_back(BufferedLine { source, prompt });
        if self.lines.len() <= SCROLLBACK_LIMIT {
            return 0;
        }
        self.lines.pop_front();
        self.first_line += 1;
        let dropped = self.rows.partition_point(|row| row.line < self.first_line);
        self.rows.drain(..dropped);
        self.wrapped_until = self.wrapped_until.max(self.first_line);
        dropped
    }

    fn clear(&mut self) {
        self.lines.clear();
        self.rows.clear();
        self.first_line = 0;
        self.wrapped_until = 0;
    }

    /// Cache the UTF-8 boundaries of wrapped rows once per column count.
    /// Keep the target offset anchored to the same text after reflow.
    fn reflow(&mut self, cols: usize, scroll: f32, line_h: f32) -> f32 {
        let end_line = self.first_line + self.lines.len();
        if self.cols == cols && self.wrapped_until == end_line {
            return scroll;
        }
        let anchor = if self.cols != cols {
            self.cols = cols;
            self.wrapped_until = self.first_line;
            let anchor = self.rows.get((scroll / line_h) as usize).cloned();
            self.rows.clear();
            anchor
        } else {
            None
        };
        for (idx, line) in self.lines.iter().enumerate().skip(self.wrapped_until - self.first_line) {
            self.rows.extend(wrap_rows(&line.prompt, &line.source.text, cols).map(|bytes| VisualRow {
                line: self.first_line + idx,
                bytes,
            }));
        }
        self.wrapped_until = end_line;
        if let Some(anchor) = anchor {
            let after_anchor = self.rows.partition_point(|row| {
                (row.line, row.bytes.start) <= (anchor.line, anchor.bytes.start)
            });
            return after_anchor.saturating_sub(1) as f32 * line_h + scroll % line_h;
        }
        scroll
    }
}

fn wrap_rows<'a>(prefix: &'a str, text: &'a str, cols: usize) -> impl Iterator<Item = Range<usize>> + 'a {
    let mut start = 0;
    prefix.char_indices()
        .map(|(offset, _)| offset)
        .chain(text.char_indices().map(move |(offset, _)| prefix.len() + offset))
        .skip(cols)
        .step_by(cols)
        .chain(core::iter::once(prefix.len() + text.len()))
        .map(move |end| {
            let row = start..end;
            start = end;
            row
        })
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

/// Состояние терминала.
pub struct TerminalApp {
    scrollback: Scrollback,
    /// Строка ввода.
    pub input: TextEdit,
    history: Vec<String>,
    hist_pos: Option<usize>,
    scroll: f32,
    follow: bool,
    cwd: String,
}

impl TerminalApp {
    /// Новый терминал с приветствием.
    pub fn new(sys: &mut dyn SystemPort) -> TerminalApp {
        let info = sys.info();
        let mut scrollback = Scrollback::default();
        let mut push = |t: &str, tone: Tone| scrollback.push(Line { text: String::from(t), tone, cwd: String::new() });
        push(&format!("{} — {}", info.os, info.machine), Tone::Dim);
        push("Введите help — список команд shell'а. Команды оболочки: theme, wallpaper, accent, blur, fps, vsync, open, notify.", Tone::Dim);
        push("", Tone::Normal);
        TerminalApp {
            scrollback,
            input: TextEdit::default(),
            history: Vec::new(),
            hist_pos: None,
            scroll: 0.0,
            follow: true,
            cwd: sys.cwd(),
        }
    }

    /// Строки, оставшиеся в буфере прокрутки, от старых к новым.
    pub fn lines(&self) -> impl Iterator<Item = &Line> {
        self.scrollback.lines.iter().map(|buffered| &buffered.source)
    }

    fn push_line(&mut self, line: Line) {
        let dropped = self.scrollback.push(line);
        self.scroll = math::max(0.0, self.scroll - dropped as f32 * text::MONO_MD.line);
    }

    fn clear(&mut self) {
        self.scrollback.clear();
        self.scroll = 0.0;
        self.follow = true;
    }

    /// Заголовок окна: `user@orbita — ~/путь`.
    pub fn title(&self) -> String {
        format!("orbita — {}", short_path(&self.cwd))
    }

    /// Выполняет строку (вызывается по Enter; публично — для тестов и скриптов).
    pub fn run(&mut self, line: &str, cx_sys: &mut dyn SystemPort, settings: &mut crate::shell::Settings, requests: &mut Vec<Request>) {
        self.push_line(Line { text: String::from(line), tone: Tone::Prompt, cwd: self.cwd.clone() });
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            self.history.push(String::from(trimmed));
        }
        self.hist_pos = None;
        self.follow = true;
        if trimmed.is_empty() {
            return;
        }
        // Команды оболочки рабочего стола.
        if let Some(out) = Desktop::shell_command(settings, trimmed) {
            for l in out {
                self.push_line(Line { tone: Tone::Ok, text: l, cwd: String::new() });
            }
            return;
        }
        let mut parts = trimmed.splitn(2, ' ');
        let cmd = parts.next().unwrap_or("");
        let rest = parts.next().unwrap_or("").trim();
        match cmd {
            "exit" => {
                requests.push(Request::CloseSelf);
                return;
            }
            "open" => {
                match AppKind::from_key(rest.split(' ').next().unwrap_or("")) {
                    Some(k) => {
                        let arg = rest.splitn(2, ' ').nth(1).map(String::from);
                        requests.push(Request::Open(k, arg));
                        self.push_line(Line { text: format!("ok: открыто «{}»", k.title()), tone: Tone::Ok, cwd: String::new() });
                    }
                    None => self.push_line(Line {
                        text: String::from("error: неизвестное приложение (files, terminal, editor, monitor, settings, about)"),
                        tone: Tone::Error,
                        cwd: String::new(),
                    }),
                }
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
        let out = cx_sys.exec(trimmed);
        if out.clear {
            self.clear();
        }
        for l in out.lines {
            let tone = classify(&l);
            self.push_line(Line { text: l, tone, cwd: String::new() });
        }
        if out.status != 0 && !out.clear {
            self.push_line(Line { text: format!("exit {}", out.status), tone: Tone::Dim, cwd: String::new() });
        }
        self.cwd = cx_sys.cwd();
    }

    /// Рисует терминал.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        let t = cx.ui.theme;
        let style = text::MONO_MD;
        // `.ob-term`: padding 8 20 20, без жёстких границ с окном.
        let area = Rect::new(body.x + 20.0, body.y + 4.0, body.w - 40.0, body.h - 24.0);
        let line_h = style.line;
        // Ввод.
        if cx.focused && !cx.ui.keys_taken && cx.ui.popup.is_none() {
            let input = cx.ui.input.clone();
            for k in &input.keys {
                if !k.down {
                    continue;
                }
                match k.key {
                    Key::Up if !self.history.is_empty() => {
                        let p = match self.hist_pos {
                            None => self.history.len() - 1,
                            Some(p) => p.saturating_sub(1),
                        };
                        self.hist_pos = Some(p);
                        self.input.set(&self.history[p]);
                    }
                    Key::Down => {
                        if let Some(p) = self.hist_pos {
                            if p + 1 < self.history.len() {
                                self.hist_pos = Some(p + 1);
                                self.input.set(&self.history[p + 1]);
                            } else {
                                self.hist_pos = None;
                                self.input.set("");
                            }
                        }
                    }
                    Key::Char('l') if k.mods.ctrl => self.clear(),
                    Key::Char('c') if k.mods.ctrl && self.input.cursor == self.input.anchor => {
                        let l = format!("{}^C", self.input.text);
                        self.push_line(Line { text: l, tone: Tone::Prompt, cwd: self.cwd.clone() });
                        self.input.set("");
                    }
                    Key::PageUp => {
                        self.scroll -= area.h * 0.8;
                        self.follow = false;
                    }
                    Key::PageDown => self.scroll += area.h * 0.8,
                    Key::Enter => {
                        let line = core::mem::take(&mut self.input.text);
                        self.input.set("");
                        let (sys, settings, reqs) = (&mut *cx.sys, &mut *cx.settings, &mut *cx.requests);
                        self.run(&line, sys, settings, reqs);
                    }
                    _ => {}
                }
            }
            let mut clip = core::mem::take(&mut cx.ui.clipboard);
            let mut filtered = input.clone();
            filtered.keys.retain(|k| !matches!(k.key, Key::Up | Key::Down | Key::Enter | Key::Char('l')));
            self.input.apply(&filtered, &mut clip);
            cx.ui.clipboard = clip;
            cx.ui.keys_taken = true;
        }

        let char_w = cx.ui.p.measure(&style, "M");
        let cols = math::max(10.0, math::floor(area.w / char_w)) as usize;
        self.scroll = self.scrollback.reflow(cols, self.scroll, line_h);
        let prompt_text = prompt(&self.cwd);
        let plen = prompt_text.chars().count();
        let input_len = plen + self.input.text.chars().count();
        let input_rows = input_len / cols + 1;
        let base_row = self.scrollback.rows.len();
        let content_h = (base_row + input_rows) as f32 * line_h;
        let max = math::max(0.0, content_h - area.h);
        if self.follow {
            self.scroll = max;
        }
        let id = cx.id("term-scroll");
        let off = math::clamp(cx.ui.scroll(id, area, content_h, &mut self.scroll), 0.0, max);
        self.follow = self.scroll >= max - 1.0;

        cx.ui.push_clip(Rect::new(area.x - 6.0, area.y - 2.0, area.w + 12.0, area.h + 4.0), 0.0);
        let first = (off / line_h) as usize;
        let visible = (area.h / line_h) as usize + 2;
        for (vi, row) in self.scrollback.rows.iter().enumerate().skip(first).take(visible) {
            let y = area.y + vi as f32 * line_h - off;
            let buffered = &self.scrollback.lines[row.line - self.scrollback.first_line];
            let l = &buffered.source;
            let pos = Vec2::new(area.x, y);
            if l.tone == Tone::Prompt {
                draw_prompt_row(cx, &buffered.prompt, &l.text, &row.bytes, pos, char_w);
            } else {
                let c = match l.tone {
                    Tone::Normal | Tone::Prompt => t.term_fg,
                    Tone::Dim => t.term_dim,
                    Tone::Error => t.term_red,
                    Tone::Ok => t.term_green,
                    Tone::Warn => t.term_yellow,
                };
                cx.ui.p.text(pos, &style, &l.text[row.bytes.clone()], c);
            }
        }
        // Строка ввода с приглашением и курсором-блоком.
        let first_input = first.saturating_sub(base_row);
        let end_input = (first + visible).saturating_sub(base_row);
        let visible_input_rows = end_input.saturating_sub(first_input);
        for (r, bytes) in wrap_rows(&prompt_text, &self.input.text, cols)
            .enumerate()
            .skip(first_input)
            .take(visible_input_rows)
        {
            let pos = Vec2::new(area.x, area.y + (base_row + r) as f32 * line_h - off);
            draw_prompt_row(cx, &prompt_text, &self.input.text, &bytes, pos, char_w);
        }
        let cur = plen + self.input.cursor;
        let cy = area.y + (base_row + cur / cols) as f32 * line_h - off;
        let cx_ = area.x + (cur % cols) as f32 * char_w;
        let (a, b) = (self.input.cursor.min(self.input.anchor), self.input.cursor.max(self.input.anchor));
        if a != b {
            let sx = area.x + ((plen + a) % cols) as f32 * char_w;
            cx.ui.p.rect(Rect::new(sx, cy, (b - a) as f32 * char_w, line_h), 2.0, Paint::Solid(t.term_selection));
        }
        if cx.focused {
            if cx.ui.caret_visible() {
                cx.ui.p.rect(Rect::new(cx_, cy + 3.0, char_w, line_h - 5.0), 1.0, Paint::Solid(t.term_cursor));
                if let Some(ch) = self.input.text.chars().nth(self.input.cursor) {
                    let mut b = [0u8; 4];
                    cx.ui.p.text(Vec2::new(cx_, cy), &style, ch.encode_utf8(&mut b), t.term_bg);
                }
            }
        } else {
            cx.ui.p.stroke_rect(Rect::new(cx_, cy + 3.0, char_w, line_h - 5.0), 1.0, 1.5, t.term_cursor);
        }
        cx.ui.pop_clip();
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
fn draw_prompt_row(cx: &mut AppCx, prompt: &str, line: &str, bytes: &Range<usize>, pos: Vec2, char_w: f32) {
    let t = cx.ui.theme;
    let style = text::MONO_MD;
    let user_end = "orbita@node".len();
    let plen = prompt.len();
    let path_end = plen - " $ ".len();
    let spans = [
        (0..user_end, t.term_green),
        (user_end..user_end + 1, t.term_dim),
        (user_end + 1..path_end, t.term_blue),
        (path_end..plen, t.term_dim),
    ];
    let mut x = pos.x;
    for (span, color) in spans {
        let start = span.start.max(bytes.start);
        let end = span.end.min(bytes.end);
        if start < end {
            let text = &prompt[start..end];
            cx.ui.p.text(Vec2::new(x, pos.y), &style, text, color);
            x += text.chars().count() as f32 * char_w;
        }
    }
    if bytes.end > plen {
        let start = bytes.start.saturating_sub(plen);
        let text = &line[start..bytes.end - plen];
        cx.ui.p.text(Vec2::new(x, pos.y), &style, text, t.term_fg);
    }
}

#[cfg(all(test, feature = "system"))]
mod tests {
    use super::*;
    use crate::shell::Settings;
    use crate::system::ShellPort;

    #[test]
    fn runs_real_shell_commands() {
        let mut sys = ShellPort::demo("test", "gpu");
        let mut term = TerminalApp::new(&mut sys);
        let mut settings = Settings::default();
        let mut reqs = Vec::new();
        term.run("echo один | cat", &mut sys, &mut settings, &mut reqs);
        assert!(term.lines().any(|l| l.text == "один"));
        term.run("theme light", &mut sys, &mut settings, &mut reqs);
        assert_eq!(settings.mode, crate::tokens::ThemeMode::Light);
        term.run("open files", &mut sys, &mut settings, &mut reqs);
        assert!(matches!(reqs.last(), Some(Request::Open(AppKind::Files, _))));
    }

    #[test]
    fn wraps_unicode_and_exact_width_without_extra_history_rows() {
        let prompt = "путь $ ";
        let command = "ёж 🪐";
        let joined = format!("{prompt}{command}");
        let wrapped: Vec<_> = wrap_rows(prompt, command, 4).map(|bytes| &joined[bytes]).collect();
        assert_eq!(wrapped, ["путь", " $ ё", "ж 🪐"]);
        assert_eq!(wrap_rows("", "юя", 2).collect::<Vec<_>>(), [0..4]);
        assert_eq!(wrap_rows("", "", 2).collect::<Vec<_>>(), [0..0]);
    }

    fn output(text: &str) -> Line {
        Line { text: String::from(text), tone: Tone::Normal, cwd: String::new() }
    }

    #[test]
    fn scrollback_appends_reuses_and_clears_rows() {
        let mut scrollback = Scrollback::default();
        scrollback.push(output("12345678"));
        scrollback.reflow(4, 0.0, 16.0);
        assert_eq!(scrollback.rows.len(), 2);
        assert_eq!(scrollback.rows[1].bytes, 4..8);

        scrollback.reflow(4, 0.0, 16.0);
        assert_eq!(scrollback.rows.len(), 2);
        scrollback.push(output("🙂"));
        scrollback.reflow(4, 0.0, 16.0);
        assert_eq!(scrollback.rows.len(), 3);
        assert_eq!(scrollback.rows[2].line, 1);
        assert_eq!(scrollback.rows[2].bytes, 0..4);

        scrollback.clear();
        scrollback.push(output("новый"));
        scrollback.reflow(4, 0.0, 16.0);
        assert_eq!(scrollback.rows.len(), 2);
        assert_eq!(scrollback.rows[0].line, 0);
        assert_eq!(scrollback.rows[0].bytes, 0..8);
    }

    #[test]
    fn scrollback_keeps_anchor_on_resize_and_evicts_oldest_wrapped_line() {
        let mut scrollback = Scrollback::default();
        scrollback.push(output("abcdefgh"));
        scrollback.push(output("абвгдежз"));
        scrollback.reflow(2, 0.0, 16.0);
        let offset = scrollback.reflow(4, 5.0 * 16.0 + 3.0, 16.0);
        assert_eq!(offset, 2.0 * 16.0 + 3.0);
        assert_eq!(scrollback.rows[2].line, 1);
        assert_eq!(scrollback.rows[2].bytes, 0..8);

        for _ in 2..SCROLLBACK_LIMIT {
            scrollback.push(output(""));
        }
        assert_eq!(scrollback.push(output("new")), 2);
        assert_eq!(scrollback.lines.len(), SCROLLBACK_LIMIT);
        scrollback.reflow(4, 0.0, 16.0);
        assert_eq!(scrollback.rows.front().unwrap().line, 1);
        assert_eq!(scrollback.rows.back().unwrap().line, SCROLLBACK_LIMIT);
    }
}
