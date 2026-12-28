use super::*;
use crate::AccessRequest as A;

pub(super) fn workspace() -> MemoryVolume {
    let mut fs = MemoryVolume::new(
        VolumeId(9),
        BlockSize(512),
        512,
        FsCapabilities {
            block_size: BlockSize(512),
            features: &[],
        },
    );
    fs.create_dir_all("/home/user/sub").unwrap();
    fs.create_dir_all("/etc").unwrap();
    fs.create_file_path("/etc/shared", b"outside").unwrap();
    fs.create_file_path("/home/user/seed", b"from-shell")
        .unwrap();
    fs
}

#[test]
fn foreground_descriptions_share_live_bytes_and_native_quota() {
    let mut fs = workspace();
    let seed = "/home/user/seed";
    let edited = "/home/user/sub/edited";
    let previous = fs.file_version(seed).unwrap();
    let revision = fs.mirror_stamp();
    {
        let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
        let r = view.open(seed, A::READ, None, false, false, false).unwrap();
        let w = view
            .open(seed, A::WRITE, None, false, false, false)
            .unwrap();
        assert_eq!(view.read(r, 5, 10).unwrap(), b"shell");
        assert!(Arc::ptr_eq(&view.version(r).unwrap(), &previous));
        assert_eq!(view.write(w, None, b"-app").unwrap(), 14);
        assert_eq!(view.write(w, Some(5), b"VFS").unwrap(), 8);
        assert_eq!(view.read(r, 0, 32).unwrap(), b"from-VFSll-app");
        assert_eq!(view.write(r, Some(0), b"x"), Err(FsError::InvalidHandle));
        assert_eq!(view.read(w, 0, 3), Err(FsError::InvalidHandle));
        assert_eq!(view.resize(r, 0), Err(FsError::InvalidHandle));
        assert!(view.write(w, Some(u64::MAX), b"bad").is_err());
        assert_eq!(view.resize(w, 2 << 20), Err(FsError::NoSpace));
        assert_eq!(view.stat(r).unwrap().size_bytes, 14);
        view.rename(seed, edited).unwrap();
        view.resize(w, 8).unwrap();
        view.write(w, Some(10), b"!").unwrap();
        view.flush(w).unwrap();
        assert_eq!(view.read(r, 0, 64).unwrap(), b"from-VFS\0\0!");
        let new = view
            .open(seed, A::WRITE, Some(0o640), true, false, false)
            .unwrap();
        assert_ne!(view.stat(new).unwrap().inode, view.stat(w).unwrap().inode);
        view.write(new, None, b"replacement").unwrap();
        assert_eq!(view.stat(new).unwrap().permissions.0, 0o640);
        assert_eq!(view.stat(new).unwrap().uid, 1000);
    }
    assert_ne!(revision, fs.mirror_stamp());
    assert_eq!(fs.read_file_path(edited).unwrap(), b"from-VFS\0\0!");
    assert_eq!(fs.read_file_path(seed).unwrap(), b"replacement");
    assert_eq!(previous.as_slice(), b"from-shell");
}

