//! Editor actions. Menus are assembled only on demand, using the same
//! registered identities in wide, narrow and context layouts.
use super::{AppCx, EditorApp, Request, search::Mode};
use crate::{
    apps::{AppKind, ShellDesign},
    geom::Vec2,
    icons::Icon,
    ui::MenuItem,
};
use alloc::{format, string::String, vec::Vec};
use orbita_abi::shell_actions as sdk;

impl EditorApp {
    pub(super) fn command(&mut self, cx: &mut AppCx, key: &str) {
        if self.reading()
            && matches!(
                key,
                "undo" | "redo" | "cut" | "paste" | "select" | "find" | "replace" | "line"
            )
        {
            self.switch_reader(cx, false);
        }
        let view = self.appearance(cx.ui);
        let lang = cx.settings.language;
        match key {
            "module-watch" | "module-reload" | "module-stop" | "module-unwatch" => {
                let Some(name) = self.module_name().map(String::from) else {
                    return;
                };
                let verb = key.trim_start_matches("module-");
                if matches!(verb, "watch" | "reload") {
                    // Never run the saved copy if an edited buffer failed to save.
                    if !self.current_module_source(cx) {
                        return;
                    }
                    if self.dirty && !self.save(cx, None) {
                        return;
                    }
                }
                cx.requests
                    .push(Request::Module(None, format!("{verb} {name}")));
            }
            "new" => {
                self.open_tab(None, cx.sys);
            }
            "open" | "save-as" => self.begin_path(key == "save-as"),
            "save" => {
                self.save(cx, None);
            }
            "close" => self.close_tab(self.active, cx),
            "undo" => self.undo(),
            "redo" => self.redo(),
            "share-text" if cx.focused => {
                if let Some(text) = self
                    .selected_text(512)
                    .ok()
                    .and_then(crate::apps::SharedText::new)
                {
                    cx.requests.push(Request::ShareText(text));
                } else {
                    self.message = Some(String::from(lang.text(
                        "Выберите одну непустую строку до 256 символов",
                        "Select one nonempty line up to 256 characters",
                    )));
                }
            }
            "copy" | "cut" => {
                if self
                    .copy_selection(&mut cx.ui.clipboard, key == "cut")
                    .is_err()
                {
                    self.message = Some(String::from(
                        lang.text("Выделение больше 64 КиБ", "Selection exceeds 64 KiB"),
                    ));
                }
            }
            "paste" => self.insert(cx.ui.clipboard.text()),
            "select" => {
                let l = self.lines.len() - 1;
                self.anchor = Some((0, 0));
                self.cur = (l, self.line_len(l));
            }
            "find" | "replace" | "line" => {
                let mode = match key {
                    "line" => Mode::Line,
                    "replace" => Mode::Replace,
                    _ => Mode::Find,
                };
                self.search.begin(&self.tabs[self.active], mode);
            }
            "wrap" => self.prefs.wrap = Some(!view.wrap),
            "numbers" => self.prefs.numbers = Some(!view.numbers),
            "highlight" => self.prefs.highlight = Some(!view.highlight),
            "status" => self.prefs.status = Some(!view.status),
            "larger" => self.prefs.zoom = (self.prefs.zoom + 10).min(100),
            "smaller" => self.prefs.zoom = (self.prefs.zoom - 10).max(-30),
            "reset" => self.prefs.zoom = 0,
            "style" => cx
                .requests
                .push(Request::AppDesign(AppKind::Editor, ShellDesign::Edit)),
            _ => return,
        }
        self.reveal_cursor = true;
    }

    pub(super) fn module_name(&self) -> Option<&str> {
        if self.read_only {
            return None;
        }
        orbita_modules::source_name(self.path.as_deref()?)
    }

    fn current_module_source(&mut self, cx: &mut AppCx) -> bool {
        let current = cx.sys.read_optional(
            self.path.as_deref().unwrap_or_default(),
            orbita_modules::SOURCE_LIMIT,
        );
        let Ok(bytes) = current else {
            self.message = Some(String::from(cx.settings.language.text(
                "Проверьте путь и размер модуля",
                "Check the module path and size",
            )));
            return false;
        };
        let version = bytes.map(|b| (b.len(), crate::gfx::bitmap::crc32(&b)));
        if self.original != version {
            self.message = Some(String::from(cx.settings.language.text(
                "Файл изменён вне редактора",
                "File changed outside the editor",
            )));
            return false;
        }
        true
    }

    pub(super) fn enabled(&self, key: &str) -> bool {
        match key {
            "module-watch" | "module-reload" | "module-stop" | "module-unwatch" => {
                self.module_name().is_some()
            }
            "undo" => self.history.can_undo(),
            "redo" => self.history.can_redo(),
            "copy" | "share-text" => self.selection().is_some(),
            "cut" => !self.read_only && self.selection().is_some(),
            "paste" | "save" | "save-as" | "replace" => !self.read_only,
            "larger" => self.prefs.zoom < 100,
            "smaller" => self.prefs.zoom > -30,
            _ => true,
        }
    }

