//! Window-level controls shared by the desktop title bar and phone tab row.
use super::{AppCx, AppKind, Key, Rect, Request, Session, TerminalApp, Vec2, short_path, text};
use crate::{
    anim::Ease,
    apps::ShellDesign,
    geom::Radii,
    gfx::Paint,
    icons::Icon,
    input::{KeyEvent, Modifiers},
    tokens::motion,
    ui::{CursorKind, MenuItem, Ui, id2},
};
use alloc::{format, string::String, vec::Vec};
use orbita_abi::shell_actions as sdk;

const TAB_LIMIT: usize = 12;
#[derive(Clone, Copy)]
pub(super) enum Action {
    Command(&'static str),
    Switch(u64),
}

pub(super) fn button(cx: &mut AppCx, id: u64, r: Rect, icon: Icon, hint: &str) -> bool {
    let clicked = cx.ui.icon_button(id, r, icon, false);
    if clicked.hovered {
        cx.ui.cursor = CursorKind::Hand;
        cx.ui.show_tooltip(hint, r);
    }
    clicked.clicked
}

impl TerminalApp {
    pub(in crate::apps) fn header_width(&self, ui: &Ui, room: f32) -> Option<f32> {
        let v = ui.views.terminal;
        (v.header && !ui.touch && room >= 280.).then(|| {
            (v.tab_width * self.sessions.len() as f32 + v.tools.iter().len() as f32 * 34. + 8.)
                .min(room - 54.)
        })
    }

    pub(in crate::apps) fn title_bar(&mut self, cx: &mut AppCx, row: Rect) {
        self.header = true;
        self.tab_strip(cx, row);
    }

    fn activate(&mut self, cx: &mut AppCx, i: usize) {
        self.active = i;
        #[cfg(feature = "system")]
        self.reset_question_keys();
        self.ctrl_latch = false;
        self.dragging_input = false;
        self.find.focus = self.find.open;
        self.last_input = cx.ui.now;
        cx.ui.focus = None;
    }

    pub(super) fn close_session(&mut self, cx: &mut AppCx, i: usize) {
        self.sessions[i].cancel_download(cx.sys);
        if self.sessions.len() == 1 {
            self.cancel_programs();
            cx.requests.push(Request::CloseSelf);
            return;
        }
        self.sessions.remove(i);
        let at = if i < self.active {
            self.active - 1
        } else {
            self.active.min(self.sessions.len() - 1)
        };
        self.activate(cx, at);
    }

    pub(super) fn action(&mut self, cx: &mut AppCx, key: &str) {
        if self.awaiting_answer() && matches!(key, "clear" | "history" | "paste" | "find") {
            return;
        }
        match key {
            "new" => {
                if self.sessions.len() >= TAB_LIMIT {
                    let lang = cx.settings.language;
                    cx.notify(super::Notice::new(
                        lang.text("Терминал", "Terminal"),
                        lang.text(
                            "Открыто 12 вкладок. Создайте ещё одно окно.",
                            "12 tabs open. Open another window.",
                        ),
                        super::Status::Warning,
                    ));
                    return;
                }
                let tab = Session::new(self.next_id, Some(&self.cwd), cx.sys);
                self.next_id += 1;
                self.sessions.push(tab);
                self.activate(cx, self.sessions.len() - 1);
            }
            "window" => cx
                .requests
                .push(Request::Open(AppKind::Terminal, Some(self.cwd.clone()))),
            "close" => self.close_session(cx, self.active),
            "find" => {
                self.search = None;
                let selected = self.output_selection.and_then(|sel| sel.text(&self.lines));
                self.find.begin(selected);
            }
            "history" => {
                self.find.open = false;
                cx.ui.focus = None;
                self.send_key(cx, Key::Char('r'), true, false)
            }
            "copy" => self.send_key(cx, Key::Char('c'), true, true),
            "paste" => self.send_key(cx, Key::Char('v'), true, false),
            "select" => {
                if let Some(last) = self.lines.last() {
                    let plen = if last.tone == super::Tone::Prompt {
                        super::prompt(&last.cwd).chars().count()
                    } else {
                        0
                    };
                    self.output_selection = Some(super::selection::OutputSelection {
                        anchor: (0, 0),
                        cursor: (self.lines.len() - 1, plen + last.text.chars().count()),
                    });
                }
            }
            "clear" => {
                self.lines.clear();
                self.output_selection = None;
                self.follow = true;
            }
            "larger" => self.zoom = (self.zoom + 10).min(100),
            "smaller" => self.zoom = (self.zoom - 10).max(-30),
            "reset" => self.zoom = 0,
            "style" => cx
                .requests
                .push(Request::AppDesign(AppKind::Terminal, ShellDesign::Edit)),
            _ => {}
        }
    }

