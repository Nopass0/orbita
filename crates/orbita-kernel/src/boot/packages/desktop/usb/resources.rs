//! One optional, immutable data directory per selected boot program.
//! The frozen FAT descriptors retain their exact names. No data is read
//! during registration or when another command is launched.
use super::{Arc, CATALOG, FatDirEntry, FatVolume, FileSource, FsError, InodePermissions,
    MemoryVolume, Mount, String, Vec, Weak, disk_source, install};
use alloc::format;

pub(super) struct Item {
    program: String,
    name: String,
    entry: FatDirEntry,
}

struct Bound {
    program: String,
    name: String,
    path: String,
    checked: Weak<dyn FileSource>,
}

#[derive(Default)]
pub(super) struct Registered {
    dirs: Vec<String>,
    files: Vec<Bound>,
}

fn component(name: &str) -> bool {
    (1..=96).contains(&name.len()) && !name.starts_with(['-', '.']) && !name.ends_with('.')
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || b"_+.-".contains(&c))
}

fn listing(
    fat: &mut FatVolume<'_>, path: &str, owner: &str, nested: bool,
) -> Result<Vec<FatDirEntry>, FsError> {
    let entries = fat.list_dir(path).map_err(|_| FsError::Corrupted)?;
    if entries.is_empty() || entries.len() > 32 {
        return Err(FsError::Corrupted);
    }
    for (i, item) in entries.iter().enumerate() {
        if !component(&item.name) || (!nested && item.name.eq_ignore_ascii_case(owner))
            || (item.is_dir && (nested || item.size != 0))
            || entries[..i].iter().any(|old| old.name.eq_ignore_ascii_case(&item.name))
        {
            return Err(FsError::Corrupted);
        }
    }
    Ok(entries)
}

fn allowed_file(owner: &str, name: &str, leaf: &str, len: usize) -> bool {
    #[cfg(feature = "desktop-usb-origin")]
    {
        use orbita_compat::native::image::source::origin::{ARCHIVE, ARCHIVE_BYTES, OWNER};
        if owner == OWNER && name == ARCHIVE && leaf == "app.asar" && len == ARCHIVE_BYTES {
            return true;
        }
    }
    #[cfg(not(feature = "desktop-usb-origin"))]
    let _ = (owner, name, len);
    leaf.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(ext.to_ascii_lowercase().as_str(), "conf" | "ini" | "json" | "txt"
            | "pak" | "dat" | "bin" | "png" | "jpg" | "jpeg" | "webp" | "ico" | "ttf" | "otf")
    })
}

#[cfg(feature = "desktop-usb-origin")]
#[test]
fn the_only_archive_candidate_is_the_exact_original_sibling() {
    use orbita_compat::native::image::source::origin::{ARCHIVE, ARCHIVE_BYTES, OWNER};
    assert!(allowed_file(OWNER, ARCHIVE, "app.asar", ARCHIVE_BYTES));
    assert!(allowed_file("other", "fonts/main.ttf", "main.ttf", 500));
    for (owner, name, size) in [
        ("discord", ARCHIVE, ARCHIVE_BYTES), (OWNER, "app.asar", ARCHIVE_BYTES),
        (OWNER, "resources/App.asar", ARCHIVE_BYTES), (OWNER, ARCHIVE, ARCHIVE_BYTES - 1),
        (OWNER, "resources/other.asar", ARCHIVE_BYTES),
    ] {
        assert!(!allowed_file(owner, name, name.rsplit('/').next().unwrap(), size));
    }
}

pub(super) fn discover(
    fat: &mut FatVolume<'_>, dirs: Vec<FatDirEntry>, programs: &[(String, FatDirEntry)],
) -> Result<Vec<Item>, FsError> {
    let mut found = Vec::<Item>::new();
    for folder in dirs {
        let owner = folder.name.strip_suffix(".files").ok_or(FsError::Corrupted)?;
        let program = format!("/programs/{owner}");
        let root = format!("/programs/{}", folder.name);
        if folder.size != 0 || !programs.iter().any(|(path, _)| path == &program)
            || programs.iter().any(|(path, _)| path.eq_ignore_ascii_case(&root))
            || found.iter().any(|item| item.program == program)
        {
            return Err(FsError::Corrupted);
        }
        let mut total = 0usize;
        let start = found.len();
        let mut push = |name: String, entry: FatDirEntry| -> Result<(), FsError> {
            let len = entry.size as usize;
            total = total.checked_add(len).ok_or(FsError::Corrupted)?;
            if found.len() == 128 || found.len() - start == 32 || total > 96 << 20
                || !(1..=32 << 20).contains(&len)
                || !allowed_file(owner, &name, &entry.name, len)
            {
                return Err(FsError::Corrupted);
            }
            found.try_reserve(1).map_err(|_| FsError::NoSpace)?;
            found.push(Item { program: program.clone(), name, entry });
            Ok(())
        };
        for file in listing(fat, &root, owner, false)? {
            if file.is_dir {
                let parent = format!("{root}/{}", file.name);
                for child in listing(fat, &parent, owner, true)? {
                    push(format!("{}/{}", file.name, child.name), child)?;
                }
            } else {
                push(file.name.clone(), file)?;
            }
        }
    }
    Ok(found)
}

impl Registered {
    fn mkdir(&mut self, fs: &mut MemoryVolume, path: String) -> Result<(), FsError> {
        if self.dirs.contains(&path) { return Ok(()); }
        if !matches!(fs.stat_path_nofollow(&path), Err(FsError::NotFound)) {
            return Err(FsError::AlreadyExists);
        }
        self.dirs.try_reserve(1).map_err(|_| FsError::NoSpace)?;
        fs.create_dir_all(&path)?;
        self.dirs.push(path);
        let path = self.dirs.last().ok_or(FsError::Corrupted)?;
        fs.set_owner_path(path, 0, 0)?;
        fs.set_permissions_path(path, InodePermissions(0o555))
    }

