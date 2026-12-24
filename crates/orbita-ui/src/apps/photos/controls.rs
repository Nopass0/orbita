//! Only SDK-registered actions reach the viewer. The popup captures its own
//! action order, including when the user edits the layout while it is open.
use super::{Album, Operation, Photos, album::PICTURES};
use crate::{
    apps::{AppCx, AppKind, Request, ShellDesign},
    geom::{Rect, Vec2},
    gfx::Paint,
    icons::Icon,
    input::Key,
    shell::{Notice, Status},
    system::parent_path,
    tokens::{Theme, text},
    ui::{CursorKind, MenuItem, id, id2},
};
use alloc::{format, vec::Vec};
use orbita_abi::{appearance::Language, shell_actions as sdk};

impl Photos {
    pub(super) fn label(
        &self,
        l: Language,
        action: &str,
        full: bool,
    ) -> (&'static str, Icon, &'static str) {
        use Icon::*;
        match action {
            "gallery" => (l.text("Галерея", "Gallery"), IGrid, "G"),
            "all" => (l.text("Все", "All"), IGrid, ""),
            "starred" => (l.text("Избранное", "Favorites"), IHeart, ""),
            "previous" => (l.text("Назад", "Previous"), IChevL, "←"),
            "next" => (l.text("Вперёд", "Next"), IChevR, "→"),
            "favorite" if self.album.starred(self.album.index) => (
                l.text("Убрать из избранного", "Remove from favorites"),
                IHeartSolid,
                "D",
            ),
            "favorite" => (l.text("В избранное", "Add to favorites"), IHeart, "D"),
            "rotate" => (l.text("Повернуть вправо", "Rotate right"), IRotate, "R"),
            "left" => (
                l.text("Повернуть влево", "Rotate left"),
                IRotateLeft,
                "Shift R",
            ),
            "play" if self.slide.is_some() => (
                l.text("Остановить показ", "Stop slideshow"),
                IPause,
                "Space",
            ),
            "play" if self.motion_playing() => {
                (l.text("Пауза", "Pause animation"), IPause, "Space")
            }
            "play" if self.is_motion() => {
                (l.text("Воспроизвести", "Play animation"), IPlay, "Space")
            }
            "play" => (l.text("Слайд-шоу", "Slideshow"), IPlay, "Space"),
            "info" => (l.text("Сведения", "Info"), IInfo, "I"),
            "save" => (
                l.text("Сохранить копию", "Save a copy"),
                IDownload,
                "Ctrl S",
            ),
            "scale" | "actual" => (l.text("Исходный размер", "Actual size"), IFit, "1"),
            "fit" => (l.text("Вписать в окно", "Fit to window"), IFit, "0"),
            "smaller" => (l.text("Уменьшить", "Zoom out"), IZoomOut, "−"),
            "larger" => (l.text("Увеличить", "Zoom in"), IZoomIn, "+"),
            "strip" => (l.text("Лента снимков", "Filmstrip"), IFilmstrip, "T"),
            "fullscreen" if full => (
                l.text("Выйти из полного экрана", "Exit full screen"),
                ICollapse,
                "Esc",
            ),
            "fullscreen" => (l.text("На весь экран", "Full screen"), IFullscreen, "F11"),
            "folder" => (l.text("Открыть папку", "Open folder"), IFolder, "Ctrl O"),
            "refresh" => (l.text("Обновить", "Refresh"), IRefresh, "F5"),
            "style" => (l.text("Оформление «Фото»", "Photos design"), IPalette, ""),
            "copy" => (l.text("Копировать путь", "Copy path"), ICopy, "Ctrl C"),
            "wallpaper" => (l.text("Сделать фоном", "Set as wallpaper"), IImage, ""),
            _ => (l.text("Ещё", "More"), IMore, ""),
        }
    }
    fn checked(&self, op: &str, cx: &AppCx) -> bool {
        match op {
            "favorite" => self.album.starred(self.album.index),
            "play" => self.slide.is_some() || self.motion_playing(),
            "info" => self.info,
            "strip" => self.strip.unwrap_or(cx.ui.views.photos.film),
            "all" => !self.album.filtered,
            "starred" => self.album.filtered,
            _ => false,
        }
    }
    fn enabled(&self, op: &str, cx: &AppCx) -> bool {
        if self.saving() && op != "info" {
            return false;
        }
        if self.gallery
            && !matches!(
                op,
                "all" | "starred" | "folder" | "style" | "refresh" | "enter" | "fullscreen"
            )
        {
            return false;
        }
        match op {
            "play" if self.is_motion() => true,
            "previous" | "next" | "play" | "strip" => self.album.visible.len() > 1,
            "copy" => self.album.selected().is_some_and(|e| e.stock.is_none()),
            "save" | "rotate" | "left" | "wallpaper" => {
                self.image.is_some()
                    && !self
                        .pending
                        .as_ref()
                        .is_some_and(|p| matches!(p.operation, Operation::Rotate(_)))
            }
            "fit" | "info" | "scale" | "actual" | "larger" | "smaller" => self.image.is_some(),
            "fullscreen" => !cx.ui.touch,
            _ => true,
        }
    }

