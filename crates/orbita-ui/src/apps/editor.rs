//! Вкладки редактора с независимыми текстом, выделением, прокруткой и сохранением.

use alloc::{format, string::String, vec, vec::Vec};
use core::ops::{Deref, DerefMut};
use orbita_abi::appearance::Language;

use super::{AppCx, Request};
use crate::geom::Rect;
use crate::input::Key;
use crate::shell::{Notice, Status};
use crate::system::{SystemPort, join_path, parent_path};
use crate::ui::TextEdit;

mod canvas;
pub(crate) mod design;
mod document;
mod find;
mod flow;
mod history;
mod hosted;
mod markdown;
mod menus;
mod remote;
mod search;
pub(super) mod syntax;
mod view;
use document::{Newline, normalize_newlines};

const DOCUMENTS: &str = "/home/user/Документы";

/// Состояние одной вкладки. Позиции в тексте считаются в символах Unicode.
pub struct Document {
    // A process-bound editor owns precisely this tab. Ordinary tabs never
    // have a channel, even when opened while an SDK editor is active.
    pub(in crate::apps) remote: Option<super::workspace::Endpoint>,
    transfer: remote::Transfer,
    /// Путь файла, если он уже задан.
    pub path: Option<String>,
    /// Строки текста без разделителей.
    pub lines: Vec<String>,
    /// Курсор (строка, столбец).
    pub cur: (usize, usize),
    anchor: Option<(usize, usize)>,
    newline: Newline,
    bom: bool,
    original: Option<(usize, u32)>,
    flow: flow::Flow,
    reader: markdown::Reader,
    generation: u64,
    goal: Option<((usize, usize), usize)>,
    read_only: bool,
    dirty: bool,
    scroll: f32,
    reveal_cursor: bool,
    first_column: usize,
    message: Option<String>,
    number: u64,
    history: history::History,
    pending_creation: bool,
}

impl Document {
    fn new(path: Option<&str>, number: u64, sys: &mut dyn SystemPort) -> Self {
        let mut message = None;
        let mut read_only = false;
        let mut pending_creation = false;
        let text = match path {
            Some(p) => match sys.read_file(p) {
                Ok(bytes) => match String::from_utf8(bytes) {
                    Ok(text) if !text.contains('\0') => text,
                    _ => {
                        read_only = true;
                        String::new()
                    }
                },
                Err(e) => {
                    // `edit name` can create a new file. Failure to read an
                    // existing entry must never turn it into an empty draft.
                    pending_creation = available(sys, p).unwrap_or(false);
                    if !pending_creation {
                        message = Some(e);
                        read_only = true;
                    }
                    String::new()
                }
            },
            None => String::new(),
        };
        let original = (path.is_some() && !read_only && !pending_creation)
            .then(|| (text.len(), crate::gfx::bitmap::crc32(text.as_bytes())));
        let bom = text.starts_with('\u{feff}');
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let newline = Newline::detect(text);
        let lines: Vec<String> = normalize_newlines(text)
            .split('\n')
            .map(String::from)
            .collect();
        let flow = flow::Flow::new(&lines);
        Self {
            remote: None,
            transfer: Default::default(),
            path: path.map(String::from),
            lines,
            cur: (0, 0),
            anchor: None,
            newline,
            bom,
            original,
            reader: markdown::Reader::new(
                path,
                !pending_creation && !read_only && !text.trim().is_empty(),
            ),
            flow,
            generation: 0,
            goal: None,
            read_only,
            dirty: false,
            scroll: 0.0,
            reveal_cursor: false,
            first_column: 0,
            message,
            number,
            pending_creation,
            history: history::History::default(),
        }
    }

    fn name(&self, language: Language) -> String {
        match self.path.as_deref().and_then(|p| p.rsplit('/').next()) {
            Some(name) => String::from(name),
            None => format!("{} {}", language.text("Без имени", "Untitled"), self.number),
        }
    }
}

// SystemPort directory listings exclude hidden entries. Never infer that a
// dotfile is absent from its omission in such a listing.
fn available(sys: &mut dyn SystemPort, path: &str) -> Result<bool, String> {
    let name = path.rsplit('/').next().unwrap_or_default();
    Ok(!name.is_empty()
        && !name.starts_with('.')
        && !sys
            .list_dir(&parent_path(path))?
            .iter()
            .any(|e| e.name == name))
}

enum Prompt {
    Path { save_as: bool, edit: TextEdit },
    Close { window: bool },
}

