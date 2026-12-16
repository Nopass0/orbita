//! Freestanding C-family cross-build backend for x86-64 Orbita ELF applications.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Package-name bound shared by the artifact filename and manifest.
const MAX_NAME_BYTES: usize = 32;

/// Target the guest baseline, regardless of the host compiler's defaults.
/// Some Linux toolchains default to x86-64-v3; the current QEMU profile
/// and Orbita's syscall context do not support AVX.
const X86_64_BASELINE: [&str; 5] = ["-m64", "-march=x86-64", "-mtune=generic", "-mno-avx", "-mno-red-zone"];

/// Shared sources linked by both freestanding frontends.
const SDK_UNITS: &str = include_str!("../../../sdk/c/sources.txt");

/// Add C-family process termination without changing the Rust std CRT inputs.
fn c_units() -> impl Iterator<Item = &'static str> {
    SDK_UNITS.lines().chain(["exit_handlers.c"])
}

/// Produces separate page-aligned RX and RW load segments for C/C++.
/// The C error slot needs writable BSS. Keep the shared Rust script unchanged;
/// this describes ELF permissions only, not kernel mapping enforcement.
fn linker_script() -> String {
    let start = super::APP_BASE;
    format!(r"ENTRY(orb_main)
PHDRS {{
    code PT_LOAD FLAGS(5);
    data PT_LOAD FLAGS(6);
}}
SECTIONS {{
    . = 0x{start:x};
    .text : {{ *(.text .text.*) }} :code
    .rodata : {{ *(.rodata .rodata.*) }} :code
    . = ALIGN(0x1000);
    .init_array : {{
        __init_array_start = .;
        *(.init_array .init_array.*)
        __init_array_end = .;
    }} :data
    .data : {{ *(.data .data.*) }} :data
    .bss (NOLOAD) : {{ *(.bss .bss.*) *(COMMON) }} :data
    /DISCARD/ : {{ *(.eh_frame*) *(.note*) *(.comment*) }}
}}
")
}

/// Remove Windows' verbatim prefix so C/C++ drivers and their `#include`
/// resolution see ordinary absolute paths.
fn plain_absolute(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => path,
    }
}

/// Returns whether `name` is a bounded ASCII package identifier. The
/// first character must be lowercase; later characters may also be digits,
/// underscores, or hyphens. For example, `demo-c` is valid.
pub(super) fn valid_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    name.len() <= MAX_NAME_BYTES
        && matches!(bytes.next(), Some(b'a'..=b'z'))
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

/// Compiles the application `source` and C SDK under `root` into a static
/// x86-64 ELF named `name`. Returns its path; invalid names, missing
/// files, unavailable tools and compilation/link failures are propagated.
pub(super) fn build(root: &Path, name: &str, source: &Path) -> io::Result<PathBuf> {
    build_c_port(root, name, std::slice::from_ref(&source.to_path_buf()), false)
}

pub(super) fn build_c_port(root: &Path, name: &str, sources: &[PathBuf], modern: bool) -> io::Result<PathBuf> {
    if !valid_name(name) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid C package name",
        ));
    }
    if sources.is_empty() || sources.iter().any(|source|
        source.extension().and_then(|s| s.to_str()) != Some("c") || !source.is_file()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a regular .c source file",
        ));
    }
    let sources = sources.iter().map(|source| source.canonicalize().map(plain_absolute))
        .collect::<io::Result<Vec<_>>>()?;
    let sdk = root.join("sdk/c");
    let out_dir = root.join("target/orbita-build/c");
    fs::create_dir_all(&out_dir)?;
    let output = out_dir.join(format!("{name}.elf"));
    let link = out_dir.join("app.ld");
    fs::write(&link, linker_script())?;

    let status = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
        .args(X86_64_BASELINE)
        .args([
            if modern { "-std=c23" } else { "-std=c11" },
            "-DORBITA_C_START_ATEXIT",
            "-O2",
            "-ffreestanding",
            "-fno-stack-protector",
            "-fno-asynchronous-unwind-tables",
            "-fno-pic",
            "-fno-pie",
            "-nostdlib",
            "-static",
            "-no-pie",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-Wl,--build-id=none",
            "-I",
        ])
        .arg(sdk.join("include"))
        .arg("-Xlinker")
        .arg("-T")
        .arg("-Xlinker")
        .arg(&link)
        .args(c_units().map(|unit| sdk.join(unit)))
        .args(sources)
        .arg("-o")
        .arg(&output)
        .status()?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "C compiler/linker failed: {status}"
        )));
    }
    Ok(output)
}

