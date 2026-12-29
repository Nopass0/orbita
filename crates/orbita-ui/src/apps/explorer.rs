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
use crate::shell::{Notice, Status};
use crate::system::{DirEntry, SystemPort, format_size, join_path, parent_path};
use crate::tokens::{motion, radius, text};
use crate::ui::{ButtonKind, ButtonSize, CursorKind, id2};

pub(crate) mod actions;
pub(crate) mod design;
mod location;
#[cfg(feature = "source-window")]
mod folder;
mod find;
mod tools;
mod sidebar;
mod content;
pub(crate) mod previews;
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
    #[cfg(feature = "source-window")]
    source: Option<crate::system::source_window::Selection>,
    #[cfg(feature = "source-window")]
    folder: Option<folder::Picker>,
    tag: Option<Tag>,
    tags: Tags,
    thumbnails: previews::Previews,
    reveal_selection: bool,
    sidebar_scroll: f32,
    below: bool,
    browsing: bool,
    order: tools::Sort,
    descending: bool,
    touch_start: Option<(usize, f64, Vec2)>,
    stats: (usize,u64),
    icon_target: Option<Tag>,
    icon_choices: Vec<String>,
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
    super::icon_pack::documents::Kind::for_file(name,is_dir).fallback()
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
            #[cfg(feature = "source-window")]
            source: None,
            #[cfg(feature = "source-window")]
            folder: None,
            tag: None,
            tags: Tags::default(),
            thumbnails: previews::Previews::default(),
            reveal_selection: false,
            sidebar_scroll: 0.0,
            below: false,
            browsing: false,
            order: tools::Sort::Name,
            descending: false,
            touch_start: None,
            stats: (0,0),
            icon_target: None,
            icon_choices: Vec::new(),
            location: None,
            find: None,
        };
        e.reload(sys);
        e
    }

    /// Refresh through the system port; the view handles failed listings.
    pub(crate) fn reload(&mut self, sys: &mut dyn SystemPort) {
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
        self.tags = Tags::load(sys);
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
        #[cfg(feature = "source-window")]
        { self.source = None; }
        self.thumbnails = previews::Previews::default();
        self.touch_start = None;
        self.stats = self.entries.iter().fold((0,0u64), |(folders,size), e| {
            if e.is_dir { (folders+1,size) } else { (folders, size.saturating_add(e.size)) }
        });
        self.sort_listing();
        self.usage = sys.disk_usage();
        let index = previous.and_then(|n| self.entries.iter().position(|e| e.name == n));
        self.select_one(index);
    }

    pub(crate) fn refresh_move(&mut self, plan: &orbita_sdk::view::workspace::transfer::Move,
        moved: bool, sys: &mut dyn SystemPort) {
        let relocated = moved.then(|| plan.relocated(&self.path)).flatten();
        if moved {
            for path in self.back.iter_mut().chain(&mut self.forward) {
                if let Some(new) = plan.relocated(path) { *path = new; }
            }
        }
        if let Some(new) = relocated {
            self.path = new;
            self.location = None;
        } else if self.path != plan.target() && self.path != plan.source() {
            return;
        }
        self.reload(sys);
        if moved && self.path == plan.target() && let Some(name) = plan.names().first() {
            self.reveal(&join_path(&self.path, name));
        }
    }

    pub(crate) fn refresh_tags(&mut self,sys:&mut dyn SystemPort) {
        if self.tag.is_some() {self.reload(sys);}
        else {self.tags=Tags::load(sys);}
    }

    pub(crate) fn reveal(&mut self, path: &str) {
        let leaf = path.rsplit('/').next().unwrap_or_default();
        let index = self.entries.iter().position(|e| e.name == leaf && join_path(&self.path, leaf) == path);
        self.select_one(index);
        self.reveal_selection = true;
    }

    fn select_one(&mut self, index: Option<usize>) {
        #[cfg(feature = "source-window")]
        if index != self.selected { self.source = None; }
        self.selected = index;
        self.anchor = index;
        self.picked.clear();
        self.picked.extend(index);
    }

    /// Classify the selected item once. Painting, hovering and activation
    /// never resolve a new version of a previously selected path.
    #[cfg(feature = "source-window")]
    fn pick_source(&mut self, cx: &mut AppCx) {
        self.source = None;
        if !cx.ui.touch && self.picked.len() == 1
            && let Some(item) = self.selected.and_then(|index| self.entries.get(index))
            && !item.is_dir
            && (!item.name.contains('.') || (cfg!(feature = "source-desktop-disk") && self.path == "/programs"))
        {
            self.source = cx.sys.pick_source_window(&join_path(&self.path, &item.name));
        }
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
        } else {
            self.open_from_files(full, cx);
        }
    }

    fn open_from_files(&mut self, path: String, cx: &mut AppCx) {
        #[cfg(feature = "source-window")]
        { self.folder = None; }
        #[cfg(feature = "source-window")]
        if let Some(selection) = self.source.as_mut()
            .filter(|s| !cx.ui.touch && self.picked.len() == 1 && s.matches(&path))
        {
            selection.failure = cx.sys.start_picked_source(&path, selection, None).err();
            return;
        }
        open_document(path, cx.requests);
    }

    /// Тело проводника.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        #[cfg(feature = "source-window")]
        if !cx.focused || cx.ui.touch || cx.ui.input.pressed(Key::Escape) {
            self.folder = None;
        }
        let t = cx.ui.theme;
        let d = cx.ui.views.files;
        let compact = d.compact(body.w,cx.ui.touch) || self.below;
        if !compact { self.browsing = false; }
        let body = if self.below {
            let (bar, rest) = body.split_top(48.);
            cx.ui.p.rect(bar, 0., Paint::Solid(d.surface.color(t)));
            self.tools(cx,bar.inset_xy(8.,2.),true);
            rest
        } else { body };
        let (side, rest) = if compact {
            if self.browsing { body.split_left(body.w) } else { body.split_left(0.) }
        } else { body.split_left(d.sidebar) };
        if side.w > 0. {
            self.sidebar(cx, side, compact);
            if compact {return;}
        }
        let show_status = d.status || self.location_error().is_some() || self.find.is_some();
        #[cfg(feature = "source-window")]
        let show_status = show_status || self.source.is_some() || self.folder.is_some();
        let (main_area, status) = rest.split_bottom(if show_status { 32. } else { 0. });
        let info_w = if compact {0.} else {d.inspector_width(main_area.w,main_area.h)};
        let (main_area, info) = main_area.split_right(info_w);
        let inner = main_area.inset_xy(if compact {14.} else {20.},12.);
        let columns = if self.view==View::Grid {d.grid(inner.w,compact).columns} else {1};

        // Клавиатура: стрелки, Enter, Backspace, Delete.
        if cx.focused && !cx.ui.keys_taken && cx.ui.popup.is_none() && self.location.is_none() {
            let keys = cx.ui.input.keys.clone();
            for k in keys.iter().filter(|k| k.down) {
                let n = self.entries.len();
                if matches!(k.key, Key::Up | Key::Down | Key::Left | Key::Right) {
                    self.reveal_selection = true;
                }
                match k.key {
                    Key::Right | Key::Down | Key::Left | Key::Up | Key::Home | Key::End if n > 0 => {
                        let next = match (k.key,self.selected) {
                            (Key::Home,_) => 0,
                            (Key::End,_) => n-1,
                            (_,None) => 0,
                            (Key::Down,Some(i)) => (i+columns).min(n-1),
                            (Key::Right,Some(i)) => (i+1).min(n-1),
                            (Key::Up,Some(i)) => i.saturating_sub(columns),
                            (_,Some(i)) => i.saturating_sub(1),
                        };
                        self.reveal_selection=true;
                        self.pick(next,false,k.mods.shift);
                        #[cfg(feature = "source-window")]
                        if k.mods.shift { self.source = None; } else { self.pick_source(cx); }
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
                        #[cfg(feature = "source-window")]
                        { self.source = None; }
                        self.picked = (0..n).collect();
                        self.selected = self.selected.or(Some(0));
                        self.anchor = self.selected;
                    }
                    Key::F(5) => self.reload(cx.sys),
                    _ => {}
                }
            }
        }

        if self.tag.is_none() && self.location.is_none() {
            cx.ui.drop_folder(main_area,&self.path,Some(cx.wid));
        }
        self.content(cx, inner, compact);
        if info_w > 0. { self.inspector(cx, info); }
        if show_status { self.summary(cx, status,compact); }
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

    fn context_action(&mut self, (choice, child): (usize, Option<usize>), cx: &mut AppCx) {
        let target = self.context.clone();
        match target.select(choice, child) {
            Some(Action::OpenIn(app)) => if let Some(path) = target.path() {
                cx.requests.push(Request::Open(app, Some(path.into())));
            },
            Some(Action::Open) => match target {
                Target::Directory(path) => self.go(&path, cx.sys),
                Target::File { path, .. } => self.open_from_files(path, cx),
                Target::Background => {}
            },
            Some(Action::ShareWithApp) => if let Some(path) = target.path() {
                cx.requests.push(Request::ShareWithApp(path.into()));
            },
            Some(Action::Share) => if let Some(path) = target.path() {
                cx.requests.push(Request::Nearby(Some(path.into())));
            },
            Some(Action::InstallIcon) => if let Some(path) = target.path() {
                cx.requests.push(Request::InstallIcon(path.into()));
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
                    let tags = Tags::load(cx.sys);
                    let result = tags.toggle_serialized(tag, path)
                        .ok_or_else(|| String::from("Метка или путь не помещаются"))
                        .and_then(|s| cx.sys.write_file(tags::FILE, s.as_bytes()));
                    if let Err(error) = result {
                        cx.notify(Notice::new("Метка не сохранена", &error, Status::Danger));
                    } else {
                        cx.requests.push(Request::RefreshTags);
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

pub(crate) type Thumb = crate::system::Thumbnail;

pub(crate) fn wave_path(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("wav"))
}

pub(crate) fn video_path(path: &str) -> bool {
    orbita_sdk::view::workspace::files::viewer(path) == "video"
}

pub(crate) fn image_path(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| matches!(ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "pnm" | "ppm" | "pgm" | "pbm" | "tga" | "qoi"))
}

fn draw_file(ui: &mut crate::ui::Ui, e: &DirEntry, r: Rect, ink: crate::Color, thumb: Option<&Thumb>) {
    if let Some(photo) = thumb {
        ui.p.bitmap_card(r, 5., ui.theme.surface_sunken, || Some(photo.clone()));
    } else { super::icon_pack::documents::file(ui,&e.name,e.is_dir,r,ink); }
}

// One dispatcher for desktop icons, keyboard, pointer, and touch. Packages
// still go through review and shell scripts open as text unless explicitly run.
pub(crate) fn open_document(path: String, requests: &mut Vec<Request>) {
    if wave_path(&path) {
        requests.push(Request::Play(crate::shell::sound::Source::Files, Some(path)));
    } else {
        requests.push(Request::Open(AppKind::document(&path),Some(path)));
    }
}
