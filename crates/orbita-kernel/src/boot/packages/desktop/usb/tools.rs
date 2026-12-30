//! One explicitly bound subordinate program. The USB spelling is kept
//! separate from the hidden OrbitaFS inode and from every data descriptor.
//! Only a launch of the exact parent may obtain this checked file.
use super::{
    Arc, CATALOG, FatDirEntry, FatVolume, FileSource, FsError, InodePermissions, MemoryVolume,
    Mount, Program, String, disk_source, format, install,
};
use orbita_fs::{AccessRequest, InodeId};
#[cfg(feature = "desktop-usb-tools")]
use sha2::{Digest, Sha256};
#[cfg(feature = "desktop-usb-crashpad")]
use orbita_compat::native::image::source::crashpad::{
    OWNER, HANDLER as NAME, BROWSER_BYTES as OWNER_BYTES, HANDLER_BYTES as SIZE,
};

use orbita_compat::native::image::source::pages;
#[cfg(feature = "desktop-usb-widget")]
use alloc::vec::Vec;
#[cfg(feature = "desktop-usb-widget")]
mod widget;

pub(super) struct Entries {
    handler: FatDirEntry,
    #[cfg(feature = "desktop-usb-widget")]
    widget: FatDirEntry,
}

// Only the compact Discord parent is authenticated as a complete buffer.
#[cfg(feature = "desktop-usb-tools")]
const OWNER: &str = "discord";
#[cfg(feature = "desktop-usb-tools")]
const NAME: &str = "updater_bootstrap";
#[cfg(feature = "desktop-usb-tools")]
const OWNER_BYTES: usize = 398_448;
#[cfg(feature = "desktop-usb-tools")]
const SIZE: usize = 9_678_384;
#[cfg(feature = "desktop-usb-tools")]
const OWNER_DIGEST: [u8; 32] = [
    0xbe, 0xa0, 0xdd, 0x24, 0x73, 0x43, 0xc7, 0x21, 0x68, 0x95, 0x78, 0x49, 0x22, 0x84, 0x57, 0x16,
    0xaf, 0x34, 0x0d, 0x7a, 0xa3, 0x72, 0xf0, 0x0b, 0xcf, 0xbe, 0xdf, 0x2f, 0x51, 0x38, 0xfb, 0x23,
];
const PAGES: &[u8; SIZE.div_ceil(4096) * 32] = include_bytes!(concat!(env!("OUT_DIR"), "/desktop-tool-pages"));

pub(super) struct Registered {
    file: Program,
    inode: InodeId,
    folder: InodeId,
    #[cfg(feature = "desktop-usb-widget")]
    widget: widget::Library,
}

fn root() -> String { format!("/programs/.{OWNER}.tools") }

pub(super) fn discover(
    fat: &mut FatVolume<'_>, folder: FatDirEntry, programs: &[(String, FatDirEntry)],
) -> Result<Entries, FsError> {
    let owner = format!("/programs/{OWNER}");
    let origin = format!("{owner}.tools");
    if !folder.is_dir || folder.size != 0 || folder.name != format!("{OWNER}.tools")
        || !programs.iter().any(|(path, file)| path == &owner && file.size as usize == OWNER_BYTES)
        || programs.iter().any(|(path, _)| path.eq_ignore_ascii_case(&origin))
    {
        return Err(FsError::Corrupted);
    }
    let mut entries = fat.list_dir(&origin).map_err(|_| FsError::Corrupted)?;
    #[cfg(feature = "desktop-usb-widget")]
    let widget = widget::take(&mut entries, folder.first_cluster, programs)?;
    let entry = entries.pop().ok_or(FsError::Corrupted)?;
    if !entries.is_empty() || entry.is_dir || entry.size as usize != SIZE || entry.name != NAME
        || entry.first_cluster < 2 || entry.first_cluster == folder.first_cluster
        || programs.iter().any(|(_, file)| file.first_cluster == entry.first_cluster)
    {
        return Err(FsError::Corrupted);
    }
    Ok(Entries {
        handler: entry,
        #[cfg(feature = "desktop-usb-widget")]
        widget,
    })
}

pub(super) fn register(
    fs: &mut MemoryVolume, mount: &Mount, entries: Entries,
) -> Result<Registered, FsError> {
    let entry = entries.handler;
    let root = root();
    if !matches!(fs.stat_path_nofollow(&root), Err(FsError::NotFound)) {
        return Err(FsError::AlreadyExists);
    }
    let path = format!("{root}/{NAME}");
    let raw = mount.deferred(&format!("/programs/{OWNER}.tools/{NAME}"), &entry)?;
    #[cfg(feature = "desktop-tool-pair")]
    let raw = raw.with_program_pairs();
    let raw = Arc::new(raw);
    let file = Arc::downgrade(&raw);
    let source = Arc::new(pages::Verified::new(raw, PAGES, SIZE)?);
    fs.create_dir_all(&root)?;
    let result = (|| {
        fs.set_owner_path(&root, 0, 0)?;
        fs.set_permissions_path(&root, InodePermissions(0o555))?;
        let folder = fs.stat_path_nofollow(&root)?.inode;
        let checked = install(fs, &path, SIZE, 0o555, source)?;
        let inode = fs.metadata_literal_file(&path)?.inode;
        #[cfg(feature = "desktop-usb-widget")]
        let widget = widget::Library::register(fs, mount, &entries.widget)?;
        Ok(Registered {
            file: Program { path: path.clone(), checked, file }, inode, folder,
            #[cfg(feature = "desktop-usb-widget")]
            widget,
        })
    })();
    if result.is_err() {
        let _ = fs.remove_path(&path);
        let _ = fs.remove_path(&root);
    }
    result
}

