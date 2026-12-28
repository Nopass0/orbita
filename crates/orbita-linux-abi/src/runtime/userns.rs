//! Unprivileged user namespaces below an invocation's initial credentials.
//! The kernel identity of every participant remains 1000:1000. A mapping
//! changes its representation in a particular namespace, never ownership,
//! permission checks or the rights of another process family.
use super::{Machine, Result, process::Family};
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use crate::store::Bytes;
use alloc::rc::Rc;
use core::cell::Cell;

pub(super) const NEWUSER: u64 = 0x1000_0000;
pub(super) const NAMESPACES: u64 = 0x7e02_0000;
const OUTER: u32 = 1000;
const OVERFLOW: u32 = 65534;
pub(super) const DIRECTORY: &str = "/proc/self/ns";
pub(super) const USER: &str = "/proc/self/ns/user";
pub(super) const CONTROLS: [&str; 3] = [
    "/proc/self/uid_map",
    "/proc/self/gid_map",
    "/proc/self/setgroups",
];

#[derive(Default, Clone)]
pub(super) struct Namespace(Option<Rc<Maps>>);

// The outside IDs are relative to the immediate parent. Keep a snapshot,
// not a chain of namespaces. Both maps must already be immutable.
pub(super) struct Parent {
    uid: u32,
    gid: u32,
    depth: u8,
    deny_groups: bool,
}

struct Maps {
    parent: Parent,
    // PIDs are monotonic inside Family and never reused. Only the new
    // process can initialize its maps, and only before its first exec.
    owner: u64,
    uid: Cell<Option<u32>>,
    gid: Cell<Option<u32>>,
    deny_groups: Cell<bool>,
}

#[derive(Clone, Copy)]
enum Entry {
    Uid,
    Gid,
    Groups,
}

// Bind an open description to a specific namespace. Never consult a
// pathname in the ordinary writable overlay for either reads or writes.
#[derive(Clone)]
pub(super) struct Control {
    maps: Option<Rc<Maps>>,
    entry: Entry,
}

impl Parent {
    pub(super) fn child(self, owner: u64) -> Namespace {
        Namespace(Some(Rc::new(Maps {
            owner,
            uid: Cell::new(None),
            gid: Cell::new(None),
            deny_groups: Cell::new(self.deny_groups),
            parent: self,
        })))
    }

    fn outside(&self, entry: Entry) -> u32 {
        if matches!(entry, Entry::Gid) {
            self.gid
        } else {
            self.uid
        }
    }
}

impl Namespace {
    pub(super) fn parent(&self) -> Result<Parent> {
        let depth = self.0.as_ref().map_or(1, |m| m.parent.depth + 1);
        if depth > 32 {
            return Err(28);
        }
        Ok(Parent {
            uid: self.mapped(false).ok_or(1)?,
            gid: self.mapped(true).ok_or(1)?,
            depth,
            deny_groups: self.0.as_ref().is_some_and(|m| m.deny_groups.get()),
        })
    }

    // Process IDs are monotonic inside an invocation. For the same
    // creator, each unshare increases depth. Reserve six low bits for
    // levels 0..=32 and keep these IDs apart from normal overlay inodes.
    // No guest sees a Rust pointer or ID from another invocation.
    pub(super) fn inode(&self) -> u64 {
        (1 << 40)
            | self
                .0
                .as_ref()
                .map_or(0, |m| (m.owner << 6) | u64::from(m.parent.depth))
    }

    pub(super) fn target(&self) -> String {
        format!("user:[{}]", self.inode())
    }

    // Only the original owner of a direct child user namespace can
    // create the private authority domain below its own PID namespace.
    pub(super) fn direct_owner(&self, pid: u64) -> bool {
        self.0.as_ref().is_some_and(|m| m.owner == pid && m.parent.depth == 1)
    }

    pub(super) fn initial(&self) -> bool {
        self.0.is_none()
    }

    // Never use the overflow value to authorize an ID supplied by a task.
    pub(super) fn mapped(&self, group: bool) -> Option<u32> {
        match &self.0 {
            None => Some(OUTER),
            Some(m) if group => m.gid.get(),
            Some(m) => m.uid.get(),
        }
    }

    pub(super) fn uid(&self) -> u32 {
        self.mapped(false).unwrap_or(OVERFLOW)
    }

    pub(super) fn gid(&self) -> u32 {
        self.mapped(true).unwrap_or(OVERFLOW)
    }

    pub(super) fn ids(&self) -> (u32, u32) {
        (self.uid(), self.gid())
    }