#[test]
fn writes_respect_desktop_identity_even_while_elevated_and_after_logout() {
    let mut fs = workspace();
    let path = "/home/user/seed";
    assert!(DesktopFiles::bind(&mut fs, 0).is_err());
    assert!(DesktopFiles::bind(&mut fs, 1002).is_err());
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    let old = DesktopFiles::bind(&mut fs, 1000)
        .unwrap()
        .open(path, A::READ_WRITE, None, false, false, false)
        .unwrap();
    fs.select_desktop_home(1002, [0x42; 16], true).unwrap();
    assert!(DesktopFiles::bind(&mut fs, 1000).is_err());
    let other = {
        let mut view = DesktopFiles::bind(&mut fs, 1002).unwrap();
        assert_eq!(view.read(old, 0, 10), Err(FsError::InvalidHandle));
        assert_eq!(view.write(old, None, b"bad"), Err(FsError::InvalidHandle));
        assert_eq!(view.lookup(path, A::READ), Err(FsError::NotFound));
        assert!(
            view.open("/etc/shared", A::READ_WRITE, None, false, true, false)
                .is_err()
        );
        let file = view
            .open(path, A::READ_WRITE, Some(0o600), true, false, false)
            .unwrap();
        assert_eq!(view.stat(file).unwrap().uid, 1002);
        view.write(file, None, b"second").unwrap();
        file
    };
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    let view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(view.read(other, 0, 64), Err(FsError::InvalidHandle));
    assert_eq!(view.read(old, 0, 64), Err(FsError::InvalidHandle));
    assert_eq!(fs.read_file_path(path).unwrap(), b"from-shell");
    fs.select_desktop_home(1002, [0x42; 16], false).unwrap();
    assert_eq!(fs.read_file_path(path).unwrap(), b"second");
    fs.leave_desktop_home();
    assert_eq!(fs.read_file_path("/etc/shared").unwrap(), b"outside");
}

#[test]
fn links_and_foreign_handles_never_open_or_overwrite_system_data() {
    let mut fs = workspace();
    fs.create_symlink_path("/home/user/l", "/etc/shared")
        .unwrap();
    fs.create_symlink_path("/home/user/d", "/etc").unwrap();
    fs.create_hard_link_path("/etc/shared", "/home/user/h")
        .unwrap();
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    for bad in [
        "/home/user/l",
        "/home/user/d/shared",
        "/home/user/h",
        "/etc/shared",
        "/home/user/../../etc/shared",
        "/home/user2/test",
        "/home/user/../user/seed",
        "/home/user//seed",
        "/home/user/./seed",
        "/home/user/seed\0",
        "seed",
    ] {
        assert!(view.lookup(bad, A::NONE).is_err(), "{bad}");
        assert!(
            view.open(bad, A::WRITE, Some(0o600), false, true, false)
                .is_err(),
            "{bad}"
        );
        assert!(view.remove(bad, false).is_err(), "{bad}");
        assert!(view.rename("/home/user/seed", bad).is_err(), "{bad}");
    }
    let fd = view
        .open("/home/user/seed", A::READ, None, false, false, false)
        .unwrap();
    assert_eq!(fs.read_file_path("/etc/shared").unwrap(), b"outside");
    fs.rename_path("/home/user/seed", "/etc/moved").unwrap();
    let view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(view.read(fd, 0, 1), Err(FsError::PermissionDenied));
    assert_eq!(
        DesktopFiles::bind(&mut workspace(), 1000)
            .unwrap()
            .read(fd, 0, 1),
        Err(FsError::InvalidHandle)
    );
}

#[test]
fn check_mode_acl_and_file_type_before_mutation() {
    let mut fs = workspace();
    let path = "/home/user/seed";
    fs.set_permissions_path(path, InodePermissions(0o444))
        .unwrap();
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(
        view.open(path, A::WRITE, None, false, true, false),
        Err(FsError::PermissionDenied)
    );
    assert_eq!(
        view.open(path, A::READ, None, false, true, false),
        Err(FsError::PermissionDenied)
    );
    assert_eq!(
        view.open(path, A::READ_WRITE, Some(0o700), true, true, false),
        Err(FsError::AlreadyExists)
    );
    assert_eq!(
        view.open(path, A::READ, None, false, false, true),
        Err(FsError::NotDirectory)
    );
    assert_eq!(
        view.open(HOME, A::WRITE, None, false, true, false),
        Err(FsError::IsDirectory)
    );
    assert_eq!(fs.read_file_path(path).unwrap(), b"from-shell");
    fs.set_acl_path(
        path,
        &[
            AclEntry::new(crate::ACL_USER_OBJ, 0, 0),
            AclEntry::new(crate::ACL_GROUP_OBJ, 0, 0),
            AclEntry::new(crate::ACL_OTHER, 0, 0),
        ],
    )
    .unwrap();
    let view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(view.lookup(path, A::READ), Err(FsError::PermissionDenied));
    fs.set_permissions_path("/home/user/sub", InodePermissions(0o666))
        .unwrap();
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert!(view.mkdir("/home/user/sub/entry", 0o777).is_err());
}

