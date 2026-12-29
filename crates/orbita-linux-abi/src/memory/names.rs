//! PR_SET_VMA_ANON_NAME and private, read-only /proc maps snapshots.
use super::{Area, EINVAL, ENOMEM, FileSnapshot, Memory, PAGE, Result, up};
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use crate::store::Bytes;
use alloc::rc::Rc;
use core::fmt::Write;

// Splits copy only an index. A process with no named ranges needs no table.
// Recycle detached names before growing the table, including after unmap.
#[derive(Clone)]
pub(super) struct Label {
    text: Rc<str>,
    live: bool,
}

#[derive(Clone)]
pub(crate) struct MapSnapshot {
    owner: Rc<()>,
    data: Bytes,
}

impl Area {
    fn nameable(&self) -> bool {
        !self.immutable
            && self.file == FileSnapshot::None
            && match self.shared {
                Some(s) => s.inode == 0,
                None => self.anonymous,
            }
    }
}

impl Memory {
    fn intern_name(&mut self, text: &str) -> Result<u16> {
        if let Some(index) = self.names.iter().position(|n| &*n.text == text) {
            self.names[index].live = true;
            return Ok((index + 1) as u16);
        }
        if !self.names.is_empty()
            && (self.names.len() == self.names.capacity() || self.names.len() == u16::MAX as usize)
        {
            for name in &mut self.names {
                name.live = false;
            }
            for a in &self.areas {
                if a.name != 0 {
                    self.names[a.name as usize - 1].live = true;
                }
            }
        }
        let new = Label {
            text: Rc::from(text),
            live: true,
        };
        if let Some(index) = self.names.iter().position(|n| !n.live) {
            self.names[index] = new;
            return Ok((index + 1) as u16);
        }
        let id = u16::try_from(self.names.len() + 1).map_err(|_| ENOMEM)?;
        self.names.try_reserve(1).map_err(|_| ENOMEM)?;
        self.names.push(new);
        Ok(id)
    }

    pub(crate) fn name_anonymous(&mut self, at: u64, len: u64, ptr: u64) -> Result<u64> {
        if self.parked != 0 || at % PAGE != 0 {
            return Err(EINVAL);
        }
        let text = if ptr == 0 {
            None
        } else {
            // The Linux limit includes the terminator. Empty differs from NULL.
            let text = self.read_c_string(ptr, 80, EINVAL)?;
            if text.bytes().any(|b| {
                !(b' '..=b'~').contains(&b) || matches!(b, b'[' | b']' | b'\\' | b'$' | b'`')
            }) {
                return Err(EINVAL);
            }
            Some(text)
        };
        if len == 0 {
            return Ok(0);
        }
        let bytes = up(len).ok_or(EINVAL)?;
        at.checked_add(bytes).ok_or(EINVAL)?;
        // Inspect the entire extent before editing any area. PROT_NONE is
        // valid and must remain sparse. Real files cannot be renamed here.
        let end = self.checked(at, bytes, 0).map_err(|_| ENOMEM)?;
        let range = &self.areas[self.first(at)..=self.first(end - 1)];
        if range.iter().any(|a| !a.nameable()) {
            return Err(9);
        }
        let id = match text {
            Some(text) => self.intern_name(&text)?,
            None => 0,
        };
        let (first, last) = self.split_range(at, end)?;
        for area in &mut self.areas[first..last] {
            area.name = id;
        }
        self.merge(first, last);
        Ok(0)
    }

    pub(crate) fn map_snapshot(&mut self) -> Result<MapSnapshot> {
        let mut data = String::new();
        for a in &self.areas {
            // Maximum of two 16-digit addresses, 16-digit offset, 20-digit
            // inode, permissions, separators and a 79-byte name per line.
            data.try_reserve(192).map_err(|_| ENOMEM)?;
            let (kind, inode, offset) = match a.shared {
                Some(s) => ('s', s.inode, a.lo.wrapping_add(s.bias)),
                None => ('p', 0, 0),
            };
            // Only addresses from this process and guest inode numbers.
            // No host pointers, path guesses or underlying archive offsets.
            let r = if a.prot & 1 != 0 { 'r' } else { '-' };
            let w = if a.prot & 2 != 0 { 'w' } else { '-' };
            let x = if a.prot & 4 != 0 { 'x' } else { '-' };
            write!(
                data,
                "{:08x}-{:08x} {r}{w}{x}{kind} {offset:08x} 00:00 {inode}",
                a.lo, a.hi
            )
            .map_err(|_| ENOMEM)?;
            if a.name != 0 {
                let prefix = if a.shared.is_some() {
                    "anon_shmem"
                } else {
                    "anon"
                };
                let text = &self.names[a.name as usize - 1].text;
                write!(data, " [{prefix}:{text}]").map_err(|_| ENOMEM)?;
            }
            data.push('\n');
        }
        let owner = self.map_owner.get_or_insert_with(|| Rc::new(())).clone();
        Ok(MapSnapshot {
            owner,
            data: Rc::new(data.into_bytes().into()),
        })
    }

