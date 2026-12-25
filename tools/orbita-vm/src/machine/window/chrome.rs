//! Host-only window decorations. All hit tests and the guest transform share
//! a physical-pixel frame. Never reserve space inside the guest framebuffer.
use super::{PhysicalPosition, PhysicalSize, Viewport, Window};
use std::time::{Duration, Instant};
use winit::window::{CursorIcon, ResizeDirection};

const HEADER: f64 = 36.;
const BORDER: f64 = 4.;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Frame {
    pub size: PhysicalSize<u32>,
    pub scale: f32,
    pub header: u32,
    pub maximized: bool,
    pub button: f32,
    rim: u32,
}

impl Frame {
    pub fn new(size: PhysicalSize<u32>, scale: f64, fullscreen: bool, maximized: bool) -> Self {
        let scale = if scale.is_finite() {
            scale.clamp(0.5, 8.)
        } else {
            1.
        };
        let header = if fullscreen {
            0
        } else {
            (HEADER * scale).round() as u32
        };
        let rim = if fullscreen || maximized {
            0
        } else {
            (BORDER * scale).round() as u32
        };
        // Keep all three buttons reachable on narrow portrait windows.
        let button = (f64::from(size.width) / 5.)
            .clamp(32. * scale, 42. * scale)
            .round();
        Self {
            size,
            scale: scale as f32,
            header: header.min(size.height),
            maximized,
            button: button as f32,
            rim,
        }
    }

    // is_maximized can involve an X11 round trip. Only call it on native
    // geometry changes, never on pointer motion or each guest presentation.
    pub fn for_window(window: &Window, size: PhysicalSize<u32>) -> Self {
        Self::new(
            size,
            window.scale_factor(),
            window.fullscreen().is_some(),
            window.is_maximized(),
        )
    }

    pub fn outer(content: PhysicalSize<u32>, scale: f64) -> PhysicalSize<u32> {
        let full = Self::new(PhysicalSize::new(u32::MAX, u32::MAX), scale, false, false);
        PhysicalSize::new(
            content.width.saturating_add(2 * full.rim),
            content.height.saturating_add(full.header + full.rim),
        )
    }

    pub fn content(self) -> PhysicalSize<u32> {
        PhysicalSize::new(
            self.size.width.saturating_sub(2 * self.rim),
            self.size.height.saturating_sub(self.header + self.rim),
        )
    }

    pub fn viewport(self, guest: (u32, u32)) -> Viewport {
        let mut area = Viewport::fit(self.content(), guest);
        if area.width != 0 {
            area.left += self.rim;
            area.top += self.header;
        }
        area
    }

    pub fn on_caption(self, pos: PhysicalPosition<f64>) -> bool {
        self.hit(pos) != Hit::Outside
    }

