//! Inert Markdown preview. The only application action it can emit is an
//! explicit click on a validated HTTP(S) link. There is no HTML, script,
//! file loader or image fetch in this path.
mod layout;
mod paint;

use super::{AppCx, EditorApp, Key, Rect, view::tool};
use crate::{geom::Vec2, gfx::Paint, icons::Icon, tokens::text, ui::id2};
use alloc::{boxed::Box, format, string::String};

pub(super) fn extension(ext: &str) -> bool {
    ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown")
}

#[derive(Default)]
pub(super) struct Reader {
    active: bool,
    scroll: f32,
    viewport: f32,
    page: Option<Box<layout::Page>>,
    copied: Option<(usize, f64)>,
}

impl Reader {
    pub(super) fn new(path: Option<&str>, existing: bool) -> Self {
        Self {
            active: existing
                && path
                    .and_then(|p| p.rsplit_once('.'))
                    .is_some_and(|(_, ext)| extension(ext)),
            ..Self::default()
        }
    }

    pub(super) fn key(&mut self, key: Key) {
        match key {
            Key::Home => self.scroll = 0.,
            Key::End => self.scroll = self.page.as_ref().map_or(0., |p| p.height),
            Key::Up => self.scroll -= 48.,
            Key::Down => self.scroll += 48.,
            Key::PageUp => self.scroll -= self.viewport * 0.9,
            Key::PageDown | Key::Space => self.scroll += self.viewport * 0.9,
            _ => (),
        }
    }
}

impl EditorApp {
    pub(super) fn markdown(&self) -> bool {
        !self.hosted && !self.read_only && self.syntax() == Some(super::syntax::Syntax::Markdown)
    }

    pub(super) fn reading(&self) -> bool {
        self.reader.active && self.markdown() && self.search.mode.is_none()
    }

    pub(super) fn switch_reader(&mut self, cx: &mut AppCx, active: bool) {
        if !self.markdown() {
            return;
        }
        if active {
            self.end_find(cx);
        }
        self.reader.active = active;
        self.reader.copied = None;
        self.reveal_cursor = !active;
        if !active {
            self.reader.page = None;
        }
    }

    pub(super) fn markdown_toolbar(&mut self, cx: &mut AppCx, rect: Rect) {
        let d = cx.ui.views.editor;
        let l = cx.settings.language;
        let t = cx.ui.theme;
        let phone = cx.ui.touch;
        let step = if phone { 44. } else { 36. };
        let base = if phone { d.surface } else { d.page };
        cx.ui.p.rect(rect, 0., Paint::Solid(base.color(t)));
        let row = rect.inset_xy(9., 0.);
        if !self.reading() {
            if row.w < 620. {
                let (commands, preview) = rect.split_right(step + 6.);
                self.toolbar(cx, commands);
                if tool(
                    cx,
                    "md-preview",
                    preview,
                    Icon::IBook,
                    l.text("Читать · Ctrl+M", "Read · Ctrl+M"),
                ) {
                    self.switch_reader(cx, true);
                }
            } else {
                let (mode, commands) = row.split_left(d.reader_switch);
                self.mode_button(cx, mode);
                self.toolbar(cx, commands);
            }
            return;
        }
        // Omit optional commands before reducing the width of the mode
        // selector. Hidden commands are also present in the overflow menu.
        let mut widths = [0.; 7];
        for i in d.reader.iter() {
            widths[i] = match orbita_abi::shell_actions::EDITOR_READER[i] {
                "mode" => d.reader_switch,
                "space" => 0.,
                "reset" => 58.,
                _ => step,
            };
        }
        let mut used = widths.iter().sum::<f32>();
        for optional in [["reset", ""], ["find", ""], ["larger", "smaller"]] {
            if used <= row.w {
                break;
            }
            for i in d.reader.iter() {
                if optional.contains(&orbita_abi::shell_actions::EDITOR_READER[i]) {
                    used -= widths[i];
                    widths[i] = 0.;
                }
            }
        }
        widths[0] = (widths[0] - (used - row.w).max(0.)).max(0.);
        widths[1] = (row.w - used).max(0.);
        let mut x = row.x;
        for i in d.reader.iter() {
            let w = widths[i];
            if w <= 0. {
                continue;
            }
            let slot = Rect::new(x, row.y, w, row.h);
            x += w;
            let key = orbita_abi::shell_actions::EDITOR_READER[i];
            let (icon, hint) = match key {
                "mode" => {
                    self.mode_button(cx, slot);
                    continue;
                }
                "space" => continue,
                "options" => (Icon::IMore, l.text("Другие команды", "More actions")),
                "find" => (
                    Icon::ISearch,
                    l.text("Найти в исходном тексте", "Find in source"),
                ),
                "smaller" => (Icon::IMinus, l.text("Уменьшить", "Zoom out")),
                "larger" => (Icon::IPlus, l.text("Увеличить", "Zoom in")),
                "reset" => {
                    let scale = format!("{}%", 100 + self.prefs.zoom);
                    cx.ui
                        .p
                        .text_in(slot, &text::LABEL_13, &scale, t.ink_muted, 0.5);
                    if cx.ui.interact(cx.id("md-scale"), slot).clicked {
                        self.command(cx, "reset");
                    }
                    continue;
                }
                _ => continue,
            };
            if tool(cx, key, slot, icon, hint) {
                if key == "options" {
                    self.popup(cx, key, Vec2::new(slot.x, slot.bottom()));
                } else {
                    self.command(cx, key);
                }
            }
        }
        let edge = if phone && d.bottom {
            rect.y
        } else {
            rect.bottom() - 1.
        };
        cx.ui.p.rect(
            Rect::new(rect.x, edge, rect.w, 1.),
            0.,
            Paint::Solid(t.stroke_subtle),
        );
    }

