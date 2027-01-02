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
#[cfg(not(any(feature = "source-desktop-index", feature = "desktop-usb-index")))]
use orbita_linux_abi::DesktopTransfer;
use orbita_linux_abi::VOLUME_BYTES;
use orbita_platform::log_record_fmt;
use spin::Once;

type Source = FatReadFile<Partition>;
type Mount = FatReadMount<Partition>;

#[cfg(all(feature = "desktop-usb-hold", not(any(feature = "source-desktop-index", feature = "desktop-usb-index"))))]
mod hold;
#[cfg(all(feature = "desktop-usb-hold", not(any(feature = "source-desktop-index", feature = "desktop-usb-index"))))]
static HELD: spin::Mutex<hold::Hold<VOLUME_BYTES>> = spin::Mutex::new(hold::Hold::empty());

#[cfg(all(feature = "desktop-usb-hold", not(any(feature = "source-desktop-index", feature = "desktop-usb-index"))))]
pub(crate) fn collect_archive(now_ms: u64) {
    let free = crate::ALLOCATOR.stats().free_bytes;
    let previous = HELD.lock().collect(now_ms, free);
    drop(previous);
}

#[cfg(feature = "desktop-usb-resources")]
mod resources;
#[cfg(feature = "desktop-usb-resources")]
pub(crate) use resources::program_data;
#[cfg(feature = "desktop-usb-origin")]
mod origin;
#[cfg(feature = "desktop-usb-origin")]
pub(crate) use origin::program_origin;
#[cfg(any(feature = "desktop-usb-tools", feature = "desktop-usb-crashpad"))]
mod tools;
#[cfg(feature = "desktop-usb-tools")]
pub(crate) use tools::{program_tool, tool_network_profile};
#[cfg(feature = "desktop-usb-crashpad")]
pub(crate) use tools::program_crashpad;

#[cfg(feature = "desktop-usb-extra")]
mod supplement;
#[cfg(feature = "desktop-usb-extra")]
pub(crate) use supplement::supplement_files;

#[cfg(any(feature = "source-desktop-index", feature = "desktop-usb-index"))]
use super::{INDEX, index::System};
#[cfg(any(feature = "source-desktop-index", feature = "desktop-usb-index"))]
use orbita_linux_abi::ARCHIVE_INDEX_BYTES;
#[cfg(not(any(feature = "source-desktop-index", feature = "desktop-usb-index")))]
type System = Weak<dyn FileSource>;

#[cfg(any(feature = "source-desktop-index", feature = "desktop-usb-index"))]
struct Metadata<const BYTES: usize> {
    file: Source,
    cluster: u32,
}

#[cfg(any(feature = "source-desktop-index", feature = "desktop-usb-index"))]
impl<const BYTES: usize> FileSource for Metadata<BYTES> {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        if self.file.range_failed() || self.file.range_len() != Some(BYTES) {
            return Err(FsError::InvalidHandle);
        }
        if crate::ALLOCATOR.stats().free_bytes < BYTES + (8 << 20) {
            return Err(FsError::NoSpace);
        }
        let start = crate::abi::foreign::source::micros();
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(BYTES)
            .map_err(|_| FsError::NoSpace)?;
        bytes.resize(BYTES, 0);
        let mut offset = 0;
        for part in bytes.chunks_mut(64 * 1024) {
            if self.file.read_at(offset, part)? != part.len() {
                return Err(FsError::Corrupted);
            }
            offset += part.len();
        }
        if self.file.range_failed() {
            return Err(FsError::InvalidHandle);
        }
        let loaded = crate::abi::foreign::source::micros();
        let cluster = self.cluster;
        if cfg!(feature = "test-kit") {
            log_record_fmt(format_args!(
                "packages: acquisition bytes={BYTES} cluster={cluster} read_us={} finish_us=0 begin_us={start}",
                loaded.saturating_sub(start),
            ));
        }
        if cfg!(feature = "test-kit") {
            log_record_fmt(format_args!(
                "packages: read on demand bytes={BYTES} cluster={cluster}"
            ));
        }
        Ok(Arc::new(bytes))
    }

    fn range_failed(&self) -> bool {
        self.file.range_failed()
    }
}

