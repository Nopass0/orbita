#[cfg(any(feature = "test-source-embedded", feature = "desktop-source-window"))]
#[path = "build/source_reader.rs"]
mod source_reader;
#[cfg(feature = "desktop-source-window")]
#[path = "build/source_system.rs"]
mod source_system;
#[cfg(any(feature = "desktop-tcp-pages", feature = "desktop-usb-tools", feature = "desktop-usb-crashpad", feature = "desktop-usb-origin"))]
#[path = "build/source_tool.rs"]
mod source_tool;

use std::env;
use std::fs;
use std::path::PathBuf;

/// Rasterize just the boot mark. The desktop prepares its selected wallpaper
/// from the current skin at the actual display size, on a worker if available.
fn bake_startup(out: &std::path::Path) {
    use orbita_ui::{gfx::{Painter, soft::rasterize_range}, shell::logo, tokens::DARK};
    let tile=logo::TILE as u32;
    let mut painter=Painter::new();
    painter.begin_frame(tile,tile,1.,logo::GROUND);
    let center=painter.screen.center();
    logo::draw(&mut painter,center,logo::SIZE,&DARK,logo::START,0.);
    painter.end_frame();
    let mut pixels=vec![logo::GROUND.to_bgra_u32();(tile*tile) as usize];
    let frame=painter.frame();
    rasterize_range(frame,&painter.fonts.atlas,0,frame.instances.len(),&mut pixels,tile,tile);
    let bytes:Vec<u8>=pixels.into_iter().flat_map(u32::to_le_bytes).collect();
    fs::write(out.join("boot-logo"),bytes).expect("write boot mark");
}

/// Compile the SDK shader on the build host. The guest exposes neither a
/// shader compiler nor an entry point for untrusted SPIR-V submissions.
fn compile_compositor(out: &std::path::Path, path: &str, name: &str) {
    use naga::{back::spv, front::wgsl, valid};
    println!("cargo:rerun-if-changed={path}");
    let source = fs::read_to_string(path).expect("load composition shader");
    let module = wgsl::parse_str(&source).expect("parse composition shader");
    let info = valid::Validator::new(valid::ValidationFlags::all(), valid::Capabilities::IMMEDIATES)
        .validate(&module)
        .expect("validate composition shader");
    let mut options = spv::Options {
        lang_version: (1, 3),
        fake_missing_bindings: false,
        flags: spv::WriterFlags::empty(),
        ..Default::default()
    };
    for binding in 0..4 {
        options.binding_map.insert(
            naga::ResourceBinding { group: 0, binding },
            spv::BindingInfo {
                descriptor_set: 0,
                binding,
                binding_array_size: None,
            },
        );
    }
    let entry = spv::PipelineOptions {
        shader_stage: naga::ShaderStage::Compute,
        entry_point: "compose".into(),
    };
    let words = spv::write_vec(&module, &info, &options, Some(&entry)).expect("compile compositor");
    let bytes: Vec<u8> = words.into_iter().flat_map(u32::to_le_bytes).collect();
    fs::write(out.join(name), bytes).expect("write composition shader");
}

#[path = "build/package_guard.rs"]
mod package_guard;

