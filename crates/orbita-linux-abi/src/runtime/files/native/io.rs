//! Shell I/O shares the guest descriptor table and the application's
//! filesystem view. A desktop pathname can never fall back to private data.
use super::{Descriptor, MAX_SCRIPT, Machine, RedirectKind, Result, Shell, assign};
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use crate::store::Bytes;
use alloc::rc::Rc;
use orbita_shell::RedirectSpec;

type Saved = Vec<(i32, Option<Descriptor>)>;

impl Machine<'_> {
    pub(super) fn file_key(&self, name: &str) -> Result<String> {
        self.resolve_file(&self.path_at(&self.cwd, name)?)
    }

    #[cfg(all(any(feature = "source-tools", feature = "source-reexec"), not(any(feature = "tools", target_os = "orbita"))))]
    pub(in crate::runtime) fn source_exec_paths(&self, name: &str) -> Result<(String, String)> {
        let path = self.path_at(&self.cwd, name)?;
        let key = self.program_key(name)?;
        Ok((path, key))
    }

    pub(in crate::runtime) fn program_key(&self, name: &str) -> Result<String> {
        if self.family.root_owner().is_some() {
            return Err(13);
        }
        let key = self.file_key(name)?;
        if self.desktop_path(&key) {
            return Err(13);
        }
        Ok(key)
    }

    // Opening through the real descriptor path enforces ACLs, flags, fd
    // limits and mode masking before a truncate or creation can happen.
    fn redirect_file(&mut self, name: &str, kind: RedirectKind) -> Result<Descriptor> {
        let key = self.file_key(name)?;
        let flags = match kind {
            RedirectKind::Input => 0,
            RedirectKind::Output => 1 | 64 | 512,
            RedirectKind::Append => 1 | 64 | 1024,
        };
        if self.desktop_path(&key) {
            let fd = self.desktop_open(key, name, flags, 0o666)? as i32;
            return self.fds.remove(&fd).ok_or(9);
        }
        if key != "/dev/null" {
            if kind == RedirectKind::Input {
                if self.fs.dirs.contains(&key) {
                    return Err(21);
                }
                if !self.fs.has_file(&key) {
                    return Err(2);
                }
                self.check_owner(&key, 4)?;
            } else {
                self.create(&key, kind == RedirectKind::Output)?;
            }
        }
        let mut fd = Descriptor::new(key.clone(), 0, flags & !(64 | 512));
        fd.lock = Some(self.locks.open(&key));
        Ok(fd)
    }

    pub(super) fn restore_io(&mut self, saved: Saved) {
        for (number, previous) in saved.into_iter().rev() {
            // A temporary redirection does not close the original table
            // entry or remove its registration from the original epoll.
            if let Some(file) = self.fds.remove(&number)
                && file.desktop_file().is_some() && !file.desktop_deleted()
            {
                self.changes.closed(
                    &file.current_path(),
                    file.directory.is_some(),
                    file.status() & 3 != 0,
                );
            }
            if let Some(previous) = previous {
                self.fds.insert(number, previous);
            }
        }
    }

    pub(super) fn redirect_io(&mut self, shell: &Shell<'_>, ops: &[RedirectSpec]) -> Result<Saved> {
        let mut used = [false; 2];
        for op in ops {
            let n = usize::from(op.kind != RedirectKind::Input);
            if used[n] || self.events.has(n as i32) {
                return Err(95);
            }
            used[n] = true;
        }
        let mut saved = Vec::new();
        for op in ops {
            let fd = i32::from(op.kind != RedirectKind::Input);
            let file = shell
                .word(&op.target)
                .and_then(|name| self.redirect_file(&name, op.kind));
            match file {
                Ok(file) => saved.push((fd, self.fds.insert(fd, file))),
                Err(e) => {
                    self.restore_io(saved);
                    return Err(e);
                }
            }
        }
        Ok(saved)
    }

    fn input_bytes(&self) -> Result<Bytes> {
        let fd = self.fd(0)?;
        if fd.status() & 0x20_0000 != 0 || fd.status() & 3 == 1 {
            return Err(9);
        }
        if self.events.has(0) || fd.proc_data.is_some() || fd.audio.is_some() {
            // An asynchronous producer needs a guest scheduling point.
            return Err(95);
        }
        #[cfg(not(feature = "tools"))]
        if let Some(v) = &fd.input {
            return Ok(Rc::new(crate::store::Content::window(
                v.clone(),
                0..v.len(),
            )));
        }
        if fd.console() || fd.path == "/dev/null" {
            return Ok(Rc::new(Vec::new().into()));
        }
        self.file_data(0)
    }

    pub(super) fn cat_stdin(&mut self) -> Result<()> {
        let data = self.input_bytes()?;
        let offset = self.fd(0)?.offset.clone();
        let rest = data.get(offset.get()..).unwrap_or_default();
        self.send_native(rest)?;
        offset.set(offset.get() + rest.len());
        Ok(())
    }

    // Single-variable read, optionally raw. Unsupported splitting or escape
    // rules return an error without consuming the open description.
    pub(super) fn read_line(&self, shell: &mut Shell<'_>, words: &[String]) -> Result<i32> {
        let (name, raw) = match words {
            [name] if !name.starts_with('-') => (name, false),
            [flag, name] if flag == "-r" => (name, true),
            _ => return Err(95),
        };
        if name.as_bytes().first().is_none_or(u8::is_ascii_digit)
            || shell.value("IFS").is_some_and(|s| s != " \t\n")
        {
            return Err(95);
        }
        let data = self.input_bytes()?;
        let offset = &self.fd(0)?.offset;
        let start = offset.get();
        let rest = data.get(start..).unwrap_or_default();
        let newline = rest.iter().take(MAX_SCRIPT + 1).position(|b| *b == b'\n');
        let len = newline.unwrap_or(rest.len());
        if len > MAX_SCRIPT {
            return Err(7);
        }
        let line = core::str::from_utf8(&rest[..len]).map_err(|_| 84)?;
        if line.contains('\0') || (!raw && line.contains('\\')) {
            return Err(95);
        }
        assign(&mut shell.env, name, line.trim_matches([' ', '\t']))?;
        offset.set(start + len + usize::from(newline.is_some()));
        Ok(i32::from(newline.is_none()))
    }

    pub(super) fn command_data(&mut self, key: &str, name: &str) -> Result<Bytes> {
        if self.desktop_path(key) {
            let fd = self.desktop_open(key.into(), name, 0, 0)? as i32;
            let result = self.file_data(fd);
            self.close_fd(fd);
            return result;
        }
        self.check_owner(key, 4)?;
        self.fs.file(key)
    }

    pub(super) fn copy_data(&mut self, from: &str, to: &str) -> Result<()> {
        let src = self.file_key(from)?;
        let mut dst = self.file_key(to)?;
        let dir = if self.desktop_path(&dst) {
            match self.desktop_lookup(&dst, 0) {
                Ok(m) => m.is_directory(),
                Err(2) => false,
                Err(e) => return Err(e),
            }
        } else {
            self.fs.dirs.contains(&dst)
        };
        if dir {
            let name = from.rsplit('/').next().ok_or(22)?;
            dst = self.file_key(&self.path_at(&dst, name)?)?;
        } else if super::super::lookup::directory_suffix(to) {
            return Err(20);
        }
        if src == dst {
            return Err(22);
        }
        let data = self.command_data(&src, from)?;
        if self.desktop_path(&dst) {
            let fd = self.desktop_open(dst.clone(), &dst, 1 | 64 | 512, 0o666)? as i32;
            let result = self.write_bytes(fd, &data, None);
            self.close_fd(fd);
            return if result? == data.len() as u64 {
                Ok(())
            } else {
                Err(5)
            };
        }
        self.create(&dst, true)?;
        #[cfg(all(feature = "demand-libraries", not(feature = "tools")))]
        self.fs.pending.files.remove(&dst);
        self.fs.files.insert(dst, data);
        Ok(())
    }
}
