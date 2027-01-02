//! A signed BaseContext can keep one revocable version of its own APK.
//! No raw volume, file name lookup or permission to open another file.
use super::registration::Receipt;
use super::*;
use crate::signature::PageSeal;
use core::sync::atomic::{AtomicBool, Ordering};
use orbita_fs::{FileAccessWatch, FileRangeView, FileVersionView};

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

// Only the publication and review paths can issue a receipt. Retaining a
// path string cannot convert a source-only registration to an installation.
enum Binding {
    Detached,
    Registered(Receipt),
    Installed(FileAccessWatch),
}

pub(crate) struct ProbeFile {
    input: Selection,
    seal: PageSeal,
    binding: Binding,
    failed: AtomicBool,
}

// A single read-only MODE_PRIVATE namespace for one live installed
// application. No path lookup or write access is exposed to native code.
#[cfg(feature = "stream-launch")]
pub(crate) struct PrivateStore<'a> {
    file: &'a ProbeFile,
    values: alloc::collections::BTreeMap<String, crate::activity::preferences::Scalar>,
}

#[cfg(feature = "stream-launch")]
impl PrivateStore<'_> {
    pub(crate) fn flag(&self, key: &str, default: bool) -> Result<bool> {
        self.file.check()?;
        if !crate::activity::preferences::key(key) {
            return Err(Error::Storage);
        }
        let value = match self.values.get(key) {
            Some(crate::activity::preferences::Scalar::Flag(v)) => *v,
            None => default,
            Some(_) => return Err(Error::Framework),
        };
        self.file.check()?;
        Ok(value)
    }
}

impl ProbeFile {
    #[cfg(feature = "stream-launch")]
    pub(crate) fn private_store(
        &self,
        package: &str,
        digest: &[u8; 32],
        name: &str,
    ) -> Result<PrivateStore<'_>> {
        self.check()?;
        let Binding::Registered(receipt) = &self.binding else {
            return Err(Error::Storage);
        };
        let values = receipt.settings()?.store(package, digest, name)?;
        self.check()?;
        Ok(PrivateStore { file: self, values })
    }

    pub(super) fn new(
        input: Selection,
        seal: PageSeal,
        private: Option<FileAccessWatch>,
    ) -> Result<Self> {
        let file = Self {
            input,
            seal,
            binding: private.map_or(Binding::Detached, Binding::Installed),
            failed: AtomicBool::new(false),
        };
        file.check()?;
        Ok(file)
    }

    pub(super) fn register(&mut self, record: Receipt) -> Result<()> {
        if !matches!(self.binding, Binding::Detached) {
            return Err(Error::Storage);
        }
        self.binding = Binding::Registered(record);
        self.check()
    }

    pub(crate) fn registered(&self) -> bool {
        matches!(self.binding, Binding::Registered(_))
    }

    pub(crate) fn installed_reference(&self) -> bool {
        matches!(&self.binding, Binding::Registered(receipt) if receipt.installed())
    }

    pub(crate) fn check(&self) -> Result<()> {
        match &self.binding {
            Binding::Detached => (),
            Binding::Registered(record) => record.check()?,
            Binding::Installed(private) => private.check().map_err(|_| Error::Changed)?,
        }
        if self.failed.load(Ordering::Acquire) || self.input.size()? != self.seal.size() {
            return Err(Error::Changed);
        }
        Ok(())
    }

    pub(crate) fn installed_size(&self) -> Result<usize> {
        if !matches!(self.binding, Binding::Installed(_)) && !self.installed_reference() {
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

    // No file name lookup. Both calls resolve offsets indexed on this
    // very same authenticated ZIP. Stop at the first failed page.
    #[cfg(feature = "stream-launch")]
    pub(crate) fn provider_resource(
        &self,
        index: &orbita_zip::AndroidProviderFiles,
        path: Option<&str>,
    ) -> Result<Vec<u8>> {
        self.installed_size()?;
        let mut failure = None;
        let read = |at, out: &mut [u8]| {
            if failure.is_some() {
                return None;
            }
            if let Err(error) = self.read_exact_at(at, out) {
                failure = Some(error);
                return None;
            }
            Some(out.len())
        };
        let result = match path {
            Some(name) => index.xml(name, read),
            None => index.table(read),
        };
        if let Some(error) = failure {
            return Err(error);
        }
        self.check()?;
        Ok(result?)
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
        if matches!(self.binding, Binding::Detached) {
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
