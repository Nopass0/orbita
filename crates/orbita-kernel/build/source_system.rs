//! Explicit, local desktop system dependency. Only the four reviewed
//! components are staged. The donor's program and resources are excluded.
use orbita_abi::image::command::Directory;
use sha2::{Digest, Sha256};
use std::{env, fs, io::Read, path::{Path, PathBuf}};

const SIZE: usize = 2_381_130;
const PACKAGE: &str = "78826294c06b31c337d7f4f543889aaa5adb0679f198e030b1f6511f43ecea6d";
const FILES: [(&str, &str, usize, &str); 4] = [
    ("ld-linux-x86-64.so.2", "source-ld-orbita", 225576,
     "44ef4855974518de0d724cbb73363d110cae78f959f8167f60d9379aebbac30a"),
    ("libc.so.6", "source-libc", 1995216,
     "f46620555bc36dbc5dbbfc838379a935ddb16bddd8bfb90bb1417ead67651631"),
    ("libffi.so.8", "source-ffi", 47576,
     "0bc1cabe06159a8b23a3770ae6bb344d0ec4dbabc2bfd7325a5af4337e687b17"),
    ("libwayland-client.so.0", "source-wayland", 77192,
     "4d1e71b1e9d5f2e4a7eb366a2ccbafc7d1bf17921915fec7007e05d249012dd1"),
];

fn members(bytes: &[u8]) -> Option<[&[u8]; 4]> {
    if bytes.len() != SIZE || format!("{:x}", Sha256::digest(bytes)) != PACKAGE {
        return None;
    }
    let d = Directory::read(bytes).ok()?;
    if d.program.name != "weston-simple-damage" || d.helpers().len() != 0 || d.resources().len() != 0 {
        return None;
    }
    let mut modules = core::iter::once(d.linker.clone()).chain(d.libraries());
    let mut parts: [&[u8]; 4] = [&[]; 4];
    for ((name, _, len, digest), part) in FILES.into_iter().zip(&mut parts) {
        let module = modules.next()?;
        let data = bytes.get(module.bytes)?;
        if module.name != name || data.len() != len || format!("{:x}", Sha256::digest(data)) != digest {
            return None;
        }
        *part = data;
    }
    modules.next().is_none().then_some(parts)
}

fn input(path: &Path) -> Option<Vec<u8>> {
    if !path.is_absolute() || path.to_str()?.contains(['\r', '\n']) {
        return None;
    }
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() != SIZE as u64 {
        return None;
    }
    let mut bytes = Vec::with_capacity(SIZE + 1);
    fs::File::open(path).ok()?.take((SIZE + 1) as u64).read_to_end(&mut bytes).ok()?;
    (bytes.len() == SIZE).then_some(bytes)
}

pub(super) fn stage(out: &Path) {
    println!("cargo:rerun-if-changed=build/source_system.rs");
    println!("cargo:rerun-if-env-changed=ORBITA_SOURCE_SYSTEM");
    let path = env::var_os("ORBITA_SOURCE_SYSTEM").map(PathBuf::from)
        .expect("desktop-source-window needs ORBITA_SOURCE_SYSTEM pointing to the reviewed local desktop package");
    let bytes = input(&path).expect("expected an absolute ordinary file of the pinned desktop package length");
    println!("cargo:rerun-if-changed={}", path.display());
    let parts = members(&bytes).expect("invalid desktop package or unrecognized system library");
    for ((_, output, _, _), data) in FILES.into_iter().zip(parts) {
        fs::write(out.join(output), data).expect("stage private desktop library");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absent_relative_and_wrong_size_inputs_do_not_select_a_package() {
        for path in ["", "relative", "weston-simple-damage.orbimg", "/"] {
            assert!(input(Path::new(path)).is_none());
        }
        assert!(members(&[]).is_none());
        assert!(members(&vec![0; SIZE]).is_none());
    }

    #[test]
    #[ignore = "requires the local ORBITA_SOURCE_SYSTEM donor"]
    fn reject_changes_to_either_application_or_system_components() {
        let path = PathBuf::from(env::var_os("ORBITA_SOURCE_SYSTEM").unwrap());
        let mut bytes = input(&path).unwrap();
        assert_eq!(members(&bytes).unwrap().iter().map(|m| m.len()).sum::<usize>(), 2_345_560);
        let d = Directory::read(&bytes).unwrap();
        let offsets: Vec<_> = core::iter::once(d.program.bytes.start)
            .chain(core::iter::once(d.linker.bytes.start))
            .chain(d.libraries().map(|m| m.bytes.start)).collect();
        for offset in offsets {
            bytes[offset] ^= 1;
            assert!(members(&bytes).is_none());
            bytes[offset] ^= 1;
        }
        bytes.push(0);
        assert!(members(&bytes).is_none());
    }
}
