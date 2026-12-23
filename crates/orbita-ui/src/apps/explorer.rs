//! Проводник (`Explorer`): боковая навигация, адресная строка в заголовке,
//! карточки файлов или список, панель сведений и индикатор диска.

extern crate alloc;

use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::{AppCx, AppKind, Request};
use crate::anim::Ease;
use crate::geom::{Radii, Rect, Vec2};
use crate::gfx::Paint;
use crate::icons::Icon;
use crate::input::Key;
use crate::math;
use crate::shell::{Notice, Status};
use crate::system::{DirEntry, SystemPort, format_size, join_path, parent_path};
use crate::tokens::{motion, radius, text};
use crate::ui::{ButtonKind, ButtonSize, CursorKind, id2};

pub(crate) mod actions;
mod location;
mod find;
mod previews;
pub(crate) mod tags;
#[cfg(test)]
mod tests;

use actions::{Action, Target, script_command};
use location::Location;
use tags::{Tag, Tags};

/// Режим отображения.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// Карточки (`ob-tile`).
    Grid,
    /// Список (`ob-row` с шапкой `ob-thead`).
    List,
}

/// Состояние проводника.
pub struct ExplorerApp {
    /// Текущий путь.
    pub path: String,
    entries: Vec<DirEntry>,
    error: Option<String>,
    selected: Option<usize>,
    picked: BTreeSet<usize>,
    anchor: Option<usize>,
    back: Vec<String>,
    forward: Vec<String>,
    view: View,
    scroll: f32,
    usage: (u64, u64),
    context: Target,
    tag: Option<Tag>,
    tags: Tags,
    thumbnails: previews::Previews,
    reveal_selection: bool,
    sidebar_scroll: f32,
    icon_target: Option<Tag>,
    location: Option<Location>,
    find: Option<crate::ui::TextEdit>,
}

/// Файловая иконка по имени/типу (`fi-*`).
///
/// ```
/// use orbita_ui::{apps::explorer::file_icon, icons::Icon};
/// assert_eq!(file_icon("a.rs", false), Icon::FiCode);
/// assert_eq!(file_icon("x", true), Icon::FiFolder);
/// assert_eq!(file_icon("b.zip", false), Icon::FiZip);
/// ```
pub fn file_icon(name: &str, is_dir: bool) -> Icon {
    if is_dir {
        return Icon::FiFolder;
    }
    let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" | "pnm" | "ppm" | "pgm" | "pbm" | "tga" | "qoi" => Icon::FiImg,
        "wav" => Icon::IVolume,
        "zip" | "tar" | "gz" | "7z" | "orbpkg" | "img" => Icon::FiZip,
        "rs" | "sh" | "toml" | "json" | "js" | "py" | "c" | "h" | "css" | "html" => Icon::FiCode,
        _ => Icon::FiDoc,
    }
}

/// Описание типа файла для панели сведений.
fn kind_text(e: &DirEntry) -> &'static str {
    if e.is_dir {
        return "Папка";
    }
    match file_icon(&e.name, false) {
        Icon::FiImg => "Изображение",
        Icon::IVolume => "WAV",
        Icon::FiZip => "Архив",
        Icon::FiCode => "Исходный код",
        _ => "Документ",
    }
}

impl ExplorerApp {
    /// Открывает проводник в каталоге `path`.
    pub fn new(path: &str, sys: &mut dyn SystemPort) -> ExplorerApp {
        let mut e = ExplorerApp {
            path: String::from(path),
            entries: Vec::new(),
            error: None,
            selected: None,
            picked: BTreeSet::new(),
            anchor: None,
            back: Vec::new(),
            forward: Vec::new(),
            view: View::Grid,
            scroll: 0.0,
            usage: (0, 0),
            context: Target::Background,
            tag: None,
            tags: Tags::default(),
            thumbnails: previews::Previews::default(),
            reveal_selection: false,
            sidebar_scroll: 0.0,
            icon_target: None,
            location: None,
            find: None,
        };
        e.reload(sys);
        e
    }

    /// Refresh through the system port; the view handles failed listings.
    fn reload(&mut self, sys: &mut dyn SystemPort) {
        let listing = sys.list_dir(&self.path);
        self.apply_listing(sys, listing);
    }

