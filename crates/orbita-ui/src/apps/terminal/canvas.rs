//! Text selection uses logical Unicode columns. Only visible rows of output
//! and prompt are decoded while drawing, including after a large paste.
use super::*;
use crate::{
    anim::Ease,
    icons::Icon,
    tokens::{TextStyle, motion},
    ui::id2,
};

impl TerminalApp {
    /// Render the tab strip, focused prompt and visible scrollback. Keyboard
    /// shortcuts resolve to the same tab actions as the menu and touch keys.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        if self.hosted {
            // Hosted terminals use their own find and editing shortcuts, but
            // closing a tab follows the same lifetime rules as the tab strip.
            if cx.focused && !cx.ui.keys_taken && cx.ui.popup.is_none()
                && cx.ui.input.keys.iter().any(|k| {
                    k.down && k.mods.ctrl && !k.mods.alt && !k.mods.logo && k.key == Key::Char('w')
                })
            {
                self.close_session(cx, self.active);
                cx.ui.keys_taken = true;
            }
            let mut area = body;
            if let Some(percent) = self.installing {
                let (rest, progress) = area.split_bottom(47.);
                self.progress(cx, progress, percent);
                area = rest;
            } else if self.program.is_some() {
                let (rest, progress) = area.split_bottom(47.);
                self.program_progress(cx, progress);
                area = rest;
            }
            area = self.download_bar(cx, area);
            let current = &mut self.sessions[self.active];
            current.owner = Some(cx.wid);
            current.sync_principal(cx.ui);
            current.draw_hosted(cx, area, &mut self.panel);
            self.poll_programs(cx);
            return;
        }
        let v = cx.ui.views.terminal;
        let t = cx.ui.theme;
        let touch = cx.ui.touch;
        let mut sheet = body;
        if !core::mem::take(&mut self.header) {
            let (tabs, rest) = sheet.split_top(if touch { v.height } else { 38. });
            cx.ui.p.rect(tabs, 0., Paint::Solid(v.surface.color(t)));
            self.tab_strip(cx, tabs);
            sheet = rest;
        }
        let len = cx.ui.input.keys.len();
        if touch && v.keyboard && sheet.h >= 176. {
            let (rest, keys) = sheet.split_bottom(v.key_height);
            self.accessory(cx, keys);
            sheet = rest;
        }
        self.shortcuts(cx);
        if self.find.open {
            let (bar, rest) = sheet.split_top(if touch { 48. } else { 41. });
            let session = &mut self.sessions[self.active];
            session.find.bar(cx, &session.lines, bar);
            sheet = rest;
        }
        cx.ui.p.rect(sheet, 0., Paint::Solid(v.paper.color(t)));
        if let Some(percent) = self.installing {
            let (rest, progress) = sheet.split_bottom(47.);
            self.progress(cx, progress, percent);
            sheet = rest;
        } else if self.program.is_some() {
            let (rest, progress) = sheet.split_bottom(47.);
            self.program_progress(cx, progress);
            sheet = rest;
        }
        sheet = self.download_bar(cx, sheet);
        let style = v.font(touch, self.zoom);
        #[cfg(feature = "system")]
        if !self.awaiting_answer() { sheet = self.guide_controls(cx, sheet, style); }
        let pad = if touch { v.phone_inset } else { v.inset };
        let area = sheet.inset_xy(pad, if touch { 9. } else { 13. });
        if area.h > 0. && area.w > 0. {
            self.owner = Some(cx.wid);
            let start = cx.requests.len();
            self.sync_principal(cx.ui);
            if self.program.is_none() { self.keys(cx, area); }
            if self.sessions.len() > 1 && matches!(cx.requests.get(start), Some(Request::CloseSelf))
            {
                cx.requests.remove(start);
                self.close_session(cx, self.active);
            }
            if self.draw_output(cx, area, style) && !self.awaiting_answer() {
                self.menu(cx, cx.ui.mouse);
            }
        }
        self.poll_programs(cx);
        cx.ui.input.keys.truncate(len);
    }
}

