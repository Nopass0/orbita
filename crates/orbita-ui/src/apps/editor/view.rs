//! Панель вкладок, подтверждения и видимая часть документа.

use super::{AppCx, EditorApp, Newline, Prompt};
use crate::anim::Ease;
use crate::geom::{Radii, Rect, Vec2};
use crate::gfx::Paint;
use crate::icons::Icon;
use crate::input::Key;
use crate::tokens::{motion, text};
use crate::ui::{ButtonKind, ButtonSize, CursorKind, id2};
use alloc::{format, string::String};
use orbita_abi::shell_actions as sdk;

pub(super) fn tool(cx: &mut AppCx, id: &str, rect: Rect, icon: Icon, hint: &str) -> bool {
    let response = cx.ui.icon_button(cx.id(id), rect, icon, false);
    if response.hovered {
        cx.ui.cursor = CursorKind::Hand;
        cx.ui.show_tooltip(hint, rect);
    }
    response.clicked
}

pub(super) fn button(cx: &mut AppCx, id: &str, rect: Rect, label: &str, kind: ButtonKind) -> bool {
    cx.ui
        .button(cx.id(id), rect, label, kind, ButtonSize::Sm, None)
        .clicked
}

impl EditorApp {
    pub(in crate::apps) fn title_bar(&mut self, cx: &mut AppCx, row: Rect) {
        self.header = true;
        if self.prompt.is_none() {
            self.tab_strip(cx, row);
        }
    }

