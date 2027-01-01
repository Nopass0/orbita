//! Keep the logical file, its once-built map and transport metrics together.
use super::{Arc, FatDirEntry, FatFileMap, FileSource, FsError, Mutex, Owner, ReadPartition, Vec, error};
use alloc::string::String;

#[cfg(feature = "protected-file-pair")]
mod program;

/// A cumulative sample for one pinned file, through the last completed call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadCounts {
    /// Commands attempted to validate and build the map.
    pub metadata_commands: u64,
    /// Successfully read metadata sectors.
    pub metadata_sectors: u64,
    /// Commands attempted for file content.
    pub commands: u64,
    /// Completed 256-sector commands. Also included once in commands.
    #[cfg(feature = "protected-file-pair")]
    pub pairs: u64,
    /// Completed 512-sector program reads. Each is one command.
    #[cfg(feature = "protected-file-quad")]
    pub quads: u64,
    /// Completed 1024-sector program reads, counted once per command.
    #[cfg(feature = "protected-file-512k")]
    pub reads_512k: u64,
    /// Successfully read payload sectors.
    pub sectors: u64,
    /// Successfully returned nonempty logical ranges.
    pub reads: u64,
    /// Total bytes in those ranges.
    pub bytes: u64,
    /// Number of sequential runs in the fully validated map.
    pub extents: u64,
    /// Failed map builds or reads after acquiring the source.
    pub errors: u64,
    /// Time inside driver calls, including failed requests.
    pub wait_ns: u64,
    /// False if the total has a missing or non-monotonic sample.
    pub clock_ok: bool,
}

impl Default for ReadCounts {
    fn default() -> Self {
        Self {
            #[cfg(feature = "protected-file-pair")]
            pairs: 0,
            #[cfg(feature = "protected-file-quad")]
            quads: 0,
            #[cfg(feature = "protected-file-512k")]
            reads_512k: 0,
            metadata_commands: 0, metadata_sectors: 0, commands: 0, sectors: 0,
            reads: 0, bytes: 0, extents: 0, errors: 0, wait_ns: 0, clock_ok: true,
        }
    }
}

impl ReadCounts {
    pub(super) fn command(
        &mut self, metadata: bool, n: u64, ok: bool, start: Option<u64>, end: Option<u64>,
    ) {
        let (calls, done) = if metadata {
            (&mut self.metadata_commands, &mut self.metadata_sectors)
        } else {
            (&mut self.commands, &mut self.sectors)
        };
        *calls = calls.saturating_add(1);
        if ok {
            *done = done.saturating_add(n);
        }
        if let Some((a, b)) = start.zip(end) && a != 0 && b >= a {
            self.wait_ns = self.wait_ns.saturating_add(b - a);
        } else {
            self.clock_ok = false;
        }
    }
}

#[derive(Default)]
struct State {
    map: Option<FatFileMap>,
    counts: ReadCounts,
    busy: bool,
    failure: Option<FsError>,
}

/// One immutable file. Dropping a directory entry or the mount handle
/// does not release its reservation until the final open file closes.
pub struct FatReadFile<D> {
    inner: Arc<Owner<D>>,
    path: String,
    entry: FatDirEntry,
    state: Mutex<State>,
    #[cfg(feature = "protected-file-pair")]
    pair: Option<program::Transfer<D>>,
    #[cfg(feature = "protected-file-quad")]
    quad: bool,
    #[cfg(feature = "protected-file-512k")]
    program_512k: bool,
    #[cfg(feature = "resource-table")]
    pub(super) shared_links: bool,
}

impl<D: ReadPartition> FatReadFile<D> {
    pub(super) fn new(inner: Arc<Owner<D>>, path: &str, entry: &FatDirEntry) -> Self {
        Self {
            inner, path: path.into(), entry: entry.clone(), state: Mutex::new(State::default()),
            #[cfg(feature = "protected-file-pair")]
            pair: None,
            #[cfg(feature = "protected-file-quad")]
            quad: false,
            #[cfg(feature = "protected-file-512k")]
            program_512k: false,
            #[cfg(feature = "resource-table")]
            shared_links: false,
        }
    }

    /// No I/O. Never report a partial sample while a transfer is in flight.
    pub fn counts(&self) -> Option<ReadCounts> {
        let state = self.state.try_lock()?;
        (!state.busy).then_some(state.counts)
    }

    pub(super) fn index(&self) -> Result<(), FsError> {
        self.transfer(0, &mut []).map(|_| ())
    }

