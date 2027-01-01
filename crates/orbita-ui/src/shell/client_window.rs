//! Owner-scoped client decoration, size negotiation and pointer captures.
//! The shell keeps focus, screen placement, clipping, and all resize gestures.
use super::{App, Desktop, Rect, Window, id2, win_key};
use crate::clipboard::PaintTarget;
use alloc::sync::Arc;
use crate::{input::MouseButtons, math, ui::Ui, view_updates::Mailbox};
use orbita_abi::window::{Command, Decorations, FrameInput, WindowAction};

#[derive(Default)]
pub(super) struct Client {
    mode: Decorations,
    titlebar: [u16; 3],
    limits: [u16; 4],
    extended: bool,
    keyboard: bool,
    pub(super) paint_target: Option<Arc<PaintTarget>>,
    pressure: bool,
    last_pressure: Option<u16>,
    sent: Option<(u16, u16, bool)>,
    last: Option<(u16, u16)>,
    held: bool,
}

fn resize_grip(edge: u8) -> Option<u64> {
    Some(match edge {
        1 => 9,
        2 => 7,
        4 => 8,
        5 => 10,
        6 => 12,
        8 => 6,
        9 => 11,
        10 => 5,
        _ => return None,
    })
}

fn fit(bounds: Rect, dims: (usize, usize)) -> (Rect, f32) {
    let (w, h) = (dims.0.max(1) as f32, dims.1.max(1) as f32);
    let k = (bounds.w / w).min(bounds.h / h);
    (bounds.center_box(w * k, h * k), k)
}

impl Window {
    pub(super) fn own_frame(&self) -> bool {
        self.client.mode == Decorations::Client && matches!(self.app, App::Native(_))
    }

    /// Keep all app coordinates local to the image, including its letterbox.
    pub(super) fn drag_strip(&self, body: Rect, scale: f32) -> Rect {
        let [height, left, right] = self.client.titlebar;
        let App::Native(v) = &self.app else {
            return Rect::default();
        };
        let (card, k) = if v.interactive_frame() {
            let Some(dims) = v.intrinsic_media_size() else {
                return Rect::default();
            };
            fit(body, dims)
        } else {
            (body, 1. / scale.max(0.1))
        };
        Rect::new(
            card.x + left as f32 * k,
            card.y,
            (card.w - (left as f32 + right as f32) * k).max(0.),
            (height as f32 * k).min(card.h),
        )
    }

    pub(super) fn size_range(&self, scale: f32, bar: f32, work: Rect) -> [f32; 4] {
        let [w, h, x, y] = self.client.limits;
        let scale = scale.max(0.1);
        let limit = |lo: u16, hi: u16, preferred: f32, cap: f32, extra: f32| {
            let upper = if hi == 0 {
                cap
            } else {
                (hi as f32 / scale + extra).min(cap)
            }
            .max(1.);
            let lower = if lo == 0 {
                preferred
            } else {
                lo as f32 / scale + extra
            };
            (lower.max(1.).min(upper), upper)
        };
        let (minw, maxw) = limit(w, x, 360., work.w, 0.);
        let (minh, maxh) = limit(h, y, 240., work.h, bar);
        [minw, minh, maxw, maxh]
    }

