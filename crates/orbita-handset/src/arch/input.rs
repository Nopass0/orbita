//! Consume complete evdev reports. A press and release in one VirtIO queue
//! drain must still reach separate shell frames.
use super::bus::{Memory, Port};
use orbita_handset::panel::{Axis, MotionBatch, scan};
use orbita_ui::{Desktop, FrameInput, MouseButtons, Vec2, input::set1::KeyDecoder};
use virtio_drivers::device::input::{InputEvent, VirtIOInput};

pub struct Input {
    dev: VirtIOInput<Memory, Port>,
    axes: Option<(Axis, Axis)>,
    point: Vec2,
    buttons: u8,
    keyboard: KeyDecoder,
    report: [InputEvent; 32],
    used: usize,
    overrun: bool,
}

impl Input {
    pub fn new(port: Port) -> virtio_drivers::Result<Self> {
        let mut dev = VirtIOInput::new(port)?;
        let mut axis = |n| dev.abs_info(n).ok().and_then(|a| Axis::new(a.min, a.max));
        let axes = axis(0).zip(axis(1));
        log!(
            "virtio-input {} abs={}",
            dev.name()
                .unwrap_or_default()
                .trim_end_matches(char::from(0)),
            axes.is_some()
        );
        Ok(Self {
            dev,
            axes,
            point: Vec2::new(0., 0.),
            buttons: 0,
            keyboard: KeyDecoder::new(),
            report: [InputEvent::default(); 32],
            used: 0,
            overrun: false,
        })
    }

    pub fn poll(&mut self, desktop: &mut Desktop, frame: &mut FrameInput) -> bool {
        let _ = self.dev.ack_interrupt();
        let mut motion = MotionBatch::default();
        for _ in 0..64 {
            let Some(e) = self.dev.pop_pending_event() else {
                break;
            };
            if e.event_type == 0 && e.code == 0 {
                if self.overrun {
                    self.used = 0;
                    self.overrun = false;
                    if self.axes.is_some() {
                        self.buttons = 0;
                        frame.buttons = MouseButtons(0);
                    } else {
                        self.keyboard = KeyDecoder::new();
                        frame.mods = Default::default();
                    }
                    return true;
                }
                if self.used == 0 {
                    continue;
                }
                let previous = (self.point, self.buttons, frame.wheel);
                self.commit(desktop, frame);
                self.used = 0;
                let edge =
                    self.axes.is_none() || self.buttons != previous.1 || frame.wheel != previous.2;
                if motion.present(self.point != previous.0, edge) {
                    return true;
                }
                continue;
            }
            if self.used == self.report.len() || (e.event_type == 0 && e.code == 3) {
                self.overrun = true;
            } else {
                self.report[self.used] = e;
                self.used += 1;
                // Leave this report intact (including the button) until
                // its next SYN. No pop or push back on the VirtIO queue.
                if motion.defer_button(self.buttons != 0, e.event_type, e.code) {
                    return true;
                }
            }
        }
        motion.pending()
    }

    fn commit(&mut self, desktop: &mut Desktop, frame: &mut FrameInput) {
        let scale = frame.scale;
        for e in &self.report[..self.used] {
            if let Some((x, y)) = self.axes {
                match (e.event_type, e.code) {
                    (3, 0) => self.point.x = x.pixel(e.value, frame.width) / scale,
                    (3, 1) => self.point.y = y.pixel(e.value, frame.height) / scale,
                    (2, 8) => frame.wheel.y -= (e.value as i32).clamp(-16, 16) as f32 * 42.,
                    (1, 0x110 | 0x111 | 0x112 | 0x14a) => {
                        let bit = match e.code {
                            0x111 => MouseButtons::RIGHT,
                            0x112 => MouseButtons::MIDDLE,
                            _ => MouseButtons::LEFT,
                        };
                        if e.value == 0 {
                            self.buttons &= !bit;
                        } else {
                            self.buttons |= bit;
                        }
                    }
                    _ => {}
                }
            } else if e.event_type == 1
                && e.value <= 2
                && let Some((prefix, code)) = scan(e.code, e.value > 0)
            {
                for &byte in &[0xe0, code][usize::from(!prefix)..] {
                    self.keyboard.feed(
                        byte,
                        &mut frame.keys,
                        &mut frame.text,
                        &mut desktop.settings.keyboard_layout,
                        &mut desktop.session_keyboard_layout,
                        desktop.settings.layout_shortcut,
                    );
                }
                frame.mods = self.keyboard.mods.logical();
            }
        }
        if self.axes.is_some() {
            frame.buttons = MouseButtons(self.buttons);
            frame.mouse = Some(self.point);
        }
    }
}
