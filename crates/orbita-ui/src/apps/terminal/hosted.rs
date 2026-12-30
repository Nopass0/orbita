//! Standalone SDK terminal panel. Ordinary windows keep the multi-tab
//! canvas. The two paths use the same command, history and entry model.
use super::*;
use crate::{apps::hosted::Panel, color::Color, tokens::TextStyle};

#[derive(Clone, Copy)]
pub(in crate::apps) enum Action {
    Older,
    Newer,
    Search,
    Clear,
    Find,
    Folder,
    Bottom,
}

pub(super) fn mount() -> Panel<Action> {
    Panel::new(
        include_str!("../../../../../assets/ui/terminal/layout.html"),
        include_str!("../../../../../assets/ui/terminal/style.css"),
        &[
            ("terminal.older", Action::Older),
            ("terminal.newer", Action::Newer),
            ("terminal.search", Action::Search),
            ("terminal.clear", Action::Clear),
            ("terminal.find", Action::Find),
            ("terminal.folder", Action::Folder),
            ("terminal.bottom", Action::Bottom),
        ],
    )
}

impl Session {
    pub(super) fn output(&mut self, text: &str, tone: Tone) {
        self.lines.push(Line {
            text: String::from(text),
            tone,
            cwd: String::new(),
        });
    }

    // Only the original command entered in this window may reach a privileged
    // service. A worker can select a compatible operation, never supply a script.
    pub(super) fn apply_reply(&mut self, request: &str, response: &str, cx: &mut AppCx) {
        use orbita_sdk::view::workspace::split;
        if let Some(path) = request.strip_prefix("start\n") {
            if response == "ready" && path.starts_with('/') && !path.chars().any(char::is_control) {
                self.cwd = String::from(path);
            } else {
                self.output(&format!("Каталог недоступен: {path}"), Tone::Error);
            }
            return;
        }
        if let Some(query) = request.strip_prefix("reverse\n") {
            if let Some(search) = self.search.as_mut()
                && let Some(command) = search.accept(query, response, &self.history)
            {
                self.input.set(command);
                self.history.cancel();
                self.search = None;
            }
            return;
        }
        if request.starts_with("complete\n") {
            if let Some(hint) = completion::finish(&mut self.input, &self.cwd, request, response) {
                self.output(&hint, Tone::Dim);
                self.trim_scrollback();
            }
            return;
        }
        let ("execute", line) = split(request) else {
            return;
        };
        self.record_prompt(line);
        let line = line.trim();
        let (cmd, args) = line.split_once(' ').unwrap_or((line, ""));
        let (action, value) = split(response);
        match action {
            "close" if cmd == "exit" => cx.requests.push(Request::CloseSelf),
            "launch" if cmd == "open" && args.trim() == value => self.launch(value, cx.requests),
            "edit" if matches!(cmd, "edit" | "nano" | "vim") && args.trim() == value => {
                self.edit(value, cx.requests)
            }
            "notify" if cmd == "notify" && args.trim() == value => Self::notify(value, cx.requests),
            "output" => {
                for text in value.lines() {
                    self.output(text, classify(text));
                }
            }
            "empty" if line.is_empty() => {}
            "desktop" => {
                if let Some(lines) = Desktop::shell_command(cx.settings, line) {
                    for text in lines {
                        self.output(&text, Tone::Ok);
                    }
                }
            }
            "interpreter" => self.run_command(line, cx.sys, cx.settings, cx.requests, None),
            _ => self.output("error: invalid terminal response", Tone::Error),
        }
        self.trim_scrollback();
    }

    fn launch(&mut self, rest: &str, requests: &mut Vec<Request>) {
        match AppKind::from_key(rest.split(' ').next().unwrap_or("")) {
            Some(k) => {
                let arg = rest.split_once(' ').map(|(_, value)| String::from(value));
                requests.push(Request::Open(k, arg));
                self.output(&format!("ok: открыто «{}»", k.title()), Tone::Ok);
            }
            None => self.output("error: неизвестное приложение (files, terminal, editor, settings, calculator, browser, images, video)", Tone::Error),
        }
    }

