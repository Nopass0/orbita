//! Host-side application build & packaging tool for Orbita OS.
//!
//! Subcommands:
//! - `orbita-build new <name>`     — scaffold a new application under `apps/<name>`
//! - `orbita-build pack <dir>`     — build one app for `x86_64-unknown-none`
//!                                    and emit `<name>.orbpkg` (ORBEXEC
//!                                    container wrapping the ELF) into
//!                                    `target/orbita-pkg/`
//! - `orbita-build pack-c <name> <source.c>` — cross-build one freestanding C app
//! - `orbita-build check-port <manifest.orbport> [--json]` — verify without a compiler
//! - `orbita-build pack-port <manifest.orbport>` — pack a declared source port
//! - `orbita-build pack-all`       — pack every app under `apps/`
//! - `orbita-build pack-all --c-smoke` — include the trusted C boot fixture
//! - `orbita-build pack-all --layout-smoke` — create a test-only layout descriptor image
//! - `orbita-build pack-all --exit-smoke` — make a ring-3-only C/C++ termination test image
//! - `orbita-build pack-all --terminal-smoke` — create a test-only terminal fixture image
//!
//! The `.orbpkg` files are staged into the ESP (`target/orbita-esp/pkg/`)
//! by the `dm` build; inside the OS `pkg install <name>` copies them to
//! `/apps` and `run <name>` executes them natively.

mod c_port;
mod port_manifest;
mod python_host;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Fixed load base for v1 applications (identity-mapped ring-0 images).
const APP_BASE: u64 = 0x1000_0000;
/// ORBEXEC container constants (must match `orbita-process`).
const ORBEXEC_MAGIC: [u8; 8] = *b"ORBEXEC\0";
const ORBEXEC_API_VERSION: u32 = 1;
const DEFAULT_APP_VERSION: &str = "0.1.0";

struct BundleMetadata<'a> {
    version: &'a str,
    license: Option<&'a str>,
    extra: &'a str,
}

