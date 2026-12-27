//! Host-side application build & packaging tool for Orbita OS.
//!
//! Subcommands:
//! - `orbita-build import-linux ROOT FILE NEW.orbimg` — link a dynamic command and private modules
//! - `orbita-build import FILE NEW.orbimg` — prepare an x64 console image offline
//! - `orbita-build verify FILE...` — validate packaged native images
//! - `orbita-build repack OLD NEW` — convert a trusted legacy Orbita package
//! - `orbita-build new <name>`     — scaffold a new application under `apps/<name>`
//! - `orbita-build pack <dir>`     — build one app for `x86_64-unknown-none`
//!                                    and emit `<name>.orbpkg` (ORBEXEC
//!                                    with a native Orbita image) into
//!                                    `target/orbita-pkg/`
//! - `orbita-build pack-c <name> <source.c>` — cross-build one freestanding C app
//! - `orbita-build pack-port <manifest.orbport>` — pack a declared source port
//! - `orbita-build pack-all`       — pack every app under `apps/`
//! - `orbita-build prepare-telegram ARCHIVE.tgz NEW.ready` — prepare a verified Live USB file
//! - `orbita-build pack-all --commands DIR` — desktop with local v2 and v5 console images
//! - `orbita-build pack-all --v8-browser WORKER.orbimg --telegram-native ARCHIVE.tgz` — complete native desktop
//! - `orbita-build pack-all --telegram-native ARCHIVE.tgz` — offline desktop with a kernel-owned process
//! - `orbita-build pack-all --v8-browser WORKER.orbimg` — desktop apps with a private V8 worker
//! - `orbita-build pack-all --v8-probe WORKER.orbimg` — isolated browser and V8 delivery
//! - `orbita-build pack-all --c-smoke` — include the trusted C boot fixture
//! - `orbita-build pack-all --layout-smoke` — create a test-only layout descriptor image
//! - `orbita-build pack-all --exit-smoke` — make a ring-3-only C/C++ termination test image
//! - `orbita-build pack-all --terminal-smoke` — create a test-only terminal fixture image
//! - `orbita-build pack-all --smp-smoke` — create the isolated user-worker test image
//! - `orbita-build pack-all --load-smoke` — desktop, SDK demos and the I/O workload
//! - `orbita-build pack-all --workspace-smoke` — stock desktop plus the I/O workload
//!
//! The `.orbpkg` files are staged into the ESP (`target/orbita-esp/pkg/`)
//! by the `dm` build; inside the OS `pkg install <name>` copies them to
//! `/apps` and `run <name>` executes them natively.

mod c_port;
mod generated;
mod command_delivery;
mod linux_command;
mod native;
mod port_manifest;
mod python_host;
mod ready;
mod v8_probe;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use generated::write_if_changed;

/// Fixed load base for v1 applications (identity-mapped ring-0 images).
const APP_BASE: u64 = 0x1000_0000;
/// ORBEXEC container constants (must match `orbita-process`).
const ORBEXEC_MAGIC: [u8; 8] = *b"ORBEXEC\0";
const ORBEXEC_API_VERSION: u32 = 1;

// Standalone profile packages keep the smaller bound. Only an explicit
// boot test may bundle both a compiler and an entire upstream source tree.
const PROFILE_LIMIT: u64 = 192 << 20;
const PROBE_LIMIT: u64 = 336 << 20;

