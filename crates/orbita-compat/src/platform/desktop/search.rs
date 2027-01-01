//! A live Win64 search owns a directory handle and a lexical cursor. It
//! borrows the native volume for each call, including a retry after EFAULT.
use super::*;
use crate::platform::document::{find_record, matches_name};
use orbita_fs::DesktopHandle;

pub(super) struct Search {
    pub(super) token: u64,
    dir: DesktopHandle,
    path: String,
    after: String,
    mask: Vec<u16>,
    exact_case: bool,
    directories: bool,
    exhausted: bool,
}

// Ordinal comparison of UTF-16 code units. A mapping that expands to
// several characters must not change either the mask or '?' positions.
fn fold(unit: u16, exact: bool) -> u16 {
    if exact {
        return unit;
    }
    if unit < 128 {
        return u16::from((unit as u8).to_ascii_uppercase());
    }
    let Some(ch) = char::from_u32(u32::from(unit)) else {
        return unit;
    };
    let mut upper = ch.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(c), None) => u16::try_from(c as u32).unwrap_or(unit),
        _ => unit,
    }
}

fn ordinary(name: &str) -> bool {
    !name.ends_with(['.', ' '])
        && !name.contains(['\\', '/', ':', '"', '<', '>', '|'])
        && !name.chars().any(char::is_control)
}

impl Search {
    pub(super) fn next(
        &mut self,
        mem: &mut Memory,
        home: &DesktopFiles<'_>,
        out: u64,
        wide: bool,
    ) -> Result<()> {
        if self.exhausted {
            return Err(18);
        }
        if out == 0 {
            return Err(INVALID);
        }
        let after = (!self.after.is_empty()).then_some(self.after.as_str());
        let found = home
            .find_entry(self.dir, &self.path, after, |name, meta| {
                (!self.directories || meta.is_directory())
                    && ordinary(name)
                    && !name.contains(['*', '?'])
                    && matches_name(name, &self.mask, |u| fold(u, self.exact_case))
            })
            .map_err(winerror)?;
        let Some((name, meta)) = found else {
            self.exhausted = true;
            return Err(if after.is_none() { 2 } else { 18 });
        };
        // The caller chooses the encoding on each step, even on a retry.
        // The cursor itself always contains an unmodified OrbitaFS name.
        let mut record = [0; 592];
        write_attributes(&mut record, &meta, 28);
        self.after
            .try_reserve(name.len().saturating_sub(self.after.len()))
            .map_err(|_| 8u32)?;
        store(mem, out, find_record(&mut record, name, wide))?;
        self.after.clear();
        self.after.push_str(name);
        Ok(())
    }
}

impl Files {
    pub(super) fn find_first(
        &mut self,
        mem: &mut Memory,
        home: &mut DesktopFiles<'_>,
        api: Api,
        [name, b, c, d]: [u64; 4],
        sp: u64,
    ) -> Result<u64> {
        let wide = matches!(api, Api::FindFirstFileW | Api::FindFirstFileExW);
        let extended = matches!(api, Api::FindFirstFileExA | Api::FindFirstFileExW);
        let (out, exact_case, directories) = if extended {
            // Standard / Basic. A large fetch is a hint, not a change of ABI.
            let flags = parameter(mem, sp, 5)? as u32;
            if b as u32 > 1 || d as u32 > 1 || parameter(mem, sp, 4)? != 0 || flags & !3 != 0 {
                return Err(INVALID);
            }
            (c, flags & 1 != 0, d as u32 == 1)
        } else {
            (b, false, false)
        };
        if name == 0 || out == 0 {
            return Err(INVALID);
        }
        let input = text(mem, name, wide)?;
        let start = input.rfind(['\\', '/']).map_or(0, |i| i + 1);
        let (parent, leaf) = input.split_at(start);
        // A terminal *. asks for names without an extension. Literal
        // trailing dots and spaces remain disallowed, as in CreateFileW.
        let check = if leaf.ends_with("*.") {
            &leaf[..leaf.len() - 1]
        } else {
            leaf
        };
        if leaf.is_empty() || !ordinary(check) {
            return Err(123);
        }
        let units = leaf.encode_utf16().count();
        if units >= 260 || (!wide && leaf.len() >= 260) {
            return Err(206);
        }
        if self.limit_reached() {
            return Err(4);
        }
        let mut mask = Vec::new();
        mask.try_reserve_exact(units).map_err(|_| 8u32)?;
        mask.extend(leaf.encode_utf16().map(|u| fold(u, exact_case)));
        let path = self.path(
            home,
            String::from(if parent.is_empty() { "." } else { parent }),
        )?;
        let dir = home
            .open(&path, AccessRequest::READ, None, false, false, true)
            .map_err(|err| {
                if err == FsError::NotFound {
                    3
                } else {
                    winerror(err)
                }
            })?;
        self.searches.try_reserve(1).map_err(|_| 8u32)?;
        let token = self.next;
        let mut search = Search {
            token,
            dir,
            path,
            after: String::new(),
            mask,
            exact_case,
            directories,
            exhausted: false,
        };
        search.next(mem, home, out, wide)?;
        self.searches.push(search);
        self.next += 1;
        Ok(token)
    }
}
