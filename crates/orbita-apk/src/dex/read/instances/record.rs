//! A final three-long value object. The constructor consumes full adjacent
//! pairs, calls Object exactly once, and initializes all three distinct fields.
//! Its only queries are pure comparisons. No call, callback or handle escapes.
use super::*;

impl Check<'_> {
    fn record_slot(&self, class: u8, field: u16) -> Result<u8> {
        match self.field(field)? {
            Field::MemberLong(id, slot @ 0..=2) if id == class => Ok(slot),
            _ => Err(Bad),
        }
    }

    pub(super) fn record(&self, class: u8, result: InstanceResult, ops: &[Op]) -> Result<()> {
        let this = self.receiver()?;
        if self
            .fields
            .iter()
            .filter(|f| matches!(f, Field::MemberLong(id,_) if *id == class))
            .count()
            != 3
        {
            return Err(Bad);
        }
        if result == InstanceResult::RecordInit {
            let [
                Op::Invoke {
                    target: Call::ObjectInit,
                    argc: 1,
                    args,
                },
                stores @ ..,
                Op::Return(None),
            ] = ops
            else {
                return Err(Bad);
            };
            if self.params != 7
                || args[0] != this
                || stores.len() != 3
                || !matches!(self.code.first(), Some(0x70 | 0x76))
            {
                return Err(Bad);
            }
            let mut fields = 0u8;
            let mut arguments = 0u8;
            for &store in stores {
                let Op::Field {
                    store: true,
                    register,
                    actor,
                    field,
                } = store
                else {
                    return Err(Bad);
                };
                if actor != this || !matches!(register.checked_sub(this), Some(1 | 3 | 5)) {
                    return Err(Bad);
                }
                arguments |= 1 << (register - this);
                fields |= 1 << self.record_slot(class, field)?;
            }
            return if fields == 7 && arguments == 0b0101010 {
                Ok(())
            } else {
                Err(Bad)
            };
        }

        if result != InstanceResult::Boolean || self.params != 1 || !(1..=64).contains(&ops.len()) {
            return Err(Bad);
        }
        // Incoming masks contain low words of intact long pairs and
        // initialized int words. Preserve only facts shared by all paths.
        let mut incoming = alloc::vec![None; ops.len()];
        incoming[0] = Some((0u64, 0u64, 0u64, true));
        for (pc, &op) in ops.iter().enumerate() {
            let (mut wide, mut ints, mut flags, mut receiver) = incoming[pc].ok_or(Bad)?;
            let dest = match op {
                Op::Field {
                    store: false,
                    register,
                    actor,
                    field,
                } if actor == this && receiver => {
                    self.record_slot(class, field)?;
                    Some((register, true))
                }
                Op::Long(Long::Const(dst, _)) => Some((dst, true)),
                Op::Long(Long::Compare(dst, x, y))
                    if wide & (1 << x) != 0 && wide & (1 << y) != 0 =>
                {
                    Some((dst, false))
                }
                Op::Const(dst, 0 | 1) => Some((dst, false)),
                Op::If {
                    left, right: None, ..
                } if ints & (1 << left) != 0 => None,
                Op::Goto(_) => None,
                Op::Return(Some(r)) if flags & (1 << r) != 0 => continue,
                _ => return Err(Bad),
            };
            if let Some((dst, pair)) = dest {
                let words = if pair { 3u64 } else { 1 } << dst;
                if words >> self.registers != 0 {
                    return Err(Bad);
                }
                receiver &= words & (1 << this) == 0;
                flags &= !words;
                if matches!(op, Op::Const(..)) {
                    flags |= 1 << dst;
                }
                ints &= !words;
                wide &= !(words | words >> 1);
                if pair {
                    wide |= 1 << dst;
                } else {
                    ints |= 1 << dst;
                }
            }
            let mut merge = |to: usize| -> Result<()> {
                if to <= pc {
                    return Err(Bad);
                }
                let state = incoming
                    .get_mut(to)
                    .ok_or(Bad)?
                    .get_or_insert((wide, ints, flags, receiver));
                state.0 &= wide;
                state.1 &= ints;
                state.2 &= flags;
                state.3 &= receiver;
                Ok(())
            };
            if let Some(branch) = op.branch_target() {
                merge(usize::from(branch))?;
            }
            if !matches!(op, Op::Goto(_)) {
                merge(pc + 1)?;
            }
        }
        Ok(())
    }
}
