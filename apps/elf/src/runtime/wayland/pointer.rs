//! Deliver only completed clicks from the active SDK frame view. Object
//! numbers are local to each connection and may be recycled. Keep the
//! identity of the mapped surface extent that produced the presented frame.
use super::{Client, Display, Object, Request, Result, Word, event};
use std::{collections::BTreeMap, rc::Rc};

pub(super) struct Pointer {
    version: u32,
    focus: Option<Rc<(u32, u32)>>,
}

impl Pointer {
    pub fn new(version: u32) -> Self {
        Self {
            version,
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
        if !self.interactive || u32::from(x) >= owner.0 || u32::from(y) >= owner.1 {
            return Ok(false);
        }
        let ms = self.start.elapsed().as_millis() as u32;
        for client in &mut self.clients {
            if let Some(id) = client.surface_id(owner) {
                return client.click(id, owner, u32::from(x) << 8, u32::from(y) << 8, ms);
            }
        }
        Ok(false)
    }
}

impl Client {
    fn surface_id(&self, target: &Rc<(u32, u32)>) -> Option<u32> {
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

    fn click(
        &mut self,
        surface: u32,
        owner: &Rc<(u32, u32)>,
        x: u32,
        y: u32,
        ms: u32,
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
        let down = self.next_serial();
        let up = self.next_serial();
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
            for (serial, state) in [(down, 1), (up, 0)] {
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