    fn notify(rest: &str, requests: &mut Vec<Request>) {
        let text = if rest.is_empty() {
            "Тестовое уведомление"
        } else {
            rest
        };
        requests.push(Request::Notify(Notice::new("Терминал", text, Status::Info)));
    }

    fn edit(&self, rest: &str, requests: &mut Vec<Request>) {
        let path = if rest.starts_with('/') {
            String::from(rest)
        } else {
            crate::system::join_path(&self.cwd, rest)
        };
        requests.push(Request::Open(AppKind::Editor, Some(path)));
    }

    fn toggle_find(&mut self) {
        if let Some(f) = self.sdk_find.take() {
            (self.scroll, self.follow) = f.original;
        } else {
            self.search = None;
            self.output_selection = None;
            self.sdk_find = Some(worker_find::Find::new(self.scroll, self.follow));
        }
    }

    pub(super) fn find_frame(
        &mut self,
        input: &crate::FrameInput,
        clipboard: &mut crate::clipboard::Clipboard,
    ) -> bool {
        let start = input.ctrl('f');
        if start && self.sdk_find.is_none() {
            self.toggle_find();
        }
        let Some(find) = &mut self.sdk_find else {
            return false;
        };
        if let Some(k) = input.keys.iter().rev().find(|k| k.key == Key::Enter) {
            self.search_enter_held = k.down;
        }
        if input.pressed(Key::Escape) {
            self.toggle_find();
        } else {
            find.update(input, clipboard, &self.lines);
        }
        true
    }

