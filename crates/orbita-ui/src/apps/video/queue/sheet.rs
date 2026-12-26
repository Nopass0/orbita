//! A queue panel for touch screens and a desktop sidebar. The album
//! beneath the panel keeps playing and never receives the same contact.
use super::super::design::Design;
use super::{Player, Queue};
use crate::{
    anim::Ease,
    apps::AppCx,
    geom::{Rect, Vec2},
    input::Key,
    tokens::motion,
    ui::{Ui, id2},
};
use alloc::boxed::Box;
use orbita_abi::appearance::Language;

mod paint;
mod sidebar;
#[cfg(test)]
mod tests;

const REVEAL: f32 = 74.;
const HANDLE: f32 = 44.;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Row(usize),
    Remove(usize),
    Drag(usize),
    Swipe(usize),
    Header(usize),
    Continue,
    Backdrop,
    Lower,
    Scroll,
}

struct Contact {
    start: Vec2,
    last: Vec2,
    mode: Hit,
    grab: f32,
    offset: f32,
}

#[derive(Clone, Copy)]
struct Layout {
    panel: Rect,
    rows: Rect,
    search: Rect,
    footer: Rect,
    buttons: [Rect; 3],
    row: f32,
    radius: f32,
    max: f32,
}

impl Layout {
    fn new(body: Rect, d: Design, count: usize, reveal: f32) -> Self {
        let margin = if body.w < 340. || body.h < 410. {
            8.
        } else {
            14.
        };
        let hmax = (body.h - 2. * margin).max(0.);
        let row = d.queue_row.min((hmax * 0.24).max(56.));
        let head = if body.h < 410. { 67. } else { 82. };
        let foot = if body.h < 410. { 53. } else { 65. };
        // Open on complete rows, including short landscape viewports. A
        // slightly smaller row preserves one more track when it still fits
        // a 56 px finger target. Scrolling remains continuous afterwards.
        let limit = (body.h * d.queue_height)
            .max(head + foot + row * 2.)
            .min(hmax);
        let space = (limit - head - foot).max(0.);
        let fit = space / row;
        let mut shown = (fit as usize).max(1).min(count);
        let mut row = row;
        if shown < count && fit - shown as f32 >= 0.5 {
            let compact = (space / (shown + 1) as f32) as u32;
            if compact >= 56 {
                shown += 1;
                row = compact as f32;
            }
        }
        let rows = count as f32 * row;
        let wanted = (shown as f32 * row + head + foot).min(hmax);
        let w = (body.w - 2. * margin).clamp(0., 570.);
        let y = body.bottom() - (wanted + margin) * reveal;
        let panel = Rect::new(body.center().x - w * 0.5, y, w, wanted);
        let (heading, inner) = panel.split_top(head);
        let (viewport, footer) = inner.split_bottom(foot);
        let mut buttons = [Rect::ZERO; 3];
        let mut left = heading.right() - 11. - HANDLE * (d.sheet_actions.iter().len() as f32);
        for k in d.sheet_actions.iter() {
            buttons[k] = Rect::new(left, heading.bottom() - 53., HANDLE, HANDLE);
            left += HANDLE;
        }
        Self {
            panel,
            search: Rect::ZERO,
            rows: viewport.inset_xy(9., 0.),
            footer: footer.inset_xy(18., 0.),
            buttons,
            row,
            radius: d.queue_radius.min(w * 0.25),
            max: (rows - viewport.h).max(0.),
        }
    }

    fn centered(&self, focus: usize) -> f32 {
        let before = self.fraction().saturating_sub(1) / 2;
        (focus.saturating_sub(before) as f32 * self.row).min(self.max)
    }

    fn at(&self, y: f32, scroll: f32) -> usize {
        ((y - self.rows.y + scroll) / self.row).max(0.) as usize
    }

    fn rect(&self, slot: f32, scroll: f32) -> Rect {
        Rect::new(
            self.rows.x,
            self.rows.y + slot * self.row - scroll,
            self.rows.w,
            self.row,
        )
    }

    fn fraction(&self) -> usize {
        (self.rows.h / self.row).max(1.) as usize
    }
}

#[derive(Default)]
pub(in crate::apps::video::queue) struct Sheet {
    closed: bool,
    open: f32,
    scroll: f32,
    velocity: f32,
    focus: usize,
    key_focus: bool,
    edit: bool,
    reveal: Option<usize>,
    slide: f32,
    drag: Option<Contact>,
    bring: bool,
    viewport: Option<Vec2>,
    search: Option<Box<sidebar::Search>>,
}