    /// Apply one already-read listing for `self.path`, update tags and disk
    /// usage, and restore a surviving selection by its name, not its index.
    /// For example, Enter in the address field reuses its successful lookup.
    /// On error the view clears the previous listing and displays the error.
    fn apply_listing(
        &mut self, sys: &mut dyn SystemPort, listing: Result<Vec<DirEntry>, String>,
    ) {
        let previous = self.selected.and_then(|i| self.entries.get(i)).map(|e| e.name.clone());
        self.tags = Tags::decode(&sys.read_file(tags::FILE).unwrap_or_default());
        match listing {
            Ok(v) => {
                self.entries = v;
                if let Some(tag) = self.tag {
                    self.entries.retain(|e| self.tags.has(tag, &join_path(&self.path, &e.name)));
                }
                self.error = None;
            }
            Err(err) => {
                self.entries.clear();
                self.error = Some(err);
            }
        }
        // Indices only identify entries within one fresh listing.
        self.thumbnails = previews::Previews::default();
        self.usage = sys.disk_usage();
        let index = previous.and_then(|n| self.entries.iter().position(|e| e.name == n));
        self.select_one(index);
    }

    pub(crate) fn reveal(&mut self, path: &str) {
        let leaf = path.rsplit('/').next().unwrap_or_default();
        let index = self.entries.iter().position(|e| e.name == leaf && join_path(&self.path, leaf) == path);
        self.select_one(index);
        self.reveal_selection = true;
    }

    fn select_one(&mut self, index: Option<usize>) {
        self.selected = index;
        self.anchor = index;
        self.picked.clear();
        self.picked.extend(index);
    }

    fn pick(&mut self, i: usize, ctrl: bool, shift: bool) {
        if shift {
            let anchor = self.anchor.unwrap_or(i);
            if !ctrl { self.picked.clear(); }
            self.picked.extend(anchor.min(i)..=anchor.max(i));
            self.selected = Some(i);
            self.anchor = Some(anchor);
        } else if ctrl {
            if self.picked.remove(&i) {
                self.selected = self.picked.iter().next_back().copied();
            } else {
                self.picked.insert(i);
                self.selected = Some(i);
            }
            self.anchor = Some(i);
        } else {
            self.select_one(Some(i));
        }
    }

    /// Переходит в каталог (с историей «назад»).
    pub fn go(&mut self, path: &str, sys: &mut dyn SystemPort) {
        self.location = None;
        if path == self.path {
            return;
        }
        self.back.push(core::mem::replace(&mut self.path, String::from(path)));
        self.forward.clear();
        self.tag = None;
        self.select_one(None);
        self.scroll = 0.0;
        self.reload(sys);
    }

    fn open_entry(&mut self, i: usize, cx: &mut AppCx) {
        let e = self.entries[i].clone();
        let full = join_path(&self.path, &e.name);
        if e.is_dir {
            self.go(&full, cx.sys);
        } else if wave_path(&full) {
            cx.requests.push(Request::Play(crate::shell::sound::Source::Files, Some(full)));
        } else if image_path(&full) {
            launch_image(cx.sys, &full, cx.requests);
        } else {
            cx.requests.push(Request::Open(AppKind::document(&full), Some(full)));
        }
    }

