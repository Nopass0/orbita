//! Input from the focused SDK frame view. Object
//! numbers are local to each connection and may be recycled. Keep the
//! identity of the mapped surface extent that produced the presented frame.
use super::{Client, Display, Object, Request, Result, Word, event};
use std::{collections::BTreeMap, rc::Rc, time::Instant};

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

    pub(super) fn pointer(
        &mut self,
        owner: &Rc<(u32, u32)>,
        x: u16,
        y: u16,
        input: Input,
    ) -> Result<bool> {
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
                return client.pointer(id, owner, u32::from(x) << 8, u32::from(y) << 8, ms, input);
            }
        }
        Ok(false)
    }
}

impl Client {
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
        Ok(true)
    }
}