#[test]
fn directory_handles_follow_native_changes_and_cannot_remove_the_mount() {
    let mut fs = workspace();
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    let dir = view.open(HOME, A::READ, None, false, false, true).unwrap();
    assert!(dir.is_directory());
    assert_eq!(view.entries(dir).unwrap().len(), 2);
    view.mkdir("/home/user/новая", 0o750).unwrap();
    assert_eq!(view.entries(dir).unwrap().len(), 3);
    let path = "/home/user/новая/a";
    let file = view
        .open(path, A::READ_WRITE, Some(0o400), true, false, false)
        .unwrap();
    view.write(file, None, b"123").unwrap();
    assert!(
        view.open(path, A::WRITE, None, false, false, false)
            .is_err()
    );
    assert_eq!(
        view.remove("/home/user/новая", true),
        Err(FsError::NotEmpty)
    );
    assert!(view.remove(HOME, true).is_err());
    view.remove(path, false).unwrap();
    assert!(view.write(file, None, b"stale").is_err());
    view.remove("/home/user/новая", true).unwrap();
    assert_eq!(view.entries(dir).unwrap().len(), 2);
}

#[test]
fn binding_does_not_follow_a_home_redirect_or_bypass_ancestor_search() {
    let mut fs = workspace();
    fs.set_permissions_path("/home", InodePermissions(0o700))
        .unwrap();
    assert!(DesktopFiles::bind(&mut fs, 1000).is_err());
    fs.set_permissions_path("/home", InodePermissions(0o755))
        .unwrap();
    fs.rename_path("/home/user", "/home/old").unwrap();
    fs.create_symlink_path(HOME, "/etc").unwrap();
    assert!(DesktopFiles::bind(&mut fs, 1000).is_err());
}

#[test]
fn named_user_access_is_limited_by_the_group_class_mask() {
    let mut fs = workspace();
    let path = "/home/user/seed";
    fs.set_owner_path(path, 5000, 5000).unwrap();
    fs.set_acl_path(
        path,
        &[
            AclEntry::new(crate::ACL_USER_OBJ, 0, 6),
            AclEntry::new(crate::ACL_USER, 1000, 6),
            AclEntry::new(crate::ACL_GROUP_OBJ, 0, 4),
            AclEntry::new(crate::ACL_MASK, 0, 4),
            AclEntry::new(crate::ACL_OTHER, 0, 6),
        ],
    )
    .unwrap();
    assert!(fs.check_access_path(path, 1000, 1000, A::READ).is_ok());
    assert_eq!(
        fs.check_access_path(path, 1000, 1000, A::WRITE),
        Err(FsError::PermissionDenied)
    );
    assert!(fs.check_access_path(path, 5000, 5000, A::WRITE).is_ok());
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(
        view.open(path, A::WRITE, None, false, true, false),
        Err(FsError::PermissionDenied)
    );
    assert_eq!(fs.read_file_path(path).unwrap(), b"from-shell");
}

#[test]
fn checked_parents_with_spaces_do_not_reenter_the_shell_path_resolver() {
    let mut fs = workspace();
    let mut home = DesktopFiles::bind(&mut fs, 1000).unwrap();
    let padded = "/home/user/ sub ";
    let from = "/home/user/ sub /source";
    let to = "/home/user/ sub /target";
    let regular = "/home/user/sub/source";
    home.mkdir(padded, 0o700).unwrap();
    let a = home
        .open(from, A::READ_WRITE, Some(0o600), true, false, false)
        .unwrap();
    let b = home
        .open(regular, A::WRITE, Some(0o600), true, false, false)
        .unwrap();
    home.write(a, None, b"first").unwrap();
    home.write(b, None, b"second").unwrap();
    home.rename(from, to).unwrap();
    assert_eq!(
        home.lookup(to, A::NONE).unwrap().inode,
        home.stat(a).unwrap().inode
    );
    home.remove(to, false).unwrap();
    assert_eq!(home.lookup(to, A::NONE), Err(FsError::NotFound));
    assert_eq!(fs.read_file_path(regular).unwrap(), b"second");
}

