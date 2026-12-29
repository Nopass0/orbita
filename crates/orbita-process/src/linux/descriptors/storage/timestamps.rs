//! x86-64 timestamp syscalls. Times are decoded in full before resolving
//! or changing an inode, including the two timeval and legacy utime forms.
use super::*;

const AT_NOFOLLOW: u64 = 0x100;
const AT_EMPTY: u64 = 0x1000;
const NOW: u64 = (1 << 30) - 1;
const OMIT: u64 = NOW - 1;
const OVERFLOW: u64 = -75i64 as u64;
const NOT_OWNER: u64 = -1i64 as u64;

struct Update {
    now: i64,
    pair: Option<[Option<i64>; 2]>,
}

impl Update {
    fn read(mem: &impl Memory, nr: u64, addr: u64) -> Result<Option<Self>> {
        let clock = || i64::try_from(mem.file_clock_ns().ok_or(IO)?).map_err(|_| OVERFLOW);
        if addr == 0 {
            return Ok(Some(Self {
                now: clock()?,
                pair: None,
            }));
        }
        let stride = if nr == 132 { 8 } else { 16 };
        addr.checked_add(2 * stride as u64 - 1).ok_or(FAULT)?;
        let input = mem.read(addr, 2 * stride).ok_or(FAULT)?;
        let word = |pos| u64::from_le_bytes(input[pos..pos + 8].try_into().unwrap());
        let mut pair = [None; 2];
        let mut use_clock = [false; 2];
        for i in 0..2 {
            let at = i * stride;
            let nanos = match nr {
                132 => 0,
                235 | 261 => {
                    let us = word(at + 8);
                    if us >= 1_000_000 {
                        return Err(INVALID);
                    }
                    us * 1_000
                }
                _ => word(at + 8),
            };
            match nanos {
                NOW => use_clock[i] = true,
                OMIT => {}
                0..1_000_000_000 => {
                    pair[i] = Some(
                        orbita_fs::FileTimes::compose(word(at) as i64, nanos).ok_or(OVERFLOW)?,
                    );
                }
                _ => return Err(INVALID),
            }
        }
        // OMIT/OMIT does not consult the path, descriptor or clock.
        if pair == [None; 2] && use_clock == [false; 2] {
            return Ok(None);
        }
        let now = clock()?;
        for (time, current) in pair.iter_mut().zip(use_clock) {
            if current {
                *time = Some(now);
            }
        }
        Ok(Some(Self {
            now,
            pair: (use_clock != [true; 2]).then_some(pair),
        }))
    }

    fn owner(&self, view: &DesktopFiles<'_>, meta: InodeMetadata) -> Result<()> {
        if self.pair.is_some() && meta.uid != view.login_uid() {
            return Err(NOT_OWNER);
        }
        Ok(())
    }
}

impl Storage {
    pub(super) fn set_times(
        &mut self,
        files: &Files,
        cwd: &[u8],
        mem: &impl Memory,
        call: (u64, [u64; 6]),
        mut home: Option<&mut DesktopFiles<'_>>,
    ) -> Result<u64> {
        let (nr, [a, b, c, d, _, _]) = call;
        let (dir, ptr, input, flags) = match nr {
            132 | 235 => (CWD, a, b, 0),
            261 => (a, b, c, 0),
            280 => (a, b, c, d as u32 as u64),
            _ => return Err(INVALID),
        };
        if flags & !(AT_NOFOLLOW | AT_EMPTY) != 0 {
            return Err(INVALID);
        }
        let Some(update) = Update::read(mem, nr, input)? else {
            return Ok(0);
        };
        let at_cwd = dir as i32 == -100;
        let name = if ptr == 0 {
            if at_cwd {
                return Err(FAULT);
            }
            if flags & AT_NOFOLLOW != 0 {
                return Err(INVALID);
            }
            String::new()
        } else {
            let name = string(mem, ptr)?;
            if name.is_empty() && flags & AT_EMPTY == 0 {
                return Err(NO_ENTRY);
            }
            name
        };
        let meta = if name.is_empty() && !at_cwd {
            let handle = files.handle(dir)?;
            if ptr == 0
                && files
                    .object(files.id(dir).ok_or(BAD_FD)?)
                    .ok_or(BAD_FD)?
                    .flags
                    & PATH
                    != 0
            {
                return Err(BAD_FD);
            }
            if let Some(file) = &handle.desktop {
                let view = home.ok_or(DENIED)?;
                update.owner(view, file.stat(view).map_err(errno)?)?;
                file.set_times(view, update.now, update.pair)
                    .map_err(errno)?;
                return Ok(0);
            }
            if self.desktop && !handle.name.starts_with("/tmp/") {
                return Err(DENIED);
            }
            self.private
                .volume()?
                .stat_inode(handle.inode)
                .map_err(errno)?
        } else {
            if let Some(view) = home.as_deref()
                && !at_cwd
                && !name.starts_with('/')
            {
                desktop::check_dir(view, files.handle(dir)?)?;
            }
            let mut name = if name.is_empty() {
                String::from_utf8(cwd.to_vec()).map_err(|_| INVALID)?
            } else {
                path(files, cwd, dir, name)?
            };
            if let Some(view) = home.as_deref_mut() {
                name = self.canonical(view, name)?;
                if desktop::contains(&name) {
                    // The active login view forbids aliases and symlinks.
                    let file = view
                        .open(&name, AccessRequest::NONE, None, false, false, false)
                        .map_err(errno)?;
                    update.owner(view, view.stat(file).map_err(errno)?)?;
                    view.set_times(file, update.now, update.pair)
                        .map_err(errno)?;
                    return Ok(0);
                }
                if !name.starts_with("/tmp/") {
                    return Err(DENIED);
                }
            }
            let fs = self.private.volume()?;
            if flags & AT_NOFOLLOW != 0 {
                fs.stat_path_nofollow(&name)
            } else {
                fs.stat_path(&name)
            }
            .map_err(errno)?
        };
        let inode = self.mutable(meta)?;
        self.private
            .volume()?
            .set_times_inode(inode, update.now, update.pair)
            .map_err(errno)?;
        Ok(0)
    }
}
