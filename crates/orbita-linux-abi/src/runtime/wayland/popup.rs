//! Popup roles share their parent's presented window. A layer is linked to
//! one immutable root token, never to a globally meaningful object number.
use super::{
    Buffer, Client, Object, Pixels, Queue, Request, Result, Surface, Word, event, shm::Snapshot,
};
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use alloc::rc::Rc;

pub(super) struct Layer {
    pub(super) base: u32,
    id: u32,
    parent: u32,
    pub(super) root: Rc<(u32, u32)>,
    bounds: [i32; 4],
    pub(super) origin: [i64; 2],
    pub(super) image: Option<Snapshot>,
    pub(super) grabbed: bool,
    pub(super) visible: bool,
}

impl Client {
    pub(super) fn make_popup(&mut self, r: &mut Request<'_>, base: u32) -> Result<()> {
        let (id, shell, positioner) = (r.word()?, r.word()?, r.word()?);
        r.done()?;
        let Some(&Object::ShellSurface(parent)) = self.objects.get(&shell) else {
            return Err("unknown parent window");
        };
        let Some(Object::Surface(surface)) = self.objects.get(&parent) else {
            return Err("missing base surface");
        };
        if self.popups.len() >= 8 || parent == base || surface.shell != Some(shell) {
            return Err("invalid popup parent");
        }
        let (root, start) = if surface.top.is_some() {
            (
                surface.owner.clone().ok_or("unmapped popup parent")?,
                [0; 2],
            )
        } else {
            let p = self
                .popups
                .iter()
                .find(|p| p.base == parent && p.image.is_some())
                .ok_or("unmapped popup parent")?;
            (p.root.clone(), p.origin)
        };
        let Some(Object::Positioner(positioner)) = self.objects.get(&positioner) else {
            return Err("unknown positioner");
        };
        let bounds = positioner.place(start, *root)?;
        let origin = [
            start[0] + i64::from(bounds[0]),
            start[1] + i64::from(bounds[1]),
        ];
        self.create(id, Object::Popup(base))?;
        self.base(base)?.popup = Some(id);
        self.popups.push(Layer {
            base,
            id,
            parent,
            root,
            bounds,
            origin,
            image: None,
            grabbed: false,
            visible: false,
        });
        Ok(())
    }

    pub(super) fn popup(
        &mut self,
        r: &mut Request<'_>,
        base: u32,
        frame: &mut Queue,
    ) -> Result<bool> {
        let s = self.base(base)?;
        if s.popup != Some(r.id) {
            return Err("stale popup");
        }
        match r.opcode {
            0 => {
                r.done()?;
                if self.popups.iter().any(|p| p.parent == base) {
                    return Err("popup child still alive");
                }
                if let Some(index) = self.popups.iter().position(|p| p.base == base) {
                    self.drop_popup(index, false, frame)?;
                }
                let s = self.base(base)?;
                s.popup = None;
                s.ready = false;
                s.configure = None;
                s.placement = Default::default();
                Ok(false)
            }
            1 if !s.ready && s.configure.is_none() => {
                let seat = r.word()?;
                let serial = r.word()?;
                r.done()?;
                let Some(index) = self.popups.iter().position(|p| p.base == base) else {
                    return Ok(true); // Crossed a compositor dismissal.
                };
                let parent = self.popups[index].parent;
                if self.popups[index].grabbed {
                    return Err("duplicate popup grab");
                }
                let allowed = self
                    .popups
                    .iter()
                    .rev()
                    .find(|p| p.grabbed)
                    .is_none_or(|p| p.base == parent);
                if allowed && self.take_grab(parent, seat, serial)? {
                    self.popups[index].grabbed = true;
                } else {
                    self.drop_popup(index, true, frame)?;
                }
                Ok(true)
            }
            _ => Err("unsupported popup request"),
        }
    }

    fn drop_popup(&mut self, index: usize, notify: bool, frame: &mut Queue) -> Result<()> {
        let p = self.popups.remove(index);
        if let Some(old) = self.base(p.base)?.owner.take() {
            self.unfocus(p.base, &old)?;
            self.surface_outputs(p.base, false)?;
            frame.repaint(&p.root);
        }
        if notify {
            event(&mut self.output, p.id, 1, &[])?;
        }
        Ok(())
    }

    /// Dismiss descendants before their parent. Discarding the root
    /// mapping also makes all of its former popup input tokens unusable.
    pub(super) fn dismiss_children(&mut self, parent: u32, frame: &mut Queue) -> Result<()> {
        let mut children = Vec::new();
        for p in &self.popups {
            if p.parent == parent || children.contains(&p.parent) {
                children.push(p.base);
            }
        }
        for index in (0..self.popups.len()).rev() {
            if children.contains(&self.popups[index].base) {
                self.drop_popup(index, true, frame)?;
            }
        }
        Ok(())
    }

