use std::env;
use std::fs;
use std::path::PathBuf;

/// Bake the two static startup surfaces with the same painter used by the guest.
fn bake_startup(out: &std::path::Path) {
    use orbita_ui::{gfx::{Painter, soft::rasterize_range}, shell::{logo, wallpaper}, tokens::DARK};
    let tile = logo::TILE as u32;
    for (name, w, h) in [("wallpaper", 1920, 1080), ("boot-logo", tile, tile)] {
        let mut painter = Painter::new();
        let background = if name == "wallpaper" { DARK.surface_base } else { logo::GROUND };
        painter.begin_frame(w, h, 1.0, background);
        let screen = painter.screen;
        if name == "wallpaper" {
            wallpaper::draw(&mut painter, &DARK, wallpaper::Wallpaper::WallA, screen, true);
        } else {
            logo::draw(&mut painter, screen.center(), logo::SIZE, &DARK, logo::START, 0.);
        }
        painter.end_frame();
        let mut pixels = vec![background.to_bgra_u32(); (w * h) as usize];
        let frame = painter.frame();
        rasterize_range(frame, &painter.fonts.atlas, 0, frame.instances.len(), &mut pixels, w, h);
        let bytes: Vec<u8> = pixels.into_iter().flat_map(u32::to_le_bytes).collect();
        let data = if name == "wallpaper" { miniz_oxide::deflate::compress_to_vec(&bytes, 4) } else { bytes };
        fs::write(out.join(name), data).expect("write baked startup graphics");
    }

    // Recreate the exact bytes of the former sample for migration only.
    // New installs use the original PNG, without cropping or recompression.
    use orbita_ui::{gfx::bitmap::BitmapWallpaper, screenshot::SoftwareFrame};
    let original = BitmapWallpaper::decode_png(wallpaper::Wallpaper::Alpine.png().unwrap())
        .expect("decode bundled Alpine wallpaper");
    let mut pixels = vec![0; 640 * 400];
    let bounds = [0, 0, 640, 400];
    assert!(original.blit_rounded_preview(&mut pixels, (640, 400, 640), bounds, bounds, 0));
    let photo = SoftwareFrame::new(&pixels, 640, 400, 640).unwrap()
        .capture((0., 0.), (640., 400.), 1.).unwrap().encode_png().unwrap();
    assert_eq!(BitmapWallpaper::decode_png(&photo).unwrap().dimensions(), (640, 400));
    fs::write(out.join("legacy-alpine.png"), photo).expect("write legacy sample");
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