    fn show_menu(&mut self, cx: &mut AppCx, at: Vec2) {
        let lang = cx.settings.language;
        let full = cx.ui.fullscreen == Some(cx.wid);
        self.menu = cx
            .ui
            .views
            .photos
            .menu
            .iter()
            .map(|i| sdk::PHOTOS_MENU[i])
            .filter(|op| !cx.ui.touch || *op != "fullscreen")
            .collect();
        let mut items = Vec::with_capacity(self.menu.len());
        for &op in &self.menu {
            let (label, icon, key) = self.label(lang, op, full);
            let mut item = MenuItem::new(label, Some(icon));
            if !cx.ui.touch && !key.is_empty() {
                item = item.kbd(key);
            }
            item.disabled = !self.enabled(op, cx);
            item.checked = self.checked(op, cx);
            items.push(item);
        }
        let w = if cx.ui.touch { 252. } else { 284. };
        let anchor = Vec2::new((at.x - w + 42.).max(6.), at.y);
        cx.ui
            .open_keyboard_popup(cx.id("photo-menu"), anchor, w, items);
    }

    fn refresh(&mut self, cx: &mut AppCx) {
        let old = (!self.gallery)
            .then(|| self.album.selected().map(|v| v.path.clone()))
            .flatten();
        let (mut album, _) = Album::new(cx.sys, self.album.folder.as_deref());
        album.scope = self.album.scope.clone();
        album.sort = self.album.sort;
        album.query.clone_from(&self.album.query);
        album.rebuild();
        let restore = old.and_then(|path| {
            album
                .visible
                .iter()
                .copied()
                .find(|&i| album.entries[i].path == path)
        });
        self.album = album;
        self.library();
        self.cards.clear();
        self.accessed.clear();
        self.durations.clear();
        self.signals.clear();
        self.labels.clear();
        self.offset = 0.;
        if let Some(i) = restore {
            self.select(i, 0.);
        }
    }

    fn favorite(&mut self, cx: &mut AppCx) {
        let prior = self.album.position().unwrap_or(0);
        if self.album.toggle(cx.sys).is_none() {
            let l = cx.settings.language;
            cx.notify(
                Notice::new(
                    l.text("Избранное", "Favorites"),
                    l.text("Не удалось сохранить список", "Could not save favorites"),
                    Status::Warning,
                )
                .from_app(AppKind::Photos),
            );
        } else if self.album.filtered {
            if self.album.visible.is_empty() {
                self.library();
            } else {
                let next = self.album.visible[prior.min(self.album.visible.len() - 1)];
                self.image = None;
                self.select(next, 1.);
            }
        }
    }

