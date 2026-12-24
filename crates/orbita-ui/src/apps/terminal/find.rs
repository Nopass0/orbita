//! Search previous output without replacing the pending command. Stored
//! offsets belong to logical lines and survive column/zoom changes.
use super::{AppCx, Key, Paint, Rect, Scrollback, TextEdit, Tone, prompt, tabs::button, text};
use crate::{apps::literal::Literal, icons::Icon, ui::id2};
use alloc::{format, string::String, vec::Vec};

#[derive(Default)]
pub(super) struct Find {
    pub open: bool,
    pub focus: bool,
    edit: TextEdit,
    case: bool,
    key: Option<(u64, bool)>,
    needle: String,
    pub hits: Vec<(usize, usize)>,
    pub len: usize,
    pub pos: usize,
    more: bool,
    reveal: bool,
}

impl Find {
    pub fn begin(&mut self, selection: Option<String>) {
        if let Some(value) = selection.filter(|s| s.len() <= 512 && !s.contains('\n')) {
            self.edit.set(&value);
        }
        self.open = true;
        self.focus = true;
        self.reveal = true;
        self.edit.cursor = self.edit.text.chars().count();
        self.edit.anchor = 0;
    }
    fn update(&mut self, lines: &Scrollback) {
        if self.key == Some((lines.1, self.case)) && self.edit.text == self.needle {
            return;
        }
        self.key = Some((lines.1, self.case));
        self.needle.clone_from(&self.edit.text);
        self.hits.clear();
        self.more = false;
        let pattern = Literal::new(&self.needle, self.case);
        self.len = pattern.len();
        if self.len > 0 {
            for (i, l) in lines.iter().enumerate() {
                let p = if l.tone == Tone::Prompt {
                    prompt(&l.cwd)
                } else {
                    String::new()
                };
                if !pattern.collect(i, p.chars().chain(l.text.chars()), &mut self.hits) {
                    self.more = true;
                    break;
                }
            }
        }
        self.pos = self.hits.len().saturating_sub(1);
        self.reveal = true;
    }

    pub fn take_target(&mut self) -> Option<(usize, usize)> {
        if self.open && core::mem::take(&mut self.reveal) {
            self.hits.get(self.pos).copied()
        } else {
            None
        }
    }

    pub fn highlight(
        &self,
        line: usize,
        lo: usize,
        hi: usize,
        mut draw: impl FnMut(usize, usize, bool),
    ) {
        if !self.open || self.len == 0 || lo >= hi {
            return;
        }
        let first = self
            .hits
            .partition_point(|&p| p < (line, lo.saturating_sub(self.len - 1)));
        for (i, &(row, col)) in self.hits.iter().enumerate().skip(first) {
            if row != line || col >= hi {
                break;
            }
            draw(col.max(lo), (col + self.len).min(hi), i == self.pos)
        }
    }

    pub fn bar(&mut self, cx: &mut AppCx, lines: &Scrollback, r: Rect) {
        let t = cx.ui.theme;
        let l = cx.settings.language;
        let id = cx.id("term-query");
        let keyboard = cx.focused && cx.ui.popup.is_none() && !cx.ui.keys_taken;
        if self.focus && cx.focused {
            cx.ui.focus = Some(id);
            self.focus = false;
            if cx.ui.touch {
                cx.ui.show_keyboard = true;
            }
        }
        cx.ui
            .p
            .rect(r, 0., Paint::Solid(cx.ui.views.terminal.surface.color(t)));
        let r = r.inset_xy(6., 3.);
        let size = if cx.ui.touch { 40. } else { 32. };
        let (rest, dismiss) = r.split_right(size);
        if button(
            cx,
            id2(id, 1),
            dismiss,
            Icon::IClose,
            l.text("Закрыть", "Close"),
        ) || (keyboard && cx.ui.input.pressed(Key::Escape))
        {
            cx.ui.focus = None;
            cx.ui.keys_taken = true;
            self.open = false;
            return;
        }
        let (rest, next) = rest.split_right(size);
        let (rest, prev) = rest.split_right(size);
        let (rest, case) = rest.split_right(if rest.w > 210. { size + 3. } else { 0. });
        let (field, count) = rest.split_right(if rest.w >= 160. { 66. } else { 0. });
        let enter = cx
            .ui
            .text_field(
                id,
                field.inset_xy(3., 1.),
                &mut self.edit,
                l.text("Поиск по выводу", "Find in output"),
                (field.w > 167.).then_some(Icon::ISearch),
            )
            .clicked;
        if self.edit.text.len() > 1024 {
            self.edit.set(&self.needle);
        }
        let before = button(
            cx,
            id2(id, 2),
            prev,
            Icon::IChevU,
            l.text("Назад · Shift+F3", "Previous · Shift+F3"),
        );
        let after = button(
            cx,
            id2(id, 3),
            next,
            Icon::IChevD,
            l.text("Далее · F3", "Next · F3"),
        );
        if case.w > 0. {
            let resp = cx.ui.interact(id2(id, 4), case);
            if resp.clicked {
                self.case = !self.case;
                cx.ui.focus = Some(id);
            }
            if resp.hovered {
                cx.ui
                    .show_tooltip(l.text("Учитывать регистр", "Match case"), case);
            }
            if self.case || resp.hovered {
                cx.ui.p.rect(
                    case.inset(2.),
                    7.,
                    Paint::Solid(t.accent.fade(if self.case { 0.2 } else { 0.09 })),
                );
            }
            cx.ui.p.text_in(
                case,
                &text::LABEL_13,
                "Aa",
                if self.case { t.accent_text } else { t.ink },
                0.5,
            );
        }
        self.update(lines);
        let len = self.hits.len();
        if len > 0 && (before || after || enter || keyboard && cx.ui.input.pressed(Key::F(3))) {
            let reverse = before || !after && cx.ui.input.mods.shift;
            self.pos = (self.pos + if reverse { len - 1 } else { 1 }) % len;
            self.reveal = true;
            cx.ui.focus = Some(id);
        }
        if keyboard
            && cx
                .ui
                .input
                .keys
                .iter()
                .any(|k| k.down && k.mods.shift && k.mods.ctrl && k.key == Key::Char('c'))
            && let Some(&(row, col)) = self.hits.get(self.pos)
        {
            let selection = super::selection::OutputSelection {
                anchor: (row, col),
                cursor: (row, col + self.len),
            };
            if let Some(s) = selection.text(lines) {
                let _ = cx.ui.clipboard.set_text(&s);
            }
        }
        if count.w > 0. && self.len > 0 {
            let value = if len > 999 {
                format!(
                    "{}/{}{}",
                    self.pos + 1,
                    len,
                    if self.more { "+" } else { "" }
                )
            } else {
                format!("{} / {}", if len > 0 { self.pos + 1 } else { 0 }, len)
            };
            cx.ui.p.text_in(
                count,
                &text::LABEL_SM,
                &value,
                if len > 0 { t.ink_muted } else { t.term_red },
                0.5,
            );
        }
        // A result step or an empty query can never submit a hidden draft.
        if cx.focused && cx.ui.popup.is_none() {
            cx.ui.keys_taken = true;
        }
    }
}
