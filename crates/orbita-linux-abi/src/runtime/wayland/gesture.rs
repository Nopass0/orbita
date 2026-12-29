//! Track only the first accepted button gesture. All positions are total
//! wl_shm capture ordinals. No coordinates, event payloads or identifiers.
use super::{Local, pointer::Input};
use crate::runtime::unix::receipt::{Receipt, State};
use alloc::rc::{Rc, Weak};
use core::fmt;

struct Event {
    at: u64,
    delivery: Receipt,
}

pub(super) struct Gesture {
    extent: Weak<(u32, u32)>,
    press: Event,
    release: Option<Event>,
    interrupted: bool,
    first_commit: u64,
    accepted_commit: u64,
}

#[derive(Default)]
pub(super) struct Trace(Option<Gesture>);

impl Trace {
    pub(super) fn report(&self) -> Option<&Gesture> {
        self.0.as_ref()
    }

    pub(super) fn button(
        &mut self,
        input: Input,
        owner: &Rc<(u32, u32)>,
        socket: &Local,
        buffered: usize,
        at: u64,
    ) {
        if input == Input::Move || at == 0 {
            return;
        }
        let event = || socket.receipt(buffered).map(|delivery| Event { at, delivery });
        if input != Input::Release {
            if let Some(g) = &mut self.0 {
                g.interrupted = true;
                return;
            }
            let Some(press) = event() else { return };
            self.0 = Some(Gesture {
                extent: Rc::downgrade(owner),
                press,
                release: None,
                interrupted: false,
                first_commit: 0,
                accepted_commit: 0,
            });
        }
        // For a combined Click, both states refer conservatively to the end
        // of the full batch, including all bound wl_pointer objects.
        if input != Input::Press && let Some(g) = &mut self.0 && !g.interrupted {
            g.interrupted = true;
            if g.same(owner) {
                g.release = event();
            }
        }
    }

    pub(super) fn committed(&mut self, owner: Option<&Rc<(u32, u32)>>, at: u64) {
        if let Some(g) = &mut self.0
            && g.first_commit == 0
            && owner.is_some_and(|o| g.same(o))
            && let Some(release) = &g.release
            && at > release.at
            && release.delivery.state() == State::Drained
        {
            g.first_commit = at;
        }
    }

    // Called only for the current live damage ticket returned by the
    // desktop. An older or rejected snapshot cannot supply this ordinal.
    pub(super) fn accepted(&mut self, owner: Option<&Rc<(u32, u32)>>, at: u64) {
        if let Some(g) = &mut self.0
            && g.first_commit != 0
            && g.accepted_commit == 0
            && at >= g.first_commit
            && owner.is_some_and(|o| g.same(o))
        {
            g.accepted_commit = at;
        }
    }
}

impl Gesture {
    fn same(&self, owner: &Rc<(u32, u32)>) -> bool {
        self.extent.upgrade().is_some_and(|o| Rc::ptr_eq(&o, owner))
    }
}

impl fmt::Display for Gesture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "press={:?} at_press={} release=", self.press.delivery.state(), self.press.at)?;
        if let Some(e) = &self.release {
            write!(f, "{:?} at_release={}", e.delivery.state(), e.at)?;
        } else {
            f.write_str("Missing at_release=0")?;
        }
        write!(f, " first_commit={} accepted_commit={}", self.first_commit, self.accepted_commit)
    }
}
