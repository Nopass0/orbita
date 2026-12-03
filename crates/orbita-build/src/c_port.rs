//! Freestanding C cross-build backend for x86-64 Orbita ELF applications.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Package-name bound shared by the artifact filename and manifest.
const MAX_NAME_BYTES: usize = 32;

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
    if !valid_name(name) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid C package name",
        ));
    }
    if source.extension().and_then(|s| s.to_str()) != Some("c") || !source.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a regular .c source file",
        ));
    }
    let source = source.canonicalize()?;
    let sdk = root.join("sdk/c");
    let out_dir = root.join("target/orbita-build/c");
    fs::create_dir_all(&out_dir)?;
    let output = out_dir.join(format!("{name}.elf"));
    let link = out_dir.join("app.ld");
    fs::write(&link, super::linker_script())?;

    let status = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
        .args([
            "-m64",
            "-mno-red-zone",
            "-std=c11",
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
        .arg(sdk.join("runtime.c"))
        .arg(source)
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
}