impl Session {
    fn progress(&self, cx: &mut AppCx, area: Rect, n: u8) {
        let t = cx.ui.theme;
        let lang = cx.settings.language;
        let key = id2(cx.id("installing"), self.id);
        let shown = cx
            .ui
            .anim(key, f32::from(n) / 100., motion::BASE, Ease::Out);
        cx.ui.p.rect(area, 0., Paint::Solid(t.accent.fade(0.07)));
        let (row, track) = area.split_bottom(4.);
        let (label, close) = row.split_right(46.);
        let (symbol, title) = label.split_left(46.);
        cx.ui
            .icon(Icon::IDownload, symbol.center_box(18., 18.), t.accent_text);
        let name = lang.text("Установка", "Installing");
        cx.ui
            .p
            .text_in(title, &text::LABEL_13, &format!("{name}   {n}%"), t.ink, 0.);
        if label.w > 260. {
            cx.ui
                .p
                .text_in(label, &text::LABEL_SM, "Ctrl C", t.ink_muted, 1.);
        }
        cx.ui.p.rect(track, 0., Paint::Solid(t.stroke_default));
        cx.ui.p.rect(
            Rect {
                w: track.w * shown,
                ..track
            },
            2.,
            Paint::Solid(t.accent_line),
        );
        if tabs::button(
            cx,
            id2(key, 1),
            close.inset(4.),
            Icon::IClose,
            lang.text("Отменить", "Cancel"),
        ) || (cx.focused
            && !cx.ui.keys_taken
            && cx.ui.popup.is_none()
            && cx
                .ui
                .input
                .keys
                .iter()
                .any(|k| k.down && k.key == Key::Char('c') && k.mods.ctrl && !k.mods.shift)
            && self.input.anchor == self.input.cursor
            && self.output_selection.and_then(|s| s.range()).is_none())
        {
            cx.requests.push(Request::CancelInstall(cx.wid));
            cx.ui.keys_taken = true;
        }
    }

    fn keys(&mut self, cx: &mut AppCx, area: Rect) {
        #[cfg(feature = "system")]
        if self.question_keys(cx) { return; }
        if !cx.focused || cx.ui.keys_taken || cx.ui.popup.is_some() {
            return;
        }
        if cx.ui.input.keys.is_empty() && cx.ui.input.text.is_empty() {
            return;
        }
        let mut input = cx.ui.input.clone();
        if !input.text.is_empty()
            || input.keys.iter().any(|k| {
                k.down
                    && matches!(
                        k.key,
                        Key::Enter
                            | Key::Delete
                            | Key::Backspace
                            | Key::Up
                            | Key::Down
                            | Key::Tab
                            | Key::Left
                            | Key::Right
                            | Key::Home
                            | Key::End
                            | Key::Char('v')
                    )
            })
        {
            self.follow = true;
            self.last_input = cx.ui.now;
        }
        if !self.search_frame(&input, &mut cx.ui.clipboard) {
            for k in input.keys.iter().filter(|k| k.down) {
                match k.key {
                    Key::Up if !k.mods.ctrl && !k.mods.alt && !k.mods.logo && !k.mods.shift => {
                        self.history.older(&mut self.input)
                    }
                    Key::Down if !k.mods.ctrl && !k.mods.alt && !k.mods.logo && !k.mods.shift => {
                        self.history.newer(&mut self.input)
                    }
                    Key::Char('l') if k.mods.ctrl => {
                        self.lines.clear();
                        self.output_selection = None;
                    }
                    Key::PageUp => {
                        self.scroll -= area.h * 0.8;
                        self.follow = false;
                    }
                    Key::PageDown => self.scroll += area.h * 0.8,
                    _ => {}
                }
            }
            let tab = completion::pressed(&input);
            if tab {
                input.keys.retain(|k| k.key != Key::Enter);
            }
            if let Some(line) = self.edit_frame(&input, &mut cx.ui.clipboard) {
                self.submit(
                    &line,
                    cx.sys,
                    cx.settings,
                    cx.requests,
                    Some(&cx.ui.app_icons),
                );
            } else if tab {
                self.complete_prompt(cx.sys);
            }
        }
        cx.ui.keys_taken = true;
    }

