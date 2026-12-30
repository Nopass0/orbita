mod allocation;
mod clock;
use allocation::FileChange;
mod desktop;
pub use desktop::{DesktopDescription, DesktopFiles, DesktopGrant, DesktopHandle};
mod session;
mod source;
mod watch;
pub use watch::{FileAccessWatch, FileRangeView, FileVersionWatch, FileVersionView};
pub use source::{FileRead, FileSource};
use source::FileData;

use alloc::collections::BTreeMap;
mod mirror;
pub(crate) use mirror::HomeAttributes;
pub(crate) mod profile;
use alloc::sync::Arc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::{
    AclEntry, BlockDeviceGeometry, BlockSize, DirectoryCreateOptions, DirectoryCursor, DirectoryHandle,
    DirectoryListing, DirectoryListingEntry, DirectoryOpenOptions, DirectoryRecord, FileCreateOptions,
    FileHandle, FileMode, FileOpenOptions, FileType, FilesystemVolume, FsCapabilities, FsChecksumPolicy,
    FsCompressionPolicy, FsError, FsLayout, FsObjectHandle, FsPartition, InodeId, InodeKind,
    InodeMetadata, InodePermissions, OpenDirectoryHandle, OpenFileHandle, ReadResult,
    Superblock, SuperblockFlags, SyncReport, VolumeId, VolumeInspector, VolumeSpaceStats,
    VolumeStatistics, WriteResult,
};

#[derive(Clone)]
enum MemoryNodeData {
    File(FileData),
    Directory(BTreeMap<String, InodeId>),
    Symlink(String),
}

#[derive(Clone)]
struct MemoryNode {
    metadata: InodeMetadata,
    parent: Option<InodeId>,
    data: MemoryNodeData,
    acl: Option<Vec<AclEntry>>,
    default_acl: Option<Vec<AclEntry>>,
    capabilities: u64,
    inheritable_capabilities: u64,
    capabilities_effective: bool,
    // Count reserved basenames on all links. Only significant immediately
    // below an application's selected root. No paths or reverse directory
    // indexes are stored. Rebuilt from directory entries on Live restore.
    desktop_names: u32,
}

impl MemoryNode {
    // Compute before touching the namespace. Two names for one inode may
    // share a parent. Dropping either must preserve the other name's policy.
    fn desktop_names_after(&self, from: Option<&str>, to: Option<&str>) -> Result<u32, FsError> {
        self.desktop_names
            .checked_sub(u32::from(from.is_some_and(desktop::reserved_name)))
            .ok_or(FsError::Corrupted)?
            .checked_add(u32::from(to.is_some_and(desktop::reserved_name)))
            .ok_or(FsError::NoSpace)
    }

    fn file(inode: InodeId, parent: InodeId, permissions: InodePermissions, mode: FileMode) -> Self {
        Self {
            metadata: InodeMetadata {
                inode,
                kind: InodeKind::File,
                times: crate::FileTimes::default(),
                file_type: FileType::Regular,
                permissions,
                mode,
                uid: 0,
                gid: 0,
                size_bytes: 0,
                blocks: 0,
                generation: 0,
            },
            parent: Some(parent),
            data: MemoryNodeData::File(FileData::Resident(Arc::new(Vec::new()))),
            acl: None,
            default_acl: None,
            capabilities: 0,
            inheritable_capabilities: 0,
            capabilities_effective: false,
            desktop_names: 0,
        }
    }

    fn symlink(inode: InodeId, parent: InodeId, target: String) -> Self {
        let length = target.len() as u64;
        Self {
            metadata: InodeMetadata {
                inode,
                kind: InodeKind::Special,
                times: crate::FileTimes::default(),
                file_type: FileType::Symlink,
                permissions: InodePermissions(0o777),
                mode: FileMode(0o120777),
                uid: 0,
                gid: 0,
                size_bytes: length,
                blocks: 0,
                generation: 0,
            },
            parent: Some(parent),
            data: MemoryNodeData::Symlink(target),
            acl: None,
            default_acl: None,
            capabilities: 0,
            inheritable_capabilities: 0,
            capabilities_effective: false,
            desktop_names: 0,
        }
    }

    fn directory(
        inode: InodeId,
        parent: Option<InodeId>,
        permissions: InodePermissions,
        mode: FileMode,
    ) -> Self {
        Self {
            metadata: InodeMetadata {
                inode,
                kind: InodeKind::Directory,
                times: crate::FileTimes::default(),
                file_type: FileType::Directory,
                permissions,
                mode,
                uid: 0,
                gid: 0,
                size_bytes: 0,
                blocks: 0,
                generation: 0,
            },
            parent,
            data: MemoryNodeData::Directory(BTreeMap::new()),
            acl: None,
            default_acl: None,
            capabilities: 0,
            inheritable_capabilities: 0,
            capabilities_effective: false,
            desktop_names: 0,
        }
    }
}

/// Linux-compatible capability bit positions used by the VFS path checks.
pub const CAP_DAC_OVERRIDE: u64 = 1 << 1;
pub const CAP_FOWNER: u64 = 1 << 3;

/// File capability sets stored on one inode.
///
/// `effective` is the file effective bit: when true, the permitted set also
/// becomes effective after exec. The inheritable set participates in the
/// exec-time intersection with the process inheritable set.
#[derive(Debug, Copy, Clone, Default, Eq, PartialEq)]
pub struct FileCapabilitySets {
    pub permitted: u64,
    pub inheritable: u64,
    pub effective: bool,
}

/// Permission bits requested by a VFS access check.
#[derive(Debug, Copy, Clone, Default, Eq, PartialEq)]
pub struct AccessRequest {
    pub read: bool,
    pub write: bool,
    pub execute: bool,
}

impl AccessRequest {
    pub const NONE: Self = Self { read: false, write: false, execute: false };
    pub const EXECUTE: Self = Self { read: false, write: false, execute: true };
    pub const READ: Self = Self { read: true, write: false, execute: false };
    pub const WRITE: Self = Self { read: false, write: true, execute: false };
    pub const READ_WRITE: Self = Self { read: true, write: true, execute: false };
    pub const CREATE: Self = Self { read: false, write: true, execute: true };
    pub const LIST: Self = Self { read: true, write: false, execute: true };
}

/// In-memory filesystem backend used for the early shell and UI bring-up path.
///
/// This backend is intentionally simple: it provides a real mutable namespace
/// and file contents without pretending to be a durable disk implementation.
pub struct MemoryVolume {
    // Distinguish RAM instances even when a fresh mount reuses the same VolumeId.
    instance: usize,
    revision: u64,
    file_clock: Option<fn() -> Option<u64>>,
    volume: VolumeId,
    geometry: BlockDeviceGeometry,
    layout: FsLayout,
    capabilities: FsCapabilities,
    superblock: Superblock,
    next_inode: u64,
    next_handle: u64,
    session: Option<session::View>,
    session_epoch: u64,
    nodes: BTreeMap<InodeId, MemoryNode>,
    // One parent for each additional hard link. A directory cannot have
    // hard links. Keep repeated values when names share a directory.
    aliases: BTreeMap<InodeId, Vec<InodeId>>,
    handles: BTreeMap<FsObjectHandle, InodeId>,
    // Only live application descriptions keep strong references to leases.
    // Detached bytes stay outside the name and ordinary inode tables.
    desktop_leases: BTreeMap<InodeId, alloc::sync::Weak<desktop::Lease>>,
    desktop_orphans: Vec<desktop::Orphan>,
    desktop_orphan_sweep: Arc<core::sync::atomic::AtomicBool>,
    desktop_lease_sweep: usize,
    watched: watch::Watches,
    // Only the borrowed-slice API needs a volume-owned read pin.
    borrowed: spin::Mutex<Vec<InodeId>>,
}

impl MemoryVolume {
    pub fn new(volume: VolumeId, block_size: BlockSize, block_count: u64, capabilities: FsCapabilities) -> Self {
        let geometry = BlockDeviceGeometry {
            block_size,
            block_count,
        };
        let layout = FsLayout {
            partition: FsPartition {
                volume,
                superblock: crate::BlockAddress(1),
                inode_table: crate::BlockAddress(8),
                journal_start: crate::BlockAddress(128),
            },
            capacity_blocks: block_count,
            reserved: crate::SpaceReservation {
                data_blocks: 8,
                metadata_blocks: 8,
            },
            capabilities,
        };

        let root_inode = InodeId(1);
        let mut nodes = BTreeMap::new();
        nodes.insert(
            root_inode,
            MemoryNode::directory(
                root_inode,
                None,
                InodePermissions(0o755),
                FileMode(0o040755),
            ),
        );

        Self {
            volume,
            geometry,
            layout,
            capabilities,
            superblock: Superblock {
                magic: *b"ORBITAFS",
                version_major: 0,
                version_minor: 1,
                block_size,
                volume_id: volume,
                flags: SuperblockFlags(
                    SuperblockFlags::CLEAN.0 | SuperblockFlags::JOURNAL_PRESENT.0,
                ),
                checksum_policy: FsChecksumPolicy::MetadataAndData,
                compression_policy: FsCompressionPolicy::Adaptive,
                root_inode: root_inode.0,
                journal_inode: 2,
                free_space_root: 3,
                features_crc: capabilities.features.len() as u32,
            },
            instance: {
                use core::sync::atomic::{AtomicUsize, Ordering};
                static NEXT: AtomicUsize = AtomicUsize::new(1);
                NEXT.fetch_add(1, Ordering::Relaxed)
            },
            revision: 0,
            file_clock: None,
            next_inode: 2,
            next_handle: 1,
            session: None,
            session_epoch: 0,
            nodes,
            aliases: BTreeMap::new(),
            handles: BTreeMap::new(),
            desktop_leases: BTreeMap::new(),
            desktop_orphans: Vec::new(),
            desktop_orphan_sweep: Arc::new(core::sync::atomic::AtomicBool::new(false)),
            desktop_lease_sweep: 256,
            watched: watch::Watches::default(),
            borrowed: spin::Mutex::new(Vec::new()),
        }
    }

