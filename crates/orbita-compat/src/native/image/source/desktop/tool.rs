//! A single reviewed geometry with an interpreter suffix in a dedicated
//! data load. This is a constraint on a separate launch, never authority to
//! open a path. The caller must still check the file identity and imports.
use super::{AUX, Error, Gate, HEADER, Metadata, Plan, RECORD, REQUEST, Range, Result, Step, validate, word};

pub(super) const PROFILE: u32 = 6;
pub(super) const SPANS: usize = 5;
pub(super) const REPLY: usize = HEADER + SPANS * RECORD + 8;
const SIZE: usize = 9_678_384;
const USED: usize = REQUEST + 13 * AUX;
const TABLE: Range<usize> = 9_646_800..9_647_312;
const LITERAL: Range<usize> = 9_675_720..9_675_748;

// Relative address, file offset, initialized bytes, memory bytes. The
// common consumer checks page ownership, protection, the entire input
// range and entry. No fifth load may consume the padding in its neighbours.
const GEOMETRY: [[u32; 4]; SPANS] = [
    [0, 0, 0x267b60, 0x267b60],
    [0x268b80, 0x267b80, 0x67a630, 0x67a630],
    [0x8e41b0, 0x8e21b0, 0x51e80, 0x52e50],
    [0x937030, 0x934030, 0x4f70, 0x7164],
    [0x93f000, 0x939000, 5128, 5128],
];

impl Metadata {
    pub(in crate::native::image::source) fn trailing(
        &self, next: &Range<usize>, table: &Range<usize>,
    ) -> bool {
        self.0[0].as_ref().unwrap_or(next).start >= table.end
    }

    // Only an exact trailing literal selects this order. The hash (8
    // bytes), rows (512) and name suffix (294) stay in the first R load.
    // The pin, not any client-provided address, defines all four lengths.
    pub(in crate::native::image::source) fn record_tool(
        &mut self, range: Range<usize>, table: Range<usize>, size: usize, used: usize,
    ) -> bool {
        if size != SIZE || used != USED || table != TABLE {
            return false;
        }
        match (&self.0, &self.1) {
            ([None, None, None], None) if range == LITERAL => self.0[0] = Some(range),
            ([Some(_), None, None], None)
                if range.len() == 8 && range.start.is_multiple_of(4)
                    && range.start + 4192 + 294 <= GEOMETRY[0][2] as usize =>
            {
                self.1 = Some(range);
            }
            ([Some(_), None, None], Some(hash))
                if range.len() == 512 && range.start.is_multiple_of(8)
                    && range.end + 28 == hash.start =>
            {
                self.0[1] = Some(range);
            }
            ([Some(_), Some(_), None], Some(hash))
                if range.len() == 294 && range.start == hash.start + 4192 =>
            {
                self.0[2] = Some(range);
            }
            _ => return false,
        }
        true
    }
}

impl Gate {
    pub(super) fn tool_layout(self, size: usize, used: usize, reply: &[u8]) -> Result<Plan> {
        if self.step != Step::Done || size != SIZE || used != USED || self.input != used
            || reply.len() != REPLY || self.output != reply.len() || self.extra != Some(TABLE)
        {
            return Err(Error::Format);
        }
        let Metadata([Some(literal), Some(rows), Some(names)], Some(hash)) =
            self.desktop.ok_or(Error::Format)?
        else {
            return Err(Error::Format);
        };
        for (row, expected) in reply[HEADER..][..RECORD * SPANS].chunks_exact(RECORD).zip(GEOMETRY) {
            if !expected.iter().enumerate().all(|(i, &n)| word(row, 4 * i) == n) {
                return Err(Error::Layout);
            }
        }
        validate(size, used, reply, TABLE, [hash, rows], Some(names), super::GENERAL, Some(literal))
    }
}

#[cfg(test)]
mod tests;
