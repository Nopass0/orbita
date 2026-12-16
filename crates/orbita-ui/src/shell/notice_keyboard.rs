//! Keyboard access to actions on the current screenshot notice.
//! Focus refers to a notice ID and a specific button, never to a row index.

use super::Desktop;
use crate::input::{Key, KeyEvent};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Action {
    Open,
    Save,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) focused: Option<(u64, Action)>,
    armed: Option<(u64, Action)>,
    tab_held: bool,
    enter_held: bool,
}

pub(super) fn route(desktop: &mut Desktop) {
    let active = desktop.center_open && !desktop.launcher.open && !desktop.calendar
        && desktop.ui.popup.is_none() && !desktop.ui.keys_taken;
    // Open remains first, and a host that exposes only Save does not gain a
    // keyboard write action from this paired-button pilot.
    let eligible = if active && desktop.screenshot_notice_open {
        desktop.notices.iter().take(4)
            .find(|notice| desktop.screenshot_preview_for_notice(notice.id).is_some())
            .map(|notice| notice.id)
    } else {
        None
    };
    let can_save = desktop.screenshot_notice_save
        && eligible.is_some_and(|id| desktop.screenshot_png_for_notice(id).is_some());
    let state = &mut desktop.notice_keyboard;
    let stale = state.focused.is_some_and(|(id, action)|
        Some(id) != eligible || (action == Action::Save && !can_save));
    if stale || eligible.is_none() || desktop.ui.left_pressed() {
        *state = State::default();
    }
    let Some(eligible) = eligible else { return };
    if desktop.ui.left_pressed() {
        return; // The pointer interaction owns this frame.
    }

    let mut activate = None;
    desktop.ui.input.keys.retain(|&KeyEvent { key, down, mods }| {
        let plain = !mods.ctrl && !mods.alt && !mods.logo;
        match key {
            Key::Tab if plain || state.tab_held => {
                if !down {
                    state.tab_held = false;
                } else if !state.tab_held && plain {
                    state.tab_held = true;
                    let action = match state.focused.map(|(_, action)| action) {
                        Some(Action::Open) if can_save => Action::Save,
                        _ => Action::Open,
                    };
                    state.focused = Some((eligible, action));
                    state.armed = None;
                }
                false
            }
            Key::Enter => {
                let owns_key = state.focused.is_some() || state.armed.is_some();
                if down {
                    if !state.enter_held {
                        state.enter_held = true;
                        state.armed = if plain && !mods.shift { state.focused } else { None };
                    } else if !plain || mods.shift {
                        state.armed = None;
                    }
                } else {
                    state.enter_held = false;
                    if state.armed.take().is_some_and(|action| Some(action) == state.focused)
                        && plain && !mods.shift
                    {
                        activate = state.focused;
                    }
                }
                !owns_key
            }
            Key::Escape => {
                *state = State::default();
                activate = None;
                true // Existing center close path owns Escape.
            }
            _ => true,
        }
    });
    match activate {
        Some((id, Action::Open)) => desktop.pending_screenshot_open = Some(id),
        Some((id, Action::Save)) if can_save => desktop.pending_screenshot_save = Some(id),
        _ => {}
    }
}