    fn hit(self, pos: PhysicalPosition<f64>) -> Hit {
        use ResizeDirection::*;
        let (x, y) = (pos.x, pos.y);
        let (width, height) = (f64::from(self.size.width), f64::from(self.size.height));
        if self.header == 0 || !(0.0..width).contains(&x) || !(0.0..height).contains(&y) {
            return Hit::Outside;
        }
        let edge = f64::from(self.rim);
        if edge > 0. && (x < edge || y < edge || x >= width - edge || y >= height - edge) {
            let diagonal = edge * 2.5;
            let direction = match (
                x < diagonal,
                x >= width - diagonal,
                y < diagonal,
                y >= height - diagonal,
            ) {
                (true, _, true, _) => NorthWest,
                (_, true, true, _) => NorthEast,
                (true, _, _, true) => SouthWest,
                (_, true, _, true) => SouthEast,
                (true, _, _, _) => West,
                (_, true, _, _) => East,
                (_, _, true, _) => North,
                _ => South,
            };
            return Hit::Edge(direction);
        }
        if y >= f64::from(self.header) {
            return Hit::Outside;
        }
        let start = width - 3. * f64::from(self.button);
        if x < start {
            return Hit::Title;
        }
        Hit::Control(if x < start + f64::from(self.button) {
            Button::Minimize
        } else if x < width - f64::from(self.button) {
            Button::Maximize
        } else {
            Button::Close
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Button {
    Minimize,
    Maximize,
    Close,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Hit {
    #[default]
    Outside,
    Title,
    Control(Button),
    Edge(ResizeDirection),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Activate(Button),
    Move,
    Resize(ResizeDirection),
}

// A reversal starts at the actually displayed value, independent of the
// refresh rate. The curve reaches its endpoint exactly, then stops waking.
#[derive(Clone, Copy, Default)]
struct Fade {
    from: f32,
    on: bool,
    start: Option<Instant>,
}

impl Fade {
    fn sample(&self, now: Instant, press: bool) -> (f32, bool) {
        let to = f32::from(self.on);
        let Some(start) = self.start else {
            return (to, false);
        };
        let seconds = match (press, self.on) {
            (true, true) => 0.060,
            (true, false) => 0.115,
            (false, true) => 0.130,
            (false, false) => 0.170,
        };
        let t = now.saturating_duration_since(start).as_secs_f32() / seconds;
        if t >= 1. || self.from == to {
            (to, false)
        } else {
            (to + (self.from - to) * (1. - t).powi(3), true)
        }
    }

    fn aim(&mut self, now: Instant, press: bool, on: bool) -> bool {
        if self.on == on {
            return false;
        }
        self.from = self.sample(now, press).0;
        self.start = Some(now);
        self.on = on;
        true
    }
}

#[derive(Default)]
pub(super) struct Controls {
    pub frame: Frame,
    pub finger: Option<u64>,
    hit: Hit,
    pressed: Option<Button>,
    title_down: Option<PhysicalPosition<f64>>,
    click: Option<(Instant, PhysicalPosition<f64>)>,
    fades: [Fade; 6],
    pub cursor: CursorIcon,
    pub next: Option<Instant>,
}

impl Controls {
    pub fn desired_cursor(&self) -> CursorIcon {
        match self.hit {
            Hit::Edge(direction) if !self.captured() => direction.into(),
            _ => CursorIcon::Default,
        }
    }

    pub fn captured(&self) -> bool {
        self.pressed.is_some() || self.title_down.is_some()
    }

    pub fn over_frame(&self) -> bool {
        self.hit != Hit::Outside
    }

    pub fn reset(&mut self) {
        self.hit = Hit::Outside;
        self.title_down = None;
        self.pressed = None;
        self.click = None;
        self.finger = None;
        self.fades = Default::default();
        self.next = None;
    }

    fn nearby(&self, a: PhysicalPosition<f64>, b: PhysicalPosition<f64>, dp: f64) -> bool {
        (a.x - b.x).abs().max((a.y - b.y).abs()) <= dp * f64::from(self.frame.scale)
    }

    pub fn motion(&mut self, at: Option<PhysicalPosition<f64>>) -> Option<Action> {
        self.hit = at.map_or(Hit::Outside, |p| self.frame.hit(p));
        if let (Some(from), Some(pos)) = (self.title_down, at)
            && !self.nearby(from, pos, 3.)
        {
            // Defer WM capture past the drag threshold. X11 and Win32 can
            // both swallow the button-up that completes a double click.
            self.title_down = None;
            self.click = None;
            return Some(Action::Move);
        }
        None
    }

    pub fn button(
        &mut self,
        down: bool,
        at: Option<PhysicalPosition<f64>>,
        now: Instant,
    ) -> Option<Action> {
        if !down {
            if let Some(origin) = self.title_down.take()
                && self.hit == Hit::Title
            {
                self.click = Some((now, origin));
            }
            return self
                .pressed
                .take()
                .filter(|&key| self.hit == Hit::Control(key))
                .map(Action::Activate);
        }
        let previous = self.click.take();
        self.title_down = None;
        self.pressed = None;
        match self.hit {
            Hit::Outside => {}
            Hit::Edge(direction) => return Some(Action::Resize(direction)),
            Hit::Control(key) => self.pressed = Some(key),
            Hit::Title => {
                if let (Some((time, point)), Some(pos)) = (previous, at)
                    && now.saturating_duration_since(time) <= Duration::from_millis(440)
                    && self.nearby(point, pos, 5.)
                {
                    return Some(Action::Activate(Button::Maximize));
                }
                self.title_down = at;
            }
        }
        None
    }

    pub fn transition(&mut self, now: Instant) -> bool {
        let mut changed = false;
        for (i, button) in [Button::Minimize, Button::Maximize, Button::Close]
            .into_iter()
            .enumerate()
        {
            let hot = self.hit == Hit::Control(button)
                && self.pressed.is_none_or(|held| held == button)
                && self.title_down.is_none();
            changed |= self.fades[i].aim(now, false, hot);
            changed |= self.fades[i + 3].aim(now, true, hot && self.pressed.is_some());
        }
        changed
    }

    pub fn animate(&mut self, now: Instant) -> [f32; 6] {
        let mut running = false;
        let values = std::array::from_fn(|index| {
            let (v, active) = self.fades[index].sample(now, index >= 3);
            running |= active;
            v
        });
        self.next = (running && self.frame.header > 0).then_some(now + Duration::from_millis(7));
        values
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f64, y: f64) -> Option<PhysicalPosition<f64>> {
        Some(PhysicalPosition::new(x, y))
    }

    fn controls() -> Controls {
        Controls {
            frame: Frame::new((1288, 840).into(), 1., false, false),
            ..Default::default()
        }
    }

    #[test]
    fn pixel_mode_round_trips_all_guest_corners_at_fractional_dpi() {
        for scale in [0.75, 1., 1.25, 1.5, 1.75, 2., 2.625] {
            for size in [(1280, 800), (480, 1040), (1081, 675)] {
                let outer = Frame::outer(size.into(), scale);
                let frame = Frame::new(outer, scale, false, false);
                assert_eq!(frame.content(), size.into());
                let area = frame.viewport(size);
                assert_eq!((area.width, area.height), size);
                for x in [0, size.0 - 1] {
                    for y in [0, size.1 - 1] {
                        let p = PhysicalPosition::new(
                            f64::from(area.left + x) + 0.5,
                            f64::from(area.top + y) + 0.5,
                        );
                        assert_eq!(frame.hit(p), Hit::Outside);
                        assert_eq!(area.map(p), Some((x as u16, y as u16, true)));
                    }
                }
                let above = PhysicalPosition::new(f64::from(area.left), f64::from(area.top) - 0.1);
                assert_eq!(area.map(above), Some((0, 0, false)));
                assert!(frame.on_caption(above));
            }
        }
    }

    #[test]
    fn fullscreen_has_no_hot_regions_and_maximization_removes_only_resize_gutters() {
        let size = PhysicalSize::new(1920, 1080);
        let full = Frame::new(size, 1.5, true, true);
        assert_eq!(full.viewport((1280, 720)), Viewport::fit(size, (1280, 720)));
        assert_eq!(full.hit((1919., 1.).into()), Hit::Outside);
        let maximized = Frame::new(size, 1.5, false, true);
        assert_eq!(maximized.content(), (1920, 1026).into());
        assert_eq!(
            maximized.hit((1919., 1.).into()),
            Hit::Control(Button::Close)
        );
        assert_eq!(maximized.hit((1., 1079.).into()), Hit::Outside);
        for dims in [(0, 0), (0, 1080), (1920, 0), (4, 6)] {
            let area = Frame::new(dims.into(), 2., false, false).viewport((1280, 720));
            assert_eq!(area, Viewport::default());
        }
    }

    #[test]
    fn all_eight_resize_zones_are_disjoint_from_guest_input() {
        use ResizeDirection::*;
        let mut c = controls();
        for (x, y, direction) in [
            (0., 0., NorthWest),
            (580., 1., North),
            (1287., 8., NorthEast),
            (1286., 340., East),
            (1284., 837., SouthEast),
            (828., 838., South),
            (1., 839., SouthWest),
            (0., 500., West),
        ] {
            c.motion(at(x, y));
            assert_eq!(c.desired_cursor(), CursorIcon::from(direction));
            assert_eq!(
                c.button(true, at(x, y), Instant::now()),
                Some(Action::Resize(direction))
            );
            assert!(
                c.frame
                    .viewport((1280, 800))
                    .map((x, y).into())
                    .is_some_and(|(_, _, inside)| !inside)
            );
        }
    }

    #[test]
    fn controls_activate_only_on_matching_release_and_cancel_on_focus_loss() {
        let mut c = controls();
        let now = Instant::now();
        for (x, key) in [
            (1183., Button::Minimize),
            (1225., Button::Maximize),
            (1267., Button::Close),
        ] {
            c.motion(at(x, 18.));
            assert_eq!(c.button(true, at(x, 18.), now), None);
            assert!(c.captured());
            assert_eq!(
                c.button(false, at(x, 18.), now),
                Some(Action::Activate(key))
            );
            assert!(!c.captured());
        }
        c.button(true, at(1267., 18.), now);
        c.motion(at(1225., 18.));
        assert_eq!(c.button(false, at(1225., 18.), now), None);
        c.button(true, at(1225., 18.), now);
        c.reset();
        c.motion(at(1225., 18.));
        assert_eq!(c.button(false, at(1225., 18.), now), None);
    }

    #[test]
    fn drag_threshold_preserves_double_click_and_does_not_start_a_second_drag() {
        let mut c = controls();
        let now = Instant::now();
        let position = at(580., 18.);
        c.motion(position);
        c.button(true, position, now);
        assert_eq!(c.motion(at(582., 17.)), None);
        c.button(false, position, now);
        let later = now + Duration::from_millis(200);
        assert_eq!(
            c.button(true, position, later),
            Some(Action::Activate(Button::Maximize))
        );
        c.button(false, position, later);
        c.button(true, position, later);
        assert_eq!(c.motion(at(600., 18.)), Some(Action::Move));
        assert_eq!(c.motion(at(601., 16.)), None);
        c.button(false, position, later);
        assert_eq!(c.button(true, position, later), None);
    }

    #[test]
    fn hover_and_press_reverse_continuously_and_settle_without_idle_redraws() {
        let mut c = controls();
        let now = Instant::now();
        let position = at(1267., 18.);
        c.motion(position);
        assert!(c.transition(now));
        assert!(!c.transition(now));
        let tap = now + Duration::from_millis(36);
        c.button(true, position, tap);
        assert!(c.transition(tap));
        let away = tap + Duration::from_millis(20);
        let before = c.animate(away);
        assert!(before[2] > 0. && before[2] < 1. && before[5] > 0. && before[5] < 1.);
        assert!(c.next.is_some());
        c.motion(None);
        c.transition(away);
        assert_eq!(before, c.animate(away));
        assert_eq!(c.animate(away + Duration::from_millis(180)), [0.; 6]);
        assert_eq!(c.next, None);
    }
}
