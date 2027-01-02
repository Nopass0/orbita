//! Version-pinned private libraries. Only the selected owner can obtain
//! them. Neither a sibling directory nor a basename alone grants access.
use super::{
    Arc, CATALOG, FatDirEntry, FatVolume, FileSource, FsError, InodePermissions, MemoryVolume,
    Mount, String, disk_source, finish_install,
};
pub(super) use orbita_compat::native::image::source::origin::OWNER_PATH as APP;
#[cfg(feature = "desktop-usb-origin-addon")]
use orbita_compat::native::image::source::origin::{ADDON, ADDON_BYTES, ADDON_PATH};
use orbita_compat::native::image::source::origin::{
    LIBRARY, LIBRARY_BYTES, LIBRARY_PATH as FILE, OWNER_BYTES, Pair,
};
#[cfg(feature = "desktop-usb-origin-reporter")]
use orbita_compat::native::image::source::origin::reporter;
use orbita_fs::{AccessRequest, InodeId};

const FOLDER: &str = "/programs/Discord.tools";
const USB: &str = "/programs/Discord.tools/libffmpeg.so";
const ROOT: &str = "/programs/.Discord.tools";
const OWNER_PAGES: &[u8; OWNER_BYTES.div_ceil(4096) * 32] =
    include_bytes!(concat!(env!("OUT_DIR"), "/origin-owner-pages"));
const LIBRARY_PAGES: &[u8; LIBRARY_BYTES.div_ceil(4096) * 32] =
    include_bytes!(concat!(env!("OUT_DIR"), "/origin-library-pages"));

#[cfg(feature = "desktop-usb-origin-addon")]
const ADDON_USB: &str = "/programs/Discord.tools/updater.node";
#[cfg(feature = "desktop-usb-origin-addon")]
const ADDON_PAGES: &[u8; ADDON_BYTES.div_ceil(4096) * 32] =
    include_bytes!(concat!(env!("OUT_DIR"), "/origin-addon-pages"));

#[cfg(feature = "desktop-usb-origin-reporter")]
const REPORTER_USB: &str = "/programs/Discord.tools/chrome_crashpad_handler";
#[cfg(feature = "desktop-usb-origin-reporter")]
const REPORTER_PAGES: &[u8; reporter::BYTES.div_ceil(4096) * 32] =
    include_bytes!(concat!(env!("OUT_DIR"), "/origin-reporter-pages"));

pub(super) struct Selection {
    library: FatDirEntry,
    #[cfg(feature = "desktop-usb-origin-addon")]
    addon: FatDirEntry,
    #[cfg(feature = "desktop-usb-origin-reporter")]
    child: FatDirEntry,
}

pub(super) struct Registered {
    pub(super) pair: Pair,
    folder: InodeId,
    inode: InodeId,
    #[cfg(feature = "desktop-usb-origin-addon")]
    addon: InodeId,
    #[cfg(feature = "desktop-usb-origin-reporter")]
    child: InodeId,
}

fn select(
    folder: &FatDirEntry,
    files: &[FatDirEntry],
    programs: &[(String, FatDirEntry)],
) -> Result<Selection, FsError> {
    let count = 1 + usize::from(cfg!(feature = "desktop-usb-origin-addon"))
        + usize::from(cfg!(feature = "desktop-usb-origin-reporter"));
    if files.len() != count
        || !folder.is_dir
        || folder.name != "Discord.tools"
        || folder.size != 0
        || folder.first_cluster < 2
        || !programs
            .iter()
            .any(|(path, f)| path == APP && f.size as usize == OWNER_BYTES)
        || programs.iter().any(|(name, f)| {
            name.eq_ignore_ascii_case(FOLDER) || f.first_cluster == folder.first_cluster
        })
    {
        return Err(FsError::Corrupted);
    }
    let select = |name: &str, bytes: usize| {
        files
            .iter()
            .find(|f| {
                f.name == name
                    && !f.is_dir
                    && f.size as usize == bytes
                    && f.first_cluster >= 2
                    && f.first_cluster != folder.first_cluster
                    && !programs
                        .iter()
                        .any(|(_, item)| f.first_cluster == item.first_cluster)
            })
            .cloned()
            .ok_or(FsError::Corrupted)
    };
    let library = select(LIBRARY, LIBRARY_BYTES)?;
    #[cfg(feature = "desktop-usb-origin-addon")]
    let addon = select(ADDON, ADDON_BYTES)?;
    #[cfg(feature = "desktop-usb-origin-addon")]
    if addon.first_cluster == library.first_cluster {
        return Err(FsError::Corrupted);
    }
    #[cfg(feature = "desktop-usb-origin-reporter")]
    let child = select(reporter::NAME, reporter::BYTES)?;
    #[cfg(feature = "desktop-usb-origin-reporter")]
    if [library.first_cluster, addon.first_cluster].contains(&child.first_cluster) {
        return Err(FsError::Corrupted);
    }
    Ok(Selection {
        library,
        #[cfg(feature = "desktop-usb-origin-addon")]
        addon,
        #[cfg(feature = "desktop-usb-origin-reporter")]
        child,
    })
}

