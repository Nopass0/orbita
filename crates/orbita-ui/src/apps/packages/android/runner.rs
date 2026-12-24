//! Android controls are clipped to the untrusted activity surface. A button
//! dispatches only its own numeric reference to the isolated interpreter.
use super::*;
use orbita_apk::{View, Widget};

fn line_height(view: &View) -> f32 {
    view.text_sp.map_or(24., |n| n * 1.24)
}

fn height(view: &View, button: f32) -> f32 {
    let line = line_height(view);
    let body = match view.kind {
        Widget::Text => line + 10.,
        Widget::Button => button.max(line + 8.),
    };
    body + f32::from(view.padding[1] + view.padding[3])
}

pub(super) fn draw(cx: &mut AppCx, r: Rect, app: &Activity, scroll: &mut f32) -> Option<Event> {
    let s = cx.ui.views.packages;
    let t = cx.ui.theme;
    let l = cx.settings.language;
    let footer = Rect::new(r.x, r.bottom() - 34., r.w, 34.);
    let note = l.text(
        "Изолировано · без доступа к устройству",
        "Isolated · no device access",
    );
    let text = cx.ui.p.ellipsize(&text::LABEL_13, note, r.w.max(1.));
    cx.ui
        .p
        .text_in(footer, &text::LABEL_13, &text, t.ink_muted, 0.5);
    let area = Rect {
        h: (r.h - 42.).max(1.),
        ..r
    };
    let [start, before, end, after] = app.insets().map(f32::from);
    let row_height = |row: &[View]| {
        let button = if row.len() > 1 {
            s.key_height
        } else {
            s.button
        };
        row.iter().map(|v| height(v, button)).fold(0., f32::max)
    };
    let h =
        app.rows().map(|row| row_height(row) + s.gap).sum::<f32>() + s.inset * 2. + before + after
            - s.gap;
    let offset = cx.ui.scroll(cx.id("android-content"), area, h, scroll);
    let card = area.center_box((area.w - 14.).clamp(1., 442.), h.min(area.h));
    cx.ui.p.rect(card, s.radius, Paint::Solid(s.sheet(t)));
    cx.ui.push_clip(card, s.radius);
    let mut y = card.y + s.inset + before - offset;
    let mut event = None;
    let mut first = 0;
    for views in app.rows() {
        let total = row_height(views);
        let count = views.len() as f32;
        let usable = (card.w - s.inset * 2. - start - end).max(1.);
        let gap = s.column_gap.min(usable / (count * 4.));
        let width = ((usable - gap * (count - 1.)) / count).max(1.);
        for (column, v) in views.iter().enumerate() {
            let index = first + column;
            let [left, top, right, bottom] = v.padding.map(f32::from);
            let row = Rect::new(
                card.x + s.inset + start + column as f32 * (width + gap) + left,
                y + top,
                (width - left - right).max(1.),
                total - top - bottom,
            );
            let clipped = row.intersect(&card);
            if clipped.is_empty() {
                continue;
            }
            let key = id2(cx.id("android-widget"), index as u64);
            let hit = cx.ui.interact(key, clipped);
            let hover = if v.interactive {
                cx.ui.hover_t(key, hit.hovered)
            } else {
                0.
            };
            let ink = if v.kind == Widget::Button {
                let press = cx.ui.hover_t(id2(key, 1), v.interactive && hit.down);
                let keypad = views.len() > 1;
                let numeric = keypad && v.text.bytes().all(|c| c.is_ascii_digit());
                let strength = if numeric { 0.065 } else { 0.115 } + hover * 0.075 + press * 0.09;
                let radius = if keypad { s.key_radius } else { s.radius };
                let keycap = row.inset(press * 1.8);
                let color = if numeric { t.ink } else { t.accent };
                cx.ui.p.rect(
                    keycap,
                    radius.min(keycap.h * 0.5),
                    Paint::Solid(color.fade(strength)),
                );
                if !v.interactive {
                    t.ink_muted
                } else if numeric {
                    t.ink
                } else {
                    t.accent_text
                }
            } else if v.text_sp.is_some_and(|n| n >= 32.) {
                t.accent_text
            } else {
                t.ink
            };
            let mut style = if v.kind == Widget::Button || v.text_sp.is_some_and(|n| n >= 20.) {
                text::TITLE_MD
            } else {
                text::BODY_LG
            };
            if let Some(size) = v.text_sp {
                style.size = size;
                style.line = line_height(v)
            }
            let label = cx.ui.p.ellipsize(&style, &v.text, (row.w - 10.).max(1.));
            cx.ui
                .p
                .text_in(row, &style, &label, ink, if v.centered { 0.5 } else { 0. });
            if v.interactive && hit.clicked {
                event = Some(Event::Click(index))
            }
        }
        first += views.len();
        y += total + s.gap;
    }
    cx.ui.pop_clip();
    event
}