#[test]
fn desktop_chmod_changes_acl_classes_but_never_grants_elevation() {
    use crate::{ACL_GROUP_OBJ, ACL_MASK, ACL_OTHER, ACL_USER, ACL_USER_OBJ};
    let mut fs = workspace();
    let path = "/home/user/seed";
    let acl = [
        AclEntry::new(ACL_USER_OBJ, 0, 6),
        AclEntry::new(ACL_USER, 1001, 6),
        AclEntry::new(ACL_GROUP_OBJ, 0, 6),
        AclEntry::new(ACL_MASK, 0, 6),
        AclEntry::new(ACL_OTHER, 0, 0),
    ];
    fs.set_acl_path(path, &acl).unwrap();
    let stats = fs.space_stats();
    {
        let mut home = DesktopFiles::bind(&mut fs, 1000).unwrap();
        assert_eq!(home.space(), stats);
        let f = home.open(path, A::NONE, None, false, false, false).unwrap();
        assert_eq!(home.chmod(f, 0o4755), Err(FsError::PermissionDenied));
        home.chmod(f, 0o400).unwrap();
        assert_eq!(home.lookup(path, A::WRITE), Err(FsError::PermissionDenied));
        assert_eq!(home.stat(f).unwrap().permissions.0, 0o400);
        home.chmod(f, 0o640).unwrap();
        assert!(home.lookup(path, A::WRITE).is_ok());
    }
    let updated = fs.acl_path(path).unwrap().unwrap();
    assert_eq!(updated[1], acl[1]);
    assert_eq!(updated[2], acl[2]);
    assert_eq!(updated[3].permissions, 4);
    assert_eq!(fs.stat_path(path).unwrap().mode.0, 0o100640);
}

#[test]
fn native_preferences_are_neither_listed_nor_replaceable_by_applications() {
    let mut fs = workspace();
    let settings = "/home/user/.orbita-browser";
    fs.create_file_path(settings, b"history").unwrap();
    {
        let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
        for name in [
            "/home/user/ .orbita-visited ",
            "/home/user/.browser-engine ",
        ] {
            assert_eq!(
                view.open(name, A::WRITE, Some(0o600), true, false, false),
                Err(FsError::PermissionDenied)
            );
        }
        assert_eq!(view.login_uid(), 1000);
        let root = view.open(HOME, A::READ, None, false, false, true).unwrap();
        assert!(
            !view
                .entries(root)
                .unwrap()
                .iter()
                .any(|e| e.name == ".orbita-browser")
        );
        assert_eq!(
            view.lookup(settings, A::NONE),
            Err(FsError::PermissionDenied)
        );
        assert_eq!(
            view.open(settings, A::WRITE, None, false, true, false),
            Err(FsError::PermissionDenied)
        );
        assert_eq!(view.remove(settings, false), Err(FsError::PermissionDenied));
        assert_eq!(
            view.mkdir("/home/user/.orbita-profile", 0o700),
            Err(FsError::PermissionDenied)
        );
        assert_eq!(
            view.rename("/home/user/seed", "/home/user/.browser-engine"),
            Err(FsError::PermissionDenied)
        );
        assert!(
            view.open(
                "/home/user/.config",
                A::WRITE,
                Some(0o600),
                true,
                false,
                false
            )
            .is_ok()
        );
        assert!(
            view.open(
                "/home/user/sub/.orbita-own",
                A::WRITE,
                Some(0o600),
                true,
                false,
                false
            )
            .is_ok()
        );
    }
    assert_eq!(fs.read_file_path(settings).unwrap(), b"history");
}

