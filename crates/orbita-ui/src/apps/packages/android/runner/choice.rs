//! Android compound controls share Orbita's toggle, drag and reduced-motion
//! behavior. A visible state change can invoke only the current DEX listener.
use super::*;

pub(super) fn draw(cx: &mut AppCx, row: Rect, view: &View, key: u64) -> bool {
    let t = cx.ui.theme;
    let held = (!view.interactive).then(|| cx.ui.hold_input());
    if held.is_some() {
        cx.ui.p.push_opacity(0.52);
    }
    cx.ui.push_clip(row, 0.);
    let mut checked = view.checked;
    let switch = matches!(view.kind, Widget::Switch | Widget::ToggleButton);
    let label = if switch {
        let (label, control) = row.split_right(58.);
        cx.ui
            .toggle(id2(key, 3), control.center_box(46., 26.), &mut checked);
        label
    } else {
        let (control, label) = row.split_left(32.);
        let center = control.center();
        // The whole 44+ px row is a tap target. Draw the native check
        // without letting its smaller hit rectangle steal this gesture.
        let snapshot = cx.ui.hold_input();
        let pos = Vec2::new(center.x - 9., center.y - 10.);
        if view.kind == Widget::RadioButton {
            cx.ui.radio(id2(key, 4), pos, "", checked);
        } else {
            cx.ui.checkbox(id2(key, 4), pos, "", &mut checked);
        }
        cx.ui.resume_input(snapshot);
        label
    };
    let hit = cx
        .ui
        .interact(id2(key, 5), if switch { label } else { row });
    let text = cx
        .ui
        .p
        .ellipsize(&text::BODY_MD, &view.text, (label.w - 8.).max(1.));
    cx.ui.p.text_in(label, &text::BODY_MD, &text, t.ink, 0.);
    cx.ui.pop_clip();
    if let Some(saved) = held {
        cx.ui.p.pop_opacity();
        cx.ui.resume_input(saved);
    }
    view.interactive && (hit.clicked || checked != view.checked)
}
