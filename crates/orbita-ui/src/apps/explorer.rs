//! Проводник (`Explorer`): боковая навигация, адресная строка в заголовке,
//! карточки файлов или список, панель сведений и индикатор диска.

extern crate alloc;

use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::{AppCx, AppKind, Request, hosted::Panel};
use orbita_abi::appearance::Language;
use crate::anim::Ease;
use crate::geom::{Radii, Rect};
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
mod panel;
mod remote;
pub(crate) use orbita_sdk::view::workspace::tags;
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
    pub(super) remote: Option<super::workspace::Endpoint>,
    select_after_refresh: Option<String>,
    pub(super) panel: Panel<panel::Tool>,
    status_key: Option<(usize, usize, Language)>,
    /// Текущий путь.
    pub path: String,
    entries: Vec<DirEntry>,
    directory_count: usize,
    error: Option<String>,
    selected: Option<usize>,
    picked: BTreeSet<usize>,
    anchor: Option<usize>,
    back: Vec<String>,
    forward: Vec<String>,
    view: View,
    scroll: f32,
    show_details: bool,
    details_visible: bool,
    detail_scroll: f32,
    usage: (u64, u64),
    context: Target,
    tag: Option<Tag>,
    tags: Tags,
    thumbnails: Vec<Thumbnail>,
    reading: Option<usize>,
    location: Option<Location>,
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
    if image_path(name) { return Icon::FiImg; }
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "svg" => Icon::FiImg,
        "zip" | "tar" | "gz" | "7z" | "orbpkg" | "img" => Icon::FiZip,
        "rs" | "sh" | "toml" | "json" | "js" | "py" | "c" | "h" | "css" | "html" => Icon::FiCode,
        _ => Icon::FiDoc,
    }
}

/// Описание типа файла для панели сведений.
fn kind_text(e: &DirEntry, language: Language) -> &'static str {
    if e.is_dir {
        return language.text("Папка", "Folder");
    }
    if video_path(&e.name) { return language.text("Видео", "Video"); }
    match file_icon(&e.name, false) {
        Icon::FiImg => language.text("Изображение", "Image"),
        Icon::FiZip => language.text("Архив", "Archive"),
        Icon::FiCode => language.text("Исходный код", "Source code"),
        _ => language.text("Документ", "Document"),
    }
}

impl ExplorerApp {
    /// Открывает проводник в каталоге `path`.
    pub fn new(path: &str, sys: &mut dyn SystemPort) -> ExplorerApp {
        let mut e = Self::empty(path);
        e.reload(sys);
        e
    }

    pub(super) fn empty(path: &str) -> ExplorerApp {
        ExplorerApp {
            remote: None,
            select_after_refresh: None,
            panel: panel::mount(),
            status_key: None,
            path: String::from(path),
            entries: Vec::new(),
            directory_count: 0,
            error: None,
            selected: None,
            picked: BTreeSet::new(),
            anchor: None,
            back: Vec::new(),
            forward: Vec::new(),
            view: View::Grid,
            scroll: 0.0,
            show_details: true,
            details_visible: true,
            detail_scroll: 0.,
            usage: (0, 0),
            context: Target::Background,
            tag: None,
            tags: Tags::default(),
            thumbnails: Vec::new(),
            reading: None,
            location: None,
        }
    }

    /// Refresh through the system port; the view handles failed listings.
    fn reload(&mut self, sys: &mut dyn SystemPort) {
        let operation = self.list_operation();
        if let Some(remote) = &mut self.remote {
            self.panel.text("path", self.path.clone());
            self.error = (!remote.post(format!("{operation}\n{}", self.path))).then(|| String::from("busy"));
            if self.selected.is_none() {
                self.entries.clear();
                self.thumbnails.clear();
                self.reading = None;
                self.directory_count = 0;
            }
            return;
        }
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
        self.panel.text("path", self.path.clone());
        let previous = self.selected.and_then(|i| self.entries.get(i)).map(|e| e.name.clone());
        if self.remote.is_none() {
            self.tags = Tags::decode(&sys.read_file(tags::FILE).unwrap_or_default());
        }
        match listing {
            Ok(v) => {
                self.entries = v;
                if self.remote.is_none() && let Some(tag) = self.tag {
                    self.entries.retain(|e| self.tags.has(tag, &join_path(&self.path, &e.name)));
                }
                self.error = None;
            }
            Err(err) => {
                self.entries.clear();
                self.error = Some(err);
            }
        }
        self.directory_count = self.entries.iter().filter(|e| e.is_dir).count();
        self.reading = None;
        let mut budget = 4 * 1024 * 1024;
        self.thumbnails = self.entries.iter().map(|e| {
            if e.is_dir || !image_path(&e.name) || e.size > budget { return Thumbnail::Cached(None); }
            budget -= e.size;
            Thumbnail::Pending
        }).collect();
        self.usage = sys.disk_usage();
        let index = self.select_after_refresh.take().or(previous)
            .and_then(|n| self.entries.iter().position(|e| e.name == n));
        self.select_one(index);
    }