fn opacity(scope: u64) -> u64 {
    id2(scope, 0x3848)
}

impl Queue {
    pub(super) fn show_panel(&mut self, ui: &mut Ui, scope: u64, body: Rect) -> bool {
        let d = ui.views.video;
        if ui.touch {
            if !d.queue_sheet || body.w < 248. || body.h < 238. {
                return false;
            }
        } else if d.desktop_queue == 0
            || (d.desktop_queue == 1 && self.paths.len() < 5)
            || body.w < 552.
            || body.h < 314.
        {
            return false;
        }
        if ui.look.animations {
            ui.anims
                .start(opacity(scope), 0., 1., 0.32, Ease::Out, ui.now);
        }
        self.sheet = Some(Box::new(Sheet {
            focus: self.cursor(),
            bring: true,
            search: (!ui.touch).then(Box::default),
            ..Sheet::default()
        }));
        ui.anims.mark_active();
        true
    }

    pub(in crate::apps::video) fn visibility(&self, animations: bool) -> f32 {
        self.sheet.as_ref().map_or(0., |s| {
            if animations {
                s.open
            } else if s.closed {
                0.
            } else {
                1.
            }
        })
    }

    pub(in crate::apps::video) fn panel_open(&self) -> bool {
        self.sheet.is_some()
    }

    pub(in crate::apps::video) fn panel(&mut self, cx: &mut AppCx, p: &mut Player, body: Rect) {
        let Some(mut sheet) = self.sheet.take() else {
            return;
        };
        let scope = cx.id("video");
        let lang = cx.settings.language;
        let ui = &mut *cx.ui;
        if ui.touch == sheet.search.is_some()
            || self.paths.is_empty()
            || body.w < 224.
            || body.h < 220.
            || !ui.touch && (body.w < 500. || body.h < 265.)
        {
            sheet.reset_focus(ui, scope);
            return;
        }
        if !cx.focused {
            sheet.drag = None;
        }
        if sheet.frame(ui, scope, self, p, body, cx.focused, lang) {
            self.sheet = Some(sheet);
        } else {
            sheet.reset_focus(ui, scope);
        }
    }
}

impl Sheet {
    fn action(&mut self, queue: &mut Queue, p: &mut Player, item: Hit) {
        self.reveal = None;
        self.velocity = 0.;
        match item {
            Hit::Header(0) => p.toggle(),
            Hit::Header(1) => {
                self.edit = !self.edit;
                self.key_focus = false;
            }
            Hit::Header(2) | Hit::Backdrop => self.closed = true,
            Hit::Continue => queue.continue_playing = !queue.continue_playing,
            Hit::Remove(i) if self.source(i).is_some_and(|row| queue.remove(row)) => {
                self.focus = self.focus.min(queue.paths.len() - 1);
                self.closed = !queue.enabled();
            }
            Hit::Row(i) if self.edit => {
                self.focus = i;
                self.key_focus = true;
            }
            Hit::Row(i) => {
                if let Some(index) = self.source(i).filter(|i| *i < queue.paths.len()) {
                    queue.request(p, index, true);
                    self.closed = true;
                }
            }
            _ => {}
        }
    }

    fn keys(&mut self, ui: &mut Ui, g: &Layout, q: &mut Queue, p: &mut Player) {
        if ui.keys_taken || ui.input.keys.is_empty() {
            return;
        }
        let input = &ui.input;
        let now = self.focus;
        let total = self.length(q);
        let target = if input.pressed(Key::Down) {
            Some(now + 1)
        } else if input.pressed(Key::Up) {
            Some(now.saturating_sub(1))
        } else if input.pressed(Key::Home) {
            Some(0)
        } else if input.pressed(Key::End) {
            Some(total.saturating_sub(1))
        } else if input.pressed(Key::PageUp) {
            Some(now.saturating_sub(g.fraction()))
        } else if input.pressed(Key::PageDown) {
            Some(now + g.fraction())
        } else {
            None
        };
        if let Some(target) = target {
            let i = target.min(total.saturating_sub(1));
            if input.mods.ctrl && !self.filtered() {
                q.relocate(now, i);
            }
            self.key_focus = true;
            self.focus = i;
            self.bring = true;
            self.reveal = None;
            self.velocity = 0.;
        } else if input.pressed(Key::Escape) || input.pressed(Key::Char('q')) {
            if self.reveal.take().is_none() {
                if self.edit {
                    self.edit = false;
                } else {
                    self.closed = true;
                }
            }
        } else if input.pressed(Key::Enter) {
            self.edit = false;
            self.action(q, p, Hit::Row(now));
        } else if input.pressed(Key::Char('e')) {
            self.action(q, p, Hit::Header(1));
        } else if input.pressed(Key::Char('a')) {
            self.action(q, p, Hit::Continue);
        } else if input.pressed(Key::Delete) {
            self.action(q, p, Hit::Remove(now));
        } else if input.pressed(Key::Space) {
            self.action(q, p, Hit::Header(0));
        }
        ui.keys_taken = true;
        ui.anims.mark_active();
    }