    pub(super) fn configure_popup(&mut self, base: u32, s: &mut Surface) -> Result<()> {
        let Some(p) = self.popups.iter().find(|p| p.base == base) else {
            return Ok(());
        };
        let words = p.bounds.map(|n| Word(n as u32));
        event(&mut self.output, p.id, 0, &words)?;
        let serial = self.next_serial();
        s.configure = Some(serial);
        event(
            &mut self.output,
            s.shell.ok_or("missing base surface")?,
            0,
            &[Word(serial)],
        )
    }

    pub(super) fn commit_popup(
        &mut self,
        base: u32,
        s: &mut Surface,
        buffer: &Buffer,
        cx: &mut Pixels<'_>,
        frame: &mut Queue,
    ) -> Result<()> {
        let Some(i) = self.popups.iter().position(|p| p.base == base) else {
            return Ok(()); // Late buffer for an already dismissed popup.
        };
        if !s.ready {
            return Err("buffer attached before initial configure");
        }
        let used: usize = self
            .popups
            .iter()
            .filter(|p| p.base != base)
            .filter_map(|p| p.image.as_ref())
            .map(Snapshot::bytes)
            .sum();
        let mut next = buffer.layer(cx, used, self.popups[i].image.take())?;
        if let Some(crop) = s.placement.viewport(next.width, next.height) {
            next.viewport(crop)?;
        }
        let extent = (next.width, next.height);
        if s.owner.as_deref() != Some(&extent) {
            let token = Rc::new(extent);
            if let Some(old) = s.owner.replace(token.clone()) {
                self.resize_focus(&old, &token);
            } else {
                self.surface_outputs(base, true)?;
            }
        }
        next.owner = s.owner.clone();
        let p = &mut self.popups[i];
        p.visible &= p.image.as_ref().is_some_and(|prev| {
            next.owner
                .as_ref()
                .zip(prev.owner.as_ref())
                .is_some_and(|(a, b)| Rc::ptr_eq(a, b))
        });
        p.image = Some(next);
        frame.repaint(&p.root);
        Ok(())
    }

    pub(super) fn hide_popup(&mut self, base: u32, frame: &mut Queue) {
        if let Some(p) = self.popups.iter_mut().find(|p| p.base == base) {
            p.visible = false;
            p.image = None;
            frame.repaint(&p.root);
        }
    }
}

type PointerTarget = (u32, Rc<(u32, u32)>, u16, u16);

impl Client {
    #[cfg(not(feature = "tools"))]
    pub(super) fn key_owner(&self, root: &Rc<(u32, u32)>) -> Rc<(u32, u32)> {
        self.popups
            .iter()
            .rev()
            .find(|p| p.visible && p.grabbed && Rc::ptr_eq(root, &p.root))
            .and_then(|p| p.image.as_ref()?.owner.clone())
            .unwrap_or_else(|| root.clone())
    }

    pub(super) fn popup_pointer(
        &mut self,
        base: u32,
        root: &Rc<(u32, u32)>,
        x: u16,
        y: u16,
        input: super::pointer::Input,
        frame: &mut Queue,
    ) -> Result<Option<PointerTarget>> {
        use super::pointer::Input;
        if input != Input::Move
            && core::mem::take(&mut self.swallow_release)
            && input == Input::Release
        {
            return Ok(None);
        }
        let hit = self.popups.iter().rev().find_map(|p| {
            if !p.visible || !Rc::ptr_eq(root, &p.root) {
                return None;
            }
            let image = p.image.as_ref()?;
            let dx = i64::from(x) - p.origin[0];
            let dy = i64::from(y) - p.origin[1];
            if dx < 0 || dy < 0 || dx >= i64::from(image.width) || dy >= i64::from(image.height) {
                return None;
            }
            Some((p.base, image.owner.clone()?, dx as u16, dy as u16))
        });
        if hit.is_none()
            && let Some(parent) = self
                .popups
                .iter()
                .find(|p| p.visible && p.grabbed && Rc::ptr_eq(root, &p.root))
                .map(|p| p.parent)
        {
            if matches!(input, Input::Click | Input::Press) {
                self.dismiss_children(parent, frame)?;
                self.swallow_release = input == Input::Press;
            }
            return Ok(None);
        }
        Ok(Some(hit.unwrap_or_else(|| (base, root.clone(), x, y))))
    }
}
