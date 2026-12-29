//! Linux dirent64 records. Walk only the requested subtree and retain
//! the enumeration across short reads, including dup/fork aliases. A rewind
//! starts a new snapshot so the caller can see directory changes.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{MAX_IO, Machine, Result, store};
use core::cell::RefCell;
use alloc::rc::Rc;

struct Item {
    name: String,
    kind: u8,
    inode: u64,
}

#[derive(Default, Clone)]
pub(super) struct Cursor(Rc<RefCell<Vec<Item>>>);

impl Machine<'_> {
    fn entries(&mut self, dir: &str) -> Vec<Item> {
        let prefix = if dir == "/" {
            "/".into()
        } else {
            format!("{dir}/")
        };
        let mut items = vec![
            Item {
                name: ".".into(),
                kind: 4,
                inode: self.locks.inode(dir),
            },
            Item {
                name: "..".into(),
                kind: 4,
                inode: self.locks.inode(store::parent(dir)),
            },
        ];
        if dir == super::fdinfo::DIRECTORY {
            if let Some(owner) = self.family.root_owner() {
                items[1].inode = items[0].inode;
                if owner != self.family.pid() {
                    // Never substitute a surviving peer's descriptor table.
                    return items;
                }
            }
            for fd in self.fds.keys() {
                items.push(Item {
                    name: fd.to_string(),
                    kind: 8,
                    inode: self.locks.inode(&format!("{prefix}{fd}")),
                });
            }
            return items;
        }
        if dir == super::userns::DIRECTORY {
            items.push(Item {
                name: "user".into(),
                kind: 10,
                inode: self.locks.inode(super::userns::USER),
            });
            items.push(Item {
                name: "pid".into(),
                kind: 10,
                inode: self.locks.inode(super::PID),
            });
            return items;
        }
        if dir == super::proc_tasks::TASKS {
            // Scheduler rotation must not reorder the same directory midway
            // through a series of short reads.
            let mut tids: Vec<_> = self.tasks.siblings().collect();
            tids.push(self.tid);
            tids.sort_unstable();
            for tid in tids {
                items.push(Item {
                    name: tid.to_string(),
                    kind: 4,
                    inode: self.locks.inode(&format!("{prefix}{tid}")),
                });
            }
            return items;
        }
        let subtree = |p: &&String| p.starts_with(&prefix);
        for (key, kind) in self
            .fs
            .dirs
            .range(prefix.clone()..)
            .take_while(subtree)
            .map(|p| (p, 4))
            .chain(
                self.fs.under(&prefix)
                    .map(|p| (p, 8)),
            )
            .chain(
                self.fs
                    .links
                    .range(prefix.clone()..)
                    .map(|(p, _)| p)
                    .take_while(subtree)
                    .map(|p| (p, 10)),
            )
            .chain(self.domain.paths().map(|p| (p, 12)))
        {
            if let Some(name) = key.strip_prefix(&prefix)
                && !name.is_empty()
                && !name.contains('/')
            {
                items.push(Item {
                    name: name.into(),
                    kind,
                    inode: self.locks.inode(self.fs.primary(key)),
                });
            }
        }
        if dir == "/proc" {
            items.push(Item {
                name: "thread-self".into(),
                kind: 10,
                inode: self.locks.inode(super::proc_status::THREAD_SELF),
            });
        }
        if self.task_directory(dir)
            || dir == "/proc/self" && self.task_file_tid(super::proc_status::STATUS).is_some()
        {
            for name in ["maps", "status"] {
                items.push(Item {
                    name: name.into(),
                    kind: 8,
                    inode: self.locks.inode(&format!("{dir}/{name}")),
                });
            }
        }
        if dir == "/proc/self" {
            for key in crate::runtime::userns::CONTROLS {
                if self.family.userns().control(key).is_none() {
                    continue;
                }
                items.push(Item {
                    name: key["/proc/self/".len()..].into(),
                    kind: 8,
                    inode: self.locks.inode(key),
                });
            }
        }
        if dir == "/home" && let Ok(home) = self.desktop_lookup("/home/user", 0) {
            items.retain(|i| i.name != "user");
            items.push(Item {
                name: "user".into(),
                kind: 4,
                inode: home.inode.0,
            });
        }
        items
    }

    pub(super) fn dirents(&mut self, n: i32, at: u64, len: u64) -> Result<u64> {
        let desc = self.fd(n)?;
        if self.fd_list(desc)? {
            return self.fd_dirents(n, at, len);
        }
        self.check_fd_directory(desc)?;
        let cursor = desc.directory.as_ref().ok_or(20)?.clone();
        let mut pos = desc.offset.get();
        let mut items = cursor.0.borrow_mut();
        // An inherited cursor may have last been used in another namespace.
        if pos == 0 || items.is_empty() || desc.path == "/proc/self"
            || desc.path == super::proc_tasks::TASKS || self.family.root_owner().is_some()
        {
            let path = desc.current_path().into_owned();
            *items = if let Some(file) = desc.desktop_file() {
                let home = self.desktop_files.as_ref().ok_or(9)?;
                let info = home.stat(file).map_err(super::desktop::errno)?;
                let parent = self.desktop_lookup(store::parent(&path), 0)
                    .map_or(info.inode.0, |m| m.inode.0);
                let mut list = vec![
                    Item { name: ".".into(), kind: 4, inode: info.inode.0 },
                    Item { name: "..".into(), kind: 4, inode: parent },
                ];
                let entries = home.entries(file).map_err(super::desktop::errno)?;
                list.extend(entries.into_iter().map(|entry| Item {
                    name: entry.name,
                    kind: if entry.metadata.is_directory() { 4 } else { 8 },
                    inode: entry.inode.0,
                }));
                list
            } else {
                self.entries(&path)
            };
        }
        let capacity = len.min(MAX_IO as u64) as usize;
        let mut buf = Vec::new();
        for item in items.iter().skip(pos) {
            if !append(&mut buf, capacity, &item.name, item.kind, item.inode, pos + 1)? {
                break;
            }
            pos += 1;
        }
        self.vm.write(at, &buf)?;
        self.fd(n)?.offset.set(pos);
        Ok(buf.len() as u64)
    }
}

