//! Observe the complete previous Wayland key packet only until the
//! next input. No symbols, modifiers, timestamps or object IDs are kept.
use crate::runtime::unix::{Local, receipt::{Receipt, State}};
use alloc::rc::{Rc, Weak};

struct Stroke {
    owner: Weak<(u32, u32)>,
    end: Receipt,
    focused: bool,
    committed: bool,
}

#[derive(Default)]
pub(in crate::runtime::wayland) struct Trace {
    count: u8,
    pending: Option<Stroke>,
    previous: Option<(u8, bool, bool)>,
}

impl Trace {
    pub(super) fn begin(&mut self, owner: &Rc<(u32, u32)>) {
        self.count = self.count.saturating_add(1);
        self.previous = None;
        let last = self.pending.take();
        if self.count > 128 {
            return;
        }
        if let Some(last) = last
            && last.owner.as_ptr() == Rc::as_ptr(owner)
        {
            let stage = match last.end.state() {
                State::Queued => 1,
                State::Sent => 2,
                State::Drained => 3,
            };
            self.previous = Some((stage, last.focused, last.committed));
        }
    }

    pub(super) fn sent(
        &mut self, owner: &Rc<(u32, u32)>, focused: bool, socket: &Local, buffered: usize,
    ) {
        if self.count > 128 {
            return;
        }
        self.pending = socket.receipt(buffered).map(|end| Stroke {
            owner: Rc::downgrade(owner), end, focused, committed: false,
        });
    }

    pub(in crate::runtime::wayland) fn committed(&mut self, owner: Option<&Rc<(u32, u32)>>) {
        if let Some(key) = &mut self.pending
            && !key.committed
            && owner.is_some_and(|o| key.owner.as_ptr() == Rc::as_ptr(o))
            && key.end.state() == State::Drained
        {
            key.committed = true;
        }
    }

    // A location shortcut may be the only key sent. Observe its socket
    // boundary without another stroke and without consuming the receipt.
    pub(in crate::runtime::wayland) fn first_read(&self, shown: &Rc<(u32, u32)>) -> Option<bool> {
        let key = self.pending.as_ref()?;
        (self.count == 1 && key.owner.as_ptr() == Rc::as_ptr(shown)
            && key.end.state() == State::Drained).then_some(key.focused)
    }

    pub(in crate::runtime::wayland) fn report(&self, shown: &Rc<(u32, u32)>) -> (u8, bool, bool) {
        self.previous.filter(|_| self.pending.as_ref()
            .is_some_and(|k| k.owner.as_ptr() == Rc::as_ptr(shown))).unwrap_or_default()
    }
}
