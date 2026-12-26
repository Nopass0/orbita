//! Core display, registry, output and shared-memory interfaces. Expose only
//! implemented versions. This compositor has one output and no input devices.
use super::Object::*;
use super::{Client, Frame, Object, Pixels, Request, Result, Text, Word, event, shm};
use std::rc::Rc;

const GLOBALS: &[(&str, u32)] = &[
    ("wl_compositor", 4),
    ("wl_shm", 1),
    ("wl_output", 2),
    ("wl_seat", 4),
    ("xdg_wm_base", 1),
];

impl Object {
    pub(super) fn name(&self) -> &'static str {
        match self {
            Display => "wl_display",
            Registry => "wl_registry",
            Compositor => "wl_compositor",
            Output => "wl_output",
            Seat => "wl_seat",
            Shm => "wl_shm",
            Pool(_) => "wl_shm_pool",
            Buffer(_) => "wl_buffer",
            Region => "wl_region",
            Callback => "wl_callback",
            Surface(_) => "wl_surface",
            Shell => "xdg_wm_base",
            ShellSurface(_) => "xdg_surface",
            Toplevel(_) => "xdg_toplevel",
        }
    }
}

impl Client {
    fn bind(&mut self, r: &mut Request<'_>) -> Result<()> {
        let name = r.word()?.checked_sub(1).ok_or("unknown global")? as usize;
        let iface = r.string()?;
        let version = r.word()?;
        let id = r.word()?;
        let &(expected, limit) = GLOBALS.get(name).ok_or("unknown global")?;
        if expected != iface || version == 0 || version > limit {
            return Err("invalid global interface or version");
        }
        match iface {
            "wl_compositor" => self.create(id, Compositor),
            "wl_shm" => {
                self.create(id, Shm)?;
                for format in [0, 1] {
                    event(&mut self.output, id, 0, &[Word(format)])?;
                }
                Ok(())
            }
            "wl_output" => {
                self.create(id, Output)?;
                event(
                    &mut self.output,
                    id,
                    0,
                    &[
                        Word(0),
                        Word(0),
                        Word(339),
                        Word(191),
                        Word(0),
                        Text("Orbita"),
                        Text("Desktop"),
                        Word(0),
                    ],
                )?;
                event(
                    &mut self.output,
                    id,
                    1,
                    &[Word(3), Word(1280), Word(720), Word(60000)],
                )?;
                if version >= 2 {
                    event(&mut self.output, id, 3, &[Word(1)])?;
                    event(&mut self.output, id, 2, &[])?;
                }
                Ok(())
            }
            "wl_seat" => {
                self.create(id, Seat)?;
                event(&mut self.output, id, 0, &[Word(0)])?;
                if version >= 2 {
                    event(&mut self.output, id, 1, &[Text("orbita")])?;
                }
                Ok(())
            }
            "xdg_wm_base" => self.create(id, Shell),
            _ => Err("unknown display global"),
        }
    }

    /// Return whether the request's target still exists.
    pub(super) fn dispatch(
        &mut self,
        mut r: Request<'_>,
        object: &mut Object,
        cx: &mut Pixels<'_>,
        frame: &mut Option<Frame>,
        ms: u32,
    ) -> Result<bool> {
        let mut retain = true;
        match (object, r.opcode) {
            (Display, 0) => {
                let id = r.word()?;
                self.create(id, Callback)?;
                let serial = self.next_serial();
                self.callback(id, serial)?;
            }
            (Display, 1) => {
                let id = r.word()?;
                self.create(id, Registry)?;
                for (index, &(name, version)) in GLOBALS.iter().enumerate() {
                    event(
                        &mut self.output,
                        id,
                        0,
                        &[Word(index as u32 + 1), Text(name), Word(version)],
                    )?;
                }
            }
            (Registry, 0) => self.bind(&mut r)?,
            (Compositor, 0) => self.create(r.word()?, Surface(Default::default()))?,
            (Compositor, 1) => self.create(r.word()?, Region)?,
            (Region, 0) | (Buffer(_), 0) | (Pool(_), 1) | (Shell, 0) => retain = false,
            (Region, 1 | 2) => {
                r.word()?;
                r.word()?;
                r.word()?;
                r.word()?;
            }
            (Shm, 0) => {
                let id = r.word()?;
                let size = r.word()?;
                let right = self.rights.pop_front().ok_or("missing shared file")?;
                let pool = shm::Pool::open(right, size, cx)?;
                self.create(id, Pool(pool))?;
            }
            (Pool(pool), 0) => {
                let id = r.word()?;
                let buffer =
                    pool.buffer([r.word()?, r.word()?, r.word()?, r.word()?, r.word()?])?;
                self.create(id, Buffer(Rc::new(buffer)))?;
            }
            (Pool(pool), 2) => pool.grow(r.word()?, cx)?,
            (Surface(surface), _) => retain = self.surface(&mut r, surface, cx, frame, ms)?,
            (Shell, 2) => {
                let id = r.word()?;
                let base = r.word()?;
                let Some(Surface(surface)) = self.objects.get_mut(&base) else {
                    return Err("unknown shell surface");
                };
                if surface.shell.replace(id).is_some() {
                    return Err("duplicate shell surface");
                }
                self.create(id, ShellSurface(base))?;
            }
            (Shell, 3) => {
                r.word()?;
            }
            (ShellSurface(base), _) => retain = self.shell_surface(&mut r, *base)?,
            (Toplevel(base), _) => retain = self.toplevel(&mut r, *base)?,
            _ => return Err("unsupported Wayland request"),
        }
        r.done()?;
        Ok(retain)
    }
}