impl Registered {
    pub(super) fn rollback(self, fs: &mut MemoryVolume) {
        #[cfg(feature = "desktop-usb-widget")]
        self.widget.rollback(fs);
        let _ = fs.remove_path(&self.file.path);
        let _ = fs.remove_path(&root());
    }

    fn selected(&self, fs: &MemoryVolume, uid: u32) -> Result<Arc<dyn FileSource>, FsError> {
        let folder = fs.stat_path_nofollow(&root())?;
        let path = &self.file.path;
        let metadata = fs.metadata_literal_file(path)?;
        let caps = fs.capability_sets_path(path)?;
        let source = fs.file_source(path)?;
        if !folder.is_directory() || folder.inode != self.folder || folder.uid != 0 || folder.gid != 0
            || folder.permissions.0 != 0o555 || metadata.inode != self.inode || metadata.uid != 0
            || metadata.gid != 0 || metadata.permissions.0 != 0o555 || metadata.size_bytes != SIZE as u64
            || caps.permitted != 0 || caps.inheritable != 0 || caps.effective
            || !self.file.checked.ptr_eq(&Arc::downgrade(&source)) || source.range_failed()
            || source.range_len() != Some(SIZE)
            || self.file.file.upgrade().is_none_or(|file| file.range_failed())
        {
            return Err(FsError::PermissionDenied);
        }
        fs.check_access_path(path, uid, uid, AccessRequest { execute: true, ..AccessRequest::READ })?;
        #[cfg(feature = "desktop-usb-widget")]
        self.widget.check(fs, uid)?;
        Ok(source)
    }
}

/// The menu may identify an eligible pair by size and catalog registration.
/// This grants nothing. The selected source, hidden helper and all data are
/// verified again before the kernel installs the per-job network grant.
#[cfg(feature = "desktop-usb-tools")]
pub(crate) fn tool_network_profile(
    path: &str, size: usize,
) -> Option<(&'static str, &'static [(&'static str, [u8; 32])])> {
    const FILES: &[(&str, [u8; 32])] = &[("launcher.conf", [
        0xea, 0x91, 0x34, 0xc9, 0x0b, 0x67, 0x88, 0xa6, 0xf2, 0x31, 0x8a, 0x31, 0xc6, 0x7d, 0xe3, 0x49,
        0xcb, 0x67, 0xa2, 0x7d, 0xa7, 0xc3, 0x18, 0xd1, 0x8b, 0x1b, 0x83, 0x86, 0x83, 0x40, 0x01, 0xa1,
    ])];
    CATALOG.get()?.tool.as_ref()?;
    (path.strip_prefix("/programs/") == Some(OWNER) && size == OWNER_BYTES)
        .then_some(("Discord · updater_bootstrap", FILES))
}

#[cfg(feature = "desktop-usb-tools")]
pub(crate) fn program_tool(
    fs: &mut MemoryVolume, uid: u32, path: &str, bytes: &[u8],
) -> Result<Option<(&'static str, Arc<dyn FileSource>)>, FsError> {
    let catalog = CATALOG.get().ok_or(FsError::Unsupported)?;
    let Some(tool) = &catalog.tool else { return Ok(None) };
    if path.strip_prefix("/programs/") != Some(OWNER) { return Ok(None); }
    let selected = orbita_compat::native::image::source::selected_source(fs, uid, path)?;
    if !Arc::ptr_eq(&disk_source(fs, path)?, &selected) || bytes.len() != OWNER_BYTES
        || selected.range_len() != Some(OWNER_BYTES) || Sha256::digest(bytes)[..] != OWNER_DIGEST
    {
        return Err(FsError::PermissionDenied);
    }
    Ok(Some((NAME, tool.selected(fs, uid)?)))
}

#[cfg(feature = "desktop-usb-crashpad")]
const OWNER_PAGES: &[u8; OWNER_BYTES.div_ceil(4096) * 32] =
    include_bytes!(concat!(env!("OUT_DIR"), "/desktop-owner-pages"));

// Wrap the parent before publishing its inode. All metadata, page faults,
// ordinary reads and re-exec encounters must use the same verified bytes.
#[cfg(feature = "desktop-usb-crashpad")]
pub(super) fn owner_source(
    path: &str, paired: bool, raw: Arc<dyn FileSource>,
) -> Result<Arc<dyn FileSource>, FsError> {
    if paired && path.strip_prefix("/programs/") == Some(OWNER) {
        return Ok(Arc::new(pages::Verified::new(raw, OWNER_PAGES, OWNER_BYTES)?));
    }
    Ok(raw)
}

#[cfg(feature = "desktop-usb-crashpad")]
pub(crate) fn program_crashpad(
    fs: &mut MemoryVolume, uid: u32, path: &str, version: &Arc<dyn FileSource>,
) -> Result<Option<(&'static str, Arc<dyn FileSource>)>, FsError> {
    if path.strip_prefix("/programs/") != Some(OWNER) { return Ok(None); }
    let catalog = CATALOG.get().ok_or(FsError::Unsupported)?;
    let Some(tool) = &catalog.tool else { return Ok(None) };
    let selected = orbita_compat::native::image::source::desktop_source(fs, uid, path)?;
    if !Arc::ptr_eq(&disk_source(fs, path)?, &selected)
        || !Arc::ptr_eq(&selected, version) || version.range_failed()
        || version.range_len() != Some(OWNER_BYTES)
    {
        return Err(FsError::PermissionDenied);
    }
    let child = tool.selected(fs, uid)?;
    if Arc::ptr_eq(&child, version) {
        return Err(FsError::PermissionDenied);
    }
    Ok(Some((NAME, child)))
}
