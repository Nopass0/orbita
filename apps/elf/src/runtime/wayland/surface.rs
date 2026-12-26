//! A visible top-level is configured before it can attach a pixel buffer.
//! Only surfaces with an acknowledged xdg-shell role publish frames.
use super::{Buffer, Client, Frame, Object, Pixels, Request, Result, Word, event};
use std::rc::Rc;

#[derive(Default)]
pub(super) struct Surface {
    pub shell: Option<u32>,
    top: Option<u32>,
    decoration: Option<u32>,
    pending: Option<(u32, Rc<Buffer>)>,
    callbacks: Vec<u32>,
    configure: Option<u32>,
    ready: bool,
    entered: bool,
    detach: bool,
    // Object IDs can be reused after delete_id, including by a second
    // connection. A fresh reference identifies each mapped extent.
    pub owner: Option<Rc<(u32, u32)>>,
}

impl Client {
    pub(super) fn surface(
        &mut self,
        r: &mut Request<'_>,
        s: &mut Surface,
        cx: &mut Pixels<'_>,
        frame: &mut Option<Frame>,
        ms: u32,
    ) -> Result<bool> {
        let opcode = r.opcode;
        match opcode {
            0 => {
                if s.shell.is_some() {
                    return Err("shell role still alive");
                }
                for id in s.callbacks.drain(..) {
                    self.objects.remove(&id);
                    event(&mut self.output, 1, 1, &[Word(id)])?;
                }
                return Ok(false);
            }
            1 => {
                let buffer = r.word()?;
                let _offset = (r.word()?, r.word()?);
                s.detach = buffer == 0;
                s.pending = if buffer == 0 {
                    None
                } else {
                    let Some(Object::Buffer(handle)) = self.objects.get(&buffer) else {
                        return Err("unknown surface buffer");
                    };
                    Some((buffer, Rc::clone(handle)))
                };
            }
            2 | 9 => {
                // Whole-frame presentation also covers partial damage.
                let _damage = [r.word()?, r.word()?, r.word()?, r.word()?];
            }
            3 => {
                let id = r.word()?;
                self.create(id, Object::Callback)?;
                s.callbacks.push(id);
            }
            4 | 5 => {
                let region = r.word()?;
                if region != 0 && !matches!(self.objects.get(&region), Some(Object::Region)) {
                    return Err("unknown surface region");
                }
            }
            6 => {
                // A commit has no arguments. Validate the entire message
                // before a request can publish a frame or release a buffer.
                r.done()?;
                if std::mem::take(&mut s.detach) {
                    s.owner = None;
                    s.configure = None;
                    s.ready = false;
                    s.entered = false;
                    for id in s.callbacks.drain(..) {
                        self.callback(id, ms)?;
                    }
                    return Ok(true);
                }
                if let (Some(shell), Some(top)) = (s.shell, s.top)
                    && !s.ready
                    && s.configure.is_none()
                {
                    let serial = self.next_serial();
                    s.configure = Some(serial);
                    if let Some(decoration) = s.decoration {
                        // SERVER_SIDE precedes the corresponding xdg_surface.configure.
                        event(&mut self.output, decoration, 0, &[Word(2)])?;
                    }
                    event(&mut self.output, top, 0, &[Word(960), Word(600), Word(0)])?;
                    event(&mut self.output, shell, 0, &[Word(serial)])?;
                }
                if let Some((id, handle)) = s.pending.take() {
                    if s.top.is_some() {
                        if !s.ready {
                            return Err("buffer attached before initial configure");
                        }
                        let mut image = handle.sample(cx)?;
                        let extent = (image.width, image.height);
                        if s.owner.as_deref() != Some(&extent) {
                            s.owner = Some(Rc::new(extent));
                        }
                        image.owner = s.owner.clone();
                        if !s.entered {
                            if let Some((output, _)) = self
                                .objects
                                .iter()
                                .find(|(_, o)| matches!(o, Object::Output))
                            {
                                event(&mut self.output, r.id, 0, &[Word(*output)])?;
                            }
                            s.entered = true;
                        }
                        *frame = Some(image);
                    }
                    // An ID may already refer to a replacement buffer. Release
                    // only the still-live object that was actually attached.
                    if matches!(self.objects.get(&id), Some(Object::Buffer(b)) if Rc::ptr_eq(&handle, b))
                    {
                        event(&mut self.output, id, 0, &[])?;
                    }
                }
                for id in s.callbacks.drain(..) {
                    self.callback(id, ms)?;
                }
            }
            7 if r.word()? == 0 => {}
            8 if r.word()? == 1 => {}
            _ => return Err("unsupported surface request"),
        }
        Ok(true)
    }

