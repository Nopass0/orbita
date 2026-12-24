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
