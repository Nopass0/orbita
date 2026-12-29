//! Optional build-time inventory of one pinned private test package.
//! This is never a lookup source. We observe an already classified access
//! and retain only one bounded ordinal and a directory-index bit.
use crate::store::Store;
use core::{fmt, num::NonZeroU8};

const UNLISTED: u8 = u8::MAX;

#[derive(Clone, Copy)]
pub(super) struct Probe {
    slot: NonZeroU8,
    directory: bool,
}

impl Probe {
    pub(super) fn classify(index: Option<&str>, path: &str, fs: &Store) -> Option<Self> {
        let index = index?;
        if index.len() > 65 * 256 {
            return None;
        }
        let mut names = index.split(':');
        let image = names.next()?;
        if !image.starts_with("/opt/") || fs.links.get("/proc/self/exe")? != image {
            return None;
        }
        let (root, _) = image.rsplit_once('/')?;
        let requested = path.strip_prefix(root)?.strip_prefix('/')?;
        let mut slot = UNLISTED;
        let mut previous = "";
        for (i, name) in names.enumerate() {
            // Accept only the sorted, bounded inventory produced by the
            // offline builder. Invalid data disables this observation.
            if i >= 64 || name <= previous || !valid(name) {
                return None;
            }
            if name == requested {
                slot = (i + 1) as u8;
            }
            previous = name;
        }
        Some(Self {
            slot: NonZeroU8::new(slot)?,
            directory: fs.dirs.contains(crate::store::parent(path)),
        })
    }
}

fn valid(name: &str) -> bool {
    if name.len() > 255
        || !name.split('/').all(|piece| {
            !piece.is_empty()
                && !piece.starts_with(['.', '-'])
                && piece
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_+.-".contains(&c))
        })
    {
        return false;
    }
    let leaf = name.rsplit('/').next().unwrap_or_default();
    leaf.ends_with(".so") || leaf.split_once(".so.").is_some_and(|(_, s)| !s.is_empty())
}