#[cfg(any(feature = "source-desktop-index", feature = "desktop-usb-index"))]
fn install_pair<const BYTES: usize>(
    fs: &mut MemoryVolume,
    mount: &Mount,
    entry: &FatDirEntry,
    item: &FatDirEntry,
    volume: (&str, usize),
    index_path: &str,
) -> Result<System, FsError> {
    // OrbitaFS always publishes a canonical lower-case name. The frozen
    // FAT handle must still match the directory's exact 8.3 spelling.
    let index_origin = format!("/system/{}", item.name);
    let origin = format!("/system/{}", entry.name);
    // The applications profile already retains checked mirrored links for
    // related resources on this frozen mount. Let indexed system data use
    // them too. No library page or index is fetched during registration.
    #[cfg(feature = "desktop-usb-apps")]
    let (file, payload) = mount.deferred_data_pair((&index_origin, item), (&origin, entry))?;
    #[cfg(not(feature = "desktop-usb-apps"))]
    let (file, payload) = (mount.deferred(&index_origin, item)?, mount.deferred(&origin, entry)?);
    let metadata = Arc::new(Metadata::<BYTES> {
        file,
        cluster: item.first_cluster,
    });
    let tar = Arc::new(payload);
    let archive = install(fs, volume.0, volume.1, 0o444, tar)?;
    match install(fs, index_path, BYTES, 0o444, metadata) {
        Ok(index) => Ok(System { archive, index }),
        Err(e) => {
            let _ = fs.remove_path(volume.0);
            Err(e)
        }
    }
}

#[cfg(any(feature = "source-desktop-index", feature = "desktop-usb-index"))]
pub(crate) fn system_files(
    fs: &MemoryVolume,
) -> Result<(Arc<dyn FileSource>, Arc<dyn FileSource>), FsError> {
    CATALOG.get().and_then(|catalog| catalog.system.as_ref())
        .ok_or(FsError::Unsupported)?.open(fs)
}

struct Program {
    path: String,
    checked: Weak<dyn FileSource>,
    file: Weak<Source>,
}

#[cfg(feature = "desktop-tcp-pages")]
use orbita_compat::native::image::source::pages::{Installed, Verified};

#[cfg(feature = "desktop-tcp-pages")]
const CLIENT_PATH: &str = "/programs/Telegram";
#[cfg(feature = "desktop-tcp-meter")]
pub(crate) static PAGE_METER: orbita_compat::native::image::source::pages::Meter =
    orbita_compat::native::image::source::pages::Meter::new(crate::abi::foreign::source::micros);
#[cfg(feature = "desktop-tcp-pages")]
const CLIENT_BYTES: usize = 279_234_536;
#[cfg(feature = "desktop-tcp-pages")]
const CLIENT_PAGES: &[u8; CLIENT_BYTES.div_ceil(4096) * 32] =
    include_bytes!(concat!(env!("OUT_DIR"), "/desktop-client-pages"));

// The catalog and a launch both refer to the installed OrbitaFS version.
// The receipt is never issued by the application or read from the volume.
#[cfg(feature = "desktop-tcp-pages")]
pub(crate) fn page_receipt(path: &str) -> Option<&'static Installed> {
    if path != CLIENT_PATH { return None; }
    CATALOG.get()?.receipt.as_ref()
}

#[cfg(feature = "desktop-tcp-retain")]
pub(crate) fn collect_client_pages(now_ms: u64) {
    if let Some(version) = page_receipt(CLIENT_PATH) {
        version.collect_retained(now_ms);
    }
}

