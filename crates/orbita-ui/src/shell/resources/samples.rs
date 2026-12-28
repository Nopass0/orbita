//! Files for the explicitly selected test image. They are copied once into
//! the ordinary user volume. Nothing is executed or installed automatically.
use orbita_fs::{FsError, MemoryVolume};

const INITIAL: &str = "/home/user/.orbita-lab-v1";
const PREVIOUS: &str = "/home/user/.orbita-lab-v2";
const READERS: &str = "/home/user/.orbita-lab-v3";
const MARKER: &str = "/home/user/.orbita-lab-v4";
const GUIDE: &str = "/home/user/Рабочий стол/Старт.md";
const APPS: &str = "/home/user/Lab/Apps";
const SCRIPTS: &str = "/home/user/Lab/Scripts";

const FILES: &[(&str, &[u8])] = &[
    (
        GUIDE,
        include_bytes!("../../../../../assets/test-kit/Старт.md"),
    ),
    (
        "/home/user/Lab/Apps/hello.orbimg",
        include_bytes!("../../../../../assets/test-kit/hello.orbimg"),
    ),
    (
        "/home/user/Lab/Apps/hello.exe",
        include_bytes!("../../../../orbita-compat/tests/examples/hello.exe"),
    ),
    (
        "/home/user/Lab/Apps/window.exe",
        include_bytes!("../../../../orbita-compat/tests/examples/window.exe"),
    ),
    (
        "/home/user/Lab/Apps/hello32.exe",
        include_bytes!("../../../../orbita-compat/tests/examples/hello32.exe"),
    ),
    (
        "/home/user/Lab/Apps/window32.exe",
        include_bytes!("../../../../orbita-compat/tests/examples/window32.exe"),
    ),
    (
        "/home/user/Lab/Apps/reader.exe",
        include_bytes!("../../../../orbita-compat/tests/examples/reader.exe"),
    ),
    (
        "/home/user/Lab/Apps/reader32.exe",
        include_bytes!("../../../../orbita-compat/tests/examples/reader32.exe"),
    ),
    (
        "/home/user/Lab/Apps/note.txt",
        "Добро пожаловать в Orbita OS!\r\n".as_bytes(),
    ),
    (
        "/home/user/Lab/Apps/Counter.apk",
        include_bytes!("../../../../orbita-apk/tests/counter/Counter.apk"),
    ),
    (
        "/home/user/Lab/Apps/Camera.apk",
        include_bytes!("../../../../orbita-apk/tests/camera/Camera.apk"),
    ),
    (
        "/home/user/Lab/Apps/Viewport.apk",
        include_bytes!("../../../../orbita-apk/tests/viewport/Viewport.apk"),
    ),
    (
        "/home/user/Lab/Apps/Jot.apk",
        include_bytes!("../../../../orbita-apk/tests/jot/Jot.apk"),
    ),
    (
        "/home/user/Lab/Scripts/hello.sh",
        include_bytes!("../../../../../assets/test-kit/Scripts/hello.sh"),
    ),
    (
        "/home/user/Lab/Scripts/system.sh",
        include_bytes!("../../../../../assets/test-kit/Scripts/system.sh"),
    ),
    (
        "/home/user/Lab/Scripts/network.sh",
        include_bytes!("../../../../../assets/test-kit/Scripts/network.sh"),
    ),
    (
        "/home/user/Lab/Scripts/files.sh",
        include_bytes!("../../../../../assets/test-kit/Scripts/files.sh"),
    ),
    (
        "/home/user/Lab/Scripts/conditions.sh",
        include_bytes!("../../../../../assets/test-kit/Scripts/conditions.sh"),
    ),
    (
        "/home/user/Lab/Scripts/android.sh",
        include_bytes!("../../../../../assets/test-kit/Scripts/android.sh"),
    ),
];

