//! Range access only for the disposable, externally frozen AHCI fixture.
//! CPUID and IDENTIFY are profile guards, not proof of immutability. Normal
//! media retain the whole-version digest path. No source starts a program.
use super::{FatDirEntry, FatVolume, FsError, MemoryVolume, Packages};
use alloc::{boxed::Box, sync::{Arc, Weak}, vec::Vec};
use core::arch::x86_64::{CpuidResult, __cpuid};
use orbita_fs::{
    FileRead, FileSource, diskfs::SectorDevice, fat::{FatFileMap, FatKind},
};
use orbita_platform::log_record_fmt;
use spin::{Mutex, Once};
mod port;

pub(super) const PROGRAM: &str = "/programs/Telegram";
const LENGTH: usize = 279_234_536;
const SECTORS: u64 = 688_128;

fn accelerator(cpuid: impl Fn(u32) -> CpuidResult) -> Option<&'static str> {
    if cpuid(1).ecx & (1 << 31) == 0 {
        return None;
    }
    let id = cpuid(0x4000_0000);
    let mut name = [0; 12];
    name[..4].copy_from_slice(&id.ebx.to_le_bytes());
    name[4..8].copy_from_slice(&id.ecx.to_le_bytes());
    name[8..].copy_from_slice(&id.edx.to_le_bytes());
    match &name {
        b"TCGTCGTCGTCG" => Some("tcg"),
        b"KVMKVMKVM\0\0\0" => Some("kvm"),
        _ => None,
    }
}

fn fixture(
    disk: &Packages, fat: &mut FatVolume<'_>, cpuid: impl Fn(u32) -> CpuidResult,
) -> Result<&'static str, &'static str> {
    if !cfg!(feature = "test-kit") || cfg!(any(
        feature = "live-usb", feature = "installed", feature = "live-telegram",
        feature = "parallel-quantum",
    )) || crate::vm::active() {
        return Err("profile");
    }
    let cpu = accelerator(cpuid).ok_or("cpuid")?;
    if !port::matches(disk) {
        return Err("ahci");
    }
    if fat.kind() != FatKind::Fat16 {
        return Err("geometry");
    }
    let root = fat.list_dir("/").map_err(|_| "root")?;
    if root.len() != 3 || !["programs", "system", "pkg"].iter().all(|name| {
        root.iter().any(|e| e.is_dir && e.name.eq_ignore_ascii_case(name))
    }) {
        return Err("root");
    }
    if !fat.list_dir("/pkg").map_err(|_| "packages")?.is_empty() {
        return Err("packages");
    }
    let entries = fat.list_dir("/programs").map_err(|_| "program")?;
    if !matches!(entries.as_slice(), [e] if !e.is_dir && e.name == "Telegram" && e.size as usize == LENGTH) {
        return Err("program");
    }
    let system = fat.list_dir("/system").map_err(|_| "system")?;
    #[cfg(feature = "source-desktop-index")]
    indexed_system(&system).ok_or("system")?;
    #[cfg(not(feature = "source-desktop-index"))]
    if !matches!(system.as_slice(), [e] if !e.is_dir && e.name.eq_ignore_ascii_case("desktop.tar")
        && e.size as usize == orbita_linux_abi::VOLUME_BYTES)
    {
        return Err("system");
    }
    Ok(cpu)
}

pub(super) fn admit(disk: &Packages, fat: &mut FatVolume<'_>) -> Result<(), FsError> {
    match fixture(disk, fat, __cpuid) {
        Ok(cpu) => {
            log_record_fmt(format_args!("desktop-disk: fixture={cpu} port=1 sectors={SECTORS}"));
            Ok(())
        }
        Err(stage) => {
            log_record_fmt(format_args!("desktop-disk: refused stage={stage}"));
            Err(FsError::Unsupported)
        }
    }
}

struct Registered {
    checked: Weak<dyn FileSource>,
    program: Weak<Program>,
    #[cfg(feature = "source-desktop-index")]
    system: super::index::System,
    #[cfg(feature = "test-source-archive-profile")]
    archive_program: Weak<Program>,
}
static SOURCE: Once<Registered> = Once::new();

