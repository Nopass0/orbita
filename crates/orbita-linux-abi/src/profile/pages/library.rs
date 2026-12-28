//! Complete immutable load pages from one validated ORBIMG4 member.
use super::{BLOCK, Result, TelegramDirectory, TelegramSectors};
use crate::memory::PAGE;
use alloc::{borrow::Cow, vec::Vec};
use core::ops::Range;

#[derive(Clone, Copy)]
enum Origin {
    Virtual,
    File,
}

// The authenticated header scan gives every nonempty archive record a
// unique offset, even when a later name or link replaces it. This index
// belongs to the same window as the final directory and is never exported.
struct Load {
    member: usize,
    address: u32,
    offset: u32,
    bytes: u32,
    rights: u32,
    unique: bool,
}

impl Load {
    fn source(&self, pages: &Range<u64>, rights: u32, origin: Origin) -> Option<Range<usize>> {
        let base = match origin {
            Origin::Virtual => self.address,
            Origin::File if self.unique => self.offset,
            Origin::File => return None,
        } as u64;
        let delta = pages.start.checked_sub(base)?;
        if rights != self.rights || pages.end > base + self.bytes as u64 {
            return None;
        }
        // The shared parser bounded this entire file span by the *member*
        // length and enforced congruence of the file and virtual addresses.
        let start = self.offset as usize + delta as usize;
        Some(start..start + (pages.end - pages.start) as usize)
    }
}

#[derive(Default)]
pub(super) struct Libraries {
    loads: Vec<Load>,
    complete: bool,
}

impl Libraries {
    pub(super) fn inventory() -> Self {
        Self {
            loads: Vec::new(),
            complete: true,
        }
    }

    pub(super) fn remember(
        &mut self,
        member: usize,
        address: u32,
        offset: u32,
        bytes: u32,
        rights: u32,
        unique: bool,
    ) {
        // Bounded, optional acceleration. On pressure or a larger inventory,
        // just read the checked directory again on a subsequent miss.
        if self.loads.len() < 1024 && self.loads.try_reserve(1).is_ok() {
            self.loads.push(Load {
                member,
                address,
                offset,
                bytes,
                rights,
                unique,
            });
        } else {
            self.complete = false;
        }
    }

    #[cfg(feature = "demand-libraries")]
    pub(super) fn exact_file(&self, member: usize, pages: &Range<u64>, rights: u32) -> bool {
        self.source(member, pages, rights, Origin::File).is_some()
    }

    pub(super) fn finish(&mut self) {
        self.loads.sort_unstable_by_key(|r| r.member);
    }

    fn source(
        &self,
        member: usize,
        pages: &Range<u64>,
        rights: u32,
        origin: Origin,
    ) -> Option<Range<usize>> {
        let i = self.loads.partition_point(|r| r.member < member);
        self.loads[i..]
            .iter()
            .take_while(|r| r.member == member)
            .find_map(|r| r.source(pages, rights, origin))
    }
}

impl<R: TelegramSectors> TelegramDirectory<R> {
    /// Read up to 256 KiB in full 4 KiB pages of one ORBIMG4 library load.
    /// Offsets are virtual bytes before relocation. Rights must match the
    /// entire segment exactly (1 for R, 5 for RX). No BSS, gaps, partial
    /// pages, writable data or code from a different segment is returned.
    /// This checks bytes only, without publishing a mapping or entry point.
    pub fn library_pages(
        &mut self,
        path: &str,
        pages: Range<u64>,
        rights: u32,
    ) -> Result<Cow<'_, [u8]>> {
        self.read_library(path, pages, rights, Origin::Virtual)
    }

    /// Read immutable ORBIMG4 pages at file byte offsets, as specified for
    /// a private file mapping. The same limits and exact rights as
    /// [`Self::library_pages`] apply. A load sharing *any* file bytes with
    /// another load is ineligible, including aliases with writable loads.
    /// This does not reserve memory or grant access to a mapping.
    pub fn library_file_pages(
        &mut self,
        path: &str,
        pages: Range<u64>,
        rights: u32,
    ) -> Result<Cow<'_, [u8]>> {
        self.read_library(path, pages, rights, Origin::File)
    }

    fn read_library(
        &mut self,
        path: &str,
        pages: Range<u64>,
        rights: u32,
        origin: Origin,
    ) -> Result<Cow<'_, [u8]>> {
        if !matches!(rights, 1 | 5) {
            return Err("library rights");
        }
        if pages.start >= pages.end
            || pages.end - pages.start > BLOCK as u64
            || !pages.start.is_multiple_of(PAGE)
            || !pages.end.is_multiple_of(PAGE)
        {
            return Err("page range");
        }
        if let Some(reason) = self.window.failed {
            return Err(reason);
        }
        let file = self.index.file(path)?;
        let member = file.start;
        let mut source = self.libraries.source(member, &pages, rights, origin);
        // A complete inventory already settled this member. Reject a hole
        // or rights mismatch without reading any payload or evicting a slot.
        if source.is_none() && !self.libraries.complete {
            let end = file.end.min(member + Self::LIBRARY_PREFIX);
            let prefix = self.window.span(member..end)?;
            Self::library_prefix(
                &prefix,
                file.len(),
                |address, offset, bytes, rights_in_file, unique| {
                    let load = Load {
                        member,
                        address,
                        offset,
                        bytes,
                        rights: rights_in_file,
                        unique,
                    };
                    if let Some(range) = load.source(&pages, rights, origin) {
                        source = Some(range);
                    }
                },
            )?;
        }
        self.window
            .pages(member, source.ok_or("not immutable library pages")?)
    }
}