    /// Monotonic change hint for RAM-backed caches. Read-only access does
    /// not advance it. A failed mutation may conservatively invalidate it.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn create_dir_all(&mut self, path: &str) -> Result<(), FsError> {
        let components = normalize_components(path)?;
        let mut current = InodeId(self.superblock.root_inode);
        for component in components {
            if let Some(child) = self.lookup_child(current, component)? {
                let child_node = self.node(child)?;
                if !child_node.metadata.is_directory() {
                    return Err(FsError::NotDirectory);
                }
                current = child;
            } else {
                let parent_handle = DirectoryHandle(self.handle_for_inode(current));
                let dir = self.create_directory(
                    parent_handle,
                    component,
                    DirectoryCreateOptions {
                        create_parents: true,
                        ..DirectoryCreateOptions::default()
                    },
                )?;
                current = dir.inode;
            }
        }
        Ok(())
    }

    pub fn create_file_path(&mut self, path: &str, contents: &[u8]) -> Result<(), FsError> {
        self.replace_file_path(path, contents)
    }

    /// Writes the complete `contents` to `path` without unlinking an existing
    /// file. A rejected save leaves that file and its open handles intact.
    ///
    /// The parent must exist. Returns `IsDirectory` for directories and
    /// `NoSpace` if growth exceeds the RAM volume or allocation fails.
    /// This guarantee applies to RAM, not the later physical-disk sync.
    pub fn replace_file_path(&mut self, path: &str, contents: &[u8]) -> Result<(), FsError> {
        self.replace_regular_file(path, contents).map(|_| ())
    }

    // Share the exact path policy with descriptor create/truncate without
    // opening a second handle or looking up the resulting path again.
    pub(crate) fn replace_regular_file(
        &mut self, path: &str, contents: &[u8],
    ) -> Result<InodeId, FsError> {
        self.replace_version(path, contents.len(), || {
            let mut data = Vec::new();
            data.try_reserve_exact(contents.len()).map_err(|_| FsError::NoSpace)?;
            data.extend_from_slice(contents);
            Ok(FileData::Resident(Arc::new(data)))
        })
    }

    /// Publish a new regular file using the caller's complete buffer.
    /// One mutable borrow spans literal path validation, quota checks and
    /// insertion. Existing names and aliases are never replaced. A rejected
    /// save leaves no empty placeholder behind. This covers RAM only.
    pub fn create_file_owned_exclusive(&mut self, path: &str, bytes: Vec<u8>) -> Result<(), FsError> {
        match self.metadata_literal_file(path) {
            Ok(_) => return Err(FsError::AlreadyExists),
            Err(FsError::NotFound) => {}
            Err(error) => return Err(error),
        }
        let block_size = self.geometry.block_size;
        let required = (bytes.len() as u64).div_ceil(u64::from(block_size.0));
        self.collect_desktop_orphans();
        if required > self.build_space_stats().free_blocks {
            return Err(FsError::NoSpace);
        }
        let contents = Arc::new(bytes);
        let inode = self.create_regular_exclusive(path)?;
        let node = self.node_mut(inode)?;
        node.data = MemoryNodeData::File(FileData::Resident(contents));
        Self::update_file_blocks(node, block_size);
        Ok(())
    }

    /// Share a complete immutable version between regular files. Paths have
    /// independent metadata and quotas. A later write detaches only its file.
    pub fn install_version(&mut self, path: &str, data: Arc<Vec<u8>>) -> Result<(), FsError> {
        self.replace_version(path, data.len(), || Ok(FileData::Resident(data))).map(|_| ())
    }

    fn replace_version(
        &mut self, path: &str, length: usize, build: impl FnOnce() -> Result<FileData, FsError>,
    ) -> Result<InodeId, FsError> {
        let (parent, name) = self.resolve_parent_path(path)?;
        let existing = self.lookup_child_following(parent, name, 0)?;
        self.replace_version_at(parent, name, existing, length, build)
    }

    // The shell and disk mirror resolve names differently. Use one quota,
    // publication and revision path after either caller selects a target.
    fn replace_version_at(
        &mut self, parent: InodeId, name: &str, existing: Option<InodeId>, length: usize,
        build: impl FnOnce() -> Result<FileData, FsError>,
    ) -> Result<InodeId, FsError> {
        let old_blocks = if let Some(inode) = existing {
            let node = self.node(inode)?;
            if !node.metadata.is_file() {
                return Err(FsError::IsDirectory);
            }
            node.metadata.blocks
        } else {
            0
        };
        let block_size = self.geometry.block_size;
        let required = (length as u64).div_ceil(u64::from(block_size.0));
        self.collect_desktop_orphans();
        if required.saturating_sub(old_blocks) > self.build_space_stats().free_blocks {
            return Err(FsError::NoSpace);
        }

        let replacement = build()?;
        let inode = match existing {
            Some(inode) => inode,
            None => {
                let parent_handle = DirectoryHandle(self.handle_for_inode(parent));
                self.create_file(parent_handle, name, FileCreateOptions::default())?.inode
            }
        };
        let clock = self.file_clock;
        let node = self.node_mut(inode)?;
        node.data = MemoryNodeData::File(replacement);
        if existing.is_some() {
            clock::stamp(clock, &mut node.metadata, false);
        }
        Self::update_file_blocks(node, block_size);
        Ok(inode)
    }

    // create_file itself rejects an existing name without following the
    // final symlink, including a dangling one.
    pub(crate) fn create_regular_exclusive(&mut self, path: &str) -> Result<InodeId, FsError> {
        let (parent, name) = self.resolve_parent_path(path)?;
        let directory = DirectoryHandle(self.handle_for_inode(parent));
        Ok(self.create_file(directory, name, FileCreateOptions::default())?.inode)
    }

    // A single mutable volume borrow covers the lookup and optional create.
    // Unlike replace_regular_file, the existing regular inode is not modified.
    pub(crate) fn open_or_create_regular_file(
        &mut self, path: &str,
    ) -> Result<(InodeId, u64), FsError> {
        let (parent, name) = self.resolve_parent_path(path)?;
        match self.lookup_child(parent, name)? {
            Some(inode) => {
                let node = self.node(inode)?;
                if !node.metadata.is_file() {
                    return Err(FsError::IsDirectory);
                }
                Ok((inode, node.metadata.size_bytes))
            }
            None => {
                let parent_handle = DirectoryHandle(self.handle_for_inode(parent));
                let inode = self.create_file(parent_handle, name, FileCreateOptions::default())?.inode;
                Ok((inode, 0))
            }
        }
    }

    /// Write at a sequential descriptor's current position in a known inode.
    ///
    /// Existing suffix bytes are preserved when a second writer has grown
    /// the file. A cursor beyond EOF after external truncation is rejected:
    /// this path does not create gaps. Bounds and allocation are checked
    /// before replacing any bytes. This is only an in-memory guarantee.
    pub(crate) fn write_regular_file(
        &mut self, inode: InodeId, offset: u64, bytes: &[u8],
    ) -> Result<(), FsError> {
        self.write_range(inode, offset, bytes, false).map(|_| ())
    }

    /// Write to a checked inode at an arbitrary byte offset. A gap to a
    /// non-empty write reads back as zero. Check growth and reserve space
    /// before detaching an immutable version or changing the file.
    pub fn write_file_at(
        &mut self, inode: InodeId, offset: u64, bytes: &[u8],
    ) -> Result<(), FsError> {
        self.write_range(inode, offset, bytes, true).map(|_| ())
    }

    fn write_range(
        &mut self, inode: InodeId, offset: u64, bytes: &[u8], allow_gap: bool,
    ) -> Result<bool, FsError> {
        let offset = usize::try_from(offset).map_err(|_| FsError::InvalidPath)?;
        let end = offset.checked_add(bytes.len()).ok_or(FsError::InvalidPath)?;
        let MemoryNodeData::File(file) = &self.node(inode)?.data else {
            return Err(FsError::IsDirectory);
        };
        let old = file.len();
        if !allow_gap && offset > old {
            return Err(FsError::InvalidPath);
        }
        if bytes.is_empty() {
            return Ok(false);
        }
        // A write covering all old bytes must also work if the medium
        // has disappeared. Only an untouched prefix or suffix needs a read.
        let preserve = old != 0 && (offset != 0 || end < old);
        self.edit_file(inode, FileChange::Write(old.max(end)), preserve, |data| {
            data[offset..end].copy_from_slice(bytes);
        })?;
        Ok(end > old)
    }

    // Validate permissions and quota before loading. A failed load or
    // allocation must leave even the inode generation unchanged.
    fn edit_file(
        &mut self, inode: InodeId, change: FileChange, preserve: bool, edit: impl FnOnce(&mut [u8]),
    ) -> Result<(), FsError> {
        self.session_access(inode, true)?;
        let block_size = self.geometry.block_size;
        let meta = self.nodes.get(&inode).ok_or(FsError::NotFound)?.metadata;
        let plan = change.plan(meta, block_size)?;
        self.collect_desktop_orphans();
        if plan.blocks > meta.blocks && plan.blocks - meta.blocks > self.build_space_stats().free_blocks {
            return Err(FsError::NoSpace);
        }
        let node = self.nodes.get_mut(&inode).ok_or(FsError::NotFound)?;
        let MemoryNodeData::File(file) = &mut node.data else {
            return Err(FsError::IsDirectory);
        };
        edit(file.editable(plan.size, plan.capacity_for(file), preserve)?);
        self.watched.invalidate(inode);
        self.revision = self.revision.wrapping_add(1);
        node.metadata.generation = self.revision;
        Self::update_file_blocks(node, block_size);
        node.metadata.blocks = plan.blocks;
        if plan.updates_mtime {
            clock::stamp(self.file_clock, &mut node.metadata, false);
        }
        self.release_borrows();
        Ok(())
    }

    /// Appends `contents` to a file at `path`.
    ///
    /// `create` allows a missing file to be created in an existing parent.
    /// A directory returns `IsDirectory`. An allocation or capacity
    /// failure leaves the original file bytes untouched.
    pub fn append_file_path(&mut self, path: &str, contents: &[u8], create: bool) -> Result<(), FsError> {
        let (parent, name) = self.resolve_parent_path(path)?;
        let Some(inode) = self.lookup_child(parent, name)? else {
            return if create { self.replace_file_path(path, contents) } else { Err(FsError::NotFound) };
        };
        let metadata = self.node(inode)?.metadata;
        if !metadata.is_file() {
            return Err(FsError::IsDirectory);
        }
        self.write_regular_file(inode, metadata.size_bytes, contents)
    }

    pub(crate) fn publish(&mut self, inode: InodeId, bytes: Arc<Vec<u8>>) -> Result<(), FsError> {
        let block_size = self.geometry.block_size;
        let blocks = (bytes.len() as u64).div_ceil(u64::from(block_size.0));
        let old = self.node(inode)?.metadata.blocks;
        self.collect_desktop_orphans();
        if blocks > old && blocks - old > self.build_space_stats().free_blocks {
            return Err(FsError::NoSpace);
        }
        let clock = self.file_clock;
        let node = self.node_mut(inode)?;
        node.data = MemoryNodeData::File(FileData::Resident(bytes));
        clock::stamp(clock, &mut node.metadata, false);
        Self::update_file_blocks(node, block_size);
        Ok(())
    }

    /// Resolve a regular file by path without registering a volume handle.
    ///
    /// Returns its volume-local inode identity. This identity survives a rename
    /// but does not keep an unlinked file alive. It is for trusted filesystem
    /// consumers, not a capability to expose to applications.
    pub fn resolve_regular_file(&self, path: &str) -> Result<InodeId, FsError> {
        let inode = self.resolve_path(path)?;
        if !self.node(inode)?.metadata.is_file() {
            return Err(FsError::IsDirectory);
        }
        Ok(inode)
    }

    pub fn read_file_path(&mut self, path: &str) -> Result<Vec<u8>, FsError> {
        let version = self.file_version(path)?;
        self.release_borrows();
        let size = version.len();
        source::owned_bytes(version, size)
    }

    /// List a directory by inode. Path-based callers must not pass the inode
    /// number through `inode_for_handle`: handle ids and inode ids are distinct
    /// namespaces and may coincide numerically.
    fn list_inode(
        &self,
        inode: InodeId,
        cursor: DirectoryCursor,
        limit: usize,
    ) -> Result<DirectoryListing, FsError> {
        let node = self.node(inode)?;
        let MemoryNodeData::Directory(children) = &node.data else {
            return Err(FsError::NotDirectory);
        };

        let start = cursor.0 as usize;
        if let Some(view) = self.session.filter(|v| v.homes == inode) {
            return self.session_listing(view, start, limit);
        }
        let mut listing = DirectoryListing::empty();
        for (index, (name, child_inode)) in children.iter().enumerate().skip(start).take(limit) {
            let child = match self.node(*child_inode) {
                Err(FsError::PermissionDenied) if self.has_home_view() => continue,
                child => child?,
            };
            listing.push(DirectoryListingEntry::new(
                name.clone(),
                *child_inode,
                DirectoryRecord::new(
                    file_type_tag(child.metadata.file_type),
                    name.len() as u16,
                    checksum_name(name),
                ),
                child.metadata,
            ));
            listing.total_entries = Some(children.len() as u64);
            if index + 1 < children.len() {
                listing.next_cursor = Some(DirectoryCursor((index + 1) as u64));
            }
        }
        Ok(listing)
    }

    pub fn list_path(&self, path: &str) -> Result<DirectoryListing, FsError> {
        let inode = self.resolve_path(path)?;
        let node = self.node(inode)?;
        if !node.metadata.is_directory() {
            return Err(FsError::NotDirectory);
        }
        self.list_inode(inode, DirectoryCursor(0), usize::MAX)
    }

    pub fn remove_path(&mut self, path: &str) -> Result<(), FsError> {
        let (parent, name) = self.resolve_parent_path(path)?;
        let parent_handle = DirectoryHandle(self.handle_for_inode(parent));
        self.remove_entry(parent_handle, name)
    }

    pub fn rename_path(&mut self, old_path: &str, new_path: &str) -> Result<(), FsError> {
        let (old_parent, old_name) = self.resolve_parent_path(old_path)?;
        let (new_parent, new_name) = self.resolve_parent_path(new_path)?;
        let old_parent_handle = DirectoryHandle(self.handle_for_inode(old_parent));
        let new_parent_handle = DirectoryHandle(self.handle_for_inode(new_parent));
        self.rename_entry(
            old_parent_handle,
            old_name,
            new_parent_handle,
            new_name,
        )
    }

    /// Create a symbolic link at `path` whose stored target is `target`.
    /// The link itself occupies one special inode and does not require the
    /// target to exist yet.
    pub fn create_symlink_path(&mut self, path: &str, target: &str) -> Result<(), FsError> {
        if target.is_empty() || target.len() > 4096 {
            return Err(FsError::InvalidPath);
        }
        let (parent, name) = self.resolve_parent_path(path)?;
        if self.lookup_child(parent, name)?.is_some() {
            return Err(FsError::AlreadyExists);
        }
        let inode = self.allocate_inode();
        let mut link = MemoryNode::symlink(inode, parent, target.to_string());
        link.desktop_names = u32::from(desktop::reserved_name(name));
        self.session_new_node(parent, &mut link)?;
        self.nodes.insert(inode, link);
        let parent_node = self.node_mut(parent)?;
        match &mut parent_node.data {
            MemoryNodeData::Directory(children) => {
                children.insert(name.to_string(), inode);
            }
            _ => return Err(FsError::NotDirectory),
        }
        Ok(())
    }

    /// Create a hard link. The source directory entry is linked without
    /// following a final symlink; directories cannot be hard-linked.
    pub fn create_hard_link_path(&mut self, old_path: &str, new_path: &str) -> Result<(), FsError> {
        let (old_parent, old_name) = self.resolve_parent_path(old_path)?;
        let inode = self.lookup_child(old_parent, old_name)?.ok_or(FsError::NotFound)?;
        self.session_access(inode, true)?;
        let linked = self.node(inode)?;
        if linked.metadata.is_directory() {
            return Err(FsError::IsDirectory);
        }
        let (new_parent, new_name) = self.resolve_parent_path(new_path)?;
        let names = linked.desktop_names_after(None, Some(new_name))?;
        if self.lookup_child(new_parent, new_name)?.is_some() {
            return Err(FsError::AlreadyExists);
        }
        let parent_node = self.node_mut(new_parent)?;
        match &mut parent_node.data {
            MemoryNodeData::Directory(children) => {
                children.insert(new_name.to_string(), inode);
            }
            _ => return Err(FsError::NotDirectory),
        }
        self.watched.invalidate(inode);
        self.aliases.entry(inode).or_default().push(new_parent);
        self.nodes.get_mut(&inode).ok_or(FsError::Corrupted)?.desktop_names = names;
        Ok(())
    }

    /// Read a symbolic link without following its final component.
    pub fn read_link_path(&self, path: &str) -> Result<String, FsError> {
        let (parent, name) = self.resolve_parent_path(path)?;
        let inode = self.lookup_child(parent, name)?.ok_or(FsError::NotFound)?;
        match &self.node(inode)?.data {
            MemoryNodeData::Symlink(target) => Ok(target.clone()),
            _ => Err(FsError::InvalidPath),
        }
    }

    /// Resize a regular file selected by path, following symlinks.
    pub fn truncate_path(&mut self, path: &str, size: u64) -> Result<(), FsError> {
        let inode = self.resolve_regular_file(path)?;
        self.truncate_inode(inode, size)
    }

    /// Flush a regular file selected by path, following symlinks.
    pub fn flush_path(&mut self, path: &str) -> Result<(), FsError> {
        let inode = self.resolve_regular_file(path)?;
        self.flush_inode(inode)
    }

    /// Resize a regular file selected by inode.
    pub fn truncate_inode(&mut self, inode: InodeId, size: u64) -> Result<(), FsError> {
        let handle = FileHandle(self.handle_for_inode(inode));
        self.truncate_file(handle, size)
    }

    /// Resize a file without allocating a descriptor. Reject growth beyond
    /// the remaining volume quota. On error no bytes or metadata change.
    pub fn resize_file_at(&mut self, inode: InodeId, size: u64) -> Result<(), FsError> {
        let meta = self.stat_inode(inode)?;
        if !meta.is_file() {
            return Err(FsError::IsDirectory);
        }
        let size = usize::try_from(size).map_err(|_| FsError::NoSpace)?;
        if size != 0 && meta.size_bytes == size as u64
            && meta.blocks == meta.size_bytes.div_ceil(self.geometry.block_size.as_u64())
        {
            return self.session_access(inode, true);
        }
        self.edit_file(inode, FileChange::Resize(size), size != 0 && meta.size_bytes != 0, |_| {})
    }

    /// Flush a regular file selected by inode.
    pub fn flush_inode(&mut self, inode: InodeId) -> Result<(), FsError> {
        let handle = FileHandle(self.handle_for_inode(inode));
        self.flush_file(handle)
    }

    /// Metadata for an inode already resolved by a session descriptor.
    pub fn stat_inode(&self, inode: InodeId) -> Result<InodeMetadata, FsError> {
        Ok(self.node(inode)?.metadata)
    }

    // A watch obtained through a directory must also expire if its
    // access policy changes. Creating a sibling does not change this policy.
    fn policy_mut(&mut self, inode: InodeId) -> Result<&mut MemoryNode, FsError> {
        if self.node(inode)?.metadata.is_directory() {
            self.session_access(inode, true)?;
            self.watched.moved(inode);
        }
        self.node_mut(inode)
    }

    /// Change permissions of an inode already resolved by a descriptor.
    pub fn set_permissions_inode(
        &mut self, inode: InodeId, permissions: InodePermissions,
    ) -> Result<(), FsError> {
        if permissions.0 & 0o6000 != 0 { self.session_privileged()?; }
        self.policy_mut(inode)?.metadata.permissions = permissions;
        Ok(())
    }

    /// Metadata for a path without opening a descriptor or reading file data.
    pub fn stat_path(&self, path: &str) -> Result<InodeMetadata, FsError> {
        let inode = self.resolve_path(path)?;
        Ok(self.node(inode)?.metadata)
    }

    /// Metadata for a path without following a final symbolic link.
    ///
    /// Intermediate components are resolved with symlink following as usual,
    /// while the final component is not expanded. A trailing `/` requires the
    /// path to resolve to a directory, so a symlink to a directory is followed
    /// while a symlink to a non-directory returns [`FsError::NotDirectory`].
    /// For a dangling symbolic link the metadata of the link itself is
    /// returned: `file_type == FileType::Symlink` and `size_bytes` is the
    /// length of the link target.
    pub fn stat_path_nofollow(&self, path: &str) -> Result<InodeMetadata, FsError> {
        let inode = self.resolve_path_nofollow(path)?;
        Ok(self.node(inode)?.metadata)
    }

    /// Return only a regular file named by one entry. Reject a symbolic
    /// link in the last component and files shared through hard links.
    /// Callers confining a path must also check its parent directories.
    pub fn metadata_single_file(&self, path: &str) -> Result<InodeMetadata, FsError> {
        let meta = self.stat_path_nofollow(path)?;
        if !meta.is_file() || self.aliases.get(&meta.inode).is_some_and(|links| !links.is_empty()) {
            return Err(FsError::PermissionDenied);
        }
        Ok(meta)
    }

    /// Resolve a canonical absolute path without following *any* aliases.
    /// Used before reading or updating a bounded private file. A missing
    /// component is distinct from a dangling link or a file with two names.
    pub fn metadata_literal_file(&self, path: &str) -> Result<InodeMetadata, FsError> {
        let rest = path.strip_prefix('/').ok_or(FsError::InvalidPath)?;
        if path.len() > 4096
            || rest.split('/').any(|part| matches!(part, "" | "." | ".."))
            || rest.split('/').count() > 64
        {
            return Err(FsError::InvalidPath);
        }
        for (index, _) in path.match_indices('/').skip(1) {
            if !self.stat_path_nofollow(&path[..index])?.is_directory() {
                return Err(FsError::PermissionDenied);
            }
        }
        self.metadata_single_file(path)
    }

    /// Replaces the permission bits of a path (session-local metadata).
    pub fn set_permissions_path(
        &mut self,
        path: &str,
        permissions: InodePermissions,
    ) -> Result<(), FsError> {
        let inode = self.resolve_path(path)?;
        if permissions.0 & 0o6000 != 0 { self.session_privileged()?; }
        self.policy_mut(inode)?.metadata.permissions = permissions;
        Ok(())
    }

    /// Store an owner/group id on an inode already resolved by a descriptor.
    ///
    /// A value of `u32::MAX` leaves that field unchanged, matching the
    /// POSIX `(uid_t)-1` / `(gid_t)-1` convention. OrbitaFS records
    /// ownership. The active desktop mount also protects owner changes.
    pub fn set_owner_inode(&mut self, inode: InodeId, uid: u32, gid: u32) -> Result<(), FsError> {
        self.session_privileged()?;
        let metadata = &mut self.policy_mut(inode)?.metadata;
        if uid != u32::MAX {
            metadata.uid = uid;
        }
        if gid != u32::MAX {
            metadata.gid = gid;
        }
        Ok(())
    }

    /// Store owner/group ids on the inode a path resolves to.
    pub fn set_owner_path(&mut self, path: &str, uid: u32, gid: u32) -> Result<(), FsError> {
        let inode = self.resolve_path(path)?;
        self.set_owner_inode(inode, uid, gid)
    }

    /// Store owner/group ids on the inode a path names without following a
    /// final symbolic link.
    ///
    /// Intermediate components are resolved with symlink following as usual.
    /// A trailing `/` requires the path to resolve to a directory, so a
    /// symlink to a directory is followed while a symlink to a non-directory
    /// returns [`FsError::NotDirectory`]. A value of `u32::MAX` leaves that
    /// field unchanged, matching [`Self::set_owner_inode`].
    pub fn set_owner_path_nofollow(&mut self, path: &str, uid: u32, gid: u32) -> Result<(), FsError> {
        let inode = self.resolve_path_nofollow(path)?;
        self.set_owner_inode(inode, uid, gid)
    }

    /// Return the stored access ACL for `path`, or `None` for a mode-only inode.
    pub fn acl_path(&self, path: &str) -> Result<Option<Vec<AclEntry>>, FsError> {
        let inode = self.resolve_path(path)?;
        Ok(self.node(inode)?.acl.clone())
    }

    /// Replace the access ACL for `path`. The three base entries are required;
    /// named user/group entries require an ACL_MASK entry.
    pub fn set_acl_path(&mut self, path: &str, entries: &[AclEntry]) -> Result<(), FsError> {
        let inode = self.resolve_path(path)?;
        validate_acl(entries)?;
        self.policy_mut(inode)?.acl = Some(entries.to_vec());
        Ok(())
    }

    /// Remove an extended access ACL, returning the inode to mode-bit checks.
    pub fn clear_acl_path(&mut self, path: &str) -> Result<(), FsError> {
        let inode = self.resolve_path(path)?;
        self.policy_mut(inode)?.acl = None;
        Ok(())
    }

    /// Return the default ACL of a directory, if any.
    pub fn default_acl_path(&self, path: &str) -> Result<Option<Vec<AclEntry>>, FsError> {
        let inode = self.resolve_path(path)?;
        let node = self.node(inode)?;
        if !node.metadata.is_directory() {
            return Err(FsError::NotDirectory);
        }
        Ok(node.default_acl.clone())
    }

    /// Replace a directory default ACL.
    pub fn set_default_acl_path(
        &mut self, path: &str, entries: &[AclEntry],
    ) -> Result<(), FsError> {
        let inode = self.resolve_path(path)?;
        if !self.node(inode)?.metadata.is_directory() {
            return Err(FsError::NotDirectory);
        }
        validate_acl(entries)?;
        self.node_mut(inode)?.default_acl = Some(entries.to_vec());
        Ok(())
    }

    /// Remove a directory default ACL.
    pub fn clear_default_acl_path(&mut self, path: &str) -> Result<(), FsError> {
        let inode = self.resolve_path(path)?;
        if !self.node(inode)?.metadata.is_directory() {
            return Err(FsError::NotDirectory);
        }
        self.node_mut(inode)?.default_acl = None;
        Ok(())
    }

    /// Stored file-capability bitmask for `path`.
    pub fn capabilities_path(&self, path: &str) -> Result<u64, FsError> {
        self.capability_sets_path(path).map(|sets| sets.permitted)
    }

    /// Replace the stored file-capability bitmask.
    pub fn set_capabilities_path(&mut self, path: &str, bits: u64) -> Result<(), FsError> {
        let inode = self.resolve_path(path)?;
        self.session_privileged()?;
        self.policy_mut(inode)?.capabilities = bits;
        Ok(())
    }

    /// Full file capability sets: permitted, inheritable and the effective bit.
    pub fn capability_sets_path(&self, path: &str) -> Result<FileCapabilitySets, FsError> {
        let inode = self.resolve_path(path)?;
        let node = self.node(inode)?;
        Ok(FileCapabilitySets {
            permitted: node.capabilities,
            inheritable: node.inheritable_capabilities,
            effective: node.capabilities_effective,
        })
    }

    /// Replace the full file capability sets.
    pub fn set_capability_sets_path(
        &mut self,
        path: &str,
        sets: FileCapabilitySets,
    ) -> Result<(), FsError> {
        let inode = self.resolve_path(path)?;
        self.session_privileged()?;
        let node = self.policy_mut(inode)?;
        node.capabilities = sets.permitted;
        node.inheritable_capabilities = sets.inheritable;
        node.capabilities_effective = sets.effective;
        Ok(())
    }

    /// Check permission bits along a path for one effective identity.
    ///
    /// Every parent must grant execute (traverse), the final inode must grant
    /// the requested read/write/execute bits, and uid 0 bypasses the check.
    /// Symbolic links are followed and their target path is authorized
    /// independently: absolute targets start at the root, relative targets
    /// start at the link's parent directory, and nested links recurse with
    /// the same depth limit as the resolver.
    pub fn check_access_path(
        &self, path: &str, uid: u32, gid: u32, request: AccessRequest,
    ) -> Result<(), FsError> {
        if uid == 0 {
            return Ok(());
        }
        self.check_access_path_inner(path, uid, gid, request, 0)
    }

    /// As [`Self::check_access_path`], but `CAP_DAC_OVERRIDE` bypasses the
    /// owner/group/other and ACL checks.
    pub fn check_access_path_with_caps(
        &self, path: &str, uid: u32, gid: u32, request: AccessRequest, caps: u64,
    ) -> Result<(), FsError> {
        if caps & CAP_DAC_OVERRIDE != 0 || uid == 0 {
            return Ok(());
        }
        self.check_access_path(path, uid, gid, request)
    }

    /// As [`Self::check_owner_path`], but `CAP_FOWNER` bypasses ownership.
    pub fn check_owner_path_with_caps(
        &self, path: &str, uid: u32, caps: u64,
    ) -> Result<(), FsError> {
        if caps & CAP_FOWNER != 0 {
            return Ok(());
        }
        self.check_owner_path(path, uid)
    }

    fn check_access_path_inner(
        &self, path: &str, uid: u32, gid: u32, request: AccessRequest,
        depth: u32,
    ) -> Result<(), FsError> {
        if depth > 40 {
            return Err(FsError::Unsupported);
        }
        let components = normalize_components(path)?;
        let mut current = InodeId(self.superblock.root_inode);
        if components.is_empty() {
            return self.require_access(current, uid, gid, request);
        }
        for (index, component) in components.iter().enumerate() {
            self.require_access(current, uid, gid, AccessRequest::EXECUTE)?;
            let Some(child) = self.lookup_child(current, component)? else {
                return Err(FsError::NotFound);
            };
            let target = match &self.node(child)?.data {
                MemoryNodeData::Symlink(target) => Some(target.clone()),
                _ => None,
            };
            if let Some(target) = target {
                let parent_path = self.path_for_inode(current)?;
                let mut expanded = if target.starts_with('/') {
                    target
                } else if parent_path == "/" {
                    alloc::format!("/{target}")
                } else {
                    alloc::format!("{parent_path}/{target}")
                };
                for rest in &components[index + 1..] {
                    if !expanded.ends_with('/') {
                        expanded.push('/');
                    }
                    expanded.push_str(rest);
                }
                return self.check_access_path_inner(
                    &expanded, uid, gid, request, depth + 1,
                );
            }
            current = child;
        }
        self.require_access(current, uid, gid, request)
    }

    /// Require write+execute on the parent directory of `path`.
    pub fn check_access_parent(
        &self, path: &str, uid: u32, gid: u32, request: AccessRequest,
    ) -> Result<(), FsError> {
        if uid == 0 {
            return Ok(());
        }
        let (parent, _) = self.resolve_parent_path(path)?;
        self.require_access(parent, uid, gid, request)
    }

    /// Require write on an existing path, or create rights on its parent.
    pub fn check_create_path(&self, path: &str, uid: u32, gid: u32) -> Result<(), FsError> {
        if uid == 0 {
            return Ok(());
        }
        let components = normalize_components(path)?;
        let mut current = InodeId(self.superblock.root_inode);
        for (index, component) in components.iter().enumerate() {
            self.require_access(current, uid, gid, AccessRequest::EXECUTE)?;
            match self.lookup_child(current, component)? {
                Some(child) => {
                    current = child;
                    if index + 1 == components.len() {
                        self.require_access(current, uid, gid, AccessRequest::WRITE)?;
                    }
                }
                None => {
                    return self.require_access(current, uid, gid, AccessRequest::CREATE);
                }
            }
        }
        Ok(())
    }

    /// True when the identity owns the inode a path resolves to, or is root.
    pub fn check_owner_path(&self, path: &str, uid: u32) -> Result<(), FsError> {
        if uid == 0 {
            return Ok(());
        }
        let inode = self.resolve_path(path)?;
        if self.node(inode)?.metadata.uid == uid {
            Ok(())
        } else {
            Err(FsError::PermissionDenied)
        }
    }

    fn require_access(
        &self, inode: InodeId, uid: u32, gid: u32, request: AccessRequest,
    ) -> Result<(), FsError> {
        if uid == 0 {
            return Ok(());
        }
        let node = self.node(inode)?;
        Self::check_mode(node, node.metadata, uid, gid, request)
    }

    fn check_mode(
        node: &MemoryNode, metadata: InodeMetadata, uid: u32, gid: u32, request: AccessRequest,
    ) -> Result<(), FsError> {
        let bits = if let Some(entries) = node.acl.as_deref() {
            acl_permissions(entries, metadata.uid, metadata.gid, uid, gid)
        } else {
            let shift = if metadata.uid == uid {
                6
            } else if metadata.gid == gid {
                3
            } else {
                0
            };
            (((metadata.permissions.0 as u32) >> shift) & 7) as u8
        };
        let bits = bits as u32;
        let allowed = (!request.read || bits & 4 != 0)
            && (!request.write || bits & 2 != 0)
            && (!request.execute || bits & 1 != 0);
        if allowed {
            Ok(())
        } else {
            Err(FsError::PermissionDenied)
        }
    }

    /// Check whether a path resolves to a file or directory without opening it.
    pub fn try_exists(&self, path: &str) -> Result<bool, FsError> {        if path.is_empty() {
            return Ok(false);
        }
        match self.resolve_path(path) {
            Ok(_) => Ok(true),
            Err(FsError::NotFound | FsError::NotDirectory) => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn resolve_path(&self, path: &str) -> Result<InodeId, FsError> {
        self.resolve_path_depth(path, 0)
    }

    /// Resolve a path without following its final symbolic link.
    ///
    /// An empty path and `/` resolve to the root inode. A trailing `/`
    /// requests a directory: the path is resolved with symlink following and
    /// rejected with [`FsError::NotDirectory`] when the result is not a
    /// directory. Otherwise the parent is resolved with following and the
    /// final name is looked up without expanding a symlink inode.
    fn resolve_path_nofollow(&self, path: &str) -> Result<InodeId, FsError> {
        if path.is_empty() || path == "/" {
            return Ok(InodeId(self.superblock.root_inode));
        }
        if path.ends_with('/') {
            let inode = self.resolve_path(path)?;
            if !self.node(inode)?.metadata.is_directory() {
                return Err(FsError::NotDirectory);
            }
            return Ok(inode);
        }
        let (parent, name) = self.resolve_parent_path(path)?;
        self.lookup_child(parent, name)?.ok_or(FsError::NotFound)
    }

    fn resolve_path_depth(&self, path: &str, depth: u32) -> Result<InodeId, FsError> {
        if depth > 40 {
            return Err(FsError::Unsupported);
        }
        if path == "/" || path.is_empty() {
            return Ok(InodeId(self.superblock.root_inode));
        }

        // Keep a single root entry on the stack, including when resolving
        // the parent of a nofollow lookup. Both forms use the same walk.
        let path = path.strip_prefix('/').unwrap_or(path);
        let (single, multiple);
        let components = if path.contains('/') {
            multiple = normalize_components(path)?;
            multiple.as_slice()
        } else {
            single = normalize_component(path)?;
            single.as_slice()
        };
        let mut current = InodeId(self.superblock.root_inode);
        for (index, component) in components.iter().enumerate() {
            let child = self.lookup_child(current, component)?.ok_or(FsError::NotFound)?;
            let target = match &self.node(child)?.data {
                MemoryNodeData::Symlink(target) => Some(target.clone()),
                _ => None,
            };
            if let Some(target) = target {
                let mut combined = String::new();
                if target.starts_with('/') {
                    combined.push_str(&target);
                } else {
                    combined.push('/');
                    for (position, parent) in components[..index].iter().enumerate() {
                        if position > 0 {
                            combined.push('/');
                        }
                        combined.push_str(parent);
                    }
                    if !combined.ends_with('/') {
                        combined.push('/');
                    }
                    combined.push_str(&target);
                }
                for rest in &components[index + 1..] {
                    if !combined.ends_with('/') {
                        combined.push('/');
                    }
                    combined.push_str(rest);
                }
                return self.resolve_path_depth(&combined, depth + 1);
            }
            current = child;
        }
        Ok(current)
    }

    fn resolve_parent_path<'a>(&self, path: &'a str) -> Result<(InodeId, &'a str), FsError> {
        let trimmed = path.trim();
        if trimmed.is_empty() || trimmed == "/" {
            return Err(FsError::InvalidPath);
        }

        let (parent_path, name) = match trimmed.rsplit_once('/') {
            Some((parent, name)) if !name.is_empty() => {
                let parent = if parent.is_empty() { "/" } else { parent };
                (parent, name)
            }
            None => ("/", trimmed),
            _ => return Err(FsError::InvalidPath),
        };

        validate_name(name)?;
        Ok((self.resolve_path(parent_path)?, name))
    }

    fn lookup_child(&self, parent: InodeId, name: &str) -> Result<Option<InodeId>, FsError> {
        if let Some(view) = self.session.filter(|v| v.homes == parent) {
            return if name == "user" { Ok(Some(view.active)) } else { Err(FsError::PermissionDenied) };
        }
        let node = self.node(parent)?;
        match &node.data {
            MemoryNodeData::Directory(children) => Ok(children.get(name).copied()),
            MemoryNodeData::File(_) | MemoryNodeData::Symlink(_) => Err(FsError::NotDirectory),
        }
    }

    /// Look up one child and follow it when it is a symbolic link.
    fn lookup_child_following(
        &self, parent: InodeId, name: &str, depth: u32,
    ) -> Result<Option<InodeId>, FsError> {
        if depth > 40 {
            return Err(FsError::Unsupported);
        }
        let Some(child) = self.lookup_child(parent, name)? else {
            return Ok(None);
        };
        let target = match &self.node(child)?.data {
            MemoryNodeData::Symlink(target) => Some(target.clone()),
            _ => None,
        };
        let Some(target) = target else {
            return Ok(Some(child));
        };
        let parent_path = self.path_for_inode(parent)?;
        let combined = if target.starts_with('/') {
            target
        } else if parent_path == "/" {
            alloc::format!("/{target}")
        } else {
            alloc::format!("{parent_path}/{target}")
        };
        self.resolve_path_depth(&combined, depth + 1).map(Some)
    }

    fn path_for_inode(&self, inode: InodeId) -> Result<String, FsError> {
        if inode.0 == self.superblock.root_inode {
            return Ok(String::from("/"));
        }
        let mut names = Vec::new();
        let mut current = inode;
        while current.0 != self.superblock.root_inode {
            let node = self.node(current)?;
            let parent = node.parent.ok_or(FsError::InvalidPath)?;
            let parent_node = self.node(parent)?;
            let MemoryNodeData::Directory(children) = &parent_node.data else {
                return Err(FsError::NotDirectory);
            };
            let name = children.iter().find(|(_, child)| **child == current)
                .map(|(name, _)| name.clone())
                .ok_or(FsError::NotFound)?;
            if self.session.is_some_and(|v| parent == v.homes && current == v.active) {
                names.push(String::from("user"));
            } else {
                names.push(name);
            }
            current = parent;
        }
        let mut path = String::new();
        for name in names.iter().rev() {
            path.push('/');
            path.push_str(name);
        }
        Ok(path)
    }

    fn node(&self, inode: InodeId) -> Result<&MemoryNode, FsError> {
        self.session_access(inode, false)?;
        self.nodes.get(&inode).ok_or(FsError::NotFound)
    }

    fn node_mut(&mut self, inode: InodeId) -> Result<&mut MemoryNode, FsError> {
        self.release_borrows();
        self.session_access(inode, true)?;
        let node = self.nodes.get_mut(&inode).ok_or(FsError::NotFound)?;
        self.watched.invalidate(inode);
        self.revision = self.revision.wrapping_add(1);
        node.metadata.generation = self.revision;
        Ok(node)

    }

    pub(crate) fn mirror_stamp(&self) -> (usize, u64) {
        (self.instance, self.revision)
    }

    fn handle_for_inode(&mut self, inode: InodeId) -> FsObjectHandle {
        self.release_borrows();
        if let Some((handle, _)) = self.handles.iter().find(|(_, mapped)| **mapped == inode) {
            return *handle;
        }
        let handle = FsObjectHandle(self.next_handle);
        self.next_handle += 1;
        self.handles.insert(handle, inode);
        handle
    }

    fn inode_for_handle(&self, handle: FsObjectHandle) -> Result<InodeId, FsError> {
        if let Some(inode) = self.handles.get(&handle).copied() {
            return Ok(inode);
        }

        let inode = InodeId(handle.0);
        if self.session.is_some() && inode.0 != self.superblock.root_inode {
            return Err(FsError::InvalidHandle);
        }
        if self.nodes.contains_key(&inode) {
            Ok(inode)
        } else {
            Err(FsError::InvalidHandle)
        }
    }

    fn allocate_inode(&mut self) -> InodeId {
        let inode = InodeId(self.next_inode);
        self.next_inode += 1;
        inode
    }

    fn update_file_blocks(node: &mut MemoryNode, block_size: BlockSize) {
        if let MemoryNodeData::File(data) = &node.data {
            node.metadata.generation = node.metadata.generation.wrapping_add(1);
            node.metadata.size_bytes = data.len() as u64;
            let bytes = data.len() as u64;
            node.metadata.blocks = if bytes == 0 { 0 } else { bytes.div_ceil(block_size.as_u64()) };
        }
    }

    fn build_space_stats(&self) -> VolumeSpaceStats {
        let mut allocated_blocks = self.layout.reserved.total_blocks();
        let mut files = 0u64;
        let mut directories = 0u64;

        for node in self.nodes.values() {
            if node.metadata.is_file() {
                files += 1;
                allocated_blocks = allocated_blocks.saturating_add(node.metadata.blocks);
            } else if node.metadata.is_directory() {
                directories += 1;
                allocated_blocks = allocated_blocks.saturating_add(1);
            }
        }

        for node in self.live_desktop_orphans() {
            files += 1;
            allocated_blocks = allocated_blocks.saturating_add(node.metadata.blocks);
        }
        let total_blocks = self.geometry.block_count;
        let free_blocks = total_blocks.saturating_sub(allocated_blocks);
        VolumeSpaceStats {
            block_size: self.geometry.block_size,
            total_blocks,
            free_blocks,
            allocated_blocks,
            reserved_blocks: self.layout.reserved.total_blocks(),
            metadata_blocks: self.layout.reserved.metadata_blocks.saturating_add(directories),
            data_blocks: files,
            dirty_blocks: 0,
        }
    }

    fn build_statistics(&self) -> VolumeStatistics {
        let mut files = 0u64;
        let mut directories = 0u64;
        for node in self.nodes.values() {
            if node.metadata.is_file() {
                files += 1;
            } else if node.metadata.is_directory() {
                directories += 1;
            }
        }
        let detached = self.live_desktop_orphans().count() as u64;
        files += detached;
        VolumeStatistics {
            volume: self.volume,
            mounted: true,
            readonly: false,
            clean: true,
            files,
            directories,
            symlinks: 0,
            special_nodes: 0,
            inodes: self.nodes.len() as u64 + detached,
            extents: files,
            tx_count: 0,
            last_checkpoint_tx: None,
            space: self.build_space_stats(),
        }
    }
}

