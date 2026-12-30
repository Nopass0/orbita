#![no_std]

extern crate alloc;

// Orbita FS, also referred to as NebulaFS in higher-level docs.
//
// This crate defines the core filesystem contracts and on-disk metadata
// model. It does not talk to a specific block device yet; that integration
// belongs to a storage backend layer.

mod checksum;
mod compression;
mod device;
pub mod diskfs;
pub mod fat;
pub mod fat_writer;
mod directory;
mod extent;
mod inode;
mod journal;
mod layout;
mod object;
mod mount;
mod memory;
pub use memory::profile::Profile;
pub mod mirror;
pub mod portable;
pub mod provision;
mod process_files;
mod superblock;
mod runtime;
mod volume;

pub use checksum::{ChecksumAlgorithm, ChecksumDigest, ChecksumHook};
pub use compression::{CompressionAlgorithm, CompressionHook, CompressionLevel};
pub use device::{
    BlockDevice, BlockDeviceError, BlockDeviceGeometry, BlockDeviceInfo, BlockDeviceStats,
    BlockRequest, BlockRequestKind, BlockResponse,
};
pub use directory::{DirectoryEntry, DirectoryIndex, DirectoryKey, DirectoryRecord};
pub use extent::{Extent, ExtentFlags, ExtentKey, ExtentNode, ExtentTree, FileOffset};
pub use inode::{
    AclEntry, FileMode, FileTimes, FileType, Inode, InodeFlags, InodeId, InodeKind, InodeMetadata,
    InodePermissions, ACL_GROUP, ACL_GROUP_OBJ, ACL_MASK, ACL_OTHER, ACL_USER, ACL_USER_OBJ,
};
pub use journal::{
    JournalAction, JournalCommit, JournalEntry, JournalKind, JournalPolicy, JournalReplay,
    JournalReplayError, JournalReplayProgress, JournalReplayState, TransactionId,
};
pub use layout::{
    BlockAddress, BlockAllocator, BlockSize, FsCapabilities, FsFeature, FsLayout, FsPartition,
    SpaceReservation,
};
pub use mount::{FsMountDescriptor, MountedVolumeState};
pub use memory::{DesktopDescription, DesktopFiles, DesktopGrant, DesktopHandle, AccessRequest, FileCapabilitySets, FileRead, FileSource, FileAccessWatch, FileRangeView, FileVersionWatch, FileVersionView, MemoryVolume, CAP_DAC_OVERRIDE, CAP_FOWNER};
pub use process_files::{PreparedWrite, ProcessFiles, READ_DESCRIPTOR_LIMIT, ReadDescriptorError, WorkerFiles};
pub use object::{FsObject, FsObjectHandle, ObjectAttributes, ObjectKind};
pub use superblock::{FsChecksumPolicy, FsCompressionPolicy, Superblock, SuperblockFlags};
pub use layout::VolumeId;
pub use runtime::{FilesystemRuntime, RuntimeMountError};
pub use volume::{
    DirectoryCreateOptions, DirectoryCursor, DirectoryHandle, DirectoryListing,
    DirectoryListingEntry, DirectoryOpenOptions, FileCreateOptions, FileHandle, FileOpenOptions,
    FilesystemVolume, FsError, OpenDirectoryHandle, OpenFileHandle, ReadResult, SyncReport,
    VolumeFormatError, VolumeFormatReport, VolumeFormatRequest, VolumeHandle, VolumeInfo,
    VolumeInspector, VolumeSpaceStats, VolumeStatistics, VolumeFormatter, WriteResult,
};