    fn hit(&self, g: &Layout, q: &Queue, point: Vec2) -> Hit {
        if !g.panel.contains(point) {
            return Hit::Backdrop;
        }
        for (i, r) in g.buttons.iter().enumerate() {
            if !r.is_empty() && r.contains(point) {
                return Hit::Header(i);
            }
        }
        if g.footer.contains(point) {
            return Hit::Continue;
        }
        if !g.rows.contains(point) {
            return Hit::Lower;
        }
        let at = g.at(point.y, self.scroll);
        if at >= self.length(q) {
            return Hit::Scroll;
        }
        if self.reveal == Some(at) && point.x > g.rows.right() - REVEAL
            || self.edit
                && point.x < g.rows.x + HANDLE
                && self.source(at).is_some_and(|i| q.can_remove(i))
        {
            return Hit::Remove(at);
        }
        if !self.filtered() && point.x >= g.rows.right() - HANDLE {
            return Hit::Drag(at);
        }
        Hit::Row(at)
    }

    fn move_contact(
        &mut self,
        ui: &mut Ui,
        scope: u64,
        g: &Layout,
        q: &mut Queue,
        finger: &mut Contact,
    ) {
        let delta = ui.mouse.sub(finger.start);
        let dt = ui.dt.clamp(1. / 240., 1. / 20.);
        let distance = delta.length();
        if self.search.is_none()
            && let Hit::Row(i) = finger.mode
            && delta.x.abs() > 8.
            && delta.x.abs() > delta.y.abs() * 1.18
            && q.can_remove(i)
            && !self.edit
        {
            finger.mode = Hit::Swipe(i);
            self.reveal = Some(i);
        }
        if matches!(finger.mode, Hit::Row(_) | Hit::Remove(_)) && distance > 8. {
            finger.mode = if self.scroll <= 0. && delta.y > 8. && delta.y.abs() > delta.x.abs() {
                Hit::Lower
            } else {
                Hit::Scroll
            };
            self.reveal = None;
        }
        match finger.mode {
            Hit::Drag(i) => {
                if distance > 4. {
                    let edge = (g.row * 0.65).min(g.rows.h * 0.3);
                    let push = (ui.mouse.y - (g.rows.bottom() - edge)).max(0.)
                        - ((g.rows.y + edge) - ui.mouse.y).max(0.);
                    if push != 0. {
                        self.scroll =
                            (self.scroll + push.clamp(-75., 75.) * dt * 12.).clamp(0., g.max);
                        ui.anims.mark_active();
                    }
                    let new = g
                        .at(ui.mouse.y - finger.grab + g.row * 0.5, self.scroll)
                        .min(q.paths.len() - 1);
                    q.relocate(i, new);
                    self.focus = new;
                    finger.mode = Hit::Drag(new);
                }
            }
            Hit::Scroll => {
                self.scroll = (finger.offset - delta.y).clamp(0., g.max);
                let current = (finger.last.y - ui.mouse.y) / dt;
                self.velocity = 0.55 * self.velocity + 0.45 * current.clamp(-2400., 2400.);
            }
            Hit::Swipe(_) => self.slide = (-delta.x).clamp(0., REVEAL),
            Hit::Lower => {
                let pull = (1. - delta.y.max(0.) / g.panel.h.max(1.)).clamp(0.04, 1.);
                self.open = pull;
                ui.anim(opacity(scope), pull, 0., Ease::Out);
            }
            _ => {}
        }
        finger.last = ui.mouse;
    }
}

