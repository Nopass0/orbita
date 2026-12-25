//! Advisory path locks for native processes, including suspended parents.
use alloc::{collections::BTreeMap, string::String};

#[derive(Default)]
struct Holders {
    writer: Option<u32>,
    readers: BTreeMap<u32, usize>,
}

impl Holders {
    fn occupied(&self) -> bool {
        self.writer.is_some() || !self.readers.is_empty()
    }
}

/// Ownership is process-scoped until the ABI exposes open-file identities.
#[derive(Default)]
pub struct PathLocks(BTreeMap<String, Holders>);

impl PathLocks {
    /// Empty table for a group of native processes.
    pub const fn new() -> Self {
        Self(BTreeMap::new())
    }

    /// Acquire one shared or exclusive lock without waiting.
    pub fn acquire(&mut self, pid: u32, path: &str, shared: bool) -> bool {
        let holders = self.0.entry(String::from(path)).or_default();
        if holders.writer.is_some() || (!shared && !holders.readers.is_empty()) {
            return false;
        }
        if shared {
            *holders.readers.entry(pid).or_default() += 1;
        } else {
            holders.writer = Some(pid);
        }
        true
    }

    /// Release a single lock owned by this caller.
    pub fn unlock(&mut self, pid: u32, path: &str) {
        let Some(holders) = self.0.get_mut(path) else {
            return;
        };
        if holders.writer == Some(pid) {
            holders.writer = None;
        } else if let Some(count) = holders.readers.get_mut(&pid) {
            *count -= 1;
            if *count == 0 {
                holders.readers.remove(&pid);
            }
        }
        if !holders.occupied() {
            self.0.remove(path);
        }
    }

    /// Drop this owner's locks matching a file closed during exec.
    pub fn release_matching(&mut self, pid: u32, mut matches: impl FnMut(&str) -> bool) {
        self.0.retain(|path, holders| {
            if matches(path) {
                if holders.writer == Some(pid) { holders.writer = None; }
                holders.readers.remove(&pid);
            }
            holders.occupied()
        });
    }

    /// Remove every acquisition of the exiting process, including leaked handles.
    pub fn release_all(&mut self, pid: u32) {
        self.release_matching(pid, |_| true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_only_releases_matching_owner_and_file() {
        let mut locks = PathLocks::new();
        assert!(locks.acquire(1, "/keep", false));
        assert!(locks.acquire(1, "/close", true));
        assert!(locks.acquire(2, "/close", true));
        locks.release_matching(1, |path| path == "/close");
        assert!(!locks.acquire(3, "/keep", true));
        assert!(!locks.acquire(3, "/close", false));
        locks.release_all(2);
        assert!(locks.acquire(3, "/close", false));
    }

    #[test]
    fn child_cannot_unlock_parent() {
        let mut locks = PathLocks::new();
        assert!(locks.acquire(1, "/data", false));
        locks.unlock(2, "/data");
        assert!(!locks.acquire(2, "/data", true));
        assert!(locks.acquire(2, "/other", false));
        locks.release_all(2);
        assert!(!locks.acquire(3, "/data", false));
        assert!(locks.acquire(3, "/other", false));
    }

    #[test]
    fn child_exit_removes_only_its_readers() {
        let mut locks = PathLocks::new();
        for pid in [1, 1, 2, 2] {
            assert!(locks.acquire(pid, "/data", true));
        }
        locks.release_all(2);
        locks.unlock(1, "/data");
        assert!(!locks.acquire(3, "/data", false));
        locks.unlock(1, "/data");
        assert!(locks.acquire(3, "/data", false));
        locks.release_all(3);
        assert!(locks.0.is_empty());
    }
}
