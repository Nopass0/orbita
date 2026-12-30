//! Host-side application build & packaging tool for Orbita OS.
//!
//! Subcommands:
//! - `orbita-build import-linux ROOT FILE NEW.orbimg [--helper /opt/NAME/FILE] [--dlopen SONAME] [--private-library /opt/NAME/PATH] [--resources /path ...]` — link a command and its private files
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
//! - `orbita-build pack-all --native-samples` — add the two pinned x64 consoles to /pkg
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
mod v8_stock;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use generated::write_if_changed;

/// Fixed load base for v1 applications (identity-mapped ring-0 images).
const APP_BASE: u64 = 0x1000_0000;
/// ORBEXEC container constants (must match `orbita-process`).
const ORBEXEC_MAGIC: [u8; 8] = *b"ORBEXEC\0";
const ORBEXEC_API_VERSION: u32 = 1;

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
        Some("import-linux") if args.len() >= 4 => {
            linux_command::prepare(
                Path::new(&args[1]),
                Path::new(&args[2]),
                Path::new(&args[3]),
                &args[4..],
            )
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
        Some("pack-all") if args[1..].iter().any(|s| matches!(s.as_str(), "--commands" | "--native-samples")) => {
            let selection = command_delivery::selection(&args[1..]).unwrap_or_else(|e| {
                eprintln!("pack-all: {e}");
                std::process::exit(2);
            });
            let images = selection.images(&workspace_root()).unwrap_or_else(|e| {
                eprintln!("pack-all: {e}");
                std::process::exit(1);
            });
            pack_all(selection.smoke, Some(images));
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
        Some("pack-all") if args.len() == 3 && args[1] == "--telegram-native" => {
            cmd_pack_all(Some(Smoke::Telegram(Path::new(&args[2]))));
        }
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
            eprintln!("usage: orbita-build <prepare-telegram ARCHIVE.tgz NEW.ready | verify FILE... | import FILE NEW.orbimg | import-linux ROOT FILE NEW.orbimg [--helper /opt/NAME/FILE] [--dlopen SONAME] [--private-library /opt/NAME/PATH] [--resources /path ...] | repack OLD NEW | new-ui <name> | new <name> | pack <dir> | pack-std <dir> <bin> | pack-c <name> <source.c> | pack-port <manifest.orbport> | pack-all [--commands DIR] [--native-samples] [--c-smoke|--cpp-smoke|--fd-smoke|--mixed-smoke|--v8-probe WORKER.orbimg|--v8-browser WORKER.orbimg [--telegram-native ARCHIVE.tgz]|--telegram-native ARCHIVE.tgz|--std-smoke|--std-exclusive-smoke|--terminal-smoke|--layout-smoke|--exit-smoke|--ui-smoke|--smp-smoke|--load-smoke|--workspace-smoke]>");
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
    publish_image(name, auto, ring3, &image, extra, output_subdir, collected);
}

/// Check the same native format used at launch, plus the std linker contract.
/// In particular, a valid classic SDK image cannot take the place of a std app.
fn check_std_image(bytes: &[u8]) -> Result<(), &'static str> {
    let image = orbita_sdk::package::Image::parse(bytes).map_err(|_| "invalid std ORBIMG")?;
    let mut ranges = image.regions();
    let (Some(code), Some(data), Some(heap), None) =
        (ranges.next(), ranges.next(), ranges.next(), ranges.next())
    else {
        return Err("expected std code, data and heap");
    };
    if code.address != APP_BASE
        || code.flags != 5
        || code.data.len() != code.size
        || code.size % 4096 != 0
        || data.address != APP_BASE + code.size as u64
        || data.flags != 6
        || data.data.is_empty()
        || !heap.heap
    {
        return Err("invalid std memory layout");
    }
    Ok(())
}