    pub(super) fn control(&self, path: &str) -> Option<Control> {
        let entry = match CONTROLS.iter().position(|key| *key == path)? {
            0 => Entry::Uid,
            1 => Entry::Gid,
            _ => Entry::Groups,
        };
        // The caller probes setgroups before clone to decide whether to
        // irrevocably disable it in the child. Only the latter has maps.
        if self.initial() && !matches!(entry, Entry::Groups) {
            return None;
        }
        Some(Control {
            maps: self.0.clone(),
            entry,
        })
    }
}

// One line, three unsigned decimal fields. Validate the entire record
// before touching any state. Only the caller's single outside ID exists.
fn parse_map(data: &[u8], expected: u32) -> Result<u32> {
    let line = data.strip_suffix(b"\n").unwrap_or(data);
    let mut fields = line
        .split(|&c| matches!(c, b' ' | b'\t'))
        .filter(|s| !s.is_empty());
    let mut number = || -> Result<u32> {
        let field = fields.next().ok_or(22)?;
        if !field.iter().all(u8::is_ascii_digit) {
            return Err(22);
        }
        core::str::from_utf8(field)
            .map_err(|_| 22)?
            .parse()
            .map_err(|_| 22)
    };
    let inner = number()?;
    let outer = number()?;
    let count = number()?;
    if fields.next().is_some() || inner == u32::MAX || outer == u32::MAX || count == 0 {
        return Err(22);
    }
    if outer != expected || count != 1 {
        return Err(1);
    }
    Ok(inner)
}

impl Control {
    pub(super) fn read_only(&self) -> bool {
        self.maps.is_none()
    }

    fn belongs_to(&self, family: &Family) -> bool {
        match (&self.maps, &family.userns().0) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }

    pub(super) fn read(&self, family: &Family) -> Result<Bytes> {
        if !self.belongs_to(family) {
            return Err(1);
        }
        let Some(maps) = &self.maps else {
            // No inherited restriction. This grants no CAP_SETGID.
            return Ok(Rc::new(b"allow\n".to_vec().into()));
        };
        let bytes = match self.entry {
            Entry::Groups if maps.deny_groups.get() => b"deny\n".to_vec(),
            Entry::Groups => b"allow\n".to_vec(),
            entry => family
                .userns()
                .mapped(matches!(entry, Entry::Gid))
                .map_or_else(Vec::new, |inner| {
                    let outer = maps.parent.outside(entry);
                    format!("{inner:10} {outer:10} {:10}\n", 1).into_bytes()
                }),
        };
        Ok(Rc::new(bytes.into()))
    }

    pub(super) fn write(&self, family: &Family, offset: usize, data: &[u8]) -> Result<()> {
        let maps = self.maps.as_ref().ok_or(1)?;
        if !self.belongs_to(family) || !family.can_map(maps.owner) {
            return Err(1);
        }
        if offset != 0 || data.is_empty() || data.len() >= 4096 {
            return Err(22);
        }
        match self.entry {
            Entry::Groups => {
                if maps.gid.get().is_some() {
                    return Err(1);
                }
                match data.strip_suffix(b"\n").unwrap_or(data) {
                    b"deny" => maps.deny_groups.set(true),
                    b"allow" => return Err(1),
                    _ => return Err(22),
                }
            }
            entry => {
                let target = match entry {
                    Entry::Uid => &maps.uid,
                    _ if maps.deny_groups.get() => &maps.gid,
                    _ => return Err(1),
                };
                if target.get().is_some() {
                    return Err(1);
                }
                target.set(Some(parse_map(data, maps.parent.outside(entry))?));
            }
        }
        Ok(())
    }
}

impl Machine<'_> {
    pub(super) fn credentials(&mut self, n: u64, [a, b, c, _, _, _]: [u64; 6]) -> Result<u64> {
        let ns = self.family.userns();
        let group = matches!(n, 104 | 106 | 108 | 119 | 120);
        let id = ns.mapped(group);
        let visible = id.unwrap_or(OVERFLOW);
        match n {
            102 | 104 | 107 | 108 => Ok(u64::from(visible)),
            118 | 120 => {
                for address in [a, b, c] {
                    self.vm.writable(address, 4)?;
                }
                for address in [a, b, c] {
                    self.vm.write(address, &visible.to_le_bytes())?;
                }
                Ok(0)
            }
            // No supplementary groups or credential transitions. The only
            // acceptable assignment is the already mapped, unchanged ID.
            115 if (a as i32) >= 0 => Ok(0),
            115 => Err(22),
            117 | 119
                if [a, b, c]
                    .iter()
                    .all(|&v| v as u32 == u32::MAX || Some(v as u32) == id) =>
            {
                Ok(0)
            }
            105 | 106 if Some(a as u32) == id => Ok(0),
            _ => Err(1),
        }
    }
}

#[cfg(test)]
mod tests;
