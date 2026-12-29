//! Data times belong to the selected inode, independent of its name.
//! Only the trusted system caller supplies the current clock reading.
use super::*;
use crate::FileTimes;

fn updated(previous: FileTimes, now_ns: i64, chosen: Option<[Option<i64>; 2]>) -> FileTimes {
    let [access, modify] = chosen.unwrap_or([Some(now_ns); 2]);
    if access.is_none() && modify.is_none() {
        return previous;
    }
    FileTimes {
        accessed_ns: access.or(previous.accessed_ns),
        modified_ns: modify.or(previous.modified_ns),
        changed_ns: now_ns,
    }
}

impl DesktopFiles<'_> {
    /// None touches both times with the system clock and allows a writable
    /// non-owner. An explicit pair requires ownership. None inside a pair
    /// leaves that field unchanged. Validate the live path before mutation.
    pub fn set_times(
        &mut self,
        file: DesktopHandle,
        now_ns: i64,
        chosen: Option<[Option<i64>; 2]>,
    ) -> Result<(), FsError> {
        let meta = self.stat(file)?;
        if meta.uid != self.uid {
            if chosen.is_some() {
                return Err(FsError::PermissionDenied);
            }
            self.authorize(meta.inode, AccessRequest::WRITE)?;
        }
        self.fs.set_times_inode(meta.inode, now_ns, chosen)
    }
}

impl MemoryVolume {
    /// Set timestamps on a resolved inode in a private volume. A shared
    /// desktop must bind a DesktopFiles view and check ownership first.
    pub fn set_times_inode(
        &mut self,
        inode: InodeId,
        now_ns: i64,
        chosen: Option<[Option<i64>; 2]>,
    ) -> Result<(), FsError> {
        self.session_access(inode, true)?;
        let node = self.nodes.get_mut(&inode).ok_or(FsError::NotFound)?;
        let times = updated(node.metadata.times, now_ns, chosen);
        if times != node.metadata.times {
            self.revision = self.revision.wrapping_add(1);
            // The mirror compares dates independently. Changing only
            // dates must not invalidate a confirmed version of the data.
            node.metadata.times = times;
        }
        Ok(())
    }
}