fn publish_image(
    name: &str,
    auto: bool,
    ring3: bool,
    image: &[u8],
    extra: &str,
    output_subdir: Option<&str>,
    collected: &mut Vec<(String, Vec<u8>)>,
) {
    let bundle = build_orbexec(name, auto, ring3, image, extra);
    if let Some(subdir) = output_subdir {
        let out_dir = workspace_root().join("target").join(subdir);
        fs::create_dir_all(&out_dir).expect("mkdir package output");
        write_if_changed(&out_dir.join(format!("{name}.orbpkg")), &bundle).expect("write orbpkg");
    }
    println!("packed {name} (image {} bytes, bundle {} bytes)", image.len(), bundle.len());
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
    let output = target.join(format!("{name}-{}.orbimg", std::process::id()));
    let mut python = python_host::command().unwrap_or_else(|message| {
        eprintln!("pack-std: {message}");
        std::process::exit(1);
    });
    python.arg(root.join("scripts/build-std-app.py"));
    if native_browser {
        python.arg("--native-browser");
    }
    let status = python.arg(dir.join("Cargo.toml")).arg(name).arg(&output).status().expect("start Python for pack-std");
    if !status.success() { std::process::exit(1); }
    let payload = fs::read(&output).expect("read native std image");
    fs::remove_file(output).expect("remove transient std copy");
    if let Err(reason) = check_std_image(&payload) {
        eprintln!("pack-std: {name}: {reason}");
        std::process::exit(1);
    }
    publish_image(name, auto, true, &payload, "", output_subdir, collected);
}