    pub(super) fn install(
        &mut self, fs: &mut MemoryVolume, mount: &Mount, items: Vec<Item>,
    ) -> Result<(), FsError> {
        self.files.try_reserve_exact(items.len()).map_err(|_| FsError::NoSpace)?;
        // A single data handle already retains its checked file map.
        #[cfg(feature = "desktop-usb-resource-table")]
        let reuse_links = items.len() > 1;
        for Item { program, name, entry } in items {
            // Only the original program belongs in the Explorer listing.
            // Keep the literal FAT spelling for chain verification. The
            // OrbitaFS name is hidden and FatReadFile::load refuses copies.
            let owner = program.strip_prefix("/programs/").ok_or(FsError::InvalidPath)?;
            let root = format!("/programs/.{owner}.files");
            self.mkdir(fs, root.clone())?;
            if let Some((dir, _)) = name.split_once('/') {
                self.mkdir(fs, format!("{root}/{dir}"))?;
            }
            let path = format!("{root}/{name}");
            let origin = format!("{program}.files/{name}");
            #[cfg(feature = "desktop-usb-resource-table")]
            let file = Arc::new(if reuse_links {
                mount.deferred_data(&origin, &entry)?
            } else {
                mount.deferred(&origin, &entry)?
            });
            #[cfg(not(feature = "desktop-usb-resource-table"))]
            let file = Arc::new(mount.deferred(&origin, &entry)?);
            let checked = install(fs, &path, entry.size as usize, 0o444, file)?;
            self.files.push(Bound { program, name, path, checked });
        }
        Ok(())
    }

    pub(super) fn rollback(self, fs: &mut MemoryVolume) {
        for file in self.files {
            let _ = fs.remove_path(&file.path);
        }
        for dir in self.dirs.into_iter().rev() {
            let _ = fs.remove_path(&dir);
        }
    }
}

/// Never enumerate an untrusted directory on dispatch. Return only the
/// handles registered at boot for this exact, still-admitted program.
pub(crate) fn program_data(
    fs: &MemoryVolume, program: &str,
) -> Result<Vec<(String, Arc<dyn FileSource>)>, FsError> {
    let catalog = CATALOG.get().ok_or(FsError::Unsupported)?;
    let mut data = Vec::new();
    for item in catalog.data.files.iter().filter(|item| item.program == program) {
        if data.is_empty() {
            disk_source(fs, program)?;
        }
        let source = fs.file_source(&item.path)?;
        if !item.checked.ptr_eq(&Arc::downgrade(&source)) || source.range_failed() {
            return Err(FsError::PermissionDenied);
        }
        data.try_reserve(1).map_err(|_| FsError::NoSpace)?;
        data.push((item.name.clone(), source));
    }
    Ok(data)
}

#[test]
fn hidden_directory_registration_keeps_unrelated_names_and_rolls_back_only_its_own_nodes() {
    use orbita_fs::{BlockSize, FsCapabilities, VolumeId};

    let mut fs = MemoryVolume::new(
        VolumeId(8), BlockSize(512), 4096,
        FsCapabilities { block_size: BlockSize(512), features: &[] },
    );
    fs.create_dir_all("/programs").unwrap();
    fs.create_file_path("/programs/reader", b"program").unwrap();
    fs.create_dir_all("/programs/.other.files").unwrap();
    fs.create_symlink_path("/programs/.linked.files", "/programs/.other.files").unwrap();
    let mut registered = Registered::default();
    registered.mkdir(&mut fs, "/programs/.reader.files".into()).unwrap();
    registered.mkdir(&mut fs, "/programs/.reader.files/locales".into()).unwrap();
    registered.mkdir(&mut fs, "/programs/.reader.files/locales".into()).unwrap();
    assert_eq!(registered.dirs.len(), 2);
    for path in &registered.dirs {
        let info = fs.stat_path_nofollow(path).unwrap();
        assert!(info.is_directory());
        assert_eq!((info.uid, info.gid, info.permissions.0), (0, 0, 0o555));
    }
    let visible = fs.list_path("/programs").unwrap().entries.into_iter()
        .filter(|item| !item.name.starts_with('.')).map(|item| item.name).collect::<Vec<_>>();
    assert_eq!(visible, ["reader"]);
    for name in ["other", "linked"] {
        let path = format!("/programs/.{name}.files");
        assert_eq!(registered.mkdir(&mut fs, path), Err(FsError::AlreadyExists));
    }
    registered.rollback(&mut fs);
    assert!(fs.stat_path_nofollow("/programs/.reader.files").is_err());
    assert!(fs.stat_path_nofollow("/programs/.other.files").unwrap().is_directory());
    assert!(fs.stat_path_nofollow("/programs/.linked.files").is_ok());
    assert_eq!(fs.read_file_path("/programs/reader").unwrap(), b"program");
}

#[test]
fn literal_resource_component_is_not_a_path_or_an_alias() {
    for name in ["launcher.conf", "locales", "en-US.pak", "data_4+5.bin"] {
        assert!(component(name));
    }
    for name in ["", ".", "..", ".private", "-x", "x.", "a/b", "a\\b", "/x", "x:y", "x "] {
        assert!(!component(name));
    }
    assert!(component(&"x".repeat(96)));
    assert!(!component(&"x".repeat(97)));
}
