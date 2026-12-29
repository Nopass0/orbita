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
}
static SOURCE: Once<Registered> = Once::new();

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
            counts.errors = counts.errors.saturating_add(1);
            let stage = if map.is_some() { "data" } else { "map" };
            log_record_fmt(format_args!("desktop-disk: failed stage={stage} error={error:?}"));
        }
        *self.state.lock() = State { map, counts, busy: false, failure: result.err() };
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
            *map = Some(fat.map_file(PROGRAM, &self.entry).map_err(medium_error)?);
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
