use super::Wallpaper;
use orbita_fs::{FsError, MemoryVolume, mirror::RamMirror};

const PATH: &str = "/home/user/Alpine.png";

/// Install the full-size Alpine photo if absent, or if the file is an
/// unmodified factory copy of the former 96×60 or 640×400 samples.
pub fn install(fs: &mut MemoryVolume, mirror: &mut RamMirror, legacy_photo: &[u8]) {
    let Some(photo) = Wallpaper::Alpine.png() else {
        return;
    };
    match fs.stat_path_nofollow(PATH) {
        Err(FsError::NotFound) => {}
        Ok(meta) if meta.is_file() => {
            let Some(tiny) = Wallpaper::Alpine.preview_png() else {
                return;
            };
            if ![tiny, legacy_photo]
                .iter()
                .any(|data| data.len() as u64 == meta.size_bytes)
            {
                return;
            }
            let Ok(contents) = fs.read_file_path(PATH) else {
                return;
            };
            if contents != tiny && contents != legacy_photo {
                return;
            }
        }
        _ => return,
    }
    if fs.replace_file_path(PATH, photo).is_ok() {
        mirror.seed(fs, PATH);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_fs::{BlockSize, FsCapabilities, VolumeId};

    fn home() -> MemoryVolume {
        let bs = BlockSize(512);
        let mut fs = MemoryVolume::new(
            VolumeId(1),
            bs,
            8192,
            FsCapabilities {
                block_size: bs,
                features: &[],
            },
        );
        fs.create_dir_all("/home/user").unwrap();
        fs
    }

    #[test]
    fn only_exact_legacy_files_are_migrated_once() {
        let tiny = Wallpaper::Alpine.preview_png().unwrap();
        let old = b"original sample";
        for initial in [None, Some(tiny), Some(old.as_slice())] {
            let mut fs = home();
            if let Some(bytes) = initial {
                fs.create_file_path(PATH, bytes).unwrap();
            }
            let mut mirror = RamMirror::default();
            install(&mut fs, &mut mirror, old);
            assert_eq!(
                fs.read_file_path(PATH).unwrap(),
                Wallpaper::Alpine.png().unwrap()
            );
            let metadata = fs.stat_path_nofollow(PATH).unwrap();
            install(&mut fs, &mut mirror, old);
            assert_eq!(metadata, fs.stat_path_nofollow(PATH).unwrap());
        }
    }

    #[test]
    fn edited_files_and_links_are_not_followed_or_replaced() {
        let mut fs = home();
        let mut bytes = Wallpaper::Alpine.preview_png().unwrap().to_vec();
        bytes[0] ^= 1;
        fs.create_file_path(PATH, &bytes).unwrap();
        install(&mut fs, &mut RamMirror::default(), b"old");
        assert_eq!(fs.read_file_path(PATH).unwrap(), bytes);
        let mut fs = home();
        fs.create_file_path("/home/user/other", b"old").unwrap();
        fs.create_symlink_path(PATH, "/home/user/other").unwrap();
        install(&mut fs, &mut RamMirror::default(), b"old");
        assert_eq!(fs.read_file_path(PATH).unwrap(), b"old");
    }
}
