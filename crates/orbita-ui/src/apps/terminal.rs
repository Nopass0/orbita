//! Терминал (`ob-term`): настоящий shell Orbita OS в окне дизайн-системы.
//!
//! Команды выполняет [`SystemPort::exec`] —
//! тот же интерпретатор, что и в консоли ядра (пайпы, перенаправления,
//! переменные, `if/for/while`, `sh script.sh`, `pkg`, `ping`). Дополнительно
//! терминал понимает команды оболочки: `theme`, `wallpaper`, `layout`, `accent`,
//! `blur`, `glass`, `anim`, `fps`, `vsync`, `open <приложение>`, `notify <текст>`,
//! `exit`.

extern crate alloc;

mod canvas;
mod download;
mod columns;
mod completion;
pub(crate) mod design;
mod find;
mod history;
#[cfg(feature = "system")]
mod guide;
mod hosted;
mod worker_find;
mod program;
#[cfg(feature = "system")]
mod question;
mod search;
mod selection;
mod tabs;
#[cfg(all(test, feature = "system"))]
mod tests_ui;

use self::{
    history::History,
    search::{HistorySearch, SearchAction},
};

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::{AppCx, AppKind, Request};
use crate::geom::{Rect, Vec2};
use crate::gfx::Paint;
use crate::input::Key;
use crate::math;
use crate::shell::{Desktop, Notice, Status};
use crate::system::SystemPort;
use crate::tokens::text;
use crate::ui::{CursorKind, FloatExt, TextEdit};

/// Цвет строки вывода (ANSI-палитра дизайн-системы).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Обычный текст `term-fg`.
    Normal,
    /// A help topic or the header row of a table.
    Heading,
    /// Count of accent columns and alternate row shading.
    Fields(usize, bool),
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
    /// Полная строка локальной сессии с зафиксированным приглашением.
    /// Содержит длину префикса в байтах до начала команды.
    AccountPrompt(usize),
}

/// Строка буфера терминала.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// Текст. Для `AccountPrompt` включает имя на момент запуска команды.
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
    if l.contains("error")
        || l.contains("ошибка")
        || l.contains("fail")
        || l.contains("not found")
        || l.contains("unknown")
    {
        Tone::Error
    } else if l.contains("warn") || l.contains("внимание") {
        Tone::Warn
    } else if l.contains(" ok") || l.starts_with("ok") || l.contains("done") || l.contains("готово")
    {
        Tone::Ok
    } else {
        Tone::Normal
    }
}

const MAX_SCROLL_LINES: usize = 2000;

/// Graphical terminal window. Field and command access is forwarded to
/// its active session, preserving the single terminal interface.
pub struct TerminalApp {
    pub(super) panel: super::hosted::Panel<hosted::Action>,
    hosted: bool,
    sessions: Vec<Session>,
    active: usize,
    next_id: u64,
    header: bool,
    zoom: i16,
    first: usize,
    ctrl_latch: bool,
    actions: Vec<tabs::Action>,
}

impl core::ops::Deref for TerminalApp {
    type Target = Session;
    fn deref(&self) -> &Session {
        &self.sessions[self.active]
    }
}
impl core::ops::DerefMut for TerminalApp {
    fn deref_mut(&mut self) -> &mut Session {
        &mut self.sessions[self.active]
    }
}

/// Tab-local working directory, output, history, viewport and unsent draft.
pub struct Session {
    pub(super) remote: Option<super::workspace::Endpoint>,
    sdk_find: Option<worker_find::Find>,
    rows: Vec<(usize,usize,usize)>,
    killed: String,
    id: u64,
    columns: columns::Columns,
    #[cfg(feature = "system")]
    guide: Option<guide::Guide>,
    #[cfg(feature = "system")]
    viewport: usize,
    find: find::Find,
    last_input: f64,
    /// Буфер вывода.
    pub lines: Scrollback,
    /// Строка ввода.
    pub input: TextEdit,
    owner: Option<u64>,
    pub(crate) installing: Option<u8>,
    program: Option<program::Job>,
    #[cfg(feature = "system")]
    question: Option<question::Pending>,
    download: Option<download::Transfer>,
    history: History,
    search: Option<HistorySearch>,
    search_enter_held: bool,
    output_selection: Option<selection::OutputSelection>,
    dragging_input: bool,
    double_selected: bool,
    scroll: f32,
    follow: bool,
    cwd: String,
    principal: Option<String>,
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
        let session = Session::new(1, path, sys);
        Self {
            panel: hosted::mount(),
            hosted: false,
            sessions: alloc::vec![session],
            active: 0,
            next_id: 2,
            header: false,
            zoom: 0,
            first: 0,
            ctrl_latch: false,
            actions: Vec::new(),
        }
    }

    pub(super) fn hosted(path: Option<&str>, sys: &mut dyn SystemPort) -> Self {
        Self { hosted: true, ..Self::new_at(path, sys) }
    }

    pub(super) fn is_hosted(&self) -> bool { self.hosted }

    pub(crate) fn installing_session(&mut self) -> Option<&mut Session> {
        self.sessions.iter_mut().find(|s| s.installing.is_some())
    }
}

