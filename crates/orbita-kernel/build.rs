use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("uefi") {
        println!("cargo:rustc-link-arg=/export:orbita_vm_boot_v1");
    }
    println!("cargo:rerun-if-env-changed=ORBITA_LIVE_PACKAGES");
    if env::var_os("CARGO_FEATURE_LIVE_USB").is_none() {
        return;
    }
    let source = env::var_os("ORBITA_LIVE_PACKAGES")
        .map(PathBuf::from)
        .expect("live-usb needs ORBITA_LIVE_PACKAGES pointing to the pack-all FAT image");
    let source = source.canonicalize().expect("resolve ORBITA_LIVE_PACKAGES");
    let metadata = fs::metadata(&source).expect("inspect live package image");
    assert!(
        metadata.is_file()
            && (512..=16 * 1024 * 1024).contains(&metadata.len())
            && metadata.len() % 512 == 0,
        "live package image must be a regular, sector-aligned FAT file of 512 B–16 MiB"
    );
    if let Some(s) = source.to_str().filter(|s| !s.contains(['\r', '\n'])) {
        println!("cargo:rerun-if-changed={s}");
    } else {
        panic!("live package path must be UTF-8 without line breaks");
    }
    let bytes = fs::read(source).expect("read live package image");
    assert_eq!(bytes.get(510..512), Some(&[0x55, 0xaa][..]), "bad FAT signature");
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    fs::write(output.join("live-packages.img"), bytes).expect("stage immutable embedded packages");
}
