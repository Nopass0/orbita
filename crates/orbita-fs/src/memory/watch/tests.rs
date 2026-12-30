use super::*;
use alloc::vec;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

const APP: &str = "/home/user/apps/base.apk";

fn volume() -> MemoryVolume {
    let block_size = BlockSize(512);
    let mut fs = MemoryVolume::new(
        VolumeId(1),
        block_size,
        128,
        FsCapabilities {
            block_size,
            features: &[],
        },
    );
    fs.create_dir_all("/home/user/apps").unwrap();
    fs
}

fn revoked(watch: &FileVersionWatch, view: &FileVersionView) {
    assert!(matches!(watch.open(), Err(FsError::InvalidHandle)));
    assert_eq!(
        view.with_bytes(|_| panic!("stale file")),
        Err::<(), _>(FsError::InvalidHandle)
    );
    assert!(view.pin.lock().is_none());
}

#[test]
fn exact_literal_version_only_and_no_extra_payload_owned_by_watches() {
    let mut fs = volume();
    let data = Arc::new(b"base".to_vec());
    fs.install_version(APP, data.clone()).unwrap();
    fs.create_symlink_path("/home/user/ref", "/home/user/apps")
        .unwrap();
    fs.create_symlink_path("/home/user/file", APP).unwrap();
    for path in [
        "/home/user/ref/base.apk",
        "/home/user/file",
        "home/user/apps/base.apk",
        "/home/user/apps/../apps/base.apk",
        "/home/user/apps//base.apk",
    ] {
        assert!(fs.watch_file_version(path, &data).is_err());
    }
    assert!(
        fs.watch_file_version(APP, &Arc::new((*data).clone()))
            .is_err()
    );
    let first = fs.watch_file_version(APP, &data).unwrap();
    let second = fs.watch_file_version(APP, &data).unwrap();
    assert_eq!(Arc::strong_count(&data), 2);
    let a = first.open().unwrap();
    let b = second.open().unwrap();
    assert!(Arc::ptr_eq(&a.pin, &b.pin));
    assert_eq!(Arc::strong_count(&data), 3);
    assert!(
        a.with_bytes(|slice| core::ptr::eq(slice, data.as_slice()))
            .unwrap()
    );
    drop((a, b));
    assert_eq!(Arc::strong_count(&data), 2);
    drop(fs);
    assert!(first.open().is_err());
    assert!(second.open().is_err());
    assert_eq!(Arc::strong_count(&data), 1);
}

#[test]
fn unlink_same_bytes_replacement_write_and_moves_revoke_without_rebinding() {
    for case in 0..6 {
        let mut fs = volume();
        let data = Arc::new(b"apk".to_vec());
        fs.install_version(APP, data.clone()).unwrap();
        let watch = fs.watch_file_version(APP, &data).unwrap();
        let view = watch.open().unwrap();
        fs.create_file_path("/home/user/apps/save", b"data")
            .unwrap();
        assert!(fs.install_version(APP, Arc::new(vec![0; 100000])).is_err());
        assert_eq!(view.with_bytes(|s| s[0]), Ok(b'a'));
        match case {
            0 => {
                fs.remove_path(APP).unwrap();
                fs.install_version(APP, data.clone()).unwrap();
            }
            1 => fs.install_version(APP, data.clone()).unwrap(),
            2 => fs
                .write_file_at(fs.resolve_regular_file(APP).unwrap(), 0, b"z")
                .unwrap(),
            3 => {
                fs.rename_path(APP, "/home/user/old").unwrap();
                fs.rename_path("/home/user/old", APP).unwrap();
            }
            4 => {
                fs.rename_path("/home/user/apps", "/home/user/old").unwrap();
                fs.rename_path("/home/user/old", "/home/user/apps").unwrap();
            }
            _ => {
                fs.create_hard_link_path(APP, "/home/user/other").unwrap();
                assert!(fs.watch_file_version(APP, &data).is_err());
                fs.remove_path("/home/user/other").unwrap();
            }
        }
        revoked(&watch, &view);
        assert_eq!(data.as_slice(), b"apk");
        let fresh = fs.file_version(APP).unwrap();
        assert!(fs.watch_file_version(APP, &fresh).unwrap().open().is_ok());
    }
}

