//! An explicit inventory may already have seen a file's prefix while
//! reading a tar header. Keep its classification and any immutable library
//! extents, without holding reference to the temporary block.
use super::{Result, Telegram, TelegramDirectory, TelegramSectors, Window, library::Libraries};
use crate::profile::Kind;
use alloc::{string::String, vec::Vec};
use core::ops::Range;

impl<R: TelegramSectors> Window<R> {
    // Never look into a neighbouring, still unverified sector fragment.
    // This call cannot trigger I/O or change the block kept by the scan.
    fn resident(&self, range: Range<usize>) -> Option<&[u8]> {
        let (start, origin) = self.ready?;
        if self.failed.is_some()
            || range.start > range.end
            || range.start < start
            || range.end > self.size
            || range.end > start + super::BLOCK
        {
            return None;
        }
        self.block
            .get(origin + (range.start - start)..origin + (range.end - start))
    }
}

impl<R: TelegramSectors> TelegramDirectory<R> {
    /// Open the pinned archive and validate every live ORBIMG3 and ORBIMG4
    /// directory. Return counts in the same order as Telegram::inventory.
    /// No body is treated as verified merely because its metadata is valid.
    pub fn open_with_inventory(disk: R) -> core::result::Result<(Self, (usize, usize)), String> {
        let (dir, counts) = Self::scan_inventory(Window::open(disk)?)?;
        Ok((dir.required_files()?, counts))
    }

    pub(super) fn classify(
        bytes: &[u8],
        file: &Range<usize>,
        libraries: &mut Libraries,
    ) -> Result<Kind> {
        let kind = Telegram::kind(bytes)?;
        if let Kind::Library = kind {
            Self::library_prefix(bytes, file.len(), |addr, off, n, prot, unique| {
                libraries.remember(file.start, addr, off, n, prot, unique)
            })?;
        }
        Ok(kind)
    }

    pub(super) fn scan_inventory(
        window: Window<R>,
    ) -> core::result::Result<(Self, (usize, usize)), String> {
        let prefix =
            |file: &Range<usize>| file.start..file.end.min(file.start + Self::LIBRARY_PREFIX);
        let mut seen = Vec::new();
        let mut plans = Libraries::inventory();
        let mut dir = Self::scan_with(window, |window, file| {
            if let Some(bytes) = window.resident(prefix(&file)) {
                seen.try_reserve(1).map_err(|_| "profile memory")?;
                // Only non-empty bodies are reported, in strictly increasing
                // order. An overwritten record must not count, even on error.
                seen.push((file.start, Self::classify(bytes, &file, &mut plans)));
            }
            Ok(())
        })?;

        let (mut programs, mut libraries) = (0, 0);
        for file in dir.index.extents() {
            let kind = match seen.binary_search_by_key(&file.start, |pair| pair.0) {
                Ok(i) => seen[i].1?,
                Err(_) => Self::classify(&dir.window.span(prefix(&file))?, &file, &mut plans)?,
            };
            match kind {
                Kind::Program => {
                    dir.window.program(file)?;
                    programs += 1;
                }
                Kind::Library => libraries += 1,
                Kind::Data => {}
            }
        }
        plans.finish();
        dir.libraries = plans;
        Ok((dir, (programs, libraries)))
    }
}