impl DesktopDescription {
    /// Change a held description even after unlink. Never consult a new
    /// object at the same name. Orphans do not participate in the mirror.
    pub fn set_times(
        &self,
        view: &mut DesktopFiles<'_>,
        now_ns: i64,
        chosen: Option<[Option<i64>; 2]>,
    ) -> Result<(), FsError> {
        if !self.is_deleted() {
            return view.set_times(self.handle, now_ns, chosen);
        }
        let index = view.orphan_index(self)?;
        let meta = view.present(view.fs.desktop_orphans[index].node.metadata);
        if meta.uid != view.uid {
            if chosen.is_some() {
                return Err(FsError::PermissionDenied);
            }
            self.check_access(view, AccessRequest::WRITE)?;
        }
        let times = updated(meta.times, now_ns, chosen);
        if times != meta.times {
            let node = &mut view.fs.desktop_orphans[index].node;
            node.metadata.times = times;
            node.metadata.generation = node.metadata.generation.wrapping_add(1);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AccessRequest as A;
    use crate::memory::desktop::tests::workspace;

    const FILE: &str = "/home/user/seed";

    #[test]
    fn pre_epoch_and_boundary_dates_have_nonnegative_fractions() {
        for t in [i64::MIN, -1_000_000_001, -1, 0, 123, i64::MAX] {
            let times = FileTimes {
                accessed_ns: Some(t),
                ..FileTimes::default()
            };
            let [s, n] = times.parts()[0];
            assert!((0..1_000_000_000).contains(&n));
            assert_eq!(FileTimes::compose(s, n as u64), Some(t));
        }
        assert_eq!(FileTimes::compose(-9_223_372_037, 145_224_191), None);
        assert_eq!(FileTimes::compose(9_223_372_036, 854_775_808), None);
        assert_eq!(FileTimes::compose(0, 1_000_000_000), None);
    }

    #[test]
    fn only_visible_orphan_changes_observe_the_same_clock() {
        let mut fs = workspace();
        fs.set_file_clock(|| Some(151));
        let mut view = DesktopFiles::bind(&mut fs, 1000).unwrap();
        let file = view.open_description(FILE, A::WRITE, None, false, false, false).unwrap();
        view.unlink_file(FILE).unwrap();
        file.set_times(&mut view, 12, Some([Some(-1), Some(4)])).unwrap();
        file.allocate(&mut view, 1024, true).unwrap();
        file.write(&mut view, None, b"").unwrap();
        assert_eq!(file.stat(&view).unwrap().times.modified_ns, Some(4));
        file.write(&mut view, Some(0), b"x").unwrap();
        let times = file.stat(&view).unwrap().times;
        assert_eq!(times.accessed_ns, Some(-1));
        assert_eq!(times.modified_ns, Some(151));
        assert_eq!(times.changed_ns, 151);
        file.set_times(&mut view, 20, None).unwrap();
        file.resize(&mut view, 2).unwrap();
        assert_eq!(file.stat(&view).unwrap().times.modified_ns, Some(151));
    }

    #[test]
    fn only_the_target_metadata_changes_even_after_an_unlink_and_recreate() {
        let mut fs = workspace();
        let original = fs.file_version(FILE).unwrap();
        let before = fs.revision();
        let mut v = DesktopFiles::bind(&mut fs, 1000).unwrap();
        let f = v
            .open_description(FILE, A::READ, None, false, false, false)
            .unwrap();
        f.chmod(&mut v, 0o400).unwrap();
        f.set_times(&mut v, 19, Some([Some(-99), Some(13)]))
            .unwrap();
        let modified = f.stat(&v).unwrap();
        assert_ne!(before, modified.generation);
        assert_eq!(
            modified.times,
            FileTimes {
                accessed_ns: Some(-99),
                modified_ns: Some(13),
                changed_ns: 19
            }
        );
        f.set_times(&mut v, 20, Some([None; 2])).unwrap();
        assert_eq!(f.stat(&v).unwrap(), modified);
        assert!(Arc::ptr_eq(&original, &v.version(f.handle()).unwrap()));
        v.rename(FILE, "/home/user/sub/moved").unwrap();
        assert_eq!(f.stat(&v).unwrap().times, modified.times);
        v.unlink_file("/home/user/sub/moved").unwrap();
        let other = v
            .open(FILE, A::WRITE, Some(0o600), true, false, false)
            .unwrap();
        let state = v.stat(other).unwrap();
        f.set_times(&mut v, 42, Some([None, Some(25)])).unwrap();
        assert_eq!(
            f.stat(&v).unwrap().times,
            FileTimes {
                accessed_ns: Some(-99),
                modified_ns: Some(25),
                changed_ns: 42
            }
        );
        assert_eq!(v.stat(other).unwrap(), state);
        assert_eq!(f.read(&v, 0, 16).unwrap(), b"from-shell");
    }

    #[test]
    fn only_the_owner_can_choose_values_even_when_another_user_can_write() {
        let mut fs = workspace();
        let id = fs.stat_path(FILE).unwrap().inode;
        let meta = &mut fs.nodes.get_mut(&id).unwrap().metadata;
        meta.uid = 2001;
        meta.gid = 2001;
        meta.permissions = InodePermissions(0o666);
        let mut v = DesktopFiles::bind(&mut fs, 1000).unwrap();
        let h = v.open(FILE, A::NONE, None, false, false, false).unwrap();
        v.set_times(h, 37, None).unwrap();
        let before = v.stat(h).unwrap();
        assert_eq!(before.times.parts(), [[0, 37]; 3]);
        assert_eq!(
            v.set_times(h, 45, Some([Some(8), None])),
            Err(FsError::PermissionDenied)
        );
        assert_eq!(v.stat(h).unwrap(), before);
        v.fs.set_permissions_inode(id, InodePermissions(0o444))
            .unwrap();
        assert_eq!(v.set_times(h, 50, None), Err(FsError::PermissionDenied));
        assert_eq!(v.stat(h).unwrap().times, before.times);
    }
}