    /// Рисует терминал.
    pub(super) fn draw_hosted(&mut self, cx: &mut AppCx, body: Rect, panel: &mut Panel<Action>) {
        #[cfg(feature = "system")]
        let handled = self.question_keys(cx);
        #[cfg(not(feature = "system"))]
        let handled = false;
        if !handled && let Some((request, response)) = self.remote.as_mut().and_then(|r| r.received()) {
            self.apply_reply(&request, &response, cx);
        }
        let t = cx.ui.theme;
        let keyboard = !handled && !self.awaiting_answer() && self.installing.is_none()
            && self.program.is_none()
            && cx.focused
            && !cx.ui.keys_taken
            && cx.ui.popup.is_none();
        let found = keyboard && self.find_frame(&cx.ui.input, &mut cx.ui.clipboard);
        let lang = cx.settings.language;
        panel.active("find", self.sdk_find.is_some());
        panel.active("search", self.search.is_some());
        panel.text(
            "find",
            self.sdk_find.as_ref().map_or_else(
                || String::from(lang.text("Найти в выводе · Ctrl+F", "Find in output · Ctrl+F")),
                |find| find.label(lang.text("Введите текст · Esc", "Type to find · Esc")),
            ),
        );
        let workspace = panel.draw_panel(cx, body);
        let style = workspace.style;
        let area = workspace.rect;
        if let Some(action) = panel.take() && !handled && !self.awaiting_answer() {
            self.output_selection = None;
            match action {
                Action::Find => self.toggle_find(),
                Action::Folder => cx
                    .requests
                    .push(Request::Open(AppKind::Files, Some(self.cwd.clone()))),
                Action::Bottom => {
                    self.sdk_find = None;
                    self.follow = true;
                }
                Action::Older | Action::Newer if self.sdk_find.is_some() => {
                    self.sdk_find
                        .as_mut()
                        .unwrap()
                        .step(matches!(action, Action::Older));
                }
                Action::Older => {
                    self.follow = true;
                    self.search = None;
                    self.history.older(&mut self.input);
                }
                Action::Newer => {
                    self.follow = true;
                    self.search = None;
                    self.history.newer(&mut self.input);
                }
                Action::Search => {
                    self.follow = true;
                    self.sdk_find = None;
                    self.search = if self.search.is_some() {
                        None
                    } else {
                        Some(HistorySearch::default())
                    };
                }
                Action::Clear => {
                    self.sdk_find = None;
                    self.lines.clear();
                    self.follow = true;
                }
            }
        }
        let line_h = style.line;
        // Ввод.
        if keyboard && !found {
            let input = cx.ui.input.clone();
            if !input.text.is_empty()
                || input.keys.iter().any(|k| {
                    k.down
                        && matches!(
                            k.key,
                            Key::Up | Key::Down | Key::Enter | Key::Tab | Key::Backspace
                        )
                })
            {
                self.follow = true;
            }
            if !self.search_frame(&input, &mut cx.ui.clipboard) {
                for k in &input.keys {
                    if !k.down {
                        continue;
                    }
                    match k.key {
                        Key::Up if !k.mods.ctrl && !k.mods.alt && !k.mods.logo && !k.mods.shift => {
                            self.history.older(&mut self.input);
                        }
                        Key::Down
                            if !k.mods.ctrl && !k.mods.alt && !k.mods.logo && !k.mods.shift =>
                        {
                            self.history.newer(&mut self.input);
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
                        Key::Home if k.mods.ctrl => {
                            self.scroll = 0.;
                            self.follow = false;
                        }
                        Key::End if k.mods.ctrl => self.follow = true,
                        _ => {}
                    }
                }
                let tab = completion::pressed(&input);
                let mut edit_input = input;
                edit_input
                    .keys
                    .retain(|k| !(k.mods.ctrl && matches!(k.key, Key::Home | Key::End)));
                if tab {
                    edit_input.keys.retain(|key| key.key != Key::Enter);
                }
                if let Some(line) = self.edit_frame(&edit_input, &mut cx.ui.clipboard) {
                    let (sys, settings, reqs) =
                        (&mut *cx.sys, &mut *cx.settings, &mut *cx.requests);
                    self.run(&line, sys, settings, reqs);
                } else if tab {
                    self.complete_prompt(cx.sys);
                }
            }
        }
        if keyboard {
            cx.ui.keys_taken = true;
        }

        // Раскладка: строки → визуальные строки с переносом по ширине.
        let char_w = cx.ui.p.measure(&style, "M");
        let cols = math::max(10.0, math::floor(area.w / char_w)) as usize;
        let mode = self.search.as_ref().map(|s| s.display(&self.history));
        let prompt_text = if self.awaiting_answer() {
            String::from("? ")
        } else if mode.is_some() {
            String::from("Поиск: ")
        } else if let Some(name) = self.principal.as_deref() {
            user_prompt(&self.cwd, name)
        } else {
            prompt(&self.cwd)
        };
        let edit = mode.map_or(&self.input, |(query, _)| query);
        let rows = &mut self.rows;
        rows.clear();
        for (i, l) in self.lines.iter().enumerate() {
            let full_len = l.text.chars().count()
                + if l.tone == Tone::Prompt {
                    prompt_len(&l.cwd)
                } else {
                    0
                };
            if full_len == 0 {
                rows.push((i, 0, 0));
                continue;
            }
            let mut s = 0;
            while s < full_len {
                let e = (s + cols).min(full_len);
                rows.push((i, s, e));
                s = e;
            }
        }
        let plen = prompt_text.chars().count();
        let input_len = plen + edit.text.chars().count();
        let input_rows = input_len / cols + 1;
        let content_h = (rows.len() + input_rows + usize::from(mode.is_some())) as f32 * line_h;
        let max = math::max(0.0, content_h - area.h);
        // Start at the last reachable row so the first wheel delta survives clamping.
        if self.follow {
            self.scroll = max;
        }
        if let Some(row) = self.sdk_find.as_mut().and_then(|f| f.reveal_row(rows)) {
            self.scroll = (row as f32 * line_h - (area.h - line_h) * 0.5).clamp(0., max);
        }
        let id = cx.id("term-scroll");
        let off = cx.ui.scroll(id, area, content_h, &mut self.scroll);
        self.follow = self.scroll >= max - 1.0;
        if mode.is_none() && self.sdk_find.is_none() && cx.focused && cx.ui.popup.is_none() {
            let select = cx.ui.interact(cx.id("term-select"), area);
            if select.hovered {
                cx.ui.cursor = CursorKind::Text;
            }
            if select.pressed || select.down {
                let mouse = cx.ui.mouse;
                let row = math::max(0.0, (mouse.y - area.y + off) / line_h) as usize;
                let col = math::max(0.0, math::round((mouse.x - area.x) / char_w)) as usize;
                if select.pressed {
                    self.dragging_input = row >= rows.len();
                    if !cx.ui.input.mods.shift || self.dragging_input {
                        self.output_selection = None;
                    }
                }
                if self.dragging_input {
                    let hit = selection::input_column(
                        row.saturating_sub(rows.len()),
                        col,
                        cols,
                        plen,
                        self.input.text.chars().count(),
                    );
                    if select.pressed && !cx.ui.input.mods.shift {
                        self.input.anchor = hit;
                    }
                    self.input.cursor = hit;
                } else if let Some(&(line, lo, hi)) =
                    rows.get(row.min(rows.len().saturating_sub(1)))
                {
                    let hit = (
                        line,
                        if row >= rows.len() {
                            hi
                        } else {
                            lo + col.min(hi - lo)
                        },
                    );
                    if let Some(selection) = &mut self.output_selection {
                        selection.cursor = hit;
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
        let input = self
            .search
            .as_ref()
            .map_or(&self.input, |s| s.display(&self.history).0);

        cx.ui.push_clip(
            Rect::new(area.x - 6.0, area.y - 2.0, area.w + 12.0, area.h + 4.0),
            0.0,
        );
        let first = (off / line_h) as usize;
        let visible = (area.h / line_h) as usize + 2;
        let selection = self
            .sdk_find
            .as_ref()
            .and_then(worker_find::Find::hit)
            .or(self.output_selection);
        for (vi, (li, s, e)) in rows.iter().enumerate().skip(first).take(visible) {
            let y = area.y + vi as f32 * line_h - off;
            let l = &self.lines[*li];
            if let Some((a, b)) = selection.and_then(|sel| sel.row(*li, *s, *e)) {
                cx.ui.p.rect(
                    Rect::new(
                        area.x + (a - s) as f32 * char_w,
                        y,
                        (b - a) as f32 * char_w,
                        line_h,
                    ),
                    2.0,
                    Paint::Solid(t.term_selection),
                );
            }
            if l.tone == Tone::Prompt {
                let p = prompt(&l.cwd);
                draw_prompt_row(
                    cx,
                    &l.text,
                    &p,
                    *s,
                    *e,
                    Vec2::new(area.x, y),
                    &style,
                    workspace.ink,
                );
            } else {
                let seg = char_range(&l.text, *s, *e);
                let c = match l.tone {
                    Tone::Normal | Tone::Prompt | Tone::AccountPrompt(_) | Tone::Fields(..) => workspace.ink,
                    Tone::Heading => t.term_blue,
                    Tone::Dim => t.term_dim,
                    Tone::Error => t.term_red,
                    Tone::Ok => t.term_green,
                    Tone::Warn => t.term_yellow,
                };
                cx.ui.p.text(Vec2::new(area.x, y), &style, seg, c);
            }
        }
        // Строка ввода с приглашением и курсором-блоком.
        let base_row = rows.len();
        let query = mode.map(|_| format!("{prompt_text}{}", input.text));
        let (a, b) = (
            input.cursor.min(input.anchor),
            input.cursor.max(input.anchor),
        );
        for r in visible_input_rows(base_row, input_rows, first, visible) {
            let y = area.y + (base_row + r) as f32 * line_h - off;
            let s = r * cols;
            let e = ((r + 1) * cols).min(input_len);
            let lo = s.max(plen + a);
            let hi = e.min(plen + b);
            if lo < hi {
                cx.ui.p.rect(
                    Rect::new(
                        area.x + (lo - s) as f32 * char_w,
                        y,
                        (hi - lo) as f32 * char_w,
                        line_h,
                    ),
                    2.0,
                    Paint::Solid(t.term_selection),
                );
            }
            if s <= e {
                if let Some(query) = &query {
                    cx.ui.p.text(
                        Vec2::new(area.x, y),
                        &style,
                        char_range(query, s, e),
                        workspace.ink,
                    );
                } else {
                    draw_prompt_row(
                        cx,
                        &input.text,
                        &prompt_text,
                        s,
                        e,
                        Vec2::new(area.x, y),
                        &style,
                        workspace.ink,
                    );
                }
            }
        }
        let cur = plen + input.cursor;
        let cy = area.y + (base_row + cur / cols) as f32 * line_h - off;
        let cx_ = area.x + (cur % cols) as f32 * char_w;
        if self.sdk_find.is_some() {
            cx.ui.pop_clip();
            return;
        }
        if cx.focused
            && mode.is_none()
            && self.output_selection.is_none()
            && let Some(suffix) = self.history.suggestion(input)
        {
            let hint = char_range(suffix, 0, cols - cur % cols);
            cx.ui.p.text(Vec2::new(cx_, cy), &style, hint, t.term_dim);
        }
        if cx.focused {
            let blink = (cx.ui.now / 1.1).fract_f() < 0.56 || !cx.ui.look.animations;
            // The desktop's idle heartbeat advances the blink phase.
            if blink {
                cx.ui.p.rect(
                    Rect::new(cx_, cy + 3.0, char_w, line_h - 5.0),
                    1.0,
                    Paint::Solid(t.term_cursor),
                );
                if let Some(ch) = input.text.chars().nth(input.cursor) {
                    let mut b = [0u8; 4];
                    cx.ui.p.text(
                        Vec2::new(cx_, cy),
                        &style,
                        ch.encode_utf8(&mut b),
                        t.term_bg,
                    );
                }
            }
        } else {
            cx.ui.p.stroke_rect(
                Rect::new(cx_, cy + 3.0, char_w, line_h - 5.0),
                1.0,
                1.5,
                t.term_cursor,
            );
        }
        if let Some((query, hit)) = mode {
            let hint = hit.unwrap_or(if query.text.is_empty() {
                "Введите часть команды · Esc: отменить"
            } else {
                "Нет совпадений · Esc: отменить"
            });
            let visible: String = hint.chars().take(cols).collect();
            let y = area.y + (base_row + input_rows) as f32 * line_h - off;
            cx.ui
                .p
                .text(Vec2::new(area.x, y), &style, &visible, t.term_dim);
        }
        cx.ui.pop_clip();
    }
}

/// Рисует фрагмент `[s, e)` строки «приглашение + команда» с подсветкой:
/// пользователь — зелёный, путь — синий, `$` — приглушённый.
fn draw_prompt_row(
    cx: &mut AppCx,
    command: &str,
    prompt: &str,
    s: usize,
    e: usize,
    pos: Vec2,
    style: &TextStyle,
    ink: Color,
) {
    let t = cx.ui.theme;
    let char_w = cx.ui.p.measure(style, "M");
    let user_end = prompt
        .find(':')
        .map(|b| prompt[..b].chars().count())
        .unwrap_or(0);
    let path_end = prompt.chars().count().saturating_sub(3);
    let plen = prompt.chars().count();
    let spans = [
        (0, user_end, t.term_green),
        (user_end, user_end + 1, t.term_dim),
        (user_end + 1, path_end, t.term_blue),
        (path_end, plen, t.term_dim),
        (plen, usize::MAX, ink),
    ];
    for (a, b, c) in spans {
        let a2 = a.max(s);
        let b2 = b.min(e);
        if a2 >= b2 {
            continue;
        }
        let seg = if a2 >= plen {
            char_range(command, a2 - plen, b2 - plen)
        } else {
            char_range(prompt, a2, b2)
        };
        cx.ui.p.text(
            Vec2::new(pos.x + (a2 - s) as f32 * char_w, pos.y),
            style,
            seg,
            c,
        );
    }
}
