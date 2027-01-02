use super::*;

impl Client {
    fn unused_source(&self, id: u32) -> Result<Option<Rc<Source>>> {
        match self.objects.get(&id) {
            None if id == 0 => Ok(None),
            Some(Object::Data(Data::Source(source))) if !source.borrow().used => {
                Ok(Some(source.clone()))
            }
            _ => Err("invalid selection source"),
        }
    }

    fn set_selection(&mut self, source: Option<Rc<Source>>, serial: u32) -> Result<()> {
        let focused = self.selection_focus();
        let link = self.selection.as_mut().ok_or("missing data device")?;
        let valid = focused
            && serial != 0
            && link.input.is_some_and(|(first, last)| {
                serial.wrapping_sub(first) <= last.wrapping_sub(first)
            });
        let mut hub = link.hub.borrow_mut();
        hub.dirty = true;
        if !valid {
            if let Some(p) = source {
                p.borrow_mut().cancel();
            }
            return Ok(());
        }
        link.input = None;
        if let Some(old) = hub.selected.take().and_then(|old| old.upgrade()) {
            old.borrow_mut().cancel();
        }
        if let Some(p) = source {
            p.borrow_mut().used = true;
            hub.selected = Some(Rc::downgrade(&p));
        }
        Ok(())
    }

    fn receive_offer(&mut self, offer: &Weak<Grant>, mime: &str) -> Result<()> {
        let writer = self.rights.pop_front().ok_or("missing selection pipe")?;
        let link = self.selection.as_ref().ok_or("missing data device")?;
        let Some(grant) = offer.upgrade() else {
            return Ok(());
        };
        let mut hub = link.hub.borrow_mut();
        if !writer.selection_writer()
            || !self.selection_focus()
            || grant.epoch != link.epoch
            || !hub
                .selected
                .as_ref()
                .is_some_and(|s| s.ptr_eq(&grant.source))
        {
            // A stale or unsupported transfer ends at EOF. Never forward a
            // socket, read endpoint or file to a different connection.
            return Ok(());
        }
        if let Some(source) = grant.source.upgrade() {
            let mut p = source.borrow_mut();
            if p.writes.len() < MAX_RIGHTS
                && let Some(i) = p.types.iter().position(|s| s == mime)
            {
                p.writes.push_back((i, writer));
                hub.dirty = true;
            }
        }
        Ok(())
    }

    pub(in crate::runtime::wayland) fn data_request(
        &mut self,
        object: &mut Data,
        r: &mut Request<'_>,
    ) -> Result<bool> {
        let link = self.selection.as_ref().ok_or("missing data device")?;
        match (object, r.opcode) {
            (Data::Manager(_), 0) => {
                self.create(r.word()?, Object::Data(Data::Source(Default::default())))?;
            }
            (Data::Manager(version), 1) => {
                let (id, seat) = (r.word()?, r.word()?);
                if !matches!(self.objects.get(&seat), Some(Object::Seat(_))) {
                    return Err("unknown data device seat");
                }
                link.hub.borrow_mut().dirty = true;
                let device = Device {
                    version: *version,
                    seat,
                    grant: None,
                };
                self.create(id, Object::Data(Data::Device(device)))?;
            }
            (Data::Device(device), 0) => {
                let source = self.unused_source(r.word()?)?;
                let (base, icon, serial) = (r.word()?, r.word()?, r.word()?);
                r.done()?;
                if !matches!(self.objects.get(&base), Some(Object::Surface(_)))
                    || icon != 0 && !matches!(self.objects.get(&icon), Some(Object::Surface(_)))
                {
                    return Err("unknown drag surface");
                }
                // No external drop target on the private display. Explicitly
                // cancel the drag instead of reporting a successful transfer.
                link.hub.borrow_mut().dirty = true;
                self.take_grab(base, device.seat, serial)?;
                if let Some(p) = source {
                    p.borrow_mut().cancel();
                }
            }
            (Data::Device(_), 1) => {
                let source = self.unused_source(r.word()?)?;
                let serial = r.word()?;
                r.done()?;
                self.set_selection(source, serial)?;
            }
            (Data::Device(device), 2) if device.version >= 2 => return Ok(false),
            (Data::Source(source), 0) => {
                let mime = r.string()?;
                let mut p = source.borrow_mut();
                if p.used
                    || mime.is_empty()
                    || mime.len() > 255
                    || mime.bytes().any(|c| c < 32 || c == 127)
                {
                    return Err("invalid selection format");
                }
                if !p.types.iter().any(|s| s == mime) {
                    if p.types.len() == 64 {
                        return Err("too many selection formats");
                    }
                    p.types.push(mime.to_owned());
                }
            }
            (Data::Source(source), 1) => {
                let mut hub = link.hub.borrow_mut();
                if hub
                    .selected
                    .as_ref()
                    .is_some_and(|s| s.as_ptr() == Rc::as_ptr(source))
                {
                    hub.selected = None;
                    hub.dirty = true;
                }
                return Ok(false);
            }
            (Data::Offer(_), 0) => {
                r.word()?;
                r.nullable_string()?;
            }
            (Data::Offer(offer), 1) => {
                let mime = r.string()?;
                r.done()?;
                self.receive_offer(offer, mime)?;
            }
            (Data::Offer(_), 2) => return Ok(false),
            _ => return Err("unsupported data device request"),
        }
        Ok(true)
    }
}