struct Catalog {
    #[cfg(feature = "desktop-usb-origin")]
    origin: Option<origin::Registered>,
    #[cfg(feature = "desktop-tcp-pages")]
    receipt: Option<Installed>,
    system: Option<System>,
    #[cfg(feature = "desktop-usb-extra")]
    extra: Option<System>,
    #[cfg(feature = "desktop-usb-resources")]
    data: resources::Registered,
    #[cfg(any(feature = "desktop-usb-tools", feature = "desktop-usb-crashpad"))]
    tool: Option<tools::Registered>,
    entries: Vec<Program>,
}

static CATALOG: Once<Catalog> = Once::new();

#[cfg(not(any(feature = "source-desktop-index", feature = "desktop-usb-index")))]
struct Libraries {
    mount: Mount,
    entry: FatDirEntry,
    digest: Once<[u8; 32]>,
}

#[cfg(not(any(feature = "source-desktop-index", feature = "desktop-usb-index")))]
impl FileSource for Libraries {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        if crate::ALLOCATOR.stats().free_bytes < VOLUME_BYTES + (8 << 20) {
            return Err(FsError::NoSpace);
        }
        #[cfg(feature = "test-kit")]
        let start = crate::abi::foreign::source::micros();
        #[cfg(any(feature = "desktop-volume-quad",
            all(feature = "desktop-usb-archive-both", not(feature = "desktop-usb-quad"))))]
        let (pending, _reads) = self
            .mount
            .with_paired_archive_links(|fat| DesktopTransfer::read(fat, &self.entry))?;
        #[cfg(all(feature = "desktop-usb-pair", not(feature = "desktop-volume-quad"),
            any(not(feature = "desktop-usb-archive-both"), feature = "desktop-usb-quad")))]
        let (pending, _reads) = self
            .mount
            .with_paired_volume(|fat| DesktopTransfer::read(fat, &self.entry))?;
        #[cfg(all(feature = "desktop-usb-links", not(feature = "desktop-usb-pair")))]
        let pending = self
            .mount
            .with_archive_links(|fat| DesktopTransfer::read(fat, &self.entry))?;
        #[cfg(not(any(feature = "desktop-usb-pair", feature = "desktop-usb-links")))]
        let pending = self
            .mount
            .with_volume(|fat| DesktopTransfer::read(fat, &self.entry))?;
        #[cfg(feature = "test-kit")]
        let loaded = crate::abi::foreign::source::micros();
        #[cfg(feature = "test-kit")]
        let callback = pending.callback_bytes();
        let bytes = pending.finish(&self.digest)?;
        if !self.mount.is_live() {
            return Err(FsError::InvalidHandle);
        }
        #[cfg(feature = "desktop-usb-hold")]
        {
            // Nothing in this slot grants access. The exact, still live
            // CheckedSource must authorize every lookup, even on a hit.
            let free = crate::ALLOCATOR.stats().free_bytes;
            let previous = HELD.lock().remember(&bytes, free);
            drop(previous);
        }
        #[cfg(feature = "test-kit")]
        {
            let now = crate::abi::foreign::source::micros();
            let cluster = self.entry.first_cluster;
            #[cfg(all(feature = "desktop-usb-pair", not(feature = "desktop-usb-quad")))]
            log_record_fmt(format_args!(
                "packages: usb observed commands={} pairs={} sectors={}",
                _reads.commands, _reads.pairs, _reads.sectors,
            ));
            #[cfg(feature = "desktop-usb-quad")]
            log_record_fmt(format_args!(
                "packages: usb observed commands={} pairs={} quads={} sectors={}",
                _reads.commands, _reads.pairs, _reads.quads, _reads.sectors,
            ));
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
        }
        Ok(bytes)
    }

    fn range_failed(&self) -> bool {
        !self.mount.is_live()
    }
}

struct SystemFiles {
    archive: FatDirEntry,
    #[cfg(any(feature = "source-desktop-index", feature = "desktop-usb-index"))]
    index: FatDirEntry,
    #[cfg(feature = "desktop-usb-extra")]
    extra: Option<(FatDirEntry, FatDirEntry)>,
}

