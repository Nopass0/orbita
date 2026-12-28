//! An explicit grant to an existing, literal directory of the current login.
//! A stopped program owns no reference to the volume or to any live file.
use super::*;

/// A directory chosen by the desktop, scoped to one login on one volume.
/// Neither a guest path nor the program's UID can redirect this grant.
pub struct DesktopGrant {
    uid: u32,
    epoch: (usize, u64),
    home: InodeId,
    folder: InodeId,
    path: String,
}

impl DesktopGrant {
    /// Select a pre-existing directory within the logged-in home. The path
    /// is literal and canonical. No normalization, link following or creation
    /// is permitted, including when the whole home is explicitly selected.
    pub fn select(fs: &mut MemoryVolume, uid: u32, path: &str) -> Result<Self, FsError> {
        let current = DesktopFiles::bind(fs, uid)?;
        let folder = current.lookup(path, AccessRequest::EXECUTE)?;
        if !folder.is_directory() {
            return Err(FsError::NotDirectory);
        }
        let mut name = String::new();
        name.try_reserve_exact(path.len())
            .map_err(|_| FsError::NoSpace)?;
        name.push_str(path);
        Ok(Self {
            uid,
            epoch: current.fs.desktop_epoch(),
            home: current.root,
            folder: folder.inode,
            path: name,
        })
    }