/// Logical output lines. A mutation invalidates wrapping and output search
/// for the next paint, including writes performed through the public API.
#[derive(Default, Debug)]
pub struct Scrollback(Vec<Line>, u64);
impl core::ops::Deref for Scrollback {
    type Target = Vec<Line>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl core::ops::DerefMut for Scrollback {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.1 = self.1.wrapping_add(1);
        &mut self.0
    }
}

impl Session {
    fn new(id: u64, path: Option<&str>, sys: &mut dyn SystemPort) -> Self {
        let info = sys.info();
        let mut lines = Vec::new();
        let mut push = |t: &str, tone: Tone| {
            lines.push(Line {
                text: String::from(t),
                tone,
                cwd: String::new(),
            })
        };
        push(&format!("{} — {}", info.os, info.machine), Tone::Dim);
        push("help  ·  Ctrl R  ·  Ctrl Shift F", Tone::Dim);
        let cwd = match path {
            Some(p) if p.starts_with('/') && sys.list_dir(p).is_ok() => String::from(p),
            Some(p) => {
                lines.push(Line {
                    text: format!("Каталог недоступен: {p}"),
                    tone: Tone::Error,
                    cwd: String::new(),
                });
                sys.cwd()
            }
            None => sys.cwd(),
        };
        Session {
            remote: None,
            sdk_find: None,
            rows: Vec::new(),
            killed: String::new(),
            id,
            columns: Default::default(),
            #[cfg(feature = "system")]
            guide: None,
            #[cfg(feature = "system")]
            viewport: 48,
            find: Default::default(),
            last_input: -1.,
            lines: Scrollback(lines, 1),
            input: TextEdit::default(),
            owner: None,
            installing: None,
            program: None,
            #[cfg(feature = "system")]
            question: None,
            download: None,
            history: History::default(),
            search: None,
            search_enter_held: false,
            output_selection: None,
            dragging_input: false,
            double_selected: false,
            scroll: 0.0,
            follow: true,
            principal: None,
            cwd,
        }
    }

    /// Absolute working directory of the current tab.
    pub fn directory(&self) -> &str {
        &self.cwd
    }

    /// Заголовок окна: `orbita — ~/путь`.
    pub fn title(&self) -> String {
        format!("{} — {}", self.principal.as_deref().unwrap_or("orbita"), short_path(&self.cwd))
    }

    pub(crate) fn sync_principal(&mut self, ui: &crate::ui::Ui) {
        let name = if ui.root_active() {
            Some("root")
        } else {
            ui.accounts.current().map(|user| user.name.as_str())
        };
        if self.principal.as_deref() != name {
            self.principal = name.map(String::from);
        }
    }

    fn record_prompt(&mut self, command: &str) {
        let command = private_prompt(command).unwrap_or(command);
        // Keep named prompts inline so copying, wrapping, selection and
        // historical searches preserve the role at the moment of submission.
        let (text, tone) = if let Some(login) = self.principal.as_deref() {
            let mut label = user_prompt(&self.cwd, login);
            let bytes = label.len();
            label.push_str(command);
            (label, Tone::AccountPrompt(bytes))
        } else {
            (String::from(command), Tone::Prompt)
        };
        self.lines.push(Line { text, tone, cwd: self.cwd.clone() });
    }

    /// Submits `line: &str`, executing via `cx_sys: &mut dyn SystemPort` or
    /// updating desktop `settings` and queuing desktop `requests`. Returns
    /// `()`; records a prompt line and trims the output on every exit path.
    pub fn run(
        &mut self,
        line: &str,
        cx_sys: &mut dyn SystemPort,
        settings: &mut crate::shell::Settings,
        requests: &mut Vec<Request>,
    ) {
        self.submit(line, cx_sys, settings, requests, None)
    }