pub(super) fn append(buf: &mut Vec<u8>, capacity: usize, name: &str, kind: u8,
                     inode: u64, next: usize) -> Result<bool> {
    let size = (name.len() + 27) & !7;
    if buf.len() + size > capacity {
        if buf.is_empty() {
            return Err(22);
        }
        return Ok(false);
    }
    let idx = buf.len();
    buf.resize(idx + size, 0);
    let rec = &mut buf[idx..];
    rec[0..8].copy_from_slice(&inode.to_le_bytes());
    rec[8..16].copy_from_slice(&(next as u64).to_le_bytes());
    rec[16..18].copy_from_slice(&(size as u16).to_le_bytes());
    rec[18] = kind;
    rec[19..19 + name.len()].copy_from_slice(name.as_bytes());
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    #[test]
    fn short_reads_keep_their_offset_and_rewind_observes_new_files() {
        let mut store = Store::new();
        store.insert("/home/only", vec![42]);
        for i in 0..500 {
            store.insert(&format!("/other/data-{i}"), Vec::new());
        }
        let mut m = Machine::new(&mut store, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/home\0only\0").unwrap();
        let dir = m.files(2, [p, 65536, 0, 0, 0, 0]).unwrap();
        let alias = m.files(32, [dir, 0, 0, 0, 0, 0]).unwrap();
        let addr = p + 64;
        assert_eq!(m.files(217, [dir, addr, 15, 0, 0, 0]), Err(22));
        assert_eq!(m.files(217, [dir, addr, 48, 0, 0, 0]), Ok(48));
        m.fs.insert("/home/aaa", vec![1]);
        assert_eq!(m.files(217, [alias, p + 4092, 24, 0, 0, 0]), Err(14));
        assert_eq!(m.files(217, [alias, addr, 24, 0, 0, 0]), Ok(24));
        assert_eq!(m.vm.read(addr + 19, 5).unwrap(), b"only\0");
        assert_eq!(m.files(4, [p + 6, p + 256, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(addr).unwrap(), m.vm.word(p + 264).unwrap());
        assert_eq!(m.files(217, [dir, addr, 24, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(8, [alias, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(217, [dir, addr, 512, 0, 0, 0]), Ok(96));
        assert_eq!(m.vm.read(addr + 48 + 19, 4).unwrap(), b"aaa\0");
    }
}
