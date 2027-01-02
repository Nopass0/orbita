//! Input from the focused SDK frame view. Object
//! numbers are local to each connection and may be recycled. Keep the
//! identity of the mapped surface extent that produced the presented frame.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{Client, Display, Object, Request, Result, Word, event};
use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use crate::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Input {
    Move,
    Press,
    Release,
    Click,
}

/// Only the client that received an implicit pointer grab on the currently
/// displayed surface may use this serial. A request consumes the grab.
pub(super) struct Grab {
    owner: Rc<(u32, u32)>,
    serial: u32,
    when: Instant,
}

pub(super) struct Pointer {
    version: u32,
    seat: u32,
    focus: Option<Rc<(u32, u32)>>,
}

impl Pointer {
    pub fn new(version: u32, seat: u32) -> Self {
        Self {
            version,
            seat,
            focus: None,
        }
    }

    pub fn request(
        &mut self,
        r: &mut Request<'_>,
        objects: &BTreeMap<u32, Object>,
    ) -> Result<bool> {
        match r.opcode {
            0 => {
                // Compositor draws the system cursor. Cursor buffers are
                // still released on commit without becoming a top-level.
                let _serial = r.word()?;
                let cursor = r.word()?;
                let _hotspot = [r.word()?, r.word()?];
                if cursor != 0
                    && !matches!(objects.get(&cursor), Some(Object::Surface(s)) if s.shell.is_none())
                {
                    return Err("invalid cursor surface");
                }
                Ok(true)
            }
            1 if self.version >= 3 => Ok(false),
            _ => Err("unsupported pointer request"),
        }
    }
}

impl Display {
    pub(super) fn click(&mut self, owner: &Rc<(u32, u32)>, x: u16, y: u16) -> Result<bool> {
        self.pointer(owner, x, y, Input::Click)
    }

    // The shell sends a coordinate-free transition after the last
    // release. Never clear keyboard focus or dismiss an xdg popup here.
    #[cfg(not(feature = "tools"))]
    pub(super) fn pointer_leave(&mut self, owner: &Rc<(u32, u32)>) -> Result<()> {
        if !self.interactive {
            return Ok(());
        }
        for client in &mut self.clients {
            let Some(root) = client.surface_id(owner) else {
                continue;
            };
            if client.grab.is_some() {
                return Ok(());
            }
            let serial = client.next_serial();
            for (&id, object) in &mut client.objects {
                let Object::Pointer(pointer) = object else {
                    continue;
                };
                let Some(target) = &pointer.focus else {
                    continue;
                };
                let surface = if Rc::ptr_eq(owner, target) {
                    root
                } else if let Some(layer) = client.popups.iter().find(|layer| {
                    Rc::ptr_eq(owner, &layer.root)
                        && layer.image.as_ref().and_then(|image| image.owner.as_ref())
                            .is_some_and(|token| Rc::ptr_eq(token, target))
                }) {
                    layer.base
                } else {
                    continue;
                };
                event(&mut client.output, id, 1, &[Word(serial), Word(surface)])?;
                if pointer.version >= 5 {
                    event(&mut client.output, id, 5, &[])?;
                }
                pointer.focus = None;
            }
            break;
        }
        Ok(())
    }

    pub(super) fn pointer(
        &mut self,
        owner: &Rc<(u32, u32)>,
        x: u16,
        y: u16,
        input: Input,
    ) -> Result<bool> {
        #[cfg(all(feature = "frame-turn", not(feature = "tools")))]
        let eligible = self.frame.turn.begin(input, owner);
        if matches!(input, Input::Release | Input::Press | Input::Click) {
            for client in &mut self.clients {
                client.grab = None;
            }
        }
        if !self.interactive || u32::from(x) >= owner.0 || u32::from(y) >= owner.1 {
            return Ok(false);
        }
        let ms = self.start.elapsed().as_millis() as u32;
        for client in &mut self.clients {
            if let Some(id) = client.surface_id(owner) {
                let Some((id, target, x, y)) =
                    client.popup_pointer(id, owner, x, y, input, &mut self.frame)?
                else {
                    return Ok(true);
                };
                let Some(Object::Surface(surface)) = client.objects.get(&id) else {
                    return Ok(false);
                };
                // wl_pointer uses surface-local coordinates. The SDK frame
                // excludes the transparent margins of an xdg client window.
                let [left, top] = surface.placement.origin;
                let sx = (u32::from(x) + left) << 8;
                let sy = (u32::from(y) + top) << 8;
                let accepted = client.pointer(id, &target, sx, sy, ms, input)?;
                #[cfg(all(feature = "frame-turn", not(feature = "tools")))]
                if accepted && eligible {
                    self.frame.turn.sent(input, owner, &client.socket, client.output.len());
                }
                #[cfg(all(any(feature = "syscall-tail", feature = "input-profile"), not(feature = "tools")))]
                if accepted && input != Input::Move && let Some(stats) = &self.frame.metrics {
                    self.frame.input.button(input, owner, &client.socket, client.output.len(), stats.commits);
                }
                return Ok(accepted);
            }
        }
        Ok(false)
    }
}

impl Client {
    fn discard_grab(&mut self, old: &Rc<(u32, u32)>) {
        if self
            .grab
            .as_ref()
            .is_some_and(|g| Rc::ptr_eq(old, &g.owner))
        {
            self.grab = None;
        }
    }

