//! Atomic path operations within a single in-memory ELF invocation.
//! Resolve both parents, validate the entire move, then change the keys.
//! The payloads stay in their original Rc buffers during a directory rename.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{CWD, Machine, Result, store};

fn reroot(path: &mut String, from: &str, to: &str) {
    if path == from
        || path
            .strip_prefix(from)
            .is_some_and(|tail| tail.starts_with('/'))
    {
        path.replace_range(..from.len(), to);
    }
}

impl Machine<'_> {
    pub(super) fn move_entry(&mut self, from: &str, to: &str) {
        #[cfg(all(feature = "demand-libraries", not(feature = "tools")))]
        if let Some(file) = self.fs.pending.files.remove(from) {
            self.fs.pending.files.insert(to.into(), file);
        }
        if let Some(data) = self.fs.blocks.remove(from) {
            self.fs.blocks.insert(to.into(), data);
        } else if let Some(data) = self.fs.files.remove(from) {
            self.fs.files.insert(to.into(), data);
        } else if self.fs.dirs.remove(from) {
            self.fs.dirs.insert(to.into());
        } else if let Some(target) = self.fs.links.remove(from) {
            self.fs.links.insert(to.into(), target);
        }
        if let Some(mode) = self.fs.modes.remove(from) {
            self.fs.modes.insert(to.into(), mode);
        }
        if let Some(times) = self.fs.times.remove(from) {
            self.fs.times.insert(to.into(), times);
        }
        self.fs.renamed_key(from, to);
        self.locks.rebind(from, to);
    }

    pub(super) fn unlink_entry(&mut self, key: &str) {
        if self.detach_name(key) {
            return;
        }
        self.changes.deleted(key, self.fs.dirs.contains(key));
        self.locks.collect(&mut self.fs, false);
        if let Some(hidden) = self.locks.retire(key) {
            self.move_entry(key, &hidden);
        } else {
            #[cfg(all(feature = "demand-libraries", not(feature = "tools")))]
            self.fs.pending.files.remove(key);
            self.fs.blocks.remove(key);
            self.fs.files.remove(key);
            self.fs.dirs.remove(key);
            self.fs.links.remove(key);
            self.fs.modes.remove(key);
            self.fs.times.remove(key);
        }
    }

    fn children(&self, prefix: &str) -> impl Iterator<Item = &String> {
        let start = prefix.to_owned();
        self.fs
            .dirs
            .range(start.clone()..)
            .take_while(move |key| key.starts_with(&start))
            .chain(
                self.fs.under(prefix),
            )
            .chain(
                self.fs
                    .links
                    .range(prefix.to_owned()..)
                    .map(|(key, _)| key)
                    .take_while(move |key| key.starts_with(prefix)),
            )
    }

    fn move_path(&self, fd: i32, ptr: u64) -> Result<(String, bool)> {
        let raw = self.vm.string(ptr)?;
        if raw.is_empty() {
            return Err(2);
        }
        if matches!(
            raw.trim_end_matches('/').rsplit('/').next(),
            Some("." | "..")
        ) {
            return Err(16);
        }
        let key = self.unfollowed(&self.key(fd, &raw)?)?;
        if key == "/"
            || self.desktop_files.is_some() && matches!(key.as_str(), "/home" | "/home/user")
            || self.fs.immutable_path(&key)
            || key.starts_with("/dev/")
            || key == "/dev"
            || self.domain.contains(&key)
        {
            return Err(16);
        }
        let dir = store::parent(&key);
        if !self.is_directory(dir) {
            return Err(2);
        }
        self.check_owner(dir, 3)?;
        Ok((key, raw.ends_with('/')))
    }

    pub(super) fn rename_at(
        &mut self,
        call: u64,
        a: u64,
        b: u64,
        c: u64,
        d: u64,
        e: u64,
    ) -> Result<u64> {
        let flags = if call == 316 { e as u32 } else { 0 };
        // RENAME_NOREPLACE. Exchange and whiteout are not implemented.
        if flags & !1 != 0 {
            return Err(22);
        }
        let (src, old, dst, new) = if call == 82 {
            (CWD, a, CWD, b)
        } else {
            (a as i32, b, c as i32, d)
        };
        let (from, old_slash) = self.move_path(src, old)?;
        let (to, new_slash) = self.move_path(dst, new)?;
        if self.desktop_path(&from) || self.desktop_path(&to) {
            if !self.desktop_path(&from) || !self.desktop_path(&to) {
                return Err(18);
            }
            let source = self.desktop_lookup(&from, 0)?;
            let directory = source.is_directory();
            if !directory && (old_slash || new_slash) {
                return Err(20);
            }
            if from == to {
                return if flags == 1 { Err(17) } else { Ok(0) };
            }
            let view = self.desktop_files.as_mut().ok_or(2)?;
            if directory {
                view.rename(&from, &to).map_err(super::desktop::errno)?;
            } else {
                let replaced = view.lookup(&to, orbita_fs::AccessRequest::NONE).is_ok();
                view.rename_posix(&from, &to, flags == 0)
                    .map_err(super::desktop::errno)?;
                if replaced {
                    self.changes.replaced(&to);
                    self.locks.unlink(&to);
                }
            }
            self.changes.moved(&from, &to, directory);
            self.locks.check_desktop_inode(&from, source.inode);
            self.locks.rebind(&from, &to);
            if directory {
                self.locks.rebind_below(&from, &to);
                reroot(&mut self.cwd, &from, &to);
                for path in self.family.parked_dirs() {
                    reroot(path, &from, &to);
                }
            }
            return Ok(0);
        }
        let directory = self.fs.dirs.contains(&from);
        if !directory && !self.fs.has_file(&from) && !self.fs.links.contains_key(&from) {
            return Err(2);
        }
        if !directory && (old_slash || new_slash) {
            return Err(20);
        }
        let dest_dir = self.fs.dirs.contains(&to);
        let exists = dest_dir || self.fs.has_file(&to) || self.fs.links.contains_key(&to);
        if flags == 1 && exists {
            return Err(17);
        }
        if self.fs.primary(&from) == self.fs.primary(&to) {
            return Ok(0);
        }
        if exists && directory != dest_dir {
            return Err(if dest_dir { 21 } else { 20 });
        }
        if dest_dir {
            let prefix = format!("{to}/");
            if self.children(&prefix).next().is_some()
                || self.domain.paths().any(|key| key.starts_with(&prefix))
            {
                return Err(39);
            }
            if self.cwd == to || self.family.parked_dirs().any(|path| *path == to) {
                return Err(16);
            }
        }
        let mut moves = Vec::new();
        if directory {
            let prefix = format!("{from}/");
            if to.starts_with(&prefix) {
                return Err(22);
            }
            if self.domain.paths().any(|key| key.starts_with(&prefix)) {
                return Err(16);
            }
            for child in self.children(&prefix) {
                let tail = &child[from.len()..];
                if to.len() + tail.len() > 4096 {
                    return Err(36);
                }
                moves.push((child.clone(), format!("{to}{tail}")));
            }
        }
        if exists {
            self.unlink_entry(&to);
        }
        self.changes.moved(&from, &to, directory);
        self.move_entry(&from, &to);
        for (old, new) in moves {
            self.move_entry(&old, &new);
        }
        if directory {
            reroot(&mut self.cwd, &from, &to);
            for path in self.family.parked_dirs() {
                reroot(path, &from, &to);
            }
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    #[test]
    fn cargo_directory_promotion_moves_parent_links_permissions_fds_and_cwd() {
        let mut root = Store::new();
        root.insert("/home/target.temp/debug/file", vec![3; 7]);
        root.modes
            .insert("/home/target.temp/debug/file".into(), 0o600);
        root.links
            .insert("/home/target.temp/ptr".into(), "debug/file".into());
        root.links.insert("/h".into(), "/home".into());
        let mut m = Machine::new(&mut root, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/h/target.temp\0").unwrap();
        m.vm.write(p + 64, b"/home/target\0").unwrap();
        m.vm.write(p + 128, b"debug/file\0").unwrap();
        let dir = m.files(2, [p, 65536, 0, 0, 0, 0]).unwrap();
        let file = m.files(257, [dir, p + 128, 2, 0, 0, 0]).unwrap();
        m.files(5, [file, p + 256, 0, 0, 0, 0]).unwrap();
        let inode = m.vm.word(p + 264).unwrap();
        m.cwd = "/home/target.temp/debug".into();
        assert_eq!(m.files(82, [p, p + 64, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.cwd, "/home/target/debug");
        assert!(!m.fs.dirs.contains("/home/target.temp"));
        assert_eq!(m.fs.file("/home/target/ptr").unwrap().as_slice(), [3; 7]);
        let alias = m.files(257, [dir, p + 128, 2, 0, 0, 0]).unwrap();
        m.files(5, [alias, p + 256, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.vm.word(p + 264).unwrap(), inode);
        assert_eq!(m.vm.word(p + 280).unwrap() as u16, 0o100600);
        m.files(77, [file, 3, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.file_data(alias as i32).unwrap().len(), 3);
        assert_eq!(m.files(81, [dir, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.cwd, "/home/target");
    }

    #[test]
    fn replacing_an_open_target_preserves_both_files_and_locks_until_close() {
        let mut root = Store::new();
        root.insert("/home/a", vec![1]);
        root.insert("/home/b", vec![2]);
        let mut m = Machine::new(&mut root, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"a\0b\0").unwrap();
        let src = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
        let dst = m.files(2, [p + 2, 2, 0, 0, 0, 0]).unwrap();
        let copy = m.files(32, [dst, 0, 0, 0, 0, 0]).unwrap();
        m.files(73, [src, 2, 0, 0, 0, 0]).unwrap();
        let at = CWD as u64;
        assert_eq!(m.files(316, [at, p, at, p + 2, 1, 0]), Err(17));
        assert_eq!(m.files(316, [at, p, at, p + 2, 2, 0]), Err(22));
        assert_eq!(m.files(264, [at, p, at, p + 2, 0, 0]), Ok(0));
        let current = m.files(2, [p + 2, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(73, [current, 6, 0, 0, 0, 0]), Err(11));
        assert_eq!(m.files(73, [dst, 6, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(5, [dst, p + 64, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(p + 80).unwrap(), 0);
        m.files(3, [dst, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.file_data(copy as i32).unwrap().as_slice(), [2]);
        assert_eq!(m.file_data(current as i32).unwrap().as_slice(), [1]);
        m.files(3, [copy, 0, 0, 0, 0, 0]).unwrap();
        assert!(m.fs.files.keys().all(|path| path.starts_with('/')));
        m.files(87, [p + 2, 0, 0, 0, 0, 0]).unwrap();
        m.files(2, [p + 2, 66, 0o600, 0, 0, 0]).unwrap();
        assert_eq!(m.file_data(src as i32).unwrap().as_slice(), [1]);
        assert!(m.fs.file("/home/b").unwrap().is_empty());
    }

    #[test]
    fn invalid_moves_leave_the_tree_intact_and_final_symlinks_are_moved_as_links() {
        let mut root = Store::new();
        root.insert("/home/dir/item", vec![42]);
        root.insert("/home/other/item", vec![7]);
        root.links.insert("/home/link".into(), "missing".into());
        let mut m = Machine::new(&mut root, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        for (a, b, err) in [
            ("dir", "dir/sub", 22),
            ("dir", "other", 39),
            ("dir", "other/item", 20),
            ("dir/item", "other", 21),
            ("/", "new", 16),
            ("dir/.", "new", 16),
            ("absent", "new", 2),
            ("dir/item", "absent/new", 2),
            ("dir/item/", "new", 20),
        ] {
            m.vm.write(p, format!("{a}\0").as_bytes()).unwrap();
            m.vm.write(p + 64, format!("{b}\0").as_bytes()).unwrap();
            assert_eq!(m.files(82, [p, p + 64, 0, 0, 0, 0]), Err(err), "{a} -> {b}");
        }
        assert_eq!(m.fs.file("/home/dir/item").unwrap().as_slice(), [42]);
        assert_eq!(m.fs.file("/home/other/item").unwrap().as_slice(), [7]);
        m.vm.write(p, b"link\0moved\0").unwrap();
        assert_eq!(m.files(82, [p, p + 5, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.fs.links.get("/home/moved").unwrap(), "missing");
        assert!(!m.fs.links.contains_key("/home/link"));
    }
}