/// Состояние окна. Поля и методы документа относятся к активной вкладке.
pub struct EditorApp {
    pub(super) panel: super::hosted::Panel<hosted::Action>,
    hosted: bool,
    close_after_ack: bool,
    tabs: Vec<Document>,
    active: usize,
    next_number: u64,
    prompt: Option<Prompt>,
    search: search::Search,
    header: bool,
    prefs: design::Preferences,
    page_rows: usize,
    menu: Vec<&'static str>,
    word_down: bool,
}

impl Deref for EditorApp {
    type Target = Document;
    fn deref(&self) -> &Document {
        &self.tabs[self.active]
    }
}

impl DerefMut for EditorApp {
    fn deref_mut(&mut self) -> &mut Document {
        &mut self.tabs[self.active]
    }
}

impl EditorApp {
    /// Открывает файл или пустой документ в первом окне.
    pub fn new(path: Option<&str>, sys: &mut dyn SystemPort) -> Self {
        Self {
            panel: hosted::mount(path),
            hosted: false,
            close_after_ack: false,
            tabs: vec![Document::new(path, 1, sys)],
            active: 0,
            next_number: 2,
            prompt: None,
            search: Default::default(),
            header: false,
            prefs: Default::default(),
            page_rows: 16,
            menu: Vec::new(),
            word_down: false,
        }
    }

    /// Открывает вкладку без потери несохранённых правок. Возвращает false,
    /// пока пользователь отвечает на вопрос или вводит путь.
    pub(crate) fn open_tab(&mut self, path: Option<&str>, sys: &mut dyn SystemPort) -> bool {
        if self.hosted || self.prompt.is_some() {
            return false;
        }
        if path.is_some()
            && let Some(index) = self.tabs.iter().position(|tab| tab.path.as_deref() == path)
        {
            self.active = index;
            return true;
        }
        self.active = self.tabs.len();
        self.tabs.push(Document::new(path, self.next_number, sys));
        self.next_number += 1;
        true
    }

    fn cycle(&mut self, reverse: bool) {
        self.active =
            (self.active + if reverse { self.tabs.len() - 1 } else { 1 }) % self.tabs.len();
    }

    /// Подтверждение закрытия всего окна относится к каждому изменённому
    /// документу отдельно, включая фоновые вкладки.
    pub(crate) fn request_window_close(&mut self) -> bool {
        if !self.dirty {
            let Some(index) = self.tabs.iter().position(|tab| tab.dirty) else {
                return true;
            };
            self.active = index;
        }
        self.prompt = Some(Prompt::Close { window: true });
        false
    }

    fn close_tab(&mut self, index: usize, cx: &mut AppCx) {
        if self.tabs[index].dirty {
            self.active = index;
            self.prompt = Some(Prompt::Close { window: false });
        } else if self.tabs.len() == 1 {
            cx.requests.push(Request::CloseSelf);
        } else {
            self.tabs.remove(index);
            if index < self.active || self.active == self.tabs.len() {
                self.active -= 1;
            }
        }
    }

    fn confirm_close(&mut self, cx: &mut AppCx, discard: bool) {
        let Some(Prompt::Close { window }) = self.prompt else {
            return;
        };
        if !discard && !self.save(cx, None) {
            return;
        }
        self.prompt = None;
        self.dirty = false;
        if !window || discard {
            let last = self.tabs.len() == 1;
            self.close_tab(self.active, cx);
            if !window || last {
                return;
            }
        }
        if self.request_window_close() {
            cx.requests.push(Request::CloseSelf);
        }
    }

    /// Заголовок окна с именем активного документа и признаком изменений.
    pub fn title(&self) -> String {
        self.title_in(Language::Russian)
    }

    /// Локализует заголовок без изменения имени файла.
    pub fn title_in(&self, language: Language) -> String {
        format!(
            "{}{} — {}",
            self.name(language),
            if self.dirty { " •" } else { "" },
            language.text("Редактор", "Editor")
        )
    }

    fn begin_path(&mut self, save_as: bool) {
        let name = if save_as {
            self.path
                .as_deref()
                .and_then(|p| p.rsplit('/').next())
                .unwrap_or("")
        } else {
            ""
        };
        let mut edit = TextEdit::new(name);
        edit.anchor = 0;
        self.prompt = Some(Prompt::Path { save_as, edit });
    }

    fn directory(&self) -> String {
        self.path
            .as_deref()
            .map(parent_path)
            .unwrap_or_else(|| String::from(DOCUMENTS))
    }

