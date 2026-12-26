//! A read-only device inspector, compiled only into the hardware test kit.
mod design;
mod inventory;
#[cfg(all(test, feature = "system"))]
mod tests;
mod usb;
mod view;

pub(crate) fn permits(slot: &str, key: &str) -> bool {
    match slot {
        "hardware-groups" => design::GROUPS.contains(&key),
        "hardware-controls" => design::COMMANDS.contains(&key),
        _ => false,
    }
}

use super::{AppCx, AppKind, Request};
use crate::{
    geom::Rect,
    gfx::Paint,
    icons::Icon,
    input::Key,
    tokens::text,
    ui::{ButtonKind, ButtonSize, TextEdit},
};
use alloc::{format, string::String, vec::Vec};
use core::fmt::Write;
use design::{CSS, Design, HTML};
use inventory::{Group, Inventory, PATHS};
use orbita_abi::appearance::Language;

/// Window-local search, expansion and scrolling, with a small cached inventory.
pub struct Hardware {
    design: Design,
    data: Inventory,
    group: Group,
    search: TextEdit,
    query: String,
    filtered: Vec<usize>,
    active: Option<usize>,
    closing: Option<usize>,
    position: f32,
    sidebar: f32,
    checked: Option<f64>,
    stamps: [Option<(u64, u64)>; 4],
    usb: Option<Vec<u8>>,
    viewport: [u32; 2],
    language: Option<Language>,
    message: Option<(&'static str, f64)>,
}

impl Hardware {
    pub(super) fn new() -> Self {
        Self {
            design: Design::parse(HTML, CSS).expect("validated hardware layout"),
            data: Inventory::default(),
            group: Group::All,
            search: TextEdit::default(),
            query: String::new(),
            filtered: Vec::new(),
            active: None,
            closing: None,
            position: 0.,
            sidebar: 0.,
            checked: None,
            stamps: [None; 4],
            usb: None,
            viewport: [0; 2],
            language: None,
            message: None,
        }
    }

    /// Settings can reveal the Bluetooth controllers without authorizing
    /// a query. Preserve the existing view when reopened with no argument.
    pub(crate) fn reveal(&mut self, arg: Option<&str>) {
        if arg == Some("bluetooth") {
            self.group = Group::Usb;
            self.search = TextEdit::new("bluetooth");
            self.query.clear();
            self.active = None;
            self.closing = None;
            self.checked = None;
        }
    }

    fn refresh(&mut self, cx: &mut AppCx, force: bool) {
        let now = cx.ui.now;
        let screen = cx.ui.screen();
        let viewport = [screen.w, screen.h].map(|v| (v * cx.ui.p.scale + 0.5) as u32);
        let language = cx.settings.language;
        let changed = self.viewport != viewport || self.language != Some(language);
        if !force
            && !changed
            && self
                .checked
                .is_some_and(|when| (0.0..1.0).contains(&(now - when)))
        {
            return;
        }
        let first = self.checked.is_none();
        self.checked = Some(now);
        let stamps = PATHS.map(|path| cx.sys.file_stamp(path));
        // Driver snapshots may change without touching the backing file's
        // inode generation. Compare the bounded USB text once per second.
        let usb_changed = usb::current(cx.sys, &mut self.usb);
        if !force && !first && !changed && !usb_changed && self.stamps == stamps {
            return;
        }
        self.stamps = stamps;
        self.viewport = viewport;
        self.language = Some(language);
        let fresh = Inventory::read(cx.sys, language, viewport, self.usb.as_deref());
        self.active = self
            .active
            .and_then(|index| self.data.entries.get(index))
            .and_then(|entry| {
                fresh.entries.iter().position(|next| {
                    next == entry
                        || entry
                            .hci
                            .zip(next.hci)
                            .is_some_and(|((a, _), (b, _))| a == b)
                })
            });
        self.closing = None;
        self.data = fresh;
        self.filtered = self.data.visible(self.group, &self.search.text);
        if force {
            self.message = Some((language.text("Данные обновлены", "Refreshed"), now));
        }
    }

