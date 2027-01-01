//! A deferred file has a stable archive identity and length, never a
//! dereferenceable slice. A name change cannot redirect an authenticated read.
use super::{Bytes, Result, Store};
use alloc::{collections::BTreeMap, rc::Rc, string::String, vec::Vec};
use core::{cell::OnceCell, ops::Range};

#[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
#[derive(Clone, Copy)]
pub(crate) struct Installed {
    #[cfg(feature = "demand-block")]
    pub(crate) first_page: u64,
    pub(crate) hardware: Option<u64>,
    pub(crate) rights: u32,
    pub(crate) pages: u64,
    pub(crate) publish_ns: u64,
    pub(crate) fault_ns: u64,
    #[cfg(all(feature = "demand-reuse", not(target_os = "orbita")))]
    pub(crate) reused: bool,
}

#[cfg(all(feature = "source-reexec", not(target_os = "orbita")))]
mod selected;
#[cfg(all(feature = "source-reexec", not(target_os = "orbita")))]
use selected::Selected;

pub(crate) trait Reader {
    #[cfg(all(any(feature = "source-reexec", feature = "source-crashpad"), not(target_os = "orbita")))]
    fn owns_source(&self, _source: &alloc::sync::Arc<dyn orbita_fs::FileSource>) -> bool { false }
    #[cfg(all(feature = "source-index-reads", not(target_os = "orbita")))]
    fn index_reads(&self) -> Option<super::desktop::index::reads::Report> { None }
    #[cfg(all(feature = "source-index-reads", not(target_os = "orbita")))]
    fn index_promoted(&self, _bytes: usize) {}
    // Cumulative device wait nanoseconds and successful 512-byte reads.
    // In-memory snapshots never wait for storage.
    fn io_usage(&self) -> Option<(u64, u64)> { Some((0, 0)) }
    // A sealed standalone library with one whole-file pin cannot expose
    // even its first byte until the complete input has been authenticated.
    #[cfg(all(any(feature = "source-widget", feature = "source-origin"), not(target_os = "orbita")))]
    fn whole_on_read(&self) -> bool { false }
    fn failed(&self) -> bool;
    #[cfg(all(feature = "source-rx32", not(target_os = "orbita")))]
    fn original_rx(&self, _offset: usize) -> bool { false }
    #[cfg(all(feature = "launch-groups", not(target_os = "orbita")))]
    fn group_probe(&self) -> Option<&crate::runtime::GroupProbe> { None }
    // The original desktop executable is a range-only file. Never flatten
    // it during exec, shared mappings, link promotion or fallback reads.
    #[cfg(all(feature = "source-desktop-disk", not(target_os = "orbita")))]
    fn allows_full(&self) -> bool { true }
    #[cfg(all(feature = "demand-window512", not(target_os = "orbita")))]
    fn finish_window(&self) -> bool { false }
    // Only an explicit authenticated provider may exceed the ordinary 16-page group.
    #[cfg(all(feature = "demand-block", not(any(feature = "tools", target_os = "orbita"))))]
    fn use_full_block(&self) -> bool { false }
    // A single digest block containing this complete page. No sector access.
    #[cfg(all(feature = "demand-cluster", not(target_os = "orbita")))]
    fn primary_block(&self, _name: &str, _offset: usize) -> Option<Range<usize>> {
        None
    }
    #[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
    fn installed_primary(&self, _completed: Installed) {}
    // The visitor may publish the bytes synchronously, but cannot retain
    // the slice. None is permitted only before a read or an installation.
    #[cfg(all(feature = "demand-borrow", not(any(feature = "tools", target_os = "orbita"))))]
    fn visit_primary(
        &self,
        _name: &str,
        _range: Range<usize>,
        _install: &mut dyn FnMut(&[u8]) -> Result<u64>,
    ) -> Result<Option<u64>> {
        Ok(None)
    }

    #[cfg(all(feature = "source-r128", not(any(feature = "tools", target_os = "orbita"))))]
    fn visit_primary_window(
        &self, _range: Range<usize>, _rights: u32, _install: &mut dyn FnMut(&[u8]) -> Result<u64>,
    ) -> Result<Option<u64>> {
        Ok(None)
    }

    // Cached content must belong to the same stopped owner as fresh reads.
    fn authorized(&self) -> bool {
        !self.failed()
    }

    // None means ineligible for the immutable mapping shortcut. A device
    // failure is always an error, including after a successful first block.
    fn load(&self, name: &str, range: Range<usize>, rights: Option<u32>)
    -> Result<Option<Vec<u8>>>;
}