fn read_elf_fixture(mut input: impl std::io::Read, size: u64, limit: u64) -> std::io::Result<Vec<u8>> {
    use std::io::{Error, ErrorKind, Read};
    let invalid = || Error::new(ErrorKind::InvalidData, "invalid ELF fixture");
    if !(10..=limit).contains(&size) {
        return Err(invalid());
    }
    let mut header = [0; 10];
    input.read_exact(&mut header)?;
    if !header.starts_with(&[0x1f, 0x8b, 8]) {
        return Err(invalid());
    }
    let mut data = Vec::new();
    data.try_reserve_exact(size as usize + 1).map_err(Error::other)?;
    data.extend_from_slice(&header);
    input.take(size - header.len() as u64 + 1).read_to_end(&mut data)?;
    if data.len() as u64 != size {
        return Err(invalid());
    }
    Ok(data)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("verify") if args.len() >= 2 => {
            for path in &args[1..] {
                native::check(Path::new(path)).unwrap_or_else(|e| {
                    eprintln!("verify: {path}: {e}");
                    std::process::exit(1);
                });
            }
        }
        Some("import-linux") if args.len() == 4 => {
            linux_command::prepare(Path::new(&args[1]), Path::new(&args[2]), Path::new(&args[3]))
                .unwrap_or_else(|e| {
                    eprintln!("import-linux: {e}");
                    std::process::exit(1);
                });
        }
        Some("import") if args.len() == 3 => {
            native::import(Path::new(&args[1]), Path::new(&args[2])).unwrap_or_else(|e| {
                eprintln!("import: {e}");
                std::process::exit(1);
            });
        }
        Some("repack") if args.len() == 3 => {
            native::repack(Path::new(&args[1]), Path::new(&args[2])).unwrap_or_else(|e| {
                eprintln!("repack: {e}");
                std::process::exit(1);
            });
        }
        Some("pack-std") if args.len() == 3 => {
            pack_std(Path::new(&args[1]), &args[2], false, Some("orbita-pkg"), &mut Vec::new());
        }
        Some("prepare-telegram") if args.len() == 3 => {
            ready::export(&workspace_root(), Path::new(&args[1]), Path::new(&args[2])).unwrap_or_else(|e| {
                eprintln!("prepare-telegram: {e}");
                std::process::exit(1);
            });
        }
        Some("pack-all") if args[1..].iter().step_by(2).any(|s| s == "--commands") => {
            let (path, smoke) = command_delivery::selection(&args[1..]).unwrap_or_else(|e| {
                eprintln!("pack-all: {e}");
                std::process::exit(2);
            });
            let images = command_delivery::load(path).unwrap_or_else(|e| {
                eprintln!("pack-all: {}: {e}", path.display());
                std::process::exit(1);
            });
            pack_all(smoke, images);
        }
        Some("pack-all") if args.len() == 5 => {
            let Some(desktop) = desktop_options(&args[1..]) else {
                eprintln!("expected --v8-browser WORKER.orbimg and --telegram-native ARCHIVE.tgz");
                std::process::exit(2);
            };
            cmd_pack_all(Some(desktop));
        }
        Some("pack-all") if args.len() == 3 && matches!(args[1].as_str(), "--v8-browser" | "--v8-probe") => {
            let Some(mode) = worker_option(&args[1], Path::new(&args[2])) else {
                eprintln!("expected a native V8 worker (.orbimg)");
                std::process::exit(2);
            };
            cmd_pack_all(Some(mode));
        }
        Some("pack-all") if args.len() == 3 && matches!(args[1].as_str(), "--telegram-ready" | "--telegram-native") => {
            cmd_pack_all(Some(Smoke::Telegram(Path::new(&args[2]), args[1] == "--telegram-native")));
        }
        Some("pack-all") if args.len() == 4 && args[1] == "--profile-fixture" => {
            cmd_pack_all(Some(Smoke::Profile(&args[2], Path::new(&args[3]))));
        }
        Some("pack-all") if args.get(1).map(String::as_str) == Some("--elf-smoke") && args.len()<=3 => cmd_pack_all(Some(Smoke::Elf(args.get(2).map(Path::new)))),
        Some("pack-all") if args.get(1).map(String::as_str) == Some("--std-smoke") && args.len() == 2 => cmd_pack_all(Some(Smoke::RustStd)),
        Some("pack-all") if args.len() == 2 && args[1] == "--std-exclusive-smoke" => cmd_pack_all(Some(Smoke::RustStdExclusive)),
        Some("new-ui") if args.len() == 2 => new_ui(&args[1]),
        Some("pack-all") if args.get(1).map(String::as_str) == Some("--ui-smoke") && args.len() == 2 => cmd_pack_all(Some(Smoke::Ui)),
        Some("new") => cmd_new(args.get(1).map(String::as_str)),
        Some("pack") => cmd_pack(args.get(1).map(String::as_str)),
        Some("pack-c") if args.len() == 3 => {
            let mut bundles = Vec::new();
            pack_c_into(&args[1], Path::new(&args[2]), false, &mut bundles, "");
        }
        Some("pack-port") if args.len() == 2 => {
            let mut bundles = Vec::new();
            pack_port_into(Path::new(&args[1]), false, &mut bundles);
        }
        Some("pack-all") if args.len() == 2 && args[1] == "--layout-smoke" => cmd_pack_all(Some(Smoke::Layout)),
        Some("pack-all") if args.len() == 2 && args[1] == "--terminal-smoke" => cmd_pack_all(Some(Smoke::Terminal)),
        Some("pack-all") if args.len() == 2 && args[1] == "--smp-smoke" => cmd_pack_all(Some(Smoke::Smp)),
        Some("pack-all") if args.len() == 2 && args[1] == "--load-smoke" => cmd_pack_all(Some(Smoke::Load)),
        Some("pack-all") if args.len() == 2 && args[1] == "--workspace-smoke" => cmd_pack_all(Some(Smoke::Workspaces)),
        Some("pack-all") if args.len() == 2 && args[1] == "--exit-smoke" => cmd_pack_all(Some(Smoke::ExitHandlers)),
        Some("pack-all") if args.len() == 1 => cmd_pack_all(None),
        Some("pack-all") if args.len() == 2 && args[1] == "--c-smoke" => cmd_pack_all(Some(Smoke::C)),
        Some("pack-all") if args.len() == 2 && args[1] == "--cpp-smoke" => cmd_pack_all(Some(Smoke::Cpp)),
        Some("pack-all") if args.len() == 2 && args[1] == "--fd-smoke" => cmd_pack_all(Some(Smoke::Descriptors)),
        Some("pack-all") if args.len() == 2 && args[1] == "--mixed-smoke" => cmd_pack_all(Some(Smoke::Mixed)),
        _ => {
            eprintln!("usage: orbita-build <prepare-telegram ARCHIVE.tgz NEW.ready | verify FILE... | import FILE NEW.orbimg | import-linux ROOT FILE NEW.orbimg | repack OLD NEW | new-ui <name> | new <name> | pack <dir> | pack-std <dir> <bin> | pack-c <name> <source.c> | pack-port <manifest.orbport> | pack-all [--commands DIR] [--c-smoke|--cpp-smoke|--fd-smoke|--mixed-smoke|--elf-smoke|--v8-probe WORKER.orbimg|--v8-browser WORKER.orbimg [--telegram-native ARCHIVE.tgz]|--telegram-ready ARCHIVE.tgz|--telegram-native ARCHIVE.tgz|--profile-fixture NAME ARCHIVE.tgz|--std-smoke|--std-exclusive-smoke|--terminal-smoke|--layout-smoke|--exit-smoke|--ui-smoke|--smp-smoke|--load-smoke|--workspace-smoke]>");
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
    write_if_changed(&script, linker_script().as_bytes()).expect("write linker script");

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
fn build_orbexec(name: &str, auto: bool, ring3: bool, image: &[u8], extra: &str) -> Vec<u8> {
    let privilege = if ring3 { "requires=ring3\n" } else { "" };
    let manifest = format!(
        "name={name}\nentry=orb_main\nbase=0x{APP_BASE:x}\nversion=0.1.0\nauto={}\n{privilege}{extra}",
        if auto { "1" } else { "0" }
    );
    let mut out = Vec::with_capacity(24 + manifest.len() + image.len());
    out.extend_from_slice(&ORBEXEC_MAGIC);
    out.extend_from_slice(&1u16.to_le_bytes()); // container version
    out.extend_from_slice(&0u16.to_le_bytes()); // flags
    out.extend_from_slice(&ORBEXEC_API_VERSION.to_le_bytes());
    out.extend_from_slice(&(manifest.len() as u32).to_le_bytes());
    out.extend_from_slice(&(image.len() as u32).to_le_bytes());
    out.extend_from_slice(manifest.as_bytes());
    out.extend_from_slice(image);
    out
}

fn pack_one(dir: &Path) {
    let mut collected = Vec::new();
    pack_one_into(dir, Some("orbita-pkg"), &mut collected);
}

/// Pack one app, collecting the bundle bytes for the delivery image.
fn pack_one_into(dir: &Path, output_subdir: Option<&str>, collected: &mut Vec<(String, Vec<u8>)>) {
    let name = app_name(dir);
    let manifest = fs::read_to_string(dir.join("Cargo.toml")).expect("read app manifest");
    if manifest.lines().any(|line| line.trim() == "rust_std = true") {
        pack_std(dir, &name, wants_auto_run(dir), output_subdir, collected);
        return;
    }
    let elf_path = build_app(dir);
    pack_linked(&name, &elf_path, wants_auto_run(dir), false, output_subdir, collected);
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
    let auto_run = auto && manifest.auto_run.unwrap_or(true);
    match manifest.language {
        port_manifest::Language::C => {
            pack_c_into(&manifest.name, &manifest.source, auto_run, collected, &identity)
        }
        port_manifest::Language::Cpp => {
            let elf_path = c_port::build_cpp(&workspace_root(), &manifest.name, &manifest.source)
                .unwrap_or_else(|err| {
                    eprintln!("pack-port (C++): {err}");
                    std::process::exit(1);
                });
            pack_linked_extra(
                &manifest.name,
                &elf_path,
                auto_run,
                !auto_run,
                (!auto_run).then_some("orbita-pkg"),
                collected,
                &identity,
            );
        }
    }
}

/// Build C source for Orbita, then pass its ELF to the common package writer.
/// Only the repository's explicit test fixture calls this with automatic boot.
fn pack_c_into(
    name: &str,
    source: &Path,
    auto: bool,
    collected: &mut Vec<(String, Vec<u8>)>,
    extra: &str,
) {
    let elf_path = c_port::build(&workspace_root(), name, source).unwrap_or_else(|err| {
        eprintln!("pack-c: {err}");
        std::process::exit(1);
    });
    let output_subdir = (!auto).then_some("orbita-pkg");
    pack_linked_extra(name, &elf_path, auto, !auto, output_subdir, collected, extra);
}

/// Convert the linker output to an Orbita image, bind package `name` and
/// `auto` mode and append the bundle to `collected`. If `output_subdir` is
/// supplied, also write an individual bundle below that target subdirectory.
fn pack_linked(
    name: &str,
    elf_path: &Path,
    auto: bool,
    ring3: bool,
    output_subdir: Option<&str>,
    collected: &mut Vec<(String, Vec<u8>)>,
) {
    pack_linked_extra(name, elf_path, auto, ring3, output_subdir, collected, "");
}

fn pack_linked_extra(
    name: &str,
    elf_path: &Path,
    auto: bool,
    ring3: bool,
    output_subdir: Option<&str>,
    collected: &mut Vec<(String, Vec<u8>)>,
    extra: &str,
) {
    let elf = fs::read(elf_path).unwrap_or_else(|err| {
        eprintln!("pack: cannot read {elf_path:?}: {err}");
        std::process::exit(1);
    });
    let image = orbita_sdk::package::linked_image(&elf).unwrap_or_else(|err| {
        eprintln!("pack: {elf_path:?}: {err}");
        std::process::exit(1);
    });
    let bundle = build_orbexec(name, auto, ring3, &image, extra);
    if let Some(subdir) = output_subdir {
        let out_dir = workspace_root().join("target").join(subdir);
        fs::create_dir_all(&out_dir).expect("mkdir package output");
        write_if_changed(&out_dir.join(format!("{name}.orbpkg")), &bundle).expect("write orbpkg");
    }
    println!("packed {name} (link {} bytes, image {} bytes, bundle {} bytes)", elf.len(), image.len(), bundle.len());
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
    pack_std_profile(dir, name, auto, output_subdir, collected, false);
}

fn pack_std_profile(
    dir: &Path,
    name: &str,
    auto: bool,
    output_subdir: Option<&str>,
    collected: &mut Vec<(String, Vec<u8>)>,
    native_browser: bool,
) {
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
    python.arg(root.join("scripts/build-std-app.py"));
    if native_browser {
        python.arg("--native-browser");
    }
    let status = python.arg(dir.join("Cargo.toml")).arg(name).arg(&elf).status().expect("start Python for pack-std");
    if !status.success() { std::process::exit(1); }
    pack_linked(name, &elf, auto, true, output_subdir, collected);
    fs::remove_file(elf).expect("remove intermediate ELF");
}

/// Optional trusted fixture for a separate delivery image.
#[derive(Clone, Copy)]
enum Smoke<'a> { Elf(Option<&'a Path>), V8(&'a Path), Browser(&'a Path), Desktop(&'a Path, &'a Path), Telegram(&'a Path, bool), Profile(&'a str, &'a Path), Ui, C, Cpp, Descriptors, Mixed, RustStd, RustStdExclusive, Terminal, Smp, Load, Workspaces, Layout, ExitHandlers }

// Compact windows are fixtures launched by their exact package paths.
// Never install the demos into a regular desktop or its I/O benchmark.
fn sdk_demos(smoke: Option<Smoke<'_>>) -> &'static [&'static str] {
    match smoke {
        Some(Smoke::Ui | Smoke::Load) => &["about", "files", "monitor", "settings"],
        _ => &[],
    }
}

fn benchmark_image(smoke: Smoke<'_>) -> &'static str {
    match smoke {
        Smoke::Load => "orbita-load-smoke-pkg.img",
        Smoke::Workspaces => "orbita-workspace-smoke-pkg.img",
        Smoke::Smp => "orbita-smp-smoke-pkg.img",
        _ => unreachable!("not a cpu-probe profile"),
    }
}

fn profile_names(name: &str, lock: &str) -> Option<(String, String)> {
    if name.is_empty() || name.len() > 32
        || !name.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        || !lock.lines().filter(|line| !line.starts_with('#')).any(|line| {
            line.split_whitespace().nth(1).is_some_and(|field| field.split(',').any(|p| p == name))
        })
    {
        return None;
    }
    Some((format!("{name}.tgz"), format!("orbita-{name}-fixture-pkg.img")))
}

/// Check exactly the bytes that will be written to FAT. The guest must
/// also verify its own catalog before using any of the bundled libraries.
fn profile_archive(root: &Path, name: &str, path: &Path) -> std::io::Result<Vec<u8>> {
    use std::{io::{Error, Write}, process::Stdio};
    let input = fs::File::open(path)?;
    let size = input.metadata()?.len();
    let bytes = read_elf_fixture(input, size, PROFILE_LIMIT)?;
    let mut validator = python_host::command().map_err(Error::other)?
        .arg("-B").arg(root.join("scripts/elf_profile.py")).arg(name)
        .stdin(Stdio::piped()).spawn()?;
    let sent = validator.stdin.take().unwrap().write_all(&bytes);
    if !validator.wait()?.success() {
        return Err(Error::other("profile fixture rejected"));
    }
    sent?;
    Ok(bytes)
}

/// Both C entry points run waitpid and wait against a non-autorun child.
/// Preserve the mixed fixture order used for the fork and exec checks.
fn port_image(kind: Smoke<'_>) -> (&'static str, &'static [&'static str]) {
    const C: &str = "tests/ports/c/hello.orbport";
    const CPP: &str = "tests/ports/cpp/hello.orbport";
    const CHILD: &str = "tests/ports/c/wait-child.orbport";
    match kind {
        Smoke::C => ("orbita-c-smoke-pkg.img", &[C, CHILD]),
        Smoke::Cpp => ("orbita-cpp-smoke-pkg.img", &[CPP, CHILD]),
        Smoke::Descriptors => ("orbita-fd-smoke-pkg.img", &[C, CPP, CHILD]),
        Smoke::Mixed => ("orbita-mixed-smoke-pkg.img", &[
            C, CPP,
            "tests/ports/c/setid.orbport",
            "tests/ports/c/cap-exec.orbport",
            CHILD,
            "tests/ports/c/fork-probe.orbport",
            "tests/ports/c/exec-probe.orbport",
        ]),
        _ => unreachable!("not a C/C++ port profile"),
    }
}

/// Keep the opt-in port runner and its browser hooks off ordinary desktops.
/// The reduced tests for individual runtimes pack their own explicit lists.
fn dynamic_desktop(smoke: Option<Smoke<'_>>) -> bool {
    matches!(smoke, Some(Smoke::Profile(..)))
}

fn worker_option<'a>(flag: &str, path: &'a Path) -> Option<Smoke<'a>> {
    if !is_native_worker(path) {
        return None;
    }
    match flag {
        "--v8-browser" => Some(Smoke::Browser(path)),
        "--v8-probe" => Some(Smoke::V8(path)),
        _ => None,
    }
}

// Only native V8 can share a disk with the verified desktop. The old
// archive worker would implicitly include a separate SDK client.
fn desktop_options(args: &[String]) -> Option<Smoke<'_>> {
    let [a, x, b, y] = args else { return None };
    let (worker, telegram) = match (a.as_str(), b.as_str()) {
        ("--v8-browser", "--telegram-native") => (x, y),
        ("--telegram-native", "--v8-browser") => (y, x),
        _ => return None,
    };
    let worker = Path::new(worker);
    is_native_worker(worker).then_some(Smoke::Desktop(worker, Path::new(telegram)))
}

