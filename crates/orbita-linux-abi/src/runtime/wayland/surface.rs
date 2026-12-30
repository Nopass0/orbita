//! A visible top-level is configured before it can attach a pixel buffer.
//! Only surfaces with an acknowledged xdg-shell role publish frames.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{Buffer, Client, Object, Pixels, Queue, Request, Result, Word, event};
use orbita_abi::window::WindowAction;
use alloc::rc::Rc;

#[derive(Default)]
pub(super) struct Surface {
    pub shell: Option<u32>,
    pub(super) top: Option<u32>,
    pub(super) popup: Option<u32>,
    pub(super) placement: super::geometry::Placement,
    decoration: Option<u32>,
    pending: Option<(u32, Rc<Buffer>)>,
    #[cfg(not(feature = "tools"))]
    damage: super::shm::Damage,
    callbacks: Vec<u32>,
    pub(super) configure: Option<u32>,
    pub(super) ready: bool,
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
        frame: &mut Queue,
        ms: u32,
    ) -> Result<bool> {
        let opcode = r.opcode;
        match opcode {
            0 => {
                if s.shell.is_some() {
                    return Err("shell role still alive");
                }
                #[cfg(not(feature = "tools"))]
                self.cancel_frames(r.id)?;
                for id in s.callbacks.drain(..) {
                    self.objects.remove(&id);
                    event(&mut self.output, 1, 1, &[Word(id)])?;
                }
                return Ok(false);
            }
            1 => {
                let buffer = r.word()?;
                let _offset = (r.word()?, r.word()?);
                #[cfg(not(feature = "tools"))]
                {
                    s.damage.shifted |= _offset != (0, 0);
                }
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
                let _damage = [r.word()?, r.word()?, r.word()?, r.word()?];
                #[cfg(not(feature = "tools"))]
                s.damage.add(opcode, _damage);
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
                s.placement.apply()?;
                #[cfg(not(feature = "tools"))]
                let damage = core::mem::take(&mut s.damage);
                #[cfg(not(feature = "tools"))]
                if s.top.is_some() && s.pending.is_none() && damage.requested() {
                    // This damage belongs to the current commit alone.
                    // A later attach cannot reconstruct it from its own hint.
                    frame.invalidate_damage();
                }
                if core::mem::take(&mut s.detach) {
                    self.dismiss_children(r.id, frame)?;
                    if s.popup.is_some() {
                        self.hide_popup(r.id, frame);
                    }
                    #[cfg(all(feature = "initial-paint", not(feature = "tools")))]
                    self.end_paint(r.id);
                    if let Some(old) = s.owner.take() {
                        self.unfocus(r.id, &old)?;
                        self.surface_outputs(r.id, false)?;
                    }
                    s.placement = Default::default();
                    s.configure = None;
                    s.ready = false;
                    #[cfg(not(feature = "tools"))]
                    self.finish_frames(Some(r.id), ms)?;
                    for id in s.callbacks.drain(..) {
                        self.callback(id, ms)?;
                    }
                    return Ok(true);
                }
                if s.popup.is_some() && !s.ready && s.configure.is_none() {
                    self.configure_popup(r.id, s)?;
                }
                if let (Some(shell), Some(top)) = (s.shell, s.top)
                    && !s.ready
                    && s.configure.is_none()
                {
                    let serial = self.next_serial();
                    s.configure = Some(serial);
                    if let Some(decoration) = s.decoration {
                        // A negotiated frame takes precedence over the client hint.
                        let mode = if self.client_frame { 1 } else { 2 };
                        event(&mut self.output, decoration, 0, &[Word(mode)])?;
                    }
                    let [w, h] = s.placement.initial(self.client_frame);
                    // State 4 is XDG_TOPLEVEL_STATE_ACTIVATED. An interactive
                    // private desktop has a seat even with server decorations.
                    // This is a presentation hint only; keyboard events remain
                    // bound to the actual owner of the presented buffer.
                    let active = self.client_frame;
                    #[cfg(not(feature = "tools"))]
                    let active = active || (self.interactive && self.keymap.is_some());
                    if active {
                        event(&mut self.output, top, 0, &[Word(w), Word(h), Word(4), Word(4)])?;
                    } else {
                        event(&mut self.output, top, 0, &[Word(w), Word(h), Word(0)])?;
                    }
                    event(&mut self.output, shell, 0, &[Word(serial)])?;
                    if let Some(stats) = &mut frame.metrics {
                        #[cfg(all(feature = "initial-paint", not(feature = "tools")))]
                        if !stats.initial_configure && stats.commits == 0 {
                            self.first_configure(r.id);
                        }
                        stats.initial_configure = true;
                    }
                }
                if let Some((id, handle)) = s.pending.take() {
                    if s.popup.is_some() {
                        self.commit_popup(r.id, s, &handle, cx, frame)?;
                    } else if s.top.is_some() {
                        if !s.ready {
                            return Err("buffer attached before initial configure");
                        }
                        let (w, h) = handle.dimensions();
                        let crop = if self.client_frame {
                            s.placement.viewport(w, h)
                        } else {
                            None
                        };
                        #[cfg(not(feature = "tools"))]
                        if self.client_frame && crop.is_none() && s.placement.has_explicit_geometry() {
                            // An invalid crop also falls back to the full buffer.
                            frame.invalidate_damage();
                        }
                        #[cfg(not(feature = "tools"))]
                        let image =
                            frame.commit_window(&handle, cx, s.owner.as_ref(), crop, damage)?;
                        #[cfg(feature = "tools")]
                        let image = frame.commit(&handle, cx)?;
                        if let Some(bounds) = crop {
                            image.viewport(bounds)?;
                        }
                        let entering = s.owner.is_none();
                        let extent = (image.width, image.height);
                        let resized = s.owner.as_deref() != Some(&extent);
                        if resized {
                            let owner = Rc::new(extent);
                            if let Some(old) = s.owner.replace(owner.clone()) {
                                self.resize_focus(&old, &owner);
                            }
                        }
                        image.owner = s.owner.clone();
                        #[cfg(all(feature = "source-key-proof", not(feature = "tools")))]
                        frame.keys.committed(s.owner.as_ref());
                        #[cfg(all(feature = "initial-paint", not(feature = "tools")))]
                        self.end_paint(r.id);
                        #[cfg(all(feature = "frame-turn", not(feature = "tools")))]
                        frame.turn.committed(s.owner.as_ref());
                        #[cfg(all(any(feature = "syscall-tail", feature = "input-profile"), not(feature = "tools")))]
                        if let Some(stats) = &frame.metrics {
                            frame.input.committed(s.owner.as_ref(), stats.commits);
                        }
                        if entering {
                            self.surface_outputs(r.id, true)?;
                        } else if resized {
                            self.dismiss_children(r.id, frame)?;
                        }
                    }
                    // An ID may already refer to a replacement buffer. Release
                    // only the still-live object that was actually attached.
                    if matches!(self.objects.get(&id), Some(Object::Buffer(b)) if Rc::ptr_eq(&handle, b))
                    {
                        event(&mut self.output, id, 0, &[])?;
                    }
                }
                // Snapshot and release are already complete, including on
                // the first frame. Pace only requests from mapped windows.
                #[cfg(not(feature = "tools"))]
                if self.interactive && s.owner.is_some() {
                    self.refresh.commit(r.id, &mut s.callbacks);
                    return Ok(true);
                }
                for id in s.callbacks.drain(..) {
                    self.callback(id, ms)?;
                }
            }
            // Partial snapshots rely on this exact 1:1 mapping. Other
            // transforms and scales remain unsupported by the compositor.
            7 if r.word()? == 0 => {}
            8 if r.word()? == 1 => {}
            _ => return Err("unsupported surface request"),
        }
        Ok(true)
    }

    pub(super) fn base(&mut self, id: u32) -> Result<&mut Surface> {
        match self.objects.get_mut(&id) {
            Some(Object::Surface(surface)) => Ok(surface),
            _ => Err("missing base surface"),
        }
    }

    pub(super) fn shell_surface(&mut self, r: &mut Request<'_>, base: u32) -> Result<bool> {
        let s = self.base(base)?;
        let opcode = r.opcode;
        match opcode {
            0 if s.top.is_none() && s.popup.is_none() => {
                s.shell = None;
                return Ok(false);
            }
            1 if s.top.is_none() && s.popup.is_none() => {
                let id = r.word()?;
                s.top = Some(id);
                self.create(id, Object::Toplevel(base))?;
            }
            2 if s.top.is_none() && s.popup.is_none() && s.pending.is_none() => {
                self.make_popup(r, base)?;
            }
            3 => {
                let origin = [r.word()?, r.word()?];
                let size = (r.word()? as i32, r.word()? as i32);
                if size.0 < 1 || size.1 < 1 {
                    return Err("invalid window geometry");
                }
                s.placement.content(origin, size.0 as u32, size.1 as u32);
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
            // A requested mode is a preference. The shell decides whether
            // a private client frame was successfully negotiated.
            1 if matches!(r.word()?, 1 | 2) => {}
            2 => {}
            _ => return Err("invalid decoration mode"),
        }
        Ok(true)
    }

    pub(super) fn toplevel(
        &mut self, r: &mut Request<'_>, base: u32, frame: &mut Queue,
    ) -> Result<bool> {
        match r.opcode {
            0 => {
                let s = self.base(base)?;
                if s.decoration.is_some() {
                    return Err("top-level decoration still alive");
                }
                s.top = None;
                s.placement = Default::default();
                let old = s.owner.take();
                s.ready = false;
                s.configure = None;
                #[cfg(all(feature = "initial-paint", not(feature = "tools")))]
                self.end_paint(base);
                self.dismiss_children(base, frame)?;
                if let Some(old) = old {
                    self.unfocus(base, &old)?;
                    self.surface_outputs(base, false)?;
                }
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
            4..=6 => {
                let (seat, serial) = (r.word()?, r.word()?);
                let command = match r.opcode {
                    4 => {
                        // show_window_menu is advisory. No application command
                        // or absolute screen coordinate crosses this boundary.
                        let _position = (r.word()?, r.word()?);
                        None
                    }
                    5 => Some(WindowAction::Move),
                    _ => match r.word()? {
                        0 => None,
                        edge @ (1 | 2 | 4 | 5 | 6 | 8 | 9 | 10) => {
                            Some(WindowAction::Resize(edge as u8))
                        }
                        _ => return Err("invalid toplevel resize edge"),
                    },
                };
                r.done()?;
                if self.take_grab(base, seat, serial)?
                    && let Some(action) = command
                {
                    self.action(base, action)?;
                }
            }
            7 | 8 => {
                let (w, h) = (r.word()? as i32, r.word()? as i32);
                if w < 0 || h < 0 {
                    return Err("invalid toplevel size");
                }
                self.base(base)?
                    .placement
                    .limit([w as u32, h as u32], r.opcode == 8);
            }
            9 | 10 | 13 => {
                r.done()?;
                self.action(
                    base,
                    match r.opcode {
                        9 => WindowAction::Maximize,
                        10 => WindowAction::Restore,
                        _ => WindowAction::Minimize,
                    },
                )?;
            }
            12 => {} // fullscreen is not exposed to this host
            11 => {
                let output = r.word()?;
                if output != 0 && !matches!(self.objects.get(&output), Some(Object::Output(_))) {
                    return Err("unknown fullscreen output");
                }
            }
            _ => return Err("unsupported xdg_toplevel request"),
        }
        Ok(true)
    }
}