#[cfg(not(feature = "source-desktop-index"))]
pub(super) fn install(
    disk: &Packages, fs: &mut MemoryVolume, entry: &FatDirEntry,
) -> Result<(), FsError> {
    if SOURCE.get().is_some() || entry.is_dir || entry.size as usize != LENGTH
        || entry.name != "Telegram" || !port::matches(disk)
    {
        return Err(FsError::PermissionDenied);
    }
    let program = Arc::new(Program {
        disk: disk.clone(), entry: entry.clone(), state: Mutex::new(State::default()),
    });
    fs.install_source(PROGRAM, LENGTH, program.clone())?;
    let checked = fs.file_source(PROGRAM)?;
    let registered = SOURCE.call_once(|| Registered {
        checked: Arc::downgrade(&checked), program: Arc::downgrade(&program),
    });
    if !registered.checked.ptr_eq(&Arc::downgrade(&checked)) {
        return Err(FsError::PermissionDenied);
    }
    Ok(())
}

#[cfg(feature = "source-desktop-index")]
fn indexed_system(entries: &[FatDirEntry]) -> Option<(&FatDirEntry, &FatDirEntry)> {
    let [a, b] = entries else { return None };
    let (tar, index) = if a.name.eq_ignore_ascii_case("desktop.tar") { (a, b) } else { (b, a) };
    (!tar.is_dir && !index.is_dir
        && tar.name.eq_ignore_ascii_case("desktop.tar")
        && index.name.eq_ignore_ascii_case("desktop.idx")
        && tar.size as usize == orbita_linux_abi::VOLUME_BYTES
        && index.size as usize == orbita_linux_abi::ARCHIVE_INDEX_BYTES
        && tar.first_cluster >= 2 && index.first_cluster >= 2
        && tar.first_cluster != index.first_cluster).then_some((tar, index))
}

// Only the already admitted, frozen AHCI fixture can reach this registration.
// The tar and the program have independent range maps. Retain the ordinary
// checked package loader for the small index and never publish a partial set.
#[cfg(feature = "source-desktop-index")]
pub(super) fn install_indexed(
    disk: &Packages, fs: &mut MemoryVolume, fat: &mut FatVolume<'_>,
) -> Result<usize, FsError> {
    use super::{INDEX, LIBRARIES};
    use orbita_fs::InodePermissions;
    if SOURCE.get().is_some() || !port::matches(disk) {
        return Err(FsError::PermissionDenied);
    }
    let system = fat.list_dir("/system").map_err(medium_error)?;
    let (tar, index) = indexed_system(&system).ok_or(FsError::Corrupted)?;
    let entries = fat.list_dir("/programs").map_err(medium_error)?;
    let [main] = entries.as_slice() else { return Err(FsError::Corrupted) };
    if main.is_dir || main.name != "Telegram" || main.size as usize != LENGTH
        || main.first_cluster < 2 || main.first_cluster == tar.first_cluster
        || main.first_cluster == index.first_cluster
    {
        return Err(FsError::Corrupted);
    }
    fs.create_dir_all("/system")?;
    fs.create_dir_all("/programs")?;
    let targets = [LIBRARIES, INDEX, PROGRAM];
    for path in targets {
        if !matches!(fs.stat_path_nofollow(path), Err(FsError::NotFound)) {
            return Err(FsError::PermissionDenied);
        }
    }
    let ranges = |entry: &FatDirEntry| Arc::new(Program {
        disk: disk.clone(), entry: entry.clone(), state: Mutex::new(State::default()),
    });
    let program = ranges(main);
    #[cfg(feature = "test-source-archive-profile")]
    let archive_program = ranges(tar);
    let mut installed = 0;
    let result = (|| {
        for path in targets {
            let mode = match path {
                LIBRARIES => {
                    #[cfg(feature = "test-source-archive-profile")]
                    let source = archive_program.clone();
                    #[cfg(not(feature = "test-source-archive-profile"))]
                    let source = ranges(tar);
                    fs.install_source(path, tar.size as usize, source)?;
                    0o444
                }
                INDEX => {
                    disk.attach(fs, path, index)?;
                    0o444
                }
                _ => {
                    fs.install_source(path, LENGTH, program.clone())?;
                    0o555
                }
            };
            installed += 1;
            fs.set_owner_path(path, 0, 0)?;
            fs.set_permissions_path(path, InodePermissions(mode))?;
        }
        let checked = fs.file_source(PROGRAM)?;
        let archive = fs.file_source(LIBRARIES)?;
        let index = fs.file_source(INDEX)?;
        let live = SOURCE.call_once(|| Registered {
            checked: Arc::downgrade(&checked), program: Arc::downgrade(&program),
            #[cfg(feature = "test-source-archive-profile")]
            archive_program: Arc::downgrade(&archive_program),
            system: super::index::System {
                archive: Arc::downgrade(&archive), index: Arc::downgrade(&index),
            },
        });
        if !live.checked.ptr_eq(&Arc::downgrade(&checked)) {
            return Err(FsError::PermissionDenied);
        }
        Ok(1)
    })();
    if result.is_err() {
        for path in targets[..installed].iter().rev() {
            let _ = fs.remove_path(path);
        }
    }
    result
}