fn telegram_bundle(root: &Path, path: &Path, direct: bool) -> (String, Vec<u8>) {
    let bytes = ready::prepare(root, path, direct).unwrap_or_else(|error| {
        eprintln!("prepared desktop: {error}");
        std::process::exit(1);
    });
    ("telegram.ready".into(), bytes)
}

fn telegram_delivery(direct: bool) -> (&'static str, &'static [&'static str]) {
    if direct {
        ("orbita-telegram-native-pkg.img", &["terminal"])
    } else {
        ("orbita-telegram-ready-pkg.img", &["elf", "terminal"])
    }
}

fn is_native_worker(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "orbimg")
}

/// Packs the regular Rust applications and any explicitly selected smoke
/// fixtures. Descriptors bundles the C and C++ probes and their wait child.
/// Mixed adds the normal Rust packages, fork and exec fixtures.
/// Terminal and Layout emit only their own fixtures.
fn cmd_pack_all(smoke: Option<Smoke<'_>>) {
    pack_all(smoke, Vec::new());
}

fn pack_all(smoke: Option<Smoke<'_>>, commands: Vec<(String, Vec<u8>)>) {
    let custom = !commands.is_empty();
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

    let native_worker = matches!(smoke, Some(Smoke::Browser(p) | Smoke::V8(p) | Smoke::Desktop(p, _))
        if is_native_worker(p));
    let dynamic = dynamic_desktop(smoke);
    if !dynamic {
        candidates.retain(|dir| dir != &apps.join("elf"));
    }

    let demos = root.join("examples/sdk-demos");
    for name in sdk_demos(smoke) {
        candidates.push(demos.join(name));
    }

    // Directory enumeration order is unspecified. Keep the FAT layout stable
    // across runs so an unchanged Live build can reuse its embedded volume.
    candidates.sort();
    let mut packed = 0usize;
    let mut packed_files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut profile_image = String::new();
    if let Some(Smoke::Profile(name, path)) = smoke {
        let lock = fs::read_to_string(root.join("apps/elf/ports.lock")).expect("read port catalog");
        let Some((file_name, image_name)) = profile_names(name, &lock) else {
            eprintln!("unknown profile fixture");
            std::process::exit(2);
        };
        let data = profile_archive(&root, name, path).unwrap_or_else(|error| {
            eprintln!("profile fixture {name}: {error}");
            std::process::exit(1);
        });
        packed_files.push((file_name, data));
        profile_image = image_name;
    }
    // These reduced images exercise the GUI terminal on a fresh disk.
    if matches!(smoke, Some(Smoke::Smp | Smoke::Terminal | Smoke::Layout)) {
        pack_std(&root.join("apps/terminal"), "terminal", false, None, &mut packed_files);
        packed += 1;
    }
    if !matches!(smoke, Some(Smoke::Elf(_) | Smoke::V8(_) | Smoke::Telegram(..) | Smoke::Descriptors | Smoke::Terminal | Smoke::Smp | Smoke::Layout | Smoke::ExitHandlers | Smoke::RustStdExclusive)) {
        for dir in candidates {
            // Neither the workspace benchmark nor the individual demo
            // binaries should overwrite the installed stock package directory.
            let separate = matches!(smoke, Some(Smoke::Workspaces)) || dir.starts_with(&demos);
            if !dynamic && dir == apps.join("browser") {
                let output = (!custom && !separate && !native_worker).then_some("orbita-pkg");
                pack_std_profile(&dir, "browser", false, output, &mut packed_files, true);
            } else {
                pack_one_into(&dir, (!custom && !separate).then_some("orbita-pkg"), &mut packed_files);
            }
            packed += 1;
        }
    }

    let image_name = match smoke {
        None => "orbita-pkg.img",
        Some(Smoke::Profile(..)) => profile_image.as_str(),
        Some(Smoke::Telegram(path, direct)) => {
            // Explicitly selected, no autostart or unrelated desktop bundles.
            packed_files.push(telegram_bundle(&root, path, direct));
            let (output, apps) = telegram_delivery(direct);
            for &app in apps {
                pack_std(&root.join("apps").join(app), app, false, None, &mut packed_files);
                packed += 1;
            }
            output
        }
        Some(Smoke::Ui) => {
            pack_std(&root.join("sdk/ui-template"), "orbit-note", false, Some("orbita-pkg"), &mut packed_files);
            packed += 1;
            "orbita-ui-smoke-pkg.img"
        }
        Some(Smoke::Browser(path) | Smoke::V8(path) | Smoke::Desktop(path, _)) => {
            let bytes = v8_probe::native(path).unwrap_or_else(|error| {
                eprintln!("invalid worker: {error}");
                std::process::exit(2);
            });
            let probe = matches!(smoke, Some(Smoke::V8(_)));
            if probe {
                for app in ["browser", "terminal"] {
                    pack_std_profile(&apps.join(app), app, false, None, &mut packed_files,
                                     app == "browser");
                    packed += 1;
                }
            }
            packed_files.push(("v8-engine.orbimg".into(), bytes));
            packed += 1;
            if let Some(Smoke::Desktop(_, archive)) = smoke {
                packed_files.push(telegram_bundle(&root, archive, true));
                packed += 1;
                "orbita-desktop-pkg.img"
            } else if probe {
                "orbita-v8-probe-pkg.img"
            } else {
                "orbita-v8-browser-pkg.img"
            }
        }
        Some(Smoke::Elf(archive)) => {
            pack_std(&root.join("apps/elf"), "elf-probe", true, None, &mut packed_files);
            // Only this explicitly requested test image may auto-run a fixture.
            if let Some(path) = archive {
                let file = fs::File::open(path).expect("open trusted ELF fixture");
                let size = file.metadata().expect("ELF fixture metadata").len();
                let bytes = read_elf_fixture(file, size, PROBE_LIMIT).expect("expected a gzip fixture up to 336 MiB");
                packed_files.push(("fixture.tgz".into(), bytes));
            }
            packed += 1;
            "orbita-elf-smoke-pkg.img"
        }
        Some(Smoke::RustStd) => {
            for name in ["std-demo", "std-abort", "std-exit", "std-libraries"] {
                pack_std(&root.join("tests/ports/rust-std"), name, true, Some("orbita-pkg"), &mut packed_files);
                packed += 1;
            }
            "orbita-std-smoke-pkg.img"
        }
        Some(Smoke::RustStdExclusive) => {
            pack_std(&root.join("tests/ports/std-exclusive"), "std-exclusive", true, None, &mut packed_files);
            packed += 1;
            "orbita-std-exclusive-smoke-pkg.img"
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
                pack_linked(name, &elf, true, true, None, &mut packed_files);
                packed += 1;
            }
            "orbita-exit-smoke-pkg.img"
        }
        Some(Smoke::Layout) => {
            let elf = build_app(&root.join("tests/apps/layout-read-probe"));
            pack_linked("layout-read-probe", &elf, false, true, None, &mut packed_files);
            packed += 1;
            "orbita-layout-smoke-pkg.img"
        }
        Some(kind @ (Smoke::Smp | Smoke::Load | Smoke::Workspaces)) => {
            pack_std(&root.join("tests/apps/cpu-probe"), "cpu-probe", false, None, &mut packed_files);
            packed += 1;
            benchmark_image(kind)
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
        Some(kind @ (Smoke::C | Smoke::Cpp | Smoke::Descriptors | Smoke::Mixed)) => {
            let (output, manifests) = port_image(kind);
            for &manifest in manifests {
                pack_port_into(&root.join(manifest), true, &mut packed_files);
                packed += 1;
            }
            output
        }
    };

    // Keep a custom volume separate from stock files and the ESP manifest.
    let image_name = if custom {
        for (name, data) in commands {
            if packed_files.iter().any(|(file, _)| file.eq_ignore_ascii_case(&name)) {
                eprintln!("pack-all: duplicate package {name}");
                std::process::exit(1);
            }
            packed_files.push((name, data));
            packed += 1;
        }
        command_delivery::DISK
    } else {
        image_name
    };

    // Assemble the delivery image: a plain FAT16 volume with every bundle
    // under /pkg. The kernel mounts it read-only (port-1 disk) — the same
    // mechanism works on real hardware with a second partition.
    let pkg_files: Vec<orbita_fs::fat_writer::PkgFile<'_>> = packed_files
        .iter()
        .map(|(name, data)| orbita_fs::fat_writer::PkgFile { name, data })
        .collect();
    let image = orbita_fs::fat_writer::plan_pkg_image(&pkg_files);
    let img_path = root.join("target").join(image_name);
    generated::write_image(&img_path, image.parts()).expect("write orbita-pkg.img");
    // Test-only and one-off packages may coexist in the build directory.
    // Publish only the ordered names actually included in the stock image.
    if !custom && smoke.is_none() {
        let names: Vec<_> = packed_files.iter().map(|(name, _)| name.as_str()).collect();
        write_if_changed(&root.join("target/orbita-pkg.list"), names.join("\n").as_bytes())
            .expect("write stock package list");
    }
    println!(
        "packed {packed} app(s) into {} ({} bytes)",
        img_path.display(),
        image.byte_len()
    );
}