impl Default for BundleMetadata<'_> {
    fn default() -> Self {
        Self { version: DEFAULT_APP_VERSION, license: None, extra: "" }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("pack-std") if args.len() == 3 => {
            pack_std(Path::new(&args[1]), &args[2], false, Some("orbita-pkg"), &mut Vec::new());
        }
        Some("pack-all") if args.get(1).map(String::as_str) == Some("--std-smoke") && args.len() == 2 => cmd_pack_all(Some(Smoke::RustStd)),
        Some("new-ui") if args.len() == 2 => new_ui(&args[1]),
        Some("pack-all") if args.get(1).map(String::as_str) == Some("--ui-smoke") && args.len() == 2 => cmd_pack_all(Some(Smoke::Ui)),
        Some("new") => cmd_new(args.get(1).map(String::as_str)),
        Some("pack") => cmd_pack(args.get(1).map(String::as_str)),
        Some("pack-c") if args.len() == 3 => {
            let mut bundles = Vec::new();
            pack_c_into(&args[1], Path::new(&args[2]), false, &mut bundles);
        }
        Some("check-port") if args.len() == 2 && args[1] != "--json" => {
            check_port(Path::new(&args[1]), false);
        }
        Some("check-port") if args.len() == 3 && args[1] != "--json" && args[2] == "--json" => {
            check_port(Path::new(&args[1]), true);
        }
        Some("pack-port") if args.len() == 2 => {
            let mut bundles = Vec::new();
            pack_port_into(Path::new(&args[1]), false, &mut bundles);
        }
        Some("pack-all") if args.len() == 2 && args[1] == "--layout-smoke" => cmd_pack_all(Some(Smoke::Layout)),
        Some("pack-all") if args.len() == 2 && args[1] == "--terminal-smoke" => cmd_pack_all(Some(Smoke::Terminal)),
        Some("pack-all") if args.len() == 2 && args[1] == "--exit-smoke" => cmd_pack_all(Some(Smoke::ExitHandlers)),
        Some("pack-all") if args.len() == 1 => cmd_pack_all(None),
        Some("pack-all") if args.len() == 2 && args[1] == "--c-smoke" => cmd_pack_all(Some(Smoke::C)),
        Some("pack-all") if args.len() == 2 && args[1] == "--cpp-smoke" => cmd_pack_all(Some(Smoke::Cpp)),
        Some("pack-all") if args.len() == 2 && args[1] == "--fd-smoke" => cmd_pack_all(Some(Smoke::Descriptors)),
        Some("pack-all") if args.len() == 2 && args[1] == "--mixed-smoke" => cmd_pack_all(Some(Smoke::Mixed)),
        _ => {
            eprintln!("usage: orbita-build <new-ui <name> | new <name> | pack <dir> | pack-std <dir> <bin> | pack-c <name> <source.c> | check-port <manifest.orbport> [--json] | pack-port <manifest.orbport> | pack-all [--c-smoke|--cpp-smoke|--fd-smoke|--mixed-smoke|--std-smoke|--terminal-smoke|--layout-smoke|--exit-smoke|--ui-smoke]>");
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

fn new_ui(name: &str) {
    assert!(c_port::valid_name(name) && name != "orbita-sdk" && name != "orbita-abi", "invalid app name");
    let root = workspace_root();
    let source = root.join("sdk/ui-template");
    let dir = root.join("apps").join(name);
    fs::create_dir(&dir).expect("create new app directory without replacing an existing app");
    for sub in ["src", "assets", "ui"] {
        fs::create_dir(dir.join(sub)).expect("create resource directory");
    }
    for path in ["src/main.rs", "assets/alpine.png", "ui/layout.html", "ui/style.css"] {
        fs::copy(source.join(path), dir.join(path)).expect("copy starter resource");
    }
    for path in ["Cargo.toml", "Cargo.lock"] {
        let template = fs::read_to_string(source.join(path)).expect("read manifest");
        fs::write(dir.join(path), template.replace("orbit-note", name)).expect("write manifest");
    }
    println!("Created apps/{name}. Build with orbita-build pack-all and launch with bg {name}");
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
    cargo.arg("rustc");
    // Existing app locks are authoritative. An unbuilt scaffold may still
    // generate its first lock; all shipped dependency fixtures commit theirs.
    if dir.join("Cargo.lock").is_file() {
        cargo.arg("--locked");
    }
    let status = cargo
        .args([
            "--release",
            "--target",
            "x86_64-unknown-none",
            "--manifest-path",
        ])
        .arg(dir.join("Cargo.toml"))
        .arg("--bin")
        .arg(&name)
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
fn build_orbexec(name: &str, auto: bool, ring3: bool, elf: &[u8], metadata: BundleMetadata<'_>) -> Vec<u8> {
    let BundleMetadata { version, license, extra } = metadata;
    let privilege = if ring3 { "requires=ring3\n" } else { "" };
    let mut manifest = format!(
        "name={name}\nentry=orb_main\nbase=0x{APP_BASE:x}\nversion={version}\nauto={}\n{privilege}{extra}",
        if auto { "1" } else { "0" }
    );
    if let Some(license) = license {
        manifest.push_str("license=");
        manifest.push_str(license);
        manifest.push('\n');
    }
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

fn pack_one(dir: &Path) {
    let mut collected = Vec::new();
    pack_one_into(dir, &mut collected);
}

/// Pack one app, collecting the bundle bytes for the delivery image.
fn pack_one_into(dir: &Path, collected: &mut Vec<(String, Vec<u8>)>) {
    let name = app_name(dir);
    let manifest = fs::read_to_string(dir.join("Cargo.toml")).expect("read app manifest");
    if manifest.lines().any(|line| line.trim() == "rust_std = true") {
        pack_std(dir, &name, wants_auto_run(dir), Some("orbita-pkg"), collected);
        return;
    }
    let elf_path = build_app(dir);
    pack_elf(&name, &elf_path, wants_auto_run(dir), false, Some("orbita-pkg"), collected);
}

/// Reports validated source declarations, without starting the compiler,
/// probing guest compatibility, or writing a package.
fn check_port(path: &Path, json: bool) {
    let manifest = port_manifest::read(path).unwrap_or_else(|err| {
        eprintln!("check-port: {}: {err}", path.display());
        std::process::exit(2);
    });
    let (language, standard) = match (manifest.language, manifest.modern_standard) {
        (port_manifest::Language::C, false) => ("c", "c11"),
        (port_manifest::Language::C, true) => ("c", "c23"),
        (port_manifest::Language::Cpp, false) => ("c++", "c++17"),
        (port_manifest::Language::Cpp, true) => ("c++", "c++23"),
    };
    if json {
        // The manifest parser bounds these identifiers to JSON-safe ASCII.
        // Do not add unescaped free text or filesystem paths here.
        println!(
            concat!(
                r#"{{"schema":1,"validation_only":true,"name":"{}","target":"x86_64-orbita","#,
                r#""language":"{}","standard":"{}","sources":{},"version":"{}","license":"{}"}}"#,
            ),
            manifest.name, language, standard, manifest.sources.len(), manifest.version,
            manifest.license,
        );
        return;
    }
    println!(
        "manifest ok: name={} target=x86_64-orbita standard={} sources={} version={} license={}",
        manifest.name, standard, manifest.sources.len(), manifest.version, manifest.license,
    );
    println!("validation only: no compiler or package output");
}

/// Builds a validated declarative source port. `auto` must remain false for
/// user-supplied manifests; only the built-in test fixture passes true.
/// Adds the resulting package to `collected`; invalid input exits with status 2.
fn pack_port_into(path: &Path, auto: bool, collected: &mut Vec<(String, Vec<u8>)>) {
    let manifest = port_manifest::read(path).unwrap_or_else(|err| {
        eprintln!("pack-port: {}: {err}", path.display());
        std::process::exit(2);
    });
    let mut identity = String::new();
    if let Some(uid) = manifest.setuid {
        identity.push_str(&format!("setuid={uid}\n"));
    }
    if let Some(gid) = manifest.setgid {
        identity.push_str(&format!("setgid={gid}\n"));
    }
    if let Some(caps) = manifest.caps {
        identity.push_str(&format!("caps={caps:x}\n"));
    }
    if let Some(inheritable) = manifest.caps_inheritable {
        identity.push_str(&format!("caps_inheritable={inheritable:x}\n"));
    }
    if manifest.caps_effective {
        identity.push_str("caps_effective=1\n");
    }
    let root = workspace_root();
    let elf_path = match manifest.language {
        port_manifest::Language::C => {
            c_port::build_c_port(&root, &manifest.name, &manifest.sources, manifest.modern_standard)
        }
        port_manifest::Language::Cpp => {
            c_port::build_cpp_port(&root, &manifest.name, &manifest.sources, manifest.modern_standard)
        }
    }
    .unwrap_or_else(|err| {
        eprintln!("pack-port: {err}");
        std::process::exit(1);
    });
    let auto_run = manifest.autorun_for(auto);
    pack_elf_extra(
        &manifest.name,
        &elf_path,
        auto_run,
        !auto_run,
        (!auto_run).then_some("orbita-pkg"),
        collected,
        BundleMetadata {
            version: &manifest.version,
            license: Some(&manifest.license),
            extra: &identity,
        },
    );
}

/// Build C source for Orbita, then pass its ELF to the common package writer.
/// Only the repository's explicit test fixture calls this with automatic boot.
fn pack_c_into(
    name: &str,
    source: &Path,
    auto: bool,
    collected: &mut Vec<(String, Vec<u8>)>,
) {
    let elf_path = c_port::build(&workspace_root(), name, source).unwrap_or_else(|err| {
        eprintln!("pack-c: {err}");
        std::process::exit(1);
    });
    let output_subdir = (!auto).then_some("orbita-pkg");
    pack_elf_extra(name, &elf_path, auto, !auto, output_subdir, collected, BundleMetadata::default());
}

/// Read the linked ELF at `elf_path`, wrap it with package `name` and
/// `auto` mode and append the bundle to `collected`. If `output_subdir` is
/// supplied, also write an individual bundle below that target subdirectory.
fn pack_elf(
    name: &str,
    elf_path: &Path,
    auto: bool,
    ring3: bool,
    output_subdir: Option<&str>,
    collected: &mut Vec<(String, Vec<u8>)>,
) {
    pack_elf_extra(name, elf_path, auto, ring3, output_subdir, collected, BundleMetadata::default());
}

fn pack_elf_extra(
    name: &str,
    elf_path: &Path,
    auto: bool,
    ring3: bool,
    output_subdir: Option<&str>,
    collected: &mut Vec<(String, Vec<u8>)>,
    metadata: BundleMetadata<'_>,
) {
    let elf = fs::read(elf_path).unwrap_or_else(|err| {
        eprintln!("pack: cannot read {elf_path:?}: {err}");
        std::process::exit(1);
    });
    if elf.len() < 64 || elf[..4] != [0x7F, b'E', b'L', b'F'] {
        eprintln!("pack: {elf_path:?} is not an ELF image");
        std::process::exit(1);
    }
    let bundle = build_orbexec(name, auto, ring3, &elf, metadata);
    if let Some(subdir) = output_subdir {
        let out_dir = workspace_root().join("target").join(subdir);
        fs::create_dir_all(&out_dir).expect("mkdir package output");
        fs::write(out_dir.join(format!("{name}.orbpkg")), &bundle).expect("write orbpkg");
    }
    println!("packed {} (elf {} bytes, bundle {} bytes)", name, elf.len(), bundle.len());
    collected.push((format!("{name}.orbpkg"), bundle));
}

fn cmd_pack(dir: Option<&str>) {
    let Some(dir) = dir else {
        eprintln!("pack: missing app directory");
        std::process::exit(2);
    };
    pack_one(Path::new(dir));
}

/// Cross-build an ordinary Cargo binary with the pinned upstream sysroot.
/// A missing output subdirectory keeps the package in its fixture image only.
fn pack_std(dir: &Path, name: &str, auto: bool, output_subdir: Option<&str>, collected: &mut Vec<(String, Vec<u8>)>) {
    if !c_port::valid_name(name) {
        eprintln!("pack-std: invalid package/binary name");
        std::process::exit(2);
    }
    let root = workspace_root();
    let target = root.join("target/orbita-std");
    fs::create_dir_all(&target).expect("create std build directory");
    let elf = target.join(format!("{name}-{}.elf", std::process::id()));
    let mut python = python_host::command().unwrap_or_else(|message| {
        eprintln!("pack-std: {message}");
        std::process::exit(1);
    });
    let status = python.arg(root.join("scripts/build-std-app.py"))
        .arg(dir.join("Cargo.toml")).arg(name).arg(&elf).status().expect("start Python for pack-std");
    if !status.success() { std::process::exit(1); }
    pack_elf(name, &elf, auto, true, output_subdir, collected);
    fs::remove_file(elf).expect("remove intermediate ELF");
}

/// Optional trusted fixture for a separate delivery image.
#[derive(Clone, Copy)]
enum Smoke { Ui, C, Cpp, Descriptors, Mixed, RustStd, Terminal, Layout, ExitHandlers }

/// Packs the regular Rust applications and any explicitly selected smoke
/// fixtures. `Descriptors` emits only the two standalone C/C++ packages;
/// `Mixed` combines them with normal Rust packages to test the FAT image.
/// `Terminal` and `Layout` emit only their own fixtures.
fn cmd_pack_all(smoke: Option<Smoke>) {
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

    let mut packed = 0usize;
    let mut packed_files: Vec<(String, Vec<u8>)> = Vec::new();
    if !matches!(smoke, Some(Smoke::Descriptors | Smoke::Terminal | Smoke::Layout | Smoke::ExitHandlers)) {
        for dir in candidates {
            pack_one_into(&dir, &mut packed_files);
            packed += 1;
        }
    }

    let image_name = match smoke {
        None => "orbita-pkg.img",
        Some(Smoke::Ui) => {
            pack_std(&root.join("sdk/ui-template"), "orbit-note", false, Some("orbita-pkg"), &mut packed_files);
            packed += 1;
            "orbita-ui-smoke-pkg.img"
        }
        Some(Smoke::RustStd) => {
            for name in ["std-demo", "std-abort", "std-exit", "std-libraries"] {
                pack_std(&root.join("tests/ports/rust-std"), name, true, Some("orbita-pkg"), &mut packed_files);
                packed += 1;
            }
            "orbita-std-smoke-pkg.img"
        }
        Some(Smoke::ExitHandlers) => {
            let dir = root.join("tests/ports/exit-handlers");
            for (name, source, cpp) in [
                ("exit-c", "normal.c", false),
                ("exit-cpp", "explicit.cpp", true),
                ("exit-fast", "fast.c", false),
            ] {
                let path = dir.join(source);
                let elf = if cpp { c_port::build_cpp(&root, name, &path) }
                    else { c_port::build(&root, name, &path) }
                    .unwrap_or_else(|err| {
                        eprintln!("exit fixture {name}: {err}");
                        std::process::exit(1);
                    });
                // The pre-ring-3 legacy fixture path cannot terminate a process.
                pack_elf(name, &elf, true, true, None, &mut packed_files);
                packed += 1;
            }
            "orbita-exit-smoke-pkg.img"
        }
        Some(Smoke::Layout) => {
            let elf = build_app(&root.join("tests/apps/layout-read-probe"));
            pack_elf("layout-read-probe", &elf, false, true, None, &mut packed_files);
            packed += 1;
            "orbita-layout-smoke-pkg.img"
        }
        Some(Smoke::Terminal) => {
            pack_std(
                &root.join("tests/apps/terminal-session-probe"),
                "terminal-session-probe",
                false,
                None,
                &mut packed_files,
            );
            packed += 1;
            "orbita-terminal-smoke-pkg.img"
        }
        Some(kind @ (Smoke::Descriptors | Smoke::Mixed)) => {
            for path in ["tests/ports/c/hello.orbport", "tests/ports/cpp/hello.orbport"] {
                pack_port_into(&root.join(path), true, &mut packed_files);
                packed += 1;
            }
            if matches!(kind, Smoke::Mixed) {
                for manifest in ["tests/ports/c/setid.orbport",
                                 "tests/ports/c/cap-exec.orbport",
                                 "tests/ports/c/wait-child.orbport",
                                 "tests/ports/c/fork-probe.orbport",
                                 "tests/ports/c/exec-probe.orbport"] {
                    pack_port_into(&root.join(manifest), true, &mut packed_files);
                    packed += 1;
                }
                "orbita-mixed-smoke-pkg.img"
            } else {
                "orbita-fd-smoke-pkg.img"
            }
        }
        Some(kind) => {
            let (manifest, output) = match kind {
                Smoke::C => ("tests/ports/c/hello.orbport", "orbita-c-smoke-pkg.img"),
                Smoke::Cpp => ("tests/ports/cpp/hello.orbport", "orbita-cpp-smoke-pkg.img"),
                Smoke::Ui | Smoke::RustStd | Smoke::Mixed | Smoke::Descriptors | Smoke::Terminal | Smoke::Layout | Smoke::ExitHandlers => unreachable!("handled by the combined-image branch"),
            };
            pack_port_into(&root.join(manifest), true, &mut packed_files);
            packed += 1;
            output
        }
    };

    // Assemble the delivery image: a plain FAT16 volume with every bundle
    // under /pkg. The kernel mounts it read-only (port-1 disk) — the same
    // mechanism works on real hardware with a second partition.
    let pkg_files: Vec<orbita_fs::fat_writer::PkgFile<'_>> = packed_files
        .iter()
        .map(|(name, data)| orbita_fs::fat_writer::PkgFile { name, data })
        .collect();
    let image = orbita_fs::fat_writer::build_pkg_image(&pkg_files);
    let img_path = root.join("target").join(image_name);
    fs::write(&img_path, &image).expect("write orbita-pkg.img");
    println!(
        "packed {packed} app(s) into {} ({} bytes)",
        img_path.display(),
        image.len()
    );
}


#[cfg(test)]
mod bundle_metadata_tests {
    use super::*;

    #[test]
    fn manifest_records_declared_metadata_without_rewriting_elf() {
        let elf = b"ELF fixture payload";
        for (metadata, expected, license) in [
            (BundleMetadata::default(), "version=0.1.0", None),
            (BundleMetadata { version: "7.24.381", license: Some("BSD-2-Clause"), extra: "setuid=1234\n" },
             "version=7.24.381", Some("license=BSD-2-Clause")),
        ] {
            let package = build_orbexec("hello-test", false, true, elf, metadata);
            let n = u32::from_le_bytes(package[16..20].try_into().unwrap()) as usize;
            let manifest = std::str::from_utf8(&package[24..24 + n]).unwrap();
            let rows: Vec<_> = manifest.lines().filter(|line| line.starts_with("version=")).collect();
            assert_eq!(rows, [expected]);
            let licenses: Vec<_> = manifest.lines().filter(|line| line.starts_with("license=")).collect();
            assert_eq!(licenses, license.into_iter().collect::<Vec<_>>());
            assert!(manifest.lines().any(|line| line == "requires=ring3"));
            assert_eq!(&package[24 + n..], elf);
        }
    }
}
