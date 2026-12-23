//! Панель вкладок, подтверждения и видимая часть документа.

use super::{AppCx, Document, EditorApp, Newline, Prompt};
use crate::anim::Ease;
use crate::geom::{Radii, Rect, Vec2};
use crate::gfx::Paint;
use crate::icons::Icon;
use crate::input::Key;
use crate::math;
use crate::tokens::{motion, radius, text};
use crate::ui::{ButtonKind, ButtonSize, CursorKind, FloatExt, id2};
use alloc::format;

fn tool(cx: &mut AppCx, id: &str, rect: Rect, icon: Icon, hint: &str) -> bool {
    let response = cx.ui.icon_button(cx.id(id), rect, icon, false);
    if response.hovered {
        cx.ui.cursor = CursorKind::Hand;
        cx.ui.show_tooltip(hint, rect);
    }
    response.clicked
}

fn button(cx: &mut AppCx, id: &str, rect: Rect, label: &str, kind: ButtonKind) -> bool {
    cx.ui.button(cx.id(id), rect, label, kind, ButtonSize::Sm, None).clicked
}

impl EditorApp {
    fn tab_strip(&mut self, cx: &mut AppCx, row: Rect) {
        let t = cx.ui.theme;
        let lang = cx.settings.language;
        let (rail, add) = row.split_right(34.0);
        let overflow = self.tabs.len() as f32 * 126.0 > rail.w;
        let (rail, arrows) = rail.split_right(if overflow { 64.0 } else { 0.0 });
        let count = ((rail.w / 126.0) as usize).max(1).min(self.tabs.len());
        let first = self.active.saturating_sub(count / 2).min(self.tabs.len() - count);
        let width = (rail.w / count as f32).min(192.0);
        let mut close = None;
        for i in first..first + count {
            let tab = &self.tabs[i];
            let id = id2(cx.id("tab"), i as u64);
            let r = Rect::new(rail.x + (i - first) as f32 * width, rail.y, width - 4.0, rail.h);
            let (label, cross) = r.split_right(30.0);
            let click = cx.ui.interact(id, label);
            let fade = cx.ui.hover_t(id, click.hovered);
            let active =
                cx.ui.anim(id2(id, 1), if self.active == i { 1.0 } else { 0.0 }, motion::FAST, Ease::Soft);
            let fill = t.stroke_subtle.fade(fade).mix(t.surface_raised, active);
            cx.ui.p.rect_ex(
                r,
                Radii::all(radius::SM),
                Paint::Solid(fill),
                1.0,
                t.stroke_default.fade(active),
            );
            let ink = t.ink_muted.mix(t.ink, active.max(fade));
            if click.hovered {
                cx.ui.cursor = CursorKind::Hand;
                if let Some(path) = &tab.path {
                    cx.ui.show_tooltip(path, label);
                }
            }
            let (symbol, name) = label.split_left(30.0);
            if tab.dirty {
                cx.ui.p.rect(symbol.center_box(8.0, 8.0), 4.0, Paint::Solid(t.accent_line));
            } else {
                cx.ui.icon(
                    if tab.read_only { Icon::ILock } else { Icon::IFile },
                    symbol.center_box(15.0, 15.0),
                    ink.mix(t.accent_text, active),
                );
            }
            let mut caption = tab.name(lang);
            if cx.ui.p.measure(&text::LABEL_13, &caption) > name.w {
                if let Some((stem, ext)) = caption.rsplit_once('.').filter(|(_, ext)| ext.len() <= 8) {
                    let suffix = format!("….{ext}");
                    let budget = name.w - cx.ui.p.measure(&text::LABEL_13, &suffix);
                    let mut end = 0;
                    for (offset,ch) in stem.char_indices() {
                        let next = offset + ch.len_utf8();
                        if cx.ui.p.measure(&text::LABEL_13, &stem[..next]) > budget { break; }
                        end = next;
                    }
                    caption = format!("{}{suffix}", &stem[..end]);
                }
            }
            cx.ui.p.text_in(name, &text::LABEL_13, &caption, ink, 0.0);
            if click.clicked {
                self.active = i;
            }
            let remove = cx.ui.icon_button(id2(id, 2), cross.center_box(24.0, 24.0), Icon::IClose, true);
            if remove.hovered {
                cx.ui.cursor = CursorKind::Hand;
                cx.ui.show_tooltip(lang.text("Закрыть вкладку · Ctrl+W", "Close tab · Ctrl+W"), cross);
            }
            if remove.clicked {
                close = Some(i);
            }
        }
        let underline =
            cx.ui.anim(cx.id("current-tab"), (self.active - first) as f32 * width, motion::BASE, Ease::Out);
        cx.ui.p.rect(
            Rect::new(
                rail.x + underline.min((count - 1) as f32 * width) + 12.0,
                rail.bottom() - 2.0,
                (width - 28.0).max(0.0),
                2.0,
            ),
            1.0,
            Paint::Solid(t.accent_line),
        );

        if overflow {
            let (prev, next) = arrows.split_left(32.0);
            if tool(
                cx,
                "previous",
                prev,
                Icon::IChevL,
                lang.text("Назад · Ctrl+Shift+Tab", "Previous · Ctrl+Shift+Tab"),
            ) {
                self.cycle(true);
            }
            if tool(cx, "next", next, Icon::IChevR, lang.text("Далее · Ctrl+Tab", "Next · Ctrl+Tab")) {
                self.cycle(false);
            }
        }
        let add = if overflow { add } else { Rect::new(rail.x + count as f32 * width, add.y, add.w, add.h) };
        if tool(cx, "new", add, Icon::IPlus, lang.text("Новая вкладка · Ctrl+T", "New tab · Ctrl+T"))
        {
            self.open_tab(None, cx.sys);
        }
        if let Some(index) = close {
            self.close_tab(index, cx);
        }
    }