#[test]
fn desktop_unlink_or_replacement_revokes_both_names() {
    let mut fs = volume();
    let old = Arc::new(b"old".to_vec());
    let new = Arc::new(b"new".to_vec());
    let tmp = "/home/user/tmp";
    fs.install_version(APP, old.clone()).unwrap();
    fs.install_version(tmp, new.clone()).unwrap();
    let original = fs.watch_file_version(APP, &old).unwrap();
    let update = fs.watch_file_version(tmp, &new).unwrap();
    let views = (original.open().unwrap(), update.open().unwrap());
    DesktopFiles::bind(&mut fs, 1000)
        .unwrap()
        .rename_posix(tmp, APP, true)
        .unwrap();
    revoked(&original, &views.0);
    revoked(&update, &views.1);
    let current = fs.watch_file_version(APP, &new).unwrap();
    let view = current.open().unwrap();
    DesktopFiles::bind(&mut fs, 1000)
        .unwrap()
        .unlink_file(APP)
        .unwrap();
    revoked(&current, &view);
}

#[test]
fn another_profile_same_profile_again_logout_and_drop_all_revoke() {
    let mut fs = volume();
    let data = Arc::new(b"apk".to_vec());
    fs.install_version(APP, data.clone()).unwrap();
    for case in 0..4 {
        let watch = fs.watch_file_version(APP, &data).unwrap();
        let view = watch.open().unwrap();
        match case {
            0 | 1 => fs.select_desktop_home(1000, [0; 16], false).unwrap(),
            2 => {
                fs.select_desktop_home(1001, [1; 16], false).unwrap();
                fs.select_desktop_home(1000, [0; 16], false).unwrap();
            }
            _ => fs.leave_desktop_home(),
        }
        revoked(&watch, &view);
    }
    let watch = fs.watch_file_version(APP, &data).unwrap();
    let view = watch.open().unwrap();
    drop(fs);
    revoked(&watch, &view);
}

#[derive(Default)]
struct Medium {
    loads: AtomicUsize,
    failed: AtomicBool,
}

impl FileSource for Medium {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        self.loads.fetch_add(1, Relaxed);
        Ok(Arc::new(b"apk".to_vec()))
    }
    fn range_failed(&self) -> bool {
        self.failed.load(Relaxed)
    }
}

#[test]
fn never_load_a_cold_file_or_reopen_a_dead_medium() {
    let mut fs = volume();
    let source = Arc::new(Medium::default());
    fs.install_source(APP, 3, source.clone()).unwrap();
    assert!(
        fs.watch_file_version(APP, &Arc::new(b"apk".to_vec()))
            .is_err()
    );
    assert_eq!(source.loads.load(Relaxed), 0);
    let verified = fs.file_version(APP).unwrap();
    let weak = Arc::downgrade(&verified);
    let watch = fs.watch_file_version(APP, &verified).unwrap();
    let view = watch.open().unwrap();
    drop(verified);
    assert_eq!(watch.open().unwrap().with_bytes(|s| s.len()), Ok(3));
    assert!(weak.upgrade().is_some());
    source.failed.store(true, Relaxed);
    revoked(&watch, &view);
    assert!(weak.upgrade().is_none());
    assert_eq!(source.loads.load(Relaxed), 1);
}

#[derive(Default)]
struct Lazy {
    calls: AtomicUsize,
    short: AtomicBool,
    fail: AtomicBool,
    gone: AtomicBool,
}
impl FileSource for Lazy {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        panic!("a range watch must not force a load");
    }
    fn range_len(&self) -> Option<usize> {
        Some(3)
    }
    fn range_failed(&self) -> bool {
        self.gone.load(Relaxed)
    }
    fn read_at(&self, at: usize, out: &mut [u8]) -> Result<usize, FsError> {
        self.calls.fetch_add(1, Relaxed);
        out.copy_from_slice(&b"apk"[at..at + out.len()]);
        if self.fail.load(Relaxed) {
            self.gone.store(true, Relaxed);
        }
        Ok(out.len() - usize::from(self.short.load(Relaxed)))
    }
}

