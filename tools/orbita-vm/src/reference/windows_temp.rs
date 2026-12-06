//! Give Windows QEMU a normal DOS path to the already-owned scratch directory.

const EXTENDED: [u16; 4] = [92, 92, 63, 92];
// Win32's legacy 260-unit path limit includes NUL. Leave headroom for
// QEMU's appended slash, temporary basename and suffix.
const QEMU_TEMP_DIR_LIMIT: usize = 236;

/// Borrow an absolute, local-drive DOS path in UTF-16, if representable.
/// Removing the extended prefix is not itself proof of directory identity.
fn plain_drive_units(wide: &[u16]) -> Option<&[u16]> {
    let tail = wide.strip_prefix(&EXTENDED).unwrap_or(wide);
    let [drive, 58, 92, ..] = tail else { return None };
    let letter = (65..=90).contains(drive) || (97..=122).contains(drive);
    if !letter || tail.len() <= 3 || tail.len() > QEMU_TEMP_DIR_LIMIT
        || tail[3..].iter().any(|c| matches!(c, 0 | 47 | 58))
    {
        return None;
    }
    Some(tail)
}

/// Expose only an ordinary spelling that resolves to the same scratch directory.
#[cfg(windows)]
pub(super) fn for_qemu(directory: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    use std::{
        ffi::OsString,
        fs,
        io::{Error, ErrorKind},
        os::windows::ffi::{OsStrExt, OsStringExt},
        path::PathBuf,
    };

    let owned = fs::canonicalize(directory)?;
    let wide: Vec<_> = owned.as_os_str().encode_wide().collect();
    let plain = plain_drive_units(&wide).ok_or_else(|| Error::new(
        ErrorKind::InvalidInput,
        "QEMU temporary directory must use a short absolute path on a local drive",
    ))?;
    let child_path = PathBuf::from(OsString::from_wide(plain));
    if fs::canonicalize(&child_path)? != owned {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "Windows path normalization changes the QEMU temporary directory",
        ));
    }
    Ok(child_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_ordinary_and_extended_drive_paths_without_losing_unicode() {
        for normal in [r"D:\a\Orbita VM sessions\qemu-temp", r"c:\Рабочая папка\qemu-temp"] {
            let plain: Vec<u16> = normal.encode_utf16().collect();
            let extended = [EXTENDED.as_slice(), &plain].concat();
            assert_eq!(plain_drive_units(&plain), Some(plain.as_slice()));
            assert_eq!(plain_drive_units(&extended), Some(plain.as_slice()));
        }
    }

    #[test]
    fn rejects_unsupported_prefixes_and_paths_exceeding_the_budget() {
        for p in [r"\\?\UNC\srv\share", r"\\srv\share", r"C:qemu-temp", "C:/qemu-temp", r"C:\qemu-temp:stream", "not-a-path"] {
            assert_eq!(plain_drive_units(&p.encode_utf16().collect::<Vec<_>>()), None);
        }
        let p = format!("D:\\{}", "x".repeat(QEMU_TEMP_DIR_LIMIT - 3));
        assert!(plain_drive_units(&p.encode_utf16().collect::<Vec<_>>()).is_some());
        let long = p + "x";
        assert_eq!(plain_drive_units(&long.encode_utf16().collect::<Vec<_>>()), None);
    }
}
