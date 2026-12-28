//! Pull-down sheets follow the absolute pointer. Capture begins at an
//! edge only. A row, a level control or a scrolling page owns its own drag.
use super::*;
use crate::anim::Tween;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(in crate::shell) enum Page {
    #[default]
    Notices,
    Controls,
}

#[derive(Clone, Copy)]
struct Contact {
    at: Vec2,
    last: Vec2,
    last_time: f64,
    velocity: f32,
    progress: f32,
    was_open: bool,
    original_page: Page,
    top: bool,
    banner: bool,
    started: bool,
    page: Page,
}

pub(in crate::shell) struct Pull {
    pub page: Page,
    pub progress: f32,
    pub switch: f32,
    motion: Tween,
    change: Tween,
    contact: Option<Contact>,
    clock_tap: bool,
}

impl Default for Pull {
    fn default() -> Self {
        Self {
            page: Page::Notices,
            progress: 0.,
            switch: 1.,
            motion: Tween::fixed(0.),
            change: Tween::fixed(1.),
            contact: None,
            clock_tap: false,
        }
    }
}

impl Pull {
    pub(in crate::shell) fn visible(&self) -> bool {
        self.progress > 0.0001 || self.motion.to > 0.
    }

    pub(super) fn take_clock_tap(&mut self) -> bool {
        core::mem::take(&mut self.clock_tap)
    }

    pub(super) fn switching(&self) -> bool {
        self.contact.is_some() || self.progress < 0.999 || self.switch < 0.999
    }

    pub(super) fn blocks(&self) -> bool {
        self.visible() || self.contact.is_some_and(|c| !c.banner || c.started)
    }

    fn settle(&mut self, open: bool, ui: &Ui, duration: f32) {
        let target = if open { 1. } else { 0. };
        let gap = (target - self.progress).abs();
        self.motion = if duration <= 0. || gap < 0.0001 {
            Tween::fixed(target)
        } else {
            Tween {
                from: self.progress,
                to: target,
                start: ui.now,
                // Shorter remaining travel makes an interrupted reversal
                // responsive. Finish gently even on a low-refresh display.
                duration: duration * (0.35 + 0.65 * gap),
                ease: Ease::Out,
            }
        };
        self.progress = self.motion.value(ui.now);
    }

    pub(super) fn select(&mut self, next: Page, ui: &Ui) {
        if self.page == next {
            return;
        }
        self.page = next;
        self.change = if ui.look.animations && self.progress > 0.9 {
            Tween {
                from: 0.,
                to: 1.,
                start: ui.now,
                duration: 0.26 * ui.look.motion_factor(),
                ease: Ease::Out,
            }
        } else {
            Tween::fixed(1.)
        };
        self.switch = self.change.value(ui.now);
    }

