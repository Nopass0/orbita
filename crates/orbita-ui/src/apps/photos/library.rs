//! User operations in the shared image and movie catalogue. Popup items
//! capture both their action and target. A hot reload cannot reroute a click.
use super::{
    Photos,
    album::{Scope, Sort},
    collections::Issue,
};
use crate::{
    apps::{AppCx, AppKind, Request},
    geom::{Rect, Vec2},
    icons::Icon,
    input::Key,
    shell::{Notice, Status},
    system::parent_path,
    ui::{MenuItem, TextEdit},
};
use alloc::{string::String, vec, vec::Vec};
use orbita_abi::{appearance::Language, shell_actions as sdk};

#[derive(Default)]
pub(super) struct Library {
    pub query: TextEdit,
    pub finding: bool,
    pub form: Option<Form>,
    pub albums: bool,
    pub compact: bool,
    pub audio_grid: bool,
    pub recording: Option<(u64, bool, f32)>,
    pub opening_recording: Option<u64>,
    pub columns: usize,
    pub rail_offset: f32,
    pub album_offset: f32,
    pub jump: Option<f64>,
    pub focus: bool,
    pub hold: Option<(usize, Vec2, f64)>,
    pub stack: super::stack::Stack,
    menu: Vec<Choice>,
}

#[derive(Default)]
pub(super) struct Form {
    pub name: TextEdit,
    pub first: Option<String>,
    pub batch: Vec<String>,
}

