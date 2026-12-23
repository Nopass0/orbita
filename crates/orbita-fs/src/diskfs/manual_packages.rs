//! Disk storage contracts for explicitly installed packages.
//!
//! This store is deliberately separate from the firmware delivery volume
//! and the guest's temporary `/apps` staging. Callers must supply a trusted
//! system volume and validate an ORBEXEC image before executing it.

use super::{BLOCK_PAYLOAD, INODE_KIND_FILE, Inode, OrbitaDiskFs, SECTOR, SectorDevice, bit_set, set_bit};
use alloc::{format, string::String, vec::Vec};

/// Managed directory on the persistent system volume, not a package search path.
pub const DIRECTORY: &str = "/var/lib/orbita/pkg/manual";
/// Size limit for one image. Reject before traversing its disk chain.
pub const MAX_IMAGE_BYTES: usize = 4 * 1024 * 1024;
/// OrbitaFS stores 56 bytes per path component, of which 8 are `.orbexec`.
const MAX_NAME_BYTES: usize = 48;

/// A bounded, canonical package key, independent of filesystem paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackageName<'a>(&'a str);

impl<'a> PackageName<'a> {
    /// Accept one lowercase ASCII name of 1–48 bytes, starting alphanumeric.
    /// Subsequent bytes may be lowercase ASCII alphanumeric, '-' or '_'.
    /// Returns `None` on a malformed key; does not canonicalize input.
    ///
    /// ```
    /// use orbita_fs::diskfs::manual_packages::PackageName;
    /// assert_eq!(PackageName::parse("image-viewer").unwrap().as_str(), "image-viewer");
    /// assert!(PackageName::parse("image viewer").is_none());
    /// ```
    pub fn parse(name: &'a str) -> Option<Self> {
        let first = name.as_bytes().first().copied()?;
        let atom = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
        (name.len() <= MAX_NAME_BYTES && atom(first)
            && name.bytes().all(|b| atom(b) || b == b'-' || b == b'_'))
            .then_some(Self(name))
    }

    /// Return the unchanged canonical name, without an extension.
    pub fn as_str(self) -> &'a str { self.0 }

    /// Build this entry's single managed path.
    fn path(self) -> String { format!("{DIRECTORY}/{}.orbexec", self.0) }
}

/// A store failure. `None` from a successful read means no file is installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Image bytes are empty or exceed the explicit size limit.
    InvalidLength,
    /// A non-file or invalid/truncated block chain was found at this key.
    InvalidRecord,
    /// A read failed or OrbitaFS could not commit the replacement.
    Storage,
    /// Another cooperative installation owns this volume.
    Busy,
}

mod install;
pub(super) use install::Install;
pub use install::Progress;

/// Result of removing one authoritative package entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Removal {
    /// The named package was not present; nothing was written.
    Absent,
    /// The inode was unpublished and its data-sector frees were saved.
    Removed,
    /// The inode was unpublished but allocation metadata could not be saved.
    /// Data sectors remain reserved in memory for conservative cleanup.
    RemovedReclaimDeferred,
}

/// Authoritative disk-side image storage; no separate registry is written.
pub struct ManualPackageStore<'a, D> {
    fs: &'a mut OrbitaDiskFs,
    device: &'a mut D,
}

impl<'a, D: SectorDevice> ManualPackageStore<'a, D> {
    /// Borrow the intended system volume `fs` and its matching block `device`.
    /// No write occurs until `save` is called.
    pub fn new(fs: &'a mut OrbitaDiskFs, device: &'a mut D) -> Self {
        Self { fs, device }
    }