/// Optional trusted fixture for a separate delivery image.
#[derive(Clone, Copy)]
enum Smoke<'a> {
    V8(&'a Path),
    Browser(&'a Path),
    Desktop(&'a Path, &'a Path),
    Telegram(&'a Path),
    Ui,
    C,
    Cpp,
    Descriptors,
    Mixed,
    RustStd,
    RustStdExclusive,
    Terminal,
    Smp,
    Load,
    Workspaces,
    Layout,
    ExitHandlers,
}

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

fn telegram_bundle(root: &Path, path: &Path) -> (String, Vec<u8>) {
    let bytes = ready::prepare(root, path).unwrap_or_else(|error| {
        eprintln!("prepared desktop: {error}");
        std::process::exit(1);
    });
    ("telegram.ready".into(), bytes)
}

const TELEGRAM_APPS: &[&str] = &["terminal"];

fn is_native_worker(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "orbimg")
}

/// Packs the regular Rust applications and any explicitly selected smoke
/// fixtures. Descriptors bundles the C and C++ probes and their wait child.
/// Mixed adds the normal Rust packages, fork and exec fixtures.
/// Terminal and Layout emit only their own fixtures.
fn cmd_pack_all(smoke: Option<Smoke<'_>>) {
    pack_all(smoke, None);
}

fn pack_all(smoke: Option<Smoke<'_>>, commands: Option<command_delivery::Images>) {
    let custom = commands.is_some();
    let root = workspace_root();
    // Fail before repacking the desktop if the required engine is absent.
    // Small single-purpose smoke disks keep their exact fixture inventories.
    let stock = if smoke.is_none() {
        Some(v8_stock::stock(&root).unwrap_or_else(|e| {
            eprintln!("pack-all: {e}");
            std::process::exit(1);
        }))
    } else {
        None
    };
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

    let native_worker = matches!(smoke, Some(Smoke::Browser(_) | Smoke::V8(_) | Smoke::Desktop(..)));
    // A previous checkout might still have the obsolete source directory.
    candidates.retain(|dir| dir != &apps.join("elf"));

    let demos = root.join("examples/sdk-demos");
    for name in sdk_demos(smoke) {
        candidates.push(demos.join(name));
    }

    // Directory enumeration order is unspecified. Keep the FAT layout stable
    // across runs so an unchanged Live build can reuse its embedded volume.
    candidates.sort();
    let mut packed = 0usize;
    let mut packed_files: Vec<(String, Vec<u8>)> = Vec::new();
    // These reduced images exercise the GUI terminal on a fresh disk.
    if matches!(smoke, Some(Smoke::Smp | Smoke::Terminal | Smoke::Layout)) {
        pack_std(&root.join("apps/terminal"), "terminal", false, None, &mut packed_files);
        packed += 1;
    }
    if !matches!(smoke, Some(Smoke::V8(_) | Smoke::Telegram(_) | Smoke::Descriptors | Smoke::Terminal | Smoke::Smp | Smoke::Layout | Smoke::ExitHandlers | Smoke::RustStdExclusive)) {
        for dir in candidates {
            // Neither the workspace benchmark nor the individual demo
            // binaries should overwrite the installed stock package directory.
            let separate = matches!(smoke, Some(Smoke::Workspaces)) || dir.starts_with(&demos);
            if dir == apps.join("browser") {
                let output = (!custom && !separate && !native_worker).then_some("orbita-pkg");
                pack_std_profile(&dir, "browser", false, output, &mut packed_files, true);
            } else {
                pack_one_into(&dir, (!custom && !separate).then_some("orbita-pkg"), &mut packed_files);
            }
            packed += 1;
        }
    }

    let image_name = match smoke {
        None => {
            let worker = stock.expect("resolved stock worker");
            if !custom {
                let dst = root.join("target/orbita-pkg/v8-engine.orbimg");
                generated::write_image(&dst, std::iter::once(worker.as_slice()))
                    .expect("write stock browser engine");
            }
            packed_files.push(("v8-engine.orbimg".into(), worker));
            packed += 1;
            "orbita-pkg.img"
        }
        Some(Smoke::Telegram(path)) => {
            packed_files.push(telegram_bundle(&root, path));
            for &app in TELEGRAM_APPS {
                pack_std(&apps.join(app), app, false, None, &mut packed_files);
                packed += 1;
            }
            "orbita-telegram-native-pkg.img"
        }
        Some(Smoke::Ui) => {
            pack_std(&root.join("sdk/ui-template"), "orbit-note", false, Some("orbita-pkg"), &mut packed_files);
            packed += 1;
            "orbita-ui-smoke-pkg.img"
        }
        Some(Smoke::Browser(path) | Smoke::V8(path) | Smoke::Desktop(path, _)) => {
            let bytes = v8_probe::native(path).and_then(|bytes| {
                if !matches!(smoke, Some(Smoke::V8(_))) {
                    v8_stock::require_stock_protocols(&bytes)?;
                }
                Ok(bytes)
            }).unwrap_or_else(|error| {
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
                packed_files.push(telegram_bundle(&root, archive));
                packed += 1;
                "orbita-desktop-pkg.img"
            } else if probe {
                "orbita-v8-probe-pkg.img"
            } else {
                "orbita-v8-browser-pkg.img"
            }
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
    let image_name = if let Some(commands) = commands {
        for (name, data) in commands.files {
            if packed_files.iter().any(|(file, _)| file.eq_ignore_ascii_case(&name)) {
                eprintln!("pack-all: duplicate package {name}");
                std::process::exit(1);
            }
            packed_files.push((name, data));
            packed += 1;
        }
        commands.disk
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
mod delivery_tests {
    use std::path::Path;

    #[test]
    fn std_packer_accepts_only_the_linkers_three_native_regions() {
        let mut image = b"ORBIMG\x01\x01".to_vec();
        for word in [
            16u32, 3, 0, 4096, 4096, 5, 4096, 1, 33, 6, 3 << 20, 0, 4 << 20, 6,
        ] {
            image.extend_from_slice(&word.to_le_bytes());
        }
        image.resize(64 + 4096 + 1, 0);
        super::check_std_image(&image).unwrap();
        let bundle = super::build_orbexec("example", false, true, &image, "");
        assert!(bundle.ends_with(&image));
        for (offset, wrong) in [(12, 2u32), (24, 8192), (28, 7), (32, 8192), (44, 4), (60, 5)] {
            let mut bad = image.clone();
            bad[offset..offset + 4].copy_from_slice(&wrong.to_le_bytes());
            assert!(super::check_std_image(&bad).is_err());
        }
        assert!(super::check_std_image(&image[..image.len() - 1]).is_err());
        image[..4].copy_from_slice(b"\x7fELF");
        assert!(super::check_std_image(&image).is_err());
    }

    #[test]
    fn v8_delivery_requires_a_direct_worker() {
        let worker = Path::new("v8-engine.orbimg");
        let archive = Path::new("worker.tgz");
        for flag in ["--v8-browser", "--v8-probe"] {
            assert!(super::worker_option(flag, worker).is_some());
            for old in [archive, Path::new("v8-engine.orbpkg"), Path::new("v8-engine")] {
                assert!(super::worker_option(flag, old).is_none());
            }
        }
    }

    #[test]
    fn desktop_requires_two_native_profiles_in_either_order() {
        use super::{Smoke::Desktop, desktop_options};
        for args in [
            ["--telegram-native", "app.tgz", "--v8-browser", "v8.orbimg"],
            ["--v8-browser", "v8.orbimg", "--telegram-native", "app.tgz"],
        ] {
            let args = args.map(String::from);
            let mode = desktop_options(&args);
            let Some(Desktop(worker, archive)) = mode else { panic!("native desktop") };
            assert_eq!(worker, Path::new("v8.orbimg"));
            assert_eq!(archive, Path::new("app.tgz"));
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
        assert_eq!(super::TELEGRAM_APPS, ["terminal"]);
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
}
