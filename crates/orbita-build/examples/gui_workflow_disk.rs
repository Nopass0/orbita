//! Seed and verify a disposable OrbitaFS image for the QEMU desktop workflow.
#[path = "../../../scripts/fixtures/large_media.rs"]
mod large_media;
#[path = "../../../scripts/fixtures/recording.rs"]
mod recording;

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
/// Create an ordinary owner-executable file using the same desktop and
/// mirror interfaces as the OS. No app code is run, converted, or mapped.
/// This helper is used only for newly formatted, disposable test volumes.
fn save_launch_mode(disk: &mut OrbitaDiskFs, image: &mut Image, paths: &[&str]) {
    use orbita_fs::{AccessRequest, BlockSize, DesktopFiles, FsCapabilities, MemoryVolume, VolumeId};
    let block_size = BlockSize(512);
    let mut ram = MemoryVolume::new(
        VolumeId(0), block_size, u64::from(SECTORS), FsCapabilities { block_size, features: &[] },
    );
    assert_eq!(disk.restore_mirror(image, &mut ram, &["/home"], |_| true).failed, 0);
    ram.select_desktop_home(1000, [0; 16], false).unwrap();
    {
        let mut home = DesktopFiles::bind(&mut ram, 1000).unwrap();
        for &path in paths {
            let handle = home.open(path, AccessRequest::READ, None, false, false, false).unwrap();
            home.chmod(handle, 0o700).unwrap();
        }
    }
    for _ in 0..64 {
        let report = disk.poll_desktop_mirror(image, &mut ram, 32);
        assert_eq!(report.failed, 0);
        if !report.pending {
            return;
        }
    }
    panic!("test file metadata did not reach OrbitaFS");
}

