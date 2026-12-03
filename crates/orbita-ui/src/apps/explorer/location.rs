//! Literal address entry, independent of file actions and pane layout.

use alloc::{format, string::String, vec::Vec};

use super::{AppCx, ExplorerApp};
use crate::{geom::Rect, gfx::Paint, icons::Icon, input::Key, tokens::{radius, text}, ui::TextEdit};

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
    /// Applies the focused location field before processing file navigation keys.
    ///
    /// Returns the body rectangle with the editor row removed. Enter commits
    /// the path only after the filesystem has returned a directory listing.
    pub(super) fn location_bar(&mut self, cx: &mut AppCx, body: Rect) -> Rect {
        let id = cx.id("location");
        if !cx.focused || cx.ui.popup.is_some() {
            self.location = None;
            if cx.ui.focus == Some(id) {
                cx.ui.focus = None;
            }
            return body;
        }
        if self.location.is_none() && cx.ui.focus == Some(id) {
            cx.ui.focus = None;
        }
        if !cx.ui.keys_taken && cx.ui.input.ctrl('l') {
            self.location = Some(Location::new(&self.path));
            cx.ui.focus = Some(id);
        }
        let Some(location) = self.location.as_mut() else { return body };
        if cx.ui.input.pressed(Key::Escape) {
            self.location = None;
            cx.ui.focus = None;
            cx.ui.keys_taken = true;
            return body;
        }

        let (row, rest) = body.split_top(70.0);
        let theme = cx.ui.theme;
        cx.ui.p.rect(row, radius::XS, Paint::Solid(theme.stroke_subtle));
        let field = Rect::new(row.x + 16.0, row.y + 8.0, row.w - 32.0, 34.0);
        let submitted = cx.ui.text_field(
            id, field, &mut location.edit, "Введите путь к папке", Some(Icon::IFolder),
        ).clicked;
        if cx.ui.focus != Some(id) {
            self.location = None;
            cx.ui.keys_taken = true;
            return body;
        }
        if submitted {
            let result = normalize(&self.path, &location.edit.text)
                .ok_or_else(|| String::from("Введите путь к папке"))
                .and_then(|path| cx.sys.list_dir(&path)
                    .map(|entries| (path, entries))
                    .map_err(|error| format!("Папка недоступна: {error}")));
            match result {
                Ok((path, entries)) => {
                    if path != self.path {
                        self.back.push(core::mem::replace(&mut self.path, path));
                        self.forward.clear();
                        self.selected = None;
                        self.scroll = 0.0;
                    } else if self.selected.is_some_and(|i| i >= entries.len()) {
                        self.selected = None;
                    }
                    self.entries = entries;
                    self.usage = cx.sys.disk_usage();
                    self.error = None;
                    self.location = None;
                    cx.ui.focus = None;
                }
                Err(error) => location.error = Some(error),
            }
        }
        if let Some(l) = &self.location {
            let (message, color) = l.error.as_deref().map_or(
                ("Enter: перейти    Esc: отменить", theme.ink_muted),
                |error| (error, theme.danger),
            );
            cx.ui.p.text_in(
                Rect::new(field.x, field.bottom() + 4.0, field.w, 18.0),
                &text::LABEL_SM, message, color, 0.0,
            );
        }
        rest
    }
}
