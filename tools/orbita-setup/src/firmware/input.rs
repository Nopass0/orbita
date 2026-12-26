//! UEFI text input, relative mouse and absolute tablet / touchscreen.
//! Wait on the firmware's own events when the screen is idle.
use super::*;
use core::{arch::x86_64::_rdtsc, time::Duration};
use uefi::{
    Event,
    boot::{EventType, ScopedProtocol, TimerTrigger, Tpl},
    proto::{
        console::{
            pointer::Pointer,
            text::{Key as InputKey, ScanCode},
        },
        unsafe_protocol,
    },
    system,
};
use uefi_raw::protocol::console::{AbsolutePointerProtocol, AbsolutePointerState};

#[derive(Debug)]
#[repr(transparent)]
#[unsafe_protocol(AbsolutePointerProtocol::GUID)]
struct Tablet(AbsolutePointerProtocol);

impl Tablet {
    fn event(&self) -> Option<Event> {
        // SAFETY: the protocol's event remains valid until the handle is released.
        unsafe { Event::from_ptr(self.0.wait_for_input) }
    }
    fn point(&self, w: usize, h: usize) -> Option<Point> {
        let mut state = AbsolutePointerState::default();
        // SAFETY: firmware supplies the protocol and a valid mode for the
        // duration of this synchronous call. No concurrent poll or event hook.
        let status = unsafe { (self.0.get_state)(&self.0, &mut state) };
        if status != Status::SUCCESS {
            return None;
        }
        // SAFETY: the tablet protocol is open and owns its mode descriptor.
        let mode = unsafe { self.0.mode.as_ref() }?;
        let axis = |p: u64, min: u64, max: u64, n: usize| {
            if min >= max {
                return None;
            }
            let fraction = (p.clamp(min, max) - min) as f64 / (max - min) as f64;
            Some((fraction * (n - 1) as f64 + 0.5) as usize)
        };
        Some(Point {
            x: axis(state.current_x, mode.absolute_min_x, mode.absolute_max_x, w)?,
            y: axis(state.current_y, mode.absolute_min_y, mode.absolute_max_y, h)?,
            down: state.active_buttons & 1 != 0,
            wheel: 0,
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Point {
    pub x: usize,
    pub y: usize,
    pub down: bool,
    pub wheel: isize,
}

pub(super) fn key() -> Option<Key> {
    system::with_stdin(|kbd| match kbd.read_key().ok()?? {
        InputKey::Printable(c) => match char::from(c) {
            '\r' | '\n' => Some(Key::Enter),
            '\t' => Some(Key::Tab),
            ' ' => Some(Key::Space),
            '\u{8}' => Some(Key::Backspace),
            '\u{1b}' => Some(Key::Esc),
            c if c.is_ascii_graphic() => Some(Key::Char(c)),
            _ => None,
        },
        InputKey::Special(scan) => Some(match scan {
            ScanCode::UP => Key::Up,
            ScanCode::DOWN => Key::Down,
            ScanCode::LEFT => Key::Left,
            ScanCode::RIGHT => Key::Right,
            ScanCode::PAGE_UP => Key::PageUp,
            ScanCode::PAGE_DOWN => Key::PageDown,
            ScanCode::ESCAPE => Key::Esc,
            ScanCode::FUNCTION_2 => Key::Language,
            ScanCode::FUNCTION_3 => Key::Contrast,
            ScanCode::FUNCTION_4 => Key::Motion,
            _ => return None,
        }),
    })
}

/// TSC is used only for animation. The setup process runs on the BSP.
pub(super) struct Clock {
    start: u64,
    ticks_per_ms: u64,
}
fn ticks() -> u64 {
    // SAFETY: RDTSC is available in this x86-64 EFI execution environment.
    unsafe { _rdtsc() }
}
impl Clock {
    pub(super) fn new() -> Self {
        let t = ticks();
        boot::stall(Duration::from_millis(10));
        let start = ticks();
        Self {
            start,
            ticks_per_ms: (start.saturating_sub(t) / 10).clamp(1_000, 50_000_000),
        }
    }
    pub(super) fn now(&self) -> u64 {
        let elapsed = ticks().saturating_sub(self.start);
        elapsed / self.ticks_per_ms * 1000
            + (elapsed % self.ticks_per_ms) * 1000 / self.ticks_per_ms
    }
}

pub(super) struct Input {
    mouse: Option<ScopedProtocol<Pointer>>,
    tablet: Option<ScopedProtocol<Tablet>>,
    position: [f64; 2],
    width: usize,
    height: usize,
    events: Vec<Event>,
    timer: Option<Event>,
}
impl Input {
    pub(super) fn new(width: usize, height: usize) -> Self {
        let mut events = Vec::with_capacity(4);
        let tablet = boot::get_handle_for_protocol::<Tablet>()
            .ok()
            // SAFETY: only this event loop reads this absolute pointer.
            .and_then(|h| unsafe { borrow::<Tablet>(h) });
        let mouse = boot::get_handle_for_protocol::<Pointer>()
            .ok()
            // SAFETY: only this event loop reads this mouse.
            .and_then(|h| unsafe { borrow::<Pointer>(h) });
        events.extend(system::with_stdin(|kbd| kbd.wait_for_key_event()));
        events.extend(tablet.as_ref().and_then(|p| p.event()));
        events.extend(mouse.as_ref().and_then(|p| p.wait_for_input_event()));
        // SAFETY: no callback, and the owned event is closed before starting another image.
        let timer =
            unsafe { boot::create_event(EventType::TIMER, Tpl::APPLICATION, None, None) }.ok();
        trace!(
            "input relative={} absolute={}",
            mouse.is_some(),
            tablet.is_some()
        );
        Self {
            mouse,
            tablet,
            position: [width as f64 * 0.5, height as f64 * 0.5],
            width,
            height,
            events,
            timer,
        }
    }
    pub(super) fn read(&mut self) -> Option<Point> {
        if let Some(point) = self
            .tablet
            .as_ref()
            .and_then(|p| p.point(self.width, self.height))
        {
            self.position = [point.x as f64, point.y as f64];
            return Some(point);
        }
        let mouse = self.mouse.as_mut()?;
        let state = mouse.read_state().ok()??;
        let mode = mouse.mode();
        let [dx, dy, z] = state.relative_movement;
        let [rx, ry, rz] = mode.resolution;
        let axis = |n: usize, p: f64, d: i32, r: u64| {
            if r == 0 {
                return p;
            }
            let gain = (self.width as f64 / 210.) / r as f64;
            (p + d as f64 * gain).clamp(0., (n - 1) as f64)
        };
        self.position = [
            axis(self.width, self.position[0], dx, rx),
            axis(self.height, self.position[1], dy, ry),
        ];
        Some(Point {
            x: self.position[0] as usize,
            y: self.position[1] as usize,
            down: state.button[0],
            wheel: if rz == 0 { 0 } else { -(z.signum() as isize) },
        })
    }
    pub(super) fn wait(&mut self, delay: Option<u64>) {
        let delay = delay.or_else(|| (self.events.is_empty()).then_some(24_000));
        if let Some(us) = delay {
            if us == 0 {
                return;
            }
            let Some(timer) = self
                .timer
                .as_ref()
                .filter(|t| boot::set_timer(t, TimerTrigger::Relative(us * 10)).is_ok())
            else {
                boot::stall(Duration::from_micros(us));
                return;
            };
            // SAFETY: a temporary reference only, always removed before timer closure.
            self.events.push(unsafe { timer.unsafe_clone() });
        }
        let result = boot::wait_for_event(&mut self.events);
        if delay.is_some() {
            self.events.pop();
        }
        if result.is_err() {
            boot::stall(Duration::from_millis(12));
        }
    }
}
impl Drop for Input {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.take() {
            let _ = boot::close_event(timer);
        }
    }
}