    /// A resize replaces the extent, not the wl_surface. Preserve focus
    /// without emitting an illegal second enter. Revoke stale press serials.
    pub(super) fn resize_focus(&mut self, old: &Rc<(u32, u32)>, new: &Rc<(u32, u32)>) {
        self.discard_grab(old);
        #[cfg(not(feature = "tools"))]
        self.replace_key_extent(old, Some(new));
        for object in self.objects.values_mut() {
            if let Object::Pointer(p) = object
                && p.focus.as_ref().is_some_and(|o| Rc::ptr_eq(old, o))
            {
                p.focus = Some(new.clone());
            }
            #[cfg(not(feature = "tools"))]
            if let Object::Keyboard(k) = object
                && k.focus.as_ref().is_some_and(|o| Rc::ptr_eq(old, o))
            {
                k.focus = Some(new.clone());
            }
        }
    }

    /// Unmapping an xdg_toplevel leaves a live wl_surface. Send leave while
    /// its ID still denotes this surface, before the client can reuse it.
    pub(super) fn unfocus(&mut self, id: u32, old: &Rc<(u32, u32)>) -> Result<()> {
        self.discard_grab(old);
        #[cfg(not(feature = "tools"))]
        self.replace_key_extent(old, None);
        let serial = self.next_serial();
        for (&pointer, object) in &mut self.objects {
            if let Object::Pointer(p) = object
                && p.focus.as_ref().is_some_and(|o| Rc::ptr_eq(old, o))
            {
                event(&mut self.output, pointer, 1, &[Word(serial), Word(id)])?;
                p.focus = None;
            }
            #[cfg(not(feature = "tools"))]
            if let Object::Keyboard(k) = object
                && k.focus.as_ref().is_some_and(|o| Rc::ptr_eq(old, o))
            {
                event(&mut self.output, pointer, 2, &[Word(serial), Word(id)])?;
                k.focus = None;
            }
        }
        Ok(())
    }

    pub(super) fn surface_id(&self, target: &Rc<(u32, u32)>) -> Option<u32> {
        self.objects.iter().find_map(|(&id, obj)| {
            if let Object::Surface(s) = obj
                && s.owner.as_ref().is_some_and(|o| Rc::ptr_eq(o, target))
            {
                Some(id)
            } else {
                None
            }
        })
    }

    pub(super) fn take_grab(&mut self, base: u32, seat: u32, serial: u32) -> Result<bool> {
        if !matches!(self.objects.get(&seat), Some(Object::Seat(_))) {
            return Err("unknown toplevel seat");
        }
        let Some(grab) = &self.grab else {
            return Ok(false);
        };
        if grab.serial != serial
            || self.surface_id(&grab.owner) != Some(base)
            || grab.when.elapsed().as_secs() >= 5
            || !self.objects.values().any(|object| {
                matches!(object, Object::Pointer(p)
                    if p.seat == seat && p.focus.as_ref().is_some_and(|o| Rc::ptr_eq(o, &grab.owner)))
            })
        {
            return Ok(false);
        }
        self.grab = None;
        Ok(true)
    }

    fn pointer(
        &mut self,
        surface: u32,
        owner: &Rc<(u32, u32)>,
        x: u32,
        y: u32,
        ms: u32,
        input: Input,
    ) -> Result<bool> {
        // A client may bind several seats/pointers. The global object and
        // send-queue limits also bound the number of pending input events.
        let pointers: Vec<_> = self
            .objects
            .iter()
            .filter_map(|(&id, obj)| {
                if let Object::Pointer(p) = obj {
                    Some((id, p.focus.clone()))
                } else {
                    None
                }
            })
            .collect();
        if pointers.is_empty() {
            return Ok(false);
        }
        let enter = self.next_serial();
        let button = self.next_serial();
        if input == Input::Press {
            self.grab = Some(Grab {
                owner: owner.clone(),
                serial: button,
                when: Instant::now(),
            });
        }
        let both = [(button, 1), (button.wrapping_add(1).max(1), 0)];
        let release = [(button, 0)];
        let buttons: &[(u32, u32)] = match input {
            Input::Move => &[],
            Input::Press => &both[..1],
            Input::Release => &release,
            Input::Click => {
                self.next_serial();
                &both
            }
        };
        for (id, previous) in pointers {
            if !previous.as_ref().is_some_and(|p| Rc::ptr_eq(p, owner)) {
                if let Some(old) = previous.and_then(|p| self.surface_id(&p)) {
                    event(&mut self.output, id, 1, &[Word(enter), Word(old)])?;
                }
                event(
                    &mut self.output,
                    id,
                    0,
                    &[Word(enter), Word(surface), Word(x), Word(y)],
                )?;
                if let Some(Object::Pointer(p)) = self.objects.get_mut(&id) {
                    p.focus = Some(owner.clone());
                }
            }
            event(&mut self.output, id, 2, &[Word(ms), Word(x), Word(y)])?;
            for &(serial, state) in buttons {
                event(
                    &mut self.output,
                    id,
                    3,
                    &[Word(serial), Word(ms), Word(0x110), Word(state)],
                )?;
            }
        }
        #[cfg(all(feature = "source-origin", not(feature = "tools")))]
        if !buttons.is_empty() && let Some(link) = &mut self.selection {
            link.input(button, self.serial);
        }
        Ok(true)
    }
}