// Discover the complete set in one frozen directory listing. Retain only
// the checked descriptors until installation, without reading file data.
fn archive(fat: &mut FatVolume<'_>) -> Result<SystemFiles, FsError> {
    select_system(fat.list_dir("/system").map_err(|_| FsError::NotFound)?)
}

fn select_system(mut files: Vec<FatDirEntry>) -> Result<SystemFiles, FsError> {
    #[cfg(feature = "desktop-usb-extra")]
    let more = supplement::locate(&files)?.is_some();

    let mut take = |name: &str, bytes: usize| {
        let mut candidates = files.iter().enumerate()
            .filter(|(_, f)| f.name.eq_ignore_ascii_case(name));
        let (i, file) = candidates.next().ok_or(FsError::NotFound)?;
        if file.is_dir || file.size as usize != bytes || candidates.next().is_some() {
            return Err(FsError::Corrupted);
        }
        Ok(files.swap_remove(i))
    };
    let archive = take("desktop.tar", VOLUME_BYTES)?;
    #[cfg(any(feature = "source-desktop-index", feature = "desktop-usb-index"))]
    let index = {
        let file = take("desktop.idx", ARCHIVE_INDEX_BYTES)?;
        if file.first_cluster == archive.first_cluster {
            return Err(FsError::Corrupted);
        }
        file
    };
    #[cfg(feature = "desktop-usb-extra")]
    let extra = if more {
        use orbita_compat::native::image::source::{EXTRA_BYTES, EXTRA_INDEX_BYTES};
        Some((take("extra.tar", EXTRA_BYTES)?, take("extra.idx", EXTRA_INDEX_BYTES)?))
    } else {
        None
    };
    Ok(SystemFiles {
        archive,
        #[cfg(any(feature = "source-desktop-index", feature = "desktop-usb-index"))]
        index,
        #[cfg(feature = "desktop-usb-extra")]
        extra,
    })
}

#[test]
fn system_selection_consumes_exactly_the_required_files() {
    let tar = FatDirEntry {
        name: "DESKTOP.TAR".into(), is_dir: false, size: VOLUME_BYTES as u32, first_cluster: 2,
    };
    let mut other = tar.clone();
    other.name = "notes.txt".into();
    other.first_cluster = 9;
    let mut files = alloc::vec![other, tar.clone()];
    #[cfg(any(feature = "source-desktop-index", feature = "desktop-usb-index"))]
    {
        assert!(select_system(files.clone()).is_err());
        files.insert(0, FatDirEntry {
            name: "desktop.idx".into(), is_dir: false, first_cluster: 4,
            size: ARCHIVE_INDEX_BYTES as u32,
        });
        let mut alias = files.clone();
        alias[0].first_cluster = tar.first_cluster;
        assert!(select_system(alias).is_err());
    }
    let selected = select_system(files.clone()).unwrap();
    assert_eq!(selected.archive.first_cluster, 2);
    #[cfg(any(feature = "source-desktop-index", feature = "desktop-usb-index"))]
    assert_eq!(selected.index.first_cluster, 4);
    #[cfg(feature = "desktop-usb-extra")]
    assert!(selected.extra.is_none());
    let mut duplicate = tar;
    duplicate.name = "desktop.tar".into();
    files.push(duplicate);
    assert!(select_system(files.clone()).is_err());
    files.pop();
    files.last_mut().unwrap().size -= 1;
    assert!(select_system(files.clone()).is_err());
    files.pop();
    assert!(select_system(files).is_err());
}

struct Inventory {
    #[cfg(feature = "desktop-usb-origin")]
    origin: Option<origin::Selection>,
    system: Option<SystemFiles>,
    entries: Vec<(String, FatDirEntry)>,
    #[cfg(feature = "desktop-usb-resources")]
    data: Vec<resources::Item>,
    #[cfg(any(feature = "desktop-usb-tools", feature = "desktop-usb-crashpad"))]
    tool: Option<tools::Entries>,
}