    fn draw_output(&mut self, cx: &mut AppCx, area: Rect, style: TextStyle) -> bool {
        let line_h = style.line;
        let pitch = cx.ui.p.measure(&style, "M");
        let width = (area.w / pitch).max(1.) as usize;
        self.columns.reflow(&self.lines, width);
        #[cfg(feature = "system")]
        self.reveal_page(line_h);
        let base = self.columns.rows.len();
        let prompt_text = if self.awaiting_answer() {
            String::from("? ")
        } else if self.search.is_some() {
            cx.settings.language.text("Поиск: ", "Search: ").into()
        } else {
            user_prompt(&self.cwd, self.principal.as_deref().unwrap_or("orbita"))
        };
        let prefix = prompt_text.chars().count();
        let field = self
            .search
            .as_ref()
            .map_or(&self.input, |s| s.display(&self.history).0);
        let len = field.text.chars().count();
        let input_rows = (len + prefix) / width + 1;
        let height = (base + input_rows + usize::from(self.search.is_some())) as f32 * line_h;
        let max = (height - area.h).max(0.);
        if let Some(pos) = self.find.take_target() {
            self.scroll =
                (self.columns.row_number(pos) as f32 * line_h - area.h * 0.42).clamp(0., max);
            self.follow = false;
        }
        if self.follow {
            let caret = (base + (field.cursor + prefix) / width) as f32 * line_h;
            self.scroll = max.min(caret);
        }
        let id = id2(cx.id("term-scroll"), self.id);
        let old = self.scroll;
        let off = cx.ui.scroll(id, area, height, &mut self.scroll);
        if self.scroll != old || !self.follow {
            self.follow = self.scroll >= max - 1.;
        }
        let button = Rect::new(area.right() - 34., area.bottom() - 33., 32., 32.);
        let jump = !self.follow && max - self.scroll > line_h * 1.5;
        if jump
            && tabs::button(
                cx,
                id2(id, 3),
                button,
                Icon::IChevD,
                cx.settings
                    .language
                    .text("К последней строке", "Scroll to bottom"),
            )
        {
            self.follow = true;
            self.scroll = max;
        }
        let mut menu = false;
        if self.search.is_none() && cx.focused && cx.ui.popup.is_none() {
            let select = cx.ui.interact(id2(id, 2), area);
            menu = select.right_clicked;
            if select.hovered {
                cx.ui.cursor = CursorKind::Text;
            }
            if select.clicked && cx.ui.touch && !cx.ui.panning() && !self.find.open {
                cx.ui.show_keyboard = true;
            }
            if (select.pressed || select.down) && !cx.ui.panning() {
                let point = cx.ui.mouse;
                let row = ((point.y - area.y + off) / line_h).max(0.) as usize;
                let col = ((point.x - area.x) / pitch).max(0.) as usize;
                let rounded = math::round((point.x - area.x) / pitch).max(0.) as usize;
                if select.pressed {
                    self.dragging_input = row >= base;
                    if !cx.ui.input.mods.shift || self.dragging_input {
                        self.output_selection = None;
                    }
                    self.double_selected = false;
                }
                if self.dragging_input {
                    let hit = selection::input_column(
                        row.saturating_sub(base),
                        rounded,
                        width,
                        prefix,
                        len,
                    );
                    if select.double_clicked {
                        (self.input.anchor, self.input.cursor) = columns::word(
                            &self.input.text,
                            selection::input_column(
                                row.saturating_sub(base),
                                col,
                                width,
                                prefix,
                                len,
                            ),
                        );
                        self.double_selected = true;
                    } else if !self.double_selected {
                        if select.pressed && !cx.ui.input.mods.shift {
                            self.input.anchor = hit;
                        }
                        self.input.cursor = hit;
                    }
                    self.last_input = cx.ui.now;
                } else if let Some(output) = self.columns.rows.get(row.min(base.saturating_sub(1)))
                {
                    let logical = output.line;
                    let end = if row >= base {
                        output.end
                    } else {
                        (output.start + rounded).min(output.end)
                    };
                    let hit = (logical, end);
                    if select.double_clicked {
                        let (p, _) = self.columns.prompt(logical);
                        let text = format!("{}{}", p, self.lines[logical].text);
                        let (start, end) = columns::word(
                            &text,
                            (output.start + col).min(output.end.saturating_sub(1)),
                        );
                        self.output_selection = Some(selection::OutputSelection {
                            anchor: (logical, start),
                            cursor: (logical, end),
                        });
                        self.double_selected = true;
                    } else if !self.double_selected {
                        if let Some(sel) = &mut self.output_selection {
                            sel.cursor = hit;
                        } else {
                            self.input.anchor = self.input.cursor;
                            self.output_selection = Some(selection::OutputSelection {
                                anchor: hit,
                                cursor: hit,
                            });
                        }
                    }
                }
            }
        }
        let t = cx.ui.theme;
        let first = (off / line_h) as usize;
        let end = first + (area.h / line_h) as usize + 2;
        let origin = area.y - off;
        let layout = Grid {
            x: area.x,
            pitch,
            style,
            width,
            marks: cx.ui.views.terminal.marks,
        };
        cx.ui.push_clip(
            Rect::new(area.x - 10., area.y - 1., area.w + 14., area.h + 2.),
            0.,
        );
        for i in first..base.min(end) {
            let row = self.columns.rows[i];
            let y = origin + i as f32 * line_h;
            let line = &self.lines[row.line];
            if matches!(line.tone, Tone::Fields(_, true) | Tone::Heading) {
                let tint = if line.tone == Tone::Heading {t.accent.fade(0.12)} else {t.ink.fade(0.035)};
                cx.ui.p.rect(Rect::new(area.x - 5., y, area.w + 10., line_h), 4., Paint::Solid(tint));
            }
            self.find
                .highlight(row.line, row.start, row.end, |a, b, selected| {
                    let marker = if selected {
                        t.term_yellow.fade(0.53)
                    } else {
                        t.term_yellow.fade(0.19)
                    };
                    layout.highlight(cx, y, a - row.start, b - a, marker);
                });
            if let Some((a, b)) = self
                .output_selection
                .and_then(|s| s.row(row.line, row.start, row.end))
            {
                layout.highlight(cx, y, a - row.start, b - a, t.term_selection);
            }
            let mut text = self.columns.text(row, &self.lines);
            let (prefix, n) = if let Tone::AccountPrompt(bytes) = line.tone {
                let label = line.text.get(..bytes).unwrap_or("");
                let count = label.chars().count();
                if row.start < count {
                    // The recorded prefix may wrap across multiple rows.
                    // Slice by Unicode column, never by the byte length.
                    let skip = count - row.start;
                    text = text.char_indices().nth(skip).map_or("", |(at, _)| &text[at..]);
                }
                (label, count)
            } else {
                self.columns.prompt(row.line)
            };
            if n > 0 {
                layout.prefix(cx, y, prefix, n, row.start);
            }
            if let Tone::Fields(lead, _) = line.tone {
                let len = lead.saturating_sub(row.start).min(row.end - row.start);
                let split = text.char_indices().nth(len).map_or(text.len(), |(i,_)| i);
                let (left, right) = text.split_at(split);
                if !left.is_empty() {
                    cx.ui.p.text(layout.pos(y, 0), &style, left, t.term_blue);
                }
                if !right.is_empty() {
                    cx.ui.p.text(layout.pos(y, len), &style, right, t.term_fg);
                }
                continue;
            }
            let color = match line.tone {
                Tone::Heading => t.accent_text,
                Tone::Dim => t.term_dim,
                Tone::Error => t.term_red,
                Tone::Ok => t.term_green,
                Tone::Warn => t.term_yellow,
                _ => t.term_fg,
            };
            cx.ui.p.text(
                layout.pos(y, n.saturating_sub(row.start)),
                &style,
                text,
                color,
            );
        }
        let mode = self.search.as_ref().map(|s| s.display(&self.history));
        let edit = mode.map_or(&self.input, |(query, _)| query);
        let lo = prefix + edit.cursor.min(edit.anchor);
        let hi = prefix + edit.cursor.max(edit.anchor);
        let start = first.saturating_sub(base);
        let mut chars = edit
            .text
            .chars()
            .skip((start * width).saturating_sub(prefix))
            .peekable();
        for row in start..input_rows.min(end.saturating_sub(base)) {
            let y = origin + (base + row) as f32 * line_h;
            let from = row * width;
            let to = from + width;
            if lo < to && hi > from && hi > lo {
                let left = from.max(lo);
                layout.highlight(cx, y, left - from, to.min(hi) - left, t.term_selection);
            }
            if mode.is_some() {
                let label: String = prompt_text.chars().skip(from).take(width).collect();
                cx.ui.p.text(layout.pos(y, 0), &style, &label, t.term_cyan);
            } else {
                layout.prefix(cx, y, &prompt_text, prefix, from);
            }
            let indent = prefix.saturating_sub(from).min(width);
            let segment: String = chars.by_ref().take(width - indent).collect();
            cx.ui
                .p
                .text(layout.pos(y, indent), &style, &segment, t.term_fg);
        }
        let cur = prefix + edit.cursor;
        let y = origin + (base + cur / width) as f32 * line_h;
        let x = layout.pos(y, cur % width).x;
        let v = cx.ui.views.terminal;
        let focused = cx.focused && !self.find.open && cx.ui.popup.is_none();
        if !self.find.open
            && (!focused
                || !v.blink
                || (cx.ui.now - self.last_input) < 0.55
                || ((cx.ui.now - self.last_input) / 1.1).fract_f() < 0.56
                || !cx.ui.look.animations)
        {
            let full = Rect::new(x, y + 2., pitch, line_h - 4.);
            let bar = match v.cursor {
                0 => Rect { w: 2., ..full },
                1 => full,
                _ => Rect::new(x, y + line_h - 3., pitch, 2.),
            };
            if !focused {
                cx.ui.p.stroke_rect(full, 1., 1., t.term_cursor);
            } else {
                cx.ui.p.rect(bar, 0.7, Paint::Solid(t.term_cursor));
                if v.cursor == 1
                    && let Some(ch) = edit.text.chars().nth(edit.cursor)
                {
                    let mut buffer = [0; 4];
                    cx.ui.p.text(
                        Vec2::new(x, y),
                        &style,
                        ch.encode_utf8(&mut buffer),
                        v.paper.color(t),
                    );
                }
            }
        }
        if let Some((query, hit)) = mode {
            let l = cx.settings.language;
            let hint = hit.unwrap_or(if query.text.is_empty() {
                l.text("Введите часть команды · Esc", "Type a command · Esc")
            } else {
                l.text("Нет совпадений · Esc", "No matches · Esc")
            });
            let y = origin + (base + input_rows) as f32 * line_h;
            let hint: String = hint.chars().take(width).collect();
            cx.ui.p.text(layout.pos(y, 0), &style, &hint, t.term_dim);
        }
        cx.ui.pop_clip();
        menu
    }
}