impl fmt::Display for Probe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.slot.get() == UNLISTED {
            f.write_str("Unlisted")?;
        } else {
            write!(f, "{}", self.slot)?;
        }
        f.write_str(if self.directory {
            "/Indexed"
        } else {
            "/Unindexed"
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;
    use crate::runtime::{Machine, tail::History};

    const IMAGE: &str = "/opt/example/client";
    const INDEX: &str = "/opt/example/client:liba.so:libb.so.2:sub/libc.so";

    fn store() -> Store {
        let mut fs = Store::new();
        fs.links.insert("/proc/self/exe".into(), IMAGE.into());
        fs.insert(IMAGE, vec![1]);
        fs.insert("/opt/example/liba.so", vec![2]);
        fs.modes.insert("/opt/example/liba.so".into(), 0o400);
        fs
    }

    #[test]
    fn ordinal_requires_the_exact_application_and_relative_filename() {
        let fs = store();
        let mut h = History::default();
        let cases = [
            ("liba.so", "ProgramPresent package_library=1/Indexed"),
            ("libb.so.2", "ProgramLibrary package_library=2/Indexed"),
            ("sub/libc.so", "ProgramLibrary package_library=3/Unindexed"),
            (
                "sub/liba.so",
                "ProgramLibrary package_library=Unlisted/Unindexed",
            ),
            (
                "private.so",
                "ProgramLibrary package_library=Unlisted/Indexed",
            ),
        ];
        for (leaf, expected) in cases {
            let path = format!("/opt/example/{leaf}");
            h.access_with_index(&path, 0, &fs, Some(INDEX));
            let actual = h.to_string();
            assert!(actual.ends_with(&format!("Access/{expected}")));
            assert!(!actual.contains(leaf));
            assert_eq!(actual.matches("package_library=").count(), 1);
        }
        h.observe(super::super::Operation::Metadata, "/proc");
        assert!(!h.to_string().contains("package_library="));
        let mut h = History::default();
        for path in [
            IMAGE,
            "/opt/else/liba.so",
            "/usr/lib/liba.so",
            "/opt/example/private.bin",
        ] {
            h.access_with_index(path, 0, &fs, Some(INDEX));
            assert!(!h.to_string().contains("package_library="));
        }
        assert!(!fs.has_file("/opt/example/libb.so.2"));
        assert!(!fs.dirs.contains("/opt/example/sub"));
    }

    #[test]
    fn disabled_malformed_or_excessive_inventory_never_emits_partial_hints() {
        let fs = store();
        let path = "/opt/example/liba.so";
        for value in [
            None,
            Some("/opt/else/client:liba.so"),
            Some("/opt/example/client:"),
            Some("/opt/example/client:liba.so:liba.so"),
            Some("/opt/example/client:liba.so:z bad.so"),
            Some("/opt/example/client:libb.so:liba.so"),
            Some("/opt/example/client:liba.so:z/../x.so"),
            Some("/opt/example/client:liba.so:z.exe"),
            Some("/opt/example/client:liba.so:z\n.so"),
        ] {
            assert!(Probe::classify(value, path, &fs).is_none());
        }
        let mut index = String::from(IMAGE);
        assert_eq!(
            Probe::classify(Some(&index), path, &fs)
                .unwrap()
                .to_string(),
            "Unlisted/Indexed"
        );
        for i in 0..64 {
            index.push_str(&format!(":lib{i:02}.so"));
        }
        let last = Probe::classify(Some(&index), "/opt/example/lib63.so", &fs).unwrap();
        assert_eq!(last.to_string(), "64/Indexed");
        index.push_str(":lib64.so");
        assert!(Probe::classify(Some(&index), "/opt/example/lib00.so", &fs).is_none());
    }

    #[test]
    fn index_uses_the_admitted_window_path_and_preserves_the_access_error() {
        use crate::image::command::{tests::named_helper_fixture, WindowProgram};
        use alloc::sync::Arc;

        // Real v5 admission, mount and initial image load, with small test
        // code. The vendor directory is not an alias in this filesystem.
        let image = Arc::new(named_helper_fixture("yandex_browser"));
        let program = WindowProgram::new(image).unwrap();
        let (mut fs, exe) = Store::from_window(&program).unwrap();
        assert_eq!(exe, "/opt/yandex_browser/yandex_browser");
        let mut m = Machine::new(&mut fs, false);
        m.load(&[exe.clone()], &[]).unwrap();
        assert_eq!(m.fs.links["/proc/self/exe"], exe);
        let arg = m.vm.allocate(4096, 4096, 3).unwrap();
        let name = "libabt-bindings.so";
        let path = format!("/opt/yandex_browser/{name}");
        let old = format!("/opt/yandex/browser/yandex_browser:{name}");
        assert!(Probe::classify(Some(&old), &path, &m.fs).is_none());
        let index = format!("{exe}:{name}");
        let mut history = History::default();
        history.access_with_index(&path, 0, &m.fs, Some(&index));
        assert_eq!(history.to_string(), "Access/ProgramLibrary package_library=1/Indexed");
        m.vm.write(arg, format!("{path}\0").as_bytes()).unwrap();
        let result = m.files(21, [arg, 0, 0, 0, 0, 0]);
        assert_eq!(result, Err(2));
        m.record_call(21, result.err());
        let stop = m.resume_failure(true);
        assert!(stop.contains("Access/ProgramLibrary"));
        assert!(!stop.contains(name));
        assert!(!stop.contains(&exe));
        if option_env!("ORBITA_TRACE_PACKAGE")
            .is_some_and(|text| text == index || text.starts_with(&format!("{index}:")))
        {
            assert!(stop.contains("Access/ProgramLibrary package_library=1/Indexed"));
        } else if option_env!("ORBITA_TRACE_PACKAGE").is_none() {
            assert!(!stop.contains("package_library="));
        }
        assert!(!m.fs.has_file(&path));
    }

    #[test]
    fn genuine_access_returns_and_primary_user_fault_are_independent() {
        let mut fs = store();
        let mut m = Machine::new(&mut fs, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        for (path, mask, result, category) in [
            ("liba.so", 0, Ok(0), "Access/ProgramPresent"),
            ("liba.so", 4, Ok(0), "AccessRead/ProgramPresent"),
            ("liba.so", 1, Err(13), "AccessExec/ProgramPresent"),
            ("liba.so", 2, Err(13), "AccessWrite/ProgramPresent"),
            ("libb.so.2", 0, Err(2), "Access/ProgramLibrary"),
        ] {
            m.vm.write(p, format!("/opt/example/{path}\0").as_bytes())
                .unwrap();
            let actual = m.files(21, [p, mask, 0, 0, 0, 0]);
            assert_eq!(actual, result);
            m.record_call(21, actual.err());
            let normal = m.resume_failure(false);
            assert!(!normal.contains("primary_fault="));
            let fault = m.resume_failure(true);
            assert!(fault.contains("primary_fault=Main"));
            assert!(fault.contains(category));
            assert!(!fault.contains(path));
            if option_env!("ORBITA_TRACE_PACKAGE") == Some(INDEX) {
                let ordinal = if result == Err(2) { 2 } else { 1 };
                assert!(fault.contains(&format!("{category} package_library={ordinal}/Indexed ")));
            }
        }
        assert!(!m.fs.has_file("/opt/example/libb.so.2"));
        assert_eq!(m.fs.permissions("/opt/example/liba.so"), Some(0o400));
    }
}