    pub(super) fn popup(&mut self, cx: &mut AppCx, group: &str, at: Vec2) {
        let d = cx.ui.views.editor;
        let l = cx.settings.language;
        let view = self.appearance(cx.ui);
        self.menu.clear();
        for name in ["file", "edit", "view"] {
            if name != group && group != "options" {
                continue;
            }
            if !self.menu.is_empty() {
                self.menu.push("");
            }
            match name {
                "file" => {
                    self.menu.extend(d.file.iter().map(|i| sdk::EDITOR_FILE[i]));
                    if self.module_name().is_some() {
                        self.menu.push("");
                        self.menu
                            .extend(d.module.iter().map(|i| sdk::EDITOR_MODULE[i]));
                    }
                }
                "edit" => self.menu.extend(d.edit.iter().map(|i| sdk::EDITOR_EDIT[i])),
                _ => self.menu.extend(d.view.iter().map(|i| sdk::EDITOR_VIEW[i])),
            }
        }
        let items: Vec<_> = self
            .menu
            .iter()
            .map(|&k| {
                let item = |ru, en, icon| MenuItem::new(l.text(ru, en), icon);
                let mut entry = match k {
                    "new" => item("Новая вкладка", "New tab", Some(Icon::IPlus)).kbd("Ctrl T"),
                    "open" => item("Открыть…", "Open…", Some(Icon::IFolder)).kbd("Ctrl O"),
                    "save" => item("Сохранить", "Save", Some(Icon::IFile)).kbd("Ctrl S"),
                    "save-as" => {
                        item("Сохранить как…", "Save as…", Some(Icon::IPencil)).kbd("Ctrl Shift S")
                    }
                    "close" => {
                        item("Закрыть вкладку", "Close tab", Some(Icon::IClose)).kbd("Ctrl W")
                    }
                    "module-reload" => {
                        item("Собрать и обновить", "Build and reload", Some(Icon::ICode))
                            .kbd("Ctrl Enter")
                    }
                    "module-watch" => item("При сохранении", "Watch changes", Some(Icon::IPlay))
                        .kbd("Ctrl ⇧ Enter"),
                    "module-unwatch" => item("Вручную", "Stop watching", Some(Icon::IPause)),
                    "module-stop" => item("Выгрузить модуль", "Unload module", Some(Icon::IClose)),
                    "share-text" => item("Поделиться текстом…", "Share text…", Some(Icon::IShare)),
                    "copy" => item("Копировать", "Copy", Some(Icon::ICopy)).kbd("Ctrl C"),
                    "cut" => item("Вырезать", "Cut", Some(Icon::IScissors)).kbd("Ctrl X"),
                    "paste" => item("Вставить", "Paste", Some(Icon::IFile)).kbd("Ctrl V"),
                    "select" => item("Выделить всё", "Select all", None).kbd("Ctrl A"),
                    "undo" => item("Отменить", "Undo", None).kbd("Ctrl Z"),
                    "redo" => item("Повторить", "Redo", None).kbd("Ctrl Y"),
                    "find" => item("Найти…", "Find…", Some(Icon::ISearch)).kbd("Ctrl F"),
                    "replace" => item("Заменить…", "Replace…", Some(Icon::IPencil)).kbd("Ctrl H"),
                    "line" => item("Перейти к строке…", "Go to line…", None).kbd("Ctrl G"),
                    "wrap" => item("Перенос по словам", "Word wrap", None)
                        .checked(view.wrap)
                        .kbd("Alt Z"),
                    "numbers" => item("Номера строк", "Line numbers", None).checked(view.numbers),
                    "highlight" => {
                        item("Подсветка кода", "Syntax highlighting", None).checked(view.highlight)
                    }
                    "status" => item("Строка состояния", "Status bar", None).checked(view.status),
                    "larger" => item("Увеличить", "Zoom in", Some(Icon::IPlus)).kbd("Ctrl +"),
                    "smaller" => item("Уменьшить", "Zoom out", Some(Icon::IMinus)).kbd("Ctrl -"),
                    "reset" => item("Масштаб 100%", "Actual size", None).kbd("Ctrl 0"),
                    "style" => item(
                        "Править HTML и CSS…",
                        "Edit HTML and CSS…",
                        Some(Icon::ICode),
                    ),
                    _ => MenuItem::sep(),
                };
                entry.disabled =
                    !self.enabled(k) || (k == "paste" && cx.ui.clipboard.text().is_empty());
                if cx.ui.touch {
                    entry.kbd = None;
                }
                entry
            })
            .collect();
        cx.ui.open_keyboard_popup(
            cx.id("editor-menu"),
            at,
            if cx.ui.touch { 238. } else { 266. },
            items,
        );
    }
}
