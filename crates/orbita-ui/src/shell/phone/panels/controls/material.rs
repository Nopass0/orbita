//! Position-coupled glass. Only paint follows the wave. Hit boxes never move.
use super::*;

#[derive(Clone, Copy)]
struct Pose {
    scale: f32,
    offset: Vec2,
    alpha: f32,
}

fn pose(screen: Rect, rect: Rect, progress: f32) -> Pose {
    let from = (rect.y - screen.h * 0.075).max(0.);
    let travel = (screen.bottom() - from).clamp(1., screen.h * 0.265);
    let t = ((screen.h * progress - from) / travel).clamp(0., 1.);
    let u = 1. - t;
    // Cubic release, followed by a small, critically damped return. A
    // reversal retraces exactly the same positions at any refresh rate.
    let lag = u * u * (1. - 2.16 * t);
    Pose {
        scale: 1. - 0.21 * lag,
        offset: Vec2::new(
            (screen.center().x - rect.center().x) * 0.062 * lag,
            -34. * lag,
        ),
        alpha: (t * (2. - t) * 1.45).min(1.),
    }
}

pub(super) struct Reveal(bool);

impl Reveal {
    pub fn begin(ui: &mut Ui, phone: Option<&Phone>, flow: bool, rect: Rect) -> Self {
        let k = phone.map_or(1., |p| p.panel.progress);
        if k >= 1. || !ui.look.animations || !flow {
            return Self(false);
        }
        let p = pose(ui.screen(), rect, k);
        ui.p.push_transform(rect.center(), p.scale, p.offset);
        ui.p.push_opacity(p.alpha);
        Self(true)
    }
    pub fn end(self, ui: &mut Ui) {
        if self.0 {
            ui.p.pop_opacity();
            ui.p.pop_transform();
        }
    }
}

pub(super) fn surface(
    ui: &mut Ui,
    r: Rect,
    radius: f32,
    opacity: f32,
    color: Color,
    on: f32,
    press: f32,
) {
    let t = ui.theme;
    let depth = ui.app_icons.depth;
    let dark = t.mode == ThemeMode::Dark;
    let field = t
        .surface_overlay
        .mix(color, on * if dark { 0.23 } else { 0.13 });
    let field = field.mix(t.ink, 0.054 * press);
    let alpha = 1. - (1. - opacity) * depth;
    let top = field.mix(Color::WHITE, depth * (0.046 + press * 0.04));
    let bottom = field.mix(t.surface_base, depth * 0.29);
    ui.p.lens(
        r,
        radius,
        [
            top.with_alpha(alpha),
            bottom.with_alpha(alpha + 0.13 * (1. - alpha)),
        ],
        depth,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_reveal_is_reversible_without_depending_on_frame_count() {
        for (w, h) in [(320., 570.), (480., 1040.), (1040., 480.)] {
            let screen = Rect::new(0., 0., w, h);
            let tile = Rect::new(15., 110., 121., 70.);
            let bottom = Rect::new(15., h - 130., 121., 70.);
            assert_eq!(pose(screen, tile, 0.).alpha, 0.);
            assert_eq!(pose(screen, bottom, 0.46).alpha, 0.);
            assert_eq!(pose(screen, tile, 0.46).alpha, 1.);
            for r in [tile, bottom] {
                let done = pose(screen, r, 1.);
                assert_eq!(done.scale, 1.);
                assert_eq!(done.alpha, 1.);
                assert_eq!(done.offset.length(), 0.);
                let mut prev = 0.;
                let mut spring = false;
                for step in 0..=240 {
                    let p = pose(screen, r, step as f32 / 240.);
                    assert!(p.alpha >= prev && p.alpha <= 1.);
                    assert!((0.78..=1.02).contains(&p.scale));
                    spring |= p.scale > 1.001;
                    prev = p.alpha;
                }
                assert!(spring);
            }
        }
    }
}