    fn mode_button(&mut self, cx: &mut AppCx, slot: Rect) {
        let l = cx.settings.language;
        let mode = slot.center_box(
            slot.w,
            (slot.h - 6.).clamp(1., if cx.ui.touch { 40. } else { 32. }),
        );
        let mut edit = usize::from(!self.reading());
        if cx.ui.segmented(
            cx.id("md-mode"),
            mode,
            &[l.text("Читать", "Read"), l.text("Править", "Edit")],
            &mut edit,
        ) {
            self.switch_reader(cx, edit == 0);
        }
    }

    pub(super) fn markdown_page(&mut self, cx: &mut AppCx, area: Rect) -> bool {
        if area.w < 1. || area.h < 1. {
            return true;
        }
        let d = cx.ui.views.editor;
        let pad = if area.w < 520. {
            self.appearance(cx.ui).pad
        } else {
            d.reader_inset
        };
        let width = (area.w - pad * 2.).clamp(1., d.reader_width);
        let size = (self.appearance(cx.ui).style.size * d.reader_size).clamp(12., 36.);
        let key = (width, size, self.generation, cx.settings.language);
        let enabled = self.prompt.is_none() && cx.focused;
        let doc = &mut self.tabs[self.active];
        if doc.reader.page.as_ref().is_none_or(|page| page.key != key) {
            let Some(page) = layout::Page::compose(&doc.lines, key, &mut cx.ui.p.fonts) else {
                doc.message = Some(String::from(cx.settings.language.text(
                    "Документ слишком большой для чтения с разметкой",
                    "This document is too large for preview",
                )));
                doc.reader.active = false;
                doc.reader.page = None;
                return false;
            };
            doc.reader.page = Some(Box::new(page));
        }
        let page = doc.reader.page.as_ref().unwrap();
        let base = cx.ui.views.editor.page.color(cx.ui.theme);
        cx.ui.p.rect(area, 0., Paint::Solid(base));
        let offset = cx.ui.scroll(
            id2(cx.id("md-scroll"), doc.number),
            area,
            page.height,
            &mut doc.reader.scroll,
        );
        doc.reader.viewport = area.h;
        let start = Vec2::new(area.x + (area.w - width) * 0.5, area.y - offset);
        cx.ui.push_clip(area, 0.);
        page.paint(
            cx,
            start,
            area,
            doc.number,
            &doc.lines,
            enabled,
            &mut doc.reader.copied,
        );
        cx.ui.pop_clip();
        true
    }
}

#[cfg(test)]
mod tests;
