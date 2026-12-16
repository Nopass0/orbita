//! Keyboard access to the control center's read-only screenshot Open action.
//! A selection refers to the notice ID, not a row that can be reordered.

use super::Desktop;
use crate::input::{Key, KeyEvent};

#[derive(Default)]
pub(super) struct State {
    pub(super) focused_open: Option<u64>,
    armed: Option<u64>,
}

pub(super) fn route(desktop: &mut Desktop) {
    let active = desktop.center_open && !desktop.launcher.open && !desktop.calendar
        && desktop.ui.popup.is_none() && !desktop.ui.keys_taken;
    let eligible = if active && desktop.screenshot_notice_open {
        desktop.notices.iter().take(4)
            .find(|notice| desktop.screenshot_preview_for_notice(notice.id).is_some())
            .map(|notice| notice.id)
    } else {
        None
    };
    let state = &mut desktop.notice_keyboard;
    if state.focused_open != eligible || desktop.ui.left_pressed() {
        *state = State::default();
    }
    let Some(eligible) = eligible else { return };
    if desktop.ui.left_pressed() {
        return; // The pointer interaction owns this frame.
    }

    let mut open = None;
    desktop.ui.input.keys.retain(|&KeyEvent { key, down, mods }| {
        let plain = !mods.ctrl && !mods.alt && !mods.logo;
        match key {
            Key::Tab if plain => {
                if down {
                    state.focused_open = Some(eligible);
                    state.armed = None;
                }
                false
            }
            Key::Enter if state.focused_open == Some(eligible) => {
                if down {
                    state.armed = (plain && !mods.shift).then_some(eligible);
                } else if state.armed.take() == Some(eligible) && plain && !mods.shift {
                    open = Some(eligible);
                }
                false
            }
            Key::Escape => {
                *state = State::default();
                open = None;
                true // Existing center close path handles Escape as before.
            }
            _ => true,
        }
    });
    if let Some(id) = open {
        desktop.pending_screenshot_open = Some(id);
    }
}