pub(crate) struct Member {
    name: String,
    pub(crate) len: usize,
    reader: Rc<dyn Reader>,
    ready: OnceCell<Bytes>,
}

impl Member {
    #[cfg(all(feature = "source-widget-file", not(target_os = "orbita")))]
    pub(crate) fn owns_cached(&self, bytes: &Bytes) -> bool {
        self.ready.get().is_some_and(|v| Rc::ptr_eq(v, bytes))
    }

    #[cfg(all(any(feature = "source-reexec", feature = "source-crashpad"), not(target_os = "orbita")))]
    pub(crate) fn owns_source(&self, source: &alloc::sync::Arc<dyn orbita_fs::FileSource>) -> bool {
        self.ready.get().is_none() && self.reader.owns_source(source)
    }

    #[cfg(all(feature = "source-rx32", not(target_os = "orbita")))]
    pub(crate) fn original_rx(&self, offset: usize) -> bool {
        self.reader.original_rx(offset)
    }

    #[cfg(all(feature = "launch-groups", not(target_os = "orbita")))]
    pub(crate) fn group_probe(&self) -> Option<&crate::runtime::GroupProbe> {
        self.reader.group_probe()
    }

    #[cfg(all(not(target_os = "orbita"), any(
        feature = "source-resource-reuse", all(feature = "source-origin", not(feature = "tools"))
    )))]
    pub(crate) fn bound_to(&self, name: &str, reader: &Rc<dyn Reader>) -> bool {
        self.name == name && self.ready.get().is_none() && Rc::ptr_eq(&self.reader, reader)
    }

    // Observe the actual validated allocation. Never fetch a pending input
    // or reauthorize a descriptor from the diagnostic path.
    #[cfg(all(feature = "source-origin-addon", feature = "source-key-proof", not(any(feature = "tools", target_os = "orbita"))))]
    pub(crate) fn complete_image(&self) -> Option<&Bytes> {
        self.ready.get()
    }

    pub(crate) fn new(name: String, len: usize, reader: Rc<dyn Reader>) -> Self {
        Self {
            name,
            len,
            reader,
            ready: OnceCell::new(),
        }
    }

    #[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
    pub(crate) fn installed_primary(&self, completed: Installed) {
        self.reader.installed_primary(completed);
    }

    #[cfg(all(feature = "demand-block", not(any(feature = "tools", target_os = "orbita"))))]
    pub(crate) fn use_full_block(&self) -> bool {
        self.reader.use_full_block()
    }

    #[cfg(all(feature = "demand-cluster", not(target_os = "orbita")))]
    pub(crate) fn primary_block(&self, offset: usize) -> Option<Range<usize>> {
        self.reader.primary_block(&self.name, offset)
    }

    #[cfg(all(feature = "demand-primary", not(any(feature = "tools", target_os = "orbita"))))]
    pub(crate) fn primary_authorized(&self) -> bool {
        self.reader.authorized()
    }

    pub(crate) fn full(&self) -> Result<Bytes> {
        #[cfg(all(feature = "source-desktop-disk", not(target_os = "orbita")))]
        if !self.reader.allows_full() {
            return Err(13);
        }
        if !self.reader.authorized() {
            return Err(5);
        }
        if let Some(file) = self.ready.get() {
            return Ok(file.clone());
        }
        let bytes = self.reader.load(&self.name, 0..self.len, None)?.ok_or(5)?;
        if bytes.len() != self.len {
            return Err(5);
        }
        let file: Bytes = Rc::new(bytes.into());
        self.ready.set(file.clone()).map_err(|_| 5)?;
        #[cfg(all(feature = "source-index-reads", not(target_os = "orbita")))]
        self.reader.index_promoted(self.len);
        Ok(file)
    }

    pub(crate) fn read(&self, start: usize, size: usize) -> Result<Vec<u8>> {
        let start = start.min(self.len);
        let end = start + size.min(self.len - start);
        #[cfg(all(any(feature = "source-widget", feature = "source-origin"), not(target_os = "orbita")))]
        if self.reader.whole_on_read() {
            if start == end { return Ok(Vec::new()); }
            if self.ready.get().is_none() { self.full()?; }
        }
        if let Some(file) = self.ready.get() {
            if !self.reader.authorized() {
                return Err(5);
            }
            let mut part = Vec::new();
            part.try_reserve_exact(end - start).map_err(|_| 12)?;
            part.extend_from_slice(&file[start..end]);
            return Ok(part);
        }
        self.reader.load(&self.name, start..end, None)?.ok_or(5)
    }

    #[cfg(all(feature = "demand-borrow", not(any(feature = "tools", target_os = "orbita"))))]
    pub(crate) fn visit_primary(
        &self,
        range: Range<usize>,
        install: &mut dyn FnMut(&[u8]) -> Result<u64>,
    ) -> Result<Option<u64>> {
        if range.is_empty() || range.end > self.len || !self.reader.authorized() {
            return Err(5);
        }
        // Keep the usual stable full-object path once materialized.
        if self.ready.get().is_some() {
            return Ok(None);
        }
        self.reader.visit_primary(&self.name, range, install)
    }

    #[cfg(all(feature = "source-r128", not(any(feature = "tools", target_os = "orbita"))))]
    pub(crate) fn visit_primary_window(
        &self, range: Range<usize>, rights: u32, install: &mut dyn FnMut(&[u8]) -> Result<u64>,
    ) -> Result<Option<u64>> {
        let cached = cfg!(feature = "source-cache-r256") && rights == 1 && range.len() == 256 << 10;
        if (!cached && range.len() != 128 << 10) || range.end > self.len || !self.reader.authorized() {
            return Err(5);
        }
        if self.ready.get().is_some() {
            return Ok(None);
        }
        self.reader.visit_primary_window(range, rights, install)
    }

    pub(crate) fn pages(&self, start: u64, len: u64, rights: u32) -> Result<Option<Bytes>> {
        let Some(end) = start.checked_add(len).filter(|&end| end <= self.len as u64) else {
            return Ok(None);
        };
        if self.ready.get().is_some() {
            // Reuse the one full object through the normal mapping path.
            return Ok(None);
        }
        let bounds = start as usize..end as usize;
        Ok(self
            .reader
            .load(&self.name, bounds, Some(rights))?
            .map(|b| Rc::new(b.into())))
    }
}

