//! Text belongs only to the focused, explicitly opted-in interactive frame.
//! The application never sees raw scan codes or system-wide key releases.
use super::NativeView;
use crate::{FrameInput, Key};
use orbita_abi::window::{CanvasInput, CanvasKey};

impl NativeView {
    pub(crate) fn canvas_keyboard(&mut self, input: &FrameInput, clipboard: &str) {
        if !self.interactive_frame() {
            return;
        }
        let mut push = |event: CanvasInput| {
            // Reserve the last slot for a captured pointer release.
            if self.events.len() < 31
                && let Some(encoded) = super::WindowEvent::keyboard(event, clipboard)
            {
                self.events.push_back(encoded);
            }
        };
        // Input method text has already passed through the active layout.
        // On this platform it arrives separately from physical special keys.
        if !(input.mods.alt || input.mods.logo || input.mods.ctrl) {
            for c in input.text.chars().take(31) {
                push(CanvasInput::Text(c));
            }
        }
        for event in &input.keys {
            if !event.down || event.mods.alt || event.mods.logo {
                continue;
            }
            let key = match event.key {
                Key::Enter => CanvasKey::Enter,
                Key::Backspace => CanvasKey::Backspace,
                Key::Delete => CanvasKey::Delete,
                Key::Tab => CanvasKey::Tab,
                Key::Escape => CanvasKey::Escape,
                Key::Left => CanvasKey::Left,
                Key::Right => CanvasKey::Right,
                Key::Up => CanvasKey::Up,
                Key::Down => CanvasKey::Down,
                Key::Home => CanvasKey::Home,
                Key::End => CanvasKey::End,
                Key::PageUp => CanvasKey::PageUp,
                Key::PageDown => CanvasKey::PageDown,
                Key::Char(c) if event.mods.ctrl => CanvasKey::Letter(c),
                // Printable input, including a space, uses Text exclusively.
                _ => continue,
            };
            push(CanvasInput::Key {
                key,
                ctrl: event.mods.ctrl,
                shift: event.mods.shift,
            });
        }
    }
}