    fn send_key(&mut self, cx: &mut AppCx, key: Key, ctrl: bool, shift: bool) {
        let mods = Modifiers {
            ctrl,
            shift,
            ..Default::default()
        };
        cx.ui.input.keys.push(KeyEvent {
            key,
            down: true,
            mods,
        });
    }

    pub(super) fn shortcuts(&mut self, cx: &mut AppCx) {
        if !cx.focused || cx.ui.keys_taken || cx.ui.popup.is_some() {
            return;
        }
        if let Some(i) = cx.ui.take_popup_result(cx.id("term-menu")) {
            match self.actions.get(i).copied() {
                Some(Action::Command(key)) => self.action(cx, key),
                Some(Action::Switch(id)) => {
                    if let Some(at) = self.sessions.iter().position(|s| s.id == id) {
                        self.activate(cx, at)
                    }
                }
                None => {}
            }
        }
        if self.ctrl_latch && !cx.ui.input.text.is_empty() {
            self.ctrl_latch = false;
            if let Some(c) = cx
                .ui
                .input
                .text
                .chars()
                .next()
                .filter(char::is_ascii_alphabetic)
            {
                cx.ui.input.text.clear();
                self.send_key(cx, Key::Char(c.to_ascii_lowercase()), true, false);
            }
        }
        let Some(k) = cx
            .ui
            .input
            .keys
            .iter()
            .find(|k| k.down && k.mods.ctrl && !k.mods.alt && !k.mods.logo)
            .copied()
        else {
            return;
        };
        let action = match k.key {
            Key::Char('t') => "new",
            Key::Char('n') if k.mods.shift => "window",
            Key::Char('w') => "close",
            Key::Char('f') => "find",
            Key::Char('=' | '+') => "larger",
            Key::Char('-') => "smaller",
            Key::Char('0') => "reset",
            Key::Tab | Key::PageUp | Key::PageDown => {
                let len = self.sessions.len();
                let prev = k.key == Key::PageUp || (k.key == Key::Tab && k.mods.shift);
                self.activate(cx, (self.active + if prev { len - 1 } else { 1 }) % len);
                ""
            }
            Key::Char(c @ '1'..='9') if k.mods.shift => {
                let i = (c as usize - '1' as usize).min(self.sessions.len() - 1);
                self.activate(cx, i);
                ""
            }
            _ => return,
        };
        self.action(cx, action);
        cx.ui.keys_taken = true;
    }