    pub(crate) fn submit(
        &mut self,
        line: &str,
        cx_sys: &mut dyn SystemPort,
        settings: &mut crate::shell::Settings,
        requests: &mut Vec<Request>,
        icons: Option<&super::icon_pack::Icons>,
    ) {
        if self.awaiting_answer() { return; }
        let trimmed = line.trim();
        // Credentials are only accepted by the desktop's protected prompt.
        // Do not echo or retain accidental extra arguments in scrollback.
        // A download address can contain a signed query. Keep it out of
        // history, worker messages, notifications and the recorded prompt.
        let secure = private_prompt(trimmed).is_some();
        self.sdk_find = None;
        #[cfg(feature = "system")]
        { self.guide = None; }
        // Keep sensitive shell builtins on the protected local path.
        // The worker may only request execution of the submitted line.
        if !secure && let Some(endpoint) = &mut self.remote {
            self.search = None;
            self.search_enter_held = false;
            self.output_selection = None;
            self.follow = true;
            if endpoint.post(format!("execute\n{line}")) {
                self.history.submit(trimmed);
            } else {
                self.input.set(line);
                self.output("Команда слишком длинная или очередь занята", Tone::Error);
            }
            self.trim_scrollback();
            return;
        }
        self.record_prompt(line);
        if !secure {
            self.history.submit(trimmed);
        }
        self.search = None;
        self.search_enter_held = false;
        self.output_selection = None;
        self.follow = true;
        self.run_command(trimmed, cx_sys, settings, requests, icons);
        self.trim_scrollback();
    }

    /// Drops oldest logical output lines beyond the terminal's limit.
    /// Returns `()`; history and the editable prompt are unchanged.
    fn trim_scrollback(&mut self) {
        const CAP: usize = 1024 * 1024;
        let mut overflow = self.lines.len().saturating_sub(MAX_SCROLL_LINES);
        let mut left = CAP;
        for (i, line) in self.lines.iter().enumerate().skip(overflow).rev() {
            let size = line.text.len() + line.cwd.len();
            if size > left {
                overflow = i + 1;
                break;
            }
            left -= size;
        }
        if overflow > 0 && overflow == self.lines.len() {
            let line = self.lines.last_mut().unwrap();
            line.cwd.clear();
            line.tone = Tone::Normal;
            let mut at = line.text.len().saturating_sub(CAP - 3);
            while !line.text.is_char_boundary(at) {
                at += 1;
            }
            line.text.replace_range(..at, "…");
            overflow -= 1;
        }
        if overflow != 0 {
            self.lines.drain(..overflow);
            self.output_selection = None;
        }
    }

