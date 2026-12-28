//! Lower D8 switch payloads to checked, direct branches. A table owns its
//! words exclusively, so the number of comparisons is bounded by the DEX
//! code-unit budget even when many switches reference the same bytes.
use super::{Bad, Op, Result, Vec};
use alloc::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Tables {
    // Disjoint [start, end) ranges in code units, never executable.
    ranges: BTreeMap<usize, usize>,
}

impl Tables {
    pub(super) fn code_end(&self, count: usize) -> usize {
        self.ranges
            .first_key_value()
            .map_or(count, |(&start, _)| start)
    }

    pub(super) fn lower(
        &mut self,
        words: &[u8],
        start: usize,
        packed: bool,
        register: u8,
        dest: impl Fn(i32) -> Result<u16>,
        ops: &mut Vec<Op>,
    ) -> Result<()> {
        let header = words.get(2 * start..2 * start + 4).ok_or(Bad)?;
        let kind = u16::from_le_bytes([header[0], header[1]]);
        let count = usize::from(u16::from_le_bytes([header[2], header[3]]));
        let expected = if packed { 0x0100 } else { 0x0200 };
        if !start.is_multiple_of(2) || count == 0 || kind != expected {
            return Err(Bad);
        }
        let keys = if packed { 1 } else { count };
        let end = start + 2 + 2 * (keys + count);
        let data = words.get(2 * start + 4..2 * end).ok_or(Bad)?;
        // Check before expansion. Only the last range starting before
        // this end could overlap if its predecessors are disjoint.
        if self
            .ranges
            .range(..end)
            .next_back()
            .is_some_and(|(_, &limit)| limit > start)
        {
            return Err(Bad);
        }
        self.ranges.insert(start, end);
        let (keys, jumps) = data.as_chunks::<4>().0.split_at(keys);
        let mut previous = None;
        for (i, &jump) in jumps.iter().enumerate() {
            let key = if packed {
                i32::from_le_bytes(keys[0])
                    .checked_add(i as i32)
                    .ok_or(Bad)?
            } else {
                i32::from_le_bytes(keys[i])
            };
            if previous.is_some_and(|last| key <= last) {
                return Err(Bad);
            }
            previous = Some(key);
            // Both formats use offsets from the switch opcode, not the
            // payload. Only the first comparison has a DEX address.
            ops.push(Op::Case {
                register,
                key,
                target: dest(i32::from_le_bytes(jump))?,
            });
        }
        Ok(())
    }

    pub(super) fn finish(self, mut at: usize, starts: &mut [u16], ops: &mut Vec<Op>) -> Result<()> {
        if self.ranges.is_empty() {
            return Ok(());
        }
        // An optional single NOP aligns the first payload. Neither that
        // word nor the table itself may be a target or a fallthrough.
        if matches!(ops.last(), Some(Op::Nop)) {
            starts[at - 1] = u16::MAX;
            ops.pop();
        }
        if !matches!(ops.last(), Some(Op::Return(_) | Op::Goto(_))) {
            return Err(Bad);
        }
        for (start, end) in self.ranges {
            if start != at {
                return Err(Bad);
            }
            at = end;
        }
        if at != starts.len() {
            return Err(Bad);
        }
        Ok(())
    }
}
