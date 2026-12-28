//! Opt in to a closed directory of images or two repository samples.
//! Delivery never searches PATH or recurses, and it does not grant SDK
//! permissions, an archive interpreter, network access or automatic launch.
use super::{Smoke, is_native_worker, native};
use orbita_linux_abi::image::command;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::Path;

const DISK: &str = "orbita-commands-pkg.img";
const SAMPLES_DISK: &str = "orbita-samples-pkg.img";

pub(super) struct Images {
    pub(super) disk: &'static str,
    pub(super) files: Vec<(String, Vec<u8>)>,
}

pub(super) struct Selection<'a> {
    directory: Option<&'a Path>,
    samples: bool,
    pub(super) smoke: Option<Smoke<'a>>,
}

pub(super) fn selection(args: &[String]) -> Result<Selection<'_>, &'static str> {
    let mut directory = None;
    let mut worker = None;
    let mut telegram = None;
    let mut samples = false;
    let mut options = args.iter();
    while let Some(key) = options.next() {
        if key == "--native-samples" {
            if samples {
                return Err("duplicate --native-samples");
            }
            samples = true;
            continue;
        }
        let value = options
            .next()
            .ok_or("missing command delivery option value")?;
        let path = Path::new(value);
        if value.is_empty() || value.starts_with("--") {
            return Err("expected local path after command delivery flag");
        }
        match key.as_str() {
            "--commands" if directory.is_none() => directory = Some(path),
            "--v8-browser" if worker.is_none() && is_native_worker(path) => worker = Some(path),
            "--telegram-native" if telegram.is_none() => telegram = Some(path),
            _ => {
                return Err(
                    "expected --commands DIR or --native-samples with optional --v8-browser WORKER.orbimg and --telegram-native ARCHIVE.tgz",
                );
            }
        }
    }
    let smoke = match (worker, telegram) {
        (None, None) => None,
        (Some(v8), None) => Some(Smoke::Browser(v8)),
        (Some(v8), Some(client)) => Some(Smoke::Desktop(v8, client)),
        (None, Some(_)) => return Err("combined desktop requires --v8-browser WORKER.orbimg"),
    };
    if !samples && directory.is_none() {
        return Err("missing --commands directory or --native-samples");
    }
    Ok(Selection {
        directory,
        samples,
        smoke,
    })
}

// A raw PE is eligible only here. --commands still admits validated ORBIMG
// files exclusively. Verify the exact bytes before the desktop build starts.
const SAMPLES: [(&str, &str, &str); 2] = [
    (
        "hello.orbimg",
        "assets/test-kit/hello.orbimg",
        "ec5f7f8abf325daf340bd9edbcc90484d5ab9f72f6f9441fca99eac4ca8c9a3a",
    ),
    (
        "hello.exe",
        "crates/orbita-compat/tests/examples/hello.exe",
        "b74295e3b5d303d1d6bc07d4f58989f7c7ee23ec01da90f81afc29abdd92e0dd",
    ),
];

impl Selection<'_> {
    pub(super) fn images(&self, root: &Path) -> io::Result<Images> {
        let mut files = match self.directory {
            Some(path) => {
                load(path).map_err(|e| io::Error::other(format!("{}: {e}", path.display())))?
            }
            None => Vec::new(),
        };
        if !self.samples {
            return Ok(Images { disk: DISK, files });
        }
        for (name, relative, digest) in SAMPLES {
            if files
                .iter()
                .any(|(file, _)| name.eq_ignore_ascii_case(file))
            {
                return Err(io::Error::other(format!("duplicate package {name}")));
            }
            let path = root.join(relative);
            if !path.symlink_metadata()?.is_file() {
                return Err(io::Error::other(format!(
                    "expected a regular file at {relative}"
                )));
            }
            let bytes = native::bounded(&path, 4096)?;
            if format!("{:x}", Sha256::digest(&bytes)) != digest {
                return Err(io::Error::other(format!(
                    "unexpected sample bytes in {relative}"
                )));
            }
            files.push((name.into(), bytes));
        }
        if files.len() > 1024
            || files.iter().map(|(_, data)| data.len()).sum::<usize>() > command::MAX_BYTES
        {
            return Err(io::Error::other(
                "samples exceed the command delivery limit",
            ));
        }
        Ok(Images {
            disk: SAMPLES_DISK,
            files,
        })
    }
}

fn basename(name: &str) -> io::Result<&str> {
    let stem = name
        .strip_suffix(".orbimg")
        .ok_or_else(|| io::Error::other("expected only .orbimg files"))?;
    if !command::delivery_name(stem) {
        return Err(io::Error::other("invalid or reserved command name"));
    }
    Ok(stem)
}