    /// Save or replace the image under the canonical `name`.
    ///
    /// Returns an explicit error without reporting an install on failure.
    /// OrbitaFS allocates the new chain before replacing an existing inode;
    /// this is not a guarantee against a power loss during a metadata write.
    /// The bytes are storage only: the caller must validate their executable format.
    pub fn save(&mut self, name: PackageName<'_>, bytes: &[u8]) -> Result<(), Error> {
        if self.fs.pending_install.is_some() { return Err(Error::Busy); }
        if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
            return Err(Error::InvalidLength);
        }
        if self.fs.write_file(self.device, &name.path(), bytes) {
            Ok(())
        } else {
            Err(Error::Storage)
        }
    }

    /// Return canonical names of bounded manual image files, in lexical order.
    ///
    /// Directories, malformed names and empty or oversized files are ignored.
    /// This reads metadata only; the executable and its exact chain must still
    /// be checked by `load` and the caller before running the package.
    pub fn names(&self) -> Vec<String> {
        let entries = self.fs.list_dir(DIRECTORY).unwrap_or_default();
        let mut names: Vec<_> = entries.into_iter().filter_map(|entry| {
            let name = PackageName::parse(entry.strip_suffix(".orbexec")?)?;
            let inode = self.fs.find_inode(&name.path())?;
            if inode.kind != INODE_KIND_FILE || !(1..=MAX_IMAGE_BYTES).contains(&(inode.size as usize)) {
                return None;
            }
            Some(String::from(name.as_str()))
        }).collect();
        names.sort_unstable();
        names
    }

    /// Unpublish the managed image `name` and only then reclaim its sectors.
    ///
    /// An absent entry is a no-op. Invalid kind, oversized image or an
    /// unverified chain is not removed. A failure before inode commit leaves
    /// the previous entry and allocation intact under atomic-sector writes.
    /// A bitmap flush failure after commit may leak reserved sectors, but
    /// cannot re-publish the inode. This is not a power-loss journal.
    pub fn remove(&mut self, name: PackageName<'_>) -> Result<Removal, Error> {
        if self.fs.pending_install.is_some() { return Err(Error::Busy); }
        let Some(slot) = self.fs.resolve_index(&name.path()) else { return Ok(Removal::Absent) };
        let previous = self.fs.inodes[slot];
        if previous.kind != INODE_KIND_FILE {
            return Err(Error::InvalidRecord);
        }
        if !(1..=MAX_IMAGE_BYTES).contains(&(previous.size as usize)) {
            return Err(Error::InvalidLength);
        }
        let chain = self.fs.read_exact_chain(self.device, previous).ok_or(Error::InvalidRecord)?;
        self.fs.inodes[slot] = Inode::empty();
        if !self.fs.flush_inode(self.device, slot) {
            self.fs.inodes[slot] = previous;
            return Err(Error::Storage);
        }
        self.fs.free_blocks(&chain);
        if self.fs.flush_bitmap(self.device) {
            return Ok(Removal::Removed);
        }
        // An unsuccessful metadata flush may have written only a prefix.
        // Do not reuse any of these sectors in this mounted instance.
        for block in chain {
            if bit_set(&self.fs.bitmap, block as usize) {
                set_bit(&mut self.fs.bitmap, block as usize, false);
                self.fs.free_count -= 1;
            }
        }
        Ok(Removal::RemovedReclaimDeferred)
    }

    /// Read the exact stored bytes, validating file kind, length and chain.
    /// Returns `Ok(None)` for an absent key, not for a damaged record.
    pub fn load(&mut self, name: PackageName<'_>) -> Result<Option<Vec<u8>>, Error> {
        let Some(inode) = self.fs.find_inode(&name.path()) else { return Ok(None) };
        if inode.kind != INODE_KIND_FILE {
            return Err(Error::InvalidRecord);
        }
        let length = inode.size as usize;
        if length == 0 || length > MAX_IMAGE_BYTES {
            return Err(Error::InvalidLength);
        }
        let chain = self.fs.read_exact_chain(self.device, *inode).ok_or(Error::InvalidRecord)?;
        let mut out = Vec::with_capacity(length);
        let mut sector = [0; SECTOR];
        for block in chain {
            if !self.device.read_sector(block, &mut sector) {
                return Err(Error::Storage);
            }
            let take = (length - out.len()).min(BLOCK_PAYLOAD);
            out.extend_from_slice(&sector[8..8 + take]);
        }
        (out.len() == length).then_some(Some(out)).ok_or(Error::InvalidRecord)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    struct Scratch {
        data: Vec<[u8; SECTOR]>,
        fail_write: Option<u32>,
    }

    impl SectorDevice for Scratch {
        fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
            let Some(value) = self.data.get(lba as usize) else { return false };
            *out = *value;
            true
        }

        fn write_sector(&mut self, lba: u32, data: &[u8; SECTOR]) -> bool {
            if self.fail_write == Some(lba) {
                return false;
            }
            let Some(value) = self.data.get_mut(lba as usize) else { return false };
            *value = *data;
            true
        }
    }

    /// Prepare an isolated on-disk fixture with enough space for replacement.
    fn volume() -> (Scratch, OrbitaDiskFs) {
        let mut disk = Scratch { data: vec![[0; SECTOR]; 1024], fail_write: None };
        OrbitaDiskFs::format(&mut disk, 1024).unwrap();
        let fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        (disk, fs)
    }

    #[test]
    fn cooperative_install_preserves_old_image_until_commit_and_survives_remount() {
        let (mut disk, mut fs) = volume();
        let name = PackageName::parse("demo").unwrap();
        let new = vec![3; BLOCK_PAYLOAD * 4 + 19];
        let old = vec![7; BLOCK_PAYLOAD * 2];
        let mut store = ManualPackageStore::new(&mut fs, &mut disk);
        store.save(name, &old).unwrap();
        store.begin_install(name, new.clone()).unwrap();
        assert_eq!(store.begin_install(name, vec![2]), Err(Error::Busy));
        assert_eq!(store.remove(name), Err(Error::Busy));
        for i in 1..7 {
            assert_eq!(store.poll_install(1), Ok(Progress::Writing(((i * 100) / 7) as u8)));
            assert_eq!(store.load(name), Ok(Some(old.clone())));
        }
        assert_eq!(store.poll_install(1), Ok(Progress::Installed));
        let mut fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert_eq!(ManualPackageStore::new(&mut fs, &mut disk).load(name), Ok(Some(new)));
    }

    #[test]
    fn failed_parent_publication_retries_the_directory_before_committing_children() {
        let (mut disk, mut fs) = volume();
        let key = PackageName::parse("first").unwrap();
        disk.fail_write = Some(fs.inode_table_sector);
        let mut store = ManualPackageStore::new(&mut fs, &mut disk);
        assert_eq!(store.begin_install(key, vec![1]), Err(Error::Storage));
        assert!(!store.fs.is_dir("/var"));
        assert!(store.fs.pending_install.is_none());
        store.device.fail_write = None;
        store.begin_install(key, vec![2]).unwrap();
        assert_eq!(store.poll_install(1), Ok(Progress::Installed));
        let mut cold = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert_eq!(ManualPackageStore::new(&mut cold, &mut disk).load(key), Ok(Some(vec![2])));
    }

    #[test]
    fn generic_mutations_cannot_replace_a_partly_validated_chain() {
        let (mut disk, mut fs) = volume();
        let key = PackageName::parse("demo").unwrap();
        let alias = "var//lib/orbita/pkg/manual//demo.orbexec/";
        let other = format!("{DIRECTORY}/other.orbexec");
        let old = vec![1; BLOCK_PAYLOAD * 3];
        let new = vec![2; BLOCK_PAYLOAD * 2];
        let mut store = ManualPackageStore::new(&mut fs, &mut disk);
        store.save(key, &old).unwrap();
        store.begin_install(key, new.clone()).unwrap();
        assert_eq!(store.poll_install(1), Ok(Progress::Writing(20)));
        assert!(!store.fs.delete_file(store.device, alias));
        assert!(!store.fs.write_file(store.device, alias, b"foreign"));
        let truncated = format!("{DIRECTORY}/demo.orbexec\0suffix");
        assert!(!store.fs.write_file(store.device, &truncated, b"alias"));
        assert!(!store.fs.create_dir(store.device, &truncated));
        assert!(store.fs.write_file(store.device, &other, b"sibling"));
        assert_eq!(store.poll_install(3), Ok(Progress::Writing(80)));
        assert!(!store.fs.delete_file(store.device, &key.path()));
        assert!(store.fs.write_file(store.device, "/demo.orbexec", b"unrelated"));
        assert_eq!(store.load(key), Ok(Some(old)));
        assert_eq!(store.poll_install(1), Ok(Progress::Installed));
        let mut cold = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert_eq!(ManualPackageStore::new(&mut cold, &mut disk).load(key), Ok(Some(new)));
        assert_eq!(cold.read_file(&mut disk, &other).unwrap(), b"sibling");
        assert_eq!(cold.read_file(&mut disk, "/demo.orbexec").unwrap(), b"unrelated");
        assert!(cold.write_file(&mut disk, alias, b"after commit"));
    }

    #[test]
    fn unpublished_entry_and_parent_are_reserved_until_cancellation() {
        let (mut disk, mut fs) = volume();
        let key = PackageName::parse("abcdefghijklmnopqrstuvwxyz0123456789012345678901").unwrap();
        let path = key.path();
        let mut store = ManualPackageStore::new(&mut fs, &mut disk);
        store.begin_install(key, vec![1; 1000]).unwrap();
        assert_eq!(store.poll_install(1), Ok(Progress::Writing(50)));
        assert!(!store.fs.delete_file(store.device, DIRECTORY));
        assert!(!store.fs.write_file(store.device, &path, b"collision"));
        assert!(!store.fs.create_dir(store.device, &path));
        assert!(!store.fs.create_dir(store.device, &format!("{path}suffix/subdir")));
        assert!(!store.fs.write_file(store.device, &format!("{path}/entry"), b"child"));
        assert!(store.cancel_install());
        assert!(store.fs.delete_file(store.device, DIRECTORY));
        assert!(store.fs.write_file(store.device, &path, b"after cancel"));
    }

    #[test]
    fn unknown_inode_kinds_cannot_supply_an_old_chain() {
        let (mut disk, mut fs) = volume();
        let key = PackageName::parse("other").unwrap();
        let mut store = ManualPackageStore::new(&mut fs, &mut disk);
        store.save(key, b"old").unwrap();
        let slot = store.fs.resolve_index(&key.path()).unwrap();
        store.fs.inodes[slot].kind = 2;
        assert_eq!(store.begin_install(key, vec![3]), Err(Error::InvalidRecord));
        assert!(store.fs.pending_install.is_none());
    }

    #[test]
    fn cancel_after_interleaved_file_write_reclaims_only_reservations() {
        let (mut disk, mut fs) = volume();
        let name = PackageName::parse("cancel").unwrap();
        let mut store = ManualPackageStore::new(&mut fs, &mut disk);
        store.begin_install(name, vec![0xaa; 3000]).unwrap();
        let before = store.fs.free_bytes();
        assert!(matches!(store.poll_install(2), Ok(Progress::Writing(_))));
        assert!(store.fs.write_file(store.device, "/note", b"abc"));
        assert!(store.cancel_install());
        let mut fs = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert_eq!(fs.free_bytes(), before - SECTOR as u64);
        assert_eq!(fs.read_file(&mut disk, "/note").unwrap(), b"abc");
        assert_eq!(ManualPackageStore::new(&mut fs, &mut disk).load(name), Ok(None));
    }

    #[test]
    fn failed_cooperative_write_never_publishes_a_partial_package() {
        let (mut disk, mut fs) = volume();
        let name = PackageName::parse("broken").unwrap();
        let mut store = ManualPackageStore::new(&mut fs, &mut disk);
        store.save(name, b"old").unwrap();
        let before = store.fs.free_bytes();
        store.begin_install(name, vec![1; 2048]).unwrap();
        assert_eq!(store.poll_install(2), Ok(Progress::Writing(33)));
        store.device.fail_write = Some(store.fs.pending_install.as_ref().unwrap().chain[1]);
        assert_eq!(store.poll_install(1), Err(Error::Storage));
        assert_eq!(store.fs.free_bytes(), before);
        assert_eq!(store.load(name).unwrap().unwrap(), b"old");
    }

    #[test]
    fn exact_manual_image_reopens_without_touching_temp_delivery() {
        let (mut disk, mut fs) = volume();
        let name = PackageName::parse("proof-app").unwrap();
        assert!(fs.write_file(&mut disk, "/pkg/proof-app.orbpkg", b"delivery"));
        assert!(fs.write_file(&mut disk, "/apps/proof-app.orbexec", b"transient"));
        let bytes = vec![0xa5; 2 * BLOCK_PAYLOAD + 7];
        let mut store = ManualPackageStore::new(&mut fs, &mut disk);
        assert_eq!(store.load(name), Ok(None));
        store.save(name, &bytes).unwrap();
        let mut fresh = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert_eq!(ManualPackageStore::new(&mut fresh, &mut disk).load(name), Ok(Some(bytes)));
        assert_eq!(fresh.read_file(&mut disk, "/pkg/proof-app.orbpkg").unwrap(), b"delivery");
        assert_eq!(fresh.read_file(&mut disk, "/apps/proof-app.orbexec").unwrap(), b"transient");
    }

    #[test]
    fn failed_full_disk_replacement_retains_the_old_exact_image() {
        let (mut disk, mut fs) = volume();
        let key = PackageName::parse("editor").unwrap();
        ManualPackageStore::new(&mut fs, &mut disk).save(key, &[0, 255, 7]).unwrap();
        let fill = vec![4; fs.free_blocks_count() as usize * BLOCK_PAYLOAD];
        assert!(fs.write_file(&mut disk, "/fill", &fill));
        assert_eq!(ManualPackageStore::new(&mut fs, &mut disk).save(key, &[1; 513]), Err(Error::Storage));
        let mut remounted = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert_eq!(ManualPackageStore::new(&mut remounted, &mut disk).load(key), Ok(Some(vec![0, 255, 7])));
    }

    #[test]
    fn validation_distinguishes_a_missing_key_and_wrong_file_kind() {
        let (mut disk, mut fs) = volume();
        let key = PackageName::parse("settings").unwrap();
        assert!(PackageName::parse(&"a".repeat(48)).is_some());
        assert!(PackageName::parse(&"a".repeat(49)).is_none());
        assert!(PackageName::parse("Ё").is_none());
        assert!(PackageName::parse("_tools").is_none());
        assert_eq!(ManualPackageStore::new(&mut fs, &mut disk).save(key, b""), Err(Error::InvalidLength));
        assert!(fs.list_dir(DIRECTORY).is_none());
        assert!(fs.create_dir(&mut disk, &key.path()));
        assert_eq!(ManualPackageStore::new(&mut fs, &mut disk).load(key), Err(Error::InvalidRecord));
    }

    #[test]
    fn scoped_removal_releases_blocks_and_stays_removed_on_cold_mount() {
        let (mut disk, mut fs) = volume();
        let name = PackageName::parse("test-app").unwrap();
        assert!(fs.write_file(&mut disk, "/apps/test-app.orbexec", b"transient"));
        assert!(fs.write_file(&mut disk, "/pkg/test-app.orbpkg", b"delivery"));
        let mut store = ManualPackageStore::new(&mut fs, &mut disk);
        assert_eq!(store.remove(name), Ok(Removal::Absent));
        store.save(name, &[0xfe; BLOCK_PAYLOAD+19]).unwrap();
        assert_eq!(store.names(), ["test-app"]);
        let used = fs.free_blocks_count();
        let mut first = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert_eq!(ManualPackageStore::new(&mut first, &mut disk).remove(name), Ok(Removal::Removed));
        let mut second = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert_eq!(second.free_blocks_count(), used + 2);
        let mut store = ManualPackageStore::new(&mut second, &mut disk);
        assert_eq!(store.load(name), Ok(None));
        assert!(store.names().is_empty());
        assert_eq!(store.remove(name), Ok(Removal::Absent));
        assert_eq!(second.read_file(&mut disk, "/apps/test-app.orbexec").unwrap(), b"transient");
        assert_eq!(second.read_file(&mut disk, "/pkg/test-app.orbpkg").unwrap(), b"delivery");
    }

    #[test]
    fn failed_inode_write_retains_old_package_and_each_data_sector() {
        let (mut disk, mut fs) = volume();
        let key = PackageName::parse("settings").unwrap();
        ManualPackageStore::new(&mut fs, &mut disk).save(key, b"previous").unwrap();
        let inode = fs.resolve_index(&key.path()).unwrap();
        let available = fs.free_blocks_count();
        disk.fail_write = Some(fs.inode_table_sector + (inode / super::super::INODES_PER_SECTOR) as u32);
        let mut store = ManualPackageStore::new(&mut fs, &mut disk);
        assert_eq!(store.remove(key), Err(Error::Storage));
        assert_eq!(store.load(key), Ok(Some(b"previous".to_vec())));
        assert_eq!(fs.free_blocks_count(), available);
        disk.fail_write = None;
        let mut cold = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert_eq!(ManualPackageStore::new(&mut cold, &mut disk).load(key), Ok(Some(b"previous".to_vec())));
        assert_eq!(cold.free_blocks_count(), available);
    }

    #[test]
    fn failed_reclaim_is_reported_without_republishing_or_reusing_the_package() {
        let (mut disk, mut fs) = volume();
        let key = PackageName::parse("calculator").unwrap();
        ManualPackageStore::new(&mut fs, &mut disk).save(key, &[33; 513]).unwrap();
        let available = fs.free_blocks_count();
        disk.fail_write = Some(fs.bitmap_sector);
        let mut store = ManualPackageStore::new(&mut fs, &mut disk);
        assert_eq!(store.remove(key), Ok(Removal::RemovedReclaimDeferred));
        assert_eq!(store.load(key), Ok(None));
        assert_eq!(fs.free_blocks_count(), available);
        disk.fail_write = None;
        let mut cold = OrbitaDiskFs::mount(&mut disk).unwrap();
        assert_eq!(ManualPackageStore::new(&mut cold, &mut disk).load(key), Ok(None));
        assert_eq!(cold.free_blocks_count(), available);
    }

}