    pub(super) fn toolbar(&mut self, cx: &mut AppCx, bar: Rect) {
        let (row, tools) = bar.split_top(34.0);
        self.tab_strip(cx, row);
        let lang = cx.settings.language;
        let save = lang.text("Сохранить", "Save");
        let save_as = lang.text("Сохранить как…", "Save as…");
        let (left, save_btn) =
            tools.inset_xy(0.0, 7.0).split_right(cx.ui.button_width(save, ButtonSize::Sm, false));
        let (left, as_btn) = left.split_right(cx.ui.button_width(save_as, ButtonSize::Sm, false) + 8.0);
        let (open, path) = left.split_left(32.0);
        if tool(cx, "open", open, Icon::IFolder, lang.text("Открыть · Ctrl+O", "Open · Ctrl+O")) {
            self.begin_path(false);
        }
        if path.w > 80.0 {
            let label = self.path.as_deref().unwrap_or_else(|| lang.text("Новый документ", "New document"));
            cx.ui.p.text_in(path.inset_xy(8.0, 0.0), &text::BODY_SM, label, cx.ui.theme.ink_muted, 0.0);
        }
        if !self.read_only {
            if button(cx, "save-as", as_btn.inset_xy(4.0, 0.0), save_as, ButtonKind::Ghost) {
                self.begin_path(true);
            }
            if button(cx, "save", save_btn, save, ButtonKind::Primary) {
                self.save(cx, None);
            }
        }
    }

