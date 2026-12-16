//! Seed and verify a disposable OrbitaFS image for the QEMU desktop workflow.
use std::{
    env,
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
};

use orbita_fs::diskfs::{OrbitaDiskFs, SECTOR, SectorDevice};

const DIR: &str = "/home/user/!workflow/nested space";
const STDIN_DIR: &str = "/home/папка ввода";
const STDIN_NAME: &str = "вход с пробелом.bin";
const STDIN_RELATIVE: &[u8] = b"\xfe\x00cwd\r\n";
const SECTORS: u32 = 32768;
const SCRIPT: &[u8] = include_bytes!("fixtures/gui-workflow.sh");

struct Image(File);

impl SectorDevice for Image {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
        self.0
            .seek(SeekFrom::Start(u64::from(lba) * SECTOR as u64))
            .and_then(|_| self.0.read_exact(out))
            .is_ok()
    }
    fn write_sector(&mut self, lba: u32, data: &[u8; SECTOR]) -> bool {
        self.0
            .seek(SeekFrom::Start(u64::from(lba) * SECTOR as u64))
            .and_then(|_| self.0.write_all(data))
            .is_ok()
    }
}

/// `seed` creates a new image; `verify` checks exact bytes and never writes.
fn main() {
    let mut args = env::args().skip(1);
    let action = args.next().expect("seed or verify");
    let path = args.next().expect("disk image path");
    assert!(args.next().is_none(), "unexpected argument");
    match action.as_str() {
        "seed-stdin-capacity" => {
            let mut image = Image(OpenOptions::new().read(true).write(true).create_new(true).open(path).unwrap());
            image.0.set_len(u64::from(SECTORS) * SECTOR as u64).unwrap();
            OrbitaDiskFs::format(&mut image, SECTORS).unwrap();
            let mut fs = OrbitaDiskFs::mount(&mut image).unwrap();
            let payload: Vec<u8> = (0u32..65_536).map(|i| ((i * 37) ^ (i >> 7) ^ (i >> 11)) as u8).collect();
            assert!(fs.write_file(&mut image, "/home/stdin-capacity.bin", &payload));
            let mut over = payload;
            over.push(0x7b);
            assert!(fs.write_file(&mut image, "/home/stdin-over.bin", &over));
            assert!(fs.write_file(&mut image, "/home/вход с пробелом.bin", b"\x00\xffUTF\r\n"));
            assert!(fs.write_file(&mut image, "/home/вывод с пробелом.txt", b"original output\r\n"));
            assert!(fs.create_dir(&mut image, STDIN_DIR));
            assert!(fs.write_file(&mut image, &format!("{STDIN_DIR}/{STDIN_NAME}"), STDIN_RELATIVE));
            assert!(fs.write_file(&mut image, "/home/stdin-capacity.sh",
                include_bytes!("fixtures/native-stdin-capacity.sh")));
            image.0.sync_all().unwrap();
        }
        "verify-stdin-capacity" => {
            let mut image = Image(File::open(path).unwrap());
            let fs = OrbitaDiskFs::mount(&mut image).unwrap();
            let payload: Vec<u8> = (0u32..65_536).map(|i| ((i * 37) ^ (i >> 7) ^ (i >> 11)) as u8).collect();
            for name in ["/home/stdin-capacity.bin", "/home/stdin-capacity-output.bin"] {
                assert_eq!(fs.read_file(&mut image, name).as_deref(), Some(payload.as_slice()), "{name}");
            }
            for name in ["/home/вход с пробелом.bin", "/home/stdin-quoted-output.bin"] {
                assert_eq!(fs.read_file(&mut image, name).as_deref(), Some(&b"\x00\xffUTF\r\n"[..]), "{name}");
            }
            for name in ["/home/stdin-capacity-install", "/home/stdin-capacity-exit", "/home/stdin-quoted-exit"] {
                assert_eq!(fs.read_file(&mut image, name).as_deref(), Some(&b"0"[..]), "{name}");
            }
            for name in [STDIN_NAME, "stdin-relative-output.bin"] {
                let path = format!("{STDIN_DIR}/{name}");
                assert_eq!(fs.read_file(&mut image, &path).as_deref(), Some(STDIN_RELATIVE), "{path}");
            }
            for (name, expected) in [
                ("stdin-relative-exit", &b"0"[..]),
                ("stdin-relative-cwd", STDIN_DIR.as_bytes()),
            ] {
                let path = format!("{STDIN_DIR}/{name}");
                assert_eq!(fs.read_file(&mut image, &path).as_deref(), Some(expected), "{path}");
                assert!(fs.read_file(&mut image, &format!("/home/{name}")).is_none());
            }
            assert!(fs.read_file(&mut image, "/home/stdin-relative-output.bin").is_none());
            let capture = format!("{STDIN_DIR}/вывод с пробелом.txt");
            // Preserve the application's newline, then the shell's separator before status.
            assert_eq!(fs.read_file(&mut image, &capture).as_deref(),
                Some(&b"ORB_ROOT_STDIN_RUST_PASS:relative\n\nstdin-rs exited with code 0"[..]));
            assert_eq!(fs.read_file(&mut image, "/home/вывод с пробелом.txt").as_deref(),
                Some(&b"original output\r\n"[..]));
            let mut over = payload;
            over.push(0x7b);
            assert_eq!(fs.read_file(&mut image, "/home/stdin-over.bin").as_deref(), Some(over.as_slice()));
            assert_eq!(fs.read_file(&mut image, "/home/stdin-over-exit").as_deref(), Some(&b"1"[..]));
            assert_eq!(fs.read_file(&mut image, "/home/stdin-over-error").as_deref(),
                Some(&b"native input file exceeds 64 KiB"[..]));
            println!("Verified 65536 stdin bytes and refusal of byte 65537 on the stopped disk");
        }
        "seed-stdin-order" => {
            let mut image = Image(OpenOptions::new().read(true).write(true).create_new(true).open(path).unwrap());
            image.0.set_len(u64::from(SECTORS) * SECTOR as u64).unwrap();
            OrbitaDiskFs::format(&mut image, SECTORS).unwrap();
            let mut fs = OrbitaDiskFs::mount(&mut image).unwrap();
            assert!(fs.write_file(&mut image, "/home/input", b"original\r\n"));
            assert!(fs.write_file(&mut image, "/home/empty", b""));
            assert!(fs.write_file(&mut image, "/home/order.sh", include_bytes!("fixtures/native-stdin-order.sh")));
            image.0.sync_all().unwrap();
        }
        "verify-stdin-order" => {
            let mut image = Image(File::open(path).unwrap());
            let fs = OrbitaDiskFs::mount(&mut image).unwrap();
            for (name, bytes) in [
                ("/home/order-good", &b"0"[..]), ("/home/order-missing", &b"1"[..]),
                ("/home/order-dir", &b"1"[..]), ("/home/order-reverse", &b"1"[..]),
                ("/home/input", &b"original\r\n"[..]), ("/home/empty", &b""[..]),
            ] {
                assert_eq!(fs.read_file(&mut image, name).as_deref(), Some(bytes), "{name}");
            }
            // Orbita's command redirection preserves the error message. No
            // native application output may be mixed into these three files.
            for (name, error) in [
                ("/home/order-missing.out", &b"redirect < \"/home/no-input\": NotFound"[..]),
                ("/home/order-dir.out", &b"redirect < \"/home\": IsDirectory"[..]),
                ("/home/order-reverse.out", &b"redirect < \"/home/no-input\": NotFound"[..]),
            ] {
                assert_eq!(fs.read_file(&mut image, name).as_deref(), Some(error), "{name}");
            }
            assert!(fs.read_file(&mut image, "/home/order-good.out").is_some_and(|data| !data.is_empty()));
            println!("Verified ordered native stdin statuses and exact source bytes on the stopped disk");
        }
        "seed-installed-layouts" | "seed-installed-layouts-mismatch" | "seed-installed-layouts-oversize" => {
            let mut image = Image(
                OpenOptions::new().read(true).write(true).create_new(true).open(path).unwrap()
            );
            image.0.set_len(u64::from(SECTORS) * SECTOR as u64).unwrap();
            OrbitaDiskFs::format(&mut image, SECTORS).unwrap();
            let mut fs = OrbitaDiskFs::mount(&mut image).unwrap();
            let fr = &include_bytes!("../../../docs/examples/keyboard-layouts/fr-demo.orblayout")[..];
            let es = &include_bytes!("../../../docs/examples/keyboard-layouts/es-demo.orblayout")[..];
            // Independent format fixture, not generated by the parser under test.
            let encoded = b"OKI\x01\x02\x02\x07fr-demo\x07es-demo";
            let mut oversize = [0; 271];
            oversize[..encoded.len()].copy_from_slice(encoded);
            let index = if action == "seed-installed-layouts-oversize" { &oversize[..] } else { encoded };
            assert!(fs.write_file(&mut image, "/etc/orbita-keyboard-installed.oki", index));
            assert!(fs.write_file(&mut image, "/etc/orbita-keyboards/fr-demo.orblayout", fr));
            assert!(fs.write_file(&mut image, "/etc/orbita-keyboards/es-demo.orblayout",
                if action == "seed-installed-layouts-mismatch" { fr } else { es }));
            assert!(fs.write_file(&mut image, "/etc/orbita-keyboard-layout.dat", b"OKL\x02RU\x00"));
            image.0.sync_all().unwrap();
        }
        "verify-installed-layouts" | "verify-installed-layouts-menu" | "verify-installed-preference-es" => {
            let mut image = Image(File::open(path).unwrap());
            let fs = OrbitaDiskFs::mount(&mut image).unwrap();
            for (path, bytes) in [
                ("/etc/orbita-keyboard-installed.oki", &b"OKI\x01\x02\x02\x07fr-demo\x07es-demo"[..]),
                ("/etc/orbita-keyboards/fr-demo.orblayout",
                    &include_bytes!("../../../docs/examples/keyboard-layouts/fr-demo.orblayout")[..]),
                ("/etc/orbita-keyboards/es-demo.orblayout",
                    &include_bytes!("../../../docs/examples/keyboard-layouts/es-demo.orblayout")[..]),
                ("/etc/orbita-keyboard-layout.dat", &b"OKL\x02RU\x00"[..]),
            ] {
                assert_eq!(fs.read_file(&mut image, path).as_deref(), Some(bytes));
            }
            if action == "verify-installed-preference-es" {
                // Verify independently of the production encoder and parser.
                let mut expected = [0u8; 37];
                expected[..12].copy_from_slice(b"OKS\x01\x07es-demo");
                let saved = fs.read_file(&mut image, "/etc/orbita-keyboard-choice.oks").unwrap();
                assert_eq!(saved, expected);
                println!("Verified exact Spanish preference; packages, index and built-in RU unchanged");
            }
            if action == "verify-installed-layouts-menu" {
                let text = fs.read_file(&mut image, "/home/user/installed-menu.txt").unwrap();
                assert_eq!(text, "фqaф".as_bytes());
                println!("Verified exact UTF-8 through RU, French, Spanish and RU again");
            }
        }
        "seed-layout-read"
        | "seed-layout-candidate"
        | "seed-layout-candidate-malformed"
        | "seed-layout-candidate-oversize"
        | "seed-layout-candidate-reserved" => {
            let mut image = Image(
                OpenOptions::new().read(true).write(true).create_new(true).open(path).unwrap()
            );
            image.0.set_len(u64::from(SECTORS) * SECTOR as u64).unwrap();
            OrbitaDiskFs::format(&mut image, SECTORS).unwrap();
            let mut fs = OrbitaDiskFs::mount(&mut image).unwrap();
            let dir = "/home/user/!layout-probe";
            let valid = "orbita-keyboard-layout-v1\r\nfr-demo\r\nFrançais\r\n1F\t00E9\t00C9\r\n";
            let malformed = b"orbita-keyboard-layout-v1\ndemo\nDemo\n28\t0061\t0041\n";
            let mut oversize = [b' '; 4097];
            oversize[..valid.len()].copy_from_slice(valid.as_bytes());
            let candidate_data = match action.as_str() {
                "seed-layout-candidate" => Some(valid.as_bytes()),
                "seed-layout-candidate-malformed" => Some(malformed.as_slice()),
                "seed-layout-candidate-oversize" => Some(oversize.as_slice()),
                "seed-layout-candidate-reserved" => {
                    Some(b"orbita-keyboard-layout-v1\nen\nEnglish\n1F\t0061\t0041\n".as_slice())
                }
                _ => None,
            };
            if let Some(bytes) = candidate_data {
                // A disposable test image only. No system preference is written.
                assert!(fs.write_file(&mut image, "/etc/orbita-keyboard-candidate.orblayout", bytes));
            }
            for (name, bytes) in [
                ("valid", valid.as_bytes()),
                ("es", &include_bytes!("../../../docs/examples/keyboard-layouts/es-demo.orblayout")[..]),
                ("oversize", oversize.as_slice()),
                ("malformed", malformed.as_slice()),
            ] {
                assert!(fs.write_file(&mut image, &format!("{dir}/{name}.orblayout"), bytes));
            }
            image.0.sync_all().unwrap();
        }
        "seed" | "seed-appearance" => {
            let mut image = Image(
                OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create_new(true)
                    .open(path)
                    .unwrap(),
            );
            image.0.set_len(u64::from(SECTORS) * SECTOR as u64).unwrap();
            OrbitaDiskFs::format(&mut image, SECTORS).unwrap();
            let mut fs = OrbitaDiskFs::mount(&mut image).unwrap();
            if action == "seed-appearance" {
                // Stored fixture intentionally exceeds the eight-byte record;
                // the app must see the default, not a shell-visible shadow.
                assert!(fs.write_file(&mut image, "/etc/orbita-appearance.dat", &[0x41; 4096]));
            } else {
                assert!(fs.write_file(&mut image, &format!("{DIR}/a.txt"), b"orbita-workflow\r\n"));
                assert!(fs.write_file(&mut image, &format!("{DIR}/run.sh"), SCRIPT));
            }
            image.0.sync_all().unwrap();
        }
        "verify-stored-layout-ru" | "verify-restored-layout-text" | "verify-invalid-layout" => {
            let mut image = Image(File::open(path).unwrap());
            let fs = OrbitaDiskFs::mount(&mut image).unwrap();
            let expected: &[u8] = match action.as_str() {
                "verify-stored-layout-ru" => b"OKL\x02RU\x00",
                "verify-restored-layout-text" => b"OKL\x02EN\x00",
                _ => b"OKL\x01RU!!",
            };
            assert_eq!(fs.read_file(&mut image, "/etc/orbita-keyboard-layout.dat").as_deref(), Some(expected));
            assert!(fs.read_file(&mut image, "/etc/orbita-appearance.dat").is_none(),
                    "choosing a keyboard layout must not write appearance settings");
            if action == "verify-restored-layout-text" {
                let text = fs.read_file(&mut image, "/home/kbd.txt").unwrap();
                assert_eq!(text, "а".as_bytes(), "actual PS/2 text after cold startup");
            }
        }
        "seed-invalid-layout" => {
            // Test harness only: alter a disposable guest image while it is off.
            let mut image = Image(OpenOptions::new().read(true).write(true).open(path).unwrap());
            let mut fs = OrbitaDiskFs::mount(&mut image).unwrap();
            assert!(fs.write_file(&mut image, "/etc/orbita-keyboard-layout.dat", b"OKL\x01RU!!"));
            image.0.sync_all().unwrap();
        }
        "verify-alt-hotkey-editor" | "verify-hotkey-off" | "verify-hotkey-off-tray-ru" => {
            let mut image = Image(File::open(path).unwrap());
            let fs = OrbitaDiskFs::mount(&mut image).unwrap();
            let expected: &[u8] = match action.as_str() {
                "verify-alt-hotkey-editor" => b"OKL\x02EN\x01",
                "verify-hotkey-off" => b"OKL\x02EN\x02",
                _ => b"OKL\x02RU\x02",
            };
            assert_eq!(fs.read_file(&mut image, "/etc/orbita-keyboard-layout.dat").as_deref(), Some(expected));
            assert_eq!(fs.read_file(&mut image, "/home/user/hotkey.txt").as_deref(),
                       Some("xааx".as_bytes()), "only deliberate keys reached the editor");
            assert!(fs.read_file(&mut image, "/etc/orbita-appearance.dat").is_none());
        }
        "verify-candidate-session" | "verify-candidate-restart" => {
            let mut image = Image(File::open(path).unwrap());
            let fs = OrbitaDiskFs::mount(&mut image).unwrap();
            assert_eq!(fs.read_file(&mut image, "/home/user/session-layout.txt").as_deref(),
                       Some("xéÉ32".as_bytes()));
            if action == "verify-candidate-restart" {
                assert_eq!(fs.read_file(&mut image, "/home/user/session-reboot.txt").as_deref(),
                           Some(b"2".as_slice()));
            }
            assert!(fs.read_file(&mut image, "/etc/orbita-keyboard-layout.dat").is_none());
            assert!(fs.read_file(&mut image, "/etc/orbita-appearance.dat").is_none());
            let candidate = fs.read_file(&mut image, "/etc/orbita-keyboard-candidate.orblayout");
            assert_eq!(candidate.as_deref(), Some("orbita-keyboard-layout-v1\r\nfr-demo\r\nFrançais\r\n1F\t00E9\t00C9\r\n".as_bytes()));
        }
        "verify-keyboard-layout" => {
            let mut image = Image(File::open(path).unwrap());
            let fs = OrbitaDiskFs::mount(&mut image).unwrap();
            let actual = fs.read_file(&mut image, &format!("{DIR}/a.txt")).unwrap();
            assert_eq!(actual, "аxorbita-workflow\r\n".as_bytes());
            println!("Verified Cyrillic and Latin bytes in the same editor window");
        }
        "verify-keyboard-menu" => {
            let mut image = Image(File::open(path).unwrap());
            let fs = OrbitaDiskFs::mount(&mut image).unwrap();
            let actual = fs.read_file(&mut image, &format!("{DIR}/a.txt")).unwrap();
            assert_eq!(actual, "аxаorbita-workflow\r\n".as_bytes());
            println!("Verified keyboard and mouse layout selection without lost editor input");
        }
        "verify-manual-installed" | "verify-manual-removed" | "verify-manual-reboot" => {
            use orbita_fs::diskfs::manual_packages::{ManualPackageStore, PackageName};
            let mut image = Image(File::open(path).unwrap());
            let mut fs = OrbitaDiskFs::mount(&mut image).unwrap();
            let name = PackageName::parse("terminal-session-probe").unwrap();
            let installed = action == "verify-manual-installed";
            let mut store = ManualPackageStore::new(&mut fs, &mut image);
            let bytes = store.load(name).unwrap();
            assert_eq!(store.names().iter().any(|entry| entry == name.as_str()), installed);
            assert_eq!(bytes.is_some(), installed);
            if let Some(bytes) = bytes {
                assert!(bytes.starts_with(b"ORBEXEC\0"));
            }
            assert!(fs.read_file(&mut image, "/apps/terminal-session-probe.orbexec").is_none());
            assert!(fs.read_file(&mut image, "/var/lib/orbita/pkg/installed.txt").is_none());
            if !installed {
                let status = if action == "verify-manual-reboot" { ("/home/last", b"1") } else { ("/home/del", b"0") };
                assert_eq!(fs.read_file(&mut image, status.0).as_deref(), Some(&status.1[..]));
            }
            println!("Verified {action} against freshly mounted OrbitaFS");
        }
        "verify-calculator" => {
            let mut image = Image(File::open(path).unwrap());
            let fs = OrbitaDiskFs::mount(&mut image).unwrap();
            let result = fs.read_file(&mut image, "/home/user/calc-proof.txt").unwrap();
            assert_eq!(&result, b"calc:-13.676543210987654321098766", "calculator clipboard result mismatch");
            println!("Verified calculator clipboard: calc:-13.676543210987654321098766");
        }
        "verify-terminal-history" => {
            let mut image = Image(File::open(path).unwrap());
            let fs = OrbitaDiskFs::mount(&mut image).unwrap();
            for (name, expected) in [("draft.txt", "draft"), ("recall.txt", "sh run.sh")] {
                let got = fs.read_file(&mut image, &format!("{DIR}/{name}"))
                    .unwrap_or_else(|| panic!("missing terminal history proof {name}"));
                assert_eq!(got, expected.as_bytes(), "wrong contents in {name}");
            }
            println!("Verified restored terminal draft and recalled command in {DIR}");
        }
        "verify-terminal-search" => {
            let mut image = Image(File::open(path).unwrap());
            let fs = OrbitaDiskFs::mount(&mut image).unwrap();
            for (name, expected) in [("search.txt", "sh run.sh"), ("escape.txt", "kept")] {
                let got = fs.read_file(&mut image, &format!("{DIR}/{name}"))
                    .unwrap_or_else(|| panic!("missing terminal search proof {name}"));
                assert_eq!(got, expected.as_bytes(), "wrong contents in {name}");
            }
            println!("Verified older Ctrl+R match and Escape draft recovery in {DIR}");
        }
        "verify-terminal-input" => {
            let mut image = Image(File::open(path).unwrap());
            let fs = OrbitaDiskFs::mount(&mut image).unwrap();
            for (name, expected) in [("clip.txt", &b"echo payload"[..]),
                ("clip-run.txt", &b"payload"[..]), ("tab.txt", &b"zxorbita-workflow\r\n"[..])] {
                let got = fs.read_file(&mut image, &format!("{DIR}/{name}"))
                    .unwrap_or_else(|| panic!("missing terminal input proof {name}"));
                assert_eq!(got, expected, "wrong contents in {name}");
            }
            println!("Verified terminal/editor clipboard, keypad Enter and Tab in {DIR}");
        }
        "verify-explorer-tag" => {
            let mut image = Image(File::open(path).unwrap());
            let fs = OrbitaDiskFs::mount(&mut image).unwrap();
            assert_eq!(
                fs.read_file(&mut image, "/home/user/.orbita-tags").as_deref(),
                Some(format!("work\t{DIR}/run.sh\n").as_bytes()),
                "the Work tag was not persisted for the selected script",
            );
            println!("Verified Explorer's persisted Work tag for {DIR}/run.sh");
        }
        // Test-only fixed-path readback, using a read-only handle. No arbitrary
        // image paths from the guest are interpreted as host filenames.
        "verify-screenshot-viewer-did-not-save" => {
            use orbita_fs::diskfs::ReadFileError::NotFound;
            let mut image = Image(File::open(path).unwrap());
            let fs = OrbitaDiskFs::mount(&mut image).unwrap();
            assert!(fs.list_dir("/home/user/Screenshots").is_none_or(|names| names.is_empty()));
            assert_eq!(fs.read_file_checked(&mut image, "/home/user/Screenshots/screenshot-01.png", 1),
                Err(NotFound));
        }
        "read-screenshot-notice-proof" => {
            const FIRST: &str = "/home/user/Screenshots/screenshot-01.png";
            const SECOND: &str = "/home/user/Screenshots/screenshot-02.png";
            let mut image = Image(File::open(path).unwrap());
            let fs = OrbitaDiskFs::mount(&mut image).unwrap();
            let png = fs.read_file_checked(&mut image, FIRST, 1024 * 1024).unwrap();
            assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
            assert!(fs.read_file(&mut image, SECOND).is_none(), "extra save");
            std::io::stdout().lock().write_all(&png).unwrap();
        }
        "verify" | "verify-editor" | "verify-explorer-pointer" => {
            let mut image = Image(File::open(path).unwrap());
            let fs = OrbitaDiskFs::mount(&mut image).unwrap();
            assert_eq!(
                fs.read_file(&mut image, &format!("{DIR}/a.txt")).as_deref(),
                Some(&b"zxorbita-workflow\r\n"[..]),
                "the editor did not save the expected file",
            );
            if action == "verify-editor" {
                println!("Verified editor save: {DIR}/a.txt");
                return;
            }
            if action == "verify-explorer-pointer" {
                assert_eq!(
                    fs.read_file(&mut image, &format!("{DIR}/path.txt")).as_deref(),
                    Some(&b"/home/user"[..]), "clipboard did not contain exact absolute path",
                );
            }
            for (file, expected) in [
                ("proof.txt", DIR),
                ("loop.txt", "beta"),
                ("copy.txt", "zxorbita-workflow\r\n"),
            ] {
                let got = fs
                    .read_file(&mut image, &format!("{DIR}/{file}"))
                    .unwrap_or_else(|| panic!("the script did not create {DIR}/{file}"));
                assert_eq!(got, expected.as_bytes(), "wrong contents in {file}");
            }
            println!("Verified editor save and nested script output: {DIR}/proof.txt");
        }
        _ => panic!("expected seed, verify, verify-editor, verify-calculator verify-terminal-history, verify-terminal-search or verify-terminal-input"),
    }
}
