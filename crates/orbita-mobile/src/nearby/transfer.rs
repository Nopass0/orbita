use super::*;

const WINDOW: usize = 8 * wire::CHUNK;

impl Link {
    /// Offer one immutable copy. Only the name and length cross the bus at
    /// this point. The receiver must send ACCEPT for this exact id.
    pub fn offer(&mut self, filename: &str, data: Vec<u8>) -> Result<(), &'static str> {
        if !self.allowed() || self.remote == 0 {
            return Err("No matching peer");
        }
        if self.status.state != State::Idle {
            return Err("Transfer already active");
        }
        if !valid_filename(filename) {
            return Err("Invalid filename");
        }
        let size = data.len();
        if size > MAX_BYTES {
            return Err("File exceeds 4 MiB");
        }
        self.counter = (self.counter.wrapping_add(1) & 0x7fff_ffff).max(1);
        let id = (self.counter << 1) | u32::from(self.slot);
        let mut payload = Vec::with_capacity(12 + filename.len());
        payload.extend_from_slice(&self.identity.to_le_bytes());
        payload.extend_from_slice(&self.remote.to_le_bytes());
        payload.extend_from_slice(&(size as u32).to_le_bytes());
        payload.extend_from_slice(filename.as_bytes());
        if !self.queue(wire::OFFER, id, &payload) {
            return Err("Transport busy");
        }
        self.transfer = Some(Transfer {
            id,
            name: filename.into(),
            size,
            bytes: data,
            cursor: 0,
            taken: false,
        });
        self.state(State::Offered {
            name: filename.into(),
            size,
        });
        Ok(())
    }

    /// Grant this offer only. Allocation happens here rather than on OFFER.
    pub fn accept(&mut self) -> Result<(), &'static str> {
        if !matches!(self.status.state, State::Incoming { .. }) {
            return Err("Offer no longer available");
        }
        let file = self.transfer.as_mut().ok_or("Offer no longer available")?;
        if file.bytes.try_reserve_exact(file.size).is_err() {
            self.fail();
            return Err("Insufficient memory");
        }
        let (id, size, name) = (file.id, file.size, file.name.clone());
        if !self.queue(wire::ACCEPT, id, &[]) {
            self.fail();
            return Err("Transport busy");
        }
        self.state(if size == 0 {
            State::Received { name, size }
        } else {
            State::Receiving { done: 0, size }
        });
        Ok(())
    }

    /// Reject metadata without opening a destination or accepting bytes.
    pub fn reject(&mut self) {
        if matches!(self.status.state, State::Incoming { .. }) {
            if let Some(file) = &self.transfer {
                self.queue(wire::REJECT, file.id, &[]);
            }
            self.end(State::Idle);
        }
    }

    /// Discard pending data and notify the sender or receiver.
    pub fn cancel(&mut self) {
        if let Some(file) = &self.transfer {
            self.queue(wire::CANCEL, file.id, &[]);
            self.end(State::Cancelled);
        }
    }
    pub(super) fn fail(&mut self) {
        if let Some(file) = &self.transfer {
            self.queue(wire::ERROR, file.id, &[]);
        }
        self.end(State::Failed);
    }

    /// Move an accepted, complete file to the guest VFS. The platform must
    /// call `complete_receive` synchronously after attempting the write.
    pub fn take_received(&mut self) -> Option<(String, Vec<u8>)> {
        if !matches!(self.status.state, State::Received { .. }) {
            return None;
        }
        let file = self.transfer.as_mut()?;
        if file.taken || file.bytes.len() != file.size {
            return None;
        }
        file.taken = true;
        Some((file.name.clone(), core::mem::take(&mut file.bytes)))
    }

    /// Report guest storage success. Only this message marks a sender Sent.
    pub fn complete_receive(&mut self, saved: bool) {
        let Some(file) = &self.transfer else { return };
        if !file.taken || !matches!(self.status.state, State::Received { .. }) {
            return;
        }
        if saved && self.queue(wire::SAVED, file.id, &[]) {
            self.end(State::Idle);
        } else {
            self.fail();
        }
    }

    pub(super) fn send_data(&mut self, send: &mut impl FnMut(&[u8]) -> bool) -> bool {
        let State::Sending { done, .. } = self.status.state else {
            return false;
        };
        let epoch = self.epoch();
        let Some(file) = self.transfer.as_mut() else {
            return false;
        };
        if file.cursor >= file.size || file.cursor.saturating_sub(done) >= WINDOW {
            return false;
        }
        let end = file.size.min(file.cursor + wire::CHUNK);
        let offset = (file.cursor as u32).to_le_bytes();
        wire::encode(
            &mut self.transmit,
            wire::DATA,
            self.status.mode,
            epoch,
            file.id,
            &offset,
            &file.bytes[file.cursor..end],
        );
        if !send(&self.transmit) {
            return false;
        }
        file.cursor = end;
        true
    }

    fn incoming(&mut self, p: Packet<'_>) {
        // Odd/even namespaces distinguish simultaneous, colliding offers.
        if p.id & 1 == u32::from(self.slot)
            || p.body.len() < 13
            || u32_at(p.body, 0) != self.remote
            || u32_at(p.body, 4) != self.identity
        {
            return;
        }
        let size = u32_at(p.body, 8) as usize;
        let name = core::str::from_utf8(&p.body[12..]).unwrap_or("");
        if self.status.state != State::Idle || size > MAX_BYTES || !valid_filename(name) {
            self.queue(wire::REJECT, p.id, &[]);
            return;
        }
        self.transfer = Some(Transfer {
            id: p.id,
            name: name.into(),
            size,
            bytes: Vec::new(),
            cursor: 0,
            taken: false,
        });
        self.state(State::Incoming {
            name: name.into(),
            size,
        });
    }

    pub(super) fn handle_transfer(&mut self, p: Packet<'_>) {
        if p.kind == wire::OFFER {
            self.incoming(p);
            return;
        }
        let Some(file) = self.transfer.as_mut() else {
            return;
        };
        if file.id != p.id {
            return;
        }
        self.last_peer = self.now;
        let empty = p.body.is_empty();
        let size = file.size;
        match p.kind {
            wire::ACCEPT if empty && matches!(self.status.state, State::Offered { .. }) => {
                self.state(State::Sending { done: 0, size });
            }
            wire::REJECT if empty && matches!(self.status.state, State::Offered { .. }) => {
                self.end(State::Declined);
            }
            wire::CANCEL if empty => self.end(State::Cancelled),
            wire::ERROR if empty => self.end(State::Failed),
            wire::DATA
                if p.body.len() > 4 && matches!(self.status.state, State::Receiving { .. }) =>
            {
                let offset = u32_at(p.body, 0) as usize;
                let bytes = &p.body[4..];
                if offset != file.bytes.len() || bytes.len() > size - file.bytes.len() {
                    self.fail();
                    return;
                }
                // The complete bounded capacity was reserved by accept().
                file.bytes.extend_from_slice(bytes);
                let done = file.bytes.len();
                self.ack = Some((p.id, done as u32));
                let state = if done == size {
                    State::Received {
                        name: file.name.clone(),
                        size,
                    }
                } else {
                    State::Receiving { done, size }
                };
                self.state(state);
            }
            wire::ACK if p.body.len() == 4 => {
                let n = u32_at(p.body, 0) as usize;
                let State::Sending { done, .. } = self.status.state else {
                    self.fail();
                    return;
                };
                if n <= done || n > file.cursor {
                    self.fail();
                    return;
                }
                self.state(State::Sending { done: n, size });
            }
            wire::SAVED
                if empty
                    && file.cursor == size
                    && matches!(self.status.state, State::Sending { .. }) =>
            {
                self.end(State::Sent);
            }
            _ => self.fail(),
        }
    }
}
