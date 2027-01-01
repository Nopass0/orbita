//! Map an admitted desktop PIE from its original immutable version.
//! Full RX and R pages use the stopped root's existing primary fault
//! channel. Never look up a path or issue I/O from a trap.
use super::{EFAULT, EINVAL, ENOMEM, Memory, PAGE, Result, down};
use crate::store::pending::{Member, Reader};
use alloc::{rc::Rc, string::String, sync::Arc, vec::Vec};
use core::ops::Range;
use orbita_compat::native::image::source::MAX_DESKTOP_FILE;

#[cfg(feature = "source-desktop-disk")]
mod file;
#[cfg(feature = "source-desktop-disk")]
use crate::store::desktop::file::DesktopFile;

const ALIGN: u64 = 2 << 20;
const MAX_SPAN: u64 = 512 << 20;
const MAX_MAPPED: u64 = 384 << 20;

struct Extent {
    pages: Range<usize>,
    start: usize,
    rights: u32,
}

#[derive(Clone)]
enum Version {
    Resident(Arc<Vec<u8>>),
    #[cfg(feature = "source-desktop-disk")]
    File(Rc<DesktopFile>),
}

impl Version {
    fn len(&self) -> usize {
        match self {
            Self::Resident(bytes) => bytes.len(),
            #[cfg(feature = "source-desktop-disk")]
            Self::File(file) => file.len(),
        }
    }
}

struct Snapshot {
    source: Version,
    extents: Vec<Extent>,
    #[cfg(feature = "launch-groups")]
    groups: crate::runtime::GroupProbe,
}

impl Snapshot {
    fn extent(&self, offset: usize) -> Option<&Extent> {
        self.extents.iter().find(|e| e.pages.contains(&offset))
    }

    fn interval(&self, range: Range<usize>) -> Result<Range<usize>> {
        let e = self.extent(range.start).ok_or(EFAULT)?;
        if range.is_empty() || range.end > e.pages.end {
            return Err(EFAULT);
        }
        let start = e.start.checked_add(range.start - e.pages.start).ok_or(EFAULT)?;
        let end = start.checked_add(range.len()).filter(|&n| n <= self.source.len()).ok_or(EFAULT)?;
        Ok(start..end)
    }
}

impl Reader for Snapshot {
    #[cfg(any(feature = "source-reexec", feature = "source-crashpad"))]
    fn owns_source(&self, source: &Arc<dyn orbita_fs::FileSource>) -> bool {
        matches!(&self.source, Version::File(file) if file.owns_source(source))
    }

    fn failed(&self) -> bool {
        match &self.source {
            Version::Resident(_) => false,
            #[cfg(feature = "source-desktop-disk")]
            Version::File(file) => file.failed(),
        }
    }

    #[cfg(feature = "source-desktop-disk")]
    fn authorized(&self) -> bool {
        match &self.source {
            Version::Resident(_) => true,
            Version::File(file) => file.authorized(),
        }
    }

    fn primary_block(&self, _: &str, offset: usize) -> Option<Range<usize>> {
        Some(self.extent(offset)?.pages.clone())
    }

    #[cfg(feature = "source-rx32")]
    fn original_rx(&self, offset: usize) -> bool {
        matches!(self.source, Version::File(_)) &&
            self.extent(offset).is_some_and(|e| e.rights == 5)
    }

    #[cfg(feature = "launch-groups")]
    fn group_probe(&self) -> Option<&crate::runtime::GroupProbe> {
        matches!(self.source, Version::File(_)).then_some(&self.groups)
    }

    #[cfg(feature = "launch-groups")]
    fn installed_primary(&self, event: crate::store::pending::Installed) {
        #[cfg(feature = "demand-reuse")]
        if event.reused { return; }
        if event.hardware.is_some() && matches!(self.source, Version::File(_)) {
            self.groups.committed(event.pages, event.fault_ns, event.publish_ns);
        }
    }

