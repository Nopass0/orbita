//! Event-local java.io.ByteArrayOutputStream. A buffer is never a byte
//! array, private file stream or document grant. Its snapshots are copies.
use super::*;

impl Budget {
    pub(in crate::activity) fn new_buffer(&mut self) -> Result<Value> {
        if self.buffers.len() >= SLOTS {
            return Err(Error::Budget);
        }
        let id = self.buffers.len() as u8;
        self.buffers.push(None);
        Ok(Value::Buffer(id))
    }

    pub(super) fn output(&mut self, op: ByteOp, args: &[Value]) -> Result<Option<Value>> {
        use ByteOp::*;
        use Value::{Buffer, Bytes, Int};
        let [Buffer(id), tail @ ..] = args else {
            return Err(Bad);
        };
        let slot = usize::from(*id);
        if op == BufferInit {
            let capacity = match tail {
                [] => 32,
                [length] => index(*length)?,
                _ => return Err(Bad),
            };
            if capacity > MAX_LEN {
                return Err(Error::Budget);
            }
            let entry = self.buffers.get_mut(slot).ok_or(Bad)?;
            if entry.is_some() {
                return Err(Bad);
            }
            // Defer backing allocation. A large requested initial capacity
            // cannot consume space unless actual bytes are written.
            *entry = Some(Vec::new());
            return Ok(None);
        }
        let length = self
            .buffers
            .get(slot)
            .and_then(Option::as_ref)
            .ok_or(Bad)?
            .len();
        match (op, tail) {
            (BufferWriteByte, [Int(n)]) => {
                if length >= MAX_LEN {
                    return Err(Error::Budget);
                }
                self.charge(1)?;
                self.buffers[slot].as_mut().ok_or(Bad)?.push(*n as u8);
            }
            (BufferWrite, [Bytes(_), ..]) => {
                let (source, range) = self.block(tail)?;
                if range.len() > MAX_LEN - length {
                    return Err(Error::Budget);
                }
                self.buffers[slot]
                    .as_mut()
                    .ok_or(Bad)?
                    .extend_from_slice(&self.bytes[source][range]);
            }
            (BufferArray, []) => {
                let index = self.byte_slot(length)?;
                self.bytes[usize::from(index)]
                    .extend_from_slice(self.buffers[slot].as_ref().ok_or(Bad)?);
                return Ok(Some(Bytes(index)));
            }
            (BufferSize, []) => return Ok(Some(Int(length as i32))),
            (BufferReset, []) => self.buffers[slot].as_mut().ok_or(Bad)?.clear(),
            // This in-memory class explicitly permits further calls after close.
            (BufferClose, []) => {}
            _ => return Err(Bad),
        }
        Ok(None)
    }
}