#[test]
fn ranges_follow_the_exact_checked_source_without_pinning_a_volume_or_its_bytes() {
    let mut fs = volume();
    let source = Arc::new(Lazy::default());
    fs.install_source(APP, 3, source.clone()).unwrap();
    fs.install_source("/home/user/other", 3, source.clone())
        .unwrap();
    let selected = fs.file_source(APP).unwrap();
    let other = fs.file_source("/home/user/other").unwrap();
    fs.install_source("/home/user/wrong-size", 4, source.clone())
        .unwrap();
    let mismatch = fs.file_source("/home/user/wrong-size").unwrap();
    assert!(
        fs.watch_file_source("/home/user/wrong-size", &mismatch)
            .is_err()
    );
    assert!(fs.watch_file_source(APP, &other).is_err());
    fs.create_symlink_path("/home/user/link", "/home/user/apps")
        .unwrap();
    assert!(
        fs.watch_file_source("/home/user/link/base.apk", &selected)
            .is_err()
    );
    let view = fs.watch_file_source(APP, &selected).unwrap();
    assert_eq!(Arc::strong_count(&selected), 2);
    let mut bytes = [0; 2];
    view.read_exact_at(1, &mut bytes).unwrap();
    assert_eq!(&bytes, b"pk");
    assert!(view.read_exact_at(usize::MAX, &mut bytes).is_err());
    assert_eq!(bytes, [0; 2]);
    assert_eq!(source.calls.load(Relaxed), 1);
    drop(fs);
    assert!(view.read_exact_at(0, &mut bytes).is_err());
    assert_eq!(source.calls.load(Relaxed), 1);
    assert_eq!(Arc::strong_count(&selected), 1);
}

#[test]
fn range_views_reject_short_reads_loss_of_media_and_policy_changes() {
    for case in 0..12 {
        let mut fs = volume();
        let source = Arc::new(Lazy::default());
        fs.install_source(APP, 3, source.clone()).unwrap();
        let selected = fs.file_source(APP).unwrap();
        let view = fs.watch_file_source(APP, &selected).unwrap();
        fs.create_file_path("/home/user/apps/sibling", b"data")
            .unwrap();
        assert_eq!(view.checked_size(), Ok(3));
        match case {
            0 => fs.install_source(APP, 3, source.clone()).unwrap(),
            1 => fs.remove_path(APP).unwrap(),
            2 => fs.rename_path("/home/user/apps", "/home/user/old").unwrap(),
            3 => fs.create_hard_link_path(APP, "/home/user/alias").unwrap(),
            4 => fs.select_desktop_home(1000, [0; 16], false).unwrap(),
            5 => fs.set_owner_path(APP, 1002, 1002).unwrap(),
            6 => fs
                .set_permissions_path("/home/user/apps", InodePermissions(0))
                .unwrap(),
            7 => fs.set_owner_path("/home/user/apps", 1002, 1002).unwrap(),
            8 => fs
                .set_acl_path(
                    "/home/user/apps",
                    &[
                        AclEntry::new(crate::ACL_USER_OBJ, 0, 0),
                        AclEntry::new(crate::ACL_GROUP_OBJ, 0, 0),
                        AclEntry::new(crate::ACL_OTHER, 0, 0),
                    ],
                )
                .unwrap(),
            9 => fs.set_capabilities_path("/home/user/apps", 1).unwrap(),
            10 => source.short.store(true, Relaxed),
            _ => source.fail.store(true, Relaxed),
        }
        let mut bytes = [0xff; 2];
        assert!(view.read_exact_at(1, &mut bytes).is_err());
        assert_eq!(bytes, [0; 2]);
        assert_eq!(source.calls.load(Relaxed), usize::from(case >= 10));
        if case != 10 {
            assert!(view.checked_size().is_err());
        }
    }
}

