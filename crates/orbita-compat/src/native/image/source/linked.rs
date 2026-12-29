//! Bounded metadata reads on the linked profile. The guest kernel only
//! reasons about pinned file intervals and access rights, never names,
//! symbols, version structures or records of the original file format.
use super::{Arc, ConsoleImage, Error, PIE_LOAD, Program, Result, Vec};
use core::ops::Range;

#[derive(Default)]
pub(super) struct Metadata([Option<Range<usize>>; 4]);

impl Metadata {
    pub(super) fn record(&mut self, range: Range<usize>, table: Range<usize>) -> bool {
        let trailing = cfg!(feature = "source-window") && self.0[0].is_none()
            && range.len() == 28 && range.start >= table.end;
        if (!trailing && range.end > table.start)
            || self.0.iter().flatten().any(|other| {
                range.start < other.end && other.start < range.end
            })
        {
            return false;
        }
        let valid = match self.0.iter().position(Option::is_none) {
            Some(0) => range.len() == 28,
            Some(1) => range.len() == 10
                || cfg!(feature = "source-catalog") && (32..=3584).contains(&range.len()),
            Some(2) => self.0[1].as_ref().is_some_and(|name| name.len() == 10)
                && range.len() == 16 && range.start.is_multiple_of(8),
            Some(3) => {
                self.0[2].as_ref().is_some_and(|header| header.end == range.start)
                    && (16..=1024).contains(&range.len()) && range.len().is_multiple_of(16)
            }
            _ => false,
        };
        if !valid {
            return false;
        }
        let Some(slot) = self.0.iter_mut().find(|slot| slot.is_none()) else { return false };
        *slot = Some(range);
        true
    }

    // Only a successful read of the exact metadata shape enables its
    // matching profile. No ID becomes a guest-supplied pathname.
    pub(super) fn complete(&self, profile: u32) -> Result<u16> {
        match self.0.iter().flatten().count() {
            0 => Ok(0),
            4 if profile == 2 => Ok(1),
            #[cfg(feature = "source-catalog")]
            2 if self.0[1].as_ref().is_some_and(|span| span.len() >= 32)
                && profile & 0xff == 3 => {
                let mask = profile >> 8;
                let known = if cfg!(feature = "source-window") { 0xffff } else { 0xfff };
                if mask > known || mask & 1 == 0 || mask == 1 {
                    return Err(Error::Format);
                }
                Ok(mask as u16)
            }
            _ => Err(Error::Format),
        }
    }

    pub(super) fn bytes(&self) -> usize {
        self.0.iter().flatten().map(Range::len).sum()
    }
}

// Called only after validate_plan has checked ordering, file bounds, the
// selected version and all address/permission pairs. The trailing literal
// is data. It cannot select the linker or grant rights to another mapping.
fn trailing_literal(reply: &[u8], table_end: usize, literal: &Range<usize>) -> bool {
    use super::{HEADER, RECORD, word};
    if !cfg!(feature = "source-window") || literal.len() != 28
        || reply.len() != HEADER + 5 * RECORD
    {
        return false;
    }
    let rows = &reply[HEADER..];
    let mut rights = rows.chunks_exact(RECORD).map(|row| word(row, 16));
    if !rights.by_ref().eq([4, 5, 6, 6, 6]) {
        return false;
    }
    let last = &rows[4 * RECORD..];
    let offset = word(last, 4) as usize;
    let stored = word(last, 8);
    table_end <= offset && stored == word(last, 12) && offset <= literal.start
        && literal.end <= offset + stored as usize
}

/// A validated linked main. Only the owning version and borrowed, checked
/// spans are exposed. There is no conversion to a standalone console image.
pub struct LinkedImage<'a>(pub(super) ConsoleImage<'a>, u16);

impl<'a> LinkedImage<'a> {
    pub(super) fn new(
        image: ConsoleImage<'a>, names: Metadata, imports: u16, reply: &[u8], table: Range<usize>,
    ) -> Result<Self> {
        let first = image.program().regions().first().ok_or(Error::Layout)?;
        let (skip, data) = first.initial();
        if first.address() != PIE_LOAD || first.rights() != 1
            || names.0.iter().enumerate().any(|(slot, field)| {
                field.as_ref().is_some_and(|item| {
                    if item.start >= table.end {
                        slot != 0 || imports <= 1 || !trailing_literal(reply, table.end, item)
                    } else {
                        item.start < skip as usize || item.end > skip as usize + data.len()
                    }
                })
            })
        {
            return Err(Error::Layout);
        }
        Ok(Self(image, imports))
    }

    /// Direct system component IDs from the pinned reader. Bit zero
    /// identifies libc and is mandatory. This grants no disk authority.
    pub fn imports(&self) -> u16 {
        self.1
    }

    /// The reader's immutable original. Never replace it with a new open.
    pub fn version(&self) -> Arc<Vec<u8>> {
        self.0.version()
    }

    /// Read-only mapping plan, still tied to the admitted file.
    pub fn program(&self) -> &Program<'a> {
        self.0.program()
    }

    /// Bias of every address in the checked plan before final placement.
    pub fn origin(&self) -> u64 {
        PIE_LOAD
    }

    /// Checked startup table address and number of entries.
    pub fn auxiliary(&self) -> (u64, u64) {
        self.0.program().phdr.expect("linked profile requires an auxiliary table")
    }
}
