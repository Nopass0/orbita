//! Extract a freestanding Image using the same Rust toolchain that built it.
//! The guest uses the AArch64 Image boot protocol and a fixed entry point.
use super::super::{MIB, SESSION_ID, Session, stage_file};
use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::Ordering,
};

pub(super) const IMAGE: &str = "target/orbita-phone-arm64.Image";
const KERNEL: &str = "target/aarch64-unknown-none/release/orbita-handset";

fn validate(header: &[u8; 64], bytes: u64) -> Result<(), String> {
    let size = u64::from_le_bytes(header[16..24].try_into().unwrap());
    if &header[56..60] != b"ARM\x64"
        || header[8..16] != 0x80000u64.to_le_bytes()
        || header[24..32] != 2u64.to_le_bytes()
        || bytes <= 64
        || bytes > size
        || size > 127 * MIB
    {
        return Err("expected a little-endian Orbita ARM64 Image for QEMU virt".into());
    }
    Ok(())
}
pub(super) fn stage(src: &Path, dst: &Path) -> Result<(), String> {
    stage_file(src, dst, 64 * MIB)?;
    let mut f = fs::File::open(dst).map_err(|e| e.to_string())?;
    let mut header = [0u8; 64];
    f.read_exact(&mut header)
        .map_err(|e| format!("short ARM64 image: {e}"))?;
    validate(&header, f.metadata().map_err(|e| e.to_string())?.len())
}

fn objcopy(root: &Path) -> Result<PathBuf, String> {
    let query = |args: &[&str]| -> Result<String, String> {
        let out = Command::new(env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
            .current_dir(root)
            .args(args)
            .output()
            .map_err(|e| format!("cannot locate rustc: {e}"))?;
        if !out.status.success() {
            return Err(format!("rustc {args:?} failed"));
        }
        String::from_utf8(out.stdout).map_err(|_| "non-Unicode Rust installation path".into())
    };
    let version = query(&["-vV"])?;
    let host = version
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .ok_or("rustc host not found")?;
    let base = query(&["--print", "sysroot"])?;
    Ok(Path::new(base.trim_end())
        .join("lib/rustlib")
        .join(host)
        .join("bin")
        .join(format!("rust-objcopy{}", env::consts::EXE_SUFFIX)))
}

pub(crate) fn build() -> Result<(), String> {
    let root = env::current_dir().map_err(|e| e.to_string())?;
    let tool = objcopy(&root)?;
    if !tool.is_file() {
        return Err(format!("missing {}", tool.display()));
    }
    let status = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .current_dir(&root)
        .args(["handset", "--locked", "--target-dir", "target"])
        .status()
        .map_err(|e| format!("cannot run cargo handset: {e}"))?;
    if !status.success() {
        return Err(format!("cargo handset failed: {status}"));
    }
    let temp = Session::create().map_err(|e| e.to_string())?;
    let out = temp.0.join("kernel.Image");
    let status = Command::new(tool)
        .args(["-O", "binary"])
        .arg(root.join(KERNEL))
        .arg(&out)
        .status()
        .map_err(|e| format!("cannot extract phone Image: {e}"))?;
    if !status.success() {
        return Err(format!("rust-objcopy failed: {status}"));
    }
    let final_path = root.join(IMAGE);
    let pending = final_path.with_extension(format!(
        "{}.{}.new",
        std::process::id(),
        SESSION_ID.fetch_add(1, Ordering::Relaxed)
    ));
    stage(&out, &pending)?;
    fs::rename(&pending, &final_path).map_err(|e| format!("cannot publish ARM64 Image: {e}"))?;
    println!("image={}", final_path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checks_machine_layout_before_launching() {
        let mut header = [0; 64];
        header[8..16].copy_from_slice(&0x80000u64.to_le_bytes());
        header[16..24].copy_from_slice(&(32 * MIB).to_le_bytes());
        header[24..32].copy_from_slice(&2u64.to_le_bytes());
        header[56..60].copy_from_slice(b"ARM\x64");
        assert!(validate(&header, 18 * MIB).is_ok());
        for index in [8, 19, 24, 56] {
            let mut bad = header;
            bad[index] = if index == 19 { 0x80 } else { 1 };
            assert!(validate(&bad, 18 * MIB).is_err());
        }
        assert!(validate(&header, 64).is_err());
        assert!(validate(&header, 33 * MIB).is_err());
    }
}
