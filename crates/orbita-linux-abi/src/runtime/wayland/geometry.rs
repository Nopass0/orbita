//! xdg_toplevel and FrameView share one logical pixel grid at scale 1.
//! Requests can only affect the surface whose pixels the shell just displayed.
use super::{Client, Display, Object, Result, Word, event};
use orbita_abi::window::WindowAction;
use alloc::rc::Rc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Size {
    pub width: u16,
    pub height: u16,
    pub maximized: bool,
}

impl Size {
    fn fit(self) -> [u32; 2] {
        let (w, h) = (u32::from(self.width), u32::from(self.height));
        let ratio = (w * 1080).max(h * 1920);
        if ratio <= 1920 * 1080 {
            return [w.max(1), h.max(1)];
        }
        let scale = |n| ((u64::from(n) * 1920 * 1080 / u64::from(ratio)) as u32).max(1);
        [scale(w), scale(h)]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Constraints {
    pub limits: [u16; 4],
    pub caption: [u16; 3],
}

#[derive(Clone, Copy, Default)]
struct Geometry {
    min: [u32; 2],
    max: [u32; 2],
    content: Option<[u32; 4]>,
}

#[derive(Default)]
pub(super) struct Placement {
    // Min/max size and geometry are double-buffered per the xdg-shell spec.
    pending: Geometry,
    state: Geometry,
    // Only a geometry validated against the last attached buffer may affect
    // pointer coordinates. Geometry-only commits can precede a resize.
    pub origin: [u32; 2],
    padding: [u32; 2],
    // Never emit another configure before the previous one was acknowledged.
    // While the client is busy we need only the latest desktop dimensions.
    requested: Option<Size>,
    configured: Option<([u32; 2], bool)>,
    pub command: Option<WindowAction>,
}

impl Placement {
    pub fn limit(&mut self, size: [u32; 2], min: bool) {
        if min {
            self.pending.min = size
        } else {
            self.pending.max = size
        }
    }

    pub fn content(&mut self, origin: [u32; 2], width: u32, height: u32) {
        // A negative signed origin is stored as an unsigned value and falls
        // outside the buffer in viewport(), so it cannot wrap into a pixel.
        self.pending.content = Some([origin[0], origin[1], width, height]);
    }

    pub fn apply(&mut self) -> Result<()> {
        for i in 0..2 {
            if self.pending.max[i] != 0 && self.pending.max[i] < self.pending.min[i] {
                return Err("inconsistent toplevel limits");
            }
        }
        self.state = self.pending;
        Ok(())
    }

    #[cfg(not(feature = "tools"))]
    pub(super) fn has_explicit_geometry(&self) -> bool {
        self.state.content.is_some()
    }

    pub fn viewport(&mut self, width: u32, height: u32) -> Option<[u32; 4]> {
        // The complete xdg window, including its title and buttons, already
        // has a desktop shadow. Qt's exterior translucent pixels do not fit
        // into opaque RGB24. Exclude only an explicit, bounded margin.
        self.origin = [0; 2];
        self.padding = [0; 2];
        let [x, y, w, h] = self.state.content?;
        let dx = width.checked_sub(w)?;
        let dy = height.checked_sub(h)?;
        if w == 0 || h == 0 || x > dx || y > dy || dx > 64 || dy > 64 {
            return None;
        }
        self.origin = [x, y];
        self.padding = [dx, dy];
        Some([x, y, w, h])
    }

    fn constraints(&self, owner: &(u32, u32)) -> Constraints {
        let limit = |value: u32| value.min(8192) as u16;
        let [w, h] = self.state.min;
        let [a, b] = self.state.max;
        // Leave the leading controls, all three Telegram title buttons and
        // the resize border to their respective owners. No content scraping.
        let caption = if owner.0 >= 220 && owner.1 > 64 {
            [24, 48, 128]
        } else {
            [0; 3]
        };
        Constraints {
            limits: [limit(w), limit(h), limit(a), limit(b)],
            caption,
        }
    }

    // Apply the same committed limits before the first buffer as on
    // resize. A client may supply new limits after seeing this configure.
    // The compact extent also fits the stock 504-row login surface.
    pub(super) fn initial(&mut self, client_frame: bool) -> [u32; 2] {
        let size = self.bounded(if client_frame { [720, 504] } else { [960, 600] });
        self.configured = Some((size, false));
        size
    }

    fn bounded(&self, mut content: [u32; 2]) -> [u32; 2] {
        let pad = self.padding;
        for i in 0..2 {
            let available = [1920u32, 1080][i] - pad[i];
            let max = self.state.max[i];
            let bound = if max == 0 {
                available
            } else {
                max.min(available)
            };
            let lower = self.state.min[i].max(1).min(bound);
            content[i] = content[i].clamp(lower, bound);
        }
        content
    }

    fn next(&mut self) -> Option<([u32; 2], bool)> {
        let size = self.requested?;
        let content = self.bounded(size.fit());
        let configure = (content, size.maximized);
        if self.configured == Some(configure) {
            return None;
        }
        self.configured = Some(configure);
        Some(configure)
    }
}

/// A client can withdraw its last top level while its event loop remains
/// alive (e.g. to keep a tray icon). This bridge owns only one interactive
/// surface. Give a temporary unmap time to remap before ending the view.
#[derive(Default)]
pub(super) enum Visibility {
    #[default]
    Initial,
    Mapped,
    Withdrawn(crate::time::Instant),
}

impl Visibility {
    pub(super) fn last_window_closed(
        &mut self,
        display: &Display,
        now: crate::time::Instant,
    ) -> bool {
        if matches!(self, Self::Initial) {
            return false;
        }
        if display.clients.iter().any(|client| {
            client.objects.values().any(|object| {
                matches!(object, Object::Surface(s) if s.top.is_some()
                     && (s.owner.is_some() || s.configure.is_some()))
            })
        }) {
            *self = Self::Mapped;
            return false;
        }
        if let Self::Withdrawn(at) = self {
            now.saturating_duration_since(*at) >= crate::time::Duration::from_secs(2)
        } else {
            *self = Self::Withdrawn(now);
            false
        }
    }
}

pub(super) struct Update {
    pub constraints: Constraints,
    pub command: Option<WindowAction>,
}

impl Display {
    fn active(&mut self, owner: &Rc<(u32, u32)>) -> Option<(&mut Client, u32)> {
        if !self.client_frame || !self.interactive {
            return None;
        }
        self.clients.iter_mut().find_map(|client| {
            let base = client.surface_id(owner)?;
            Some((client, base))
        })
    }

    pub(super) fn close(&mut self, owner: &Rc<(u32, u32)>) -> Result<bool> {
        let Some((client, base)) = self.active(owner) else {
            return Ok(false);
        };
        let Some(Object::Surface(s)) = client.objects.get(&base) else {
            return Ok(false);
        };
        let Some(top) = s.top else { return Ok(false) };
        event(&mut client.output, top, 1, &[])?;
        Ok(true)
    }

    pub(super) fn update(
        &mut self,
        owner: &Rc<(u32, u32)>,
        request: Option<Size>,
    ) -> Result<Option<Update>> {
        let Some((client, base)) = self.active(owner) else {
            return Ok(None);
        };
        let Some(Object::Surface(s)) = client.objects.get_mut(&base) else {
            return Ok(None);
        };
        let (Some(top), Some(shell)) = (s.top, s.shell) else {
            return Ok(None);
        };
        let state = &mut s.placement;
        if let Some(size) = request.filter(|s| s.width > 0 && s.height > 0) {
            state.requested = Some(size);
        }
        if s.ready
            && s.configure.is_none()
            && let Some(([w, h], maximized)) = state.next()
        {
            // Last argument is the length-prefixed array of xdg_toplevel
            // states, with ACTIVATED (4) and optionally MAXIMIZED (1).
            let output = &mut client.output;
            if maximized {
                event(
                    output,
                    top,
                    0,
                    &[Word(w), Word(h), Word(8), Word(1), Word(4)],
                )?;
            } else {
                event(output, top, 0, &[Word(w), Word(h), Word(4), Word(4)])?;
            }
            client.serial = client.serial.wrapping_add(1).max(1);
            s.configure = Some(client.serial);
            event(output, shell, 0, &[Word(client.serial)])?;
        }
        Ok(Some(Update {
            constraints: state.constraints(owner),
            command: state.command.take(),
        }))
    }
}

impl Client {
    pub(super) fn action(&mut self, base: u32, command: WindowAction) -> Result<()> {
        if self.client_frame {
            let Some(Object::Surface(s)) = self.objects.get_mut(&base) else {
                return Err("missing action surface");
            };
            // Only the exact current client + surface owner can drain this.
            s.placement.command = Some(command);
        }
        Ok(())
    }
}
