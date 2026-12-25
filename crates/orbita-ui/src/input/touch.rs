//! Per-frame contact snapshots from a touchscreen. A platform without
//! multi-touch support sends an empty list and keeps its pointer path.
use super::{FrameInput, MouseButtons, Vec2};

/// Maximum number of simultaneous contacts the shell accepts in a frame.
pub const MAX_TOUCHES: usize = 10;

/// Lifetime of a single contact. Start, End and Cancel last one frame.
/// Motionless fingers are still present in every intervening snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchPhase {
    /// First sample after the finger touched the sensor.
    Start,
    /// A continuing contact whose coordinates changed.
    Move,
    /// A continuing contact at the same coordinates.
    Stationary,
    /// Last sample of an intentional release. A tap can commit here.
    End,
    /// Hardware reset, focus loss, interrupted gesture or invalid report.
    /// Never infer a release action from a cancellation.
    Cancel,
}

/// One finger on a touchscreen. The host applies orientation first and
/// reports logical pixels in the same coordinate space as FrameInput::mouse.
/// The first finger also drives the existing pointer and LEFT button until
/// it ends. Remaining fingers must not synthesize a fresh pointer press.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    /// Stable device/contact identifier. Unique within each snapshot.
    pub id: u64,
    /// Last known position in logical pixels, including on release.
    pub position: Vec2,
    /// Lifetime information for this frame.
    pub phase: TouchPhase,
}

impl Touch {
    /// Whether the contact currently rests on the screen.
    pub const fn active(self) -> bool {
        matches!(
            self.phase,
            TouchPhase::Start | TouchPhase::Move | TouchPhase::Stationary
        )
    }
}

impl FrameInput {
    /// Fingers still touching the screen, excluding release/cancel samples.
    pub fn active_touches(&self) -> impl Iterator<Item = Touch> + '_ {
        self.touches.iter().copied().filter(|t| t.active())
    }

    /// Cancel a pending touch transaction, retaining terminal IDs for the
    /// consumer. This also stops the primary finger's emulated pointer.
    pub fn cancel_touches(&mut self) {
        if !self.touches.is_empty() {
            self.touches.truncate(MAX_TOUCHES);
            for contact in &mut self.touches {
                contact.phase = TouchPhase::Cancel;
            }
            self.buttons.0 &= !MouseButtons::LEFT;
        }
    }

    /// Bad or incomplete snapshots are never equivalent to a successful
    /// finger-up. No second device can steal an in-progress contact ID.
    pub(crate) fn touches_interrupted(&self, previous: &Self) -> bool {
        if self.touches.len() > MAX_TOUCHES {
            return true;
        }
        for (i, t) in self.touches.iter().enumerate() {
            if t.phase == TouchPhase::Cancel
                || !t.position.x.is_finite()
                || !t.position.y.is_finite()
                || self.touches[..i].iter().any(|seen| seen.id == t.id)
            {
                return true;
            }
        }
        previous
            .active_touches()
            .any(|old| !self.touches.iter().any(|new| new.id == old.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn touch(id: u64, phase: TouchPhase) -> Touch {
        Touch {
            id,
            phase,
            position: Vec2::new(82., 64.),
        }
    }

    #[test]
    fn snapshots_keep_stationary_contacts_and_reject_malformed_or_missing_ends() {
        use TouchPhase::*;
        let mut old = FrameInput {
            touches: vec![touch(8, Start), touch(5, Move)],
            ..Default::default()
        };
        let mut new = FrameInput {
            touches: vec![touch(5, Stationary), touch(8, End)],
            ..Default::default()
        };
        assert!(!new.touches_interrupted(&old));
        assert_eq!(new.active_touches().next().unwrap().id, 5);
        assert_eq!(new.active_touches().count(), 1);
        new.touches.pop();
        assert!(new.touches_interrupted(&old));
        old.touches.clear();
        new.touches.push(touch(5, Start));
        assert!(new.touches_interrupted(&old));
        new.touches[1] = touch(12, Start);
        new.touches[1].position.x = f32::NAN;
        assert!(new.touches_interrupted(&old));
        new.touches = (0..=MAX_TOUCHES as u64).map(|id| touch(id, Move)).collect();
        assert!(new.touches_interrupted(&old));
        new.buttons = MouseButtons(MouseButtons::LEFT | MouseButtons::RIGHT);
        new.cancel_touches();
        assert_eq!(new.active_touches().count(), 0);
        assert_eq!(new.touches.len(), MAX_TOUCHES);
        assert_eq!(new.buttons.0, MouseButtons::RIGHT);
    }

    #[test]
    fn cancellation_is_not_a_mouse_click_or_resumed_touch() {
        use crate::ui::Ui;
        let mut ui = Ui::new();
        let mut frame = FrameInput {
            width: 320,
            height: 640,
            scale: 1.,
            mouse: Some(Vec2::new(82., 64.)),
            ..Default::default()
        };
        ui.begin(&frame);
        let area = ui.screen();
        ui.layer(1, area);
        ui.end();
        frame.touches.push(touch(5, TouchPhase::Start));
        frame.buttons = MouseButtons(MouseButtons::LEFT);
        ui.begin(&frame);
        ui.layer(1, area);
        assert!(ui.interact(22, area).pressed);
        ui.end();
        frame.cancel_touches();
        ui.begin(&frame);
        ui.layer(1, area);
        assert!(!ui.interact(22, area).clicked);
        assert!(ui.active.is_none());
        assert!(!ui.left_released());
        ui.end();
    }
}
