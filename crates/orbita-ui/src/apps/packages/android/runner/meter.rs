//! Reuse the shell's slider and gesture arbitration. The app receives
//! only an integer in its own range, never raw coordinates or touch data.
use super::*;
use crate::{anim::Ease, input::MouseButtons, tokens::motion};

pub(super) fn draw(
    cx: &mut AppCx,
    row: Rect,
    key: u64,
    view: &View,
    (current, maximum): (u16, u16),
    tracking: &mut Option<u64>,
    index: usize,
) -> Option<Event> {
    let mut fraction = f32::from(current) / f32::from(maximum.max(1));
    let t = cx.ui.theme;
    if view.kind == Widget::ProgressBar {
        let v = cx
            .ui
            .anim(key, fraction, motion::FAST, Ease::Out)
            .clamp(0., 1.);
        let bar = row.center_box(row.w, 6.);
        cx.ui.p.rect(bar, 3., Paint::Solid(t.surface_sunken));
        if v > 0. {
            let fill = Rect {
                w: bar.w * v,
                ..bar
            };
            cx.ui
                .p
                .rect(fill, 3., Paint::linear(90., t.amb_blue, t.accent));
        }
        return None;
    }
    let available = view.interactive && row.w >= 32. && maximum > 0;
    let held = (!available).then(|| cx.ui.hold_input());
    if held.is_some() {
        cx.ui.p.push_opacity(0.5);
    }
    let track = row.center_box((row.w - 24.).max(1.), 20.);
    cx.ui.push_clip(row, 0.);
    let change = cx.ui.slider(key, track, &mut fraction);
    cx.ui.pop_clip();
    if let Some(input) = held {
        cx.ui.p.pop_opacity();
        cx.ui.resume_input(input);
        if *tracking == Some(key) {
            *tracking = None;
        }
        return None;
    }
    let pressed = cx.ui.active == Some(key) && cx.ui.input.buttons.has(MouseButtons::LEFT);
    let ending = *tracking == Some(key) && !pressed;
    let next = (fraction * f32::from(maximum) + 0.5) as u16;
    if ending || change && next != current {
        *tracking = pressed.then_some(key);
        cx.ui.focus = None;
        cx.ui.hide_keyboard = true;
        return Some(Event::Seek(index, next, pressed));
    }
    None
}
