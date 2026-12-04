//! Host-side application build & packaging tool for Orbita OS.
//!
//! Subcommands:
//! - `orbita-build new <name>`     — scaffold a new application under `apps/<name>`
//! - `orbita-build pack <dir>`     — build one app for `x86_64-unknown-none`
//!                                    and emit `<name>.orbpkg` (ORBEXEC
//!                                    container wrapping the ELF) into
//!                                    `target/orbita-pkg/`
//!   `--image <file>` also writes a FAT delivery image containing only that package
//! - `orbita-build pack-all`       — pack every app under `apps/`
//!
//! The `.orbpkg` files are staged into the ESP (`target/orbita-esp/pkg/`)
//! by the `dm` build; inside the OS `pkg install <name>` copies them to
//! `/apps` and `run <name>` executes them natively.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Fixed load base for v1 applications (identity-mapped ring-0 images).
const APP_BASE: u64 = 0x1000_0000;
/// ORBEXEC container constants (must match `orbita-process`).
const ORBEXEC_MAGIC: [u8; 8] = *b"ORBEXEC\0";
const ORBEXEC_API_VERSION: u32 = 1;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("new") => cmd_new(args.get(1).map(String::as_str)),
        Some("pack") => cmd_pack(&args[1..]),
        Some("pack-all") => cmd_pack_all(),
        _ => {
            eprintln!("usage: orbita-build <new <name> | pack <dir> [--image <file>] | pack-all>");
            std::process::exit(2);
        }
    }
}

fn workspace_root() -> PathBuf {
    // This binary lives in <root>/target/... — walk up to Cargo.toml with [workspace].
    let mut dir = std::env::current_exe().expect("current exe");
    while dir.pop() {
        if dir.join("Cargo.toml").exists() {
            let text = fs::read_to_string(dir.join("Cargo.toml")).unwrap_or_default();
            if text.contains("[workspace]") {
                return dir;
            }
        }
    }
    panic!("workspace root not found");
}

fn cmd_new(name: Option<&str>) {
    let Some(name) = name else {
        eprintln!("new: missing app name");
        std::process::exit(2);
    };
    let root = workspace_root();
    let dir = root.join("apps").join(name);
    if dir.exists() {
        eprintln!("new: {dir:?} already exists");
        std::process::exit(1);
    }
    let depth = dir.strip_prefix(&root).unwrap().components().count();
    let sdk_path = "../".repeat(depth.saturating_sub(1)) + "crates/orbita-sdk";
    fs::create_dir_all(dir.join("src")).expect("create src");
    fs::write(
        dir.join("Cargo.toml"),
        format!(
            r#"[package]
name = "{name}"
version = "0.1.0"
edition = "2024"

[workspace]

[dependencies]
orbita-sdk = {{ path = "{sdk_path}" }}

[profile.release]
panic = "abort"
opt-level = "s"
lto = true
"#
        ),
    )
    .expect("write Cargo.toml");
    fs::write(
        dir.join("src").join("main.rs"),
        r#"#![no_std]
#![no_main]

use orbita_sdk::println;

orbita_sdk::entry! {
    fn main() -> i32 {
        println!("hello from {name}");
        0
    }
}
"#
        .replace("{name}", name),
    )
    .expect("write main.rs");
    println!("created {} (build it with: dm alias pkgbuild)", dir.display());
}

fn linker_script() -> String {
    format!(
        "ENTRY(orb_main)\n\
         SECTIONS {{\n\
         \x20 . = 0x{APP_BASE:x};\n\
         \x20 .text : {{ *(.text .text.*) }}\n\
         \x20 .rodata : {{ *(.rodata .rodata.*) }}\n\
         \x20 .data : {{ *(.data .data.*) }}\n\
         \x20 .bss : {{ *(.bss .bss.*) *(COMMON) }}\n\
         \x20 /DISCARD/ : {{ *(.eh_frame*) *(.note*) *(.comment*) }}\n\
         }}\n"
    )
}

fn build_app(dir: &Path) -> PathBuf {
    let root = workspace_root();
    let script = root.join("target").join("orbita-build").join("app.ld");
    fs::create_dir_all(script.parent().unwrap()).expect("mkdir target/orbita-build");
    fs::write(&script, linker_script()).expect("write linker script");

    let name = app_name(dir);
    let mut cargo = Command::new("cargo");
    cargo
        .args([
            "rustc",
            "--release",
            "--target",
            "x86_64-unknown-none",
            "--manifest-path",
        ])
        .arg(dir.join("Cargo.toml"))
        .arg("--bin")
        .arg(&name);
    // Keep established app builds reproducible and still bootstrap a new
    // scaffold whose lock file has not been generated yet.
    if dir.join("Cargo.lock").is_file() {
        cargo.arg("--locked");
    }
    let status = cargo
        .arg("--")
        .args([
            "-C",
            "linker=rust-lld",
            "-C",
            "relocation-model=static",
            // Pin the entry symbol explicitly: rustc's default entry
            // selection for no_main binaries points at image start, which
            // is not necessarily orb_main.
            "-C",
            "link-arg=-eorb_main",
            "-C",
            "link-arg=-T",
        ])
        .arg(format!("-Clink-arg={}", script.display()))
        .status()
        .expect("run cargo");
    if !status.success() {
        std::process::exit(1);
    }
    dir.join("target")
        .join("x86_64-unknown-none")
        .join("release")
        .join(&name)
}

