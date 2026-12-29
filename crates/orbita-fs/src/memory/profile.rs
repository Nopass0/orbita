//! Live profile format. Encode the namespace, not open handles. Rebuild a
//! separate tree and swap only after validating the complete input.
use super::*;
use crate::portable::{Snapshot, SnapshotSource};
use alloc::{format, vec};

const MAX_ENTRIES: usize = 32768;
const MAX_PATH: usize = 4096;
const MAGIC: &[u8; 8] = b"ORBTREE1";
type Result<T> = core::result::Result<T, &'static str>;
fn reserved(name: &str) -> bool {
    matches!(
        name,
        "pkg" | "system" | "boot" | "bin" | "lib" | "proc" | "sys" | "dev" | "tmp"
    )
}

struct Reader<'a>(&'a mut dyn SnapshotSource);
impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut data = [0; N];
        self.0.read_into(&mut data)?;
        Ok(data)
    }
    fn num(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take()?))
    }
    fn field(&mut self, limit: usize) -> Result<Vec<u8>> {
        let n = self.num()? as usize;
        if n > limit {
            return Err("oversized Live field");
        }
        if n > self.0.remaining() {
            return Err("truncated Live tree");
        }
        let mut data = Vec::new();
        data.try_reserve_exact(n)
            .map_err(|_| "USB state out of memory")?;
        data.resize(n, 0);
        self.0.read_into(&mut data)?;
        Ok(data)
    }
    fn text(&mut self) -> Result<String> {
        let s = String::from_utf8(self.field(MAX_PATH)?).map_err(|_| "invalid UTF8")?;
        if s.is_empty() || s.contains('\0') {
            return Err("invalid Live name");
        }
        Ok(s)
    }
    fn acl(&mut self) -> Result<Option<Vec<AclEntry>>> {
        let n = self.num()?;
        if n == 0 {
            return Ok(None);
        }
        if n > 1024 {
            return Err("oversized ACL");
        }
        let mut entries = Vec::new();
        entries
            .try_reserve_exact(n as usize)
            .map_err(|_| "USB state out of memory")?;
        for _ in 0..n {
            let tag = self.num()?;
            let id = self.num()?;
            let p = self.num()?;
            if !matches!(tag, 1 | 2 | 4 | 8 | 16 | 32) || p > 7 {
                return Err("bad ACL");
            }
            entries.push(AclEntry::new(tag as u16, id, p as u8));
        }
        Ok(Some(entries))
    }
}
struct Writer {
    out: Snapshot,
    limit: usize,
}
impl Writer {
    fn add(&mut self, b: &[u8]) -> Result<()> {
        if b.len() > self.limit - self.out.len() {
            return Err("USB profile full");
        }
        self.out.extend(b)
    }
    fn file(&mut self, bytes: &FileData) -> Result<()> {
        self.num(u32::try_from(bytes.len()).map_err(|_| "USB profile full")?)?;
        if bytes.len() > self.limit - self.out.len() {
            return Err("USB profile full");
        }
        let bytes = bytes.load().map_err(|_| "cannot read Live file")?;
        if bytes.len() < 4096 {
            return self.add(&bytes);
        }
        self.out.share(&bytes)
    }
    fn num(&mut self, n: u32) -> Result<()> {
        self.add(&n.to_le_bytes())
    }
    fn field(&mut self, b: &[u8]) -> Result<()> {
        self.num(b.len() as u32)?;
        self.add(b)
    }
    fn acl(&mut self, acl: Option<&[AclEntry]>) -> Result<()> {
        let entries = acl.unwrap_or(&[]);
        if entries.len() > 1024 {
            return Err("oversized ACL");
        }
        self.num(entries.len() as u32)?;
        for e in entries {
            self.num(e.tag as u32)?;
            self.num(e.id)?;
            self.num(e.permissions as u32)?;
        }
        Ok(())
    }
}

/// Stock file references for one Live session. Unchanged bundled apps and
/// media use a path reference instead of a second copy on the USB stick.
#[derive(Default)]
pub struct Profile {
    stock: BTreeMap<String, FileData>,
}

impl Profile {
    /// Capture after seeding, before starting any applications.
    pub fn capture(fs: &MemoryVolume) -> Self {
        let mut stock = BTreeMap::new();
        for (&id, n) in &fs.nodes {
            if let MemoryNodeData::File(b) = &n.data
                && (b.len() >= 4096 || matches!(b, FileData::Deferred { .. }))
                && let Ok(p) = fs.path_for_inode(id)
            {
                stock.insert(p, b.clone());
            }
        }
        Self { stock }
    }
    /// Serialize persistent roots, settings and link identities without
    /// following a symlink or importing files through its target.
    pub fn encode(&self, fs: &MemoryVolume, settings: &[u8], limit: usize) -> Result<Vec<u8>> {
        self.snapshot(fs, settings, limit)?.flatten()
    }