    fn submit_path(&mut self, cx: &mut AppCx) {
        let Some(Prompt::Path { edit, save_as }) = &self.prompt else {
            return;
        };
        let language = cx.settings.language;
        let value = edit.text.as_str();
        if value.chars().any(char::is_control)
            || value.trim().is_empty()
            || value
                .strip_prefix('/')
                .unwrap_or(value)
                .split('/')
                .any(|s| matches!(s, "" | "." | ".."))
        {
            self.message = Some(String::from(
                language.text("Проверьте путь к файлу", "Check the file path"),
            ));
            return;
        }
        let path = if value.starts_with('/') {
            String::from(value)
        } else {
            join_path(&self.directory(), value)
        };
        if *save_as {
            if self.save(cx, Some(path)) {
                self.prompt = None;
            }
        } else {
            self.prompt = None;
            self.open_tab(Some(&path), cx.sys);
        }
    }

    fn save(&mut self, cx: &mut AppCx, new_path: Option<String>) -> bool {
        let lang = cx.settings.language;
        if self.remote.is_some() {
            // Remote documents must never fall through to local writes.
            if !self.read_only && !self.transfer.loading && new_path.is_none() {
                self.close_after_ack = matches!(self.prompt, Some(Prompt::Close { .. }));
                self.send_snapshot();
            }
            return false;
        }
        let result = if self.read_only {
            Err(String::from(
                lang.text("Файл доступен только для чтения", "Read-only file"),
            ))
        } else if let Some(path) = new_path.filter(|p| Some(p) != self.path.as_ref()) {
            if self.tabs.iter().any(|tab| tab.path.as_ref() == Some(&path)) {
                Err(String::from(
                    lang.text("Файл уже открыт", "File already open"),
                ))
            } else {
                available(cx.sys, &path).and_then(|free| {
                    if !free {
                        return Err(String::from(
                            lang.text("Выберите другое имя", "Choose another name"),
                        ));
                    }
                    self.write_to(cx.sys, path)
                })
            }
        } else {
            self.save_document(cx.sys)
        };
        match result {
            Ok(()) => {
                self.message = None;
                let path = self.path.as_deref().unwrap_or_default();
                cx.notify(
                    Notice::new(
                        lang.text("Файл сохранён", "File saved"),
                        path,
                        Status::Success,
                    )
                    .with_file(path)
                    .refreshable(),
                );
                cx.requests.push(super::Request::Saved(path.into()));
                true
            }
            Err(e) => {
                cx.notify(Notice::new(
                    lang.text("Не удалось сохранить", "Could not save"),
                    &e,
                    Status::Danger,
                ));
                self.message = Some(e);
                false
            }
        }
    }

