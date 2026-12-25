//! Marks for time jumps and an animated play/pause replacement.
//! All coordinates are relative to the transport cell. The cell keeps
//! its original hit area through the press and release.
use super::{Color, Ease, Icon, Paint, Rect, Ui, Vec2, id2, text};

// A 300 degree arc, sampled once in the design rather than evaluating
// trigonometric functions on every frame of the player.
const ARC: [(f32, f32); 26] = [
    (0.866, -0.500),
    (0.951, -0.309),
    (0.995, -0.105),
    (0.995, 0.105),
    (0.951, 0.309),
    (0.866, 0.500),
    (0.743, 0.669),
    (0.588, 0.809),
    (0.407, 0.914),
    (0.208, 0.978),
    (0., 1.),
    (-0.208, 0.978),
    (-0.407, 0.914),
    (-0.588, 0.809),
    (-0.743, 0.669),
    (-0.866, 0.500),
    (-0.951, 0.309),
    (-0.995, 0.105),
    (-0.995, -0.105),
    (-0.951, -0.309),
    (-0.866, -0.500),
    (-0.743, -0.669),
    (-0.588, -0.809),
    (-0.407, -0.914),
    (-0.208, -0.978),
    (0., -1.),
];

pub(crate) fn skip(ui: &mut Ui, area: Rect, forward: bool, ink: Color) {
    let center = area.center();
    let size = area.h.min(area.w);
    let radius = size * 0.397;
    let origin = center.add(Vec2::new(0., 0.055 * size));
    let x_scale = if forward { radius } else { -radius };
    let point = |x, y| origin.add(Vec2::new(x * x_scale, y * radius));
    let path = ARC.map(|(x, y)| point(x, y));
    let stroke = (size * 0.079).max(1.22);
    let tip = [point(-0.31, -1.29), point(0.07, -1.), point(-0.31, -0.70)];
    for points in [&path[..], &tip[..]] {
        ui.p.polyline(points, false, stroke, 0.84, Paint::Solid(ink), area);
    }
    let style = crate::tokens::TextStyle {
        size: (size * 0.52).max(10.),
        line: size * 0.67,
        tracking: 0.,
        ..text::TITLE_SM
    };
    let digits = area
        .center_box(size, size)
        .translate(Vec2::new(0., size * 0.07));
    ui.p.text_in(digits, &style, "5", ink, 0.5);
}

pub(crate) fn transport(ui: &mut Ui, id: u64, area: Rect, running: bool, ink: Color) {
    let t = ui.anim(
        id2(id, 0x113),
        if running { 1. } else { 0. },
        if ui.look.animations { 0.18 } else { 0. },
        Ease::Soft,
    );
    for (icon, alpha, nudge) in [(Icon::IPlay, 1. - t, 0.034), (Icon::IPause, t, 0.)] {
        if alpha <= 0.002 {
            continue;
        }
        let offset = (0.18 * (1. - alpha) + nudge) * area.w;
        let side = (area.w * (0.58 + 0.42 * alpha)).max(1.);
        let r = area.center_box(side, side).translate(Vec2::new(
            if icon == Icon::IPlay { offset } else { -offset },
            0.,
        ));
        ui.icon(icon, r, ink.fade(alpha));
    }
}
