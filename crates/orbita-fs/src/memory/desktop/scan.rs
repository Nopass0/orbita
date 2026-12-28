//! A stopped foreground caller may borrow one native name and metadata.
//! No iterator, volume reference, or copy of the directory escapes the call.
use super::*;
use core::ops::Bound::{Excluded, Unbounded};

impl DesktopFiles<'_> {
    pub(super) fn listed(
        &self,
        parent: InodeId,
        name: &str,
        child: InodeId,
    ) -> Option<InodeMetadata> {
        self.name(parent, name).ok()?;
        let node = self.fs.node(child).ok()?;
        if node.parent != Some(parent) {
            return None;
        }
        self.metadata(child, node).ok()
    }

    /// Find the next visible child in native key order, strictly after the
    /// previous name. Recheck the login, directory identity, traversal and
    /// listing rights at each call, including after a rename or ACL change.
    pub fn find_entry(
        &self,
        file: DesktopHandle,
        path: &str,
        after: Option<&str>,
        mut accept: impl FnMut(&str, &InodeMetadata) -> bool,
    ) -> Result<Option<(&str, InodeMetadata)>, FsError> {
        if !file.access.read || !file.directory {
            return Err(FsError::InvalidHandle);
        }
        let (node, _) = self.checked_node(file)?;
        if self.lookup(path, AccessRequest::LIST)?.inode != file.inode {
            return Err(FsError::InvalidHandle);
        }
        let MemoryNodeData::Directory(children) = &node.data else {
            return Err(FsError::NotDirectory);
        };
        let start = after.map_or(Unbounded, Excluded);
        for (name, &child) in children.range::<str, _>((start, Unbounded)) {
            if let Some(meta) = self.listed(file.inode, name, child)
                && accept(name, &meta)
            {
                return Ok(Some((name, meta)));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::workspace;
    use super::*;
    const SUB: &str = "/home/user/sub";

    fn open(fs: &mut MemoryVolume, path: &str) -> DesktopHandle {
        DesktopFiles::bind(fs, 1000)
            .unwrap()
            .open(path, AccessRequest::READ, None, false, false, true)
            .unwrap()
    }

    #[test]
    fn native_search_skips_internal_and_aliased_names_before_the_filter() {
        let mut fs = workspace();
        fs.create_file_path("/home/user/.orbita-config", b"private")
            .unwrap();
        fs.create_file_path("/home/user/.browser-engine", b"private")
            .unwrap();
        fs.create_file_path("/home/user/alpha", b"another").unwrap();
        fs.create_hard_link_path("/home/user/alpha", "/home/user/alias")
            .unwrap();
        let dir = open(&mut fs, HOME);
        let view = DesktopFiles::bind(&mut fs, 1000).unwrap();
        let mut visits = 0;
        let item = view
            .find_entry(dir, HOME, None, |name, _| {
                assert_eq!(name, "seed");
                visits += 1;
                true
            })
            .unwrap()
            .unwrap();
        assert_eq!(visits, 1);
        assert_eq!(item.1.size_bytes, 10);
        let next = view
            .find_entry(dir, HOME, Some(item.0), |name, _| {
                assert_eq!(name, "sub");
                true
            })
            .unwrap()
            .unwrap();
        assert!(next.1.is_directory());
        assert_eq!(
            view.find_entry(dir, HOME, Some(next.0), |_, _| panic!()),
            Ok(None)
        );
        assert_eq!(view.entries(dir).unwrap().len(), 2);
    }

    #[test]
    fn a_search_rejects_another_mount_a_replaced_directory_and_revoked_access() {
        let mut fs = workspace();
        let dir = open(&mut fs, SUB);
        let mut second = workspace();
        let denied = |fs: &mut MemoryVolume| {
            DesktopFiles::bind(fs, 1000)
                .unwrap()
                .find_entry(dir, SUB, None, |_, _| panic!())
                .unwrap_err()
        };
        assert_eq!(denied(&mut second), FsError::InvalidHandle);
        for mode in [0o444, 0o111] {
            fs.set_permissions_path(SUB, InodePermissions(mode))
                .unwrap();
            assert_eq!(denied(&mut fs), FsError::PermissionDenied);
        }
        fs.set_permissions_path(SUB, InodePermissions(0o755))
            .unwrap();
        fs.rename_path(SUB, "/home/user/moved").unwrap();
        fs.create_dir_all(SUB).unwrap();
        fs.create_file_path("/home/user/sub/foreign", b"new")
            .unwrap();
        assert_eq!(denied(&mut fs), FsError::InvalidHandle);
    }
}
