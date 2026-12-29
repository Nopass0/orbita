//! Stage an explicit base and optionally the three pinned dlopen modules.
//! The donor's program and resources are excluded.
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

const RUNTIME: [(&str, &str, usize, &str); 3] = [
    ("libgcc_s.so.1.orbimg", "source-gcc", 182856,
     "c20868c46cbf18d613b972c889c75c1efb059edcd07399c33fff4d2e57569d29"),
    ("libpthread.so.0.orbimg", "source-pthread", 14408,
     "9944f6b3c862962dfe1dfffb364a0f4ed185562182695e1f31f1b20574d4dff6"),
    ("libxkbcommon.so.0.orbimg", "source-xkbcommon", 301760,
     "71751af41200831b41353c00daf04c320fbd40a070725030dba6c2d10593b7f2"),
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

// A production USB build may already have the canonical archive of
// desktop system libraries. Bind the entire archive to the existing lock
// before using offsets. No tape headers, paths or code are interpreted.
#[cfg(feature = "desktop-usb-files")]
const ARCHIVE_SIZE: usize = 51_363_840;
#[cfg(feature = "desktop-usb-files")]
const ARCHIVE_LOCK: &str = include_str!("../../orbita-linux-abi/profiles/source-desktop.lock");
#[cfg(feature = "desktop-usb-files")]
const SLOTS: [usize; 4] = [9_379_328, 15_019_520, 20_651_520, 44_765_184];

#[cfg(feature = "desktop-usb-files")]
fn archive_slots(bytes: &mut [u8]) -> Option<[&[u8]; 4]> {
    // source_module reserves the stock slot for the same linker. Only
    // the checked zero padding and the native v3 size field differ. The
    // extracted module must match the original donor's digest exactly.
    const LINKER_SLOT: usize = 225_672;
    const LINKER_HASH: &str = "1a2ed8bc27a47595bbef52291de4154a03905609d07647c4a64580517724f2f0";
    let linker = bytes.get_mut(SLOTS[0]..SLOTS[0] + LINKER_SLOT)?;
    let size = FILES[0].2;
    if !linker.starts_with(b"ORBIMG\x03\x01")
        || linker.get(36..40)? != (LINKER_SLOT as u32).to_le_bytes()
        || linker.get(size..)?.iter().any(|&v| v != 0)
        || format!("{:x}", Sha256::digest(&*linker)) != LINKER_HASH
    {
        return None;
    }
    linker.get_mut(36..40)?.copy_from_slice(&(size as u32).to_le_bytes());
    let mut parts: [&[u8]; 4] = [&[]; 4];
    for ((offset, (_, _, len, digest)), part) in SLOTS.into_iter().zip(FILES).zip(&mut parts) {
        let data = bytes.get(offset..offset + len)?;
        if format!("{:x}", Sha256::digest(data)) != digest {
            return None;
        }
        *part = data;
    }
    Some(parts)
}

fn selected(bytes: &mut [u8]) -> Option<[&[u8]; 4]> {
    #[cfg(feature = "desktop-usb-files")]
    if bytes.len() == ARCHIVE_SIZE {
        let id = format!("{} {:x}", bytes.len(), Sha256::digest(&*bytes));
        if id != ARCHIVE_LOCK.trim() {
            return None;
        }
        return archive_slots(bytes);
    }
    members(bytes)
}

fn permitted_size(size: usize) -> bool {
    #[cfg(feature = "desktop-usb-files")]
    if size == ARCHIVE_SIZE {
        return true;
    }
    size == SIZE
}

fn input(path: &Path) -> Option<Vec<u8>> {
    bounded_file(path, permitted_size)
}

fn bounded_file(path: &Path, permitted: impl FnOnce(usize) -> bool) -> Option<Vec<u8>> {
    if !path.is_absolute() || path.to_str()?.contains(['\r', '\n']) {
        return None;
    }
    let meta = fs::symlink_metadata(path).ok()?;
    let size = usize::try_from(meta.len()).ok()?;
    if !meta.is_file() || !permitted(size) {
        return None;
    }
    let mut bytes = Vec::with_capacity(size + 1);
    fs::File::open(path).ok()?.take((size + 1) as u64).read_to_end(&mut bytes).ok()?;
    (bytes.len() == size).then_some(bytes)
}

fn runtime(root: &Path) -> Option<[Vec<u8>; 3]> {
    if !root.is_absolute() || !fs::symlink_metadata(root).ok()?.is_dir() {
        return None;
    }
    let mut parts: [Vec<u8>; 3] = Default::default();
    for ((filename, _, len, digest), slot) in RUNTIME.into_iter().zip(&mut parts) {
        let path = root.join(filename);
        let data = bounded_file(&path, |size| size == len)?;
        if format!("{:x}", Sha256::digest(&data)) != digest {
            return None;
        }
        println!("cargo:rerun-if-changed={}", path.display());
        *slot = data;
    }
    Some(parts)
}

fn stage_runtime(out: &Path, root: Option<&Path>) {
    // Empty files replace stale Cargo outputs when the profile is removed.
    let parts = root.map(|dir| runtime(dir).expect("invalid ORBITA_SOURCE_EXTRA runtime modules"))
        .unwrap_or_default();
    for ((_, name, _, _), data) in RUNTIME.into_iter().zip(parts) {
        fs::write(out.join(name), data).expect("stage private runtime module");
    }
}

// Called only after selected() authenticated the full system volume. No
// supplementary application can supply a replacement for these two modules.
#[cfg(feature = "desktop-usb-tools")]
fn tool_runtime(archive: &[u8]) -> Option<[&[u8]; 2]> {
    if archive.len() != ARCHIVE_SIZE {
        return None;
    }
    let dl = archive.get(19_011_584..19_011_584 + 14_408)?;
    let math = archive.get(37_644_288..37_644_288 + 977_112)?;
    if format!("{:x}", Sha256::digest(dl))
        != "80372b629d20237615f8fff8a503331dbe2e64f8a5f04ba755e80d1e6a5c437f"
        || format!("{:x}", Sha256::digest(math))
            != "a9e4785bb1e4124daf0c36b68256beafd228d5d7a9b43fbc93b374788929e07d"
    {
        return None;
    }
    Some([dl, math])
}

pub(super) fn stage(out: &Path) {
    println!("cargo:rerun-if-changed=build/source_system.rs");
    #[cfg(feature = "desktop-usb-files")]
    println!("cargo:rerun-if-changed=../orbita-linux-abi/profiles/source-desktop.lock");
    println!("cargo:rerun-if-env-changed=ORBITA_SOURCE_SYSTEM");
    println!("cargo:rerun-if-env-changed=ORBITA_SOURCE_EXTRA");
    let extra = env::var_os("ORBITA_SOURCE_EXTRA").map(PathBuf::from);
    stage_runtime(out, extra.as_deref());
    let path = env::var_os("ORBITA_SOURCE_SYSTEM").map(PathBuf::from)
        .expect("desktop-source-window needs ORBITA_SOURCE_SYSTEM pointing to the reviewed local desktop package");
    let mut bytes = input(&path).expect("expected an absolute ordinary file of the pinned desktop package length");
    println!("cargo:rerun-if-changed={}", path.display());
    let parts = selected(&mut bytes).expect("invalid desktop package or unrecognized system library");
    for ((_, output, _, _), data) in FILES.into_iter().zip(parts) {
        fs::write(out.join(output), data).expect("stage private desktop library");
    }
    #[cfg(feature = "desktop-usb-tools")]
    {
        assert!(extra.is_some(), "secondary executable requires the reviewed runtime");
        let [dl, math] = tool_runtime(&bytes).expect("secondary executable requires the full system archive");
        fs::write(out.join("source-dl"), dl).expect("stage system dynamic linking module");
        fs::write(out.join("source-math"), math).expect("stage system math module");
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
        assert!(permitted_size(SIZE));
        assert_eq!(permitted_size(51_363_840), cfg!(feature = "desktop-usb-files"));
        for n in [SIZE - 1, SIZE + 1, 51_363_839, 51_363_841, usize::MAX] {
            assert!(!permitted_size(n));
        }
        assert!(selected(&mut []).is_none());
        assert!(members(&vec![0; SIZE]).is_none());
    }

    #[cfg(feature = "desktop-usb-files")]
    #[test]
    #[ignore = "requires the reviewed full ORBITA_SOURCE_ARCHIVE and the Weston donor"]
    fn only_the_pinned_archive_can_supply_the_same_four_components() {
        let donor = PathBuf::from(env::var_os("ORBITA_SOURCE_SYSTEM").unwrap());
        let archive = PathBuf::from(env::var_os("ORBITA_SOURCE_ARCHIVE").unwrap());
        let original = input(&donor).unwrap();
        let mut bytes = input(&archive).unwrap();
        assert_eq!(bytes.len(), ARCHIVE_SIZE);
        for offset in [0, ARCHIVE_SIZE - 1] {
            bytes[offset] ^= 1;
            assert!(selected(&mut bytes).is_none());
            bytes[offset] ^= 1;
        }
        // Test the independent slot checks in addition to the archive hash.
        let field = SLOTS[0] + 36;
        for offset in [field, SLOTS[0] + 225_575, SLOTS[0] + 225_576, SLOTS[1], SLOTS[2], SLOTS[3]] {
            bytes[offset] ^= 1;
            assert!(archive_slots(&mut bytes).is_none());
            bytes[offset] ^= 1;
            bytes[field..field + 4].copy_from_slice(&225_672u32.to_le_bytes());
        }
        assert!(selected(&mut bytes[..ARCHIVE_SIZE - 1]).is_none());
        let actual = selected(&mut bytes).unwrap();
        for (a, b) in actual.into_iter().zip(members(&original).unwrap()) {
            assert!(a == b);
        }
    }

    #[test]
    fn runtime_rejects_missing_and_relative_inputs() {
        for root in ["", "relative", "/dev/null", "/"] {
            assert!(runtime(Path::new(root)).is_none());
        }
    }

    #[test]
    #[ignore = "requires ORBITA_SOURCE_EXTRA with the three pinned modules"]
    fn changing_or_removing_the_profile_cannot_reuse_staged_dependencies() {
        let source = PathBuf::from(env::var_os("ORBITA_SOURCE_EXTRA").unwrap());
        let tmp = env::temp_dir().join(format!("orbita-source-runtime-{}", std::process::id()));
        fs::create_dir(&tmp).unwrap();
        stage_runtime(&tmp, Some(&source));
        for (input, output, size, _) in RUNTIME {
            let data = fs::read(tmp.join(output)).unwrap();
            assert_eq!(data.len(), size);
            fs::write(tmp.join(input), data).unwrap();
        }
        assert!(runtime(&tmp).is_some());
        for (input, _, _, _) in RUNTIME {
            let path = tmp.join(input);
            let mut data = fs::read(&path).unwrap();
            data[0] ^= 1;
            fs::write(&path, &data).unwrap();
            assert!(runtime(&tmp).is_none());
            fs::write(&path, &data[1..]).unwrap();
            assert!(runtime(&tmp).is_none());
            data[0] ^= 1;
            fs::write(&path, data).unwrap();
        }
        stage_runtime(&tmp, None);
        for (_, output, _, _) in RUNTIME {
            assert_eq!(fs::metadata(tmp.join(output)).unwrap().len(), 0);
        }
        fs::remove_dir_all(tmp).unwrap();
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