    /// Capture metadata and immutable large file references for a streamed
    /// write. Changes to the live filesystem cannot alter an in-flight image.
    pub fn snapshot(&self, fs: &MemoryVolume, settings: &[u8], limit: usize) -> Result<Snapshot> {
        if settings.len() > 1024 {
            return Err("USB preference size");
        }
        let mut w = Writer {
            out: Snapshot::default(),
            limit,
        };
        w.add(MAGIC)?;
        w.field(settings)?;
        let mut queue = vec![(InodeId(1), String::new(), 0u32)];
        let mut files = BTreeMap::new();
        let mut count = 0;
        let mut names = 0usize;
        while let Some((dir, path, parent)) = queue.pop() {
            let Some(MemoryNode {
                data: MemoryNodeData::Directory(children),
                ..
            }) = fs.nodes.get(&dir)
            else {
                return Err("missing directory");
            };
            for (name, id) in children {
                if parent == 0 && reserved(name) {
                    continue;
                }
                let full = format!("{path}/{name}");
                count += 1;
                names += full.len();
                if count > MAX_ENTRIES || full.len() > MAX_PATH || names > 8 * 1024 * 1024 {
                    return Err("Live tree too large");
                }
                w.num(parent)?;
                w.field(name.as_bytes())?;
                let n = &fs.nodes[id];
                match &n.data {
                    MemoryNodeData::Directory(_) => {
                        w.num(1)?;
                        queue.push((*id, full, count as u32));
                    }
                    MemoryNodeData::File(b) => {
                        if let Some(previous) = files.insert(*id, count as u32) {
                            w.num(4)?;
                            w.num(previous)?;
                            continue;
                        }
                        if self.stock.get(&full).is_some_and(|v| v.same_version(b)) {
                            w.num(5)?;
                        } else {
                            w.num(2)?;
                            w.file(b)?;
                        }
                    }
                    MemoryNodeData::Symlink(dest) => {
                        if dest.len() > MAX_PATH || dest.is_empty() || dest.contains('\0') {
                            return Err("invalid symlink");
                        }
                        w.num(3)?;
                        w.field(dest.as_bytes())?;
                    }
                }
                w.num(n.metadata.permissions.0 as u32)?;
                w.num(n.metadata.mode.0)?;
                w.num(n.metadata.uid)?;
                w.num(n.metadata.gid)?;
                w.acl(n.acl.as_deref())?;
                w.acl(n.default_acl.as_deref())?;
            }
        }
        w.num(u32::MAX)?;
        Ok(w.out)
    }

    /// Validate and atomically replace the user tree. Only a startup volume
    /// may be restored. Persistent data cannot grant kernel capabilities.
    pub fn restore<T>(
        &self,
        fs: &mut MemoryVolume,
        bytes: &[u8],
        decode: impl FnOnce(&[u8]) -> Option<T>,
    ) -> Result<T> {
        let mut source = bytes;
        self.restore_stream(fs, &mut source, decode)
    }

