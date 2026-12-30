//! Read only the 512-byte sectors touched by a run of local headers.
//! Hints from the untrusted central directory never replace ZIP checks.
use super::{Bad, Error, Parts, Prefix, Result, Vec, long, short};

const SECTOR: usize = 512;
const WINDOW: usize = 16 * 1024;

pub(super) struct Headers<'p, F> {
    input: &'p mut Parts<F>,
    start: usize,
    data: Vec<u8>,
}

impl<'p, F> Headers<'p, F> {
    pub(super) fn new(input: &'p mut Parts<F>) -> Result<Self> {
        let mut data = Vec::new();
        data.try_reserve_exact(WINDOW).map_err(|_| Error::Limit)?;
        Ok(Self {
            input,
            start: 0,
            data,
        })
    }
}

// Each accepted hint advances by at least 31 bytes within the window.
// Malformed, backward, distant or overlapping records end the group.
// The normal directory walk validates the actual contents in all cases.
fn hint(entry: &[u8]) -> Option<(usize, usize, &[u8])> {
    if !entry.starts_with(b"PK\x01\x02") {
        return None;
    }
    let n = short(entry, 28).ok()?;
    if !(1..=crate::NAME_BYTES).contains(&n) {
        return None;
    }
    let len = 46 + n + short(entry, 30).ok()? + short(entry, 32).ok()?;
    let offset = long(entry, 42).ok()?;
    Some((offset, offset.checked_add(30 + n)?, entry.get(len..)?))
}

fn span(first: usize, mut end: usize, limit: usize, mut following: &[u8]) -> usize {
    let bound = (first + WINDOW).min(limit);
    let mut stop = end.next_multiple_of(SECTOR).min(limit);
    while let Some((at, next, tail)) = hint(following) {
        if at < end || at / SECTOR * SECTOR > stop || next > bound {
            break;
        }
        end = next;
        stop = end.next_multiple_of(SECTOR).min(limit);
        following = tail;
    }
    stop
}

impl<F: FnMut(usize, &mut [u8]) -> Option<usize>> Prefix for Headers<'_, F> {
    fn read<'a>(&'a mut self, offset: usize, scratch: &'a mut [u8]) -> Result<&'a [u8]> {
        self.input.read(offset, scratch)
    }

    fn member(&mut self, name: &str, offset: usize, entry: &[u8]) -> Result<()> {
        self.input.member(name, offset, entry)
    }

    fn local_header<'a>(
        &'a mut self,
        offset: usize,
        scratch: &'a mut [u8],
        following: &[u8],
    ) -> Result<&'a [u8]> {
        let end = offset
            .checked_add(scratch.len())
            .filter(|&n| n <= self.input.end)
            .ok_or(Bad)?;
        let loaded = self.start + self.data.len();
        if offset < self.start || end > loaded {
            let first = offset / SECTOR * SECTOR;
            let stop = span(first, end, self.input.end, following);
            if stop - first > WINDOW {
                return Err(Bad);
            }
            // An entry can straddle two windows. Keep the sector already
            // fetched at the end of the previous one, even on a short run.
            let keep = if self.start <= first && first < loaded {
                self.data.copy_within(first - self.start.., 0);
                loaded - first
            } else {
                0
            };
            self.data.resize(stop - first, 0);
            self.input.read(first + keep, &mut self.data[keep..])?;
            self.start = first;
        }
        Ok(&self.data[offset - self.start..end - self.start])
    }
}
