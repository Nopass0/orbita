//! In-document search. Single-line fields own text only while focused, so
//! the document can still be edited with the result strip on screen.
use super::{
    AppCx, EditorApp,
    search::Mode,
    view::{button, tool},
};
use crate::{geom::Rect, gfx::Paint, icons::Icon, input::Key, tokens::text, ui::ButtonKind};
use alloc::format;

impl EditorApp {
    pub(super) fn find_focused(&self, cx: &AppCx) -> bool {
        self.search.focus
            || cx.ui.focus == Some(cx.id("needle"))
            || cx.ui.focus == Some(cx.id("replacement"))
    }

    pub(super) fn end_find(&mut self, cx: &mut AppCx) {
        if self.find_focused(cx) {
            cx.ui.focus = None;
        }
        self.search.mode = None;
        self.search.focus = false;
        self.message = None;
    }

    pub(super) fn find_ui(&mut self, cx: &mut AppCx, rect: Rect) {
        let Some(mode) = self.search.mode else {
            return;
        };
        let t = cx.ui.theme;
        let l = cx.settings.language;
        let phone = cx.ui.touch;
        let can_focus = cx.focused && cx.ui.popup.is_none();
        let keyboard = can_focus && !cx.ui.keys_taken;
        let id = cx.id("needle");
        let other = cx.id("replacement");
        let reverse = cx.ui.input.mods.shift;
        if can_focus && self.search.focus {
            self.search.focus = false;
            cx.ui.focus = Some(id);
        }
        if mode == Mode::Replace
            && keyboard
            && self.find_focused(cx)
            && cx.ui.input.pressed(Key::Tab)
            && !cx.ui.input.mods.ctrl
        {
            cx.ui.focus = Some(if cx.ui.focus == Some(id) { other } else { id });
            cx.ui.keys_taken = true;
        }
        cx.ui
            .p
            .rect(rect, 0., Paint::Solid(cx.ui.views.editor.surface.color(t)));
        let area = rect.inset_xy(if phone { 4. } else { 10. }, 0.);
        let (row, bottom) = area.split_top(if mode == Mode::Replace {
            area.h * 0.5
        } else {
            area.h
        });
        let side = if phone { 44. } else { 32. };
        let (row, close) = row.split_right(side);
        if tool(
            cx,
            "exit-find",
            close,
            Icon::IClose,
            l.text("Закрыть · Esc", "Close · Esc"),
        ) {
            self.end_find(cx);
            return;
        }
        if mode == Mode::Line {
            let (rest, go) = row.split_right(if phone { 88. } else { 110. });
            let label = format!("{} 1 – {}", l.text("Строка", "Line"), self.lines.len());
            let (title, field) = rest.split_left(if rest.w > 325. { 164. } else { 0. });
            if title.w > 0. {
                cx.ui
                    .p
                    .text_in(title, &text::LABEL_13, &label, t.ink_muted, 0.);
            }
            let go = button(
                cx,
                "go-to",
                go.inset(4.),
                l.text("Перейти", "Go to"),
                ButtonKind::Primary,
            );
            let enter = cx
                .ui
                .text_field(id, field.inset(4.), &mut self.search.line, &label, None)
                .clicked;
            if go || enter {
                if self.search.go_to(&mut self.tabs[self.active]) {
                    self.end_find(cx);
                } else {
                    self.message = Some(label);
                    self.search.line.anchor = 0;
                    self.search.focus = true;
                }
            }
            return;
        }

        let (toggle, row) = row.split_left(side);
        let (row, next) = row.split_right(side);
        let (row, prev) = row.split_right(side);
        let expanded = mode == Mode::Replace;
        if !self.read_only
            && tool(
                cx,
                "expand-find",
                toggle,
                if expanded { Icon::IChevD } else { Icon::IChevR },
                l.text("Заменить · Ctrl+H", "Replace · Ctrl+H"),
            )
        {
            self.search.mode = Some(if expanded { Mode::Find } else { Mode::Replace });
            self.search.focus = true;
        }
        let case_here = row.w >= 222.;
        let (row, case) = row.split_right(if case_here { side + 8. } else { 0. });
        let (field, counter) = row.split_right(if row.w > 162. {
            58.
        } else if row.w >= 134. {
            42.
        } else {
            0.
        });
        let enter = cx
            .ui
            .text_field(
                id,
                field.inset(4.),
                &mut self.search.field,
                l.text("Найти", "Find"),
                (field.w > 135.).then_some(Icon::ISearch),
            )
            .clicked;
        let before = tool(
            cx,
            "previous-hit",
            prev,
            Icon::IChevU,
            l.text("Назад · Shift+F3", "Previous · Shift+F3"),
        );
        let after = tool(
            cx,
            "next-hit",
            next,
            Icon::IChevD,
            l.text("Далее · F3", "Next · F3"),
        );
        let mut replace = false;
        let mut all = false;
        let mut case_button = case;
        if expanded {
            let (bottom, all_rect) =
                bottom.split_right(if phone || bottom.w < 510. { 62. } else { 136. });
            let (bottom, one_rect) = bottom.split_right(if phone { 94. } else { 108. });
            let (indent, field) = bottom.split_left(if !case_here { side + 4. } else { side });
            if !case_here {
                case_button = indent;
            }
            replace = cx
                .ui
                .text_field(
                    other,
                    field.inset(4.),
                    &mut self.search.replacement,
                    l.text("Заменить на", "Replace with"),
                    None,
                )
                .clicked;
            replace |= button(
                cx,
                "replace-one",
                one_rect.inset(4.),
                l.text("Заменить", "Replace"),
                ButtonKind::Neutral,
            );
            let label = if all_rect.w < 100. {
                l.text("Все", "All")
            } else {
                l.text("Заменить все", "Replace all")
            };
            all = button(
                cx,
                "replace-all",
                all_rect.inset(4.),
                label,
                ButtonKind::Primary,
            );
        }
        if case_button.w > 0.
            && button(
                cx,
                "case",
                case_button.inset(4.),
                "Aa",
                if self.search.case {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Ghost
                },
            )
        {
            self.search.case = !self.search.case;
            self.search.focus = true;
        }

        let doc = &mut self.tabs[self.active];
        let s = &mut self.search;
        let changed = s.update(doc);
        if changed {
            doc.message = None;
        }
        if all {
            if s.replace_all(doc).is_err() {
                doc.message = Some(
                    l.text(
                        "Слишком большая замена для отмены",
                        "Replacement exceeds the undo limit",
                    )
                    .into(),
                );
            }
            s.focus = true;
        } else if replace {
            s.replace_one(doc);
            cx.ui.focus = Some(other);
        } else if changed || before || after || enter {
            s.step(doc, before || (enter && reverse), changed && !before);
            if before || after {
                cx.ui.focus = Some(id);
            }
        }
        if counter.w > 0. && !s.field.text.is_empty() {
            let color = if s.hits.is_empty() {
                t.danger
            } else {
                t.ink_muted
            };
            let label = if s.limited {
                format!("{}+", s.hits.len())
            } else if let Some(i) = s.current(doc) {
                format!("{}/{}", i + 1, s.hits.len())
            } else {
                format!("{}", s.hits.len())
            };
            cx.ui
                .p
                .text_in(counter, &text::LABEL_SM, &label, color, 0.5);
        }
    }
}