/// Compiles and links one freestanding C++17 source with the existing C SDK.
///
/// `root` holds the trusted SDK, `name` is the artifact name and `source`
/// is one regular .cc/.cpp/.cxx file. `CC` compiles the C shim and `CXX`
/// compiles/links the C++ source, both without shell expansion. Returns a
/// static SysV ELF, or an input, tool or compilation error. No host libc,
/// C++ standard library, exceptions, RTTI, or static-initialization runtime.
pub(super) fn build_cpp(root: &Path, name: &str, source: &Path) -> io::Result<PathBuf> {
    build_cpp_port(root, name, std::slice::from_ref(&source.to_path_buf()), false)
}

pub(super) fn build_cpp_port(root: &Path, name: &str, sources: &[PathBuf], modern: bool) -> io::Result<PathBuf> {
    if !valid_name(name) || sources.is_empty() || sources.iter().any(|source| {
        !matches!(source.extension().and_then(|s| s.to_str()), Some("cc" | "cpp" | "cxx"))
            || !source.is_file()
    }) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid C++ package name or source"));
    }
    let sources = sources.iter().map(|source| source.canonicalize().map(plain_absolute))
        .collect::<io::Result<Vec<_>>>()?;
    let sdk = root.join("sdk/c");
    let cxx = root.join("sdk/cxx/include");
    let out_dir = root.join("target/orbita-build/cpp");
    fs::create_dir_all(&out_dir)?;
    let output = out_dir.join(format!("{name}.elf"));
    let link = out_dir.join(format!("{name}.ld"));
    fs::write(&link, linker_script())?;
    let common = [
        "-O2", "-ffreestanding", "-fno-stack-protector",
        "-fno-asynchronous-unwind-tables", "-fno-pic", "-fno-pie", "-Wall", "-Wextra", "-Werror",
    ];
    let mut objects = Vec::new();
    let runtime = root.join("sdk/cxx/src/new.cc");
    if runtime.is_file() {
        let object = out_dir.join(format!("{name}-new.o"));
        let status = Command::new(std::env::var_os("CXX").unwrap_or_else(|| "c++".into()))
            .args(X86_64_BASELINE).args(common).args([
                "-std=c++17", "-fno-exceptions", "-fno-rtti", "-fno-use-cxa-atexit",
                "-fno-threadsafe-statics", "-c", "-I",
            ])
            .arg(&cxx)
            .arg("-I").arg(sdk.join("include"))
            .arg(&runtime).arg("-o").arg(&object).status()?;
        if !status.success() {
            return Err(io::Error::other(format!("C++ runtime compilation failed: {status}")));
        }
        objects.push(object);
    }
    for unit in c_units() {
        let object = out_dir.join(format!("{name}-{unit}.o"));
        let status = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
            .args(X86_64_BASELINE).args(common).args(["-std=c11", "-DORBITA_C_START_ATEXIT", "-c", "-I"]).arg(sdk.join("include"))
            .arg(sdk.join(unit)).arg("-o").arg(&object).status()?;
        if !status.success() {
            return Err(io::Error::other(format!("C SDK {unit} compilation failed: {status}")));
        }
        objects.push(object);
    }
    let status = Command::new(std::env::var_os("CXX").unwrap_or_else(|| "c++".into()))
        .args(X86_64_BASELINE)
        .args(common)
        .args([if modern { "-std=c++23" } else { "-std=c++17" },
            "-fno-exceptions", "-fno-rtti", "-fno-use-cxa-atexit", "-fno-threadsafe-statics", "-nostdlib", "-static", "-no-pie", "-Wl,--build-id=none",
            "-I"])
        .arg(&cxx)
        .arg("-I")
        .arg(sdk.join("include"))
        .args(["-Xlinker", "-T", "-Xlinker"]).arg(&link)
        .args(objects).args(sources).arg("-o").arg(&output).status()?;
    if !status.success() {
        return Err(io::Error::other(format!("C++ compilation/link failed: {status}")));
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_safe_package_names_only() {
        assert!(valid_name("hello-c99"));
        assert!(valid_name("orb_sdk"));
        for name in [
            "",
            "../bad",
            "name/part",
            "Élan",
            "-flag",
            "a\nb",
            "Upper",
            "a.b",
        ] {
            assert!(!valid_name(name), "{name:?}");
        }
        assert!(!valid_name(&"x".repeat(33)));
    }

    #[test]
    fn verbatim_windows_prefix_is_removed_for_c_drivers() {
        assert_eq!(
            plain_absolute(PathBuf::from(r"\\?\C:\work\hello.c")),
            PathBuf::from(r"C:\work\hello.c")
        );
        assert_eq!(plain_absolute(PathBuf::from(r"C:\work\hello.c")), PathBuf::from(r"C:\work\hello.c"));
        assert_eq!(plain_absolute(PathBuf::from("/work/hello.c")), PathBuf::from("/work/hello.c"));
    }
}
