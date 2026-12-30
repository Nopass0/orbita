//! Incremental write-back between a RAM workspace and a mounted OrbitaFS.
//!
//! The set of paths that may be removed is built only from successful restores
//! and commits. A missing or malformed disk file never becomes a deletion.
//! Payloads are borrowed during a step and never retained across input events.
use super::{edit::ChainEdit, *};
use crate::{FsError, InodeId, InodeMetadata, MemoryVolume, VolumeInspector};
use alloc::{
    boxed::Box,
    collections::{BTreeMap, BTreeSet, VecDeque},
    format,
};

/// Outcome of a restore, a cooperative step, or a complete flush.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MirrorReport {
    /// Files and directories restored or committed.
    pub saved: usize,
    /// Paths successfully removed from disk.
    pub removed: usize,
    /// Entries left intact because a check or operation failed.
    pub failed: usize,
    /// Another step is needed for this batch. Failures are retried on the next batch.
    pub pending: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Node {
    Dir,
    File(InodeId, u64, crate::FileTimes),
}
impl Node {
    fn from_meta(meta: InodeMetadata) -> Option<Self> {
        if meta.is_directory() {
            Some(Self::Dir)
        } else if meta.is_file() {
            Some(Self::File(meta.inode, meta.generation, meta.times))
        } else {
            None
        }
    }
}

#[derive(Clone, Copy)]
struct Receipt {
    ram: Node,
    slot: usize,
    version: u64,
}

struct Flight {
    path: String,
    target: Option<Node>,
    edit: ChainEdit,
}

pub(super) struct Mirror {
    instance: usize,
    roots: &'static [&'static str],
    include: fn(&str) -> bool,
    revision: Option<u64>,
    confirmed: BTreeMap<String, Receipt>,
    plan: VecDeque<(String, Option<Node>)>,
    active: Option<Flight>,
    failed: bool,
}

fn valid_leaf(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && !name.contains(['/', '\0'])
}