fn inventory(fat: &mut FatVolume<'_>) -> Result<Inventory, FsError> {
    // Only a build with the embedded desktop libraries can run compact
    // clients. Disk-only test profiles retain their old catalog contract.
    let minimum = if cfg!(feature = "desktop-usb-files") {
        orbita_compat::native::image::source::MIN_COMPACT_FILE
    } else {
        orbita_compat::MAX_FILE
    };
    let mut entries = Vec::new();
    #[cfg(feature = "desktop-usb-resources")]
    let mut folders = Vec::new();
    #[cfg(any(feature = "desktop-usb-tools", feature = "desktop-usb-crashpad"))]
    let mut tool = None;
    #[cfg(feature = "desktop-usb-origin")]
    let mut private = None;
    for entry in fat.list_dir("/programs").map_err(|_| FsError::NotFound)? {
        #[cfg(feature = "desktop-usb-origin")]
        if entry.name.eq_ignore_ascii_case("Discord.tools") {
            if private.replace(entry).is_some() { return Err(FsError::Corrupted); }
            continue;
        }
        #[cfg(any(feature = "desktop-usb-tools", feature = "desktop-usb-crashpad"))]
        if entry.is_dir && entry.name.to_ascii_lowercase().ends_with(".tools") {
            if tool.replace(entry).is_some() { return Err(FsError::Corrupted); }
            continue;
        }
        #[cfg(feature = "desktop-usb-resources")]
        if entry.is_dir && entry.name.to_ascii_lowercase().ends_with(".files") {
            if folders.len() == 128 { return Err(FsError::Corrupted); }
            folders.try_reserve(1).map_err(|_| FsError::NoSpace)?;
            folders.push(entry);
            continue;
        }
        if entry.is_dir || !(minimum..=MAX_DESKTOP_FILE).contains(&(entry.size as usize)) {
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
    // A compact-only medium has no dependency on a separate archive.
    // A mixed medium keeps all archive and optional index checks.
    let large = entries.iter().any(|(_, e)| e.size as usize >= orbita_compat::MAX_FILE);
    let system = if large { Some(archive(fat)?) } else { None };
    #[cfg(feature = "desktop-usb-resources")]
    let data = resources::discover(fat, folders, &entries)?;
    #[cfg(any(feature = "desktop-usb-tools", feature = "desktop-usb-crashpad"))]
    let tool = tool.map(|dir| tools::discover(fat, dir, &entries)).transpose()?;
    Ok(Inventory {
        #[cfg(feature = "desktop-usb-origin")]
        origin: origin::discover(fat, private, &entries)?,
        system, entries,
        #[cfg(any(feature = "desktop-usb-tools", feature = "desktop-usb-crashpad"))]
        tool,
        #[cfg(feature = "desktop-usb-resources")]
        data,
    })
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
    finish_install(fs, path, mode)
}

fn finish_install(
    fs: &mut MemoryVolume, path: &str, mode: u16,
) -> Result<Weak<dyn FileSource>, FsError> {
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
    #[cfg(feature = "desktop-tcp-pages")]
    let mut receipt = None;
    #[cfg(feature = "desktop-usb-origin")]
    let mut origin = None;
    let Inventory {
        #[cfg(feature = "desktop-usb-origin")]
        origin: private,
        system: entry, entries: programs,
        #[cfg(any(feature = "desktop-usb-tools", feature = "desktop-usb-crashpad"))]
        tool: child,
        #[cfg(feature = "desktop-usb-resources")]
        data: items,
    } = mount.with_volume(inventory)?;
    #[cfg(feature = "desktop-usb-resources")]
    let mut data = resources::Registered::default();
    #[cfg(any(feature = "desktop-usb-tools", feature = "desktop-usb-crashpad"))]
    let mut tool = None;
    fs.create_dir_all("/system")?;
    fs.create_dir_all("/programs")?;
    let mut entries = Vec::new();
    entries
        .try_reserve_exact(programs.len())
        .map_err(|_| FsError::NoSpace)?;
    #[cfg(any(feature = "source-desktop-index", feature = "desktop-usb-index"))]
    let system = entry.as_ref().map(|files| install_pair::<ARCHIVE_INDEX_BYTES>(
        fs, mount, &files.archive, &files.index, (LIBRARIES, VOLUME_BYTES), INDEX,
    )).transpose()?;
    #[cfg(not(any(feature = "source-desktop-index", feature = "desktop-usb-index")))]
    let system = entry.map(|entry| install(
        fs,
        LIBRARIES,
        VOLUME_BYTES,
        0o444,
        Arc::new(Libraries {
            mount: mount.clone(),
            entry: entry.archive,
            digest: Once::new(),
        }),
    )).transpose()?;
    #[cfg(feature = "desktop-usb-extra")]
    let mut extra = None;
    let result = (|| {
        #[cfg(feature = "desktop-usb-extra")]
        if let Some((tar, index)) = entry.and_then(|files| files.extra) {
            extra = Some(supplement::register(fs, mount, &tar, &index)?);
        }
        for (path, item) in programs {
            let file = mount.deferred(&path, &item)?;
            #[cfg(all(feature = "desktop-r128", not(feature = "desktop-tcp-quad")))]
            let file = file.with_program_pairs();
            #[cfg(all(feature = "desktop-tcp-quad", not(feature = "desktop-tcp-512k")))]
            let file = file.with_program_quads();
            #[cfg(feature = "desktop-tcp-512k")]
            let file = file.with_program_512k();
            let file = Arc::new(file);
            #[cfg(not(feature = "desktop-usb-crashpad"))]
            let source = file.clone();
            #[cfg(feature = "desktop-usb-crashpad")]
            let source = tools::owner_source(&path, child.is_some(), file.clone())?;
            #[cfg(feature = "desktop-usb-origin")]
            if path == origin::APP {
                let entry = private.as_ref().ok_or(FsError::Corrupted)?;
                let bound = origin::register(fs, mount, source, entry)?;
                entries.push(Program {
                    path,
                    checked: Arc::downgrade(bound.pair.owner()),
                    file: Arc::downgrade(&file),
                });
                origin = Some(bound);
                continue;
            }
            #[cfg(feature = "desktop-tcp-pages")]
            let checked = if path == CLIENT_PATH && item.size as usize == CLIENT_BYTES {
                let pages = Verified::new(source, CLIENT_PAGES, CLIENT_BYTES)?;
                #[cfg(feature = "desktop-tcp-meter")]
                let pages = pages.metered(&PAGE_METER);
                #[cfg(feature = "desktop-tcp-retain")]
                let version = pages.install_retained(fs, &path, || crate::ALLOCATOR.stats().free_bytes)?;
                #[cfg(not(feature = "desktop-tcp-retain"))]
                let version = pages.install(fs, &path)?;
                receipt = Some(version);
                finish_install(fs, &path, 0o555)?
            } else {
                install(fs, &path, item.size as usize, 0o555, source)?
            };
            #[cfg(not(feature = "desktop-tcp-pages"))]
            let checked = install(fs, &path, item.size as usize, 0o555, source)?;
            entries.push(Program {
                path,
                checked,
                file: Arc::downgrade(&file),
            });
        }
        #[cfg(feature = "desktop-usb-resources")]
        data.install(fs, mount, items)?;
        #[cfg(any(feature = "desktop-usb-tools", feature = "desktop-usb-crashpad"))]
        if let Some(entry) = child {
            tool = Some(tools::register(fs, mount, entry)?);
        }
        if !mount.is_live() {
            return Err(FsError::InvalidHandle);
        }
        Ok(())
    })();
    if let Err(e) = result {
        #[cfg(any(feature = "desktop-usb-tools", feature = "desktop-usb-crashpad"))]
        if let Some(tool) = tool { tool.rollback(fs); }
        #[cfg(feature = "desktop-usb-resources")]
        data.rollback(fs);
        #[cfg(feature = "desktop-usb-origin")]
        if let Some(registered) = origin { registered.rollback(fs); }
        for file in entries {
            let _ = fs.remove_path(&file.path);
        }
        #[cfg(feature = "desktop-usb-extra")]
        if extra.is_some() {
            supplement::remove(fs);
        }
        if system.is_some() {
            #[cfg(any(feature = "source-desktop-index", feature = "desktop-usb-index"))]
            let _ = fs.remove_path(INDEX);
            let _ = fs.remove_path(LIBRARIES);
        }
        return Err(e);
    }
    let count = entries.len();
    // Only the boot processor, before handing the volume to the desktop.
    CATALOG.call_once(|| Catalog {
        #[cfg(feature = "desktop-usb-origin")]
        origin,
        #[cfg(feature = "desktop-tcp-pages")]
        receipt,
        system,
        #[cfg(any(feature = "desktop-usb-tools", feature = "desktop-usb-crashpad"))]
        tool,
        #[cfg(feature = "desktop-usb-extra")]
        extra,
        #[cfg(feature = "desktop-usb-resources")]
        data,
        entries,
    });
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
    let count = register(fs, &mount).map_err(|error| {
        mount.retire();
        log_record_fmt(format_args!("desktop-usb: refused catalog {error:?}"));
        "invalid USB program catalog"
    })?;
    #[cfg(all(feature = "test-android-source-usb", target_os = "uefi"))]
    match orbita_apk::storage::attach_usb_source(fs, &mount) {
        Ok(()) => log_record_fmt(format_args!("apk-usb: Telegram FOSS deferred")),
        Err(error) => log_record_fmt(format_args!("apk-usb: refused source {error:?}")),
    }
    Ok(count)
}

pub(crate) fn disk_source(fs: &MemoryVolume, path: &str) -> Result<Arc<dyn FileSource>, FsError> {
    let catalog = CATALOG.get().ok_or(FsError::Unsupported)?;
    let program = catalog
        .entries
        .iter()
        .find(|entry| entry.path == path)
        .ok_or(FsError::PermissionDenied)?;
    let source = fs.file_source(path)?;
    if !program.checked.ptr_eq(&Arc::downgrade(&source)) || source.range_failed() {
        return Err(FsError::PermissionDenied);
    }
    if source.range_len().ok_or(FsError::Unsupported)? >= orbita_compat::MAX_FILE {
        #[cfg(any(feature = "source-desktop-index", feature = "desktop-usb-index"))]
        system_files(fs)?;
        #[cfg(not(any(feature = "source-desktop-index", feature = "desktop-usb-index")))]
        {
            let checked = catalog.system.as_ref().ok_or(FsError::Unsupported)?;
            let system = fs.file_source(LIBRARIES)?;
            if !checked.ptr_eq(&Arc::downgrade(&system)) || system.range_failed() {
                return Err(FsError::PermissionDenied);
            }
        }
    }
    Ok(source)
}

/// Snapshot a single registered source without any device work or file load.
pub(crate) fn program_counts(name: &str) -> Option<orbita_fs::fat::frozen::ReadCounts> {
    CATALOG
        .get()
        .and_then(|catalog| {
            catalog
                .entries
                .iter()
                .find(|item| item.path.strip_prefix("/programs/") == Some(name))
        })
        .and_then(|item| item.file.upgrade())
        .and_then(|file| file.counts())
}

/// Read the counters of the selected file only. No device work here.
pub(crate) fn report(stage: &'static str, time: u64, name: &str) {
    if cfg!(all(feature = "desktop-usb-files", not(feature = "test-kit"))) {
        return;
    }
    let Some(c) = program_counts(name) else {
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
    #[cfg(any(feature = "source-desktop-index", feature = "desktop-usb-index"))]
    if let Some(system) = CATALOG.get().and_then(|catalog| catalog.system.as_ref()) {
        system.report(stage, time);
    }
}
