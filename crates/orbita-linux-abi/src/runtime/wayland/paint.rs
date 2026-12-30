//! The first top-level may need time to draw after draining configure.
//! Keep this hint with its sending client. Neither a numeric ID nor a
//! second connection can move the hint to a different top-level.
use super::{Client, HUP, Object};
use crate::runtime::unix::receipt::{Receipt, State};

// Preserve the dedicated controls and paired-CPU experiments if Cargo
// unifies their features with this one.
pub(super) const ENABLED: bool = !cfg!(any(
    feature = "parallel-quantum",
    feature = "baseline-rotation",
    feature = "baseline-batch",
    feature = "batch-turn",
    feature = "extended-batch",
    feature = "repeat-profile",
));

pub(super) struct Paint {
    base: u32,
    through: Receipt,
    remaining: u8,
}

impl Client {
    // Called once per display, while the complete configure is still in
    // the sender's ordered output. The reader may drain it in pieces.
    pub(super) fn first_configure(&mut self, base: u32) {
        if ENABLED && self.interactive {
            self.paint = self.socket.receipt(self.output.len()).map(|through| Paint {
                base,
                through,
                remaining: 16,
            });
        }
    }

    pub(super) fn end_paint(&mut self, base: u32) {
        if self.paint.as_ref().is_some_and(|hint| hint.base == base) {
            self.paint = None;
        }
    }

    pub(super) fn take_paint_turn(&mut self) -> bool {
        let Some(hint) = &mut self.paint else {
            return false;
        };
        if self.socket.ready() & HUP != 0
            || !matches!(self.objects.get(&hint.base), Some(Object::Surface(s))
                if s.top.is_some() && s.owner.is_none() && (s.ready || s.configure.is_some()))
        {
            self.paint = None;
            return false;
        }
        if hint.through.state() != State::Drained {
            return false;
        }
        hint.remaining -= 1;
        if hint.remaining == 0 {
            self.paint = None;
        }
        true
    }
}
