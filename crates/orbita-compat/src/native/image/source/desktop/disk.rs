//! An immutable extent source is an alternative backing for the same
//! checked desktop reply. No mapping bytes can be supplied by the reader.
use super::{Arc, Error, Gate, PIE_LOAD, Plan, Range, Result, Step, check_payload};
use orbita_fs::FileSource;
#[cfg(feature = "source-desktop-extra")]
use super::extra::DesktopSupplement;

/// A sealed desktop layout. Offsets refer only to this exact source.
pub struct DiskImage {
    source: Arc<dyn FileSource>,
    plan: Plan,
    #[cfg(feature = "source-desktop-extra")]
    supplement: Option<DesktopSupplement>,
}

impl DiskImage {
    /// Bound only when this exact input requested an additional library.
    #[cfg(feature = "source-desktop-extra")]
    pub fn supplement(&self) -> Option<&DesktopSupplement> {
        self.supplement.as_ref()
    }

    /// Immutable handle used in every metadata read.
    pub fn source(&self) -> &Arc<dyn FileSource> {
        &self.source
    }

    /// Provisional bias of the accepted desktop PIE.
    pub fn origin(&self) -> u64 {
        PIE_LOAD
    }

    /// Code address within the executable mapping, after the table.
    pub fn entry(&self) -> u64 {
        self.plan.entry
    }

    /// Program table address and number of records.
    pub fn auxiliary(&self) -> (u64, u64) {
        self.plan.auxiliary
    }

    /// Checked direct import mask, in the resident profile's order.
    pub fn imports(&self) -> u64 {
        self.plan.imports
    }

    /// Relative offset, mapped length, permissions, zero prefix and exact
    /// initialized file range of each section in ascending address order.
    pub fn spans(&self) -> impl ExactSizeIterator<Item = (u64, u64, u32, u64, Range<usize>)> + '_ {
        self.plan.spans.iter().map(|s| {
            (s.address - PIE_LOAD, s.length, s.rights, s.skip, s.data.clone())
        })
    }
}

impl Gate {
    pub(in crate::native) fn deny_disk(&mut self) {
        self.step = Step::Failed;
    }

    pub(in crate::native) fn disk_read(
        &mut self, used: &mut usize, size: usize, nr: u64, args: [u64; 6],
        fetch: impl FnOnce(Range<usize>) -> bool,
    ) -> bool {
        let [fd, _, n, offset, ..] = args;
        if nr == 17 {
            return self.extra_request(*used, size, fd, n, offset, fetch);
        }
        if nr == 0 && self.accept(nr, args)
            && let Some(end) = used.checked_add(n as usize).filter(|&v| v <= size)
            && fetch(*used..end)
        {
            *used = end;
            return true;
        }
        self.step = Step::Failed;
        false
    }

    pub(in crate::native) fn finish_disk(
        self, source: Arc<dyn FileSource>, size: usize, used: usize, reply: &[u8],
        #[cfg(feature = "source-desktop-extra")] open: impl FnOnce() -> Option<DesktopSupplement>,
    ) -> Result<DiskImage> {
        if source.range_len() != Some(size) {
            return Err(Error::Layout);
        }
        #[cfg(not(feature = "source-desktop-extra"))]
        let plan = self.plan(size, used, reply)?;
        #[cfg(feature = "source-desktop-extra")]
        let (plan, supplement) = {
            // Validate the full shape and catalog before opening anything.
            // The original profile never runs this callback.
            let plan = self.layout(size, used, reply)?;
            let supplement = if plan.imports & !super::INSTALLED == 0 {
                None
            } else {
                let extra = open().ok_or(Error::Dynamic)?;
                if !extra.available() || Arc::ptr_eq(extra.archive(), &source) {
                    return Err(Error::Dynamic);
                }
                Some(extra)
            };
            (plan, supplement)
        };
        DiskImage::seal(source, plan, #[cfg(feature = "source-desktop-extra")] supplement)
    }

    #[cfg(feature = "source-desktop-tool")]
    pub(in crate::native) fn finish_tool(
        self, source: Arc<dyn FileSource>, size: usize, used: usize, reply: &[u8],
    ) -> Result<DiskImage> {
        if size != 9_678_384 || source.range_failed() || source.range_len() != Some(size) {
            return Err(Error::Layout);
        }
        // Do not widen INSTALLED for other programs or use the extra archive.
        // The approved child requests exactly libc, dl, m, pthread and gcc.
        let plan = self.tool_layout(size, used, reply)?;
        if plan.imports != ((1 << 29) | 0x0f) || plan.spans.len() != 5 {
            return Err(Error::Dynamic);
        }
        let image = DiskImage::seal(source, plan, #[cfg(feature = "source-desktop-extra")] None)?;
        if image.source.range_failed() || image.source.range_len() != Some(size) {
            return Err(Error::Layout);
        }
        Ok(image)
    }
}

impl DiskImage {
    pub(super) fn seal(
        source: Arc<dyn FileSource>, plan: Plan,
        #[cfg(feature = "source-desktop-extra")] supplement: Option<DesktopSupplement>,
    ) -> Result<Self> {
        // check_payload only looks for a four-byte signature. Do not fetch
        // the body of any span at admission or cross into the next one.
        for span in &plan.spans {
            let mut head = [0; 4];
            let n = span.data.len().min(head.len());
            if source.read_at(span.data.start, &mut head[..n]) != Ok(n) {
                return Err(Error::Service);
            }
            check_payload(&head[..n])?;
        }
        Ok(DiskImage {
            source, plan,
            #[cfg(feature = "source-desktop-extra")]
            supplement,
        })
    }
}