    pub(super) fn tab_strip(&mut self, cx: &mut AppCx, row: Rect) {
        let t = cx.ui.theme;
        let lang = cx.settings.language;
        let d = cx.ui.views.editor;
        let phone = cx.ui.touch;
        let step = if phone { 44. } else { 36. };
        let min = if phone { 146. } else { 126. };
        let (rail, add) = row.split_right(step);
        let overflow = self.tabs.len() as f32 * min > rail.w;
        let (rail, arrows) = rail.split_right(if overflow { 2. * step } else { 0. });
        let count = ((rail.w / min) as usize).max(1).min(self.tabs.len());
        let first = self
            .active
            .saturating_sub(count / 2)
            .min(self.tabs.len() - count);
        let width = (rail.w / count as f32).min(if phone {
            d.tab_width.max(222.)
        } else {
            d.tab_width
        });
        let page = d.page.color(t);
        let mut close = None;
        for i in first..first + count {
            let tab = &self.tabs[i];
            let id = id2(cx.id("tab"), tab.number);
            let r = Rect::new(
                rail.x + (i - first) as f32 * width,
                rail.y,
                width - 4.0,
                rail.h,
            );
            let (label, cross) = r.split_right(if phone { 44. } else { 33. });
            let click = cx.ui.interact(id, label);
            let fade = cx.ui.hover_t(id, click.hovered);
            let active = cx.ui.anim(
                id2(id, 1),
                if self.active == i { 1.0 } else { 0.0 },
                motion::FAST,
                Ease::Soft,
            );
            let fill = t.stroke_subtle.fade(fade).mix(page, active);
            let rect = if phone { r.inset_xy(1., 3.) } else { r };
            let corners = if phone {
                Radii::all(d.tab_radius)
            } else {
                Radii::top(d.tab_radius)
            };
            cx.ui.p.rect(rect, corners, Paint::Solid(fill));
            if active < 0.999 && i + 1 != self.active && i + 1 < first + count {
                cx.ui.p.rect(
                    Rect::new(r.right() + 1., r.y + 10., 1., r.h - 20.),
                    0.5,
                    Paint::Solid(t.stroke_default.fade(1. - active)),
                );
            }
            let ink = t.ink_muted.mix(t.ink, active.max(fade));
            if click.hovered {
                cx.ui.cursor = CursorKind::Hand;
                if let Some(path) = &tab.path {
                    cx.ui.show_tooltip(path, label);
                }
            }
            let (symbol, name) = label.split_left(30.0);
            if tab.dirty {
                cx.ui.p.rect(
                    symbol.center_box(8.0, 8.0),
                    4.0,
                    Paint::Solid(t.accent_line),
                );
            } else {
                cx.ui.icon(
                    if tab.read_only {
                        Icon::ILock
                    } else {
                        Icon::IFile
                    },
                    symbol.center_box(15.0, 15.0),
                    ink.mix(t.accent_text, active),
                );
            }
            let mut caption = tab.name(lang);
            if cx.ui.p.measure(&text::LABEL_13, &caption) > name.w {
                if let Some((stem, ext)) =
                    caption.rsplit_once('.').filter(|(_, ext)| ext.len() <= 8)
                {
                    let suffix = format!("….{ext}");
                    let budget = name.w - cx.ui.p.measure(&text::LABEL_13, &suffix);
                    let mut end = 0;
                    for (offset, ch) in stem.char_indices() {
                        let next = offset + ch.len_utf8();
                        if cx.ui.p.measure(&text::LABEL_13, &stem[..next]) > budget {
                            break;
                        }
                        end = next;
                    }
                    caption = format!("{}{suffix}", &stem[..end]);
                }
            }
            cx.ui.p.text_in(name, &text::LABEL_13, &caption, ink, 0.0);
            if click.clicked {
                self.active = i;
            }
            let hit = if phone {
                cross
            } else {
                cross.center_box(26., 26.)
            };
            let remove = cx.ui.interact(id2(id, 2), hit);
            let a = cx.ui.hover_t(id2(id, 2), remove.hovered);
            cx.ui.p.rect(
                cross.center_box(24., 24.),
                6.,
                Paint::Solid(t.stroke_default.fade(a)),
            );
            cx.ui.icon(Icon::IClose, cross.center_box(14., 14.), ink);
            if remove.hovered {
                cx.ui.cursor = CursorKind::Hand;
                cx.ui.show_tooltip(
                    lang.text("Закрыть вкладку · Ctrl+W", "Close tab · Ctrl+W"),
                    cross,
                );
            }
            if remove.clicked {
                close = Some(i);
            }
        }
        if phone {
            let x = cx.ui.anim(
                cx.id("current-tab"),
                (self.active - first) as f32 * width,
                motion::BASE,
                Ease::Out,
            );
            let x = x.min((count - 1) as f32 * width);
            cx.ui.p.rect(
                Rect::new(
                    rail.x + x + width * 0.35,
                    rail.bottom() - 4.,
                    width * 0.30,
                    2.,
                ),
                1.,
                Paint::Solid(t.accent_line),
            );
        }

        if overflow {
            let (prev, next) = arrows.split_left(step);
            if tool(
                cx,
                "previous",
                prev,
                Icon::IChevL,
                lang.text("Назад · Ctrl+Shift+Tab", "Previous · Ctrl+Shift+Tab"),
            ) {
                self.cycle(true);
            }
            if tool(
                cx,
                "next",
                next,
                Icon::IChevR,
                lang.text("Далее · Ctrl+Tab", "Next · Ctrl+Tab"),
            ) {
                self.cycle(false);
            }
        }
        let add = if overflow {
            add
        } else {
            Rect::new(rail.x + count as f32 * width, add.y, add.w, add.h)
        };
        if tool(
            cx,
            "new",
            add,
            Icon::IPlus,
            lang.text("Новая вкладка · Ctrl+T", "New tab · Ctrl+T"),
        ) {
            self.open_tab(None, cx.sys);
        }
        if let Some(index) = close {
            self.close_tab(index, cx);
        }
    }

