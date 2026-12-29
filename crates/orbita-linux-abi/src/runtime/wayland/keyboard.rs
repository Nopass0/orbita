//! Private wl_keyboard v4. One read-only keymap is shared by the process
//! family. Each bind receives an independent file position and flags.
//! Press and release travel together since desktop repeat is authoritative.
use super::{Client, Display, Machine, Object, Passed, Result, Word, event, keymap};
use crate::{prelude::*, runtime::locks::Lease};
use alloc::rc::Rc;
use orbita_abi::window::CanvasInput;

#[derive(Clone)]
pub(super) struct Map {
    lease: Rc<Lease>,
    size: u32,
}

pub(super) struct Keyboard {
    pub version: u32,
    pub focus: Option<Rc<(u32, u32)>>,
}

impl Machine<'_> {
    /// Install before the client enters ring 3. No pathname in the guest
    /// can replace the anonymous map or open it for writing.
    pub(super) fn enable_display_keyboard(&mut self) -> Result<()> {
        let display = self.display.as_mut().ok_or("no display")?;
        if display.keymap.is_some() || !display.clients.is_empty() {
            return Err("display keyboard already configured");
        }
        let bytes = keymap::build();
        let size = bytes.len() as u32;
        let (key, lease) = self.locks.anonymous();
        self.fs.modes.insert(key.clone(), 0o400);
        self.fs.files.insert(key, Rc::new(bytes.into()));
        display.keymap = Some(Map { lease, size });
        Ok(())
    }
}

impl Client {
    pub(super) fn get_keyboard(&mut self, version: u32, id: u32) -> Result<()> {
        let map = self.keymap.as_ref().ok_or("no keyboard")?;
        if self.outgoing.len() >= super::MAX_RIGHTS {
            return Err("too many keymap requests");
        }
        let size = map.size;
        let file = Passed::keymap(map.lease.clone());
        self.create(
            id,
            Object::Keyboard(Keyboard {
                version,
                focus: None,
            }),
        )?;
        self.outgoing.push_back((self.output.len(), file));
        event(&mut self.output, id, 0, &[Word(1), Word(size)])?;
        // Disable client repeat. The shell repeats keys at the system rate.
        if version >= 4 {
            event(&mut self.output, id, 5, &[Word(0), Word(0)])?;
        }
        Ok(())
    }

    /// The focus is tied to the current wl_surface object, not just its ID
    /// or its size. A later client that reuses the same ID gets no input.
    fn focus_keys(&mut self, target: Option<(u32, &Rc<(u32, u32)>)>) -> Result<()> {
        let mut changes = Vec::new();
        for (&id, object) in &self.objects {
            if let Object::Keyboard(keys) = object {
                let old = keys.focus.as_ref();
                if let (Some(a), Some((_, b))) = (old, target) {
                    if Rc::ptr_eq(a, b) {
                        continue;
                    }
                } else if old.is_none() && target.is_none() {
                    continue;
                }
                changes.push((id, old.and_then(|owner| self.surface_id(owner))));
            }
        }
        for (id, leave) in changes {
            if let Some(old) = leave {
                let serial = self.next_serial();
                event(&mut self.output, id, 2, &[Word(serial), Word(old)])?;
            }
            if let Some((new, _)) = target {
                // All presses are paired, so no key remains held at enter.
                let serial = self.next_serial();
                event(&mut self.output, id, 1, &[Word(serial), Word(new), Word(0)])?;
                self.modifiers(id, 0)?;
            }
            if let Some(Object::Keyboard(keys)) = self.objects.get_mut(&id) {
                keys.focus = target.map(|(_, owner)| owner.clone());
            }
        }
        Ok(())
    }

    fn modifiers(&mut self, id: u32, mask: u32) -> Result<()> {
        let serial = self.next_serial();
        event(
            &mut self.output,
            id,
            4,
            &[Word(serial), Word(mask), Word(0), Word(0), Word(0)],
        )
    }

    fn key(&mut self, owner: &Rc<(u32, u32)>, ms: u32, code: u32, mask: u32) -> Result<bool> {
        let ids: Vec<_> = self
            .objects
            .iter()
            .filter_map(|(&id, object)| {
                if let Object::Keyboard(keys) = object
                    && keys.focus.as_ref().is_some_and(|o| Rc::ptr_eq(o, owner))
                {
                    Some(id)
                } else {
                    None
                }
            })
            .collect();
        for &id in &ids {
            if mask != 0 {
                self.modifiers(id, mask)?;
            }
            for state in [1, 0] {
                let serial = self.next_serial();
                event(
                    &mut self.output,
                    id,
                    3,
                    &[Word(serial), Word(ms), Word(code), Word(state)],
                )?;
            }
            if mask != 0 {
                self.modifiers(id, 0)?;
            }
        }
        Ok(!ids.is_empty())
    }
}

impl Display {
    /// Query the same owner and keyboard preconditions as keyboard() without
    /// changing focus, allocating events or exposing a client or object ID.
    #[cfg(feature = "source-key-proof")]
    pub(super) fn keyboard_target(&self, owner: &Rc<(u32, u32)>) -> (bool, bool) {
        let Some(client) = self.clients.iter().find(|c| c.surface_id(owner).is_some()) else {
            return (false, false);
        };
        let receiver = self.interactive && self.keymap.is_some()
            && client.objects.values().any(|obj| matches!(obj, Object::Keyboard(_)));
        (true, receiver)
    }

    pub(super) fn focus_keys(&mut self, owner: &Rc<(u32, u32)>) -> Result<()> {
        if self.interactive && self.keymap.is_some() {
            for client in &mut self.clients {
                let target = client.surface_id(owner).map(|id| (id, owner));
                client.focus_keys(target)?;
            }
        }
        Ok(())
    }

    pub(super) fn keyboard(&mut self, owner: &Rc<(u32, u32)>, input: CanvasInput) -> Result<bool> {
        if !self.interactive || self.keymap.is_none() {
            return Ok(false);
        }
        let Some((code, mask)) = keymap::stroke(input) else {
            return Ok(false);
        };
        let ms = self.start.elapsed().as_millis() as u32;
        for client in &mut self.clients {
            if let Some(id) = client.surface_id(owner) {
                client.focus_keys(Some((id, owner)))?;
                return client.key(owner, ms, code, mask);
            }
        }
        Ok(false)
    }
}