    fn select_one(&mut self, index: Option<usize>) {
        self.detail_scroll = 0.;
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
        let e = &self.entries[i];
        self.dispatch(Target::entry(join_path(&self.path, &e.name), e), Action::Open, cx);
    }

    /// Кнопки навигации и «хлебные крошки» в строке заголовка окна.
    pub fn title_bar(&mut self, cx: &mut AppCx, area: Rect) {
        let t = cx.ui.theme;
        self.panel.enabled("back", !self.back.is_empty());
        self.panel.enabled("forward", !self.forward.is_empty());
        self.panel.active("grid", self.view == View::Grid);
        self.panel.active("list", self.view == View::List);
        self.panel.active("details", self.details_visible);
        let Some(address) = self.panel.draw_titlebar(cx, area) else { return };
        self.take_controls(cx);
        let cr = address.rect;
        if cr.w > 8.0 && !self.location_bar(cx, cr) {
            cx.ui.p.rect(cr, address.radius, Paint::Solid(t.stroke_subtle));
            let mut cxp = cr.x + 10.0;
            cx.ui.icon(Icon::IHome, Rect::new(cxp, cr.y + (cr.h - 14.0) * 0.5, 14.0, 14.0), t.ink_faint);
            cxp += 20.0;
            let mut parts = self.path.split('/').filter(|s| !s.is_empty()).enumerate().peekable();
            let style = text::LABEL_13;
            cx.ui.push_clip(cr, address.radius);
            if parts.peek().is_none() {
                // Empty breadcrumb segments denote the root, not an unset address.
                let root = Rect::new(cxp + 4., cr.y, (cr.right() - cxp - 4.).max(0.), cr.h);
                cx.ui.p.text_in(root, &style, "/", t.ink, 0.);
            }
            let mut target = None;
            while let Some((i, part)) = parts.next() {
                if cxp >= cr.right() { break; }
                let label = if part == "user" && i == 1 {
                    cx.settings.language.text("Домашняя", "Home")
                } else { part };
                let w = cx.ui.p.measure(&style, label) + 10.0;
                let r = Rect::new(cxp, cr.y + 4.0, w, cr.h - 8.0);
                let id = id2(cx.id("crumb"), i as u64);
                let resp = cx.ui.interact(id, r);
                let h = cx.ui.hover_t(id, resp.hovered);
                cx.ui.p.rect(r, radius::XS, Paint::Solid(t.accent_soft.fade(h)));
                let c = if parts.peek().is_none() { t.ink } else { t.ink_muted };
                cx.ui.p.text_in(r, &style, label, c, 0.5);
                if resp.clicked || cx.ui.drag_hover(r) {
                    let path = self.path.split('/').filter(|s| !s.is_empty()).take(i + 1)
                        .fold(String::new(), |mut path, name| {
                            path.push('/');
                            path.push_str(name);
                            path
                        });
                    if resp.clicked { target = Some(path); }
                    else { cx.ui.drop_folder(r, &path, Some(cx.wid)); }
                }
                cxp += w;
                if parts.peek().is_some() {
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
    }

    /// Тело проводника.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        if let Some((request, reply)) = self.remote.as_mut().and_then(|r| r.received()) {
            self.apply_reply(cx, &request, &reply);
        }
        let t = cx.ui.theme;
        let language = cx.settings.language;
        self.sync_controls(language);
        let workspace = self.panel.draw_panel(cx, body);
        if let Some((index, rect)) = workspace.sidebar_hover
            && let Some(panel::Tool::Place(path)) = self.panel.parts().1.get(index) {
            cx.ui.drop_folder(rect, path, Some(cx.wid));
        }
        self.take_controls(cx);
        if cx.focused && !cx.ui.keys_taken && cx.ui.popup.is_none()
            && self.location.is_none() && cx.ui.input.ctrl('i') {
            self.show_details = !self.show_details;
        }
        let was_visible = self.details_visible;
        let mut main_area = workspace.rect;
        // Keep tile positions stable between the two clicks of a double-click.
        // An empty selection displays folder metadata in the same column.
        self.details_visible = false;
        if self.show_details && main_area.w > 640. {
            let (files, details) = main_area.split_right(232.);
            if self.details(cx, details.inset_xy(0., 12.)) {
                self.details_visible = true;
                main_area = files;
            }
        }
        if was_visible != self.details_visible { cx.ui.anims.mark_active(); }

        // The disk meter uses only the space left by visible sidebar controls.
        let (used, total) = self.usage;
        if let Some(side) = workspace.sidebar_tail.filter(|r| total > 0 && r.h >= 50. && r.w >= 32.) {
            let dy = side.bottom() - 50.;
            let sx = side.x;
            cx.ui.p.text_in(Rect::new(sx + 8., dy, side.w - 16., 18.), &text::BODY_SM,
                language.text("Системный", "System"), t.ink_muted, 0.);
            let s = format!("{} {} {} {}", language.text("занято", "used"), format_size(used),
                language.text("из", "of"), format_size(total));
            cx.ui.p.text_in(Rect::new(sx + 8., dy + 18., side.w - 16., 18.), &text::BODY_SM, &s, t.ink_muted, 0.);
            let m = Rect::new(sx + 8., dy + 42., side.w - 16., 6.);
            cx.ui.p.rect(m, 3., Paint::Solid(t.stroke_default));
            let frac = math::clamp(used as f32 / total as f32, 0.02, 1.);
            cx.ui.p.rect(Rect::new(m.x, m.y, m.w * frac, 6.), 3., Paint::linear(90., t.amb_blue, t.amb_cyan));
        }

        // Navigation and clipping use the same number of columns and row pitch.
        let inner = main_area.inset_xy(20., 12.);
        let (tile_w, tile_h, gap) = (104., 112., 12.);
        let grid = self.view == View::Grid;
        let cols = if grid { math::max(1., math::floor((inner.w + gap) / (tile_w + gap))) as usize } else { 1 };
        let pitch = if grid { tile_h + gap } else { 38. };
        let height = if grid { inner.h } else { (inner.h - 32.).max(0.) };
        let page = ((height / pitch) as usize).max(1) * cols;
        let previous_selection = self.selected;
        let mut moved = was_visible != self.details_visible;
        if cx.focused && !cx.ui.keys_taken && cx.ui.popup.is_none() && self.location.is_none() {
            let keys = cx.ui.input.keys.clone();
            for k in keys.iter().filter(|k| k.down) {
                let n = self.entries.len();
                match k.key {
                    Key::Right | Key::Down | Key::Left | Key::Up | Key::Home | Key::End |
                    Key::PageDown | Key::PageUp if n > 0 => {
                        let dest = match (k.key, self.selected) {
                            (Key::End, _) => n - 1,
                            (Key::Home, _) | (_, None) => 0,
                            (Key::Up, Some(i)) => i.saturating_sub(cols),
                            (Key::Down, Some(i)) => i + cols,
                            (Key::PageUp, Some(i)) => i.saturating_sub(page),
                            (Key::PageDown, Some(i)) => i + page,
                            (Key::Left, Some(i)) => i.saturating_sub(1),
                            (_, Some(i)) => i + 1,
                        };
                        self.pick(dest.min(n - 1), false, k.mods.shift);
                        moved = true;
                    }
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

        if let Some(i) = self.selected.filter(|_| moved) {
            let top = (i / cols) as f32 * pitch;
            self.scroll = self.scroll.max(top + pitch - height).min(top);
        }

        let mut read_image = false;
        let mut file_style = text::BODY_MD;
        file_style.size = workspace.style.size;
        if let Some(err) = &self.error {
            let label = language.text("Каталог недоступен", "Directory unavailable");
            cx.ui.p.text_in(inner, &file_style, &format!("{label}: {err}"), t.danger, 0.5);
        }
        let ctx_id = cx.id("ctx");
        let mut open_idx = None;
        let mut ctx_for: Option<Option<usize>> = None;
        let mut over_entry = false;
        let mut pick = None;
        if self.error.is_none() {
            cx.ui.drop_folder(main_area, &self.path, Some(cx.wid));
        }
        match self.view {
            View::Grid => {
                let rows = self.entries.len().div_ceil(cols);
                let content_h = rows as f32 * pitch;
                let sid = cx.id("grid-scroll");
                cx.ui.drag_scroll(inner, content_h, &mut self.scroll);
                let off = cx.ui.scroll(sid, inner, content_h, &mut self.scroll).min((content_h - height).max(0.));
                cx.ui.push_clip(inner.inset(-4.0), 0.0);
                let start = (off / pitch) as usize * cols;
                let count = ((height / pitch) as usize + 2) * cols;
                for (i, e) in self.entries.iter().enumerate().skip(start).take(count) {
                    let col = i % cols;
                    let row = i / cols;
                    let r = Rect::new(inner.x + col as f32 * (tile_w + gap), inner.y + row as f32 * pitch - off, tile_w, tile_h);
                    if r.bottom() < inner.y - 10.0 || r.y > inner.bottom() + 10.0 {
                        continue;
                    }
                    let id = id2(cx.id("tile"), i as u64);
                    cx.ui.drop_entry(r.intersect(&inner), &self.path, e, cx.wid);
                    over_entry |= cx.ui.hovering(r);
                    let resp = cx.ui.interact(id, r);
                    let h = cx.ui.hover_t(id, resp.hovered);
                    let sel = self.picked.contains(&i);
                    let s = cx.ui.anim(id2(id, 1), if sel { 1.0 } else { 0.0 }, motion::FAST, Ease::Soft);
                    // `ob-tile` v2: карточка `stroke-subtle`, выбор — `accent-soft` + кольцо 1.5px.
                    let bg = t.stroke_subtle.mix(t.accent_soft, math::max(h, s));
                    cx.ui.p.rect_ex(r, Radii::all(workspace.radius), Paint::Solid(bg), 1.5, t.accent_line.fade(s));
                    let ic = Rect::new(r.center().x - 24.0, r.y + 14.0, 48.0, 48.0);
                    let thumb = self.thumbnails[i].visible(cx, &self.path, e, &mut read_image,
                        self.remote.as_mut(), &mut self.reading, i);
                    draw_file(cx.ui, e, ic, workspace.ink, thumb);
                    let st = if sel { text::BODY_SM.with_face(crate::gfx::text::Face::Sans600) } else { text::BODY_SM };
                    cx.ui.p.text_in(Rect::new(r.x + 6.0, ic.bottom() + 8.0, r.w - 12.0, 18.0), &st, &e.name, workspace.ink, 0.5);
                    let meta = if e.is_dir { String::from(language.text("папка", "folder")) } else { format_size(e.size) };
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
                cx.ui.p.text_in(Rect::new(head.x + 12.0, head.y, (head.w - c2 - c3 - 24.).max(0.), head.h), &text::OVERLINE, language.text("ИМЯ", "NAME"), t.ink_muted, 0.0);
                if c2 > 0.0 { cx.ui.p.text_in(Rect::new(head.right() - c3 - c2 - 12.0, head.y, c2, 28.0), &text::OVERLINE, language.text("ТИП", "TYPE"), t.ink_muted, 0.0); }
                if c3 > 0.0 { cx.ui.p.text_in(Rect::new(head.right() - c3 - 12.0, head.y, c3, 28.0), &text::OVERLINE, language.text("РАЗМЕР", "SIZE"), t.ink_muted, 1.0); }
                let list = Rect::new(inner.x, inner.y + 32.0, inner.w, height);
                let content_h = self.entries.len() as f32 * pitch;
                let sid = cx.id("list-scroll");
                cx.ui.drag_scroll(list, content_h, &mut self.scroll);
                let off = cx.ui.scroll(sid, list, content_h, &mut self.scroll).min((content_h - height).max(0.));
                cx.ui.push_clip(list, 0.0);
                let start = (off / pitch) as usize;
                for (i, e) in self.entries.iter().enumerate().skip(start).take(page + 2) {
                    let r = Rect::new(list.x, list.y + i as f32 * pitch - off, list.w - 8.0, 36.0);
                    if r.bottom() < list.y || r.y > list.bottom() {
                        continue;
                    }
                    let id = id2(cx.id("row"), i as u64);
                    cx.ui.drop_entry(r.intersect(&list), &self.path, e, cx.wid);
                    over_entry |= cx.ui.hovering(r);
                    let resp = cx.ui.interact(id, r);
                    let h = cx.ui.hover_t(id, resp.hovered);
                    let sel = self.picked.contains(&i);
                    let focus_sel = sel && cx.focused;
                    let bg = if focus_sel { t.accent } else { t.accent_soft.fade(math::max(h, if sel { 1.0 } else { 0.0 })) };
                    cx.ui.p.rect(r, if sel { radius::LG } else { radius::SM }, Paint::Solid(bg));
                    let fg = if focus_sel { t.on_accent } else { workspace.ink };
                    let mg = if focus_sel { t.on_accent } else { t.ink_muted };
                    let thumb = self.thumbnails[i].visible(cx, &self.path, e, &mut read_image,
                        self.remote.as_mut(), &mut self.reading, i);
                    draw_file(cx.ui,e,Rect::new(r.x + 10.0,r.y+6.,24.,24.),fg,thumb);
                    cx.ui.p.text_in(Rect::new(r.x + 44.0, r.y, (r.w - c2 - c3 - 58.0).max(0.0), r.h), &file_style, &e.name, fg, 0.0);
                    if c2 > 0.0 { cx.ui.p.text_in(Rect::new(r.right() - c3 - c2 - 4.0, r.y, c2, r.h), &text::BODY_SM, kind_text(e, language), mg, 0.0); }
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
        if let Some((i, ctrl, shift)) = pick {
            let start = ctx_for.is_none() && open_idx.is_none();
            if !start || ctrl || shift || !self.picked.contains(&i) {
                self.pick(i, ctrl, shift);
            }
            if start && self.picked.contains(&i) {
                let names = self.picked.iter().filter_map(|&j| self.entries.get(j))
                    .map(|e| e.name.clone()).collect();
                let entry = &self.entries[i];
                let source = (&*entry.name, file_icon(&entry.name, entry.is_dir), self.thumbnails[i].get());
                cx.ui.files.arm(cx.ui.mouse, Some(cx.wid), &self.path, names, source);
            }
        }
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
            cx.ui.open_popup(ctx_id, cx.ui.mouse, 254.0, self.context.items(&self.tags, language));
        }
        if let Some(choice) = cx.ui.take_popup_result(ctx_id) {
            self.context_action(choice, cx);
        }
        if let Some(i) = open_idx {
            self.open_entry(i, cx);
        }

        if self.selected != previous_selection { cx.ui.anims.mark_active(); }
    }

    fn delete_selected(&mut self, cx: &mut AppCx) {
        if self.picked.len() > 1 { return; } // no implicit bulk deletion
        if let Some(i) = self.selected {
            let e = self.entries[i].clone();
            let full = join_path(&self.path, &e.name);
            if self.remote.is_some() {
                self.send_operation("delete", &full, cx);
                return;
            }
            match cx.sys.remove(&full) {
                Ok(()) => cx.notify(Notice::new("Удалено", &e.name, Status::Success)),
                Err(err) => cx.notify(Notice::new("Не удалось удалить", &err, Status::Danger)),
            }
            self.select_one(None);
            self.reload(cx.sys);
        }
    }

    fn context_action(&mut self, choice: usize, cx: &mut AppCx) {
        if let Some(action) = self.context.choice(choice) {
            self.dispatch(self.context.clone(), action, cx);
        }
    }

    fn dispatch(&mut self, target: Target, action: Action, cx: &mut AppCx) {
        if self.remote.is_some() {
            let operation = match action {
                Action::Open if matches!(target, Target::File { .. }) => Some("open"),
                Action::Delete => Some("delete"),
                Action::NewDir => Some("folder"),
                Action::NewFile => Some("file"),
                Action::Tag(Tag::Work) => Some("work"),
                Action::Tag(Tag::Archive) => Some("archive"),
                _ => None,
            };
            if let Some(op) = operation {
                let path = String::from(target.path().unwrap_or(&self.path));
                self.send_operation(op, &path, cx);
                return;
            }
        }
        match action {
            Action::Open => match target {
                Target::Directory(path) => self.go(&path, cx.sys),
                Target::File { path, .. } if image_path(&path) => cx.requests.push(Request::OpenImage(path)),
                Target::File { path, .. } if video_path(&path) => launch_video(path, cx.requests),
                Target::File { path, .. } => cx.requests.push(Request::Open(AppKind::Editor, Some(path))),
                Target::Background => {}
            },
            Action::Run => {
                if let Some(path) = target.path() {
                    if let Some(line) = script_command(path) {
                        cx.requests.push(Request::RunInTerminal { cwd: parent_path(path), line });
                    } else {
                        cx.notify(Notice::new("Нельзя запустить скрипт", "Недопустимые символы в пути", Status::Danger));
                    }
                }
            }
            Action::Copy => {
                if let Some(path) = target.path() {
                    let _ = cx.ui.clipboard.set_text(path);
                }
            }
            Action::Delete => {
                if let Some(path) = target.path() {
                    if let Err(error) = cx.sys.remove(path) {
                        cx.notify(Notice::new("Не удалось удалить", &error, Status::Danger));
                    }
                    self.select_one(None);
                    self.reload(cx.sys);
                }
            }
            Action::NewDir | Action::NewFile => {
                let dir = action == Action::NewDir;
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
            Action::Tag(tag) => {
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
            Action::Refresh => self.reload(cx.sys),
            Action::Terminal => {
                let path = target.path().unwrap_or(&self.path);
                cx.requests.push(Request::Open(AppKind::Terminal, Some(path.into())));
            }
            _ => {}
        }
    }
}

pub(crate) type Thumb = (usize, alloc::sync::Arc<crate::gfx::bitmap::BitmapWallpaper>);

/// At most one visible thumbnail is read per frame. Failed decodes are
/// cached for the same lifetime as successful ones, until the next listing.
enum Thumbnail {
    Pending,
    Cached(Option<Thumb>),
}

impl Thumbnail {
    fn visible(&mut self, cx: &mut AppCx, folder: &str, e: &DirEntry, busy: &mut bool,
               remote: Option<&mut super::workspace::Endpoint>, reading: &mut Option<usize>,
               index: usize) -> Option<&Thumb> {
        if matches!(self, Self::Pending) {
            if let Some(endpoint) = remote {
                // A response wakes the window. No polling, no duplicate work
                // on extra paints or while the pointer is moving.
                if reading.is_none() && endpoint.idle() && endpoint.post(format!("thumbnail\n{}", join_path(folder, &e.name))) {
                    *reading = Some(index);
                }
                return None;
            }
            if *busy {
                cx.ui.anims.mark_active();
                return None;
            }
            *busy = true;
            *self = Self::Cached(thumbnail(cx.sys, &join_path(folder, &e.name)));
        }
        self.get()
    }

    fn get(&self) -> Option<&Thumb> {
        match self {
            Self::Pending => None,
            Self::Cached(thumb) => thumb.as_ref(),
        }
    }
}

pub(crate) fn image_path(path: &str) -> bool {
    orbita_sdk::view::workspace::files::viewer(path) == "images"
}

pub(crate) fn video_path(path: &str) -> bool {
    orbita_sdk::view::workspace::files::viewer(path) == "video"
}

fn launch_video(path: String, requests: &mut Vec<Request>) {
    requests.push(Request::Open(AppKind::Video, Some(path)));
}

pub(crate) fn thumbnail(sys: &mut dyn SystemPort, path: &str) -> Option<Thumb> {
    let bytes = sys.read_file(path).ok()?;
    // The desktop may request the stock photo before the first frame. Reuse
    // its thumbnail only for the exact bundled file, never by filename alone.
    let alpine = crate::shell::Wallpaper::Alpine;
    let source = if Some(bytes.as_slice()) == alpine.png() {
        alpine.preview_png()?
    } else {
        &bytes
    };
    let image = crate::gfx::bitmap::BitmapWallpaper::thumbnail(source)?;
    Some((crate::gfx::bitmap::crc32(source) as usize, alloc::sync::Arc::new(image)))
}

fn draw_file(ui: &mut crate::ui::Ui, e: &DirEntry, r: Rect, ink: crate::Color, thumb: Option<&Thumb>) {
    if let Some(photo) = thumb {
        ui.p.bitmap_card(r, 5., ui.theme.surface_sunken, || Some(photo.clone()));
    } else { ui.icon(file_icon(&e.name,e.is_dir),r,ink); }
}
