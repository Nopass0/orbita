//! Keep a complete, compositor-owned copy. At scale 1 with the normal
//! transform and zero attach offset, both damage requests refer to raw
//! buffer coordinates, before the xdg crop. Never forward a client hint
//! to the renderer or read the guest mapping after wl_buffer.release.
use super::{Buffer, Pixels, Queue, Result, Snapshot, WindowFrame};
use alloc::rc::Rc;
use core::ops::Range;

#[derive(Default)]
pub(in super::super) struct Damage {
    bounds: Option<[u32; 4]>,
    opcode: Option<u16>,
    invalid: bool,
    pub(in super::super) shifted: bool,
}

impl Damage {
    pub(in super::super) fn add(&mut self, opcode: u16, [x, y, w, h]: [u32; 4]) {
        if self.opcode.replace(opcode).is_some_and(|old| old != opcode)
            || [x, y, w, h].iter().any(|&v| v > i32::MAX as u32)
            || w == 0
            || h == 0
        {
            self.invalid = true;
            return;
        }
        // All operands are nonnegative signed protocol values. Their sums
        // fit in u32 even before checking them against the final buffer.
        let (r, b) = (x + w, y + h);
        self.bounds = Some(match self.bounds {
            None => [x, y, r, b],
            Some([l, t, right, bottom]) => [x.min(l), y.min(t), r.max(right), b.max(bottom)],
        });
    }

    pub(in super::super) fn requested(&self) -> bool {
        self.opcode.is_some()
    }

    fn span(&self, source: &Buffer) -> Option<Range<usize>> {
        let [l, t, r, b] = self.bounds?;
        if self.invalid || self.shifted || r > source.w || b > source.h {
            return None;
        }
        // A single contiguous read includes intervening row tails. This
        // keeps one mapping walk even for a tall region with padded rows.
        // Pool::buffer checked the last byte of the final row.
        let first = t * source.stride + l * 4;
        let end = (b - 1) * source.stride + r * 4;
        Some(first as usize..end as usize)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Layout {
    raw: [u32; 5],
    crop: Option<[u32; 4]>,
    shifted: bool,
}

#[derive(Default)]
pub(super) struct History {
    // A checked-out frame keeps this identity alive. make_mut then gives
    // a later commit its own identity, even with an identical layout.
    pub(super) issued: Option<Rc<Layout>>,
    accepted: Option<Rc<(u32, u32)>>,
    copied: u64,
    partial: u64,
}

impl Queue {
    pub(in super::super) fn invalidate_damage(&mut self) {
        self.history.issued = None;
        self.history.accepted = None;
    }

    pub(in super::super) fn commit_window(
        &mut self,
        source: &Buffer,
        cx: &mut Pixels<'_>,
        owner: Option<&Rc<(u32, u32)>>,
        crop: Option<[u32; 4]>,
        damage: Damage,
    ) -> Result<&mut Snapshot> {
        let layout = Layout {
            raw: [
                source.offset,
                source.w,
                source.h,
                source.stride,
                source.format,
            ],
            crop,
            shifted: damage.shifted,
        };
        // Damage is relative to the preceding surface contents, including
        // when Qt alternates between two different wl_buffer objects.
        // A superseded commit can contain changes absent from the next
        // damage region. In that case take the complete newest buffer.
        let previous = self.history.accepted.take();
        let same = previous
            .as_ref()
            .zip(owner)
            .is_some_and(|(a, b)| Rc::ptr_eq(a, b));
        let span = if same
            && self.pending.is_none()
            && self.history.issued.as_deref() == Some(&layout)
            && self.spare.len() == source.len as usize
        {
            damage.span(source)
        } else {
            None
        }
        .unwrap_or(0..source.len as usize);
        let copied = span.len() as u64;
        self.capture(source, cx, span)?;
        let ticket = self.history.issued.get_or_insert_with(|| Rc::new(layout));
        *Rc::make_mut(ticket) = layout;
        self.history.copied += copied;
        self.history.partial += u64::from(copied < u64::from(source.len));
        self.pending.as_mut().ok_or("missing Wayland snapshot")
    }

    pub(super) fn replay(&mut self) {
        let Some(owner) = self.repaint.as_ref() else { return };
        if self.pending.is_some() {
            self.repaint = None;
            return;
        }
        // A checked-out window still holds its backing storage. Keep the
        // redraw request until that exact frame is returned.
        let Some(accepted) = self.history.accepted.as_ref() else { return };
        let same = Rc::ptr_eq(accepted, owner);
        self.repaint = None;
        let Some(layout) = self.history.issued.as_ref().filter(|_| same) else { return };
        let [_, width, height, stride, format] = layout.raw;
        let mut snapshot = Snapshot {
            raw: core::mem::take(&mut self.spare),
            start: 0,
            peer: false,
            width,
            height,
            stride,
            format,
            owner: self.history.accepted.take(),
        };
        if let Some(crop) = layout.crop {
            // Validated when this exact layout and buffer were issued.
            if snapshot.viewport(crop).is_err() {
                return;
            }
        }
        self.pending = Some(snapshot);
    }

    pub(in super::super) fn recycle_window(&mut self, frame: WindowFrame) {
        let WindowFrame(mut snapshot, ticket, mut undo) = frame;
        if self.pending.is_none()
            && let Some((latest, returned)) = self.history.issued.as_ref().zip(ticket.as_ref())
            && Rc::ptr_eq(latest, returned)
        {
            #[cfg(any(feature = "syscall-tail", feature = "input-profile"))]
            if let Some(stats) = &self.metrics {
                self.input.accepted(snapshot.owner.as_ref(), stats.commits);
            }
            undo.restore(&mut snapshot);
            self.undo = undo;
            self.spare = snapshot.raw;
            self.history.accepted = snapshot.owner;
        }
    }

    pub(in super::super) fn copy_totals(&self) -> (u64, u64) {
        (self.history.copied, self.history.partial)
    }
}