#[cfg(test)]
mod elf_fixture_tests {
    use super::{PROBE_LIMIT, PROFILE_LIMIT, profile_names, read_elf_fixture};

    #[test]
    fn stock_desktop_excludes_the_port_runner_and_browser_hooks() {
        use super::{Smoke::*, dynamic_desktop};
        use std::path::Path;
        let worker = Path::new("v8-engine.orbimg");
        let archive = Path::new("worker.tgz");
        for stock in [None, Some(Mixed), Some(Ui), Some(Workspaces), Some(Browser(worker))] {
            assert!(!dynamic_desktop(stock));
        }
        assert!(dynamic_desktop(Some(Profile("servo", archive))));
        assert!(!dynamic_desktop(Some(Browser(archive))));
        for flag in ["--v8-browser", "--v8-probe"] {
            assert!(super::worker_option(flag, worker).is_some());
            for old in [archive, Path::new("v8-engine.orbpkg"), Path::new("v8-engine")] {
                assert!(super::worker_option(flag, old).is_none());
            }
        }
    }

    #[test]
    fn desktop_requires_two_native_profiles_in_either_order() {
        use super::{Smoke::Desktop, desktop_options, dynamic_desktop};
        use std::path::Path;
        for args in [
            ["--telegram-native", "app.tgz", "--v8-browser", "v8.orbimg"],
            ["--v8-browser", "v8.orbimg", "--telegram-native", "app.tgz"],
        ] {
            let args = args.map(String::from);
            let mode = desktop_options(&args);
            let Some(Desktop(worker, archive)) = mode else { panic!("native desktop") };
            assert_eq!(worker, Path::new("v8.orbimg"));
            assert_eq!(archive, Path::new("app.tgz"));
            assert!(!dynamic_desktop(mode));
        }
        for args in [
            ["--v8-browser", "old.tgz", "--telegram-native", "app.tgz"],
            ["--v8-browser", "v8.orbimg", "--telegram-ready", "app.tgz"],
            ["--v8-browser", "v8.orbimg", "--v8-browser", "app.tgz"],
        ] {
            assert!(desktop_options(&args.map(String::from)).is_none());
        }
    }