    /// Кнопки навигации и «хлебные крошки» в строке заголовка окна.
    pub fn title_bar(&mut self, cx: &mut AppCx, area: Rect) {
        let t = cx.ui.theme;
        let mut x = area.x;
        let nav = [(Icon::IChevL, !self.back.is_empty()), (Icon::IChevR, !self.forward.is_empty())];
        for (n, (icon, enabled)) in nav.iter().enumerate() {
            let r = Rect::new(x, area.y + (area.h - 30.0) * 0.5, 30.0, 30.0);
            if !enabled {
                cx.ui.p.push_opacity(0.45);
            }
            let id = cx.id(if n == 0 { "nav-back" } else { "nav-fwd" });
            if cx.ui.icon_button(id, r, *icon, false).clicked && *enabled {
                if n == 0 {
                    if let Some(p) = self.back.pop() {
                        self.location = None;
                        self.tag = None;
                        self.scroll = 0.0;
                        self.forward.push(core::mem::replace(&mut self.path, p));
                        self.select_one(None);
                        self.reload(cx.sys);
                    }
                } else if let Some(p) = self.forward.pop() {
                    self.location = None;
                    self.tag = None;
                    self.scroll = 0.0;
                    self.back.push(core::mem::replace(&mut self.path, p));
                    self.select_one(None);
                    self.reload(cx.sys);
                }
            }
            if !enabled {
                cx.ui.p.pop_opacity();
            }
            x += 32.0;
        }
        // `ob-crumbs`.
        let cr = Rect::new(x + 4.0, area.y, area.right() - x - 4.0 - 72.0, area.h);
        let vx = cr.right() + 6.0;
        let (cr, search) = cr.split_right(if cr.w > 132.0 { 34.0 } else { 0.0 });
        let clicked = if search.w > 0.0 {
            let button = cx.ui.icon_button(cx.id("find-button"), search.center_box(30., 30.), Icon::ISearch, false);
            if button.hovered {
                cx.ui.show_tooltip(cx.settings.language.text("Найти · Ctrl+F", "Find · Ctrl+F"), search);
            }
            button.clicked
        } else { false };
        if cr.w > 8.0 && !self.find_bar(cx, cr, clicked) && !self.location_bar(cx, cr) {
            cx.ui.p.rect(cr, radius::SM, Paint::Solid(t.stroke_subtle));
            let mut cxp = cr.x + 10.0;
            cx.ui.icon(Icon::IHome, Rect::new(cxp, cr.y + (cr.h - 14.0) * 0.5, 14.0, 14.0), t.ink_faint);
            cxp += 20.0;
            let parts = self.path.split('/').filter(|s| !s.is_empty());
            let mut acc = String::new();
            let style = text::LABEL_13;
            cx.ui.push_clip(cr, radius::SM);
            let n = parts.clone().count();
            let mut target = None;
            for (i, part) in parts.enumerate() {
                acc.push('/');
                acc.push_str(part);
                let label = if part == "user" && i == 1 { cx.settings.language.text("Домашняя", "Home") } else { part };
                let w = cx.ui.p.measure(&style, label) + 10.0;
                let r = Rect::new(cxp, cr.y + 4.0, w, cr.h - 8.0);
                let id = id2(cx.id("crumb"), i as u64);
                let resp = cx.ui.interact(id, r);
                let h = cx.ui.hover_t(id, resp.hovered);
                cx.ui.p.rect(r, radius::XS, Paint::Solid(t.accent_soft.fade(h)));
                let c = if i + 1 == n { t.ink } else { t.ink_muted };
                cx.ui.p.text_in(r, &style, label, c, 0.5);
                if resp.clicked {
                    target = Some(acc.clone());
                }
                cxp += w;
                if i + 1 < n {
                    cx.ui.icon(Icon::IChevR, Rect::new(cxp, cr.y + (cr.h - 14.0) * 0.5, 14.0, 14.0), t.ink_faint);
                    cxp += 16.0;
                }
            }
            let gap = Rect::new(cxp, cr.y, (cr.right() - cxp).max(0.0), cr.h);
            if gap.w > 0.0 && cx.ui.interact(cx.id("crumb-empty"), gap).clicked {
                self.begin_location(cx);
            }
            cx.ui.pop_clip();
            if let Some(p) = target {
                self.go(&p, cx.sys);
            }
        }
        // Переключатель вида.
        for (n, (icon, v)) in [(Icon::IGrid, View::Grid), (Icon::IList, View::List)].iter().enumerate() {
            let r = Rect::new(vx + n as f32 * 32.0, area.y + (area.h - 30.0) * 0.5, 30.0, 30.0);
            let on = self.view == *v;
            if on {
                cx.ui.p.rect(r, radius::SM, Paint::Solid(t.accent_soft));
            }
            let id = id2(cx.id("view"), n as u64);
            if cx.ui.icon_button(id, r, *icon, false).clicked {
                if self.view != *v { self.scroll = 0.0; self.reveal_selection = true; }
                self.view = *v;
            }
        }
    }

    /// Тело проводника.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        let t = cx.ui.theme;
        let (side, rest) = body.split_left(212.0);
        let (main_area, status) = rest.split_bottom(30.0);
        let info_w = if main_area.w > 640.0 { 232.0 } else { 0.0 };
        let (main_area, info) = main_area.split_right(info_w);