    #[cfg(feature = "source-r128")]
    fn visit_primary_window(
        &self, range: Range<usize>, rights: u32, install: &mut dyn FnMut(&[u8]) -> Result<u64>,
    ) -> Result<Option<u64>> {
        let Version::File(file) = &self.source else { return Ok(None) };
        // Match the current VMA to the original extent. A later mprotect
        // cannot qualify code as data or let a data extent supply code.
        if !(rights == 1 || (super::primary::RX_NEAR && rights == 5))
            || self.extent(range.start).is_none_or(|e| e.rights != rights)
        {
            return Ok(None);
        }
        let span = self.interval(range)?;
        #[cfg(feature = "source-cache-r256")]
        if span.len() == 256 << 10 {
            if rights != 1 {
                return Ok(None);
            }
            return file.visit_cached_data(span, install);
        }
        let pages = file.visit_primary_pair(span, install)?;
        #[cfg(feature = "launch-groups")]
        if let Some(count) = pages {
            self.groups.read(Some(rights), 128 << 10, count);
        }
        Ok(pages)
    }

    // publish_primary() clips the cluster to one PT and the present VMA.
    // ENOMEM on a group retries one leaf using the same bytes.
    fn visit_primary(
        &self,
        _: &str,
        range: Range<usize>,
        install: &mut dyn FnMut(&[u8]) -> Result<u64>,
    ) -> Result<Option<u64>> {
        #[cfg(feature = "launch-groups")]
        let offset = range.start;
        let span = self.interval(range)?;
        match &self.source {
            Version::Resident(bytes) => install(&bytes[span]).map(Some),
            #[cfg(feature = "source-desktop-disk")]
            Version::File(file) => {
                #[cfg(feature = "launch-groups")]
                let requested = span.len();
                let pages = file.visit(span, 0, install)?;
                // The request may cover more leaves than were published
                // after an ENOMEM fallback. Count its exact logical bytes.
                #[cfg(feature = "launch-groups")]
                self.groups.read(
                    self.extent(offset).map(|e| e.rights), requested, pages,
                );
                Ok(Some(pages))
            }
        }
    }

    // Only a logical kernel copyin or explicit population reaches
    // this path. Never export the source as a separate mmap file.
    fn load(&self, _: &str, range: Range<usize>, rights: Option<u32>) -> Result<Option<Vec<u8>>> {
        if rights.is_some() {
            return Err(EFAULT);
        }
        let span = self.interval(range)?;
        let data = match &self.source {
            Version::Resident(bytes) => &bytes[span],
            #[cfg(feature = "source-desktop-disk")]
            Version::File(file) => return file.copy(span).map(Some),
        };
        let mut out = Vec::new();
        out.try_reserve_exact(data.len()).map_err(|_| ENOMEM)?;
        out.extend_from_slice(data);
        Ok(Some(out))
    }
}

struct Segment {
    offset: u64,
    length: u64,
    rights: u32,
    skip: u64,
    file: Range<usize>,
}

impl Segment {
    fn deferred(&self) -> Option<Extent> {
        if self.rights == 3 {
            return None;
        }
        let first = if self.skip == 0 { 0 } else { PAGE };
        let end = down(self.skip + self.file.len() as u64);
        (first < end).then(|| Extent {
            pages: (self.offset + first) as usize..(self.offset + end) as usize,
            start: self.file.start + (first - self.skip) as usize,
            rights: self.rights,
        })
    }

    // Only a mixed leading page needs private scratch. commit_image copies
    // the borrowed suffix into final leaves and zeros the unwritten tail.
    fn commit(&self, vm: &mut Memory, base: u64, source: &[u8], scratch: &mut Vec<u8>) -> Result<()> {
        let address = base + self.offset;
        let bytes = &source[self.file.clone()];
        let mut done = 0;
        if self.skip != 0 {
            let used = bytes.len().min((PAGE - self.skip) as usize);
            scratch.clear();
            scratch.try_reserve_exact(self.skip as usize + used).map_err(|_| ENOMEM)?;
            scratch.resize(self.skip as usize, 0);
            scratch.extend_from_slice(&bytes[..used]);
            vm.commit_image(address, PAGE, self.rights, scratch)?;
            done = PAGE;
        }
        if let Some(e) = self.deferred() {
            done = e.pages.end as u64 - self.offset;
        }
        if done < self.length {
            let start = ((done - self.skip) as usize).min(bytes.len());
            vm.commit_image(address + done, self.length - done, self.rights, &bytes[start..])?;
        }
        Ok(())
    }
}

