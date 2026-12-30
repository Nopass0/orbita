//! Hand one eligible interactive snapshot to the desktop before resuming
//! user code. This hint never sends an event or changes callback timing.
use super::{Queue, Rc};
use crate::runtime::{
    unix::{
        Local,
        receipt::{Receipt, State},
    },
    wayland::pointer::Input,
};
use alloc::rc::Weak;

type Extent = (u32, u32);

enum Button {
    Pressed(Weak<Extent>),
    Released(Weak<Extent>, Receipt),
}

#[derive(Default)]
pub(in super::super) struct Turn {
    presented: bool,
    button: Option<Button>,
    ready: bool,
}

impl Turn {
    // An unrelated or rejected button event breaks the old sequence.
    // Pointer motion, including motion during a grab, does not.
    pub(in super::super) fn begin(&mut self, edge: Input, owner: &Rc<Extent>) -> bool {
        if edge == Input::Move {
            return false;
        }
        self.ready = false;
        match self.button.take() {
            Some(Button::Pressed(old)) => {
                edge == Input::Release && old.upgrade().is_some_and(|p| Rc::ptr_eq(&p, owner))
            }
            _ => matches!(edge, Input::Press | Input::Click),
        }
    }

    pub(in super::super) fn sent(
        &mut self,
        edge: Input,
        owner: &Rc<Extent>,
        stream: &Local,
        buffered: usize,
    ) {
        self.button = match edge {
            Input::Press => Some(Button::Pressed(Rc::downgrade(owner))),
            Input::Release | Input::Click => stream
                .receipt(buffered)
                .map(|r| Button::Released(Rc::downgrade(owner), r)),
            Input::Move => None,
        };
    }

    // Test at commit, never at dequeue. Reading a previously queued
    // release later cannot turn an earlier animation frame into a match.
    pub(in super::super) fn committed(&mut self, owner: Option<&Rc<Extent>>) {
        self.ready = matches!(&self.button, Some(Button::Released(old, receipt))
            if owner.zip(old.upgrade()).is_some_and(|(p, q)| Rc::ptr_eq(p, &q))
                && receipt.state() == State::Drained);
    }

    pub(super) fn taken(&mut self) {
        self.presented = true;
        if self.ready {
            self.button = None;
            self.ready = false;
        }
    }
}

impl Queue {
    pub(in super::super) fn ready_owner(&self) -> Option<&Rc<Extent>> {
        if self.turn.presented && !self.turn.ready {
            return None;
        }
        self.pending.as_ref()?.owner.as_ref()
    }
}