#[test]
fn desktop_read_requires_the_current_owner_and_literal_acl_checked_path() {
    let mut fs = volume();
    fs.select_desktop_home(1000, [0; 16], true).unwrap();
    let bytes = Arc::new(b"private".to_vec());
    fs.create_file_path(APP, b"root").unwrap();
    assert!(fs.watch_desktop_read(APP).is_err());
    fs.remove_path(APP).unwrap();
    DesktopFiles::bind(&mut fs, 1000)
        .unwrap()
        .create_private_version(APP, bytes.clone())
        .unwrap();
    assert!(Arc::ptr_eq(&fs.file_version(APP).unwrap(), &bytes));
    assert_eq!(
        fs.stat_path(APP).unwrap().permissions,
        InodePermissions(0o600)
    );
    let private = fs.watch_desktop_read(APP).unwrap();
    let fresh = |fs: &MemoryVolume| fs.watch_desktop_read(APP);
    fs.create_file_path("/home/user/apps/other", b"ok").unwrap();
    private.check().unwrap();
    fs.set_permissions_path("/home/user/apps", InodePermissions(0o600))
        .unwrap();
    assert_eq!(private.check(), Err(FsError::InvalidHandle));
    assert!(matches!(fresh(&fs), Err(FsError::PermissionDenied)));
    fs.set_permissions_path("/home/user/apps", InodePermissions(0o700))
        .unwrap();
    let current = fresh(&fs).unwrap();
    fs.set_owner_path(APP, 1234, 1000).unwrap();
    fs.set_permissions_path(APP, InodePermissions(0o644))
        .unwrap();
    assert!(matches!(fresh(&fs), Err(FsError::PermissionDenied)));
    assert_eq!(current.check(), Err(FsError::InvalidHandle));
    fs.set_owner_path(APP, 1000, 1000).unwrap();
    let current = fresh(&fs).unwrap();
    fs.set_permissions_path(APP, InodePermissions(0o200))
        .unwrap();
    assert_eq!(current.check(), Err(FsError::InvalidHandle));
    assert!(matches!(fresh(&fs), Err(FsError::PermissionDenied)));
    fs.set_acl_path(
        APP,
        &[
            AclEntry::new(crate::ACL_USER_OBJ, 0, 0),
            AclEntry::new(crate::ACL_GROUP_OBJ, 0, 7),
            AclEntry::new(crate::ACL_OTHER, 0, 7),
        ],
    )
    .unwrap();
    assert!(matches!(fresh(&fs), Err(FsError::PermissionDenied)));
    fs.clear_acl_path(APP).unwrap();
    fs.set_permissions_path(APP, InodePermissions(0o400))
        .unwrap();
    assert!(fs.desktop_owned(APP, AccessRequest::WRITE).is_err());
    let current = fresh(&fs).unwrap();
    fs.create_symlink_path("/home/user/link", APP).unwrap();
    for path in [
        "/home/user/link",
        "/home/user/apps",
        "/home/user//apps/base.apk",
        "/home/user/apps/../apps/base.apk",
    ] {
        assert!(fs.watch_desktop_read(path).is_err());
    }
    fs.create_hard_link_path(APP, "/home/user/alias").unwrap();
    assert_eq!(current.check(), Err(FsError::InvalidHandle));
    assert!(fresh(&fs).is_err());
    fs.remove_path("/home/user/alias").unwrap();
    let current = fresh(&fs).unwrap();
    fs.select_desktop_home(1000, [0; 16], true).unwrap();
    assert_eq!(current.check(), Err(FsError::InvalidHandle));
    assert_eq!(private.check(), Err(FsError::InvalidHandle));
}

#[test]
fn desktop_read_observes_cold_media_failures_without_loading_or_pinning() {
    let mut fs = volume();
    let source = Arc::new(Medium::default());
    fs.install_source(APP, 3, source.clone()).unwrap();
    let watch = fs.watch_desktop_read(APP).unwrap();
    watch.check().unwrap();
    let bytes = fs.file_version(APP).unwrap();
    let weak = Arc::downgrade(&bytes);
    drop(bytes);
    assert!(weak.upgrade().is_none());
    watch.check().unwrap();
    source.failed.store(true, Relaxed);
    assert_eq!(watch.check(), Err(FsError::InvalidHandle));
    assert!(fs.watch_desktop_read(APP).is_err());
    assert_eq!(source.loads.load(Relaxed), 1);
}