fn main() {
    let mut args = env::args().skip(1);
    let action = args.next().expect("seed or verify");
    let path = args.next().expect("disk image path");
    if matches!(action.as_str(), "read" | "list") {
        let file = args.next().expect("absolute OrbitaFS file name");
        assert!(file.starts_with('/') && args.next().is_none(), "expected one file");
        let mut image = Image(File::open(path).unwrap());
        let sectors = image.0.metadata().unwrap().len() / SECTOR as u64;
        let fs = OrbitaDiskFs::mount_for_device(&mut image, sectors).unwrap();
        if action == "list" {
            // A name may contain whitespace or even a newline.
            let Some(names) = fs.list_dir(&file) else { std::process::exit(3) };
            let mut out = std::io::stdout().lock();
            for name in names {
                out.write_all(name.as_bytes()).unwrap();
                out.write_all(&[0]).unwrap();
            }
            return;
        }
        let Some(bytes) = fs.read_file(&mut image, &file) else { std::process::exit(3) };
        std::io::stdout().lock().write_all(&bytes).unwrap();
        return;
    }
    assert!(args.next().is_none(), "unexpected argument");
    match action.as_str() {
        _ if action.starts_with("seed-sh=") => {
            // Only an explicit private fixture, never a release payload.
            // No script is interpreted by the verifier or made executable.
            let script = std::path::Path::new(action.strip_prefix("seed-sh=").unwrap());
            assert!(script.is_absolute() && script.is_file() && !script.is_symlink());
            let mut bytes = Vec::new();
            File::open(script).unwrap().take(65_537).read_to_end(&mut bytes).unwrap();
            assert!(bytes.len() <= 65_536 && bytes.starts_with(b"#!/bin/sh\n"));
            assert!(!bytes.contains(&0) && std::str::from_utf8(&bytes).is_ok());
            let mut image = Image(
                OpenOptions::new().read(true).write(true).create_new(true).open(path).unwrap()
            );
            image.0.set_len(u64::from(SECTORS) * SECTOR as u64).unwrap();
            OrbitaDiskFs::format(&mut image, SECTORS).unwrap();
            let mut fs = OrbitaDiskFs::mount(&mut image).unwrap();
            assert!(fs.write_file(&mut image, "/home/user/setup", &bytes));
            assert_eq!(fs.read_file(&mut image, "/home/user/setup").as_deref(), Some(bytes.as_slice()));
            image.0.sync_all().unwrap();
        }
        "seed-web-static" => {
            // This disk exists only for an opt-in static replay. Profile
            // version 6, 100% zoom, CSS on. No scripts, external resources,
            // images, persisted history or address suggestions.
            let mut image = Image(
                OpenOptions::new().read(true).write(true).create_new(true).open(path).unwrap()
            );
            image.0.set_len(u64::from(SECTORS) * SECTOR as u64).unwrap();
            OrbitaDiskFs::format(&mut image, SECTORS).unwrap();
            let mut fs = OrbitaDiskFs::mount(&mut image).unwrap();
            let prefs = [6, 100, 1, 0, 0, 0, 0];
            let file = "/home/user/.orbita-browser";
            assert!(fs.write_file(&mut image, file, &prefs));
            assert_eq!(fs.read_file(&mut image, file).as_deref(), Some(prefs.as_slice()));
            image.0.sync_all().unwrap();
        }
        "seed-web-crypto" => {
            let mut image = Image(
                OpenOptions::new().read(true).write(true).create_new(true).open(path).unwrap()
            );
            image.0.set_len(u64::from(SECTORS) * SECTOR as u64).unwrap();
            OrbitaDiskFs::format(&mut image, SECTORS).unwrap();
            let mut fs = OrbitaDiskFs::mount(&mut image).unwrap();
            let page = include_str!("../../../scripts/fixtures/web/crypto.html").replace(
                "/* WEB_RANDOM_PROBE */",
                include_str!("../../../tests/ports/web-random.js"),
            );
            let file = "/home/user/colors.html";
            assert!(fs.write_file(&mut image, file, page.as_bytes()));
            assert_eq!(fs.read_file(&mut image, file).as_deref(), Some(page.as_bytes()));
            image.0.sync_all().unwrap();
        }
        "seed-nearby-a" | "seed-nearby-b" => {
            // Separate new volumes. The payload crosses packet, sector and
            // per-frame I/O boundaries. The last packet is deliberately short.
            let (name, size, salt) = if action == "seed-nearby-a" {
                ("/home/user/!Orbit-A.bin", 95_017usize, 0x5a)
            } else {
                ("/home/user/!Orbit-B.bin", 333_017usize, 0xab)
            };
            let mut options = OpenOptions::new();
            options.read(true).write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut image = Image(options.open(path).unwrap());
            const BLOCKS: u32 = 32 * 2048;
            image.0.set_len(u64::from(BLOCKS) * SECTOR as u64).unwrap();
            OrbitaDiskFs::format(&mut image, BLOCKS).unwrap();
            let mut fs = OrbitaDiskFs::mount(&mut image).unwrap();
            let bytes: Vec<u8> = (0..size)
                .map(|i| ((i * 73 + i / 257) as u8) ^ salt)
                .collect();
            assert!(fs.write_file(&mut image, name, &bytes));
            assert_eq!(fs.read_file(&mut image, name).unwrap(), bytes);
            image.0.sync_all().unwrap();
        }
        _ if action.starts_with("seed-external-apk=") || action.starts_with("seed-commons-apk=")
            || action.starts_with("seed-telegram-x=") || action.starts_with("seed-toast-apk=")
            || action.starts_with("seed-orbitcounter-apk=")
            || action.starts_with("seed-plantlight-apk=")
            || action.starts_with("seed-sview-apk=") || action.starts_with("seed-copytext-apk=")
            || action.starts_with("seed-linkcopier-apk=")
            || action.starts_with("seed-lightmeter-apk=")
            || action.starts_with("seed-android-prologue=") => {
            // Verified by the pinned release fixtures. Copy only onto a new
            // disposable volume. No APK code runs on the host.
            let telegram = action.starts_with("seed-telegram-x=");
            let prologue = action.starts_with("seed-android-prologue=");
            let receiver = if action.starts_with("seed-plantlight-apk=") {
                Some(("/home/user/Загрузки/PlantLight.apk", 18_618,
                      "ab56a4e686e68fea059515fd817a99ab44dc936f74a3b27020df9da3f8eba1e0"))
            } else if action.starts_with("seed-orbitcounter-apk=") {
                Some(("/home/user/Загрузки/OrbitCounter.apk", 11_216,
                      "a9388c0827499efd99172efea9e12c2556885f02646001890010f01d70bb5d1a"))
            } else if action.starts_with("seed-sview-apk=") {
                Some(("/home/user/Загрузки/sViewURL.apk", 20_814,
                      "a68501fd8a7fef120bc2b6dc122f0bb8eb7924679ed1b12a45b1547cf85b8950"))
            } else if action.starts_with("seed-linkcopier-apk=") {
                Some(("/home/user/Загрузки/LinkCopier.apk", 45_927,
                      "8d753e31c6b6327e65b23f4745c9b983bf4471b6eb7147c8a8d23a4d06b7cb87"))
            } else if action.starts_with("seed-lightmeter-apk=") {
                Some(("/home/user/Загрузки/LightMeter.apk", 12_433,
                      "e3702ab5024b71df6df279dfae99c2ac174a6b771f35684c6f1c215ed5f05861"))
            } else if action.starts_with("seed-copytext-apk=") {
                Some(("/home/user/Загрузки/CopyText.apk", 10_128,
                      "6c17dc2eb92878710c265912429c0eec38cba0e45d3e06375cdfc95fbd3b41c8"))
            } else {
                None
            };
            let (file, sizes) = if let Some((file, size, _)) = receiver {
                (file, size..=size)
            } else if prologue {
                ("/home/user/probe.apk", 1..=128 * 1024 * 1024)
            } else if telegram {
                ("/home/user/Загрузки/Telegram-X.apk", 47_891_189..=47_891_189)
            } else if action.starts_with("seed-toast-apk=") {
                ("/home/user/Загрузки/Toast.apk", 84_306..=84_306)
            } else if action.starts_with("seed-commons-apk=") {
                ("/home/user/Загрузки/List.apk", 20_480..=40_960)
            } else {
                ("/home/user/Загрузки/Hello.apk", 120_512..=120_512)
            };
            let input = std::path::Path::new(action.split_once('=').unwrap().1);
            assert!(input.is_absolute() && input.symlink_metadata().unwrap().is_file());
            let mut bytes = Vec::new();
            File::open(input).unwrap().take(*sizes.end() as u64 + 1).read_to_end(&mut bytes).unwrap();
            assert!(sizes.contains(&bytes.len()) && bytes.starts_with(b"PK\x03\x04"));
            if let Some((_, _, expected)) = receiver {
                use sha2::{Digest, Sha256};
                assert_eq!(format!("{:x}", Sha256::digest(&bytes)), expected);
            }
            let mut image = Image(OpenOptions::new().read(true).write(true).create_new(true).open(path).unwrap());
            let blocks: u32 = if prologue { 192 * 2048 } else if telegram { 96 * 2048 } else { 32 * 2048 };
            image.0.set_len(u64::from(blocks) * SECTOR as u64).unwrap();
            OrbitaDiskFs::format(&mut image, blocks).unwrap();
            let mut fs = OrbitaDiskFs::mount(&mut image).unwrap();
            assert!(fs.write_file(&mut image, file, &bytes));
            assert_eq!(fs.read_file(&mut image, file).as_deref(), Some(bytes.as_slice()));
            image.0.sync_all().unwrap();
        }
        "seed-invalid-account" => {
            // Newly created test volume only. Never alter an existing login.
            let mut image = Image(OpenOptions::new().read(true).write(true).create_new(true).open(path).unwrap());
            const BLOCKS: u32 = 32 * 2048;
            image.0.set_len(u64::from(BLOCKS) * SECTOR as u64).unwrap();
            OrbitaDiskFs::format(&mut image, BLOCKS).unwrap();
            let mut fs = OrbitaDiskFs::mount(&mut image).unwrap();
            assert!(fs.write_file(&mut image, "/.orbita-accounts.dat", b"truncated fixture"));
            image.0.sync_all().unwrap();
        }
        _ if action.starts_with("seed-source-linked=")
            || action.starts_with("seed-source-linked-dd=")
            || action.starts_with("seed-source-linked-bc=")
            || action.starts_with("seed-source-window=")
            || action.starts_with("seed-source-local=")
            || action.starts_with("seed-source-local-denied=")
            || action.starts_with("seed-source-folder=")
            || action.starts_with("seed-source-window-denied=") => {
            // No converted main or setup command. The folder variant
            // includes two data files, one inside the grant and one outside.
            let folder = action.starts_with("seed-source-folder=");
            let local = action.starts_with("seed-source-local");
            let window = action.starts_with("seed-source-window") || folder || local;
            let client = if folder {
                "/home/user/orb-folder"
            } else if window {
                "/home/user/weston-simple-shm"
            } else {
                "/home/user/old"
            };
            let dir = std::path::Path::new(action.split_once('=').unwrap().1);
            assert!(dir.is_absolute() && dir.is_dir(), "expected the test directory");
            let mut image = Image(OpenOptions::new().read(true).write(true).create_new(true).open(path).unwrap());
            image.0.set_len(u64::from(SECTORS) * SECTOR as u64).unwrap();
            OrbitaDiskFs::format(&mut image, SECTORS).unwrap();
            let mut fs = OrbitaDiskFs::mount(&mut image).unwrap();
            if action.starts_with("seed-source-linked-dd=") {
                let input = dir.join("sample");
                assert!(input.symlink_metadata().unwrap().is_file());
                let mut data = Vec::new();
                File::open(input).unwrap().take(8193).read_to_end(&mut data).unwrap();
                assert!((513..=8192).contains(&data.len()));
                assert!(fs.write_file(&mut image, "/home/user/sample", &data));
                assert_eq!(fs.read_file(&mut image, "/home/user/sample").as_deref(), Some(data.as_slice()));
                assert!(fs.read_file(&mut image, "/home/user/clone").is_none());
            }
            let mut files = vec![
                ("old", client, 1 << 20),
                ("ld-orbita", "/system/lib/x86-64/ld-orbita.orbimg", 225576),
                ("libc", "/system/lib/x86-64/libc.so.6.orbimg", 1995216),
            ];
            if window {
                files.extend([
                    ("ffi", "/system/lib/x86-64/libffi.so.8.orbimg", 47576),
                    ("wayland", "/system/lib/x86-64/libwayland-client.so.0.orbimg", 77192),
                ]);
            }
            if folder {
                files.extend([
                    ("seed", "/home/user/grant/seed", 9),
                    ("outer", "/home/user/outer", 7),
                ]);
            }
            if local {
                // Use an otherwise empty OrbitaFS volume. The firmware must
                // supply its own verified linker and graphics components.
                files.retain(|(source, _, _)| *source == "old");
                assert_eq!(files.len(), 1);
            }
            if action.starts_with("seed-source-linked-bc=") {
                files.extend([
                    ("sample", "/home/user/sample", 8192),
                    ("readline", "/system/lib/x86-64/libreadline.so.8.orbimg", 362728),
                    ("tinfo", "/system/lib/x86-64/libtinfo.so.6.orbimg", 220464),
                ]);
            }
            for (name, target, max) in files {
                let input = dir.join(name);
                assert!(input.symlink_metadata().unwrap().is_file());
                let mut data = Vec::new();
                File::open(input).unwrap().take(max + 1).read_to_end(&mut data).unwrap();
                assert!(!data.is_empty() && data.len() <= max as usize);
                assert!(fs.write_file(&mut image, target, &data));
                assert_eq!(fs.read_file(&mut image, target).as_deref(), Some(data.as_slice()));
            }
            if folder || action.starts_with("seed-source-window=") || action.starts_with("seed-source-local=") {
                save_launch_mode(&mut fs, &mut image, &[client]);
            }
            if local {
                assert!(fs.list_dir("/system/lib/x86-64").is_none());
            }
            image.0.sync_all().unwrap();
        }
        _ if action.starts_with("seed-source-copy=") || action.starts_with("seed-source-sbase-cold=") => {
            // Only the explicit first-command fixture carries a persisted
            // owner execute bit. The copy/denial fixture remains inert.
            let cold = action.starts_with("seed-source-sbase-cold=");
            let dir = std::path::Path::new(action.split_once('=').unwrap().1);
            assert!(dir.is_absolute() && dir.is_dir(), "expected the test directory");
            let mut image = Image(OpenOptions::new().read(true).write(true).create_new(true).open(path).unwrap());
            image.0.set_len(u64::from(SECTORS) * SECTOR as u64).unwrap();
            OrbitaDiskFs::format(&mut image, SECTORS).unwrap();
            let mut fs = OrbitaDiskFs::mount(&mut image).unwrap();
            for (name, prefix) in [("old", &b"\x7fELF\x02\x01\x01"[..]), ("sample", b"Orbita copy\n")] {
                let input = dir.join(name);
                assert!(input.symlink_metadata().unwrap().is_file());
                let mut bytes = Vec::new();
                File::open(input).unwrap().take(1_048_577).read_to_end(&mut bytes).unwrap();
                assert!(bytes.len() <= 1_048_576 && bytes.starts_with(prefix));
                if cold && name == "sample" {
                    assert_eq!(bytes, b"Orbita copy\n");
                }
                let target = format!("/home/user/{name}");
                assert!(fs.write_file(&mut image, &target, &bytes));
                assert_eq!(fs.read_file(&mut image, &target).as_deref(), Some(bytes.as_slice()));
            }
            if cold {
                save_launch_mode(&mut fs, &mut image, &["/home/user/old"]);
            }
            image.0.sync_all().unwrap();
        }
        _ if action.starts_with("seed-sbase=")
            || action.starts_with("seed-gunzip=")
            || action.starts_with("import-gunzip=")
            || action.starts_with("import-xxd=")
            || action.starts_with("import-nroff=")
            || action.starts_with("seed-pe-folder=")
            || action.starts_with("seed-nroff=")
            || action.starts_with("seed-clock=")
            || action.starts_with("seed-clock32=")
            || action.starts_with("seed-system=")
            || action.starts_with("seed-system32=")
            || action.starts_with("import-clock=")
            || action.starts_with("import-filt=")
            || action.starts_with("seed-filt=")
            || action.starts_with("import-w64=")
            || action.starts_with("import-finfo=")
            || action.starts_with("seed-finfo=")
            || action.starts_with("import-project=")
            || action.starts_with("import-config=")
            || action.starts_with("seed-w64=")
            || action.starts_with("seed-wintls=")
            || action.starts_with("import-wintls=")
            || action.starts_with("seed-win-document=")
            || action.starts_with("seed-win-document-utf8=")
            || action.starts_with("seed-shutter=")
            || action.starts_with("seed-files-nroff=")
            || action.starts_with("seed-files-xxd=")
            || action.starts_with("seed-files-uuidgen=")
            || action.starts_with("seed-launcher=")
            || action.starts_with("seed-wizard=")
            || action.starts_with("seed-portable=")
            || action.starts_with("seed-project=")
            || action.starts_with("seed-config=")
            || action.starts_with("seed-xxd=") => {
            // Linux sources never reach the test disk. The host converts
            // them before boot. No input program executes on the host.
            let (kind, dir) = action.split_once('=').unwrap();
            let seed = kind.replacen("import-", "seed-", 1);
            let convert = kind.starts_with("import-");
            let kind = seed.as_str();
            let dir = std::path::Path::new(dir);
            assert!(dir.is_absolute() && dir.is_dir(), "expected the test input directory");
            let files: &[(&str, &[u8])] = if kind == "seed-sbase" {
                &[("echo.elf", b"\x7fELF"), ("echo.exe", b"MZ")]
            } else if kind == "seed-portable" {
                &[("gunzip", b"\x7fELF"), ("sample.gz", b"\x1f\x8b"), ("xxd.exe", b"MZ"), ("source.hex", b"4f7262697461")]
            } else if kind == "seed-wizard" {
                &[("nsis.exe", b"MZ")]
            } else if kind == "seed-shutter" {
                &[("shuttercount.exe", b"MZ"), ("drop/DSC 0123.jpg", b"\xff\xd8")]
            } else if kind == "seed-files-uuidgen" {
                &[("uuidgen.exe", b"MZ"), ("zzout.txt", b"Ready")]
            } else if kind == "seed-files-nroff" {
                &[("nroff.exe", b"MZ"), ("0-vimtutor.1", b".TH VIMTUTOR 1 "), ("zzout.txt", b"Ready")]
            } else if kind == "seed-files-xxd" {
                &[("xxd.exe", b"MZ"), ("0-sample.bin", b"\x00\x07\xff\x80"), ("zzout.txt", b"Ready")]
            } else if kind == "seed-win-document-utf8" {
                &[("viewer.exe", b"MZ"), ("drop/data Отчёт.txt", b"Orbita"), ("drop/unshared.txt", b"Hidden")]
            } else if kind == "seed-win-document" {
                &[("viewer.exe", b"MZ"), ("drop/source.txt", b"Orbita"), ("drop/unshared.txt", b"Hidden")]
            } else if kind == "seed-launcher" {
                &[("w64devkit.exe", b"MZ")]
            } else if kind == "seed-clock" {
                &[("clock.exe", b"MZ")]
            } else if kind == "seed-system" {
                &[("system.exe", b"MZ"), ("zzout.txt", b"Ready")]
            } else if kind == "seed-system32" {
                &[("system32.exe", b"MZ"), ("zzout.txt", b"Ready")]
            } else if kind == "seed-clock32" {
                &[("clock32.exe", b"MZ")]
            } else if kind == "seed-finfo" {
                &[("finfo.exe", b"MZ"), ("source.txt", b"Orbita"), ("hidden.txt", b"Hidden")]
            } else if kind == "seed-project" {
                &[("pkg-config.exe", b"MZ"), ("app.pc", b"Name: "), ("lib.pc", b"Name: ")]
            } else if kind == "seed-config" {
                &[("pkg-config.exe", b"MZ")]
            } else if kind == "seed-pe-folder" {
                &[
                    ("nroff.exe", b"MZ"),
                    ("grant/page.1", b".TH DEMO 1\n"),
                    ("next.1", b".TH DEMO 1\n"),
                    ("private.1", b".TH DEMO 1\n"),
                ]
            } else if kind == "seed-nroff" {
                &[("nroff.exe", b"MZ"), ("plain.1", b".TH DEMO 1\n")]
            } else if kind == "seed-filt" {
                &[("vc++filt.exe", b"MZ"), ("symbols.txt", b"?add@Math@@")]
            } else if kind == "seed-xxd" {
                &[
                    ("xxd.exe", b"MZ"),
                    ("sample.bin", b"\x00\x07\xff\x80"),
                    ("source.hex", b"4f7262697461"),
                ]
            } else if kind == "seed-wintls" {
                &[("tls.exe", b"MZ")]
            } else if kind == "seed-w64" {
                &[("make2compdb.exe", b"MZ"), ("build.txt", b"gcc ")]
            } else {
                &[("gunzip", b"\x7fELF"), ("sample.gz", b"\x1f\x8b")]
            };
            let mut image = Image(OpenOptions::new().read(true).write(true).create_new(true).open(path).unwrap());
            image.0.set_len(u64::from(SECTORS) * SECTOR as u64).unwrap();
            OrbitaDiskFs::format(&mut image, SECTORS).unwrap();
            let mut fs = OrbitaDiskFs::mount(&mut image).unwrap();
            for &(name, magic) in files {
                let input = dir.join(name);
                assert!(input.symlink_metadata().unwrap().is_file());
                let mut bytes = Vec::new();
                File::open(input).unwrap().take(1_048_577).read_to_end(&mut bytes).unwrap();
                assert!(bytes.len() <= 1_048_576 && bytes.starts_with(magic));
                let target = if magic == b"\x7fELF" || convert && magic == b"MZ" {
                    bytes = orbita_compat::native::image::import(&bytes).unwrap();
                    orbita_compat::native::image::read(&bytes).unwrap();
                    assert!(fs.read_file(&mut image, &format!("/home/user/{name}")).is_none());
                    let stem = name.trim_end_matches(".exe").trim_end_matches(".elf");
                    println!("ORBIMG only {stem}.orbimg ({} B)", bytes.len());
                    format!("/home/user/{stem}.orbimg")
                } else {
                    format!("/home/user/{name}")
                };
                assert!(fs.write_file(&mut image, &target, &bytes));
                assert_eq!(fs.read_file(&mut image, &target).as_deref(), Some(bytes.as_slice()));
            }
            image.0.sync_all().unwrap();
        }
        "seed-java" | "seed-compat" | "seed-compat-reject" | "seed-source-cold" | "seed-window"
        | "seed-android-intents" => {
            let mut image = Image(OpenOptions::new().read(true).write(true).create_new(true).open(path).unwrap());
            image.0.set_len(u64::from(SECTORS) * SECTOR as u64).unwrap();
            OrbitaDiskFs::format(&mut image, SECTORS).unwrap();
            let mut fs = OrbitaDiskFs::mount(&mut image).unwrap();
            let programs: &[(&str,&[u8])] = if action == "seed-window" {
                &[
                    ("/home/user/window.exe", &include_bytes!("../../orbita-compat/tests/examples/window.exe")[..]),
                    ("/home/user/window32.exe", &include_bytes!("../../orbita-compat/tests/examples/window32.exe")[..]),
                ]
            } else if action == "seed-android-intents" {
                // Only installer inputs. The guest must approve every package.
                &[
                    ("/home/user/Загрузки/Album.apk", &include_bytes!("../../orbita-apk/tests/album/Album.apk")[..]),
                    ("/home/user/Загрузки/Echo.apk", &include_bytes!("../../orbita-apk/tests/echo/Echo.apk")[..]),
                    ("/home/user/Загрузки/Folders.apk", &include_bytes!("../../orbita-apk/tests/folders/Folders.apk")[..]),
                    ("/home/user/Загрузки/ShareOut.apk", &include_bytes!("../../orbita-apk/tests/shareout/ShareOut.apk")[..]),
                ]
            } else if matches!(action.as_str(), "seed-compat-reject" | "seed-source-cold") {
                // Both media start with the same bytes. Only the explicit
                // cold trial saves owner execute permission before boot.
                let raw = &include_bytes!("../../orbita-compat/tests/examples/hello.elf")[..];
                &[
                    ("/home/user/old", raw),
                    ("/home/user/renamed.orbimg", raw),
                    ("/home/user/hello.orbimg", &include_bytes!("../../../assets/test-kit/hello.orbimg")[..]),
                    ("/home/user/hello.exe", &include_bytes!("../../orbita-compat/tests/examples/hello.exe")[..]),
                    ("/home/user/hello32.exe", &include_bytes!("../../orbita-compat/tests/examples/hello32.exe")[..]),
                ]
            } else if action == "seed-compat" {
                &[
                    ("/home/user/hello.orbimg", &include_bytes!("../../../assets/test-kit/hello.orbimg")[..]),
                    ("/home/user/hello.exe", &include_bytes!("../../orbita-compat/tests/examples/hello.exe")[..]),
                    ("/home/user/hello32.exe", &include_bytes!("../../orbita-compat/tests/examples/hello32.exe")[..]),
                ]
            } else {
                &[
                    ("/home/user/sum.class", &include_bytes!("../../orbita-jvm/tests/examples/Sum.class")[..]),
                    ("/home/user/orbit.jar", &include_bytes!("../../orbita-jvm/tests/examples/orbit.jar")[..]),
                    ("/home/user/order.jar", &include_bytes!("../../orbita-jvm/tests/examples/order.jar")[..]),
                ]
            };
            for &(source, code) in programs {
                assert!(fs.write_file(&mut image, source, code));
                assert_eq!(fs.read_file(&mut image, source).as_deref(), Some(code));
            }
            if action == "seed-source-cold" {
                save_launch_mode(&mut fs, &mut image, &["/home/user/old", "/home/user/hello.orbimg"]);
            }
            image.0.sync_all().unwrap();
        }
        "seed-android" | "seed-android-desktop" | "seed-calculator" | "seed-calculator-desktop"
        | "seed-words" | "seed-words-desktop" | "seed-android-drop" | "seed-fetch"
        | "seed-inherited" | "seed-inherited-multidex" | "seed-inherited-application"
        | "seed-inherited-base" | "seed-android-launchbase" | "seed-android-tickets"
        | "seed-android-launchcount" | "seed-android-sessionowner" | "seed-android-typenames"
        | "seed-android-ballot" | "seed-android-stock" | "seed-android-haptics" | "seed-android-notices"
        | "seed-android-sensors"
        | "seed-android-rotation"
        | "seed-android-courier"
        | "seed-android-switchboard"
        | "seed-android-adaptive"
        | "seed-android-conditions"
        | "seed-android-altitude"
        | "seed-android-compass"
        | "seed-android-pending"
        | "seed-android-plot"
        | "seed-android-dial"
        | "seed-android-sketch"
        | "seed-android-touch"
        | "seed-android-pocket" | "seed-android-selfapk"
        | "seed-android-notebook" | "seed-android-readingmode" | "seed-android-mainqueue" | "seed-android-sharedqueue"
        | "seed-android-factory" | "seed-android-classlinks" | "seed-android-classpath" | "seed-android-members" | "seed-android-defaults" | "seed-android-panels" | "seed-android-voyage" | "seed-android-margin" | "seed-android-timepiece" | "seed-android-meridian" | "seed-android-epoch" | "seed-android-origin"
        | "seed-android-logbook" | "seed-android-notesize" | "seed-android-tune" | "seed-android-palette"
        | "seed-android-frame" | "seed-android-shade" | "seed-android-fragment" | "seed-android-args"
        | "seed-android-choice" | "seed-android-caption" | "seed-android-fields"
        | "seed-android-toolbar" | "seed-android-bootslots" | "seed-android-apkpaths" | "seed-android-apkread" | "seed-android-apklist"
        | "seed-android-opentext" | "seed-android-folio" | "seed-android-leaf" | "seed-android-byline"
        | "seed-android-document" | "seed-android-measure" | "seed-android-intervals" | "seed-android-blocks" | "seed-android-png-info" => {
            let mut image = Image(OpenOptions::new().read(true).write(true).create_new(true).open(path).unwrap());
            image.0.set_len(u64::from(SECTORS) * SECTOR as u64).unwrap();
            OrbitaDiskFs::format(&mut image, SECTORS).unwrap();
            let mut fs = OrbitaDiskFs::mount(&mut image).unwrap();
            let (source, apk): (&str, &[u8]) = if action == "seed-android-drop" {
                let png = &include_bytes!("../../../assets/wallpapers/glacier-arc.png")[..];
                let file = "/home/user/drop/Glacier.png";
                assert!(fs.write_file(&mut image, file, png));
                assert_eq!(fs.read_file(&mut image, file).as_deref(), Some(png));
                ("/home/user/inspector.apk", include_bytes!("../../orbita-apk/tests/inspector/Inspector.apk"))
            } else if action == "seed-android-ballot" {
                ("/home/user/Загрузки/Ballot.apk", include_bytes!("../../orbita-apk/tests/ballot/Ballot.apk"))
            } else if action == "seed-android-stock" {
                ("/home/user/Загрузки/Stock.apk", include_bytes!("../../orbita-apk/tests/stock/Stock.apk"))
            } else if action == "seed-android-compass" {
                ("/home/user/Загрузки/Compass.apk", include_bytes!("../../orbita-apk/tests/compass/Compass.apk"))
            } else if action == "seed-android-altitude" {
                ("/home/user/Загрузки/Altitude.apk", include_bytes!("../../orbita-apk/tests/altitude/Altitude.apk"))
            } else if action == "seed-android-courier" {
                ("/home/user/Загрузки/Courier.apk", include_bytes!("../../orbita-apk/tests/courier/Courier.apk"))
            } else if action == "seed-android-switchboard" {
                ("/home/user/Загрузки/Switchboard.apk", include_bytes!("../../orbita-apk/tests/switchboard/Switchboard.apk"))
            } else if action == "seed-android-adaptive" {
                ("/home/user/Загрузки/Adaptive.apk", include_bytes!("../../orbita-apk/tests/adaptive/Adaptive.apk"))
            } else if action == "seed-android-rotation" {
                ("/home/user/Загрузки/Rotation.apk", include_bytes!("../../orbita-apk/tests/rotation/Rotation.apk"))
            } else if action == "seed-android-conditions" {
                ("/home/user/Загрузки/Conditions.apk", include_bytes!("../../orbita-apk/tests/conditions/Conditions.apk"))
            } else if action == "seed-android-sensors" {
                ("/home/user/Загрузки/Sensors.apk", include_bytes!("../../orbita-apk/tests/sensors/Sensors.apk"))
            } else if action == "seed-android-haptics" {
                ("/home/user/Загрузки/Haptics.apk", include_bytes!("../../orbita-apk/tests/haptics/Haptics.apk"))
            } else if action == "seed-android-pending" {
                ("/home/user/Загрузки/Pending.apk", include_bytes!("../../orbita-apk/tests/pending/Pending.apk"))
            } else if action == "seed-android-plot" {
                ("/home/user/Загрузки/Plot.apk", include_bytes!("../../orbita-apk/tests/plot/Plot.apk"))
            } else if action == "seed-android-dial" {
                ("/home/user/Загрузки/Dial.apk", include_bytes!("../../orbita-apk/tests/dial/Dial.apk"))
            } else if action == "seed-android-touch" {
                ("/home/user/Загрузки/Touch.apk", include_bytes!("../../orbita-apk/tests/touch/Touch.apk"))
            } else if action == "seed-android-sketch" {
                ("/home/user/Загрузки/Sketch.apk", include_bytes!("../../orbita-apk/tests/sketch/Sketch.apk"))
            } else if action == "seed-android-notices" {
                ("/home/user/Загрузки/Notices.apk", include_bytes!("../../orbita-apk/tests/notices/Notices.apk"))
            } else if action == "seed-android-factory" {
                ("/home/user/Загрузки/Application.apk", include_bytes!("../../orbita-apk/tests/application/Application.apk"))
            } else if action == "seed-android-document" {
                let text = &b"Orbita\nLocal document\n"[..];
                let file = "/home/user/Документы/Note.txt";
                assert!(fs.write_file(&mut image, file, text));
                assert_eq!(fs.read_file(&mut image, file).as_deref(), Some(text));
                ("/home/user/Загрузки/Attachment.apk", include_bytes!("../../orbita-apk/tests/attach/Attachment.apk"))
            } else if action == "seed-android-intervals" {
                ("/home/user/Загрузки/Intervals.apk", include_bytes!("../../orbita-apk/tests/intervals/Intervals.apk"))
            } else if matches!(action.as_str(), "seed-android-measure" | "seed-android-blocks" | "seed-android-png-info") {
                let png = &include_bytes!("../../../assets/wallpapers/glacier-arc.png")[..];
                let file = "/home/user/Изображения/Glacier.png";
                assert!(fs.write_file(&mut image, file, png));
                assert_eq!(fs.read_file(&mut image, file).as_deref(), Some(png));
                if action == "seed-android-png-info" {
                    ("/home/user/Загрузки/PngInfo.apk", include_bytes!("../../orbita-apk/tests/pnginfo/PngInfo.apk"))
                } else if action == "seed-android-blocks" {
                    ("/home/user/Загрузки/Blocks.apk", include_bytes!("../../orbita-apk/tests/blocks/Blocks.apk"))
                } else {
                    ("/home/user/Загрузки/Measure.apk", include_bytes!("../../orbita-apk/tests/measure/Measure.apk"))
                }
            } else if action == "seed-android-tickets" {
                ("/home/user/Загрузки/Tickets.apk", include_bytes!("../../orbita-apk/tests/atomic/Tickets.apk"))
            } else if action == "seed-android-launchcount" {
                ("/home/user/Загрузки/LaunchCount.apk", include_bytes!("../../orbita-apk/tests/launchcount/LaunchCount.apk"))
            } else if action == "seed-android-sessionowner" {
                ("/home/user/Загрузки/SessionOwner.apk", include_bytes!("../../orbita-apk/tests/sessionowner/SessionOwner.apk"))
            } else if action == "seed-android-pocket" {
                ("/home/user/Загрузки/Pocket.apk", include_bytes!("../../orbita-apk/tests/pocket/Pocket.apk"))
            } else if action == "seed-android-selfapk" {
                ("/home/user/Загрузки/SelfApk.apk", include_bytes!("../../orbita-apk/tests/selfapk/SelfApk.apk"))
            } else if action == "seed-android-frame" {
                ("/home/user/Загрузки/Frame.apk", include_bytes!("../../orbita-apk/tests/frame/Frame.apk"))
            } else if action == "seed-android-shade" {
                ("/home/user/Загрузки/Shade.apk", include_bytes!("../../orbita-apk/tests/shade/Shade.apk"))
            } else if action == "seed-android-fragment" {
                ("/home/user/Загрузки/Fragment.apk", include_bytes!("../../orbita-apk/tests/fragment/Fragment.apk"))
            } else if action == "seed-android-args" {
                ("/home/user/Загрузки/Args.apk", include_bytes!("../../orbita-apk/tests/args/Args.apk"))
            } else if action == "seed-android-choice" {
                ("/home/user/Загрузки/Choice.apk", include_bytes!("../../orbita-apk/tests/choice/Choice.apk"))
            } else if action == "seed-android-caption" {
                ("/home/user/Загрузки/Caption.apk", include_bytes!("../../orbita-apk/tests/caption/Caption.apk"))
            } else if matches!(action.as_str(), "seed-android-opentext" | "seed-android-folio" | "seed-android-leaf" | "seed-android-byline") {
                let text = "Orbita — привет".as_bytes();
                let file = "/home/user/Документы/Note.txt";
                assert!(fs.write_file(&mut image, file, text));
                assert_eq!(fs.read_file(&mut image, file).as_deref(), Some(text));
                if action == "seed-android-byline" {
                    ("/home/user/Загрузки/Byline.apk", include_bytes!("../../orbita-apk/tests/byline/Byline.apk"))
                } else if action == "seed-android-leaf" {
                    ("/home/user/Загрузки/Leaf.apk", include_bytes!("../../orbita-apk/tests/leaf/Leaf.apk"))
                } else if action == "seed-android-folio" {
                    ("/home/user/Загрузки/Folio.apk", include_bytes!("../../orbita-apk/tests/folio/Folio.apk"))
                } else {
                    ("/home/user/Загрузки/OpenText.apk", include_bytes!("../../orbita-apk/tests/opentext/OpenText.apk"))
                }
            } else if action == "seed-android-apklist" {
                ("/home/user/Загрузки/AppList.apk", include_bytes!("../../orbita-apk/tests/apkpaths/list/AppList.apk"))
            } else if action == "seed-android-apkread" {
                ("/home/user/Загрузки/AppRead.apk", include_bytes!("../../orbita-apk/tests/apkpaths/read/AppRead.apk"))
            } else if action == "seed-android-apkpaths" {
                ("/home/user/Загрузки/ApkPaths.apk", include_bytes!("../../orbita-apk/tests/apkpaths/ApkPaths.apk"))
            } else if action == "seed-android-bootslots" {
                ("/home/user/Загрузки/BootSlots.apk", include_bytes!("../../orbita-apk/tests/bootslots/BootSlots.apk"))
            } else if action == "seed-android-toolbar" {
                ("/home/user/Загрузки/Toolbar.apk", include_bytes!("../../orbita-apk/tests/toolbar/Toolbar.apk"))
            } else if action == "seed-android-fields" {
                ("/home/user/Загрузки/Fields.apk", include_bytes!("../../orbita-apk/tests/fields/Fields.apk"))
            } else if action == "seed-android-palette" {
                ("/home/user/Загрузки/Palette.apk", include_bytes!("../../orbita-apk/tests/palette/Palette.apk"))
            } else if action == "seed-android-tune" {
                ("/home/user/Загрузки/Tune.apk", include_bytes!("../../orbita-apk/tests/tune/Tune.apk"))
            } else if action == "seed-android-notesize" {
                ("/home/user/Загрузки/Notesize.apk", include_bytes!("../../orbita-apk/tests/notesize/Notesize.apk"))
            } else if action == "seed-android-logbook" {
                ("/home/user/Загрузки/Logbook.apk", include_bytes!("../../orbita-apk/tests/logbook/Logbook.apk"))
            } else if action == "seed-android-origin" {
                ("/home/user/Загрузки/Origin.apk", include_bytes!("../../orbita-apk/tests/origin/Origin.apk"))
            } else if action == "seed-android-epoch" {
                ("/home/user/Загрузки/Epoch.apk", include_bytes!("../../orbita-apk/tests/epoch/Epoch.apk"))
            } else if action == "seed-android-meridian" {
                ("/home/user/Загрузки/Meridian.apk", include_bytes!("../../orbita-apk/tests/meridian/Meridian.apk"))
            } else if action == "seed-android-timepiece" {
                ("/home/user/Загрузки/Timepiece.apk", include_bytes!("../../orbita-apk/tests/timepiece/Timepiece.apk"))
            } else if action == "seed-android-margin" {
                ("/home/user/Загрузки/Margin.apk", include_bytes!("../../orbita-apk/tests/margin/Margin.apk"))
            } else if action == "seed-android-voyage" {
                ("/home/user/Загрузки/Voyage.apk", include_bytes!("../../orbita-apk/tests/voyage/Voyage.apk"))
            } else if action == "seed-android-panels" {
                ("/home/user/Загрузки/Panels.apk", include_bytes!("../../orbita-apk/tests/panels/Panels.apk"))
            } else if action == "seed-android-defaults" {
                ("/home/user/Загрузки/Defaults.apk", include_bytes!("../../orbita-apk/tests/defaults/Defaults.apk"))
            } else if action == "seed-android-members" {
                ("/home/user/Загрузки/Members.apk", include_bytes!("../../orbita-apk/tests/members/Members.apk"))
            } else if action == "seed-android-readingmode" {
                ("/home/user/Загрузки/ReadingMode.apk", include_bytes!("../../orbita-apk/tests/readingmode/ReadingMode.apk"))
            } else if action == "seed-android-sharedqueue" {
                ("/home/user/Загрузки/SharedQueue.apk", include_bytes!("../../orbita-apk/tests/sharedqueue/SharedQueue.apk"))
            } else if action == "seed-android-mainqueue" {
                ("/home/user/Загрузки/MainQueue.apk", include_bytes!("../../orbita-apk/tests/mainqueue/MainQueue.apk"))
            } else if action == "seed-android-notebook" {
                ("/home/user/Загрузки/Notebook.apk", include_bytes!("../../orbita-apk/tests/notebook/Notebook.apk"))
            } else if action == "seed-android-classlinks" {
                ("/home/user/Загрузки/ClassLinks.apk", include_bytes!("../../orbita-apk/tests/classlinks/ClassLinks.apk"))
            } else if action == "seed-android-classpath" {
                ("/home/user/Загрузки/ClassPath.apk", include_bytes!("../../orbita-apk/tests/classpath/ClassPath.apk"))
            } else if action == "seed-android-typenames" {
                ("/home/user/Загрузки/TypeNames.apk", include_bytes!("../../orbita-apk/tests/typenames/TypeNames.apk"))
            } else if action == "seed-android-launchbase" {
                ("/home/user/Загрузки/LaunchBase.apk", include_bytes!("../../orbita-apk/tests/launchbase/LaunchBase.apk"))
            } else if action == "seed-inherited-base" {
                ("/home/user/Загрузки/StepsBase.apk", include_bytes!("../../orbita-apk/tests/stepsbase/StepsBase.apk"))
            } else if action == "seed-inherited-application" {
                ("/home/user/Загрузки/StepsApp.apk", include_bytes!("../../orbita-apk/tests/stepsapp/StepsApp.apk"))
            } else if action == "seed-inherited-multidex" {
                ("/home/user/Загрузки/StepsMulti.apk", include_bytes!("../../orbita-apk/tests/inherited/StepsMulti.apk"))
            } else if action == "seed-inherited" {
                ("/home/user/Загрузки/Steps.apk", include_bytes!("../../orbita-apk/tests/inherited/Steps.apk"))
            } else if action == "seed-fetch" {
                ("/home/user/Загрузки/Fetch.apk", include_bytes!("../../orbita-apk/tests/fetch/Fetch.apk"))
            } else if action.starts_with("seed-words") {
                let path = if action.ends_with("-desktop") {"/home/user/words.apk"} else {"/home/user/Загрузки/Words.apk"};
                (path, include_bytes!("../../orbita-apk/tests/words/Words.apk"))
            } else if action.starts_with("seed-calculator") {
                let path = if action.ends_with("-desktop") {"/home/user/integer.apk"} else {"/home/user/Загрузки/Integer.apk"};
                (path, include_bytes!("../../orbita-apk/tests/calculator/Integer.apk"))
            } else {
                let path = if action.ends_with("-desktop") {"/home/user/counter.apk"} else {"/home/user/Загрузки/Counter.apk"};
                (path, include_bytes!("../../orbita-apk/tests/counter/Counter.apk"))
            };
            assert!(fs.write_file(&mut image, source, apk));
            assert_eq!(fs.read_file(&mut image, source).as_deref(), Some(apk));
            if action == "seed-android-courier" {
                let target = "/home/user/Загрузки/Sample.apk";
                let candidate = &include_bytes!("../../orbita-apk/tests/counter/Counter.apk")[..];
                assert!(fs.write_file(&mut image, target, candidate));
                assert_eq!(fs.read_file(&mut image, target).as_deref(), Some(candidate));
            }
            image.0.sync_all().unwrap();
        }
        "seed-apk-media" | "seed-media" | "seed-audio" | "seed-large-media" | "seed-modern-video" => {
            let mut image = Image(OpenOptions::new().read(true).write(true).create_new(true).open(path).unwrap());
            image.0.set_len(u64::from(SECTORS) * SECTOR as u64).unwrap();
            OrbitaDiskFs::format(&mut image, SECTORS).unwrap();
            let mut fs = OrbitaDiskFs::mount(&mut image).unwrap();
            let caption = "1\n00:00:00,000 --> 00:00:01,000\nСвет над водой\n\n2\n00:00:01,000 --> 00:00:03,900\nЦвет и движение\n";
            let tagged;
            let extended;
            let files: &[(&str, &[u8])] = if action == "seed-large-media" {
                extended = large_media::avi();
                &[("large.avi", &extended)]
            } else if action == "seed-apk-media" {
                &[
                    ("Изображения/Glacier.png", include_bytes!("../../../assets/wallpapers/glacier-arc.png")),
                    ("Видео/Spiral.avi", include_bytes!("../../orbita-ui/src/apps/video/spiral.avi")),
                ]
            } else if action == "seed-modern-video" {
                &[
                    ("ava.mp4", include_bytes!("../../orbita-ui/src/apps/video/fixtures/chart-av1.mp4")),
                    ("vpa.mp4", include_bytes!("../../orbita-ui/src/apps/video/fixtures/chart-vp9.mp4")),
                    ("avo.webm", include_bytes!("../../orbita-ui/src/apps/video/fixtures/chart-av1.webm")),
                    ("vpo.webm", include_bytes!("../../orbita-ui/src/apps/video/fixtures/chart-vp9.webm")),
                ]
            } else if action == "seed-audio" {
                tagged = recording::chart();
                &[
                    ("chart.mp3", &tagged),
                    ("spiral.flac", include_bytes!("../../orbita-ui/src/apps/video/fixtures/spiral.flac")),
                    ("chart.opus", include_bytes!("../../orbita-ui/src/apps/video/fixtures/chart.opus")),
                    ("chart.weba", include_bytes!("../../orbita-ui/src/apps/video/fixtures/chart.weba")),
                    ("chart.aac", include_bytes!("../../orbita-ui/src/apps/video/fixtures/chart.aac")),
                    ("chart.m4a", include_bytes!("../../orbita-ui/src/apps/video/fixtures/chart.m4a")),
                    ("spiral.wav", include_bytes!("../../orbita-ui/src/apps/video/fixtures/spiral.wav")),
                ]
            } else { &[
                ("light.avi", &include_bytes!("../../orbita-ui/src/apps/video/spiral.avi")[..]),
                ("light.srt", caption.as_bytes()),
                ("light.ru.vtt", "WEBVTT\n\n00:00.000 --> 00:01.000\nСвет над водой\n\n00:01.000 --> 00:03.900\nЦвет и движение\n".as_bytes()),
                ("light.en.vtt", b"WEBVTT\n\n00:00.000 --> 00:01.000\nLight on water\n\n00:01.000 --> 00:03.900\nColour &amp; motion\n"),
                ("chart.mp4", &include_bytes!("../../orbita-ui/src/apps/video/fixtures/chart.mp4")[..]),
                ("album/zz.mov", &include_bytes!("../../orbita-ui/src/apps/video/fixtures/spiral.mov")[..]),
                ("album/alpine.png", &include_bytes!("../../../assets/wallpapers/alpine.png")[..]),
                ("album/tide.jpg", &include_bytes!("../../../assets/wallpapers/tide-day.jpg")[..]),
            ] };
            for &(name, data) in files {
                let file = format!("/home/user/{name}");
                assert!(fs.write_file(&mut image, &file, data));
                assert_eq!(fs.read_file(&mut image, &file).as_deref(), Some(data));
            }
            image.0.sync_all().unwrap();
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
                ("hit.txt", &b"fromsec"[..]), ("draft.txt", &b"pending"[..]),
                ("clip-run.txt", &b"payload"[..]), ("tab.txt", &b"zxorbita-workflow\r\n"[..])] {
                let got = fs.read_file(&mut image, &format!("{DIR}/{name}"))
                    .unwrap_or_else(|| panic!("missing terminal input proof {name}"));
                assert_eq!(got, expected, "wrong contents in {name}");
            }
            println!("Verified output search, session drafts, terminal/editor clipboard, keypad Enter and Tab in {DIR}");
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
            let png = fs.read_file_checked(&mut image, FIRST, 6 * 1024 * 1024).unwrap();
            assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
            assert!(fs.read_file(&mut image, SECOND).is_none(), "extra save");
            std::io::stdout().lock().write_all(&png).unwrap();
        }
        "verify-replacement" => {
            let mut image = Image(File::open(path).unwrap());
            let fs = OrbitaDiskFs::mount(&mut image).unwrap();
            assert_eq!(
                fs.read_file(&mut image, &format!("{DIR}/a.txt")).as_deref(),
                Some(&b"zxorbita-notes\r\n"[..]),
                "the editor did not replace the selected match and preserve CRLF",
            );
            println!("Verified editor replacement in {DIR}/a.txt");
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
