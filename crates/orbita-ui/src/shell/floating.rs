//! Only an explicit press in the browser's local player may raise a film
//! above other windows. The producer, network jobs and PCM stay in the
//! originating tab. The shell owns only placement and input arbitration.
use super::{App, AppCx, Desktop, Rect, id, win_key};
use crate::ui::HeldInput;

const LAYER: u32 = 52_000;

pub(super) struct PictureFrame {
    window: u64,
    region: Rect,
    held: Option<HeldInput>,
    blocked: bool,
}

impl Desktop {
    fn picture_area(&self, window: Rect) -> Rect {
        if self.phone.is_some() {
            let screen = self.ui.screen();
            let exposed = screen.split_top(super::phone::TOP).1.split_bottom(54.).0;
            let keyboard = self
                .ui
                .anims
                .get(id("phone-keyboard-height"), self.ui.now)
                .unwrap_or(0.)
                .clamp(0., 1.);
            let height = (exposed.h * 0.48).min(244.);
            return exposed.split_bottom(height * keyboard).0.inset(10.);
        }
        let output = self.ui.monitor_at(window.center());
        let band = self.panel_height().max(0.);
        let dock = if self.design.dock && !self.settings.bottom {
            84.
        } else {
            0.
        };
        let available = if self.settings.bottom {
            output.split_bottom(band).0
        } else {
            output.split_top(band).1
        };
        available.split_bottom(dock).0.inset(14.)
    }

    /// Raise at most one surface. Prefer the topmost eligible browser
    /// when a user pins a second movie. Calls always take precedence.
    pub(super) fn prepare_picture(&mut self, shield: bool) -> Option<PictureFrame> {
        let call = self.call_in_foreground();
        let mut owner = None;
        for (i, w) in self.windows.iter_mut().enumerate().rev() {
            let App::Browser(browser) = &mut w.app else {
                continue;
            };
            if owner.is_some() || call || w.closing || !browser.picture_pinned(win_key(w.id, 0)) {
                browser.revoke_picture();
                continue;
            }
            owner = Some(i);
        }
        let i = owner?;
        let area = self.picture_area(self.windows[i].rect);
        let window = self.windows[i].id;
        let App::Browser(browser) = &mut self.windows[i].app else {
            return None;
        };
        let blocked =
            shield || self.ui.popup.is_some() || self.launcher.open || self.ui.files.active();
        let (region, grab) =
            browser.place_picture(win_key(window, 0), &mut self.ui, area, blocked)?;
        let hit = region.contains(self.ui.mouse) && self.ui.hover_layer() <= LAYER;
        let route = !blocked
            && (grab
                || (hit
                    && self.ui.active.is_none()
                    && (self.ui.left_pressed()
                        || self.ui.right_pressed()
                        || self.ui.input.wheel != crate::Vec2::ZERO)));
        let held = route.then(|| self.ui.hold_input());
        Some(PictureFrame {
            window,
            region,
            held,
            blocked,
        })
    }

    /// Restore the exact same input before the floating controls run.
    /// This prevents taps from falling through to a field, link, launcher
    /// or home action in whichever window happens to be underneath.
    pub(super) fn draw_picture(&mut self, slot: PictureFrame) {
        if let Some(held) = slot.held {
            self.ui.resume_input(held)
        }
        let Some(w) = self
            .windows
            .iter_mut()
            .find(|w| w.id == slot.window && !w.closing)
        else {
            return;
        };
        let App::Browser(browser) = &mut w.app else {
            return;
        };
        let wid = win_key(slot.window, 0);
        if !browser.picture_pinned(wid) {
            return;
        }
        let held = slot.blocked.then(|| self.ui.hold_input());
        if !slot.blocked {
            self.ui.layer(LAYER, slot.region)
        }
        let restore = browser.present_picture(&mut AppCx {
            ui: &mut self.ui,
            sys: self.sys.as_mut(),
            settings: &mut self.settings,
            stats: &self.stats,
            requests: &mut self.requests,
            focused: true,
            wid,
        });
        if let Some(held) = held {
            self.ui.resume_input(held)
        }
        if restore {
            self.set_minimized(slot.window, false);
        }
    }
}