impl Sheet {
    fn touch(
        &mut self,
        ui: &mut Ui,
        scope: u64,
        g: &Layout,
        body: Rect,
        q: &mut Queue,
        p: &mut Player,
    ) {
        if ui.hovering(g.rows) && ui.input.wheel.y != 0. {
            self.scroll = (self.scroll + ui.input.wheel.y).clamp(0., g.max);
            self.velocity = 0.;
            self.reveal = None;
            self.key_focus = false;
        }
        if self.search.is_some() && self.drag.is_none() && g.search.contains(ui.mouse) {
            return;
        }
        self.desktop_pointer(ui, g, q);
        let hit = ui.interact(id2(scope, 0x3889), body);
        if hit.pressed {
            self.reset_focus(ui, scope);
            let mut mode = self.hit(g, q, ui.mouse);
            if self.search.is_some() && mode == Hit::Lower {
                mode = Hit::Scroll;
            }
            if self.reveal.is_some() && !matches!(mode, Hit::Remove(_)) {
                self.reveal = None;
                mode = Hit::Scroll;
            }
            if self.velocity.abs() > 65. && g.rows.contains(ui.mouse) {
                mode = Hit::Scroll;
            }
            self.velocity = 0.;
            self.key_focus = false;
            let grab = if let Hit::Drag(i) = mode {
                self.focus = i;
                ui.mouse.y - g.rect(i as f32, self.scroll).y
            } else {
                0.
            };
            self.drag = Some(Contact {
                mode,
                start: ui.mouse,
                last: ui.mouse,
                grab,
                offset: self.scroll,
            });
        }
        if let Some(mut finger) = self.drag.take() {
            if ui.input.mouse.is_none() {
                return;
            }
            if hit.down || hit.clicked || ui.left_released() {
                self.move_contact(ui, scope, g, q, &mut finger);
            }
            if ui.left_released() {
                let tap = ui.mouse.sub(finger.start).length() <= 8.;
                match finger.mode {
                    Hit::Lower => {
                        if self.open < 0.80 {
                            self.closed = true;
                        }
                    }
                    Hit::Swipe(i) => {
                        self.reveal = (self.slide > REVEAL * 0.4).then_some(i);
                    }
                    Hit::Drag(_) | Hit::Scroll => {}
                    action if tap && hit.clicked && self.hit(g, q, ui.mouse) == action => {
                        self.action(q, p, action);
                    }
                    _ => {}
                }
                ui.anims.mark_active();
            } else if hit.down {
                self.drag = Some(finger);
            }
        }
    }

    fn frame(
        &mut self,
        ui: &mut Ui,
        scope: u64,
        q: &mut Queue,
        p: &mut Player,
        body: Rect,
        focused: bool,
        lang: Language,
    ) -> bool {
        let d = ui.views.video;
        let target = if self.closed { 0. } else { 1. };
        if !matches!(self.drag.as_ref().map(|f| f.mode), Some(Hit::Lower)) {
            self.open = if ui.look.animations {
                ui.anim(
                    opacity(scope),
                    target,
                    if self.closed { 0.20 } else { 0.32 },
                    Ease::Out,
                )
            } else {
                target
            };
        }
        if self.closed && self.open < 0.001 {
            return false;
        }
        let mut g = self.layout(body, d, q);
        self.focus = self.focus.min(self.length(q).saturating_sub(1));
        let viewport = Vec2::new(body.w, body.h);
        if self.viewport.replace(viewport) != Some(viewport) {
            self.bring = true;
            self.drag = None;
            self.velocity = 0.;
        }
        if self.bring {
            self.scroll = g.centered(self.focus);
            self.bring = false;
        }
        if self.drag.is_none() {
            if ui.look.animations && self.velocity.abs() > 9. {
                let dt = ui.dt.clamp(0., 1. / 15.);
                self.scroll = (self.scroll + self.velocity * dt).clamp(0., g.max);
                self.velocity *= libm::expf(-dt * 9.);
                if self.scroll <= 0. || self.scroll >= g.max {
                    self.velocity = 0.;
                }
                ui.anims.mark_active();
            } else {
                self.velocity = 0.;
            }
        }
        if !self.closed && focused && ui.popup.is_none() {
            if !self.editing(ui, scope) {
                self.keys(ui, &g, q, p);
            }
            if !self.closed {
                self.touch(ui, scope, &g, body, q, p);
            }
        }
        if self.closed {
            self.drag = None;
            ui.anims.mark_active();
        }
        g = self.layout(body, d, q);
        if self.bring {
            let row = self.focus as f32 * g.row;
            self.scroll = self.scroll.min(row).max(row + g.row - g.rows.h);
            self.bring = false;
        }
        self.scroll = self.scroll.clamp(0., g.max);
        if self.open > 0.001 {
            self.paint(
                ui,
                scope,
                q,
                p,
                body,
                &g,
                lang,
                focused && !self.closed && ui.popup.is_none(),
            );
        }
        true
    }
}