#[cfg(feature = "source-desktop-index")]
pub(crate) fn system_files(
    fs: &MemoryVolume,
) -> Result<(Arc<dyn FileSource>, Arc<dyn FileSource>), FsError> {
    SOURCE.get().ok_or(FsError::Unsupported)?.system.open(fs)
}

// The caller must also authorize this login, path and version on each
// admission. A replacement with the same length/mode cannot inherit the map.
pub(crate) fn disk_source(
    fs: &MemoryVolume, path: &str,
) -> Result<Arc<dyn FileSource>, FsError> {
    if path != PROGRAM {
        return Err(FsError::PermissionDenied);
    }
    let meta = fs.metadata_literal_file(path)?;
    if meta.uid != 0 || meta.gid != 0 || meta.permissions.0 != 0o555 || meta.size_bytes != LENGTH as u64 {
        return Err(FsError::PermissionDenied);
    }
    let file = fs.file_source(path)?;
    let identity = SOURCE.get().and_then(|s| s.checked.upgrade()).ok_or(FsError::Unsupported)?;
    if !Arc::ptr_eq(&identity, &file) {
        return Err(FsError::PermissionDenied);
    }
    #[cfg(feature = "source-desktop-index")]
    {
        if file.range_failed() { return Err(FsError::PermissionDenied); }
        system_files(fs)?;
    }
    Ok(file)
}

/// Per-version counters after each completed or failed call. Commands
/// count device submissions, sectors only completed DMA. The first map
/// includes remount, both FAT copies and all directory checks.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct DiskCounts {
    pub(crate) metadata_commands: u64,
    pub(crate) metadata_sectors: u64,
    pub(crate) commands: u64,
    pub(crate) sectors: u64,
    pub(crate) reads: u64,
    pub(crate) bytes: u64,
    pub(crate) extents: u64,
    pub(crate) errors: u64,
    pub(crate) wait_ns: u64,
    clock_lost: bool,
}

impl DiskCounts {
    // Account for completed transfers even if a later sector fails or the
    // caller ultimately rejects the result. Never count an incomplete DMA.
    fn command(&mut self, metadata: bool, sectors: u64, ok: bool, start: u64, end: u64) {
        let (calls, done) = if metadata {
            (&mut self.metadata_commands, &mut self.metadata_sectors)
        } else {
            (&mut self.commands, &mut self.sectors)
        };
        *calls = calls.saturating_add(1);
        if ok {
            *done = done.saturating_add(sectors);
        }
        if start != 0 && end >= start {
            self.wait_ns = self.wait_ns.saturating_add(end - start);
        } else {
            self.clock_lost = true;
        }
    }
}

pub(crate) fn disk_counts(source: &Arc<dyn FileSource>) -> Option<super::DiskCounts> {
    let registered = SOURCE.get()?;
    if !Arc::ptr_eq(source, &registered.checked.upgrade()?) {
        return None;
    }
    let program = registered.program.upgrade()?;
    let counts = program.state.lock().counts;
    Some(counts)
}

/// The disposable fixture carries just one mounted executable. Report
/// cumulative logical bytes and separate physical sector counts without
/// consulting the volume or loading any more application data.
pub(crate) fn report(stage: &'static str, time: u64, name: &str) {
    if PROGRAM.strip_prefix("/programs/") != Some(name) {
        return;
    }
    let Some(c) = SOURCE.get().and_then(|slot| slot.checked.upgrade())
        .and_then(|source| disk_counts(&source)) else { return };
    log_record_fmt(format_args!(
        "desktop-disk: stage={stage} time_us={time} metadata_commands={} metadata_sectors={} commands={} sectors={} reads={} bytes={} extents={} errors={} wait_ns={} clock_ok={}",
        c.metadata_commands, c.metadata_sectors, c.commands, c.sectors, c.reads, c.bytes,
        c.extents, c.errors, c.wait_ns, u8::from(!c.clock_lost),
    ));
    #[cfg(feature = "source-desktop-index")]
    if let Some(slot) = SOURCE.get() {
        slot.system.report(stage, time);
        #[cfg(feature = "test-source-archive-profile")]
        if stage == "first" && let Some(body) = slot.archive_program.upgrade() {
            body.report_archive(time);
        }
    }
}

