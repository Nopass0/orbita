//! One gesture transaction, with an immutable target and a locked axis.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Hit {
    Outside,
    Card(u64),
    Close(u64),
}
impl Hit {
    fn owner(self) -> Option<u64> {
        match self {
            Self::Card(id) | Self::Close(id) => Some(id),
            Self::Outside => None,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Action {
    Home,
    Focus(u64),
    Close(u64),
}

#[derive(Clone, Copy, PartialEq)]
enum Axis {
    Pending,
    Horizontal,
    Vertical,
}

struct Drag {
    hit: Hit,
    origin: f32,
    from: Vec2,
    last: Vec2,
    at: f64,
    velocity: Vec2,
    axis: Axis,
}

impl Drag {
    fn new(hit: Hit, origin: f32, from: Vec2, at: f64) -> Self {
        Self {
            hit,
            origin,
            from,
            last: from,
            at,
            velocity: Vec2::ZERO,
            axis: Axis::Pending,
        }
    }
    fn sample(&mut self, p: Vec2, now: f64) -> Vec2 {
        let delta = p.sub(self.from);
        if self.axis == Axis::Pending && delta.x.abs().max(delta.y.abs()) >= 8. {
            self.axis = if delta.x.abs() > delta.y.abs() {
                Axis::Horizontal
            } else {
                Axis::Vertical
            };
        }
        let dt = (now - self.at) as f32;
        let change = p.sub(self.last);
        if change != Vec2::ZERO {
            let v = change.scale(1. / dt.max(0.008));
            let amount = if self.velocity == Vec2::ZERO {
                1.
            } else {
                (dt * 23.).clamp(0.36, 1.)
            };
            self.velocity = self.velocity.lerp(v, amount);
            self.last = p;
            self.at = now;
        } else if dt > 0.095 {
            self.velocity = Vec2::ZERO;
        }
        delta
    }
}

#[derive(Clone, Copy)]
struct Curve {
    start: f64,
    duration: f32,
    from: f32,
    to: f32,
    slope: f32,
}
impl Curve {
    fn new(now: f64, duration: f32, from: f32, to: f32, speed: f32) -> Self {
        let distance = to - from;
        // Cubic Hermite with a zero end velocity. The normalized initial
        // derivative is monotone up to three, even on a short flick.
        let slope = if distance.abs() > 0.001 {
            (speed * duration / distance).clamp(0., 3.)
        } else {
            0.
        };
        Self {
            start: now,
            duration,
            from,
            to,
            slope,
        }
    }
    fn sample(self, now: f64, animate: bool) -> (f32, f32) {
        if !animate || self.duration <= 0. {
            return (self.to, 1.);
        }
        let t = (((now - self.start) as f32) / self.duration).clamp(0., 1.);
        let k = t * t * (3. - 2. * t) + self.slope * t * (1. - t) * (1. - t);
        (math::lerp(self.from, self.to, k), t)
    }
}

struct Flight {
    owner: u64,
    curve: Curve,
    dismiss: bool,
}

#[derive(Default)]
pub(super) struct Deck {
    pub(super) position: f32,
    drag: Option<Drag>,
    snap: Option<Curve>,
    lift: Option<(u64, f32)>,
    flight: Option<Flight>,
    collapse: f32,
}

fn after(position: f32, slot: usize, left: usize) -> f32 {
    let centered = math::round(position);
    let move_left = if centered > slot as f32 { 1. } else { 0. };
    (centered - move_left).clamp(0., left.saturating_sub(1) as f32)
}

impl Deck {
    pub(super) fn interrupt(&mut self) {
        self.drag = None;
        self.snap = None;
        self.flight = None;
        self.lift = None;
        self.collapse = 0.;
        self.position = math::round(self.position).max(0.);
    }
    pub(super) fn removed(&mut self, slot: usize, left: usize) {
        self.position = after(self.position, slot, left);
        self.interrupt();
    }
    pub(super) fn geometry(
        &self,
        window: u64,
        index: usize,
        closing: Option<usize>,
        total: usize,
    ) -> (f32, f32) {
        let mut side = self.position - index as f32;
        if let Some(slot) = closing
            && index != slot
        {
            let shift = after(self.position, slot, total.saturating_sub(1)) - self.position;
            side += (shift + if index > slot { 1. } else { 0. }) * self.collapse;
        }
        let up = self.lift.filter(|t| t.0 == window).map_or(0., |t| t.1);
        (side, up)
    }
    pub(super) fn moving_card(&self) -> Option<u64> {
        self.lift.map(|t| t.0)
    }
    fn glide(&mut self, now: f64, duration: f32, max: f32, aim: f32, speed: f32) {
        let target = math::round(aim).clamp(0., max);
        let d = (target - self.position).abs();
        if duration <= 0. || d < 0.001 {
            self.position = target;
            self.snap = None;
        } else {
            self.snap = Some(Curve::new(
                now,
                duration * (0.63 + 0.37 * d.min(1.)),
                self.position,
                target,
                speed,
            ));
        }
    }
    fn toss(&mut self, layout: Layout, wid: u64, dismiss: bool, velocity: f32, now: f64, duration: f32) {
        let height = self.lift.map_or(0., |t| t.1);
        let end = if dismiss {
            -(layout.area.h + layout.header).max(-height)
        } else {
            0.
        };
        let curve = Curve::new(
            now,
            duration * if dismiss { 0.69 } else { 0.74 },
            height,
            end,
            velocity,
        );
        self.flight = Some(Flight {
            owner: wid,
            curve,
            dismiss,
        });
        self.lift = Some((wid, height));
        self.snap = None;
    }
    fn advance(&mut self, ui: &mut Ui, windows: &[Window], duration: f32) -> Option<Action> {
        let moving = duration > 0.;
        if let Some(s) = self.snap {
            let (value, t) = s.sample(ui.now, moving);
            self.position = value;
            if t >= 1. {
                self.snap = None;
            } else {
                ui.anims.mark_active();
            }
        }
        let Some(ref flight) = self.flight else {
            return None;
        };
        if live(windows).all(|w| w.id != flight.owner) {
            self.interrupt();
            return None;
        }
        let (y, t) = flight.curve.sample(ui.now, moving);
        self.lift = Some((flight.owner, y));
        if flight.dismiss {
            self.collapse = math::smoothstep(0.06, 1., t);
        }
        if t < 1. {
            ui.anims.mark_active();
        } else if flight.dismiss {
            return Some(Action::Close(flight.owner));
        } else {
            self.flight = None;
            self.lift = None;
        }
        None
    }
    pub(super) fn input(
        &mut self,
        ui: &mut Ui,
        windows: &[Window],
        layout: Layout,
        duration: f32,
    ) -> Option<Action> {
        let duration = duration * ui.anims.speed;
        let max = live(windows).count().saturating_sub(1) as f32;
        if self.flight.is_some() {
            return self.advance(ui, windows, duration);
        }
        self.advance(ui, windows, duration);
        if self.drag.is_none() && self.snap.is_none() {
            self.position = self.position.clamp(0., max);
        }
        let mouse = ui.mouse;
        let track = id("phone-recents-track");
        let resp = ui.interact(track, layout.area);
        if resp.pressed {
            self.snap = None;
            let hit = layout.hit(mouse, self.position, windows);
            self.drag = Some(Drag::new(hit, self.position, mouse, ui.now));
        }
        if let Some(mut drag) = self.drag.take() {
            let stale = drag
                .hit
                .owner()
                .is_some_and(|wid| live(windows).all(|w| w.id != wid));
            let interrupted = ui
                .input
                .touches
                .iter()
                .any(|t| t.phase == crate::input::TouchPhase::Cancel);
            if stale
                || interrupted
                || ui.active != Some(track)
                || ui.input.mouse.is_none()
                || !resp.down && !ui.left_released()
            {
                self.interrupt();
                return None;
            }
            let delta = drag.sample(mouse, ui.now);
            match drag.axis {
                Axis::Pending => {}
                Axis::Horizontal => {
                    let proposed = drag.origin + delta.x / layout.pitch;
                    let limit = proposed.clamp(0., max);
                    let excess = proposed - limit;
                    self.position = limit + excess / (3. + excess.abs() * 5.);
                }
                Axis::Vertical => {
                    if let Some(wid) = drag.hit.owner() {
                        let dy = if delta.y <= 0. {
                            delta.y
                        } else {
                            delta.y / (3. + delta.y / 36.)
                        };
                        self.lift = Some((wid, dy));
                    }
                }
            }
            if !ui.left_released() {
                self.drag = Some(drag);
                return None;
            }
            match drag.axis {
                Axis::Pending if resp.clicked && layout.hit(mouse, self.position, windows) == drag.hit => {
                    match drag.hit {
                        Hit::Outside => return Some(Action::Home),
                        Hit::Card(wid) => return Some(Action::Focus(wid)),
                        Hit::Close(wid) => self.toss(layout, wid, true, 0., ui.now, duration),
                    }
                }
                Axis::Vertical if drag.hit.owner().is_some() => {
                    let dismiss = -delta.y >= (layout.card.h * 0.17).clamp(46., 148.)
                        || (-delta.y >= 40. && drag.velocity.y < -630.);
                    self.toss(
                        layout,
                        drag.hit.owner().unwrap(),
                        dismiss,
                        drag.velocity.y,
                        ui.now,
                        duration,
                    );
                }
                _ => {
                    let speed = drag.velocity.x / layout.pitch;
                    let flick = if drag.axis == Axis::Horizontal && delta.x.abs() > 18. {
                        (speed * 0.15).clamp(-1.25, 1.25)
                    } else {
                        0.
                    };
                    self.glide(ui.now, duration, max, self.position + flick, speed);
                }
            }
        } else {
            let key = |k| ui.input.pressed(k);
            let wheel = if resp.hovered {
                ui.input.wheel.y - ui.input.wheel.x
            } else {
                0.
            };
            let mut delta = 0.;
            if key(Key::Left) || wheel > 0. {
                delta = 1.;
            }
            if key(Key::Right) || wheel < 0. {
                delta = -1.;
            }
            if delta != 0. {
                let base = self.snap.map_or(self.position, |s| s.to);
                self.glide(ui.now, duration, max, base + delta, delta * 4.);
            } else if let Some(w) = live(windows).nth(math::round(self.position) as usize) {
                if key(Key::Enter) {
                    return Some(Action::Focus(w.id));
                }
                if key(Key::Delete) {
                    self.toss(layout, w.id, true, 0., ui.now, duration);
                }
            }
        }
        self.advance(ui, windows, duration)
    }
}