    pub(super) fn configure_client(
        &mut self,
        ui: &mut Ui,
        body: Rect,
        focused: bool,
        settled: bool,
    ) {
        if !focused || ui.popup.is_some() || self.closing || self.minimized {
            self.client.paint_target = None;
        }
        if !self.client.extended || self.closing || self.minimized {
            return;
        }
        let App::Native(v) = &mut self.app else {
            return;
        };
        let client = &mut self.client;
        // A maximize animation changes the transform every frame. Send only
        // the settled surface size, independent of window zoom and opacity.
        if settled {
            let px = |n| math::round(n * ui.p.scale).max(1.) as u16;
            let size = (px(body.w), px(body.h), self.maximized);
            if client.sent != Some(size)
                && v.queue_input(FrameInput::Resize {
                    width: size.0,
                    height: size.1,
                    maximized: size.2,
                }, false)
            {
                client.sent = Some(size);
            }
        }
        let Some((w, h)) = v.intrinsic_media_size() else {
            return;
        };
        let (card, _) = fit(body, (w, h));
        if card.is_empty() {
            return;
        }
        let key = win_key(self.id, 0x7700);
        let active = focused && ui.popup.is_none();
        if client.keyboard && active && !ui.keys_taken {
            if let Some(target) = &client.paint_target
                && self.owner == Some(target.owner) && self.id == target.window
            {
                v.paint_keyboard(&ui.input, &ui.clipboard, target);
            } else {
                v.canvas_keyboard(&ui.input, ui.clipboard.text());
            }
            ui.keys_taken = true;
        }
        let pos = (
            ((ui.mouse.x - card.x) * w as f32 / card.w).clamp(0., (w - 1) as f32) as u16,
            ((ui.mouse.y - card.y) * h as f32 / card.h).clamp(0., (h - 1) as f32) as u16,
        );
        let left = ui.input.buttons.has(MouseButtons::LEFT);
        let pressure = ui.input.pen_pressure.filter(|_| client.pressure && left);
        // A mouse left pressed during a pen reset cannot extend the pen's
        // capture or supply a fresh press until the next genuine edge.
        let pen_lost = client.last_pressure.is_some() && pressure.is_none();
        if client.held && (!active || ui.active != Some(key) || !left || pen_lost)
        {
            // If focus was lost, never reveal an unrelated pointer location.
            let (x, y) = if active && ui.active == Some(key) && !(pen_lost && left) {
                pos
            } else {
                client.last.unwrap_or((0, 0))
            };
            if v.queue_input(FrameInput::Release { x, y }, true) {
                client.held = false;
                client.last_pressure = None;
                client.last = None;
                if !active || !card.contains(ui.mouse) {
                    v.leave_pointer();
                }
            }
            return;
        }
        if !active {
            v.leave_pointer();
            client.last = None;
            return;
        }
        let resp = ui.interact(key, card);
        let (x, y) = pos;
        if resp.pressed {
            client.held = v.queue_sample(FrameInput::Press { x, y }, false, pressure);
            client.last = Some(pos);
            client.last_pressure = pressure.filter(|_| client.held);
        } else if resp.hovered || client.held {
            // Hover and drags begun with a mouse never expose pen pressure.
            let pressure = pressure.filter(|_| client.held && client.last_pressure.is_some());
            if (client.last != Some(pos) || client.last_pressure != pressure)
                && v.queue_sample(FrameInput::Move { x, y }, client.held, pressure)
            {
                client.last = Some(pos);
                client.last_pressure = pressure;
            }
        } else {
            v.leave_pointer();
            client.last = None;
        }
    }
}

impl Desktop {
    /// Refresh the active factory Paint canvas. Only the kernel can attest
    /// the loaded executable. No action, window title or SDK call can opt in.
    pub fn bind_paint_paste(&mut self, wid: u64, owner: u32) {
        let active = self.focused == Some(wid) && !self.launcher.open
            && !self.center_open && self.ui.popup.is_none() && !self.sign_in_active();
        let Some(window) = self.windows.iter_mut().find(|w| w.id == wid) else { return };
        let client = &mut window.client;
        if !active || window.closing || window.minimized || window.owner != Some(owner)
            || !client.extended || !client.keyboard
            || !matches!(&window.app, App::Native(view) if view.interactive_frame())
        {
            client.paint_target = None;
        } else if !client.paint_target.as_ref().is_some_and(|t| t.owner == owner && t.window == wid) {
            client.paint_target = Some(Arc::new(PaintTarget { owner, window: wid }));
        }
    }