impl VolumeInspector for MemoryVolume {
    fn volume_id(&self) -> VolumeId {
        self.volume
    }

    fn geometry(&self) -> BlockDeviceGeometry {
        self.geometry
    }

    fn superblock(&self) -> Superblock {
        self.superblock
    }

    fn layout(&self) -> FsLayout {
        self.layout
    }

    fn capabilities(&self) -> FsCapabilities {
        self.capabilities
    }

    fn space_stats(&self) -> VolumeSpaceStats {
        self.build_space_stats()
    }

    fn volume_stats(&self) -> VolumeStatistics {
        self.build_statistics()
    }
}

impl FilesystemVolume for MemoryVolume {
    fn root_directory(&self) -> Result<OpenDirectoryHandle, FsError> {
        let inode = InodeId(self.superblock.root_inode);
        let metadata = self.node(inode)?.metadata;
        Ok(OpenDirectoryHandle {
            handle: DirectoryHandle(FsObjectHandle(inode.0)),
            inode,
            metadata,
            options: DirectoryOpenOptions {
                read: true,
                create: false,
                create_new: false,
                follow_symlinks: false,
            },
        })
    }

    fn create_file(
        &mut self,
        parent: DirectoryHandle,
        name: &str,
        options: FileCreateOptions,
    ) -> Result<OpenFileHandle, FsError> {
        validate_name(name)?;
        let parent_inode = self.inode_for_handle(parent.0)?;
        if self.lookup_child(parent_inode, name)?.is_some() {
            return Err(FsError::AlreadyExists);
        }

        let inode = self.allocate_inode();
        let inherited = self
            .node(parent_inode)?
            .default_acl
            .as_ref()
            .map(|entries| inherit_acl(entries, options.permissions.0));
        let mut file = MemoryNode::file(inode, parent_inode, options.permissions, options.mode);
        file.desktop_names = u32::from(desktop::reserved_name(name));
        file.acl = inherited;
        self.session_new_node(parent_inode, &mut file)?;
        clock::stamp(self.file_clock, &mut file.metadata, true);
        self.nodes.insert(inode, file);
        let parent_node = self.node_mut(parent_inode)?;
        match &mut parent_node.data {
            MemoryNodeData::Directory(children) => {
                children.insert(name.to_string(), inode);
            }
            MemoryNodeData::File(_) | MemoryNodeData::Symlink(_) => {
                return Err(FsError::NotDirectory);
            }
        }

        let handle = FileHandle(self.handle_for_inode(inode));
        let metadata = self.node(inode)?.metadata;
        Ok(OpenFileHandle {
            handle,
            inode,
            metadata,
            options: FileOpenOptions {
                read: true,
                write: true,
                ..FileOpenOptions::default()
            },
        })
    }