        // Боковая панель (`ob-window__side`, sunken 26%).
        cx.ui.p.rect(side, Radii { tl: 0.0, tr: 0.0, br: 0.0, bl: radius::XL }, Paint::Solid(t.surface_sunken.percent(0.26)));
        let lang = cx.settings.language;
        let (navigation, _) = side.split_bottom(if self.usage.1 > 0 { 70.0 } else { 8.0 });
        let height = 280.0 + Tag::ALL.len() as f32 * 34.0;
        let offset = cx.ui.scroll(cx.id("sidebar"), navigation, height, &mut self.sidebar_scroll);
        cx.ui.push_clip(navigation, 0.0);
        let mut y = side.y + 8.0 - offset;
        let sx = side.x + 12.0;
        cx.ui.p.text(Vec2::new(sx + 8.0, y + 4.0), &text::OVERLINE, lang.text("БЫСТРЫЙ ДОСТУП", "QUICK ACCESS"), t.ink_muted);
        y += 24.0;
        let places = [
            (Icon::IHome, lang.text("Домашняя", "Home"), "/home/user"),
            (Icon::IFolder, lang.text("Проекты", "Projects"), "/home/user/Проекты"),
            (Icon::IDownload, lang.text("Загрузки", "Downloads"), "/home/user/Загрузки"),
            (Icon::IImage, lang.text("Изображения", "Pictures"), "/home/user/Изображения"),
            (Icon::IFile, lang.text("Документы", "Documents"), "/home/user/Документы"),
            (Icon::IDrive, lang.text("Корень", "Root"), "/"),
        ];
        let mut go_to = None;
        for (i, (icon, label, path)) in places.iter().enumerate() {
            let r = Rect::new(sx, y, side.w - 24.0, 34.0);
            if cx.ui.nav_item(id2(cx.id("place"), i as u64), r, Some(*icon), label, self.path == *path && self.tag.is_none()).clicked {
                go_to = Some(*path);
            }
            y += 36.0;
        }
        y += 8.0;
        cx.ui.p.text(Vec2::new(sx + 8.0, y + 4.0), &text::OVERLINE, lang.text("ТЕГИ", "TAGS"), t.ink_muted);
        y += 24.0;
        let mut tag_click = None;
        let icon_popup = cx.id("tag-icon");
        for (i, tag) in Tag::ALL.into_iter().enumerate() {
            let r = Rect::new(sx, y, side.w - 24.0, 32.0);
            let id = id2(cx.id("tag"), i as u64);
            let resp = cx.ui.interact(id, r);
            let h = cx.ui.hover_t(id, resp.hovered);
            if resp.clicked { tag_click = Some(tag); }
            if resp.hovered { cx.ui.cursor = CursorKind::Hand; }
            if resp.right_clicked {
                self.icon_target = Some(tag);
                let items = tags::ICONS.iter().map(|&(_, icon, ru, en)| {
                    crate::ui::MenuItem::new(lang.text(ru, en), Some(icon)).checked(icon == self.tags.icon(tag))
                }).collect();
                cx.ui.open_keyboard_popup(icon_popup, cx.ui.mouse, 222.0, items);
            }
            let h = if self.tag == Some(tag) { 1.0 } else { h };
            cx.ui.p.rect(r, radius::SM, Paint::Solid(t.accent_soft.fade(h)));
            let color = match tag {
                Tag::Work | Tag::Code => t.accent_text,
                Tag::Archive | Tag::Media => t.success,
                Tag::Urgent | Tag::Design => t.danger,
                Tag::Favorite | Tag::Personal => t.warning,
            };
            let badge = Rect::new(r.x + 8.0, r.y + 4.0, 24.0, 24.0);
            cx.ui.p.rect(badge, radius::SM, Paint::Solid(color.fade(0.12)));
            cx.ui.icon(self.tags.icon(tag), badge.center_box(16.0, 16.0), color);
            cx.ui.p.text_in(Rect::new(r.x + 42.0, r.y, r.w - 42.0, r.h), &text::LABEL_MD, tag.title(lang), t.ink, 0.0);
            y += 34.0;
        }
        cx.ui.pop_clip();
        if let Some(index) = cx.ui.take_popup_result(icon_popup)
            && let Some(tag) = self.icon_target.take() {
            let tags = Tags::decode(&cx.sys.read_file(tags::FILE).unwrap_or_default());
            let result = tags.icon_serialized(tag, index)
                .ok_or_else(|| String::from(lang.text("Проверьте файл меток", "Check the tag file")))
                .and_then(|s| cx.sys.write_file(tags::FILE, s.as_bytes()).map(|_| s));
            match result {
                Ok(s) => self.tags = Tags::decode(s.as_bytes()),
                Err(e) => cx.notify(Notice::new(lang.text("Значок не сохранён", "Icon not saved"), &e, Status::Danger)),
            }
        }
        if let Some(tag) = tag_click {
            self.tag = if self.tag == Some(tag) { None } else { Some(tag) };
            self.scroll = 0.0;
            self.reload(cx.sys);
        }
        // Индикатор диска внизу.
        let (used, total) = self.usage;
        let dy = side.bottom() - 62.0;
        if total > 0 {
            cx.ui.p.text(Vec2::new(sx + 8.0, dy), &text::BODY_SM, lang.text("Системный", "System"), t.ink_muted);
            let s = format!("{} {} {} {}", lang.text("занято", "used"), format_size(used),
                lang.text("из", "of"), format_size(total));
            cx.ui.p.text_in(Rect::new(sx + 8.0, dy + 18.0, side.w - 40.0, 18.0), &text::BODY_SM, &s, t.ink_muted, 0.0);
            let m = Rect::new(sx + 8.0, dy + 42.0, side.w - 40.0, 6.0);
            cx.ui.p.rect(m, 3.0, Paint::Solid(t.stroke_default));
            let frac = math::clamp(used as f32 / total as f32, 0.02, 1.0);
            cx.ui.p.rect(Rect::new(m.x, m.y, m.w * frac, 6.0), 3.0, Paint::linear(90.0, t.amb_blue, t.amb_cyan));
        }
        if let Some(p) = go_to {
            if self.path == p && self.tag.is_some() {
                self.tag = None;
                self.scroll = 0.0;
                self.reload(cx.sys);
            } else {
                self.go(p, cx.sys);
            }
        }