    pub(super) fn menu(&mut self, cx: &mut AppCx, at: Vec2) {
        let mut items = Vec::new();
        let l = cx.settings.language;
        self.actions.clear();
        for i in cx.ui.views.terminal.menu.iter() {
            let key = sdk::TERMINAL_MENU[i];
            let (label, icon, kbd) = match key {
                "new" => (
                    l.text("Новая вкладка", "New tab"),
                    Some(Icon::IPlus),
                    "Ctrl T",
                ),
                "window" => (
                    l.text("Новое окно", "New window"),
                    Some(Icon::ITerminal),
                    "Ctrl Shift N",
                ),
                "close" => (
                    l.text("Закрыть вкладку", "Close tab"),
                    Some(Icon::IClose),
                    "Ctrl W",
                ),
                "history" => (
                    l.text("История команд", "Command history"),
                    Some(Icon::IClock),
                    "Ctrl R",
                ),
                "find" => (
                    l.text("Поиск по выводу", "Find in output"),
                    Some(Icon::ISearch),
                    "Ctrl F",
                ),
                "clear" => (
                    l.text("Очистить экран", "Clear screen"),
                    Some(Icon::ITrash),
                    "Ctrl L",
                ),
                "copy" => (
                    l.text("Копировать", "Copy"),
                    Some(Icon::ICopy),
                    "Ctrl Shift C",
                ),
                "paste" => (l.text("Вставить", "Paste"), Some(Icon::IFile), "Ctrl V"),
                "select" => (
                    l.text("Выделить весь вывод", "Select all output"),
                    Some(Icon::IList),
                    "",
                ),
                "larger" => (l.text("Увеличить", "Zoom in"), Some(Icon::IPlus), "Ctrl +"),
                "smaller" => (
                    l.text("Уменьшить", "Zoom out"),
                    Some(Icon::IMinus),
                    "Ctrl -",
                ),
                "reset" => (l.text("Масштаб 100%", "Actual size"), None, "Ctrl 0"),
                "style" => (
                    l.text("Править HTML и CSS", "Edit HTML and CSS"),
                    Some(Icon::ICode),
                    "",
                ),
                _ => continue,
            };
            let mut item = MenuItem::new(label, icon);
            if !kbd.is_empty() && !cx.ui.touch {
                item = item.kbd(kbd);
            }
            item.disabled = match key {
                "new" => self.sessions.len() >= TAB_LIMIT,
                "copy" => {
                    self.output_selection.and_then(|s| s.range()).is_none()
                        && self.input.anchor == self.input.cursor
                }
                "clear" | "select" => self.lines.is_empty(),
                "larger" => self.zoom == 100,
                "smaller" => self.zoom == -30,
                _ => false,
            };
            items.push(item);
            self.actions.push(Action::Command(key));
        }
        if self.sessions.len() > 1 {
            for (i, s) in self.sessions.iter().enumerate() {
                let caption = format!("{}    {}", i + 1, short_path(&s.cwd));
                let label = cx.ui.p.ellipsize(&text::LABEL_13, &caption, 206.);
                items.push(MenuItem::new(&label, Some(Icon::ITerminal)).checked(i == self.active));
                self.actions.push(Action::Switch(s.id));
            }
        }
        cx.ui.open_popup(cx.id("term-menu"), at, 246., items)
    }

