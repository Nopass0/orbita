//! The active Activity sees only a small allowlist of navigation buttons.
//! Never forward text, system combinations, keyboard shortcuts or input for
//! a text field, modal sheet, popup or another window.
use super::*;
use orbita_apk::{KeyCode, KeyEvent, MAX_KEY_EVENTS};

pub(super) fn collect(cx: &AppCx, activity: &mut Activity) -> Option<Event> {
    let input = &cx.ui.input;
    if !activity.accepts_keys()
        || !cx.focused
        || cx.ui.keys_taken
        || cx.ui.focus.is_some()
        || cx.ui.popup.is_some()
        || input.keys.len() > MAX_KEY_EVENTS
        || input.keys.iter().any(|k| k.mods != Default::default())
    {
        activity.reset_keys();
        return None;
    }
    if input.keys.is_empty() {
        return None;
    }
    let mut offered = Vec::new();
    for event in &input.keys {
        let code = match event.key {
            Key::Left => KeyCode::Left,
            Key::Right => KeyCode::Right,
            Key::Up => KeyCode::Up,
            Key::Down => KeyCode::Down,
            Key::Space => KeyCode::Space,
            Key::Enter => KeyCode::Enter,
            _ => continue,
        };
        offered.push(KeyEvent {
            code,
            down: event.down,
        });
    }
    (!offered.is_empty()).then_some(Event::Keys(offered))
}