        // Клавиатура: стрелки, Enter, Backspace, Delete.
        if cx.focused && !cx.ui.keys_taken && cx.ui.popup.is_none() && self.location.is_none() {
            let keys = cx.ui.input.keys.clone();
            for k in keys.iter().filter(|k| k.down) {
                let n = self.entries.len();
                if matches!(k.key, Key::Up | Key::Down | Key::Left | Key::Right) {
                    self.reveal_selection = true;
                }
                match k.key {
                    Key::Right | Key::Down if n > 0 => self.pick(self.selected.map(|s| (s + 1).min(n - 1)).unwrap_or(0), false, k.mods.shift),
                    Key::Left | Key::Up if n > 0 => self.pick(self.selected.map(|s| s.saturating_sub(1)).unwrap_or(0), false, k.mods.shift),
                    Key::Enter => {
                        if let Some(s) = self.selected {
                            self.open_entry(s, cx);
                        }
                    }
                    Key::Backspace => {
                        let p = parent_path(&self.path);
                        self.go(&p, cx.sys);
                    }
                    Key::Delete => self.delete_selected(cx),
                    Key::Char('a') if k.mods.ctrl && n > 0 => {
                        self.picked = (0..n).collect();
                        self.selected = self.selected.or(Some(0));
                        self.anchor = self.selected;
                    }
                    Key::F(5) => self.reload(cx.sys),
                    _ => {}
                }
            }
        }