fn opened_seed(fs: &mut MemoryVolume) -> DesktopHandle {
    DesktopFiles::bind(fs, 1000)
        .unwrap()
        .open("/home/user/seed", A::READ_WRITE, None, false, false, false)
        .unwrap()
}

#[test]
fn an_open_file_cannot_follow_its_inode_into_desktop_settings() {
    let mut fs = workspace();
    let file = opened_seed(&mut fs);
    let settings = "/home/user/ .orbita-prefs";
    fs.rename_path("/home/user/seed", settings).unwrap();
    fs.create_file_path("/home/user/seed", b"replacement")
        .unwrap();
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(view.stat(file), Err(FsError::PermissionDenied));
    assert_eq!(view.read(file, 0, 4), Err(FsError::PermissionDenied));
    assert_eq!(
        view.write(file, None, b"bad"),
        Err(FsError::PermissionDenied)
    );
    assert_eq!(view.resize(file, 0), Err(FsError::PermissionDenied));
    assert_eq!(view.chmod(file, 0o777), Err(FsError::PermissionDenied));
    assert_eq!(view.version(file), Err(FsError::PermissionDenied));
    assert_eq!(view.flush(file), Err(FsError::PermissionDenied));
    assert_eq!(
        fs.regular_file_range(file.inode, 0, 64).unwrap(),
        b"from-shell"
    );
    assert_eq!(
        fs.read_file_path("/home/user/seed").unwrap(),
        b"replacement"
    );
}

#[test]
fn moving_an_ancestor_rechecks_the_boundary_for_files_and_directories() {
    let mut fs = workspace();
    let file = opened_seed(&mut fs);
    fs.create_dir_all("/home/user/sub/dir").unwrap();
    fs.rename_path("/home/user/seed", "/home/user/sub/dir/seed")
        .unwrap();
    let dir = DesktopFiles::bind(&mut fs, 1000)
        .unwrap()
        .open("/home/user/sub/dir", A::READ, None, false, false, true)
        .unwrap();
    fs.rename_path("/home/user/sub", "/home/user/.browser-engine")
        .unwrap();
    let view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(view.entries(dir), Err(FsError::PermissionDenied));
    assert_eq!(view.read(file, 0, 64), Err(FsError::PermissionDenied));
    fs.rename_path("/home/user/.browser-engine", "/home/user/work")
        .unwrap();
    let view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(view.entries(dir).unwrap().len(), 1);
    assert_eq!(view.read(file, 0, 64).unwrap(), b"from-shell");
}

#[test]
fn nested_application_names_remain_usable_after_moves() {
    let mut fs = workspace();
    let file = opened_seed(&mut fs);
    fs.create_dir_all("/home/user/.browser-engine").unwrap();
    fs.rename_path("/home/user/seed", "/home/user/.browser-engine/data")
        .unwrap();
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(view.write(file, None, b"x"), Err(FsError::PermissionDenied));
    fs.rename_path(
        "/home/user/.browser-engine",
        "/home/user/sub/.browser-engine",
    )
    .unwrap();
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(view.write(file, None, b"x"), Ok(11));
    assert_eq!(view.read(file, 0, 64).unwrap(), b"from-shellx");
}

#[test]
fn unlink_and_rename_preserve_the_policy_of_every_remaining_hard_link() {
    let mut fs = workspace();
    let file = opened_seed(&mut fs);
    let hidden = "/home/user/.orbita-a";
    let other = "/home/user/.orbita-b";
    let visible = "/home/user/seed";
    fs.create_hard_link_path(visible, hidden).unwrap();
    fs.create_hard_link_path(visible, other).unwrap();
    fs.remove_path(visible).unwrap();
    fs.remove_path(hidden).unwrap();
    let view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(view.read(file, 0, 64), Err(FsError::PermissionDenied));
    fs.rename_path(other, visible).unwrap();
    fs.create_hard_link_path(visible, hidden).unwrap();
    fs.rename_path(hidden, other).unwrap();
    fs.remove_path(other).unwrap();
    let view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(view.read(file, 0, 64).unwrap(), b"from-shell");
}

