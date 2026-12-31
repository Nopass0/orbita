//! One version-pinned private library. Only the selected owner can obtain
//! this pair. Neither a sibling directory nor a basename alone grants access.
use super::{
    Arc, CATALOG, FatDirEntry, FatVolume, FileSource, FsError, InodePermissions, MemoryVolume,
    Mount, String, disk_source, finish_install,
};
pub(super) use orbita_compat::native::image::source::origin::OWNER_PATH as APP;
use orbita_compat::native::image::source::origin::{
    LIBRARY, LIBRARY_BYTES, LIBRARY_PATH as FILE, OWNER_BYTES, Pair,
};
use orbita_fs::{AccessRequest, InodeId};

const FOLDER: &str = "/programs/Discord.tools";
const USB: &str = "/programs/Discord.tools/libffmpeg.so";
const ROOT: &str = "/programs/.Discord.tools";
const OWNER_PAGES: &[u8; OWNER_BYTES.div_ceil(4096) * 32] =
    include_bytes!(concat!(env!("OUT_DIR"), "/origin-owner-pages"));
const LIBRARY_PAGES: &[u8; LIBRARY_BYTES.div_ceil(4096) * 32] =
    include_bytes!(concat!(env!("OUT_DIR"), "/origin-library-pages"));

pub(super) struct Registered {
    pub(super) pair: Pair,
    folder: InodeId,
    inode: InodeId,
}

fn select(
    folder: &FatDirEntry,
    files: &[FatDirEntry],
    programs: &[(String, FatDirEntry)],
) -> Result<FatDirEntry, FsError> {
    let [file] = files else {
        return Err(FsError::Corrupted);
    };
    if !folder.is_dir
        || folder.name != "Discord.tools"
        || folder.size != 0
        || folder.first_cluster < 2
        || file.first_cluster < 2
        || file.is_dir
        || file.name != LIBRARY
        || file.size as usize != LIBRARY_BYTES
        || !programs
            .iter()
            .any(|(path, f)| path == APP && f.size as usize == OWNER_BYTES)
        || file.first_cluster == folder.first_cluster
        || programs.iter().any(|(name, f)| {
            name.eq_ignore_ascii_case(FOLDER)
                || [folder.first_cluster, file.first_cluster].contains(&f.first_cluster)
        })
    {
        return Err(FsError::Corrupted);
    }
    Ok(file.clone())
}

pub(super) fn discover(
    fat: &mut FatVolume<'_>,
    folder: Option<FatDirEntry>,
    programs: &[(String, FatDirEntry)],
) -> Result<Option<FatDirEntry>, FsError> {
    let Some(folder) = folder else {
        if programs.iter().any(|(name, _)| name == APP) {
            return Err(FsError::Corrupted);
        }
        return Ok(None);
    };
    let files = fat.list_dir(FOLDER).map_err(|_| FsError::Corrupted)?;
    select(&folder, &files, programs).map(Some)
}

pub(super) fn register(
    fs: &mut MemoryVolume,
    mount: &Mount,
    main: Arc<dyn FileSource>,
    entry: &FatDirEntry,
) -> Result<Registered, FsError> {
    if !matches!(fs.stat_path_nofollow(ROOT), Err(FsError::NotFound)) {
        return Err(FsError::AlreadyExists);
    }
    let source = Arc::new(mount.deferred(USB, entry)?);
    fs.create_dir_all(ROOT)?;
    let mut installed = false;
    let result = (|| {
        fs.set_owner_path(ROOT, 0, 0)?;
        fs.set_permissions_path(ROOT, InodePermissions(0o555))?;
        let folder = fs.stat_path_nofollow(ROOT)?.inode;
        let pair = Pair::install(fs, main, OWNER_PAGES, source, LIBRARY_PAGES)?;
        installed = true;
        finish_install(fs, FILE, 0o444)?;
        finish_install(fs, APP, 0o555)?;
        let inode = fs.metadata_literal_file(FILE)?.inode;
        Ok(Registered {
            pair,
            folder,
            inode,
        })
    })();
    if result.is_err() {
        if installed {
            let _ = fs.remove_path(APP);
        }
        remove(fs);
    }
    result
}

