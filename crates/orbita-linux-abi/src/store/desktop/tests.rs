use super::*;
use crate::store::edit;

#[test]
fn a_missing_or_short_volume_never_yields_a_tree() {
    fn shareable<T: Send + Sync>() {}
    shareable::<DesktopSystem>();
    for bytes in [b"".as_slice(), b"ORBIMG\x03\x01", b"ORBRDY01", &[0; 512]] {
        assert!(DesktopSystem::new(Arc::new(bytes.to_vec())).is_err());
    }
    assert_eq!(VOLUME_BYTES % 512, 0);
    assert!(VOLUME_BYTES < 64 << 20);
}

#[test]
fn names_reject_commands_and_helpers_even_with_a_library_header() {
    assert!(library("/usr/lib/x86_64-linux-gnu/libdl.so.2"));
    assert!(library("/usr/lib/x86_64-linux-gnu/gconv/UTF-32.so"));
    for name in [
        "/usr/bin/locale", "/usr/sbin/ldconfig", "/usr/bin/other.so.1",
        "/usr/lib/x86_64-linux-gnu/glib-2.0/gio-launch-desktop",
        "/usr/lib/x86_64-linux-gnu/glib-2.0/gio-querymodules",
        "/usr/lib/x86_64-linux-gnu/libgtk-3-0t64/gtk-query-immodules-3.0",
        "/usr/lib/x86_64-linux-gnu/gdk-pixbuf-2.0/gdk-pixbuf-query-loaders",
        "/usr/lib/x86_64-linux-gnu/glib-2.0/glib-compile-schemas",
        "/Telegram/Telegram", "/Telegram/Updater", "/Telegram/TelegramHelpers/TelegramWidgetHelper",
    ] {
        assert!(!library(name) && !data_file(name));
    }
}

#[test]
#[ignore = "requires a verified system tar produced by scripts/build-source-desktop.py"]
fn pinned_system_volume() {
    let path = std::env::var_os("ORBITA_DESKTOP_SYSTEM_VOLUME").expect("set ORBITA_DESKTOP_SYSTEM_VOLUME");
    let start = std::time::Instant::now();
    let volume = Arc::new(std::fs::read(path).unwrap());
    let read_us = start.elapsed().as_micros();
    let open = std::time::Instant::now();
    let system = DesktopSystem::new(volume.clone()).unwrap();
    let verified_us = open.elapsed().as_micros();
    assert!(Arc::ptr_eq(&volume, system.version()));
    assert_eq!(system.bytes(), VOLUME_BYTES);
    let main = Arc::new(vec![0x5a; 1 << 20]);
    for path in ["/lib64/ld-linux-x86-64.so.2", "/usr/bin/../lib/a", "/usr/bin/v8-engine", "/usr/bin/"] {
        assert!(system.clone().mount(path, main.clone()).is_err());
    }
    let path = "/usr/bin/DesktopTest";
    assert!(system.clone().mount(path, Arc::new(Vec::new())).is_err());
    let mounted = std::time::Instant::now();
    let mut store = system.mount(path, main.clone()).unwrap();
    std::println!("desktop-system bytes={} read_us={} verified_us={} mount_us={}",
        VOLUME_BYTES, read_us, verified_us, mounted.elapsed().as_micros());
    store.links.insert("/proc/self/exe".into(), path.into());
    assert_eq!(store.modes.get(path), Some(&0o555));
    assert!(core::ptr::eq(store.file("/proc/self/exe").unwrap().as_slice(), main.as_slice()));
    assert!(store.code_file(path, false).is_err());
    assert!(store.code_file("/proc/self/exe", false).is_err());
    assert_eq!(store.command_images.len(), 1);
    assert_eq!(store.resolve(INTERPRETER).unwrap(), LOADER);
    assert!(store.code_file(INTERPRETER, true).unwrap().plan().is_some());
    assert!(store.code_file(INTERPRETER, false).is_err());
    assert!(store.code_file(LOADER, true).is_err());
    assert_eq!(store.file("/etc/fonts/fonts.conf").unwrap().as_slice(), FONTS);
    assert!(store.dirs.contains("/tmp/fontconfig"));
    for name in REQUIRED {
        let path = ["/lib/x86_64-linux-gnu/", name].concat();
        let module = store.file(&path).unwrap();
        let base = volume.as_ptr_range();
        assert!(base.contains(&module.as_ptr()));
        assert!(base.contains(&module.as_ptr().wrapping_add(module.len() - 1)));
        assert!(store.code_file(&path, false).is_err());
    }
    for name in ["/Telegram/Telegram", "/usr/bin/getent", "/usr/sbin/ldconfig"] {
        assert!(store.file(name).is_err());
    }
    for path in [
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/lib/locale/C.utf8/LC_CTYPE", "/usr/share/X11/xkb/rules/xorg",
    ] {
        assert!(!store.file(path).unwrap().is_empty());
    }
    let loader = store.files.get_mut(LOADER).unwrap();
    edit(loader).unwrap()[0] ^= 1;
    assert!(store.code_file(INTERPRETER, true).is_err());
    drop(store);
    let mut bytes = Arc::try_unwrap(volume).ok().unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    assert!(DesktopSystem::new(Arc::new(bytes)).is_err());
}
