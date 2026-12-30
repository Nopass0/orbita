//! The optional widget is a private, read-only library. Its original bytes
//! are authenticated on first use in the browser family, never at boot.
use super::{
    AccessRequest, Arc, FatDirEntry, FsError, InodeId, MemoryVolume, Mount, Program, String, Vec,
    format, install, root,
};
use orbita_fs::FileSource;

const MODULE: &str = "yandex-widget.so";
const BYTES: usize = 9_585_568;

pub(super) struct Library {
    file: Program,
    inode: InodeId,
}

pub(super) fn take(
    entries: &mut Vec<FatDirEntry>,
    folder: u32,
    programs: &[(String, FatDirEntry)],
) -> Result<FatDirEntry, FsError> {
    if entries.len() != 2 {
        return Err(FsError::Corrupted);
    }
    let idx = entries
        .iter()
        .position(|e| e.name == MODULE)
        .ok_or(FsError::Corrupted)?;
    let item = entries.swap_remove(idx);
    if item.is_dir
        || item.size as usize != BYTES
        || item.first_cluster < 2
        || item.first_cluster == folder
        || item.first_cluster == entries[0].first_cluster
        || programs
            .iter()
            .any(|(_, f)| f.first_cluster == item.first_cluster)
    {
        return Err(FsError::Corrupted);
    }
    Ok(item)
}

impl Library {
    pub(super) fn register(
        fs: &mut MemoryVolume,
        mount: &Mount,
        entry: &FatDirEntry,
    ) -> Result<Self, FsError> {
        let path = format!("{}/{MODULE}", root());
        let name = format!("/programs/{}.tools/{MODULE}", super::OWNER);
        let source = Arc::new(mount.deferred(&name, entry)?);
        let file = Arc::downgrade(&source);
        let checked = install(fs, &path, BYTES, 0o444, source)?;
        let inode = match fs.metadata_literal_file(&path) {
            Ok(meta) => meta.inode,
            Err(error) => {
                let _ = fs.remove_path(&path);
                return Err(error);
            }
        };
        Ok(Self {
            file: Program {
                path,
                checked,
                file,
            },
            inode,
        })
    }

    pub(super) fn rollback(self, fs: &mut MemoryVolume) {
        let _ = fs.remove_path(&self.file.path);
    }

    pub(super) fn check(&self, fs: &MemoryVolume, uid: u32) -> Result<(), FsError> {
        let path = &self.file.path;
        let meta = fs.metadata_literal_file(path)?;
        let source = fs.file_source(path)?;
        if meta.inode != self.inode
            || meta.uid != 0
            || meta.gid != 0
            || meta.permissions.0 != 0o444
            || meta.size_bytes != BYTES as u64
            || source.range_len() != Some(BYTES)
            || !self.file.checked.ptr_eq(&Arc::downgrade(&source))
            || source.range_failed()
            || self
                .file
                .file
                .upgrade()
                .is_none_or(|file| file.range_failed())
        {
            return Err(FsError::PermissionDenied);
        }
        fs.check_access_path(path, uid, uid, AccessRequest::READ)
    }
}

#[test]
fn widget_selection_checks_owner_and_handler_clusters_in_either_order() {
    let widget = FatDirEntry {
        name: MODULE.into(),
        size: BYTES as u32,
        first_cluster: 5,
        is_dir: false,
    };
    let handler = FatDirEntry {
        name: super::NAME.into(),
        first_cluster: 3,
        ..widget.clone()
    };
    let programs = [(
        String::new(),
        FatDirEntry {
            first_cluster: 4,
            ..handler.clone()
        },
    )];
    for mut entries in [
        Vec::from([handler.clone(), widget.clone()]),
        Vec::from([widget.clone(), handler.clone()]),
    ] {
        assert_eq!(take(&mut entries, 2, &programs).unwrap().first_cluster, 5);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, super::NAME);
    }
    for first_cluster in 0..5 {
        let mut entries = Vec::from([
            handler.clone(),
            FatDirEntry {
                first_cluster,
                ..widget.clone()
            },
        ]);
        assert!(take(&mut entries, 2, &programs).is_err());
    }
    for bad in [
        FatDirEntry {
            size: 1,
            ..widget.clone()
        },
        FatDirEntry {
            is_dir: true,
            ..widget.clone()
        },
        FatDirEntry {
            name: "Yandex-widget.so".into(),
            ..widget.clone()
        },
    ] {
        assert!(take(&mut Vec::from([handler.clone(), bad]), 2, &programs).is_err());
    }
    assert!(take(&mut Vec::from([handler.clone()]), 2, &programs).is_err());
    assert!(
        take(
            &mut Vec::from([handler, widget.clone(), widget]),
            2,
            &programs
        )
        .is_err()
    );
}