#[test]
fn private_publication_rejects_aliases_quota_and_inherited_acl_without_replacement() {
    let mut fs = volume();
    let base = "/home/user/apps";
    let mut home = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(
        home.create_private_version(APP, Arc::new(vec![1; 1 << 18])),
        Err(FsError::NoSpace)
    );
    assert_eq!(
        home.lookup(APP, AccessRequest::NONE),
        Err(FsError::NotFound)
    );
    let data = Arc::new(b"abc".to_vec());
    fs.set_default_acl_path(
        base,
        &[
            AclEntry::new(crate::ACL_USER_OBJ, 0, 4),
            AclEntry::new(crate::ACL_GROUP_OBJ, 0, 7),
            AclEntry::new(crate::ACL_OTHER, 0, 7),
        ],
    )
    .unwrap();
    let mut home = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(
        home.create_private_version(APP, data.clone()),
        Err(FsError::PermissionDenied)
    );
    assert_eq!(
        home.lookup(APP, AccessRequest::NONE),
        Err(FsError::NotFound)
    );
    fs.clear_default_acl_path(base).unwrap();
    fs.create_file_path(APP, b"old").unwrap();
    fs.create_symlink_path("/home/user/link", base).unwrap();
    let mut home = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert!(
        home.create_private_version("/home/user/link/other", data.clone())
            .is_err()
    );
    assert_eq!(
        home.create_private_version(APP, data),
        Err(FsError::AlreadyExists)
    );
    assert_eq!(fs.read_file_path(APP).unwrap(), b"old");
}

#[test]
fn absent_child_is_revoked_even_after_create_remove_or_move() {
    for kind in 0..7 {
        let mut fs = volume();
        fs.create_file_path("/home/user/source", b"same").unwrap();
        let before = fs.revision();
        let first = fs.watch_desktop_absence(APP).unwrap();
        let other = fs.watch_desktop_absence(APP).unwrap();
        assert_eq!(fs.revision(), before);
        fs.replace_file_path("/home/user/source", b"same").unwrap();
        first.check().unwrap();
        match kind {
            0 => fs.create_file_path(APP, b"new").unwrap(),
            1 => fs.create_symlink_path(APP, "/home/user/source").unwrap(),
            2 => fs.create_hard_link_path("/home/user/source", APP).unwrap(),
            3 => fs.rename_path("/home/user/source", APP).unwrap(),
            4 => fs.create_dir_all(APP).unwrap(),
            5 => fs
                .rename_path("/home/user/apps", "/home/user/other")
                .unwrap(),
            _ => fs.remove_path("/home/user/apps").unwrap(),
        };
        assert!(fs.watch_desktop_absence(APP).is_err());
        assert_eq!(first.check(), Err(FsError::InvalidHandle));
        match kind {
            5 => fs
                .rename_path("/home/user/other", "/home/user/apps")
                .unwrap(),
            6 => fs.create_dir_all("/home/user/apps").unwrap(),
            _ => fs.remove_path(APP).unwrap(),
        };
        fs.watch_desktop_absence(APP).unwrap().check().unwrap();
        assert_eq!(other.check(), Err(FsError::InvalidHandle));
    }
}

#[test]
fn missing_file_requires_a_literal_owned_searchable_parent_and_same_login() {
    let mut fs = volume();
    for invalid in [
        "/home/user/apps/missing/name",
        "/home/user//apps/name",
        "/home/user/apps/..",
        "/home/user/apps/",
        "/outside/apps/name",
        "relative",
    ] {
        assert!(fs.watch_desktop_absence(invalid).is_err());
    }
    fs.create_symlink_path("/home/user/link", "/home/user/apps")
        .unwrap();
    assert!(fs.watch_desktop_absence("/home/user/link/name").is_err());
    let observed = fs.watch_desktop_absence(APP).unwrap();
    fs.set_permissions_path("/home/user/apps", InodePermissions(0o600))
        .unwrap();
    assert_eq!(observed.check(), Err(FsError::InvalidHandle));
    assert!(fs.watch_desktop_absence(APP).is_err());
    fs.set_permissions_path("/home/user/apps", InodePermissions(0o700))
        .unwrap();
    fs.select_desktop_home(1000, [0; 16], true).unwrap();
    fs.set_owner_path("/home/user/apps", 1000, 1000).unwrap();
    let observed = fs.watch_desktop_absence(APP).unwrap();
    fs.select_desktop_home(1000, [0; 16], true).unwrap();
    assert_eq!(observed.check(), Err(FsError::InvalidHandle));
    let observed = fs.watch_desktop_absence(APP).unwrap();
    fs.set_permissions_path("/home/user/apps", InodePermissions(0o755))
        .unwrap();
    fs.set_owner_path("/home/user/apps", 1001, 1001).unwrap();
    assert_eq!(observed.check(), Err(FsError::InvalidHandle));
    assert!(fs.watch_desktop_absence(APP).is_err());
}
