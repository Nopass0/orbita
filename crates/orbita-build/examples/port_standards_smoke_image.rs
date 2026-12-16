//! Assemble a disposable four-package delivery image from verified passive fixtures.

use orbita_fs::fat_writer::{PkgFile, build_pkg_image};
use std::{env, fs, io::Write, path::Path};

fn main() {
    let args: Vec<_> = env::args_os().collect();
    assert_eq!(args.len(), 3, "usage: port_standards_smoke_image INPUT_DIR NEW_IMG");
    let source = Path::new(&args[1]);
    let names = ["dialect-c11", "dialect-c23", "dialect-cpp17", "dialect-cpp23"];
    let copies: Vec<_> = names
        .iter()
        .map(|name| {
            let file = format!("{name}.orbpkg");
            let mut bytes = fs::read(source.join(&file)).unwrap();
            assert!(bytes.starts_with(b"ORBEXEC\0"));
            let len = u32::from_le_bytes(bytes[16..20].try_into().unwrap()) as usize;
            let elf_len = u32::from_le_bytes(bytes[20..24].try_into().unwrap()) as usize;
            assert_eq!(bytes.len(), 24 + len + elf_len);
            assert!(bytes[24 + len..].starts_with(b"\x7fELF\x02\x01"));
            let manifest = std::str::from_utf8(&bytes[24..24 + len]).unwrap();
            assert!(manifest.lines().any(|line| line == format!("name={name}")));
            let matches: Vec<_> = manifest.match_indices("auto=0\n").map(|(offset, _)| offset).collect();
            assert_eq!(matches.len(), 1);
            bytes[24 + matches[0] + "auto=".len()] = b'1';
            (file, bytes)
        })
        .collect();
    let files: Vec<_> = copies
        .iter()
        .map(|(name, bytes)| PkgFile { name, data: bytes })
        .collect();
    let image = build_pkg_image(&files);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&args[2])
        .unwrap()
        .write_all(&image)
        .unwrap();
}
