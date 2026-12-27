//! Explicit opt-in for a local, closed directory of console images.
//! Delivery never searches PATH or recurses, and it does not grant SDK
//! permissions, an archive interpreter, network access or automatic launch.
use super::{Smoke, is_native_worker, native};
use orbita_linux_abi::image::command;
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::Path;

pub(super) const DISK: &str = "orbita-commands-pkg.img";

pub(super) fn selection(args: &[String]) -> Result<(&Path, Option<Smoke<'_>>), &'static str> {
    let mut directory = None;
    let mut worker = None;
    let mut telegram = None;
    for pair in args.chunks(2) {
        let [key, value] = pair else {
            return Err("missing command delivery option value");
        };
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
                    "expected --commands DIR with optional --v8-browser WORKER.orbimg and --telegram-native ARCHIVE.tgz",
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
    Ok((directory.ok_or("missing --commands directory")?, smoke))
}

fn basename(name: &str) -> io::Result<&str> {
    let stem = name
        .strip_suffix(".orbimg")
        .ok_or_else(|| io::Error::other("expected only .orbimg files"))?;
    if name.len() > 255
        || !command::valid_name(stem)
        || stem.ends_with('.')
        || ["v8-engine", "elf"]
            .iter()
            .any(|key| stem.eq_ignore_ascii_case(key))
    {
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
        assert!(matches!(selection(&args), Ok((_, None))));
        let args = parse("--v8-browser engine.orbimg --commands bundle");
        assert!(matches!(selection(&args), Ok((_, Some(Smoke::Browser(_))))));
        let args =
            parse("--telegram-native desktop.tgz --commands bundle --v8-browser engine.orbimg");
        assert!(
            matches!(selection(&args), Ok((dir, Some(Smoke::Desktop(..)))) if dir == Path::new("bundle"))
        );
        for bad in [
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