    pub(super) fn action(&mut self, cx: &mut AppCx, op: &str, r: Rect) {
        if !self.enabled(op, cx) {
            return;
        }
        cx.ui.anims.mark_active();
        self.gesture.hide_at = None;
        if op != "play" {
            self.slide = None;
        }
        match op {
            "gallery" => {
                self.page.leave(cx.ui.now);
                self.library();
            }
            "previous" => self.step(-1),
            "next" => self.step(1),
            "first" | "last" => {
                let first = op == "first";
                if let Some(&i) = if first {
                    self.album.visible.first()
                } else {
                    self.album.visible.last()
                } {
                    self.select(i, if first { -1. } else { 1. });
                }
            }
            "enter" => {
                if self.album.position().is_some() {
                    self.select(self.album.index, 0.);
                }
            }
            "refresh" => self.refresh(cx),
            "all" | "starred" => {
                self.album.filter(op == "starred");
                self.offset = 0.;
                self.reveal = false;
            }
            "favorite" => self.favorite(cx),
            "folder" => {
                let dir = if self.gallery {
                    self.album.folder.clone()
                } else {
                    self.album
                        .selected()
                        .filter(|e| e.stock.is_none())
                        .map(|e| parent_path(&e.path))
                };
                cx.requests.push(Request::Open(
                    AppKind::Files,
                    Some(dir.unwrap_or_else(|| PICTURES.into())),
                ));
            }
            "style" => cx
                .requests
                .push(Request::AppDesign(AppKind::Photos, ShellDesign::Edit)),
            "menu" => self.show_menu(cx, Vec2::new(r.x, r.bottom() + 4.)),
            "fullscreen" => cx.ui.fullscreen = (cx.ui.fullscreen != Some(cx.wid)).then_some(cx.wid),
            "play" if self.is_motion() && self.slide.is_none() => self.toggle_playback(cx.ui),
            "play" => {
                self.slide = if self.slide.is_some() {
                    None
                } else {
                    Some(cx.ui.now + cx.ui.views.photos.slide)
                };
            }
            "info" => self.info = !self.info,
            "strip" => self.strip = Some(!self.checked("strip", cx)),
            "left" | "rotate" => self.schedule(Operation::Rotate(op == "rotate")),
            "save" => self.schedule(Operation::Save { background: false }),
            "copy" => {
                if let Some(e) = self.album.selected() {
                    let _ = cx.ui.clipboard.set_text(&e.path);
                }
            }
            "wallpaper" => {
                if let Some(e) = self.album.selected() {
                    if self
                        .image
                        .as_ref()
                        .is_some_and(|p| p.turns != 0 || p.motion.is_some())
                        || (e.stock.is_none() && !e.path.starts_with("/home/user/"))
                    {
                        self.schedule(Operation::Save { background: true });
                    } else if let Some(preset) = e.stock {
                        cx.settings.custom_wallpaper = false;
                        cx.settings.wallpaper = preset;
                    } else {
                        cx.requests.push(Request::Wallpaper(e.path.clone()));
                    }
                }
            }
            "fit" | "scale" | "actual" | "smaller" | "larger" => {
                let zoom = match op {
                    "smaller" => self.zoom.target.zoom / 1.25,
                    "larger" => self.zoom.target.zoom * 1.25,
                    "actual" | "scale" => 1. / self.fit,
                    _ => 1.,
                };
                self.gesture.focus = Some((zoom, Vec2::ZERO));
            }
            _ => {}
        }
    }

    pub(super) fn keyboard(&mut self, cx: &mut AppCx, area: Rect) {
        if self.gallery && self.library_keys(cx, area) {
            return;
        }
        if let Some(op) = cx
            .ui
            .take_popup_result(cx.id("photo-menu"))
            .and_then(|i| self.menu.get(i))
            .copied()
        {
            self.action(cx, op, area);
            return;
        }
        if !cx.focused || cx.ui.popup.is_some() || cx.ui.keys_taken {
            return;
        }
        let Some(key) = cx.ui.input.keys.iter().find(|k| k.down && !k.mods.alt) else {
            return;
        };
        use Key::*;
        let op = match (key.mods.ctrl, key.key) {
            (true, Char('s')) => "save",
            (true, Char('c')) => "copy",
            (true, Char('o')) => "folder",
            (false, Escape) if self.slide.is_some() => "play",
            (false, Escape) if !self.gallery && self.info => "info",
            (false, Escape | Char('g')) if !self.gallery => "gallery",
            (false, Enter) if self.gallery => "enter",
            (false, F(5)) => "refresh",
            (false, Right | PageDown) => "next",
            (false, Left | PageUp) => "previous",
            (false, Home) => "first",
            (false, End) => "last",
            (false, Char('r')) if key.mods.shift => "left",
            (false, Char('r')) => "rotate",
            (false, Char('d')) => "favorite",
            (false, Char('t')) => "strip",
            (false, Char('i')) => "info",
            (false, Char('f')) => "fullscreen",
            (false, Space) => "play",
            (_, Char('+' | '=')) => "larger",
            (_, Char('-')) => "smaller",
            (_, Char('0')) => "fit",
            (_, Char('1')) => "actual",
            _ => return,
        };
        cx.ui.keys_taken = true;
        self.action(cx, op, area);
    }

