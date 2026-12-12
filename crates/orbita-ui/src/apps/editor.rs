//! Редактор: многострочный текст, выделение, буфер обмена и сохранение.

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::AppCx;
use crate::geom::{Radii, Rect, Vec2};
use crate::gfx::Paint;
use crate::input::Key;
use crate::math;
use crate::shell::design_materials::{read_design_file, saved_target};
use crate::shell::{Notice, Status};
use crate::system::SystemPort;
use crate::tokens::{radius, text};
use crate::ui::{ButtonKind, ButtonSize, CursorKind, FloatExt};

mod document;
use document::{Newline, normalize_newlines};

/// Состояние редактора.
pub struct EditorApp {
    /// Путь файла (`None` — новый документ).
    pub path: Option<String>,
    /// Строки текста.
    pub lines: Vec<String>,
    /// Курсор: (строка, символ).
    pub cur: (usize, usize),
    anchor: Option<(usize, usize)>,
    newline: Newline,
    read_only: bool,
    dirty: bool,
    scroll: f32,
    message: Option<String>,
}

impl EditorApp {
    /// Открывает файл (или пустой документ).
    pub fn new(path: Option<&str>, sys: &mut dyn SystemPort) -> EditorApp {
        let mut message = None;
        let mut read_only = false;
        let text = match path {
            Some(p) => match if saved_target(p).is_some() {
                read_design_file(sys, p).map(|data| data.unwrap_or_default())
            } else {
                sys.read_file(p)
            } {
                Ok(bytes) => match String::from_utf8(bytes) {
                    Ok(text) if !text.contains('\0') => text,
                    _ => {
                        message = Some(String::from("не текст UTF-8; запись отключена"));
                        read_only = true;
                        String::new()
                    }
                },
                Err(e) => {
                    read_only = saved_target(p).is_some();
                    message = Some(if read_only { e } else { format!("новый файл ({e})") });
                    String::new()
                }
            },
            None => String::new(),
        };
        let newline = Newline::detect(&text);
        let lines = normalize_newlines(&text).split('\n').map(String::from).collect();
        EditorApp { path: path.map(String::from), lines, cur: (0, 0), anchor: None, newline, read_only, dirty: false, scroll: 0.0, message }
    }

    /// Заголовок окна: имя файла и признак изменений.
    pub fn title(&self) -> String {
        self.title_in(orbita_abi::appearance::Language::Russian)
    }

    /// Localize the caption without modifying the document name or dirty state.
    pub fn title_in(&self, language: orbita_abi::appearance::Language) -> String {
        let name = self.path.as_deref().and_then(|p| p.rsplit('/').next())
            .unwrap_or_else(|| language.text("Без имени", "Untitled"));
        format!("{}{} — {}", name, if self.dirty { " •" } else { "" },
                language.text("Редактор", "Editor"))
    }

    /// Сохраняет документ и показывает результат на панели и в уведомлении.
    fn save(&mut self, cx: &mut AppCx) {
        match self.save_document(cx.sys) {
            Ok(()) => {
                self.message = Some(String::from("сохранено"));
                if let Some(kind) = self.path.as_deref().and_then(saved_target) {
                    cx.requests.push(super::Request::ReloadDesign(kind));
                }
                cx.notify(Notice::new("Файл сохранён", self.path.as_deref().unwrap_or_default(), Status::Success));
            }
            Err(e) => {
                self.message = Some(format!("error: {e}"));
                cx.notify(Notice::new("Не удалось сохранить", &e, Status::Danger));
            }
        }
    }

    /// Рисует редактор.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        let t = cx.ui.theme;
        let style = text::MONO_MD;
        let (main, status) = body.split_bottom(30.0);
        // Панель инструментов.
        let tb = Rect::new(main.x + 16.0, main.y + 2.0, main.w - 32.0, 36.0);
        let bw = cx.ui.button_width("Сохранить", ButtonSize::Sm, false);
        if cx.ui.button(cx.id("save"), Rect::new(tb.right() - bw, tb.y + 4.0, bw, 28.0), "Сохранить", ButtonKind::Primary, ButtonSize::Sm, None).clicked {
            self.save(cx);
        }
        let path = self.path.clone().unwrap_or_else(|| String::from("новый документ"));
        cx.ui.p.text_in(Rect::new(tb.x, tb.y, tb.w - bw - 16.0, tb.h), &text::MONO_SM, &crate::apps::terminal::short_path(&path), t.ink_muted, 0.0);

        let area = Rect::new(main.x + 12.0, tb.bottom() + 6.0, main.w - 24.0, main.bottom() - tb.bottom() - 12.0);
        cx.ui.p.rect(area, radius::LG, Paint::Solid(t.surface_sunken.percent(0.5)));
        let gutter = 52.0;
        let text_area = Rect::new(area.x + gutter, area.y + 8.0, area.w - gutter - 12.0, area.h - 16.0);
        let line_h = style.line;
        let char_w = cx.ui.p.measure(&style, "M");