/// Populate the current user's test folder. On a partial write retry only
/// missing files. Never follow aliases or replace existing user content.
pub fn install(fs: &mut MemoryVolume) -> Result<usize, FsError> {
    fs.create_dir_all("/home/user")?;
    match fs.metadata_literal_file(MARKER) {
        Ok(_) => return Ok(0),
        Err(FsError::NotFound) => {}
        Err(e) => return Err(e),
    }
    // Add new examples only. Keep existing edits and respect deletions.
    let mut previous_version = 0;
    for (marker, version) in [(READERS, 3), (PREVIOUS, 2), (INITIAL, 1)] {
        match fs.metadata_literal_file(marker) {
            Ok(_) => {
                previous_version = version;
                break;
            }
            Err(FsError::NotFound) => {}
            Err(e) => return Err(e),
        }
    }
    for path in ["/home/user/Рабочий стол", APPS, SCRIPTS] {
        if previous_version != 0 && path != APPS { continue; }
        fs.create_dir_all(path)?;
    }
    let mut created = 0;
    for &(path, bytes) in FILES {
        let added = match path.rsplit('/').next() {
            Some("hello.orbimg") => 4,
            Some("reader.exe" | "reader32.exe" | "note.txt") => 3,
            Some("hello32.exe" | "window32.exe") => 2,
            _ => 1,
        };
        if added <= previous_version { continue; }
        match fs.stat_path_nofollow(path) {
            Ok(_) => continue,
            Err(FsError::NotFound) => {
                fs.create_file_path(path, bytes)?;
                created += 1;
            }
            Err(e) => return Err(e),
        }
    }
    fs.create_file_path(MARKER, b"1")?;
    Ok(created)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::{ShellPort, SystemPort};
    use alloc::{format, string::String};

    fn ready() -> ShellPort {
        let mut port = ShellPort::demo("x86_64", "GOP");
        port.fs.create_dir_all("/proc").unwrap();
        for (path, data) in [
            (
                "/proc/hardware.txt",
                "Display | Wide | 3440x1440\nNetwork | e1000 | link up",
            ),
            ("/proc/pci.txt", "PCI test"),
        ] {
            port.fs.replace_file_path(path, data.as_bytes()).unwrap();
        }
        install(&mut port.fs).unwrap();
        port
    }
    #[test]
    fn guide_is_on_desktop_binaries_are_real_and_examples_are_not_reseeded() {
        let mut p = ready();
        assert!(p.read_file(GUIDE).unwrap().starts_with(b"# "));
        assert_eq!(p.list_dir(APPS).unwrap().len(), 12);
        assert_eq!(p.list_dir(SCRIPTS).unwrap().len(), 6);
        let rev = p.fs.revision();
        assert_eq!(install(&mut p.fs), Ok(0));
        assert_eq!(p.fs.revision(), rev);
        p.fs.remove_path(GUIDE).unwrap();
        let first = FILES[1].0;
        p.fs.replace_file_path(first, b"my test").unwrap();
        install(&mut p.fs).unwrap();
        assert_eq!(p.fs.read_file_path(first).unwrap(), b"my test");
        assert!(p.fs.stat_path_nofollow(GUIDE).is_err());
    }
    #[test]
    fn leaves_users_existing_files_alone_and_rejects_linked_folders() {
        let mut p = ShellPort::demo("x86_64", "GOP");
        p.fs.create_dir_all("/home/user/Рабочий стол").unwrap();
        p.fs.create_file_path(GUIDE, b"mine").unwrap();
        p.fs.create_dir_all("/elsewhere").unwrap();
        p.fs.create_symlink_path("/home/user/Lab", "/elsewhere")
            .unwrap();
        assert!(install(&mut p.fs).is_err());
        assert!(p.fs.stat_path_nofollow("/elsewhere/Apps").is_err());
        p.fs.remove_path("/home/user/Lab").unwrap();
        assert_eq!(install(&mut p.fs), Ok(FILES.len() - 1));
        assert_eq!(p.fs.read_file_path(GUIDE).unwrap(), b"mine");
    }
    #[test]
    fn older_kits_receive_only_new_examples_and_keep_user_edits() {
        let mut p = ShellPort::demo("x86_64", "GOP");
        p.fs.create_dir_all(APPS).unwrap();
        p.fs.create_file_path(INITIAL, b"1").unwrap();
        let custom = "/home/user/Lab/Apps/hello32.exe";
        p.fs.create_file_path(custom, b"custom").unwrap();
        assert_eq!(install(&mut p.fs), Ok(5));
        assert_eq!(p.fs.read_file_path(custom).unwrap(), b"custom");
        assert_eq!(p.list_dir(APPS).unwrap().len(), 6);
        assert!(p.fs.stat_path_nofollow(GUIDE).is_err());
        assert_eq!(install(&mut p.fs), Ok(0));
    }
    #[test]
    fn adding_readers_respects_the_users_note_and_deleted_examples() {
        let mut p = ShellPort::demo("x86_64", "GOP");
        p.fs.create_dir_all(APPS).unwrap();
        p.fs.create_file_path(PREVIOUS, b"1").unwrap();
        let note = "/home/user/Lab/Apps/note.txt";
        p.fs.create_file_path(note, b"my words").unwrap();
        assert_eq!(install(&mut p.fs), Ok(3));
        assert_eq!(p.fs.read_file_path(note).unwrap(), b"my words");
        assert_eq!(p.list_dir(APPS).unwrap().len(), 4);
        assert_eq!(install(&mut p.fs), Ok(0));
    }
    #[test]
    fn v4_only_adds_the_imported_example_without_restoring_a_deleted_file() {
        let mut p = ShellPort::demo("x86_64", "GOP");
        p.fs.create_dir_all(APPS).unwrap();
        p.fs.create_file_path(READERS, b"1").unwrap();
        let old = "/home/user/Lab/Apps/hello.elf";
        p.fs.create_file_path(old, b"my file").unwrap();
        assert_eq!(install(&mut p.fs), Ok(1));
        assert_eq!(p.fs.read_file_path(old).unwrap(), b"my file");
        let image = p.fs.read_file_path("/home/user/Lab/Apps/hello.orbimg").unwrap();
        let source = include_bytes!("../../../../orbita-compat/tests/examples/hello.elf");
        assert_eq!(image, orbita_compat::native::image::import(source).unwrap());
        assert_eq!(p.list_dir(APPS).unwrap().len(), 2);
        assert!(p.fs.stat_path_nofollow(GUIDE).is_err());
        assert_eq!(install(&mut p.fs), Ok(0));
    }
    #[test]
    fn live_upgrade_uses_the_restored_lab_version_and_survives_another_boot() {
        use orbita_fs::Profile;
        let mut old = ShellPort::demo("x86_64", "GOP");
        let profile = Profile::capture(&old.fs);
        old.fs.create_dir_all(APPS).unwrap();
        old.fs.create_file_path(READERS, b"1").unwrap();
        let edited = "/home/user/Lab/Apps/note.txt";
        let deleted = "/home/user/Lab/Apps/hello.exe";
        let added = "/home/user/Lab/Apps/hello.orbimg";
        old.fs.create_file_path(edited, b"my note").unwrap();
        let wire = profile.encode(&old.fs, b"cfg", 1024 * 1024).unwrap();

        let mut live = ready();
        let stock = Profile::capture(&live.fs);
        stock.restore(&mut live.fs, &wire, |_| Some(())).unwrap();
        assert!(live.fs.stat_path_nofollow(added).is_err());
        let restored = live.fs.revision();
        assert_eq!(install(&mut live.fs), Ok(1));
        assert_ne!(live.fs.revision(), restored);
        let wire = stock.encode(&live.fs, b"cfg", 1024 * 1024).unwrap();

        let mut next = ready();
        let stock = Profile::capture(&next.fs);
        stock.restore(&mut next.fs, &wire, |_| Some(())).unwrap();
        let restored = next.fs.revision();
        assert_eq!(install(&mut next.fs), Ok(0));
        assert_eq!(next.fs.revision(), restored);
        assert_eq!(next.fs.read_file_path(edited).unwrap(), b"my note");
        assert!(next.fs.stat_path_nofollow(deleted).is_err());
        assert!(next.fs.stat_path_nofollow(added).is_ok());
        assert!(next.fs.stat_path_nofollow(MARKER).is_ok());
    }

    #[test]
    fn fresh_kit_contains_no_raw_linux_program_or_alternate_loader_instructions() {
        let mut p = ready();
        for &(name, data) in FILES {
            assert!(!name.ends_with(".elf") && !data.starts_with(b"\x7fELF"));
        }
        let bytes = p.fs.read_file_path(GUIDE).unwrap();
        let text = core::str::from_utf8(&bytes).unwrap();
        assert!(text.contains("hello.orbimg") && text.contains("js -e"));
        for old in ["hello.elf", "elf --offline", "ports install", "qjs -e"] {
            assert!(!text.contains(old), "{old}");
        }
    }
    #[test]
    fn programs_open_from_documented_paths_in_the_real_shell() {
        let mut p = ready();
        assert_eq!(p.exec("cd '/home/user/Рабочий стол'").status, 0);
        for (command, code, text) in [
            ("compat inspect /home/user/Lab/Apps/hello.orbimg", 0, "ORBIMG x86-64 Linux"),
            ("compat run /home/user/Lab/Apps/hello.exe", 27, "Hello from Windows"),
            ("compat run /home/user/Lab/Apps/hello32.exe", 27, "Hello from Windows"),
            ("compat run --input /home/user/Lab/Apps/note.txt /home/user/Lab/Apps/reader32.exe", 0, "Добро пожаловать"),
            ("compat run --input /home/user/Lab/Apps/note.txt /home/user/Lab/Apps/reader.exe", 0, "Добро пожаловать"),
            ("compat inspect /home/user/Lab/Apps/hello32.exe", 0, "PE32 · x86"),
            ("android inspect /home/user/Lab/Apps/Counter.apk", 0, "Counter"),
        ] {
            let out = p.exec(command);
            assert_eq!(out.status, code, "{command} {:?}", out.lines);
            assert!(
                out.lines.join("\n").contains(text),
                "{command} {:?}",
                out.lines
            );
        }
    }
    #[test]
    fn example_scripts_run_without_modifying_the_volume() {
        let mut p = ready();
        // Ctrl+Alt+T may inherit a directory from the focused Editor.
        assert_eq!(p.exec("cd '/home/user/Рабочий стол'").status, 0);
        let rev = p.fs.revision();
        for (name, text) in [
            ("hello", "Hello Linux\nHello Windows\nHello Android\nReady"),
            ("files", "Counter.apk"),
            ("conditions", "value 1\nmiddle\nvalue 3"),
            ("android", "Counter"),
            ("network", "Network | e1000"),
            ("system", "Display | Wide"),
        ] {
            let out = p.exec(&format!("sh /home/user/Lab/Scripts/{name}.sh"));
            let result: String = out.lines.join("\n");
            assert!(result.contains(text), "{name}: {result}");
            assert_eq!(out.status, 0, "{name}: {result}");
        }
        assert_eq!(rev, p.fs.revision());
    }
}
