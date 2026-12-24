use std::env;
use std::fs;
use std::path::PathBuf;

/// Bake only the boot mark. The desktop streams its own selected image.
fn bake_startup(out: &std::path::Path) {
    use orbita_ui::{gfx::{Painter, soft::rasterize_range}, shell::logo, tokens::DARK};
    let (w, h) = (240, 240);
    let mut painter = Painter::new();
    painter.begin_frame(w, h, 1.0, DARK.surface_base);
    let center = painter.screen.center();
    logo::draw(&mut painter, center, 128.0, &DARK, -0.45, 1.0);
    painter.end_frame();
    let mut pixels = vec![0; (w * h) as usize];
    let frame = painter.frame();
    rasterize_range(frame, &painter.fonts.atlas, 0, frame.instances.len(), &mut pixels, w, h);
    let bytes: Vec<u8> = pixels.into_iter().flat_map(u32::to_le_bytes).collect();
    fs::write(out.join("boot-logo"), bytes).expect("write boot logo");
}

fn main() {
    bake_startup(&PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR")));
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
