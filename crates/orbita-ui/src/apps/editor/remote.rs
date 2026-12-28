//! Asynchronous editor transfers. Only an acknowledged matching snapshot can
//! clear the dirty flag; the user can keep typing while a write is in flight.
use super::{AppCx, Document, EditorApp, Notice, Status, SystemPort, flow};
use crate::{apps::workspace::Endpoint, input::FrameInput};
use alloc::{collections::VecDeque, format, string::String, vec::Vec};
use orbita_sdk::view::workspace::{chunk, split};

#[derive(Default)]
pub(super) struct Transfer {
    pub loading: bool,
    pub deferred: VecDeque<FrameInput>,
    rows: Vec<String>,
    loaded: usize,
    text: String,
    sent: usize,
    pub(super) saving: bool,
    queued_save: Option<(u64, String)>,
    edits: usize,
    stale: bool,
    revision: u64,
    saving_revision: u64,
}

impl EditorApp {
    pub(in crate::apps) fn connect(path: Option<&str>, sys: &mut dyn SystemPort) -> Option<Self> {
        let mut app = Self::hosted(None, sys);
        let mut remote = Endpoint::default();
        if !remote.post(format!("load\n{}", path.unwrap_or(""))) { return None; }
        if let Some(path) = path {
            app.panel.text("path", crate::apps::terminal::short_path(path));
            app.path = Some(String::from(path));
        }
        app.remote = Some(remote);
        app.transfer.loading = true;
        app.message = Some(String::from("…"));
        Some(app)
    }

}

impl Document {
    fn report_save(&mut self, cx: &mut AppCx, result: Result<(), String>) {
        let lang = cx.settings.language;
        match result {
            Ok(()) => {
                if !self.dirty { self.history.mark_saved(); }
                let path = self.path.as_deref().unwrap_or_default();
                self.message = Some(String::from(lang.text("Сохранено", "Saved")));
                cx.notify(Notice::new(lang.text("Файл сохранён", "File saved"), path, Status::Success)
                    .with_file(path).refreshable());
                cx.requests.push(crate::apps::Request::Saved(path.into()));
            }
            Err(e) => {
                self.message = Some(e.clone());
                cx.notify(Notice::new(lang.text("Не удалось сохранить", "Could not save"), &e, Status::Danger));
            }
        }
    }

    /// Retain a free queue slot for Save. If a burst exceeds the budget,
    /// abandon deltas until a full snapshot has been written successfully.
    pub(super) fn sync_rows(&mut self, first: usize, removed: usize, inserted: usize) {
        let Some(remote) = &mut self.remote else { return };
        let state = &mut self.transfer;
        state.revision = state.revision.wrapping_add(1);
        if state.loading || state.saving || state.edits >= 30 || state.stale {
            state.stale = true;
            return;
        }
        let mut message = format!("splice\n{first}:{removed}\n");
        for (i, row) in self.lines[first..first + inserted].iter().enumerate() {
            if i > 0 { message.push('\n'); }
            if message.len() + row.len() > orbita_sdk::view::workspace::LIMIT {
                state.stale = true;
                return;
            }
            message.push_str(row);
        }
        if remote.post(message) { state.edits += 1; } else { state.stale = true; }
    }

    pub(super) fn send_snapshot(&mut self) {
        let revision = self.transfer.revision;
        if self.transfer.saving {
            // Keep only the last requested snapshot. Text typed after this
            // shortcut must not be included when the first reply arrives.
            if self.transfer.queued_save.as_ref().is_none_or(|(r, _)| *r != revision) {
                self.transfer.queued_save = Some((revision, self.lines.join("\n")));
            }
            return;
        }
        self.start_snapshot(revision, None);
    }

    fn start_snapshot(&mut self, revision: u64, queued: Option<String>) {
        self.transfer.saving = true;
        self.transfer.saving_revision = revision;
        self.transfer.sent = 0;
        self.message = Some(String::from("…"));
        if revision == self.transfer.revision && !self.transfer.stale && self.transfer.edits == 0 {
            self.remote.as_mut().unwrap().post(String::from("commit"));
        } else {
            self.transfer.text = queued.unwrap_or_else(|| self.lines.join("\n"));
            self.send_next();
        }
    }