impl OrbitaDiskFs {
    /// Load visible files and empty directories into the boot workspace once,
    /// then track regular files under the specified top-level roots. Returning
    /// false from `include` excludes that entry and its whole subtree in both
    /// directions. Use the same RAM volume for subsequent calls.
    pub fn restore_mirror<D: SectorDevice>(
        &mut self,
        device: &mut D,
        ram: &mut MemoryVolume,
        roots: &'static [&'static str],
        include: fn(&str) -> bool,
    ) -> MirrorReport {
        if self.mirror.is_some() || ram.has_home_view() {
            return MirrorReport { failed: 1, ..MirrorReport::default() };
        }
        let mut mirror = Box::new(Mirror {
            instance: ram.mirror_stamp().0,
            roots,
            include,
            revision: None,
            confirmed: BTreeMap::new(),
            plan: VecDeque::new(),
            active: None,
            failed: false,
        });
        let result = self.restore_tree(ram, roots, include, Some(&mut mirror),
            |ram, parent, name, inode, home| {
                let limit = ram.space_stats().free_bytes().min(usize::MAX as u64) as usize;
                let bytes = self.read_inode_checked(device, inode, limit).ok()?;
                ram.mirror_file(parent, name, bytes.into(), home).ok()
            });
        self.mirror = Some(mirror);
        result
    }

    // One literal directory traversal for writable restores and immutable
    // snapshots. A read-only source must never create write-back receipts.
    pub(super) fn restore_tree(
        &self,
        ram: &mut MemoryVolume,
        roots: &[&str],
        include: fn(&str) -> bool,
        mut ledger: Option<&mut Mirror>,
        mut file: impl FnMut(&mut MemoryVolume, InodeId, &str, &Inode, Option<HomeAttributes>) -> Option<InodeMetadata>,
    ) -> MirrorReport {
        let mut result = MirrorReport::default();
        let mut children = BTreeMap::<usize, Vec<usize>>::new();
        for (slot, inode) in self.inodes.iter().enumerate().skip(1) {
            if inode.valid != 0 && inode.parent as usize != slot {
                children
                    .entry(inode.parent as usize)
                    .or_default()
                    .push(slot);
            }
        }
        let mut parents = vec![(0usize, String::new(), false, ram.mirror_root())];
        let mut seen = BTreeSet::new();
        while let Some((parent, base, tracked, ram_parent)) = parents.pop() {
            for slot in children.remove(&parent).unwrap_or_default() {
                let inode = &self.inodes[slot];
                let name = self.names.text(slot, inode);
                if !valid_leaf(&name) || !self.names.matches(slot, inode, &name) {
                    result.failed += 1;
                    continue;
                }
                let path = format!("{base}/{name}");
                if !include(&path) {
                    continue;
                }
                if !seen.insert(path.clone()) {
                    // An ambiguous directory entry must remain disk-owned.
                    if let Some(mirror) = ledger.as_deref_mut() {
                        mirror.confirmed.remove(&path);
                    }
                    result.failed += 1;
                    continue;
                }
                let writable = tracked || (parent == 0 && roots.contains(&path.as_str()));
                let restored = if inode.is_dir() {
                    if inode.size != 0 || inode.first_block != 0 {
                        result.failed += 1;
                        continue;
                    }
                    let Ok(folder) = ram.mirror_directory(ram_parent, &name) else {
                        result.failed += 1;
                        continue;
                    };
                    parents.push((slot, path.clone(), writable, folder));
                    Node::Dir
                } else {
                    // Preserve exact UTF-8 entry names. The shell path
                    // parser trims components and can select another file.
                    let home = (writable && path.starts_with("/home/")
                        && (inode.home_mode.is_some() || inode.home_times != crate::FileTimes::default()))
                        .then_some(HomeAttributes { mode: inode.home_mode, times: inode.home_times });
                    let Some(meta) = file(ram, ram_parent, &name, inode, home) else {
                        result.failed += 1;
                        continue;
                    };
                    Node::File(meta.inode, meta.generation, meta.times)
                };
                if writable && let Some(mirror) = ledger.as_deref_mut() {
                    mirror.remember(self, path, restored, slot);
                }
                result.saved += 1;
            }
        }
        result
    }

    /// Poll from the graphical loop. Traverse physical homes under one
    /// exclusive borrow so an inactive user's home can never look deleted.
    pub fn poll_desktop_mirror<D: SectorDevice>(
        &mut self,
        device: &mut D,
        ram: &mut MemoryVolume,
        budget: usize,
    ) -> MirrorReport {
        ram.with_physical_homes(|ram| self.poll_mirror(device, ram, budget))
    }

    /// Check for changed RAM metadata and advance at most one path. The budget
    /// covers old-chain reads and new data sectors. Publishing an inode also
    /// flushes its metadata. An idle call reads no file data or disk sectors.
    pub fn poll_mirror<D: SectorDevice>(
        &mut self,
        device: &mut D,
        ram: &MemoryVolume,
        budget: usize,
    ) -> MirrorReport {
        if ram.has_home_view() {
            // Never diff a user-facing alias tree against a physical index.
            return MirrorReport { failed: 1, ..MirrorReport::default() };
        }
        let Some(mut mirror) = self.mirror.take() else {
            return MirrorReport {
                failed: 1,
                ..MirrorReport::default()
            };
        };
        let report = mirror.step(self, device, ram, budget.max(1));
        self.mirror = Some(mirror);
        report
    }

    /// Finish one batch synchronously, for non-graphical commands and shutdown.
    /// A failed batch returns to the caller without a busy retry loop.
    pub fn flush_mirror<D: SectorDevice>(
        &mut self,
        device: &mut D,
        ram: &MemoryVolume,
    ) -> MirrorReport {
        let mut total = MirrorReport::default();
        loop {
            let report = self.poll_mirror(device, ram, usize::MAX);
            total.saved += report.saved;
            total.removed += report.removed;
            total.failed += report.failed;
            if !report.pending {
                return total;
            }
        }
    }
}

impl Mirror {
    fn remember(&mut self, fs: &OrbitaDiskFs, path: String, ram: Node, slot: usize) {
        self.confirmed.insert(
            path,
            Receipt {
                ram,
                slot,
                version: fs.versions[slot],
            },
        );
    }

