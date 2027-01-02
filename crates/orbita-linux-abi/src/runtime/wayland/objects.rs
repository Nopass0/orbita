//! Core display, registry, output and shared-memory interfaces. Expose only
//! implemented versions. Only a foreground frame view exposes pointer input.
use super::Object::*;
use super::{Client, Object, Pixels, Queue, Request, Result, Text, Word, event, shm};
use alloc::rc::Rc;

const GLOBALS: &[(&str, u32)] = &[
    ("wl_compositor", 4),
    ("wl_shm", 1),
    ("wl_output", 4),
    ("wl_seat", 4),
    ("xdg_wm_base", 1),
    ("zxdg_decoration_manager_v1", 1),
    ("zxdg_output_manager_v1", 3),
    #[cfg(all(feature = "source-origin", not(feature = "tools")))]
    ("wl_data_device_manager", 2),
];

impl Object {
    pub(super) fn name(&self) -> &'static str {
        match self {
            Display => "wl_display",
            Registry => "wl_registry",
            Compositor => "wl_compositor",
            Output(_) => "wl_output",
            XdgOutputManager(_) => "zxdg_output_manager_v1",
            XdgOutput => "zxdg_output_v1",
            Seat(_) => "wl_seat",
            Pointer(_) => "wl_pointer",
            #[cfg(not(feature = "tools"))]
            Keyboard(_) => "wl_keyboard",
            #[cfg(all(feature = "source-origin", not(feature = "tools")))]
            Data(data) => data.name(),
            Shm => "wl_shm",
            Pool(_) => "wl_shm_pool",
            Buffer(_) => "wl_buffer",
            Region => "wl_region",
            Callback => "wl_callback",
            Surface(_) => "wl_surface",
            Shell => "xdg_wm_base",
            ShellSurface(_) => "xdg_surface",
            Toplevel(_) => "xdg_toplevel",
            Positioner(_) => "xdg_positioner",
            Popup(_) => "xdg_popup",
            DecorationManager => "zxdg_decoration_manager_v1",
            Decoration(_) => "zxdg_toplevel_decoration_v1",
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
            "wl_output" => self.bind_output(id, version),
            "zxdg_output_manager_v1" => self.create(id, XdgOutputManager(version)),
            "wl_seat" => {
                self.create(id, Seat(version))?;
                let capabilities = u32::from(self.interactive);
                #[cfg(not(feature = "tools"))]
                let capabilities = capabilities | (u32::from(self.interactive && self.keymap.is_some()) << 1);
                event(&mut self.output, id, 0, &[Word(capabilities)])?;
                if version >= 2 {
                    event(&mut self.output, id, 1, &[Text("orbita")])?;
                }
                Ok(())
            }
            #[cfg(all(feature = "source-origin", not(feature = "tools")))]
            "wl_data_device_manager" if self.selection.is_some() => {
                self.create(id, Data(super::selection::Data::Manager(version)))
            }
            "xdg_wm_base" => self.create(id, Shell),
            "zxdg_decoration_manager_v1" if self.interactive => self.create(id, DecorationManager),
            _ => Err("unknown display global"),
        }
    }

    /// Return whether the request's target still exists.
    pub(super) fn dispatch(
        &mut self,
        mut r: Request<'_>,
        object: &mut Object,
        cx: &mut Pixels<'_>,
        frame: &mut Queue,
        ms: u32,
    ) -> Result<bool> {
        let mut retain = true;
        match (object, r.opcode) {
            (Display, 0) => {
                let id = r.word()?;
                #[cfg(all(feature = "source-origin", not(feature = "tools")))]
                if self.selection.as_ref().is_some_and(|link| link.pending()) {
                    self.selection_events()?;
                }
                self.create(id, Callback)?;
                let serial = self.next_serial();
                self.callback(id, serial)?;
            }
            (Display, 1) => {
                let id = r.word()?;
                self.create(id, Registry)?;
                for (index, &(name, version)) in GLOBALS.iter().enumerate() {
                    #[cfg(all(feature = "source-origin", not(feature = "tools")))]
                    if name == "wl_data_device_manager" && self.selection.is_none() {
                        continue;
                    }
                    if !self.interactive && name == "zxdg_decoration_manager_v1" {
                        continue;
                    }
                    event(
                        &mut self.output,
                        id,
                        0,
                        &[Word(index as u32 + 1), Text(name), Word(version)],
                    )?;
                }
            }
            (Registry, 0) => self.bind(&mut r)?,
            (Output(version), 0) if *version >= 3 => retain = false,
            (XdgOutputManager(_), 0) | (XdgOutput, 0) => retain = false,
            (XdgOutputManager(version), 1) => {
                self.get_xdg_output(*version, r.word()?, r.word()?)?;
            }
            (Seat(version), 0) if self.interactive => {
                let pointer = super::pointer::Pointer::new(*version, r.id);
                self.create(r.word()?, Pointer(pointer))?;
            }
            #[cfg(not(feature = "tools"))]
            (Seat(version), 1) if self.interactive => self.get_keyboard(*version, r.word()?)?,
            #[cfg(not(feature = "tools"))]
            (Keyboard(keys), 0) if keys.version >= 3 => retain = false,
            #[cfg(all(feature = "source-origin", not(feature = "tools")))]
            (Data(data), _) => retain = self.data_request(data, &mut r)?,
            (Pointer(pointer), _) => retain = pointer.request(&mut r, &self.objects)?,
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
                let mut pool = shm::Pool::open(right, size, cx)?;
                pool.hd = self.client_frame;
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
            (Shell, 1) => self.create(r.word()?, Positioner(Default::default()))?,
            (Positioner(p), _) => retain = p.request(&mut r)?,
            (Popup(base), _) => retain = self.popup(&mut r, *base, frame)?,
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
            (Toplevel(base), _) => retain = self.toplevel(&mut r, *base, frame)?,
            (DecorationManager, 0) => retain = false,
            (DecorationManager, 1) => self.add_decoration(r.word()?, r.word()?)?,
            (Decoration(base), _) => retain = self.decoration(&mut r, *base)?,
            _ => return Err("unsupported Wayland request"),
        }
        r.done()?;
        Ok(retain)
    }
}
