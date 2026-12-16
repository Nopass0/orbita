//! Wraps only the locally built standard-library proof fixture.

use orbita_fs::fat_writer::{PkgFile, build_pkg_image};
use std::{env, fs, io::Write};

fn main() {
    let mut args = env::args_os().skip(1);
    let elf_path = args.next().expect("input fixture ELF");
    let output_path = args.next().expect("new delivery image path");
    let ring3 = match args.next() {
        None => false,
        Some(flag) if flag == "--ring3" => true,
        _ => panic!("expected optional --ring3"),
    };
    assert!(args.next().is_none(), "unexpected trailing argument");
    let image_len = fs::metadata(&elf_path)
        .expect("read fixture metadata")
        .len();
    assert!(
        (64..=1024 * 1024).contains(&image_len),
        "invalid fixture size"
    );
    let elf = fs::read(elf_path).expect("read bounded fixture ELF");
    assert!(elf.starts_with(b"\x7fELF\x02\x01"), "expected ELF64 LE");
    let manifest = if ring3 {
        &b"name=std-probe\nentry=_start\nbase=0x10000000\nversion=0.1.0\nauto=1\nrequires=ring3\n"[..]
    } else {
        &b"name=std-probe\nentry=_start\nbase=0x10000000\nversion=0.1.0\nauto=1\n"[..]
    };
    let mut bundle = b"ORBEXEC\0\x01\x00\x00\x00\x01\x00\x00\x00".to_vec();
    bundle.extend_from_slice(&(manifest.len() as u32).to_le_bytes());
    bundle.extend_from_slice(&(elf.len() as u32).to_le_bytes());
    bundle.extend_from_slice(manifest);
    bundle.extend_from_slice(&elf);
    let image = build_pkg_image(&[PkgFile {
        name: "std-probe.orbpkg",
        data: &bundle,
    }]);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output_path)
        .expect("create fresh image")
        .write_all(&image)
        .expect("write image");
}