    fn base(&mut self, id: u32) -> Result<&mut Surface> {
        match self.objects.get_mut(&id) {
            Some(Object::Surface(surface)) => Ok(surface),
            _ => Err("missing base surface"),
        }
    }

    pub(super) fn shell_surface(&mut self, r: &mut Request<'_>, base: u32) -> Result<bool> {
        let s = self.base(base)?;
        let opcode = r.opcode;
        match opcode {
            0 if s.top.is_none() => {
                s.shell = None;
                return Ok(false);
            }
            1 if s.top.is_none() => {
                let id = r.word()?;
                s.top = Some(id);
                self.create(id, Object::Toplevel(base))?;
            }
            3 => {
                let _origin = (r.word()?, r.word()?);
                let size = (r.word()? as i32, r.word()? as i32);
                if size.0 < 1 || size.1 < 1 {
                    return Err("invalid window geometry");
                }
            }
            4 if s.configure == Some(r.word()?) => {
                s.configure = None;
                s.ready = true;
            }
            _ => return Err("unsupported xdg_surface request or stale serial"),
        }
        Ok(true)
    }

    pub(super) fn add_decoration(&mut self, id: u32, top: u32) -> Result<()> {
        let Some(&Object::Toplevel(base)) = self.objects.get(&top) else {
            return Err("decoration needs a top-level");
        };
        let s = self.base(base)?;
        if s.top != Some(top)
            || s.decoration.is_some()
            || s.pending.is_some()
            || s.ready
            || s.configure.is_some()
        {
            return Err("duplicate or late top-level decoration");
        }
        s.decoration = Some(id);
        self.create(id, Object::Decoration(base))
    }

    pub(super) fn decoration(&mut self, r: &mut Request<'_>, base: u32) -> Result<bool> {
        let s = self.base(base)?;
        if s.decoration != Some(r.id) {
            return Err("stale decoration");
        }
        let opcode = r.opcode;
        match opcode {
            0 => {
                s.decoration = None;
                return Ok(false);
            }
            // A requested mode is a preference. This compositor owns the
            // desktop title bar, so all preferences resolve to SERVER_SIDE.
            1 if matches!(r.word()?, 1 | 2) => {}
            2 => {}
            _ => return Err("invalid decoration mode"),
        }
        Ok(true)
    }

    pub(super) fn toplevel(&mut self, r: &mut Request<'_>, base: u32) -> Result<bool> {
        match r.opcode {
            0 => {
                let s = self.base(base)?;
                if s.decoration.is_some() {
                    return Err("top-level decoration still alive");
                }
                s.top = None;
                s.owner = None;
                s.ready = false;
                s.configure = None;
                s.entered = false;
                return Ok(false);
            }
            1 => {
                let parent = r.word()?;
                if parent != 0 && !matches!(self.objects.get(&parent), Some(Object::Toplevel(_))) {
                    return Err("unknown parent window");
                }
            }
            2 | 3 => {
                r.string()?;
            } // untrusted titles are never shell commands or paths
            7 | 8 => {
                let (w, h) = (r.word()? as i32, r.word()? as i32);
                if w < 0 || h < 0 {
                    return Err("invalid toplevel size");
                }
            }
            9 | 10 | 12 | 13 => {} // advisory placement requests
            11 => {
                let output = r.word()?;
                if output != 0 && !matches!(self.objects.get(&output), Some(Object::Output)) {
                    return Err("unknown fullscreen output");
                }
            }
            _ => return Err("unsupported xdg_toplevel request"),
        }
        Ok(true)
    }
}
