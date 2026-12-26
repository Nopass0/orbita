//! Portrait switcher. Only foreground windows execute their UI. Neighboring
//! cards draw bounded in-memory thumbnails and actions target stable IDs.
use super::*;

mod cache;
mod draw;
mod gesture;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct Tasks {
    surfaces: cache::Surfaces,
    showing: bool,
    pub(super) lifted: Option<(u64, transition::Pose)>,
    motion: gesture::Deck,
}

impl Tasks {
    pub(super) fn visibility(&mut self, on: bool) {
        if on != self.showing {
            if on {
                self.motion = Default::default();
            } else {
                self.lifted = None;
                self.cancel();
            }
            self.showing = on;
        }
    }
    pub(super) fn cancel(&mut self) {
        self.motion.interrupt();
    }
}

#[derive(Clone, Copy)]
struct Layout {
    area: Rect,
    card: Rect,
    pitch: f32,
    radius: f32,
    header: f32,
    slots: Slots,
}

#[derive(Clone, Copy, Default)]
struct Slots {
    order: [Option<usize>; 3],
    columns: usize,
    pages: Option<usize>,
    hint: Option<usize>,
}

impl Slots {
    fn new(keys: &[usize]) -> Self {
        let mut slots = Self::default();
        for (row, &key) in keys.iter().enumerate() {
            match key {
                0..=2 => {
                    slots.order[key] = Some(slots.columns);
                    slots.columns += 1;
                }
                3 => slots.pages = Some(row),
                4 => slots.hint = Some(row),
                _ => {}
            }
        }
        slots
    }

    fn header_cell(self, header: Rect, key: usize) -> Option<Rect> {
        let column = self.order[key]?;
        let text = self.order[1]?;
        let fixed = header.h.min(header.w / (self.columns + 1) as f32);
        let flexible = header.w - (self.columns - 1) as f32 * fixed;
        let x = header.x + column as f32 * fixed + if column > text { flexible - fixed } else { 0. };
        let width = if column == text { flexible } else { fixed };
        Some(Rect::new(x, header.y, width, header.h))
    }

    fn footer(self, space: f32, pane_width: f32, total: usize) -> (Option<f32>, Option<f32>) {
        let first = (space * 0.31).clamp(13., 44.);
        let page = self.pages.is_some() && total > 1 && space >= 26.;
        let tip = self.hint.is_some() && space >= if page { 85. } else { 46. } && pane_width >= 300.;
        let reverse = tip && page && self.hint < self.pages;
        (
            page.then_some(first + if reverse { 34. } else { 0. }),
            tip.then_some(first + if page && !reverse { 34. } else { 0. }),
        )
    }
}

impl Layout {
    fn new(area: Rect, skin: &skin::Skin) -> Self {
        let style = skin.style;
        let header = if area.h >= 300. { 46. } else { 34. };
        let room = ((area.h - header - 30.) / area.h.max(1.)).max(0.20);
        let k = style.recent_scale.min(room);
        let mut card = area.center_box(area.w * k, area.h * k);
        card.y = card.y.max(area.y + header);
        let radius = style.recent_radius.min(card.w.min(card.h) * 0.21);
        Self {
            area,
            card,
            pitch: (card.w + style.recent_gap).max(1.),
            radius,
            header,
            slots: Slots::new(&skin.recents),
        }
    }
    fn card_at(self, side: f32, up: f32) -> Rect {
        let edge = side.abs().min(1.);
        let shrink = 1. - 0.054 * edge;
        self.card
            .scale_about(self.card.center(), shrink)
            .translate(Vec2::new(side * self.pitch, up + self.card.h * 0.008 * edge))
    }
    fn header(self, card: Rect) -> Rect {
        Rect::new(card.x, card.y - self.header, card.w, self.header)
    }
    fn close(self, card: Rect) -> Option<Rect> {
        self.slots.header_cell(self.header(card), 2)
    }
    fn hit(self, p: Vec2, index: f32, windows: &[Window]) -> gesture::Hit {
        for (i, w) in live(windows).enumerate() {
            let body = self.card_at(index - i as f32, 0.);
            if (index - i as f32).abs() < 0.5 && self.close(body).is_some_and(|cell| cell.contains(p)) {
                return gesture::Hit::Close(w.id);
            }
            if body.contains(p) || self.header(body).contains(p) {
                return gesture::Hit::Card(w.id);
            }
        }
        gesture::Hit::Outside
    }
}

fn live(windows: &[Window]) -> impl Iterator<Item = &Window> {
    windows.iter().rev().filter(|w| !w.closing)
}

impl Desktop {
    pub(super) fn phone_recents(&mut self, phone: &mut Phone, area: Rect, phase: f32) {
        use gesture::Action;
        let layout = Layout::new(area, &self.skin);
        let duration = if self.ui.look.animations {
            self.skin.style.recent_duration
        } else {
            0.
        };
        if !phone.recent {
            self.draw_cards(&phone.tasks, layout, phase);
            return;
        }
        if live(&self.windows).next().is_none() {
            phone.recent = false;
            self.ui.anims.mark_active();
            return;
        }
        let action = if self.center_open || phone.panel.visible() || self.ui.root_active() {
            phone.tasks.cancel();
            None
        } else {
            phone
                .tasks
                .motion
                .input(&mut self.ui, &self.windows, layout, duration)
        };
        self.draw_cards(&phone.tasks, layout, phase);
        match action {
            Some(Action::Home) => phone.recent = false,
            Some(Action::Focus(wid)) => {
                let slot = live(&self.windows).position(|w| w.id == wid);
                if let Some(i) = slot {
                    let card = layout.card_at(phone.tasks.motion.position - i as f32, 0.);
                    self.set_minimized(wid, false);
                    phone.motion.resume(wid, area, card, layout.radius);
                    self.ui
                        .anims
                        .start(win_key(wid, 1), 0., 1., duration, Ease::Out, self.ui.now);
                    phone.recent = false;
                }
            }
            Some(Action::Close(wid)) => {
                let slot = live(&self.windows).position(|w| w.id == wid);
                if let Some(i) = slot {
                    self.close(wid);
                    if live(&self.windows).all(|w| w.id != wid) {
                        let left = live(&self.windows).count();
                        phone.tasks.surfaces.remove(wid);
                        phone.tasks.motion.removed(i, left);
                        phone.recent = left > 0;
                    } else {
                        // The editor can reject a close until drafts are saved.
                        phone.tasks.cancel();
                    }
                }
            }
            None => return,
        }
        self.ui.anims.mark_active();
    }
}