    pub(super) fn button(&mut self, cx: &mut AppCx, base: u64, r: Rect, op: &str, t: Theme) {
        let d = cx.ui.views.photos;
        let touch = cx.ui.touch;
        let (label, mut icon, key) =
            self.label(cx.settings.language, op, cx.ui.fullscreen == Some(cx.wid));
        let enabled = self.enabled(op, cx);
        let on = self.checked(op, cx);
        let uid = id2(base, id(op));
        let hit = if enabled {
            cx.ui.interact(uid, r)
        } else {
            Default::default()
        };
        let hover = cx.ui.hover_t(uid, hit.hovered && !touch);
        let press = cx.ui.hover_t(id2(uid, 9), hit.down);
        let favorite = cx.ui.hover_t(id2(uid, 10), on && op == "favorite");
        let fill = if on && !touch {
            t.accent_soft
        } else {
            t.ink.fade(0.)
        };
        let pad = if touch { 2. } else { 1. };
        let radius = if touch { r.h * 0.5 } else { d.radius };
        let mix = 0.14 * press + (1. - press) * hover * 0.08;
        cx.ui
            .p
            .rect(r.inset(pad), radius, Paint::Solid(fill.mix(t.ink, mix)));
        if hit.hovered {
            cx.ui.cursor = CursorKind::Hand;
            if !touch {
                if !key.is_empty() {
                    cx.ui.show_tooltip(&format!("{label}   {key}"), r);
                } else {
                    cx.ui.show_tooltip(label, r);
                }
            }
        }
        let color = if !enabled {
            t.ink.fade(0.32)
        } else if op == "favorite" && on {
            t.amb_rose
        } else if on {
            t.accent_text
        } else {
            t.ink.fade(if touch { 0.97 } else { 0.92 })
        };
        if op == "scale" {
            let percent = self.fit * self.zoom.sample(cx.ui.now).zoom * 100.;
            let s = if self.image.is_some() {
                format!("{percent:.0}%")
            } else {
                "—".into()
            };
            cx.ui.p.text_in(r, &text::LABEL_SM, &s, color, 0.5);
        } else {
            if op == "gallery" && touch {
                icon = Icon::IChevL;
            }
            let size = if touch { d.icon + 4. } else { d.icon };
            let pop = 0.70 * favorite * (1. - favorite);
            let size = size.min(r.h - 4.).min(r.w - 4.) * (1. - 0.10 * press + 0.045 * hover + pop);
            cx.ui.icon(icon, r.center_box(size, size), color);
        }
        if hit.clicked {
            self.action(cx, op, r);
        }
    }

    pub(in crate::apps) fn title_bar(&mut self, cx: &mut AppCx, area: Rect) {
        if self.gallery || cx.ui.touch || area.w < 28. {
            return;
        }
        self.header = true;
        let d = cx.ui.views.photos;
        let step = d.step.min(area.w);
        let count = (area.w / step) as usize;
        let total = d.tools.iter().len().min(count);
        let mut row = area.center_box(total as f32 * step, area.h);
        let mut menu = false;
        let base = cx.id("photo-head");
        for op in d.tools.iter().map(|i| sdk::PHOTOS_TOOLS[i]) {
            if row.w < step - 0.01 {
                break;
            }
            if !menu && op != "menu" && row.w < step * 2. - 0.01 {
                continue;
            }
            let (r, rest) = row.split_left(step);
            row = rest;
            menu |= op == "menu";
            self.button(cx, base, r, op, cx.ui.theme);
        }
    }

    pub(super) fn status(&mut self, cx: &mut AppCx, r: Rect, header: bool) {
        let d = cx.ui.views.photos;
        let t = cx.ui.theme;
        let base = cx.id("photo-status");
        cx.ui.p.rect(r, 0., Paint::Solid(d.surface.color(t)));
        cx.ui
            .p
            .rect(r.split_top(1.).0, 0., Paint::Solid(t.stroke_subtle));
        let h = (r.h - 6.).min(d.step);
        let mut row = r.center_box(r.w - 16., h);
        let w = h.min(36.);
        if !header {
            for op in ["menu", "gallery"] {
                if row.w > w + 46. {
                    let (b, rest) = row.split_left(w);
                    row = rest;
                    self.button(cx, base, b, op, t);
                }
            }
        }
        let width = |op: &str| if op == "scale" { 56. } else { w };
        let mut toolbar = 0.;
        let mut n = 0;
        for op in d.status.iter().map(|i| sdk::PHOTOS_STATUS[i]) {
            let next = toolbar + width(op);
            if next > row.w {
                break;
            }
            toolbar = next;
            n += 1;
        }
        let (mut meta, mut tools) = row.split_right(toolbar);
        for op in d.status.iter().take(n).map(|i| sdk::PHOTOS_STATUS[i]) {
            let (b, rest) = tools.split_left(width(op));
            tools = rest;
            self.button(cx, base, b, op, t);
        }
        if meta.w < 46. {
            return;
        }
        meta = meta.inset_xy(8., 0.);
        if let Some(pos) = self.album.position() {
            let count = format!("{} / {}", pos + 1, self.album.visible.len());
            let w = cx.ui.p.measure(&text::LABEL_SM, &count);
            if meta.w >= w {
                let (slot, rest) = meta.split_left(w + 24.);
                cx.ui.p.text_in(slot, &text::LABEL_SM, &count, t.ink, 0.);
                meta = rest;
            }
        }
        if let Some(pic) = self.image.as_ref().filter(|_| meta.w > 78.) {
            let (w, h) = pic.image.dimensions();
            let size = super::inspect::byte_size(pic.bytes, cx.settings.language);
            let detail = format!("{w} × {h}     {}     {size}", pic.kind);
            let s = cx.ui.p.ellipsize(&text::LABEL_SM, &detail, meta.w);
            cx.ui.p.text_in(meta, &text::LABEL_SM, &s, t.ink_muted, 0.);
        }
    }

