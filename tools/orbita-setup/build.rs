//! Embed fingerprints, never a second copy of the kernel.
use sha2::{Digest, Sha256};
use std::{env, fs, path::PathBuf};

#[path = "build/design.rs"]
mod design;

fn main() {
    if env::var_os("CARGO_FEATURE_WIZARD").is_some() {
        design::compile();
    }
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("uefi") {
        return;
    }
    assert!(
        env::var_os("CARGO_FEATURE_WIZARD").is_some(),
        "UEFI setup needs --features wizard"
    );
    println!("cargo:rustc-link-arg=/timestamp:0");
    let mut manifest = b"OrbitaSetup-v1\0\0".to_vec();
    for (variable, marker, other) in [
        (
            "ORBITA_SETUP_DEMO",
            "USB profile disabled; RAM-only session",
            "Orbita OS: installed SATA boot controller=",
        ),
        (
            "ORBITA_SETUP_SYSTEM",
            "Orbita OS: installed SATA boot controller=",
            "Orbita OS: live USB (",
        ),
    ] {
        println!("cargo:rerun-if-env-changed={variable}");
        let source =
            PathBuf::from(env::var_os(variable).unwrap_or_else(|| panic!("missing {variable}")));
        let source = fs::canonicalize(source).expect("setup input");
        let path = source
            .to_str()
            .filter(|s| !s.contains(['\r', '\n']))
            .expect("input path");
        println!("cargo:rerun-if-changed={path}");
        let meta = fs::metadata(&source).expect("input metadata");
        assert!(
            meta.is_file() && (256..=64 * 1024 * 1024).contains(&meta.len()),
            "invalid size for {variable}"
        );
        let bytes = fs::read(source).expect("read input");
        let has = |text: &str| bytes.windows(text.len()).any(|w| w == text.as_bytes());
        assert!(
            bytes.starts_with(b"MZ") && has(marker) && !has(other),
            "wrong EFI profile for {variable}"
        );
        manifest.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        manifest.extend_from_slice(&Sha256::digest(&bytes));
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    fs::write(out.join("manifest.bin"), manifest).expect("write manifest");
}