fn app_name(dir: &Path) -> String {
    let text = fs::read_to_string(dir.join("Cargo.toml")).expect("read app Cargo.toml");
    text.lines()
        .find_map(|line| line.strip_prefix("name = "))
        .map(|name| name.trim().trim_matches('"').to_string())
        .unwrap_or_else(|| "app".into())
}

/// Whether the app Cargo.toml marks `[package.metadata.orbita] auto = true`
/// (auto-install and run at boot — used by demo bundles).
fn wants_auto_run(dir: &Path) -> bool {
    let text = fs::read_to_string(dir.join("Cargo.toml")).unwrap_or_default();
    text.contains("[package.metadata.orbita]") && text.lines().any(|line| line.trim() == "auto = true")
}

/// Serialize an ORBEXEC container (see `orbita-process/src/format.rs`).
fn build_orbexec(name: &str, auto: bool, elf: &[u8]) -> Vec<u8> {
    let manifest = format!(
        "name={name}\nentry=orb_main\nbase=0x{APP_BASE:x}\nversion=0.1.0\nauto={}\n",
        if auto { "1" } else { "0" }
    );
    let mut out = Vec::with_capacity(24 + manifest.len() + elf.len());
    out.extend_from_slice(&ORBEXEC_MAGIC);
    out.extend_from_slice(&1u16.to_le_bytes()); // container version
    out.extend_from_slice(&0u16.to_le_bytes()); // flags
    out.extend_from_slice(&ORBEXEC_API_VERSION.to_le_bytes());
    out.extend_from_slice(&(manifest.len() as u32).to_le_bytes());
    out.extend_from_slice(&(elf.len() as u32).to_le_bytes());
    out.extend_from_slice(manifest.as_bytes());
    out.extend_from_slice(elf);
    out
}

/// Pack one app, collecting the bundle bytes for the delivery image.
fn pack_one_into(dir: &Path, collected: &mut Vec<(String, Vec<u8>)>) {
    let name = app_name(dir);
    let elf_path = build_app(dir);
    let elf = fs::read(&elf_path).unwrap_or_else(|err| {
        eprintln!("pack: cannot read {elf_path:?}: {err}");
        std::process::exit(1);
    });
    if elf.len() < 64 || elf[..4] != [0x7F, b'E', b'L', b'F'] {
        eprintln!("pack: {elf_path:?} is not an ELF image");
        std::process::exit(1);
    }
    let auto = wants_auto_run(dir);
    let bundle = build_orbexec(&name, auto, &elf);
    let root = workspace_root();
    let out_dir = root.join("target").join("orbita-pkg");
    fs::create_dir_all(&out_dir).expect("mkdir target/orbita-pkg");
    fs::write(out_dir.join(format!("{name}.orbpkg")), &bundle).expect("write orbpkg");
    println!("packed {} (elf {} bytes, bundle {} bytes)", name, elf.len(), bundle.len());
    collected.push((format!("{name}.orbpkg"), bundle));
}

fn cmd_pack(args: &[String]) {
    let (dir, image) = match args {
        [dir] => (dir, None),
        [dir, option, image] if option == "--image" => (dir, Some(image)),
        _ => {
            eprintln!("usage: orbita-build pack <dir> [--image <file>]");
            std::process::exit(2);
        }
    };
    let mut bundles = Vec::new();
    pack_one_into(Path::new(dir), &mut bundles);
    if let Some(path) = image {
        write_delivery_image(&bundles, Path::new(path));
    }
}

fn cmd_pack_all() {
    let root = workspace_root();
    let apps = root.join("apps");
    // Accept both apps/<name>/Cargo.toml and apps/<category>/<name>/Cargo.toml.
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = fs::read_dir(&apps) {
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            if dir.join("Cargo.toml").exists() {
                candidates.push(dir);
            } else if let Ok(nested) = fs::read_dir(&dir) {
                for inner in nested.flatten() {
                    if inner.path().join("Cargo.toml").exists() {
                        candidates.push(inner.path());
                    }
                }
            }
        }
    }

    let mut packed_files: Vec<(String, Vec<u8>)> = Vec::new();
    for dir in candidates {
        pack_one_into(&dir, &mut packed_files);
    }

    write_delivery_image(&packed_files, &root.join("target").join("orbita-pkg.img"));
}

// Build the FAT16 delivery channel read by the guest under /pkg.
fn write_delivery_image(bundles: &[(String, Vec<u8>)], path: &Path) {
    let pkg_files: Vec<orbita_fs::fat_writer::PkgFile<'_>> = bundles
        .iter()
        .map(|(name, data)| orbita_fs::fat_writer::PkgFile { name, data })
        .collect();
    let image = orbita_fs::fat_writer::build_pkg_image(&pkg_files);
    fs::write(path, &image).unwrap_or_else(|error| {
        eprintln!("pack: cannot write {}: {error}", path.display());
        std::process::exit(1);
    });
    println!(
        "packed {} app(s) into {} ({} bytes)",
        bundles.len(),
        path.display(),
        image.len()
    );
}
