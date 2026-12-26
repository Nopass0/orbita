//! UEFI text input, relative mouse and absolute tablet / touchscreen.
//! Keep only opaque handles between polls so unplugging a receiver does
//! not leave a borrowed protocol or event in the setup wait set.
use super::*;
mod hid;
use core::{arch::x86_64::_rdtsc, time::Duration};
use orbita_setup::pointer::{
    Cursor, Point,
    devices::{Interface, Report, Signal},
};
use uefi::{
    Event,
    boot::{EventType, TimerTrigger, Tpl},
    proto::{
        console::{
            pointer::Pointer,
            text::{Key as InputKey, ScanCode},
        },
        unsafe_protocol,
        usb::io::UsbIo,
    },
    system,
};
use uefi_raw::protocol::console::{AbsolutePointerProtocol, AbsolutePointerState};

#[derive(Debug)]
#[repr(transparent)]
#[unsafe_protocol(AbsolutePointerProtocol::GUID)]
struct Tablet(AbsolutePointerProtocol);

impl Tablet {
    fn point(&self, cursor: &mut Cursor, source: usize) -> Option<Point> {
        let mut state = AbsolutePointerState::default();
        // SAFETY: firmware supplies the protocol and a valid mode for the
        // duration of this synchronous call. No concurrent poll or event hook.
        let status = unsafe { (self.0.get_state)(&self.0, &mut state) };
        if status != Status::SUCCESS {
            return None;
        }
        // SAFETY: the tablet protocol is open and owns its mode descriptor.
        let mode = unsafe { self.0.mode.as_ref() }?;
        cursor.absolute(
            source,
            [
                [mode.absolute_min_x, state.current_x, mode.absolute_max_x],
                [mode.absolute_min_y, state.current_y, mode.absolute_max_y],
            ],
            state.active_buttons & 1 != 0,
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Press {
    Key(Key),
    Rescan,
    Keyboard,
    Inspect,
    NextMode,
}

pub(super) fn key() -> Option<Press> {
    let input = system::with_stdin(|kbd| kbd.read_key().ok().flatten())?;
    Some(Press::Key(match input {
        InputKey::Printable(c) => match char::from(c) {
            '\r' | '\n' => Key::Enter,
            '\t' => Key::Tab,
            ' ' => Key::Space,
            '\u{8}' => Key::Backspace,
            '\u{1b}' => Key::Esc,
            c if c.is_ascii_graphic() => Key::Char(c),
            _ => return None,
        },
        InputKey::Special(scan) => match scan {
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
            ScanCode::FUNCTION_5 => return Some(Press::Rescan),
            ScanCode::FUNCTION_6 => return Some(Press::Keyboard),
            ScanCode::FUNCTION_7 => return Some(Press::Inspect),
            ScanCode::FUNCTION_8 => return Some(Press::NextMode),
            _ => return None,
        },
    }))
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Device {
    Mouse(Handle),
    Tablet(Handle),
}
impl Device {
    fn sample(self, cursor: &mut Cursor, source: usize) -> Option<Point> {
        match self {
            Self::Mouse(h) => {
                // SAFETY: one synchronous sample. No reset, callbacks, cached
                // protocol address or exclusive open across an event wait.
                let mut io = unsafe { borrow::<Pointer>(h) }?;
                let p = io.get_mut()?;
                let state = p.read_state().ok()??;
                cursor.relative(
                    source,
                    state.relative_movement,
                    p.mode().resolution,
                    state.button[0],
                )
            }
            Self::Tablet(h) => {
                // SAFETY: same single-sample lifetime as the mouse.
                unsafe { borrow::<Tablet>(h) }?.get()?.point(cursor, source)
            }
        }
    }
}

pub(super) struct Input {
    devices: Vec<Device>,
    usb: Vec<Handle>,
    direct: Vec<hid::Receiver>,
    receiver: usize,
    lost: bool,
    #[cfg(feature = "trace")]
    log_idle: bool,
    pub cursor: Cursor,
    dimensions: [usize; 2],
    timer: Option<Event>,
    next_scan: u64,
    round_robin: usize,
    last_motion: Option<u64>,
}

impl Input {
    pub(super) fn new(width: usize, height: usize) -> Self {
        // SAFETY: no callback, and closed before starting another image.
        let timer =
            unsafe { boot::create_event(EventType::TIMER, Tpl::APPLICATION, None, None) }.ok();
        Self {
            timer,
            devices: Vec::new(),
            usb: Vec::new(),
            direct: Vec::new(),
            receiver: 0,
            lost: false,
            #[cfg(feature = "trace")]
            log_idle: true,
            cursor: Cursor::new(width, height),
            dimensions: [width, height],
            next_scan: 0,
            round_robin: 0,
            last_motion: None,
        }
    }

    /// Return true when the old capture must be discarded. A firmware USB
    /// driver may publish the child pointer after startup or after a rescan.
    pub(super) fn scan(&mut self, clock: &Clock, force: bool, report: &mut Report) -> bool {
        let now = clock.now();
        if core::mem::take(&mut self.lost) && !force {
            report.direct = self.direct.len();
            report.signal = Signal::Waiting;
            return true;
        }
        if !force && now < self.next_scan {
            return false;
        }
        self.next_scan = now.saturating_add(1_250_000);
        let usb = boot::find_handles::<UsbIo>().unwrap_or_default();
        let changed = force || self.usb != usb;
        if changed {
            report.usb.clear();
            self.usb = usb;
            for &handle in &self.usb {
                let Some(interface) = describe(handle) else {
                    continue;
                };
                report.usb.push(interface);
                if interface.boot_mouse() {
                    // Only ask the firmware to bind the specific HID mouse.
                    // No disconnect, reset, recursive bus scan or disk driver.
                    let _ = boot::connect_controller(handle, None, None, false);
                }
            }
            report.organize();
        }
        let mut found = Vec::new();
        let mice = boot::find_handles::<Pointer>().unwrap_or_default();
        let tablets = boot::find_handles::<Tablet>().unwrap_or_default();
        report.screen = self.dimensions;
        report.relative = mice.len();
        report.absolute = tablets.len();
        // Prefer individual USB endpoints over a console multiplexer which
        // may combine stale PS/2 and USB resolutions.
        found.extend(mice.into_iter().map(Device::Mouse));
        found.extend(tablets.into_iter().map(Device::Tablet));
        found.sort_by_key(|d| match d {
            Device::Mouse(h) | Device::Tablet(h) => !self.usb.contains(h),
        });
        if !changed && found == self.devices {
            return false;
        }
        self.direct.clear();
        self.receiver = 0;
        let started = clock.now();
        let mut candidates = Vec::new();
        for &handle in &self.usb {
            if found.contains(&Device::Mouse(handle)) || found.contains(&Device::Tablet(handle)) {
                continue;
            }
            let Some(interface) = describe(handle).filter(|d| d.candidate()) else {
                continue;
            };
            candidates.push((handle, interface));
        }
        candidates.sort_by_key(|(_, interface)| (!interface.razer(), !interface.boot_mouse()));
        for (handle, interface) in candidates.into_iter().take(8) {
            if clock.now().saturating_sub(started) > 36_000 {
                break;
            }
            if let Some(input) = hid::Receiver::open(handle, interface) {
                self.direct.push(input);
            }
        }
        report.direct = self.direct.len();
        #[cfg(feature = "trace")]
        {
            self.log_idle = true;
        }
        self.devices = found;
        self.round_robin = 0;
        self.cursor.cancel();
        report.signal = Signal::Waiting;
        report.pressed = false;
        trace!(
            "input relative={} absolute={} usb={} direct={} probe_us={}",
            report.relative,
            report.absolute,
            report.usb.len(),
            report.direct,
            clock.now().saturating_sub(started)
        );
        true
    }

    pub(super) fn read(&mut self, clock: &Clock, report: &mut Report) -> Option<Point> {
        let now = clock.now();
        let event = self.sample(clock);
        #[cfg(feature = "trace")]
        if event.is_none() && core::mem::take(&mut self.log_idle) {
            trace!(
                "input idle direct={} us={}",
                self.direct.len(),
                clock.now().saturating_sub(now)
            );
        }
        let (point, signal) = event?;
        self.last_motion = Some(now);
        if report.signal != signal {
            trace!("input signal={signal:?}");
            report.signal = signal;
        }
        report.pressed = point.down;
        Some(point)
    }

    fn sample(&mut self, clock: &Clock) -> Option<(Point, Signal)> {
        let n = self.devices.len();
        for attempt in 0..n {
            let i = (self.round_robin + attempt) % n;
            if !self.cursor.can_sample(i) {
                continue;
            }
            let d = self.devices[i];
            if let Some(point) = d.sample(&mut self.cursor, i) {
                self.round_robin = (i + 1) % n;
                let signal = match d {
                    Device::Mouse(_) => Signal::Mouse,
                    Device::Tablet(_) => Signal::Touch,
                };
                return Some((point, signal));
            }
        }
        let m = self.direct.len();
        for attempt in 0..m {
            let i = (self.receiver + attempt) % m;
            if !self.cursor.can_sample(n + i) || !self.direct[i].ready(clock.now()) {
                continue;
            }
            self.receiver = (i + 1) % m;
            return match self.direct[i].sample(clock, &mut self.cursor, n + i) {
                Ok(out) => out.map(|p| (p, Signal::Usb(self.direct[i].interface))),
                Err(()) => {
                    self.direct.remove(i);
                    self.lost = true;
                    None
                }
            };
        }
        None
    }

    pub(super) fn wait(&self, now: u64, delay: Option<u64>) {
        // Some AMI firmware publishes a pointer without WaitForInput. Poll
        // while active, relaxing when idle. Never wait on a removable USB
        // device's event after its protocol has gone out of scope.
        let budget = if self.devices.is_empty() && self.direct.is_empty() {
            120_000
        } else if self
            .last_motion
            .is_some_and(|t| now.saturating_sub(t) < 500_000)
        {
            8_000
        } else {
            28_000
        };
        let us = delay.unwrap_or(budget).min(budget);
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
        // SAFETY: borrowed until wait returns, removed before timer closure.
        let timer = unsafe { timer.unsafe_clone() };
        let result = if let Some(keyboard) = system::with_stdin(|kbd| kbd.wait_for_key_event()) {
            boot::wait_for_event(&mut [keyboard, timer])
        } else {
            boot::wait_for_event(&mut [timer])
        };
        if result.is_err() {
            boot::stall(Duration::from_micros(us.min(12_000)));
        }
    }
}

fn describe(handle: Handle) -> Option<Interface> {
    // SAFETY: only cached public descriptors are read. The short-lived
    // borrow ends before connecting any firmware driver.
    let mut usb = unsafe { borrow::<UsbIo>(handle) }?;
    let io = usb.get_mut()?;
    let descriptor = io.interface_descriptor().ok()?;
    identity(io, descriptor)
}

fn identity(
    io: &mut UsbIo,
    descriptor: uefi_raw::protocol::usb::InterfaceDescriptor,
) -> Option<Interface> {
    let device = io.device_descriptor().ok()?;
    Some(Interface {
        vendor: device.id_vendor,
        product: device.id_product,
        number: descriptor.interface_number,
        kind: [
            descriptor.interface_class,
            descriptor.interface_subclass,
            descriptor.interface_protocol,
        ],
    })
}

impl Drop for Input {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.take() {
            let _ = boot::close_event(timer);
        }
    }
}
