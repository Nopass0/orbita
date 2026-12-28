//! A package-controlled SDK surface for the editor. Text, undo and
//! incremental workspace synchronization live in the current Document.
use super::{AppCx, EditorApp, Key, Prompt, Rect, Request, SystemPort};
use crate::{
    apps::hosted::Panel,
    geom::{Radii, Vec2},
    gfx::Paint,
    math,
    tokens::text,
    ui::{CursorKind, FloatExt},
};
use alloc::{format, string::String};

#[derive(Clone, Copy, PartialEq)]
pub(in crate::apps) enum Action {
    Save,
}

pub(super) fn mount(path: Option<&str>) -> Panel<Action> {
    let mut panel = Panel::new(
        include_str!("../../../../../assets/ui/editor/layout.html"),
        include_str!("../../../../../assets/ui/editor/style.css"),
        &[("editor.save", Action::Save)],
    );
    if let Some(path) = path {
        panel.text("path", crate::apps::terminal::short_path(path));
    }
    panel
}

impl EditorApp {
    pub(in crate::apps) fn hosted(path: Option<&str>, sys: &mut dyn SystemPort) -> Self {
        Self {
            hosted: true,
            ..Self::new(path, sys)
        }
    }

    pub(in crate::apps) fn is_hosted(&self) -> bool {
        self.hosted
    }

