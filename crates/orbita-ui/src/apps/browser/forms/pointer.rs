//! One native press per tab. Send edges only, never a mouse move or an
//! idle poll. A click needs both the original hit and the native release.
use super::super::tabs::links::Gesture;
use super::{DefaultAction, Event, Forms, Tree, ancestor, draw, keyboard};
use crate::{
    input::{Key, MouseButtons, TouchPhase},
    ui::{Resp, Ui},
};
use alloc::vec::Vec;

#[derive(Default)]
pub(super) struct State {
    serial: u32,
    held: Option<Press>,
}

struct Press {
    scope: u64,
    serial: u32,
    key: u32,
    mask: u8,
    touch: bool,
    contact: Option<u64>,
    script: bool,
    count: u8,
    position: [i32; 2],
}

pub(in crate::apps::browser) fn available(tree: &Tree, key: u32) -> bool {
    let Some(mut index) = tree.index(key) else {
        return false;
    };
    while index != 0 {
        if keyboard::blocked(&tree.nodes[index]) {
            return false;
        }
        index = tree.selector_parent(index);
    }
    true
}

impl State {
    pub(super) fn pending(&self) -> bool {
        self.held.is_some()
    }

    pub(super) fn reconcile(&mut self, tree: &Tree) {
        if self.held.as_ref().is_some_and(|p| !available(tree, p.key)) {
            self.held = None;
        }
    }
}

impl Press {
    fn live(&self, ui: &Ui, scope: u64, script: bool, released: bool) -> bool {
        if self.scope != scope
            || self.script != script
            || ui.panning()
            || ui.popup.is_some()
            || ui.input.mouse.is_none()
            || ui.input.pressed(Key::Escape)
            || ui.input.buttons.0 != if released { 0 } else { self.mask }
        {
            return false;
        }
        if self.mask != MouseButtons::LEFT {
            return !ui.touch && ui.active.is_none();
        }
        if ui.active != Some(draw::id(scope, self.key)) {
            return false;
        }
        match (self.contact, ui.input.touches.as_slice()) {
            (None, []) => ui.touch == self.touch,
            (Some(id), [point]) if point.id == id => {
                if released {
                    point.phase == TouchPhase::End
                } else {
                    matches!(point.phase, TouchPhase::Move | TouchPhase::Stationary)
                }
            }
            _ => false,
        }
    }

    fn send(
        &self,
        queue: &mut Vec<Event>,
        ui: &Ui,
        key: u32,
        kind: &'static str,
        action: DefaultAction,
    ) {
        if !self.script && action == DefaultAction::None {
            return;
        }
        let button = match self.mask {
            MouseButtons::MIDDLE => 1,
            MouseButtons::RIGHT => 2,
            _ => 0,
        };
        let buttons = if kind == "pointerdown" { self.mask } else { 0 };
        let mods = ui.input.mods;
        queue.push(Event {
            kind,
            target: key,
            position: self.position,
            pointer: Some((
                self.serial,
                self.touch,
                button,
                buttons,
                mods.ctrl,
                mods.shift,
                mods.alt,
                mods.logo,
                self.count,
            )),
            action,
            ..Default::default()
        });
    }
}

impl Forms {
    pub(in crate::apps::browser) fn discard_pointer(&mut self) {
        self.pointer.held = None;
        self.events.retain(|e| e.pointer.is_none());
    }

    pub(super) fn cancel_pointer(&mut self, ui: &Ui) {
        if let Some(press) = self.pointer.held.take() {
            press.send(
                &mut self.events,
                ui,
                press.key,
                "pointercancel",
                DefaultAction::None,
            );
        }
    }

    pub(super) fn pointer_input(
        &mut self,
        ui: &Ui,
        scope: u64,
        tree: &Tree,
        hit: Option<(usize, Resp)>,
        position: [i32; 2],
        script: bool,
    ) {
        if let Some(mut press) = self.pointer.held.take() {
            let released = ui.button_released(press.mask);
            if !press.live(ui, scope, script, released) || released && hit.is_none() {
                press.send(
                    &mut self.events,
                    ui,
                    press.key,
                    "pointercancel",
                    DefaultAction::None,
                );
                return;
            }
            if !released {
                self.pointer.held = Some(press);
                return;
            }
            let Some((index, response)) = hit else { return };
            let key = tree.nodes[index].key;
            press.position = position;
            press.send(&mut self.events, ui, key, "pointerup", DefaultAction::None);
            let primary = press.mask == MouseButtons::LEFT;
            if key != press.key || primary && !response.clicked || !available(tree, key) {
                return;
            }
            let link = ancestor(tree, index, "a").is_some_and(|i| tree.nodes[i].has("href"));
            let mods = ui.input.mods;
            let action = if primary && link && (mods.ctrl || mods.shift) {
                DefaultAction::Link(
                    key,
                    match (mods.ctrl, mods.shift) {
                        (true, true) => Gesture::ControlShift,
                        (true, false) => Gesture::Control,
                        _ => Gesture::Shift,
                    },
                )
            } else if primary {
                DefaultAction::Click(key)
            } else if link && press.mask == MouseButtons::MIDDLE {
                DefaultAction::Link(
                    key,
                    if mods.shift {
                        Gesture::MiddleShift
                    } else {
                        Gesture::Middle
                    },
                )
            } else {
                DefaultAction::None
            };
            press.send(
                &mut self.events,
                ui,
                key,
                if primary { "click" } else { "auxclick" },
                action,
            );
            if primary && press.count == 2 {
                press.send(&mut self.events, ui, key, "dblclick", DefaultAction::None);
            }
            return;
        }
        let Some((index, response)) = hit else { return };
        let mask = ui.input.buttons.0;
        let key = tree.nodes[index].key;
        if ui.popup.is_some() || ui.panning() || !ui.button_pressed(mask) || !available(tree, key) {
            return;
        }
        match mask {
            MouseButtons::LEFT if response.pressed => {}
            MouseButtons::MIDDLE | MouseButtons::RIGHT if !ui.touch && ui.active.is_none() => {}
            _ => return,
        }
        let contact = match ui.input.touches.as_slice() {
            [] => None,
            [point] if mask == MouseButtons::LEFT && point.phase == TouchPhase::Start => {
                Some(point.id)
            }
            _ => return,
        };
        self.pointer.serial = self.pointer.serial.wrapping_add(1).max(1);
        let press = Press {
            serial: self.pointer.serial,
            scope,
            key,
            mask,
            position,
            script,
            contact,
            touch: ui.touch || contact.is_some(),
            count: if response.double_clicked { 2 } else { 1 },
        };
        press.send(
            &mut self.events,
            ui,
            key,
            "pointerdown",
            DefaultAction::None,
        );
        self.pointer.held = Some(press);
    }
}
