//! Pointer capture for the desktop and all Explorer windows. Targets are
//! regenerated from clipped, visible controls. Filesystem work starts once,
//! on release, and goes through the Explorer process when one is involved.
use super::*;
use crate::apps::explorer::{file_icon, tags};
use crate::geom::Radii;
use crate::input::MouseButtons;
use crate::system::{DirEntry, join_path};
use crate::tokens::radius;
use orbita_sdk::view::workspace::transfer::Move;

pub(super) const HOME: &str = "/home/user";

#[cfg(all(test, feature = "system"))]
mod tests;

struct Selection {
    origin: Vec2,
    owner: Option<u64>,
    from: String,
    names: Vec<String>,
}

struct Target {
    layer: u32,
    owner: Option<u64>,
    rect: Rect,
    path: String,
}

#[derive(Default)]
pub(crate) struct DragState {
    selection: Option<Selection>,
    target: Option<Target>,
    candidate: Option<(String, Option<Move>)>,
    dragging: bool,
}

impl DragState {
    pub(crate) fn begin(&mut self, input: &FrameInput) {
        self.target = None;
        let Some(selection) = &self.selection else { return };
        if let Some(mouse) = input.mouse.filter(|_| !input.pressed(Key::Escape)
            && !input.buttons.has(MouseButtons::RIGHT)) {
            self.dragging |= mouse.sub(selection.origin).length() >= 6.;
        } else {
            *self = Self::default();
        }
    }

    pub(crate) fn arm(&mut self, origin: Vec2, owner: Option<u64>, dir: &str, names: Vec<String>) {
        if !names.is_empty() {
            self.selection = Some(Selection { origin, owner, from: dir.into(), names });
        }
    }

    pub(crate) fn active(&self) -> bool { self.dragging }
    pub(crate) fn reject(&mut self) { self.target = None; }
}

impl Ui {
    pub(crate) fn drop_folder(&mut self, rect: Rect, path: &str, owner: Option<u64>) {
        if self.drag_hover(rect) {
            self.files.target = Some(Target {
                layer: self.current_layer(), rect, owner, path: path.into(),
            });
        }
    }

    pub(crate) fn drop_entry(&mut self, rect: Rect, dir: &str, entry: &DirEntry, owner: u64) {
        if self.drag_hover(rect) {
            if entry.is_dir {
                self.drop_folder(rect, &join_path(dir, &entry.name), Some(owner));
            } else {
                self.files.target = None;
            }
        }
    }

    pub(crate) fn drag_scroll(&mut self, viewport: Rect, content: f32, offset: &mut f32) {
        if !self.files.active() || !self.hovering(viewport) || self.left_released() { return; }
        let edge = 26f32.min(viewport.h * 0.25);
        let speed = (edge - viewport.bottom() + self.mouse.y).max(0.)
                  - (edge - self.mouse.y + viewport.y).max(0.);
        if speed != 0. {
            let next = (*offset + speed * 18. * self.dt).clamp(0., (content - viewport.h).max(0.));
            if next != *offset { *offset = next; self.anims.mark_active(); }
        }
    }
}

impl Desktop {
    pub(super) fn refresh_icons(&mut self) {
        let Ok(entries) = self.sys.list_dir(HOME) else { return };
        self.icons.retain(|i| entries.iter().any(|e| e.name == i.name && e.is_dir == i.is_dir));
        for e in entries {
            if e.name.starts_with('.') || self.icons.iter().any(|i| i.name == e.name) { continue; }
            let path = join_path(HOME, &e.name);
            self.icons.push(DesktopIcon {
                path, icon: file_icon(&e.name, e.is_dir), name: e.name, is_dir: e.is_dir, selected: false,
            });
        }
        self.photos.retain(|(path, _)| self.icons.iter().any(|i| &i.path == path));
        self.icon_positions.retain(|path, _| self.icons.iter().any(|i| &i.path == path));
    }

    pub(super) fn grid(&self) -> (usize, usize) {
        let s = self.ui.screen();
        let rows = (((s.h - self.work_area().y - 90.) / 104.) as usize).max(1);
        let cols = (((s.w - 10.) / 100.) as usize).max(1);
        (rows, rows * cols)
    }

    pub(super) fn icon_rect(&self, slot: usize, rows: usize) -> Rect {
        Rect::new(18. + (slot / rows) as f32 * 100.,
            self.work_area().y + 16. + (slot % rows) as f32 * 104., 92., 98.)
    }

    fn place_icons(&mut self, names: &[String], mouse: Vec2) {
        let (rows, capacity) = self.grid();
        let slot = (((mouse.x - 14.) / 100.) as usize * rows
            + (((mouse.y - self.work_area().y - 13.) / 104.) as usize).min(rows - 1)).min(capacity - 1);
        let mut free = (slot..capacity).chain(0..slot).filter(|i| {
            !self.icon_positions.iter().any(|(p, j)| j == i && !names.iter().any(|name| p.rsplit('/').next() == Some(name)))
        }).take(names.len()).collect::<Vec<_>>();
        for (name, pos) in names.iter().zip(free.drain(..)) {
            self.icon_positions.insert(join_path(HOME, name), pos);
        }
    }

