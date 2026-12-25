//! RAM-backed, versioned desktop resources shared by the shell and compositor.
//! File reads and validation happen only at installation or on changed revisions.
use alloc::{format, string::String};
use orbita_fs::{FsError, InodeId, MemoryVolume, diskfs::manual_packages::PackageName};

const LIMIT: usize = 8192;

type Stamp = (InodeId, u64);

/// Watch one pair of HTML and CSS resources. A user file shadows only its
/// corresponding stock file. Both selected files are validated together.
pub struct Design {
    stock: String,
    user: String,
    revision: Option<u64>,
    seen: Option<Result<[Stamp; 2], FsError>>,
}

impl Design {
    /// Resolve a canonical package identifier or the reserved shell design.
    pub fn new(id: &str) -> Option<Self> {
        let name = PackageName::parse(id)?.as_str();
        let path = if name == "shell" {
            String::from("shell")
        } else {
            format!("apps/{name}")
        };
        Some(Self {
            stock: format!("/system/ui/{path}"),
            user: format!("/home/user/ui/{path}"),
            revision: None,
            seen: None,
        })
    }

    /// Publish bundled resources to the RAM system tree. Never modify overrides.
    pub fn install(&self, fs: &mut MemoryVolume, html: &str, css: &str) -> Result<(), FsError> {
        if html.len() > LIMIT || css.len() > LIMIT {
            return Err(FsError::Corrupted);
        }
        fs.create_dir_all(&self.stock)?;
        for (file, data) in [("layout.html", html), ("style.css", css)] {
            fs.replace_file_path(&format!("{}/{file}", self.stock), data.as_bytes())?;
        }
        Ok(())
    }

    /// Whether this watch has never checked a candidate.
    pub fn is_new(&self) -> bool {
        self.revision.is_none()
    }

    /// Publish an extra package's initial resources only in a fresh directory.
    /// Reuse a previously registered pair if both resources match exactly.
    pub fn register(&self, fs: &mut MemoryVolume, html: &str, css: &str) -> bool {
        if fs.stat_path_nofollow(&self.stock) == Err(FsError::NotFound) {
            return self.install(fs, html, css).is_ok();
        }
        [("layout.html", html), ("style.css", css)]
            .into_iter()
            .all(|(file, data)| {
                let Ok(meta) = fs.stat_path_nofollow(&format!("{}/{file}", self.stock)) else {
                    return false;
                };
                meta.is_file()
                    && fs.regular_file_range(meta.inode, 0, LIMIT + 1) == Ok(data.as_bytes())
            })
    }

    fn stamp(&self, fs: &MemoryVolume) -> Result<[Stamp; 2], FsError> {
        let use_stock = match fs.stat_path(&format!("{}/.source", self.user)) {
            Ok(meta) => match fs.regular_file_range(meta.inode, 0, 8)? {
                b"system" => true,
                b"user" => false,
                _ => return Err(FsError::Corrupted),
            },
            Err(FsError::NotFound) => false,
            Err(err) => return Err(err),
        };
        let select = |file| {
            let stock = || fs.stat_path(&format!("{}/{file}", self.stock));
            let meta = if use_stock {
                stock()?
            } else {
                match fs.stat_path(&format!("{}/{file}", self.user)) {
                    Ok(meta) => meta,
                    Err(FsError::NotFound) => stock()?,
                    Err(err) => return Err(err),
                }
            };
            if !meta.is_file() || meta.size_bytes > LIMIT as u64 {
                return Err(FsError::Corrupted);
            }
            Ok((meta.inode, meta.generation))
        };
        Ok([select("layout.html")?, select("style.css")?])
    }

    /// Return `None` without parsing unchanged files, even after a rejection.
    /// The callback must commit only valid pairs. False indicates a rejected edit.
    pub fn refresh(
        &mut self,
        fs: &MemoryVolume,
        apply: impl FnOnce(&str, &str) -> bool,
    ) -> Option<bool> {
        if self.revision == Some(fs.revision()) {
            return None;
        }
        self.revision = Some(fs.revision());
        let stamp = self.stamp(fs);
        if self.seen == Some(stamp) {
            return None;
        }
        self.seen = Some(stamp);
        let Ok([html, css]) = stamp else {
            return Some(false);
        };
        let read =
            |(inode, _)| core::str::from_utf8(fs.regular_file_range(inode, 0, LIMIT).ok()?).ok();
        Some(match (read(html), read(css)) {
            (Some(h), Some(c)) => apply(h, c),
            _ => false,
        })
    }

