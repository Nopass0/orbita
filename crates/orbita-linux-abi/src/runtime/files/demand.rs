//! Resolve an authenticated member only while the user root is stopped.
//! No device call is made under a trap, and no pointer crosses a user entry.
use super::{Bytes, Machine, Result};
use crate::context::MAP_BASE;

impl Machine<'_> {
    pub(super) fn demand_read(
        &mut self,
        fd: i32,
        at: u64,
        start: usize,
        requested: u64,
    ) -> Result<Option<usize>> {
        if self.fs.pending.files.is_empty()
            && !cfg!(all(feature = "source-widget-file", not(target_os = "orbita")))
        {
            return Ok(None);
        }
        // read/pread already checked the descriptor mode, including O_PATH.
        let d = self.fds.get(&fd).ok_or(9)?;
        if d.desktop.is_some() || d.proc_data.is_some() || d.memfd.is_some() || d.audio.is_some() {
            return Ok(None);
        }
        let key = d.current_path();
        let size = requested.min(super::MAX_IO as u64) as usize;
        #[cfg(all(feature = "source-widget-file", not(target_os = "orbita")))]
        if let Some(resources) = &self.fs.resources
            && resources.is_widget(&key)
        {
            let bytes = resources.widget_file(&self.fs, start, size)?;
            self.vm.write(at, &bytes)?;
            return Ok(Some(bytes.len()));
        }
        let Some(member) = self.fs.pending.files.get(key.as_ref()) else {
            return Ok(None);
        };
        #[cfg(all(feature = "source-origin", not(target_os = "orbita")))]
        if let Some(resources) = &self.fs.resources
            && let Some(n) = resources.read_archive(
                &self.fs,
                self.resource_access.as_ref(),
                &key,
                member,
                (start, requested),
                |bytes| self.vm.write(at, bytes),
            )?
        {
            return Ok(Some(n));
        }
        let bytes = member.read(start, size)?;
        self.vm.write(at, &bytes)?;
        Ok(Some(bytes.len()))
    }

    pub(in crate::runtime) fn demand_mapping(
        &mut self,
        fd: i32,
        offset: u64,
        len: u64,
        rights: u64,
        flags: u64,
        hint: u64,
    ) -> Result<Option<Bytes>> {
        if flags & 32 != 0 || self.fs.pending.files.is_empty() {
            return Ok(None);
        }
        let desc = self.fd(fd)?;
        if desc.desktop.is_some() || desc.proc_data.is_some() || desc.memfd.is_some() || desc.audio.is_some() {
            return Ok(None);
        }
        let path = desc.current_path();
        let Some(file) = self.fs.pending.files.get(path.as_ref()) else {
            return Ok(None);
        };
        let mode = desc.status();
        if mode & 0x20_0000 != 0 {
            return Err(9);
        }
        if !matches!(mode & 3, 0 | 2) {
            return Err(13);
        }
        #[cfg(all(feature = "source-resources", not(target_os = "orbita")))]
        if self.fs.data_file(path.as_ref()) {
            let bytes = file.len as u64;
            let end = offset.checked_add(len).ok_or(22)?;
            let kind = flags & 3;
            if !matches!(kind, 1 | 2) || rights != 1 || offset >= bytes
                || end > crate::memory::up(bytes).ok_or(22)?
                || kind == 1 && (self.vm.slot() != 0 || (hint != 0 && hint < MAP_BASE))
            {
                return Err(13);
            }
            #[cfg(feature = "source-resource-reuse")]
            if offset == 0 && end >= bytes && bytes > crate::memory::PAGE {
                let data = self.fs.resources.as_ref().ok_or(13)?;
                return data.full_mapping(
                    &self.fs, self.resource_access.as_ref(), path.as_ref(), file,
                ).map(Some);
            }
            // Clip the last page to EOF. The ordinary mmap path zero-fills
            // its tail and permanently seals this mapping against execution.
            return file.pages(offset, end.min(bytes) - offset, 1)?.map(Some).ok_or(13);
        }
        // Exactly one immutable, unaliased LOAD. Any other request uses
        // the full, checked file and the original mapping policy. A source
        // error propagates before writeback or destructive MAP_FIXED edits.
        if flags & 3 == 2
            && flags & 0x100000 == 0
            && matches!(rights, 1 | 5)
            && (hint == 0 || hint >= MAP_BASE)
            && self.vm.slot() == 0
            && let Some(data) = file.pages(offset, len, rights as u32)?
        {
            return Ok(Some(data));
        }
        let key = path.into_owned();
        self.fs.promote(&key)?;
        Ok(None)
    }
}

#[cfg(all(test, not(target_os = "orbita")))]
mod tests;
