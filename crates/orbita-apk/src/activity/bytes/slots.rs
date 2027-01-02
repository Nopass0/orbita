//! Primitive arrays cannot escape registers into fields, collections,
//! object arrays, or captures. At the event's slot ceiling a decoder may
//! reuse an unreachable byte[] or char[]. Work is charged anew every time.
use super::*;
use crate::dex::CharOp;

impl Budget {
    pub(in crate::activity) fn prepare_primitive(
        &mut self,
        op: Op,
        frame: &Frame,
        callers: &[Frame],
        outermost: bool,
    ) {
        self.reusable = None;
        if !outermost || self.slot_count() < SLOTS {
            return;
        }
        let bytes = match op {
            Op::NewBytes(..)
            | Op::Invoke {
                target: Call::Bytes(ByteOp::Encode(_) | ByteOp::BufferArray),
                ..
            } => true,
            Op::NewChars(..)
            | Op::Invoke {
                target: Call::Character(CharOp::ToChars | CharOp::ToArray),
                ..
            } => false,
            _ => return,
        };
        let mut slots = if bytes {
            self.bytes.len()
        } else {
            self.chars.len()
        };
        if slots == 0 {
            return;
        }
        let mut live = 0u16;
        for f in callers.iter().chain(core::iter::once(frame)) {
            for value in f.regs.iter().flatten().chain(f.result.iter()) {
                let id = match *value {
                    Value::Bytes(id) if bytes => id,
                    Value::Chars(id) if !bytes => id,
                    _ => continue,
                };
                if usize::from(id) >= slots {
                    return;
                }
                live |= 1 << id;
            }
        }
        while slots > 0 {
            slots -= 1;
            if live & (1 << slots) == 0 {
                self.reusable = Some(if bytes {
                    Value::Bytes(slots as u8)
                } else {
                    Value::Chars(slots as u8)
                });
                break;
            }
        }
    }

    pub(super) fn slot_count(&self) -> usize {
        self.bytes.len() + self.int_arrays.len() + self.chars.len()
    }

    fn reserve(&mut self, len: usize, reuse: bool) -> Result<()> {
        if (!reuse && self.slot_count() >= SLOTS) || len > MAX_LEN {
            return Err(Error::Budget);
        }
        self.charge(len)
    }

    pub(super) fn reserve_ints(&mut self, count: usize) -> Result<()> {
        self.reserve(
            count
                .checked_mul(core::mem::size_of::<i32>())
                .ok_or(Error::Budget)?,
            false,
        )
    }

    pub(super) fn byte_slot(&mut self, len: usize) -> Result<u8> {
        let previous = self.reusable.take();
        self.reserve(len, matches!(previous, Some(Value::Bytes(_))))?;
        if let Some(Value::Bytes(id)) = previous {
            self.bytes.get_mut(usize::from(id)).ok_or(Bad)?.clear();
            return Ok(id);
        }
        let id = self.bytes.len() as u8;
        self.bytes.push(Vec::with_capacity(len));
        Ok(id)
    }

    pub(in crate::activity) fn char_slot(&mut self, count: usize) -> Result<u8> {
        let previous = self.reusable.take();
        let len = count
            .checked_mul(core::mem::size_of::<u16>())
            .ok_or(Error::Budget)?;
        self.reserve(len, matches!(previous, Some(Value::Chars(_))))?;
        if let Some(Value::Chars(id)) = previous {
            self.chars.get_mut(usize::from(id)).ok_or(Bad)?.clear();
            return Ok(id);
        }
        let id = self.chars.len() as u8;
        self.chars.push(Vec::with_capacity(count));
        Ok(id)
    }
}