    fn keyboard(&mut self, cx: &mut AppCx) {
        if !cx.focused || cx.ui.keys_taken || cx.ui.popup.is_some() {
            return;
        }
        if self.markdown()
            && cx
                .ui
                .input
                .keys
                .iter()
                .any(|k| k.down && k.mods.ctrl && !k.mods.alt && k.key == Key::Char('m'))
        {
            cx.ui.keys_taken = true;
            self.switch_reader(cx, !self.reading());
            return;
        }
        let reading = self.reading();
        let find = self.search.mode.is_some() && self.find_focused(cx);
        let shortcuts = cx.ui.input.keys.iter().any(|k| {
            k.down
                && (matches!(k.key, Key::F(3) | Key::Escape)
                    || k.mods.ctrl
                        && matches!(
                            k.key,
                            Key::Char(
                                's' | 'o'
                                    | 'n'
                                    | 't'
                                    | 'w'
                                    | 'f'
                                    | 'g'
                                    | 'h'
                                    | '='
                                    | '+'
                                    | '-'
                                    | '0'
                            ) | Key::Tab
                        ))
        });
        if find && !shortcuts {
            return;
        }
        cx.ui.keys_taken = true;
        let mut command = None;
        for k in cx.ui.input.keys.iter().filter(|k| k.down) {
            if k.mods.alt {
                if !k.mods.ctrl && k.key == Key::Char('z') {
                    command = Some(*k);
                }
                continue;
            }
            if (k.mods.ctrl && k.key == Key::Enter && self.module_name().is_some())
                || (k.mods.ctrl && k.key == Key::Char('e'))
                || (k.mods.ctrl
                    && matches!(
                        k.key,
                        Key::Char(
                            's' | 'n' | 't' | 'o' | 'w' | 'f' | 'g' | 'h' | '=' | '+' | '-' | '0'
                        ) | Key::Tab
                    ))
                || matches!(k.key, Key::F(3) | Key::Escape)
            {
                command = Some(*k);
                break;
            }
            if reading {
                self.reader.key(k.key);
                continue;
            }
            match k.key {
                Key::Char('a') if k.mods.ctrl => {
                    let last = self.lines.len() - 1;
                    self.anchor = Some((0, 0));
                    self.cur = (last, self.line_len(last));
                }
                Key::Char('z') if k.mods.ctrl && !k.mods.shift => self.undo(),
                Key::Char('y' | 'z') if k.mods.ctrl => self.redo(),
                Key::Char('v') if k.mods.ctrl => self.insert(cx.ui.clipboard.text()),
                Key::Char('c' | 'x') if k.mods.ctrl => {
                    if self
                        .copy_selection(&mut cx.ui.clipboard, k.key == Key::Char('x'))
                        .is_err()
                    {
                        self.message = Some(String::from(
                            cx.settings
                                .language
                                .text("Выделение больше 64 КиБ", "Selection exceeds 64 KiB"),
                        ));
                    }
                }
                Key::Enter => self.insert("\n"),
                Key::Tab => self.insert("    "),
                Key::Backspace => self.erase(true),
                Key::Delete => self.erase(false),
                Key::Left
                | Key::Right
                | Key::Up
                | Key::Down
                | Key::Home
                | Key::End
                | Key::PageUp
                | Key::PageDown => {
                    let page = self.page_rows;
                    self.navigate_view(k.key, k.mods.shift, k.mods.ctrl, page);
                }
                _ => continue,
            }
            self.reveal_cursor = true;
        }
        // Text already went through the platform's modifier filtering. Keep
        // letters delivered alongside Ctrl+S / Ctrl+W in the source document.
        if !reading && !find && !cx.ui.input.text.is_empty() {
            let typed: String = cx
                .ui
                .input
                .text
                .chars()
                .filter(|c| !c.is_control())
                .collect();
            self.insert(&typed);
            self.reveal_cursor = true;
        }
        if let Some(k) = command {
            match k.key {
                Key::Enter if k.mods.ctrl => self.command(
                    cx,
                    if k.mods.shift {
                        "module-watch"
                    } else {
                        "module-reload"
                    },
                ),
                Key::Escape if self.search.mode.is_some() => self.end_find(cx),
                Key::F(3) if !reading && !self.search.field.text.is_empty() => {
                    self.search
                        .step(&mut self.tabs[self.active], k.mods.shift, false)
                }
                Key::Char('f') | Key::F(3) => self.command(cx, "find"),
                Key::Char('e') => self.command(cx, "share-text"),
                Key::Char('g') => self.command(cx, "line"),
                Key::Char('h') => self.command(cx, "replace"),
                Key::Char('=' | '+') => self.command(cx, "larger"),
                Key::Char('-') => self.command(cx, "smaller"),
                Key::Char('0') => self.command(cx, "reset"),
                Key::Char('z') if k.mods.alt => self.command(cx, "wrap"),
                Key::Char('s') if !k.mods.shift => {
                    if !reading || self.dirty {
                        self.save(cx, None);
                    }
                }
                Key::Char('s' | 'o') => self.begin_path(k.key == Key::Char('s')),
                Key::Char('t' | 'n') => {
                    self.open_tab(None, cx.sys);
                }
                Key::Char('w') => self.close_tab(self.active, cx),
                Key::Tab => self.cycle(k.mods.shift),
                _ => {}
            }
        }
    }

    /// Рисует редактор и обрабатывает ввод активной вкладки.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        if self.hosted {
            self.draw_hosted(cx, body);
            return;
        }
        if let Some(row) = cx.ui.take_popup_result(cx.id("editor-menu"))
            && let Some(&action) = self.menu.get(row)
            && self.prompt.is_none()
            && cx.focused
        {
            self.command(cx, action);
        }
        if self.prompt.is_none() {
            self.keyboard(cx);
        }
        let layout = self.layout(cx.ui, body);
        if let Some(tabs) = layout.tabs {
            self.tab_strip(cx, tabs);
        }
        if self.prompt.is_some() {
            self.prompt_ui(cx, layout.toolbar.inset_xy(10., 0.));
        } else {
            if layout.toolbar.h > 0. {
                if self.markdown() {
                    self.markdown_toolbar(cx, layout.toolbar);
                } else {
                    self.toolbar(cx, layout.toolbar);
                }
            }
            if let Some(find) = layout.find {
                self.find_ui(cx, find);
            }
        }
        if !self.reading() || !self.markdown_page(cx, layout.area) {
            self.canvas(cx, layout.area);
        }
        if let Some(status) = layout.status {
            self.status(cx, status);
        }
    }
}

#[cfg(test)]
mod tests;