    /// Hand off events already routed by this frame to the owning canvas.
    /// A captured release can belong to a window which just lost focus.
    pub fn poll_canvas_input(
        &mut self,
        wid: u64,
        owner: u32,
        inbox: &mut Mailbox,
        input: Option<f64>,
    ) {
        let Some(window) = self.windows.iter_mut().find(|w| {
            w.id == wid && w.owner == Some(owner) && !w.closing
        }) else {
            // Closing takes precedence even over an unread press or paste.
            inbox.poll(false, || None);
            return;
        };
        if window.client.extended
            && let App::Native(view) = &mut window.app
            && view.interactive_frame()
        {
            view.poll_events(inbox, input);
        }
    }

    /// Dispatch one validated request from a process bridge. A client never
    /// passes the window ID or owner, and cannot obtain focus through an action.
    pub fn window_command(&mut self, wid: u64, owner: u32, command: Command) -> bool {
        if command.encode().is_none() {
            return false;
        }
        let Some(index) = self.windows.iter().position(|w| {
            w.id == wid && !w.closing && w.owner == Some(owner) && matches!(w.app, App::Native(_))
        }) else {
            return false;
        };
        let work = self.work_area();
        let scale = self.ui.p.scale;
        let w = &mut self.windows[index];
        match command {
            Command::Decorations(mode) => {
                if w.client.mode != mode {
                    w.client.mode = mode;
                    w.client.sent = None;
                }
            }
            Command::Titlebar(h, l, r) => w.client.titlebar = [h, l, r],
            Command::Limits(minw, minh, maxw, maxh) => {
                w.client.limits = [minw, minh, maxw, maxh];
                let bar = if w.own_frame() {
                    0.
                } else {
                    self.design.title_height
                };
                let [a, b, c, d] = w.size_range(scale, bar, work);
                w.rect.w = w.rect.w.clamp(a, c);
                w.rect.h = w.rect.h.clamp(b, d);
                w.rect.x = w.rect.x.min(work.right() - w.rect.w).max(work.x);
                w.rect.y = w.rect.y.min(work.bottom() - w.rect.h).max(work.y);
            }
            Command::EnableInput => {
                let App::Native(v) = &w.app else { return false };
                if !v.interactive_frame() {
                    return false;
                }
                w.client.extended = true;
                w.client.sent = None;
            }
            Command::EnableKeyboard | Command::EnablePressure => {
                if !w.client.extended || !matches!(&w.app, App::Native(v) if v.interactive_frame()) {
                    return false;
                }
                if command == Command::EnableKeyboard {
                    w.client.keyboard = true;
                } else {
                    w.client.pressure = true;
                }
            }
            Command::Action(WindowAction::Minimize) => self.set_minimized(wid, true),
            Command::Action(WindowAction::Close) => self.close(wid),
            Command::Action(WindowAction::Maximize) => {
                if !w.resizable() {
                    return false;
                }
                w.maximized = true;
            }
            Command::Action(WindowAction::Restore) => w.maximized = false,
            Command::Action(WindowAction::ToggleMaximize) => self.toggle_maximize(wid),
            Command::Action(action) => {
                if self.focused != Some(wid)
                    || self.ui.popup.is_some()
                    || !w.client.held
                    || !self.ui.input.buttons.has(MouseButtons::LEFT)
                    || self.ui.active != Some(win_key(wid, 0x7700))
                    || w.minimized
                {
                    return false;
                }
                let target = match action {
                    WindowAction::Move => {
                        w.drag_prev = self.ui.mouse;
                        4
                    }
                    WindowAction::Resize(edge) if w.resizable() && !w.maximized => {
                        let Some(grip) = resize_grip(edge) else {
                            return false;
                        };
                        w.resize_prev = self.ui.mouse;
                        w.fit_media = false;
                        grip
                    }
                    _ => return false,
                };
                self.ui.active = Some(id2(win_key(wid, 10), target));
            }
        }
        true
    }
}

#[cfg(test)]
mod tests;