    fn create_directory(
        &mut self,
        parent: DirectoryHandle,
        name: &str,
        options: DirectoryCreateOptions,
    ) -> Result<OpenDirectoryHandle, FsError> {
        validate_name(name)?;
        let parent_inode = self.inode_for_handle(parent.0)?;
        if self.lookup_child(parent_inode, name)?.is_some() {
            return Err(FsError::AlreadyExists);
        }

        let inode = self.allocate_inode();
        let inherited_default = self.node(parent_inode)?.default_acl.clone();
        let mut directory = MemoryNode::directory(inode, Some(parent_inode), options.permissions, options.mode);
        if let Some(entries) = &inherited_default {
            directory.acl = Some(inherit_acl(entries, options.permissions.0));
            directory.default_acl = Some(entries.clone());
        }
        directory.desktop_names = u32::from(desktop::reserved_name(name));
        self.session_new_node(parent_inode, &mut directory)?;
        clock::stamp(self.file_clock, &mut directory.metadata, true);
        self.nodes.insert(inode, directory);
        let parent_node = self.node_mut(parent_inode)?;
        match &mut parent_node.data {
            MemoryNodeData::Directory(children) => {
                children.insert(name.to_string(), inode);
            }
            MemoryNodeData::File(_) | MemoryNodeData::Symlink(_) => {
                return Err(FsError::NotDirectory);
            }
        }

        let handle = DirectoryHandle(self.handle_for_inode(inode));
        let metadata = self.node(inode)?.metadata;
        Ok(OpenDirectoryHandle {
            handle,
            inode,
            metadata,
            options: DirectoryOpenOptions {
                read: true,
                create: false,
                create_new: false,
                follow_symlinks: false,
            },
        })
    }

