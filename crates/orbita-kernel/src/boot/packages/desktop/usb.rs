//! Mount source files from the protected USB boot partition. Directory
//! discovery does not execute, convert or read any of the applications.
use super::{LIBRARIES, MAX_DESKTOP_FILE, mounted_program};
use crate::live::session::readonly::{self, Partition};
use alloc::{
    format,
    string::String,
    sync::{Arc, Weak},
    vec::Vec,
};
use orbita_fs::{
    FileSource, FsError, InodePermissions, MemoryVolume,
    fat::{
        FatDirEntry, FatVolume,
        frozen::{FatReadFile, FatReadMount},
    },
};
use orbita_linux_abi::{DesktopTransfer, VOLUME_BYTES};
use orbita_platform::log_record_fmt;
use spin::Once;

type Source = FatReadFile<Partition>;
type Mount = FatReadMount<Partition>;

struct Program {
    path: String,
    checked: Weak<dyn FileSource>,
    file: Weak<Source>,
}

struct Catalog {
    system: Weak<dyn FileSource>,
    entries: Vec<Program>,
}

static CATALOG: Once<Catalog> = Once::new();

struct Libraries {
    mount: Mount,
    entry: FatDirEntry,
    digest: Once<[u8; 32]>,
}

impl FileSource for Libraries {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        if crate::ALLOCATOR.stats().free_bytes < VOLUME_BYTES + (8 << 20) {
            return Err(FsError::NoSpace);
        }
        let start = crate::abi::foreign::source::micros();
        let pending = self
            .mount
            .with_volume(|fat| DesktopTransfer::read(fat, &self.entry))?;
        let loaded = crate::abi::foreign::source::micros();
        let callback = pending.callback_bytes();
        let bytes = pending.finish(&self.digest)?;
        if !self.mount.is_live() {
            return Err(FsError::InvalidHandle);
        }
        let now = crate::abi::foreign::source::micros();
        let cluster = self.entry.first_cluster;
        log_record_fmt(format_args!(
            "packages: pipeline bytes={VOLUME_BYTES} cluster={cluster} callback_bytes={callback}"
        ));
        log_record_fmt(format_args!(
            "packages: acquisition bytes={VOLUME_BYTES} cluster={cluster} read_us={} finish_us={} begin_us={start}",
            loaded.saturating_sub(start),
            now.saturating_sub(loaded),
        ));
        log_record_fmt(format_args!(
            "packages: read on demand bytes={VOLUME_BYTES} cluster={cluster}"
        ));
        Ok(bytes)
    }

    fn range_failed(&self) -> bool {
        !self.mount.is_live()
    }
}

fn inventory(
    fat: &mut FatVolume<'_>,
) -> Result<(FatDirEntry, Vec<(String, FatDirEntry)>), FsError> {
    let mut candidates = fat
        .list_dir("/system")
        .map_err(|_| FsError::NotFound)?
        .into_iter()
        .filter(|e| e.name.eq_ignore_ascii_case("desktop.tar"));
    let system = candidates.next().ok_or(FsError::NotFound)?;
    if system.is_dir || system.size as usize != VOLUME_BYTES || candidates.next().is_some() {
        return Err(FsError::Corrupted);
    }
    let mut entries = Vec::new();
    for entry in fat.list_dir("/programs").map_err(|_| FsError::NotFound)? {
        if entry.is_dir || !(1 << 20..=MAX_DESKTOP_FILE).contains(&(entry.size as usize)) {
            continue;
        }
        let path = format!("/programs/{}", entry.name);
        if !mounted_program(&path) {
            continue;
        }
        entries.try_reserve(1).map_err(|_| FsError::NoSpace)?;
        entries.push((path, entry));
    }
    if entries.is_empty() {
        return Err(FsError::NotFound);
    }
    // FAT names are case insensitive. Never let one case variant shadow
    // another even on a case-sensitive destination.
    entries.sort_unstable_by(|a, b| {
        a.0.bytes()
            .map(|b| b.to_ascii_lowercase())
            .cmp(b.0.bytes().map(|b| b.to_ascii_lowercase()))
    });
    if entries
        .windows(2)
        .any(|w| w[0].0.eq_ignore_ascii_case(&w[1].0))
    {
        return Err(FsError::Corrupted);
    }
    Ok((system, entries))
}