    pub(super) fn tab_strip(&mut self, cx: &mut AppCx, row: Rect) {
        let d = cx.ui.views.terminal;
        let phone = cx.ui.touch;
        let theme = cx.ui.theme;
        let lang = cx.settings.language;
        let step = if phone { 42. } else { 34. };
        let row = row.inset_xy(if phone { 6. } else { 0. }, 0.);
        let controls = d
            .tools
            .iter()
            .filter(|&i| sdk::TERMINAL_TABS[i] != "find" || row.w >= 298.);
        let (rail, mut tools) = row.split_right(
            (d.tools.iter().len() - usize::from(row.w < 298. && d.tools.contains(1))) as f32 * step
                + 4.,
        );
        let min = if phone { 105. } else { 122. };
        let count = ((rail.w / min) as usize).clamp(1, self.sessions.len());
        let width = (rail.w / count as f32).min(d.tab_width);
        self.first = self
            .first
            .min(self.sessions.len() - count)
            .min(self.active)
            .max((self.active + 1).saturating_sub(count));
        let mut chosen = None;
        let mut close = None;
        for (index, s) in self
            .sessions
            .iter()
            .enumerate()
            .skip(self.first)
            .take(count)
        {
            let id = id2(cx.id("term-tab"), s.id);
            let r = Rect::new(
                rail.x + (index - self.first) as f32 * width,
                rail.y,
                width - 3.,
                rail.h,
            );
            let r = if phone { r.inset_xy(0., 3.) } else { r };
            let (title, cross) = r.split_right(if phone { 39. } else { 32. });
            let resp = cx.ui.interact(id, title);
            let hover = cx.ui.hover_t(id, cx.ui.hovering(r));
            let active = cx.ui.anim(
                id2(id, 1),
                if self.active == index { 1. } else { 0. },
                motion::FAST,
                Ease::Soft,
            );
            let base = d.surface.color(theme);
            let paper = d.paper.color(theme);
            cx.ui.p.rect(
                r,
                if phone {
                    Radii::all(d.radius)
                } else {
                    Radii::top(d.radius)
                },
                Paint::Solid(base.mix(theme.ink, 0.06 * hover).mix(paper, active)),
            );
            if resp.hovered {
                cx.ui.cursor = CursorKind::Hand;
                cx.ui.show_tooltip(&s.cwd, title);
            }
            let ink = theme.ink_muted.mix(theme.ink, active.max(hover));
            let (symbol, name) = title.split_left(if title.w < 78. { 9. } else { 31. });
            if symbol.w > 10. {
                cx.ui.icon(
                    if s.installing.is_some() || s.download.is_some() {
                        Icon::IDownload
                    } else {
                        if s.cwd == "/home/user" {
                            Icon::ITerminal
                        } else {
                            Icon::IFolder
                        }
                    },
                    symbol.center_box(17., 17.),
                    ink.mix(theme.accent_text, active),
                );
            }
            let label = if let Some(n) = s.installing {
                format!("{n}%")
            } else if let Some(job) = &s.program {
                String::from(job.title())
            } else if s.cwd == "/home/user" {
                String::from("Orbita")
            } else {
                String::from(
                    s.cwd
                        .rsplit('/')
                        .next()
                        .filter(|p| !p.is_empty())
                        .unwrap_or("/"),
                )
            };
            let caption = cx.ui.p.ellipsize(&text::LABEL_13, &label, name.w);
            cx.ui.p.text_in(name, &text::LABEL_13, &caption, ink, 0.);
            if resp.clicked {
                chosen = Some(index);
            }
            if button(
                cx,
                id2(id, 2),
                cross.center_box(if phone { 38. } else { 26. }, if phone { 38. } else { 26. }),
                Icon::IClose,
                lang.text("Закрыть вкладку", "Close tab"),
            ) {
                close = Some(index);
            }
            let progress = s.installing.map(|n| f32::from(n) * 0.01)
                .or_else(|| s.download.as_ref()?.fraction());
            if let Some(progress) = progress {
                let p = cx
                    .ui
                    .anim(id2(id, 3), progress, motion::BASE, Ease::Out);
                cx.ui.p.rect(
                    Rect::new(r.x + 8., r.bottom() - 3., (r.w - 16.) * p, 2.),
                    1.,
                    Paint::Solid(theme.accent_line),
                );
            }
        }
        if phone {
            let x = cx
                .ui
                .anim(
                    cx.id("term-indicator"),
                    width * (self.active - self.first) as f32,
                    motion::BASE,
                    Ease::Out,
                )
                .min(width * (count - 1) as f32);
            cx.ui.p.rect(
                Rect::new(
                    rail.x + x + width * 0.33,
                    rail.bottom() - 4.,
                    width * 0.34,
                    2.,
                ),
                1.,
                Paint::Solid(theme.accent_line),
            );
        }
        if let Some(i) = chosen {
            self.activate(cx, i);
        }
        if let Some(i) = close {
            self.close_session(cx, i);
        }
        for i in controls {
            let key = sdk::TERMINAL_TABS[i];
            let (icon, hint) = match key {
                "new" => (Icon::IPlus, lang.text("Новая вкладка", "New tab")),
                "find" => (
                    Icon::ISearch,
                    lang.text("Поиск по выводу", "Find in output"),
                ),
                _ => (
                    Icon::IChevD,
                    lang.text("Вкладки и команды", "Tabs and commands"),
                ),
            };
            let (r, left) = tools.split_left(step);
            tools = left;
            let size = step - 4.;
            if button(
                cx,
                id2(cx.id("term-tool"), i as u64),
                r.center_box(size, size),
                icon,
                hint,
            ) {
                if key == "menu" {
                    self.menu(cx, Vec2::new(r.x, r.bottom()));
                } else {
                    self.action(cx, key);
                }
            }
        }
    }

