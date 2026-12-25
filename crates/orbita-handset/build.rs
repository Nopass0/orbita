use std::env;
use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=link.ld");
    if env::var("TARGET").as_deref() == Ok("aarch64-unknown-none") {
        let base = env::var_os("CARGO_MANIFEST_DIR").unwrap();
        println!(
            "cargo:rustc-link-arg-bin=orbita-handset=-T{}",
            Path::new(&base).join("link.ld").display()
        );
    }
}