#[test]
fn live_restore_rebuilds_protection_from_the_restored_directory_entries() {
    let mut fs = workspace();
    fs.create_dir_all("/home/user/.browser-engine").unwrap();
    fs.create_hard_link_path("/home/user/seed", "/home/user/.orbita-private")
        .unwrap();
    let profile = crate::memory::profile::Profile::capture(&fs);
    let wire = profile.encode(&fs, b"", 8192).unwrap();
    let mut restored = workspace();
    let target = crate::memory::profile::Profile::capture(&restored);
    target.restore(&mut restored, &wire, |_| Some(())).unwrap();
    restored.remove_path("/home/user/.orbita-private").unwrap();
    let file = opened_seed(&mut restored);
    restored
        .rename_path("/home/user/seed", "/home/user/.browser-engine/seed")
        .unwrap();
    let view = DesktopFiles::bind(&mut restored, 1000).unwrap();
    assert_eq!(view.read(file, 0, 64), Err(FsError::PermissionDenied));
    restored
        .rename_path("/home/user/.browser-engine", "/home/user/returned")
        .unwrap();
    let view = DesktopFiles::bind(&mut restored, 1000).unwrap();
    assert_eq!(view.read(file, 0, 64).unwrap(), b"from-shell");
}

#[test]
fn live_restore_drops_discarded_links_of_retained_factory_files() {
    let mut fs = workspace();
    fs.create_dir_all("/system").unwrap();
    fs.create_file_path("/system/test", b"system").unwrap();
    let profile = crate::memory::profile::Profile::capture(&fs);
    let wire = profile.encode(&fs, b"", 8192).unwrap();
    fs.create_hard_link_path("/system/test", "/home/user/.orbita-link")
        .unwrap();
    profile.restore(&mut fs, &wire, |_| Some(())).unwrap();
    fs.rename_path("/system/test", "/home/user/kept").unwrap();
    let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    let handle = view
        .open("/home/user/kept", A::READ, None, false, false, false)
        .unwrap();
    assert_eq!(view.read(handle, 0, 64).unwrap(), b"system");
}

#[test]
fn each_borrow_rechecks_inode_metadata_and_directory_visibility() {
    let mut fs = workspace();
    let file = opened_seed(&mut fs);
    let dir = DesktopFiles::bind(&mut fs, 1000)
        .unwrap()
        .open(HOME, A::READ, None, false, false, true)
        .unwrap();
    let view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(view.read(dir, 0, 0), Err(FsError::IsDirectory));
    assert_eq!(view.version(dir), Err(FsError::IsDirectory));
    assert_eq!(view.read(file, 0, 4).unwrap(), b"from");
    assert!(
        view.find_entry(dir, HOME, None, |s, _| s == "seed")
            .unwrap()
            .is_some()
    );

    // An inconsistent inode key cannot become a pin for another node.
    fs.nodes.get_mut(&file.inode).unwrap().metadata.inode = dir.inode;
    let view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(view.read(file, 0, 4), Err(FsError::Corrupted));
    assert_eq!(view.version(file), Err(FsError::Corrupted));
    assert!(
        view.find_entry(dir, HOME, None, |s, _| s == "seed")
            .unwrap()
            .is_none()
    );
    fs.nodes.get_mut(&file.inode).unwrap().metadata.inode = file.inode;
    fs.nodes.get_mut(&file.inode).unwrap().capabilities = 1;
    let view = DesktopFiles::bind(&mut fs, 1000).unwrap();
    assert_eq!(view.read(file, 0, 4), Err(FsError::PermissionDenied));
    assert_eq!(view.version(file), Err(FsError::PermissionDenied));
    assert!(
        view.find_entry(dir, HOME, None, |s, _| s == "seed")
            .unwrap()
            .is_none()
    );
}
