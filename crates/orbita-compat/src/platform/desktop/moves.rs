//! Regular file renames on the active login's volume. Both names are read
//! before touching the filesystem. No reboot queue, device or copy fallback.
use super::*;

const REPLACE_EXISTING: u32 = 1;
const ALREADY_EXISTS: u32 = 183;

// DOS devices are not regular files, even with an extension. Do not
// silently publish data under a device name on the Orbita volume.
pub(super) fn device(component: &str) -> bool {
    let stem = component
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ');
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"]
        .iter()
        .any(|name| stem.eq_ignore_ascii_case(name))
    {
        return true;
    }
    let Some((prefix, number)) = stem.split_at_checked(3) else {
        return false;
    };
    (prefix.eq_ignore_ascii_case("COM") || prefix.eq_ignore_ascii_case("LPT"))
        && (matches!(number.as_bytes(), [b'1'..=b'9']) || matches!(number, "¹" | "²" | "³"))
}

impl Files {
    pub(super) fn move_file(
        &mut self,
        mem: &Memory,
        home: &mut DesktopFiles<'_>,
        api: Api,
        [from, to, flags, _]: [u64; 4],
    ) -> Result<u64> {
        let flags = match api {
            Api::MoveFileA | Api::MoveFileW => 0,
            Api::MoveFileExA | Api::MoveFileExW => flags as u32,
            _ => return Err(INVALID),
        };
        if from == 0 || to == 0 || flags & !REPLACE_EXISTING != 0 {
            return Err(INVALID);
        }
        let wide = matches!(api, Api::MoveFileW | Api::MoveFileExW);
        let path = |ptr| {
            let name = text(mem, ptr, wide)?;
            if name.ends_with(['/', '\\']) {
                return Err(3);
            }
            if name.split(['/', '\\']).any(device) {
                return Err(123);
            }
            self.path(home, name)
        };
        let old = path(from)?;
        let new = path(to)?;
        let source = home.lookup(&old, AccessRequest::NONE).map_err(winerror)?;
        if !source.is_file() || source.uid != home.login_uid() {
            return Err(DENIED);
        }
        if old == new {
            return Err(ALREADY_EXISTS);
        }
        // GetFinalPathNameByHandle needs the new name on success. Match
        // live inodes, never stale paths or detached descriptors. Reserve
        // before publication to leave no fallible work after the rename.
        let mut names = Vec::new();
        for file in &mut self.open {
            if file.path == old
                && !file.description.is_deleted()
                && file
                    .description
                    .stat(home)
                    .is_ok_and(|m| m.inode == source.inode)
            {
                names.try_reserve(1).map_err(|_| 8u32)?;
                file.path
                    .try_reserve(new.len().saturating_sub(file.path.len()))
                    .map_err(|_| 8u32)?;
                names.push(&mut file.path);
            }
        }
        // The volume checks both parents, aliases, active login, delete
        // sharing across process tables and open replacement targets.
        home.rename_file(&old, &new, flags == REPLACE_EXISTING, |_| false)
            .map_err(|error| match error {
                FsError::AlreadyExists => ALREADY_EXISTS,
                FsError::NotFound => 3, // Source already resolved. Missing destination parent.
                _ => winerror(error),
            })?;
        for name in names {
            name.clear();
            name.push_str(&new);
        }
        Ok(1)
    }
}