    /// Decode a bank for [`crate::portable::Store::load_stream`]. Reject damaged
    /// records with `Ok(None)`. A valid snapshot that needs a missing factory
    /// file must remain intact until it can be opened with a compatible image.
    pub fn restore_bank<T>(
        &self,
        fs: &mut MemoryVolume,
        source: &mut dyn SnapshotSource,
        decode: impl FnOnce(&[u8]) -> Option<T>,
        rejected: impl FnOnce(&'static str),
    ) -> Result<Option<T>> {
        let reason = match self.restore_stream(fs, source, decode) {
            Ok(value) => return Ok(Some(value)),
            Err(e @ "USB state out of memory") => return Err(e),
            Err(e @ "missing Live resource") => {
                // A damaged filename can also miss the stock lookup. Finish
                // the CRC check without allocating the remaining file bodies.
                let mut discard = [0; 1024];
                while source.remaining() != 0 {
                    let n = source.remaining().min(discard.len());
                    source.read_into(&mut discard[..n])?;
                }
                match source.finish() {
                    Ok(()) => return Err(e),
                    Err(mismatch @ "USB checksum mismatch") => mismatch,
                    Err(other) => return Err(other),
                }
            }
            Err(e) => e,
        };
        rejected(reason);
        Ok(None)
    }

    /// Restore directly into tentative file bodies. The previous filesystem
    /// remains intact until structure and media checks both succeed.
    pub fn restore_stream<T>(
        &self,
        fs: &mut MemoryVolume,
        source: &mut dyn SnapshotSource,
        decode: impl FnOnce(&[u8]) -> Option<T>,
    ) -> Result<T> {
        let mut r = Reader(source);
        if &r.take::<8>()? != MAGIC {
            return Err("invalid Live tree");
        }
        let settings = decode(&r.field(1024)?).ok_or("invalid Live preferences")?;
        let root = InodeId(1);
        let mut top = fs.nodes[&root].clone();
        let MemoryNodeData::Directory(d) = &mut top.data else {
            return Err("invalid root");
        };
        d.retain(|s, _| reserved(s));
        let mut keep: Vec<_> = d.values().copied().collect();
        let mut nodes = BTreeMap::new();
        nodes.insert(root, top);
        while let Some(id) = keep.pop() {
            if nodes.contains_key(&id) {
                continue;
            }
            let node = &fs.nodes[&id];
            if let MemoryNodeData::Directory(d) = &node.data {
                keep.extend(d.values().copied());
            }
            nodes.insert(id, node.clone());
        }
        // Rebuild link ownership from surviving directory entries. A
        // pre-restore alias outside the reserved tree may have disappeared.
        let mut aliases = BTreeMap::<InodeId, Vec<InodeId>>::new();
        if !fs.aliases.is_empty() {
            // A retained factory inode can lose a reserved link outside the
            // retained tree. Count only surviving names during the same walk.
            let mut names = BTreeMap::<InodeId, u32>::new();
            for (&parent, node) in &nodes {
                if let MemoryNodeData::Directory(children) = &node.data {
                    for (name, &id) in children {
                        if !fs.aliases.contains_key(&id) {
                            continue;
                        }
                        aliases.entry(id).or_default().push(parent);
                        if desktop::reserved_name(name) {
                            *names.entry(id).or_default() += 1;
                        }
                    }
                }
            }
            aliases.retain(|id, parents| {
                let node = nodes.get_mut(id).unwrap();
                node.parent = parents.pop();
                node.desktop_names = names.get(id).copied().unwrap_or(0);
                !parents.is_empty()
            });
        }
        let mut next = fs.next_inode;
        let mut index = vec![(root, String::new())];
        let mut names = 0usize;
        loop {
            let parent = r.num()?;
            if parent == u32::MAX {
                break;
            }
            if index.len() > MAX_ENTRIES {
                return Err("too many USB files");
            }
            let &(parent_id, ref prefix) = index.get(parent as usize).ok_or("bad parent")?;
            let name = r.text()?;
            if name.contains('/')
                || matches!(name.as_str(), "." | "..")
                || (parent == 0 && reserved(&name))
            {
                return Err("reserved USB path");
            }
            let full = format!("{prefix}/{name}");
            names += full.len();
            if full.len() > MAX_PATH || names > 8 * 1024 * 1024 {
                return Err("Live path too long");
            }
            let kind = r.num()?;
            let id = if kind == 4 {
                let old = index.get(r.num()? as usize).ok_or("bad hardlink")?.0;
                if !matches!(nodes[&old].data, MemoryNodeData::File(_)) {
                    return Err("not a file");
                }
                aliases.entry(old).or_default().push(parent_id);
                old
            } else {
                let id = InodeId(next);
                next += 1;
                let mut n = match kind {
                    1 => {
                        MemoryNode::directory(id, Some(parent_id), InodePermissions(0), FileMode(0))
                    }
                    2 | 5 => {
                        let content = if kind == 5 {
                            self.stock
                                .get(&full)
                                .ok_or("missing Live resource")?
                                .clone()
                        } else {
                            let length = r.num()? as usize;
                            FileData::Resident(r.0.read_file(length)?)
                        };
                        let mut n =
                            MemoryNode::file(id, parent_id, InodePermissions(0), FileMode(0));
                        n.metadata.size_bytes = content.len() as u64;
                        n.metadata.blocks = n
                            .metadata
                            .size_bytes
                            .div_ceil(fs.geometry.block_size.0 as u64);
                        n.data = MemoryNodeData::File(content);
                        n
                    }
                    3 => MemoryNode::symlink(id, parent_id, r.text()?),
                    _ => return Err("unknown USB node type"),
                };
                n.metadata.permissions = InodePermissions((r.num()? & 0o1777) as u16);
                n.metadata.mode = FileMode(
                    (r.num()? & 0o1777)
                        | match kind {
                            1 => 0o040000,
                            3 => 0o120000,
                            _ => 0o100000,
                        },
                );
                n.metadata.uid = r.num()?;
                n.metadata.gid = r.num()?;
                n.acl = r.acl()?;
                n.default_acl = r.acl()?;
                n.metadata.generation = fs.revision.wrapping_add(index.len() as u64);
                nodes.insert(id, n);
                id
            };
            // At most MAX_ENTRIES names in a decoded tree. The wire format
            // carries no authority over the derived protection count.
            if desktop::reserved_name(&name) {
                nodes.get_mut(&id).unwrap().desktop_names += 1;
            }
            let Some(MemoryNode {
                data: MemoryNodeData::Directory(d),
                ..
            }) = nodes.get_mut(&parent_id)
            else {
                return Err("non-directory parent");
            };
            if d.insert(name, id).is_some() {
                return Err("duplicate USB path");
            }
            index
                .try_reserve(1)
                .map_err(|_| "USB state out of memory")?;
            index.push((id, full));
        }
        r.0.finish()?;
        if nodes.values().map(|n| n.metadata.blocks).sum::<u64>() > fs.geometry.block_count {
            return Err("invalid Live tree size");
        }
        fs.watched.clear();
        fs.nodes = nodes;
        fs.aliases = aliases;
        fs.borrowed.get_mut().clear();
        fs.handles.clear();
        fs.next_inode = next;
        fs.revision = fs.revision.wrapping_add(index.len() as u64);
        Ok(settings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn seed() -> MemoryVolume {
        let mut v = MemoryVolume::new(
            VolumeId(1),
            BlockSize(512),
            2048,
            FsCapabilities {
                block_size: BlockSize(512),
                features: &[],
            },
        );
        v.create_dir_all("/home/user").unwrap();
        v.create_dir_all("/system").unwrap();
        v.create_file_path("/system/kernel", b"rom").unwrap();
        v.create_file_path("/home/user/large", &[1; 8192]).unwrap();
        v.create_file_path("/home/user/old", b"delete").unwrap();
        v
    }
    #[test]
    fn user_changes_round_trip_without_copying_factory_or_resurrecting_deletes() {
        let mut fs = seed();
        let p = Profile::capture(&fs);
        fs.remove_path("/home/user/old").unwrap();
        fs.create_dir_all("/home/user/Пусто").unwrap();
        fs.create_file_path("/home/user/file", b"save").unwrap();
        fs.create_symlink_path("/home/user/x", "file").unwrap();
        fs.create_hard_link_path("/home/user/file", "/home/user/y")
            .unwrap();
        let buf = p.encode(&fs, b"cfg", 4096).unwrap();
        let mut next = seed();
        let p = Profile::capture(&next);
        p.restore(&mut next, &buf, |b| (b == b"cfg").then_some(()))
            .unwrap();
        assert!(next.read_file_path("/home/user/old").is_err());
        assert!(
            next.list_path("/home/user/Пусто")
                .unwrap()
                .entries
                .is_empty()
        );
        assert_eq!(next.read_file_path("/home/user/x").unwrap(), b"save");
        assert_eq!(
            next.stat_path("/home/user/y").unwrap().inode,
            next.stat_path("/home/user/file").unwrap().inode
        );
        assert_eq!(next.read_file_path("/system/kernel").unwrap(), b"rom");
        assert_eq!(next.read_file_path("/home/user/large").unwrap().len(), 8192);
    }
    #[test]
    fn in_flight_files_survive_removal_and_corrupt_stream_cannot_replace_tree() {
        let mut fs = seed();
        let profile = Profile::capture(&fs);
        let data = vec![0x8b; 128 * 1024 + 29];
        fs.create_file_path("/home/user/archive", &data).unwrap();
        let snapshot = profile.snapshot(&fs, b"cfg", 512 * 1024).unwrap();
        assert!(matches!(
            profile.snapshot(&fs, b"cfg", snapshot.len() - 1),
            Err("USB profile full")
        ));
        fs.remove_path("/home/user/archive").unwrap();
        let wire = snapshot.flatten().unwrap();
        struct Damaged<'a>(&'a [u8]);
        impl SnapshotSource for Damaged<'_> {
            fn remaining(&self) -> usize {
                self.0.len()
            }
            fn read_into(&mut self, dst: &mut [u8]) -> Result<()> {
                self.0.read_into(dst)
            }
            fn finish(&self) -> Result<()> {
                Err("USB checksum mismatch")
            }
        }
        assert_eq!(
            profile.restore_stream(&mut fs, &mut Damaged(&wire), |_| Some(())),
            Err("USB checksum mismatch")
        );
        assert!(fs.read_file_path("/home/user/archive").is_err());
        profile.restore(&mut fs, &wire, |_| Some(())).unwrap();
        assert_eq!(fs.read_file_path("/home/user/archive").unwrap(), data);
    }

    #[test]
    fn truncated_or_untrusted_state_never_changes_volume() {
        let mut fs = seed();
        let p = Profile::capture(&fs);
        assert!(p.encode(&fs, b"", 9).is_err());
        let b = p.encode(&fs, b"settings", 4096).unwrap();
        for i in 0..b.len() {
            assert!(p.restore(&mut fs, &b[..i], |_| Some(())).is_err());
        }
        assert!(p.restore::<()>(&mut fs, &b, |_| None).is_err());
        assert_eq!(fs.read_file_path("/home/user/old").unwrap(), b"delete");
    }
}