fn remove(fs: &mut MemoryVolume) {
    let _ = fs.remove_path(FILE);
    let _ = fs.remove_path(ROOT);
}

impl Registered {
    pub(super) fn rollback(self, fs: &mut MemoryVolume) {
        remove(fs);
    }

    fn check(
        &self,
        fs: &MemoryVolume,
        uid: u32,
        main: &Arc<dyn FileSource>,
    ) -> Result<(), FsError> {
        let folder = fs.stat_path_nofollow(ROOT)?;
        let file = fs.metadata_literal_file(FILE)?;
        let caps = fs.capability_sets_path(FILE)?;
        if !folder.is_directory()
            || folder.inode != self.folder
            || folder.uid != 0
            || folder.gid != 0
            || folder.permissions.0 != 0o555
            || file.inode != self.inode
            || file.uid != 0
            || file.gid != 0
            || file.permissions.0 != 0o444
            || file.size_bytes != LIBRARY_BYTES as u64
            || caps.permitted != 0
            || caps.inheritable != 0
            || caps.effective
            || !self.pair.available()
            || !Arc::ptr_eq(self.pair.owner(), main)
            || !Arc::ptr_eq(self.pair.library(), &fs.file_source(FILE)?)
            || !Arc::ptr_eq(main, &disk_source(fs, APP)?)
        {
            return Err(FsError::PermissionDenied);
        }
        fs.check_access_path(FILE, uid, uid, AccessRequest::READ)
    }
}

pub(crate) fn program_origin(
    fs: &MemoryVolume,
    uid: u32,
    path: &str,
    main: &Arc<dyn FileSource>,
) -> Result<Option<&'static Pair>, FsError> {
    if path != APP {
        return Ok(None);
    }
    let registered = CATALOG
        .get()
        .and_then(|c| c.origin.as_ref())
        .ok_or(FsError::PermissionDenied)?;
    registered.check(fs, uid, main)?;
    Ok(Some(&registered.pair))
}

#[test]
fn one_exact_private_dependency_and_no_shared_cluster() {
    let folder = FatDirEntry {
        name: "Discord.tools".into(),
        is_dir: true,
        first_cluster: 2,
        size: 0,
    };
    let library = FatDirEntry {
        name: LIBRARY.into(),
        is_dir: false,
        first_cluster: 3,
        size: LIBRARY_BYTES as u32,
    };
    let mut programs = [(
        String::from(APP),
        FatDirEntry {
            name: "Discord".into(),
            is_dir: false,
            first_cluster: 4,
            size: OWNER_BYTES as u32,
        },
    )];
    let single = core::slice::from_ref(&library);
    assert!(select(&folder, single, &programs).is_ok());
    assert!(select(&folder, &[], &programs).is_err());
    assert!(select(&folder, &[library.clone(), library.clone()], &programs).is_err());
    for other in [
        FatDirEntry {
            name: "Libffmpeg.so".into(),
            ..library.clone()
        },
        FatDirEntry {
            size: library.size - 1,
            ..library.clone()
        },
        FatDirEntry {
            first_cluster: folder.first_cluster,
            ..library.clone()
        },
        FatDirEntry {
            first_cluster: 4,
            ..library.clone()
        },
        FatDirEntry {
            is_dir: true,
            ..library.clone()
        },
    ] {
        assert!(select(&folder, &[other], &programs).is_err());
    }
    programs[0].1.size -= 1;
    assert!(select(&folder, single, &programs).is_err());
    programs[0].1.size += 1;
    programs[0].0 = "/programs/discord".into();
    assert!(select(&folder, single, &programs).is_err());
}