    /// Рисует редактор.
    pub(super) fn draw_hosted(&mut self, cx: &mut AppCx, body: Rect) {
        let saved = self.remote.as_mut().and_then(|r| r.received())
            .is_some_and(|(request, reply)| self.apply_reply(cx, &request, &reply));
        if self.prompt.is_some() {
            // Ctrl+W may arrive before or after Ctrl+S starts the write. The
            // prompt records the pending close. Honor even a same-frame cancel.
            self.prompt_ui(cx, Rect { h: 48., ..body }.inset_xy(10., 0.));
            if saved && !self.transfer.saving && let Some(Prompt::Close { window }) = self.prompt {
                self.prompt = None;
                if window {
                    cx.requests.push(Request::CloseSelf);
                } else {
                    self.close_tab(self.active, cx);
                }
            }
            return;
        }
        let t = cx.ui.theme;
        let old_cursor = self.cur;
        let mut save_requested = false;
        let mut close_requested = false;

        // Клавиатура.
        if cx.focused && !cx.ui.keys_taken && cx.ui.popup.is_none() {
            if !cx.ui.input.keys.is_empty() || !cx.ui.input.text.is_empty() {
                if self.transfer.deferred.len() < 128 {
                    self.transfer.deferred.push_back(cx.ui.input.clone());
                } else {
                    self.message = Some(String::from("Input queue full"));
                }
            }
            while !self.transfer.loading
                && let Some(input) = self.transfer.deferred.pop_front()
            {
                let mut save_frame = false;
                for k in input.keys.iter().filter(|k| k.down) {
                    match k.key {
                        Key::Char('s') if k.mods.ctrl => save_frame = true,
                        Key::Char('e') if k.mods.ctrl && !k.mods.alt => {
                            self.command(cx, "share-text")
                        }
                        Key::Char('w') if k.mods.ctrl && !k.mods.alt => close_requested = true,
                        Key::Char('a') if k.mods.ctrl => {
                            let last = self.lines.len() - 1;
                            self.anchor = Some((0, 0));
                            self.cur = (last, self.line_len(last));
                        }
                        Key::Char('v') if k.mods.ctrl => self.insert(cx.ui.clipboard.text()),
                        Key::Char('c' | 'x') if k.mods.ctrl => {
                            if self
                                .copy_selection(&mut cx.ui.clipboard, k.key == Key::Char('x'))
                                .is_err()
                            {
                                self.message = Some(String::from("выделение больше 64 КиБ"));
                            }
                        }
                        Key::Enter => self.insert("\n"),
                        Key::Tab if !k.mods.alt && !k.mods.ctrl => self.insert("    "),
                        Key::Backspace => self.erase(true),
                        Key::Delete => self.erase(false),
                        Key::Left | Key::Right | Key::Up | Key::Down | Key::Home | Key::End => {
                            self.navigate(k.key, k.mods.shift, k.mods.ctrl);
                        }
                        _ => {}
                    }
                }
                // The platform has already filtered text when it was typed. The
                // frame can end with Ctrl held after collecting ordinary letters.
                if !input.text.is_empty() {
                    let typed: String = input.text.chars().filter(|c| !c.is_control()).collect();
                    if !typed.is_empty() {
                        self.insert(&typed);
                    }
                }
                // Later frames queued during load can already contain new edits.
                if save_frame {
                    self.save(cx, None);
                    save_requested = true;
                }
            }
            cx.ui.keys_taken = true;
        }
        if close_requested {
            // The shell checks for unsaved changes after the whole input
            // batch, including text that arrived just before the shortcut.
            cx.requests.push(Request::CloseSelf);
        }

        let language = cx.settings.language;
        let mut status = format!(
            "{} {}, {} {} · {} {} · UTF-8",
            language.text("строка", "line"),
            self.cur.0 + 1,
            language.text("столбец", "column"),
            self.cur.1 + 1,
            self.lines.len(),
            language.text("строк", "lines"),
        );
        if let Some(message) = &self.message {
            status.push_str(" · ");
            status.push_str(message);
        }
        if let Some(path) = &self.tabs[self.active].path {
            self.panel
                .text("path", crate::apps::terminal::short_path(path));
        }
        self.panel.text("status", status);
        let workspace = self.panel.draw_panel(cx, body);
        let area = workspace.rect;
        let style = workspace.style;
        if self.panel.take() == Some(Action::Save) && !save_requested && !self.transfer.loading {
            self.save(cx, None);
        }
        let gutter = 52.0;
        let text_area = Rect::new(
            area.x + gutter,
            area.y + 8.0,
            area.w - gutter - 12.0,
            area.h - 16.0,
        );
        let line_h = style.line;
        let char_w = cx.ui.p.measure(&style, "M");

        // Клик ставит курсор.
        let tid = cx.id("text");
        let resp = cx.ui.interact(tid, area);
        if resp.hovered {
            cx.ui.cursor = CursorKind::Text;
        }
        let content_h = self.lines.len() as f32 * line_h + 8.0;
        let sid = cx.id("scroll");
        // Let the user scroll away from the caret until the next edit or
        // navigation. Snapping on every idle frame used to undo the wheel.
        if self.cur != old_cursor {
            let cy = self.cur.0 as f32 * line_h;
            if cy < self.scroll {
                self.scroll = cy;
            } else if cy + line_h > self.scroll + text_area.h {
                self.scroll = cy + line_h - text_area.h;
            }
        }
        let off = cx.ui.scroll(sid, text_area, content_h, &mut self.scroll);
        if resp.pressed || resp.down {
            let m = cx.ui.mouse;
            let l = math::clamp(
                ((m.y - text_area.y + off) / line_h) as f32,
                0.0,
                (self.lines.len() - 1) as f32,
            ) as usize;
            let c = math::max(0.0, math::round((m.x - text_area.x) / char_w)) as usize;
            let col = c.min(self.line_len(l));
            self.move_to((l, col), !resp.pressed || cx.ui.input.mods.shift);
        }

        cx.ui.push_clip(area, workspace.radius);
        let first = (off / line_h) as usize;
        let visible = (text_area.h / line_h) as usize + 2;
        let selection = self.selection();
        for (i, line) in self.lines.iter().enumerate().skip(first).take(visible) {
            let y = text_area.y + i as f32 * line_h - off;
            let is_cur = i == self.cur.0;
            if is_cur && cx.focused {
                cx.ui.p.rect(
                    Rect::new(area.x, y, area.w, line_h),
                    Radii::ZERO,
                    Paint::Solid(t.accent_soft.percent(0.45)),
                );
            }
            if let Some(((first, from), (last, to))) = selection {
                if i >= first && i <= last {
                    let lo = if first == i { from } else { 0 };
                    let hi = if last == i {
                        to
                    } else {
                        line.chars().count() + 1
                    };
                    if lo < hi {
                        let x = text_area.x + lo as f32 * char_w;
                        cx.ui.p.rect(
                            Rect::new(x, y, (hi - lo) as f32 * char_w, line_h),
                            Radii::ZERO,
                            Paint::Solid(t.accent_soft.percent(0.95)),
                        );
                    }
                }
            }
            let num = format!("{}", i + 1);
            let nc = if is_cur { t.ink } else { t.ink_faint };
            cx.ui.p.text_in(
                Rect::new(area.x, y, gutter - 14.0, line_h),
                &text::MONO_SM,
                &num,
                nc,
                1.0,
            );
            cx.ui
                .p
                .text(Vec2::new(text_area.x, y), &style, line, workspace.ink);
        }
        if cx.focused {
            let blink = (cx.ui.now / 1.1).fract_f() < 0.56 || !cx.ui.look.animations;
            // FramePacer already wakes idle windows for caret blinking.
            if blink {
                let x = text_area.x + self.cur.1 as f32 * char_w;
                let y = text_area.y + self.cur.0 as f32 * line_h - off;
                cx.ui.p.rect(
                    Rect::new(x, y + 2.0, 2.0, line_h - 4.0),
                    1.0,
                    Paint::Solid(t.accent_text),
                );
            }
        }
        cx.ui.pop_clip();
    }
}