        // Основная область.
        let inner = main_area.inset_xy(20.0, 12.0);
        if let Some(err) = self.error.clone() {
            cx.ui.p.text_in(inner, &text::BODY_MD, &format!("Каталог недоступен: {err}"), t.danger, 0.5);
        }
        let ctx_id = cx.id("ctx");
        let mut open_idx = None;
        let mut ctx_for: Option<Option<usize>> = None;
        let mut over_entry = false;
        let mut pick = None;
        match self.view {
            View::Grid => {
                let tile_w = 104.0;
                let tile_h = 112.0;
                let gap = 12.0;
                let cols = math::max(1.0, math::floor((inner.w + gap) / (tile_w + gap))) as usize;
                let sid = cx.id("grid-scroll");
                let (off, cells) = self.viewport(cx, sid, inner, cols, tile_h + gap);
                cx.ui.push_clip(inner.inset(-4.0), 0.0);
                for i in cells {
                    let e = &self.entries[i];
                    let col = i % cols;
                    let row = i / cols;
                    let r = Rect::new(inner.x + col as f32 * (tile_w + gap), inner.y + row as f32 * (tile_h + gap) - off, tile_w, tile_h);
                    if r.bottom() < inner.y - 10.0 || r.y > inner.bottom() + 10.0 {
                        continue;
                    }
                    let id = id2(cx.id("tile"), i as u64);
                    over_entry |= cx.ui.hovering(r);
                    let resp = cx.ui.interact(id, r);
                    let h = cx.ui.hover_t(id, resp.hovered);
                    let sel = self.picked.contains(&i);
                    let s = cx.ui.anim(id2(id, 1), if sel { 1.0 } else { 0.0 }, motion::FAST, Ease::Soft);
                    // `ob-tile` v2: карточка `stroke-subtle`, выбор — `accent-soft` + кольцо 1.5px.
                    let bg = t.stroke_subtle.mix(t.accent_soft, math::max(h, s));
                    cx.ui.p.rect_ex(r, Radii::all(radius::LG), Paint::Solid(bg), 1.5, t.accent_line.fade(s));
                    let ic = Rect::new(r.center().x - 24.0, r.y + 14.0, 48.0, 48.0);
                    draw_file(cx.ui, e, ic, t.ink, self.thumbnails.get(i));
                    if self.tags.any() {
                        let path = join_path(&self.path, &e.name);
                        for (slot, tag) in Tag::ALL.iter().copied().filter(|&tag| self.tags.has(tag, &path)).take(2).enumerate() {
                            let badge = Rect::new(r.right() - 23.0, r.y + 6.0 + slot as f32 * 19.0, 16.0, 16.0);
                            cx.ui.icon(self.tags.icon(tag), badge, t.accent_text);
                        }
                    }
                    let st = if sel { text::BODY_SM.with_face(crate::gfx::text::Face::Sans600) } else { text::BODY_SM };
                    cx.ui.p.text_in(Rect::new(r.x + 6.0, ic.bottom() + 8.0, r.w - 12.0, 18.0), &st, &e.name, t.ink, 0.5);
                    let meta = if e.is_dir { String::from("папка") } else { format_size(e.size) };
                    cx.ui.p.text_in(Rect::new(r.x + 6.0, ic.bottom() + 26.0, r.w - 12.0, 16.0), &text::LABEL_SM, &meta, t.ink_faint, 0.5);
                    if resp.pressed {
                        pick = Some((i, cx.ui.input.mods.ctrl, cx.ui.input.mods.shift));
                        if resp.double_clicked && !cx.ui.input.mods.ctrl && !cx.ui.input.mods.shift {
                            open_idx = Some(i);
                        }
                    }
                    if resp.right_clicked {
                        pick = Some((i, false, false));
                        ctx_for = Some(Some(i));
                    }
                    if resp.hovered {
                        cx.ui.cursor = CursorKind::Hand;
                    }
                }
                cx.ui.pop_clip();
            }
            View::List => {
                // Шапка `ob-thead`.
                let head = Rect::new(inner.x, inner.y, inner.w, 28.0);
                let c2 = if head.w >= 480.0 { 120.0 } else { 0.0 };
                let c3 = if head.w >= 360.0 { 90.0 } else { 0.0 };
                cx.ui.p.text_in(Rect::new(head.x + 12.0, head.y, 200.0, 28.0), &text::OVERLINE, "ИМЯ", t.ink_muted, 0.0);
                if c2 > 0.0 { cx.ui.p.text_in(Rect::new(head.right() - c3 - c2 - 12.0, head.y, c2, 28.0), &text::OVERLINE, "ТИП", t.ink_muted, 0.0); }
                if c3 > 0.0 { cx.ui.p.text_in(Rect::new(head.right() - c3 - 12.0, head.y, c3, 28.0), &text::OVERLINE, "РАЗМЕР", t.ink_muted, 1.0); }
                let list = Rect::new(inner.x, inner.y + 32.0, inner.w, inner.h - 32.0);
                let sid = cx.id("list-scroll");
                let (off, cells) = self.viewport(cx, sid, list, 1, 38.0);
                cx.ui.push_clip(list, 0.0);
                for i in cells {
                    let e = &self.entries[i];
                    let r = Rect::new(list.x, list.y + i as f32 * 38.0 - off, list.w - 8.0, 36.0);
                    if r.bottom() < list.y || r.y > list.bottom() {
                        continue;
                    }
                    let id = id2(cx.id("row"), i as u64);
                    over_entry |= cx.ui.hovering(r);
                    let resp = cx.ui.interact(id, r);
                    let h = cx.ui.hover_t(id, resp.hovered);
                    let sel = self.picked.contains(&i);
                    let focus_sel = sel && cx.focused;
                    let bg = if focus_sel { t.accent } else { t.accent_soft.fade(math::max(h, if sel { 1.0 } else { 0.0 })) };
                    cx.ui.p.rect(r, if sel { radius::LG } else { radius::SM }, Paint::Solid(bg));
                    let fg = if focus_sel { t.on_accent } else { t.ink };
                    let mg = if focus_sel { t.on_accent } else { t.ink_muted };
                    draw_file(cx.ui,e,Rect::new(r.x + 10.0,r.y+6.,24.,24.),fg,self.thumbnails.get(i));
                    cx.ui.p.text_in(Rect::new(r.x + 44.0, r.y, (r.w - c2 - c3 - 58.0).max(0.0), r.h), &text::BODY_MD, &e.name, fg, 0.0);
                    if c2 > 0.0 { cx.ui.p.text_in(Rect::new(r.right() - c3 - c2 - 4.0, r.y, c2, r.h), &text::BODY_SM, kind_text(e), mg, 0.0); }
                    let size = if e.is_dir { String::from("—") } else { format_size(e.size) };
                    if c3 > 0.0 { cx.ui.p.text_in(Rect::new(r.right() - c3 - 4.0, r.y, c3, r.h), &text::MONO_SM, &size, mg, 1.0); }
                    if resp.pressed {
                        pick = Some((i, cx.ui.input.mods.ctrl, cx.ui.input.mods.shift));
                        if resp.double_clicked && !cx.ui.input.mods.ctrl && !cx.ui.input.mods.shift {
                            open_idx = Some(i);
                        }
                    }
                    if resp.right_clicked {
                        pick = Some((i, false, false));
                        ctx_for = Some(Some(i));
                    }
                }
                cx.ui.pop_clip();
            }
        }
        if let Some((i, ctrl, shift)) = pick { self.pick(i, ctrl, shift); }
        // Клик/правый клик по пустому месту.
        let bg_id = cx.id("bg");
        if !over_entry {
            let bg = cx.ui.interact(bg_id, inner);
            if bg.pressed { self.select_one(None); }
            if bg.right_clicked && ctx_for.is_none() { ctx_for = Some(None); }
        }
        if let Some(target) = ctx_for {
            self.context = target.and_then(|i| self.entries.get(i))
                .map_or(Target::Background, |e| Target::entry(join_path(&self.path, &e.name), e));
            cx.ui.open_keyboard_popup(ctx_id, cx.ui.mouse, 254.0, self.context.items_in(&self.tags, lang));
        }
        if let Some(choice) = cx.ui.take_popup_result(ctx_id) {
            self.context_action(choice, cx);
        }
        if let Some(i) = open_idx {
            self.open_entry(i, cx);
        }