    pub(super) fn prompt_ui(&mut self, cx: &mut AppCx, bar: Rect) {
        let lang = cx.settings.language;
        let id = cx.id("document-path");
        let focused = cx.focused && !cx.ui.keys_taken && cx.ui.popup.is_none();
        let escape = focused && cx.ui.input.pressed(Key::Escape);
        let enter = focused && cx.ui.input.pressed(Key::Enter);
        let (caption, actions) = bar.split_top(34.0);
        let (actions, cancel) = actions.inset_xy(0.0, 7.0).split_right(78.0);
        if escape || button(cx, "cancel", cancel, lang.text("Отмена", "Cancel"), ButtonKind::Neutral) {
            self.prompt = None;
            self.message = None;
            if cx.ui.focus == Some(id) {
                cx.ui.focus = None;
            }
            if focused {
                cx.ui.keys_taken = true;
            }
            return;
        }
        let lang_save = lang.text("Сохранить", "Save");
        let (actions, accept) = actions.split_right(108.0);
        let accept = accept.inset_xy(6.0, 0.0);
        let t = cx.ui.theme;
        match &self.prompt {
            Some(Prompt::Close { .. }) => {
                let label =
                    format!("{}   {}", lang.text("Сохранить изменения?", "Save changes?"), self.name(lang));
                cx.ui.p.text_in(caption, &text::TITLE_SM, &label, t.ink, 0.0);
                let (_, drop) = actions.split_right(128.0);
                let discard =
                    button(cx, "discard", drop, lang.text("Не сохранять", "Discard"), ButtonKind::Danger)
                        || (focused && cx.ui.input.ctrl('d'));
                let save = button(cx, "confirm", accept, lang_save, ButtonKind::Primary)
                    || enter
                    || (focused && cx.ui.input.ctrl('s'));
                if focused {
                    cx.ui.keys_taken = true;
                }
                if save || discard {
                    self.confirm_close(cx, discard && !save);
                }
            }
            Some(Prompt::Path { save_as, .. }) => {
                let action = if *save_as { lang_save } else { lang.text("Открыть", "Open") };
                let label = format!("{}   ·   {}", action, self.directory());
                cx.ui.p.text_in(caption, &text::LABEL_13, &label, t.ink_muted, 0.0);
                let confirm = button(cx, "submit", accept, action, ButtonKind::Primary);
                if focused {
                    cx.ui.focus = Some(id);
                } else if cx.ui.focus == Some(id) {
                    cx.ui.focus = None;
                }
                if let Some(Prompt::Path { edit, .. }) = self.prompt.as_mut() {
                    cx.ui.text_field(
                        id,
                        actions.inset_xy(2.0, 0.0),
                        edit,
                        lang.text("Имя или путь", "Name or path"),
                        None,
                    );
                }
                if confirm || enter {
                    self.submit_path(cx);
                    if self.prompt.is_none() && cx.ui.focus == Some(id) {
                        cx.ui.focus = None;
                    }
                }
            }
            None => {}
        }
    }

    pub(super) fn status(&self, cx: &mut AppCx, status: Rect) {
        let lang = cx.settings.language;
        let t = cx.ui.theme;
        let status = status.inset_xy(8.0, 0.0);
        if let Some(message) = &self.message {
            cx.ui.p.text_in(status, &text::BODY_SM, message, t.danger, 0.0);
            return;
        }
        if self.read_only {
            cx.ui.p.text_in(
                status,
                &text::BODY_SM,
                lang.text("Файл не является текстом UTF-8", "Not a UTF-8 text file"),
                t.warning,
                0.0,
            );
            return;
        }
        let pos = format!(
            "{} {}   ·   {} {}",
            lang.text("Строка", "Line"),
            self.cur.0 + 1,
            lang.text("Столбец", "Column"),
            self.cur.1 + 1
        );
        let (left, right) = status.split_right(120.0);
        cx.ui.p.text_in(left, &text::LABEL_SM, &pos, t.ink_muted, 0.0);
        let kind = match self.newline {
            Newline::Lf => "UTF-8   ·   LF",
            Newline::Crlf => "UTF-8   ·   CRLF",
            Newline::Cr => "UTF-8   ·   CR",
        };
        cx.ui.p.text_in(right, &text::MONO_SM, kind, t.ink_muted, 1.0);
    }