    /// Processes an already trimmed command through desktop commands or the
    /// interpreter. Returns `()` and appends any output to this terminal.
    fn run_command(
        &mut self,
        trimmed: &str,
        cx_sys: &mut dyn SystemPort,
        settings: &mut crate::shell::Settings,
        requests: &mut Vec<Request>,
        icons: Option<&super::icon_pack::Icons>,
    ) {
        if trimmed.is_empty() || self.program.is_some() || self.awaiting_answer() {
            return;
        }
        if trimmed.split_whitespace().next() == Some("speedtest") {
            self.start_measure(cx_sys, trimmed["speedtest".len()..].trim_start(), settings.language);
            return;
        }
        if trimmed.split_whitespace().next() == Some("download") {
            self.start_download(cx_sys, trimmed["download".len()..].trim_start(), settings.language);
            return;
        }
        #[cfg(feature = "system")]
        if self.guide_command(trimmed, settings.language) {
            return;
        }
        if self.begin_program(cx_sys, settings.language, trimmed) {
            return;
        }
        // Команды оболочки рабочего стола.
        let prefixed = trimmed.strip_prefix("ui ").map(str::trim_start);
        let setting = prefixed.unwrap_or(trimmed);
        if let Some(out) = Desktop::shell_command(settings, setting) {
            for l in out {
                self.lines.push(Line {
                    tone: Tone::Ok,
                    text: l,
                    cwd: String::new(),
                });
            }
            return;
        }
        // Both the interactive terminal and sh scripts accept the ui prefix
        // for settings. Never reinterpret arbitrary UI text as an app launch.
        let trimmed = prefixed.filter(|s| matches!(
            s.split_ascii_whitespace().next(), Some("center" | "developer" | "sensors" | "module")
        )).unwrap_or(trimmed);
        let mut parts = trimmed.splitn(2, ' ');
        let cmd = parts.next().unwrap_or("");
        let rest = parts.next().unwrap_or("").trim();
        match cmd {
            "history" => {
                for text in self.history.listing(rest).lines() {
                    self.output(text, Tone::Normal);
                }
            }
            "battery" | "sim" | "airplane" | "call" | "sensors" => {
                requests.push(Request::Devices(self.owner, trimmed.into()));
                return;
            }
            "module" if rest.split_ascii_whitespace().next() != Some("eval")
                && !rest.contains([';', '|', '&', '$', '>', '<', '\'', '"', '\\']) => {
                requests.push(Request::Module(self.owner,rest.into()));
                return;
            }
            "developer" => {
                requests.push(Request::Developer(self.owner,rest.into()));
                return;
            }
            "center" => {
                let page = match rest {
                    "notifications" | "" => Some(false),
                    "controls" => Some(true),
                    "close" => None,
                    _ => {
                        if matches!(rest.split_ascii_whitespace().next(), Some("edit" | "list" | "set" | "reset")) {
                            requests.push(Request::CenterLayout(self.owner, rest.into()));
                        } else {
                            self.command_result("center notifications|controls|close|edit|list|set|reset".into(), false);
                        }
                        return;
                    }
                };
                requests.push(Request::Center(page));
                return;
            }
            "display" => {
                requests.push(Request::Display(self.owner,rest.into()));
                return;
            }
            "play" => {
                if rest.is_empty() {
                    self.lines.push(Line {
                        text: "play <file.wav>|stop".into(),
                        tone: Tone::Error,
                        cwd: String::new(),
                    });
                    return;
                }
                let path = (rest != "stop").then(|| {
                    if rest.starts_with('/') {
                        String::from(rest)
                    } else {
                        crate::system::join_path(&self.cwd, rest)
                    }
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
                        text: String::from("error: неизвестное приложение (files, terminal, editor, monitor, settings, calculator, browser, video, photos, phone, packages, about)"),
                        tone: Tone::Error,
                        cwd: String::new(),
                    }),
                }
                return;
            }
            "scale" => {
                match rest {
                    "auto" => requests.push(Request::DisplayScale(0)),
                    "100" | "125" | "150" | "175" | "200" => {
                        requests.push(Request::DisplayScale(rest.parse().unwrap_or_default()))
                    }
                    _ => self.lines.push(Line {
                        text: "scale auto|100|125|150|175|200".into(),
                        tone: Tone::Dim,
                        cwd: String::new(),
                    }),
                }
                return;
            }
            // These documented resource commands belong to the runtime
            // (the /system/ui and /home/user/ui trees), not the independent
            // Interface skin commands using the reversed word order.
            "ui" if matches!(rest, "path shell" | "edit shell" | "reset shell") => {}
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
                    _ => self.lines.push(Line { text: "ui edit | ui reload | ui shell|settings|files|packages|calculator|editor|terminal|browser|video|photos|phone|monitor edit|reload|reset".into(), tone: Tone::Error, cwd: String::new() }),
                }
                return;
            }
            "icon" => {
                if let Some(spec) = rest.strip_prefix("file ") {
                    use super::FileKind;
                    if spec == "list" {
                        for &kind in FileKind::ALL {
                            self.lines.push(Line {
                                text: kind.key().into(),
                                tone: Tone::Normal,
                                cwd: String::new(),
                            });
                        }
                        return;
                    }
                    if let Some((name, path)) = spec.split_once(' ')
                        && let Some(kind) = FileKind::from_key(name)
                        && !path.trim().is_empty()
                    {
                        requests.push(Request::FileIcon(kind, path.trim().into()));
                        return;
                    }
                    self.lines.push(Line {
                        text: "icon file list | icon file <type> default|@name|/path".into(),
                        tone: Tone::Error,
                        cwd: String::new(),
                    });
                    return;
                }
                if let Some(path) = rest.strip_prefix("add ") {
                    requests.push(Request::InstallIcon(path.trim().into()));
                    return;
                }
                if let Some((key, icon)) = rest.strip_prefix("tag ").and_then(|r| r.split_once(' '))
                {
                    requests.push(Request::TagIcon(key.into(), icon.trim().into()));
                    return;
                }
                if rest == "list" {
                    let names = if let Some(icons) = icons {
                        icons.names()
                    } else {
                        let mut icons = super::icon_pack::Icons::default();
                        icons.load_library(cx_sys);
                        icons.names()
                    };
                    for name in &names {
                        self.lines.push(Line {
                            text: format!("@{name}"),
                            tone: Tone::Normal,
                            cwd: String::new(),
                        });
                    }
                    if names.is_empty() {
                        self.lines.push(Line {
                            text: "icon add /home/user/icon.png".into(),
                            tone: Tone::Dim,
                            cwd: String::new(),
                        });
                    }
                    return;
                }
                if let Some((name, path)) = rest.split_once(' ') {
                    if let Some(kind) = AppKind::from_key(name) {
                        requests.push(Request::Icon(kind, path.trim().into()));
                        return;
                    }
                }
                self.lines.push(Line { text: "icon add /home/user/file.png | icon list | icon <app> default|@name|/path | icon tag work star|@name | icon file list".into(), tone: Tone::Error, cwd: String::new() });
                return;
            }
            "locale" => {
                if matches!(rest, "" | "help") {
                    for command in [
                        "locale new de-DE   ·   locale edit de-DE",
                        "locale load de-DE  ·   locale use builtin",
                        "locale import /home/user/de-DE.orblang",
                    ] {
                        self.lines.push(Line {
                            text: command.into(),
                            tone: Tone::Dim,
                            cwd: String::new(),
                        });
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
                        self.lines.push(Line {
                            text: command.into(),
                            tone: Tone::Dim,
                            cwd: String::new(),
                        });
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
                let text = if rest.is_empty() {
                    "Тестовое уведомление"
                } else {
                    rest
                };
                requests.push(Request::Notify(Notice::new("Терминал", text, Status::Info)));
                return;
            }
            "edit" | "nano" | "vim" => {
                let path = if rest.starts_with('/') {
                    String::from(rest)
                } else {
                    crate::system::join_path(&self.cwd, rest)
                };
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
                    Err(error) => self.lines.push(Line {
                        text: error,
                        tone: Tone::Error,
                        cwd: String::new(),
                    }),
                }
                return;
            }
        }
        #[cfg(feature = "system")]
        {
            let input = orbita_shell::TerminalInput::Line(trimmed);
            self.terminal_turn(trimmed, cx_sys, settings, input);
        }
        #[cfg(not(feature = "system"))]
        {
            let out = cx_sys.exec_session(&mut self.cwd, trimmed, settings);
            self.finish_command(trimmed, cx_sys, out);
        }
    }

    fn awaiting_answer(&self) -> bool {
        #[cfg(feature = "system")]
        { self.question.is_some() }
        #[cfg(not(feature = "system"))]
        { false }
    }

    fn finish_command(&mut self, _line: &str, _sys: &mut dyn SystemPort, out: crate::system::ExecOutput) {
        if out.clear {
            self.lines.clear();
        }
        #[cfg(feature = "system")]
        if out.status == 0 && self.table_output(_line, &out.lines) {
            #[cfg(feature = "terminal-result")]
            _sys.terminal_result(out.status);
            return;
        }
        for l in out.lines {
            let tone = classify(&l);
            self.lines.push(Line {
                text: l,
                tone,
                cwd: String::new(),
            });
        }
        if out.status != 0 && !out.clear {
            self.lines.push(Line {
                text: format!("exit {}", out.status),
                tone: Tone::Dim,
                cwd: String::new(),
            });
        }
        #[cfg(feature = "terminal-result")]
        _sys.terminal_result(out.status);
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
                    self.record_prompt(&text);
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

    pub(crate) fn install_result(&mut self, text: String, success: bool) {
        self.installing = None;
        self.command_result(text,success);
    }

    pub(crate) fn command_result(&mut self,text:String, success:bool) {
        self.lines.push(Line {
            text,
            tone: if success { Tone::Ok } else { Tone::Error },
            cwd: String::new(),
        });
        self.trim_scrollback();
        self.follow = true;
    }
}

