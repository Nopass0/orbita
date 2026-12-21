//! Incremental RAM-to-disk writeback for a desktop with a single disk owner.
//! Only paths are queued. The sink borrows bytes for the duration of one step.
use crate::{InodeId, MemoryVolume};
use alloc::{collections::BTreeMap, format, string::String, vec::Vec};

/// Remembers successfully persisted versions. A failure is retried on the
/// next pass. Removal and symbolic link traversal are outside this mirror.
#[derive(Default)]
pub struct RamMirror {
    revision: Option<u64>,
    saved: BTreeMap<String, (InodeId, u64)>,
    pending: Vec<String>,
}

impl RamMirror {
    /// Mark a newly created, reproducible seed as already backed by the
    /// installation image. Call only before the first pass and before edits.
    /// Subsequent writes, including replacement by a new inode, sync normally.
    pub fn seed(&mut self, fs: &MemoryVolume, path: &str) {
        if self.revision.is_some() || self.pending() { return; }
        if let Ok(m) = fs.stat_path_nofollow(path) && m.is_file() {
            self.saved.insert(path.into(), (m.inode, m.generation));
        }
    }

    /// Schedule a pass if a previous pass completed and RAM may have changed.
    /// The caller supplies disjoint absolute directory roots and a path filter.
    pub fn begin(&mut self, fs: &MemoryVolume, roots: &[&str], include: fn(&str) -> bool) {
        if self.pending() || self.revision == Some(fs.revision()) {
            return;
        }
        self.revision = Some(fs.revision());
        self.saved.retain(|path, _| fs.stat_path(path).is_ok());
        let mut dirs: Vec<String> = roots.iter().map(|&s| s.into()).collect();
        while let Some(dir) = dirs.pop() {
            let Ok(list) = fs.list_path(&dir) else {
                continue;
            };
            for entry in list.entries {
                let path = format!("{}/{}", dir.trim_end_matches('/'), entry.name);
                if !include(&path) {
                    continue;
                }
                let m = entry.metadata;
                if m.is_directory() {
                    dirs.push(path);
                } else if m.is_file() && self.saved.get(&path) != Some(&(m.inode, m.generation)) {
                    self.pending.push(path);
                }
            }
        }
    }

    /// Whether the next step may require disk access.
    pub fn pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Submit at most one current file, skipping stale or deleted paths.
    /// Return true from the sink only if the destination matches the bytes.
    pub fn step(&mut self, fs: &MemoryVolume, sink: impl FnOnce(&str, &[u8]) -> bool) {
        let Some(path) = self.pending.pop() else {
            return;
        };
        let Ok(m) = fs.stat_path_nofollow(&path) else {
            return;
        };
        if !m.is_file() {
            return;
        }
        let Ok(data) = fs.regular_file_range(m.inode, 0, usize::MAX) else {
            return;
        };
        if sink(&path, data) {
            self.saved.insert(path, (m.inode, m.generation));
        } else {
            self.revision = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BlockSize, FsCapabilities, VolumeId};

    fn volume() -> MemoryVolume {
        let mut fs = MemoryVolume::new(
            VolumeId(1),
            BlockSize(512),
            256,
            FsCapabilities {
                block_size: BlockSize(512),
                features: &[],
            },
        );
        fs.create_dir_all("/home/docs").unwrap();
        fs.replace_file_path("/home/docs/a", b"a").unwrap();
        fs.replace_file_path("/home/b", b"b").unwrap();
        fs
    }

    #[test]
    fn pristine_seed_costs_no_write_but_the_first_user_edit_does() {
        let mut fs = volume();
        let mut m = RamMirror::default();
        m.seed(&fs, "/home/docs/a");
        m.begin(&fs, &["/home/docs"], |_| true);
        assert!(!m.pending());
        fs.replace_file_path("/home/docs/a", b"mine").unwrap();
        m.seed(&fs, "/home/docs/a");
        m.begin(&fs, &["/home/docs"], |_| true);
        assert!(m.pending());
        m.step(&fs, |path, content| {
            assert_eq!(path, "/home/docs/a");
            assert_eq!(content, b"mine");
            true
        });
        assert!(!m.pending());
    }

    #[test]
    fn one_file_per_step_and_no_reads_after_success() {
        let mut fs = volume();
        let mut m = RamMirror::default();
        m.begin(&fs, &["/home"], |_| true);
        m.step(&fs, |_, _| true);
        assert!(m.pending());
        m.step(&fs, |_, _| true);
        assert!(!m.pending());
        fs.replace_file_path("/elsewhere", b"other").unwrap();
        m.begin(&fs, &["/home"], |_| true);
        assert!(!m.pending());
        fs.replace_file_path("/home/b", b"c").unwrap();
        m.begin(&fs, &["/home"], |_| true);
        fs.replace_file_path("/home/b", b"d").unwrap();
        m.step(&fs, |p, b| {
            assert_eq!(p, "/home/b");
            assert_eq!(b, b"d");
            true
        });
        assert!(!m.pending());
    }

    #[test]
    fn failed_writes_retry_and_links_are_not_recursed() {
        let mut fs = volume();
        fs.create_symlink_path("/home/docs/loop", "/home").unwrap();
        let mut m = RamMirror::default();
        let begin = |m: &mut RamMirror| m.begin(&fs, &["/home"], |p| p != "/home/b");
        begin(&mut m);
        m.step(&fs, |_, _| false);
        assert!(!m.pending());
        begin(&mut m);
        assert!(m.pending());
        m.step(&fs, |p, _| {
            assert_eq!(p, "/home/docs/a");
            true
        });
        begin(&mut m);
        assert!(!m.pending());
    }

    #[test]
    fn deleted_or_replaced_file_never_writes_stale_data() {
        let mut fs = volume();
        let mut m = RamMirror::default();
        m.begin(&fs, &["/home"], |_| true);
        fs.remove_path("/home/docs/a").unwrap();
        fs.remove_path("/home/b").unwrap();
        fs.create_symlink_path("/home/b", "/elsewhere").unwrap();
        while m.pending() {
            m.step(&fs, |_, _| panic!());
        }
    }
}
