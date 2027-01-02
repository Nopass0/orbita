//! Hard links are additional directory names for a private regular file.
//! A lookup resolves to one stable key shared by open handles, inode IDs,
//! permission bits and mappings. Removing the primary name elects another
//! and moves the lock identity, without allocating a new file.
use super::{CWD, Machine, Result, store};
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use crate::store::Store;

const FOLLOW: u64 = 0x400;
const EMPTY: u64 = 0x1000;
const MAX_NAMES: usize = 4096;

impl Store {
    pub(in crate::runtime) fn primary<'s>(&'s self, key: &'s str) -> &'s str {
        self.hardlinks.get(key).map_or(key, String::as_str)
    }

    pub(in crate::runtime) fn names(&self, key: &str) -> u64 {
        if key.starts_with('\0') {
            return 0;
        }
        1 + self
            .hardlinks
            .values()
            .filter(|target| *target == key)
            .count() as u64
    }

    pub(crate) fn refresh_names(&mut self, key: &str) {
        if self.hardlinks.is_empty() {
            return;
        }
        let Some(file) = self.files.get(key).cloned() else {
            return;
        };
        for (alias, primary) in &self.hardlinks {
            if primary == key {
                if let Some(data) = self.files.get_mut(alias) {
                    *data = file.clone();
                } else {
                    self.files.insert(alias.clone(), file.clone());
                }
            }
        }
    }

    pub(super) fn renamed_key(&mut self, old: &str, new: &str) {
        if let Some(target) = self.hardlinks.remove(old) {
            self.hardlinks.insert(new.into(), target);
        } else {
            for target in self.hardlinks.values_mut() {
                if target == old {
                    *target = new.into();
                }
            }
        }
    }
}

