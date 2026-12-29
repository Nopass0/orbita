//! Immutable system volume for explicit desktop launches. This volume is
//! never the login volume, never mirrored, and has no public mutable handle.
//! Opening a dependency always rechecks its complete, exact pinned version.
use super::{Arc, C_LIBRARY, LOADER, Pin, Sha256, Digest, UNAVAILABLE, catalog};
use crate::prelude::*;
use orbita_fs::{BlockSize, FileSource, FsCapabilities, FsError, InodePermissions, MemoryVolume, VolumeId};

const CLIENT: u16 = 1 << 13;
const FFI: u16 = 1 << 12;
const READ: InodePermissions = InodePermissions(0o444);

struct Module(&'static [u8]);

impl FileSource for Module {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        let mut data = Vec::new();
        data.try_reserve_exact(self.0.len()).map_err(|_| FsError::NoSpace)?;
        data.extend_from_slice(self.0);
        Ok(Arc::new(data))
    }
}

/// A private OrbitaFS volume of four deferred system files. Only the bundled
/// immutable source is accepted. No application pathname selects a module.
pub struct SourceSystem(MemoryVolume);

impl SourceSystem {
    /// Register the packaged bytes by length, without executing a reader,
    /// loading a dependency or taking a reference to any user's workspace.
    /// Every referenced component is authenticated on actual admission.
    pub fn new(
        linker: &'static [u8], libc: &'static [u8], ffi: &'static [u8], wayland: &'static [u8],
    ) -> Result<Self, &'static str> {
        let mut volume = MemoryVolume::new(
            VolumeId(0x0b17_af51_0627), BlockSize(4096), 1024,
            FsCapabilities { block_size: BlockSize(4096), features: &[] },
        );
        volume.create_dir_all("/system/lib/x86-64").map_err(|_| UNAVAILABLE)?;
        let mut extras = catalog::required(1 | CLIENT)?;
        let pins = [
            &LOADER, &C_LIBRARY, &extras.next().ok_or(UNAVAILABLE)?.pin,
            &extras.next().ok_or(UNAVAILABLE)?.pin,
        ];
        if extras.next().is_some() {
            return Err(UNAVAILABLE);
        }
        for (pin, bytes) in pins.into_iter().zip([linker, libc, ffi, wayland]) {
            if bytes.len() != pin.len {
                return Err(UNAVAILABLE);
            }
            volume.install_source(pin.path, pin.len, Arc::new(Module(bytes))).map_err(|_| UNAVAILABLE)?;
            volume.set_permissions_path(pin.path, READ).map_err(|_| UNAVAILABLE)?;
        }
        Ok(Self(volume))
    }

    pub(super) fn supports(&self, imports: u16) -> bool {
        imports & !(1 | FFI | CLIENT) == 0
    }

    pub(super) fn read(&self, pin: &Pin) -> Result<Arc<Vec<u8>>, &'static str> {
        let meta = self.0.metadata_literal_file(pin.path).map_err(|_| UNAVAILABLE)?;
        if meta.uid != 0 || meta.gid != 0 || meta.permissions != READ || meta.size_bytes != pin.len as u64 {
            return Err(UNAVAILABLE);
        }
        let source = self.0.file_source(pin.path).map_err(|_| UNAVAILABLE)?;
        let bytes = source.load().map_err(|_| UNAVAILABLE)?;
        if bytes.len() != pin.len || Sha256::digest(&**bytes)[..] != pin.digest {
            return Err(UNAVAILABLE);
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::System;

    static LOADER_BYTES: [u8; 225576] = [0; 225576];
    static LIBC_BYTES: [u8; 1995216] = [0; 1995216];
    static FFI_BYTES: [u8; 47576] = [0; 47576];
    static CLIENT_BYTES: [u8; 77192] = [0; 77192];

    fn volume() -> SourceSystem {
        SourceSystem::new(&LOADER_BYTES, &LIBC_BYTES, &FFI_BYTES, &CLIENT_BYTES).unwrap()
    }

    #[test]
    fn registration_keeps_bytes_deferred_and_admission_checks_real_pins() {
        let files = volume();
        assert!(SourceSystem::new(&LOADER_BYTES, &LIBC_BYTES, &CLIENT_BYTES, &FFI_BYTES).is_err());
        assert!(SourceSystem::new(&[], &LIBC_BYTES, &FFI_BYTES, &CLIENT_BYTES).is_err());
        let pin = Pin { path: LOADER.path, len: LOADER.len, digest: Sha256::digest(&LOADER_BYTES).into() };
        let bytes = files.read(&pin).unwrap();
        assert!(Arc::ptr_eq(&bytes, &files.read(&pin).unwrap()));
        let weak = Arc::downgrade(&bytes);
        drop(bytes);
        assert!(weak.upgrade().is_none());
        assert!(files.read(&LOADER).is_err());
        for mask in [0, 1, 1 | CLIENT, 1 | CLIENT | FFI, 1 | 2, u16::MAX] {
            assert!(System::desktop(&files, mask).is_err());
        }
    }

    #[test]
    fn authority_never_follows_a_mutable_substitute() {
        let mut files = volume();
        let pin = Pin { path: LOADER.path, len: LOADER.len, digest: Sha256::digest(&LOADER_BYTES).into() };
        assert!(files.read(&pin).is_ok());
        files.0.set_owner_path(pin.path, 1000, 1000).unwrap();
        assert!(files.read(&pin).is_err());
        files.0.set_owner_path(pin.path, 0, 0).unwrap();
        files.0.set_permissions_path(pin.path, InodePermissions(0o644)).unwrap();
        assert!(files.read(&pin).is_err());
        files.0.install_version(pin.path, Arc::new(LOADER_BYTES.to_vec())).unwrap();
        files.0.set_permissions_path(pin.path, READ).unwrap();
        assert!(files.read(&pin).is_err());
    }

    #[test]
    #[ignore = "requires the local ORBITA_SOURCE_SYSTEM donor"]
    fn desktop_checks_the_actual_system_closure_without_a_persistent_disk() {
        use orbita_abi::image::command::Directory;
        use std::io::Read;
        let path = std::env::var_os("ORBITA_SOURCE_SYSTEM").unwrap();
        let mut raw = Vec::new();
        std::fs::File::open(path).unwrap().take(2_381_131).read_to_end(&mut raw).unwrap();
        assert_eq!(raw.len(), 2_381_130);
        // The test fixture stands in for the kernel's static .rodata.
        let raw: &'static [u8] = Box::leak(raw.into_boxed_slice());
        let directory = Directory::read(raw).unwrap();
        let mut libs = directory.libraries().map(|m| &raw[m.bytes]);
        let reader = &raw[directory.linker.bytes.clone()];
        let libc = libs.next().unwrap();
        let ffi = libs.next().unwrap();
        let wayland = libs.next().unwrap();
        assert!(libs.next().is_none());
        let files = SourceSystem::new(reader, libc, ffi, wayland).unwrap();
        let command = System::desktop(&files, 1).unwrap();
        assert_eq!(command.bytes(), LOADER.len + C_LIBRARY.len);
        assert!(command.extra.is_empty());
        assert!(System::desktop(&files, 1 | CLIENT | 2).is_err());
        let window = System::desktop(&files, 1 | CLIENT).unwrap();
        assert_eq!(window.bytes(), 2_345_560);
        assert_eq!(window.extra.len(), 2);
        assert_eq!(&**window.extra[0].1, ffi);
        assert_eq!(&**window.extra[1].1, wayland);
        // An invalid transitive module never falls back to its donor or
        // to a mounted user file. A libc-only command does not touch it.
        let bad = SourceSystem::new(reader, libc, &FFI_BYTES, wayland).unwrap();
        assert!(System::desktop(&bad, 1).is_ok());
        assert!(System::desktop(&bad, 1 | CLIENT).is_err());
    }
}