pub(super) fn discover(
    fat: &mut FatVolume<'_>,
    folder: Option<FatDirEntry>,
    programs: &[(String, FatDirEntry)],
) -> Result<Option<Selection>, FsError> {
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
    entry: &Selection,
) -> Result<Registered, FsError> {
    if !matches!(fs.stat_path_nofollow(ROOT), Err(FsError::NotFound)) {
        return Err(FsError::AlreadyExists);
    }
    let source = Arc::new(mount.deferred(USB, &entry.library)?);
    #[cfg(feature = "desktop-usb-origin-addon")]
    let addon = Arc::new(mount.deferred(ADDON_USB, &entry.addon)?);
    #[cfg(feature = "desktop-usb-origin-reporter")]
    let child = Arc::new(mount.deferred(REPORTER_USB, &entry.child)?);
    fs.create_dir_all(ROOT)?;
    let mut installed = false;
    let result = (|| {
        fs.set_owner_path(ROOT, 0, 0)?;
        fs.set_permissions_path(ROOT, InodePermissions(0o555))?;
        let folder = fs.stat_path_nofollow(ROOT)?.inode;
        #[cfg(not(feature = "desktop-usb-origin-addon"))]
        let pair = Pair::install(fs, main, OWNER_PAGES, source, LIBRARY_PAGES)?;
        #[cfg(all(feature = "desktop-usb-origin-addon", not(feature = "desktop-usb-origin-reporter")))]
        let pair = Pair::install_with_addon(
            fs,
            main,
            OWNER_PAGES,
            source,
            LIBRARY_PAGES,
            addon,
            ADDON_PAGES,
        )?;
        #[cfg(feature = "desktop-usb-origin-reporter")]
        let pair = Pair::install_with_reporter(
            fs,
            (main, OWNER_PAGES),
            (source, LIBRARY_PAGES),
            (addon, ADDON_PAGES),
            (child, REPORTER_PAGES),
        )?;
        installed = true;
        #[cfg(feature = "desktop-usb-origin-reporter")]
        finish_install(fs, reporter::PATH, 0o555)?;
        #[cfg(feature = "desktop-usb-origin-addon")]
        finish_install(fs, ADDON_PATH, 0o444)?;
        finish_install(fs, FILE, 0o444)?;
        finish_install(fs, APP, 0o555)?;
        let inode = fs.metadata_literal_file(FILE)?.inode;
        Ok(Registered {
            pair,
            folder,
            inode,
            #[cfg(feature = "desktop-usb-origin-addon")]
            addon: fs.metadata_literal_file(ADDON_PATH)?.inode,
            #[cfg(feature = "desktop-usb-origin-reporter")]
            child: fs.metadata_literal_file(reporter::PATH)?.inode,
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
    #[cfg(feature = "desktop-usb-origin-reporter")]
    let _ = fs.remove_path(reporter::PATH);
    #[cfg(feature = "desktop-usb-origin-addon")]
    let _ = fs.remove_path(ADDON_PATH);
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
        let check_file =
            |path: &str, inode: InodeId, bytes: usize, source: &Arc<dyn FileSource>, execute: bool| {
                let file = fs.metadata_literal_file(path)?;
                let caps = fs.capability_sets_path(path)?;
                if file.inode != inode
                    || file.uid != 0
                    || file.gid != 0
                    || file.permissions.0 != if execute { 0o555 } else { 0o444 }
                    || file.size_bytes != bytes as u64
                    || caps.permitted != 0
                    || caps.inheritable != 0
                    || caps.effective
                    || !Arc::ptr_eq(source, &fs.file_source(path)?)
                {
                    return Err(FsError::PermissionDenied);
                }
                fs.check_access_path(path, uid, uid, AccessRequest { execute, ..AccessRequest::READ })
            };
        if !folder.is_directory()
            || folder.inode != self.folder
            || folder.uid != 0
            || folder.gid != 0
            || folder.permissions.0 != 0o555
            || !self.pair.available()
            || !Arc::ptr_eq(self.pair.owner(), main)
            || !Arc::ptr_eq(main, &disk_source(fs, APP)?)
        {
            return Err(FsError::PermissionDenied);
        }
        #[cfg(feature = "desktop-usb-origin-addon")]
        check_file(
            ADDON_PATH,
            self.addon,
            ADDON_BYTES,
            self.pair.addon().ok_or(FsError::PermissionDenied)?,
            false,
        )?;
        #[cfg(feature = "desktop-usb-origin-reporter")]
        check_file(
            reporter::PATH,
            self.child,
            reporter::BYTES,
            self.pair.reporter().ok_or(FsError::PermissionDenied)?,
            true,
        )?;
        check_file(FILE, self.inode, LIBRARY_BYTES, self.pair.library(), false)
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
fn exact_private_dependencies_and_no_shared_cluster() {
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
    #[cfg(feature = "desktop-usb-origin-addon")]
    let addon = FatDirEntry {
        name: ADDON.into(),
        is_dir: false,
        first_cluster: 5,
        size: ADDON_BYTES as u32,
    };
    #[cfg(feature = "desktop-usb-origin-reporter")]
    let child = FatDirEntry {
        name: reporter::NAME.into(),
        is_dir: false,
        first_cluster: 6,
        size: reporter::BYTES as u32,
    };
    let single = &[
        library.clone(),
        #[cfg(feature = "desktop-usb-origin-addon")]
        addon.clone(),
        #[cfg(feature = "desktop-usb-origin-reporter")]
        child.clone(),
    ];
    #[cfg(feature = "desktop-usb-origin-reporter")]
    {
        assert!(select(&folder, &single[..2], &programs).is_err());
        for cluster in [0, 1, 2, 3, 4, 5] {
            let mut invalid = single.clone();
            invalid[2].first_cluster = cluster;
            assert!(select(&folder, &invalid, &programs).is_err());
        }
        for bad in [
            FatDirEntry { name: "Chrome_crashpad_handler".into(), ..child.clone() },
            FatDirEntry { size: 1_724_304, ..child.clone() },
            FatDirEntry { is_dir: true, ..child.clone() },
            addon.clone(),
        ] {
            let mut invalid = single.clone();
            invalid[2] = bad;
            assert!(select(&folder, &invalid, &programs).is_err());
        }
    }
    #[cfg(feature = "desktop-usb-origin-addon")]
    {
        let mut reversed = single.clone();
        reversed.reverse();
        assert!(select(&folder, &reversed, &programs).is_ok());
        assert!(select(&folder, core::slice::from_ref(&library), &programs).is_err());
        assert!(select(&folder, core::slice::from_ref(&addon), &programs).is_err());
        for bad in [
            FatDirEntry {
                name: "Updater.node".into(),
                ..addon.clone()
            },
            FatDirEntry {
                size: addon.size - 1,
                ..addon.clone()
            },
            FatDirEntry {
                first_cluster: folder.first_cluster,
                ..addon.clone()
            },
            FatDirEntry {
                first_cluster: library.first_cluster,
                ..addon.clone()
            },
            FatDirEntry {
                first_cluster: 4,
                ..addon.clone()
            },
            FatDirEntry {
                is_dir: true,
                ..addon.clone()
            },
        ] {
            let mut invalid = single.clone();
            invalid[1] = bad;
            assert!(select(&folder, &invalid, &programs).is_err());
        }
        assert!(
            select(
                &folder,
                &[library.clone(), addon.clone(), addon.clone()],
                &programs
            )
            .is_err()
        );
    }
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
        let mut invalid = single.clone();
        invalid[0] = other;
        assert!(select(&folder, &invalid, &programs).is_err());
    }
    programs[0].1.size -= 1;
    assert!(select(&folder, single, &programs).is_err());
    programs[0].1.size += 1;
    programs[0].0 = "/programs/discord".into();
    assert!(select(&folder, single, &programs).is_err());
}
