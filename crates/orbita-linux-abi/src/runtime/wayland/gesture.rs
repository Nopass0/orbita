//! Track one button gesture until explicitly consumed. All positions are total
//! wl_shm capture ordinals. No coordinates, event payloads or identifiers.
use super::{Local, pointer::Input};
use crate::runtime::unix::receipt::{Receipt, State};
use alloc::rc::{Rc, Weak};
use core::fmt;
#[cfg(feature = "input-profile")]
use crate::time::Instant;

#[cfg(feature = "input-profile")]
#[derive(Default)]
struct Timing {
    release: Option<Instant>,
    commit: Option<Instant>,
    accepted: Option<Instant>,
}

#[cfg(feature = "input-profile")]
struct Sample {
    at_press: u64,
    at_release: u64,
    first_commit: u64,
    accepted_commit: u64,
    read_ns: u64,
    commit_ns: u64,
    accepted_ns: u64,
}

// A clock interval after stream consumption includes any background animation.
// Even a snapshot of the same surface is not proof of application intent.
#[cfg(feature = "input-profile")]
impl fmt::Display for Sample {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "at_press={} at_release={} first_commit={} accepted_commit={}",
            self.at_press, self.at_release, self.first_commit, self.accepted_commit)?;
        write!(f, " release_read_ns={} release_commit_ns={} release_accepted_ns={} possible_animation=1",
            self.read_ns, self.commit_ns, self.accepted_ns)
    }
}

struct Event {
    at: u64,
    delivery: Receipt,
}

pub(super) struct Gesture {
    extent: Weak<(u32, u32)>,
    press: Event,
    release: Option<Event>,
    interrupted: bool,
    #[cfg(feature = "input-profile")]
    timing: Timing,
    first_commit: u64,
    accepted_commit: u64,
}

#[derive(Default)]
pub(super) struct Trace(Option<Gesture>);

impl Trace {
    #[cfg(feature = "input-profile")]
    pub(super) fn response(&self) -> Option<impl fmt::Display> {
        let g = self.0.as_ref()?;
        let event = g.release.as_ref()?;
        let release = g.timing.release?;
        let read = event.delivery.read_at()?;
        let commit = g.timing.commit?;
        let accepted = g.timing.accepted?;
        if g.press.delivery.state() != State::Drained || event.delivery.state() != State::Drained
            || g.press.at > event.at || event.at >= g.first_commit
            || g.first_commit > g.accepted_commit
            || release >= read || read > commit || commit > accepted
        {
            return None;
        }
        let elapsed = |t: Instant| u64::try_from(t.saturating_duration_since(release).as_nanos()).ok();
        Some(Sample {
            at_press: g.press.at,
            at_release: event.at,
            first_commit: g.first_commit,
            accepted_commit: g.accepted_commit,
            read_ns: elapsed(read)?,
            commit_ns: elapsed(commit)?,
            accepted_ns: elapsed(accepted)?,
        })
    }

    // Re-arm only after a complete, same-surface result. The ordinary
    // first-response diagnostic never calls this and keeps its old sample.
    #[cfg(feature = "input-profile")]
    pub(super) fn consume(&mut self, report: impl FnOnce(&dyn fmt::Display)) {
        {
            let Some(sample) = self.response() else { return };
            report(&sample);
        }
        if let Some(event) = self.0.take().and_then(|gesture| gesture.release) {
            event.delivery.finish_read();
        }
    }

    #[cfg(any(test, feature = "syscall-tail"))]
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
                #[cfg(feature = "input-profile")]
                { g.timing.release = None; }
                return;
            }
            let Some(press) = event() else { return };
            self.0 = Some(Gesture {
                extent: Rc::downgrade(owner),
                press,
                release: None,
                interrupted: false,
                #[cfg(feature = "input-profile")]
                timing: Timing::default(),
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
                // The release has been enqueued. Its bytes have not yet been
                // flushed to the guest. Combined clicks cannot start a timer.
                #[cfg(feature = "input-profile")]
                if input == Input::Release && let Some(release) = &g.release
                    && release.delivery.watch_read()
                {
                    g.timing.release = Some(Instant::now());
                }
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
            #[cfg(feature = "input-profile")]
            if g.timing.release.is_some() {
                g.timing.commit = Some(Instant::now());
            }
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
            #[cfg(feature = "input-profile")]
            if g.timing.commit.is_some() {
                g.timing.accepted = Some(Instant::now());
            }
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