    fn copy(&mut self, cx: &mut AppCx) {
        let mut out = String::new();
        for &index in &self.filtered {
            if self.active.is_some_and(|i| i != index) {
                continue;
            }
            let entry = &self.data.entries[index];
            let _ = writeln!(
                out,
                "{} | {} | {} | {}",
                entry.group.label(cx.settings.language),
                entry.title,
                entry.detail,
                entry.source
            );
        }
        let l = cx.settings.language;
        let note = if out.is_empty() {
            l.text("Нет строк для копирования", "No matching rows")
        } else if cx.ui.clipboard.set_text(&out).is_ok() {
            l.text("Скопировано в буфер", "Copied to clipboard")
        } else {
            l.text(
                "Уточните поиск перед копированием",
                "Narrow your search before copying",
            )
        };
        self.message = Some((note, cx.ui.now));
    }

    fn bar(&mut self, cx: &mut AppCx, area: Rect) {
        let l = cx.settings.language;
        let enabled = cx.focused && cx.ui.popup.is_none();
        let search = cx.id("devices-search");
        if enabled && cx.ui.input.ctrl('f') {
            cx.ui.focus = Some(search);
            self.search.anchor = 0;
            self.search.cursor = self.search.text.chars().count();
        }
        if enabled && cx.ui.input.pressed(Key::Escape) {
            if self.active.is_some() {
                self.expand(cx, None);
            } else {
                self.search = TextEdit::default();
            }
        }
        let mut refresh = enabled && cx.ui.input.pressed(Key::F(5));
        let mut copy = false;
        let mut right = area.right();
        for command in self.design.commands.iter() {
            let (name, icon, label) = match command {
                0 => (
                    "devices-monitor",
                    Icon::ISpeed,
                    l.text("Монитор", "Monitor"),
                ),
                1 => ("devices-copy", Icon::ICopy, l.text("Копировать", "Copy")),
                _ => (
                    "devices-refresh",
                    Icon::IRefresh,
                    l.text("Обновить · F5", "Refresh · F5"),
                ),
            };
            let wide = command == 0 && area.w >= 500.;
            let width = if wide { 120. } else { area.h };
            if right - width < area.x + 64. {
                continue;
            }
            let cell = Rect::new(right - width, area.y, width, area.h);
            let response = if wide {
                cx.ui.button(
                    cx.id(name),
                    cell,
                    label,
                    ButtonKind::Neutral,
                    ButtonSize::Md,
                    Some(icon),
                )
            } else {
                cx.ui.icon_button(cx.id(name), cell, icon, false)
            };
            if !wide && response.hovered {
                cx.ui.show_tooltip(label, cell);
            }
            if response.clicked {
                match command {
                    0 => cx.requests.push(Request::Open(AppKind::Monitor, None)),
                    1 => copy = true,
                    _ => refresh = true,
                }
            }
            right -= width + 5.;
        }
        cx.ui.text_field(
            search,
            Rect::new(area.x, area.y, (right - area.x).max(1.), area.h),
            &mut self.search,
            l.text("Модель, USB, VID или PCI", "Model, USB, VID or PCI"),
            Some(Icon::ISearch),
        );
        self.refresh(cx, refresh);
        if copy {
            self.copy(cx);
        }
    }

    pub(super) fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        let d = self.design;
        if body.w < 138. || body.h < 138. {
            return;
        }
        cx.ui
            .p
            .rect(body, 0., Paint::Solid(d.background.color(cx.ui.theme)));
        let inset = d.inset.min(body.w * 0.05).min(body.h * 0.05);
        let area = body.inset(inset);
        let top = Rect::new(area.x, area.y, area.w, 38.);
        self.bar(cx, top);
        let mut view = Rect::new(
            area.x,
            top.bottom() + d.gap,
            area.w,
            (area.h - top.h - d.gap).max(1.),
        );
        let previous = self.group;
        self.groups(cx, &mut view);
        if self.query != self.search.text || previous != self.group {
            self.query.clone_from(&self.search.text);
            self.filtered = self.data.visible(self.group, &self.query);
            self.active = None;
            self.closing = None;
            self.message = None;
            self.position = 0.;
            cx.ui.reset_scroll(cx.id("hardware-list"));
        }
        self.list(cx, view);
    }
}
