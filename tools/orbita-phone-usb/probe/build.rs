use std::{env, path::PathBuf};

fn main() {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    assert_eq!(
        env::var("TARGET").as_deref(),
        Ok("aarch64-unknown-none-softfloat")
    );
    println!("cargo:rerun-if-changed=probe.ld");
    println!("cargo:rustc-link-arg=-T{}", root.join("probe.ld").display());
    println!("cargo:rustc-link-arg=--oformat=binary");
}
