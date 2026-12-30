//! A signed BaseContext can keep one revocable version of its own APK.
//! No raw volume, file name lookup or permission to open another file.
use super::*;
use crate::signature::PageSeal;
use core::sync::atomic::{AtomicBool, Ordering};
use orbita_fs::{FileRangeView, FileVersionView};

pub(super) enum Selection {
    Resident(FileVersionView),
    Deferred(FileRangeView),
}

impl Selection {
    pub(super) fn size(&self) -> Result<usize> {
        match self {
            Self::Resident(view) => view.with_bytes(|b| b.len()),
            Self::Deferred(view) => view.checked_size(),
        }
        .map_err(|_| Error::Changed)
    }

    pub(super) fn read(&self, at: usize, out: &mut [u8]) -> Option<usize> {
        match self {
            Self::Resident(view) => view
                .with_bytes(|bytes| {
                    out.copy_from_slice(bytes.get(at..at.checked_add(out.len())?)?);
                    Some(out.len())
                })
                .ok()?,
            Self::Deferred(view) => {
                view.read_exact_at(at, out).ok()?;
                Some(out.len())
            }
        }
    }
}

pub(crate) struct ProbeFile {
    input: Selection,
    seal: PageSeal,
    installed: bool,
    registration: Option<FileVersionView>,
    failed: AtomicBool,
}

impl ProbeFile {
    pub(super) fn new(input: Selection, seal: PageSeal, installed: bool) -> Result<Self> {
        let file = Self {
            input,
            seal,
            installed,
            registration: None,
            failed: AtomicBool::new(false),
        };
        file.check()?;
        Ok(file)
    }

    pub(super) fn register(&mut self, record: FileVersionView) -> Result<()> {
        if self.installed || self.registered() {
            return Err(Error::Storage);
        }
        self.registration = Some(record);
        self.check()
    }

    pub(crate) fn registered(&self) -> bool {
        self.registration.is_some()
    }

    pub(crate) fn check(&self) -> Result<()> {
        if let Some(record) = &self.registration {
            record.with_bytes(|_| ()).map_err(|_| Error::Changed)?;
        }
        if self.failed.load(Ordering::Acquire) || self.input.size()? != self.seal.size() {
            return Err(Error::Changed);
        }
        Ok(())
    }

    pub(crate) fn installed_size(&self) -> Result<usize> {
        if !self.installed {
            return Err(Error::Storage);
        }
        self.check()?;
        Ok(self.seal.size())
    }

    // This private operation cannot be redirected to a second APK.
    // On a multi-page error even an already copied prefix is discarded.
    fn read_exact_at(&self, at: usize, out: &mut [u8]) -> Result<()> {
        let result = (|| {
            self.check()?;
            match &self.input {
                Selection::Resident(_) => {
                    self.input.read(at, out).ok_or(Error::Changed)?;
                }
                Selection::Deferred(_) => {
                    self.seal
                        .read_exact_at(at, out, |offset, page| self.input.read(offset, page))?;
                }
            }
            self.check()
        })();
        if result.is_err() {
            self.failed.store(true, Ordering::Release);
            out.fill(0);
        }
        result
    }

    // Resolve the real ZIP end record on the version which will back
    // BaseContext. Its signed offset may precede a ZIP comment. Do not
    // assume that the last four bytes of the file are the ZIP marker.
    pub(crate) fn confirm(&self) -> Result<()> {
        self.marker(self.seal.layout().eocd, *b"PK\x05\x06")
    }

    // Resolve the actual central directory once before issuing sourceDir.
    // A valid ZIP comment or prefix cannot redirect this offset.
    pub(crate) fn confirm_directory(&self) -> Result<()> {
        if !self.installed && !self.registered() {
            return Err(Error::Storage);
        }
        self.marker(self.seal.layout().central, *b"PK\x01\x02")
    }

    fn marker(&self, at: usize, expected: [u8; 4]) -> Result<()> {
        let mut actual = [0; 4];
        self.read_exact_at(at, &mut actual)?;
        if actual != expected {
            self.failed.store(true, Ordering::Release);
            return Err(Error::Changed);
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests;