    pub(super) fn toolbar(&mut self, cx: &mut AppCx, rect: Rect) {
        let d = cx.ui.views.editor;
        let t = cx.ui.theme;
        let l = cx.settings.language;
        let phone = cx.ui.touch;
        let compact = phone || rect.w < 448.;
        let mut keys = [""; 9];
        let mut n = 0;
        if compact {
            for i in d.phone.iter() {
                keys[n] = sdk::EDITOR_PHONE[i];
                n += 1;
            }
        } else {
            for i in d.tools.iter() {
                keys[n] = sdk::EDITOR_TOOLS[i];
                n += 1;
            }
        }
        let page = d.page.color(t);
        let depth = cx.ui.accessory_depth(d.action_glass);
        cx.ui.p.rect(
            rect,
            0.,
            Paint::Solid(if phone { d.surface.color(t) } else { page }),
        );
        let bottom = if phone && d.bottom {
            rect.y
        } else {
            rect.bottom() - 1.
        };
        if depth <= 0.002 {
            cx.ui.p.rect(
                Rect::new(rect.x, bottom, rect.w, 1.),
                0.,
                Paint::Solid(t.stroke_subtle),
            );
        }
        let row = rect.inset_xy(if phone { 8. } else { 9. }, 0.);
        let size = if phone { 48. } else { 36. };
        let mut widths = [0.; 9];
        let mut sum = 0.;
        let mut spacer = None;
        for (i, &key) in keys[..n].iter().enumerate() {
            let width = match key {
                "file" => cx.ui.p.measure(&text::BODY_MD, l.text("Файл", "File")) + 22.,
                "edit" => cx.ui.p.measure(&text::BODY_MD, l.text("Правка", "Edit")) + 22.,
                "view" => cx.ui.p.measure(&text::BODY_MD, l.text("Вид", "View")) + 22.,
                "space" => {
                    spacer = Some(i);
                    0.
                }
                "save" if !compact && rect.w > 525. => {
                    cx.ui
                        .p
                        .measure(&text::LABEL_13, l.text("Сохранить", "Save"))
                        + 32.
                }
                _ => size,
            };
            widths[i] = width;
            sum += width;
        }
        if let Some(i) = spacer {
            widths[i] = (row.w - sum).max(0.);
        }
        let factor = (row.w / sum.max(1.)).min(1.);
        if depth > 0.002 {
            cx.ui.p.fresh_lenses();
            let base = d.surface.color(t);
            if let Some(at) = spacer.filter(|&i| widths[i] >= 10.) {
                let left = widths[..at].iter().sum::<f32>();
                let right = widths[at + 1..n].iter().sum::<f32>();
                cx.ui
                    .accessory_group(Rect::new(row.x, row.y, left, row.h), base, depth);
                cx.ui.accessory_group(
                    Rect::new(row.right() - right, row.y, right, row.h),
                    base,
                    depth,
                );
            } else {
                cx.ui
                    .accessory_group(Rect::new(row.x, row.y, sum.min(row.w), row.h), base, depth);
            }
        }
        let mut x = row.x;
        for (i, &key) in keys[..n].iter().enumerate() {
            let w = widths[i] * factor;
            let slot = Rect::new(x, row.y, w, row.h);
            x += w;
            if key == "space" {
                continue;
            }
            let label = match key {
                "file" => l.text("Файл", "File"),
                "edit" => l.text("Правка", "Edit"),
                "view" => l.text("Вид", "View"),
                "save" if !compact && rect.w > 525. => l.text("Сохранить", "Save"),
                _ => "",
            };
            let valid = self.enabled(key);
            let id = id2(cx.id("editor-tools"), crate::ui::id(key));
            let click = if valid {
                cx.ui.interact(id, slot)
            } else {
                Default::default()
            };
            let a = cx.ui.hover_t(id, click.hovered);
            if click.hovered {
                cx.ui.cursor = CursorKind::Hand;
                if label.is_empty() {
                    let hint = match key {
                        "undo" => l.text("Отменить · Ctrl+Z", "Undo · Ctrl+Z"),
                        "redo" => l.text("Повторить · Ctrl+Y", "Redo · Ctrl+Y"),
                        "save" => l.text("Сохранить · Ctrl+S", "Save · Ctrl+S"),
                        "open" => l.text("Открыть · Ctrl+O", "Open · Ctrl+O"),
                        "find" => l.text("Найти · Ctrl+F", "Find · Ctrl+F"),
                        _ => l.text("Другие команды", "More commands"),
                    };
                    cx.ui.show_tooltip(hint, slot);
                }
            }
            let strong = key == "save" && self.dirty;
            let neutral = if strong {
                t.accent_soft
            } else {
                t.stroke_subtle.fade(0.)
            };
            let press = if depth > 0.002 {
                cx.ui.accessory_contact(id, slot, click.down)
            } else if click.down {
                1.
            } else {
                0.
            };
            let k = if phone {
                press.clamp(0., 1.)
            } else {
                a.max(press) * 0.72
            };
            let fill = neutral.mix(
                if strong {
                    t.accent_soft
                } else {
                    t.stroke_default
                },
                k,
            );
            let r = slot.center_box(w - 4., (slot.h - 6.).min(if phone { 40. } else { 30. }));
            let r = if depth > 0.002 {
                r.inset(1. + 1.4 * press)
            } else {
                r
            };
            cx.ui
                .p
                .rect(r, if phone { r.h * 0.5 } else { 7. }, Paint::Solid(fill));
            let ink = if !valid {
                t.ink.fade(0.30)
            } else if key == "save" || phone {
                t.accent_text
            } else {
                t.ink
            };
            if label.is_empty() {
                let pressed = depth > 0.002 && press.abs() > 0.001;
                if pressed {
                    cx.ui
                        .p
                        .push_transform(slot.center(), 1. - 0.11 * press, Vec2::ZERO);
                }
                self.glyph(cx, key, slot, ink);
                if pressed {
                    cx.ui.p.pop_transform();
                }
            } else {
                cx.ui.p.text_in(
                    slot,
                    if key == "save" {
                        &text::LABEL_13
                    } else {
                        &text::BODY_MD
                    },
                    label,
                    ink,
                    0.5,
                );
            }
            if click.clicked {
                if matches!(key, "file" | "edit" | "view" | "options") {
                    self.popup(cx, key, Vec2::new(slot.x, slot.bottom()));
                } else {
                    self.command(cx, key);
                }
            }
        }
    }