#[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
pub(crate) struct Primary {
    pub(crate) image: crate::image::Image,
    pub(crate) file: Rc<Member>,
    pub(crate) suffix: Vec<u8>,
    pub(crate) rx_tail: Option<Vec<u8>>,
}

#[derive(Clone, Default)]
pub(crate) struct Pending {
    #[cfg(all(feature = "source-reexec", not(target_os = "orbita")))]
    pub(crate) selected: Option<Rc<Selected>>,
    #[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
    pub(crate) primary: Option<Rc<Primary>>,
    pub(crate) files: BTreeMap<String, Rc<Member>>,
    // Keep the health check independent of namespace operations and of
    // the lifetime of any one file descriptor in a forked process.
    pub(crate) owner: Option<Rc<dyn Reader>>,
    #[cfg(all(feature = "source-origin", not(target_os = "orbita")))]
    pub(crate) origin: Option<Rc<dyn Reader>>,
    #[cfg(all(feature = "source-desktop-index", not(target_os = "orbita")))]
    pub(crate) system: Option<Rc<dyn Reader>>,
}

impl Pending {
    pub(crate) fn failed(&self) -> bool {
        #[cfg(all(feature = "source-desktop-index", not(target_os = "orbita")))]
        if self.system.as_ref().is_some_and(|r| r.failed()) {
            return true;
        }
        #[cfg(all(feature = "source-origin", not(target_os = "orbita")))]
        if self.origin.as_ref().is_some_and(|r| r.failed()) {
            return true;
        }
        self.owner.as_ref().is_some_and(|r| r.failed())
    }
}

impl Store {
    // The verified plan belongs to its immutable archive member. A new
    // exec, including /proc/self/exe in a child, can use the same plan only
    // after resolving the name and rechecking object identity and ownership.
    // Never reuse a writable, removed or substituted member by pathname.
    #[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
    pub(crate) fn primary_plan(&self, key: &str) -> Result<Option<Rc<Primary>>> {
        let Some(main) = &self.pending.primary else {
            return Ok(None);
        };
        if key != main.file.name
            || !self.pending.files.get(key).is_some_and(|f| Rc::ptr_eq(f, &main.file))
        {
            return Ok(None);
        }
        if !self.command_images.is_empty()
            || super::is_kernel_tree(key)
            || self.resolve(key)? != key
            || self.files.contains_key(key)
            || !main.file.reader.authorized()
        {
            return Err(13);
        }
        Ok(Some(main.clone()))
    }

    // Writers, shared mappings and hard links must use the regular COW
    // object. Only replace a handle after its entire member has verified.
    pub(crate) fn promote(&mut self, key: &str) -> Result<()> {
        if let Some(file) = self.pending.files.get(key) {
            let bytes = file.full()?;
            self.files.insert(key.into(), bytes);
            self.pending.files.remove(key);
        }
        Ok(())
    }
}
