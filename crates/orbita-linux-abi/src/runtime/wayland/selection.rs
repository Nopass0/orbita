//! Private wl_data_device_manager v2. A live, focused connection receives
//! offers. The compositor forwards a guest pipe writer, never its contents.
//! No desktop clipboard or host file is reachable through this interface.
use super::{Client, MAX_OBJECTS, MAX_RIGHTS, Object, Passed, Request, Result, Text, Word, event};
use crate::prelude::*;
use alloc::collections::VecDeque;
use alloc::rc::{Rc, Weak};
use core::cell::RefCell;

type Source = RefCell<Producer>;
pub(super) type Shared = Rc<RefCell<Hub>>;

#[derive(Default)]
pub(super) struct Hub {
    selected: Option<Weak<Source>>,
    dirty: bool,
}

// Closing the producer connection also revokes the offer. A pending request
// cannot keep a producer, client or selection alive on its own.
pub(super) fn changed(hub: &Shared) -> bool {
    let mut state = hub.borrow_mut();
    if state
        .selected
        .as_ref()
        .is_some_and(|p| p.strong_count() == 0)
    {
        state.selected = None;
        state.dirty = true;
    }
    core::mem::take(&mut state.dirty)
}

pub(super) struct Link {
    hub: Shared,
    focus: Weak<(u32, u32)>,
    epoch: u64,
    input: Option<(u32, u32)>,
}

impl Link {
    pub(super) fn new(hub: Shared) -> Self {
        Self {
            hub,
            focus: Weak::new(),
            epoch: 0,
            input: None,
        }
    }

    pub(super) fn pending(&self) -> bool {
        self.hub.borrow().dirty
    }

    pub(super) fn focus(&mut self, target: Option<&Rc<(u32, u32)>>) {
        let next = target.map_or_else(Weak::new, Rc::downgrade);
        if !self.focus.ptr_eq(&next) {
            self.focus = next;
            self.epoch = self.epoch.wrapping_add(1);
            self.input = None;
            self.hub.borrow_mut().dirty = true;
        }
    }

    pub(super) fn resize(&mut self, target: Option<&Rc<(u32, u32)>>) {
        if let Some(next) = target {
            self.focus = Rc::downgrade(next);
        } else {
            self.focus(None);
        }
    }

    // Only the most recent complete keyboard stroke or pointer action on
    // this connection can set selection. A callback serial grants nothing.
    pub(super) fn input(&mut self, first: u32, last: u32) {
        if self.focus.strong_count() != 0 {
            self.input = Some((first, last));
        }
    }
}

#[derive(Default)]
pub(super) struct Producer {
    types: Vec<String>,
    used: bool,
    cancelled: bool,
    writes: VecDeque<(usize, Passed)>,
}

impl Producer {
    fn cancel(&mut self) {
        self.used = true;
        self.cancelled = true;
        self.writes.clear();
    }
}

pub(super) struct Grant {
    source: Weak<Source>,
    epoch: u64,
}

pub(super) struct Device {
    version: u32,
    seat: u32,
    grant: Option<Rc<Grant>>,
}

pub(super) enum Data {
    Manager(u32),
    Device(Device),
    Source(Rc<Source>),
    Offer(Weak<Grant>),
}

impl Data {
    pub(super) fn name(&self) -> &'static str {
        match self {
            Self::Manager(_) => "wl_data_device_manager",
            Self::Device(_) => "wl_data_device",
            Self::Source(_) => "wl_data_source",
            Self::Offer(_) => "wl_data_offer",
        }
    }
}

impl Client {
    fn selection_focus(&self) -> bool {
        self.selection
            .as_ref()
            .and_then(|s| s.focus.upgrade())
            .is_some_and(|owner| self.surface_id(&owner).is_some())
    }

    pub(super) fn selection_events(&mut self) -> Result<()> {
        let Some(link) = &self.selection else {
            return Ok(());
        };
        let current = if self.selection_focus() {
            link.hub.borrow().selected.as_ref().and_then(Weak::upgrade)
        } else {
            None
        };
        let mut offers = Vec::new();
        for (&id, object) in &mut self.objects {
            match object {
                Object::Data(Data::Source(source)) => {
                    let mut p = source.borrow_mut();
                    if core::mem::take(&mut p.cancelled) {
                        event(&mut self.output, id, 2, &[])?;
                    }
                    while !p.writes.is_empty() {
                        if self.outgoing.len() >= MAX_RIGHTS {
                            link.hub.borrow_mut().dirty = true;
                            break;
                        }
                        let Some((index, writer)) = p.writes.pop_front() else {
                            break;
                        };
                        self.outgoing.push_back((self.output.len(), writer));
                        event(&mut self.output, id, 1, &[Text(&p.types[index])])?;
                    }
                }
                Object::Data(Data::Device(device)) => {
                    if let Some(source) = &current {
                        if device.grant.as_ref().is_some_and(|g| {
                            g.epoch == link.epoch && g.source.as_ptr() == Rc::as_ptr(source)
                        }) {
                            continue;
                        }
                        let grant = Rc::new(Grant {
                            source: Rc::downgrade(source),
                            epoch: link.epoch,
                        });
                        offers.push((id, Rc::downgrade(&grant)));
                        device.grant = Some(grant);
                    } else if device.grant.take().is_some() {
                        event(&mut self.output, id, 5, &[Word(0)])?;
                    }
                }
                _ => {}
            }
        }
        if let Some(source) = current {
            let p = source.borrow();
            for (id, grant) in offers {
                if self.objects.len() >= MAX_OBJECTS - 1 {
                    return Err("too many selection offers");
                }
                let offer = (0xff00_0000..=u32::MAX)
                    .find(|n| *n != self.current && !self.objects.contains_key(n))
                    .ok_or("no selection offer ID")?;
                self.objects.insert(offer, Object::Data(Data::Offer(grant)));
                event(&mut self.output, id, 0, &[Word(offer)])?;
                for mime in &p.types {
                    event(&mut self.output, offer, 0, &[Text(mime)])?;
                }
                event(&mut self.output, id, 5, &[Word(offer)])?;
            }
        }
        Ok(())
    }
}

mod request;
