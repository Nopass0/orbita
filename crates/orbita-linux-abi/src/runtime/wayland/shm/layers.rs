//! Overlay committed popup pixels on a frozen top-level. The next damage
//! copy must start with the application's original, uncomposited pixels.
use super::super::{Client, Display};
use super::{Buffer, MAX_FRAME, Pixels, Queue, Result, Snapshot};
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use alloc::rc::Rc;

impl Buffer {
    pub(in super::super) fn layer(
        &self,
        cx: &mut Pixels<'_>,
        used: usize,
        previous: Option<Snapshot>,
    ) -> Result<Snapshot> {
        if used + self.len as usize > MAX_FRAME {
            return Err("popup buffer limit");
        }
        let raw = previous
            .filter(|p| p.raw.capacity() <= self.len as usize)
            .map_or_else(Vec::new, |p| p.raw);
        self.snapshot(cx, raw, 0..self.len as usize)
    }
}

impl Queue {
    pub(in super::super) fn repaint(&mut self, root: &Rc<(u32, u32)>) {
        if self.pending.is_none() {
            self.repaint = Some(root.clone());
        }
    }
}

#[derive(Default)]
pub(super) struct Undo {
    #[cfg(not(feature = "tools"))]
    rows: Vec<(usize, usize)>,
    #[cfg(not(feature = "tools"))]
    data: Vec<u8>,
}

#[cfg(not(feature = "tools"))]
impl Undo {
    pub(super) fn restore(&mut self, image: &mut Snapshot) {
        // Restore back-to-front in reverse draw order. A submenu can
        // overlap both its parent popup and a different sibling.
        for (offset, width) in self.rows.drain(..).rev() {
            let start = self.data.len() - width;
            image.raw[offset..offset + width].copy_from_slice(&self.data[start..]);
            self.data.truncate(start);
        }
    }
}

impl Snapshot {
    pub(in super::super) fn bytes(&self) -> usize {
        self.raw.len()
    }

    fn overlay(&mut self, src: &Self, [x, y]: [i64; 2], _undo: &mut Undo) -> Result<()> {
        let left = x.max(0);
        let top = y.max(0);
        let right = (x + i64::from(src.width)).min(i64::from(self.width));
        let bottom = (y + i64::from(src.height)).min(i64::from(self.height));
        if right <= left || bottom <= top {
            return Ok(());
        }
        let bytes = (right - left) as usize * 4;
        #[cfg(not(feature = "tools"))]
        {
            let count = (bottom - top) as usize;
            _undo
                .rows
                .try_reserve(count)
                .map_err(|_| "popup row allocation")?;
            _undo
                .data
                .try_reserve_exact(count * bytes)
                .map_err(|_| "popup layer allocation")?;
        }
        for row in top..bottom {
            let at = self.start + self.stride as usize * row as usize + left as usize * 4;
            let from =
                src.start + src.stride as usize * (row - y) as usize + (left - x) as usize * 4;
            let dst = &mut self.raw[at..at + bytes];
            let line = &src.raw[from..from + bytes];
            #[cfg(not(feature = "tools"))]
            {
                _undo.rows.push((at, bytes));
                _undo.data.extend_from_slice(dst);
            }
            if src.format == 1 && self.format == 1 {
                dst.copy_from_slice(line);
                continue;
            }
            for (out, pixel) in dst.chunks_exact_mut(4).zip(line.chunks_exact(4)) {
                let alpha = if src.format == 1 { 255 } else { pixel[3] };
                if alpha == 0 {
                    continue;
                }
                if alpha == 255 {
                    out[..3].copy_from_slice(&pixel[..3]);
                    out[3] = 255;
                    continue;
                }
                // wl_shm ARGB8888 is premultiplied. Never read an XRGB
                // padding byte as an alpha value.
                let remain = u16::from(255 - alpha);
                let channels = if self.format == 0 { 4 } else { 3 };
                for n in 0..channels {
                    let behind = ((u16::from(out[n]) * remain + 127) / 255) as u8;
                    out[n] = pixel[n].saturating_add(behind);
                }
            }
        }
        Ok(())
    }

    fn compose(&mut self, clients: &mut [Client], undo: &mut Undo) -> Result<()> {
        let Some(owner) = self.owner.clone() else {
            return Ok(());
        };
        for p in clients.iter_mut().flat_map(|c| &mut c.popups) {
            if Rc::ptr_eq(&owner, &p.root)
                && let Some(image) = &p.image
            {
                self.overlay(image, p.origin, undo)?;
                p.visible = true;
            }
        }
        Ok(())
    }
}

#[cfg(not(feature = "tools"))]
impl Display {
    pub(in super::super) fn take_window(
        &mut self,
        shown: &mut Option<Rc<(u32, u32)>>,
    ) -> Result<Option<super::WindowFrame>> {
        let Some(mut current) = self.frame.take_window(shown) else {
            return Ok(None);
        };
        current.0.compose(&mut self.clients, &mut current.2)?;
        Ok(Some(current))
    }
}

#[cfg(feature = "tools")]
impl Display {
    pub(in super::super) fn take_preview(&mut self) -> Result<Option<super::Frame>> {
        if let Some(owner) = self.frame.repaint.take()
            && self.frame.pending.is_none()
            && self
                .frame
                .backdrop
                .as_ref()
                .and_then(|s| s.owner.as_ref())
                .is_some_and(|p| Rc::ptr_eq(p, &owner))
        {
            self.frame.pending = self.frame.backdrop.take();
        }
        let Some(mut current) = self.frame.pending.take() else {
            return Ok(None);
        };
        if self.interactive {
            let mut raw = self.frame.backdrop.take().map_or_else(Vec::new, |f| f.raw);
            raw.clear();
            raw.try_reserve_exact(current.raw.len())
                .map_err(|_| "popup backdrop allocation")?;
            raw.extend_from_slice(&current.raw);
            self.frame.backdrop = Some(Snapshot {
                raw,
                owner: current.owner.clone(),
                ..current
            });
        }
        current.compose(&mut self.clients, &mut Undo::default())?;
        Ok(Some(current.finish()))
    }
}