    /// Resolve externally opened panels and direct manipulation in one
    /// place. In particular, a release event may contain the entire drag.
    pub(super) fn update(&mut self, ui: &mut Ui, open: &mut bool, style: skin::Style, call: bool) {
        let screen = ui.screen();
        let now = ui.now;
        let duration = style.panel_duration * ui.look.motion_factor();
        let height = screen.h.max(1.);
        let point = ui.mouse;
        if !ui.look.animations {
            self.motion = Tween::fixed(self.motion.to);
            self.change = Tween::fixed(1.);
        }
        self.switch = self.change.value(now);
        if self.contact.is_none() {
            self.progress = self.motion.value(now);
            if *open != (self.motion.to > 0.5) {
                self.settle(*open, ui, duration);
            }
        }
        if ui.input.pressed(Key::Escape) && self.blocks() {
            self.contact = None;
            *open = false;
            self.settle(false, ui, duration);
            ui.input.keys.retain(|e| e.key != Key::Escape);
        } else if ui.left_pressed() && screen.contains(point) {
            let top = point.y < TOP;
            let bottom = point.y >= screen.h - BOTTOM;
            let header_buttons = (screen.w * 0.048).clamp(14., 32.) + 100.;
            let header = point.y < (height * 0.14).clamp(70., 140.)
                && point.x < screen.w - header_buttons;
            // While the sheet is settling, allow grabbing it again anywhere.
            // Once open only the header and the bottom strip belong to it.
            if top || (self.visible() && (bottom || header || !self.motion.done(now))) {
                let page = if !top {
                    self.page
                } else if point.x < screen.w * style.panel_split {
                    Page::Notices
                } else {
                    Page::Controls
                };
                self.contact = Some(Contact {
                    at: point,
                    last: point,
                    last_time: now,
                    velocity: 0.,
                    progress: self.progress,
                    was_open: *open,
                    original_page: self.page,
                    top,
                    banner: !self.visible() && ui.hover_layer() == chrome::TOAST_LAYER,
                    started: false,
                    page,
                });
            }
        }
        if let Some(mut c) = self.contact {
            let delta = point.sub(c.at);
            let dy = delta.y;
            let ax = delta.x.abs();
            let tap = ax < 10. && dy.abs() < 10.;
            let elapsed = (now - c.last_time) as f32;
            if lost_contact(ui) {
                self.contact = None;
                if c.was_open && c.top && c.started && self.page == c.page {
                    self.select(c.original_page, ui);
                }
                self.settle(c.was_open, ui, duration);
                *open = c.was_open;
            } else {
                if !c.started && dy.abs() >= 7. && dy.abs() > ax && (dy > 0. || c.progress > 0.) {
                    c.started = true;
                    if c.top && (!c.was_open || dy > 0.) {
                        self.select(c.page, ui);
                    }
                    ui.active = None;
                    ui.popup = None;
                }
                if c.started {
                    if point.y != c.last.y {
                        let speed = (point.y - c.last.y) / elapsed.max(0.012);
                        c.velocity = speed.clamp(-4200., 4200.);
                        c.last = point;
                        c.last_time = now;
                    } else if elapsed > 0.12 {
                        c.velocity = 0.;
                    }
                    // In contact, there is no tween lag or frame count integral.
                    self.progress = (c.progress + dy / height).clamp(0., 1.);
                }
                if ui.left_released() {
                    let active = if c.started {
                        let flick = dy.abs() >= 26. && c.velocity.abs() >= 520.;
                        if flick {
                            c.velocity > 0.
                        } else if c.was_open {
                            self.progress > 0.77
                        } else {
                            self.progress >= 0.22
                        }
                    } else if tap && c.top && c.at.x < 87. && call && !c.banner {
                        self.clock_tap = true;
                        false
                    } else if tap && c.top && !c.banner {
                        let show = !c.was_open || c.page != self.page;
                        self.select(c.page, ui);
                        show
                    } else if tap && c.at.y >= screen.h - BOTTOM {
                        false
                    } else {
                        c.was_open
                    };
                    self.contact = None;
                    *open = active;
                    self.settle(active, ui, duration);
                } else {
                    self.contact = Some(c);
                }
            }
        }
        if (!self.motion.done(now) && self.contact.is_none()) || !self.change.done(now) {
            ui.anims.mark_active();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{MouseButtons, Touch, TouchPhase};

    #[test]
    fn cancelled_header_drag_restores_the_open_page() {
        let mut ui = Ui::new();
        let mut open = true;
        let mut panel = Pull { page: Page::Controls, ..Default::default() };
        let style = skin::Style { panel_split: 0.5, ..Default::default() };
        for (y, phase, page) in [
            (22., TouchPhase::Start, Page::Controls),
            (114., TouchPhase::Move, Page::Notices),
            (114., TouchPhase::Cancel, Page::Controls),
        ] {
            let position = Vec2::new(125., y);
            ui.begin(&FrameInput {
                width: 480,
                height: 1040,
                time: ui.now + 0.06,
                scale: 1.,
                mouse: Some(position),
                buttons: MouseButtons(MouseButtons::LEFT),
                touches: alloc::vec![Touch { id: 1, position, phase }],
                ..Default::default()
            });
            panel.update(&mut ui, &mut open, style, false);
            assert!(open);
            assert_eq!(panel.progress, 1.);
            assert_eq!(panel.page, page);
            ui.end();
        }
        assert!(panel.contact.is_none());
    }
}