    fn open_file(
        &mut self,
        parent: DirectoryHandle,
        name: &str,
        options: FileOpenOptions,
    ) -> Result<OpenFileHandle, FsError> {
        let parent_inode = self.inode_for_handle(parent.0)?;
        let inode = match self.lookup_child_following(parent_inode, name, 0)? {
            Some(inode) => inode,
            None if options.create => {
                return self.create_file(
                    parent,
                    name,
                    FileCreateOptions {
                        exclusive: options.create_new,
                        ..FileCreateOptions::default()
                    },
                );
            }
            None => return Err(FsError::NotFound),
        };

        let metadata = self.node(inode)?.metadata;
        if !metadata.is_file() {
            return Err(FsError::IsDirectory);
        }
        if options.truncate {
            self.resize_file_at(inode, 0)?;
        }

        Ok(OpenFileHandle {
            handle: FileHandle(self.handle_for_inode(inode)),
            inode,
            metadata: self.node(inode)?.metadata,
            options,
        })
    }

    fn open_directory(
        &mut self,
        parent: DirectoryHandle,
        name: &str,
        options: DirectoryOpenOptions,
    ) -> Result<OpenDirectoryHandle, FsError> {
        let parent_inode = self.inode_for_handle(parent.0)?;
        let inode = match self.lookup_child_following(parent_inode, name, 0)? {
            Some(inode) => inode,
            None if options.create => {
                return self.create_directory(
                    parent,
                    name,
                    DirectoryCreateOptions {
                        exclusive: options.create_new,
                        ..DirectoryCreateOptions::default()
                    },
                );
            }
            None => return Err(FsError::NotFound),
        };
        let metadata = self.node(inode)?.metadata;
        if !metadata.is_directory() {
            return Err(FsError::NotDirectory);
        }
        Ok(OpenDirectoryHandle {
            handle: DirectoryHandle(self.handle_for_inode(inode)),
            inode,
            metadata,
            options,
        })
    }

    fn list_directory(
        &self,
        directory: DirectoryHandle,
        cursor: DirectoryCursor,
        limit: usize,
    ) -> Result<DirectoryListing, FsError> {
        let inode = self.inode_for_handle(directory.0)?;
        self.list_inode(inode, cursor, limit)
    }

    fn read_file(
        &mut self,
        file: FileHandle,
        offset: u64,
        dst: &mut [u8],
    ) -> Result<ReadResult, FsError> {
        let inode = self.inode_for_handle(file.0)?;
        let mut pin = None;
        let src = self.read_range(inode, offset, dst.len(), Some(&mut pin))?;
        let count = src.len();
        dst[..count].copy_from_slice(src);
        self.release_borrows();
        Ok(ReadResult {
            bytes_read: count,
            end_of_file: offset.saturating_add(count as u64) >= self.stat_inode(inode)?.size_bytes,
        })
    }

    fn write_file(
        &mut self,
        file: FileHandle,
        offset: u64,
        src: &[u8],
    ) -> Result<WriteResult, FsError> {
        let inode = self.inode_for_handle(file.0)?;
        let grew = self.write_range(inode, offset, src, true)?;
        Ok(WriteResult { bytes_written: src.len(), grew })
    }

    fn truncate_file(&mut self, file: FileHandle, size: u64) -> Result<(), FsError> {
        let inode = self.inode_for_handle(file.0)?;
        self.resize_file_at(inode, size)
    }

    fn remove_entry(&mut self, parent: DirectoryHandle, name: &str) -> Result<(), FsError> {
        let parent_inode = self.inode_for_handle(parent.0)?;
        let child_inode = self.lookup_child(parent_inode, name)?.ok_or(FsError::NotFound)?;
        self.session_access(child_inode, true)?;
        let child = self.node(child_inode)?;
        if self.desktop_busy(child_inode) {
            return Err(FsError::Busy);
        }
        let names = child.desktop_names_after(Some(name), None)?;
        if let MemoryNodeData::Directory(children) = &child.data
            && !children.is_empty()
        {
            return Err(FsError::NotEmpty);
        }

        let parent_node = self.node_mut(parent_inode)?;
        match &mut parent_node.data {
            MemoryNodeData::Directory(children) => {
                children.remove(name);
            }
            MemoryNodeData::File(_) | MemoryNodeData::Symlink(_) => {
                return Err(FsError::NotDirectory);
            }
        }
        self.watched.invalidate(child_inode);
        if let Some(aliases) = self.aliases.get_mut(&child_inode) {
            let child = self.nodes.get_mut(&child_inode).ok_or(FsError::Corrupted)?;
            if child.parent == Some(parent_inode) {
                // The canonical name was unlinked. Its old directory can be
                // removed now without invalidating any remaining alias.
                child.parent = Some(aliases.swap_remove(0));
            } else {
                let i = aliases.iter().position(|&p| p == parent_inode).ok_or(FsError::Corrupted)?;
                aliases.swap_remove(i);
            }
            child.desktop_names = names;
            if aliases.is_empty() { self.aliases.remove(&child_inode); }
        } else {
            self.nodes.remove(&child_inode);
            self.desktop_leases.remove(&child_inode);
        }
        Ok(())
    }

    fn rename_entry(
        &mut self,
        old_parent: DirectoryHandle,
        old_name: &str,
        new_parent: DirectoryHandle,
        new_name: &str,
    ) -> Result<(), FsError> {
        validate_name(new_name)?;
        let old_parent_inode = self.inode_for_handle(old_parent.0)?;
        let new_parent_inode = self.inode_for_handle(new_parent.0)?;
        let moved_inode = self.lookup_child(old_parent_inode, old_name)?.ok_or(FsError::NotFound)?;
        // Denied moves must fail before detaching the original.
        self.session_access(old_parent_inode, true)?;
        self.session_access(new_parent_inode, true)?;
        self.session_access(moved_inode, true)?;
        // Detaching first would make the entire source subtree disappear.
        // Check before touching either parent, including a symlink destination.
        let moved = self.node(moved_inode)?;
        let names = moved.desktop_names_after(Some(old_name), Some(new_name))?;
        if moved.metadata.is_directory() {
            let mut ancestor = Some(new_parent_inode);
            let mut remaining = self.nodes.len();
            while let Some(inode) = ancestor {
                if inode == moved_inode { return Err(FsError::InvalidPath); }
                remaining = remaining.checked_sub(1).ok_or(FsError::Corrupted)?;
                ancestor = self.node(inode)?.parent;
            }
        }

        if self.lookup_child(new_parent_inode, new_name)?.is_some() {
            return Err(FsError::AlreadyExists);
        }
        if moved.metadata.is_directory() {
            self.watched.moved(moved_inode);
        }
        {
            let old_parent_node = self.node_mut(old_parent_inode)?;
            let MemoryNodeData::Directory(children) = &mut old_parent_node.data else {
                return Err(FsError::NotDirectory);
            };
            children.remove(old_name);
        }

        {
            let new_parent_node = self.node_mut(new_parent_inode)?;
            let MemoryNodeData::Directory(children) = &mut new_parent_node.data else {
                return Err(FsError::NotDirectory);
            };
            children.insert(new_name.to_string(), moved_inode);
        }

        let moved = self.node_mut(moved_inode)?;
        moved.desktop_names = names;
        if moved.parent == Some(old_parent_inode) {
            moved.parent = Some(new_parent_inode);
        } else {
            let alias = self.aliases.get_mut(&moved_inode)
                .and_then(|parents| parents.iter_mut().find(|p| **p == old_parent_inode))
                .ok_or(FsError::Corrupted)?;
            *alias = new_parent_inode;
        }
        Ok(())
    }

    fn flush_file(&mut self, _file: FileHandle) -> Result<(), FsError> {
        self.release_borrows();
        Ok(())
    }

    fn sync_volume(&mut self) -> Result<SyncReport, FsError> {
        self.release_borrows();
        Ok(SyncReport {
            flushed_metadata: true,
            flushed_data: true,
            committed_transactions: 0,
        })
    }
}

fn normalize_component(component: &str) -> Result<Option<&str>, FsError> {
    let component = component.trim();
    if component.is_empty() || component == "." {
        return Ok(None);
    }
    if component == ".." {
        return Err(FsError::Unsupported);
    }
    validate_name(component)?;
    Ok(Some(component))
}

fn normalize_components(path: &str) -> Result<Vec<&str>, FsError> {
    let mut components = Vec::new();
    for component in path.split('/') {
        if let Some(component) = normalize_component(component)? {
            components.push(component);
        }
    }
    Ok(components)
}

fn validate_acl(entries: &[AclEntry]) -> Result<(), FsError> {
    let mut user_obj = None;
    let mut group_obj = None;
    let mut other = None;
    let mut mask = None;
    let mut named = false;
    for (index, entry) in entries.iter().enumerate() {
        if entry.permissions > 7 {
            return Err(FsError::InvalidPath);
        }
        match entry.tag {
            crate::ACL_USER_OBJ | crate::ACL_GROUP_OBJ | crate::ACL_OTHER
            | crate::ACL_MASK => {
                if entry.id != 0 {
                    return Err(FsError::InvalidPath);
                }
                let slot = match entry.tag {
                    crate::ACL_USER_OBJ => &mut user_obj,
                    crate::ACL_GROUP_OBJ => &mut group_obj,
                    crate::ACL_OTHER => &mut other,
                    _ => &mut mask,
                };
                if slot.is_some() {
                    return Err(FsError::InvalidPath);
                }
                *slot = Some(index);
            }
            crate::ACL_USER | crate::ACL_GROUP => {
                named = true;
                if entries[..index].iter().any(|other_entry| {
                    other_entry.tag == entry.tag && other_entry.id == entry.id
                }) {
                    return Err(FsError::InvalidPath);
                }
            }
            _ => return Err(FsError::InvalidPath),
        }
    }
    if user_obj.is_none() || group_obj.is_none() || other.is_none() {
        return Err(FsError::InvalidPath);
    }
    if named && mask.is_none() {
        return Err(FsError::InvalidPath);
    }
    Ok(())
}

fn acl_permissions(
    entries: &[AclEntry], owner: u32, group: u32, uid: u32, gid: u32,
) -> u8 {
    if uid == owner {
        for entry in entries {
            if entry.tag == crate::ACL_USER_OBJ {
                return entry.permissions;
            }
        }
    }
    for entry in entries {
        if entry.tag == crate::ACL_USER && entry.id == uid {
            // A named user is part of the group class. A zero effective
            // permission must not fall through to a broader ACL_OTHER.
            let mask = entries.iter().find(|e| e.tag == crate::ACL_MASK);
            return entry.permissions & mask.map_or(0, |e| e.permissions);
        }
    }
    let mut matched = false;
    let mut permissions = 0u8;
    if gid == group {
        for entry in entries {
            if entry.tag == crate::ACL_GROUP_OBJ {
                permissions |= entry.permissions;
                matched = true;
            }
        }
    }
    for entry in entries {
        if entry.tag == crate::ACL_GROUP && entry.id == gid {
            permissions |= entry.permissions;
            matched = true;
        }
    }
    if matched {
        for entry in entries {
            if entry.tag == crate::ACL_MASK {
                return permissions & entry.permissions;
            }
        }
        return permissions;
    }
    for entry in entries {
        if entry.tag == crate::ACL_OTHER {
            return entry.permissions;
        }
    }
    0
}

