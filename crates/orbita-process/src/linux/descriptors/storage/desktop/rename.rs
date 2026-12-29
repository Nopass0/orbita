//! Resolve both endpoints before touching the native desktop volume.
//! Private paths, directories and unsupported modes cannot replace files.
use super::*;

impl Storage {
    pub(in crate::linux::descriptors::storage) fn desktop_rename(
        &mut self,
        view: &mut DesktopFiles<'_>,
        files: &mut Files,
        cwd: &[u8],
        mem: &impl Memory,
        call: (u64, [u64; 6]),
    ) -> Result<u64> {
        let (nr, [a, b, c, d, e, _]) = call;
        let flags = if nr == 316 { e as u32 } else { 0 };
        if flags & !1 != 0 {
            return Err(INVALID);
        }
        let (src, old, dst, new) = if nr == 82 {
            (CWD, a, CWD, b)
        } else {
            (a, b, c, d)
        };
        let mut endpoint = |fd, ptr| -> Result<String> {
            let raw = string(mem, ptr)?;
            if raw.is_empty() {
                return Err(NO_ENTRY);
            }
            if matches!(
                raw.trim_end_matches('/').rsplit('/').next(),
                Some("." | "..")
            ) {
                return Err(INVALID);
            }
            if !raw.starts_with('/') && fd as i32 != -100 {
                check_dir(view, files.handle(fd)?)?;
            }
            let name = self.canonical(view, path(files, cwd, fd, raw)?)?;
            if name == HOME {
                return Err(errno(FsError::Busy));
            }
            Ok(name)
        };
        let from = endpoint(src, old)?;
        let to = endpoint(dst, new)?;
        match (contains(&from), contains(&to)) {
            (true, true) => {}
            (false, false) => return Err(DENIED),
            _ => return Err(errno(FsError::CrossDeviceLink)),
        }

        let inode = view
            .lookup(&from, AccessRequest::NONE)
            .map_err(errno)?
            .inode;
        // Keep any existing open source descriptions on the moved inode.
        // Reserve the new spelling first so no fallible step follows commit.
        let source = |h: &Handle| h.desktop.is_some() && h.inode == inode;
        for object in &mut files.objects {
            if let Kind::File(h) = &mut object.kind
                && source(h)
            {
                h.name
                    .try_reserve(to.len().saturating_sub(h.name.len()))
                    .map_err(|_| -12i64 as u64)?;
            }
        }
        view.rename_posix(&from, &to, flags == 0).map_err(errno)?;
        for object in &mut files.objects {
            if let Kind::File(h) = &mut object.kind
                && source(h)
            {
                h.name.clear();
                h.name.push_str(&to);
            }
        }
        Ok(0)
    }
}
