//! The wire plan and W^X checks are identical to the resident main.
//! Only the private edges and writable bytes are fetched during admission.
use super::{Arc, DesktopFile, Memory, PAGE, Range, Rc, Result, Segment, Version};
use crate::store::desktop::file::CHUNK;
use orbita_fs::FileSource;

impl Memory {
    pub(crate) fn map_desktop_file(
        &mut self,
        size: u64,
        version: Arc<dyn FileSource>,
        spans: impl ExactSizeIterator<Item = (u64, u64, u32, u64, Range<usize>)>,
    ) -> core::result::Result<u64, u64> {
        let file = DesktopFile::open(version).map_err(|e| e as u64)?;
        self.map_open_desktop_file(size, file, spans)
    }

    pub(crate) fn map_open_desktop_file(
        &mut self,
        size: u64,
        file: DesktopFile,
        spans: impl ExactSizeIterator<Item = (u64, u64, u32, u64, Range<usize>)>,
    ) -> core::result::Result<u64, u64> {
        self.map_desktop_checked(size, Version::File(Rc::new(file)), spans).map_err(|e| e as u64)
    }
}

impl Segment {
    pub(super) fn commit_file(&self, vm: &mut Memory, base: u64, source: &DesktopFile) -> Result<()> {
        let address = base + self.offset;
        let mut done = 0;
        if self.skip != 0 {
            let n = self.file.len().min((PAGE - self.skip) as usize);
            source.visit(self.file.start..self.file.start + n, self.skip as usize, |data| {
                vm.commit_image(address, PAGE, self.rights, data)
            })?;
            done = PAGE;
        }
        if let Some(e) = self.deferred() {
            done = e.pages.end as u64 - self.offset;
        }
        if done == self.length {
            return Ok(());
        }
        let mut pos = self.file.start + ((done - self.skip) as usize).min(self.file.len());
        while pos < self.file.end {
            let n = (self.file.end - pos).min(CHUNK);
            // Let the last commit zero a short initialized page and all BSS
            // in the final frames. Never read beyond this admitted span.
            let size = if pos + n == self.file.end { self.length - done } else { n as u64 };
            source.visit(pos..pos + n, 0, |data| {
                vm.commit_image(address + done, size, self.rights, data)
            })?;
            pos += n;
            done += size;
        }
        if done < self.length {
            vm.commit_image(address + done, self.length - done, self.rights, &[])?;
        }
        Ok(())
    }
}