    pub(super) fn finish_file_drag(&mut self) {
        let mut drag = core::mem::take(&mut self.ui.files);
        let Some(selection) = &drag.selection else { return };
        let released = self.ui.left_released();
        if !drag.dragging {
            if !released { self.ui.files = drag; }
            return;
        }
        let live = |owner: u64| self.windows.iter().any(|w| win_key(w.id, 0) == owner &&
            !w.closing && !w.minimized && matches!(w.app, App::Files(_)));
        if !selection.owner.is_none_or(live) { return; }
        let target = drag.target.take().filter(|d| self.ui.unobscured(d.layer) && d.owner.is_none_or(live));
        let rearrange = target.as_ref().is_some_and(|d| d.owner.is_none() && d.path == HOME && selection.from == HOME);
        // Validate a group once per destination. No per-frame rebuilds of
        // the name set while a pointer travels inside the same folder.
        if let Some(d) = &target && drag.candidate.as_ref().is_none_or(|(path, _)| *path != d.path) {
            drag.candidate = Some((d.path.clone(), Move::new(&selection.from, &d.path, selection.names.clone())));
        }
        let lang = self.settings.language;
        if !released {
            let valid = rearrange || (target.is_some() && matches!(drag.candidate, Some((_, Some(_)))));
            let t = self.ui.theme;
            let color = if valid { t.accent } else { t.danger };
            self.ui.cursor = if valid { CursorKind::Move } else { CursorKind::Forbidden };
            let action = if rearrange { lang.text("Разместить", "Arrange") }
                else if valid { lang.text("Переместить", "Move") }
                else { lang.text("Перенос недоступен", "Cannot move here") };
            let item = if selection.names.len() == 1 { selection.names[0].clone() }
                else { format!("{} {}", selection.names.len(), lang.text("объектов", "items")) };
            let mut label = format!("{action} · {item}");
            if let Some(d) = &target {
                if d.rect != self.ui.screen() {
                    self.ui.p.rect_ex(d.rect, Radii::all(radius::LG),
                        Paint::Solid(color.percent(0.1)), 2., color);
                }
                if valid && !rearrange {
                    label.push_str(" → ");
                    label.push_str(if d.path == HOME { lang.text("Домашняя", "Home") }
                        else { d.path.rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or("/") });
                }
            }
            let screen = self.ui.screen();
            let width = (self.ui.p.measure(&text::LABEL_13, &label) + 28.).min(self.design.drag_width).min(screen.w);
            let height = self.design.drag_height;
            let r = Rect::new((self.ui.mouse.x + 19.).min(screen.right() - width - 6.).max(0.),
                (self.ui.mouse.y + 20.).min(screen.bottom() - height - 7.).max(0.), width, height);
            self.ui.p.rect_ex(r, Radii::all(self.design.drag_radius.min(height * 0.5)), Paint::Solid(t.surface_raised), 1.5, color);
            self.ui.p.text_in(r.inset_xy(10., 0.), &text::LABEL_13, &label, t.ink, 0.5);
            self.ui.files = drag;
            return;
        }
        let Some(target) = target else { return };
        if rearrange { self.place_icons(&selection.names, self.ui.mouse); return; }
        let Some((_, Some(plan))) = drag.candidate else {
            self.notify(Notice::new(lang.text("Перенос", "Move"),
                lang.text("Выберите другую папку", "Choose another folder"), Status::Warning));
            return;
        };
        if let Some(id) = selection.owner.or(target.owner) {
            let Some(w) = self.windows.iter_mut().find(|w| win_key(w.id, 0) == id) else { return };
            let App::Files(app) = &mut w.app else { return };
            if let Some(posted) = app.post_move(&plan) {
                if posted && target.owner.is_none() {
                    self.pending_placement = Some((plan, self.ui.mouse));
                } else if !posted {
                    self.notify(Notice::new(lang.text("Перенос", "Move"), lang.text("Очередь занята", "Queue full"), Status::Warning));
                }
                return;
            }
        }
        // Only desktop-to-desktop moves and the local demo reach this port.
        let status = if self.sys.list_dir(plan.target()).is_ok_and(|entries|
            entries.iter().any(|e| plan.names().contains(&e.name))) { "conflict" }
        else {
            match plan.apply(|a, b| self.sys.rename(a, b)) {
                Ok(()) => {
                    if let Ok(index) = self.sys.read_file(tags::FILE)
                        && let Some(text) = tags::Tags::decode(&index).moved(&plan)
                        && self.sys.write_file(tags::FILE, text.as_bytes()).is_err() { "untagged" }
                    else { "moved" }
                }
                Err((_, true)) => "failed",
                Err((_, false)) => "partial",
            }
        };
        if target.owner.is_none() { self.pending_placement = Some((plan.clone(), self.ui.mouse)); }
        self.finish_move(plan, status);
    }

    pub(super) fn finish_move(&mut self, plan: Move, status: &str) {
        let moved = matches!(status, "moved" | "untagged");
        for w in &mut self.windows {
            if let App::Files(app) = &mut w.app {
                app.refresh_move(&plan, moved, self.sys.as_mut());
            }
        }
        if plan.source() == HOME || plan.target() == HOME { self.refresh_icons(); }
        if self.pending_placement.as_ref().is_some_and(|(p, _)| p == &plan)
            && let Some((_, mouse)) = self.pending_placement.take() && moved {
            self.place_icons(plan.names(), mouse);
        }
        let lang = self.settings.language;
        let (message, level) = match status {
            "moved" => (lang.text("Перемещено", "Moved"), Status::Success),
            "partial" => (lang.text("Перенесена только часть файлов", "Only some items moved"), Status::Danger),
            "conflict" => (lang.text("Имя уже занято", "Name already exists"), Status::Warning),
            "untagged" => (lang.text("Перемещено без меток", "Moved without tags"), Status::Warning),
            _ => (lang.text("Не удалось переместить", "Move failed"), Status::Danger),
        };
        self.notify(Notice::new(message, &format!("{} → {}", plan.names().len(), plan.target()), level));
    }
}