    fn scan(&self, ram: &MemoryVolume) -> Result<VecDeque<(String, Option<Node>)>, FsError> {
        let mut current = BTreeMap::new();
        let mut stack = vec![(String::new(), ram.mirror_root())];
        let mut directories = BTreeSet::new();
        while let Some((base, parent)) = stack.pop() {
            for entry in ram.mirror_entries(parent)?.entries {
                let path = format!("{base}/{}", entry.name);
                if base.is_empty() && !self.roots.contains(&path.as_str()) || !(self.include)(&path)
                {
                    continue;
                }
                // Directory listings return the link itself. Never traverse links,
                // even when they target a private store or an ancestor.
                let Some(node) = Node::from_meta(entry.metadata) else {
                    continue;
                };
                if node == Node::Dir {
                    if !directories.insert(entry.inode) {
                        return Err(FsError::Corrupted);
                    }
                    stack.push((path.clone(), entry.inode));
                }
                current.insert(path, node);
            }
        }
        let mut plan = VecDeque::new();
        // Parents precede children. Publish all destinations before retiring
        // old paths, so a failed move always retains its source.
        for (path, &node) in &current {
            if self
                .confirmed
                .get(path)
                .is_none_or(|record| record.ram != node)
            {
                plan.push_back((path.clone(), Some(node)));
            }
        }
        for path in self.confirmed.keys().rev() {
            if !self.roots.contains(&path.as_str()) && !current.contains_key(path) {
                plan.push_back((path.clone(), None));
            }
        }
        Ok(plan)
    }

    fn step<D: SectorDevice>(
        &mut self,
        fs: &mut OrbitaDiskFs,
        dev: &mut D,
        ram: &MemoryVolume,
        budget: usize,
    ) -> MirrorReport {
        let mut report = MirrorReport::default();
        let (instance, revision) = ram.mirror_stamp();
        if self.instance != instance {
            report.failed = 1;
            return report;
        }
        if self.revision != Some(revision) {
            let Ok(mut plan) = self.scan(ram) else {
                report.failed = 1;
                return report;
            };
            if let Some(job) = self.active.take() {
                if let Some(i) = plan
                    .iter()
                    .position(|(p, target)| p == &job.path && *target == job.target)
                    && (job.target.is_some() || i == 0)
                {
                    plan.remove(i);
                    self.active = Some(job);
                } else {
                    let _ = job.edit.abandon(fs, dev);
                }
            }
            self.revision = Some(revision);
            self.plan = plan;
            self.failed = false;
        }
        let job = self.active.take().or_else(|| {
            let (path, target) = self.plan.pop_front()?;
            let previous = fs.find_inode(&path).copied();
            Some(Flight {
                path,
                target,
                edit: ChainEdit::new(previous),
            })
        });
        let Some(mut job) = job else {
            return report;
        };
        // Once a write failed, keep any potential rename sources for retry.
        if self.failed && job.target.is_none() {
            self.plan.clear();
            self.revision = None;
            return report;
        }
        match self.advance(fs, dev, ram, &mut job, budget) {
            Ok(false) => self.active = Some(job),
            Ok(true) if job.target.is_some() => report.saved = 1,
            Ok(true) => report.removed = 1,
            Err(()) => {
                report.failed = 1;
                self.failed = true;
            }
        }
        report.pending = self.active.is_some() || !self.plan.is_empty();
        if !report.pending && self.failed {
            self.revision = None;
        }
        report
    }
}

impl Mirror {
    // Ok(false) yields. An error releases only unpublished reservations, never
    // blocks whose publication was attempted (a failing device can be ambiguous).
    fn advance<D: SectorDevice>(
        &mut self,
        fs: &mut OrbitaDiskFs,
        dev: &mut D,
        ram: &MemoryVolume,
        job: &mut Flight,
        budget: usize,
    ) -> Result<bool, ()> {
        let result = self.transfer(fs, dev, ram, job, budget);
        if result.is_err() && !job.edit.chain.is_empty() {
            let _ = job.edit.abandon(fs, dev);
        }
        result
    }