    #[test]
    fn native_profile_cannot_accidentally_ship_the_optional_client() {
        let (direct, apps) = super::telegram_delivery(true);
        assert_eq!(apps, ["terminal"]);
        let (legacy, old) = super::telegram_delivery(false);
        assert_ne!(direct, legacy);
        assert_eq!(old, ["elf", "terminal"]);
    }

    #[test]
    fn each_posix_parent_has_exactly_one_non_autorun_wait_child() {
        use super::{Smoke::*, port_image, port_manifest};
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for (kind, want) in [
            (C, &["c-hello", "wait-child"][..]),
            (Cpp, &["cpp-hello", "wait-child"][..]),
            (Descriptors, &["c-hello", "cpp-hello", "wait-child"][..]),
            (Mixed, &["c-hello", "cpp-hello", "setid-hello", "cap-exec",
                      "wait-child", "fork-probe", "exec-probe"][..]),
        ] {
            let (_, manifests) = port_image(kind);
            let names: Vec<_> = manifests.iter().map(|path| {
                let manifest = port_manifest::read(&root.join(path)).unwrap();
                if manifest.name == "wait-child" {
                    assert_eq!(manifest.auto_run, Some(false));
                }
                manifest.name
            }).collect();
            assert_eq!(names, want);
        }
    }