        // Панель сведений.
        if info_w > 0.0 {
            if let Some(i) = self.selected {
                if let Some(e) = self.entries.get(i).cloned() {
                    let pane = info.inset_xy(0.0, 12.0).split_left(info.w - 16.0).0;
                    cx.ui.p.rect(pane, radius::LG, Paint::Solid(t.stroke_subtle));
                    let ic = Rect::new(pane.center().x - 36.0, pane.y + 24.0, 72.0, 72.0);
                    draw_file(cx.ui, &e, ic, t.ink, self.thumbnails.get(i));
                    cx.ui.p.text_in(Rect::new(pane.x + 12.0, ic.bottom() + 12.0, pane.w - 24.0, 24.0), &text::TITLE_SM, &e.name, t.ink, 0.5);
                    let mut yy = ic.bottom() + 48.0;
                    let rows = [
                        ("Тип", String::from(kind_text(&e))),
                        ("Размер", if e.is_dir { String::from("—") } else { format_size(e.size) }),
                        ("Путь", crate::apps::terminal::short_path(&join_path(&self.path, &e.name))),
                    ];
                    for (k, v) in rows.iter() {
                        cx.ui.p.text(Vec2::new(pane.x + 16.0, yy), &text::BODY_SM, k, t.ink_muted);
                        cx.ui.p.text_in(Rect::new(pane.x + 80.0, yy, pane.w - 96.0, 18.0), &text::MONO_SM, v, t.ink, 1.0);
                        yy += 26.0;
                    }
                    let bw = pane.w - 32.0;
                    let label = if e.is_dir || image_path(&e.name) || wave_path(&e.name) { "Открыть" } else { "Открыть в редакторе" };
                    if cx.ui.button(cx.id("info-open"), Rect::new(pane.x + 16.0, yy + 8.0, bw, 36.0), label, ButtonKind::Primary, ButtonSize::Md, None).clicked {
                        self.open_entry(i, cx);
                    }
                }
            }
        }