    fn glyph(&self, cx: &mut AppCx, key: &str, slot: Rect, ink: crate::Color) {
        let side = if cx.ui.touch { 21. } else { 17. };
        let r = slot.center_box(side, side);
        let paint = Paint::Solid(ink);
        match key {
            "find" => cx.ui.icon(Icon::ISearch, r, ink),
            "open" => cx.ui.icon(Icon::IFolder, r, ink),
            "undo" | "redo" => {
                let point = |x: f32, y: f32| {
                    Vec2::new(
                        r.x + (if key == "undo" { x } else { 20. - x }) * side / 20.,
                        r.y + y * side / 20.,
                    )
                };
                cx.ui.p.polyline(
                    &[point(7., 2.), point(2., 7.), point(7., 12.)],
                    false,
                    1.6,
                    0.,
                    paint,
                    r,
                );
                cx.ui.p.polyline(
                    &[
                        point(2., 7.),
                        point(12., 7.),
                        point(14., 7.3),
                        point(16., 8.3),
                        point(17.2, 10.),
                        point(17.8, 12.),
                        point(18., 17.),
                    ],
                    false,
                    1.6,
                    0.,
                    paint,
                    r,
                );
            }
            "save" => {
                cx.ui.p.stroke_rect(r.inset(1.), 3., 1.6, ink);
                cx.ui.p.stroke_rect(
                    Rect::new(r.x + side * 0.25, r.y + 1., side * 0.5, side * 0.32),
                    1.5,
                    1.4,
                    ink,
                );
                cx.ui.p.stroke_rect(
                    Rect::new(
                        r.x + side * 0.21,
                        r.y + side * 0.56,
                        side * 0.58,
                        side * 0.44 - 1.,
                    ),
                    1.7,
                    1.4,
                    ink,
                );
            }
            _ => {
                cx.ui.p.stroke_rect(r, side / 2., 1.5, ink);
                for n in -1..=1 {
                    cx.ui.p.rect(
                        Rect::new(r.center().x - 1. + n as f32 * 4., r.center().y - 1., 2., 2.),
                        1.,
                        paint,
                    );
                }
            }
        }
    }

