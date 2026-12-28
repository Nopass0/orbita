//! Text belongs only to the focused, explicitly opted-in interactive frame.
//! The application never sees raw scan codes or system-wide key releases.
use super::NativeView;
use crate::{FrameInput, Key};
use orbita_abi::window::{CanvasInput, CanvasKey};

// Four full PS/2 drain cycles can be pending while a guest paints a
// document. Keep text and shortcuts in one FIFO, with separate budgets.
// Only layout scalars use this reserve. Clipboard grants never do.
const TEXT_CAPACITY: usize = 256;

impl NativeView {
    fn queued_scalars(&self) -> usize {
        self.events
            .iter()
            .filter(|e| matches!(CanvasInput::decode(e.word), Some(CanvasInput::Text(_))))
            .count()
    }

    // Motion at ordinary occupancy must stay constant-time. Count text
    // only when it could change whether a pointer packet can be queued.
    pub(super) fn controls_full(&self, limit: usize) -> bool {
        self.events.len() >= limit && self.events.len() - self.queued_scalars() >= limit
    }

    pub(crate) fn canvas_keyboard(&mut self, input: &FrameInput, clipboard: &str) {
        self.route_keys(input, |event| super::WindowEvent::keyboard(event, clipboard));
    }

    pub(crate) fn paint_keyboard(
        &mut self,
        input: &FrameInput,
        clipboard: &crate::clipboard::Clipboard,
        target: &alloc::sync::Arc<crate::clipboard::PaintTarget>,
    ) {
        self.route_keys(input, |event| super::WindowEvent::paint_keyboard(event, clipboard, target));
    }

    fn route_keys(
        &mut self,
        input: &FrameInput,
        encode: impl Fn(CanvasInput) -> Option<super::WindowEvent>,
    ) {
        if (input.text.is_empty() && input.keys.is_empty()) || !self.interactive_frame() {
            return;
        }
        let queued = self.queued_scalars();
        let mut scalars = TEXT_CAPACITY.saturating_sub(queued);
        // Leave the last control slot for the release of a captured pointer.
        let mut controls = 31usize.saturating_sub(self.events.len() - queued);
        let mut push = |event: CanvasInput| {
            let remaining = if matches!(event, CanvasInput::Text(_)) {
                &mut scalars
            } else {
                &mut controls
            };
            if *remaining > 0
                && let Some(encoded) = encode(event)
            {
                self.events.push_back(encoded);
                *remaining -= 1;
            }
        };
        // A slow frame can contain e.g. "a", Enter, "b" and Ctrl+S.
        // Set 1 emits a translated scalar per printable key-down, while
        // input methods can supply independent chunks. Never reconstruct
        // characters from shortcut keys or apply end-of-frame modifiers
        // to an earlier physical key-down.
        let printable = |event: &crate::KeyEvent| {
            event.down
                && !(event.mods.alt || event.mods.logo || event.mods.ctrl)
                && matches!(event.key, Key::Char(_) | Key::Space)
        };
        let mut text = input.text.chars();
        let paired = !input.text.is_empty()
            && input.keys.iter().filter(|k| printable(k)).count() == text.clone().count();
        if !paired && !(input.mods.alt || input.mods.logo || input.mods.ctrl) {
            for c in text.by_ref().take(TEXT_CAPACITY) {
                push(CanvasInput::Text(c));
            }
        }
        for event in &input.keys {
            if !event.down || event.mods.alt || event.mods.logo {
                continue;
            }
            if paired && printable(event) {
                if let Some(c) = text.next() {
                    push(CanvasInput::Text(c));
                }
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