    /// Lend this exact directory as the application's virtual `/home/user`
    /// for one scheduler slice. Recheck the complete path and traversal rights.
    /// A move or replacement never widens access to a parent or a new inode.
    pub fn bind<'a>(&self, fs: &'a mut MemoryVolume) -> Result<DesktopFiles<'a>, FsError> {
        if self.epoch != fs.desktop_epoch() {
            return Err(FsError::PermissionDenied);
        }
        let mut current = DesktopFiles::bind(fs, self.uid)?;
        if self.home != current.root {
            return Err(FsError::PermissionDenied);
        }
        let folder = current.lookup(&self.path, AccessRequest::EXECUTE)?;
        if self.folder != folder.inode || !folder.is_directory() {
            return Err(FsError::PermissionDenied);
        }
        current.root = self.folder;
        Ok(current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desktop() -> MemoryVolume {
        let mut fs = MemoryVolume::new(
            VolumeId(1),
            BlockSize(512),
            512,
            FsCapabilities {
                block_size: BlockSize(512),
                features: &[],
            },
        );
        fs.create_dir_all("/home/user/window/docs").unwrap();
        fs.create_dir_all("/home/user/.orbita-settings").unwrap();
        fs.create_dir_all("/home/user/.browser-engine").unwrap();
        fs.create_file_path("/home/user/private", b"outside")
            .unwrap();
        fs.create_file_path("/home/user/window/data", b"first")
            .unwrap();
        fs
    }

    #[test]
    fn selected_directory_keeps_only_its_own_descriptors_across_slices() {
        let mut fs = desktop();
        let app = DesktopGrant::select(&mut fs, 1000, "/home/user/window").unwrap();
        let other = DesktopGrant::select(&mut fs, 1000, "/home/user").unwrap();
        let file = {
            let mut tick = app.bind(&mut fs).unwrap();
            assert_eq!(
                tick.lookup("/home/user/private", AccessRequest::READ),
                Err(FsError::NotFound)
            );
            let file = tick
                .open(
                    "/home/user/data",
                    AccessRequest::READ_WRITE,
                    None,
                    false,
                    false,
                    false,
                )
                .unwrap();
            assert_eq!(tick.write(file, None, b"-app"), Ok(9));
            assert!(tick.remove("/home/user", true).is_err());
            assert!(
                tick.rename("/home/user/data", "/home/user/../private")
                    .is_err()
            );
            assert!(tick.rename("/home/user", "/home/user/docs").is_err());
            file
        };
        assert_eq!(
            fs.read_file_path("/home/user/window/data").unwrap(),
            b"first-app"
        );
        assert_eq!(
            other.bind(&mut fs).unwrap().read(file, 0, 1),
            Err(FsError::InvalidHandle)
        );
        fs.rename_path("/home/user/window/data", "/home/user/window/docs/next")
            .unwrap();
        let mut tick = app.bind(&mut fs).unwrap();
        assert_eq!(tick.read(file, 0, 100), Ok(&b"first-app"[..]));
        tick.chmod(file, 0o600).unwrap();
        tick.rename("/home/user/docs/next", "/home/user/new")
            .unwrap();
        tick.mkdir("/home/user/nested", 0o700).unwrap();
        tick.remove("/home/user/nested", true).unwrap();
        assert_eq!(
            fs.stat_path("/home/user/window/new").unwrap().permissions.0,
            0o600
        );
        fs.rename_path("/home/user/window/new", "/home/user/moved")
            .unwrap();
        let mut tick = app.bind(&mut fs).unwrap();
        assert!(tick.read(file, 0, 1).is_err());
        assert!(tick.write(file, None, b"bad").is_err());
        assert_eq!(fs.read_file_path("/home/user/private").unwrap(), b"outside");
        assert_eq!(fs.read_file_path("/home/user/moved").unwrap(), b"first-app");
    }

    #[test]
    fn no_substitution_on_rename_replacement_chmod_or_symlink() {
        let mut fs = desktop();
        let app = DesktopGrant::select(&mut fs, 1000, "/home/user/window/docs").unwrap();
        fs.set_permissions_path("/home/user/window", InodePermissions(0o600))
            .unwrap();
        assert!(app.bind(&mut fs).is_err());
        fs.set_permissions_path("/home/user/window", InodePermissions(0o700))
            .unwrap();
        fs.rename_path("/home/user/window", "/home/user/moved")
            .unwrap();
        assert!(app.bind(&mut fs).is_err());
        fs.create_dir_all("/home/user/window/docs").unwrap();
        assert!(app.bind(&mut fs).is_err());
        fs.remove_path("/home/user/window/docs").unwrap();
        fs.remove_path("/home/user/window").unwrap();
        fs.create_symlink_path("/home/user/window", "/home/user/moved")
            .unwrap();
        assert!(app.bind(&mut fs).is_err());
        for path in [
            "/home/user/window",
            "/home/user/window/docs",
            "/home/user/.orbita-settings",
            "/home/user/.browser-engine",
            "/home/user/moved/..",
            "/home/user/./moved",
            "/home/user//moved",
            "/home/user/private",
            "/home/user/missing",
            "/home/user2",
            "/home",
            "/home/user/../user",
        ] {
            assert!(DesktopGrant::select(&mut fs, 1000, path).is_err(), "{path}");
        }
        assert!(!fs.try_exists("/home/user/missing").unwrap());
    }

    #[test]
    fn volume_login_and_same_uid_relogin_revoke_all_old_grants() {
        let mut fs = desktop();
        let path = "/home/user/window";
        let first = DesktopGrant::select(&mut fs, 1000, path).unwrap();
        assert!(first.bind(&mut desktop()).is_err());
        assert!(DesktopGrant::select(&mut fs, 1001, path).is_err());
        fs.select_desktop_home(1000, [0; 16], true).unwrap();
        assert!(first.bind(&mut fs).is_err());
        let second = DesktopGrant::select(&mut fs, 1000, path).unwrap();
        fs.select_desktop_home(1000, [0; 16], false).unwrap();
        assert!(second.bind(&mut fs).is_err());
        let third = DesktopGrant::select(&mut fs, 1000, path).unwrap();
        fs.select_desktop_home(1001, [1; 16], true).unwrap();
        assert!(third.bind(&mut fs).is_err());
        let last = DesktopGrant::select(&mut fs, 1001, "/home/user").unwrap();
        fs.leave_desktop_home();
        assert!(last.bind(&mut fs).is_err());
        assert!(third.bind(&mut fs).is_err());
    }
}
