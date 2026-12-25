//! Literal address entry, independent of file actions and pane layout.

use alloc::{format, string::String, vec::Vec};

use super::{AppCx, ExplorerApp};
use crate::{geom::Rect, icons::Icon, input::Key, ui::TextEdit};

/// Transient editor state; an invalid address remains available for correction.
pub(super) struct Location {
    edit: TextEdit,
    error: Option<String>,
}

impl Location {
    fn new(path: &str) -> Self {
        let mut edit = TextEdit::new(path);
        edit.anchor = 0;
        Self { edit, error: None }
    }
}

/// Resolves literal absolute/relative path segments without shell expansion.
///
/// Empty and `.` segments are ignored. `..` removes one component, stopping
/// at root. Spaces and Unicode in ordinary components are preserved verbatim.
pub(super) fn normalize(current: &str, typed: &str) -> Option<String> {
    if typed.is_empty() || typed.chars().any(char::is_control) {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    let prefix = if typed.starts_with('/') { "" } else { current };
    for segment in prefix.split('/').chain(typed.split('/')) {
        match segment {
            "" | "." => {}
            ".." => { parts.pop(); }
            name => parts.push(name),
        }
    }
    let mut path = String::from("/");
    path.push_str(&parts.join("/"));
    Some(path)
}

impl ExplorerApp {
    /// Replaces the breadcrumb with a literal address field.
    pub(super) fn location_bar(&mut self, cx: &mut AppCx, field: Rect) -> bool {
        let id = cx.id("location");
        if !cx.focused || cx.ui.popup.is_some() {
            self.location = None;
            if cx.ui.focus == Some(id) {
                cx.ui.focus = None;
            }
            return false;
        }
        if self.location.is_none() && cx.ui.focus == Some(id) {
            cx.ui.focus = None;
        }
        if !cx.ui.keys_taken && cx.ui.input.ctrl('l') {
            self.location = Some(Location::new(&self.path));
            cx.ui.focus = Some(id);
        }
        let Some(location) = self.location.as_mut() else { return false };
        if cx.ui.input.pressed(Key::Escape) {
            self.location = None;
            cx.ui.focus = None;
            cx.ui.keys_taken = true;
            return false;
        }

        let lang = cx.settings.language;
        let placeholder = lang.text("Введите путь к папке", "Enter a folder path");
        let submitted = cx.ui.text_field(
            id, field, &mut location.edit, placeholder, Some(Icon::IFolder),
        ).clicked;
        if cx.ui.focus != Some(id) {
            self.location = None;
            cx.ui.keys_taken = true;
            return false;
        }
        if submitted {
            if let Some(remote) = &mut self.remote {
                let path = normalize(&self.path, &location.edit.text);
                if !path.is_some_and(|p| remote.post(format!("visit\n{p}"))) {
                    location.error = Some(String::from(placeholder));
                }
                return true;
            }
            let result = normalize(&self.path, &location.edit.text)
                .ok_or_else(|| String::from(placeholder))
                .and_then(|path| cx.sys.list_dir(&path)
                    .map(|entries| (path, entries))
                    .map_err(|error| format!("{}: {error}", lang.text("Папка недоступна", "Folder unavailable"))));
            match result {
                Ok((path, entries)) => {
                    if path != self.path {
                        self.back.push(core::mem::replace(&mut self.path, path));
                        self.forward.clear();
                        self.tag = None;
                        self.select_one(None);
                        self.scroll = 0.0;
                    }
                    self.apply_listing(cx.sys, Ok(entries));
                    self.location = None;
                    cx.ui.focus = None;
                }
                Err(error) => location.error = Some(error),
            }
        }
        true
    }

    /// Selects the literal absolute path for copying or editing.
    pub(super) fn begin_location(&mut self, cx: &mut AppCx) {
        self.location = Some(Location::new(&self.path));
        cx.ui.focus = Some(cx.id("location"));
    }

    pub(super) fn location_error(&self) -> Option<&str> {
        self.location.as_ref()?.error.as_deref()
    }

    pub(super) fn finish_visit(&mut self, path: &str, error: Option<&str>, cx: &mut AppCx) -> bool {
        let Some(location) = self.location.as_mut() else { return false };
        if normalize(&self.path, &location.edit.text).as_deref() != Some(path) { return false; }
        if let Some(message) = error {
            location.error = Some(String::from(message));
            return false;
        }
        if path != self.path {
            self.back.push(core::mem::replace(&mut self.path, String::from(path)));
            self.forward.clear();
            self.tag = None;
            self.select_one(None);
            self.scroll = 0.;
        }
        self.location = None;
        cx.ui.focus = None;
        true
    }
}
