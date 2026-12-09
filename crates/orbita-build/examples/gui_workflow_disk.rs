//! Seed and verify a disposable OrbitaFS image for the QEMU desktop workflow.
use std::{
    env,
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
};

use orbita_fs::diskfs::{OrbitaDiskFs, SECTOR, SectorDevice};

const DIR: &str = "/home/user/!workflow/nested space";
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