struct Grid {
    x: f32,
    pitch: f32,
    style: TextStyle,
    width: usize,
    marks: bool,
}

impl Grid {
    fn pos(&self, y: f32, column: usize) -> Vec2 {
        Vec2::new(self.x + column as f32 * self.pitch, y)
    }
    fn highlight(&self, cx: &mut AppCx, y: f32, col: usize, width: usize, color: crate::Color) {
        cx.ui.p.rect(
            Rect::new(
                self.pos(y, col).x,
                y,
                width as f32 * self.pitch,
                self.style.line,
            ),
            2.,
            Paint::Solid(color),
        );
    }
    fn prefix(&self, cx: &mut AppCx, y: f32, label: &str, n: usize, from: usize) {
        if from >= n {
            return;
        }
        let t = cx.ui.theme;
        let width = self.width;
        let user = label.chars().position(|c| c == ':').unwrap_or(n);
        let name_ink = if label.starts_with("root@node:") { t.term_red } else { t.term_green };
        if from == 0 && self.marks {
            cx.ui.p.rect(
                Rect::new(self.x - 9., y + self.style.line * 0.5 - 2., 4., 4.),
                2.,
                Paint::Solid(t.term_blue),
            );
        }
        for (a, b, color) in [
            (0, user, name_ink),
            (user, user + 1, t.term_dim),
            (user + 1, n.saturating_sub(3), t.term_blue),
            (n.saturating_sub(3), n, t.term_dim),
        ] {
            let l = from.max(a);
            let r = (from + width).min(b);
            if l >= r {
                continue;
            }
            let part: String = label.chars().skip(l).take(r - l).collect();
            cx.ui
                .p
                .text(self.pos(y, l - from), &self.style, &part, color);
        }
    }
}
