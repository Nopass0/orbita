//! Keyboard-controlled pointer for systems without a graphical pointing device.

use super::{FrameInput, Key, KeyEvent, Modifiers, MouseButtons};
use crate::geom::Vec2;

const ARROWS: usize = 4;
const BUTTONS: [u8; 2] = [MouseButtons::LEFT, MouseButtons::RIGHT];
const MAX_EDGES: u8 = 8;

const fn command(key: Key) -> Option<usize> {
    match key {
        Key::Left => Some(0),
        Key::Right => Some(1),
        Key::Up => Some(2),
        Key::Down => Some(3),
        Key::Enter => Some(4),
        Key::Space => Some(5),
        _ => None,
    }
}

const fn chord(m: Modifiers) -> bool {
    m.ctrl && m.alt && !m.logo
}

#[derive(Default)]
struct Button {
    held: bool,
    shown: bool,
    edges: u8,
}

impl Button {
    fn set(&mut self, held: bool) {
        if self.held != held {
            self.held = held;
            // At capacity discard a complete pair of edges; parity is
            // preserved, so the displayed state always settles to `held`.
            self.edges = if self.edges == MAX_EDGES {
                MAX_EDGES - 1
            } else {
                self.edges + 1
            };
        }
    }

    fn sample(&mut self) -> bool {
        if self.edges != 0 {
            self.edges -= 1;
            self.shown = !self.shown;
        }
        self.shown
    }
}

/// Frame-to-frame state of the keyboard pointer fallback.
///
/// Ctrl+Alt+arrows move it in logical pixels (Shift for fine steps),
/// Ctrl+Alt+Enter holds the left button and Ctrl+Alt+Space the right one.
/// Unmodified keys are left for applications. Button edges are delivered on
/// separate frames even when the platform batches a tap into one frame.
#[derive(Default)]
pub struct KeyboardPointer {
    position: Option<Vec2>,
    consumed: u8,
    buttons: [Button; 2],
}

impl KeyboardPointer {
    fn event(&mut self, event: KeyEvent, pos: &mut Vec2, max: Vec2) -> bool {
        let Some(action) = command(event.key) else {
            return false;
        };
        let bit = 1u8 << action;
        let was_consumed = self.consumed & bit != 0;
        if !event.down {
            self.consumed &= !bit;
            if was_consumed && action >= ARROWS {
                self.buttons[action - ARROWS].set(false);
            }
            return was_consumed;
        }
        if !chord(event.mods) {
            // Modifier release while a consumed key is down must not leak
            // typematic repeats back into the focused application.
            return was_consumed;
        }
        self.consumed |= bit;
        if action >= ARROWS {
            if !was_consumed {
                self.buttons[action - ARROWS].set(true);
            }
        } else {
            let step = if event.mods.shift { 4.0 } else { 24.0 };
            match action {
                0 => pos.x = (pos.x - step).max(0.0),
                1 => pos.x = (pos.x + step).min(max.x),
                2 => pos.y = (pos.y - step).max(0.0),
                _ => pos.y = (pos.y + step).min(max.y),
            }
        }
        true
    }

    /// Transfer the cursor between keyboard emulation and a relative mouse
    /// when the first mouse connects or the last one disconnects. Positions
    /// are in logical desktop pixels. Held buttons and pending clicks belong
    /// to the old input source and must not be replayed on a later switch.
    pub fn exchange_position(&mut self, mouse: &mut Option<Vec2>) {
        core::mem::swap(&mut self.position, mouse);
        self.consumed = 0;
        self.buttons = Default::default();
    }

