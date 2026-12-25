//! Keep Android list interaction on Orbita's native touch path. A vertical
//! drag is claimed by Ui::scroll before a row can receive its release.
use super::*;

pub(super) fn draw(cx: &mut AppCx, row: Rect, visible: Rect, view: &View, key: u64) -> bool {
    let t = cx.ui.theme;
    let hit = cx.ui.interact(key, visible);
    let selected = cx.ui.hover_t(id2(key, 1), view.checked);
    let pressed = cx.ui.hover_t(id2(key, 2), view.interactive && hit.down);
    let hover = cx.ui.hover_t(id2(key, 3), view.interactive && hit.hovered);
    let radius = cx.ui.views.packages.key_radius.min(0.45 * row.h);
    let shade = t
        .accent
        .fade(0.13 * selected + 0.08 * pressed + 0.05 * hover);
    cx.ui
        .p
        .rect(row.inset(1.4 * pressed), radius, Paint::Solid(shade));
    let inset = 12.;
    let divider = Rect::new(
        row.x + inset,
        row.bottom(),
        (row.w - 2. * inset).max(1.),
        1.,
    );
    cx.ui.p.rect(
        divider,
        0.,
        Paint::Solid(t.stroke_strong.fade(0.34 * (1. - selected))),
    );
    let (label, marker) = row.split_right(48.);
    let label = label.inset(inset.min((label.w * 0.5).max(0.)));
    let text = cx
        .ui
        .p
        .ellipsize(&text::BODY_LG, &view.text, label.w.max(1.));
    cx.ui.p.text_in(label, &text::BODY_LG, &text, t.ink, 0.);
    if view.kind == Widget::ChoiceRow {
        let frame = marker.center_box(23., 23.);
        cx.ui.p.rect_ex(
            frame,
            9.0.into(),
            Paint::Solid(t.accent.fade(0.11 * selected)),
            1.3,
            t.stroke_strong.mix(t.accent_text, selected),
        );
    }
    if selected > 0.001 {
        let d = 14. + 7. * selected;
        cx.ui.icon_w(
            Icon::ICheck,
            marker.center_box(d, d),
            t.accent_text.fade(selected),
            1.4,
        );
    }
    view.interactive && hit.clicked
}

pub(super) fn tile(cx: &mut AppCx, row: Rect, visible: Rect, view: &View, key: u64) -> bool {
    let t = cx.ui.theme;
    let hit = cx.ui.interact(key, visible);
    let spinner = view.kind == Widget::Spinner;
    let selected = cx.ui.hover_t(id2(key, 1), view.checked);
    let pressed = cx.ui.hover_t(id2(key, 2), view.interactive && hit.down);
    let hover = cx.ui.hover_t(id2(key, 3), view.interactive && hit.hovered);
    let radius = cx.ui.views.packages.key_radius.min(0.45 * row.h);
    let amount = 0.04 + 0.12 * selected + 0.08 * pressed + 0.05 * hover;
    cx.ui.p.rect_ex(
        row.inset(1.5 * pressed),
        radius.into(),
        Paint::Solid(t.accent.fade(amount)),
        1.,
        t.stroke_subtle
            .mix(t.accent_line, selected + (1. - selected) * hover),
    );
    let label = if spinner {
        let (label, mark) = row.split_right((row.w * 0.25).min(46.));
        let glyph = mark.center_box(18., 18.);
        cx.ui
            .icon(Icon::IChevD, glyph, t.accent_text.fade(1. - selected));
        cx.ui
            .icon(Icon::IChevU, glyph, t.accent_text.fade(selected));
        label
    } else {
        row
    };
    let pad = (0.1 * label.w).min(if spinner { 14. } else { 8. });
    let label = label.inset(pad);
    let style = crate::tokens::TextStyle {
        size: view
            .text_sp
            .unwrap_or(if spinner { 17. } else { 15. })
            .clamp(11., 22.),
        ..text::BODY_MD
    };
    let text = cx.ui.p.ellipsize(&style, &view.text, label.w.max(1.));
    cx.ui.p.text_in(
        label,
        &style,
        &text,
        if view.interactive { t.ink } else { t.ink_muted },
        if spinner { 0. } else { 0.5 },
    );
    view.interactive && hit.clicked
}