    fn transfer(&self, at: usize, out: &mut [u8]) -> Result<usize, FsError> {
        let (mut map, mut counts) = {
            let mut state = self.state.try_lock().ok_or(FsError::Busy)?;
            if let Some(error) = state.failure {
                return Err(error);
            }
            if state.busy {
                return Err(FsError::Busy);
            }
            state.busy = true;
            (state.map.take(), state.counts)
        };
        let result = self.inner.access(Some(&mut counts), |view| {
            if map.is_none() {
                // Owner::access is exclusive. Move the snapshot out of
                // its slot before I/O. Publish only after successful chain
                // and identity checks, dropping it on every map error.
                #[cfg(feature = "resource-table")]
                let mut snapshot = self.shared_links.then(|| self.inner.data_links.lock().take());
                let parsed = view.volume();
                #[cfg(feature = "resource-table")]
                if let Some(Some(saved)) = &snapshot
                    && !parsed.as_ref().is_ok_and(|volume| saved.same_boot_sector(volume))
                {
                    self.inner.retire();
                    return Err(FsError::InvalidHandle);
                }
                let mut volume = parsed?;
                let checked = volume.map_selected(
                    &self.path, &self.entry,
                    #[cfg(feature = "resource-table")]
                    snapshot.as_mut(),
                ).map_err(error)?;
                #[cfg(feature = "resource-table")]
                if let Some(links) = snapshot {
                    if !view.current() { return Err(FsError::InvalidHandle); }
                    *self.inner.data_links.lock() = links;
                }
                map = Some(checked);
            }
            view.metadata = false;
            map.as_ref().ok_or(FsError::Corrupted)?.read_at(view, at, out).map_err(error)
        });
        self.finish(map, counts, result)
    }

    fn finish(
        &self, map: Option<FatFileMap>, mut counts: ReadCounts, result: Result<usize, FsError>,
    ) -> Result<usize, FsError> {
        let mut failure = None;
        match result {
            Ok(n) if n != 0 => {
                counts.reads = counts.reads.saturating_add(1);
                counts.bytes = counts.bytes.saturating_add(n as u64);
            }
            Ok(_) | Err(FsError::Busy) => {}
            Err(e) => {
                counts.errors = counts.errors.saturating_add(1);
                failure = Some(e);
            }
        }
        counts.extents = map.as_ref().map_or(0, |m| m.extents() as u64);
        *self.state.lock() = State { map, counts, busy: false, failure };
        result
    }
}

impl<D: ReadPartition> FileSource for FatReadFile<D> {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        Err(FsError::Unsupported)
    }

    fn range_len(&self) -> Option<usize> {
        Some(self.entry.size as usize)
    }

    fn range_failed(&self) -> bool {
        !self.inner.live() || self.state.lock().failure.is_some()
    }

    fn range_usage(&self) -> Option<(u64, u64)> {
        let c = self.counts()?;
        c.clock_ok.then_some((c.wait_ns, c.metadata_sectors.saturating_add(c.sectors)))
    }

    #[cfg(feature = "protected-file-pair")]
    fn try_read_pair_at(&self, offset: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
        self.program_read::<256>(offset, out, #[cfg(feature = "protected-file-work")] &mut || {})
    }

    #[cfg(feature = "protected-file-quad")]
    fn try_read_quad_at(&self, offset: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
        self.program_read::<512>(offset, out, #[cfg(feature = "protected-file-work")] &mut || {})
    }

    #[cfg(feature = "protected-file-512k")]
    fn try_read_512k_at(&self, offset: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
        self.program_read::<1024>(offset, out, #[cfg(feature = "protected-file-work")] &mut || {})
    }

    #[cfg(all(feature = "protected-file-quad", feature = "protected-file-work"))]
    fn try_read_quad_at_with_work(
        &self, offset: usize, out: &mut [u8], work: &mut dyn FnMut(),
    ) -> Result<Option<usize>, FsError> {
        self.program_read::<512>(offset, out, work)
    }

    #[cfg(feature = "protected-file-work")]
    fn try_read_pair_at_with_work(
        &self, offset: usize, out: &mut [u8], work: &mut dyn FnMut(),
    ) -> Result<Option<usize>, FsError> {
        self.program_read::<256>(offset, out, work)
    }

    fn read_at(&self, offset: usize, out: &mut [u8]) -> Result<usize, FsError> {
        if offset.checked_add(out.len()).is_none_or(|end| end > self.entry.size as usize) {
            return Err(FsError::Corrupted);
        }
        if out.is_empty() {
            return if self.range_failed() { Err(FsError::InvalidHandle) } else { Ok(0) };
        }
        let result = self.transfer(offset, out);
        if result.is_err() {
            out.fill(0);
        }
        result
    }
}
