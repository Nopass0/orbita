//! Horizontal seeking belongs to the player, not to a screen-sized
//! global gesture. The initial press decides whether the track or image
//! owns the gesture. A vertical move scales subsequent x deltas only.
use super::{
    Player,
    controls::{Bar, timestamp},
};
use crate::{
    anim::Ease,
    color::Color,
    geom::{Rect, Vec2},
    gfx::Paint,
    tokens::{motion, text},
    ui::{Ui, id2},
};
use alloc::format;

struct Drag {
    owner: u64,
    start: Vec2,
    last_x: f32,
    playing: bool,
    moved: bool,
    track: bool,
    direct: bool,
}

#[derive(Default)]
pub(super) struct Scrub {
    drag: Option<Drag>,
    pub(super) active: bool,
    pub(super) ignore_tap: bool,
    factor: f32,
    hint: Option<f64>,
}

impl Scrub {
    pub(super) fn begin(&mut self, ui: &Ui, owner: u64, playing: bool, track: bool) {
        self.drag = Some(Drag {
            owner,
            start: ui.mouse,
            last_x: ui.mouse.x,
            playing,
            moved: false,
            track,
            direct: track,
        });
        self.active = track;
        self.ignore_tap = false;
        self.factor = 1.;
    }

    pub(super) fn advance(&mut self, ui: &mut Ui, p: &mut Player, body: Rect, bar: &Bar) -> bool {
        self.ignore_tap = false;
        let Some(drag) = self.drag.as_mut() else {
            return false;
        };
        if ui.active != Some(drag.owner) {
            self.drag = None;
            self.active = false;
            return false;
        }
        let distance = ui.mouse.sub(drag.start);
        let threshold = if ui.touch { 8. } else { 4. };
        drag.moved |=
            drag.track || (distance.x.abs() >= threshold && distance.x.abs() > distance.y.abs());
        let moved = drag.moved;
        if moved {
            self.active = true;
            self.factor = match (-distance.y) as i32 {
                144.. => 0.1,
                68.. => 0.25,
                _ => 1.,
            };
            let duration = p.movie.duration();
            let (range, width) = if drag.track {
                (duration, bar.track.w)
            } else {
                (duration.min(ui.views.video.range), body.w)
            };
            drag.direct &= self.factor == 1.;
            let position = if drag.direct {
                duration * f64::from(((ui.mouse.x - bar.track.x) / width).clamp(0., 1.))
            } else {
                p.position + f64::from((ui.mouse.x - drag.last_x) / width * self.factor) * range
            }
            .clamp(0., duration);
            drag.last_x = ui.mouse.x;
            // A stationary pointer should let an in-flight seek finish.
            if (position - p.position).abs() > 0.000_001 {
                p.seek(position);
            }
            p.playing = drag.playing && position < duration;
            self.hint = Some(ui.now + 0.40);
            ui.anims.mark_active();
        }
        if ui.left_released() {
            self.ignore_tap = moved || distance.length() >= threshold;
            self.active = false;
            self.drag = None;
        }
        moved
    }

    pub(super) fn draw(&self, ui: &mut Ui, p: &Player, scope: u64, body: Rect, bar: &Bar) {
        let Some(until) = self.hint else {
            return;
        };
        let visible = self.active || (ui.look.animations && ui.now < until);
        if visible && !self.active {
            ui.anims.mark_active();
        }
        let alpha = ui.anim(
            id2(scope, 18),
            if visible { 1. } else { 0. },
            motion::FAST,
            Ease::Out,
        );
        if alpha <= 0.001 || bar.rect.y - body.y < 54. {
            return;
        }
        let tenths = libm::floor(p.position * 10.) as u64 % 10;
        let time = format!("{}.{tenths}", timestamp(p.position));
        let hint = if self.factor < 0.2 {
            "0.1×"
        } else if self.factor < 0.8 {
            "0.25×"
        } else {
            ""
        };
        let label = if hint.is_empty() {
            time
        } else {
            format!("{time}  {hint}")
        };
        let w = (ui.p.measure(&text::MONO_MD, &label) + 32.).min(body.w - 8.);
        let center = bar.track.x + bar.track.w * (p.position / p.movie.duration()) as f32;
        let x = (center - w / 2.).clamp(body.x + 4., body.right() - w - 4.);
        let y = (bar.rect.y - 52.).max(body.y + 2.);
        let r = Rect::new(x, y, w, 40.).translate(Vec2::new(0., 6. * (1. - alpha)));
        ui.p.push_opacity(alpha);
        let fill = Color::BLACK.fade(0.74);
        if ui.views.video.glass {
            ui.lens(r, 20., fill);
        } else {
            ui.p.rect(r, 20., Paint::Solid(fill));
        }
        ui.p.text_in(r, &text::MONO_MD, &label, Color::WHITE, 0.5);
        ui.p.pop_opacity();
    }
}