    fn select(&self, fs: &mut MemoryVolume, edit: bool) -> Result<(), FsError> {
        fs.create_dir_all(&self.user)?;
        if edit {
            for file in ["layout.html", "style.css"] {
                let path = format!("{}/{file}", self.user);
                match fs.stat_path(&path) {
                    Ok(_) => continue,
                    Err(FsError::NotFound) => {}
                    Err(err) => return Err(err),
                }
                let src = fs.stat_path(&format!("{}/{file}", self.stock))?;
                if src.size_bytes > LIMIT as u64 {
                    return Err(FsError::Corrupted);
                }
                let bytes = fs.regular_file_range(src.inode, 0, LIMIT)?.to_vec();
                fs.replace_file_path(&path, &bytes)?;
            }
        }
        fs.replace_file_path(
            &format!("{}/.source", self.user),
            if edit { b"user" } else { b"system" },
        )
    }
}

pub(crate) fn command(fs: &mut MemoryVolume, args: &[String]) -> Result<String, &'static str> {
    const USAGE: &str = "ui: usage ui path|edit|reset <shell|app>";
    let [action, id] = args else {
        return Err(USAGE);
    };
    let design = Design::new(id).ok_or(USAGE)?;
    if fs
        .stat_path(&format!("{}/layout.html", design.stock))
        .is_err()
    {
        return Err("ui: design not installed");
    }
    match action.as_str() {
        "path" => return Ok(format!("{}\n{}", design.stock, design.user)),
        "edit" | "reset" => design
            .select(fs, action == "edit")
            .map_err(|_| "ui: cannot select design")?,
        _ => return Err(USAGE),
    }
    Ok(if action == "edit" {
        design.user
    } else {
        design.stock
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_fs::{BlockSize, FsCapabilities, VolumeId};

    fn volume() -> MemoryVolume {
        MemoryVolume::new(
            VolumeId(1),
            BlockSize(512),
            256,
            FsCapabilities {
                block_size: BlockSize(512),
                features: &[],
            },
        )
    }

    #[test]
    fn live_edits_invalidate_only_the_selected_pair() {
        let mut fs = volume();
        let mut watch = Design::new("files").unwrap();
        watch.install(&mut fs, "layout", "css").unwrap();
        assert_eq!(
            watch.refresh(&fs, |h, c| (h, c) == ("layout", "css")),
            Some(true)
        );
        fs.replace_file_path("/other", b"change").unwrap();
        assert_eq!(watch.refresh(&fs, |_, _| panic!()), None);
        fs.create_dir_all(&watch.user).unwrap();
        let path = format!("{}/style.css", watch.user);
        fs.replace_file_path(&path, b"bad").unwrap();
        assert_eq!(watch.refresh(&fs, |_, css| css == "css"), Some(false));
        assert_eq!(watch.refresh(&fs, |_, _| panic!()), None);
        fs.replace_file_path(&path, b"new").unwrap();
        assert_eq!(
            watch.refresh(&fs, |h, c| (h, c) == ("layout", "new")),
            Some(true)
        );
        fs.remove_path(&path).unwrap();
        assert_eq!(watch.refresh(&fs, |_, c| c == "css"), Some(true));
    }

    #[test]
    fn same_package_can_reopen_but_not_overwrite_another_design() {
        let mut fs = volume();
        let watch = Design::new("summit").unwrap();
        assert!(watch.register(&mut fs, "count", "css"));
        assert!(watch.register(&mut fs, "count", "css"));
        assert!(!watch.register(&mut fs, "other", "css"));
        assert_eq!(
            fs.read_file_path("/system/ui/apps/summit/layout.html")
                .unwrap(),
            b"count"
        );
    }

    #[test]
    fn malformed_or_oversized_input_is_never_parsed() {
        let mut fs = volume();
        let mut watch = Design::new("shell").unwrap();
        watch.install(&mut fs, "layout", "css").unwrap();
        for data in [b"\xff".as_slice(), &[b'x'; LIMIT + 1]] {
            fs.replace_file_path("/system/ui/shell/style.css", data)
                .unwrap();
            assert_eq!(watch.refresh(&fs, |_, _| panic!()), Some(false));
        }
        assert!(Design::new("../etc").is_none());
    }
}