fn install(
    fs: &mut MemoryVolume,
    path: &str,
    len: usize,
    mode: u16,
    source: Arc<dyn FileSource>,
) -> Result<Weak<dyn FileSource>, FsError> {
    if !matches!(fs.stat_path_nofollow(path), Err(FsError::NotFound)) {
        return Err(FsError::AlreadyExists);
    }
    fs.install_source(path, len, source)?;
    let result = fs
        .set_owner_path(path, 0, 0)
        .and_then(|_| fs.set_permissions_path(path, InodePermissions(mode)))
        .and_then(|_| fs.file_source(path));
    match result {
        Ok(checked) => Ok(Arc::downgrade(&checked)),
        Err(e) => {
            let _ = fs.remove_path(path);
            Err(e)
        }
    }
}

fn register(fs: &mut MemoryVolume, mount: &Mount) -> Result<usize, FsError> {
    if CATALOG.get().is_some() {
        return Err(FsError::Busy);
    }
    let (entry, programs) = mount.with_volume(inventory)?;
    fs.create_dir_all("/system")?;
    fs.create_dir_all("/programs")?;
    let mut entries = Vec::new();
    entries
        .try_reserve_exact(programs.len())
        .map_err(|_| FsError::NoSpace)?;
    let system = install(
        fs,
        LIBRARIES,
        VOLUME_BYTES,
        0o444,
        Arc::new(Libraries {
            mount: mount.clone(),
            entry,
            digest: Once::new(),
        }),
    )?;
    let result = (|| {
        for (path, item) in programs {
            let file = Arc::new(mount.deferred(&path, &item)?);
            let checked = install(fs, &path, item.size as usize, 0o555, file.clone())?;
            entries.push(Program {
                path,
                checked,
                file: Arc::downgrade(&file),
            });
        }
        if !mount.is_live() {
            return Err(FsError::InvalidHandle);
        }
        Ok(())
    })();
    if let Err(e) = result {
        for file in entries {
            let _ = fs.remove_path(&file.path);
        }
        let _ = fs.remove_path(LIBRARIES);
        return Err(e);
    }
    let count = entries.len();
    // Only the boot processor, before handing the volume to the desktop.
    CATALOG.call_once(|| Catalog { system, entries });
    Ok(count)
}

pub(crate) fn attach(fs: &mut MemoryVolume) -> Result<usize, &'static str> {
    if cfg!(any(
        feature = "installed",
        feature = "live-telegram",
        feature = "parallel-quantum"
    )) {
        return Err("conflicting boot profile");
    }
    let mount = readonly::open()?;
    register(fs, &mount).map_err(|error| {
        mount.retire();
        log_record_fmt(format_args!("desktop-usb: refused catalog {error:?}"));
        "invalid USB program catalog"
    })
}

pub(crate) fn disk_source(fs: &MemoryVolume, path: &str) -> Result<Arc<dyn FileSource>, FsError> {
    let catalog = CATALOG.get().ok_or(FsError::Unsupported)?;
    let program = catalog
        .entries
        .iter()
        .find(|entry| entry.path == path)
        .ok_or(FsError::PermissionDenied)?;
    let source = fs.file_source(path)?;
    let system = fs.file_source(LIBRARIES)?;
    if !program.checked.ptr_eq(&Arc::downgrade(&source))
        || !catalog.system.ptr_eq(&Arc::downgrade(&system))
        || source.range_failed()
        || system.range_failed()
    {
        return Err(FsError::PermissionDenied);
    }
    Ok(source)
}

/// Read the counters of the selected file only. No device work here.
pub(crate) fn report(stage: &'static str, time: u64, name: &str) {
    let Some(c) = CATALOG
        .get()
        .and_then(|catalog| {
            catalog
                .entries
                .iter()
                .find(|item| item.path.strip_prefix("/programs/") == Some(name))
        })
        .and_then(|item| item.file.upgrade())
        .and_then(|file| file.counts())
    else {
        return;
    };
    log_record_fmt(format_args!(
        "desktop-disk: stage={stage} time_us={time} metadata_commands={} metadata_sectors={} commands={} sectors={} reads={} bytes={} extents={} errors={} wait_ns={} clock_ok={}",
        c.metadata_commands,
        c.metadata_sectors,
        c.commands,
        c.sectors,
        c.reads,
        c.bytes,
        c.extents,
        c.errors,
        c.wait_ns,
        u8::from(c.clock_ok),
    ));
}