    pub(super) fn canvas(&mut self, cx: &mut AppCx, area: Rect) {
        let t = cx.ui.theme;
        let style = text::MONO_MD;
        let line_h = style.line;
        let char_w = cx.ui.p.measure(&style, "M").max(1.0);
        let (gutter, body) = area.inset_xy(8.0, 8.0).split_left(46.0);
        let columns = (((body.w - 12.0) / char_w) as usize).max(1);
        if self.reveal_cursor {
            self.reveal_cursor = false;
            let cy = self.cur.0 as f32 * line_h;
            if cy < self.scroll {
                self.scroll = cy;
            } else if cy + line_h > self.scroll + body.h {
                self.scroll = cy + line_h - body.h;
            }
        }
        self.first_column = self.first_column.min(self.cur.1).max(self.cur.1.saturating_sub(columns));
        let start = self.first_column;
        let sid = id2(cx.id("scroll"), self.active as u64);
        let tid = cx.id("text");
        let editable = self.prompt.is_none();
        cx.ui.p.rect_ex(
            area,
            Radii::all(radius::MD),
            Paint::Solid(t.surface_base.percent(0.94)),
            1.0,
            t.stroke_default,
        );
        let content_h = self.lines.len() as f32 * line_h;
        let off = cx.ui.scroll(sid, body, content_h, &mut self.scroll);
        if editable {
            let resp = cx.ui.interact(tid, area);
            if resp.hovered {
                cx.ui.cursor = CursorKind::Text;
            }
            if resp.pressed || resp.down {
                let m = cx.ui.mouse;
                let l =
                    math::clamp((m.y - body.y + off) / line_h, 0.0, (self.lines.len() - 1) as f32) as usize;
                let c = start + math::max(0.0, math::round((m.x - body.x) / char_w)) as usize;
                let col = c.min(self.line_len(l));
                self.move_to((l, col), !resp.pressed || cx.ui.input.mods.shift);
                self.reveal_cursor = true;
            }
        }
        cx.ui.push_clip(area, radius::MD);
        let first = (off / line_h) as usize;
        let selection = self.selection();
        for (i, line) in self.lines.iter().enumerate().skip(first).take((body.h / line_h) as usize + 2) {
            let y = body.y + i as f32 * line_h - off;
            let current = i == self.cur.0;
            if current && cx.focused {
                cx.ui.p.rect(
                    Rect::new(area.x, y, area.w, line_h),
                    Radii::ZERO,
                    Paint::Solid(t.accent_soft.fade(0.52)),
                );
            }
            if let Some(((first, from), (last, to))) =
                selection.filter(|((a, _), (b, _))| (*a..=*b).contains(&i))
            {
                let lo = if first == i { from } else { 0 };
                let hi = if last == i { to } else { line.chars().count() + 1 };
                let lo = lo.saturating_sub(start);
                let hi = hi.saturating_sub(start).min(columns);
                if lo < hi {
                    cx.ui.p.rect(
                        Rect::new(body.x + lo as f32 * char_w, y, (hi - lo) as f32 * char_w, line_h),
                        radius::XS,
                        Paint::Solid(t.selection_bg),
                    );
                }
            }
            let nc = if current { t.accent_text } else { t.ink_faint };
            cx.ui.p.text_in(
                Rect::new(gutter.x, y, gutter.w - 14.0, line_h),
                &text::MONO_SM,
                &format!("{}", i + 1),
                nc,
                1.0,
            );
            let visible = Document::visible(line, start, columns);
            cx.ui.p.text(Vec2::new(body.x, y), &style, visible, t.ink);
        }
        if cx.focused && editable && !self.read_only {
            if cx.ui.look.animations {
                cx.ui.anims.mark_active();
            }
            if (cx.ui.now / 1.1).fract_f() < 0.56 || !cx.ui.look.animations {
                let x = body.x + self.cur.1.saturating_sub(start) as f32 * char_w;
                let y = body.y + self.cur.0 as f32 * line_h - off;
                cx.ui.p.rect(Rect::new(x, y + 2.0, 2.0, line_h - 4.0), 1.0, Paint::Solid(t.accent_text));
            }
        }
        cx.ui.pop_clip();
    }
}

impl Document {
    // Bound glyph layout to columns on screen even when opening a minified file.
    fn visible(line: &str, first: usize, columns: usize) -> &str {
        let mut chars = line.chars();
        if first != 0 {
            chars.nth(first - 1);
        }
        let tail = chars.as_str();
        if columns != 0 {
            chars.nth(columns - 1);
        }
        &tail[..tail.len() - chars.as_str().len()]
    }
}
