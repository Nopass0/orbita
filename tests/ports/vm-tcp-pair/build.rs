fn main() {
    println!("cargo:rustc-check-cfg=cfg(orbita_guest)");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("orbita") {
        println!("cargo:rustc-cfg=orbita_guest");
    }
}
