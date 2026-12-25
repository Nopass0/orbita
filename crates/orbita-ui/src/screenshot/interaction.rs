//! Adapter from sampled desktop input to a bounded modal capture session.

use crate::input::{FrameInput, Key, MouseButtons};
use crate::Vec2;

use super::{Selection, SelectionEvent};

/// Keeps the shortcut edge and pointer history separate from app input.
#[derive(Default)]
pub struct CaptureInteraction {
    selection: Selection,
    shortcut_held: bool,
    previous_buttons: MouseButtons,
}

impl CaptureInteraction {
    /// Process one frame for the Software/GOP selection pilot.
    ///
    /// Ctrl+Shift+F12 reserves both press and release until F12 is released.
    /// The shortcut only arms after a completely idle pointer frame so it
    /// cannot interrupt a desktop drag. During modal frames, including the
    /// final release, keys, text, pointer buttons, coordinates and scrolling
    /// are removed before the frame reaches the desktop. Timing and viewport
    /// information are unchanged.
    pub fn route(&mut self, input: &mut FrameInput) -> SelectionEvent {
        let buttons = input.buttons;
        let allow_arm = self.previous_buttons.0 == 0 && buttons.0 == 0;
        self.previous_buttons = buttons;
        // A press and release can arrive in the same decoded frame.
        let mut activate = false;
        input.keys.retain(|key| {
            if key.key != Key::F(12) {
                return true;
            }
            if key.down {
                if self.shortcut_held {
                    return false;
                }
                if key.mods.ctrl && key.mods.shift && !key.mods.alt && !key.mods.logo {
                    self.shortcut_held = true;
                    activate = allow_arm;
                    return false;
                }
            } else if core::mem::take(&mut self.shortcut_held) {
                return false;
            }
            true
        });
        let escape = input.keys.iter().any(|key| key.down && key.key == Key::Escape);
        let event = self.selection.update(activate, escape, input.mouse, buttons);
        if event != SelectionEvent::PassThrough {
            input.keys.clear();
            input.text.clear();
            input.mouse = None;
            input.buttons = MouseButtons(0);
            input.wheel = Vec2::ZERO;
        }
        event
    }

    /// Whether an input request is still awaiting or tracking a selection.
    pub fn is_active(&self) -> bool {
        self.selection.is_active()
    }

    /// Borrow logical overlay coordinates without rendering into the source.
    pub fn preview(&self) -> Option<(Vec2, Vec2)> {
        self.selection.preview()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{KeyEvent, Modifiers};

    fn key(key: Key, down: bool) -> KeyEvent {
        KeyEvent {
            key,
            down,
            mods: Modifiers { ctrl: true, shift: true, ..Modifiers::default() },
        }
    }

    #[test]
    fn short_press_in_one_frame_preserves_timing_and_reserves_input() {
        let mut route = CaptureInteraction::default();
        let mut frame = FrameInput {
            width: 1920,
            height: 1080,
            scale: 1.25,
            time: 3.0,
            keys: alloc::vec![key(Key::F(12), true), key(Key::F(12), false), key(Key::Char('x'), true)],
            text: "x".into(),
            ..FrameInput::default()
        };
        assert_eq!(route.route(&mut frame), SelectionEvent::Selecting);
        assert!(frame.keys.is_empty() && frame.text.is_empty());
        assert_eq!((frame.width, frame.height, frame.scale, frame.time), (1920, 1080, 1.25, 3.0));
    }

    #[test]
    fn drag_release_is_modal_but_next_ordinary_click_passes_through() {
        let mut route = CaptureInteraction::default();
        let mut start = FrameInput { keys: alloc::vec![key(Key::F(12), true)], ..Default::default() };
        assert_eq!(route.route(&mut start), SelectionEvent::Selecting);
        let a = Vec2::new(1.0, 2.0);
        let b = Vec2::new(20.0, 22.0);
        let mut drag = FrameInput {
            mouse: Some(a),
            buttons: MouseButtons(MouseButtons::LEFT),
            wheel: Vec2::new(0.0, 40.0),
            ..Default::default()
        };
        assert_eq!(route.route(&mut drag), SelectionEvent::Selecting);
        assert_eq!((drag.buttons, drag.mouse, drag.wheel), (MouseButtons(0), None, Vec2::ZERO));
        let mut release = FrameInput { mouse: Some(b), ..Default::default() };
        assert_eq!(route.route(&mut release), SelectionEvent::Selected { start: a, end: b });
        assert_eq!(release.mouse, None);
        let mut after = FrameInput {
            mouse: Some(b),
            buttons: MouseButtons(MouseButtons::LEFT),
            keys: alloc::vec![key(Key::F(12), true), key(Key::F(12), false)],
            ..Default::default()
        };
        assert_eq!(route.route(&mut after), SelectionEvent::PassThrough);
        assert_eq!(after.buttons, MouseButtons(MouseButtons::LEFT));
        assert!(after.keys.is_empty());
    }

    #[test]
    fn activation_cannot_interrupt_existing_pointer_gesture() {
        let mut route = CaptureInteraction::default();
        let mut down = FrameInput { buttons: MouseButtons(MouseButtons::LEFT), ..Default::default() };
        assert_eq!(route.route(&mut down), SelectionEvent::PassThrough);
        let mut up = FrameInput { keys: alloc::vec![key(Key::F(12), true)], ..Default::default() };
        assert_eq!(route.route(&mut up), SelectionEvent::PassThrough);
        assert!(up.keys.is_empty());
        let mut repeat = FrameInput { keys: alloc::vec![key(Key::F(12), true)], ..Default::default() };
        assert_eq!(route.route(&mut repeat), SelectionEvent::PassThrough);
    }
}
