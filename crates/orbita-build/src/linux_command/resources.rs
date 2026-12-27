//! Import only data explicitly requested beneath the private sysroot.
//! Input paths are guest paths, never names in the build host's /usr/share.
use super::{Error, Path, bounded, command, io};
use std::collections::BTreeMap;
use std::fs;

pub(super) fn collect(
    root: &Path,
    program: &str,
    paths: &[String],
) -> io::Result<Vec<(String, Vec<u8>)>> {
    let mut import = Import {
        root,
        program,
        files: BTreeMap::new(),
        remaining: command::MAX_RESOURCE_BYTES,
        entries: command::MAX_RESOURCES * 2,
    };
    for path in paths {
        let before = import.files.len();
        import.add(path)?;
        if import.files.len() == before {
            return Err(Error::other(format!("{path}: no regular data files")));
        }
    }
    Ok(import.files.into_iter().collect())
}

struct Import<'a> {
    root: &'a Path,
    program: &'a str,
    files: BTreeMap<String, Vec<u8>>,
    remaining: usize,
    entries: usize,
}

impl Import<'_> {
    fn add(&mut self, guest: &str) -> io::Result<()> {
        if self.entries == 0 || !command::resource_path_for(self.program, guest) {
            return Err(Error::other(format!(
                "{guest}: expected data below /usr/share, /etc/fonts or /opt/{}",
                self.program
            )));
        }
        self.entries -= 1;
        let mut path = self.root.to_owned();
        for part in guest[1..].split('/') {
            path.push(part);
            if fs::symlink_metadata(&path)?.is_symlink() {
                return Err(Error::other(format!("{guest}: resource link not allowed")));
            }
        }
        let path = path.canonicalize()?;
        if !path.starts_with(self.root) {
            return Err(Error::other(format!("{guest}: resource outside sysroot")));
        }
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            for entry in path.read_dir()? {
                let name = entry?
                    .file_name()
                    .into_string()
                    .map_err(|_| Error::other("non-UTF-8 data filename"))?;
                self.add(&format!("{guest}/{name}"))?;
            }
            return Ok(());
        }
        if !meta.is_file()
            || self.files.contains_key(guest)
            || self.files.len() >= command::MAX_RESOURCES
        {
            return Err(Error::other(format!(
                "{guest}: expected a unique regular resource"
            )));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o111 != 0 {
                return Err(Error::other(format!("{guest}: executable data file")));
            }
        }
        self.remaining = self
            .remaining
            .checked_sub(8 + guest.len())
            .ok_or_else(|| Error::other("resource names exceed command data limit"))?;
        let data = bounded(&path, self.remaining as u64)?;
        if !command::resource_data(&data) {
            return Err(Error::other(format!(
                "{guest}: executable header in data file"
            )));
        }
        self.remaining -= data.len();
        self.files.insert(guest.to_owned(), data);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_explicit_files_or_subtrees_without_leaking_the_build_host() {
        let base = std::env::temp_dir().join(format!("orbita-resources-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let base = base.canonicalize().unwrap();
        let root = base.join("root");
        let dir = root.join("usr/share/icons");
        fs::create_dir_all(dir.join("app")).unwrap();
        fs::write(dir.join("app/icon.png"), b"icon").unwrap();
        fs::write(dir.join("close.png"), b"x").unwrap();
        fs::write(root.join("usr/share/hidden"), b"unrelated").unwrap();
        let read = |s: &str| collect(&root, "demo", &[s.into()]);
        let locales = root.join("opt/demo/locales");
        fs::create_dir_all(&locales).unwrap();
        fs::write(locales.join("en.pak"), b"locale").unwrap();
        assert_eq!(read("/opt/demo/locales").unwrap()[0].1, b"locale");
        assert!(collect(&root, "other", &["/opt/demo/locales".into()]).is_err());
        fs::write(root.join("opt/demo/demo"), b"text").unwrap();
        assert!(read("/opt/demo/demo").is_err());
        assert_eq!(
            read("/usr/share/icons").unwrap(),
            [
                ("/usr/share/icons/app/icon.png".into(), b"icon".to_vec()),
                ("/usr/share/icons/close.png".into(), b"x".to_vec()),
            ]
        );
        assert_eq!(read("/usr/share/icons/app/icon.png").unwrap().len(), 1);
        assert!(
            collect(
                &root,
                "demo",
                &["/usr/share/icons".into(), "/usr/share/icons/app".into()]
            )
            .is_err()
        );
        for path in [
            "/etc/passwd",
            "usr/share/icons",
            "/usr/share/../etc",
            "/",
            "/usr/share/missing",
        ] {
            assert!(read(path).is_err());
        }
        fs::write(dir.join("program"), b"\x7fELF").unwrap();
        assert!(read("/usr/share/icons").is_err());
        fs::remove_file(dir.join("program")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt, symlink};
            fs::set_permissions(dir.join("close.png"), fs::Permissions::from_mode(0o755)).unwrap();
            assert!(read("/usr/share/icons/close.png").is_err());
            symlink(&dir, root.join("usr/share/alias")).unwrap();
            assert!(read("/usr/share/alias/app/icon.png").is_err());
            fs::write(base.join("external"), b"external").unwrap();
            symlink(base.join("external"), dir.join("app/escape")).unwrap();
            assert!(read("/usr/share/icons/app").is_err());
        }
        fs::remove_dir_all(&base).unwrap();
    }
}