// FAT file data begins on a sector boundary. Only complete v5 envelopes
// supply hints; boundaries are never used as evidence of executability.
// Splitting before each member record aligns identical modules despite
// different executable sizes, library order and FAT cluster padding.
fn command_boundaries(bytes: &[u8]) -> Vec<usize> {
    use orbita_abi::image::command::{Directory, MAGIC};
    let mut hints = Vec::new();
    let mut past = 0;
    for (i, sector) in bytes.chunks_exact(512).enumerate() {
        let start = i * 512;
        if start < past || !sector.starts_with(&MAGIC) {
            continue;
        }
        let size = u32::from_le_bytes(sector[8..12].try_into().unwrap()) as usize;
        let Some(end) = start.checked_add(size).filter(|n| *n <= bytes.len()) else { continue };
        let Ok(dir) = Directory::read(&bytes[start..end]) else { continue };
        past = end;
        hints.push(start + dir.program.bytes.end);
        hints.push(start + dir.linker.bytes.end);
        hints.extend(dir.libraries().map(|member| start + member.bytes.end));
        if hints.len() > 8000 {
            // Fixed blocks remain available for arbitrary local packages.
            return Vec::new();
        }
    }
    hints.retain(|n| *n < bytes.len());
    hints
}

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("uefi")
        && env::var_os("CARGO_FEATURE_LIVE_USB").is_none()
        && env::var_os("CARGO_FEATURE_INSTALLED").is_none()
    {
        println!("cargo:rustc-link-arg=/export:orbita_vm_boot_v1");
    }
    // Keep the PE and CodeView directory timestamps independent of host time.
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("uefi") {
        println!("cargo:rustc-link-arg=/timestamp:0");
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    #[cfg(any(feature = "test-source-embedded", feature = "desktop-source-window"))]
    source_reader::stage(&out);
    #[cfg(feature = "desktop-source-window")]
    source_system::stage(&out);
    #[cfg(any(feature = "desktop-tcp-pages", feature = "desktop-usb-tools", feature = "desktop-usb-crashpad", feature = "desktop-usb-origin"))]
    source_tool::stage(&out);
    compile_compositor(&out, "../orbita-sdk/src/compose.wgsl", "compose.spv");
    compile_compositor(&out, "../orbita-virgl/src/renderer/desktop.wgsl", "desktop.spv");
    bake_startup(&out);
    println!("cargo:rerun-if-env-changed=ORBITA_LIVE_PACKAGES");
    if env::var_os("CARGO_FEATURE_LIVE_USB").is_none()
        && env::var_os("CARGO_FEATURE_INSTALLED").is_none()
    {
        return;
    }
    let source = env::var_os("ORBITA_LIVE_PACKAGES")
        .map(PathBuf::from)
        .expect("live-usb or installed needs ORBITA_LIVE_PACKAGES pointing to the pack-all FAT image");
    let source = source.canonicalize().expect("resolve ORBITA_LIVE_PACKAGES");
    let metadata = fs::metadata(&source).expect("inspect live package image");
    assert!(
        metadata.is_file()
            && (512..=orbita_zip::volume::MAX_BYTES as u64).contains(&metadata.len())
            && metadata.len() % 512 == 0,
        "live package image must be a regular, sector-aligned FAT file of 512 B–128 MiB"
    );
    if let Some(s) = source.to_str().filter(|s| !s.contains(['\r', '\n'])) {
        println!("cargo:rerun-if-changed={s}");
    } else {
        panic!("live package path must be UTF-8 without line breaks");
    }
    let bytes = fs::read(source).expect("read live package image");
    assert_eq!(bytes.get(510..512), Some(&[0x55, 0xaa][..]), "bad FAT signature");
    package_guard::check(&bytes).expect("check the original Live application volume");
    let compress = bytes.len() > 16 << 20;
    // The guest must never guess the format of a corrupt block index by
    // trying to mount its contents as a plain FAT volume.
    println!("cargo:rustc-env=ORBITA_EMBEDDED_COMPRESSED={}", u8::from(compress));
    let bytes = if compress {
        let hints = command_boundaries(&bytes);
        let encoded = orbita_zip::volume::pack_shared(&bytes, &hints)
            .expect("encode immutable delivery");
        // Verify exactly the path the guest will take, including tail blocks.
        let mut disk = orbita_zip::volume::Volume::open(&encoded).expect("validate delivery index");
        for (i, sector) in bytes.chunks_exact(512).enumerate() {
            assert_eq!(disk.sector(i as u32).expect("verify live sector"), sector);
        }
        encoded
    } else {
        bytes
    };
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    fs::write(output.join("live-packages.img"), bytes).expect("stage immutable embedded packages");
}