fn inherit_acl(entries: &[AclEntry], mode: u16) -> Vec<AclEntry> {
    let mut inherited = entries.to_vec();
    let owner = ((mode >> 6) & 7) as u8;
    let group = ((mode >> 3) & 7) as u8;
    let other = (mode & 7) as u8;
    for entry in &mut inherited {
        match entry.tag {
            crate::ACL_USER_OBJ => entry.permissions &= owner,
            crate::ACL_GROUP_OBJ => entry.permissions &= group,
            crate::ACL_MASK => entry.permissions &= group,
            crate::ACL_OTHER => entry.permissions &= other,
            _ => {}
        }
    }
    inherited
}

fn validate_name(name: &str) -> Result<(), FsError> {
    if name.is_empty() {
        return Err(FsError::InvalidName);
    }
    if name.len() > 255 {
        return Err(FsError::NameTooLong);
    }
    if name.contains('/') {
        return Err(FsError::InvalidName);
    }
    Ok(())
}

fn file_type_tag(file_type: FileType) -> u8 {
    match file_type {
        FileType::Regular => 1,
        FileType::Directory => 2,
        FileType::Symlink => 3,
        FileType::Device => 4,
        FileType::Socket => 5,
        FileType::Pipe => 6,
    }
}

fn checksum_name(name: &str) -> u32 {
    name.bytes()
        .fold(0u32, |acc, byte| acc.wrapping_mul(16777619).wrapping_add(byte as u32))
}