        // Строка состояния (`ob-window__status`, моноширинная).
        let sel = if self.picked.is_empty() { String::from("ничего не выбрано") }
            else { format!("выбрано {}", self.picked.len()) };
        let s = self.location_error().map(String::from)
            .unwrap_or_else(|| format!("{} объектов · {}", self.entries.len(), sel));
        let status = status.inset_xy(16.0, 0.0);
        if self.find_status(cx, status) { return; }
        let path_width = if status.w >= 310.0 { status.w * 0.42 } else { 0.0 };
        let (summary, path) = status.split_right(path_width);
        cx.ui.p.text_in(summary, &text::MONO_SM, &s, t.ink_muted, 0.0);
        if path_width > 0.0 {
            cx.ui.p.text_in(path.inset_xy(6.0, 0.0), &text::MONO_SM, &self.path, t.ink_faint, 1.0);
        }
    }

    fn delete_selected(&mut self, cx: &mut AppCx) {
        if self.picked.len() > 1 { return; } // no implicit bulk deletion
        if let Some(i) = self.selected {
            let e = self.entries[i].clone();
            let full = join_path(&self.path, &e.name);
            match cx.sys.remove(&full) {
                Ok(()) => cx.notify(Notice::new("Удалено", &e.name, Status::Success)),
                Err(err) => cx.notify(Notice::new("Не удалось удалить", &err, Status::Danger)),
            }
            self.select_one(None);
            self.reload(cx.sys);
        }
    }

    fn context_action(&mut self, choice: usize, cx: &mut AppCx) {
        let target = self.context.clone();
        match target.choice(choice) {
            Some(Action::Open) => match target {
                Target::Directory(path) => self.go(&path, cx.sys),
                Target::File { path, .. } if wave_path(&path) =>
                    cx.requests.push(Request::Play(crate::shell::sound::Source::Files, Some(path))),
                Target::File { path, .. } if image_path(&path) => launch_image(cx.sys, &path, cx.requests),
                Target::File { path, .. } => cx.requests.push(Request::Open(AppKind::document(&path), Some(path))),
                Target::Background => {}
            },
            Some(Action::Wallpaper) => if let Some(path) = target.path() {
                cx.requests.push(Request::Wallpaper(path.into()));
            },
            Some(Action::Run) => {
                if let Some(path) = target.path() {
                    if let Some(line) = script_command(path) {
                        cx.requests.push(Request::RunInTerminal { cwd: parent_path(path), line });
                    } else {
                        cx.notify(Notice::new("Нельзя запустить скрипт", "Недопустимые символы в пути", Status::Danger));
                    }
                }
            }
            Some(Action::Copy) => {
                if let Some(path) = target.path() {
                    let _ = cx.ui.clipboard.set_text(path);
                }
            }
            Some(Action::Delete) => {
                if let Some(path) = target.path() {
                    if let Err(error) = cx.sys.remove(path) {
                        cx.notify(Notice::new("Не удалось удалить", &error, Status::Danger));
                    }
                    self.select_one(None);
                    self.reload(cx.sys);
                }
            }
            Some(Action::NewDir | Action::NewFile) => {
                let dir = target.choice(choice) == Some(Action::NewDir);
                let base = if dir { "Новая папка" } else { "Новый файл.txt" };
                let mut name = String::from(base);
                let mut n = 2;
                if let Ok(entries) = cx.sys.list_dir(&self.path) {
                    while entries.iter().any(|e| e.name == name) {
                        name = format!("{base} {n}");
                        n += 1;
                    }
                    let path = join_path(&self.path, &name);
                    let outcome = if dir { cx.sys.mkdir(&path) } else { cx.sys.write_file(&path, b"") };
                    if let Err(error) = outcome {
                        cx.notify(Notice::new("Ошибка", &error, Status::Danger));
                    }
                    self.reload(cx.sys);
                    self.select_one(self.entries.iter().position(|e| e.name == name));
                }
            }
            Some(Action::Tag(tag)) => {
                if let Some(path) = target.path() {
                    let tags = Tags::decode(&cx.sys.read_file(tags::FILE).unwrap_or_default());
                    let result = tags.toggle_serialized(tag, path)
                        .ok_or_else(|| String::from("Метка или путь не помещаются"))
                        .and_then(|s| cx.sys.write_file(tags::FILE, s.as_bytes()));
                    if let Err(error) = result {
                        cx.notify(Notice::new("Метка не сохранена", &error, Status::Danger));
                    }
                    self.reload(cx.sys);
                }
            }
            Some(Action::Refresh) => self.reload(cx.sys),
            Some(Action::Terminal) => {
                let path = target.path().unwrap_or(&self.path);
                cx.requests.push(Request::Open(AppKind::Terminal, Some(path.into())));
            }
            _ => {}
        }
    }
}

pub(crate) type Thumb = (usize, alloc::sync::Arc<crate::gfx::bitmap::BitmapWallpaper>);

pub(crate) fn wave_path(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("wav"))
}

pub(crate) fn image_path(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| matches!(ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "pnm" | "ppm" | "pgm" | "pbm" | "tga" | "qoi"))
}

pub(crate) fn thumbnail(sys: &mut dyn SystemPort, path: &str) -> Option<Thumb> {
    let bytes = sys.read_file(path).ok()?;
    let image = crate::gfx::bitmap::BitmapWallpaper::thumbnail(&bytes)?;
    Some((crate::gfx::bitmap::crc32(&bytes) as usize, alloc::sync::Arc::new(image)))
}

fn draw_file(ui: &mut crate::ui::Ui, e: &DirEntry, r: Rect, ink: crate::Color, thumb: Option<&Thumb>) {
    if let Some(photo) = thumb {
        ui.p.bitmap_card(r, 5., ui.theme.surface_sunken, || Some(photo.clone()));
    } else { ui.icon(file_icon(&e.name,e.is_dir),r,ink); }
}

pub(crate) fn launch_image(sys: &mut dyn SystemPort, path: &str, requests: &mut Vec<Request>) {
    let Some(command) = script_command(path) else { return };
    let output = sys.exec(&format!("bg images {}", &command[3..]));
    if output.status != 0 {
        requests.push(Request::Notify(Notice::new("Изображения", &output.lines.join(" "), Status::Warning)));
    }
}