    fn glass(&self, cx: &mut AppCx, r: Rect, t: Theme) {
        let d = cx.ui.views.photos;
        cx.ui
            .lens(r, r.h * 0.5, d.floating.color(t).fade(d.opacity));
        if cx.ui.app_icons.depth <= 0.002 {
            cx.ui.p.stroke_rect(r, r.h * 0.5, 1., t.stroke_subtle);
        }
    }

    pub(super) fn phone_top(&mut self, cx: &mut AppCx, area: Rect, t: Theme) {
        let d = cx.ui.views.photos;
        let base = cx.id("photo-top");
        let n = d.top.iter().len();
        let gap = 8.;
        let has_title = d.top.iter().any(|i| sdk::PHOTOS_TOP[i] == "title");
        let mut width = area.w;
        let mut step = (area.w / n as f32 - gap).min(area.h);
        if has_title {
            width = (area.w - (n - 1) as f32 * (step + gap)).min(208.);
        }
        let mut x = area.x;
        let actual_width = if has_title { width } else { step };
        step = step.max(20.);
        let spacing = (area.w - actual_width - step * (n - 1) as f32) / (n - 1) as f32;
        for op in d.top.iter().map(|i| sdk::PHOTOS_TOP[i]) {
            let w = if op == "title" { width } else { step };
            let r = Rect::new(x, area.y, w, area.h);
            x += w + spacing;
            if op == "title" {
                if w < 72. {
                    continue;
                }
                let name = self.title(cx.settings.language);
                let title = cx.ui.p.ellipsize(&text::LABEL_13, &name, r.w - 26.);
                let second = self
                    .image
                    .as_ref()
                    .map(|pic| {
                        let (w, h) = pic.image.dimensions();
                        if pic.camera.time.is_empty() {
                            format!("{w} × {h}")
                        } else {
                            pic.camera.time.clone()
                        }
                    })
                    .unwrap_or_default();
                let second = cx.ui.p.ellipsize(&text::LABEL_SM, &second, r.w - 26.);
                let tw = cx
                    .ui
                    .p
                    .measure(&text::LABEL_13, &title)
                    .max(cx.ui.p.measure(&text::LABEL_SM, &second));
                let pill = r.center_box((tw + 32.).min(w), r.h);
                self.glass(cx, pill, t);
                let (top, sub) =
                    pill.inset_xy(6., 5.)
                        .split_top(if second.is_empty() { pill.h } else { 20. });
                cx.ui.p.text_in(top, &text::LABEL_13, &title, t.ink, 0.5);
                cx.ui
                    .p
                    .text_in(sub, &text::LABEL_SM, &second, t.ink_muted, 0.5);
                if cx.ui.interact(id2(base, id(op)), pill).clicked {
                    self.action(cx, "info", pill);
                }
            } else {
                self.glass(cx, r, t);
                self.button(cx, base, r, op, t);
            }
        }
    }

    pub(super) fn phone_bottom(&mut self, cx: &mut AppCx, area: Rect, t: Theme) {
        let d = cx.ui.views.photos;
        let base = cx.id("photo-phone");
        let n = d.phone.iter().len().min((area.w / 38.) as usize);
        if n == 0 {
            return;
        }
        let groups = n >= 3 && area.w > n as f32 * 42. + 20.;
        let step = ((area.w - if groups { 24. } else { 0. }) / n as f32).min(d.tap);
        let h = area.h.min(step);
        let mid = if groups { n - 2 } else { n };
        let block = area.center_box(mid as f32 * step, h);
        self.glass(cx, block, t);
        for (k, op) in d
            .phone
            .iter()
            .take(n)
            .map(|i| sdk::PHOTOS_PHONE[i])
            .enumerate()
        {
            let edge = groups && (k == 0 || k == n - 1);
            let x = if edge {
                if k == 0 { area.x } else { area.right() - step }
            } else {
                block.x + (k - usize::from(groups)) as f32 * step
            };
            let r = Rect::new(x, block.y, step, h);
            if edge {
                self.glass(cx, r, t);
            }
            self.button(cx, base, r, op, t);
        }
    }
}