#[derive(Clone)]
enum Choice {
    Global(&'static str),
    Item(&'static str, usize),
    Share(usize, String),
    Add(String, usize),
    Collect(Option<String>),
    Remove(String),
}

pub(super) fn kind(op: &str) -> bool {
    matches!(
        op,
        "all" | "pictures" | "videos" | "audio" | "starred" | "albums"
    )
}

impl Photos {
    pub(super) fn lib_label(&self, l: Language, op: &str) -> (&'static str, Icon) {
        use Icon::*;
        match op {
            "all" => (l.text("Все", "All"), IGrid),
            "pictures" => (l.text("Фото", "Photos"), IImage),
            "videos" => (l.text("Видео", "Videos"), IFilmstrip),
            "audio" => (l.text("Аудио", "Audio"), IVolume),
            "albums" => (l.text("Альбомы", "Albums"), IBook),
            "search" => (l.text("Поиск", "Search"), ISearch),
            "options" => (l.text("Параметры", "Options"), ITune),
            "camera" => (l.text("Камера", "Camera"), ICamera),
            "new-album" => (l.text("Новый альбом", "New album"), IPlus),
            "remove-album" => (l.text("Удалить альбом", "Remove album"), ITrash),
            "source" => (l.text("По папкам", "By folder"), IFolder),
            "name" => (l.text("По имени", "By name"), IList),
            "clips-first" => (l.text("Сначала видео", "Videos first"), IFilmstrip),
            "density" if self.album.scope == Scope::Audio => {
                if self.browse.audio_grid {
                    (l.text("Список", "List"), IList)
                } else {
                    (l.text("Плитки", "Grid"), IGrid)
                }
            }
            "density" => {
                if self.browse.compact {
                    (l.text("Увеличить миниатюры", "Larger thumbnails"), IZoomIn)
                } else {
                    (
                        l.text("Уменьшить миниатюры", "Smaller thumbnails"),
                        IZoomOut,
                    )
                }
            }
            "open" => (l.text("Открыть", "Open"), IOpenExternal),
            "share-app" => (l.text("Передать в приложение…", "Share with app…"), IShare),
            "choose-album" => (l.text("В альбом…", "Add to album…"), IBook),
            _ => {
                let (caption, icon, _) = self.label(l, op, false);
                (caption, icon)
            }
        }
    }

    pub(super) fn category_active(&self, op: &str) -> bool {
        if self.browse.albums {
            return op == "albums";
        }
        match &self.album.scope {
            Scope::All => op == "all",
            Scope::Stars => op == "starred",
            Scope::Photos => op == "pictures",
            Scope::Videos => op == "videos",
            Scope::Audio => op == "audio",
            Scope::Album(_) => op == "albums",
        }
    }

    pub(super) fn library_title(&self, l: Language) -> &str {
        if self.browse.form.is_some() {
            return l.text("Новый альбом", "New album");
        }
        if self.browse.albums {
            return l.text("Альбомы", "Albums");
        }
        match &self.album.scope {
            Scope::All => self
                .album
                .folder
                .as_deref()
                .and_then(|p| p.rsplit('/').next())
                .filter(|s| !s.is_empty())
                .unwrap_or(l.text("Медиатека", "Library")),
            Scope::Stars => l.text("Избранное", "Favorites"),
            Scope::Photos => l.text("Фото", "Photos"),
            Scope::Videos => l.text("Видео", "Videos"),
            Scope::Audio => l.text("Аудио", "Audio"),
            Scope::Album(name) => name,
        }
    }

    pub(super) fn switch_source(&mut self, cx: &mut AppCx, scope: Scope) {
        self.browse.albums = false;
        self.clear_query(cx);
        self.album.scope = scope;
        self.album.rebuild();
        self.changed(cx);
    }

    fn changed(&mut self, cx: &mut AppCx) {
        self.browse.focus = false;
        self.browse.hold = None;
        self.browse.stack = Default::default();
        self.browse.jump = Some(cx.ui.now);
        self.pending = None;
        self.offset = 0.;
        self.reveal = false;
        cx.ui
            .anims
            .remove(crate::ui::id2(cx.id("photo-grid-scroll"), 0x5c));
        cx.ui.anims.mark_active();
    }

    pub(super) fn open_item(&mut self, cx: &mut AppCx, index: usize) {
        if !self.album.grid.contains(&index) || self.saving() {
            return;
        }
        self.album.index = index;
        self.browse.focus = true;
        self.browse.hold = None;
        self.browse.stack = Default::default();
        self.leave_field(cx);
        if self.album.entries[index].movie() {
            let path = self.album.entries[index].path.clone();
            cx.requests.push(Request::Open(AppKind::Video, Some(path)));
        } else {
            self.select(index, 0.);
        }
        cx.ui.anims.mark_active();
    }

    fn field(&self, cx: &AppCx) -> bool {
        [cx.id("media-query"), cx.id("media-new")].contains(&cx.ui.focus.unwrap_or_default())
    }

    fn leave_field(&mut self, cx: &mut AppCx) {
        if self.field(cx) {
            cx.ui.focus = None;
            cx.ui.hide_keyboard = true;
        }
    }

    pub(super) fn clear_query(&mut self, cx: &mut AppCx) {
        self.leave_field(cx);
        self.browse.form = None;
        self.browse.finding = false;
        self.browse.query.set("");
        if !self.album.query.is_empty() {
            self.album.query.clear();
            self.album.rebuild();
        }
    }

    pub(super) fn update_query(&mut self, cx: &mut AppCx) {
        if self.browse.query.text.len() > 240 {
            let trimmed: String = self.browse.query.text.chars().take(60).collect();
            self.browse.query.set(&trimmed);
        }
        if self.album.query != self.browse.query.text {
            self.browse.albums = false;
            self.album.query.clone_from(&self.browse.query.text);
            self.album.rebuild();
            self.changed(cx);
        }
    }

    fn begin_album(&mut self, cx: &mut AppCx, first: Option<usize>) {
        let first = first
            .and_then(|i| self.album.entries.get(i))
            .map(|e| e.path.clone());
        self.browse.form = Some(Form {
            name: TextEdit::default(),
            first,
            batch: Vec::new(),
        });
        cx.ui.focus = Some(cx.id("media-new"));
        if cx.ui.touch {
            cx.ui.show_keyboard = true;
        }
        cx.ui.anims.mark_active();
    }

    pub(super) fn save_album(&mut self, cx: &mut AppCx) {
        let Some(input) = self.browse.form.take() else {
            return;
        };
        let name = input.name.text.trim();
        let result = if input.batch.is_empty() {
            self.album
                .catalog
                .create(cx.sys, name, input.first.as_deref())
        } else {
            self.album
                .catalog
                .insert(cx.sys, name, input.batch.clone(), true)
        };
        match result {
            Ok(()) => self.switch_source(cx, Scope::Album(name.into())),
            Err(issue) => {
                self.browse.form = Some(input);
                self.lib_error(cx, issue);
            }
        }
    }

    fn lib_error(&self, cx: &mut AppCx, e: Issue) {
        let l = cx.settings.language;
        cx.notify(
            Notice::new(
                l.text("Медиатека", "Library"),
                e.message(l),
                Status::Warning,
            )
            .from_app(AppKind::Photos),
        );
    }

    fn gallery_star(&mut self, cx: &mut AppCx, item: usize) {
        if !self.album.grid.contains(&item) {
            return;
        }
        self.album.index = item;
        if self.album.toggle(cx.sys).is_none() {
            self.lib_error(cx, Issue::Storage);
        }
        cx.ui.anims.mark_active();
    }

    fn popup(&mut self, cx: &mut AppCx, at: Vec2, rows: Vec<(Choice, MenuItem)>) {
        if rows.is_empty() {
            return;
        }
        let (actions, items) = rows.into_iter().unzip();
        self.browse.menu = actions;
        let w = (cx.ui.screen().w - 20.).clamp(128., 278.);
        let pos = Vec2::new(at.x.min(cx.ui.screen().right() - w - 8.).max(6.), at.y);
        cx.ui
            .open_keyboard_popup(cx.id("media-popup"), pos, w, items);
    }

    pub(super) fn may_offer(&self, cx: &AppCx, index: usize, path: &str) -> bool {
        cx.ui.has_file_recipients()
            && self.album.grid.contains(&index)
            && self
                .album
                .entries
                .get(index)
                .is_some_and(|e| e.stock.is_none() && e.path == path)
            && crate::apps::packages::Packages::can_offer_path(path)
            && cx
                .ui
                .views
                .photos
                .item
                .iter()
                .any(|i| sdk::PHOTOS_ITEM[i] == "share-app")
    }

    pub(super) fn offer(&self, cx: &mut AppCx, index: usize, path: &str) -> bool {
        if !self.may_offer(cx, index, path) {
            return false;
        }
        cx.requests.push(Request::ShareWithApp(path.into()));
        true
    }

    pub(super) fn item_menu(&mut self, cx: &mut AppCx, index: usize, at: Vec2) {
        let d = cx.ui.views.photos;
        if !self.album.grid.contains(&index) || d.item.iter().len() == 0 {
            return;
        }
        self.album.index = index;
        self.browse.focus = true;
        let mut rows = Vec::new();
        for i in d.item.iter() {
            let op = sdk::PHOTOS_ITEM[i];
            let (label, icon) = self.lib_label(cx.settings.language, op);
            let mut row = MenuItem::new(label, Some(icon));
            row.disabled =
                matches!(op, "folder" | "copy") && self.album.entries[index].stock.is_some();
            if op == "share-app" {
                let path = &self.album.entries[index].path;
                if self.may_offer(cx, index, path) {
                    rows.push((Choice::Share(index, path.clone()), row));
                }
            } else {
                rows.push((Choice::Item(op, index), row));
            }
        }
        self.popup(cx, at, rows);
    }

    fn option_menu(&mut self, cx: &mut AppCx, at: Vec2) {
        let mut rows = Vec::new();
        for i in cx.ui.views.photos.options.iter() {
            let op = sdk::PHOTOS_OPTIONS[i];
            if op == "remove-album"
                && (!matches!(&self.album.scope, Scope::Album(_)) || self.browse.albums)
            {
                continue;
            }
            let (label, icon) = self.lib_label(cx.settings.language, op);
            let mut row = MenuItem::new(label, Some(icon));
            row.danger = op == "remove-album";
            row.checked = matches!(
                (op, self.album.sort),
                ("source", Sort::Folder)
                    | ("name", Sort::Name)
                    | ("clips-first", Sort::VideosFirst)
            );
            rows.push((Choice::Global(op), row));
        }
        self.popup(cx, at, rows);
    }

    pub(super) fn add_selection(&mut self, cx: &mut AppCx, favorite: bool) {
        let Some(paths) = self.browse.stack.paths(&self.album) else {
            return;
        };
        if favorite {
            if self.album.star_many(cx.sys, &paths).is_none() {
                self.lib_error(cx, Issue::Storage);
                return;
            }
            self.browse.stack = Default::default();
        } else {
            let l = cx.settings.language;
            let mut rows = vec![(
                Choice::Collect(None),
                MenuItem::new(l.text("Новый альбом…", "New album…"), Some(Icon::IPlus)),
            )];
            for (name, entries) in &self.album.catalog.entries {
                let mut row = MenuItem::new(name, Some(Icon::IBook));
                row.checked = paths.iter().all(|p| entries.contains(p));
                rows.push((Choice::Collect(Some(name.clone())), row));
            }
            let screen = cx.ui.screen();
            let at = if screen.contains(cx.ui.mouse) {
                cx.ui.mouse
            } else {
                screen.center()
            };
            self.popup(cx, at, rows);
        }
        cx.ui.anims.mark_active();
    }

    fn membership(&mut self, cx: &mut AppCx, index: usize) {
        if self.album.catalog.entries.is_empty() {
            self.begin_album(cx, Some(index));
            return;
        }
        let mut rows = Vec::new();
        let path = &self.album.entries[index].path;
        for (name, items) in &self.album.catalog.entries {
            let mut row = MenuItem::new(name, Some(Icon::IBook));
            row.checked = items.contains(path);
            rows.push((Choice::Add(name.clone(), index), row));
        }
        self.popup(cx, cx.ui.mouse, rows);
    }

    fn picked(&mut self, cx: &mut AppCx, choice: Choice, area: Rect) {
        match choice {
            Choice::Global(op) => self.library_action(cx, op, area),
            Choice::Share(index, path) => {
                // Recheck the identity, filters and recipient after the popup
                // closes. Albums may have changed while the popup was open.
                self.offer(cx, index, &path);
            }
            Choice::Item(op, index) => {
                if !self.album.grid.contains(&index) {
                    return;
                }
                let path = &self.album.entries[index].path;
                match op {
                    "open" => self.open_item(cx, index),
                    "favorite" => self.gallery_star(cx, index),
                    "new-album" => self.begin_album(cx, Some(index)),
                    "choose-album" => self.membership(cx, index),
                    "folder" => cx
                        .requests
                        .push(Request::Open(AppKind::Files, Some(parent_path(path)))),
                    "copy" => {
                        let _ = cx.ui.clipboard.set_text(path);
                    }
                    _ => {}
                }
            }
            Choice::Collect(target) => {
                let Some(paths) = self.browse.stack.paths(&self.album) else {
                    return;
                };
                if let Some(name) = target {
                    match self.album.catalog.insert(cx.sys, &name, paths, false) {
                        Ok(()) => {
                            self.browse.stack = Default::default();
                            self.album.rebuild();
                            self.reveal = true;
                            cx.ui.anims.mark_active();
                        }
                        Err(issue) => self.lib_error(cx, issue),
                    }
                } else {
                    self.browse.stack = Default::default();
                    self.begin_album(cx, None);
                    if let Some(form) = &mut self.browse.form {
                        form.batch = paths;
                    }
                }
            }
            Choice::Add(name, index) => {
                if let Some(entry) = self.album.entries.get(index) {
                    match self.album.catalog.toggle(cx.sys, &name, &entry.path) {
                        Ok(()) => {
                            self.album.rebuild();
                            self.reveal = true;
                            cx.ui.anims.mark_active();
                        }
                        Err(issue) => self.lib_error(cx, issue),
                    }
                }
            }
            Choice::Remove(name) => match self.album.catalog.remove(cx.sys, &name) {
                Ok(()) => self.switch_source(cx, Scope::All),
                Err(issue) => self.lib_error(cx, issue),
            },
        }
    }

    pub(super) fn library_action(&mut self, cx: &mut AppCx, op: &str, area: Rect) {
        let l = cx.settings.language;
        cx.ui.anims.mark_active();
        match op {
            "all" => self.switch_source(cx, Scope::All),
            "pictures" => self.switch_source(cx, Scope::Photos),
            "videos" => self.switch_source(cx, Scope::Videos),
            "audio" => self.switch_source(cx, Scope::Audio),
            "starred" => self.switch_source(cx, Scope::Stars),
            "albums" => {
                self.clear_query(cx);
                self.browse.albums = true;
                self.changed(cx);
            }
            "search" => {
                self.browse.finding = true;
                self.browse.albums = false;
                self.browse.form = None;
                cx.ui.focus = Some(cx.id("media-query"));
                cx.ui.show_keyboard = cx.ui.touch;
            }
            "options" => self.option_menu(cx, Vec2::new(area.x, area.bottom() + 4.)),
            "camera" if !self.saving() => {
                self.clear_query(cx);
                self.pending = None;
                self.camera = Some(alloc::boxed::Box::default());
            }
            "new-album" => self.begin_album(cx, None),
            "remove-album" => {
                if let Scope::Album(name) = &self.album.scope {
                    let mut remove = MenuItem::new(
                        l.text("Удалить только альбом", "Remove album only"),
                        Some(Icon::ITrash),
                    );
                    remove.danger = true;
                    let cancel = MenuItem::new(l.text("Отмена", "Cancel"), Some(Icon::IClose));
                    self.popup(
                        cx,
                        cx.ui.mouse,
                        vec![
                            (Choice::Global("cancel"), cancel),
                            (Choice::Remove(name.clone()), remove),
                        ],
                    );
                }
            }
            "source" | "name" | "clips-first" => {
                self.album.sort = match op {
                    "name" => Sort::Name,
                    "clips-first" => Sort::VideosFirst,
                    _ => Sort::Folder,
                };
                self.album.rebuild();
                self.changed(cx);
            }
            "density" => {
                if self.album.scope == Scope::Audio {
                    self.browse.audio_grid = !self.browse.audio_grid;
                } else {
                    self.browse.compact = !self.browse.compact;
                }
                self.browse.jump = Some(cx.ui.now);
                self.reveal = true;
            }
            "folder" | "refresh" | "style" => self.action(cx, op, area),
            _ => {}
        }
    }

    /// Handle search before viewer shortcuts so a query like 'd' cannot
    /// silently toggle a favorite or 'r' rotate a previously viewed photo.
    pub(super) fn library_keys(&mut self, cx: &mut AppCx, area: Rect) -> bool {
        if let Some(choice) = cx
            .ui
            .take_popup_result(cx.id("media-popup"))
            .and_then(|i| self.browse.menu.get(i))
            .cloned()
        {
            self.picked(cx, choice, area);
            return true;
        }
        if self.browse.stack.holding() {
            if cx.ui.input.pressed(Key::Escape) {
                self.browse.stack = Default::default();
                self.browse.hold = None;
                cx.ui.interrupt_contact();
                cx.ui.keys_taken = true;
            }
            return true;
        }
        if !cx.focused || cx.ui.popup.is_some() || cx.ui.keys_taken {
            return true;
        }
        if self.browse.form.is_some() || self.field(cx) {
            if cx.ui.input.pressed(Key::Escape) {
                self.clear_query(cx);
                self.changed(cx);
                cx.ui.keys_taken = true;
            }
            return true;
        }
        if cx.ui.focus == Some(cx.id("media-tabs")) {
            if [Key::Home, Key::End, Key::Left, Key::Right, Key::Escape]
                .iter()
                .any(|&key| cx.ui.input.pressed(key))
            {
                return true;
            }
            if cx.ui.input.pressed(Key::Down) || cx.ui.input.pressed(Key::Enter) {
                cx.ui.focus = None;
                self.browse.focus = true;
                self.reveal = true;
                cx.ui.keys_taken = true;
                return true;
            }
        }
        let Some(ev) = cx.ui.input.keys.iter().find(|k| k.down && !k.mods.alt) else {
            return false;
        };
        let n = self.album.grid.len();
        let at = self
            .album
            .grid
            .iter()
            .position(|i| *i == self.album.index)
            .unwrap_or(0);
        let stride = self.browse.columns.max(1);
        use Key::*;
        let move_to = match (ev.mods.ctrl, ev.key) {
            (true, Space) if n > 0 && !self.browse.albums => {
                let index = self.album.grid[at];
                self.browse.stack.toggle(&self.album, index, cx.ui.now);
                cx.ui.anims.mark_active();
                None
            }
            (false, Escape) if self.browse.stack.active() => {
                self.browse.stack = Default::default();
                cx.ui.anims.mark_active();
                None
            }
            (false, Enter | Char('d')) if self.browse.stack.active() => {
                self.add_selection(cx, ev.key == Char('d'));
                None
            }
            (false, Char('c')) => {
                self.library_action(cx, "camera", area);
                None
            }
            (true, Char('f')) => {
                self.library_action(cx, "search", area);
                None
            }
            (true, Char('n')) => {
                self.begin_album(cx, None);
                None
            }
            (false, Escape) if self.browse.albums => {
                self.switch_source(cx, Scope::All);
                None
            }
            (false, Escape) if self.browse.finding || !self.album.query.is_empty() => {
                self.clear_query(cx);
                self.changed(cx);
                None
            }
            (false, Enter | Space) if n > 0 && !self.browse.albums => {
                self.open_item(cx, self.album.index);
                None
            }
            (false, Char('d')) if n > 0 && !self.browse.albums => {
                self.gallery_star(cx, self.album.index);
                None
            }
            (false, Right) => Some(at + 1),
            (false, Left) => Some(at.saturating_sub(1)),
            (false, Down) => Some(at + stride),
            (false, Up) => Some(at.saturating_sub(stride)),
            (false, PageDown) => Some(at + stride * 3),
            (false, PageUp) => Some(at.saturating_sub(stride * 3)),
            (false, Home) => Some(0),
            (false, End) => Some(n.saturating_sub(1)),
            _ => return false,
        };
        if let Some(next) = move_to
            && n > 0
            && !self.browse.albums
        {
            self.album.index = self.album.grid[next.min(n - 1)];
            self.browse.focus = true;
            self.reveal = true;
        }
        cx.ui.keys_taken = true;
        cx.ui.anims.mark_active();
        true
    }
}