struct Program {
    disk: Packages,
    entry: FatDirEntry,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    map: Option<FatFileMap>,
    counts: DiskCounts,
    busy: bool,
    failure: Option<FsError>,
    #[cfg(feature = "test-source-archive-profile")]
    large_commands: u64,
    #[cfg(feature = "test-source-archive-profile")]
    large_sectors: u64,
}

#[cfg(feature = "test-source-archive-profile")]
impl Program {
    // Capture only after the existing first-client-frame timestamp.
    // No per-read output, filenames, sector addresses or untrusted text.
    fn report_archive(&self, time: u64) {
        let (c, large, sectors) = {
            let Some(state) = self.state.try_lock() else { return };
            if state.busy || state.failure.is_some() || state.counts.clock_lost {
                return;
            }
            (state.counts, state.large_commands, state.large_sectors)
        };
        let batch = u8::from(cfg!(feature = "test-source-archive-batch"));
        log_record_fmt(format_args!(
            "desktop-archive-io: first time_us={time} batch={batch} metadata_commands={} metadata_sectors={} commands={} sectors={} reads={} bytes={} extents={} large_commands={large} large_sectors={sectors} errors={}",
            c.metadata_commands, c.metadata_sectors, c.commands, c.sectors, c.reads, c.bytes, c.extents, c.errors,
        ));
    }
}

#[cfg(feature = "test-source-archive-batch")]
impl State {
    fn complete_batch(
        &mut self, counts: DiskCounts, outcome: Result<bool, FsError>, out: &mut [u8],
    ) -> Result<Option<usize>, FsError> {
        self.counts = counts;
        self.busy = false;
        match outcome {
            Ok(false) => Ok(None),
            Ok(true) => {
                self.large_commands = self.large_commands.saturating_add(1);
                self.large_sectors = self.large_sectors.saturating_add((out.len() / 512) as u64);
                self.counts.reads = self.counts.reads.saturating_add(1);
                self.counts.bytes = self.counts.bytes.saturating_add(out.len() as u64);
                Ok(Some(out.len()))
            }
            Err(error) => {
                out.fill(0);
                self.failure = Some(error);
                self.counts.errors = self.counts.errors.saturating_add(1);
                Err(error)
            }
        }
    }
}

impl FileSource for Program {
    fn range_len(&self) -> Option<usize> {
        Some(self.entry.size as usize)
    }

    fn range_usage(&self) -> Option<(u64, u64)> {
        let state = self.state.try_lock()?;
        let c = &state.counts;
        (!state.busy && !c.clock_lost)
            .then_some((c.wait_ns, c.metadata_sectors.saturating_add(c.sectors)))
    }

    fn range_failed(&self) -> bool {
        self.state.lock().failure.is_some()
    }

    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        Err(FsError::Unsupported)
    }

    fn begin(self: Arc<Self>) -> Result<Option<Box<dyn FileRead>>, FsError> {
        Err(FsError::Unsupported)
    }

    // No new authority. Use the frozen archive's existing checked map.
    // Fall back before DMA only. First contact builds the FAT map through
    // the ordinary reader, including the full tree and mirror checks.
    #[cfg(feature = "test-source-archive-batch")]
    fn try_read_batch_at(&self, offset: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
        if !self.entry.name.eq_ignore_ascii_case("desktop.tar") || self.entry.is_dir
            || self.entry.size as usize != orbita_linux_abi::VOLUME_BYTES
            || !offset.is_multiple_of(4096) || !out.len().is_multiple_of(4096)
            || out.len() <= 64 << 10 || out.len() > 256 << 10
        {
            return Ok(None);
        }
        if offset.checked_add(out.len()).is_none_or(|end| end > self.entry.size as usize) {
            return Err(FsError::Corrupted);
        }
        let (lba, extents, mut counts) = {
            let mut state = self.state.lock();
            if let Some(error) = state.failure {
                return Err(error);
            }
            if state.busy {
                return Err(FsError::Busy);
            }
            let Some(file) = state.map.as_ref() else { return Ok(None) };
            let Some(lba) = file.contiguous_lba(offset, out.len()).map_err(medium_error)?
            else { return Ok(None) };
            let extents = file.extents();
            state.busy = true;
            (lba, extents, state.counts)
        };
        // The destination is the caller's existing unpublished allocation.
        // Release the lease before publishing counters or returning an error.
        let outcome = port::Port::take(&self.disk, &mut counts).and_then(|mut port| {
            port.payload(extents);
            port.archive(lba, out)
        });
        let result = self.state.lock().complete_batch(counts, outcome, out);
        if result.is_err() {
            log_record_fmt(format_args!("desktop-disk: failed stage=archive-batch"));
        }
        result
    }

    fn read_at(&self, offset: usize, out: &mut [u8]) -> Result<usize, FsError> {
        if offset.checked_add(out.len()).is_none_or(|end| end > self.entry.size as usize) {
            return Err(FsError::Corrupted);
        }
        if out.is_empty() {
            return Ok(0);
        }
        let (mut map, mut counts) = {
            let mut state = self.state.lock();
            if let Some(error) = state.failure {
                return Err(error);
            }
            if state.busy {
                return Err(FsError::Busy);
            }
            state.busy = true;
            (state.map.take(), state.counts)
        };
        // No state/cache/transport lock survives the first sector request.
        // The calling ABI owns an already stopped, authorized BSP context.
        let result = self.read(&mut map, &mut counts, offset, out);
        if let Err(error) = result {
            #[cfg(feature = "source-desktop-index")]
            out.fill(0);
            counts.errors = counts.errors.saturating_add(1);
            let stage = if map.is_some() { "data" } else { "map" };
            log_record_fmt(format_args!("desktop-disk: failed stage={stage} error={error:?}"));
        }
        let mut state = self.state.lock();
        state.map = map;
        state.counts = counts;
        state.busy = false;
        state.failure = result.err();
        result
    }
}