        // Клавиатура.
        if cx.focused && !cx.ui.keys_taken && cx.ui.popup.is_none() {
            let input = cx.ui.input.clone();
            let mut save_requested = false;
            for k in input.keys.iter().filter(|k| k.down) {
                match k.key {
                    Key::Char('s') if k.mods.ctrl => save_requested = true,
                    Key::Char('a') if k.mods.ctrl => {
                        let last = self.lines.len() - 1;
                        self.anchor = Some((0, 0));
                        self.cur = (last, self.line_len(last));
                    }
                    Key::Char('v') if k.mods.ctrl => self.insert(cx.ui.clipboard.text()),
                    Key::Char('c' | 'x') if k.mods.ctrl => {
                        if self.copy_selection(&mut cx.ui.clipboard, k.key == Key::Char('x')).is_err() {
                            self.message = Some(String::from("выделение больше 64 КиБ"));
                        }
                    }
                    Key::Enter => self.insert("\n"),
                    Key::Tab if !k.mods.alt && !k.mods.ctrl => self.insert("    "),
                    Key::Backspace => self.backspace(),
                    Key::Delete => self.delete(),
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
            if save_requested {
                self.save(cx);
            }
            cx.ui.keys_taken = true;
        }

        // Клик ставит курсор.
        let tid = cx.id("text");
        let resp = cx.ui.interact(tid, area);
        if resp.hovered {
            cx.ui.cursor = CursorKind::Text;
        }
        let content_h = self.lines.len() as f32 * line_h + 8.0;
        let sid = cx.id("scroll");
        // Прокрутка к курсору.
        let cy = self.cur.0 as f32 * line_h;
        if cy < self.scroll {
            self.scroll = cy;
        } else if cy + line_h > self.scroll + text_area.h {
            self.scroll = cy + line_h - text_area.h;
        }
        let off = cx.ui.scroll(sid, text_area, content_h, &mut self.scroll);
        if resp.pressed || resp.down {
            let m = cx.ui.mouse;
            let l = math::clamp(((m.y - text_area.y + off) / line_h) as f32, 0.0, (self.lines.len() - 1) as f32) as usize;
            let c = math::max(0.0, math::round((m.x - text_area.x) / char_w)) as usize;
            self.move_to((l, c.min(self.line_len(l))), !resp.pressed || cx.ui.input.mods.shift);
        }

        cx.ui.push_clip(area, radius::LG);
        let first = (off / line_h) as usize;
        let visible = (text_area.h / line_h) as usize + 2;
        let selection = self.selection();
        for (i, line) in self.lines.iter().enumerate().skip(first).take(visible) {
            let y = text_area.y + i as f32 * line_h - off;
            let is_cur = i == self.cur.0;
            if is_cur && cx.focused {
                cx.ui.p.rect(Rect::new(area.x, y, area.w, line_h), Radii::ZERO, Paint::Solid(t.accent_soft.percent(0.45)));
            }
            if let Some(((first, from), (last, to))) = selection {
                if i >= first && i <= last {
                    let lo = if first == i { from } else { 0 };
                    let hi = if last == i { to } else { line.chars().count() + 1 };
                    if lo < hi {
                        let x = text_area.x + lo as f32 * char_w;
                        cx.ui.p.rect(Rect::new(x, y, (hi - lo) as f32 * char_w, line_h),
                            Radii::ZERO, Paint::Solid(t.accent_soft.percent(0.95)));
                    }
                }
            }
            let num = format!("{}", i + 1);
            let nc = if is_cur { t.ink } else { t.ink_faint };
            cx.ui.p.text_in(Rect::new(area.x, y, gutter - 14.0, line_h), &text::MONO_SM, &num, nc, 1.0);
            cx.ui.p.text(Vec2::new(text_area.x, y), &style, line, t.ink);
        }
        if cx.focused {
            let blink = (cx.ui.now / 1.1).fract_f() < 0.56 || !cx.ui.look.animations;
            cx.ui.anims.mark_active();
            if blink {
                let x = text_area.x + self.cur.1 as f32 * char_w;
                let y = text_area.y + self.cur.0 as f32 * line_h - off;
                cx.ui.p.rect(Rect::new(x, y + 2.0, 2.0, line_h - 4.0), 1.0, Paint::Solid(t.accent_text));
            }
        }
        cx.ui.pop_clip();

        // Строка состояния.
        let st = format!(
            "строка {}, столбец {} · {} строк · UTF-8{}",
            self.cur.0 + 1,
            self.cur.1 + 1,
            self.lines.len(),
            match &self.message {
                Some(m) => format!(" · {m}"),
                None => String::new(),
            }
        );
        cx.ui.p.text_in(Rect::new(status.x + 16.0, status.y, status.w - 32.0, status.h), &text::MONO_SM, &st, t.ink_muted, 0.0);
    }
}

#[cfg(test)]
mod tests;