    fn send_next(&mut self) {
        let data = chunk(&self.transfer.text[self.transfer.sent..]);
        self.transfer.sent += data.len();
        let op = if self.transfer.sent == self.transfer.text.len() { "save" } else { "append" };
        self.remote.as_mut().unwrap().post(format!("{op}\n{data}"));
    }

    fn saved(&mut self, path: &str) -> Result<(), String> {
        let valid = match &self.path {
            Some(p) => path == p,
            None => path.strip_prefix("/home/user/Документы/без имени")
                .and_then(|name| name.strip_suffix(".txt")).is_some_and(|suffix|
                    suffix.is_empty() || suffix.strip_prefix(' ')
                        .is_some_and(|n| n.parse::<usize>().is_ok_and(|i| i >= 2))),
        };
        if !valid || path.chars().any(char::is_control) {
            return Err(String::from("invalid document path"));
        }
        self.path = Some(String::from(path));
        self.dirty = self.transfer.revision != self.transfer.saving_revision;
        self.transfer.stale = self.dirty;
        Ok(())
    }

    /// True only when the process acknowledged a write of the current revision.
    pub(super) fn apply_reply(&mut self, cx: &mut AppCx, request: &str, reply: &str) -> bool {
        let (op, _) = split(request);
        let (kind, value) = split(reply);
        let failure = || String::from(if kind == "error" { value } else { "invalid editor response" });
        if op == "splice" {
            self.transfer.edits = self.transfer.edits.saturating_sub(1);
            self.transfer.stale |= kind != "edited";
        } else if self.transfer.loading {
            if matches!(op, "load" | "more") && matches!(kind, "piece" | "loaded")
                && !value.contains('\0') && self.transfer.loaded.saturating_add(value.len()) <= 32 * 1024 * 1024 {
                self.transfer.loaded += value.len();
                let mut pieces = value.split('\n');
                if let Some(last) = self.transfer.rows.last_mut() {
                    last.push_str(pieces.next().unwrap_or_default());
                }
                self.transfer.rows.extend(pieces.map(String::from));
                if kind == "piece" && !value.is_empty() {
                    self.remote.as_mut().unwrap().post(String::from("more"));
                    return false;
                }
                self.lines = core::mem::take(&mut self.transfer.rows);
                self.flow = flow::Flow::new(&self.lines);
                self.generation = self.generation.wrapping_add(1);
                self.cur = (0, 0);
                self.anchor = None;
                self.message = None;
            } else {
                self.read_only = true;
                self.transfer.rows = Vec::new();
                self.message = Some(failure());
            }
            self.transfer.loading = false;
            self.transfer.text = String::new();
        } else if self.transfer.saving {
            if op == "append" && kind == "continue" {
                self.send_next();
                return false;
            }
            let result = if matches!(op, "save" | "commit") && kind == "saved" {
                self.saved(value)
            } else {
                self.transfer.stale = true;
                Err(failure())
            };
            self.transfer.text = String::new();
            self.transfer.saving = false;
            let saved = result.is_ok() && !self.dirty;
            self.report_save(cx, result);
            if let Some((revision, text)) = self.transfer.queued_save.take() {
                self.start_snapshot(revision, Some(text));
            }
            return saved;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edit_while_saving_remains_dirty_and_paths_cannot_be_switched() {
        let mut e = EditorApp::connect(Some("/a"), &mut crate::system::NullSystem).unwrap();
        e.transfer.loading = false;
        e.insert("first");
        e.send_snapshot();
        e.insert(" second");
        assert!(e.saved("/b").is_err());
        e.saved("/a").unwrap();
        assert!(e.dirty);
        assert_eq!(e.lines[0], "first second");
        e.transfer.saving_revision = e.transfer.revision;
        e.saved("/a").unwrap();
        assert!(!e.dirty);
    }
}
