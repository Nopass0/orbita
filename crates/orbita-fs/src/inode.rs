use crate::{ExtentTree, FileOffset};

/// Identifier of an inode on disk.
#[derive(Debug, Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct InodeId(pub u64);

/// A broad file type classification.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum FileType {
    Regular,
    Directory,
    Symlink,
    Device,
    Socket,
    Pipe,
}

/// Lower-level inode kind, kept distinct from user-facing file type.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum InodeKind {
    File,
    Directory,
    InlineData,
    Special,
}

/// Permission model used by the filesystem metadata.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub struct InodePermissions(pub u16);

/// POSIX ACL tag values used by [`AclEntry`].
pub const ACL_USER_OBJ: u16 = 0x01;
pub const ACL_USER: u16 = 0x02;
pub const ACL_GROUP_OBJ: u16 = 0x04;
pub const ACL_GROUP: u16 = 0x08;
pub const ACL_MASK: u16 = 0x10;
pub const ACL_OTHER: u16 = 0x20;

/// One access-ACL entry. `id` is meaningful only for `ACL_USER`/`ACL_GROUP`.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub struct AclEntry {
    pub tag: u16,
    pub id: u32,
    pub permissions: u8,
}

impl AclEntry {
    pub const fn new(tag: u16, id: u32, permissions: u8) -> Self {
        Self { tag, id, permissions: permissions & 7 }
    }
}

/// File mode metadata.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub struct FileMode(pub u32);

/// Flags stored in the inode record.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub struct InodeFlags(pub u32);

impl InodeFlags {
    /// Returns true if the inode contains the requested flag.
    pub fn contains(self, flag: InodeFlags) -> bool {
        (self.0 & flag.0) != 0
    }
}

impl InodeFlags {
    pub const IMMUTABLE: Self = Self(1 << 0);
    pub const APPEND_ONLY: Self = Self(1 << 1);
    pub const IMMORTAL: Self = Self(1 << 2);
    pub const INLINE_DATA: Self = Self(1 << 3);
    pub const COW_ROOT: Self = Self(1 << 4);
}

/// Signed Unix nanoseconds shared by all callers of the same inode.
/// Access and modification are unknown until written. An explicit Unix
/// epoch is a valid date. There is no extra allocation per path.
#[derive(Debug, Copy, Clone, Default, Eq, PartialEq)]
pub struct FileTimes {
    pub accessed_ns: Option<i64>,
    pub modified_ns: Option<i64>,
    pub changed_ns: i64,
}

impl FileTimes {
    /// The seconds field is signed and the fraction is non-negative even
    /// immediately before 1970. Reject rather than wrap unrepresentable dates.
    pub fn compose(seconds: i64, nanos: u64) -> Option<i64> {
        if nanos >= 1_000_000_000 {
            return None;
        }
        i64::try_from(i128::from(seconds) * 1_000_000_000 + i128::from(nanos)).ok()
    }

    /// Access, data modification and metadata change, in that order.
    pub fn parts(self) -> [[i64; 2]; 3] {
        [self.accessed_ns.unwrap_or(0), self.modified_ns.unwrap_or(0), self.changed_ns]
            .map(|n| [n.div_euclid(1_000_000_000), n.rem_euclid(1_000_000_000)])
    }
}

/// Metadata that can be queried without reading the full inode payload.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub struct InodeMetadata {
    pub inode: InodeId,
    pub kind: InodeKind,
    pub file_type: FileType,
    pub permissions: InodePermissions,
    pub mode: FileMode,
    /// Stored owner id. The VFS records it but does not enforce access yet.
    pub uid: u32,
    /// Stored group id. The VFS records it but does not enforce access yet.
    pub gid: u32,
    pub size_bytes: u64,
    pub blocks: u64,
    pub times: FileTimes,
    pub generation: u64,
}

impl InodeMetadata {
    /// Returns true when the inode describes a directory.
    pub fn is_directory(&self) -> bool {
        self.kind == InodeKind::Directory || self.file_type == FileType::Directory
    }

    /// Returns true when the inode describes a regular file.
    pub fn is_file(&self) -> bool {
        self.kind == InodeKind::File || self.file_type == FileType::Regular
    }
}

/// The on-disk inode object.
#[derive(Debug, Clone)]
pub struct Inode {
    pub meta: InodeMetadata,
    pub flags: InodeFlags,
    pub extents: ExtentTree,
    pub parent: Option<InodeId>,
    pub checksum: Option<u64>,
    pub inline_data_len: u32,
    pub inline_data_offset: Option<FileOffset>,
}
