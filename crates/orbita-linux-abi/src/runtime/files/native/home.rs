//! Path operations in the borrowed desktop tree. Never populate a shadow
//! directory in the command image, even on a lookup or permission error.
use super::super::{desktop, lookup};
use super::{Machine, Result, store};
#[cfg(not(feature = "tools"))]
use crate::prelude::*;

impl Machine<'_> {
    pub(super) fn home_test(&self, key: &str, name: &str, op: &str) -> Result<bool> {
        let mode = match op {
            "-e" | "-s" | "-f" | "-d" => 0,
            "-r" => 4,
            "-w" => 2,
            "-x" => 1,
            _ => return Err(22),
        };
        let m = match self.desktop_lookup(key, mode) {
            Ok(m) => m,
            Err(2 | 13 | 20) => return Ok(false),
            Err(e) => return Err(e),
        };
        if lookup::directory_suffix(name) && !m.is_directory() {
            return Ok(false);
        }
        Ok(match op {
            "-d" => m.is_directory(),
            "-f" => m.is_file(),
            "-s" => m.size_bytes != 0,
            _ => true,
        })
    }

    pub(super) fn home_mkdir(&mut self, key: &str, parents: bool) -> Result<()> {
        let mut next = key;
        let mut missing = Vec::new();
        loop {
            match self.desktop_lookup(next, 0) {
                Ok(m) => {
                    if !parents && missing.is_empty() {
                        return Err(17);
                    }
                    if !m.is_directory() {
                        return Err(20);
                    }
                    self.desktop_lookup(next, 1)?;
                    break;
                }
                Err(2) if next != "/home/user" => {
                    if !parents && !missing.is_empty() {
                        return Err(2);
                    }
                    missing.push(next);
                    next = store::parent(next);
                }
                Err(e) => return Err(e),
            }
        }
        let mode = self.family.mode(0o777) as u16;
        for path in missing.into_iter().rev() {
            let permissions = if path == key { mode } else { mode | 0o300 };
            self.desktop_files
                .as_mut()
                .ok_or(2)?
                .mkdir(path, permissions)
                .map_err(desktop::errno)?;
            self.changes.created(path, true);
        }
        Ok(())
    }

    pub(super) fn home_touch(&mut self, key: String, name: &str) -> Result<()> {
        // The volume does not yet expose utimens. Never report a successful
        // timestamp change by updating the private tree's metadata.
        match self.desktop_lookup(&key, 0) {
            Ok(_) => return Err(95),
            Err(2) => {}
            Err(e) => return Err(e),
        }
        let fd = self.desktop_open(key, name, 1 | 64 | 128, 0o666)? as i32;
        self.close_fd(fd);
        Ok(())
    }

    pub(super) fn command_remove(&mut self, name: &str) -> Result<()> {
        let path = self.path_at(&self.cwd, name)?;
        if matches!(
            name.trim_end_matches('/').rsplit('/').next(),
            Some("." | "..")
        ) {
            return Err(22);
        }
        let key = self.unfollowed(&path)?;
        if name.ends_with('/') && !self.is_directory(&key) {
            return Err(self.directory_error(&key));
        }
        if self.desktop_path(&key) {
            return self.desktop_remove(&key, false).map(|_| ());
        }
        if self.fs.dirs.contains(&key) {
            return Err(21);
        }
        if !self.fs.has_file(&key) && !self.fs.links.contains_key(&key) {
            return Err(2);
        }
        self.check_owner(store::parent(&key), 3)?;
        self.unlink_entry(&key);
        Ok(())
    }
}
