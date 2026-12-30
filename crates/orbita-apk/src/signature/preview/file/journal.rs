//! A preview only reads the fields needed by the ZIP and signature parsers.
//! Group the exact byte ranges by page so they can be authenticated again
//! during the single forward pass, without retaining the original data.
use super::{Error, Result, Sha256, TRANSFER, Vec};
use sha2::Digest;

// 32,768 ZIP32 records with at most one local header and descriptor each.
// The remaining requests cover the directory (64 transfers), manifest,
// EOCD search and signature block. Each request touches at most two pages.
const READS: usize = 2 * 32_768 + 128;
const UNSEEN: u16 = u16::MAX;
const _: () = assert!(TRANSFER == 1 << 16);

#[derive(Default)]
struct Page {
    ranges: Vec<(u16, u16)>,
    hash: Sha256,
}

pub(super) struct Journal {
    size: usize,
    slots: Vec<u16>,
    pages: Vec<Page>,
    reads: usize,
}

impl Journal {
    pub(super) fn new(size: usize) -> Result<Self> {
        let count = size.div_ceil(TRANSFER);
        if count >= UNSEEN as usize {
            return Err(Error::Limit);
        }
        let mut slots = Vec::new();
        slots.try_reserve_exact(count).map_err(|_| Error::Limit)?;
        slots.resize(count, UNSEEN);
        Ok(Self {
            size,
            slots,
            pages: Vec::new(),
            reads: READS,
        })
    }

    pub(super) fn record(&mut self, mut at: usize, mut input: &[u8]) -> Result<()> {
        if input.is_empty()
            || input.len() > TRANSFER
            || at
                .checked_add(input.len())
                .is_none_or(|end| end > self.size)
        {
            return Err(Error::Storage);
        }
        self.reads = self.reads.checked_sub(1).ok_or(Error::Limit)?;
        while !input.is_empty() {
            let slot = self.slots.get_mut(at / TRANSFER).ok_or(Error::Storage)?;
            if *slot == UNSEEN {
                self.pages.try_reserve(1).map_err(|_| Error::Limit)?;
                *slot = self.pages.len() as u16;
                self.pages.push(Page::default());
            }
            let page = &mut self.pages[*slot as usize];
            let start = at % TRANSFER;
            let n = input.len().min(TRANSFER - start);
            // Store length minus one so a complete 64 KiB page fits.
            page.ranges.try_reserve(1).map_err(|_| Error::Limit)?;
            page.ranges.push((start as u16, (n - 1) as u16));
            page.hash.update(&input[..n]);
            input = &input[n..];
            at += n;
        }
        Ok(())
    }

    pub(super) fn check(&mut self, index: usize, bytes: &[u8]) -> Result<()> {
        let slot = *self.slots.get(index).ok_or(Error::Storage)?;
        if slot == UNSEEN {
            return Ok(());
        }
        let page = &mut self.pages[slot as usize];
        let mut observed = Sha256::new();
        // Replay duplicates and overlapping reads in their original order.
        // Reading the same offset twice with different contents must fail.
        for &(start, last) in &page.ranges {
            let first = usize::from(start);
            let end = first + usize::from(last) + 1;
            observed.update(bytes.get(first..end).ok_or(Error::Changed)?);
        }
        if observed.finalize() != core::mem::take(&mut page.hash).finalize() {
            return Err(Error::Changed);
        }
        page.ranges = Vec::new();
        Ok(())
    }
}