    /// Consume fallback shortcuts from `input` and populate its mouse fields.
    ///
    /// The cursor starts at screen center; coordinates stay within current
    /// screen bounds even after resize or a HiDPI scale change. Call once per
    /// UI frame, only when the platform has no hardware pointing device.
    ///
    /// ```
    /// use orbita_ui::{FrameInput, Vec2};
    /// use orbita_ui::input::keyboard_pointer::KeyboardPointer;
    /// let mut i = FrameInput { width: 640, height: 480, scale: 1.0, ..Default::default() };
    /// KeyboardPointer::default().apply(&mut i);
    /// assert_eq!(i.mouse, Some(Vec2::new(320.0, 240.0)));
    /// ```
    pub fn apply(&mut self, input: &mut FrameInput) {
        let scale = if input.scale.is_finite() && input.scale > 0.0 {
            input.scale.max(0.125)
        } else {
            1.0
        };
        let max = Vec2::new(
            input.width.saturating_sub(1) as f32 / scale,
            input.height.saturating_sub(1) as f32 / scale,
        );
        let mut pos = self.position.unwrap_or(Vec2::new(
            input.width as f32 * 0.5 / scale,
            input.height as f32 * 0.5 / scale,
        ));
        pos.x = pos.x.clamp(0.0, max.x);
        pos.y = pos.y.clamp(0.0, max.y);
        input
            .keys
            .retain(|event| !self.event(*event, &mut pos, max));
        self.position = Some(pos);
        let mut buttons = 0;
        for (state, bit) in self.buttons.iter_mut().zip(BUTTONS) {
            if !chord(input.mods) {
                state.set(false);
            }
            if state.sample() {
                buttons |= bit;
            }
        }
        input.mouse = Some(pos);
        input.buttons = MouseButtons(buttons);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHORD: Modifiers = Modifiers {
        ctrl: true,
        alt: true,
        shift: false,
        logo: false,
    };
    const PLAIN: Modifiers = Modifiers {
        ctrl: false,
        alt: false,
        shift: false,
        logo: false,
    };

    fn frame(events: &[(Key, bool, Modifiers)], mods: Modifiers) -> FrameInput {
        FrameInput {
            width: 640,
            height: 480,
            scale: 1.0,
            mods,
            keys: events
                .iter()
                .map(|&(key, down, mods)| KeyEvent { key, down, mods })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn unplug_returns_to_latest_position_without_replaying_a_drag() {
        let mut keyboard = KeyboardPointer::default();
        let mut drag = frame(
            &[
                (Key::Up, true, CHORD),
                (Key::Enter, true, CHORD),
                (Key::Space, true, CHORD),
                (Key::Space, false, CHORD),
            ],
            CHORD,
        );
        keyboard.apply(&mut drag);
        assert!(drag.buttons.has(MouseButtons::LEFT));
        let mut mouse = None;
        keyboard.exchange_position(&mut mouse);
        assert_eq!(mouse, Some(Vec2::new(320.0, 216.0)));

        // Enter was released while the mouse controlled the desktop.
        mouse = Some(Vec2::new(365.0, 216.0));
        keyboard.exchange_position(&mut mouse);
        assert_eq!(mouse, None);
        let mut resume = frame(&[(Key::Right, true, CHORD)], CHORD);
        keyboard.apply(&mut resume);
        assert_eq!(resume.mouse, Some(Vec2::new(389.0, 216.0)));
        assert_eq!(resume.buttons, MouseButtons(0));
        let mut press = frame(&[(Key::Enter, true, CHORD)], CHORD);
        keyboard.apply(&mut press);
        assert!(press.buttons.has(MouseButtons::LEFT));
    }

    #[test]
    fn ordinary_navigation_and_typing_are_unmodified() {
        let mut pointer = KeyboardPointer::default();
        let mut input = frame(
            &[
                (Key::Down, true, PLAIN),
                (Key::Enter, true, PLAIN),
                (Key::Space, true, PLAIN),
            ],
            PLAIN,
        );
        input.text.push(' ');
        let keys = input.keys.clone();
        pointer.apply(&mut input);
        assert_eq!(input.keys, keys);
        assert_eq!(input.text, " ");
        assert_eq!(input.mouse, Some(Vec2::new(320.0, 240.0)));
        assert_eq!(input.buttons, MouseButtons(0));
    }

    #[test]
    fn repeat_motion_and_fine_steps_are_consumed_and_keep_the_cursor_in_bounds() {
        let mut pointer = KeyboardPointer::default();
        let mut input = frame(
            &[
                (Key::Left, true, CHORD),
                (Key::Left, true, CHORD),
                (
                    Key::Down,
                    true,
                    Modifiers {
                        shift: true,
                        ..CHORD
                    },
                ),
            ],
            CHORD,
        );
        pointer.apply(&mut input);
        assert!(input.keys.is_empty());
        assert_eq!(input.mouse, Some(Vec2::new(272.0, 244.0)));
        let mut resized = frame(
            &[(Key::Left, false, PLAIN), (Key::Right, true, CHORD)],
            CHORD,
        );
        resized.width = 9;
        resized.height = 7;
        resized.scale = 2.0;
        pointer.apply(&mut resized);
        assert_eq!(resized.mouse, Some(Vec2::new(4.0, 3.0)));
        assert!(resized.keys.is_empty());
        resized.width = 0;
        resized.height = 0;
        pointer.apply(&mut resized);
        assert_eq!(resized.mouse, Some(Vec2::new(0.0, 0.0)));
    }

    #[test]
    fn coalesced_taps_observe_separate_frames_and_do_not_leak_keyups() {
        let mut pointer = KeyboardPointer::default();
        let mut tap = frame(
            &[
                (Key::Enter, true, CHORD),
                (Key::Enter, true, CHORD),
                (Key::Enter, false, PLAIN),
                (Key::Space, true, CHORD),
                (Key::Space, false, PLAIN),
            ],
            PLAIN,
        );
        pointer.apply(&mut tap);
        assert!(tap.keys.is_empty());
        assert_eq!(
            tap.buttons,
            MouseButtons(MouseButtons::LEFT | MouseButtons::RIGHT)
        );
        let mut next = frame(&[], PLAIN);
        pointer.apply(&mut next);
        assert_eq!(next.buttons, MouseButtons(0));
    }

    #[test]
    fn dropping_a_modifier_releases_drag_and_filters_remaining_repeats() {
        let mut pointer = KeyboardPointer::default();
        let mut press = frame(&[(Key::Enter, true, CHORD)], CHORD);
        pointer.apply(&mut press);
        assert!(press.buttons.has(MouseButtons::LEFT));
        let mut drag = frame(&[(Key::Right, true, CHORD)], CHORD);
        pointer.apply(&mut drag);
        assert!(drag.buttons.has(MouseButtons::LEFT));
        assert_eq!(drag.mouse, Some(Vec2::new(344.0, 240.0)));
        let mut change = frame(&[(Key::Enter, true, PLAIN)], PLAIN);
        pointer.apply(&mut change);
        assert!(!change.buttons.has(MouseButtons::LEFT));
        assert!(change.keys.is_empty());
        let mut again = frame(
            &[(Key::Enter, false, PLAIN), (Key::Enter, true, PLAIN)],
            PLAIN,
        );
        pointer.apply(&mut again);
        assert_eq!(again.keys.len(), 1);
        assert!(again.keys[0].down);
    }

    #[test]
    fn coalesced_keyboard_click_activates_the_dock() {
        use crate::{Desktop, apps::AppKind, system::DemoSystem};
        let mut desktop = Desktop::new(DemoSystem::boxed());
        let mut pointer = KeyboardPointer::default();
        let mut first = frame(&[], PLAIN);
        first.time = 1.0;
        pointer.apply(&mut first);
        desktop.frame(&first);
        let mut mouse = frame(&[(Key::Left, true, CHORD)], CHORD);
        mouse.keys.extend((0..8).map(|_| KeyEvent {
            key: Key::Down,
            down: true,
            mods: CHORD,
        }));
        mouse.time = 4.0; // dock at rest (button y=412..456)
        pointer.apply(&mut mouse);
        assert_eq!(mouse.mouse, Some(Vec2::new(296.0, 432.0)));
        desktop.frame(&mouse);
        let mut tap = frame(
            &[(Key::Enter, true, CHORD), (Key::Enter, false, CHORD)],
            PLAIN,
        );
        tap.time = 4.1;
        pointer.apply(&mut tap);
        desktop.frame(&tap);
        let mut released = frame(&[], PLAIN);
        released.time = 4.2;
        pointer.apply(&mut released);
        desktop.frame(&released);
        assert!(
            desktop
                .windows
                .iter()
                .any(|w| w.app.kind() == AppKind::Terminal)
        );
    }

    #[test]
    fn edge_overflow_is_bounded_without_sticking_buttons() {
        let mut pointer = KeyboardPointer::default();
        let mut burst = frame(
            &[(Key::Enter, true, CHORD), (Key::Enter, false, CHORD)].repeat(31),
            CHORD,
        );
        pointer.apply(&mut burst);
        assert!(burst.buttons.has(MouseButtons::LEFT));
        for _ in 0..MAX_EDGES {
            let mut after = frame(&[], CHORD);
            pointer.apply(&mut after);
            burst = after;
        }
        assert_eq!(burst.buttons, MouseButtons(0));
    }
}