fn medium_error(error: orbita_fs::fat::FatError) -> FsError {
    match error {
        orbita_fs::fat::FatError::Io => FsError::Device(orbita_fs::BlockDeviceError::IoError),
        orbita_fs::fat::FatError::UnsupportedGeometry => FsError::Unsupported,
        _ => FsError::Corrupted,
    }
}

impl Program {
    fn read(
        &self, map: &mut Option<FatFileMap>, counts: &mut DiskCounts, offset: usize, out: &mut [u8],
    ) -> Result<usize, FsError> {
        let mut device = port::Port::take(&self.disk, counts)?;
        if map.is_none() {
            let mut fat = FatVolume::mount(&mut device).map_err(medium_error)?;
            let path = PROGRAM;
            #[cfg(feature = "source-desktop-index")]
            let path = if self.entry.name.eq_ignore_ascii_case("desktop.tar") {
                super::LIBRARIES
            } else {
                path
            };
            *map = Some(fat.map_file(path, &self.entry).map_err(medium_error)?);
        }
        let file = map.as_ref().ok_or(FsError::Corrupted)?;
        device.payload(file.extents());
        let n = file.read_at(&mut device, offset, out).map_err(medium_error)?;
        if n != out.len() {
            return Err(FsError::Corrupted);
        }
        drop(device);
        counts.reads = counts.reads.saturating_add(1);
        counts.bytes = counts.bytes.saturating_add(n as u64);
        Ok(n)
    }
}

#[cfg(test)]
mod tests;

#[cfg(all(test, feature = "source-desktop-index"))]
#[test]
fn indexed_system_only_allows_the_original_pair() {
    let tar = FatDirEntry {
        name: "desktop.tar".into(), is_dir: false, first_cluster: 3,
        size: orbita_linux_abi::VOLUME_BYTES as u32,
    };
    let idx = FatDirEntry {
        name: "DESKTOP.IDX".into(), is_dir: false, first_cluster: 5,
        size: orbita_linux_abi::ARCHIVE_INDEX_BYTES as u32,
    };
    assert!(indexed_system(&[tar.clone(), idx.clone()]).is_some());
    assert!(indexed_system(&[idx.clone(), tar.clone()]).is_some());
    assert!(indexed_system(core::slice::from_ref(&tar)).is_none());
    assert!(indexed_system(&[tar.clone(), idx.clone(), idx.clone()]).is_none());
    for i in 0..2 {
        let original = [tar.clone(), idx.clone()];
        for fault in 0..5 {
            let mut changed = original.clone();
            match fault {
                0 => changed[i].name = "other".into(),
                1 => changed[i].size += 1,
                2 => changed[i].is_dir = true,
                3 => changed[i].first_cluster = 0,
                _ => changed[i].first_cluster = original[1 - i].first_cluster,
            }
            assert!(indexed_system(&changed).is_none());
        }
    }
}