    fn transfer<D: SectorDevice>(
        &mut self,
        fs: &mut OrbitaDiskFs,
        dev: &mut D,
        ram: &MemoryVolume,
        job: &mut Flight,
        budget: usize,
    ) -> Result<bool, ()> {
        let path = job.path.as_str();
        let (prefix, name) = path.rsplit_once('/').ok_or(())?;
        if !valid_leaf(name) || name.len() > names::LIMIT {
            return Err(());
        }
        let parent = fs.resolve_index(prefix).ok_or(())?;
        if !fs.inodes[parent].is_dir()
            || fs
                .pending_install
                .as_ref()
                .is_some_and(|p| p.owns_entry(parent, name))
        {
            return Err(());
        }
        let slot = fs.child_index(parent as u32, name);
        let previous = slot.map(|i| fs.inodes[i]);
        match (self.confirmed.get(path), slot) {
            (Some(record), Some(index))
                if index == record.slot && fs.versions[index] == record.version => {}
            (None, None) => {}
            // Unreadable on boot, replaced by another writer or otherwise not ours.
            _ => return Err(()),
        }
        if job.target == Some(Node::Dir) {
            if slot.is_some() {
                return Err(());
            }
            let created = fs.ensure_dir(dev, path).ok_or(())?;
            self.remember(fs, job.path.clone(), Node::Dir, created);
            return Ok(true);
        }
        let home = match job.target {
            Some(Node::File(id, ..)) if path.starts_with("/home/") && name.len() <= 56 => {
                let mut attrs = ram.mirror_home_attributes(id);
                if attrs.mode.is_some() && name.len() > times::MODE_LIMIT {
                    attrs.times = Default::default();
                }
                attrs
            }
            _ => HomeAttributes::default(),
        };
        let data = if let Some(node @ Node::File(inode, generation, _)) = job.target {
            if previous.is_some_and(|i| i.kind != INODE_KIND_FILE) {
                return Err(());
            }
            // Matching confirmed id, generation, slot and version mean
            // only dates differ. Preserve the payload and every link.
            if let (Some(index), Some(old), Some(record)) = (slot, previous, self.confirmed.get(path))
                && let Node::File(id, version, _) = record.ram
                && (id, version) == (inode, generation)
            {
                if fs.pending_install.as_ref().is_some_and(|p| p.protects(index, &old)) {
                    return Err(());
                }
                let times = if old.home_mode == home.mode { home.times } else { old.home_times };
                if old.home_times != times {
                    fs.inodes[index].home_times = times;
                    if !fs.flush_inode(dev, index) {
                        fs.inodes[index] = old;
                        return Err(());
                    }
                }
                self.remember(fs, job.path.clone(), node, index);
                return Ok(true);
            }
            ram.regular_file_range(inode, 0, usize::MAX)
                .map_err(|_| ())?
        } else {
            let old = previous.ok_or(())?;
            let index = slot.ok_or(())?;
            if index == 0
                || fs
                    .pending_install
                    .as_ref()
                    .is_some_and(|p| p.protects(index, &old))
                || (old.is_dir()
                    && fs
                        .inodes
                        .iter()
                        .any(|i| i.valid != 0 && i.parent == index as u32))
            {
                return Err(());
            }
            &[]
        };
        if job
            .edit
            .advance(fs, dev, previous, data, budget)
            .map_err(|_| ())?
            .is_some()
        {
            return Ok(false);
        }
        if let Some(node) = job.target {
            let index = slot
                .or_else(|| fs.inodes.iter().position(|i| i.valid == 0))
                .ok_or(())?;
            let chain = core::mem::take(&mut job.edit.chain);
            let dest = Destination { slot: index, parent, name, home };
            if !fs.commit_replacement(dev, dest, data.len(), &chain, &job.edit.old) {
                return Err(());
            }
            self.remember(fs, job.path.clone(), node, index);
        } else {
            fs.unlink_checked(dev, slot.ok_or(())?, &job.edit.old)
                .ok_or(())?;
            self.confirmed.remove(path);
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests;
