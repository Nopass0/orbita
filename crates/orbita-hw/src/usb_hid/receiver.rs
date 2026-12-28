//! One independent input state per interrupt IN pipe. A combined receiver
//! may interleave numbered pointer, button and keyboard reports in any order.
use super::{
    BootKeyboard, ReportUpdate, Transitions,
    mouse::{Motion, MouseReports, PenSample},
};

/// A validated input from one function of the receiver.
pub enum Report {
    /// Key transitions, including explicit releases and rollover.
    Keyboard(ReportUpdate),
    /// Relative motion plus the latest state of all pointer buttons.
    Pointer(Motion),
    /// Absolute position, proximity and pen-specific buttons.
    Pen(PenSample),
}

/// Independent button and keyboard state for a single interrupt endpoint.
#[derive(Default)]
pub struct Receiver {
    buttons: u8,
    pen_buttons: u8,
    pen_pressure: Option<u16>,
    keyboard: BootKeyboard,
}

impl Receiver {
    /// Dispatch by validated layout. An unknown or malformed ID leaves both
    /// functions unchanged. Interleaved keyboard data cannot move the mouse.
    pub fn decode(&mut self, layout: &MouseReports, data: &[u8]) -> Option<Report> {
        if let Some(payload) = layout.keyboard_payload(data) {
            return self.keyboard(payload);
        }
        if let Some(sample) = layout.pen_sample(data) {
            self.pen_buttons = sample.buttons;
            // Keep the last measured force between reports. A malformed
            // pressure field during contact must not widen a thin stroke.
            self.pen_pressure = if sample.buttons & 1 != 0 {
                sample.pressure.or(self.pen_pressure)
            } else {
                None
            };
            return Some(Report::Pen(sample));
        }
        Some(self.motion(layout.decode(data, self.buttons)?))
    }

    /// Apply a verified boot keyboard payload from this endpoint.
    pub fn keyboard(&mut self, data: &[u8]) -> Option<Report> {
        self.keyboard.update(data).ok().map(Report::Keyboard)
    }

    /// Apply a verified relative motion report, including Boot Protocol.
    pub fn motion(&mut self, motion: Motion) -> Report {
        self.buttons = motion.buttons;
        Report::Pointer(motion)
    }

    /// Buttons still held on this pipe when other reports or no data arrive.
    pub const fn buttons(&self) -> u8 {
        self.buttons | self.pen_buttons
    }

    /// Last measured force for a held pen tip. Never attribute the pen's
    /// pressure to a simultaneously held mouse on this same receiver.
    pub const fn pen_pressure(&self) -> Option<u16> {
        if self.buttons & 1 == 0 {
            self.pen_pressure
        } else {
            None
        }
    }

    /// Release all held keys and buttons on disconnect or endpoint failure.
    /// A second call before further input yields an empty transition set.
    pub fn reset(&mut self) -> Transitions {
        self.buttons = 0;
        self.pen_buttons = 0;
        self.pen_pressure = None;
        self.keyboard.reset()
    }
}