impl Machine<'_> {
    pub(super) fn link_entry(&mut self, n: u64, [a, b, c, d, e, _]: [u64; 6]) -> Result<u64> {
        let (source_dir, src, dest_dir, dst, flags) = if n == 86 {
            (CWD, a, CWD, b, 0)
        } else {
            (a as i32, b, c as i32, d, e as u32 as u64)
        };
        if flags & !(FOLLOW | EMPTY) != 0 {
            return Err(22);
        }
        let from = self.vm.string(src)?;
        let to = self.vm.string(dst)?;
        if to.is_empty() || from.is_empty() && flags & EMPTY == 0 {
            return Err(2);
        }
        let old = self.key(source_dir, &from)?;
        let publish = old.starts_with('\0');
        let old = if publish {
            if !from.is_empty() || !self.fd(source_dir)?.temporary() {
                return Err(2);
            }
            // Never move anonymous data from an outer root or a
            // separate device into a different private filesystem.
            if self.family.root_owner().is_some() || self.fd(source_dir)?.path.starts_with("/dev/") {
                return Err(18);
            }
            old
        } else if flags & FOLLOW != 0 && !(from.is_empty() && self.held_link(source_dir, &old)) {
            self.resolve_file(&old)?
        } else {
            self.unfollowed(&old)?
        };
        if self.desktop_path(&old) {
            return Err(18);
        }
        if self.fs.dirs.contains(&old) {
            return Err(1);
        }
        if self.fs.links.contains_key(&old) {
            return Err(95);
        }
        if from.ends_with('/') {
            return Err(20);
        }
        let key = self.fs.primary(&old).to_owned();
        if self.fs.immutable_path(&key) { return Err(18); }
        #[cfg(all(feature = "demand-libraries", not(feature = "tools")))]
        self.fs.promote(&key)?;
        let data = self.fs.files.get(&key).cloned();
        if data.is_none() && !self.fs.blocks.contains_key(&key) {
            return Err(2);
        }
        let dest = self.unfollowed(&self.key(dest_dir, &to)?)?;
        for path in [&key, &dest] {
            if self.desktop_path(path) || path.starts_with("/dev/") || self.fs.immutable_path(path)
            {
                return Err(18);
            }
        }
        let parent = store::parent(&dest);
        if !self.fs.dirs.contains(parent) {
            return Err(2);
        }
        self.check_owner(parent, 3)?;
        if self.fs.has_file(&dest)
            || self.fs.dirs.contains(&dest)
            || self.fs.links.contains_key(&dest)
            || self.domain.contains(&dest)
            || self.fs.command(&dest).is_some()
        {
            return Err(17);
        }
        if to.ends_with('/') {
            return Err(2);
        }
        if publish {
            if !self.locks.claim_temporary(&key) {
                return Err(2);
            }
            self.move_entry(&key, &dest);
            self.changes.created(&dest, false);
            return Ok(0);
        }
        if self.fs.hardlinks.len() >= MAX_NAMES {
            return Err(31);
        }
        if let Some(data) = data {
            self.fs.files.insert(dest.clone(), data);
        }
        self.fs.hardlinks.insert(dest.clone(), key.clone());
        self.changes.attributes(&key, false);
        self.changes.created(&dest, false);
        Ok(0)
    }

    // Only the last name enters the hidden-open-file retirement path.
    pub(super) fn detach_name(&mut self, key: &str) -> bool {
        if let Some(primary) = self.fs.hardlinks.remove(key) {
            self.fs.files.remove(key);
            self.changes.detached(key, &primary, &primary);
            return true;
        }
        let Some(next) = self
            .fs
            .hardlinks
            .iter()
            .find_map(|(name, owner)| (owner == key).then(|| name.clone()))
        else {
            return false;
        };
        self.fs.hardlinks.remove(&next);
        self.changes.detached(key, key, &next);
        self.move_entry(key, &next);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(m: &mut Machine<'_>) -> u64 {
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        for (i, key) in [
            "/tmp/a", "/tmp/b", "/tmp/c", "/tmp", "/tmp/d", "/tmp/s", "b", "/tmp/a/b", "/tmp/e",
        ]
        .into_iter()
        .enumerate()
        {
            m.vm.write(p + i as u64 * 16, key.as_bytes()).unwrap();
        }
        m.fs.insert("/tmp/a", b"old".to_vec());
        p
    }

    fn identity(m: &mut Machine<'_>, nr: u64, fd_or_path: u64, at: u64) -> (u64, u64) {
        m.files(nr, [fd_or_path, at, 0, 0, 0, 0]).unwrap();
        (m.vm.word(at + 8).unwrap(), m.vm.word(at + 16).unwrap())
    }

    #[test]
    fn another_name_shares_writes_inode_and_the_last_unlink_preserves_open_handles() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let a = setup(&mut m);
        let (b, stat, bytes) = (a + 16, a + 200, a + 500);
        let original = m.files(2, [a, 2, 0, 0, 0, 0]).unwrap();
        let (inode, links) = identity(&mut m, 5, original, stat);
        assert_eq!(links, 1);
        m.files(86, [a, b, 0, 0, 0, 0]).unwrap();
        assert_eq!(identity(&mut m, 6, b, stat), (inode, 2));
        let other = m.files(2, [b, 2, 0, 0, 0, 0]).unwrap();
        m.vm.write(bytes, b"shared").unwrap();
        assert_eq!(m.files(1, [other, bytes, 6, 0, 0, 0]), Ok(6));
        assert_eq!(&m.fs.files["/tmp/a"][..], b"shared");
        assert_eq!(&m.fs.files["/tmp/b"][..], b"shared");
        m.files(87, [a, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(identity(&mut m, 5, original, stat), (inode, 1));
        assert_eq!(identity(&mut m, 4, b, stat), (inode, 1));
        assert_eq!(m.files(0, [original, bytes + 8, 6, 0, 0, 0]), Ok(6));
        assert_eq!(
            m.vm.word(bytes + 8).unwrap(),
            u64::from_le_bytes(*b"shared\0\0")
        );
        m.files(87, [b, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(identity(&mut m, 5, other, stat), (inode, 0));
        m.files(2, [a, 66, 0o600, 0, 0, 0]).unwrap();
        assert_ne!(identity(&mut m, 4, a, stat).0, inode);
        assert_eq!(identity(&mut m, 5, original, stat), (inode, 0));
    }

    #[test]
    fn rename_both_sides_and_replace_another_group_in_place() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let a = setup(&mut m);
        let (b, c, d, e, stat) = (a + 16, a + 32, a + 64, a + 128, a + 200);
        m.files(86, [a, b, 0, 0, 0, 0]).unwrap();
        m.files(82, [a, b, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(316, [CWD as u64, a, CWD as u64, b, 1, 0]), Err(17));
        let (inode, n) = identity(&mut m, 4, a, stat);
        assert_eq!(n, 2);
        m.files(82, [a, c, 0, 0, 0, 0]).unwrap();
        assert_eq!(identity(&mut m, 4, b, stat), (inode, 2));
        m.files(82, [b, d, 0, 0, 0, 0]).unwrap();
        m.fs.insert("/tmp/a", b"new".to_vec());
        m.files(86, [a, e, 0, 0, 0, 0]).unwrap();
        m.files(82, [a, c, 0, 0, 0, 0]).unwrap();
        assert_eq!(identity(&mut m, 4, d, stat), (inode, 1));
        assert_eq!(identity(&mut m, 4, e, stat), identity(&mut m, 4, c, stat));
        assert_eq!(&m.fs.file("/tmp/d").unwrap()[..], b"old");
        assert_eq!(&m.fs.file("/tmp/c").unwrap()[..], b"new");
        m.files(87, [e, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(identity(&mut m, 4, c, stat).1, 1);
    }

    #[test]
    fn linkat_honors_dirfd_flags_and_symlink_semantics() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let a = setup(&mut m);
        let (b, c, tmp, d, s, relative, nested) =
            (a + 16, a + 32, a + 48, a + 64, a + 80, a + 96, a + 112);
        let dir = m.files(2, [tmp, 0, 0, 0, 0, 0]).unwrap();
        let fd = m.files(2, [a, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(86, [tmp, b, 0, 0, 0, 0]), Err(1));
        assert_eq!(m.files(86, [a, nested, 0, 0, 0, 0]), Err(20));
        assert_eq!(m.files(265, [fd, a + 400, dir, relative, 0, 0]), Err(2));
        assert_eq!(
            m.files(265, [fd, a + 400, dir, relative, 0x100, 0]),
            Err(22)
        );
        m.files(265, [fd, a + 400, dir, relative, EMPTY, 0])
            .unwrap();
        assert_eq!(m.files(86, [a, b, 0, 0, 0, 0]), Err(17));
        m.files(88, [b, s, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(86, [s, c, 0, 0, 0, 0]), Err(95));
        m.files(265, [dir, s, dir, c, FOLLOW, 0]).unwrap();
        m.files(86, [c, d, 0, 0, 0, 0]).unwrap();
        assert_eq!(identity(&mut m, 5, fd, a + 200).1, 4);
        assert_eq!(m.fs.resolve("/tmp/s").unwrap(), "/tmp/a");
        assert_eq!(m.fs.resolve("/tmp/d").unwrap(), "/tmp/a");
        m.fs.modes.insert("/tmp".into(), 0o500);
        assert_eq!(m.files(86, [a, a + 128, 0, 0, 0, 0]), Err(13));
    }
}