    pub(crate) fn map_data(&self, snapshot: &MapSnapshot) -> Result<Bytes> {
        // Neither an inherited descriptor nor a reused PID grants access
        // to another address space. Exec replaces the identity as well.
        if self
            .map_owner
            .as_ref()
            .is_some_and(|id| Rc::ptr_eq(id, &snapshot.owner))
        {
            Ok(snapshot.data.clone())
        } else {
            Err(13)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::MAP_BASE;

    #[test]
    fn relabel_and_resize_preserve_neighbours_data_and_table_bounds() {
        let mut vm = Memory::default();
        let p = MAP_BASE + PAGE;
        vm.map_as(p, 3 * PAGE, 3, true).unwrap();
        vm.write(p, b"middle\0").unwrap();
        vm.name_anonymous(p + PAGE, PAGE, p).unwrap();
        vm.put(p + PAGE, 47).unwrap();
        for i in 0..128 {
            vm.write(p, format!("arena {i}\0").as_bytes()).unwrap();
            vm.name_anonymous(p, PAGE, p).unwrap();
            assert_eq!(vm.areas.len(), 3);
        }
        assert!(vm.names.len() < 16);
        let label = vm.areas[1].name;
        assert_eq!(&*vm.names[label as usize - 1].text, "middle");
        let moved = vm.mremap(p + PAGE, PAGE, 2 * PAGE, 1).unwrap();
        assert_ne!(moved, p + PAGE);
        assert_eq!(vm.word(moved), Ok(47));
        assert_eq!(vm.areas[vm.first(moved)].name, label);
        assert_eq!(vm.mremap(moved, 2 * PAGE, 3 * PAGE, 0), Ok(moved));
        assert_eq!(vm.areas[vm.first(moved + 2 * PAGE)].name, label);
        assert_eq!(vm.areas[vm.first(p + 2 * PAGE)].name, 0);
    }

    #[test]
    fn sparse_names_merge_and_never_replace_a_regular_shared_file() {
        let mut vm = Memory::default();
        let p = MAP_BASE + PAGE;
        let start = p + PAGE;
        vm.map(p, PAGE, 3).unwrap();
        vm.map_as(start, 3 * PAGE, 0, true).unwrap();
        vm.write(p, b"reserve\0").unwrap();
        vm.name_anonymous(start + PAGE, PAGE, p).unwrap();
        assert_eq!(vm.areas.len(), 4);
        vm.name_anonymous(start, 3 * PAGE, p).unwrap();
        assert_eq!(vm.areas.len(), 2);
        assert!(!vm.areas[1].backed);
        let file = start + 3 * PAGE;
        vm.map(file, 2 * PAGE, 3).unwrap();
        vm.share_with(file, 2 * PAGE, 13, PAGE, true, core::iter::empty())
            .unwrap();
        assert_eq!(vm.name_anonymous(file, PAGE, p), Err(9));
        assert_eq!(vm.name_anonymous(start, 4 * PAGE, 0), Err(9));
        let snapshot = vm.map_snapshot().unwrap();
        let bytes = vm.map_data(&snapshot).unwrap();
        let text = core::str::from_utf8(&bytes).unwrap();
        assert!(text.contains("---p 00000000 00:00 0 [anon:reserve]"));
        assert!(text.contains("rw-s 00001000 00:00 13\n"));
        assert_eq!(vm.areas.len(), 3);
        assert!(Memory::default().map_data(&snapshot).is_err());
        let mut replacement = Memory::default();
        replacement.map_snapshot().unwrap();
        assert!(replacement.map_data(&snapshot).is_err());
    }
}