#[cfg(test)]
mod replacement_tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn package_staging_shares_bytes_but_preserves_independent_versions_and_quotas() {
        // 16 reserved blocks, one root block and three free data blocks.
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 20,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        let data = Arc::new(vec![15; 512]);
        fs.install_version("/delivery", data.clone()).unwrap();
        fs.install_version("/installed", fs.file_version("/delivery").unwrap()).unwrap();
        assert!(Arc::ptr_eq(&data, &fs.file_version("/installed").unwrap()));
        let dest = fs.resolve_regular_file("/installed").unwrap();
        fs.write_regular_file(dest, 0, b"!").unwrap();
        assert_eq!(fs.file_version("/installed").unwrap()[0], b'!');
        assert_eq!(fs.file_version("/delivery").unwrap()[0], 15);
        assert_eq!(fs.install_version("/installed", Arc::new(vec![0; 1536])), Err(FsError::NoSpace));
        assert_eq!(fs.file_version("/installed").unwrap()[0], b'!');
        fs.remove_path("/delivery").unwrap();
        assert_eq!(data[0], 15);
    }

    #[test]
    fn rename_rejects_self_and_descendants_through_aliases_before_detaching() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 128,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_dir_all("/tree/child").unwrap();
        fs.create_symlink_path("/alias", "/tree/child").unwrap();
        for destination in ["/tree/self", "/tree/child/tree", "/alias/tree"] {
            assert_eq!(fs.rename_path("/tree", destination), Err(FsError::InvalidPath));
            assert!(fs.stat_path("/tree/child").is_ok());
        }
        fs.rename_path("/tree", "/new").unwrap();
        assert!(fs.stat_path("/new/child").is_ok());
    }

    #[test]
    fn revision_tracks_in_place_saves_renames_and_deletes_but_not_reads() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 128,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.replace_file_path("/design", b"old").unwrap();
        let before = fs.revision();
        let first = fs.stat_path("/design").unwrap();
        assert_eq!(fs.read_file_path("/design").unwrap(), b"old");
        assert_eq!(before, fs.revision());
        fs.replace_file_path("/design", b"new").unwrap();
        let saved = fs.stat_path("/design").unwrap();
        assert_eq!(first.inode, saved.inode);
        assert_ne!(first.generation, saved.generation);
        fs.rename_path("/design", "/other").unwrap();
        assert_ne!(saved.generation, fs.revision());
        let renamed = fs.revision();
        fs.remove_path("/other").unwrap();
        assert_ne!(renamed, fs.revision());
    }

    #[test]
    fn list_path_uses_inode_namespace_not_handle_namespace() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 20,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_dir_all("/tree").unwrap();
        let tree_inode = fs.stat_path("/tree").unwrap().inode;
        fs.replace_file_path("/file", b"x").unwrap();
        // Allocate enough handles that one numeric id equals the directory
        // inode id. list_path must not resolve the inode through that table.
        let mut handles = crate::process_files::ProcessFiles::new();
        for _ in 0..tree_inode.0 {
            handles.open(&fs, "/file").unwrap();
        }
        assert_eq!(fs.list_path("/tree").unwrap().entries.len(), 0);
    }

    #[test]
    fn nested_directory_stays_listable_after_child_write() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 20,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_dir_all("/home/tree").unwrap();
        assert!(fs.stat_path("/home/tree").unwrap().is_directory());
        fs.replace_file_path("/home/tree/child.txt", b"nested").unwrap();
        assert!(fs.stat_path("/home/tree").unwrap().is_directory());
        let listing = fs.list_path("/home/tree").unwrap();
        assert_eq!(listing.entries.len(), 1);
        assert_eq!(listing.entries[0].name, "child.txt");
    }

    #[test]
    fn literal_files_reject_aliases_before_open_or_create() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 200,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_dir_all("/home/data").unwrap();
        fs.replace_file_path("/home/data/code", b"module").unwrap();
        fs.create_symlink_path("/home/dirlink", "data").unwrap();
        fs.create_symlink_path("/home/link", "data/code").unwrap();
        fs.create_symlink_path("/home/dangling", "nothing").unwrap();
        assert_eq!(fs.metadata_literal_file("/home/data/code").unwrap().size_bytes, 6);
        assert_eq!(fs.metadata_literal_file("/home/data/new"), Err(FsError::NotFound));
        for path in ["/home/dirlink/code", "/home/dirlink/new", "/home/link", "/home/dangling"] {
            assert_eq!(fs.metadata_literal_file(path), Err(FsError::PermissionDenied), "{path}");
        }
        for path in ["home/link", "/home/../home/link", "/home//code", "/home/data/code/"] {
            assert_eq!(fs.metadata_literal_file(path), Err(FsError::InvalidPath));
        }
        fs.create_hard_link_path("/home/data/code", "/home/twin").unwrap();
        assert_eq!(fs.metadata_literal_file("/home/data/code"), Err(FsError::PermissionDenied));
        assert_eq!(fs.metadata_literal_file("/home/twin"), Err(FsError::PermissionDenied));
    }

    #[test]
    fn symbolic_links_resolve_relative_and_absolute_targets() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 200,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_dir_all("/home/dir").unwrap();
        fs.replace_file_path("/home/target", b"payload").unwrap();
        fs.create_symlink_path("/home/link", "target").unwrap();
        assert_eq!(fs.read_link_path("/home/link").unwrap(), "target");
        assert_eq!(fs.resolve_regular_file("/home/link").unwrap(),
                   fs.resolve_regular_file("/home/target").unwrap());
        assert_eq!(fs.stat_path("/home/link").unwrap().size_bytes, 7);
        fs.create_symlink_path("/absolute", "/home/target").unwrap();
        assert_eq!(fs.read_link_path("/absolute").unwrap(), "/home/target");
        assert_eq!(fs.resolve_regular_file("/absolute").unwrap(),
                   fs.resolve_regular_file("/home/target").unwrap());
        fs.create_symlink_path("/home/dirlink", "dir").unwrap();
        fs.replace_file_path("/home/dir/nested", b"nested").unwrap();
        assert_eq!(fs.read_file_path("/home/dirlink/nested").unwrap(), b"nested");

        fs.create_symlink_path("/dangling", "/home/missing").unwrap();
        assert_eq!(fs.read_link_path("/dangling").unwrap(), "/home/missing");
        assert_eq!(fs.stat_path("/dangling"), Err(FsError::NotFound));
        assert_eq!(fs.read_link_path("/home/target"), Err(FsError::InvalidPath));
        assert_eq!(fs.create_symlink_path("/home/link", "again"), Err(FsError::AlreadyExists));
        fs.create_symlink_path("/cycle-a", "/cycle-b").unwrap();
        fs.create_symlink_path("/cycle-b", "/cycle-a").unwrap();
        assert_eq!(fs.stat_path("/cycle-a"), Err(FsError::Unsupported));

        fs.create_symlink_path("/removable", "/home/target").unwrap();
        fs.remove_path("/removable").unwrap();
        assert!(fs.stat_path("/removable").is_err());
        assert!(fs.stat_path("/home/target").is_ok());
    }

    #[test]
    fn truncate_and_flush_use_the_resolved_regular_file() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 20,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_dir_all("/work").unwrap();
        fs.replace_file_path("/work/file", b"abcdef").unwrap();
        fs.create_symlink_path("/work/link", "file").unwrap();
        fs.truncate_path("/work/link", 3).unwrap();
        assert_eq!(fs.read_file_path("/work/file").unwrap(), b"abc");
        fs.truncate_path("/work/link", 5).unwrap();
        assert_eq!(fs.read_file_path("/work/file").unwrap(), b"abc\0\0");
        fs.flush_path("/work/link").unwrap();
        assert_eq!(fs.truncate_path("/work", 0), Err(FsError::IsDirectory));
    }

    #[test]
    fn positional_writes_zero_gaps_charge_quota_and_preserve_pinned_versions() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 20,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_dir_all("/work").unwrap();
        fs.replace_file_path("/work/data", b"old").unwrap();
        let old = fs.file_version("/work/data").unwrap();
        let inode = fs.resolve_regular_file("/work/data").unwrap();
        assert_eq!(fs.write_regular_file(inode, 7, b"!"), Err(FsError::InvalidPath));
        fs.write_file_at(inode, 7, b"!").unwrap();
        fs.write_file_at(inode, 80, b"").unwrap();
        assert_eq!(old.as_slice(), b"old");
        assert_eq!(fs.regular_file_range(inode, 0, 100).unwrap(), b"old\0\0\0\0!");
        let before = fs.stat_inode(inode).unwrap();
        assert_eq!(fs.write_file_at(inode, 8192, b"?"), Err(FsError::NoSpace));
        assert_eq!(fs.write_file_at(inode, u64::MAX, b"?"), Err(FsError::InvalidPath));
        assert_eq!(fs.resize_file_at(inode, u64::MAX), Err(FsError::NoSpace));
        assert_eq!(fs.stat_inode(inode).unwrap(), before);
        fs.resize_file_at(inode, 2).unwrap();
        fs.resize_file_at(inode, 4).unwrap();
        assert_eq!(fs.regular_file_range(inode, 0, 100).unwrap(), b"ol\0\0");
    }

    #[test]
    fn file_ranges_are_bounded_and_follow_the_inode_not_the_path() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 20,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_dir_all("/work").unwrap();
        fs.replace_file_path("/work/sample", &[0, 255, 7, 0, 42]).unwrap();
        let inode = fs.resolve_regular_file("/work/sample").unwrap();

        for offset in 0..=7 {
            for limit in 0..=7 {
                let input: &[u8] = &[0, 255, 7, 0, 42];
                let start = offset.min(input.len());
                let end = (start + limit).min(input.len());
                assert_eq!(fs.regular_file_range(inode, offset as u64, limit), Ok(&input[start..end]));
            }
        }
        assert!(fs.regular_file_range(inode, u64::MAX, usize::MAX).unwrap().is_empty());
        assert_eq!(fs.resolve_regular_file("/work"), Err(FsError::IsDirectory));
        assert_eq!(fs.resolve_regular_file("/work/missing"), Err(FsError::NotFound));
        fs.rename_path("/work/sample", "/work/renamed").unwrap();
        assert_eq!(fs.resolve_regular_file("/work/renamed"), Ok(inode));
        assert_eq!(fs.regular_file_range(inode, 1, 2).unwrap(), &[255, 7]);
        fs.remove_path("/work/renamed").unwrap();
        fs.replace_file_path("/work/renamed", b"other").unwrap();
        assert_eq!(fs.regular_file_range(inode, 0, 4), Err(FsError::NotFound));
        assert_ne!(fs.resolve_regular_file("/work/renamed"), Ok(inode));
    }

    #[test]
    fn stat_reports_type_and_size_without_reading() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 20,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_dir_all("/work/nested").unwrap();
        fs.replace_file_path("/work/nested/notes", b"important").unwrap();
        let file = fs.stat_path("/work/nested/notes").unwrap();
        assert!(file.is_file() && !file.is_directory());
        assert_eq!(file.size_bytes, 9);
        let dir = fs.stat_path("/work/nested").unwrap();
        assert!(dir.is_directory() && !dir.is_file());
        assert_eq!(dir.size_bytes, 0);
        let root = fs.stat_path("/").unwrap();
        assert!(root.is_directory());
        assert_eq!(fs.stat_path("/work/missing"), Err(FsError::NotFound));
        assert_eq!(fs.stat_path("/work/nested/notes/child"), Err(FsError::NotDirectory));
        fs.replace_file_path("/work/nested/notes", b"").unwrap();
        assert_eq!(fs.stat_path("/work/nested/notes").unwrap().size_bytes, 0);
        assert_eq!(fs.stat_path("/work/nested/notes").unwrap().permissions, InodePermissions(0o644));
        fs.set_permissions_path("/work/nested/notes", InodePermissions(0o400)).unwrap();
        assert_eq!(fs.stat_path("/work/nested/notes").unwrap().permissions, InodePermissions(0o400));
        assert_eq!(fs.set_permissions_path("/missing", InodePermissions(0o400)), Err(FsError::NotFound));
    }

    #[test]
    fn exclusive_transfer_reuses_bytes_and_rejects_aliases_or_capacity_loss() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 96,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_dir_all("/downloads").unwrap();
        let bytes = b"content".to_vec();
        let ptr = bytes.as_ptr();
        fs.create_file_owned_exclusive("/downloads/one", bytes).unwrap();
        assert_eq!(fs.file_version("/downloads/one").unwrap().as_ptr(), ptr);
        assert_eq!(fs.create_file_owned_exclusive("/downloads/one", Vec::new()), Err(FsError::AlreadyExists));
        assert_eq!(fs.read_file_path("/downloads/one").unwrap(), b"content");
        fs.create_symlink_path("/downloads/alias", "one").unwrap();
        fs.create_symlink_path("/downloads/broken", "missing").unwrap();
        fs.create_symlink_path("/link", "/downloads").unwrap();
        for name in ["/downloads/alias", "/downloads/broken", "/link/other", "/downloads/../other"] {
            assert!(fs.create_file_owned_exclusive(name, b"x".to_vec()).is_err(), "{name}");
        }
        assert_eq!(fs.read_file_path("/downloads/one").unwrap(), b"content");
        assert_eq!(fs.stat_path("/downloads/other"), Err(FsError::NotFound));
        assert_eq!(fs.stat_path("/downloads/missing"), Err(FsError::NotFound));
        let too_large = alloc::vec![0; 96 * 512];
        assert_eq!(fs.create_file_owned_exclusive("/downloads/two", too_large), Err(FsError::NoSpace));
        assert_eq!(fs.stat_path("/downloads/two"), Err(FsError::NotFound));
        fs.create_file_owned_exclusive("/downloads/empty", Vec::new()).unwrap();
        assert!(fs.read_file_path("/downloads/empty").unwrap().is_empty());
    }

    #[test]
    fn rejected_save_preserves_file_and_directories() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 20,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_dir_all("/work").unwrap();
        fs.replace_file_path("/work/notes", b"important").unwrap();
        assert_eq!(fs.replace_file_path("/work/notes", &[0; 2048]), Err(FsError::NoSpace));
        assert_eq!(fs.replace_file_path("/work", b"overwrite"), Err(FsError::IsDirectory));
        assert_eq!(fs.read_file_path("/work/notes").unwrap(), b"important");
        fs.replace_file_path("/work/notes", b"x").unwrap();
        assert_eq!(fs.read_file_path("/work/notes").unwrap(), b"x");
    }

    #[test]
    fn permission_bits_guard_files_traversal_and_create_rights() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 20,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_dir_all("/home/user").unwrap();
        fs.replace_file_path("/home/user/file", b"x").unwrap();
        fs.set_owner_path("/home/user", 1000, 1000).unwrap();
        fs.set_permissions_path("/home/user", InodePermissions(0o700)).unwrap();
        fs.set_owner_path("/home/user/file", 1000, 1000).unwrap();
        fs.set_permissions_path("/home/user/file", InodePermissions(0o600)).unwrap();

        assert!(fs.check_access_path("/home/user/file", 1000, 1000,
                                     AccessRequest::READ).is_ok());
        assert!(fs.check_access_path("/home/user/file", 1000, 1000,
                                     AccessRequest::WRITE).is_ok());
        assert_eq!(fs.check_access_path("/home/user/file", 2000, 2000,
                                        AccessRequest::READ),
                   Err(FsError::PermissionDenied));

        fs.set_permissions_path("/home/user", InodePermissions(0o755)).unwrap();
        assert_eq!(fs.check_access_path("/home/user/file", 2000, 2000,
                                        AccessRequest::READ),
                   Err(FsError::PermissionDenied));
        fs.set_permissions_path("/home/user/file", InodePermissions(0o644)).unwrap();
        assert!(fs.check_access_path("/home/user/file", 2000, 2000,
                                     AccessRequest::READ).is_ok());
        assert_eq!(fs.check_access_path("/home/user/file", 2000, 2000,
                                        AccessRequest::WRITE),
                   Err(FsError::PermissionDenied));
        assert!(fs.check_access_path("/home/user/file", 0, 0,
                                     AccessRequest::READ_WRITE).is_ok());

        fs.set_owner_path("/home/user/file", 1000, 100).unwrap();
        fs.set_permissions_path("/home/user/file", InodePermissions(0o640)).unwrap();
        assert!(fs.check_access_path("/home/user/file", 2000, 100,
                                     AccessRequest::READ).is_ok());
        assert_eq!(fs.check_access_path("/home/user/file", 2000, 100,
                                        AccessRequest::WRITE),
                   Err(FsError::PermissionDenied));

        assert_eq!(fs.check_access_parent("/home/user/new", 2000, 2000,
                                          AccessRequest::CREATE),
                   Err(FsError::PermissionDenied));
        fs.set_permissions_path("/home/user", InodePermissions(0o757)).unwrap();
        assert!(fs.check_access_parent("/home/user/new", 2000, 2000,
                                       AccessRequest::CREATE).is_ok());
        assert!(fs.check_create_path("/home/user/new/nested", 2000, 2000).is_ok());

        assert!(fs.check_owner_path("/home/user/file", 1000).is_ok());
        assert_eq!(fs.check_owner_path("/home/user/file", 2000),
                   Err(FsError::PermissionDenied));
        assert!(fs.check_owner_path("/home/user/file", 0).is_ok());
    }

    #[test]
    fn symlink_targets_are_reauthorized_on_traversal() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 24,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_dir_all("/secret").unwrap();
        fs.create_dir_all("/public").unwrap();
        fs.replace_file_path("/secret/data", b"x").unwrap();
        fs.replace_file_path("/public/target", b"y").unwrap();
        fs.replace_file_path("/public/closed", b"z").unwrap();
        fs.set_owner_path("/secret", 1000, 1000).unwrap();
        fs.set_permissions_path("/secret", InodePermissions(0o700)).unwrap();
        fs.set_owner_path("/secret/data", 1000, 1000).unwrap();
        fs.set_permissions_path("/secret/data", InodePermissions(0o600)).unwrap();
        fs.set_owner_path("/public", 1000, 1000).unwrap();
        fs.set_permissions_path("/public", InodePermissions(0o755)).unwrap();
        fs.set_owner_path("/public/target", 1000, 1000).unwrap();
        fs.set_permissions_path("/public/target", InodePermissions(0o644)).unwrap();
        fs.set_owner_path("/public/closed", 1000, 1000).unwrap();
        fs.set_permissions_path("/public/closed", InodePermissions(0o600)).unwrap();
        fs.create_symlink_path("/public/link", "/secret/data").unwrap();
        fs.create_symlink_path("/public/relative", "target").unwrap();
        fs.create_symlink_path("/public/closed_link", "closed").unwrap();
        fs.create_symlink_path("/public/dir", "/secret").unwrap();

        assert_eq!(fs.check_access_path("/public/link", 2000, 2000,
                                        AccessRequest::READ),
                   Err(FsError::PermissionDenied));
        assert!(fs.check_access_path("/public/relative", 2000, 2000,
                                     AccessRequest::READ).is_ok());
        assert_eq!(fs.check_access_path("/public/closed_link", 2000, 2000,
                                        AccessRequest::READ),
                   Err(FsError::PermissionDenied));
        assert_eq!(fs.check_access_path("/public/dir/data", 2000, 2000,
                                        AccessRequest::READ),
                   Err(FsError::PermissionDenied));
        assert!(fs.check_access_path("/public/link", 0, 0,
                                     AccessRequest::READ).is_ok());

        fs.set_permissions_path("/public/closed", InodePermissions(0o644)).unwrap();
        assert!(fs.check_access_path("/public/closed_link", 2000, 2000,
                                     AccessRequest::READ).is_ok());
    }

    #[test]
    fn acl_entries_extend_and_replace_mode_checks() {
        use crate::{AclEntry, ACL_GROUP_OBJ, ACL_MASK, ACL_OTHER, ACL_USER, ACL_USER_OBJ};
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 24,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.replace_file_path("/acl-file", b"x").unwrap();
        fs.set_owner_path("/acl-file", 1000, 1000).unwrap();
        fs.set_permissions_path("/acl-file", InodePermissions(0o600)).unwrap();

        let entries = [
            AclEntry::new(ACL_USER_OBJ, 0, 6),
            AclEntry::new(ACL_USER, 1234, 5),
            AclEntry::new(ACL_GROUP_OBJ, 0, 0),
            AclEntry::new(ACL_MASK, 0, 5),
            AclEntry::new(ACL_OTHER, 0, 0),
        ];
        fs.set_acl_path("/acl-file", &entries).unwrap();
        assert_eq!(fs.acl_path("/acl-file").unwrap(), Some(entries.to_vec()));
        assert!(fs.check_access_path("/acl-file", 1234, 1234,
                                     AccessRequest::READ).is_ok());
        assert_eq!(fs.check_access_path("/acl-file", 1234, 1234,
                                        AccessRequest::WRITE),
                   Err(FsError::PermissionDenied));
        assert_eq!(fs.check_access_path("/acl-file", 2000, 2000,
                                        AccessRequest::READ),
                   Err(FsError::PermissionDenied));
        assert!(fs.check_access_path("/acl-file", 1000, 1000,
                                     AccessRequest::READ).is_ok());

        let missing_mask = [
            AclEntry::new(ACL_USER_OBJ, 0, 6),
            AclEntry::new(ACL_USER, 1234, 4),
            AclEntry::new(ACL_GROUP_OBJ, 0, 0),
            AclEntry::new(ACL_OTHER, 0, 0),
        ];
        assert_eq!(fs.set_acl_path("/acl-file", &missing_mask),
                   Err(FsError::InvalidPath));

        fs.clear_acl_path("/acl-file").unwrap();
        assert_eq!(fs.acl_path("/acl-file").unwrap(), None);
        assert_eq!(fs.check_access_path("/acl-file", 1234, 1234,
                                        AccessRequest::READ),
                   Err(FsError::PermissionDenied));
    }

    #[test]
    fn default_acl_is_inherited_by_files_and_directories() {
        use crate::{AclEntry, ACL_GROUP_OBJ, ACL_MASK, ACL_OTHER, ACL_USER, ACL_USER_OBJ};
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 32,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_dir_all("/default").unwrap();
        fs.set_owner_path("/default", 1000, 1000).unwrap();
        fs.set_permissions_path("/default", InodePermissions(0o755)).unwrap();
        let entries = [
            AclEntry::new(ACL_USER_OBJ, 0, 7),
            AclEntry::new(ACL_USER, 1234, 5),
            AclEntry::new(ACL_GROUP_OBJ, 0, 0),
            AclEntry::new(ACL_MASK, 0, 5),
            AclEntry::new(ACL_OTHER, 0, 0),
        ];
        fs.set_default_acl_path("/default", &entries).unwrap();
        assert_eq!(fs.default_acl_path("/default").unwrap(), Some(entries.to_vec()));

        fs.create_file_path("/default/inherited", b"x").unwrap();
        let inherited = fs.acl_path("/default/inherited").unwrap().unwrap();
        assert!(inherited.iter().any(|entry| entry.tag == ACL_USER
            && entry.id == 1234 && entry.permissions & 4 != 0));
        assert!(fs.check_access_path("/default/inherited", 1234, 1234,
                                     AccessRequest::READ).is_ok());
        assert_eq!(fs.check_access_path("/default/inherited", 1234, 1234,
                                        AccessRequest::WRITE),
                   Err(FsError::PermissionDenied));

        fs.create_dir_all("/default/sub").unwrap();
        assert_eq!(fs.default_acl_path("/default/sub").unwrap(), Some(entries.to_vec()));
        fs.create_file_path("/default/sub/deep", b"y").unwrap();
        let sub_check = fs.check_access_path("/default/sub", 1234, 1234,
                                             AccessRequest::EXECUTE);
        let deep_check = fs.check_access_path("/default/sub/deep", 1234, 1234,
                                              AccessRequest::READ);
        assert!(sub_check.is_ok() && deep_check.is_ok(),
                "sub={sub_check:?} deep={deep_check:?} sub_acl={:?} deep_acl={:?}",
                fs.acl_path("/default/sub").unwrap(),
                fs.acl_path("/default/sub/deep").unwrap());

        fs.clear_default_acl_path("/default").unwrap();
        assert_eq!(fs.default_acl_path("/default").unwrap(), None);
        fs.create_file_path("/default/plain", b"z").unwrap();
        assert_eq!(fs.acl_path("/default/plain").unwrap(), None);
    }

    #[test]
    fn capability_bypasses_dac_and_owner_checks() {
        use crate::{CAP_DAC_OVERRIDE, CAP_FOWNER};
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 24,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.replace_file_path("/cap-target", b"x").unwrap();
        fs.set_owner_path("/cap-target", 1000, 1000).unwrap();
        fs.set_permissions_path("/cap-target", InodePermissions(0o600)).unwrap();
        assert_eq!(fs.check_access_path("/cap-target", 1234, 1234,
                                        AccessRequest::READ),
                   Err(FsError::PermissionDenied));
        assert!(fs.check_access_path_with_caps("/cap-target", 1234, 1234,
                                               AccessRequest::READ_WRITE,
                                               CAP_DAC_OVERRIDE).is_ok());
        assert_eq!(fs.check_owner_path("/cap-target", 1234),
                   Err(FsError::PermissionDenied));
        assert!(fs.check_owner_path_with_caps("/cap-target", 1234,
                                              CAP_FOWNER).is_ok());
    }

    #[test]
    fn file_capabilities_round_trip() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 24,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.replace_file_path("/cap-file", b"x").unwrap();
        assert_eq!(fs.capabilities_path("/cap-file").unwrap(), 0);
        let bits = (1u64 << 1) | (1u64 << 13);
        fs.set_capabilities_path("/cap-file", bits).unwrap();
        assert_eq!(fs.capabilities_path("/cap-file").unwrap(), bits);
        fs.set_capabilities_path("/cap-file", 0).unwrap();
        assert_eq!(fs.capabilities_path("/cap-file").unwrap(), 0);
    }

    #[test]
    fn file_capability_sets_round_trip() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 24,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.replace_file_path("/cap-sets", b"x").unwrap();
        assert_eq!(fs.capability_sets_path("/cap-sets").unwrap(),
                   FileCapabilitySets::default());
        let sets = FileCapabilitySets {
            permitted: (1 << 1) | (1 << 13),
            inheritable: 1 << 3,
            effective: true,
        };
        fs.set_capability_sets_path("/cap-sets", sets).unwrap();
        assert_eq!(fs.capability_sets_path("/cap-sets").unwrap(), sets);
        assert_eq!(fs.capabilities_path("/cap-sets").unwrap(), sets.permitted);
        fs.set_capabilities_path("/cap-sets", 1 << 1).unwrap();
        let updated = fs.capability_sets_path("/cap-sets").unwrap();
        assert_eq!(updated.permitted, 1 << 1);
        assert_eq!(updated.inheritable, sets.inheritable);
        assert!(updated.effective);
        fs.set_capability_sets_path("/cap-sets", FileCapabilitySets::default()).unwrap();
        assert_eq!(fs.capability_sets_path("/cap-sets").unwrap(),
                   FileCapabilitySets::default());
    }

    #[test]
    fn set_owner_nofollow_changes_symlink_not_target() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 24,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_dir_all("/work").unwrap();
        fs.replace_file_path("/work/target", b"payload").unwrap();
        fs.create_symlink_path("/work/link", "target").unwrap();
        fs.set_owner_path("/work/target", 1000, 1001).unwrap();

        let root = InodeId(fs.superblock.root_inode);
        assert_eq!(fs.resolve_path_nofollow("").unwrap(), root);
        assert_eq!(fs.resolve_path_nofollow("/").unwrap(), root);

        let link_inode = fs.resolve_path_nofollow("/work/link").unwrap();
        let target_inode = fs.resolve_path_nofollow("/work/target").unwrap();
        assert_ne!(link_inode, target_inode);
        assert_eq!(fs.node(link_inode).unwrap().metadata.uid, 0);
        assert_eq!(fs.node(link_inode).unwrap().metadata.gid, 0);
        assert_eq!(fs.resolve_path_nofollow("/work/link").unwrap(), link_inode);
        assert_eq!(fs.resolve_path("/work/link").unwrap(), target_inode);

        fs.set_owner_path_nofollow("/work/link", 2000, 2001).unwrap();
        let link_meta = fs.node(link_inode).unwrap().metadata;
        assert_eq!((link_meta.uid, link_meta.gid), (2000, 2001));
        let target_meta = fs.node(target_inode).unwrap().metadata;
        assert_eq!((target_meta.uid, target_meta.gid), (1000, 1001));
        let stat = fs.stat_path("/work/link").unwrap();
        assert_eq!((stat.uid, stat.gid), (1000, 1001));

        // u32::MAX keeps the existing field.
        fs.set_owner_path_nofollow("/work/link", u32::MAX, 3000).unwrap();
        let link_meta = fs.node(link_inode).unwrap().metadata;
        assert_eq!((link_meta.uid, link_meta.gid), (2000, 3000));
        fs.set_owner_path_nofollow("/work/link", 4000, u32::MAX).unwrap();
        let link_meta = fs.node(link_inode).unwrap().metadata;
        assert_eq!((link_meta.uid, link_meta.gid), (4000, 3000));
    }

    #[test]
    fn set_owner_nofollow_handles_dangling_symlink() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 24,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_symlink_path("/dangling", "/missing").unwrap();
        fs.set_owner_path_nofollow("/dangling", 1234, 5678).unwrap();
        let inode = fs.resolve_path_nofollow("/dangling").unwrap();
        let meta = fs.node(inode).unwrap().metadata;
        assert_eq!((meta.uid, meta.gid), (1234, 5678));
        assert_eq!(fs.set_owner_path("/dangling", 1, 2), Err(FsError::NotFound));
        let meta = fs.node(inode).unwrap().metadata;
        assert_eq!((meta.uid, meta.gid), (1234, 5678));
    }

    #[test]
    fn set_owner_nofollow_follows_intermediate_symlink() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 24,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_dir_all("/real").unwrap();
        fs.replace_file_path("/real/file", b"x").unwrap();
        fs.create_symlink_path("/alias", "real").unwrap();
        fs.set_owner_path_nofollow("/alias/file", 2100, 2200).unwrap();
        let file_inode = fs.resolve_path_nofollow("/real/file").unwrap();
        assert_eq!(fs.resolve_path_nofollow("/alias/file").unwrap(), file_inode);
        let meta = fs.node(file_inode).unwrap().metadata;
        assert_eq!((meta.uid, meta.gid), (2100, 2200));
        assert_eq!((fs.stat_path("/alias/file").unwrap().uid,
                    fs.stat_path("/alias/file").unwrap().gid), (2100, 2200));
    }

    #[test]
    fn set_owner_nofollow_trailing_slash_requires_directory() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 24,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_dir_all("/work/dir").unwrap();
        fs.replace_file_path("/work/target", b"x").unwrap();
        fs.create_symlink_path("/work/filelink", "target").unwrap();
        fs.create_symlink_path("/work/dirlink", "dir").unwrap();
        fs.set_owner_path_nofollow("/work/filelink", 1000, 1000).unwrap();
        fs.set_owner_path_nofollow("/work/dirlink", 1000, 1000).unwrap();
        fs.set_owner_path("/work/target", 111, 112).unwrap();
        fs.set_owner_path("/work/dir", 222, 223).unwrap();

        assert_eq!(fs.set_owner_path_nofollow("/work/filelink/", 9, 9),
                   Err(FsError::NotDirectory));
        assert_eq!(fs.set_owner_path_nofollow("/work/target/", 9, 9),
                   Err(FsError::NotDirectory));
        let filelink = fs.resolve_path_nofollow("/work/filelink").unwrap();
        assert_eq!((fs.node(filelink).unwrap().metadata.uid,
                    fs.node(filelink).unwrap().metadata.gid), (1000, 1000));
        assert_eq!((fs.stat_path("/work/filelink").unwrap().uid,
                    fs.stat_path("/work/filelink").unwrap().gid), (111, 112));

        fs.set_owner_path_nofollow("/work/dirlink/", 3000, 3001).unwrap();
        let dir_inode = fs.resolve_path("/work/dir").unwrap();
        assert_eq!(fs.resolve_path_nofollow("/work/dirlink/").unwrap(), dir_inode);
        let meta = fs.node(dir_inode).unwrap().metadata;
        assert_eq!((meta.uid, meta.gid), (3000, 3001));
        let dirlink = fs.resolve_path_nofollow("/work/dirlink").unwrap();
        assert_eq!((fs.node(dirlink).unwrap().metadata.uid,
                    fs.node(dirlink).unwrap().metadata.gid), (1000, 1000));
    }

    #[test]
    fn stat_nofollow_normalizes_the_parent_and_keeps_the_final_name() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 64,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        assert_eq!(fs.stat_path_nofollow("/pkg/status"), Err(FsError::NotFound));
        fs.create_dir_all("/pkg").unwrap();
        assert_eq!(fs.stat_path_nofollow("/pkg/status"), Err(FsError::NotFound));
        fs.replace_file_path("/pkg/status", b"ready").unwrap();
        let status = fs.stat_path("/pkg/status").unwrap();
        for path in ["/pkg/status", "pkg/status", " / pkg /status ", "//./pkg//./status"] {
            assert_eq!(fs.stat_path_nofollow(path), Ok(status), "{path}");
        }
        assert_eq!(fs.stat_path_nofollow("/pkg/ status"), Err(FsError::NotFound));
        assert_eq!(fs.stat_path_nofollow("/ .. /status"), Err(FsError::Unsupported));
        assert_eq!(fs.stat_path_nofollow("/absent/../status"), Err(FsError::Unsupported));
        let long = alloc::format!("/{}/status", "x".repeat(256));
        assert_eq!(fs.stat_path_nofollow(&long), Err(FsError::NameTooLong));
        fs.replace_file_path("/plain", b"file").unwrap();
        assert_eq!(fs.stat_path_nofollow("/plain/status"), Err(FsError::NotDirectory));
        assert_eq!(fs.stat_path_nofollow("/./plain"), fs.stat_path("/plain"));
    }

    #[test]
    fn stat_nofollow_follows_nested_parent_links_but_keeps_a_dangling_leaf() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 64,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_dir_all("/store/data").unwrap();
        fs.create_symlink_path("/store/data/status", "missing").unwrap();
        fs.create_symlink_path("/store/current", "data").unwrap();
        fs.create_symlink_path("/next", "/store/current").unwrap();
        fs.create_symlink_path("/pkg", "next").unwrap();
        let link = fs.stat_path_nofollow("/pkg/status").unwrap();
        assert_eq!(link.file_type, FileType::Symlink);
        assert_eq!(link, fs.stat_path_nofollow("/store/data/status").unwrap());
        assert_eq!(fs.stat_path("/pkg/status"), Err(FsError::NotFound));
        fs.create_symlink_path("/loop", "loop").unwrap();
        assert_eq!(fs.stat_path_nofollow("/loop/status"), Err(FsError::Unsupported));
    }

    #[test]
    fn stat_nofollow_checks_the_current_session_for_root_entries() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 64,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_dir_all("/root").unwrap();
        fs.replace_file_path("/root/secret", b"private").unwrap();
        fs.create_symlink_path("/alias", "/root").unwrap();
        fs.select_desktop_home(1000, [0; 16], true).unwrap();
        assert_eq!(fs.stat_path_nofollow("/home/user").unwrap().uid, 1000);
        assert!(fs.stat_path_nofollow("/root/secret").is_ok());
        fs.select_desktop_home(1001, [1; 16], false).unwrap();
        assert_eq!(fs.stat_path_nofollow("/home/user").unwrap().uid, 1001);
        for path in ["/root/secret", "/alias/secret", "/home/other"] {
            assert_eq!(fs.stat_path_nofollow(path), Err(FsError::PermissionDenied), "{path}");
        }
    }

    #[test]
    fn stat_nofollow_reports_symlink_metadata() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 24,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_dir_all("/work").unwrap();
        fs.replace_file_path("/work/target", b"payload").unwrap();
        fs.create_symlink_path("/work/link", "target").unwrap();
        fs.set_owner_path("/work/target", 1000, 1001).unwrap();
        fs.set_owner_path_nofollow("/work/link", 2000, 2001).unwrap();

        let link = fs.stat_path_nofollow("/work/link").unwrap();
        assert_eq!(link.file_type, FileType::Symlink);
        assert_eq!(link.size_bytes, "target".len() as u64);
        assert_eq!((link.uid, link.gid), (2000, 2001));
        assert!(!link.is_directory());

        let target = fs.stat_path("/work/link").unwrap();
        assert_eq!(target.file_type, FileType::Regular);
        assert_eq!(target.size_bytes, 7);
        assert_eq!((target.uid, target.gid), (1000, 1001));
        assert_ne!(link.size_bytes, target.size_bytes);
    }

    #[test]
    fn stat_nofollow_dangling_symlink() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 24,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_symlink_path("/dangling", "/missing").unwrap();
        fs.set_owner_path_nofollow("/dangling", 1234, 5678).unwrap();

        let link = fs.stat_path_nofollow("/dangling").unwrap();
        assert_eq!(link.file_type, FileType::Symlink);
        assert_eq!(link.size_bytes, "/missing".len() as u64);
        assert_eq!((link.uid, link.gid), (1234, 5678));
        assert_eq!(fs.stat_path("/dangling"), Err(FsError::NotFound));
    }

    #[test]
    fn stat_nofollow_follows_intermediate_symlink() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 24,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_dir_all("/real").unwrap();
        fs.replace_file_path("/real/file", b"xyz").unwrap();
        fs.set_owner_path("/real/file", 2100, 2200).unwrap();
        fs.create_symlink_path("/alias", "real").unwrap();

        let via_alias = fs.stat_path_nofollow("/alias/file").unwrap();
        let direct = fs.stat_path_nofollow("/real/file").unwrap();
        assert_eq!(via_alias.file_type, FileType::Regular);
        assert_eq!(via_alias.size_bytes, 3);
        assert_eq!((via_alias.uid, via_alias.gid), (2100, 2200));
        assert_eq!(via_alias.file_type, direct.file_type);
        assert_eq!(via_alias.size_bytes, direct.size_bytes);
        assert_eq!((via_alias.uid, via_alias.gid), (direct.uid, direct.gid));
    }

    #[test]
    fn stat_nofollow_trailing_slash_requires_directory() {
        let mut fs = MemoryVolume::new(VolumeId(1), BlockSize(512), 24,
            FsCapabilities { block_size: BlockSize(512), features: &[] });
        fs.create_dir_all("/work/dir").unwrap();
        fs.replace_file_path("/work/target", b"x").unwrap();
        fs.create_symlink_path("/work/filelink", "target").unwrap();
        fs.create_symlink_path("/work/dirlink", "dir").unwrap();
        fs.set_owner_path("/work/dir", 222, 223).unwrap();
        fs.set_owner_path_nofollow("/work/dirlink", 1000, 1000).unwrap();

        assert_eq!(fs.stat_path_nofollow("/work/filelink/"),
                   Err(FsError::NotDirectory));
        let dir = fs.stat_path_nofollow("/work/dirlink/").unwrap();
        assert_eq!(dir.file_type, FileType::Directory);
        assert!(dir.is_directory());
        assert_eq!((dir.uid, dir.gid), (222, 223));
        let link = fs.stat_path_nofollow("/work/dirlink").unwrap();
        assert_eq!(link.file_type, FileType::Symlink);
        assert_eq!((link.uid, link.gid), (1000, 1000));
    }
}