    #[test]
    fn workspace_benchmark_uses_stock_windows_and_a_separate_delivery_image() {
        use super::{Smoke::*, benchmark_image, sdk_demos};
        for profile in [None, Some(Workspaces), Some(Smp)] {
            assert!(sdk_demos(profile).is_empty());
        }
        for profile in [Load, Ui] {
            assert_eq!(sdk_demos(Some(profile)), ["about", "files", "monitor", "settings"]);
        }
        assert_eq!(benchmark_image(Workspaces), "orbita-workspace-smoke-pkg.img");
        assert_eq!(benchmark_image(Load), "orbita-load-smoke-pkg.img");
        assert_eq!(benchmark_image(Smp), "orbita-smp-smoke-pkg.img");
    }

    #[test]
    fn test_profiles_use_catalog_groups_and_separate_safe_output_paths() {
        let catalog = "# ignored debug\nlib-a servo,zed 4 hash url\nlib-b chromium 2 hash url";
        for name in ["", "debug", "lib-a", "ed", "Servo", "../servo", "servo.tgz", "pkg", "none"] {
            assert!(profile_names(name, catalog).is_none());
        }
        for name in ["servo", "zed", "chromium"] {
            assert_eq!(profile_names(name, catalog), Some((
                format!("{name}.tgz"), format!("orbita-{name}-fixture-pkg.img")
            )));
        }
    }

    #[test]
    fn large_image_check_precedes_allocation_and_checks_actual_data() {
        let header = [0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0, 0];
        for limit in [PROFILE_LIMIT, PROBE_LIMIT] {
            for size in [0, 10, 12, limit + 1, u64::MAX] {
                assert!(read_elf_fixture(&header[..], size, limit).is_err());
            }
            assert!(read_elf_fixture(&[0; 11][..], 11, limit).is_err());
            assert_eq!(read_elf_fixture(&header[..], 11, limit).unwrap(), header);
        }
    }

    #[test]
    fn only_probe_can_join_toolchain_and_source_and_read_is_bounded() {
        use std::io::Cursor;
        let mut bytes = Cursor::new([0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let combined = 326_745_481;
        assert!(combined <= PROBE_LIMIT);
        assert!(read_elf_fixture(&mut bytes, combined, PROFILE_LIMIT).is_err());
        assert_eq!(bytes.position(), 0);
        assert!(read_elf_fixture(&mut bytes, 10, PROBE_LIMIT).is_err());
        assert_eq!(bytes.position(), 11);
    }
}