    pub(super) fn accessory(&mut self, cx: &mut AppCx, row: Rect) {
        let t = cx.ui.theme;
        let d = cx.ui.views.terminal;
        cx.ui.p.rect(row, 0., Paint::Solid(d.surface.color(t)));
        let depth = cx.ui.accessory_depth(d.action_glass);
        let row = row.inset_xy(3., 2.);
        let width = row.w / d.keys.iter().len().max(1) as f32;
        if depth > 0.002 {
            cx.ui.p.fresh_lenses();
            let class = |id: usize| match sdk::TERMINAL_KEYS[id] {
                "esc" | "tab" | "ctrl" => 0,
                "paste" => 2,
                _ => 1,
            };
            let mut first = 0;
            let mut keys = d.keys.iter().enumerate().peekable();
            while let Some((index, key)) = keys.next() {
                if keys
                    .peek()
                    .is_some_and(|&(_, next)| class(next) == class(key))
                {
                    continue;
                }
                let rect = Rect::new(
                    row.x + width * first as f32,
                    row.y - 2.,
                    width * (index + 1 - first) as f32,
                    row.h + 4.,
                );
                cx.ui.accessory_group(rect, d.surface.color(t), depth);
                first = index + 1;
            }
        }
        for (i, index) in d.keys.iter().enumerate() {
            let slot = Rect::new(row.x + i as f32 * width, row.y, width, row.h).inset_xy(1., 1.);
            let key = sdk::TERMINAL_KEYS[index];
            let id = id2(cx.id("term-accessory"), index as u64);
            let resp = cx.ui.interact(id, slot);
            let selected = key == "ctrl" && self.ctrl_latch;
            let active = cx.ui.hover_t(id, resp.down || selected);
            let ink = t.ink.mix(t.accent_text, active);
            let press = if depth > 0.002 {
                cx.ui.accessory_contact(id, slot, resp.down)
            } else {
                0.
            };
            let (face, radius) = if depth > 0.002 {
                let face = slot.inset(2. + press);
                (face, face.h * 0.5)
            } else {
                (slot, 8.)
            };
            cx.ui
                .p
                .rect(face, radius, Paint::Solid(t.accent.fade(0.24 * active)));
            let (label, icon, k) = match key {
                "esc" => ("Esc", None, Key::Escape),
                "tab" => ("Tab", None, Key::Tab),
                "ctrl" => ("Ctrl", None, Key::Escape),
                "left" => ("", Some(Icon::IChevL), Key::Left),
                "right" => ("", Some(Icon::IChevR), Key::Right),
                "up" => ("", Some(Icon::IChevU), Key::Up),
                "down" => ("", Some(Icon::IChevD), Key::Down),
                _ => ("", Some(Icon::IFile), Key::Char('v')),
            };
            if press.abs() > 0.001 {
                cx.ui
                    .p
                    .push_transform(slot.center(), 1. - 0.11 * press, Vec2::ZERO);
            }
            if let Some(ic) = icon {
                cx.ui.icon(ic, slot.center_box(20., 20.), ink)
            } else {
                cx.ui.p.text_in(slot, &text::LABEL_13, label, ink, 0.5);
            }
            if press.abs() > 0.001 {
                cx.ui.p.pop_transform();
            }
            if resp.clicked {
                if key == "ctrl" {
                    self.ctrl_latch = !self.ctrl_latch;
                } else {
                    let ctrl = core::mem::take(&mut self.ctrl_latch) || key == "paste";
                    self.send_key(cx, k, ctrl, false);
                }
            }
        }
    }
}