    pub(super) fn prompt_ui(&mut self, cx: &mut AppCx, bar: Rect) {
        let lang = cx.settings.language;
        let id = cx.id("document-path");
        let focused = cx.focused && !cx.ui.keys_taken && cx.ui.popup.is_none();
        let escape = focused && cx.ui.input.pressed(Key::Escape);
        let enter = focused && cx.ui.input.pressed(Key::Enter);
        let (caption, actions) = bar.split_top(32.0);
        let (actions, cancel) = actions.inset_xy(0.0, 5.0).split_right(78.0);
        if escape
            || button(
                cx,
                "cancel",
                cancel,
                lang.text("Отмена", "Cancel"),
                ButtonKind::Neutral,
            )
        {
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
                let label = format!(
                    "{}   {}",
                    lang.text("Сохранить изменения?", "Save changes?"),
                    self.name(lang)
                );
                cx.ui
                    .p
                    .text_in(caption, &text::TITLE_SM, &label, t.ink, 0.0);
                let (_, drop) = actions.split_right(128.0);
                let discard = button(
                    cx,
                    "discard",
                    drop,
                    lang.text("Не сохранять", "Discard"),
                    ButtonKind::Danger,
                ) || (focused && cx.ui.input.ctrl('d'));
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
                let action = if *save_as {
                    lang_save
                } else {
                    lang.text("Открыть", "Open")
                };
                let label = format!("{}   ·   {}", action, self.directory());
                cx.ui
                    .p
                    .text_in(caption, &text::LABEL_13, &label, t.ink_muted, 0.0);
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

    pub(super) fn status(&mut self, cx: &mut AppCx, rect: Rect) {
        let d = cx.ui.views.editor;
        let t = cx.ui.theme;
        let l = cx.settings.language;
        let phone = cx.ui.touch;
        let bar = rect.inset_xy(16., 0.);
        if !phone {
            cx.ui.p.rect(
                Rect::new(rect.x, rect.y, rect.w, 1.),
                0.,
                Paint::Solid(t.stroke_subtle),
            );
        }
        if let Some(msg) = &self.message {
            cx.ui.p.text_in(bar, &text::BODY_SM, msg, t.danger, 0.);
            return;
        }
        if self.read_only {
            cx.ui.p.text_in(
                bar,
                &text::BODY_SM,
                l.text("Файл не является текстом UTF-8", "Not a UTF-8 text file"),
                t.warning,
                0.,
            );
            return;
        }
        if self.reading() {
            let how = l.text("Режим чтения", "Reading view");
            let status = if phone || bar.w < 340. {
                format!("Markdown  ·  {}%", 100 + self.prefs.zoom)
            } else {
                format!("Markdown  ·  {how}  ·  Ctrl+M")
            };
            cx.ui
                .p
                .text_in(bar, &text::LABEL_SM, &status, t.ink_muted, 0.);
            return;
        }
        let mut labels: [String; 5] = Default::default();
        let mut widths = [0.; 5];
        let mut left = 0.;
        let mut right = 0.;
        let mut compact = false;
        for key in d.status.iter() {
            let label = match sdk::EDITOR_STATUS[key] {
                "position" if phone || bar.w < 390. => {
                    format!("{} : {}", self.cur.0 + 1, self.cur.1 + 1)
                }
                "position" => format!(
                    "{} {},  {} {}",
                    l.text("Стр.", "Ln"),
                    self.cur.0 + 1,
                    l.text("стлб.", "Col"),
                    self.cur.1 + 1
                ),
                "count" => format!("{} {}", self.flow.count(), l.text("зн.", "chars")),
                "zoom" => format!("{}%", 100 + self.prefs.zoom),
                "ending" => String::from(match self.newline {
                    Newline::Crlf => "CRLF",
                    Newline::Lf => "LF",
                    Newline::Cr => "CR",
                }),
                _ => String::from(if self.bom { "UTF-8 BOM" } else { "UTF-8" }),
            };
            let w = cx.ui.p.measure(&text::LABEL_SM, &label) + 28.;
            if key < 2 {
                left += w;
            } else {
                right += w;
            }
            widths[key] = w;
            labels[key] = label;
        }
        if left + right > bar.w + 28. {
            for key in [2, 3, 1, 4] {
                if left + right <= bar.w + 28. {
                    break;
                }
                if key < 2 {
                    left -= widths[key];
                } else {
                    right -= widths[key];
                }
                widths[key] = 0.;
            }
            compact = true;
        }
        let mut a = bar.x - 14.;
        let mut b = bar.right() + 14. - right;
        for key in d.status.iter() {
            let w = widths[key];
            if w <= 0. {
                continue;
            }
            let x = if key < 2 { &mut a } else { &mut b };
            let pos = *x;
            let hit = Rect::new(pos, bar.y, w, bar.h);
            let start = if key < 2 {
                bar.x - 14.
            } else {
                bar.right() + 14. - right
            };
            if pos > start && !compact {
                cx.ui.p.rect(
                    Rect::new(pos, bar.center().y - 6., 1., 12.),
                    0.,
                    Paint::Solid(t.stroke_default),
                );
            }
            *x += w;
            let mut color = t.ink_muted;
            if key == 0 || key == 2 {
                let action = if key == 0 { "line" } else { "reset" };
                let resp = cx.ui.interact(cx.id(action), hit);
                if resp.hovered {
                    cx.ui.cursor = CursorKind::Hand;
                    color = t.accent_text;
                    cx.ui.show_tooltip(
                        if key == 0 {
                            l.text("Перейти к строке", "Go to line")
                        } else {
                            l.text("Сбросить масштаб", "Actual size")
                        },
                        hit,
                    );
                }
                if resp.clicked && self.prompt.is_none() {
                    self.command(cx, action);
                }
            }
            cx.ui
                .p
                .text_in(hit, &text::LABEL_SM, &labels[key], color, 0.5);
        }
    }
}
