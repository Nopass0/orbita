//! Bounded metadata reads on the linked profile. The guest kernel only
//! reasons about pinned file intervals and access rights, never names,
//! symbols, version structures or records of the original file format.
use super::{Arc, ConsoleImage, Error, PIE_LOAD, Program, Result, Vec};
use core::ops::Range;

#[derive(Default)]
pub(super) struct Metadata([Option<Range<usize>>; 4]);

impl Metadata {
    pub(super) fn record(&mut self, range: Range<usize>, table: usize) -> bool {
        if range.end > table
            || self.0.iter().flatten().any(|other| {
                range.start < other.end && other.start < range.end
            })
        {
            return false;
        }
        let valid = match self.0.iter().position(Option::is_none) {
            Some(0) => range.len() == 28,
            Some(1) => range.len() == 10,
            Some(2) => range.len() == 16 && range.start.is_multiple_of(8),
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

    pub(super) fn complete(&self) -> Result<bool> {
        match self.0.iter().flatten().count() {
            0 => Ok(false),
            4 => Ok(true),
            _ => Err(Error::Format),
        }
    }

    pub(super) fn bytes(&self) -> usize {
        self.0.iter().flatten().map(Range::len).sum()
    }
}

/// A validated linked main. Only the owning version and borrowed, checked
/// spans are exposed. There is no conversion to a standalone console image.
pub struct LinkedImage<'a>(pub(super) ConsoleImage<'a>);

impl<'a> LinkedImage<'a> {
    pub(super) fn new(image: ConsoleImage<'a>, names: Metadata) -> Result<Self> {
        let first = image.program().regions().first().ok_or(Error::Layout)?;
        let (skip, data) = first.initial();
        if first.address() != PIE_LOAD || first.rights() != 1
            || names.0.iter().flatten().any(|item| {
                item.start < skip as usize || item.end > skip as usize + data.len()
            })
        {
            return Err(Error::Layout);
        }
        Ok(Self(image))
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
