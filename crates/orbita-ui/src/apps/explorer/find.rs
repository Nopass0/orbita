//! Incremental lookup in the current listing. Only an actual selection
//! change can inspect a local executable, without reloading the folder.

use super::{AppCx, ExplorerApp};
use crate::{geom::Rect, icons::Icon, input::Key, tokens::text, ui::TextEdit};

impl ExplorerApp {
    pub(super) fn find_bar(&mut self, cx: &mut AppCx, field: Rect, clicked: bool) -> bool {
        let id = cx.id("find-in-folder");
        if !cx.focused || cx.ui.popup.is_some() || cx.ui.input.ctrl('l') {
            self.find = None;
            if cx.ui.focus == Some(id) {
                cx.ui.focus = None;
            }
            return false;
        }
        if clicked || (!cx.ui.keys_taken && cx.ui.input.ctrl('f')) {
            self.location = None;
            self.find = Some(TextEdit::default());
            cx.ui.focus = Some(id);
        }
        let Some(edit) = &mut self.find else {
            return false;
        };
        if cx.ui.input.pressed(Key::Escape) {
            self.find = None;
            cx.ui.focus = None;
            cx.ui.keys_taken = true;
            return false;
        }
        let lang = cx.settings.language;
        let previous = edit.text.clone();
        cx.ui.text_field(id, field, edit, lang.text("Найти в папке", "Find in folder"), Some(Icon::ISearch));
        if cx.ui.focus != Some(id) {
            self.find = None;
            return false;
        }
        if edit.text.is_empty() {
            return true;
        }
        let back = cx.ui.input.pressed(Key::Up);
        if edit.text != previous || back || cx.ui.input.pressed(Key::Down) {
            let query = edit.text.to_lowercase();
            let count = self.entries.len();
            let current = self.selected.filter(|_| edit.text == previous);
            let from = current.unwrap_or(if back { 0 } else { count.saturating_sub(1) });
            let index = (1..=count)
                .map(|step| if back { (from + count - step) % count } else { (from + step) % count })
                .find(|&i| self.entries[i].name.to_lowercase().contains(&query));
            #[cfg(feature = "source-window")]
            let changed = self.selected != index || self.picked.len() != 1 || previous.is_empty();
            self.select_one(index);
            #[cfg(feature = "source-window")]
            if changed { self.pick_source(cx); }
            self.reveal_selection = true;
        }
        if self.selected.is_none() {
            cx.ui.p.stroke_rect(field, crate::tokens::radius::SM, 1.5, cx.ui.theme.warning);
        } else if cx.ui.input.pressed(Key::Enter)
            && let Some(index) = self.selected
        {
            self.find = None;
            cx.ui.focus = None;
            self.open_entry(index, cx);
        }
        true
    }

    pub(super) fn find_status(&self, cx: &mut AppCx, area: Rect) -> bool {
        if self.find.as_ref().is_none_or(|edit| edit.text.is_empty()) {
            return false;
        }
        let lang = cx.settings.language;
        let label = if self.selected.is_some() {
            lang.text("↑ ↓ · Совпадения   Enter · Открыть", "↑ ↓ · Matches   Enter · Open")
        } else {
            lang.text("Совпадений нет", "No matches")
        };
        cx.ui.p.text_in(area, &text::LABEL_SM, label, cx.ui.theme.ink_muted, 0.0);
        true
    }
}
