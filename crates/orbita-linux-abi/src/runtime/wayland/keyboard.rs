//! Private wl_keyboard v4. One read-only keymap is shared by the process
//! family. Each bind receives an independent file position and flags.
//! Press and release travel together since desktop repeat is authoritative.
use super::{Client, Display, Machine, Object, Passed, Result, Word, event, keymap};
use crate::{prelude::*, runtime::locks::Lease};
use alloc::rc::{Rc, Weak};
use orbita_abi::window::CanvasInput;

#[cfg(feature = "source-key-proof")]
pub(super) mod proof;

#[derive(Clone)]
pub(super) struct Map {
    lease: Rc<Lease>,
    size: u32,
    // Per connection, independent of keyboard objects. A late bind must
    // enter the live displayed surface before the next input or repaint.
    presented: Weak<(u32, u32)>,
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
        display.keymap = Some(Map { lease, size, presented: Weak::new() });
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
        let owner = map.presented.upgrade();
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
        if let Some(owner) = owner
            && let Some(surface) = self.surface_id(&owner)
        {
            self.focus_keys(Some((surface, &owner)))?;
        }
        Ok(())
    }

    pub(super) fn replace_key_extent(
        &mut self, old: &Rc<(u32, u32)>, new: Option<&Rc<(u32, u32)>>,
    ) {
        if let Some(map) = &mut self.keymap
            && map.presented.as_ptr() == Rc::as_ptr(old)
        {
            map.presented = new.map_or_else(Weak::new, Rc::downgrade);
            #[cfg(feature = "source-origin")]
            if let Some(link) = &mut self.selection {
                link.resize(new);
            }
        }
    }

    /// The focus is tied to the current wl_surface object, not just its ID
    /// or its size. A later client that reuses the same ID gets no input.
    fn focus_keys(&mut self, target: Option<(u32, &Rc<(u32, u32)>)>) -> Result<()> {
        if let Some(map) = &mut self.keymap {
            map.presented = target.map_or_else(Weak::new, |(_, owner)| Rc::downgrade(owner));
        }
        #[cfg(feature = "source-origin")]
        if let Some(link) = &mut self.selection {
            link.focus(target.map(|(_, owner)| owner));
        }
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
                Self::modifiers(&mut self.output, &mut self.serial, id, 0)?;
            }
            if let Some(Object::Keyboard(keys)) = self.objects.get_mut(&id) {
                keys.focus = target.map(|(_, owner)| owner.clone());
            }
        }
        Ok(())
    }

    fn modifiers(output: &mut Vec<u8>, serial: &mut u32, id: u32, mask: u32) -> Result<()> {
        let serial = Self::advance_serial(serial);
        event(
            output,
            id,
            4,
            &[Word(serial), Word(mask), Word(0), Word(0), Word(0)],
        )
    }

    fn stroke(
        output: &mut Vec<u8>,
        serial: &mut u32,
        id: u32,
        ms: u32,
        code: u32,
        mask: u32,
    ) -> Result<()> {
        // The two wl_keyboard.key events have four words each. A modified
        // stroke also has two five-word modifiers events including reset.
        let bytes = 2 * (8 + 4 * 4) + if mask == 0 { 0 } else { 2 * (8 + 5 * 4) };
        if output.len() > super::MAX_STREAM - bytes {
            return Err("Wayland reply limit");
        }
        output.try_reserve(bytes).map_err(|_| "Wayland reply limit")?;
        if mask != 0 {
            Self::modifiers(output, serial, id, mask)?;
        }
        for state in [1, 0] {
            let next = Self::advance_serial(serial);
            event(output, id, 3, &[Word(next), Word(ms), Word(code), Word(state)])?;
        }
        if mask != 0 {
            Self::modifiers(output, serial, id, 0)?;
        }
        Ok(())
    }

    fn key(&mut self, owner: &Rc<(u32, u32)>, ms: u32, code: u32, mask: u32) -> Result<bool> {
        // Walk the live bindings once. No temporary receiver list. Until
        // all strokes fit, neither their serials nor any prefix may escape.
        let start = self.output.len();
        let mut serial = self.serial;
        for (&id, object) in &self.objects {
            if let Object::Keyboard(keys) = object
                && keys.focus.as_ref().is_some_and(|o| Rc::ptr_eq(o, owner))
                && let Err(problem) = Self::stroke(&mut self.output, &mut serial, id, ms, code, mask)
            {
                self.output.truncate(start);
                return Err(problem);
            }
        }
        #[cfg(feature = "source-origin")]
        if self.serial != serial && let Some(link) = &mut self.selection {
            link.input(self.serial.wrapping_add(1).max(1), serial);
        }
        self.serial = serial;
        Ok(self.output.len() > start)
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
                let token = client.key_owner(owner);
                let target = client.surface_id(&token).map(|id| (id, &token));
                client.focus_keys(target)?;
            }
        }
        Ok(())
    }

    pub(super) fn keyboard(&mut self, owner: &Rc<(u32, u32)>, input: CanvasInput) -> Result<bool> {
        #[cfg(feature = "source-key-proof")]
        self.frame.keys.begin(owner);
        if !self.interactive || self.keymap.is_none() {
            return Ok(false);
        }
        let Some((code, mask)) = keymap::stroke(input) else {
            return Ok(false);
        };
        let ms = self.start.elapsed().as_millis() as u32;
        let Some(index) = self.clients.iter().position(|c| c.surface_id(owner).is_some()) else {
            return Ok(false);
        };
        let token = self.clients[index].key_owner(owner);
        let current = self.clients[index].keymap.as_ref()
            .is_some_and(|m| m.presented.as_ptr() == Rc::as_ptr(&token));
        // If focus stays unchanged, successful dispatch below already
        // requires a binding focused on this exact owner.
        #[cfg(feature = "source-key-proof")]
        let focused = current || self.clients[index].objects.values().any(|obj| {
            matches!(obj, Object::Keyboard(k) if k.focus.as_ref().is_some_and(|o| Rc::ptr_eq(o, &token)))
        });
        if !current {
            self.focus_keys(owner)?;
        }
        let client = &mut self.clients[index];
        let sent = client.key(&token, ms, code, mask)?;
        #[cfg(feature = "source-key-proof")]
        if sent {
            self.frame.keys.sent(owner, focused, &client.socket, client.output.len());
        }
        Ok(sent)
    }
}