impl Memory {
    /// A desktop main owns a 2 MiB-aligned base, private writable spans
    /// and one inaccessible reservation on each side. Offsets are relative
    /// to that returned base. Reject the entire plan before mapping a byte.
    pub(crate) fn map_desktop(
        &mut self,
        size: u64,
        version: Arc<Vec<u8>>,
        spans: impl ExactSizeIterator<Item = (u64, u64, u32, u64, Range<usize>)>,
    ) -> core::result::Result<u64, u64> {
        self.map_desktop_checked(size, Version::Resident(version), spans).map_err(|errno| errno as u64)
    }

    fn map_desktop_checked(
        &mut self,
        size: u64,
        version: Version,
        spans: impl ExactSizeIterator<Item = (u64, u64, u32, u64, Range<usize>)>,
    ) -> Result<u64> {
        // All checked profiles have one executable span and at most two
        // deferred extents. A sealed executable child can have a third
        // private writable range, never an additional executable one.
        let expected: &[u32] = match spans.len() {
            3 => &[5, 1, 3],
            4 => &[1, 5, 3, 3],
            #[cfg(feature = "source-tools")]
            5 if matches!(&version, Version::File(_))
                && version.len() == 9_678_384 && size == 9_703_424 => &[1, 5, 3, 3, 3],
            _ => return Err(EINVAL),
        };
        if size == 0 || size > MAX_SPAN || !size.is_multiple_of(PAGE)
            || self.parked != 0 || self.has_primary()
            || !(1 << 20..=MAX_DESKTOP_FILE).contains(&version.len())
        {
            return Err(EINVAL);
        }
        let mut segments = Vec::new();
        segments.try_reserve_exact(expected.len()).map_err(|_| ENOMEM)?;
        let mut extents = Vec::new();
        extents.try_reserve_exact(2).map_err(|_| ENOMEM)?;
        let (mut lower, mut previous, mut total) = (0, 0, 0u64);
        for (index, (offset, length, rights, skip, file)) in spans.enumerate() {
            let end = offset.checked_add(length).ok_or(EINVAL)?;
            total = total.checked_add(length).ok_or(EINVAL)?;
            if expected.get(index) != Some(&rights)
                || length == 0 || !(offset | length).is_multiple_of(PAGE)
                || offset < lower || end > size || total > MAX_MAPPED
                || file.is_empty() || file.start < previous || file.end > version.len()
                || skip >= PAGE || file.start as u64 % PAGE != skip
                || skip + file.len() as u64 > length
                || expected.len() >= 4 && index < 2 && skip + file.len() as u64 <= length - PAGE
                || index == 0 && (offset != 0 || skip != 64 || file.start != 64)
            {
                return Err(EINVAL);
            }
            lower = end;
            previous = file.end;
            let segment = Segment { offset, length, rights, skip, file };
            if let Some(extent) = segment.deferred() {
                extents.push(extent);
            }
            segments.push(segment);
        }
        if segments.len() != expected.len() || lower != size {
            return Err(EINVAL);
        }

        // The initial alignment allowance is an unbacked reservation.
        // Trimming it keeps exactly one lower guard. Reserve VMA splits
        // before publishing pages so rollback needs no fresh allocation.
        self.areas.try_reserve(24).map_err(|_| ENOMEM)?;
        let reservation = ALIGN + size + PAGE;
        let start = self.allocate(reservation, ALIGN, 0)?;
        let base = start + ALIGN;
        let result = (|| {
            if !extents.is_empty() {
                let file = Rc::new(Snapshot {
                    source: version.clone(), extents,
                    #[cfg(feature = "launch-groups")]
                    groups: Default::default(),
                });
                let owner = Rc::new(Member::new(String::new(), size as usize, file.clone()));
                self.reserve_command(
                    base,
                    owner,
                    file.extents.iter().map(|e| (e.pages.start as u64..e.pages.end as u64, e.rights)),
                )?;
            }
            let mut scratch = Vec::new();
            for segment in segments {
                match &version {
                    Version::Resident(bytes) => segment.commit(self, base, bytes, &mut scratch)?,
                    #[cfg(feature = "source-desktop-disk")]
                    Version::File(file) => segment.commit_file(self, base, file)?,
                }
            }
            self.release(start, ALIGN - PAGE)?;
            Ok(base)
        })();
        if result.is_err() {
            self.release(start, reservation)?;
        }
        result
    }
}

#[cfg(test)]
mod tests;