fn check(stem: &str, data: &[u8]) -> io::Result<()> {
    if data.starts_with(&command::MAGIC) {
        let dir = command::validate(data).map_err(io::Error::other)?;
        if dir.program.name != stem {
            return Err(io::Error::other(
                "image basename differs from the contained command",
            ));
        }
    } else {
        orbita_compat::native::image::read(data)
            .map_err(|e| io::Error::other(format!("expected a console ORBIMG v2 or v5 ({e:?})")))?;
    }
    Ok(())
}

pub(super) fn load(directory: &Path) -> io::Result<Vec<(String, Vec<u8>)>> {
    if !directory.symlink_metadata()?.is_dir() {
        return Err(io::Error::other(
            "expected an ordinary local commands directory",
        ));
    }
    let mut used = BTreeSet::new();
    let mut paths = Vec::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| io::Error::other("non-ASCII command name"))?;
        basename(&name).map_err(|e| io::Error::other(format!("{name:?}: {e}")))?;
        if !entry.file_type()?.is_file() || !used.insert(name.to_ascii_lowercase()) {
            return Err(io::Error::other(format!(
                "{name:?}: expected a unique regular file"
            )));
        }
        paths.push(name);
        if paths.len() > 1024 {
            return Err(io::Error::other("too many commands for the package disk"));
        }
    }
    if paths.is_empty() {
        return Err(io::Error::other("empty commands directory"));
    }
    paths.sort();
    let mut remaining = command::MAX_BYTES;
    let mut files = Vec::new();
    for name in paths {
        let path = directory.join(&name);
        let bytes = native::bounded(&path, remaining as u64)
            .map_err(|e| io::Error::other(format!("{name}: {e}")))?;
        check(basename(&name)?, &bytes).map_err(|e| io::Error::other(format!("{name}: {e}")))?;
        remaining -= bytes.len();
        files.push((name, bytes));
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "orbita-commands-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn image() -> Vec<u8> {
        orbita_compat::native::image::import(include_bytes!(
            "../../orbita-compat/tests/examples/hello.exe"
        ))
        .unwrap()
    }

    #[test]
    fn stock_and_native_only_with_unambiguous_options() {
        let parse = |value: &str| {
            value
                .split_ascii_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        let args = parse("--commands bundle");
        assert!(matches!(
            selection(&args),
            Ok(Selection {
                directory: Some(_),
                samples: false,
                smoke: None
            })
        ));
        let args = parse("--v8-browser engine.orbimg --commands bundle");
        assert!(matches!(
            selection(&args),
            Ok(Selection {
                smoke: Some(Smoke::Browser(_)),
                ..
            })
        ));
        let args =
            parse("--telegram-native desktop.tgz --commands bundle --v8-browser engine.orbimg");
        assert!(
            matches!(selection(&args), Ok(Selection { directory: Some(dir), smoke: Some(Smoke::Desktop(..)), .. }) if dir == Path::new("bundle"))
        );
        for bad in [
            "--native-samples --native-samples",
            "--commands --native-samples",
            "--native-samples --commands",
            "--native-samples --v8-browser old.tgz",
            "--native-samples --telegram-native desktop.tgz",
            "--commands",
            "--commands --v8-browser",
            "--commands a --commands b",
            "--commands a --elf-smoke abc",
            "--commands a --telegram-native t.tgz",
            "--v8-browser v.tgz --commands a",
            "--commands a --v8-browser v.orbimg --v8-browser v.orbimg",
        ] {
            assert!(selection(&parse(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn embedded_samples_round_trip_through_fat_and_native_console_admission() {
        use orbita_compat::{Platform, native::image};
        use orbita_fs::{
            diskfs::SectorDevice,
            fat::FatVolume,
            fat_writer::{PkgFile, build_pkg_image},
        };
        use std::sync::Arc;

        struct ReadOnly(Vec<u8>);
        impl SectorDevice for ReadOnly {
            fn read_sector(&mut self, lba: u32, out: &mut [u8; 512]) -> bool {
                let Some(data) = self.0.as_chunks::<512>().0.get(lba as usize) else {
                    return false;
                };
                *out = *data;
                true
            }
            fn write_sector(&mut self, _: u32, _: &[u8; 512]) -> bool {
                panic!("immutable sample volume")
            }
        }
        let args = [
            "--v8-browser".into(),
            "v8.orbimg".into(),
            "--native-samples".into(),
        ];
        let chosen = selection(&args).unwrap();
        assert!(matches!(chosen.smoke, Some(Smoke::Browser(_))));
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let images = chosen.images(&root).unwrap();
        assert_eq!(images.disk, "orbita-samples-pkg.img");
        let files = images
            .files
            .iter()
            .map(|(name, data)| PkgFile { name, data })
            .collect::<Vec<_>>();
        let mut disk = ReadOnly(build_pkg_image(&files));
        let mut fat = FatVolume::mount(&mut disk).unwrap();
        assert_eq!(
            fat.list_dir("/pkg")
                .unwrap()
                .iter()
                .filter(|f| !f.is_dir)
                .count(),
            2
        );
        for (name, platform, source) in [
            (
                "hello.orbimg",
                Platform::Linux,
                "assets/test-kit/hello.orbimg",
            ),
            (
                "hello.exe",
                Platform::Windows,
                "crates/orbita-compat/tests/examples/hello.exe",
            ),
        ] {
            let path = format!("/pkg/{name}");
            let bytes = Arc::new(fat.read_file(&path).unwrap());
            assert_eq!(*bytes, fs::read(root.join(source)).unwrap());
            image::prepare(&bytes, |launch| {
                assert_eq!(launch.program().platform(), platform);
                assert!(!launch.program().ia32());
                assert!(Arc::ptr_eq(&launch.version(), &bytes));
            })
            .unwrap();
        }
    }

    #[test]
    fn samples_reject_modified_files_and_never_enable_raw_commands() {
        let root = Temp::new();
        let samples = ["--native-samples".into()];
        let chosen = selection(&samples).unwrap();
        assert!(chosen.images(&root.0).is_err());
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for (_, path, _) in SAMPLES {
            fs::create_dir_all(root.0.join(path).parent().unwrap()).unwrap();
            fs::copy(source.join(path), root.0.join(path)).unwrap();
        }
        let directory = Temp::new();
        let dir = directory.0.to_str().unwrap().to_owned();
        let args = ["--native-samples".into(), "--commands".into(), dir.clone()];
        let together = selection(&args).unwrap();
        let raw = root.0.join(SAMPLES[1].1);
        fs::copy(&raw, directory.0.join("hello.exe")).unwrap();
        assert!(together.images(&root.0).is_err());
        fs::remove_file(directory.0.join("hello.exe")).unwrap();
        fs::write(directory.0.join("Hello.orbimg"), image()).unwrap();
        assert!(together.images(&root.0).is_err());
        fs::rename(
            directory.0.join("Hello.orbimg"),
            directory.0.join("other.orbimg"),
        )
        .unwrap();
        assert_eq!(together.images(&root.0).unwrap().files.len(), 3);
        let plain = ["--commands".into(), dir];
        let regular = selection(&plain).unwrap().images(&root.0).unwrap();
        assert_eq!(regular.disk, DISK);
        assert_eq!(regular.files.len(), 1);
        let mut bytes = fs::read(&raw).unwrap();
        bytes[64] ^= 1;
        fs::write(&raw, &bytes).unwrap();
        assert!(chosen.images(&root.0).is_err());
        #[cfg(unix)]
        {
            fs::remove_file(&raw).unwrap();
            std::os::unix::fs::symlink(source.join(SAMPLES[1].1), &raw).unwrap();
            assert!(chosen.images(&root.0).is_err());
        }
    }

    #[test]
    fn delivery_rejects_source_files_unverified_plans_and_name_collisions() {
        for name in [
            "elf.orbimg",
            "V8-Engine.orbimg",
            "a.orbpkg",
            ".shadow.orbimg",
            "a/.orbimg",
            "x..orbimg",
        ] {
            assert!(basename(name).is_err(), "{name}");
        }
        assert!(basename(&format!("{}.orbimg", "a".repeat(249))).is_err());
        let root = Temp::new();
        assert!(load(&root.0).is_err());
        let first = root.0.join("zz.orbimg");
        fs::write(
            &first,
            include_bytes!("../../orbita-compat/tests/examples/hello.elf"),
        )
        .unwrap();
        assert!(load(&root.0).is_err());
        fs::write(&first, command::MAGIC).unwrap();
        assert!(load(&root.0).is_err());
        let bytes = image();
        fs::write(&first, &bytes).unwrap();
        fs::write(root.0.join("aa.orbimg"), &bytes).unwrap();
        let data = load(&root.0).unwrap();
        assert_eq!(
            data,
            vec![
                ("aa.orbimg".into(), bytes.clone()),
                ("zz.orbimg".into(), bytes.clone())
            ]
        );
        if !root.0.join("AA.orbimg").exists() {
            fs::write(root.0.join("AA.orbimg"), &bytes).unwrap();
            assert!(load(&root.0).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn directory_is_not_recursive_and_symlinks_are_never_followed() {
        let root = Temp::new();
        let other = Temp::new();
        let input = other.0.join("file.orbimg");
        fs::write(&input, image()).unwrap();
        let path = root.0.join("file.orbimg");
        std::os::unix::fs::symlink(input, &path).unwrap();
        assert!(load(&root.0).is_err());
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(load(&root.0).is_err());
    }
}