// Only the command word is recorded for protected local commands.
// This also covers a signed URL passed directly to the shell downloader.
fn private_prompt(line: &str) -> Option<&str> {
    let mut words = line.split_whitespace();
    match words.next()? {
        word @ ("account" | "su" | "passwd" | "download" | "speedtest") => Some(word),
        "fetch" if matches!(words.next(), Some("measure" | "start")) => Some("fetch"),
        _ => None,
    }
}

/// Приглашение `orbita@node:~/путь $ `.
fn prompt(cwd: &str) -> String {
    user_prompt(cwd, "orbita")
}

fn user_prompt(cwd: &str, login: &str) -> String {
    let mark = if login == "root" { '#' } else { '$' };
    format!("{login}@node:{} {mark} ", short_path(cwd))
}

/// Count the displayed prefix without allocating a string for every offscreen line.
fn prompt_len(cwd: &str) -> usize {
    let path_len = cwd.strip_prefix("/home/user")
        .filter(|rest| rest.is_empty() || rest.starts_with('/')).map_or_else(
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
    if let Some(rest) = p
        .strip_prefix("/home/user")
        .filter(|rest| rest.is_empty() || rest.starts_with('/'))
    {
        format!("~{rest}")
    } else {
        String::from(p)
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
        let mut d = crate::Desktop::new(alloc::boxed::Box::new(ShellPort::demo("test", "test")));
        d.open(AppKind::Terminal, None);
        let App::Terminal(term) = &mut d.windows[0].app else {
            panic!()
        };
        for _ in 0..45 {
            term.run("echo scroll", &mut *d.sys, &mut d.settings, &mut Vec::new());
        }
        let mut input = FrameInput {
            width: 1024,
            height: 768,
            scale: 1.,
            mouse: Some(Vec2::new(512., 384.)),
            ..Default::default()
        };
        for time in [1., 2., 3.] {
            input.time = time;
            d.frame(&input);
        }
        let App::Terminal(term) = &d.windows[0].app else {
            panic!()
        };
        let bottom = term.scroll;
        input.time = 4.;
        input.wheel.y = -48.;
        d.frame(&input);
        let App::Terminal(term) = &d.windows[0].app else {
            panic!()
        };
        assert_eq!(term.scroll, bottom - 48.);
        assert!(!term.follow);
    }

    #[test]
    fn same_frame_text_and_enter_submit_the_complete_command() {
        let mut term = TerminalApp::new(&mut ShellPort::demo("test", "test"));
        term.input.set("echo ");
        let mut clip = crate::clipboard::Clipboard::default();
        let frame = crate::input::FrameInput {
            text: "done".into(),
            keys: alloc::vec![crate::input::KeyEvent {
                key: Key::Enter,
                down: true,
                mods: Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(
            term.edit_frame(&frame, &mut clip).as_deref(),
            Some("echo done")
        );
        assert_eq!(term.input.text, "");
    }

    /// Constructs a frame with typed text and an optional pressed key.
    fn frame(text: &str, key: Option<(Key, bool)>) -> crate::input::FrameInput {
        crate::input::FrameInput {
            text: text.into(),
            keys: key
                .into_iter()
                .map(|(key, ctrl)| crate::input::KeyEvent {
                    key,
                    down: true,
                    mods: crate::input::Modifiers {
                        ctrl,
                        ..Default::default()
                    },
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn reverse_search_can_recall_an_older_command_without_submitting_it() {
        let mut sys = ShellPort::demo("test", "test");
        let mut term = TerminalApp::new(&mut sys);
        let mut clip = crate::clipboard::Clipboard::default();
        term.history
            .submit("echo поиск > /home/user/accidental.txt");
        term.history.submit("echo поиск newer");
        term.input.set("draft");
        let start = frame("", Some((Key::Char('r'), true)));
        assert!(term.search_frame(&start, &mut clip));
        term.search_frame(&frame("поиск", None), &mut clip);
        assert_eq!(
            term.search.as_ref().unwrap().display(&term.history).1,
            Some("echo поиск newer")
        );
        term.search_frame(&start, &mut clip);
        term.search_frame(&start, &mut clip); // oldest stays selected
        assert!(term.search_frame(&frame("", Some((Key::Enter, false))), &mut clip));
        assert!(term.search.is_none());
        assert_eq!(term.input.text, "echo поиск > /home/user/accidental.txt");
        assert!(sys.read_file("/home/user/accidental.txt").is_err());
        let press = frame("", Some((Key::Enter, false)));
        assert_eq!(
            term.edit_frame(&press, &mut clip),
            None,
            "auto-repeat must not submit"
        );
        let mut release = press.clone();
        release.keys[0].down = false;
        assert_eq!(term.edit_frame(&release, &mut clip), None);
        assert_eq!(
            term.edit_frame(&frame("", Some((Key::Enter, false))), &mut clip)
                .as_deref(),
            Some("echo поиск > /home/user/accidental.txt")
        );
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
        assert_eq!(
            term.edit_frame(&f, &mut clip).as_deref(),
            Some("echo newer")
        );
    }

    #[test]
    fn no_match_does_not_submit_and_escape_preserves_exact_draft() {
        let mut term = TerminalApp::new(&mut ShellPort::demo("test", "test"));
        let mut clip = crate::clipboard::Clipboard::default();
        let draft = TextEdit {
            text: "эхо проба".into(),
            cursor: 2,
            anchor: 1,
        };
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
        assert_eq!(
            term.search.as_ref().unwrap().display(&term.history).0.text,
            "ё"
        );
    }

    #[test]
    fn nested_terminal_runs_relative_script_and_keeps_window_directory() {
        const NESTED: &str = "/home/user/!workflow/nested space";
        let mut sys = ShellPort::demo("test", "gpu");
        sys.mkdir(NESTED).unwrap();
        sys.write_file(&format!("{NESTED}/a.txt"), b"xorbita-workflow\n")
            .unwrap();
        sys.write_file(
            &format!("{NESTED}/run.sh"),
            include_bytes!("../../../orbita-build/examples/fixtures/gui-workflow.sh"),
        )
        .unwrap();
        let original = sys.cwd();
        let mut first = TerminalApp::new_at(Some(NESTED), &mut sys);
        let mut second = TerminalApp::new(&mut sys);
        let mut settings = Settings::default();
        let mut reqs = Vec::new();
        first.run("sh run.sh", &mut sys, &mut settings, &mut reqs);
        for (file, expected) in [
            ("proof.txt", NESTED),
            ("loop.txt", "beta"),
            ("copy.txt", "xorbita-workflow\n"),
        ] {
            assert_eq!(
                sys.read_file(&format!("{NESTED}/{file}"))
                    .unwrap_or_else(|e| panic!("{file}: {e}: {:?}", first.lines)),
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
        assert!(matches!(
            reqs.last(),
            Some(Request::Open(AppKind::Calculator, _))
        ));
        assert!(term.lines.last().unwrap().text.contains("открыто"));
    }

    #[test]
    fn file_icons_accept_only_the_listed_keys_and_keep_spaces_in_names() {
        use crate::apps::FileKind;
        let mut sys = ShellPort::demo("test", "gpu");
        let mut term = TerminalApp::new(&mut sys);
        let mut settings = Settings::default();
        let mut requests = Vec::new();
        for input in ["icon file list", "icon file ../../folder default", "icon file folder",
                      "icon file folder @Sea glass", "icon file pdf default"] {
            term.run(input, &mut sys, &mut settings, &mut requests);
        }
        assert!(term.lines.iter().any(|line| line.text == "wasm"));
        assert_eq!(requests, [
            Request::FileIcon(FileKind::Folder, "@Sea glass".into()),
            Request::FileIcon(FileKind::Pdf, "default".into()),
        ]);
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
            ("center", Request::Center(Some(false))),
            ("center controls", Request::Center(Some(true))),
            ("center notifications", Request::Center(Some(false))),
            ("center close", Request::Center(None)),
            ("ui center notifications", Request::Center(Some(false))),
            ("ui center edit notices", Request::CenterLayout(None,"edit notices".into())),
            ("center set buttons lock", Request::CenterLayout(None,"set buttons lock".into())),
            ("module watch thermo -20", Request::Module(None,"watch thermo -20".into())),
            ("developer settings", Request::Developer(None,"settings".into())),
            ("ui developer status", Request::Developer(None,"status".into())) ,
            ("ui edit", Request::ViewDesign { edit: true }),
            ("ui reload", Request::ViewDesign { edit: false }),
            ("ui shell edit", Request::ShellDesign(Edit)),
            ("ui shell reload", Request::ShellDesign(Reload)),
            ("ui shell reset", Request::ShellDesign(Reset)),
            ("ui settings edit", Request::SettingsDesign(Edit)),
            ("ui settings reload", Request::SettingsDesign(Reload)),
            ("ui settings reset", Request::SettingsDesign(Reset)),
            ("ui files edit", Request::AppDesign(AppKind::Files, Edit)),
            (
                "ui files reload",
                Request::AppDesign(AppKind::Files, Reload),
            ),
            ("ui files reset", Request::AppDesign(AppKind::Files, Reset)),
            (
                "ui calculator edit",
                Request::AppDesign(AppKind::Calculator, Edit),
            ),
        ] {
            term.run(cmd, &mut sys, &mut settings, &mut requests);
            assert_eq!(requests, [request], "{cmd}");
            requests.clear();
        }
        term.run("ui accent hue 56 87", &mut sys, &mut settings, &mut requests);
        assert_eq!(settings.accent, crate::tokens::AccentChoice::Spectrum {hue:56,saturation:87});
        for cmd in [
            "ui reset",
            "ui shell edit extra",
            "ui settings exec",
            "ui files /tmp",
            "ui files edit extra",
            "ui ../files edit",
        ] {
            term.run(cmd, &mut sys, &mut settings, &mut requests);
            assert!(requests.is_empty());
        }
    }

    #[test]
    fn desktop_design_resource_commands_reach_the_real_shell_runtime() {
        let mut sys = ShellPort::demo("test", "gpu");
        let mut term = TerminalApp::new(&mut sys);
        let mut settings = Settings::default();
        let mut requests = Vec::new();
        const STOCK: &str = "/system/ui/shell";
        const USER: &str = "/home/user/ui/shell";
        sys.mkdir(STOCK).unwrap();
        sys.write_file(&format!("{STOCK}/layout.html"), b"<main>stock</main>").unwrap();
        sys.write_file(&format!("{STOCK}/style.css"), b"#panel { display: flex; }").unwrap();

        term.run("ui path shell", &mut sys, &mut settings, &mut requests);
        assert!(term.lines.iter().any(|line| line.text == STOCK));
        assert!(term.lines.iter().any(|line| line.text == USER));
        term.run("ui edit shell", &mut sys, &mut settings, &mut requests);
        assert_eq!(sys.read_file(&format!("{USER}/.source")).unwrap(), b"user");
        assert_eq!(sys.read_file(&format!("{USER}/style.css")).unwrap(), b"#panel { display: flex; }");
        sys.write_file(&format!("{USER}/style.css"), b"#panel { display: none; }").unwrap();
        term.run("ui reset shell", &mut sys, &mut settings, &mut requests);
        assert_eq!(sys.read_file(&format!("{USER}/.source")).unwrap(), b"system");
        assert_eq!(sys.read_file(&format!("{USER}/style.css")).unwrap(), b"#panel { display: none; }");
        assert_eq!(sys.read_file(&format!("{STOCK}/style.css")).unwrap(), b"#panel { display: flex; }");
        assert!(requests.is_empty());
    }

    #[test]
    fn layout_help_stays_local_and_import_keeps_spaces_in_path() {
        let mut sys = ShellPort::demo("test", "gpu");
        let mut term = TerminalApp::new(&mut sys);
        let mut settings = Settings::default();
        let mut requests = Vec::new();
        term.run("layout help", &mut sys, &mut settings, &mut requests);
        assert!(requests.is_empty());
        assert!(
            term.lines
                .iter()
                .any(|l| l.text.contains("layout new <id>"))
        );
        term.run(
            "layout import /home/user/my keys.orblayout",
            &mut sys,
            &mut settings,
            &mut requests,
        );
        assert_eq!(
            requests,
            [Request::Layout(
                "import /home/user/my keys.orblayout".into()
            )]
        );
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
        assert!(matches!(
            reqs.last(),
            Some(Request::Open(AppKind::Files, _))
        ));
    }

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
        let mut term = TerminalApp::hosted(None, &mut sys);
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
    fn find_handles_held_enter_without_submitting_and_restores_the_draft_and_scroll() {
        let mut term = TerminalApp::hosted(None, &mut crate::system::NullSystem);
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
        let mut term = TerminalApp::hosted(None, &mut crate::system::NullSystem);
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
        let mut t = TerminalApp::hosted(None, &mut sys);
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
        assert!(!t.remote.as_ref().unwrap().has_work());
    }
}
